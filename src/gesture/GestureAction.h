#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// GestureAction — 手势动作抽象
//
// 定义手势触发后执行什么动作:
//   - 发送快捷键 (SendInput)
//   - 运行 Lua 脚本
//   - 执行内置命令 (关闭窗口/最大化/最小化等)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_GESTUREACTION_H
#define TOOLS3000_GESTURE_GESTUREACTION_H

#include "core/commands/BuiltinCommandBus.h"
#include "gesture/GestureRecognizer.h"
#include <windows.h>
#include <optional>
#include <string>
#include <variant>
#include <vector>
#include <functional>
#include <nlohmann/json.hpp>

namespace tools3000::gesture {

/// 动作类型
enum class ActionType {
    SendKeys = 0,       // 发送按键组合 (如 Ctrl+C)
    LuaScript = 1,      // 执行 Lua 脚本
    BuiltinCommand = 2, // 内置命令
    RunProgram = 3,     // 运行外部程序
    ShellCommand = 4,   // 执行 CMD / PowerShell 命令行（支持跟随窗口上下文工作路径）
    None = 5,           // 无动作 / 禁用此手势（显式屏蔽全局同编码手势并静默消费轨迹）
    SendText = 6        // 直接通过 KEYEVENTF_UNICODE 键入任意文本（零剪贴板污染）
};

/// 动作类型枚举最大值（单一事实源，供边界校验与序列化复用）
inline constexpr ActionType kMaxActionType = ActionType::SendText;

inline constexpr bool isValidActionTypeIndex(int rawType) noexcept {
    return rawType >= static_cast<int>(ActionType::SendKeys) &&
           rawType <= static_cast<int>(kMaxActionType);
}

inline constexpr bool isValidActionTypeValue(ActionType type) noexcept {
    return isValidActionTypeIndex(static_cast<int>(type));
}

/// 内置命令枚举（单一事实源下沉至 Tools3000Core.dll，此处通过类型别名 100% 源码兼容导出）
using BuiltinCommand = tools3000::core::BuiltinCommand;
using tools3000::core::kMaxBuiltinCommand;
using tools3000::core::isValidBuiltinCommandIndex;
using tools3000::core::isValidBuiltinCommandValue;

/// 按键定义 (用于 SendKeys 类型)
struct KeyStroke {
    uint8_t modifiers = 0;   // MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN 的组合
    uint16_t virtualKey = 0; // VK_xxx

    /// 从字符串解析 (如 "Ctrl+C"、"Win"、"Ctrl+Shift+Esc")
    static KeyStroke fromString(const std::string& str);
    std::string toString() const;

    /// 判断是否为系统级全局快捷键（Win / Win+* / Ctrl+Shift+Esc / Alt+Tab / 媒体键等），无需前置激活普通应用窗
    bool isGlobalAction() const noexcept;

    /// 通过 SendInput 合成这组按键 (按下修饰键 → 主键 → 逆序释放)
    /// 若提供了 targetWindow 且非全局系统键/多媒体键，则先将输入焦点精准切换至目标窗口。
    void send(void* targetWindow = nullptr) const;
};

/// 手势按键目标：跳过轨迹/Toast 覆盖层，保留设置窗等真实 Tools3000 窗口。
void* resolveGestureKeyTarget(void* candidate, void* gestureStart, void* previousForeground) noexcept;

/// 光标下的顶层窗口，穿透手势轨迹 / toast（它们是 TOPMOST，松手时正压在笔尖上）。
void* windowFromPointSkippingGestureOverlay(int x, int y) noexcept;

/// 动作类型是否必须在收到用户输入的 UI 线程上执行（SendKeys / 内置窗口命令；ActionType::None 返回 false）。
bool gestureActionNeedsInputThread(ActionType type) noexcept;

struct GestureAction;

/// 校验手势动作配置是否合法（ActionType::None 无需快捷键、脚本或程序路径，恒返回 true）
bool gestureActionIsValid(const GestureAction& action) noexcept;

/// 返回指定动作类型的本地化默认名称（ActionType::None 为 "禁用此手势" / "Disable Gesture"）
std::string gestureActionDefaultName(ActionType type);

/// 返回指定动作类型的本地化默认描述（ActionType::None 返回禁用/静默消费说明）
std::string gestureActionDefaultDescription(ActionType type);

/// 解析动作显示名称：若 action.name 含非空白字符则返回原名，否则回退默认名称
std::string gestureActionDisplayName(const GestureAction& action);

/// 解析绘制期实时 HUD 预览标签：优先使用非空规则名称，ActionType::None 名称为空时默认显示 "已禁用" / "Disabled"
std::string gestureActionHudPreviewLabel(const GestureAction& action);

/// 将内置命令枚举转换为规范稳定字符串标识（支持 JSON 与脚本双向往返）
std::string builtinCommandToString(BuiltinCommand cmd);

/// 将枚举名、蛇形别名或数字字符串解析为内置命令枚举
bool tryParseBuiltinCommandString(std::string_view raw, BuiltinCommand& outCmd) noexcept;

/// 返回内置命令的本地化人类可读名称（含一步框选 OCR 识字 / 一步框选 OCR 并复制）
std::string builtinCommandDisplayName(BuiltinCommand cmd);

/// 强制确保系统全局修饰键（Win, Ctrl, Alt, Shift）完全释放，杜绝修饰键粘滞导致鼠标无法点击
/// forceAll = false 时仅释放通过 GetAsyncKeyState 处于逻辑按下态的修饰键；forceAll = true 时无条件补发全部 KEYUP
void ensureAllModifiersReleased(bool forceAll = false) noexcept;

/// 针对单个虚拟键强制补发 KEYUP 释放，杜绝特定按键粘滞
void ensureModifierReleased(WORD vk) noexcept;

/// 跨虚拟桌面切换专用分步确定性时序管线 (next = true 为向右/下一个桌面, false 为向左/上一个桌面)
void executeStagedDesktopSwitch(bool next) noexcept;

/// 获取最近一次由手势按键注入发送的修饰键掩码与时间戳 (用于看门狗精准自愈)
uint8_t getLastInjectedModifiers() noexcept;
DWORD getLastInjectedTick() noexcept;
void clearLastInjectedModifiers() noexcept;

/// 手势动作定义
struct GestureAction {
    ActionType type = ActionType::SendKeys;
    std::string name;                // 人类可读名称 (如 "复制", "粘贴")
    std::string description;         // 描述

    // 根据 type 使用不同字段:
    KeyStroke keyStroke;             // type == SendKeys
    std::string luaScript;           // type == LuaScript (Lua 代码或脚本文件路径)
    std::vector<std::string> requestedPermissions; // type == LuaScript (声明的细粒度权限列表)
    BuiltinCommand builtinCmd = BuiltinCommand::CloseWindow; // type == BuiltinCommand
    std::string builtinParam;        // type == BuiltinCommand (可选参数，如 layoutId / workspaceId)
    std::string programPath;         // type == RunProgram
    std::string programArgs;         // type == RunProgram
    std::string runMode = "always_new"; // type == RunProgram ("activate_or_run" | "toggle_or_run" | "always_new")
    std::string matchCmdLine;        // type == RunProgram (可选命令行/Profile 关键字匹配)
    std::string matchTitle;          // type == RunProgram (可选窗口标题关键字匹配)
    std::string shellType = "powershell";           // type == ShellCommand ("cmd" | "powershell" | "pwsh")
    std::string shellCommand;                       // type == ShellCommand (命令行模板，留空则直接打开终端)
    std::string shellWorkingDirMode = "context_window"; // type == ShellCommand ("context_window" | "custom" | "user_home")
    std::string shellWorkingDir;                    // type == ShellCommand (自定义目录或回退目录)
    std::string shellWindowStyle = "keep_open";     // type == ShellCommand ("hidden" | "normal" | "keep_open")
    bool shellRunAsAdmin = false;                   // type == ShellCommand (默认降权执行，显式开启才提权)
    bool shellUseWindowsTerminal = false;           // type == ShellCommand (可见模式可选优先使用 Windows Terminal)
    std::string text;                               // type == SendText (待键入的 UTF-8 文本，零剪贴板污染)
    bool sendTextShiftEnter = false;                // type == SendText (换行是否使用 Shift+Enter，默认 false 发 VK_RETURN)

    /// 校验当前动作配置是否合法
    bool isValid() const noexcept;

    /// 执行动作 (可传入鼠标下方的目标窗口句柄 HWND 与可选手势空间上下文；ActionType::None 为安全空操作直接返回 true)
    bool execute(void* targetWindow = nullptr,
                 const std::optional<GestureSpatialContext>& spatialContext = std::nullopt) const;

    /// 序列化/反序列化
    nlohmann::json toJson() const;
    static GestureAction fromJson(const nlohmann::json& j);
};

/// 手势映射条目: 方向编码 → 动作
struct GestureMapping {
    std::string id;                  // 唯一标识 (若为空可由 gestureCode 生成)
    bool enabled = true;             // 单项手势启用/禁用
    bool instantExecute = false;     // 识别到方向时立即执行 (无需等待松开按键)
    bool silentToast = false;        // 执行时不显示手势名称卡片
    std::string gestureCode;         // 方向编码 (如 "L", "DR", "L-U-R")
    GestureAction action;

    nlohmann::json toJson() const;
    static GestureMapping fromJson(const nlohmann::json& j);
};

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_GESTUREACTION_H
