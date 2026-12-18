#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ChineseScriptConverter.h — 离线 OpenCC 中文简繁互转核心引擎
//
// 职责：
//   - 惰性加载并解压内置 OpenCC 官方词典包 (resources/opencc/t3k_opencc.bin)
//   - 支持 4 档专业转换标准：
//       * Standard      (OpenCC 标准繁简 s2t / t2s)
//       * Taiwan        (台湾正体字形 s2tw / tw2s)
//       * TaiwanPhrases (台湾正体含惯用词 s2twp / tw2sp)
//       * HongKong      (香港繁体字形 s2hk / hk2s)
//   - 支持自动方向检测、强制转繁、强制转简与 CJK 兼容表意文字规范化
//   - 词典缺失时自动无感降级 Windows LCMapStringEx 兜底，永不崩溃
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TEXT_CHINESE_SCRIPT_CONVERTER_H
#define TOOLS3000_CORE_TEXT_CHINESE_SCRIPT_CONVERTER_H

#include "core/utils/Export.h"

#include <cstddef>
#include <string>
#include <string_view>

namespace tools3000::core::text {

enum class ChineseConvertDirection {
    Auto = 0,          ///< 自动识别当前文本字形偏向：偏简转繁，偏繁转简
    ToTraditional = 1, ///< 强制简体 -> 繁体
    ToSimplified = 2,  ///< 强制繁体 -> 简体
};

enum class ChineseConvertProfile {
    Standard = 0,      ///< OpenCC 标准繁简 (s2t / t2s)
    Taiwan = 1,        ///< 台湾正体标准字形 (s2tw / tw2s)
    TaiwanPhrases = 2, ///< 台湾正体含地区惯用词 (s2twp / tw2sp)
    HongKong = 3,      ///< 香港繁体字形 (s2hk / hk2s)
};

enum class ChineseScriptKind {
    Unknown = 0,
    Simplified = 1,
    Traditional = 2,
    Mixed = 3,
};

struct ChineseConvertResult {
    std::wstring text;
    ChineseScriptKind detectedSource = ChineseScriptKind::Unknown;
    ChineseScriptKind targetScript = ChineseScriptKind::Unknown;
    size_t changedChars = 0;
    bool changed = false;
    bool usedOpenCcDictionary = false;
};

struct ChineseConvertResultUtf8 {
    std::string text;
    ChineseScriptKind detectedSource = ChineseScriptKind::Unknown;
    ChineseScriptKind targetScript = ChineseScriptKind::Unknown;
    size_t changedChars = 0;
    bool changed = false;
    bool usedOpenCcDictionary = false;
};

class TOOLS3000CORE_API ChineseScriptConverter {
public:
    /// 将宽字符串按指定方向与区域标准离线转换为简体或繁体
    static ChineseConvertResult convert(
        std::wstring_view input,
        ChineseConvertDirection direction = ChineseConvertDirection::Auto,
        ChineseConvertProfile profile = ChineseConvertProfile::Standard);

    /// 将 UTF-8 字符串按指定方向与区域标准离线转换为简体或繁体
    static ChineseConvertResultUtf8 convertUtf8(
        std::string_view inputUtf8,
        ChineseConvertDirection direction = ChineseConvertDirection::Auto,
        ChineseConvertProfile profile = ChineseConvertProfile::Standard);

    /// 检测给定文本的主导中文字形
    static ChineseScriptKind detectScript(
        std::wstring_view input,
        ChineseConvertProfile profile = ChineseConvertProfile::Standard);

    /// 判断给定文本是否包含任意中文汉字（BMP / 扩展区）
    static bool containsHanCharacters(std::wstring_view input) noexcept;

    /// 判断 OpenCC 压缩词典包是否已成功加载（首次调用触发惰性加载）
    static bool isDictionaryLoaded();

    /// 配置字符串解析与序列化（单一事实源）
    static ChineseConvertDirection parseDirection(std::string_view value) noexcept;
    static std::string directionToString(ChineseConvertDirection direction);

    static ChineseConvertProfile parseProfile(std::string_view value) noexcept;
    static std::string profileToString(ChineseConvertProfile profile);

    static std::string scriptKindToString(ChineseScriptKind kind);
};

} // namespace tools3000::core::text

#endif // TOOLS3000_CORE_TEXT_CHINESE_SCRIPT_CONVERTER_H
