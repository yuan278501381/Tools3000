// ─────────────────────────────────────────────────────────────────────────────
// test_remapper_fullscreen_v1722.inc — #537 全屏游戏单键/组合键改键精准豁免防回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(KeyboardRemapperFullscreenExemptV1722Test, GlobalRulesYieldByDefaultAndExemptRulesFireInFullscreen) {
    using tools3000::keyboard_remapper::KeyboardRemapper;
    using tools3000::keyboard_remapper::REMAP_MOD_ALT;

    auto& remapper = KeyboardRemapper::instance();
    const auto savedSettings = remapper.getSettingsJson();
    struct RemapperStateGuard {
        KeyboardRemapper& ref;
        nlohmann::json snapshot;
        ~RemapperStateGuard() {
            ref.setFullscreenSuspended(false);
            ref.updateSettings(snapshot);
        }
    } guard{remapper, savedSettings};

    // 1. 铁律 1 零回归：普通全局规则未勾选 allowInFullscreen 时，全屏挂起态 100% 避让
    const nlohmann::json defaultGlobalCfg = {
        {"enabled", true},
        {"excludedApps", nlohmann::json::array()},
        {"passthroughShortcuts", nlohmann::json::array()},
        {"keyRules", nlohmann::json::array({
            {
                {"id", "fs-global-f6-default"},
                {"trigger", "F6"},
                {"targetType", "key"},
                {"targetValue", "MediaPlayPause"},
                {"label", "PlayPause"},
                {"enabled", true},
            }
        })},
        {"shortcutRules", nlohmann::json::array()},
        {"capsLayer", {
            {"enabled", false},
            {"tapAction", "toggle_caps"},
            {"shiftCapsTogglesNative", true},
            {"rules", nlohmann::json::array()},
        }},
        {"appProfiles", nlohmann::json::array()},
    };
    const auto resDefault = remapper.updateSettings(defaultGlobalCfg);
    ASSERT_TRUE(resDefault.value("success", false));
    EXPECT_FALSE(remapper.hasFullscreenAllowedRules());

    remapper.setFullscreenSuspended(true);
    const auto probeDefaultFs = remapper.probeKeyForTesting(VK_F6, 0, "valorant.exe");
    EXPECT_FALSE(probeDefaultFs.consumed);

    // 切出全屏后自动恢复
    remapper.setFullscreenSuspended(false);
    const auto probeDefaultDesk = remapper.probeKeyForTesting(VK_F6, 0, "notepad.exe");
    EXPECT_TRUE(probeDefaultDesk.consumed);
    EXPECT_EQ(probeDefaultDesk.targetVk, static_cast<uint32_t>(VK_MEDIA_PLAY_PAUSE));

    // 2. 铁律 2 精准豁免：F6 -> MediaPlayPause 与 Alt+P -> MediaNext 开启 allowInFullscreen，
    //    同屏未豁免的 F5 -> Delete 依然保持避让；且配置归一化往返完整保留 allowInFullscreen=true
    const nlohmann::json exemptCfg = {
        {"enabled", true},
        {"excludedApps", nlohmann::json::array({"blockedgame.exe"})},
        {"passthroughShortcuts", nlohmann::json::array()},
        {"keyRules", nlohmann::json::array({
            {
                {"id", "fs-global-f6-exempt"},
                {"trigger", "F6"},
                {"targetType", "key"},
                {"targetValue", "MediaPlayPause"},
                {"label", "PlayPause"},
                {"enabled", true},
                {"allowInFullscreen", true},
            },
            {
                {"id", "fs-global-f5-yield"},
                {"trigger", "F5"},
                {"targetType", "key"},
                {"targetValue", "Delete"},
                {"label", "Del"},
                {"enabled", true},
            }
        })},
        {"shortcutRules", nlohmann::json::array({
            {
                {"id", "fs-sc-alt-p-exempt"},
                {"trigger", "Alt+P"},
                {"targetType", "key"},
                {"targetValue", "MediaNext"},
                {"label", "Next"},
                {"enabled", true},
                {"allowInFullscreen", true},
            }
        })},
        {"capsLayer", {
            {"enabled", false},
            {"tapAction", "toggle_caps"},
            {"shiftCapsTogglesNative", true},
            {"rules", nlohmann::json::array()},
        }},
        {"appProfiles", nlohmann::json::array()},
    };
    const auto resExempt = remapper.updateSettings(exemptCfg);
    ASSERT_TRUE(resExempt.value("success", false));
    EXPECT_TRUE(remapper.hasFullscreenAllowedRules());

    // 校验归一化持久化保留 allowInFullscreen 标志
    const auto persisted = remapper.getSettingsJson();
    ASSERT_EQ(persisted["keyRules"].size(), 2u);
    EXPECT_TRUE(persisted["keyRules"][0].value("allowInFullscreen", false));
    EXPECT_FALSE(persisted["keyRules"][1].value("allowInFullscreen", false));
    ASSERT_EQ(persisted["shortcutRules"].size(), 1u);
    EXPECT_TRUE(persisted["shortcutRules"][0].value("allowInFullscreen", false));

    remapper.setFullscreenSuspended(true);
    const auto probeF6Fs = remapper.probeKeyForTesting(VK_F6, 0, "valorant.exe");
    EXPECT_TRUE(probeF6Fs.consumed);
    EXPECT_EQ(probeF6Fs.targetVk, static_cast<uint32_t>(VK_MEDIA_PLAY_PAUSE));

    const auto probeAltPFs = remapper.probeKeyForTesting('P', REMAP_MOD_ALT, "valorant.exe");
    EXPECT_TRUE(probeAltPFs.consumed);
    EXPECT_EQ(probeAltPFs.targetVk, static_cast<uint32_t>(VK_MEDIA_NEXT_TRACK));

    const auto probeF5Fs = remapper.probeKeyForTesting(VK_F5, 0, "valorant.exe");
    EXPECT_FALSE(probeF5Fs.consumed);

    // 排除应用优先级高于全屏豁免
    const auto probeBlockedFs = remapper.probeKeyForTesting(VK_F6, 0, "blockedgame.exe");
    EXPECT_FALSE(probeBlockedFs.consumed);

    // 3. 铁律 3 分应用专属规则天然全屏生效（无需显式设置 allowInFullscreen）
    const nlohmann::json perAppCfg = {
        {"enabled", true},
        {"excludedApps", nlohmann::json::array()},
        {"passthroughShortcuts", nlohmann::json::array()},
        {"keyRules", nlohmann::json::array({
            {
                {"id", "fs-global-f6-default"},
                {"trigger", "F6"},
                {"targetType", "key"},
                {"targetValue", "VolumeMute"},
                {"label", "Mute"},
                {"enabled", true},
            }
        })},
        {"shortcutRules", nlohmann::json::array()},
        {"capsLayer", {
            {"enabled", false},
            {"tapAction", "toggle_caps"},
            {"shiftCapsTogglesNative", true},
            {"rules", nlohmann::json::array()},
        }},
        {"appProfiles", nlohmann::json::array({
            {
                {"id", "prof-elden"},
                {"name", "Elden Ring"},
                {"processName", "eldenring.exe"},
                {"processNames", nlohmann::json::array({"eldenring.exe"})},
                {"enabled", true},
                {"keyRules", nlohmann::json::array({
                    {
                        {"id", "prof-f7"},
                        {"trigger", "F7"},
                        {"targetType", "key"},
                        {"targetValue", "MediaPlayPause"},
                        {"label", "GameMusic"},
                        {"enabled", true},
                    }
                })},
                {"shortcutRules", nlohmann::json::array()},
                {"capsRules", nlohmann::json::array()},
            }
        })},
    };
    const auto resPerApp = remapper.updateSettings(perAppCfg);
    ASSERT_TRUE(resPerApp.value("success", false));
    EXPECT_TRUE(remapper.hasFullscreenAllowedRules());

    remapper.setFullscreenSuspended(true);
    const auto probeEldenF7 = remapper.probeKeyForTesting(VK_F7, 0, "eldenring.exe");
    EXPECT_TRUE(probeEldenF7.consumed);
    EXPECT_EQ(probeEldenF7.targetVk, static_cast<uint32_t>(VK_MEDIA_PLAY_PAUSE));

    const auto probeOtherGameF7 = remapper.probeKeyForTesting(VK_F7, 0, "cs2.exe");
    EXPECT_FALSE(probeOtherGameF7.consumed);

    // 全局未豁免 F6 在 eldenring.exe 全屏时依然避让
    const auto probeEldenF6 = remapper.probeKeyForTesting(VK_F6, 0, "eldenring.exe");
    EXPECT_FALSE(probeEldenF6.consumed);
}
