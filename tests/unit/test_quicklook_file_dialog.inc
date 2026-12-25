// ─────────────────────────────────────────────────────────────────────────────
// test_quicklook_file_dialog.inc — Issue #313 Windows #32770 文件对话框 QuickLook 单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/QuickLookDialogPolicy.h"
#include "core/utils/QuickLookSelectionProvider.h"

#include <commctrl.h>
#include <shlobj.h>
#include <shellapi.h>

#include <array>
#include <filesystem>
#include <fstream>
#include <string>
#include <string_view>
#include <vector>

TEST(QuickLookFileDialogTest, FastPathAllowsShellDefViewAndValidFileListAncestors) {
    using tools3000::core::evaluateFileDialogFastPath;

    // 1. 直接聚焦 SHELLDLL_DefView
    EXPECT_TRUE(evaluateFileDialogFastPath(
        L"#32770", L"SHELLDLL_DefView", nullptr, 0, false, false));

    // 2. 现代 IFileDialog: DirectUIHWND 位于 SHELLDLL_DefView 之下
    const std::array<std::wstring_view, 3> modernAncestors{
        L"SHELLDLL_DefView", L"DUIViewWndClassName", L"DirectUIHWND"};
    EXPECT_TRUE(evaluateFileDialogFastPath(
        L"#32770", L"DirectUIHWND", modernAncestors.data(), modernAncestors.size(), false, false));

    // 3. 经典 GetOpenFileName: SysListView32 位于 SHELLDLL_DefView 之下
    const std::array<std::wstring_view, 1> classicAncestors{L"SHELLDLL_DefView"};
    EXPECT_TRUE(evaluateFileDialogFastPath(
        L"#32770", L"SysListView32", classicAncestors.data(), classicAncestors.size(), false, false));

    // 4. 非 #32770 根窗口一律拒绝
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"CabinetWClass", L"DirectUIHWND", modernAncestors.data(), modernAncestors.size(), false, false));
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"Progman", L"SysListView32", classicAncestors.data(), classicAncestors.size(), false, false));
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"TTOTAL_CMD", L"SHELLDLL_DefView", nullptr, 0, false, false));
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"", L"SHELLDLL_DefView", nullptr, 0, false, false));
}

TEST(QuickLookFileDialogTest, FastPathBlocksTextInputsNavigationAndForbiddenAncestors) {
    using tools3000::core::evaluateFileDialogFastPath;

    const std::array<std::wstring_view, 1> defViewAnc{L"SHELLDLL_DefView"};

    // Caret 或菜单激活时必须立即放行空格
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"#32770", L"DirectUIHWND", defViewAnc.data(), defViewAnc.size(), true, false));
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"#32770", L"DirectUIHWND", defViewAnc.data(), defViewAnc.size(), false, true));
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"#32770", L"", defViewAnc.data(), defViewAnc.size(), false, false));

    // 所有文本输入、组合框、导航树、按钮、工具栏与 Win11 XAML/搜索栏控件均须拦截
    const std::array<std::wstring_view, 14> blockedFocusClasses{
        L"Edit",
        L"ComboBox",
        L"ComboBoxEx32",
        L"SysTreeView32",
        L"Button",
        L"ToolbarWindow32",
        L"SearchEditBoxWrapperClass",
        L"AutoSuggestBox",
        L"DesktopWindowXamlSource",
        L"Windows.UI.Input.InputSite.WindowClass",
        L"Microsoft.UI.Content.DesktopChildSiteBridge",
        L"RichEdit20W",
        L"RICHEDIT50W",
        L"RichEditD2DPT",
    };
    for (const auto cls : blockedFocusClasses) {
        EXPECT_FALSE(evaluateFileDialogFastPath(
            L"#32770", cls, defViewAnc.data(), defViewAnc.size(), false, false));
    }

    // DirectUIHWND / SysListView32 缺少 SHELLDLL_DefView 祖先时拒绝
    const std::array<std::wstring_view, 2> nonListAnc{L"DUIViewWndClassName", L"WorkerW"};
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"#32770", L"DirectUIHWND", nullptr, 0, false, false));
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"#32770", L"DirectUIHWND", nonListAnc.data(), nonListAnc.size(), false, false));
    EXPECT_FALSE(evaluateFileDialogFastPath(
        L"#32770", L"SysListView32", nonListAnc.data(), nonListAnc.size(), false, false));

    // 祖先链含搜索栏 / 地址栏 / 面包屑 / 导航栏时，即便同时出现 SHELLDLL_DefView 也必须拒绝
    const std::array<std::wstring_view, 6> forbiddenAncestors{
        L"UniversalSearchBand",
        L"SearchBox",
        L"Address Band Root",
        L"Breadcrumb Parent",
        L"TravelBand",
        L"ReBarWindow32",
    };
    for (const auto badAnc : forbiddenAncestors) {
        const std::array<std::wstring_view, 2> badChainBefore{badAnc, L"SHELLDLL_DefView"};
        EXPECT_FALSE(evaluateFileDialogFastPath(
            L"#32770", L"DirectUIHWND", badChainBefore.data(), badChainBefore.size(), false, false));
        const std::array<std::wstring_view, 2> badChainAfter{L"SHELLDLL_DefView", badAnc};
        EXPECT_FALSE(evaluateFileDialogFastPath(
            L"#32770", L"DirectUIHWND", badChainAfter.data(), badChainAfter.size(), false, false));
        EXPECT_FALSE(evaluateFileDialogFastPath(
            L"#32770", L"SHELLDLL_DefView", badChainAfter.data(), badChainAfter.size(), false, false));
    }
}

TEST(QuickLookFileDialogTest, BreadcrumbParserSupportsMultilingualPrefixesDriveRootsAndUnc) {
    using tools3000::core::parseDialogBreadcrumbDirectory;

    // 多语言前缀 + 本地目录（含半角/全角冒号与 Unicode Bidi 标记）
    const auto zh = parseDialogBreadcrumbDirectory(L"\u5730\u5740: C:\\repo\\Tools3000\\docs");
    EXPECT_EQ(zh.absoluteDir, L"C:\\repo\\Tools3000\\docs");
    EXPECT_TRUE(zh.specialFolderName.empty());

    const auto zhFullColon = parseDialogBreadcrumbDirectory(L"\u5730\u5740\uFF1AC:\\repo\\Tools3000\\docs\\");
    EXPECT_EQ(zhFullColon.absoluteDir, L"C:\\repo\\Tools3000\\docs");

    const auto en = parseDialogBreadcrumbDirectory(L"Address: C:\\repo\\Tools3000\\docs");
    EXPECT_EQ(en.absoluteDir, L"C:\\repo\\Tools3000\\docs");

    const auto de = parseDialogBreadcrumbDirectory(L"Adresse: D:\\Users\\Max\\Work\\");
    EXPECT_EQ(de.absoluteDir, L"D:\\Users\\Max\\Work");

    const auto fr = parseDialogBreadcrumbDirectory(L"Adresse : E:/Projects/Demo/");
    EXPECT_EQ(fr.absoluteDir, L"E:\\Projects\\Demo");

    const auto bidi = parseDialogBreadcrumbDirectory(L"\u200EAddress:\u200F C:\\repo\\docs");
    EXPECT_EQ(bidi.absoluteDir, L"C:\\repo\\docs");

    // 纯无前缀路径：盘符第 2 位冒号绝不可被误当成语言前缀截断
    const auto bareDrive = parseDialogBreadcrumbDirectory(L"C:\\repo\\Tools3000\\docs");
    EXPECT_EQ(bareDrive.absoluteDir, L"C:\\repo\\Tools3000\\docs");
    EXPECT_TRUE(bareDrive.specialFolderName.empty());

    const auto driveRoot = parseDialogBreadcrumbDirectory(L"C:\\");
    EXPECT_EQ(driveRoot.absoluteDir, L"C:\\");

    const auto noColonPrefix = parseDialogBreadcrumbDirectory(L"Address C:\\repo\\Tools3000");
    EXPECT_EQ(noColonPrefix.absoluteDir, L"C:\\repo\\Tools3000");

    // UNC 路径（无前缀 + 多语言前缀）
    const auto uncBare = parseDialogBreadcrumbDirectory(L"\\\\server\\share\\dir");
    EXPECT_EQ(uncBare.absoluteDir, L"\\\\server\\share\\dir");

    const auto uncPrefixed = parseDialogBreadcrumbDirectory(L"Address: \\\\fileserver\\team\\2026\\");
    EXPECT_EQ(uncPrefixed.absoluteDir, L"\\\\fileserver\\team\\2026");

    // 空输入与非法路径安全返回空
    EXPECT_TRUE(parseDialogBreadcrumbDirectory(L"").absoluteDir.empty());
    EXPECT_TRUE(parseDialogBreadcrumbDirectory(L"   ").specialFolderName.empty());
    const auto onlyPrefix = parseDialogBreadcrumbDirectory(L"\u5730\u5740:   ");
    EXPECT_TRUE(onlyPrefix.absoluteDir.empty());
    EXPECT_TRUE(onlyPrefix.specialFolderName.empty());
    const auto brokenUnc = parseDialogBreadcrumbDirectory(L"\\\\onlyserver");
    EXPECT_TRUE(brokenUnc.absoluteDir.empty());
    EXPECT_TRUE(brokenUnc.specialFolderName.empty());
}

TEST(QuickLookFileDialogTest, BreadcrumbParserExtractsSpecialKnownFolderNames) {
    using tools3000::core::parseDialogBreadcrumbDirectory;

    const auto zhDesktop = parseDialogBreadcrumbDirectory(L"\u5730\u5740: \u684C\u9762");
    EXPECT_TRUE(zhDesktop.absoluteDir.empty());
    EXPECT_EQ(zhDesktop.specialFolderName, L"\u684C\u9762");

    const auto enDownloads = parseDialogBreadcrumbDirectory(L"Address: Downloads");
    EXPECT_TRUE(enDownloads.absoluteDir.empty());
    EXPECT_EQ(enDownloads.specialFolderName, L"Downloads");

    const auto deDocs = parseDialogBreadcrumbDirectory(L"Adresse: Dokumente");
    EXPECT_TRUE(deDocs.absoluteDir.empty());
    EXPECT_EQ(deDocs.specialFolderName, L"Dokumente");

    const auto bareSpecial = parseDialogBreadcrumbDirectory(L"  Desktop  ");
    EXPECT_TRUE(bareSpecial.absoluteDir.empty());
    EXPECT_EQ(bareSpecial.specialFolderName, L"Desktop");

    // 含通配符或路径分隔符的异常内容不能当成特殊目录名
    EXPECT_TRUE(parseDialogBreadcrumbDirectory(L"Address: *.md").specialFolderName.empty());
    EXPECT_TRUE(parseDialogBreadcrumbDirectory(L"Address: invalid/path").specialFolderName.empty());
}

TEST(QuickLookFileDialogTest, FileNameEditCandidateHandlesQuotesMultiSelectPathsAndRejectsWildcards) {
    using tools3000::core::parseDialogFileNameEditCandidate;

    EXPECT_EQ(parseDialogFileNameEditCandidate(L"report.pdf"), L"report.pdf");
    EXPECT_EQ(parseDialogFileNameEditCandidate(L"  project plan 2026.docx  "), L"project plan 2026.docx");

    // 多选引号列表取首项
    EXPECT_EQ(parseDialogFileNameEditCandidate(L"\"a.txt\" \"b.txt\""), L"a.txt");
    EXPECT_EQ(parseDialogFileNameEditCandidate(L"\"my report.pdf\" \"other file.pdf\""), L"my report.pdf");
    EXPECT_EQ(parseDialogFileNameEditCandidate(L"\"C:\\repo\\docs\\guide.md\""), L"C:\\repo\\docs\\guide.md");

    // 绝对路径与 UNC 保留并规范化斜杠
    EXPECT_EQ(parseDialogFileNameEditCandidate(L"C:/repo/Tools3000/README.md"), L"C:\\repo\\Tools3000\\README.md");
    EXPECT_EQ(parseDialogFileNameEditCandidate(L"\\\\srv\\share\\img.png"), L"\\\\srv\\share\\img.png");

    // 拒绝通配符过滤器、导航占位与非法字符
    EXPECT_TRUE(parseDialogFileNameEditCandidate(L"*.md").empty());
    EXPECT_TRUE(parseDialogFileNameEditCandidate(L"*.*").empty());
    EXPECT_TRUE(parseDialogFileNameEditCandidate(L"file?.txt").empty());
    EXPECT_TRUE(parseDialogFileNameEditCandidate(L"\"*.png\"").empty());
    EXPECT_TRUE(parseDialogFileNameEditCandidate(L".").empty());
    EXPECT_TRUE(parseDialogFileNameEditCandidate(L"..").empty());
    EXPECT_TRUE(parseDialogFileNameEditCandidate(L"foo:bar").empty());
    EXPECT_TRUE(parseDialogFileNameEditCandidate(L"bad<name>.txt").empty());
    EXPECT_TRUE(parseDialogFileNameEditCandidate(L"   ").empty());
}

TEST(QuickLookFileDialogTest, SelectBestItemNameResolvesHiddenExtensionWithoutSaveAsPollution) {
    using tools3000::core::selectBestDialogItemName;

    // 1. 隐藏扩展名场景：edit 恰好为 focused + "." + ext 时采纳完整扩展名
    EXPECT_EQ(selectBestDialogItemName(L"README", L"README.md"), L"README.md");
    EXPECT_EQ(selectBestDialogItemName(L"report", L"Report.PDF"), L"Report.PDF");
    EXPECT_EQ(selectBestDialogItemName(L"archive.tar", L"archive.tar.gz"), L"archive.tar.gz");

    // 2. 另存为场景：底部残留旧文件名绝不能污染当前列表焦点项
    EXPECT_EQ(selectBestDialogItemName(L"architecture.md", L"\u672A\u547D\u540D.png"), L"architecture.md");
    EXPECT_EQ(selectBestDialogItemName(L"photo", L"photo.v2.png"), L"photo");

    // 3. 选择文件夹对话框场景：坚持焦点文件夹名
    EXPECT_EQ(selectBestDialogItemName(L"docs", L"previous_folder"), L"docs");

    // 4. 编辑框包含路径分隔符时绝不覆盖焦点项
    EXPECT_EQ(selectBestDialogItemName(L"README", L"C:\\other\\README.md"), L"README");

    // 5. 焦点项为空或 "." / ".." 时回退至合法 editCandidate（依然过滤通配符）
    EXPECT_EQ(selectBestDialogItemName(L"", L"fallback.txt"), L"fallback.txt");
    EXPECT_EQ(selectBestDialogItemName(L".", L"\"first.png\" \"second.png\""), L"first.png");
    EXPECT_EQ(selectBestDialogItemName(L"..", L"fallback.pdf"), L"fallback.pdf");
    EXPECT_TRUE(selectBestDialogItemName(L"", L"*.md").empty());
}

TEST(QuickLookFileDialogTest, AbsolutePathMatchesFocusedItemGuard) {
    using tools3000::core::doesAbsolutePathMatchFocusedItem;
    using tools3000::core::isAbsoluteDialogPath;

    EXPECT_TRUE(isAbsoluteDialogPath(L"C:\\repo\\file.txt"));
    EXPECT_TRUE(isAbsoluteDialogPath(L"\\\\server\\share\\file.txt"));
    EXPECT_FALSE(isAbsoluteDialogPath(L"file.txt"));
    EXPECT_FALSE(isAbsoluteDialogPath(L"\\\\onlyserver"));

    EXPECT_TRUE(doesAbsolutePathMatchFocusedItem(L"C:\\docs\\report.pdf", L"report.pdf"));
    EXPECT_TRUE(doesAbsolutePathMatchFocusedItem(L"C:\\docs\\report.pdf", L"report"));
    EXPECT_TRUE(doesAbsolutePathMatchFocusedItem(L"C:\\docs\\report.pdf", L"REPORT"));
    EXPECT_TRUE(doesAbsolutePathMatchFocusedItem(L"C:\\docs\\report.pdf", L""));
    EXPECT_TRUE(doesAbsolutePathMatchFocusedItem(L"C:\\docs\\report.pdf", L".."));
    EXPECT_FALSE(doesAbsolutePathMatchFocusedItem(L"C:\\docs\\old_save.png", L"new_doc.md"));
    EXPECT_FALSE(doesAbsolutePathMatchFocusedItem(L"relative.txt", L"relative.txt"));
}

TEST(QuickLookFileDialogTest, KnownFolderAliasAndSystemDisplayNameResolution) {
    using tools3000::core::DialogKnownFolderKind;
    using tools3000::core::QuickLookSelectionRegistry;
    using tools3000::core::matchDialogKnownFolderAlias;

    // 1. 离线多语种别名映射
    EXPECT_EQ(matchDialogKnownFolderAlias(L"Desktop"), DialogKnownFolderKind::Desktop);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"\u684C\u9762"), DialogKnownFolderKind::Desktop);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"Downloads"), DialogKnownFolderKind::Downloads);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"\u4E0B\u8F7D"), DialogKnownFolderKind::Downloads);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"Documents"), DialogKnownFolderKind::Documents);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"\u6587\u6863"), DialogKnownFolderKind::Documents);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"Pictures"), DialogKnownFolderKind::Pictures);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"\u56FE\u7247"), DialogKnownFolderKind::Pictures);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"Music"), DialogKnownFolderKind::Music);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"\u97F3\u4E50"), DialogKnownFolderKind::Music);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"Videos"), DialogKnownFolderKind::Videos);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"\u89C6\u9891"), DialogKnownFolderKind::Videos);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"Profile"), DialogKnownFolderKind::Profile);
    EXPECT_EQ(matchDialogKnownFolderAlias(L"UnknownVirtualFolder"), DialogKnownFolderKind::None);

    // 2. Windows 真实 KnownFolder 解析（中英文别名 + 系统 SHGetFileInfoW 本地化显示名）
    const std::wstring desktopEn = QuickLookSelectionRegistry::resolveDialogKnownFolderDirectory(L"Desktop");
    const std::wstring desktopZh = QuickLookSelectionRegistry::resolveDialogKnownFolderDirectory(L"\u684C\u9762");
    EXPECT_FALSE(desktopEn.empty());
    EXPECT_EQ(desktopEn, desktopZh);
    EXPECT_NE(GetFileAttributesW(desktopEn.c_str()), INVALID_FILE_ATTRIBUTES);

    const std::wstring downloadsEn = QuickLookSelectionRegistry::resolveDialogKnownFolderDirectory(L"Downloads");
    const std::wstring downloadsZh = QuickLookSelectionRegistry::resolveDialogKnownFolderDirectory(L"\u4E0B\u8F7D");
    EXPECT_FALSE(downloadsEn.empty());
    EXPECT_EQ(downloadsEn, downloadsZh);

    // 通过当前 OS 真实 SHGFI_DISPLAYNAME 反查，验证跨任意系统语言闭环
    PIDLIST_ABSOLUTE desktopPidl = nullptr;
    if (SUCCEEDED(SHGetKnownFolderIDList(FOLDERID_Desktop, 0, nullptr, &desktopPidl)) && desktopPidl) {
        SHFILEINFOW sfi{};
        const DWORD_PTR ok = SHGetFileInfoW(
            reinterpret_cast<LPCWSTR>(desktopPidl), 0, &sfi, sizeof(sfi), SHGFI_PIDL | SHGFI_DISPLAYNAME);
        CoTaskMemFree(desktopPidl);
        if (ok != 0 && sfi.szDisplayName[0] != L'\0') {
            const std::wstring resolvedByOsDisplay =
                QuickLookSelectionRegistry::resolveDialogKnownFolderDirectory(sfi.szDisplayName);
            EXPECT_EQ(resolvedByOsDisplay, desktopEn);
        }
    }

    EXPECT_TRUE(QuickLookSelectionRegistry::resolveDialogKnownFolderDirectory(
                    L"NonExistentVirtualFolder_Issue313")
                    .empty());
}

TEST(QuickLookFileDialogTest, CandidateDirectoryResolutionForHiddenExtensionAndFolders) {
    using tools3000::core::QuickLookSelectionRegistry;
    using tools3000::core::selectBestDialogItemName;
    namespace fs = std::filesystem;

    std::error_code ec;
    const fs::path baseDir = fs::temp_directory_path(ec) /
                             (L"t3k_ql_file_dialog_" + std::to_wstring(GetCurrentProcessId()));
    fs::remove_all(baseDir, ec);
    ASSERT_TRUE(fs::create_directories(baseDir / L"SubFolder", ec));

    {
        std::ofstream(baseDir / L"README.md") << "markdown";
        std::ofstream(baseDir / L"README.txt") << "plain text";
        std::ofstream(baseDir / L"AppEntry.lnk") << "shortcut";
    }

    struct CleanupGuard {
        fs::path dir;
        ~CleanupGuard() {
            std::error_code cleanEc;
            fs::remove_all(dir, cleanEc);
        }
    } cleanup{baseDir};

    const std::vector<std::wstring> dirs{baseDir.wstring()};

    // 隐藏扩展名歧义消除：同目录存在 README.md 与 README.txt 时，依据编辑框精准选中 README.md
    const std::wstring bestMd = selectBestDialogItemName(L"README", L"README.md");
    const auto hitMd = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(bestMd, dirs);
    ASSERT_TRUE(hitMd.has_value());
    EXPECT_EQ(fs::path(*hitMd), baseDir / L"README.md");

    // 另存为底部残留无关旧名时，焦点选中子文件夹 SubFolder 仍精准命中文件夹
    const std::wstring bestFolder = selectBestDialogItemName(L"SubFolder", L"\u672A\u547D\u540D.png");
    const auto hitFolder = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(bestFolder, dirs);
    ASSERT_TRUE(hitFolder.has_value());
    EXPECT_EQ(fs::path(*hitFolder), baseDir / L"SubFolder");

    // .lnk 快捷方式隐含扩展名解析
    const auto hitLnk = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(L"AppEntry", dirs);
    ASSERT_TRUE(hitLnk.has_value());
    EXPECT_EQ(fs::path(*hitLnk), baseDir / L"AppEntry.lnk");

    // 不存在的项返回 std::nullopt
    EXPECT_FALSE(QuickLookSelectionRegistry::resolveItemInCandidateDirectories(L"DoesNotExist.pdf", dirs).has_value());
}

TEST(QuickLookFileDialogTest, AdapterMaskDefaultsAndDynamicToggleRoundTrip) {
    using tools3000::core::QuickLookAdapterMask;
    using tools3000::core::QuickLookAdapterSettings;
    using tools3000::core::QuickLookSelectionRegistry;

    EXPECT_EQ(QuickLookAdapterMask::kFileDialog, 1u << 6);
    EXPECT_NE(QuickLookAdapterMask::kDefaultAll & QuickLookAdapterMask::kFileDialog, 0u);

    QuickLookAdapterSettings defaults{};
    EXPECT_TRUE(defaults.fileDialog);

    auto& reg = QuickLookSelectionRegistry::instance();
    const auto prev = reg.getAdapterSettings();
    struct RestoreGuard {
        QuickLookSelectionRegistry& r;
        QuickLookAdapterSettings orig;
        ~RestoreGuard() { r.setAdapterSettings(orig); }
    } guard{reg, prev};

    // 仅开启 fileDialog
    reg.setAdapterSettings(QuickLookAdapterSettings{false, false, false, false, false, false, true});
    EXPECT_EQ(reg.adapterMask(), QuickLookAdapterMask::kFileDialog);
    EXPECT_TRUE(reg.getAdapterSettings().fileDialog);
    EXPECT_FALSE(reg.getAdapterSettings().directoryOpus);

    // 动态关闭 fileDialog
    reg.setAdapterSettings(QuickLookAdapterSettings{false, false, false, false, false, false, false});
    EXPECT_EQ(reg.adapterMask(), 0u);
    EXPECT_FALSE(reg.getAdapterSettings().fileDialog);

    // 8 项全开等于 kDefaultAll
    reg.setAdapterSettings(QuickLookAdapterSettings{true, true, true, true, true, true, true, true});
    EXPECT_EQ(reg.adapterMask(), QuickLookAdapterMask::kDefaultAll);
    EXPECT_TRUE(reg.getAdapterSettings().fileDialog);
    EXPECT_TRUE(reg.getAdapterSettings().xyplorer);
}

TEST(QuickLookFileDialogTest, ConfigReloadPersistsAndTogglesFileDialogAdapter) {
    using tools3000::core::ConfigManager;
    using tools3000::core::QuickLookAdapterMask;
    using tools3000::core::QuickLookAdapterSettings;
    using tools3000::core::QuickLookSelectionRegistry;
    namespace fs = std::filesystem;

    std::error_code ec;
    const fs::path cfgDir = fs::temp_directory_path(ec) /
                            (L"t3k_ql_fd_cfg_" + std::to_wstring(GetCurrentProcessId()));
    fs::remove_all(cfgDir, ec);
    ASSERT_TRUE(fs::create_directories(cfgDir, ec));

    auto& cfg = ConfigManager::instance();
    const auto prevCfgPath = cfg.configFilePath();
    const auto prevAdapters = QuickLookSelectionRegistry::instance().getAdapterSettings();
    ASSERT_TRUE(cfg.initialize(cfgDir));

    struct ConfigRestoreGuard {
        fs::path tempDir;
        fs::path prevPath;
        QuickLookAdapterSettings prevSettings;
        ~ConfigRestoreGuard() {
            QuickLookSelectionRegistry::instance().setAdapterSettings(prevSettings);
            if (!prevPath.empty()) {
                (void)ConfigManager::instance().initialize(prevPath.parent_path());
            } else {
                ConfigManager::instance().shutdown();
            }
            std::error_code cleanEc;
            fs::remove_all(tempDir, cleanEc);
        }
    } restoreGuard{cfgDir, prevCfgPath, prevAdapters};

    // 空白配置下 reloadFromConfig 必须默认启用 fileDialog
    QuickLookSelectionRegistry::instance().reloadFromConfig();
    EXPECT_TRUE(QuickLookSelectionRegistry::instance().getAdapterSettings().fileDialog);
    EXPECT_NE(QuickLookSelectionRegistry::instance().adapterMask() & QuickLookAdapterMask::kFileDialog, 0u);

    // 写入关闭配置后 reloadFromConfig 必须即时关闭掩码
    cfg.set<bool>("/quickLook/adapters/fileDialog", false);
    QuickLookSelectionRegistry::instance().reloadFromConfig();
    EXPECT_FALSE(QuickLookSelectionRegistry::instance().getAdapterSettings().fileDialog);
    EXPECT_EQ(QuickLookSelectionRegistry::instance().adapterMask() & QuickLookAdapterMask::kFileDialog, 0u);

    // 恢复开启配置后 reloadFromConfig 重新点亮
    cfg.set<bool>("/quickLook/adapters/fileDialog", true);
    QuickLookSelectionRegistry::instance().reloadFromConfig();
    EXPECT_TRUE(QuickLookSelectionRegistry::instance().getAdapterSettings().fileDialog);
    EXPECT_NE(QuickLookSelectionRegistry::instance().adapterMask() & QuickLookAdapterMask::kFileDialog, 0u);
}

TEST(QuickLookFileDialogTest, SyntheticWin32ListViewAndEditReadEndToEndResolution) {
    using tools3000::core::QuickLookSelectionRegistry;
    using tools3000::core::parseDialogBreadcrumbDirectory;
    using tools3000::core::parseDialogFileNameEditCandidate;
    using tools3000::core::selectBestDialogItemName;
    namespace fs = std::filesystem;

    std::error_code ec;
    const fs::path workDir = fs::temp_directory_path(ec) /
                             (L"t3k_ql_fd_lv_" + std::to_wstring(GetCurrentProcessId()));
    fs::remove_all(workDir, ec);
    ASSERT_TRUE(fs::create_directories(workDir, ec));
    {
        std::ofstream(workDir / L"design_spec.md") << "# spec";
        std::ofstream(workDir / L"design_spec.txt") << "txt";
    }

    struct TempCleanup {
        fs::path dir;
        ~TempCleanup() {
            std::error_code cleanEc;
            fs::remove_all(dir, cleanEc);
        }
    } cleanup{workDir};

    // 搭建本地隐藏宿主窗口 + SysListView32 + 底部 Edit(1152)，验证真实 Win32 控件文本读取闭环
    HWND hostWnd = CreateWindowExW(
        0, L"STATIC", L"T3K_FileDialog_Host", WS_POPUP,
        0, 0, 320, 240, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(hostWnd, nullptr);

    HWND lvWnd = CreateWindowExW(
        0, WC_LISTVIEWW, L"", WS_CHILD | LVS_REPORT | LVS_SINGLESEL,
        0, 0, 280, 160, hostWnd, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(lvWnd, nullptr);

    HWND editWnd = CreateWindowExW(
        0, L"Edit", L"\"design_spec.md\" \"other.txt\"", WS_CHILD,
        0, 170, 280, 24, hostWnd, reinterpret_cast<HMENU>(static_cast<INT_PTR>(1152)),
        GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(editWnd, nullptr);

    struct WindowGuard {
        HWND hHost;
        ~WindowGuard() {
            if (hHost && IsWindow(hHost)) {
                DestroyWindow(hHost);
            }
        }
    } winGuard{hostWnd};

    std::wstring item0 = L"design_spec";
    LVITEMW ins0{};
    ins0.mask = LVIF_TEXT;
    ins0.iItem = 0;
    ins0.pszText = item0.data();
    ASSERT_NE(ListView_InsertItem(lvWnd, &ins0), -1);
    ListView_SetItemState(lvWnd, 0, LVIS_FOCUSED | LVIS_SELECTED, LVIS_FOCUSED | LVIS_SELECTED);

    const std::wstring focusedName = QuickLookSelectionRegistry::readListViewFocusedTextBounded(lvWnd);
    EXPECT_EQ(focusedName, L"design_spec");

    wchar_t editBuf[256]{};
    ASSERT_GT(GetWindowTextW(editWnd, editBuf, static_cast<int>(std::size(editBuf))), 0);
    const std::wstring editCand = parseDialogFileNameEditCandidate(editBuf);
    EXPECT_EQ(editCand, L"design_spec.md");

    const auto parsedDir = parseDialogBreadcrumbDirectory(L"\u5730\u5740: " + workDir.wstring());
    EXPECT_EQ(parsedDir.absoluteDir, workDir.wstring());

    const std::wstring bestName = selectBestDialogItemName(focusedName, editCand);
    EXPECT_EQ(bestName, L"design_spec.md");

    const auto resolved = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(
        bestName, {parsedDir.absoluteDir});
    ASSERT_TRUE(resolved.has_value());
    EXPECT_EQ(fs::path(*resolved), workDir / L"design_spec.md");
}
