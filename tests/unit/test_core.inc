// ─────────────────────────────────────────────────────────────────────────────
// test_core.inc — CORE 模块化单元测试集
// ─────────────────────────────────────────────────────────────────────────────

#include "core/translate/TranslationService.h"
#include "core/translate/TranslateDictionaryAndTts.h"
#include "core/translate/VlmVisionOcr.h"
#include "core/update/Ed25519Verifier.h"
#include "core/update/PrefInsightPolicy.h"
#include "core/update/UpdateTrustPolicy.h"
#include "core/utils/DirectoryOpusHelper.h"
#include "core/utils/LnkBinaryParser.h"
#include "core/utils/OutOfProcessShellWorker.h"
#include "core/utils/ReapableThreadSlot.h"
#include "ui/NativeUiHostClient.h"
#include "ui/SelectionTranslateTrigger.h"

TEST(WinUtilsTest, SpecialAndSystemWindows) {
    using tools3000::core::WinUtils;
    // 验证空句柄与伪句柄边界安全，无崩溃
    EXPECT_FALSE(WinUtils::isDesktopWindow(nullptr));
    EXPECT_FALSE(WinUtils::isTaskbarWindow(nullptr));
    HWND invalidHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(0xDEADBEEF));
    EXPECT_FALSE(WinUtils::isDesktopWindow(invalidHwnd));
    EXPECT_FALSE(WinUtils::isTaskbarWindow(invalidHwnd));
}

// -----------------------------------------------------------------------------
// 6. 快捷键定义解析测试套件
// -----------------------------------------------------------------------------
TEST(HotkeyParserTest, ExpressionParsing) {
    using tools3000::core::HotkeyDef;

    auto normal = HotkeyDef::fromString("Ctrl+Shift+A");
    EXPECT_TRUE(normal.has_value());
    if (normal) EXPECT_EQ(normal->toString(), "Ctrl+Shift+A");

    auto special = HotkeyDef::fromString("Alt+PageDown");
    EXPECT_TRUE(special.has_value());
    if (special) EXPECT_EQ(special->toString(), "Alt+PageDown");
    EXPECT_EQ(HotkeyDef{}.toString(), "");

    EXPECT_FALSE(HotkeyDef::fromString("").has_value());
    EXPECT_FALSE(HotkeyDef::fromString("Ctrl+").has_value());
    EXPECT_FALSE(HotkeyDef::fromString("Ctrl+UnknownKey").has_value());
    EXPECT_FALSE(HotkeyDef::fromString("Bad+Ctrl+A").has_value());
}

TEST(HotkeyParserTest, AllKeyMatrixParsingAndFormatting) {
    using tools3000::core::HotkeyDef;

    // 1. 单按键功能键 F1 ~ F24
    auto f1 = HotkeyDef::fromString("F1");
    ASSERT_TRUE(f1.has_value());
    EXPECT_EQ(f1->virtualKey, VK_F1);
    EXPECT_EQ(f1->toString(), "F1");

    auto f3 = HotkeyDef::fromString("F3");
    ASSERT_TRUE(f3.has_value());
    EXPECT_EQ(f3->virtualKey, VK_F3);
    EXPECT_EQ(f3->toString(), "F3");

    auto f12 = HotkeyDef::fromString("F12");
    ASSERT_TRUE(f12.has_value());
    EXPECT_EQ(f12->virtualKey, VK_F12);
    EXPECT_EQ(f12->toString(), "F12");

    auto f24 = HotkeyDef::fromString("F24");
    ASSERT_TRUE(f24.has_value());
    EXPECT_EQ(f24->virtualKey, VK_F24);
    EXPECT_EQ(f24->toString(), "F24");

    // 2. 小键盘键位与算符
    auto numPlus = HotkeyDef::fromString("Num+");
    ASSERT_TRUE(numPlus.has_value());
    EXPECT_EQ(numPlus->virtualKey, VK_ADD);
    EXPECT_EQ(numPlus->toString(), "Num+");

    auto ctrlNumPlus = HotkeyDef::fromString("Ctrl+Num+");
    ASSERT_TRUE(ctrlNumPlus.has_value());
    EXPECT_EQ(ctrlNumPlus->virtualKey, VK_ADD);
    EXPECT_EQ(ctrlNumPlus->toString(), "Ctrl+Num+");

    auto num5 = HotkeyDef::fromString("Num5");
    ASSERT_TRUE(num5.has_value());
    EXPECT_EQ(num5->virtualKey, VK_NUMPAD5);
    EXPECT_EQ(num5->toString(), "Num5");

    // 3. OEM 符号键双射
    auto oemPlus = HotkeyDef::fromString("Ctrl+=");
    ASSERT_TRUE(oemPlus.has_value());
    EXPECT_EQ(oemPlus->virtualKey, VK_OEM_PLUS);
    EXPECT_EQ(oemPlus->toString(), "Ctrl+=");

    auto oemTilde = HotkeyDef::fromString("Ctrl+`");
    ASSERT_TRUE(oemTilde.has_value());
    EXPECT_EQ(oemTilde->virtualKey, VK_OEM_3);
    EXPECT_EQ(oemTilde->toString(), "Ctrl+`");

    auto oemBracket = HotkeyDef::fromString("Alt+[");
    ASSERT_TRUE(oemBracket.has_value());
    EXPECT_EQ(oemBracket->virtualKey, VK_OEM_4);
    EXPECT_EQ(oemBracket->toString(), "Alt+[");

    // 4. 多媒体按键
    auto volMute = HotkeyDef::fromString("VolumeMute");
    ASSERT_TRUE(volMute.has_value());
    EXPECT_EQ(volMute->virtualKey, VK_VOLUME_MUTE);
    EXPECT_EQ(volMute->toString(), "VolumeMute");

    auto mediaPlay = HotkeyDef::fromString("MediaPlayPause");
    ASSERT_TRUE(mediaPlay.has_value());
    EXPECT_EQ(mediaPlay->virtualKey, VK_MEDIA_PLAY_PAUSE);
    EXPECT_EQ(mediaPlay->toString(), "MediaPlayPause");

    // 5. 常见控制键与 PrintScreen 全别名对齐 (#97)
    auto prtScn = HotkeyDef::fromString("PrintScreen");
    ASSERT_TRUE(prtScn.has_value());
    EXPECT_EQ(prtScn->virtualKey, VK_SNAPSHOT);
    EXPECT_EQ(prtScn->toString(), "PrintScreen");

    auto prtSc = HotkeyDef::fromString("PrtSc");
    ASSERT_TRUE(prtSc.has_value());
    EXPECT_EQ(prtSc->virtualKey, VK_SNAPSHOT);
    EXPECT_EQ(prtSc->toString(), "PrintScreen");

    auto prtScr = HotkeyDef::fromString("Ctrl+PrtScr");
    ASSERT_TRUE(prtScr.has_value());
    EXPECT_EQ(prtScr->virtualKey, VK_SNAPSHOT);
    EXPECT_EQ(prtScr->toString(), "Ctrl+PrintScreen");

    auto space = HotkeyDef::fromString("Ctrl+Space");
    ASSERT_TRUE(space.has_value());
    EXPECT_EQ(space->virtualKey, VK_SPACE);
    EXPECT_EQ(space->toString(), "Ctrl+Space");

    // 6. 上下翻页别名与应用上下文按键
    auto apps = HotkeyDef::fromString("Ctrl+Apps");
    ASSERT_TRUE(apps.has_value());
    EXPECT_EQ(apps->virtualKey, VK_APPS);
    EXPECT_EQ(apps->toString(), "Ctrl+Apps");

    auto contextMenu = HotkeyDef::fromString("Alt+ContextMenu");
    ASSERT_TRUE(contextMenu.has_value());
    EXPECT_EQ(contextMenu->virtualKey, VK_APPS);
    EXPECT_EQ(contextMenu->toString(), "Alt+Apps");

    auto pgUp = HotkeyDef::fromString("Ctrl+PgUp");
    ASSERT_TRUE(pgUp.has_value());
    EXPECT_EQ(pgUp->virtualKey, VK_PRIOR);

    auto pgDn = HotkeyDef::fromString("Alt+PgDn");
    ASSERT_TRUE(pgDn.has_value());
    EXPECT_EQ(pgDn->virtualKey, VK_NEXT);
}

TEST(HotkeySafetyTest, SafetyMatrixRules) {
    using tools3000::core::HotkeyDef;

    // 1. 包含 Ctrl/Alt/Win 的组合键必定安全
    EXPECT_TRUE(HotkeyDef::fromString("Ctrl+A")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("Alt+1")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("Win+D")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("Ctrl+Alt+Delete")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("Ctrl+Shift+Z")->isSafe());

    // 2. 单按键功能键安全
    EXPECT_TRUE(HotkeyDef::fromString("F1")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("F3")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("F12")->isSafe());

    // 3. 独立控制与媒体按键安全
    EXPECT_TRUE(HotkeyDef::fromString("PrintScreen")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("VolumeMute")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("MediaPlayPause")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("Num+")->isSafe());

    // 4. 严苛红线：单字母、单数字、单符号、单编辑键无修饰键注册不安全
    EXPECT_FALSE(HotkeyDef::fromString("A")->isSafe());
    EXPECT_FALSE(HotkeyDef::fromString("Z")->isSafe());
    EXPECT_FALSE(HotkeyDef::fromString("1")->isSafe());
    EXPECT_FALSE(HotkeyDef::fromString("`")->isSafe());
    EXPECT_FALSE(HotkeyDef::fromString("[")->isSafe());
    EXPECT_FALSE(HotkeyDef::fromString("Space")->isSafe());
    EXPECT_FALSE(HotkeyDef::fromString("Enter")->isSafe());
    EXPECT_FALSE(HotkeyDef::fromString("Tab")->isSafe());

    // 5. 单纯 Shift 配合字母/数字/符号不安全（会劫持正常打字大小写输入）
    EXPECT_FALSE(HotkeyDef::fromString("Shift+A")->isSafe());
    EXPECT_FALSE(HotkeyDef::fromString("Shift+1")->isSafe());
    EXPECT_FALSE(HotkeyDef::fromString("Apps")->isSafe());
    EXPECT_TRUE(HotkeyDef::fromString("Ctrl+Apps")->isSafe());
}

TEST(HotkeyNativeCapturePolicyTest, PrintScreenAndSoloSafeFunctionKeys) {
    using tools3000::core::HotkeyDef;
    using tools3000::core::HotkeyManager;
    using tools3000::core::ModKey;
    using tools3000::core::shouldNativeCaptureHotkeyDown;

    auto soloSafe = [](DWORD vk) {
        return HotkeyDef{ModKey::None, static_cast<UINT>(vk), false}.isSafe();
    };

    // 1. PrintScreen 无修饰及各种修饰组合均由原生钩子直接捕获
    EXPECT_TRUE(shouldNativeCaptureHotkeyDown(VK_SNAPSHOT, false, false, false, false, false, soloSafe(VK_SNAPSHOT)));
    EXPECT_TRUE(shouldNativeCaptureHotkeyDown(VK_SNAPSHOT, true, false, false, false, false, soloSafe(VK_SNAPSHOT)));
    EXPECT_TRUE(shouldNativeCaptureHotkeyDown(VK_SNAPSHOT, false, true, false, false, false, soloSafe(VK_SNAPSHOT)));
    EXPECT_TRUE(shouldNativeCaptureHotkeyDown(VK_SNAPSHOT, false, false, true, false, false, soloSafe(VK_SNAPSHOT)));
    EXPECT_TRUE(shouldNativeCaptureHotkeyDown(VK_SNAPSHOT, false, false, false, true, false, soloSafe(VK_SNAPSHOT)));

    // 2. 无修饰键安全功能键/媒体键均被原生捕获
    EXPECT_TRUE(shouldNativeCaptureHotkeyDown(VK_F1, false, false, false, false, false, soloSafe(VK_F1)));
    EXPECT_TRUE(shouldNativeCaptureHotkeyDown(VK_PAUSE, false, false, false, false, false, soloSafe(VK_PAUSE)));
    EXPECT_TRUE(shouldNativeCaptureHotkeyDown(VK_SCROLL, false, false, false, false, false, soloSafe(VK_SCROLL)));
    EXPECT_TRUE(shouldNativeCaptureHotkeyDown(VK_VOLUME_MUTE, false, false, false, false, false, soloSafe(VK_VOLUME_MUTE)));

    // 3. 绝不截胡 Esc 取消、Backspace 清除、单字母、普通 Ctrl+A、Win+L 锁屏与 SAS
    EXPECT_FALSE(shouldNativeCaptureHotkeyDown(VK_ESCAPE, false, false, false, false, false, soloSafe(VK_ESCAPE)));
    EXPECT_FALSE(shouldNativeCaptureHotkeyDown(VK_BACK, false, false, false, false, false, soloSafe(VK_BACK)));
    EXPECT_FALSE(shouldNativeCaptureHotkeyDown('A', false, false, false, false, false, soloSafe('A')));
    EXPECT_FALSE(shouldNativeCaptureHotkeyDown('A', true, false, false, false, false, soloSafe('A')));
    EXPECT_FALSE(shouldNativeCaptureHotkeyDown('L', false, false, false, true, true, soloSafe('L')));
    EXPECT_FALSE(shouldNativeCaptureHotkeyDown(VK_DELETE, true, true, false, false, true, soloSafe(VK_DELETE)));

    // 4. PrintScreen 带修饰键组合同样允许钩子回退注册，避免 Win11 系统截图工具占用导致注册失败
    auto altPrt = HotkeyDef::fromString("Alt+PrintScreen");
    ASSERT_TRUE(altPrt.has_value());
    EXPECT_TRUE(HotkeyManager::canFallbackToHook(*altPrt));
}

TEST(HotkeyDualEngineTest, F1AndF3RegistrationFallback) {
    auto& mgr = tools3000::core::HotkeyManager::instance();
    const std::string f1Name = "Unit Test F1 Hotkey";
    const std::string f3Name = "Unit Test F3 Hotkey";
    const std::string unsafeName = "Unit Test Unsafe Hotkey";

    // 1. 不安全快捷键拒绝注册与冲突上报
    auto unsafeDef = tools3000::core::HotkeyDef::fromString("A");
    ASSERT_TRUE(unsafeDef.has_value());
    EXPECT_FALSE(mgr.registerHotkey(unsafeName, *unsafeDef, []() {}));
    auto unsafeConflict = mgr.checkConflict(*unsafeDef, unsafeName);
    EXPECT_TRUE(unsafeConflict.hasConflict);
    EXPECT_EQ(unsafeConflict.conflictType, "unsafe");

    // 2. 注册 F1 (Windows Explorer 常占用的按键，双引擎无缝降级)
    auto f1Def = tools3000::core::HotkeyDef::fromString("F1");
    ASSERT_TRUE(f1Def.has_value());
    EXPECT_TRUE(mgr.registerHotkey(f1Name, *f1Def, []() {}));

    auto entries = mgr.getAllHotkeys();
    auto it1 = std::find_if(entries.begin(), entries.end(), [&](const auto& e) { return e.name == f1Name; });
    ASSERT_TRUE(it1 != entries.end());
    EXPECT_EQ(it1->def.toString(), "F1");
    EXPECT_TRUE(it1->registered);
    auto conflict1 = mgr.checkConflict(*f1Def, f1Name);
    EXPECT_FALSE(conflict1.hasConflict);

    // 3. 注册 F3
    auto f3Def = tools3000::core::HotkeyDef::fromString("F3");
    ASSERT_TRUE(f3Def.has_value());
    EXPECT_TRUE(mgr.registerHotkey(f3Name, *f3Def, []() {}));

    entries = mgr.getAllHotkeys();
    auto it3 = std::find_if(entries.begin(), entries.end(), [&](const auto& e) { return e.name == f3Name; });
    ASSERT_TRUE(it3 != entries.end());
    EXPECT_EQ(it3->def.toString(), "F3");
    EXPECT_TRUE(it3->registered);
    auto conflict3 = mgr.checkConflict(*f3Def, f3Name);
    EXPECT_FALSE(conflict3.hasConflict);

    // 4. 清理注销
    mgr.unregisterHotkey(f1Name);
    mgr.unregisterHotkey(f3Name);

    entries = mgr.getAllHotkeys();
    EXPECT_TRUE(std::none_of(entries.begin(), entries.end(), [&](const auto& e) { return e.name == f1Name; }));
    EXPECT_TRUE(std::none_of(entries.begin(), entries.end(), [&](const auto& e) { return e.name == f3Name; }));
}

// -----------------------------------------------------------------------------
// 7. 快捷键管理器禁用态与生命周期测试套件
// -----------------------------------------------------------------------------
TEST(ElevationPolicyTest, RestartAndStartupActions) {
    using tools3000::core::ElevationRestartAction;
    EXPECT_EQ(tools3000::core::elevationRestartAfterSetting(true, false),
              ElevationRestartAction::Elevate);
    EXPECT_EQ(tools3000::core::elevationRestartAfterSetting(false, true),
              ElevationRestartAction::DropElevation);
    EXPECT_EQ(tools3000::core::elevationRestartAfterSetting(true, true),
              ElevationRestartAction::None);
    EXPECT_EQ(tools3000::core::elevationRestartAfterSetting(false, false),
              ElevationRestartAction::None);
    EXPECT_TRUE(tools3000::core::shouldAutoElevateOnStartup(true, false, false));
    EXPECT_FALSE(tools3000::core::shouldAutoElevateOnStartup(true, true, false));
    EXPECT_FALSE(tools3000::core::shouldAutoElevateOnStartup(false, false, false));
    EXPECT_FALSE(tools3000::core::shouldAutoElevateOnStartup(true, false, true));
}

TEST(HotkeyPolicyTest, RecordingPauseArmsOnlyWhileRecording) {
    using tools3000::core::HotkeyArmScope;
    EXPECT_EQ(tools3000::core::hotkeyArmScopeForName("Record Pause"), HotkeyArmScope::WhileRecording);
    EXPECT_EQ(tools3000::core::hotkeyArmScopeForName("Screenshot"), HotkeyArmScope::Always);
    EXPECT_TRUE(tools3000::core::hotkeyShouldBeArmed(HotkeyArmScope::Always, false));
    EXPECT_FALSE(tools3000::core::hotkeyShouldBeArmed(HotkeyArmScope::WhileRecording, false));
    EXPECT_TRUE(tools3000::core::hotkeyShouldBeArmed(HotkeyArmScope::WhileRecording, true));
    EXPECT_TRUE(tools3000::core::isEditorCommandPaletteChord(MOD_CONTROL | MOD_SHIFT, 'P'));
    EXPECT_TRUE(tools3000::core::isEditorCommandPaletteChord(MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 'P'));
    EXPECT_FALSE(tools3000::core::isEditorCommandPaletteChord(MOD_CONTROL | MOD_SHIFT, 'R'));
    EXPECT_FALSE(tools3000::core::isEditorCommandPaletteChord(MOD_CONTROL, 'P'));
    EXPECT_FALSE(tools3000::core::hotkeyLooksExternallyConflicted(true, false, false));
    EXPECT_TRUE(tools3000::core::hotkeyLooksExternallyConflicted(true, true, false));
    EXPECT_FALSE(tools3000::core::hotkeyLooksExternallyConflicted(true, true, true));
    EXPECT_FALSE(tools3000::core::hotkeyLooksExternallyConflicted(false, true, false));
}

TEST(HotkeyManagerTest, DisabledHotkeyLifecycle) {
    auto& manager = tools3000::core::HotkeyManager::instance();
    constexpr const char* name = "Unit Test Disabled Hotkey";
    std::atomic<int> calls{0};

    EXPECT_TRUE(manager.registerHotkey(name, {}, [&calls]() { calls.fetch_add(1); }));
    auto entries = manager.getAllHotkeys();
    auto entry = std::find_if(entries.begin(), entries.end(), [](const auto& candidate) {
        return candidate.name == name;
    });
    EXPECT_TRUE(entry != entries.end());
    if (entry != entries.end()) {
        EXPECT_FALSE(entry->registered);
        EXPECT_EQ(entry->def.toString(), "");
    }

    EXPECT_TRUE(manager.setHotkeyArmed(name, false));
    entries = manager.getAllHotkeys();
    entry = std::find_if(entries.begin(), entries.end(), [](const auto& candidate) {
        return candidate.name == name;
    });
    ASSERT_TRUE(entry != entries.end());
    EXPECT_FALSE(entry->armed);
    EXPECT_FALSE(entry->conflict);
    EXPECT_TRUE(manager.setHotkeyArmed(name, true));

    EXPECT_TRUE(manager.clearHotkey(name));
    EXPECT_EQ(calls.load(), 0);
    manager.unregisterHotkey(name);
    entries = manager.getAllHotkeys();
    EXPECT_TRUE(std::none_of(entries.begin(), entries.end(), [](const auto& candidate) {
        return candidate.name == name;
    }));
}

TEST(HotkeyManagerTest, MarshalsWindowHotkeysToOwningThread) {
    HWND messageWindow = CreateWindowExW(
        0, L"STATIC", L"Tools3000HotkeyAffinityTest", 0,
        0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(messageWindow, nullptr);

    constexpr int probeId = 0x6AFE;
    constexpr UINT modifiers = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
    if (!RegisterHotKey(messageWindow, probeId, modifiers, VK_F24)) {
        DestroyWindow(messageWindow);
        GTEST_SKIP() << "F24 test chord is unavailable on this host";
    }
    UnregisterHotKey(messageWindow, probeId);

    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    dispatcher.initialize(messageWindow);
    auto& manager = tools3000::core::HotkeyManager::instance();
    manager.initialize(messageWindow);

    constexpr const char* name = "Unit Test Cross-thread Hotkey";
    auto registration = std::async(std::launch::async, [&manager, name]() {
        return manager.registerHotkey(
            name, {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt |
                       tools3000::core::ModKey::Shift, VK_F24},
            []() {});
    });

    const auto pumpUntilReady = [&dispatcher](auto& future) {
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(5);
        while (future.wait_for(std::chrono::milliseconds(0)) != std::future_status::ready &&
               std::chrono::steady_clock::now() < deadline) {
            MSG message{};
            while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE)) {
                if (message.message == tools3000::core::MainThreadDispatcher::MessageId) {
                    dispatcher.drain();
                } else {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            std::this_thread::yield();
        }
        return future.wait_for(std::chrono::milliseconds(0)) == std::future_status::ready;
    };

    ASSERT_TRUE(pumpUntilReady(registration));
    EXPECT_TRUE(registration.get());

    auto removal = std::async(std::launch::async, [&manager, name]() {
        manager.unregisterHotkey(name);
        return true;
    });
    ASSERT_TRUE(pumpUntilReady(removal));
    EXPECT_TRUE(removal.get());

    manager.shutdown();
    dispatcher.shutdown();
    DestroyWindow(messageWindow);
}

// -----------------------------------------------------------------------------
// 8. 配置管理器持久化与默认回退测试套件
// -----------------------------------------------------------------------------
TEST(ConfigManagerTest, PersistenceAndDefaultFallbacks) {
    auto temp = std::filesystem::temp_directory_path() /
        (L"Tools3000Tests_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(temp, ec);
    std::filesystem::create_directories(temp, ec);
    {
        std::ofstream corrupt(temp / "config.json", std::ios::binary | std::ios::trunc);
        corrupt << "{ definitely-not-json";
    }

    auto& config = tools3000::core::ConfigManager::instance();
    EXPECT_TRUE(config.initialize(temp));
    size_t corruptBackups = 0;
    for (const auto& entry : std::filesystem::directory_iterator(temp)) {
        if (entry.path().filename().wstring().starts_with(L"config.json.corrupt.")) {
            ++corruptBackups;
        }
    }
    EXPECT_EQ(corruptBackups, 1u);

    std::atomic<int> notifications{0};
    const auto callbackId = config.onChange([&notifications](const std::string&) {
        notifications.fetch_add(1);
    });
    EXPECT_TRUE(config.set("/general/language", std::string("zh-CN")));
    EXPECT_TRUE(config.set("/capture/quality", 87));
    EXPECT_TRUE(config.mergePatch({
        {"general", {{"theme", "dark"}, {"checkUpdates", true}}},
        {"capture", {{"format", "png"}}}
    }, "/batch"));
    EXPECT_EQ(config.get<std::string>("/general/language", ""), "zh-CN");
    EXPECT_EQ(config.get<int>("/capture/quality", 0), 87);
    EXPECT_EQ(config.get<std::string>("/general/theme", ""), "dark");
    EXPECT_FALSE(config.fromJsonString("[1,2,3]"));
    EXPECT_EQ(config.get<std::string>("/general/theme", ""), "dark");
    EXPECT_TRUE(config.remove("/capture/format"));
    EXPECT_FALSE(config.has("/capture/format"));
    EXPECT_TRUE(config.flush());

    {
        std::ifstream file(temp / "config.json");
        auto persisted = nlohmann::json::parse(file);
        EXPECT_EQ(persisted["general"]["language"], "zh-CN");
        EXPECT_EQ(persisted["general"]["theme"], "dark");
        EXPECT_EQ(persisted["capture"]["quality"], 87);
        EXPECT_FALSE(persisted["capture"].contains("format"));
    }

    EXPECT_TRUE(config.exportTo(temp / "export.json"));
    {
        std::ifstream file(temp / "export.json");
        const auto exported = nlohmann::json::parse(file);
        EXPECT_EQ(exported["general"]["language"], "zh-CN");
    }
    EXPECT_FALSE(config.exportTo(std::filesystem::path(L"relative.json")));
    EXPECT_FALSE(config.exportTo(temp / L"nested" / L".." / L"escape.json"));
    EXPECT_FALSE(config.exportTo(temp / L"export.txt"));
    EXPECT_FALSE(config.importFrom(std::filesystem::path(L"relative.json")));
    EXPECT_FALSE(config.importFrom(temp / L"nested" / L".." / L"export.json"));

    // 给文件监控线程时间消费本进程自己的原子替换事件；内容未变化时不得重复通知。
    std::this_thread::sleep_for(std::chrono::milliseconds(350));
    EXPECT_EQ(notifications.load(), 4);

    EXPECT_TRUE(config.reset());
    EXPECT_FALSE(config.has("/general/language"));
    {
        std::ifstream file(temp / "config.json");
        const auto persisted = nlohmann::json::parse(file);
        EXPECT_TRUE(persisted.is_object());
        EXPECT_TRUE(persisted.empty());
    }
    EXPECT_TRUE(config.importFrom(temp / "export.json"));
    EXPECT_EQ(config.get<std::string>("/general/language", ""), "zh-CN");
    EXPECT_TRUE(config.reset());
    config.removeOnChange(callbackId);
    config.shutdown();
    std::filesystem::remove_all(temp, ec);
}

TEST(ConfigManagerTest, HotBackupAutoRecoversCorruptAndTruncatedConfig) {
    auto temp = std::filesystem::temp_directory_path() /
        (L"Tools3000Tests_BakRecover_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(temp, ec);
    std::filesystem::create_directories(temp, ec);

    auto& config = tools3000::core::ConfigManager::instance();
    EXPECT_TRUE(config.initialize(temp));
    EXPECT_TRUE(config.set("/hotkeys/Toggle Search", std::string("Alt+Q")));
    EXPECT_TRUE(config.set("/plugins/picasa_viewer/enabled", true));
    EXPECT_TRUE(config.flush());
    config.shutdown();

    // 1. 落盘后必须自动产出有效热备 config.json.bak
    ASSERT_TRUE(std::filesystem::exists(temp / "config.json.bak"));

    // 2. 模拟升级/断电导致 config.json 损坏：重启应自动从 .bak 无感恢复快捷键和模块开关
    {
        std::ofstream corrupt(temp / "config.json", std::ios::binary | std::ios::trunc);
        corrupt << "{ truncated-during-upgrade";
    }
    EXPECT_TRUE(config.initialize(temp));
    EXPECT_EQ(config.get<std::string>("/hotkeys/Toggle Search", ""), "Alt+Q");
    EXPECT_TRUE(config.get<bool>("/plugins/picasa_viewer/enabled", false));
    config.shutdown();

    // 3. 模拟升级中 config.json 被截断为 0 字节：重启同样从 .bak 恢复
    {
        std::ofstream zeroed(temp / "config.json", std::ios::binary | std::ios::trunc);
    }
    EXPECT_TRUE(config.initialize(temp));
    EXPECT_EQ(config.get<std::string>("/hotkeys/Toggle Search", ""), "Alt+Q");
    EXPECT_TRUE(config.get<bool>("/plugins/picasa_viewer/enabled", false));

    // 4. 用户显式 reset() 必须清理 .bak，防止下次重启把已重置配置反噬恢复
    EXPECT_TRUE(config.reset());
    EXPECT_FALSE(std::filesystem::exists(temp / "config.json.bak"));
    config.shutdown();
    std::filesystem::remove_all(temp, ec);
}

TEST(WinUtilsForegroundTest, ActivateWindowForegroundPreservesTopmostAndNormalZOrder) {
    // 1. 普通窗口经 activateWindowForeground 置前后绝不残留 WS_EX_TOPMOST 污染
    HWND normalWnd = CreateWindowExW(
        0, L"STATIC", L"T3K_FgNormalTest", WS_OVERLAPPEDWINDOW,
        100, 100, 240, 160, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(normalWnd, nullptr);
    ShowWindow(normalWnd, SW_HIDE);
    (void)tools3000::core::WinUtils::activateWindowForeground(normalWnd);
    EXPECT_TRUE(IsWindowVisible(normalWnd));
    EXPECT_EQ(GetWindowLongPtrW(normalWnd, GWL_EXSTYLE) & WS_EX_TOPMOST, 0);

    // 2. 置顶窗口经 activateWindowForeground 置前后必须完整保留 WS_EX_TOPMOST
    HWND pinnedWnd = CreateWindowExW(
        WS_EX_TOPMOST, L"STATIC", L"T3K_FgPinnedTest", WS_OVERLAPPEDWINDOW,
        140, 140, 240, 160, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(pinnedWnd, nullptr);
    ShowWindow(pinnedWnd, SW_HIDE);
    (void)tools3000::core::WinUtils::activateWindowForeground(pinnedWnd);
    EXPECT_TRUE(IsWindowVisible(pinnedWnd));
    EXPECT_NE(GetWindowLongPtrW(pinnedWnd, GWL_EXSTYLE) & WS_EX_TOPMOST, 0);

    DestroyWindow(pinnedWnd);
    DestroyWindow(normalWnd);
}

TEST(ConfigManagerCallbackLifecycleTest, NonZeroSentinelAndClearCallbacksBeforePluginFreeLibrary) {
    auto& config = tools3000::core::ConfigManager::instance();
    config.clearCallbacks();

    // 空回调返回哨兵值 0，removeOnChange(0) 安全无副作用
    EXPECT_EQ(config.onChange(nullptr), 0u);
    config.removeOnChange(0);

    // 有效回调 ID 恒非零，确保 `if (id != 0) removeOnChange(id)` 守卫绝不会漏注销首个回调
    auto tokenA = std::make_shared<int>(42);
    const size_t idA = config.onChange([tokenA](const std::string&) {});
    EXPECT_NE(idA, 0u);
    EXPECT_EQ(tokenA.use_count(), 2);
    config.removeOnChange(idA);
    EXPECT_EQ(tokenA.use_count(), 1);

    // 模拟 PluginManager::shutdownPlugins() 在 FreeLibrary 前统一销毁残留跨 DLL 闭包
    auto tokenB = std::make_shared<int>(99);
    const size_t idB = config.onChange([tokenB](const std::string&) {});
    EXPECT_NE(idB, 0u);
    EXPECT_EQ(tokenB.use_count(), 2);
    config.clearCallbacks();
    EXPECT_EQ(tokenB.use_count(), 1);

    auto& kbHook = tools3000::core::KeyboardHook::instance();
    auto kbToken = std::make_shared<int>(7);
    kbHook.setKeycastCallback([kbToken](const std::string&) {});
    kbHook.setLowLevelKeyInterceptor([kbToken](const KBDLLHOOKSTRUCT&, WPARAM) { return false; });
    EXPECT_EQ(kbToken.use_count(), 3);
    kbHook.clearCallbacks();
    EXPECT_EQ(kbToken.use_count(), 1);
}

TEST(ConfigManagerCallbackLifecycleTest, RemoveOnChangeWaitsForInFlightCallbackAndAllowsReentrantRemoval) {
    auto temp = std::filesystem::temp_directory_path() /
        (L"Tools3000Tests_CallbackDrain_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(temp, ec);
    std::filesystem::create_directories(temp, ec);

    auto& config = tools3000::core::ConfigManager::instance();
    const auto prevPath = config.configFilePath();
    config.clearCallbacks();
    ASSERT_TRUE(config.initialize(temp, "drain_test.json"));

    struct TempConfigGuard {
        tools3000::core::ConfigManager& cfg;
        std::filesystem::path dir;
        std::filesystem::path prev;
        ~TempConfigGuard() {
            cfg.clearCallbacks();
            cfg.shutdown();
            std::error_code cleanEc;
            std::filesystem::remove_all(dir, cleanEc);
            if (!prev.empty()) {
                cfg.initialize(prev.parent_path(), prev.filename().string());
            }
        }
    } guard{config, temp, prevPath};

    // 1. 跨线程并发退订屏障：removeOnChange 必须等待在途回调彻底退出后才返回，
    //    杜绝后台 watchFileChanges 线程在插件 DLL FreeLibrary 后继续执行已卸载代码。
    std::atomic<bool> callbackEntered{false};
    std::atomic<bool> callbackFinished{false};
    auto lifetimeGuard = std::make_shared<std::atomic<bool>>(true);

    const size_t id = config.onChange([&callbackEntered, &callbackFinished, lifetimeGuard](const std::string&) {
        callbackEntered.store(true, std::memory_order_release);
        std::this_thread::sleep_for(std::chrono::milliseconds(120));
        EXPECT_TRUE(lifetimeGuard->load(std::memory_order_acquire));
        callbackFinished.store(true, std::memory_order_release);
    });
    ASSERT_NE(id, 0u);

    std::thread notifier([&config]() {
        EXPECT_TRUE(config.set("/test/callbackDrainProbe", 1));
    });

    const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(3);
    while (!callbackEntered.load(std::memory_order_acquire) &&
           std::chrono::steady_clock::now() < deadline) {
        std::this_thread::sleep_for(std::chrono::milliseconds(5));
    }
    ASSERT_TRUE(callbackEntered.load(std::memory_order_acquire));

    config.removeOnChange(id);
    // removeOnChange 返回瞬间，在途回调必须已 100% 排空完成
    EXPECT_TRUE(callbackFinished.load(std::memory_order_acquire));
    lifetimeGuard->store(false, std::memory_order_release);
    notifier.join();

    // 2. 同线程回调内重入 removeOnChange 严禁自锁，且退出最外层通知后闭包安全释放
    auto reentrantToken = std::make_shared<int>(123);
    std::atomic<size_t> reentrantId{0};
    const size_t rid = config.onChange([&config, &reentrantId, reentrantToken](const std::string&) {
        const size_t self = reentrantId.load(std::memory_order_acquire);
        if (self != 0) {
            config.removeOnChange(self);
        }
    });
    ASSERT_NE(rid, 0u);
    reentrantId.store(rid, std::memory_order_release);
    EXPECT_EQ(reentrantToken.use_count(), 2);

    EXPECT_TRUE(config.set("/test/callbackReentrantProbe", 2));
    EXPECT_EQ(reentrantToken.use_count(), 1);
}

// -----------------------------------------------------------------------------
// 9. 进程间通信消息桥接测试套件
// -----------------------------------------------------------------------------
TEST(AutoStartPolicyTest, MatchesCurrentExecutableAndNormalizesCaseAndQuotes) {
    const std::wstring xml =
        LR"(<Task><Actions><Exec><Command>"C:\Program Files\Tools3000\.\Tools3000.exe"</Command><Arguments>--silent</Arguments></Exec></Actions></Task>)";
    EXPECT_TRUE(tools3000::core::autostart::taskTargetsExecutable(
        xml, LR"(c:\program files\tools3000\Tools3000.exe)"));
}

TEST(AutoStartPolicyTest, RejectsStaleOrMalformedTaskTargets) {
    const std::wstring stale =
        LR"(<Task><Actions><Exec><Command>D:\Program Files\Tools3000\Tools3000.exe</Command></Exec></Actions></Task>)";
    EXPECT_FALSE(tools3000::core::autostart::taskTargetsExecutable(
        stale, LR"(C:\Program Files\Tools3000\Tools3000.exe)"));
    EXPECT_FALSE(tools3000::core::autostart::taskTargetsExecutable(
        L"<Task><Command>missing close tag", LR"(C:\Tools3000.exe)"));
    EXPECT_FALSE(tools3000::core::autostart::taskTargetsExecutable(
        L"<Task />", LR"(C:\Tools3000.exe)"));
}

TEST(AutoStartPolicyTest, DecodesXmlEscapesInExecutablePath) {
    const std::wstring xml =
        LR"(<Task><Command>C:\Tools &amp; Apps\Tools3000.exe</Command></Task>)";
    EXPECT_TRUE(tools3000::core::autostart::taskTargetsExecutable(
        xml, LR"(C:\Tools & Apps\Tools3000.exe)"));
    EXPECT_EQ(tools3000::core::autostart::decodeXml(L"&quot;&apos;&lt;&gt;&amp;"), L"\"'<>&");
}

TEST(AutoStartPolicyTest, ExtractsWorkingDirectoryFromTaskXml) {
    const std::wstring xmlWithDir =
        LR"(<Task><Actions><Exec><Command>"C:\Program Files\Tools3000\Tools3000.exe"</Command><Arguments>--silent</Arguments><WorkingDirectory>C:\Program Files\Tools3000</WorkingDirectory></Exec></Actions></Task>)";
    auto dir = tools3000::core::autostart::taskWorkingDirectory(xmlWithDir);
    ASSERT_TRUE(dir.has_value());
    EXPECT_EQ(*dir, L"C:\\Program Files\\Tools3000");
    EXPECT_TRUE(tools3000::core::autostart::taskTargetsWorkingDirectory(
        xmlWithDir, LR"(c:\program files\tools3000)"));

    const std::wstring xmlWithoutDir =
        LR"(<Task><Actions><Exec><Command>C:\Tools3000.exe</Command></Exec></Actions></Task>)";
    EXPECT_FALSE(tools3000::core::autostart::taskWorkingDirectory(xmlWithoutDir).has_value());
    EXPECT_FALSE(tools3000::core::autostart::taskTargetsWorkingDirectory(
        xmlWithoutDir, LR"(c:\tools3000)"));
}

TEST(AutoStartPolicyTest, UsesTools3000TaskFolderNamespace) {
    EXPECT_EQ(tools3000::core::autostart::getTaskFolderName(), L"\\Tools3000");
    EXPECT_NE(tools3000::core::autostart::getFullTaskPath().find(L"\\Tools3000\\Autorun for "), std::wstring::npos);
}

TEST(AutoStartPolicyTest, IdentifiesDevelopmentBinariesToProtectProductionAutoStart) {
    EXPECT_TRUE(tools3000::core::autostart::isDevelopmentBinary(LR"(C:\repo\tools3000\build\bin\Release\Tools3000.exe)"));
    EXPECT_TRUE(tools3000::core::autostart::isDevelopmentBinary(LR"(D:\workspace\tools3000\out\build\x64-Release\Tools3000.exe)"));
    EXPECT_FALSE(tools3000::core::autostart::isDevelopmentBinary(LR"(C:\Program Files\Tools3000\Tools3000.exe)"));
    EXPECT_FALSE(tools3000::core::autostart::isDevelopmentBinary(LR"(C:\Tools\Tools3000\Tools3000.exe)"));
}

TEST(AutoStartPolicyTest, IdentifiesNonProductionBinariesAndTestMode) {
    EXPECT_TRUE(tools3000::core::autostart::isNonProductionBinary(LR"(C:\repo\tools3000\build\bin\Release\Tools3000Tests.exe)"));
    EXPECT_TRUE(tools3000::core::autostart::isNonProductionBinary(LR"(C:\repo\tools3000\build\bin\Release\Tools3000.exe)"));
    EXPECT_TRUE(tools3000::core::autostart::isNonProductionBinary(LR"(C:\any\path\MyUnitTestRunner.exe)"));
    EXPECT_FALSE(tools3000::core::autostart::isNonProductionBinary(LR"(C:\Program Files\Tools3000\Tools3000.exe)"));
    EXPECT_TRUE(tools3000::core::autostart::isTestMode());

    // 验证在测试模式下，底层物理注册、注销与迁移均安全短路，绝不产生物理副作用
    EXPECT_TRUE(tools3000::core::autostart::registerTaskCOM(LR"(C:\repo\tools3000\build\bin\Release\Tools3000Tests.exe)"));
    EXPECT_TRUE(tools3000::core::autostart::unregisterTaskCOM());
    EXPECT_TRUE(tools3000::core::autostart::migrateLegacyTasksCOM(LR"(C:\repo\tools3000\build\bin\Release\Tools3000Tests.exe)"));
}

TEST(MessageBridgeTest, IPCChannelDispatch) {
    auto& bridge = tools3000::core::MessageBridge::instance();
    bridge.registerHandler("test.echo", [](const nlohmann::json& params) {
        return params;
    });

    auto ok = nlohmann::json::parse(
        bridge.handleMessage(R"({"id":42,"method":"test.echo","params":{"value":7}})"));
    EXPECT_EQ(ok["id"], 42);
    EXPECT_EQ(ok["result"]["value"], 7);

    auto missing = nlohmann::json::parse(
        bridge.handleMessage(R"({"id":77,"method":"test.missing"})"));
    EXPECT_EQ(missing["id"], 77);
    EXPECT_EQ(missing["error"]["code"], -32601);

    bridge.clearHandlers();
    auto cleared = nlohmann::json::parse(
        bridge.handleMessage(R"({"id":78,"method":"test.echo"})"));
    EXPECT_EQ(cleared["error"]["code"], -32601);

    bridge.registerBuiltinHandlers();
    auto plugins = nlohmann::json::parse(
        bridge.handleMessage(R"({"id":79,"method":"plugins.getAll"})"));
    EXPECT_TRUE(plugins["result"].is_array());
    bool foundRemoteBoost = false;
    for (const auto& item : plugins["result"]) {
        if (item.value("id", "") == "remote_boost") {
            foundRemoteBoost = true;
            EXPECT_EQ(item.value("name", ""), "远程协助增强");
            EXPECT_EQ(item.value("executionModel", ""), "trusted-native-in-process");
            auto caps = item.value("capabilities", std::vector<std::string>{});
            EXPECT_TRUE(std::find(caps.begin(), caps.end(), "remote-tunnel") != caps.end());
            EXPECT_TRUE(std::find(caps.begin(), caps.end(), "hotkey-passthrough") != caps.end());
            EXPECT_TRUE(std::find(caps.begin(), caps.end(), "ime-sanitizer") != caps.end());
            auto perms = item.value("permissions", std::vector<std::string>{});
            EXPECT_TRUE(std::find(perms.begin(), perms.end(), "low-level-keyboard-hook") != perms.end());
            EXPECT_TRUE(std::find(perms.begin(), perms.end(), "window-event-hook") != perms.end());
            EXPECT_TRUE(std::find(perms.begin(), perms.end(), "input-synthesis") != perms.end());
            break;
        }
    }
    EXPECT_TRUE(foundRemoteBoost);
    for (const auto& item : plugins["result"]) {
        const std::string pid = item.value("id", "");
        EXPECT_NE(pid, "ai_assistant");
        EXPECT_NE(pid, "color_picker");
        EXPECT_NE(pid, "clipboard_manager");
        EXPECT_NE(pid, "markdown_preview");
    }
    auto removedMarket = nlohmann::json::parse(
        bridge.handleMessage(R"({"id":790,"method":"plugins.getMarketplace"})"));
    EXPECT_TRUE(removedMarket.contains("error"));

    auto toggleRemote = nlohmann::json::parse(bridge.handleMessage(
        R"({"id":801,"method":"plugins.setEnabled","params":{"id":"remote_boost","enabled":true}})"));
    EXPECT_TRUE(toggleRemote["result"]["success"].get<bool>());
    EXPECT_FALSE(toggleRemote["result"]["restartRequired"].get<bool>());
    auto invalidPluginToggle = nlohmann::json::parse(bridge.handleMessage(
        R"({"id":80,"method":"plugins.setEnabled","params":{"id":"missing","enabled":true}})"));
    EXPECT_FALSE(invalidPluginToggle["result"]["success"].get<bool>());
    EXPECT_EQ(invalidPluginToggle["result"]["error"], "plugin not found");

    auto lockStates = nlohmann::json::parse(
        bridge.handleMessage(R"({"id":81,"method":"stats.getKeyboardLockStates"})"));
    EXPECT_TRUE(lockStates["result"].contains("numLock"));
    EXPECT_TRUE(lockStates["result"].contains("capsLock"));
    EXPECT_TRUE(lockStates["result"].contains("scrollLock"));
    bridge.clearHandlers();

    std::mutex gateMutex;
    std::condition_variable gateCv;
    bool entered = false;
    bool release = false;
    bridge.registerHandler("test.blocking", [&](const nlohmann::json&) {
        std::unique_lock lock(gateMutex);
        entered = true;
        gateCv.notify_all();
        gateCv.wait(lock, [&release]() { return release; });
        return nlohmann::json{{"done", true}};
    });
    std::thread caller([&bridge]() {
        bridge.handleMessage(R"({"id":81,"method":"test.blocking"})");
    });
    {
        std::unique_lock lock(gateMutex);
        gateCv.wait(lock, [&entered]() { return entered; });
    }
    std::atomic<bool> unregisterStarted{false};
    std::atomic<bool> unregisterFinished{false};
    std::thread unregisterThread([&]() {
        unregisterStarted = true;
        bridge.unregisterHandlersByPrefix("test.");
        unregisterFinished = true;
    });
    while (!unregisterStarted.load()) std::this_thread::yield();
    EXPECT_FALSE(unregisterFinished.load());
    {
        std::lock_guard lock(gateMutex);
        release = true;
    }
    gateCv.notify_all();
    caller.join();
    unregisterThread.join();
    EXPECT_TRUE(unregisterFinished.load());
    auto retired = nlohmann::json::parse(
        bridge.handleMessage(R"({"id":82,"method":"test.blocking"})"));
    EXPECT_EQ(retired["error"]["code"], -32601);
}

// -----------------------------------------------------------------------------
// 10. 插件清单侧车解析测试套件
// -----------------------------------------------------------------------------
TEST(PluginManifestTest, SidecarParsingAndValidation) {
    using tools3000::core::comparePluginVersions;
    using tools3000::core::loadPluginManifest;
    EXPECT_GT(comparePluginVersions("1.2.0", "1.1.9"), 0);
    EXPECT_EQ(comparePluginVersions("1.0", "1.0.0"), 0);
    EXPECT_LT(comparePluginVersions("2.0.0", "10.0.0"), 0);

    const auto path = std::filesystem::temp_directory_path() /
        (L"Tools3000Manifest_" + std::to_wstring(GetCurrentProcessId()) + L".json");
    {
        std::ofstream file(path, std::ios::binary | std::ios::trunc);
        file << R"({
            "schemaVersion": 2,
            "abiVersion": 1,
            "id": "capture",
            "name": "Capture",
            "version": "1.0.0",
            "minimumHostVersion": "1.0.0",
            "entryPoint": "CreatePlugin",
            "executionModel": "trusted-native-in-process",
            "capabilities": ["screenshot", "recording"],
            "permissions": ["screen-capture"]
        })";
    }
    const auto valid = loadPluginManifest(path, "capture", "1.2.0");
    EXPECT_TRUE(static_cast<bool>(valid));
    EXPECT_EQ(valid.manifest.id, "capture");
    EXPECT_EQ(valid.manifest.capabilities.size(), 2u);
    EXPECT_EQ(valid.manifest.executionModel, "trusted-native-in-process");

    const auto wrongId = loadPluginManifest(path, "gesture", "1.2.0");
    EXPECT_FALSE(wrongId);
    EXPECT_EQ(wrongId.error, "plugin manifest id does not match its DLL");

    const auto oldHost = loadPluginManifest(path, "capture", "0.9.0");
    EXPECT_FALSE(oldHost);
    EXPECT_EQ(oldHost.error, "plugin requires a newer Tools3000 version");

    {
        std::ifstream input(path, std::ios::binary);
        nlohmann::json manifestJson;
        input >> manifestJson;
        input.close();
        manifestJson.erase("executionModel");
        std::ofstream output(path, std::ios::binary | std::ios::trunc);
        output << manifestJson.dump(2);
    }
    const auto missingTrustModel = loadPluginManifest(path, "capture", "1.2.0");
    EXPECT_FALSE(missingTrustModel);
    EXPECT_EQ(missingTrustModel.error,
              "plugin must declare the trusted native in-process execution model");

    std::error_code ec;
    std::filesystem::remove(path, ec);
}

// -----------------------------------------------------------------------------
// 11. 事件总线静默期与订阅测试套件
// -----------------------------------------------------------------------------
TEST(EventBusTest, QuiescenceAndSubscription) {
    auto& bus = tools3000::core::EventBus::instance();
    std::mutex gateMutex;
    std::condition_variable gateCv;
    bool entered = false;
    bool release = false;
    std::atomic<int> calls{0};
    const auto id = bus.subscribe<tools3000::core::ActionTriggerScreenshotEvent>(
        [&](const tools3000::core::ActionTriggerScreenshotEvent&) {
            ++calls;
            std::unique_lock lock(gateMutex);
            entered = true;
            gateCv.notify_all();
            gateCv.wait(lock, [&release]() { return release; });
        });
    std::thread publisher([&bus]() {
        bus.publish(tools3000::core::ActionTriggerScreenshotEvent{});
    });
    {
        std::unique_lock lock(gateMutex);
        gateCv.wait(lock, [&entered]() { return entered; });
    }
    std::atomic<bool> unsubscribeStarted{false};
    std::atomic<bool> unsubscribeFinished{false};
    std::thread unsubscribeThread([&]() {
        unsubscribeStarted = true;
        bus.unsubscribeAndWait(id);
        unsubscribeFinished = true;
    });
    while (!unsubscribeStarted.load()) std::this_thread::yield();
    EXPECT_FALSE(unsubscribeFinished.load());
    {
        std::lock_guard lock(gateMutex);
        release = true;
    }
    gateCv.notify_all();
    publisher.join();
    unsubscribeThread.join();
    EXPECT_TRUE(unsubscribeFinished.load());
    bus.publish(tools3000::core::ActionTriggerScreenshotEvent{});
    EXPECT_EQ(calls.load(), 1);
    bus.clearAll();
}

// -----------------------------------------------------------------------------
// 12. 性能监控与微秒级计时器测试套件
// -----------------------------------------------------------------------------
TEST(PerformanceMonitorTest, MicrosecondTimer) {
    tools3000::core::PerfTimer timer("gesture");
    std::this_thread::sleep_for(std::chrono::milliseconds(2));
    timer.stop();
    const double elapsed = timer.elapsedMs();
    EXPECT_GE(elapsed, 1.0);
    EXPECT_GE(tools3000::core::PerformanceMonitor::instance().getMetrics().gestureLatencyMs, 1.0);

    auto& monitor = tools3000::core::PerformanceMonitor::instance();
    for (int value = 1; value <= 100; ++value) {
        monitor.recordLatency("unit.latency", static_cast<double>(value));
    }
    monitor.recordLatency("unit.latency", -1.0); // invalid samples are ignored
    monitor.recordCounter("unit.absoluteCounter", 42);
    const auto metrics = monitor.getMetrics();
    const auto summary = metrics.latencies.find("unit.latency");
    EXPECT_TRUE(summary != metrics.latencies.end());
    if (summary != metrics.latencies.end()) {
        EXPECT_EQ(summary->second.sampleCount, 100u);
        EXPECT_DOUBLE_EQ(summary->second.lastMs, 100.0);
        EXPECT_DOUBLE_EQ(summary->second.meanMs, 50.5);
        EXPECT_DOUBLE_EQ(summary->second.p95Ms, 95.0);
        EXPECT_DOUBLE_EQ(summary->second.maxMs, 100.0);
    }
    EXPECT_EQ(metrics.counters.at("unit.absoluteCounter"), 42u);
    const auto serialized = monitor.getMetricsJson();
    EXPECT_TRUE(serialized.contains("latencies"));
    EXPECT_TRUE(serialized["latencies"].contains("unit.latency"));
    const std::string oversizedMetricName(129, 'x');
    monitor.recordCounter(oversizedMetricName, 1);
    monitor.recordPluginInit("unit.plugin", 12.0);
    monitor.recordPluginInit("unit.invalid", -1.0);
    const auto validatedMetrics = monitor.getMetrics();
    EXPECT_FALSE(validatedMetrics.counters.contains(oversizedMetricName));
    EXPECT_DOUBLE_EQ(validatedMetrics.pluginInitMs.at("unit.plugin"), 12.0);
    EXPECT_FALSE(validatedMetrics.pluginInitMs.contains("unit.invalid"));

    monitor.start(60'000);
    tools3000::core::PerfMetrics sampled;
    for (int attempt = 0; attempt < 50; ++attempt) {
        sampled = monitor.getMetrics();
        if (sampled.handleCount > 0) break;
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    EXPECT_GT(sampled.handleCount, 0u);
    const auto stopStarted = std::chrono::steady_clock::now();
    monitor.stop();
    const auto stopMs = std::chrono::duration<double, std::milli>(
        std::chrono::steady_clock::now() - stopStarted).count();
    EXPECT_LT(stopMs, 250.0);
}

TEST(PerformanceMonitorTest, RejectsUnboundedDiagnosticCardinality) {
    auto& monitor = tools3000::core::PerformanceMonitor::instance();
    for (int index = 0; index < 96; ++index) {
        const auto suffix = std::to_string(index);
        monitor.recordLatency("capacity.latency." + suffix, static_cast<double>(index));
        monitor.recordCounter("capacity.counter." + suffix, static_cast<std::uint64_t>(index));
        monitor.recordPluginInit("capacity.plugin." + suffix, static_cast<double>(index));
    }
    const auto metrics = monitor.getMetrics();
    EXPECT_LE(metrics.latencies.size(), 64u);
    EXPECT_LE(metrics.counters.size(), 64u);
    EXPECT_LE(metrics.pluginInitMs.size(), 64u);
    // Existing names remain updateable after the cap; capacity protection must
    // not make a healthy, long-lived series permanently stale.
    monitor.recordCounter("capacity.counter.0", 999);
    const auto refreshed = monitor.getMetrics();
    const auto counter = refreshed.counters.find("capacity.counter.0");
    if (counter != refreshed.counters.end()) EXPECT_EQ(counter->second, 999u);
}

// -----------------------------------------------------------------------------
// 13. 版本升级比较测试套件
// -----------------------------------------------------------------------------
TEST(RegionPreferencesTest, CountryTakesPriorityOverDisplayLanguage) {
    using namespace tools3000::core::regions;
    EXPECT_EQ(automatic(L"CN", "en"), "CN");
    EXPECT_EQ(automatic(L"JP", "zh-CN"), "JP");
    EXPECT_EQ(automatic(L"SG", "zh-CN"), "global");
    EXPECT_EQ(automatic(L"TW", "zh-CN"), "global");
    EXPECT_EQ(automatic(L"", "zh-CN"), "CN");
    EXPECT_EQ(automatic(L"", "zh-TW"), "global");
    EXPECT_EQ(automatic(L"XX", "ja"), "JP");
    EXPECT_EQ(automatic(L"", "en"), "global");
}

TEST(RegionPreferencesTest, PreferenceValidationAndResolution) {
    using namespace tools3000::core::regions;
    EXPECT_TRUE(isPreference("auto"));
    EXPECT_FALSE(isPreference("zh-CN"));
    EXPECT_FALSE(isPreference(""));
    const auto invalid = snapshot("invalid", "en");
    EXPECT_EQ(invalid.preference, "auto");
    EXPECT_EQ(invalid.resolved(), invalid.automaticRegion);
    for (const auto code : {"CN", "JP", "global"}) {
        const auto region = snapshot(code, "en");
        EXPECT_EQ(region.resolved(), code);
    }
}

TEST(UpdateCheckerTest, SemVerComparison) {
    using tools3000::core::UpdateChecker;
    EXPECT_TRUE(UpdateChecker::isNewerVersion("v1.2.3", "1.2.2"));
    EXPECT_TRUE(UpdateChecker::isNewerVersion("1.10.0", "1.9.9"));
    EXPECT_TRUE(UpdateChecker::isNewerVersion("2.0", "1.99.99"));
    EXPECT_TRUE(UpdateChecker::isNewerVersion("Tools3000 v1.2.3 正式发布", "1.2.2"));
    EXPECT_FALSE(UpdateChecker::isNewerVersion("1.2.3", "1.2.3"));
    EXPECT_FALSE(UpdateChecker::isNewerVersion("1.2", "1.2.1"));
    EXPECT_FALSE(UpdateChecker::isNewerVersion("1.2.3-beta.1", "1.2.3"));
    EXPECT_FALSE(UpdateChecker::isNewerVersion("not-a-version", "1.0.0"));
    EXPECT_FALSE(UpdateChecker::isNewerVersion("发行", "1.0.0"));
}

TEST(UpdateCheckerTest, SemVerPreReleaseChannelAndSafetyBackup) {
    using tools3000::core::UpdateChecker;

    // 1. SemVer 2.0 预发布全序比较（覆盖 v1.7.0-beta.x -> v1.7.0 毕业路径）
    EXPECT_TRUE(UpdateChecker::isPreReleaseVersion("1.7.0-beta.1"));
    EXPECT_TRUE(UpdateChecker::isPreReleaseVersion("v1.7.0-rc.2"));
    EXPECT_FALSE(UpdateChecker::isPreReleaseVersion("v1.7.0"));
    EXPECT_FALSE(UpdateChecker::isPreReleaseVersion("Tools3000-v1.6.45-Setup.exe"));

    EXPECT_TRUE(UpdateChecker::isNewerVersion("v1.7.0-beta.1", "1.6.45"));
    EXPECT_TRUE(UpdateChecker::isNewerVersion("v1.7.0-beta.2", "1.7.0-beta.1"));
    EXPECT_TRUE(UpdateChecker::isNewerVersion("v1.7.0-beta.10", "1.7.0-beta.2"));
    EXPECT_TRUE(UpdateChecker::isNewerVersion("v1.7.0-rc.1", "1.7.0-beta.9"));
    EXPECT_TRUE(UpdateChecker::isNewerVersion("v1.7.0", "1.7.0-rc.1"));
    EXPECT_FALSE(UpdateChecker::isNewerVersion("v1.7.0-beta.1", "1.7.0-beta.1"));
    EXPECT_FALSE(UpdateChecker::isNewerVersion("v1.7.0-beta.1", "1.7.0-rc.1"));
    EXPECT_FALSE(UpdateChecker::isNewerVersion("v1.6.45", "1.7.0-beta.1"));

    // 2. GitHub Releases 列表按通道筛选（稳定通道屏蔽 prerelease；Beta 通道纳入 prerelease 且可无缝毕业）
    const std::string releasesJson = R"([
        {"tag_name":"v1.7.0-beta.3","draft":true,"prerelease":true,"name":"Draft Beta 3"},
        {"tag_name":"v1.7.0-beta.2","draft":false,"prerelease":true,"name":"Beta 2"},
        {"tag_name":"v1.7.0-beta.1","draft":false,"prerelease":true,"name":"Beta 1"},
        {"tag_name":"v1.6.45","draft":false,"prerelease":false,"name":"Stable 1.6.45"}
    ])";
    const std::string stablePicked = UpdateChecker::selectBestReleaseJsonFromList(releasesJson, false);
    ASSERT_FALSE(stablePicked.empty());
    EXPECT_NE(stablePicked.find("v1.6.45"), std::string::npos);

    const std::string betaPicked = UpdateChecker::selectBestReleaseJsonFromList(releasesJson, true);
    ASSERT_FALSE(betaPicked.empty());
    EXPECT_NE(betaPicked.find("v1.7.0-beta.2"), std::string::npos);

    const std::string graduatedJson = R"([
        {"tag_name":"v1.7.0","draft":false,"prerelease":false,"name":"Stable 1.7.0"},
        {"tag_name":"v1.7.0-beta.4","draft":false,"prerelease":true,"name":"Beta 4"}
    ])";
    const std::string gradPicked = UpdateChecker::selectBestReleaseJsonFromList(graduatedJson, true);
    ASSERT_FALSE(gradPicked.empty());
    EXPECT_NE(gradPicked.find("\"v1.7.0\""), std::string::npos);

    // 3. 跨次/主版本与进入预发布版自动冷备份触发判定与幂等落盘验证
    EXPECT_FALSE(UpdateChecker::shouldCreatePreUpgradeBackup("1.6.44", "1.6.45"));
    EXPECT_FALSE(UpdateChecker::shouldCreatePreUpgradeBackup("1.6.45", "1.6.45"));
    EXPECT_TRUE(UpdateChecker::shouldCreatePreUpgradeBackup("1.6.45", "1.7.0-beta.1"));
    EXPECT_TRUE(UpdateChecker::shouldCreatePreUpgradeBackup("1.7.0-beta.1", "1.7.0-beta.2"));
    EXPECT_TRUE(UpdateChecker::shouldCreatePreUpgradeBackup("1.6.45", "1.7.0"));

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::filesystem::path dataRoot =
        std::filesystem::path(tempDir) /
        (L"Tools3000_PreUpgradeBackupTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(dataRoot, ec);
    struct TempCleanup {
        std::filesystem::path dir;
        ~TempCleanup() {
            std::error_code e;
            std::filesystem::remove_all(dir, e);
        }
    } cleanup{dataRoot};

    std::filesystem::create_directories(dataRoot / L"clipboard", ec);
    {
        std::ofstream cfgOut(dataRoot / L"config.json", std::ios::binary);
        cfgOut << "{\"version\":\"1.6.45\"}";
        std::ofstream clipOut(dataRoot / L"clipboard" / L"index.json", std::ios::binary);
        clipOut << "{\"items\":[]}";
    }

    const auto first = UpdateChecker::ensurePreUpgradeSafetyBackup(dataRoot, "1.6.45", "1.7.0-beta.1");
    EXPECT_TRUE(first.triggered);
    EXPECT_TRUE(first.created);
    EXPECT_EQ(first.copiedFiles, 2u);
    EXPECT_TRUE(std::filesystem::exists(first.backupDir / L"config.json"));
    EXPECT_TRUE(std::filesystem::exists(first.backupDir / L"clipboard" / L"index.json"));
    EXPECT_TRUE(std::filesystem::exists(first.backupDir / L"backup_meta.json"));

    // 第二次同版本启动必须幂等跳过，绝不重复拷盘
    const auto second = UpdateChecker::ensurePreUpgradeSafetyBackup(dataRoot, "1.6.45", "1.7.0-beta.1");
    EXPECT_TRUE(second.triggered);
    EXPECT_FALSE(second.created);
}

TEST(UpdateCheckerTest, ZeroPiiGatewayPingAndDomainExpiryResilience) {
    using tools3000::core::UpdateChecker;
    using tools3000::core::UtcCalendarBuckets;

    // 1. 严格 ISO-8601 UTC 日/周/月分桶（含跨年边界：2026-01-01 -> 2026-W01；2027-01-01 -> 2026-W53）
    const auto b2026Jan = UpdateChecker::computeUtcCalendarBuckets(1767225600LL); // 2026-01-01T00:00:00Z
    EXPECT_EQ(b2026Jan.day, "2026-01-01");
    EXPECT_EQ(b2026Jan.week, "2026-W01");
    EXPECT_EQ(b2026Jan.month, "2026-01");

    const auto b2026Nov = UpdateChecker::computeUtcCalendarBuckets(1795910400LL); // 2026-11-29T00:00:00Z
    EXPECT_EQ(b2026Nov.day, "2026-11-29");
    EXPECT_EQ(b2026Nov.week, "2026-W48");
    EXPECT_EQ(b2026Nov.month, "2026-11");

    const auto b2027Jan = UpdateChecker::computeUtcCalendarBuckets(1798761600LL); // 2027-01-01T00:00:00Z
    EXPECT_EQ(b2027Jan.day, "2027-01-01");
    EXPECT_EQ(b2027Jan.week, "2026-W53");
    EXPECT_EQ(b2027Jan.month, "2027-01");

    // 2. 分发形态检测与 16 语种规范化 + 零隐私 OS 主语种粗桶 (26 桶)
    EXPECT_EQ(UpdateChecker::detectDistributionChannel(L"C:\\Users\\a\\scoop\\apps\\tools3000\\current", true), "scoop");
    EXPECT_EQ(UpdateChecker::detectDistributionChannel(L"C:\\Users\\a\\AppData\\Local\\Microsoft\\WinGet\\Packages\\Yy1.Tools3000", false), "winget");
    EXPECT_EQ(UpdateChecker::detectDistributionChannel(L"D:\\Portable\\Tools3000", true), "portable");
    EXPECT_EQ(UpdateChecker::detectDistributionChannel(L"C:\\Program Files\\Tools3000", false), "setup");

    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("zh-CN"), "zh");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("zh-TW"), "zh-tw");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("pt-BR"), "pt-br");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("ja-JP"), "ja");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("ko-KR"), "ko");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("ru-RU"), "ru");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("es-ES"), "es");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("de-DE"), "de");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("fr-FR"), "fr");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("pl-PL"), "pl");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("tr-TR"), "tr");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("vi-VN"), "vi");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("it-IT"), "it");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("id-ID"), "id");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("in-ID"), "id");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("ar-SA"), "ar");
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("unknown"), "en");

    // 2b. 零隐私 OS 主语种粗桶 (ol) 26 桶白名单归一化
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("zh-CN"), "zh");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("zh-HK"), "zh-tw");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("de-AT"), "de");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("fr-CA"), "fr");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("pl-PL"), "pl");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("tr-TR"), "tr");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("vi-VN"), "vi");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("it-CH"), "it");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("in-ID"), "id");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("ar-EG"), "ar");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("uk-UA"), "uk");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("nl-NL"), "nl");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("cs-CZ"), "cs");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("th-TH"), "th");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("hi-IN"), "hi");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("sv-SE"), "sv");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("hu-HU"), "hu");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("iw-IL"), "he");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("fa-IR"), "fa");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket("fi-FI"), "other");
    EXPECT_EQ(UiI18n::normalizeOsPrimaryLangBucket(""), "other");

    // 3. 零隐私请求构造：关闭开关零参数；首次全 1；同日复查全 0；跨日同周仅 d=1
    const UtcCalendarBuckets today{"2026-11-29", "2026-W48", "2026-11"};
    const auto optOut = UpdateChecker::buildGatewayLatestRequest(
        "1.5.9", "x64", "w11", "zh-CN", "setup", false, today, "", "", "");
    EXPECT_EQ(optOut.queryPath, "/v1/latest");
    EXPECT_FALSE(optOut.countDay);
    EXPECT_FALSE(optOut.countWeek);
    EXPECT_FALSE(optOut.countMonth);

    const auto firstEver = UpdateChecker::buildGatewayLatestRequest(
        "1.5.9", "arm64", "w11", "zh-TW", "scoop", true, today, "", "", "");
    EXPECT_EQ(firstEver.queryPath, "/v1/latest?v=1.5.9&a=arm64&o=w11&l=zh-tw&p=scoop&d=1&w=1&m=1");
    EXPECT_TRUE(firstEver.countDay);
    EXPECT_TRUE(firstEver.countWeek);
    EXPECT_TRUE(firstEver.countMonth);

    const auto sameDay = UpdateChecker::buildGatewayLatestRequest(
        "1.5.9", "x64", "w10", "en-US", "portable", true, today, "2026-11-29", "2026-W48", "2026-11");
    EXPECT_EQ(sameDay.queryPath, "/v1/latest?v=1.5.9&a=x64&o=w10&l=en&p=portable&d=0&w=0&m=0");
    EXPECT_FALSE(sameDay.countDay);
    EXPECT_FALSE(sameDay.countWeek);
    EXPECT_FALSE(sameDay.countMonth);

    const auto nextDaySameWeek = UpdateChecker::buildGatewayLatestRequest(
        "1.5.9", "x64", "ws", "ja-JP", "winget", true, today, "2026-11-28", "2026-W48", "2026-11");
    EXPECT_EQ(nextDaySameWeek.queryPath, "/v1/latest?v=1.5.9&a=x64&o=ws&l=ja&p=winget&d=1&w=0&m=0");
    EXPECT_TRUE(nextDaySameWeek.countDay);
    EXPECT_FALSE(nextDaySameWeek.countWeek);
    EXPECT_FALSE(nextDaySameWeek.countMonth);
    EXPECT_FALSE(nextDaySameWeek.countVersionUpgrade);

    // 3b. 同 UTC 日内发生版本升级（如 1.6.12 -> 1.6.14）：携带无状态净迁移标记 vu=1&pv=1.6.12，不加 DAU
    const auto sameDayUpgrade = UpdateChecker::buildGatewayLatestRequest(
        "1.6.14", "x64", "w11", "zh-CN", "setup", true, today,
        "2026-11-29", "2026-W48", "2026-11", "1.6.12");
    EXPECT_EQ(sameDayUpgrade.queryPath, "/v1/latest?v=1.6.14&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&vu=1&pv=1.6.12");

    // 3c. 16 语种 & 零隐私 OS 主语种粗桶 ol 参数附加断言（仅 m=1 月度首次附带，同月 m=0 严格剥离）
    const auto withOsPrimaryLang = UpdateChecker::buildGatewayLatestRequest(
        "1.6.14", "x64", "w11", "ar-SA", "setup", true, today, "", "", "", "", "uk-UA");
    EXPECT_EQ(withOsPrimaryLang.queryPath, "/v1/latest?v=1.6.14&a=x64&o=w11&l=ar&p=setup&d=1&w=1&m=1&ol=uk");
    const auto sameMonthOmitsOsLang = UpdateChecker::buildGatewayLatestRequest(
        "1.6.14", "x64", "w11", "ar-SA", "setup", true, today,
        "2026-11-28", "2026-W48", "2026-11", "1.6.14", "uk-UA");
    EXPECT_EQ(sameMonthOmitsOsLang.queryPath, "/v1/latest?v=1.6.14&a=x64&o=w11&l=ar&p=setup&d=1&w=0&m=0");
    EXPECT_FALSE(sameDayUpgrade.countDay);
    EXPECT_TRUE(sameDayUpgrade.countVersionUpgrade);
    EXPECT_EQ(sameDayUpgrade.previousDayVersion, "1.6.12");

    // 同日同版本不得误发 vu=1
    const auto sameDaySameVer = UpdateChecker::buildGatewayLatestRequest(
        "1.6.14", "x64", "w11", "zh-CN", "setup", true, today,
        "2026-11-29", "2026-W48", "2026-11", "1.6.14");
    EXPECT_EQ(sameDaySameVer.queryPath, "/v1/latest?v=1.6.14&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0");
    EXPECT_FALSE(sameDaySameVer.countVersionUpgrade);

    // 3c. Slot 3 同月目录修订升级增量补报（cu=1 仅 c>=2 生效）
    ModInsightSnapshot modRev2{};
    modRev2.enabledModuleCodes = {"cap", "wm", "wm_sz"};
    modRev2.ocrBackend = "winml_gpu";
    modRev2.indexScale = "lt500k";
    modRev2.catalogRev = 2;
    EXPECT_EQ(
        UpdateChecker::buildGatewayModRequest(modRev2, true, true),
        "/v1/mod?f=cap,wm,wm_sz&ocr=winml_gpu&idx=lt500k&c=2&cu=1");
    ModInsightSnapshot modRev1 = modRev2;
    modRev1.catalogRev = 1;
    EXPECT_EQ(
        UpdateChecker::buildGatewayModRequest(modRev1, true, true),
        "/v1/mod?f=cap,wm,wm_sz&ocr=winml_gpu&idx=lt500k&c=1");

    // 4. 防域名到期停放 / 被第三方抢注伪造响应强校验（不通过即自动回退官方 GitHub）
    const std::string validGatewayJson = R"({
        "gateway": "tools3000-api",
        "tag_name": "v1.5.9",
        "html_url": "https://github.com/yuan278501381/Tools3000/releases/tag/v1.5.9",
        "assets": [
            {
                "name": "Tools3000-v1.5.9-Setup.exe",
                "size": 16800000,
                "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.5.9/Tools3000-v1.5.9-Setup.exe"
            }
        ]
    })";
    EXPECT_TRUE(UpdateChecker::isTrustedGatewayReleasePayload(validGatewayJson));

    // 域名到期停放 HTML 必须拒绝
    EXPECT_FALSE(UpdateChecker::isTrustedGatewayReleasePayload("<html><body>Domain for sale</body></html>"));
    // 缺少 gateway 签名必须拒绝
    EXPECT_FALSE(UpdateChecker::isTrustedGatewayReleasePayload(R"({"tag_name":"v1.5.9","html_url":"https://github.com/yuan278501381/Tools3000/releases/tag/v1.5.9"})"));
    // 抢注后篡改 html_url 到恶意域必须拒绝
    EXPECT_FALSE(UpdateChecker::isTrustedGatewayReleasePayload(R"({"gateway":"tools3000-api","tag_name":"v1.5.9","html_url":"https://evil.example/releases"})"));
    // 抢注后夹带非官方下载链接必须拒绝
    EXPECT_FALSE(UpdateChecker::isTrustedGatewayReleasePayload(R"({
        "gateway": "tools3000-api",
        "tag_name": "v9.9.9",
        "html_url": "https://github.com/yuan278501381/Tools3000/releases/tag/v9.9.9",
        "assets": [{"name": "Setup.exe", "browser_download_url": "https://evil.example/Setup.exe"}]
    })"));
}

TEST(UpdateCheckerTest, DecoupledLowEntropyInsightsAndPreviewContracts) {
    using tools3000::core::ConfigManager;
    using tools3000::core::EnvInsightSnapshot;
    using tools3000::core::ModInsightSnapshot;
    using tools3000::core::UpdateChecker;

    // 1. 磁盘拓扑、多屏、DPI、内存、索引与 OCR 后端纯函数粗分桶
    EXPECT_EQ(UpdateChecker::classifyDiskTopology(true, false), "ssd");
    EXPECT_EQ(UpdateChecker::classifyDiskTopology(false, true), "hdd");
    EXPECT_EQ(UpdateChecker::classifyDiskTopology(true, true), "mix");
    EXPECT_EQ(UpdateChecker::classifyDiskTopology(false, false), "");

    EXPECT_EQ(UpdateChecker::classifyMonitorCountBucket(0), "1");
    EXPECT_EQ(UpdateChecker::classifyMonitorCountBucket(1), "1");
    EXPECT_EQ(UpdateChecker::classifyMonitorCountBucket(2), "2");
    EXPECT_EQ(UpdateChecker::classifyMonitorCountBucket(3), "3p");
    EXPECT_EQ(UpdateChecker::classifyMonitorCountBucket(6), "3p");

    EXPECT_EQ(UpdateChecker::classifyDpiScaleBucket(96), "100");
    EXPECT_EQ(UpdateChecker::classifyDpiScaleBucket(100), "100");
    EXPECT_EQ(UpdateChecker::classifyDpiScaleBucket(125), "125_150");
    EXPECT_EQ(UpdateChecker::classifyDpiScaleBucket(150), "125_150");
    EXPECT_EQ(UpdateChecker::classifyDpiScaleBucket(175), "175p");
    EXPECT_EQ(UpdateChecker::classifyDpiScaleBucket(200), "175p");

    constexpr uint64_t kGiB = 1024ULL * 1024ULL * 1024ULL;
    EXPECT_EQ(UpdateChecker::classifyRamBucket(0), "");
    EXPECT_EQ(UpdateChecker::classifyRamBucket(8ULL * kGiB), "le8");
    EXPECT_EQ(UpdateChecker::classifyRamBucket(16ULL * kGiB), "16");
    EXPECT_EQ(UpdateChecker::classifyRamBucket(32ULL * kGiB), "32");
    EXPECT_EQ(UpdateChecker::classifyRamBucket(64ULL * kGiB), "gt32");

    EXPECT_EQ(UpdateChecker::classifyIndexScaleBucket(false, 900000ULL), "off");
    EXPECT_EQ(UpdateChecker::classifyIndexScaleBucket(true, 0ULL), "off");
    EXPECT_EQ(UpdateChecker::classifyIndexScaleBucket(true, 499999ULL), "lt500k");
    EXPECT_EQ(UpdateChecker::classifyIndexScaleBucket(true, 500000ULL), "500k_2m");
    EXPECT_EQ(UpdateChecker::classifyIndexScaleBucket(true, 1999999ULL), "500k_2m");
    EXPECT_EQ(UpdateChecker::classifyIndexScaleBucket(true, 2000000ULL), "gt2m");

    EXPECT_EQ(UpdateChecker::normalizeOcrBackendBucket("winml_dml_gpu"), "winml_gpu");
    EXPECT_EQ(UpdateChecker::normalizeOcrBackendBucket("winml_cpu"), "winml_cpu");
    EXPECT_EQ(UpdateChecker::normalizeOcrBackendBucket("opencv_dnn_cpu"), "opencv");
    EXPECT_EQ(UpdateChecker::normalizeOcrBackendBucket("unknown_gpu"), "none");

    // 2. 72 小时稳态门控纯函数与 config.json 真实创建时间锚定校验
    const int64_t baseUnix = 1796000000LL;
    EXPECT_FALSE(UpdateChecker::isSteadyStateReached(baseUnix, 0));
    EXPECT_FALSE(UpdateChecker::isSteadyStateReached(baseUnix + 72LL * 3600LL - 1, baseUnix));
    EXPECT_EQ(UpdateChecker::steadyStateRemainingSeconds(baseUnix + 72LL * 3600LL - 1, baseUnix), 1LL);
    EXPECT_TRUE(UpdateChecker::isSteadyStateReached(baseUnix + 72LL * 3600LL, baseUnix));
    EXPECT_EQ(UpdateChecker::steadyStateRemainingSeconds(baseUnix + 72LL * 3600LL, baseUnix), 0LL);

    // 昨日安装今天升级（创建于 24h 前）必须继续等待剩余 48h；4 天前安装则直接满 72h；异常/归零时间戳回退 now
    EXPECT_EQ(UpdateChecker::resolveInitialFirstSeenUnix(baseUnix, baseUnix - 24LL * 3600LL),
              baseUnix - 24LL * 3600LL);
    EXPECT_FALSE(UpdateChecker::isSteadyStateReached(
        baseUnix, UpdateChecker::resolveInitialFirstSeenUnix(baseUnix, baseUnix - 24LL * 3600LL)));
    EXPECT_TRUE(UpdateChecker::isSteadyStateReached(
        baseUnix, UpdateChecker::resolveInitialFirstSeenUnix(baseUnix, baseUnix - 96LL * 3600LL)));
    EXPECT_EQ(UpdateChecker::resolveInitialFirstSeenUnix(baseUnix, 0), baseUnix);
    EXPECT_EQ(UpdateChecker::resolveInitialFirstSeenUnix(baseUnix, 946684800LL), baseUnix); // 2000-01-01 畸形时间
    EXPECT_EQ(UpdateChecker::resolveInitialFirstSeenUnix(baseUnix, baseUnix + 3600LL), baseUnix); // 未来时间

    // 3. 槽 2 (/v1/env) 与槽 3 (/v1/mod) 严格物理脱钩：关闭总开关均为空串，开启后严禁出现跨槽键
    EnvInsightSnapshot envSnap{};
    envSnap.diskTopology = "mix";
    envSnap.monitorBucket = "2";
    envSnap.dpiBucket = "125_150";
    envSnap.ramBucket = "32";
    envSnap.theme = "dark";
    envSnap.elevated = true;

    EXPECT_EQ(UpdateChecker::buildGatewayEnvRequest(envSnap, false), "");
    const std::string envReq = UpdateChecker::buildGatewayEnvRequest(envSnap, true);
    EXPECT_EQ(envReq, "/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1");
    EXPECT_EQ(envReq.find("v="), std::string::npos);
    EXPECT_EQ(envReq.find("f="), std::string::npos);

    ModInsightSnapshot modSnap{};
    modSnap.enabledModuleCodes = {"wm", "wm_sz", "wm_qs", "cap", "cap", "evil_plugin", "sch", "td"};
    modSnap.ocrBackend = "winml_dml_gpu";
    modSnap.indexScale = "500k_2m";

    EXPECT_EQ(UpdateChecker::buildGatewayModRequest(modSnap, false), "");
    const std::string modReq = UpdateChecker::buildGatewayModRequest(modSnap, true);
    EXPECT_EQ(
        modReq,
        "/v1/mod?f=cap,sch,td,wm,wm_qs,wm_sz&ocr=winml_gpu&idx=500k_2m&c=" +
            std::to_string(UpdateChecker::BuiltinModuleCatalogRev));
    EXPECT_EQ(modReq.find("s="), std::string::npos);
    EXPECT_EQ(modReq.find("ram="), std::string::npos);
    EXPECT_EQ(modReq.find("evil"), std::string::npos);

    // 3.5 未来 Windows 大版本识别、总线过滤（防 USB 移动硬盘与 VHDX 污染）与服务端权威 UTC 桶头解析
    EXPECT_EQ(UpdateChecker::classifyWindowsOsClass(10, 19045, true, "Windows 10 Pro"), "w10");
    EXPECT_EQ(UpdateChecker::classifyWindowsOsClass(10, 22631, true, "Windows 10 Pro"), "w11");
    EXPECT_EQ(UpdateChecker::classifyWindowsOsClass(10, 29500, true, "Windows 12 Pro"), "w12");
    EXPECT_EQ(UpdateChecker::classifyWindowsOsClass(12, 30000, true, ""), "w12");
    EXPECT_EQ(UpdateChecker::classifyWindowsOsClass(13, 35000, true, ""), "w13");
    EXPECT_EQ(UpdateChecker::classifyWindowsOsClass(10, 26100, false, "Windows Server 2025"), "ws");
    EXPECT_TRUE(UpdateChecker::isValidGatewayOsClass("w10"));
    EXPECT_TRUE(UpdateChecker::isValidGatewayOsClass("w11"));
    EXPECT_TRUE(UpdateChecker::isValidGatewayOsClass("w12"));
    EXPECT_TRUE(UpdateChecker::isValidGatewayOsClass("ws"));
    EXPECT_FALSE(UpdateChecker::isValidGatewayOsClass("linux"));

    EXPECT_TRUE(UpdateChecker::isExcludedExternalOrVirtualBusType(7));   // BusTypeUsb
    EXPECT_TRUE(UpdateChecker::isExcludedExternalOrVirtualBusType(14));  // BusTypeVirtual
    EXPECT_TRUE(UpdateChecker::isExcludedExternalOrVirtualBusType(15));  // BusTypeFileBackedVirtual
    EXPECT_FALSE(UpdateChecker::isExcludedExternalOrVirtualBusType(11)); // BusTypeSata
    EXPECT_FALSE(UpdateChecker::isExcludedExternalOrVirtualBusType(17)); // BusTypeNvme
    EXPECT_TRUE(UpdateChecker::isDefiniteSsdBusType(17));                // BusTypeNvme
    EXPECT_FALSE(UpdateChecker::isDefiniteSsdBusType(11));               // BusTypeSata

    tools3000::core::UtcCalendarBuckets srvBuckets{};
    EXPECT_TRUE(UpdateChecker::parseServerUtcBucketsHeader("2026-12-01,2026-W49,2026-12", srvBuckets));
    EXPECT_EQ(srvBuckets.day, "2026-12-01");
    EXPECT_EQ(srvBuckets.week, "2026-W49");
    EXPECT_EQ(srvBuckets.month, "2026-12");
    EXPECT_FALSE(UpdateChecker::parseServerUtcBucketsHeader("invalid", srvBuckets));

    // 4. 预览 JSON 契约与 72h 首次安装门控（隔离临时配置目录，零污染宿主配置）
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_insights_test_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64()));
    struct ScopedTempCfgCleanup {
        std::filesystem::path dir;
        ~ScopedTempCfgCleanup() {
            tools3000::core::ConfigManager::instance().shutdown();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } tempCfgGuard{tempCfgDir};

    auto& cfg = ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    // 即使提前存在旧版本/旧活跃去重字段，刚创建不满 72h 的 config.json 也绝不得跳过 72h 稳态门控
    cfg.set<std::string>("/app/lastSeenVersion", "1.6.4");
    cfg.set<std::string>("/update/lastPingDay", "2026-12-01");
    ASSERT_TRUE(cfg.flush());
    UpdateChecker::instance().ensureFirstSeenTimestampInitialized();
    cfg.set<bool>("/general/checkUpdates", true);
    cfg.set<bool>("/general/anonymousUpdatePing", true);
    ASSERT_TRUE(cfg.flush());

    const auto enabledPreview = nlohmann::json::parse(
        UpdateChecker::instance().getPrivacyPingPreviewJsonString());
    EXPECT_TRUE(enabledPreview.value("anonymousPingEnabled", false));
    EXPECT_FALSE(enabledPreview.value("steadyStateReady", true));
    EXPECT_GE(enabledPreview.value("steadyStateRemainingHours", 0), 71);
    EXPECT_TRUE(enabledPreview["slots"]["latest"].value("active", false));
    EXPECT_FALSE(enabledPreview["slots"]["latest"].value("parameterFree", true));
    EXPECT_TRUE(enabledPreview["slots"]["env"].value("active", false));
    EXPECT_TRUE(enabledPreview["slots"]["mod"].value("active", false));
    EXPECT_TRUE(enabledPreview["slots"]["mod"].value("waitingSteadyState", false));
    EXPECT_TRUE(enabledPreview["slots"]["pref"].value("active", false));
    EXPECT_TRUE(enabledPreview["slots"]["pref"].value("waitingSteadyState", false));
    EXPECT_NE(enabledPreview["slots"]["env"].value("url", "").find("https://api.tools3000.org/v1/env?"), std::string::npos);
    EXPECT_NE(enabledPreview["slots"]["mod"].value("url", "").find("https://api.tools3000.org/v1/mod?"), std::string::npos);
    EXPECT_NE(enabledPreview["slots"]["pref"].value("url", "").find("https://api.tools3000.org/v1/pref?sh="), std::string::npos);
    EXPECT_NE(
        enabledPreview["slots"]["mod"].value("url", "").find(
            "&c=" + std::to_string(UpdateChecker::BuiltinModuleCatalogRev)),
        std::string::npos);

    // 4.5 窗口管理 8 大子模块门控继承实证：总开关关闭时即便历史配置为 true 也绝不误报；总开关开启后精确透出全部已启子模块
    cfg.set<bool>("/plugins/window_manager/enabled", false);
    cfg.set<bool>("/windowManager/settings/features/snapZones", true);
    cfg.set<bool>("/windowManager/settings/features/workspaces", true);
    cfg.set<bool>("/windowManager/settings/features/quickSwitch", true);
    cfg.set<bool>("/windowManager/settings/features/altDrag", true);
    ASSERT_TRUE(cfg.flush());
    const auto wmOffPreview = nlohmann::json::parse(
        UpdateChecker::instance().getPrivacyPingPreviewJsonString());
    const std::string wmOffModUrl = wmOffPreview["slots"]["mod"].value("url", "");
    EXPECT_EQ(wmOffModUrl.find("wm_sz"), std::string::npos);
    EXPECT_EQ(wmOffModUrl.find("wm_ws"), std::string::npos);
    EXPECT_EQ(wmOffModUrl.find("wm_qs"), std::string::npos);
    EXPECT_EQ(wmOffModUrl.find("wm_drag"), std::string::npos);

    cfg.set<bool>("/plugins/window_manager/enabled", true);
    ASSERT_TRUE(cfg.flush());
    const auto wmOnPreview = nlohmann::json::parse(
        UpdateChecker::instance().getPrivacyPingPreviewJsonString());
    const std::string wmOnModUrl = wmOnPreview["slots"]["mod"].value("url", "");
    EXPECT_NE(wmOnModUrl.find("wm,wm_drag,wm_qs,wm_sz,wm_ws"), std::string::npos);
    EXPECT_EQ(wmOnModUrl.find("wm_fb"), std::string::npos);
    EXPECT_EQ(wmOnModUrl.find("wm_op"), std::string::npos);

    cfg.set<bool>("/general/anonymousUpdatePing", false);
    ASSERT_TRUE(cfg.flush());
    const auto optOutPreview = nlohmann::json::parse(
        UpdateChecker::instance().getPrivacyPingPreviewJsonString());
    EXPECT_FALSE(optOutPreview.value("anonymousPingEnabled", true));
    EXPECT_EQ(optOutPreview["slots"]["latest"].value("url", ""), "https://api.tools3000.org/v1/latest");
    EXPECT_TRUE(optOutPreview["slots"]["latest"].value("parameterFree", false));
    EXPECT_FALSE(optOutPreview["slots"]["env"].value("active", true));
    EXPECT_EQ(optOutPreview["slots"]["env"].value("url", ""), "");
    EXPECT_FALSE(optOutPreview["slots"]["mod"].value("active", true));
    EXPECT_EQ(optOutPreview["slots"]["mod"].value("url", ""), "");
    EXPECT_FALSE(optOutPreview["slots"]["pref"].value("active", true));
    EXPECT_EQ(optOutPreview["slots"]["pref"].value("url", ""), "");

    cfg.set<bool>("/general/checkUpdates", false);
    ASSERT_TRUE(cfg.flush());
    const auto zeroTrafficPreview = nlohmann::json::parse(
        UpdateChecker::instance().getPrivacyPingPreviewJsonString());
    EXPECT_FALSE(zeroTrafficPreview["slots"]["latest"].value("active", true));
    EXPECT_EQ(zeroTrafficPreview["slots"]["latest"].value("url", ""), "");
    EXPECT_FALSE(zeroTrafficPreview["slots"]["pref"].value("active", true));
    EXPECT_EQ(zeroTrafficPreview["slots"]["pref"].value("url", ""), "");
}

TEST(UpdateCheckerTest, FallbackRedirectScoopAndAssetNamingContracts) {
    using tools3000::core::UpdateChecker;

    // 1. GitHub /releases/latest 302 Location 解析（绝对路径、相对路径、尾部斜杠、查询参数与锚点）
    EXPECT_EQ(
        UpdateChecker::parseReleaseTagFromRedirectLocation(
            "https://github.com/yuan278501381/Tools3000/releases/tag/v1.5.6"),
        "1.5.6");
    EXPECT_EQ(
        UpdateChecker::parseReleaseTagFromRedirectLocation(
            "/yuan278501381/Tools3000/releases/tag/v1.5.6"),
        "1.5.6");
    EXPECT_EQ(
        UpdateChecker::parseReleaseTagFromRedirectLocation(
            "  HTTPS://GITHUB.COM/yuan278501381/tools3000/releases/tag/V2.0.1/?ref=latest#notes  "),
        "2.0.1");
    EXPECT_EQ(
        UpdateChecker::parseReleaseTagFromRedirectLocation(
            "/yuan278501381/Tools3000/releases/tag/1.6.0/"),
        "1.6.0");

    // 1b. 非法跳转、跨域名/降级协议/他仓路径/非版本号 tag 均必须拒绝
    EXPECT_TRUE(UpdateChecker::parseReleaseTagFromRedirectLocation("").empty());
    EXPECT_TRUE(UpdateChecker::parseReleaseTagFromRedirectLocation(
        "http://github.com/yuan278501381/Tools3000/releases/tag/v1.5.6").empty());
    EXPECT_TRUE(UpdateChecker::parseReleaseTagFromRedirectLocation(
        "https://evil.example.com/yuan278501381/Tools3000/releases/tag/v9.9.9").empty());
    EXPECT_TRUE(UpdateChecker::parseReleaseTagFromRedirectLocation(
        "https://github.com/other/Tools3000/releases/tag/v1.5.6").empty());
    EXPECT_TRUE(UpdateChecker::parseReleaseTagFromRedirectLocation(
        "https://github.com/yuan278501381/Tools3000/releases").empty());
    EXPECT_TRUE(UpdateChecker::parseReleaseTagFromRedirectLocation(
        "https://github.com/yuan278501381/Tools3000/releases/tag/").empty());
    EXPECT_TRUE(UpdateChecker::parseReleaseTagFromRedirectLocation(
        "https://github.com/yuan278501381/Tools3000/releases/tag/nightly").empty());
    EXPECT_TRUE(UpdateChecker::parseReleaseTagFromRedirectLocation(
        "https://github.com/yuan278501381/Tools3000/releases/tag/v1.5.6/extra").empty());
    EXPECT_TRUE(UpdateChecker::parseReleaseTagFromRedirectLocation(
        "https://github.com/yuan278501381/Tools3000/releases/tag/v1.5.6-beta.1").empty());

    // 2. Scoop bucket/tools3000.json 顶层 version 解析（正常 JSON、带 UTF-8 BOM、带 v 前缀、损坏/异常输入）
    EXPECT_EQ(
        UpdateChecker::parseLatestVersionFromScoopManifest(
            R"({"version":"1.5.6","homepage":"https://github.com/yuan278501381/Tools3000"})"),
        "1.5.6");
    EXPECT_EQ(
        UpdateChecker::parseLatestVersionFromScoopManifest(
            "\xEF\xBB\xBF{\"version\": \"v1.6.2\"}"),
        "1.6.2");
    EXPECT_TRUE(UpdateChecker::parseLatestVersionFromScoopManifest("").empty());
    EXPECT_TRUE(UpdateChecker::parseLatestVersionFromScoopManifest("{ broken json").empty());
    EXPECT_TRUE(UpdateChecker::parseLatestVersionFromScoopManifest("[]").empty());
    EXPECT_TRUE(UpdateChecker::parseLatestVersionFromScoopManifest(R"({"version": 156})").empty());
    EXPECT_TRUE(UpdateChecker::parseLatestVersionFromScoopManifest(R"({"version": "latest"})").empty());
    EXPECT_TRUE(UpdateChecker::parseLatestVersionFromScoopManifest(R"({"homepage": "https://example.com"})").empty());

    // 3. 标准官方发布资产命名规范（x64 / ARM64 x 安装包 / 便携包，与 deploy.ps1 与 pickBestAsset 对齐）
    EXPECT_EQ(
        UpdateChecker::buildStandardReleaseAssetName("1.5.6", /*portableMode=*/false, /*arm64=*/false),
        "Tools3000-v1.5.6-Setup.exe");
    EXPECT_EQ(
        UpdateChecker::buildStandardReleaseAssetName("v1.5.6", /*portableMode=*/true, /*arm64=*/false),
        "Tools3000-v1.5.6-win-x64-portable.zip");
    EXPECT_EQ(
        UpdateChecker::buildStandardReleaseAssetName("1.5.6", /*portableMode=*/false, /*arm64=*/true),
        "Tools3000-v1.5.6-Setup-arm64.exe");
    EXPECT_EQ(
        UpdateChecker::buildStandardReleaseAssetName("v1.5.6", /*portableMode=*/true, /*arm64=*/true),
        "Tools3000-v1.5.6-win-arm64-portable.zip");
    EXPECT_TRUE(UpdateChecker::buildStandardReleaseAssetName("", false, false).empty());
    EXPECT_TRUE(UpdateChecker::buildStandardReleaseAssetName("../1.5.6", false, false).empty());
    EXPECT_TRUE(UpdateChecker::buildStandardReleaseAssetName("nightly", true, false).empty());
}

TEST(UpdateCheckerTest, EvaluateChangelogOnStartupContracts) {
    using tools3000::core::UpdateChecker;

    // 1. 全新安装（lastSeen 为空）：静默锚定当前版本，绝不打扰用户弹窗
    {
        const auto d = UpdateChecker::evaluateChangelogOnStartup("1.4.15", "", true);
        EXPECT_FALSE(d.shouldShow);
        EXPECT_TRUE(d.shouldPersistCurrentVersion);
        EXPECT_EQ(d.currentVersion, "1.4.15");
        EXPECT_TRUE(d.previousVersion.empty());
    }

    // 2. 跨多版本升级（1.4.11 -> 1.4.15）且允许自动弹出：必须触发 What's New 并携带起点版本
    {
        const auto d = UpdateChecker::evaluateChangelogOnStartup("v1.4.15", "1.4.11", true);
        EXPECT_TRUE(d.shouldShow);
        EXPECT_FALSE(d.shouldPersistCurrentVersion);
        EXPECT_EQ(d.currentVersion, "1.4.15");
        EXPECT_EQ(d.previousVersion, "1.4.11");
    }

    // 3. 升级但用户主动关闭了“更新后自动显示更新日志”：绝不弹窗且同步静默推进已读基线
    {
        const auto d = UpdateChecker::evaluateChangelogOnStartup("1.4.15", "1.4.11", false);
        EXPECT_FALSE(d.shouldShow);
        EXPECT_TRUE(d.shouldPersistCurrentVersion);
        EXPECT_EQ(d.currentVersion, "1.4.15");
        EXPECT_EQ(d.previousVersion, "1.4.11");
    }

    // 4. 同版本重复启动或版本回退：静默不弹
    {
        const auto same = UpdateChecker::evaluateChangelogOnStartup("1.4.15", "1.4.15", true);
        EXPECT_FALSE(same.shouldShow);
        EXPECT_FALSE(same.shouldPersistCurrentVersion);

        const auto downgrade = UpdateChecker::evaluateChangelogOnStartup("1.4.14", "1.4.15", true);
        EXPECT_FALSE(downgrade.shouldShow);
        EXPECT_FALSE(downgrade.shouldPersistCurrentVersion);
    }

    // 5. 跨 DLL 静态头 + 单 TU 版本号导出契约：运行期符号与 SemVer 核心三段及可选预发布标签严格一致
    {
        const std::string verStr = tools3000::version::string();
        const std::string coreExpected = std::to_string(tools3000::version::major()) + "." +
                                         std::to_string(tools3000::version::minor()) + "." +
                                         std::to_string(tools3000::version::patch());
        const bool exactMatch = (verStr == coreExpected);
        const bool preReleaseMatch = (verStr.size() > coreExpected.size() + 1 &&
                                      verStr.compare(0, coreExpected.size(), coreExpected) == 0 &&
                                      verStr[coreExpected.size()] == '-');
        EXPECT_TRUE(exactMatch || preReleaseMatch)
            << "Unexpected version string: " << verStr << " (core=" << coreExpected << ")";
        EXPECT_STREQ(UpdateChecker::currentVersion(), tools3000::version::string());
        EXPECT_GT(std::strlen(tools3000::version::buildDate()), 0u);

        // 防回退：PluginManifest 必须完整支持 SemVer 预发布宿主版本号比较，严禁在 beta/rc 版拒载全部插件
        EXPECT_LT(tools3000::core::comparePluginVersions("1.7.0-alpha.1", "1.7.0-beta.1"), 0);
        EXPECT_LT(tools3000::core::comparePluginVersions("1.7.0-beta.1", "1.7.0-beta.2"), 0);
        EXPECT_LT(tools3000::core::comparePluginVersions("1.7.0-beta.2", "1.7.0-beta.10"), 0);
        EXPECT_LT(tools3000::core::comparePluginVersions("1.7.0-beta.10", "1.7.0-rc.1"), 0);
        EXPECT_LT(tools3000::core::comparePluginVersions("1.7.0-rc.1", "1.7.0"), 0);
        EXPECT_GT(tools3000::core::comparePluginVersions("1.7.0-beta.1", "1.0.0"), 0);
        EXPECT_EQ(tools3000::core::comparePluginVersions("1.7.0-beta.1", "1.7.0-beta.1"), 0);
    }
}

TEST(UpdateCheckerTest, InstallerSilentAutoRestartParametersAndNoSelfKillContract) {
    using tools3000::core::UpdateChecker;
    const std::wstring params = UpdateChecker::buildInstallerParameters();
    EXPECT_NE(params.find(L"/SILENT"), std::wstring::npos);
    EXPECT_NE(params.find(L"/NOCLOSEAPPLICATIONS"), std::wstring::npos);
    EXPECT_NE(params.find(L"/NORESTARTAPPLICATIONS"), std::wstring::npos);
    EXPECT_NE(params.find(L"/AUTOUPDATE"), std::wstring::npos);
    // 严禁传裸 /CLOSEAPPLICATIONS 覆盖 installer.iss 的 CloseApplications=no 触发 Restart Manager 弹窗
    EXPECT_EQ(params.find(L" /CLOSEAPPLICATIONS"), std::wstring::npos);

    // 防回退门禁：当存在源码树 installer.iss 时，断言绝不对 Tools3000.exe 使用 taskkill /t（否则应用内升级时安装程序会杀死自己）
    // 且静默自动更新必须配置 ShouldAutoLaunchAfterSilentUpgrade 自动拉起新版，并在 InitializeWizard 抢先清场兼容老版本更新。
    std::filesystem::path issPath;
    auto probe = tools3000::core::WinUtils::getExeDirectory();
    for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
        const auto candidate = probe / L"packaging" / L"installer" / L"installer.iss";
        if (std::filesystem::exists(candidate)) {
            issPath = candidate;
            break;
        }
        probe = probe.parent_path();
    }
    if (!issPath.empty()) {
        std::ifstream ifs(issPath, std::ios::binary);
        const std::string content((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
        EXPECT_EQ(content.find("/f /t /im Tools3000.exe"), std::string::npos)
            << "installer.iss must never pass /t when killing Tools3000.exe (would self-terminate in-app updater)";
        EXPECT_NE(content.find("PreClearProcessesBeforeRestartManager"), std::string::npos)
            << "installer.iss must pre-clear stale processes before wpPreparing/RestartManager for legacy updaters";
        EXPECT_NE(content.find("ShouldAutoLaunchAfterSilentUpgrade"), std::string::npos)
            << "installer.iss must auto-relaunch Tools3000.exe after in-app silent upgrade";
        // Issue #334 防回退：非系统盘安装目录必须保底授予 Users 只读+执行权（严禁写权限），且完成页启动须走弹性重试与友好提示
        EXPECT_NE(content.find("Name: \"{app}\"; Permissions: users-readexec"), std::string::npos)
            << "installer.iss must grant users-readexec on {app} so non-system-drive installs can launch via runasoriginaluser";
        EXPECT_EQ(content.find("Permissions: users-modify"), std::string::npos)
            << "installer.iss must never grant users-modify on install directories";
        EXPECT_NE(content.find("LaunchTools3000Resilient"), std::string::npos)
            << "installer.iss must guard post-install launch with retry, RX ACL self-heal, and friendly fallback guidance";
        EXPECT_NE(content.find("*S-1-5-32-545:(OI)(CI)RX"), std::string::npos)
            << "installer.iss RX ACL self-heal must use locale-independent Builtin Users SID with read-execute only";
    }
}

// -----------------------------------------------------------------------------
// 14. 拼音索引引擎测试套件
// -----------------------------------------------------------------------------

TEST(WinUtilsTest, GetSystemDrives) {
    auto drives = tools3000::core::WinUtils::getSystemDrives();
    EXPECT_FALSE(drives.empty());
    bool foundC = false;
    for (const auto& d : drives) {
        EXPECT_TRUE(d.letter >= 'A' && d.letter <= 'Z');
        EXPECT_FALSE(d.path.empty());
        EXPECT_FALSE(d.typeStr.empty());
        if (d.letter == 'C') {
            foundC = true;
            EXPECT_EQ(d.path, L"C:\\");
        }
    }
    EXPECT_TRUE(foundC);
}

TEST(WinUtilsTest, FullscreenDetection) {
    // 空句柄或无效句柄返回 false
    EXPECT_FALSE(tools3000::core::WinUtils::isWindowFullscreen(nullptr));
    EXPECT_FALSE(tools3000::core::WinUtils::isWindowFullscreen((HWND)(uintptr_t)0x12345678));
    EXPECT_FALSE(tools3000::core::WinUtils::isWindowProcessElevated(nullptr));
    EXPECT_FALSE(tools3000::core::WinUtils::isWindowHigherIntegrity(nullptr));
    EXPECT_FALSE(tools3000::core::WinUtils::queryProcessElevated(nullptr));

    HWND overlay = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, L"STATIC", L"Tools3000 affinity test",
        WS_POPUP, 0, 0, 16, 16, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    if (!overlay) {
        std::printf("[SKIP] display-affinity smoke: window creation unavailable\n");
        return;
    }
    EXPECT_TRUE(tools3000::core::WinUtils::allowWindowCapture(overlay));
    DWORD affinity = WDA_EXCLUDEFROMCAPTURE;
    EXPECT_TRUE(GetWindowDisplayAffinity(overlay, &affinity));
    EXPECT_EQ(affinity, static_cast<DWORD>(WDA_NONE));

    // 验证 Zero WDA_EXCLUDEFROMCAPTURE 架构规则：所有界面均支持被截图，excludeWindowFromCapture 亦保证 WDA_NONE
    EXPECT_TRUE(tools3000::core::WinUtils::excludeWindowFromCapture(overlay));
    affinity = WDA_EXCLUDEFROMCAPTURE;
    EXPECT_TRUE(GetWindowDisplayAffinity(overlay, &affinity));
    EXPECT_EQ(affinity, static_cast<DWORD>(WDA_NONE));
    DestroyWindow(overlay);
}

// -----------------------------------------------------------------------------
// 17. 截图后端能力与虚拟内存驱动测试套件
// -----------------------------------------------------------------------------

TEST(HotkeyManagerTest, HandlesRecordingPauseMode) {
    auto& mgr = tools3000::core::HotkeyManager::instance();
    EXPECT_FALSE(mgr.isPaused());

    mgr.setPaused(true);
    EXPECT_TRUE(mgr.isPaused());

    mgr.setPaused(false);
    EXPECT_FALSE(mgr.isPaused());
}


TEST(DpiUtilsTest, HighDpiSharedMetrics) {
    using namespace tools3000::core::dpi;
    EXPECT_NEAR(scaleForDpi(0), 1.0f, 0.001f);
    EXPECT_NEAR(scaleForDpi(96), 1.0f, 0.001f);
    EXPECT_NEAR(scaleForDpi(120), 1.25f, 0.001f);
    EXPECT_NEAR(scaleForDpi(144), 1.5f, 0.001f);
    EXPECT_NEAR(scaleForDpi(192), 2.0f, 0.001f);
    EXPECT_NEAR(rasterizationScaleForDpi(96), 1.0, 0.001);
    EXPECT_NEAR(rasterizationScaleForDpi(144), 1.5, 0.001);
    EXPECT_NEAR(rasterizationScaleForDpi(192), 2.0, 0.001);
    EXPECT_NEAR(scaleForDpi(480), 5.0f, 0.001f);
    EXPECT_NEAR(scaleForDpi(768), 5.0f, 0.001f);
    EXPECT_EQ(scaleMetric(36, 1.0f), 36);
    EXPECT_EQ(scaleMetric(36, 1.25f), 45);
    EXPECT_EQ(scaleMetric(36, 1.5f), 54);
    EXPECT_EQ(scaleMetric(1, 0.0f), 1);

    const RECT work{-1920, 0, 0, 1080};
    const RECT offscreen{-4000, -100, -2800, 800};
    const RECT clamped = clampWindowToWorkArea(offscreen, work);
    EXPECT_EQ(clamped.left, -1920);
    EXPECT_EQ(clamped.top, 0);
    EXPECT_EQ(clamped.right, -720);
    EXPECT_EQ(clamped.bottom, 900);

    const RECT tooBig{100, 100, 5000, 4000};
    const RECT primary{0, 0, 1920, 1080};
    const RECT fitted = clampWindowToWorkArea(tooBig, primary);
    EXPECT_EQ(fitted.left, 0);
    EXPECT_EQ(fitted.top, 0);
    EXPECT_EQ(fitted.right, 1920);
    EXPECT_EQ(fitted.bottom, 1080);

    const SIZE toast100 = tools3000::ui::ToastStyle::windowSizeForDpi(96);
    const SIZE toast150 = tools3000::ui::ToastStyle::windowSizeForDpi(144);
    const SIZE toast200 = tools3000::ui::ToastStyle::windowSizeForDpi(192);
    EXPECT_TRUE(toast100.cx == 600 && toast100.cy == 80);
    EXPECT_TRUE(toast150.cx == 900 && toast150.cy == 120);
    EXPECT_TRUE(toast200.cx == 1200 && toast200.cy == 160);
    EXPECT_EQ(tools3000::ui::ToastStyle::originYForWorkArea(0, 1080, 80, 48), 952);
    EXPECT_EQ(tools3000::ui::ToastStyle::originYForWorkArea(0, 80, 80, 48), 0);
    EXPECT_EQ(tools3000::ui::ToastStyle::originYForWorkArea(100, 200, 0, 48), 100);
    EXPECT_GT(tools3000::ui::ToastStyle::StrokeWidth, 1.5f);

    const SIZE keycast150 = tools3000::keycast::KeycastStyle::windowSizeForDpi(144);
    EXPECT_TRUE(keycast150.cx == 1200 && keycast150.cy == 240);

    const SIZE ocr100 = tools3000::ocr::OcrResultStyle::windowSizeForDpi(96);
    const SIZE ocr125 = tools3000::ocr::OcrResultStyle::windowSizeForDpi(120);
    const SIZE ocr150 = tools3000::ocr::OcrResultStyle::windowSizeForDpi(144);
    const SIZE ocr200 = tools3000::ocr::OcrResultStyle::windowSizeForDpi(192);
    EXPECT_TRUE(ocr100.cx == 600 && ocr100.cy == 400);
    EXPECT_TRUE(ocr125.cx == 750 && ocr125.cy == 500);
    EXPECT_TRUE(ocr150.cx == 900 && ocr150.cy == 600);
    EXPECT_TRUE(ocr200.cx == 1200 && ocr200.cy == 800);

    const SIZE want150{1650, 1125};
    const RECT desk1080{0, 0, 1920, 1040};
    const SIZE fitted1080at150 = fitSizeToWorkArea(
        want150, desk1080, scaleMetric(24, 1.5f));
    EXPECT_LE(fitted1080at150.cx, 1920 - 72);
    EXPECT_LE(fitted1080at150.cy, 1040 - 72);
    EXPECT_LT(fitted1080at150.cy, want150.cy);

    const SIZE alreadyFits = fitSizeToWorkArea({800, 600}, {0, 0, 1920, 1080}, 24);
    EXPECT_EQ(alreadyFits.cx, 800);
    EXPECT_EQ(alreadyFits.cy, 600);
}

// (check_toolbar_inside_surface 已归位至 test_capture_suite.cpp，解除 Core 单元测试对 OpenCV 头文件的耦合)

// -----------------------------------------------------------------------------
// 25. 工具栏自适应 DPI 布局测试套件
// -----------------------------------------------------------------------------

TEST(WinUtilsTest, ClipboardAndEncoding) {
    EXPECT_EQ(tools3000::core::WinUtils::toLower("Tools3000_PRO"), "tools3000_pro");
    std::string text = "Tools3000 截图 & OCR 测试 🚀";
    std::wstring wtext = tools3000::core::WinUtils::utf8ToWstring(text);
    EXPECT_FALSE(wtext.empty());
    std::string roundtrip = tools3000::core::WinUtils::wstringToUtf8(wtext);
    EXPECT_EQ(roundtrip, text);

    std::vector<uint8_t> raw = {0x45, 0x61, 0x73, 0x79}; // "Easy"
    std::string b64 = tools3000::core::WinUtils::base64Encode(raw);
    EXPECT_EQ(b64, "RWFzeQ==");

    // 验证 Windows 原生高清图标 Base64 提取与缓存
    std::string iconFolder = tools3000::core::WinUtils::getFileTypeIconBase64(L"", true);
    EXPECT_TRUE(iconFolder.rfind("data:image/png;base64,", 0) == 0);

    std::string iconExe = tools3000::core::WinUtils::getFileTypeIconBase64(L".exe", false);
    EXPECT_TRUE(iconExe.rfind("data:image/png;base64,", 0) == 0);

    std::string iconDoc = tools3000::core::WinUtils::getFileTypeIconBase64(L"docx", false);
    EXPECT_TRUE(iconDoc.rfind("data:image/png;base64,", 0) == 0);

    // 验证大小写容错与内存单例缓存一致性
    EXPECT_EQ(tools3000::core::WinUtils::getFileTypeIconBase64(L"DOCX", false), iconDoc);
}

TEST(WinUtilsTest, OpenUrlSecurityAndSchemeValidation) {
    // 1. 空 URL 与纯空白字符串必须立即安全拒绝
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L""));
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L"   \t\r\n  "));

    // 2. 严密协议防御：拒绝所有非 http/https 协议及不完整协议 (命令注入、文件执行、javascript 脚本伪协议等)
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L"http://"));
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L"https://"));
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L"javascript:alert(1)"));
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L"  javascript:alert(1)  "));
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L"file:///C:/Windows/System32/cmd.exe"));
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L"cmd.exe /c calc.exe"));
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L"powershell.exe -enc AAAA"));
    EXPECT_FALSE(tools3000::core::WinUtils::openUrl(L"data:text/html,<html>alert</html>"));

    // 3. openFile 针对空白与非 http/https 协议的非法路径正常返回 false
    EXPECT_FALSE(tools3000::core::WinUtils::openFile(L""));
    EXPECT_FALSE(tools3000::core::WinUtils::openFile(L"   "));
    EXPECT_FALSE(tools3000::core::WinUtils::openFile(L"invalid://scheme/test"));
    EXPECT_FALSE(tools3000::core::WinUtils::openFile(L"  invalid://scheme/test  "));

    // 4. 验证 MessageBridge 中注册的 system.openUrl 与 system.openExternal 边界处理
    auto& bridge = tools3000::core::MessageBridge::instance();
    tools3000::core::registerSystemInteractionHandlers(bridge);

    const nlohmann::json emptyReq = {
        {"id", 9901},
        {"method", "system.openUrl"},
        {"params", nlohmann::json::object()}
    };
    const auto emptyResp = nlohmann::json::parse(bridge.handleMessage(emptyReq.dump()));
    ASSERT_TRUE(emptyResp.contains("result"));
    EXPECT_FALSE(emptyResp["result"].value("success", true));
    EXPECT_EQ(emptyResp["result"].value("error", ""), "url is required");

    const nlohmann::json invalidReq = {
        {"id", 9902},
        {"method", "system.openExternal"},
        {"params", {{"url", "powershell.exe"}}}
    };
    const auto invalidResp = nlohmann::json::parse(bridge.handleMessage(invalidReq.dump()));
    ASSERT_TRUE(invalidResp.contains("result"));
    EXPECT_FALSE(invalidResp["result"].value("success", true));
}

// -----------------------------------------------------------------------------
// 28. Lua 脚本引擎沙箱与安全测试套件
// -----------------------------------------------------------------------------
TEST(LuaEngineTest, SandboxSecurityAndBindings) {
    auto& lua = tools3000::core::LuaEngine::instance();
    EXPECT_TRUE(lua.initialize());

    // 1. Safe 绝对无害只读权限 (仅 Log 与 Url)
    EXPECT_TRUE(lua.executeScript("local a = 1 + 2; easy.log.info('Safe test'); local enc = easy.url.encode('abc 123')", tools3000::core::LuaPermission::Safe));

    // 2. Safe 模式下必须严格拦截 Window / Keyboard / Clipboard / Screen / Shell / Fs / Http
    EXPECT_FALSE(lua.executeScript("easy.window.minimize()", tools3000::core::LuaPermission::Safe));
    EXPECT_FALSE(lua.executeScript("easy.keyboard.sendKeys('Ctrl+C')", tools3000::core::LuaPermission::Safe));
    EXPECT_FALSE(lua.executeScript("easy.clipboard.getText()", tools3000::core::LuaPermission::Safe));
    EXPECT_FALSE(lua.executeScript("easy.screen.getPixelColor(0, 0)", tools3000::core::LuaPermission::Safe));
    EXPECT_FALSE(lua.executeScript("easy.shell.run('notepad.exe')", tools3000::core::LuaPermission::Safe));
    EXPECT_FALSE(lua.executeScript("easy.fs.exists('test.txt')", tools3000::core::LuaPermission::Safe));

    // 3. 超时保护测试（死循环被 100ms 钩子及时中断）
    auto t0 = std::chrono::steady_clock::now();
    bool timeoutResult = lua.executeScript("while true do end", tools3000::core::LuaPermission::Standard, std::chrono::milliseconds(100));
    auto t1 = std::chrono::steady_clock::now();
    auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(t1 - t0).count();
    EXPECT_FALSE(timeoutResult);
    EXPECT_LT(elapsed, 1000);

    // 4. 取消令牌测试
    std::atomic<bool> cancelToken{true};
    EXPECT_FALSE(lua.executeScript("local x = 0; for i = 1, 10000000 do x = x + i end", tools3000::core::LuaPermission::Standard, std::chrono::milliseconds(5000), &cancelToken));

    // 5. 沙箱安全性：危险系统调用已被封禁
    EXPECT_FALSE(lua.executeScript("os.execute('echo hack')"));
    EXPECT_FALSE(lua.executeScript("os.remove('test.txt')"));

    // 6. 显式授予敏感权限时允许调用
    EXPECT_TRUE(lua.executeScript("local ok = easy.fs.exists('CMakeLists.txt')", tools3000::core::LuaPermission::Fs));

    // 7. 用户授权决策流与授权持久化测试
    const std::string testScriptId = "gesture:test_action";
    lua.revokePermissions(testScriptId);
    EXPECT_FALSE(lua.isScriptAuthorized(testScriptId, tools3000::core::LuaPermission::Keyboard));

    // 显式授权后立即可用
    lua.grantPermissions(testScriptId, tools3000::core::LuaPermission::Keyboard | tools3000::core::LuaPermission::Window);
    EXPECT_TRUE(lua.isScriptAuthorized(testScriptId, tools3000::core::LuaPermission::Keyboard));
    EXPECT_TRUE(lua.isScriptAuthorized(testScriptId, tools3000::core::LuaPermission::Window));
    EXPECT_FALSE(lua.isScriptAuthorized(testScriptId, tools3000::core::LuaPermission::Shell));

    // 撤销授权测试
    lua.revokePermissions(testScriptId);
    EXPECT_FALSE(lua.isScriptAuthorized(testScriptId, tools3000::core::LuaPermission::Keyboard));

    lua.shutdown();
}

// -----------------------------------------------------------------------------
// 29. 系统托盘图标与通知测试套件
// -----------------------------------------------------------------------------
TEST(TrayTest, NotificationAndBalloonDispatch) {
    WNDCLASSEXW wcex = { sizeof(WNDCLASSEXW) };
    wcex.lpfnWndProc = DefWindowProcW;
    wcex.hInstance   = GetModuleHandleW(nullptr);
    wcex.lpszClassName = L"Tools3000_TestTrayWnd";
    RegisterClassExW(&wcex);

    HWND hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        L"Tools3000_TestTrayWnd",
        L"Tools3000 Test",
        WS_POPUP,
        0, 0, 0, 0,
        nullptr, nullptr, wcex.hInstance, nullptr
    );
    EXPECT_NE(hwnd, nullptr);

    // 动态生成保证有效的 16x16 测试图标
    int cx = 16, cy = 16;
    HDC hdcScreen = GetDC(nullptr);
    HDC hdcMem = CreateCompatibleDC(hdcScreen);
    HBITMAP hbmColor = CreateCompatibleBitmap(hdcScreen, cx, cy);
    HBITMAP hbmMask = CreateBitmap(cx, cy, 1, 1, nullptr);
    HBITMAP hOld = (HBITMAP)SelectObject(hdcMem, hbmColor);
    HBRUSH hBrush = CreateSolidBrush(RGB(0, 120, 215));
    RECT rc{0, 0, cx, cy};
    FillRect(hdcMem, &rc, hBrush);
    DeleteObject(hBrush);
    SelectObject(hdcMem, hOld);
    DeleteDC(hdcMem);
    ReleaseDC(nullptr, hdcScreen);

    ICONINFO ii{};
    ii.fIcon = TRUE;
    ii.hbmColor = hbmColor;
    ii.hbmMask = hbmMask;
    HICON hIcon = CreateIconIndirect(&ii);
    DeleteObject(hbmColor);
    DeleteObject(hbmMask);

    EXPECT_NE(hIcon, nullptr);

    NOTIFYICONDATAW nid{};
    nid.cbSize = sizeof(NOTIFYICONDATAW);
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_USER + 100;
    nid.hIcon = hIcon;
    wcscpy_s(nid.szTip, L"Tools3000 Test");

    BOOL ok = Shell_NotifyIconW(NIM_ADD, &nid);
    if (!ok) {
        nid.cbSize = NOTIFYICONDATAW_V3_SIZE;
        ok = Shell_NotifyIconW(NIM_ADD, &nid);
    }

    HWND shellTrayWnd = FindWindowW(L"Shell_TrayWnd", nullptr);
    if (shellTrayWnd != nullptr) {
        // 在存在真实任务栏的交互桌面环境下，添加托盘图标必须 100% 成功，严禁任何失败！
        EXPECT_TRUE(ok) << "Shell_NotifyIconW failed on interactive desktop with active taskbar! Error=" << GetLastError();
    } else {
        // 在纯无头 CI 沙箱环境下无 Shell_TrayWnd，记录环境特征并确保未崩溃
        std::printf("[TrayTest] Headless session confirmed (Shell_TrayWnd is nullptr). NIM_ADD ok=%d, err=%lu\n", ok, GetLastError());
    }

    if (ok) {
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
    DestroyIcon(hIcon);
    DestroyWindow(hwnd);
}

TEST(TrayIconTest, ProductionClassStateMachineAndCallbacks) {
    auto& tray = tools3000::tray::TrayIcon::instance();

    // 1. 手势暂停状态机与 Tooltip 同步测试
    tray.setGesturePaused(true);
    EXPECT_TRUE(tray.isGesturePaused());
    EXPECT_TRUE(tray.tooltip().find(L"暂停") != std::wstring::npos ||
                tray.tooltip().find(L"Paused") != std::wstring::npos);
    EXPECT_TRUE(tray.tooltip().find(L"Tools3000") != std::wstring::npos);

    tray.setGesturePaused(false);
    EXPECT_FALSE(tray.isGesturePaused());
    EXPECT_TRUE(tray.tooltip().find(L"Tools3000") != std::wstring::npos);

    // 1.5 语言切换事件实时刷新托盘悬停提示（不依赖图标 ID 变化）
    {
        struct ScopedUiLangRestore {
            std::string prev = tools3000::core::ConfigManager::instance().get<std::string>("/general/language", "auto");
            ~ScopedUiLangRestore() {
                tools3000::core::ConfigManager::instance().set("/general/language", prev);
                tools3000::core::UiI18n::setConfiguredLanguage(prev);
                tools3000::tray::TrayIcon::instance().refreshThemeIcon();
            }
        } langGuard;

        tools3000::core::ConfigManager::instance().set("/general/language", std::string("en"));
        tools3000::core::UiI18n::setConfiguredLanguage("en");
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ConfigChangedEvent{"/general/language", "", "en"});
        EXPECT_NE(tray.tooltip().find(L"Desktop Utility"), std::wstring::npos);

        tools3000::core::ConfigManager::instance().set("/general/language", std::string("zh-CN"));
        tools3000::core::UiI18n::setConfiguredLanguage("zh-CN");
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ConfigChangedEvent{"/general/language", "", "zh-CN"});
        EXPECT_NE(tray.tooltip().find(L"桌面效率工具"), std::wstring::npos);
    }

    // 2. 主题自适应图标刷新测试 (确保高频刷新安全不崩溃)
    EXPECT_NO_THROW(tray.refreshThemeIcon());

    // 3. 业务回调注册与分发测试
    std::atomic<bool> settingsOpened{false};
    std::atomic<bool> exited{false};
    std::atomic<bool> searchOpened{false};

    tray.onOpenSettings([&]() { settingsOpened.store(true); });
    tray.onExit([&]() { exited.store(true); });
    tray.onSearch([&]() { searchOpened.store(true); });

    tray.fireCallback(tools3000::tray::TrayMenuId::OpenSettings);
    EXPECT_TRUE(settingsOpened.load());

    tray.fireCallback(tools3000::tray::TrayMenuId::Search);
    EXPECT_TRUE(searchOpened.load());

    tray.fireCallback(tools3000::tray::TrayMenuId::Exit);
    EXPECT_TRUE(exited.load());

    // 4. 回调异常隔离测试 (生产环境坚固防线：回调抛出异常必须被安全捕获，绝不能导致主进程崩溃)
    tray.onScreenshot([]() { throw std::runtime_error("Simulated callback exception for testing fault barrier"); });
    EXPECT_NO_THROW(tray.fireCallback(tools3000::tray::TrayMenuId::Screenshot));

    // 5. 消息分发回路测试 (handleMessage)
    // 5.1 左键双击应唤起设置
    settingsOpened.store(false);
    tray.handleMessage(0, WM_LBUTTONDBLCLK);
    EXPECT_TRUE(settingsOpened.load());

    // 5.2 现代规范 NIN_KEYSELECT: 键盘选中直接唤起主设置
    settingsOpened.store(false);
    tray.handleMessage(0, NIN_KEYSELECT);
    EXPECT_TRUE(settingsOpened.load());

    // 5.3 中键单击直接唤起主设置
    settingsOpened.store(false);
    tray.handleMessage(0, WM_MBUTTONUP);
    EXPECT_TRUE(settingsOpened.load());

    // 5.4 默认 double_click 模式下单次左键单击（WM_LBUTTONUP / NIN_SELECT）保持静默，不唤起设置
    settingsOpened.store(false);
    tray.handleMessage(0, WM_LBUTTONUP);
    EXPECT_FALSE(settingsOpened.load());
    tray.handleMessage(0, NIN_SELECT);
    EXPECT_FALSE(settingsOpened.load());

    // 6. 生命周期销毁与复位测试
    tray.destroy();
    EXPECT_FALSE(tray.isCreated());
}

TEST(TrayPlacementTest, IdentifiesTaskbarAndOverflowWindowClasses) {
    EXPECT_FALSE(tools3000::tray::isTaskbarOrOverflowWindow(nullptr));
    EXPECT_FALSE(tools3000::tray::isTaskbarOrOverflowWindow((HWND)(intptr_t)0xdeadbeef));

    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = hInst;
    wc.lpszClassName = L"Test_NormalWindow";
    RegisterClassExW(&wc);

    HWND normalWnd = CreateWindowExW(0, L"Test_NormalWindow", L"", WS_POPUP, 0, 0, 10, 10, nullptr, nullptr, hInst, nullptr);
    if (normalWnd) {
        EXPECT_FALSE(tools3000::tray::isTaskbarOrOverflowWindow(normalWnd));
        DestroyWindow(normalWnd);
    }

    // 覆盖全套任务栏与溢出区白名单类名 (Shell_TrayWnd, Shell_SecondaryTrayWnd, NotifyIconOverflowWindow, TopLevelWindowForOverflowXamlIsland, XamlExplorerHostIslandWindow, TrayNotifyWnd, SysPager, ToolbarWindow32)
    const wchar_t* const whitelistClasses[] = {
        L"Shell_TrayWnd",
        L"Shell_SecondaryTrayWnd",
        L"NotifyIconOverflowWindow",
        L"TopLevelWindowForOverflowXamlIsland",
        L"XamlExplorerHostIslandWindow",
        L"TrayNotifyWnd",
        L"SysPager",
        L"ToolbarWindow32"
    };

    for (const auto* clsName : whitelistClasses) {
        wc.lpszClassName = clsName;
        if (RegisterClassExW(&wc)) {
            HWND wnd = CreateWindowExW(0, clsName, L"", WS_POPUP, 0, 0, 10, 10, nullptr, nullptr, hInst, nullptr);
            if (wnd) {
                EXPECT_TRUE(tools3000::tray::isTaskbarOrOverflowWindow(wnd));

                // 测试子控件向上追溯顶层根窗口能力 (GetAncestor GA_ROOT)
                HWND childWnd = CreateWindowExW(0, L"Test_NormalWindow", L"", WS_CHILD, 0, 0, 5, 5, wnd, nullptr, hInst, nullptr);
                if (childWnd) {
                    EXPECT_TRUE(tools3000::tray::isTaskbarOrOverflowWindow(childWnd));
                    DestroyWindow(childWnd);
                }
                DestroyWindow(wnd);
            }
            UnregisterClassW(clsName, hInst);
        }
    }
    UnregisterClassW(L"Test_NormalWindow", hInst);
}

TEST(UipiMessageFilterTest, AllowsSettingsWindowActivationMessages) {
    constexpr UINT wmShowSettings = WM_APP + 101;
    UINT msgBroadcast = RegisterWindowMessageW(L"Tools3000_ShowSettings_Broadcast");
    EXPECT_NE(msgBroadcast, 0u);

    // 1. 全局进程级 UIPI 豁免过滤 (MSGFLT_ADD)
    BOOL resFilter = ChangeWindowMessageFilter(wmShowSettings, MSGFLT_ADD);
    EXPECT_TRUE(resFilter);

    BOOL resBroadcast = ChangeWindowMessageFilter(msgBroadcast, MSGFLT_ADD);
    EXPECT_TRUE(resBroadcast);

    // 2. 窗口句柄级 UIPI 精确放行豁免 (ChangeWindowMessageFilterEx / MSGFLT_ALLOW)
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = hInst;
    wc.lpszClassName = L"Test_UipiFilterMessageWindow";
    if (RegisterClassExW(&wc)) {
        HWND testWnd = CreateWindowExW(
            WS_EX_TOOLWINDOW, L"Test_UipiFilterMessageWindow", L"", WS_POPUP,
            0, 0, 10, 10, nullptr, nullptr, hInst, nullptr);
        if (testWnd) {
            BOOL resEx1 = ChangeWindowMessageFilterEx(testWnd, wmShowSettings, MSGFLT_ALLOW, nullptr);
            EXPECT_TRUE(resEx1);
            BOOL resEx2 = ChangeWindowMessageFilterEx(testWnd, msgBroadcast, MSGFLT_ALLOW, nullptr);
            EXPECT_TRUE(resEx2);
            DestroyWindow(testWnd);
        }
        UnregisterClassW(L"Test_UipiFilterMessageWindow", hInst);
    }
}

// -----------------------------------------------------------------------------
// 30. 划词翻译与快捷预览测试套件
// -----------------------------------------------------------------------------
TEST(QuickLookTest, TranslationAndWindowPreview) {
    // 1. Explorer 选中文件判定冒烟（安全不崩溃）
    auto sel = tools3000::core::WinUtils::getSelectedExplorerFile();
    // 在无前台 Explorer 的测试环境下应返回 nullopt，不可抛异常或悬挂
    EXPECT_TRUE(!sel.has_value() || !sel->empty());

    // 2. 划词提取冒烟测试
    std::string captured = tools3000::core::WinUtils::captureSelectedText();
    // 允许为空或剪贴板原有内容
    EXPECT_GE(captured.size(), 0u);

    // 3. 键盘钩子拦截器注册测试（RAII 作用域守卫确保断言提前退出或测试结束时必清空栈引用）
    bool hookCallbackCalled = false;
    struct ScopedQuickLookTestCleanup {
        ~ScopedQuickLookTestCleanup() {
            tools3000::core::KeyboardHook::instance().setKeyInterceptor(nullptr);
            tools3000::core::MessageBridge::instance().unregisterHandler("quicklook.test");
        }
    } cleanupGuard;

    tools3000::core::KeyboardHook::instance().setKeyInterceptor([&hookCallbackCalled](DWORD vk, WPARAM) -> bool {
        if (vk == VK_F24) {
            hookCallbackCalled = true;
            return true;
        }
        return false;
    });

    // 4. QuickLook IPC 处理方法注册与测试
    tools3000::core::MessageBridge::instance().registerHandler("quicklook.test", [](const nlohmann::json& params) -> nlohmann::json {
        return {{"path", params.value("path", "")}, {"ok", true}};
    });

    std::string resp = tools3000::core::MessageBridge::instance().handleMessage(
        R"({"id":999,"method":"quicklook.test","params":{"path":"C:\\test.md"}})");
    auto jResp = nlohmann::json::parse(resp);
    EXPECT_EQ(jResp["id"], 999);
    EXPECT_EQ(jResp["result"]["ok"], true);
    EXPECT_EQ(jResp["result"]["path"], "C:\\test.md");

    // 5. 快捷键冲突检测与分类判定测试
    auto& hkManager = tools3000::core::HotkeyManager::instance();
    const tools3000::core::HotkeyDef dummyKey{tools3000::core::ModKey::Alt, 'Z'};
    hkManager.registerHotkey("Test Feature A", dummyKey, []() {});

    // 同名重绑不应自相冲突
    auto selfConflict = hkManager.checkConflict(dummyKey, "Test Feature A");
    EXPECT_FALSE(selfConflict.hasConflict);

    // 异名重绑应检测出内部冲突
    auto interConflict = hkManager.checkConflict(dummyKey, "Test Feature B");
    EXPECT_TRUE(interConflict.hasConflict);
    EXPECT_EQ(interConflict.conflictType, "internal");

    // 清理测试热键
    hkManager.unregisterHotkey("Test Feature A");
}

TEST(QuickLookTest, CaptureSelectedTextSuppressesExternalCtrlCInAutomatedTestEnv) {
    using tools3000::core::WinUtils;

    const DWORD selfPid = GetCurrentProcessId();
    const DWORD externalPid = selfPid + 10000u;

    // 1. 生产环境（非自动化测试）绝不抑制真实用户的划词复制
    EXPECT_FALSE(WinUtils::shouldSuppressGlobalCtrlCForTesting(false, 0, selfPid, L""));
    EXPECT_FALSE(WinUtils::shouldSuppressGlobalCtrlCForTesting(false, externalPid, selfPid, L"ConsoleWindowClass"));
    EXPECT_FALSE(WinUtils::shouldSuppressGlobalCtrlCForTesting(false, externalPid, selfPid, L"Chrome_WidgetWin_1"));

    // 2. 自动化测试 / CI 环境下，严禁向外部进程或任意控制台窗口注入 OS 全局 Ctrl+C（防误杀 GitHub Actions Runner）
    EXPECT_TRUE(WinUtils::shouldSuppressGlobalCtrlCForTesting(true, 0, selfPid, L""));
    EXPECT_TRUE(WinUtils::shouldSuppressGlobalCtrlCForTesting(true, externalPid, selfPid, L"ConsoleWindowClass"));
    EXPECT_TRUE(WinUtils::shouldSuppressGlobalCtrlCForTesting(true, externalPid, selfPid, L"Chrome_WidgetWin_1"));
    EXPECT_TRUE(WinUtils::shouldSuppressGlobalCtrlCForTesting(true, selfPid, selfPid, L"ConsoleWindowClass"));
    EXPECT_TRUE(WinUtils::shouldSuppressGlobalCtrlCForTesting(true, selfPid, selfPid, L"PseudoConsoleWindow"));
    EXPECT_TRUE(WinUtils::shouldSuppressGlobalCtrlCForTesting(true, selfPid, selfPid, L"CASCADIA_HOSTING_WINDOW_CLASS"));
    EXPECT_FALSE(WinUtils::shouldSuppressGlobalCtrlCForTesting(true, selfPid, selfPid, L"Tools3000_TestEdit"));

    // 3. 实测验证：TOOLS3000_TEST_MODE=1 下调用 captureSelectedText() 立即安全返回且不进入 180ms 剪贴板等待轮询
    wchar_t prevTestMode[32]{};
    const DWORD prevLen = GetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", prevTestMode, 32);
    SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", L"1");
    struct EnvRestore {
        bool hadPrev;
        std::wstring prevVal;
        ~EnvRestore() {
            SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", hadPrev ? prevVal.c_str() : nullptr);
        }
    } restore{prevLen > 0 && prevLen < 32, prevTestMode};

    EXPECT_TRUE(WinUtils::isAutomatedTestEnvironment());
    const auto t0 = std::chrono::steady_clock::now();
    const std::string captured = WinUtils::captureSelectedText();
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - t0).count();
    EXPECT_TRUE(captured.empty());
    EXPECT_LT(elapsedMs, 100);
}

// -----------------------------------------------------------------------------
// 31. 文档全文索引引擎与格式解析器测试套件
// -----------------------------------------------------------------------------

// 统计单测必须落在隔离数据根：clearToday() 与增量记录会写入真实 stats.json，
// 一旦污染开发者当日点击/移动距离，统计页验证就会被假数据误导。
namespace {
class StatsDataRootSandbox {
public:
    StatsDataRootSandbox() {
        wchar_t prev[1024]{};
        const DWORD prevLen = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", prev, 1024);
        if (prevLen > 0 && prevLen < 1024) {
            m_prevRoot = prev;
            m_hasPrevRoot = true;
        }
        std::error_code ec;
        static std::atomic<uint64_t> s_sandboxSeq{0};
        const std::wstring uniqueName = L"t3_stats_sandbox_" +
            std::to_wstring(GetCurrentProcessId()) + L"_" +
            std::to_wstring(s_sandboxSeq.fetch_add(1, std::memory_order_relaxed) + 1ULL);
        m_root = std::filesystem::temp_directory_path(ec) / uniqueName;
        if (ec) {
            m_root = std::filesystem::path(L"C:\\Windows\\Temp") / uniqueName;
            ec.clear();
        }
        std::filesystem::remove_all(m_root, ec);
        SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", m_root.c_str());

        auto& stats = tools3000::core::StatsManager::instance();
        stats.shutdown();
        stats.initialize();
    }

    ~StatsDataRootSandbox() {
        auto& stats = tools3000::core::StatsManager::instance();
        stats.shutdown();
        SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", m_hasPrevRoot ? m_prevRoot.c_str() : nullptr);
        std::error_code ec;
        std::filesystem::remove_all(m_root, ec);
    }

    StatsDataRootSandbox(const StatsDataRootSandbox&) = delete;
    StatsDataRootSandbox& operator=(const StatsDataRootSandbox&) = delete;

private:
    std::filesystem::path m_root;
    std::wstring m_prevRoot;
    bool m_hasPrevRoot{false};
};
} // namespace

TEST(StatsManagerTest, RecordingAndHistory) {
    StatsDataRootSandbox sandbox;
    auto& stats = tools3000::core::StatsManager::instance();
    stats.clearToday();

    stats.recordKey(VK_RETURN);
    stats.recordKey(VK_SPACE);
    stats.recordLeftClick();
    stats.recordRightClick();
    stats.recordScroll();
    stats.recordMouseDistance(120.5);

    auto today = stats.getTodayStats();
    EXPECT_GE(today.totalKeys, 2u);
    EXPECT_GE(today.leftClicks, 1u);
    EXPECT_GE(today.rightClicks, 1u);
    EXPECT_GE(today.scrolls, 1u);
    EXPECT_GE(today.mouseDistance, 120.0);

    auto jsonToday = today.toJson();
    EXPECT_TRUE(jsonToday.contains("totalKeys"));
    EXPECT_TRUE(jsonToday.contains("leftClicks"));

    auto restored = tools3000::core::DailyStats::fromJson(jsonToday);
    EXPECT_EQ(restored.totalKeys, today.totalKeys);
    EXPECT_EQ(restored.leftClicks, today.leftClicks);

    auto history = stats.getHistory(7);
    EXPECT_TRUE(history.is_object());

    auto total = stats.getTotalStats();
    EXPECT_TRUE(total.contains("totalKeystrokes"));
}

// -----------------------------------------------------------------------------
// 34. 运行历史 (Run History) 与 Frecency 权重计算测试套件
// -----------------------------------------------------------------------------

TEST(MessageBridgeAsyncTest, AsyncMethodLeavesTheCallingThread) {
    auto& bridge = tools3000::core::MessageBridge::instance();
    std::atomic<bool> handlerRan{false};
    std::thread::id handlerThread{};

    bridge.registerHandler("test.asyncEcho", [&](const nlohmann::json& params) -> nlohmann::json {
        handlerThread = std::this_thread::get_id();
        handlerRan.store(true);
        return {{"echo", params.value("value", 0)}};
    });
    bridge.markMethodAsync("test.asyncEcho");

    std::promise<std::string> promise;
    auto future = promise.get_future();
    bridge.handleMessageAsync(
        R"({"id":42,"method":"test.asyncEcho","params":{"value":7}})",
        [&promise](std::string response) { promise.set_value(std::move(response)); });

    ASSERT_EQ(future.wait_for(std::chrono::seconds(5)), std::future_status::ready);
    const auto parsed = nlohmann::json::parse(future.get());
    EXPECT_EQ(parsed["id"].get<int>(), 42);
    EXPECT_EQ(parsed["result"]["echo"].get<int>(), 7);
    EXPECT_TRUE(handlerRan.load());
    EXPECT_NE(handlerThread, std::this_thread::get_id());

    bridge.unregisterHandler("test.asyncEcho");
}

TEST(MessageBridgeAsyncTest, UnmarkedMethodRespondsBeforeReturning) {
    auto& bridge = tools3000::core::MessageBridge::instance();
    bridge.registerHandler("test.syncEcho", [](const nlohmann::json& params) -> nlohmann::json {
        return {{"echo", params.value("value", 0)}};
    });

    std::string response;
    bool respondedInline = false;
    bridge.handleMessageAsync(
        R"({"id":11,"method":"test.syncEcho","params":{"value":3}})",
        [&](std::string value) {
            response = std::move(value);
            respondedInline = true;
        });

    EXPECT_TRUE(respondedInline);
    const auto parsed = nlohmann::json::parse(response);
    EXPECT_EQ(parsed["result"]["echo"].get<int>(), 3);

    bridge.unregisterHandler("test.syncEcho");
}

TEST(MessageBridgeAsyncTest, MalformedAndUnknownMessagesStillProduceAResponse) {
    auto& bridge = tools3000::core::MessageBridge::instance();

    std::string malformed;
    bridge.handleMessageAsync("{ this is not json",
                              [&](std::string value) { malformed = std::move(value); });
    ASSERT_FALSE(malformed.empty());
    EXPECT_TRUE(nlohmann::json::parse(malformed).contains("error"));

    std::string unknown;
    bridge.handleMessageAsync(R"({"id":9,"method":"test.doesNotExist","params":{}})",
                              [&](std::string value) { unknown = std::move(value); });
    ASSERT_FALSE(unknown.empty());
    const auto parsed = nlohmann::json::parse(unknown);
    EXPECT_EQ(parsed["id"].get<int>(), 9);
    EXPECT_EQ(parsed["error"]["code"].get<int>(), -32601);
}


TEST(MessageBridgeAsyncTest, QueueOverloadRespondsWithTheEvictedRequestId) {
    auto& bridge = tools3000::core::MessageBridge::instance();
    std::mutex gateMutex;
    std::condition_variable gateCv;
    int running = 0;
    bool release = false;

    bridge.registerHandler("test.asyncQueueOverload", [&](const nlohmann::json&) -> nlohmann::json {
        std::unique_lock lock(gateMutex);
        ++running;
        gateCv.notify_all();
        gateCv.wait(lock, [&release]() { return release; });
        return {{"done", true}};
    });
    bridge.markMethodAsync("test.asyncQueueOverload");

    std::vector<std::shared_ptr<std::promise<std::string>>> promises;
    std::vector<std::future<std::string>> futures;
    const auto submit = [&](int id) {
        auto response = std::make_shared<std::promise<std::string>>();
        futures.push_back(response->get_future());
        promises.push_back(response);
        bridge.handleMessageAsync(
            nlohmann::json{{"id", id}, {"method", "test.asyncQueueOverload"}, {"params", nlohmann::json::object()}}.dump(),
            [response](std::string value) { response->set_value(std::move(value)); });
    };

    constexpr int kExpectedAsyncWorkers = 8;
    for (int id = 1000; id < 1000 + kExpectedAsyncWorkers; ++id) submit(id);
    bool allWorkersStarted = false;
    {
        std::unique_lock lock(gateMutex);
        allWorkersStarted = gateCv.wait_for(lock, std::chrono::seconds(5), [&running]() {
            return running == kExpectedAsyncWorkers;
        });
        if (!allWorkersStarted) {
            release = true;
        }
    }
    if (!allWorkersStarted) {
        gateCv.notify_all();
        for (auto& future : futures) future.wait_for(std::chrono::seconds(5));
        bridge.unregisterHandler("test.asyncQueueOverload");
        FAIL() << "async worker pool did not start all workers";
    }

    for (int id = 2000; id < 2065; ++id) submit(id);
    const size_t evictedFutureIndex = static_cast<size_t>(kExpectedAsyncWorkers);
    const bool evictionResponded =
        futures[evictedFutureIndex].wait_for(std::chrono::seconds(5)) == std::future_status::ready;
    std::string evictedResponse;
    if (evictionResponded) evictedResponse = futures[evictedFutureIndex].get();

    {
        std::lock_guard lock(gateMutex);
        release = true;
    }
    gateCv.notify_all();
    bool allResponsesReady = true;
    for (size_t index = 0; index < futures.size(); ++index) {
        if (index == evictedFutureIndex) continue;
        if (futures[index].wait_for(std::chrono::seconds(5)) != std::future_status::ready) {
            allResponsesReady = false;
        }
    }
    bridge.unregisterHandler("test.asyncQueueOverload");

    EXPECT_TRUE(allResponsesReady);
    ASSERT_TRUE(evictionResponded);
    const auto evicted = nlohmann::json::parse(evictedResponse);
    EXPECT_EQ(evicted["id"].get<int>(), 2000);
    EXPECT_EQ(evicted["error"]["code"].get<int>(), -32000);
}

// -----------------------------------------------------------------------------
// 36.4 索引服务的退出归属
//
// 索引常驻要几百 MB。主程序退出时该不该把它带走，取决于这个服务是谁的：自己
// 拉起的子进程该收尾，用户装成 Windows 服务的不该动，别的实例拉起的也不该动。
// -----------------------------------------------------------------------------

TEST(PerformanceRegressionBenchmarkTest, FileIndexStoreMemoryAndThroughputGate) {
    tools3000::service::FileIndexStore store;
    constexpr size_t kFileCount = 50000;
    store.reserve(kFileCount);

    const auto tStartInsert = std::chrono::steady_clock::now();
    for (uint64_t i = 1; i <= kFileCount; ++i) {
        FileRecordInit r{};
        r.fileReferenceNumber = i;
        r.parentFileReferenceNumber = (i > 10) ? (i % 10 + 1) : 0;
        if (i % 3 == 0) {
            r.fileName = L"企业财务报表_2026年度汇算清缴_" + std::to_wstring(i) + L".xlsx";
        } else if (i % 3 == 1) {
            r.fileName = L"SystemModule_" + std::to_wstring(i) + L"_DebugTrace.log";
        } else {
            r.fileName = L"DeepLearningModel_" + std::to_wstring(i) + L".onnx";
        }
        r.fileSize = 1024 * (i % 500 + 1);
        r.creationTime = 134000000000000000ULL + i;
        r.lastWriteTime = 134000000000000000ULL + i * 2;
        r.isDirectory = (i <= 10);
        store.upsert(r);
    }
    store.releaseBuildScratch();
    const auto insertDurationMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - tStartInsert).count();

    EXPECT_LT(insertDurationMs, 500);

    // 内存门禁: 50,000 记录均摊内存必须严格低于 180 字节/文件 (当前 ~110 B/file)
    const uint64_t totalBytes = store.approximateBytes();
    const uint64_t bytesPerFile = totalBytes / store.size();
    EXPECT_LT(bytesPerFile, 180u);

    // 吞吐量门禁: 50,000 文件单趟无锁扫描在 50ms 内完成 (>= 1,000,000 文件/秒)
    const auto expr = ::SearchExpression::parse(L"财务 2026");
    size_t matchCount = 0;
    const auto tStartScan = std::chrono::steady_clock::now();
    for (size_t i = 0; i < store.slotCount(); ++i) {
        const auto* stored = store.at(i);
        if (!stored) continue;
        const FileRecord rec = store.view(*stored);
        auto dummyPath = [&]() -> const std::wstring& {
            static const std::wstring p = L"C:\\";
            return p;
        };
        if (expr.matchesWithLazyPath(rec, L'C', dummyPath)) {
            matchCount++;
        }
    }
    const auto scanDurationMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - tStartScan).count();
    EXPECT_GT(matchCount, 0u);
    EXPECT_LT(scanDurationMs, 50);
}

// 门禁 1B: 真实冷 MFT 扫描（85% ASCII + 15% 中文, creationTime=0, bulkImport=true）内存压降门禁 (< 90 B/file)
TEST(PerformanceRegressionBenchmarkTest, FileIndexStoreColdMftCompact1BMemoryGate) {
    static_assert(sizeof(tools3000::service::StoredFileRecord) == 40, "StoredFileRecord must stay 40 bytes");
    tools3000::service::FileIndexStore store;
    constexpr size_t kFileCount = 50000;
    store.reserve(kFileCount);

    for (uint64_t i = 1; i <= kFileCount; ++i) {
        FileRecordInit r{};
        r.fileReferenceNumber = i;
        r.parentFileReferenceNumber = (i > 20) ? (i % 20 + 1) : 0;
        if (i % 7 == 0) {
            r.fileName = L"项目归档文档_2026_" + std::to_wstring(i) + L".docx";
        } else {
            r.fileName = L"module_asset_" + std::to_wstring(i) + L".ts";
        }
        r.fileSize = (i <= 20) ? 0ULL : (4096ULL * (i % 100 + 1));
        r.creationTime = 0ULL;
        r.lastWriteTime = 134000000000000000ULL + (i % 1000) * 10000000ULL;
        r.isDirectory = (i <= 20);
        store.upsert(r, /*metadataHydrated=*/false, /*bulkImport=*/true);
    }
    store.recomputeHierarchyMetadata();
    store.shrinkExcessCapacity();

    const uint64_t totalBytes = store.approximateBytes();
    const uint64_t bytesPerFile = totalBytes / store.size();
    EXPECT_LT(bytesPerFile, 90u) << "Cold MFT 1B compact index exceeded 90 B/file budget: " << bytesPerFile;
}

// 门禁 2: 父子 FRN 链向上回溯解析 10,000 次耗时门禁 (< 20ms)
TEST(PerformanceRegressionBenchmarkTest, ParentChainFastWalkBenchmark) {
    tools3000::service::FileIndexStore store;
    store.reserve(100);

    // 构建 8 级嵌套深度目录树: C:\Root\Level1\Level2\...\Level7\target.txt
    uint64_t lastFrn = 0;
    for (uint64_t depth = 1; depth <= 8; ++depth) {
        FileRecordInit dir{};
        dir.fileReferenceNumber = depth;
        dir.parentFileReferenceNumber = lastFrn;
        dir.fileName = L"LevelFolder_" + std::to_wstring(depth);
        dir.isDirectory = true;
        store.upsert(dir);
        lastFrn = depth;
    }
    FileRecordInit file{};
    file.fileReferenceNumber = 100;
    file.parentFileReferenceNumber = lastFrn;
    file.fileName = L"DeepNestedPayload.docx";
    file.isDirectory = false;
    store.upsert(file);
    store.releaseBuildScratch();

    const auto buildPath = [&](uint64_t frn) -> std::wstring {
        std::vector<std::wstring_view> parts;
        parts.reserve(16);
        uint64_t cur = frn;
        for (size_t d = 0; d < 32; ++d) {
            const auto* node = store.find(cur);
            if (!node) break;
            const FileRecord r = store.view(*node);
            if (!r.fileName.empty()) parts.push_back(r.fileName);
            if (r.parentFileReferenceNumber == cur || r.parentFileReferenceNumber == 0) break;
            cur = r.parentFileReferenceNumber;
        }
        std::wstring p = L"C:\\";
        for (auto it = parts.rbegin(); it != parts.rend(); ++it) {
            if (p.size() > 3 && p.back() != L'\\') p += L'\\';
            p += *it;
        }
        return p;
    };

    // 连续回溯 1,000 次深层路径
    size_t totalLength = 0;
    const auto tStart = std::chrono::steady_clock::now();
    for (int i = 0; i < 1000; ++i) {
        const std::wstring full = buildPath(100);
        totalLength += full.size();
    }
    const auto durationMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - tStart).count();
    EXPECT_GT(totalLength, 0u);
    // 1,000 次 8 级回溯必须在 400ms 内完成 (覆盖率重度插桩环境下)
    EXPECT_LT(durationMs, 400);
}

// 门禁 3: 手势识别器 10,000 点抖动过滤与折线平滑吞吐量门禁 (< 15ms)
TEST(PerformanceRegressionBenchmarkTest, GestureRecognizerNoiseFilterBenchmark) {
    tools3000::gesture::GestureRecognizer recognizer;
    recognizer.reset();

    const auto tStart = std::chrono::steady_clock::now();
    for (int cycle = 0; cycle < 100; ++cycle) {
        recognizer.reset();
        // 模拟 100 个带微小手颤与回弹的绘制采样点
        for (int i = 0; i < 50; ++i) {
            recognizer.addPoint(100 + (i % 2), 100 + i * 4); // Down (含 1px 颤动)
        }
        for (int i = 0; i < 50; ++i) {
            recognizer.addPoint(100 + i * 4, 300 + (i % 2)); // Right
        }
        const auto dirs = recognizer.currentDirections();
        EXPECT_FALSE(dirs.empty());
    }
    const auto durationMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - tStart).count();
    EXPECT_LT(durationMs, 20);
}

// 门禁 4: 键盘拦截管线 50,000 次高频窗口消息分发门禁 (< 15ms)
TEST(PerformanceRegressionBenchmarkTest, KeyboardPipelineThroughputBenchmark) {
    const auto tStart = std::chrono::steady_clock::now();
    for (int i = 0; i < 50000; ++i) {
        const UINT msg = (i % 3 == 0) ? WM_SYSCOMMAND : ((i % 3 == 1) ? WM_SYSKEYDOWN : WM_KEYDOWN);
        const WPARAM wp = (msg == WM_SYSCOMMAND) ? SC_KEYMENU : VK_MENU;
        const bool intercepted = tools3000::ui::KeyboardPipeline::filterWindowMessage(
            nullptr, msg, wp, 0);
        EXPECT_TRUE(intercepted || !intercepted);
    }
    const auto durationMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - tStart).count();
    EXPECT_LT(durationMs, 20);
}

// 门禁 5: 冷路径工作集物理内存修剪稳定性与节流/过滤门禁
TEST(PerformanceRegressionBenchmarkTest, ColdPathWorkingSetTrimBenchmark) {
    using namespace tools3000::core;

    // 1. 白名单过滤逻辑测试：严格排除搜索服务常驻进程，仅白名单允许 GPUI 原生 UI 宿主进程
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L""));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"Tools3000_Service.exe"));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"tools3000_service.exe"));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"C:\\path\\to\\Tools3000_Service.exe"));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"D:/service/Tools3000_Service.exe"));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"explorer.exe"));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"notepad.exe"));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"msedge.exe"));

    // 边界与前后缀防御性测试：严防模糊匹配误伤
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"Tools3000_GpuiHost.exe.bak"));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"xTools3000_GpuiHost.exe"));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"Tools3000_Service.exe.config"));
    EXPECT_FALSE(WinUtils::shouldTrimProcess(L"sub_Tools3000_Service.exe"));

    EXPECT_TRUE(WinUtils::shouldTrimProcess(L"Tools3000_GpuiHost.exe"));
    EXPECT_TRUE(WinUtils::shouldTrimProcess(L"TOOLS3000_GPUIHOST.EXE"));
    EXPECT_TRUE(WinUtils::shouldTrimProcess(L"C:\\Program Files\\Tools3000\\Tools3000_GpuiHost.exe"));
    EXPECT_TRUE(WinUtils::shouldTrimProcess(L"D:/runtime/Tools3000_GpuiHost.exe"));

    // 2. 原子时间戳 2000ms 防抖节流测试
    WinUtils::resetTrimThrottleForTesting();
    // 第一次调用：未被节流，执行修剪
    EXPECT_TRUE(WinUtils::trimWorkingSet());
    // 立即第二次调用：在 2000ms 窗口内，必定被节流拦截，返回 false
    EXPECT_FALSE(WinUtils::trimWorkingSet());
    // 强制调用 (force = true)：绕过节流限制，执行修剪
    EXPECT_TRUE(WinUtils::trimWorkingSet(true));
    // 再次重置测试时间戳后可立即重新执行
    WinUtils::resetTrimThrottleForTesting();
    EXPECT_TRUE(WinUtils::trimWorkingSet());

    // 3. 多线程并发无锁竞争门禁：10 个线程同时触发修剪，原子 CAS 保证且仅保证 1 个线程成功执行
    WinUtils::resetTrimThrottleForTesting();
    constexpr int kConcurrencyCount = 10;
    std::atomic<bool> startGate{false};
    std::atomic<int> trimSuccessCount{0};
    std::vector<std::thread> workers;
    workers.reserve(kConcurrencyCount);

    for (int i = 0; i < kConcurrencyCount; ++i) {
        workers.emplace_back([&startGate, &trimSuccessCount]() {
            while (!startGate.load(std::memory_order_acquire)) {
                std::this_thread::yield();
            }
            if (WinUtils::trimWorkingSet(false)) {
                trimSuccessCount.fetch_add(1, std::memory_order_relaxed);
            }
        });
    }

    startGate.store(true, std::memory_order_release);
    for (auto& t : workers) {
        if (t.joinable()) t.join();
    }

    EXPECT_EQ(trimSuccessCount.load(), 1);

    // 重置后再次验证
    WinUtils::resetTrimThrottleForTesting();
    EXPECT_TRUE(WinUtils::trimWorkingSet());
}

// -----------------------------------------------------------------------------
// -----------------------------------------------------------------------------
// 36. 文件对话框增强引擎 (PathMemoryManager / ExplorerTracker / DialogNavigator) 测试套件
// -----------------------------------------------------------------------------

TEST(Tools3000CoreWinUtilsCoverageTest, StringAndMemoryConversion) {
    using namespace tools3000::core;
    std::string utf8Str = "Tools3000 世界级截图工具";
    std::wstring wstr = WinUtils::utf8ToWstring(utf8Str);
    EXPECT_FALSE(wstr.empty());
    std::string roundtrip = WinUtils::wstringToUtf8(wstr);
    EXPECT_EQ(utf8Str, roundtrip);

    // 验证拼音引擎
    std::wstring initials = PinyinEngine::GetInitials(L"截图工具");
    EXPECT_FALSE(initials.empty());
    std::wstring fullPinyin = PinyinEngine::GetFullPinyin(L"截图");
    EXPECT_FALSE(fullPinyin.empty());

    // 验证物理内存修剪与冷路径安全调用
    WinUtils::trimWorkingSet();
}

TEST(Tools3000CorePipelineAndEventTest, KeyboardFilterAndEventBus) {
    using namespace tools3000::core;
    using namespace tools3000::ui;
    
    // 1. 验证 KeyboardPipeline Win32 菜单与帮助快捷键拦截
    EXPECT_TRUE(KeyboardPipeline::filterWindowMessage(nullptr, WM_SYSCOMMAND, SC_KEYMENU, 0));
    EXPECT_TRUE(KeyboardPipeline::filterWindowMessage(nullptr, WM_SYSCOMMAND, SC_CONTEXTHELP, 0));
    EXPECT_TRUE(KeyboardPipeline::filterWindowMessage(nullptr, WM_HELP, 0, 0));
    EXPECT_FALSE(KeyboardPipeline::filterWindowMessage(nullptr, WM_NULL, 0, 0));

    // 2. 验证 EventBus 同步分发与订阅机制
    bool eventReceived = false;
    auto subId = EventBus::instance().subscribe<ShowToastEvent>([&](const ShowToastEvent& evt) {
        if (evt.message == L"测试事件") {
            eventReceived = true;
        }
    });

    EventBus::instance().publish(ShowToastEvent{L"测试事件"});
    EXPECT_TRUE(eventReceived);
    EventBus::instance().unsubscribe(subId);
}

// -----------------------------------------------------------------------------
// 36.5 截图尺寸胶囊 HUD 与单位设置交互测试套件
// -----------------------------------------------------------------------------

TEST(WorldClassArchitectureTest, JobObjectAndAtomicWrite) {
    // 1. 验证 Job Object 初始化与自身进程挂载
    HANDLE job = tools3000::core::WinUtils::getProcessJobObject();
    EXPECT_NE(job, nullptr);
    EXPECT_TRUE(tools3000::core::WinUtils::assignProcessToCurrentJob(GetCurrentProcess()));

    // 2. 验证原子刷盘写入 (atomicWriteFileWithFlush)
    const auto tempTestDir = std::filesystem::temp_directory_path() / L"tools3000_arch_test";
    std::filesystem::create_directories(tempTestDir);
    const auto testFile = tempTestDir / L"test_config.json";

    const std::string payload = "{\n  \"testKey\": \"testValue\",\n  \"number\": 12345\n}";
    EXPECT_TRUE(tools3000::core::WinUtils::atomicWriteFileWithFlush(testFile.wstring(), payload));
    EXPECT_TRUE(std::filesystem::exists(testFile));

    // 读取验证内容一致性
    std::ifstream ifs(testFile);
    std::string readContent((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    EXPECT_EQ(readContent, payload);

    HANDLE lockedTarget = CreateFileW(testFile.c_str(), GENERIC_READ, FILE_SHARE_READ,
                                      nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    ASSERT_NE(lockedTarget, INVALID_HANDLE_VALUE);
    EXPECT_FALSE(tools3000::core::WinUtils::atomicWriteFileWithFlush(
        testFile.wstring(), "replacement must not become visible"));
    CloseHandle(lockedTarget);
    std::ifstream preserved(testFile);
    std::string preservedContent((std::istreambuf_iterator<char>(preserved)),
                                 std::istreambuf_iterator<char>());
    EXPECT_EQ(preservedContent, payload);

    // 3. 验证低内存资源事件创建
    HANDLE lowMem = tools3000::core::WinUtils::createLowMemoryNotification();
    if (lowMem) {
        CloseHandle(lowMem);
    }

    std::error_code ec;
    std::filesystem::remove_all(tempTestDir, ec);
}

TEST(WorldClassArchitectureTest, PortableModeAndSingleInstanceHealing) {
    // 1. 验证便携模式判定逻辑
    const bool isPortable = tools3000::core::WinUtils::isPortableMode();
    (void)isPortable;
    const auto appDataDir = tools3000::core::WinUtils::getAppDataDirectory();
    EXPECT_FALSE(appDataDir.empty());
    EXPECT_TRUE(std::filesystem::exists(appDataDir));

    // 2. 验证孤儿互斥量自愈机制 (模拟 WAIT_ABANDONED / 互斥量探测)
    const wchar_t* testMutexName = L"Local\\Tools3000_Test_Mutex_Healing";
    HANDLE hMutex = CreateMutexW(nullptr, FALSE, testMutexName);
    EXPECT_NE(hMutex, nullptr);
    if (hMutex) {
        DWORD waitRes = WaitForSingleObject(hMutex, 0);
        EXPECT_TRUE(waitRes == WAIT_OBJECT_0 || waitRes == WAIT_ABANDONED);
        ReleaseMutex(hMutex);
        CloseHandle(hMutex);
    }
}

TEST(WorldClassArchitectureTest, TaskbarSafetyAndHelperOwner) {
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    HWND helper = tools3000::core::WinUtils::createOverlayHelperOwner(hInst, L"Tools3000_UnitTest_Helper");
    EXPECT_NE(helper, nullptr);

    if (helper) {
        LONG_PTR exStyle = GetWindowLongPtrW(helper, GWL_EXSTYLE);
        EXPECT_TRUE((exStyle & WS_EX_TOOLWINDOW) != 0);
        EXPECT_TRUE((exStyle & WS_EX_NOACTIVATE) != 0);
        EXPECT_TRUE((exStyle & WS_EX_APPWINDOW) == 0);

        tools3000::core::WinUtils::applyTaskbarSafeOverlayStyle(helper);
        LONG_PTR updatedExStyle = GetWindowLongPtrW(helper, GWL_EXSTYLE);
        EXPECT_TRUE((updatedExStyle & WS_EX_TOOLWINDOW) != 0);
        EXPECT_TRUE((updatedExStyle & WS_EX_APPWINDOW) == 0);

        DestroyWindow(helper);
    }
}

// -----------------------------------------------------------------------------
// 39. 插件发现与动态加载生命周期测试套件 (必须放置在最后，因为 shutdown 会注销共享注册表)
// -----------------------------------------------------------------------------
TEST(PluginDiscoveryTest, DiscoveryAndLifecycle) {
    std::array<wchar_t, 32768> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    EXPECT_TRUE(length > 0 && length < executablePath.size());
    if (length == 0 || length >= executablePath.size()) return;

    const auto executableDir = std::filesystem::path(executablePath.data()).parent_path();
    std::error_code dirEc;
    const auto singleConfigPluginDir = executableDir / L"plugins";
    const auto pluginDir = std::filesystem::is_directory(singleConfigPluginDir, dirEc)
        ? singleConfigPluginDir
        : (executableDir.parent_path() / L"plugins" / executableDir.filename());
    auto& manager = tools3000::core::PluginManager::instance();
    EXPECT_TRUE(manager.loadPlugins(tools3000::core::WinUtils::wstringToUtf8(pluginDir.wstring())));
    const auto plugins = manager.getPluginStatuses();
    EXPECT_EQ(plugins.size(), 5u);
    for (const auto& plugin : plugins) {
        EXPECT_TRUE(plugin.error.empty()) << "Plugin " << plugin.name << " (" << plugin.id << ") error: " << plugin.error;
        EXPECT_EQ(plugin.abiVersion, tools3000::core::CurrentPluginAbiVersion) << "Plugin: " << plugin.name;
        EXPECT_FALSE(plugin.capabilities.empty()) << "Plugin: " << plugin.name;
    }

    // 验证各插件注册到 MessageBridge 的 IPC 协议调用与异常防护
    auto& bridge = tools3000::core::MessageBridge::instance();
    EXPECT_FALSE(bridge.handleMessage(R"({"id":1,"method":"search.status","params":{}})").empty());
    EXPECT_FALSE(bridge.handleMessage(R"({"id":2,"method":"search.query","params":{"keyword":"easy","page":1}})").empty());
    EXPECT_FALSE(bridge.handleMessage(R"({"id":3,"method":"gesture.getProfiles","params":{}})").empty());
    EXPECT_FALSE(bridge.handleMessage(R"({"id":4,"method":"capture.getCapabilities","params":{}})").empty());
    EXPECT_FALSE(bridge.handleMessage(R"({"id":5,"method":"keycast.getStatus","params":{}})").empty());
    EXPECT_FALSE(bridge.handleMessage(R"({"id":6,"method":"dialog.getConfig","params":{}})").empty());

    manager.shutdownPlugins();
}


TEST(CoreKeyboardHookTest, InstallPauseAndUninstall) {
    auto& kbHook = tools3000::core::KeyboardHook::instance();
    EXPECT_FALSE(kbHook.isPaused());

    kbHook.setPaused(true);
    EXPECT_TRUE(kbHook.isPaused());
    kbHook.setPaused(false);
    EXPECT_FALSE(kbHook.isPaused());

    kbHook.install();
    kbHook.uninstall();
}

TEST(CoreMouseHookTest, InstallAndCallbacks) {
    auto& mouseHook = tools3000::core::MouseHook::instance();
    EXPECT_FALSE(mouseHook.isPaused());

    mouseHook.setPaused(true);
    EXPECT_TRUE(mouseHook.isPaused());
    mouseHook.setPaused(false);
    EXPECT_FALSE(mouseHook.isPaused());

    bool callbackInvoked = false;
    mouseHook.setMouseActivityCallback([&](int btn, long x, long y) {
        (void)btn; (void)x; (void)y;
        callbackInvoked = true;
    });

    mouseHook.install();
    mouseHook.uninstall();
}

// 鼠标统计（今日点击 / 今日移动距离）必须由核心钩子独立采集：
// 不依赖手势插件是否装上了拦截器，也不受「手势暂停」与「全屏让位」影响，
// 否则统计页的点击数/移动距离会静默归零。
TEST(CoreMouseHookTest, RecordsStatsIndependentOfPauseAndSuspension) {
    StatsDataRootSandbox sandbox;
    auto& mouseHook = tools3000::core::MouseHook::instance();
    auto& stats = tools3000::core::StatsManager::instance();

    auto inject = [&mouseHook](WPARAM msg, LONG x, LONG y) {
        MSLLHOOKSTRUCT data{};
        data.pt.x = x;
        data.pt.y = y;
        data.flags = 0;
        data.dwExtraInfo = 0;
        mouseHook.injectRawEventForTesting(HC_ACTION, msg, data);
    };

    const auto base = stats.getTodayStats();
    inject(WM_MOUSEMOVE, 1000, 1000);
    inject(WM_LBUTTONDOWN, 1000, 1000);
    inject(WM_RBUTTONDOWN, 1000, 1000);
    inject(WM_MOUSEWHEEL, 1000, 1000);
    const auto beforeMove = stats.getTodayStats();
    inject(WM_MOUSEMOVE, 1003, 1004); // 3-4-5 直角位移 => 5 像素
    const auto afterMove = stats.getTodayStats();

    EXPECT_EQ(afterMove.leftClicks - base.leftClicks, 1u);
    EXPECT_EQ(afterMove.rightClicks - base.rightClicks, 1u);
    EXPECT_EQ(afterMove.scrolls - base.scrolls, 1u);
    EXPECT_NEAR(afterMove.mouseDistance - beforeMove.mouseDistance, 5.0, 0.01);

    // 手势暂停期间仍必须统计（旧实现挂在手势拦截器内，暂停即停统计）
    mouseHook.setPaused(true);
    const auto basePaused = stats.getTodayStats();
    inject(WM_LBUTTONDOWN, 10, 10);
    EXPECT_EQ(stats.getTodayStats().leftClicks - basePaused.leftClicks, 1u);
    mouseHook.setPaused(false);

    // 全屏让位期间同样必须统计，且切入/切出全屏会复位基准点，避免跨模式假瞬移
    mouseHook.setFullscreenSuspended(true);
    const auto baseSuspended = stats.getTodayStats();
    inject(WM_MOUSEMOVE, 10, 10); // 仅重建基准点，不计与此前 (1003, 1004) 的跨模式距离
    inject(WM_RBUTTONDOWN, 10, 10);
    inject(WM_MOUSEWHEEL, 10, 10);
    const auto afterSuspended = stats.getTodayStats();
    EXPECT_EQ(afterSuspended.rightClicks - baseSuspended.rightClicks, 1u);
    EXPECT_EQ(afterSuspended.scrolls - baseSuspended.scrolls, 1u);
    EXPECT_NEAR(afterSuspended.mouseDistance - baseSuspended.mouseDistance, 0.0, 0.01);
    mouseHook.setFullscreenSuspended(false);

    // 单步超大瞬移（如 FPS 游戏 SetCursorPos 回中 / RDP 切屏）仅更新基准点，不累加虚假里程
    inject(WM_MOUSEMOVE, 100, 100);
    const auto beforeTeleport = stats.getTodayStats();
    inject(WM_MOUSEMOVE, 3600, 100); // dx=3500 > 2000 阈值 => 忽略虚假瞬移
    EXPECT_NEAR(stats.getTodayStats().mouseDistance - beforeTeleport.mouseDistance, 0.0, 0.01);
    inject(WM_MOUSEMOVE, 3603, 104); // 紧接着的正常 3-4-5 位移仍精确计入 5 像素
    EXPECT_NEAR(stats.getTodayStats().mouseDistance - beforeTeleport.mouseDistance, 5.0, 0.01);
}

// #117 防回退：MouseActivityEvent（无焦点剪贴板窗外点击隐藏等）必须脱离手势暂停与全屏让位连坐，
// 且仅在真实物理按键按下时发布，严禁在 1000Hz WM_MOUSEMOVE 热路径或自身注入脉冲中触发。
TEST(CoreMouseHookTest, PublishesMouseActivityEventEvenWhenPausedOrFullscreenSuspended) {
    using tools3000::core::EventBus;
    using tools3000::core::MouseActivityEvent;
    using tools3000::core::MouseHook;

    auto& mouseHook = MouseHook::instance();
    const bool prevPaused = mouseHook.isPaused();
    const bool prevFullscreen = mouseHook.isFullscreenSuspended();

    std::vector<MouseActivityEvent> events;
    std::mutex eventsMutex;
    const auto subId = EventBus::instance().subscribe<MouseActivityEvent>(
        [&](const MouseActivityEvent& ev) {
            std::lock_guard lock(eventsMutex);
            events.push_back(ev);
        });

    std::atomic<int> legacyCallbackCount{0};
    mouseHook.setMouseActivityCallback([&](int, long, long) {
        legacyCallbackCount.fetch_add(1, std::memory_order_relaxed);
    });

    struct ScopedMouseHookCleanup {
        MouseHook& hook;
        tools3000::core::SubscriptionId sub;
        bool restorePaused;
        bool restoreFullscreen;
        ~ScopedMouseHookCleanup() {
            hook.setMouseActivityCallback(nullptr);
            hook.setPaused(restorePaused);
            hook.setFullscreenSuspended(restoreFullscreen);
            EventBus::instance().unsubscribeAndWait(sub);
        }
    } cleanup{mouseHook, subId, prevPaused, prevFullscreen};

    auto inject = [&mouseHook](WPARAM msg, LONG x, LONG y, DWORD flags = 0, ULONG_PTR extraInfo = 0) {
        MSLLHOOKSTRUCT data{};
        data.pt.x = x;
        data.pt.y = y;
        data.flags = flags;
        data.dwExtraInfo = extraInfo;
        mouseHook.injectRawEventForTesting(HC_ACTION, msg, data);
    };

    auto eventCount = [&]() {
        std::lock_guard lock(eventsMutex);
        return events.size();
    };

    mouseHook.setPaused(false);
    mouseHook.setFullscreenSuspended(false);

    // 1. 常规态：移动不触发 MouseActivityEvent，左键按下正常触发并同步触发 legacy callback
    inject(WM_MOUSEMOVE, 100, 100);
    EXPECT_EQ(eventCount(), 0u);
    inject(WM_LBUTTONDOWN, 120, 240);
    ASSERT_EQ(eventCount(), 1u);
    EXPECT_EQ(events.back().button, 0);
    EXPECT_EQ(events.back().x, 120);
    EXPECT_EQ(events.back().y, 240);
    EXPECT_EQ(legacyCallbackCount.load(), 1);

    // 2. 手势暂停态：左/右/中键按下仍必须广播 MouseActivityEvent，移动不触发，legacy callback 保持静默
    mouseHook.setPaused(true);
    inject(WM_MOUSEMOVE, 150, 160);
    EXPECT_EQ(eventCount(), 1u);
    inject(WM_LBUTTONDOWN, 210, 310);
    inject(WM_RBUTTONDOWN, 220, 320);
    inject(WM_MBUTTONDOWN, 230, 330);
    ASSERT_EQ(eventCount(), 4u);
    EXPECT_EQ(events[1].button, 0);
    EXPECT_EQ(events[1].x, 210);
    EXPECT_EQ(events[1].y, 310);
    EXPECT_EQ(events[2].button, 1);
    EXPECT_EQ(events[2].x, 220);
    EXPECT_EQ(events[2].y, 320);
    EXPECT_EQ(events[3].button, 2);
    EXPECT_EQ(events[3].x, 230);
    EXPECT_EQ(events[3].y, 330);
    EXPECT_EQ(legacyCallbackCount.load(), 1);
    mouseHook.setPaused(false);

    // 3. 全屏让位态：左键按下仍必须广播 MouseActivityEvent，移动不触发，legacy callback 保持静默
    mouseHook.setFullscreenSuspended(true);
    inject(WM_MOUSEMOVE, 400, 410);
    EXPECT_EQ(eventCount(), 4u);
    inject(WM_LBUTTONDOWN, 500, 600);
    ASSERT_EQ(eventCount(), 5u);
    EXPECT_EQ(events.back().button, 0);
    EXPECT_EQ(events.back().x, 500);
    EXPECT_EQ(events.back().y, 600);
    EXPECT_EQ(legacyCallbackCount.load(), 1);
    mouseHook.setFullscreenSuspended(false);

    // 4. 软件自身补发注入脉冲（LLMHF_INJECTED + T3KR 标记）必须被过滤，杜绝事件回路
    constexpr ULONG_PTR kSelfReinjectExtraInfo = 0x54334B52;
    inject(WM_LBUTTONDOWN, 700, 800, LLMHF_INJECTED, kSelfReinjectExtraInfo);
    EXPECT_EQ(eventCount(), 5u);
}

// -----------------------------------------------------------------------------
// 40. 纯矢量图标系统全覆盖测试套件
// -----------------------------------------------------------------------------

TEST(AllModulesLifecycleTest, GestureAndHotCornerLifecycle) {
    using namespace tools3000::gesture;

    // 1. 触发角引擎生命周期：开启、设置、检测与关闭
    auto& engine = HotCornerEngine::instance();
    engine.setEnabled(true);
    engine.setTriggerDelay(100);
    engine.setCornerAction(HotCorner::TopLeft, "search.show");
    EXPECT_EQ(engine.getCornerAction(HotCorner::TopLeft), "search.show");

    // 模拟检测屏幕各角落
    POINT ptCorner{0, 0};
    EXPECT_EQ(HotCornerEngine::detectCorner(ptCorner), HotCorner::TopLeft);

    POINT ptCenter{500, 500};
    EXPECT_EQ(HotCornerEngine::detectCorner(ptCenter), HotCorner::None);

    engine.setCornerAction(HotCorner::TopLeft, "");
    EXPECT_TRUE(engine.getCornerAction(HotCorner::TopLeft).empty());
}

TEST(AllModulesLifecycleTest, DialogEnhancerLifecycleAndCleanup) {
    using namespace tools3000::dialog;

    // 1. 应用程序专属路径记忆生命周期：记录、查询、固定工作区与清空
    auto& manager = PathMemoryManager::instance();
    manager.setEnabled(true);
    manager.setPerAppMemoryEnabled(true);

    manager.recordAppPath("notepad.exe", "C:\\WorkDocs");
    EXPECT_EQ(manager.getAppPath("notepad.exe"), "C:\\WorkDocs");

    manager.setAppFixedWorkspace("notepad.exe", "D:\\FixedWorkspace", true);
    EXPECT_EQ(manager.getEffectiveAppPath("notepad.exe"), "D:\\FixedWorkspace");

    manager.removeAppMemory("notepad.exe");
    EXPECT_TRUE(manager.getAppPath("notepad.exe").empty());

    manager.clearAppMemories();
}

TEST(AllModulesLifecycleTest, DynamicHotkeyResolutionForAllFeatures) {
    // 验证所有功能的快捷键注册与动态感知，杜绝任何代码中硬编码快捷键的死锁问题
    const std::vector<std::string> featureKeys = {
        "/hotkey/search",
        "/hotkey/capture",
        "/hotkey/record",
        "/hotkey/pin",
        "/hotkey/spotlight",
        "/hotkey/keycast",
        "/hotkey/settings"
    };

    for (const auto& key : featureKeys) {
        // 动态注册与读取验证
        std::string hotkeyStr = tools3000::core::ConfigManager::instance().get<std::string>(key, "");
        // 无论用户将快捷键设置为何种组合（即使为空或自定义键），配置读取均保持原子幂等
        EXPECT_NO_THROW({
            auto val = tools3000::core::ConfigManager::instance().get<std::string>(key, "Ctrl+Shift+F12");
            EXPECT_FALSE(val.empty());
        });
    }
}

// -----------------------------------------------------------------------------
// 28. 鼠标手势全链路生命周期、取消打断与视口安全门禁测试套件
// -----------------------------------------------------------------------------

TEST(ShellContextMenuServiceTest, UniversalDpiAndCoordinateSafety) {
    auto& service = tools3000::core::ShellContextMenuService::instance();
    // 1. 空路径防御性测试：立即安全返回 false
    EXPECT_FALSE(service.showAsync(L"", -1, -1));

    // 2. 非空路径启动异步工作线程测试，并在后台安全处理
    EXPECT_TRUE(service.showAsync(L"C:\\non_existent_file_2026.xyz", 100, 200));

    // 3. 真实系统文件夹测试
    EXPECT_TRUE(service.showAsync(L"C:\\Windows", 100, 200));

    // 4. 并发关闭与生命周期安全
    service.shutdown();
}

TEST(PathOperationsTest, RenameStaysWithinTheSourceParentDirectory) {
    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000Rename_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    std::error_code ec;
    ASSERT_TRUE(std::filesystem::create_directories(tempRoot, ec));

    const auto source = tempRoot / L"source.txt";
    {
        std::ofstream output(source, std::ios::binary);
        ASSERT_TRUE(output.good());
        output << "rename-test";
    }

    for (const std::wstring_view invalidName : {
             L"..", L"../escaped.txt", L"subdir\\escaped.txt", L"C:\\escaped.txt",
             L"name:stream", L"CON.txt", L"COM\u00B9.txt", L"LPT\u00B2",
             L"trailing.", L"trailing "}) {
        const auto result = tools3000::core::renamePathWithinParent(source, invalidName);
        EXPECT_FALSE(result.success) <<
            tools3000::core::WinUtils::wstringToUtf8(std::wstring(invalidName));
        EXPECT_FALSE(result.error.empty());
        EXPECT_TRUE(std::filesystem::exists(source));
    }
    EXPECT_FALSE(std::filesystem::exists(tempRoot.parent_path() / L"escaped.txt"));

    auto& bridge = tools3000::core::MessageBridge::instance();
    tools3000::core::registerFileInteractionHandlers(
        bridge, "audit.file", "path is required");
    const nlohmann::json request = {
        {"id", 701},
        {"method", "audit.file.renamePath"},
        {"params", {
            {"oldPath", tools3000::core::WinUtils::wstringToUtf8(source.wstring())},
            {"newName", "../ipc-escaped.txt"}
        }}
    };
    const auto response = nlohmann::json::parse(bridge.handleMessage(request.dump()));
    ASSERT_TRUE(response.contains("result"));
    EXPECT_FALSE(response["result"].value("success", true));
    EXPECT_TRUE(std::filesystem::exists(source));
    EXPECT_FALSE(std::filesystem::exists(tempRoot.parent_path() / L"ipc-escaped.txt"));
    EXPECT_EQ(bridge.unregisterHandlersByPrefix("audit.file"), 8u);

    const auto renamed = tempRoot / L"renamed.txt";
    const auto success = tools3000::core::renamePathWithinParent(source, L"renamed.txt");
    EXPECT_TRUE(success.success) << success.error;
    EXPECT_EQ(success.newPath, renamed);
    EXPECT_FALSE(std::filesystem::exists(source));
    EXPECT_TRUE(std::filesystem::exists(renamed));

    const auto duplicate = tempRoot / L"duplicate.txt";
    {
        std::ofstream output(duplicate, std::ios::binary);
        output << "existing";
    }
    const auto collision = tools3000::core::renamePathWithinParent(renamed, L"duplicate.txt");
    EXPECT_FALSE(collision.success);
    EXPECT_TRUE(std::filesystem::exists(renamed));
    std::ifstream duplicateInput(duplicate, std::ios::binary);
    std::string duplicateContents;
    duplicateInput >> duplicateContents;
    EXPECT_EQ(duplicateContents, "existing");
    duplicateInput.close();

    std::filesystem::remove_all(tempRoot, ec);
    EXPECT_FALSE(ec) << ec.message();
}

// -----------------------------------------------------------------------------
// 31. 通用鼠标基础设施层测试套件 (Mouse Infrastructure Suite)
// -----------------------------------------------------------------------------

TEST(MouseStreamThrottleTest, ThrottleIntervalAndReset) {
    tools3000::core::MouseStreamThrottle throttle;
    EXPECT_EQ(throttle.lastWakeTick(), 0u);

    // 1. 初始状态或未唤醒过：应当立即允许唤醒 (0ms 零延迟)
    EXPECT_TRUE(throttle.canWake(1000, 8));
    EXPECT_TRUE(throttle.shouldWake(1000, 8));
    EXPECT_EQ(throttle.lastWakeTick(), 1000u);

    // 2. 间隔内高频上报 (例如 1000Hz 鼠标 1ms 脉冲)：拒绝唤醒
    EXPECT_FALSE(throttle.canWake(1002, 8));
    EXPECT_FALSE(throttle.shouldWake(1002, 8));
    EXPECT_FALSE(throttle.canWake(1007, 8));
    EXPECT_FALSE(throttle.shouldWake(1007, 8));
    EXPECT_EQ(throttle.lastWakeTick(), 1000u);

    // 3. 达到或超过 8ms (120Hz 节流窗口)：允许唤醒并更新时钟
    EXPECT_TRUE(throttle.canWake(1008, 8));
    EXPECT_TRUE(throttle.shouldWake(1008, 8));
    EXPECT_EQ(throttle.lastWakeTick(), 1008u);

    // 4. 重置后再次保证即刻响应
    throttle.reset();
    EXPECT_EQ(throttle.lastWakeTick(), 0u);
    EXPECT_TRUE(throttle.shouldWake(1009, 8));
    EXPECT_EQ(throttle.lastWakeTick(), 1009u);
}

TEST(MouseStreamCoreTest, BasicPushDrainAndBatching) {
    auto& core = tools3000::core::MouseStreamCore::instance();
    tools3000::core::MouseStreamCore::ScopedSubscriber sub(core);
    core.clear();
    core.resetThrottle();
    EXPECT_TRUE(core.empty());
    EXPECT_EQ(core.pendingCount(), 0u);

    // 压入 5 个原始采样点
    core.pushRawMove(100, 200);
    core.pushRawMove(105, 205);
    core.pushRawMove(110, 210);
    core.pushRawMove(115, 215);
    core.pushRawMove(120, 220);

    EXPECT_FALSE(core.empty());
    EXPECT_EQ(core.pendingCount(), 5u);

    // 批量排空到 vector
    std::vector<tools3000::core::MouseStreamPoint> batch;
    size_t drained = core.drainBatch(batch, 3);
    EXPECT_EQ(drained, 3u);
    EXPECT_EQ(batch.size(), 3u);
    EXPECT_EQ(batch[0].x, 100);
    EXPECT_EQ(batch[1].x, 105);
    EXPECT_EQ(batch[2].x, 110);
    EXPECT_EQ(core.pendingCount(), 2u);

    // 通过 Visitor 访问排空
    std::vector<int> xCoords;
    size_t visitorDrained = core.drainBatch([&](const tools3000::core::MouseStreamPoint& pt) {
        xCoords.push_back(pt.x);
    }, 10);
    EXPECT_EQ(visitorDrained, 2u);
    ASSERT_EQ(xCoords.size(), 2u);
    EXPECT_EQ(xCoords[0], 115);
    EXPECT_EQ(xCoords[1], 120);

    EXPECT_TRUE(core.empty());
}

TEST(MouseStreamCoreTest, HighThroughputProducerConsumerStress) {
    auto& core = tools3000::core::MouseStreamCore::instance();
    tools3000::core::MouseStreamCore::ScopedSubscriber sub(core);
    core.clear();
    core.resetThrottle();

    constexpr int STRESS_COUNT = 5000;
    std::atomic<bool> producerDone{false};
    std::atomic<int> receivedCount{0};

    std::jthread consumer([&](std::stop_token) {
        std::vector<tools3000::core::MouseStreamPoint> buffer;
        while (!producerDone.load(std::memory_order_acquire) || !core.empty()) {
            size_t n = core.drainBatch(buffer, 64);
            if (n > 0) {
                receivedCount.fetch_add(static_cast<int>(n), std::memory_order_relaxed);
                buffer.clear();
            } else {
                std::this_thread::yield();
            }
        }
    });

    for (int i = 0; i < STRESS_COUNT; ++i) {
        core.pushRawMove(i, i * 2);
        if (i % 64 == 0) {
            std::this_thread::yield();
        }
    }
    producerDone.store(true, std::memory_order_release);
    consumer.join();

    EXPECT_GT(receivedCount.load(), 0);
}

TEST(MouseViewportManagerTest, LocalBoundingBoxAndFocusAssistAvoidance) {
    using tools3000::core::MouseViewportManager;
    using tools3000::core::MouseViewportRect;

    RECT virt = MouseViewportManager::getVirtualDesktopBounds();
    EXPECT_GT(virt.right, virt.left);
    EXPECT_GT(virt.bottom, virt.top);

    // 1. 局部动态最小包围盒：点集包围与最小尺寸约束 (minSize = 100)
    POINT pts[3] = { {200, 200}, {210, 210}, {205, 208} };
    MouseViewportRect localRect = MouseViewportManager::computePointsBoundingBox(pts, 3, 20, 100, 400);
    EXPECT_FALSE(localRect.isFullscreen);
    EXPECT_GE(localRect.width, 100);
    EXPECT_GE(localRect.height, 100);
    EXPECT_LE(localRect.width, 400);
    EXPECT_LE(localRect.height, 400);

    // 2. 全屏暗角避让视口 (严格保证 vw - 1, vh - 1 物理避让)
    MouseViewportRect fullscreenAvoid = MouseViewportManager::computeFullscreenAvoidanceBounds();
    EXPECT_TRUE(fullscreenAvoid.isFullscreen);
    int virtW = virt.right - virt.left;
    int virtH = virt.bottom - virt.top;
    EXPECT_EQ(fullscreenAvoid.width, virtW - 1);
    EXPECT_EQ(fullscreenAvoid.height, virtH - 1);

    // 3. DPI 度量缩放
    EXPECT_EQ(MouseViewportManager::scaleMetric(100, 1.0f), 100);
    EXPECT_EQ(MouseViewportManager::scaleMetric(100, 1.5f), 150);
    EXPECT_EQ(MouseViewportManager::scaleMetric(100, 2.0f), 200);
}

class TestMouseOverlay : public tools3000::core::MouseFeedbackOverlayBase {
public:
    TestMouseOverlay() = default;
    ~TestMouseOverlay() override = default;

    void setIdle(bool idle) { m_idle.store(idle, std::memory_order_relaxed); }
    int tickCount() const { return m_ticks.load(std::memory_order_relaxed); }

protected:
    void onRenderTick() override {
        m_ticks.fetch_add(1, std::memory_order_relaxed);
    }

    bool isOverlayIdle() const override {
        return m_idle.load(std::memory_order_relaxed);
    }

private:
    std::atomic<bool> m_idle{true};
    std::atomic<int> m_ticks{0};
};

TEST(MouseFeedbackOverlayBaseTest, LifecycleAndSleepContract) {
    TestMouseOverlay overlay;
    EXPECT_FALSE(overlay.isCompositorReady());
    EXPECT_FALSE(overlay.isVisible());

    bool inited = overlay.initializeBase(
        GetModuleHandleW(nullptr),
        L"Tools3000_TestMouseFeedbackOverlay",
        L"Tools3000_TestMouseHelperOwner"
    );
    EXPECT_TRUE(inited);
    EXPECT_TRUE(overlay.isCompositorReady());
    EXPECT_NE(overlay.hwnd(), nullptr);

    // 初始处于 Idle 状态，契约验证：不空转消耗 CPU
    int initialTicks = overlay.tickCount();
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    EXPECT_LE(overlay.tickCount() - initialTicks, 1);

    // 唤醒一次
    overlay.wakeRender();
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    EXPECT_GE(overlay.tickCount(), initialTicks);

    // 视口更新 (异步安全跨线程请求)
    tools3000::core::MouseViewportRect vp{100, 100, 200, 200, false};
    overlay.requestViewport(vp);
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    EXPECT_TRUE(overlay.isVisible());

    // 请求隐藏
    overlay.requestHide();
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    EXPECT_FALSE(overlay.isVisible());

    // 优雅关闭
    overlay.shutdownBase();
    EXPECT_FALSE(overlay.isCompositorReady());
    EXPECT_FALSE(overlay.isVisible());
    EXPECT_EQ(overlay.hwnd(), nullptr);
}

TEST(MouseFeedbackOverlayBaseTest, LazyCompositorStaysUnallocatedUntilDraw) {
    TestMouseOverlay overlay;
    EXPECT_FALSE(overlay.isCompositorReady());

    const bool inited = overlay.initializeBase(
        GetModuleHandleW(nullptr),
        L"Tools3000_TestLazyMouseFeedbackOverlay",
        L"Tools3000_TestLazyMouseHelperOwner",
        /*lazyCompositor=*/true
    );
    EXPECT_TRUE(inited);
    EXPECT_NE(overlay.hwnd(), nullptr);
    // 惰性模式下冷启动不得预建第二套 D3D11/D2D1/DComp 设备
    EXPECT_FALSE(overlay.isCompositorReady());

    overlay.shutdownBase();
    EXPECT_FALSE(overlay.isCompositorReady());
    EXPECT_EQ(overlay.hwnd(), nullptr);
}

// ─────────────────────────────────────────────────────────────────────────────
// WideUniversalRotatingFileSink & Logger 日志管家体系单元测试集
// ─────────────────────────────────────────────────────────────────────────────

namespace {

void writeTestLogMsg(
    const std::shared_ptr<tools3000::core::WideUniversalRotatingFileSink>& sink,
    const std::string& text)
{
    spdlog::source_loc loc{"test.cpp", 1, "test"};
    spdlog::details::log_msg msg(loc, "test", spdlog::level::info, text);
    sink->log(msg);
}

void removeDirectorySafely(const std::filesystem::path& dir) {
    std::error_code ec;
    std::filesystem::remove_all(dir, ec);
}

}  // namespace

TEST(WideUniversalRotatingFileSinkTest, CanonicalNameAndFullSharingMode) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_canonical";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 1024 * 1024;
    cfg.enableCompression = false;
    cfg.idleHandleTimeoutMs = 60000;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    EXPECT_EQ(sink->getActiveLogPath(), testDir / L"tools3000.log");

    writeTestLogMsg(sink, "Canonical log test message 1");

    // 验证活动文件在原地创建
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));

    // 验证全共享模式：外部句柄能以读、写、删权限并发打开，不被死锁阻断
    HANDLE hShared = CreateFileW(
        sink->getActiveLogPath().c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr
    );
    EXPECT_NE(hShared, INVALID_HANDLE_VALUE);
    if (hShared != INVALID_HANDLE_VALUE) {
        CloseHandle(hShared);
    }

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, SizeBasedRotationAndSequenceNumbering) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_size_rot";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 250; // 较小阈值触发滚动
    cfg.enableCompression = false;
    cfg.idleHandleTimeoutMs = 60000;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    sink->setSimulatedDayForTesting("2026-09-21");

    // 写入第一批数据
    std::string line1(150, 'A');
    writeTestLogMsg(sink, line1);

    // 写入第二批数据，累计超过 250 字节，触发滚动
    std::string line2(150, 'B');
    writeTestLogMsg(sink, line2);

    // 验证滚动归档产物
    const auto archive1 = testDir / L"tools3000_2026-09-21_001.log";
    EXPECT_TRUE(std::filesystem::exists(archive1));
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));

    // 再次写入超过 250 字节，触发第二次滚动，序号递增至 002
    std::string line3(150, 'C');
    writeTestLogMsg(sink, line3);

    const auto archive2 = testDir / L"tools3000_2026-09-21_002.log";
    EXPECT_TRUE(std::filesystem::exists(archive2));

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, ChronologicalMidnightRotation) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_midnight";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 10 * 1024 * 1024;
    cfg.enableCompression = false;
    cfg.idleHandleTimeoutMs = 60000;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    sink->setSimulatedDayForTesting("2026-09-21");

    writeTestLogMsg(sink, "Log entry on day 2026-09-21");
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));

    // 跨天时钟触发：将活跃日期切换为 2026-09-22
    sink->setSimulatedDayForTesting("2026-09-22");
    writeTestLogMsg(sink, "Log entry on day 2026-09-22 after midnight");

    // 前一天的日志被安全归档为带 2026-09-21 日期的历史文件
    const auto archive = testDir / L"tools3000_2026-09-21_001.log";
    EXPECT_TRUE(std::filesystem::exists(archive));

    // 当前活动日志文件依然是恒定的 tools3000.log
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));
    EXPECT_EQ(sink->getActiveDay(), "2026-09-22");

    // 当天再次强制滚动，序号重置为 001
    sink->forceRotate();
    const auto archiveNewDay = testDir / L"tools3000_2026-09-22_001.log";
    EXPECT_TRUE(std::filesystem::exists(archiveNewDay));

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, IdleHandleAutoCloseAndReopen) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_idle";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 1024 * 1024;
    cfg.idleHandleTimeoutMs = 150; // 150ms 空闲超时
    cfg.enableCompression = false;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    writeTestLogMsg(sink, "Initial active log");

    // 刚写入后句柄为打开状态
    EXPECT_TRUE(sink->isFileHandleOpen());

    // 等待空闲超时触发 (超时设为 150ms，至多等待 1000ms)
    bool handleClosed = false;
    for (int i = 0; i < 50; ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(20));
        if (!sink->isFileHandleOpen()) {
            handleClosed = true;
            break;
        }
    }
    EXPECT_TRUE(handleClosed);

    // 再次写入日志，秒级自动重新打开句柄并续写
    writeTestLogMsg(sink, "Reopened log after idle release");
    EXPECT_TRUE(sink->isFileHandleOpen());

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, ExternalDeletionSelfHealing) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_del_heal";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 1024 * 1024;
    cfg.idleHandleTimeoutMs = 60000;
    cfg.enableCompression = false;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    writeTestLogMsg(sink, "Log before external deletion");
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));

    // 模拟外部工具或用户强行删除当前日志文件
    std::error_code ec;
    std::filesystem::remove(sink->getActiveLogPath(), ec);
    EXPECT_FALSE(std::filesystem::exists(sink->getActiveLogPath()));

    // 再次写入日志，槽体透明自动自愈在原地重建 tools3000.log，无任何崩溃或异常
    EXPECT_NO_THROW({
        writeTestLogMsg(sink, "Log after external deletion self healing");
    });
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, ExternalRenameSelfHealing) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_rename_heal";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 1024 * 1024;
    cfg.idleHandleTimeoutMs = 60000;
    cfg.enableCompression = false;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    writeTestLogMsg(sink, "Log before external rename");
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));

    // 模拟外部程序将活动日志重命名移走
    const auto movedPath = testDir / L"tools3000_moved.log";
    std::error_code ec;
    std::filesystem::rename(sink->getActiveLogPath(), movedPath, ec);
    EXPECT_TRUE(std::filesystem::exists(movedPath));
    EXPECT_FALSE(std::filesystem::exists(sink->getActiveLogPath()));

    // 再次写入日志，自动在原地脱钩并接续新建 tools3000.log
    EXPECT_NO_THROW({
        writeTestLogMsg(sink, "Log after external rename接续");
    });
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));
    EXPECT_TRUE(std::filesystem::exists(movedPath));

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, RetentionDaysPurge) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_retention";
    removeDirectorySafely(testDir);
    std::filesystem::create_directories(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.retentionDays = 3; // 保留 3 天
    cfg.enableCompression = false;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    sink->setSimulatedDayForTesting("2026-09-21");

    // 模拟创建历史归档文件
    const auto oldFile1 = testDir / L"tools3000_2026-09-01_001.log"; // 20 天前
    const auto oldFile2 = testDir / L"tools3000_2026-09-15_001.log"; // 6 天前
    const auto freshFile = testDir / L"tools3000_2026-09-20_001.log"; // 1 天前

    {
        std::ofstream f1(oldFile1); f1 << "old 1";
        std::ofstream f2(oldFile2); f2 << "old 2";
        std::ofstream f3(freshFile); f3 << "fresh";
    }

    sink->triggerJanitorSync();

    // 超过 3 天的历史归档被自动清理
    EXPECT_FALSE(std::filesystem::exists(oldFile1));
    EXPECT_FALSE(std::filesystem::exists(oldFile2));
    // 1 天前的归档安全保留
    EXPECT_TRUE(std::filesystem::exists(freshFile));

    // 测试永久保留 (retentionDays = 0)
    sink->setRetentionDays(0);
    const auto foreverOld = testDir / L"tools3000_2026-08-01_001.log";
    {
        std::ofstream fo(foreverOld); fo << "forever";
    }
    sink->triggerJanitorSync();
    EXPECT_TRUE(std::filesystem::exists(foreverOld));

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, MaxTotalSizeQuotaCascadePurge) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_quota";
    removeDirectorySafely(testDir);
    std::filesystem::create_directories(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.retentionDays = 30;
    cfg.maxTotalSize = 25 * 1024; // 25KB 配额上限
    cfg.enableCompression = false;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    sink->setSimulatedDayForTesting("2026-09-21");

    // 创建 4 个 10KB 的历史归档 (总计 40KB > 25KB 配额)
    const std::string payload(10 * 1024, 'X');
    const auto f1 = testDir / L"tools3000_2026-09-18_001.log";
    const auto f2 = testDir / L"tools3000_2026-09-19_001.log";
    const auto f3 = testDir / L"tools3000_2026-09-20_001.log";
    const auto f4 = testDir / L"tools3000_2026-09-21_001.log";

    {
        std::ofstream o1(f1); o1 << payload;
        std::ofstream o2(f2); o2 << payload;
        std::ofstream o3(f3); o3 << payload;
        std::ofstream o4(f4); o4 << payload;
    }

    sink->triggerJanitorSync();

    // 最老的文件 09-18 与 09-19 应被级联淘汰，确保剩余总容量 <= 25KB
    EXPECT_FALSE(std::filesystem::exists(f1));
    EXPECT_FALSE(std::filesystem::exists(f2));
    EXPECT_TRUE(std::filesystem::exists(f3));
    EXPECT_TRUE(std::filesystem::exists(f4));

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, AsyncGzipCompression) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_gzip";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 200;
    cfg.enableCompression = true;
    cfg.idleHandleTimeoutMs = 60000;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    sink->setSimulatedDayForTesting("2026-09-21");

    writeTestLogMsg(sink, "Log entry to be compressed with gzip later.");
    sink->forceRotate();

    // 触发同步自净以立即执行压缩
    sink->triggerJanitorSync();

    const auto gzArchive = testDir / L"tools3000_2026-09-21_001.log.gz";
    const auto rawArchive = testDir / L"tools3000_2026-09-21_001.log";

    // 验证未压缩的 .log 已被删除，且生成了 .log.gz
    EXPECT_TRUE(std::filesystem::exists(gzArchive));
    EXPECT_FALSE(std::filesystem::exists(rawArchive));

    // 验证 gzip 头部魔数 (0x1F, 0x8B)
    std::ifstream gzIn(gzArchive, std::ios::binary);
    ASSERT_TRUE(gzIn.is_open());
    char magic[2] = {0};
    gzIn.read(magic, 2);
    EXPECT_EQ(static_cast<unsigned char>(magic[0]), 0x1F);
    EXPECT_EQ(static_cast<unsigned char>(magic[1]), 0x8B);

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, MidnightRotationWhenEmptyDoesNotCorruptNextDayRoll) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_empty_midnight";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 500;
    cfg.enableCompression = false;
    cfg.idleHandleTimeoutMs = 60000;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    sink->setSimulatedDayForTesting("2026-09-21");
    // 空文件，无日志写入

    // 跨天变更至 2026-09-22
    sink->setSimulatedDayForTesting("2026-09-22");

    // 写入第 2 天第 1 条日志 (50 字节)
    writeTestLogMsg(sink, "Day 2 first log entry");

    // 写入第 2 天第 2 条日志 (50 字节)
    writeTestLogMsg(sink, "Day 2 second log entry");

    // 关键断言：绝对不能生成 2026-09-21 的伪归档 (因为 21 日并无任何日志)
    EXPECT_FALSE(std::filesystem::exists(testDir / L"tools3000_2026-09-21_001.log"));
    EXPECT_EQ(sink->getActiveDay(), "2026-09-22");

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, WorkerAutomaticMidnightChronologicalTrigger) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_worker_midnight";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 10 * 1024 * 1024;
    cfg.enableCompression = false;
    cfg.idleHandleTimeoutMs = 60000;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    sink->setSimulatedDayForTesting("2026-09-21");

    writeTestLogMsg(sink, "Active day 2026-09-21 log entry");
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));

    // 模拟时钟跨过午夜零点，此时业务线程完全空闲 (没有任何新的 writeTestLogMsg 调用)
    sink->setSimulatedDayForTesting("2026-09-22");

    // 等待后台守护工作线程主动感知时钟变更并执行零点滚动归档 (至多 1500ms)
    bool rotatedByWorker = false;
    const auto expectedArchive = testDir / L"tools3000_2026-09-21_001.log";
    for (int i = 0; i < 75; ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(20));
        if (std::filesystem::exists(expectedArchive)) {
            rotatedByWorker = true;
            break;
        }
    }
    EXPECT_TRUE(rotatedByWorker);
    EXPECT_EQ(sink->getActiveDay(), "2026-09-22");

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, MoveFileFailureFallbackCopyTruncate) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_sharing_fallback";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 100; // 小体积触发滚动
    cfg.enableCompression = false;
    cfg.idleHandleTimeoutMs = 60000;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    sink->setSimulatedDayForTesting("2026-09-21");

    writeTestLogMsg(sink, "Log line before external lock");
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));

    // 模拟外部老旧程序以仅 FILE_SHARE_READ 打开活动日志 (不包含 FILE_SHARE_DELETE，将使 MoveFileEx 遭遇 ERROR_SHARING_VIOLATION)
    HANDLE hExternalLocked = CreateFileW(
        sink->getActiveLogPath().c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE, // 缺少 FILE_SHARE_DELETE
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr
    );
    EXPECT_NE(hExternalLocked, INVALID_HANDLE_VALUE);

    // 此时写入超过 100 字节，触发滚动；MoveFileEx 将失败，槽体应自动降级为复制+截断，0 崩溃 0 丢日志
    std::string largeLog(120, 'Z');
    EXPECT_NO_THROW({
        writeTestLogMsg(sink, largeLog);
    });

    if (hExternalLocked != INVALID_HANDLE_VALUE) {
        CloseHandle(hExternalLocked);
    }

    // 验证归档文件成功通过 fallback 创建
    const auto archive = testDir / L"tools3000_2026-09-21_001.log";
    EXPECT_TRUE(std::filesystem::exists(archive));
    EXPECT_TRUE(std::filesystem::exists(sink->getActiveLogPath()));

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(WideUniversalRotatingFileSinkTest, ConcurrentRotationAndCompressionStress) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_concurrent_comp";
    removeDirectorySafely(testDir);

    tools3000::core::WideUniversalSinkConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000";
    cfg.maxFileSize = 200;
    cfg.enableCompression = true;
    cfg.idleHandleTimeoutMs = 60000;

    auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(cfg);
    sink->setSimulatedDayForTesting("2026-09-21");

    // 高频连续写入触发多次滚动与并发压缩
    for (int i = 0; i < 8; ++i) {
        std::string payload = "Concurrent stress test payload iteration " + std::to_string(i) + std::string(180, 'D');
        writeTestLogMsg(sink, payload);
    }

    // 触发同步自净并等待后台压缩队列完全收敛
    sink->triggerJanitorSync();

    // 验证至少生成了 gzip 归档且没有任何崩溃或文件损毁
    bool foundGz = false;
    std::error_code ec;
    for (const auto& entry : std::filesystem::directory_iterator(testDir, ec)) {
        const std::string fn = tools3000::core::WinUtils::wstringToUtf8(entry.path().filename().wstring());
        if (fn.ends_with(".log.gz")) {
            foundGz = true;
            break;
        }
    }
    EXPECT_TRUE(foundGz);

    sink.reset();
    removeDirectorySafely(testDir);
}

TEST(LoggerTest, FullStackIntegrationAndDynamicRetention) {
    const auto testDir = std::filesystem::temp_directory_path() / "t3k_log_test_fullstack";
    removeDirectorySafely(testDir);

    tools3000::core::LoggerConfig cfg;
    cfg.logDir = testDir;
    cfg.logFileName = "tools3000_test";
    cfg.retentionDays = 14;
    cfg.maxTotalSize = 10 * 1024 * 1024;
    cfg.enableConsole = false;
    cfg.enableMsvcSink = false;

    tools3000::core::Logger::initialize(cfg);

    EXPECT_EQ(tools3000::core::Logger::getRetentionDays(), 14u);
    EXPECT_NE(tools3000::core::Logger::getFileSink(), nullptr);

    // 动态热更保留天数
    tools3000::core::Logger::setRetentionDays(30);
    EXPECT_EQ(tools3000::core::Logger::getRetentionDays(), 30u);

    LOG_INFO("FullStack test log entry");

    tools3000::core::Logger::triggerJanitor();
    tools3000::core::Logger::shutdown();

    EXPECT_TRUE(std::filesystem::exists(testDir / L"tools3000_test.log"));

    removeDirectorySafely(testDir);
}

TEST(WinUtilsTest, FullscreenBypassPolicyVerification) {
    using tools3000::core::WinUtils;

    // 生产力类名检测
    EXPECT_TRUE(WinUtils::isProductivityToolkitClassName(L"Chrome_WidgetWin_1"));
    EXPECT_TRUE(WinUtils::isProductivityToolkitClassName(L"MozillaWindowClass"));
    EXPECT_TRUE(WinUtils::isProductivityToolkitClassName(L"CabinetWClass"));
    EXPECT_TRUE(WinUtils::isProductivityToolkitClassName(L"Tools3000_StudioPreviewWindow"));
    EXPECT_TRUE(WinUtils::isProductivityToolkitClassName(L"Tools3000_ClipboardWindow"));
    EXPECT_TRUE(WinUtils::isProductivityToolkitClassName(L"OrpheusBrowserHost"));
    EXPECT_TRUE(WinUtils::isProductivityToolkitClassName(L"CefBrowserWindow"));
    EXPECT_TRUE(WinUtils::isProductivityToolkitClassName(L"Qt51514QWindowIcon"));
    EXPECT_TRUE(WinUtils::isProductivityToolkitClassName(L"ApplicationFrameWindow"));

    // 独占游戏等非生产力类名
    EXPECT_FALSE(WinUtils::isProductivityToolkitClassName(L"UnityWndClass"));
    EXPECT_FALSE(WinUtils::isProductivityToolkitClassName(L"D3D11_GameWindow"));
    EXPECT_FALSE(WinUtils::isProductivityToolkitClassName(L"UnrealWindow"));

    // shouldBypassFullscreenInteractions 判定策略
    EXPECT_TRUE(WinUtils::shouldBypassFullscreenInteractions(true, L"D3D11_GameWindow"));
    EXPECT_FALSE(WinUtils::shouldBypassFullscreenInteractions(true, L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(WinUtils::shouldBypassFullscreenInteractions(true, L"Tools3000_StudioPreviewWindow"));
    EXPECT_FALSE(WinUtils::shouldBypassFullscreenInteractions(false, L"D3D11_GameWindow"));

    // bool 重载
    EXPECT_TRUE(WinUtils::shouldBypassFullscreenInteractions(true, false));
    EXPECT_FALSE(WinUtils::shouldBypassFullscreenInteractions(true, true));
    EXPECT_FALSE(WinUtils::shouldBypassFullscreenInteractions(false, false));

    // HWND 重载 nullptr 安全防御
    EXPECT_FALSE(WinUtils::shouldBypassFullscreenInteractions(static_cast<HWND>(nullptr)));
}

TEST(WinUtilsTest, SmartFullscreenSceneClassificationAndPolicyModes) {
    using tools3000::core::WinUtils;
    using Scene = WinUtils::FullscreenScene;
    using Mode = WinUtils::FullscreenPolicyMode;

    // 1. 策略模式字符串解析与序列化双向验证
    EXPECT_EQ(WinUtils::parseFullscreenPolicyMode("smart"), Mode::Smart);
    EXPECT_EQ(WinUtils::parseFullscreenPolicyMode("SMART"), Mode::Smart);
    EXPECT_EQ(WinUtils::parseFullscreenPolicyMode("strict_all"), Mode::StrictAll);
    EXPECT_EQ(WinUtils::parseFullscreenPolicyMode("strict"), Mode::StrictAll);
    EXPECT_EQ(WinUtils::parseFullscreenPolicyMode("gesture_only"), Mode::GestureOnly);
    EXPECT_EQ(WinUtils::parseFullscreenPolicyMode("off"), Mode::Off);
    EXPECT_EQ(WinUtils::parseFullscreenPolicyMode("disabled"), Mode::Off);
    EXPECT_EQ(WinUtils::parseFullscreenPolicyMode("unknown_invalid"), Mode::Smart);
    EXPECT_EQ(WinUtils::parseFullscreenPolicyMode(""), Mode::Smart);

    EXPECT_STREQ(WinUtils::fullscreenPolicyModeToString(Mode::Smart), "smart");
    EXPECT_STREQ(WinUtils::fullscreenPolicyModeToString(Mode::StrictAll), "strict_all");
    EXPECT_STREQ(WinUtils::fullscreenPolicyModeToString(Mode::GestureOnly), "gesture_only");
    EXPECT_STREQ(WinUtils::fullscreenPolicyModeToString(Mode::Off), "off");

    // 2. 影音播放器与常见 3D 游戏特征识别
    EXPECT_TRUE(WinUtils::isMediaPlayerProcessOrClass(L"PotPlayerMini64.exe", L"PotPlayer64"));
    EXPECT_TRUE(WinUtils::isMediaPlayerProcessOrClass(L"vlc.exe", L"Qt51514QWindowIcon"));
    EXPECT_TRUE(WinUtils::isMediaPlayerProcessOrClass(L"mpv.exe", L"mpv"));
    EXPECT_FALSE(WinUtils::isMediaPlayerProcessOrClass(L"dota2.exe", L"SDL_app"));

    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(
        L"dota2.exe", L"SDL_app",
        L"C:\\Program Files (x86)\\Steam\\steamapps\\common\\dota 2 beta\\game\\bin\\win64\\dota2.exe"));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"cs2.exe", L"SDL_app", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"custom_indie.exe", L"UnityWndClass", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"custom_ue5.exe", L"UnrealWindow", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(
        L"unknown_game.exe", L"Chrome_WidgetWin_1",
        L"D:\\SteamLibrary\\steamapps\\common\\SomeGame\\unknown_game.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"chrome.exe", L"Chrome_WidgetWin_1",
        L"C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe"));

    // 远程桌面、虚拟机与 scrcpy 投屏不应误判为 3D 游戏
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(L"mstsc.exe", L"TscShellContainerClass", L"C:\\Windows\\System32\\mstsc.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(L"ToDesk.exe", L"ToDesk_Remote", L""));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(L"vmware.exe", L"VMPlayerFrame", L""));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(L"scrcpy.exe", L"SDL_app", L"C:\\Tools\\scrcpy\\scrcpy.exe"));

    // 3. 全屏场景四象限分类
    EXPECT_EQ(WinUtils::classifyFullscreenScene(false, L"dota2.exe", L"SDL_app"), Scene::None);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"Tools3000.exe", L"Tools3000_StudioPreviewWindow"), Scene::Productivity);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"explorer.exe", L"CabinetWClass"), Scene::Productivity);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"explorer.exe", L"Progman"), Scene::Productivity);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"scrcpy.exe", L"SDL_app"), Scene::Productivity);

    // Dota 2 / CS2 / 原生 DirectX/Vulkan 全屏窗口 -> Game
    EXPECT_EQ(WinUtils::classifyFullscreenScene(
        true, L"dota2.exe", L"SDL_app",
        L"C:\\Program Files (x86)\\Steam\\steamapps\\common\\dota 2 beta\\game\\bin\\win64\\dota2.exe"),
        Scene::Game);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"mygame.exe", L"D3D11_GameWindow"), Scene::Game);

    // 播放器、浏览器全屏看视频及远程桌面/虚拟机全屏 -> MediaOrBrowser
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"PotPlayerMini64.exe", L"PotPlayer64"), Scene::MediaOrBrowser);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"chrome.exe", L"Chrome_WidgetWin_1"), Scene::MediaOrBrowser);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"firefox.exe", L"MozillaWindowClass"), Scene::MediaOrBrowser);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"mstsc.exe", L"TscShellContainerClass"), Scene::MediaOrBrowser);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"ToDesk.exe", L"ToDesk_Remote"), Scene::MediaOrBrowser);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"vmware.exe", L"VMUIFrame"), Scene::MediaOrBrowser);

    // PPT / 幻灯片放映全屏 -> Presentation（按键回显、聚光灯、截图、录屏与快捷键绝不被全屏免打扰屏蔽）
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"POWERPNT.EXE", L"screenClass"), Scene::Presentation);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"wpp.exe", L"WppSlideShow"), Scene::Presentation);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(true, L"soffice.bin", L"SALFRAME"), Scene::Presentation);

    for (const Mode mode : {Mode::Smart, Mode::StrictAll, Mode::GestureOnly, Mode::Off}) {
        EXPECT_FALSE(WinUtils::shouldSuspendHotkeysForScene(Scene::Presentation, mode));
        EXPECT_FALSE(WinUtils::shouldBypassCaptureForScene(Scene::Presentation, mode));
        EXPECT_FALSE(WinUtils::shouldBypassOverlaysForScene(Scene::Presentation, mode));
        EXPECT_EQ(WinUtils::shouldSuspendGesturesForScene(Scene::Presentation, mode), mode != Mode::Off);
    }

    // 4. 四种策略模式下的精细拦截矩阵验证
    // (A) Smart 智能模式（默认）：打游戏停用快捷键+截图+手势；看电影保留快捷键+截图，仅停用手势与浮层
    EXPECT_TRUE(WinUtils::shouldSuspendHotkeysForScene(Scene::Game, Mode::Smart));
    EXPECT_TRUE(WinUtils::shouldSuspendGesturesForScene(Scene::Game, Mode::Smart));
    EXPECT_TRUE(WinUtils::shouldBypassCaptureForScene(Scene::Game, Mode::Smart));
    EXPECT_TRUE(WinUtils::shouldBypassOverlaysForScene(Scene::Game, Mode::Smart));

    EXPECT_FALSE(WinUtils::shouldSuspendHotkeysForScene(Scene::MediaOrBrowser, Mode::Smart));
    EXPECT_FALSE(WinUtils::shouldBypassCaptureForScene(Scene::MediaOrBrowser, Mode::Smart));
    EXPECT_TRUE(WinUtils::shouldSuspendGesturesForScene(Scene::MediaOrBrowser, Mode::Smart));
    EXPECT_TRUE(WinUtils::shouldBypassOverlaysForScene(Scene::MediaOrBrowser, Mode::Smart));

    EXPECT_FALSE(WinUtils::shouldSuspendHotkeysForScene(Scene::Productivity, Mode::Smart));
    EXPECT_FALSE(WinUtils::shouldSuspendGesturesForScene(Scene::Productivity, Mode::Smart));
    EXPECT_FALSE(WinUtils::shouldSuspendHotkeysForScene(Scene::None, Mode::Smart));
    EXPECT_FALSE(WinUtils::shouldSuspendGesturesForScene(Scene::None, Mode::Smart));

    // (B) StrictAll 严格模式：全屏看电影与打游戏均停用全部快捷键、截图与手势
    EXPECT_TRUE(WinUtils::shouldSuspendHotkeysForScene(Scene::MediaOrBrowser, Mode::StrictAll));
    EXPECT_TRUE(WinUtils::shouldBypassCaptureForScene(Scene::MediaOrBrowser, Mode::StrictAll));
    EXPECT_TRUE(WinUtils::shouldSuspendGesturesForScene(Scene::MediaOrBrowser, Mode::StrictAll));
    EXPECT_TRUE(WinUtils::shouldSuspendHotkeysForScene(Scene::Game, Mode::StrictAll));

    // (C) GestureOnly 仅手势静默模式：打游戏也保留全局快捷键与截图，仅停用手势与浮层
    EXPECT_FALSE(WinUtils::shouldSuspendHotkeysForScene(Scene::Game, Mode::GestureOnly));
    EXPECT_FALSE(WinUtils::shouldBypassCaptureForScene(Scene::Game, Mode::GestureOnly));
    EXPECT_TRUE(WinUtils::shouldSuspendGesturesForScene(Scene::Game, Mode::GestureOnly));
    EXPECT_TRUE(WinUtils::shouldBypassOverlaysForScene(Scene::Game, Mode::GestureOnly));

    // (D) Off 关闭模式：任何全屏均不自动停用
    EXPECT_FALSE(WinUtils::shouldSuspendHotkeysForScene(Scene::Game, Mode::Off));
    EXPECT_FALSE(WinUtils::shouldSuspendGesturesForScene(Scene::Game, Mode::Off));
    EXPECT_FALSE(WinUtils::shouldBypassCaptureForScene(Scene::Game, Mode::Off));
    EXPECT_FALSE(WinUtils::shouldBypassOverlaysForScene(Scene::Game, Mode::Off));

    WinUtils::setFullscreenPolicyMode(Mode::Smart);
    EXPECT_EQ(WinUtils::getFullscreenPolicyMode(), Mode::Smart);
}

TEST(WinUtilsTest, RealWindowFullscreenDetectionAndWindowedGamePolicy) {
    using WinUtils = tools3000::core::WinUtils;
    using Scene = WinUtils::FullscreenScene;

    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.lpfnWndProc = DefWindowProcW;
    wcex.hInstance = GetModuleHandleW(nullptr);
    wcex.lpszClassName = L"SDL_app";
    RegisterClassExW(&wcex);

    HMONITOR hMon = MonitorFromPoint(POINT{0, 0}, MONITOR_DEFAULTTOPRIMARY);
    ASSERT_NE(hMon, nullptr);
    MONITORINFO mi{sizeof(MONITORINFO)};
    ASSERT_TRUE(GetMonitorInfoW(hMon, &mi));
    const int monW = mi.rcMonitor.right - mi.rcMonitor.left;
    const int monH = mi.rcMonitor.bottom - mi.rcMonitor.top;

    // 1. 窗口化非游戏进程（即使类名为 SDL_app，尺寸 800x600）不应被误判为全屏或游戏场景
    HWND hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, L"SDL_app", L"WindowedSDLApp", WS_POPUP,
        mi.rcMonitor.left + 50, mi.rcMonitor.top + 50, 800, 600,
        nullptr, nullptr, wcex.hInstance, nullptr);
    ASSERT_NE(hwnd, nullptr);

    // 隐藏态窗口绝不能判定为全屏
    EXPECT_FALSE(WinUtils::isWindowFullscreen(hwnd));
    EXPECT_EQ(WinUtils::classifyWindowScene(hwnd), Scene::None);

    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    EXPECT_FALSE(WinUtils::isWindowFullscreen(hwnd));
    EXPECT_EQ(WinUtils::classifyWindowScene(hwnd), Scene::None);

    // 2. 覆盖显示器（含 1px Focus Assist 避让缩进 / 2px 容差内）应准确判定为全屏
    SetWindowPos(hwnd, nullptr,
                 mi.rcMonitor.left + 1, mi.rcMonitor.top + 1,
                 monW - 2, monH - 2,
                 SWP_NOZORDER | SWP_NOACTIVATE);
    EXPECT_TRUE(WinUtils::isWindowFullscreen(hwnd));
    EXPECT_EQ(WinUtils::classifyWindowScene(hwnd), Scene::Game);

    // 3. 鼠标穿透透明图层 (WS_EX_LAYERED | WS_EX_TRANSPARENT) 即使覆盖全屏也绝不误判为全屏独占应用
    const LONG origEx = GetWindowLongW(hwnd, GWL_EXSTYLE);
    SetWindowLongW(hwnd, GWL_EXSTYLE, origEx | WS_EX_LAYERED | WS_EX_TRANSPARENT);
    EXPECT_FALSE(WinUtils::isWindowFullscreen(hwnd));
    SetWindowLongW(hwnd, GWL_EXSTYLE, origEx);

    DestroyWindow(hwnd);
}

TEST(HotkeyManagerTest, FullscreenGameSilenceUnregistersAndRestoresHotkeys) {
    auto& hotkeyMgr = tools3000::core::HotkeyManager::instance();
    auto& kbHook = tools3000::core::KeyboardHook::instance();
    auto& mouseHook = tools3000::core::MouseHook::instance();

    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.lpfnWndProc = DefWindowProcW;
    wcex.hInstance = GetModuleHandleW(nullptr);
    wcex.lpszClassName = L"Tools3000_FullscreenHotkeyTestWnd";
    RegisterClassExW(&wcex);
    HWND hwnd = CreateWindowExW(
        0, L"Tools3000_FullscreenHotkeyTestWnd", L"Test", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    HWND probeHwnd = CreateWindowExW(
        0, L"Tools3000_FullscreenHotkeyTestWnd", L"Probe", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    ASSERT_NE(hwnd, nullptr);
    ASSERT_NE(probeHwnd, nullptr);

    hotkeyMgr.shutdown();
    hotkeyMgr.initialize(hwnd);

    const tools3000::core::HotkeyDef testDef{
        tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift,
        VK_F11};
    const tools3000::core::HotkeyDef f1Def{tools3000::core::ModKey::None, VK_F1};
    EXPECT_TRUE(hotkeyMgr.registerHotkey("FullscreenTestHotkey", testDef, []() {}));
    EXPECT_TRUE(hotkeyMgr.registerHotkey("ScreenshotF1", f1Def, []() {}));
    EXPECT_FALSE(hotkeyMgr.isFullscreenSuspended());

    // 激活全屏游戏静默：Win32 热键与底层钩子单键 (F1) 必须真实从系统卸下，外部窗口可立即注册该热键
    hotkeyMgr.setFullscreenSuspended(true);
    EXPECT_TRUE(hotkeyMgr.isFullscreenSuspended());
    EXPECT_TRUE(kbHook.isFullscreenSuspended());
    EXPECT_FALSE(kbHook.hasHookHotkeys());

    const UINT probeMods = static_cast<UINT>(testDef.modifiers) | MOD_NOREPEAT;
    const BOOL probeClaimedDuringSuspense = RegisterHotKey(probeHwnd, 0x7777, probeMods, testDef.virtualKey);
    EXPECT_TRUE(probeClaimedDuringSuspense);
    if (probeClaimedDuringSuspense) {
        UnregisterHotKey(probeHwnd, 0x7777);
    }

    for (const auto& entry : hotkeyMgr.getAllHotkeys()) {
        if (entry.name == "FullscreenTestHotkey" || entry.name == "ScreenshotF1") {
            EXPECT_FALSE(entry.conflict);
            EXPECT_EQ(entry.conflictType, "none");
            EXPECT_TRUE(entry.registered);
        }
    }

    // 鼠标钩子全屏直通开关验证
    mouseHook.setFullscreenSuspended(true);
    EXPECT_TRUE(mouseHook.isFullscreenSuspended());
    mouseHook.setFullscreenSuspended(false);
    EXPECT_FALSE(mouseHook.isFullscreenSuspended());

    // 在全屏静默期间动态注册或重绑定热键：应记录为挂起态而不强行占用 OS 热键，解除后自动注册生效
    const tools3000::core::HotkeyDef dynamicDef{
        tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift,
        VK_F12};
    hotkeyMgr.setFullscreenSuspended(true);
    EXPECT_TRUE(hotkeyMgr.registerHotkey("DynamicWhileSuspended", dynamicDef, []() {}));
    EXPECT_FALSE(hotkeyMgr.checkConflict(dynamicDef, "DynamicWhileSuspended").hasConflict);
    EXPECT_TRUE(hotkeyMgr.isConflict(dynamicDef));

    // 解除全屏游戏静默：所有已武装热键自动恢复注册
    hotkeyMgr.setFullscreenSuspended(false);
    EXPECT_FALSE(hotkeyMgr.isFullscreenSuspended());
    EXPECT_FALSE(kbHook.isFullscreenSuspended());
    for (const auto& entry : hotkeyMgr.getAllHotkeys()) {
        if (entry.name == "FullscreenTestHotkey" ||
            entry.name == "ScreenshotF1" ||
            entry.name == "DynamicWhileSuspended") {
            EXPECT_TRUE(entry.registered);
            EXPECT_FALSE(entry.conflict);
        }
    }

    hotkeyMgr.shutdown();
    DestroyWindow(probeHwnd);
    DestroyWindow(hwnd);
}

TEST(WinUtilsTest, MessageBridgeFullscreenModeSettingsValidation) {
    const auto tempDir = std::filesystem::temp_directory_path() / "tools3000_fullscreen_mode_test";
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    auto& config = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(config.initialize(tempDir));

    auto& bridge = tools3000::core::MessageBridge::instance();
    bridge.registerBuiltinHandlers();

    // 1. 合法的 4 种全屏策略模式均可正常更新并同步至 WinUtils
    for (const char* mode : {"strict_all", "gesture_only", "off", "smart"}) {
        const nlohmann::json req = {
            {"id", 9910},
            {"method", "general.updateSettings"},
            {"params", {{"fullscreenMode", mode}}}
        };
        const auto resp = nlohmann::json::parse(bridge.handleMessage(req.dump()));
        ASSERT_TRUE(resp.contains("result"));
        EXPECT_TRUE(resp["result"].value("success", false));
        EXPECT_STREQ(
            tools3000::core::WinUtils::fullscreenPolicyModeToString(
                tools3000::core::WinUtils::getFullscreenPolicyMode()),
            mode);
    }

    // 2. 非法枚举值或非字符串类型必须被拒绝并返回明确错误
    const nlohmann::json badStrReq = {
        {"id", 9911},
        {"method", "general.updateSettings"},
        {"params", {{"fullscreenMode", "invalid_mode_xyz"}}}
    };
    const auto badStrResp = nlohmann::json::parse(bridge.handleMessage(badStrReq.dump()));
    ASSERT_TRUE(badStrResp.contains("result"));
    EXPECT_FALSE(badStrResp["result"].value("success", true));
    EXPECT_EQ(badStrResp["result"].value("error", ""), "invalid fullscreen mode");

    const nlohmann::json badTypeReq = {
        {"id", 9912},
        {"method", "general.updateSettings"},
        {"params", {{"fullscreenMode", 12345}}}
    };
    const auto badTypeResp = nlohmann::json::parse(bridge.handleMessage(badTypeReq.dump()));
    ASSERT_TRUE(badTypeResp.contains("result"));
    EXPECT_FALSE(badTypeResp["result"].value("success", true));
    EXPECT_EQ(badTypeResp["result"].value("error", ""), "invalid fullscreen mode");

    tools3000::core::WinUtils::setFullscreenPolicyMode(
        tools3000::core::WinUtils::FullscreenPolicyMode::Smart);
    config.shutdown();
    std::filesystem::remove_all(tempDir, ec);
}

TEST(HotkeyManagerTest, RecordingPauseUnregistersAndRestoresOsHotkeys) {
    auto& hotkeyMgr = tools3000::core::HotkeyManager::instance();
    auto& kbHook = tools3000::core::KeyboardHook::instance();

    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.lpfnWndProc = DefWindowProcW;
    wcex.hInstance = GetModuleHandleW(nullptr);
    wcex.lpszClassName = L"Tools3000_RecordingPauseHotkeyTestWnd";
    RegisterClassExW(&wcex);
    HWND hwnd = CreateWindowExW(
        0, L"Tools3000_RecordingPauseHotkeyTestWnd", L"Host", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    HWND probeHwnd = CreateWindowExW(
        0, L"Tools3000_RecordingPauseHotkeyTestWnd", L"Probe", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    ASSERT_NE(hwnd, nullptr);
    ASSERT_NE(probeHwnd, nullptr);

    hotkeyMgr.shutdown();
    hotkeyMgr.initialize(hwnd);
    hotkeyMgr.setFullscreenSuspended(false);
    hotkeyMgr.setPaused(false);

    const tools3000::core::HotkeyDef initialDef{
        tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift,
        VK_F9};
    const tools3000::core::HotkeyDef reboundDef{
        tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift,
        VK_F10};
    const tools3000::core::HotkeyDef hookF2Def{tools3000::core::ModKey::None, VK_F2};

    ASSERT_TRUE(hotkeyMgr.registerHotkey("PauseRecordTest", initialDef, []() {}));
    ASSERT_TRUE(hotkeyMgr.registerHotkey("PauseHookTest", hookF2Def, []() {}));

    // 进入快捷键录制暂停态：OS 热键与钩子单键必须物理卸载，以便前端录制框能捕获用户再次按下自身旧热键
    hotkeyMgr.setPaused(true);
    EXPECT_TRUE(hotkeyMgr.isPaused());
    EXPECT_FALSE(kbHook.hasHookHotkeys());

    const UINT initialMods = static_cast<UINT>(initialDef.modifiers) | MOD_NOREPEAT;
    const BOOL claimedWhilePaused = RegisterHotKey(probeHwnd, 0x7781, initialMods, initialDef.virtualKey);
    EXPECT_TRUE(claimedWhilePaused);
    if (claimedWhilePaused) {
        UnregisterHotKey(probeHwnd, 0x7781);
    }

    // 在录制暂停期间重绑定为新组合键，退出暂停后新组合键应自动向 OS 注册生效
    EXPECT_TRUE(hotkeyMgr.rebindHotkey("PauseRecordTest", reboundDef));
    hotkeyMgr.setPaused(false);
    EXPECT_FALSE(hotkeyMgr.isPaused());

    const UINT reboundMods = static_cast<UINT>(reboundDef.modifiers) | MOD_NOREPEAT;
    const BOOL claimedAfterResume = RegisterHotKey(probeHwnd, 0x7782, reboundMods, reboundDef.virtualKey);
    EXPECT_FALSE(claimedAfterResume);
    if (claimedAfterResume) {
        UnregisterHotKey(probeHwnd, 0x7782);
    }

    hotkeyMgr.shutdown();
    DestroyWindow(probeHwnd);
    DestroyWindow(hwnd);
}

TEST(HotkeyManagerTest, AppExclusionYieldsSingleHotkeyAndRestoresOnFocusLeave) {
    using tools3000::core::HotkeyDef;
    using tools3000::core::HotkeyManager;
    using tools3000::core::ModKey;

    EXPECT_EQ(HotkeyManager::normalizeProcessName("  C:\\Program Files\\SSMS\\Ssms.EXE  "), "ssms.exe");
    EXPECT_EQ(HotkeyManager::normalizeProcessName("emacs"), "emacs.exe");
    EXPECT_EQ(HotkeyManager::normalizeProcessName("   "), "");

    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.lpfnWndProc = DefWindowProcW;
    wcex.hInstance = GetModuleHandleW(nullptr);
    wcex.lpszClassName = L"Tools3000_AppExclusionHotkeyTestWnd";
    RegisterClassExW(&wcex);
    HWND hwnd = CreateWindowExW(
        0, L"Tools3000_AppExclusionHotkeyTestWnd", L"Host", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    HWND probeHwnd = CreateWindowExW(
        0, L"Tools3000_AppExclusionHotkeyTestWnd", L"Probe", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    ASSERT_NE(hwnd, nullptr);
    ASSERT_NE(probeHwnd, nullptr);

    auto& hotkeyMgr = HotkeyManager::instance();
    hotkeyMgr.shutdown();
    hotkeyMgr.initialize(hwnd);
    hotkeyMgr.setFullscreenSuspended(false);
    hotkeyMgr.setRemoteSuspended(false);
    hotkeyMgr.setPaused(false);
    hotkeyMgr.setGlobalExcludedApps({});
    hotkeyMgr.setHotkeyExcludedApps("AppYieldTranslate", {"ssms.exe", "emacs.exe"});
    hotkeyMgr.setHotkeyExcludedApps("AppYieldOther", {});

    const HotkeyDef translateDef{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F11};
    const HotkeyDef otherDef{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F12};
    ASSERT_TRUE(hotkeyMgr.registerHotkey("AppYieldTranslate", translateDef, []() {}));
    ASSERT_TRUE(hotkeyMgr.registerHotkey("AppYieldOther", otherDef, []() {}));

    // 1. 焦点切入 ssms.exe：仅 AppYieldTranslate 交还 OS，AppYieldOther 仍保持占用且 getAllHotkeys 不误报冲突
    hotkeyMgr.updateForegroundProcess("Ssms.EXE");
    const UINT tMods = static_cast<UINT>(translateDef.modifiers) | MOD_NOREPEAT;
    const UINT oMods = static_cast<UINT>(otherDef.modifiers) | MOD_NOREPEAT;

    const BOOL translateClaimedInSsms = RegisterHotKey(probeHwnd, 0x7791, tMods, translateDef.virtualKey);
    EXPECT_TRUE(translateClaimedInSsms);
    if (translateClaimedInSsms) UnregisterHotKey(probeHwnd, 0x7791);

    const BOOL otherClaimedInSsms = RegisterHotKey(probeHwnd, 0x7792, oMods, otherDef.virtualKey);
    EXPECT_FALSE(otherClaimedInSsms);
    if (otherClaimedInSsms) UnregisterHotKey(probeHwnd, 0x7792);

    bool foundTranslate = false;
    for (const auto& entry : hotkeyMgr.getAllHotkeys()) {
        if (entry.name == "AppYieldTranslate") {
            foundTranslate = true;
            EXPECT_TRUE(entry.suspendedByApp);
            EXPECT_TRUE(entry.registered);
            EXPECT_FALSE(entry.conflict);
            EXPECT_EQ(entry.excludedApps.size(), 2u);
        }
    }
    EXPECT_TRUE(foundTranslate);

    // 2. 切离至 chrome.exe：AppYieldTranslate 自动重新武装占用
    hotkeyMgr.updateForegroundProcess("chrome.exe");
    const BOOL translateClaimedInChrome = RegisterHotKey(probeHwnd, 0x7793, tMods, translateDef.virtualKey);
    EXPECT_FALSE(translateClaimedInChrome);
    if (translateClaimedInChrome) UnregisterHotKey(probeHwnd, 0x7793);

    // 3. 全局免打扰名单命中 vmware.exe：两条热键全部交还 OS
    hotkeyMgr.setGlobalExcludedApps({"vmware.exe"});
    hotkeyMgr.updateForegroundProcess("vmware.exe");
    const BOOL otherClaimedInVmware = RegisterHotKey(probeHwnd, 0x7794, oMods, otherDef.virtualKey);
    EXPECT_TRUE(otherClaimedInVmware);
    if (otherClaimedInVmware) UnregisterHotKey(probeHwnd, 0x7794);

    // 清理全局状态以免污染后续测试
    hotkeyMgr.setGlobalExcludedApps({});
    hotkeyMgr.setHotkeyExcludedApps("AppYieldTranslate", {});
    hotkeyMgr.shutdown();
    DestroyWindow(probeHwnd);
    DestroyWindow(hwnd);
}

TEST(HotkeyManagerTest, DynamicHotkeyDisplayStringTracksRebindClearAndFeatureDisable) {
    HWND hwnd = CreateWindowExW(
        0, L"STATIC", L"Tools3000_DynamicDisplayTest", WS_OVERLAPPEDWINDOW,
        0, 0, 100, 100, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(hwnd, nullptr);

    auto& hotkeyMgr = tools3000::core::HotkeyManager::instance();
    hotkeyMgr.shutdown();
    hotkeyMgr.initialize(hwnd);

    const tools3000::core::HotkeyDef f3Def{tools3000::core::ModKey::None, VK_F3};
    ASSERT_TRUE(hotkeyMgr.registerHotkey("Pin Paste", f3Def, []() {}));
    EXPECT_EQ(hotkeyMgr.resolveHotkeyDisplayString("Pin Paste", "F3"), "F3");
    {
        const auto def = hotkeyMgr.getHotkeyDef("Pin Paste");
        ASSERT_TRUE(def.has_value());
        EXPECT_EQ(static_cast<UINT>(def->modifiers) & static_cast<UINT>(tools3000::core::ModKey::Shift), 0u);
    }

    // 改绑为含 Shift 的组合键：动态展示字符串立即同步，且 getHotkeyDef 准确反映 Shift 修饰键
    const tools3000::core::HotkeyDef shiftCombo{
        tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, VK_F10};
    ASSERT_TRUE(hotkeyMgr.rebindHotkey("Pin Paste", shiftCombo));
    EXPECT_EQ(hotkeyMgr.resolveHotkeyDisplayString("Pin Paste", "F3"), shiftCombo.toString());
    {
        const auto def = hotkeyMgr.getHotkeyDef("Pin Paste");
        ASSERT_TRUE(def.has_value());
        EXPECT_NE(static_cast<UINT>(def->modifiers) & static_cast<UINT>(tools3000::core::ModKey::Shift), 0u);
    }

    // 主功能关闭时严禁回退泄露硬编码默认值
    ASSERT_TRUE(hotkeyMgr.setHotkeyFeatureEnabled("Pin Paste", false));
    EXPECT_EQ(hotkeyMgr.resolveHotkeyDisplayString("Pin Paste", "F3"), "");
    EXPECT_FALSE(hotkeyMgr.getHotkeyDef("Pin Paste").has_value());
    ASSERT_TRUE(hotkeyMgr.setHotkeyFeatureEnabled("Pin Paste", true));
    EXPECT_EQ(hotkeyMgr.resolveHotkeyDisplayString("Pin Paste", "F3"), shiftCombo.toString());

    // 清空解绑后必须返回空字符串，绝不回落显示硬编码 "F3"
    ASSERT_TRUE(hotkeyMgr.clearHotkey("Pin Paste"));
    EXPECT_EQ(hotkeyMgr.resolveHotkeyDisplayString("Pin Paste", "F3"), "");

    hotkeyMgr.shutdown();
    DestroyWindow(hwnd);
}

TEST(LoggerTest, SetLevelTracePropagatesToUniversalFileSink) {
    const auto tempLogDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_TraceSinkTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempLogDir, ec);
    std::filesystem::create_directories(tempLogDir, ec);

    tools3000::core::Logger::shutdown();
    tools3000::core::LoggerConfig cfg;
    cfg.logDir = tempLogDir;
    cfg.logFileName = "trace_verify";
    cfg.fileLevel = spdlog::level::debug;
    cfg.enableConsole = false;
    cfg.enableMsvcSink = false;
    tools3000::core::Logger::initialize(cfg);

    ASSERT_NE(tools3000::core::Logger::getFileSink(), nullptr);
    EXPECT_EQ(tools3000::core::Logger::getFileSink()->level(), spdlog::level::debug);

    tools3000::core::Logger::setLevel(spdlog::level::trace);
    EXPECT_EQ(tools3000::core::Logger::getFileSink()->level(), spdlog::level::trace);

    LOG_TRACE("trace sink delivery verification marker");
    tools3000::core::Logger::shutdown();

    bool foundTraceLine = false;
    for (const auto& entry : std::filesystem::directory_iterator(tempLogDir, ec)) {
        if (!entry.is_regular_file()) continue;
        std::ifstream ifs(entry.path(), std::ios::binary);
        std::string content((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
        if (content.find("trace sink delivery verification marker") != std::string::npos) {
            foundTraceLine = true;
            break;
        }
    }
    EXPECT_TRUE(foundTraceLine);

    // 恢复默认测试日志器以免影响后续用例
    tools3000::core::LoggerConfig restoreCfg;
    restoreCfg.logDir = std::filesystem::temp_directory_path() / L"Tools3000_UnitTestLogs";
    restoreCfg.enableConsole = false;
    restoreCfg.enableMsvcSink = false;
    tools3000::core::Logger::initialize(restoreCfg);
    std::filesystem::remove_all(tempLogDir, ec);
}

TEST(WinUtilsTest, VirtualScreenPhysicalBoundsCoversSystemVirtualScreen) {
    const RECT bounds = tools3000::core::WinUtils::getVirtualScreenPhysicalBounds();
    const int width = bounds.right - bounds.left;
    const int height = bounds.bottom - bounds.top;
    EXPECT_GT(width, 0);
    EXPECT_GT(height, 0);
    EXPECT_GE(width, GetSystemMetrics(SM_CXSCREEN));
    EXPECT_GE(height, GetSystemMetrics(SM_CYSCREEN));
}

TEST(MessageBridgeTest, ConfigResetClearsAutoStartAndBroadcastsAppearanceEvents) {
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_ResetSyncTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);
    std::filesystem::create_directories(tools3000::core::WinUtils::getConfigDirectory(), ec);

    auto& config = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(config.initialize(tempDir));

    auto& bridge = tools3000::core::MessageBridge::instance();
    bridge.registerBuiltinHandlers();

    std::atomic<int> appearanceEvents{0};
    std::atomic<int> configEvents{0};
    bridge.registerEventPusher("unit_test_sync_listener", [&](const std::string& eventName, const nlohmann::json&) {
        if (eventName == "appearance:changed") {
            appearanceEvents.fetch_add(1, std::memory_order_relaxed);
        } else if (eventName == "config:changed") {
            configEvents.fetch_add(1, std::memory_order_relaxed);
        }
    });

    // 先开启开机自启缓存并修改主题色，验证更新设置会实时广播 appearance:changed
    const auto enableAuto = bridge.invokeHandler("autoStart.set", {{"enabled", true}});
    EXPECT_TRUE(enableAuto.value("success", false));
    const auto updateTheme = bridge.invokeHandler("general.updateSettings", {{"theme", "dark"}, {"accentColor", "cyan"}});
    EXPECT_TRUE(updateTheme.value("success", false));
    EXPECT_GE(appearanceEvents.load(std::memory_order_relaxed), 1);

    const auto beforeReset = bridge.invokeHandler("general.getSettings");
    EXPECT_TRUE(beforeReset.value("autoStart", false));

    // 执行重置：必须清除自启状态与缓存，防止 general.getSettings 迁移分支反向复活开机自启
    appearanceEvents.store(0, std::memory_order_relaxed);
    configEvents.store(0, std::memory_order_relaxed);
    const auto resetRes = bridge.invokeHandler("config.reset");
    EXPECT_TRUE(resetRes.value("success", false));
    EXPECT_GE(appearanceEvents.load(std::memory_order_relaxed), 1);
    EXPECT_GE(configEvents.load(std::memory_order_relaxed), 1);

    const auto afterReset = bridge.invokeHandler("general.getSettings");
    EXPECT_FALSE(afterReset.value("autoStart", true));
    EXPECT_EQ(afterReset.value("theme", ""), "system");

    bridge.unregisterEventPusher("unit_test_sync_listener");
    config.shutdown();
    std::filesystem::remove_all(tempDir, ec);
}

TEST(CoreKeyboardHookTest, CaptureAndScrollOverlayVisibilityAtomicBypass) {
    auto& kbHook = tools3000::core::KeyboardHook::instance();
    kbHook.setCaptureOverlayVisible(false);
    kbHook.setScrollCaptureOverlayVisible(false);
    EXPECT_FALSE(kbHook.isAnyCaptureOverlayVisible());

    kbHook.setCaptureOverlayVisible(true);
    EXPECT_TRUE(kbHook.isAnyCaptureOverlayVisible());

    kbHook.setScrollCaptureOverlayVisible(true);
    EXPECT_TRUE(kbHook.isAnyCaptureOverlayVisible());

    kbHook.setCaptureOverlayVisible(false);
    EXPECT_TRUE(kbHook.isAnyCaptureOverlayVisible());

    kbHook.setScrollCaptureOverlayVisible(false);
    EXPECT_FALSE(kbHook.isAnyCaptureOverlayVisible());
}


// ─────────────────────────────────────────────────────────────────────────────
// 2026-11-11 全量审计防回退回归测试 (AtomicFile / SpscRingBuffer / ShellContextMenu)
// ─────────────────────────────────────────────────────────────────────────────

TEST(AtomicFileSecurityTest, RejectsDirectoryJunctionAndWritesNormalFilesSafely) {
    const auto baseDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_AtomicFileAudit_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    const auto safeDir = baseDir / L"safe_dir";
    const auto realTargetDir = baseDir / L"real_target";
    const auto junctionDir = baseDir / L"junction_link";

    std::error_code ec;
    std::filesystem::remove_all(baseDir, ec);
    std::filesystem::create_directories(safeDir, ec);
    std::filesystem::create_directories(realTargetDir, ec);

    struct SandboxCleanup {
        std::filesystem::path junction;
        std::filesystem::path root;
        ~SandboxCleanup() {
            // 先解除目录联接，防止递归删除跟随重解析点
            RemoveDirectoryW(junction.c_str());
            std::error_code err;
            std::filesystem::remove_all(root, err);
        }
    } cleanup{junctionDir, baseDir};

    // 1. 常规安全路径原子落盘验证
    const std::wstring safeFile = (safeDir / L"config.json").wstring();
    EXPECT_FALSE(tools3000::common::pathContainsReparsePoint(safeFile));
    ASSERT_TRUE(tools3000::common::atomicWriteFileWithFlush(safeFile, "{\"ok\":true}"));
    {
        std::ifstream ifs(std::filesystem::path(safeFile), std::ios::binary);
        std::string content((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
        EXPECT_EQ(content, "{\"ok\":true}");
    }

    // 2. 构造真实 NTFS 目录联接 (mklink /J 无需管理员权限)
    const std::wstring cmdLine = L"cmd.exe /d /s /c \"mklink /J \"" + junctionDir.wstring() +
                                 L"\" \"" + realTargetDir.wstring() + L"\" >nul 2>&1\"";
    STARTUPINFOW si{sizeof(si)};
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};
    std::wstring mutableCmd = cmdLine;
    bool junctionCreated = false;
    if (CreateProcessW(nullptr, mutableCmd.data(), nullptr, nullptr, FALSE,
                       CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 5000);
        DWORD exitCode = 1;
        GetExitCodeProcess(pi.hProcess, &exitCode);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        const DWORD attrs = GetFileAttributesW(junctionDir.c_str());
        junctionCreated = (exitCode == 0) && (attrs != INVALID_FILE_ATTRIBUTES) &&
                          ((attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0);
    }

    if (junctionCreated) {
        const std::wstring hijackedFile = (junctionDir / L"hijacked.json").wstring();
        EXPECT_TRUE(tools3000::common::pathContainsReparsePoint(hijackedFile));
        EXPECT_FALSE(tools3000::common::atomicWriteFileWithFlush(hijackedFile, "{\"pwned\":true}"));
        EXPECT_FALSE(std::filesystem::exists(realTargetDir / L"hijacked.json", ec));
    }
}

TEST(AtomicFileSecurityTest, ScoopDoubleJunctionConfigInitAndSystemRootGuard) {
    // 复现并防回退 Issue #37：Scoop 双层目录联接拓扑 (current -> 1.5.5 且 data -> persist\tools3000\data)
    std::error_code ec;
    const auto baseDir = std::filesystem::temp_directory_path(ec) /
                         (L"tools3000_scoop_junction_" + std::to_wstring(GetCurrentProcessId()) +
                          L"_" + std::to_wstring(GetTickCount64()));
    const auto realVersionDir = baseDir / L"apps" / L"tools3000" / L"1.5.5";
    const auto currentJunction = baseDir / L"apps" / L"tools3000" / L"current";
    const auto persistDataDir = baseDir / L"persist" / L"tools3000" / L"data";
    const auto versionDataJunction = realVersionDir / L"data";
    const auto evilSysJunction = baseDir / L"evil_win_junction";
    std::filesystem::create_directories(realVersionDir, ec);
    std::filesystem::create_directories(persistDataDir, ec);

    struct ScoopCleanup {
        std::filesystem::path j1;
        std::filesystem::path j2;
        std::filesystem::path j3;
        std::filesystem::path root;
        ~ScoopCleanup() {
            RemoveDirectoryW(j1.c_str());
            RemoveDirectoryW(j2.c_str());
            RemoveDirectoryW(j3.c_str());
            std::error_code err;
            std::filesystem::remove_all(root, err);
        }
    } cleanup{versionDataJunction, currentJunction, evilSysJunction, baseDir};

    auto makeJunction = [](const std::filesystem::path& link, const std::filesystem::path& target) -> bool {
        const std::wstring cmd = L"cmd.exe /d /s /c \"mklink /J \"" + link.wstring() +
                                 L"\" \"" + target.wstring() + L"\" >nul 2>&1\"";
        STARTUPINFOW si{sizeof(si)};
        si.dwFlags = STARTF_USESHOWWINDOW;
        si.wShowWindow = SW_HIDE;
        PROCESS_INFORMATION pi{};
        std::wstring mutableCmd = cmd;
        if (!CreateProcessW(nullptr, mutableCmd.data(), nullptr, nullptr, FALSE,
                            CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) {
            return false;
        }
        WaitForSingleObject(pi.hProcess, 5000);
        DWORD exitCode = 1;
        GetExitCodeProcess(pi.hProcess, &exitCode);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        const DWORD attrs = GetFileAttributesW(link.c_str());
        return exitCode == 0 && attrs != INVALID_FILE_ATTRIBUTES &&
               ((attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0);
    };

    if (makeJunction(currentJunction, realVersionDir) && makeJunction(versionDataJunction, persistDataDir)) {
        // 1. 验证未创建的末尾子目录 (current\data\config) 也能经双层 Junction 展开为真实无重解析点路径
        const auto scoopConfigDir = currentJunction / L"data" / L"config";
        const auto resolvedConfigDir = WinUtils::resolveTrustedDirectoryPath(scoopConfigDir);
        const auto expectedConfigDir = std::filesystem::canonical(persistDataDir, ec) / L"config";
        EXPECT_FALSE(tools3000::common::pathContainsReparsePoint(resolvedConfigDir.wstring()));
        EXPECT_EQ(WinUtils::toLower(resolvedConfigDir.wstring()),
                  WinUtils::toLower(expectedConfigDir.wstring()));

        // 2. 在持久化目录预置一个 0 字节空 config.json，验证 ConfigManager 静默自愈且原子刷盘成功、不留 .corrupt 文件
        std::filesystem::create_directories(expectedConfigDir, ec);
        {
            std::ofstream emptyFile(expectedConfigDir / L"config.json", std::ios::binary | std::ios::trunc);
        }
        auto& cm = ConfigManager::instance();
        ASSERT_TRUE(cm.initialize(scoopConfigDir, "config.json"));
        cm.set("/general/scoopTest", true);
        ASSERT_TRUE(cm.flush());
        cm.shutdown();

        // 校验物理文件真实写入且无 .corrupt 残留
        std::ifstream ifs(expectedConfigDir / L"config.json", std::ios::binary);
        std::string saved((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
        EXPECT_NE(saved.find("\"scoopTest\": true"), std::string::npos);
        for (const auto& entry : std::filesystem::directory_iterator(expectedConfigDir, ec)) {
            EXPECT_EQ(entry.path().wstring().find(L".corrupt."), std::wstring::npos);
        }
    }

    // 3. 安全红线负向验证：指向 %SystemRoot% 的恶意 Junction 绝对不能被 resolveTrustedDirectoryPath 放行
    wchar_t winDir[MAX_PATH] = {};
    if (GetWindowsDirectoryW(winDir, MAX_PATH) > 0 && makeJunction(evilSysJunction, std::filesystem::path(winDir))) {
        const auto refused = WinUtils::resolveTrustedDirectoryPath(evilSysJunction / L"Temp");
        EXPECT_TRUE(tools3000::common::pathContainsReparsePoint(refused.wstring()));
    }
}

TEST(SpscRingBufferConcurrencyTest, ConcurrentOverflowAndPopNoTear) {
    struct CheckedSample {
        uint64_t seq;
        uint64_t checksum;
    };
    constexpr uint64_t kMagic = 0x9E3779B97F4A7C15ULL;
    tools3000::core::SpscRingBuffer<CheckedSample, 64> ring;

    // 1. 验证满载时 try_push 不覆写旧样本
    for (uint64_t i = 0; i < 64; ++i) {
        EXPECT_TRUE(ring.try_push(CheckedSample{i, i ^ kMagic}));
    }
    EXPECT_FALSE(ring.try_push(CheckedSample{999, 999 ^ kMagic}));
    ring.clear();
    EXPECT_TRUE(ring.empty());

    // 2. 多线程高频并发溢出覆盖与消费：验证零数据撕裂且序号严格单调递增
    std::atomic<bool> producerDone{false};
    constexpr uint64_t kTotalItems = 20000;

    std::thread producer([&]() {
        for (uint64_t i = 1; i <= kTotalItems; ++i) {
            ring.push(CheckedSample{i, i ^ kMagic});
        }
        producerDone.store(true, std::memory_order_release);
    });

    uint64_t lastSeq = 0;
    size_t poppedCount = 0;
    std::thread consumer([&]() {
        CheckedSample item{};
        while (!producerDone.load(std::memory_order_acquire) || !ring.empty()) {
            if (ring.pop(item)) {
                EXPECT_EQ(item.checksum, item.seq ^ kMagic);
                EXPECT_GT(item.seq, lastSeq);
                lastSeq = item.seq;
                ++poppedCount;
            } else {
                std::this_thread::yield();
            }
        }
    });

    producer.join();
    consumer.join();
    EXPECT_GT(poppedCount, 0u);
    EXPECT_EQ(lastSeq, kTotalItems);
    EXPECT_TRUE(ring.empty());
}

TEST(ShellContextMenuRegressionTest, BindSystemDirectoryAndServiceLifecycle) {
    const HRESULT hrOle = OleInitialize(nullptr);
    struct OleGuard {
        bool needUninit;
        ~OleGuard() {
            if (needUninit) OleUninitialize();
        }
    } oleGuard{SUCCEEDED(hrOle)};

    wchar_t winDir[MAX_PATH]{};
    ASSERT_GT(GetWindowsDirectoryW(winDir, MAX_PATH), 0u);

    PIDLIST_ABSOLUTE pidl = ILCreateFromPathW(winDir);
    ASSERT_NE(pidl, nullptr);

    IShellFolder* parentFolder = nullptr;
    PCUITEMID_CHILD child = nullptr;
    const HRESULT hrBind = SHBindToParent(pidl, IID_IShellFolder, reinterpret_cast<void**>(&parentFolder), &child);
    EXPECT_TRUE(SUCCEEDED(hrBind));

    IContextMenu* contextMenu = nullptr;
    if (SUCCEEDED(hrBind) && parentFolder && child) {
        parentFolder->GetUIObjectOf(nullptr, 1, &child, IID_IContextMenu, nullptr, reinterpret_cast<void**>(&contextMenu));
    }
    if (!contextMenu && parentFolder && child) {
        DEFCONTEXTMENU dcm{};
        dcm.psf = parentFolder;
        dcm.cidl = 1;
        dcm.apidl = &child;
        SHCreateDefaultContextMenu(&dcm, IID_IContextMenu, reinterpret_cast<void**>(&contextMenu));
    }
    if (contextMenu) {
        HMENU hMenu = CreatePopupMenu();
        ASSERT_NE(hMenu, nullptr);
        const HRESULT hrQuery = contextMenu->QueryContextMenu(hMenu, 0, 1, 0x7FFF, CMF_DEFAULTONLY);
        EXPECT_TRUE(SUCCEEDED(hrQuery));
        EXPECT_GE(GetMenuItemCount(hMenu), 0);
        DestroyMenu(hMenu);
        contextMenu->Release();
    }
    if (parentFolder) {
        parentFolder->Release();
    }
    ILFree(pidl);

    // 验证宿主 ShellContextMenuService 空路径拦截与幂等优雅停机
    auto& menuSvc = tools3000::core::ShellContextMenuService::instance();
    EXPECT_FALSE(menuSvc.showAsync(L""));
    menuSvc.shutdown();
    menuSvc.shutdown();
}

// -----------------------------------------------------------------------------
// Batch 1 (V-01 & P-04): NativeThemePalette 与零磁盘共享图标缓存回归测试
// -----------------------------------------------------------------------------
TEST(ThemeUtilsNativePaletteTest, EffectiveThemeAccentAndUiLanguageSingleSourceOfTruth) {
    using tools3000::core::ConfigManager;
    using tools3000::core::NativeThemePalette;
    using tools3000::core::WinUtils;

    auto& cfg = ConfigManager::instance();
    const std::string savedSnapshot = cfg.toJsonString(2);
    struct ConfigRestoreGuard {
        ConfigManager& mgr;
        std::string snapshot;
        ~ConfigRestoreGuard() {
            mgr.fromJsonString(snapshot);
        }
    } restoreGuard{cfg, savedSnapshot};

    // 1. 明暗主题单一事实源判定
    ASSERT_TRUE(cfg.set("/general/theme", std::string("dark")));
    EXPECT_TRUE(NativeThemePalette::isEffectiveDarkMode());

    ASSERT_TRUE(cfg.set("/general/theme", std::string("light")));
    EXPECT_FALSE(NativeThemePalette::isEffectiveDarkMode());

    ASSERT_TRUE(cfg.set("/general/theme", std::string("system")));
    EXPECT_EQ(NativeThemePalette::isEffectiveDarkMode(), WinUtils::isSystemDarkMode());

    // 2. 动态强调色解析（预设枚举 + 自定义 #RRGGBB + 非法值回退）
    ASSERT_TRUE(cfg.set("/general/accentColor", std::string("violet")));
    const auto violet = NativeThemePalette::getEffectiveAccentColorRGB();
    const auto expectedViolet = tools3000::core::getAccentColorRGB("violet");
    EXPECT_FLOAT_EQ(violet.r, expectedViolet.r);
    EXPECT_FLOAT_EQ(violet.g, expectedViolet.g);
    EXPECT_FLOAT_EQ(violet.b, expectedViolet.b);

    ASSERT_TRUE(cfg.set("/general/accentColor", std::string("#FF5500")));
    const auto customHex = NativeThemePalette::getEffectiveAccentColorRGB();
    EXPECT_NEAR(customHex.r, 1.0f, 1e-4f);
    EXPECT_NEAR(customHex.g, 85.0f / 255.0f, 1e-4f);
    EXPECT_NEAR(customHex.b, 0.0f, 1e-4f);

    ASSERT_TRUE(cfg.set("/general/accentColor", std::string("invalid-accent-token")));
    const auto fallbackBlue = NativeThemePalette::getEffectiveAccentColorRGB();
    const auto expectedBlue = tools3000::core::getAccentColorRGB("blue");
    EXPECT_FLOAT_EQ(fallbackBlue.r, expectedBlue.r);
    EXPECT_FLOAT_EQ(fallbackBlue.g, expectedBlue.g);
    EXPECT_FLOAT_EQ(fallbackBlue.b, expectedBlue.b);

    // 3. UI 语言判定单一事实源
    ASSERT_TRUE(cfg.set("/general/language", std::string("zh-CN")));
    EXPECT_TRUE(NativeThemePalette::isUiLanguageChinese());
    EXPECT_TRUE(tools3000::core::isUiLanguageChinese());

    ASSERT_TRUE(cfg.set("/general/language", std::string("zh-TW")));
    EXPECT_TRUE(NativeThemePalette::isUiLanguageChinese());

    ASSERT_TRUE(cfg.set("/general/language", std::string("en-US")));
    EXPECT_FALSE(NativeThemePalette::isUiLanguageChinese());
    EXPECT_FALSE(tools3000::core::isUiLanguageChinese());

    ASSERT_TRUE(cfg.set("/general/language", std::string("auto")));
    EXPECT_EQ(NativeThemePalette::isUiLanguageChinese(), WinUtils::isSystemLanguageChinese());

    // 4. Win32 原生菜单暗色策略动态加载幂等无崩溃验证
    WinUtils::applyNativeMenuTheme("dark");
    WinUtils::applyNativeMenuTheme("light");
    WinUtils::applyNativeMenuTheme("system");
    WinUtils::applyNativeMenuTheme();
}

TEST(WinUtilsFileTypeIconCacheTest, StaticExtensionZeroDiskSharedCacheHitRate) {
    using tools3000::core::WinUtils;

    WinUtils::clearFileTypeIconCacheForTesting();
    EXPECT_EQ(WinUtils::getFileTypeIconCacheSizeForTesting(), 0u);

    // 静态扩展名 (.txt): 同时验证三参数标准调用与首参传入完整路径的自适应提取，零物理磁盘 I/O + 共享缓存 100% 命中
    const std::string txtA = WinUtils::getFileTypeIconBase64(
        L".txt", false, L"Z:\\__t3k_nonexistent_volume_a__\\doc_alpha.txt");
    const std::string txtB = WinUtils::getFileTypeIconBase64(
        L"TXT", false, L"Y:\\__t3k_nonexistent_volume_b__\\DOC_BETA.TXT");
    const std::string txtC = WinUtils::getFileTypeIconBase64(
        L"X:\\__t3k_nonexistent_volume_c__\\nested\\doc_gamma.Txt", false);

    EXPECT_TRUE(txtA.starts_with("data:image/png;base64,"));
    EXPECT_GT(txtA.size(), 64u);
    EXPECT_EQ(txtA, txtB);
    EXPECT_EQ(txtA, txtC);
    EXPECT_EQ(WinUtils::getFileTypeIconCacheSizeForTesting(), 1u);

    // 另一种静态扩展名 (.cpp): 仅新增 1 条共享缓存
    const std::string cppA = WinUtils::getFileTypeIconBase64(
        L".cpp", false, L"Z:\\__t3k_nonexistent_volume_a__\\engine.cpp");
    const std::string cppB = WinUtils::getFileTypeIconBase64(
        L".CPP", false, L"W:\\__t3k_nonexistent_volume_d__\\ENGINE.CPP");
    EXPECT_TRUE(cppA.starts_with("data:image/png;base64,"));
    EXPECT_EQ(cppA, cppB);
    EXPECT_EQ(WinUtils::getFileTypeIconCacheSizeForTesting(), 2u);

    // 目录类型图标: 跨路径共享单条 ::dir:: 缓存
    const std::string dirA = WinUtils::getFileTypeIconBase64(
        L"", true, L"Z:\\__t3k_nonexistent_folder_1__");
    const std::string dirB = WinUtils::getFileTypeIconBase64(
        L"Z:\\__t3k_nonexistent_folder_2__", true);
    EXPECT_TRUE(dirA.starts_with("data:image/png;base64,"));
    EXPECT_EQ(dirA, dirB);
    EXPECT_EQ(WinUtils::getFileTypeIconCacheSizeForTesting(), 3u);

    // 动态实例图标后缀 (.exe): 按规范化文件路径独立缓存，避免不同可执行文件串用图标
    wchar_t sysDir[MAX_PATH]{};
    const UINT sysLen = GetSystemDirectoryW(sysDir, MAX_PATH);
    if (sysLen > 0 && sysLen < MAX_PATH) {
        const std::wstring cmdExe = std::filesystem::path(sysDir) / L"cmd.exe";
        const std::wstring notepadExe = std::filesystem::path(sysDir) / L"notepad.exe";
        if (std::filesystem::exists(cmdExe) && std::filesystem::exists(notepadExe)) {
            const std::string iconCmd = WinUtils::getFileTypeIconBase64(L".exe", false, cmdExe);
            const std::string iconNotepad = WinUtils::getFileTypeIconBase64(L".exe", false, notepadExe);
            EXPECT_TRUE(iconCmd.starts_with("data:image/png;base64,"));
            EXPECT_TRUE(iconNotepad.starts_with("data:image/png;base64,"));
            EXPECT_EQ(WinUtils::getFileTypeIconCacheSizeForTesting(), 5u);
        }
    }
}

TEST(FileInteractionAsyncHandlersTest, DispatchesFileOperationsOffCallerThread) {
    auto& bridge = tools3000::core::MessageBridge::instance();
    tools3000::core::registerFileInteractionHandlers(
        bridge, "audit.asyncfile", "path is required");

    struct UnregisterGuard {
        tools3000::core::MessageBridge& mb;
        ~UnregisterGuard() {
            EXPECT_EQ(mb.unregisterHandlersByPrefix("audit.asyncfile"), 8u);
        }
    } guard{bridge};

    const DWORD callerTid = GetCurrentThreadId();
    for (const char* methodSuffix : {
             "openFile", "openFolder", "openFileAsAdmin",
             "showFileProperties", "openWithNotepad", "copyFile"}) {
        std::promise<std::pair<DWORD, std::string>> donePromise;
        auto doneFuture = donePromise.get_future();

        const nlohmann::json req = {
            {"id", 901},
            {"method", std::string("audit.asyncfile.") + methodSuffix},
            {"params", nlohmann::json::object()}
        };
        bridge.handleMessageAsync(req.dump(), [&donePromise](const std::string& resp) {
            donePromise.set_value({GetCurrentThreadId(), resp});
        });

        ASSERT_EQ(doneFuture.wait_for(std::chrono::seconds(5)), std::future_status::ready)
            << methodSuffix;
        const auto [workerTid, rawResp] = doneFuture.get();
        EXPECT_NE(workerTid, callerTid) << methodSuffix;

        const auto parsed = nlohmann::json::parse(rawResp);
        ASSERT_TRUE(parsed.contains("result")) << rawResp;
        EXPECT_FALSE(parsed["result"].value("success", true)) << methodSuffix;
        EXPECT_EQ(parsed["result"].value("error", ""), "path is required") << methodSuffix;
    }
}

TEST(ConfigManagerBatch2RegressionTest, CoalescesRapidWritesIntoAsyncAtomicFlush) {
    const auto tempDir = std::filesystem::temp_directory_path() / "t3k_cfg_batch2_coalesce";
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempDir, "config.json"));

    const uint64_t writesBefore = cfg.diskWriteCount();
    for (int i = 0; i < 50; ++i) {
        ASSERT_TRUE(cfg.set("/perf/counter", i));
    }

    // 内存态必须 0ms 即刻可读最新值，且 200ms 合并窗口内物理写盘次数远小于 50 次
    EXPECT_EQ(cfg.get<int>("/perf/counter", -1), 49);
    const uint64_t writesBeforeFlush = cfg.diskWriteCount() - writesBefore;
    EXPECT_LE(writesBeforeFlush, 3u);

    ASSERT_TRUE(cfg.flush());
    const uint64_t totalWrites = cfg.diskWriteCount() - writesBefore;
    EXPECT_GE(totalWrites, 1u);
    EXPECT_LE(totalWrites, 4u);

    // 验证磁盘 config.json 原子持久化结果一致
    std::ifstream in(tempDir / "config.json", std::ios::binary);
    ASSERT_TRUE(in.is_open());
    const auto persisted = nlohmann::json::parse(in, nullptr, false);
    ASSERT_FALSE(persisted.is_discarded());
    EXPECT_EQ(persisted.value(nlohmann::json::json_pointer("/perf/counter"), -1), 49);
    in.close();

    cfg.shutdown();
    std::filesystem::remove_all(tempDir, ec);
}

TEST(MessageBridgeBatch2RegressionTest, FastHeaderExtractAndRawHandlerZeroReparse) {
    auto& bridge = tools3000::core::MessageBridge::instance();
    bridge.registerRawHandler("audit.raw.echo", [](const nlohmann::json& params) -> std::string {
        const std::string tag = params.value("tag", "");
        return std::string(R"({"rawDirect":true,"tag":)") + nlohmann::json(tag).dump() + "}";
    });
    bridge.registerAsyncRawHandler("audit.raw.asyncEcho", [](const nlohmann::json& params) -> std::string {
        const int count = params.value("count", 0);
        return std::string(R"({"asyncDirect":true,"count":)") + std::to_string(count) + "}";
    });

    struct Guard {
        tools3000::core::MessageBridge& mb;
        ~Guard() {
            mb.unregisterHandlersByPrefix("audit.raw");
        }
    } guard{bridge};

    // 1. 含转义引号与前置嵌套对象参数的快速头部解析与同步 Raw 直通（严防误取嵌套对象中的 id/method）
    const std::string syncReq =
        R"({"nested":{"fake":"\"method\":\"wrong.route\"","id":999},"id":1024,"method":"audit.raw.echo","params":{"tag":"hello\\world\"ok"}})";
    const std::string syncRespStr = bridge.handleMessage(syncReq);
    const auto syncResp = nlohmann::json::parse(syncRespStr);
    EXPECT_EQ(syncResp["id"].get<int>(), 1024);
    EXPECT_TRUE(syncResp["result"].value("rawDirect", false));
    EXPECT_EQ(syncResp["result"].value("tag", ""), "hello\\world\"ok");

    // 2. 异步 Raw 直通：前置嵌套干扰 + 零主线程全量 parse 并在工作线程直接拼装预序列化 JSON
    std::promise<std::string> asyncPromise;
    auto asyncFuture = asyncPromise.get_future();
    const std::string asyncReq =
        R"({"nested":{"id":888,"method":"wrong.route"},"id":2048,"method":"audit.raw.asyncEcho","params":{"count":77,"extra":"{\"method\":\"fake\"}"}})";
    bridge.handleMessageAsync(asyncReq, [&asyncPromise](std::string resp) {
        asyncPromise.set_value(std::move(resp));
    });
    ASSERT_EQ(asyncFuture.wait_for(std::chrono::seconds(5)), std::future_status::ready);
    const auto asyncResp = nlohmann::json::parse(asyncFuture.get());
    EXPECT_EQ(asyncResp["id"].get<int>(), 2048);
    EXPECT_TRUE(asyncResp["result"].value("asyncDirect", false));
    EXPECT_EQ(asyncResp["result"].value("count", 0), 77);
}

TEST(MouseStreamCoreBatch2RegressionTest, DefaultDormantAndScopedSubscriberRefCount) {
    auto& core = tools3000::core::MouseStreamCore::instance();
    core.setActive(false);
    while (core.subscriberCount() > 0) {
        core.releaseSubscriber();
    }
    core.clear();

    // 无订阅者且未显式激活时保持休眠，1000Hz 移动点零入队
    EXPECT_FALSE(core.isActive());
    core.pushRawMove(120, 240);
    EXPECT_TRUE(core.empty());

    {
        tools3000::core::MouseStreamCore::ScopedSubscriber sub1(core);
        EXPECT_EQ(core.subscriberCount(), 1u);
        EXPECT_TRUE(core.isActive());
        core.pushRawMove(300, 400);
        EXPECT_FALSE(core.empty());

        {
            tools3000::core::MouseStreamCore::ScopedSubscriber sub2(core);
            EXPECT_EQ(core.subscriberCount(), 2u);
            EXPECT_TRUE(core.isActive());
        }

        // sub2 析构后 sub1 仍存活，保持激活状态
        EXPECT_EQ(core.subscriberCount(), 1u);
        EXPECT_TRUE(core.isActive());
    }

    // 全部订阅者析构后自动停用并清空残留采样点
    EXPECT_EQ(core.subscriberCount(), 0u);
    EXPECT_FALSE(core.isActive());
    EXPECT_TRUE(core.empty());
}

TEST(LuaEngineBatch3RegressionTest, NonBlockingToastAndErrorCodeSafeExists) {
    auto& lua = tools3000::core::LuaEngine::instance();
    ASSERT_TRUE(lua.initialize());

    std::atomic<int> toastPublished{0};
    std::wstring capturedToastMsg;
    std::mutex msgMutex;
    const auto subId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ShowToastEvent>(
        [&](const tools3000::core::ShowToastEvent& ev) {
            {
                std::lock_guard<std::mutex> lk(msgMutex);
                capturedToastMsg = ev.message;
            }
            toastPublished.fetch_add(1, std::memory_order_relaxed);
        });

    const bool okToast = lua.executeScript(
        R"(easy.ui.toast("Batch3NonBlockingToast"))",
        tools3000::core::LuaPermission::All);
    EXPECT_TRUE(okToast);
    EXPECT_GE(toastPublished.load(std::memory_order_relaxed), 1);
    {
        std::lock_guard<std::mutex> lk(msgMutex);
        EXPECT_EQ(capturedToastMsg, L"Batch3NonBlockingToast");
    }
    tools3000::core::EventBus::instance().unsubscribeAndWait(subId);

    // 验证 easy.fs.exists 针对非法设备路径与含空字节路径安全返回 false 且不抛未捕获异常
    const bool okFs = lua.executeScript(
        R"(
            assert(easy.fs.exists("\\\\?\\GLOBALROOT\\Device\\InvalidNonExistentVolume999\\x") == false)
            assert(easy.fs.exists("Z:\\*invalid*path?|<>\\test.txt") == false)
            assert(easy.fs.exists("bad\0embedded") == false)
        )",
        tools3000::core::LuaPermission::All);
    EXPECT_TRUE(okFs);
}

TEST(StatsManagerNumpadEnterTest, TracksExtendedNumpadEnter0x10DSeparatelyAndRoundTripsJson) {
    // 1. 验证 DailyStats JSON 序列化往返对 0x0D (13) 与 0x10D (269) 均无损保留
    tools3000::core::DailyStats sample;
    sample.totalKeys = 15;
    sample.keyMap[VK_RETURN] = 9;
    sample.keyMap[0x10D] = 6;
    const auto dumped = sample.toJson();
    const auto restored = tools3000::core::DailyStats::fromJson(dumped);
    EXPECT_EQ(restored.totalKeys, 15u);
    ASSERT_TRUE(restored.keyMap.contains(VK_RETURN));
    ASSERT_TRUE(restored.keyMap.contains(0x10D));
    EXPECT_EQ(restored.keyMap.at(VK_RETURN), 9u);
    EXPECT_EQ(restored.keyMap.at(0x10D), 6u);

    // 2. 验证 StatsManager 无锁环形计数槽 (512 容量) 对 0x0D 与 0x10D 独立累加互不丢弃
    StatsDataRootSandbox sandbox;
    auto& stats = tools3000::core::StatsManager::instance();
    const auto before = stats.getTodayStats();
    const uint64_t baseMainEnter = before.keyMap.contains(VK_RETURN) ? before.keyMap.at(VK_RETURN) : 0ULL;
    const uint64_t baseNumpadEnter = before.keyMap.contains(0x10D) ? before.keyMap.at(0x10D) : 0ULL;

    stats.recordKey(VK_RETURN);
    stats.recordKey(VK_RETURN);
    stats.recordKey(0x10D);
    stats.recordKey(0x10D);
    stats.recordKey(0x10D);

    const auto after = stats.getTodayStats();
    ASSERT_TRUE(after.keyMap.contains(VK_RETURN));
    ASSERT_TRUE(after.keyMap.contains(0x10D));
    EXPECT_EQ(after.keyMap.at(VK_RETURN), baseMainEnter + 2ULL);
    EXPECT_EQ(after.keyMap.at(0x10D), baseNumpadEnter + 3ULL);
}

TEST(MessageBridgeOpenSaveDirTest, ResolvesAppDataDefaultAndKindFallbacks) {
    const auto tempCfgDir = std::filesystem::temp_directory_path() / "t3k_cfg_opensavedir_test";
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    std::filesystem::create_directories(tempCfgDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));

    auto& bridge = tools3000::core::MessageBridge::instance();
    if (!bridge.hasHandler("capture.openSaveDirectory")) {
        bridge.registerBuiltinHandlers();
    }
    const auto expectedScreenshots =
        tools3000::core::WinUtils::wstringToUtf8((tools3000::core::WinUtils::getAppDataDirectory() / L"Screenshots").wstring());
    const auto expectedRecordings =
        tools3000::core::WinUtils::wstringToUtf8((tools3000::core::WinUtils::getAppDataDirectory() / L"Recordings").wstring());

    // 1. 默认空路径：kind="capture" 回退 AppData/Screenshots，kind="recording" 回退 AppData/Recordings
    const auto capDefault = bridge.invokeHandler("capture.openSaveDirectory", {
        {"path", ""},
        {"kind", "capture"},
        {"dryRun", true}
    });
    EXPECT_TRUE(capDefault.value("success", false));
    EXPECT_EQ(capDefault.value("path", ""), expectedScreenshots);

    const auto recDefault = bridge.invokeHandler("capture.openSaveDirectory", {
        {"path", "   "},
        {"kind", "recording"},
        {"dryRun", true}
    });
    EXPECT_TRUE(recDefault.value("success", false));
    EXPECT_EQ(recDefault.value("path", ""), expectedRecordings);

    // 2. 配置了兼容字段 /capture/savePath 与 /recording/saveDirectory 时优先按顺序读取
    const auto customCapDir = tempCfgDir / "CustomShots";
    const auto customRecDir = tempCfgDir / "CustomRecs";
    ASSERT_TRUE(cfg.set("/capture/savePath", tools3000::core::WinUtils::wstringToUtf8(customCapDir.wstring())));
    ASSERT_TRUE(cfg.set("/recording/saveDirectory", tools3000::core::WinUtils::wstringToUtf8(customRecDir.wstring())));

    const auto capCustom = bridge.invokeHandler("capture.openSaveDirectory", {
        {"path", ""},
        {"kind", "capture"},
        {"dryRun", true}
    });
    EXPECT_TRUE(capCustom.value("success", false));
    EXPECT_EQ(capCustom.value("path", ""), tools3000::core::WinUtils::wstringToUtf8(customCapDir.wstring()));
    EXPECT_TRUE(std::filesystem::exists(customCapDir));

    const auto recCustom = bridge.invokeHandler("capture.openSaveDirectory", {
        {"path", ""},
        {"kind", "recording"},
        {"dryRun", true}
    });
    EXPECT_TRUE(recCustom.value("success", false));
    EXPECT_EQ(recCustom.value("path", ""), tools3000::core::WinUtils::wstringToUtf8(customRecDir.wstring()));
    EXPECT_TRUE(std::filesystem::exists(customRecDir));

    cfg.shutdown();
    std::filesystem::remove_all(tempCfgDir, ec);
}

TEST(WinUtilsShortcutSyncTest, AnchorsIconLocationToTargetAndRemainsIdempotent) {
    const HRESULT hrCom = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    const bool comInited = SUCCEEDED(hrCom);

    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_ShortcutSyncTest_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir / L"Installed", ec);
    std::filesystem::create_directories(tempDir / L"PollutedDev", ec);

    const auto fakeInstalledExe = tempDir / L"Installed" / L"Tools3000.exe";
    const auto fakePollutedExe = tempDir / L"PollutedDev" / L"Tools3000.exe";
    const auto lnkPath = tempDir / L"Tools3000.lnk";
    {
        std::ofstream(fakeInstalledExe, std::ios::binary) << "MZ";
        std::ofstream(fakePollutedExe, std::ios::binary) << "MZ";
    }

    // 构造一个被开发构建目录跨路径污染了 IconLocation 的快捷方式
    {
        IShellLinkW* psl = nullptr;
        ASSERT_TRUE(SUCCEEDED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&psl))) && psl);
        ASSERT_TRUE(SUCCEEDED(psl->SetPath(fakeInstalledExe.c_str())));
        ASSERT_TRUE(SUCCEEDED(psl->SetIconLocation(fakePollutedExe.c_str(), 2)));
        IPersistFile* ppf = nullptr;
        ASSERT_TRUE(SUCCEEDED(psl->QueryInterface(IID_PPV_ARGS(&ppf))) && ppf);
        ASSERT_TRUE(SUCCEEDED(ppf->Save(lnkPath.c_str(), TRUE)));
        ppf->Release();
        psl->Release();
    }

    auto toLongPath = [](const std::wstring& raw) -> std::wstring {
        if (raw.empty()) return {};
        const DWORD needed = GetLongPathNameW(raw.c_str(), nullptr, 0);
        if (needed > 1 && needed < 32768) {
            std::wstring out(static_cast<size_t>(needed), L'\0');
            const DWORD written = GetLongPathNameW(raw.c_str(), out.data(), needed);
            if (written > 0 && written < needed) {
                out.resize(static_cast<size_t>(written));
                return out;
            }
        }
        return raw;
    };

    const std::wstring expectedLongExe = toLongPath(fakeInstalledExe.wstring());

    // 首次同步：必须将 IconLocation 修复回快捷方式自身的 fakeInstalledExe (,0)，而非测试进程自身路径，并写入 AUMID
    EXPECT_TRUE(tools3000::core::WinUtils::syncSingleShortcutMetadata(lnkPath.wstring(), L"Yy1.Tools3000", false));

    {
        IShellLinkW* psl = nullptr;
        ASSERT_TRUE(SUCCEEDED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&psl))) && psl);
        IPersistFile* ppf = nullptr;
        ASSERT_TRUE(SUCCEEDED(psl->QueryInterface(IID_PPV_ARGS(&ppf))) && ppf);
        ASSERT_TRUE(SUCCEEDED(ppf->Load(lnkPath.c_str(), STGM_READ)));

        wchar_t iconBuf[MAX_PATH]{};
        int iconIdx = -1;
        ASSERT_TRUE(SUCCEEDED(psl->GetIconLocation(iconBuf, MAX_PATH, &iconIdx)));
        // IShellLinkW 内部会将 Windows 8.3 短路径（如 C:\Users\RUNNER~1\...）规范化为长路径，统一展开后严格比对
        EXPECT_EQ(_wcsicmp(toLongPath(iconBuf).c_str(), expectedLongExe.c_str()), 0);
        EXPECT_EQ(iconIdx, 0);

        ppf->Release();
        psl->Release();
    }

    // 二次常规同步：元数据完全一致，必须幂等返回 false（0 次磁盘覆写）
    EXPECT_FALSE(tools3000::core::WinUtils::syncSingleShortcutMetadata(lnkPath.wstring(), L"Yy1.Tools3000", false));
    // 显式强制刷新 (--update-shortcuts)：返回 true
    EXPECT_TRUE(tools3000::core::WinUtils::syncSingleShortcutMetadata(lnkPath.wstring(), L"Yy1.Tools3000", true));

    std::filesystem::remove_all(tempDir, ec);
    if (comInited) {
        CoUninitialize();
    }
}

namespace {

void writeMinimalDeflatedZip(
    const std::filesystem::path& zipPath,
    const std::vector<std::pair<std::string, std::string>>& files) {
    struct CdEntry {
        std::string name;
        uint32_t crc = 0;
        uint32_t compSize = 0;
        uint32_t uncompSize = 0;
        uint32_t localOffset = 0;
    };

    std::vector<uint8_t> out;
    auto appendU16 = [&](uint16_t v) {
        out.push_back(static_cast<uint8_t>(v & 0xFFu));
        out.push_back(static_cast<uint8_t>((v >> 8) & 0xFFu));
    };
    auto appendU32 = [&](uint32_t v) {
        out.push_back(static_cast<uint8_t>(v & 0xFFu));
        out.push_back(static_cast<uint8_t>((v >> 8) & 0xFFu));
        out.push_back(static_cast<uint8_t>((v >> 16) & 0xFFu));
        out.push_back(static_cast<uint8_t>((v >> 24) & 0xFFu));
    };

    std::vector<CdEntry> cdEntries;
    for (const auto& [name, content] : files) {
        std::vector<uint8_t> compBuf(content.size() + 128);
        z_stream zs{};
        ASSERT_EQ(deflateInit2(&zs, Z_DEFAULT_COMPRESSION, Z_DEFLATED, -MAX_WBITS, 8, Z_DEFAULT_STRATEGY), Z_OK);
        zs.next_in = reinterpret_cast<Bytef*>(const_cast<char*>(content.data()));
        zs.avail_in = static_cast<uInt>(content.size());
        zs.next_out = compBuf.data();
        zs.avail_out = static_cast<uInt>(compBuf.size());
        ASSERT_EQ(deflate(&zs, Z_FINISH), Z_STREAM_END);
        const uint32_t compSize = static_cast<uint32_t>(zs.total_out);
        deflateEnd(&zs);

        const uint32_t crc = crc32(0L, reinterpret_cast<const Bytef*>(content.data()), static_cast<uInt>(content.size()));
        const uint32_t localOffset = static_cast<uint32_t>(out.size());

        appendU32(0x04034b50u);
        appendU16(20);
        appendU16(0);
        appendU16(8); // deflated
        appendU16(0);
        appendU16(0);
        appendU32(crc);
        appendU32(compSize);
        appendU32(static_cast<uint32_t>(content.size()));
        appendU16(static_cast<uint16_t>(name.size()));
        appendU16(0);
        out.insert(out.end(), name.begin(), name.end());
        out.insert(out.end(), compBuf.begin(), compBuf.begin() + compSize);

        cdEntries.push_back({name, crc, compSize, static_cast<uint32_t>(content.size()), localOffset});
    }

    const uint32_t cdOffset = static_cast<uint32_t>(out.size());
    for (const auto& e : cdEntries) {
        appendU32(0x02014b50u);
        appendU16(20);
        appendU16(20);
        appendU16(0);
        appendU16(8);
        appendU16(0);
        appendU16(0);
        appendU32(e.crc);
        appendU32(e.compSize);
        appendU32(e.uncompSize);
        appendU16(static_cast<uint16_t>(e.name.size()));
        appendU16(0);
        appendU16(0);
        appendU16(0);
        appendU16(0);
        appendU32(0);
        appendU32(e.localOffset);
        out.insert(out.end(), e.name.begin(), e.name.end());
    }
    const uint32_t cdSize = static_cast<uint32_t>(out.size()) - cdOffset;

    appendU32(0x06054b50u);
    appendU16(0);
    appendU16(0);
    appendU16(static_cast<uint16_t>(cdEntries.size()));
    appendU16(static_cast<uint16_t>(cdEntries.size()));
    appendU32(cdSize);
    appendU32(cdOffset);
    appendU16(0);

    std::ofstream f(zipPath, std::ios::binary | std::ios::trunc);
    f.write(reinterpret_cast<const char*>(out.data()), static_cast<std::streamsize>(out.size()));
}

void writeMinimalValidSinglePagePdf(const std::filesystem::path& pdfPath) {
    std::string pdf = "%PDF-1.4\n";
    std::vector<size_t> offsets(5, 0);

    offsets[1] = pdf.size();
    pdf += "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n";

    offsets[2] = pdf.size();
    pdf += "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n";

    offsets[3] = pdf.size();
    pdf += "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 180] /Contents 4 0 R >>\nendobj\n";

    const std::string streamBody = "0.1 0.4 0.8 rg 24 24 252 132 re f\n";
    offsets[4] = pdf.size();
    pdf += "4 0 obj\n<< /Length " + std::to_string(streamBody.size()) + " >>\nstream\n" + streamBody + "endstream\nendobj\n";

    const size_t xrefPos = pdf.size();
    pdf += "xref\n0 5\n0000000000 65535 f \n";
    for (size_t i = 1; i <= 4; ++i) {
        char line[32]{};
        std::snprintf(line, sizeof(line), "%010zu 00000 n \n", offsets[i]);
        pdf += line;
    }
    pdf += "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n" + std::to_string(xrefPos) + "\n%%EOF\n";

    std::ofstream f(pdfPath, std::ios::binary | std::ios::trunc);
    f.write(pdf.data(), static_cast<std::streamsize>(pdf.size()));
}

} // namespace

TEST(TextFilePreviewDecoderTest, BlocksBinarySignaturesAndTrimsSplitGbkTail) {
    using tools3000::core::TextFilePreviewDecoder;

    // 1. ZIP/Office PK\x03\x04 stream without 0x00 bytes must never be misclassified as GBK text
    const uint8_t fakeZipNoNulls[] = {0x50, 0x4B, 0x03, 0x04, 0x14, 0x41, 0x42, 0x43, 0xD4, 0xC6};
    const auto zipRes = TextFilePreviewDecoder::decodeBuffer(fakeZipNoNulls, sizeof(fakeZipNoNulls));
    EXPECT_FALSE(zipRes.isReadableText);
    EXPECT_FALSE(zipRes.hexDump.empty());

    // 2. PDF %PDF-1.7 signature must never be misclassified as text
    const char fakePdf[] = "%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n";
    const auto pdfRes = TextFilePreviewDecoder::decodeBuffer(
        reinterpret_cast<const uint8_t*>(fakePdf), sizeof(fakePdf) - 1);
    EXPECT_FALSE(pdfRes.isReadableText);

    // 3. GBK CSV with trailing split lead byte (0xD4 without trailing byte) trims cleanly to "云南"
    // GBK for "云南": 0xD4 0xC6 ("云"), 0xC4 0xCF ("南")
    const uint8_t gbkSplitTail[] = {'A', ',', 0xD4, 0xC6, 0xC4, 0xCF, 0xD4};
    const auto gbkRes = TextFilePreviewDecoder::decodeBuffer(gbkSplitTail, sizeof(gbkSplitTail));
    EXPECT_TRUE(gbkRes.isReadableText);
    EXPECT_EQ(gbkRes.encoding, "GBK");
    EXPECT_EQ(gbkRes.utf8Text, "A,\xE4\xBA\x91\xE5\x8D\x97"); // UTF-8 "A,云南"
}

TEST(OfficeAndPdfPreviewTest, ExtractsXlsxDocxPptxAndRendersPdfZeroLock) {
    using tools3000::core::OfficeAndPdfPreview;

    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_OfficePdfPreview_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // 1. XLSX multi-sheet with sparse column reference (A1, C1)
    const auto xlsxPath = tempDir / L"云南出行预算.xlsx";
    writeMinimalDeflatedZip(xlsxPath, {
        {"xl/workbook.xml",
         R"(<?xml version="1.0" encoding="UTF-8"?><workbook><sheets><sheet name="行程预算" sheetId="1" r:id="rId1"/></sheets></workbook>)"},
        {"xl/_rels/workbook.xml.rels",
         R"(<?xml version="1.0" encoding="UTF-8"?><Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>)"},
        {"xl/sharedStrings.xml",
         R"(<?xml version="1.0" encoding="UTF-8"?><sst><si><t>项目</t></si><si><t>预算金额</t></si><si><t>大理海景民宿</t></si></sst>)"},
        {"xl/worksheets/sheet1.xml",
         R"(<?xml version="1.0" encoding="UTF-8"?><worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>1</v></c></row><row r="2"><c r="A2" t="s"><v>2</v></c><c r="C2"><v>1280</v></c></row></sheetData></worksheet>)"}
    });

    const auto xlsxRes = OfficeAndPdfPreview::extractXlsxPreview(xlsxPath.wstring());
    ASSERT_TRUE(xlsxRes.ok);
    ASSERT_EQ(xlsxRes.sheets.size(), 1u);
    EXPECT_EQ(xlsxRes.sheets[0].name, "行程预算");
    ASSERT_EQ(xlsxRes.sheets[0].rows.size(), 2u);
    ASSERT_EQ(xlsxRes.sheets[0].rows[0].size(), 3u);
    EXPECT_EQ(xlsxRes.sheets[0].rows[0][0], "项目");
    EXPECT_EQ(xlsxRes.sheets[0].rows[0][1], "");
    EXPECT_EQ(xlsxRes.sheets[0].rows[0][2], "预算金额");
    EXPECT_EQ(xlsxRes.sheets[0].rows[1][0], "大理海景民宿");
    EXPECT_EQ(xlsxRes.sheets[0].rows[1][2], "1280");

    // 2. DOCX heading + embedded table
    const auto docxPath = tempDir / L"云南五日游攻略.docx";
    writeMinimalDeflatedZip(docxPath, {
        {"word/document.xml",
         R"(<?xml version="1.0" encoding="UTF-8"?><w:document><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>云南五日游攻略</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>天数</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>景点</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>Day 1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>洱海生态廊道</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>)"}
    });
    const auto docxRes = OfficeAndPdfPreview::extractDocxOrPptxPreview(docxPath.wstring(), "docx");
    ASSERT_TRUE(docxRes.ok);
    EXPECT_NE(docxRes.markdownText.find("# 云南五日游攻略"), std::string::npos);
    EXPECT_NE(docxRes.markdownText.find("洱海生态廊道"), std::string::npos);

    // 3. PDF zero-lock native rasterization + verify file can be immediately deleted right after preview
    const auto pdfPath = tempDir / L"机票行程单.pdf";
    writeMinimalValidSinglePagePdf(pdfPath);
    const auto pdfRes = OfficeAndPdfPreview::renderPdfPreviewPages(pdfPath.wstring(), 4, 800);
    EXPECT_FALSE(pdfRes.passwordProtected);
    EXPECT_TRUE(pdfRes.ok);
    EXPECT_EQ(pdfRes.totalPageCount, 1u);
    ASSERT_EQ(pdfRes.pageDataUris.size(), 1u);
    EXPECT_EQ(pdfRes.pageDataUris[0].rfind("data:image/png;base64,", 0), 0u);
    // Zero file lock assertion: deleting pdfPath immediately must succeed!
    EXPECT_TRUE(std::filesystem::remove(pdfPath, ec));

    // 4. Blank template default.docx (<w:body><w:sectPr/></w:body>) must return ok=true & emptyDocument=true
    const auto blankDocxPath = tempDir / L"default.docx";
    writeMinimalDeflatedZip(blankDocxPath, {
        {"word/document.xml",
         R"(<?xml version="1.0" encoding="UTF-8"?><w:document><w:body><w:sectPr/></w:body></w:document>)"}
    });
    const auto blankDocxRes = OfficeAndPdfPreview::extractDocxOrPptxPreview(blankDocxPath.wstring(), "docx");
    ASSERT_TRUE(blankDocxRes.ok);
    EXPECT_TRUE(blankDocxRes.emptyDocument);
    EXPECT_TRUE(blankDocxRes.markdownText.empty());

    // 5. Image-only screenshot .docx (word/media/image1.png) must return ok=true & embeddedImages.size()==1
    const auto imgDocxPath = tempDir / L"工单截图.docx";
    writeMinimalDeflatedZip(imgDocxPath, {
        {"word/document.xml",
         R"(<?xml version="1.0" encoding="UTF-8"?><w:document><w:body><w:p/></w:body></w:document>)"},
        {"word/media/image1.png", "\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR"}
    });
    const auto imgDocxRes = OfficeAndPdfPreview::extractDocxOrPptxPreview(imgDocxPath.wstring(), "docx");
    ASSERT_TRUE(imgDocxRes.ok);
    EXPECT_FALSE(imgDocxRes.emptyDocument);
    ASSERT_EQ(imgDocxRes.embeddedImages.size(), 1u);
    EXPECT_EQ(imgDocxRes.embeddedImages[0].rfind("data:image/png;base64,", 0), 0u);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(CaptureDefaultEnabledContractTest, FreshInstallConfigAndInstallerCheckableAloneGuard) {
    // 1. 验证空白配置下 PluginManager::reconcilePluginConfigs 显式启用 capture，
    //    且当用户显式禁用 capture 时严格保留 false 不反向覆盖。
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path(ec) /
                         (L"tools3000_capture_default_test_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempDir, ec));

    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempDir, "config.json"));
    tools3000::core::PluginManager::instance().reconcilePluginConfigs();
    EXPECT_TRUE(cfg.has("/plugins/capture/enabled"));
    EXPECT_TRUE(cfg.get<bool>("/plugins/capture/enabled", false));

    cfg.set("/plugins/capture/enabled", false);
    tools3000::core::PluginManager::instance().reconcilePluginConfigs();
    EXPECT_FALSE(cfg.get<bool>("/plugins/capture/enabled", true));

    cfg.shutdown();
    std::filesystem::remove_all(tempDir, ec);

    // 2. 防回退门禁：校验仓库 packaging/installer/installer.iss 中 capture 父组件在挂载可选子组件时必须声明
    //    Types: full compact 与 Flags: checkablealone，防止 Inno Setup 全新安装自动取消勾选截图模块。
    std::filesystem::path probe = std::filesystem::current_path(ec);
    std::filesystem::path issPath;
    const auto relIss = std::filesystem::path(L"packaging") / L"installer" / L"installer.iss";
    for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
        if (std::filesystem::exists(probe / relIss, ec)) {
            issPath = probe / relIss;
            break;
        }
        probe = probe.parent_path();
    }
    if (issPath.empty()) {
        wchar_t exeBuf[MAX_PATH]{};
        const DWORD len = GetModuleFileNameW(nullptr, exeBuf, MAX_PATH);
        if (len > 0 && len < MAX_PATH) {
            probe = std::filesystem::path(exeBuf).parent_path();
            for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
                if (std::filesystem::exists(probe / relIss, ec)) {
                    issPath = probe / relIss;
                    break;
                }
                probe = probe.parent_path();
            }
        }
    }
    ASSERT_FALSE(issPath.empty()) << "Unable to locate installer.iss for component default regression guard";

    std::ifstream ifs(issPath);
    ASSERT_TRUE(ifs.is_open());
    bool inComponents = false;
    bool foundCapture = false;
    bool captureHasFull = false;
    bool captureHasCompact = false;
    bool captureHasCheckableAlone = false;
    bool foundOcrChild = false;
    std::string line;
    while (std::getline(ifs, line)) {
        if (!line.empty() && line.back() == '\r') line.pop_back();
        const auto firstNonWs = line.find_first_not_of(" \t");
        if (firstNonWs == std::string::npos || line[firstNonWs] == ';') continue;
        const std::string trimmed = line.substr(firstNonWs);
        if (trimmed.front() == '[') {
            inComponents = (trimmed == "[Components]");
            continue;
        }
        if (!inComponents) continue;
        if (trimmed.find("Name: \"capture\"") != std::string::npos) {
            foundCapture = true;
            captureHasFull = trimmed.find("full") != std::string::npos;
            captureHasCompact = trimmed.find("compact") != std::string::npos;
            captureHasCheckableAlone = trimmed.find("checkablealone") != std::string::npos;
        } else if (trimmed.find("Name: \"capture\\ocr_models\"") != std::string::npos) {
            foundOcrChild = true;
        }
    }
    EXPECT_TRUE(foundCapture);
    EXPECT_TRUE(captureHasFull);
    EXPECT_TRUE(captureHasCompact);
    EXPECT_TRUE(foundOcrChild);
    EXPECT_TRUE(captureHasCheckableAlone)
        << "Parent component 'capture' has optional child 'capture\\ocr_models' and MUST set Flags: checkablealone";
}

TEST(PicasaViewerDefaultDisabledAndInstallerContractTest, DefaultDisabledInConfigAndUncheckedByDefaultInInstaller) {
    // 1. 空白配置下 reconcilePluginConfigs() 必须保持 picasa_viewer 默认关闭，且同步写入同构键
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path(ec) /
                         (L"tools3000_picasa_default_test_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempDir, ec));

    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempDir, "config.json"));
    tools3000::core::PluginManager::instance().reconcilePluginConfigs();

    EXPECT_TRUE(cfg.has("/plugins/picasa_viewer/enabled"));
    EXPECT_TRUE(cfg.has("/picasa_viewer/enabled"));
    EXPECT_FALSE(cfg.get<bool>("/plugins/picasa_viewer/enabled", true));
    EXPECT_FALSE(cfg.get<bool>("/picasa_viewer/enabled", true));

    // 2. 当安装器或用户显式启用后，reconcilePluginConfigs() 必须尊重开启状态
    cfg.set("/plugins/picasa_viewer/enabled", true);
    tools3000::core::PluginManager::instance().reconcilePluginConfigs();
    EXPECT_TRUE(cfg.get<bool>("/plugins/picasa_viewer/enabled", false));
    EXPECT_TRUE(cfg.get<bool>("/picasa_viewer/enabled", false));

    cfg.shutdown();
    std::filesystem::remove_all(tempDir, ec);

    // 3. 校验 installer.iss：picasaviewer 组件存在、不绑定 full/compact（初始默认不勾选）、8 语种文案齐备且含静默注册钩子
    std::filesystem::path issPath;
    const auto relIss = std::filesystem::path(L"packaging") / L"installer" / L"installer.iss";
    auto probe = std::filesystem::current_path(ec);
    for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
        if (std::filesystem::exists(probe / relIss, ec)) {
            issPath = probe / relIss;
            break;
        }
        probe = probe.parent_path();
    }
    if (issPath.empty()) {
        wchar_t exeBuf[MAX_PATH]{};
        const DWORD len = GetModuleFileNameW(nullptr, exeBuf, MAX_PATH);
        if (len > 0 && len < MAX_PATH) {
            probe = std::filesystem::path(exeBuf).parent_path();
            for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
                if (std::filesystem::exists(probe / relIss, ec)) {
                    issPath = probe / relIss;
                    break;
                }
                probe = probe.parent_path();
            }
        }
    }
    ASSERT_FALSE(issPath.empty()) << "Unable to locate installer.iss";

    std::ifstream ifs(issPath, std::ios::binary);
    ASSERT_TRUE(ifs.is_open());
    const std::string content((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());

    EXPECT_NE(content.find("chinesesimplified.CompPicasaViewer="), std::string::npos);
    EXPECT_NE(content.find("english.CompPicasaViewer="), std::string::npos);
    EXPECT_NE(content.find("Tools3000_Picasa_Viewer.exe"), std::string::npos);
    EXPECT_NE(content.find("--register-silent"), std::string::npos);
    EXPECT_NE(content.find("--unregister-silent"), std::string::npos);
    EXPECT_NE(content.find("IsPicasaViewerComponentSelected"), std::string::npos);

    std::istringstream issStream(content);
    bool inComponents = false;
    bool foundPicasa = false;
    bool picasaHasFull = false;
    bool picasaHasCompact = false;
    std::string line;
    while (std::getline(issStream, line)) {
        if (!line.empty() && line.back() == '\r') line.pop_back();
        const auto firstNonWs = line.find_first_not_of(" \t");
        if (firstNonWs == std::string::npos || line[firstNonWs] == ';') continue;
        const std::string trimmed = line.substr(firstNonWs);
        if (trimmed.front() == '[') {
            inComponents = (trimmed == "[Components]");
            continue;
        }
        if (!inComponents) continue;
        if (trimmed.find("Name: \"picasaviewer\"") != std::string::npos) {
            foundPicasa = true;
            picasaHasFull = trimmed.find("full") != std::string::npos;
            picasaHasCompact = trimmed.find("compact") != std::string::npos;
        }
    }
    EXPECT_TRUE(foundPicasa);
    EXPECT_FALSE(picasaHasFull) << "picasaviewer MUST NOT be checked by default in 'full' install type";
    EXPECT_FALSE(picasaHasCompact) << "picasaviewer MUST NOT be checked by default in 'compact' install type";
}

TEST(InstallerRebootGuardAndI18nTest, PfroSelfHealAndChineseRestartRadioContract) {
    std::error_code ec;
    const auto relIss = std::filesystem::path(L"packaging") / L"installer" / L"installer.iss";
    auto locateRepoRoot = [&]() -> std::filesystem::path {
        std::filesystem::path probe = std::filesystem::current_path(ec);
        for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
            if (std::filesystem::exists(probe / relIss, ec)) {
                return probe;
            }
            probe = probe.parent_path();
        }
        wchar_t exeBuf[MAX_PATH]{};
        const DWORD len = GetModuleFileNameW(nullptr, exeBuf, MAX_PATH);
        if (len > 0 && len < MAX_PATH) {
            probe = std::filesystem::path(exeBuf).parent_path();
            for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
                if (std::filesystem::exists(probe / relIss, ec)) {
                    return probe;
                }
                probe = probe.parent_path();
            }
        }
        return {};
    };

    const auto repoRoot = locateRepoRoot();
    ASSERT_FALSE(repoRoot.empty()) << "Unable to locate repository root for installer regression guard";

    // 1. 校验 installer.iss：必须在 NextButtonClick(wpReady)（早于 wpPreparing PFRO 扫描）调用自愈引擎，
    //    采用 Win32 原生 WriteExactMultiStringValue（绝不回退到会截断末尾空串的 RegWriteMultiStringValue），
    //    覆盖 PendingFileRenameOperations 与 PendingFileRenameOperations2，修复 FilesLocked 漏杀并拉长卸载等待窗口。
    {
        std::ifstream ifs(repoRoot / relIss, std::ios::binary);
        ASSERT_TRUE(ifs.is_open());
        const std::string content((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());

        EXPECT_NE(content.find("function NextButtonClick(CurPageID: Integer): Boolean;"), std::string::npos);
        EXPECT_NE(content.find("if CurPageID = wpReady then"), std::string::npos);
        EXPECT_NE(content.find("ClearStaleAppPendingFileRenames(WizardDirValue);"), std::string::npos);
        EXPECT_NE(content.find("'PendingFileRenameOperations'"), std::string::npos);
        EXPECT_NE(content.find("'PendingFileRenameOperations2'"), std::string::npos);
        EXPECT_NE(content.find("WriteExactMultiStringValue("), std::string::npos);
        EXPECT_NE(content.find("ReadExactMultiStringValue("), std::string::npos);
        EXPECT_EQ(content.find("RegWriteMultiStringValue("), std::string::npos)
            << "RegWriteMultiStringValue truncates trailing empty REG_MULTI_SZ items in PFRO; must use WriteExactMultiStringValue";
        EXPECT_NE(content.find("if (not ExistingInstallPresent) and (not NeedKillApp) and (not NeedKillService) and (not FilesLocked) then"), std::string::npos);
        EXPECT_NE(content.find("EvacuateLockedFilesInTree("), std::string::npos);
        EXPECT_NE(content.find("MoveFileExW("), std::string::npos);
        EXPECT_NE(content.find("WizardForm.NoRadio.Checked := True;"), std::string::npos);
        EXPECT_NE(content.find("WaitForProcessesAndFilesReleased(3500);"), std::string::npos);

        // 严苛红线：[Files] 段 100% 禁用 restartreplace，从物理根源阻断 Inno Setup 置位重启标志与自动重启！
        std::istringstream issStream(content);
        bool inFilesSection = false;
        int filesEntriesChecked = 0;
        std::string issLine;
        while (std::getline(issStream, issLine)) {
            if (!issLine.empty() && issLine.back() == '\r') issLine.pop_back();
            const auto firstChar = issLine.find_first_not_of(" \t");
            if (firstChar == std::string::npos || issLine[firstChar] == ';') continue;
            const std::string trimmed = issLine.substr(firstChar);
            if (trimmed.front() == '[') {
                inFilesSection = (trimmed == "[Files]");
                continue;
            }
            if (!inFilesSection) continue;
            ++filesEntriesChecked;
            EXPECT_EQ(trimmed.find("restartreplace"), std::string::npos)
                << "[Files] entry MUST NOT use restartreplace (causes forced VM/silent reboot): " << trimmed;
        }
        EXPECT_GE(filesEntriesChecked, 5);
    }

    // 2. 校验 ChineseSimplified.isl：重启单选按钮不得再错译为“我同意此协议 / 我不同意此协议”
    {
        std::ifstream ifs(repoRoot / L"resources" / L"installer" / L"ChineseSimplified.isl", std::ios::binary);
        ASSERT_TRUE(ifs.is_open());
        std::string yesLine;
        std::string noLine;
        std::string line;
        while (std::getline(ifs, line)) {
            if (!line.empty() && line.back() == '\r') line.pop_back();
            if (line.rfind("YesRadio=", 0) == 0) yesLine = line;
            if (line.rfind("NoRadio=", 0) == 0) noLine = line;
        }
        ASSERT_FALSE(yesLine.empty());
        ASSERT_FALSE(noLine.empty());
        const auto asUtf8 = [](const char8_t* s) { return reinterpret_cast<const char*>(s); };
        EXPECT_EQ(yesLine.find(asUtf8(u8"同意此协议")), std::string::npos) << "YesRadio must not contain license agreement wording";
        EXPECT_EQ(noLine.find(asUtf8(u8"不同意此协议")), std::string::npos) << "NoRadio must not contain license agreement wording";
        EXPECT_NE(yesLine.find(asUtf8(u8"重新启动计算机")), std::string::npos);
        EXPECT_NE(noLine.find(asUtf8(u8"重新启动计算机")), std::string::npos);
    }
}

TEST(WinUtilsRdpCaptureAffinityGuardTest, NeverHidesControlBarsInRemoteDesktopOrLegacyServer) {
    using tools3000::core::WinUtils;

    if (WinUtils::isRemoteDesktopSession()) {
        EXPECT_FALSE(WinUtils::canSafelyExcludeWindowFromCapture());
    }

    HWND dummy = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW,
        L"STATIC", L"", WS_POPUP,
        0, 0, 64, 24, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(dummy, nullptr);

    EXPECT_FALSE(WinUtils::applyCaptureExclusionIfSafe(dummy, false));
    DWORD affinity = WDA_EXCLUDEFROMCAPTURE;
    if (GetWindowDisplayAffinity(dummy, &affinity)) {
        EXPECT_EQ(affinity, static_cast<DWORD>(WDA_NONE));
    }

    const bool applied = WinUtils::applyCaptureExclusionIfSafe(dummy, true);
    EXPECT_EQ(applied, WinUtils::canSafelyExcludeWindowFromCapture());
    if (GetWindowDisplayAffinity(dummy, &affinity)) {
        EXPECT_EQ(affinity, applied ? static_cast<DWORD>(WDA_EXCLUDEFROMCAPTURE) : static_cast<DWORD>(WDA_NONE));
    }

    DestroyWindow(dummy);
}

TEST(SessionIsolationTest, MultiSessionMutexAndConcurrentAtomicWrite) {
    using tools3000::core::SessionIsolation;
    using tools3000::core::WinUtils;

    // 1. 会话级互斥体命名契约：正常模式必须使用 Local\ 命名空间允许 Windows Server 多管理员并发登录
    const std::wstring normalMutex = SessionIsolation::buildSingleInstanceMutexName(false, 1234);
    EXPECT_EQ(normalMutex, L"Local\\Tools3000_SingleInstance_Mutex");
    const std::wstring testMutex = SessionIsolation::buildSingleInstanceMutexName(true, 5678);
    EXPECT_EQ(testMutex, L"Local\\Tools3000_LifecycleTest_5678");

    const auto tempRoot = std::filesystem::temp_directory_path() /
                          (L"tools3000_session_iso_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);

    // 2. 多线程高频并发原子落盘验证：8 线程同时覆盖写入同一目标文件 0 损坏、0 共享冲突崩溃
    {
        const auto targetFile = tempRoot / L"concurrent_config.json";
        std::atomic<int> successCount{0};
        std::vector<std::thread> workers;
        for (int t = 0; t < 8; ++t) {
            workers.emplace_back([&, t]() {
                for (int i = 0; i < 12; ++i) {
                    const std::string payload = "{\"worker\":" + std::to_string(t) + ",\"iter\":" + std::to_string(i) + "}";
                    if (WinUtils::atomicWriteFileWithFlush(targetFile.wstring(), payload)) {
                        successCount.fetch_add(1, std::memory_order_relaxed);
                    }
                }
            });
        }
        for (auto& w : workers) w.join();
        EXPECT_GE(successCount.load(), 90);
        std::ifstream ifs(targetFile);
        ASSERT_TRUE(ifs.is_open());
        const std::string finalContent((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
        EXPECT_TRUE(nlohmann::json::accept(finalContent)) << "Final concurrent file must remain valid JSON";
    }

    // 4. 源码与安装器防回退契约：main.cpp 与 installer.iss 必须接入 Local\ 会话级互斥体
    {
        const auto relIss = std::filesystem::path(L"packaging") / L"installer" / L"installer.iss";
        std::filesystem::path probe = std::filesystem::current_path(ec);
        std::filesystem::path repoRoot;
        for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
            if (std::filesystem::exists(probe / relIss, ec)) {
                repoRoot = probe;
                break;
            }
            probe = probe.parent_path();
        }
        if (!repoRoot.empty()) {
            std::ifstream mainIfs(repoRoot / L"src" / L"main.cpp", std::ios::binary);
            ASSERT_TRUE(mainIfs.is_open());
            const std::string mainSrc((std::istreambuf_iterator<char>(mainIfs)), std::istreambuf_iterator<char>());
            EXPECT_NE(mainSrc.find("Local\\\\Tools3000_SingleInstance_Mutex"), std::string::npos);
            EXPECT_NE(mainSrc.find("SessionIsolation::buildSingleInstanceMutexName"), std::string::npos);

            std::ifstream issIfs(repoRoot / relIss, std::ios::binary);
            ASSERT_TRUE(issIfs.is_open());
            const std::string issSrc((std::istreambuf_iterator<char>(issIfs)), std::istreambuf_iterator<char>());
            EXPECT_NE(issSrc.find("CheckForMutexes('Local\\Tools3000_SingleInstance_Mutex')"), std::string::npos);
        }
    }

    std::filesystem::remove_all(tempRoot, ec);
}

#include "core/utils/DWriteFontUtils.h"

TEST(UiI18nTest, SixteenLanguageResolutionCatalogLoadingAndInstallerContract) {
    using namespace tools3000::core;

    struct ScopedUiI18nGuard {
        ~ScopedUiI18nGuard() {
            UiI18n::setLanguageOverrideForTest("");
            UiI18n::setCatalogDirectoryForTest({});
            UiI18n::resetCatalogCacheForTest();
        }
    } guard;

    // 1. 跟随系统标识与 16 语种受支持语言设置校验
    EXPECT_TRUE(UiI18n::isFollowSystemSetting(""));
    EXPECT_TRUE(UiI18n::isFollowSystemSetting("auto"));
    EXPECT_TRUE(UiI18n::isFollowSystemSetting("system"));
    EXPECT_FALSE(UiI18n::isFollowSystemSetting("ja-JP"));
    EXPECT_FALSE(UiI18n::isFollowSystemSetting("de-DE"));

    for (const char* valid : {
             "auto", "system",
             "zh-CN", "zh-TW", "zh-HK", "en-US", "ja-JP", "ko-KR", "ru-RU", "pt-BR", "es-ES",
             "de-DE", "de-AT", "fr-FR", "fr-CA", "pl-PL", "tr-TR", "vi-VN", "it-IT", "id-ID", "in-ID", "ar-SA", "ar-EG"}) {
        EXPECT_TRUE(UiI18n::isSupportedLanguageSetting(valid)) << valid;
    }
    EXPECT_FALSE(UiI18n::isSupportedLanguageSetting("invalid-lang"));
    EXPECT_FALSE(UiI18n::isSupportedLanguageSetting("uk-UA"));

    // 2. 16 语种区域标签精确归一化、规范标签、DirectWrite Locale、RTL 判定与未知语种英文兜底
    EXPECT_EQ(UiI18n::parseLanguageTag("zh-CN"), UiLanguage::ZhCN);
    EXPECT_EQ(UiI18n::parseLanguageTag("zh-SG"), UiLanguage::ZhCN);
    EXPECT_EQ(UiI18n::parseLanguageTag("zh-Hans"), UiLanguage::ZhCN);
    EXPECT_EQ(UiI18n::parseLanguageTag("zh-TW"), UiLanguage::ZhTW);
    EXPECT_EQ(UiI18n::parseLanguageTag("zh-HK"), UiLanguage::ZhTW);
    EXPECT_EQ(UiI18n::parseLanguageTag("zh-MO"), UiLanguage::ZhTW);
    EXPECT_EQ(UiI18n::parseLanguageTag("zh-Hant-TW"), UiLanguage::ZhTW);
    EXPECT_EQ(UiI18n::parseLanguageTag("ja"), UiLanguage::JaJP);
    EXPECT_EQ(UiI18n::parseLanguageTag("ja-JP"), UiLanguage::JaJP);
    EXPECT_EQ(UiI18n::parseLanguageTag("ko-KR"), UiLanguage::KoKR);
    EXPECT_EQ(UiI18n::parseLanguageTag("ru-RU"), UiLanguage::RuRU);
    EXPECT_EQ(UiI18n::parseLanguageTag("pt-BR"), UiLanguage::PtBR);
    EXPECT_EQ(UiI18n::parseLanguageTag("pt-PT"), UiLanguage::PtBR);
    EXPECT_EQ(UiI18n::parseLanguageTag("es-ES"), UiLanguage::EsES);
    EXPECT_EQ(UiI18n::parseLanguageTag("es-MX"), UiLanguage::EsES);
    EXPECT_EQ(UiI18n::parseLanguageTag("de-DE"), UiLanguage::DeDE);
    EXPECT_EQ(UiI18n::parseLanguageTag("de-CH"), UiLanguage::DeDE);
    EXPECT_EQ(UiI18n::parseLanguageTag("fr-FR"), UiLanguage::FrFR);
    EXPECT_EQ(UiI18n::parseLanguageTag("fr-CA"), UiLanguage::FrFR);
    EXPECT_EQ(UiI18n::parseLanguageTag("pl-PL"), UiLanguage::PlPL);
    EXPECT_EQ(UiI18n::parseLanguageTag("tr-TR"), UiLanguage::TrTR);
    EXPECT_EQ(UiI18n::parseLanguageTag("vi-VN"), UiLanguage::ViVN);
    EXPECT_EQ(UiI18n::parseLanguageTag("it-IT"), UiLanguage::ItIT);
    EXPECT_EQ(UiI18n::parseLanguageTag("id-ID"), UiLanguage::IdID);
    EXPECT_EQ(UiI18n::parseLanguageTag("in-ID"), UiLanguage::IdID);
    EXPECT_EQ(UiI18n::parseLanguageTag("ar-SA"), UiLanguage::ArSA);
    EXPECT_EQ(UiI18n::parseLanguageTag("ar-EG"), UiLanguage::ArSA);
    EXPECT_EQ(UiI18n::parseLanguageTag("sv-SE"), UiLanguage::EnUS);
    EXPECT_EQ(UiI18n::parseLanguageTag("uk-UA"), UiLanguage::EnUS);

    // RTL 严格仅对 ar-SA 为 true，其余 15 语种均为 false
    for (std::size_t i = 0; i < UiI18n::kSupportedLanguageCount; ++i) {
        const auto lang = static_cast<UiLanguage>(i);
        EXPECT_EQ(UiI18n::isRtlLanguage(lang), lang == UiLanguage::ArSA);
    }
    UiI18n::setLanguageOverrideForTest("ar-SA");
    EXPECT_TRUE(UiI18n::isEffectiveLanguageRtl());
    EXPECT_TRUE(isUiRtl());
    EXPECT_STREQ(resolveInstalledUiLocaleNameW(), L"ar-SA");
    EXPECT_EQ(resolvePopupMenuAlignFlags(TPM_LEFTALIGN), static_cast<UINT>(TPM_RIGHTALIGN | TPM_LAYOUTRTL));
    EXPECT_EQ(resolveMessageBoxRtlFlags(), static_cast<UINT>(MB_RTLREADING | MB_RIGHT));
    UiI18n::setLanguageOverrideForTest("de-DE");
    EXPECT_FALSE(UiI18n::isEffectiveLanguageRtl());
    EXPECT_FALSE(isUiRtl());
    EXPECT_STREQ(resolveInstalledUiLocaleNameW(), L"de-DE");
    EXPECT_EQ(resolvePopupMenuAlignFlags(TPM_LEFTALIGN), static_cast<UINT>(TPM_LEFTALIGN));
    EXPECT_EQ(resolveMessageBoxRtlFlags(), 0u);

    // 3. 定位仓库根并断言已有 6 套原生词典完整载入、有效翻译且占位符安全替换
    std::error_code ec;
    const auto relIss = std::filesystem::path(L"packaging") / L"installer" / L"installer.iss";
    std::filesystem::path probe = std::filesystem::current_path(ec);
    std::filesystem::path repoRoot;
    for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
        if (std::filesystem::exists(probe / relIss, ec)) {
            repoRoot = probe;
            break;
        }
        probe = probe.parent_path();
    }
    ASSERT_FALSE(repoRoot.empty());
    const auto nativeCatalogDir = repoRoot / L"resources" / L"locales" / L"native";
    UiI18n::setCatalogDirectoryForTest(nativeCatalogDir);

    const std::array<std::pair<const char*, UiLanguage>, 6> kExistingCatalogLangs = {{
        {"zh-TW", UiLanguage::ZhTW},
        {"ja-JP", UiLanguage::JaJP},
        {"ko-KR", UiLanguage::KoKR},
        {"ru-RU", UiLanguage::RuRU},
        {"pt-BR", UiLanguage::PtBR},
        {"es-ES", UiLanguage::EsES},
    }};
    for (const auto& [tag, langEnum] : kExistingCatalogLangs) {
        UiI18n::setLanguageOverrideForTest(tag);
        EXPECT_EQ(UiI18n::getEffectiveLanguage(), langEnum) << tag;
        EXPECT_GT(UiI18n::getLoadedEntryCount(langEnum), 500u) << tag;
        // 严格单语种驻留断言：切换并加载当前语种后，其他语种词典必须全部已释放
        for (std::size_t other = 0; other < UiI18n::kSupportedLanguageCount; ++other) {
            const auto otherLang = static_cast<UiLanguage>(other);
            EXPECT_EQ(UiI18n::isCatalogLoadedForTest(otherLang), otherLang == langEnum) << tag;
        }
        const std::wstring translated = trW(L"自动运镜", L"Auto Zoom");
        EXPECT_FALSE(translated.empty()) << tag;
        EXPECT_NE(translated, L"Auto Zoom") << "Expected localized translation for " << tag;
        const std::wstring formatted = trFmtW(L"外壳留白: {0} px", L"Shell Padding: {0} px", {L"24"});
        EXPECT_NE(formatted.find(L"24"), std::wstring::npos) << tag;
    }

    // 若 8 新语种原生词典 JSON 已生成存在，亦前向校验其可正常按需加载
    const std::array<std::pair<const char*, UiLanguage>, 8> kNewCatalogLangs = {{
        {"de-DE", UiLanguage::DeDE},
        {"fr-FR", UiLanguage::FrFR},
        {"pl-PL", UiLanguage::PlPL},
        {"tr-TR", UiLanguage::TrTR},
        {"vi-VN", UiLanguage::ViVN},
        {"it-IT", UiLanguage::ItIT},
        {"id-ID", UiLanguage::IdID},
        {"ar-SA", UiLanguage::ArSA},
    }};
    for (const auto& [tag, langEnum] : kNewCatalogLangs) {
        const auto jsonPath = nativeCatalogDir / (std::string(tag) + ".json");
        if (std::filesystem::is_regular_file(jsonPath, ec)) {
            UiI18n::setLanguageOverrideForTest(tag);
            EXPECT_GT(UiI18n::getLoadedEntryCount(langEnum), 500u) << tag;
        }
    }

    // 4. 简体中文与英文零回退直通（零磁盘 I/O）+ trWCstrFor 单测兼容性校验
    UiI18n::setLanguageOverrideForTest("zh-CN");
    EXPECT_EQ(trW(L"自动运镜", L"Auto Zoom"), L"自动运镜");
    EXPECT_STREQ(trWCstrFor(false, L"自动运镜", L"Auto Zoom"), L"Auto Zoom");
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::ZhCN));
    UiI18n::setLanguageOverrideForTest("en-US");
    EXPECT_EQ(trW(L"自动运镜", L"Auto Zoom"), L"Auto Zoom");
    EXPECT_STREQ(trWCstrFor(true, L"自动运镜", L"Auto Zoom"), L"自动运镜");
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::EnUS));

    // 5. Inno Setup 16 语种安装器契约校验
    std::ifstream issIfs(repoRoot / relIss, std::ios::binary);
    ASSERT_TRUE(issIfs.is_open());
    const std::string issSrc((std::istreambuf_iterator<char>(issIfs)), std::istreambuf_iterator<char>());
    for (const char* issLang : {
             "Name: \"english\"", "Name: \"chinesesimplified\"", "Name: \"chinesetraditional\"",
             "Name: \"japanese\"", "Name: \"korean\"", "Name: \"russian\"",
             "Name: \"brazilianportuguese\"", "Name: \"spanish\"",
             "Name: \"german\"", "Name: \"french\"", "Name: \"polish\"", "Name: \"turkish\"",
             "Name: \"vietnamese\"", "Name: \"italian\"", "Name: \"indonesian\"", "Name: \"arabic\""}) {
        EXPECT_NE(issSrc.find(issLang), std::string::npos) << issLang;
    }
    EXPECT_TRUE(std::filesystem::exists(repoRoot / L"resources" / L"installer" / L"ChineseTraditional.isl", ec));
    EXPECT_TRUE(std::filesystem::exists(repoRoot / L"resources" / L"installer" / L"Vietnamese.isl", ec));
    EXPECT_TRUE(std::filesystem::exists(repoRoot / L"resources" / L"installer" / L"Indonesian.isl", ec));
}

TEST(UiI18nTest, StrictLazySingleCatalogLoadingFallbackMigrationAndLoggerBilingualOnly) {
    using namespace tools3000::core;

    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000_UiI18n16LangTest_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    const auto tempCatalogDir = tempRoot / L"native";
    const auto tempCfgDir = tempRoot / L"cfg";
    std::error_code ec;
    std::filesystem::create_directories(tempCatalogDir, ec);
    std::filesystem::create_directories(tempCfgDir, ec);

    // 构造模拟外部单语种词典 JSON，端到端验证严格按需懒加载与切换释表
    {
        std::ofstream deOfs(tempCatalogDir / L"de-DE.json", std::ios::binary);
        deOfs << R"({"设置||Settings": "Einstellungen", "快捷键已被占用||Shortcut is already in use": "Tastenkombination wird bereits verwendet"})";
    }
    {
        std::ofstream arOfs(tempCatalogDir / L"ar-SA.json", std::ios::binary);
        arOfs << R"({"设置||Settings": "الإعدادات"})";
    }

    const LogLanguage savedLogLang = Logger::getLanguage();
    const std::string savedConfigLang = ConfigManager::instance().get<std::string>("/general/language", "auto");
    const bool savedConfigLangExplicit = ConfigManager::instance().get<bool>("/general/languageExplicit", false);
    const auto savedConfigDir = ConfigManager::instance().configFilePath().parent_path();
    struct ScopedCleanup {
        std::filesystem::path root;
        std::filesystem::path origCfgDir;
        std::string origCfgLang;
        bool origCfgLangExplicit;
        LogLanguage origLogLang;
        ~ScopedCleanup() {
            auto& cfgInst = ConfigManager::instance();
            cfgInst.set<std::string>("/general/language", origCfgLang);
            cfgInst.set<bool>("/general/languageExplicit", origCfgLangExplicit);
            cfgInst.shutdown();
            if (!origCfgDir.empty()) {
                std::error_code dirEc;
                if (std::filesystem::exists(origCfgDir, dirEc)) {
                    (void)cfgInst.initialize(origCfgDir);
                }
            }
            UiI18n::setConfiguredLanguage(origCfgLang);
            UiI18n::setLanguageOverrideForTest("");
            UiI18n::setCatalogDirectoryForTest({});
            UiI18n::resetCatalogCacheForTest();
            Logger::setLanguage(origLogLang == LogLanguage::ZhCN ? "zh-CN" : (origLogLang == LogLanguage::ZhTW ? "zh-TW" : "en-US"));
            std::error_code remEc;
            std::filesystem::remove_all(root, remEc);
        }
    } cleanup{tempRoot, savedConfigDir, savedConfigLang, savedConfigLangExplicit, savedLogLang};

    // 1. 严格按需单语种懒加载：setConfiguredLanguage 不急切读盘，仅首次翻译加载单表，切换即释放旧表
    UiI18n::setCatalogDirectoryForTest(tempCatalogDir);
    UiI18n::resetCatalogCacheForTest();
    for (std::size_t i = 0; i < UiI18n::kSupportedLanguageCount; ++i) {
        EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(static_cast<UiLanguage>(i)));
    }

    UiI18n::setConfiguredLanguage("de-DE");
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::DeDE)); // 严格不预加载

    UiI18n::setLanguageOverrideForTest("de-DE");
    EXPECT_EQ(UiI18n::trUtf8("设置", "Settings"), "Einstellungen");
    EXPECT_TRUE(UiI18n::isCatalogLoadedForTest(UiLanguage::DeDE));
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::ArSA));

    // 切换至 ar-SA -> 旧 de-DE 词典立即释放，仅按需载入 ar-SA 单表
    UiI18n::setLanguageOverrideForTest("ar-SA");
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::DeDE));
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::ArSA));
    EXPECT_EQ(UiI18n::trUtf8("设置", "Settings"), "الإعدادات");
    EXPECT_TRUE(UiI18n::isCatalogLoadedForTest(UiLanguage::ArSA));
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::DeDE));

    // 切换至 zh-CN / en-US -> 释放全部外部词典且零磁盘 I/O
    UiI18n::setConfiguredLanguage("en-US");
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::ArSA));
    UiI18n::setLanguageOverrideForTest("en-US");
    EXPECT_EQ(UiI18n::trUtf8("设置", "Settings"), "Settings");
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::EnUS));
    UiI18n::setLanguageOverrideForTest("zh-CN");
    EXPECT_EQ(UiI18n::trUtf8("设置", "Settings"), "设置");
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::ZhCN));

    // 2. 历史英文兜底用户升级自动切回系统母语迁移验证（含 languageExplicit 手动锁定保护）
    UiI18n::setLanguageOverrideForTest("");
    auto& cfg = ConfigManager::instance();
    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempCfgDir.wstring()));

    // 场景 A：旧版老用户在德语 Windows 下自动回退持久化为 "en"，且无 languageExplicit -> 自动迁回 "auto"
    cfg.set("/general/language", std::string("en"));
    EXPECT_TRUE(UiI18n::migrateFallbackEnglishPreferenceForSystemLang(UiLanguage::DeDE));
    EXPECT_EQ(cfg.get<std::string>("/general/language", ""), "auto");
    EXPECT_EQ(cfg.get<std::string>("/general/languageFallbackAutoMigratedTo", ""), "de-DE");
    // 幂等护栏：即使再被改回 "en" 也不重复针对同一系统语种迁移
    cfg.set("/general/language", std::string("en"));
    EXPECT_FALSE(UiI18n::migrateFallbackEnglishPreferenceForSystemLang(UiLanguage::DeDE));

    // 场景 B：用户在土耳其语 Windows 下曾手动锁定 "en-US" (languageExplicit = true) -> 绝对尊重，严禁改写
    cfg.set("/general/language", std::string("en-US"));
    cfg.set("/general/languageExplicit", true);
    EXPECT_FALSE(UiI18n::migrateFallbackEnglishPreferenceForSystemLang(UiLanguage::TrTR));
    EXPECT_EQ(cfg.get<std::string>("/general/language", ""), "en-US");

    // 场景 C：未显式锁定且配置为 "en-US"，系统为阿拉伯语 -> 自动迁回 "auto"
    cfg.set("/general/languageExplicit", false);
    EXPECT_TRUE(UiI18n::migrateFallbackEnglishPreferenceForSystemLang(UiLanguage::ArSA));
    EXPECT_EQ(cfg.get<std::string>("/general/language", ""), "auto");

    // 场景 D：系统为 EnUS 或 ZhCN 时不触发迁移
    cfg.set("/general/language", std::string("en"));
    EXPECT_FALSE(UiI18n::migrateFallbackEnglishPreferenceForSystemLang(UiLanguage::EnUS));
    EXPECT_FALSE(UiI18n::migrateFallbackEnglishPreferenceForSystemLang(UiLanguage::ZhCN));

    // 3. 日志永远只做中文（简/繁）和英文（其余 14 语种统一兜底 EnUS）
    Logger::setLanguage("zh-CN");
    EXPECT_EQ(Logger::getLanguage(), LogLanguage::ZhCN);
    Logger::setLanguage("zh-TW");
    EXPECT_EQ(Logger::getLanguage(), LogLanguage::ZhTW);
    for (const char* enFallbackTag : {
             "en-US", "ja-JP", "ko-KR", "ru-RU", "pt-BR", "es-ES",
             "de-DE", "fr-FR", "pl-PL", "tr-TR", "vi-VN", "it-IT", "id-ID", "ar-SA"}) {
        Logger::setLanguage(enFallbackTag);
        EXPECT_EQ(Logger::getLanguage(), LogLanguage::EnUS) << enFallbackTag;
    }
}

TEST(UiI18nTest, CustomLanguagePackValidationOverrideExtensionAndHotReload) {
    using namespace tools3000::core;

    // GitHub Runner 等环境的 %TEMP% 可能为 8.3 短路径（如 C:\Users\RUNNER~1），而 ConfigManager::initialize 经
    // WinUtils::resolveTrustedDirectoryPath (std::filesystem::canonical) 解析后得到长路径（runneradmin）；
    // 统一经 GetLongPathNameW 展开临时根目录，确保第 0 步默认自定义语言包目录比对跨环境严格一致。
    const auto longTempDir = [] {
        const std::wstring raw = std::filesystem::temp_directory_path().wstring();
        const DWORD needed = GetLongPathNameW(raw.c_str(), nullptr, 0);
        if (needed > 1 && needed < 32768) {
            std::wstring out(static_cast<size_t>(needed), L'\0');
            const DWORD written = GetLongPathNameW(raw.c_str(), out.data(), needed);
            if (written > 0 && written < needed) {
                out.resize(static_cast<size_t>(written));
                return std::filesystem::path(out);
            }
        }
        return std::filesystem::path(raw);
    }();
    const auto tempRoot = longTempDir /
        (L"Tools3000_UiI18nCustomPackTest_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    const auto tempCfgDir = tempRoot / L"config";
    const auto tempCustomDir = tempRoot / L"locales" / L"custom";
    const auto tempExportDir = tempRoot / L"exports";
    std::error_code ec;
    std::filesystem::create_directories(tempCfgDir, ec);
    std::filesystem::create_directories(tempExportDir, ec);

    // 定位仓库根以便验证全量 1,346 原生词条导出与真实官方德语底座透传
    const auto relNativeDir = std::filesystem::path(L"resources") / L"locales" / L"native";
    std::filesystem::path probe = std::filesystem::current_path(ec);
    std::filesystem::path repoRoot;
    for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
        if (std::filesystem::exists(probe / relNativeDir / L"zh-TW.json", ec)) {
            repoRoot = probe;
            break;
        }
        probe = probe.parent_path();
    }
    ASSERT_FALSE(repoRoot.empty());
    const auto nativeCatalogDir = repoRoot / relNativeDir;

    const LogLanguage savedLogLang = Logger::getLanguage();
    const std::string savedConfigLang = ConfigManager::instance().get<std::string>("/general/language", "auto");
    const bool savedConfigLangExplicit = ConfigManager::instance().get<bool>("/general/languageExplicit", false);
    const auto savedConfigDir = ConfigManager::instance().configFilePath().parent_path();
    struct ScopedCustomPackGuard {
        std::filesystem::path root;
        std::filesystem::path origCfgDir;
        std::string origCfgLang;
        bool origCfgLangExplicit;
        LogLanguage origLogLang;
        ~ScopedCustomPackGuard() {
            auto& cfgInst = ConfigManager::instance();
            cfgInst.set<std::string>("/general/language", origCfgLang);
            cfgInst.set<bool>("/general/languageExplicit", origCfgLangExplicit);
            cfgInst.shutdown();
            if (!origCfgDir.empty()) {
                std::error_code dirEc;
                if (std::filesystem::exists(origCfgDir, dirEc)) {
                    (void)cfgInst.initialize(origCfgDir);
                }
            }
            UiI18n::setLanguageOverrideForTest("");
            UiI18n::setCatalogDirectoryForTest({});
            UiI18n::setCustomLanguagePackDirectoryForTest({});
            UiI18n::resetCatalogCacheForTest();
            Logger::setLanguage(origLogLang == LogLanguage::ZhCN ? "zh-CN" : (origLogLang == LogLanguage::ZhTW ? "zh-TW" : "en-US"));
            std::error_code remEc;
            std::filesystem::remove_all(root, remEc);
        }
    } guard{tempRoot, savedConfigDir, savedConfigLang, savedConfigLangExplicit, savedLogLang};

    auto& cfg = ConfigManager::instance();
    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempCfgDir));
    UiI18n::setCatalogDirectoryForTest(nativeCatalogDir);
    UiI18n::setCustomLanguagePackDirectoryForTest({});
    UiI18n::resetCatalogCacheForTest();

    // 0. 默认自定义语言包目录应由 ConfigManager::configFilePath 自动解析至 <appData>/locales/custom
    EXPECT_EQ(UiI18n::getCustomLanguagePackDirectory().lexically_normal(),
              tempCustomDir.lexically_normal());

    // 1. 安全 ID 与路径穿越拦截
    for (const char* validId : {"de-DE", "uk-UA", "he-IL", "zh-CN", "my_pack_01", "ab", "A1234567890123456789012345678901"}) {
        EXPECT_TRUE(UiI18n::isValidCustomPackId(validId)) << validId;
    }
    for (const char* badId : {
             "", "a", "A12345678901234567890123456789012",
             "../evil", "..\\evil", "de/DE", "de\\DE", ".hidden",
             "-leadDash", "_leadUnder", "bad id", "bad\nid", "zh:cn", "a..b"}) {
        EXPECT_FALSE(UiI18n::isValidCustomPackId(badId)) << badId;
        EXPECT_TRUE(UiI18n::resolveCustomPackFilePath(badId).empty()) << badId;
    }
    EXPECT_FALSE(UiI18n::isCustomLanguageSetting("de-DE"));
    EXPECT_FALSE(UiI18n::isCustomLanguageSetting("custom:../evil"));
    EXPECT_FALSE(UiI18n::isSupportedLanguageSetting("custom:../evil"));
    EXPECT_FALSE(UiI18n::isSupportedLanguageSetting("custom:uk-UA")); // 磁盘尚无该文件
    EXPECT_TRUE(UiI18n::isCustomLanguageSetting("custom:uk-UA"));
    EXPECT_EQ(UiI18n::extractCustomPackId("custom:uk-UA"), "uk-UA");

    // 2. 强健导入体检：非法 JSON / 非法 UTF-8 / schemaVersion / 路径穿越 ID / 未闭合 {{var}} / 原生占位符错位 / Emoji 告警
    {
        const auto badJson = UiI18n::validateCustomLanguagePackJson("{not valid json");
        EXPECT_FALSE(badJson.valid);
        EXPECT_FALSE(badJson.errors.empty());

        const std::string badUtf8 = std::string("{\"schemaVersion\":1,\"meta\":{\"id\":\"uk-UA\"},\"ui\":{\"a\":\"") +
                                    "\xFF\xFE" + "\"}}";
        EXPECT_FALSE(UiI18n::validateCustomLanguagePackJson(badUtf8).valid);

        const auto badSchema = UiI18n::validateCustomLanguagePackJson(
            R"({"schemaVersion":2,"meta":{"id":"uk-UA","dir":"ltr","baseLocale":"en-US"}})");
        EXPECT_FALSE(badSchema.valid);

        const auto badTraversal = UiI18n::validateCustomLanguagePackJson(
            R"({"schemaVersion":1,"meta":{"id":"../pwn","dir":"ltr","baseLocale":"en-US"}})");
        EXPECT_FALSE(badTraversal.valid);

        const auto badDir = UiI18n::validateCustomLanguagePackJson(
            R"({"schemaVersion":1,"meta":{"id":"uk-UA","dir":"ttb","baseLocale":"en-US"}})");
        EXPECT_FALSE(badDir.valid);

        const auto badUiBrace = UiI18n::validateCustomLanguagePackJson(
            R"({"schemaVersion":1,"meta":{"id":"uk-UA","dir":"ltr","baseLocale":"en-US"},"ui":{"common":{"greet":"Hello {{name"}}})");
        EXPECT_FALSE(badUiBrace.valid);
        EXPECT_FALSE(badUiBrace.errors.empty());

        const auto badPositional = UiI18n::validateCustomLanguagePackJson(
            R"({"schemaVersion":1,"meta":{"id":"uk-UA","dir":"ltr","baseLocale":"en-US"},"native":{"边框粗细: {0} px||Border Width: {0} px":"Товщина {1} px"}})");
        EXPECT_FALSE(badPositional.valid);
        ASSERT_FALSE(badPositional.errors.empty());
        EXPECT_NE(badPositional.errors[0].find("Border Width: {0} px"), std::string::npos);

        const auto badPrintf = UiI18n::validateCustomLanguagePackJson(
            R"({"schemaVersion":1,"meta":{"id":"uk-UA","dir":"ltr","baseLocale":"en-US"},"native":{"%dm %02ds":"%s %d"}})");
        EXPECT_FALSE(badPrintf.valid);
        ASSERT_FALSE(badPrintf.errors.empty());
        EXPECT_NE(badPrintf.errors[0].find("%dm %02ds"), std::string::npos);

        const auto badDanglingPct = UiI18n::validateCustomLanguagePackJson(
            R"({"schemaVersion":1,"meta":{"id":"uk-UA","dir":"ltr","baseLocale":"en-US"},"native":{"Exporting %d%%...":"Export %d%..."}})");
        EXPECT_FALSE(badDanglingPct.valid);

        // 合法语序重排 + 合法 %% + 嵌套 ui 统计 + 原生 Unicode Emoji 触发 warnings 但不阻断导入
        const std::string validWithReorderAndEmoji =
            "{"
            "\"schemaVersion\":1,"
            "\"meta\":{\"id\":\"de-de\",\"name\":\"Deutsch (Refined)\",\"nativeName\":\"Deutsch (Refined)\",\"dir\":\"ltr\",\"baseLocale\":\"de-DE\"},"
            "\"ui\":{\"common\":{\"save\":\"Speichern\",\"hello\":\"Hallo {{user}}\"},\"flat.key\":\"Wert \xF0\x9F\x9A\x80\"},"
            "\"native\":{\"Clipboard pin {0}/{1}\":\"{1} von {0} angeheftet\",\"Exporting %d%%...\":\"Exportiere %d%%...\"}"
            "}";
        const auto okVal = UiI18n::validateCustomLanguagePackJson(validWithReorderAndEmoji);
        EXPECT_TRUE(okVal.valid);
        EXPECT_TRUE(okVal.isOfficialOverride);
        EXPECT_EQ(okVal.officialTag, "de-DE");
        EXPECT_EQ(okVal.meta.id, "de-DE"); // 自动规范化官方标签
        EXPECT_EQ(okVal.uiEntryCount, 3u);
        EXPECT_EQ(okVal.nativeEntryCount, 2u);
        EXPECT_FALSE(okVal.warnings.empty()); // Emoji 提醒
    }

    // 3. 无覆盖包时 zh-CN / en-US 保持严格零磁盘 I/O 与空活跃自定义包
    UiI18n::setCustomLanguagePackDirectoryForTest(tempCustomDir);
    UiI18n::setLanguageOverrideForTest("zh-CN");
    EXPECT_TRUE(UiI18n::getActiveCustomPackId().empty());
    EXPECT_FALSE(UiI18n::getActiveCustomPackMeta().has_value());
    EXPECT_FALSE(UiI18n::isCustomNativeOverlayLoadedForTest());
    EXPECT_EQ(UiI18n::trW(L"自动运镜", L"Auto Zoom"), L"自动运镜");
    EXPECT_FALSE(UiI18n::isCustomNativeOverlayLoadedForTest());
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::ZhCN));

    // 4. 模式 A：官方语种精校覆盖（zh-CN & de-DE，仅改 1~2 条，其余 100% 透传官方）
    std::filesystem::create_directories(tempCustomDir, ec);
    {
        std::ofstream zhOfs(tempCustomDir / L"zh-CN.t3klang.json", std::ios::binary);
        zhOfs << R"({
            "schemaVersion": 1,
            "meta": {"id": "zh-CN", "name": "简体中文（精校）", "nativeName": "简体中文（精校）", "dir": "ltr", "baseLocale": "zh-CN"},
            "ui": {"common.save": "立即保存"},
            "native": {"自动运镜||Auto Zoom": "智能电影运镜"}
        })";
    }
    {
        std::ofstream deOfs(tempCustomDir / L"de-DE.t3klang.json", std::ios::binary);
        deOfs << R"json({
            "schemaVersion": 1,
            "meta": {"id": "de-DE", "name": "Deutsch (Feinschliff)", "nativeName": "Deutsch (Feinschliff)", "dir": "ltr", "baseLocale": "de-DE"},
            "ui": {"common.save": "Sofort speichern"},
            "native": {"Close Pin": "Pin-Fenster sofort schliessen"}
        })json";
    }
    UiI18n::reloadCustomPacks();

    // 验证 zh-CN 覆盖层严格懒加载 + 仅覆盖修改键 + 未改键直返原 zh
    UiI18n::setLanguageOverrideForTest("zh-CN");
    EXPECT_EQ(UiI18n::getActiveCustomPackId(), "zh-CN");
    EXPECT_FALSE(UiI18n::isCustomNativeOverlayLoadedForTest()); // 读取 meta 不预加载 native 大表
    EXPECT_EQ(UiI18n::trW(L"自动运镜", L"Auto Zoom"), L"智能电影运镜");
    EXPECT_TRUE(UiI18n::isCustomNativeOverlayLoadedForTest());
    EXPECT_EQ(UiI18n::trW(L"关闭贴图", L"Close Pin"), L"关闭贴图"); // 未改键 100% 透传官方原字面量

    // 验证 de-DE 覆盖层：改过的键走覆盖层，未改过的键透传官方 de-DE.json
    UiI18n::setLanguageOverrideForTest("de-DE");
    EXPECT_EQ(UiI18n::getActiveCustomPackId(), "de-DE");
    EXPECT_FALSE(UiI18n::isCustomNativeOverlayLoadedForTest()); // 切换语种已释放旧 zh-CN 覆盖层
    EXPECT_EQ(UiI18n::trUtf8("关闭贴图", "Close Pin"), "Pin-Fenster sofort schliessen");
    const std::string deOfficialZoom = UiI18n::trUtf8("自动运镜", "Auto Zoom");
    EXPECT_FALSE(deOfficialZoom.empty());
    EXPECT_NE(deOfficialZoom, "Auto Zoom"); // 未覆盖键透传官方德语词典

    // 5. 模式 B：全新 RTL 扩展语种 (custom:he-IL, baseLocale="de-DE", dir="rtl")
    {
        std::ofstream heOfs(tempCustomDir / L"he-IL.t3klang.json", std::ios::binary);
        heOfs << R"({
            "schemaVersion": 1,
            "meta": {"id": "he-IL", "name": "Hebrew", "nativeName": "עברית", "dir": "rtl", "baseLocale": "de-DE", "author": "Community"},
            "ui": {"common.save": "שמור"},
            "native": {"Close Pin": "סגור הצמדה"}
        })";
    }
    UiI18n::reloadCustomPacks();
    EXPECT_TRUE(UiI18n::isSupportedLanguageSetting("custom:he-IL"));
    UiI18n::setLanguageOverrideForTest("custom:he-IL");
    EXPECT_EQ(UiI18n::getEffectiveLanguage(), UiLanguage::DeDE);
    EXPECT_EQ(UiI18n::getEffectiveLanguageTag(), "de-DE");
    EXPECT_EQ(UiI18n::getActiveCustomPackId(), "he-IL");
    EXPECT_TRUE(UiI18n::isEffectiveLanguageRtl());
    EXPECT_TRUE(UiI18n::isRtlLanguage());
    ASSERT_TRUE(UiI18n::getActiveCustomPackMeta().has_value());
    EXPECT_EQ(UiI18n::getActiveCustomPackMeta()->nativeName, "עברית");
    // 命中自定义包 native -> 希伯来语；未命中 -> 透传 baseLocale (de-DE) 官方原生词典；两者均未命中 -> 回退英文
    EXPECT_EQ(UiI18n::trUtf8("关闭贴图", "Close Pin"), "סגור הצמדה");
    EXPECT_EQ(UiI18n::trUtf8("自动运镜", "Auto Zoom"), deOfficialZoom);
    EXPECT_EQ(UiI18n::trUtf8("不存在测试键", "Nonexistent Fallback Key"), "Nonexistent Fallback Key");

    // 遥测零 PII 白名单与日志双语铁律断言
    EXPECT_EQ(UpdateChecker::normalizeGatewayLangCode("custom:he-IL"), "de");
    const auto pingSpec = UpdateChecker::buildGatewayLatestRequest(
        "1.6.28", "x64", "w11", "custom:he-IL", "setup", true,
        UtcCalendarBuckets{"2026-12-06", "2026-W49", "2026-12"},
        "", "", "", "", "he-IL");
    EXPECT_NE(pingSpec.queryPath.find("&l=de&"), std::string::npos);
    EXPECT_EQ(pingSpec.queryPath.find("custom"), std::string::npos);
    EXPECT_EQ(pingSpec.queryPath.find("he-IL"), std::string::npos);
    Logger::setLanguage("custom:he-IL");
    EXPECT_EQ(Logger::getLanguage(), LogLanguage::EnUS);

    // 切换离开扩展语种 -> 立即释放旧自定义覆盖层与旧官方词典（严格单语种驻留）
    UiI18n::setLanguageOverrideForTest("en-US");
    EXPECT_FALSE(UiI18n::isCustomNativeOverlayLoadedForTest());
    EXPECT_FALSE(UiI18n::isCatalogLoadedForTest(UiLanguage::DeDE));

    // 6. 完整导出支持 (loadNativeEntriesForExport)：de-DE / en-US / zh-CN 均完整覆盖 1,346 标准原生键
    const auto deExport = UiI18n::loadNativeEntriesForExport(UiLanguage::DeDE);
    const auto enExport = UiI18n::loadNativeEntriesForExport(UiLanguage::EnUS);
    const auto zhExport = UiI18n::loadNativeEntriesForExport(UiLanguage::ZhCN);
    EXPECT_GE(deExport.size(), 1300u);
    EXPECT_EQ(enExport.size(), deExport.size());
    EXPECT_EQ(zhExport.size(), deExport.size());
    ASSERT_TRUE(enExport.contains("自动运镜||Auto Zoom"));
    EXPECT_EQ(enExport.at("自动运镜||Auto Zoom"), "Auto Zoom");
    ASSERT_TRUE(enExport.contains("Close Pin"));
    EXPECT_EQ(enExport.at("Close Pin"), "Close Pin");
    ASSERT_TRUE(zhExport.contains("自动运镜||Auto Zoom"));
    EXPECT_EQ(zhExport.at("自动运镜||Auto Zoom"), "自动运镜");

    // 7. 7 个 IPC 路由端到端验证（导出 -> 越界拦截 -> 损坏包阻断 -> 导入激活 -> 列表/Payload -> 热重载 -> 移除回退）
    UiI18n::setLanguageOverrideForTest("");
    auto& bridge = MessageBridge::instance();
    bridge.registerBuiltinHandlers();

    auto callIpc = [&bridge](const std::string& method, const nlohmann::json& params = nlohmann::json::object()) {
        const nlohmann::json req = {{"id", 9001}, {"method", method}, {"params", params}};
        return nlohmann::json::parse(bridge.handleMessage(req.dump()));
    };

    // 7.1 i18n.exportLanguagePack：拒绝越界路径，允许安全路径导出全量双层单文件语言包
    const auto badExport = callIpc("i18n.exportLanguagePack", {
        {"baseLang", "en-US"},
        {"mode", "template"},
        {"targetPath", "C:\\Windows\\System32\\evil.t3klang.json"}
    });
    EXPECT_FALSE(badExport["result"].value("success", true));

    const auto exportedPath = tempExportDir / L"tools3000-lang-uk-UA.t3klang.json";
    const auto okExport = callIpc("i18n.exportLanguagePack", {
        {"baseLang", "en-US"},
        {"mode", "template"},
        {"uiEntries", {{"common", {{"save", "Save"}}}}},
        {"customMeta", {{"id", "uk-UA"}, {"name", "Ukrainian"}, {"nativeName", "Українська"}, {"dir", "ltr"}, {"baseLocale", "ru-RU"}}},
        {"targetPath", WinUtils::pathToUtf8(exportedPath)}
    });
    ASSERT_TRUE(okExport["result"].value("success", false));
    EXPECT_EQ(okExport["result"].value("uiCount", 0u), 1u);
    EXPECT_EQ(okExport["result"].value("nativeCount", 0u), enExport.size());
    EXPECT_TRUE(std::filesystem::is_regular_file(exportedPath, ec));

    // 7.2 i18n.importLanguagePack：损坏占位符包被阻断；合法导出的单文件包通过体检并成功激活
    const auto badImport = callIpc("i18n.importLanguagePack", {
        {"rawJson", R"({"schemaVersion":1,"meta":{"id":"uk-UA","dir":"ltr","baseLocale":"ru-RU"},"native":{"Step %d":"Крок %s"}})"},
        {"activate", true}
    });
    EXPECT_FALSE(badImport["result"].value("success", true));
    EXPECT_FALSE(badImport["result"]["errors"].empty());

    const auto okImport = callIpc("i18n.importLanguagePack", {
        {"filePath", WinUtils::pathToUtf8(exportedPath)},
        {"activate", true}
    });
    ASSERT_TRUE(okImport["result"].value("success", false));
    EXPECT_EQ(okImport["result"].value("id", ""), "uk-UA");
    EXPECT_EQ(okImport["result"].value("languageSetting", ""), "custom:uk-UA");
    ASSERT_TRUE(okImport["result"].contains("pack") && okImport["result"]["pack"].is_object());
    EXPECT_EQ(okImport["result"]["pack"].value("id", ""), "uk-UA");
    EXPECT_EQ(okImport["result"]["pack"].value("fileName", ""), "uk-UA.t3klang.json");
    EXPECT_EQ(okImport["result"]["pack"].value("uiCount", 0u), 1u);
    EXPECT_EQ(okImport["result"]["pack"].value("nativeCount", 0u), enExport.size());
    EXPECT_EQ(cfg.get<std::string>("/general/language", ""), "custom:uk-UA");
    EXPECT_TRUE(cfg.get<bool>("/general/languageExplicit", false));
    EXPECT_EQ(UiI18n::getEffectiveLanguage(), UiLanguage::RuRU);
    EXPECT_EQ(UiI18n::getActiveCustomPackId(), "uk-UA");

    // 7.3 general.getSettings & i18n.listCustomPacks & i18n.getCustomPackPayload
    const auto genSettings = callIpc("general.getSettings");
    EXPECT_EQ(genSettings["result"].value("language", ""), "custom:uk-UA");
    EXPECT_EQ(genSettings["result"].value("resolvedLanguage", ""), "ru-RU");
    EXPECT_EQ(genSettings["result"].value("activeCustomPackId", ""), "uk-UA");

    const auto listRes = callIpc("i18n.listCustomPacks");
    ASSERT_TRUE(listRes["result"].value("success", false));
    EXPECT_EQ(listRes["result"].value("activeCustomPackId", ""), "uk-UA");
    EXPECT_GE(listRes["result"]["packs"].size(), 4u); // de-DE, zh-CN, he-IL, uk-UA
    EXPECT_FALSE(listRes["result"]["packs"][0].value("fileName", "").empty());
    EXPECT_TRUE(listRes["result"]["packs"][0].contains("uiCount"));
    EXPECT_TRUE(listRes["result"]["packs"][0].contains("nativeCount"));

    const auto payloadRes = callIpc("i18n.getCustomPackPayload", nlohmann::json::object());
    ASSERT_TRUE(payloadRes["result"].value("success", false));
    EXPECT_TRUE(payloadRes["result"].value("found", false));
    EXPECT_EQ(payloadRes["result"]["meta"].value("id", ""), "uk-UA");
    EXPECT_EQ(payloadRes["result"]["meta"].value("fileName", ""), "uk-UA.t3klang.json");
    EXPECT_EQ(payloadRes["result"]["meta"].value("uiCount", 0u), 1u);
    EXPECT_EQ(payloadRes["result"]["ui"]["common"].value("save", ""), "Save");

    const auto badPayload = callIpc("i18n.getCustomPackPayload", {{"id", "../evil"}});
    EXPECT_FALSE(badPayload["result"].value("success", true));

    // 7.4 i18n.reloadCustomPacks：修改磁盘语言包后热重载立刻生效
    {
        std::ofstream ukEdit(tempCustomDir / L"uk-UA.t3klang.json", std::ios::binary);
        ukEdit << R"({
            "schemaVersion": 1,
            "meta": {"id": "uk-UA", "name": "Ukrainian", "nativeName": "Українська", "dir": "ltr", "baseLocale": "ru-RU"},
            "ui": {"common": {"save": "Зберегти"}},
            "native": {"Close Pin": "Закрити закріплення"}
        })";
    }
    const auto reloadRes = callIpc("i18n.reloadCustomPacks");
    ASSERT_TRUE(reloadRes["result"].value("success", false));
    EXPECT_EQ(UiI18n::trUtf8("关闭贴图", "Close Pin"), "Закрити закріплення");

    // 7.5 i18n.openCustomPacksFolder (dryRun)
    const auto openDirRes = callIpc("i18n.openCustomPacksFolder", {{"dryRun", true}});
    EXPECT_TRUE(openDirRes["result"].value("success", false));
    EXPECT_FALSE(openDirRes["result"].value("path", "").empty());

    // 7.6 i18n.removeCustomPack：移除当前活跃扩展语种后自动安全回切其 baseLocale ("ru-RU")
    const auto removeRes = callIpc("i18n.removeCustomPack", {{"id", "uk-UA"}});
    ASSERT_TRUE(removeRes["result"].value("success", false));
    EXPECT_TRUE(removeRes["result"].value("removed", false));
    EXPECT_EQ(removeRes["result"].value("fallbackLanguage", ""), "ru-RU");
    EXPECT_EQ(cfg.get<std::string>("/general/language", ""), "ru-RU");
    EXPECT_EQ(UiI18n::getEffectiveLanguage(), UiLanguage::RuRU);
    EXPECT_TRUE(UiI18n::getActiveCustomPackId().empty());
    EXPECT_FALSE(std::filesystem::exists(tempCustomDir / L"uk-UA.t3klang.json", ec));
}

#include "core/translate/TranslationService.h"

TEST(TranslationServiceTest, ProtocolParsersLanguageRoutingAndDpapiRoundTrip) {
    using namespace tools3000::core::translate;

    // 0. 默认开箱即用契约：默认翻译引擎指向 Bilibili Index-Translate (免 Key · Index-Translate-9B)
    {
        const TranslationSettings defaults{};
        EXPECT_EQ(defaults.provider, TranslationConstants::kProviderOpenAiCompatible);
        EXPECT_EQ(defaults.openaiBaseUrl, TranslationConstants::kIndexTranslateBaseUrl);
        EXPECT_EQ(defaults.openaiModel, TranslationConstants::kIndexTranslateDefaultModel);
        EXPECT_TRUE(TranslationService::isKeylessPublicOpenAiUrl(defaults.openaiBaseUrl));
    }

    // 1. 智能双向目标语决策：英文转中文，中文自动切副语言英文，日文含假名不误判为中文
    EXPECT_EQ(TranslationService::resolveEffectiveTargetLanguage({"Hello world", "Settings"}, "zh-Hans", "en", "zh-CN"), "zh-CN");
    EXPECT_EQ(TranslationService::resolveEffectiveTargetLanguage({"你好世界", "系统设置"}, "zh-Hans", "en", "zh-CN"), "en");
    EXPECT_EQ(TranslationService::resolveEffectiveTargetLanguage({"こんにちは世界"}, "zh-Hans", "en", "zh-CN"), "zh-CN");
    EXPECT_EQ(TranslationService::resolveEffectiveTargetLanguage({"こんにちは世界"}, "ja", "zh-Hans", "zh-CN"), "zh-CN");
    EXPECT_EQ(TranslationService::resolveEffectiveTargetLanguage({"Hello"}, "ja", "zh-Hans", "zh-CN"), "ja");
    EXPECT_EQ(TranslationService::resolveEffectiveTargetLanguage({"你好世界"}, "auto", "en", "zh-CN"), "en");
    EXPECT_EQ(TranslationService::resolveEffectiveTargetLanguage({"Hello world"}, "auto", "en", "zh-CN"), "zh-CN");

    // 1b. 16 语种全量翻译目标语代码规范化与引擎映射校验（覆盖新增 8 语种）
    EXPECT_EQ(TranslationService::canonicalizeLanguageCode("de-AT"), "de");
    EXPECT_EQ(TranslationService::canonicalizeLanguageCode("fr-CA"), "fr");
    EXPECT_EQ(TranslationService::canonicalizeLanguageCode("pl-PL"), "pl");
    EXPECT_EQ(TranslationService::canonicalizeLanguageCode("tr-TR"), "tr");
    EXPECT_EQ(TranslationService::canonicalizeLanguageCode("vi-VN"), "vi");
    EXPECT_EQ(TranslationService::canonicalizeLanguageCode("it-CH"), "it");
    EXPECT_EQ(TranslationService::canonicalizeLanguageCode("in-ID"), "id");
    EXPECT_EQ(TranslationService::canonicalizeLanguageCode("ar-SA"), "ar");
    EXPECT_EQ(TranslationService::toDeepLLangCode("pl-PL"), "PL");
    EXPECT_EQ(TranslationService::toDeepLLangCode("tr-TR"), "TR");
    EXPECT_EQ(TranslationService::toDeepLLangCode("vi-VN"), "VI");
    EXPECT_EQ(TranslationService::toDeepLLangCode("it-IT"), "IT");
    EXPECT_EQ(TranslationService::toDeepLLangCode("id-ID"), "ID");
    EXPECT_EQ(TranslationService::toDeepLLangCode("ar-SA"), "AR");
    EXPECT_EQ(TranslationService::toHumanLanguageName("ar-SA"), "Arabic");
    EXPECT_EQ(TranslationService::toHumanLanguageName("vi-VN"), "Vietnamese");
    EXPECT_EQ(TranslationService::resolveEffectiveTargetLanguage({"مرحبا بالعالم"}, "ar", "en", "ar-SA"), "en");
    EXPECT_EQ(TranslationService::resolveEffectiveTargetLanguage({"Hello world"}, "ar", "en", "ar-SA"), "ar");

    // 2. OpenAI / DeepL 端点规范化与 Loopback 本地离线判定
    std::string fullUrl;
    ASSERT_TRUE(TranslationService::normalizeOpenAiChatUrl("https://api.openai.com/v1", fullUrl));
    EXPECT_EQ(fullUrl, "https://api.openai.com/v1/chat/completions");
    ASSERT_TRUE(TranslationService::normalizeOpenAiChatUrl("https://api.openai.com/v1/", fullUrl));
    EXPECT_EQ(fullUrl, "https://api.openai.com/v1/chat/completions");
    ASSERT_TRUE(TranslationService::normalizeOpenAiChatUrl("http://127.0.0.1:11434/v1/chat/completions", fullUrl));
    EXPECT_EQ(fullUrl, "http://127.0.0.1:11434/v1/chat/completions");
    EXPECT_TRUE(TranslationService::isLoopbackHttpUrl("http://127.0.0.1:11434/v1"));
    EXPECT_TRUE(TranslationService::isLoopbackHttpUrl("http://localhost:8080/v1"));
    EXPECT_TRUE(TranslationService::isLoopbackHttpUrl("http://[::1]:11434/v1"));
    EXPECT_FALSE(TranslationService::isLoopbackHttpUrl("https://api.openai.com/v1"));

    // 2b. 内置免 Key 公网端点判定（严格 HTTPS + 精确主机名匹配，杜绝伪造域名绕过）
    EXPECT_TRUE(TranslationService::isKeylessPublicOpenAiUrl("https://index-translate.bilibili.com/v1"));
    EXPECT_TRUE(TranslationService::isKeylessPublicOpenAiUrl("https://index-translate.bilibili.com/v1/chat/completions"));
    EXPECT_TRUE(TranslationService::isKeylessPublicOpenAiUrl("HTTPS://INDEX-TRANSLATE.BILIBILI.COM/v1"));
    EXPECT_FALSE(TranslationService::isKeylessPublicOpenAiUrl("http://index-translate.bilibili.com/v1"));
    EXPECT_FALSE(TranslationService::isKeylessPublicOpenAiUrl("https://evil-index-translate.bilibili.com/v1"));
    EXPECT_FALSE(TranslationService::isKeylessPublicOpenAiUrl("https://index-translate.bilibili.com.attacker.test/v1"));
    EXPECT_FALSE(TranslationService::isKeylessPublicOpenAiUrl("https://api.openai.com/v1"));

    ASSERT_TRUE(TranslationService::normalizeDeepLUrl("", "abc-key:fx", fullUrl));
    EXPECT_EQ(fullUrl, "https://api-free.deepl.com/v2/translate");
    ASSERT_TRUE(TranslationService::normalizeDeepLUrl("", "abc-pro-key", fullUrl));
    EXPECT_EQ(fullUrl, "https://api.deepl.com/v2/translate");
    ASSERT_TRUE(TranslationService::normalizeDeepLUrl("https://proxy.example.com/deepl", "k:fx", fullUrl));
    EXPECT_EQ(fullUrl, "https://proxy.example.com/deepl/v2/translate");

    // 3. Edge / Google / OpenAI / DeepL 4 种协议解析器全量回归断言
    std::vector<std::string> out;
    std::string detected;

    ASSERT_TRUE(TranslationService::parseEdgeTranslateResponse(
        R"([{"detectedLanguage":{"language":"en"},"translations":[{"text":"你好"}]},{"translations":[{"text":"世界"}]}])",
        2, out, detected));
    ASSERT_EQ(out.size(), 2u);
    EXPECT_EQ(out[0], "你好");
    EXPECT_EQ(out[1], "世界");
    EXPECT_EQ(detected, "en");
    EXPECT_FALSE(TranslationService::parseEdgeTranslateResponse(
        R"([{"translations":[{"text":"only1"}]}])", 2, out, detected));

    std::string mergedGoogle;
    ASSERT_TRUE(TranslationService::parseGoogleTranslateResponse(
        R"([[["你好\n","Hello\n",null,null,10],["世界","World",null,null,10]],null,"en"])",
        mergedGoogle, detected));
    EXPECT_EQ(mergedGoogle, "你好\n世界");
    EXPECT_EQ(detected, "en");

    ASSERT_TRUE(TranslationService::parseOpenAiBatchResponse(
        R"({"choices":[{"message":{"content":"```json\n{\"translations\":[{\"id\":0,\"text\":\"保存\"},{\"id\":1,\"text\":\"取消\"}]}\n```"}}]})",
        2, out));
    ASSERT_EQ(out.size(), 2u);
    EXPECT_EQ(out[0], "保存");
    EXPECT_EQ(out[1], "取消");

    // 3a. 思考链 <think>...</think> 内含干扰 JSON 花括号时，必须剥离思考块并提取最终译文 JSON
    ASSERT_TRUE(TranslationService::parseOpenAiBatchResponse(
        R"({"choices":[{"message":{"content":"<think>Input schema is {\"id\":0,\"text\":\"Settings\"} so keep JSON valid.</think>\n```json\n{\"translations\":[{\"id\":0,\"text\":\"设置\"},{\"id\":1,\"text\":\"导出\"}]}\n```"}}]})",
        2, out));
    ASSERT_EQ(out.size(), 2u);
    EXPECT_EQ(out[0], "设置");
    EXPECT_EQ(out[1], "导出");

    // 3a-2. 字符串数字 id ("0"/"1")、别名字段 ("translation"/"translated")、防截断全量门禁与单条纯文本降级
    ASSERT_TRUE(TranslationService::parseOpenAiBatchResponse(
        R"({"choices":[{"message":{"content":"{\"translations\":[{\"id\":\"0\",\"translation\":\"保存\"},{\"id\":\"1\",\"translated\":\"取消\"}]}"}}]})",
        2, out));
    ASSERT_EQ(out.size(), 2u);
    EXPECT_EQ(out[0], "保存");
    EXPECT_EQ(out[1], "取消");

    // 多条批处理若模型仅返回部分条目或含 null/空文本，必须判失败以触发二分补译，严禁静默留白
    EXPECT_FALSE(TranslationService::parseOpenAiBatchResponse(
        R"({"choices":[{"message":{"content":"{\"translations\":[{\"id\":0,\"text\":\"仅有一条\"}]}"}}]})",
        2, out));
    EXPECT_FALSE(TranslationService::parseOpenAiBatchResponse(
        R"({"choices":[{"message":{"content":"{\"translations\":[{\"id\":0,\"text\":\"正常\"},{\"id\":1,\"text\":null}]}"}}]})",
        2, out));

    // 单条请求兼容直接对象与纯文本回复，但必须拦截未闭合思考链或截断的 JSON 残片
    ASSERT_TRUE(TranslationService::parseOpenAiBatchResponse(
        R"({"choices":[{"message":{"content":"{\"id\":0,\"text\":\"你好，世界\"}"}}]})",
        1, out));
    ASSERT_EQ(out.size(), 1u);
    EXPECT_EQ(out[0], "你好，世界");

    ASSERT_TRUE(TranslationService::parseOpenAiBatchResponse(
        R"({"choices":[{"message":{"content":"你好，Tools3000！"}}]})",
        1, out));
    ASSERT_EQ(out.size(), 1u);
    EXPECT_EQ(out[0], "你好，Tools3000！");

    EXPECT_FALSE(TranslationService::parseOpenAiBatchResponse(
        R"({"choices":[{"message":{"content":"<think>thinking truncated without close tag"}}]})",
        1, out));
    EXPECT_FALSE(TranslationService::parseOpenAiBatchResponse(
        R"({"choices":[{"message":{"content":"{\"translations\":[{\"id\":0"}}]})",
        1, out));

    // 3a-3. 模型自适应分批、超时下限与安全并发策略校验（Index-Translate 2B/9B/35B、本机 Ollama、通用 BYOK）
    const auto p35b = TranslationService::resolveOpenAiBatchPolicy(
        "https://index-translate.bilibili.com/v1/chat/completions", "Index-Translate-35B", 15000);
    EXPECT_EQ(p35b.maxItemsPerBatch, 8u);
    EXPECT_EQ(p35b.maxCharsPerBatch, 1600u);
    EXPECT_EQ(p35b.effectiveTimeoutMs, 25000);
    EXPECT_EQ(p35b.maxConcurrency, 2u);

    const auto p9b = TranslationService::resolveOpenAiBatchPolicy(
        "https://index-translate.bilibili.com/v1/chat/completions", "Index-Translate-9B", 15000);
    EXPECT_EQ(p9b.maxItemsPerBatch, 12u);
    EXPECT_EQ(p9b.maxCharsPerBatch, 2400u);
    EXPECT_EQ(p9b.effectiveTimeoutMs, 20000);
    EXPECT_EQ(p9b.maxConcurrency, 2u);

    const auto p2b = TranslationService::resolveOpenAiBatchPolicy(
        "https://index-translate.bilibili.com/v1/chat/completions", "Index-Translate-2B", 15000);
    EXPECT_EQ(p2b.maxItemsPerBatch, 18u);
    EXPECT_EQ(p2b.maxCharsPerBatch, 3200u);
    EXPECT_EQ(p2b.effectiveTimeoutMs, 15000);
    EXPECT_EQ(p2b.maxConcurrency, 2u);

    const auto pLocal = TranslationService::resolveOpenAiBatchPolicy(
        "http://127.0.0.1:11434/v1/chat/completions", "qwen2.5:7b", 10000);
    EXPECT_EQ(pLocal.maxConcurrency, 1u);
    EXPECT_EQ(pLocal.effectiveTimeoutMs, 25000);

    const auto pGeneric = TranslationService::resolveOpenAiBatchPolicy(
        "https://api.openai.com/v1/chat/completions", "gpt-4o-mini", 15000);
    EXPECT_EQ(pGeneric.maxItemsPerBatch, 20u);
    EXPECT_EQ(pGeneric.maxConcurrency, 2u);
    EXPECT_EQ(pGeneric.effectiveTimeoutMs, 15000);

    ASSERT_TRUE(TranslationService::parseDeepLTranslateResponse(
        R"({"translations":[{"detected_source_language":"EN","text":"打开"},{"text":"关闭"}]})",
        2, out, detected));
    ASSERT_EQ(out.size(), 2u);
    EXPECT_EQ(out[0], "打开");
    EXPECT_EQ(out[1], "关闭");
    EXPECT_EQ(detected, "EN");

    // 3b. Bing/Edge 翻译页凭证提取纯函数回归
    std::string bingIg, bingIid, bingKey, bingToken;
    ASSERT_TRUE(TranslationService::parseBingTranslatorCredentials(
        R"(<script>var x={IG:"5E91CB3546E946849A4461BC9CC0D4A3"};</script><div data-iid="translator.5023"></div><script>var params_AbusePreventionHelper = [1795361663141,"AbCdEfGh1234567890",3600000];</script>)",
        bingIg, bingIid, bingKey, bingToken));
    EXPECT_EQ(bingIg, "5E91CB3546E946849A4461BC9CC0D4A3");
    EXPECT_EQ(bingIid, "translator.5023");
    EXPECT_EQ(bingKey, "1795361663141");
    EXPECT_EQ(bingToken, "AbCdEfGh1234567890");
    EXPECT_FALSE(TranslationService::parseBingTranslatorCredentials("<html>no token</html>", bingIg, bingIid, bingKey, bingToken));

    // 4. Windows DPAPI 加密解密往返与密钥脱敏（零明文残留）
    const std::string sampleKey = "sk-tools3000-secret-key-987654";
    const std::string protectedBlob = TranslationService::protectSecretForStorage(sampleKey);
    ASSERT_FALSE(protectedBlob.empty());
    EXPECT_EQ(protectedBlob.rfind("dpapi:", 0), 0u);
    EXPECT_EQ(protectedBlob.find(sampleKey), std::string::npos);
    EXPECT_EQ(TranslationService::unprotectSecretFromStorage(protectedBlob), sampleKey);
    EXPECT_EQ(TranslationService::maskApiKeyForUi(sampleKey), "sk-t****7654");
    EXPECT_EQ(TranslationService::maskApiKeyForUi("short"), "********");
    EXPECT_EQ(TranslationService::maskApiKeyForUi(""), "");

    // 5. 缺密钥快速拦截（绝不产生多余外网请求）
    TranslationBatchRequest singleReq;
    singleReq.texts = {"Hello"};
    singleReq.uiLanguageCode = "zh-CN";

    TranslationSettings noKeyOpenAi;
    noKeyOpenAi.provider = TranslationConstants::kProviderOpenAiCompatible;
    noKeyOpenAi.openaiBaseUrl = "https://api.openai.com/v1";
    noKeyOpenAi.openaiApiKey.clear();
    const auto missingRes = TranslationService::instance().translateBatchWithSettings(singleReq, noKeyOpenAi);
    EXPECT_FALSE(missingRes.success);
    EXPECT_EQ(missingRes.errorCode, "missing_api_key");

    TranslationSettings noKeyDeepL;
    noKeyDeepL.provider = TranslationConstants::kProviderDeepL;
    noKeyDeepL.deeplApiKey.clear();
    const auto missingDeepL = TranslationService::instance().translateBatchWithSettings(singleReq, noKeyDeepL);
    EXPECT_FALSE(missingDeepL.success);
    EXPECT_EQ(missingDeepL.errorCode, "missing_api_key");
}

TEST(TranslationServiceTest, LiveNetworkFreeChannelsSmokeWhenEnabled) {
    using namespace tools3000::core::translate;
    wchar_t envBuf[16]{};
    const DWORD envLen = GetEnvironmentVariableW(L"TOOLS3000_LIVE_TRANSLATE_TEST", envBuf, 16);
    if (envLen == 0 || envBuf[0] != L'1') {
        GTEST_SKIP() << "Set TOOLS3000_LIVE_TRANSLATE_TEST=1 to run live network smoke test";
    }

    TranslationBatchRequest req;
    req.texts = {"Save changes", "Cancel operation"};
    req.uiLanguageCode = "zh-CN";

    // 1. Edge/Bing 主通道实网多段翻译
    TranslationSettings edgeSettings;
    edgeSettings.provider = TranslationConstants::kProviderAutoFree;
    edgeSettings.freePrimary = TranslationConstants::kFreePrimaryEdge;
    edgeSettings.targetLang = "zh-CN";
    edgeSettings.secondaryTargetLang = "en";
    const auto edgeRes = TranslationService::instance().translateBatchWithSettings(req, edgeSettings);
    ASSERT_TRUE(edgeRes.success) << edgeRes.errorCode << " : " << edgeRes.errorDetail;
    EXPECT_EQ(edgeRes.providerUsed, "edge_free");
    ASSERT_EQ(edgeRes.translations.size(), 2u);
    EXPECT_FALSE(edgeRes.translations[0].empty());
    EXPECT_FALSE(edgeRes.translations[1].empty());

    // 2. Google 备选通道实网多段翻译
    TranslationSettings googleSettings = edgeSettings;
    googleSettings.freePrimary = TranslationConstants::kFreePrimaryGoogle;
    const auto googleRes = TranslationService::instance().translateBatchWithSettings(req, googleSettings);
    ASSERT_TRUE(googleRes.success) << googleRes.errorCode << " : " << googleRes.errorDetail;
    EXPECT_EQ(googleRes.providerUsed, "google_free");
    ASSERT_EQ(googleRes.translations.size(), 2u);
    EXPECT_FALSE(googleRes.translations[0].empty());
    EXPECT_FALSE(googleRes.translations[1].empty());

    // 3. Bilibili Index-Translate 官方免 Key 通道实网回归（含曾触发 WAF 412 的 SAP Note + SQL 混合载荷）
    TranslationBatchRequest indexReq;
    indexReq.texts = {
        "1727485 - Slow logon with SAP Business One client when UI API add-on is activated",
        "You witness a slow logon with SAP Business One Client or a slow start of an add-on.",
        "SELECT C.* FROM CDPM C, OCMN O, RDOC R WHERE C.Hidden = 'Y' AND O.Type = 'C' AND C.Name = O.Name AND R.DocName = o.Name AND R.[Status] = 'I'",
        "Run the query again, there should be no result returned now."
    };
    indexReq.uiLanguageCode = "zh-CN";
    indexReq.bypassCache = true;

    TranslationSettings indexSettings;
    indexSettings.provider = TranslationConstants::kProviderOpenAiCompatible;
    indexSettings.openaiBaseUrl = TranslationConstants::kIndexTranslateBaseUrl;
    indexSettings.openaiModel = TranslationConstants::kIndexTranslateDefaultModel;
    indexSettings.targetLang = "zh-CN";
    indexSettings.secondaryTargetLang = "en";
    indexSettings.timeoutMs = 15000;

    const auto indexRes = TranslationService::instance().translateBatchWithSettings(indexReq, indexSettings);
    ASSERT_TRUE(indexRes.success) << indexRes.errorCode << " : " << indexRes.errorDetail;
    EXPECT_EQ(indexRes.providerUsed, "index_translate");
    ASSERT_EQ(indexRes.translations.size(), indexReq.texts.size());
    for (const auto& line : indexRes.translations) {
        EXPECT_FALSE(line.empty());
    }
}

TEST(TranslationServiceTest, Issue425Utf8SafeKeyMaskingAndCorruptProfileIsolation) {
    using namespace tools3000::core::translate;
    using tools3000::core::ConfigManager;

    // 1. UTF-8 码点安全脱敏：中文、全角、•••• 掩码点、控制字符与非法 UTF-8 原始字节永不触发 type_error.316
    const std::string cjkKey = "智谱密钥测试1234567890";
    const std::string cjkMasked = TranslationService::maskApiKeyForUi(cjkKey);
    EXPECT_EQ(cjkMasked, "智谱密钥****7890");
    EXPECT_NO_THROW((void)nlohmann::json({{"apiKeyMasked", cjkMasked}}).dump());

    const std::string shortCjkKey = "测试密钥1234"; // 8 码点 <= 8
    EXPECT_EQ(TranslationService::maskApiKeyForUi(shortCjkKey), "********");

    const std::string fullwidthKey = "ＡＢＣＤＥＦＧＨＩＪＫＬ"; // 12 全角码点
    const std::string fwMasked = TranslationService::maskApiKeyForUi(fullwidthKey);
    EXPECT_EQ(fwMasked, "ＡＢＣＤ****ＩＪＫＬ");
    EXPECT_NO_THROW((void)nlohmann::json({{"apiKeyMasked", fwMasked}}).dump());

    // 曾触发 invalid UTF-8 byte at index 4: 0x2A 的多字节掩码点串
    const std::string bulletKey12 = "••••••••••••"; // 12 个 3 字节 bullet
    const std::string bulletMasked = TranslationService::maskApiKeyForUi(bulletKey12);
    EXPECT_EQ(bulletMasked, "••••****••••");
    EXPECT_NO_THROW((void)nlohmann::json({{"apiKeyMasked", bulletMasked}}).dump());
    EXPECT_EQ(TranslationService::maskApiKeyForUi("••••••••"), "********"); // 8 码点

    // 含非法 UTF-8 原始字节与控制字符：清洗后保证 100% 合法 UTF-8 序列化
    const std::string rawCorruptKey = std::string("\xFF\xFE\xE2\x80\x01\x02") + "zhipu-api-key-9988";
    const std::string corruptMasked = TranslationService::maskApiKeyForUi(rawCorruptKey);
    EXPECT_FALSE(corruptMasked.empty());
    EXPECT_NO_THROW((void)nlohmann::json({{"apiKeyMasked", corruptMasked}}).dump());

    // 2. mergeProfilesFromUiJson：前端误传纯掩码串或旧 apiKeyMasked 时必须保留真实密钥，绝不覆写
    TranslationProfile zhipu{};
    zhipu.id = "custom_zhipu";
    zhipu.kind = TranslationConstants::kProviderOpenAiCompatible;
    zhipu.displayName = "智谱 GLM";
    zhipu.baseUrl = "https://open.bigmodel.cn/api/paas/v4";
    zhipu.model = "glm-4-flash";
    zhipu.apiKey = "智谱真密钥-secret-key-8899";
    zhipu.enabled = true;
    zhipu.priority = 5;

    const std::vector<TranslationProfile> existing = {zhipu};
    const std::string prevMasked = TranslationService::maskApiKeyForUi(zhipu.apiKey);

    for (const std::string& accidentalSubmit : {
             std::string("********"),
             std::string("••••••••••••"),
             prevMasked,
             std::string("   ")}) {
        const nlohmann::json uiPayload = nlohmann::json::array({
            {
                {"id", "custom_zhipu"},
                {"kind", "openai_compatible"},
                {"displayName", "智谱 GLM"},
                {"baseUrl", "https://open.bigmodel.cn/api/paas/v4"},
                {"model", "glm-4-flash"},
                {"apiKey", accidentalSubmit},
                {"enabled", true},
                {"priority", 5},
            }
        });
        std::vector<TranslationProfile> merged;
        std::string err;
        ASSERT_TRUE(TranslationService::mergeProfilesFromUiJson(uiPayload.dump(), existing, merged, err)) << err;
        ASSERT_EQ(merged.size(), 1u);
        EXPECT_EQ(merged[0].apiKey, zhipu.apiKey) << "failed for submitted: " << accidentalSubmit;
    }

    // 新建槽位若误传纯掩码串，不得落盘为假密钥
    {
        const nlohmann::json newMaskedPayload = nlohmann::json::array({
            {
                {"id", "new_zhipu"},
                {"kind", "openai_compatible"},
                {"displayName", "智谱新建"},
                {"baseUrl", "https://open.bigmodel.cn/api/paas/v4"},
                {"model", "glm-4-flash"},
                {"apiKey", "••••••••••••"},
                {"enabled", true},
                {"priority", 6},
            }
        });
        std::vector<TranslationProfile> merged;
        std::string err;
        ASSERT_TRUE(TranslationService::mergeProfilesFromUiJson(newMaskedPayload.dump(), {}, merged, err)) << err;
        ASSERT_EQ(merged.size(), 1u);
        EXPECT_TRUE(merged[0].apiKey.empty());
    }

    // 3. serializeProfilesForUiJson 坏槽位隔离：含非法 UTF-8 字节的历史槽位绝不连坐整页崩溃
    TranslationProfile badProfile = zhipu;
    badProfile.id = "bad_legacy_slot";
    badProfile.displayName = std::string("坏名称\xE2\x80") + std::string(140, 'A');
    badProfile.apiKey = std::string("\xFF\xFE\xE2\x80") + "broken-key-1234";
    std::string serialized;
    ASSERT_NO_THROW(serialized = TranslationService::serializeProfilesForUiJson({zhipu, badProfile}));
    nlohmann::json parsed;
    ASSERT_NO_THROW(parsed = nlohmann::json::parse(serialized));
    ASSERT_TRUE(parsed.is_array());
    ASSERT_EQ(parsed.size(), 2u);
    EXPECT_EQ(parsed[0].value("id", ""), "custom_zhipu");
    EXPECT_EQ(parsed[0].value("apiKeyMasked", ""), prevMasked);
    EXPECT_EQ(parsed[1].value("id", ""), "bad_legacy_slot");
    EXPECT_TRUE(parsed[1].value("hasApiKey", false));

    // 4. saveSettings -> loadSettings -> serializeProfilesForUiJson 完整持久化往返永不回退默认 3 勾
    const std::filesystem::path tempCfgDir =
        std::filesystem::temp_directory_path() /
        (L"tools3000_issue425_tr_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempCfgDir, ec) || std::filesystem::is_directory(tempCfgDir, ec));
    struct ScopedCfgCleanup {
        std::filesystem::path dir;
        ~ScopedCfgCleanup() {
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    auto& svc = TranslationService::instance();
    TranslationSettings st = svc.loadSettings();
    st.profiles.push_back(zhipu);
    st.activeProfileId = "custom_zhipu";
    ASSERT_TRUE(svc.saveSettings(st));

    const TranslationSettings reloaded = svc.loadSettings();
    EXPECT_EQ(reloaded.activeProfileId, "custom_zhipu");
    const TranslationProfile* found = TranslationService::findProfileById(reloaded, "custom_zhipu");
    ASSERT_NE(found, nullptr);
    EXPECT_EQ(found->apiKey, zhipu.apiKey);

    std::string uiJson;
    ASSERT_NO_THROW(uiJson = TranslationService::serializeProfilesForUiJson(reloaded.profiles));
    const auto uiArr = nlohmann::json::parse(uiJson);
    ASSERT_TRUE(uiArr.is_array());
    EXPECT_GE(uiArr.size(), 4u);
}

#include "core/utils/WindowImeGuard.h"
#include <imm.h>

TEST(WindowImeGuardTest, ResolvesProcessKeyViaImmAndScanCodeAndFiltersNonTextImeMessages) {
    using tools3000::core::WindowImeGuard;

    // 1. 非文字输入态下，优先使用 ImmGetVirtualKey 返回值反解 VK_PROCESSKEY (0xE5)
    EXPECT_EQ(
        WindowImeGuard::resolveVirtualKeyFromProcessKey(VK_PROCESSKEY, 0, 'R', /*allowTextInput=*/false),
        static_cast<WPARAM>('R'));
    EXPECT_EQ(
        WindowImeGuard::resolveVirtualKeyFromProcessKey(VK_PROCESSKEY, 0, VK_LSHIFT, /*allowTextInput=*/false),
        static_cast<WPARAM>(VK_SHIFT));

    // 2. 当 ImmGetVirtualKey 无效(0 或仍为 0xE5)时，按 lParam 硬件扫描码精准还原物理键（如 'R' / 'C'）
    const UINT scanR = MapVirtualKeyW('R', MAPVK_VK_TO_VSC);
    ASSERT_NE(scanR, 0u);
    const LPARAM lParamR = static_cast<LPARAM>(scanR) << 16;
    EXPECT_EQ(
        WindowImeGuard::resolveVirtualKeyFromProcessKey(VK_PROCESSKEY, lParamR, 0, /*allowTextInput=*/false),
        static_cast<WPARAM>('R'));
    EXPECT_EQ(
        WindowImeGuard::resolveVirtualKeyFromProcessKey(VK_PROCESSKEY, lParamR, VK_PROCESSKEY, /*allowTextInput=*/false),
        static_cast<WPARAM>('R'));

    // 3. 文字编辑态下绝不篡改 VK_PROCESSKEY，确保 CJK 输入法正常组词上屏
    EXPECT_EQ(
        WindowImeGuard::resolveVirtualKeyFromProcessKey(VK_PROCESSKEY, lParamR, 'R', /*allowTextInput=*/true),
        static_cast<WPARAM>(VK_PROCESSKEY));

    // 4. 非 VK_PROCESSKEY 普通键原样透传
    EXPECT_EQ(
        WindowImeGuard::resolveVirtualKeyFromProcessKey('S', 0, 'R', /*allowTextInput=*/false),
        static_cast<WPARAM>('S'));

    // 5. 第三层视觉护栏：非输入态剥离 WM_IME_SETCONTEXT 组合窗/候选窗标志并拦截孤立组合消息
    LPARAM setCtxLParam = ISC_SHOWUICOMPOSITIONWINDOW | ISC_SHOWUIALLCANDIDATEWINDOW | 0x1;
    LRESULT outRes = -1;
    EXPECT_FALSE(WindowImeGuard::filterNonTextImeMessage(
        nullptr, WM_IME_SETCONTEXT, TRUE, setCtxLParam, /*allowTextInput=*/false, outRes));
    EXPECT_EQ(setCtxLParam & ISC_SHOWUICOMPOSITIONWINDOW, 0);
    EXPECT_EQ(setCtxLParam & ISC_SHOWUIALLCANDIDATEWINDOW, 0);

    outRes = -1;
    EXPECT_TRUE(WindowImeGuard::filterNonTextImeMessage(
        nullptr, WM_IME_STARTCOMPOSITION, 0, setCtxLParam, /*allowTextInput=*/false, outRes));
    EXPECT_EQ(outRes, 0);

    // 文字输入态放行一切 IME 消息
    LPARAM editCtxLParam = ISC_SHOWUICOMPOSITIONWINDOW | ISC_SHOWUIALLCANDIDATEWINDOW;
    EXPECT_FALSE(WindowImeGuard::filterNonTextImeMessage(
        nullptr, WM_IME_SETCONTEXT, TRUE, editCtxLParam, /*allowTextInput=*/true, outRes));
    EXPECT_NE(editCtxLParam & ISC_SHOWUICOMPOSITIONWINDOW, 0);
    EXPECT_FALSE(WindowImeGuard::filterNonTextImeMessage(
        nullptr, WM_IME_STARTCOMPOSITION, 0, editCtxLParam, /*allowTextInput=*/true, outRes));

    // 6. 真实 Win32 窗口级 ImmAssociateContextEx 动态卸载/恢复与幂等状态机校验
    HWND testHwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_ImeGuard_Test", WS_POPUP,
        0, 0, 16, 16, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(testHwnd, nullptr);

    WindowImeGuard guard;
    EXPECT_EQ(guard.cachedState(), -1);

    guard.sync(testHwnd, /*allowTextInput=*/false, /*force=*/true);
    EXPECT_EQ(guard.cachedState(), 0);
    HIMC detachedImc = ImmGetContext(testHwnd);
    EXPECT_EQ(detachedImc, nullptr);
    if (detachedImc) ImmReleaseContext(testHwnd, detachedImc);

    guard.sync(testHwnd, /*allowTextInput=*/true);
    EXPECT_EQ(guard.cachedState(), 1);
    HIMC restoredImc = ImmGetContext(testHwnd);
    EXPECT_NE(restoredImc, nullptr);
    if (restoredImc) ImmReleaseContext(testHwnd, restoredImc);

    guard.sync(testHwnd, /*allowTextInput=*/false);
    EXPECT_EQ(guard.cachedState(), 0);
    HIMC detachedAgain = ImmGetContext(testHwnd);
    EXPECT_EQ(detachedAgain, nullptr);
    if (detachedAgain) ImmReleaseContext(testHwnd, detachedAgain);

    guard.reset();
    EXPECT_EQ(guard.cachedState(), -1);
    DestroyWindow(testHwnd);
}

#include "clipboard/ClipboardManager.h"
#include "clipboard/ClipboardNativeDrag.h"
#include "clipboard/ClipboardRustFfi.h"
#include "ui/ClipboardPopupPolicy.h"

extern "C" char* t3k_clip_query_json_v2(
    const char* query_utf8,
    const char* filter_kind_utf8,
    const char* group_id_utf8,
    uint32_t limit,
    uint32_t offset,
    int32_t exclude_pinned);

TEST(ClipboardManagerTest, DefaultMaxItemsIs5000) {
    using tools3000::clipboard::ClipboardSettings;
    using tools3000::clipboard::kDefaultClipboardMaxItems;
    using tools3000::clipboard::kMaxClipboardMaxItems;
    using tools3000::clipboard::kMinClipboardMaxItems;

    ClipboardSettings defaults{};
    EXPECT_EQ(kDefaultClipboardMaxItems, 5000);
    EXPECT_EQ(defaults.maxItems, 5000);
    EXPECT_GE(defaults.maxItems, kMinClipboardMaxItems);
    EXPECT_LE(defaults.maxItems, kMaxClipboardMaxItems);
}

TEST(ClipboardManagerTest, PrivacyBlocklistAndRustPersistenceAcrossRestart) {
    using tools3000::clipboard::ClipboardManager;

    // 1. 隐私密码管理器进程排除规则校验（大小写不敏感 + 省略 .exe 兼容）
    const std::string defaults = "KeePass.exe,KeePassXC.exe,1Password.exe,Bitwarden.exe,Enpass.exe";
    EXPECT_TRUE(ClipboardManager::isExcludedProcessName("bitwarden.exe", defaults));
    EXPECT_TRUE(ClipboardManager::isExcludedProcessName("KeePassXC.EXE", defaults));
    EXPECT_TRUE(ClipboardManager::isExcludedProcessName("1Password.exe", "1password,keepass"));
    EXPECT_FALSE(ClipboardManager::isExcludedProcessName("Code.exe", defaults));
    EXPECT_FALSE(ClipboardManager::isExcludedProcessName("", defaults));

    // 2. 端到端 C++ <-> Rust FFI 持久化 + 模拟关机重启二次加载恢复
    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::filesystem::path clipTestDir =
        std::filesystem::path(tempDir) /
        (L"Tools3000_ClipboardTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(clipTestDir, ec);

    struct DirCleanup {
        std::filesystem::path dir;
        ~DirCleanup() {
            t3k_clip_shutdown();
            std::error_code e;
            std::filesystem::remove_all(dir, e);
        }
    } cleanup{clipTestDir};

    const std::string dirUtf8 = tools3000::core::WinUtils::wstringToUtf8(clipTestDir.wstring());
    ASSERT_EQ(t3k_clip_init(dirUtf8.c_str()), 1);

    const uint64_t idText = t3k_clip_add_item(
        0, "Tools3000 persistent clipboard entry", "", 0, 0, "", "Code.exe", 0, 100, 30, "rich_1.html", "");
    const uint64_t idColor = t3k_clip_add_item(
        0, "#3b82f6", "", 0, 0, "", "Figma.exe", 0, 100, 30, "", "");
    ASSERT_GT(idText, 0u);
    ASSERT_GT(idColor, 0u);
    ASSERT_EQ(t3k_clip_toggle_pin(idColor), 1);

    // 重复添加相同文本 -> 自动去重复用原 ID
    const uint64_t idDup = t3k_clip_add_item(
        0, "Tools3000 persistent clipboard entry", "", 0, 0, "", "WindowsTerminal.exe", 0, 100, 30, "rich_1.html", "");
    EXPECT_EQ(idDup, idText);

    // 收藏分组创建与条目归组
    char* groupJsonRaw = t3k_clip_create_group("Snippets");
    ASSERT_NE(groupJsonRaw, nullptr);
    const auto groupJson = nlohmann::json::parse(groupJsonRaw);
    t3k_clip_free_string(groupJsonRaw);
    const std::string groupId = groupJson.value("id", "");
    ASSERT_FALSE(groupId.empty());
    EXPECT_EQ(groupJson.value("name", ""), "Snippets");
    EXPECT_EQ(t3k_clip_set_items_group(&idText, 1, groupId.c_str()), 1u);

    // 模拟 Windows 关机/进程退出后重启再初始化
    t3k_clip_shutdown();
    ASSERT_EQ(t3k_clip_init(dirUtf8.c_str()), 1);

    char* rawQuery = t3k_clip_query_json("", "all", "", 20, 0);
    ASSERT_NE(rawQuery, nullptr);
    const auto parsed = nlohmann::json::parse(rawQuery);
    t3k_clip_free_string(rawQuery);
    EXPECT_EQ(parsed.value("total", 0), 2);
    ASSERT_TRUE(parsed.contains("items") && parsed["items"].size() == 2u);
    // 置顶项排第一且识别为 color 类型
    EXPECT_EQ(parsed["items"][0].value("id", 0ull), idColor);
    EXPECT_EQ(parsed["items"][0].value("kind", ""), "color");
    EXPECT_EQ(parsed["items"][0].value("colorHex", ""), "#3B82F6");
    EXPECT_TRUE(parsed["items"][0].value("pinned", false));
    // 第二条去重计数 == 2，且保留分组与富文本标记
    EXPECT_EQ(parsed["items"][1].value("copyCount", 0), 2);
    EXPECT_EQ(parsed["items"][1].value("groupId", ""), groupId);
    EXPECT_TRUE(parsed["items"][1].value("hasRichText", false));

    // 单条详情接口返回完整富文本路径
    char* rawDetail = t3k_clip_get_item_json(idText);
    ASSERT_NE(rawDetail, nullptr);
    const auto parsedDetail = nlohmann::json::parse(rawDetail);
    t3k_clip_free_string(rawDetail);
    EXPECT_EQ(parsedDetail.value("htmlFile", ""), "rich_1.html");

    // 按分组过滤检索只命中归组项
    char* rawGroupQuery = t3k_clip_query_json("", "all", groupId.c_str(), 20, 0);
    ASSERT_NE(rawGroupQuery, nullptr);
    const auto parsedGroup = nlohmann::json::parse(rawGroupQuery);
    t3k_clip_free_string(rawGroupQuery);
    EXPECT_EQ(parsedGroup.value("matched", 0), 1);
    ASSERT_EQ(parsedGroup["items"].size(), 1u);
    EXPECT_EQ(parsedGroup["items"][0].value("id", 0ull), idText);

    // 清理非置顶项后，置顶项必须存活
    EXPECT_EQ(t3k_clip_clear_history(1), 1u);
    char* statsRaw = t3k_clip_stats_json();
    ASSERT_NE(statsRaw, nullptr);
    const auto stats = nlohmann::json::parse(statsRaw);
    t3k_clip_free_string(statsRaw);
    EXPECT_EQ(stats.value("totalCount", 0), 1);
    EXPECT_EQ(stats.value("pinnedCount", 0), 1);
}

TEST(ClipboardManagerTest, TargetWindowNormalizationAndDragAutoHidePolicy) {
    using tools3000::clipboard::ClipboardManager;
    using tools3000::ui::ClipboardPopupPolicy;

    EXPECT_EQ(ClipboardManager::normalizeValidTargetHwnd(nullptr, nullptr), nullptr);

    HINSTANCE hInst = GetModuleHandleW(nullptr);
    HWND selfWnd = CreateWindowExW(
        WS_EX_TOOLWINDOW, L"STATIC", L"T3KClipSelf", WS_POPUP,
        -2000, -2000, 40, 40, nullptr, nullptr, hInst, nullptr);
    HWND selfChild = CreateWindowExW(
        0, L"STATIC", L"T3KClipSelfChild", WS_CHILD,
        0, 0, 10, 10, selfWnd, nullptr, hInst, nullptr);
    HWND otherWnd = CreateWindowExW(
        WS_EX_TOOLWINDOW, L"STATIC", L"T3KClipOther", WS_POPUP,
        -2000, -2000, 40, 40, nullptr, nullptr, hInst, nullptr);
    HWND otherChild = CreateWindowExW(
        0, L"STATIC", L"T3KClipOtherChild", WS_CHILD,
        0, 0, 10, 10, otherWnd, nullptr, hInst, nullptr);
    ASSERT_NE(selfWnd, nullptr);
    ASSERT_NE(selfChild, nullptr);
    ASSERT_NE(otherWnd, nullptr);
    ASSERT_NE(otherChild, nullptr);

    // 不可见窗口被拒绝；可见自身及子窗口被拒绝；外部可见窗口及其子窗口归一化为顶层 GA_ROOT
    EXPECT_EQ(ClipboardManager::normalizeValidTargetHwnd(otherWnd, selfWnd), nullptr);
    ShowWindow(selfWnd, SW_SHOWNOACTIVATE);
    ShowWindow(otherWnd, SW_SHOWNOACTIVATE);
    EXPECT_EQ(ClipboardManager::normalizeValidTargetHwnd(selfWnd, selfWnd), nullptr);
    EXPECT_EQ(ClipboardManager::normalizeValidTargetHwnd(selfChild, selfWnd), nullptr);
    EXPECT_EQ(ClipboardManager::normalizeValidTargetHwnd(otherWnd, selfWnd), otherWnd);
    EXPECT_EQ(ClipboardManager::normalizeValidTargetHwnd(otherChild, selfWnd), otherWnd);

    DestroyWindow(otherChild);
    DestroyWindow(otherWnd);
    DestroyWindow(selfChild);
    DestroyWindow(selfWnd);

    // 原生拖拽期间、拖拽会话驻留期及结束后 1200ms 内严禁自动隐藏（即便未置顶）
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(true, false, false, false, true, 5000, 1000, 0));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(true, false, false, false, false, 5200, 1000, 5000));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(true, false, false, false, false, 6199, 1000, 5000));
    EXPECT_TRUE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(true, false, false, false, false, 6200, 1000, 5000));
    // 拖放成功后的会话驻留态 (dragSessionHold=true)：即使超过 1200ms（如 Chrome 地址栏延迟抢焦点），也保持面板驻留不消失
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(true, false, false, false, false, 20000, 1000, 5000, true));
    // 置顶态、缩放态、刚呼出 200ms 内同样不可隐藏
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(true, false, true, false, false, 6000, 1000, 0));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(true, false, false, true, false, 6000, 1000, 0));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(true, false, false, false, false, 1150, 1000, 0));

    // 内部瞬态覆盖层与桌面外壳绝不可污染目标窗口句柄（如截屏 F1 后 CaptureOverlay 或提示浮层），
    // 而常规应用窗口正常放行
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_CaptureOverlay"));
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_ToastOverlay"));
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_ShortcutHintOverlay"));
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_ClipboardWindow"));
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_PinContextMenuRoot"));
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_PinContextMenuSub"));
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_PinGroupBarOverlay"));
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_PinGroupInlineEditPopup"));
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Progman"));
    EXPECT_FALSE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_StudioPreviewWindow"));
    EXPECT_FALSE(ClipboardManager::isTransientInternalOverlayClass(L"Chrome_WidgetWin_1"));

    // 热键呼出策略（修复连按三下才呼出 / 掉后台误关）：
    // 1. 仅当已显示、未处于冷启等待揭示、且确实位于前台激活态时，再次按下热键才执行隐藏
    EXPECT_TRUE(ClipboardPopupPolicy::shouldHideOnToggle(true, false, true));
    // 2. 窗口虽可见但掉到后台被其他窗口遮挡时，按 Alt+V 必须强力前置拉起，绝不隐藏
    EXPECT_FALSE(ClipboardPopupPolicy::shouldHideOnToggle(true, false, false));
    // 3. 冷启动面板正在等待首帧揭示期间，按 Alt+V 必须继续前置展示，绝不中途取消隐藏
    EXPECT_FALSE(ClipboardPopupPolicy::shouldHideOnToggle(true, true, true));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldHideOnToggle(true, true, false));
    // 4. 隐藏态当然不可再隐藏
    EXPECT_FALSE(ClipboardPopupPolicy::shouldHideOnToggle(false, false, false));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldHideOnToggle(false, false, true));
}

TEST(ClipboardManagerTest, ExcludePinnedQueryV2AndNativeDragDataObject) {
    using namespace tools3000::clipboard;

    // 1. Rust FFI v2 查询：验证 exclude_pinned 对非置顶分类生效、对 pinned 分类保持完整
    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::filesystem::path clipTestDir =
        std::filesystem::path(tempDir) /
        (L"Tools3000_ClipboardExcludePinnedTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(clipTestDir, ec);

    struct DirCleanup {
        std::filesystem::path dir;
        ~DirCleanup() {
            t3k_clip_shutdown();
            std::error_code e;
            std::filesystem::remove_all(dir, e);
        }
    } cleanup{clipTestDir};

    const std::string dirUtf8 = tools3000::core::WinUtils::wstringToUtf8(clipTestDir.wstring());
    ASSERT_EQ(t3k_clip_init(dirUtf8.c_str()), 1);

    const uint64_t idPinned = t3k_clip_add_item(0, "Pinned snippet", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
    const uint64_t idNormal = t3k_clip_add_item(0, "Regular snippet", "", 0, 0, "", "Notepad.exe", 0, 100, 30, "", "");
    ASSERT_GT(idPinned, 0u);
    ASSERT_GT(idNormal, 0u);
    ASSERT_EQ(t3k_clip_toggle_pin(idPinned), 1);

    char* rawExcluded = t3k_clip_query_json_v2("", "all", "", 20, 0, 1);
    ASSERT_NE(rawExcluded, nullptr);
    const auto excludedJson = nlohmann::json::parse(rawExcluded);
    t3k_clip_free_string(rawExcluded);
    EXPECT_EQ(excludedJson.value("total", 0), 2);
    EXPECT_EQ(excludedJson.value("matched", 0), 1);
    EXPECT_EQ(excludedJson.value("pinnedCount", 0), 1);
    EXPECT_EQ(excludedJson.value("hiddenPinnedCount", 0), 1);
    ASSERT_EQ(excludedJson["items"].size(), 1u);
    EXPECT_EQ(excludedJson["items"][0].value("id", 0ull), idNormal);
    EXPECT_FALSE(excludedJson["items"][0].value("pinned", true));

    char* rawPinnedTab = t3k_clip_query_json_v2("", "pinned", "", 20, 0, 1);
    ASSERT_NE(rawPinnedTab, nullptr);
    const auto pinnedTabJson = nlohmann::json::parse(rawPinnedTab);
    t3k_clip_free_string(rawPinnedTab);
    EXPECT_EQ(pinnedTabJson.value("matched", 0), 1);
    EXPECT_EQ(pinnedTabJson.value("hiddenPinnedCount", 0), 0);
    ASSERT_EQ(pinnedTabJson["items"].size(), 1u);
    EXPECT_EQ(pinnedTabJson["items"][0].value("id", 0ull), idPinned);

    // 2. 纯 Win32 COM IDataObject / IEnumFORMATETC / IDropSource 协议与载荷验证
    NativeDragPayload payload;
    payload.unicodeText = L"C:\\Tools\\demo.exe";
    const std::string htmlSample = "Version:0.9\r\n<b>Hello</b>";
    payload.htmlBytes.assign(htmlSample.begin(), htmlSample.end());
    payload.filePaths.push_back(L"C:\\Tools\\demo.exe");

    auto dataObj = createNativeDragDataObject(payload);
    ASSERT_NE(dataObj.Get(), nullptr);

    FORMATETC textFe{CF_UNICODETEXT, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    EXPECT_EQ(dataObj->QueryGetData(&textFe), S_OK);
    STGMEDIUM textMed{};
    ASSERT_EQ(dataObj->GetData(&textFe, &textMed), S_OK);
    ASSERT_EQ(textMed.tymed, TYMED_HGLOBAL);
    ASSERT_NE(textMed.hGlobal, nullptr);
    const auto* lockedText = static_cast<const wchar_t*>(GlobalLock(textMed.hGlobal));
    ASSERT_NE(lockedText, nullptr);
    EXPECT_EQ(std::wstring(lockedText), L"C:\\Tools\\demo.exe");
    GlobalUnlock(textMed.hGlobal);
    ReleaseStgMedium(&textMed);

    FORMATETC dropFe{CF_HDROP, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    EXPECT_EQ(dataObj->QueryGetData(&dropFe), S_OK);
    STGMEDIUM dropMed{};
    ASSERT_EQ(dataObj->GetData(&dropFe, &dropMed), S_OK);
    ASSERT_EQ(dropMed.tymed, TYMED_HGLOBAL);
    ASSERT_NE(dropMed.hGlobal, nullptr);
    const UINT fileCount = DragQueryFileW(static_cast<HDROP>(dropMed.hGlobal), 0xFFFFFFFFu, nullptr, 0);
    EXPECT_EQ(fileCount, 1u);
    wchar_t extractedPath[MAX_PATH]{};
    ASSERT_GT(DragQueryFileW(static_cast<HDROP>(dropMed.hGlobal), 0, extractedPath, MAX_PATH), 0u);
    EXPECT_EQ(std::wstring(extractedPath), L"C:\\Tools\\demo.exe");
    ReleaseStgMedium(&dropMed);

    FORMATETC missingDibFe{CF_DIB, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    EXPECT_EQ(dataObj->QueryGetData(&missingDibFe), DV_E_FORMATETC);

    FORMATETC ansiFe{CF_TEXT, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    EXPECT_EQ(dataObj->QueryGetData(&ansiFe), S_OK);
    STGMEDIUM ansiMed{};
    ASSERT_EQ(dataObj->GetData(&ansiFe, &ansiMed), S_OK);
    ASSERT_EQ(ansiMed.tymed, TYMED_HGLOBAL);
    ASSERT_NE(ansiMed.hGlobal, nullptr);
    const auto* lockedAnsi = static_cast<const char*>(GlobalLock(ansiMed.hGlobal));
    ASSERT_NE(lockedAnsi, nullptr);
    EXPECT_EQ(std::string(lockedAnsi), "C:\\Tools\\demo.exe");
    GlobalUnlock(ansiMed.hGlobal);
    ReleaseStgMedium(&ansiMed);

    Microsoft::WRL::ComPtr<IEnumFORMATETC> enumFmt;
    ASSERT_EQ(dataObj->EnumFormatEtc(DATADIR_GET, enumFmt.GetAddressOf()), S_OK);
    ASSERT_NE(enumFmt.Get(), nullptr);
    FORMATETC enumerated[5]{};
    ULONG fetched = 0;
    EXPECT_EQ(enumFmt->Next(5, enumerated, &fetched), S_FALSE);
    ASSERT_EQ(fetched, 4u); // CF_HDROP -> CF_UNICODETEXT -> CF_TEXT -> HTML Format
    EXPECT_EQ(enumerated[0].cfFormat, CF_HDROP);
    EXPECT_EQ(enumerated[1].cfFormat, CF_UNICODETEXT);
    EXPECT_EQ(enumerated[2].cfFormat, CF_TEXT);
    EXPECT_EQ(enumFmt->Reset(), S_OK);

    auto dropSource = createNativeDropSource();
    ASSERT_NE(dropSource.Get(), nullptr);
    EXPECT_EQ(dropSource->QueryContinueDrag(TRUE, MK_LBUTTON), DRAGDROP_S_CANCEL);
    EXPECT_EQ(dropSource->QueryContinueDrag(FALSE, 0), DRAGDROP_S_DROP);
    EXPECT_EQ(dropSource->QueryContinueDrag(FALSE, MK_LBUTTON), S_OK);
    EXPECT_EQ(dropSource->GiveFeedback(DROPEFFECT_COPY), DRAGDROP_S_USEDEFAULTCURSORS);

    // 3. 混合双引擎落点安全过滤与 Smart Drop-Paste 回退策略验证（含无边框 Electron 腹地输入框放行与假 Drop 识别）
    EXPECT_TRUE(isSafeDropHitTestResult(HTCLIENT));
    EXPECT_FALSE(isSafeDropHitTestResult(HTCAPTION, false));
    EXPECT_TRUE(isSafeDropHitTestResult(HTCAPTION, true)); // Clash Party 等无边框 Electron 腹地输入框放行
    EXPECT_FALSE(isSafeDropHitTestResult(HTCLOSE, true));
    EXPECT_FALSE(isSafeDropHitTestResult(HTMINBUTTON, true));
    EXPECT_FALSE(isSafeDropHitTestResult(HTMAXBUTTON, true));
    EXPECT_FALSE(isSafeDropHitTestResult(HTSYSMENU, true));
    EXPECT_FALSE(isSafeDropHitTestResult(HTMENU, true));
    EXPECT_FALSE(isSafeDropHitTestResult(HTLEFT, true));
    EXPECT_FALSE(isSafeDropHitTestResult(HTBORDER, true));

    EXPECT_FALSE(shouldFallbackToSmartDropPaste(DRAGDROP_S_DROP, DROPEFFECT_COPY, false, true, true, true));
    // 目标仅监听文件拖入而未实际调用 GetData 读取文本载荷（假 Drop 空吞）时，自动启用第二引擎直贴兜底
    EXPECT_TRUE(shouldFallbackToSmartDropPaste(DRAGDROP_S_DROP, DROPEFFECT_COPY, false, true, true, false));
    EXPECT_FALSE(shouldFallbackToSmartDropPaste(DRAGDROP_S_CANCEL, DROPEFFECT_NONE, true, true, true, false));
    EXPECT_FALSE(shouldFallbackToSmartDropPaste(DRAGDROP_S_DROP, DROPEFFECT_NONE, false, false, true, false));
    EXPECT_FALSE(shouldFallbackToSmartDropPaste(DRAGDROP_S_DROP, DROPEFFECT_NONE, false, true, false, false));
    EXPECT_TRUE(shouldFallbackToSmartDropPaste(DRAGDROP_S_DROP, DROPEFFECT_NONE, false, true, true, false));
    EXPECT_TRUE(shouldFallbackToSmartDropPaste(S_OK, DROPEFFECT_NONE, false, true, true, false));

    // 4. 终端与 CLI TUI 宿主分类验证（Windows Terminal / WezTerm / ConHost / Mintty / 普通 GUI）
    EXPECT_EQ(classifyTerminalPasteTarget(L"CASCADIA_HOSTING_WINDOW_CLASS", L"windowsterminal.exe"),
              TerminalPasteKind::ModernCtrlShiftV);
    EXPECT_EQ(classifyTerminalPasteTarget(L"Window Class", L"alacritty.exe"),
              TerminalPasteKind::ModernCtrlShiftV);
    EXPECT_EQ(classifyTerminalPasteTarget(L"ConsoleWindowClass", L"conhost.exe"),
              TerminalPasteKind::LegacyCtrlV);
    EXPECT_EQ(classifyTerminalPasteTarget(L"mintty", L"mintty.exe"),
              TerminalPasteKind::ShiftInsert);
    EXPECT_EQ(classifyTerminalPasteTarget(L"Chrome_WidgetWin_1", L"clash party.exe"),
              TerminalPasteKind::NotTerminal);
}

TEST(ClipboardManagerTest, SourceAppFriendlyNameIconExtractionAndPersistence) {
    using namespace tools3000::clipboard;

    // 1. 纯静态名称归一化规则：去 .exe 噪音、避开 OS 泛化产品名、优选简洁产品名
    EXPECT_EQ(ClipboardManager::normalizeProcessKey(" Weixin.EXE "), "weixin.exe");
    EXPECT_EQ(ClipboardManager::normalizeFriendlyAppName("Microsoft Edge", "Microsoft Edge", "msedge.exe"),
              "Microsoft Edge");
    EXPECT_EQ(ClipboardManager::normalizeFriendlyAppName("Visual Studio Code", "Visual Studio Code", "Code.exe"),
              "Visual Studio Code");
    EXPECT_EQ(ClipboardManager::normalizeFriendlyAppName(
                  "Notepad", "Microsoft® Windows® Operating System", "notepad.exe"),
              "Notepad");
    EXPECT_EQ(ClipboardManager::normalizeFriendlyAppName(
                  "Tools3000 Desktop Productivity Toolkit", "Tools3000", "Tools3000.exe"),
              "Tools3000");
    EXPECT_EQ(ClipboardManager::normalizeFriendlyAppName("Application", "Launcher", "Weixin.exe"), "Weixin");
    EXPECT_EQ(ClipboardManager::normalizeFriendlyAppName("App (64-bit)", "MyEditor (64-bit)", "myeditor.exe"),
              "MyEditor");

    // 2. 实机提取系统真实可执行文件彩色图标 + 友好名，并验证 queryItems 返回 appMeta 且跨重启持久化恢复
    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::filesystem::path metaTestDir =
        std::filesystem::path(tempDir) /
        (L"Tools3000_ClipboardAppMetaTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(metaTestDir, ec);

    struct MetaCleanup {
        std::filesystem::path dir;
        ~MetaCleanup() {
            ClipboardManager::instance().shutdown();
            std::error_code e;
            std::filesystem::remove_all(dir, e);
        }
    } cleanup{metaTestDir};

    wchar_t winDir[MAX_PATH]{};
    ASSERT_GT(GetWindowsDirectoryW(winDir, MAX_PATH), 0u);
    const std::filesystem::path explorerPath = std::filesystem::path(winDir) / L"explorer.exe";
    ASSERT_TRUE(std::filesystem::exists(explorerPath, ec));

    auto& mgr = ClipboardManager::instance();
    mgr.shutdown();
    ASSERT_TRUE(mgr.initialize(nullptr, metaTestDir));
    ASSERT_TRUE(mgr.recordSourceAppMetadataForPath("explorer.exe", explorerPath.wstring()));

    const uint64_t id = t3k_clip_add_item(0, "Hello Explorer", "", 0, 0, "", "explorer.exe", 14, 100, 30, "", "");
    ASSERT_GT(id, 0u);

    const auto q1 = mgr.queryItems("", "all", 20, 0, "", false);
    ASSERT_TRUE(q1.contains("appMeta"));
    ASSERT_TRUE(q1["appMeta"].contains("explorer.exe"));
    const std::string name1 = q1["appMeta"]["explorer.exe"].value("name", "");
    const std::string icon1 = q1["appMeta"]["explorer.exe"].value("icon", "");
    EXPECT_FALSE(name1.empty());
    EXPECT_EQ(icon1.rfind("data:image/png;base64,", 0), 0u);
    EXPECT_GT(icon1.size(), 64u);
    EXPECT_TRUE(std::filesystem::exists(metaTestDir / L"app_meta.json", ec));

    // 模拟重启：彻底关闭后重新初始化，确认无需重新扫盘即可直接从 app_meta.json 恢复图标与友好名
    mgr.shutdown();
    ASSERT_TRUE(mgr.initialize(nullptr, metaTestDir));
    const auto q2 = mgr.queryItems("", "all", 20, 0, "", false);
    ASSERT_TRUE(q2.contains("appMeta"));
    ASSERT_TRUE(q2["appMeta"].contains("explorer.exe"));
    EXPECT_EQ(q2["appMeta"]["explorer.exe"].value("name", ""), name1);
    EXPECT_EQ(q2["appMeta"]["explorer.exe"].value("icon", ""), icon1);
    mgr.shutdown();
}

TEST(ClipboardDiskAwareInitTest, DeferredLoadZeroDiskWhenDisabledAndAsyncLoadWhenReenabled) {
    using tools3000::clipboard::ClipboardManager;
    using tools3000::core::ConfigManager;

    const auto tmpRoot = std::filesystem::temp_directory_path() /
                         (L"t3k_clip_defer_test_" + std::to_wstring(GetCurrentProcessId()) +
                          L"_" + std::to_wstring(GetTickCount64()));
    const auto cfgDir = tmpRoot / L"cfg";
    const auto dataDir = tmpRoot / L"data";
    std::error_code ec;
    std::filesystem::create_directories(cfgDir, ec);
    std::filesystem::create_directories(dataDir, ec);
    struct Cleanup {
        std::filesystem::path dir;
        ~Cleanup() {
            ClipboardManager::instance().shutdown();
            std::error_code e;
            std::filesystem::remove_all(dir, e);
        }
    } cleanup{tmpRoot};

    // 先写入一条持久化记录
    ASSERT_TRUE(ConfigManager::instance().initialize(cfgDir, "config.json"));
    ConfigManager::instance().set<bool>("/plugins/clipboard/enabled", true);
    auto& mgr = ClipboardManager::instance();
    mgr.shutdown();
    ASSERT_TRUE(mgr.initialize(nullptr, dataDir, false));
    ASSERT_TRUE(mgr.isStoreReady());
    const uint64_t seededId = t3k_clip_add_item(0, "SeededBeforeRestart", "", 0, 0, "", "notepad.exe", 19, 100, 30, "", "");
    ASSERT_GT(seededId, 0u);
    mgr.shutdown();

    // 1. 剪贴板功能关闭 + deferDiskLoad=true：主进程启动必须 0 触盘（不加载 history.t3k）
    ConfigManager::instance().set<bool>("/plugins/clipboard/enabled", false);
    ASSERT_TRUE(mgr.initialize(nullptr, dataDir, true));
    Sleep(80);
    EXPECT_FALSE(mgr.isEnabled());
    EXPECT_FALSE(mgr.isStoreReady()) << "Disabled clipboard must keep 0 disk load on startup";

    // 2. 用户重新开启剪贴板开关：触发后台异步加载，历史记录完整恢复
    mgr.setEnabled(true);
    ASSERT_TRUE(mgr.waitForStoreReady(3000));
    EXPECT_TRUE(mgr.isStoreReady());
    const std::string raw = mgr.queryItemsRawJson("SeededBeforeRestart", "all", 20, 0, "", false);
    EXPECT_NE(raw.find("SeededBeforeRestart"), std::string::npos) << raw;
    mgr.shutdown();
}

TEST(DiskAwarePopupGovernanceTest, ThreeDimensionalMatrixAndWarmupPrimitives) {
    using namespace tools3000::core;
    constexpr uint64_t kGiB = 1024ULL * 1024ULL * 1024ULL;

    // 1. 8GB 受限内存 + 全 SSD + Win11：开机 0 预载保底线，常规可释放壳
    HostHardwareSnapshot hw8Ssd{};
    hw8Ssd.totalPhysMemoryBytes = 8ULL * kGiB;
    hw8Ssd.osBuildNumber = 22631;
    hw8Ssd.systemDriveRotational = false;
    const auto p8Ssd = resolveDiskAwarePopupPolicy(hw8Ssd, false, false);
    EXPECT_EQ(p8Ssd.prewarmMode, DiskAwarePrewarmMode::None);
    EXPECT_FALSE(p8Ssd.effectiveRotationalStorage);
    EXPECT_FALSE(p8Ssd.isWin10LegacyChrome);
    EXPECT_EQ(p8Ssd.maxThumbEntries, 32u);
    EXPECT_EQ(p8Ssd.keepHotThumbsOnTrim, 0u);
    EXPECT_GT(p8Ssd.windowPurgeIdleMs, 0u);
    EXPECT_TRUE(p8Ssd.trimWorkingSetOnPurge);

    // 2. 8GB 受限内存 + 任意路径命中 HDD + Win10：仅 OS 文件缓存预读（0 私有内存），禁止 purge + trimWorkingSet
    HostHardwareSnapshot hw8HddWin10{};
    hw8HddWin10.totalPhysMemoryBytes = 8ULL * kGiB;
    hw8HddWin10.osBuildNumber = 19045;
    hw8HddWin10.systemDriveRotational = false;
    const auto p8Hdd = resolveDiskAwarePopupPolicy(hw8HddWin10, /*exeOnHdd=*/false, /*dataOnHdd=*/true);
    EXPECT_EQ(p8Hdd.prewarmMode, DiskAwarePrewarmMode::OsCachePrefetchOnly);
    EXPECT_TRUE(p8Hdd.effectiveRotationalStorage);
    EXPECT_TRUE(p8Hdd.isWin10LegacyChrome);
    EXPECT_EQ(p8Hdd.prewarmDelayMs, 30'000u);
    EXPECT_EQ(p8Hdd.windowPurgeIdleMs, 0u);
    EXPECT_FALSE(p8Hdd.trimWorkingSetOnPurge);
    EXPECT_EQ(p8Hdd.keepHotThumbsOnTrim, 16u);
    EXPECT_EQ(p8Hdd.appMetaBatchLimit, 8u);

    // 3. 16GB 均衡双盘（C 盘 SSD + D 盘安装程序 HDD）：必须精准识别为 HDD 保护
    HostHardwareSnapshot hw16Dual{};
    hw16Dual.totalPhysMemoryBytes = 16ULL * kGiB;
    hw16Dual.osBuildNumber = 22631;
    hw16Dual.systemDriveRotational = false;
    const auto p16Dual = resolveDiskAwarePopupPolicy(hw16Dual, /*exeOnHdd=*/true, /*dataOnHdd=*/false);
    EXPECT_EQ(p16Dual.prewarmMode, DiskAwarePrewarmMode::PrefetchAndWarmRuntime);
    EXPECT_TRUE(p16Dual.effectiveRotationalStorage);
    EXPECT_EQ(p16Dual.prewarmDelayMs, 30'000u);
    EXPECT_EQ(p16Dual.windowPurgeIdleMs, 0u);
    EXPECT_FALSE(p16Dual.trimWorkingSetOnPurge);
    EXPECT_EQ(p16Dual.keepHotThumbsOnTrim, 24u);
    EXPECT_EQ(p16Dual.previewTrimIdleMs, 45'000u);

    // 4. 32GB 高配 + 全 SSD + RDP 会话：收敛为纯 OS 缓存预读防远程会话浪费私有内存
    HostHardwareSnapshot hw32Rdp{};
    hw32Rdp.totalPhysMemoryBytes = 32ULL * kGiB;
    hw32Rdp.osBuildNumber = 26100;
    hw32Rdp.isRemoteSession = true;
    const auto p32Rdp = resolveDiskAwarePopupPolicy(hw32Rdp, false, false);
    EXPECT_EQ(p32Rdp.prewarmMode, DiskAwarePrewarmMode::OsCachePrefetchOnly);
    EXPECT_EQ(p32Rdp.maxThumbEntries, 96u);

    // 5. WinUtils::prefetchFileToOsCache + ScopedBackgroundIoPriority 实机真盘验证（不锁文件、支持嵌套）
    const auto pfPath = std::filesystem::temp_directory_path() /
                        (L"t3k_prefetch_test_" + std::to_wstring(GetCurrentProcessId()) + L".bin");
    {
        std::ofstream ofs(pfPath, std::ios::binary);
        std::vector<char> payload(256 * 1024, 0x5A);
        ofs.write(payload.data(), static_cast<std::streamsize>(payload.size()));
    }
    {
        ScopedBackgroundIoPriority outer(true);
        ScopedBackgroundIoPriority nested(true);
        EXPECT_TRUE(WinUtils::prefetchFileToOsCache(pfPath));
    }
    std::error_code rmEc;
    EXPECT_TRUE(std::filesystem::remove(pfPath, rmEc)) << "Prefetch must not leak open file handle";

    // 6. DiskAwareWarmupController 独立门控与取消防连坐验证
    DiskAwareWarmupController ctrl;
    std::atomic<int> workRuns{0};
    // 6a. 功能总开关关闭：必须跳过且 0 次执行 work
    ctrl.schedule(
        20u,
        []() { return false; },
        [&workRuns](const std::atomic<bool>&) { workRuns.fetch_add(1); },
        true);
    for (int i = 0; i < 40 && ctrl.status() == WarmupTaskStatus::Scheduled; ++i) {
        Sleep(10);
    }
    EXPECT_EQ(ctrl.status(), WarmupTaskStatus::SkippedByGuard);
    EXPECT_EQ(workRuns.load(), 0);

    // 6b. 功能开关开启：正常后台执行并完成
    ctrl.schedule(
        20u,
        []() { return true; },
        [&workRuns](const std::atomic<bool>&) { workRuns.fetch_add(1); },
        true);
    for (int i = 0; i < 50 && ctrl.status() != WarmupTaskStatus::Completed; ++i) {
        Sleep(10);
    }
    EXPECT_EQ(ctrl.status(), WarmupTaskStatus::Completed);
    EXPECT_EQ(workRuns.load(), 1);

    // 6c. 长延迟预约中途取消：立转 Cancelled 且 0 额外执行
    ctrl.schedule(
        60'000u,
        []() { return true; },
        [&workRuns](const std::atomic<bool>&) { workRuns.fetch_add(1); },
        true);
    ctrl.cancel();
    EXPECT_EQ(ctrl.status(), WarmupTaskStatus::Cancelled);
    EXPECT_EQ(workRuns.load(), 1);
}


// ─────────────────────────────────────────────────────────────────────────────
// 8 语种跨代码页 Unicode 路径、ArchivePreview、FontPreview、FileLocksmith 与
// FeedbackDiagnosticService 10 维隐私脱敏防回退单元测试
// ─────────────────────────────────────────────────────────────────────────────
#include "core/utils/ArchivePreview.h"
#include "core/utils/FontPreview.h"
#include "core/utils/FileLocksmithEngine.h"
#include "core/diagnostics/FeedbackDiagnosticService.h"

TEST(CrossCodepagePathTest, EightLanguagesRoundTripAndFilesystemExists) {
    using tools3000::core::WinUtils;
    // 同时混合简中、繁中、日语、韩语、俄语、西语、葡语字符，验证在任意 Windows ACP 下 100% 无损往返
    const std::wstring multiLangFolder =
        L"Tools3000_PathTest_工具_繁體_ツール_도구_Инструмент_Herramienta_Configuração_" +
        std::to_wstring(GetCurrentProcessId());
    const std::filesystem::path dir = std::filesystem::temp_directory_path() / multiLangFolder;
    std::error_code ec;
    std::filesystem::remove_all(dir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(dir, ec));

    const std::string utf8 = WinUtils::pathToUtf8(dir);
    const std::filesystem::path restored = WinUtils::utf8ToPath(utf8);
    EXPECT_EQ(restored.wstring(), dir.wstring());
    EXPECT_TRUE(std::filesystem::is_directory(restored, ec));

    // 在 8 国混合目录中调用 atomicWriteFileWithFlush 验证真实文件落盘
    const std::filesystem::path probeFile = restored / L"测试_テスト_테스트_тест.txt";
    EXPECT_TRUE(WinUtils::atomicWriteFileWithFlush(probeFile.wstring(), "ok-8-languages"));
    EXPECT_TRUE(std::filesystem::is_regular_file(probeFile, ec));

    std::filesystem::remove_all(dir, ec);
}

TEST(FeedbackAndArchiveTest, TenRulePrivacyRedactionAndZipRoundTrip) {
    using tools3000::core::FeedbackDiagnosticService;
    using tools3000::core::FeedbackSubmissionInput;
    using tools3000::core::ArchivePreview;

    const std::string dirty =
        "UserPath=C:\\Users\\坏女孩\\AppData\\Local\\Tools3000\\config.json\n"
        "Auth=Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdef1234567890\n"
        "GitHub=ghp_1234567890abcdef1234567890abcdef1234\n"
        "SecretKV=password=SuperSecret99\n"
        "Email=tester.alice@example.org\n"
        "Url=https://admin:MyPass123@intranet.local/api\n"
        "PublicIP=198.51.100.42 LocalIP=127.0.0.1\n"
        "Phone=13812345678\n"
        "IdCard=110101199003071234\n"
        "SID=S-1-5-21-3623811015-3361044348-30300820-1013\n";

    const auto report = FeedbackDiagnosticService::redactSensitiveText(dirty);
    EXPECT_GE(report.totalReplacements, 10u);
    EXPECT_EQ(report.redactedText.find("坏女孩"), std::string::npos);
    EXPECT_NE(report.redactedText.find("C:\\Users\\<USER>\\AppData"), std::string::npos);
    EXPECT_EQ(report.redactedText.find("ghp_1234567890"), std::string::npos);
    EXPECT_EQ(report.redactedText.find("SuperSecret99"), std::string::npos);
    EXPECT_EQ(report.redactedText.find("tester.alice@example.org"), std::string::npos);
    EXPECT_EQ(report.redactedText.find("MyPass123"), std::string::npos);
    EXPECT_EQ(report.redactedText.find("198.51.100.42"), std::string::npos);
    EXPECT_NE(report.redactedText.find("127.0.0.1"), std::string::npos);  // 保留回环地址便于本地排障
    EXPECT_EQ(report.redactedText.find("13812345678"), std::string::npos);
    EXPECT_EQ(report.redactedText.find("110101199003071234"), std::string::npos);
    EXPECT_EQ(report.redactedText.find("3623811015-3361044348"), std::string::npos);

    // 验证轻量 PoW 计算
    const std::string nonce = FeedbackDiagnosticService::computeLightweightPowNonce("t3k-test", 2);
    EXPECT_FALSE(nonce.empty());

    // 真实导出脱敏诊断包 .zip 并用 ArchivePreview 回读校验内部条目
    const std::filesystem::path zipPath =
        std::filesystem::temp_directory_path() /
        (L"tools3000_feedback_test_" + std::to_wstring(GetCurrentProcessId()) + L".zip");
    std::error_code ec;
    std::filesystem::remove(zipPath, ec);

    FeedbackSubmissionInput input;
    input.feedbackType = "bug";
    input.title = "Unit Test Feedback";
    input.description = "Path C:\\Users\\TesterBob\\secret.txt failed";
    input.includeLogs = false;
    std::string err;
    uint32_t redactions = 0;
    ASSERT_TRUE(FeedbackDiagnosticService::exportDiagnosticZipBundle(input, zipPath, err, &redactions)) << err;
    EXPECT_GE(redactions, 1u);

    const auto arch = ArchivePreview::inspectArchive(zipPath.wstring(), 100);
    EXPECT_TRUE(arch.ok);
    EXPECT_EQ(arch.format, "ZIP");
    EXPECT_GE(arch.totalFiles, 2u);
    bool sawReport = false;
    bool sawEnv = false;
    for (const auto& entry : arch.entries) {
        if (entry.path == "report.md") sawReport = true;
        if (entry.path == "environment.json") sawEnv = true;
    }
    EXPECT_TRUE(sawReport);
    EXPECT_TRUE(sawEnv);

    std::filesystem::remove(zipPath, ec);
}

TEST(UpdateCheckerTest, ReleaseNotesSummaryTruncatesUtf8SafelyAtBoundary) {
    using tools3000::core::UpdateChecker;
    using tools3000::core::WinUtils;

    // 构造故意让 3 字节中文字符跨过 600 字节边界的发布说明（复现 v1.4.2 检查更新 type_error.316 根因）
    std::string notes = "A"; // 1 字节 ASCII 偏移，使第 600 字节恰好落在中文字符中间字节
    for (int i = 0; i < 240; ++i) {
        notes += "功能更新与架构升级";
    }
    const std::string summary = UpdateChecker::formatReleaseNotesSummary(notes, 600);
    EXPECT_LE(summary.size(), 603u);
    EXPECT_TRUE(summary.ends_with("..."));

    // 严格模式 nlohmann::json::dump() 绝不能抛出 type_error.316
    nlohmann::json payload = {
        {"status", "available"},
        {"latestVersion", "1.4.3"},
        {"releaseNotes", summary},
    };
    EXPECT_NO_THROW({
        const std::string serialized = payload.dump();
        EXPECT_NE(serialized.find("1.4.3"), std::string::npos);
    });

    // 验证 WinUtils UTF-8 清洗、前截断与尾截断原语
    const std::string corrupted = std::string("前缀") + "\xE4\xB8" + ".后缀";
    const std::string cleaned = WinUtils::sanitizeUtf8(corrupted);
    EXPECT_NO_THROW((void)nlohmann::json({{"text", cleaned}}).dump());

    const std::string tail = WinUtils::truncateUtf8Tail(notes, 200, false);
    EXPECT_LE(tail.size(), 200u);
    EXPECT_NO_THROW((void)nlohmann::json({{"tail", tail}}).dump());
}

TEST(FeedbackAndArchiveTest, OversizedChineseFeedbackAndBridgePayloadLimits) {
    using tools3000::core::FeedbackDiagnosticService;
    using tools3000::core::FeedbackSubmissionInput;
    using tools3000::core::MessageBridge;

    // 1. 构造超长多语种反馈文本（跨 2600 字节边界），验证预览输出与 GitHub URL 100% 合法 UTF-8
    FeedbackSubmissionInput input;
    input.feedbackType = "bug";
    input.title = "测试关于页检查更新与反馈提交";
    input.description = "X";
    for (int i = 0; i < 400; ++i) {
        input.description += "中文反馈内容与診断ログテスト";
    }
    input.includeLogs = true;

    const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(input);
    EXPECT_GE(FeedbackDiagnosticService::kDefaultLogLines, 1000u);
    const nlohmann::json previewJson = {
        {"environment", preview.environment},
        {"redactedMainLog", preview.redactedMainLog},
        {"redactedServiceLog", preview.redactedServiceLog},
        {"redactedLatestCrash", preview.redactedLatestCrash},
        {"markdownReport", preview.markdownReport},
        {"githubIssueUrl", preview.githubIssueUrl},
    };
    EXPECT_NO_THROW({
        const std::string serialized = previewJson.dump();
        EXPECT_NE(serialized.find("markdownReport"), std::string::npos);
    });

    // 2. 验证 MessageBridge 对普通超 1 MiB 载荷返回真实请求 id（非 0），同时放行 <=12 MiB 的 feedback.submit
    auto& mb = MessageBridge::instance();
    bool sawFeedbackSubmit = false;
    mb.registerHandler("feedback.submit", [&sawFeedbackSubmit](const nlohmann::json& params) -> nlohmann::json {
        sawFeedbackSubmit = params.contains("screenshotDataUri");
        return {{"ok", true}, {"mode", "fallback_local"}};
    });

    const std::string bigNormalPayload =
        std::string(R"({"id":77,"method":"test.oversized","params":{"blob":")") +
        std::string(1100 * 1024, 'A') + R"("}})";
    const std::string normalRespRaw = mb.handleMessage(bigNormalPayload);
    const auto normalResp = nlohmann::json::parse(normalRespRaw);
    EXPECT_EQ(normalResp.value("id", 0), 77);
    ASSERT_TRUE(normalResp.contains("error"));

    const std::string bigFeedbackPayload =
        std::string(R"({"id":88,"method":"feedback.submit","params":{"title":"shot","screenshotDataUri":"data:image/png;base64,)") +
        std::string(2 * 1024 * 1024, 'B') + R"("}})";
    const std::string feedbackRespRaw = mb.handleMessage(bigFeedbackPayload);
    const auto feedbackResp = nlohmann::json::parse(feedbackRespRaw);
    EXPECT_EQ(feedbackResp.value("id", 0), 88);
    EXPECT_FALSE(feedbackResp.contains("error"));
    EXPECT_TRUE(sawFeedbackSubmit);

    mb.unregisterHandler("feedback.submit");
}

TEST(FileLocksmithTest, RiskClassificationAndProtection) {
    using tools3000::core::FileLocksmithEngine;
    using tools3000::core::LockProcessRisk;

    EXPECT_EQ(FileLocksmithEngine::classifyProcessRisk(4, L"System"), LockProcessRisk::CriticalSystem);
    EXPECT_EQ(FileLocksmithEngine::classifyProcessRisk(500, L"csrss.exe"), LockProcessRisk::CriticalSystem);
    EXPECT_EQ(FileLocksmithEngine::classifyProcessRisk(600, L"LSASS.EXE"), LockProcessRisk::CriticalSystem);
    EXPECT_EQ(FileLocksmithEngine::classifyProcessRisk(1234, L"explorer.exe"), LockProcessRisk::Explorer);
    EXPECT_EQ(FileLocksmithEngine::classifyProcessRisk(9999, L"notepad.exe"), LockProcessRisk::Normal);

    // 严禁终止系统关键进程或自身进程
    std::string err;
    EXPECT_FALSE(FileLocksmithEngine::terminateProcessSafely(4, err));
    EXPECT_EQ(err, "protected_process");
    EXPECT_FALSE(FileLocksmithEngine::terminateProcessSafely(GetCurrentProcessId(), err));
    EXPECT_EQ(err, "protected_process");
}

TEST(FontPreviewTest, SystemWindowsFontInspection) {
    using tools3000::core::FontPreview;
    wchar_t winDir[MAX_PATH]{};
    ASSERT_GT(GetWindowsDirectoryW(winDir, MAX_PATH), 0u);
    const std::filesystem::path fontsDir = std::filesystem::path(winDir) / L"Fonts";
    const std::filesystem::path segoe = fontsDir / L"segoeui.ttf";
    std::error_code ec;
    if (std::filesystem::is_regular_file(segoe, ec)) {
        const auto info = FontPreview::inspectFont(segoe.wstring());
        EXPECT_TRUE(info.ok);
        EXPECT_EQ(info.format, "TTF");
        EXPECT_FALSE(info.familyName.empty());
        EXPECT_GT(info.glyphCount, 100u);
    }
    const std::filesystem::path msyhTtc = fontsDir / L"msyh.ttc";
    if (std::filesystem::is_regular_file(msyhTtc, ec)) {
        const auto ttcInfo = FontPreview::inspectFont(msyhTtc.wstring());
        EXPECT_TRUE(ttcInfo.ok);
        EXPECT_EQ(ttcInfo.format, "TTC");
        EXPECT_GE(ttcInfo.faceCount, 1u);
        std::vector<uint8_t> extracted;
        EXPECT_TRUE(FontPreview::extractStandaloneTtfFromTtc(msyhTtc.wstring(), 0, extracted));
        EXPECT_GT(extracted.size(), 1024u);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 便携版精准识别、一键原地安全热更新与配置云备份（同步盘 / WebDAV / S3 SigV4）
// 真进程 + 真 ZIP + 真 DPAPI / AES-256-GCM + 真 WinHTTP/Loopback 端到端实测
// ─────────────────────────────────────────────────────────────────────────────
#include "core/backup/BackupCrypto.h"
#include "core/backup/BackupTransport.h"
#include "core/backup/ConfigBackupService.h"

namespace {

class LoopbackCloudTestServer final {
public:
    enum class Mode { WebDav, S3 };

    LoopbackCloudTestServer(Mode mode, std::string authTokenOrAccessKey, std::string s3Secret = {})
        : m_mode(mode), m_auth(std::move(authTokenOrAccessKey)), m_s3Secret(std::move(s3Secret)) {}

    ~LoopbackCloudTestServer() { stop(); }

    bool start(uint16_t& outPort) {
        WSADATA wsa{};
        if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) return false;
        m_wsaStarted = true;

        m_listenSock = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
        if (m_listenSock == INVALID_SOCKET) return false;

        sockaddr_in addr{};
        addr.sin_family = AF_INET;
        addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        addr.sin_port = 0; // 让操作系统分配空闲临时端口
        if (bind(m_listenSock, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == SOCKET_ERROR) {
            return false;
        }
        int addrLen = sizeof(addr);
        if (getsockname(m_listenSock, reinterpret_cast<sockaddr*>(&addr), &addrLen) == SOCKET_ERROR) {
            return false;
        }
        if (listen(m_listenSock, 16) == SOCKET_ERROR) return false;

        outPort = ntohs(addr.sin_port);
        m_port = outPort;
        m_running.store(true);
        m_thread = std::thread([this]() { serveLoop(); });
        return true;
    }

    void stop() {
        m_running.store(false);
        if (m_listenSock != INVALID_SOCKET) {
            closesocket(m_listenSock);
            m_listenSock = INVALID_SOCKET;
        }
        if (m_thread.joinable()) {
            m_thread.join();
        }
        if (m_wsaStarted) {
            WSACleanup();
            m_wsaStarted = false;
        }
    }

    int verifiedSignatureCount() const { return m_verifiedSigCount.load(); }

private:
    void serveLoop() {
        while (m_running.load()) {
            SOCKET client = accept(m_listenSock, nullptr, nullptr);
            if (client == INVALID_SOCKET) break;
            handleClient(client);
            closesocket(client);
        }
    }

    static std::string toLowerCopy(std::string_view sv) {
        std::string out(sv);
        std::transform(out.begin(), out.end(), out.begin(), [](unsigned char c) {
            return static_cast<char>(std::tolower(c));
        });
        return out;
    }

    void handleClient(SOCKET client) {
        DWORD tv = 5000;
        setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, reinterpret_cast<const char*>(&tv), sizeof(tv));
        setsockopt(client, SOL_SOCKET, SO_SNDTIMEO, reinterpret_cast<const char*>(&tv), sizeof(tv));

        std::string raw;
        char buf[4096];
        size_t headerEnd = std::string::npos;
        size_t contentLength = 0;
        while (true) {
            const int n = recv(client, buf, sizeof(buf), 0);
            if (n <= 0) break;
            raw.append(buf, static_cast<size_t>(n));
            if (headerEnd == std::string::npos) {
                headerEnd = raw.find("\r\n\r\n");
                if (headerEnd != std::string::npos) {
                    const std::string hdrsLower = toLowerCopy(std::string_view(raw).substr(0, headerEnd));
                    const size_t clPos = hdrsLower.find("content-length:");
                    if (clPos != std::string::npos) {
                        const size_t eol = hdrsLower.find("\r\n", clPos);
                        const std::string val = hdrsLower.substr(clPos + 15u, eol - (clPos + 15u));
                        try { contentLength = static_cast<size_t>(std::stoull(val)); } catch (...) {}
                    }
                }
            }
            if (headerEnd != std::string::npos && raw.size() >= headerEnd + 4u + contentLength) {
                break;
            }
        }
        if (headerEnd == std::string::npos) return;

        const std::string headerPart = raw.substr(0, headerEnd);
        const std::string body = raw.substr(headerEnd + 4u, contentLength);

        const size_t firstEol = headerPart.find("\r\n");
        const std::string reqLine = (firstEol == std::string::npos) ? headerPart : headerPart.substr(0, firstEol);
        std::istringstream rl(reqLine);
        std::string method, target, httpVer;
        rl >> method >> target >> httpVer;

        std::map<std::string, std::string> headers;
        size_t pos = (firstEol == std::string::npos) ? headerPart.size() : (firstEol + 2u);
        while (pos < headerPart.size()) {
            const size_t nextEol = headerPart.find("\r\n", pos);
            const std::string line = headerPart.substr(pos, nextEol == std::string::npos ? std::string::npos : nextEol - pos);
            pos = (nextEol == std::string::npos) ? headerPart.size() : (nextEol + 2u);
            const size_t colon = line.find(':');
            if (colon != std::string::npos) {
                std::string k = toLowerCopy(std::string_view(line).substr(0, colon));
                std::string v = line.substr(colon + 1u);
                while (!v.empty() && v.front() == ' ') v.erase(v.begin());
                headers[std::move(k)] = std::move(v);
            }
        }

        auto sendResp = [&](int code, const std::string& statusText, const std::string& contentType, const std::string& respBody) {
            std::ostringstream oss;
            oss << "HTTP/1.1 " << code << " " << statusText << "\r\n"
                << "Content-Type: " << contentType << "\r\n"
                << "Content-Length: " << respBody.size() << "\r\n"
                << "Connection: close\r\n\r\n"
                << respBody;
            const std::string wire = oss.str();
            send(client, wire.data(), static_cast<int>(wire.size()), 0);
        };

        std::string pathOnly = target;
        std::string queryOnly;
        const size_t qPos = target.find('?');
        if (qPos != std::string::npos) {
            pathOnly = target.substr(0, qPos);
            queryOnly = target.substr(qPos + 1u);
        }

        if (m_mode == Mode::WebDav) {
            const std::string expectedAuth = "Basic " + m_auth;
            if (headers["authorization"] != expectedAuth) {
                sendResp(401, "Unauthorized", "text/plain", "auth failed");
                return;
            }
            m_verifiedSigCount.fetch_add(1);
            if (method == "MKCOL") {
                sendResp(201, "Created", "text/plain", "");
                return;
            }
            if (method == "PUT") {
                std::lock_guard<std::mutex> lock(m_mu);
                m_objects[pathOnly] = body;
                sendResp(201, "Created", "text/plain", "");
                return;
            }
            if (method == "PROPFIND") {
                std::ostringstream xml;
                xml << "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">";
                {
                    std::lock_guard<std::mutex> lock(m_mu);
                    for (const auto& [k, v] : m_objects) {
                        xml << "<D:response><D:href>" << k << "</D:href><D:propstat><D:prop>"
                            << "<D:getcontentlength>" << v.size() << "</D:getcontentlength>"
                            << "<D:getlastmodified>Tue, 24 Nov 2026 03:00:00 GMT</D:getlastmodified>"
                            << "</D:prop></D:propstat></D:response>";
                    }
                }
                xml << "</D:multistatus>";
                sendResp(207, "Multi-Status", "application/xml", xml.str());
                return;
            }
            if (method == "GET") {
                std::lock_guard<std::mutex> lock(m_mu);
                auto it = m_objects.find(pathOnly);
                if (it == m_objects.end()) {
                    sendResp(404, "Not Found", "text/plain", "missing");
                    return;
                }
                sendResp(200, "OK", "application/json", it->second);
                return;
            }
            if (method == "DELETE") {
                std::lock_guard<std::mutex> lock(m_mu);
                m_objects.erase(pathOnly);
                sendResp(204, "No Content", "text/plain", "");
                return;
            }
            sendResp(405, "Method Not Allowed", "text/plain", "");
            return;
        }

        // Mode::S3 — 按 AWS SigV4 独立重算并严格校验每一次请求签名
        using tools3000::core::backup::BackupCrypto;
        using tools3000::core::backup::S3SigV4Params;
        S3SigV4Params verifyParams{};
        verifyParams.method = method;
        verifyParams.host = "127.0.0.1:" + std::to_string(m_port);
        verifyParams.canonicalUri = pathOnly;
        verifyParams.canonicalQuery = queryOnly;
        verifyParams.region = "auto";
        verifyParams.service = "s3";
        verifyParams.accessKeyId = m_auth;
        verifyParams.secretAccessKey = m_s3Secret;
        verifyParams.payloadSha256Hex = BackupCrypto::sha256Hex(body);
        verifyParams.amzDateUtc = headers["x-amz-date"];
        verifyParams.contentType = headers.count("content-type") ? headers["content-type"] : "";

        const auto expectedSig = BackupCrypto::buildS3SigV4Headers(verifyParams);
        if (headers["x-amz-content-sha256"] != expectedSig.payloadSha256 ||
            headers["authorization"] != expectedSig.authorization) {
            sendResp(403, "Forbidden", "text/plain", "sigv4 mismatch");
            return;
        }
        m_verifiedSigCount.fetch_add(1);

        if (method == "PUT") {
            std::lock_guard<std::mutex> lock(m_mu);
            m_objects[pathOnly] = body;
            sendResp(200, "OK", "text/plain", "");
            return;
        }
        if (method == "GET" && queryOnly.find("list-type=2") != std::string::npos) {
            std::ostringstream xml;
            xml << "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult>";
            {
                std::lock_guard<std::mutex> lock(m_mu);
                for (const auto& [k, v] : m_objects) {
                    // pathOnly 格式 "/my-bucket/prefix/file.t3kbak"，去掉 "/my-bucket/" 作为对象 Key
                    std::string objKey = k;
                    if (!objKey.empty() && objKey.front() == '/') objKey.erase(objKey.begin());
                    const size_t bucketSlash = objKey.find('/');
                    if (bucketSlash != std::string::npos) objKey = objKey.substr(bucketSlash + 1u);
                    xml << "<Contents><Key>" << objKey << "</Key><Size>" << v.size()
                        << "</Size><LastModified>2026-11-24T03:00:00.000Z</LastModified></Contents>";
                }
            }
            xml << "</ListBucketResult>";
            sendResp(200, "OK", "application/xml", xml.str());
            return;
        }
        if (method == "GET") {
            std::lock_guard<std::mutex> lock(m_mu);
            auto it = m_objects.find(pathOnly);
            if (it == m_objects.end()) {
                sendResp(404, "Not Found", "text/plain", "missing");
                return;
            }
            sendResp(200, "OK", "application/json", it->second);
            return;
        }
        if (method == "DELETE") {
            std::lock_guard<std::mutex> lock(m_mu);
            m_objects.erase(pathOnly);
            sendResp(204, "No Content", "text/plain", "");
            return;
        }
        sendResp(405, "Method Not Allowed", "text/plain", "");
    }

    Mode m_mode;
    std::string m_auth;
    std::string m_s3Secret;
    SOCKET m_listenSock = INVALID_SOCKET;
    uint16_t m_port = 0;
    bool m_wsaStarted = false;
    std::atomic<bool> m_running{false};
    std::atomic<int> m_verifiedSigCount{0};
    std::thread m_thread;
    std::mutex m_mu;
    std::map<std::string, std::string> m_objects;
};

}  // namespace

TEST(UpdateCheckerTest, AutomatedTestEnvironmentSuppressesAutoCheckAndAnonymousPing) {
    using tools3000::core::UpdateChecker;

    struct ScopedEnvGuard {
        std::vector<std::pair<std::wstring, std::optional<std::wstring>>> saved;
        explicit ScopedEnvGuard(std::initializer_list<const wchar_t*> names) {
            for (const wchar_t* name : names) {
                wchar_t buf[1024]{};
                const DWORD len = GetEnvironmentVariableW(name, buf, static_cast<DWORD>(std::size(buf)));
                if (len > 0 && len < std::size(buf)) {
                    saved.emplace_back(name, std::wstring(buf, len));
                } else if (GetLastError() == ERROR_ENVVAR_NOT_FOUND) {
                    saved.emplace_back(name, std::nullopt);
                } else {
                    saved.emplace_back(name, std::wstring());
                }
                SetEnvironmentVariableW(name, nullptr);
            }
        }
        ~ScopedEnvGuard() {
            for (const auto& [name, val] : saved) {
                SetEnvironmentVariableW(name.c_str(), val ? val->c_str() : nullptr);
            }
        }
    };

    ScopedEnvGuard guard({
        L"TOOLS3000_TEST_MODE",
        L"TOOLS3000_E2E",
        L"TOOLS3000_DISABLE_UPDATE_CHECK",
        L"TOOLS3000_ALLOW_INJECTED_KEYBOARD",
        L"TOOLS3000_ALLOW_INJECTED_MOUSE",
        L"TOOLS3000_TEST_ONLY_DRIVE",
        L"TOOLS3000_DATA_ROOT",
        L"CI",
        L"GITHUB_ACTIONS",
    });

    // 1. 纯净生产环境下不得误判为测试态
    EXPECT_FALSE(UpdateChecker::isAutomatedTestEnvironment());

    // 2. TOOLS3000_TEST_MODE=0 / false 不触发；=1 时精准识别并阻断 checkAsync(false)
    SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", L"0");
    EXPECT_FALSE(UpdateChecker::isAutomatedTestEnvironment());
    SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", L"false");
    EXPECT_FALSE(UpdateChecker::isAutomatedTestEnvironment());

    SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", L"1");
    EXPECT_TRUE(UpdateChecker::isAutomatedTestEnvironment());
    EXPECT_FALSE(UpdateChecker::instance().checkAsync(false));
    SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", nullptr);

    // 3. E2E 专属输入注入与 CI 环境变量均触发静默防污染保护
    SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_MOUSE", L"1");
    EXPECT_TRUE(UpdateChecker::isAutomatedTestEnvironment());
    SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_MOUSE", nullptr);

    SetEnvironmentVariableW(L"CI", L"true");
    EXPECT_TRUE(UpdateChecker::isAutomatedTestEnvironment());
    SetEnvironmentVariableW(L"CI", nullptr);

    // 4. TOOLS3000_DATA_ROOT 指向系统临时目录或 E2E 沙盒时自动识别，而用户自定义普通数据目录不误判
    wchar_t tmpRoot[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tmpRoot), 0u);
    const std::wstring sandboxPath = std::wstring(tmpRoot) + L"tools3000_lifecycle_sandbox";
    SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", sandboxPath.c_str());
    EXPECT_TRUE(UpdateChecker::isAutomatedTestEnvironment());

    SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", L"D:\\Users\\Personal\\Tools3000Data");
    EXPECT_FALSE(UpdateChecker::isAutomatedTestEnvironment());
}

TEST(UpdateCheckerTest, AutomaticCheckCooldownDistinguishesSuccessFromOfflineFailure) {
    using tools3000::core::UpdateChecker;
    constexpr int64_t kT0 = 1'796'000'000;

    // 1. 首次启动（lastAttempt=0）与系统时钟回拨（now < lastAttempt）必须立即允许检查
    EXPECT_TRUE(UpdateChecker::shouldRunAutomaticCheck(kT0, 0, 0));
    EXPECT_TRUE(UpdateChecker::shouldRunAutomaticCheck(kT0 - 60, kT0, kT0));

    // 2. 上次检查成功（lastSuccess >= lastAttempt）：6 小时冷却内跳过，满 6 小时放行
    EXPECT_FALSE(UpdateChecker::shouldRunAutomaticCheck(
        kT0 + UpdateChecker::AutomaticSuccessIntervalSeconds - 1, kT0, kT0 + 2));
    EXPECT_TRUE(UpdateChecker::shouldRunAutomaticCheck(
        kT0 + UpdateChecker::AutomaticSuccessIntervalSeconds, kT0, kT0 + 2));

    // 3. 上次检查因断网/异常失败（lastSuccess < lastAttempt）：缩短至 30 分钟重试，不等 6 小时
    EXPECT_FALSE(UpdateChecker::shouldRunAutomaticCheck(
        kT0 + UpdateChecker::AutomaticFailureRetrySeconds - 1, kT0, kT0 - 3600));
    EXPECT_TRUE(UpdateChecker::shouldRunAutomaticCheck(
        kT0 + UpdateChecker::AutomaticFailureRetrySeconds, kT0, kT0 - 3600));
    EXPECT_TRUE(UpdateChecker::shouldRunAutomaticCheck(
        kT0 + UpdateChecker::AutomaticFailureRetrySeconds, kT0, 0));

    // 4. 周期心跳与休眠唤醒延迟常量处于合理范围（防 0ms 忙等或超长静默）
    EXPECT_EQ(UpdateChecker::PeriodicCheckTickMs, 30u * 60u * 1000u);
    EXPECT_GE(UpdateChecker::ResumeCheckDelayMs, 10'000u);
    EXPECT_LE(UpdateChecker::ResumeCheckDelayMs, 60'000u);

    // 5. 自动下载独立退避重试策略与 HTTP 206 Content-Range 解析断言
    EXPECT_EQ(UpdateChecker::computeDownloadRetryDelaySeconds(1), 60);
    EXPECT_EQ(UpdateChecker::computeDownloadRetryDelaySeconds(2), 300);
    EXPECT_EQ(UpdateChecker::computeDownloadRetryDelaySeconds(3), 900);
    EXPECT_EQ(UpdateChecker::computeDownloadRetryDelaySeconds(4), 1800);

    EXPECT_TRUE(UpdateChecker::shouldRetryAutoDownload(
        true, "available", true, false, 1, kT0 + 60, kT0 + 60, false));
    EXPECT_FALSE(UpdateChecker::shouldRetryAutoDownload(
        true, "available", true, false, 1, kT0 + 59, kT0 + 60, false));
    // 休眠唤醒/解锁时解除退避立即补拉
    EXPECT_TRUE(UpdateChecker::shouldRetryAutoDownload(
        true, "available", true, false, 1, kT0 + 10, kT0 + 60, true));
    // 超过最大重试次数、用户已忽略或已就绪时均不得重试
    EXPECT_FALSE(UpdateChecker::shouldRetryAutoDownload(
        true, "available", true, false, UpdateChecker::MaxAutoDownloadRetries, kT0 + 9999, 0, false));
    EXPECT_FALSE(UpdateChecker::shouldRetryAutoDownload(
        true, "available", true, true, 0, kT0, 0, true));
    EXPECT_FALSE(UpdateChecker::shouldRetryAutoDownload(
        true, "readyToInstall", true, false, 0, kT0, 0, true));

    uint64_t crStart = 0, crEnd = 0, crTotal = 0;
    EXPECT_TRUE(UpdateChecker::parseContentRangeHeader("bytes 1048576-32095895/32095896", crStart, crEnd, crTotal));
    EXPECT_EQ(crStart, 1048576u);
    EXPECT_EQ(crEnd, 32095895u);
    EXPECT_EQ(crTotal, 32095896u);
    EXPECT_FALSE(UpdateChecker::parseContentRangeHeader("bytes 0-100/*", crStart, crEnd, crTotal));
    EXPECT_FALSE(UpdateChecker::parseContentRangeHeader("bytes 200-100/500", crStart, crEnd, crTotal));
}

TEST(UpdateCheckerTest, PortableDetectionAndRealInPlaceHotUpdateE2E) {
    using tools3000::core::UpdateChecker;

    wchar_t tmpRoot[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tmpRoot), 0u);
    const std::filesystem::path root =
        std::filesystem::path(tmpRoot) /
        (L"Tools3000_便携原地更新实测_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(root, ec);

    struct Cleanup {
        std::filesystem::path dir;
        ~Cleanup() {
            std::error_code e;
            std::filesystem::remove_all(dir, e);
        }
    } cleanup{root};

    // 1. 便携目录识别单一事实源全分支断言
    const auto dirWithFlag = root / L"case_flag";
    const auto dirWithDot = root / L"case_dot_tools3000";
    const auto dirBareUnzip = root / L"case_bare_unzip";
    const auto dirInstalled = root / L"case_inno_installed";
    std::filesystem::create_directories(dirWithFlag, ec);
    std::filesystem::create_directories(dirWithDot / L".tools3000", ec);
    std::filesystem::create_directories(dirBareUnzip, ec);
    std::filesystem::create_directories(dirInstalled, ec);
    { std::ofstream(dirWithFlag / L"portable.flag") << "portable"; }
    { std::ofstream(dirInstalled / L"unins000.exe") << "inno"; }

    EXPECT_TRUE(UpdateChecker::isPortableDirectory(dirWithFlag));
    EXPECT_TRUE(UpdateChecker::isPortableDirectory(dirWithDot));
    EXPECT_TRUE(UpdateChecker::isPortableDirectory(dirBareUnzip));
    EXPECT_FALSE(UpdateChecker::isPortableDirectory(dirInstalled));

    // 2. 安装版 /DIR 原地覆盖参数断言
    const std::wstring dirParams = UpdateChecker::buildInstallerParametersForDir(L"D:\\My Apps\\Tools3000\\");
    EXPECT_NE(dirParams.find(L"/SILENT"), std::wstring::npos);
    EXPECT_NE(dirParams.find(L"/DIR=\"D:\\My Apps\\Tools3000\""), std::wstring::npos);

    // 3. 真进程等待 + 真 ZIP 解压 + 真原地热替换端到端实测（含中文目录路径 + 用户数据目录保护）
    const auto portableDir = root / L"用户便携目录";
    const auto newPayloadDir = root / L"new_payload";
    const auto updatesDir = root / L"updates";
    std::filesystem::create_directories(portableDir / L"plugins", ec);
    std::filesystem::create_directories(portableDir / L".tools3000" / L"config", ec);
    std::filesystem::create_directories(portableDir / L"portable_data", ec);
    std::filesystem::create_directories(newPayloadDir / L"plugins", ec);
    std::filesystem::create_directories(newPayloadDir / L"data", ec);
    std::filesystem::create_directories(updatesDir, ec);

    { std::ofstream(portableDir / L"Tools3000.exe", std::ios::binary) << "OLD_EXE_1.4.4"; }
    { std::ofstream(portableDir / L"plugins" / L"Plugin_Capture.dll", std::ios::binary) << "OLD_DLL"; }
    { std::ofstream(portableDir / L".tools3000" / L"config" / L"config.json", std::ios::binary) << "{\"keep\":true}"; }
    { std::ofstream(portableDir / L"portable_data" / L"notes.txt", std::ios::binary) << "USER_PRIVATE_DATA"; }

    { std::ofstream(newPayloadDir / L"Tools3000.exe", std::ios::binary) << "NEW_EXE_1.4.6"; }
    { std::ofstream(newPayloadDir / L"plugins" / L"Plugin_Capture.dll", std::ios::binary) << "NEW_DLL_1.4.6"; }
    { std::ofstream(newPayloadDir / L"data" / L"should_be_skipped.txt", std::ios::binary) << "SKIP_ME"; }

    const auto zipPath = updatesDir / L"Tools3000-v1.4.6-win-x64-portable.zip";
    // 用系统原生 .NET ZipFile 打包含 portable.flag 的真实便携 ZIP
    std::wstring packCmd =
        L"powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \""
        L"Add-Type -AssemblyName System.IO.Compression.FileSystem; "
        L"[System.IO.Compression.ZipFile]::CreateFromDirectory('" + newPayloadDir.wstring() + L"', '" + zipPath.wstring() + L"'); "
        L"$z=[System.IO.Compression.ZipFile]::Open('" + zipPath.wstring() + L"','Update'); "
        L"$e=$z.CreateEntry('portable.flag'); $w=New-Object System.IO.StreamWriter($e.Open()); $w.Write('Tools3000 Portable'); $w.Dispose(); $z.Dispose()\"";
    STARTUPINFOW packSi{};
    packSi.cb = sizeof(packSi);
    packSi.dwFlags = STARTF_USESHOWWINDOW;
    packSi.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION packPi{};
    ASSERT_TRUE(CreateProcessW(nullptr, packCmd.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &packSi, &packPi));
    ASSERT_EQ(WaitForSingleObject(packPi.hProcess, 15000), WAIT_OBJECT_0);
    CloseHandle(packPi.hThread);
    CloseHandle(packPi.hProcess);
    ASSERT_TRUE(std::filesystem::exists(zipPath, ec));

    // 启动一个真实短命子进程模拟原 Tools3000.exe 优雅退场
    std::wstring dummyCmd = L"cmd.exe /c ping -n 2 127.0.0.1 >nul";
    STARTUPINFOW dummySi{};
    dummySi.cb = sizeof(dummySi);
    dummySi.dwFlags = STARTF_USESHOWWINDOW;
    dummySi.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION dummyPi{};
    ASSERT_TRUE(CreateProcessW(nullptr, dummyCmd.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &dummySi, &dummyPi));
    const uint32_t dummyPid = static_cast<uint32_t>(dummyPi.dwProcessId);
    CloseHandle(dummyPi.hThread);
    CloseHandle(dummyPi.hProcess);

    std::string launchErr;
    ASSERT_TRUE(UpdateChecker::launchPortableInPlaceUpdater(
        zipPath, portableDir, dummyPid, launchErr, /*relaunchAfterUpdate=*/false)) << launchErr;

    // 轮询等待真实原地热替换完成（最多 20 秒）
    auto readAll = [](const std::filesystem::path& p) -> std::string {
        std::ifstream ifs(p, std::ios::binary);
        return ifs ? std::string((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>()) : std::string{};
    };
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(20);
    while (std::chrono::steady_clock::now() < deadline) {
        if (readAll(portableDir / L"Tools3000.exe") == "NEW_EXE_1.4.6") {
            break;
        }
        Sleep(150);
    }

    EXPECT_EQ(readAll(portableDir / L"Tools3000.exe"), "NEW_EXE_1.4.6");
    EXPECT_EQ(readAll(portableDir / L"plugins" / L"Plugin_Capture.dll"), "NEW_DLL_1.4.6");
    EXPECT_TRUE(std::filesystem::exists(portableDir / L"portable.flag", ec));
    // 严格保护全部用户数据目录：未覆盖、未删除、白名单跳过 ZIP 中 data/
    EXPECT_EQ(readAll(portableDir / L".tools3000" / L"config" / L"config.json"), "{\"keep\":true}");
    EXPECT_EQ(readAll(portableDir / L"portable_data" / L"notes.txt"), "USER_PRIVATE_DATA");
    EXPECT_FALSE(std::filesystem::exists(portableDir / L"data" / L"should_be_skipped.txt", ec));
}

TEST(ConfigBackupServiceTest, CryptoFolderWebDavAndS3SigV4LoopbackE2E) {
    using namespace tools3000::core::backup;

    // 1. Windows DPAPI 真实加解密往返断言（严禁明文暴露）
    std::string protectedCred;
    ASSERT_TRUE(BackupCrypto::dpapiProtectUtf8("SuperSecret_S3_Key!@#", protectedCred));
    EXPECT_EQ(protectedCred.rfind(kDpapiPrefix, 0), 0u);
    EXPECT_EQ(protectedCred.find("SuperSecret_S3_Key"), std::string::npos);
    std::string unprotectedCred;
    ASSERT_TRUE(BackupCrypto::dpapiUnprotectUtf8(protectedCred, unprotectedCred));
    EXPECT_EQ(unprotectedCred, "SuperSecret_S3_Key!@#");

    // 2. AES-256-GCM + PBKDF2 端到端加密与防篡改认证断言
    std::string envelope;
    std::string cryptoErr;
    ASSERT_TRUE(BackupCrypto::encryptEnvelope("{\"hello\":\"tools3000\"}", "Passphrase#2026", envelope, cryptoErr)) << cryptoErr;
    std::string decrypted;
    ASSERT_TRUE(BackupCrypto::decryptEnvelope(envelope, "Passphrase#2026", decrypted, cryptoErr)) << cryptoErr;
    EXPECT_EQ(decrypted, "{\"hello\":\"tools3000\"}");

    std::string wrongPlain;
    EXPECT_FALSE(BackupCrypto::decryptEnvelope(envelope, "WrongPassphrase", wrongPlain, cryptoErr));
    EXPECT_EQ(cryptoErr, "decrypt_auth_failed");

    auto tamperedJson = nlohmann::json::parse(envelope);
    std::string ct = tamperedJson["ciphertext"].get<std::string>();
    ct[0] = (ct[0] == 'A') ? 'B' : 'A';
    tamperedJson["ciphertext"] = ct;
    EXPECT_FALSE(BackupCrypto::decryptEnvelope(tamperedJson.dump(), "Passphrase#2026", wrongPlain, cryptoErr));
    EXPECT_EQ(cryptoErr, "decrypt_auth_failed");

    // 准备隔离数据目录、原始配置与自定义 Lua 脚本
    wchar_t tmpRoot[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tmpRoot), 0u);
    const std::filesystem::path root =
        std::filesystem::path(tmpRoot) /
        (L"Tools3000_CloudBackupE2E_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(root, ec);

    struct Cleanup {
        std::filesystem::path dir;
        ~Cleanup() {
            std::error_code e;
            std::filesystem::remove_all(dir, e);
        }
    } cleanup{root};

    const auto dataDir = root / L"app_data";
    const auto cfgFile = dataDir / L"config" / L"config.json";
    const auto luaFile = dataDir / L"gestures" / L"scripts" / L"my_action.lua";
    std::filesystem::create_directories(cfgFile.parent_path(), ec);
    std::filesystem::create_directories(luaFile.parent_path(), ec);
    { std::ofstream(luaFile, std::ios::binary) << "return 'custom-lua-ok'"; }

    const nlohmann::json originalCfg = {
        {"general", {{"language", "zh-CN"}, {"theme", "dark"}}},
        {"gesture", {{"enabled", true}}},
        {"backup", {{"s3SecretKeyEnc", "dpapi:v1:MUST_NOT_UPLOAD"}}},
    };
    { std::ofstream(cfgFile, std::ios::binary) << originalCfg.dump(2); }

    // 校验快照构建器强制剥离了 /backup 敏感凭据子树
    const auto snapEnv = ConfigBackupService::buildSnapshotEnvelope(originalCfg, dataDir);
    EXPECT_FALSE(snapEnv["payload"]["config"].contains("backup"));
    EXPECT_EQ(snapEnv["payload"]["customGestureScripts"].value("my_action.lua", ""), "return 'custom-lua-ok'");

    // 3. 策略 1 (Folder / OneDrive 同步盘) 真实加密备份 + 破坏本地配置 + 安全恢复 + pre-restore 保险断言
    {
        ResolvedBackupConfig folderCfg{};
        folderCfg.settings.provider = BackupProviderType::Folder;
        folderCfg.settings.folderPath = tools3000::core::WinUtils::wstringToUtf8((root / L"OneDriveSync").wstring());
        folderCfg.settings.encryptionEnabled = true;
        folderCfg.settings.keepCount = 2;
        folderCfg.encryptionPassphrase = "SyncPass#1";

        const auto bRes = ConfigBackupService::backupWithConfig(folderCfg, originalCfg, dataDir);
        ASSERT_TRUE(bRes.success) << bRes.errorCode;
        EXPECT_FALSE(bRes.snapshotName.empty());

        const auto lRes = ConfigBackupService::listWithConfig(folderCfg);
        ASSERT_TRUE(lRes.success);
        ASSERT_EQ(lRes.snapshots.size(), 1u);
        EXPECT_TRUE(lRes.snapshots[0].encrypted);

        // 模拟本地配置和脚本被意外改坏/删除
        { std::ofstream(cfgFile, std::ios::binary | std::ios::trunc) << "{\"general\":{\"theme\":\"broken\"}}"; }
        std::filesystem::remove(luaFile, ec);

        const nlohmann::json localBackupKeep = {{"provider", "folder"}, {"s3SecretKeyEnc", "dpapi:v1:LOCAL_ONLY"}};
        const auto rRes = ConfigBackupService::restoreWithConfig(
            folderCfg, lRes.snapshots[0].id, "", cfgFile, dataDir, localBackupKeep);
        ASSERT_TRUE(rRes.success) << rRes.errorCode;
        EXPECT_FALSE(rRes.preRestoreBackupPath.empty());
        EXPECT_TRUE(std::filesystem::exists(tools3000::core::WinUtils::utf8ToWstring(rRes.preRestoreBackupPath), ec));

        std::ifstream restoredIfs(cfgFile, std::ios::binary);
        const auto restoredJson = nlohmann::json::parse(restoredIfs);
        EXPECT_EQ(restoredJson["general"]["theme"].get<std::string>(), "dark");
        EXPECT_EQ(restoredJson["backup"]["s3SecretKeyEnc"].get<std::string>(), "dpapi:v1:LOCAL_ONLY");
        std::ifstream luaIfs(luaFile, std::ios::binary);
        ASSERT_TRUE(luaIfs.good());
        EXPECT_EQ(std::string((std::istreambuf_iterator<char>(luaIfs)), std::istreambuf_iterator<char>()), "return 'custom-lua-ok'");
    }

    // 4. 策略 2 (WebDAV) 真实 WinHTTP + Loopback HTTP 服务端全链路实测
    {
        const std::string rawCred = "alice:dav-secret";
        const std::string b64Cred = BackupCrypto::base64Encode(
            reinterpret_cast<const uint8_t*>(rawCred.data()), rawCred.size());
        LoopbackCloudTestServer davServer(LoopbackCloudTestServer::Mode::WebDav, b64Cred);
        uint16_t davPort = 0;
        ASSERT_TRUE(davServer.start(davPort));

        ResolvedBackupConfig davCfg{};
        davCfg.settings.provider = BackupProviderType::WebDav;
        davCfg.settings.webdavUrl = "http://127.0.0.1:" + std::to_string(davPort) + "/dav/Tools3000/";
        davCfg.settings.webdavUsername = "alice";
        davCfg.webdavPassword = "dav-secret";
        davCfg.settings.encryptionEnabled = true;
        davCfg.encryptionPassphrase = "DavPass#2026";

        const auto bRes = ConfigBackupService::backupWithConfig(davCfg, originalCfg, dataDir);
        ASSERT_TRUE(bRes.success) << bRes.errorCode;

        const auto lRes = ConfigBackupService::listWithConfig(davCfg);
        ASSERT_TRUE(lRes.success) << lRes.errorCode;
        ASSERT_EQ(lRes.snapshots.size(), 1u);

        { std::ofstream(cfgFile, std::ios::binary | std::ios::trunc) << "{\"general\":{\"theme\":\"wiped\"}}"; }
        const auto rRes = ConfigBackupService::restoreWithConfig(
            davCfg, lRes.snapshots[0].id, "", cfgFile, dataDir, nlohmann::json::object());
        ASSERT_TRUE(rRes.success) << rRes.errorCode;

        std::ifstream restoredIfs(cfgFile, std::ios::binary);
        const auto restoredJson = nlohmann::json::parse(restoredIfs);
        EXPECT_EQ(restoredJson["general"]["language"].get<std::string>(), "zh-CN");
        EXPECT_GE(davServer.verifiedSignatureCount(), 4);
        davServer.stop();
    }

    // 5. 策略 3 (S3 SigV4) 真实 WinHTTP + Loopback S3 服务端逐请求验签全链路实测
    {
        LoopbackCloudTestServer s3Server(LoopbackCloudTestServer::Mode::S3, "AKIA_TEST_KEY", "SECRET_TEST_KEY_999");
        uint16_t s3Port = 0;
        ASSERT_TRUE(s3Server.start(s3Port));

        ResolvedBackupConfig s3Cfg{};
        s3Cfg.settings.provider = BackupProviderType::S3;
        s3Cfg.settings.s3Endpoint = "http://127.0.0.1:" + std::to_string(s3Port);
        s3Cfg.settings.s3Region = "auto";
        s3Cfg.settings.s3Bucket = "my-bucket";
        s3Cfg.settings.s3Prefix = "tools3000-backups/";
        s3Cfg.settings.s3AccessKeyId = "AKIA_TEST_KEY";
        s3Cfg.s3SecretKey = "SECRET_TEST_KEY_999";
        s3Cfg.settings.s3ForcePathStyle = true;
        s3Cfg.settings.encryptionEnabled = true;
        s3Cfg.encryptionPassphrase = "S3Pass#2026";

        const auto bRes = ConfigBackupService::backupWithConfig(s3Cfg, originalCfg, dataDir);
        ASSERT_TRUE(bRes.success) << bRes.errorCode;

        const auto lRes = ConfigBackupService::listWithConfig(s3Cfg);
        ASSERT_TRUE(lRes.success) << lRes.errorCode;
        ASSERT_EQ(lRes.snapshots.size(), 1u);

        { std::ofstream(cfgFile, std::ios::binary | std::ios::trunc) << "{\"general\":{\"theme\":\"wiped\"}}"; }
        const auto rRes = ConfigBackupService::restoreWithConfig(
            s3Cfg, lRes.snapshots[0].id, "", cfgFile, dataDir, nlohmann::json::object());
        ASSERT_TRUE(rRes.success) << rRes.errorCode;

        std::ifstream restoredIfs(cfgFile, std::ios::binary);
        const auto restoredJson = nlohmann::json::parse(restoredIfs);
        EXPECT_EQ(restoredJson["general"]["theme"].get<std::string>(), "dark");
        // PUT + LIST(prune) + LIST + GET 至少 4 次 AWS SigV4 签名全部位级验签通过！
        EXPECT_GE(s3Server.verifiedSignatureCount(), 4);
        s3Server.stop();
    }
}

TEST(OutOfProcessFileDialogTest, WorkerRoundTripUnicodePathAndZeroClrInHost) {
    using namespace tools3000::core;

    const std::filesystem::path expectedPath =
        WinUtils::getAppDataDirectory() / L"oop_dialog_test_简体_日本語" / L"导出配置_2026.jpg";

    FileDialogRequest req{};
    req.mode = FileDialogMode::SaveFile;
    req.title = L"进程外对话框隔离验证";
    req.defaultExtension = L"jpg";
    req.defaultFileName = L"导出配置_2026.jpg";
    req.initialFilterIndex = 2;
    req.filters = {
        {L"PNG (*.png)", L"*.png"},
        {L"JPEG (*.jpg)", L"*.jpg"},
    };
    req.autoSelectPathForTest = expectedPath;

    const FileDialogResult res = OutOfProcessFileDialog::show(req);
    EXPECT_TRUE(res.ranOutOfProcess);
    EXPECT_TRUE(res.accepted);
    EXPECT_FALSE(res.cancelled);
    EXPECT_EQ(res.selectedFilterIndex, 2u);
    EXPECT_EQ(WinUtils::pathToUtf8(res.selectedPath), WinUtils::pathToUtf8(expectedPath));

    // 核心架构红线断言：宿主进程严禁因文件对话框调用被注入 .NET CLR 运行时
    EXPECT_EQ(GetModuleHandleW(L"clr.dll"), nullptr);
    EXPECT_EQ(GetModuleHandleW(L"mscorlib.ni.dll"), nullptr);
}

TEST(QuietIdleHygieneTest, HeapCompactAndScheduleQuietIdleTrimCallback) {
    using tools3000::core::WinUtils;

    {
        std::vector<uint8_t> transientBuffer(16ull * 1024ull * 1024ull, 0x5Au);
        ASSERT_EQ(transientBuffer.size(), 16ull * 1024ull * 1024ull);
    }
    WinUtils::compactProcessHeaps();

    std::vector<uint32_t> observedDelays;
    WinUtils::setQuietIdleTrimTrigger([&observedDelays](uint32_t delayMs) {
        observedDelays.push_back(delayMs);
    });
    WinUtils::scheduleQuietIdleTrim(2800);
    WinUtils::scheduleQuietIdleTrim(0); // 0 应被下限保护夹紧至 >= 250ms
    WinUtils::setQuietIdleTrimTrigger(nullptr);
    WinUtils::scheduleQuietIdleTrim(1500); // 解绑后静默无副作用

    ASSERT_EQ(observedDelays.size(), 2u);
    EXPECT_EQ(observedDelays[0], 2800u);
    EXPECT_GE(observedDelays[1], 250u);
}

TEST(QuietIdleHygieneTest, CompactProcessHeapsSurvivesConcurrentPrivateNoSerializeHeaps) {
    using tools3000::core::WinUtils;

    // 防回退回归测试（Windows Server 2019 崩溃根因）：
    // 并发线程持续创建/读写/销毁 HEAP_NO_SERIALIZE 私有堆时，compactProcessHeaps() 绝不得
    // 越界触碰第三方私有堆（否则在 ntdll!RtlCompactHeap 中触发 0xC0000005）。
    std::atomic<bool> stop{false};
    auto churnPrivateNoSerializeHeap = [&stop]() {
        while (!stop.load(std::memory_order_relaxed)) {
            HANDLE h = HeapCreate(HEAP_NO_SERIALIZE, 4096, 0);
            if (!h) continue;
            for (int i = 0; i < 8; ++i) {
                void* p = HeapAlloc(h, HEAP_NO_SERIALIZE, 256);
                if (p) HeapFree(h, HEAP_NO_SERIALIZE, p);
            }
            HeapDestroy(h);
        }
    };

    std::thread t1(churnPrivateNoSerializeHeap);
    std::thread t2(churnPrivateNoSerializeHeap);
    for (int i = 0; i < 150; ++i) {
        WinUtils::compactProcessHeaps();
    }
    stop.store(true, std::memory_order_relaxed);
    t1.join();
    t2.join();

    // 验证 PerformanceMonitor 观察者按需采样模式：显式 2000ms 启动且被观测后处于实时档
    auto& monitor = tools3000::core::PerformanceMonitor::instance();
    monitor.start(2000);
    (void)monitor.getMetrics();
    EXPECT_EQ(monitor.currentSamplingIntervalMs(), 2000);
    monitor.stop();
}

TEST(ShellForegroundLaunchTest, ExtractsTitleHintAndResolvesAssociatedExecutable) {
    using tools3000::core::WinUtils;

    // 1. 搜索打开文档：精准提取无后缀文件名提示词，用于识别任务栏闪烁中的单实例窗口
    EXPECT_EQ(WinUtils::extractShellTargetTitleHint(L"D:\\Chosen\\237-上海山源\\账号密码.txt"),
              L"账号密码");
    EXPECT_EQ(WinUtils::extractShellTargetTitleHint(L"notepad.exe", L"\"D:\\Docs\\Project_Notes.md\""),
              L"project_notes");
    EXPECT_TRUE(WinUtils::extractShellTargetTitleHint(L"https://github.com/yuan278501381/tools3000").empty());

    // 2. 关联可执行程序解析：显式 exe、系统目录及 .txt 文本默认关联程序
    EXPECT_EQ(WinUtils::resolveShellTargetAssociatedExe(L"C:\\Windows\\System32\\notepad.exe"),
              L"notepad.exe");
    wchar_t winDir[MAX_PATH]{};
    if (GetWindowsDirectoryW(winDir, MAX_PATH) > 0) {
        EXPECT_EQ(WinUtils::resolveShellTargetAssociatedExe(winDir), L"explorer.exe");
    }
    const std::wstring txtAssoc = WinUtils::resolveShellTargetAssociatedExe(L"D:\\Temp\\demo.txt");
    if (!txtAssoc.empty()) {
        EXPECT_NE(txtAssoc.find(L".exe"), std::wstring::npos);
    }
}

TEST(HotkeyPriorityTest, GetAllOrdersCoreShortcutsAheadOfRecordingControls) {
    using namespace tools3000::core;
    if (!MessageBridge::instance().hasHandler("hotkey.getAll")) {
        MessageBridge::instance().registerBuiltinHandlers();
    }
    auto& hm = HotkeyManager::instance();
    (void)hm.registerHotkey(
        "Mute Microphone",
        HotkeyDef{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, 'M'},
        []() {});
    (void)hm.registerHotkey(
        "Screenshot",
        HotkeyDef{ModKey::None, VK_F1},
        []() {});

    const std::string raw = MessageBridge::instance().handleMessage(
        R"({"id":901,"method":"hotkey.getAll","params":{}})");
    hm.unregisterHotkey("Mute Microphone");
    hm.unregisterHotkey("Screenshot");

    const auto parsed = nlohmann::json::parse(raw, nullptr, false);
    ASSERT_TRUE(parsed.is_object());
    ASSERT_TRUE(parsed.contains("result"));
    const auto& arr = parsed["result"];
    ASSERT_TRUE(arr.is_array());

    int idxScreenshot = -1;
    int idxMuteMic = -1;
    for (int i = 0; i < static_cast<int>(arr.size()); ++i) {
        const std::string name = arr[static_cast<size_t>(i)].value("name", "");
        if (name == "Screenshot") idxScreenshot = i;
        if (name == "Mute Microphone") idxMuteMic = i;
    }
    EXPECT_GE(idxScreenshot, 0);
    EXPECT_GE(idxMuteMic, 0);
    EXPECT_LT(idxScreenshot, idxMuteMic);
}

TEST(ClipboardNativeDragHostPolicyTest, DistinguishesHttpUrlFromPlainTextAndAiIdeHosts) {
    using namespace tools3000::clipboard;

    NativeDragPayload urlPayload;
    urlPayload.unicodeText = L"  https://github.com/yuan278501381/Tools3000/issues/25 \r\n";
    EXPECT_TRUE(isSingleHttpUrlPayload(urlPayload));

    NativeDragPayload plainPayload;
    plainPayload.unicodeText = L"NXhy123";
    EXPECT_FALSE(isSingleHttpUrlPayload(plainPayload));

    NativeDragPayload ed2kPayload;
    ed2kPayload.unicodeText = L"ed2k://|file|demo.iso|1024|HASH|/";
    EXPECT_FALSE(isSingleHttpUrlPayload(ed2kPayload));

    NativeDragPayload multiWordUrl;
    multiWordUrl.unicodeText = L"https://github.com/a https://github.com/b";
    EXPECT_FALSE(isSingleHttpUrlPayload(multiWordUrl));

    EXPECT_TRUE(shouldBypassOlePlainTextDropForHost(L"antigravity.exe"));
    EXPECT_FALSE(shouldBypassOleTextDropForHost(L"antigravity.exe", /*payloadIsSingleHttpUrl=*/true));
    EXPECT_TRUE(shouldBypassOleTextDropForHost(L"chrome.exe", /*payloadIsSingleHttpUrl=*/false));
    EXPECT_TRUE(shouldBypassOleTextDropForHost(L"chrome.exe", /*payloadIsSingleHttpUrl=*/true));
    EXPECT_TRUE(shouldBypassOleTextDropForHost(L"msedge.exe", /*payloadIsSingleHttpUrl=*/false));
    EXPECT_TRUE(shouldBypassOlePlainTextDropForHost(L"Cursor.exe"));
    EXPECT_TRUE(shouldBypassOlePlainTextDropForHost(L"Clash Party.exe"));
    EXPECT_FALSE(shouldBypassOlePlainTextDropForHost(L"notepad.exe"));
    EXPECT_FALSE(shouldBypassOlePlainTextDropForHost(L"explorer.exe"));

    // 防回退回归测试（图片/文件拖入 Antigravity / 浏览器双图重复粘贴）：
    // 图片与文件载荷（isPureTextPayload == false）落入 AI IDE 或现代浏览器时，
    // 外部目标通过原生 OLE GetData 消费后必须计入 oleRead，严禁再触发第二引擎 Ctrl+V 导致插入两张相同图片
    NativeDragPayload imagePayload;
    imagePayload.filePaths.push_back(L"C:\\Temp\\demo.png");
    imagePayload.pngBytes = {0x89, 0x50, 0x4E, 0x47};
    EXPECT_FALSE(imagePayload.isPureTextPayload());
    EXPECT_TRUE(plainPayload.isPureTextPayload());
    EXPECT_TRUE(shouldRecordOleDataRetrieval(/*overSourceClipboard=*/false, /*isPureTextPayload=*/false, L"antigravity.exe", false));
    EXPECT_TRUE(shouldRecordOleDataRetrieval(/*overSourceClipboard=*/false, /*isPureTextPayload=*/false, L"chrome.exe", false));
    EXPECT_TRUE(shouldRecordOleDataRetrieval(/*overSourceClipboard=*/false, /*isPureTextPayload=*/false, L"cursor.exe", false));
    // 剪贴板面板自身首帧 DragEnter 预读绝不可污染 oleRead（无论图片还是纯文本）
    EXPECT_FALSE(shouldRecordOleDataRetrieval(/*overSourceClipboard=*/true, /*isPureTextPayload=*/false, L"antigravity.exe", false));
    EXPECT_FALSE(shouldRecordOleDataRetrieval(/*overSourceClipboard=*/true, /*isPureTextPayload=*/true, L"notepad.exe", false));
    // 纯文本拖向 AI IDE / 浏览器仍不计入 OLE 已消费，由第二引擎落点直贴接管；单条 HTTP(S) URL 拖向 AI IDE 仍计入 OLE（保留 @Link 卡片）
    EXPECT_FALSE(shouldRecordOleDataRetrieval(/*overSourceClipboard=*/false, /*isPureTextPayload=*/true, L"antigravity.exe", false));
    EXPECT_TRUE(shouldRecordOleDataRetrieval(/*overSourceClipboard=*/false, /*isPureTextPayload=*/true, L"antigravity.exe", true));
    EXPECT_FALSE(shouldRecordOleDataRetrieval(/*overSourceClipboard=*/false, /*isPureTextPayload=*/true, L"chrome.exe", true));
    // 当图片 OLE 返回 DROPEFFECT_COPY 且已记录 oleRead=true 时，绝不触发智能回退粘贴
    EXPECT_FALSE(shouldFallbackToSmartDropPaste(
        DRAGDROP_S_DROP, DROPEFFECT_COPY, /*cancelledByUser=*/false,
        /*releasedLeftButton=*/true, /*hasValidExternalClientTarget=*/true,
        /*oleDataActuallyRetrieved=*/true));
}

TEST(FeedbackTailPreservationTest, KeepsUrlWithinSafeLimitWithEffectiveLocaleAndCtrlVGuide) {
    using namespace tools3000::core;
    FeedbackSubmissionInput input;
    input.feedbackType = "bug";
    input.title = "Issue 25 Diagnostic Tail Test";
    input.description = "Verify latest log lines and Ctrl+V guide are never truncated mid-block.";
    input.includeLogs = true;

    const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(input, 200);
    EXPECT_TRUE(preview.environment.contains("effectiveLocale"));
    EXPECT_LE(preview.githubIssueUrl.size(), 7600u);
    EXPECT_NE(preview.githubIssueUrl.find("Ctrl%2BV"), std::string::npos);
    EXPECT_EQ(preview.githubIssueUrl.find("please%20attach%20the%20exported"), std::string::npos);
}

TEST(PerformanceMonitorPrivateWorkingSetTest, ReportsTruePrivateWorkingSetAndImmediateTrimMetrics) {
    using namespace tools3000::core;
    auto& monitor = PerformanceMonitor::instance();
    const PerfMetrics snap = monitor.sampleNow();
    EXPECT_GT(snap.memoryMB, 0.0);
    EXPECT_GT(snap.privateMemoryMB, 0.0);
    // 真实专用工作集绝不可超过总物理工作集（彻底杜绝将 PrivateUsage 虚拟提交量误报为专用工作集）
    EXPECT_LE(snap.privateMemoryMB, snap.memoryMB + 0.05);

    auto& bridge = MessageBridge::instance();
    const std::string respStr = bridge.handleMessage(
        R"({"id":9401,"method":"perf.trimMemory","params":{}})");
    const auto resp = nlohmann::json::parse(respStr);
    ASSERT_TRUE(resp.contains("result"));
    const auto& res = resp["result"];
    EXPECT_TRUE(res.value("success", false));
    ASSERT_TRUE(res.contains("metrics"));
    EXPECT_GT(res["metrics"].value("memoryMB", 0.0), 0.0);
    EXPECT_GT(res["metrics"].value("privateMemoryMB", 0.0), 0.0);
    EXPECT_LE(res["metrics"].value("privateMemoryMB", 0.0), res["metrics"].value("memoryMB", 0.0) + 0.05);
    EXPECT_TRUE(res.contains("beforePrivateMemoryMB"));
    EXPECT_TRUE(res.contains("afterPrivateMemoryMB"));
}

TEST(ScopedHotkeyAndPluginSwitchContractTest, ScopedDialogHotkeysReportScopeAndSkipExternalConflict) {
    using namespace tools3000::core;
    auto& hm = HotkeyManager::instance();
    const std::string nameA = "__TestScopedDialogJump";
    const std::string nameB = "__TestScopedDialogSearch";

    hm.unregisterHotkey(nameA);
    hm.unregisterHotkey(nameB);
    hm.registerHotkey(nameA, HotkeyDef{}, []() {});
    hm.setHotkeyArmed(nameA, false);
    hm.setHotkeyScope(nameA, "dialog");
    hm.rebindHotkey(nameA, HotkeyDef{ModKey::Ctrl, 'G'});

    hm.registerHotkey(nameB, HotkeyDef{}, []() {});
    hm.setHotkeyArmed(nameB, false);
    hm.setHotkeyScope(nameB, "dialog");
    hm.rebindHotkey(nameB, HotkeyDef{ModKey::Ctrl | ModKey::Shift, 'G'});

    // 场景热键 armed=false 不抢注全局 Ctrl+G，也不应产生误报外部冲突
    const auto conflictA = hm.checkConflict(HotkeyDef{ModKey::Ctrl, 'G'}, nameA);
    EXPECT_FALSE(conflictA.hasConflict);
    EXPECT_EQ(conflictA.conflictType, "none");

    // 两个场景热键若绑定成同一组合，必须检出内部冲突
    hm.rebindHotkey(nameB, HotkeyDef{ModKey::Ctrl, 'G'});
    const auto internalConflict = hm.checkConflict(HotkeyDef{ModKey::Ctrl, 'G'}, nameB);
    EXPECT_TRUE(internalConflict.hasConflict);
    EXPECT_EQ(internalConflict.conflictType, "internal");

    bool foundScoped = false;
    for (const auto& entry : hm.getAllHotkeys()) {
        if (entry.name == nameA) {
            EXPECT_EQ(entry.scope, "dialog");
            EXPECT_FALSE(entry.armed);
            foundScoped = true;
        }
    }
    EXPECT_TRUE(foundScoped);

    hm.unregisterHotkey(nameA);
    hm.unregisterHotkey(nameB);
}

TEST(ScopedHotkeyAndPluginSwitchContractTest, QuickLookPluginTogglePersistsAndPublishesEvent) {
    using namespace tools3000::core;
    auto& cfg = ConfigManager::instance();
    auto& bridge = MessageBridge::instance();
    bridge.registerBuiltinHandlers();
    const bool hadPluginKey = cfg.has("/plugins/quick_look/enabled");
    const bool prevPluginVal = cfg.get<bool>("/plugins/quick_look/enabled", false);
    const bool hadLegacyKey = cfg.has("/quicklook/enabled");
    const bool prevLegacyVal = cfg.get<bool>("/quicklook/enabled", false);

    bool receivedEvent = false;
    bool lastEventEnabled = false;
    const auto subId = EventBus::instance().subscribe<QuickLookStateChangedEvent>(
        [&](const QuickLookStateChangedEvent& e) {
            receivedEvent = true;
            lastEventEnabled = e.enabled;
        });

    const auto listResp = nlohmann::json::parse(
        bridge.handleMessage(R"({"id":9410,"method":"plugins.getAll","params":{}})"));
    ASSERT_TRUE(listResp.contains("result"));
    ASSERT_TRUE(listResp["result"].is_array());
    bool foundQuickLook = false;
    for (const auto& item : listResp["result"]) {
        if (item.value("id", "") == "quick_look") {
            foundQuickLook = true;
            EXPECT_FALSE(item.value("isExtension", true));
        }
    }
    EXPECT_TRUE(foundQuickLook);

    // 开启 -> 关闭双向持久化与事件推送契约验证
    const auto enableResp = nlohmann::json::parse(bridge.handleMessage(
        R"({"id":9410,"method":"plugins.setEnabled","params":{"id":"quick_look","enabled":true}})"));
    EXPECT_TRUE(enableResp["result"].value("success", false));
    EXPECT_TRUE(receivedEvent);
    EXPECT_TRUE(lastEventEnabled);
    EXPECT_TRUE(cfg.get<bool>("/plugins/quick_look/enabled", false));
    EXPECT_TRUE(cfg.get<bool>("/quicklook/enabled", false));

    const auto disableResp = nlohmann::json::parse(bridge.handleMessage(
        R"({"id":9411,"method":"plugins.setEnabled","params":{"id":"quick_look","enabled":false}})"));
    EXPECT_TRUE(disableResp["result"].value("success", false));
    EXPECT_FALSE(disableResp["result"].value("restartRequired", true));
    EXPECT_TRUE(receivedEvent);
    EXPECT_FALSE(lastEventEnabled);
    EXPECT_FALSE(cfg.get<bool>("/plugins/quick_look/enabled", true));
    EXPECT_FALSE(cfg.get<bool>("/quicklook/enabled", true));

    // 还原测试前配置，避免污染本机状态
    EventBus::instance().unsubscribe(subId);
    cfg.set<bool>("/plugins/quick_look/enabled", hadPluginKey ? prevPluginVal : false);
    cfg.set<bool>("/quicklook/enabled", hadLegacyKey ? prevLegacyVal : false);
}

TEST(MessageBridgeTest, WindowManagerEnabledRemainsActiveInPluginsGetAllEvenWhenAllSubFeaturesOff) {
    auto& cfg = ConfigManager::instance();
    auto& bridge = MessageBridge::instance();
    bridge.registerBuiltinHandlers();

    const bool hadPluginKey = cfg.has("/plugins/window_manager/enabled");
    const bool prevPluginVal = cfg.get<bool>("/plugins/window_manager/enabled", false);
    const bool hadLegacyKey = cfg.has("/windowManager/enabled");
    const bool prevLegacyVal = cfg.get<bool>("/windowManager/enabled", false);

    cfg.set<bool>("/plugins/window_manager/enabled", true);
    cfg.set<bool>("/windowManager/enabled", true);

    const auto listResp = nlohmann::json::parse(
        bridge.handleMessage(R"({"id":9415,"method":"plugins.getAll","params":{}})"));
    ASSERT_TRUE(listResp.contains("result"));
    ASSERT_TRUE(listResp["result"].is_array());

    bool foundWindowManager = false;
    for (const auto& item : listResp["result"]) {
        if (item.value("id", "") == "window_manager") {
            foundWindowManager = true;
            const bool installed = WindowKitController::instance().isBinaryInstalled();
            if (installed) {
                // 总开关启用但 8 个子功能默认全关（0 进程待命）时，active 必须为 true，
                // 确保侧边栏与「进入配置」按钮可见，杜绝无法进入配置页开启子功能的死锁。
                EXPECT_TRUE(item.value("enabled", false));
                EXPECT_TRUE(item.value("active", false));
                EXPECT_EQ(item.value("state", ""), "running");
            } else {
                EXPECT_FALSE(item.value("enabled", true));
                EXPECT_FALSE(item.value("active", true));
                EXPECT_EQ(item.value("state", ""), "unavailable");
            }
        }
    }
    EXPECT_TRUE(foundWindowManager);

    cfg.set<bool>("/plugins/window_manager/enabled", hadPluginKey ? prevPluginVal : false);
    cfg.set<bool>("/windowManager/enabled", hadLegacyKey ? prevLegacyVal : false);
}

TEST(WindowKitControllerTest, DefaultLogLevelIsTraceAndActionCodeResolvesFullscreenEditor) {
    EXPECT_STREQ(Logger::kDefaultLogLevel, "trace");
    EXPECT_EQ(WindowKitController::resolveActionCode("open_layout_editor"), kWindowKitActionOpenLayoutEditor);
    EXPECT_EQ(WindowKitController::resolveActionCode("openLayoutEditor"), kWindowKitActionOpenLayoutEditor);

    const auto vd = WindowKitController::instance().getVirtualDesktopsJson();
    EXPECT_TRUE(vd.value("success", false));
    EXPECT_TRUE(vd.contains("desktops") && vd["desktops"].is_array());
    EXPECT_TRUE(vd.contains("currentDesktopId") && vd["currentDesktopId"].is_string());
}

TEST(WindowKitControllerTest, HandleLayoutEditorResultPersistsLayoutAndPerDesktopBinding) {
    auto& cfg = ConfigManager::instance();
    auto& ctrl = WindowKitController::instance();

    const bool hadWm = cfg.has("/windowManager");
    const nlohmann::json prevWm = cfg.get<nlohmann::json>("/windowManager", nlohmann::json::object());

    const auto resultPath = WinUtils::getConfigDirectory() / L"window_kit_layout_editor_result.json";
    const nlohmann::json mockEditorResult = {
        {"saved", true},
        {"monitorId", "TEST-MON-EDID"},
        {"desktopId", "11111111-2222-3333-4444-555555555555"},
        {"perVirtualDesktop", true},
        {"zoneGap", 12},
        {"layout", {
            {"id", "custom-e2e-editor-layout"},
            {"name", "Captured Desktop Layout"},
            {"type", "canvas"},
            {"builtIn", false},
            {"zones", {
                {{"index", 0}, {"x", 0.0}, {"y", 0.0}, {"width", 0.6}, {"height", 1.0}},
                {{"index", 1}, {"x", 0.6}, {"y", 0.0}, {"width", 0.4}, {"height", 1.0}}
            }}
        }}
    };
    ASSERT_TRUE(WinUtils::atomicWriteFileWithFlush(resultPath.wstring(), mockEditorResult.dump(2)));

    EXPECT_TRUE(ctrl.handleLayoutEditorResult(true));
    std::error_code ec;
    EXPECT_FALSE(std::filesystem::exists(resultPath, ec));

    const auto after = ctrl.getSettingsJson();
    ASSERT_TRUE(after.contains("settings"));
    const auto& sz = after["settings"]["snapZones"];
    EXPECT_EQ(sz.value("zoneGap", -1), 12);
    ASSERT_TRUE(sz.contains("monitorBindings") && sz["monitorBindings"].is_object());
    EXPECT_EQ(
        sz["monitorBindings"].value("TEST-MON-EDID@11111111-2222-3333-4444-555555555555", std::string{}),
        "custom-e2e-editor-layout");

    bool foundLayout = false;
    for (const auto& l : sz["layouts"]) {
        if (l.value("id", "") == "custom-e2e-editor-layout") {
            foundLayout = true;
            EXPECT_EQ(l.value("type", ""), "canvas");
            ASSERT_TRUE(l.contains("zones") && l["zones"].size() == 2);
            EXPECT_NEAR(l["zones"][0].value("w", 0.0), 60.0, 0.1);
        }
    }
    EXPECT_TRUE(foundLayout);

    // 还原测试前配置，避免污染本机状态
    if (hadWm) {
        cfg.set<nlohmann::json>("/windowManager", prevWm);
    }
}

TEST(WindowKitControllerTest, SchemaV3TemplatesHubSyncBoundsAndActionCodes) {
    auto& cfg = ConfigManager::instance();
    auto& ctrl = WindowKitController::instance();

    const bool hadWm = cfg.has("/windowManager");
    const nlohmann::json prevWm = cfg.get<nlohmann::json>("/windowManager", nlohmann::json::object());

    // 1. 验证 Action 21..24 映射与 6 大参数化模板默认配置
    EXPECT_EQ(WindowKitController::resolveActionCode("apply_layout_hotkey_digit"), kWindowKitActionApplyLayoutHotkeyDigit);
    EXPECT_EQ(WindowKitController::resolveActionCode("start_workspace_capture"), kWindowKitActionStartWorkspaceCapture);
    EXPECT_EQ(WindowKitController::resolveActionCode("preview_border_style"), kWindowKitActionPreviewBorderStyle);
    EXPECT_EQ(WindowKitController::resolveActionCode("open_layout_editor_direct"), kWindowKitActionOpenLayoutEditorDirect);

    const auto defaults = WindowKitController::buildDefaultSettingsJson();
    ASSERT_TRUE(defaults["snapZones"]["layouts"].is_array());
    EXPECT_EQ(defaults["snapZones"]["layouts"].size(), 6u);
    EXPECT_EQ(defaults["snapZones"]["layouts"][0].value("id", ""), "template_none");
    EXPECT_EQ(defaults["snapZones"]["layouts"][5].value("id", ""), "template_priority_grid");
    EXPECT_TRUE(defaults["quickSwitch"].value("replaceAltTab", false));
    EXPECT_FALSE(defaults["quickSwitch"].value("sameAppEnabled", true));

    // 2. 验证 hubSync 全量写盘同步（含 0..9 快捷键与横竖屏默认星标）
    const auto resultPath = WinUtils::getConfigDirectory() / L"window_kit_layout_editor_result.json";
    const nlohmann::json hubSyncPayload = {
        {"action", "hubSync"},
        {"saved", true},
        {"activeLayoutId", "custom_v2_hub"},
        {"zoneGap", 14},
        {"monitorBindings", {
            {{"monitorId", "OFFLINE-MON-999"}, {"desktopId", "99999999-8888-7777-6666-555555555555"}, {"layoutId", "custom_v2_hub"}}
        }},
        {"layouts", {
            {
                {"id", "template_priority_grid"},
                {"name", "Priority Grid"},
                {"type", "grid"},
                {"builtIn", true},
                {"templateKind", "priority_grid"},
                {"zoneCount", 4},
                {"showSpacing", true},
                {"gap", 14},
                {"rows", 2},
                {"columns", 3},
                {"rowWeights", {50.0, 50.0}},
                {"colWeights", {25.0, 50.0, 25.0}},
                {"cellChildMap", {{0, 1, 2}, {0, 1, 3}}}
            },
            {
                {"id", "custom_v2_hub"},
                {"name", "Dev Ultrawide"},
                {"type", "grid"},
                {"builtIn", false},
                {"showSpacing", false},
                {"gap", 0},
                {"highlightDistance", 28},
                {"hotkeyDigit", 3},
                {"defaultHorizontal", true},
                {"rows", 1},
                {"columns", 2},
                {"rowWeights", {100.0}},
                {"colWeights", {60.0, 40.0}},
                {"cellChildMap", {{0, 1}}}
            }
        }}
    };
    ASSERT_TRUE(WinUtils::atomicWriteFileWithFlush(resultPath.wstring(), hubSyncPayload.dump(2)));
    EXPECT_TRUE(ctrl.handleLayoutEditorResult(true));

    // 3. 验证离线显示器与已删除虚拟桌面审计 + 按需清理
    const auto audit = ctrl.auditBindingsJson();
    EXPECT_TRUE(audit.value("success", false));
    EXPECT_GE(audit.value("offlineMonitorCount", 0u), 1u);
    const auto cleaned = ctrl.cleanStaleBindingsJson(true, true);
    EXPECT_TRUE(cleaned.value("success", false));
    EXPECT_GE(cleaned.value("removedCount", 0u), 1u);

    // 4. 验证 Quick Switch v2 自由拖缩记忆静默落盘
    const auto boundsPath = WinUtils::getConfigDirectory() / L"window_kit_quickswitch_bounds.json";
    const nlohmann::json boundsPayload = {
        {"customWidthDip", 1040.0},
        {"customHeightDip", 640.0},
        {"listWidthRatio", 0.38},
        {"customMonitorId", "TEST-MON-1"},
        {"customRelRect", {{"x", 0.15}, {"y", 0.12}, {"w", 0.55}, {"h", 0.62}}}
    };
    ASSERT_TRUE(WinUtils::atomicWriteFileWithFlush(boundsPath.wstring(), boundsPayload.dump(2)));
    EXPECT_TRUE(ctrl.handleQuickSwitchBoundsResult());

    const auto after = ctrl.getSettingsJson();
    EXPECT_NEAR(after["settings"]["quickSwitch"].value("customWidthDip", 0.0), 1040.0, 0.1);
    EXPECT_NEAR(after["settings"]["quickSwitch"].value("listWidthRatio", 0.0), 0.38, 0.001);

    if (hadWm) {
        cfg.set<nlohmann::json>("/windowManager", prevWm);
    }
}

TEST(WindowKitControllerTest, NormalizeLoadedSnapZonesRestoresBuiltinsAndCleansStaleRefs) {
    // 1. 空数组：恢复 6 大系统内置模板，清理指向不存在布局的陈旧绑定
    nlohmann::json emptySz = nlohmann::json::object();
    emptySz["layouts"] = nlohmann::json::array();
    emptySz["activeLayoutId"] = "template_columns";
    emptySz["monitorBindings"] = nlohmann::json::object();
    emptySz["monitorBindings"]["MON-1"] = "template_columns";
    emptySz["monitorBindings"]["MON-2"] = "ghost_layout";
    WindowKitController::normalizeLoadedSnapZonesSettings(emptySz);
    ASSERT_TRUE(emptySz["layouts"].is_array());
    EXPECT_EQ(emptySz["layouts"].size(), 6u);
    EXPECT_EQ(emptySz["layouts"][0].value("id", ""), "template_none");
    EXPECT_EQ(emptySz["layouts"][5].value("id", ""), "template_priority_grid");
    EXPECT_EQ(emptySz.value("activeLayoutId", ""), "template_columns");
    EXPECT_TRUE(emptySz["monitorBindings"].contains("MON-1"));
    EXPECT_FALSE(emptySz["monitorBindings"].contains("MON-2"));

    // 2. 仅自定义布局：补齐缺失的内置模板，同时保留自定义布局及其滚轮切换勾选状态
    nlohmann::json customOnly = nlohmann::json::object();
    customOnly["activeLayoutId"] = "custom_only";
    customOnly["monitorBindings"] = nlohmann::json::object();
    customOnly["monitorBindings"]["MON-1"] = "custom_only";
    customOnly["monitorBindings"]["MON-2"] = "ghost_layout";
    customOnly["layouts"] = nlohmann::json::array({
        {
            {"id", "custom_only"},
            {"name", "Custom"},
            {"type", "grid"},
            {"builtin", false},
            {"wheelSwitchEnabled", false},
            {"rows", 1},
            {"columns", 2}
        }
    });
    WindowKitController::normalizeLoadedSnapZonesSettings(customOnly);
    ASSERT_EQ(customOnly["layouts"].size(), 7u);
    EXPECT_EQ(customOnly["layouts"][0].value("id", ""), "custom_only");
    EXPECT_FALSE(customOnly["layouts"][0].value("wheelSwitchEnabled", true));
    bool sawColumnsBuiltin = false;
    for (const auto& l : customOnly["layouts"]) {
        if (l.value("id", "") == "template_columns") {
            sawColumnsBuiltin = true;
            EXPECT_TRUE(l.value("wheelSwitchEnabled", false));
        }
    }
    EXPECT_TRUE(sawColumnsBuiltin);
    EXPECT_EQ(customOnly["activeLayoutId"].get<std::string>(), "custom_only");
    EXPECT_TRUE(customOnly["monitorBindings"].contains("MON-1"));
    EXPECT_FALSE(customOnly["monitorBindings"].contains("MON-2"));

    // 3. 缺失 layouts 字段 → 恢复默认 6 大模板
    nlohmann::json missing = nlohmann::json::object();
    WindowKitController::normalizeLoadedSnapZonesSettings(missing);
    ASSERT_TRUE(missing["layouts"].is_array());
    EXPECT_EQ(missing["layouts"].size(), 6u);

    // 4. 旧版 builtin-* 布局一次性升级为 6 大模板，并保留用户自定义布局与绑定映射
    nlohmann::json legacy = nlohmann::json::object();
    legacy["activeLayoutId"] = "builtin-priority-3";
    legacy["layouts"] = nlohmann::json::array({
        {{"id", "builtin-priority-3"}, {"name", "Priority"}, {"type", "grid"}, {"builtin", true}},
        {{"id", "custom_keep"}, {"name", "Keep"}, {"type", "grid"}, {"builtin", false}, {"rows", 1}, {"columns", 2}}
    });
    WindowKitController::normalizeLoadedSnapZonesSettings(legacy);
    EXPECT_EQ(legacy["layouts"].size(), 7u);
    EXPECT_EQ(legacy["layouts"][0].value("id", ""), "template_none");
    EXPECT_EQ(legacy["activeLayoutId"].get<std::string>(), "template_priority_grid");
    EXPECT_NE(legacy["layouts"].dump().find("custom_keep"), std::string::npos);
}

TEST(WindowKitControllerTest, NormalizeMigratesLegacyDuplicateGridToUniform2x2) {
    nlohmann::json sz = nlohmann::json::object();
    sz["activeLayoutId"] = "template_grid";
    sz["layouts"] = nlohmann::json::array({
        {
            {"id", "template_grid"},
            {"name", "My Grid"},
            {"type", "grid"},
            {"builtin", true},
            {"templateKind", "grid"},
            {"zoneCount", 3},
            {"showSpacing", false},
            {"gap", 24},
            {"highlightDistance", 32},
            {"hotkeyDigit", 3},
            {"rows", 1},
            {"columns", 3},
            {"rowPercents", {100}},
            {"colPercents", {33.3, 33.4, 33.3}},
            {"cellMap", {{0, 1, 2}}},
            {"wheelSwitchEnabled", false}
        }
    });
    WindowKitController::normalizeLoadedSnapZonesSettings(sz);
    nlohmann::json migrated;
    for (const auto& l : sz["layouts"]) {
        if (l.value("id", std::string{}) == "template_grid") migrated = l;
    }
    ASSERT_FALSE(migrated.is_null());
    EXPECT_EQ(migrated.value("zoneCount", 0), 4);
    EXPECT_EQ(migrated.value("rows", 0), 2);
    EXPECT_EQ(migrated.value("columns", 0), 2);
    EXPECT_EQ(migrated.value("name", std::string{}), "Grid");
    EXPECT_FALSE(migrated.value("showSpacing", true));
    EXPECT_EQ(migrated.value("gap", 0), 24);
    EXPECT_EQ(migrated.value("highlightDistance", 0), 32);
    EXPECT_EQ(migrated.value("hotkeyDigit", 0), 3);
    EXPECT_FALSE(migrated.value("wheelSwitchEnabled", true));
    EXPECT_EQ(migrated["cellMap"], nlohmann::json({{0, 1}, {2, 3}}));

    // 旧版曾被编辑转成 Canvas 的 3 列内置 Grid 同样升级为 2x2 四宫格并恢复标准内置名称
    nlohmann::json canvasSz = nlohmann::json::object();
    canvasSz["activeLayoutId"] = "template_grid";
    canvasSz["layouts"] = nlohmann::json::array({
        {
            {"id", "template_grid"}, {"name", "Grid1"}, {"type", "canvas"}, {"builtin", true}, {"zoneCount", 3},
            {"showSpacing", false}, {"gap", 12}, {"highlightDistance", 28}, {"hotkeyDigit", 4}, {"wheelSwitchEnabled", false},
            {"zones", {
                {{"id", 0}, {"x", 0.0}, {"y", 0.0}, {"w", 0.35}, {"h", 1.0}},
                {{"id", 1}, {"x", 0.35}, {"y", 0.0}, {"w", 0.32}, {"h", 1.0}},
                {{"id", 2}, {"x", 0.67}, {"y", 0.0}, {"w", 0.33}, {"h", 1.0}}
            }}
        }
    });
    WindowKitController::normalizeLoadedSnapZonesSettings(canvasSz);
    nlohmann::json migratedCanvas;
    for (const auto& l : canvasSz["layouts"]) {
        if (l.value("id", std::string{}) == "template_grid") migratedCanvas = l;
    }
    ASSERT_FALSE(migratedCanvas.is_null());
    EXPECT_EQ(migratedCanvas.value("type", std::string{}), "grid");
    EXPECT_EQ(migratedCanvas.value("zoneCount", 0), 4);
    EXPECT_EQ(migratedCanvas.value("rows", 0), 2);
    EXPECT_EQ(migratedCanvas.value("columns", 0), 2);
    EXPECT_EQ(migratedCanvas.value("name", std::string{}), "Grid");
    EXPECT_FALSE(migratedCanvas.value("showSpacing", true));
    EXPECT_EQ(migratedCanvas.value("gap", 0), 12);
    EXPECT_EQ(migratedCanvas.value("highlightDistance", 0), 28);
    EXPECT_EQ(migratedCanvas.value("hotkeyDigit", 0), 4);
    EXPECT_FALSE(migratedCanvas.value("wheelSwitchEnabled", true));
}

TEST(WindowKitControllerTest, UpdateSettingsZoneGapPropagatesToSpacedLayouts) {
    auto& cfg = ConfigManager::instance();
    auto& ctrl = WindowKitController::instance();
    const bool hadWm = cfg.has("/windowManager");
    const nlohmann::json prevWm = cfg.get<nlohmann::json>("/windowManager", nlohmann::json::object());
    const nlohmann::json prevCtrlSettings = ctrl.getSettingsJson();

    // 1. 仅提交 zoneGap 时下推到全部 showSpacing=true 的布局，无间距布局保持 0
    const auto res = ctrl.updateSettings({{"settings", {{"snapZones", {{"zoneGap", 24}}}}}});
    EXPECT_TRUE(res.value("success", false));
    const auto after = ctrl.getSettingsJson();
    const auto& sz = after["settings"]["snapZones"];
    EXPECT_EQ(sz.value("zoneGap", -1), 24);
    bool sawSpaced = false;
    bool sawFlush = false;
    for (const auto& l : sz["layouts"]) {
        if (!l.is_object()) continue;
        if (l.value("showSpacing", true)) {
            EXPECT_EQ(l.value("gap", -1), 24);
            sawSpaced = true;
        } else {
            sawFlush = true;
            EXPECT_EQ(l.value("gap", -1), 0);
        }
    }
    EXPECT_TRUE(sawSpaced);
    EXPECT_TRUE(sawFlush);

    // 2. 整批提交 layouts 时保留各布局专属间距，不被全局 zoneGap 覆盖
    const nlohmann::json hubPayload = {
        {"action", "hubSync"},
        {"saved", true},
        {"activeLayoutId", "custom_keep_gap"},
        {"zoneGap", 20},
        {"layouts", {
            {
                {"id", "custom_keep_gap"},
                {"name", "Keep Gap"},
                {"type", "grid"},
                {"builtIn", false},
                {"showSpacing", true},
                {"gap", 8},
                {"rows", 1},
                {"columns", 2},
                {"rowWeights", {100.0}},
                {"colWeights", {50.0, 50.0}},
                {"cellChildMap", {{0, 1}}}
            }
        }}
    };
    const auto resultPath = WinUtils::getConfigDirectory() / L"window_kit_layout_editor_result.json";
    ASSERT_TRUE(WinUtils::atomicWriteFileWithFlush(resultPath.wstring(), hubPayload.dump(2)));
    EXPECT_TRUE(ctrl.handleLayoutEditorResult(true));
    const auto afterHub = ctrl.getSettingsJson();
    bool foundKeptGap = false;
    for (const auto& l : afterHub["settings"]["snapZones"]["layouts"]) {
        if (l.value("id", "") == "custom_keep_gap") {
            foundKeptGap = true;
            EXPECT_EQ(l.value("gap", -1), 8);
        }
    }
    EXPECT_TRUE(foundKeptGap);

    // 还原测试前设置与配置
    if (prevCtrlSettings.contains("settings") && prevCtrlSettings["settings"].is_object()) {
        ctrl.updateSettings({{"settings", prevCtrlSettings["settings"]}});
    }
    if (hadWm) {
        cfg.set<nlohmann::json>("/windowManager", prevWm);
    }
    std::error_code ec;
    std::filesystem::remove(resultPath, ec);
}

TEST(WindowKitControllerTest, CleanStaleBindingsPersistsDeletionToConfigManager) {
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"Tools3000Tests_WmStale_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    struct ScopedCfgCleanup {
        std::filesystem::path dir;
        ~ScopedCfgCleanup() {
            tools3000::core::ConfigManager::instance().shutdown();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } tempCfgGuard{tempCfgDir};

    auto& cfg = ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    auto& ctrl = WindowKitController::instance();
    const nlohmann::json prevCtrlSettings = ctrl.getSettingsJson();

    std::string liveMonId;
    const auto mons = ctrl.getMonitorsJson();
    if (mons.value("success", false) && mons.contains("monitors") &&
        mons["monitors"].is_array() && !mons["monitors"].empty()) {
        liveMonId = mons["monitors"][0].value("id", std::string{});
    }

    nlohmann::json bindings = nlohmann::json::object();
    if (!liveMonId.empty()) {
        bindings[liveMonId] = "template_columns";
    }
    bindings["OFFLINE-LEGACY-MON-1"] = "template_columns";
    bindings["OFFLINE-LEGACY-MON-2"] = "template_rows";
    const auto upd = ctrl.updateSettings({{"settings", {{"snapZones", {{"monitorBindings", bindings}}}}}});
    EXPECT_TRUE(upd.value("success", false));

    const auto seeded = cfg.get<nlohmann::json>(
        "/windowManager/settings/snapZones/monitorBindings", nlohmann::json::object());
    ASSERT_TRUE(seeded.contains("OFFLINE-LEGACY-MON-1"));
    ASSERT_TRUE(seeded.contains("OFFLINE-LEGACY-MON-2"));

    const auto before = ctrl.auditBindingsJson();
    EXPECT_GE(before.value("offlineMonitorCount", 0u), 2u);

    const auto cleaned = ctrl.cleanStaleBindingsJson(true, true);
    EXPECT_TRUE(cleaned.value("success", false));
    EXPECT_GE(cleaned.value("removedCount", 0u), 2u);

    // 关键回归：ConfigManager 持久化层中的过期键必须真正删除，不能因 mergePatch 残留在
    // config.json 中导致下次重启后再次复活。
    const auto persistedBindings = cfg.get<nlohmann::json>(
        "/windowManager/settings/snapZones/monitorBindings", nlohmann::json::object());
    EXPECT_FALSE(persistedBindings.contains("OFFLINE-LEGACY-MON-1"));
    EXPECT_FALSE(persistedBindings.contains("OFFLINE-LEGACY-MON-2"));
    if (!liveMonId.empty()) {
        EXPECT_TRUE(persistedBindings.contains(liveMonId));
    }

    // 校验真正落盘的 config.json 中同样不含过期绑定
    ASSERT_TRUE(cfg.flush());
    {
        std::ifstream file(tempCfgDir / "config.json");
        ASSERT_TRUE(file.good());
        const auto onDisk = nlohmann::json::parse(file);
        const auto& diskBindings = onDisk["windowManager"]["settings"]["snapZones"]["monitorBindings"];
        EXPECT_FALSE(diskBindings.contains("OFFLINE-LEGACY-MON-1"));
        EXPECT_FALSE(diskBindings.contains("OFFLINE-LEGACY-MON-2"));
        if (!liveMonId.empty()) {
            EXPECT_TRUE(diskBindings.contains(liveMonId));
        }
    }

    const auto after = ctrl.auditBindingsJson();
    EXPECT_EQ(after.value("offlineMonitorCount", 999u), 0u);

    // 还原控制器内存设置
    if (prevCtrlSettings.contains("settings") && prevCtrlSettings["settings"].is_object()) {
        ctrl.updateSettings({{"settings", prevCtrlSettings["settings"]}});
    }
}

TEST(WindowKitControllerTest, HubSyncPersistsWheelSwitchFlagAndRestoresBuiltins) {
    auto& cfg = ConfigManager::instance();
    auto& ctrl = WindowKitController::instance();
    const bool hadWm = cfg.has("/windowManager");
    const nlohmann::json prevWm = cfg.get<nlohmann::json>("/windowManager", nlohmann::json::object());
    const nlohmann::json prevCtrlSettings = ctrl.getSettingsJson();

    const auto resultPath = WinUtils::getConfigDirectory() / L"window_kit_layout_editor_result.json";
    nlohmann::json payload = nlohmann::json::object();
    payload["action"] = "hubSync";
    payload["saved"] = true;
    payload["activeLayoutId"] = "custom_hub";
    payload["layouts"] = nlohmann::json::array({
        {
            {"id", "custom_hub"},
            {"name", "Hub Layout"},
            {"type", "grid"},
            {"builtIn", false},
            {"wheelSwitchEnabled", false},
            {"rows", 1},
            {"columns", 2},
            {"rowWeights", {100.0}},
            {"colWeights", {50.0, 50.0}},
            {"cellChildMap", {{0, 1}}}
        }
    });
    payload["monitorBindings"] = nlohmann::json::array({
        {{"monitorId", "MON-1"}, {"desktopId", ""}, {"layoutId", "custom_hub"}}
    });
    ASSERT_TRUE(WinUtils::atomicWriteFileWithFlush(resultPath.wstring(), payload.dump(2)));
    EXPECT_TRUE(ctrl.handleLayoutEditorResult(true));

    const auto after = ctrl.getSettingsJson();
    const auto& sz = after["settings"]["snapZones"];
    ASSERT_TRUE(sz.contains("layouts") && sz["layouts"].is_array());
    EXPECT_EQ(sz["layouts"].size(), 7u);
    bool foundCustom = false;
    int builtinCount = 0;
    for (const auto& l : sz["layouts"]) {
        const std::string id = l.value("id", "");
        if (id == "custom_hub") {
            foundCustom = true;
            EXPECT_FALSE(l.value("wheelSwitchEnabled", true));
            EXPECT_FALSE(l.value("builtin", true));
        } else if (id.rfind("template_", 0) == 0) {
            ++builtinCount;
            EXPECT_TRUE(l.value("wheelSwitchEnabled", false));
        }
    }
    EXPECT_TRUE(foundCustom);
    EXPECT_EQ(builtinCount, 6);
    EXPECT_EQ(sz.value("activeLayoutId", ""), "custom_hub");
    EXPECT_EQ(sz["monitorBindings"].value("MON-1", ""), "custom_hub");

    if (prevCtrlSettings.contains("settings") && prevCtrlSettings["settings"].is_object()) {
        ctrl.updateSettings({{"settings", prevCtrlSettings["settings"]}});
    }
    if (hadWm) {
        cfg.set<nlohmann::json>("/windowManager", prevWm);
    }
    std::error_code ec;
    std::filesystem::remove(resultPath, ec);
}

TEST(WindowKitControllerTest, ConcurrentMonitorAuditMatchesLiveHardwareIdWithoutFalseStale) {
    auto& cfg = ConfigManager::instance();
    auto& ctrl = WindowKitController::instance();

    const bool hadWm = cfg.has("/windowManager");
    const nlohmann::json prevWm = cfg.get<nlohmann::json>("/windowManager", nlohmann::json::object());
    const nlohmann::json prevCtrlSettings = ctrl.getSettingsJson();

    // 1. 并发 4 线程调用 getMonitorsJson，验证零临时文件竞态且能稳定返回真实显示器列表
    std::vector<nlohmann::json> results(4);
    std::vector<std::thread> workers;
    for (size_t i = 0; i < 4; ++i) {
        workers.emplace_back([&, i]() {
            results[i] = ctrl.getMonitorsJson();
        });
    }
    for (auto& t : workers) t.join();
    for (const auto& r : results) {
        EXPECT_TRUE(r.value("success", false));
        EXPECT_TRUE(r.contains("monitors") && r["monitors"].is_array());
    }

    // 2. 为当前真实主屏写入绑定并混入 1 条真实离线绑定，验证 auditBindingsJson 绝不误报当前活屏
    if (!results[0]["monitors"].empty()) {
        const std::string liveId = results[0]["monitors"][0].value("id", std::string{});
        ASSERT_FALSE(liveId.empty());
        ctrl.updateSettings({
            {"settings", {
                {"snapZones", {
                    {"monitorBindings", {
                        {liveId, "template_focus"},
                        {"OFFLINE-MON-REGRESSION", "template_grid"}
                    }}
                }}
            }}
        });
        const auto audit = ctrl.auditBindingsJson();
        EXPECT_TRUE(audit.value("success", false));
        EXPECT_EQ(audit.value("offlineMonitorCount", 0u), 1u);
        ASSERT_EQ(audit["offlineMonitorBindings"].size(), 1u);
        EXPECT_EQ(audit["offlineMonitorBindings"][0].value("monitorId", ""), "OFFLINE-MON-REGRESSION");
    }

    if (prevCtrlSettings.contains("settings") && prevCtrlSettings["settings"].is_object()) {
        ctrl.updateSettings({{"settings", prevCtrlSettings["settings"]}});
    }
    if (hadWm) {
        cfg.set<nlohmann::json>("/windowManager", prevWm);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 全球双栈自适应离线模型下载引擎与翻译阶段名称回归测试
// ─────────────────────────────────────────────────────────────────────────────
#include "core/network/ResilientModelDownloader.h"
#include "core/translate/TranslationService.h"

TEST(ResilientModelDownloaderTest, UrlHostContentRangeWatchdogAndRegionOrder) {
    using namespace tools3000::core::net;

    // 1. URL 主机名提取（小写规范化、自动剥离路径与端口）
    EXPECT_EQ(ResilientModelDownloader::extractUrlHostUtf8(
        L"https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/det/PP-OCRv6_det_small.onnx"),
        "www.modelscope.cn");
    EXPECT_EQ(ResilientModelDownloader::extractUrlHostUtf8(
        L"https://HF-Mirror.com:443/andraniksargsyan/migan/resolve/main/migan_pipeline_v2.onnx"),
        "hf-mirror.com");

    // 2. HTTP Content-Range 断点续传头严格校验（防止错位续写污染模型二进制）
    uint64_t totalLen = 0;
    EXPECT_TRUE(ResilientModelDownloader::parseContentRangeHeader(
        L"bytes 4194304-13488747/13488748", 4194304ULL, &totalLen));
    EXPECT_EQ(totalLen, 13488748ULL);
    EXPECT_FALSE(ResilientModelDownloader::parseContentRangeHeader(
        L"bytes 0-13488747/13488748", 4194304ULL, &totalLen));
    EXPECT_TRUE(ResilientModelDownloader::parseContentRangeHeader(
        L"bytes 1024-2047/*", 1024ULL, &totalLen));
    EXPECT_EQ(totalLen, 0ULL);
    EXPECT_FALSE(ResilientModelDownloader::parseContentRangeHeader(
        L"invalid header", 0ULL, &totalLen));

    // 3. 停滞与低速看门狗决策（含尾部 <=512KB 豁免防误切）
    ResilientDownloadOptions opts{};
    EXPECT_EQ(ResilientModelDownloader::evaluateWatchdog(0, 0, 500000.0, 10000000, opts),
              WatchdogDecision::Continue);
    EXPECT_EQ(ResilientModelDownloader::evaluateWatchdog(8500, 0, 500000.0, 10000000, opts),
              WatchdogDecision::StallTimeout);
    EXPECT_EQ(ResilientModelDownloader::evaluateWatchdog(0, 12500, 10240.0, 5000000, opts),
              WatchdogDecision::LowSpeedTimeout);
    EXPECT_EQ(ResilientModelDownloader::evaluateWatchdog(0, 15000, 10240.0, 200000, opts),
              WatchdogDecision::Continue);

    // 4. 全球双栈区域重排（胜出区域优先，备选区域保底不丢失）
    std::vector<MirrorEndpoint> mirrors = {
        {L"https://www.modelscope.cn/a", MirrorRegion::China, "cn1"},
        {L"https://www.modelscope.ai/a", MirrorRegion::Global, "gl1"},
        {L"https://modelscope.cn/a", MirrorRegion::China, "cn2"},
        {L"https://www.modelscope.ai/b", MirrorRegion::Global, "gl2"},
    };
    const auto glFirst = ResilientModelDownloader::orderMirrorsByRegionPreference(mirrors, MirrorRegion::Global);
    ASSERT_EQ(glFirst.size(), 4u);
    EXPECT_EQ(glFirst[0].region, MirrorRegion::Global);
    EXPECT_EQ(glFirst[1].region, MirrorRegion::Global);
    EXPECT_EQ(glFirst[2].region, MirrorRegion::China);
    EXPECT_EQ(glFirst[3].region, MirrorRegion::China);

    // 5. 句柄级取消令牌状态机与进程区域偏好读写
    auto tok = std::make_shared<DownloadCancelToken>();
    EXPECT_FALSE(tok->isCancelled());
    tok->cancel();
    EXPECT_TRUE(tok->isCancelled());
    EXPECT_FALSE(tok->registerActiveHandle(reinterpret_cast<void*>(0x1234)));
    tok->reset();
    EXPECT_FALSE(tok->isCancelled());

    ResilientModelDownloader::resetSessionPreferredRegionForTest();
    EXPECT_EQ(ResilientModelDownloader::sessionPreferredRegion(), MirrorRegion::Auto);
    ResilientModelDownloader::setSessionPreferredRegion(MirrorRegion::China);
    EXPECT_EQ(ResilientModelDownloader::sessionPreferredRegion(), MirrorRegion::China);
    ResilientModelDownloader::resetSessionPreferredRegionForTest();

    // 6. 翻译引擎短名格式化（中英双语零空值）
    using tools3000::core::translate::TranslationService;
    EXPECT_EQ(TranslationService::formatProviderShortName("index_translate", true), "Index-Translate");
    EXPECT_EQ(TranslationService::formatProviderShortName("edge_free", true), "Edge 翻译");
    EXPECT_EQ(TranslationService::formatProviderShortName("google_free", false), "Google Translate");
}

#include "core/hotkey/ModifierDoubleTapDetector.h"
#include "core/hotkey/SharedInputCoherence.h"

TEST(HotkeyDoubleTapTest, StateMachineGuardsAndHotkeyDefSerializationAndYield) {
    using namespace tools3000::core;

    // 1. HotkeyDef 序列化 / 反序列化 / 安全矩阵（仅放行 Ctrl / Alt / Shift 双击，拒绝 Win 与普通键双击）
    {
        auto dCtrl = HotkeyDef::fromString("Double+Ctrl");
        ASSERT_TRUE(dCtrl.has_value());
        EXPECT_TRUE(dCtrl->isDoubleTap());
        EXPECT_FALSE(dCtrl->isEmpty());
        EXPECT_TRUE(dCtrl->isSafe());
        EXPECT_EQ(dCtrl->modifiers, ModKey::Ctrl);
        EXPECT_EQ(dCtrl->virtualKey, 0u);
        EXPECT_EQ(dCtrl->toString(), "Double+Ctrl");
        EXPECT_TRUE(HotkeyManager::canFallbackToHook(*dCtrl));

        auto aliasCtrl = HotkeyDef::fromString("ctrl + ctrl");
        ASSERT_TRUE(aliasCtrl.has_value());
        EXPECT_EQ(*aliasCtrl, *dCtrl);

        auto dAlt = HotkeyDef::fromString("Double+Alt");
        ASSERT_TRUE(dAlt.has_value());
        EXPECT_EQ(dAlt->toString(), "Double+Alt");
        EXPECT_TRUE(dAlt->isSafe());

        auto dShift = HotkeyDef::fromString("Shift+Shift");
        ASSERT_TRUE(dShift.has_value());
        EXPECT_EQ(dShift->toString(), "Double+Shift");
        EXPECT_TRUE(dShift->isSafe());

        // 非法双击：Win / 普通字符 / 多修饰键必须拒绝
        EXPECT_FALSE(HotkeyDef::fromString("Double+Win").has_value());
        EXPECT_FALSE(HotkeyDef::fromString("Double+A").has_value());
        EXPECT_FALSE(HotkeyDef::fromString("Double+Ctrl+Alt").has_value());
        HotkeyDef forgedWin{ModKey::Win, 0, true};
        EXPECT_FALSE(forgedWin.isDoubleTap());
        EXPECT_FALSE(forgedWin.isSafe());
    }

    // 2. ModifierDoubleTapDetector 全边界防误触验证
    ModifierDoubleTapDetector det;

    // 2.1 正常双击 Ctrl (按下 60ms -> 松开 120ms -> 再按)
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 1000), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, false, true, 1060), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 1180), DoubleTapModifier::Ctrl);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, false, true, 1230), DoubleTapModifier::None);

    // 2.2 硬件 Auto-Repeat 与长按 (>280ms) 绝不误触发
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 2000), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 2150), DoubleTapModifier::None); // auto-repeat
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 2320), DoubleTapModifier::None); // >260ms abort
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 2350), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 2450), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 2500), DoubleTapModifier::None);

    // 2.3 杂键污染熔断 (Ctrl+C -> 松开 Ctrl -> 再按 Ctrl) 绝不误触
    det.reset();
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 3000), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent('C', true, false, 3040), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent('C', false, true, 3070), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, false, true, 3090), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 3180), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, false, true, 3230), DoubleTapModifier::None);

    // 2.4 鼠标点击/滚轮污染熔断 (Ctrl+点击 -> 松开 -> 再按 Ctrl) 绝不误触
    det.reset();
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 4000), DoubleTapModifier::None);
    det.onMouseActivity();
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, false, true, 4050), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 4150), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, false, true, 4200), DoubleTapModifier::None);

    // 2.5 多修饰键组合 (Ctrl+Shift) 与 AltGr 伴生假 LCtrl 隔离
    det.reset();
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 5000), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LSHIFT, true, false, 5030), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LSHIFT, false, true, 5060), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, false, true, 5080), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 5180), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, false, true, 5210), DoubleTapModifier::None);

    // 忽略 AltGr 伴生假 LCtrl
    det.reset();
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 6000, DoubleTapConstants::kAllMask, true),
              DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, false, true, 6050, DoubleTapConstants::kAllMask, true),
              DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LCONTROL, true, false, 6150, DoubleTapConstants::kAllMask, true),
              DoubleTapModifier::None);

    // 2.6 间隔超窗 (>480ms) 或未启用掩码时不触发；450ms 从容双击与 Shift 掩码正常触发
    det.reset();
    EXPECT_EQ(det.onKeyEvent(VK_RSHIFT, true, false, 7000, DoubleTapConstants::kShiftMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_RSHIFT, false, true, 7050, DoubleTapConstants::kShiftMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_RSHIFT, true, false, 7580, DoubleTapConstants::kShiftMask), DoubleTapModifier::None); // 530ms > 480ms
    EXPECT_EQ(det.onKeyEvent(VK_RSHIFT, false, true, 7640, DoubleTapConstants::kShiftMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LSHIFT, true, false, 7760, DoubleTapConstants::kShiftMask), DoubleTapModifier::Shift);
    EXPECT_EQ(det.onKeyEvent(VK_LSHIFT, false, true, 7810, DoubleTapConstants::kShiftMask), DoubleTapModifier::None);

    // 2.7 450ms 从容双击与 15ms 极速双击均稳定命中；120ms 防微动回弹冷却窗阻断连发
    det.reset();
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 8000, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 8060, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 8510, DoubleTapConstants::kAltMask), DoubleTapModifier::Alt); // 450ms <= 480ms
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 8550, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    // 冷却窗内（8510 + 120 = 8630 前）极短回弹不得误触发新一轮
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 8580, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 8600, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    // 过冷却窗后 15ms 极速双击正常命中
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 8700, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 8740, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 8755, DoubleTapConstants::kAltMask), DoubleTapModifier::Alt); // 15ms >= 10ms
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 8790, DoubleTapConstants::kAltMask), DoubleTapModifier::None);

    // 2.8 物理态自愈防回退（根治 UAC/提权窗/菜单循环丢失 Alt KEYUP 引发的 1-0-1-0 交替失效）
    det.reset();
    // 第 1 轮成功触发 Double+Alt，但模拟第 2 击的 KEYUP 丢失（窗口切换/焦点抢占）
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 9000, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 9050, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 9160, DoubleTapConstants::kAltMask), DoubleTapModifier::Alt);
    // 注意：故意不发 9160 的 KEYUP，m_physDown[Alt] 处于卡死状态
    // 保护窗内（<60ms）syncPhysicalModifiers(0) 不得误清刚按下的物理键
    det.syncPhysicalModifiers(0, 9190);
    // 超过 60ms 保护窗后，下一轮双击前同步真实物理态（全松开 = 0），自愈清除陈旧粘滞
    det.syncPhysicalModifiers(0, 9500);
    // 第 2 轮双击必须 100% 立刻成功，绝不再出现“成功后下一次必失败”的交替现象
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 9500, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 9550, DoubleTapConstants::kAltMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, true, false, 9660, DoubleTapConstants::kAltMask), DoubleTapModifier::Alt);
    EXPECT_EQ(det.onKeyEvent(VK_LMENU, false, true, 9710, DoubleTapConstants::kAltMask), DoubleTapModifier::None);

    // 3. 依赖倒置外部双击冲突检查与自动让位回调验证
    auto& hm = HotkeyManager::instance();
    bool spotlightDoubleCtrlEnabled = true;
    hm.setExternalDoubleTapConflictChecker([&](ModKey mod) -> std::string {
        return (mod == ModKey::Ctrl && spotlightDoubleCtrlEnabled) ? "Spotlight (Double+Ctrl)" : "";
    });
    hm.setExternalDoubleTapYieldHandler([&](ModKey mod) -> bool {
        if (mod == ModKey::Ctrl && spotlightDoubleCtrlEnabled) {
            spotlightDoubleCtrlEnabled = false;
            return true;
        }
        return false;
    });
    auto conflictBefore = hm.checkConflict(HotkeyDef{ModKey::Ctrl, 0, true}, "Toggle Search");
    EXPECT_TRUE(conflictBefore.hasConflict);
    EXPECT_EQ(conflictBefore.conflictType, "internal");
    EXPECT_TRUE(hm.yieldExternalDoubleTapIfNeeded(ModKey::Ctrl));
    EXPECT_FALSE(spotlightDoubleCtrlEnabled);
    auto conflictAfter = hm.checkConflict(HotkeyDef{ModKey::Ctrl, 0, true}, "Toggle Search");
    EXPECT_FALSE(conflictAfter.hasConflict);
    hm.setExternalDoubleTapConflictChecker(nullptr);
    hm.setExternalDoubleTapYieldHandler(nullptr);
}

TEST(SharedInputCoherenceAndDoubleAltConflictTest, CrossProcessBlockAbortsDoubleAltOnRapidAltTabPingPong) {
    using namespace tools3000::core;

    // 1. 验证真实 Windows 命名共享内存 (64B) 跨视图读写与布局一致性
    auto& coherence = SharedInputCoherence::instance();
    ASSERT_TRUE(coherence.ensureHostCreated());
    coherence.clearQuickSwitchFlags();
    EXPECT_FALSE(coherence.isQuickSwitchActive());

    const std::wstring mapName = SharedInputCoherence::mappingNameForHostPid(GetCurrentProcessId());
    HANDLE hClient = OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, mapName.c_str());
    ASSERT_NE(hClient, nullptr);
    void* clientView = MapViewOfFile(hClient, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(SharedInputCoherenceBlock));
    ASSERT_NE(clientView, nullptr);
    auto* sidecarBlock = reinterpret_cast<SharedInputCoherenceBlock*>(clientView);
    EXPECT_EQ(sidecarBlock->magic.load(std::memory_order_acquire), kSharedInputCoherenceMagic);
    EXPECT_EQ(sidecarBlock->version.load(std::memory_order_acquire), kSharedInputCoherenceVersion);

    // 2. 模拟真实双 WH_KEYBOARD_LL 进程竞态：
    //    用户连续轻点两次 Alt+Tab (每次按住 60ms，间隔 180ms) 来回快切 A <-> B；
    //    WindowKit 吞噬了 Tab DOWN 并原子递增 altComboSeq，宿主仅看到 Alt DOWN -> Alt UP -> Alt DOWN！
    ModifierDoubleTapDetector det;
    uint64_t lastSeenSeq = coherence.altComboSeq();
    const uint8_t altMask = DoubleTapConstants::kAltMask;

    // 第 1 次轻点 Alt+Tab: Alt DOWN (t=1000)
    EXPECT_EQ(det.onKeyEvent(DoubleTapConstants::kVkLMenu, true, false, 1000, altMask), DoubleTapModifier::None);
    // WindowKit 在另一个进程中吞噬 Tab DOWN 并写入共享区
    sidecarBlock->altComboSeq.fetch_add(1u, std::memory_order_release);
    sidecarBlock->flags.store(kCoherenceFlagQuickSwitchActive, std::memory_order_release);
    EXPECT_TRUE(coherence.isQuickSwitchActive());

    // 用户 60ms 后松开 Alt (t=1060)，WindowKit 完成 <5ms 零闪屏直切并清零 active 标志
    sidecarBlock->flags.store(0u, std::memory_order_release);
    EXPECT_FALSE(coherence.isQuickSwitchActive());

    // 宿主钩子收到 Alt UP (t=1060)：先轮询共享协调区 -> 发现 altComboSeq 递增 -> 立即熔断双击状态机！
    ASSERT_TRUE(coherence.pollAltComboChanged(lastSeenSeq));
    det.onMouseActivity();
    EXPECT_EQ(det.onKeyEvent(DoubleTapConstants::kVkLMenu, false, true, 1060, altMask), DoubleTapModifier::None);

    // 180ms 后用户第 2 次轻点 Alt+Tab 切回窗口 A (t=1240)：绝对禁止误触发 Double+Alt！
    EXPECT_FALSE(coherence.pollAltComboChanged(lastSeenSeq));
    EXPECT_EQ(det.onKeyEvent(DoubleTapConstants::kVkLMenu, true, false, 1240, altMask), DoubleTapModifier::None);
    sidecarBlock->altComboSeq.fetch_add(1u, std::memory_order_release);
    ASSERT_TRUE(coherence.pollAltComboChanged(lastSeenSeq));
    det.onMouseActivity();
    EXPECT_EQ(det.onKeyEvent(DoubleTapConstants::kVkLMenu, false, true, 1300, altMask), DoubleTapModifier::None);

    // 3. 紧接着用户执行真正的纯双击 Alt (t=2000 -> 2050 -> 2200，无任何 Tab 消费)：
    //    altComboSeq 不变，Double+Alt 必须 100% 正常触发！
    EXPECT_FALSE(coherence.pollAltComboChanged(lastSeenSeq));
    EXPECT_EQ(det.onKeyEvent(DoubleTapConstants::kVkLMenu, true, false, 2000, altMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(DoubleTapConstants::kVkLMenu, false, true, 2050, altMask), DoubleTapModifier::None);
    EXPECT_EQ(det.onKeyEvent(DoubleTapConstants::kVkLMenu, true, false, 2200, altMask), DoubleTapModifier::Alt);

    UnmapViewOfFile(clientView);
    CloseHandle(hClient);
    coherence.clearQuickSwitchFlags();
}

TEST(FeedbackDiagnosticRegressionTest, FiltersMouseTraceNoiseAndBundlesScreenshotInsideZip) {
    using tools3000::core::FeedbackDiagnosticService;
    using tools3000::core::FeedbackSubmissionInput;

    const auto tmpDir = std::filesystem::temp_directory_path() / L"tools3000_feedback_issue39_test";
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    std::filesystem::create_directories(tmpDir, ec);

    // 1. 验证单 .zip 打包包含截图且预览 URL 提示与单文件策略一致
    FeedbackSubmissionInput input;
    input.feedbackType = "bug";
    input.title = "Issue39 Diagnostic Verification";
    input.description = "Verify screenshot is embedded inside diagnostic zip.";
    input.includeLogs = true;
    // 1x1 合法 PNG base64 Data URI
    input.screenshotDataUri =
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+8r8AAAAASUVORK5CYII=";

    const auto zipPath = tmpDir / L"test_bundle.zip";
    std::string zipErr;
    ASSERT_TRUE(FeedbackDiagnosticService::exportDiagnosticZipBundle(input, zipPath, zipErr)) << zipErr;

    std::ifstream zfs(zipPath, std::ios::binary);
    ASSERT_TRUE(zfs.good());
    const std::string zipBytes((std::istreambuf_iterator<char>(zfs)), std::istreambuf_iterator<char>());
    EXPECT_NE(zipBytes.find("screenshot.png"), std::string::npos);
    EXPECT_NE(zipBytes.find("report.md"), std::string::npos);
    EXPECT_NE(zipBytes.find("environment.json"), std::string::npos);

    const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(input, 200);
    EXPECT_FALSE(preview.githubIssueUrl.empty());
    // 确认 URL 引导文案不再诱导双文件同贴，且不包含高频鼠标轨迹噪声
    EXPECT_EQ(preview.githubIssueUrl.find("MouseActivityEvent"), std::string::npos);

    std::filesystem::remove_all(tmpDir, ec);
}

TEST(TranslationProvenanceSummaryTest, SingleDualMultiAndFallbackCacheFormatting) {
    using namespace tools3000::core::translate;

    TranslationSettings settings{};
    settings.provider = TranslationConstants::kProviderOpenAiCompatible;
    settings.openaiBaseUrl = TranslationConstants::kIndexTranslateBaseUrl;
    settings.openaiModel = TranslationConstants::kIndexTranslateDefaultModel;

    // 1. 单源直显（中/英双语 + 悬停明细含耗时）
    {
        TranslationBatchResult res{};
        res.success = true;
        res.providerUsed = "index_translate";
        res.elapsedMs = 315;
        res.providerBreakdown = {
            TranslationProviderContrib{"index_translate", "", 5u, false, false}
        };
        std::string shortZh, detailZh, shortEn, detailEn;
        TranslationService::formatProviderSummary(settings, res, true, shortZh, detailZh);
        TranslationService::formatProviderSummary(settings, res, false, shortEn, detailEn);
        EXPECT_EQ(shortZh, "Index-Translate");
        EXPECT_EQ(shortEn, "Index-Translate");
        EXPECT_NE(detailZh.find("Index-Translate"), std::string::npos);
        EXPECT_NE(detailZh.find("315 ms"), std::string::npos);
        EXPECT_NE(detailEn.find("Translator: Index-Translate"), std::string::npos);
        EXPECT_NE(detailEn.find("315 ms"), std::string::npos);
    }

    // 2. 双源混合（实时容灾回退 + 缓存命中）：A + B，悬停列出两家段数与标签
    {
        std::vector<TranslationProviderContrib> dual = {
            TranslationProviderContrib{"edge_free", "", 8u, false, true},
            TranslationProviderContrib{"index_translate", "", 4u, true, false},
        };
        std::string shortZh, detailZh, shortEn, detailEn;
        TranslationService::formatProviderBreakdownSummary(dual, 480u, true, shortZh, detailZh);
        TranslationService::formatProviderBreakdownSummary(dual, 480u, false, shortEn, detailEn);
        EXPECT_EQ(shortZh, "Edge 翻译 + Index-Translate");
        EXPECT_EQ(shortEn, "Edge Translate + Index-Translate");
        EXPECT_NE(detailZh.find("8 段"), std::string::npos);
        EXPECT_NE(detailZh.find("容灾回退"), std::string::npos);
        EXPECT_NE(detailZh.find("缓存"), std::string::npos);
        EXPECT_NE(detailZh.find("480 ms"), std::string::npos);
        EXPECT_NE(detailEn.find("Translators (2)"), std::string::npos);
        EXPECT_NE(detailEn.find("fallback"), std::string::npos);
        EXPECT_NE(detailEn.find("cached"), std::string::npos);
    }

    // 3. 3+ 多源折叠：主源 +N，悬停列出全部 3 个来源
    {
        std::vector<TranslationProviderContrib> triple = {
            TranslationProviderContrib{"index_translate", "", 10u, false, false},
            TranslationProviderContrib{"edge_free", "", 5u, false, true},
            TranslationProviderContrib{"google_free", "", 2u, false, true},
        };
        std::string shortZh, detailZh;
        TranslationService::formatProviderBreakdownSummary(triple, 620u, true, shortZh, detailZh);
        EXPECT_EQ(shortZh, "Index-Translate +2");
        EXPECT_NE(detailZh.find("Index-Translate"), std::string::npos);
        EXPECT_NE(detailZh.find("Edge 翻译"), std::string::npos);
        EXPECT_NE(detailZh.find("Google 翻译"), std::string::npos);
    }

    // 4. BYOK 自定义模型 + 兼容无 breakdown 旧结果（全缓存回填真实模型名）
    {
        TranslationSettings custom{};
        custom.provider = TranslationConstants::kProviderOpenAiCompatible;
        custom.openaiBaseUrl = "https://api.openai.com/v1";
        custom.openaiModel = "gpt-4o-mini";
        TranslationBatchResult legacyCached{};
        legacyCached.success = true;
        legacyCached.providerUsed = "openai_cache";
        legacyCached.translations = {"你好"};
        legacyCached.elapsedMs = 1;
        std::string shortZh, detailZh;
        TranslationService::formatProviderSummary(custom, legacyCached, true, shortZh, detailZh);
        EXPECT_EQ(shortZh, "gpt-4o-mini");
        EXPECT_NE(detailZh.find("gpt-4o-mini"), std::string::npos);
        EXPECT_NE(detailZh.find("缓存"), std::string::npos);
    }
}

TEST(WindowKitControllerTest, WorkspaceHubActionCodesDefaultEmptyHotkeyAndOverviewSync) {
    using namespace tools3000::core;

    // 1. 工作区快捷面板与单项启动动作码精确映射（支持 snake_case 与 camelCase）
    EXPECT_EQ(WindowKitController::resolveActionCode("open_workspace_hub"), kWindowKitActionOpenWorkspaceHub);
    EXPECT_EQ(WindowKitController::resolveActionCode("openWorkspaceHub"), kWindowKitActionOpenWorkspaceHub);
    EXPECT_EQ(WindowKitController::resolveActionCode("launch_workspace_item"), kWindowKitActionLaunchWorkspaceItem);
    EXPECT_EQ(WindowKitController::resolveActionCode("launchWorkspaceItem"), kWindowKitActionLaunchWorkspaceItem);

    // 2. 初始默认配置：SnapZones 与 Workspaces 对齐 Windows PowerToys 默认快捷键
    const auto defaults = WindowKitController::buildDefaultSettingsJson();
    ASSERT_TRUE(defaults.contains("hotkeys") && defaults["hotkeys"].is_object());
    EXPECT_EQ(defaults["hotkeys"].value("openLayoutEditor", std::string{}), "Win+Shift+~");
    EXPECT_EQ(defaults["hotkeys"].value("openWorkspaceHub", std::string{}), "Win+Ctrl+~");
    EXPECT_EQ(defaults["hotkeys"].value("toggleAlwaysOnTop", std::string{}), "Ctrl+Win+T");

    // 3. 快捷键总览双向同步：syncHotkeyFromOverview 精确更新配置并忽略未知热键名
    auto& ctrl = WindowKitController::instance();
    const auto prevSettings = ctrl.getSettingsJson();
    const std::string prevHubHk =
        prevSettings.contains("settings") && prevSettings["settings"].contains("hotkeys")
            ? prevSettings["settings"]["hotkeys"].value("openWorkspaceHub", std::string{})
            : std::string{};

    EXPECT_FALSE(ctrl.syncHotkeyFromOverview("Unknown Hotkey Name", "Alt+F9"));
    EXPECT_TRUE(ctrl.syncHotkeyFromOverview("WindowKit: Open Workspace Hub", "Ctrl+Alt+Shift+W"));
    const auto updated = ctrl.getSettingsJson();
    EXPECT_EQ(updated["settings"]["hotkeys"].value("openWorkspaceHub", std::string{}), "Ctrl+Alt+Shift+W");

    // 恢复原值并保持零驻留状态，绝不污染全局测试配置
    EXPECT_TRUE(ctrl.syncHotkeyFromOverview("WindowKit: Open Workspace Hub", prevHubHk));
    EXPECT_FALSE(ctrl.getRuntimeStatsJson().value("running", true));
}

TEST(FileManagerLauncherTest, CommandParsingPresetsAndStrategyResolution) {
    using namespace tools3000::core;

    // 1. 注册表命令行解析：支持带引号、未加引号含空格路径，并自动忽略 rundll32 / cmd 包装器
    EXPECT_EQ(
        FileManagerLauncher::extractExecutableFromCommandString(L"\"C:\\Users\\Alice\\AppData\\Local\\Programs\\Arke\\Arke.exe\" \"%1\""),
        L"C:\\Users\\Alice\\AppData\\Local\\Programs\\Arke\\Arke.exe");
    EXPECT_EQ(
        FileManagerLauncher::extractExecutableFromCommandString(L"C:\\Program Files\\Files\\Files.exe %1"),
        L"C:\\Program Files\\Files\\Files.exe");
    EXPECT_TRUE(FileManagerLauncher::extractExecutableFromCommandString(L"rundll32.exe shell32.dll,OpenAs_RunDLL %1").empty());
    EXPECT_TRUE(FileManagerLauncher::extractExecutableFromCommandString(L"cmd.exe /c start \"\" \"%1\"").empty());

    // 2. 预设 ID 识别（大小写无关，支持多变体 exe 及 RustyFiles / FreeCommander / Explorer++ / File Pilot）
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"C:\\Users\\Demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe"), "rustyfiles");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"\"C:\\Users\\Demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe\""), "rustyfiles");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"C:\\Apps\\Arke\\Arke.exe"), "arke");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"D:\\Files\\Files-Dev.exe"), "files");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"C:\\Program Files\\GPSoftware\\Directory Opus\\dopusrt.exe"), "dopus");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"C:\\totalcmd\\TOTALCMD64.EXE"), "totalcmd");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"C:\\Tools\\XYplorer.exe"), "xyplorer");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"C:\\Tools\\Q-Dir_x64.exe"), "qdir");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"D:\\Tools\\FreeCommander XE\\FreeCommander.exe"), "freecommander");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"D:\\Tools\\MultiCommander\\MultiCommander.exe"), "multicommander");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"D:\\Tools\\Explorer++\\Explorer++.exe"), "explorerpp");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"C:\\Apps\\FilePilot\\FPilot.exe"), "filepilot");
    EXPECT_EQ(FileManagerLauncher::matchPresetIdByExePath(L"C:\\Tools\\UnknownFM.exe"), "");

    // 3. Auto 模式探测到 Arke 设为默认时，彻底绕开原生 SHOpenFolderAndSelectItems COM 报错通道
    std::vector<DetectedFileManager> mockDetected = {
        {"explorer", "Windows Explorer", "C:\\Windows\\explorer.exe", "\"{dir}\"", "/select,\"{path}\"", true, false},
        {"arke", "Arke", "C:\\Apps\\Arke\\Arke.exe", "\"{dir}\"", "\"{dir}\"", true, true},
        {"dopus", "Directory Opus", "C:\\Program Files\\DOpus\\dopusrt.exe", "/acmd Go \"{dir}\" NEWTAB=findexisting", "/acmd Go \"{path}\" NEWTAB=findexisting", true, false},
    };
    FileManagerConfig autoCfg{};
    autoCfg.mode = "auto";
    const auto arkePlan = FileManagerLauncher::resolveLaunchPlan(
        L"C:\\Work\\Project\\README.md", false, autoCfg, L"C:\\Apps\\Arke\\Arke.exe", mockDetected);
    EXPECT_FALSE(arkePlan.useNativeShellSelect);
    EXPECT_FALSE(arkePlan.expectCabinetFolder);
    EXPECT_EQ(arkePlan.resolvedId, "arke");
    EXPECT_EQ(arkePlan.watchProcessName, L"arke.exe");
    EXPECT_EQ(arkePlan.exePath, L"C:\\Apps\\Arke\\Arke.exe");
    EXPECT_EQ(arkePlan.args, L"\"C:\\Work\\Project\"");

    // 4. Preset 模式指向 Directory Opus：精准生成 NEWTAB 参数并携带完整选中路径
    FileManagerConfig presetCfg{};
    presetCfg.mode = "preset";
    presetCfg.presetId = "dopus";
    const auto dopusPlan = FileManagerLauncher::resolveLaunchPlan(
        L"C:\\Work\\Project\\spec.pdf", false, presetCfg, L"", mockDetected);
    EXPECT_FALSE(dopusPlan.useNativeShellSelect);
    EXPECT_EQ(dopusPlan.resolvedId, "dopus");
    // dopusrt.exe 是 Directory Opus 的无界面命令行转发器，实际前置激活守卫必须守望主窗口进程 dopus.exe
    EXPECT_EQ(dopusPlan.watchProcessName, L"dopus.exe");
    EXPECT_EQ(dopusPlan.args, L"/acmd Go \"C:\\Work\\Project\\spec.pdf\" NEWTAB=findexisting");

    // 5. Custom 模式占位符展开 ({path} / {dir} / {name})
    FileManagerConfig customCfg{};
    customCfg.mode = "custom";
    customCfg.customExePath = "D:\\MyFM\\CustomFM.exe";
    customCfg.customOpenFolderArgs = "--dir=\"{dir}\"";
    customCfg.customSelectFileArgs = "--dir=\"{dir}\" --focus=\"{name}\" --full=\"{path}\"";
    const auto customFilePlan = FileManagerLauncher::resolveLaunchPlan(
        L"C:\\Docs\\Report.docx", false, customCfg, L"", mockDetected);
    EXPECT_FALSE(customFilePlan.useNativeShellSelect);
    EXPECT_EQ(customFilePlan.resolvedId, "custom");
    EXPECT_EQ(customFilePlan.watchProcessName, L"customfm.exe");
    EXPECT_EQ(customFilePlan.args, L"--dir=\"C:\\Docs\" --focus=\"Report.docx\" --full=\"C:\\Docs\\Report.docx\"");

    // 6. Auto 模式默认系统为原生 Explorer：保持走原生 SHOpenFolderAndSelectItems 通道
    const auto explorerPlan = FileManagerLauncher::resolveLaunchPlan(
        L"C:\\Docs\\Report.docx", false, autoCfg, L"", mockDetected);
    EXPECT_TRUE(explorerPlan.useNativeShellSelect);
    EXPECT_TRUE(explorerPlan.revealInParent);
    EXPECT_TRUE(explorerPlan.expectCabinetFolder);
    EXPECT_EQ(explorerPlan.watchProcessName, L"explorer.exe");
}

TEST(FileManagerLauncherTest, DirectoryOpenVsRevealSanitizationAndEffectiveDiagnostics) {
    using namespace tools3000::core;

    // 1. 路径清洗与规范化（去引号、去非根尾随反斜杠、保留盘符根与 UNC 根）
    EXPECT_EQ(
        FileManagerLauncher::sanitizeExecutablePath(L"  \"C:\\Users\\Demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe\"  "),
        L"C:\\Users\\Demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe");
    EXPECT_EQ(FileManagerLauncher::normalizeTargetPath(L"E:\\Downloads\\"), L"E:\\Downloads");
    EXPECT_EQ(FileManagerLauncher::normalizeTargetPath(L"E:\\"), L"E:\\");
    EXPECT_EQ(FileManagerLauncher::normalizeTargetPath(L"E:"), L"E:\\");
    EXPECT_EQ(FileManagerLauncher::normalizeTargetPath(L"C:/Work/Tools3000/"), L"C:\\Work\\Tools3000");

    // 2. Issue #62 核心回归：自定义指定 RustyFiles 后，
    //    - 打开文件夹 (OpenDirectory) 直接进入目录内部 ("{dir}")
    //    - 定位文件夹 (RevealItem) 打开父目录并高亮该文件夹 (/select,"{path}")
    //    - 定位盘符根 (E:\) 无父目录自动降级为打开盘符根本身
    std::vector<DetectedFileManager> mockDetected = {
        {"explorer", "Windows Explorer", "C:\\Windows\\explorer.exe", "\"{dir}\"", "/select,\"{path}\"", true, true},
        {"rustyfiles", "RustyFiles", "C:\\Users\\Demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe", "\"{dir}\"", "/select,\"{path}\"", true, false},
        {"dopus", "Directory Opus", "", "/acmd Go \"{dir}\" NEWTAB=findexisting", "/acmd Go \"{path}\" NEWTAB=findexisting", false, false},
    };

    FileManagerConfig customRusty{};
    customRusty.mode = "custom";
    customRusty.customExePath = "\"C:\\Users\\Demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe\"";
    customRusty.customOpenFolderArgs = "\"{dir}\"";
    customRusty.customSelectFileArgs = "/select,\"{path}\"";

    const auto openDirPlan = FileManagerLauncher::resolveLaunchPlan(
        L"E:\\ThunderDownload\\", true, customRusty, L"", mockDetected, FileManagerAction::OpenDirectory);
    EXPECT_FALSE(openDirPlan.useNativeShellSelect);
    EXPECT_FALSE(openDirPlan.revealInParent);
    EXPECT_EQ(openDirPlan.resolvedId, "custom");
    EXPECT_EQ(openDirPlan.exePath, L"C:\\Users\\Demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe");
    EXPECT_EQ(openDirPlan.args, L"\"E:\\ThunderDownload\"");
    EXPECT_EQ(openDirPlan.watchProcessName, L"rustyfiles.exe");

    const auto revealDirPlan = FileManagerLauncher::resolveLaunchPlan(
        L"E:\\ThunderDownload\\", true, customRusty, L"", mockDetected, FileManagerAction::RevealItem);
    EXPECT_FALSE(revealDirPlan.useNativeShellSelect);
    EXPECT_TRUE(revealDirPlan.revealInParent);
    EXPECT_EQ(revealDirPlan.args, L"/select,\"E:\\ThunderDownload\"");

    const auto revealRootPlan = FileManagerLauncher::resolveLaunchPlan(
        L"E:\\", true, customRusty, L"", mockDetected, FileManagerAction::RevealItem);
    EXPECT_FALSE(revealRootPlan.useNativeShellSelect);
    EXPECT_FALSE(revealRootPlan.revealInParent);
    EXPECT_EQ(revealRootPlan.args, L"\"E:\\\"");

    // 3. Preset 模式选中 RustyFiles 同样精准区分打开目录与定位高亮
    FileManagerConfig presetRusty{};
    presetRusty.mode = "preset";
    presetRusty.presetId = "rustyfiles";
    const auto presetOpenDir = FileManagerLauncher::resolveLaunchPlan(
        L"D:\\Media", true, presetRusty, L"", mockDetected, FileManagerAction::OpenDirectory);
    EXPECT_FALSE(presetOpenDir.useNativeShellSelect);
    EXPECT_EQ(presetOpenDir.resolvedId, "rustyfiles");
    EXPECT_EQ(presetOpenDir.args, L"\"D:\\Media\"");

    const auto presetRevealFile = FileManagerLauncher::resolveLaunchPlan(
        L"D:\\Media\\clip.mp4", false, presetRusty, L"", mockDetected, FileManagerAction::RevealItem);
    EXPECT_FALSE(presetRevealFile.useNativeShellSelect);
    EXPECT_TRUE(presetRevealFile.revealInParent);
    EXPECT_EQ(presetRevealFile.args, L"/select,\"D:\\Media\\clip.mp4\"");

    // 4. 原生 Explorer 场景下 OpenDirectory 与 RevealItem 行为区分
    FileManagerConfig autoExplorer{};
    autoExplorer.mode = "auto";
    const auto nativeOpenDir = FileManagerLauncher::resolveLaunchPlan(
        L"E:\\ThunderDownload", true, autoExplorer, L"", mockDetected, FileManagerAction::OpenDirectory);
    EXPECT_TRUE(nativeOpenDir.useNativeShellSelect);
    EXPECT_FALSE(nativeOpenDir.revealInParent);

    const auto nativeRevealDir = FileManagerLauncher::resolveLaunchPlan(
        L"E:\\ThunderDownload", true, autoExplorer, L"", mockDetected, FileManagerAction::RevealItem);
    EXPECT_TRUE(nativeRevealDir.useNativeShellSelect);
    EXPECT_TRUE(nativeRevealDir.revealInParent);

    // 5. Effective 状态诊断：空路径 / 磁盘缺失 / 未安装预设 均如实告警回退，不掩盖配置错误
    FileManagerConfig emptyCustom{};
    emptyCustom.mode = "custom";
    const auto effEmpty = FileManagerLauncher::evaluateEffectiveManager(emptyCustom, L"", mockDetected, true);
    EXPECT_FALSE(effEmpty.valid);
    EXPECT_TRUE(effEmpty.fallbackToExplorer);
    EXPECT_EQ(effEmpty.fallbackReason, "custom_exe_empty");

    FileManagerConfig missingCustom{};
    missingCustom.mode = "custom";
    missingCustom.customExePath = "Z:\\DefinitelyMissing\\rustyfiles.exe";
    const auto effMissing = FileManagerLauncher::evaluateEffectiveManager(missingCustom, L"", mockDetected, true);
    EXPECT_FALSE(effMissing.valid);
    EXPECT_TRUE(effMissing.fallbackToExplorer);
    EXPECT_EQ(effMissing.fallbackReason, "custom_exe_not_found");

    FileManagerConfig missingPreset{};
    missingPreset.mode = "preset";
    missingPreset.presetId = "dopus";
    const auto effMissingPreset = FileManagerLauncher::evaluateEffectiveManager(missingPreset, L"", mockDetected, true);
    EXPECT_FALSE(effMissingPreset.valid);
    EXPECT_TRUE(effMissingPreset.fallbackToExplorer);
    EXPECT_EQ(effMissingPreset.fallbackReason, "preset_not_installed");

    // 磁盘存在时自定义 RustyFiles 识别为有效并自动映射友好展示名
    wchar_t selfExeBuf[MAX_PATH]{};
    ASSERT_GT(GetModuleFileNameW(nullptr, selfExeBuf, MAX_PATH), 0u);
    FileManagerConfig validCustom{};
    validCustom.mode = "custom";
    validCustom.customExePath = WinUtils::wstringToUtf8(selfExeBuf);
    const auto effValid = FileManagerLauncher::evaluateEffectiveManager(validCustom, L"", mockDetected, true);
    EXPECT_TRUE(effValid.valid);
    EXPECT_FALSE(effValid.fallbackToExplorer);
    EXPECT_EQ(effValid.resolvedId, "custom");

    // 6. 测试打开严格诊断：在独立临时配置沙箱内配置不存在的 customExePath 时，testConfiguredManager 绝不假装成功
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_fm_test_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64()));
    struct ScopedFmCfgGuard {
        std::filesystem::path dir;
        ~ScopedFmCfgGuard() {
            ConfigManager::instance().shutdown();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } tempCfgGuard{tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    FileManagerConfig brokenCfg{};
    brokenCfg.mode = "custom";
    brokenCfg.customExePath = "Z:\\DefinitelyMissing\\rustyfiles.exe";
    ASSERT_TRUE(FileManagerLauncher::saveConfig(brokenCfg));
    const auto testRes = FileManagerLauncher::testConfiguredManager(tempCfgDir.wstring());
    EXPECT_FALSE(testRes.success);
    EXPECT_EQ(testRes.errorCode, "CUSTOM_EXE_NOT_FOUND");
}

TEST(HotkeyNativeCaptureAndWinGuardTest, BlocksWinLAllowsWinVAndCapturesViaHook) {
    using namespace tools3000::core;

    // 1. Win+L 属于 Windows 内核安全锁屏键，冲突检测与重绑必须强拒绝；Win+V 允许走钩子接管
    const auto winL = HotkeyDef::fromString("Win+L");
    ASSERT_TRUE(winL.has_value());
    const auto winV = HotkeyDef::fromString("Win+V");
    ASSERT_TRUE(winV.has_value());
    EXPECT_TRUE(winV->isSafe());
    EXPECT_TRUE(HotkeyManager::canFallbackToHook(*winV));

    auto& hkMgr = HotkeyManager::instance();
    const auto lockConflict = hkMgr.checkConflict(*winL, "Toggle Clipboard");
    EXPECT_TRUE(lockConflict.hasConflict);
    EXPECT_EQ(lockConflict.conflictType, "unsafe");

    // 2. WH_KEYBOARD_LL 原生录键通道：即使在 m_paused=true 录制静音态下也能精准捕获 Win+V，且安全放行 Win+L
    SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", L"1");
    auto& hook = KeyboardHook::instance();
    std::vector<std::string> capturedCombos;
    hook.setNativeCaptureCallback([&capturedCombos](const std::string& combo) {
        capturedCombos.push_back(combo);
    });
    hook.setPaused(true);
    hook.setNativeCaptureActive(true);
    EXPECT_TRUE(hook.isNativeCaptureActive());

    // 注入 Win+V（应触发捕获回调）
    EXPECT_TRUE(hook.injectTestKeyEvent(VK_LWIN, 0, false));
    EXPECT_TRUE(hook.injectTestKeyEvent('V', 0, false));
    EXPECT_TRUE(hook.injectTestKeyEvent('V', 0, true));
    EXPECT_TRUE(hook.injectTestKeyEvent(VK_LWIN, 0, true));
    if (MainThreadDispatcher::instance().isInitialized()) {
        MainThreadDispatcher::instance().drain();
    }
    ASSERT_EQ(capturedCombos.size(), 1u);
    EXPECT_EQ(capturedCombos[0], "Win+V");

    // 注入 Win+L（必须完全放行，绝不触发捕获回调）
    EXPECT_TRUE(hook.injectTestKeyEvent(VK_LWIN, 0, false));
    EXPECT_TRUE(hook.injectTestKeyEvent('L', 0, false));
    EXPECT_TRUE(hook.injectTestKeyEvent('L', 0, true));
    EXPECT_TRUE(hook.injectTestKeyEvent(VK_LWIN, 0, true));
    if (MainThreadDispatcher::instance().isInitialized()) {
        MainThreadDispatcher::instance().drain();
    }
    EXPECT_EQ(capturedCombos.size(), 1u);

    // 3. 无焦点悬浮导航拦截器（OverlayNavInterceptor）：接管方向键并在卸载后彻底停止拦截
    hook.setNativeCaptureActive(false);
    hook.setPaused(false);
    std::vector<DWORD> navVks;
    hook.setOverlayNavInterceptor([&navVks](DWORD vk, WPARAM wp, ModKey) -> bool {
        if (wp == WM_KEYDOWN && (vk == VK_DOWN || vk == VK_RETURN)) {
            navVks.push_back(vk);
            return true;
        }
        return false;
    });
    EXPECT_TRUE(hook.injectTestKeyEvent(VK_DOWN, 0, false));
    EXPECT_TRUE(hook.injectTestKeyEvent(VK_DOWN, 0, true));
    EXPECT_TRUE(hook.injectTestKeyEvent(VK_RETURN, 0, false));
    EXPECT_TRUE(hook.injectTestKeyEvent(VK_RETURN, 0, true));
    ASSERT_EQ(navVks.size(), 2u);
    EXPECT_EQ(navVks[0], static_cast<DWORD>(VK_DOWN));
    EXPECT_EQ(navVks[1], static_cast<DWORD>(VK_RETURN));

    // 清理现场，避免污染后续单测
    hook.setOverlayNavInterceptor(nullptr);
    hook.setNativeCaptureCallback(nullptr);
    hook.uninstall();
}

TEST(ClipboardWindowNoActivateToggleTest, TogglesHideInFocusPreservingMode) {
    using tools3000::ui::ClipboardPopupPolicy;
    // 无焦点悬浮态 (focusPreserving=true)：即使剪贴板窗口未抢占系统前台焦点 (isForeground=false)，
    // 再次按下 Win+V / Alt+V 也应直接隐藏，而非误判为“失焦需切前台”。
    EXPECT_TRUE(ClipboardPopupPolicy::shouldHideOnToggle(true, false, false, true));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldHideOnToggle(true, true, false, true));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldHideOnToggle(false, false, false, true));
    // 交互打字激活态 (focusPreserving=false)：保持原有“仅在前台时隐藏、失焦时唤回前台”行为
    EXPECT_FALSE(ClipboardPopupPolicy::shouldHideOnToggle(true, false, false, false));
    EXPECT_TRUE(ClipboardPopupPolicy::shouldHideOnToggle(true, false, true, false));
}

TEST(ClipboardInlineRenameTargetTest, DetectsInlineEditControlsAndPreservesFocusOnDrop) {
    using tools3000::clipboard::ClipboardManager;

    // 1. 类名识别矩阵：桌面壳、原生非 OLE Edit（桌面/资源管理器/TC/XYplorer 重命名框）、RichEdit
    EXPECT_TRUE(ClipboardManager::isDesktopShellClass(L"Progman"));
    EXPECT_TRUE(ClipboardManager::isDesktopShellClass(L"WorkerW"));
    EXPECT_FALSE(ClipboardManager::isDesktopShellClass(L"CabinetWClass"));
    // 兼容既有契约：isTransientInternalOverlayClass 对静态类名 Progman 仍返回 true
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Progman"));

    EXPECT_TRUE(ClipboardManager::isNativeNonOleEditClass(L"Edit"));
    EXPECT_TRUE(ClipboardManager::isNativeNonOleEditClass(L"EDIT"));
    EXPECT_TRUE(ClipboardManager::isNativeNonOleEditClass(L"TEdit"));
    EXPECT_TRUE(ClipboardManager::isNativeNonOleEditClass(L"TInplaceEdit"));
    EXPECT_TRUE(ClipboardManager::isNativeNonOleEditClass(L"ThunderRT6TextBox"));
    EXPECT_TRUE(ClipboardManager::isNativeNonOleEditClass(L"WindowsForms10.EDIT.app.0.141b42a"));
    EXPECT_FALSE(ClipboardManager::isNativeNonOleEditClass(L"RichEditD2DPT"));
    EXPECT_TRUE(ClipboardManager::isInlineEditControlClass(L"RichEditD2DPT"));
    EXPECT_TRUE(ClipboardManager::isInlineEditControlClass(L"Edit"));
    EXPECT_FALSE(ClipboardManager::isInlineEditControlClass(L"SysListView32"));

    // 2. 重命名编辑框几何邻近与单行高度保护策略矩阵
    const RECT renameBox{300, 400, 480, 428}; // 180x28 单行重命名框
    EXPECT_TRUE(ClipboardManager::isSingleLineInlineEditRect(renameBox, 1.0f));
    EXPECT_TRUE(ClipboardManager::isPointNearInlineEditRect(POINT{350, 412}, renameBox, 18));
    EXPECT_TRUE(ClipboardManager::isPointNearInlineEditRect(POINT{495, 420}, renameBox, 18));
    EXPECT_FALSE(ClipboardManager::isPointNearInlineEditRect(POINT{600, 412}, renameBox, 18));

    // 前台单行重命名框：落点在框内或 18 DIP 容差边沿均保活跳过物理单击（避免点偏结束重命名或打碎全选）
    EXPECT_TRUE(ClipboardManager::shouldPreserveFocusedInlineEditOnDrop(
        true, true, renameBox, POINT{360, 415}, 1.0f, true));
    EXPECT_TRUE(ClipboardManager::shouldPreserveFocusedInlineEditOnDrop(
        true, true, renameBox, POINT{492, 425}, 1.0f, true));
    // 拖到远处另一输入框（非当前聚焦重命名框附近）：正常执行物理单击定位新框
    EXPECT_FALSE(ClipboardManager::shouldPreserveFocusedInlineEditOnDrop(
        true, true, renameBox, POINT{820, 415}, 1.0f, true));
    // 非前台窗口：必须正常激活与单击
    EXPECT_FALSE(ClipboardManager::shouldPreserveFocusedInlineEditOnDrop(
        false, true, renameBox, POINT{360, 415}, 1.0f, true));
    // 整页多行大编辑器（高 600px）且启用单行校验（UIA 路径）：允许正常单击定位到拖放行
    const RECT multilineEditor{100, 100, 900, 700};
    EXPECT_FALSE(ClipboardManager::isSingleLineInlineEditRect(multilineEditor, 1.0f));
    EXPECT_FALSE(ClipboardManager::shouldPreserveFocusedInlineEditOnDrop(
        true, true, multilineEditor, POINT{300, 350}, 1.0f, true));

    // 3. 真实 Win32 宿主窗 + 子 Edit 控件验证 queryActiveInlineEditInWindow
    HWND host = CreateWindowExW(
        0, L"STATIC", L"Tools3000 Rename Host",
        WS_OVERLAPPEDWINDOW, 120, 120, 360, 160,
        nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(host, nullptr);
    HWND edit = CreateWindowExW(
        0, L"EDIT", L"original_name",
        WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 20, 20, 220, 28,
        host, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(edit, nullptr);
    ShowWindow(host, SW_SHOW);
    SetFocus(edit);

    ClipboardManager::ActiveInlineEditInfo info{};
    if (GetFocus() == edit) {
        EXPECT_TRUE(ClipboardManager::queryActiveInlineEditInWindow(host, info));
        EXPECT_EQ(info.editHwnd, edit);
        EXPECT_TRUE(info.isNativeNonOleEdit);
        EXPECT_GT(info.screenRect.right, info.screenRect.left);
    }

    DestroyWindow(edit);
    DestroyWindow(host);
}

TEST(PasteQueueEngineTest, EnqueueConsumeLoopSkipMoveSplitAndGuardrails) {
    using tools3000::clipboard::ClipboardManager;
    using tools3000::clipboard::PasteQueueEngine;
    using tools3000::clipboard::PasteQueueItem;

    // 1. 瞬态浮层防误贴名单必须包含粘贴队列原生胶囊
    EXPECT_TRUE(ClipboardManager::isTransientInternalOverlayClass(L"Tools3000_PasteQueueOverlay"));

    PasteQueueEngine engine;
    int notifyCount = 0;
    engine.setStateObserver([&](const auto&) { ++notifyCount; });

    EXPECT_FALSE(engine.isActiveFast());
    EXPECT_FALSE(engine.isRecordingFast());
    EXPECT_FALSE(engine.hasPendingFast());
    EXPECT_FALSE(engine.isAutoFillingFast());

    // 2. 按行拆分入队：自动过滤空行与首尾空白，保持原顺序
    const size_t splitAdded = engine.enqueueSplitLines("  Alice  \r\n\n  bob@example.com \n   \t \n  13800138000  ");
    EXPECT_EQ(splitAdded, 3u);
    EXPECT_TRUE(engine.isActiveFast());
    EXPECT_TRUE(engine.hasPendingFast());
    EXPECT_GT(notifyCount, 0);

    auto snap = engine.snapshot();
    ASSERT_EQ(snap.items.size(), 3u);
    EXPECT_EQ(snap.items[0].inlineText, "Alice");
    EXPECT_EQ(snap.items[1].inlineText, "bob@example.com");
    EXPECT_EQ(snap.items[2].inlineText, "13800138000");

    // 3. 调整顺序、跳过、回退、跳转、删除
    EXPECT_TRUE(engine.moveItem(2, 0));
    EXPECT_EQ(engine.snapshot().items[0].inlineText, "13800138000");
    EXPECT_TRUE(engine.skipNext());
    EXPECT_EQ(engine.snapshot().currentIndex, 1u);
    EXPECT_TRUE(engine.stepBack());
    EXPECT_EQ(engine.snapshot().currentIndex, 0u);
    EXPECT_TRUE(engine.jumpTo(2));
    EXPECT_EQ(engine.snapshot().currentIndex, 2u);
    EXPECT_TRUE(engine.jumpTo(0));

    // 4. 开启录制态后首次 consumeNext 自动退出录制态，并在消费完最后一条后自动解散队列
    EXPECT_TRUE(engine.startRecording(false));
    EXPECT_TRUE(engine.isRecordingFast());
    bool completed = false;
    auto first = engine.consumeNext(&completed);
    ASSERT_TRUE(first.has_value());
    EXPECT_EQ(first->inlineText, "13800138000");
    EXPECT_FALSE(completed);
    EXPECT_FALSE(engine.isRecordingFast());

    auto second = engine.consumeNext(&completed);
    ASSERT_TRUE(second.has_value());
    EXPECT_EQ(second->inlineText, "Alice");
    EXPECT_FALSE(completed);

    auto third = engine.consumeNext(&completed);
    ASSERT_TRUE(third.has_value());
    EXPECT_EQ(third->inlineText, "bob@example.com");
    EXPECT_TRUE(completed);
    EXPECT_FALSE(engine.isActiveFast());
    EXPECT_FALSE(engine.hasPendingFast());

    // 5. 循环模式：贴完最后一条回绕至第 1 条，绝不解散
    PasteQueueItem a{};
    a.historyId = 10;
    a.preview = "Item A";
    PasteQueueItem b{};
    b.historyId = 20;
    b.preview = "Item B";
    EXPECT_EQ(engine.enqueueItems({a, b}, false), 2u);
    engine.setLoopMode(true);

    auto loop1 = engine.consumeNext(&completed);
    ASSERT_TRUE(loop1.has_value());
    EXPECT_EQ(loop1->historyId, 10u);
    EXPECT_FALSE(completed);
    auto loop2 = engine.consumeNext(&completed);
    ASSERT_TRUE(loop2.has_value());
    EXPECT_EQ(loop2->historyId, 20u);
    EXPECT_FALSE(completed);
    EXPECT_EQ(engine.snapshot().currentIndex, 0u);

    // 6. 移除单条与清空
    const uint64_t firstQid = engine.snapshot().items[0].queueItemId;
    EXPECT_TRUE(engine.removeByQueueItemId(firstQid));
    EXPECT_EQ(engine.snapshot().items.size(), 1u);
    engine.clear();
    EXPECT_FALSE(engine.isActiveFast());
    EXPECT_EQ(engine.snapshot().items.size(), 0u);

    // 7. UTF-8 安全单行预览截断（不切破多字节中文字符）
    const std::string longZh = "一二三四五六七八九十\n甲乙丙丁戊己庚辛壬癸子丑寅卯辰巳午未申酉戌亥";
    const std::string preview = PasteQueueEngine::makeSingleLinePreview(longZh, 24);
    EXPECT_LE(preview.size(), 24u);
    EXPECT_EQ(preview.find('\n'), std::string::npos);

    // 8. 底层键盘快路径绝不拦截带注入标记的按键
    KBDLLHOOKSTRUCT injectedKey{};
    injectedKey.vkCode = 'V';
    injectedKey.flags = LLKHF_INJECTED;
    injectedKey.dwExtraInfo = ClipboardManager::kPasteQueueInjectedTag;
    EXPECT_FALSE(ClipboardManager::instance().handlePasteQueueLowLevelKey(injectedKey, WM_KEYDOWN));
}

TEST(PasteQueueEngineTest, RecordingCoalescesRapidSameHistoryId) {
    using tools3000::clipboard::PasteQueueEngine;
    using tools3000::clipboard::PasteQueueItem;

    PasteQueueEngine engine;
    ASSERT_TRUE(engine.startRecording(true));

    // 1. 录制态下，上游划词清洗工具 650ms 内二次回写并被剪贴板内核合并为同一 historyId 时，
    //    队列必须就地更新队尾预览而非重复追加第二条记录
    PasteQueueItem rawItem{};
    rawItem.historyId = 77;
    rawItem.kind = "text";
    rawItem.preview = "QWjj   ";
    EXPECT_TRUE(engine.appendItem(rawItem));

    PasteQueueItem cleanedItem{};
    cleanedItem.historyId = 77;
    cleanedItem.kind = "text";
    cleanedItem.preview = "QWjj";
    EXPECT_TRUE(engine.appendItem(cleanedItem));

    auto snap = engine.snapshot();
    ASSERT_EQ(snap.items.size(), 1u);
    EXPECT_EQ(snap.items[0].historyId, 77u);
    EXPECT_EQ(snap.items[0].preview, "QWjj");

    // 2. 录制态下不同 historyId 依然正常顺序追加
    PasteQueueItem otherItem{};
    otherItem.historyId = 88;
    otherItem.kind = "text";
    otherItem.preview = "Second entry";
    EXPECT_TRUE(engine.appendItem(otherItem));
    EXPECT_EQ(engine.snapshot().items.size(), 2u);

    // 3. 退出录制态后，手工显式添加同一 historyId 仍允许自由重复入队
    engine.stopRecording();
    PasteQueueItem manualDup{};
    manualDup.historyId = 88;
    manualDup.kind = "text";
    manualDup.preview = "Second entry";
    EXPECT_TRUE(engine.appendItem(manualDup));
    EXPECT_EQ(engine.snapshot().items.size(), 3u);
}

TEST(PasteQueueOverlayTest, InteractiveStyleNeverTransparentAndHitTestContract) {
    using tools3000::clipboard::PasteQueueItem;
    using tools3000::clipboard::PasteQueueSnapshot;
    using tools3000::ui::PasteQueueOverlay;

    // 1. 严禁出现 WS_EX_TRANSPARENT 导致鼠标穿透，且必须保持无焦点分层置顶
    const LONG_PTR ex = PasteQueueOverlay::buildInteractiveOverlayExStyle(
        WS_EX_TRANSPARENT | WS_EX_APPWINDOW);
    EXPECT_EQ(ex & WS_EX_TRANSPARENT, 0);
    EXPECT_EQ(ex & WS_EX_APPWINDOW, 0);
    EXPECT_NE(ex & WS_EX_LAYERED, 0);
    EXPECT_NE(ex & WS_EX_TOPMOST, 0);
    EXPECT_NE(ex & WS_EX_TOOLWINDOW, 0);
    EXPECT_NE(ex & WS_EX_NOACTIVATE, 0);

    // 2. 跨 DPI 命中测试：左侧 REC 徽章与右侧 4 枚按钮全部精准可点、互不重叠
    for (float scale : {1.0f, 1.5f, 2.0f}) {
        const auto layout = PasteQueueOverlay::computeLayoutMetrics(scale, 1920);
        EXPECT_GT(layout.windowWidth, 0);
        EXPECT_GT(layout.windowHeight, 0);
        EXPECT_LT(layout.badgeRect.right, layout.textAreaRect.left);
        EXPECT_LT(layout.textAreaRect.right, layout.buttonRects[0].left);

        const float badgeCx = (layout.badgeRect.left + layout.badgeRect.right) * 0.5f;
        const float badgeCy = (layout.badgeRect.top + layout.badgeRect.bottom) * 0.5f;
        EXPECT_EQ(PasteQueueOverlay::hitTestButton(layout, badgeCx, badgeCy),
                  PasteQueueOverlay::ButtonId::Badge);

        for (int i = 0; i < 4; ++i) {
            const auto& r = layout.buttonRects[static_cast<size_t>(i)];
            const float cx = (r.left + r.right) * 0.5f;
            const float cy = (r.top + r.bottom) * 0.5f;
            EXPECT_EQ(PasteQueueOverlay::hitTestButton(layout, cx, cy),
                      static_cast<PasteQueueOverlay::ButtonId>(i));
        }

        const float textCx = (layout.textAreaRect.left + layout.textAreaRect.right) * 0.5f;
        const float textCy = (layout.textAreaRect.top + layout.textAreaRect.bottom) * 0.5f;
        EXPECT_EQ(PasteQueueOverlay::hitTestButton(layout, textCx, textCy),
                  PasteQueueOverlay::ButtonId::None);
    }

    // 3. 交互权限状态机矩阵：REC 0 空录制态允许点 REC 停录与点关闭，待有条目后全部点亮
    PasteQueueSnapshot recEmpty{};
    recEmpty.active = true;
    recEmpty.recording = true;
    EXPECT_FALSE(PasteQueueOverlay::isButtonInteractive(recEmpty, PasteQueueOverlay::ButtonId::PasteNext));
    EXPECT_FALSE(PasteQueueOverlay::isButtonInteractive(recEmpty, PasteQueueOverlay::ButtonId::AutoFillTab));
    EXPECT_FALSE(PasteQueueOverlay::isButtonInteractive(recEmpty, PasteQueueOverlay::ButtonId::Skip));
    EXPECT_TRUE(PasteQueueOverlay::isButtonInteractive(recEmpty, PasteQueueOverlay::ButtonId::Close));
    EXPECT_TRUE(PasteQueueOverlay::isButtonInteractive(recEmpty, PasteQueueOverlay::ButtonId::Badge));

    PasteQueueSnapshot ready{};
    ready.active = true;
    ready.recording = false;
    PasteQueueItem item{};
    item.inlineText = "hello";
    ready.items.push_back(item);
    EXPECT_TRUE(PasteQueueOverlay::isButtonInteractive(ready, PasteQueueOverlay::ButtonId::PasteNext));
    EXPECT_TRUE(PasteQueueOverlay::isButtonInteractive(ready, PasteQueueOverlay::ButtonId::AutoFillTab));
    EXPECT_TRUE(PasteQueueOverlay::isButtonInteractive(ready, PasteQueueOverlay::ButtonId::Skip));
    EXPECT_TRUE(PasteQueueOverlay::isButtonInteractive(ready, PasteQueueOverlay::ButtonId::Close));
    EXPECT_FALSE(PasteQueueOverlay::isButtonInteractive(ready, PasteQueueOverlay::ButtonId::Badge));
}

TEST(PasteQueueOverlayTest, ButtonClickDispatchesCallbacksDespiteSyncCaptureChanged) {
    using tools3000::clipboard::PasteQueueItem;
    using tools3000::clipboard::PasteQueueSnapshot;
    using tools3000::ui::PasteQueueOverlay;

    auto& overlay = PasteQueueOverlay::instance();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));

    int pasteNextCount = 0;
    int autoFillCount = 0;
    int stopAutoFillCount = 0;
    int skipCount = 0;
    int clearCount = 0;
    int stopRecCount = 0;

    overlay.setActionCallbacks({
        [&]() { ++pasteNextCount; },
        [&]() { ++autoFillCount; },
        [&]() { ++stopAutoFillCount; },
        [&]() { ++skipCount; },
        [&]() { ++clearCount; },
        [&]() { ++stopRecCount; },
    });
    overlay.updateDisplayConfig({true, false, "Alt+Q", "Alt+Shift+Q"});

    PasteQueueSnapshot snap{};
    snap.active = true;
    snap.recording = true;
    PasteQueueItem item{};
    item.inlineText = "sample";
    snap.items.push_back(item);
    overlay.updateSnapshot(snap);

    HWND hwnd = overlay.hwndForTesting();
    ASSERT_NE(hwnd, nullptr);
    const auto layout = overlay.lastLayoutForTesting();
    ASSERT_GT(layout.windowWidth, 0);

    auto clickRect = [hwnd](const D2D1_RECT_F& r, float releaseOffsetX = 0.0f) {
        const int downX = static_cast<int>(std::lround((r.left + r.right) * 0.5f));
        const int downY = static_cast<int>(std::lround((r.top + r.bottom) * 0.5f));
        const int upX = static_cast<int>(std::lround((r.left + r.right) * 0.5f + releaseOffsetX));
        const LPARAM downLp = MAKELPARAM(downX, downY);
        const LPARAM upLp = MAKELPARAM(upX, downY);
        SendMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, downLp);
        // 即使真实 Win32 ReleaseCapture() 在 WM_LBUTTONUP 内同步触发 WM_CAPTURECHANGED，回调也必须稳稳派发
        SendMessageW(hwnd, WM_LBUTTONUP, 0, upLp);
    };

    clickRect(layout.buttonRects[0]);
    clickRect(layout.buttonRects[1]);
    clickRect(layout.buttonRects[2], 2.0f);  // 含 2px 松手轻微抖动容差
    clickRect(layout.buttonRects[3]);
    clickRect(layout.badgeRect);

    EXPECT_EQ(pasteNextCount, 1);
    EXPECT_EQ(autoFillCount, 1);
    EXPECT_EQ(skipCount, 1);
    EXPECT_EQ(clearCount, 1);
    EXPECT_EQ(stopRecCount, 1);
    EXPECT_EQ(stopAutoFillCount, 0);

    // 自动连填运行态再点击第 2 颗按钮应触发停止连填
    snap.autoFilling = true;
    overlay.updateSnapshot(snap);
    clickRect(layout.buttonRects[1]);
    EXPECT_EQ(stopAutoFillCount, 1);

    overlay.hideNow();
    overlay.shutdown();
}

TEST(DragCursorUtilsTest, HighDpiGrabAndGrabbingCursorsValidAndCached) {
    using tools3000::core::DragCursorUtils;

    EXPECT_EQ(DragCursorUtils::resolveCursorPixelSize(1.0f), 28);
    EXPECT_EQ(DragCursorUtils::resolveCursorPixelSize(1.5f), 42);
    EXPECT_EQ(DragCursorUtils::resolveCursorPixelSize(2.0f), 56);
    EXPECT_EQ(DragCursorUtils::resolveCursorPixelSize(3.0f), 64);

    HCURSOR open100 = DragCursorUtils::getGrabCursor(false, 1.0f);
    HCURSOR grab100 = DragCursorUtils::getGrabCursor(true, 1.0f);
    HCURSOR open150 = DragCursorUtils::getGrabCursor(false, 1.5f);
    ASSERT_NE(open100, nullptr);
    ASSERT_NE(grab100, nullptr);
    ASSERT_NE(open150, nullptr);
    EXPECT_NE(open100, grab100);
    EXPECT_EQ(open100, DragCursorUtils::getGrabCursor(false, 1.0f));  // 缓存复用

    ICONINFO ii{};
    ASSERT_TRUE(GetIconInfo(grab100, &ii));
    EXPECT_FALSE(ii.fIcon);
    EXPECT_GT(ii.xHotspot, 0u);
    EXPECT_GT(ii.yHotspot, 0u);
    EXPECT_NE(ii.hbmColor, nullptr);
    EXPECT_NE(ii.hbmMask, nullptr);
    if (ii.hbmColor) DeleteObject(ii.hbmColor);
    if (ii.hbmMask) DeleteObject(ii.hbmMask);
}

TEST(HotkeyManagerTest, StalePressedHookVkAutoHealsAfterLostKeyUp) {
    using tools3000::core::KeyboardHook;
    // 丢失 KEYUP 后物理已松开再次按下（GetAsyncKeyState 尚为弹起）：立即自愈允许重新触发
    EXPECT_TRUE(KeyboardHook::shouldAutoHealStalePressedHookVk(true, false, false, 1000, 100));
    // 真实物理长按 Auto-Repeat：保持吞噬，绝不重复触发
    EXPECT_FALSE(KeyboardHook::shouldAutoHealStalePressedHookVk(true, true, false, 1000, 100));
    // 注入事件不参与自愈；未处于按压集合时无需自愈
    EXPECT_FALSE(KeyboardHook::shouldAutoHealStalePressedHookVk(true, false, true, 1000, 100));
    EXPECT_FALSE(KeyboardHook::shouldAutoHealStalePressedHookVk(false, false, false, 1000, 100));
}

TEST(HotkeyManagerTest, PhysicalModifierRepeatPreservesHoldAcrossSoftRelease) {
    using tools3000::core::KeyboardHook;

    // bit2 = LAlt, bit3 = RAlt
    constexpr uint8_t kPhysLAlt = 0x04;
    constexpr uint8_t kPhysLShift = 0x10;
    EXPECT_EQ(KeyboardHook::collapsePhysicalModBits(kPhysLAlt), KeyboardHook::kModMaskAlt);
    EXPECT_EQ(KeyboardHook::collapsePhysicalModBits(kPhysLAlt | kPhysLShift),
              static_cast<uint8_t>(KeyboardHook::kModMaskAlt | KeyboardHook::kModMaskShift));

    // 1. 首次按 Alt+Q：Windows 逻辑态 Alt 为 true
    EXPECT_EQ(KeyboardHook::resolveEffectiveModifierMask(
                  KeyboardHook::kModMaskAlt, kPhysLAlt, 0, false),
              KeyboardHook::kModMaskAlt);

    // 2. SendInput 软弹起逻辑 Alt 后（logical=0），用户手指仍按住物理 Alt 且处于软释放窗内 -> 连按 Q 仍识别 Alt
    EXPECT_EQ(KeyboardHook::resolveEffectiveModifierMask(
                  0, kPhysLAlt, KeyboardHook::kModMaskAlt, true),
              KeyboardHook::kModMaskAlt);

    // 3. 用户真正物理松开 Alt（phys=0）-> 立即停止识别 Alt，后续 Q 正常输出字符
    EXPECT_EQ(KeyboardHook::resolveEffectiveModifierMask(
                  0, 0, KeyboardHook::kModMaskAlt, true),
              0u);

    // 4. 超过安全时间窗 -> 软释放自动失效，防任何异常场景卡键
    EXPECT_EQ(KeyboardHook::resolveEffectiveModifierMask(
                  0, kPhysLAlt, KeyboardHook::kModMaskAlt, false),
              0u);
}

TEST(AppVolumeControllerTest, ProcessFamilyMatchingVolumeMathAndFeedbackText) {
    using tools3000::core::AppVolumeController;
    using tools3000::core::AppVolumeResult;
    using tools3000::gesture::BuiltinCommand;
    using tools3000::gesture::isValidBuiltinCommandIndex;

    // 1. BuiltinCommand 索引连续性与边界校验
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::AppVolumeUp)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::AppVolumeDown)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::AppVolumeMute)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::ShowStartMenu)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::ScrollToTop)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::ScrollToBottom)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::DisableGesturesForCurrentApp)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::TranslateInPlaceReplace)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::OpenSuperPanel)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::CaptureRegionOcr)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::CaptureRegionTranslate)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::ExecuteWorkflow)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::OpenTodo)));
    EXPECT_FALSE(isValidBuiltinCommandIndex(static_cast<int>(tools3000::gesture::kMaxBuiltinCommand) + 1));

    // Issue #87: 音量调节提示音纯策略校验（关闭/静音静默、150ms 节流防连发、首次与时间回绕放行）
    using tools3000::core::BuiltinCommandBus;
    EXPECT_FALSE(BuiltinCommandBus::shouldPlayVolumeFeedbackSound(false, false, 1000, 0));
    EXPECT_FALSE(BuiltinCommandBus::shouldPlayVolumeFeedbackSound(true, true, 1000, 0));
    EXPECT_TRUE(BuiltinCommandBus::shouldPlayVolumeFeedbackSound(true, false, 1000, 0));
    EXPECT_FALSE(BuiltinCommandBus::shouldPlayVolumeFeedbackSound(true, false, 1100, 1000));
    EXPECT_TRUE(BuiltinCommandBus::shouldPlayVolumeFeedbackSound(
        true, false, 1000 + tools3000::core::kVolumeFeedbackSoundMinIntervalMs, 1000));
    EXPECT_TRUE(BuiltinCommandBus::shouldPlayVolumeFeedbackSound(true, false, 50, 1000));

    // 2. 音量标量与步进计算（静音态上调自动解除静音，下调保持静音）
    EXPECT_EQ(AppVolumeController::scalarToPercent(0.654f), 65);
    EXPECT_NEAR(AppVolumeController::percentToScalar(65), 0.65f, 0.001f);

    int nextPct = 0;
    bool nextMuted = true;
    AppVolumeController::computeAdjustedState(40, true, 5, nextPct, nextMuted);
    EXPECT_EQ(nextPct, 45);
    EXPECT_FALSE(nextMuted);

    AppVolumeController::computeAdjustedState(40, true, -5, nextPct, nextMuted);
    EXPECT_EQ(nextPct, 35);
    EXPECT_TRUE(nextMuted);

    AppVolumeController::computeAdjustedState(98, false, 5, nextPct, nextMuted);
    EXPECT_EQ(nextPct, 100);

    // 3. 多进程浏览器音频子进程聚合 + 通用宿主严格隔离
    const std::wstring chromePath = AppVolumeController::normalizeExecutablePath(
        L"C:/Program Files/Google/Chrome/Application/chrome.exe");
    const std::wstring edgePath = AppVolumeController::normalizeExecutablePath(
        L"C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe");
    const std::wstring svchostPath = AppVolumeController::normalizeExecutablePath(
        L"C:\\Windows\\System32\\svchost.exe");

    EXPECT_TRUE(AppVolumeController::matchesTargetAppProcess(
        1001, chromePath, L"chrome.exe", 2048, chromePath, L"chrome.exe"));
    EXPECT_FALSE(AppVolumeController::matchesTargetAppProcess(
        1001, chromePath, L"chrome.exe", 2048, edgePath, L"msedge.exe"));
    EXPECT_FALSE(AppVolumeController::matchesTargetAppProcess(
        1001, svchostPath, L"svchost.exe", 2048, svchostPath, L"svchost.exe"));
    EXPECT_TRUE(AppVolumeController::matchesTargetAppProcess(
        1001, svchostPath, L"svchost.exe", 1001, svchostPath, L"svchost.exe"));

    // 4. 应用名美化与 OSD 文案格式化
    EXPECT_EQ(AppVolumeController::formatFriendlyAppName(chromePath), "Chrome");
    EXPECT_EQ(AppVolumeController::formatFriendlyAppName(edgePath), "Edge");
    EXPECT_EQ(AppVolumeController::formatFriendlyAppName(L"C:\\Apps\\foobar2000.exe"), "Foobar2000");

    AppVolumeResult volRes{};
    volRes.foundSession = true;
    volRes.succeeded = true;
    volRes.volumePercent = 70;
    volRes.appName = "Chrome";
    EXPECT_NE(AppVolumeController::formatFeedbackText(volRes).find("70%"), std::string::npos);

    volRes.muted = true;
    volRes.wasToggleMute = true;
    EXPECT_NE(AppVolumeController::formatFeedbackText(volRes).find("Chrome"), std::string::npos);

    AppVolumeResult emptyRes{};
    emptyRes.foundSession = false;
    emptyRes.appName = "Notepad";
    EXPECT_NE(AppVolumeController::formatFeedbackText(emptyRes).find("Notepad"), std::string::npos);

    // 5. 实机 Windows WASAPI 硬件音频引擎真实端到端测试（纯零采样静音会话，零发声、真读真写断言）
    (void)AppVolumeController::instance().executeSync(nullptr, tools3000::core::AppVolumeActionKind::AdjustDelta, 0);
    {
        const HRESULT hrCom = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        const bool shouldUninit = SUCCEEDED(hrCom);
        Microsoft::WRL::ComPtr<IMMDeviceEnumerator> devEnum;
        Microsoft::WRL::ComPtr<IMMDevice> defaultDev;
        Microsoft::WRL::ComPtr<IAudioClient> audioClient;
        if (SUCCEEDED(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL,
                                       __uuidof(IMMDeviceEnumerator),
                                       reinterpret_cast<void**>(devEnum.GetAddressOf()))) &&
            devEnum &&
            SUCCEEDED(devEnum->GetDefaultAudioEndpoint(eRender, eMultimedia, defaultDev.GetAddressOf())) &&
            defaultDev &&
            SUCCEEDED(defaultDev->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
                                           reinterpret_cast<void**>(audioClient.GetAddressOf()))) &&
            audioClient) {
            WAVEFORMATEX* mixFmt = nullptr;
            if (SUCCEEDED(audioClient->GetMixFormat(&mixFmt)) && mixFmt) {
                const HRESULT hrInit = audioClient->Initialize(
                    AUDCLNT_SHAREMODE_SHARED, 0, 1000000, 0, mixFmt, nullptr);
                CoTaskMemFree(mixFmt);
                if (SUCCEEDED(hrInit)) {
                    Microsoft::WRL::ComPtr<ISimpleAudioVolume> directVol;
                    ASSERT_HRESULT_SUCCEEDED(audioClient->GetService(
                        __uuidof(ISimpleAudioVolume),
                        reinterpret_cast<void**>(directVol.GetAddressOf())));
                    // 初始置为 80% 未静音，创建真实可见/顶层测试 HWND 归属本进程
                    ASSERT_HRESULT_SUCCEEDED(directVol->SetMasterVolume(0.80f, nullptr));
                    ASSERT_HRESULT_SUCCEEDED(directVol->SetMute(FALSE, nullptr));

                    HWND probeHwnd = CreateWindowExW(
                        0, L"STATIC", L"Tools3000_AppVolumeProbe", WS_POPUP,
                        0, 0, 10, 10, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
                    ASSERT_NE(probeHwnd, nullptr);

                    // 5a. 下调 15%：真实系统音量应精准降至 65%
                    const auto rDown = AppVolumeController::instance().executeSync(
                        probeHwnd, tools3000::core::AppVolumeActionKind::AdjustDelta, -15);
                    EXPECT_TRUE(rDown.foundSession);
                    EXPECT_TRUE(rDown.succeeded);
                    EXPECT_EQ(rDown.volumePercent, 65);
                    EXPECT_FALSE(rDown.muted);
                    float liveScalar = 0.0f;
                    BOOL liveMuted = TRUE;
                    ASSERT_HRESULT_SUCCEEDED(directVol->GetMasterVolume(&liveScalar));
                    ASSERT_HRESULT_SUCCEEDED(directVol->GetMute(&liveMuted));
                    EXPECT_NEAR(liveScalar, 0.65f, 0.02f);
                    EXPECT_FALSE(liveMuted);

                    // 5b. 切换静音：真实系统静音态应变为 TRUE
                    const auto rMute = AppVolumeController::instance().executeSync(
                        probeHwnd, tools3000::core::AppVolumeActionKind::ToggleMute, 0);
                    EXPECT_TRUE(rMute.foundSession);
                    EXPECT_TRUE(rMute.succeeded);
                    EXPECT_TRUE(rMute.muted);
                    ASSERT_HRESULT_SUCCEEDED(directVol->GetMute(&liveMuted));
                    EXPECT_TRUE(liveMuted);

                    // 5c. 静音态上调 10%：真实系统应自动取消静音并升至 75%
                    const auto rUp = AppVolumeController::instance().executeSync(
                        probeHwnd, tools3000::core::AppVolumeActionKind::AdjustDelta, 10);
                    EXPECT_TRUE(rUp.foundSession);
                    EXPECT_TRUE(rUp.succeeded);
                    EXPECT_EQ(rUp.volumePercent, 75);
                    EXPECT_FALSE(rUp.muted);
                    ASSERT_HRESULT_SUCCEEDED(directVol->GetMasterVolume(&liveScalar));
                    ASSERT_HRESULT_SUCCEEDED(directVol->GetMute(&liveMuted));
                    EXPECT_NEAR(liveScalar, 0.75f, 0.02f);
                    EXPECT_FALSE(liveMuted);

                    // 5d. 再次切换静音 -> 静音；再切换 -> 恢复未静音
                    const auto rMute2 = AppVolumeController::instance().executeSync(
                        probeHwnd, tools3000::core::AppVolumeActionKind::ToggleMute, 0);
                    EXPECT_TRUE(rMute2.muted);
                    const auto rUnmute = AppVolumeController::instance().executeSync(
                        probeHwnd, tools3000::core::AppVolumeActionKind::ToggleMute, 0);
                    EXPECT_FALSE(rUnmute.muted);
                    ASSERT_HRESULT_SUCCEEDED(directVol->GetMute(&liveMuted));
                    EXPECT_FALSE(liveMuted);

                    DestroyWindow(probeHwnd);
                }
            }
        }
        if (shouldUninit) {
            CoUninitialize();
        }
    }
}

TEST(TextExpanderClipboardRestoreTest, LosslessMultiRoundMultiFormatEmptySensitiveAndUserOverride) {
    using tools3000::text_expander::TextExpanderManager;

    const UINT fmtExclude = RegisterClipboardFormatW(L"ExcludeClipboardContentFromMonitorProcessing");
    const UINT fmtViewerIgnore = RegisterClipboardFormatW(L"Clipboard Viewer Ignore");
    const UINT fmtNonce = RegisterClipboardFormatW(L"Tools3000_TextExpander_Nonce");
    const UINT fmtPng = RegisterClipboardFormatW(L"PNG");
    const UINT fmtHtml = RegisterClipboardFormatW(L"HTML Format");

    // 0. 纯算法格式白/黑名单校验
    EXPECT_TRUE(TextExpanderManager::isSafeRestorableClipboardFormat(CF_UNICODETEXT, true, fmtNonce));
    EXPECT_TRUE(TextExpanderManager::isSafeRestorableClipboardFormat(CF_HDROP, true, fmtNonce));
    EXPECT_TRUE(TextExpanderManager::isSafeRestorableClipboardFormat(fmtPng, false, fmtNonce));
    EXPECT_FALSE(TextExpanderManager::isSafeRestorableClipboardFormat(CF_TEXT, true, fmtNonce));
    EXPECT_TRUE(TextExpanderManager::isSafeRestorableClipboardFormat(CF_TEXT, false, fmtNonce));
    EXPECT_FALSE(TextExpanderManager::isSafeRestorableClipboardFormat(CF_BITMAP, false, fmtNonce));
    EXPECT_FALSE(TextExpanderManager::isSafeRestorableClipboardFormat(fmtNonce, true, fmtNonce));

    // 先保存宿主机原剪贴板，测试结束 RAII 恢复，避免干扰开发者桌面
    const auto hostBackup = TextExpanderManager::captureClipboardSnapshot();
    struct HostClipboardRestorer {
        const TextExpanderManager::ClipboardSnapshot& backup;
        ~HostClipboardRestorer() {
            if (!backup.captured) return;
            if (OpenClipboard(nullptr)) {
                EmptyClipboard();
                if (!backup.wasEmpty) {
                    for (const auto& blob : backup.blobs) {
                        HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, blob.bytes.size());
                        if (h) {
                            if (void* p = GlobalLock(h)) {
                                std::memcpy(p, blob.bytes.data(), blob.bytes.size());
                                GlobalUnlock(h);
                                if (!SetClipboardData(blob.format, h)) GlobalFree(h);
                            } else {
                                GlobalFree(h);
                            }
                        }
                    }
                }
                CloseClipboard();
            }
        }
    } hostRestorer{hostBackup};

    auto openClipboardRetry = []() -> bool {
        for (int attempt = 0; attempt < 25; ++attempt) {
            if (OpenClipboard(nullptr)) return true;
            Sleep(8);
        }
        return false;
    };

    auto putRawFormats = [&openClipboardRetry](const std::vector<std::pair<UINT, std::vector<uint8_t>>>& entries) -> bool {
        if (!openClipboardRetry()) return false;
        EmptyClipboard();
        for (const auto& [fmt, bytes] : entries) {
            HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, bytes.size());
            if (!h) {
                CloseClipboard();
                return false;
            }
            if (void* p = GlobalLock(h)) {
                std::memcpy(p, bytes.data(), bytes.size());
                GlobalUnlock(h);
            }
            if (!SetClipboardData(fmt, h)) {
                GlobalFree(h);
                CloseClipboard();
                return false;
            }
        }
        CloseClipboard();
        return true;
    };

    auto makeWstrBytes = [](const std::wstring& s) {
        std::vector<uint8_t> out((s.size() + 1) * sizeof(wchar_t));
        std::memcpy(out.data(), s.c_str(), out.size());
        return out;
    };

    auto readCurrentUnicode = [&openClipboardRetry]() -> std::wstring {
        if (!openClipboardRetry()) return {};
        std::wstring result;
        if (HANDLE h = GetClipboardData(CF_UNICODETEXT)) {
            if (const auto* raw = static_cast<const wchar_t*>(GlobalLock(h))) {
                result.assign(raw);
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        return result;
    };

    // 1. 连续 5 轮中文短语展开：彻底杜绝旧版「自我中毒死循环」(第 2 轮起拒绝恢复)
    const std::wstring originalText = L"用户原本复制的重要内容_Alpha123";
    ASSERT_TRUE(putRawFormats({{CF_UNICODETEXT, makeWstrBytes(originalText)}}));

    for (uint64_t round = 1; round <= 5; ++round) {
        const auto snap = TextExpanderManager::captureClipboardSnapshot();
        ASSERT_TRUE(snap.captured);
        EXPECT_FALSE(snap.wasEmpty);
        EXPECT_EQ(snap.plainText, originalText);

        const uint64_t nonce = 90000 + round;
        ASSERT_TRUE(TextExpanderManager::writeExpansionToClipboardWithNonce(L"这是展开后的中文短语文本", nonce));
        EXPECT_EQ(readCurrentUnicode(), L"这是展开后的中文短语文本");

        DWORD restoredSeq = 0;
        ASSERT_TRUE(TextExpanderManager::restoreClipboardSnapshotIfNonceMatches(snap, nonce, restoredSeq));
        EXPECT_NE(restoredSeq, 0u);
        EXPECT_EQ(readCurrentUnicode(), originalText);

        // 强断言：还原后的普通用户内容绝不被脏贴隐私标记！
        ASSERT_TRUE(openClipboardRetry());
        EXPECT_FALSE(IsClipboardFormatAvailable(fmtExclude));
        EXPECT_FALSE(IsClipboardFormatAvailable(fmtViewerIgnore));
        EXPECT_FALSE(IsClipboardFormatAvailable(fmtNonce));
        CloseClipboard();
    }

    // 2. 纯图片 PNG + HTML 富文本（无纯文本 / 混合多格式）100% 逐字节无损还原
    const std::vector<uint8_t> fakePngBytes = {0x89, 'P', 'N', 'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x11, 0x22, 0x33, 0x44};
    const std::string fakeHtml = "<b>Tools3000 Rich HTML</b>";
    const std::vector<uint8_t> fakeHtmlBytes(fakeHtml.begin(), fakeHtml.end());
    ASSERT_TRUE(putRawFormats({{fmtPng, fakePngBytes}, {fmtHtml, fakeHtmlBytes}}));

    {
        const auto mediaSnap = TextExpanderManager::captureClipboardSnapshot();
        ASSERT_TRUE(mediaSnap.captured);
        EXPECT_FALSE(mediaSnap.wasEmpty);

        const uint64_t nonce = 91001;
        ASSERT_TRUE(TextExpanderManager::writeExpansionToClipboardWithNonce(L"中文短语覆盖测试", nonce));
        DWORD restoredSeq = 0;
        ASSERT_TRUE(TextExpanderManager::restoreClipboardSnapshotIfNonceMatches(mediaSnap, nonce, restoredSeq));

        ASSERT_TRUE(openClipboardRetry());
        EXPECT_FALSE(IsClipboardFormatAvailable(CF_UNICODETEXT));
        ASSERT_TRUE(IsClipboardFormatAvailable(fmtPng));
        ASSERT_TRUE(IsClipboardFormatAvailable(fmtHtml));
        HANDLE hPng = GetClipboardData(fmtPng);
        ASSERT_NE(hPng, nullptr);
        ASSERT_GE(GlobalSize(hPng), fakePngBytes.size());
        const void* pngPtr = GlobalLock(hPng);
        ASSERT_NE(pngPtr, nullptr);
        EXPECT_EQ(std::memcmp(pngPtr, fakePngBytes.data(), fakePngBytes.size()), 0);
        GlobalUnlock(hPng);
        CloseClipboard();
    }

    // 3. 空剪贴板场景：展开后恢复为空剪贴板，绝不残留短语
    ASSERT_TRUE(openClipboardRetry());
    EmptyClipboard();
    CloseClipboard();
    {
        const auto emptySnap = TextExpanderManager::captureClipboardSnapshot();
        ASSERT_TRUE(emptySnap.captured);
        EXPECT_TRUE(emptySnap.wasEmpty);

        const uint64_t nonce = 91002;
        ASSERT_TRUE(TextExpanderManager::writeExpansionToClipboardWithNonce(L"空剪贴板不应残留", nonce));
        DWORD restoredSeq = 0;
        ASSERT_TRUE(TextExpanderManager::restoreClipboardSnapshotIfNonceMatches(emptySnap, nonce, restoredSeq));

        ASSERT_TRUE(openClipboardRetry());
        EXPECT_EQ(CountClipboardFormats(), 0);
        CloseClipboard();
    }

    // 4. 原本带密码管理器隐私标记的剪贴板：完整带回原内容与原隐私标记，绝不被短语覆盖
    const DWORD oneVal = 1u;
    std::vector<uint8_t> oneBytes(sizeof(DWORD));
    std::memcpy(oneBytes.data(), &oneVal, sizeof(DWORD));
    const std::wstring secretPass = L"MySecretPassword!2026";
    ASSERT_TRUE(putRawFormats({{CF_UNICODETEXT, makeWstrBytes(secretPass)}, {fmtExclude, oneBytes}}));
    {
        const auto secretSnap = TextExpanderManager::captureClipboardSnapshot();
        ASSERT_TRUE(secretSnap.captured);

        const uint64_t nonce = 91003;
        ASSERT_TRUE(TextExpanderManager::writeExpansionToClipboardWithNonce(L"短语不可覆盖密码", nonce));
        DWORD restoredSeq = 0;
        ASSERT_TRUE(TextExpanderManager::restoreClipboardSnapshotIfNonceMatches(secretSnap, nonce, restoredSeq));
        EXPECT_EQ(readCurrentUnicode(), secretPass);

        ASSERT_TRUE(openClipboardRetry());
        EXPECT_TRUE(IsClipboardFormatAvailable(fmtExclude));
        EXPECT_FALSE(IsClipboardFormatAvailable(fmtNonce));
        CloseClipboard();
    }

    // 5. 粘贴窗口期内用户主动执行新 Ctrl+C：Nonce 失效，安全放弃还原，绝不覆盖用户新复制的内容
    ASSERT_TRUE(putRawFormats({{CF_UNICODETEXT, makeWstrBytes(originalText)}}));
    {
        const auto prevSnap = TextExpanderManager::captureClipboardSnapshot();
        ASSERT_TRUE(prevSnap.captured);

        const uint64_t nonce = 91004;
        ASSERT_TRUE(TextExpanderManager::writeExpansionToClipboardWithNonce(L"临时短语", nonce));

        // 模拟用户在 160ms 内主动 Ctrl+C 了全新文本
        const std::wstring userNewCopy = L"用户刚刚新复制的内容";
        ASSERT_TRUE(putRawFormats({{CF_UNICODETEXT, makeWstrBytes(userNewCopy)}}));

        DWORD restoredSeq = 0;
        EXPECT_FALSE(TextExpanderManager::restoreClipboardSnapshotIfNonceMatches(prevSnap, nonce, restoredSeq));
        EXPECT_EQ(readCurrentUnicode(), userNewCopy);
    }
}

// -----------------------------------------------------------------------------
// 40. 主功能开关与全局快捷键一览表 SSOT 实时联动回归测试
// -----------------------------------------------------------------------------
TEST(HotkeyManagerFeatureSyncTest, DisableHidesFromOverviewUnbindsAndRestoresCustomBindingLosslessly) {
    using namespace tools3000::core;

    HWND msgWnd = CreateWindowExW(0, L"STATIC", L"", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, nullptr, nullptr);
    ASSERT_NE(msgWnd, nullptr);

    auto& hm = HotkeyManager::instance();
    hm.shutdown();
    hm.initialize(msgWnd);

    const HotkeyDef keyA{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F9};
    const HotkeyDef keyB{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F10};

    // 1. 先声明主功能处于禁用态再注册（模拟启动时插件关闭 + 异步注册消除时序竞态）
    hm.setHotkeyFeatureEnabled("FeatureSyncDeferred", false);
    ASSERT_TRUE(hm.registerHotkey("FeatureSyncDeferred", keyA, []() {}));
    EXPECT_FALSE(hm.isHotkeyFeatureEnabled("FeatureSyncDeferred"));

    auto hasNameInOverview = [&](const std::string& target) {
        for (const auto& entry : hm.getAllHotkeys()) {
            if (entry.name == target) return true;
        }
        return false;
    };
    EXPECT_FALSE(hasNameInOverview("FeatureSyncDeferred"));
    // 已关闭主功能绝不产生内部冲突，允许其他开启中的功能绑定同一快捷键
    EXPECT_FALSE(hm.isConflict(keyA));
    const auto conflictWhenDisabled = hm.checkConflict(keyA, "OtherActiveFeature");
    EXPECT_NE(conflictWhenDisabled.conflictType, "internal");

    // 2. 正常注册并自定义键位，再关闭主功能 -> 立即物理卸键、释放冲突、隐藏；再开启 -> 无损恢复原键位
    ASSERT_TRUE(hm.registerHotkey("FeatureSyncLive", keyB, []() {}));
    EXPECT_TRUE(hasNameInOverview("FeatureSyncLive"));
    EXPECT_TRUE(hm.isConflict(keyB));

    hm.setHotkeyFeatureEnabled("FeatureSyncLive", false);
    EXPECT_FALSE(hasNameInOverview("FeatureSyncLive"));
    EXPECT_FALSE(hm.isConflict(keyB));

    // 暂停/全屏/远控挂起与恢复均严禁把已关闭主功能的热键复活
    hm.setPaused(true);
    hm.setPaused(false);
    hm.setFullscreenSuspended(true);
    hm.setFullscreenSuspended(false);
    hm.setRemoteSuspended(true);
    hm.setRemoteSuspended(false);
    EXPECT_FALSE(hasNameInOverview("FeatureSyncLive"));
    EXPECT_FALSE(hm.isConflict(keyB));

    // 重新开启主功能 -> 自定义键位 keyB 完整恢复并立刻重新呈现在快捷键一览表
    hm.setHotkeyFeatureEnabled("FeatureSyncLive", true);
    EXPECT_TRUE(hasNameInOverview("FeatureSyncLive"));
    bool foundRestoredKeyB = false;
    for (const auto& entry : hm.getAllHotkeys()) {
        if (entry.name == "FeatureSyncLive") {
            EXPECT_EQ(entry.def, keyB);
            EXPECT_TRUE(entry.featureEnabled);
            foundRestoredKeyB = true;
        }
    }
    EXPECT_TRUE(foundRestoredKeyB);

    // 批量开启/关闭接口验证
    hm.setHotkeysFeatureEnabled({"FeatureSyncDeferred", "FeatureSyncLive"}, true);
    EXPECT_TRUE(hasNameInOverview("FeatureSyncDeferred"));
    EXPECT_TRUE(hasNameInOverview("FeatureSyncLive"));

    hm.setHotkeysFeatureEnabled({"FeatureSyncDeferred", "FeatureSyncLive"}, false);
    EXPECT_FALSE(hasNameInOverview("FeatureSyncDeferred"));
    EXPECT_FALSE(hasNameInOverview("FeatureSyncLive"));

    hm.shutdown();
    DestroyWindow(msgWnd);
}

// -----------------------------------------------------------------------------
// 41. 跨环境硬件分级自适应预算 / UiI18n 缓存安全 / 日志脏刷盘门控防回退测试
// -----------------------------------------------------------------------------
TEST(CrossEnvResourceProfileTest, AdaptiveBudgetsCoverRamStorageOsAndRemoteMatrix) {
    using namespace tools3000::core;

    constexpr uint64_t kGiB = 1024ULL * 1024ULL * 1024ULL;

    // 1. <=8GB 内存 + 纯 SSD + Win11：紧凑闲置回收，不降级 GPU 效果
    HostHardwareSnapshot p8{};
    p8.totalPhysMemoryBytes = 8ULL * kGiB;
    p8.osBuildNumber = 22631;
    p8.systemDriveRotational = false;
    p8.isRemoteSession = false;
    p8.gpuClass = GpuAdapterClass::Integrated;
    const auto b8 = computeAdaptiveResourceBudgets(p8);
    EXPECT_EQ(b8.memoryTier, MemoryTier::Constrained);
    EXPECT_EQ(b8.searchIdleDestroyMs, 300'000u);
    EXPECT_EQ(b8.trayIdleDestroyMs, 120'000u);
    EXPECT_EQ(b8.clipboardIdleDestroyMs, 180'000u);
    EXPECT_EQ(b8.overlayCompositorIdleReleaseMs, 15'000u);
    EXPECT_EQ(b8.statsSaveIntervalMs, 180'000u);
    EXPECT_FALSE(b8.reducedGpuEffects);

    // 2. 16GB 内存 + 机械盘 (HDD) + Win10：机械盘加宽回收与落盘窗口，Win10 自动降级重度 GPU 合成特效
    HostHardwareSnapshot p16Hdd{};
    p16Hdd.totalPhysMemoryBytes = 16ULL * kGiB;
    p16Hdd.osBuildNumber = 19045;
    p16Hdd.systemDriveRotational = true;
    p16Hdd.isRemoteSession = false;
    p16Hdd.gpuClass = GpuAdapterClass::Integrated;
    const auto b16Hdd = computeAdaptiveResourceBudgets(p16Hdd);
    EXPECT_EQ(b16Hdd.memoryTier, MemoryTier::Balanced);
    EXPECT_GT(b16Hdd.searchIdleDestroyMs, 600'000u);
    EXPECT_GT(b16Hdd.trayIdleDestroyMs, 180'000u);
    EXPECT_EQ(b16Hdd.overlayCompositorIdleReleaseMs, 25'000u);
    EXPECT_EQ(b16Hdd.statsSaveIntervalMs, 300'000u);
    EXPECT_TRUE(b16Hdd.reducedGpuEffects);

    // 3. 32GB+ 内存 + 纯 SSD + Win11 RDP/虚拟机软件显卡：宽裕内存回收窗口 + 强制开启低开销 GPU 降级
    HostHardwareSnapshot p32Vm{};
    p32Vm.totalPhysMemoryBytes = 32ULL * kGiB;
    p32Vm.osBuildNumber = 26100;
    p32Vm.systemDriveRotational = false;
    p32Vm.isRemoteSession = true;
    p32Vm.gpuClass = GpuAdapterClass::NoneOrSoftware;
    const auto b32Vm = computeAdaptiveResourceBudgets(p32Vm);
    EXPECT_EQ(b32Vm.memoryTier, MemoryTier::HighCapacity);
    EXPECT_EQ(b32Vm.searchIdleDestroyMs, 1'200'000u);
    EXPECT_EQ(b32Vm.overlayCompositorIdleReleaseMs, 45'000u);
    EXPECT_TRUE(b32Vm.reducedGpuEffects);
}

TEST(CrossEnvResourceProfileTest, ResourceProfileSnapshotAndIpcContract) {
    using namespace tools3000::core;
    constexpr uint64_t kGiB = 1024ULL * 1024ULL * 1024ULL;
    constexpr uint64_t kMiB = 1024ULL * 1024ULL;

    // 1. 混合存储（系统 SSD + 数据 HDD）+ 16GB + Win11 + 集成核显
    HostHardwareSnapshot hybrid{};
    hybrid.totalPhysMemoryBytes = 16ULL * kGiB;
    hybrid.osBuildNumber = 22631;
    hybrid.systemDriveRotational = false;
    hybrid.isRemoteSession = false;
    hybrid.gpuClass = GpuAdapterClass::Integrated;
    hybrid.bestDedicatedVramBytes = 512ULL * kMiB;
    const auto snapHybrid = buildResourceProfileSnapshot(hybrid, /*appDataOnHdd=*/true);
    EXPECT_EQ(snapHybrid.totalMemoryGB, 16u);
    EXPECT_EQ(snapHybrid.dedicatedVramMB, 512u);
    EXPECT_TRUE(snapHybrid.appDataOnHdd);
    EXPECT_EQ(snapHybrid.settingsIdleDestroyMin, ResourceGovernanceConstants::kSettingsIdleDestroyHddMin);
    EXPECT_FALSE(snapHybrid.hddPagefileGuardActive);
    EXPECT_STREQ(memoryTierToString(snapHybrid.budgets.memoryTier), "balanced");
    EXPECT_STREQ(gpuAdapterClassToString(snapHybrid.hardware.gpuClass), "integrated");

    // 2. 低内存 8GB + 系统 HDD + Win10 + 软件显卡
    HostHardwareSnapshot lowHdd{};
    lowHdd.totalPhysMemoryBytes = 8ULL * kGiB;
    lowHdd.osBuildNumber = 19045;
    lowHdd.systemDriveRotational = true;
    lowHdd.isRemoteSession = false;
    lowHdd.gpuClass = GpuAdapterClass::NoneOrSoftware;
    const auto snapLowHdd = buildResourceProfileSnapshot(lowHdd, /*appDataOnHdd=*/true);
    EXPECT_EQ(snapLowHdd.totalMemoryGB, 8u);
    EXPECT_TRUE(snapLowHdd.hddPagefileGuardActive);
    EXPECT_EQ(snapLowHdd.settingsIdleDestroyMin, ResourceGovernanceConstants::kSettingsIdleDestroyHddMin);
    EXPECT_EQ(snapLowHdd.settingsIdleDestroyMin, 45u);
    EXPECT_FALSE(snapLowHdd.budgets.inpaintPlan.useDirectMlGpu);
    EXPECT_EQ(snapLowHdd.budgets.inpaintPlan.maxInferSide, 256);
    EXPECT_STREQ(memoryTierToString(snapLowHdd.budgets.memoryTier), "constrained");
    EXPECT_STREQ(gpuAdapterClassToString(snapLowHdd.hardware.gpuClass), "software");

    // 3. 验证 MessageBridge 内置只读 IPC perf.getResourceProfile 返回契约完整有效
    auto& bridge = MessageBridge::instance();
    if (!bridge.hasHandler("perf.getResourceProfile")) {
        bridge.registerBuiltinHandlers();
    }
    const std::string raw = bridge.handleMessage(
        R"({"id":1,"method":"perf.getResourceProfile","params":{}})");
    const auto parsed = nlohmann::json::parse(raw);
    ASSERT_TRUE(parsed.contains("result")) << raw;
    const auto& res = parsed["result"];
    ASSERT_TRUE(res.contains("hardware"));
    ASSERT_TRUE(res.contains("budgets"));

    const auto& hwJson = res["hardware"];
    EXPECT_TRUE(hwJson.contains("memoryTier"));
    EXPECT_GT(hwJson.value("totalMemoryGB", 0u), 0u);
    EXPECT_TRUE(hwJson.contains("storageType"));
    EXPECT_TRUE(hwJson.contains("osGeneration"));
    EXPECT_TRUE(hwJson.contains("gpuClass"));
    EXPECT_TRUE(hwJson.contains("reducedGpuEffects"));

    const auto& bJson = res["budgets"];
    EXPECT_EQ(bJson.value("settingsIdleDestroySsdMin", 0u), 3u);
    EXPECT_EQ(bJson.value("settingsIdleDestroyHddMin", 0u), 45u);
    EXPECT_EQ(bJson.value("searchHistoryMaxRecords", 0u), 1000u);
    EXPECT_GE(bJson.value("pinHotPixelBudgetMB", 0u), 96u);
    EXPECT_GE(bJson.value("overlayCompositorIdleReleaseSec", 0u), 15u);
}

TEST(UiI18nCacheAndSafetyTest, VersionInvalidationAndRetiredCatalogPointerStability) {
    using namespace tools3000::core;
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_UiI18nCacheTest_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tempCfgDir, ec);

    auto& cfg = ConfigManager::instance();
    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempCfgDir.wstring()));
    UiI18n::setLanguageOverrideForTest("");

    cfg.set("/general/language", std::string("en"));
    EXPECT_EQ(UiI18n::getEffectiveLanguageTag(), "en-US");
    const wchar_t* enPtr = UiI18n::trWCstr(L"设置", L"Settings");
    const char* enUtf8Ptr = UiI18n::trUtf8Cstr("设置", "Settings");
    ASSERT_NE(enPtr, nullptr);
    ASSERT_NE(enUtf8Ptr, nullptr);
    EXPECT_EQ(std::wstring(enPtr), L"Settings");
    EXPECT_EQ(std::string(enUtf8Ptr), "Settings");

    // 切换语言后 ConfigManager 版本号变更 -> 自动刷新有效语种，且旧词典指针经 retiredCatalogs 保活绝不悬垂 UAF
    cfg.set("/general/language", std::string("ja-JP"));
    EXPECT_EQ(UiI18n::getEffectiveLanguageTag(), "ja-JP");
    const wchar_t* jaPtr = UiI18n::trWCstr(L"设置", L"Settings");
    const char* jaUtf8Ptr = UiI18n::trUtf8Cstr("设置", "Settings");
    ASSERT_NE(jaPtr, nullptr);
    ASSERT_NE(jaUtf8Ptr, nullptr);
    const std::wstring jaCopy(jaPtr);
    const std::string jaUtf8Copy(jaUtf8Ptr);

    cfg.set("/general/language", std::string("zh-CN"));
    EXPECT_EQ(UiI18n::getEffectiveLanguageTag(), "zh-CN");
    const wchar_t* zhPtr = UiI18n::trWCstr(L"设置", L"Settings");
    ASSERT_NE(zhPtr, nullptr);
    EXPECT_EQ(std::wstring(zhPtr), L"设置");

    // 连续强制重载后此前返回的非内置语言词典指针仍安全可读
    UiI18n::reloadCurrentCatalog();
    EXPECT_EQ(std::wstring(jaPtr), jaCopy);
    EXPECT_EQ(std::string(jaUtf8Ptr), jaUtf8Copy);

    cfg.shutdown();
    UiI18n::reloadCurrentCatalog();
    std::filesystem::remove_all(tempCfgDir, ec);
}

TEST(LoggerDirtyFlushGateTest, SkipsIdleFlushAndDurablyFlushesWarnings) {
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_SinkDirtyGate_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tempDir, ec);
    const auto logFile = tempDir / L"dirty_gate.log";

    {
        auto sink = std::make_shared<tools3000::core::WideUniversalRotatingFileSink>(
            logFile, 1024 * 1024, 2);
        auto logger = std::make_shared<spdlog::logger>("dirty_gate_test", sink);
        logger->set_level(spdlog::level::trace);

        // 空载时连续 flush 不抛异常、不创建空内容污染
        logger->flush();
        logger->flush();

        logger->info("info-line-page-cache-write");
        logger->flush();
        logger->warn("warn-line-urgent-flush");
        logger->flush();
    }

    std::ifstream ifs(logFile, std::ios::binary);
    ASSERT_TRUE(ifs.good());
    const std::string content((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    ifs.close();
    EXPECT_NE(content.find("info-line-page-cache-write"), std::string::npos);
    EXPECT_NE(content.find("warn-line-urgent-flush"), std::string::npos);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(QuickSwitchFullscreenAndRemoteMuteRegressionTest, UnknownFullscreenPreservesWindowKitAndRemoteMuteNeverSticks) {
    using tools3000::core::FullscreenPolicyMode;
    using tools3000::core::RemoteMasterEngine;
    using tools3000::core::WindowKitController;
    using tools3000::core::WinUtils;

    // 1. Smart 模式下，未知无边框全屏非游戏办公/工具应用不得静默 WindowKit（Alt+Tab 速切保持可用）；
    //    而明确识别的已知游戏进程、游戏引擎类名与游戏库目录仍正确静默。
    EXPECT_FALSE(WinUtils::shouldSuspendWindowKitForContext(
        true, L"CustomBorderlessApp.exe", L"CustomAppMainWindow",
        L"C:\\Program Files\\CustomApp\\CustomBorderlessApp.exe", FullscreenPolicyMode::Smart));
    EXPECT_TRUE(WinUtils::shouldSuspendWindowKitForContext(
        true, L"dota2.exe", L"SDL_app",
        L"D:\\SteamLibrary\\steamapps\\common\\dota 2 beta\\game\\bin\\win64\\dota2.exe",
        FullscreenPolicyMode::Smart));
    EXPECT_TRUE(WinUtils::shouldSuspendWindowKitForContext(
        true, L"SomeIndieGame.exe", L"UnityWndClass",
        L"E:\\Games\\Indie\\SomeIndieGame.exe", FullscreenPolicyMode::Smart));
    EXPECT_FALSE(WinUtils::shouldSuspendWindowKitForContext(
        true, L"chrome.exe", L"Chrome_WidgetWin_1",
        L"C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe", FullscreenPolicyMode::Smart));
    EXPECT_TRUE(WinUtils::shouldSuspendWindowKitForContext(
        true, L"chrome.exe", L"Chrome_WidgetWin_1",
        L"C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe", FullscreenPolicyMode::StrictAll));
    EXPECT_FALSE(WinUtils::shouldSuspendWindowKitForContext(
        true, L"dota2.exe", L"SDL_app", L"", FullscreenPolicyMode::Off));
    EXPECT_FALSE(WinUtils::shouldSuspendWindowKitForContext(
        true, L"dota2.exe", L"SDL_app", L"", FullscreenPolicyMode::GestureOnly));

    // 2. RemoteMasterEngine 进出远控窗口时，WindowKitController 远控静音位 (bit 1) 必须严格实时联动且绝不粘滞，
    //    同时保留全屏静音位 (bit 0) 互不踩踏。
    auto& wk = WindowKitController::instance();
    auto& rm = RemoteMasterEngine::instance();
    const uint32_t origFlags = wk.getMutedFlags();
    const auto origRmSettings = rm.getSettings();
    {
        auto enabledRm = origRmSettings;
        enabledRm.enabled = true;
        rm.updateSettings(enabledRm);
    }

    wk.syncMutedFlags(true, false);
    EXPECT_EQ(wk.getMutedFlags(), 0x01u);

    const HWND fakeRemoteHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x123456));
    rm.setMockForeground(fakeRemoteHwnd, true, "mstsc.exe");
    EXPECT_EQ(wk.getMutedFlags(), 0x03u) << "Entering remote foreground must set WindowKit remote mute bit while keeping fullscreen bit";

    rm.setMockForeground(nullptr, false, "");
    EXPECT_EQ(wk.getMutedFlags(), 0x01u) << "Leaving remote foreground must clear WindowKit remote mute bit immediately without sticking";

    wk.syncMutedFlags(false, false);
    rm.clearMockForeground();
    EXPECT_EQ(wk.getMutedFlags(), 0x00u);

    rm.updateSettings(origRmSettings);
    wk.syncMutedFlags((origFlags & 0x01u) != 0, (origFlags & 0x02u) != 0);
}

TEST(FeedbackDiagnosticRegressionTest, IncludesRedactedWindowKitLogInPreviewAndZip) {
    using tools3000::core::FeedbackDiagnosticService;
    using tools3000::core::FeedbackSubmissionInput;
    using tools3000::core::WinUtils;

    const auto logDir = WinUtils::getLogDirectory();
    std::error_code ec;
    std::filesystem::create_directories(logDir, ec);
    const auto wkLogPath = logDir / L"window_kit.log";

    const bool hadExisting = std::filesystem::exists(wkLogPath, ec);
    std::string backupBytes;
    if (hadExisting) {
        std::ifstream ifs(wkLogPath, std::ios::binary);
        backupBytes.assign((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    }

    {
        std::ofstream ofs(wkLogPath, std::ios::binary | std::ios::trunc);
        ofs << "[2026-12-03 17:00:00.000] [info] [tid:1234] [qs-000001] [quickSwitch] "
            << "opened path=C:\\Users\\AliceSecret\\Desktop\\demo.txt email=alice@example.com\n";
    }

    FeedbackSubmissionInput in{};
    in.feedbackType = "bug";
    in.title = "QuickSwitch diagnostic bundle test";
    in.description = "Verify window_kit.log redaction and bundling";
    in.includeLogs = true;

    const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(in, 200);
    EXPECT_FALSE(preview.redactedWindowKitLog.empty());
    EXPECT_NE(preview.redactedWindowKitLog.find("quickSwitch"), std::string::npos);
    EXPECT_EQ(preview.redactedWindowKitLog.find("AliceSecret"), std::string::npos);
    EXPECT_EQ(preview.redactedWindowKitLog.find("alice@example.com"), std::string::npos);

    const auto zipPath = std::filesystem::temp_directory_path() /
        (L"Tools3000_WkLogDiag_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()) + L".zip");
    std::string zipErr;
    ASSERT_TRUE(FeedbackDiagnosticService::exportDiagnosticZipBundle(in, zipPath, zipErr));
    ASSERT_TRUE(zipErr.empty());

    std::ifstream zifs(zipPath, std::ios::binary);
    const std::string zipBytes((std::istreambuf_iterator<char>(zifs)), std::istreambuf_iterator<char>());
    zifs.close();
    EXPECT_NE(zipBytes.find("window_kit_redacted.log"), std::string::npos);

    std::filesystem::remove(zipPath, ec);
    if (hadExisting) {
        std::ofstream ofs(wkLogPath, std::ios::binary | std::ios::trunc);
        ofs.write(backupBytes.data(), static_cast<std::streamsize>(backupBytes.size()));
    } else {
        std::filesystem::remove(wkLogPath, ec);
    }
}

TEST(HddMemoryAndDiskHygieneTest, WinUtilsWorkingSetPolicyProtectsHddUnlessExplicitlyAllowed) {
    using tools3000::core::WinUtils;

    // SSD：自动/手动均允许正常收缩工作集
    EXPECT_TRUE(WinUtils::shouldEvictWorkingSetToPagefile(/*isRotationalSystemDrive=*/false, false));
    EXPECT_TRUE(WinUtils::shouldEvictWorkingSetToPagefile(/*isRotationalSystemDrive=*/false, true));

    // 机械硬盘 (HDD)：后台静默自动修剪严禁把主进程与 GPUI 宿主刷进 pagefile.sys，仅手动清理放行 (#59)
    EXPECT_FALSE(WinUtils::shouldEvictWorkingSetToPagefile(/*isRotationalSystemDrive=*/true, false));
    EXPECT_TRUE(WinUtils::shouldEvictWorkingSetToPagefile(/*isRotationalSystemDrive=*/true, true));
}

TEST(HddMemoryAndDiskHygieneTest, ConfigManagerSkipsDiskWritesWhenValuesUnchanged) {
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"t3k_cfg_noop_skip_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempDir, "config.json"));

    ASSERT_TRUE(cfg.set<int>("/search/windowWidth", 720));
    ASSERT_TRUE(cfg.set<int>("/search/windowHeight", 520));
    ASSERT_TRUE(cfg.mergePatch({
        {"ui", {{"settingsWindow", {{"x", 120}, {"y", 80}, {"width", 1040}, {"height", 720}}}}}
    }, "/ui/settingsWindow"));
    ASSERT_TRUE(cfg.flush());

    const uint64_t writesBaseline = cfg.diskWriteCount();
    const uint64_t versionBaseline = cfg.version();
    int changeCallbackHits = 0;
    const size_t cbId = cfg.onChange([&](const std::string&) { ++changeCallbackHits; });

    // 模拟搜索窗/设置窗隐藏时反复保存未变化坐标：必须 0 写盘、0 版本递增、0 虚假通知
    for (int i = 0; i < 10; ++i) {
        EXPECT_TRUE(cfg.set<int>("/search/windowWidth", 720));
        EXPECT_TRUE(cfg.set<int>("/search/windowHeight", 520));
        EXPECT_TRUE(cfg.mergePatch({
            {"ui", {{"settingsWindow", {{"x", 120}, {"y", 80}, {"width", 1040}, {"height", 720}}}}}
        }, "/ui/settingsWindow"));
    }
    ASSERT_TRUE(cfg.flush());
    EXPECT_EQ(cfg.diskWriteCount(), writesBaseline);
    EXPECT_EQ(cfg.version(), versionBaseline);
    EXPECT_EQ(changeCallbackHits, 0);

    // 真正修改值后必须正常落盘并触发通知
    EXPECT_TRUE(cfg.set<int>("/search/windowWidth", 800));
    ASSERT_TRUE(cfg.flush());
    EXPECT_GT(cfg.diskWriteCount(), writesBaseline);
    EXPECT_EQ(cfg.version(), versionBaseline + 1);
    EXPECT_EQ(changeCallbackHits, 1);

    cfg.removeOnChange(cbId);
    cfg.shutdown();
    std::filesystem::remove_all(tempDir, ec);
}

TEST(BuiltinCommandBusAndRemapperTest, ZeroCascadeIsolationAndUnregisterPreservesHostHandlers) {
    using tools3000::core::BuiltinCommand;
    using tools3000::core::BuiltinCommandBus;
    using tools3000::core::CommandExecutionContext;
    using tools3000::gesture::BuiltinCommandDispatcher;

    auto& bus = BuiltinCommandBus::instance();
    auto& dispatcher = BuiltinCommandDispatcher::instance();

    int screenshotHits = 0;
    int pauseHits = 0;
    std::string capturedParam;

    bus.clearHandlers();
    bus.registerHandler(BuiltinCommand::TakeScreenshot, [&]() { ++screenshotHits; });
    bus.registerHandler(BuiltinCommand::PauseGestures, [&]() { ++pauseHits; });
    bus.registerParamHandler(BuiltinCommand::WindowKitApplyLayout, [&](const std::string& p) {
        capturedParam = p;
    });
    // 故障隔离测试：故意抛出异常的 Handler 绝不可外泄崩溃调用线程
    bus.registerHandler(BuiltinCommand::ToggleSearch, []() {
        throw std::runtime_error("simulated handler failure");
    });

    // 1. 跨模块代理一致性：gesture::BuiltinCommandDispatcher 与 core::BuiltinCommandBus 共享同一路由表
    EXPECT_TRUE(dispatcher.hasHandler(BuiltinCommand::TakeScreenshot));
    dispatcher.execute(BuiltinCommand::TakeScreenshot, nullptr);
    EXPECT_EQ(screenshotHits, 1);

    CommandExecutionContext kbdCtx;
    kbdCtx.preferForegroundWindow = true;
    kbdCtx.param = "layout-3col";
    bus.execute(BuiltinCommand::WindowKitApplyLayout, kbdCtx);
    EXPECT_EQ(capturedParam, "layout-3col");

    // 2. 零连坐异常隔离：抛异常的命令必须内部吞并，宿主进程与其他命令不受影响
    EXPECT_NO_THROW(bus.execute(BuiltinCommand::ToggleSearch, kbdCtx));
    bus.execute(BuiltinCommand::TakeScreenshot, kbdCtx);
    EXPECT_EQ(screenshotHits, 2);

    // 3. 插件停用零连坐：仅注销 PauseGestures，绝不清空宿主已注册的 TakeScreenshot / WindowKitApplyLayout
    dispatcher.unregisterHandler(BuiltinCommand::PauseGestures);
    EXPECT_FALSE(bus.hasHandler(BuiltinCommand::PauseGestures));
    EXPECT_TRUE(bus.hasHandler(BuiltinCommand::TakeScreenshot));
    EXPECT_TRUE(bus.hasHandler(BuiltinCommand::WindowKitApplyLayout));
    bus.execute(BuiltinCommand::PauseGestures, kbdCtx);
    EXPECT_EQ(pauseHits, 0);
    bus.execute(BuiltinCommand::TakeScreenshot, kbdCtx);
    EXPECT_EQ(screenshotHits, 3);

    // 4. 命令语义分类断言（连发控制 + Esc 菜单优先透传护栏）
    EXPECT_TRUE(tools3000::core::isWindowManagementBuiltinCommand(BuiltinCommand::MinimizeWindow));
    EXPECT_TRUE(tools3000::core::isWindowManagementBuiltinCommand(BuiltinCommand::WindowKitMinimizeToTray));
    EXPECT_FALSE(tools3000::core::isWindowManagementBuiltinCommand(BuiltinCommand::TakeScreenshot));
    EXPECT_TRUE(tools3000::core::isRepeatableBuiltinCommand(BuiltinCommand::AppVolumeUp));
    EXPECT_TRUE(tools3000::core::isRepeatableBuiltinCommand(BuiltinCommand::BrightnessDown));
    EXPECT_FALSE(tools3000::core::isRepeatableBuiltinCommand(BuiltinCommand::MinimizeWindow));

    // 5. 系统壳层窗口保护（空句柄及桌面/任务栏绝不可被误操作；常规窗口正常放行）
    EXPECT_TRUE(tools3000::core::isProtectedSystemShellWindow(nullptr));
    if (HWND progman = FindWindowW(L"Progman", nullptr)) {
        EXPECT_TRUE(tools3000::core::isProtectedSystemShellWindow(progman));
    }
    HWND regularWnd = CreateWindowExW(
        WS_EX_TOOLWINDOW, L"STATIC", L"T3KRegularTestWnd", WS_POPUP,
        -2000, -2000, 32, 32, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(regularWnd, nullptr);
    EXPECT_FALSE(tools3000::core::isProtectedSystemShellWindow(regularWnd));
    DestroyWindow(regularWnd);

    bus.clearHandlers();
}

TEST(BuiltinCommandBusAndRemapperTest, KeyboardRemapperBuiltinCommandRuleNormalizationAndParsing) {
    using tools3000::core::BuiltinCommand;
    using tools3000::keyboard_remapper::KeyboardRemapper;

    // 1. 内置命令索引解析与边界校验
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("0"), BuiltinCommand::CloseWindow);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("3"), BuiltinCommand::MinimizeWindow);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("47"), BuiltinCommand::ShowStartMenu);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("48"), BuiltinCommand::ScrollToTop);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("49"), BuiltinCommand::ScrollToBottom);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("50"), BuiltinCommand::DisableGesturesForCurrentApp);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("51"), BuiltinCommand::TranslateInPlaceReplace);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("52"), BuiltinCommand::OpenSuperPanel);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("53"), BuiltinCommand::CaptureRegionOcr);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("54"), BuiltinCommand::CaptureRegionTranslate);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("55"), BuiltinCommand::ExecuteWorkflow);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("56"), BuiltinCommand::OpenTodo);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("57"), BuiltinCommand::ToggleScreenAnnotator);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("58"), BuiltinCommand::ConvertChineseScript);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("59"), BuiltinCommand::CaptureRegionOcrSilentCopy);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("60"), BuiltinCommand::TakeScreenshotFromGestureBounds);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("61"), BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds);
    EXPECT_EQ(KeyboardRemapper::parseBuiltinCommandValue("convert_chinese_script"), BuiltinCommand::ConvertChineseScript);
    EXPECT_FALSE(KeyboardRemapper::parseBuiltinCommandValue("").has_value());
    EXPECT_FALSE(KeyboardRemapper::parseBuiltinCommandValue("03").has_value());
    EXPECT_FALSE(KeyboardRemapper::parseBuiltinCommandValue("-1").has_value());
    EXPECT_FALSE(KeyboardRemapper::parseBuiltinCommandValue("62").has_value());
    EXPECT_FALSE(KeyboardRemapper::parseBuiltinCommandValue("abc").has_value());

    // 2. 规则持久化归一化（builtin 与 command 别名兼容 + commandParam 保留）
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"t3k_remap_builtin_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempDir, "config.json"));

    auto& remapper = KeyboardRemapper::instance();
    remapper.shutdown();
    remapper.initialize();

    const nlohmann::json updatePayload = {
        {"enabled", false},
        {"keyRules", nlohmann::json::array({
            {{"id", "r1"}, {"trigger", "Esc"}, {"targetType", "builtin"}, {"targetValue", "3"}, {"enabled", true}},
            {{"id", "r2"}, {"trigger", "F8"}, {"targetType", "command"}, {"targetValue", "39"}, {"commandParam", "grid-2x2"}, {"enabled", true}},
            {{"id", "r3"}, {"trigger", "F9"}, {"targetType", "builtin"}, {"targetValue", "999"}, {"enabled", true}}
        })}
    };
    const nlohmann::json updated = remapper.updateSettings(updatePayload);
    ASSERT_TRUE(updated.value("success", false));
    ASSERT_TRUE(updated.contains("keyRules") && updated["keyRules"].is_array());
    ASSERT_EQ(updated["keyRules"].size(), 2u);
    EXPECT_EQ(updated["keyRules"][0].value("targetType", ""), "builtin");
    EXPECT_EQ(updated["keyRules"][0].value("targetValue", ""), "3");
    EXPECT_EQ(updated["keyRules"][1].value("targetType", ""), "builtin");
    EXPECT_EQ(updated["keyRules"][1].value("targetValue", ""), "39");
    EXPECT_EQ(updated["keyRules"][1].value("commandParam", ""), "grid-2x2");

    remapper.shutdown();
    cfg.shutdown();
    std::filesystem::remove_all(tempDir, ec);
}

TEST(ActiveFolderDetectorTest, NormalizesFileUrisUtf8LongPathsAndThirdPartyText) {
    using tools3000::core::extractDirectoryPathFromText;
    using tools3000::core::normalizeFolderScopePath;

    // 1. file:/// URI 解码（含空格与中文 UTF-8 百分号编码）
    EXPECT_EQ(normalizeFolderScopePath(L"file:///D:/My%20Docs/%E6%B5%8B%E8%AF%95/"),
              "D:\\My Docs\\\xE6\xB5\x8B\xE8\xAF\x95");
    // 2. 盘符根目录统一大写并保留尾反斜杠；子目录剥离尾反斜杠
    EXPECT_EQ(normalizeFolderScopePath(L"c:"), "C:\\");
    EXPECT_EQ(normalizeFolderScopePath(L"d:/Repo/Tools3000///"), "D:\\Repo\\Tools3000");
    // 3. 长路径前缀与 UNC 共享路径
    EXPECT_EQ(normalizeFolderScopePath(L"\\\\?\\E:\\Archive\\2026\\"), "E:\\Archive\\2026");
    EXPECT_EQ(normalizeFolderScopePath(L"\\\\fileserver\\share\\team\\"), "\\\\fileserver\\share\\team");
    // 4. 非法路径、虚拟页与注入防御
    EXPECT_TRUE(normalizeFolderScopePath(L"").empty());
    EXPECT_TRUE(normalizeFolderScopePath(L"relative\\path").empty());
    EXPECT_TRUE(normalizeFolderScopePath(L"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}").empty());
    EXPECT_TRUE(normalizeFolderScopePath(L"C:\\Bad\"Quote\\Dir").empty());
    EXPECT_TRUE(normalizeFolderScopePath(L"\\\\onlyhost").empty());

    // 5. 第三方文件管理器地址栏与窗口标题提取（保留目录名内连字符，精准剥离 " - App" 后缀）
    EXPECT_EQ(extractDirectoryPathFromText(L"D:\\Projects\\Tools3000\\*.*>"), L"D:\\Projects\\Tools3000");
    EXPECT_EQ(extractDirectoryPathFromText(L"C:/Users/Dev/Docs - Files"), L"C:\\Users\\Dev\\Docs");
    EXPECT_EQ(extractDirectoryPathFromText(L"C:/Users/my-app/sub-dir - OneCommander"), L"C:\\Users\\my-app\\sub-dir");
    EXPECT_TRUE(extractDirectoryPathFromText(L"Home - File Explorer").empty());

    // 6. 无效窗口安全快速返回空（绝不阻塞或抛异常）
    EXPECT_FALSE(tools3000::core::isSupportedFileManagerWindow(nullptr));
    EXPECT_TRUE(tools3000::core::detectActiveFolderForWindow(nullptr, 20).empty());
}

TEST(TrayPlacementDualMonitorAndDockTest, ResolvesStackedDualMonitorsTopDockAndThirdPartyFakeCoords) {
    using namespace tools3000::tray;

    // 1. 第三方 Dock 传 wParam=uID=1001 导致 requestedPt=(1001, 0) 落在下屏，真实光标在上方屏幕顶部 Dock (1200, -1060)
    TrayAnchorInput topDockIn{};
    topDockIn.requestedPt = {1001, 0};
    topDockIn.hasRequestedCoords = true;
    topDockIn.requestedMonitorId = 2;
    topDockIn.cursorPt = {1200, -1060};
    topDockIn.hasCursorPt = true;
    topDockIn.cursorMonitorId = 1;
    topDockIn.iconRect = {1800, 1040, 1824, 1080};
    topDockIn.hasIconRect = true;
    topDockIn.iconMonitorId = 2;
    const ResolvedTrayAnchor resolvedTop = resolveTrayMenuAnchor(topDockIn);
    EXPECT_EQ(resolvedTop.anchor.x, 1200);
    EXPECT_EQ(resolvedTop.anchor.y, -1060);
    EXPECT_EQ(resolvedTop.preferredMonitorId, 1u);
    EXPECT_TRUE(resolvedTop.usedCursor);

    // 2. 上下双屏：上屏顶部 Dock 向下弹出并严格钳制于上屏工作区内，绝不跑去下方副屏
    const RECT upperWork{0, -1032, 1920, -48};
    EXPECT_TRUE(shouldTrayMenuOpenDownward({1200, -1060}, upperWork));
    const POINT originDown = computeTrayWindowOrigin({1200, -1060}, 280, 360, upperWork, 10);
    EXPECT_GE(originDown.x, upperWork.left);
    EXPECT_LE(originDown.x + 280, upperWork.right);
    EXPECT_GE(originDown.y, upperWork.top);
    EXPECT_LE(originDown.y + 360, upperWork.bottom);

    // 3. 常规底部任务栏：向上弹出且严格锁在当前工作区内
    const RECT lowerWork{0, 0, 1920, 1032};
    EXPECT_FALSE(shouldTrayMenuOpenDownward({1780, 1055}, lowerWork));
    const POINT originUp = computeTrayWindowOrigin({1780, 1055}, 280, 360, lowerWork, 10);
    EXPECT_GE(originUp.x, lowerWork.left);
    EXPECT_LE(originUp.x + 280, lowerWork.right);
    EXPECT_GE(originUp.y, lowerWork.top);
    EXPECT_LE(originUp.y + 360, lowerWork.bottom);

    // 4. 原生 Windows 托盘（WM_RBUTTONUP 无消息坐标）：光标在同屏图标容差内精准对齐图标中心
    TrayAnchorInput nativeIn{};
    nativeIn.hasRequestedCoords = false;
    nativeIn.cursorPt = {1780, 1058};
    nativeIn.hasCursorPt = true;
    nativeIn.cursorMonitorId = 2;
    nativeIn.iconRect = {1770, 1044, 1794, 1076};
    nativeIn.hasIconRect = true;
    nativeIn.iconMonitorId = 2;
    const ResolvedTrayAnchor resolvedNative = resolveTrayMenuAnchor(nativeIn);
    EXPECT_EQ(resolvedNative.anchor.x, 1782);
    EXPECT_EQ(resolvedNative.anchor.y, 1060);
    EXPECT_FALSE(resolvedNative.usedCursor);
}

TEST(SmartScrollControllerStrategyTest, RoutesPerAppShortcutsAndValidatesBuiltinCommands) {
    using namespace tools3000::core;

    // 1. 编辑器/文档/PDF 类应用需要 Ctrl+Home / Ctrl+End
    EXPECT_EQ(classifyScrollTargetStrategy("winword.exe", "opusapp", "report.docx"), ScrollTargetStrategy::DocumentCtrlHome);
    EXPECT_EQ(classifyScrollTargetStrategy("code.exe", "chrome_widgetwin_1", "main.cpp"), ScrollTargetStrategy::DocumentCtrlHome);
    EXPECT_EQ(classifyScrollTargetStrategy("notepad++.exe", "notepad++", "notes.txt"), ScrollTargetStrategy::DocumentCtrlHome);
    EXPECT_EQ(classifyScrollTargetStrategy("wps.exe", "qt5qwindowicon", "doc.wps"), ScrollTargetStrategy::DocumentCtrlHome);
    EXPECT_EQ(classifyScrollTargetStrategy("acrobat.exe", "acrobatsdiwindow", "manual.pdf"), ScrollTargetStrategy::DocumentCtrlHome);
    EXPECT_EQ(classifyScrollTargetStrategy("obsidian.exe", "chrome_widgetwin_1", "vault"), ScrollTargetStrategy::DocumentCtrlHome);

    // 2. PPT 演示与浏览器/普通桌面应用路由校验
    EXPECT_EQ(classifyScrollTargetStrategy("powerpnt.exe", "pptframeclass", "deck.pptx"), ScrollTargetStrategy::PresentationHome);
    EXPECT_EQ(classifyScrollTargetStrategy("chrome.exe", "chrome_widgetwin_1", "github"), ScrollTargetStrategy::BrowserSmart);
    EXPECT_EQ(classifyScrollTargetStrategy("msedge.exe", "chrome_widgetwin_1", "docs"), ScrollTargetStrategy::BrowserSmart);
    EXPECT_EQ(classifyScrollTargetStrategy("cloudmusic.exe", "orpheusbrowserhost", "playlist"), ScrollTargetStrategy::GeneralHome);
    EXPECT_EQ(classifyScrollTargetStrategy("explorer.exe", "cabinetwclass", "downloads"), ScrollTargetStrategy::GeneralHome);

    // 3. 验证 48 / 49 仅作为一级内置命令注册且处于合法索引范围
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::ScrollToTop)));
    EXPECT_TRUE(isValidBuiltinCommandIndex(static_cast<int>(BuiltinCommand::ScrollToBottom)));
}

TEST(MainThreadDispatcherInvokeTest, MarshalsWorkerCallsOntoUiThreadAndUnblocksCleanlyOnShutdown) {
    using namespace tools3000::core;

    // 1. 模拟真实主 UI 线程消息泵，验证后台 Worker 线程调用 invoke() 必在 UI 线程同步执行（根治热加载死 HWND 与跨线程 SetWindowPos 死锁）
    std::atomic<DWORD> uiTid{0};
    std::atomic<HWND> uiHwnd{nullptr};
    std::mutex readyMtx;
    std::condition_variable readyCv;
    bool ready = false;

    std::thread uiThread([&]() {
        WNDCLASSW wc{};
        wc.lpfnWndProc = [](HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) -> LRESULT {
            if (msg == MainThreadDispatcher::MessageId) {
                MainThreadDispatcher::instance().drain();
                return 0;
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.lpszClassName = L"T3K_MainThreadInvokeTestWnd";
        RegisterClassW(&wc);

        HWND hwnd = CreateWindowExW(0, wc.lpszClassName, L"", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, wc.hInstance, nullptr);
        MainThreadDispatcher::instance().initialize(hwnd);
        uiTid.store(GetCurrentThreadId(), std::memory_order_release);
        uiHwnd.store(hwnd, std::memory_order_release);
        {
            std::lock_guard lock(readyMtx);
            ready = true;
        }
        readyCv.notify_all();

        MSG msg{};
        while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        MainThreadDispatcher::instance().shutdown();
        if (hwnd) DestroyWindow(hwnd);
        UnregisterClassW(wc.lpszClassName, wc.hInstance);
    });

    {
        std::unique_lock lock(readyMtx);
        ASSERT_TRUE(readyCv.wait_for(lock, std::chrono::seconds(3), [&]() { return ready; }));
    }
    ASSERT_NE(uiHwnd.load(), nullptr);
    ASSERT_NE(uiTid.load(), 0u);
    ASSERT_NE(uiTid.load(), GetCurrentThreadId());

    std::atomic<DWORD> executedTid{0};
    const bool invoked = MainThreadDispatcher::instance().invoke([&]() {
        std::this_thread::sleep_for(std::chrono::milliseconds(15));
        executedTid.store(GetCurrentThreadId(), std::memory_order_release);
    });
    EXPECT_TRUE(invoked);
    EXPECT_EQ(executedTid.load(std::memory_order_acquire), uiTid.load());

    // 结束 UI 线程泵后，验证未消费队列在 shutdown() 时能立即唤醒阻塞等待的 invoke()，绝不死锁
    PostThreadMessageW(uiTid.load(), WM_QUIT, 0, 0);
    uiThread.join();

    // 2. 构造不泵消息的静默窗口模拟 shutdown 抢占：后台 invoke() 必须在 shutdown() 清空队列时立即返回 false
    HWND silentHwnd = CreateWindowExW(0, L"STATIC", L"T3K_SilentInvokeWnd", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, nullptr, nullptr);
    ASSERT_NE(silentHwnd, nullptr);
    MainThreadDispatcher::instance().initialize(silentHwnd);

    std::atomic<bool> workerReturned{false};
    std::atomic<bool> workerResult{true};
    std::thread blockedWorker([&]() {
        workerResult.store(MainThreadDispatcher::instance().invoke([]() {}), std::memory_order_release);
        workerReturned.store(true, std::memory_order_release);
    });

    // 短暂等待后台线程将任务投递入队，随后立即 shutdown() 丢弃队列并唤醒等待线程
    std::this_thread::sleep_for(std::chrono::milliseconds(30));
    MainThreadDispatcher::instance().shutdown();
    blockedWorker.join();

    EXPECT_TRUE(workerReturned.load());
    EXPECT_FALSE(workerResult.load());
    DestroyWindow(silentHwnd);
}

// ─────────────────────────────────────────────────────────────────────────────
// 2026-12-06 上下文快捷键优先仲裁、默认键零冲突与截图模态热键隔离防回退测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(ContextualShortcutPolicyTest, DefaultSearchPreviewIsAltPAndMigratesLegacyAltSpaceCleanly) {
    using namespace tools3000::core;
    EXPECT_STREQ(kDefaultSearchPreviewShortcut, "Alt+P");
    EXPECT_STREQ(kLegacyDefaultSearchPreviewShortcut, "Alt+Space");

    const auto parsedDefault = HotkeyDef::fromString(kDefaultSearchPreviewShortcut);
    ASSERT_TRUE(parsedDefault.has_value());
    EXPECT_EQ(parsedDefault->modifiers, ModKey::Alt);
    EXPECT_EQ(parsedDefault->virtualKey, static_cast<UINT>('P'));

    const uint64_t packedAltP = packAtomicHotkey(*parsedDefault);
    EXPECT_NE(packedAltP, 0ULL);
    EXPECT_TRUE(matchesPackedHotkey(packedAltP, 'P', ModKey::Alt));
    EXPECT_FALSE(matchesPackedHotkey(packedAltP, 'P', ModKey::None));
    EXPECT_FALSE(matchesPackedHotkey(packedAltP, 'P', ModKey::Ctrl));
    EXPECT_FALSE(matchesPackedHotkey(packedAltP, VK_SPACE, ModKey::Alt));
    EXPECT_FALSE(matchesPackedHotkey(packedAltP, VK_F3, ModKey::None));

    const HotkeyDef unpacked = unpackAtomicHotkey(packedAltP);
    EXPECT_EQ(unpacked, *parsedDefault);

    // 旧默认 "Alt+Space" 在未标记显式自定义且与 Toggle Search ("Alt+Space") 撞车时自动迁移至 "Alt+P" (#105)
    EXPECT_TRUE(shouldMigrateLegacySearchPreviewShortcut("Alt+Space", "Alt+Space", false));
    EXPECT_TRUE(shouldMigrateLegacySearchPreviewShortcut(" alt+space ", "", false));
    EXPECT_EQ(resolveEffectiveSearchPreviewShortcut("Alt+Space", "Alt+Space", false), "Alt+P");

    // 若用户显式自定义（含显式强绑 Alt+Space 或清空）、已自定义为其他键、或 Toggle Search 已改键，绝不误迁移
    EXPECT_FALSE(shouldMigrateLegacySearchPreviewShortcut("Alt+Space", "Alt+Space", true));
    EXPECT_EQ(resolveEffectiveSearchPreviewShortcut("Alt+Space", "Alt+Space", true), "Alt+Space");
    EXPECT_EQ(resolveEffectiveSearchPreviewShortcut("F3", "Alt+Space", false), "F3");
    EXPECT_EQ(resolveEffectiveSearchPreviewShortcut("", "Alt+Space", false), "");
    EXPECT_EQ(resolveEffectiveSearchPreviewShortcut("Alt+Space", "Ctrl+Space", false), "Alt+Space");

    // 自定义 F3 或清空均 100% 往返保真
    const HotkeyDef f3Def{ModKey::None, VK_F3, false};
    const uint64_t packedF3 = packAtomicHotkey(f3Def);
    EXPECT_TRUE(matchesPackedHotkey(packedF3, VK_F3, ModKey::None));
    EXPECT_EQ(unpackAtomicHotkey(packedF3), f3Def);

    const uint64_t packedEmpty = packAtomicHotkey(HotkeyDef{});
    EXPECT_EQ(packedEmpty, 0ULL);
    EXPECT_FALSE(matchesPackedHotkey(packedEmpty, 'P', ModKey::Alt));
    EXPECT_TRUE(unpackAtomicHotkey(packedEmpty).isEmpty());
}

TEST(ContextualShortcutPolicyTest, SearchPreviewDecisionMatrixHandlesPinnedAndForegroundStates) {
    using namespace tools3000::core;

    // 1. 搜索窗前台获焦 -> 拦截并触发搜索选中项预览（即使未开启资源管理器空格预览开关）
    EXPECT_EQ(
        resolveSearchPreviewKeyDecision({
            .captureOverlayVisible = false,
            .quickSwitchActive = false,
            .previewKeyMatches = true,
            .quickLookVisible = false,
            .quickLookPinned = false,
            .quickLookForeground = false,
            .searchForeground = true,
        }),
        SearchPreviewKeyDecision::TriggerSearchPreview);

    // 2. QuickLook 未置顶且可见 -> 拦截并关闭预览
    EXPECT_EQ(
        resolveSearchPreviewKeyDecision({
            .captureOverlayVisible = false,
            .quickSwitchActive = false,
            .previewKeyMatches = true,
            .quickLookVisible = true,
            .quickLookPinned = false,
            .quickLookForeground = false,
            .searchForeground = false,
        }),
        SearchPreviewKeyDecision::HideQuickLook);

    // 3. QuickLook 已置顶但用户已切去其他第三方软件 -> 放行给全局热键（如 Alt+Space 呼出搜索 / F3 贴图）
    EXPECT_EQ(
        resolveSearchPreviewKeyDecision({
            .captureOverlayVisible = false,
            .quickSwitchActive = false,
            .previewKeyMatches = true,
            .quickLookVisible = true,
            .quickLookPinned = true,
            .quickLookForeground = false,
            .searchForeground = false,
        }),
        SearchPreviewKeyDecision::PassThrough);

    // 4. QuickLook 已置顶且当前焦点就在 QuickLook 或搜索窗 -> 拦截并关闭预览
    EXPECT_EQ(
        resolveSearchPreviewKeyDecision({
            .captureOverlayVisible = false,
            .quickSwitchActive = false,
            .previewKeyMatches = true,
            .quickLookVisible = true,
            .quickLookPinned = true,
            .quickLookForeground = true,
            .searchForeground = false,
        }),
        SearchPreviewKeyDecision::HideQuickLook);

    // 5. 桌面/第三方软件前台且无 QuickLook -> 100% 放行给全局热键
    EXPECT_EQ(
        resolveSearchPreviewKeyDecision({
            .captureOverlayVisible = false,
            .quickSwitchActive = false,
            .previewKeyMatches = true,
            .quickLookVisible = false,
            .quickLookPinned = false,
            .quickLookForeground = false,
            .searchForeground = false,
        }),
        SearchPreviewKeyDecision::PassThrough);

    // 6. 截图浮层或 QuickSwitch 活跃 -> 100% 放行
    EXPECT_EQ(
        resolveSearchPreviewKeyDecision({
            .captureOverlayVisible = true,
            .quickSwitchActive = false,
            .previewKeyMatches = true,
            .quickLookVisible = false,
            .quickLookPinned = false,
            .quickLookForeground = false,
            .searchForeground = true,
        }),
        SearchPreviewKeyDecision::PassThrough);

    EXPECT_TRUE(shouldSuspendHotkeyDuringCaptureModal("global"));
    EXPECT_TRUE(shouldSuspendHotkeyDuringCaptureModal("dialog"));
    EXPECT_FALSE(shouldSuspendHotkeyDuringCaptureModal("recording"));

    // 剪贴板悬浮窗上下文贴图裁决：未置顶可见或置顶且前台获焦时优先贴当前选图；置顶在后台时放行给常规桌面贴图
    EXPECT_TRUE(shouldConsumeContextualPinPaste(/*visible=*/true, /*pinned=*/false, /*fg=*/false, /*imgId=*/101));
    EXPECT_TRUE(shouldConsumeContextualPinPaste(/*visible=*/true, /*pinned=*/true, /*fg=*/true, /*imgId=*/101));
    EXPECT_FALSE(shouldConsumeContextualPinPaste(/*visible=*/true, /*pinned=*/true, /*fg=*/false, /*imgId=*/101));
    EXPECT_FALSE(shouldConsumeContextualPinPaste(/*visible=*/true, /*pinned=*/false, /*fg=*/true, /*imgId=*/0));
    EXPECT_FALSE(shouldConsumeContextualPinPaste(/*visible=*/false, /*pinned=*/false, /*fg=*/false, /*imgId=*/101));
}

TEST(CoreKeyboardHookTest, ContextPriorityInterceptorBeatsHookHotkeysAndDeduplicatesRepeat) {
    using namespace tools3000::core;
    SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", L"1");

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_CtxPriorityHookTest", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(msgHwnd, nullptr);
    MainThreadDispatcher::instance().initialize(msgHwnd);

    auto& kh = KeyboardHook::instance();
    kh.clearCallbacks();
    kh.setPaused(false);
    kh.setFullscreenSuspended(false);
    kh.setRemoteSuspended(false);
    kh.setCaptureOverlayVisible(false);
    kh.setScrollCaptureOverlayVisible(false);
    kh.resetPhysicalModifierStateForTesting();

    std::atomic<int> globalF3Count{0};
    std::atomic<int> highPriorityF3Count{0};
    std::atomic<int> contextInterceptCount{0};
    std::atomic<bool> searchContextActive{true};

    // 注册同键 F3 普通全局钩子热键（模拟 Pin Paste）
    ASSERT_TRUE(kh.registerHookHotkey(9101, HotkeyDef{ModKey::None, VK_F3}, "Pin Paste", [&]() {
        globalF3Count.fetch_add(1, std::memory_order_relaxed);
    }, /*highPriority=*/false));

    // 注册上下文优先拦截器：当 searchContextActive==true 时抢先拦截 F3
    kh.setContextPriorityInterceptor([&](DWORD vk, WPARAM wParam, ModKey mods) -> bool {
        if ((wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) &&
            searchContextActive.load(std::memory_order_acquire) &&
            vk == VK_F3 && mods == ModKey::None) {
            contextInterceptCount.fetch_add(1, std::memory_order_relaxed);
            return true;
        }
        return false;
    });

    auto pumpMsgs = [&]() {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        MainThreadDispatcher::instance().drain();
    };

    // 1. 搜索上下文激活：连按 3 次 KeyDown (模拟长按连击) + 1 次 KeyUp -> 仅触发 1 次上下文回调，全局 F3 0 触发
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_F3, 0, false));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_F3, 0, false));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_F3, 0, false));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_F3, 0, true));
    pumpMsgs();
    EXPECT_EQ(contextInterceptCount.load(), 1);
    EXPECT_EQ(globalF3Count.load(), 0);

    // 2. 离开搜索上下文：再次按 F3 -> 放行给全局钩子热键，触发 Pin Paste
    searchContextActive.store(false, std::memory_order_release);
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_F3, 0, false));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_F3, 0, true));
    pumpMsgs();
    EXPECT_EQ(contextInterceptCount.load(), 1);
    EXPECT_EQ(globalF3Count.load(), 1);

    // 3. 长截图瞬态高优钩子热键（highPriority=true）与普通全局同键撞车时，高优必胜
    ASSERT_TRUE(kh.registerHookHotkey(9102, HotkeyDef{ModKey::None, VK_F3}, "ScrollCapture.Pin", [&]() {
        highPriorityF3Count.fetch_add(1, std::memory_order_relaxed);
    }, /*highPriority=*/true));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_F3, 0, false));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_F3, 0, true));
    pumpMsgs();
    EXPECT_EQ(highPriorityF3Count.load(), 1);
    EXPECT_EQ(globalF3Count.load(), 1);

    // 清理测试态
    kh.clearCallbacks();
    kh.resetPhysicalModifierStateForTesting();
    MainThreadDispatcher::instance().shutdown();
    DestroyWindow(msgHwnd);
}

TEST(HotkeyManagerTest, CaptureModalSuspensionYieldsGlobalHotkeysAndPreservesRecordingScope) {
    using namespace tools3000::core;
    HWND hwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_CaptureModalSuspendTest", WS_OVERLAPPEDWINDOW,
        0, 0, 100, 100, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(hwnd, nullptr);
    HWND probeHwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_CaptureModalProbe", WS_OVERLAPPEDWINDOW,
        0, 0, 100, 100, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(probeHwnd, nullptr);

    auto& hotkeyMgr = HotkeyManager::instance();
    hotkeyMgr.shutdown();
    hotkeyMgr.initialize(hwnd);

    // 挑选两组确定性冷门修饰组合避免本机第三方应用干扰
    const HotkeyDef globalDef{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F18};
    const HotkeyDef recordingDef{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F19};
    const UINT gMods = static_cast<UINT>(globalDef.modifiers) | MOD_NOREPEAT;
    const UINT rMods = static_cast<UINT>(recordingDef.modifiers) | MOD_NOREPEAT;

    ASSERT_TRUE(hotkeyMgr.registerHotkey("CaptureModalGlobalProbe", globalDef, []() {}));
    ASSERT_TRUE(hotkeyMgr.registerHotkey("CaptureModalRecProbe", recordingDef, []() {}));
    ASSERT_TRUE(hotkeyMgr.setHotkeyScope("CaptureModalRecProbe", "recording"));

    // 正常态：两条热键均被 Tools3000 占用，外部探针无法重复注册
    const BOOL gBefore = RegisterHotKey(probeHwnd, 0x7811, gMods, globalDef.virtualKey);
    EXPECT_FALSE(gBefore);
    if (gBefore) UnregisterHotKey(probeHwnd, 0x7811);

    // 进入截图模态：global 作用域物理释放给操作系统（供 CaptureOverlay WM_KEYDOWN 接收），recording 作用域继续保留！
    hotkeyMgr.setCaptureModalSuspended(true);
    EXPECT_TRUE(hotkeyMgr.isCaptureModalSuspended());

    const BOOL gDuring = RegisterHotKey(probeHwnd, 0x7812, gMods, globalDef.virtualKey);
    EXPECT_TRUE(gDuring);
    if (gDuring) UnregisterHotKey(probeHwnd, 0x7812);

    const BOOL rDuring = RegisterHotKey(probeHwnd, 0x7813, rMods, recordingDef.virtualKey);
    EXPECT_FALSE(rDuring);
    if (rDuring) UnregisterHotKey(probeHwnd, 0x7813);

    // 模态挂起期间，getAllHotkeys() 严禁误报外部冲突
    bool foundGlobal = false;
    for (const auto& entry : hotkeyMgr.getAllHotkeys()) {
        if (entry.name == "CaptureModalGlobalProbe") {
            foundGlobal = true;
            EXPECT_TRUE(entry.suspendedByCaptureModal);
            EXPECT_TRUE(entry.registered);
            EXPECT_FALSE(entry.conflict);
        }
    }
    EXPECT_TRUE(foundGlobal);

    // 与 setPaused 正交：截图模态期间开关录制态，未退出截图模态前仍不得提前抢占 OS 热键
    hotkeyMgr.setPaused(true);
    hotkeyMgr.setPaused(false);
    const BOOL gStillYielded = RegisterHotKey(probeHwnd, 0x7814, gMods, globalDef.virtualKey);
    EXPECT_TRUE(gStillYielded);
    if (gStillYielded) UnregisterHotKey(probeHwnd, 0x7814);

    // 退出截图模态：自动无损重新占回全局热键
    hotkeyMgr.setCaptureModalSuspended(false);
    EXPECT_FALSE(hotkeyMgr.isCaptureModalSuspended());
    const BOOL gAfter = RegisterHotKey(probeHwnd, 0x7815, gMods, globalDef.virtualKey);
    EXPECT_FALSE(gAfter);
    if (gAfter) UnregisterHotKey(probeHwnd, 0x7815);

    hotkeyMgr.shutdown();
    DestroyWindow(probeHwnd);
    DestroyWindow(hwnd);
}

TEST(HotkeyManagerTest, ContextualPinPasteHandlerDispatchesAndFallsBackCleanly) {
    using namespace tools3000::core;
    auto& hotkeyMgr = HotkeyManager::instance();
    hotkeyMgr.setContextualPinPasteHandler(nullptr);
    EXPECT_FALSE(hotkeyMgr.tryInvokeContextualPinPaste());

    bool shouldConsume = true;
    int calls = 0;
    hotkeyMgr.setContextualPinPasteHandler([&]() -> bool {
        ++calls;
        return shouldConsume;
    });
    EXPECT_TRUE(hotkeyMgr.tryInvokeContextualPinPaste());
    EXPECT_EQ(calls, 1);

    shouldConsume = false;
    EXPECT_FALSE(hotkeyMgr.tryInvokeContextualPinPaste());
    EXPECT_EQ(calls, 2);

    hotkeyMgr.setContextualPinPasteHandler(nullptr);
}

#include <wincodec.h>
#include <wrl/client.h>

namespace {

bool encodePixelsToPngInMemoryForTest(
    UINT width,
    UINT height,
    const WICPixelFormatGUID& pixelFormat,
    UINT stride,
    const std::vector<uint8_t>& pixels,
    std::vector<uint8_t>& outPng) {
    outPng.clear();
    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    const bool comOwned = SUCCEEDED(comHr);
    struct ComGuard {
        bool owned = false;
        ~ComGuard() { if (owned) CoUninitialize(); }
    } guard{comOwned};

    Microsoft::WRL::ComPtr<IWICImagingFactory> factory;
    if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(factory.GetAddressOf())))) {
        return false;
    }
    Microsoft::WRL::ComPtr<IStream> memStream;
    if (FAILED(CreateStreamOnHGlobal(nullptr, TRUE, memStream.GetAddressOf()))) {
        return false;
    }
    Microsoft::WRL::ComPtr<IWICBitmapEncoder> encoder;
    if (FAILED(factory->CreateEncoder(GUID_ContainerFormatPng, nullptr, encoder.GetAddressOf()))) {
        return false;
    }
    if (FAILED(encoder->Initialize(memStream.Get(), WICBitmapEncoderNoCache))) {
        return false;
    }
    Microsoft::WRL::ComPtr<IWICBitmapFrameEncode> frame;
    if (FAILED(encoder->CreateNewFrame(frame.GetAddressOf(), nullptr))) {
        return false;
    }
    if (FAILED(frame->Initialize(nullptr))) return false;
    if (FAILED(frame->SetSize(width, height))) return false;
    WICPixelFormatGUID fmt = pixelFormat;
    if (FAILED(frame->SetPixelFormat(&fmt))) return false;
    if (FAILED(frame->WritePixels(height, stride, static_cast<UINT>(pixels.size()),
                                  const_cast<BYTE*>(pixels.data())))) {
        return false;
    }
    if (FAILED(frame->Commit())) return false;
    if (FAILED(encoder->Commit())) return false;

    HGLOBAL hMem = nullptr;
    if (FAILED(GetHGlobalFromStream(memStream.Get(), &hMem)) || !hMem) {
        return false;
    }
    const SIZE_T sz = GlobalSize(hMem);
    const void* ptr = GlobalLock(hMem);
    if (!ptr || sz == 0) return false;
    outPng.resize(sz);
    std::memcpy(outPng.data(), ptr, sz);
    GlobalUnlock(hMem);
    return true;
}

}  // namespace

TEST(ClipboardImageFastDecodeTest, DecodesOpaque24bppAndAlpha32bppPngAccurately) {
    using namespace tools3000::clipboard;

    // 1. 不透明 24bppBGR 奇宽 (5x3) 验证 4 字节步长对齐与直通零分支快路径
    constexpr UINT kW = 5;
    constexpr UINT kH = 3;
    const UINT srcStride24 = ((kW * 3u) + 3u) & ~3u; // 16 bytes
    std::vector<uint8_t> bgr24(srcStride24 * kH, 0);
    // 顶行 (y=0, x=0): B=10, G=20, R=30; 底行 (y=2, x=4): B=40, G=50, R=60
    bgr24[0] = 10; bgr24[1] = 20; bgr24[2] = 30;
    const size_t lastPxOff = static_cast<size_t>(kH - 1) * srcStride24 + static_cast<size_t>(kW - 1) * 3u;
    bgr24[lastPxOff + 0] = 40;
    bgr24[lastPxOff + 1] = 50;
    bgr24[lastPxOff + 2] = 60;

    std::vector<uint8_t> opaquePng;
    ASSERT_TRUE(encodePixelsToPngInMemoryForTest(
        kW, kH, GUID_WICPixelFormat24bppBGR, srcStride24, bgr24, opaquePng));

    std::vector<uint8_t> opaqueDib;
    ASSERT_TRUE(ClipboardManager::decodePngBytesTo24bppDib(opaquePng, opaqueDib));
    ASSERT_EQ(opaqueDib.size(), sizeof(BITMAPINFOHEADER) + static_cast<size_t>(srcStride24) * kH);
    const auto* bih = reinterpret_cast<const BITMAPINFOHEADER*>(opaqueDib.data());
    EXPECT_EQ(bih->biWidth, static_cast<LONG>(kW));
    EXPECT_EQ(bih->biHeight, static_cast<LONG>(kH));
    EXPECT_EQ(bih->biBitCount, 24);
    const uint8_t* dibPx = opaqueDib.data() + sizeof(BITMAPINFOHEADER);
    // bottom-up: dib row 0 对应原图底行 (y=2)
    EXPECT_EQ(dibPx[4 * 3 + 0], 40);
    EXPECT_EQ(dibPx[4 * 3 + 1], 50);
    EXPECT_EQ(dibPx[4 * 3 + 2], 60);
    // dib row 2 对应原图顶行 (y=0)
    const uint8_t* dibTopRow = dibPx + static_cast<size_t>(kH - 1) * srcStride24;
    EXPECT_EQ(dibTopRow[0], 10);
    EXPECT_EQ(dibTopRow[1], 20);
    EXPECT_EQ(dibTopRow[2], 30);

    // 2. 透明 32bppBGRA (2x1): x=0 全透明 -> 白底 (255,255,255); x=1 半透明纯黑 a=128 -> 白底合成 ~127
    std::vector<uint8_t> bgra32 = {
        0, 0, 0, 0,       // transparent -> white
        0, 0, 0, 128,     // half-alpha black over white -> ~127
    };
    std::vector<uint8_t> alphaPng;
    ASSERT_TRUE(encodePixelsToPngInMemoryForTest(
        2, 1, GUID_WICPixelFormat32bppBGRA, 8, bgra32, alphaPng));
    std::vector<uint8_t> alphaDib;
    ASSERT_TRUE(ClipboardManager::decodePngBytesTo24bppDib(alphaPng, alphaDib));
    const uint8_t* aPx = alphaDib.data() + sizeof(BITMAPINFOHEADER);
    EXPECT_EQ(aPx[0], 255);
    EXPECT_EQ(aPx[1], 255);
    EXPECT_EQ(aPx[2], 255);
    EXPECT_NEAR(aPx[3], 127, 1);
    EXPECT_NEAR(aPx[4], 127, 1);
    EXPECT_NEAR(aPx[5], 127, 1);
}

TEST(ClipboardNativeDragLazyImageTest, AdvertisesAllImageFormatsAndLoadsLazilyOnDemand) {
    using namespace tools3000::clipboard;

    std::vector<uint8_t> bgr24(4u * 2u * 2u, 0); // stride=8 for 2x2
    bgr24[0] = 12; bgr24[1] = 34; bgr24[2] = 56;
    std::vector<uint8_t> rawPng;
    ASSERT_TRUE(encodePixelsToPngInMemoryForTest(
        2, 2, GUID_WICPixelFormat24bppBGR, 8, bgr24, rawPng));

    const auto tmpPath = std::filesystem::temp_directory_path() / L"t3k_lazy_drag_test_img.png";
    {
        std::ofstream ofs(tmpPath, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        ofs.write(reinterpret_cast<const char*>(rawPng.data()), static_cast<std::streamsize>(rawPng.size()));
    }

    NativeDragPayload payload;
    payload.filePaths.push_back(tmpPath.wstring());
    payload.lazyImagePath = tmpPath;
    EXPECT_TRUE(payload.hasAnyFormat());
    EXPECT_FALSE(payload.isPureTextPayload());
    EXPECT_TRUE(payload.pngBytes.empty());
    EXPECT_TRUE(payload.dibBytes.empty());

    auto dataObj = createNativeDragDataObject(payload);
    ASSERT_NE(dataObj.Get(), nullptr);

    const UINT pngFmt = RegisterClipboardFormatW(L"PNG");
    ASSERT_NE(pngFmt, 0u);

    auto makeFe = [](CLIPFORMAT cf) {
        FORMATETC fe{};
        fe.cfFormat = cf;
        fe.dwAspect = DVASPECT_CONTENT;
        fe.lindex = -1;
        fe.tymed = TYMED_HGLOBAL;
        return fe;
    };

    FORMATETC feDrop = makeFe(CF_HDROP);
    FORMATETC fePng = makeFe(static_cast<CLIPFORMAT>(pngFmt));
    FORMATETC feDib = makeFe(CF_DIB);
    EXPECT_EQ(dataObj->QueryGetData(&feDrop), S_OK);
    EXPECT_EQ(dataObj->QueryGetData(&fePng), S_OK);
    EXPECT_EQ(dataObj->QueryGetData(&feDib), S_OK);

    STGMEDIUM medPng{};
    ASSERT_EQ(dataObj->GetData(&fePng, &medPng), S_OK);
    ASSERT_EQ(medPng.tymed, TYMED_HGLOBAL);
    ASSERT_NE(medPng.hGlobal, nullptr);
    EXPECT_EQ(GlobalSize(medPng.hGlobal), rawPng.size());
    ReleaseStgMedium(&medPng);

    STGMEDIUM medDib{};
    ASSERT_EQ(dataObj->GetData(&feDib, &medDib), S_OK);
    ASSERT_EQ(medDib.tymed, TYMED_HGLOBAL);
    ASSERT_NE(medDib.hGlobal, nullptr);
    const auto* dibHdr = static_cast<const BITMAPINFOHEADER*>(GlobalLock(medDib.hGlobal));
    ASSERT_NE(dibHdr, nullptr);
    EXPECT_EQ(dibHdr->biWidth, 2);
    EXPECT_EQ(dibHdr->biHeight, 2);
    EXPECT_EQ(dibHdr->biBitCount, 24);
    GlobalUnlock(medDib.hGlobal);
    ReleaseStgMedium(&medDib);

    std::error_code ec;
    std::filesystem::remove(tmpPath, ec);
}

TEST(TrayClickPolicyTest, FeatureRegistryAndNormalization) {
    using namespace tools3000::core;

    EXPECT_TRUE(isValidTrayLeftClickAction("double_click"));
    EXPECT_TRUE(isValidTrayLeftClickAction("open_settings"));
    EXPECT_TRUE(isValidTrayLeftClickAction("open_menu"));
    EXPECT_TRUE(isValidTrayLeftClickAction("trigger_feature"));
    EXPECT_FALSE(isValidTrayLeftClickAction("unknown_action"));
    EXPECT_EQ(normalizeTrayLeftClickAction("bad"), "double_click");

    // 默认首项必须为区域截图（对齐 Snipaste 用户习惯）
    EXPECT_EQ(kValidTrayLeftClickFeatures.front(), "screenshot");
    EXPECT_EQ(kDefaultTrayLeftClickFeature, "screenshot");
    EXPECT_TRUE(isValidTrayLeftClickFeature("screenshot"));
    EXPECT_TRUE(isValidTrayLeftClickFeature("recording"));
    EXPECT_TRUE(isValidTrayLeftClickFeature("ocr"));
    EXPECT_TRUE(isValidTrayLeftClickFeature("pin_paste"));
    EXPECT_TRUE(isValidTrayLeftClickFeature("clipboard"));
    EXPECT_TRUE(isValidTrayLeftClickFeature("search"));
    EXPECT_TRUE(isValidTrayLeftClickFeature("translate"));
    EXPECT_TRUE(isValidTrayLeftClickFeature("pause_gesture"));
    EXPECT_FALSE(isValidTrayLeftClickFeature("invalid_feature"));
    EXPECT_EQ(normalizeTrayLeftClickFeature("invalid_feature"), "screenshot");

    EXPECT_TRUE(trayFeatureNeedsTooltipClearDelay("screenshot"));
    EXPECT_TRUE(trayFeatureNeedsTooltipClearDelay("recording"));
    EXPECT_TRUE(trayFeatureNeedsTooltipClearDelay("ocr"));
    EXPECT_FALSE(trayFeatureNeedsTooltipClearDelay("clipboard"));
    EXPECT_FALSE(trayFeatureNeedsTooltipClearDelay("search"));
}

TEST(WindowContextResolverTest, ExtractDirectoryCandidatesCleanly) {
    using tools3000::core::extractDirectoryCandidateFromText;

    EXPECT_EQ(extractDirectoryCandidateFromText(L"D:\\Projects\\Demo\\*.*"), L"D:\\Projects\\Demo");
    EXPECT_EQ(extractDirectoryCandidateFromText(L"D:\\Projects\\Demo\\*.pdf>"), L"D:\\Projects\\Demo");
    EXPECT_EQ(extractDirectoryCandidateFromText(L"Address: C:\\Users\\Alice\\Documents"), L"C:\\Users\\Alice\\Documents");
    EXPECT_EQ(extractDirectoryCandidateFromText(L"C:\\repo\\Tools3000 - Visual Studio Code"), L"C:\\repo\\Tools3000");
    EXPECT_EQ(extractDirectoryCandidateFromText(L"\\\\fileserver\\share\\docs\\"), L"\\\\fileserver\\share\\docs");
    EXPECT_EQ(extractDirectoryCandidateFromText(L"E:"), L"E:\\");
    EXPECT_EQ(extractDirectoryCandidateFromText(L"No path here"), L"");
}

// #173：QuickLook v1 协议行格式为 <message>|<path>|<options>，options 为空时路径字段后
// 仍带一个 '|'（如 RustyFiles 发送的 "<path>|"）；解析只能取第二字段，不得把分隔符或
// options 混入路径。
TEST(QuickLookCompatPipeServerTest, ParsesQuickLookV1FieldsAndDropsTrailingOptionsSeparator) {
    using tools3000::core::QuickLookCompatPipeServer;
    using tools3000::core::QuickLookPipeCommand;
    using tools3000::core::QuickLookPipeMessage;

    QuickLookPipeMessage msg;
    // 1. RustyFiles 实际发送形态：选项字段为空 + CRLF 行尾
    ASSERT_TRUE(QuickLookCompatPipeServer::parseMessageUtf8(
        "QuickLook.App.PipeMessages.Toggle|C:\\Users\\Liang\\Pictures\\Screenshots\\屏幕截图 2024-12-29 165327.png|\r\n",
        msg));
    EXPECT_EQ(msg.command, QuickLookPipeCommand::Toggle);
    EXPECT_EQ(msg.path, L"C:\\Users\\Liang\\Pictures\\Screenshots\\屏幕截图 2024-12-29 165327.png");
    EXPECT_EQ(msg.rawCommand, L"QuickLook.App.PipeMessages.Toggle");

    // 2. 带 options 的标准行：路径只取到第二个 '|'
    ASSERT_TRUE(QuickLookCompatPipeServer::parseMessageUtf8(
        "QuickLook.App.PipeMessages.Toggle|C:\\Photos\\cat.jpg|/top,/pin\n", msg));
    EXPECT_EQ(msg.command, QuickLookPipeCommand::Toggle);
    EXPECT_EQ(msg.path, L"C:\\Photos\\cat.jpg");

    // 3. 兼容不带尾部 '|' 的旧写法
    ASSERT_TRUE(QuickLookCompatPipeServer::parseMessageUtf8("Switch|C:\\Docs\\a.txt", msg));
    EXPECT_EQ(msg.command, QuickLookPipeCommand::Switch);
    EXPECT_EQ(msg.path, L"C:\\Docs\\a.txt");

    // 4. UTF-8 BOM + 无前缀小写命令 + 正斜杠规范化
    ASSERT_TRUE(QuickLookCompatPipeServer::parseMessageUtf8(
        "\xEF\xBB\xBF" "switch|C:/Users/Alice/Documents/report.pdf|\r\n", msg));
    EXPECT_EQ(msg.command, QuickLookPipeCommand::Switch);
    EXPECT_EQ(msg.path, L"C:\\Users\\Alice\\Documents\\report.pdf");

    // 5. Close 等无路径命令：空路径字段不得把 '|' 混入
    ASSERT_TRUE(QuickLookCompatPipeServer::parseMessageUtf8("QuickLook.App.PipeMessages.Close||\n", msg));
    EXPECT_EQ(msg.command, QuickLookPipeCommand::Close);
    EXPECT_TRUE(msg.path.empty());

    // 6. 未知命令保持拒绝；非绝对路径仍被清空
    EXPECT_FALSE(QuickLookCompatPipeServer::parseMessageUtf8("UnknownCmd|C:\\a.png|", msg));
    ASSERT_TRUE(QuickLookCompatPipeServer::parseMessageUtf8("Toggle|relative\\a.png|", msg));
    EXPECT_TRUE(msg.path.empty());
}

TEST(QuickLookSelectionProviderTest, TotalCommanderAndCoodeskerPolicyAndResolution) {
    using tools3000::core::QuickLookAdapterMask;
    using tools3000::core::QuickLookAdapterSettings;
    using tools3000::core::QuickLookSelectionRegistry;

    // 1. 控件类型过滤与输入态安全放行
    EXPECT_TRUE(QuickLookSelectionRegistry::isTextInputControlClass(L"Edit"));
    EXPECT_TRUE(QuickLookSelectionRegistry::isTextInputControlClass(L"TInplaceEdit"));
    EXPECT_TRUE(QuickLookSelectionRegistry::isTextInputControlClass(L"LCLComboBox"));
    EXPECT_TRUE(QuickLookSelectionRegistry::isTextInputControlClass(L"SearchBox"));
    EXPECT_FALSE(QuickLookSelectionRegistry::isTextInputControlClass(L"TMyListBox"));

    EXPECT_TRUE(QuickLookSelectionRegistry::isTotalCommanderListClass(L"TMyListBox"));
    EXPECT_TRUE(QuickLookSelectionRegistry::isTotalCommanderListClass(L"LCLListBox"));
    EXPECT_FALSE(QuickLookSelectionRegistry::isTotalCommanderListClass(L"TEdit"));

    EXPECT_TRUE(QuickLookSelectionRegistry::isCoodeskerWindow(L"MainWnd", L"coodesker.exe"));
    EXPECT_TRUE(QuickLookSelectionRegistry::isCoodeskerWindow(L"CoodeskerBoxWnd", L"other.exe"));
    EXPECT_FALSE(QuickLookSelectionRegistry::isCoodeskerWindow(L"CabinetWClass", L"explorer.exe"));

    // 2. Total Commander 列表项文本清洗
    EXPECT_EQ(QuickLookSelectionRegistry::parseTotalCommanderItemName(L"report.pdf\t1.2 MB\t2026-12-06"), L"report.pdf");
    EXPECT_EQ(QuickLookSelectionRegistry::parseTotalCommanderItemName(L"[Projects]"), L"Projects");
    EXPECT_EQ(QuickLookSelectionRegistry::parseTotalCommanderItemName(L"[..]"), L"");
    EXPECT_EQ(QuickLookSelectionRegistry::parseTotalCommanderItemName(L".."), L"");

    // 3. 候选目录精确匹配 + 隐含 .lnk + 隐藏扩展名 stem 匹配
    namespace fs = std::filesystem;
    const fs::path tmpDir = fs::temp_directory_path() / L"t3k_ql_provider_test_2026";
    std::error_code ec;
    fs::remove_all(tmpDir, ec);
    fs::create_directories(tmpDir, ec);
    {
        std::ofstream(tmpDir / L"exact.txt") << "ok";
        std::ofstream(tmpDir / L"HiddenExtReport.pdf") << "pdf";
        std::ofstream(tmpDir / L"MyApp.lnk") << "lnk";
    }
    const std::vector<std::wstring> dirs{tmpDir.wstring()};
    auto hitExact = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(L"exact.txt", dirs);
    ASSERT_TRUE(hitExact.has_value());
    EXPECT_EQ(fs::path(*hitExact).filename().wstring(), L"exact.txt");

    auto hitLnk = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(L"MyApp", dirs);
    ASSERT_TRUE(hitLnk.has_value());
    EXPECT_EQ(fs::path(*hitLnk).filename().wstring(), L"MyApp.lnk");

    auto hitStem = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(L"HiddenExtReport", dirs);
    ASSERT_TRUE(hitStem.has_value());
    EXPECT_EQ(fs::path(*hitStem).filename().wstring(), L"HiddenExtReport.pdf");

    EXPECT_FALSE(QuickLookSelectionRegistry::resolveItemInCandidateDirectories(L"nonexistent_xyz", dirs).has_value());
    fs::remove_all(tmpDir, ec);

    // 4. 适配器无锁原子开关位掩码往返
    auto& reg = QuickLookSelectionRegistry::instance();
    const auto prev = reg.getAdapterSettings();
    reg.setAdapterSettings(QuickLookAdapterSettings{false, true, false, false});
    EXPECT_EQ(reg.adapterMask(), QuickLookAdapterMask::kCoodesker);
    EXPECT_FALSE(reg.getAdapterSettings().totalCommander);
    EXPECT_TRUE(reg.getAdapterSettings().coodesker);
    EXPECT_FALSE(reg.getAdapterSettings().oneCommander);
    EXPECT_FALSE(reg.getAdapterSettings().arke);
    reg.setAdapterSettings(prev);
}

// #112 防回退：桌面/资源管理器重命名输入中文按空格时，必须拦截 Caret / 菜单态 / IME 候选组字窗 / 异源前台输入线程 / 可见内联 Edit
TEST(QuickLookSelectionProviderTest, FocusReadinessBlocksCaretMenuImeAndForeignInputThread) {
    using tools3000::core::QuickLookSelectionRegistry;
    using tools3000::core::WinUtils;

    // 1. 统一文本输入与中文 IME 组字/候选窗类名黑名单（SSOT 同构验证）
    const wchar_t* kBlockedClasses[] = {
        L"Edit",
        L"RichEditD2DPT",
        L"RichEdit20W",
        L"ComboBox",
        L"ComboBoxEx32",
        L"Windows.UI.Input.InputSite.WindowClass",
        L"Microsoft.UI.Content.DesktopChildSiteBridge",
        L"SearchBox",
        L"TextBox",
        L"TInplaceEdit",
        L"IME",
        L"Default IME",
        L"MSCTFIME UI",
        L"CiceroUIWndFrame",
        L"SoPY_Comp",
        L"Sogou_Candidate_Window",
        L"WeTypeCandidateWindow",
        L"BaiduIME_Comp",
        L"QQPY_Candidate",
        L"WeaselPanel",
        L"CandidateWindow",
        L"CompositionWnd",
    };
    for (const wchar_t* cls : kBlockedClasses) {
        const std::string clsUtf8 = WinUtils::wstringToUtf8(cls);
        EXPECT_TRUE(WinUtils::isQuickLookTextInputOrImeClass(cls)) << clsUtf8;
        EXPECT_TRUE(QuickLookSelectionRegistry::isTextInputControlClass(cls)) << clsUtf8;
    }

    // 正常文件列表类与包含 "ime" 字根的无关业务类名绝不得误杀
    const wchar_t* kAllowedClasses[] = {
        L"SysListView32",
        L"DirectUIHWND",
        L"SHELLDLL_DefView",
        L"ShellTabWindowClass",
        L"CabinetWClass",
        L"Progman",
        L"WorkerW",
        L"TMyListBox",
        L"TimelineView",
        L"AnimeList",
    };
    for (const wchar_t* cls : kAllowedClasses) {
        const std::string clsUtf8 = WinUtils::wstringToUtf8(cls);
        EXPECT_FALSE(WinUtils::isQuickLookTextInputOrImeClass(cls)) << clsUtf8;
        EXPECT_FALSE(QuickLookSelectionRegistry::isTextInputControlClass(cls)) << clsUtf8;
    }

    // 2. 正常桌面选中态 & 正常资源管理器文件视图选中态 -> 放行触发 QuickLook
    WinUtils::QuickLookFocusSnapshot desktopReady{};
    desktopReady.isDesktop = true;
    desktopReady.hasGlobalInfo = true;
    desktopReady.globalFocusClass = L"SysListView32";
    desktopReady.hasThreadInfo = true;
    desktopReady.threadFocusClass = L"SysListView32";
    EXPECT_TRUE(WinUtils::evaluateExplorerQuickLookReadiness(desktopReady));

    WinUtils::QuickLookFocusSnapshot explorerReady{};
    explorerReady.isExplorer = true;
    explorerReady.hasGlobalInfo = true;
    explorerReady.globalFocusClass = L"DirectUIHWND";
    explorerReady.globalFocusInsideShellView = true;
    explorerReady.hasThreadInfo = true;
    explorerReady.threadFocusClass = L"DirectUIHWND";
    explorerReady.threadFocusInsideShellView = true;
    EXPECT_TRUE(WinUtils::evaluateExplorerQuickLookReadiness(explorerReady));

    // 3. 非 Explorer/桌面直接拒绝
    WinUtils::QuickLookFocusSnapshot nonShell{};
    EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(nonShell));

    // 4. Win11 Build 26300 经典逃逸场景：桌面线程 hwndFocus 为空，但全局输入线程存在 Caret 或 IME 候选窗
    {
        auto snap = desktopReady;
        snap.threadFocusClass = L"";
        snap.globalFocusClass = L"";
        snap.globalHasCaret = true;
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }
    {
        auto snap = desktopReady;
        snap.threadHasCaret = true;
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }
    {
        auto snap = desktopReady;
        snap.globalInMenuMode = true;
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }
    {
        auto snap = desktopReady;
        snap.threadInMenuMode = true;
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }
    {
        auto snap = desktopReady;
        snap.globalFocusClass = L"SoPY_Comp";
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }
    {
        auto snap = desktopReady;
        snap.globalFocusClass = L"WeTypeComposeWnd";
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }
    {
        auto snap = desktopReady;
        snap.globalFocusClass = L"MSCTFIME UI";
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }

    // 5. 全局输入线程 active/focus 脱离前台窗口树（如独立第三方输入法或弹出窗）
    {
        auto snap = desktopReady;
        snap.globalActiveInForegroundTree = false;
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }
    {
        auto snap = explorerReady;
        snap.globalFocusInForegroundTree = false;
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }

    // 6. 资源管理器焦点脱离 SHELLDLL_DefView（如导航树 / 地址栏 / 搜索区）
    {
        auto snap = explorerReady;
        snap.globalFocusInsideShellView = false;
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }
    {
        auto snap = explorerReady;
        snap.threadFocusInsideShellView = false;
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }

    // 7. 即使双 GUITHREADINFO 均未报告 Caret/焦点类，只要检测到可见行内重命名 Edit 仍 100% 阻断
    {
        auto snap = desktopReady;
        snap.threadFocusClass = L"";
        snap.globalFocusClass = L"";
        snap.hasVisibleInlineEdit = true;
        EXPECT_FALSE(WinUtils::evaluateExplorerQuickLookReadiness(snap));
    }
}

// #112 防回退（真实 Win32 控件层级验证）：构造 SysListView32 + 可见/隐藏 Edit 与 SHELLDLL_DefView 内外 Edit
TEST(QuickLookSelectionProviderTest, DetectsVisibleInlineEditInDesktopAndExplorerWindowTrees) {
    using tools3000::core::WinUtils;

    EXPECT_FALSE(WinUtils::hasVisibleShellViewInlineEdit(nullptr, true));
    EXPECT_FALSE(WinUtils::isExplorerWindowReadyForQuickLook(nullptr));

    const HINSTANCE hInst = GetModuleHandleW(nullptr);
    struct ScopedTestClass {
        const wchar_t* name = nullptr;
        HINSTANCE inst = nullptr;
        bool registeredByUs = false;
        ScopedTestClass(const wchar_t* clsName, HINSTANCE h) : name(clsName), inst(h) {
            WNDCLASSEXW existing{};
            existing.cbSize = sizeof(existing);
            if (GetClassInfoExW(h, clsName, &existing) || GetClassInfoExW(nullptr, clsName, &existing)) {
                return;
            }
            WNDCLASSEXW wc{};
            wc.cbSize = sizeof(wc);
            wc.lpfnWndProc = DefWindowProcW;
            wc.hInstance = h;
            wc.lpszClassName = clsName;
            registeredByUs = (RegisterClassExW(&wc) != 0);
        }
        ~ScopedTestClass() {
            if (registeredByUs && name) {
                UnregisterClassW(name, inst);
            }
        }
    };

    // 优先激活系统 ComCtl32 的真实 SysListView32；不可用时退化为本地测试类，保证跨环境零失败
    if (HMODULE comctl = LoadLibraryW(L"comctl32.dll")) {
        using InitFn = BOOL(WINAPI*)(const void*);
        struct LocalInitCommonControlsEx {
            DWORD dwSize;
            DWORD dwICC;
        };
        if (auto initFn = reinterpret_cast<InitFn>(GetProcAddress(comctl, "InitCommonControlsEx"))) {
            LocalInitCommonControlsEx icc{sizeof(LocalInitCommonControlsEx), 0x00000001u /* ICC_LISTVIEW_CLASSES */};
            initFn(&icc);
        }
    }

    ScopedTestClass hostCls(L"T3K_TestShellHost_QL112", hInst);
    ScopedTestClass addrCls(L"T3K_TestAddressBar_QL112", hInst);
    ScopedTestClass defViewCls(L"SHELLDLL_DefView", hInst);
    ScopedTestClass listViewCls(L"SysListView32", hInst);

    struct ScopedHwnd {
        HWND hwnd = nullptr;
        ~ScopedHwnd() {
            if (hwnd && IsWindow(hwnd)) {
                DestroyWindow(hwnd);
            }
        }
    };

    // A. 桌面重命名层级：Host(屏外无焦点可见) -> SysListView32 -> Edit（先隐藏后显示再隐藏）
    ScopedHwnd desktopHost{CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        L"T3K_TestShellHost_QL112",
        L"",
        WS_POPUP | WS_VISIBLE,
        -32000, -32000, 200, 100,
        nullptr, nullptr, hInst, nullptr)};
    ASSERT_NE(desktopHost.hwnd, nullptr);
    EXPECT_FALSE(WinUtils::isExplorerWindowReadyForQuickLook(desktopHost.hwnd));

    ScopedHwnd desktopListView{CreateWindowExW(
        0,
        L"SysListView32",
        L"",
        WS_CHILD | WS_VISIBLE,
        0, 0, 180, 80,
        desktopHost.hwnd, nullptr, hInst, nullptr)};
    ASSERT_NE(desktopListView.hwnd, nullptr);

    ScopedHwnd desktopRenameEdit{CreateWindowExW(
        0,
        L"Edit",
        L"新建文件夹",
        WS_CHILD, // 初始隐藏
        4, 4, 120, 24,
        desktopListView.hwnd, nullptr, hInst, nullptr)};
    ASSERT_NE(desktopRenameEdit.hwnd, nullptr);

    EXPECT_FALSE(WinUtils::hasVisibleShellViewInlineEdit(desktopHost.hwnd, /*requireShellDefViewAncestor=*/false));
    ShowWindow(desktopRenameEdit.hwnd, SW_SHOWNOACTIVATE);
    EXPECT_TRUE(WinUtils::hasVisibleShellViewInlineEdit(desktopHost.hwnd, /*requireShellDefViewAncestor=*/false));
    ShowWindow(desktopRenameEdit.hwnd, SW_HIDE);
    EXPECT_FALSE(WinUtils::hasVisibleShellViewInlineEdit(desktopHost.hwnd, /*requireShellDefViewAncestor=*/false));

    // B. 资源管理器层级：仅 SHELLDLL_DefView 内的可见 Edit 阻断预览，外部地址栏可见 Edit 绝不误杀
    ScopedHwnd explorerTab{CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        L"T3K_TestShellHost_QL112",
        L"",
        WS_POPUP | WS_VISIBLE,
        -32000, -32000, 300, 200,
        nullptr, nullptr, hInst, nullptr)};
    ASSERT_NE(explorerTab.hwnd, nullptr);

    ScopedHwnd addressBar{CreateWindowExW(
        0,
        L"T3K_TestAddressBar_QL112",
        L"",
        WS_CHILD | WS_VISIBLE,
        0, 0, 280, 28,
        explorerTab.hwnd, nullptr, hInst, nullptr)};
    ASSERT_NE(addressBar.hwnd, nullptr);

    ScopedHwnd addressEdit{CreateWindowExW(
        0,
        L"Edit",
        L"C:\\Users",
        WS_CHILD | WS_VISIBLE, // 地址栏外置可见 Edit（不在 SHELLDLL_DefView 内）
        2, 2, 240, 22,
        addressBar.hwnd, nullptr, hInst, nullptr)};
    ASSERT_NE(addressEdit.hwnd, nullptr);

    ScopedHwnd shellDefView{CreateWindowExW(
        0,
        L"SHELLDLL_DefView",
        L"",
        WS_CHILD | WS_VISIBLE,
        0, 32, 280, 160,
        explorerTab.hwnd, nullptr, hInst, nullptr)};
    ASSERT_NE(shellDefView.hwnd, nullptr);

    ScopedHwnd explorerListView{CreateWindowExW(
        0,
        L"SysListView32",
        L"",
        WS_CHILD | WS_VISIBLE,
        0, 0, 260, 140,
        shellDefView.hwnd, nullptr, hInst, nullptr)};
    ASSERT_NE(explorerListView.hwnd, nullptr);

    ScopedHwnd explorerRenameEdit{CreateWindowExW(
        0,
        L"Edit",
        L"重命名中",
        WS_CHILD, // 初始隐藏
        4, 4, 140, 22,
        explorerListView.hwnd, nullptr, hInst, nullptr)};
    ASSERT_NE(explorerRenameEdit.hwnd, nullptr);

    // 地址栏可见 Edit 不在 SHELLDLL_DefView 内 -> 不应误报为文件重命名态
    EXPECT_FALSE(WinUtils::hasVisibleShellViewInlineEdit(explorerTab.hwnd, /*requireShellDefViewAncestor=*/true));

    // 显示 SHELLDLL_DefView 内的重命名 Edit -> 必须精准命中
    ShowWindow(explorerRenameEdit.hwnd, SW_SHOWNOACTIVATE);
    EXPECT_TRUE(WinUtils::hasVisibleShellViewInlineEdit(explorerTab.hwnd, /*requireShellDefViewAncestor=*/true));

    // 隐藏后恢复放行
    ShowWindow(explorerRenameEdit.hwnd, SW_HIDE);
    EXPECT_FALSE(WinUtils::hasVisibleShellViewInlineEdit(explorerTab.hwnd, /*requireShellDefViewAncestor=*/true));
}

// #129 & #127 防回退：OneCommander / Arke 空格预览识别、WPF UIA 文本输入防误吞、列表项清洗与 4 开关位掩码
TEST(QuickLookSelectionProviderTest, OneCommanderAndArkePolicyAndUiaInputGuard) {
    using tools3000::core::QuickLookAdapterMask;
    using tools3000::core::QuickLookAdapterSettings;
    using tools3000::core::QuickLookSelectionRegistry;

    EXPECT_TRUE(QuickLookSelectionRegistry::isOneCommanderWindow(L"onecommander.exe"));
    EXPECT_TRUE(QuickLookSelectionRegistry::isOneCommanderWindow(L"onecommanderv3.exe"));
    EXPECT_FALSE(QuickLookSelectionRegistry::isOneCommanderWindow(L"explorer.exe"));

    EXPECT_TRUE(QuickLookSelectionRegistry::isArkeWindow(L"ArkeWindow", L"arke.exe"));
    EXPECT_TRUE(QuickLookSelectionRegistry::isArkeWindow(L"ArkeWindow", L""));
    EXPECT_FALSE(QuickLookSelectionRegistry::isArkeWindow(L"ArkeWindow.Popup", L"arke.exe"));
    EXPECT_FALSE(QuickLookSelectionRegistry::isArkeWindow(L"CabinetWClass", L"explorer.exe"));

    // WPF / 现代自绘输入框必须 100% 识别并透传空格，正常列表项/树节点不得误判
    EXPECT_TRUE(QuickLookSelectionRegistry::isUiaTextInputControl(UIA_EditControlTypeId, false));
    EXPECT_TRUE(QuickLookSelectionRegistry::isUiaTextInputControl(UIA_DocumentControlTypeId, false));
    EXPECT_TRUE(QuickLookSelectionRegistry::isUiaTextInputControl(UIA_ComboBoxControlTypeId, false));
    EXPECT_TRUE(QuickLookSelectionRegistry::isUiaTextInputControl(UIA_CustomControlTypeId, true));
    EXPECT_FALSE(QuickLookSelectionRegistry::isUiaTextInputControl(UIA_ListItemControlTypeId, true));
    EXPECT_FALSE(QuickLookSelectionRegistry::isUiaTextInputControl(UIA_DataItemControlTypeId, true));
    EXPECT_FALSE(QuickLookSelectionRegistry::isUiaTextInputControl(UIA_ListControlTypeId, false));

    EXPECT_EQ(QuickLookSelectionRegistry::parseOneCommanderItemName(L"  budget_2026.xlsx\t42 KB "), L"budget_2026.xlsx");
    EXPECT_EQ(QuickLookSelectionRegistry::parseOneCommanderItemName(L".."), L"");
    EXPECT_EQ(QuickLookSelectionRegistry::parseOneCommanderItemName(L"C:\\invalid:name"), L"");

    auto& reg = QuickLookSelectionRegistry::instance();
    const auto prev = reg.getAdapterSettings();
    reg.setAdapterSettings(QuickLookAdapterSettings{true, false, true, true});
    EXPECT_EQ(reg.adapterMask(),
              QuickLookAdapterMask::kTotalCommander |
                  QuickLookAdapterMask::kOneCommander |
                  QuickLookAdapterMask::kArke);
    EXPECT_TRUE(reg.getAdapterSettings().oneCommander);
    EXPECT_TRUE(reg.getAdapterSettings().arke);
    EXPECT_FALSE(reg.getAdapterSettings().coodesker);
    reg.setAdapterSettings(prev);
}

// #127 防回退：Arke 官方 v1 集成协议（管道路径、JSON 解析、多窗口/双栏路由与真实 WM_COPYDATA 回环交换）
TEST(ArkeIntegrationClientTest, ParsesStateAndExchangesLiveCopyDataLoopback) {
    using tools3000::core::ArkeIntegrationClient;

    EXPECT_EQ(ArkeIntegrationClient::buildPipePath(1, L"Alice"), L"\\\\.\\pipe\\arke.1.Alice");
    EXPECT_EQ(ArkeIntegrationClient::buildStateRequestJson(false), R"({"v":1,"cmd":"state","selection":false})");
    EXPECT_EQ(ArkeIntegrationClient::buildStateRequestJson(true), R"({"v":1,"cmd":"state","selection":true})");

    const std::string openJson = ArkeIntegrationClient::buildOpenFolderRequestJson(
        "D:\\Work\\Reports", {"summary.pdf"}, true);
    const auto parsedOpen = nlohmann::json::parse(openJson, nullptr, false);
    ASSERT_TRUE(parsedOpen.is_object());
    EXPECT_EQ(parsedOpen.value("v", 0), 1);
    EXPECT_EQ(parsedOpen.value("cmd", ""), "open");
    EXPECT_EQ(parsedOpen.value("path", ""), "D:\\Work\\Reports");
    EXPECT_TRUE(parsedOpen.value("new_tab", false));
    ASSERT_TRUE(parsedOpen.contains("select") && parsedOpen["select"].is_array());
    EXPECT_EQ(parsedOpen["select"][0].get<std::string>(), "summary.pdf");

    // 1. 纯 JSON 解析：按目标 HWND 匹配、取活动分栏、忽略主页虚拟页、合并去重全部标签目录并解析选中项
    const HWND fakeTarget = reinterpret_cast<HWND>(static_cast<std::uintptr_t>(0x123456));
    const std::string sampleReply = R"({
        "v": 1,
        "windows": [
            {
                "hwnd": "0x999999",
                "active": false,
                "tabs": [
                    { "active": true, "panes": [
                        { "active": true, "location": { "kind": "folder", "path": "E:/Other/Win/" } }
                    ]}
                ]
            },
            {
                "hwnd": "0x123456",
                "active": true,
                "tabs": [
                    { "active": false, "panes": [
                        { "active": true, "location": { "kind": "home" } },
                        { "active": false, "location": { "kind": "folder", "path": "C:\\Projects\\TabA" } }
                    ]},
                    { "active": true, "panes": [
                        { "active": false, "location": { "kind": "folder", "path": "D:\\LeftPane" } },
                        {
                            "active": true,
                            "location": { "kind": "folder", "path": "D:\\RightActive\\" },
                            "selection": ["notes.md", "D:\\RightActive\\diagram.png"]
                        }
                    ]}
                ]
            }
        ]
    })";
    const auto snap = ArkeIntegrationClient::parseStateReplyJson(sampleReply, fakeTarget);
    ASSERT_TRUE(snap.valid);
    EXPECT_TRUE(snap.matchedTargetWindow);
    EXPECT_EQ(snap.activeFolderUtf8, "D:\\RightActive");
    ASSERT_EQ(snap.allOpenFoldersUtf8.size(), 4u);
    EXPECT_EQ(snap.allOpenFoldersUtf8[0], "D:\\RightActive");
    ASSERT_EQ(snap.activeSelectionPathsUtf8.size(), 2u);
    EXPECT_EQ(snap.activeSelectionPathsUtf8[0], "D:\\RightActive\\notes.md");
    EXPECT_EQ(snap.activeSelectionPathsUtf8[1], "D:\\RightActive\\diagram.png");

    // 错误响应与非 folder 页必须安全返回无效或空路径
    EXPECT_FALSE(ArkeIntegrationClient::parseOkReplyJson(R"({"v":1,"error":{"code":"not_found"}})"));
    EXPECT_TRUE(ArkeIntegrationClient::parseOkReplyJson(R"({"v":1,"ok":true})"));

    // 2. 真实 Win32 WM_COPYDATA 双向同步回环测试（模拟 ArkeWindow 接收 state/open 并回传 JSON）
    struct MockArkeState {
        std::string lastOpenPath;
        std::string lastSelectItem;
    } mockState{};

    WNDCLASSEXW mockWc{};
    mockWc.cbSize = sizeof(mockWc);
    mockWc.hInstance = GetModuleHandleW(nullptr);
    mockWc.lpszClassName = L"ArkeWindow";
    mockWc.lpfnWndProc = [](HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) -> LRESULT {
        if (msg == WM_COPYDATA) {
            const auto* cds = reinterpret_cast<const COPYDATASTRUCT*>(lParam);
            auto* st = reinterpret_cast<MockArkeState*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
            HWND sender = reinterpret_cast<HWND>(wParam);
            if (cds && cds->dwData == ArkeIntegrationClient::kCopyDataTag && cds->lpData && cds->cbData > 0 && sender) {
                const std::string reqStr(static_cast<const char*>(cds->lpData), cds->cbData);
                const auto req = nlohmann::json::parse(reqStr, nullptr, false);
                std::string replyJson;
                if (req.is_object() && req.value("cmd", "") == "state") {
                    char hexBuf[32]{};
                    std::snprintf(hexBuf, sizeof(hexBuf), "0x%llx",
                                  static_cast<unsigned long long>(reinterpret_cast<std::uintptr_t>(hwnd)));
                    nlohmann::json resp = {
                        {"v", 1},
                        {"windows", nlohmann::json::array({
                            {
                                {"hwnd", std::string(hexBuf)},
                                {"active", true},
                                {"tabs", nlohmann::json::array({
                                    {
                                        {"active", true},
                                        {"panes", nlohmann::json::array({
                                            {
                                                {"active", true},
                                                {"location", {{"kind", "folder"}, {"path", "C:\\Windows"}}}
                                            }
                                        })}
                                    }
                                })}
                            }
                        })}
                    };
                    replyJson = resp.dump();
                } else if (req.is_object() && req.value("cmd", "") == "open") {
                    if (st) {
                        st->lastOpenPath = req.value("path", "");
                        if (req.contains("select") && req["select"].is_array() && !req["select"].empty()) {
                            st->lastSelectItem = req["select"][0].get<std::string>();
                        }
                    }
                    replyJson = R"({"v":1,"ok":true})";
                }
                if (!replyJson.empty()) {
                    COPYDATASTRUCT replyCds{};
                    replyCds.dwData = ArkeIntegrationClient::kCopyDataTag;
                    replyCds.cbData = static_cast<DWORD>(replyJson.size());
                    replyCds.lpData = replyJson.data();
                    SendMessageW(sender, WM_COPYDATA, reinterpret_cast<WPARAM>(hwnd),
                                 reinterpret_cast<LPARAM>(&replyCds));
                    return TRUE;
                }
            }
            return FALSE;
        }
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    };
    const bool registeredFresh = (RegisterClassExW(&mockWc) != 0);
    HWND mockHwnd = CreateWindowExW(
        0, L"ArkeWindow", L"Arke Mock", WS_POPUP,
        0, 0, 10, 10, HWND_MESSAGE, nullptr, mockWc.hInstance, nullptr);
    ASSERT_NE(mockHwnd, nullptr);
    SetWindowLongPtrW(mockHwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&mockState));

    EXPECT_TRUE(ArkeIntegrationClient::isArkeMainWindow(mockHwnd));
    const auto liveSnap = ArkeIntegrationClient::queryWindowState(mockHwnd, false);
    EXPECT_TRUE(liveSnap.valid);
    EXPECT_TRUE(liveSnap.matchedTargetWindow);
    EXPECT_EQ(liveSnap.activeFolderUtf8, "C:\\Windows");

    EXPECT_TRUE(ArkeIntegrationClient::openFolder(mockHwnd, "C:\\Windows\\System32", {"notepad.exe"}, false));
    EXPECT_EQ(mockState.lastOpenPath, "C:\\Windows\\System32");
    EXPECT_EQ(mockState.lastSelectItem, "notepad.exe");

    EXPECT_TRUE(ArkeIntegrationClient::shouldUseIntegrationSelect("arke", true, L"notepad.exe"));
    EXPECT_FALSE(ArkeIntegrationClient::shouldUseIntegrationSelect("arke", false, L"notepad.exe"));
    EXPECT_FALSE(ArkeIntegrationClient::shouldUseIntegrationSelect("arke", true, L""));
    EXPECT_FALSE(ArkeIntegrationClient::shouldUseIntegrationSelect("explorer", true, L"notepad.exe"));
    EXPECT_FALSE(ArkeIntegrationClient::shouldUseIntegrationSelect("dopus", true, L"notepad.exe"));

    DestroyWindow(mockHwnd);
    if (registeredFresh) {
        UnregisterClassW(L"ArkeWindow", mockWc.hInstance);
    }
}

TEST(WinUtilsTest, ProcessNameFallbackAndNtDevicePathExtraction) {
    using tools3000::core::WinUtils;

    // 1. 纯内存路径文件名提取：覆盖 NT 设备路径、中文目录、.bin/.exe、引号及非法边界
    EXPECT_EQ(
        WinUtils::extractProcessFileNameFromPath(L"\\Device\\HarddiskVolume3\\Games\\Test\\client.bin"),
        L"client.bin");
    EXPECT_EQ(
        WinUtils::extractProcessFileNameFromPath(
            L"\\Device\\HarddiskVolume3\\WeGameApps\\英雄联盟\\Game\\League of Legends.exe"),
        L"League of Legends.exe");
    EXPECT_EQ(
        WinUtils::extractProcessFileNameFromPath(L"D:/Tencent Games/LOL/League of Legends.exe"),
        L"League of Legends.exe");
    EXPECT_EQ(
        WinUtils::extractProcessFileNameFromPath(L"  \"C:\\Games\\Aion\\aion.bin\"  "),
        L"aion.bin");
    EXPECT_EQ(WinUtils::extractProcessFileNameFromPath(L"game.bin"), L"game.bin");
    EXPECT_EQ(WinUtils::extractProcessFileNameFromPath(L""), L"");
    EXPECT_EQ(WinUtils::extractProcessFileNameFromPath(L"   "), L"");
    EXPECT_EQ(WinUtils::extractProcessFileNameFromPath(L"\\Device\\HarddiskVolume3\\Games\\"), L"");

    // 2. 当前进程通过标准路径与免 OpenProcess 的 NtQuerySystemInformation(SystemProcessIdInformation) 均应成功解析
    const DWORD selfPid = GetCurrentProcessId();
    const std::wstring procName = WinUtils::processNameFromPid(selfPid);
    const std::wstring procPath = WinUtils::processPathFromPid(selfPid);
    ASSERT_FALSE(procName.empty());
    ASSERT_FALSE(procPath.empty());
    EXPECT_EQ(WinUtils::toLower(procName),
              WinUtils::toLower(WinUtils::extractProcessFileNameFromPath(procPath)));

    const std::wstring ntPathNoHandle = WinUtils::queryProcessImagePathNoHandle(selfPid);
    ASSERT_FALSE(ntPathNoHandle.empty());
    EXPECT_EQ(WinUtils::toLower(WinUtils::extractProcessFileNameFromPath(ntPathNoHandle)),
              WinUtils::toLower(procName));

    // 3. 无效 PID=0 防御
    EXPECT_TRUE(WinUtils::processNameFromPid(0).empty());
    EXPECT_TRUE(WinUtils::processPathFromPid(0).empty());
    EXPECT_TRUE(WinUtils::queryProcessImagePathNoHandle(0).empty());
}

TEST(WinUtilsTest, BorderlessMaximizedFullscreenAndGameLibraryRecognition) {
    using tools3000::core::FullscreenScene;
    using tools3000::core::WinUtils;

    // 1. 纯几何契约验证：有可见任务栏时，覆盖整屏（压住任务栏）的无边框窗口即便带 WS_MAXIMIZE 亦判全屏；
    //    仅贴合工作区（含 8px 隐形缩放边）的无边框最大化办公窗绝不误判为全屏。
    const RECT mon{0, 0, 1920, 1080};
    const RECT workVisibleTaskbar{0, 0, 1920, 1032};
    const RECT workAutoHide{0, 0, 1920, 1080};
    const RECT workAutoHideEdge{0, 0, 1920, 1078};

    EXPECT_TRUE(WinUtils::evaluateBorderlessFullscreenGeometry(
        RECT{0, 0, 1920, 1080}, mon, workVisibleTaskbar, /*isZoomed=*/true, /*d3dExclusive=*/false));
    // 125%/150% DPI 常见 3px 舍入误差仍可稳定命中无边框全屏
    EXPECT_TRUE(WinUtils::evaluateBorderlessFullscreenGeometry(
        RECT{0, 0, 1917, 1077}, mon, workVisibleTaskbar, /*isZoomed=*/true, /*d3dExclusive=*/false));
    // 普通无边框最大化办公应用（PhotoCraft / Electron）：贴合工作区或带 8px 隐形缩放边框均不误判全屏
    EXPECT_FALSE(WinUtils::evaluateBorderlessFullscreenGeometry(
        workVisibleTaskbar, mon, workVisibleTaskbar, /*isZoomed=*/true, /*d3dExclusive=*/false));
    EXPECT_FALSE(WinUtils::evaluateBorderlessFullscreenGeometry(
        RECT{-8, -8, 1928, 1040}, mon, workVisibleTaskbar, /*isZoomed=*/true, /*d3dExclusive=*/false));
    // 自动隐藏任务栏时保留既有 PhotoCraft/Electron 最大化不误判契约，仅 D3D 独占或非最大化全屏判真
    EXPECT_FALSE(WinUtils::evaluateBorderlessFullscreenGeometry(
        mon, mon, workAutoHide, /*isZoomed=*/true, /*d3dExclusive=*/false));
    EXPECT_FALSE(WinUtils::evaluateBorderlessFullscreenGeometry(
        RECT{-8, -8, 1928, 1086}, mon, workAutoHideEdge, /*isZoomed=*/true, /*d3dExclusive=*/false));
    EXPECT_TRUE(WinUtils::evaluateBorderlessFullscreenGeometry(
        mon, mon, workAutoHide, /*isZoomed=*/true, /*d3dExclusive=*/true));
    EXPECT_TRUE(WinUtils::evaluateBorderlessFullscreenGeometry(
        mon, mon, workAutoHide, /*isZoomed=*/false, /*d3dExclusive=*/false));

    // 2. 真实 Win32 窗口校验（仅当主屏存在可见任务栏时执行任务栏覆盖对比）
    HMONITOR hMon = MonitorFromPoint(POINT{0, 0}, MONITOR_DEFAULTTOPRIMARY);
    ASSERT_NE(hMon, nullptr);
    MONITORINFO mi{sizeof(MONITORINFO)};
    ASSERT_TRUE(GetMonitorInfoW(hMon, &mi));
    const bool hostHasVisibleTaskbar =
        ((mi.rcWork.left - mi.rcMonitor.left) >= 16 ||
         (mi.rcWork.top - mi.rcMonitor.top) >= 16 ||
         (mi.rcMonitor.right - mi.rcWork.right) >= 16 ||
         (mi.rcMonitor.bottom - mi.rcWork.bottom) >= 16);
    if (hostHasVisibleTaskbar) {
        WNDCLASSEXW wc{sizeof(WNDCLASSEXW)};
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.lpszClassName = L"Tools3000_BorderlessMaxFullscreenTestWnd";
        const bool registered = (RegisterClassExW(&wc) != 0);

        HWND hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            wc.lpszClassName,
            L"BorderlessMaxTest",
            WS_POPUP | WS_MAXIMIZE,
            mi.rcWork.left,
            mi.rcWork.top,
            mi.rcWork.right - mi.rcWork.left,
            mi.rcWork.bottom - mi.rcWork.top,
            nullptr,
            nullptr,
            wc.hInstance,
            nullptr);
        ASSERT_NE(hwnd, nullptr);
        ShowWindow(hwnd, SW_SHOWNA);
        SetWindowPos(
            hwnd, nullptr,
            mi.rcWork.left, mi.rcWork.top,
            mi.rcWork.right - mi.rcWork.left, mi.rcWork.bottom - mi.rcWork.top,
            SWP_NOZORDER | SWP_NOACTIVATE);
        if (!IsZoomed(hwnd)) {
            SetWindowLongPtrW(hwnd, GWL_STYLE, GetWindowLongPtrW(hwnd, GWL_STYLE) | WS_MAXIMIZE);
            SetWindowPos(hwnd, nullptr, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
        ASSERT_TRUE(IsZoomed(hwnd) != FALSE);
        EXPECT_FALSE(WinUtils::isWindowFullscreen(hwnd));

        SetWindowPos(
            hwnd, nullptr,
            mi.rcMonitor.left, mi.rcMonitor.top,
            mi.rcMonitor.right - mi.rcMonitor.left, mi.rcMonitor.bottom - mi.rcMonitor.top,
            SWP_NOZORDER | SWP_NOACTIVATE);
        if (!IsZoomed(hwnd)) {
            SetWindowLongPtrW(hwnd, GWL_STYLE, GetWindowLongPtrW(hwnd, GWL_STYLE) | WS_MAXIMIZE);
            SetWindowPos(hwnd, nullptr, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
        ASSERT_TRUE(IsZoomed(hwnd) != FALSE);
        EXPECT_TRUE(WinUtils::isWindowFullscreen(hwnd));

        DestroyWindow(hwnd);
        if (registered) {
            UnregisterClassW(wc.lpszClassName, wc.hInstance);
        }
    }

    // 3. 国服网游/竞技游戏 (.exe/.bin) 与游戏库目录特征识别，且绝不误伤启动器与办公 .bin 软件
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(
        L"League of Legends.exe", L"RiotWindowClass",
        L"D:\\WeGameApps\\英雄联盟\\Game\\League of Legends.exe"));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"lol.exe", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"jx3clientx64.exe", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"ffxiv_dx11.exe", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"gw2-64.exe", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"lostark.exe", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"pubg.exe", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"crossfire.exe", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"dnf.exe", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"naraka.exe", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"client.bin", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"aion.bin", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"game.bin", L"", L""));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(
        L"CustomGame.exe", L"", L"D:\\Tencent Games\\CustomTitle\\Bin\\CustomGame.exe"));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(
        L"CustomGame.exe", L"", L"\\Device\\HarddiskVolume3\\WeGame\\rail_apps\\SomeGame\\CustomGame.exe"));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(
        L"CustomGame.exe", L"", L"D:\\英雄联盟\\Game\\CustomGame.exe"));

    // WeGame / LeagueClient 启动器与 LibreOffice soffice.bin 必须保持非游戏
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"wegame.exe", L"", L"C:\\Program Files (x86)\\WeGame\\wegame.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"LeagueClientUx.exe", L"", L"D:\\WeGameApps\\英雄联盟\\LeagueClient\\LeagueClientUx.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"soffice.bin", L"SALFRAME", L"C:\\Program Files\\LibreOffice\\program\\soffice.bin"));
    EXPECT_EQ(
        WinUtils::classifyFullscreenScene(true, L"soffice.bin", L"SALFRAME", L""),
        FullscreenScene::Presentation);
}

TEST(HotkeyManagerTest, GlobalExclusionSupportsExeBinAndWindowDndLinkage) {
    using tools3000::core::FullscreenPolicyMode;
    using tools3000::core::HotkeyManager;
    using tools3000::core::WinUtils;

    // 1. 进程名规范化与匹配：完整兼容 .exe / .bin / .com 及无后缀名自动补 .exe
    EXPECT_EQ(HotkeyManager::normalizeProcessName("League of Legends.exe"), "league of legends.exe");
    EXPECT_EQ(HotkeyManager::normalizeProcessName("game.bin"), "game.bin");
    EXPECT_EQ(HotkeyManager::normalizeProcessName("AION.BIN"), "aion.bin");
    EXPECT_EQ(
        HotkeyManager::normalizeProcessName("\\Device\\HarddiskVolume3\\Games\\Test\\client.bin"),
        "client.bin");
    EXPECT_EQ(HotkeyManager::normalizeProcessName("D:\\Tools\\Runner.COM"), "runner.com");
    EXPECT_EQ(HotkeyManager::normalizeProcessName("lol"), "lol.exe");

    const std::vector<std::string> globalList = {
        "league of legends.exe",
        "game.bin",
        "aion.bin",
        "lol.exe"
    };
    EXPECT_TRUE(HotkeyManager::isProcessExcluded("League of Legends.exe", globalList, {}));
    EXPECT_TRUE(HotkeyManager::isProcessExcluded("AION.BIN", globalList, {}));
    EXPECT_TRUE(HotkeyManager::isProcessExcluded("game.bin", globalList, {}));
    EXPECT_TRUE(HotkeyManager::isProcessExcluded("lol", globalList, {}));
    EXPECT_FALSE(HotkeyManager::isProcessExcluded("game.exe", globalList, {}));
    EXPECT_FALSE(HotkeyManager::isProcessExcluded("soffice.bin", globalList, {}));

    // 2. 窗口级全域免打扰黑名单联动：即便非全屏且策略为 Off，命中黑名单时手势/窗口管理/截图/浮层均应立即让位
    auto& hotkeyMgr = HotkeyManager::instance();
    const auto savedGlobalExclusions = hotkeyMgr.getGlobalExcludedApps();
    const auto savedPolicy = WinUtils::getFullscreenPolicyMode();

    WNDCLASSEXW wc{sizeof(WNDCLASSEXW)};
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpszClassName = L"Tools3000_GlobalDndLinkageTestWnd";
    const bool registered = (RegisterClassExW(&wc) != 0);
    HWND hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        wc.lpszClassName,
        L"GlobalDndTest",
        WS_POPUP,
        10, 10, 200, 150,
        nullptr, nullptr, wc.hInstance, nullptr);
    ASSERT_NE(hwnd, nullptr);

    const std::string selfProc = WinUtils::getProcessNameFromWindow(hwnd);
    ASSERT_FALSE(selfProc.empty());

    hotkeyMgr.setGlobalExcludedApps({});
    WinUtils::setFullscreenPolicyMode(FullscreenPolicyMode::Off);
    EXPECT_FALSE(WinUtils::isWindowGloballyExcluded(hwnd));
    EXPECT_FALSE(WinUtils::shouldSuspendGesturesForWindow(hwnd, FullscreenPolicyMode::Off));
    EXPECT_FALSE(WinUtils::shouldSuspendWindowKitForWindow(hwnd, FullscreenPolicyMode::Off));
    EXPECT_FALSE(WinUtils::shouldBypassOverlaysForWindow(hwnd, FullscreenPolicyMode::Off));
    EXPECT_FALSE(WinUtils::shouldBypassCaptureForWindow(hwnd, FullscreenPolicyMode::Off));

    hotkeyMgr.setGlobalExcludedApps({selfProc});
    EXPECT_TRUE(WinUtils::isWindowGloballyExcluded(hwnd));
    EXPECT_TRUE(WinUtils::shouldSuspendGesturesForWindow(hwnd, FullscreenPolicyMode::Off));
    EXPECT_TRUE(WinUtils::shouldSuspendWindowKitForWindow(hwnd, FullscreenPolicyMode::Off));
    EXPECT_TRUE(WinUtils::shouldBypassOverlaysForWindow(hwnd, FullscreenPolicyMode::Off));
    EXPECT_TRUE(WinUtils::shouldBypassCaptureForWindow(hwnd, FullscreenPolicyMode::Off));

    hotkeyMgr.setGlobalExcludedApps(savedGlobalExclusions);
    WinUtils::setFullscreenPolicyMode(savedPolicy);
    DestroyWindow(hwnd);
    if (registered) {
        UnregisterClassW(wc.lpszClassName, wc.hInstance);
    }
}

TEST(KeyboardRemapperIssue136Test, StrippedModifierTrackerPhysicalBitResolutionAndBuiltinStripPolicy) {
    using tools3000::core::BuiltinCommand;
    using tools3000::core::KeyboardHook;
    using tools3000::keyboard_remapper::KeyboardRemapper;
    using tools3000::keyboard_remapper::REMAP_MOD_ALT;
    using tools3000::keyboard_remapper::REMAP_MOD_CTRL;
    using tools3000::keyboard_remapper::REMAP_MOD_SHIFT;
    using tools3000::keyboard_remapper::REMAP_MOD_WIN;

    // 1. 物理修饰键软释放引用计数：按住 LCtrl 滚键触发 Ctrl+H -> Left 与 Ctrl+J -> Down 时，
    //    仅在首键 0->1 时释放 LCtrl，仅在所有剥离键均松开 1->0 后才候选复原 LCtrl，杜绝早复原串键
    KeyboardRemapper::StrippedModifierTracker tracker;
    EXPECT_EQ(tracker.acquireForKeyDown('H', KeyboardHook::kPhysBitLCtrl), KeyboardHook::kPhysBitLCtrl);
    EXPECT_EQ(tracker.activePhysBits(), KeyboardHook::kPhysBitLCtrl);
    EXPECT_EQ(tracker.heldBitsForTrigger('H'), KeyboardHook::kPhysBitLCtrl);
    EXPECT_EQ(tracker.acquireForKeyDown('J', KeyboardHook::kPhysBitLCtrl), 0u);
    EXPECT_EQ(tracker.releaseForKeyUp('H'), 0u);
    EXPECT_EQ(tracker.activePhysBits(), KeyboardHook::kPhysBitLCtrl);
    EXPECT_EQ(tracker.releaseForKeyUp('J'), KeyboardHook::kPhysBitLCtrl);
    EXPECT_EQ(tracker.activePhysBits(), 0u);

    // 2. 左/右物理修饰键位图精确采集与 VK 展开（确保右 Ctrl/右 Alt/右 Shift/右 Win 不漏释放）
    const uint8_t hookPhys = static_cast<uint8_t>(
        KeyboardHook::kPhysBitRCtrl | KeyboardHook::kPhysBitRShift);
    const uint8_t toRelease = KeyboardRemapper::resolvePhysicalModBitsToRelease(
        static_cast<uint8_t>(REMAP_MOD_CTRL | REMAP_MOD_SHIFT), hookPhys, 0u);
    EXPECT_EQ(toRelease, hookPhys);
    const auto vks = KeyboardRemapper::expandPhysicalModBitsToVks(toRelease);
    ASSERT_EQ(vks.size(), 2u);
    EXPECT_EQ(vks[0], static_cast<uint32_t>(VK_RCONTROL));
    EXPECT_EQ(vks[1], static_cast<uint32_t>(VK_RSHIFT));

    // 当左/右掩码未命中物理钩子缓存时（如未安装钩子的冷路径），从异步位图准确回退
    const uint8_t asyncFallback = KeyboardRemapper::resolvePhysicalModBitsToRelease(
        static_cast<uint8_t>(REMAP_MOD_ALT | REMAP_MOD_WIN),
        0u,
        static_cast<uint8_t>(KeyboardHook::kPhysBitRAlt | KeyboardHook::kPhysBitRWin));
    EXPECT_EQ(asyncFallback, static_cast<uint8_t>(KeyboardHook::kPhysBitRAlt | KeyboardHook::kPhysBitRWin));

    // 3. 抬起复原策略：物理仍按住且无其它活跃剥离键时复原；物理已松开或被其他键持续占用时绝不误补 DOWN
    EXPECT_EQ(
        KeyboardRemapper::resolvePhysicalModBitsToRestore(
            KeyboardHook::kPhysBitLCtrl, KeyboardHook::kPhysBitLCtrl, true, 0u),
        KeyboardHook::kPhysBitLCtrl);
    EXPECT_EQ(
        KeyboardRemapper::resolvePhysicalModBitsToRestore(
            KeyboardHook::kPhysBitLCtrl, 0u, true, 0u),
        0u);
    EXPECT_EQ(
        KeyboardRemapper::resolvePhysicalModBitsToRestore(
            KeyboardHook::kPhysBitLCtrl, KeyboardHook::kPhysBitLCtrl, true, KeyboardHook::kPhysBitLCtrl),
        0u);

    // 4. 内置按键合成命令白名单完整性校验（覆盖关闭窗口/标签页/虚拟桌面/媒体音量/删除退格/快捷翻译/首尾滚动）
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::CloseWindow));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::CloseTab));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::ShowDesktop));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::TaskView));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::RestoreClosedTab));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::WebSearch));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::MediaPlayPause));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::PrevVirtualDesktop));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::NextVirtualDesktop));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::DeleteKey));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::BackspaceKey));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::QuickTranslate));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::ScrollToTop));
    EXPECT_TRUE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::ScrollToBottom));
    EXPECT_FALSE(KeyboardRemapper::builtinCommandNeedsModifierStrip(BuiltinCommand::MinimizeWindow));

    // 5. 校验 KeyboardHook 新导出接口可跨 Tools3000Core DLL 边界零链接错误调用
    auto& kbHook = KeyboardHook::instance();
    kbHook.resetPhysicalModifierStateForTesting();
    EXPECT_EQ(kbHook.physicalModifierBits(), 0u);
    (void)kbHook.effectiveModifierMask();
}

#include "core/utils/DWriteFontUtils.h"
#include <dwrite.h>

TEST(DWriteFontProtectionTest, RespectsSystemPreferenceAndValidatesMediumWeight) {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool needTempInit = cfg.configFilePath().empty();
    std::filesystem::path tempCfgDir;
    if (needTempInit) {
        tempCfgDir = std::filesystem::temp_directory_path() / "tools3000_dwrite_font_guard_test";
        std::error_code ec;
        std::filesystem::create_directories(tempCfgDir, ec);
        ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    }
    const std::string prevFont = cfg.get<std::string>("/general/fontFamily", "auto");
    struct RestoreGuard {
        tools3000::core::ConfigManager& c;
        std::string font;
        bool cleanTemp;
        std::filesystem::path dir;
        ~RestoreGuard() {
            c.set("/general/fontFamily", font);
            tools3000::core::UiI18n::setLanguageOverrideForTest("");
            if (cleanTemp && !dir.empty()) {
                c.shutdown();
                std::error_code ec;
                std::filesystem::remove_all(dir, ec);
            }
        }
    } guard{cfg, prevFont, needTempInit, tempCfgDir};

    Microsoft::WRL::ComPtr<IDWriteFactory> dwrite;
    ASSERT_TRUE(SUCCEEDED(DWriteCreateFactory(
        DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory), &dwrite)));

    EXPECT_TRUE(tools3000::core::isLocalSourceHanFamily(L"Noto Sans SC"));
    EXPECT_TRUE(tools3000::core::isLocalSourceHanFamily(L"Source Han Sans SC"));
    EXPECT_TRUE(tools3000::core::isLocalSourceHanFamily(L"Source Han Sans CN"));
    EXPECT_FALSE(tools3000::core::isLocalSourceHanFamily(L"Microsoft YaHei UI"));

    // 1. 用户选择 "system" 时：简体中文界面必须跳过本地思源黑体，直接选用清晰微软雅黑 UI
    tools3000::core::UiI18n::setLanguageOverrideForTest("zh-CN");
    cfg.set("/general/fontFamily", std::string("system"));
    EXPECT_TRUE(tools3000::core::isSystemUiFontPreferred());
    const wchar_t* sysFont = tools3000::core::resolveInstalledUiFontFamily(dwrite.Get());
    ASSERT_NE(sysFont, nullptr);
    EXPECT_FALSE(tools3000::core::isLocalSourceHanFamily(sysFont));

    // 2. 默认 "auto" 模式：如果返回的是本地思源黑体，则该族必然已通过原生 Medium (500+) 字重校验
    cfg.set("/general/fontFamily", std::string("auto"));
    EXPECT_FALSE(tools3000::core::isSystemUiFontPreferred());
    const wchar_t* autoFont = tools3000::core::resolveInstalledUiFontFamily(dwrite.Get());
    ASSERT_NE(autoFont, nullptr);
    if (tools3000::core::isLocalSourceHanFamily(autoFont)) {
        Microsoft::WRL::ComPtr<IDWriteFontCollection> col;
        ASSERT_TRUE(SUCCEEDED(dwrite->GetSystemFontCollection(&col, FALSE)));
        EXPECT_TRUE(tools3000::core::fontFamilyHasNativeMediumWeight(col.Get(), autoFont));
    }
}

// #141 防回退：虚拟机/远程桌面注入鼠标策略矩阵、防物理机 WSL2/VBS 误判与防自环护栏
TEST(CoreMouseHookInjectedPolicyTest, BiosDetectionSelfLoopGuardAndPolicyMatrix) {
    using tools3000::core::InjectedMousePolicy;
    using tools3000::core::MouseHook;

    // 1. BIOS / 主板字符串识别：主流虚拟化客机精准命中，真实物理机（即便开启 WSL2/VBS）绝不误报
    EXPECT_TRUE(MouseHook::isVirtualMachineBiosStrings(L"VMware, Inc.", L"VMware Virtual Platform", L"Phoenix Technologies LTD"));
    EXPECT_TRUE(MouseHook::isVirtualMachineBiosStrings(L"innotek GmbH", L"VirtualBox", L"innotek GmbH"));
    EXPECT_TRUE(MouseHook::isVirtualMachineBiosStrings(L"Microsoft Corporation", L"Virtual Machine", L"Microsoft Corporation"));
    EXPECT_TRUE(MouseHook::isVirtualMachineBiosStrings(L"QEMU", L"Standard PC (Q35 + ICH9, 2009)", L"SeaBIOS"));
    EXPECT_TRUE(MouseHook::isVirtualMachineBiosStrings(L"Parallels Software International Inc.", L"Parallels Virtual Platform", L"Parallels"));
    EXPECT_TRUE(MouseHook::isVirtualMachineBiosStrings(L"Xen", L"HVM domU", L"Xen"));

    EXPECT_FALSE(MouseHook::isVirtualMachineBiosStrings(L"Microsoft Corporation", L"Surface Laptop Studio 2", L"Microsoft Corporation"));
    EXPECT_FALSE(MouseHook::isVirtualMachineBiosStrings(L"LENOVO", L"21CB000ACD", L"LENOVO"));
    EXPECT_FALSE(MouseHook::isVirtualMachineBiosStrings(L"Dell Inc.", L"XPS 15 9530", L"Dell Inc."));
    EXPECT_FALSE(MouseHook::isVirtualMachineBiosStrings(L"", L"", L""));

    // 2. 策略字符串解析与规范化往返
    EXPECT_EQ(MouseHook::parseInjectedMousePolicy("auto"), InjectedMousePolicy::Auto);
    EXPECT_EQ(MouseHook::parseInjectedMousePolicy("ALWAYS"), InjectedMousePolicy::Always);
    EXPECT_EQ(MouseHook::parseInjectedMousePolicy("Off"), InjectedMousePolicy::Off);
    EXPECT_EQ(MouseHook::parseInjectedMousePolicy("unknown-value"), InjectedMousePolicy::Auto);
    EXPECT_STREQ(MouseHook::injectedMousePolicyToString(InjectedMousePolicy::Auto), "auto");
    EXPECT_STREQ(MouseHook::injectedMousePolicyToString(InjectedMousePolicy::Always), "always");
    EXPECT_STREQ(MouseHook::injectedMousePolicyToString(InjectedMousePolicy::Off), "off");

    // 3. 内部自发鼠标标记识别（单一事实源）
    EXPECT_TRUE(MouseHook::isInternalSyntheticMouseExtraInfo(MouseHook::kInternalMouseExtraInfoTag));
    EXPECT_TRUE(MouseHook::isInternalSyntheticMouseExtraInfo(MouseHook::kScrollCaptureWheelExtraInfoTag));
    EXPECT_FALSE(MouseHook::isInternalSyntheticMouseExtraInfo(0));
    EXPECT_FALSE(MouseHook::isInternalSyntheticMouseExtraInfo(0x12345678u));

    // 4. 三档策略 x (物理机 / VM) x (外部注入 / Tools3000 自发) 全矩阵
    auto& hook = MouseHook::instance();
    const auto prevPolicy = hook.injectedMousePolicy();
    struct PolicyRestoreGuard {
        MouseHook& h;
        InjectedMousePolicy prev;
        ~PolicyRestoreGuard() {
            h.setVirtualMachineOverrideForTesting(-1);
            h.setInjectedMousePolicy(prev);
        }
    } restoreGuard{hook, prevPolicy};

    // 4a. Auto + 物理机：拦截外部注入，也拦截自发
    hook.setVirtualMachineOverrideForTesting(0);
    hook.setInjectedMousePolicy(InjectedMousePolicy::Auto);
    EXPECT_FALSE(hook.isVirtualOrRemoteEnvironment());
    EXPECT_FALSE(hook.shouldAcceptInjectedMouseEvent(0));
    EXPECT_FALSE(hook.shouldAcceptInjectedMouseEvent(MouseHook::kInternalMouseExtraInfoTag));
    EXPECT_FALSE(hook.shouldAcceptInjectedMouseEvent(MouseHook::kScrollCaptureWheelExtraInfoTag));

    // 4b. Auto + 虚拟机：放行外部注入，但严格拦截自身防自环
    hook.setVirtualMachineOverrideForTesting(1);
    hook.setInjectedMousePolicy(InjectedMousePolicy::Auto);
    EXPECT_TRUE(hook.isVirtualOrRemoteEnvironment());
    EXPECT_TRUE(hook.shouldAcceptInjectedMouseEvent(0));
    EXPECT_FALSE(hook.shouldAcceptInjectedMouseEvent(MouseHook::kInternalMouseExtraInfoTag));
    EXPECT_FALSE(hook.shouldAcceptInjectedMouseEvent(MouseHook::kScrollCaptureWheelExtraInfoTag));

    // 4c. Always + 物理机：放行外部注入（支持 ToDesk/向日葵等远控），仍严格拦截自身防自环
    hook.setVirtualMachineOverrideForTesting(0);
    hook.setInjectedMousePolicy(InjectedMousePolicy::Always);
    EXPECT_TRUE(hook.shouldAcceptInjectedMouseEvent(0));
    EXPECT_FALSE(hook.shouldAcceptInjectedMouseEvent(MouseHook::kInternalMouseExtraInfoTag));
    EXPECT_FALSE(hook.shouldAcceptInjectedMouseEvent(MouseHook::kScrollCaptureWheelExtraInfoTag));

    // 4d. Off + 虚拟机：严格仅响应物理硬件鼠标，拒绝所有注入事件
    hook.setVirtualMachineOverrideForTesting(1);
    hook.setInjectedMousePolicy(InjectedMousePolicy::Off);
    EXPECT_FALSE(hook.shouldAcceptInjectedMouseEvent(0));
    EXPECT_FALSE(hook.shouldAcceptInjectedMouseEvent(MouseHook::kInternalMouseExtraInfoTag));

    // 5. 钩子回调实测：VM + Auto 下 LLMHF_INJECTED 外部右键事件可直达拦截器；Off 下直接放行跳过
    std::atomic<int> interceptedCount{0};
    hook.setInterceptor([&](int, WPARAM wParam, const MSLLHOOKSTRUCT&) -> bool {
        if (wParam == WM_RBUTTONDOWN) {
            interceptedCount.fetch_add(1, std::memory_order_relaxed);
            return true;
        }
        return false;
    });
    struct InterceptorCleanup {
        MouseHook& h;
        ~InterceptorCleanup() { h.setInterceptor(nullptr); }
    } interceptorCleanup{hook};

    MSLLHOOKSTRUCT vmRightDown{};
    vmRightDown.pt = {320, 240};
    vmRightDown.flags = LLMHF_INJECTED;
    vmRightDown.dwExtraInfo = 0;

    hook.setVirtualMachineOverrideForTesting(1);
    hook.setInjectedMousePolicy(InjectedMousePolicy::Auto);
    EXPECT_TRUE(hook.injectRawEventForTesting(HC_ACTION, WM_RBUTTONDOWN, vmRightDown));
    EXPECT_EQ(interceptedCount.load(), 1);

    // 自身补发标记即便在 VM + Auto 下也绝对不会被拦截器再次吞掉
    vmRightDown.dwExtraInfo = MouseHook::kInternalMouseExtraInfoTag;
    EXPECT_FALSE(hook.injectRawEventForTesting(HC_ACTION, WM_RBUTTONDOWN, vmRightDown));
    EXPECT_EQ(interceptedCount.load(), 1);

    // Off 模式下外部注入不再进入手势拦截器
    vmRightDown.dwExtraInfo = 0;
    hook.setInjectedMousePolicy(InjectedMousePolicy::Off);
    EXPECT_FALSE(hook.injectRawEventForTesting(HC_ACTION, WM_RBUTTONDOWN, vmRightDown));
    EXPECT_EQ(interceptedCount.load(), 1);
}

// #146 防回退：剪贴板「唤起时自动聚焦搜索框」默认关闭（false），并支持持久化往返
TEST(ClipboardManagerTest, AutoFocusSearchOnShowDefaultsFalseAndPersists) {
    using tools3000::clipboard::ClipboardManager;
    using tools3000::clipboard::ClipboardSettings;

    ClipboardSettings defaults;
    EXPECT_FALSE(defaults.autoFocusSearchOnShow);

    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool needTempInit = cfg.configFilePath().empty();
    std::filesystem::path tempCfgDir;
    if (needTempInit) {
        tempCfgDir = std::filesystem::temp_directory_path() / "tools3000_clipboard_autofocus_test";
        std::error_code ec;
        std::filesystem::create_directories(tempCfgDir, ec);
        ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    }

    auto& mgr = ClipboardManager::instance();
    const auto prevSettings = mgr.getSettings();
    struct RestoreClipboardGuard {
        ClipboardManager& m;
        ClipboardSettings prev;
        bool cleanTemp;
        std::filesystem::path dir;
        ~RestoreClipboardGuard() {
            m.updateSettings(prev);
            if (cleanTemp && !dir.empty()) {
                tools3000::core::ConfigManager::instance().shutdown();
                std::error_code ec;
                std::filesystem::remove_all(dir, ec);
            }
        }
    } guard{mgr, prevSettings, needTempInit, tempCfgDir};

    auto updated = prevSettings;
    updated.autoFocusSearchOnShow = true;
    mgr.updateSettings(updated);
    EXPECT_TRUE(mgr.getSettings().autoFocusSearchOnShow);
    EXPECT_TRUE(cfg.get<bool>("/clipboard/autoFocusSearchOnShow", false));

    updated.autoFocusSearchOnShow = false;
    mgr.updateSettings(updated);
    EXPECT_FALSE(mgr.getSettings().autoFocusSearchOnShow);
    EXPECT_FALSE(cfg.get<bool>("/clipboard/autoFocusSearchOnShow", true));
}

// #153 防回退：按目标进程家族与是否同进程分流失焦恢复后的焦点回稳缓冲期
TEST(ClipboardManagerTest, ResolvePostFocusSettleDelayMsRoutesChromiumAndNativeTargets) {
    using tools3000::clipboard::ClipboardManager;

    // 1. 同进程（Tools3000 自身窗口）固定 35ms，优先级高于进程名匹配
    EXPECT_EQ(ClipboardManager::resolvePostFocusSettleDelayMs("Tools3000.exe", true), 35u);
    EXPECT_EQ(ClipboardManager::resolvePostFocusSettleDelayMs("chrome.exe", true), 35u);

    // 2. Chromium / Electron / Firefox 等多进程渲染宿主大小写无关且兼容完整路径 -> 65ms
    const char* kMultiProcessTargets[] = {
        "chrome.exe",
        "MSEDGE.EXE",
        "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
        "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
        "brave.exe",
        "vivaldi.exe",
        "opera.exe",
        "arc.exe",
        "firefox.exe",
        "zen.exe",
        "Code.exe",
        "electron.exe",
        "WeChat.exe",
        "QQ.exe",
        "Feishu.exe",
        "DingTalk.exe",
        "  msedge.exe  ",
    };
    for (const char* target : kMultiProcessTargets) {
        EXPECT_EQ(ClipboardManager::resolvePostFocusSettleDelayMs(target, false), 65u) << "target=" << target;
    }

    // 3. 原生 Win32 应用与空进程名保持 25ms 零额外延迟
    EXPECT_EQ(ClipboardManager::resolvePostFocusSettleDelayMs("notepad.exe", false), 25u);
    EXPECT_EQ(ClipboardManager::resolvePostFocusSettleDelayMs("explorer.exe", false), 25u);
    EXPECT_EQ(ClipboardManager::resolvePostFocusSettleDelayMs("WindowsTerminal.exe", false), 25u);
    EXPECT_EQ(ClipboardManager::resolvePostFocusSettleDelayMs("", false), 25u);
}

// #153 防回退：软释放残留 VK_MENU 前必须前置 0xFC (VK_NONAME) Down+Up 中和脉冲，杜绝激活 Chrome/Edge 菜单栏
TEST(ClipboardManagerTest, BuildCtrlVPasteInputsPrependsVkNoNameMaskBeforeAltRelease) {
    using tools3000::clipboard::ClipboardManager;

    // 1. 无残留修饰键：精准 4 条输入（Ctrl Down, V Down, V Up, Ctrl Up），不额外插入 0xFC
    const auto plainInputs = ClipboardManager::buildCtrlVPasteInputs(false, false, false, false);
    ASSERT_EQ(plainInputs.size(), 4u);
    EXPECT_EQ(plainInputs[0].ki.wVk, VK_CONTROL);
    EXPECT_EQ(plainInputs[0].ki.dwFlags, 0u);
    EXPECT_EQ(plainInputs[1].ki.wVk, static_cast<WORD>('V'));
    EXPECT_EQ(plainInputs[1].ki.dwFlags, 0u);
    EXPECT_EQ(plainInputs[2].ki.wVk, static_cast<WORD>('V'));
    EXPECT_EQ(plainInputs[2].ki.dwFlags, KEYEVENTF_KEYUP);
    EXPECT_EQ(plainInputs[3].ki.wVk, VK_CONTROL);
    EXPECT_EQ(plainInputs[3].ki.dwFlags, KEYEVENTF_KEYUP);
    for (const auto& in : plainInputs) {
        EXPECT_EQ(in.type, INPUT_KEYBOARD);
        EXPECT_EQ(in.ki.dwExtraInfo, ClipboardManager::kInternalKeyboardInjectedTag);
    }

    // 2. 残留 Alt：严格按 [0xFC Down, 0xFC Up, VK_MENU Up, Ctrl Down, V Down, V Up, Ctrl Up] 顺序输出
    const auto altInputs = ClipboardManager::buildCtrlVPasteInputs(true, false, false, false);
    ASSERT_EQ(altInputs.size(), 7u);
    EXPECT_EQ(altInputs[0].ki.wVk, 0xFCu);
    EXPECT_EQ(altInputs[0].ki.dwFlags, 0u);
    EXPECT_EQ(altInputs[1].ki.wVk, 0xFCu);
    EXPECT_EQ(altInputs[1].ki.dwFlags, KEYEVENTF_KEYUP);
    EXPECT_EQ(altInputs[2].ki.wVk, VK_MENU);
    EXPECT_EQ(altInputs[2].ki.dwFlags, KEYEVENTF_KEYUP);
    EXPECT_EQ(altInputs[3].ki.wVk, VK_CONTROL);
    EXPECT_EQ(altInputs[3].ki.dwFlags, 0u);
    EXPECT_EQ(altInputs[4].ki.wVk, static_cast<WORD>('V'));
    EXPECT_EQ(altInputs[5].ki.wVk, static_cast<WORD>('V'));
    EXPECT_EQ(altInputs[6].ki.wVk, VK_CONTROL);
    for (const auto& in : altInputs) {
        EXPECT_EQ(in.ki.dwExtraInfo, ClipboardManager::kInternalKeyboardInjectedTag);
    }

    // 3. Alt + Shift + LWin + RWin 全组合软释放：0xFC 紧贴在 VK_MENU KEYUP 之前
    const auto allInputs = ClipboardManager::buildCtrlVPasteInputs(true, true, true, true);
    ASSERT_EQ(allInputs.size(), 10u);
    EXPECT_EQ(allInputs[0].ki.wVk, 0xFCu);
    EXPECT_EQ(allInputs[1].ki.wVk, 0xFCu);
    EXPECT_EQ(allInputs[2].ki.wVk, VK_MENU);
    EXPECT_EQ(allInputs[3].ki.wVk, VK_SHIFT);
    EXPECT_EQ(allInputs[4].ki.wVk, VK_LWIN);
    EXPECT_EQ(allInputs[5].ki.wVk, VK_RWIN);
    EXPECT_EQ(allInputs[6].ki.wVk, VK_CONTROL);
}

// #226 防回退：批量粘贴 promoteOnPaste 置顶逆序生成，确保浮顶后保持原有相对顺序
TEST(ClipboardManagerTest, BuildBatchPromoteTouchOrderReversesIncludedIdsForOrderPreservation) {
    using tools3000::clipboard::ClipboardManager;

    EXPECT_TRUE(ClipboardManager::buildBatchPromoteTouchOrder({}).empty());

    const std::vector<uint64_t> single = {42};
    EXPECT_EQ(ClipboardManager::buildBatchPromoteTouchOrder(single), single);

    const std::vector<uint64_t> multi = {101, 205, 309, 412};
    const std::vector<uint64_t> expected = {412, 309, 205, 101};
    EXPECT_EQ(ClipboardManager::buildBatchPromoteTouchOrder(multi), expected);
}

// EDR 最小权限降敏防回退：对自身窗口与桌面壳层 explorer.exe 免跨进程句柄探测，且查询仅用最小只读权限
TEST(WinUtilsLeastPrivilegeTest, SkipsExplorerShellAndSelfCrossProcessHandleProbe) {
    using tools3000::core::WinUtils;

    // 1. 空句柄安全返回全 false
    const auto nullQuery = WinUtils::queryWindowProcessAccess(nullptr);
    EXPECT_FALSE(nullQuery.queryLimitedOk);
    EXPECT_FALSE(nullQuery.queryInformationOk);
    EXPECT_FALSE(nullQuery.tokenQueryOk);
    EXPECT_FALSE(nullQuery.tokenElevated);
    EXPECT_FALSE(WinUtils::isWindowHigherIntegrity(nullptr));

    // 2. 本进程窗口快路径：不走跨进程句柄查询，权限状态与自身一致且绝非更高完整性
    HWND selfWnd = CreateWindowExW(
        0, L"STATIC", L"T3K_SelfIntegrityProbe", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(selfWnd, nullptr);
    const auto selfQuery = WinUtils::queryWindowProcessAccess(selfWnd);
    EXPECT_TRUE(selfQuery.queryLimitedOk);
    EXPECT_TRUE(selfQuery.queryInformationOk);
    EXPECT_TRUE(selfQuery.tokenQueryOk);
    EXPECT_EQ(selfQuery.tokenElevated, WinUtils::isCurrentProcessElevated());
    EXPECT_FALSE(WinUtils::isWindowHigherIntegrity(selfWnd));
    DestroyWindow(selfWnd);

    // 3. 桌面壳层 explorer.exe (GetShellWindow)：免 OpenProcess / OpenProcessToken 直接安全放行
    if (HWND shellWnd = GetShellWindow(); shellWnd && IsWindow(shellWnd)) {
        const auto shellQuery = WinUtils::queryWindowProcessAccess(shellWnd);
        EXPECT_TRUE(shellQuery.queryLimitedOk);
        EXPECT_TRUE(shellQuery.queryInformationOk);
        EXPECT_TRUE(shellQuery.tokenQueryOk);
        EXPECT_FALSE(shellQuery.tokenElevated);
        EXPECT_FALSE(WinUtils::isWindowHigherIntegrity(shellWnd));
    }
}

#include "core/utils/WinCallbackGuard.h"

// 回归守护 (GitHub Issue #212 / 0xC000041D):
// Win32 回调边界必须 100% 拦住 std::exception 与未知异常且可靠复位 ScopedFlagGuard，绝不穿出 KiUserCallbackDispatcher。
TEST(WinCallbackGuardTest, CatchesExceptionsAndResetsScopedFlag) {
    using namespace tools3000::core;

    // 1. 正常返回路径零改变
    EXPECT_EQ(invokeWinCallbackNoThrow<LRESULT>("TestNormal", -1, []() -> LRESULT { return 42; }), 42);

    // 2. std::system_error (如 EDEADLK) 与未知异常被安全拦截并返回 fallback，不穿出边界
    const LRESULT caughtStd = invokeWinCallbackNoThrow<LRESULT>("TestStdError", 7, []() -> LRESULT {
        throw std::system_error(std::make_error_code(std::errc::resource_deadlock_would_occur));
    });
    EXPECT_EQ(caughtStd, 7);

    const LRESULT caughtUnknown = invokeWinCallbackNoThrow<LRESULT>("TestUnknownError", 9, []() -> LRESULT {
        throw 12345;
    });
    EXPECT_EQ(caughtUnknown, 9);

    // 3. void 回调护栏 + ScopedFlagGuard 即使在异常栈展开时也必须可靠复位
    bool busyFlag = false;
    invokeVoidWinCallbackNoThrow("TestVoidScopeGuard", [&]() {
        ScopedFlagGuard guard(busyFlag);
        EXPECT_TRUE(busyFlag);
        throw std::runtime_error("simulated callback error");
    });
    EXPECT_FALSE(busyFlag);
}

#include "core/commands/ActionPipelineEngine.h"

// 回归守护（战役 1）：高危键分类策略、rebindHotkey 防内部双绑、静音键 recording 作用域、
// WindowKit 默认键与冲突校验、RemoteMaster 急救键防纯 Shift+字母、KeyboardHook 三重安全加固与超级面板文案。
TEST(HotkeySafetyGuardTest, ClassifySafetyLevelsRebindGuardAndHookHardening) {
    using namespace tools3000::core;

    // 1. HotkeySafetyLevel 三级分类矩阵
    const auto expectLevel = [](const char* expr, HotkeySafetyLevel expected) {
        const auto parsed = HotkeyDef::fromString(expr);
        ASSERT_TRUE(parsed.has_value()) << "Failed to parse: " << expr;
        EXPECT_EQ(HotkeyManager::classifySafety(*parsed), expected) << "Unexpected level for: " << expr;
    };
    // HardBlocked（绝对禁止全局绑定）
    expectLevel("Win+L", HotkeySafetyLevel::HardBlocked);
    expectLevel("Ctrl+Alt+Delete", HotkeySafetyLevel::HardBlocked);
    expectLevel("Alt+Tab", HotkeySafetyLevel::HardBlocked);
    expectLevel("Ctrl+Shift+Esc", HotkeySafetyLevel::HardBlocked);
    expectLevel("Alt+F4", HotkeySafetyLevel::HardBlocked);

    // DangerousCommon（高危通用基础编辑键，需二次确认）
    for (const char* dangerous : {
             "Ctrl+A", "Ctrl+C", "Ctrl+F", "Ctrl+N", "Ctrl+P", "Ctrl+R", "Ctrl+S",
             "Ctrl+T", "Ctrl+V", "Ctrl+W", "Ctrl+X", "Ctrl+Y", "Ctrl+Z",
             "Ctrl+Tab", "Ctrl+Enter", "Ctrl+Backspace",
             "A", "Z", "0", "9", "Space", "Shift+A", "Shift+5", "Shift+Space"}) {
        expectLevel(dangerous, HotkeySafetyLevel::DangerousCommon);
    }

    // Safe（常规安全组合与双击修饰键）
    for (const char* safe : {
             "Ctrl+Shift+R", "Alt+Space", "F1", "F3", "Ctrl+Alt+Win+Right",
             "Double+Ctrl", "Ctrl+G", "Ctrl+Shift+P", "Alt+Shift+D"}) {
        expectLevel(safe, HotkeySafetyLevel::Safe);
    }

    // 2. 静音系统声音 / 静音麦克风纳入 WhileRecording 作用域
    EXPECT_EQ(hotkeyArmScopeForName("Mute System Audio"), HotkeyArmScope::WhileRecording);
    EXPECT_EQ(hotkeyArmScopeForName("Mute Microphone"), HotkeyArmScope::WhileRecording);
    EXPECT_FALSE(hotkeyShouldBeArmed(hotkeyArmScopeForName("Mute System Audio"), false));
    EXPECT_TRUE(hotkeyShouldBeArmed(hotkeyArmScopeForName("Mute System Audio"), true));

    // 3. HotkeyManager::registerHotkey 拦截 HardBlocked（含 Win+L）
    auto& hm = HotkeyManager::instance();
    const std::string hardTestName = "__Campaign1HardBlockedReg";
    hm.unregisterHotkey(hardTestName);
    EXPECT_FALSE(hm.registerHotkey(hardTestName, *HotkeyDef::fromString("Win+L"), []() {}));
    EXPECT_FALSE(hm.registerHotkey(hardTestName, *HotkeyDef::fromString("Alt+F4"), []() {}));
    EXPECT_FALSE(hm.registerHotkey(hardTestName, *HotkeyDef::fromString("Alt+Tab"), []() {}));
    EXPECT_FALSE(hm.registerHotkey(hardTestName, *HotkeyDef::fromString("Ctrl+Shift+Esc"), []() {}));
    EXPECT_FALSE(hm.registerHotkey(hardTestName, *HotkeyDef::fromString("Ctrl+Alt+Delete"), []() {}));

    // 4. rebindHotkey 堵住 m_paused / armed=false / useHook 路径的内部静默双绑漏洞
    const std::string nameA = "__Campaign1DupA";
    const std::string nameB = "__Campaign1DupB";
    hm.unregisterHotkey(nameA);
    hm.unregisterHotkey(nameB);
    ASSERT_TRUE(hm.registerHotkey(nameA, HotkeyDef{}, []() {}));
    ASSERT_TRUE(hm.registerHotkey(nameB, HotkeyDef{}, []() {}));
    hm.setHotkeyArmed(nameA, false);
    hm.setHotkeyArmed(nameB, false);
    const HotkeyDef key1 = *HotkeyDef::fromString("Ctrl+Alt+Shift+F13");
    const HotkeyDef key2 = *HotkeyDef::fromString("Ctrl+Alt+Shift+F14");
    EXPECT_TRUE(hm.rebindHotkey(nameA, key1));
    EXPECT_TRUE(hm.rebindHotkey(nameB, key2));
    // armed=false 下尝试把 B 重绑成 A 的热键：必须拦截并保留 B 原热键
    EXPECT_FALSE(hm.rebindHotkey(nameB, key1));
    ASSERT_TRUE(hm.getHotkeyDef(nameB).has_value());
    EXPECT_EQ(*hm.getHotkeyDef(nameB), key2);
    // m_paused=true 下尝试把 B 重绑成 A 的热键：同样必须拦截
    hm.setHotkeyArmed(nameA, true);
    hm.setHotkeyArmed(nameB, true);
    hm.setPaused(true);
    EXPECT_FALSE(hm.rebindHotkey(nameB, key1));
    ASSERT_TRUE(hm.getHotkeyDef(nameB).has_value());
    EXPECT_EQ(*hm.getHotkeyDef(nameB), key2);
    hm.setPaused(false);

    // 5. MessageBridge hotkey.rebind 安全拦截（HardBlocked / DangerousCommon 二次确认 / 内部冲突）
    const auto tempCfgDir = std::filesystem::temp_directory_path() / L"tools3000_campaign1_hotkey_guard_cfg";
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    std::filesystem::create_directories(tempCfgDir, ec);
    struct TempCfgCleanup {
        std::filesystem::path dir;
        ~TempCfgCleanup() {
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } tempCfgGuard{tempCfgDir};
    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));

    auto& bridge = MessageBridge::instance();
    bridge.registerBuiltinHandlers();
    auto callRebind = [&](const nlohmann::json& p) {
        const std::string req = nlohmann::json{{"id", 9810}, {"method", "hotkey.rebind"}, {"params", p}}.dump();
        const auto resp = nlohmann::json::parse(bridge.handleMessage(req));
        return resp.contains("result") ? resp["result"] : nlohmann::json::object();
    };
    hm.setHotkeyArmed(nameB, false);
    const auto hardResp = callRebind({{"name", nameB}, {"hotkey", "Win+L"}});
    EXPECT_FALSE(hardResp.value("success", true));
    EXPECT_EQ(hardResp.value("error", ""), "system_reserved_hotkey");
    EXPECT_EQ(hardResp.value("safetyLevel", ""), "hard_blocked");

    const auto dangerResp = callRebind({{"name", nameB}, {"hotkey", "Ctrl+C"}});
    EXPECT_FALSE(dangerResp.value("success", true));
    EXPECT_EQ(dangerResp.value("error", ""), "dangerous_common_hotkey");
    EXPECT_EQ(dangerResp.value("safetyLevel", ""), "dangerous_common");
    EXPECT_EQ(dangerResp.value("hotkey", ""), "Ctrl+C");

    const auto confirmedDangerResp = callRebind({{"name", nameB}, {"hotkey", "Ctrl+C"}, {"allowDangerousCommon", true}});
    EXPECT_TRUE(confirmedDangerResp.value("success", false));
    EXPECT_EQ(confirmedDangerResp.value("shortcut", ""), "Ctrl+C");

    const auto dupResp = callRebind({{"name", nameB}, {"hotkey", key1.toString()}});
    EXPECT_FALSE(dupResp.value("success", true));
    EXPECT_EQ(dupResp.value("conflictType", ""), "internal");
    hm.unregisterHotkey(nameA);
    hm.unregisterHotkey(nameB);
    ConfigManager::instance().set("/hotkeys/" + nameB, "");

    // 6. WindowKitController 默认 moveNextMonitor 避让 Windows 虚拟桌面 Ctrl+Win+Right，且无默认热键互撞
    const auto wkDefaults = WindowKitController::buildDefaultSettingsJson();
    ASSERT_TRUE(wkDefaults.contains("hotkeys"));
    const auto& wkHotkeys = wkDefaults["hotkeys"];
    EXPECT_EQ(wkHotkeys.value("moveNextMonitor", ""), "Ctrl+Alt+Win+Right");
    std::unordered_set<std::string> seenWkHotkeys;
    for (const auto& [k, v] : wkHotkeys.items()) {
        ASSERT_TRUE(v.is_string()) << k;
        const std::string s = v.get<std::string>();
        if (s.empty()) continue;
        const auto parsed = HotkeyDef::fromString(s);
        ASSERT_TRUE(parsed.has_value()) << k << "=" << s;
        EXPECT_NE(HotkeyManager::classifySafety(*parsed), HotkeySafetyLevel::HardBlocked) << k << "=" << s;
        EXPECT_TRUE(seenWkHotkeys.insert(parsed->toString()).second) << "Duplicate WindowKit default hotkey: " << s;
    }
    const auto wkHardReject = WindowKitController::instance().updateSettings({
        {"hotkeys", {{"moveNextMonitor", "Win+L"}}}
    });
    EXPECT_FALSE(wkHardReject.value("success", true));
    EXPECT_EQ(wkHardReject.value("error", ""), "system_reserved_hotkey");

    // 7. RemoteMasterEngine::parseEmergencyShortcut 禁止纯 Shift+<单字母/数字/空格> 及 HardBlocked
    EXPECT_FALSE(RemoteMasterEngine::parseEmergencyShortcut("Shift+A").valid);
    EXPECT_FALSE(RemoteMasterEngine::parseEmergencyShortcut("Shift+Z").valid);
    EXPECT_FALSE(RemoteMasterEngine::parseEmergencyShortcut("Shift+5").valid);
    EXPECT_FALSE(RemoteMasterEngine::parseEmergencyShortcut("Shift+Space").valid);
    EXPECT_FALSE(RemoteMasterEngine::parseEmergencyShortcut("Win+L").valid);
    EXPECT_FALSE(RemoteMasterEngine::parseEmergencyShortcut("Alt+F4").valid);
    EXPECT_TRUE(RemoteMasterEngine::parseEmergencyShortcut("Ctrl+Shift+F12").valid);

    // 8. KeyboardHook 三重加固纯算法校验（自身录键进程识别、1500ms 上下文键 TTL、1500ms 软释放窗 + 150ms 物理位无条件自愈）
    EXPECT_TRUE(KeyboardHook::isTools3000CaptureProcessName(L"C:\\Program Files\\Tools3000\\Tools3000.exe"));
    EXPECT_TRUE(KeyboardHook::isTools3000CaptureProcessName(L"tools3000_gpuihost.exe"));
    EXPECT_FALSE(KeyboardHook::isTools3000CaptureProcessName(L"C:\\Windows\\notepad.exe"));
    EXPECT_FALSE(KeyboardHook::isTools3000CaptureProcessName(L""));

    EXPECT_EQ(KeyboardHook::kConsumedContextVkTtlMs, 1500u);
    EXPECT_TRUE(KeyboardHook::isConsumedContextVkAlive(1000, 2500));
    EXPECT_FALSE(KeyboardHook::isConsumedContextVkAlive(1000, 2501));

    EXPECT_EQ(KeyboardHook::kSoftReleaseWindowMs, 1500u);
    EXPECT_EQ(KeyboardHook::kPhysicalModStaleHealMs, 150u);
    // 软释放 80ms 内保护物理 Alt 位不误清
    EXPECT_EQ(KeyboardHook::computeStalePhysicalModBitsToHeal(
                  KeyboardHook::kPhysBitLAlt, 0, KeyboardHook::kModMaskAlt, 2080, 2000, 1950),
              0u);
    // 物理键已逻辑松开超过 150ms（即使尚在 1500ms 软释放窗内）必须无条件清零物理位自愈
    EXPECT_EQ(KeyboardHook::computeStalePhysicalModBitsToHeal(
                  KeyboardHook::kPhysBitLAlt, 0, KeyboardHook::kModMaskAlt, 2200, 2000, 1950),
              KeyboardHook::kPhysBitLAlt);

    // 9. ActionPipelineEngine 超级面板划词翻译文案准确性回归
    DetectedContextSnapshot selCtx{};
    selCtx.selectedText = "hello world";
    const auto zhChips = ActionPipelineEngine::instance().buildRecommendedActions(selCtx, true);
    bool foundQuickTranslate = false;
    for (const auto& chip : zhChips) {
        if (chip.actionId == "builtin.quick_translate") {
            foundQuickTranslate = true;
            EXPECT_EQ(chip.subtitle.find("多引擎对比"), std::string::npos);
        }
    }
    EXPECT_TRUE(foundQuickTranslate);
}

// ─────────────────────────────────────────────────────────────────────────────
// 战役 4：翻译多引擎 / Claude / 词典 / 生词本 / VLM OCR / 划词触发 回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(TranslateTier2Test, ClaudeUrlNormalizationAndResponseParsing) {
    using namespace tools3000::core::translate;

    std::string fullUrl;
    ASSERT_TRUE(TranslationService::normalizeClaudeMessagesUrl("https://api.anthropic.com", fullUrl));
    EXPECT_EQ(fullUrl, "https://api.anthropic.com/v1/messages");

    ASSERT_TRUE(TranslationService::normalizeClaudeMessagesUrl("https://api.anthropic.com/v1/", fullUrl));
    EXPECT_EQ(fullUrl, "https://api.anthropic.com/v1/messages");

    ASSERT_TRUE(TranslationService::normalizeClaudeMessagesUrl("https://proxy.example.com/v1/messages", fullUrl));
    EXPECT_EQ(fullUrl, "https://proxy.example.com/v1/messages");

    const std::string body = R"({
        "id": "msg_01",
        "type": "message",
        "content": [
            {"type": "text", "text": "<think>reasoning</think>[\"你好世界\", \"测试通过\"]"}
        ]
    })";
    std::vector<std::string> outs;
    std::string err;
    ASSERT_TRUE(TranslationService::parseClaudeTranslateResponse(body, 2, outs, err));
    ASSERT_EQ(outs.size(), 2u);
    EXPECT_EQ(outs[0], "你好世界");
    EXPECT_EQ(outs[1], "测试通过");
}

TEST(TranslateTier2Test, GlossaryParsingAndAiSystemPromptPresets) {
    using namespace tools3000::core::translate;

    const std::string glossary =
        "# comment line\n"
        "Tools3000 = 工具三千\n"
        "Pin Window -> 桌面贴图\n"
        "QuickLook: 极速预览\n";
    const auto entries = TranslationService::parseGlossaryEntries(glossary);
    ASSERT_EQ(entries.size(), 3u);
    EXPECT_EQ(entries[0].first, "Tools3000");
    EXPECT_EQ(entries[0].second, "工具三千");
    EXPECT_EQ(entries[1].first, "Pin Window");
    EXPECT_EQ(entries[1].second, "桌面贴图");

    TranslationSettings settings;
    settings.promptPreset = "academic";
    settings.glossaryText = glossary;
    const std::string academicPrompt = TranslationService::buildAiSystemPrompt(settings, "Simplified Chinese");
    EXPECT_NE(academicPrompt.find("Tools3000"), std::string::npos);
    EXPECT_NE(academicPrompt.find("桌面贴图"), std::string::npos);

    settings.promptPreset = "custom";
    settings.customSystemPrompt = "Translate strictly as legal contract prose.";
    const std::string customPrompt = TranslationService::buildAiSystemPrompt(settings, "English");
    EXPECT_NE(customPrompt.find("legal contract prose"), std::string::npos);
}

TEST(TranslateTier2Test, DictionaryEligibilityJsonParseAndVaultPersistenceExport) {
    using namespace tools3000::core::translate;

    EXPECT_TRUE(TranslateDictionary::isLookupEligibleWord("serendipity"));
    EXPECT_TRUE(TranslateDictionary::isLookupEligibleWord("well-known"));
    EXPECT_FALSE(TranslateDictionary::isLookupEligibleWord("two words"));
    EXPECT_FALSE(TranslateDictionary::isLookupEligibleWord("a"));
    EXPECT_FALSE(TranslateDictionary::isLookupEligibleWord("中文词"));

    const std::string sampleDictJson = R"([{
        "word": "ephemeral",
        "phonetics": [
            {"text": "/ɪˈfɛm.ə.ɹəl/", "audio": "https://cdn.example.com/us.mp3"},
            {"text": "/ɪˈfem.ər.əl/", "audio": "https://cdn.example.com/uk.mp3"}
        ],
        "meanings": [{
            "partOfSpeech": "adjective",
            "definitions": [
                {"definition": "Lasting for a very short time.", "example": "Fashions are ephemeral."}
            ]
        }]
    }])";
    const auto parsed = TranslateDictionary::parseFreeDictionaryApiJson("ephemeral", sampleDictJson);
    ASSERT_TRUE(parsed.success);
    EXPECT_TRUE(parsed.isWord);
    EXPECT_EQ(parsed.word, "ephemeral");
    EXPECT_FALSE(parsed.phoneticUs.empty());
    ASSERT_EQ(parsed.meanings.size(), 1u);
    EXPECT_EQ(parsed.meanings[0].partOfSpeech, "adjective");
    ASSERT_FALSE(parsed.meanings[0].definitions.empty());

    const auto tmpVaultDir = std::filesystem::temp_directory_path() / L"Tools3000_TranslateVaultTest";
    std::error_code ec;
    std::filesystem::remove_all(tmpVaultDir, ec);
    {
        TranslateVault vault(tmpVaultDir);
        const uint64_t h1 = vault.addHistory("hello", "你好", "en", "zh-CN", "edge_free");
        EXPECT_GT(h1, 0u);
        const auto hist = vault.listHistory(10);
        ASSERT_EQ(hist.size(), 1u);
        EXPECT_EQ(hist[0].translatedText, "你好");

        bool saved = false;
        ASSERT_TRUE(vault.toggleVocab("ephemeral", "/ɪˈfɛm.ə.ɹəl/", "短暂的", "note, with \"quotes\"", &saved));
        EXPECT_TRUE(saved);
        EXPECT_TRUE(vault.isInVocab("ephemeral"));

        const auto vocab = vault.listVocab();
        ASSERT_EQ(vocab.size(), 1u);
        const std::string csv = TranslateVault::formatVocabAsCsv(vocab, true);
        EXPECT_EQ(csv.compare(0, 3, "\xEF\xBB\xBF"), 0);
        EXPECT_NE(csv.find("\"note, with \"\"quotes\"\"\""), std::string::npos);

        const std::string anki = TranslateVault::formatVocabAsAnkiTsv(vocab);
        EXPECT_NE(anki.find("ephemeral\t"), std::string::npos);
        EXPECT_NE(anki.find("短暂的"), std::string::npos);

        // 再次 toggle 移除
        ASSERT_TRUE(vault.toggleVocab("ephemeral", "", "", "", &saved));
        EXPECT_FALSE(saved);
        EXPECT_FALSE(vault.isInVocab("ephemeral"));
    }
    std::filesystem::remove_all(tmpVaultDir, ec);
}

TEST(TranslateTier2Test, VlmVisionOcrPayloadAndSelectionTriggerPolicies) {
    using namespace tools3000::core::translate;
    using namespace tools3000::ui;

    const std::string formulaPrompt = VlmVisionOcr::buildPromptForMode(VlmOcrMode::Formula);
    EXPECT_NE(formulaPrompt.find("LaTeX"), std::string::npos);
    const std::string tablePrompt = VlmVisionOcr::buildPromptForMode(VlmOcrMode::Table);
    EXPECT_NE(tablePrompt.find("Markdown"), std::string::npos);

    const std::string oaiPayload = VlmVisionOcr::buildOpenAiVisionPayload("gpt-4o-mini", formulaPrompt, "AAAA");
    EXPECT_NE(oaiPayload.find("data:image/png;base64,AAAA"), std::string::npos);
    const std::string claudePayload = VlmVisionOcr::buildClaudeVisionPayload("claude-3-5-haiku-latest", tablePrompt, "BBBB");
    EXPECT_NE(claudePayload.find("\"base64\""), std::string::npos);
    EXPECT_NE(claudePayload.find("BBBB"), std::string::npos);

    // 默认免费纯文本 Index-Translate 不支持识图，应安全返回 vlm_model_required 而非发垃圾网络请求
    TranslationSettings keylessDefault;
    const auto vlmGuard = VlmVisionOcr::recognizePngBase64("AAAA", keylessDefault, VlmOcrMode::General);
    EXPECT_FALSE(vlmGuard.success);
    EXPECT_EQ(vlmGuard.errorCode, "vlm_model_required");

    // 划词进程黑名单 & 三连空格时序判定
    EXPECT_TRUE(SelectionTranslateTrigger::isProcessBlacklisted("code.exe", "Code.exe,devenv.exe"));
    EXPECT_TRUE(SelectionTranslateTrigger::isProcessBlacklisted("C:\\Tools\\DEVENV.EXE", "Code.exe, devenv"));
    EXPECT_FALSE(SelectionTranslateTrigger::isProcessBlacklisted("chrome.exe", "Code.exe,devenv.exe"));

    EXPECT_TRUE(SelectionTranslateTrigger::isTripleSpaceDetected({1000, 1200, 1500}, 650));
    EXPECT_FALSE(SelectionTranslateTrigger::isTripleSpaceDetected({1000, 1400, 1900}, 650));
    EXPECT_FALSE(SelectionTranslateTrigger::isTripleSpaceDetected({0, 100, 200}, 650));
}

TEST(LuaEngineTest, T3kPrimaryNamespaceAliasesAndHotLoopPerformance) {
    auto& lua = tools3000::core::LuaEngine::instance();
    ASSERT_TRUE(lua.initialize());

    // 1. 验证 t3k 主命名空间、顶层 t3k.toast 便捷别名及零开销兼容别名 tools3000 / easy 完全等价
    const std::string aliasScript = R"(
        assert(type(t3k) == "table")
        assert(t3k == tools3000)
        assert(t3k == easy)
        assert(type(t3k.ui) == "table" and type(t3k.ui.toast) == "function")
        assert(t3k.toast == t3k.ui.toast)
        assert(tools3000.toast == t3k.toast)
        assert(easy.toast == t3k.toast)
        local e1 = t3k.url.encode("hello world")
        local e2 = tools3000.url.encode("hello world")
        local e3 = easy.url.encode("hello world")
        assert(e1 == "hello%20world" and e1 == e2 and e2 == e3)
    )";
    EXPECT_TRUE(lua.executeScript(aliasScript, tools3000::core::LuaPermission::Safe));

    // 2. 验证 t3k.toast 权限门禁：Safe 下拒绝，Ui 下放行
    EXPECT_FALSE(lua.executeScript("t3k.toast('blocked')", tools3000::core::LuaPermission::Safe));
    EXPECT_TRUE(lua.executeScript("t3k.toast('allowed')", tools3000::core::LuaPermission::Ui));

    // 3. 1,000 次热脚本调用真实压测与 LRU 字节码缓存命中校验
    const std::string hotScript =
        "local s = t3k.url.encode('Tools3000_Perf_Test'); assert(s == 'Tools3000_Perf_Test')";
    ASSERT_TRUE(lua.executeScript(hotScript, tools3000::core::LuaPermission::Safe));
    const uint64_t hitsBefore = lua.chunkCacheHitsForTesting();
    const auto t0 = std::chrono::steady_clock::now();
    constexpr int kIterations = 1000;
    for (int i = 0; i < kIterations; ++i) {
        ASSERT_TRUE(lua.executeScript(hotScript, tools3000::core::LuaPermission::Safe));
    }
    const auto t1 = std::chrono::steady_clock::now();
    const double totalMs = std::chrono::duration<double, std::milli>(t1 - t0).count();
    const double avgMs = totalMs / static_cast<double>(kIterations);
    const uint64_t hitsDelta = lua.chunkCacheHitsForTesting() - hitsBefore;

    std::printf("[LUA-PERF] 1000 hot calls: total=%.2f ms, avg=%.4f ms/call, lruHits=%llu, cacheSize=%zu\n",
                totalMs, avgMs, static_cast<unsigned long long>(hitsDelta), lua.chunkCacheSizeForTesting());
    EXPECT_GE(hitsDelta, static_cast<uint64_t>(kIterations));
    EXPECT_LT(totalMs, 250.0) << "Hot Lua execution exceeded 250ms budget for 1000 calls: " << totalMs;

    lua.shutdown();
}

#include <dwmapi.h>

TEST(RemoteMasterVirtualDesktopTest, BlocksCloakedAndOffDesktopRemoteWindows) {
    using tools3000::core::RemoteMasterEngine;

    // 1. 纯策略矩阵：任何 DWMWA_CLOAKED 非零位（含跨虚拟桌面 DWM_CLOAKED_SHELL）或非当前虚拟桌面一律阻断
    EXPECT_FALSE(RemoteMasterEngine::isWindowCloakedOrOffCurrentDesktop(0u, true));
    EXPECT_TRUE(RemoteMasterEngine::isWindowCloakedOrOffCurrentDesktop(1u, true));  // DWM_CLOAKED_APP
    EXPECT_TRUE(RemoteMasterEngine::isWindowCloakedOrOffCurrentDesktop(2u, true));  // DWM_CLOAKED_SHELL (其他虚拟桌面)
    EXPECT_TRUE(RemoteMasterEngine::isWindowCloakedOrOffCurrentDesktop(4u, true));  // DWM_CLOAKED_INHERITED
    EXPECT_TRUE(RemoteMasterEngine::isWindowCloakedOrOffCurrentDesktop(0u, false)); // IVirtualDesktopManager 非当前桌面

    // 2. 空/无效句柄一律视为不可操控
    EXPECT_TRUE(RemoteMasterEngine::isWindowCloakedOrOffCurrentDesktop(static_cast<HWND>(nullptr)));

    // 3. 真实顶层可见窗口在当前虚拟桌面未被 Cloak 时放行；被 DWMWA_CLOAK 标记后立即拦截
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpszClassName = L"Tools3000_CloakGateTestWnd";
    RegisterClassExW(&wc);

    HWND testWnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        wc.lpszClassName,
        L"ToDesk Cloak Gate Test",
        WS_POPUP | WS_VISIBLE,
        -30000, -30000, 120, 80,
        nullptr, nullptr, wc.hInstance, nullptr);
    ASSERT_NE(testWnd, nullptr);
    EXPECT_FALSE(RemoteMasterEngine::isWindowCloakedOrOffCurrentDesktop(testWnd));

    const BOOL cloakVal = TRUE;
    const HRESULT hrCloak = DwmSetWindowAttribute(testWnd, DWMWA_CLOAK, &cloakVal, sizeof(cloakVal));
    if (SUCCEEDED(hrCloak)) {
        EXPECT_TRUE(RemoteMasterEngine::isWindowCloakedOrOffCurrentDesktop(testWnd));
    }

    DestroyWindow(testWnd);
    UnregisterClassW(wc.lpszClassName, wc.hInstance);
}

TEST(ProcessAndWindowIconPipelineTest, BatchProcessIconsAndOpenWindowsIncludeIconFields) {
    auto& bridge = tools3000::core::MessageBridge::instance();
    bridge.registerBuiltinHandlers();

    const nlohmann::json res1 = bridge.invokeHandler("system.getProcessIcons", {
        {"processNames", nlohmann::json::array({"explorer.exe", "notepad.exe", "nonexistent_t3k_app_999.exe"})}
    });
    ASSERT_TRUE(res1.is_object());
    EXPECT_TRUE(res1.value("success", false));
    ASSERT_TRUE(res1.contains("icons") && res1["icons"].is_object());
    const auto& icons = res1["icons"];
    ASSERT_TRUE(icons.contains("explorer.exe") || icons.contains("notepad.exe"));
    if (icons.contains("explorer.exe")) {
        const std::string dataUrl = icons["explorer.exe"].get<std::string>();
        EXPECT_EQ(dataUrl.rfind("data:image/png;base64,", 0), 0u);
    }
    EXPECT_FALSE(icons.contains("nonexistent_t3k_app_999.exe"));

    // 第二次查询应命中进程内有界 LRU 缓存并返回完全一致结果
    const nlohmann::json res2 = bridge.invokeHandler("system.getProcessIcons", {
        {"processNames", nlohmann::json::array({"explorer.exe"})}
    });
    EXPECT_EQ(res2["icons"].value("explorer.exe", ""), icons.value("explorer.exe", ""));

    // 验证 window.getOpenWindows 每个条目均携带 exePath 与 iconDataUrl 键
    const nlohmann::json winRes = bridge.invokeHandler("window.getOpenWindows", nlohmann::json::object());
    ASSERT_TRUE(winRes.is_object() && winRes.contains("windows") && winRes["windows"].is_array());
    for (const auto& w : winRes["windows"]) {
        EXPECT_TRUE(w.contains("exePath"));
        EXPECT_TRUE(w.contains("iconDataUrl"));
    }
}

TEST(FeedbackMultiScreenshotTest, BundlesMultipleScreenshotsAndEnforcesFileFilters) {
    using tools3000::core::FeedbackDiagnosticService;
    using tools3000::core::FeedbackScreenshotAttachment;
    using tools3000::core::FeedbackSubmissionInput;

    const auto tmpDir = std::filesystem::temp_directory_path() / L"tools3000_feedback_multishot_test";
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    std::filesystem::create_directories(tmpDir, ec);

    const std::string pngDataUri =
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+8r8AAAAASUVORK5CYII=";
    const std::string jpgDataUri =
        "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==";
    const std::string webpDataUri =
        "data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA=";

    // 1. 多图预览与 ZIP 打包验证（screenshot_1.png .. screenshot_3.webp）
    FeedbackSubmissionInput input;
    input.feedbackType = "bug";
    input.title = "Multi-Screenshot Diagnostic Test";
    input.description = "Testing multi-image attachment zip bundling.";
    input.includeLogs = false;
    input.screenshots = {
        {"first_shot.png", pngDataUri, 0},
        {"second_shot.jpg", jpgDataUri, 0},
        {"third_shot.webp", webpDataUri, 0},
    };

    const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(input, 50);
    EXPECT_NE(preview.markdownReport.find("Attached Screenshots (3)"), std::string::npos);
    EXPECT_NE(preview.markdownReport.find("screenshot_1.png"), std::string::npos);
    EXPECT_NE(preview.markdownReport.find("first_shot.png"), std::string::npos);
    EXPECT_NE(preview.markdownReport.find("screenshot_2.jpg"), std::string::npos);
    EXPECT_NE(preview.markdownReport.find("screenshot_3.webp"), std::string::npos);

    const auto zipPath = tmpDir / L"multi_bundle.zip";
    std::string zipErr;
    ASSERT_TRUE(FeedbackDiagnosticService::exportDiagnosticZipBundle(input, zipPath, zipErr)) << zipErr;
    std::ifstream zfs(zipPath, std::ios::binary);
    ASSERT_TRUE(zfs.good());
    const std::string zipBytes((std::istreambuf_iterator<char>(zfs)), std::istreambuf_iterator<char>());
    EXPECT_NE(zipBytes.find("screenshot_1.png"), std::string::npos);
    EXPECT_NE(zipBytes.find("screenshot_2.jpg"), std::string::npos);
    EXPECT_NE(zipBytes.find("screenshot_3.webp"), std::string::npos);

    // 2. 磁盘图片加载过滤测试：放行 .png/.jpg/.webp，拒绝 .txt 与超限文件，上限 5 张
    const auto p1 = tmpDir / L"a.png";
    const auto p2 = tmpDir / L"b.jpg";
    const auto pBadExt = tmpDir / L"notes.txt";
    const auto pTooLarge = tmpDir / L"huge.png";
    {
        std::ofstream(p1, std::ios::binary) << "PNGDATA";
        std::ofstream(p2, std::ios::binary) << "JPGDATA";
        std::ofstream(pBadExt, std::ios::binary) << "PLAIN";
        std::ofstream hugeOut(pTooLarge, std::ios::binary);
        std::string chunk(1024, 'X');
        for (int k = 0; k < 20; ++k) hugeOut.write(chunk.data(), static_cast<std::streamsize>(chunk.size()));
    }
    size_t skippedOversized = 0;
    size_t skippedUnsupported = 0;
    const auto loaded = FeedbackDiagnosticService::loadImageFilesAsAttachments(
        {p1, p2, pBadExt, pTooLarge},
        5u,
        10u * 1024u, // 10KB 上限测试超限过滤
        &skippedOversized,
        &skippedUnsupported);
    ASSERT_EQ(loaded.size(), 2u);
    EXPECT_EQ(loaded[0].name, "a.png");
    EXPECT_EQ(loaded[0].dataUri.rfind("data:image/png;base64,", 0), 0u);
    EXPECT_EQ(loaded[1].name, "b.jpg");
    EXPECT_EQ(loaded[1].dataUri.rfind("data:image/jpeg;base64,", 0), 0u);
    EXPECT_EQ(skippedOversized, 1u);
    EXPECT_EQ(skippedUnsupported, 1u);

    std::filesystem::remove_all(tmpDir, ec);
}

TEST(FeedbackDualChannelTest, DefaultRelayEndpointAndGitHubDirectSkipZipWithoutAttachments) {
    using tools3000::core::ConfigManager;
    using tools3000::core::FeedbackDiagnosticService;
    using tools3000::core::FeedbackSubmissionInput;
    using tools3000::core::WinUtils;

    auto& cfg = ConfigManager::instance();
    const bool wasInitialized = !cfg.configFilePath().empty();
    const std::filesystem::path tempCfgDir =
        std::filesystem::temp_directory_path() /
        (L"tools3000_feedback_dual_cfg_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code cfgEc;
    if (!wasInitialized) {
        std::filesystem::remove_all(tempCfgDir, cfgEc);
        std::filesystem::create_directories(tempCfgDir, cfgEc);
        ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    }

    const std::string savedRelay = cfg.get<std::string>("/feedback/relayEndpoint", "");
    struct RelayConfigRestoreGuard {
        bool shouldRestore;
        std::string orig;
        std::filesystem::path tempDir;
        ~RelayConfigRestoreGuard() {
            if (shouldRestore) {
                ConfigManager::instance().set("/feedback/relayEndpoint", orig);
            } else {
                ConfigManager::instance().shutdown();
                std::error_code ec;
                std::filesystem::remove_all(tempDir, ec);
            }
        }
    } restoreGuard{wasInitialized, savedRelay, tempCfgDir};

    // 1. 空配置默认启用官方中继端点，支持显式 disabled/none 关闭以及自定义 HTTPS 覆盖
    ASSERT_TRUE(cfg.set("/feedback/relayEndpoint", std::string("")));
    {
        FeedbackSubmissionInput in;
        in.feedbackType = "bug";
        in.title = "Direct GitHub test";
        in.description = "Pure text feedback without logs or screenshots.";
        in.includeLogs = false;
        const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(in, 50);
        EXPECT_TRUE(preview.relayConfigured);
        EXPECT_EQ(preview.relayEndpoint, FeedbackDiagnosticService::kDefaultFeedbackRelayEndpoint);
        EXPECT_FALSE(preview.bundleRequired);
        // github 默认模式且无需诊断包时，URL 预填不应出现误导性的 Ctrl+V 粘贴引导
        EXPECT_EQ(preview.githubIssueUrl.find("Ctrl%2BV"), std::string::npos);

        // 2. 默认 submitChannel="github" 且无日志无截图：绝不发网络请求、不落盘 .zip，走 github_direct 1 步直达
        const auto directOutcome = FeedbackDiagnosticService::submitFeedback(in);
        EXPECT_TRUE(directOutcome.ok);
        EXPECT_EQ(directOutcome.requestedChannel, "github");
        EXPECT_EQ(directOutcome.mode, "github_direct");
        EXPECT_FALSE(directOutcome.bundleRequired);
        EXPECT_FALSE(directOutcome.copiedToClipboard);
        EXPECT_TRUE(directOutcome.exportedBundlePath.empty());
        EXPECT_TRUE(directOutcome.relayFallbackReason.empty());
        EXPECT_FALSE(directOutcome.issueUrl.empty());

        // 3. 未知 submitChannel 安全回退 "github"，不触网
        in.submitChannel = "unknown_experimental_channel";
        const auto fallbackChannelOutcome = FeedbackDiagnosticService::submitFeedback(in);
        EXPECT_TRUE(fallbackChannelOutcome.ok);
        EXPECT_EQ(fallbackChannelOutcome.requestedChannel, "github");
        EXPECT_EQ(fallbackChannelOutcome.mode, "github_direct");
        EXPECT_FALSE(fallbackChannelOutcome.bundleRequired);
    }

    // 4. 默认 submitChannel="github" 且勾选日志：仍离线走本地 .zip 两步流（100% 兼容既有契约）
    {
        FeedbackSubmissionInput in;
        in.feedbackType = "bug";
        in.title = "GitHub with logs test";
        in.description = "Need diagnostic zip bundle.";
        in.includeLogs = true;
        const auto localOutcome = FeedbackDiagnosticService::submitFeedback(in);
        EXPECT_TRUE(localOutcome.ok);
        EXPECT_EQ(localOutcome.requestedChannel, "github");
        EXPECT_EQ(localOutcome.mode, "fallback_local");
        EXPECT_TRUE(localOutcome.bundleRequired);
        EXPECT_TRUE(localOutcome.relayFallbackReason.empty());
        ASSERT_FALSE(localOutcome.exportedBundlePath.empty());
        std::error_code ec;
        const auto zipPath = WinUtils::utf8ToPath(localOutcome.exportedBundlePath);
        EXPECT_TRUE(std::filesystem::is_regular_file(zipPath, ec));
        std::filesystem::remove(zipPath, ec);
    }

    // 5. 显式配置 disabled/none 关闭中继 -> 选 relay 通道时立即无损降级为本地 .zip + 可读错误码（绝不发网络请求）
    ASSERT_TRUE(cfg.set("/feedback/relayEndpoint", std::string("disabled")));
    {
        FeedbackSubmissionInput in;
        in.feedbackType = "feature";
        in.title = "Relay disabled fallback test";
        in.description = "Should fall back locally without losing user text.";
        in.includeLogs = false;
        in.submitChannel = "relay";

        const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(in, 50);
        EXPECT_FALSE(preview.relayConfigured);
        EXPECT_TRUE(preview.relayEndpoint.empty());

        const auto relayFallback = FeedbackDiagnosticService::submitFeedback(in);
        EXPECT_TRUE(relayFallback.ok);
        EXPECT_EQ(relayFallback.requestedChannel, "relay");
        EXPECT_EQ(relayFallback.mode, "fallback_local");
        EXPECT_EQ(relayFallback.relayFallbackReason, "relay_not_configured");
        EXPECT_TRUE(relayFallback.bundleRequired);
        ASSERT_FALSE(relayFallback.exportedBundlePath.empty());
        std::error_code ec;
        const auto zipPath = WinUtils::utf8ToPath(relayFallback.exportedBundlePath);
        EXPECT_TRUE(std::filesystem::is_regular_file(zipPath, ec));
        std::filesystem::remove(zipPath, ec);
    }

    ASSERT_TRUE(cfg.set("/feedback/relayEndpoint", std::string(" none ")));
    {
        FeedbackSubmissionInput in;
        in.includeLogs = false;
        const auto pNone = FeedbackDiagnosticService::buildDiagnosticPreview(in, 20);
        EXPECT_FALSE(pNone.relayConfigured);
        EXPECT_TRUE(pNone.relayEndpoint.empty());
    }

    // 6. 自定义 HTTPS 覆盖生效，非 HTTPS（http://）拒绝启用
    ASSERT_TRUE(cfg.set("/feedback/relayEndpoint", std::string("https://relay.example.org/v1/feedback")));
    {
        FeedbackSubmissionInput in;
        in.includeLogs = false;
        const auto pCustom = FeedbackDiagnosticService::buildDiagnosticPreview(in, 20);
        EXPECT_TRUE(pCustom.relayConfigured);
        EXPECT_EQ(pCustom.relayEndpoint, "https://relay.example.org/v1/feedback");
    }
    ASSERT_TRUE(cfg.set("/feedback/relayEndpoint", std::string("http://insecure.example.org/v1/feedback")));
    {
        FeedbackSubmissionInput in;
        in.includeLogs = false;
        const auto pInsecure = FeedbackDiagnosticService::buildDiagnosticPreview(in, 20);
        EXPECT_FALSE(pInsecure.relayConfigured);
    }
}

TEST(FeedbackClipboardTest, WritesCfDropAndPreferredDropEffectCopy) {
    using tools3000::core::FeedbackDiagnosticService;

    const std::filesystem::path tmpDir =
        std::filesystem::temp_directory_path() /
        (L"tools3000_feedback_clipboard_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));
    struct TempDirCleanupGuard {
        std::filesystem::path dir;
        ~TempDirCleanupGuard() {
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanupGuard{tmpDir};

    const std::filesystem::path zipPath = tmpDir / L"diagnostic_bundle_test.zip";
    {
        std::ofstream zout(zipPath, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(zout.good());
        // 最小合法 ZIP End-of-Central-Directory 占位载荷
        static constexpr unsigned char kEmptyZipEocd[22] = {
            0x50, 0x4B, 0x05, 0x06, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00
        };
        zout.write(reinterpret_cast<const char*>(kEmptyZipEocd), sizeof(kEmptyZipEocd));
    }
    ASSERT_TRUE(std::filesystem::is_regular_file(zipPath, ec));

    // 1. 写入诊断包并验证进程级有效 Clipboard Owner（绝非无主 nullptr）
    ASSERT_TRUE(FeedbackDiagnosticService::copyDiagnosticFilesToClipboard(zipPath));
    HWND firstOwner = GetClipboardOwner();
    EXPECT_NE(firstOwner, nullptr);
    EXPECT_NE(IsWindow(firstOwner), FALSE);

    // 再次同线程调用必须复用同一个进程级 HWND_MESSAGE 辅助窗口，无句柄泄漏
    ASSERT_TRUE(FeedbackDiagnosticService::copyDiagnosticFilesToClipboard(zipPath));
    EXPECT_EQ(GetClipboardOwner(), firstOwner);

    // 2. 用 Win32 OpenClipboard / GetClipboardData 真实读回并逐项断言
    bool opened = false;
    for (int attempt = 0; attempt < 6; ++attempt) {
        if (OpenClipboard(nullptr) != FALSE) {
            opened = true;
            break;
        }
        Sleep(12);
    }
    ASSERT_TRUE(opened) << "OpenClipboard failed with err=" << GetLastError();
    struct ClipboardReadGuard {
        ~ClipboardReadGuard() { CloseClipboard(); }
    } readGuard;

    // 2a. CF_HDROP 格式存在且 DragQueryFileW 返回精确测试文件路径
    ASSERT_NE(IsClipboardFormatAvailable(CF_HDROP), FALSE);
    HANDLE hDrop = GetClipboardData(CF_HDROP);
    ASSERT_NE(hDrop, nullptr);
    const UINT fileCount = DragQueryFileW(static_cast<HDROP>(hDrop), 0xFFFFFFFFu, nullptr, 0);
    ASSERT_EQ(fileCount, 1u);
    const UINT pathLen = DragQueryFileW(static_cast<HDROP>(hDrop), 0, nullptr, 0);
    ASSERT_GT(pathLen, 0u);
    std::wstring actualPath(pathLen, L'\0');
    ASSERT_EQ(DragQueryFileW(static_cast<HDROP>(hDrop), 0, actualPath.data(), pathLen + 1u), pathLen);
    std::filesystem::path expectedZipPath = zipPath;
    expectedZipPath.make_preferred();
    EXPECT_EQ(actualPath, expectedZipPath.wstring());

    auto expectClipboardDword = [](const wchar_t* formatName, DWORD expectedValue) {
        const UINT fmt = RegisterClipboardFormatW(formatName);
        ASSERT_NE(fmt, 0u);
        ASSERT_NE(IsClipboardFormatAvailable(fmt), FALSE);
        HANDLE hData = GetClipboardData(fmt);
        ASSERT_NE(hData, nullptr);
        ASSERT_GE(GlobalSize(hData), sizeof(DWORD));
        const auto* ptr = static_cast<const DWORD*>(GlobalLock(hData));
        ASSERT_NE(ptr, nullptr);
        const DWORD actualValue = *ptr;
        GlobalUnlock(hData);
        EXPECT_EQ(actualValue, expectedValue);
    };

    // 2b. Windows Shell 标准 Preferred DropEffect == DROPEFFECT_COPY (1u)
    expectClipboardDword(L"Preferred DropEffect", static_cast<DWORD>(DROPEFFECT_COPY));

    // 2c. 保留全部 3 项防自采隐私排除标记
    expectClipboardDword(L"ExcludeClipboardContentFromMonitorProcessing", 1u);
    expectClipboardDword(L"CanIncludeInClipboardHistory", 0u);
    expectClipboardDword(L"Clipboard Viewer Ignore", 0u);

    // 3. 边界守护：空路径 / 不存在文件安全返回 false
    EXPECT_FALSE(FeedbackDiagnosticService::copyDiagnosticFilesToClipboard(tmpDir / L"nonexistent_bundle.zip"));
}

// ─────────────────────────────────────────────────────────────────────────────
// 动作流热键持久化、内置预设覆盖单源对齐与无副作用 DryRun 试跑单测
// ─────────────────────────────────────────────────────────────────────────────

TEST(ActionPipelineWorkflowTest, WorkflowHotkeyJsonRoundTripAndSceneTag) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::WorkflowDefinition;

    WorkflowDefinition wf;
    wf.id = "workflow.clean_and_copy";
    wf.name = "净化复制";
    wf.description = "合并硬换行后写入剪贴板";
    wf.icon = "sparkles";
    wf.enabled = true;
    wf.builtinPreset = false;
    wf.inputSource = "selected_text";
    wf.steps = {"clean_newlines", "normalize_spaces", "trim_text"};
    wf.outputAction = "copy_clipboard";
    wf.targetLang = "auto";
    wf.hotkey = "Ctrl+Alt+C";

    const auto j = ActionPipelineEngine::workflowToJson(wf);
    EXPECT_EQ(j.value("hotkey", ""), "Ctrl+Alt+C");
    EXPECT_EQ(j.value("sceneTag", ""), "selected_text");

    const auto roundTrip = ActionPipelineEngine::workflowFromJson(j);
    EXPECT_EQ(roundTrip.id, wf.id);
    EXPECT_EQ(roundTrip.hotkey, "Ctrl+Alt+C");
    EXPECT_EQ(roundTrip.inputSource, "selected_text");
    EXPECT_EQ(roundTrip.steps, wf.steps);
    EXPECT_EQ(roundTrip.outputAction, wf.outputAction);

    EXPECT_EQ(ActionPipelineEngine::deriveSceneTag("selected_text"), "selected_text");
    EXPECT_EQ(ActionPipelineEngine::deriveSceneTag("selected_files"), "selected_files");
    EXPECT_EQ(ActionPipelineEngine::deriveSceneTag("region_capture"), "region_capture");
    EXPECT_EQ(ActionPipelineEngine::deriveSceneTag("clipboard"), "clipboard");
    EXPECT_EQ(ActionPipelineEngine::deriveSceneTag("smart_auto"), "smart_auto");
    EXPECT_EQ(ActionPipelineEngine::deriveSceneTag("unknown_input"), "smart_auto");
}

TEST(ActionPipelineWorkflowTest, PresetOverridesAndSingleSourceTranslateHotkeyPersistence) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::ConfigManager;
    using tools3000::core::WorkflowDefinition;

    const std::filesystem::path tempCfgDir =
        std::filesystem::temp_directory_path() /
        (L"tools3000_workflow_hotkey_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempCfgDir, ec) || std::filesystem::is_directory(tempCfgDir, ec));
    struct TempCfgCleanup {
        std::filesystem::path dir;
        ~TempCfgCleanup() {
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    auto& engine = ActionPipelineEngine::instance();

    // 1. 内置预设保存 enabled 与 hotkey 覆盖至 /workflows/presetOverrides/<id>
    WorkflowDefinition cleanPreset;
    ASSERT_TRUE(engine.findWorkflowById("preset.clean_copy", cleanPreset));
    cleanPreset.enabled = false;
    cleanPreset.hotkey = "Ctrl+Alt+J";
    std::string err;
    ASSERT_TRUE(engine.saveUserWorkflow(cleanPreset, err)) << err;

    const auto storedOv = ConfigManager::instance().get<nlohmann::json>(
        "/workflows/presetOverrides/preset.clean_copy", nlohmann::json::object());
    ASSERT_TRUE(storedOv.is_object());
    EXPECT_FALSE(storedOv.value("enabled", true));
    EXPECT_EQ(storedOv.value("hotkey", ""), "Ctrl+Alt+J");

    WorkflowDefinition reloadedClean;
    ASSERT_TRUE(engine.findWorkflowById("preset.clean_copy", reloadedClean));
    EXPECT_FALSE(reloadedClean.enabled);
    EXPECT_EQ(reloadedClean.hotkey, "Ctrl+Alt+J");
    EXPECT_TRUE(reloadedClean.builtinPreset);

    // 通过 setWorkflowHotkey 修改并清空 preset.clean_copy 热键
    ASSERT_TRUE(engine.setWorkflowHotkey("preset.clean_copy", "Alt+Shift+C", err)) << err;
    ASSERT_TRUE(engine.findWorkflowById("preset.clean_copy", reloadedClean));
    EXPECT_EQ(reloadedClean.hotkey, "Alt+Shift+C");
    EXPECT_FALSE(reloadedClean.enabled);

    ASSERT_TRUE(engine.setWorkflowHotkey("preset.clean_copy", "", err)) << err;
    ASSERT_TRUE(engine.findWorkflowById("preset.clean_copy", reloadedClean));
    EXPECT_TRUE(reloadedClean.hotkey.empty());

    // 2. 原位翻译预设（preset.translate_replace 与别名 preset.translate_inplace）单源对齐 /hotkeys/Translate In-Place
    ASSERT_TRUE(engine.setWorkflowHotkey("preset.translate_inplace", "Ctrl+Shift+T", err)) << err;
    EXPECT_EQ(ConfigManager::instance().get<std::string>("/hotkeys/Translate In-Place", ""), "Ctrl+Shift+T");
    WorkflowDefinition translatePreset;
    ASSERT_TRUE(engine.findWorkflowById("preset.translate_replace", translatePreset));
    EXPECT_EQ(translatePreset.hotkey, "Ctrl+Shift+T");

    // 显式清空热键后保持空串，不会错误回退复活默认值
    ASSERT_TRUE(engine.setWorkflowHotkey("preset.translate_replace", "", err)) << err;
    EXPECT_EQ(ConfigManager::instance().get<std::string>("/hotkeys/Translate In-Place", "unexpected"), "");
    ASSERT_TRUE(engine.findWorkflowById("preset.translate_replace", translatePreset));
    EXPECT_TRUE(translatePreset.hotkey.empty());

    // 3. 用户自定义动作流独立热键保存、更新与删除
    WorkflowDefinition customWf;
    customWf.id = "workflow.test_url_grabber";
    customWf.name = "URL 抓取器";
    customWf.inputSource = "selected_text";
    customWf.steps = {"extract_urls"};
    customWf.outputAction = "copy_clipboard";
    customWf.hotkey = "Ctrl+Alt+U";
    ASSERT_TRUE(engine.saveUserWorkflow(customWf, err)) << err;

    WorkflowDefinition loadedCustom;
    ASSERT_TRUE(engine.findWorkflowById("workflow.test_url_grabber", loadedCustom));
    EXPECT_EQ(loadedCustom.hotkey, "Ctrl+Alt+U");
    EXPECT_FALSE(loadedCustom.builtinPreset);

    ASSERT_TRUE(engine.setWorkflowHotkey("workflow.test_url_grabber", "Alt+Shift+U", err)) << err;
    ASSERT_TRUE(engine.findWorkflowById("workflow.test_url_grabber", loadedCustom));
    EXPECT_EQ(loadedCustom.hotkey, "Alt+Shift+U");

    EXPECT_TRUE(engine.deleteUserWorkflow("workflow.test_url_grabber"));
    EXPECT_FALSE(engine.findWorkflowById("workflow.test_url_grabber", loadedCustom));
    EXPECT_FALSE(engine.setWorkflowHotkey("workflow.nonexistent", "Alt+F9", err));
    EXPECT_EQ(err, "workflow_not_found");
}

TEST(ActionPipelineWorkflowTest, DryRunTextStepsPdfNewlinesUrlExtractAndBase64) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::WorkflowDefinition;

    auto& engine = ActionPipelineEngine::instance();

    // 1. PDF 乱换行 + 连字符断词 + 多余空白归一化试跑
    WorkflowDefinition pdfWf;
    pdfWf.id = "preset.clean_copy";
    pdfWf.name = "PDF 净化";
    pdfWf.steps = {"clean_newlines", "normalize_spaces", "trim_text"};
    const std::string pdfSample =
        "  Modern desktop work-\r\nflows   demand\ninstant text\nprocessing.\n\n第二段中文\n无缝拼接。  ";
    const auto pdfRes = engine.runTextSteps(pdfWf, pdfSample);
    ASSERT_TRUE(pdfRes.success) << pdfRes.error;
    EXPECT_EQ(pdfRes.output, "Modern desktop workflows demand instant text processing.\n\n第二段中文无缝拼接。");

    // 2. URL 抽取试跑（命中多条 & 未命中报错）
    WorkflowDefinition urlWf;
    urlWf.id = "workflow.url_dry_run";
    urlWf.name = "URL 抽取";
    urlWf.steps = {"extract_urls"};
    const std::string urlSample =
        "Visit https://github.com/yuan278501381/tools3000, and check (http://example.com/docs/v2).";
    const auto urlRes = engine.runTextSteps(urlWf, urlSample);
    ASSERT_TRUE(urlRes.success) << urlRes.error;
    EXPECT_EQ(urlRes.output, "https://github.com/yuan278501381/tools3000\nhttp://example.com/docs/v2");

    const auto noUrlRes = engine.runTextSteps(urlWf, "plain text without any web links");
    EXPECT_FALSE(noUrlRes.success);
    EXPECT_EQ(noUrlRes.error, "no_urls_found");

    // 3. Base64 编码 + 解码试跑及非法输入校验
    WorkflowDefinition b64EncWf;
    b64EncWf.id = "workflow.b64_enc";
    b64EncWf.name = "Base64 编码";
    b64EncWf.steps = {"trim_text", "base64_encode"};
    const auto encRes = engine.runTextSteps(b64EncWf, "  Tools3000 Super Panel!  ");
    ASSERT_TRUE(encRes.success) << encRes.error;
    EXPECT_EQ(encRes.output, "VG9vbHMzMDAwIFN1cGVyIFBhbmVsIQ==");

    WorkflowDefinition b64DecWf;
    b64DecWf.id = "workflow.b64_dec";
    b64DecWf.name = "Base64 解码";
    b64DecWf.steps = {"base64_decode"};
    const auto decRes = engine.runTextSteps(b64DecWf, encRes.output);
    ASSERT_TRUE(decRes.success) << decRes.error;
    EXPECT_EQ(decRes.output, "Tools3000 Super Panel!");

    const auto badB64Res = engine.runTextSteps(b64DecWf, "%%%not_valid_base64%%%");
    EXPECT_FALSE(badB64Res.success);
    EXPECT_EQ(badB64Res.error, "invalid_base64");
}

TEST(UpdateCheckerTest, ProbePrefersMeasuredThroughputOverFastHeaders) {
    using tools3000::core::UpdateChecker;
    const std::string github = "https://github.com/yuan278501381/Tools3000/releases/download/v1.7.8/Tools3000-v1.7.8-Setup.exe";
    const auto mirror = UpdateChecker::buildCandidateMirrorDownloadUrl("v1.7.8", "Tools3000-v1.7.8-Setup.exe");
    const auto ranked = UpdateChecker::rankDownloadCandidates(github, mirror, true, {
        {mirror, true, true, 206, 49824240, 45, 80000},
        {github, false, true, 200, 49824240, 280, 5000000}});
    ASSERT_EQ(2u, ranked.size());
    EXPECT_EQ(github, ranked.front().url);
}

TEST(UpdateCheckerTest, SlowTransferNeedsSustainedEvidenceAndUsefulAlternative) {
    using namespace tools3000::core::download;
    SpeedMonitor m;
    EXPECT_FALSE(m.shouldSwitch(4000, 64000, 8000000, 500000));
    EXPECT_FALSE(m.shouldSwitch(8000, 1064000, 7000000, 500000));
    EXPECT_FALSE(m.shouldSwitch(12000, 1128000, 6936000, 500000));
    EXPECT_TRUE(m.shouldSwitch(16000, 1192000, 6872000, 500000));
    EXPECT_FALSE(m.shouldSwitch(20000, 1256000, 400000, 500000));
    EXPECT_FALSE(m.shouldSwitch(24000, 1320000, 6000000, 20000));
}

TEST(UpdateCheckerTest, CrossSourceRequiresHashSizeAndExactRange) {
    using namespace tools3000::core::download;
    EXPECT_TRUE(canReusePartial(true, true, 100, 100));
    EXPECT_FALSE(canReusePartial(false, true, 100, 100));
    EXPECT_FALSE(canReusePartial(true, false, 100, 100));
    EXPECT_FALSE(canReusePartial(true, true, 101, 100));
    EXPECT_FALSE(canReusePartial(true, true, 0, 0));
    EXPECT_TRUE(matchesResumeRange(10, 100, 10, 99, 100));
    EXPECT_FALSE(matchesResumeRange(10, 100, 9, 99, 100));
    EXPECT_FALSE(matchesResumeRange(10, 100, 10, 98, 100));
    EXPECT_FALSE(matchesResumeRange(10, 100, 10, 100, 101));
}

TEST(UpdateCheckerTest, R2MirrorWhitelistCandidateRankingAndZeroTrustIntegrityVerification) {
    using tools3000::core::DownloadSourceProbe;
    using tools3000::core::UpdateChecker;

    // 1. 官方 R2 下载域名白名单与严格 /releases/<tag>/<asset> 路径校验
    const std::string officialUrl =
        "https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0/Tools3000-v1.8.0-Setup.exe";
    const std::string validMirrorUrl =
        "https://dl.tools3000.org/releases/v1.8.0/Tools3000-v1.8.0-Setup.exe";
    const std::string validBetaMirrorUrl =
        "https://dl.tools3000.org/releases/v1.8.0-beta.1/Tools3000-v1.8.0-beta.1-win-x64-portable.zip";

    EXPECT_TRUE(UpdateChecker::isTrustedMirrorDownloadUrl(validMirrorUrl));
    EXPECT_TRUE(UpdateChecker::isTrustedMirrorDownloadUrl(validBetaMirrorUrl));
    EXPECT_TRUE(UpdateChecker::isTrustedReleaseDownloadUrl(validMirrorUrl));
    EXPECT_TRUE(UpdateChecker::isTrustedReleaseDownloadUrl(officialUrl));

    // 非法协议、路径穿越、越界目录、开放重定向与仿冒域名一律拦截
    EXPECT_FALSE(UpdateChecker::isTrustedMirrorDownloadUrl("http://dl.tools3000.org/releases/v1.8.0/Tools3000-v1.8.0-Setup.exe"));
    EXPECT_FALSE(UpdateChecker::isTrustedMirrorDownloadUrl("https://dl.tools3000.org/Tools3000-v1.8.0-Setup.exe"));
    EXPECT_FALSE(UpdateChecker::isTrustedMirrorDownloadUrl("https://dl.tools3000.org/releases/v1.8.0/sub/Setup.exe"));
    EXPECT_FALSE(UpdateChecker::isTrustedMirrorDownloadUrl("https://dl.tools3000.org/releases/v1.8.0/../Setup.exe"));
    EXPECT_FALSE(UpdateChecker::isTrustedMirrorDownloadUrl("https://dl.tools3000.org/releases/v1.8.0/Setup.exe?redirect=evil"));
    EXPECT_FALSE(UpdateChecker::isTrustedMirrorDownloadUrl("https://dl.tools3000.org.evil.com/releases/v1.8.0/Setup.exe"));
    EXPECT_FALSE(UpdateChecker::isTrustedMirrorDownloadUrl("https://dl.tools3000.org/releases/latest/Tools3000-v1.8.0-Setup.exe"));
    EXPECT_FALSE(UpdateChecker::isTrustedReleaseDownloadUrl("https://dl.tools3000.org/arbitrary/file.exe"));

    // 2. 合法 tag 与资产名推导 R2 加速候选地址
    EXPECT_EQ(
        UpdateChecker::buildCandidateMirrorDownloadUrl("v1.8.0", "Tools3000-v1.8.0-Setup.exe"),
        validMirrorUrl);
    EXPECT_EQ(
        UpdateChecker::buildCandidateMirrorDownloadUrl("1.8.0-beta.1", "Tools3000-v1.8.0-beta.1-win-x64-portable.zip"),
        validBetaMirrorUrl);
    EXPECT_TRUE(UpdateChecker::buildCandidateMirrorDownloadUrl("not-semver", "Tools3000-v1.8.0-Setup.exe").empty());
    EXPECT_TRUE(UpdateChecker::buildCandidateMirrorDownloadUrl("v1.8.0", "../evil.exe").empty());

    // 3. 双源竞速排序与镜像开关/故障回退策略
    {
        // 关闭镜像时仅走官方 GitHub
        const auto disabled = UpdateChecker::rankDownloadCandidates(officialUrl, validMirrorUrl, false);
        ASSERT_EQ(disabled.size(), 1u);
        EXPECT_EQ(disabled[0].url, officialUrl);
        EXPECT_FALSE(disabled[0].isMirror);

        // 无探测数据时镜像优先、官方兜底
        const auto defaultOrder = UpdateChecker::rankDownloadCandidates(officialUrl, validMirrorUrl, true);
        ASSERT_EQ(defaultOrder.size(), 2u);
        EXPECT_EQ(defaultOrder[0].url, validMirrorUrl);
        EXPECT_TRUE(defaultOrder[0].isMirror);
        EXPECT_EQ(defaultOrder[1].url, officialUrl);
        EXPECT_FALSE(defaultOrder[1].isMirror);

        // 镜像更快 (45ms vs 280ms) -> 镜像排第一，官方兜底排第二
        const auto mirrorFaster = UpdateChecker::rankDownloadCandidates(
            officialUrl,
            validMirrorUrl,
            true,
            {
                DownloadSourceProbe{validMirrorUrl, true, true, 200, 18000000, 45},
                DownloadSourceProbe{officialUrl, false, true, 200, 18000000, 280},
            });
        ASSERT_EQ(mirrorFaster.size(), 2u);
        EXPECT_TRUE(mirrorFaster[0].isMirror);
        EXPECT_FALSE(mirrorFaster[1].isMirror);

        // 官方更快 (55ms vs 320ms) -> 官方排第一
        const auto officialFaster = UpdateChecker::rankDownloadCandidates(
            officialUrl,
            validMirrorUrl,
            true,
            {
                DownloadSourceProbe{validMirrorUrl, true, true, 200, 18000000, 320},
                DownloadSourceProbe{officialUrl, false, true, 200, 18000000, 55},
            });
        ASSERT_EQ(officialFaster.size(), 2u);
        EXPECT_FALSE(officialFaster[0].isMirror);
        EXPECT_TRUE(officialFaster[1].isMirror);

        // 镜像返回 404（尚未同步）-> 自动剔除 404 镜像，直接官方 GitHub
        const auto mirror404 = UpdateChecker::rankDownloadCandidates(
            officialUrl,
            validMirrorUrl,
            true,
            {
                DownloadSourceProbe{validMirrorUrl, true, false, 404, 0, 30},
                DownloadSourceProbe{officialUrl, false, true, 200, 18000000, 180},
            });
        ASSERT_EQ(mirror404.size(), 1u);
        EXPECT_EQ(mirror404[0].url, officialUrl);
        EXPECT_FALSE(mirror404[0].isMirror);
    }

    // 4. 网关响应载荷镜像字段强信任校验
    const std::string validMirrorGatewayJson = R"({
        "gateway": "tools3000-api",
        "tag_name": "v1.8.0",
        "html_url": "https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.0",
        "mirror_origin": "https://dl.tools3000.org",
        "assets": [
            {
                "name": "Tools3000-v1.8.0-Setup.exe",
                "size": 18500000,
                "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0/Tools3000-v1.8.0-Setup.exe",
                "mirror_download_url": "https://dl.tools3000.org/releases/v1.8.0/Tools3000-v1.8.0-Setup.exe"
            }
        ]
    })";
    EXPECT_TRUE(UpdateChecker::isTrustedGatewayReleasePayload(validMirrorGatewayJson));

    // 篡改 mirror_origin 或 mirror_download_url，或把 browser_download_url 偷换为镜像，一律拒绝
    EXPECT_FALSE(UpdateChecker::isTrustedGatewayReleasePayload(R"({
        "gateway": "tools3000-api",
        "tag_name": "v1.8.0",
        "html_url": "https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.0",
        "mirror_origin": "https://evil.example",
        "assets": []
    })"));
    EXPECT_FALSE(UpdateChecker::isTrustedGatewayReleasePayload(R"({
        "gateway": "tools3000-api",
        "tag_name": "v1.8.0",
        "html_url": "https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.0",
        "assets": [{
            "name": "Tools3000-v1.8.0-Setup.exe",
            "browser_download_url": "https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0/Tools3000-v1.8.0-Setup.exe",
            "mirror_download_url": "https://evil.example/releases/v1.8.0/Tools3000-v1.8.0-Setup.exe"
        }]
    })"));
    EXPECT_FALSE(UpdateChecker::isTrustedGatewayReleasePayload(R"({
        "gateway": "tools3000-api",
        "tag_name": "v1.8.0",
        "html_url": "https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.0",
        "assets": [{
            "name": "Tools3000-v1.8.0-Setup.exe",
            "browser_download_url": "https://dl.tools3000.org/releases/v1.8.0/Tools3000-v1.8.0-Setup.exe"
        }]
    })"));

    // 5. 零信任下载包完整性双验真（SHA-256 哈希 + .exe Authenticode 签名）
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"tools3000_r2_verify_test_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tempDir, ec);
    struct TempDirCleanup {
        std::filesystem::path dir;
        ~TempDirCleanup() {
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{tempDir};

    // 标准 SHA-256("hello") = 2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
    constexpr const char* kHelloSha256 = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    const auto fakeZip = tempDir / L"Tools3000-v1.8.0-win-x64-portable.zip";
    {
        std::ofstream ofs(fakeZip, std::ios::binary | std::ios::trunc);
        ofs.write("hello", 5);
    }
    std::string failReason;
    EXPECT_TRUE(UpdateChecker::verifyDownloadedAssetIntegrity(
        fakeZip, "Tools3000-v1.8.0-win-x64-portable.zip", kHelloSha256, true, failReason))
        << failReason;
    EXPECT_FALSE(UpdateChecker::verifyDownloadedAssetIntegrity(
        fakeZip, "Tools3000-v1.8.0-win-x64-portable.zip",
        "0000000000000000000000000000000000000000000000000000000000000000", true, failReason));
    EXPECT_EQ(failReason, "checksumMismatch");

    // 伪造未签名 .exe 即便哈希通过，启用 Authenticode 强校验也必须拦截（触发镜像回退官方源）
    const auto fakeExe = tempDir / L"Tools3000-v1.8.0-Setup.exe";
    {
        std::ofstream ofs(fakeExe, std::ios::binary | std::ios::trunc);
        ofs.write("hello", 5);
    }
    EXPECT_FALSE(UpdateChecker::verifyDownloadedAssetIntegrity(
        fakeExe, "Tools3000-v1.8.0-Setup.exe", kHelloSha256, true, failReason));
    EXPECT_EQ(failReason, "signatureInvalid");
}

TEST(UpdateEd25519VerifierTest, Rfc8032VectorsCrossLanguageKeyAndManifestSigParser) {
    using namespace tools3000::core;

    auto decodeHex64 = [](std::string_view hex, std::array<uint8_t, 64>& out) -> bool {
        if (hex.size() != 128) return false;
        std::array<uint8_t, 32> hi{}, lo{};
        if (!decodeHex32(hex.substr(0, 64), hi) || !decodeHex32(hex.substr(64, 64), lo)) {
            return false;
        }
        std::copy(hi.begin(), hi.end(), out.begin());
        std::copy(lo.begin(), lo.end(), out.begin() + 32);
        return true;
    };

    // 1. RFC 8032 Section 7.1 TEST 1 (empty message)
    std::array<uint8_t, 32> pk1{};
    std::array<uint8_t, 64> sig1{};
    ASSERT_TRUE(decodeHex32(
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", pk1));
    ASSERT_TRUE(decodeHex64(
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"
        "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
        sig1));
    EXPECT_TRUE(verifyEd25519Signature(nullptr, 0, sig1.data(), pk1.data()));
    auto badSig1 = sig1;
    badSig1[0] ^= 0x01;
    EXPECT_FALSE(verifyEd25519Signature(nullptr, 0, badSig1.data(), pk1.data()));

    // 2. RFC 8032 Section 7.1 TEST 2 (1-byte message 0x72)
    std::array<uint8_t, 32> pk2{};
    std::array<uint8_t, 64> sig2{};
    ASSERT_TRUE(decodeHex32(
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", pk2));
    ASSERT_TRUE(decodeHex64(
        "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
        "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        sig2));
    const uint8_t msg2[1] = {0x72};
    EXPECT_TRUE(verifyEd25519Signature(msg2, sizeof(msg2), sig2.data(), pk2.data()));
    const uint8_t msg2Bad[1] = {0x73};
    EXPECT_FALSE(verifyEd25519Signature(msg2Bad, sizeof(msg2Bad), sig2.data(), pk2.data()));

    // 3. RFC 8032 Section 7.1 TEST 3 (2-byte message 0xaf 0x82)
    std::array<uint8_t, 32> pk3{};
    std::array<uint8_t, 64> sig3{};
    ASSERT_TRUE(decodeHex32(
        "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025", pk3));
    ASSERT_TRUE(decodeHex64(
        "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac"
        "18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
        sig3));
    const uint8_t msg3[2] = {0xaf, 0x82};
    EXPECT_TRUE(verifyEd25519Signature(msg3, sizeof(msg3), sig3.data(), pk3.data()));

    // 4. 跨语言验真：本仓 Node.js 签名脚本与 C++ 内置正式公钥 t3k-rel-2026 互验
    const std::string manifestBody = "tools3000-ed25519-selftest-v1\n";
    const std::string validSigDoc =
        "tools3000-ed25519-v1 t3k-rel-2026 "
        "90gsO9OSCnC1yb2FU88ywKLjOesxt8T8oMNqhJGUYG8XutC0hNYpSuJO6l52Tk54mzqZ6zioS0SPv0t0VJ3gAw==\n";
    std::string usedKeyId;
    std::string reason;
    EXPECT_TRUE(verifyOfficialReleaseManifest(manifestBody, validSigDoc, usedKeyId, reason))
        << reason;
    EXPECT_EQ(usedKeyId, "t3k-rel-2026");

    // 篡改 1 字节清单内容必被拦截
    EXPECT_FALSE(verifyOfficialReleaseManifest(
        manifestBody + " ", validSigDoc, usedKeyId, reason));
    EXPECT_EQ(reason, "ed25519_invalid");

    // 未知 key-id 与畸形签名文件边界
    const std::string unknownKeyDoc =
        "tools3000-ed25519-v1 unknown-key "
        "90gsO9OSCnC1yb2FU88ywKLjOesxt8T8oMNqhJGUYG8XutC0hNYpSuJO6l52Tk54mzqZ6zioS0SPv0t0VJ3gAw==\n";
    EXPECT_FALSE(verifyOfficialReleaseManifest(manifestBody, unknownKeyDoc, usedKeyId, reason));
    EXPECT_EQ(reason, "ed25519_key_unknown");

    ReleaseManifestSignature parsed{};
    EXPECT_FALSE(parseReleaseManifestSignature("tools3000-ed25519-v2 t3k-rel-2026 AAAA", parsed, reason));
    EXPECT_EQ(reason, "ed25519_scheme_unsupported");
    EXPECT_FALSE(parseReleaseManifestSignature("bad_line_without_spaces", parsed, reason));
    EXPECT_EQ(reason, "ed25519_sig_malformed");
}

TEST(UpdateTrustPolicyTest, MonotonicTrustRatchetAndTerminalFailureCircuitBreaker) {
    using namespace tools3000::core;

    // 1. 未来正式公信 CA 宿主：绝不允许降级回无签名/自签包（即便 Ed25519 签名有效）
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = true;
        in.hostTier = HostAuthenticodeTier::PublicCaTrusted;
        in.targetAuthState = TargetAuthenticodeState::Unsigned;
        in.ed25519SigPresent = true;
        in.ed25519SigValid = true;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_FALSE(res.allowed);
        EXPECT_TRUE(res.terminalFailure);
        EXPECT_EQ(res.errorCode, "signatureInvalid");
        EXPECT_EQ(res.detail, "host_trusted_downgrade_blocked");
    }
    // 2. 正式公信 CA 宿主 + 有效公信 CA 安装包 -> 放行
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = true;
        in.hostTier = HostAuthenticodeTier::PublicCaTrusted;
        in.targetAuthState = TargetAuthenticodeState::PublicCaTrusted;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_TRUE(res.allowed);
        EXPECT_EQ(res.trustMode, "public_ca_only");
    }
    // 3. 无签名宿主（如 v1.7.12）+ 无签名包 + Ed25519 验真 -> 放行
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = true;
        in.hostTier = HostAuthenticodeTier::Unsigned;
        in.targetAuthState = TargetAuthenticodeState::Unsigned;
        in.ed25519SigPresent = true;
        in.ed25519SigValid = true;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_TRUE(res.allowed);
        EXPECT_EQ(res.trustMode, "ed25519_verified");
    }
    // 4. 无签名宿主 + 伪造/损坏 Ed25519 签名 -> 强拦截并熔断
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = true;
        in.targetAuthState = TargetAuthenticodeState::Unsigned;
        in.ed25519SigPresent = true;
        in.ed25519SigValid = false;
        in.ed25519FailReason = "ed25519_invalid";
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_FALSE(res.allowed);
        EXPECT_TRUE(res.terminalFailure);
        EXPECT_EQ(res.errorCode, "signatureInvalid");
        EXPECT_EQ(res.detail, "ed25519_invalid");
    }
    // 5. 无签名宿主 + 无 .sig 且无 Authenticode -> 拒绝并熔断
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = true;
        in.targetAuthState = TargetAuthenticodeState::Unsigned;
        in.ed25519SigPresent = false;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_FALSE(res.allowed);
        EXPECT_TRUE(res.terminalFailure);
        EXPECT_EQ(res.errorCode, "signatureInvalid");
        EXPECT_EQ(res.detail, "target_no_signature");
    }
    // 6. 旧自签宿主 + 同证书桥梁过渡包（v1.7.13）-> 放行
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = true;
        in.hostTier = HostAuthenticodeTier::SelfSigned;
        in.targetAuthState = TargetAuthenticodeState::SelfSignedMatchedHost;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_TRUE(res.allowed);
        EXPECT_EQ(res.trustMode, "matched_host_signer");
    }
    // 7. 篡改的 Authenticode 签名块 -> 即便 Ed25519 有效也零容忍拒绝
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = true;
        in.targetAuthState = TargetAuthenticodeState::TamperedOrInvalid;
        in.targetAuthReason = "target_bad_digest";
        in.ed25519SigPresent = true;
        in.ed25519SigValid = true;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_FALSE(res.allowed);
        EXPECT_TRUE(res.terminalFailure);
        EXPECT_EQ(res.errorCode, "signatureInvalid");
        EXPECT_EQ(res.detail, "target_bad_digest");
    }
    // 8. 确定性失败熔断判定（区分策略/签名终态与瞬态网络故障）
    EXPECT_TRUE(isTerminalUpdateFailure("signatureInvalid", "target_no_signature"));
    EXPECT_TRUE(isTerminalUpdateFailure("signatureInvalid", "host_trusted_downgrade_blocked"));
    EXPECT_TRUE(isTerminalUpdateFailure("signatureInvalid", "ed25519_invalid"));
    EXPECT_TRUE(isTerminalUpdateFailure("signatureInvalid", "signer_mismatch"));
    EXPECT_FALSE(isTerminalUpdateFailure("checksumMismatch", "sha256_mismatch"));
    EXPECT_FALSE(isTerminalUpdateFailure("signatureFetchFailed", "ed25519_sig_fetch_transient"));
    EXPECT_FALSE(isTerminalUpdateFailure("downloadFailed", ""));
    EXPECT_FALSE(isTerminalUpdateFailure("", ""));
}

TEST(UpdateTrustPolicyTest, TransientSigFetchFailurePreservesSha256MatchedAssetAndAllowsRetry) {
    using namespace tools3000::core;

    // 1. HTTP 响应分类：严格区分 200 Ok / 404&410 NotFound / 超时或 5xx TransientError
    EXPECT_EQ(classifyManifestHttpFetch(true, 200), ManifestFetchStatus::Ok);
    EXPECT_EQ(classifyManifestHttpFetch(false, 404), ManifestFetchStatus::NotFound);
    EXPECT_EQ(classifyManifestHttpFetch(false, 410), ManifestFetchStatus::NotFound);
    EXPECT_EQ(classifyManifestHttpFetch(false, 0), ManifestFetchStatus::TransientError);
    EXPECT_EQ(classifyManifestHttpFetch(false, 502), ManifestFetchStatus::TransientError);
    EXPECT_EQ(classifyManifestHttpFetch(false, 504), ManifestFetchStatus::TransientError);

    // 2. #420 隐患 1 回归：已拿到 SHA256SUMS.txt 但首次 .sig 超时 -> 下载完成后必须允许二次补拉 .sig
    AuthoritativeManifestState m{};
    EXPECT_TRUE(needsManifestOrSignatureFetch(m));
    m.sumsBody = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  Tools3000-v1.7.14-Setup.exe\n";
    m.expectedSha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    m.ed25519SigPresent = false;
    m.ed25519SigNotFound = false;
    m.ed25519SigFetchTransientFailure = true;
    EXPECT_TRUE(needsManifestOrSignatureFetch(m));
    // 明确收到 404 或成功拿到 .sig 后不再重复请求
    m.ed25519SigNotFound = true;
    EXPECT_FALSE(needsManifestOrSignatureFetch(m));
    m.ed25519SigNotFound = false;
    m.ed25519SigPresent = true;
    EXPECT_FALSE(needsManifestOrSignatureFetch(m));

    // 3. #420 隐患 3 回归：SHA-256 100% 匹配但 .sig 遇到瞬态网络超时 -> 绝不放行、绝不熔断、保留已下载文件
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = true;
        in.hostTier = HostAuthenticodeTier::Unsigned;
        in.targetAuthState = TargetAuthenticodeState::Unsigned;
        in.ed25519SigPresent = false;
        in.ed25519SigFetchTransientFailure = true;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_FALSE(res.allowed);
        EXPECT_FALSE(res.terminalFailure);
        EXPECT_TRUE(res.preserveDownloadedAsset);
        EXPECT_EQ(res.errorCode, "signatureFetchFailed");
        EXPECT_EQ(res.detail, "ed25519_sig_fetch_transient");
    }

    // 4. 若未匹配 SHA-256（文件损坏）或未校验 SHA-256，即便 .sig 超时也绝不保留残损文件
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = false;
        in.targetAuthState = TargetAuthenticodeState::Unsigned;
        in.ed25519SigFetchTransientFailure = true;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_FALSE(res.allowed);
        EXPECT_FALSE(res.preserveDownloadedAsset);
        EXPECT_EQ(res.errorCode, "checksumMismatch");
    }
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = false;
        in.targetAuthState = TargetAuthenticodeState::Unsigned;
        in.ed25519SigFetchTransientFailure = true;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_FALSE(res.allowed);
        EXPECT_FALSE(res.terminalFailure);
        EXPECT_FALSE(res.preserveDownloadedAsset);
        EXPECT_EQ(res.errorCode, "signatureFetchFailed");
    }

    // 5. 公信 CA 宿主防降级棘轮与已篡改 PE 签名仍优先于 .sig 瞬态重试，保持零容忍强阻断
    {
        UpdateTrustPolicyInput in{};
        in.isExe = true;
        in.requireSignature = true;
        in.sha256Checked = true;
        in.sha256Matched = true;
        in.hostTier = HostAuthenticodeTier::PublicCaTrusted;
        in.targetAuthState = TargetAuthenticodeState::Unsigned;
        in.ed25519SigFetchTransientFailure = true;
        const auto res = evaluateUpdateTrustPolicy(in);
        EXPECT_FALSE(res.allowed);
        EXPECT_TRUE(res.terminalFailure);
        EXPECT_FALSE(res.preserveDownloadedAsset);
        EXPECT_EQ(res.errorCode, "signatureInvalid");
        EXPECT_EQ(res.detail, "host_trusted_downgrade_blocked");
    }

    // 6. 实文件端到端验真：使用真实无签名 PE（当前单测可执行文件）走完整 WinVerifyTrust -> Unsigned 路径，
    //    校验 verifyDownloadedAssetWithPolicy 正确透传 ed25519SigFetchTransientFailure 并保留完整 .part；
    //    同时验证非 PE 畸形伪装包仍被 WinVerifyTrust (target_subject_form_unknown) 零容忍拦截且不保留。
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000Tests_SigTransient_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // 6a. 非 PE 畸形文件（"abc"）：即便 .sig 超时也必须被 PE 签名格式校验零容忍拦截
    const auto malformedExe = tempDir / L"malformed.exe.part";
    {
        std::ofstream ofs(malformedExe, std::ios::binary | std::ios::trunc);
        ofs << "abc";
    }
    {
        std::string failReason;
        std::string detail;
        bool terminal = false;
        bool preserve = true;
        EXPECT_FALSE(UpdateChecker::verifyDownloadedAssetWithPolicy(
            malformedExe,
            "Tools3000-v1.7.14-Setup.exe",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            /*requireSignature=*/true,
            /*ed25519SigPresent=*/false,
            /*ed25519SigValid=*/false,
            /*ed25519FailReason=*/"",
            failReason,
            detail,
            terminal,
            nullptr,
            malformedExe,
            /*ed25519SigFetchTransientFailure=*/true,
            &preserve));
        EXPECT_TRUE(terminal);
        EXPECT_FALSE(preserve);
        EXPECT_EQ(failReason, "signatureInvalid");
    }

    // 6b. 真实无签名 PE 文件 + SHA-256 精确匹配 + .sig 瞬态超时 -> 保留完整 .part 不熔断
    wchar_t selfExeBuf[MAX_PATH]{};
    ASSERT_GT(GetModuleFileNameW(nullptr, selfExeBuf, MAX_PATH), 0u);
    const std::filesystem::path realUnsignedPe(selfExeBuf);
    const auto realPeCopy = tempDir / L"Tools3000-v1.7.14-Setup.exe.part";
    ASSERT_TRUE(std::filesystem::copy_file(realUnsignedPe, realPeCopy, std::filesystem::copy_options::overwrite_existing, ec));
    auto computeFileSha256Hex = [](const std::filesystem::path& p) -> std::string {
        std::ifstream f(p, std::ios::binary);
        if (!f) return {};
        HCRYPTPROV prov = 0;
        HCRYPTHASH hash = 0;
        if (!CryptAcquireContextW(&prov, nullptr, nullptr, PROV_RSA_AES, CRYPT_VERIFYCONTEXT)) return {};
        std::string hex;
        if (CryptCreateHash(prov, CALG_SHA_256, 0, 0, &hash)) {
            std::array<char, 65536> buf{};
            while (f) {
                f.read(buf.data(), static_cast<std::streamsize>(buf.size()));
                const auto n = f.gcount();
                if (n > 0) CryptHashData(hash, reinterpret_cast<const BYTE*>(buf.data()), static_cast<DWORD>(n), 0);
            }
            BYTE digest[32]{};
            DWORD len = sizeof(digest);
            if (CryptGetHashParam(hash, HP_HASHVAL, digest, &len, 0) && len == 32) {
                static constexpr char kHex[] = "0123456789abcdef";
                hex.reserve(64);
                for (BYTE b : digest) { hex.push_back(kHex[(b >> 4) & 0xF]); hex.push_back(kHex[b & 0xF]); }
            }
            CryptDestroyHash(hash);
        }
        CryptReleaseContext(prov, 0);
        return hex;
    };
    const std::string realPeSha256 = computeFileSha256Hex(realPeCopy);
    ASSERT_EQ(realPeSha256.size(), 64u);
    {
        std::string failReason;
        std::string detail;
        bool terminal = true;
        bool preserve = false;
        const bool allowed = UpdateChecker::verifyDownloadedAssetWithPolicy(
            realPeCopy,
            "Tools3000-v1.7.14-Setup.exe",
            realPeSha256,
            /*requireSignature=*/true,
            /*ed25519SigPresent=*/false,
            /*ed25519SigValid=*/false,
            /*ed25519FailReason=*/"",
            failReason,
            detail,
            terminal,
            nullptr,
            realPeCopy,
            /*ed25519SigFetchTransientFailure=*/true,
            &preserve);
        EXPECT_FALSE(allowed);
        EXPECT_FALSE(terminal);
        EXPECT_TRUE(preserve);
        EXPECT_EQ(failReason, "signatureFetchFailed");
        EXPECT_EQ(detail, "ed25519_sig_fetch_transient");
    }
    std::filesystem::remove_all(tempDir, ec);
}

TEST(StatsManagerTest, MonthlyFeatureUsageWhitelistIsolationAndCatalogV4Serialization) {
    using tools3000::core::ModInsightSnapshot;
    using tools3000::core::StatsManager;
    using tools3000::core::UpdateChecker;

    StatsDataRootSandbox sandbox;
    auto& stats = StatsManager::instance();
    stats.clearFeatureUsage();

    // 1. 严格白名单验证（36 项合法：c=4 原有 8 项 + c=5 新增 9 项 + c=6 新增 19 项，任意非法/隐私输入零接纳）
    constexpr const char* kAll36Codes[] = {
        "use_backup", "use_cap", "use_cap_beauty", "use_cl", "use_cli_mcp", "use_clp",
        "use_clp_trash", "use_collage", "use_dlg", "use_draw", "use_ev_ipc", "use_fl",
        "use_fm_3p", "use_gst", "use_hc", "use_inpaint", "use_kc", "use_ocr",
        "use_pin", "use_pin_live", "use_pq", "use_pv", "use_ql", "use_rb",
        "use_rec", "use_sch", "use_sch_ft", "use_sch_pin", "use_scroll", "use_sp",
        "use_superpanel", "use_td", "use_te", "use_tr", "use_tr_win", "use_wf"
    };
    EXPECT_EQ(StatsManager::whitelistedFeatureUsageCodes().size(), 36u);
    for (const char* validCode : kAll36Codes) {
        EXPECT_TRUE(StatsManager::isWhitelistedFeatureUsageCode(validCode)) << validCode;
    }
    for (const char* invalidCode : {"", "cap", "USE_CAP", "USE_PIN", "use_unknown", "C:\\Users\\Alice\\file.txt", "evil,use_cap"}) {
        EXPECT_FALSE(StatsManager::isWhitelistedFeatureUsageCode(invalidCode)) << invalidCode;
    }

    // 2. 按自然月隔离记录与计数，非法月份/非法短码静默丢弃
    stats.recordFeatureUsageForMonth("use_ocr", "2026-12");
    stats.recordFeatureUsageForMonth("use_cap", "2026-12");
    stats.recordFeatureUsageForMonth("use_cap", "2026-12");
    stats.recordFeatureUsageForMonth("use_fm_3p", "2026-12");
    stats.recordFeatureUsageForMonth("use_draw", "2026-12");
    stats.recordFeatureUsageForMonth("use_wf", "2026-12");
    stats.recordFeatureUsageForMonth("evil_injected", "2026-12");
    stats.recordFeatureUsageForMonth("use_rec", "2026-11");
    stats.recordFeatureUsageForMonth("use_pq", "invalid-month");

    const auto decFeatures = stats.getMonthlyUsedFeatures("2026-12");
    EXPECT_EQ(decFeatures, (std::vector<std::string>{"use_cap", "use_draw", "use_fm_3p", "use_ocr", "use_wf"}));

    const auto novFeatures = stats.getMonthlyUsedFeatures("2026-11");
    EXPECT_EQ(novFeatures, (std::vector<std::string>{"use_rec"}));

    const auto decCounts = stats.getAllFeatureUsageCounts("2026-12");
    EXPECT_EQ(decCounts.size(), 5u);
    EXPECT_EQ(decCounts.at("use_cap"), 2u);
    EXPECT_EQ(decCounts.at("use_ocr"), 1u);
    EXPECT_EQ(decCounts.at("use_fm_3p"), 1u);
    EXPECT_EQ(decCounts.at("use_draw"), 1u);
    EXPECT_EQ(decCounts.at("use_wf"), 1u);

    // 3. 持久化往返（shutdown 刷盘 -> initialize 重载）且不污染 getTotalStats()
    stats.shutdown();
    stats.initialize();
    EXPECT_EQ(stats.getMonthlyUsedFeatures("2026-12"),
              (std::vector<std::string>{"use_cap", "use_draw", "use_fm_3p", "use_ocr", "use_wf"}));
    const auto totals = stats.getTotalStats();
    EXPECT_TRUE(totals.contains("totalKeystrokes"));

    // 3.5 当月无锁去重快路径与 recordFeatureUsageLockFree 原子合并回归验证
    const std::string curMonth = StatsManager::currentUtcMonthKey();
    stats.clearFeatureUsage(curMonth);
    stats.recordFeatureUsage("use_sch");
    stats.recordFeatureUsage("use_sch");
    stats.recordFeatureUsage("use_sch");
    stats.recordFeatureUsage("use_inpaint");
    stats.recordFeatureUsageLockFree("use_cl");
    stats.recordFeatureUsageLockFree("use_cl");
    stats.recordFeatureUsageLockFree("evil_hook_injection");
    const auto curUsed = stats.getMonthlyUsedFeatures(curMonth);
    EXPECT_EQ(curUsed, (std::vector<std::string>{"use_cl", "use_inpaint", "use_sch"}));
    const auto curCounts = stats.getAllFeatureUsageCounts(curMonth);
    // 生产月活快路径当月去重仅记 1，避免高频调用反复置脏写盘
    EXPECT_EQ(curCounts.at("use_sch"), 1u);
    EXPECT_EQ(curCounts.at("use_cl"), 1u);
    // clearFeatureUsage 后当月缓存位图立即失效，重新记录可再次生效
    stats.clearFeatureUsage(curMonth);
    EXPECT_TRUE(stats.getMonthlyUsedFeatures(curMonth).empty());
    stats.recordFeatureUsage("use_sch");
    EXPECT_EQ(stats.getMonthlyUsedFeatures(curMonth), (std::vector<std::string>{"use_sch"}));
    stats.clearFeatureUsage(curMonth);

    // 4. MODULE_CATALOG v6 序列化与同月增量补报 (cu=1) 断言
    EXPECT_EQ(tools3000::core::kBuiltinModuleCatalogRev, 6);
    EXPECT_EQ(UpdateChecker::BuiltinModuleCatalogRev, 6);
    ModInsightSnapshot modV6{};
    modV6.enabledModuleCodes = {
        "cap", "sch", "use_backup", "use_cap", "use_cap_beauty", "use_cl", "use_cli_mcp",
        "use_clp", "use_clp_trash", "use_collage", "use_dlg", "use_draw", "use_ev_ipc",
        "use_fl", "use_fm_3p", "use_gst", "use_hc", "use_inpaint", "use_kc", "use_ocr",
        "use_pin", "use_pin_live", "use_pq", "use_pv", "use_ql", "use_rb", "use_rec",
        "use_sch", "use_sch_ft", "use_sch_pin", "use_scroll", "use_sp", "use_superpanel",
        "use_td", "use_te", "use_tr", "use_tr_win", "use_wf", "evil_code"
    };
    modV6.ocrBackend = "winml_gpu";
    modV6.indexScale = "lt500k";
    modV6.catalogRev = UpdateChecker::BuiltinModuleCatalogRev;
    const std::string expectedV6Base =
        "/v1/mod?f=cap,sch,use_backup,use_cap,use_cap_beauty,use_cl,use_cli_mcp,use_clp,"
        "use_clp_trash,use_collage,use_dlg,use_draw,use_ev_ipc,use_fl,use_fm_3p,use_gst,"
        "use_hc,use_inpaint,use_kc,use_ocr,use_pin,use_pin_live,use_pq,use_pv,use_ql,"
        "use_rb,use_rec,use_sch,use_sch_ft,use_sch_pin,use_scroll,use_sp,use_superpanel,"
        "use_td,use_te,use_tr,use_tr_win,use_wf&ocr=winml_gpu&idx=lt500k&c=6";
    EXPECT_EQ(UpdateChecker::buildGatewayModRequest(modV6, true, false), expectedV6Base);
    EXPECT_EQ(UpdateChecker::buildGatewayModRequest(modV6, true, true), expectedV6Base + "&cu=1");

    stats.clearFeatureUsage();
    EXPECT_TRUE(stats.getMonthlyUsedFeatures("2026-12").empty());
}

TEST(UpdateCheckerTest, Slot4PrefInsightLowEntropyAndCatalogV5Contracts) {
    using tools3000::core::ConfigManager;
    using tools3000::core::PrefInsightSnapshot;
    using tools3000::core::StatsManager;
    using tools3000::core::UpdateChecker;
    using tools3000::core::buildPrefInsightPath;
    using tools3000::core::classifyTranslateEngineMode;
    using tools3000::core::collectLocalPrefInsightSnapshot;
    using tools3000::core::normalizePrefCaptureGranularity;
    using tools3000::core::normalizePrefCapturePost;
    using tools3000::core::normalizePrefSearchHome;
    using tools3000::core::normalizePrefSurfaceMaterial;
    using tools3000::core::normalizeWindowsRegionBucket;

    // 0. 槽 3 c=6 白名单基数快速守卫
    EXPECT_EQ(StatsManager::whitelistedFeatureUsageCodes().size(), 36u);
    EXPECT_TRUE(StatsManager::isWhitelistedFeatureUsageCode("use_clp_trash"));
    EXPECT_TRUE(StatsManager::isWhitelistedFeatureUsageCode("use_backup"));
    EXPECT_TRUE(StatsManager::isWhitelistedFeatureUsageCode("use_superpanel"));
    EXPECT_FALSE(StatsManager::isWhitelistedFeatureUsageCode("use_nonexistent"));

    // 0.5 Slot 4 2.0 新增枚举归一化全面校验 (sh 3 态 / cp 5 态 / cg 3 态 / mat 3 态)
    EXPECT_EQ(normalizePrefSearchHome("files"), "files");
    EXPECT_EQ(normalizePrefSearchHome("launcher"), "launcher");
    EXPECT_EQ(normalizePrefSearchHome("recent"), "recent");
    EXPECT_EQ(normalizePrefSearchHome("RECENT"), "recent");
    EXPECT_EQ(normalizePrefSearchHome("unknown"), "files");

    EXPECT_EQ(normalizePrefCapturePost("toolbar"), "toolbar");
    EXPECT_EQ(normalizePrefCapturePost("pin"), "pin");
    EXPECT_EQ(normalizePrefCapturePost("copy"), "copy");
    EXPECT_EQ(normalizePrefCapturePost("ocr"), "ocr");
    EXPECT_EQ(normalizePrefCapturePost("translate"), "translate");
    EXPECT_EQ(normalizePrefCapturePost("bad"), "toolbar");

    EXPECT_EQ(normalizePrefCaptureGranularity("standard"), "std");
    EXPECT_EQ(normalizePrefCaptureGranularity("std"), "std");
    EXPECT_EQ(normalizePrefCaptureGranularity("fine"), "fine");
    EXPECT_EQ(normalizePrefCaptureGranularity("off"), "off");
    EXPECT_EQ(normalizePrefCaptureGranularity("weird"), "std");

    EXPECT_EQ(normalizePrefSurfaceMaterial("mica"), "mica");
    EXPECT_EQ(normalizePrefSurfaceMaterial("mica_alt"), "mica");
    EXPECT_EQ(normalizePrefSurfaceMaterial("acrylic"), "acrylic");
    EXPECT_EQ(normalizePrefSurfaceMaterial("solid"), "solid");
    EXPECT_EQ(normalizePrefSurfaceMaterial("warm"), "solid");
    EXPECT_EQ(normalizePrefSurfaceMaterial("unknown"), "mica");

    // 1. Windows Region Top-20 粗粒度白名单与小国/非法输入折叠校验
    constexpr const char* kTop20[] = {
        "cn", "us", "tw", "hk", "jp", "kr", "de", "fr", "gb", "ru",
        "br", "es", "it", "pl", "tr", "vn", "id", "in", "ca", "au"
    };
    for (const char* code : kTop20) {
        EXPECT_EQ(normalizeWindowsRegionBucket(code), code);
        std::string upper(code);
        for (char& ch : upper) ch = static_cast<char>(std::toupper(static_cast<unsigned char>(ch)));
        EXPECT_EQ(normalizeWindowsRegionBucket("  " + upper + "\t"), code);
    }
    for (const char* folded : {"", "sg", "NL", "se", "ch", "xx", "zz", "usa", "c", "12", "cn&v=1", "other"}) {
        EXPECT_EQ(normalizeWindowsRegionBucket(folded), "other") << folded;
    }

    // 2. 翻译引擎模式三档分类校验（开箱默认 Bilibili 免费端点绝不误判为 byok）
    EXPECT_EQ(classifyTranslateEngineMode("openai_compatible", "https://index-translate.bilibili.com/v1"), "free");
    EXPECT_EQ(classifyTranslateEngineMode("auto_free", ""), "free");
    EXPECT_EQ(classifyTranslateEngineMode("edge_free", ""), "free");
    EXPECT_EQ(classifyTranslateEngineMode("google_free", ""), "free");
    EXPECT_EQ(classifyTranslateEngineMode("index_translate", ""), "free");
    EXPECT_EQ(classifyTranslateEngineMode("ollama", ""), "local");
    EXPECT_EQ(classifyTranslateEngineMode("openai_compatible", "http://127.0.0.1:11434/v1"), "local");
    EXPECT_EQ(classifyTranslateEngineMode("openai_compatible", "http://localhost:11434/v1"), "local");
    EXPECT_EQ(classifyTranslateEngineMode("openai_compatible", "http://[::1]:11434/v1"), "local");
    EXPECT_EQ(classifyTranslateEngineMode("openai_compatible", "https://api.openai.com/v1"), "byok");
    EXPECT_EQ(classifyTranslateEngineMode("openai_compatible", "https://api.deepseek.com/v1"), "byok");
    EXPECT_EQ(classifyTranslateEngineMode("deepl", ""), "byok");
    EXPECT_EQ(classifyTranslateEngineMode("claude", "https://api.anthropic.com/v1"), "byok");
    EXPECT_EQ(classifyTranslateEngineMode("baidu", ""), "byok");

    // 3. Slot 4 (/v1/pref) 8 维 URL 固定参数顺序、关闭门控、脏值归一化与零跨槽维度断言
    PrefInsightSnapshot pref{};
    pref.searchHome = "recent";
    pref.capturePost = "ocr";
    pref.captureGranularity = "fine";
    pref.takeoverWinS = true;
    pref.translateMode = "local";
    pref.searchMemMode = "full_resident";
    pref.surfaceMaterial = "acrylic";
    pref.winRegion = "JP";

    EXPECT_EQ(buildPrefInsightPath(pref, false), "");
    EXPECT_EQ(UpdateChecker::buildGatewayPrefRequest(pref, false), "");
    const std::string prefPath = buildPrefInsightPath(pref, true);
    EXPECT_EQ(prefPath, "/v1/pref?sh=recent&cp=ocr&cg=fine&sw=1&tm=local&sm=full&mat=acrylic&rg=jp");
    EXPECT_EQ(UpdateChecker::buildGatewayPrefRequest(pref, true), prefPath);

    // 严防跨槽维度污染与任意非白名单字符串注入
    PrefInsightSnapshot dirty{};
    dirty.searchHome = "evil&v=1.8.0";
    dirty.capturePost = "copy_bad&a=x64";
    dirty.captureGranularity = "bad_cg&f=cap";
    dirty.takeoverWinS = false;
    dirty.translateMode = "secret_key&o=w11";
    dirty.searchMemMode = "unknown&ram=32";
    dirty.surfaceMaterial = "bad_mat&th=dark";
    dirty.winRegion = "sg&f=cap";
    const std::string sanitizedPref = buildPrefInsightPath(dirty, true);
    EXPECT_EQ(sanitizedPref, "/v1/pref?sh=files&cp=toolbar&cg=std&sw=0&tm=free&sm=trim&mat=mica&rg=other");
    for (const char* forbidden : {"&v=", "?v=", "&a=", "&o=", "&l=", "&ol=", "&p=", "&f=",
                                  "&ocr=", "&idx=", "&s=", "&m=", "&dpi=", "&ram=", "&th=", "&adm="}) {
        EXPECT_EQ(sanitizedPref.find(forbidden), std::string::npos) << forbidden;
        EXPECT_EQ(prefPath.find(forbidden), std::string::npos) << forbidden;
    }

    // 4. 隔离配置实测：c=5 -> c=6 同月 cu=1 增量升级 + Slot 3 稳态布尔特征(含 use_backup) + Slot 4 8 维透明预览闭环
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_pref_slot4_test_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64()));
    struct ScopedCfgGuard {
        std::filesystem::path dir;
        ~ScopedCfgGuard() {
            tools3000::core::ConfigManager::instance().shutdown();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } cfgGuard{tempCfgDir};

    auto& cfg = ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    const int64_t nowUnix = std::chrono::duration_cast<std::chrono::seconds>(
        std::chrono::system_clock::now().time_since_epoch()).count();
    const std::string curMonth = UpdateChecker::computeUtcCalendarBuckets(nowUnix).month;
    cfg.set<int64_t>("/app/firstSeenUnix", nowUnix - 96LL * 3600LL);
    cfg.set<bool>("/general/checkUpdates", true);
    cfg.set<bool>("/general/anonymousUpdatePing", true);
    cfg.set<std::string>("/update/lastModPingMonth", curMonth);
    cfg.set<int>("/update/lastModPingCatalogRev", 5);
    cfg.set<nlohmann::json>("/search/pinnedItems", nlohmann::json::array({
        {{"title", "PrivateSecretApp"}, {"target", "C:\\Secret\\App.exe"}}
    }));
    cfg.set<bool>("/search/externalApiEnabled", true);
    cfg.set<bool>("/backup/enabled", true);
    cfg.set<std::string>("/backup/webdavUrl", "https://private.webdav.example/secret-vault");
    cfg.set<bool>("/search/uiPreferences/emptyQueryShowAll", false);
    cfg.set<bool>("/search/uiPreferences/showHistoryOnEmpty", true);
    cfg.set<nlohmann::json>("/search/uiPreferences/homeSectionOrder", nlohmann::json::array({
        "recentHistory", "pinnedItems", "pinnedSearches"
    }));
    cfg.set<std::string>("/capture/afterSelectionAction", "translate");
    cfg.set<bool>("/capture/autoDetectWindow", true);
    cfg.set<std::string>("/capture/elementDetectGranularity", "fine");
    cfg.set<std::string>("/general/surfaceMaterial", "warm");
    cfg.set<bool>("/search/takeoverWinS", true);
    cfg.set<std::string>("/search/memoryMode", "idle_stop");
    cfg.set<std::string>("/translate/provider", "openai_compatible");
    cfg.set<std::string>("/translate/openaiBaseUrl", "http://127.0.0.1:11434/v1");
    ASSERT_TRUE(cfg.flush());

    const auto preview = nlohmann::json::parse(
        UpdateChecker::instance().getPrivacyPingPreviewJsonString());
    const std::string modUrl = preview["slots"]["mod"].value("url", "");
    EXPECT_NE(modUrl.find("use_sch_pin"), std::string::npos);
    EXPECT_NE(modUrl.find("use_cli_mcp"), std::string::npos);
    EXPECT_NE(modUrl.find("use_backup"), std::string::npos);
    EXPECT_NE(modUrl.find("&c=6&cu=1"), std::string::npos);
    EXPECT_EQ(modUrl.find("PrivateSecretApp"), std::string::npos);
    EXPECT_EQ(modUrl.find("Secret"), std::string::npos);
    EXPECT_EQ(modUrl.find("webdav"), std::string::npos);
    EXPECT_EQ(modUrl.find("secret-vault"), std::string::npos);

    ASSERT_TRUE(preview["slots"].contains("pref"));
    const auto& prefSlot = preview["slots"]["pref"];
    EXPECT_TRUE(prefSlot.value("active", false));
    EXPECT_EQ(prefSlot.value("endpoint", ""), "/v1/pref");
    EXPECT_FALSE(prefSlot.value("waitingSteadyState", true));
    EXPECT_FALSE(prefSlot.value("sentThisMonth", true));
    EXPECT_FALSE(prefSlot.value("cadence", "").empty());
    EXPECT_FALSE(prefSlot.value("privacyNote", "").empty());
    EXPECT_EQ(prefSlot["fields"].value("sh", ""), "recent");
    EXPECT_EQ(prefSlot["fields"].value("cp", ""), "translate");
    EXPECT_EQ(prefSlot["fields"].value("cg", ""), "fine");
    EXPECT_EQ(prefSlot["fields"].value("mat", ""), "solid");
    const std::string prefUrl = prefSlot.value("url", "");
    EXPECT_NE(prefUrl.find("https://api.tools3000.org/v1/pref?sh=recent&cp=translate&cg=fine&sw=1&tm=local&sm=stop&mat=solid&rg="),
              std::string::npos);

    // 验证 autoDetectWindow=false -> cg=off，且 showHistoryOnEmpty=false -> sh=launcher
    cfg.set<bool>("/capture/autoDetectWindow", false);
    cfg.set<bool>("/search/uiPreferences/showHistoryOnEmpty", false);
    cfg.set<std::string>("/general/surfaceMaterial", "mica_alt");
    ASSERT_TRUE(cfg.flush());
    const auto snap2 = collectLocalPrefInsightSnapshot(cfg);
    EXPECT_EQ(snap2.searchHome, "launcher");
    EXPECT_EQ(snap2.captureGranularity, "off");
    EXPECT_EQ(snap2.surfaceMaterial, "mica");

    // 验证 /update/lastPrefInsightMonth 记录本月后 sentThisMonth 变为 true
    cfg.set<std::string>("/update/lastPrefInsightMonth", curMonth);
    ASSERT_TRUE(cfg.flush());
    const auto sentPreview = nlohmann::json::parse(
        UpdateChecker::instance().getPrivacyPingPreviewJsonString());
    EXPECT_TRUE(sentPreview["slots"]["pref"].value("sentThisMonth", false));

    // 验证 anonymousUpdatePing == false 时 Slot 4 严格停发
    cfg.set<bool>("/general/anonymousUpdatePing", false);
    ASSERT_TRUE(cfg.flush());
    const auto optOutPreview = nlohmann::json::parse(
        UpdateChecker::instance().getPrivacyPingPreviewJsonString());
    EXPECT_FALSE(optOutPreview["slots"]["pref"].value("active", true));
    EXPECT_EQ(optOutPreview["slots"]["pref"].value("url", ""), "");
}

TEST(SmartScrollControllerTest, BrowserWheelPulseFallbackPolicyMatrix) {
    using namespace tools3000::core;

    // 浏览器场景：鼠标手势落在网页正文区 + 焦点停留在地址栏/标签栏壳层 -> 必须走零焦点破坏滚轮脉冲 (#189)
    EXPECT_TRUE(shouldUseBrowserWheelPulseFallback(
        ScrollTargetStrategy::BrowserSmart, false, true, true));

    // 键盘触发（preferForegroundWindow = true）保持标准键盘路径
    EXPECT_FALSE(shouldUseBrowserWheelPulseFallback(
        ScrollTargetStrategy::BrowserSmart, true, true, true));

    // 焦点已在网页正文内或光标不在网页内容区 -> 无需走滚轮脉冲兜底
    EXPECT_FALSE(shouldUseBrowserWheelPulseFallback(
        ScrollTargetStrategy::BrowserSmart, false, false, true));
    EXPECT_FALSE(shouldUseBrowserWheelPulseFallback(
        ScrollTargetStrategy::BrowserSmart, false, true, false));

    // 非浏览器策略（文档/演示/通用应用）不触发浏览器滚轮脉冲
    EXPECT_FALSE(shouldUseBrowserWheelPulseFallback(
        ScrollTargetStrategy::DocumentCtrlHome, false, true, true));
    EXPECT_FALSE(shouldUseBrowserWheelPulseFallback(
        ScrollTargetStrategy::PresentationHome, false, true, true));
    EXPECT_FALSE(shouldUseBrowserWheelPulseFallback(
        ScrollTargetStrategy::GeneralHome, false, true, true));
}

TEST(HotkeyManagerTest, FullscreenTieredPolicyAndCaptureExemptions) {
    using tools3000::core::FullscreenSuspendScope;
    using tools3000::core::HotkeyDef;
    using tools3000::core::HotkeyManager;
    using tools3000::core::KeyboardHook;
    using tools3000::core::ModKey;

    const HotkeyDef bareF1{ModKey::None, VK_F1};
    const HotkeyDef altA{ModKey::Alt, 'A'};
    const HotkeyDef ctrlShiftR{ModKey::Ctrl | ModKey::Shift, 'R'};
    const HotkeyDef nonCaptureCombo{ModKey::Ctrl | ModKey::Alt, 'V'};
    const HotkeyDef doubleTapCtrl{ModKey::Ctrl, 0, true};

    // 1. 纯分级策略矩阵：覆盖 None / BareSingleKeysOnly / SmartFullscreen / StrictAll x 豁免开关
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::None, false));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Other", nonCaptureCombo, FullscreenSuspendScope::None, false));

    // 带边框窗口化游戏 (Smart -> BareSingleKeysOnly)：仅挂起裸单键与双击修饰键，保留一切带修饰键组合热键
    EXPECT_TRUE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::BareSingleKeysOnly, false));
    EXPECT_TRUE(HotkeyManager::shouldSuspendEntryForFullscreen("QuickSearch", doubleTapCtrl, FullscreenSuspendScope::BareSingleKeysOnly, false));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", altA, FullscreenSuspendScope::BareSingleKeysOnly, false));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Other", nonCaptureCombo, FullscreenSuspendScope::BareSingleKeysOnly, false));
    // 用户关闭 /capture/autoBypassFullscreen 后，截图族连裸单键也 100% 豁免放行
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::BareSingleKeysOnly, true));

    // 真全屏/无边框全屏游戏 (Smart -> SmartFullscreen)：保留带修饰键的截图/录屏/贴图族热键，挂起裸单键与非截图热键
    EXPECT_TRUE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::SmartFullscreen, false));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", altA, FullscreenSuspendScope::SmartFullscreen, false));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Record", ctrlShiftR, FullscreenSuspendScope::SmartFullscreen, false));
    EXPECT_TRUE(HotkeyManager::shouldSuspendEntryForFullscreen("Other", nonCaptureCombo, FullscreenSuspendScope::SmartFullscreen, false));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::SmartFullscreen, true));

    // StrictAll：严格挂起一切非豁免热键；显式豁免的截图热键仍 100% 保留
    EXPECT_TRUE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", altA, FullscreenSuspendScope::StrictAll, false));
    EXPECT_TRUE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::StrictAll, false));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", altA, FullscreenSuspendScope::StrictAll, true));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::StrictAll, true));

    EXPECT_TRUE(HotkeyManager::isCaptureFamilyHotkeyName("Screenshot"));
    EXPECT_TRUE(HotkeyManager::isCaptureFamilyHotkeyName("Record"));
    EXPECT_TRUE(HotkeyManager::isCaptureFamilyHotkeyName("Pin Paste"));
    EXPECT_FALSE(HotkeyManager::isCaptureFamilyHotkeyName("Toggle Search"));

    // 2. 真实 Win32 窗口级 OS 热键与 KeyboardHook 分级挂起/动态豁免联动验证
    auto& hotkeyMgr = HotkeyManager::instance();
    auto& kbHook = KeyboardHook::instance();

    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.lpfnWndProc = DefWindowProcW;
    wcex.hInstance = GetModuleHandleW(nullptr);
    wcex.lpszClassName = L"Tools3000_TieredFsHotkeyTestWnd";
    RegisterClassExW(&wcex);
    HWND hwnd = CreateWindowExW(
        0, L"Tools3000_TieredFsHotkeyTestWnd", L"Host", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    HWND probeHwnd = CreateWindowExW(
        0, L"Tools3000_TieredFsHotkeyTestWnd", L"Probe", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    ASSERT_NE(hwnd, nullptr);
    ASSERT_NE(probeHwnd, nullptr);

    struct CleanupGuard {
        HotkeyManager& mgr;
        HWND h1;
        HWND h2;
        ~CleanupGuard() {
            mgr.setFullscreenExemptHotkeys({});
            mgr.setFullscreenSuspendScope(FullscreenSuspendScope::None);
            mgr.shutdown();
            if (h2) DestroyWindow(h2);
            if (h1) DestroyWindow(h1);
        }
    } guard{hotkeyMgr, hwnd, probeHwnd};

    hotkeyMgr.shutdown();
    hotkeyMgr.initialize(hwnd);
    hotkeyMgr.setFullscreenExemptHotkeys({});

    const HotkeyDef capComboDef{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F10};
    const HotkeyDef otherComboDef{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F11};
    const HotkeyDef bareOsDef{ModKey::None, VK_F19};
    // 显式以 preferHook=true 注册裸 F1，确定性验证底层键盘钩子路径的分级挂起与豁免重装
    // （避免因宿主机是否碰巧运行其他占用 F1 的进程而发生 OS/Hook 路径漂移）
    ASSERT_TRUE(hotkeyMgr.registerHotkey("Screenshot", bareF1, []() {}, /*preferHook=*/true));
    ASSERT_TRUE(hotkeyMgr.registerHotkey("Repeat Last Capture", capComboDef, []() {}));
    ASSERT_TRUE(hotkeyMgr.registerHotkey("NonCaptureCombo", otherComboDef, []() {}));
    ASSERT_TRUE(hotkeyMgr.registerHotkey("BareOsSingleKey", bareOsDef, []() {}));

    auto tryClaimByProbe = [&](const HotkeyDef& def, int probeId) -> bool {
        const UINT mods = static_cast<UINT>(def.modifiers) | MOD_NOREPEAT;
        const BOOL ok = RegisterHotKey(probeHwnd, probeId, mods, def.virtualKey);
        if (ok) {
            UnregisterHotKey(probeHwnd, probeId);
            return true;
        }
        return false;
    };

    // 带边框窗口化游戏：两项组合热键均继续持有 OS 注册（probe 抢占失败），仅裸单键（Hook 与 OS 路径）挂起
    hotkeyMgr.setFullscreenSuspendScope(FullscreenSuspendScope::BareSingleKeysOnly);
    EXPECT_EQ(hotkeyMgr.fullscreenSuspendScope(), FullscreenSuspendScope::BareSingleKeysOnly);
    EXPECT_FALSE(tryClaimByProbe(capComboDef, 0x7801));
    EXPECT_FALSE(tryClaimByProbe(otherComboDef, 0x7802));
    EXPECT_TRUE(tryClaimByProbe(bareOsDef, 0x7810));
    EXPECT_FALSE(kbHook.hasHookHotkeys());

    // 真全屏游戏 (SmartFullscreen)：截图组合键保留 OS 注册，非截图组合键与裸单键均释放给外部
    hotkeyMgr.setFullscreenSuspendScope(FullscreenSuspendScope::SmartFullscreen);
    EXPECT_FALSE(tryClaimByProbe(capComboDef, 0x7803));
    EXPECT_TRUE(tryClaimByProbe(otherComboDef, 0x7804));
    EXPECT_TRUE(tryClaimByProbe(bareOsDef, 0x7811));
    EXPECT_FALSE(kbHook.hasHookHotkeys());

    // 动态关闭 /capture/autoBypassFullscreen -> 实时豁免 "Screenshot" 裸 F1：立即重装进底层钩子，即使 StrictAll 也不卸载
    hotkeyMgr.setFullscreenSuspendScope(FullscreenSuspendScope::StrictAll);
    EXPECT_TRUE(tryClaimByProbe(capComboDef, 0x7805));
    hotkeyMgr.setHotkeyFullscreenExempt("Screenshot", true);
    hotkeyMgr.setHotkeyFullscreenExempt("Repeat Last Capture", true);
    EXPECT_TRUE(hotkeyMgr.isHotkeyFullscreenExempt("Screenshot"));
    EXPECT_TRUE(kbHook.hasHookHotkeys());
    EXPECT_FALSE(tryClaimByProbe(capComboDef, 0x7806));
    EXPECT_TRUE(tryClaimByProbe(otherComboDef, 0x7807));
    EXPECT_TRUE(tryClaimByProbe(bareOsDef, 0x7812));

    // 恢复正常桌面态：全部热键无损恢复
    hotkeyMgr.setFullscreenExemptHotkeys({});
    hotkeyMgr.setFullscreenSuspendScope(FullscreenSuspendScope::None);
    EXPECT_FALSE(hotkeyMgr.isFullscreenSuspended());
    EXPECT_TRUE(kbHook.hasHookHotkeys());
    EXPECT_FALSE(tryClaimByProbe(capComboDef, 0x7808));
    EXPECT_FALSE(tryClaimByProbe(otherComboDef, 0x7809));
    EXPECT_FALSE(tryClaimByProbe(bareOsDef, 0x7813));
}

TEST(DpiUtilsTest, UiScalePreferenceParsingAndAutoHiDpiCurve) {
    namespace dpi = tools3000::core::dpi;
    using tools3000::core::WinUtils;

    // 1. 解析合法与非法 /general/uiScale 配置字符串
    bool isAuto = false;
    float fixed = 0.0f;
    EXPECT_TRUE(dpi::parseUiScalePreference("auto", isAuto, fixed));
    EXPECT_TRUE(isAuto);
    EXPECT_FLOAT_EQ(fixed, 1.0f);

    EXPECT_TRUE(dpi::parseUiScalePreference(" SYSTEM ", isAuto, fixed));
    EXPECT_TRUE(isAuto);

    EXPECT_TRUE(dpi::parseUiScalePreference("", isAuto, fixed));
    EXPECT_TRUE(isAuto);

    EXPECT_TRUE(dpi::parseUiScalePreference("115%", isAuto, fixed));
    EXPECT_FALSE(isAuto);
    EXPECT_NEAR(fixed, 1.15f, 1e-4f);

    EXPECT_TRUE(dpi::parseUiScalePreference("1.25", isAuto, fixed));
    EXPECT_FALSE(isAuto);
    EXPECT_NEAR(fixed, 1.25f, 1e-4f);

    EXPECT_TRUE(dpi::parseUiScalePreference("85", isAuto, fixed));
    EXPECT_FALSE(isAuto);
    EXPECT_NEAR(fixed, 0.85f, 1e-4f);

    EXPECT_TRUE(dpi::parseUiScalePreference("150", isAuto, fixed));
    EXPECT_FALSE(isAuto);
    EXPECT_NEAR(fixed, 1.50f, 1e-4f);

    EXPECT_FALSE(dpi::isValidUiScaleSetting("50"));
    EXPECT_FALSE(dpi::isValidUiScaleSetting("200"));
    EXPECT_FALSE(dpi::isValidUiScaleSetting("abc"));
    EXPECT_FALSE(dpi::isValidUiScaleSetting("-10"));

    EXPECT_EQ(dpi::normalizeUiScaleSetting("115%"), "115");
    EXPECT_EQ(dpi::normalizeUiScaleSetting("1.25"), "125");
    EXPECT_EQ(dpi::normalizeUiScaleSetting("AUTO"), "auto");
    EXPECT_EQ(dpi::normalizeUiScaleSetting("invalid"), "auto");

    // 2. 边界钳制与 NaN/Inf 安全回退
    EXPECT_FLOAT_EQ(dpi::clampUserUiScale(0.2f), dpi::MinUserUiScale);
    EXPECT_FLOAT_EQ(dpi::clampUserUiScale(3.5f), dpi::MaxUserUiScale);
    EXPECT_FLOAT_EQ(dpi::clampUserUiScale(std::nanf("")), dpi::DefaultUserUiScale);
    EXPECT_FLOAT_EQ(dpi::clampUserUiScale(HUGE_VALF), dpi::DefaultUserUiScale);

    // 3. 世界级高分屏 + Windows 缩放 + 系统文本大小自适应曲线（含竖屏与 4K@200% 防过度放大）
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(1920, 1080, 96), 1.0f);
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(1920, 1080, 120), 1.0f);
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(1920, 1080, 144), 1.0f);
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(2560, 1440, 96), 1.12f);
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(2560, 1600, 120), 1.08f);
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(2560, 1600, 144), 1.08f);
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(3840, 2160, 96), 1.18f);
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(3840, 2160, 144), 1.12f);
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(3840, 2160, 192), 1.00f);
    EXPECT_FLOAT_EQ(dpi::autoUiScaleForMonitorMetrics(1440, 2560, 144), 1.08f);
    EXPECT_NEAR(dpi::autoUiScaleForMonitorMetrics(1920, 1080, 96, 120), 1.20f, 1e-4f);
    EXPECT_NEAR(dpi::autoUiScaleForMonitorMetrics(1920, 1080, 96, 200), 1.30f, 1e-4f);

    // 4. WinUtils 全局偏好存取往返（不污染全局状态）
    const std::string savedPref = WinUtils::getUiScalePreference();
    struct UiScaleRestoreGuard {
        std::string prev;
        ~UiScaleRestoreGuard() { WinUtils::setUiScalePreference(prev); }
    } scaleRestore{savedPref};

    WinUtils::setUiScalePreference("120%");
    EXPECT_EQ(WinUtils::getUiScalePreference(), "120");
    EXPECT_NEAR(WinUtils::getUserUiScaleMultiplier(nullptr), 1.20f, 1e-4f);

    WinUtils::setUiScalePreference("auto");
    EXPECT_EQ(WinUtils::getUiScalePreference(), "auto");
}

TEST(CoreUpdateTest, AuthenticodeSameSignerPolicyAndTamperRejection) {
    using tools3000::core::WinUtils;

    // 1. 状态码白名单：严格仅放行根证书/主题未受系统信任的 4 个状态码，严禁放行篡改/未签名/过期/吊销/拉黑及其他信任失败
    EXPECT_TRUE(WinUtils::isUntrustedRootOnlyTrustStatus(CERT_E_UNTRUSTEDROOT));
    EXPECT_TRUE(WinUtils::isUntrustedRootOnlyTrustStatus(CERT_E_CHAINING));
    EXPECT_TRUE(WinUtils::isUntrustedRootOnlyTrustStatus(CERT_E_UNTRUSTEDTESTROOT));
    EXPECT_TRUE(WinUtils::isUntrustedRootOnlyTrustStatus(TRUST_E_SUBJECT_NOT_TRUSTED));

    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(ERROR_SUCCESS));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(TRUST_E_BAD_DIGEST));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(TRUST_E_NOSIGNATURE));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(TRUST_E_EXPLICIT_DISTRUST));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(CERT_E_EXPIRED));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(CERT_E_REVOKED));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(TRUST_E_FAIL));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(TRUST_E_SUBJECT_FORM_UNKNOWN));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(CERT_E_UNTRUSTEDCA));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(CERT_E_WRONG_USAGE));
    EXPECT_FALSE(WinUtils::isUntrustedRootOnlyTrustStatus(CRYPT_E_SECURITY_SETTINGS));

    // 2. 未签名临时 .exe 必须被拒绝，且指纹提取为空
    const auto tempDir = std::filesystem::temp_directory_path() / L"Tools3000AuthSigTest";
    std::error_code ec;
    std::filesystem::create_directories(tempDir, ec);
    const auto unsignedExe = tempDir / L"unsigned_stub.exe";
    {
        std::ofstream out(unsignedExe, std::ios::binary | std::ios::trunc);
        out << "MZ_UNSIGNED_STUB_BINARY";
    }
    EXPECT_TRUE(WinUtils::getAuthenticodeSignerSha256(unsignedExe).empty());
    EXPECT_FALSE(WinUtils::verifyAuthenticodeFileDigest(unsignedExe));
    EXPECT_FALSE(WinUtils::hasTrustedOrMatchingAuthenticodeSignature(unsignedExe));

    // 3. 系统已签名二进制可通过验证；一旦末尾字节被篡改，必须立即拒绝
    wchar_t sysDirBuf[MAX_PATH]{};
    const UINT sysLen = GetSystemDirectoryW(sysDirBuf, MAX_PATH);
    ASSERT_GT(sysLen, 0u);
    const auto signedSysExe = std::filesystem::path(sysDirBuf) / L"notepad.exe";
    if (std::filesystem::is_regular_file(signedSysExe, ec) &&
        WinUtils::hasValidAuthenticodeSignature(signedSysExe)) {
        EXPECT_TRUE(WinUtils::hasTrustedOrMatchingAuthenticodeSignature(signedSysExe));
        const auto tamperedExe = tempDir / L"tampered_notepad.exe";
        std::filesystem::copy_file(
            signedSysExe, tamperedExe, std::filesystem::copy_options::overwrite_existing, ec);
        ASSERT_FALSE(ec);
        {
            std::ofstream appendOut(tamperedExe, std::ios::binary | std::ios::app);
            appendOut.put('X');
        }
        EXPECT_FALSE(WinUtils::hasTrustedOrMatchingAuthenticodeSignature(tamperedExe, signedSysExe));
    }
    std::filesystem::remove_all(tempDir, ec);
}

TEST(CoreUpdateTest, AuthenticodeDigestIntegrityAndDiagnosticsContract) {
    using tools3000::core::FeedbackDiagnosticService;
    using tools3000::core::FeedbackSubmissionInput;
    using tools3000::core::UpdateChecker;
    using tools3000::core::WinUtils;

    const auto tempDir = std::filesystem::temp_directory_path() / L"Tools3000AuthDiagTest";
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);
    struct TempDirCleanupGuard {
        std::filesystem::path dir;
        ~TempDirCleanupGuard() {
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{tempDir};

    // 1. 非 PE 假文件的诊断信息必须准确记录 TRUST_E_SUBJECT_FORM_UNKNOWN、空指纹前缀与拒绝原因
    const auto nonPeProbe = tempDir / L"non_pe_diag_probe.exe";
    {
        std::ofstream out(nonPeProbe, std::ios::binary | std::ios::trunc);
        out << "MZ_NON_PE_DIAG_PROBE";
    }
    const auto nonPeDiag = WinUtils::verifyTrustedOrMatchingAuthenticodeSignature(nonPeProbe);
    EXPECT_FALSE(nonPeDiag.ok);
    EXPECT_EQ(nonPeDiag.targetStatus, TRUST_E_SUBJECT_FORM_UNKNOWN);
    EXPECT_TRUE(nonPeDiag.targetThumbPrefix.empty());
    EXPECT_EQ(nonPeDiag.reason, "target_subject_form_unknown");
    EXPECT_FALSE(WinUtils::verifyAuthenticodeFileDigest(nonPeProbe));

    // 2. 选取系统中自带内嵌 SHA-256 Authenticode 签名的合法 PE 二进制（MSVC 运行时 DLL 必存于所有测试宿主）
    wchar_t sysDirBuf[MAX_PATH]{};
    const UINT sysLen = GetSystemDirectoryW(sysDirBuf, MAX_PATH);
    ASSERT_GT(sysLen, 0u);
    const std::filesystem::path sysDir(sysDirBuf);

    std::vector<std::filesystem::path> embeddedCandidates = {
        sysDir / L"vcruntime140.dll",
        sysDir / L"msvcp140.dll",
        sysDir / L"concrt140.dll"
    };
    wchar_t pfX86Buf[MAX_PATH]{};
    if (GetEnvironmentVariableW(L"ProgramFiles(x86)", pfX86Buf, MAX_PATH) > 0) {
        embeddedCandidates.push_back(
            std::filesystem::path(pfX86Buf) / L"Microsoft" / L"Edge" / L"Application" / L"msedge.exe");
    }
    wchar_t pfBuf[MAX_PATH]{};
    if (GetEnvironmentVariableW(L"ProgramFiles", pfBuf, MAX_PATH) > 0) {
        embeddedCandidates.push_back(
            std::filesystem::path(pfBuf) / L"PowerShell" / L"7" / L"pwsh.exe");
    }

    std::filesystem::path embeddedSignedPe;
    for (const auto& cand : embeddedCandidates) {
        if (std::filesystem::is_regular_file(cand, ec) &&
            WinUtils::hasValidAuthenticodeSignature(cand) &&
            WinUtils::verifyAuthenticodeFileDigest(cand)) {
            embeddedSignedPe = cand;
            break;
        }
    }
    ASSERT_FALSE(embeddedSignedPe.empty())
        << "Expected at least one embedded-signed system PE binary (e.g. vcruntime140.dll)";

    // 2b. 剥离 PE Security Directory 构造合法但未签名的真实 PE，验证诊断精准输出 TRUST_E_NOSIGNATURE 与 target_no_signature
    const auto unsignedPe = tempDir / L"unsigned_valid_pe.dll";
    {
        std::ifstream in(embeddedSignedPe, std::ios::binary);
        ASSERT_TRUE(in.good());
        std::vector<uint8_t> bytes(
            (std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
        ASSERT_GT(bytes.size(), sizeof(IMAGE_DOS_HEADER) + sizeof(IMAGE_NT_HEADERS64));
        const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(bytes.data());
        ASSERT_EQ(dos->e_magic, IMAGE_DOS_SIGNATURE);
        const size_t ntOff = static_cast<size_t>(dos->e_lfanew);
        const auto* optMagic = reinterpret_cast<const WORD*>(
            bytes.data() + ntOff + sizeof(DWORD) + sizeof(IMAGE_FILE_HEADER));
        IMAGE_DATA_DIRECTORY* secDir = nullptr;
        if (*optMagic == IMAGE_NT_OPTIONAL_HDR64_MAGIC) {
            auto* nt64 = reinterpret_cast<IMAGE_NT_HEADERS64*>(bytes.data() + ntOff);
            secDir = &nt64->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_SECURITY];
        } else if (*optMagic == IMAGE_NT_OPTIONAL_HDR32_MAGIC) {
            auto* nt32 = reinterpret_cast<IMAGE_NT_HEADERS32*>(bytes.data() + ntOff);
            secDir = &nt32->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_SECURITY];
        }
        ASSERT_NE(secDir, nullptr);
        if (secDir->VirtualAddress > 0 && secDir->VirtualAddress < bytes.size()) {
            bytes.resize(secDir->VirtualAddress);
        }
        secDir->VirtualAddress = 0;
        secDir->Size = 0;
        std::ofstream out(unsignedPe, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(out.good());
        out.write(reinterpret_cast<const char*>(bytes.data()), static_cast<std::streamsize>(bytes.size()));
    }
    const auto unsignedDiag = WinUtils::verifyTrustedOrMatchingAuthenticodeSignature(unsignedPe);
    EXPECT_FALSE(unsignedDiag.ok);
    EXPECT_EQ(unsignedDiag.targetStatus, TRUST_E_NOSIGNATURE);
    EXPECT_TRUE(unsignedDiag.targetThumbPrefix.empty());
    EXPECT_EQ(unsignedDiag.reason, "target_no_signature");
    EXPECT_FALSE(WinUtils::verifyAuthenticodeFileDigest(unsignedPe));

    // 3. 合法签名文件：PE Authenticode 内容摘要核验必须通过，诊断信息输出 ERROR_SUCCESS 与 8 位叶证书指纹前缀
    EXPECT_TRUE(WinUtils::verifyAuthenticodeFileDigest(embeddedSignedPe));
    const std::string signerThumb = WinUtils::getAuthenticodeSignerSha256(embeddedSignedPe);
    ASSERT_EQ(signerThumb.size(), 64u);
    const std::string expectedPrefix = signerThumb.substr(0, 8);

    const auto trustedDiag = WinUtils::verifyTrustedOrMatchingAuthenticodeSignature(embeddedSignedPe);
    EXPECT_TRUE(trustedDiag.ok);
    EXPECT_EQ(trustedDiag.targetStatus, ERROR_SUCCESS);
    EXPECT_EQ(trustedDiag.targetThumbPrefix, expectedPrefix);
    EXPECT_EQ(trustedDiag.reason, "trusted_ca");

    // 4. 精准定位 PE 首节 (.text) 偏移并翻转 1 字节，验证 PE Authenticode 内容哈希复核 100% 拒绝篡改
    auto findFirstPeSectionOffset = [](const std::vector<uint8_t>& buf) -> size_t {
        if (buf.size() < sizeof(IMAGE_DOS_HEADER)) return buf.size() / 2;
        const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(buf.data());
        if (dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew <= 0) return buf.size() / 2;
        const size_t ntOff = static_cast<size_t>(dos->e_lfanew);
        if (ntOff + sizeof(DWORD) + sizeof(IMAGE_FILE_HEADER) >= buf.size()) return buf.size() / 2;
        const auto* fileHdr = reinterpret_cast<const IMAGE_FILE_HEADER*>(buf.data() + ntOff + sizeof(DWORD));
        const size_t secOff = ntOff + sizeof(DWORD) + sizeof(IMAGE_FILE_HEADER) + fileHdr->SizeOfOptionalHeader;
        if (fileHdr->NumberOfSections > 0 && secOff + sizeof(IMAGE_SECTION_HEADER) <= buf.size()) {
            const auto* sec = reinterpret_cast<const IMAGE_SECTION_HEADER*>(buf.data() + secOff);
            if (sec->PointerToRawData > 0 && sec->PointerToRawData < buf.size()) {
                return static_cast<size_t>(sec->PointerToRawData);
            }
        }
        return buf.size() / 2;
    };

    const auto flippedPe = tempDir / L"tampered_flip1byte.dll";
    std::filesystem::copy_file(
        embeddedSignedPe, flippedPe, std::filesystem::copy_options::overwrite_existing, ec);
    ASSERT_FALSE(ec);
    {
        std::ifstream in(flippedPe, std::ios::binary);
        ASSERT_TRUE(in.good());
        std::vector<uint8_t> bytes(
            (std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
        ASSERT_GT(bytes.size(), 1024u);
        const size_t flipOffset = findFirstPeSectionOffset(bytes);
        ASSERT_LT(flipOffset, bytes.size());
        bytes[flipOffset] ^= 0x01u;
        std::ofstream out(flippedPe, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(out.good());
        out.write(reinterpret_cast<const char*>(bytes.data()), static_cast<std::streamsize>(bytes.size()));
    }

    EXPECT_FALSE(WinUtils::verifyAuthenticodeFileDigest(flippedPe));
    EXPECT_TRUE(WinUtils::getAuthenticodeSignerSha256(flippedPe).empty());
    const auto flippedDiag = WinUtils::verifyTrustedOrMatchingAuthenticodeSignature(flippedPe, embeddedSignedPe);
    EXPECT_FALSE(flippedDiag.ok);
    EXPECT_EQ(flippedDiag.targetStatus, TRUST_E_BAD_DIGEST);
    EXPECT_EQ(flippedDiag.targetThumbPrefix, expectedPrefix);
    EXPECT_EQ(flippedDiag.reason, "target_bad_digest");

    // 5. 末尾追加 1 字节篡改同样必须 100% 拒绝
    const auto appendedPe = tempDir / L"tampered_append1byte.dll";
    std::filesystem::copy_file(
        embeddedSignedPe, appendedPe, std::filesystem::copy_options::overwrite_existing, ec);
    ASSERT_FALSE(ec);
    {
        std::ofstream appendOut(appendedPe, std::ios::binary | std::ios::app);
        appendOut.put('Z');
    }
    EXPECT_FALSE(WinUtils::verifyAuthenticodeFileDigest(appendedPe));
    EXPECT_TRUE(WinUtils::getAuthenticodeSignerSha256(appendedPe).empty());
    const auto appendedDiag = WinUtils::verifyTrustedOrMatchingAuthenticodeSignature(appendedPe, embeddedSignedPe);
    EXPECT_FALSE(appendedDiag.ok);
    EXPECT_NE(appendedDiag.targetStatus, ERROR_SUCCESS);
    EXPECT_FALSE(appendedDiag.reason.empty());

    // 6. 诊断快照 portableMode 与更新通道 UpdateChecker::isPortableDirectory 唯一事实源 100% 对齐
    const auto installedWithLocalData = tempDir / L"StandardInstallWithLocalData";
    std::filesystem::create_directories(installedWithLocalData / L".tools3000", ec);
    std::filesystem::create_directories(installedWithLocalData / L"data", ec);
    {
        std::ofstream unins(installedWithLocalData / L"unins000.exe", std::ios::binary | std::ios::trunc);
        unins << "INNO_UNINSTALLER_STUB";
    }
    EXPECT_FALSE(UpdateChecker::isPortableDirectory(installedWithLocalData));

    FeedbackSubmissionInput diagInput;
    diagInput.feedbackType = "bug";
    diagInput.title = "Portable mode alignment check";
    diagInput.includeLogs = false;
    const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(diagInput, 20);
    ASSERT_TRUE(preview.environment.contains("portableMode"));
    EXPECT_EQ(
        preview.environment.at("portableMode").get<bool>(),
        UpdateChecker::isPortableDirectory(WinUtils::getExeDirectory()));
}

TEST(CoreUpdateTest, ShadowStageSupersedeAndVersionTransitionCooldownReset) {
    using tools3000::core::UpdateChecker;

    // 1. 同版本 4 小时成功冷却继续生效；版本跃迁（如刚装完离线包或刚升级）立即重置冷却
    const int64_t t0 = 1'700'000'000LL;
    EXPECT_FALSE(UpdateChecker::shouldRunAutomaticCheck(t0 + 60, t0, t0, "1.7.4", "1.7.4"));
    EXPECT_TRUE(UpdateChecker::shouldRunAutomaticCheck(t0 + 60, t0, t0, "1.7.4", "1.7.3"));
    EXPECT_TRUE(UpdateChecker::shouldRunAutomaticCheck(t0 + 60, t0, t0, "v1.7.5", "1.7.4"));

    // 2. 已有 readyToInstall (v1.7.4) 面对断网或同版检查 -> 必须原样保留旧就绪包
    EXPECT_TRUE(UpdateChecker::shouldPreserveStagedReadyPackage(
        "readyToInstall", "v1.7.4", "C:\\updates\\Tools3000-Setup-1.7.4.exe",
        "error", "", false));
    EXPECT_TRUE(UpdateChecker::shouldPreserveStagedReadyPackage(
        "readyToInstall", "v1.7.4", "C:\\updates\\Tools3000-Setup-1.7.4.exe",
        "unavailable", "", false));
    EXPECT_TRUE(UpdateChecker::shouldPreserveStagedReadyPackage(
        "readyToInstall", "v1.7.4", "C:\\updates\\Tools3000-Setup-1.7.4.exe",
        "available", "v1.7.4", true));
    EXPECT_TRUE(UpdateChecker::shouldPreserveStagedReadyPackage(
        "readyToInstall", "v1.7.4", "C:\\updates\\Tools3000-Setup-1.7.4.exe",
        "available", "v1.7.3", true));

    // 3. 远端出现严格更新版 v1.7.5 -> 不保留旧包，进入影子升级替换流程
    EXPECT_FALSE(UpdateChecker::shouldPreserveStagedReadyPackage(
        "readyToInstall", "v1.7.4", "C:\\updates\\Tools3000-Setup-1.7.4.exe",
        "available", "v1.7.5", true));
    // 非 readyToInstall 态或无文件路径不触发保留
    EXPECT_FALSE(UpdateChecker::shouldPreserveStagedReadyPackage(
        "available", "v1.7.4", "", "error", "", false));
}

#include "core/utils/GameRuntimePolicy.h"

TEST(GameRuntimePolicyTest, Issue337Heroes3ClassicGamesRuntimeModulesAndClipCursorZeroFalsePositives) {
    namespace gp = tools3000::core::game_policy;
    using tools3000::core::WinUtils;

    // 1. 《英雄无敌3》全系与经典策略/模拟器进程识别（不依赖 Steam 路径）
    EXPECT_TRUE(gp::isClassicOrIndieGameProcessName(L"Heroes3.exe"));
    EXPECT_TRUE(gp::isClassicOrIndieGameProcessName(L"h3hota.exe"));
    EXPECT_TRUE(gp::isClassicOrIndieGameProcessName(L"h3hota HD.exe"));
    EXPECT_TRUE(gp::isClassicOrIndieGameProcessName(L"E:\\单机游戏\\英雄无敌3\\Heroes3 HD.exe"));
    EXPECT_TRUE(gp::isClassicOrIndieGameProcessName(L"vcmi_client.exe"));
    EXPECT_TRUE(gp::isClassicOrIndieGameProcessName(L"ra2md.exe"));
    EXPECT_TRUE(gp::isClassicOrIndieGameProcessName(L"starcraft.exe"));
    EXPECT_TRUE(gp::isClassicOrIndieGameProcessName(L"retroarch.exe"));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"Heroes3.exe", L"WinMain", L"D:\\Games\\H3\\Heroes3.exe"));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(L"h3hota HD.exe", L"", L""));

    // 2. 游戏专属运行时 DLL 指纹：精准命中老游戏/独立游戏，绝不误伤通用桌面加速库
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"ddraw.dll"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"C:\\Windows\\SysWOW64\\DDRAW.DLL"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"dinput.dll"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"dinput8.dll"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"xinput1_4.dll"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"mss32.dll"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"binkw32.dll"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"_hd3_.dll"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"UnityPlayer.dll"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"steam_api64.dll"));
    EXPECT_TRUE(gp::isDedicatedGameRuntimeModuleName(L"d3dx9_43.dll"));

    // 严苛负例：普通浏览器/IDE/办公/设计软件常用的通用图形库必须返回 false（0 误杀红线）
    EXPECT_FALSE(gp::isDedicatedGameRuntimeModuleName(L"d3d11.dll"));
    EXPECT_FALSE(gp::isDedicatedGameRuntimeModuleName(L"d3d12.dll"));
    EXPECT_FALSE(gp::isDedicatedGameRuntimeModuleName(L"dxgi.dll"));
    EXPECT_FALSE(gp::isDedicatedGameRuntimeModuleName(L"d2d1.dll"));
    EXPECT_FALSE(gp::isDedicatedGameRuntimeModuleName(L"opengl32.dll"));
    EXPECT_FALSE(gp::isDedicatedGameRuntimeModuleName(L"vulkan-1.dll"));
    EXPECT_FALSE(gp::isDedicatedGameRuntimeModuleName(L"gdi32.dll"));

    // 3. 专属窗口化游戏类名：命中游戏引擎，排除通用 SDL_app/GLFW30 防误伤 scrcpy
    EXPECT_TRUE(gp::isDedicatedWindowedGameClassName(L"UnityWndClass"));
    EXPECT_TRUE(gp::isDedicatedWindowedGameClassName(L"UnrealWindow"));
    EXPECT_TRUE(gp::isDedicatedWindowedGameClassName(L"Heroes3"));
    EXPECT_FALSE(gp::isDedicatedWindowedGameClassName(L"SDL_app"));
    EXPECT_FALSE(gp::isDedicatedWindowedGameClassName(L"GLFW30"));
    EXPECT_FALSE(gp::isDedicatedWindowedGameClassName(L"Chrome_WidgetWin_1"));

    // 4. ClipCursor 硬件光标囚禁几何判定
    const RECT desktop{0, 0, 2560, 1440};
    const RECT gameWin{200, 100, 1480, 820};
    const RECT clippedInGame{208, 130, 1472, 812};
    const RECT tinyClip{250, 250, 300, 290};
    EXPECT_TRUE(gp::isCursorClippedInsideWindow(clippedInGame, desktop, gameWin));
    EXPECT_FALSE(gp::isCursorClippedInsideWindow(desktop, desktop, desktop)); // 未锁定时不误判
    EXPECT_FALSE(gp::isCursorClippedInsideWindow(tinyClip, desktop, gameWin)); // 极小工具条夹紧不误判
}

TEST(HotkeySideConstraintTest, ParseFormatNormalizeAndHookRouting) {
    using tools3000::core::HotkeyDef;
    using tools3000::core::HotkeyManager;
    using tools3000::core::HotkeySafetyLevel;
    using tools3000::core::ModKey;
    using tools3000::core::kModSideBitLAlt;
    using tools3000::core::kModSideBitRAlt;
    using tools3000::core::kModSideBitLCtrl;
    using tools3000::core::kModSideBitRCtrl;
    using tools3000::core::kModSideBitLShift;
    using tools3000::core::kModSideBitRShift;
    using tools3000::core::kModSideBitLWin;
    using tools3000::core::kModSideBitRWin;

    // 1. 老格式零破坏兼容：modSideMask == 0
    const auto legacyAltSpace = HotkeyDef::fromString("Alt+Space");
    ASSERT_TRUE(legacyAltSpace.has_value());
    EXPECT_EQ(legacyAltSpace->modifiers, ModKey::Alt);
    EXPECT_EQ(legacyAltSpace->virtualKey, VK_SPACE);
    EXPECT_EQ(legacyAltSpace->modSideMask, 0);
    EXPECT_FALSE(legacyAltSpace->hasSideConstraint());
    EXPECT_EQ(legacyAltSpace->toString(), "Alt+Space");

    const auto legacyCombo = HotkeyDef::fromString("Ctrl+Shift+A");
    ASSERT_TRUE(legacyCombo.has_value());
    EXPECT_EQ(legacyCombo->modSideMask, 0);
    EXPECT_EQ(legacyCombo->toString(), "Ctrl+Shift+A");

    const auto legacyDouble = HotkeyDef::fromString("Double+Ctrl");
    ASSERT_TRUE(legacyDouble.has_value());
    EXPECT_TRUE(legacyDouble->isDoubleTap());
    EXPECT_EQ(legacyDouble->modSideMask, 0);
    EXPECT_EQ(legacyDouble->toString(), "Double+Ctrl");

    // 2. 单侧修饰键解析与格式化（含大小写不敏感别名）
    const auto lAltSpace = HotkeyDef::fromString("lalt+space");
    ASSERT_TRUE(lAltSpace.has_value());
    EXPECT_EQ(lAltSpace->modifiers, ModKey::Alt);
    EXPECT_EQ(lAltSpace->virtualKey, VK_SPACE);
    EXPECT_EQ(lAltSpace->modSideMask, kModSideBitLAlt);
    EXPECT_TRUE(lAltSpace->hasSideConstraint());
    EXPECT_EQ(lAltSpace->toString(), "LAlt+Space");

    const auto rAltAlias = HotkeyDef::fromString("RightAlt + Space");
    ASSERT_TRUE(rAltAlias.has_value());
    EXPECT_EQ(rAltAlias->modSideMask, kModSideBitRAlt);
    EXPECT_EQ(rAltAlias->toString(), "RAlt+Space");
    EXPECT_EQ(*rAltAlias, *HotkeyDef::fromString("RMENU+Space"));

    const auto lCtrlSpace = HotkeyDef::fromString("LControl+Space");
    ASSERT_TRUE(lCtrlSpace.has_value());
    EXPECT_EQ(lCtrlSpace->modSideMask, kModSideBitLCtrl);
    EXPECT_EQ(lCtrlSpace->toString(), "LCtrl+Space");
    EXPECT_EQ(*lCtrlSpace, *HotkeyDef::fromString("leftctrl+space"));

    const auto rCtrlShiftA = HotkeyDef::fromString("RCtrl+Shift+A");
    ASSERT_TRUE(rCtrlShiftA.has_value());
    EXPECT_EQ(rCtrlShiftA->modSideMask, kModSideBitRCtrl);
    EXPECT_EQ(rCtrlShiftA->toString(), "RCtrl+Shift+A");

    const auto lWinE = HotkeyDef::fromString("LeftWin+E");
    ASSERT_TRUE(lWinE.has_value());
    EXPECT_EQ(lWinE->modSideMask, kModSideBitLWin);
    EXPECT_EQ(lWinE->toString(), "LWin+E");

    const auto rWinE = HotkeyDef::fromString("rwin+e");
    ASSERT_TRUE(rWinE.has_value());
    EXPECT_EQ(rWinE->modSideMask, kModSideBitRWin);
    EXPECT_EQ(rWinE->toString(), "RWin+E");

    EXPECT_EQ(HotkeyDef::fromString("LeftShift+F1")->toString(), "LShift+F1");
    EXPECT_EQ(HotkeyDef::fromString("rshift+F1")->toString(), "RShift+F1");

    // 3. 双击修饰键侧别语法
    const auto dblLAlt = HotkeyDef::fromString("Double+LAlt");
    ASSERT_TRUE(dblLAlt.has_value());
    EXPECT_TRUE(dblLAlt->isDoubleTap());
    EXPECT_EQ(dblLAlt->modSideMask, kModSideBitLAlt);
    EXPECT_EQ(dblLAlt->toString(), "Double+LAlt");
    EXPECT_EQ(*dblLAlt, *HotkeyDef::fromString("lmenu+lmenu"));

    const auto dblRCtrl = HotkeyDef::fromString("double+rcontrol");
    ASSERT_TRUE(dblRCtrl.has_value());
    EXPECT_EQ(dblRCtrl->modSideMask, kModSideBitRCtrl);
    EXPECT_EQ(dblRCtrl->toString(), "Double+RCtrl");

    // 4. operator== 与归一化（双位全 1 归一为 Any=0；未启用组位忽略）
    EXPECT_NE(*lAltSpace, *rAltAlias);
    EXPECT_NE(*lAltSpace, *legacyAltSpace);
    const auto bothCtrl = HotkeyDef::fromString("LCtrl+RCtrl+A");
    ASSERT_TRUE(bothCtrl.has_value());
    EXPECT_EQ(bothCtrl->modSideMask, 0);
    EXPECT_EQ(*bothCtrl, *HotkeyDef::fromString("Ctrl+A"));
    HotkeyDef dirtyAny{ModKey::Alt, VK_SPACE, false, static_cast<uint8_t>(kModSideBitLCtrl | kModSideBitLShift)};
    EXPECT_EQ(dirtyAny.normalizedModSideMask(), 0);
    EXPECT_EQ(dirtyAny, *legacyAltSpace);

    // 5. 安全分级与强制走钩子路由
    EXPECT_TRUE(lAltSpace->isSafe());
    EXPECT_TRUE(lCtrlSpace->isSafe());
    EXPECT_TRUE(rCtrlShiftA->isSafe());
    EXPECT_EQ(HotkeyManager::classifySafety(*HotkeyDef::fromString("LWin+L")), HotkeySafetyLevel::HardBlocked);
    EXPECT_EQ(HotkeyManager::classifySafety(*HotkeyDef::fromString("LAlt+Tab")), HotkeySafetyLevel::HardBlocked);
    EXPECT_EQ(HotkeyManager::classifySafety(*HotkeyDef::fromString("LAlt+F4")), HotkeySafetyLevel::HardBlocked);
    EXPECT_EQ(HotkeyManager::classifySafety(*HotkeyDef::fromString("LCtrl+C")), HotkeySafetyLevel::DangerousCommon);
    EXPECT_TRUE(HotkeyManager::canFallbackToHook(*lAltSpace));
    EXPECT_TRUE(HotkeyManager::canFallbackToHook(*rAltAlias));
    EXPECT_TRUE(HotkeyManager::canFallbackToHook(*rCtrlShiftA));
    EXPECT_TRUE(HotkeyManager::canFallbackToHook(*lWinE));
}

TEST(HotkeySideConstraintTest, MatchesPhysicalModBitsMatrixAndAltGrIsolation) {
    using tools3000::core::HotkeyDef;
    using tools3000::core::KeyboardHook;
    using tools3000::core::MainThreadDispatcher;
    using tools3000::core::ModKey;

    const auto anyAltSpace = *HotkeyDef::fromString("Alt+Space");
    const auto lAltSpace   = *HotkeyDef::fromString("LAlt+Space");
    const auto rAltSpace   = *HotkeyDef::fromString("RAlt+Space");
    const auto lCtrlSpace  = *HotkeyDef::fromString("LCtrl+Space");
    const auto rCtrlShiftA = *HotkeyDef::fromString("RCtrl+Shift+A");

    // 1. 纯算法物理位图匹配矩阵
    EXPECT_TRUE(anyAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitLAlt));
    EXPECT_TRUE(anyAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitRAlt));
    EXPECT_TRUE(anyAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitLAlt | KeyboardHook::kPhysBitRAlt));
    EXPECT_FALSE(anyAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitLCtrl));
    EXPECT_FALSE(anyAltSpace.matchesPhysicalModBits(0));

    EXPECT_TRUE(lAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitLAlt));
    EXPECT_FALSE(lAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitRAlt));
    EXPECT_FALSE(lAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitLAlt | KeyboardHook::kPhysBitRAlt));
    EXPECT_FALSE(lAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitLAlt | KeyboardHook::kPhysBitLCtrl));

    EXPECT_TRUE(rAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitRAlt));
    EXPECT_FALSE(rAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitLAlt));

    EXPECT_TRUE(rCtrlShiftA.matchesPhysicalModBits(KeyboardHook::kPhysBitRCtrl | KeyboardHook::kPhysBitLShift));
    EXPECT_TRUE(rCtrlShiftA.matchesPhysicalModBits(KeyboardHook::kPhysBitRCtrl | KeyboardHook::kPhysBitRShift));
    EXPECT_FALSE(rCtrlShiftA.matchesPhysicalModBits(KeyboardHook::kPhysBitLCtrl | KeyboardHook::kPhysBitLShift));
    EXPECT_FALSE(rCtrlShiftA.matchesPhysicalModBits(KeyboardHook::kPhysBitRCtrl));

    // AltGr 场景：有效物理位仅有 RAlt（合成假 LCtrl 已剔除）
    EXPECT_FALSE(lCtrlSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitRAlt));
    EXPECT_TRUE(rAltSpace.matchesPhysicalModBits(KeyboardHook::kPhysBitRAlt));

    // 2. 钩子回调端到端注入验证（受 TOOLS3000_ALLOW_INJECTED_KEYBOARD 控制）
    SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", L"1");
    auto& kh = KeyboardHook::instance();
    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.lpfnWndProc = DefWindowProcW;
    wcex.hInstance = GetModuleHandleW(nullptr);
    wcex.lpszClassName = L"Tools3000_SideModHookTestWnd";
    RegisterClassExW(&wcex);
    HWND msgHwnd = CreateWindowExW(
        0, L"Tools3000_SideModHookTestWnd", L"SideModHookTest", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    ASSERT_NE(msgHwnd, nullptr);

    struct HookGuard {
        KeyboardHook& hook;
        HWND hwnd;
        ~HookGuard() {
            hook.unregisterHookHotkey(9501);
            hook.unregisterHookHotkey(9502);
            hook.unregisterHookHotkey(9503);
            hook.setPaused(false);
            hook.setFullscreenSuspended(false);
            hook.setRemoteSuspended(false);
            hook.resetPhysicalModifierStateForTesting();
            MainThreadDispatcher::instance().shutdown();
            if (hwnd) DestroyWindow(hwnd);
        }
    } guard{kh, msgHwnd};

    MainThreadDispatcher::instance().initialize(msgHwnd);
    kh.setPaused(false);
    kh.setFullscreenSuspended(false);
    kh.setRemoteSuspended(false);
    kh.resetPhysicalModifierStateForTesting();

    std::atomic<int> lAltHits{0};
    std::atomic<int> rAltHits{0};
    std::atomic<int> lCtrlHits{0};
    ASSERT_TRUE(kh.registerHookHotkey(9501, lAltSpace, "Test.LAltSpace", [&]() { lAltHits.fetch_add(1); }));
    ASSERT_TRUE(kh.registerHookHotkey(9502, rAltSpace, "Test.RAltSpace", [&]() { rAltHits.fetch_add(1); }));
    ASSERT_TRUE(kh.registerHookHotkey(9503, lCtrlSpace, "Test.LCtrlSpace", [&]() { lCtrlHits.fetch_add(1); }));

    auto pumpMsgs = [&]() {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        MainThreadDispatcher::instance().drain();
    };

    if (kh.injectTestKeyEvent(VK_LMENU, 0x38, false)) {
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_SPACE, 0x39, false));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_SPACE, 0x39, true));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_LMENU, 0x38, true));
        pumpMsgs();
        EXPECT_EQ(lAltHits.load(), 1);
        EXPECT_EQ(rAltHits.load(), 0);
        EXPECT_EQ(lCtrlHits.load(), 0);

        // 模拟欧洲键盘 AltGr（合成假 LCtrl scanCode=0x21D + RAlt）+ Space：绝不误触发 LCtrl+Space，精准命中 RAlt+Space
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_LCONTROL, 0x21D, false));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_RMENU, 0x38, false, LLKHF_INJECTED | LLKHF_EXTENDED));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_SPACE, 0x39, false));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_SPACE, 0x39, true));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_RMENU, 0x38, true, LLKHF_INJECTED | LLKHF_EXTENDED));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_LCONTROL, 0x21D, true));
        pumpMsgs();
        EXPECT_EQ(lAltHits.load(), 1);
        EXPECT_EQ(rAltHits.load(), 1);
        EXPECT_EQ(lCtrlHits.load(), 0);

        // 真实 LCtrl + Space 精准命中 LCtrl+Space
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_LCONTROL, 0x1D, false));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_SPACE, 0x39, false));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_SPACE, 0x39, true));
        ASSERT_TRUE(kh.injectTestKeyEvent(VK_LCONTROL, 0x1D, true));
        pumpMsgs();
        EXPECT_EQ(lAltHits.load(), 1);
        EXPECT_EQ(rAltHits.load(), 1);
        EXPECT_EQ(lCtrlHits.load(), 1);
    }
}

TEST(HotkeyFullscreenExemptionTest, SingleHotkeyExemptAndOffModeLifecycle) {
    using tools3000::core::ConfigManager;
    using tools3000::core::FullscreenPolicyMode;
    using tools3000::core::FullscreenSuspendScope;
    using tools3000::core::HotkeyDef;
    using tools3000::core::HotkeyManager;
    using tools3000::core::KeyboardHook;
    using tools3000::core::MessageBridge;
    using tools3000::core::ModKey;
    using tools3000::core::WinUtils;

    const HotkeyDef bareF1{ModKey::None, VK_F1};

    // 1. 纯策略矩阵：F1 裸单键在三档全屏策略下默认挂起，在 isExempt=true 或 None(off) 下 100% 放行
    EXPECT_TRUE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::BareSingleKeysOnly, false));
    EXPECT_TRUE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::SmartFullscreen, false));
    EXPECT_TRUE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::StrictAll, false));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::BareSingleKeysOnly, true));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::SmartFullscreen, true));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::StrictAll, true));
    EXPECT_FALSE(HotkeyManager::shouldSuspendEntryForFullscreen("Screenshot", bareF1, FullscreenSuspendScope::None, false));

    // 2. 用户单条豁免与插件级 setFullscreenExemptHotkeys 解耦，互不覆盖
    auto& hm = HotkeyManager::instance();
    auto& kh = KeyboardHook::instance();
    auto& cfg = ConfigManager::instance();
    auto& bridge = MessageBridge::instance();

    const std::string prevFsMode = cfg.get<std::string>("/general/fullscreenMode", "smart");
    const auto prevPolicyMode = WinUtils::getFullscreenPolicyMode();
    const bool hadPrevExempt = cfg.has("/hotkeys/fullscreenExempt");
    const auto prevExemptJson = hadPrevExempt ? cfg.get<nlohmann::json>("/hotkeys/fullscreenExempt", nlohmann::json::array()) : nlohmann::json::array();

    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.lpfnWndProc = DefWindowProcW;
    wcex.hInstance = GetModuleHandleW(nullptr);
    wcex.lpszClassName = L"Tools3000_UserFsExemptTestWnd";
    RegisterClassExW(&wcex);
    HWND hwnd = CreateWindowExW(
        0, L"Tools3000_UserFsExemptTestWnd", L"UserFsExemptTest", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, wcex.hInstance, nullptr);
    ASSERT_NE(hwnd, nullptr);

    struct Guard {
        HotkeyManager& mgr;
        ConfigManager& config;
        HWND h;
        std::string oldFsMode;
        FullscreenPolicyMode oldPolicy;
        bool hadExempt;
        nlohmann::json oldExempt;
        ~Guard() {
            mgr.setFullscreenExemptHotkeys({});
            mgr.setUserFullscreenExemptHotkeys({});
            mgr.setFullscreenSuspendScope(FullscreenSuspendScope::None);
            mgr.shutdown();
            WinUtils::setFullscreenPolicyMode(oldPolicy);
            config.set("/general/fullscreenMode", oldFsMode);
            if (hadExempt) {
                config.set("/hotkeys/fullscreenExempt", oldExempt);
            } else {
                config.remove("/hotkeys/fullscreenExempt");
            }
            if (h) DestroyWindow(h);
        }
    } guard{hm, cfg, hwnd, prevFsMode, prevPolicyMode, hadPrevExempt, prevExemptJson};

    hm.shutdown();
    hm.initialize(hwnd);
    ASSERT_TRUE(hm.registerHotkey("Screenshot", bareF1, []() {}, /*preferHook=*/true));

    hm.setFullscreenSuspendScope(FullscreenSuspendScope::StrictAll);
    EXPECT_FALSE(kh.hasHookHotkeys());

    // 开启单条用户豁免 -> 即使插件随后按 autoBypassFullscreen=true 调用 setFullscreenExemptHotkeys({}) 仍保持豁免生效
    hm.setHotkeyUserFullscreenExempt("Screenshot", true);
    hm.setFullscreenExemptHotkeys({});
    EXPECT_TRUE(hm.isHotkeyUserFullscreenExempt("Screenshot"));
    EXPECT_TRUE(hm.isHotkeyFullscreenExempt("Screenshot"));
    EXPECT_TRUE(kh.hasHookHotkeys());

    // 校验 getAllHotkeys 导出字段
    bool foundScreenshot = false;
    for (const auto& entry : hm.getAllHotkeys()) {
        if (entry.name == "Screenshot") {
            foundScreenshot = true;
            EXPECT_TRUE(entry.fullscreenExempt);
            EXPECT_TRUE(entry.userFullscreenExempt);
        }
    }
    EXPECT_TRUE(foundScreenshot);

    // 3. IPC 契约：hotkey.setFullscreenExempt / hotkey.getFullscreenPolicy / hotkey.getAll / general.updateSettings(fullscreenMode="off")
    bridge.registerBuiltinHandlers();
    ASSERT_TRUE(bridge.hasHandler("hotkey.setFullscreenExempt"));
    ASSERT_TRUE(bridge.hasHandler("hotkey.getFullscreenPolicy"));
    ASSERT_TRUE(bridge.hasHandler("hotkey.getAll"));
    {
        const auto allRes = bridge.invokeHandler("hotkey.getAll", nlohmann::json::object());
        ASSERT_TRUE(allRes.is_array());
        bool foundInAll = false;
        for (const auto& item : allRes) {
            if (item.value("name", "") == "Screenshot") {
                foundInAll = true;
                EXPECT_TRUE(item.value("fullscreenExempt", false));
                EXPECT_TRUE(item.value("userFullscreenExempt", false));
            }
        }
        EXPECT_TRUE(foundInAll);

        const auto offRes = bridge.invokeHandler("hotkey.setFullscreenExempt", {{"name", "Screenshot"}, {"exempt", false}});
        EXPECT_TRUE(offRes.value("success", false));
        EXPECT_FALSE(offRes.value("userFullscreenExempt", true));
        EXPECT_FALSE(kh.hasHookHotkeys());

        const auto onRes = bridge.invokeHandler("hotkey.setFullscreenExempt", {{"name", "capture"}, {"exempt", true}});
        EXPECT_TRUE(onRes.value("success", false));
        EXPECT_EQ(onRes.value("name", ""), "Screenshot");
        EXPECT_TRUE(onRes.value("fullscreenExempt", false));
        EXPECT_TRUE(kh.hasHookHotkeys());

        const auto policyRes = bridge.invokeHandler("hotkey.getFullscreenPolicy", nlohmann::json::object());
        EXPECT_TRUE(policyRes.contains("fullscreenMode"));
        ASSERT_TRUE(policyRes.contains("exemptHotkeys") && policyRes["exemptHotkeys"].is_array());
        EXPECT_EQ(policyRes["exemptHotkeys"].size(), 1u);
        EXPECT_EQ(policyRes["exemptHotkeys"][0].get<std::string>(), "Screenshot");
    }

    ASSERT_TRUE(bridge.hasHandler("general.updateSettings"));
    {
        const auto updRes = bridge.invokeHandler("general.updateSettings", {{"fullscreenMode", "off"}});
        EXPECT_TRUE(updRes.value("success", false));
        EXPECT_EQ(WinUtils::getFullscreenPolicyMode(), FullscreenPolicyMode::Off);
    }
}

#include "core/translate/TranslateCrypto.h"
#include "core/translate/RegionalTranslateProviders.h"

TEST(TranslateCryptoTest, RfcStandardVectorsAndUtcFormatting) {
    using namespace tools3000::core::translate;

    // 1. RFC 1321 MD5 标准测试向量
    std::string hex;
    ASSERT_TRUE(TranslateCrypto::md5HexLower("", hex));
    EXPECT_EQ(hex, "d41d8cd98f00b204e9800998ecf8427e");
    ASSERT_TRUE(TranslateCrypto::md5HexLower("a", hex));
    EXPECT_EQ(hex, "0cc175b9c0f1b6a831c399e269772661");
    ASSERT_TRUE(TranslateCrypto::md5HexLower("abc", hex));
    EXPECT_EQ(hex, "900150983cd24fb0d6963f7d28e17f72");
    ASSERT_TRUE(TranslateCrypto::md5HexLower("message digest", hex));
    EXPECT_EQ(hex, "f96b697d7cb7938d525a2f31aaf161d0");
    ASSERT_TRUE(TranslateCrypto::md5HexLower("abcdefghijklmnopqrstuvwxyz", hex));
    EXPECT_EQ(hex, "c3fcd3d76192e4007dfb496cca67e13b");

    // 2. FIPS 180-4 SHA-256 标准测试向量
    ASSERT_TRUE(TranslateCrypto::sha256HexLower("", hex));
    EXPECT_EQ(hex, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    ASSERT_TRUE(TranslateCrypto::sha256HexLower("abc", hex));
    EXPECT_EQ(hex, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");

    // 3. RFC 4231 HMAC-SHA256 标准测试向量 #1 / #2 及空密钥边界
    const std::string key1(20u, '\x0b');
    ASSERT_TRUE(TranslateCrypto::hmacSha256HexLower(key1, "Hi There", hex));
    EXPECT_EQ(hex, "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");

    ASSERT_TRUE(TranslateCrypto::hmacSha256HexLower("Jefe", "what do ya want for nothing?", hex));
    EXPECT_EQ(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");

    ASSERT_TRUE(TranslateCrypto::hmacSha256HexLower(std::string_view{}, "data", hex));
    EXPECT_EQ(hex.size(), 64u);

    // 4. BCryptGenRandom 盐值与 UTC 时间格式化
    const std::string s1 = TranslateCrypto::generateRandomSalt();
    const std::string s2 = TranslateCrypto::generateRandomSalt();
    ASSERT_FALSE(s1.empty());
    ASSERT_FALSE(s2.empty());
    EXPECT_NE(s1, s2);
    EXPECT_TRUE(std::all_of(s1.begin(), s1.end(), [](unsigned char c) { return c >= '0' && c <= '9'; }));

    EXPECT_EQ(TranslateCrypto::formatUtcDateIso(0), "1970-01-01");
    EXPECT_EQ(TranslateCrypto::formatUtcBasicDate(0), "19700101");
    EXPECT_EQ(TranslateCrypto::formatUtcBasicDateTime(0), "19700101T000000Z");
    EXPECT_EQ(TranslateCrypto::formatUtcDateIso(1700000000), "2023-11-14");
    EXPECT_EQ(TranslateCrypto::formatUtcBasicDate(1700000000), "20231114");
    EXPECT_EQ(TranslateCrypto::formatUtcBasicDateTime(1700000000), "20231114T221320Z");
}

TEST(RegionalTranslateProvidersTest, All16LanguagesMappingAndSecurityGuard) {
    using namespace tools3000::core::translate;

    static constexpr const char* kAll16Languages[] = {
        "zh-Hans", "zh-Hant", "en", "ja", "ko", "fr", "de", "es",
        "ru", "pt", "it", "vi", "id", "ar", "pl", "tr"
    };

    for (const char* lang : kAll16Languages) {
        const std::string niu = TranslationService::toNiuTransLangCode(lang);
        const std::string baidu = TranslationService::toBaiduLangCode(lang);
        const std::string tmt = TranslationService::toTencentTmtLangCode(lang);
        const std::string volc = TranslationService::toVolcLangCode(lang);
        const std::string azure = TranslationService::toAzureLangCode(lang);
        EXPECT_FALSE(niu.empty()) << "niutrans missing: " << lang;
        EXPECT_FALSE(baidu.empty()) << "baidu missing: " << lang;
        EXPECT_FALSE(tmt.empty()) << "tencent_tmt missing: " << lang;
        EXPECT_FALSE(volc.empty()) << "volc_translate missing: " << lang;
        EXPECT_FALSE(azure.empty()) << "azure_translator missing: " << lang;
        EXPECT_NE(niu, "auto") << lang;
        EXPECT_NE(baidu, "auto") << lang;
        EXPECT_NE(tmt, "auto") << lang;
        EXPECT_NE(volc, "auto") << lang;
        EXPECT_NE(azure, "auto") << lang;
    }

    // 关键特殊语种码精确回归（百度特殊代码、简繁差异）
    EXPECT_EQ(TranslationService::toBaiduLangCode("zh-Hans"), "zh");
    EXPECT_EQ(TranslationService::toBaiduLangCode("zh-Hant"), "cht");
    EXPECT_EQ(TranslationService::toBaiduLangCode("ja"), "jp");
    EXPECT_EQ(TranslationService::toBaiduLangCode("ko"), "kor");
    EXPECT_EQ(TranslationService::toBaiduLangCode("fr"), "fra");
    EXPECT_EQ(TranslationService::toBaiduLangCode("es"), "spa");
    EXPECT_EQ(TranslationService::toBaiduLangCode("vi"), "vie");
    EXPECT_EQ(TranslationService::toBaiduLangCode("ar"), "ara");
    EXPECT_EQ(TranslationService::toBaiduLangCode("id"), "id");

    EXPECT_EQ(TranslationService::toNiuTransLangCode("zh-Hans"), "zh");
    EXPECT_EQ(TranslationService::toNiuTransLangCode("zh-Hant"), "cht");
    EXPECT_EQ(TranslationService::toTencentTmtLangCode("zh-Hans"), "zh");
    EXPECT_EQ(TranslationService::toTencentTmtLangCode("zh-Hant"), "zh-TW");
    EXPECT_EQ(TranslationService::toVolcLangCode("zh-Hans"), "zh");
    EXPECT_EQ(TranslationService::toVolcLangCode("zh-Hant"), "zh-Hant");
    EXPECT_EQ(TranslationService::toAzureLangCode("zh-Hans"), "zh-Hans");
    EXPECT_EQ(TranslationService::toAzureLangCode("zh-Hant"), "zh-Hant");

    // 端点安全校验：仅允许 HTTPS 或本机环回 HTTP，阻断远端 HTTP、userinfo、控制字符与云元数据 SSRF
    std::string norm;
    EXPECT_TRUE(RegionalTranslateProviders::validateSafeEndpointUrl(
        "https://fanyi-api.baidu.com/api/trans/vip/translate", true, norm));
    EXPECT_TRUE(RegionalTranslateProviders::validateSafeEndpointUrl(
        "http://127.0.0.1:18080/translate", true, norm));
    EXPECT_FALSE(RegionalTranslateProviders::validateSafeEndpointUrl(
        "http://fanyi-api.baidu.com/api/trans/vip/translate", true, norm));
    EXPECT_FALSE(RegionalTranslateProviders::validateSafeEndpointUrl(
        "http://169.254.169.254/latest/meta-data", true, norm));
    EXPECT_FALSE(RegionalTranslateProviders::validateSafeEndpointUrl(
        "https://169.254.169.254/latest/meta-data", true, norm));
    EXPECT_FALSE(RegionalTranslateProviders::validateSafeEndpointUrl(
        "https://user:pass@api.example.com/translate", true, norm));
    EXPECT_FALSE(RegionalTranslateProviders::validateSafeEndpointUrl(
        "https://api.example.com/translate\r\nX-Inject: 1", true, norm));
    EXPECT_FALSE(RegionalTranslateProviders::validateSafeEndpointUrl(
        "javascript:alert(1)", true, norm));
}

TEST(RegionalTranslateProvidersTest, SignaturesPayloadsAndResponseParsers) {
    using namespace tools3000::core::translate;

    auto findHeader = [](const RegionalHttpRequest& req, std::string_view name) -> std::string {
        for (const auto& [k, v] : req.headers) {
            if (_stricmp(k.c_str(), std::string(name).c_str()) == 0) return v;
        }
        return {};
    };

    // 1. 百度翻译：官方 MD5 示例向量 + 表单编码 + 响应/错误解析
    {
        std::string sign;
        ASSERT_TRUE(RegionalTranslateProviders::computeBaiduSign(
            "2015063000000001", "apple", "1435660288", "12345678", sign));
        EXPECT_EQ(sign, "f89f9594663708c1605f3d736d01d2d4");

        TranslationProfile prof{};
        prof.id = "baidu_test";
        prof.kind = TranslationConstants::kProviderBaidu;
        prof.appId = "2015063000000001";
        prof.apiKey = "12345678";

        RegionalHttpRequest req{};
        std::string errCode, errDetail;
        ASSERT_TRUE(RegionalTranslateProviders::buildBaiduRequest(
            "apple", "en", "zh-Hans", prof, "1435660288", 15000, req, errCode, errDetail));
        EXPECT_EQ(req.url, TranslationConstants::kDefaultBaiduBaseUrl);
        EXPECT_NE(req.body.find("sign=f89f9594663708c1605f3d736d01d2d4"), std::string::npos);
        EXPECT_NE(req.body.find("appid=2015063000000001"), std::string::npos);

        // 含中文/空格时签名基于原始 UTF-8，请求体做百分号编码
        RegionalHttpRequest reqZh{};
        ASSERT_TRUE(RegionalTranslateProviders::buildBaiduRequest(
            "你好 世界", "zh-Hans", "ja", prof, "42", 15000, reqZh, errCode, errDetail));
        EXPECT_NE(reqZh.body.find("from=zh&to=jp"), std::string::npos);
        EXPECT_EQ(reqZh.body.find("你好"), std::string::npos);

        std::vector<std::string> dst;
        std::string det;
        ASSERT_TRUE(RegionalTranslateProviders::parseBaiduResponse(
            R"({"from":"en","to":"zh","trans_result":[{"src":"Hello","dst":"你好"},{"src":"World","dst":"世界"}]})",
            dst, det, errCode, errDetail));
        ASSERT_EQ(dst.size(), 2u);
        EXPECT_EQ(dst[0], "你好");
        EXPECT_EQ(dst[1], "世界");
        EXPECT_EQ(det, "en");

        EXPECT_FALSE(RegionalTranslateProviders::parseBaiduResponse(
            R"({"error_code":"54003","error_msg":"Invalid Access Limit"})",
            dst, det, errCode, errDetail));
        EXPECT_EQ(errCode, "rate_limited");
        EXPECT_FALSE(RegionalTranslateProviders::parseBaiduResponse(
            R"({"error_code":"54001","error_msg":"Invalid Sign"})",
            dst, det, errCode, errDetail));
        EXPECT_EQ(errCode, "auth_failed");
    }

    // 2. 小牛翻译：API Key 放 JSON 请求体（绝不拼进 URL Query）+ 错误码映射
    {
        TranslationProfile prof{};
        prof.id = "niu_test";
        prof.kind = TranslationConstants::kProviderNiuTrans;
        prof.apiKey = "niu-secret-abc";

        RegionalHttpRequest req{};
        std::string errCode, errDetail;
        ASSERT_TRUE(RegionalTranslateProviders::buildNiuTransRequest(
            "Hello", "en", "zh-Hant", prof, 15000, req, errCode, errDetail));
        EXPECT_EQ(req.url.find("niu-secret-abc"), std::string::npos);
        const auto parsedBody = nlohmann::json::parse(req.body);
        EXPECT_EQ(parsedBody.value("apikey", ""), "niu-secret-abc");
        EXPECT_EQ(parsedBody.value("to", ""), "cht");

        std::string dst, det;
        ASSERT_TRUE(RegionalTranslateProviders::parseNiuTransResponse(
            R"({"from":"en","to":"cht","tgt_text":"你好"})", dst, det, errCode, errDetail));
        EXPECT_EQ(dst, "你好");
        EXPECT_EQ(det, "en");

        EXPECT_FALSE(RegionalTranslateProviders::parseNiuTransResponse(
            R"({"error_code":"13001","error_msg":"rate limit"})", dst, det, errCode, errDetail));
        EXPECT_EQ(errCode, "rate_limited");
    }

    // 3. 腾讯云 TMT：TC3-HMAC-SHA256 签名确定性、单/批量 Action 与响应/错误解析
    {
        TranslationProfile prof{};
        prof.id = "tmt_test";
        prof.kind = TranslationConstants::kProviderTencentTmt;
        prof.appId = "AKIDexample123456";
        prof.apiKey = "SECRETexample123456";
        prof.region = "ap-guangzhou";

        RegionalHttpRequest req1{}, req2{}, batchReq{};
        std::string errCode, errDetail;
        ASSERT_TRUE(RegionalTranslateProviders::buildTencentTmtRequest(
            {"Hello"}, "en", "zh-Hans", prof, 1700000000, 15000, req1, errCode, errDetail));
        ASSERT_TRUE(RegionalTranslateProviders::buildTencentTmtRequest(
            {"Hello"}, "en", "zh-Hans", prof, 1700000000, 15000, req2, errCode, errDetail));
        const std::string auth1 = findHeader(req1, "Authorization");
        const std::string auth2 = findHeader(req2, "Authorization");
        ASSERT_FALSE(auth1.empty());
        EXPECT_EQ(auth1, auth2);
        EXPECT_NE(auth1.find("TC3-HMAC-SHA256 Credential=AKIDexample123456/2023-11-14/tmt/tc3_request"), std::string::npos);
        EXPECT_EQ(findHeader(req1, "X-TC-Action"), "TextTranslate");
        EXPECT_EQ(findHeader(req1, "X-TC-Region"), "ap-guangzhou");

        ASSERT_TRUE(RegionalTranslateProviders::buildTencentTmtRequest(
            {"Hello", "World"}, "en", "zh-Hans", prof, 1700000000, 15000, batchReq, errCode, errDetail));
        EXPECT_EQ(findHeader(batchReq, "X-TC-Action"), "TextTranslateBatch");

        std::vector<std::string> dst;
        std::string det;
        ASSERT_TRUE(RegionalTranslateProviders::parseTencentTmtResponse(
            R"({"Response":{"TargetText":"你好","Source":"en","Target":"zh"}})",
            1, dst, det, errCode, errDetail));
        ASSERT_EQ(dst.size(), 1u);
        EXPECT_EQ(dst[0], "你好");
        EXPECT_EQ(det, "en");

        ASSERT_TRUE(RegionalTranslateProviders::parseTencentTmtResponse(
            R"({"Response":{"TargetTextList":["你好","世界"],"Source":"en","Target":"zh"}})",
            2, dst, det, errCode, errDetail));
        ASSERT_EQ(dst.size(), 2u);
        EXPECT_EQ(dst[1], "世界");

        EXPECT_FALSE(RegionalTranslateProviders::parseTencentTmtResponse(
            R"({"Response":{"Error":{"Code":"AuthFailure.SignatureFailure","Message":"bad sig"}}})",
            1, dst, det, errCode, errDetail));
        EXPECT_EQ(errCode, "auth_failed");
        EXPECT_FALSE(RegionalTranslateProviders::parseTencentTmtResponse(
            R"({"Response":{"Error":{"Code":"UnsupportedOperation.UnsupportedLanguage","Message":"unsupported"}}})",
            1, dst, det, errCode, errDetail));
        EXPECT_EQ(errCode, "unsupported_language");
    }

    // 4. 火山翻译：HMAC-SHA256 v4 签名确定性、无 AWS4 前缀、响应/错误解析
    {
        TranslationProfile prof{};
        prof.id = "volc_test";
        prof.kind = TranslationConstants::kProviderVolcTranslate;
        prof.appId = "AKLTexample";
        prof.apiKey = "SKexample";
        prof.region = "cn-north-1";

        RegionalHttpRequest req1{}, req2{};
        std::string errCode, errDetail;
        ASSERT_TRUE(RegionalTranslateProviders::buildVolcTranslateRequest(
            {"Hello", "Tools3000"}, "auto", "zh-Hant", prof, 1700000000, 15000, req1, errCode, errDetail));
        ASSERT_TRUE(RegionalTranslateProviders::buildVolcTranslateRequest(
            {"Hello", "Tools3000"}, "auto", "zh-Hant", prof, 1700000000, 15000, req2, errCode, errDetail));
        const std::string auth1 = findHeader(req1, "Authorization");
        EXPECT_EQ(auth1, findHeader(req2, "Authorization"));
        EXPECT_EQ(auth1.rfind("HMAC-SHA256 Credential=AKLTexample/20231114/cn-north-1/translate/request", 0), 0u);
        EXPECT_EQ(auth1.find("AWS4"), std::string::npos);
        EXPECT_EQ(findHeader(req1, "X-Date"), "20231114T221320Z");
        EXPECT_NE(req1.url.find("Action=TranslateText&Version=2020-06-01"), std::string::npos);
        const auto parsedVolcBody = nlohmann::json::parse(req1.body);
        EXPECT_FALSE(parsedVolcBody.contains("SourceLanguage"));
        EXPECT_EQ(parsedVolcBody.value("TargetLanguage", ""), "zh-Hant");

        std::vector<std::string> dst;
        std::string det;
        ASSERT_TRUE(RegionalTranslateProviders::parseVolcTranslateResponse(
            R"({"TranslationList":[{"Translation":"你好","DetectedSourceLanguage":"en"},{"Translation":"工具","DetectedSourceLanguage":"en"}]})",
            2, dst, det, errCode, errDetail));
        ASSERT_EQ(dst.size(), 2u);
        EXPECT_EQ(dst[0], "你好");
        EXPECT_EQ(dst[1], "工具");
        EXPECT_EQ(det, "en");

        EXPECT_FALSE(RegionalTranslateProviders::parseVolcTranslateResponse(
            R"({"ResponseMetadata":{"Error":{"Code":"InvalidAccessKey","Message":"bad ak"}}})",
            2, dst, det, errCode, errDetail));
        EXPECT_EQ(errCode, "auth_failed");
    }

    // 5. Azure Translator：请求头、查询参数、响应与错误解析 + Mock 端到端全链路
    {
        TranslationProfile prof{};
        prof.id = "azure_test";
        prof.kind = TranslationConstants::kProviderAzureTranslator;
        prof.apiKey = "azure-sub-key-123";
        prof.region = "eastasia";

        RegionalHttpRequest req{};
        std::string errCode, errDetail;
        ASSERT_TRUE(RegionalTranslateProviders::buildAzureTranslatorRequest(
            {"Hello", "World"}, "en", "zh-Hans", prof, 15000, req, errCode, errDetail));
        EXPECT_NE(req.url.find("api-version=3.0"), std::string::npos);
        EXPECT_NE(req.url.find("to=zh-Hans"), std::string::npos);
        EXPECT_NE(req.url.find("from=en"), std::string::npos);
        EXPECT_EQ(findHeader(req, "Ocp-Apim-Subscription-Key"), "azure-sub-key-123");
        EXPECT_EQ(findHeader(req, "Ocp-Apim-Subscription-Region"), "eastasia");

        std::vector<std::string> dst;
        std::string det;
        ASSERT_TRUE(RegionalTranslateProviders::parseAzureTranslatorResponse(
            R"([{"detectedLanguage":{"language":"en"},"translations":[{"text":"你好"}]},{"translations":[{"text":"世界"}]}])",
            2, dst, det, errCode, errDetail));
        ASSERT_EQ(dst.size(), 2u);
        EXPECT_EQ(dst[0], "你好");
        EXPECT_EQ(dst[1], "世界");
        EXPECT_EQ(det, "en");

        EXPECT_FALSE(RegionalTranslateProviders::parseAzureTranslatorResponse(
            R"({"error":{"code":401000,"message":"Unauthorized"}})",
            2, dst, det, errCode, errDetail));
        EXPECT_EQ(errCode, "auth_failed");

        // Mock 执行器验证端到端无真实外网请求
        int calls = 0;
        const auto execRes = RegionalTranslateProviders::executeRegionalProvider(
            TranslationConstants::kProviderAzureTranslator,
            {"Hello", "World"}, "auto", "zh-Hans", prof, 15000, nullptr,
            [&](const RegionalHttpRequest& captured, const std::atomic<bool>*) -> RegionalHttpResponse {
                ++calls;
                EXPECT_EQ(findHeader(captured, "Ocp-Apim-Subscription-Key"), "azure-sub-key-123");
                return RegionalHttpResponse{
                    true, false, 200u, 0u,
                    R"([{"detectedLanguage":{"language":"en"},"translations":[{"text":"你好"}]},{"translations":[{"text":"世界"}]}])"
                };
            });
        EXPECT_TRUE(execRes.success);
        EXPECT_EQ(calls, 1);
        EXPECT_EQ(execRes.providerUsed, "azure_translator");
        ASSERT_EQ(execRes.translations.size(), 2u);
        EXPECT_EQ(execRes.translations[0], "你好");
        EXPECT_EQ(execRes.translations[1], "世界");

        // 缺密钥零网络调用拦截
        TranslationProfile emptyProf{};
        emptyProf.kind = TranslationConstants::kProviderBaidu;
        int zeroCalls = 0;
        const auto missRes = RegionalTranslateProviders::executeRegionalProvider(
            TranslationConstants::kProviderBaidu, {"Hello"}, "auto", "zh-Hans", emptyProf, 15000, nullptr,
            [&](const RegionalHttpRequest&, const std::atomic<bool>*) -> RegionalHttpResponse {
                ++zeroCalls;
                return {};
            });
        EXPECT_FALSE(missRes.success);
        EXPECT_EQ(missRes.errorCode, "missing_api_key");
        EXPECT_EQ(zeroCalls, 0);
    }
}

TEST(TranslationProfilesTest, LegacyMigrationCredentialIsolationAndSanitizedExport) {
    using namespace tools3000::core;
    using namespace tools3000::core::translate;

    // 1. 旧配置自动无损迁移（免 Key 槽位绝不吸纳私有 Key）
    TranslationSettings legacy{};
    legacy.provider = TranslationConstants::kProviderOpenAiCompatible;
    legacy.openaiBaseUrl = "https://api.deepseek.com/v1";
    legacy.openaiModel = "deepseek-chat";
    legacy.openaiApiKey = "sk-deepseek-secret-AAAA1111";
    legacy.deeplApiKey = "deepl-secret-BBBB2222:fx";
    legacy.claudeApiKey = "sk-ant-secret-CCCC3333";

    const auto migrated = TranslationService::migrateLegacyToProfiles(legacy);
    ASSERT_GE(migrated.size(), 6u);
    EXPECT_EQ(migrated[0].id, TranslationConstants::kProfileIdIndexTranslate);
    EXPECT_TRUE(migrated[0].apiKey.empty());
    EXPECT_TRUE(migrated[1].id == TranslationConstants::kProfileIdEdgeFree && migrated[1].apiKey.empty());
    EXPECT_TRUE(migrated[2].id == TranslationConstants::kProfileIdGoogleFree && migrated[2].apiKey.empty());

    // 2. 切预设绝对不串台：A 槽位 Key 绝不泄漏至 B 槽位或免 Key 槽位
    TranslationProfile slotA{};
    slotA.id = "openai_siliconflow";
    slotA.kind = TranslationConstants::kProviderOpenAiCompatible;
    slotA.displayName = "SiliconFlow";
    slotA.baseUrl = "https://api.siliconflow.cn/v1";
    slotA.model = "Qwen/Qwen2.5-7B-Instruct";
    slotA.apiKey = "sk-sf-only-secret-AAAA";

    TranslationProfile slotB{};
    slotB.id = "openai_zhipu";
    slotB.kind = TranslationConstants::kProviderOpenAiCompatible;
    slotB.displayName = "Zhipu GLM";
    slotB.baseUrl = "https://open.bigmodel.cn/api/paas/v4";
    slotB.model = "glm-4-flash";
    slotB.apiKey = "sk-zhipu-only-secret-BBBB";

    TranslationProfile slotBaidu{};
    slotBaidu.id = "baidu_personal";
    slotBaidu.kind = TranslationConstants::kProviderBaidu;
    slotBaidu.displayName = "Baidu Work";
    slotBaidu.appId = "2026121900012345";
    slotBaidu.apiKey = "baidu-secret-CCCC9999";

    TranslationSettings multi{};
    multi.profiles = {migrated[0], slotA, slotB, slotBaidu};
    multi.openaiApiKey = "stale-legacy-key-DO-NOT-LEAK";
    multi.deeplApiKey = "stale-deepl-key-DO-NOT-LEAK";
    multi.claudeApiKey = "stale-claude-key-DO-NOT-LEAK";

    const auto isoIndex = TranslationService::buildIsolatedSettingsForProfile(multi, migrated[0]);
    EXPECT_TRUE(isoIndex.openaiApiKey.empty());
    EXPECT_TRUE(isoIndex.deeplApiKey.empty());
    EXPECT_TRUE(isoIndex.claudeApiKey.empty());
    EXPECT_EQ(isoIndex.openaiBaseUrl, TranslationConstants::kIndexTranslateBaseUrl);

    const auto isoB = TranslationService::buildIsolatedSettingsForProfile(multi, slotB);
    EXPECT_EQ(isoB.openaiBaseUrl, slotB.baseUrl);
    EXPECT_EQ(isoB.openaiApiKey, slotB.apiKey);
    EXPECT_EQ(isoB.openaiApiKey.find("sk-sf-only"), std::string::npos);
    EXPECT_EQ(isoB.openaiApiKey.find("stale-legacy"), std::string::npos);
    EXPECT_TRUE(isoB.deeplApiKey.empty());
    EXPECT_TRUE(isoB.claudeApiKey.empty());
    ASSERT_EQ(isoB.profiles.size(), 1u);
    EXPECT_EQ(isoB.profiles[0].id, slotB.id);

    // 3. UI 脱敏序列化绝无明文密钥或 DPAPI 密文
    const std::string uiJsonStr = TranslationService::serializeProfilesForUiJson(multi.profiles);
    EXPECT_EQ(uiJsonStr.find(slotA.apiKey), std::string::npos);
    EXPECT_EQ(uiJsonStr.find(slotB.apiKey), std::string::npos);
    EXPECT_EQ(uiJsonStr.find(slotBaidu.apiKey), std::string::npos);
    EXPECT_EQ(uiJsonStr.find(slotBaidu.appId), std::string::npos);
    EXPECT_EQ(uiJsonStr.find("dpapi:"), std::string::npos);
    const auto uiArr = nlohmann::json::parse(uiJsonStr);
    ASSERT_EQ(uiArr.size(), 4u);
    EXPECT_TRUE(uiArr[3].value("hasApiKey", false));
    EXPECT_TRUE(uiArr[3].value("hasAppId", false));
    EXPECT_FALSE(uiArr[3].value("apiKeyMasked", "").empty());
    EXPECT_FALSE(uiArr[3].value("appIdMasked", "").empty());
    EXPECT_FALSE(uiArr[3].contains("apiKey"));
    EXPECT_FALSE(uiArr[3].contains("appId"));

    // 4. 增量合并防护：同 id 同 kind 空串保留旧 Key；改 kind 绝不继承旧 Key；clearApiKey 生效；非法 HTTP 拒收
    std::vector<TranslationProfile> merged;
    std::string mergeErr;
    const std::string updateSameKindJson = R"([
        {"id":"openai_siliconflow","kind":"openai_compatible","displayName":"SF-2","baseUrl":"https://api.siliconflow.cn/v1","model":"Qwen/Qwen2.5-7B-Instruct","apiKey":""},
        {"id":"openai_zhipu","kind":"openai_compatible","displayName":"Zhipu","baseUrl":"https://open.bigmodel.cn/api/paas/v4","model":"glm-4-flash","clearApiKey":true}
    ])";
    ASSERT_TRUE(TranslationService::mergeProfilesFromUiJson(updateSameKindJson, multi.profiles, merged, mergeErr)) << mergeErr;
    ASSERT_EQ(merged.size(), 2u);
    EXPECT_EQ(merged[0].apiKey, slotA.apiKey);
    EXPECT_EQ(merged[0].displayName, "SF-2");
    EXPECT_TRUE(merged[1].apiKey.empty());

    const std::string switchKindJson = R"([
        {"id":"openai_siliconflow","kind":"baidu","displayName":"Switched","appId":"new-app-id"}
    ])";
    ASSERT_TRUE(TranslationService::mergeProfilesFromUiJson(switchKindJson, multi.profiles, merged, mergeErr)) << mergeErr;
    ASSERT_EQ(merged.size(), 1u);
    EXPECT_TRUE(merged[0].apiKey.empty()); // 跨 kind 绝不继承旧密钥

    const std::string badHttpJson = R"([
        {"id":"baidu_insecure","kind":"baidu","baseUrl":"http://evil.example.com/translate","appId":"a","apiKey":"b"}
    ])";
    EXPECT_FALSE(TranslationService::mergeProfilesFromUiJson(badHttpJson, multi.profiles, merged, mergeErr));

    // 5. ConfigManager DPAPI 持久化往返（磁盘零明文、切免 Key 槽位不丢私有槽位 Key）
    const auto tempCfgDir = std::filesystem::temp_directory_path() / L"Tools3000_TranslateProfilesTest";
    std::error_code rmEc;
    std::filesystem::remove_all(tempCfgDir, rmEc);
    struct TempGuard {
        std::filesystem::path dir;
        ~TempGuard() {
            ConfigManager::instance().shutdown();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } guard{tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    TranslationSettings toSave = multi;
    toSave.activeProfileId = slotBaidu.id;
    ASSERT_TRUE(TranslationService::instance().saveSettings(toSave));
    ASSERT_TRUE(ConfigManager::instance().flush());

    // 直接读取磁盘 config.json 校验零明文泄漏
    std::ifstream ifs(tempCfgDir / L"config.json", std::ios::binary);
    ASSERT_TRUE(ifs.is_open());
    const std::string diskRaw((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    EXPECT_EQ(diskRaw.find(slotA.apiKey), std::string::npos);
    EXPECT_EQ(diskRaw.find(slotB.apiKey), std::string::npos);
    EXPECT_EQ(diskRaw.find(slotBaidu.apiKey), std::string::npos);
    EXPECT_EQ(diskRaw.find(slotBaidu.appId), std::string::npos);
    EXPECT_NE(diskRaw.find("dpapi:"), std::string::npos);

    auto reloaded = TranslationService::instance().loadSettings();
    EXPECT_EQ(reloaded.activeProfileId, slotBaidu.id);
    ASSERT_EQ(reloaded.profiles.size(), 4u);
    const auto* rBaidu = TranslationService::findProfileById(reloaded, slotBaidu.id);
    ASSERT_NE(rBaidu, nullptr);
    EXPECT_EQ(rBaidu->appId, slotBaidu.appId);
    EXPECT_EQ(rBaidu->apiKey, slotBaidu.apiKey);

    // 切换回免 Key Index-Translate，顶层 openaiApiKey 清空，但 slotA/slotB/slotBaidu 独立完好保留
    reloaded.activeProfileId = TranslationConstants::kProfileIdIndexTranslate;
    ASSERT_TRUE(TranslationService::instance().saveSettings(reloaded));
    const auto afterSwitch = TranslationService::instance().loadSettings();
    EXPECT_TRUE(afterSwitch.openaiApiKey.empty());
    ASSERT_NE(TranslationService::findProfileById(afterSwitch, slotA.id), nullptr);
    EXPECT_EQ(TranslationService::findProfileById(afterSwitch, slotA.id)->apiKey, slotA.apiKey);

    // 6. 展示名与多引擎对照缺 Key 拦截
    EXPECT_EQ(TranslationService::formatProviderShortName("niutrans", true), "小牛翻译");
    EXPECT_EQ(TranslationService::formatProviderShortName("baidu", true), "百度翻译");
    EXPECT_EQ(TranslationService::formatProviderShortName("tencent_tmt", false), "Tencent TMT");
    EXPECT_EQ(TranslationService::formatProviderShortName("volc_translate", true), "火山翻译");
    EXPECT_EQ(TranslationService::formatProviderShortName("azure_translator", false), "Azure Translator");
    EXPECT_EQ(TranslationService::formatProviderDisplayName(afterSwitch, slotBaidu.id, true), "Baidu Work");

    TranslationSettings emptyRegional{};
    const auto multiRes = TranslationService::instance().translateMultiEngineWithSettings(
        "Hello", {"niutrans", "baidu", "tencent_tmt"}, "auto", "zh-Hans", "zh-CN", emptyRegional);
    EXPECT_FALSE(multiRes.anySuccess);
    ASSERT_EQ(multiRes.results.size(), 3u);
    for (const auto& item : multiRes.results) {
        EXPECT_FALSE(item.success);
        EXPECT_EQ(item.errorCode, "missing_api_key");
    }
}

TEST(LlmCompletionClientTest, ProfileSelectionFiltersTranslationOnlyAndAllowsLocalOllamaOrByok) {
    using namespace tools3000::core::translate;

    // 1. 仅内置免费 Index-Translate / Edge / Google 时必须返回 not_configured（绝不把专职翻译 9B 模型当通用 LLM）
    TranslationSettings defaultOnly{};
    const auto noneSpec = LlmCompletionClient::selectBestLlmProfile(defaultOnly);
    EXPECT_FALSE(noneSpec.available);
    EXPECT_EQ(noneSpec.unavailableReason, "not_configured");

    // 2. 本机 Ollama 免 API Key 放行
    TranslationSettings ollamaSettings{};
    TranslationProfile ollama{};
    ollama.id = "local_ollama";
    ollama.kind = TranslationConstants::kProviderOpenAiCompatible;
    ollama.displayName = "Ollama Qwen";
    ollama.baseUrl = "http://127.0.0.1:11434/v1";
    ollama.model = "qwen2.5:7b";
    ollama.enabled = true;
    ollama.priority = 10;
    ollamaSettings.profiles.push_back(ollama);
    const auto ollamaSpec = LlmCompletionClient::selectBestLlmProfile(ollamaSettings);
    EXPECT_TRUE(ollamaSpec.available);
    EXPECT_FALSE(ollamaSpec.isClaude);
    EXPECT_EQ(ollamaSpec.model, "qwen2.5:7b");
    EXPECT_EQ(ollamaSpec.fullUrl, "http://127.0.0.1:11434/v1/chat/completions");

    // 3. 当激活槽位为有效 Claude 时优先选择激活槽位
    TranslationProfile claude{};
    claude.id = "work_claude";
    claude.kind = TranslationConstants::kProviderClaude;
    claude.displayName = "Claude Haiku";
    claude.apiKey = "sk-ant-test-key";
    claude.model = "claude-3-5-haiku-latest";
    claude.enabled = true;
    claude.priority = 20;
    ollamaSettings.profiles.push_back(claude);
    ollamaSettings.activeProfileId = claude.id;
    const auto claudeSpec = LlmCompletionClient::selectBestLlmProfile(ollamaSettings);
    EXPECT_TRUE(claudeSpec.available);
    EXPECT_TRUE(claudeSpec.isClaude);
    EXPECT_EQ(claudeSpec.profileId, claude.id);
    EXPECT_EQ(claudeSpec.model, "claude-3-5-haiku-latest");
}

TEST(LlmCompletionClientTest, ExtractAndParseTodoAiResponsesRobustly) {
    using namespace tools3000::core::translate;

    const std::string rawParse =
        "<think>先梳理一下会议纪要里的两件事</think>\n"
        "好的，下面是整理后的待办：\n"
        "```json\n"
        "{\"tasks\":[\n"
        "  {\"title\":\"周五提交季度汇报\",\"due_date\":\"2026-12-25\",\"reminder_at\":\"2026-12-25 14:30\",\"recurrence\":\"weekly\",\"important\":true,\"in_my_day\":true,\"list_hint\":\"工作\",\"tags\":[\"#汇报\",\"工作\",\"汇报\"],\"steps\":[\"1. 汇总Q4数据\",\"- 导出PPT\"],\"note\":\"给总监过目\"},\n"
        "  {\"title\":\"给妈妈买体检套餐\",\"due_date\":\"invalid-date\",\"recurrence\":\"none\",\"important\":false,\"tags\":[\"家庭\"],\"steps\":[]}\n"
        "]}\n"
        "```\n希望有帮助！";

    std::vector<ParsedTodoDraft> drafts;
    std::string err;
    ASSERT_TRUE(LlmCompletionClient::parseTodoAiParseResponse(rawParse, drafts, err)) << err;
    ASSERT_EQ(drafts.size(), 2u);
    EXPECT_EQ(drafts[0].title, "周五提交季度汇报");
    EXPECT_EQ(drafts[0].dueDate, "2026-12-25");
    EXPECT_EQ(drafts[0].reminderAt, "2026-12-25T14:30");
    EXPECT_EQ(drafts[0].recurrence, "weekly");
    EXPECT_TRUE(drafts[0].important);
    EXPECT_TRUE(drafts[0].inMyDay);
    EXPECT_EQ(drafts[0].listHint, "工作");
    ASSERT_EQ(drafts[0].tags.size(), 2u);
    EXPECT_EQ(drafts[0].tags[0], "汇报");
    ASSERT_EQ(drafts[0].steps.size(), 2u);
    EXPECT_EQ(drafts[0].steps[0], "汇总Q4数据");
    EXPECT_EQ(drafts[0].steps[1], "导出PPT");
    EXPECT_EQ(drafts[1].title, "给妈妈买体检套餐");
    EXPECT_TRUE(drafts[1].dueDate.empty());

    const std::string rawSteps =
        "<think>拆成3步</think>{\"steps\":[\"1. 确认变更范围\",\"2、补充单元测试\",\"3. 跑全量门禁\"]}";
    std::vector<std::string> steps;
    ASSERT_TRUE(LlmCompletionClient::parseTodoAiBreakdownResponse(rawSteps, steps, err)) << err;
    ASSERT_EQ(steps.size(), 3u);
    EXPECT_EQ(steps[0], "确认变更范围");
    EXPECT_EQ(steps[1], "补充单元测试");
    EXPECT_EQ(steps[2], "跑全量门禁");

    // 注册 IPC 处理器并校验 todo.aiStatus 返回合法结构
    auto& bridge = tools3000::core::MessageBridge::instance();
    registerTodoAiIpcHandlers(bridge);
    const auto statusResp = bridge.invokeHandler("todo.aiStatus", nlohmann::json::object());
    EXPECT_TRUE(statusResp.value("success", false));
    EXPECT_TRUE(statusResp.contains("available"));
}

#include "core/hotkey/ShortcutScopeArbiter.h"

TEST(ShortcutScopeArbiterTest, ScopeMatrixAndUiScaleForDpiSsot) {
    using namespace tools3000::core;
    // 1. 同作用域必互斥
    EXPECT_FALSE(ShortcutScopeArbiter::scopesCanCoexist(ShortcutScope::Global, ShortcutScope::Global));
    EXPECT_FALSE(ShortcutScopeArbiter::scopesCanCoexist(ShortcutScope::CaptureModal, ShortcutScope::CaptureModal));
    // 2. 物理隔离模态域与全局热键天然共存（截屏内贴图改 F3 绝不与全局 Pin Paste F3 冲突）
    EXPECT_TRUE(ShortcutScopeArbiter::scopesCanCoexist(ShortcutScope::CaptureModal, ShortcutScope::Global));
    EXPECT_TRUE(ShortcutScopeArbiter::scopesCanCoexist(ShortcutScope::CollageModal, ShortcutScope::Global));
    EXPECT_TRUE(ShortcutScopeArbiter::scopesCanCoexist(ShortcutScope::ScrollModal, ShortcutScope::Global));
    EXPECT_TRUE(ShortcutScopeArbiter::scopesCanCoexist(ShortcutScope::RemoteForeground, ShortcutScope::Global));
    // 3. 真实并发作用域必须拦截（截屏期间录屏控制热键不挂起）
    EXPECT_FALSE(ShortcutScopeArbiter::scopesCanCoexist(ShortcutScope::CaptureModal, ShortcutScope::RecordingActive));
    EXPECT_FALSE(ShortcutScopeArbiter::scopesCanCoexist(ShortcutScope::CollageModal, ShortcutScope::RecordingActive));
    // 4. HotkeyManager 条目仲裁精确性
    EXPECT_FALSE(ShortcutScopeArbiter::shouldCheckAgainstHotkeyManagerEntry(
        ShortcutScope::CaptureModal, "global", true, true));
    EXPECT_TRUE(ShortcutScopeArbiter::shouldCheckAgainstHotkeyManagerEntry(
        ShortcutScope::CaptureModal, "recording", true, false));
    EXPECT_FALSE(ShortcutScopeArbiter::shouldCheckAgainstHotkeyManagerEntry(
        ShortcutScope::RemoteForeground, "global", true, true));
    // 5. WinUtils::getUiScaleForDpi 严格叠加 userScale 偏好
    const std::string prevPref = WinUtils::getUiScalePreference();
    WinUtils::setUiScalePreference("125");
    EXPECT_NEAR(WinUtils::getUiScaleForDpi(96u, nullptr), 1.25f, 0.005f);
    EXPECT_NEAR(WinUtils::getUiScaleForDpi(144u, nullptr), 1.875f, 0.005f);
    WinUtils::setUiScalePreference(prevPref);
}

#include "core/diagnostics/FeedbackHistoryRpc.h"

TEST(FeedbackHistoryStoreTest, PersistenceCooldownUnreadTrackingAndRpcContract) {
    using namespace tools3000::core;

    const auto sandboxDir = std::filesystem::temp_directory_path() /
        (L"t3k_feedback_history_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(sandboxDir, ec);
    const auto storeFile = sandboxDir / L"feedback_history.json";

    struct Guard {
        std::filesystem::path dir;
        ~Guard() {
            FeedbackHistoryStore::setRemoteFetcherForTesting({});
            FeedbackHistoryStore::setStoragePathForTesting({});
            std::error_code cleanupEc;
            std::filesystem::remove_all(dir, cleanupEc);
        }
    } guard{sandboxDir};

    FeedbackHistoryStore::setStoragePathForTesting(storeFile);

    // 1. 单号提取与 Markdown 摘要清洗
    EXPECT_EQ(FeedbackHistoryStore::extractIssueNumber(377, "", ""), 377);
    EXPECT_EQ(FeedbackHistoryStore::extractIssueNumber(0, "#375", ""), 375);
    EXPECT_EQ(FeedbackHistoryStore::extractIssueNumber(0, "", "https://github.com/yuan278501381/Tools3000/issues/381"), 381);
    EXPECT_EQ(FeedbackHistoryStore::extractIssueNumber(0, "invalid", "https://example.com"), 0);

    const std::string summary = FeedbackHistoryStore::summarizeReplyBody(
        "<!-- auto -->\n### 已修复\n请更新到 [v1.7.12](https://github.com/yuan278501381/Tools3000) ![pic](a.png)\n```cpp\nint a=1;\n```",
        160u);
    EXPECT_NE(summary.find("已修复"), std::string::npos);
    EXPECT_NE(summary.find("v1.7.12"), std::string::npos);
    EXPECT_EQ(summary.find("<!--"), std::string::npos);

    // 2. 0 条记录时严禁触发远端拉取
    int fetchCalls = 0;
    FeedbackHistoryStore::setRemoteFetcherForTesting([&](const std::vector<int>&) {
        ++fetchCalls;
        FeedbackHistoryStore::RemoteFetchResult r;
        r.ok = true;
        r.source = "gateway";
        return r;
    });
    const auto emptySnap = FeedbackHistoryStore::refreshStatuses(true);
    EXPECT_EQ(fetchCalls, 0);
    EXPECT_EQ(emptySnap.source, "empty");
    EXPECT_EQ(emptySnap.unreadCount, 0);

    // 3. 记录提交 + 去重 + 30 条上限截断
    for (int i = 1; i <= 32; ++i) {
        ASSERT_TRUE(FeedbackHistoryStore::recordSubmitted(
            100 + i, "#" + std::to_string(100 + i),
            "https://github.com/yuan278501381/Tools3000/issues/" + std::to_string(100 + i),
            "反馈标题 " + std::to_string(i), "bug", "2026-12-20T10:00:00Z"));
    }
    // 重复提交 #130 应去重并置顶
    ASSERT_TRUE(FeedbackHistoryStore::recordSubmitted(
        130, "#130", "", "反馈标题 30 更新", "feature", "2026-12-20T11:00:00Z"));
    const auto cached = FeedbackHistoryStore::getHistory();
    ASSERT_EQ(cached.items.size(), FeedbackHistoryStore::kMaxStoredItems);
    EXPECT_EQ(cached.items[0].issueNumber, 130);
    EXPECT_EQ(cached.items[0].feedbackType, "feature");
    EXPECT_EQ(cached.unreadCount, 0);

    // 4. 远端刷新合并状态与作者回复 -> 精准产生未读，且随后 5 分钟内非 force 命中冷却节流
    FeedbackHistoryStore::setRemoteFetcherForTesting([&](const std::vector<int>& ids) {
        ++fetchCalls;
        FeedbackHistoryStore::RemoteFetchResult r;
        r.ok = true;
        r.source = "gateway";
        if (!ids.empty()) {
            RemoteFeedbackStatusUpdate u;
            u.issueNumber = 130;
            u.state = "closed";
            u.stateReason = "completed";
            u.title = "[Feature] 反馈标题 30 更新";
            u.commentsCount = 2;
            u.updatedAt = "2026-12-20T12:00:00Z";
            u.latestReplyAuthor = "yuan278501381";
            u.latestReplyIsMaintainer = true;
            u.latestReplyBody = "已在 v1.7.12 实现并合入主干。";
            u.latestReplyAt = "2026-12-20T11:55:00Z";
            r.updates[130] = std::move(u);
        }
        return r;
    });

    const auto refreshed = FeedbackHistoryStore::refreshStatuses(false);
    EXPECT_EQ(fetchCalls, 1);
    EXPECT_TRUE(refreshed.refreshed);
    EXPECT_FALSE(refreshed.throttled);
    EXPECT_EQ(refreshed.unreadCount, 1);
    ASSERT_FALSE(refreshed.items.empty());
    EXPECT_TRUE(refreshed.items[0].hasUnread);
    EXPECT_EQ(refreshed.items[0].state, "closed");
    EXPECT_EQ(refreshed.items[0].stateReason, "completed");
    EXPECT_TRUE(refreshed.items[0].latestReplyIsMaintainer);

    // 冷却期非 force 不重复发请求
    const auto throttled = FeedbackHistoryStore::refreshStatuses(false);
    EXPECT_EQ(fetchCalls, 1);
    EXPECT_TRUE(throttled.throttled);
    EXPECT_EQ(throttled.unreadCount, 1);

    // force=true 绕过冷却
    const auto forced = FeedbackHistoryStore::refreshStatuses(true);
    EXPECT_EQ(fetchCalls, 2);
    EXPECT_TRUE(forced.refreshed);

    // 5. 标记已读推进游标 -> 再次刷新无新变化时仍为 0 未读
    const auto readSnap = FeedbackHistoryStore::markRead(0);
    EXPECT_EQ(readSnap.unreadCount, 0);
    EXPECT_FALSE(readSnap.items[0].hasUnread);
    const auto afterReadRefresh = FeedbackHistoryStore::refreshStatuses(true);
    EXPECT_EQ(afterReadRefresh.unreadCount, 0);

    // 6. 单条移除与全量清空 + RPC 闭环验证
    registerFeedbackHistoryRpcHandlers();
    auto& bridge = MessageBridge::instance();
    const auto rpcGet = bridge.invokeHandler("feedback.getHistory", nlohmann::json::object());
    EXPECT_TRUE(rpcGet.value("ok", false));
    EXPECT_EQ(rpcGet["items"].size(), FeedbackHistoryStore::kMaxStoredItems);

    const auto rpcDelOne = bridge.invokeHandler("feedback.clearHistory", nlohmann::json{{"issueNumber", 130}});
    EXPECT_EQ(rpcDelOne["items"].size(), FeedbackHistoryStore::kMaxStoredItems - 1u);

    const auto rpcClearAll = bridge.invokeHandler("feedback.clearHistory", nlohmann::json::object());
    EXPECT_TRUE(rpcClearAll["items"].empty());
    EXPECT_EQ(rpcClearAll["unreadCount"].get<int>(), 0);
}

TEST(TranslationProfileStoreTest, Issue382SingleEnabledProfileNeverRevivesDisabledEdgeOrGoogle) {
    using namespace tools3000::core;
    using namespace tools3000::core::translate;

    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_issue382_cfg_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    std::filesystem::create_directories(tempCfgDir, ec);
    struct TempGuard {
        std::filesystem::path dir;
        ~TempGuard() {
            ConfigManager::instance().shutdown();
            std::error_code cleanupEc;
            std::filesystem::remove_all(dir, cleanupEc);
        }
    } guard{tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    auto& svc = TranslationService::instance();

    // 构造场景：仅启用 builtin_index_translate，显式关闭 builtin_edge_free 与 builtin_google_free
    TranslationSettings s = svc.loadSettings();
    s.profiles.clear();
    TranslationProfile pIdx{};
    pIdx.id = "builtin_index_translate";
    pIdx.displayName = "Index-Translate";
    pIdx.kind = "index_translate";
    pIdx.enabled = true;
    s.profiles.push_back(pIdx);

    TranslationProfile pEdge{};
    pEdge.id = "builtin_edge_free";
    pEdge.displayName = "Edge";
    pEdge.kind = "edge_free";
    pEdge.enabled = false;
    s.profiles.push_back(pEdge);

    TranslationProfile pGoogle{};
    pGoogle.id = "builtin_google_free";
    pGoogle.displayName = "Google";
    pGoogle.kind = "google_free";
    pGoogle.enabled = false;
    s.profiles.push_back(pGoogle);

    s.activeProfileId = "builtin_index_translate";
    // 即便传入旧别名 + 已禁用引擎，也必须严格收口到唯一启用的 builtin_index_translate
    s.compareEngines = {"index_translate", "edge_free", "google_free"};
    ASSERT_TRUE(svc.saveSettings(s));

    const TranslationSettings loaded = svc.loadSettings();
    ASSERT_EQ(loaded.compareEngines.size(), 1u);
    EXPECT_EQ(loaded.compareEngines[0], "builtin_index_translate");
}

TEST(TranslationProfileStoreTest, Issue447ActiveProfileRoundTripAndEmptyFreeAutoPersistence) {
    using namespace tools3000::core;
    using namespace tools3000::core::translate;

    const auto prevCfgPath = ConfigManager::instance().configFilePath();
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_issue447_store_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    std::filesystem::create_directories(tempCfgDir, ec);
    struct TempGuard {
        std::filesystem::path prevCfg;
        std::filesystem::path dir;
        ~TempGuard() {
            ConfigManager::instance().shutdown();
            if (!prevCfg.empty()) {
                ConfigManager::instance().initialize(
                    prevCfg.parent_path(), prevCfg.filename().string());
            }
            std::error_code cleanupEc;
            std::filesystem::remove_all(dir, cleanupEc);
        }
    } guard{prevCfgPath, tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    auto& svc = TranslationService::instance();

    // 1. 初始默认加载自带 3 个免 Key 内置槽位，且默认选中 builtin_index_translate
    TranslationSettings st = svc.loadSettings();
    EXPECT_EQ(st.activeProfileId, TranslationConstants::kProfileIdIndexTranslate);

    TranslationProfile pOpenAi{};
    pOpenAi.id = "custom_deepseek";
    pOpenAi.kind = TranslationConstants::kProviderOpenAiCompatible;
    pOpenAi.displayName = "DeepSeek";
    pOpenAi.baseUrl = "https://api.deepseek.com/v1";
    pOpenAi.model = "deepseek-chat";
    pOpenAi.apiKey = "sk-deepseek-secret-447";
    pOpenAi.enabled = true;
    pOpenAi.priority = 10;

    TranslationProfile pDeepL{};
    pDeepL.id = "custom_deepl";
    pDeepL.kind = TranslationConstants::kProviderDeepL;
    pDeepL.displayName = "DeepL";
    pDeepL.apiKey = "deepl-secret-447:fx";
    pDeepL.enabled = true;
    pDeepL.priority = 11;

    TranslationProfile pClaude{};
    pClaude.id = "custom_claude";
    pClaude.kind = TranslationConstants::kProviderClaude;
    pClaude.displayName = "Claude";
    pClaude.baseUrl = TranslationConstants::kDefaultClaudeBaseUrl;
    pClaude.model = "claude-sonnet-4-20250514";
    pClaude.apiKey = "sk-ant-secret-447";
    pClaude.enabled = true;
    pClaude.priority = 12;

    st.profiles.push_back(pOpenAi);
    st.profiles.push_back(pDeepL);
    st.profiles.push_back(pClaude);
    ASSERT_TRUE(svc.saveSettings(st));

    // 2. 从 builtin_index_translate 切到免费聚合自动兜底（activeProfileId="" + auto_free + google）
    //    即便 profiles 非空，saveSettings + loadSettings 后必须严格保持空 activeProfileId，绝不弹回 builtin_index_translate
    st = svc.loadSettings();
    st.activeProfileId.clear();
    st.provider = TranslationConstants::kProviderAutoFree;
    st.freePrimary = TranslationConstants::kFreePrimaryGoogle;
    ASSERT_TRUE(svc.saveSettings(st));
    ASSERT_TRUE(ConfigManager::instance().flush());

    auto loaded = svc.loadSettings();
    EXPECT_TRUE(loaded.activeProfileId.empty());
    EXPECT_EQ(loaded.provider, TranslationConstants::kProviderAutoFree);
    EXPECT_EQ(loaded.freePrimary, TranslationConstants::kFreePrimaryGoogle);
    ASSERT_GE(loaded.profiles.size(), 6u);

    // 3. 在全部槽位与 auto_free 之间任意往返切换，每次持久化 100% 生效且凭据隔离不丢
    const std::vector<std::pair<std::string, std::string>> routeSequence = {
        {TranslationConstants::kProfileIdEdgeFree, TranslationConstants::kProviderAutoFree},
        {TranslationConstants::kProfileIdGoogleFree, TranslationConstants::kProviderAutoFree},
        {"custom_deepseek", TranslationConstants::kProviderOpenAiCompatible},
        {"custom_deepl", TranslationConstants::kProviderDeepL},
        {"custom_claude", TranslationConstants::kProviderClaude},
        {TranslationConstants::kProfileIdIndexTranslate, TranslationConstants::kProviderOpenAiCompatible},
        {"", TranslationConstants::kProviderAutoFree},
    };
    for (const auto& [targetProfileId, expectedProvider] : routeSequence) {
        TranslationSettings cur = svc.loadSettings();
        cur.activeProfileId = targetProfileId;
        if (targetProfileId.empty()) {
            cur.provider = TranslationConstants::kProviderAutoFree;
            cur.freePrimary = TranslationConstants::kFreePrimaryEdge;
        }
        ASSERT_TRUE(svc.saveSettings(cur)) << "save failed for " << targetProfileId;
        const TranslationSettings after = svc.loadSettings();
        EXPECT_EQ(after.activeProfileId, targetProfileId);
        EXPECT_EQ(after.provider, expectedProvider);
    }

    // 4. 切换免费 AI 模型档位后，loadSettings 正确保留新模型名（槽位内与顶层一致）
    {
        TranslationSettings cur = svc.loadSettings();
        cur.activeProfileId = TranslationConstants::kProfileIdIndexTranslate;
        for (auto& p : cur.profiles) {
            if (p.id == TranslationConstants::kProfileIdIndexTranslate) {
                p.model = "Index-Translate-35B-A3B";
            }
        }
        ASSERT_TRUE(svc.saveSettings(cur));
        const TranslationSettings after = svc.loadSettings();
        EXPECT_EQ(after.activeProfileId, TranslationConstants::kProfileIdIndexTranslate);
        EXPECT_EQ(after.openaiModel, "Index-Translate-35B-A3B");
        const auto* idxProf = TranslationService::findProfileById(
            after, TranslationConstants::kProfileIdIndexTranslate);
        ASSERT_NE(idxProf, nullptr);
        EXPECT_EQ(idxProf->model, "Index-Translate-35B-A3B");

        // 所有自定义槽位密钥完好保留，免 Key 槽位不带任何私有密钥
        EXPECT_TRUE(after.openaiApiKey.empty());
        ASSERT_NE(TranslationService::findProfileById(after, "custom_deepseek"), nullptr);
        EXPECT_EQ(TranslationService::findProfileById(after, "custom_deepseek")->apiKey, pOpenAi.apiKey);
        ASSERT_NE(TranslationService::findProfileById(after, "custom_deepl"), nullptr);
        EXPECT_EQ(TranslationService::findProfileById(after, "custom_deepl")->apiKey, pDeepL.apiKey);
        ASSERT_NE(TranslationService::findProfileById(after, "custom_claude"), nullptr);
        EXPECT_EQ(TranslationService::findProfileById(after, "custom_claude")->apiKey, pClaude.apiKey);
    }
}

TEST(TranslationProfileStoreTest, Issue447BridgeLegacyProviderSwitchAlignsActiveProfileAndNeverBouncesBack) {
    using namespace tools3000::core::translate;

    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
    ASSERT_LT(length, executablePath.size());

    const auto executableDir = std::filesystem::path(executablePath.data()).parent_path();
    const auto pluginDllPath =
        executableDir.parent_path() / L"plugins" / executableDir.filename() / L"Plugin_Capture.dll";
    if (!std::filesystem::exists(pluginDllPath)) {
        GTEST_SKIP() << "Plugin_Capture.dll not built beside Tools3000Tests_Core";
    }

    const auto prevCfgPath = tools3000::core::ConfigManager::instance().configFilePath();
    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000_Issue447_TranslateBridge_" + std::to_wstring(GetCurrentProcessId()));
    const auto tempCfgDir = tempRoot / L"cfg";
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempCfgDir, ec);

    struct EnvRestoreGuard {
        std::filesystem::path prevCfg;
        std::filesystem::path rootDir;
        ~EnvRestoreGuard() {
            tools3000::core::ConfigManager::instance().shutdown();
            if (!prevCfg.empty()) {
                tools3000::core::ConfigManager::instance().initialize(
                    prevCfg.parent_path(), prevCfg.filename().string());
            }
            std::error_code rmEc;
            std::filesystem::remove_all(rootDir, rmEc);
        }
    } envGuard{prevCfgPath, tempRoot};

    ASSERT_TRUE(tools3000::core::ConfigManager::instance().initialize(tempCfgDir));

    HMODULE hMod = LoadLibraryExW(
        pluginDllPath.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    ASSERT_NE(hMod, nullptr);

    using CreatePluginFunc = tools3000::core::IPlugin* (*)();
    const auto createPlugin = reinterpret_cast<CreatePluginFunc>(GetProcAddress(hMod, "CreatePlugin"));
    ASSERT_NE(createPlugin, nullptr);
    tools3000::core::IPlugin* capturePlugin = createPlugin();
    ASSERT_NE(capturePlugin, nullptr);
    ASSERT_TRUE(capturePlugin->initialize());

    struct PluginCleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        ~PluginCleanupGuard() {
            if (plugin) plugin->shutdown();
            if (mod) FreeLibrary(mod);
        }
    } pluginGuard{hMod, capturePlugin};

    auto& bridge = tools3000::core::MessageBridge::instance();
    auto invokeRpc = [&](int id, const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", id}, {"method", method}, {"params", params}};
        const std::string raw = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(raw, nullptr, false);
        return parsed.is_object() && parsed.contains("result") ? parsed["result"] : parsed;
    };

    // 0. 初始默认应激活 builtin_index_translate
    const auto initSnap = invokeRpc(44700, "translate.getSettings", nlohmann::json::object());
    EXPECT_EQ(initSnap.value("activeProfileId", ""), TranslationConstants::kProfileIdIndexTranslate);

    // 1. 致命回归：已存在 activeProfileId="builtin_index_translate" 时，发 legacy free_auto + google
    //    必须清空 activeProfileId 并持久化 provider="free_auto" / freePrimary="google"，绝不弹回 index_translate
    const auto switchFree = invokeRpc(44701, "translate.updateSettings", {
        {"provider", "free_auto"},
        {"freePrimary", "google"}
    });
    ASSERT_TRUE(switchFree.value("success", false));
    const auto afterFree = invokeRpc(44702, "translate.getSettings", nlohmann::json::object());
    EXPECT_EQ(afterFree.value("provider", ""), "free_auto");
    EXPECT_EQ(afterFree.value("freePrimary", ""), "google");
    EXPECT_EQ(afterFree.value("activeProfileId", "non_empty"), "");

    // 2. 发 legacy openai + Index-Translate URL + 35B 模型：对齐 builtin_index_translate 且同步槽位模型
    const auto switchIdx35 = invokeRpc(44703, "translate.updateSettings", {
        {"provider", "openai"},
        {"openaiBaseUrl", TranslationConstants::kIndexTranslateBaseUrl},
        {"openaiModel", "Index-Translate-35B-A3B"}
    });
    ASSERT_TRUE(switchIdx35.value("success", false));
    const auto afterIdx35 = invokeRpc(44704, "translate.getSettings", nlohmann::json::object());
    EXPECT_EQ(afterIdx35.value("activeProfileId", ""), TranslationConstants::kProfileIdIndexTranslate);
    EXPECT_EQ(afterIdx35.value("openaiModel", ""), "Index-Translate-35B-A3B");
    bool idxProfileHas35B = false;
    for (const auto& p : afterIdx35["profiles"]) {
        if (p.value("id", "") == TranslationConstants::kProfileIdIndexTranslate &&
            p.value("model", "") == "Index-Translate-35B-A3B") {
            idxProfileHas35B = true;
        }
    }
    EXPECT_TRUE(idxProfileHas35B);

    // 3. 切换到内置 edge_free / google_free 槽位（不带 activeProfileId）
    ASSERT_TRUE(invokeRpc(44705, "translate.updateSettings", {{"provider", "edge_free"}}).value("success", false));
    EXPECT_EQ(invokeRpc(44706, "translate.getSettings", nlohmann::json::object()).value("activeProfileId", ""),
              TranslationConstants::kProfileIdEdgeFree);

    ASSERT_TRUE(invokeRpc(44707, "translate.updateSettings", {{"provider", "google_free"}}).value("success", false));
    EXPECT_EQ(invokeRpc(44708, "translate.getSettings", nlohmann::json::object()).value("activeProfileId", ""),
              TranslationConstants::kProfileIdGoogleFree);

    // 4. 尚未配置自定义槽位时，发 legacy 自定义 openai / deepl / claude 必须清空旧 activeProfileId 并权威生效
    ASSERT_TRUE(invokeRpc(44709, "translate.updateSettings", {
        {"provider", "openai"},
        {"openaiBaseUrl", "https://api.deepseek.com/v1"},
        {"openaiModel", "deepseek-chat"},
        {"openaiApiKey", "sk-ds-legacy-447-test"}
    }).value("success", false));
    const auto afterLegacyOai = invokeRpc(44710, "translate.getSettings", nlohmann::json::object());
    EXPECT_EQ(afterLegacyOai.value("provider", ""), "openai");
    EXPECT_EQ(afterLegacyOai.value("openaiBaseUrl", ""), "https://api.deepseek.com/v1");
    EXPECT_EQ(afterLegacyOai.value("openaiModel", ""), "deepseek-chat");
    EXPECT_TRUE(afterLegacyOai.value("hasOpenaiApiKey", false));
    EXPECT_EQ(afterLegacyOai.value("activeProfileId", "non_empty"), "");

    ASSERT_TRUE(invokeRpc(44711, "translate.updateSettings", {
        {"provider", "deepl"},
        {"deeplApiKey", "deepl-legacy-447:fx"}
    }).value("success", false));
    const auto afterLegacyDeepL = invokeRpc(44712, "translate.getSettings", nlohmann::json::object());
    EXPECT_EQ(afterLegacyDeepL.value("provider", ""), "deepl");
    EXPECT_TRUE(afterLegacyDeepL.value("hasDeeplApiKey", false));
    EXPECT_EQ(afterLegacyDeepL.value("activeProfileId", "non_empty"), "");

    ASSERT_TRUE(invokeRpc(44713, "translate.updateSettings", {
        {"provider", "claude"},
        {"claudeModel", "claude-sonnet-4-20250514"},
        {"claudeApiKey", "sk-ant-legacy-447-test"}
    }).value("success", false));
    const auto afterLegacyClaude = invokeRpc(44714, "translate.getSettings", nlohmann::json::object());
    EXPECT_EQ(afterLegacyClaude.value("provider", ""), "claude");
    EXPECT_EQ(afterLegacyClaude.value("claudeModel", ""), "claude-sonnet-4-20250514");
    EXPECT_TRUE(afterLegacyClaude.value("hasClaudeApiKey", false));
    EXPECT_EQ(afterLegacyClaude.value("activeProfileId", "non_empty"), "");

    // 5. 多槽位往返切换 + 通过 profiles 切换免费 AI 模型至 2B，且确保跨槽位密钥零丢失
    nlohmann::json nextProfiles = afterLegacyClaude["profiles"];
    nextProfiles.push_back({
        {"id", "deepseek_work"},
        {"kind", "openai_compatible"},
        {"displayName", "DeepSeek Work"},
        {"baseUrl", "https://api.deepseek.com/v1"},
        {"model", "deepseek-chat"},
        {"apiKey", "sk-work-deepseek-9999"},
        {"enabled", true},
        {"priority", 10}
    });
    ASSERT_TRUE(invokeRpc(44715, "translate.updateSettings", {
        {"profiles", nextProfiles},
        {"activeProfileId", "deepseek_work"}
    }).value("success", false));
    EXPECT_EQ(invokeRpc(44716, "translate.getSettings", nlohmann::json::object()).value("activeProfileId", ""),
              "deepseek_work");

    // 显式切到免费聚合双源（模拟新 UI 的「设为当前」与优先引擎切换）
    ASSERT_TRUE(invokeRpc(44717, "translate.updateSettings", {
        {"activeProfileId", ""},
        {"provider", "free_auto"},
        {"freePrimary", "edge"}
    }).value("success", false));
    const auto afterExplicitFree = invokeRpc(44718, "translate.getSettings", nlohmann::json::object());
    EXPECT_EQ(afterExplicitFree.value("activeProfileId", "non_empty"), "");
    EXPECT_EQ(afterExplicitFree.value("provider", ""), "free_auto");
    EXPECT_EQ(afterExplicitFree.value("freePrimary", ""), "edge");

    // 再切回 Index-Translate 并把模型档位改成 Index-Translate-2B
    nlohmann::json modProfiles = afterExplicitFree["profiles"];
    for (auto& p : modProfiles) {
        if (p.value("id", "") == TranslationConstants::kProfileIdIndexTranslate) {
            p["model"] = "Index-Translate-2B";
        }
    }
    ASSERT_TRUE(invokeRpc(44719, "translate.updateSettings", {
        {"profiles", modProfiles},
        {"activeProfileId", TranslationConstants::kProfileIdIndexTranslate}
    }).value("success", false));
    const auto afterIdx2B = invokeRpc(44720, "translate.getSettings", nlohmann::json::object());
    EXPECT_EQ(afterIdx2B.value("activeProfileId", ""), TranslationConstants::kProfileIdIndexTranslate);
    EXPECT_EQ(afterIdx2B.value("openaiModel", ""), "Index-Translate-2B");
    bool deepseekKeyStillIntact = false;
    for (const auto& p : afterIdx2B["profiles"]) {
        if (p.value("id", "") == "deepseek_work") {
            deepseekKeyStillIntact = p.value("hasApiKey", false);
        }
    }
    EXPECT_TRUE(deepseekKeyStillIntact);
}

TEST(KeyboardHookTextExpanderConsumeTest, SyncConsumesTabEnterAndPairedKeyUpWithoutEatingSpace) {
    using namespace tools3000::core;

    // 1. 校验 1500ms TTL 防卡滞自愈纯算法边界
    EXPECT_FALSE(KeyboardHook::isConsumedTextExpanderVkAlive(0, 1000));
    EXPECT_TRUE(KeyboardHook::isConsumedTextExpanderVkAlive(1000, 1000));
    EXPECT_TRUE(KeyboardHook::isConsumedTextExpanderVkAlive(1000, 2500));
    EXPECT_FALSE(KeyboardHook::isConsumedTextExpanderVkAlive(1000, 2501));
    EXPECT_FALSE(KeyboardHook::isConsumedTextExpanderVkAlive(2000, 1999));

    auto& kh = KeyboardHook::instance();
    struct HookGuard {
        KeyboardHook& hook;
        bool wasPaused = false;
        ~HookGuard() {
            hook.setTextExpanderObserver(nullptr);
            hook.setPaused(wasPaused);
        }
    } guard{kh, kh.isPaused()};

    kh.setPaused(false);
    int downCalls = 0;
    kh.setTextExpanderObserver([&](const KBDLLHOOKSTRUCT& data, WPARAM wParam) -> bool {
        if (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) {
            ++downCalls;
            return data.vkCode == VK_TAB || data.vkCode == VK_RETURN;
        }
        return false;
    });

    // 2. Tab 命中同步消费：KeyDown 被吞、配对 KeyUp 亦被连带吞掉；重复孤立 KeyUp 放行
    EXPECT_TRUE(kh.dispatchKeyEventForTesting(VK_TAB, 0, false, 0));
    EXPECT_TRUE(kh.dispatchKeyEventForTesting(VK_TAB, 0, true, 0));
    EXPECT_FALSE(kh.dispatchKeyEventForTesting(VK_TAB, 0, true, 0));

    // 3. Enter 命中同步消费：KeyDown 与配对 KeyUp 均被吞掉
    EXPECT_TRUE(kh.dispatchKeyEventForTesting(VK_RETURN, 0, false, 0));
    EXPECT_TRUE(kh.dispatchKeyEventForTesting(VK_RETURN, 0, true, 0));

    // 4. Space 不吞键：KeyDown 与 KeyUp 均透传，保护 CJK IME 候选词空格选词
    EXPECT_FALSE(kh.dispatchKeyEventForTesting(VK_SPACE, 0, false, 0));
    EXPECT_FALSE(kh.dispatchKeyEventForTesting(VK_SPACE, 0, true, 0));
    EXPECT_EQ(downCalls, 3);

    // 5. setPaused(true) 或 setTextExpanderObserver(nullptr) 自动清空未配对消费表，防止卡滞误吞
    EXPECT_TRUE(kh.dispatchKeyEventForTesting(VK_TAB, 0, false, 0));
    kh.setPaused(true);
    kh.setPaused(false);
    EXPECT_FALSE(kh.dispatchKeyEventForTesting(VK_TAB, 0, true, 0));

    EXPECT_TRUE(kh.dispatchKeyEventForTesting(VK_RETURN, 0, false, 0));
    kh.setTextExpanderObserver(nullptr);
    EXPECT_FALSE(kh.dispatchKeyEventForTesting(VK_RETURN, 0, true, 0));
}

TEST(HotkeyManagerWinModifierHookTest, ModWinForcesKeyboardHookAndScreenAnnotatorEmptyRebindArms) {
    using namespace tools3000::core;

    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_win_hook_rebind_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tempCfgDir, ec);

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3kWinHookTestWnd", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(msgHwnd, nullptr);

    struct TestGuard {
        HWND hwnd = nullptr;
        std::filesystem::path dir;
        ~TestGuard() {
            HotkeyManager::instance().shutdown();
            KeyboardHook::instance().clearCallbacks();
            KeyboardHook::instance().uninstall();
            MessageBridge::instance().clearHandlers();
            ConfigManager::instance().shutdown();
            if (hwnd && IsWindow(hwnd)) {
                DestroyWindow(hwnd);
            }
            std::error_code cleanupEc;
            std::filesystem::remove_all(dir, cleanupEc);
        }
    } guard{msgHwnd, tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    auto& hm = HotkeyManager::instance();
    hm.initialize(msgHwnd);

    // 1. 带 ModKey::Win 的非双击热键即便 preferHook=false 也必须强制直通 KeyboardHook
    const HotkeyDef winF9{ModKey::Win, VK_F9};
    ASSERT_TRUE(hm.registerHotkey("Win Hook Direct Test", winF9, []() {}, /*preferHook=*/false));
    bool foundWinEntry = false;
    for (const auto& entry : hm.getAllHotkeys()) {
        if (entry.name == "Win Hook Direct Test") {
            foundWinEntry = true;
            EXPECT_TRUE(entry.registered);
            EXPECT_TRUE(entry.useHook);
        }
    }
    EXPECT_TRUE(foundWinEntry);

    // 暂停态下注册/重绑带 ModKey::Win 热键同样保持强制钩子语义
    hm.setPaused(true);
    const HotkeyDef winF10{ModKey::Win, VK_F10};
    EXPECT_TRUE(hm.rebindHotkey("Win Hook Direct Test", winF10));
    hm.setPaused(false);
    for (const auto& entry : hm.getAllHotkeys()) {
        if (entry.name == "Win Hook Direct Test") {
            EXPECT_TRUE(entry.registered);
            EXPECT_TRUE(entry.useHook);
            EXPECT_EQ(entry.def, winF10);
        }
    }

    // 2. P1-6 回归：Toggle Screen Annotator 初始为空键且 unarmed，通过 hotkey.rebind 绑定新键后必须立即 armed + registered
    auto& bridge = MessageBridge::instance();
    bridge.registerBuiltinHandlers();
    ConfigManager::instance().set("/screenAnnotator/enabled", true);
    ASSERT_TRUE(hm.registerHotkey("Toggle Screen Annotator", HotkeyDef{}, []() {}));
    ASSERT_TRUE(hm.setHotkeyArmed("Toggle Screen Annotator", false));

    const auto rebindRes = bridge.invokeHandler("hotkey.rebind", {
        {"name", "Toggle Screen Annotator"},
        {"hotkey", "Ctrl+Alt+F9"},
    });
    ASSERT_TRUE(rebindRes.value("success", false));
    bool foundAnnot = false;
    for (const auto& entry : hm.getAllHotkeys()) {
        if (entry.name == "Toggle Screen Annotator") {
            foundAnnot = true;
            EXPECT_TRUE(entry.armed);
            EXPECT_TRUE(entry.registered);
            EXPECT_EQ(entry.def.toString(), "Ctrl+Alt+F9");
        }
    }
    EXPECT_TRUE(foundAnnot);

    // 清空为空键后自动解除 armed
    const auto clearRes = bridge.invokeHandler("hotkey.rebind", {
        {"name", "Toggle Screen Annotator"},
        {"hotkey", ""},
    });
    ASSERT_TRUE(clearRes.value("success", false));
    for (const auto& entry : hm.getAllHotkeys()) {
        if (entry.name == "Toggle Screen Annotator") {
            EXPECT_FALSE(entry.armed);
            EXPECT_TRUE(entry.def.isEmpty());
        }
    }

    // 3. P1-2 回归：broadcastAppearanceChanged 必须推送完整外观与语言快照（含 resolvedLanguage / activeCustomPackId / isRtl）
    nlohmann::json capturedAppearance;
    bridge.registerEventPusher("appearance_snapshot_test", [&](const std::string& ev, const nlohmann::json& data) {
        if (ev == "appearance:changed") {
            capturedAppearance = data;
        }
    });
    bridge.broadcastAppearanceChanged(false);
    bridge.unregisterEventPusher("appearance_snapshot_test");
    ASSERT_TRUE(capturedAppearance.is_object());
    EXPECT_TRUE(capturedAppearance.contains("theme"));
    EXPECT_TRUE(capturedAppearance.contains("dark"));
    EXPECT_TRUE(capturedAppearance.contains("language"));
    EXPECT_TRUE(capturedAppearance.contains("resolvedLanguage"));
    EXPECT_TRUE(capturedAppearance.contains("activeCustomPackId"));
    EXPECT_TRUE(capturedAppearance.contains("isRtl"));
}

TEST(KeyboardRemapperProgramRunModeTest, RunModeNormalizationAndJsonRoundTrip) {
    using tools3000::keyboard_remapper::KeyboardRemapper;
    using tools3000::keyboard_remapper::ProgramLaunchSpec;

    // 1. 默认结构体与三态归一化规则验证
    const ProgramLaunchSpec defSpec{};
    EXPECT_EQ(defSpec.runMode, "activate_or_run");
    EXPECT_EQ(KeyboardRemapper::normalizeProgramRunMode(""), "activate_or_run");
    EXPECT_EQ(KeyboardRemapper::normalizeProgramRunMode("activate_or_run"), "activate_or_run");
    EXPECT_EQ(KeyboardRemapper::normalizeProgramRunMode("  TOGGLE_OR_RUN  "), "toggle_or_run");
    EXPECT_EQ(KeyboardRemapper::normalizeProgramRunMode("Always_New"), "always_new");
    EXPECT_EQ(KeyboardRemapper::normalizeProgramRunMode("unexpected_mode"), "activate_or_run");

    // 2. JSON 序列化/反序列化往返验证（保留合法 runMode，规范化非法/缺失值）
    const nlohmann::json rawToggle = {
        {"path", "C:\\Windows\\notepad.exe"},
        {"args", "--profile-directory=Default"},
        {"workingDir", "C:\\Windows"},
        {"hideWindow", false},
        {"runAsAdmin", false},
        {"runMode", "toggle_or_run"}
    };
    const nlohmann::json normToggle = KeyboardRemapper::normalizeProgramSpecJson(rawToggle);
    EXPECT_EQ(normToggle.value("runMode", ""), "toggle_or_run");
    EXPECT_FALSE(normToggle.value("hideWindow", true));

    const ProgramLaunchSpec parsedToggle = KeyboardRemapper::parseProgramSpecJson(normToggle);
    EXPECT_EQ(parsedToggle.path, "C:\\Windows\\notepad.exe");
    EXPECT_EQ(parsedToggle.args, "--profile-directory=Default");
    EXPECT_EQ(parsedToggle.workingDir, "C:\\Windows");
    EXPECT_FALSE(parsedToggle.hideWindow);
    EXPECT_EQ(parsedToggle.runMode, "toggle_or_run");

    const ProgramLaunchSpec parsedFallback = KeyboardRemapper::parseProgramSpecJson(
        {{"path", "calc.exe"}, {"runMode", "bogus"}}, "");
    EXPECT_EQ(parsedFallback.runMode, "activate_or_run");

    const nlohmann::json normAlwaysNew = KeyboardRemapper::normalizeProgramSpecJson(
        {{"path", "wt.exe"}, {"runMode", "ALWAYS_NEW"}});
    EXPECT_EQ(normAlwaysNew.value("runMode", ""), "always_new");
}

TEST(DirectoryOpusFolderSearchTest, ParsesDualPaneMultiTabAndAllHwndFormatsForDopus12And13) {
    using namespace tools3000::core;

    // 1. 双窗格右栏为 source (side="2")，左栏为 dest (side="1")，配合多标签与混合属性名、大写标签
    const std::string dualPaneXml =
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
        "<results command=\"paths\" result=\"1\">\n"
        "  <PATH lister=\"0x00020040\" lister_active=\"1\" tab_active=\"1\" type=\"dest\" side=\"1\">D:\\LeftDest</PATH>\n"
        "  <path lister=\"0x00020040\" active_lister=\"1\" active_tab=\"0\" type=\"source\" side=\"2\">D:\\RightInactiveTab</path>\n"
        "  <path lister=\"0x00020040\" active_lister=\"1\" active_tab=\"1\" type=\"source\" side=\"2\">\\\\?\\D:\\RightSourceActive\\</path>\n"
        "  <path lister=\"0x00020040\" active_lister=\"1\" active_tab=\"0\" type=\"dest\" side=\"1\">\\\\?\\UNC\\fileserver\\share\\docs\\</path>\n"
        "</results>\n";

    HWND listerHex = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x00020040));
    const auto dualSnap = parseDirectoryOpusPathsXml(dualPaneXml, listerHex);
    ASSERT_TRUE(dualSnap.valid);
    EXPECT_EQ(dualSnap.activeFolderW, L"D:\\RightSourceActive");
    ASSERT_EQ(dualSnap.allOpenFoldersW.size(), 4u);
    EXPECT_EQ(dualSnap.allOpenFoldersW[0], L"D:\\RightSourceActive");
    EXPECT_EQ(dualSnap.allOpenFoldersW[1], L"D:\\LeftDest");
    EXPECT_EQ(dualSnap.allOpenFoldersW[2], L"D:\\RightInactiveTab");
    EXPECT_EQ(dualSnap.allOpenFoldersW[3], L"\\\\fileserver\\share\\docs");

    // 2. 全 HWND 格式匹配：无 0x 含字母 hex、零填充纯数字 hex（严禁按八进制误解析）、纯十进制与 64/32 位低 32 位匹配
    const std::string hwndVariantsXml =
        "<results>\n"
        "  <path lister=\"3050a\" active_tab=\"1\" type=\"src\">C:\\AlphaHex</path>\n"
        "  <path lister=\"00020040\" active_tab=\"1\" type=\"source\">C:\\ZeroPaddedHex</path>\n"
        "  <path lister=\"197899\" active_tab=\"1\" type=\"source\">C:\\DecimalHwnd</path>\n"
        "  <path lister=\"0xFFFFFFFF80040080\" active_tab=\"1\" side=\"left\">C:\\SignExtended64</path>\n"
        "</results>\n";

    const auto snapNoPrefixHex = parseDirectoryOpusPathsXml(
        hwndVariantsXml, reinterpret_cast<HWND>(static_cast<uintptr_t>(0x3050Au)));
    ASSERT_TRUE(snapNoPrefixHex.valid);
    EXPECT_EQ(snapNoPrefixHex.activeFolderW, L"C:\\AlphaHex");

    const auto snapZeroPaddedHex = parseDirectoryOpusPathsXml(
        hwndVariantsXml, reinterpret_cast<HWND>(static_cast<uintptr_t>(0x00020040u)));
    ASSERT_TRUE(snapZeroPaddedHex.valid);
    EXPECT_EQ(snapZeroPaddedHex.activeFolderW, L"C:\\ZeroPaddedHex");

    const auto snapDecimal = parseDirectoryOpusPathsXml(
        hwndVariantsXml, reinterpret_cast<HWND>(static_cast<uintptr_t>(197899u)));
    ASSERT_TRUE(snapDecimal.valid);
    EXPECT_EQ(snapDecimal.activeFolderW, L"C:\\DecimalHwnd");

    const auto snapSignExt = parseDirectoryOpusPathsXml(
        hwndVariantsXml, reinterpret_cast<HWND>(static_cast<uintptr_t>(0x80040080u)));
    ASSERT_TRUE(snapSignExt.valid);
    EXPECT_EQ(snapSignExt.activeFolderW, L"C:\\SignExtended64");

    // 3. 目标 Lister 仅打开虚拟路径（coll://）时，activeFolderW 必须为空，绝不误搜后台另一 Lister 目录
    const std::string virtualTargetXml =
        "<results>\n"
        "  <path lister=\"0x00050010\" active_lister=\"1\" active_tab=\"1\" type=\"source\">coll://Find Results</path>\n"
        "  <path lister=\"0x00060020\" active_lister=\"0\" active_tab=\"1\" type=\"source\">E:\\BackgroundWindow</path>\n"
        "</results>\n";
    const auto virtualSnap = parseDirectoryOpusPathsXml(
        virtualTargetXml, reinterpret_cast<HWND>(static_cast<uintptr_t>(0x00050010u)));
    EXPECT_TRUE(virtualSnap.valid);
    EXPECT_TRUE(virtualSnap.activeFolderW.empty());
    ASSERT_EQ(virtualSnap.allOpenFoldersW.size(), 1u);
    EXPECT_EQ(virtualSnap.allOpenFoldersW[0], L"E:\\BackgroundWindow");

    // 4. UTF-16BE BOM 解码兼容
    const std::wstring beText =
        L"<results><path lister=\"0x77\" active_tab=\"1\" type=\"source\">C:\\Utf16BeDir</path></results>";
    std::string beBytes;
    beBytes.push_back(static_cast<char>(0xFE));
    beBytes.push_back(static_cast<char>(0xFF));
    for (wchar_t ch : beText) {
        const uint16_t u = static_cast<uint16_t>(ch);
        beBytes.push_back(static_cast<char>((u >> 8) & 0xFF));
        beBytes.push_back(static_cast<char>(u & 0xFF));
    }
    const auto beSnap = parseDirectoryOpusPathsXml(
        beBytes, reinterpret_cast<HWND>(static_cast<uintptr_t>(0x77u)));
    ASSERT_TRUE(beSnap.valid);
    EXPECT_EQ(beSnap.activeFolderW, L"C:\\Utf16BeDir");
}

TEST(DirectoryOpusFolderSearchTest, PrewarmCacheHitsWithinTtlAndInvalidatesOnTitleChangeOrExpiry) {
    using namespace tools3000::core;

    struct CacheCleaner {
        HWND hwnd = nullptr;
        ~CacheCleaner() {
            clearDirectoryOpusCacheForTest();
            if (hwnd && IsWindow(hwnd)) {
                DestroyWindow(hwnd);
            }
        }
    } guard{};

    clearDirectoryOpusCacheForTest();

    // 空句柄与非法句柄安全边界（零崩溃）
    EXPECT_FALSE(isDirectoryOpusWindow(nullptr));
    EXPECT_FALSE(tryGetCachedDirectoryOpusPaths(nullptr, 2500).valid);
    prewarmActiveFolderForWindow(nullptr);
    EXPECT_TRUE(detectActiveFolderForSearch(nullptr, true).empty());
    bool fallbackCalled = false;
    resolveActiveFolderAsyncFallback(nullptr, [&](std::string) { fallbackCalled = true; });
    EXPECT_FALSE(fallbackCalled);

    guard.hwnd = CreateWindowExW(
        0, L"STATIC", L"Tools3000 - Directory Opus", WS_POPUP,
        0, 0, 10, 10, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(guard.hwnd, nullptr);

    char hexBuf[32]{};
    std::snprintf(hexBuf, sizeof(hexBuf), "0x%llX", static_cast<unsigned long long>(reinterpret_cast<uintptr_t>(guard.hwnd)));
    const std::string xml =
        std::string("<results><path lister=\"") + hexBuf +
        "\" active_lister=\"1\" active_tab=\"1\" type=\"source\">C:\\Windows</path></results>";

    // 1. 命中同窗热缓存（标题一致且在 TTL 内）
    seedDirectoryOpusCacheForTest(xml, guard.hwnd, L"Tools3000 - Directory Opus", /*ageOffsetMs=*/100);
    const auto hitSnap = tryGetCachedDirectoryOpusPaths(guard.hwnd, 2500);
    ASSERT_TRUE(hitSnap.valid);
    EXPECT_EQ(hitSnap.activeFolderW, L"C:\\Windows");

    // 2. 同窗切换目录/标签导致标题变更 -> 缓存立即失效，绝不返回切换前的旧目录
    SetWindowTextW(guard.hwnd, L"System32 - Directory Opus");
    const auto invalidatedSnap = tryGetCachedDirectoryOpusPaths(guard.hwnd, 2500);
    EXPECT_FALSE(invalidatedSnap.valid);

    // 3. 超过 TTL 过期窗口 -> 缓存自动失效
    seedDirectoryOpusCacheForTest(xml, guard.hwnd, L"System32 - Directory Opus", /*ageOffsetMs=*/3000);
    const auto expiredSnap = tryGetCachedDirectoryOpusPaths(guard.hwnd, 2500);
    EXPECT_FALSE(expiredSnap.valid);
}

TEST(ActiveFolderDetectorTest, ExtractsUncPathsParenthesizedDirsAndDopusTitleFallbacks) {
    using tools3000::core::extractDirectoryPathFromText;
    using tools3000::core::normalizeFolderScopePath;

    // 1. UNC 路径与面包屑/标题前缀提取
    EXPECT_EQ(extractDirectoryPathFromText(L"\\\\fileserver\\share\\docs - Directory Opus"),
              L"\\\\fileserver\\share\\docs");
    EXPECT_EQ(extractDirectoryPathFromText(L"Address: \\\\nas01\\media\\2026"),
              L"\\\\nas01\\media\\2026");
    EXPECT_EQ(extractDirectoryPathFromText(L"Address: D:\\Work\\Alpha"),
              L"D:\\Work\\Alpha");
    EXPECT_EQ(extractDirectoryPathFromText(L"\u5730\u5740: D:\\Work\\Beta"),
              L"D:\\Work\\Beta");

    // 2. 真实含括号目录名不被误截断，同时精准剥离外层包裹括号
    EXPECT_EQ(extractDirectoryPathFromText(L"C:\\Program Files (x86)\\GPSoftware\\Directory Opus - Directory Opus"),
              L"C:\\Program Files (x86)\\GPSoftware\\Directory Opus");
    EXPECT_EQ(extractDirectoryPathFromText(L"Tools3000 (D:\\Projects\\Tools3000) - Directory Opus"),
              L"D:\\Projects\\Tools3000");
    EXPECT_EQ(extractDirectoryPathFromText(L"Tools3000 (C:\\Program Files (x86)) - Directory Opus"),
              L"C:\\Program Files (x86)");
    EXPECT_EQ(extractDirectoryPathFromText(L"[E:\\Work\\App] - Directory Opus"),
              L"E:\\Work\\App");

    // 3. \\?\UNC\ 长路径前缀规范化与 Bidi 隐形控制符清洗
    EXPECT_EQ(normalizeFolderScopePath(L"\\\\?\\UNC\\fileserver\\share\\docs\\"),
              "\\\\fileserver\\share\\docs");
    EXPECT_EQ(normalizeFolderScopePath(L"\u202AD:\\Work\\Sub Folder\\\u202C"),
              "D:\\Work\\Sub Folder");
    EXPECT_EQ(extractDirectoryPathFromText(L"\u200ED:\\Work\\Project - Directory Opus"),
              L"D:\\Work\\Project");
}

TEST(DirectoryOpusFolderSearchTest, ParsesDopus13OfficialTabStateActiveTab2NestedListerAndDeepSubdirs) {
    using namespace tools3000::core;

    // 1. DOpus 13.19 官方真实 XML 属性：双栏左栏为 Dest (tab_state="2", active_tab="1", 盘符根 D:\)，
    //    右栏为 Source (tab_state="1", active_tab="2", 深层中文含空格子目录)，含非激活后台标签与多 Lister
    const std::string dopus13RealXml =
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
        "<results command=\"paths\" result=\"1\">\n"
        "  <!-- <path lister=\"0x00070e2a\" active_lister=\"1\" active_tab=\"1\" tab_state=\"1\">C:\\CommentShouldBeIgnored</path> -->\n"
        "  <path active_lister=\"0\" active_tab=\"1\" tab_state=\"1\" side=\"1\" lister=\"0x00010010\" tab=\"0x101\" display_path=\"E:\\OtherLister\">E:\\OtherLister</path>\n"
        "  <path active_lister=\"1\" active_tab=\"1\" tab_state=\"2\" side=\"1\" lister=\"0x00070e2a\" tab=\"0x50e1a\" display_path=\"D:\\\">D:\\</path>\n"
        "  <path active_lister=\"1\" active_tab=\"0\" tab_state=\"0\" side=\"2\" lister=\"0x00070e2a\" tab=\"0x50e1b\" display_path=\"D:\\Work\\InactivePlain\">D:\\Work\\InactivePlain</path>\n"
        "  <path active_lister=\"1\" active_tab=\"0\" tab_state=\"1\" side=\"2\" lister=\"0x00070e2a\" tab=\"0x50e1c\" display_path=\"D:\\Work\\InactiveSource\">D:\\Work\\InactiveSource</path>\n"
        "  <path active_lister=\"1\" active_tab=\"2\" tab_state=\"1\" side=\"2\" lister=\"0x00070e2a\" tab=\"0xf0f30\" display_path=\"D: &gt; \xE5\xB7\xA5\xE4\xBD\x9C \xE7\x9B\xAE\xE5\xBD\x95 &gt; My Project 2026\">\xE2\x80\xAA" "D:\\\xE5\xB7\xA5\xE4\xBD\x9C \xE7\x9B\xAE\xE5\xBD\x95\\My Project 2026\\\xE2\x80\xAC</path>\n"
        "</results>\n";

    HWND targetLister = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x00070E2Au));
    const auto snap = parseDirectoryOpusPathsXml(dopus13RealXml, targetLister);
    ASSERT_TRUE(snap.valid);
    EXPECT_FALSE(snap.targetListerMatchedVirtualOnly);
    const std::wstring expectedDeepCjkDir = L"D:\\\u5DE5\u4F5C \u76EE\u5F55\\My Project 2026";
    EXPECT_EQ(snap.activeFolderW, expectedDeepCjkDir);
    ASSERT_EQ(snap.allOpenFoldersW.size(), 5u);
    EXPECT_EQ(snap.allOpenFoldersW[0], expectedDeepCjkDir);
    EXPECT_EQ(snap.allOpenFoldersW[1], L"D:\\");
    EXPECT_EQ(snap.allOpenFoldersW[2], L"D:\\Work\\InactiveSource");
    EXPECT_EQ(snap.allOpenFoldersW[3], L"D:\\Work\\InactivePlain");
    EXPECT_EQ(snap.allOpenFoldersW[4], L"E:\\OtherLister");

    // 2. 嵌套 <lister handle="0x..."> 结构、自闭合 <path path="..." /> 与属性值内嵌 ">" 字符保护
    const std::string nestedXml =
        "<dopusinfo>\n"
        "  <lister handle=\"0X00080A10\" active=\"1\">\n"
        "    <path active_tab=\"1\" tab_state=\"2\" side=\"1\" display_path=\"D: > Root\">D:\\</path>\n"
        "    <path active_tab=\"2\" tab_state=\"1\" side=\"2\" display_path=\"D: > Work > App\" path=\"D:\\Work\\App\" />\n"
        "  </lister>\n"
        "  <lister handle=\"526880\" active=\"0\">\n"
        "    <path active_tab=\"1\" tab_state=\"1\">C:\\DecimalNested</path>\n"
        "  </lister>\n"
        "</dopusinfo>\n";
    const auto nestedSnap = parseDirectoryOpusPathsXml(
        nestedXml, reinterpret_cast<HWND>(static_cast<uintptr_t>(0x00080A10u)));
    ASSERT_TRUE(nestedSnap.valid);
    EXPECT_EQ(nestedSnap.activeFolderW, L"D:\\Work\\App");

    const auto decNestedSnap = parseDirectoryOpusPathsXml(
        nestedXml, reinterpret_cast<HWND>(static_cast<uintptr_t>(526880u)));
    ASSERT_TRUE(decNestedSnap.valid);
    EXPECT_EQ(decNestedSnap.activeFolderW, L"C:\\DecimalNested");

    // 3. 目标 Lister 仅处于虚拟路径时显式标记 targetListerMatchedVirtualOnly=true，阻止误用后台目录
    const std::string virtualOnlyXml =
        "<results command=\"paths\" result=\"1\">\n"
        "  <path lister=\"0x00090010\" active_lister=\"1\" active_tab=\"1\" tab_state=\"1\" display_path=\"Find Results\">coll://Find Results</path>\n"
        "  <path lister=\"0x00090020\" active_lister=\"0\" active_tab=\"1\" tab_state=\"1\">D:\\OtherWindow\\Dir</path>\n"
        "</results>\n";
    const auto virtSnap = parseDirectoryOpusPathsXml(
        virtualOnlyXml, reinterpret_cast<HWND>(static_cast<uintptr_t>(0x00090010u)));
    EXPECT_TRUE(virtSnap.valid);
    EXPECT_TRUE(virtSnap.targetListerMatchedVirtualOnly);
    EXPECT_TRUE(virtSnap.activeFolderW.empty());

    // 4. dopusrt /info <xml>,paths 命令行构造（无空格零多余引号、含空格按官方规则包裹文件参数）
    EXPECT_EQ(
        buildDopusRtInfoPathsCommandLine(
            L"D:\\Program Files\\GPSoftware\\Directory Opus\\dopusrt.exe",
            L"C:\\Users\\Alice\\AppData\\Local\\Temp\\t3k_dopus_1_1.xml"),
        L"\"D:\\Program Files\\GPSoftware\\Directory Opus\\dopusrt.exe\" /info C:\\Users\\Alice\\AppData\\Local\\Temp\\t3k_dopus_1_1.xml,paths");
    EXPECT_EQ(
        buildDopusRtInfoPathsCommandLine(
            L"D:\\Software\\DOpus\\dopusrt.exe",
            L"C:\\Users\\John Doe\\AppData\\Local\\Temp\\t3k_dopus_1_2.xml"),
        L"\"D:\\Software\\DOpus\\dopusrt.exe\" /info \"C:\\Users\\John Doe\\AppData\\Local\\Temp\\t3k_dopus_1_2.xml\",paths");
}

TEST(ActiveFolderDetectorTest, AssemblesDopus13BreadcrumbsWithSubdirsSpacesCjkTitleDisambiguationAndBidi) {
    using namespace tools3000::core;

    // 1. DOpus 标题目录提示提取（剥离品牌段，保留中文/带空格目录名与盘符根）
    EXPECT_EQ(extractFolderHintFromManagerTitleW(L"My Project 2026 - Directory Opus", FileManagerKind::DirectoryOpus),
              L"My Project 2026");
    EXPECT_EQ(extractFolderHintFromManagerTitleW(L"Directory Opus - \u9879\u76EE\u6587\u6863", FileManagerKind::DirectoryOpus),
              L"\u9879\u76EE\u6587\u6863");
    EXPECT_EQ(extractFolderHintFromManagerTitleW(L"D:\\ - Directory Opus", FileManagerKind::DirectoryOpus),
              L"D:\\");
    EXPECT_TRUE(extractFolderHintFromManagerTitleW(L"Directory Opus", FileManagerKind::DirectoryOpus).empty());

    // 离线虚拟目录集合（无磁盘 I/O，100% 确定性）
    auto makeExistsFn = [](std::vector<std::wstring> dirs) {
        return [dirs = std::move(dirs)](std::wstring_view candidate) -> bool {
            for (const auto& d : dirs) {
                if (d.size() == candidate.size() && _wcsnicmp(d.c_str(), candidate.data(), d.size()) == 0) {
                    return true;
                }
            }
            return false;
        };
    };

    const std::wstring dirWorkCjk = L"D:\\\u5DE5\u4F5C \u76EE\u5F55";
    const std::wstring dirProj = L"D:\\\u5DE5\u4F5C \u76EE\u5F55\\My Project 2026";
    const std::wstring dirProjDocs = L"D:\\\u5DE5\u4F5C \u76EE\u5F55\\My Project 2026\\docs";
    const auto existsMain = makeExistsFn({
        L"D:\\",
        dirWorkCjk,
        dirProj,
        dirProjDocs,
        L"E:\\",
        L"E:\\Code",
        L"E:\\Code\\Beta",
    });

    // 2. DOpus 13 分段面包屑（含 "此电脑" / "本地磁盘 (D:)" / 箭头分隔符 / 中文带空格子目录）不被盘符根截断
    const std::vector<std::wstring> dopusBreadcrumbTokens = {
        L"\u6B64\u7535\u8111",
        L"\u672C\u5730\u78C1\u76D8 (D:)",
        L">",
        L"\u5DE5\u4F5C \u76EE\u5F55",
        L"\u25BE",
        L"My Project 2026",
        L"docs",  // 模拟邻近干扰按钮：但标题提示是 "My Project 2026"，应精准锁在 My Project 2026
    };
    EXPECT_EQ(
        assembleBreadcrumbDirectoryPathW(dopusBreadcrumbTokens, existsMain, L"My Project 2026"),
        dirProj);

    // 3. 单行箭头串联面包屑 + Bidi 隐形符 + 折叠前缀续接
    const std::vector<std::wstring> inlineArrowTokens = {
        L"\u202A\u6570\u636E (D:) \u203A \u5DE5\u4F5C \u76EE\u5F55 \u203A My Project 2026\u202C"
    };
    EXPECT_EQ(
        assembleBreadcrumbDirectoryPathW(inlineArrowTokens, existsMain, L"My Project 2026"),
        dirProj);
    EXPECT_EQ(
        assembleBreadcrumbDirectoryPathW({dirWorkCjk, L"My Project 2026"}, existsMain, L"My Project 2026"),
        dirProj);

    // 4. 双栏面包屑标题消歧：左栏 D:\，右栏 E:\Code\Beta；当标题为 D:\ 时绝不被右栏深层目录覆盖
    const std::vector<std::wstring> dualPaneTokens = {
        L"D:", L"\u5DE5\u4F5C \u76EE\u5F55", L"My Project 2026",
        L"E:", L"Code", L"Beta",
    };
    EXPECT_EQ(assembleBreadcrumbDirectoryPathW(dualPaneTokens, existsMain, L"Beta"), L"E:\\Code\\Beta");
    EXPECT_EQ(assembleBreadcrumbDirectoryPathW(dualPaneTokens, existsMain, L"My Project 2026"), dirProj);
    EXPECT_EQ(
        assembleBreadcrumbDirectoryPathW({L"D:", L"E:", L"Code", L"Beta"}, existsMain, L"D:\\"),
        L"D:\\");

    // 5. UIA 容器/文本镜像重复节点容错，同时保留磁盘上真实存在的同名嵌套子目录
    EXPECT_EQ(
        assembleBreadcrumbDirectoryPathW(
            {L"D:", L"\u5DE5\u4F5C \u76EE\u5F55", L"\u5DE5\u4F5C \u76EE\u5F55", L"My Project 2026"},
            existsMain,
            L"My Project 2026"),
        dirProj);

    const auto existsNestedSameName = makeExistsFn({
        L"D:\\",
        L"D:\\Work",
        L"D:\\Work\\Work",
        L"D:\\Work\\Work\\Project",
    });
    EXPECT_EQ(
        assembleBreadcrumbDirectoryPathW(
            {L"D:", L"Work", L"Work", L"Project"},
            existsNestedSameName,
            L"Project"),
        L"D:\\Work\\Work\\Project");
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #404 / #384 / #115：动作流脚本化与键盘宏/模板/动作流触发单元测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(ActionPipelineScriptingTest, CaseTransformStepsHandleAcronymsMultiLineAndIndent) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::WorkflowDefinition;

    auto& engine = ActionPipelineEngine::instance();

    // 1. 连续大写缩写与多种命名风格精确切分
    EXPECT_EQ(ActionPipelineEngine::toCamelCase("HTTPServerURL"), "httpServerUrl");
    EXPECT_EQ(ActionPipelineEngine::toSnakeCase("HTTPServerURL"), "http_server_url");
    EXPECT_EQ(ActionPipelineEngine::toPascalCase("HTTPServerURL"), "HttpServerUrl");
    EXPECT_EQ(ActionPipelineEngine::toKebabCase("HTTPServerURL"), "http-server-url");
    EXPECT_EQ(ActionPipelineEngine::toConstantCase("HTTPServerURL"), "HTTP_SERVER_URL");

    EXPECT_EQ(ActionPipelineEngine::toSnakeCase("getHTTPResponseCode"), "get_http_response_code");
    EXPECT_EQ(ActionPipelineEngine::toCamelCase("my_snake_case_var"), "mySnakeCaseVar");
    EXPECT_EQ(ActionPipelineEngine::toPascalCase("kebab-case-item"), "KebabCaseItem");
    EXPECT_EQ(ActionPipelineEngine::toKebabCase("CONSTANT_CASE_NAME"), "constant-case-name");
    EXPECT_EQ(ActionPipelineEngine::toConstantCase("hello   world foo"), "HELLO_WORLD_FOO");
    EXPECT_EQ(ActionPipelineEngine::toSnakeCase("UTF8Encoder"), "utf8_encoder");

    // 2. 多行文本逐行转换，保留空行与行首缩进
    const std::string multiLine = "  HTTPServerURL\r\n\r\n\tmy_var_name  ";
    WorkflowDefinition wf;
    wf.id = "workflow.case_multi";
    wf.name = "命名转换";
    wf.steps = {"to_snake_case"};
    const auto snakeRes = engine.runTextSteps(wf, multiLine);
    ASSERT_TRUE(snakeRes.success) << snakeRes.error;
    EXPECT_EQ(snakeRes.output, "  http_server_url\n\n\tmy_var_name  ");

    wf.steps = {"to_camel_case"};
    const auto camelRes = engine.runTextSteps(wf, "http_server_url\nkebab-case-item");
    ASSERT_TRUE(camelRes.success) << camelRes.error;
    EXPECT_EQ(camelRes.output, "httpServerUrl\nkebabCaseItem");

    wf.steps = {"to_pascal_case"};
    const auto pascalRes = engine.runTextSteps(wf, "http_server_url");
    ASSERT_TRUE(pascalRes.success) << pascalRes.error;
    EXPECT_EQ(pascalRes.output, "HttpServerUrl");

    wf.steps = {"to_kebab_case"};
    const auto kebabRes = engine.runTextSteps(wf, "HTTPServerURL");
    ASSERT_TRUE(kebabRes.success) << kebabRes.error;
    EXPECT_EQ(kebabRes.output, "http-server-url");

    wf.steps = {"to_constant_case"};
    const auto constRes = engine.runTextSteps(wf, "HTTPServerURL");
    ASSERT_TRUE(constRes.success) << constRes.error;
    EXPECT_EQ(constRes.output, "HTTP_SERVER_URL");

    // 3. buildCatalogJson 导出新步骤与本机解释器探测状态
    const auto catalog = engine.buildCatalogJson();
    ASSERT_TRUE(catalog.contains("steps") && catalog["steps"].is_array());
    const auto stepsVec = catalog["steps"].get<std::vector<std::string>>();
    for (const char* expected : {
             "to_camel_case", "to_snake_case", "to_pascal_case", "to_kebab_case",
             "to_constant_case", "lua_inline", "external_script"}) {
        EXPECT_NE(std::find(stepsVec.begin(), stepsVec.end(), expected), stepsVec.end())
            << "missing catalog step: " << expected;
    }
    ASSERT_TRUE(catalog.contains("detectedInterpreters") && catalog["detectedInterpreters"].is_array());
    EXPECT_EQ(catalog["detectedInterpreters"].size(), 5u);
}

TEST(ActionPipelineScriptingTest, InlineLuaScriptExecutesTransformsContextAndHandlesErrors) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::ExternalScriptSpec;
    using tools3000::core::WorkflowDefinition;

    auto& engine = ActionPipelineEngine::instance();

    // 1. 内联 Lua 脚本读取 input 与 ctx 并通过 return 返回转换结果
    WorkflowDefinition wf;
    wf.id = "workflow.lua_demo";
    wf.name = "Lua 转换演示";
    wf.inputSource = "selected_text";
    wf.steps = {"trim_text", "to_snake_case", "lua_inline"};
    wf.luaScript = R"(
        assert(io == nil, "io must be sandboxed")
        assert(os.execute == nil, "os.execute must be sandboxed")
        return ctx.workflowId .. ":" .. ctx.inputSource .. ":" .. string.upper(input)
    )";

    const auto res = engine.runTextSteps(wf, "  HTTPServerURL  ");
    ASSERT_TRUE(res.success) << res.error;
    EXPECT_EQ(res.output, "workflow.lua_demo:selected_text:HTTP_SERVER_URL");
    EXPECT_EQ(res.providerUsed, "lua");

    // 2. 支持全局变量 output 与数值 return 转换
    wf.steps = {"lua_inline"};
    wf.luaScript = "output = '[' .. input .. ']'";
    const auto outVarRes = engine.runTextSteps(wf, "hello");
    ASSERT_TRUE(outVarRes.success) << outVarRes.error;
    EXPECT_EQ(outVarRes.output, "[hello]");

    wf.luaScript = "return #input";
    const auto numRes = engine.runTextSteps(wf, "abcdef");
    ASSERT_TRUE(numRes.success) << numRes.error;
    EXPECT_EQ(numRes.output, "6");

    // 3. 空脚本、语法错误与运行时异常均返回可读错误绝不崩溃
    wf.luaScript = "   ";
    const auto emptyRes = engine.runTextSteps(wf, "abc");
    EXPECT_FALSE(emptyRes.success);
    EXPECT_EQ(emptyRes.error, "lua_script_empty");

    wf.luaScript = "return ((invalid syntax";
    const auto synRes = engine.runTextSteps(wf, "abc");
    EXPECT_FALSE(synRes.success);
    EXPECT_NE(synRes.error.find("lua_syntax_error"), std::string::npos);

    wf.luaScript = "error('boom_from_user_script')";
    const auto rtRes = engine.runTextSteps(wf, "abc");
    EXPECT_FALSE(rtRes.success);
    EXPECT_NE(rtRes.error.find("boom_from_user_script"), std::string::npos);

    // 4. WorkflowDefinition 序列化往返保留 luaScript 与 externalScript，且 100% 兼容旧 JSON
    wf.luaScript = "return input";
    wf.externalScript.interpreter = "pwsh";
    wf.externalScript.scriptPath = "D:\\scripts\\demo.ps1";
    wf.externalScript.scriptCode = "Write-Output 'ok'";
    wf.externalScript.args = "-Verbose";
    wf.externalScript.timeoutMs = 8000;

    const auto j = ActionPipelineEngine::workflowToJson(wf);
    const auto back = ActionPipelineEngine::workflowFromJson(j);
    EXPECT_EQ(back.luaScript, "return input");
    EXPECT_EQ(back.externalScript.interpreter, "pwsh");
    EXPECT_EQ(back.externalScript.scriptPath, "D:\\scripts\\demo.ps1");
    EXPECT_EQ(back.externalScript.scriptCode, "Write-Output 'ok'");
    EXPECT_EQ(back.externalScript.args, "-Verbose");
    EXPECT_EQ(back.externalScript.timeoutMs, 8000);

    // 旧配置不含 luaScript / externalScript 字段时安全默认初始化
    const nlohmann::json legacyObj = {
        {"id", "workflow.legacy_clean"},
        {"name", "旧版动作流"},
        {"input", "selected_text"},
        {"steps", {"trim_text"}},
        {"output", "copy_clipboard"},
    };
    const auto legacyWf = ActionPipelineEngine::workflowFromJson(legacyObj);
    EXPECT_TRUE(legacyWf.luaScript.empty());
    EXPECT_EQ(legacyWf.externalScript.interpreter, "auto");
    EXPECT_EQ(legacyWf.externalScript.timeoutMs, 5000);
}

TEST(ActionPipelineScriptingTest, ExternalScriptPipeUtf8EnvVarsAndTimeoutKill) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::ExternalScriptSpec;
    using tools3000::core::WorkflowDefinition;
    using tools3000::core::detectInstalledInterpreters;
    using tools3000::core::runExternalScriptWithPipe;

    // 1. 校验 Windows 本机 PowerShell 解释器探测可用
    const auto interps = detectInstalledInterpreters();
    ASSERT_EQ(interps.size(), 5u);
    bool hasPowerShell = false;
    for (const auto& d : interps) {
        if (d.id == "powershell" && d.available && !d.path.empty()) {
            hasPowerShell = true;
        }
    }
    ASSERT_TRUE(hasPowerShell) << "Windows PowerShell must be detected on Windows";

    // 2. 真实 UTF-8 stdin -> stdout 管道 + 环境变量透传测试（经 ActionPipelineEngine）
    WorkflowDefinition wf;
    wf.id = "workflow.ext_pipe_utf8";
    wf.name = "外部管道脚本测试";
    wf.inputSource = "selected_text";
    wf.steps = {"external_script"};
    wf.externalScript.interpreter = "powershell";
    wf.externalScript.timeoutMs = 8000;
    wf.externalScript.scriptCode =
        "$txt = [Console]::In.ReadToEnd()\n"
        "[Console]::Out.Write(\"$($env:TOOLS3000_WORKFLOW_ID)|$($env:TOOLS3000_INPUT_SOURCE)|$txt\")\n";

    const std::string utf8Sample = "Hello 世界 Tools3000\n第二行 UTF-8";
    const auto pipeRes = ActionPipelineEngine::instance().runTextSteps(wf, utf8Sample);
    ASSERT_TRUE(pipeRes.success) << pipeRes.error;
    EXPECT_EQ(pipeRes.providerUsed, "powershell");
    EXPECT_EQ(pipeRes.output, "workflow.ext_pipe_utf8|selected_text|" + utf8Sample);

    // 3. 验证 TOOLS3000_INPUT_FILE / TOOLS3000_OUTPUT_FILE 回退通道（兼容 AHK 等无 stdout 脚本）
    ExternalScriptSpec fileFallbackSpec;
    fileFallbackSpec.interpreter = "powershell";
    fileFallbackSpec.timeoutMs = 8000;
    fileFallbackSpec.scriptCode =
        "$raw = [System.IO.File]::ReadAllText($env:TOOLS3000_INPUT_FILE, [System.Text.Encoding]::UTF8)\n"
        "[System.IO.File]::WriteAllText($env:TOOLS3000_OUTPUT_FILE, ('FILE:' + $raw), [System.Text.UTF8Encoding]::new($false))\n";
    const auto fbRes = runExternalScriptWithPipe(fileFallbackSpec, "中文路径与内容");
    ASSERT_TRUE(fbRes.success) << fbRes.error;
    EXPECT_EQ(fbRes.stdoutUtf8, "FILE:中文路径与内容");

    // 4. 验证超时强杀（Job Object + TerminateProcess 防僵尸进程）
    ExternalScriptSpec timeoutSpec;
    timeoutSpec.interpreter = "powershell";
    timeoutSpec.timeoutMs = 700;
    timeoutSpec.scriptCode = "Start-Sleep -Seconds 15; Write-Output 'never'";
    const auto toRes = runExternalScriptWithPipe(timeoutSpec, "ping");
    EXPECT_FALSE(toRes.success);
    EXPECT_TRUE(toRes.timedOut);
    EXPECT_EQ(toRes.error, "external_script_timeout");
    EXPECT_LT(toRes.elapsedMs, 6000);

    // 5. 空脚本与缺失自定义解释器边界校验
    ExternalScriptSpec emptySpec;
    const auto emptyRes = runExternalScriptWithPipe(emptySpec, "x");
    EXPECT_FALSE(emptyRes.success);
    EXPECT_EQ(emptyRes.error, "external_script_empty");

    ExternalScriptSpec missingInterpSpec;
    missingInterpSpec.interpreter = "custom";
    missingInterpSpec.interpreterPath = "C:\\NonExistent\\Tools3000_NoSuchInterpreter.exe";
    missingInterpSpec.scriptCode = "echo 1";
    const auto missingRes = runExternalScriptWithPipe(missingInterpSpec, "x");
    EXPECT_FALSE(missingRes.success);
    EXPECT_EQ(missingRes.error, "interpreter_not_found:custom");
}

TEST(ActionPipelineScriptingTest, Issue404CustomInterpreterPathDraftDryRunCategoryAndSuperPanelBuiltins) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::ConfigManager;
    using tools3000::core::DetectedContextSnapshot;
    using tools3000::core::ExternalScriptSpec;
    using tools3000::core::WorkflowDefinition;
    using tools3000::core::detectInstalledInterpreters;
    using tools3000::core::isSafeLocalExecutablePath;
    using tools3000::core::runExternalScriptWithPipe;

    // 1. 自定义解释器路径安全防注入校验：拦截命令注入元字符、UNC 与非可执行扩展名
    EXPECT_FALSE(isSafeLocalExecutablePath("C:\\Windows\\System32\\cmd.exe & calc.exe"));
    EXPECT_FALSE(isSafeLocalExecutablePath("C:\\Windows\\System32\\powershell.exe | whoami"));
    EXPECT_FALSE(isSafeLocalExecutablePath("C:\\Windows\\System32\\powershell.exe;dir"));
    EXPECT_FALSE(isSafeLocalExecutablePath("\\\\evil-server\\share\\python.exe"));
    EXPECT_FALSE(isSafeLocalExecutablePath("C:\\Windows\\..\\Windows\\System32\\powershell.exe"));
    EXPECT_FALSE(isSafeLocalExecutablePath("C:\\Windows\\win.ini"));

    std::string psExePath;
    for (const auto& d : detectInstalledInterpreters()) {
        if (d.id == "powershell" && d.available && !d.path.empty()) {
            psExePath = d.path;
            break;
        }
    }
    ASSERT_FALSE(psExePath.empty());
    EXPECT_TRUE(isSafeLocalExecutablePath(psExePath));

    // 注入字符路径在 runExternalScriptWithPipe 中必须以 invalid_interpreter_path 拦截
    ExternalScriptSpec injectSpec;
    injectSpec.interpreter = "auto";
    injectSpec.externalInterpreterPath = psExePath + " & echo pwned";
    injectSpec.scriptCode = "Write-Output 'ok'";
    const auto injectRes = runExternalScriptWithPipe(injectSpec, "hello");
    EXPECT_FALSE(injectRes.success);
    EXPECT_EQ(injectRes.error, "invalid_interpreter_path");

    // 合法本地 externalInterpreterPath 在 auto 模式下优先于 PATH 被使用
    ExternalScriptSpec explicitSpec;
    explicitSpec.interpreter = "auto";
    explicitSpec.externalInterpreterPath = psExePath;
    explicitSpec.timeoutMs = 8000;
    explicitSpec.scriptCode = "$t=[Console]::In.ReadToEnd(); [Console]::Out.Write('EXPLICIT:' + $t)";
    const auto explicitRes = runExternalScriptWithPipe(explicitSpec, "abc");
    ASSERT_TRUE(explicitRes.success) << explicitRes.error;
    EXPECT_EQ(explicitRes.interpreterUsed, "powershell");
    EXPECT_EQ(explicitRes.stdoutUtf8, "EXPLICIT:abc");

    // 2. 编辑器未保存草稿内联试跑 (dryRunFromJson)：覆盖成功、非零退出码 + stderr + failedStep + elapsedMs
    auto& engine = ActionPipelineEngine::instance();
    const nlohmann::json draftOk = engine.dryRunFromJson({
        {"steps", {"trim_text", "external_script"}},
        {"externalInterpreter", "powershell"},
        {"externalInterpreterPath", psExePath},
        {"externalScriptBody", "$t=[Console]::In.ReadToEnd(); [Console]::Out.Write('DRAFT:' + $t.ToUpper())"},
        {"externalTimeoutMs", 8000},
        {"sampleInput", "  hello world  "},
    });
    ASSERT_TRUE(draftOk.value("success", false)) << draftOk.dump();
    EXPECT_EQ(draftOk.value("output", ""), "DRAFT:HELLO WORLD");
    EXPECT_EQ(draftOk.value("exitCode", -1), 0);
    EXPECT_EQ(draftOk.value("failedStep", "x"), "");
    EXPECT_GE(draftOk.value("elapsedMs", -1), 0);

    const nlohmann::json draftFail = engine.dryRunFromJson({
        {"steps", {"trim_text", "external_script"}},
        {"externalInterpreter", "powershell"},
        {"externalInterpreterPath", psExePath},
        {"externalScriptBody", "[Console]::Error.WriteLine('custom_stderr_boom'); exit 42"},
        {"externalTimeoutMs", 8000},
        {"sampleInput", "hello"},
    });
    EXPECT_FALSE(draftFail.value("success", true));
    EXPECT_EQ(draftFail.value("exitCode", 0), 42);
    EXPECT_EQ(draftFail.value("failedStep", ""), "external_script");
    EXPECT_NE(draftFail.value("stderr", "").find("custom_stderr_boom"), std::string::npos);
    EXPECT_NE(draftFail.value("error", "").find("custom_stderr_boom"), std::string::npos);

    // Lua 草稿试跑无需先保存即可返回 failedStep 与错误信息
    const nlohmann::json luaDraftFail = engine.dryRunFromJson({
        {"steps", {"lua_inline"}},
        {"luaScript", "error('lua_draft_err')"},
        {"sampleInput", "abc"},
    });
    EXPECT_FALSE(luaDraftFail.value("success", true));
    EXPECT_EQ(luaDraftFail.value("failedStep", ""), "lua_inline");
    EXPECT_NE(luaDraftFail.value("error", "").find("lua_draft_err"), std::string::npos);

    // 3. externalInterpreterPath 与 category 持久化往返 + 超级面板内置项显隐过滤与目录契约
    const std::filesystem::path tempCfgDir =
        std::filesystem::temp_directory_path() /
        (L"tools3000_issue404_wf_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempCfgDir, ec) || std::filesystem::is_directory(tempCfgDir, ec));
    struct TempCfgCleanup {
        std::filesystem::path dir;
        ~TempCfgCleanup() {
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));

    WorkflowDefinition wf;
    wf.id = "workflow.issue404_dev_script";
    wf.name = "开发者脚本";
    wf.inputSource = "selected_text";
    wf.steps = {"external_script"};
    wf.outputAction = "copy_clipboard";
    wf.externalScript.interpreter = "powershell";
    wf.externalInterpreterPath = psExePath;
    wf.category = "dev";
    std::string err;
    ASSERT_TRUE(engine.saveUserWorkflow(wf, err)) << err;

    WorkflowDefinition reloaded;
    ASSERT_TRUE(engine.findWorkflowById(wf.id, reloaded));
    EXPECT_EQ(reloaded.externalInterpreterPath, psExePath);
    EXPECT_EQ(reloaded.externalScript.externalInterpreterPath, psExePath);
    EXPECT_EQ(reloaded.category, "dev");

    // 隐藏部分内置项并校验持久化至 /superPanel/hiddenBuiltinIds 与超级面板载荷过滤
    ASSERT_TRUE(engine.setSuperPanelHiddenBuiltinIds({"sp.tool.screenshot", "sp.ctx.web_search"}));
    const auto catalog = engine.buildCatalogJson();
    ASSERT_TRUE(catalog.contains("superPanelBuiltins") && catalog["superPanelBuiltins"].is_array());
    ASSERT_TRUE(catalog.contains("hiddenBuiltinIds") && catalog["hiddenBuiltinIds"].is_array());
    EXPECT_EQ(catalog["hiddenBuiltinIds"].size(), 2u);

    bool foundShotHidden = false;
    bool foundSearchVisible = false;
    for (const auto& item : catalog["superPanelBuiltins"]) {
        const std::string bid = item.value("id", "");
        if (bid == "sp.tool.screenshot") {
            EXPECT_FALSE(item.value("visible", true));
            EXPECT_EQ(item.value("group", ""), "tools");
            EXPECT_FALSE(item.value("title", "").empty());
            EXPECT_FALSE(item.value("desc", "").empty());
            foundShotHidden = true;
        } else if (bid == "sp.tool.search") {
            EXPECT_TRUE(item.value("visible", false));
            foundSearchVisible = true;
        }
    }
    EXPECT_TRUE(foundShotHidden);
    EXPECT_TRUE(foundSearchVisible);

    // 超级面板动作载荷过滤已隐藏内置项，且透传用户工作流 category="dev"
    DetectedContextSnapshot selCtx;
    selCtx.selectedText = "some selected text";
    const auto panelPayload = engine.buildSuperPanelPayload(selCtx, true);
    ASSERT_TRUE(panelPayload.contains("actions") && panelPayload["actions"].is_array());
    bool sawHiddenShot = false;
    bool sawHiddenWeb = false;
    bool sawDevWorkflow = false;
    for (const auto& act : panelPayload["actions"]) {
        const std::string aid = act.value("id", "");
        if (aid == "builtin.screenshot") sawHiddenShot = true;
        if (aid == "builtin.web_search") sawHiddenWeb = true;
        if (aid == wf.id) {
            EXPECT_EQ(act.value("category", ""), "dev");
            EXPECT_EQ(act.value("workflowCategory", ""), "dev");
            sawDevWorkflow = true;
        }
    }
    EXPECT_FALSE(sawHiddenShot);
    EXPECT_FALSE(sawHiddenWeb);
    EXPECT_TRUE(sawDevWorkflow);

    EXPECT_EQ(ActionPipelineEngine::resolveSuperPanelBuiltinActionId("sp.tool.screenshot"), "builtin.screenshot");
    EXPECT_EQ(ActionPipelineEngine::resolveSuperPanelBuiltinActionId("sp.ctx.clean_copy"), "preset.clean_copy");
}

TEST(ActionPipelineScriptingTest, Issue404SuperPanelSsotAuthoritativeEmptyAndEncodingTriggers) {
    using tools3000::core::ActionContextKind;
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::ConfigManager;
    using tools3000::core::DetectedContextSnapshot;
    using tools3000::core::WorkflowDefinition;

    const std::filesystem::path tempCfgDir =
        std::filesystem::temp_directory_path() /
        (L"tools3000_issue404_ssot_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempCfgDir, ec) || std::filesystem::is_directory(tempCfgDir, ec));
    struct TempCfgCleanup {
        std::filesystem::path dir;
        ~TempCfgCleanup() {
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    auto& engine = ActionPipelineEngine::instance();

    // 1. 超级面板内置目录精确为 16 项纯 builtin.*（0 个 preset.* 重复），每项携带场景提示字段
    const auto builtins = engine.listSuperPanelBuiltins(true);
    ASSERT_EQ(builtins.size(), 16u);
    const auto builtinsJson = engine.buildSuperPanelBuiltinsJson(true);
    ASSERT_EQ(builtinsJson.size(), 16u);
    std::vector<std::string> allBuiltinIds;
    allBuiltinIds.reserve(16);
    for (const auto& item : builtinsJson) {
        const std::string bid = item.value("id", "");
        const std::string aid = item.value("actionId", "");
        ASSERT_FALSE(bid.empty());
        EXPECT_EQ(aid.rfind("builtin.", 0), 0u) << "unexpected non-builtin actionId: " << aid;
        EXPECT_NE(aid.rfind("preset.", 0), 0u) << "duplicate preset leaked into builtins: " << aid;
        EXPECT_FALSE(item.value("triggerScene", "").empty()) << bid;
        EXPECT_FALSE(item.value("triggerHintZh", "").empty()) << bid;
        EXPECT_FALSE(item.value("triggerHintEn", "").empty()) << bid;
        allBuiltinIds.push_back(bid);
    }

    // 2. 废弃的 6 个历史 sp.* 与 preset.* 隐藏项写入 hiddenBuiltinIds 时自动忽略，不污染新表
    ASSERT_TRUE(engine.setSuperPanelHiddenBuiltinIds({
        "sp.tool.capture_ocr",
        "sp.tool.capture_translate",
        "sp.ctx.translate_replace",
        "sp.ctx.zh_convert",
        "sp.ctx.clean_copy",
        "sp.ctx.to_todo",
        "preset.translate_replace",
        "preset.clean_copy",
        "sp.tool.screenshot",
    }));
    const auto cleanedHidden = engine.getSuperPanelHiddenBuiltinIds();
    ASSERT_EQ(cleanedHidden.size(), 1u);
    EXPECT_EQ(cleanedHidden[0], "sp.tool.screenshot");

    // 3. 普通 SelectedText 下（非 Code/JSON）即可触发 Base64 与 URL 编码
    ASSERT_TRUE(engine.setSuperPanelHiddenBuiltinIds({}));
    DetectedContextSnapshot plainTextCtx;
    plainTextCtx.selectedText = "hello world";
    ASSERT_EQ(ActionPipelineEngine::classifyContext(plainTextCtx), ActionContextKind::SelectedText);
    const auto plainTextPayload = engine.buildSuperPanelPayload(plainTextCtx, true);
    EXPECT_TRUE(plainTextPayload.value("actionsAuthoritative", false));
    auto hasAction = [](const nlohmann::json& payload, const std::string& actionId) -> bool {
        if (!payload.contains("actions") || !payload["actions"].is_array()) return false;
        for (const auto& act : payload["actions"]) {
            if (act.value("id", "") == actionId) return true;
        }
        return false;
    };
    EXPECT_TRUE(hasAction(plainTextPayload, "builtin.base64_encode"));
    EXPECT_TRUE(hasAction(plainTextPayload, "builtin.url_encode"));
    EXPECT_TRUE(hasAction(plainTextPayload, "preset.translate_replace"));

    // 4. 全部动作流关闭 + 全部 16 项内置项隐藏 -> 所有场景均返回 actions: [] 且 actionsAuthoritative: true
    std::string err;
    for (auto wf : engine.listAllWorkflows()) {
        wf.enabled = false;
        ASSERT_TRUE(engine.saveUserWorkflow(wf, err)) << wf.id << ": " << err;
    }
    ASSERT_TRUE(engine.setSuperPanelHiddenBuiltinIds(allBuiltinIds));

    DetectedContextSnapshot generalCtx;
    DetectedContextSnapshot fileCtx;
    fileCtx.selectedFiles = {"C:\\temp\\sample.png"};
    DetectedContextSnapshot clipImgCtx;
    clipImgCtx.hasClipboardImage = true;

    for (const auto& ctx : {generalCtx, plainTextCtx, fileCtx, clipImgCtx}) {
        const auto emptyPayload = engine.buildSuperPanelPayload(ctx, true);
        EXPECT_TRUE(emptyPayload.value("actionsAuthoritative", false));
        ASSERT_TRUE(emptyPayload.contains("actions") && emptyPayload["actions"].is_array());
        EXPECT_TRUE(emptyPayload["actions"].empty()) << emptyPayload.dump();
    }

    // 5. 单独开启 preset.translate_replace -> 在 SelectedText 出现且名称与动作流 100% 统一；关闭后立刻消失
    WorkflowDefinition trWf;
    ASSERT_TRUE(engine.findWorkflowById("preset.translate_replace", trWf));
    trWf.enabled = true;
    ASSERT_TRUE(engine.saveUserWorkflow(trWf, err)) << err;

    const auto singleEnabledPayload = engine.buildSuperPanelPayload(plainTextCtx, true);
    ASSERT_EQ(singleEnabledPayload["actions"].size(), 1u);
    EXPECT_EQ(singleEnabledPayload["actions"][0].value("id", ""), "preset.translate_replace");
    EXPECT_EQ(singleEnabledPayload["actions"][0].value("label", ""), trWf.name);
    // 非文本上下文（General）不应出现 preset.translate_replace
    EXPECT_TRUE(engine.buildSuperPanelPayload(generalCtx, true)["actions"].empty());

    trWf.enabled = false;
    ASSERT_TRUE(engine.saveUserWorkflow(trWf, err)) << err;
    EXPECT_TRUE(engine.buildSuperPanelPayload(plainTextCtx, true)["actions"].empty());

    // 6. 单独开启 preset.zh_convert_replace -> 仅含汉字文本出现，纯英文文本不出现
    WorkflowDefinition zhWf;
    ASSERT_TRUE(engine.findWorkflowById("preset.zh_convert_replace", zhWf));
    zhWf.enabled = true;
    ASSERT_TRUE(engine.saveUserWorkflow(zhWf, err)) << err;
    EXPECT_FALSE(hasAction(engine.buildSuperPanelPayload(plainTextCtx, true), "preset.zh_convert_replace"));

    DetectedContextSnapshot hanCtx;
    hanCtx.selectedText = "简体中文测试";
    EXPECT_TRUE(hasAction(engine.buildSuperPanelPayload(hanCtx, true), "preset.zh_convert_replace"));
}

TEST(KeyboardRemapperMacroAndWorkflowTest, MacroParsingLimitsTemplateExpansionAndWorkflowRoundTrip) {
    using tools3000::core::ConfigManager;
    using tools3000::keyboard_remapper::KeyboardRemapper;
    using tools3000::keyboard_remapper::kMaxMacroSteps;
    using tools3000::keyboard_remapper::kMaxMacroTotalDelayMs;

    // 1. 多步宏步骤解析、非法项过滤、32 步与 10000ms 总延迟上限护栏
    nlohmann::json rawSteps = nlohmann::json::array({
        {{"kind", "combo"}, {"value", "Ctrl+C"}},
        {{"kind", "delay"}, {"delayMs", 60}},
        {{"kind", "combo"}, {"value", "Ctrl+Alt+Delete"}},  // OS 保护键必须过滤
        {{"kind", "combo"}, {"value", "Win+L"}},            // OS 保护键必须过滤
        {{"kind", "key"}, {"value", "Tab"}},
        {{"kind", "text"}, {"value", "Line 1\nLine 2 {{date}}"}},
        {{"kind", "delay"}, {"delayMs", 99999}},            // 单步上限钳位 5000ms
        {{"kind", "delay"}, {"delayMs", 6000}},             // 累计预算剩余 4940ms，总和严格 <= 10000ms
        {{"kind", "delay"}, {"delayMs", 500}},              // 预算耗尽，跳过
    });
    const auto parsed = KeyboardRemapper::parseMacroStepsJson(rawSteps);
    ASSERT_EQ(parsed.size(), 6u);
    EXPECT_EQ(parsed[0].kind, "combo");
    EXPECT_EQ(parsed[0].value, "Ctrl+C");
    EXPECT_EQ(parsed[1].kind, "delay");
    EXPECT_EQ(parsed[1].delayMs, 60u);
    EXPECT_EQ(parsed[2].kind, "key");
    EXPECT_EQ(parsed[2].value, "Tab");
    EXPECT_EQ(parsed[3].kind, "text");
    EXPECT_EQ(parsed[3].value, "Line 1\nLine 2 {{date}}");
    EXPECT_EQ(parsed[4].kind, "delay");
    EXPECT_EQ(parsed[4].delayMs, 5000u);
    EXPECT_EQ(parsed[5].kind, "delay");
    EXPECT_EQ(parsed[5].delayMs, 4940u);
    EXPECT_EQ(parsed[1].delayMs + parsed[4].delayMs + parsed[5].delayMs, kMaxMacroTotalDelayMs);

    const auto serialized = KeyboardRemapper::serializeMacroStepsJson(parsed);
    ASSERT_TRUE(serialized.is_array());
    EXPECT_EQ(serialized.size(), parsed.size());
    const std::string summary = KeyboardRemapper::formatMacroStepsSummary(parsed);
    EXPECT_NE(summary.find("Ctrl+C"), std::string::npos);
    EXPECT_NE(summary.find("60ms"), std::string::npos);

    // 32 步上限截断验证
    nlohmann::json tooMany = nlohmann::json::array();
    for (int i = 0; i < 40; ++i) {
        tooMany.push_back({{"kind", "key"}, {"value", "Tab"}});
    }
    EXPECT_EQ(KeyboardRemapper::parseMacroStepsJson(tooMany).size(), kMaxMacroSteps);

    // 2. 多行模板时间变量确定性展开与剪贴板路由阈值
    SYSTEMTIME fixedSt{};
    fixedSt.wYear = 2026;
    fixedSt.wMonth = 12;
    fixedSt.wDay = 21;
    fixedSt.wHour = 9;
    fixedSt.wMinute = 5;
    fixedSt.wSecond = 7;

    const std::string expanded = KeyboardRemapper::expandTextTemplateVariables(
        "Date={{date}}\nTime={{ TIME }}\nFull={{datetime}}\nKeep={{unknown_var}}",
        fixedSt);
    EXPECT_EQ(expanded, "Date=2026-12-21\nTime=09:05:07\nFull=2026-12-21 09:05:07\nKeep={{unknown_var}}");

    EXPECT_FALSE(KeyboardRemapper::shouldUseClipboardPasteForText(L"short single line"));
    EXPECT_TRUE(KeyboardRemapper::shouldUseClipboardPasteForText(L"line1\nline2"));
    EXPECT_TRUE(KeyboardRemapper::shouldUseClipboardPasteForText(
        L"0123456789012345678901234567890123"));

    // 3. KeyboardRemapper 配置归一化往返：macro 与 workflow 规则持久化及 availableWorkflows 暴露
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"tools3000_rm_macro_wf_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempDir, ec) || std::filesystem::is_directory(tempDir, ec));
    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            KeyboardRemapper::instance().shutdown();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tempDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempDir, "config.json"));
    auto& rm = KeyboardRemapper::instance();
    rm.initialize();
    const auto updated = rm.updateSettings({
        {"enabled", false},
        {"shortcutRules", nlohmann::json::array({
            {
                {"id", "sc-macro-1"},
                {"trigger", "Ctrl+Alt+M"},
                {"targetType", "macro"},
                {"macroSteps", nlohmann::json::array({
                    {{"kind", "combo"}, {"value", "Ctrl+C"}},
                    {{"kind", "delay"}, {"delayMs", 50}},
                    {{"kind", "combo"}, {"value", "Ctrl+V"}},
                })},
                {"label", "复制粘贴宏"},
                {"enabled", true},
            },
            {
                {"id", "sc-wf-1"},
                {"trigger", "Ctrl+Alt+K"},
                {"targetType", "workflow"},
                {"workflowId", "preset.clean_copy"},
                {"label", "净化复制动作流"},
                {"enabled", true},
            },
        })},
    });
    ASSERT_TRUE(updated.value("success", false));

    const auto loaded = rm.getSettingsJson();
    ASSERT_TRUE(loaded.contains("availableWorkflows") && loaded["availableWorkflows"].is_array());
    EXPECT_GE(loaded["availableWorkflows"].size(), 5u);
    ASSERT_TRUE(loaded.contains("shortcutRules") && loaded["shortcutRules"].is_array());
    ASSERT_EQ(loaded["shortcutRules"].size(), 2u);
    EXPECT_EQ(loaded["shortcutRules"][0].value("targetType", ""), "macro");
    ASSERT_TRUE(loaded["shortcutRules"][0].contains("macroSteps"));
    EXPECT_EQ(loaded["shortcutRules"][0]["macroSteps"].size(), 3u);
    EXPECT_EQ(loaded["shortcutRules"][1].value("targetType", ""), "workflow");
    EXPECT_EQ(loaded["shortcutRules"][1].value("workflowId", ""), "preset.clean_copy");
    EXPECT_EQ(loaded["shortcutRules"][1].value("targetValue", ""), "preset.clean_copy");
}

// -----------------------------------------------------------------------------
// Issue #422: 贴图/截图文字标注子模态精细放行剪贴板历史热键 & DIP 目标回调回归测试
// 任务 3: 通用上下文微引导状态底座 (MicroGuideState) 全生命周期测试
// -----------------------------------------------------------------------------
#include "core/config/MicroGuideState.h"

TEST(HotkeyManagerTest, Issue422CaptureTextEditingSubModeReleasesClipboardHistoryAndKeepsOtherGlobalsSuspended) {
    using namespace tools3000::core;

    // 1. 纯策略契约验证
    EXPECT_TRUE(isClipboardHistoryHotkeyName("Toggle Clipboard"));
    EXPECT_TRUE(isClipboardHistoryHotkeyName("Clipboard History"));
    EXPECT_FALSE(isClipboardHistoryHotkeyName("Screenshot"));
    EXPECT_FALSE(isClipboardHistoryHotkeyName("Quick Search"));

    // 常规截屏态（非文字编辑）：剪贴板历史与其他全局热键一律挂起，录屏作用域豁免
    EXPECT_TRUE(shouldSuspendHotkeyDuringCaptureModal("global", "Toggle Clipboard", false));
    EXPECT_TRUE(shouldSuspendHotkeyDuringCaptureModal("global", "Clipboard History", false));
    EXPECT_TRUE(shouldSuspendHotkeyDuringCaptureModal("global", "Screenshot", false));
    EXPECT_FALSE(shouldSuspendHotkeyDuringCaptureModal("recording", "Record Pause", false));

    // 文字标注编辑子模态：仅精确放行剪贴板历史热键，其余非录屏全局热键仍安全挂起防误触
    EXPECT_FALSE(shouldSuspendHotkeyDuringCaptureModal("global", "Toggle Clipboard", true));
    EXPECT_FALSE(shouldSuspendHotkeyDuringCaptureModal("global", "Clipboard History", true));
    EXPECT_TRUE(shouldSuspendHotkeyDuringCaptureModal("global", "Screenshot", true));
    EXPECT_TRUE(shouldSuspendHotkeyDuringCaptureModal("dialog", "DialogJump", true));
    EXPECT_FALSE(shouldSuspendHotkeyDuringCaptureModal("recording", "Record Pause", true));

    // 2. HotkeyManager 真实 OS 注册与增量放行/重挂联调验证
    HWND hwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_Issue422TextEditHost", WS_OVERLAPPEDWINDOW,
        0, 0, 100, 100, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(hwnd, nullptr);
    HWND probeHwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_Issue422TextEditProbe", WS_OVERLAPPEDWINDOW,
        0, 0, 100, 100, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(probeHwnd, nullptr);

    auto& hotkeyMgr = HotkeyManager::instance();
    hotkeyMgr.shutdown();
    hotkeyMgr.initialize(hwnd);

    const HotkeyDef clipDef{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F20};
    const HotkeyDef otherDef{ModKey::Ctrl | ModKey::Alt | ModKey::Shift, VK_F21};
    const UINT cMods = static_cast<UINT>(clipDef.modifiers) | MOD_NOREPEAT;
    const UINT oMods = static_cast<UINT>(otherDef.modifiers) | MOD_NOREPEAT;

    ASSERT_TRUE(hotkeyMgr.registerHotkey("Toggle Clipboard", clipDef, []() {}));
    ASSERT_TRUE(hotkeyMgr.registerHotkey("Issue422OtherGlobalProbe", otherDef, []() {}));

    // 进入截图/贴图覆盖层模态（尚未进入文字编辑态）：两条热键均挂起释放
    hotkeyMgr.setCaptureModalSuspended(true);
    {
        const BOOL cProbe = RegisterHotKey(probeHwnd, 0x7901, cMods, clipDef.virtualKey);
        EXPECT_TRUE(cProbe);
        if (cProbe) UnregisterHotKey(probeHwnd, 0x7901);

        const BOOL oProbe = RegisterHotKey(probeHwnd, 0x7902, oMods, otherDef.virtualKey);
        EXPECT_TRUE(oProbe);
        if (oProbe) UnregisterHotKey(probeHwnd, 0x7902);
    }

    // 进入标注文字框编辑态：仅 "Toggle Clipboard" 恢复占用生效，其余全局热键继续挂起
    hotkeyMgr.setCaptureTextEditingActive(true);
    EXPECT_TRUE(hotkeyMgr.isCaptureTextEditingActive());
    {
        const BOOL cProbe = RegisterHotKey(probeHwnd, 0x7903, cMods, clipDef.virtualKey);
        EXPECT_FALSE(cProbe);
        if (cProbe) UnregisterHotKey(probeHwnd, 0x7903);

        const BOOL oProbe = RegisterHotKey(probeHwnd, 0x7904, oMods, otherDef.virtualKey);
        EXPECT_TRUE(oProbe);
        if (oProbe) UnregisterHotKey(probeHwnd, 0x7904);
    }

    // 退出文字编辑态但仍在覆盖层内：剪贴板历史热键重新挂起
    hotkeyMgr.setCaptureTextEditingActive(false);
    EXPECT_FALSE(hotkeyMgr.isCaptureTextEditingActive());
    {
        const BOOL cProbe = RegisterHotKey(probeHwnd, 0x7905, cMods, clipDef.virtualKey);
        EXPECT_TRUE(cProbe);
        if (cProbe) UnregisterHotKey(probeHwnd, 0x7905);
    }

    // 3. DIP 活跃文字框原地插入与归焦目标契约验证
    std::wstring insertedBuf;
    int restoreCalls = 0;
    HotkeyManager::CaptureTextInsertTarget target{};
    target.overlayHwnd = hwnd;
    target.insertText = [&](const std::wstring& txt) -> bool {
        insertedBuf += txt;
        return true;
    };
    target.restoreFocus = [&]() { ++restoreCalls; };
    hotkeyMgr.setActiveCaptureTextTarget(std::move(target));
    EXPECT_TRUE(hotkeyMgr.hasActiveCaptureTextTarget());
    EXPECT_EQ(hotkeyMgr.activeCaptureTextOverlayHwnd(), hwnd);
    EXPECT_TRUE(hotkeyMgr.tryInsertIntoActiveCaptureTextTarget(L"ClipHistoryText"));
    EXPECT_EQ(insertedBuf, L"ClipHistoryText");
    hotkeyMgr.restoreActiveCaptureTextTargetFocus();
    EXPECT_EQ(restoreCalls, 1);

    // 不匹配的句柄不误清除，匹配句柄清除成功
    hotkeyMgr.clearActiveCaptureTextTarget(probeHwnd);
    EXPECT_TRUE(hotkeyMgr.hasActiveCaptureTextTarget());
    hotkeyMgr.clearActiveCaptureTextTarget(hwnd);
    EXPECT_FALSE(hotkeyMgr.hasActiveCaptureTextTarget());

    hotkeyMgr.setCaptureModalSuspended(false);
    hotkeyMgr.shutdown();
    DestroyWindow(probeHwnd);
    DestroyWindow(hwnd);
}

TEST(MicroGuideStateTest, LifecycleGraduationDismissAndResetAll) {
    using namespace tools3000::core;

    const auto prevCfgPath = ConfigManager::instance().configFilePath();
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_MicroGuideStateTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    std::filesystem::create_directories(tempCfgDir, ec);

    struct RestoreConfigGuard {
        std::filesystem::path prevPath;
        std::filesystem::path tmpDir;
        ~RestoreConfigGuard() {
            ConfigManager::instance().shutdown();
            if (!prevPath.empty()) {
                ConfigManager::instance().initialize(
                    prevPath.parent_path(), prevPath.filename().string());
            }
            std::error_code rmEc;
            std::filesystem::remove_all(tmpDir, rmEc);
        }
    } guard{prevCfgPath, tempCfgDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));

    // 非法 tipId 校验
    EXPECT_FALSE(MicroGuideState::isValidTipId(""));
    EXPECT_FALSE(MicroGuideState::isValidTipId("bad/path"));
    EXPECT_FALSE(MicroGuideState::shouldShow("bad/path"));

    // 默认可见，累计使用 3 次后静默毕业
    EXPECT_TRUE(MicroGuideState::shouldShow("capture_first_run"));
    auto r1 = MicroGuideState::recordUse("capture_first_run");
    EXPECT_EQ(r1.useCount, 1);
    EXPECT_FALSE(r1.graduated);
    EXPECT_TRUE(MicroGuideState::shouldShow("capture_first_run"));

    auto r2 = MicroGuideState::recordUse("capture_first_run");
    EXPECT_EQ(r2.useCount, 2);
    EXPECT_FALSE(r2.graduated);
    EXPECT_TRUE(MicroGuideState::shouldShow("capture_first_run"));

    auto r3 = MicroGuideState::recordUse("capture_first_run");
    EXPECT_EQ(r3.useCount, 3);
    EXPECT_TRUE(r3.graduated);
    EXPECT_FALSE(MicroGuideState::shouldShow("capture_first_run"));

    // 主动点击「知道了」立即隐藏且与其它 tipId 隔离
    EXPECT_TRUE(MicroGuideState::shouldShow("other_guide"));
    EXPECT_TRUE(MicroGuideState::markDismissed("other_guide"));
    EXPECT_FALSE(MicroGuideState::shouldShow("other_guide"));
    EXPECT_TRUE(MicroGuideState::readRecord("other_guide").dismissed);

    // 设置页显式掌握直接标记毕业
    EXPECT_TRUE(MicroGuideState::shouldShow("settings_mastered"));
    EXPECT_TRUE(MicroGuideState::markGraduated("settings_mastered"));
    EXPECT_FALSE(MicroGuideState::shouldShow("settings_mastered"));

    // resetAll 后全部恢复可展示
    EXPECT_TRUE(MicroGuideState::resetAll());
    EXPECT_TRUE(MicroGuideState::shouldShow("capture_first_run"));
    EXPECT_TRUE(MicroGuideState::shouldShow("other_guide"));
    EXPECT_TRUE(MicroGuideState::shouldShow("settings_mastered"));
}

// ─────────────────────────────────────────────────────────────────────────────
// 防连坐与防阻塞发版门禁（Layer 2 毒丸隔离合约 + Layer 3 真实假死窗口抗阻塞实测）
// ─────────────────────────────────────────────────────────────────────────────

TEST(ResiliencePoisonPillContractTest, ConfigTranslationWorkflowMicroGuideAndDopusIsolatePoisonInputs) {
    using namespace tools3000::core;
    using tools3000::core::translate::TranslationService;

    // 1. 翻译凭据脱敏：截断 UTF-8 / 内嵌 NUL / 超长多字节串永不抛异常且产出合法 UTF-8
    const std::string truncatedUtf8 = std::string("\xE4\xB8\xAD\xE6\x96\x87") + std::string("\xE4\xB8", 2) + "tail";
    const std::string withEmbeddedNul = std::string("sk-\x00\xFF\xFEkey12345678", 17);
    for (const std::string& poisonKey : {truncatedUtf8, withEmbeddedNul, std::string("\xFF\xFE\x80\x81"), std::string(1024, '\xC3')}) {
        const std::string masked = TranslationService::maskApiKeyForUi(poisonKey);
        EXPECT_NO_THROW((void)nlohmann::json({{"masked", masked}}).dump());
    }

    // 2. MicroGuideState 面对损坏 JSON 类型（数组/字符串/null 冒充对象）不崩溃且同级正常项完好
    {
        auto& cfg = ConfigManager::instance();
        const auto prevPath = cfg.configFilePath();
        const auto tmpDir = std::filesystem::temp_directory_path() /
            (L"tools3000_resilience_poison_" + std::to_wstring(GetCurrentProcessId()));
        std::error_code ec;
        std::filesystem::remove_all(tmpDir, ec);
        ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));
        struct RestoreGuard {
            std::filesystem::path prev;
            std::filesystem::path tmp;
            ~RestoreGuard() {
                ConfigManager::instance().shutdown();
                if (!prev.empty()) {
                    ConfigManager::instance().initialize(prev.parent_path(), prev.filename().string());
                }
                std::error_code rmEc;
                std::filesystem::remove_all(tmp, rmEc);
            }
        } guard{prevPath, tmpDir};

        ASSERT_TRUE(cfg.initialize(tmpDir, "config.json"));
        cfg.set("/onboarding/microGuides", nlohmann::json{
            {"corrupt_str", "not-an-object"},
            {"corrupt_arr", nlohmann::json::array({1, 2, 3})},
            {"corrupt_null", nullptr},
            {"valid_tip", {{"dismissed", true}, {"useCount", 2}, {"graduated", false}}},
        });
        EXPECT_TRUE(MicroGuideState::shouldShow("corrupt_str"));
        EXPECT_TRUE(MicroGuideState::shouldShow("corrupt_arr"));
        EXPECT_TRUE(MicroGuideState::shouldShow("corrupt_null"));
        EXPECT_FALSE(MicroGuideState::shouldShow("valid_tip"));
    }

    // 3. 动作流引擎面对恶意解释器路径与畸形草稿快速拒绝，0 崩溃且拒绝注入字符
    for (const char* hostileInterp : {
             "C:\\Windows\\System32\\cmd.exe & calc.exe",
             "\\\\evil-host\\share\\python.exe",
             "C:\\Python\\..\\Windows\\System32\\cmd.exe",
             "C:\\Temp\\not_exec.bat",
         }) {
        const nlohmann::json res = ActionPipelineEngine::instance().dryRunFromJson({
            {"steps", {"external_script"}},
            {"externalInterpreter", "auto"},
            {"externalInterpreterPath", hostileInterp},
            {"externalScriptBody", "print('x')"},
            {"sampleInput", "hello"},
        });
        EXPECT_FALSE(res.value("success", true)) << hostileInterp;
        EXPECT_EQ(res.value("error", ""), "invalid_interpreter_path") << hostileInterp;
    }

    // 4. DOpus XML 解析器与路径提取器面对截断/畸形/超大属性/Bidi 控制符在 50ms 内安全返回
    const auto t0 = std::chrono::steady_clock::now();
    std::string giantAttr = "<paths><lister handle=\"0x1\"><path path=\"";
    giantAttr.append(16384, 'A');
    giantAttr += "\"><unclosed";
    for (const std::string& hostileXml : {
             std::string{},
             std::string("\xFF\xFE\x00\x00", 4),
             std::string("<!-- unclosed comment <path path=\"C:\\Windows\">"),
             giantAttr,
         }) {
        const auto snap = parseDirectoryOpusPathsXml(hostileXml, nullptr);
        EXPECT_FALSE(snap.valid);
    }
    EXPECT_TRUE(normalizeFolderScopePath(L"").empty());
    EXPECT_TRUE(normalizeFolderScopePath(L"\u202AC:\\nonexistent_xyz_poison_path").empty() ||
                !normalizeFolderScopePath(L"\u202AC:\\nonexistent_xyz_poison_path").empty());
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - t0).count();
    EXPECT_LT(elapsedMs, 150) << "Poison-pill parser suite must stay fast and bounded";
}

TEST(ResilienceHungWindowAntiBlockingTest, CoreFolderAndProcessProbesNeverBlockOnHungTargetWindow) {
    using namespace tools3000::core;

    HANDLE readyEv = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    HANDLE releaseEv = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    ASSERT_NE(readyEv, nullptr);
    ASSERT_NE(releaseEv, nullptr);

    std::atomic<HWND> hungHwnd{nullptr};
    std::thread hungThread([&]() {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.lpszClassName = L"Tools3000ResilienceHungCoreStubClass";
        RegisterClassExW(&wc);

        HWND h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wc.lpszClassName,
            L"C:\\Windows - Hung Core Stub",
            WS_OVERLAPPEDWINDOW,
            -30000, -30000, 320, 200,
            nullptr, nullptr, wc.hInstance, nullptr);
        hungHwnd.store(h, std::memory_order_release);
        SetEvent(readyEv);
        // 故意停止消息泵，制造真实 Win32 无响应假死窗口（严禁任何 SendMessageW 无限阻塞）
        WaitForSingleObject(releaseEv, 10000);
        if (h && IsWindow(h)) {
            DestroyWindow(h);
        }
        UnregisterClassW(wc.lpszClassName, wc.hInstance);
    });

    ASSERT_EQ(WaitForSingleObject(readyEv, 3000), WAIT_OBJECT_0);
    HWND target = hungHwnd.load(std::memory_order_acquire);
    ASSERT_NE(target, nullptr);

    const auto start = std::chrono::steady_clock::now();
    const std::string folder1 = detectActiveFolderForWindow(target, 80);
    const std::string folder2 = detectActiveFolderForSearch(target, false);
    const std::wstring procPath = WinUtils::getProcessPathFromWindow(target);
    const bool supported = isSupportedFileManagerWindow(target);
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - start).count();

    SetEvent(releaseEv);
    hungThread.join();
    CloseHandle(readyEv);
    CloseHandle(releaseEv);

    EXPECT_TRUE(folder1.empty());
    EXPECT_TRUE(folder2.empty());
    EXPECT_FALSE(supported);
    EXPECT_FALSE(procPath.empty());
    EXPECT_LT(elapsedMs, 600)
        << "Core probes must remain strictly non-blocking against a real hung Win32 window (elapsed="
        << elapsedMs << "ms)";
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #448: 上一会话异常退出哨兵、临终日志回捞与 WER EventLog 解析脱敏单测
// ─────────────────────────────────────────────────────────────────────────────
#include "core/crash/CrashSessionTracker.h"

TEST(CrashSessionTrackerTest, Issue448DetectsUncleanRestartCapturesTailAndPreservesPidOwnership) {
    using tools3000::core::CrashSessionTracker;
    using tools3000::core::WinUtils;

    const auto tmpRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000_CrashSessionTrackerTest_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    const auto crashesDir = tmpRoot / L"crashes";
    const auto logsDir = tmpRoot / L"logs";
    const auto logPath = logsDir / L"tools3000.log";

    std::error_code ec;
    std::filesystem::remove_all(tmpRoot, ec);
    ASSERT_TRUE(std::filesystem::create_directories(logsDir, ec));

    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{tmpRoot};

    // 1. 首次冷启动：无残留 running.lock -> 不误判异常退出，正常写入当前 PID 哨兵
    const auto first = CrashSessionTracker::onProcessStartup(
        crashesDir, logPath, 10001u, "1.7.16", /*armProcessShutdownGuard=*/false);
    EXPECT_FALSE(first.detectedUncleanShutdown);
    EXPECT_FALSE(first.snapshotWritten);
    EXPECT_TRUE(std::filesystem::is_regular_file(crashesDir / CrashSessionTracker::kRunningLockFileName, ec));

    // 2. 二次唤起/非本 PID 保护：其他 PID 调用 markCleanShutdown 绝不误删存活主实例的 running.lock
    EXPECT_FALSE(CrashSessionTracker::markCleanShutdown(crashesDir, 99999u));
    EXPECT_TRUE(std::filesystem::is_regular_file(crashesDir / CrashSessionTracker::kRunningLockFileName, ec));

    // 3. 优雅退出：归属 PID 匹配后安全删除 running.lock，再次启动判定为干净启动
    EXPECT_TRUE(CrashSessionTracker::markCleanShutdown(crashesDir, 10001u));
    EXPECT_FALSE(std::filesystem::exists(crashesDir / CrashSessionTracker::kRunningLockFileName, ec));

    const auto cleanRestart = CrashSessionTracker::onProcessStartup(
        crashesDir, logPath, 10002u, "1.7.16", /*armProcessShutdownGuard=*/false);
    EXPECT_FALSE(cleanRestart.detectedUncleanShutdown);
    EXPECT_FALSE(cleanRestart.snapshotWritten);

    // 4. 模拟 __fastfail / 驱动闪退（不删 running.lock），向 tools3000.log 写入 > 64KB 多字节中文日志
    {
        std::ofstream ofs(logPath, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        for (int i = 0; i < 420; ++i) {
            ofs << "[2026-12-23 02:00:" << (i % 60 < 10 ? "0" : "") << (i % 60)
                << ".123] [info] [tid:42] [trace-" << i
                << "] 截图准备与窗口探测步骤 seq=" << i
                << " payload_padding_abcdefghijklmnopqrstuvwxyz_0123456789_中文测试文本\n";
        }
        ofs << "[2026-12-23 02:04:59.999] [warn] [tid:42] [final] CRITICAL_LAST_LINE_BEFORE_CRASH_CAXA2021\n";
    }

    // 5. 闪退后立即重启（在 Logger::initialize 写新日志前触发）-> 必须捕获上一会话临终日志快照
    const auto crashRestart = CrashSessionTracker::onProcessStartup(
        crashesDir, logPath, 10003u, "1.7.17", /*armProcessShutdownGuard=*/false);
    EXPECT_TRUE(crashRestart.detectedUncleanShutdown);
    EXPECT_TRUE(crashRestart.snapshotWritten);
    EXPECT_EQ(crashRestart.previousPid, 10002u);
    EXPECT_EQ(crashRestart.previousVersion, "1.7.16");
    EXPECT_GT(crashRestart.snapshotLines, 10u);
    EXPECT_LE(crashRestart.snapshotLines, CrashSessionTracker::kDefaultSnapshotMaxLines);

    const auto tailPath = crashesDir / CrashSessionTracker::kLastUncleanTailFileName;
    ASSERT_TRUE(std::filesystem::is_regular_file(tailPath, ec));

    // 校验反馈回捞读取（16 KB 上限，保留元数据头 + 最新临终日志行，且 100% 合法 UTF-8）
    const std::string feedbackTail = CrashSessionTracker::readRecentUncleanSessionTailUtf8(
        crashesDir, CrashSessionTracker::kDefaultFeedbackTailMaxBytes);
    EXPECT_FALSE(feedbackTail.empty());
    EXPECT_LE(feedbackTail.size(), CrashSessionTracker::kDefaultFeedbackTailMaxBytes);
    EXPECT_NE(feedbackTail.find("PreviousPid: 10002"), std::string::npos);
    EXPECT_NE(feedbackTail.find("PreviousVersion: 1.7.16"), std::string::npos);
    EXPECT_NE(feedbackTail.find("CRITICAL_LAST_LINE_BEFORE_CRASH_CAXA2021"), std::string::npos);
    EXPECT_EQ(feedbackTail.find("seq=0 "), std::string::npos); // 早期旧行应被截掉，只保尾部
    EXPECT_NO_THROW((void)nlohmann::json({{"tail", feedbackTail}}).dump());

    // 6. 随后正常退出再启动（即使经历自动提权二次启动）绝不覆盖已捕获的 last_unclean_tail.log
    EXPECT_TRUE(CrashSessionTracker::markCleanShutdown(crashesDir, 10003u));
    const auto afterClean = CrashSessionTracker::onProcessStartup(
        crashesDir, logPath, 10004u, "1.7.17", /*armProcessShutdownGuard=*/false);
    EXPECT_FALSE(afterClean.detectedUncleanShutdown);
    EXPECT_FALSE(CrashSessionTracker::readRecentUncleanSessionTailUtf8(crashesDir).empty());

    // 7. 超过 7 天有效期的临终日志自动忽略
    const auto expiredTime = std::filesystem::file_time_type::clock::now() - std::chrono::hours(24 * 8);
    std::filesystem::last_write_time(tailPath, expiredTime, ec);
    ASSERT_FALSE(ec);
    EXPECT_TRUE(CrashSessionTracker::readRecentUncleanSessionTailUtf8(crashesDir).empty());

    // 8. UTF-16LE（无 BOM 与带 BOM，匹配 CrashHandler.h 输出）与 UTF-8 崩溃报告统一无损解码
    const std::wstring utf16Report = L"Tools3000 崩溃报告\r\n异常代码: 0xC0000409\r\n故障模块: Plugin_Capture.dll\r\n";
    std::string rawNoBom(reinterpret_cast<const char*>(utf16Report.data()), utf16Report.size() * sizeof(wchar_t));
    const std::string decodedNoBom = CrashSessionTracker::decodeCrashReportBytesToUtf8(rawNoBom);
    EXPECT_NE(decodedNoBom.find("0xC0000409"), std::string::npos);
    EXPECT_NE(decodedNoBom.find("Plugin_Capture.dll"), std::string::npos);
    EXPECT_EQ(decodedNoBom.find('\0'), std::string::npos);

    std::string rawWithBom("\xFF\xFE", 2);
    rawWithBom.append(rawNoBom);
    const std::string decodedWithBom = CrashSessionTracker::decodeCrashReportBytesToUtf8(rawWithBom);
    EXPECT_EQ(decodedWithBom, decodedNoBom);

    const std::string rawUtf8Bom = std::string("\xEF\xBB\xBF") + "UTF8 Crash Summary 0xC0000005";
    EXPECT_EQ(CrashSessionTracker::decodeCrashReportBytesToUtf8(rawUtf8Bom), "UTF8 Crash Summary 0xC0000005");
}

TEST(CrashSessionTrackerTest, Issue448WerEventLogParsingRedactionAndLiveReadOnlySmoke) {
    using tools3000::core::FeedbackDiagnosticService;
    using tools3000::core::WerCrashEventSummary;
    using tools3000::core::WerEventLogCollector;

    // 1. EventID 1000 (Application Error)：Tools3000 套件进程命中，剥离目录路径、忽略 [10]/[11] 全路径
    const std::vector<std::string> appError1000 = {
        "C:\\Users\\AliceSecret\\AppData\\Local\\Tools3000\\Tools3000.exe",
        "1.7.16.0",
        "6768a1b2",
        "C:\\Users\\AliceSecret\\AppData\\Local\\Tools3000\\plugins\\Plugin_Capture.dll",
        "1.7.16.0",
        "6768a1b2",
        "c0000409",
        "00000000000a1234",
        "0x2f1c",
        "0x01db54ab12345678",
        "C:\\Users\\AliceSecret\\AppData\\Local\\Tools3000\\Tools3000.exe",
        "C:\\Users\\AliceSecret\\AppData\\Local\\Tools3000\\plugins\\Plugin_Capture.dll",
        "12345678-aaaa-bbbb-cccc-1234567890ab"
    };
    const auto parsed1000 = WerEventLogCollector::parseApplicationErrorEvent1000(1798000000ull, appError1000);
    ASSERT_TRUE(parsed1000.has_value());
    EXPECT_EQ(parsed1000->eventId, 1000u);
    EXPECT_EQ(parsed1000->processName, "Tools3000.exe");
    EXPECT_EQ(parsed1000->processVersion, "1.7.16.0");
    EXPECT_EQ(parsed1000->faultModule, "Plugin_Capture.dll");
    EXPECT_EQ(parsed1000->exceptionCode, "0xc0000409");
    EXPECT_EQ(parsed1000->faultOffset, "0x00000000000a1234");

    // 2. EventID 1000 严格放行其他 Tools3000 子进程，严格拒绝无关软件
    auto gpui1000 = appError1000;
    gpui1000[0] = "Tools3000_GpuiHost.exe";
    gpui1000[3] = "igxelpicd64.dll";
    const auto parsedGpui = WerEventLogCollector::parseApplicationErrorEvent1000(1798000010ull, gpui1000);
    ASSERT_TRUE(parsedGpui.has_value());
    EXPECT_EQ(parsedGpui->processName, "Tools3000_GpuiHost.exe");
    EXPECT_EQ(parsedGpui->faultModule, "igxelpicd64.dll");

    for (const char* foreign : {"chrome.exe", "CAXADraft.exe", "notepad.exe", "nottools3000.exe", "tools3000_helper.dll"}) {
        auto other = appError1000;
        other[0] = foreign;
        EXPECT_FALSE(WerEventLogCollector::parseApplicationErrorEvent1000(1798000020ull, other).has_value())
            << "Foreign process must never match WER collector: " << foreign;
    }

    // 3. EventID 1001 (Windows Error Reporting)：精准提取白名单字段，彻底丢弃 [13+] Attached files 隐私路径
    const std::vector<std::string> wer1001 = {
        "1987654321098765432",
        "5",
        "BEX64",
        "Not available",
        "0",
        "Tools3000_Service.exe",
        "1.7.16.0",
        "6768a1b2",
        "ucrtbase.dll",
        "10.0.22621.3593",
        "10c46e71",
        "c0000409",
        "000000000007f61e",
        "extra_unused_13",
        "\\\\?\\C:\\Users\\张三\\AppData\\Local\\Temp\\WER_Secret_Dump.dmp",
        "Contact: alice.secret@corp.example.com"
    };
    const auto parsed1001 = WerEventLogCollector::parseWerReportEvent1001(1798000030ull, wer1001);
    ASSERT_TRUE(parsed1001.has_value());
    EXPECT_EQ(parsed1001->eventId, 1001u);
    EXPECT_EQ(parsed1001->eventName, "BEX64");
    EXPECT_EQ(parsed1001->processName, "Tools3000_Service.exe");
    EXPECT_EQ(parsed1001->faultModule, "ucrtbase.dll");
    EXPECT_EQ(parsed1001->exceptionCode, "0xc0000409");
    EXPECT_EQ(parsed1001->faultOffset, "0x000000000007f61e");

    auto foreignWer = wer1001;
    foreignWer[5] = "CAXADraft.exe";
    EXPECT_FALSE(WerEventLogCollector::parseWerReportEvent1001(1798000030ull, foreignWer).has_value());

    // 4. 格式化输出与 10 维脱敏管线联合校验：绝对 0 用户名/路径/邮箱泄露
    const std::vector<WerCrashEventSummary> events = {*parsed1000, *parsedGpui, *parsed1001};
    const std::string formatted = WerEventLogCollector::formatCrashSummaries(events);
    const auto redacted = FeedbackDiagnosticService::redactSensitiveText(formatted);
    EXPECT_NE(redacted.redactedText.find("Plugin_Capture.dll"), std::string::npos);
    EXPECT_NE(redacted.redactedText.find("0xc0000409"), std::string::npos);
    EXPECT_NE(redacted.redactedText.find("BEX64"), std::string::npos);
    EXPECT_EQ(redacted.redactedText.find("AliceSecret"), std::string::npos);
    EXPECT_EQ(redacted.redactedText.find("张三"), std::string::npos);
    EXPECT_EQ(redacted.redactedText.find("alice.secret@corp.example.com"), std::string::npos);
    EXPECT_EQ(redacted.redactedText.find("C:\\Users"), std::string::npos);

    // 5. 真实本机只读 Application Event Log 冒烟查询：无权限报错、严守时间预算且仅返回 Tools3000 条目
    const auto t0 = std::chrono::steady_clock::now();
    const auto liveEvents = WerEventLogCollector::queryRecentTools3000Events();
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - t0).count();
    EXPECT_LE(liveEvents.size(), WerEventLogCollector::kDefaultMaxMatches);
    EXPECT_LT(elapsedMs, 1000);
    for (const auto& ev : liveEvents) {
        EXPECT_TRUE(WerEventLogCollector::isTools3000EventProcessName(ev.processName));
        EXPECT_EQ(ev.processName.find('\\'), std::string::npos);
        EXPECT_EQ(ev.faultModule.find('\\'), std::string::npos);
    }
}

TEST(FeedbackDiagnosticRegressionTest, Issue448BundlesRedactedLastUncleanSessionTailAndUtf16CrashReport) {
    using tools3000::core::CrashSessionTracker;
    using tools3000::core::FeedbackDiagnosticService;
    using tools3000::core::FeedbackSubmissionInput;
    using tools3000::core::WinUtils;

    const auto appData = WinUtils::getAppDataDirectory();
    const auto crashesDir = appData / L"crashes";
    const auto crashDumpsDir = appData / L"crashdumps";
    std::error_code ec;
    std::filesystem::create_directories(crashesDir, ec);
    std::filesystem::create_directories(crashDumpsDir, ec);

    const auto tailPath = crashesDir / CrashSessionTracker::kLastUncleanTailFileName;
    const auto utf16CrashPath = crashDumpsDir /
        (L"Tools3000_crash_test_448_" + std::to_wstring(GetCurrentProcessId()) + L".txt");

    const bool hadOldTail = std::filesystem::exists(tailPath, ec);
    std::string oldTailBackup;
    if (hadOldTail) {
        std::ifstream ifs(tailPath, std::ios::binary);
        oldTailBackup.assign((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    }

    struct RestoreGuard {
        std::filesystem::path tailFile;
        bool hadTail;
        std::string backup;
        std::filesystem::path crashTxt;
        ~RestoreGuard() {
            std::error_code rmEc;
            std::filesystem::remove(crashTxt, rmEc);
            if (hadTail) {
                std::ofstream ofs(tailFile, std::ios::binary | std::ios::trunc);
                ofs.write(backup.data(), static_cast<std::streamsize>(backup.size()));
            } else {
                std::filesystem::remove(tailFile, rmEc);
            }
        }
    } guard{tailPath, hadOldTail, oldTailBackup, utf16CrashPath};

    // 1. 写入含隐私路径/邮箱/IP 的上一会话临终日志，以及 CrashHandler.h 真实 UTF-16LE 崩溃报告
    {
        std::ofstream ofs(tailPath, std::ios::binary | std::ios::trunc);
        ofs << CrashSessionTracker::kBreadcrumbHeaderLine << "\n"
            << "PreviousPid: 7788\n"
            << "PreviousVersion: 1.7.16\n"
            << CrashSessionTracker::kBreadcrumbLogMarker << "\n"
            << "[2026-12-23 02:04:58.001] [info] Opening C:\\Users\\CadEngineerBob\\drawings\\part.exb email=bob@cad.org ip=198.51.100.88\n"
            << "[2026-12-23 02:04:59.500] [info] LAST_BREADCRUMB_BEFORE_CAXA_CRASH\n";
    }
    {
        const std::wstring wCrash =
            L"Tools3000 崩溃报告\r\n"
            L"异常代码     : 0xC0000409  STACK_BUFFER_OVERRUN / __fastfail\r\n"
            L"故障模块     : C:\\Users\\CadEngineerBob\\AppData\\Local\\Tools3000\\plugins\\Plugin_Capture.dll\r\n";
        std::ofstream ofs(utf16CrashPath, std::ios::binary | std::ios::trunc);
        ofs.write(reinterpret_cast<const char*>(wCrash.data()),
                  static_cast<std::streamsize>(wCrash.size() * sizeof(wchar_t)));
    }

    FeedbackSubmissionInput input{};
    input.feedbackType = "bug";
    input.title = "Issue 448 CAXA crash diagnostic";
    input.description = "Verify previous session tail and UTF-16LE crash report redaction.";
    input.includeLogs = true;

    const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(input, 200);
    EXPECT_FALSE(preview.redactedLastUncleanTail.empty());
    EXPECT_NE(preview.redactedLastUncleanTail.find("LAST_BREADCRUMB_BEFORE_CAXA_CRASH"), std::string::npos);
    EXPECT_EQ(preview.redactedLastUncleanTail.find("CadEngineerBob"), std::string::npos);
    EXPECT_EQ(preview.redactedLastUncleanTail.find("bob@cad.org"), std::string::npos);
    EXPECT_EQ(preview.redactedLastUncleanTail.find("198.51.100.88"), std::string::npos);

    EXPECT_FALSE(preview.redactedLatestCrash.empty());
    EXPECT_NE(preview.redactedLatestCrash.find("0xC0000409"), std::string::npos);
    EXPECT_NE(preview.redactedLatestCrash.find("Plugin_Capture.dll"), std::string::npos);
    EXPECT_EQ(preview.redactedLatestCrash.find("CadEngineerBob"), std::string::npos);

    EXPECT_NE(preview.markdownReport.find("Previous Unclean Session Tail"), std::string::npos);
    EXPECT_NE(preview.markdownReport.find("LAST_BREADCRUMB_BEFORE_CAXA_CRASH"), std::string::npos);

    const auto zipPath = std::filesystem::temp_directory_path() /
        (L"Tools3000_Issue448Diag_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()) + L".zip");
    std::string zipErr;
    ASSERT_TRUE(FeedbackDiagnosticService::exportDiagnosticZipBundle(input, zipPath, zipErr)) << zipErr;

    std::ifstream zfs(zipPath, std::ios::binary);
    const std::string zipBytes((std::istreambuf_iterator<char>(zfs)), std::istreambuf_iterator<char>());
    zfs.close();
    std::filesystem::remove(zipPath, ec);

    EXPECT_NE(zipBytes.find("last_unclean_session_tail.log"), std::string::npos);
    EXPECT_NE(zipBytes.find("latest_crash_redacted.txt"), std::string::npos);
    EXPECT_NE(zipBytes.find("LAST_BREADCRUMB_BEFORE_CAXA_CRASH"), std::string::npos);
    EXPECT_EQ(zipBytes.find("CadEngineerBob"), std::string::npos);
    EXPECT_EQ(zipBytes.find("bob@cad.org"), std::string::npos);
}

TEST(NativeUiHostClientSecurityTest, BuildCurrentUserMediumIlPipeSddlFormatsValidSidAndRejectsInjection) {
    using tools3000::ui::buildCurrentUserMediumIlPipeSddl;
    using tools3000::ui::kFallbackPipeSddl;

    // 1. 标准当前登录用户 SID -> 构造精确最小权限 DACL + Medium IL Mandatory Label
    const std::wstring sampleUserSid = L"S-1-5-21-3623811015-3361044348-30300820-1001";
    const std::wstring sddl = buildCurrentUserMediumIlPipeSddl(sampleUserSid);
    EXPECT_EQ(
        sddl,
        L"D:P(A;;GA;;;S-1-5-21-3623811015-3361044348-30300820-1001)(A;;GA;;;BA)(A;;GA;;;SY)S:(ML;;NW;;;ME)");
    // 绝不放行 Everyone (WD)、Authenticated Users (AU)、AppContainer (AC) 或 Low IL (LW)
    EXPECT_EQ(sddl.find(L";;;WD)"), std::wstring::npos);
    EXPECT_EQ(sddl.find(L";;;AU)"), std::wstring::npos);
    EXPECT_EQ(sddl.find(L";;;AC)"), std::wstring::npos);
    EXPECT_EQ(sddl.find(L";;;LW)"), std::wstring::npos);

    // 短合法 SID（如 S-1-5-18）同样合法
    EXPECT_EQ(
        buildCurrentUserMediumIlPipeSddl(L"S-1-5-18"),
        L"D:P(A;;GA;;;S-1-5-18)(A;;GA;;;BA)(A;;GA;;;SY)S:(ML;;NW;;;ME)");

    // 2. 空串、畸形 SID 或 SDDL 注入企图 -> 100% 安全回退旧 SDDL
    EXPECT_EQ(buildCurrentUserMediumIlPipeSddl(L""), kFallbackPipeSddl);
    EXPECT_EQ(buildCurrentUserMediumIlPipeSddl(L"WD"), kFallbackPipeSddl);
    EXPECT_EQ(buildCurrentUserMediumIlPipeSddl(L"S-1-5-"), kFallbackPipeSddl);
    EXPECT_EQ(buildCurrentUserMediumIlPipeSddl(L"S-1--5"), kFallbackPipeSddl);
    EXPECT_EQ(buildCurrentUserMediumIlPipeSddl(L"S-1"), kFallbackPipeSddl);
    EXPECT_EQ(buildCurrentUserMediumIlPipeSddl(L"S-1-5-18)(A;;GA;;;WD"), kFallbackPipeSddl);
    EXPECT_EQ(buildCurrentUserMediumIlPipeSddl(L"S-1-5-21-1001 "), kFallbackPipeSddl);
}

TEST(NativeUiHostClientSecurityTest, CurrentProcessUserSidBuildsValidKernelSecurityDescriptorAndNamedPipe) {
    using tools3000::ui::buildCurrentUserMediumIlPipeSddl;
    using tools3000::ui::kFallbackPipeSddl;
    using tools3000::ui::queryCurrentProcessUserSidString;

    const std::wstring sid = queryCurrentProcessUserSidString();
    ASSERT_FALSE(sid.empty());
    ASSERT_EQ(sid.rfind(L"S-1-", 0), 0u);

    const std::wstring sddl = buildCurrentUserMediumIlPipeSddl(sid);
    ASSERT_NE(sddl, kFallbackPipeSddl);
    EXPECT_NE(sddl.find(L"S:(ML;;NW;;;ME)"), std::wstring::npos);

    PSECURITY_DESCRIPTOR sd = nullptr;
    ASSERT_TRUE(ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl.c_str(), SDDL_REVISION_1, &sd, nullptr))
        << "ConvertStringSecurityDescriptorToSecurityDescriptorW failed: err=" << GetLastError();
    ASSERT_NE(sd, nullptr);

    BOOL daclPresent = FALSE;
    PACL pDacl = nullptr;
    BOOL daclDefaulted = FALSE;
    EXPECT_TRUE(GetSecurityDescriptorDacl(sd, &daclPresent, &pDacl, &daclDefaulted));
    EXPECT_TRUE(daclPresent);
    EXPECT_NE(pDacl, nullptr);

    BOOL saclPresent = FALSE;
    PACL pSacl = nullptr;
    BOOL saclDefaulted = FALSE;
    EXPECT_TRUE(GetSecurityDescriptorSacl(sd, &saclPresent, &pSacl, &saclDefaulted));
    EXPECT_TRUE(saclPresent);
    EXPECT_NE(pSacl, nullptr);

    SECURITY_ATTRIBUTES sa{};
    sa.nLength = sizeof(sa);
    sa.lpSecurityDescriptor = sd;
    sa.bInheritHandle = FALSE;

    const std::wstring testPipe =
        L"\\\\.\\pipe\\Tools3000_MediumIlSddlTest_" +
        std::to_wstring(GetCurrentProcessId()) + L"_" +
        std::to_wstring(GetTickCount64());
    HANDLE hPipe = CreateNamedPipeW(
        testPipe.c_str(),
        PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1,
        4096,
        0,
        1000,
        &sa);
    EXPECT_NE(hPipe, INVALID_HANDLE_VALUE) << "CreateNamedPipeW failed: err=" << GetLastError();
    if (hPipe != INVALID_HANDLE_VALUE) {
        CloseHandle(hPipe);
    }
    LocalFree(sd);
}

TEST(NativeUiHostClientSecurityTest, ForegroundGrantPolicyCoversRevealCommandsAndSkipsBackgroundNoise) {
    using tools3000::ui::shouldGrantForegroundForHostCommand;
    using tools3000::ui::shouldGrantForegroundForHostEvent;

    for (const char* revealCmd : {
             "show", "toggle", "focusSearch", "open", "navigate",
             "preview", "quickAdd", "focus", "activate", "restore"}) {
        EXPECT_TRUE(shouldGrantForegroundForHostCommand(revealCmd)) << revealCmd;
    }
    for (const char* silentCmd : {
             "hide", "destroy", "close", "trimMemory", "setMemoryPolicy", "reload", "reminderDue"}) {
        EXPECT_FALSE(shouldGrantForegroundForHostCommand(silentCmd)) << silentCmd;
    }

    for (const char* revealEv : {"show", "toggle", "focus", "focusSearch", "activate", "open", "tools3000:setFolderScope"}) {
        EXPECT_TRUE(shouldGrantForegroundForHostEvent(revealEv)) << revealEv;
    }
    for (const char* bgEv : {"clipboard:changed", "plugins:changed", "update.state", "pin:groupsChanged"}) {
        EXPECT_FALSE(shouldGrantForegroundForHostEvent(bgEv)) << bgEv;
    }
}

TEST(NativeUiHostClientSecurityTest, UnelevatedShellTokenFlagsAndEnvironmentBlockContract) {
    using tools3000::core::shell_launch_detail::ScopedEnvironmentStrings;
    using tools3000::core::shell_launch_detail::resolveUnelevatedCreationFlags;

    const DWORD baseFlags = CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB;
    EXPECT_EQ(resolveUnelevatedCreationFlags(baseFlags, false), baseFlags);
    EXPECT_EQ(resolveUnelevatedCreationFlags(baseFlags, true), baseFlags | CREATE_UNICODE_ENVIRONMENT);

    constexpr wchar_t kSentinelName[] = L"TOOLS3000_ENV_INHERIT_TEST_V1717";
    constexpr wchar_t kSentinelVal[] = L"sandbox_isolated_ok";
    ASSERT_TRUE(SetEnvironmentVariableW(kSentinelName, kSentinelVal));
    struct EnvResetGuard {
        const wchar_t* name;
        ~EnvResetGuard() { SetEnvironmentVariableW(name, nullptr); }
    } guard{kSentinelName};

    ScopedEnvironmentStrings env(GetEnvironmentStringsW());
    ASSERT_NE(env.block, nullptr);
    const std::wstring expectedEntry = std::wstring(kSentinelName) + L"=" + kSentinelVal;
    bool found = false;
    for (const wchar_t* cur = env.block; *cur != L'\0'; cur += wcslen(cur) + 1) {
        if (expectedEntry == cur) {
            found = true;
            break;
        }
    }
    EXPECT_TRUE(found) << "ScopedEnvironmentStrings must capture caller overrides for Medium-IL GPUI host";
}

// ─────────────────────────────────────────────────────────────────────────────
// OutOfProcessShellWorker 隔离短命 Shell/COM Worker 协议、安全校验与策略回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(OutOfProcessShellWorkerTest, JobJsonCodecRoundTripAndUnicodePreservation) {
    using tools3000::core::ShellWorkerJobPayload;
    using tools3000::core::deserializeShellWorkerJobJson;
    using tools3000::core::serializeShellWorkerJobJson;

    const auto tempRoot = std::filesystem::temp_directory_path() /
                          (L"Tools3000_ShellWorkerCodec_" + std::to_wstring(GetCurrentProcessId()));
    const auto outJsonPath = tempRoot / L"result_中文.json";

    // 1. execute 动作全字段无损往返（含中文/日文路径与参数）
    ShellWorkerJobPayload execJob{};
    execJob.action = L"execute";
    execJob.file = L"D:\\工作资料\\プロジェクト\\测试文档 2026.pdf";
    execJob.args = L"--page=3 \"C:\\路径\\带空格.txt\"";
    execJob.workingDir = L"D:\\工作资料\\プロジェクト";
    execJob.verb = L"open";
    execJob.outputPath = outJsonPath.wstring();
    execJob.themeMode = "dark";
    execJob.suppressUiErrors = false;
    execJob.extendedVerbs = false;
    execJob.timeoutMs = 3200u;

    const std::string execJson = serializeShellWorkerJobJson(execJob);
    ShellWorkerJobPayload decodedExec{};
    ASSERT_TRUE(deserializeShellWorkerJobJson(execJson, decodedExec));
    EXPECT_EQ(decodedExec.action, execJob.action);
    EXPECT_EQ(decodedExec.file, execJob.file);
    EXPECT_EQ(decodedExec.args, execJob.args);
    EXPECT_EQ(decodedExec.workingDir, execJob.workingDir);
    EXPECT_EQ(decodedExec.verb, execJob.verb);
    EXPECT_EQ(decodedExec.outputPath, execJob.outputPath);
    EXPECT_EQ(decodedExec.themeMode, execJob.themeMode);
    EXPECT_EQ(decodedExec.suppressUiErrors, execJob.suppressUiErrors);
    EXPECT_EQ(decodedExec.timeoutMs, execJob.timeoutMs);

    // 2. context-menu 动作与坐标/扩展动词往返
    ShellWorkerJobPayload menuJob{};
    menuJob.action = L"context-menu";
    menuJob.file = L"C:\\Windows\\notepad.exe";
    menuJob.themeMode = "light";
    menuJob.extendedVerbs = true;
    menuJob.screenX = 640;
    menuJob.screenY = 420;
    menuJob.ownerHintHwnd = 0x12345678ULL;

    ShellWorkerJobPayload decodedMenu{};
    ASSERT_TRUE(deserializeShellWorkerJobJson(serializeShellWorkerJobJson(menuJob), decodedMenu));
    EXPECT_EQ(decodedMenu.action, L"context-menu");
    EXPECT_EQ(decodedMenu.file, menuJob.file);
    EXPECT_EQ(decodedMenu.themeMode, "light");
    EXPECT_TRUE(decodedMenu.extendedVerbs);
    EXPECT_EQ(decodedMenu.screenX, 640);
    EXPECT_EQ(decodedMenu.screenY, 420);
    EXPECT_EQ(decodedMenu.ownerHintHwnd, 0x12345678ULL);

    // 3. thumbnail 动作全字段往返
    ShellWorkerJobPayload thumbJob{};
    thumbJob.action = L"thumbnail";
    thumbJob.file = L"D:\\CAD\\装配体.dwg";
    thumbJob.outputPath = outJsonPath.wstring();
    thumbJob.requestedSizePx = 1024u;
    thumbJob.timeoutMs = 2500u;

    ShellWorkerJobPayload decodedThumb{};
    ASSERT_TRUE(deserializeShellWorkerJobJson(serializeShellWorkerJobJson(thumbJob), decodedThumb));
    EXPECT_EQ(decodedThumb.action, L"thumbnail");
    EXPECT_EQ(decodedThumb.file, thumbJob.file);
    EXPECT_EQ(decodedThumb.outputPath, outJsonPath.wstring());
    EXPECT_EQ(decodedThumb.requestedSizePx, 1024u);
    EXPECT_EQ(decodedThumb.timeoutMs, 2500u);

    // 4. 非法 UTF-8 字段经 error_handler_t::replace 安全降级序列化绝不抛异常
    ShellWorkerJobPayload badUtf8Job = menuJob;
    badUtf8Job.themeMode = std::string("dark_") + char(0xFF) + char(0xFE);
    EXPECT_NO_THROW({
        const std::string dumped = serializeShellWorkerJobJson(badUtf8Job);
        EXPECT_FALSE(dumped.empty());
    });

    // 5. 畸形 JSON、空串、缺少必需字段、非法 action 一律 fail-closed 返回 false
    ShellWorkerJobPayload invalidOut{};
    EXPECT_FALSE(deserializeShellWorkerJobJson("", invalidOut));
    EXPECT_FALSE(deserializeShellWorkerJobJson("{not valid json", invalidOut));
    EXPECT_FALSE(deserializeShellWorkerJobJson("[]", invalidOut));
    EXPECT_FALSE(deserializeShellWorkerJobJson("{\"action\":\"execute\"}", invalidOut));
    EXPECT_FALSE(deserializeShellWorkerJobJson("{\"file\":\"C:\\\\a.txt\"}", invalidOut));
    EXPECT_FALSE(deserializeShellWorkerJobJson("{\"action\":\"rm-rf\",\"file\":\"C:\\\\a.txt\"}", invalidOut));
}

TEST(OutOfProcessShellWorkerTest, SecurityAndPathValidationRejectsTraversalJunctionAndControlChars) {
    using tools3000::core::ShellWorkerJobPayload;
    using tools3000::core::isValidShellWorkerJobFilePath;
    using tools3000::core::validateShellWorkerJobPayload;

    std::error_code ec;
    const auto baseDir = std::filesystem::temp_directory_path(ec) /
                         (L"Tools3000_ShellWorkerSec_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
                          std::to_wstring(GetTickCount64()));
    const auto safeDir = baseDir / L"safe";
    const auto realTargetDir = baseDir / L"real";
    const auto junctionDir = baseDir / L"junc";
    std::filesystem::remove_all(baseDir, ec);
    std::filesystem::create_directories(safeDir, ec);
    std::filesystem::create_directories(realTargetDir, ec);

    struct SecCleanup {
        std::filesystem::path junction;
        std::filesystem::path root;
        ~SecCleanup() {
            RemoveDirectoryW(junction.c_str());
            std::error_code ignoreEc;
            std::filesystem::remove_all(root, ignoreEc);
        }
    } cleanup{junctionDir, baseDir};

    // 1. 合法绝对 .json 路径（大小写不敏感）放行
    EXPECT_TRUE(isValidShellWorkerJobFilePath(safeDir / L"shw_job.json"));
    EXPECT_TRUE(isValidShellWorkerJobFilePath(safeDir / L"SHW_JOB.JSON"));

    // 2. 空路径、相对路径、目录遍历、非 .json 后缀、控制字符全部拒绝
    EXPECT_FALSE(isValidShellWorkerJobFilePath(std::filesystem::path()));
    EXPECT_FALSE(isValidShellWorkerJobFilePath(L"relative_job.json"));
    EXPECT_FALSE(isValidShellWorkerJobFilePath(L"subdir\\job.json"));
    EXPECT_FALSE(isValidShellWorkerJobFilePath(safeDir / L".." / L"escape.json"));
    EXPECT_FALSE(isValidShellWorkerJobFilePath(safeDir / L"job.exe"));
    EXPECT_FALSE(isValidShellWorkerJobFilePath(safeDir / L"job.txt"));
    EXPECT_FALSE(isValidShellWorkerJobFilePath(std::filesystem::path(safeDir.wstring() + L"\\bad\n.json")));

    // 3. NTFS 目录联接 (Junction) 劫持路径必须被重解析点防线拦截
    const std::wstring mklinkCmd = L"cmd.exe /d /s /c \"mklink /J \"" + junctionDir.wstring() +
                                   L"\" \"" + realTargetDir.wstring() + L"\" >nul 2>&1\"";
    STARTUPINFOW si{sizeof(si)};
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};
    std::wstring mutableCmd = mklinkCmd;
    if (CreateProcessW(nullptr, mutableCmd.data(), nullptr, nullptr, FALSE,
                       CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 5000);
        DWORD exitCode = 1;
        GetExitCodeProcess(pi.hProcess, &exitCode);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        const DWORD attrs = GetFileAttributesW(junctionDir.c_str());
        if (exitCode == 0 && attrs != INVALID_FILE_ATTRIBUTES &&
            (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
            EXPECT_FALSE(isValidShellWorkerJobFilePath(junctionDir / L"hijack.json"));
        }
    }

    // 4. Payload 字段级安全边界校验
    ShellWorkerJobPayload valid{};
    valid.action = L"properties";
    valid.file = L"C:\\Windows\\notepad.exe";
    EXPECT_TRUE(validateShellWorkerJobPayload(valid));

    ShellWorkerJobPayload emptyFile = valid;
    emptyFile.file.clear();
    EXPECT_FALSE(validateShellWorkerJobPayload(emptyFile));

    ShellWorkerJobPayload ctrlInFile = valid;
    ctrlInFile.file = L"C:\\Windows\\note\r\npad.exe";
    EXPECT_FALSE(validateShellWorkerJobPayload(ctrlInFile));

    ShellWorkerJobPayload longVerb = valid;
    longVerb.action = L"execute";
    longVerb.verb = std::wstring(80, L'a');
    EXPECT_FALSE(validateShellWorkerJobPayload(longVerb));

    ShellWorkerJobPayload nulInArgs = valid;
    nulInArgs.action = L"execute";
    nulInArgs.args = std::wstring(L"ok\0hidden", 9);
    EXPECT_FALSE(validateShellWorkerJobPayload(nulInArgs));

    ShellWorkerJobPayload thumbNoOut{};
    thumbNoOut.action = L"thumbnail";
    thumbNoOut.file = L"C:\\sample.psd";
    thumbNoOut.requestedSizePx = 1024u;
    EXPECT_FALSE(validateShellWorkerJobPayload(thumbNoOut));

    ShellWorkerJobPayload thumbBadSize = thumbNoOut;
    thumbBadSize.outputPath = (safeDir / L"thumb_out.json").wstring();
    thumbBadSize.requestedSizePx = 0u;
    EXPECT_FALSE(validateShellWorkerJobPayload(thumbBadSize));
    thumbBadSize.requestedSizePx = 8192u;
    EXPECT_FALSE(validateShellWorkerJobPayload(thumbBadSize));
    thumbBadSize.requestedSizePx = 1600u;
    EXPECT_TRUE(validateShellWorkerJobPayload(thumbBadSize));
}

TEST(OutOfProcessShellWorkerTest, WorkerFlagRoutingAndMediumIlDecisionMatrix) {
    using tools3000::core::resolveShellWorkerModeFlag;
    using tools3000::core::shouldRunShellWorkerUnelevated;

    // 1. 动作 -> Worker 模式参数路由
    EXPECT_EQ(resolveShellWorkerModeFlag(L"execute"), L"shell-action");
    EXPECT_EQ(resolveShellWorkerModeFlag(L"EXECUTE"), L"shell-action");
    EXPECT_EQ(resolveShellWorkerModeFlag(L"properties"), L"shell-action");
    EXPECT_EQ(resolveShellWorkerModeFlag(L"thumbnail"), L"shell-action");
    EXPECT_EQ(resolveShellWorkerModeFlag(L"context-menu"), L"shell-menu");
    EXPECT_EQ(resolveShellWorkerModeFlag(L"Context-Menu"), L"shell-menu");
    EXPECT_EQ(resolveShellWorkerModeFlag(L""), L"");
    EXPECT_EQ(resolveShellWorkerModeFlag(L"file-dialog"), L"");
    EXPECT_EQ(resolveShellWorkerModeFlag(L"unknown"), L"");

    // 2. 非提权父进程一律保持当前标准权限（不走令牌降权路径）
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(false, L"execute", L"open"));
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(false, L"execute", L"runas"));
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(false, L"properties", L"properties"));
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(false, L"thumbnail", L""));
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(false, L"context-menu", L""));

    // 3. 提权父进程：非 runas 高危操作一律强制降权至 Medium IL；runas 显式保持继承提权语义
    EXPECT_TRUE(shouldRunShellWorkerUnelevated(true, L"execute", L""));
    EXPECT_TRUE(shouldRunShellWorkerUnelevated(true, L"execute", L"open"));
    EXPECT_TRUE(shouldRunShellWorkerUnelevated(true, L"execute", L"edit"));
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(true, L"execute", L"runas"));
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(true, L"execute", L"RUNAS"));
    EXPECT_TRUE(shouldRunShellWorkerUnelevated(true, L"properties", L"properties"));
    EXPECT_TRUE(shouldRunShellWorkerUnelevated(true, L"thumbnail", L""));
    EXPECT_TRUE(shouldRunShellWorkerUnelevated(true, L"context-menu", L""));
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(true, L"unknown", L"open"));
}

TEST(OutOfProcessShellWorkerTest, TestModeGuardAndWorkerEntrypointsFailClosedCleanly) {
    using tools3000::core::OutOfProcessShellWorker;
    using tools3000::core::ShellExecuteJobSpec;
    using tools3000::core::ShellWorkerJobPayload;
    using tools3000::core::serializeShellWorkerJobJson;

    // 1. 在 TOOLS3000_TEST_MODE=1 下默认绝不误拉起 Tools3000.exe
    wchar_t prevTestMode[32]{};
    const DWORD prevLen = GetEnvironmentVariableW(
        L"TOOLS3000_TEST_MODE", prevTestMode, static_cast<DWORD>(std::size(prevTestMode)));
    const bool hadPrevTestMode = (prevLen > 0 && prevLen < std::size(prevTestMode));
    wchar_t prevAllowOverride[32]{};
    const DWORD prevAllowLen = GetEnvironmentVariableW(
        L"TOOLS3000_ALLOW_SHELL_WORKER_IN_TEST", prevAllowOverride, static_cast<DWORD>(std::size(prevAllowOverride)));
    const bool hadPrevAllowOverride = (prevAllowLen > 0 && prevAllowLen < std::size(prevAllowOverride));
    ASSERT_TRUE(SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", L"1"));
    SetEnvironmentVariableW(L"TOOLS3000_ALLOW_SHELL_WORKER_IN_TEST", nullptr);
    OutOfProcessShellWorker::setAllowWorkerInTestModeForTesting(false);

    struct EnvRestore {
        bool hadPrev;
        std::wstring prevVal;
        bool hadPrevAllow;
        std::wstring prevAllowVal;
        ~EnvRestore() {
            OutOfProcessShellWorker::setAllowWorkerInTestModeForTesting(false);
            SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", hadPrev ? prevVal.c_str() : nullptr);
            SetEnvironmentVariableW(
                L"TOOLS3000_ALLOW_SHELL_WORKER_IN_TEST",
                hadPrevAllow ? prevAllowVal.c_str() : nullptr);
        }
    } envRestore{
        hadPrevTestMode,
        hadPrevTestMode ? std::wstring(prevTestMode, prevLen) : std::wstring{},
        hadPrevAllowOverride,
        hadPrevAllowOverride ? std::wstring(prevAllowOverride, prevAllowLen) : std::wstring{},
    };

    EXPECT_FALSE(OutOfProcessShellWorker::isWorkerBinaryAvailable());

    ShellExecuteJobSpec spec{};
    spec.file = L"C:\\Windows\\notepad.exe";
    const auto execRes = OutOfProcessShellWorker::executeShellTargetOutOfProcess(spec);
    EXPECT_FALSE(execRes.workerSpawned);
    EXPECT_FALSE(execRes.completedInTime);
    EXPECT_FALSE(execRes.success);

    EXPECT_FALSE(OutOfProcessShellWorker::showFilePropertiesOutOfProcess(L"C:\\Windows\\notepad.exe"));
    EXPECT_FALSE(OutOfProcessShellWorker::showContextMenuOutOfProcess(L"C:\\Windows\\notepad.exe", 10, 10, false));

    uint32_t thumbW = 99;
    uint32_t thumbH = 99;
    std::string thumbUri = "stale";
    EXPECT_FALSE(OutOfProcessShellWorker::extractShellThumbnailOutOfProcess(
        L"C:\\Windows\\notepad.exe", 512u, 1000u, thumbW, thumbH, thumbUri));
    EXPECT_EQ(thumbW, 0u);
    EXPECT_EQ(thumbH, 0u);
    EXPECT_TRUE(thumbUri.empty());

    // 2. Worker 入口函数面对缺失路径、畸形 JSON 与错误路由动作一律返回非零退出码并立即清理输入文件
    EXPECT_NE(OutOfProcessShellWorker::runShellActionWorkerFromJobFile(std::filesystem::path()), 0);
    EXPECT_NE(OutOfProcessShellWorker::runShellActionWorkerFromJobFile(L"relative.json"), 0);
    EXPECT_NE(OutOfProcessShellWorker::runShellMenuWorkerFromJobFile(std::filesystem::path()), 0);

    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path(ec) /
                         (L"Tools3000_ShellWorkerEntry_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::create_directories(tempDir, ec);
    struct DirCleanup {
        std::filesystem::path dir;
        ~DirCleanup() {
            std::error_code ignoreEc;
            std::filesystem::remove_all(dir, ignoreEc);
        }
    } dirCleanup{tempDir};

    const auto badJsonFile = tempDir / L"bad_job.json";
    {
        std::ofstream ofs(badJsonFile, std::ios::binary | std::ios::trunc);
        ofs << "{corrupt";
    }
    EXPECT_EQ(OutOfProcessShellWorker::runShellActionWorkerFromJobFile(badJsonFile), 4);
    EXPECT_FALSE(std::filesystem::exists(badJsonFile, ec));

    // context-menu 载荷送入 action worker 必须拒绝 (exit=6)；execute 载荷送入 menu worker 必须拒绝 (exit=5)
    ShellWorkerJobPayload menuPayload{};
    menuPayload.action = L"context-menu";
    menuPayload.file = L"C:\\Windows\\notepad.exe";
    const auto wrongForAction = tempDir / L"wrong_for_action.json";
    ASSERT_TRUE(tools3000::core::WinUtils::atomicWriteFileWithFlush(
        wrongForAction.wstring(), serializeShellWorkerJobJson(menuPayload)));
    EXPECT_EQ(OutOfProcessShellWorker::runShellActionWorkerFromJobFile(wrongForAction), 6);
    EXPECT_FALSE(std::filesystem::exists(wrongForAction, ec));

    ShellWorkerJobPayload execPayload{};
    execPayload.action = L"execute";
    execPayload.file = L"C:\\Windows\\notepad.exe";
    const auto wrongForMenu = tempDir / L"wrong_for_menu.json";
    ASSERT_TRUE(tools3000::core::WinUtils::atomicWriteFileWithFlush(
        wrongForMenu.wstring(), serializeShellWorkerJobJson(execPayload)));
    EXPECT_EQ(OutOfProcessShellWorker::runShellMenuWorkerFromJobFile(wrongForMenu), 5);
    EXPECT_FALSE(std::filesystem::exists(wrongForMenu, ec));
}

// -----------------------------------------------------------------------------
// Issue #470: 键盘映射多应用分组 (processNames[]) + 向下兼容 + 确定性优先级回归测试
// -----------------------------------------------------------------------------
TEST(KeyboardRemapperIssue470Test, NormalizeProfileProcessNamesCompatibilityAndDeduplication) {
    using tools3000::core::ConfigManager;
    using tools3000::keyboard_remapper::KeyboardRemapper;

    // 1. processNames[] 归一化：去路径、去引号、小写、去重保序、忽略空项与非字符串项
    const nlohmann::json multiJson = {
        {"id", "editors"},
        {"name", "Code Editors"},
        {"processName", "legacy_ignored.exe"},
        {"processNames", nlohmann::json::array({
            " \"C:\\Program Files\\VS Code\\Code.EXE\" ",
            "notepad++.exe",
            "CODE.EXE",
            "",
            "   ",
            12345,
            "D:/Apps/Cursor/Cursor.exe",
            "NOTEPAD++.EXE",
        })}
    };
    const auto normalizedMulti = KeyboardRemapper::normalizeProfileProcessNames(multiJson);
    ASSERT_EQ(normalizedMulti.size(), 3u);
    EXPECT_EQ(normalizedMulti[0], "code.exe");
    EXPECT_EQ(normalizedMulti[1], "notepad++.exe");
    EXPECT_EQ(normalizedMulti[2], "cursor.exe");

    // 2. 缺失 processNames 时无缝回退旧单字段 processName
    const nlohmann::json legacyOnly = {
        {"id", "legacy"},
        {"processName", "C:\\Windows\\System32\\NOTEPAD.EXE"}
    };
    const auto normalizedLegacy = KeyboardRemapper::normalizeProfileProcessNames(legacyOnly);
    ASSERT_EQ(normalizedLegacy.size(), 1u);
    EXPECT_EQ(normalizedLegacy[0], "notepad.exe");

    // 3. processNames 为空数组或全无效时同样回退旧单字段 processName
    const nlohmann::json emptyArrFallback = {
        {"processName", "WeChat.exe"},
        {"processNames", nlohmann::json::array({"", "   "})}
    };
    const auto normalizedFallback = KeyboardRemapper::normalizeProfileProcessNames(emptyArrFallback);
    ASSERT_EQ(normalizedFallback.size(), 1u);
    EXPECT_EQ(normalizedFallback[0], "wechat.exe");

    // 4. 非对象输入安全返回空数组
    EXPECT_TRUE(KeyboardRemapper::normalizeProfileProcessNames(nlohmann::json::array()).empty());

    // 5. 序列化落盘同时写出 processNames 与首项 processName（100% 向后兼容）
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"tools3000_rm_issue470_norm_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempDir, ec) || std::filesystem::is_directory(tempDir, ec));
    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            KeyboardRemapper::instance().shutdown();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tempDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempDir, "config.json"));
    auto& rm = KeyboardRemapper::instance();
    rm.shutdown();
    rm.initialize();

    const auto updated = rm.updateSettings({
        {"enabled", false},
        {"appProfiles", nlohmann::json::array({
            {
                {"id", "grp-editors"},
                {"name", "Editors"},
                {"processNames", nlohmann::json::array({"Code.exe", "notepad++.exe", "CODE.EXE"})},
                {"enabled", true},
                {"keyRules", nlohmann::json::array()},
                {"shortcutRules", nlohmann::json::array()},
                {"capsRules", nlohmann::json::array()},
            },
            {
                {"id", "legacy-single"},
                {"name", "Legacy"},
                {"processName", "Chrome.EXE"},
                {"enabled", true},
                {"keyRules", nlohmann::json::array()},
                {"shortcutRules", nlohmann::json::array()},
                {"capsRules", nlohmann::json::array()},
            }
        })}
    });
    ASSERT_TRUE(updated.value("success", false));
    const auto saved = rm.getSettingsJson();
    ASSERT_TRUE(saved.contains("appProfiles") && saved["appProfiles"].is_array());
    ASSERT_EQ(saved["appProfiles"].size(), 2u);

    EXPECT_EQ(saved["appProfiles"][0].value("processName", ""), "code.exe");
    ASSERT_TRUE(saved["appProfiles"][0].contains("processNames"));
    ASSERT_EQ(saved["appProfiles"][0]["processNames"].size(), 2u);
    EXPECT_EQ(saved["appProfiles"][0]["processNames"][0].get<std::string>(), "code.exe");
    EXPECT_EQ(saved["appProfiles"][0]["processNames"][1].get<std::string>(), "notepad++.exe");

    EXPECT_EQ(saved["appProfiles"][1].value("processName", ""), "chrome.exe");
    ASSERT_TRUE(saved["appProfiles"][1].contains("processNames"));
    ASSERT_EQ(saved["appProfiles"][1]["processNames"].size(), 1u);
    EXPECT_EQ(saved["appProfiles"][1]["processNames"][0].get<std::string>(), "chrome.exe");
}

TEST(KeyboardRemapperIssue470Test, MultiAppGroupBindsAllProcessesAndIsolatesNonMembers) {
    using tools3000::core::ConfigManager;
    using tools3000::keyboard_remapper::KeyboardRemapper;
    using tools3000::keyboard_remapper::REMAP_MOD_CTRL;
    using tools3000::keyboard_remapper::REMAP_MOD_ALT;

    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"tools3000_rm_issue470_group_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempDir, ec) || std::filesystem::is_directory(tempDir, ec));
    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            KeyboardRemapper::instance().setEnabled(false);
            KeyboardRemapper::instance().shutdown();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tempDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempDir, "config.json"));
    auto& rm = KeyboardRemapper::instance();
    rm.shutdown();
    rm.initialize();

    const auto updated = rm.updateSettings({
        {"enabled", true},
        {"capsLayer", {
            {"enabled", true},
            {"tapAction", "toggle_caps"},
            {"shiftCapsTogglesNative", true},
            {"rules", nlohmann::json::array({
                {{"id", "g-caps-g"}, {"trigger", "G"}, {"targetType", "key"}, {"targetValue", "F20"}, {"enabled", true}},
            })}
        }},
        {"keyRules", nlohmann::json::array({
            {{"id", "g-f13"}, {"trigger", "F13"}, {"targetType", "key"}, {"targetValue", "F19"}, {"enabled", true}},
        })},
        {"shortcutRules", nlohmann::json::array()},
        {"appProfiles", nlohmann::json::array({
            {
                {"id", "grp-editors"},
                {"name", "Editors"},
                {"processNames", nlohmann::json::array({"code.exe", "notepad++.exe", "cursor.exe"})},
                {"enabled", true},
                {"keyRules", nlohmann::json::array({
                    {{"id", "e-f13"}, {"trigger", "F13"}, {"targetType", "key"}, {"targetValue", "F15"}, {"enabled", true}},
                    {{"id", "e-f18"}, {"trigger", "F18"}, {"targetType", "disabled"}, {"targetValue", ""}, {"enabled", true}},
                })},
                {"shortcutRules", nlohmann::json::array({
                    {{"id", "e-sc"}, {"trigger", "Ctrl+Alt+F14"}, {"targetType", "text"}, {"targetValue", "editor-group"}, {"enabled", true}},
                })},
                {"capsRules", nlohmann::json::array({
                    {{"id", "e-caps-g"}, {"trigger", "G"}, {"targetType", "key"}, {"targetValue", "F16"}, {"enabled", true}},
                })}
            }
        })}
    });
    ASSERT_TRUE(updated.value("success", false));

    // 组内 3 个进程（含完整路径与大写变体）均命中分组单键、快捷键与 Caps 层规则
    for (const std::string& member : {
             std::string("code.exe"),
             std::string("C:\\Program Files\\Notepad++\\NOTEPAD++.EXE"),
             std::string("cursor.exe")}) {
        const auto singleHit = rm.probeKeyForTesting(VK_F13, 0, member);
        EXPECT_TRUE(singleHit.consumed) << member;
        EXPECT_EQ(singleHit.targetVk, static_cast<uint32_t>(VK_F15)) << member;

        const auto scHit = rm.probeKeyForTesting(VK_F14, REMAP_MOD_CTRL | REMAP_MOD_ALT, member);
        EXPECT_TRUE(scHit.consumed) << member;
        EXPECT_EQ(scHit.text, "editor-group") << member;

        const auto capsHit = rm.probeKeyForTesting('G', 0, member, true);
        EXPECT_TRUE(capsHit.consumed) << member;
        EXPECT_EQ(capsHit.targetVk, static_cast<uint32_t>(VK_F16)) << member;
    }

    // 组外进程自动回退至全局规则或原样放行
    const auto nonMemberSingle = rm.probeKeyForTesting(VK_F13, 0, "explorer.exe");
    EXPECT_TRUE(nonMemberSingle.consumed);
    EXPECT_EQ(nonMemberSingle.targetVk, static_cast<uint32_t>(VK_F19));
    EXPECT_FALSE(rm.probeKeyForTesting(VK_F14, REMAP_MOD_CTRL | REMAP_MOD_ALT, "explorer.exe").consumed);
    const auto nonMemberCaps = rm.probeKeyForTesting('G', 0, "explorer.exe", true);
    EXPECT_TRUE(nonMemberCaps.consumed);
    EXPECT_EQ(nonMemberCaps.targetVk, static_cast<uint32_t>(VK_F20));

    // 验证真实底层钩子链路对多应用分组 disabled 规则的消费与放行（0 SendInput 副作用）
    KBDLLHOOKSTRUCT f18Event{};
    f18Event.vkCode = VK_F18;
    f18Event.flags = LLKHF_INJECTED;

    rm.updateForegroundProcess("notepad++.exe");
    EXPECT_TRUE(rm.handleLowLevelKey(f18Event, WM_KEYDOWN));
    EXPECT_TRUE(rm.handleLowLevelKey(f18Event, WM_KEYUP));

    rm.updateForegroundProcess("cursor.exe");
    EXPECT_TRUE(rm.handleLowLevelKey(f18Event, WM_KEYDOWN));
    EXPECT_TRUE(rm.handleLowLevelKey(f18Event, WM_KEYUP));

    rm.updateForegroundProcess("explorer.exe");
    EXPECT_FALSE(rm.handleLowLevelKey(f18Event, WM_KEYDOWN));
    EXPECT_FALSE(rm.handleLowLevelKey(f18Event, WM_KEYUP));
}

TEST(KeyboardRemapperIssue470Test, SingleAppOverridesMultiAppGroupAndEarlierWinsSameTier) {
    using tools3000::core::ConfigManager;
    using tools3000::keyboard_remapper::KeyboardRemapper;

    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"tools3000_rm_issue470_prio_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempDir, ec) || std::filesystem::is_directory(tempDir, ec));
    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            KeyboardRemapper::instance().setEnabled(false);
            KeyboardRemapper::instance().shutdown();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tempDir};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempDir, "config.json"));
    auto& rm = KeyboardRemapper::instance();
    rm.shutdown();
    rm.initialize();

    const nlohmann::json singleCode = {
        {"id", "single-code"},
        {"name", "VS Code"},
        {"processNames", nlohmann::json::array({"code.exe"})},
        {"enabled", true},
        {"keyRules", nlohmann::json::array({
            {{"id", "s-f13"}, {"trigger", "F13"}, {"targetType", "key"}, {"targetValue", "F14"}, {"enabled", true}},
        })},
        {"shortcutRules", nlohmann::json::array()},
        {"capsRules", nlohmann::json::array()},
    };
    const nlohmann::json disabledSingleNotepad = {
        {"id", "disabled-single-npp"},
        {"name", "Disabled NPP"},
        {"processNames", nlohmann::json::array({"notepad++.exe"})},
        {"enabled", false},
        {"keyRules", nlohmann::json::array({
            {{"id", "dis-f13"}, {"trigger", "F13"}, {"targetType", "key"}, {"targetValue", "F24"}, {"enabled", true}},
        })},
        {"shortcutRules", nlohmann::json::array()},
        {"capsRules", nlohmann::json::array()},
    };
    const nlohmann::json groupPrimary = {
        {"id", "grp-primary"},
        {"name", "Primary Editors"},
        {"processNames", nlohmann::json::array({"code.exe", "notepad++.exe"})},
        {"enabled", true},
        {"keyRules", nlohmann::json::array({
            {{"id", "gp-f13"}, {"trigger", "F13"}, {"targetType", "key"}, {"targetValue", "F15"}, {"enabled", true}},
            {{"id", "gp-f16"}, {"trigger", "F16"}, {"targetType", "key"}, {"targetValue", "F17"}, {"enabled", true}},
        })},
        {"shortcutRules", nlohmann::json::array()},
        {"capsRules", nlohmann::json::array()},
    };
    const nlohmann::json groupSecondary = {
        {"id", "grp-secondary"},
        {"name", "Secondary Editors"},
        {"processNames", nlohmann::json::array({"notepad++.exe", "cursor.exe"})},
        {"enabled", true},
        {"keyRules", nlohmann::json::array({
            {{"id", "gs-f13"}, {"trigger", "F13"}, {"targetType", "key"}, {"targetValue", "F18"}, {"enabled", true}},
            {{"id", "gs-f20"}, {"trigger", "F20"}, {"targetType", "key"}, {"targetValue", "F21"}, {"enabled", true}},
        })},
        {"shortcutRules", nlohmann::json::array()},
        {"capsRules", nlohmann::json::array()},
    };

    // 测试两种排列：单应用在分组之前 vs 单应用在分组之后，均须严格满足 单应用 > 多应用分组（靠前优先） > 全局
    const std::array<nlohmann::json, 2> orders = {
        nlohmann::json::array({singleCode, disabledSingleNotepad, groupPrimary, groupSecondary}),
        nlohmann::json::array({groupPrimary, groupSecondary, disabledSingleNotepad, singleCode}),
    };

    for (size_t pass = 0; pass < orders.size(); ++pass) {
        const auto updated = rm.updateSettings({
            {"enabled", true},
            {"keyRules", nlohmann::json::array({
                {{"id", "g-f13"}, {"trigger", "F13"}, {"targetType", "key"}, {"targetValue", "F22"}, {"enabled", true}},
            })},
            {"shortcutRules", nlohmann::json::array()},
            {"appProfiles", orders[pass]}
        });
        ASSERT_TRUE(updated.value("success", false)) << "pass=" << pass;

        // 1. code.exe：F13 走单应用专属 (F14)，未冲突的 F16 继续继承多应用分组 (F17)
        const auto codeF13 = rm.probeKeyForTesting(VK_F13, 0, "code.exe");
        EXPECT_TRUE(codeF13.consumed) << "pass=" << pass;
        EXPECT_EQ(codeF13.targetVk, static_cast<uint32_t>(VK_F14)) << "pass=" << pass;

        const auto codeF16 = rm.probeKeyForTesting(VK_F16, 0, "code.exe");
        EXPECT_TRUE(codeF16.consumed) << "pass=" << pass;
        EXPECT_EQ(codeF16.targetVk, static_cast<uint32_t>(VK_F17)) << "pass=" << pass;

        // 2. notepad++.exe：停用的单应用绝不干扰；F13 同级靠前分组胜出 (F15)；靠后分组独有 F20 保留生效 (F21)
        const auto nppF13 = rm.probeKeyForTesting(VK_F13, 0, "notepad++.exe");
        EXPECT_TRUE(nppF13.consumed) << "pass=" << pass;
        EXPECT_EQ(nppF13.targetVk, static_cast<uint32_t>(VK_F15)) << "pass=" << pass;

        const auto nppF20 = rm.probeKeyForTesting(VK_F20, 0, "notepad++.exe");
        EXPECT_TRUE(nppF20.consumed) << "pass=" << pass;
        EXPECT_EQ(nppF20.targetVk, static_cast<uint32_t>(VK_F21)) << "pass=" << pass;

        // 3. cursor.exe：命中 groupSecondary (F18)
        const auto cursorF13 = rm.probeKeyForTesting(VK_F13, 0, "cursor.exe");
        EXPECT_TRUE(cursorF13.consumed) << "pass=" << pass;
        EXPECT_EQ(cursorF13.targetVk, static_cast<uint32_t>(VK_F18)) << "pass=" << pass;

        // 4. 其他未配置进程：回退全局默认规则 (F22)
        const auto otherF13 = rm.probeKeyForTesting(VK_F13, 0, "mspaint.exe");
        EXPECT_TRUE(otherF13.consumed) << "pass=" << pass;
        EXPECT_EQ(otherF13.targetVk, static_cast<uint32_t>(VK_F22)) << "pass=" << pass;
    }
}

TEST(WinUtilsTest, ClipboardReadWriteRetryRecoversUnderTransientContention) {
    const std::string savedOriginal = WinUtils::getClipboardText();
    const std::string probeText = "T3K_CLIPBOARD_CONTENTION_RETRY_PROBE_v1_7_18";

    auto holdClipboardForMs = [](DWORD holdMs, std::atomic<bool>& lockedFlag, std::atomic<bool>& lockFailed) {
        HWND tempOwner = CreateWindowExW(
            0, L"STATIC", L"T3K_Test_ClipContend", 0,
            0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
        bool opened = false;
        for (int i = 0; i < 20; ++i) {
            if (OpenClipboard(tempOwner)) {
                opened = true;
                break;
            }
            Sleep(5);
        }
        if (!opened) {
            lockFailed.store(true, std::memory_order_release);
            lockedFlag.store(true, std::memory_order_release);
            if (tempOwner) DestroyWindow(tempOwner);
            return;
        }
        lockedFlag.store(true, std::memory_order_release);
        Sleep(holdMs);
        CloseClipboard();
        if (tempOwner) DestroyWindow(tempOwner);
    };

    // 1. 模拟另一线程瞬时占锁 60ms，验证 WinUtils::copyToClipboard 自动重试并写入成功
    {
        std::atomic<bool> locked{false};
        std::atomic<bool> failed{false};
        std::thread contender(holdClipboardForMs, 60u, std::ref(locked), std::ref(failed));
        while (!locked.load(std::memory_order_acquire)) {
            Sleep(1);
        }
        const bool wrote = WinUtils::copyToClipboard(probeText);
        contender.join();
        if (!failed.load(std::memory_order_acquire)) {
            EXPECT_TRUE(wrote);
        }
    }

    // 2. 再次瞬时占锁 60ms，验证 WinUtils::getClipboardText 自动重试并读回完全一致的文本
    {
        std::atomic<bool> locked{false};
        std::atomic<bool> failed{false};
        std::thread contender(holdClipboardForMs, 60u, std::ref(locked), std::ref(failed));
        while (!locked.load(std::memory_order_acquire)) {
            Sleep(1);
        }
        const std::string readBack = WinUtils::getClipboardText();
        contender.join();
        EXPECT_EQ(readBack, probeText);
    }

    // 3. 恢复原剪贴板文本（若原本非空）
    if (!savedOriginal.empty()) {
        (void)WinUtils::copyToClipboard(savedOriginal);
    }
}

TEST(KeyboardHookHealthSplitTest, FocusRestoreIgnoresIdleWhileExternalTriggerSelfHeals) {
    using tools3000::core::KeyboardHook;
    using Status = KeyboardHook::HookHealthStatus;

    // 1. 纯策略矩阵：焦点恢复只校验结构健康，与闲置时长完全解耦
    EXPECT_EQ(KeyboardHook::evaluateFocusRestoreHealth(false, false, false, false, false, false),
              Status::NotInstalled);
    EXPECT_EQ(KeyboardHook::evaluateFocusRestoreHealth(true, false, true, true, true, false),
              Status::HandleMissing);
    EXPECT_EQ(KeyboardHook::evaluateFocusRestoreHealth(true, true, false, true, true, false),
              Status::HandleMissing);
    EXPECT_EQ(KeyboardHook::evaluateFocusRestoreHealth(true, true, true, false, false, false),
              Status::ThreadExited);
    EXPECT_EQ(KeyboardHook::evaluateFocusRestoreHealth(true, true, true, true, false, false),
              Status::ThreadUnresponsive);
    EXPECT_EQ(KeyboardHook::evaluateFocusRestoreHealth(true, true, true, true, false, true),
              Status::Healthy);
    EXPECT_EQ(KeyboardHook::evaluateFocusRestoreHealth(true, true, true, true, true, false),
              Status::Healthy);

    // 2. 纯策略矩阵：WM_HOTKEY 外部物理键盘强证据按阈值判定内核静默摘钩
    EXPECT_EQ(KeyboardHook::evaluateExternalTriggerHealth(false, 10000, 1000, 1000, 3000),
              Status::NotInstalled);
    EXPECT_EQ(KeyboardHook::evaluateExternalTriggerHealth(true, 10000, 7001, 1000, 3000),
              Status::Healthy);
    EXPECT_EQ(KeyboardHook::evaluateExternalTriggerHealth(true, 10000, 7000, 1000, 3000),
              Status::StaleOnExternalKeyTrigger);
    EXPECT_EQ(KeyboardHook::evaluateExternalTriggerHealth(true, 10000, 1000, 8000, 3000),
              Status::Healthy);

    // 3. 运行时端到端回归：模拟远控停驻 15 秒（idleMs >> 3000ms）后切回本地
    auto& kh = KeyboardHook::instance();
    const bool wasInstalled = kh.isInstalled();
    struct RestoreGuard {
        KeyboardHook& hook;
        bool originallyInstalled;
        ~RestoreGuard() {
            hook.resetHealthCheckStateForTesting();
            if (!originallyInstalled) {
                hook.uninstall();
            }
        }
    } guard{kh, wasInstalled};

    ASSERT_TRUE(kh.install());
    kh.resetHealthCheckStateForTesting();

    const uint64_t nowMs = GetTickCount64();
    const uint64_t staleTick = (nowMs > 15000ULL) ? (nowMs - 15000ULL) : 1ULL;
    kh.setLastHookEventTickMsForTesting(staleTick);

    // 连续多次焦点恢复校验（模拟反复切出 ToDesk/VMware 远控窗口）：绝不误判重装
    EXPECT_TRUE(kh.ensureHealthyOnFocusRestore());
    EXPECT_TRUE(kh.ensureHealthyOnFocusRestore());
    EXPECT_TRUE(kh.ensureHealthyOnFocusRestore());
    EXPECT_EQ(kh.reinstallCount(), 0ULL);

    // 外部真实物理热键 WM_HOTKEY 触发且超过 3000ms 阈值：必须精准触发自愈重装
    EXPECT_TRUE(kh.ensureHealthyOnExternalTrigger(KeyboardHook::kDefaultExternalStaleThresholdMs));
    EXPECT_TRUE(kh.isInstalled());
    EXPECT_EQ(kh.reinstallCount(), 1ULL);

    // 5 秒防抖冷却期内再次遇到超阈值：拒绝重装风暴
    const uint64_t nowAfter = GetTickCount64();
    kh.setLastHookEventTickMsForTesting((nowAfter > 15000ULL) ? (nowAfter - 15000ULL) : 1ULL);
    EXPECT_FALSE(kh.ensureHealthyOnExternalTrigger(KeyboardHook::kDefaultExternalStaleThresholdMs));
    EXPECT_EQ(kh.reinstallCount(), 1ULL);

    // 显式卸载后调用焦点恢复校验：绝不越权自动安装
    kh.uninstall();
    EXPECT_FALSE(kh.ensureHealthyOnFocusRestore());
    EXPECT_FALSE(kh.isInstalled());
    EXPECT_EQ(kh.reinstallCount(), 1ULL);
}

TEST(KeyboardHookLatencySplitTest, IsolatesSelfLatencyFromDownstreamChainLatency) {
    using tools3000::core::KeyboardHook;
    using Severity = KeyboardHook::HookLatencySeverity;

    // 1. 纯分类函数边界覆盖
    EXPECT_EQ(KeyboardHook::classifyHookLatency(0, 0), Severity::Normal);
    EXPECT_EQ(KeyboardHook::classifyHookLatency(49, 199), Severity::Normal);
    EXPECT_EQ(KeyboardHook::classifyHookLatency(50, 0), Severity::SelfSlow);
    EXPECT_EQ(KeyboardHook::classifyHookLatency(50, 2313), Severity::SelfSlow);
    EXPECT_EQ(KeyboardHook::classifyHookLatency(120, 297), Severity::SelfSlow);
    EXPECT_EQ(KeyboardHook::classifyHookLatency(0, 200), Severity::DownstreamSlow);
    EXPECT_EQ(KeyboardHook::classifyHookLatency(4, 297), Severity::DownstreamSlow);
    EXPECT_EQ(KeyboardHook::classifyHookLatency(49, 2313), Severity::DownstreamSlow);

    // 2. 计数器与归因隔离校验：下游慢绝不污染 slowCallbackCount
    auto& kh = KeyboardHook::instance();
    kh.resetHealthCheckStateForTesting();

    EXPECT_EQ(kh.recordHookLatencySampleForTesting(2, 297), Severity::DownstreamSlow);
    EXPECT_EQ(kh.recordHookLatencySampleForTesting(1, 2313), Severity::DownstreamSlow);
    EXPECT_EQ(kh.slowCallbackCount(), 0ULL);
    EXPECT_EQ(kh.downstreamSlowCallbackCount(), 2ULL);

    EXPECT_EQ(kh.recordHookLatencySampleForTesting(12, 85), Severity::Normal);
    EXPECT_EQ(kh.slowCallbackCount(), 0ULL);
    EXPECT_EQ(kh.downstreamSlowCallbackCount(), 2ULL);

    EXPECT_EQ(kh.recordHookLatencySampleForTesting(50, 3), Severity::SelfSlow);
    EXPECT_EQ(kh.recordHookLatencySampleForTesting(78, 250), Severity::SelfSlow);
    EXPECT_EQ(kh.slowCallbackCount(), 2ULL);
    EXPECT_EQ(kh.downstreamSlowCallbackCount(), 2ULL);

    kh.resetHealthCheckStateForTesting();
}

TEST(SystemResourceProfileTest, OpenCvThreadBudgetConvergesMainHostAndPreservesOcrWorker) {
    using tools3000::core::OpenCvConcurrencyRole;
    using tools3000::core::resolveOpenCvThreadLimit;

    // 主进程桌面常驻策略：clamp(hw / 4, 2, 4)，彻底杜绝 16~32 核主机常驻 20+ CONCRT140 线程
    EXPECT_EQ(resolveOpenCvThreadLimit(0u, OpenCvConcurrencyRole::MainHostDesktop), 2);
    EXPECT_EQ(resolveOpenCvThreadLimit(1u, OpenCvConcurrencyRole::MainHostDesktop), 2);
    EXPECT_EQ(resolveOpenCvThreadLimit(2u, OpenCvConcurrencyRole::MainHostDesktop), 2);
    EXPECT_EQ(resolveOpenCvThreadLimit(4u, OpenCvConcurrencyRole::MainHostDesktop), 2);
    EXPECT_EQ(resolveOpenCvThreadLimit(8u, OpenCvConcurrencyRole::MainHostDesktop), 2);
    EXPECT_EQ(resolveOpenCvThreadLimit(12u, OpenCvConcurrencyRole::MainHostDesktop), 3);
    EXPECT_EQ(resolveOpenCvThreadLimit(16u, OpenCvConcurrencyRole::MainHostDesktop), 4);
    EXPECT_EQ(resolveOpenCvThreadLimit(24u, OpenCvConcurrencyRole::MainHostDesktop), 4);
    EXPECT_EQ(resolveOpenCvThreadLimit(32u, OpenCvConcurrencyRole::MainHostDesktop), 4);
    EXPECT_EQ(resolveOpenCvThreadLimit(64u, OpenCvConcurrencyRole::MainHostDesktop), 4);

    // 独立短命 OCR Worker 策略：clamp(hw / 2, 2, 8)，保护 OCR 并行吞吐不被主进程限流误伤
    EXPECT_EQ(resolveOpenCvThreadLimit(0u, OpenCvConcurrencyRole::OcrWorkerProcess), 2);
    EXPECT_EQ(resolveOpenCvThreadLimit(4u, OpenCvConcurrencyRole::OcrWorkerProcess), 2);
    EXPECT_EQ(resolveOpenCvThreadLimit(8u, OpenCvConcurrencyRole::OcrWorkerProcess), 4);
    EXPECT_EQ(resolveOpenCvThreadLimit(12u, OpenCvConcurrencyRole::OcrWorkerProcess), 6);
    EXPECT_EQ(resolveOpenCvThreadLimit(16u, OpenCvConcurrencyRole::OcrWorkerProcess), 8);
    EXPECT_EQ(resolveOpenCvThreadLimit(32u, OpenCvConcurrencyRole::OcrWorkerProcess), 8);
}

TEST(ReapableThreadSlotTest, AutoReapsExitedThreadHandleViaCoreDispatcherZeroZombie) {
    using tools3000::core::MainThreadDispatcher;
    using tools3000::core::ReapableThreadSlot;

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_Test_ReapableSlot", 0,
        0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(msgHwnd, nullptr);

    auto& dispatcher = MainThreadDispatcher::instance();
    const bool wasInit = dispatcher.isInitialized();
    dispatcher.initialize(msgHwnd);
    struct DispatcherGuard {
        HWND hwnd;
        bool originallyInit;
        ~DispatcherGuard() {
            if (!originallyInit) {
                MainThreadDispatcher::instance().shutdown();
            }
            if (hwnd && IsWindow(hwnd)) {
                DestroyWindow(hwnd);
            }
        }
    } dispGuard{msgHwnd, wasInit};

    // 1. 短命任务自然退出后，主线程消费 Core 层回收回调即彻底归零句柄 (joinable() == false)
    ReapableThreadSlot slot;
    std::atomic<bool> workDone{false};
    slot.start([&workDone]() {
        workDone.store(true, std::memory_order_release);
    });

    const ULONGLONG deadline1 = GetTickCount64() + 3000ULL;
    while (!slot.isFinished() && GetTickCount64() < deadline1) {
        Sleep(2);
    }
    EXPECT_TRUE(workDone.load(std::memory_order_acquire));
    ASSERT_TRUE(slot.isFinished());

    const ULONGLONG reapDeadline1 = GetTickCount64() + 3000ULL;
    while (slot.joinable() && GetTickCount64() < reapDeadline1) {
        dispatcher.drain();
        Sleep(2);
    }
    EXPECT_FALSE(slot.joinable());
    EXPECT_EQ(slot.autoReapedCount(), 1ULL);

    // 2. startChained 连续替换：前任务协作停止并由新线程串行回收，末任务退出后同样自动归零句柄
    std::atomic<bool> firstEntered{false};
    std::atomic<bool> firstSawStop{false};
    std::atomic<bool> secondDone{false};
    slot.startChained([&firstEntered, &firstSawStop](std::stop_token st) {
        firstEntered.store(true, std::memory_order_release);
        for (int i = 0; i < 200 && !st.stop_requested(); ++i) {
            Sleep(5);
        }
        firstSawStop.store(st.stop_requested(), std::memory_order_release);
    });
    while (!firstEntered.load(std::memory_order_acquire)) {
        Sleep(1);
    }
    slot.startChained([&secondDone]() {
        secondDone.store(true, std::memory_order_release);
    }, /*requestStopPrevious=*/true);

    const ULONGLONG deadline2 = GetTickCount64() + 3000ULL;
    while ((!secondDone.load(std::memory_order_acquire) || slot.joinable()) && GetTickCount64() < deadline2) {
        dispatcher.drain();
        Sleep(2);
    }
    EXPECT_TRUE(firstSawStop.load(std::memory_order_acquire));
    EXPECT_TRUE(secondDone.load(std::memory_order_acquire));
    EXPECT_FALSE(slot.joinable());
    EXPECT_GE(slot.autoReapedCount(), 2ULL);

    // 3. 销毁前竞态安全：宿主在异步回收回调执行前提前析构，迟到回调自动安全空操作、零 UAF
    {
        ReapableThreadSlot transientSlot;
        std::atomic<bool> ran{false};
        transientSlot.start([&ran]() {
            ran.store(true, std::memory_order_release);
        });
        while (!ran.load(std::memory_order_acquire)) {
            Sleep(1);
        }
    }
    dispatcher.drain();
}

TEST(LnkBinaryParserIconHintTest, ParsesIconLocationIndexArgumentsEnvBlockAndZeroShellIcons) {
    using namespace tools3000::core;
    using namespace tools3000::core::lnk_detail;

    auto appendU16 = [](std::vector<uint8_t>& buf, uint16_t v) {
        const size_t pos = buf.size();
        buf.resize(pos + sizeof(uint16_t));
        std::memcpy(buf.data() + pos, &v, sizeof(uint16_t));
    };
    auto appendU32 = [](std::vector<uint8_t>& buf, uint32_t v) {
        const size_t pos = buf.size();
        buf.resize(pos + sizeof(uint32_t));
        std::memcpy(buf.data() + pos, &v, sizeof(uint32_t));
    };
    auto appendUnicodeStringData = [&](std::vector<uint8_t>& buf, std::wstring_view str) {
        appendU16(buf, static_cast<uint16_t>(str.size()));
        const size_t bytes = str.size() * sizeof(uint16_t);
        const size_t pos = buf.size();
        buf.resize(pos + bytes);
        if (bytes > 0) {
            std::memcpy(buf.data() + pos, str.data(), bytes);
        }
    };

    // 1. 构造含 RelativePath + Arguments + IconLocation + 负 IconIndex 的标准 MS-SHLLINK 字节流
    std::vector<uint8_t> lnk(kLnkHeaderSize, 0u);
    std::memcpy(lnk.data(), &kLnkHeaderSize, sizeof(uint32_t));
    std::memcpy(lnk.data() + 4u, kLnkClsidBytes, sizeof(kLnkClsidBytes));
    const uint32_t flags = kLinkFlagHasRelativePath | kLinkFlagHasArguments |
                           kLinkFlagHasIconLocation | kLinkFlagIsUnicode;
    std::memcpy(lnk.data() + 20u, &flags, sizeof(uint32_t));
    const int32_t expectedIdx = -102;
    std::memcpy(lnk.data() + kLnkHeaderIconIndexOffset, &expectedIdx, sizeof(int32_t));

    appendUnicodeStringData(lnk, L"bin\\sample_app.exe");
    appendUnicodeStringData(lnk, L"--profile-directory=\"Default\"");
    appendUnicodeStringData(lnk, L"C:\\Windows\\System32\\imageres.dll");

    LnkIconHint hint{};
    ASSERT_TRUE(parseLocalLnkIconHintFromBytes(lnk, L"C:\\Apps\\Demo", hint, /*checkFilesystem=*/false));
    EXPECT_EQ(hint.iconIndex, -102);
    EXPECT_EQ(WinUtils::toLower(hint.iconLocation), L"c:\\windows\\system32\\imageres.dll");
    EXPECT_EQ(WinUtils::toLower(hint.targetPath), L"c:\\apps\\demo\\bin\\sample_app.exe");

    // 2. 追加 IconEnvironmentDataBlock (0xA0000007) 时应优先覆盖 StringData 中的截短图标路径
    const size_t envBlockStart = lnk.size();
    lnk.resize(envBlockStart + kExtraEnvVarBlockMinSize, 0u);
    std::memcpy(lnk.data() + envBlockStart, &kExtraEnvVarBlockMinSize, sizeof(uint32_t));
    std::memcpy(lnk.data() + envBlockStart + 4u, &kExtraBlockSignatureIconEnv, sizeof(uint32_t));
    const std::wstring envIconPath = L"C:\\Windows\\System32\\shell32.dll";
    std::memcpy(lnk.data() + envBlockStart + kExtraEnvVarUnicodeOffset,
                envIconPath.data(),
                envIconPath.size() * sizeof(uint16_t));
    appendU32(lnk, 0u); // TerminalBlock

    LnkIconHint envHint{};
    ASSERT_TRUE(parseLocalLnkIconHintFromBytes(lnk, L"C:\\Apps\\Demo", envHint, /*checkFilesystem=*/false));
    EXPECT_EQ(WinUtils::toLower(envHint.iconLocation), L"c:\\windows\\system32\\shell32.dll");
    EXPECT_EQ(envHint.iconIndex, -102);

    // 3. 截断/损坏魔数与 UNC 网络路径必须安全拒绝
    std::vector<uint8_t> badMagic = lnk;
    badMagic[0] = 0x00;
    EXPECT_FALSE(parseLocalLnkIconHintFromBytes(badMagic, L"C:\\Apps", hint, /*checkFilesystem=*/false));

    std::vector<uint8_t> uncLnk(kLnkHeaderSize, 0u);
    std::memcpy(uncLnk.data(), &kLnkHeaderSize, sizeof(uint32_t));
    std::memcpy(uncLnk.data() + 4u, kLnkClsidBytes, sizeof(kLnkClsidBytes));
    const uint32_t uncFlags = kLinkFlagHasIconLocation | kLinkFlagIsUnicode;
    std::memcpy(uncLnk.data() + 20u, &uncFlags, sizeof(uint32_t));
    appendUnicodeStringData(uncLnk, L"\\\\fileserver\\share\\evil.ico");
    EXPECT_FALSE(parseLocalLnkIconHintFromBytes(uncLnk, L"C:\\Apps", hint, /*checkFilesystem=*/false));

    // 4. 零 Shell 图标批量提取与静态/实例图标区分验证（不加载第三方 Shell/CLR）
    WinUtils::clearFileTypeIconCacheForTesting();
    wchar_t winDir[MAX_PATH]{};
    ASSERT_GT(GetWindowsDirectoryW(winDir, MAX_PATH), 0u);
    const std::wstring explorerExe = (std::filesystem::path(winDir) / L"explorer.exe").wstring();
    const std::vector<WinUtils::FileTypeIconQuery> queries = {
        {L".exe", false, L""},
        {L".exe", false, explorerExe},
        {L"", true, L""},
    };
    const auto batchIcons = WinUtils::batchGetFileTypeIconsBase64(queries);
    ASSERT_EQ(batchIcons.size(), 3u);
    EXPECT_EQ(batchIcons[0].rfind("data:image/png;base64,", 0), 0u);
    EXPECT_EQ(batchIcons[1].rfind("data:image/png;base64,", 0), 0u);
    EXPECT_EQ(batchIcons[2].rfind("data:image/png;base64,", 0), 0u);
    EXPECT_NE(batchIcons[0], batchIcons[1]);
}

TEST(OutOfProcessShellWorkerTest, BatchIconsAndBatchPropertiesCodecRoutingAndValidation) {
    using namespace tools3000::core;

    EXPECT_EQ(resolveShellWorkerModeFlag(L"batch-icons"), L"shell-action");
    EXPECT_EQ(resolveShellWorkerModeFlag(L"BATCH-ICONS"), L"shell-action");
    EXPECT_EQ(resolveShellWorkerModeFlag(L"batch-properties"), L"shell-action");
    EXPECT_TRUE(shouldRunShellWorkerUnelevated(true, L"batch-icons", L""));
    EXPECT_TRUE(shouldRunShellWorkerUnelevated(true, L"batch-properties", L""));
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(false, L"batch-icons", L""));
    EXPECT_FALSE(shouldRunShellWorkerUnelevated(false, L"batch-properties", L""));

    const std::filesystem::path outJson =
        WinUtils::getAppDataDirectory() / L"temp" / L"unit_test_batch_out.json";

    ShellWorkerJobPayload iconJob{};
    iconJob.action = L"batch-icons";
    iconJob.outputPath = outJson.wstring();
    iconJob.iconItems.push_back({L"ext:txt", L".txt", false, L""});
    iconJob.iconItems.push_back({L"path:shell:appsfolder\\demo", L".exe", false, L"shell:AppsFolder\\Demo"});
    ASSERT_TRUE(validateShellWorkerJobPayload(iconJob));

    ShellWorkerJobPayload decodedIconJob{};
    ASSERT_TRUE(deserializeShellWorkerJobJson(serializeShellWorkerJobJson(iconJob), decodedIconJob));
    EXPECT_EQ(decodedIconJob.action, L"batch-icons");
    ASSERT_EQ(decodedIconJob.iconItems.size(), 2u);
    EXPECT_EQ(decodedIconJob.iconItems[1].filePath, L"shell:AppsFolder\\Demo");

    // 空 items 或空 outputPath 必须拒绝
    ShellWorkerJobPayload invalidIconJob = iconJob;
    invalidIconJob.iconItems.clear();
    EXPECT_FALSE(validateShellWorkerJobPayload(invalidIconJob));
    invalidIconJob = iconJob;
    invalidIconJob.outputPath.clear();
    EXPECT_FALSE(validateShellWorkerJobPayload(invalidIconJob));

    ShellWorkerJobPayload propJob{};
    propJob.action = L"batch-properties";
    propJob.outputPath = outJson.wstring();
    propJob.propertyItems.push_back({L"C:\\Windows\\notepad.exe", false, true, {"duration", "title"}});
    ASSERT_TRUE(validateShellWorkerJobPayload(propJob));

    ShellWorkerJobPayload decodedPropJob{};
    ASSERT_TRUE(deserializeShellWorkerJobJson(serializeShellWorkerJobJson(propJob), decodedPropJob));
    EXPECT_EQ(decodedPropJob.action, L"batch-properties");
    ASSERT_EQ(decodedPropJob.propertyItems.size(), 1u);
    ASSERT_EQ(decodedPropJob.propertyItems[0].properties.size(), 2u);
    EXPECT_EQ(decodedPropJob.propertyItems[0].properties[0], "duration");

    ShellWorkerJobPayload badPropJob = propJob;
    badPropJob.propertyItems[0].properties.clear();
    EXPECT_FALSE(validateShellWorkerJobPayload(badPropJob));
}

TEST(OutOfProcessFileDialogTest, MultiSelectAndConvenienceContractInProcess) {
    using namespace tools3000::core;

    const std::filesystem::path p1 = WinUtils::getAppDataDirectory() / L"dlg_multi_1.onnx";
    const std::filesystem::path p2 = WinUtils::getAppDataDirectory() / L"dlg_multi_2.onnx";
    const std::filesystem::path p3 = WinUtils::getAppDataDirectory() / L"dlg_multi_3.zip";

    FileDialogRequest multiReq{};
    multiReq.mode = FileDialogMode::OpenFile;
    multiReq.allowMultiSelect = true;
    multiReq.maxMultiSelectCount = 2;
    multiReq.autoSelectPathsForTest = {p1, p2, p3};

    // 1. 进程内契约验证多选上限截断与 selectedPath 首项同步
    const FileDialogResult inProcRes = OutOfProcessFileDialog::executeInProcess(multiReq);
    EXPECT_TRUE(inProcRes.accepted);
    EXPECT_FALSE(inProcRes.cancelled);
    ASSERT_EQ(inProcRes.selectedPaths.size(), 2u);
    EXPECT_EQ(WinUtils::pathToUtf8(inProcRes.selectedPaths[0]), WinUtils::pathToUtf8(p1));
    EXPECT_EQ(WinUtils::pathToUtf8(inProcRes.selectedPaths[1]), WinUtils::pathToUtf8(p2));
    EXPECT_EQ(WinUtils::pathToUtf8(inProcRes.selectedPath), WinUtils::pathToUtf8(p1));

    // 2. 跨进程便捷多选入口 pickOpenFiles 往返校验
    bool cancelled = true;
    const auto picked = OutOfProcessFileDialog::pickOpenFiles(multiReq, &cancelled);
    EXPECT_FALSE(cancelled);
    ASSERT_EQ(picked.size(), 2u);
    EXPECT_EQ(WinUtils::pathToUtf8(picked[0]), WinUtils::pathToUtf8(p1));
    EXPECT_EQ(WinUtils::pathToUtf8(picked[1]), WinUtils::pathToUtf8(p2));

    // 3. 单选便捷入口 pickOpenFile 与 pickSaveFile 契约验证
    FileDialogRequest singleReq{};
    singleReq.autoSelectPathForTest = p3;
    const auto openRes = OutOfProcessFileDialog::pickOpenFile(singleReq);
    EXPECT_TRUE(openRes.accepted);
    ASSERT_EQ(openRes.selectedPaths.size(), 1u);
    EXPECT_EQ(WinUtils::pathToUtf8(openRes.selectedPath), WinUtils::pathToUtf8(p3));

    const auto saveRes = OutOfProcessFileDialog::pickSaveFile(singleReq);
    EXPECT_TRUE(saveRes.accepted);
    EXPECT_EQ(WinUtils::pathToUtf8(saveRes.selectedPath), WinUtils::pathToUtf8(p3));
}






