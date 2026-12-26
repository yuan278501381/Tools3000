// ─────────────────────────────────────────────────────────────────────────────
// test_runtime_capabilities.inc — RuntimeCapabilities 全局环境能力单一事实源单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/RuntimeCapabilities.h"

#include <cmath>
#include <limits>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_map>

namespace {

using tools3000::core::BackdropTier;
using tools3000::core::ColorTier;
using tools3000::core::RawRuntimeEnvironment;
using tools3000::core::RenderTier;
using tools3000::core::RuntimeCapabilities;
using tools3000::core::RuntimeCapabilitiesSnapshot;
using tools3000::core::RuntimeChaosOverrides;

RawRuntimeEnvironment makeWin11HardwareEnv() {
    RawRuntimeEnvironment raw{};
    raw.osMajor = 10u;
    raw.osMinor = 0u;
    raw.osBuild = 26100u;
    raw.isWindowsServer = false;
    raw.dwmCompositionEnabled = true;
    raw.transparencyEnabled = true;
    raw.highContrast = false;
    raw.reducedMotion = false;
    raw.textScaleFactor = 1.0f;
    raw.isRemoteSession = false;
    raw.isSoftwareAdapter = false;
    raw.isHdrActive = false;
    raw.isElevated = false;
    return raw;
}

}  // namespace

TEST(RuntimeCapabilitiesTest, Win11HardwareProducesFullTierAndMicaBackdrop) {
    const RawRuntimeEnvironment raw = makeWin11HardwareEnv();
    const RuntimeChaosOverrides chaos{};
    const RuntimeCapabilitiesSnapshot snap = tools3000::core::resolveRuntimeCapabilities(raw, chaos);

    EXPECT_EQ(snap.osMajor, 10u);
    EXPECT_EQ(snap.osMinor, 0u);
    EXPECT_EQ(snap.osBuild, 26100u);
    EXPECT_TRUE(snap.isWin11);
    EXPECT_TRUE(snap.isWin1122H2OrNewer);
    EXPECT_FALSE(snap.isWindowsServer);
    EXPECT_EQ(snap.renderTier, RenderTier::HardwareFull);
    EXPECT_EQ(snap.backdropTier, BackdropTier::Win11MicaAndAcrylic);
    EXPECT_EQ(snap.colorTier, ColorTier::Sdr8Bit);
    EXPECT_FLOAT_EQ(snap.textScaleFactor, 1.0f);
    EXPECT_FALSE(snap.highContrast);
    EXPECT_FALSE(snap.reducedMotion);
    EXPECT_TRUE(snap.transparencyEnabled);
    EXPECT_TRUE(snap.dwmCompositionEnabled);
    EXPECT_FALSE(snap.isRemoteSession);
    EXPECT_FALSE(snap.isSoftwareAdapter);
    EXPECT_FALSE(snap.debugDirtyRects);
    EXPECT_FALSE(snap.chaosActive);

    // Win11 21H2 (Build 22000 < 22621) 为 Win11 但不支持 DWMWA_SYSTEMBACKDROP_TYPE -> LegacySolid
    RawRuntimeEnvironment win11Original = raw;
    win11Original.osBuild = 22000u;
    const auto win11OrigSnap = tools3000::core::resolveRuntimeCapabilities(win11Original, chaos);
    EXPECT_TRUE(win11OrigSnap.isWin11);
    EXPECT_FALSE(win11OrigSnap.isWin1122H2OrNewer);
    EXPECT_EQ(win11OrigSnap.backdropTier, BackdropTier::LegacySolid);

    // Win11 22H2 首个构建号 (Build 22621) -> isWin1122H2OrNewer == true 且开启 Mica/Acrylic
    RawRuntimeEnvironment win1122H2 = raw;
    win1122H2.osBuild = 22621u;
    const auto win1122H2Snap = tools3000::core::resolveRuntimeCapabilities(win1122H2, chaos);
    EXPECT_TRUE(win1122H2Snap.isWin11);
    EXPECT_TRUE(win1122H2Snap.isWin1122H2OrNewer);
    EXPECT_EQ(win1122H2Snap.backdropTier, BackdropTier::Win11MicaAndAcrylic);

    // 关闭系统透明或 DWM 合成 -> 回退 LegacySolid
    RawRuntimeEnvironment noTransparency = raw;
    noTransparency.transparencyEnabled = false;
    EXPECT_EQ(tools3000::core::resolveRuntimeCapabilities(noTransparency, chaos).backdropTier,
              BackdropTier::LegacySolid);

    RawRuntimeEnvironment noDwm = raw;
    noDwm.dwmCompositionEnabled = false;
    EXPECT_EQ(tools3000::core::resolveRuntimeCapabilities(noDwm, chaos).backdropTier,
              BackdropTier::LegacySolid);

    // HDR 活跃态映射到 HdrActive
    RawRuntimeEnvironment hdrEnv = raw;
    hdrEnv.isHdrActive = true;
    EXPECT_EQ(tools3000::core::resolveRuntimeCapabilities(hdrEnv, chaos).colorTier,
              ColorTier::HdrActive);
}

TEST(RuntimeCapabilitiesTest, Win10ServerWarpAndRdpProduceCorrectDegradationTiers) {
    const RuntimeChaosOverrides noChaos{};

    // 1. Windows 10 22H2 (Build 19045)
    RawRuntimeEnvironment win10 = makeWin11HardwareEnv();
    win10.osBuild = 19045u;
    const auto win10Snap = tools3000::core::resolveRuntimeCapabilities(win10, noChaos);
    EXPECT_FALSE(win10Snap.isWin11);
    EXPECT_FALSE(win10Snap.isWin1122H2OrNewer);
    EXPECT_EQ(win10Snap.renderTier, RenderTier::HardwareFull);
    EXPECT_EQ(win10Snap.backdropTier, BackdropTier::LegacySolid);

    // 2. Windows Server 2025 (Build 26100, wProductType != VER_NT_WORKSTATION)
    RawRuntimeEnvironment server2025 = makeWin11HardwareEnv();
    server2025.isWindowsServer = true;
    const auto serverSnap = tools3000::core::resolveRuntimeCapabilities(server2025, noChaos);
    EXPECT_TRUE(serverSnap.isWin11);
    EXPECT_TRUE(serverSnap.isWindowsServer);
    EXPECT_EQ(serverSnap.renderTier, RenderTier::HardwareFull);
    EXPECT_EQ(serverSnap.backdropTier, BackdropTier::LegacySolid);

    // 3. 纯软件 WARP 适配器
    RawRuntimeEnvironment warp = makeWin11HardwareEnv();
    warp.isSoftwareAdapter = true;
    const auto warpSnap = tools3000::core::resolveRuntimeCapabilities(warp, noChaos);
    EXPECT_EQ(warpSnap.renderTier, RenderTier::SoftwareWarp);
    EXPECT_TRUE(warpSnap.isSoftwareAdapter);

    // 4. RDP 远程桌面会话（硬件代理降级为 HardwareReduced，材质降级为 LegacySolid，且自动开启 reducedMotion）
    RawRuntimeEnvironment rdp = makeWin11HardwareEnv();
    rdp.isRemoteSession = true;
    rdp.reducedMotion = false;
    const auto rdpSnap = tools3000::core::resolveRuntimeCapabilities(rdp, noChaos);
    EXPECT_EQ(rdpSnap.renderTier, RenderTier::HardwareReduced);
    EXPECT_EQ(rdpSnap.backdropTier, BackdropTier::LegacySolid);
    EXPECT_TRUE(rdpSnap.isRemoteSession);
    EXPECT_TRUE(rdpSnap.reducedMotion);

    // 5. RDP + WARP 同时命中时，SoftwareWarp 优先级高于 HardwareReduced
    RawRuntimeEnvironment rdpWarp = rdp;
    rdpWarp.isSoftwareAdapter = true;
    const auto rdpWarpSnap = tools3000::core::resolveRuntimeCapabilities(rdpWarp, noChaos);
    EXPECT_EQ(rdpWarpSnap.renderTier, RenderTier::SoftwareWarp);
}

TEST(RuntimeCapabilitiesTest, HighContrastOverridesBackdropEvenOnWin11Hardware) {
    RawRuntimeEnvironment raw = makeWin11HardwareEnv();
    raw.highContrast = true;

    const auto snap = tools3000::core::resolveRuntimeCapabilities(raw, RuntimeChaosOverrides{});
    EXPECT_TRUE(snap.isWin11);
    EXPECT_TRUE(snap.highContrast);
    EXPECT_EQ(snap.renderTier, RenderTier::HardwareFull);
    EXPECT_EQ(snap.backdropTier, BackdropTier::HighContrast);
    EXPECT_FALSE(snap.chaosActive);

    // 混沌开关模拟高对比度同样在 Win11 硬件环境强覆盖为 HighContrast
    const RawRuntimeEnvironment normalWin11 = makeWin11HardwareEnv();
    RuntimeChaosOverrides chaos{};
    chaos.simulateHighContrast = true;
    const auto chaosSnap = tools3000::core::resolveRuntimeCapabilities(normalWin11, chaos);
    EXPECT_TRUE(chaosSnap.highContrast);
    EXPECT_EQ(chaosSnap.backdropTier, BackdropTier::HighContrast);
    EXPECT_TRUE(chaosSnap.chaosActive);
}

TEST(RuntimeCapabilitiesTest, ChaosOverridesSimulateWarpWin10HighContrastTextScaleAndDirtyRects) {
    const RawRuntimeEnvironment raw = makeWin11HardwareEnv();

    RuntimeChaosOverrides allChaos{};
    allChaos.simulateWarp = true;
    allChaos.simulateWin10 = true;
    allChaos.simulateHighContrast = true;
    allChaos.simulateReducedMotion = true;
    allChaos.simulateTextScale = 1.75f;
    allChaos.debugDirtyRects = true;

    const auto snap = tools3000::core::resolveRuntimeCapabilities(raw, allChaos);
    EXPECT_FALSE(snap.isWin11);
    EXPECT_FALSE(snap.isWin1122H2OrNewer);
    EXPECT_EQ(snap.renderTier, RenderTier::SoftwareWarp);
    EXPECT_TRUE(snap.isSoftwareAdapter);
    EXPECT_EQ(snap.backdropTier, BackdropTier::HighContrast);
    EXPECT_TRUE(snap.highContrast);
    EXPECT_TRUE(snap.reducedMotion);
    EXPECT_FLOAT_EQ(snap.textScaleFactor, 1.75f);
    EXPECT_TRUE(snap.debugDirtyRects);
    EXPECT_TRUE(snap.chaosActive);

    // 单独模拟 Win10（不高对比度）应降级背景为 LegacySolid 且同步压低 isWin11 / isWin1122H2OrNewer
    RuntimeChaosOverrides win10Only{};
    win10Only.simulateWin10 = true;
    const auto win10OnlySnap = tools3000::core::resolveRuntimeCapabilities(raw, win10Only);
    EXPECT_FALSE(win10OnlySnap.isWin11);
    EXPECT_FALSE(win10OnlySnap.isWin1122H2OrNewer);
    EXPECT_EQ(win10OnlySnap.backdropTier, BackdropTier::LegacySolid);
    EXPECT_EQ(win10OnlySnap.renderTier, RenderTier::HardwareFull);
    EXPECT_TRUE(win10OnlySnap.chaosActive);

    // 文本缩放越界与 NaN/Inf 防御性钳制 [1.0, 2.25]
    RuntimeChaosOverrides lowScale{};
    lowScale.simulateTextScale = 0.5f;
    EXPECT_FLOAT_EQ(tools3000::core::resolveRuntimeCapabilities(raw, lowScale).textScaleFactor, 1.0f);

    RuntimeChaosOverrides highScale{};
    highScale.simulateTextScale = 4.0f;
    EXPECT_FLOAT_EQ(tools3000::core::resolveRuntimeCapabilities(raw, highScale).textScaleFactor, 2.25f);

    RuntimeChaosOverrides nanScale{};
    nanScale.simulateTextScale = std::numeric_limits<float>::quiet_NaN();
    EXPECT_FLOAT_EQ(tools3000::core::resolveRuntimeCapabilities(raw, nanScale).textScaleFactor, 1.0f);
}

TEST(RuntimeCapabilitiesTest, EnvParserHandlesTrueFalseNumericClampingAndDefaults) {
    // 1. 全缺失返回安全默认值
    const auto defaults = tools3000::core::parseRuntimeChaosOverrides(
        [](const char*) -> std::optional<std::string> { return std::nullopt; });
    EXPECT_FALSE(defaults.simulateWarp);
    EXPECT_FALSE(defaults.simulateWin10);
    EXPECT_FALSE(defaults.simulateHighContrast);
    EXPECT_FALSE(defaults.simulateReducedMotion);
    EXPECT_FALSE(defaults.simulateTextScale.has_value());
    EXPECT_FALSE(defaults.debugDirtyRects);
    EXPECT_FALSE(defaults.anyActive());

    // 2. 真值大小写与空白容错 + 合法数值解析
    const std::unordered_map<std::string, std::string> enabledMap{
        {"TOOLS3000_SIMULATE_WARP", "1"},
        {"TOOLS3000_SIMULATE_WIN10", " TRUE "},
        {"TOOLS3000_SIMULATE_HIGH_CONTRAST", "Yes"},
        {"TOOLS3000_SIMULATE_REDUCED_MOTION", "\ton\r\n"},
        {"TOOLS3000_SIMULATE_TEXT_SCALE", " 1.5 "},
        {"TOOLS3000_DEBUG_DIRTY_RECTS", "true"},
    };
    const auto enabled = tools3000::core::parseRuntimeChaosOverrides(
        [&](const char* key) -> std::optional<std::string> {
            auto it = enabledMap.find(key);
            if (it == enabledMap.end()) return std::nullopt;
            return it->second;
        });
    EXPECT_TRUE(enabled.simulateWarp);
    EXPECT_TRUE(enabled.simulateWin10);
    EXPECT_TRUE(enabled.simulateHighContrast);
    EXPECT_TRUE(enabled.simulateReducedMotion);
    ASSERT_TRUE(enabled.simulateTextScale.has_value());
    EXPECT_FLOAT_EQ(*enabled.simulateTextScale, 1.5f);
    EXPECT_TRUE(enabled.debugDirtyRects);
    EXPECT_TRUE(enabled.anyActive());

    // 3. 假值与非法布尔字符串均回退 false；文本缩放上下界钳制与非法值忽略
    const std::unordered_map<std::string, std::string> falseAndClampLow{
        {"TOOLS3000_SIMULATE_WARP", "0"},
        {"TOOLS3000_SIMULATE_WIN10", "false"},
        {"TOOLS3000_SIMULATE_HIGH_CONTRAST", "no"},
        {"TOOLS3000_SIMULATE_REDUCED_MOTION", "off"},
        {"TOOLS3000_DEBUG_DIRTY_RECTS", "garbage"},
        {"TOOLS3000_SIMULATE_TEXT_SCALE", "0.25"},
    };
    const auto clampedLow = tools3000::core::parseRuntimeChaosOverrides(
        [&](const char* key) -> std::optional<std::string> {
            auto it = falseAndClampLow.find(key);
            if (it == falseAndClampLow.end()) return std::nullopt;
            return it->second;
        });
    EXPECT_FALSE(clampedLow.simulateWarp);
    EXPECT_FALSE(clampedLow.simulateWin10);
    EXPECT_FALSE(clampedLow.simulateHighContrast);
    EXPECT_FALSE(clampedLow.simulateReducedMotion);
    EXPECT_FALSE(clampedLow.debugDirtyRects);
    ASSERT_TRUE(clampedLow.simulateTextScale.has_value());
    EXPECT_FLOAT_EQ(*clampedLow.simulateTextScale, 1.0f);

    const auto clampedHigh = tools3000::core::parseRuntimeChaosOverrides(
        [](const char* key) -> std::optional<std::string> {
            if (std::string_view(key) == "TOOLS3000_SIMULATE_TEXT_SCALE") {
                return std::string("3.8");
            }
            return std::nullopt;
        });
    ASSERT_TRUE(clampedHigh.simulateTextScale.has_value());
    EXPECT_FLOAT_EQ(*clampedHigh.simulateTextScale, 2.25f);

    for (const char* badScale : {"", "   ", "abc", "1.5x", "nan", "inf"}) {
        const auto invalid = tools3000::core::parseRuntimeChaosOverrides(
            [badScale](const char* key) -> std::optional<std::string> {
                if (std::string_view(key) == "TOOLS3000_SIMULATE_TEXT_SCALE") {
                    return std::string(badScale);
                }
                return std::nullopt;
            });
        EXPECT_FALSE(invalid.simulateTextScale.has_value()) << "Expected nullopt for: " << badScale;
    }
}

TEST(RuntimeCapabilitiesTest, SingletonSnapshotAndRefreshExposeValidBuildAndJson) {
    auto& caps = RuntimeCapabilities::instance();
    const RuntimeCapabilitiesSnapshot initial = caps.snapshot();

    EXPECT_GT(initial.osBuild, 0u);
    EXPECT_GE(initial.revision, 1u);
    EXPECT_GE(initial.textScaleFactor, 1.0f);
    EXPECT_LE(initial.textScaleFactor, 2.25f);
    EXPECT_EQ(caps.isDebugDirtyRectsEnabled(), initial.debugDirtyRects);

    const RuntimeCapabilitiesSnapshot refreshed = caps.refresh();
    EXPECT_EQ(refreshed.osBuild, initial.osBuild);
    EXPECT_GE(refreshed.revision, initial.revision);

    // 验证渲染器回填软件适配器与 HDR 状态并严格用 RAII 还原，避免污染后续用例
    const bool origSoftware = initial.isSoftwareAdapter;
    const bool origHdr = (initial.colorTier == ColorTier::HdrActive);
    struct ScopedRestore {
        RuntimeCapabilities& ref;
        bool sw;
        bool hdr;
        ~ScopedRestore() {
            ref.updateDetectedSoftwareAdapter(sw);
            ref.updateDetectedHdrActive(hdr);
        }
    } restoreGuard{caps, origSoftware, origHdr};

    caps.updateDetectedSoftwareAdapter(true);
    EXPECT_EQ(caps.snapshot().renderTier, RenderTier::SoftwareWarp);

    caps.updateDetectedHdrActive(true);
    EXPECT_EQ(caps.snapshot().colorTier, ColorTier::HdrActive);

    const nlohmann::json j = caps.snapshot().toJson();
    ASSERT_TRUE(j.is_object());
    EXPECT_TRUE(j.contains("osMajor"));
    EXPECT_TRUE(j.contains("osMinor"));
    EXPECT_TRUE(j.contains("osBuild"));
    EXPECT_TRUE(j.contains("isWin11"));
    EXPECT_TRUE(j.contains("isWin1122H2OrNewer"));
    EXPECT_TRUE(j.contains("isWindowsServer"));
    EXPECT_TRUE(j.contains("renderTier"));
    EXPECT_TRUE(j.contains("backdropTier"));
    EXPECT_TRUE(j.contains("colorTier"));
    EXPECT_TRUE(j.contains("textScaleFactor"));
    EXPECT_TRUE(j.contains("highContrast"));
    EXPECT_TRUE(j.contains("reducedMotion"));
    EXPECT_TRUE(j.contains("transparencyEnabled"));
    EXPECT_TRUE(j.contains("dwmCompositionEnabled"));
    EXPECT_TRUE(j.contains("isRemoteSession"));
    EXPECT_TRUE(j.contains("isSoftwareAdapter"));
    EXPECT_TRUE(j.contains("isElevated"));
    EXPECT_TRUE(j.contains("debugDirtyRects"));
    EXPECT_TRUE(j.contains("chaosActive"));
    EXPECT_TRUE(j.contains("revision"));
    EXPECT_EQ(j.at("osBuild").get<uint32_t>(), refreshed.osBuild);
    EXPECT_EQ(j.at("renderTier").get<std::string>(), "software_warp");
    EXPECT_EQ(j.at("colorTier").get<std::string>(), "hdr_active");
    EXPECT_FALSE(j.dump().empty());
}

TEST(RuntimeCapabilitiesTest, WinUtilsVersionChecksFollowRuntimeCapabilitiesSimulateWin10) {
    auto& caps = RuntimeCapabilities::instance();

    wchar_t prevVal[64]{};
    const DWORD prevLen = GetEnvironmentVariableW(
        L"TOOLS3000_SIMULATE_WIN10", prevVal, static_cast<DWORD>(std::size(prevVal)));
    const bool hadPrev = (prevLen > 0 && prevLen < std::size(prevVal));
    const std::wstring savedVal = hadPrev ? std::wstring(prevVal, prevLen) : std::wstring();

    struct ScopedWin10SimRestore {
        RuntimeCapabilities& ref;
        bool had;
        std::wstring orig;
        ~ScopedWin10SimRestore() {
            SetEnvironmentVariableW(
                L"TOOLS3000_SIMULATE_WIN10", had ? orig.c_str() : nullptr);
            (void)ref.refresh();
        }
    } guard{caps, hadPrev, savedVal};

    // 1. 开启 TOOLS3000_SIMULATE_WIN10=1 -> 快照与 WinUtils 双接口同步降级为 false
    ASSERT_TRUE(SetEnvironmentVariableW(L"TOOLS3000_SIMULATE_WIN10", L"1") != FALSE);
    const auto simWin10Snap = caps.refresh();
    EXPECT_FALSE(simWin10Snap.isWin11);
    EXPECT_FALSE(simWin10Snap.isWin1122H2OrNewer);
    EXPECT_FALSE(RuntimeCapabilities::current().isWin11);
    EXPECT_FALSE(RuntimeCapabilities::current().isWin1122H2OrNewer);
    EXPECT_FALSE(tools3000::core::WinUtils::isWindows11OrNewer());
    EXPECT_FALSE(tools3000::core::WinUtils::isWindows1122H2OrNewer());

    // 2. 关闭仿真开关 -> WinUtils 双接口动态恢复并与 RuntimeCapabilities::current() 1:1 对齐
    ASSERT_TRUE(SetEnvironmentVariableW(L"TOOLS3000_SIMULATE_WIN10", nullptr) != FALSE);
    const auto restoredSnap = caps.refresh();
    EXPECT_EQ(tools3000::core::WinUtils::isWindows11OrNewer(), restoredSnap.isWin11);
    EXPECT_EQ(tools3000::core::WinUtils::isWindows1122H2OrNewer(), restoredSnap.isWin1122H2OrNewer);
    EXPECT_EQ(RuntimeCapabilities::current().isWin11, restoredSnap.isWin11);
    EXPECT_EQ(RuntimeCapabilities::current().isWin1122H2OrNewer, restoredSnap.isWin1122H2OrNewer);
}
