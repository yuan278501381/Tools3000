#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// GestureProfile — 手势配置集
//
// 每个 Profile 包含一组手势 → 动作的映射。
// 全局默认 Profile + 按应用的专属 Profile（如浏览器专用）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_GESTUREPROFILE_H
#define TOOLS3000_GESTURE_GESTUREPROFILE_H

#include "gesture/GestureAction.h"
#include <string>
#include <vector>
#include <unordered_map>
#include <optional>
#include <nlohmann/json.hpp>

namespace tools3000::gesture {

/// 触发方式三态模型
enum class TriggerModeState : uint8_t {
    Default = 0,   // 继承全局默认
    Enabled = 1,   // 强制启用
    Disabled = 2   // 强制禁用
};

inline std::string triggerStateToString(TriggerModeState state) {
    switch (state) {
        case TriggerModeState::Enabled:  return "enabled";
        case TriggerModeState::Disabled: return "disabled";
        case TriggerModeState::Default:
        default:                         return "default";
    }
}

inline TriggerModeState triggerStateFromString(const std::string& str) {
    if (str == "enabled" || str == "1")  return TriggerModeState::Enabled;
    if (str == "disabled" || str == "2") return TriggerModeState::Disabled;
    return TriggerModeState::Default;
}

class GestureProfile {
public:
    explicit GestureProfile(const std::string& name = "default");

    /// Profile 名称
    const std::string& name() const { return m_name; }

    /// 添加或更新手势映射
    void addMapping(const GestureMapping& mapping);

    /// 删除手势映射
    void removeMapping(const std::string& gestureCode);

    /// 启用/禁用单个手势
    void setMappingEnabled(const std::string& gestureCode, bool enabled);

    /// 根据手势编码查找生效的动作 (若手势被禁用则返回 nullopt)
    std::optional<GestureAction> findAction(const std::string& gestureCode) const;

    /// 查找完整手势映射条目
    std::optional<GestureMapping> findMapping(const std::string& gestureCode) const;

    /// 调整手势顺序 (通过新的手势编码顺序列表)
    void reorderMappings(const std::vector<std::string>& orderedCodes);

    /// 移动手势顺序 (上移/下移)
    bool moveMapping(size_t fromIndex, size_t toIndex);

    /// 检查手势编码是否已存在
    bool hasGesture(const std::string& gestureCode) const;

    /// 检测手势冲突（前缀冲突: "L" 和 "L-U" 冲突）
    std::vector<std::string> detectConflicts(const std::string& gestureCode) const;

    /// 获取所有映射
    const std::vector<GestureMapping>& getMappings() const { return m_mappings; }

    /// 清除所有映射
    void clearMappings() { m_mappings.clear(); m_codeIndex.clear(); }

    /// 触发方式三态管控
    TriggerModeState getTriggerState(const std::string& triggerKey) const;
    void setTriggerState(const std::string& triggerKey, TriggerModeState state);
    void setAllTriggerStates(TriggerModeState state);
    const std::unordered_map<std::string, TriggerModeState>& getAllTriggerStates() const { return m_triggerStates; }

    /// 创建默认全局 Profile
    static GestureProfile createDefaultGlobal();

    /// 创建浏览器专用 Profile
    static GestureProfile createBrowserProfile();

    /// 创建桌面特殊目标专属 Profile
    static GestureProfile createDesktopProfile();

    /// 创建任务栏特殊目标专属 Profile
    static GestureProfile createTaskbarProfile();

    /// 序列化
    nlohmann::json toJson() const;
    static GestureProfile fromJson(const nlohmann::json& j);

private:
    std::string m_name;
    std::vector<GestureMapping> m_mappings;
    std::unordered_map<std::string, size_t> m_codeIndex;  // gestureCode → m_mappings 索引
    std::unordered_map<std::string, TriggerModeState> m_triggerStates; // 触发方式三态状态表

    void rebuildIndex();
};

/// 分层覆盖解析来源（Aitiy 级应用优先覆写 + 显式禁用阻断 + 全局无缝继承模型）
enum class EffectiveMappingOrigin : uint8_t {
    None = 0,          // 应用与全局均未定义该手势
    AppOverride,       // 当前应用 Profile 显式定义且启用
    AppDisabled,       // 当前应用 Profile 显式定义且禁用 (enabled == false)，彻底阻断不回退全局
    GlobalInherited,   // 当前应用未定义（或当前即为全局 Profile），无缝继承全局 Profile 启用条目
    GlobalDisabled,    // 仅全局 Profile 定义但已禁用
};

/// 单一事实源解析结果（供实时 HUD、最终执行、形状兜底与测试沙盒统一复用）
struct EffectiveMappingResult {
    EffectiveMappingOrigin origin = EffectiveMappingOrigin::None;
    std::optional<GestureMapping> mapping;
    std::string sourceProfileName;

    bool isActive() const noexcept {
        return (origin == EffectiveMappingOrigin::AppOverride ||
                origin == EffectiveMappingOrigin::GlobalInherited) &&
               mapping.has_value() && mapping->enabled;
    }

    bool isExplicitlyBlockedByApp() const noexcept {
        return origin == EffectiveMappingOrigin::AppDisabled;
    }

    bool isDisabled() const noexcept {
        return origin == EffectiveMappingOrigin::AppDisabled ||
               origin == EffectiveMappingOrigin::GlobalDisabled;
    }
};

/// 单一事实源：按 Aitiy 分层覆盖模型解析手势最终生效映射
///   - 应用 Profile 显式定义且 enabled == true  -> AppOverride（执行本应用覆写动作）
///   - 应用 Profile 显式定义且 enabled == false -> AppDisabled（阻断执行且绝不回退全局）
///   - 应用 Profile 未定义该手势 -> 无缝继承 globalProfile("default") 中启用的同名手势
EffectiveMappingResult resolveEffectiveMapping(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& globalProfile,
    const std::string& gestureCode);

/// 单一事实源便捷入口：返回最终生效的手势动作；应用显式禁用或未命中均返回 std::nullopt
std::optional<GestureAction> resolveEffectiveAction(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& globalProfile,
    const std::string& gestureCode);

/// 一次性安全迁移（Issue #481）：仅当已保存的 "browser" Profile 仍包含旧出厂误覆写的
/// `D-R -> SendKeys Ctrl+V (粘贴/Paste)` 时将其移除，让浏览器 D-R 自然继承全局默认的「关闭标签页」；
/// 绝不误删用户自己修改或重新绑定的任何 D-R 规则。
bool migrateLegacyBrowserProfileDR(GestureProfile& browserProfile);

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_GESTUREPROFILE_H
