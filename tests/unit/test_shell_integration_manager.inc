// ─────────────────────────────────────────────────────────────────────────────
// test_shell_integration_manager.inc — ShellIntegrationManager 全域右键菜单集成单测
//
// 覆盖范围:
//   1. normalizeShellTargetPath: Windows 盘符根 "D:\" -> D:" 转义坑、引号/空格、中文路径、UNC、空串
//   2. planShellMenusForScope: 0 项空、1 项平铺、2/3 项自动折叠进 Tools3000.Menu、Shift-only 独立不干扰
//   3. 真实隔离 HKCU 注册表读写删闭环:
//      - 仅开 SearchFolder -> Directory / DirectoryBackground / Drive 全部一级平铺
//      - 叠加 DialogAddFavorite -> Directory / DirectoryBackground 自动折叠为 Tools3000.Menu 级联子菜单，Drive 保持平铺
//      - 关闭 DialogAddFavorite -> Directory / DirectoryBackground 自动还原为一级平铺
//      - clearAllManagedMenus -> 彻底清零零残留
//   4. 图片作用域 1 -> 3 自动折叠闭环（PinImage 平铺 -> 叠加 OcrImage + PicasaViewer 折叠 3 子项，及 Viewer 回退策略）
//   5. writeCliActionRequest + consumeCliActionRequest 含中文路径原子写读与消费即删
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/ShellIntegrationManager.h"

namespace {

bool regKeyExistsHkcu(const std::wstring& subKey) {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, subKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return false;
    }
    RegCloseKey(hKey);
    return true;
}

std::wstring readRegSzHkcu(const std::wstring& subKey, const wchar_t* valueName) {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, subKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return {};
    }
    wchar_t buf[1024]{};
    DWORD bytes = static_cast<DWORD>(sizeof(buf));
    DWORD type = 0;
    std::wstring result;
    if (RegQueryValueExW(hKey, valueName, nullptr, &type, reinterpret_cast<LPBYTE>(buf), &bytes) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ) && bytes >= sizeof(wchar_t)) {
        size_t chars = bytes / sizeof(wchar_t);
        while (chars > 0 && buf[chars - 1] == L'\0') {
            --chars;
        }
        result.assign(buf, chars);
    }
    RegCloseKey(hKey);
    return result;
}

bool regValueExistsHkcu(const std::wstring& subKey, const wchar_t* valueName) {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, subKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return false;
    }
    DWORD type = 0;
    const LSTATUS st = RegQueryValueExW(hKey, valueName, nullptr, &type, nullptr, nullptr);
    RegCloseKey(hKey);
    return st == ERROR_SUCCESS;
}

struct ScopedTestHkcuRoot {
    std::wstring root;
    ~ScopedTestHkcuRoot() {
        if (!root.empty()) {
            RegDeleteTreeW(HKEY_CURRENT_USER, root.c_str());
        }
    }
};

}  // namespace

TEST(ShellIntegrationManagerTest, NormalizeShellTargetPathFixesDriveRootQuoteEscapingAndEdgeCases) {
    using tools3000::core::ShellIntegrationManager;

    // 经典 Windows CRT 转义坑: 资源管理器传入 "D:\" -> CommandLineToArgvW 解析成 D:"
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"D:\""), L"D:\\");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"  D:\"  "), L"D:\\");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"\"C:\\\""), L"C:\\");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"C:"), L"C:\\");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"e:\\\\"), L"e:\\");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"F:/"), L"F:\\");

    // 常规目录（含空格与中文）剥除引号与尾部反斜杠
    EXPECT_EQ(
        ShellIntegrationManager::normalizeShellTargetPath(L"  \"D:\\工作 文档\\项目 A\\\"  "),
        L"D:\\工作 文档\\项目 A");
    EXPECT_EQ(
        ShellIntegrationManager::normalizeShellTargetPath(L"C:/Users/测试 用户/Desktop///"),
        L"C:\\Users\\测试 用户\\Desktop");

    // UNC 网络共享根与子目录
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"\\\\server\\share"), L"\\\\server\\share");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"\\\\server\\share\\"), L"\\\\server\\share");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"\\\\server\\share\\docs\\"), L"\\\\server\\share\\docs");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"\"\\\\nas\\共享\\\""), L"\\\\nas\\共享");

    // 空串 / 纯空白 / 纯引号
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L""), L"");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"   \t\r\n  "), L"");
    EXPECT_EQ(ShellIntegrationManager::normalizeShellTargetPath(L"\"\""), L"");
}

TEST(ShellIntegrationManagerTest, PurePlannerHandlesEmptyFlatCascadeAndShiftOnlyIndependence) {
    using namespace tools3000::core;

    const std::wstring fakeExe = L"C:\\Tools3000_FakeTest\\Tools3000.exe";
    UiI18n::setLanguageOverrideForTest("en-US");
    struct LangGuard {
        ~LangGuard() { UiI18n::setLanguageOverrideForTest(""); }
    } langGuard;

    // 1. 全关 -> 空计划
    ShellContextConfig cfg;
    const auto emptyPlan = ShellIntegrationManager::planShellMenusForScope(
        ShellMenuScope::Directory, cfg, fakeExe);
    EXPECT_FALSE(emptyPlan.collapsedIntoSubmenu);
    EXPECT_TRUE(emptyPlan.topLevelVerbs.empty());
    EXPECT_TRUE(emptyPlan.cascadeVerbs.empty());

    // 2. Directory 单开 SearchFolder -> 一级平铺
    cfg.searchFolder = true;
    const auto singlePlan = ShellIntegrationManager::planShellMenusForScope(
        ShellMenuScope::Directory, cfg, fakeExe);
    EXPECT_FALSE(singlePlan.collapsedIntoSubmenu);
    ASSERT_EQ(singlePlan.topLevelVerbs.size(), 1u);
    EXPECT_EQ(singlePlan.topLevelVerbs[0].keyName, L"Tools3000.SearchFolder");
    EXPECT_EQ(singlePlan.topLevelVerbs[0].label, L"Search with Tools3000");
    EXPECT_EQ(singlePlan.topLevelVerbs[0].command, L"\"C:\\Tools3000_FakeTest\\Tools3000.exe\" --search-folder \"%1\"");
    EXPECT_FALSE(singlePlan.topLevelVerbs[0].extendedShiftOnly);
    EXPECT_TRUE(singlePlan.cascadeVerbs.empty());

    // 3. 叠加 FileLocksmith (Shift-only=true) -> 普通项仍为 1 项，不折叠！FileLocksmith 独立 Extended
    cfg.fileLocksmith = true;
    cfg.fileLocksmithShiftOnly = true;
    const auto shiftIndependentPlan = ShellIntegrationManager::planShellMenusForScope(
        ShellMenuScope::Directory, cfg, fakeExe);
    EXPECT_FALSE(shiftIndependentPlan.collapsedIntoSubmenu);
    ASSERT_EQ(shiftIndependentPlan.topLevelVerbs.size(), 2u);
    EXPECT_EQ(shiftIndependentPlan.topLevelVerbs[0].action, ShellContextAction::SearchFolder);
    EXPECT_FALSE(shiftIndependentPlan.topLevelVerbs[0].extendedShiftOnly);
    EXPECT_EQ(shiftIndependentPlan.topLevelVerbs[1].action, ShellContextAction::FileLocksmith);
    EXPECT_TRUE(shiftIndependentPlan.topLevelVerbs[1].extendedShiftOnly);
    EXPECT_TRUE(shiftIndependentPlan.cascadeVerbs.empty());

    // 4. 将 FileLocksmith 改为普通右键 (Shift-only=false) -> 普通项变为 2 项，自动折叠进 Tools3000.Menu
    cfg.fileLocksmithShiftOnly = false;
    const auto collapsedTwoPlan = ShellIntegrationManager::planShellMenusForScope(
        ShellMenuScope::Directory, cfg, fakeExe);
    EXPECT_TRUE(collapsedTwoPlan.collapsedIntoSubmenu);
    EXPECT_EQ(collapsedTwoPlan.cascadeParentKeyName, L"Tools3000.Menu");
    EXPECT_EQ(collapsedTwoPlan.cascadeParentLabel, L"Tools3000");
    EXPECT_TRUE(collapsedTwoPlan.topLevelVerbs.empty());
    ASSERT_EQ(collapsedTwoPlan.cascadeVerbs.size(), 2u);
    EXPECT_EQ(collapsedTwoPlan.cascadeVerbs[0].keyName, L"01_SearchFolder");
    EXPECT_EQ(collapsedTwoPlan.cascadeVerbs[1].keyName, L"02_FileLocksmith");
    EXPECT_EQ(collapsedTwoPlan.cascadeVerbs[1].label, L"Inspect File Locks");

    // 5. ImageFile 3 项全开 -> 自动折叠进 Tools3000.Menu，使用简洁子菜单标签
    ShellContextConfig imgCfg;
    imgCfg.pinImage = true;
    imgCfg.ocrImage = true;
    imgCfg.picasaViewer = true;
    const auto imgPlan = ShellIntegrationManager::planShellMenusForScope(
        ShellMenuScope::ImageFile, imgCfg, fakeExe);
    EXPECT_TRUE(imgPlan.collapsedIntoSubmenu);
    EXPECT_TRUE(imgPlan.topLevelVerbs.empty());
    ASSERT_EQ(imgPlan.cascadeVerbs.size(), 3u);
    EXPECT_EQ(imgPlan.cascadeVerbs[0].keyName, L"01_PinImage");
    EXPECT_EQ(imgPlan.cascadeVerbs[0].label, L"Pin Image to Screen");
    EXPECT_EQ(imgPlan.cascadeVerbs[1].keyName, L"02_OcrImage");
    EXPECT_EQ(imgPlan.cascadeVerbs[1].label, L"OCR Extract Text");
    EXPECT_EQ(imgPlan.cascadeVerbs[2].keyName, L"03_PicasaViewer");
    EXPECT_EQ(imgPlan.cascadeVerbs[2].label, L"Open with Picasa Viewer");
    // 同目录不存在 Viewer 二进制时自动回退 --picasa-open
    EXPECT_EQ(imgPlan.cascadeVerbs[2].command, L"\"C:\\Tools3000_FakeTest\\Tools3000.exe\" --picasa-open \"%1\"");
}

TEST(ShellIntegrationManagerTest, IsolatedHkcuRegistryFolderCollapseExpandAndClearRoundTrip) {
    using namespace tools3000::core;

    const std::wstring testRoot =
        L"Software\\Tools3000\\UnitTest\\ShellMgr_Folder_" +
        std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64());
    ScopedTestHkcuRoot cleanup{testRoot};
    const std::wstring fakeExe = L"C:\\Tools3000_UnitTest\\Tools3000.exe";

    const std::wstring dirShell = testRoot + L"\\Directory\\shell";
    const std::wstring bgShell = testRoot + L"\\Directory\\Background\\shell";
    const std::wstring driveShell = testRoot + L"\\Drive\\shell";

    // 步骤 1: 仅开 SearchFolder -> Directory / DirectoryBackground / Drive 均一级平铺，无 Tools3000.Menu
    ShellContextConfig cfg;
    cfg.searchFolder = true;
    ASSERT_TRUE(ShellIntegrationManager::syncAllForConfig(cfg, fakeExe, testRoot));

    EXPECT_TRUE(regKeyExistsHkcu(dirShell + L"\\Tools3000.SearchFolder"));
    EXPECT_FALSE(regKeyExistsHkcu(dirShell + L"\\Tools3000.Menu"));
    EXPECT_EQ(readRegSzHkcu(dirShell + L"\\Tools3000.SearchFolder\\command", nullptr),
              L"\"C:\\Tools3000_UnitTest\\Tools3000.exe\" --search-folder \"%1\"");

    EXPECT_TRUE(regKeyExistsHkcu(bgShell + L"\\Tools3000.SearchFolder"));
    EXPECT_FALSE(regKeyExistsHkcu(bgShell + L"\\Tools3000.Menu"));
    EXPECT_EQ(readRegSzHkcu(bgShell + L"\\Tools3000.SearchFolder\\command", nullptr),
              L"\"C:\\Tools3000_UnitTest\\Tools3000.exe\" --search-folder \"%V\"");

    EXPECT_TRUE(regKeyExistsHkcu(driveShell + L"\\Tools3000.SearchFolder"));
    EXPECT_FALSE(regKeyExistsHkcu(driveShell + L"\\Tools3000.Menu"));
    EXPECT_TRUE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::SearchFolder, nullptr, testRoot));
    EXPECT_FALSE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::DialogAddFavorite, nullptr, testRoot));

    // 步骤 2: 叠加 DialogAddFavorite -> Directory & Background 自动折叠进 Tools3000.Menu；Drive 仍保持平铺！
    cfg.dialogAddFavorite = true;
    ASSERT_TRUE(ShellIntegrationManager::syncAllForConfig(cfg, fakeExe, testRoot));

    EXPECT_FALSE(regKeyExistsHkcu(dirShell + L"\\Tools3000.SearchFolder"));
    EXPECT_FALSE(regKeyExistsHkcu(dirShell + L"\\Tools3000.DialogAddFavorite"));
    EXPECT_TRUE(regKeyExistsHkcu(dirShell + L"\\Tools3000.Menu"));
    EXPECT_EQ(readRegSzHkcu(dirShell + L"\\Tools3000.Menu", L"MUIVerb"), L"Tools3000");
    EXPECT_TRUE(regValueExistsHkcu(dirShell + L"\\Tools3000.Menu", L"SubCommands"));
    EXPECT_EQ(readRegSzHkcu(dirShell + L"\\Tools3000.Menu", L"SubCommands"), L"");
    EXPECT_FALSE(regKeyExistsHkcu(dirShell + L"\\Tools3000.Menu\\command"));
    EXPECT_TRUE(regKeyExistsHkcu(dirShell + L"\\Tools3000.Menu\\shell\\01_SearchFolder\\command"));
    EXPECT_TRUE(regKeyExistsHkcu(dirShell + L"\\Tools3000.Menu\\shell\\02_DialogAddFavorite\\command"));
    EXPECT_EQ(readRegSzHkcu(dirShell + L"\\Tools3000.Menu\\shell\\02_DialogAddFavorite\\command", nullptr),
              L"\"C:\\Tools3000_UnitTest\\Tools3000.exe\" --dialog-add-favorite \"%1\"");

    EXPECT_FALSE(regKeyExistsHkcu(bgShell + L"\\Tools3000.SearchFolder"));
    EXPECT_TRUE(regKeyExistsHkcu(bgShell + L"\\Tools3000.Menu\\shell\\01_SearchFolder\\command"));
    EXPECT_TRUE(regKeyExistsHkcu(bgShell + L"\\Tools3000.Menu\\shell\\02_DialogAddFavorite\\command"));
    EXPECT_EQ(readRegSzHkcu(bgShell + L"\\Tools3000.Menu\\shell\\02_DialogAddFavorite\\command", nullptr),
              L"\"C:\\Tools3000_UnitTest\\Tools3000.exe\" --dialog-add-favorite \"%V\"");

    // Drive 作用域仅属于 SearchFolder -> 保持单条一级平铺！
    EXPECT_TRUE(regKeyExistsHkcu(driveShell + L"\\Tools3000.SearchFolder"));
    EXPECT_FALSE(regKeyExistsHkcu(driveShell + L"\\Tools3000.Menu"));

    // 折叠状态下注册探测 API 仍精确返回 true
    EXPECT_TRUE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::SearchFolder, nullptr, testRoot));
    EXPECT_TRUE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::DialogAddFavorite, nullptr, testRoot));

    // 步骤 3: 关闭 DialogAddFavorite -> Directory & Background 无缝还原为单条一级平铺
    cfg.dialogAddFavorite = false;
    ASSERT_TRUE(ShellIntegrationManager::syncAllForConfig(cfg, fakeExe, testRoot));

    EXPECT_TRUE(regKeyExistsHkcu(dirShell + L"\\Tools3000.SearchFolder"));
    EXPECT_FALSE(regKeyExistsHkcu(dirShell + L"\\Tools3000.Menu"));
    EXPECT_TRUE(regKeyExistsHkcu(bgShell + L"\\Tools3000.SearchFolder"));
    EXPECT_FALSE(regKeyExistsHkcu(bgShell + L"\\Tools3000.Menu"));
    EXPECT_FALSE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::DialogAddFavorite, nullptr, testRoot));

    // 步骤 4: clearAllManagedMenus 彻底清零
    ASSERT_TRUE(ShellIntegrationManager::clearAllManagedMenus(testRoot));
    for (const auto& managedKey : ShellIntegrationManager::allManagedRegistryKeyPaths(testRoot)) {
        EXPECT_FALSE(regKeyExistsHkcu(managedKey)) << "Stale key remained after clear";
    }
    EXPECT_FALSE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::SearchFolder, nullptr, testRoot));
}

TEST(ShellIntegrationManagerTest, IsolatedHkcuRegistryImageScopeFlatToThreeWayCascadeAndViewerResolution) {
    using namespace tools3000::core;

    const std::wstring testRoot =
        L"Software\\Tools3000\\UnitTest\\ShellMgr_Image_" +
        std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64());
    ScopedTestHkcuRoot cleanup{testRoot};

    std::error_code ec;
    const auto tempBinDir = std::filesystem::temp_directory_path(ec) /
        (L"Tools3000_ShellMgrViewerTest_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    ASSERT_TRUE(std::filesystem::create_directories(tempBinDir, ec));
    struct TempDirGuard {
        std::filesystem::path dir;
        ~TempDirGuard() {
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } tempDirGuard{tempBinDir};

    const auto fakeToolsExe = tempBinDir / L"Tools3000.exe";
    const auto fakeViewerExe = tempBinDir / L"Tools3000_Picasa_Viewer.exe";
    {
        std::ofstream ofs1(fakeToolsExe, std::ios::binary);
        ofs1 << "stub";
        std::ofstream ofs2(fakeViewerExe, std::ios::binary);
        ofs2 << "stub";
    }

    const std::wstring imgShell = testRoot + L"\\SystemFileAssociations\\image\\shell";
    UiI18n::setLanguageOverrideForTest("zh-CN");
    struct LangGuard {
        ~LangGuard() { UiI18n::setLanguageOverrideForTest(""); }
    } langGuard;

    // 1. 单开 PinImage -> 一级平铺（带 (Tools3000) 品牌后缀）
    ShellContextConfig cfg;
    cfg.pinImage = true;
    ASSERT_TRUE(ShellIntegrationManager::syncAllForConfig(cfg, fakeToolsExe.wstring(), testRoot));

    EXPECT_TRUE(regKeyExistsHkcu(imgShell + L"\\Tools3000.PinImage"));
    EXPECT_FALSE(regKeyExistsHkcu(imgShell + L"\\Tools3000.Menu"));
    EXPECT_EQ(readRegSzHkcu(imgShell + L"\\Tools3000.PinImage", L"MUIVerb"), L"贴图到屏幕 (Tools3000)");
    EXPECT_EQ(readRegSzHkcu(imgShell + L"\\Tools3000.PinImage", L"MultiSelectModel"), L"Single");

    // 2. 叠加 OcrImage + PicasaViewer -> 自动折叠进 Tools3000.Menu（3 子项，简洁名 + 优先直调同目录 Viewer）
    cfg.ocrImage = true;
    cfg.picasaViewer = true;
    ASSERT_TRUE(ShellIntegrationManager::syncAllForConfig(cfg, fakeToolsExe.wstring(), testRoot));

    EXPECT_FALSE(regKeyExistsHkcu(imgShell + L"\\Tools3000.PinImage"));
    EXPECT_TRUE(regKeyExistsHkcu(imgShell + L"\\Tools3000.Menu"));
    EXPECT_EQ(readRegSzHkcu(imgShell + L"\\Tools3000.Menu\\shell\\01_PinImage", L"MUIVerb"), L"贴图到屏幕");
    EXPECT_EQ(readRegSzHkcu(imgShell + L"\\Tools3000.Menu\\shell\\02_OcrImage", L"MUIVerb"), L"OCR 识别图片文字");
    EXPECT_EQ(readRegSzHkcu(imgShell + L"\\Tools3000.Menu\\shell\\03_PicasaViewer", L"MUIVerb"), L"用 Picasa 看图器打开");
    EXPECT_EQ(readRegSzHkcu(imgShell + L"\\Tools3000.Menu\\shell\\03_PicasaViewer\\command", nullptr),
              L"\"" + fakeViewerExe.wstring() + L"\" \"%1\"");

    EXPECT_TRUE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::PinImage, nullptr, testRoot));
    EXPECT_TRUE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::OcrImage, nullptr, testRoot));
    EXPECT_TRUE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::PicasaViewer, nullptr, testRoot));

    // 3. 校验 Shift-only Extended 标志探测
    cfg.fileLocksmith = true;
    cfg.fileLocksmithShiftOnly = true;
    cfg.quickLookPreview = true;
    ASSERT_TRUE(ShellIntegrationManager::syncAllForConfig(cfg, fakeToolsExe.wstring(), testRoot));
    bool shiftOnlyFlag = false;
    EXPECT_TRUE(ShellIntegrationManager::isActionRegisteredInRegistry(
        ShellContextAction::FileLocksmith, &shiftOnlyFlag, testRoot));
    EXPECT_TRUE(shiftOnlyFlag);
    EXPECT_TRUE(regKeyExistsHkcu(testRoot + L"\\*\\shell\\Tools3000.QuickLookPreview"));
    EXPECT_TRUE(regKeyExistsHkcu(testRoot + L"\\*\\shell\\Tools3000.FileLocksmith"));
    EXPECT_FALSE(regKeyExistsHkcu(testRoot + L"\\*\\shell\\Tools3000.Menu"));
}

TEST(ShellIntegrationManagerTest, CliActionRequestWriteAndConsumeWithUnicodePathAndDeleteOnRead) {
    using tools3000::core::ShellIntegrationManager;

    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path(ec) /
        (L"Tools3000_CliReqTest_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    ASSERT_TRUE(std::filesystem::create_directories(tempDir, ec));
    struct TempDirGuard {
        std::filesystem::path dir;
        ~TempDirGuard() {
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{tempDir};

    const std::wstring reqFile = L"cli_shell_action.json";
    const std::wstring rawTarget = L"  \"D:\\中文 项目\\测试 文件夹\\\"  ";
    ASSERT_TRUE(ShellIntegrationManager::writeCliActionRequest(
        reqFile, "search_folder", rawTarget, tempDir.wstring()));

    EXPECT_TRUE(std::filesystem::exists(tempDir / reqFile, ec));

    // 首次消费成功返回规范化后的中文路径
    const auto consumed = ShellIntegrationManager::consumeCliActionRequest(reqFile, tempDir.wstring());
    ASSERT_TRUE(consumed.has_value());
    EXPECT_EQ(consumed->first, "search_folder");
    EXPECT_EQ(consumed->second, L"D:\\中文 项目\\测试 文件夹");

    // 消费即删，二次读取必须返回 nullopt
    EXPECT_FALSE(std::filesystem::exists(tempDir / reqFile, ec));
    EXPECT_FALSE(ShellIntegrationManager::consumeCliActionRequest(reqFile, tempDir.wstring()).has_value());

    // 拒绝路径穿越文件名
    EXPECT_FALSE(ShellIntegrationManager::writeCliActionRequest(
        L"..\\escape.json", "quicklook", L"C:\\test.txt", tempDir.wstring()));
}
