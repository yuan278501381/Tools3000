#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// UiI18n.h — Tools3000 原生 C++ 界面 16 语种国际化单一事实源 (SSOT)
//
// 支持语种 (与 i18n/languages.manifest.json 严格一致):
//   - zh-CN (简体中文)      - zh-TW (繁體中文)      - en-US (English / 全局兜底)
//   - ja-JP (日本語)        - ko-KR (한국어)        - ru-RU (Русский)
//   - pt-BR (Português BR)  - es-ES (Español)       - de-DE (Deutsch)
//   - fr-FR (Français)      - pl-PL (Polski)        - tr-TR (Türkçe)
//   - vi-VN (Tiếng Việt)    - it-IT (Italiano)      - id-ID (Bahasa Indonesia)
//   - ar-SA (العربية · RTL)
// 默认遵循 /general/language = "auto"（严格跟随 Windows 系统显示语言），并支持
// 运行期手动切换即时生效（无需重启），原生词典严格按需单语种懒加载。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_I18N_UII18N_H
#define TOOLS3000_CORE_I18N_UII18N_H

#include "core/utils/Export.h"

#include <cstdint>
#include <filesystem>
#include <initializer_list>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {

enum class UiLanguage : uint8_t {
    ZhCN = 0,
    ZhTW = 1,
    EnUS = 2,
    JaJP = 3,
    KoKR = 4,
    RuRU = 5,
    PtBR = 6,
    EsES = 7,
    DeDE = 8,
    FrFR = 9,
    PlPL = 10,
    TrTR = 11,
    ViVN = 12,
    ItIT = 13,
    IdID = 14,
    ArSA = 15,
};

/// 统一单文件自定义语言包 (*.t3klang.json) 元数据契约
struct CustomLanguagePackMeta {
    std::string id;
    std::string name;
    std::string nativeName;
    std::string dir = "ltr";          // "ltr" | "rtl"
    std::string baseLocale = "en-US"; // 规范化为 16 官方语种之一
    std::string appVersion;
    std::string author;
};

/// 自定义语言包目录枚举摘要（仅含元数据与词条计数，不常驻翻译大表）
struct CustomLanguagePackSummary {
    CustomLanguagePackMeta meta;
    std::string filePath;
    std::size_t uiEntryCount = 0;
    std::size_t nativeEntryCount = 0;
    bool isOfficialOverride = false;
    std::string officialTag;
    uint64_t fileSizeBytes = 0;
    int64_t modifiedUnix = 0;
};

/// 自定义语言包导入体检结果
struct CustomLanguagePackValidationResult {
    bool valid = false;
    CustomLanguagePackMeta meta;
    std::size_t uiEntryCount = 0;
    std::size_t nativeEntryCount = 0;
    bool isOfficialOverride = false;
    std::string officialTag;
    std::vector<std::string> errors;
    std::vector<std::string> warnings;
};

class TOOLS3000CORE_API UiI18n {
public:
    static constexpr std::size_t kSupportedLanguageCount = 16;
    static constexpr std::size_t kMaxCustomLanguagePackBytes = 10u * 1024u * 1024u;
    static constexpr int kCustomLanguagePackSchemaVersion = 1;

    /// 判断配置值是否表示「跟随系统语言」("", "auto", "system")
    static bool isFollowSystemSetting(std::string_view rawSetting) noexcept;

    /// 校验自定义语言包安全 ID（仅允许 2..32 字符且匹配 ^[A-Za-z0-9][A-Za-z0-9_-]{1,31}$，严防路径穿越）
    static bool isValidCustomPackId(std::string_view id) noexcept;

    /// 判断配置值是否为自定义扩展语种格式 ("custom:<id>")
    static bool isCustomLanguageSetting(std::string_view rawSetting) noexcept;

    /// 从 "custom:<id>" 中安全提取合法包 ID；格式非法或未通过安全 ID 校验时返回空串
    static std::string extractCustomPackId(std::string_view rawSetting);

    /// 获取自定义语言包存储目录（默认解析为配置根对应数据目录下的 locales/custom）
    static std::filesystem::path getCustomLanguagePackDirectory();

    /// 供自动化测试覆盖自定义语言包存储目录（空路径表示恢复默认解析）
    static void setCustomLanguagePackDirectoryForTest(const std::filesystem::path& dir);

    /// 解析指定安全 ID 对应的 *.t3klang.json 文件路径（ID 非法返回空路径）
    static std::filesystem::path resolveCustomPackFilePath(std::string_view id);

    /// 精确匹配 16 官方语种标签及官方别名（与 parseLanguageTag 不同，未知标签返回 false 而非回退 EnUS）
    static bool tryParseOfficialLanguageTag(std::string_view tag, UiLanguage& outLang) noexcept;

    /// 判断配置值是否为合法的 /general/language 选项（含 "auto"/"system"、全部 16 官方语种及磁盘真实存在的 "custom:<id>"）
    static bool isSupportedLanguageSetting(std::string_view rawSetting) noexcept;

    /// 将任意 BCP-47 语言标签或简写归一化为受支持的 UiLanguage（未知语种回退 EnUS）
    static UiLanguage parseLanguageTag(std::string_view tag) noexcept;

    /// 判断给定官方语种是否为从右到左 (RTL) 书写方向（当前为 ar-SA）
    static bool isRtlLanguage(UiLanguage lang) noexcept;

    /// 判断当前有效界面语言是否为 RTL 书写方向（自定义扩展包或覆盖包显式声明 dir 时优先遵循 meta.dir == "rtl"）
    static bool isRtlLanguage() noexcept;

    /// 判断当前有效界面语言是否为 RTL 书写方向（语义别名，优先遵循活跃自定义包 meta.dir）
    static bool isEffectiveLanguageRtl() noexcept;

    /// 将 UiLanguage 转换为规范 BCP-47 标签（与 i18n/languages.manifest.json 16 语种一致）
    static const char* toCanonicalTag(UiLanguage lang) noexcept;

    /// 获取官方语种标准英文显示名（如 "German", "Chinese (Simplified)"）
    static const char* toOfficialEnglishName(UiLanguage lang) noexcept;

    /// 获取官方语种母语显示名（如 "Deutsch", "简体中文"）
    static const char* toOfficialNativeName(UiLanguage lang) noexcept;

    /// 将 UiLanguage 转换为宽字符 BCP-47 区域名（供 DirectWrite CreateTextFormat 本地化字形整形使用）
    static const wchar_t* toLocaleNameW(UiLanguage lang) noexcept;

    /// 探测当前 Windows 系统显示语言并映射至受支持的 UiLanguage（未知语种回退 EnUS）
    static UiLanguage detectSystemLanguage();

    /// 返回当前 Windows 系统显示语言映射后的规范 BCP-47 标签
    static std::string getSystemLanguageTag();

    /// 返回当前 Windows 原始系统显示区域标签（如 "de-DE", "uk-UA"，供设置页与诊断展示）
    static std::string getRawSystemLocaleTag();

    /// 将任意原始区域标签归一化为零隐私 OS 主语言粗桶（匹配 languages.manifest.json telemetryOsPrimaryBuckets）
    static std::string normalizeOsPrimaryLangBucket(std::string_view rawLocaleTag);

    /// 探测当前 Windows 系统的零隐私 OS 主语言粗桶（26 值白名单，用于 /v1/latest &ol=）
    static std::string detectSystemOsPrimaryLangBucket();

    /// 历史英文兜底用户自动升级迁移：未显式锁定英语且系统为非 EN/非 ZH-CN 受支持语种时重置为 "auto"
    static bool migrateFallbackEnglishPreferenceIfApplicable();

    /// 纯逻辑可测入口：按给定系统语言执行历史英文兜底偏好迁移
    static bool migrateFallbackEnglishPreferenceForSystemLang(UiLanguage detectedSystemLang);

    /// 解析当前有效界面语言（读取 /general/language，默认 "auto" 跟随系统）
    static UiLanguage getEffectiveLanguage();

    /// 返回当前有效界面语言的规范 BCP-47 标签
    static std::string getEffectiveLanguageTag();

    /// 更新运行期缓存的语言配置（由 main 启动与 MessageBridge 收到语言切换后调用）
    static void setConfiguredLanguage(std::string_view rawSetting);

    /// 预热并重新加载当前语种的原生词典（resources/locales/native/<tag>.json）
    static void reloadCurrentCatalog();

    /// 返回当前活跃的自定义扩展包或官方语种精校覆盖包 ID（无活跃包时返回空串）
    static std::string getActiveCustomPackId();

    /// 返回当前活跃自定义扩展包或官方覆盖包的元数据（无活跃包时返回 std::nullopt）
    static std::optional<CustomLanguagePackMeta> getActiveCustomPackMeta();

    /// 将任意语言配置值（含 "custom:<id>" 与 "auto"）安全解析为 16 官方白名单规范标签（零 PII 泄露自定义包名）
    static std::string resolveBaseLanguageTagForSetting(std::string_view rawSetting);

    /// 热重载自定义语言包缓存（立即释放旧自定义覆盖层，下次访问按需单包重载）
    static void reloadCustomPacks();

    /// 枚举 locales/custom/ 下所有合法自定义语言包的轻量摘要（按需读盘，绝不常驻 ui/native 内容）
    static std::vector<CustomLanguagePackSummary> listCustomLanguagePacks();

    /// 按需从磁盘读取指定自定义包的元数据与 ui JSON 片段（绝不常驻内存）
    static bool loadCustomLanguagePackUiPayload(
        std::string_view id,
        CustomLanguagePackMeta& outMeta,
        std::string& outUiJson,
        bool& outIsOfficialOverride,
        std::string& outOfficialTag);

    /// 按需读取指定自定义包的非空 native 映射（供导出合并当前精校覆盖使用）
    static std::map<std::string, std::string> loadCustomPackNativeEntries(std::string_view id);

    /// 读取任意官方语种的完整原生词条集合供单文件语言包导出（zh-CN 优先读取官方简体中文真值词典，回退亦绝不输出英文原键占位）
    static std::map<std::string, std::string> loadNativeEntriesForExport(UiLanguage baseLang);

    /// 判定自定义语言包原生条目是否为“未翻译恒等英文原键毒化条目”（防老旧导出包把非英语界面反向覆写成英文）
    static bool isUntranslatedIdentityNativeOverlayEntry(
        UiLanguage targetLang,
        std::string_view key,
        std::string_view value,
        std::string_view builtInZh,
        std::string_view builtInEn) noexcept;

    /// 对 *.t3klang.json 原文执行严格结构、编码、插值、占位符对齐与 Emoji 体检
    static CustomLanguagePackValidationResult validateCustomLanguagePackJson(std::string_view rawJson);

    /// 翻译宽字符原生 UI 文案（zh-CN 直返 zh，en-US 直返 en，其余 14 语种按需 O(1) 查表，缺失时安全回退 en）
    static std::wstring trW(std::wstring_view zh, std::wstring_view en);

    /// 翻译宽字符原生 UI 文案并返回稳定只读指针（生命周期与进程一致，专供返回 const wchar_t* 的辅助函数）
    static const wchar_t* trWCstr(const wchar_t* zh, const wchar_t* en) noexcept;

    /// 翻译 UTF-8 窄字符原生 UI 文案
    static std::string trUtf8(std::string_view zh, std::string_view en);

    /// 翻译 UTF-8 窄字符原生 UI 文案并返回稳定只读指针（生命周期与进程一致）
    static const char* trUtf8Cstr(const char* zh, const char* en) noexcept;

    /// 兼容显式 bool isZh 参量的宽字符翻译（zh-CN/en-US 尊重显式参量，其余 14 语种走原生词典查表）
    static const wchar_t* trWCstrFor(bool preferZhWhenDefault, const wchar_t* zh, const wchar_t* en) noexcept;

    /// 兼容显式 bool isZh 参量的 UTF-8 翻译
    static const char* trUtf8CstrFor(bool preferZhWhenDefault, const char* zh, const char* en) noexcept;

    /// 翻译含位置占位符 ({0}, {1}, ...) 的宽字符原生 UI 模板（永不抛出格式化异常，支持日/韩/俄等语序重排）
    static std::wstring trFmtW(std::wstring_view zhFmt, std::wstring_view enFmt,
                               std::initializer_list<std::wstring_view> args);

    /// 翻译含位置占位符 ({0}, {1}, ...) 的 UTF-8 原生 UI 模板
    static std::string trFmtUtf8(std::string_view zhFmt, std::string_view enFmt,
                                 std::initializer_list<std::string_view> args);

    /// 供自动化测试覆盖运行期语言（空串表示清除覆盖，恢复读取 ConfigManager）
    static void setLanguageOverrideForTest(std::string_view rawSetting);

    /// 供自动化测试指定自定义词典目录（空路径表示恢复默认 EXE 相对路径探测）
    static void setCatalogDirectoryForTest(const std::filesystem::path& dir);

    /// 查询指定语种的原生词典是否成功加载以及已载入词条数（供单测门禁断言）
    static std::size_t getLoadedEntryCount(UiLanguage lang);

    /// 查询指定语种词典槽位当前是否已被按需载入内存（不触发磁盘加载，专供懒加载单测断言）
    static bool isCatalogLoadedForTest(UiLanguage lang) noexcept;

    /// 查询当前自定义原生覆盖层是否已按需载入内存（不触发磁盘加载，专供懒加载单测断言）
    static bool isCustomNativeOverlayLoadedForTest() noexcept;

    /// 清空当前内存词典缓存（专供单测验证严格按需懒加载）
    static void resetCatalogCacheForTest();
};

/// 便捷全局翻译函数（委托至 UiI18n 单一事实源）
TOOLS3000CORE_API std::wstring trW(std::wstring_view zh, std::wstring_view en);
TOOLS3000CORE_API const wchar_t* trWCstr(const wchar_t* zh, const wchar_t* en) noexcept;
TOOLS3000CORE_API std::string trUtf8(std::string_view zh, std::string_view en);
TOOLS3000CORE_API const char* trUtf8Cstr(const char* zh, const char* en) noexcept;
TOOLS3000CORE_API const wchar_t* trWCstrFor(bool preferZhWhenDefault, const wchar_t* zh, const wchar_t* en) noexcept;
TOOLS3000CORE_API const char* trUtf8CstrFor(bool preferZhWhenDefault, const char* zh, const char* en) noexcept;
TOOLS3000CORE_API std::wstring trFmtW(std::wstring_view zhFmt, std::wstring_view enFmt,
                                      std::initializer_list<std::wstring_view> args);
TOOLS3000CORE_API std::string trFmtUtf8(std::string_view zhFmt, std::string_view enFmt,
                                        std::initializer_list<std::string_view> args);

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_I18N_UII18N_H
