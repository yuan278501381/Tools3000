// ─────────────────────────────────────────────────────────────────────────────
// test_i18n_overlay_v1722.inc — GitHub Issue #534 截屏中英混排根治与自愈防回退单测切片
//
// 验证覆盖：
//   1. zh-CN 官方导出源 100% 纯简体中文真值（0 英文原键退化），且缺失 zh-CN.json 回退不毒化；
//   2. 运行期未翻译恒等英文原键防毒害自愈守卫（#534 老用户旧包自动恢复纯中文，同时保留合法中文定制）；
//   3. FeedbackDiagnosticService 环境快照显性暴露 activeCustomLanguagePack（覆盖/扩展/无覆盖三态）。
// ─────────────────────────────────────────────────────────────────────────────

#include "core/config/ConfigManager.h"
#include "core/diagnostics/FeedbackDiagnosticService.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"

#include <windows.h>

#include <filesystem>
#include <fstream>
#include <string>

namespace {

std::filesystem::path findRepoNativeCatalogDirForV1722() {
    std::error_code ec;
    const auto relNativeDir = std::filesystem::path(L"resources") / L"locales" / L"native";
    std::filesystem::path probe = std::filesystem::current_path(ec);
    for (int depth = 0; depth < 6 && !probe.empty(); ++depth) {
        if (std::filesystem::exists(probe / relNativeDir / L"zh-CN.json", ec) &&
            std::filesystem::exists(probe / relNativeDir / L"zh-TW.json", ec)) {
            return probe / relNativeDir;
        }
        probe = probe.parent_path();
    }
    return {};
}

struct ScopedI18nOverlayV1722Guard {
    std::filesystem::path tempRoot;
    std::filesystem::path origCfgDir;
    std::string origCfgLang;
    bool origCfgLangExplicit = false;
    tools3000::core::LogLanguage origLogLang = tools3000::core::LogLanguage::EnUS;

    ~ScopedI18nOverlayV1722Guard() {
        using namespace tools3000::core;
        auto& cfg = ConfigManager::instance();
        cfg.set<std::string>("/general/language", origCfgLang);
        cfg.set<bool>("/general/languageExplicit", origCfgLangExplicit);
        cfg.shutdown();
        if (!origCfgDir.empty()) {
            std::error_code dirEc;
            if (std::filesystem::exists(origCfgDir, dirEc)) {
                (void)cfg.initialize(origCfgDir);
            }
        }
        UiI18n::setLanguageOverrideForTest("");
        UiI18n::setCatalogDirectoryForTest({});
        UiI18n::setCustomLanguagePackDirectoryForTest({});
        UiI18n::resetCatalogCacheForTest();
        Logger::setLanguage(
            origLogLang == LogLanguage::ZhCN
                ? "zh-CN"
                : (origLogLang == LogLanguage::ZhTW ? "zh-TW" : "en-US"));
        std::error_code remEc;
        if (!tempRoot.empty()) {
            std::filesystem::remove_all(tempRoot, remEc);
        }
    }
};

}  // namespace

TEST(UiI18nOverlayV1722Test, ZhCnExportRoundTripHasZeroEnglishIdentityPoisoning) {
    using namespace tools3000::core;

    const auto nativeCatalogDir = findRepoNativeCatalogDirForV1722();
    ASSERT_FALSE(nativeCatalogDir.empty());

    std::error_code ec;
    const auto tempRoot = std::filesystem::temp_directory_path(ec) /
        (L"Tools3000_I18nExportV1722_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    const auto tempCfgDir = tempRoot / L"config";
    const auto fallbackOnlyDir = tempRoot / L"fallback_catalogs";
    std::filesystem::create_directories(tempCfgDir, ec);
    std::filesystem::create_directories(fallbackOnlyDir, ec);

    auto& cfg = ConfigManager::instance();
    ScopedI18nOverlayV1722Guard guard{
        tempRoot,
        cfg.configFilePath().parent_path(),
        cfg.get<std::string>("/general/language", "auto"),
        cfg.get<bool>("/general/languageExplicit", false),
        Logger::getLanguage(),
    };

    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempCfgDir));
    UiI18n::setCatalogDirectoryForTest(nativeCatalogDir);
    UiI18n::setCustomLanguagePackDirectoryForTest(tempRoot / L"locales" / L"custom");
    UiI18n::resetCatalogCacheForTest();

    // 1. 导出 zh-CN 原生映射：键数与 de-DE / zh-TW 100% 同构，且全部为纯正简体中文，0 英文原键退化
    const auto zhExport = UiI18n::loadNativeEntriesForExport(UiLanguage::ZhCN);
    const auto deExport = UiI18n::loadNativeEntriesForExport(UiLanguage::DeDE);
    ASSERT_GE(zhExport.size(), 1800u);
    EXPECT_EQ(zhExport.size(), deExport.size());

    ASSERT_TRUE(zhExport.contains("Inpaint"));
    EXPECT_EQ(zhExport.at("Inpaint"), "智能消除");
    ASSERT_TRUE(zhExport.contains("More tools"));
    EXPECT_EQ(zhExport.at("More tools"), "更多工具");
    ASSERT_TRUE(zhExport.contains("Shell"));
    EXPECT_EQ(zhExport.at("Shell"), "外壳");
    ASSERT_TRUE(zhExport.contains("Beautify"));
    EXPECT_EQ(zhExport.at("Beautify"), "美化外壳");
    ASSERT_TRUE(zhExport.contains("Watermark"));
    EXPECT_EQ(zhExport.at("Watermark"), "截图水印");
    ASSERT_TRUE(zhExport.contains("QR Code"));
    EXPECT_EQ(zhExport.at("QR Code"), "二维码");
    ASSERT_TRUE(zhExport.contains("Eraser"));
    EXPECT_EQ(zhExport.at("Eraser"), "橡皮擦");
    ASSERT_TRUE(zhExport.contains("Customize Toolbar & Shortcuts"));
    EXPECT_EQ(zhExport.at("Customize Toolbar & Shortcuts"), "自定义工具栏 & 快捷键");
    ASSERT_TRUE(zhExport.contains("绘图标注||Annotate"));
    EXPECT_EQ(zhExport.at("绘图标注||Annotate"), "绘图标注");
    ASSERT_TRUE(zhExport.contains("Effects & edits"));
    EXPECT_EQ(zhExport.at("Effects & edits"), "强调与编辑");
    ASSERT_TRUE(zhExport.contains("Capture & share"));
    EXPECT_EQ(zhExport.at("Capture & share"), "识别与输出");

    // 2. 极端缺失 zh-CN.json 时的安全回退：仅保留复合键中文左侧或非英文原键，绝不输出英文原键毒化占位
    {
        std::ofstream twOfs(fallbackOnlyDir / L"zh-TW.json", std::ios::binary);
        twOfs << R"({
            "自动运镜||Auto Zoom": "自動運鏡",
            "Inpaint": "智慧消除",
            "More tools": "更多工具",
            "1:1": "1:1"
        })";
    }
    UiI18n::setCatalogDirectoryForTest(fallbackOnlyDir);
    const auto fallbackExport = UiI18n::loadNativeEntriesForExport(UiLanguage::ZhCN);
    ASSERT_TRUE(fallbackExport.contains("自动运镜||Auto Zoom"));
    EXPECT_EQ(fallbackExport.at("自动运镜||Auto Zoom"), "自动运镜");
    EXPECT_TRUE(fallbackExport.contains("1:1"));
    EXPECT_FALSE(fallbackExport.contains("Inpaint"));
    EXPECT_FALSE(fallbackExport.contains("More tools"));
}

TEST(UiI18nOverlayV1722Test, PoisonedLegacyZhCnPackSelfHealsWhilePreservingValidCustomizations) {
    using namespace tools3000::core;

    // 0. 纯函数边界校验：未翻译恒等英文原键拦截规则
    EXPECT_TRUE(UiI18n::isUntranslatedIdentityNativeOverlayEntry(
        UiLanguage::ZhCN, "Inpaint", "Inpaint", "智能消除", "Inpaint"));
    EXPECT_TRUE(UiI18n::isUntranslatedIdentityNativeOverlayEntry(
        UiLanguage::ZhCN, "自动运镜||Auto Zoom", "Auto Zoom", "自动运镜", "Auto Zoom"));
    EXPECT_TRUE(UiI18n::isUntranslatedIdentityNativeOverlayEntry(
        UiLanguage::JaJP, "More tools", "More tools", "更多工具", "More tools"));
    // 英语目标语种绝不拦截
    EXPECT_FALSE(UiI18n::isUntranslatedIdentityNativeOverlayEntry(
        UiLanguage::EnUS, "Inpaint", "Inpaint", "智能消除", "Inpaint"));
    // 中英原本同形的专有名词绝不拦截
    EXPECT_FALSE(UiI18n::isUntranslatedIdentityNativeOverlayEntry(
        UiLanguage::ZhCN, "OCR", "OCR", "OCR", "OCR"));
    EXPECT_FALSE(UiI18n::isUntranslatedIdentityNativeOverlayEntry(
        UiLanguage::ZhCN, "MP4 (HEVC)", "MP4 (HEVC)", "MP4 (HEVC)", "MP4 (HEVC)"));
    // 合法中文或非恒等自定义译文绝不拦截
    EXPECT_FALSE(UiI18n::isUntranslatedIdentityNativeOverlayEntry(
        UiLanguage::ZhCN, "Performance", "内存策略", "性能", "Performance"));
    EXPECT_FALSE(UiI18n::isUntranslatedIdentityNativeOverlayEntry(
        UiLanguage::ZhCN, "Inpaint", "AI Erase", "智能消除", "Inpaint"));

    const auto nativeCatalogDir = findRepoNativeCatalogDirForV1722();
    ASSERT_FALSE(nativeCatalogDir.empty());

    std::error_code ec;
    const auto tempRoot = std::filesystem::temp_directory_path(ec) /
        (L"Tools3000_I18nSelfHealV1722_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    const auto tempCfgDir = tempRoot / L"config";
    const auto tempCustomDir = tempRoot / L"locales" / L"custom";
    std::filesystem::create_directories(tempCfgDir, ec);
    std::filesystem::create_directories(tempCustomDir, ec);

    auto& cfg = ConfigManager::instance();
    ScopedI18nOverlayV1722Guard guard{
        tempRoot,
        cfg.configFilePath().parent_path(),
        cfg.get<std::string>("/general/language", "auto"),
        cfg.get<bool>("/general/languageExplicit", false),
        Logger::getLanguage(),
    };

    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempCfgDir));
    UiI18n::setCatalogDirectoryForTest(nativeCatalogDir);
    UiI18n::setCustomLanguagePackDirectoryForTest(tempCustomDir);
    UiI18n::resetCatalogCacheForTest();

    // 1. 构造模拟 GitHub Issue #534 中招老用户的毒化 zh-CN.t3klang.json
    {
        std::ofstream poisoned(tempCustomDir / L"zh-CN.t3klang.json", std::ios::binary);
        poisoned << R"json({
            "schemaVersion": 1,
            "meta": {
                "id": "zh-CN",
                "name": "Chinese (Simplified)",
                "nativeName": "简体中文（老旧导出包）",
                "dir": "ltr",
                "baseLocale": "zh-CN"
            },
            "ui": {
                "nav.performance": "内存策略"
            },
            "native": {
                "Inpaint": "Inpaint",
                "More tools": "More tools",
                "Shell": "Shell",
                "Beautify": "Beautify",
                "Watermark": "Watermark",
                "QR Code": "QR Code",
                "Eraser": "Eraser",
                "Customize Toolbar & Shortcuts": "Customize Toolbar & Shortcuts",
                "Effects & edits": "Effects & edits",
                "Capture & share": "Capture & share",
                "绘图标注||Annotate": "Annotate",
                "Performance": "内存策略",
                "自动运镜||Auto Zoom": "电影级运镜"
            }
        })json";
    }

    UiI18n::reloadCustomPacks();
    UiI18n::setLanguageOverrideForTest("zh-CN");
    EXPECT_EQ(UiI18n::getActiveCustomPackId(), "zh-CN");

    // 2. 所有毒化的英文原键条目瞬间自动自愈恢复为纯正简体中文
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"智能消除", L"Inpaint")), L"智能消除");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"更多工具", L"More tools")), L"更多工具");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"外壳", L"Shell")), L"外壳");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"美化外壳", L"Beautify")), L"美化外壳");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"截图水印", L"Watermark")), L"截图水印");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"二维码", L"QR Code")), L"二维码");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"橡皮擦", L"Eraser")), L"橡皮擦");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"自定义工具栏 & 快捷键", L"Customize Toolbar & Shortcuts")),
              L"自定义工具栏 & 快捷键");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"绘图标注", L"Annotate")), L"绘图标注");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"强调与编辑", L"Effects & edits")), L"强调与编辑");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"识别与输出", L"Capture & share")), L"识别与输出");
    EXPECT_EQ(UiI18n::trW(L"智能消除", L"Inpaint"), L"智能消除");
    EXPECT_EQ(UiI18n::trUtf8("智能消除", "Inpaint"), "智能消除");

    // 3. 用户在包里真正自定义的合法中文词条 100% 保留生效
    EXPECT_EQ(UiI18n::trW(L"性能", L"Performance"), L"内存策略");
    EXPECT_EQ(std::wstring(UiI18n::trWCstrFor(true, L"性能", L"Performance")), L"内存策略");
    EXPECT_EQ(UiI18n::trUtf8("性能", "Performance"), "内存策略");
    EXPECT_EQ(UiI18n::trW(L"自动运镜", L"Auto Zoom"), L"电影级运镜");
}

TEST(UiI18nOverlayV1722Test, DiagnosticSnapshotExposesActiveCustomLanguagePack) {
    using namespace tools3000::core;

    std::error_code ec;
    const auto tempRoot = std::filesystem::temp_directory_path(ec) /
        (L"Tools3000_I18nDiagV1722_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    const auto tempCfgDir = tempRoot / L"config";
    const auto tempCustomDir = tempRoot / L"locales" / L"custom";
    std::filesystem::create_directories(tempCfgDir, ec);
    std::filesystem::create_directories(tempCustomDir, ec);

    auto& cfg = ConfigManager::instance();
    ScopedI18nOverlayV1722Guard guard{
        tempRoot,
        cfg.configFilePath().parent_path(),
        cfg.get<std::string>("/general/language", "auto"),
        cfg.get<bool>("/general/languageExplicit", false),
        Logger::getLanguage(),
    };

    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempCfgDir));
    UiI18n::setCustomLanguagePackDirectoryForTest(tempCustomDir);
    UiI18n::setLanguageOverrideForTest("");
    cfg.set<std::string>("/general/language", "zh-CN");
    UiI18n::reloadCustomPacks();

    FeedbackSubmissionInput input{};
    input.feedbackType = "bug";
    input.title = "i18n snapshot test";
    input.description = "verify activeCustomLanguagePack";
    input.includeLogs = false;

    // 1. 无自定义覆盖包时，诊断快照不输出 activeCustomLanguagePack
    {
        const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(input, 10);
        EXPECT_TRUE(preview.environment.value("activeCustomLanguagePack", "").empty());
    }

    // 2. 官方语种覆盖包激活时，诊断快照显性暴露 "zh-CN"
    {
        std::ofstream zhOfs(tempCustomDir / L"zh-CN.t3klang.json", std::ios::binary);
        zhOfs << R"json({
            "schemaVersion": 1,
            "meta": {"id": "zh-CN", "name": "Chinese (Simplified)", "nativeName": "简体中文", "dir": "ltr", "baseLocale": "zh-CN"},
            "ui": {},
            "native": {"Performance": "内存策略"}
        })json";
    }
    UiI18n::reloadCustomPacks();
    {
        const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(input, 10);
        EXPECT_EQ(preview.environment.value("activeCustomLanguagePack", ""), "zh-CN");
    }

    // 3. 扩展自定义语言包激活时，诊断快照显性暴露 "custom:uk-UA"
    {
        std::ofstream ukOfs(tempCustomDir / L"uk-UA.t3klang.json", std::ios::binary);
        ukOfs << R"json({
            "schemaVersion": 1,
            "meta": {"id": "uk-UA", "name": "Ukrainian", "nativeName": "Українська", "dir": "ltr", "baseLocale": "en-US"},
            "ui": {},
            "native": {"Close Pin": "Закрити"}
        })json";
    }
    cfg.set<std::string>("/general/language", "custom:uk-UA");
    UiI18n::reloadCustomPacks();
    {
        const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(input, 10);
        EXPECT_EQ(preview.environment.value("activeCustomLanguagePack", ""), "custom:uk-UA");
    }
}
