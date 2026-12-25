// ─────────────────────────────────────────────────────────────────────────────
// test_dialog.inc — DIALOG 模块化单元测试集
// ─────────────────────────────────────────────────────────────────────────────
#include "core/utils/ActiveFolderDetector.h"
#include "core/utils/DirectoryOpusHelper.h"
#include "core/utils/RustyFilesFolderHelper.h"

TEST(PathMemoryManagerTest, AppMemoryAndHistory) {
    auto& mgr = tools3000::dialog::PathMemoryManager::instance();
    mgr.setEnabled(true);
    mgr.setPerAppMemoryEnabled(true);
    mgr.setQuickSwitchEnabled(true);
    mgr.setRibbonEnabled(true);
    mgr.setRibbonPosition("top-right");

    EXPECT_TRUE(mgr.isEnabled());
    EXPECT_TRUE(mgr.isPerAppMemoryEnabled());
    EXPECT_TRUE(mgr.isQuickSwitchEnabled());
    EXPECT_TRUE(mgr.isRibbonEnabled());
    EXPECT_EQ(mgr.getRibbonPosition(), "top-right");

    // 记录应用专属路径
    mgr.clearAppMemories();
    mgr.recordAppPath("Code.exe", "D:\\repo\\tools3000");
    EXPECT_EQ(mgr.getAppPath("Code.exe"), "D:\\repo\\tools3000");
    EXPECT_EQ(mgr.getAppPath("CODE.EXE"), "D:\\repo\\tools3000"); // 同一 EXE 多实例共享键

    mgr.recordAppPath("chrome.exe", "C:\\Downloads");
    EXPECT_EQ(mgr.getAppPath("chrome.exe"), "C:\\Downloads");

    // 固定母工作区优先级
    mgr.setAppFixedWorkspace("Code.exe", "C:\\repo", true);
    EXPECT_EQ(mgr.getEffectiveAppPath("Code.exe"), "C:\\repo");
    mgr.recordAppPath("Code.exe", "C:\\repo\\OpenERP"); // 动态变更不影响固定母工作区
    EXPECT_EQ(mgr.getEffectiveAppPath("Code.exe"), "C:\\repo");
    EXPECT_EQ(mgr.getAppPath("Code.exe"), "C:\\repo\\OpenERP");

    mgr.setAppFixedWorkspace("Code.exe", "C:\\repo", false);
    // 未固定时必须精确恢复上一次目录，不得擅自提升到收藏的“母工作区”。
    EXPECT_EQ(mgr.getEffectiveAppPath("Code.exe"), "C:\\repo\\OpenERP");
    mgr.recordAppPath("Code.exe", "E:\\StandaloneProject");
    EXPECT_EQ(mgr.getEffectiveAppPath("Code.exe"), "E:\\StandaloneProject");

    mgr.removeAppMemory("new-app.exe");
    EXPECT_TRUE(mgr.getEffectiveAppPath("new-app.exe").empty()); // 首次使用保持系统原生目录

    auto memories = mgr.getAllAppMemories();
    EXPECT_GE(memories.size(), 2u);


    mgr.removeAppMemory("chrome.exe");
    EXPECT_TRUE(mgr.getAppPath("chrome.exe").empty());

    // 最近使用文件夹 (MRU)
    mgr.clearRecentPaths();
    mgr.recordRecentPath("C:\\FolderA");
    mgr.recordRecentPath("C:\\FolderB");
    mgr.recordRecentPath("C:\\FolderA"); // 重复置顶
    auto recent = mgr.getRecentPaths(5);
    EXPECT_EQ(recent.size(), 2u);
    EXPECT_EQ(recent[0], "C:\\FolderA");
    EXPECT_EQ(recent[1], "C:\\FolderB");

    // 收藏夹
    mgr.setFavorites({"C:\\repo", "D:\\Workspace"});
    auto favs = mgr.getFavorites();
    EXPECT_EQ(favs.size(), 2u);
    mgr.addFavorite("E:\\Projects");
    EXPECT_EQ(mgr.getFavorites().size(), 3u);
    mgr.removeFavorite("D:\\Workspace");
    EXPECT_EQ(mgr.getFavorites().size(), 2u);

    // 黑名单
    mgr.setBlacklist({"game.exe", "industrial.exe"});
    EXPECT_TRUE(mgr.isProcessBlacklisted("game.exe"));
    EXPECT_TRUE(mgr.isProcessBlacklisted("GAME.EXE"));
    EXPECT_FALSE(mgr.isProcessBlacklisted("code.exe"));
}


TEST(PathMemoryManagerTest, SelectionPathNormalization) {
    auto base = std::filesystem::temp_directory_path() /
                ("tools3000-dialog-memory-" + std::to_string(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(base, ec);
    ASSERT_TRUE(std::filesystem::create_directories(base / "ChosenFolder", ec));

    const auto selectedFile = base / "photo.psd";
    {
        std::ofstream file(selectedFile, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(file.good());
    }

    auto asPath = [](const std::string& utf8) {
        return std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(utf8)).lexically_normal();
    };
    auto asUtf8 = [](const std::filesystem::path& path) {
        return tools3000::core::WinUtils::wstringToUtf8(path.lexically_normal().native());
    };

    // 没有当前浏览目录上下文时，文件夹本身是唯一可靠结果。
    EXPECT_EQ(asPath(tools3000::dialog::PathMemoryManager::directoryForSelection(
                  asUtf8(base / "ChosenFolder"))),
              (base / "ChosenFolder").lexically_normal());

    // 文件夹选择器中高亮当前目录的子文件夹时，记忆它所在的当前目录，
    // 下次仍停留在同一选择层级，而不是钻入上次选择的子文件夹。
    EXPECT_EQ(asPath(tools3000::dialog::PathMemoryManager::directoryForSelection(
                  asUtf8(base / "ChosenFolder"), asUtf8(base))),
              base.lexically_normal());

    // 选择已有文件、保存尚不存在的文件：均记忆所在目录。
    EXPECT_EQ(asPath(tools3000::dialog::PathMemoryManager::directoryForSelection(
                  asUtf8(selectedFile))), base.lexically_normal());
    EXPECT_EQ(asPath(tools3000::dialog::PathMemoryManager::directoryForSelection(
                  asUtf8(base / "future-save.png"))), base.lexically_normal());
    EXPECT_EQ(asPath(tools3000::dialog::PathMemoryManager::directoryForSelection(
                  "relative-save.txt", asUtf8(base))), base.lexically_normal());

    // Windows 多选文件框会把底部输入显示为多个带引号的文件名。该文本不是
    // 单一路径；确认时应可靠回落到当前浏览目录，不能沿用更旧的 EXE 记忆。
    EXPECT_EQ(asPath(tools3000::dialog::PathMemoryManager::directoryForSelection(
                  "\"first.txt\" \"second.txt\"", asUtf8(base))),
              base.lexically_normal());

    std::filesystem::remove_all(base, ec);
}

TEST(ExplorerTrackerTest, PathNormalization) {
    EXPECT_EQ(tools3000::dialog::ExplorerTracker::normalizeFolderPath(L""), "");
    EXPECT_EQ(tools3000::dialog::ExplorerTracker::normalizeFolderPath(L"C:\\Windows"), "C:\\Windows");
    
    // URL 格式路径还原
    EXPECT_FALSE(tools3000::dialog::ExplorerTracker::normalizeFolderPath(L"file:///C:/Windows").empty());
}

TEST(DialogNavigatorTest, NullSafetyAndValidation) {
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(nullptr));
    EXPECT_EQ(tools3000::dialog::DialogNavigator::findPathEditControl(nullptr), nullptr);
    EXPECT_EQ(tools3000::dialog::DialogNavigator::findAddressBandControl(nullptr), nullptr);
    EXPECT_EQ(tools3000::dialog::DialogNavigator::findShellViewControl(nullptr), nullptr);
    EXPECT_EQ(tools3000::dialog::DialogNavigator::getCurrentDialogFolder(nullptr), "");
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::instance().navigateToFolder(nullptr, ""));
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::instance().navigateToFolder(nullptr, "C:\\NonExistentPath_12345"));
}

TEST(DialogNavigatorTest, NonFileDialogExclusion) {
    // 验证自身创建的普通窗口绝不会被误判为文件对话框
    HWND hwnd = CreateWindowExW(0, L"STATIC", L"TestDialog", WS_POPUP, 0, 0, 100, 100, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (hwnd) {
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(hwnd));
        DestroyWindow(hwnd);
    }
}

TEST(DialogNavigatorTest, PropertySheetExclusionAndRecognition) {
    // 1. 多语言标题排查：资源管理器属性对话框多语言标题后缀排除
    HWND propDlgZh = CreateWindowExW(0, L"#32770", L"test.txt 属性", WS_POPUP, 0, 0, 300, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (propDlgZh) {
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(propDlgZh, true));
        DestroyWindow(propDlgZh);
    }

    HWND propDlgEn = CreateWindowExW(0, L"#32770", L"document Properties", WS_POPUP, 0, 0, 300, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (propDlgEn) {
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(propDlgEn, true));
        DestroyWindow(propDlgEn);
    }

    HWND propDlgJa = CreateWindowExW(0, L"#32770", L"archive.zip のプロパティ", WS_POPUP, 0, 0, 300, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (propDlgJa) {
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(propDlgJa, true));
        DestroyWindow(propDlgJa);
    }

    HWND propDlgDe = CreateWindowExW(0, L"#32770", L"daten.pdf Eigenschaften", WS_POPUP, 0, 0, 300, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (propDlgDe) {
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(propDlgDe, true));
        DestroyWindow(propDlgDe);
    }

    HWND propDlgHk = CreateWindowExW(0, L"#32770", L"report.docx 內容", WS_POPUP, 0, 0, 300, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (propDlgHk) {
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(propDlgHk, true));
        DestroyWindow(propDlgHk);
    }

    // 2. 带有 ID_APPLY_NOW (0x3021) 按钮的标准属性表窗口绝对排除
    HWND dlgWithApply = CreateWindowExW(0, L"#32770", L"Settings", WS_POPUP, 0, 0, 300, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (dlgWithApply) {
        HWND applyBtn = CreateWindowExW(0, L"BUTTON", L"Apply", WS_CHILD, 0, 0, 50, 20, dlgWithApply,
                                        reinterpret_cast<HMENU>(static_cast<INT_PTR>(0x3021)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(applyBtn, nullptr);
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(dlgWithApply, true));
        DestroyWindow(dlgWithApply);
    }

    // 3. 普通无文件特征对话框绝对排除
    HWND genericDlg = CreateWindowExW(0, L"#32770", L"About", WS_POPUP, 0, 0, 300, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (genericDlg) {
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(genericDlg, true));
        DestroyWindow(genericDlg);
    }

    // 4. 普通输入框/重命名框（包含自定义 Edit 1001 与 OK 按钮）绝不能误判为文件对话框
    HWND inputPromptDlg = CreateWindowExW(0, L"#32770", L"Rename File", WS_POPUP, 0, 0, 350, 150, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (inputPromptDlg) {
        HWND customEdit = CreateWindowExW(0, L"EDIT", L"newname.txt", WS_CHILD, 0, 0, 200, 20, inputPromptDlg,
                                          reinterpret_cast<HMENU>(static_cast<INT_PTR>(1001)), GetModuleHandle(nullptr), nullptr);
        HWND okBtn = CreateWindowExW(0, L"BUTTON", L"OK", WS_CHILD, 0, 0, 50, 20, inputPromptDlg,
                                     reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDOK)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(customEdit, nullptr);
        EXPECT_NE(okBtn, nullptr);
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(inputPromptDlg, true));
        DestroyWindow(inputPromptDlg);
    }

    // 5. 经典文件对话框特征（标准 edt1: 1152 + IDOK 确认按钮）正向识别
    HWND fileDlg = CreateWindowExW(0, L"#32770", L"Save As", WS_POPUP, 0, 0, 400, 300, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (fileDlg) {
        HWND edit = CreateWindowExW(0, L"EDIT", L"doc.txt", WS_CHILD, 0, 0, 100, 20, fileDlg,
                                    reinterpret_cast<HMENU>(static_cast<INT_PTR>(1152)), GetModuleHandle(nullptr), nullptr);
        HWND okBtn = CreateWindowExW(0, L"BUTTON", L"Save", WS_CHILD, 0, 0, 50, 20, fileDlg,
                                     reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDOK)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(edit, nullptr);
        EXPECT_NE(okBtn, nullptr);
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isFileDialog(fileDlg, true));
        DestroyWindow(fileDlg);
    }
}

TEST(DialogNavigatorTest, ProgressAndTransferDialogExclusion) {
    auto ensureClassRegistered = [](const wchar_t* className) {
        WNDCLASSEXW wc = {sizeof(WNDCLASSEXW)};
        if (!GetClassInfoExW(GetModuleHandle(nullptr), className, &wc)) {
            wc.lpfnWndProc = DefWindowProcW;
            wc.hInstance = GetModuleHandle(nullptr);
            wc.lpszClassName = className;
            RegisterClassExW(&wc);
        }
    };
    ensureClassRegistered(L"OperationStatusWindow");
    ensureClassRegistered(L"msctls_progress32");

    // 1. OperationStatusWindow 窗口类名（Windows 资源管理器现代文件传输/复制窗口）必须 100% 判定为进度窗口且非文件对话框
    HWND opStatusWnd = CreateWindowExW(0, L"OperationStatusWindow", L"Operation", WS_POPUP, 0, 0, 400, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (opStatusWnd) {
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isProgressOrTransferDialog(opStatusWnd));
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(opStatusWnd, true));
        DestroyWindow(opStatusWnd);
    }

    // 2. 多语言标题匹配：包含“正在复制”、“Copying”等文件传输关键字的 #32770 对话框必须 100% 排除
    HWND copyDlgZh = CreateWindowExW(0, L"#32770", L"正在复制 1,234 个项目 (剩余 30 秒)", WS_POPUP, 0, 0, 400, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (copyDlgZh) {
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isProgressOrTransferDialog(copyDlgZh));
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(copyDlgZh, true));
        DestroyWindow(copyDlgZh);
    }

    HWND copyDlgEn = CreateWindowExW(0, L"#32770", L"Copying 500 items from Source to Target", WS_POPUP, 0, 0, 400, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (copyDlgEn) {
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isProgressOrTransferDialog(copyDlgEn));
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(copyDlgEn, true));
        DestroyWindow(copyDlgEn);
    }

    // 3. 包含 msctls_progress32 进度条控件的普通标题弹窗，必须判定为进度窗口且排除
    HWND progControlDlg = CreateWindowExW(0, L"#32770", L"Transferring Data", WS_POPUP, 0, 0, 400, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (progControlDlg) {
        HWND progressBar = CreateWindowExW(0, L"msctls_progress32", L"", WS_CHILD, 0, 0, 200, 20, progControlDlg,
                                          reinterpret_cast<HMENU>(static_cast<INT_PTR>(100)), GetModuleHandle(nullptr), nullptr);
        HWND cancelBtn = CreateWindowExW(0, L"BUTTON", L"Cancel", WS_CHILD, 0, 0, 50, 20, progControlDlg,
                                         reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDCANCEL)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(progressBar, nullptr);
        EXPECT_NE(cancelBtn, nullptr);
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isProgressOrTransferDialog(progControlDlg));
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(progControlDlg, true));
        DestroyWindow(progControlDlg);
    }

    // 4. 只有 IDCANCEL 取消按钮而无 IDOK 确认按钮的 #32770 窗口，绝不能判定为文件对话框
    HWND cancelOnlyDlg = CreateWindowExW(0, L"#32770", L"Working...", WS_POPUP, 0, 0, 400, 200, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (cancelOnlyDlg) {
        HWND cancelBtn = CreateWindowExW(0, L"BUTTON", L"Cancel", WS_CHILD, 0, 0, 50, 20, cancelOnlyDlg,
                                         reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDCANCEL)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(cancelBtn, nullptr);
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(cancelOnlyDlg, true));
        DestroyWindow(cancelOnlyDlg);
    }

    // 5. 现代 IFileDialog (含 SHELLDLL_DefView 及 Address Band Root 内嵌 msctls_progress32) 绝不能被误判为传输进度框
    ensureClassRegistered(L"SHELLDLL_DefView");
    ensureClassRegistered(L"Address Band Root");
    HWND modernFileDlg = CreateWindowExW(0, L"#32770", L"打开文件夹", WS_POPUP, 0, 0, 600, 450, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (modernFileDlg) {
        HWND defView = CreateWindowExW(0, L"SHELLDLL_DefView", L"", WS_CHILD, 0, 40, 580, 350, modernFileDlg,
                                       reinterpret_cast<HMENU>(static_cast<INT_PTR>(100)), GetModuleHandle(nullptr), nullptr);
        HWND addrBand = CreateWindowExW(0, L"Address Band Root", L"", WS_CHILD, 0, 0, 580, 32, modernFileDlg,
                                        reinterpret_cast<HMENU>(static_cast<INT_PTR>(41477)), GetModuleHandle(nullptr), nullptr);
        HWND addrProg = CreateWindowExW(0, L"msctls_progress32", L"", WS_CHILD, 0, 0, 580, 32, addrBand,
                                        reinterpret_cast<HMENU>(static_cast<INT_PTR>(101)), GetModuleHandle(nullptr), nullptr);
        HWND okBtn = CreateWindowExW(0, L"BUTTON", L"选择文件夹", WS_CHILD, 420, 400, 80, 28, modernFileDlg,
                                     reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDOK)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(defView, nullptr);
        EXPECT_NE(addrBand, nullptr);
        EXPECT_NE(addrProg, nullptr);
        EXPECT_NE(okBtn, nullptr);
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isProgressOrTransferDialog(modernFileDlg));
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isFileDialog(modernFileDlg, true));
        EXPECT_EQ(tools3000::dialog::DialogNavigator::detectDialogType(modernFileDlg), tools3000::dialog::DialogType::Modern);
        DestroyWindow(modernFileDlg);
    }
}

TEST(DialogNavigatorTest, InstallerProcessDetection) {
    // 1. 安装/卸载/更新引导程序关键词正向识别
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("setup.exe"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("SETUP.EXE"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("Git-2.43.0-64-bit.setup.exe"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("VSCodeUserSetup-x64-1.85.1.exe"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("MyApp_installer.exe"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("unins000.exe"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("uninstall.exe"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("msiexec.exe"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("app_update.exe"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("patch_installer.exe"));
    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerProcess("deploy_wizard.exe"));

    // 2. 普通日常软件反向识别（不得误判为安装程序）
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::isInstallerProcess("Code.exe"));
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::isInstallerProcess("notepad.exe"));
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::isInstallerProcess("explorer.exe"));
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::isInstallerProcess("chrome.exe"));
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::isInstallerProcess("photoshop.exe"));
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::isInstallerProcess("powershell.exe"));
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::isInstallerProcess(""));
}

TEST(DialogNavigatorTest, FolderPickerRecognition) {
    auto ensureClassRegistered = [](const wchar_t* className) {
        WNDCLASSEXW wc = {sizeof(WNDCLASSEXW)};
        if (!GetClassInfoExW(GetModuleHandle(nullptr), className, &wc)) {
            wc.lpfnWndProc = DefWindowProcW;
            wc.hInstance = GetModuleHandle(nullptr);
            wc.lpszClassName = className;
            RegisterClassExW(&wc);
        }
    };
    ensureClassRegistered(L"SysTreeView32");
    ensureClassRegistered(L"NamespaceTreeControl");

    // 1. 标准 SHBrowseForFolder 树形控件 + 确认按钮 + 取消按钮
    HWND pickerDlg = CreateWindowExW(0, L"#32770", L"选择文件夹", WS_POPUP, 0, 0, 350, 400, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (pickerDlg) {
        HWND tree = CreateWindowExW(0, L"SysTreeView32", L"", WS_CHILD, 0, 0, 300, 300, pickerDlg,
                                   reinterpret_cast<HMENU>(static_cast<INT_PTR>(100)), GetModuleHandle(nullptr), nullptr);
        HWND okBtn = CreateWindowExW(0, L"BUTTON", L"确定", WS_CHILD, 0, 0, 60, 25, pickerDlg,
                                     reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDOK)), GetModuleHandle(nullptr), nullptr);
        HWND cancelBtn = CreateWindowExW(0, L"BUTTON", L"取消", WS_CHILD, 0, 0, 60, 25, pickerDlg,
                                         reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDCANCEL)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(tree, nullptr);
        EXPECT_NE(okBtn, nullptr);
        EXPECT_NE(cancelBtn, nullptr);

        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isProgressOrTransferDialog(pickerDlg));
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isFileDialog(pickerDlg, true));
        EXPECT_EQ(tools3000::dialog::DialogNavigator::detectDialogType(pickerDlg), tools3000::dialog::DialogType::FolderPicker);

        DestroyWindow(pickerDlg);
    }

    // 2. 现代 NamespaceTreeControl 架构
    HWND nsPickerDlg = CreateWindowExW(0, L"#32770", L"Browse For Folder", WS_POPUP, 0, 0, 350, 400, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (nsPickerDlg) {
        HWND nsTree = CreateWindowExW(0, L"NamespaceTreeControl", L"", WS_CHILD, 0, 0, 300, 300, nsPickerDlg,
                                     reinterpret_cast<HMENU>(static_cast<INT_PTR>(101)), GetModuleHandle(nullptr), nullptr);
        HWND okBtn = CreateWindowExW(0, L"BUTTON", L"OK", WS_CHILD, 0, 0, 60, 25, nsPickerDlg,
                                     reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDOK)), GetModuleHandle(nullptr), nullptr);
        HWND cancelBtn = CreateWindowExW(0, L"BUTTON", L"Cancel", WS_CHILD, 0, 0, 60, 25, nsPickerDlg,
                                         reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDCANCEL)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(nsTree, nullptr);
        EXPECT_NE(okBtn, nullptr);
        EXPECT_NE(cancelBtn, nullptr);

        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isProgressOrTransferDialog(nsPickerDlg));
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isFileDialog(nsPickerDlg, true));
        EXPECT_EQ(tools3000::dialog::DialogNavigator::detectDialogType(nsPickerDlg), tools3000::dialog::DialogType::FolderPicker);

        DestroyWindow(nsPickerDlg);
    }
}

TEST(DialogNavigatorTest, InstallerOrWizardDetection) {
    // 1. 窗口标题命中向导关键字（非标准进程名如 A.exe）
    HWND wizardDlg = CreateWindowExW(0, L"#32770", L"Software A 安装向导 (Setup Wizard)", WS_POPUP, 0, 0, 500, 400, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (wizardDlg) {
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerOrWizard(wizardDlg));
        DestroyWindow(wizardDlg);
    }

    // 2. 包含向导后退按钮 (< Back / 上一步 / ID 0x3023)
    HWND customWizard = CreateWindowExW(0, L"#32770", L"Select Options", WS_POPUP, 0, 0, 500, 400, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (customWizard) {
        HWND backBtn = CreateWindowExW(0, L"BUTTON", L"< 上一步(&B)", WS_CHILD, 0, 0, 60, 25, customWizard,
                                      reinterpret_cast<HMENU>(static_cast<INT_PTR>(0x3023)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(backBtn, nullptr);
        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerOrWizard(customWizard));
        DestroyWindow(customWizard);
    }

    // 3. 普通文件对话框（非向导）应返回 false
    HWND normalDlg = CreateWindowExW(0, L"#32770", L"另存为", WS_POPUP, 0, 0, 400, 300, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (normalDlg) {
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isInstallerOrWizard(normalDlg));
        DestroyWindow(normalDlg);
    }
}

TEST(DialogNavigatorTest, WizardComponentTreeExclusion) {
    auto ensureClassRegistered = [](const wchar_t* className) {
        WNDCLASSEXW wc = {sizeof(WNDCLASSEXW)};
        if (!GetClassInfoExW(GetModuleHandle(nullptr), className, &wc)) {
            wc.lpfnWndProc = DefWindowProcW;
            wc.hInstance = GetModuleHandle(nullptr);
            wc.lpszClassName = className;
            RegisterClassExW(&wc);
        }
    };
    ensureClassRegistered(L"SysTreeView32");

    // 安装程序“选择组件”向导页（包含树形控件、Next 按钮与 Back 按钮，总控件数 > 18）
    // 绝不能误判为目录选择器或文件对话框
    HWND compPage = CreateWindowExW(0, L"#32770", L"选择安装组件", WS_POPUP, 0, 0, 550, 450, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (compPage) {
        HWND tree = CreateWindowExW(0, L"SysTreeView32", L"", WS_CHILD, 0, 0, 300, 200, compPage,
                                   reinterpret_cast<HMENU>(static_cast<INT_PTR>(100)), GetModuleHandle(nullptr), nullptr);
        HWND nextBtn = CreateWindowExW(0, L"BUTTON", L"下一步(&N) >", WS_CHILD, 0, 0, 70, 25, compPage,
                                      reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDOK)), GetModuleHandle(nullptr), nullptr);
        HWND backBtn = CreateWindowExW(0, L"BUTTON", L"< 上一步(&B)", WS_CHILD, 0, 0, 70, 25, compPage,
                                      reinterpret_cast<HMENU>(static_cast<INT_PTR>(0x3023)), GetModuleHandle(nullptr), nullptr);
        HWND cancelBtn = CreateWindowExW(0, L"BUTTON", L"取消", WS_CHILD, 0, 0, 70, 25, compPage,
                                         reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDCANCEL)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(tree, nullptr);
        EXPECT_NE(nextBtn, nullptr);
        EXPECT_NE(backBtn, nullptr);
        EXPECT_NE(cancelBtn, nullptr);

        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isInstallerOrWizard(compPage));
        EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(compPage, true));
        EXPECT_EQ(tools3000::dialog::DialogNavigator::detectDialogType(compPage), tools3000::dialog::DialogType::Unknown);

        DestroyWindow(compPage);
    }
}

TEST(DialogNavigatorTest, FolderPickerSafeNavigation) {
    auto ensureClassRegistered = [](const wchar_t* className) {
        WNDCLASSEXW wc = {sizeof(WNDCLASSEXW)};
        if (!GetClassInfoExW(GetModuleHandle(nullptr), className, &wc)) {
            wc.lpfnWndProc = DefWindowProcW;
            wc.hInstance = GetModuleHandle(nullptr);
            wc.lpszClassName = className;
            RegisterClassExW(&wc);
        }
    };
    ensureClassRegistered(L"SysTreeView32");

    HWND pickerDlg = CreateWindowExW(0, L"#32770", L"选择文件夹", WS_POPUP, 0, 0, 400, 400, nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    if (pickerDlg) {
        HWND tree = CreateWindowExW(0, L"SysTreeView32", L"", WS_CHILD, 0, 0, 300, 250, pickerDlg,
                                   reinterpret_cast<HMENU>(static_cast<INT_PTR>(100)), GetModuleHandle(nullptr), nullptr);
        HWND edit = CreateWindowExW(0, L"EDIT", L"C:\\OldFolder", WS_CHILD, 0, 0, 300, 25, pickerDlg,
                                   reinterpret_cast<HMENU>(static_cast<INT_PTR>(1001)), GetModuleHandle(nullptr), nullptr);
        HWND okBtn = CreateWindowExW(0, L"BUTTON", L"确定", WS_CHILD, 0, 0, 60, 25, pickerDlg,
                                     reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDOK)), GetModuleHandle(nullptr), nullptr);
        HWND cancelBtn = CreateWindowExW(0, L"BUTTON", L"取消", WS_CHILD, 0, 0, 60, 25, pickerDlg,
                                         reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDCANCEL)), GetModuleHandle(nullptr), nullptr);
        EXPECT_NE(tree, nullptr);
        EXPECT_NE(edit, nullptr);
        EXPECT_NE(okBtn, nullptr);
        EXPECT_NE(cancelBtn, nullptr);

        EXPECT_TRUE(tools3000::dialog::DialogNavigator::isFileDialog(pickerDlg, true));
        EXPECT_EQ(tools3000::dialog::DialogNavigator::detectDialogType(pickerDlg), tools3000::dialog::DialogType::FolderPicker);

        std::string tempDir = tools3000::core::WinUtils::wstringToUtf8(std::filesystem::temp_directory_path().native());
        bool navigated = tools3000::dialog::DialogNavigator::instance().navigateToFolder(pickerDlg, tempDir);
        EXPECT_TRUE(navigated);

        // 验证文本已被安全更新为目标目录，且没有被恢复为 OldFolder，也没有导致窗口意外关闭
        EXPECT_TRUE(IsWindow(pickerDlg));
        wchar_t textBuf[MAX_PATH] = {0};
        GetWindowTextW(edit, textBuf, MAX_PATH);
        std::wstring currentText = textBuf;
        EXPECT_NE(currentText, L"C:\\OldFolder");
        EXPECT_EQ(currentText, std::filesystem::temp_directory_path().native());

        DestroyWindow(pickerDlg);
    }
}

#include "dialog/DialogEventAndLayoutPolicy.h"

TEST(DialogEventAndLayoutPolicyTest, WinEventFilterPreservesChildInvokedAndBlocksChildHide) {
    const HWND fakeHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x12340001));
    EXPECT_FALSE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_INVOKED, nullptr, OBJID_WINDOW, CHILDID_SELF));

    EXPECT_TRUE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_INVOKED, fakeHwnd, OBJID_WINDOW, CHILDID_SELF));
    EXPECT_TRUE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_INVOKED, fakeHwnd, OBJID_CLIENT, CHILDID_SELF));
    EXPECT_TRUE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_INVOKED, fakeHwnd, 5, 0));
    EXPECT_TRUE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_INVOKED, fakeHwnd, OBJID_CLIENT, 3));

    EXPECT_TRUE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_HIDE, fakeHwnd, OBJID_WINDOW, CHILDID_SELF));
    EXPECT_FALSE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_HIDE, fakeHwnd, 4, CHILDID_SELF));
    EXPECT_FALSE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_HIDE, fakeHwnd, OBJID_WINDOW, 2));
    EXPECT_FALSE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_DESTROY, fakeHwnd, 1, 1));
    EXPECT_FALSE(tools3000::dialog::shouldProcessDialogWinEvent(EVENT_OBJECT_SHOW, fakeHwnd, 2, CHILDID_SELF));
}

TEST(DialogEventAndLayoutPolicyTest, RibbonSafeHorizontalPlacementProtectsCaptionButtons) {
    for (float scale : {1.0f, 1.5f}) {
        const int leftSafeOffset = static_cast<int>(112.0f * scale);
        const int rightSafeOffset = static_cast<int>(145.0f * scale);

        RECT wideDlg{100, 100, 100 + static_cast<int>(800 * scale), 600};
        int posX = 0;
        int maxAvail = 0;
        const int wideRibbonW = static_cast<int>(320 * scale);
        EXPECT_TRUE(tools3000::dialog::computeSafeRibbonHorizontalPlacement(
            wideDlg, scale, wideRibbonW, "top-right", posX, maxAvail));
        EXPECT_GE(posX, wideDlg.left + leftSafeOffset);
        EXPECT_LE(posX + wideRibbonW, wideDlg.right - rightSafeOffset);

        EXPECT_TRUE(tools3000::dialog::computeSafeRibbonHorizontalPlacement(
            wideDlg, scale, wideRibbonW, "top-center", posX, maxAvail));
        EXPECT_GE(posX, wideDlg.left + leftSafeOffset);
        EXPECT_LE(posX + wideRibbonW, wideDlg.right - rightSafeOffset);

        RECT compactDlg{200, 150, 200 + static_cast<int>(360 * scale), 500};
        const int compactRibbonW = static_cast<int>(90 * scale);
        EXPECT_TRUE(tools3000::dialog::computeSafeRibbonHorizontalPlacement(
            compactDlg, scale, compactRibbonW, "top-center", posX, maxAvail));
        EXPECT_GE(posX, compactDlg.left + leftSafeOffset);
        EXPECT_LE(posX + compactRibbonW, compactDlg.right - rightSafeOffset);

        EXPECT_FALSE(tools3000::dialog::computeSafeRibbonHorizontalPlacement(
            compactDlg, scale, wideRibbonW, "top-right", posX, maxAvail));

        RECT tinyDlg{0, 0, static_cast<int>(280 * scale), 300};
        EXPECT_FALSE(tools3000::dialog::computeSafeRibbonHorizontalPlacement(
            tinyDlg, scale, static_cast<int>(64 * scale), "top-right", posX, maxAvail));
    }
}

TEST(DialogEventAndLayoutPolicyTest, RibbonRightAlignedRelayoutShiftsLeftWhenCapsuleExpands) {
    for (float scale : {1.0f, 1.5f, 2.0f}) {
        const int rightSafeOffset = static_cast<int>(145.0f * scale);
        RECT dlgRect{120, 80, 120 + static_cast<int>(860 * scale), 640};

        int initialPosX = 0;
        int maxAvail = 0;
        const int narrowW = static_cast<int>(160 * scale);
        ASSERT_TRUE(tools3000::dialog::computeSafeRibbonHorizontalPlacement(
            dlgRect, scale, narrowW, "top-right", initialPosX, maxAvail));

        int expandedPosX = 0;
        const int expandedW = static_cast<int>(340 * scale);
        ASSERT_TRUE(tools3000::dialog::computeSafeRibbonHorizontalPlacement(
            dlgRect, scale, expandedW, "top-right", expandedPosX, maxAvail));

        EXPECT_LT(expandedPosX, initialPosX);
        EXPECT_LE(expandedPosX + expandedW, dlgRect.right - rightSafeOffset);
    }
}

#include "core/ipc/SearchPipeClient.h"

TEST(DialogClassificationTest, FiveArchitecturesAndThreeModes) {
    using tools3000::dialog::DialogArchitecture;
    using tools3000::dialog::DialogMode;
    using tools3000::dialog::DialogModeSignals;
    using tools3000::dialog::DialogStructureSignals;
    using tools3000::dialog::classifyDialogArchitecture;
    using tools3000::dialog::classifyDialogMode;

    // 1. MECE 5 类对话框架构分类
    {
        DialogStructureSignals modern{};
        modern.hasDefView = true;
        modern.hasDirectUI = true;
        modern.hasAddressBand = true;
        modern.hasOkButton = true;
        EXPECT_EQ(classifyDialogArchitecture(modern), DialogArchitecture::ModernIFileDialog);
    }
    {
        // OFN_EXPLORER: 含 SHELLDLL_DefView 但无 DirectUIHWND / Address Band
        DialogStructureSignals ofnExplorer{};
        ofnExplorer.hasDefView = true;
        ofnExplorer.hasDirectUI = false;
        ofnExplorer.hasAddressBand = false;
        ofnExplorer.hasFileNameCombo1148 = true;
        ofnExplorer.hasOkButton = true;
        EXPECT_EQ(classifyDialogArchitecture(ofnExplorer), DialogArchitecture::LegacyExplorer);
    }
    {
        // Classic OPENFILENAME: 仅 edt1 (1152) / cmb13 (1148)
        DialogStructureSignals classic{};
        classic.hasFileNameEdit1152 = true;
        classic.hasOkButton = true;
        EXPECT_EQ(classifyDialogArchitecture(classic), DialogArchitecture::ClassicOpenFileName);
    }
    {
        // BrowseForFolder: 树形控件 + OK + Cancel + 控件总数 <= 18
        DialogStructureSignals browse{};
        browse.hasTreeView = true;
        browse.hasOkButton = true;
        browse.hasCancelButton = true;
        browse.totalControls = 9;
        EXPECT_EQ(classifyDialogArchitecture(browse), DialogArchitecture::BrowseForFolder);
    }
    {
        // Unknown: 属性表 / 向导 / 进度弹窗一律安全排除
        DialogStructureSignals propSheet{};
        propSheet.hasDefView = true;
        propSheet.hasDirectUI = true;
        propSheet.hasOkButton = true;
        propSheet.hasApplyButton = true;
        EXPECT_EQ(classifyDialogArchitecture(propSheet), DialogArchitecture::Unknown);

        DialogStructureSignals wizard{};
        wizard.hasTreeView = true;
        wizard.hasOkButton = true;
        wizard.hasCancelButton = true;
        wizard.hasBackButton = true;
        wizard.totalControls = 8;
        EXPECT_EQ(classifyDialogArchitecture(wizard), DialogArchitecture::Unknown);
    }

    // 2. 3 种业务模式分类（含 PickFolder 结构指纹、8 语种词表与 SaveFile 保守安全边界）
    {
        // Modern PickFolder: DirectUI + DefView 且无 ComboBox 1136
        DialogModeSignals pick{};
        pick.architecture = DialogArchitecture::ModernIFileDialog;
        pick.hasDirectUI = true;
        pick.hasDefView = true;
        pick.hasFileTypeCombo1136 = false;
        pick.okButtonText = L"选择文件夹(&S)";
        EXPECT_EQ(classifyDialogMode(pick), DialogMode::PickFolder);
    }
    {
        // Modern OpenFile: 有 ComboBox 1136 + 打开按钮
        DialogModeSignals openDlg{};
        openDlg.architecture = DialogArchitecture::ModernIFileDialog;
        openDlg.hasDirectUI = true;
        openDlg.hasDefView = true;
        openDlg.hasFileTypeCombo1136 = true;
        openDlg.okButtonText = L"&Open";
        openDlg.systemOpenButtonText = L"&Open";
        openDlg.systemSaveButtonText = L"&Save";
        openDlg.dialogTitle = L"Open File";
        EXPECT_EQ(classifyDialogMode(openDlg), DialogMode::OpenFile);
    }
    {
        // Modern SaveFile: 另存为标题保护 + Save 按钮（8 语种）
        for (const wchar_t* saveBtn : {L"保存(&S)", L"儲存(&S)", L"&Save", L"保存", L"저장(&S)",
                                       L"Сохранить", L"Salvar", L"Guardar"}) {
            DialogModeSignals saveDlg{};
            saveDlg.architecture = DialogArchitecture::ModernIFileDialog;
            saveDlg.hasDirectUI = true;
            saveDlg.hasDefView = true;
            saveDlg.hasFileTypeCombo1136 = true;
            saveDlg.okButtonText = saveBtn;
            EXPECT_EQ(classifyDialogMode(saveDlg), DialogMode::SaveFile);
        }
    }
    {
        // 防御测试：即便系统按钮与 Open 同词，但标题为“另存为”也必须归类 SaveFile
        DialogModeSignals guarded{};
        guarded.architecture = DialogArchitecture::ModernIFileDialog;
        guarded.hasDirectUI = true;
        guarded.hasDefView = true;
        guarded.hasFileTypeCombo1136 = true;
        guarded.okButtonText = L"&Open";
        guarded.systemOpenButtonText = L"&Open";
        guarded.dialogTitle = L"另存为";
        EXPECT_EQ(classifyDialogMode(guarded), DialogMode::SaveFile);
    }
    {
        // 无法明确判断时：有预填文件名保守判 SaveFile，无预填判 Unknown（两者均严禁改写文件名）
        DialogModeSignals prefilledNeutral{};
        prefilledNeutral.architecture = DialogArchitecture::ClassicOpenFileName;
        prefilledNeutral.okButtonText = L"OK";
        prefilledNeutral.dialogTitle = L"Select Target";
        prefilledNeutral.fileNameEditHasInitialText = true;
        EXPECT_EQ(classifyDialogMode(prefilledNeutral), DialogMode::SaveFile);

        DialogModeSignals emptyNeutral = prefilledNeutral;
        emptyNeutral.fileNameEditHasInitialText = false;
        EXPECT_EQ(classifyDialogMode(emptyNeutral), DialogMode::Unknown);
    }

    // 3. 真实 Win32 层级验证：OFN_EXPLORER (LegacyExplorer) 与 ComboBoxEx32 -> ComboBox -> Edit 穿透
    auto ensureClassRegistered = [](const wchar_t* className) {
        WNDCLASSEXW wc{sizeof(WNDCLASSEXW)};
        if (!GetClassInfoExW(GetModuleHandleW(nullptr), className, &wc)) {
            wc.lpfnWndProc = DefWindowProcW;
            wc.hInstance = GetModuleHandleW(nullptr);
            wc.lpszClassName = className;
            RegisterClassExW(&wc);
        }
    };
    ensureClassRegistered(L"SHELLDLL_DefView");
    ensureClassRegistered(L"ComboBoxEx32");

    HWND legacyDlg = CreateWindowExW(0, L"#32770", L"打开文件", WS_POPUP, 0, 0, 500, 360,
                                     nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(legacyDlg, nullptr);
    HWND defView = CreateWindowExW(0, L"SHELLDLL_DefView", L"", WS_CHILD | WS_VISIBLE, 0, 20, 480, 240,
                                   legacyDlg, reinterpret_cast<HMENU>(static_cast<INT_PTR>(100)),
                                   GetModuleHandleW(nullptr), nullptr);
    HWND comboEx = CreateWindowExW(0, L"ComboBoxEx32", L"", WS_CHILD | WS_VISIBLE, 10, 280, 320, 24,
                                   legacyDlg, reinterpret_cast<HMENU>(static_cast<INT_PTR>(1148)),
                                   GetModuleHandleW(nullptr), nullptr);
    HWND innerCombo = CreateWindowExW(0, L"COMBOBOX", L"", WS_CHILD | WS_VISIBLE | CBS_DROPDOWN, 0, 0, 320, 24,
                                      comboEx, reinterpret_cast<HMENU>(static_cast<INT_PTR>(1000)),
                                      GetModuleHandleW(nullptr), nullptr);
    HWND nestedEdit = CreateWindowExW(0, L"EDIT", L"legacy.txt", WS_CHILD | WS_VISIBLE, 0, 0, 300, 20,
                                      innerCombo, reinterpret_cast<HMENU>(static_cast<INT_PTR>(1001)),
                                      GetModuleHandleW(nullptr), nullptr);
    HWND okBtn = CreateWindowExW(0, L"BUTTON", L"打开(&O)", WS_CHILD | WS_VISIBLE, 360, 280, 75, 24,
                                 legacyDlg, reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDOK)),
                                 GetModuleHandleW(nullptr), nullptr);
    EXPECT_NE(defView, nullptr);
    EXPECT_NE(nestedEdit, nullptr);
    EXPECT_NE(okBtn, nullptr);

    EXPECT_EQ(tools3000::dialog::DialogNavigator::detectDialogArchitecture(legacyDlg, true),
              DialogArchitecture::LegacyExplorer);
    EXPECT_EQ(tools3000::dialog::DialogNavigator::detectDialogType(legacyDlg),
              tools3000::dialog::DialogType::Legacy);
    EXPECT_EQ(tools3000::dialog::DialogNavigator::detectDialogMode(legacyDlg, true),
              DialogMode::OpenFile);
    HWND resolvedEdit = tools3000::dialog::DialogNavigator::findPathEditControl(legacyDlg);
    EXPECT_NE(resolvedEdit, nullptr);
    // 确认穿透拿到的是位于 ComboBoxEx32 -> ComboBox 内部的真实 Edit
    wchar_t resolvedCls[32]{};
    GetClassNameW(resolvedEdit, resolvedCls, static_cast<int>(std::size(resolvedCls)));
    EXPECT_STREQ(resolvedCls, L"Edit");

    DestroyWindow(legacyDlg);
}

TEST(DialogInlineSearchSafetyTest, SaveAsAndUnknownNeverOverwriteOrCommit) {
    using tools3000::dialog::DialogMode;
    using tools3000::dialog::SearchActionKind;
    using tools3000::dialog::decideInlineSearchAction;

    // 1. SaveFile 选中文件：无论 Enter / Shift+Enter / Ctrl+Enter，100% 强制降级为仅跳父目录！
    for (bool ctrl : {false, true}) {
        for (bool shift : {false, true}) {
            const auto d = decideInlineSearchAction(DialogMode::SaveFile, /*isDir=*/false, ctrl, shift);
            EXPECT_EQ(d.kind, SearchActionKind::NavigateFolderOnly);
            EXPECT_TRUE(d.useParentDirectory);
        }
    }

    // 2. PickFolder 与 Unknown 选中文件：同样 100% 强制降级为仅跳父目录！
    for (DialogMode safeMode : {DialogMode::PickFolder, DialogMode::Unknown}) {
        const auto d = decideInlineSearchAction(safeMode, /*isDir=*/false, false, true);
        EXPECT_EQ(d.kind, SearchActionKind::NavigateFolderOnly);
        EXPECT_TRUE(d.useParentDirectory);
    }

    // 3. OpenFile 选中文件：Enter 仅填入文件名不提交；Shift+Enter 填入并确认打开；Ctrl+Enter 仅跳父目录
    {
        const auto enterFile = decideInlineSearchAction(DialogMode::OpenFile, false, false, false);
        EXPECT_EQ(enterFile.kind, SearchActionKind::NavigateAndFillFileName);
        EXPECT_TRUE(enterFile.useParentDirectory);

        const auto shiftEnterFile = decideInlineSearchAction(DialogMode::OpenFile, false, false, true);
        EXPECT_EQ(shiftEnterFile.kind, SearchActionKind::NavigateFillAndConfirmOpen);
        EXPECT_TRUE(shiftEnterFile.useParentDirectory);

        const auto ctrlEnterFile = decideInlineSearchAction(DialogMode::OpenFile, false, true, false);
        EXPECT_EQ(ctrlEnterFile.kind, SearchActionKind::NavigateFolderOnly);
        EXPECT_TRUE(ctrlEnterFile.useParentDirectory);
    }

    // 4. 任意模式选中目录：永远只跳目录本身
    for (DialogMode m : {DialogMode::OpenFile, DialogMode::SaveFile, DialogMode::PickFolder, DialogMode::Unknown}) {
        const auto d = decideInlineSearchAction(m, /*isDir=*/true, false, true);
        EXPECT_EQ(d.kind, SearchActionKind::NavigateFolderOnly);
        EXPECT_FALSE(d.useParentDirectory);
    }
}

TEST(DialogEventAndLayoutPolicyTest, DpiUnawareMixedMonitorAndBottomDockPlacement) {
    // 1. DPI-Unaware 老程序在高分屏下使用 max(windowScale, monitorScale) 防止胶囊过小
    EXPECT_FLOAT_EQ(tools3000::dialog::computeEffectiveDialogDpiScale(1.0f, 1.5f), 1.5f);
    EXPECT_FLOAT_EQ(tools3000::dialog::computeEffectiveDialogDpiScale(1.0f, 2.0f), 2.0f);
    EXPECT_FLOAT_EQ(tools3000::dialog::computeEffectiveDialogDpiScale(1.75f, 1.25f), 1.75f);

    // 2. 底部停靠模式基于 DWM 可见边框计算，空间充裕时置于下缘外侧，贴近任务栏底边时自动内收不溢出
    const RECT frameRect{100, 120, 700, 560};
    const RECT normalWork{0, 0, 1920, 1040};
    int posX = 0;
    int posY = 0;
    int maxAvail = 0;
    EXPECT_TRUE(tools3000::dialog::computeSafeRibbonPlacement(
        frameRect, normalWork, 1.5f, 360, 38, "bottom-right", posX, posY, maxAvail));
    EXPECT_GT(posY, frameRect.bottom);
    EXPECT_LE(posY + 38, normalWork.bottom);
    EXPECT_GT(maxAvail, 500);  // 底部停靠不扣标题栏 257px 按钮死区

    // 当对话框底边紧贴屏幕工作区下缘时，自动内收至工作区内
    const RECT tightWork{0, 0, 1920, 565};
    EXPECT_TRUE(tools3000::dialog::computeSafeRibbonPlacement(
        frameRect, tightWork, 1.0f, 320, 25, "bottom-center", posX, posY, maxAvail));
    EXPECT_LE(posY + 25, tightWork.bottom);
    EXPECT_GE(posY, tightWork.top);
}

TEST(DialogInlineSearchPipePolicyTest, QueryBuilderAndDemandStartGuard) {
    using tools3000::core::ipc::SearchPipeClient;
    using tools3000::core::ipc::SearchPipeStatus;

    // 1. folder: 过滤语法自动拼接与幂等去重
    EXPECT_EQ(SearchPipeClient::buildEffectiveQuery("   ", true), "");
    EXPECT_EQ(SearchPipeClient::buildEffectiveQuery("Tools3000", false), "Tools3000");
    EXPECT_EQ(SearchPipeClient::buildEffectiveQuery("Tools3000", true), "folder: Tools3000");
    EXPECT_EQ(SearchPipeClient::buildEffectiveQuery("folder: Tools3000", true), "folder: Tools3000");
    EXPECT_EQ(SearchPipeClient::buildEffectiveQuery("dir:docs", true), "dir:docs");
    EXPECT_EQ(SearchPipeClient::buildEffectiveQuery("file:readme.md", true), "file:readme.md");

    // 2. DEMAND_START 硬守卫：空白输入、非显式打字、autoStart=false 一律禁止拉起搜索服务
    EXPECT_FALSE(SearchPipeClient::shouldAllowAutoStart("", true, true));
    EXPECT_FALSE(SearchPipeClient::shouldAllowAutoStart("   \t ", true, true));
    EXPECT_FALSE(SearchPipeClient::shouldAllowAutoStart("abc", false, true));
    EXPECT_FALSE(SearchPipeClient::shouldAllowAutoStart("abc", true, false));
    EXPECT_TRUE(SearchPipeClient::shouldAllowAutoStart("abc", true, true));

    // 3. autoStart=false 零副作用调用验证：服务未运行时绝不触发拉起且毫秒级返回
    const bool runningBefore = SearchPipeClient::instance().isServiceRunningNow(1);
    const auto resp = SearchPipeClient::instance().queryFiles(
        "tools3000_unit_probe", 999, 5, true, {}, /*autoStart=*/false, 150);
    if (!runningBefore) {
        EXPECT_EQ(resp.status, SearchPipeStatus::ServiceNotRunning);
        EXPECT_FALSE(SearchPipeClient::instance().isWarmupInFlight());
    }
}

TEST(PathMemoryManagerTest, InlineSearchAndBottomPositionPersistence) {
    auto& mgr = tools3000::dialog::PathMemoryManager::instance();
    const bool prevInline = mgr.isInlineSearchEnabled();
    const std::string prevPos = mgr.getRibbonPosition();

    mgr.setInlineSearchEnabled(false);
    EXPECT_FALSE(mgr.isInlineSearchEnabled());
    mgr.setInlineSearchEnabled(true);
    EXPECT_TRUE(mgr.isInlineSearchEnabled());

    mgr.setRibbonPosition("bottom-right");
    EXPECT_EQ(mgr.getRibbonPosition(), "bottom-right");
    mgr.setRibbonPosition("bottom-center");
    EXPECT_EQ(mgr.getRibbonPosition(), "bottom-center");
    mgr.setRibbonPosition("invalid-position");
    EXPECT_EQ(mgr.getRibbonPosition(), "top-right");

    mgr.setInlineSearchEnabled(prevInline);
    mgr.setRibbonPosition(prevPos);
}

TEST(DialogNavigatorTest, AllowsSelfProcessFileDialogWhenEnabled) {
    auto ensureClassRegistered = [](const wchar_t* className) {
        WNDCLASSEXW wc = {sizeof(WNDCLASSEXW)};
        if (!GetClassInfoExW(GetModuleHandle(nullptr), className, &wc)) {
            wc.lpfnWndProc = DefWindowProcW;
            wc.hInstance = GetModuleHandle(nullptr);
            wc.lpszClassName = className;
            RegisterClassExW(&wc);
        }
    };
    ensureClassRegistered(L"SHELLDLL_DefView");
    ensureClassRegistered(L"Address Band Root");

    HWND selfFileDlg = CreateWindowExW(
        0, L"#32770", L"打开", WS_POPUP, 0, 0, 640, 460,
        nullptr, nullptr, GetModuleHandle(nullptr), nullptr);
    ASSERT_NE(selfFileDlg, nullptr);
    HWND defView = CreateWindowExW(
        0, L"SHELLDLL_DefView", L"", WS_CHILD, 0, 40, 620, 340,
        selfFileDlg, reinterpret_cast<HMENU>(static_cast<INT_PTR>(100)), GetModuleHandle(nullptr), nullptr);
    HWND addrBand = CreateWindowExW(
        0, L"Address Band Root", L"", WS_CHILD, 0, 0, 620, 32,
        selfFileDlg, reinterpret_cast<HMENU>(static_cast<INT_PTR>(41477)), GetModuleHandle(nullptr), nullptr);
    HWND okBtn = CreateWindowExW(
        0, L"BUTTON", L"打开(&O)", WS_CHILD, 460, 400, 80, 28,
        selfFileDlg, reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDOK)), GetModuleHandle(nullptr), nullptr);
    ASSERT_NE(defView, nullptr);
    ASSERT_NE(addrBand, nullptr);
    ASSERT_NE(okBtn, nullptr);

    // 默认 allowSelfProcess=false 时过滤当前进程；允许同进程时必须精确识别 Tools3000 自身弹出的 #32770 文件对话框
    EXPECT_FALSE(tools3000::dialog::DialogNavigator::isFileDialog(selfFileDlg, false));
    const auto rejected = tools3000::dialog::DialogNavigator::inspectDialog(selfFileDlg, false);
    EXPECT_EQ(rejected.architecture, tools3000::dialog::DialogArchitecture::Unknown);

    EXPECT_TRUE(tools3000::dialog::DialogNavigator::isFileDialog(selfFileDlg, true));
    const auto accepted = tools3000::dialog::DialogNavigator::inspectDialog(selfFileDlg, true);
    EXPECT_EQ(accepted.architecture, tools3000::dialog::DialogArchitecture::ModernIFileDialog);

    DestroyWindow(selfFileDlg);
}

TEST(DialogQuickJumpAndCompatibilityTest, SanitizesConfigurableHotkeysAndSupportsDisable) {
    using tools3000::dialog::PathMemoryManager;
    // 允许空字符串表示禁用该快捷键，绝不强行写回默认值
    EXPECT_EQ(PathMemoryManager::sanitizeHotkeyString("", "Ctrl+G"), "");
    EXPECT_EQ(PathMemoryManager::sanitizeHotkeyString("   ", "Ctrl+G"), "");
    // 合法组合键规范化输出
    EXPECT_EQ(PathMemoryManager::sanitizeHotkeyString("ctrl+g", "Ctrl+Shift+G"), "Ctrl+G");
    EXPECT_EQ(PathMemoryManager::sanitizeHotkeyString("Ctrl+Shift+G", "Ctrl+G"), "Ctrl+Shift+G");
    EXPECT_EQ(PathMemoryManager::sanitizeHotkeyString("Alt+F2", "Ctrl+G"), "Alt+F2");
    // 不安全裸字母回退至 fallback，杜绝打字劫持
    EXPECT_EQ(PathMemoryManager::sanitizeHotkeyString("G", "Ctrl+G"), "Ctrl+G");
    EXPECT_EQ(PathMemoryManager::sanitizeHotkeyString("not-a-key", "Ctrl+Shift+G"), "Ctrl+Shift+G");
}

TEST(DialogQuickJumpAndCompatibilityTest, ClassifiesFileManagersAndExtractsCleanPaths) {
    using tools3000::dialog::FileManagerKind;
    using tools3000::dialog::classifyFileManagerWindow;
    using tools3000::dialog::extractDirectoryFromFileManagerText;

    EXPECT_EQ(classifyFileManagerWindow(L"CabinetWClass", L"explorer.exe"), FileManagerKind::WindowsExplorer);
    EXPECT_EQ(classifyFileManagerWindow(L"TTOTAL_CMD", L"TOTALCMD64.EXE"), FileManagerKind::TotalCommander);
    EXPECT_EQ(classifyFileManagerWindow(L"dopus.lister", L"dopus.exe"), FileManagerKind::DirectoryOpus);
    EXPECT_EQ(classifyFileManagerWindow(L"ThunderRT6FormDC", L"XYplorer.exe"), FileManagerKind::Xyplorer);
    EXPECT_EQ(classifyFileManagerWindow(L"ATL:00001", L"Q-Dir_x64.exe"), FileManagerKind::QDir);
    EXPECT_EQ(classifyFileManagerWindow(L"WinUIDesktopWin32WindowClass", L"Files.exe"), FileManagerKind::ModernThirdParty);
    EXPECT_EQ(classifyFileManagerWindow(L"WinUIDesktopWin32WindowClass", L"Files-Dev.exe"), FileManagerKind::ModernThirdParty);
    EXPECT_EQ(classifyFileManagerWindow(L"WindowClass", L"rustyfiles.exe"), FileManagerKind::ModernThirdParty);
    EXPECT_EQ(classifyFileManagerWindow(L"ArkeWindow", L"Arke.exe"), FileManagerKind::Arke);
    EXPECT_EQ(classifyFileManagerWindow(L"WindowClass", L"Arke.exe"), FileManagerKind::Arke);
    EXPECT_EQ(classifyFileManagerWindow(L"ArkeWindow.Popup", L"Arke.exe"), FileManagerKind::None);
    EXPECT_EQ(classifyFileManagerWindow(L"Explorer++", L"Explorer++.exe"), FileManagerKind::ModernThirdParty);
    EXPECT_EQ(classifyFileManagerWindow(L"FPilotWindow", L"FPilot.exe"), FileManagerKind::ModernThirdParty);
    EXPECT_EQ(classifyFileManagerWindow(L"HwndWrapper", L"OneCommander.exe"), FileManagerKind::OneCommander);
    EXPECT_EQ(classifyFileManagerWindow(L"HwndWrapper", L"OneCommanderV3.exe"), FileManagerKind::OneCommander);
    EXPECT_EQ(classifyFileManagerWindow(L"Chrome_WidgetWin_1", L"chrome.exe"), FileManagerKind::None);

    // Total Commander TPathPanel 经典尾部 \*.* 与 > 剥离
    EXPECT_EQ(extractDirectoryFromFileManagerText(FileManagerKind::TotalCommander, L"D:\\Projects\\Demo\\*.*"),
              L"D:\\Projects\\Demo");
    EXPECT_EQ(extractDirectoryFromFileManagerText(FileManagerKind::TotalCommander, L"C:\\Users\\Demo\\>"),
              L"C:\\Users\\Demo");
    // XYplorer / Directory Opus 标题与装饰前缀清洗 + UNC 支持 + 零宽方向符剥离
    EXPECT_EQ(extractDirectoryFromFileManagerText(FileManagerKind::Xyplorer, L"\x202A" L"E:/Work/2026 - XYplorer"),
              L"E:\\Work\\2026");
    EXPECT_EQ(extractDirectoryFromFileManagerText(FileManagerKind::DirectoryOpus, L"Address: \\\\nas01\\share\\docs\\"),
              L"\\\\nas01\\share\\docs");
    // 根盘符保留反斜杠
    EXPECT_EQ(extractDirectoryFromFileManagerText(FileManagerKind::WindowsExplorer, L"C:\\"), L"C:\\");
}

TEST(DialogQuickJumpAndCompatibilityTest, ClassifiesNonStandardDialogsSafelyWithoutBlackBoxFalsePositives) {
    using tools3000::dialog::NonStandardDialogKind;
    using tools3000::dialog::classifyNonStandardDialogCandidate;

    // 精准放行 Qt 模态文件框与 JetBrains IDE 对话框
    EXPECT_EQ(classifyNonStandardDialogCandidate(L"Qt6QWindowIcon", L"obs64.exe", true),
              NonStandardDialogKind::QtFileDialog);
    EXPECT_EQ(classifyNonStandardDialogCandidate(L"Qt5QWindowIcon", L"qbittorrent.exe", true),
              NonStandardDialogKind::QtFileDialog);
    EXPECT_EQ(classifyNonStandardDialogCandidate(L"SunAwtDialog", L"idea64.exe", true),
              NonStandardDialogKind::JetBrainsFileDialog);
    EXPECT_EQ(classifyNonStandardDialogCandidate(L"SunAwtDialog", L"pycharm64.exe", false),
              NonStandardDialogKind::JetBrainsFileDialog);

    // 严禁误认标准 #32770（由标准引擎处理）、顶层无 owner 的 Qt 主窗、或纯 GPU 黑盒如 Blender/游戏
    EXPECT_EQ(classifyNonStandardDialogCandidate(L"#32770", L"chrome.exe", true),
              NonStandardDialogKind::None);
    EXPECT_EQ(classifyNonStandardDialogCandidate(L"Qt6QWindowIcon", L"obs64.exe", false),
              NonStandardDialogKind::None);
    EXPECT_EQ(classifyNonStandardDialogCandidate(L"GHOST_WindowClass", L"blender.exe", true),
              NonStandardDialogKind::None);
    EXPECT_EQ(classifyNonStandardDialogCandidate(L"Chrome_WidgetWin_1", L"chrome.exe", true),
              NonStandardDialogKind::None);
}

TEST(DialogQuickJumpAndCompatibilityTest, NonStandardQtWpsRejectsSearchBoxAndPrefersAddressOrFileName) {
    using tools3000::dialog::NonStandardDialogKind;
    using tools3000::dialog::NonStandardEditCandidate;
    using tools3000::dialog::NonStandardEditRole;
    using tools3000::dialog::isLikelySearchOrFilterEdit;
    using tools3000::dialog::isWpsOfficeProcessName;
    using tools3000::dialog::selectBestNonStandardEditCandidate;

    // 1. WPS 进程名识别（大小写无关）
    EXPECT_TRUE(isWpsOfficeProcessName(L"wps.exe"));
    EXPECT_TRUE(isWpsOfficeProcessName(L"ET.EXE"));
    EXPECT_TRUE(isWpsOfficeProcessName(L"wpp.exe"));
    EXPECT_TRUE(isWpsOfficeProcessName(L"wpspdf.exe"));
    EXPECT_FALSE(isWpsOfficeProcessName(L"explorer.exe"));
    EXPECT_FALSE(isWpsOfficeProcessName(L"notepad.exe"));

    // 2. 多语种搜索框硬排除：即使名称里包含「文件」(如「搜索文件」/「Search files」)也必须 100% 淘汰
    {
        NonStandardEditCandidate zhSearch{};
        zhSearch.index = 0;
        zhSearch.name = L"搜索文件";
        zhSearch.helpText = L"在当前文件夹中搜索";
        zhSearch.relCenterX = 0.84f;
        zhSearch.relCenterY = 0.14f;
        zhSearch.relWidth = 0.24f;
        EXPECT_TRUE(isLikelySearchOrFilterEdit(zhSearch));

        NonStandardEditCandidate enSearch{};
        enSearch.index = 0;
        enSearch.name = L"Search files";
        EXPECT_TRUE(isLikelySearchOrFilterEdit(enSearch));

        NonStandardEditCandidate unlabeledTopRightSearch{};
        unlabeledTopRightSearch.index = 0;
        unlabeledTopRightSearch.relCenterX = 0.82f;
        unlabeledTopRightSearch.relCenterY = 0.14f;
        unlabeledTopRightSearch.relWidth = 0.26f;
        EXPECT_TRUE(isLikelySearchOrFilterEdit(unlabeledTopRightSearch));
    }

    // 3. 精准复现 Issue #66：WPS 另存为顶部排在索引 0 的「搜索文件」框 + 底部无名文件名框（预填文档名）
    {
        std::vector<NonStandardEditCandidate> cands;
        NonStandardEditCandidate searchBox{};
        searchBox.index = 0;
        searchBox.name = L"搜索文件";
        searchBox.helpText = L"输入关键字搜索文件";
        searchBox.relCenterX = 0.84f;
        searchBox.relCenterY = 0.13f;
        searchBox.relWidth = 0.24f;
        cands.push_back(searchBox);

        NonStandardEditCandidate fileNameBox{};
        fileNameBox.index = 1;
        fileNameBox.name = L"";
        fileNameBox.currentValue = L"2026年度总结.docx";
        fileNameBox.relCenterX = 0.44f;
        fileNameBox.relCenterY = 0.86f;
        fileNameBox.relWidth = 0.56f;
        cands.push_back(fileNameBox);

        const auto sel = selectBestNonStandardEditCandidate(NonStandardDialogKind::QtFileDialog, cands);
        EXPECT_EQ(sel.index, 1);
        EXPECT_EQ(sel.role, NonStandardEditRole::FileNameEdit);
    }

    // 4. WPS / Qt 同时具备右上角搜索框 + 顶部路径地址栏 + 底部文件名框：必须优先走顶部地址栏（零触碰文件名）
    {
        std::vector<NonStandardEditCandidate> cands;
        NonStandardEditCandidate searchBox{};
        searchBox.index = 0;
        searchBox.relCenterX = 0.84f;
        searchBox.relCenterY = 0.12f;
        searchBox.relWidth = 0.25f;
        cands.push_back(searchBox);

        NonStandardEditCandidate addrBox{};
        addrBox.index = 1;
        addrBox.name = L"路径";
        addrBox.currentValue = L"C:\\Users\\Demo\\Documents";
        addrBox.relCenterX = 0.40f;
        addrBox.relCenterY = 0.12f;
        addrBox.relWidth = 0.50f;
        cands.push_back(addrBox);

        NonStandardEditCandidate fileNameBox{};
        fileNameBox.index = 2;
        fileNameBox.name = L"文件名(N):";
        fileNameBox.currentValue = L"合同草稿.docx";
        fileNameBox.relCenterX = 0.46f;
        fileNameBox.relCenterY = 0.88f;
        fileNameBox.relWidth = 0.54f;
        cands.push_back(fileNameBox);

        const auto sel = selectBestNonStandardEditCandidate(NonStandardDialogKind::QtFileDialog, cands);
        EXPECT_EQ(sel.index, 1);
        EXPECT_EQ(sel.role, NonStandardEditRole::AddressBar);
    }

    // 5. 仅含搜索框的非文件窗口：宁拒勿误，返回 index=-1 绝不往搜索框灌入路径
    {
        std::vector<NonStandardEditCandidate> onlySearch;
        NonStandardEditCandidate s{};
        s.index = 0;
        s.name = L"搜索文件";
        s.relCenterX = 0.80f;
        s.relCenterY = 0.14f;
        s.relWidth = 0.28f;
        onlySearch.push_back(s);

        const auto sel = selectBestNonStandardEditCandidate(NonStandardDialogKind::QtFileDialog, onlySearch);
        EXPECT_EQ(sel.index, -1);
        EXPECT_EQ(sel.role, NonStandardEditRole::None);
    }

    // 6. JetBrains Open/Save 对话框：优先命中顶部路径框并避开过滤框
    {
        std::vector<NonStandardEditCandidate> jbCands;
        NonStandardEditCandidate filterBox{};
        filterBox.index = 0;
        filterBox.name = L"Filter";
        filterBox.relCenterX = 0.50f;
        filterBox.relCenterY = 0.90f;
        filterBox.relWidth = 0.40f;
        jbCands.push_back(filterBox);

        NonStandardEditCandidate pathBox{};
        pathBox.index = 1;
        pathBox.currentValue = L"D:\\Workspace\\Tools3000";
        pathBox.relCenterX = 0.50f;
        pathBox.relCenterY = 0.12f;
        pathBox.relWidth = 0.80f;
        jbCands.push_back(pathBox);

        const auto sel = selectBestNonStandardEditCandidate(NonStandardDialogKind::JetBrainsFileDialog, jbCands);
        EXPECT_EQ(sel.index, 1);
        EXPECT_EQ(sel.role, NonStandardEditRole::AddressBar);
    }
}

TEST(DialogZeroSendInputContractTest, ModernFallbackGuardBreadcrumbBlankAndQuickJumpDowngrade) {
    using tools3000::dialog::DialogArchitecture;
    using tools3000::dialog::DialogMode;
    using tools3000::dialog::canUseModernFileNameBoxFallback;
    using tools3000::dialog::computeBreadcrumbBlankClickX;
    using tools3000::dialog::resolveQuickJumpDirectoryCandidate;

    // 1. 现代对话框零 SendInput 文件名框回退仅允许 OpenFile / SaveFile，严禁 PickFolder / Unknown / 向导
    EXPECT_TRUE(canUseModernFileNameBoxFallback(DialogArchitecture::ModernIFileDialog, DialogMode::OpenFile, false));
    EXPECT_TRUE(canUseModernFileNameBoxFallback(DialogArchitecture::ModernIFileDialog, DialogMode::SaveFile, false));
    EXPECT_FALSE(canUseModernFileNameBoxFallback(DialogArchitecture::ModernIFileDialog, DialogMode::PickFolder, false));
    EXPECT_FALSE(canUseModernFileNameBoxFallback(DialogArchitecture::ModernIFileDialog, DialogMode::Unknown, false));
    EXPECT_FALSE(canUseModernFileNameBoxFallback(DialogArchitecture::ModernIFileDialog, DialogMode::OpenFile, true));
    EXPECT_FALSE(canUseModernFileNameBoxFallback(DialogArchitecture::BrowseForFolder, DialogMode::PickFolder, false));

    // 2. 面包屑右侧空白坐标计算：常规与 200% DPI 下精准落于最右按钮与右边界中点；撑满则返回 -1
    EXPECT_EQ(computeBreadcrumbBlankClickX(100, 500, 320, 8), 310);   // screen 410 -> client 310
    EXPECT_EQ(computeBreadcrumbBlankClickX(200, 1000, 760, 8), 680);  // 200% DPI: screen 880 -> client 680
    EXPECT_EQ(computeBreadcrumbBlankClickX(100, 500, 496, 8), -1);    // 剩余 4px < 8px，改走边缘/前导图标兜底
    EXPECT_EQ(computeBreadcrumbBlankClickX(100, 110, 100, 8), -1);    // 极窄工具栏安全拒绝

    // 3. 快速跳转候选路径：普通文件/压缩包（如资源管理器浏览 .zip）自动降级到父目录
    EXPECT_EQ(resolveQuickJumpDirectoryCandidate(L"D:\\Felix\\Downloads", true, false), L"D:\\Felix\\Downloads");
    EXPECT_EQ(resolveQuickJumpDirectoryCandidate(L"D:\\Felix\\Downloads\\archive.zip", false, true),
              L"D:\\Felix\\Downloads");
    EXPECT_EQ(resolveQuickJumpDirectoryCandidate(L"D:\\archive.zip", false, true), L"D:\\");
    EXPECT_TRUE(resolveQuickJumpDirectoryCandidate(L"D:\\nonexistent.zip", false, false).empty());
}

TEST(DialogZeroSendInputContractTest, InspectDialogPrefersBreadcrumbParentToolbarOverSiblingRefreshToolbar) {
    using tools3000::dialog::DialogNavigator;

    const HINSTANCE hInst = GetModuleHandleW(nullptr);
    auto ensureClass = [hInst](const wchar_t* clsName) {
        WNDCLASSW wc{};
        if (!GetClassInfoW(hInst, clsName, &wc)) {
            wc.lpfnWndProc = DefWindowProcW;
            wc.hInstance = hInst;
            wc.lpszClassName = clsName;
            RegisterClassW(&wc);
        }
    };
    ensureClass(L"Address Band Root");
    ensureClass(L"Breadcrumb Parent");
    ensureClass(L"ToolbarWindow32");

    HWND dlg = CreateWindowExW(0, L"#32770", L"Open", WS_OVERLAPPEDWINDOW,
                               0, 0, 800, 600, nullptr, nullptr, hInst, nullptr);
    ASSERT_NE(dlg, nullptr);
    HWND addressBand = CreateWindowExW(0, L"Address Band Root", L"", WS_CHILD | WS_VISIBLE,
                                       10, 10, 500, 32, dlg, nullptr, hInst, nullptr);
    ASSERT_NE(addressBand, nullptr);
    HWND breadcrumbParent = CreateWindowExW(0, L"Breadcrumb Parent", L"", WS_CHILD | WS_VISIBLE,
                                            0, 0, 440, 32, addressBand, nullptr, hInst, nullptr);
    ASSERT_NE(breadcrumbParent, nullptr);
    HWND breadcrumbTb = CreateWindowExW(0, L"ToolbarWindow32", L"Address: C:\\Windows", WS_CHILD | WS_VISIBLE,
                                        0, 0, 440, 32, breadcrumbParent, nullptr, hInst, nullptr);
    ASSERT_NE(breadcrumbTb, nullptr);
    // 同级右侧“历史下拉/刷新”小工具栏后创建，绝不能覆盖已锁定的面包屑工具栏句柄
    HWND refreshTb = CreateWindowExW(0, L"ToolbarWindow32", L"", WS_CHILD | WS_VISIBLE,
                                     444, 0, 48, 32, addressBand, nullptr, hInst, nullptr);
    ASSERT_NE(refreshTb, nullptr);

    // WS_VISIBLE 父窗未 ShowWindow 时 IsWindowVisible 为 FALSE，但 Breadcrumb Parent 优先级判定应恒定优先
    const auto snap = DialogNavigator::inspectDialog(dlg, true);
    EXPECT_EQ(snap.breadcrumbParentHwnd, breadcrumbParent);
    EXPECT_EQ(snap.addressToolbarHwnd, breadcrumbTb);
    EXPECT_NE(snap.addressToolbarHwnd, refreshTb);

    DestroyWindow(dlg);
}

TEST(DialogZeroSendInputContractTest, DialogNavigatorSourceContainsZeroGlobalSendInputCalls) {
    // 防回退铁律守卫（Issue #50）：确保 DialogNavigator.cpp 非注释代码行永不再引入 OS 级全局 SendInput 组合键注入
    const std::filesystem::path srcPath = std::filesystem::path(__FILE__).parent_path().parent_path().parent_path() /
                                          "src" / "dialog" / "DialogNavigator.cpp";
    ASSERT_TRUE(std::filesystem::exists(srcPath)) << "DialogNavigator.cpp not found at " << srcPath.string();
    std::ifstream ifs(srcPath);
    ASSERT_TRUE(ifs.is_open());

    std::string line;
    int lineNo = 0;
    while (std::getline(ifs, line)) {
        ++lineNo;
        const size_t commentPos = line.find("//");
        const std::string codePart = (commentPos == std::string::npos) ? line : line.substr(0, commentPos);
        EXPECT_EQ(codePart.find("SendInput("), std::string::npos)
            << "Forbidden global SendInput() detected in DialogNavigator.cpp:" << lineNo;
    }
}

TEST(DialogAutoSwitchStateMachineTest, StrictSandwichAndInterruptionProtection) {
    using tools3000::dialog::AutoSwitchStateMachine;
    using tools3000::dialog::ForegroundWindowRole;

    AutoSwitchStateMachine sm;
    const HWND dlg = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x1001));
    const HWND explorer1 = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x2001));
    const HWND explorer2 = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x2002));
    const HWND wechat = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x3001));
    const HWND chromeOwner = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x4001));
    const HWND ribbon = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x5001));

    // 1. 严格三明治：对话框 D -> 资源管理器 M -> 返回对话框 D 精准触发一次，且消费后不重复触发
    EXPECT_FALSE(sm.onForegroundChanged(dlg, ForegroundWindowRole::TrackedDialog, 1000).shouldSync);
    EXPECT_FALSE(sm.onForegroundChanged(explorer1, ForegroundWindowRole::SupportedFileManager, 1500).shouldSync);
    // 切换多个资源管理器窗口时，以最后浏览的资源管理器为准
    EXPECT_FALSE(sm.onForegroundChanged(explorer2, ForegroundWindowRole::SupportedFileManager, 2000).shouldSync);
    // 点击自身浮层不破坏三明治态
    EXPECT_FALSE(sm.onForegroundChanged(ribbon, ForegroundWindowRole::OwnOverlay, 2100).shouldSync);
    const auto d1 = sm.onForegroundChanged(dlg, ForegroundWindowRole::TrackedDialog, 2500);
    EXPECT_TRUE(d1.shouldSync);
    EXPECT_EQ(d1.targetDialog, dlg);
    EXPECT_EQ(d1.sourceFileManager, explorer2);
    // 再次聚焦同一对话框绝不重复同步
    EXPECT_FALSE(sm.onForegroundChanged(dlg, ForegroundWindowRole::TrackedDialog, 2600).shouldSync);

    // 2. 途中切换至其他非文件管理器窗口（如微信），三明治态立即清空，返回对话框绝不误跳
    EXPECT_FALSE(sm.onForegroundChanged(explorer1, ForegroundWindowRole::SupportedFileManager, 3000).shouldSync);
    EXPECT_FALSE(sm.onForegroundChanged(wechat, ForegroundWindowRole::Other, 3500).shouldSync);
    EXPECT_FALSE(sm.onForegroundChanged(dlg, ForegroundWindowRole::TrackedDialog, 3800).shouldSync);

    // 3. 点击模态宿主窗口任务栏图标触发的 250ms 内重定向宽容：平滑保留自动同步
    EXPECT_FALSE(sm.onForegroundChanged(explorer1, ForegroundWindowRole::SupportedFileManager, 5000).shouldSync);
    EXPECT_FALSE(sm.onForegroundChanged(chromeOwner, ForegroundWindowRole::Other, 5500, true).shouldSync);
    const auto d2 = sm.onForegroundChanged(dlg, ForegroundWindowRole::TrackedDialog, 5600);
    EXPECT_TRUE(d2.shouldSync);
    EXPECT_EQ(d2.sourceFileManager, explorer1);

    // 4. 宿主窗口停留超过 250ms 宽容窗则自动作废
    EXPECT_FALSE(sm.onForegroundChanged(explorer1, ForegroundWindowRole::SupportedFileManager, 7000).shouldSync);
    EXPECT_FALSE(sm.onForegroundChanged(chromeOwner, ForegroundWindowRole::Other, 7500, true).shouldSync);
    EXPECT_FALSE(sm.onForegroundChanged(dlg, ForegroundWindowRole::TrackedDialog, 8000).shouldSync);

    // 5. 超过 2 分钟超时窗或对话框关闭，自动清理
    EXPECT_FALSE(sm.onForegroundChanged(explorer1, ForegroundWindowRole::SupportedFileManager, 10000).shouldSync);
    EXPECT_FALSE(sm.onForegroundChanged(dlg, ForegroundWindowRole::TrackedDialog, 10000 + 130000).shouldSync);

    EXPECT_FALSE(sm.onForegroundChanged(explorer1, ForegroundWindowRole::SupportedFileManager, 200000).shouldSync);
    sm.onDialogClosed(dlg);
    EXPECT_FALSE(sm.isReadyToSync());
    EXPECT_FALSE(sm.onForegroundChanged(dlg, ForegroundWindowRole::TrackedDialog, 200500).shouldSync);
}

TEST(DialogDirectTypePolicyTest, FileListAllowAndSafetyExclusions) {
    using tools3000::dialog::DirectTypeContextInfo;
    using tools3000::dialog::DirectTypeHostKind;
    using tools3000::dialog::isFocusedControlInShellDefViewFileList;
    using tools3000::dialog::resolveDirectTypeStarterChar;
    using tools3000::dialog::shouldTriggerDirectTypeSearch;

    // 1. 合法文件列表区：SHELLDLL_DefView -> DirectUIHWND / SysListView32（无插入符、无菜单态）
    const std::wstring_view defViewAnc[] = {L"SHELLDLL_DefView", L"DUIViewWndClassName"};
    EXPECT_TRUE(isFocusedControlInShellDefViewFileList(L"DirectUIHWND", defViewAnc, 2, false, false));
    EXPECT_TRUE(isFocusedControlInShellDefViewFileList(L"SysListView32", defViewAnc, 1, false, false));
    EXPECT_TRUE(isFocusedControlInShellDefViewFileList(L"SHELLDLL_DefView", nullptr, 0, false, false));

    // 2. F2 重命名 / Edit / ComboBox / 插入符存在 / 右键菜单态 / Win11 XAML 地址栏与搜索栏 100% 避让
    EXPECT_FALSE(isFocusedControlInShellDefViewFileList(L"Edit", defViewAnc, 2, false, false));
    EXPECT_FALSE(isFocusedControlInShellDefViewFileList(L"DirectUIHWND", defViewAnc, 2, true, false));
    EXPECT_FALSE(isFocusedControlInShellDefViewFileList(L"DirectUIHWND", defViewAnc, 2, false, true));
    EXPECT_FALSE(isFocusedControlInShellDefViewFileList(L"ComboBox", nullptr, 0, false, false));
    EXPECT_FALSE(isFocusedControlInShellDefViewFileList(L"SysTreeView32", nullptr, 0, false, false));
    EXPECT_FALSE(isFocusedControlInShellDefViewFileList(L"DesktopWindowXamlSource", nullptr, 0, false, false));
    const std::wstring_view searchAnc[] = {L"UniversalSearchBand", L"ReBarWindow32"};
    EXPECT_FALSE(isFocusedControlInShellDefViewFileList(L"DirectUIHWND", searchAnc, 2, false, false));

    // 3. 触发字符与 QuickLook 空格绝对避让
    EXPECT_EQ(resolveDirectTypeStarterChar('A', false, false), 'a');
    EXPECT_EQ(resolveDirectTypeStarterChar('A', true, false), 'A');
    EXPECT_EQ(resolveDirectTypeStarterChar('7', false, false), '7');
    EXPECT_EQ(resolveDirectTypeStarterChar('7', true, false), '\0'); // Shift+数字屏蔽
    EXPECT_EQ(resolveDirectTypeStarterChar(VK_SPACE, false, false), '\0'); // QuickLook 空格铁壁保护
    EXPECT_EQ(resolveDirectTypeStarterChar(VK_PROCESSKEY, false, false), '\0');
    EXPECT_EQ(resolveDirectTypeStarterChar(VK_F2, false, false), '\0');

    DirectTypeContextInfo validCtx{};
    validCtx.hostKind = DirectTypeHostKind::FileDialog;
    validCtx.isFileListControl = true;
    EXPECT_TRUE(shouldTriggerDirectTypeSearch('P', validCtx));
    EXPECT_FALSE(shouldTriggerDirectTypeSearch(VK_SPACE, validCtx));

    DirectTypeContextInfo modCtx = validCtx;
    modCtx.hasCtrlOrAltOrWin = true;
    EXPECT_FALSE(shouldTriggerDirectTypeSearch('P', modCtx));

    DirectTypeContextInfo editCtx = validCtx;
    editCtx.isTextInputControl = true;
    EXPECT_FALSE(shouldTriggerDirectTypeSearch('P', editCtx));
}

TEST(PathMemoryManagerTest, AutoSwitchAndDirectTypeSettingsPersist) {
    const auto tmpCfg = std::filesystem::temp_directory_path() /
                        ("tools3000-dialog-persist-" + std::to_string(GetCurrentProcessId()) + ".json");
    std::error_code ec;
    std::filesystem::remove(tmpCfg, ec);
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto prevPath = cfg.configFilePath();
    ASSERT_TRUE(cfg.initialize(tmpCfg));

    auto& mgr = tools3000::dialog::PathMemoryManager::instance();
    mgr.loadConfig();
    EXPECT_TRUE(mgr.isAutoSwitchEnabled());
    EXPECT_FALSE(mgr.isDirectTypeInDialogEnabled());
    EXPECT_FALSE(mgr.isDirectTypeInExplorerEnabled());

    mgr.setAutoSwitchEnabled(false);
    mgr.setDirectTypeInDialogEnabled(true);
    mgr.setDirectTypeInExplorerEnabled(true);
    EXPECT_TRUE(cfg.flush());

    mgr.loadConfig();
    EXPECT_FALSE(mgr.isAutoSwitchEnabled());
    EXPECT_TRUE(mgr.isDirectTypeInDialogEnabled());
    EXPECT_TRUE(mgr.isDirectTypeInExplorerEnabled());

    // 恢复原状态并清理临时配置
    mgr.setAutoSwitchEnabled(true);
    mgr.setDirectTypeInDialogEnabled(false);
    mgr.setDirectTypeInExplorerEnabled(false);
    cfg.shutdown();
    if (!prevPath.empty()) {
        cfg.initialize(prevPath);
    }
    std::filesystem::remove(tmpCfg, ec);
    std::filesystem::remove(tmpCfg.wstring() + L".bak", ec);
}

TEST(DirectoryOpusHelperTest, RecognizesDopus12And13PathControlClassesCaseInsensitive) {
    using namespace tools3000::core;
    EXPECT_TRUE(isDirectoryOpusPathControlClass(L"dopus.pathfield"));
    EXPECT_TRUE(isDirectoryOpusPathControlClass(L"DOPUS.PathField"));
    EXPECT_TRUE(isDirectoryOpusPathControlClass(L"dopus.lister.pathfield"));
    EXPECT_TRUE(isDirectoryOpusPathControlClass(L"dopus.breadcrumb"));
    EXPECT_TRUE(isDirectoryOpusPathControlClass(L"dopus.lister.breadcrumb"));
    EXPECT_FALSE(isDirectoryOpusPathControlClass(L"dopus.lister"));
    EXPECT_FALSE(isDirectoryOpusPathControlClass(L"Edit"));
    EXPECT_FALSE(isDirectoryOpusPathControlClass(L""));
}

TEST(DirectoryOpusHelperTest, ParsesDopus13DualListerMultiTabXmlWithEntitiesBomAndVirtualFilter) {
    using namespace tools3000::core;

    const std::string utf8BomXml =
        "\xEF\xBB\xBF"
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
        "<dopusinfo>\n"
        "  <paths>\n"
        "    <path lister=\"0x00010020\" active_lister=\"0\" active_tab=\"1\" type=\"source\">coll://Find Results</path>\n"
        "    <path lister=\"0x00010020\" active_lister=\"0\" active_tab=\"0\" type=\"source\">C:\\Other\\BackgroundTab</path>\n"
        "    <path lister=\"0x00020040\" active_lister=\"1\" active_tab=\"1\" type=\"dest\">D:\\Dest\\Pane</path>\n"
        "    <path lister=\"0x00020040\" active_lister=\"1\" active_tab=\"0\" type=\"source\">D:\\Work\\Tab2\\</path>\n"
        "    <path lister=\"0x00020040\" active_lister=\"1\" active_tab=\"1\" type=\"source\">D:\\Projects &amp; Docs\\Tools3000</path>\n"
        "    <path lister=\"0x00020040\" active_lister=\"1\" active_tab=\"0\" type=\"dest\">ftp://example.com/pub</path>\n"
        "    <path lister=\"0x00020040\" active_lister=\"1\" active_tab=\"0\" type=\"dest\">\\\\fileserver\\share\\R&amp;D</path>\n"
        "  </paths>\n"
        "</dopusinfo>\n";

    // 1. 精准命中目标 Lister 0x00020040 的 Source 活动标签页，并附带全部去重真实路径（过滤 coll:// 与 ftp://）
    HWND targetLister = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x00020040));
    const auto snap = parseDirectoryOpusPathsXml(utf8BomXml, targetLister);
    ASSERT_TRUE(snap.valid);
    EXPECT_EQ(snap.activeFolderW, L"D:\\Projects & Docs\\Tools3000");
    ASSERT_EQ(snap.allOpenFoldersW.size(), 5u);
    EXPECT_EQ(snap.allOpenFoldersW[0], L"D:\\Projects & Docs\\Tools3000");
    EXPECT_EQ(snap.allOpenFoldersW[1], L"D:\\Dest\\Pane");
    EXPECT_EQ(snap.allOpenFoldersW[2], L"D:\\Work\\Tab2");
    EXPECT_EQ(snap.allOpenFoldersW[3], L"\\\\fileserver\\share\\R&D");
    EXPECT_EQ(snap.allOpenFoldersW[4], L"C:\\Other\\BackgroundTab");

    // 2. 指定另一 Lister 0x00010020（其 active_tab 为虚拟 coll:// 时自动顺延该 Lister 真实标签）
    HWND secondLister = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x00010020));
    const auto snap2 = parseDirectoryOpusPathsXml(utf8BomXml, secondLister);
    ASSERT_TRUE(snap2.valid);
    EXPECT_EQ(snap2.activeFolderW, L"C:\\Other\\BackgroundTab");

    // 3. UTF-16LE BOM 与异常/空 XML 安全处理
    const std::wstring utf16Body =
        L"<dopusinfo><paths><path lister=\"0x1\" active_lister=\"1\" active_tab=\"1\" side=\"1\">c:/Users/Demo/</path></paths></dopusinfo>";
    std::string utf16Bytes;
    utf16Bytes.push_back(static_cast<char>(0xFF));
    utf16Bytes.push_back(static_cast<char>(0xFE));
    utf16Bytes.append(reinterpret_cast<const char*>(utf16Body.data()), utf16Body.size() * sizeof(wchar_t));
    const auto snap16 = parseDirectoryOpusPathsXml(utf16Bytes, nullptr);
    ASSERT_TRUE(snap16.valid);
    EXPECT_EQ(snap16.activeFolderW, L"C:\\Users\\Demo");

    EXPECT_FALSE(parseDirectoryOpusPathsXml("", nullptr).valid);
    EXPECT_FALSE(parseDirectoryOpusPathsXml("<broken><path", nullptr).valid);
}

TEST(RustyFilesFolderHelperTest, TitleFullPathExtractionAndFolderHintParsing) {
    using namespace tools3000::core;
    using tools3000::dialog::FileManagerKind;
    using tools3000::dialog::extractDirectoryFromFileManagerText;

    // 1. 窗口标题完整路径提取（前后缀、括号路径、Program Files (x86)、UNC、file:/// URI、Unicode）
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"C:\\repo\\Tools3000 - RustyFiles", false),
              L"C:\\repo\\Tools3000");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"RustyFiles - D:\\work\\demo", false),
              L"D:\\work\\demo");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"RustyFiles \u2014 E:/my-app/sub-dir", false),
              L"E:\\my-app\\sub-dir");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"Tools3000 (C:\\repo\\Tools3000) - RustyFiles", false),
              L"C:\\repo\\Tools3000");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"(C:\\Program Files (x86)\\App) - RustyFiles", false),
              L"C:\\Program Files (x86)\\App");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"[D:\\Work\\中文目录] | RustyFiles", false),
              L"D:\\Work\\中文目录");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"\\\\fileserver\\share\\docs - RustyFiles", false),
              L"\\\\fileserver\\share\\docs");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"(\\\\nas01\\share\\team) - RustyFiles", false),
              L"\\\\nas01\\share\\team");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"file:///C:/repo/Tools3000 - RustyFiles", false),
              L"C:\\repo\\Tools3000");
    EXPECT_EQ(extractFullDirectoryPathFromTitleW(L"C:\\ - RustyFiles", false),
              L"C:\\");
    EXPECT_TRUE(extractFullDirectoryPathFromTitleW(L"Tools3000 - RustyFiles", false).empty());

    // 2. DialogEventAndLayoutPolicy 文本清洗同步兼容 RustyFiles 标题后缀与括号包裹路径
    EXPECT_EQ(extractDirectoryFromFileManagerText(
                  FileManagerKind::ModernThirdParty, L"C:\\repo\\Tools3000 - RustyFiles"),
              L"C:\\repo\\Tools3000");
    EXPECT_EQ(extractDirectoryFromFileManagerText(
                  FileManagerKind::ModernThirdParty, L"Tools3000 (D:\\work\\demo) \u2014 RustyFiles"),
              L"D:\\work\\demo");
    EXPECT_EQ(extractDirectoryFromFileManagerText(
                  FileManagerKind::ModernThirdParty, L"(C:\\Program Files (x86)) - RustyFiles"),
              L"C:\\Program Files (x86)");

    // 3. 无完整路径标题的文件夹名消歧提示提取
    EXPECT_EQ(extractFolderNameHintFromTitleW(L"Tools3000 - RustyFiles"), L"Tools3000");
    EXPECT_EQ(extractFolderNameHintFromTitleW(L"Tools3000 \u2014 RustyFiles"), L"Tools3000");
    EXPECT_EQ(extractFolderNameHintFromTitleW(L"RustyFiles - Documents"), L"Documents");
    EXPECT_EQ(extractFolderNameHintFromTitleW(L"Documents"), L"Documents");
    EXPECT_TRUE(extractFolderNameHintFromTitleW(L"RustyFiles").empty());
    EXPECT_TRUE(extractFolderNameHintFromTitleW(L"  ").empty());
    EXPECT_TRUE(doesFolderPathMatchTitleHintW(L"C:\\", L"Local Disk (C:)"));
    EXPECT_TRUE(doesFolderPathMatchTitleHintW(L"C:\\repo\\Tools3000", L"tools3000"));
}

TEST(RustyFilesFolderHelperTest, JsonMultiTabTitleDisambiguationAndActivePaneFallback) {
    using namespace tools3000::core;

    const auto root = std::filesystem::temp_directory_path() /
                      (L"tools3000-rf-json-" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(root, ec);
    const auto dirAlpha = root / L"Alpha";
    const auto dirTools = root / L"Tools3000";
    const auto dirDocs = root / L"Docs";
    const auto dirEditor = root / L"FakeEditor";
    const auto cfgDir = root / L"cfg";
    ASSERT_TRUE(std::filesystem::create_directories(dirAlpha, ec));
    ASSERT_TRUE(std::filesystem::create_directories(dirTools, ec));
    ASSERT_TRUE(std::filesystem::create_directories(dirDocs, ec));
    ASSERT_TRUE(std::filesystem::create_directories(dirEditor, ec));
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

    auto escapeJson = [](const std::filesystem::path& p) {
        const std::string utf8 = WinUtils::pathToUtf8(p);
        std::string out;
        out.reserve(utf8.size() + 16);
        for (char c : utf8) {
            if (c == '\\') out += "\\\\";
            else if (c == '"') out += "\\\"";
            else out.push_back(c);
        }
        return out;
    };

    const std::string sessionJson =
        "{\n"
        "  \"editor\": \"" + escapeJson(dirEditor) + "\",\n"
        "  \"active_pane\": 1,\n"
        "  \"panes\": [\n"
        "    { \"active_tab\": 0, \"tabs\": [ { \"path\": \"" + escapeJson(dirAlpha) + "\" } ] },\n"
        "    {\n"
        "      \"active_tab\": 1,\n"
        "      \"tabs\": [\n"
        "        { \"path\": \"" + escapeJson(dirDocs) + "\" },\n"
        "        { \"path\": \"" + escapeJson(dirTools) + "\" },\n"
        "        { \"path\": \"C:\\\\NonExistent_RustyFiles_Dir_99999\" }\n"
        "      ]\n"
        "    }\n"
        "  ]\n"
        "}\n";

    {
        std::ofstream ofs(cfgDir / L"session.json", std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        ofs << sessionJson;
    }

    const std::vector<std::wstring> searchDirs = {cfgDir.wstring()};

    // 1. 标题含文件夹名 "Docs - RustyFiles"：即便 active_tab=1 指向 Tools3000，标题消歧仍精准命中 Docs
    const auto snapDocs = queryRustyFilesSessionFromDirs(searchDirs, L"Docs - RustyFiles", true);
    ASSERT_TRUE(snapDocs.valid);
    EXPECT_EQ(snapDocs.activeFolderW, normalizeRustyFilesDirectoryW(dirDocs.wstring()));
    EXPECT_EQ(snapDocs.allOpenFoldersW.size(), 3u);
    EXPECT_EQ(snapDocs.allOpenFoldersW[0], normalizeRustyFilesDirectoryW(dirDocs.wstring()));

    // 2. 标题不含文件夹名 ("RustyFiles")：回退到 active_pane=1 / active_tab=1 -> Tools3000，并命中 mtime/size 增量缓存
    const uint64_t hitsBefore = getRustyFilesStateCacheHitCountForTest();
    const auto snapActive = queryRustyFilesSessionFromDirs(searchDirs, L"RustyFiles", true);
    ASSERT_TRUE(snapActive.valid);
    EXPECT_EQ(snapActive.activeFolderW, normalizeRustyFilesDirectoryW(dirTools.wstring()));
    EXPECT_GT(getRustyFilesStateCacheHitCountForTest(), hitsBefore);

    // 3. 确认 editor 等非目录配置字段绝不被混入候选打开目录
    const std::wstring editorNorm = normalizeRustyFilesDirectoryW(dirEditor.wstring());
    for (const auto& openDir : snapActive.allOpenFoldersW) {
        EXPECT_NE(openDir, editorNorm);
    }
}

TEST(RustyFilesFolderHelperTest, TomlSettingsAndSessionExtractionWithLiteralAndMultilineSyntax) {
    using namespace tools3000::core;

    const auto root = std::filesystem::temp_directory_path() /
                      (L"tools3000-rf-toml-" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(root, ec);
    const auto dirCSharp = root / L"C#Project";
    const auto dirWork = root / L"WorkArea";
    const auto cfgDir = root / L"cfg";
    ASSERT_TRUE(std::filesystem::create_directories(dirCSharp, ec));
    ASSERT_TRUE(std::filesystem::create_directories(dirWork, ec));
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

    auto escapeTomlDouble = [](const std::filesystem::path& p) {
        const std::string utf8 = WinUtils::pathToUtf8(p);
        std::string out;
        for (char c : utf8) {
            if (c == '\\') out += "\\\\";
            else out.push_back(c);
        }
        return out;
    };

    const std::string tomlBody =
        "# RustyFiles settings.toml\n"
        "[general]\n"
        "terminal = 'C:\\Windows\\System32'\n"
        "startup_dir = \"" + escapeTomlDouble(dirWork) + "\" # trailing comment\n"
        "\n"
        "[[tabs]]\n"
        "path = \"" + escapeTomlDouble(dirWork) + "\"\n"
        "active = false\n"
        "\n"
        "[[tabs]]\n"
        "path = '" + WinUtils::pathToUtf8(dirCSharp) + "' # hash inside literal must survive\n"
        "active = true\n";

    {
        std::ofstream ofs(cfgDir / L"settings.toml", std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        ofs << tomlBody;
    }

    const auto snap = queryRustyFilesSessionFromDirs({cfgDir.wstring()}, L"RustyFiles", true);
    ASSERT_TRUE(snap.valid);
    EXPECT_EQ(snap.activeFolderW, normalizeRustyFilesDirectoryW(dirCSharp.wstring()));
    ASSERT_EQ(snap.allOpenFoldersW.size(), 2u);

    // 标题指向 WorkArea 时消歧命中 dirWork
    const auto snapByTitle = queryRustyFilesSessionFromDirs({cfgDir.wstring()}, L"WorkArea - RustyFiles", true);
    ASSERT_TRUE(snapByTitle.valid);
    EXPECT_EQ(snapByTitle.activeFolderW, normalizeRustyFilesDirectoryW(dirWork.wstring()));
}

TEST(RustyFilesFolderHelperTest, OpenProtocolActiveFolderTxtOverridesSessionAndGuardsOversizedFiles) {
    using namespace tools3000::core;

    const auto root = std::filesystem::temp_directory_path() /
                      (L"tools3000-rf-proto-" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(root, ec);
    const auto dirProto = root / L"OpenProtoActive";
    const auto dirSession = root / L"SessionFallback";
    const auto cfgDir = root / L"cfg";
    ASSERT_TRUE(std::filesystem::create_directories(dirProto, ec));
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

    // 1. 写入超大 (>2MB) 伪会话文件，必须安全跳过绝不阻塞或污染结果
    {
        std::ofstream big(cfgDir / L"state.json", std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(big.good());
        const std::string chunk(65536, ' ');
        for (size_t written = 0; written <= kRustyFilesMaxSessionFileBytes + 4096u; written += chunk.size()) {
            big.write(chunk.data(), static_cast<std::streamsize>(chunk.size()));
        }
    }

    // 2. 同时写入 session.json 与开放协作协议文件 active_folder.txt，验证 active_folder.txt 最高优先
    {
        std::string sessUtf8 = WinUtils::pathToUtf8(dirSession);
        std::string escaped;
        for (char c : sessUtf8) {
            if (c == '\\') escaped += "\\\\";
            else escaped.push_back(c);
        }
        std::ofstream ofs(cfgDir / L"session.json", std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        ofs << "{\"active_path\": \"" << escaped << "\"}";
    }
    {
        std::ofstream ofs(cfgDir / L"active_folder.txt", std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        ofs << "\xEF\xBB\xBF" << WinUtils::pathToUtf8(dirProto) << "\r\n";
    }

    const auto snap = queryRustyFilesSessionFromDirs({cfgDir.wstring()}, L"SessionFallback - RustyFiles", true);
    ASSERT_TRUE(snap.valid);
    EXPECT_EQ(snap.activeFolderW, normalizeRustyFilesDirectoryW(dirProto.wstring()));

    // 3. 若 active_folder.txt 写入不存在的无效目录（不同长度确保缓存失效重读），自动安全回退到 session.json 的真实目录
    {
        std::ofstream ofs(cfgDir / L"active_folder.txt", std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        ofs << "Z:\\Definitely_Missing_RustyFiles_Folder_412_Invalid_Long_Sentinel_Path_00001\n";
    }
    const auto fallbackSnap = queryRustyFilesSessionFromDirs({cfgDir.wstring()}, L"RustyFiles", true);
    ASSERT_TRUE(fallbackSnap.valid);
    EXPECT_EQ(fallbackSnap.activeFolderW, normalizeRustyFilesDirectoryW(dirSession.wstring()));
}

TEST(RustyFilesFolderHelperTest, AssemblesBreadcrumbTokensWithoutPrematureRootTruncation) {
    using namespace tools3000::core;

    const std::unordered_set<std::wstring> mockFs = {
        L"c:\\",
        L"c:\\repo",
        L"c:\\repo\\tools3000",
        L"c:\\users",
        L"c:\\users\\yuan2",
        L"d:\\",
        L"d:\\work",
        L"d:\\work\\alpha",
        L"\\\\nas01\\share",
        L"\\\\nas01\\share\\team",
    };
    auto mockExists = [&](std::wstring_view p) -> bool {
        std::wstring lower;
        lower.reserve(p.size());
        for (wchar_t ch : p) lower.push_back(static_cast<wchar_t>(std::towlower(ch)));
        return mockFs.count(lower) > 0;
    };

    // 1. "Local Disk (C:)" + 分隔符 + 子目录片段拼接
    EXPECT_EQ(assemblePathFromBreadcrumbTokens(
                  {L"Back", L"Forward", L"Local Disk (C:)", L">", L"repo", L">", L"Tools3000", L"Search"},
                  mockExists),
              L"C:\\repo\\Tools3000");

    // 2. 纯盘符 "C:" 与带尾斜杠根 "C:\\" 绝不能提前截断后续子目录片段
    EXPECT_EQ(assemblePathFromBreadcrumbTokens({L"C:", L"Users", L"yuan2"}, mockExists),
              L"C:\\Users\\yuan2");
    EXPECT_EQ(assemblePathFromBreadcrumbTokens({L"C:\\", L"repo", L"Tools3000"}, mockExists),
              L"C:\\repo\\Tools3000");

    // 3. 双栏面包屑共存时结合标题文件夹名提示精准消歧
    EXPECT_EQ(assemblePathFromBreadcrumbTokens(
                  {L"Local Disk (C:)", L"repo", L"Tools3000", L"Data (D:)", L"work", L"alpha"},
                  mockExists,
                  L"alpha"),
              L"D:\\work\\alpha");

    // 4. 分段 UNC 根组装与无关 UI 噪声安全拒收
    EXPECT_EQ(assemblePathFromBreadcrumbTokens({L"\\\\nas01", L"share", L"team"}, mockExists),
              L"\\\\nas01\\share\\team");
    EXPECT_TRUE(assemblePathFromBreadcrumbTokens(
                    {L"File", L"Edit", L"View", L"10:30", L"https://example.com"},
                    mockExists)
                    .empty());
}

TEST(RustyFilesFolderHelperTest, Channel4WindowAtomPropertyCwdGuardAndManagerIntegration) {
    using namespace tools3000::core;
    using tools3000::dialog::FileManagerKind;
    using tools3000::dialog::classifyFileManagerWindow;

    // 1. 进程名识别与 #32770 弹窗排除
    EXPECT_TRUE(isRustyFilesProcessNameW(L"rustyfiles.exe"));
    EXPECT_TRUE(isRustyFilesProcessNameW(L"C:\\Apps\\RustyFiles\\RustyFiles.EXE"));
    EXPECT_TRUE(isRustyFilesProcessNameUtf8("RUSTYFILES.EXE"));
    EXPECT_FALSE(isRustyFilesProcessNameW(L"explorer.exe"));
    EXPECT_EQ(classifyFileManagerWindow(L"GPUIWindow", L"RustyFiles.exe"), FileManagerKind::ModernThirdParty);
    EXPECT_EQ(classifyFileManagerWindow(L"#32770", L"rustyfiles.exe"), FileManagerKind::None);

    // 2. 通道 4：CWD 兜底必须拒收自身安装目录与 Windows 系统目录，放行真实用户工作目录
    EXPECT_FALSE(shouldAcceptProcessCwdFallbackW(
        L"C:\\Program Files\\RustyFiles", L"C:\\Program Files\\RustyFiles", L"C:\\Windows"));
    EXPECT_FALSE(shouldAcceptProcessCwdFallbackW(
        L"C:\\Windows\\System32", L"C:\\Apps\\RustyFiles", L"C:\\Windows"));
    EXPECT_TRUE(shouldAcceptProcessCwdFallbackW(
        L"D:\\Projects\\Tools3000", L"C:\\Apps\\RustyFiles", L"C:\\Windows"));

    // 3. 通道 4：顶层窗口开放 GlobalAtom 属性端到端实测 + 非文件管理器窗安全边界
    const std::wstring tempDir = normalizeRustyFilesDirectoryW(std::filesystem::temp_directory_path().wstring());
    ASSERT_FALSE(tempDir.empty());
    HWND mockWin = CreateWindowExW(
        0, L"STATIC", L"Tools3000 - RustyFiles", WS_POPUP, 0, 0, 120, 80,
        nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(mockWin, nullptr);

    const ATOM atom = GlobalAddAtomW(tempDir.c_str());
    ASSERT_NE(atom, 0);
    SetPropW(mockWin, L"RustyFiles.ActiveFolderAtom", reinterpret_cast<HANDLE>(static_cast<uintptr_t>(atom)));
    EXPECT_EQ(queryRustyFilesWindowPropertyPathW(mockWin, true), tempDir);
    RemovePropW(mockWin, L"RustyFiles.ActiveFolderAtom");
    GlobalDeleteAtom(atom);

    // 当前测试进程并非 rustyfiles.exe，验证 ActiveFolderDetector 与 ExplorerTracker 均不误判
    EXPECT_FALSE(isRustyFilesWindow(mockWin));
    EXPECT_FALSE(isSupportedFileManagerWindow(mockWin));
    EXPECT_EQ(tools3000::dialog::ExplorerTracker::detectFileManagerKind(mockWin), FileManagerKind::None);
    DestroyWindow(mockWin);
}

// -----------------------------------------------------------------------------
// Issue #446 — WPS 定制另存为/打开对话框及非标准对话框可视化助手策略全量单测
// -----------------------------------------------------------------------------

TEST(Issue446WpsNonStandardDialogOverlayTest, IdentifiesWpsAllProcessesTitlesClassesAndOwnerlessWindows) {
    using namespace tools3000::dialog;

    auto makeWpsCandidate = [](std::wstring_view proc,
                               std::wstring_view cls,
                               std::wstring_view title,
                               bool hasOwner = false,
                               int w = 860,
                               int h = 560,
                               float dpi = 1.0f) {
        DialogHostCandidateSignals s{};
        s.processName = proc;
        s.className = cls;
        s.windowTitle = title;
        s.isVisible = true;
        s.isMinimized = false;
        s.hasOwnerOrPopupStyle = hasOwner;
        s.widthPx = w;
        s.heightPx = h;
        s.dpiScale = dpi;
        return classifyDialogHostCandidate(s);
    };

    // 1. WPS 全系组件（含大小写与带路径进程名）+ 无 GW_OWNER 独立顶级窗 + 简/繁/英另存为/保存/导出标题
    const std::wstring_view wpsProcs[] = {
        L"wps.exe", L"ET.EXE", L"wpp.exe", L"wpspdf.exe", L"ksolaunch.exe",
        L"C:\\Users\\Demo\\AppData\\Local\\Kingsoft\\WPS Office\\ksolaunch.exe"
    };
    const std::wstring_view saveTitles[] = {
        L"另存为", L"另存为...", L"本地另存为", L"保存", L"保存副本", L"导出", L"导出为 PDF",
        L"另存新檔", L"儲存", L"匯出", L"輸出",
        L"Save As", L"Save As...", L"Save", L"Save Copy", L"Export", L"Export PDF"
    };
    for (const auto proc : wpsProcs) {
        for (const auto title : saveTitles) {
            const auto d = makeWpsCandidate(proc, L"Qt5QWindowIcon", title, /*hasOwner=*/false);
            EXPECT_EQ(d.hostKind, DialogHostKind::NonStandardOverlay)
                << "proc=" << tools3000::core::WinUtils::wstringToUtf8(std::wstring(proc));
            EXPECT_EQ(d.nonStandardKind, NonStandardDialogKind::QtFileDialog);
            EXPECT_EQ(d.inferredMode, DialogMode::SaveFile);
            EXPECT_TRUE(d.isWpsOffice);
            EXPECT_TRUE(d.supportsRibbonOverlay);
            EXPECT_TRUE(d.supportsInlineSearch);
            EXPECT_TRUE(d.requiresAsyncUiaVerification);
        }
    }

    // 2. WPS 打开 / 插入 / 导入 / 选择文件 / 浏览（简/繁/英）-> OpenFile 模式
    const std::wstring_view openTitles[] = {
        L"打开", L"打开文件", L"打开本地文件", L"插入图片", L"插入文件", L"导入", L"选择文件", L"浏览",
        L"開啟", L"開啟檔案", L"匯入", L"選取檔案", L"瀏覽",
        L"Open", L"Open File", L"Insert Picture", L"Import", L"Browse", L"Select File"
    };
    for (const auto title : openTitles) {
        const auto d = makeWpsCandidate(L"wps.exe", L"Qt6QWindowIcon", title, false);
        EXPECT_EQ(d.hostKind, DialogHostKind::NonStandardOverlay);
        EXPECT_EQ(d.inferredMode, DialogMode::OpenFile);
    }

    // 3. WPS 文件夹选择 -> PickFolder 模式
    {
        const auto dZh = makeWpsCandidate(L"et.exe", L"Qt5QWindowIcon", L"选择文件夹", false);
        EXPECT_EQ(dZh.hostKind, DialogHostKind::NonStandardOverlay);
        EXPECT_EQ(dZh.inferredMode, DialogMode::PickFolder);

        const auto dEn = makeWpsCandidate(L"wpp.exe", L"Qt5QWindow", L"Select Folder", false);
        EXPECT_EQ(dEn.hostKind, DialogHostKind::NonStandardOverlay);
        EXPECT_EQ(dEn.inferredMode, DialogMode::PickFolder);
    }

    // 4. 全面兼容 WPS 定制 Qt5/Qt6/QWidget/自定义另存为类名
    const std::wstring_view wpsClasses[] = {
        L"Qt5QWindowIcon", L"Qt5QWindowToolSaveBits", L"Qt5QWindow",
        L"Qt6QWindowIcon", L"Qt6QWindow", L"Qt5152QWindowIcon",
        L"QWidget", L"KSaveAsDialog", L"KFileDialog", L"KxFileDialog", L"KWpsFileDialog"
    };
    for (const auto cls : wpsClasses) {
        EXPECT_TRUE(isWpsCustomFileDialogClass(cls));
        EXPECT_TRUE(isPotentialNonStandardDialogClassFast(cls));
        const auto d = makeWpsCandidate(L"wps.exe", cls, L"另存为", false);
        EXPECT_EQ(d.hostKind, DialogHostKind::NonStandardOverlay);
    }

    // 5. DPI 归一化尺寸阈值守卫（460dp x 300dp）
    EXPECT_EQ(makeWpsCandidate(L"wps.exe", L"Qt5QWindowIcon", L"另存为", false, 460, 300, 1.0f).hostKind,
              DialogHostKind::NonStandardOverlay);
    EXPECT_EQ(makeWpsCandidate(L"wps.exe", L"Qt5QWindowIcon", L"另存为", false, 459, 300, 1.0f).hostKind,
              DialogHostKind::None);
    EXPECT_EQ(makeWpsCandidate(L"wps.exe", L"Qt5QWindowIcon", L"另存为", false, 460, 299, 1.0f).hostKind,
              DialogHostKind::None);
    // 150% DPI: 690x450 -> 460x300dp 通过；600x400 -> 400x267dp 拦截
    EXPECT_EQ(makeWpsCandidate(L"wps.exe", L"Qt5QWindowIcon", L"另存为", false, 690, 450, 1.5f).hostKind,
              DialogHostKind::NonStandardOverlay);
    EXPECT_EQ(makeWpsCandidate(L"wps.exe", L"Qt5QWindowIcon", L"另存为", false, 600, 400, 1.5f).hostKind,
              DialogHostKind::None);
    // 200% DPI: 920x600 -> 460x300dp 通过
    EXPECT_EQ(makeWpsCandidate(L"wps.exe", L"Qt5QWindowIcon", L"另存为", false, 920, 600, 2.0f).hostKind,
              DialogHostKind::NonStandardOverlay);
}

TEST(Issue446WpsNonStandardDialogOverlayTest, BlocksWpsNoiseDialogsMainWindowsAndSmallPopups) {
    using namespace tools3000::dialog;

    auto makeCandidate = [](std::wstring_view proc,
                            std::wstring_view cls,
                            std::wstring_view title,
                            bool visible = true,
                            bool minimized = false,
                            int w = 800,
                            int h = 520) {
        DialogHostCandidateSignals s{};
        s.processName = proc;
        s.className = cls;
        s.windowTitle = title;
        s.isVisible = visible;
        s.isMinimized = minimized;
        s.hasOwnerOrPopupStyle = true;
        s.widthPx = w;
        s.heightPx = h;
        s.dpiScale = 1.0f;
        return classifyDialogHostCandidate(s);
    };

    // 1. WPS 干扰弹窗标题 100% 拦截（字体/页面设置/打印/查找替换/关于/设置/模板/会员/广告/保存提示/主编辑窗）
    const std::wstring_view noiseTitles[] = {
        L"",
        L"字体",
        L"页面设置",
        L"打印",
        L"打印预览",
        L"查找和替换",
        L"关于 WPS Office",
        L"选项",
        L"自动保存设置",
        L"保存提示",
        L"是否保存对 文档1.docx 的更改？",
        L"模板中心",
        L"WPS 会员升级",
        L"登录 WPS 账号",
        L"插入表格",
        L"插入函数",
        L"插入图表",
        L"文档密码设置",
        L"段落",
        L"文档1.docx - WPS 文字",
        L"另存为操作指南.docx - WPS Office",
        L"如何打开表格.xlsx - WPS 表格",
        L"Export_Guide.pdf - WPS PDF",
        L"Font",
        L"Page Setup",
        L"Print",
        L"Find and Replace",
        L"About WPS Office",
        L"Settings",
        L"Preferences",
        L"Screensaver",
        L"Reopened Tabs"
    };
    for (const auto title : noiseTitles) {
        const auto d = makeCandidate(L"wps.exe", L"Qt5QWindowIcon", title);
        EXPECT_EQ(d.hostKind, DialogHostKind::None)
            << "Noise title leaked: " << tools3000::core::WinUtils::wstringToUtf8(std::wstring(title));
    }

    // 2. WPS 主框架与系统浮层类名 100% 排除（哪怕标题恰好写着“另存为”）
    const std::wstring_view excludedClasses[] = {
        L"OpusApp", L"XLMAIN", L"PP12FrameClass", L"ksolaunch",
        L"Tooltips_class32", L"SysShadow", L"#32768", L"ComboLBox"
    };
    for (const auto cls : excludedClasses) {
        EXPECT_FALSE(isWpsCustomFileDialogClass(cls));
        EXPECT_EQ(makeCandidate(L"wps.exe", cls, L"另存为").hostKind, DialogHostKind::None);
    }

    // 3. 隐藏、最小化、小尺寸气泡提示 100% 拦截
    EXPECT_EQ(makeCandidate(L"wps.exe", L"Qt5QWindowIcon", L"另存为", /*visible=*/false, false).hostKind,
              DialogHostKind::None);
    EXPECT_EQ(makeCandidate(L"wps.exe", L"Qt5QWindowIcon", L"另存为", true, /*minimized=*/true).hostKind,
              DialogHostKind::None);
    EXPECT_EQ(makeCandidate(L"wps.exe", L"Qt5QWindowIcon", L"另存为", true, false, 360, 220).hostKind,
              DialogHostKind::None);
}

TEST(Issue446WpsNonStandardDialogOverlayTest, VerifiesBoundedUiaSignalsAndExcludesCloudOnlyAndNonFileWindows) {
    using namespace tools3000::dialog;

    // 1. WPS 展开态顶部地址栏 + 文件列表 + 按钮 -> 通过
    {
        NonStandardUiaVerificationSignals sig{};
        sig.kind = NonStandardDialogKind::QtFileDialog;
        sig.isWpsOffice = true;
        sig.hasButton = true;
        sig.hasFileListOrTree = true;
        sig.hasLocalPathIndicator = true;
        sig.bestEdit = {0, NonStandardEditRole::AddressBar, 255};
        EXPECT_TRUE(verifyNonStandardDialogUiaSignals(sig));
    }

    // 2. WPS 折叠态面包屑地址栏 + 底部文件名框（典型 WPS 另存为默认态）-> 通过
    {
        NonStandardUiaVerificationSignals sig{};
        sig.kind = NonStandardDialogKind::QtFileDialog;
        sig.isWpsOffice = true;
        sig.hasButton = true;
        sig.hasFileListOrTree = true;
        sig.hasBreadcrumbAddressContainer = true;
        sig.bestEdit = {1, NonStandardEditRole::FileNameEdit, 185};
        EXPECT_TRUE(verifyNonStandardDialogUiaSignals(sig));
    }

    // 3. WPS 仅暴露顶部折叠面包屑地址容器 + 文件列表 + 按钮（Edit 尚未展开）-> 通过
    {
        NonStandardUiaVerificationSignals sig{};
        sig.kind = NonStandardDialogKind::QtFileDialog;
        sig.isWpsOffice = true;
        sig.hasButton = true;
        sig.hasFileListOrTree = true;
        sig.hasBreadcrumbAddressContainer = true;
        sig.bestEdit = {-1, NonStandardEditRole::None, -10000};
        EXPECT_TRUE(verifyNonStandardDialogUiaSignals(sig));
    }

    // 4. WPS 纯云端另存为弹窗（无地址栏、无面包屑、无本地路径特征、且呈现纯云端标识）-> 严拒挂载！
    {
        NonStandardUiaVerificationSignals sig{};
        sig.kind = NonStandardDialogKind::QtFileDialog;
        sig.isWpsOffice = true;
        sig.hasButton = true;
        sig.hasFileListOrTree = true;
        sig.hasCloudOnlyIndicator = true;
        sig.bestEdit = {0, NonStandardEditRole::FileNameEdit, 120};
        EXPECT_FALSE(verifyNonStandardDialogUiaSignals(sig));
    }

    // 5. WPS 低置信度匿名 Edit（无地址栏/无面包屑/无本地路径且得分 < 85）-> 严拒挂载！
    {
        NonStandardUiaVerificationSignals sig{};
        sig.kind = NonStandardDialogKind::QtFileDialog;
        sig.isWpsOffice = true;
        sig.hasButton = true;
        sig.hasFileListOrTree = true;
        sig.bestEdit = {0, NonStandardEditRole::FileNameEdit, 45};
        EXPECT_FALSE(verifyNonStandardDialogUiaSignals(sig));
    }

    // 6. 仅有搜索框（bestEdit 无效）且无面包屑容器，或缺少文件列表（普通表单弹窗）-> 严拒挂载！
    {
        NonStandardUiaVerificationSignals onlySearch{};
        onlySearch.kind = NonStandardDialogKind::QtFileDialog;
        onlySearch.isWpsOffice = true;
        onlySearch.hasButton = true;
        onlySearch.hasFileListOrTree = true;
        onlySearch.bestEdit = {-1, NonStandardEditRole::None, -10000};
        EXPECT_FALSE(verifyNonStandardDialogUiaSignals(onlySearch));

        NonStandardUiaVerificationSignals noList{};
        noList.kind = NonStandardDialogKind::QtFileDialog;
        noList.isWpsOffice = true;
        noList.hasButton = true;
        noList.hasFileListOrTree = false;
        noList.bestEdit = {0, NonStandardEditRole::FileNameEdit, 180};
        EXPECT_FALSE(verifyNonStandardDialogUiaSignals(noList));
    }

    // 7. JetBrains SunAwtDialog：必须具备文件树/列表 + 顶部地址栏 Edit
    {
        NonStandardUiaVerificationSignals jbOk{};
        jbOk.kind = NonStandardDialogKind::JetBrainsFileDialog;
        jbOk.hasButton = true;
        jbOk.hasFileListOrTree = true;
        jbOk.bestEdit = {0, NonStandardEditRole::AddressBar, 140};
        EXPECT_TRUE(verifyNonStandardDialogUiaSignals(jbOk));

        NonStandardUiaVerificationSignals jbBad = jbOk;
        jbBad.bestEdit = {0, NonStandardEditRole::FileNameEdit, 140};
        EXPECT_FALSE(verifyNonStandardDialogUiaSignals(jbBad));
    }
}

TEST(Issue446WpsNonStandardDialogOverlayTest, PreservesStandard32770JetBrainsQtAndRejectsGpuBlackBox) {
    using namespace tools3000::dialog;

    // 1. 标准 #32770 对话框永远直通 StandardWin32（即使刚创建尺寸/标题尚未就绪）
    {
        DialogHostCandidateSignals stdSig{};
        stdSig.className = L"#32770";
        stdSig.processName = L"notepad.exe";
        stdSig.isVisible = false;
        stdSig.widthPx = 0;
        stdSig.heightPx = 0;
        const auto d = classifyDialogHostCandidate(stdSig);
        EXPECT_EQ(d.hostKind, DialogHostKind::StandardWin32);
        EXPECT_EQ(d.nonStandardKind, NonStandardDialogKind::None);
        EXPECT_FALSE(d.requiresAsyncUiaVerification);
    }

    // 2. 通用 Qt5/Qt6 模态文件框（OBS）与 JetBrains SunAwtDialog 精准放行，非文件标题/无 owner 主窗拒绝
    {
        DialogHostCandidateSignals obsSave{};
        obsSave.className = L"Qt6QWindowIcon";
        obsSave.processName = L"obs64.exe";
        obsSave.windowTitle = L"Save As";
        obsSave.isVisible = true;
        obsSave.hasOwnerOrPopupStyle = true;
        obsSave.widthPx = 760;
        obsSave.heightPx = 480;
        const auto dObs = classifyDialogHostCandidate(obsSave);
        EXPECT_EQ(dObs.hostKind, DialogHostKind::NonStandardOverlay);
        EXPECT_EQ(dObs.nonStandardKind, NonStandardDialogKind::QtFileDialog);
        EXPECT_EQ(dObs.inferredMode, DialogMode::SaveFile);

        obsSave.hasOwnerOrPopupStyle = false;
        EXPECT_EQ(classifyDialogHostCandidate(obsSave).hostKind, DialogHostKind::None);

        DialogHostCandidateSignals jbOpen{};
        jbOpen.className = L"SunAwtDialog";
        jbOpen.processName = L"idea64.exe";
        jbOpen.windowTitle = L"Open File or Project";
        jbOpen.isVisible = true;
        jbOpen.hasOwnerOrPopupStyle = true;
        jbOpen.widthPx = 720;
        jbOpen.heightPx = 540;
        const auto dJb = classifyDialogHostCandidate(jbOpen);
        EXPECT_EQ(dJb.hostKind, DialogHostKind::NonStandardOverlay);
        EXPECT_EQ(dJb.nonStandardKind, NonStandardDialogKind::JetBrainsFileDialog);
        EXPECT_EQ(dJb.inferredMode, DialogMode::OpenFile);

        jbOpen.windowTitle = L"Settings";
        EXPECT_EQ(classifyDialogHostCandidate(jbOpen).hostKind, DialogHostKind::None);
    }

    // 3. 纯 GPU 黑盒（Blender / Chrome）绝不误识别
    {
        DialogHostCandidateSignals blender{};
        blender.className = L"GHOST_WindowClass";
        blender.processName = L"blender.exe";
        blender.windowTitle = L"Save As";
        blender.isVisible = true;
        blender.hasOwnerOrPopupStyle = true;
        blender.widthPx = 1280;
        blender.heightPx = 800;
        EXPECT_EQ(classifyDialogHostCandidate(blender).hostKind, DialogHostKind::None);
    }

    // 4. DialogRibbonOverlay 目标窗口类名一致性校验契约
    EXPECT_TRUE(validateOverlayTargetWindowClass(NonStandardDialogKind::None, L"#32770", L"#32770"));
    EXPECT_FALSE(validateOverlayTargetWindowClass(NonStandardDialogKind::None, L"Qt5QWindowIcon", L"#32770"));
    EXPECT_TRUE(validateOverlayTargetWindowClass(NonStandardDialogKind::QtFileDialog, L"Qt5QWindowIcon", L"Qt5QWindowIcon"));
    EXPECT_FALSE(validateOverlayTargetWindowClass(NonStandardDialogKind::QtFileDialog, L"OpusApp", L"Qt5QWindowIcon"));
    EXPECT_FALSE(validateOverlayTargetWindowClass(NonStandardDialogKind::QtFileDialog, L"", L"Qt5QWindowIcon"));

    // 5. 零全局 SendInput 守卫延伸覆盖 DialogNonStandardUiaHelper.h
    const std::filesystem::path helperPath =
        std::filesystem::path(__FILE__).parent_path().parent_path().parent_path() /
        "src" / "dialog" / "DialogNonStandardUiaHelper.h";
    ASSERT_TRUE(std::filesystem::exists(helperPath)) << "DialogNonStandardUiaHelper.h not found";
    std::ifstream ifs(helperPath);
    ASSERT_TRUE(ifs.is_open());
    std::string line;
    int lineNo = 0;
    while (std::getline(ifs, line)) {
        ++lineNo;
        const size_t commentPos = line.find("//");
        const std::string codePart = (commentPos == std::string::npos) ? line : line.substr(0, commentPos);
        EXPECT_EQ(codePart.find("SendInput("), std::string::npos)
            << "Forbidden global SendInput() detected in DialogNonStandardUiaHelper.h:" << lineNo;
    }
}

// -----------------------------------------------------------------------------
// 56. 选区圆角手柄交互与实时调节测试套件
// -----------------------------------------------------------------------------