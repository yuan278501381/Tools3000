// ─────────────────────────────────────────────────────────────────────────────
// test_hotkey_conflict_v1722.inc — Issue #538 快捷键冲突闭环应对策略单元测试切片
//
// 覆盖范围：
//   1. HotkeyConflictAdvisor 进程指纹库溯源（主流三方软件 + Windows 系统保留键 + 离线零误报）
//   2. HotkeyConflictAdvisor 肌肉记忆优先替代键推荐（安全矩阵过滤、内部去重、外部探测过滤、兜底池）
//   3. HotkeyPolicy 强制钩子接管安全边界（绝对不可绕过 HardBlocked 与裸单字母/数字/空格/标点）
//   4. HotkeyManager + MessageBridge 单条强制钩子接管端到端闭环：
//      - 真实制造外部 RegisterHotKey 1409 冲突 -> hotkey.getAll 返回溯源与推荐替代键
//      - hotkey.setForceHook 开启接管 -> 持久化 /hotkeys/forceHookHotkeys -> 绕过 1409 并走高优钩子触发
//      - 100% 遵守 4 路挂起铁律（录制暂停 / 全屏游戏避让与单条豁免 / 应用黑名单 / 远控挂起）
//      - 模拟重启 syncForceHookHotkeysFromConfig 无损恢复接管
//      - 一键关闭强制钩子接管 -> 立即卸载底层钩子并回退普通 RegisterHotKey
// ─────────────────────────────────────────────────────────────────────────────

#include "core/hotkey/HotkeyConflictAdvisor.h"

#include <algorithm>
#include <atomic>
#include <filesystem>
#include <string>
#include <unordered_set>
#include <vector>

TEST(HotkeyConflictAdvisorTest, InfersThirdPartyProcessFingerprintsAndWindowsReserved) {
    using namespace tools3000::core;

    const auto mustParse = [](const char* s) {
        const auto parsed = HotkeyDef::fromString(s);
        EXPECT_TRUE(parsed.has_value()) << s;
        return parsed.value_or(HotkeyDef{});
    };

    // 1. 主流三方进程 × 默认键指纹精准命中（兼容大小写与完整路径）
    const std::vector<std::string> procs = {
        "QQ.exe",
        "C:\\Program Files\\Tencent\\WeChat\\WeChat.exe",
        "Snipaste.exe",
        "PixPin.exe",
        "ShareX.exe",
        "obs64.exe",
        "NVIDIA Share.exe",
        "RadeonSoftware.exe",
        "PowerToys.exe",
        "Everything.exe",
        "uTools.exe",
        "Listary.exe",
        "Code.exe",
        "cloudmusic.exe",
    };

    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Alt+A"), procs).find("QQ.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Alt+Z"), procs).find("QQ.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Alt+A"), procs).find("WeChat.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Alt+W"), procs).find("WeChat.exe"),
              std::string::npos);
    // 带左右侧别约束时仍可语义命中
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("LAlt+A"), procs).find("WeChat.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("F1"), procs).find("Snipaste.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("F3"), procs).find("Snipaste.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+1"), procs).find("PixPin.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+PrintScreen"), procs).find("ShareX.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("F9"), procs).find("obs64.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Alt+Z"), procs).find("NVIDIA Share.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Alt+F10"), procs).find("NVIDIA Share.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Shift+O"), procs).find("RadeonSoftware.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Win+Shift+T"), procs).find("PowerToys.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Alt+F"), procs).find("Everything.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Shift+P"), procs).find("Code.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Alt+Left"), procs).find("cloudmusic.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Double+Ctrl"), procs).find("Listary.exe"),
              std::string::npos);

    // 2. 独立微信新版 Weixin.exe 与 QQ 音乐进程精确区分
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Alt+A"), {"Weixin.exe"}).find("Weixin.exe"),
              std::string::npos);
    EXPECT_NE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Alt+P"), {"QQMusic.exe"}).find("QQMusic.exe"),
              std::string::npos);

    // 3. 目标三方进程未运行时绝不误报
    const std::vector<std::string> unrelatedProcs = {"notepad.exe", "explorer.exe"};
    EXPECT_TRUE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Alt+A"), unrelatedProcs).empty());
    EXPECT_TRUE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Alt+A"), unrelatedProcs).empty());
    EXPECT_TRUE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("F1"), unrelatedProcs).empty());
    EXPECT_TRUE(HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse("Ctrl+Shift+P"), unrelatedProcs).empty());

    // 4. Windows 系统保留快捷键无需特定三方进程即可兜底识别
    for (const char* sysKey : {"Win+V", "Win+Shift+S", "Win+E", "Win+D", "Win+L"}) {
        const std::string occ = HotkeyConflictAdvisor::inferSuspectedOccupant(mustParse(sysKey), {});
        EXPECT_FALSE(occ.empty()) << sysKey;
        EXPECT_NE(occ.find("Windows"), std::string::npos) << sysKey << " -> " << occ;
    }

    // 5. 空定义安全返回空字符串；轻量实机进程快照非空且全部小写去重
    EXPECT_TRUE(HotkeyConflictAdvisor::inferSuspectedOccupant(HotkeyDef{}, procs).empty());
    const auto liveProcs = HotkeyConflictAdvisor::snapshotRunningProcessNamesLower();
    EXPECT_FALSE(liveProcs.empty());
    std::unordered_set<std::string> uniq;
    for (const auto& p : liveProcs) {
        EXPECT_TRUE(uniq.insert(p).second) << "Duplicate process in snapshot: " << p;
        for (unsigned char c : p) {
            if (c < 128) {
                EXPECT_FALSE(std::isupper(c)) << "Expected lowercase exe name: " << p;
            }
        }
    }
}

TEST(HotkeyConflictAdvisorTest, SuggestsMuscleMemoryAlternativesWithSafetyAndConflictFiltering) {
    using namespace tools3000::core;

    const auto mustParse = [](const char* s) {
        const auto parsed = HotkeyDef::fromString(s);
        EXPECT_TRUE(parsed.has_value()) << s;
        return parsed.value_or(HotkeyDef{});
    };

    // 1. Alt+Space 冲突：保持 Space 主键肌肉记忆，优先推荐 Ctrl+Alt+Space / Alt+Shift+Space / Alt+Win+Space
    {
        const auto alts = HotkeyConflictAdvisor::suggestConflictFreeAlternatives(
            mustParse("Alt+Space"), {}, nullptr, 3);
        ASSERT_EQ(alts.size(), 3u);
        EXPECT_EQ(alts[0], "Ctrl+Alt+Space");
        EXPECT_EQ(alts[1], "Alt+Shift+Space");
        EXPECT_EQ(alts[2], "Alt+Win+Space");
    }

    // 2. 内部已占用（含带单侧修饰键等价项）与外部探针已占用组合必须被彻底过滤且不重复
    {
        const std::vector<HotkeyDef> internalUsed = {
            mustParse("LCtrl+Alt+Space"), // 等价覆盖 Ctrl+Alt+Space
            mustParse("Win+Alt+Space"),
        };
        const std::unordered_set<std::string> externalBusy = {
            "Alt+Shift+Space",
        };
        const auto alts = HotkeyConflictAdvisor::suggestConflictFreeAlternatives(
            mustParse("Alt+Space"),
            internalUsed,
            [&](const HotkeyDef& cand) { return externalBusy.contains(cand.toString()); },
            3);
        ASSERT_EQ(alts.size(), 3u);
        std::unordered_set<std::string> seen;
        for (const auto& alt : alts) {
            EXPECT_TRUE(seen.insert(alt).second) << "Duplicate suggestion: " << alt;
            EXPECT_NE(alt, "Alt+Space");
            EXPECT_NE(alt, "Ctrl+Alt+Space");
            EXPECT_NE(alt, "Alt+Shift+Space");
            EXPECT_NE(alt, "Win+Alt+Space");
            const auto parsed = HotkeyDef::fromString(alt);
            ASSERT_TRUE(parsed.has_value()) << alt;
            EXPECT_TRUE(parsed->isPermittedByPolicy(/*allowDangerousCommon=*/false)) << alt;
        }
        EXPECT_EQ(alts[0], "Ctrl+Shift+Space");
    }

    // 3. F1 裸单键冲突：优先保持 F1 主键并升级修饰键，若部分被占则顺延补齐
    {
        const std::vector<HotkeyDef> internalUsed = {mustParse("Alt+F1")};
        const auto alts = HotkeyConflictAdvisor::suggestConflictFreeAlternatives(
            mustParse("F1"), internalUsed, nullptr, 3);
        ASSERT_EQ(alts.size(), 3u);
        EXPECT_EQ(alts[0], "Ctrl+F1");
        EXPECT_EQ(alts[1], "Shift+F1");
        EXPECT_EQ(alts[2], "Ctrl+Alt+F1");
    }

    // 4. Ctrl+Shift+R（主流浏览器强制刷新冲突键）与 Win+Shift+S 等系统保留键不被抢先推荐
    {
        const auto alts = HotkeyConflictAdvisor::suggestConflictFreeAlternatives(
            mustParse("Alt+S"), {}, nullptr, 3);
        ASSERT_EQ(alts.size(), 3u);
        for (const auto& alt : alts) {
            EXPECT_NE(alt, "Win+Shift+S");
            EXPECT_NE(alt, "Ctrl+S");
            EXPECT_NE(alt, "S");
            const auto parsed = HotkeyDef::fromString(alt);
            ASSERT_TRUE(parsed.has_value());
            EXPECT_TRUE(parsed->isPermittedByPolicy(false)) << alt;
        }
    }

    // 5. Double+Ctrl 冲突 -> 推荐 Double+Alt / Double+Shift / Ctrl+Alt+Space
    {
        const auto alts = HotkeyConflictAdvisor::suggestConflictFreeAlternatives(
            mustParse("Double+Ctrl"), {}, nullptr, 3);
        ASSERT_EQ(alts.size(), 3u);
        EXPECT_EQ(alts[0], "Double+Alt");
        EXPECT_EQ(alts[1], "Double+Shift");
        EXPECT_EQ(alts[2], "Ctrl+Alt+Space");
    }

    // 6. 边界：空定义或 maxCount=0 安全返回空集合；同主键全被外部占用时启用终极兜底池
    EXPECT_TRUE(HotkeyConflictAdvisor::suggestConflictFreeAlternatives(HotkeyDef{}, {}, nullptr, 3).empty());
    EXPECT_TRUE(HotkeyConflictAdvisor::suggestConflictFreeAlternatives(mustParse("Alt+Space"), {}, nullptr, 0).empty());
    {
        const auto alts = HotkeyConflictAdvisor::suggestConflictFreeAlternatives(
            mustParse("Ctrl+Alt+Q"),
            {},
            [](const HotkeyDef& cand) { return cand.virtualKey == 'Q'; },
            3);
        ASSERT_EQ(alts.size(), 3u);
        for (const auto& alt : alts) {
            const auto parsed = HotkeyDef::fromString(alt);
            ASSERT_TRUE(parsed.has_value());
            EXPECT_NE(parsed->virtualKey, static_cast<UINT>('Q'));
            EXPECT_TRUE(parsed->isPermittedByPolicy(false));
        }
    }
}

TEST(HotkeyForceHookPolicyTest, SafetyBaselineBlocksHardBlockedAndBareKeys) {
    using namespace tools3000::core;

    // 常规组合键与安全功能键允许强制钩子接管
    EXPECT_TRUE(canUseForceHookOverride(MOD_CONTROL | MOD_ALT, 'A', false, false));
    EXPECT_TRUE(canUseForceHookOverride(MOD_ALT, 'A', false, false));
    EXPECT_TRUE(canUseForceHookOverride(0, VK_F1, false, false));
    EXPECT_TRUE(canUseForceHookOverride(MOD_CONTROL, 0, true, false));
    EXPECT_TRUE(shouldPreferForceHookBinding(true, MOD_CONTROL | MOD_ALT, 'A', false, false));
    EXPECT_FALSE(shouldPreferForceHookBinding(false, MOD_CONTROL | MOD_ALT, 'A', false, false));

    // OS 生命线 HardBlocked 即使 allowDangerousCommon=true 也绝对禁止
    EXPECT_FALSE(canUseForceHookOverride(MOD_WIN, 'L', false, true));
    EXPECT_FALSE(canUseForceHookOverride(MOD_CONTROL | MOD_ALT, VK_DELETE, false, true));
    EXPECT_FALSE(canUseForceHookOverride(MOD_ALT, VK_TAB, false, true));
    EXPECT_FALSE(canUseForceHookOverride(MOD_CONTROL | MOD_SHIFT, VK_ESCAPE, false, true));
    EXPECT_FALSE(canUseForceHookOverride(MOD_ALT, VK_F4, false, true));

    // 裸单字母/数字/空格/标点与保留虚键 0xE8/0xFC 绝对禁止
    EXPECT_FALSE(canUseForceHookOverride(0, 'A', false, true));
    EXPECT_FALSE(canUseForceHookOverride(0, '1', false, true));
    EXPECT_FALSE(canUseForceHookOverride(0, VK_SPACE, false, true));
    EXPECT_FALSE(canUseForceHookOverride(0, VK_OEM_1, false, true));
    EXPECT_FALSE(canUseForceHookOverride(MOD_CONTROL, 0xE8, false, true));
    EXPECT_FALSE(canUseForceHookOverride(MOD_CONTROL, 0xFC, false, true));
    EXPECT_FALSE(canUseForceHookOverride(0, 0, false, true));

    // 纯 Shift+字母 必须经二次确认才放行
    EXPECT_FALSE(canUseForceHookOverride(MOD_SHIFT, 'V', false, false));
    EXPECT_TRUE(canUseForceHookOverride(MOD_SHIFT, 'V', false, true));
}

TEST(HotkeyForceHookIntegrationTest, OverridesExternal1409PersistsRespectsSuspensionsAndRestores) {
    using namespace tools3000::core;

    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_issue538_conflict_forcehook_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tempCfgDir, ec);

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3kIssue538MsgWnd", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(msgHwnd, nullptr);

    HWND occupierHwnd = CreateWindowExW(
        0, L"STATIC", L"T3kIssue538ExternalOccupierWnd", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(occupierHwnd, nullptr);

    wchar_t prevInjectEnv[32]{};
    const bool hadPrevInjectEnv =
        (GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", prevInjectEnv,
                                 static_cast<DWORD>(std::size(prevInjectEnv))) > 0);
    SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", L"1");

    constexpr int kOccupierId = 0x7538;
    bool occupierRegistered = false;

    struct TestGuard {
        HWND msg = nullptr;
        HWND occ = nullptr;
        bool* occReg = nullptr;
        std::filesystem::path dir;
        bool hadEnv = false;
        std::wstring oldEnv;
        ~TestGuard() {
            if (occReg && *occReg && occ && IsWindow(occ)) {
                UnregisterHotKey(occ, kOccupierId);
                *occReg = false;
            }
            HotkeyManager::instance().shutdown();
            KeyboardHook::instance().clearCallbacks();
            KeyboardHook::instance().resetPhysicalModifierStateForTesting();
            KeyboardHook::instance().uninstall();
            MainThreadDispatcher::instance().shutdown();
            MessageBridge::instance().clearHandlers();
            ConfigManager::instance().shutdown();
            if (hadEnv) {
                SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", oldEnv.c_str());
            } else {
                SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", nullptr);
            }
            if (occ && IsWindow(occ)) DestroyWindow(occ);
            if (msg && IsWindow(msg)) DestroyWindow(msg);
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{msgHwnd, occupierHwnd, &occupierRegistered, tempCfgDir, hadPrevInjectEnv, prevInjectEnv};

    // 动态挑选一个当前机器空闲的常规双修饰组合键（非钩子兜底键）由独立窗口真实占位制造 1409 冲突
    const std::array<std::pair<UINT, UINT>, 6> candidates = {{
        {MOD_CONTROL | MOD_ALT, 'K'},
        {MOD_CONTROL | MOD_ALT, 'J'},
        {MOD_CONTROL | MOD_ALT, 'U'},
        {MOD_CONTROL | MOD_ALT, 'M'},
        {MOD_ALT | MOD_SHIFT,   'K'},
        {MOD_ALT | MOD_SHIFT,   'J'},
    }};
    HotkeyDef occupiedDef{};
    for (const auto& [mods, vk] : candidates) {
        if (RegisterHotKey(occupierHwnd, kOccupierId, mods | MOD_NOREPEAT, vk) != FALSE) {
            occupierRegistered = true;
            occupiedDef = HotkeyDef{static_cast<ModKey>(mods), vk, false, 0};
            break;
        }
    }
    ASSERT_TRUE(occupierRegistered) << "Failed to allocate a free test shortcut for external 1409 simulation";

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    MainThreadDispatcher::instance().initialize(msgHwnd);
    auto& hm = HotkeyManager::instance();
    hm.initialize(msgHwnd);
    auto& bridge = MessageBridge::instance();
    bridge.registerBuiltinHandlers();

    const std::string hkName = "__Issue538ExternalConflictTarget";
    const std::string hkHealthy = "__Issue538HealthyEntry";
    std::atomic<int> fireCount{0};
    auto triggerCb = [&]() { fireCount.fetch_add(1, std::memory_order_relaxed); };

    // 1. 常规注册遭遇外部 1409 冲突（不可静默劫持，须如实报错并产出替代建议）
    EXPECT_FALSE(hm.registerHotkey(hkName, occupiedDef, triggerCb));
    ASSERT_TRUE(hm.registerHotkey(hkHealthy, HotkeyDef{}, []() {}));

    const auto overviewBefore = bridge.invokeHandler("hotkey.getAll", nlohmann::json::object());
    ASSERT_TRUE(overviewBefore.is_array());
    bool checkedConflictRow = false;
    bool checkedHealthyRow = false;
    for (const auto& item : overviewBefore) {
        if (item.value("name", "") == hkName) {
            checkedConflictRow = true;
            EXPECT_TRUE(item.value("conflict", false));
            EXPECT_EQ(item.value("conflictType", ""), "external");
            EXPECT_FALSE(item.value("forceHook", true));
            EXPECT_TRUE(item.contains("suspectedOccupant") && item["suspectedOccupant"].is_string());
            ASSERT_TRUE(item.contains("suggestedAlternatives") && item["suggestedAlternatives"].is_array());
            EXPECT_GE(item["suggestedAlternatives"].size(), 1u);
            EXPECT_LE(item["suggestedAlternatives"].size(), 3u);
            for (const auto& altVal : item["suggestedAlternatives"]) {
                ASSERT_TRUE(altVal.is_string());
                const std::string altStr = altVal.get<std::string>();
                EXPECT_NE(altStr, occupiedDef.toString());
                const auto parsedAlt = HotkeyDef::fromString(altStr);
                ASSERT_TRUE(parsedAlt.has_value()) << altStr;
                EXPECT_TRUE(parsedAlt->isPermittedByPolicy(false)) << altStr;
            }
        } else if (item.value("name", "") == hkHealthy) {
            checkedHealthyRow = true;
            EXPECT_FALSE(item.value("conflict", true));
            EXPECT_FALSE(item.value("forceHook", true));
            EXPECT_FALSE(item.contains("suggestedAlternatives"));
        }
    }
    EXPECT_TRUE(checkedConflictRow);
    EXPECT_TRUE(checkedHealthyRow);

    // 2. 通过 hotkey.setForceHook 开启单条强制钩子接管 -> 绕过 1409 并持久化 /hotkeys/forceHookHotkeys
    const auto enableResp = bridge.invokeHandler("hotkey.setForceHook", {
        {"name", hkName},
        {"enabled", true}
    });
    ASSERT_TRUE(enableResp.value("success", false)) << enableResp.dump();
    EXPECT_TRUE(enableResp.value("forceHook", false));
    EXPECT_TRUE(enableResp.value("registered", false));
    EXPECT_FALSE(enableResp.value("conflict", true));
    EXPECT_EQ(enableResp.value("conflictType", ""), "none");

    const auto persisted = ConfigManager::instance().get<nlohmann::json>(
        std::string(kForceHookHotkeysConfigKey), nlohmann::json::array());
    ASSERT_TRUE(persisted.is_array());
    EXPECT_TRUE(std::ranges::any_of(persisted, [&](const nlohmann::json& v) {
        return v.is_string() && v.get<std::string>() == hkName;
    }));

    // 3. 辅助派发函数：通过 KeyboardHook 受控测试注入验证高优钩子触发与 4 路挂起守卫
    auto& kh = KeyboardHook::instance();
    auto pumpMsgs = []() {
        MSG m{};
        while (PeekMessageW(&m, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        MainThreadDispatcher::instance().drain();
    };
    auto pressOccupiedChord = [&]() {
        kh.resetPhysicalModifierStateForTesting();
        const UINT mods = static_cast<UINT>(occupiedDef.modifiers);
        if (mods & MOD_CONTROL) ASSERT_TRUE(kh.injectTestKeyEvent(VK_LCONTROL, 0x1D, false));
        if (mods & MOD_ALT)     ASSERT_TRUE(kh.injectTestKeyEvent(VK_LMENU, 0x38, false));
        if (mods & MOD_SHIFT)   ASSERT_TRUE(kh.injectTestKeyEvent(VK_LSHIFT, 0x2A, false));
        ASSERT_TRUE(kh.injectTestKeyEvent(occupiedDef.virtualKey, 0x25, false));
        ASSERT_TRUE(kh.injectTestKeyEvent(occupiedDef.virtualKey, 0x25, true));
        if (mods & MOD_SHIFT)   ASSERT_TRUE(kh.injectTestKeyEvent(VK_LSHIFT, 0x2A, true));
        if (mods & MOD_ALT)     ASSERT_TRUE(kh.injectTestKeyEvent(VK_LMENU, 0x38, true));
        if (mods & MOD_CONTROL) ASSERT_TRUE(kh.injectTestKeyEvent(VK_LCONTROL, 0x1D, true));
        pumpMsgs();
    };

    auto findEntry = [&]() -> std::optional<HotkeyEntry> {
        for (const auto& e : hm.getAllHotkeys()) {
            if (e.name == hkName) return e;
        }
        return std::nullopt;
    };

    // 3a. 正常态下强制钩子接管可成功触发回调
    {
        const auto e = findEntry();
        ASSERT_TRUE(e.has_value());
        EXPECT_TRUE(e->registered);
        EXPECT_TRUE(e->useHook);
        EXPECT_TRUE(e->forceHook);
        EXPECT_FALSE(e->conflict);
    }
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 1);

    // 3b. 录制暂停态 setPaused(true)：严守挂起绝不触发，恢复后重挂
    hm.setPaused(true);
    {
        const auto e = findEntry();
        ASSERT_TRUE(e.has_value());
        EXPECT_TRUE(e->suspendedByPause);
        EXPECT_FALSE(e->useHook);
    }
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 1);
    hm.setPaused(false);
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 2);

    // 3c. 全屏游戏 StrictAll 避让：严守挂起绝不触发；开启单条全屏豁免后放行；取消后恢复挂起
    hm.setFullscreenSuspendScope(FullscreenSuspendScope::StrictAll);
    {
        const auto e = findEntry();
        ASSERT_TRUE(e.has_value());
        EXPECT_TRUE(e->suspendedByFullscreen);
        EXPECT_FALSE(e->useHook);
    }
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 2);

    hm.setHotkeyUserFullscreenExempt(hkName, true);
    {
        const auto e = findEntry();
        ASSERT_TRUE(e.has_value());
        EXPECT_FALSE(e->suspendedByFullscreen);
        EXPECT_TRUE(e->useHook);
    }
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 3);

    hm.setHotkeyUserFullscreenExempt(hkName, false);
    hm.setFullscreenSuspendScope(FullscreenSuspendScope::None);
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 4);

    // 3d. 应用黑名单排除：前台命中排除进程时卸载钩子绝不触发，离开后自动恢复
    hm.setHotkeyExcludedApps(hkName, {"notepad.exe"});
    hm.updateForegroundProcess("notepad.exe");
    {
        const auto e = findEntry();
        ASSERT_TRUE(e.has_value());
        EXPECT_TRUE(e->suspendedByApp);
        EXPECT_FALSE(e->useHook);
    }
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 4);
    hm.updateForegroundProcess("explorer.exe");
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 5);

    // 3e. 远控桌面挂起：严守让位绝不触发，退出远控后自动恢复
    hm.setRemoteSuspended(true);
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 5);
    hm.setRemoteSuspended(false);
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 6);

    // 4. 模拟重启后从 /hotkeys/forceHookHotkeys 重载：在外部仍占 1409 情况下自动无冲突接管
    hm.shutdown();
    hm.initialize(msgHwnd);
    hm.syncForceHookHotkeysFromConfig();
    EXPECT_TRUE(hm.isForceHookHotkey(hkName));
    EXPECT_TRUE(hm.registerHotkey(hkName, occupiedDef, triggerCb));
    {
        const auto e = findEntry();
        ASSERT_TRUE(e.has_value());
        EXPECT_TRUE(e->registered);
        EXPECT_TRUE(e->useHook);
        EXPECT_TRUE(e->forceHook);
        EXPECT_FALSE(e->conflict);
    }
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 7);

    // 5. 一键关闭强制钩子接管：立即卸载底层钩子、清空持久化并回退普通 RegisterHotKey（如实恢复外部冲突）
    const auto disableResp = bridge.invokeHandler("hotkey.setForceHook", {
        {"name", hkName},
        {"enabled", false}
    });
    ASSERT_TRUE(disableResp.value("success", false)) << disableResp.dump();
    EXPECT_FALSE(disableResp.value("forceHook", true));
    EXPECT_FALSE(disableResp.value("registered", true));
    EXPECT_TRUE(disableResp.value("conflict", false));
    EXPECT_EQ(disableResp.value("conflictType", ""), "external");
    {
        const auto e = findEntry();
        ASSERT_TRUE(e.has_value());
        EXPECT_FALSE(e->forceHook);
        EXPECT_FALSE(e->useHook);
        EXPECT_TRUE(e->conflict);
    }
    pressOccupiedChord();
    EXPECT_EQ(fireCount.load(), 7); // 钩子已彻底卸载，绝不残留触发

    // 6. 释放外部窗口占位后，reconcileHotkeys 正常以标准 RegisterHotKey 夺回
    ASSERT_TRUE(UnregisterHotKey(occupierHwnd, kOccupierId) != FALSE);
    occupierRegistered = false;
    const auto recSummary = hm.reconcileHotkeys("test_release", false);
    EXPECT_GE(recSummary.recovered, 1u);
    {
        const auto e = findEntry();
        ASSERT_TRUE(e.has_value());
        EXPECT_TRUE(e->registered);
        EXPECT_FALSE(e->useHook);
        EXPECT_FALSE(e->forceHook);
        EXPECT_FALSE(e->conflict);
    }
}
