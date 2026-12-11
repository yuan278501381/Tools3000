#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ChineseScriptConverter — 离线简繁中文互转引擎（零依赖 · 零网络 · 零额外体积）
//
// 职责:
//   1. 基于 Windows 内置 NLS 字符映射 (LCMapStringEx + LCMAP_SIMPLIFIED_CHINESE /
//      LCMAP_TRADITIONAL_CHINESE) 完成简繁字符级互转，不引入任何第三方词典或网络请求；
//   2. 叠加字符级缺省字形校正（后 -> 後、里 -> 裡、么 -> 麼、後 -> 后、乾 -> 干 等系统遗漏项）与
//      小型常用词组校正表，修正「一简对多繁」处的高频误转（如 头发 -> 頭髮、皇后 -> 皇后、面条 -> 麵條）；
//   3. 自动判定转换方向：选中文本以繁体为主则转为简体，否则转为繁体；
//   4. 方向判定、差异计数、词组校正与配置值解析均为纯算法，可离线单元测试。
//
// 供「全局划词翻译浮窗 · 简繁转换模式」与「选中文本原位简繁转换」快捷键共用（GitHub #152）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TEXT_CHINESESCRIPTCONVERTER_H
#define TOOLS3000_CORE_TEXT_CHINESESCRIPTCONVERTER_H

#include "core/utils/Export.h"

#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>

namespace tools3000::core::text {

/// 中文字形体系
enum class ChineseScript : uint8_t {
    Simplified = 0,
    Traditional = 1,
};

/// 转换方向偏好（Auto = 按文本主体字形自动互转）
enum class ChineseConvertDirection : uint8_t {
    Auto = 0,
    ToTraditional = 1,
    ToSimplified = 2,
};

/// 单次转换结果
struct ChineseScriptConversion {
    bool success = false;                                     // 系统字符映射是否成功
    ChineseScript sourceScript = ChineseScript::Simplified;   // 推断的原文主体字形
    ChineseScript targetScript = ChineseScript::Traditional;  // 实际转换目标字形
    std::wstring text;                                        // 转换结果（失败时为原文）
    size_t changedChars = 0;                                  // 与原文相比发生变化的 UTF-16 码元数
};

class TOOLS3000CORE_API ChineseScriptConverter final {
public:
    ChineseScriptConverter() = delete;

    // ── 系统字符映射（Windows NLS，零依赖） ───────────────────────────────────

    /// 字符级映射（系统映射 + 一简多繁/一繁多简缺省字形校正，不含词组校正）；失败时返回 false 且 out 保持原文
    static bool mapCharacters(std::wstring_view text, ChineseScript target, std::wstring& out);

    /// 完整转换：字符级映射 + 常用词组校正 + 自动方向判定
    static ChineseScriptConversion convert(std::wstring_view text, ChineseConvertDirection direction);

    // ── 纯算法（100% 可离线单元测试） ─────────────────────────────────────────

    /// 统计两段文本逐码元差异数（长度不同时差额计入）
    static size_t countChangedCodeUnits(std::wstring_view a, std::wstring_view b) noexcept;

    /// 自动方向判定：繁体字多于简体字时转为简体，否则转为繁体
    /// @param changesWhenSimplified     原文执行「转简体」时发生变化的码元数（即原文中的繁体字数）
    /// @param changesWhenTraditionalized 原文执行「转繁体」时发生变化的码元数（即原文中的简体字数）
    static ChineseScript chooseAutoTarget(
        size_t changesWhenSimplified, size_t changesWhenTraditionalized) noexcept;

    /// 结合方向偏好解析实际目标字形（显式方向优先，Auto 走 chooseAutoTarget）
    static ChineseScript resolveTargetScript(
        ChineseConvertDirection direction,
        size_t changesWhenSimplified,
        size_t changesWhenTraditionalized) noexcept;

    /// 在字符级映射结果上套用常用词组校正（按原文最长匹配，等长原位覆写）
    /// @return 实际被校正改写的码元数；原文与映射结果长度不一致时安全跳过并返回 0
    static size_t applyPhraseCorrections(
        std::wstring_view source, std::wstring& converted, ChineseScript target);

    /// 校验内置词组校正表全部「源/目标」等长且非空（供单测门禁）
    static bool phraseTablesAreLengthAligned() noexcept;

    /// 内置词组校正表条目数（供单测门禁）
    static size_t phraseCorrectionCount(ChineseScript target) noexcept;

    /// 方向偏好 <-> 配置字符串 ("auto" / "to_traditional" / "to_simplified")
    static ChineseConvertDirection parseDirection(std::string_view raw) noexcept;
    static const char* directionToString(ChineseConvertDirection direction) noexcept;

    /// 将目标字形映射为显式方向偏好
    static ChineseConvertDirection directionForTarget(ChineseScript target) noexcept;

    /// 字形对应的规范语种代码 ("zh-CN" / "zh-TW")
    static const char* scriptLanguageCode(ChineseScript script) noexcept;

    /// 对偶字形
    static ChineseScript oppositeScript(ChineseScript script) noexcept;
};

}  // namespace tools3000::core::text

#endif  // TOOLS3000_CORE_TEXT_CHINESESCRIPTCONVERTER_H
