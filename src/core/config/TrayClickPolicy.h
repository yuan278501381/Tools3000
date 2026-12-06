#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TrayClickPolicy.h — 系统托盘左键单击行为与快捷功能注册表单一事实源 (SSOT)
//
// 设计原则:
//   - 驻留 core 层零外部依赖，供 MessageBridge、TrayIcon、main.cpp 与单元测试共享；
//   - 新增托盘快捷触发功能只需追加此表与分发器，符合开放封闭原则 (OCP)。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_CONFIG_TRAYCLICKPOLICY_H
#define TOOLS3000_CORE_CONFIG_TRAYCLICKPOLICY_H

#include <array>
#include <string>
#include <string_view>

namespace tools3000::core {

inline constexpr std::string_view kDefaultTrayLeftClickAction = "double_click";
inline constexpr std::string_view kDefaultTrayLeftClickFeature = "screenshot";
inline constexpr uint32_t kTrayTooltipClearDelayMs = 35;

inline constexpr std::array<std::string_view, 4> kValidTrayLeftClickActions = {
    "double_click",
    "open_settings",
    "open_menu",
    "trigger_feature",
};

/// 托盘左键「单击触发功能」默认有序注册表（第 1 项为区域截图，兼顾 Snipaste 习惯与全套件效率入口）
inline constexpr std::array<std::string_view, 8> kValidTrayLeftClickFeatures = {
    "screenshot",     // 区域截图（默认首选）
    "recording",      // 开始 / 停止录屏
    "ocr",            // 离线 OCR 识字
    "pin_paste",      // 剪贴板贴图
    "clipboard",      // 剪贴板历史
    "search",         // 全局秒搜
    "translate",      // 划词 / 剪贴板翻译
    "pause_gesture",  // 暂停 / 恢复鼠标手势
};

inline constexpr bool isValidTrayLeftClickAction(std::string_view value) noexcept {
    for (const auto item : kValidTrayLeftClickActions) {
        if (item == value) return true;
    }
    return false;
}

inline constexpr bool isValidTrayLeftClickFeature(std::string_view value) noexcept {
    for (const auto item : kValidTrayLeftClickFeatures) {
        if (item == value) return true;
    }
    return false;
}

inline std::string normalizeTrayLeftClickAction(std::string_view value) {
    return isValidTrayLeftClickAction(value)
        ? std::string(value)
        : std::string(kDefaultTrayLeftClickAction);
}

inline std::string normalizeTrayLeftClickFeature(std::string_view value) {
    return isValidTrayLeftClickFeature(value)
        ? std::string(value)
        : std::string(kDefaultTrayLeftClickFeature);
}

/// 判定该功能在托盘左键单击触发前是否需要短暂让出 1 帧让系统托盘 Tooltip 气泡消失，
/// 避免 Windows 托盘黑色悬停提示框被直接冻结进截图/录屏/OCR 桌面底图。
inline constexpr bool trayFeatureNeedsTooltipClearDelay(std::string_view feature) noexcept {
    return feature == "screenshot" || feature == "recording" || feature == "ocr";
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_CONFIG_TRAYCLICKPOLICY_H
