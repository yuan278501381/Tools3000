#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SeasonalDecorations.h — Tools3000 离线节日性微醺点缀声明式解析器 (SSOT)
//
// 核心约束：
//   1. 纯离线本地公历 + 农历静态查表（覆盖 2024–2035，0 联网、0 隐私请求）；
//   2. 严格时间盒自动退场：非节日窗口一律返回 SeasonalTheme::None；
//   3. 全球 16 语种文化中立分层：
//      - 圣诞窗口 (12-23 ~ 12-26)：非圣诞文化圈 (ar/tr/id) 降级为冬日初雪 (WinterSnow)；
//      - 跨年窗口 (12-31 ~ 01-02)：全球通用元旦跨年 (NewYear)；
//      - 春节窗口 (农历除夕 ~ 正月初七) 与中秋窗口 (农历八月十四 ~ 八月十六)：
//        仅东亚/中文语言或对应地区偏好生效；
//   4. 开发者调试预览显隐由编译期常量 EXPOSE_SEASONAL_DEBUG_CONTROLS 写死控制；
//   5. 严禁在导出类/API 头文件中内联非模板实现，全部实现下沉至 .cpp。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_SEASONALDECORATIONS_H
#define TOOLS3000_CORE_UTILS_SEASONALDECORATIONS_H

#include "core/utils/Export.h"

#include <cstdint>
#include <string>
#include <string_view>

namespace tools3000::core {

/// ============================================================================
/// 开发者调试预览控制开关（代码级写死常量，与 Rust 侧单一事实源严格同义）
///   - true  : 在常规设置 UI 中展示「调试预览氛围」选项，且允许 previewTheme 覆写；
///   - false : 彻底隐藏设置页中的调试预览选项，并将非测试环境下的 previewTheme 视作 "auto"。
/// 【正式发版前必改】：发布公开正式版前请将本常量与 Rust 侧
///   `src/ui_gpui/gpui_host/src/views/search/seasonal_decorations.rs::EXPOSE_SEASONAL_DEBUG_CONTROLS`
///   同步修改为 false。
/// ============================================================================
inline constexpr bool EXPOSE_SEASONAL_DEBUG_CONTROLS = false;

/// 节日点缀主题枚举（首批 4 套精品阵容 + 文化中立冬日初雪变体）
enum class SeasonalTheme : uint8_t {
    None = 0,
    Christmas = 1,      ///< 圣诞初雪（绒面圣诞帽 + 起伏雪线 + 极淡冰霜角纹）
    WinterSnow = 2,     ///< 冬日初雪（无宗教符号六棱雪晶 + 起伏雪线 + 极淡冰霜角纹）
    NewYear = 3,        ///< 元旦跨年（四角星芒微徽 + 香槟金微光带 + 稀疏金箔微粒）
    SpringFestival = 4, ///< 农历春节（微缩红金小灯笼 + 淡金祥云光棱 + 边角柔晕）
    MidAutumn = 5,      ///< 中秋月华（淡金弯月桂影 + 月华微光带 + 淡云细丝）
};

/// 节日点缀主开关模式
enum class SeasonalDecorationsMode : uint8_t {
    Auto = 0, ///< 默认开启：仅在节日时间盒内自动呈现
    Off = 1,  ///< 手动关闭：全年完全不展示
};

/// 搜索栏节日动效档位（截图工具栏始终纯静态零耗电）
enum class SeasonalMotionMode : uint8_t {
    Static = 0,     ///< 纯静态（0 定时刷新）
    Entrance = 1,   ///< 呼窗轻入场（480ms 轻盈渐显落定后静定 0 CPU）
    GentleSnow = 2, ///< 极低频微飘雪/微光粒（~13 FPS，窗口隐藏或减少动画时立即 0 CPU）
};

/// 公历本地日期（1-based 月与日）
struct SeasonalDate {
    int year = 0;
    int month = 0;
    int day = 0;
};

/// 声明式解析器纯函数入参
struct SeasonalResolveInput {
    SeasonalDate localDate{};
    std::string_view languageTag;                 ///< 如 "zh-CN", "en-US", "ar-SA", "tr-TR", "id-ID"
    std::string_view resolvedRegion;              ///< 如 "CN", "JP", "global"
    std::string_view decorationsMode = "auto";    ///< "auto" | "off"
    std::string_view previewTheme = "auto";       ///< "auto" | 5 个主题 ID 之一
    bool allowDebugPreview = EXPOSE_SEASONAL_DEBUG_CONTROLS;
};

/// 规范化 /general/seasonalDecorations 字符串（未知值回退 "auto"）
TOOLS3000CORE_API std::string normalizeSeasonalDecorationsSetting(std::string_view raw);

/// 规范化 /general/seasonalMotionMode 字符串（未知值回退 "entrance"）
TOOLS3000CORE_API std::string normalizeSeasonalMotionModeSetting(std::string_view raw);

/// 规范化 /general/seasonalPreviewTheme 字符串（未知值回退 "auto"）
TOOLS3000CORE_API std::string normalizeSeasonalPreviewThemeSetting(std::string_view raw);

/// 校验字段是否为合法的 /general/seasonalDecorations 字符串（"auto" | "off"）
TOOLS3000CORE_API bool isValidSeasonalDecorationsSetting(std::string_view raw) noexcept;

/// 校验字段是否为合法的 /general/seasonalMotionMode 字符串（"static" | "entrance" | "gentle_snow"）
TOOLS3000CORE_API bool isValidSeasonalMotionModeSetting(std::string_view raw) noexcept;

/// 校验字段是否为合法的 /general/seasonalPreviewTheme 字符串
TOOLS3000CORE_API bool isValidSeasonalPreviewThemeSetting(std::string_view raw) noexcept;

/// 将 SeasonalTheme 转为规范 ASCII 字符串 ID（"none" | "christmas" | ...）
TOOLS3000CORE_API const char* seasonalThemeToString(SeasonalTheme theme) noexcept;

/// 将字符串 ID 解析为 SeasonalTheme（"auto" 或未知值返回 SeasonalTheme::None）
TOOLS3000CORE_API SeasonalTheme parseSeasonalTheme(std::string_view raw) noexcept;

/// 判定给定语言标签是否属于非圣诞文化圈（ar / tr / id -> 圣诞窗口降级为冬日初雪）
TOOLS3000CORE_API bool isNonChristmasCulture(std::string_view languageTag) noexcept;

/// 判定给定语言标签或地区偏好是否属于东亚农历节日文化圈（春节 / 中秋）
TOOLS3000CORE_API bool isEastAsianLunarCulture(
    std::string_view languageTag,
    std::string_view resolvedRegion) noexcept;

/// 纯函数：根据本地日期、语言/地区偏好与配置解析当前应当展示的节日主题
TOOLS3000CORE_API SeasonalTheme resolveSeasonalTheme(const SeasonalResolveInput& input) noexcept;

/// 获取当前系统本地日期（纯离线 Win32 GetLocalTime）
TOOLS3000CORE_API SeasonalDate currentLocalSeasonalDate() noexcept;

/// 从 ConfigManager 读取 /general/seasonalDecorations（兼容历史 bool 与字符串）
TOOLS3000CORE_API std::string readSeasonalDecorationsSetting();

/// 从 ConfigManager 读取 /general/seasonalMotionMode（默认 "entrance"）
TOOLS3000CORE_API std::string readSeasonalMotionModeSetting();

/// 从 ConfigManager 读取 /general/seasonalPreviewTheme（默认 "auto"）
TOOLS3000CORE_API std::string readSeasonalPreviewThemeSetting();

/// 便捷入口：结合当前本地时间、系统语言/地区与 ConfigManager 解析实时生效主题
TOOLS3000CORE_API SeasonalTheme resolveCurrentSeasonalTheme();

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_SEASONALDECORATIONS_H
