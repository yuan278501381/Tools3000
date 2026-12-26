// ─────────────────────────────────────────────────────────────────────────────
// test_auto_theme_v1722.inc — 自动深浅色主题调度引擎 (Issue #535 克制 MVP) 单元测试切片
//
// 安全隔离铁律：
//   所有涉及调度器执行的用例均开启 dryRun / SystemThemeHooks 替身与临时隔离 ConfigManager，
//   100% 保证单测与 CI 绝不改写宿主真实 HKCU 注册表、绝不触发 HWND_BROADCAST 桌面闪屏！
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/AutoThemeScheduler.h"

#include <cmath>
#include <filesystem>
#include <limits>
#include <unordered_set>

TEST(AutoThemeSchedulerTest, HhMmParsingAndFormattingBoundaries) {
    using namespace tools3000::core;

    EXPECT_EQ(parseAutoThemeHhMm("00:00"), 0);
    EXPECT_EQ(parseAutoThemeHhMm("7:05"), 7 * 60 + 5);
    EXPECT_EQ(parseAutoThemeHhMm("07:00"), 420);
    EXPECT_EQ(parseAutoThemeHhMm("19:00"), 1140);
    EXPECT_EQ(parseAutoThemeHhMm("23:59"), 1439);
    EXPECT_EQ(parseAutoThemeHhMm(" 08:30 "), 510);

    EXPECT_FALSE(parseAutoThemeHhMm("").has_value());
    EXPECT_FALSE(parseAutoThemeHhMm("24:00").has_value());
    EXPECT_FALSE(parseAutoThemeHhMm("12:60").has_value());
    EXPECT_FALSE(parseAutoThemeHhMm("-1:00").has_value());
    EXPECT_FALSE(parseAutoThemeHhMm("7:5").has_value());
    EXPECT_FALSE(parseAutoThemeHhMm("07:00:00").has_value());
    EXPECT_FALSE(parseAutoThemeHhMm("ab:cd").has_value());

    EXPECT_EQ(formatAutoThemeHhMm(0), "00:00");
    EXPECT_EQ(formatAutoThemeHhMm(420), "07:00");
    EXPECT_EQ(formatAutoThemeHhMm(1439), "23:59");
    EXPECT_EQ(formatAutoThemeHhMm(1440), "00:00");
    EXPECT_EQ(formatAutoThemeHhMm(-15), "23:45");
}

TEST(AutoThemeSchedulerTest, BuiltinCityPresetsAreCompleteAndUnique) {
    using namespace tools3000::core;

    const auto& cities = builtinAutoThemeCityPresets();
    ASSERT_EQ(cities.size(), 16u);

    std::unordered_set<std::string> ids;
    for (const auto& c : cities) {
        EXPECT_TRUE(ids.insert(c.id).second) << "Duplicate city preset id: " << c.id;
        EXPECT_TRUE(c.nameZh != nullptr && c.nameZh[0] != '\0');
        EXPECT_TRUE(c.nameEn != nullptr && c.nameEn[0] != '\0');
        EXPECT_GE(c.latitude, -90.0);
        EXPECT_LE(c.latitude, 90.0);
        EXPECT_GE(c.longitude, -180.0);
        EXPECT_LE(c.longitude, 180.0);
    }

    const auto* beijing = findAutoThemeCityPreset("BEIJING");
    ASSERT_NE(beijing, nullptr);
    EXPECT_NEAR(beijing->latitude, 39.9042, 1e-4);
    EXPECT_NEAR(beijing->longitude, 116.4074, 1e-4);

    const auto* sydney = findAutoThemeCityPreset("sydney");
    ASSERT_NE(sydney, nullptr);
    EXPECT_LT(sydney->latitude, 0.0);

    const auto* ny = findAutoThemeCityPreset("new_york");
    ASSERT_NE(ny, nullptr);
    EXPECT_LT(ny->longitude, 0.0);

    EXPECT_EQ(findAutoThemeCityPreset("custom"), nullptr);
    EXPECT_EQ(findAutoThemeCityPreset("unknown_city"), nullptr);
}

TEST(AutoThemeSchedulerTest, NoaaSunTimesAccuracyAcrossHemispheresAndPolarBoundaries) {
    using namespace tools3000::core;

    // 1. 北半球东经：北京 (39.9042°N, 116.4074°E, UTC+8 = +480)
    {
        const auto summer = computeLocalSunTimes(2026, 6, 21, 39.9042, 116.4074, 480);
        ASSERT_TRUE(summer.valid);
        EXPECT_FALSE(summer.polarDayOrNight);
        EXPECT_EQ(summer.polarState, PolarState::Normal);
        // 北京夏至日出约 04:45，日落约 19:46（容差 ±5 分钟）
        EXPECT_GE(summer.sunriseMinute, 4 * 60 + 40);
        EXPECT_LE(summer.sunriseMinute, 4 * 60 + 52);
        EXPECT_GE(summer.sunsetMinute, 19 * 60 + 40);
        EXPECT_LE(summer.sunsetMinute, 19 * 60 + 52);

        const auto winter = computeLocalSunTimes(2026, 12, 21, 39.9042, 116.4074, 480);
        ASSERT_TRUE(winter.valid);
        EXPECT_FALSE(winter.polarDayOrNight);
        // 北京冬至日出约 07:33，日落约 16:53
        EXPECT_GE(winter.sunriseMinute, 7 * 60 + 27);
        EXPECT_LE(winter.sunriseMinute, 7 * 60 + 40);
        EXPECT_GE(winter.sunsetMinute, 16 * 60 + 47);
        EXPECT_LE(winter.sunsetMinute, 17 * 60 + 0);
        EXPECT_GT(summer.sunsetMinute - summer.sunriseMinute,
                  winter.sunsetMinute - winter.sunriseMinute + 300);

        const auto equinox = computeLocalSunTimes(2026, 3, 20, 39.9042, 116.4074, 480);
        ASSERT_TRUE(equinox.valid);
        EXPECT_GE(equinox.sunriseMinute, 6 * 60 + 12);
        EXPECT_LE(equinox.sunriseMinute, 6 * 60 + 24);
        EXPECT_GE(equinox.sunsetMinute, 18 * 60 + 20);
        EXPECT_LE(equinox.sunsetMinute, 18 * 60 + 34);
    }

    // 2. 南半球季节反转：悉尼 (-33.8688°S, 151.2093°E)
    {
        const auto juneWinter = computeLocalSunTimes(2026, 6, 21, -33.8688, 151.2093, 600);
        ASSERT_TRUE(juneWinter.valid);
        EXPECT_FALSE(juneWinter.polarDayOrNight);
        // 悉尼 6 月冬季：日出约 07:00，日落约 16:54，昼长不足 10 小时
        EXPECT_GE(juneWinter.sunriseMinute, 6 * 60 + 53);
        EXPECT_LE(juneWinter.sunriseMinute, 7 * 60 + 7);
        EXPECT_GE(juneWinter.sunsetMinute, 16 * 60 + 47);
        EXPECT_LE(juneWinter.sunsetMinute, 17 * 60 + 2);

        const auto decSummerDst = computeLocalSunTimes(2026, 12, 21, -33.8688, 151.2093, 660);
        ASSERT_TRUE(decSummerDst.valid);
        EXPECT_FALSE(decSummerDst.polarDayOrNight);
        // 悉尼 12 月夏令时 (UTC+11)：日出约 05:40，日落约 20:06，昼长超 14 小时
        EXPECT_GE(decSummerDst.sunriseMinute, 5 * 60 + 34);
        EXPECT_LE(decSummerDst.sunriseMinute, 5 * 60 + 48);
        EXPECT_GE(decSummerDst.sunsetMinute, 19 * 60 + 58);
        EXPECT_LE(decSummerDst.sunsetMinute, 20 * 60 + 14);
    }

    // 3. 西半球负经度与负时区偏移：纽约 (40.7128°N, -74.0060°W, 夏令时 UTC-4 = -240)
    {
        const auto nySummer = computeLocalSunTimes(2026, 6, 21, 40.7128, -74.0060, -240);
        ASSERT_TRUE(nySummer.valid);
        EXPECT_FALSE(nySummer.polarDayOrNight);
        // 纽约夏至 EDT：日出约 05:25，日落约 20:31
        EXPECT_GE(nySummer.sunriseMinute, 5 * 60 + 18);
        EXPECT_LE(nySummer.sunriseMinute, 5 * 60 + 32);
        EXPECT_GE(nySummer.sunsetMinute, 20 * 60 + 24);
        EXPECT_LE(nySummer.sunsetMinute, 20 * 60 + 38);
    }

    // 4. 赤道低纬度：新加坡 (1.3521°N, 103.8198°E, UTC+8 = +480)
    {
        const auto sg = computeLocalSunTimes(2026, 6, 21, 1.3521, 103.8198, 480);
        ASSERT_TRUE(sg.valid);
        EXPECT_FALSE(sg.polarDayOrNight);
        const int daylightMin = sg.sunsetMinute - sg.sunriseMinute;
        EXPECT_GE(daylightMin, 11 * 60 + 50);
        EXPECT_LE(daylightMin, 12 * 60 + 25);
    }

    // 5. 高纬度极昼与极夜边界（朗伊尔城 78.22°N, 15.65°E）：零 NaN、安全回退固定时段
    {
        const auto polarDay = computeLocalSunTimes(2026, 6, 21, 78.22, 15.65, 120);
        ASSERT_TRUE(polarDay.valid);
        EXPECT_TRUE(polarDay.polarDayOrNight);
        EXPECT_EQ(polarDay.polarState, PolarState::PolarDay);
        EXPECT_TRUE(std::isfinite(polarDay.solarNoonMinute));

        const auto polarNight = computeLocalSunTimes(2026, 12, 21, 78.22, 15.65, 60);
        ASSERT_TRUE(polarNight.valid);
        EXPECT_TRUE(polarNight.polarDayOrNight);
        EXPECT_EQ(polarNight.polarState, PolarState::PolarNight);
        EXPECT_TRUE(std::isfinite(polarNight.solarNoonMinute));

        // 极点纬度 ±90° 零除零安全
        const auto northPole = computeLocalSunTimes(2026, 6, 21, 90.0, 0.0, 0);
        EXPECT_TRUE(northPole.valid);
        EXPECT_TRUE(northPole.polarDayOrNight);
        EXPECT_EQ(northPole.polarState, PolarState::PolarDay);

        // 决策评估在极昼/极夜时必须安全回退至 lightTime / darkTime
        AutoThemeConfig cfg{};
        cfg.enabled = true;
        cfg.mode = AutoThemeMode::Sun;
        cfg.lightTime = "08:00";
        cfg.darkTime = "20:00";
        cfg.cityId = "custom";
        cfg.latitude = 78.22;
        cfg.longitude = 15.65;

        const auto evalDay = evaluateAutoThemeSchedule(cfg, AutoThemeLocalDateTime{2026, 6, 21, 14, 0, 120});
        EXPECT_TRUE(evalDay.polarDayOrNight);
        EXPECT_EQ(evalDay.polarState, PolarState::PolarDay);
        EXPECT_EQ(evalDay.todaySunrise, "");
        EXPECT_EQ(evalDay.todaySunset, "");
        EXPECT_EQ(evalDay.effectiveLightTime, "08:00");
        EXPECT_EQ(evalDay.effectiveDarkTime, "20:00");
        EXPECT_FALSE(evalDay.effectiveDesiredDark);

        const auto evalNight = evaluateAutoThemeSchedule(cfg, AutoThemeLocalDateTime{2026, 6, 21, 22, 0, 120});
        EXPECT_TRUE(evalNight.polarDayOrNight);
        EXPECT_TRUE(evalNight.effectiveDesiredDark);
    }

    // 6. 非法输入防御（NaN / Inf / 越界坐标 / 非法日期）
    {
        const double nanVal = std::numeric_limits<double>::quiet_NaN();
        const double infVal = std::numeric_limits<double>::infinity();
        EXPECT_FALSE(computeLocalSunTimes(2026, 6, 21, nanVal, 116.4, 480).valid);
        EXPECT_FALSE(computeLocalSunTimes(2026, 6, 21, 39.9, infVal, 480).valid);
        EXPECT_FALSE(computeLocalSunTimes(2026, 6, 21, 95.0, 116.4, 480).valid);
        EXPECT_FALSE(computeLocalSunTimes(2026, 2, 30, 39.9, 116.4, 480).valid);
        EXPECT_FALSE(computeLocalSunTimes(2026, 13, 1, 39.9, 116.4, 480).valid);
    }
}

TEST(AutoThemeSchedulerTest, ScheduleEvaluationAndSunOffsetsAndMidnightWrap) {
    using namespace tools3000::core;

    // 1. 常规时段 07:00 ~ 19:00
    EXPECT_TRUE(evaluateDesiredDarkForMinutes(0 * 60 + 0, 7 * 60, 19 * 60));
    EXPECT_TRUE(evaluateDesiredDarkForMinutes(6 * 60 + 59, 7 * 60, 19 * 60));
    EXPECT_FALSE(evaluateDesiredDarkForMinutes(7 * 60 + 0, 7 * 60, 19 * 60));
    EXPECT_FALSE(evaluateDesiredDarkForMinutes(12 * 60 + 0, 7 * 60, 19 * 60));
    EXPECT_FALSE(evaluateDesiredDarkForMinutes(18 * 60 + 59, 7 * 60, 19 * 60));
    EXPECT_TRUE(evaluateDesiredDarkForMinutes(19 * 60 + 0, 7 * 60, 19 * 60));
    EXPECT_TRUE(evaluateDesiredDarkForMinutes(23 * 60 + 59, 7 * 60, 19 * 60));

    // 2. 跨午夜时段：20:00 浅色，06:00 深色
    EXPECT_FALSE(evaluateDesiredDarkForMinutes(21 * 60, 20 * 60, 6 * 60));
    EXPECT_FALSE(evaluateDesiredDarkForMinutes(5 * 60 + 59, 20 * 60, 6 * 60));
    EXPECT_TRUE(evaluateDesiredDarkForMinutes(6 * 60, 20 * 60, 6 * 60));
    EXPECT_TRUE(evaluateDesiredDarkForMinutes(19 * 60 + 59, 20 * 60, 6 * 60));
    EXPECT_FALSE(evaluateDesiredDarkForMinutes(20 * 60, 20 * 60, 6 * 60));

    // 3. 日出/日落偏移分钟精确生效
    AutoThemeConfig cfg{};
    cfg.enabled = true;
    cfg.mode = AutoThemeMode::Sun;
    cfg.cityId = "beijing";
    cfg.latitude = 39.9042;
    cfg.longitude = 116.4074;
    cfg.sunriseOffsetMin = 30;
    cfg.sunsetOffsetMin = -20;

    const auto baseSun = computeLocalSunTimes(2026, 3, 20, 39.9042, 116.4074, 480);
    ASSERT_TRUE(baseSun.valid && !baseSun.polarDayOrNight);

    const auto eval = evaluateAutoThemeSchedule(
        cfg, AutoThemeLocalDateTime{2026, 3, 20, baseSun.sunriseMinute / 60, baseSun.sunriseMinute % 60, 480});
    EXPECT_EQ(eval.effectiveLightMinute, wrapMinuteOfDay(baseSun.sunriseMinute + 30));
    EXPECT_EQ(eval.effectiveDarkMinute, wrapMinuteOfDay(baseSun.sunsetMinute - 20));
    // 正值日出时刻但设置了 +30 分钟延后切浅色，此时仍应保持深色
    EXPECT_TRUE(eval.effectiveDesiredDark);
}

TEST(AutoThemeSchedulerTest, FullscreenAndRecordingDeferralPolicyMatrix) {
    using namespace tools3000::core;

    // 录屏中延后
    EXPECT_TRUE(shouldDeferAutoThemeSwitch(
        true, false, true, FullscreenScene::None, FullscreenPolicyMode::Smart, false));
    // 全屏游戏 / 影音 / PPT / D3D 独占延后
    EXPECT_TRUE(shouldDeferAutoThemeSwitch(
        true, false, false, FullscreenScene::Game, FullscreenPolicyMode::Smart, false));
    EXPECT_TRUE(shouldDeferAutoThemeSwitch(
        true, false, false, FullscreenScene::MediaOrBrowser, FullscreenPolicyMode::Smart, false));
    EXPECT_TRUE(shouldDeferAutoThemeSwitch(
        true, false, false, FullscreenScene::Presentation, FullscreenPolicyMode::Smart, false));
    EXPECT_TRUE(shouldDeferAutoThemeSwitch(
        true, false, false, FullscreenScene::None, FullscreenPolicyMode::Smart, true));

    // Smart 模式下常规桌面与生产力全屏不误延后
    EXPECT_FALSE(shouldDeferAutoThemeSwitch(
        true, false, false, FullscreenScene::None, FullscreenPolicyMode::Smart, false));
    EXPECT_FALSE(shouldDeferAutoThemeSwitch(
        true, false, false, FullscreenScene::Productivity, FullscreenPolicyMode::Smart, false));
    // StrictAll 模式下任何全屏均延后
    EXPECT_TRUE(shouldDeferAutoThemeSwitch(
        true, false, false, FullscreenScene::Productivity, FullscreenPolicyMode::StrictAll, false));

    // 用户手动点击「立即应用」(forceApply=true) 或关闭避让开关 (deferInFullscreen=false) 不延后
    EXPECT_FALSE(shouldDeferAutoThemeSwitch(
        true, true, true, FullscreenScene::Game, FullscreenPolicyMode::StrictAll, true));
    EXPECT_FALSE(shouldDeferAutoThemeSwitch(
        false, false, true, FullscreenScene::Game, FullscreenPolicyMode::StrictAll, true));
}

TEST(AutoThemeSchedulerTest, EndToEndIdempotencyFullscreenCatchUpResumeAndDryRunSafety) {
    using namespace tools3000::core;

    const auto tmpDir =
        std::filesystem::temp_directory_path() /
        (L"t3k_auto_theme_test_" + std::to_wstring(::GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));

    auto& cfg = ConfigManager::instance();
    auto& sched = AutoThemeScheduler::instance();

    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            AutoThemeScheduler::instance().shutdown();
            AutoThemeScheduler::instance().resetRuntimeStateForTesting();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tmpDir};

    ASSERT_TRUE(cfg.initialize(tmpDir, "config.json"));
    sched.resetRuntimeStateForTesting();

    // 虚拟系统注册表状态（绝不触碰宿主真实 HKCU）
    bool fakeSystemLight = true;  // 初始系统为浅色
    bool fakeAppsLight = true;
    int writeCount = 0;
    int broadcastCount = 0;
    std::optional<bool> lastWrittenSystem;
    std::optional<bool> lastWrittenApps;

    AutoThemeSystemHooks hooks{};
    hooks.readSystemLight = [&]() -> std::optional<bool> { return fakeSystemLight; };
    hooks.readAppsLight = [&]() -> std::optional<bool> { return fakeAppsLight; };
    hooks.writeSystemTheme = [&](std::optional<bool> setSys,
                                 std::optional<bool> setApps,
                                 bool broadcast) -> bool {
        ++writeCount;
        lastWrittenSystem = setSys;
        lastWrittenApps = setApps;
        if (setSys.has_value()) fakeSystemLight = *setSys;
        if (setApps.has_value()) fakeAppsLight = *setApps;
        if (broadcast) ++broadcastCount;
        return true;
    };

    AutoThemeLocalDateTime fakeNow{2026, 6, 21, 21, 30, 480};  // 21:30 夜间，应为深色
    uint64_t fakeMonoMs = 100'000ULL;
    bool fakeFullscreenActive = false;

    sched.setDryRunOverrideForTesting(false);
    sched.setSystemThemeHooksForTesting(hooks);
    sched.setClockOverrideForTesting([&]() { return fakeNow; });
    sched.setMonotonicMsOverrideForTesting([&]() { return fakeMonoMs; });
    sched.setFullscreenProbeOverrideForTesting([&](bool defer, bool force) {
        return defer && !force && fakeFullscreenActive;
    });

    // 1. 默认状态完全关闭，默认范围为最安全零侵入的 tools3000_only，未获系统注册表授权，0 注册表写入
    const auto initState = sched.getStateJson();
    EXPECT_TRUE(initState.value("success", false));
    EXPECT_FALSE(initState.value("enabled", true));
    EXPECT_EQ(initState.value("mode", ""), "schedule");
    EXPECT_EQ(initState.value("lightTime", ""), "07:00");
    EXPECT_EQ(initState.value("darkTime", ""), "19:00");
    EXPECT_EQ(initState.value("cityId", ""), "beijing");
    EXPECT_EQ(initState.value("scope", ""), "tools3000_only");
    EXPECT_FALSE(initState.value("systemRegistryConfirmed", true));
    EXPECT_TRUE(initState.value("deferInFullscreen", false));
    EXPECT_TRUE(initState.value("effectiveDesiredDark", false));
    EXPECT_EQ(writeCount, 0);

    // 2. 非法参数校验拦截
    EXPECT_FALSE(sched.updateSettingsFromJson({{"lightTime", "25:99"}}).value("success", true));
    EXPECT_FALSE(sched.updateSettingsFromJson({{"mode", "invalid_mode"}}).value("success", true));
    EXPECT_FALSE(sched.updateSettingsFromJson({{"scope", "wallpaper"}}).value("success", true));
    EXPECT_FALSE(sched.updateSettingsFromJson({{"latitude", 120.0}}).value("success", true));
    EXPECT_FALSE(sched.updateSettingsFromJson({{"sunriseOffsetMin", 90}}).value("success", true));
    EXPECT_FALSE(sched.updateSettingsFromJson({{"cityId", "mars"}}).value("success", true));
    EXPECT_EQ(writeCount, 0);

    // 3. Dry-Run 绝对防连坐：即使开启且手动 applyNow(dryRun=true)，绝不写入系统注册表
    const auto dryUpdate = sched.updateSettingsFromJson({
        {"enabled", true},
        {"mode", "schedule"},
        {"lightTime", "07:00"},
        {"darkTime", "19:00"},
        {"scope", "system_and_apps"},
        {"dryRun", true}
    });
    EXPECT_TRUE(dryUpdate.value("success", false));
    EXPECT_TRUE(dryUpdate.value("dryRun", false));
    EXPECT_FALSE(dryUpdate.value("applied", true));
    EXPECT_TRUE(dryUpdate.value("changed", false));
    EXPECT_EQ(writeCount, 0);

    const auto dryNow = sched.applyNowFromJson({{"dryRun", true}});
    EXPECT_TRUE(dryNow.value("success", false));
    EXPECT_TRUE(dryNow.value("dryRun", false));
    EXPECT_EQ(writeCount, 0);

    // 4. 先授予 systemRegistryConfirmed 授权（模拟用户弹窗点确认），再验证全屏延后 + 退出全屏心跳补切 + 严格幂等
    fakeFullscreenActive = true;
    ASSERT_TRUE(sched.updateSettingsFromJson({
        {"enabled", true},
        {"scope", "system_and_apps"},
        {"confirmSystemRegistry", true}
    }).value("success", false));
    const auto deferredRes = sched.evaluateAndApply(/*forceApply=*/false, /*dryRun=*/false);
    EXPECT_TRUE(deferredRes.deferredByFullscreen);
    EXPECT_FALSE(deferredRes.applied);
    EXPECT_EQ(writeCount, 0);

    // 仍在 60s 节流窗口内，心跳不应触发
    fakeFullscreenActive = false;
    fakeMonoMs += 10'000ULL;
    sched.onHeartbeatTick();
    EXPECT_EQ(writeCount, 0);

    // 超过 60s 节流窗口，退出全屏后心跳自动补切为深色
    fakeMonoMs += 60'000ULL;
    sched.onHeartbeatTick();
    EXPECT_EQ(writeCount, 1);
    EXPECT_EQ(broadcastCount, 1);
    EXPECT_FALSE(fakeSystemLight);
    EXPECT_FALSE(fakeAppsLight);
    EXPECT_FALSE(sched.getStateJson().value("deferredByFullscreen", true));
    ASSERT_TRUE(sched.getStateJson()["lastAppliedDark"].is_boolean());
    EXPECT_TRUE(sched.getStateJson()["lastAppliedDark"].get<bool>());

    // 再次心跳：系统值已与目标一致，严格幂等（0 额外写入、0 额外广播）
    fakeMonoMs += 65'000ULL;
    sched.onHeartbeatTick();
    EXPECT_EQ(writeCount, 1);
    EXPECT_EQ(broadcastCount, 1);

    // 5. apps_only 范围：只改 AppsUseLightTheme，绝不触碰 SystemUsesLightTheme
    fakeNow = AutoThemeLocalDateTime{2026, 6, 21, 10, 0, 480};  // 白天 10:00 -> 切浅色
    const auto appsOnlyRes = sched.updateSettingsFromJson({{"scope", "apps_only"}});
    EXPECT_TRUE(appsOnlyRes.value("success", false));
    EXPECT_EQ(writeCount, 2);
    EXPECT_FALSE(lastWrittenSystem.has_value());
    ASSERT_TRUE(lastWrittenApps.has_value());
    EXPECT_TRUE(*lastWrittenApps);
    EXPECT_FALSE(fakeSystemLight);  // 系统任务栏仍保持原先的深色，未被触碰
    EXPECT_TRUE(fakeAppsLight);     // 应用已切浅色

    // 6. 休眠唤醒立即校准（无视 60s 节流）
    fakeNow = AutoThemeLocalDateTime{2026, 6, 21, 22, 0, 480};  // 睡醒后已是 22:00 夜间
    fakeMonoMs += 5'000ULL;  // 仅过 5 秒，但 onPowerResume 无视心跳节流立即校准
    sched.onPowerResume();
    EXPECT_EQ(writeCount, 3);
    EXPECT_FALSE(fakeAppsLight);

    // 7. 切回 tools3000_only 范围：自动无损还原此前被改写的 Windows 注册表回原始浅色 (1/1)，随后纯切换 /general/theme 不再写注册表
    fakeNow = AutoThemeLocalDateTime{2026, 6, 21, 11, 0, 480};  // 白天 -> light
    const auto t3kRes = sched.updateSettingsFromJson({{"scope", "tools3000_only"}});
    EXPECT_TRUE(t3kRes.value("success", false));
    EXPECT_TRUE(t3kRes.value("restoredPreviousTheme", false));
    EXPECT_TRUE(fakeSystemLight);
    EXPECT_TRUE(fakeAppsLight);
    EXPECT_EQ(writeCount, 4);  // 第 4 次写入为切回 tools3000_only 时自动还原 Windows 原浅色
    EXPECT_EQ(cfg.get<std::string>("/general/theme", "system"), "light");

    // 处于 tools3000_only 后再次跨时段切换：完全不写 Windows 注册表（writeCount 保持 4）
    fakeNow = AutoThemeLocalDateTime{2026, 6, 21, 22, 0, 480};  // 夜间 -> dark
    const auto t3kNight = sched.evaluateAndApply(/*forceApply=*/false, /*dryRun=*/false);
    EXPECT_TRUE(t3kNight.applied);
    EXPECT_TRUE(t3kNight.changed);
    EXPECT_EQ(writeCount, 4);
    EXPECT_EQ(cfg.get<std::string>("/general/theme", "system"), "dark");
}

TEST(AutoThemeSchedulerTest, DisableRestoresPreEnableLightThemeLosslessly) {
    using namespace tools3000::core;

    const auto tmpDir =
        std::filesystem::temp_directory_path() /
        (L"t3k_auto_theme_restore_light_" + std::to_wstring(::GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));

    auto& cfg = ConfigManager::instance();
    auto& sched = AutoThemeScheduler::instance();

    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            AutoThemeScheduler::instance().shutdown();
            AutoThemeScheduler::instance().resetRuntimeStateForTesting();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tmpDir};

    ASSERT_TRUE(cfg.initialize(tmpDir, "config.json"));
    sched.resetRuntimeStateForTesting();

    // 初始：系统任务栏与应用均为浅色 (1/1)
    bool fakeSystemLight = true;
    bool fakeAppsLight = true;
    int writeCount = 0;
    int broadcastCount = 0;

    AutoThemeSystemHooks hooks{};
    hooks.readSystemLight = [&]() -> std::optional<bool> { return fakeSystemLight; };
    hooks.readAppsLight = [&]() -> std::optional<bool> { return fakeAppsLight; };
    hooks.writeSystemTheme = [&](std::optional<bool> setSys,
                                 std::optional<bool> setApps,
                                 bool broadcast) -> bool {
        ++writeCount;
        if (setSys.has_value()) fakeSystemLight = *setSys;
        if (setApps.has_value()) fakeAppsLight = *setApps;
        if (broadcast) ++broadcastCount;
        return true;
    };

    sched.setDryRunOverrideForTesting(false);
    sched.setSystemThemeHooksForTesting(hooks);
    // 夜间 21:30（默认 07:00~19:00 -> 目标深色）
    sched.setClockOverrideForTesting([]() {
        return AutoThemeLocalDateTime{2026, 6, 21, 21, 30, 480};
    });
    sched.setFullscreenProbeOverrideForTesting([](bool, bool) { return false; });

    // 开启自动深浅色（附带用户显式授权）-> 捕获浅色快照并切为深色 (0/0)
    const auto enableRes = sched.updateSettingsFromJson({
        {"enabled", true},
        {"mode", "schedule"},
        {"lightTime", "07:00"},
        {"darkTime", "19:00"},
        {"scope", "system_and_apps"},
        {"confirmSystemRegistry", true}
    });
    ASSERT_TRUE(enableRes.value("success", false));
    EXPECT_TRUE(enableRes.value("applied", false));
    EXPECT_TRUE(enableRes.value("changed", false));
    EXPECT_FALSE(fakeSystemLight);
    EXPECT_FALSE(fakeAppsLight);
    EXPECT_EQ(writeCount, 1);
    EXPECT_EQ(broadcastCount, 1);
    EXPECT_TRUE(enableRes.value("hasPreEnableSnapshot", false));
    ASSERT_TRUE(enableRes["currentSystemAppsLight"].is_boolean());
    EXPECT_FALSE(enableRes["currentSystemAppsLight"].get<bool>());
    ASSERT_TRUE(enableRes["currentSystemShellLight"].is_boolean());
    EXPECT_FALSE(enableRes["currentSystemShellLight"].get<bool>());

    // 关闭总开关 -> 自动无损还原为浅色 (1/1)，且清除快照
    const auto disableRes = sched.updateSettingsFromJson({{"enabled", false}});
    ASSERT_TRUE(disableRes.value("success", false));
    EXPECT_FALSE(disableRes.value("enabled", true));
    EXPECT_TRUE(disableRes.value("restoredPreviousTheme", false));
    ASSERT_TRUE(disableRes["restoredAppsLight"].is_boolean());
    EXPECT_TRUE(disableRes["restoredAppsLight"].get<bool>());
    ASSERT_TRUE(disableRes["restoredSystemLight"].is_boolean());
    EXPECT_TRUE(disableRes["restoredSystemLight"].get<bool>());
    EXPECT_TRUE(fakeSystemLight);
    EXPECT_TRUE(fakeAppsLight);
    EXPECT_EQ(writeCount, 2);
    EXPECT_EQ(broadcastCount, 2);
    EXPECT_FALSE(disableRes.value("hasPreEnableSnapshot", true));
    ASSERT_TRUE(disableRes["currentSystemAppsLight"].is_boolean());
    EXPECT_TRUE(disableRes["currentSystemAppsLight"].get<bool>());
    ASSERT_TRUE(disableRes["currentSystemShellLight"].is_boolean());
    EXPECT_TRUE(disableRes["currentSystemShellLight"].get<bool>());
}

TEST(AutoThemeSchedulerTest, DisableRestoresCustomDualTrackShellDarkAppsLightPrecisely) {
    using namespace tools3000::core;

    const auto tmpDir =
        std::filesystem::temp_directory_path() /
        (L"t3k_auto_theme_restore_dual_" + std::to_wstring(::GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));

    auto& cfg = ConfigManager::instance();
    auto& sched = AutoThemeScheduler::instance();

    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            AutoThemeScheduler::instance().shutdown();
            AutoThemeScheduler::instance().resetRuntimeStateForTesting();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tmpDir};

    ASSERT_TRUE(cfg.initialize(tmpDir, "config.json"));
    sched.resetRuntimeStateForTesting();

    // 初始：Windows 自定义双轨（任务栏深色 0 + 应用浅色 1）
    bool fakeSystemLight = false;
    bool fakeAppsLight = true;
    int writeCount = 0;
    std::optional<bool> lastWrittenSystem;
    std::optional<bool> lastWrittenApps;

    AutoThemeSystemHooks hooks{};
    hooks.readSystemLight = [&]() -> std::optional<bool> { return fakeSystemLight; };
    hooks.readAppsLight = [&]() -> std::optional<bool> { return fakeAppsLight; };
    hooks.writeSystemTheme = [&](std::optional<bool> setSys,
                                 std::optional<bool> setApps,
                                 bool /*broadcast*/) -> bool {
        ++writeCount;
        lastWrittenSystem = setSys;
        lastWrittenApps = setApps;
        if (setSys.has_value()) fakeSystemLight = *setSys;
        if (setApps.has_value()) fakeAppsLight = *setApps;
        return true;
    };

    sched.setDryRunOverrideForTesting(false);
    sched.setSystemThemeHooksForTesting(hooks);
    sched.setClockOverrideForTesting([]() {
        return AutoThemeLocalDateTime{2026, 6, 21, 21, 30, 480};
    });
    sched.setFullscreenProbeOverrideForTesting([](bool, bool) { return false; });

    // 夜间开启 system_and_apps（附带用户显式授权）-> 切为双深 0/0
    const auto enableRes = sched.updateSettingsFromJson({
        {"enabled", true},
        {"mode", "schedule"},
        {"lightTime", "07:00"},
        {"darkTime", "19:00"},
        {"scope", "system_and_apps"},
        {"confirmSystemRegistry", true}
    });
    ASSERT_TRUE(enableRes.value("success", false));
    EXPECT_FALSE(fakeSystemLight);
    EXPECT_FALSE(fakeAppsLight);
    EXPECT_EQ(writeCount, 1);

    // 关闭总开关 -> 精准还原为任务栏深色 0 + 应用浅色 1
    const auto disableRes = sched.updateSettingsFromJson({{"enabled", false}});
    ASSERT_TRUE(disableRes.value("success", false));
    EXPECT_TRUE(disableRes.value("restoredPreviousTheme", false));
    ASSERT_TRUE(disableRes["restoredAppsLight"].is_boolean());
    EXPECT_TRUE(disableRes["restoredAppsLight"].get<bool>());
    EXPECT_TRUE(disableRes["restoredSystemLight"].is_null());
    EXPECT_FALSE(fakeSystemLight);  // 任务栏仍为深色 0
    EXPECT_TRUE(fakeAppsLight);     // 应用精准还原浅色 1
    EXPECT_FALSE(lastWrittenSystem.has_value());
    ASSERT_TRUE(lastWrittenApps.has_value());
    EXPECT_TRUE(*lastWrittenApps);
    EXPECT_EQ(writeCount, 2);
    ASSERT_TRUE(disableRes["currentSystemAppsLight"].is_boolean());
    EXPECT_TRUE(disableRes["currentSystemAppsLight"].get<bool>());
    ASSERT_TRUE(disableRes["currentSystemShellLight"].is_boolean());
    EXPECT_FALSE(disableRes["currentSystemShellLight"].get<bool>());
}

TEST(AutoThemeSchedulerTest, DisableRespectsExternalManualSystemThemeChange) {
    using namespace tools3000::core;

    const auto tmpDir =
        std::filesystem::temp_directory_path() /
        (L"t3k_auto_theme_manual_override_" + std::to_wstring(::GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));

    auto& cfg = ConfigManager::instance();
    auto& sched = AutoThemeScheduler::instance();

    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            AutoThemeScheduler::instance().shutdown();
            AutoThemeScheduler::instance().resetRuntimeStateForTesting();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tmpDir};

    ASSERT_TRUE(cfg.initialize(tmpDir, "config.json"));
    sched.resetRuntimeStateForTesting();

    // 初始：双浅 1/1
    bool fakeSystemLight = true;
    bool fakeAppsLight = true;
    int writeCount = 0;

    AutoThemeSystemHooks hooks{};
    hooks.readSystemLight = [&]() -> std::optional<bool> { return fakeSystemLight; };
    hooks.readAppsLight = [&]() -> std::optional<bool> { return fakeAppsLight; };
    hooks.writeSystemTheme = [&](std::optional<bool> setSys,
                                 std::optional<bool> setApps,
                                 bool /*broadcast*/) -> bool {
        ++writeCount;
        if (setSys.has_value()) fakeSystemLight = *setSys;
        if (setApps.has_value()) fakeAppsLight = *setApps;
        return true;
    };

    sched.setDryRunOverrideForTesting(false);
    sched.setSystemThemeHooksForTesting(hooks);
    sched.setClockOverrideForTesting([]() {
        return AutoThemeLocalDateTime{2026, 6, 21, 21, 30, 480};
    });
    sched.setFullscreenProbeOverrideForTesting([](bool, bool) { return false; });

    // 夜间开启（附带用户显式授权）-> 切为双深 0/0
    ASSERT_TRUE(sched.updateSettingsFromJson({
        {"enabled", true},
        {"mode", "schedule"},
        {"lightTime", "07:00"},
        {"darkTime", "19:00"},
        {"scope", "system_and_apps"},
        {"confirmSystemRegistry", true}
    }).value("success", false));
    EXPECT_FALSE(fakeSystemLight);
    EXPECT_FALSE(fakeAppsLight);
    EXPECT_EQ(writeCount, 1);

    // 模拟用户在开启期间去 Windows 系统设置手动把系统与应用都改回浅色
    fakeSystemLight = true;
    fakeAppsLight = true;

    // 关闭总开关 -> 检测到外部已手动变更（当前值 != 调度器写入值），绝不强行覆盖，且清除快照
    const auto disableRes = sched.updateSettingsFromJson({{"enabled", false}});
    ASSERT_TRUE(disableRes.value("success", false));
    EXPECT_FALSE(disableRes.value("restoredPreviousTheme", true));
    EXPECT_TRUE(disableRes["restoredAppsLight"].is_null());
    EXPECT_TRUE(disableRes["restoredSystemLight"].is_null());
    EXPECT_EQ(writeCount, 1);  // 未执行额外注册表写入
    EXPECT_TRUE(fakeSystemLight);
    EXPECT_TRUE(fakeAppsLight);
    EXPECT_FALSE(disableRes.value("hasPreEnableSnapshot", true));

    // 反向场景：原本深色 (0/0) -> 白天开启切为双浅 (1/1) -> 用户外部手动改回双深 (0/0) -> 关闭后不覆写回浅色，保持用户手动选择
    fakeSystemLight = false;
    fakeAppsLight = false;
    sched.setClockOverrideForTesting([]() {
        return AutoThemeLocalDateTime{2026, 6, 21, 10, 0, 480};
    });
    ASSERT_TRUE(sched.updateSettingsFromJson({
        {"enabled", true},
        {"scope", "system_and_apps"}
    }).value("success", false));
    EXPECT_TRUE(fakeSystemLight);
    EXPECT_TRUE(fakeAppsLight);
    EXPECT_EQ(writeCount, 2);

    // 外部手动把应用改为深色（任务栏保持浅色）-> 按项精准判断：应用保持用户手动深色，任务栏还原回快照深色
    fakeAppsLight = false;
    const auto disablePartialRes = sched.updateSettingsFromJson({{"enabled", false}});
    ASSERT_TRUE(disablePartialRes.value("success", false));
    EXPECT_TRUE(disablePartialRes.value("restoredPreviousTheme", false));
    EXPECT_TRUE(disablePartialRes["restoredAppsLight"].is_null());
    ASSERT_TRUE(disablePartialRes["restoredSystemLight"].is_boolean());
    EXPECT_FALSE(disablePartialRes["restoredSystemLight"].get<bool>());
    EXPECT_FALSE(fakeSystemLight);
    EXPECT_FALSE(fakeAppsLight);
    EXPECT_EQ(writeCount, 3);
}

TEST(AutoThemeSchedulerTest, Tools3000OnlyDisableRestoresOriginalGeneralTheme) {
    using namespace tools3000::core;

    const auto tmpDir =
        std::filesystem::temp_directory_path() /
        (L"t3k_auto_theme_restore_t3konly_" + std::to_wstring(::GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));

    auto& cfg = ConfigManager::instance();
    auto& sched = AutoThemeScheduler::instance();

    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            AutoThemeScheduler::instance().shutdown();
            AutoThemeScheduler::instance().resetRuntimeStateForTesting();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tmpDir};

    ASSERT_TRUE(cfg.initialize(tmpDir, "config.json"));
    ASSERT_TRUE(cfg.set<std::string>("/general/theme", "system"));
    ASSERT_TRUE(cfg.flush());
    sched.resetRuntimeStateForTesting();

    int regWriteCount = 0;
    AutoThemeSystemHooks hooks{};
    hooks.readSystemLight = []() -> std::optional<bool> { return true; };
    hooks.readAppsLight = []() -> std::optional<bool> { return true; };
    hooks.writeSystemTheme = [&](std::optional<bool>, std::optional<bool>, bool) -> bool {
        ++regWriteCount;
        return true;
    };

    sched.setDryRunOverrideForTesting(false);
    sched.setSystemThemeHooksForTesting(hooks);
    sched.setClockOverrideForTesting([]() {
        return AutoThemeLocalDateTime{2026, 6, 21, 22, 0, 480};
    });
    sched.setFullscreenProbeOverrideForTesting([](bool, bool) { return false; });

    // tools3000_only 夜间开启 -> /general/theme 切换为 dark，零注册表写入
    const auto enableRes = sched.updateSettingsFromJson({
        {"enabled", true},
        {"mode", "schedule"},
        {"lightTime", "07:00"},
        {"darkTime", "19:00"},
        {"scope", "tools3000_only"}
    });
    ASSERT_TRUE(enableRes.value("success", false));
    EXPECT_EQ(regWriteCount, 0);
    EXPECT_EQ(cfg.get<std::string>("/general/theme", ""), "dark");
    EXPECT_TRUE(enableRes.value("hasPreEnableSnapshot", false));

    // 关闭总开关 -> 无损还原为原 /general/theme ("system")，依旧零注册表写入
    const auto disableRes = sched.updateSettingsFromJson({{"enabled", false}});
    ASSERT_TRUE(disableRes.value("success", false));
    EXPECT_TRUE(disableRes.value("restoredPreviousTheme", false));
    EXPECT_TRUE(disableRes["restoredAppsLight"].is_null());
    EXPECT_TRUE(disableRes["restoredSystemLight"].is_null());
    EXPECT_EQ(regWriteCount, 0);
    EXPECT_EQ(cfg.get<std::string>("/general/theme", ""), "system");
    EXPECT_FALSE(disableRes.value("hasPreEnableSnapshot", true));
}

TEST(AutoThemeSchedulerTest, UnconfirmedRegistryWritesAreStrictlyBlockedFailClosed) {
    using namespace tools3000::core;

    const auto tmpDir =
        std::filesystem::temp_directory_path() /
        (L"t3k_auto_theme_reg_confirm_gate_" + std::to_wstring(::GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));

    auto& cfg = ConfigManager::instance();
    auto& sched = AutoThemeScheduler::instance();

    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            AutoThemeScheduler::instance().shutdown();
            AutoThemeScheduler::instance().resetRuntimeStateForTesting();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tmpDir};

    ASSERT_TRUE(cfg.initialize(tmpDir, "config.json"));
    sched.resetRuntimeStateForTesting();

    bool fakeSystemLight = true;
    bool fakeAppsLight = true;
    bool fakeColorPrevalence = true;
    int writeCount = 0;

    AutoThemeSystemHooks hooks{};
    hooks.readSystemLight = [&]() -> std::optional<bool> { return fakeSystemLight; };
    hooks.readAppsLight = [&]() -> std::optional<bool> { return fakeAppsLight; };
    hooks.readColorPrevalence = [&]() -> std::optional<bool> { return fakeColorPrevalence; };
    hooks.writeSystemThemeEx = [&](std::optional<bool> setSys,
                                   std::optional<bool> setApps,
                                   std::optional<bool> setColorPrev,
                                   bool /*broadcast*/) -> bool {
        ++writeCount;
        if (setSys.has_value()) fakeSystemLight = *setSys;
        if (setApps.has_value()) fakeAppsLight = *setApps;
        if (setColorPrev.has_value()) fakeColorPrevalence = *setColorPrev;
        return true;
    };

    sched.setDryRunOverrideForTesting(false);
    sched.setSystemThemeHooksForTesting(hooks);
    sched.setClockOverrideForTesting([]() {
        return AutoThemeLocalDateTime{2026, 6, 21, 21, 30, 480};
    });
    sched.setFullscreenProbeOverrideForTesting([](bool, bool) { return false; });

    // 1. 未确认时直接尝试以 system_and_apps 开启 -> 必须硬拦截，不启用、不写注册表
    const auto blockedEnable = sched.updateSettingsFromJson({
        {"enabled", true},
        {"scope", "system_and_apps"}
    });
    EXPECT_FALSE(blockedEnable.value("success", true));
    EXPECT_TRUE(blockedEnable.value("requiresRegistryConfirmation", false));
    EXPECT_EQ(blockedEnable.value("error", ""), "system_registry_confirmation_required");
    EXPECT_FALSE(sched.loadConfig().enabled);
    EXPECT_FALSE(sched.loadConfig().systemRegistryConfirmed);
    EXPECT_EQ(writeCount, 0);

    // 2. 先在关闭态切换范围为 apps_only（允许预选），但点击「立即应用」未确认时仍必须拦截
    const auto preselectApps = sched.updateSettingsFromJson({{"scope", "apps_only"}});
    EXPECT_TRUE(preselectApps.value("success", false));
    EXPECT_EQ(writeCount, 0);

    const auto blockedApplyNow = sched.applyNowFromJson({});
    EXPECT_FALSE(blockedApplyNow.value("success", true));
    EXPECT_TRUE(blockedApplyNow.value("requiresRegistryConfirmation", false));
    EXPECT_EQ(blockedApplyNow.value("error", ""), "system_registry_confirmation_required");
    EXPECT_EQ(writeCount, 0);

    // 3. 在已开启 tools3000_only 状态下切向 system_and_apps 且未确认 -> 拦截，保持 tools3000_only
    ASSERT_TRUE(sched.updateSettingsFromJson({
        {"enabled", true},
        {"scope", "tools3000_only"}
    }).value("success", false));
    EXPECT_EQ(writeCount, 0);

    const auto blockedSwitch = sched.updateSettingsFromJson({{"scope", "system_and_apps"}});
    EXPECT_FALSE(blockedSwitch.value("success", true));
    EXPECT_TRUE(blockedSwitch.value("requiresRegistryConfirmation", false));
    EXPECT_EQ(sched.loadConfig().scope, AutoThemeScope::Tools3000Only);
    EXPECT_EQ(writeCount, 0);

    // 4. Fail-Closed 双保险：即便手动篡改 config.json 使 enabled=true & scope=system_and_apps 但未确认，evaluateAndApply 仍绝不写注册表
    ASSERT_TRUE(cfg.set<std::string>("/general/autoTheme/scope", "system_and_apps"));
    ASSERT_TRUE(cfg.set<bool>("/general/autoTheme/systemRegistryConfirmed", false));
    ASSERT_TRUE(cfg.flush());
    const auto failClosedRes = sched.evaluateAndApply(/*forceApply=*/true, /*dryRun=*/false);
    EXPECT_FALSE(failClosedRes.applied);
    EXPECT_FALSE(failClosedRes.changed);
    EXPECT_EQ(writeCount, 0);
    EXPECT_TRUE(fakeSystemLight);
    EXPECT_TRUE(fakeAppsLight);

    // 5. 传入 confirmSystemRegistry=true 明确授权后 -> 落盘授权并正常写入
    const auto confirmedRes = sched.updateSettingsFromJson({
        {"enabled", true},
        {"scope", "apps_only"},
        {"confirmSystemRegistry", true}
    });
    ASSERT_TRUE(confirmedRes.value("success", false));
    EXPECT_TRUE(confirmedRes.value("systemRegistryConfirmed", false));
    EXPECT_TRUE(confirmedRes.value("applied", false));
    EXPECT_EQ(writeCount, 1);
    EXPECT_TRUE(fakeSystemLight);   // apps_only 不动任务栏
    EXPECT_FALSE(fakeAppsLight);    // 应用已切深色
}

TEST(AutoThemeSchedulerTest, ColorPrevalenceDualTrackRestoredOnDisableAndSwitchToTools3000Only) {
    using namespace tools3000::core;

    const auto tmpDir =
        std::filesystem::temp_directory_path() /
        (L"t3k_auto_theme_color_prev_" + std::to_wstring(::GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));

    auto& cfg = ConfigManager::instance();
    auto& sched = AutoThemeScheduler::instance();

    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            AutoThemeScheduler::instance().shutdown();
            AutoThemeScheduler::instance().resetRuntimeStateForTesting();
            ConfigManager::instance().shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tmpDir};

    ASSERT_TRUE(cfg.initialize(tmpDir, "config.json"));
    ASSERT_TRUE(cfg.set<std::string>("/general/theme", "system"));
    ASSERT_TRUE(cfg.flush());
    sched.resetRuntimeStateForTesting();

    // Windows 11 经典自定义双轨：任务栏深色 (0) + 绿色任务栏主题色 (ColorPrevalence=1) + 应用浅色 (1)
    bool fakeSystemLight = false;
    bool fakeAppsLight = true;
    bool fakeColorPrevalence = true;
    int writeCount = 0;

    AutoThemeSystemHooks hooks{};
    hooks.readSystemLight = [&]() -> std::optional<bool> { return fakeSystemLight; };
    hooks.readAppsLight = [&]() -> std::optional<bool> { return fakeAppsLight; };
    hooks.readColorPrevalence = [&]() -> std::optional<bool> { return fakeColorPrevalence; };
    hooks.writeSystemThemeEx = [&](std::optional<bool> setSys,
                                   std::optional<bool> setApps,
                                   std::optional<bool> setColorPrev,
                                   bool /*broadcast*/) -> bool {
        ++writeCount;
        if (setSys.has_value()) {
            fakeSystemLight = *setSys;
            // 模拟 Windows 11 经典暗坑：一旦任务栏被切换为浅色 (1)，系统自动冲掉 ColorPrevalence -> 0
            if (*setSys && !setColorPrev.has_value()) {
                fakeColorPrevalence = false;
            }
        }
        if (setApps.has_value()) fakeAppsLight = *setApps;
        if (setColorPrev.has_value()) fakeColorPrevalence = *setColorPrev;
        return true;
    };

    AutoThemeLocalDateTime fakeNow{2026, 6, 21, 10, 0, 480};  // 白天 10:00 -> 目标浅色
    sched.setDryRunOverrideForTesting(false);
    sched.setSystemThemeHooksForTesting(hooks);
    sched.setClockOverrideForTesting([&]() { return fakeNow; });
    sched.setFullscreenProbeOverrideForTesting([](bool, bool) { return false; });

    // 验证状态探针正确上报 currentSystemColorPrevalence=true
    const auto beforeState = sched.getStateJson();
    ASSERT_TRUE(beforeState["currentSystemColorPrevalence"].is_boolean());
    EXPECT_TRUE(beforeState["currentSystemColorPrevalence"].get<bool>());

    // 场景 A：白天授权开启 system_and_apps -> 任务栏切为浅色 (1)，Win11 冲掉 ColorPrevalence -> 0
    const auto enableRes = sched.updateSettingsFromJson({
        {"enabled", true},
        {"mode", "schedule"},
        {"lightTime", "07:00"},
        {"darkTime", "19:00"},
        {"scope", "system_and_apps"},
        {"confirmSystemRegistry", true}
    });
    ASSERT_TRUE(enableRes.value("success", false));
    EXPECT_TRUE(fakeSystemLight);
    EXPECT_TRUE(fakeAppsLight);
    EXPECT_FALSE(fakeColorPrevalence);  // 已被 Win11 冲掉

    // 关闭总开关 -> 丝毫不差原样恢复：任务栏深色 (0) + 绿色任务栏 (ColorPrevalence=1) + 应用浅色 (1)
    const auto disableRes = sched.updateSettingsFromJson({{"enabled", false}});
    ASSERT_TRUE(disableRes.value("success", false));
    EXPECT_TRUE(disableRes.value("restoredPreviousTheme", false));
    ASSERT_TRUE(disableRes["restoredSystemLight"].is_boolean());
    EXPECT_FALSE(disableRes["restoredSystemLight"].get<bool>());
    ASSERT_TRUE(disableRes["restoredColorPrevalence"].is_boolean());
    EXPECT_TRUE(disableRes["restoredColorPrevalence"].get<bool>());
    EXPECT_FALSE(fakeSystemLight);
    EXPECT_TRUE(fakeAppsLight);
    EXPECT_TRUE(fakeColorPrevalence);
    ASSERT_TRUE(disableRes["currentSystemColorPrevalence"].is_boolean());
    EXPECT_TRUE(disableRes["currentSystemColorPrevalence"].get<bool>());

    // 场景 B：再次开启并被白天冲掉 ColorPrevalence -> 直接切回 tools3000_only（不关总开关）同样精准还原 Windows 绿色任务栏
    ASSERT_TRUE(sched.updateSettingsFromJson({
        {"enabled", true},
        {"scope", "system_and_apps"}
    }).value("success", false));
    EXPECT_TRUE(fakeSystemLight);
    EXPECT_FALSE(fakeColorPrevalence);

    const auto switchBackRes = sched.updateSettingsFromJson({{"scope", "tools3000_only"}});
    ASSERT_TRUE(switchBackRes.value("success", false));
    EXPECT_TRUE(switchBackRes.value("enabled", false));
    EXPECT_EQ(switchBackRes.value("scope", ""), "tools3000_only");
    EXPECT_TRUE(switchBackRes.value("restoredPreviousTheme", false));
    EXPECT_FALSE(fakeSystemLight);
    EXPECT_TRUE(fakeAppsLight);
    EXPECT_TRUE(fakeColorPrevalence);
    EXPECT_EQ(cfg.get<std::string>("/general/theme", ""), "light");

    // 最终关闭总开关 -> /general/theme 同样无损还原为 "system"
    const auto finalDisableRes = sched.updateSettingsFromJson({{"enabled", false}});
    ASSERT_TRUE(finalDisableRes.value("success", false));
    EXPECT_TRUE(finalDisableRes.value("restoredPreviousTheme", false));
    EXPECT_EQ(cfg.get<std::string>("/general/theme", ""), "system");
    EXPECT_FALSE(fakeSystemLight);
    EXPECT_TRUE(fakeAppsLight);
    EXPECT_TRUE(fakeColorPrevalence);
}
