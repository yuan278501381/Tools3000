#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotkeyConflictAdvisor.h — 快捷键外部冲突溯源与智能替代键推荐引擎 (Issue #538)
//
// 职责：
//   1. 基于轻量进程快照（仅 CreateToolhelp32Snapshot 纯内存进程名匹配，零 OpenProcess、零磁盘 I/O）
//      × 内置主流软件默认快捷键指纹库，推断外部快捷键疑似占用软件；
//   2. 基于肌肉记忆优先梯度生成无冲突替代快捷键（自动过滤不安全键、内部已占用键与外部实机探测占用键）；
//   3. 纯函数接口与实机便捷入口解耦，保障 100% 离线确定性单元测试覆盖。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_HOTKEY_HOTKEYCONFLICTADVISOR_H
#define TOOLS3000_CORE_HOTKEY_HOTKEYCONFLICTADVISOR_H

#include "core/utils/Export.h"
#include "core/hotkey/HotkeyManager.h"

#include <cstddef>
#include <functional>
#include <string>
#include <vector>

namespace tools3000::core {

/// 单条热键外部冲突综合诊断建议
struct HotkeyConflictAdvice {
    std::string suspectedOccupant;                  // 空字符串表示未知
    std::vector<std::string> suggestedAlternatives; // 最多 N 个即刻可用的替代快捷键
};

class TOOLS3000CORE_API HotkeyConflictAdvisor {
public:
    static constexpr size_t kDefaultMaxSuggestions = 3;

    /// 采集当前运行中进程的可执行文件名快照（小写去重，仅调用 CreateToolhelp32Snapshot，
    /// 严禁 OpenProcess 读取路径或权限探测，零磁盘 I/O）
    static std::vector<std::string> snapshotRunningProcessNamesLower();

    /// 纯函数：根据目标快捷键定义与当前运行中进程名列表，推断疑似占用软件显示名称。
    /// 未命中任何已知指纹时返回空字符串。
    static std::string inferSuspectedOccupant(
        const HotkeyDef& def,
        const std::vector<std::string>& runningExeNamesLower);

    /// 实机便捷入口：采集进程快照后推断疑似占用软件显示名称。
    static std::string inferSuspectedOccupantLive(const HotkeyDef& def);

    /// 智能推荐无冲突替代快捷键（肌肉记忆优先）：
    /// @param desired              原期望但发生冲突的快捷键
    /// @param internalUsed         当前已占用的全部内部热键定义（自动规避重复）
    /// @param isExternallyOccupied 外部占用探测回调（返回 true 表示已被外部程序/系统占用而跳过；
    ///                             为空时跳过外部实机探测，仅执行安全与内部去重过滤）
    /// @param maxCount             最多返回的推荐数量（默认 3）
    static std::vector<std::string> suggestConflictFreeAlternatives(
        const HotkeyDef& desired,
        const std::vector<HotkeyDef>& internalUsed,
        std::function<bool(const HotkeyDef&)> isExternallyOccupied,
        size_t maxCount = kDefaultMaxSuggestions);

    /// 综合诊断入口：复用单次进程快照与内部已占用集合，一次产出疑似占用者 + 最多 maxCount 个替代键。
    static HotkeyConflictAdvice diagnoseExternalConflict(
        const HotkeyDef& desired,
        const std::vector<HotkeyDef>& internalUsed,
        const std::vector<std::string>& runningExeNamesLower,
        std::function<bool(const HotkeyDef&)> isExternallyOccupied,
        size_t maxCount = kDefaultMaxSuggestions);
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_HOTKEY_HOTKEYCONFLICTADVISOR_H
