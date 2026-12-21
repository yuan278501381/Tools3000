// ─────────────────────────────────────────────────────────────────────────────
// test_dialog_suite.cpp — 文件对话框增强与路径记忆领域单元测试编译单元
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <UIAutomation.h>

#include "dialog/PathMemoryManager.h"
#include "dialog/ExplorerTracker.h"
#include "dialog/DialogNavigator.h"
#include "dialog/SystemRecentFolders.h"
#include "core/config/ConfigManager.h"
#include "core/utils/ActiveFolderDetector.h"
#include "core/utils/FileManagerAdapterRegistry.h"
#include "core/utils/RustyFilesFolderHelper.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <string>
#include <thread>
#include <vector>

#include "test_dialog.inc"
#include "test_dialog_system_recent.inc"

// ─────────────────────────────────────────────────────────────────────────────
// Issue #412 — 第三方文件管理器统一适配器注册表 SSOT 与 RustyFiles 探测强化单测
// ─────────────────────────────────────────────────────────────────────────────

TEST(FileManagerAdapterRegistryTest, Issue412IdentifiesAllMajorManagersAndSupportTiers) {
    using tools3000::core::FileManagerAdapterRegistry;
    using tools3000::core::FileManagerKind;
    using tools3000::core::ProbeStrategy;
    using tools3000::core::SupportTier;
    using tools3000::core::identifyFileManager;

    // 1. 原生资源管理器仅接受 CabinetWClass / ExploreWClass，严禁误判桌面或任务栏
    EXPECT_EQ(identifyFileManager(L"explorer.exe", L"CabinetWClass"), FileManagerKind::WindowsExplorer);
    EXPECT_EQ(identifyFileManager(L"explorer.exe", L"ExploreWClass"), FileManagerKind::WindowsExplorer);
    EXPECT_EQ(identifyFileManager(L"", L"CabinetWClass"), FileManagerKind::WindowsExplorer);
    EXPECT_EQ(identifyFileManager(L"explorer.exe", L"Progman"), FileManagerKind::None);
    EXPECT_EQ(identifyFileManager(L"explorer.exe", L"Shell_TrayWnd"), FileManagerKind::None);
    EXPECT_EQ(FileManagerAdapterRegistry::supportTierOf(FileManagerKind::WindowsExplorer), SupportTier::NativeApi);

    // 2. NativeApi 等级第三方管理器：Directory Opus 与 Arke（含弹窗排除与大小写无关）
    EXPECT_EQ(identifyFileManager(L"dopus.exe", L"dopus.lister"), FileManagerKind::DirectoryOpus);
    EXPECT_EQ(identifyFileManager(L"", L"DOPUS.LISTER"), FileManagerKind::DirectoryOpus);
    EXPECT_EQ(identifyFileManager(L"dopus.exe", L"#32770"), FileManagerKind::None);
    EXPECT_EQ(FileManagerAdapterRegistry::supportTierOf(FileManagerKind::DirectoryOpus), SupportTier::NativeApi);

    EXPECT_EQ(identifyFileManager(L"Arke.exe", L"ArkeWindow"), FileManagerKind::Arke);
    EXPECT_EQ(identifyFileManager(L"arke.exe", L"WindowClass"), FileManagerKind::Arke);
    EXPECT_EQ(identifyFileManager(L"arke.exe", L"ArkeWindow.Popup"), FileManagerKind::None);
    EXPECT_EQ(FileManagerAdapterRegistry::supportTierOf(FileManagerKind::Arke), SupportTier::NativeApi);

    // 3. FrameworkProbe 等级主流第三方管理器（全量覆盖含路径剥离与 UTF-8 重载）
    EXPECT_EQ(identifyFileManager(L"C:\\Tools\\TotalCmd\\TOTALCMD64.EXE", L"TTOTAL_CMD"), FileManagerKind::TotalCommander);
    EXPECT_EQ(identifyFileManager("totalcmd.exe", L"TTOTAL_CMD"), FileManagerKind::TotalCommander);
    EXPECT_EQ(identifyFileManager(L"XYplorer.exe", L"ThunderRT6FormDC"), FileManagerKind::Xyplorer);
    EXPECT_EQ(identifyFileManager(L"Q-Dir_x64.exe", L"ATL:00001"), FileManagerKind::QDir);
    EXPECT_EQ(identifyFileManager("q-dir.exe", "ATL:00001"), FileManagerKind::QDir);
    EXPECT_EQ(identifyFileManager(L"Files.exe", L"WinUIDesktopWin32WindowClass"), FileManagerKind::FilesApp);
    EXPECT_EQ(identifyFileManager(L"Files-Dev.exe", L"WinUIDesktopWin32WindowClass"), FileManagerKind::FilesApp);
    EXPECT_EQ(identifyFileManager(L"OneCommander.exe", L"HwndWrapper"), FileManagerKind::OneCommander);
    EXPECT_EQ(identifyFileManager(L"OneCommanderV3.exe", L"HwndWrapper"), FileManagerKind::OneCommander);
    EXPECT_EQ(identifyFileManager("onecommander.v3.exe", "HwndWrapper"), FileManagerKind::OneCommander);
    EXPECT_EQ(identifyFileManager(L"FreeCommander.exe", L"TfcForm"), FileManagerKind::FreeCommander);
    EXPECT_EQ(identifyFileManager(L"FreeCommanderXE.exe", L"TfcForm"), FileManagerKind::FreeCommander);
    EXPECT_EQ(identifyFileManager(L"doublecmd.exe", L"Window"), FileManagerKind::DoubleCommander);
    EXPECT_EQ(identifyFileManager(L"TE64.exe", L"TablacusExplorer"), FileManagerKind::Tablacus);
    EXPECT_EQ(identifyFileManager(L"te32.exe", L"TablacusExplorer"), FileManagerKind::Tablacus);
    EXPECT_EQ(identifyFileManager(L"tablacus.exe", L"TablacusExplorer"), FileManagerKind::Tablacus);
    EXPECT_EQ(identifyFileManager(L"MultiCommander.exe", L"MultiCommander"), FileManagerKind::MultiCommander);
    EXPECT_EQ(identifyFileManager(L"Explorer++.exe", L"Explorer++"), FileManagerKind::ExplorerPlusPlus);
    EXPECT_EQ(identifyFileManager(L"FPilot.exe", L"FPilotWindow"), FileManagerKind::FilePilot);
    EXPECT_EQ(identifyFileManager(L"WinRAR.exe", L"WinRarWindow"), FileManagerKind::WinRar);
    EXPECT_EQ(identifyFileManager(L"winrar.exe", L"#32770"), FileManagerKind::None);
    EXPECT_FALSE(FileManagerAdapterRegistry::isRealFileManager(FileManagerKind::WinRar));
    EXPECT_TRUE(FileManagerAdapterRegistry::isRealFileManager(FileManagerKind::Tablacus));
    EXPECT_EQ(FileManagerAdapterRegistry::supportTierOf(FileManagerKind::TotalCommander), SupportTier::FrameworkProbe);
    EXPECT_EQ(FileManagerAdapterRegistry::supportTierOf(FileManagerKind::OneCommander), SupportTier::FrameworkProbe);
    EXPECT_EQ(FileManagerAdapterRegistry::supportTierOf(FileManagerKind::Tablacus), SupportTier::FrameworkProbe);

    // 4. TitleAndStateProbe 等级自绘管理器：RustyFiles
    EXPECT_EQ(identifyFileManager(L"C:\\Apps\\RustyFiles\\RustyFiles.EXE", L"GPUIWindow"), FileManagerKind::RustyFiles);
    EXPECT_EQ(identifyFileManager("rustyfiles.exe", L"WindowClass"), FileManagerKind::RustyFiles);
    EXPECT_EQ(identifyFileManager(L"rustyfiles.exe", L"#32770"), FileManagerKind::None);
    EXPECT_EQ(FileManagerAdapterRegistry::supportTierOf(FileManagerKind::RustyFiles), SupportTier::TitleAndStateProbe);
    EXPECT_EQ(FileManagerAdapterRegistry::probeStrategyOf(FileManagerKind::RustyFiles), ProbeStrategy::RustyFilesMultiChannel);
    EXPECT_TRUE(FileManagerAdapterRegistry::supportsAsyncFallback(FileManagerKind::RustyFiles));

    // 5. 普通非文件管理器应用与注册表元数据自洽性校验
    EXPECT_EQ(identifyFileManager(L"chrome.exe", L"Chrome_WidgetWin_1"), FileManagerKind::None);
    EXPECT_EQ(identifyFileManager(L"notepad.exe", L"Notepad"), FileManagerKind::None);
    for (const auto& desc : FileManagerAdapterRegistry::descriptors()) {
        EXPECT_NE(desc.kind, FileManagerKind::None);
        EXPECT_FALSE(desc.id.empty());
        EXPECT_FALSE(desc.displayName.empty());
        EXPECT_EQ(FileManagerAdapterRegistry::findDescriptor(desc.kind), &desc);
    }
}

TEST(RustyFilesProbeEnhancementTest, Issue412ParsesSettingsTomlFieldsAndPrioritizesLastPathOverBookmarks) {
    using namespace tools3000::core;

    const auto root = std::filesystem::temp_directory_path() /
                      (L"tools3000-rf-issue412-toml-" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(root, ec);
    const auto dirBookmarks = root / L"BookmarkedDocs";
    const auto dirRecent = root / L"RecentWorkspace";
    const auto dirLast = root / L"LastOpenedDemo";
    const auto dirSession = root / L"SessionActiveDir";
    const auto cfgDir = root / L"cfg";
    ASSERT_TRUE(std::filesystem::create_directories(dirBookmarks, ec));
    ASSERT_TRUE(std::filesystem::create_directories(dirRecent, ec));
    ASSERT_TRUE(std::filesystem::create_directories(dirLast, ec));
    ASSERT_TRUE(std::filesystem::create_directories(dirSession, ec));
    ASSERT_TRUE(std::filesystem::create_directories(cfgDir, ec));

    struct ScopedCleanup {
        std::filesystem::path p;
        ~ScopedCleanup() {
            std::error_code e;
            std::filesystem::remove_all(p, e);
            clearRustyFilesStateCacheForTest();
        }
    } cleanup{root};

    clearRustyFilesStateCacheForTest();

    // 1. settings.toml 中 bookmarks / recent 写在前面，[session] last_path 写在后面：
    //    无标题提示时必须命中 last_path，绝不能被前面的 bookmarks 抢占；
    //    有标题提示匹配书签或最近目录时则精准反查命中对应目录。
    const std::string settingsToml =
        "# RustyFiles real-world settings.toml\n"
        "bookmarks = [\n"
        "  { name = 'Docs', path = '" + WinUtils::pathToUtf8(dirBookmarks) + "' }\n"
        "]\n"
        "\n"
        "[recent]\n"
        "recent_paths = ['" + WinUtils::pathToUtf8(dirRecent) + "']\n"
        "\n"
        "[session]\n"
        "last_path = '" + WinUtils::pathToUtf8(dirLast) + "'\n";

    {
        std::ofstream ofs(cfgDir / L"settings.toml", std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        ofs << settingsToml;
    }

    const auto snapDefault = queryRustyFilesSessionFromDirs({cfgDir.wstring()}, L"RustyFiles", true);
    ASSERT_TRUE(snapDefault.valid);
    EXPECT_EQ(snapDefault.activeFolderW, normalizeRustyFilesDirectoryW(dirLast.wstring()));

    const auto snapBookmarkTitle = queryRustyFilesSessionFromDirs(
        {cfgDir.wstring()}, L"BookmarkedDocs \u00B7 RustyFiles", true);
    ASSERT_TRUE(snapBookmarkTitle.valid);
    EXPECT_EQ(snapBookmarkTitle.activeFolderW, normalizeRustyFilesDirectoryW(dirBookmarks.wstring()));

    const auto snapRecentTitle = queryRustyFilesSessionFromDirs(
        {cfgDir.wstring()}, L"RecentWorkspace | RustyFiles", true);
    ASSERT_TRUE(snapRecentTitle.valid);
    EXPECT_EQ(snapRecentTitle.activeFolderW, normalizeRustyFilesDirectoryW(dirRecent.wstring()));

    // 2. 验证点号键与 [[sessions]] 表数组解析（显式 active_path 高于 last_path）
    const std::string dottedAndSessionsToml =
        "session.last_path = '" + WinUtils::pathToUtf8(dirLast) + "'\n"
        "[[sessions]]\n"
        "path = '" + WinUtils::pathToUtf8(dirRecent) + "'\n"
        "active = false\n"
        "[[sessions]]\n"
        "path = '" + WinUtils::pathToUtf8(dirSession) + "'\n"
        "active = true\n";
    const auto parsed = parseRustyFilesTomlState(dottedAndSessionsToml);
    EXPECT_EQ(parsed.explicitActivePathW, normalizeRustyFilesDirectoryW(dirSession.wstring()));
    EXPECT_EQ(parsed.lastVisitedPathW, normalizeRustyFilesDirectoryW(dirLast.wstring()));
    ASSERT_EQ(parsed.tabPathsW.size(), 2u);
}

TEST(RustyFilesProbeEnhancementTest, Issue412TitleParsingRelativeDriveUncSeparatorsAndHistoryLookup) {
    using namespace tools3000::core;

    // 1. 盘符相对样式 D:Projects\Demo -> D:\Projects\Demo（并严格拒绝时间与无分隔符冒号噪声）
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"D:Projects\\Demo - RustyFiles", /*verifyExists=*/false),
              L"D:\\Projects\\Demo");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"e:work/sub | RustyFiles", /*verifyExists=*/false),
              L"E:\\work\\sub");
    EXPECT_TRUE(extractFullDirectoryPathFromTitleW(L"10:30 - RustyFiles", /*verifyExists=*/false).empty());
    EXPECT_TRUE(extractFullDirectoryPathFromTitleW(L"Note:Draft - RustyFiles", /*verifyExists=*/false).empty());

    // 2. UNC 路径 + 多标签分隔符（| / — / ·）与 ~/ 用户主目录展开
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"\\\\fileserver\\share\\team | RustyFiles", /*verifyExists=*/false),
              L"\\\\fileserver\\share\\team");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"\\\\nas01\\work \u00B7 RustyFiles", /*verifyExists=*/false),
              L"\\\\nas01\\work");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(
                  L"~/Projects/Demo \u2014 RustyFiles",
                  /*verifyExists=*/false,
                  L"C:\\Users\\alice"),
              L"C:\\Users\\alice\\Projects\\Demo");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"Local Disk (D:) | RustyFiles", /*verifyExists=*/false),
              L"D:\\");

    // 3. 多标签分隔符拆分提示（| / — / ·）与历史目录反查匹配（含多级尾缀消歧）
    const auto multiHints = extractFolderNameHintsFromTitleW(L"Demo \u00B7 Projects | RustyFiles");
    ASSERT_EQ(multiHints.size(), 2u);
    EXPECT_EQ(multiHints[0], L"Demo");
    EXPECT_EQ(multiHints[1], L"Projects");

    const std::vector<std::wstring> historyDirs = {
        L"C:\\Temp\\Demo",
        L"D:\\Projects\\Demo",
        L"E:\\Archive\\Docs"
    };
    EXPECT_EQ(matchFolderNameHintAgainstHistoryW(L"Docs \u2014 RustyFiles", historyDirs, /*verifyExists=*/false),
              L"E:\\Archive\\Docs");
    EXPECT_EQ(matchFolderNameHintAgainstHistoryW(L"Projects\\Demo | RustyFiles", historyDirs, /*verifyExists=*/false),
              L"D:\\Projects\\Demo");
    EXPECT_EQ(matchFolderNameHintAgainstHistoryW(L"RustyFiles \u00B7 Demo", historyDirs, /*verifyExists=*/false),
              L"C:\\Temp\\Demo");
}

TEST(RustyFilesProbeEnhancementTest, Issue412ProcessDirHandleNoiseFilterAndBestCandidateSelection) {
    using namespace tools3000::core;

    ProcessDirHandleFilterContext ctx{};
    ctx.processExeDirW = L"C:\\Program Files\\RustyFiles";
    ctx.windowsDirW = L"C:\\Windows";
    ctx.programFilesDirW = L"C:\\Program Files";
    ctx.programFilesX86DirW = L"C:\\Program Files (x86)";
    ctx.programDataDirW = L"C:\\ProgramData";
    ctx.userProfileDirW = L"C:\\Users\\alice";
    ctx.appDataDirW = L"C:\\Users\\alice\\AppData\\Roaming";
    ctx.localAppDataDirW = L"C:\\Users\\alice\\AppData\\Local";
    ctx.tempDirW = L"C:\\Users\\alice\\AppData\\Local\\Temp";

    // 1. 严格过滤系统/运行期/应用自身噪声目录
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\Windows", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\Windows\\System32", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\Program Files\\RustyFiles", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\Program Files\\RustyFiles\\resources", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\Program Files (x86)\\Common Files", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\ProgramData\\Microsoft", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\Users\\alice\\AppData\\Roaming\\rustyfiles", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\Users\\alice\\AppData\\Local\\Temp", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\Users\\alice", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\$Recycle.Bin\\S-1-5-21", ctx));
    EXPECT_TRUE(isNoiseDirectoryForHandleProbeW(L"C:\\", ctx));

    // 2. 必须放行真实用户工作目录（含 \\?\ 长路径前缀与用户根下真实子目录）
    EXPECT_FALSE(isNoiseDirectoryForHandleProbeW(L"D:\\Projects\\Demo", ctx));
    EXPECT_FALSE(isNoiseDirectoryForHandleProbeW(L"\\\\?\\D:\\Projects\\Demo", ctx));
    EXPECT_FALSE(isNoiseDirectoryForHandleProbeW(L"C:\\Users\\alice\\Documents\\Specs", ctx));
    EXPECT_FALSE(isNoiseDirectoryForHandleProbeW(L"C:\\Users\\alice\\Desktop", ctx));
    EXPECT_FALSE(isNoiseDirectoryForHandleProbeW(L"\\\\fileserver\\share\\work", ctx));

    // 3. 混合候选择优：自动剔除噪声并选最深目录，标题命中时以标题优先
    const std::vector<std::wstring> mixedHandles = {
        L"\\\\?\\C:\\Windows\\System32",
        L"\\\\?\\C:\\Program Files\\RustyFiles",
        L"\\\\?\\C:\\Users\\alice\\AppData\\Roaming\\rustyfiles",
        L"\\\\?\\C:\\Users\\alice",
        L"\\\\?\\D:\\Projects",
        L"\\\\?\\D:\\Projects\\Demo",
        L"\\\\?\\C:\\Users\\alice\\Documents\\Specs",
    };

    // 无标题提示：D:\Projects\Demo (深度2) vs C:\Users\alice\Documents\Specs (深度4) -> 最深目录 Specs 胜出
    EXPECT_EQ(selectBestDirectoryFromHandleCandidatesW(mixedHandles, ctx, L"RustyFiles"),
              L"C:\\Users\\alice\\Documents\\Specs");

    // 仅有 D:\Projects 与 D:\Projects\Demo 时：选最深 D:\Projects\Demo
    const std::vector<std::wstring> projectHandles = {
        L"C:\\Windows",
        L"C:\\Program Files\\RustyFiles",
        L"C:\\Users\\alice\\AppData\\Local",
        L"D:\\Projects",
        L"\\\\?\\D:\\Projects\\Demo",
    };
    EXPECT_EQ(selectBestDirectoryFromHandleCandidatesW(projectHandles, ctx, L"RustyFiles"),
              L"D:\\Projects\\Demo");

    // 标题提示为 "Demo · RustyFiles" 时优先精确锁定 D:\Projects\Demo（即便 Specs 路径更深）
    EXPECT_EQ(selectBestDirectoryFromHandleCandidatesW(mixedHandles, ctx, L"Demo \u00B7 RustyFiles"),
              L"D:\\Projects\\Demo");
}
