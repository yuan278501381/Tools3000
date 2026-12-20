#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotCornerTypes.h — 屏幕触发角与贴边 8 热区 × 6 模态 × 多显示器单一事实源模型
//
// 职责：
//   1. 定义 8 个物理屏幕热区（4 角落 + 4 贴边）与 6 种交互模态（悬停/左/右/中/滚轮上/下）
//   2. 定义多显示器三态覆写模型（Inherit / Custom / Disabled）与物理显示器拓扑快照
//   3. 100% 兼容既有 HotCorner 四角枚举与 HotCornerConfig 契约
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_HOTCORNER_TYPES_H
#define TOOLS3000_GESTURE_HOTCORNER_TYPES_H

#include <windows.h>
#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_map>

namespace tools3000::gesture {

/// 既有屏幕触发角枚举（保留 100% 向后兼容）
enum class HotCorner {
    None,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight
};

/// 8 热区枚举（4 角落 + 4 贴边，覆盖 Issue #359 与 #360）
enum class HotZone : uint8_t {
    None = 0,
    TopLeft = 1,
    TopRight = 2,
    BottomLeft = 3,
    BottomRight = 4,
    TopEdge = 5,
    BottomEdge = 6,
    LeftEdge = 7,
    RightEdge = 8
};

inline constexpr size_t kHotZoneCount = 8;

inline constexpr std::array<HotZone, kHotZoneCount> kAllHotZones{
    HotZone::TopLeft,
    HotZone::TopRight,
    HotZone::BottomLeft,
    HotZone::BottomRight,
    HotZone::TopEdge,
    HotZone::BottomEdge,
    HotZone::LeftEdge,
    HotZone::RightEdge
};

/// 热区 6 种交互模态（悬停、左键、右键、中键、滚轮上、滚轮下）
enum class HotZoneTrigger : uint8_t {
    Hover = 0,
    LeftClick = 1,
    RightClick = 2,
    MiddleClick = 3,
    WheelUp = 4,
    WheelDown = 5
};

inline constexpr size_t kHotZoneTriggerCount = 6;

inline constexpr std::array<HotZoneTrigger, kHotZoneTriggerCount> kAllHotZoneTriggers{
    HotZoneTrigger::Hover,
    HotZoneTrigger::LeftClick,
    HotZoneTrigger::RightClick,
    HotZoneTrigger::MiddleClick,
    HotZoneTrigger::WheelUp,
    HotZoneTrigger::WheelDown
};

/// 多显示器配置作用域模式
enum class MonitorScopeMode : uint8_t {
    Inherit = 0,   // 继承「全部显示器共用」配置
    Custom = 1,    // 此显示器启用独立 8 热区 × 6 模态配置
    Disabled = 2   // 此显示器禁用全部触发角与贴边
};

/// 单个动作槽位绑定配置（动作命令 + 可选参数，支持 builtin/keys/run/shell/lua 全部 5 模式）
struct HotCornerConfig {
    std::string action;
    std::string commandParam;

    bool empty() const noexcept { return action.empty(); }
    bool operator==(const HotCornerConfig&) const = default;
};

/// 单个热区的 6 模态动作集合
struct HotZoneSlotSet {
    std::array<HotCornerConfig, kHotZoneTriggerCount> triggers{};

    const HotCornerConfig& get(HotZoneTrigger t) const noexcept {
        return triggers[static_cast<size_t>(t)];
    }
    HotCornerConfig& get(HotZoneTrigger t) noexcept {
        return triggers[static_cast<size_t>(t)];
    }
    void set(HotZoneTrigger t, const HotCornerConfig& cfg) {
        triggers[static_cast<size_t>(t)] = cfg;
    }

    bool hasAnyAction() const noexcept {
        for (const auto& cfg : triggers) {
            if (!cfg.action.empty()) return true;
        }
        return false;
    }

    bool hasInteractiveAction() const noexcept {
        for (size_t i = 1; i < kHotZoneTriggerCount; ++i) {
            if (!triggers[i].action.empty()) return true;
        }
        return false;
    }

    size_t configuredCount() const noexcept {
        size_t cnt = 0;
        for (const auto& cfg : triggers) {
            if (!cfg.action.empty()) ++cnt;
        }
        return cnt;
    }

    bool operator==(const HotZoneSlotSet&) const = default;
};

/// 一套完整的 8 热区 × 6 模态配置方案
struct HotZoneProfile {
    std::array<HotZoneSlotSet, kHotZoneCount> zones{};

    static constexpr size_t zoneIndex(HotZone z) noexcept {
        const auto raw = static_cast<size_t>(z);
        return (raw >= 1 && raw <= kHotZoneCount) ? (raw - 1) : 0;
    }

    const HotZoneSlotSet& zone(HotZone z) const noexcept {
        return zones[zoneIndex(z)];
    }
    HotZoneSlotSet& zone(HotZone z) noexcept {
        return zones[zoneIndex(z)];
    }

    const HotCornerConfig& get(HotZone z, HotZoneTrigger t) const noexcept {
        static const HotCornerConfig kEmpty{};
        if (z == HotZone::None) return kEmpty;
        return zones[zoneIndex(z)].get(t);
    }

    void set(HotZone z, HotZoneTrigger t, const HotCornerConfig& cfg) {
        if (z == HotZone::None) return;
        zones[zoneIndex(z)].set(t, cfg);
    }

    bool hasAnyAction() const noexcept {
        for (const auto& z : zones) {
            if (z.hasAnyAction()) return true;
        }
        return false;
    }

    bool hasAnyInteractiveAction() const noexcept {
        for (const auto& z : zones) {
            if (z.hasInteractiveAction()) return true;
        }
        return false;
    }

    bool operator==(const HotZoneProfile&) const = default;
};

/// 单块显示器的独立覆写配置
struct MonitorHotZoneOverride {
    MonitorScopeMode mode = MonitorScopeMode::Inherit;
    HotZoneProfile profile{};

    bool operator==(const MonitorHotZoneOverride&) const = default;
};

/// 物理显示器几何与标识快照
struct MonitorRectInfo {
    std::string id;          ///< 稳定设备标识键（如 "DISPLAY1" 或归一化设备名）
    std::string deviceName;  ///< 原始 Win32 设备名（如 "\\\\.\\DISPLAY1"）
    std::string displayName; ///< 人类可读显示器友好名称（如 "DELL U2723QE"）
    int index = 1;           ///< 1-based 显示序号（主屏优先或按从左到右排列）
    bool isPrimary = false;
    RECT rcMonitor{0, 0, 0, 0};
    double dpiScale = 1.0;
    HMONITOR hMonitor = nullptr;

    int width() const noexcept { return rcMonitor.right - rcMonitor.left; }
    int height() const noexcept { return rcMonitor.bottom - rcMonitor.top; }
};

// ── 键名与枚举转换辅助（单一事实源） ─────────────────────────────────────────

inline constexpr bool isCornerZone(HotZone z) noexcept {
    return z == HotZone::TopLeft || z == HotZone::TopRight ||
           z == HotZone::BottomLeft || z == HotZone::BottomRight;
}

inline constexpr bool isEdgeZone(HotZone z) noexcept {
    return z == HotZone::TopEdge || z == HotZone::BottomEdge ||
           z == HotZone::LeftEdge || z == HotZone::RightEdge;
}

inline constexpr HotZone hotCornerToZone(HotCorner c) noexcept {
    switch (c) {
        case HotCorner::TopLeft:     return HotZone::TopLeft;
        case HotCorner::TopRight:    return HotZone::TopRight;
        case HotCorner::BottomLeft:  return HotZone::BottomLeft;
        case HotCorner::BottomRight: return HotZone::BottomRight;
        default:                     return HotZone::None;
    }
}

inline constexpr HotCorner hotZoneToCorner(HotZone z) noexcept {
    switch (z) {
        case HotZone::TopLeft:     return HotCorner::TopLeft;
        case HotZone::TopRight:    return HotCorner::TopRight;
        case HotZone::BottomLeft:  return HotCorner::BottomLeft;
        case HotZone::BottomRight: return HotCorner::BottomRight;
        default:                   return HotCorner::None;
    }
}

inline constexpr const char* hotZoneToKey(HotZone z) noexcept {
    switch (z) {
        case HotZone::TopLeft:     return "topLeft";
        case HotZone::TopRight:    return "topRight";
        case HotZone::BottomLeft:  return "bottomLeft";
        case HotZone::BottomRight: return "bottomRight";
        case HotZone::TopEdge:     return "topEdge";
        case HotZone::BottomEdge:  return "bottomEdge";
        case HotZone::LeftEdge:    return "leftEdge";
        case HotZone::RightEdge:   return "rightEdge";
        default:                   return "none";
    }
}

inline std::optional<HotZone> hotZoneFromKey(std::string_view key) noexcept {
    if (key == "topLeft")     return HotZone::TopLeft;
    if (key == "topRight")    return HotZone::TopRight;
    if (key == "bottomLeft")  return HotZone::BottomLeft;
    if (key == "bottomRight") return HotZone::BottomRight;
    if (key == "topEdge")     return HotZone::TopEdge;
    if (key == "bottomEdge")  return HotZone::BottomEdge;
    if (key == "leftEdge")    return HotZone::LeftEdge;
    if (key == "rightEdge")   return HotZone::RightEdge;
    return std::nullopt;
}

inline constexpr const char* hotZoneTriggerToKey(HotZoneTrigger t) noexcept {
    switch (t) {
        case HotZoneTrigger::Hover:       return "hover";
        case HotZoneTrigger::LeftClick:   return "leftClick";
        case HotZoneTrigger::RightClick:  return "rightClick";
        case HotZoneTrigger::MiddleClick: return "middleClick";
        case HotZoneTrigger::WheelUp:     return "wheelUp";
        case HotZoneTrigger::WheelDown:   return "wheelDown";
        default:                          return "hover";
    }
}

inline std::optional<HotZoneTrigger> hotZoneTriggerFromKey(std::string_view key) noexcept {
    if (key == "hover")       return HotZoneTrigger::Hover;
    if (key == "leftClick")   return HotZoneTrigger::LeftClick;
    if (key == "rightClick")  return HotZoneTrigger::RightClick;
    if (key == "middleClick") return HotZoneTrigger::MiddleClick;
    if (key == "wheelUp")     return HotZoneTrigger::WheelUp;
    if (key == "wheelDown")   return HotZoneTrigger::WheelDown;
    return std::nullopt;
}

inline constexpr const char* monitorScopeModeToString(MonitorScopeMode mode) noexcept {
    switch (mode) {
        case MonitorScopeMode::Custom:   return "custom";
        case MonitorScopeMode::Disabled: return "disabled";
        case MonitorScopeMode::Inherit:
        default:                         return "inherit";
    }
}

inline MonitorScopeMode monitorScopeModeFromString(std::string_view s) noexcept {
    if (s == "custom")   return MonitorScopeMode::Custom;
    if (s == "disabled") return MonitorScopeMode::Disabled;
    return MonitorScopeMode::Inherit;
}

/// 将 Win32 设备名（如 "\\\\.\\DISPLAY1"）规范化为稳定配置键（"DISPLAY1"）
inline std::string normalizeMonitorDeviceKey(std::string_view rawDevice) {
    std::string out;
    out.reserve(rawDevice.size());
    for (const char ch : rawDevice) {
        if ((ch >= 'A' && ch <= 'Z') || (ch >= 'a' && ch <= 'z') ||
            (ch >= '0' && ch <= '9') || ch == '_' || ch == '-') {
            out.push_back(ch);
        }
    }
    return out.empty() ? std::string("DISPLAY1") : out;
}

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_HOTCORNER_TYPES_H
