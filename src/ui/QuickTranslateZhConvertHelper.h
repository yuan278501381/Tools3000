#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickTranslateZhConvertHelper.h — Alt+X 划词浮窗简繁互转模式与全局热键集成辅助
//
// 职责（高内聚拆分，严控 QuickTranslatePopupWindow.cpp 与 main.cpp 行数上限）：
//   1. 定义浮窗简繁模式目标编码协议 ("zh-conv:auto" / "zh-conv:t" / "zh-conv:s")
//   2. 持久化 /translate/quickMode 与 /translate/quickZhDirection
//   3. 封装 OpenCC 离线 0ms 转换、顶栏胶囊文案、下拉菜单追加与互换方向计算
//   4. 集中注册 BuiltinCommand::ConvertChineseScript 与默认留空全局热键
//      "Convert Chinese Script"（严禁与 Alt+Shift+X 原位翻译冲突）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_QUICKTRANSLATEZHCONVERTHELPER_H
#define TOOLS3000_UI_QUICKTRANSLATEZHCONVERTHELPER_H

#include "core/text/ChineseScriptConverter.h"

#include <windows.h>
#include <nlohmann/json.hpp>
#include <string>
#include <string_view>

namespace tools3000::ui {

struct QuickZhConvertOutcome {
    std::string outputUtf8;
    std::string detectedSourceLang;  // "zh-CN" | "zh-TW" | "auto"
    std::string effectiveTargetCode; // "zh-conv:t" | "zh-conv:s" | "zh-conv:auto"
    std::string providerLabelUtf8;
    std::string providerDetailUtf8;
    bool changed = false;
};

class QuickTranslateZhConvertHelper {
public:
    static constexpr const char* kTargetAuto = "zh-conv:auto";
    static constexpr const char* kTargetTrad = "zh-conv:t";
    static constexpr const char* kTargetSimp = "zh-conv:s";

    static constexpr UINT kMenuIdZhAuto = 1300;
    static constexpr UINT kMenuIdZhTrad = 1301;
    static constexpr UINT kMenuIdZhSimp = 1302;

    static constexpr const char* kGlobalHotkeyName = "Convert Chinese Script";
    static constexpr const char* kGlobalHotkeyConfigPath = "/hotkeys/Convert Chinese Script";
    static constexpr const char* kPresetId = "preset.zh_convert_replace";

    static bool isZhConvertTargetCode(std::string_view code) noexcept;
    static tools3000::core::text::ChineseConvertDirection directionForTargetCode(std::string_view code) noexcept;
    static std::string targetCodeForDirection(tools3000::core::text::ChineseConvertDirection dir);

    /// 计算在简繁模式下点击互换按钮后的翻转目标编码
    static std::string swapZhConvertTargetCode(
        std::string_view currentTargetCode,
        std::string_view effectiveTargetCode) noexcept;

    /// 格式化顶栏目标胶囊标签（支持中/英界面）
    static std::string formatPillLabel(
        std::string_view targetCode,
        bool isChineseUi,
        bool isAutoTarget = false);

    /// 向目标语种弹出菜单追加离线简繁互转选项
    static void appendMenuItems(HMENU menu, std::string_view currentTargetPref, bool isChineseUi);

    /// 将弹出菜单命令 ID 映射回简繁目标编码（未命中返回空串）
    static std::string resolveMenuCommand(UINT cmd);

    /// 读取持久化的快速模式偏好（仅当模式为 "zh_convert" 时覆写 ioTargetPref）
    static void loadPersistedTargetPref(std::string& ioTargetPref);

    /// 持久化模式切换（切到简繁记住方向，切回普通语种则恢复 "translate"）
    static void savePersistedTargetPref(std::string_view targetPref);

    /// 执行离线 0ms OpenCC 简繁转换并组装浮窗展示元数据
    static QuickZhConvertOutcome executeOfflineConversion(
        const std::string& inputUtf8,
        std::string_view targetCode,
        bool isChineseUi);

    /// 集中注册 BuiltinCommand::ConvertChineseScript 与全局热键 "Convert Chinese Script"（默认留空不冲突）
    static void registerHostIntegrations();

    /// 处理 preset.zh_convert_replace 动作流热键与全局热键 "Convert Chinese Script" 的单源同步
    static nlohmann::json handlePresetHotkeyUpdate(const std::string& rawHotkey);

    /// 供动作流执行器触发离线原位简繁替换
    static bool dispatchPresetIfMatched(
        std::string_view workflowId,
        POINT cursorPt,
        HWND targetHwnd);
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_QUICKTRANSLATEZHCONVERTHELPER_H
