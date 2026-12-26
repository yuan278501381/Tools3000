#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// RuntimeCapabilities.h — 全局运行期环境能力单一事实源 (SSOT)
//
// 职责:
//   1. 统一采集并语义化分级 Windows OS 版本/构建号/Server 形态、DWM/透明/高对比度/
//      减动效/系统文本缩放、RDP 远程会话、软件光栅化(WARP)、HDR 活跃态与进程提权状态；
//   2. 提供确定性纯函数 resolveRuntimeCapabilities() 与环境变量解析器，支持开发与 QA
//      通过环境变量混沌覆写 (TOOLS3000_SIMULATE_*) 在单台主力机上 1 秒复现全矩阵降级路径；
//   3. 冷启动零重型 DLL 预载：严禁静态或动态 LoadLibrary 拉起 d3d11/dxgi/multimedia/AI DLL，
//      GPU/HDR 硬件探测结果由渲染管线初始化后通过线程安全回填通道同步。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_RUNTIME_CAPABILITIES_H
#define TOOLS3000_CORE_UTILS_RUNTIME_CAPABILITIES_H

#include "core/utils/Export.h"

#include <nlohmann/json.hpp>

#include <cmath>
#include <cstdint>
#include <functional>
#include <optional>
#include <string>
#include <string_view>

namespace tools3000::core {

/// 运行期环境能力常量（杜绝魔术字面量，全链路单一事实源）
namespace runtime_capabilities_constants {

inline constexpr uint32_t kWin11FirstBuild = 22000u;
inline constexpr uint32_t kWin11BackdropFirstBuild = 22621u;
inline constexpr float kMinTextScaleFactor = 1.0f;
inline constexpr float kMaxTextScaleFactor = 2.25f;
inline constexpr float kDefaultTextScaleFactor = 1.0f;
inline constexpr float kTextScaleCompareEpsilon = 1e-4f;

inline constexpr const char* kEnvSimulateWarp = "TOOLS3000_SIMULATE_WARP";
inline constexpr const char* kEnvSimulateWin10 = "TOOLS3000_SIMULATE_WIN10";
inline constexpr const char* kEnvSimulateHighContrast = "TOOLS3000_SIMULATE_HIGH_CONTRAST";
inline constexpr const char* kEnvSimulateReducedMotion = "TOOLS3000_SIMULATE_REDUCED_MOTION";
inline constexpr const char* kEnvSimulateTextScale = "TOOLS3000_SIMULATE_TEXT_SCALE";
inline constexpr const char* kEnvDebugDirtyRects = "TOOLS3000_DEBUG_DIRTY_RECTS";

}  // namespace runtime_capabilities_constants

/// 渲染硬件能力分级
enum class RenderTier : uint8_t {
    HardwareFull = 0,
    HardwareReduced = 1,
    SoftwareWarp = 2,
};

/// 窗口背景材质能力分级
enum class BackdropTier : uint8_t {
    Win11MicaAndAcrylic = 0,
    LegacySolid = 1,
    HighContrast = 2,
};

/// 显示色彩管线能力分级
enum class ColorTier : uint8_t {
    Sdr8Bit = 0,
    HdrActive = 1,
};

[[nodiscard]] inline constexpr const char* renderTierToString(RenderTier tier) noexcept {
    switch (tier) {
        case RenderTier::HardwareFull:    return "hardware_full";
        case RenderTier::HardwareReduced: return "hardware_reduced";
        case RenderTier::SoftwareWarp:    return "software_warp";
    }
    return "hardware_full";
}

[[nodiscard]] inline constexpr const char* backdropTierToString(BackdropTier tier) noexcept {
    switch (tier) {
        case BackdropTier::Win11MicaAndAcrylic: return "win11_mica_and_acrylic";
        case BackdropTier::LegacySolid:         return "legacy_solid";
        case BackdropTier::HighContrast:        return "high_contrast";
    }
    return "legacy_solid";
}

[[nodiscard]] inline constexpr const char* colorTierToString(ColorTier tier) noexcept {
    switch (tier) {
        case ColorTier::Sdr8Bit:   return "sdr_8bit";
        case ColorTier::HdrActive: return "hdr_active";
    }
    return "sdr_8bit";
}

/// 开发者混沌仿真环境变量覆写集合（默认全部关闭）
struct RuntimeChaosOverrides {
    bool simulateWarp = false;
    bool simulateWin10 = false;
    bool simulateHighContrast = false;
    bool simulateReducedMotion = false;
    std::optional<float> simulateTextScale;
    bool debugDirtyRects = false;

    [[nodiscard]] constexpr bool anyActive() const noexcept {
        return simulateWarp ||
               simulateWin10 ||
               simulateHighContrast ||
               simulateReducedMotion ||
               simulateTextScale.has_value() ||
               debugDirtyRects;
    }

    bool operator==(const RuntimeChaosOverrides&) const noexcept = default;
};

/// 系统底层原始环境探针数据（纯值结构体，支持离线单元测试构造任意 OS/硬件矩阵）
struct RawRuntimeEnvironment {
    uint32_t osMajor = 10u;
    uint32_t osMinor = 0u;
    uint32_t osBuild = 0u;
    bool isWindowsServer = false;
    bool dwmCompositionEnabled = false;
    bool transparencyEnabled = true;
    bool highContrast = false;
    bool reducedMotion = false;
    float textScaleFactor = runtime_capabilities_constants::kDefaultTextScaleFactor;
    bool isRemoteSession = false;
    bool isSoftwareAdapter = false;
    bool isHdrActive = false;
    bool isElevated = false;
};

/// 经策略推导与混沌覆写后的不可变运行期能力快照（线程安全值拷贝）
struct RuntimeCapabilitiesSnapshot {
    uint32_t osMajor = 10u;
    uint32_t osMinor = 0u;
    uint32_t osBuild = 0u;
    bool isWin11 = false;
    bool isWin1122H2OrNewer = false;
    bool isWindowsServer = false;
    RenderTier renderTier = RenderTier::HardwareFull;
    BackdropTier backdropTier = BackdropTier::LegacySolid;
    ColorTier colorTier = ColorTier::Sdr8Bit;
    float textScaleFactor = runtime_capabilities_constants::kDefaultTextScaleFactor;
    bool highContrast = false;
    bool reducedMotion = false;
    bool transparencyEnabled = true;
    bool dwmCompositionEnabled = false;
    bool isRemoteSession = false;
    bool isSoftwareAdapter = false;
    bool isElevated = false;
    bool debugDirtyRects = false;
    bool chaosActive = false;
    uint64_t revision = 0u;

    /// 语义等价性比较（忽略单调递增版本号 revision）
    [[nodiscard]] bool sameCapabilitiesAs(const RuntimeCapabilitiesSnapshot& other) const noexcept {
        return osMajor == other.osMajor &&
               osMinor == other.osMinor &&
               osBuild == other.osBuild &&
               isWin11 == other.isWin11 &&
               isWin1122H2OrNewer == other.isWin1122H2OrNewer &&
               isWindowsServer == other.isWindowsServer &&
               renderTier == other.renderTier &&
               backdropTier == other.backdropTier &&
               colorTier == other.colorTier &&
               std::abs(textScaleFactor - other.textScaleFactor) <
                   runtime_capabilities_constants::kTextScaleCompareEpsilon &&
               highContrast == other.highContrast &&
               reducedMotion == other.reducedMotion &&
               transparencyEnabled == other.transparencyEnabled &&
               dwmCompositionEnabled == other.dwmCompositionEnabled &&
               isRemoteSession == other.isRemoteSession &&
               isSoftwareAdapter == other.isSoftwareAdapter &&
               isElevated == other.isElevated &&
               debugDirtyRects == other.debugDirtyRects &&
               chaosActive == other.chaosActive;
    }

    /// 序列化为只读诊断 JSON（供 system.getRuntimeCapabilities RPC 与 E2E 校验复用）
    [[nodiscard]] nlohmann::json toJson() const {
        return nlohmann::json{
            {"osMajor", osMajor},
            {"osMinor", osMinor},
            {"osBuild", osBuild},
            {"isWin11", isWin11},
            {"isWin1122H2OrNewer", isWin1122H2OrNewer},
            {"isWindowsServer", isWindowsServer},
            {"renderTier", renderTierToString(renderTier)},
            {"backdropTier", backdropTierToString(backdropTier)},
            {"colorTier", colorTierToString(colorTier)},
            {"textScaleFactor", textScaleFactor},
            {"highContrast", highContrast},
            {"reducedMotion", reducedMotion},
            {"transparencyEnabled", transparencyEnabled},
            {"dwmCompositionEnabled", dwmCompositionEnabled},
            {"isRemoteSession", isRemoteSession},
            {"isSoftwareAdapter", isSoftwareAdapter},
            {"isElevated", isElevated},
            {"debugDirtyRects", debugDirtyRects},
            {"chaosActive", chaosActive},
            {"revision", revision},
        };
    }
};

/// 确定性纯函数：根据原始环境探针与混沌覆写推导最终运行期能力快照
[[nodiscard]] TOOLS3000CORE_API RuntimeCapabilitiesSnapshot resolveRuntimeCapabilities(
    const RawRuntimeEnvironment& raw,
    const RuntimeChaosOverrides& chaos) noexcept;

/// 可注入测试的环境变量解析器：将环境变量键值解析为 RuntimeChaosOverrides
[[nodiscard]] TOOLS3000CORE_API RuntimeChaosOverrides parseRuntimeChaosOverrides(
    const std::function<std::optional<std::string>(const char*)>& envLookup);

/// 从当前进程 Win32 环境块读取并解析开发者混沌覆写开关
[[nodiscard]] TOOLS3000CORE_API RuntimeChaosOverrides parseRuntimeChaosOverridesFromEnv();

/// 轻量级采集当前主机的非重型 OS/主题/辅助功能/会话环境（绝不加载 d3d11/dxgi 等重型 DLL）
[[nodiscard]] TOOLS3000CORE_API RawRuntimeEnvironment probeRawRuntimeEnvironment() noexcept;

/// 全局运行期环境能力中枢单例（所有导出成员实现严格下沉至 RuntimeCapabilities.cpp，零 LNK2019）
class TOOLS3000CORE_API RuntimeCapabilities {
public:
    static RuntimeCapabilities& instance();

    /// 线程安全获取当前运行期能力快照
    [[nodiscard]] RuntimeCapabilitiesSnapshot snapshot() const;

    /// 线程安全便捷读取当前运行期能力快照（等价于 instance().snapshot()）
    [[nodiscard]] static RuntimeCapabilitiesSnapshot current();

    /// 重新探测非重型 OS/主题/透明/高对比度/文本缩放/RDP 与混沌变量；仅语义变化时递增 revision
    RuntimeCapabilitiesSnapshot refresh();

    /// 由渲染管线初始化后安全回填真实 GPU 适配器是否为软件光栅化(WARP)
    void updateDetectedSoftwareAdapter(bool isSoftware);

    /// 由显示/色彩探测模块按需回填当前是否处于 HDR 活跃状态
    void updateDetectedHdrActive(bool isHdr);

    /// 渲染热路径无锁原子读取：是否开启 Present1 脏区红框可视化调试
    [[nodiscard]] bool isDebugDirtyRectsEnabled() const noexcept;

private:
    struct Impl;

    RuntimeCapabilities();
    ~RuntimeCapabilities();
    RuntimeCapabilities(const RuntimeCapabilities&) = delete;
    RuntimeCapabilities& operator=(const RuntimeCapabilities&) = delete;

    Impl* m_impl = nullptr;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_RUNTIME_CAPABILITIES_H
