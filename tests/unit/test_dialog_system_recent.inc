// ─────────────────────────────────────────────────────────────────────────────
// test_dialog_system_recent.inc — Windows 最近位置（LastVisitedPidlMRU / OpenSavePidlMRU /
// Recent\*.lnk）解析与「最近」菜单合并策略单元测试
//
// 全部用例只写入测试专用 HKCU\Software\Tools3000UnitTest 子键与临时目录，结束即清理，
// 不读写用户真实的最近记录。
// ─────────────────────────────────────────────────────────────────────────────

namespace system_recent_test {

using tools3000::dialog::RecentFolderEntry;
using tools3000::dialog::RecentFolderSource;
using tools3000::dialog::SystemRecentFolders;
using tools3000::dialog::SystemRecentSnapshot;

struct ComScope {
    HRESULT hr;
    ComScope() : hr(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)) {}
    ~ComScope() {
        if (SUCCEEDED(hr)) CoUninitialize();
    }
};

inline std::string utf8(const std::wstring& w) {
    if (w.empty()) return {};
    const int n = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
    std::string out(static_cast<size_t>(n), '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), out.data(), n, nullptr, nullptr);
    return out;
}

inline std::wstring longPathOf(const std::wstring& path) {
    std::wstring buf(32768, L'\0');
    const DWORD n = GetLongPathNameW(path.c_str(), buf.data(), static_cast<DWORD>(buf.size()));
    if (n == 0 || n >= buf.size()) return path;
    buf.resize(n);
    while (buf.size() > 3 && (buf.back() == L'\\' || buf.back() == L'/')) buf.pop_back();
    return buf;
}

/// 每个用例独立的临时根目录（析构时整体删除）
struct ScratchRoot {
    std::filesystem::path root;
    explicit ScratchRoot(const wchar_t* tag) {
        wchar_t tmp[MAX_PATH + 1] = {};
        GetTempPathW(MAX_PATH + 1, tmp);
        root = std::filesystem::path(longPathOf(tmp)) /
               (std::wstring(L"t3k_sysrecent_") + tag + L"_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
                std::to_wstring(GetTickCount64()));
        std::filesystem::create_directories(root);
        root = longPathOf(root.wstring());
    }
    ~ScratchRoot() {
        std::error_code ec;
        std::filesystem::remove_all(root, ec);
    }
    std::wstring dir(const wchar_t* leaf) const {
        const auto p = root / leaf;
        std::filesystem::create_directories(p);
        return p.wstring();
    }
    std::wstring file(const wchar_t* leafDir, const wchar_t* name) const {
        const auto p = std::filesystem::path(dir(leafDir)) / name;
        std::ofstream(p) << "t3k";
        return p.wstring();
    }
};

inline std::vector<uint8_t> pidlOf(const std::wstring& path) {
    PIDLIST_ABSOLUTE pidl = nullptr;
    if (FAILED(SHParseDisplayName(path.c_str(), nullptr, &pidl, 0, nullptr)) || !pidl) return {};
    const UINT size = ILGetSize(pidl);
    std::vector<uint8_t> bytes(reinterpret_cast<const uint8_t*>(pidl), reinterpret_cast<const uint8_t*>(pidl) + size);
    CoTaskMemFree(pidl);
    return bytes;
}

inline void appendU16(std::vector<uint8_t>& v, uint16_t x) {
    v.push_back(static_cast<uint8_t>(x & 0xFF));
    v.push_back(static_cast<uint8_t>(x >> 8));
}

inline void appendU32(std::vector<uint8_t>& v, uint32_t x) {
    for (int i = 0; i < 4; ++i) v.push_back(static_cast<uint8_t>((x >> (8 * i)) & 0xFF));
}

inline std::vector<uint8_t> mruListEx(std::initializer_list<uint32_t> order) {
    std::vector<uint8_t> v;
    for (const uint32_t i : order) appendU32(v, i);
    appendU32(v, 0xFFFFFFFFu);
    return v;
}

inline std::vector<uint8_t> lastVisitedValue(const std::wstring& exe, const std::vector<uint8_t>& pidl) {
    std::vector<uint8_t> v;
    for (const wchar_t ch : exe) appendU16(v, static_cast<uint16_t>(ch));
    appendU16(v, 0);
    v.insert(v.end(), pidl.begin(), pidl.end());
    return v;
}

inline std::vector<uint8_t> syntheticShellLink(uint32_t headerSize, uint32_t flags, uint32_t attributes,
                                               const std::vector<uint8_t>& idList, uint16_t declaredIdListSize) {
    static const uint8_t kClsid[16] = {0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
                                       0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46};
    std::vector<uint8_t> v;
    appendU32(v, headerSize);
    v.insert(v.end(), std::begin(kClsid), std::end(kClsid));
    appendU32(v, flags);
    appendU32(v, attributes);
    v.resize(0x4C, 0);
    appendU16(v, declaredIdListSize);
    v.insert(v.end(), idList.begin(), idList.end());
    return v;
}

inline bool createShortcut(const std::wstring& linkPath, const std::wstring& target) {
    IShellLinkW* link = nullptr;
    if (FAILED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&link)))) return false;
    bool ok = SUCCEEDED(link->SetPath(target.c_str()));
    IPersistFile* file = nullptr;
    if (ok && SUCCEEDED(link->QueryInterface(IID_PPV_ARGS(&file)))) {
        ok = SUCCEEDED(file->Save(linkPath.c_str(), TRUE));
        file->Release();
    } else {
        ok = false;
    }
    link->Release();
    return ok;
}

inline void setWriteTime(const std::wstring& path, ULONGLONG fileTime) {
    HANDLE h = CreateFileW(path.c_str(), FILE_WRITE_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr,
                           OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return;
    FILETIME ft{static_cast<DWORD>(fileTime & 0xFFFFFFFFu), static_cast<DWORD>(fileTime >> 32)};
    SetFileTime(h, nullptr, nullptr, &ft);
    CloseHandle(h);
}

/// 测试专用注册表子键（析构时 RegDeleteTreeW 整体清理）
struct ScratchRegistryKey {
    std::wstring path;
    explicit ScratchRegistryKey(const wchar_t* tag)
        : path(std::wstring(L"Software\\Tools3000UnitTest\\SystemRecent_") + tag + L"_" +
               std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64())) {}
    ~ScratchRegistryKey() {
        RegDeleteTreeW(HKEY_CURRENT_USER, path.c_str());
        RegDeleteKeyW(HKEY_CURRENT_USER, path.c_str());
    }
    void setBinary(const wchar_t* name, const std::vector<uint8_t>& data) const {
        HKEY key = nullptr;
        ASSERT_EQ(RegCreateKeyExW(HKEY_CURRENT_USER, path.c_str(), 0, nullptr, 0, KEY_WRITE, nullptr, &key, nullptr),
                  ERROR_SUCCESS);
        ASSERT_EQ(RegSetValueExW(key, name, 0, REG_BINARY, data.data(), static_cast<DWORD>(data.size())),
                  ERROR_SUCCESS);
        RegCloseKey(key);
    }
};

} // namespace system_recent_test

TEST(SystemRecentFoldersTest, ParseMruListExStopsAtTerminatorAndDeduplicates) {
    using namespace system_recent_test;
    std::vector<uint8_t> bytes;
    for (const uint32_t i : {2u, 0u, 1u, 0u}) appendU32(bytes, i);
    appendU32(bytes, 0xFFFFFFFFu);
    appendU32(bytes, 5u);  // 结束符之后的残留数据必须忽略
    EXPECT_EQ(SystemRecentFolders::parseMruListEx(bytes.data(), bytes.size()), (std::vector<uint32_t>{2, 0, 1}));

    std::vector<uint8_t> truncated;
    appendU32(truncated, 3u);
    truncated.push_back(0x01);
    truncated.push_back(0x00);
    EXPECT_EQ(SystemRecentFolders::parseMruListEx(truncated.data(), truncated.size()), (std::vector<uint32_t>{3}));
    EXPECT_TRUE(SystemRecentFolders::parseMruListEx(nullptr, 16).empty());
}

TEST(SystemRecentFoldersTest, ValidIdListSizeChecksEveryItemBounds) {
    using namespace system_recent_test;
    const std::vector<uint8_t> desktop = {0, 0};
    EXPECT_EQ(SystemRecentFolders::validIdListSize(desktop.data(), desktop.size()), 2u);
    const std::vector<uint8_t> oneItem = {4, 0, 'a', 'b', 0, 0, 9, 9};
    EXPECT_EQ(SystemRecentFolders::validIdListSize(oneItem.data(), oneItem.size()), 6u);

    const std::vector<uint8_t> truncatedItem = {4, 0, 'a'};
    const std::vector<uint8_t> tooSmallCb = {1, 0, 0, 0};
    const std::vector<uint8_t> missingTerminator = {4, 0, 'a', 'b'};
    const std::vector<uint8_t> overlongCb = {10, 0, 1, 2, 0, 0};
    EXPECT_EQ(SystemRecentFolders::validIdListSize(truncatedItem.data(), truncatedItem.size()), 0u);
    EXPECT_EQ(SystemRecentFolders::validIdListSize(tooSmallCb.data(), tooSmallCb.size()), 0u);
    EXPECT_EQ(SystemRecentFolders::validIdListSize(missingTerminator.data(), missingTerminator.size()), 0u);
    EXPECT_EQ(SystemRecentFolders::validIdListSize(overlongCb.data(), overlongCb.size()), 0u);
    EXPECT_EQ(SystemRecentFolders::validIdListSize(nullptr, 2), 0u);
}

TEST(SystemRecentFoldersTest, SplitLastVisitedValueReadsExeNameAndIdList) {
    using namespace system_recent_test;
    const std::vector<uint8_t> idList = {4, 0, 'x', 'y', 0, 0};
    const auto value = lastVisitedValue(L"WINWORD.EXE", idList);
    std::wstring exe;
    size_t offset = 0;
    ASSERT_TRUE(SystemRecentFolders::splitLastVisitedValue(value.data(), value.size(), exe, offset));
    EXPECT_EQ(exe, L"WINWORD.EXE");
    EXPECT_EQ(offset, 24u);

    std::vector<uint8_t> noTerminator;
    for (const wchar_t ch : std::wstring(L"app.exe")) appendU16(noTerminator, static_cast<uint16_t>(ch));
    EXPECT_FALSE(SystemRecentFolders::splitLastVisitedValue(noTerminator.data(), noTerminator.size(), exe, offset));
    const auto emptyName = lastVisitedValue(L"", idList);
    EXPECT_FALSE(SystemRecentFolders::splitLastVisitedValue(emptyName.data(), emptyName.size(), exe, offset));
    const auto badIdList = lastVisitedValue(L"app.exe", std::vector<uint8_t>{9, 0, 1});
    EXPECT_FALSE(SystemRecentFolders::splitLastVisitedValue(badIdList.data(), badIdList.size(), exe, offset));
}

TEST(SystemRecentFoldersTest, FindShellLinkIdListValidatesHeader) {
    using namespace system_recent_test;
    const std::vector<uint8_t> idList = {4, 0, 'x', 'y', 0, 0};
    const auto good = syntheticShellLink(0x4C, 0x1, FILE_ATTRIBUTE_DIRECTORY, idList, 6);
    size_t offset = 0;
    size_t length = 0;
    uint32_t attrs = 0;
    ASSERT_TRUE(SystemRecentFolders::findShellLinkIdList(good.data(), good.size(), offset, length, attrs));
    EXPECT_EQ(offset, 0x4Eu);
    EXPECT_EQ(length, 6u);
    EXPECT_EQ(attrs, static_cast<uint32_t>(FILE_ATTRIBUTE_DIRECTORY));

    auto badClsid = good;
    badClsid[4] ^= 0xFF;
    const auto badHeaderSize = syntheticShellLink(0x50, 0x1, 0, idList, 6);
    const auto noIdListFlag = syntheticShellLink(0x4C, 0x2, 0, idList, 6);
    const auto overflowingSize = syntheticShellLink(0x4C, 0x1, 0, idList, 200);
    EXPECT_FALSE(SystemRecentFolders::findShellLinkIdList(badClsid.data(), badClsid.size(), offset, length, attrs));
    EXPECT_FALSE(SystemRecentFolders::findShellLinkIdList(badHeaderSize.data(), badHeaderSize.size(), offset, length, attrs));
    EXPECT_FALSE(SystemRecentFolders::findShellLinkIdList(noIdListFlag.data(), noIdListFlag.size(), offset, length, attrs));
    EXPECT_FALSE(SystemRecentFolders::findShellLinkIdList(overflowingSize.data(), overflowingSize.size(), offset, length, attrs));
    EXPECT_FALSE(SystemRecentFolders::findShellLinkIdList(good.data(), 0x40, offset, length, attrs));
}

TEST(SystemRecentFoldersTest, NormalizesProcessNamesFolderKeysAndParents) {
    using namespace system_recent_test;
    EXPECT_TRUE(SystemRecentFolders::sameProcessName("C:\\Program Files\\Microsoft Office\\WINWORD.EXE", "winword.exe"));
    EXPECT_TRUE(SystemRecentFolders::sameProcessName("Code.exe", "code.EXE"));
    EXPECT_FALSE(SystemRecentFolders::sameProcessName("code.exe", "code.exe2"));
    EXPECT_FALSE(SystemRecentFolders::sameProcessName("", ""));

    EXPECT_EQ(SystemRecentFolders::folderKey("C:/Users/Me/Docs/"), SystemRecentFolders::folderKey("c:\\users\\me\\docs"));
    EXPECT_EQ(SystemRecentFolders::folderKey("D:\\"), "d:\\");
    EXPECT_EQ(SystemRecentFolders::folderKey("D:\\\xE8\xB5\x84\xE6\x96\x99\\"), "d:\\\xE8\xB5\x84\xE6\x96\x99");

    EXPECT_EQ(SystemRecentFolders::parentFolder("C:\\a\\b.txt"), "C:\\a");
    EXPECT_EQ(SystemRecentFolders::parentFolder("C:\\b.txt"), "C:\\");
    EXPECT_EQ(SystemRecentFolders::parentFolder("C:\\a\\b\\"), "C:\\a");
    EXPECT_EQ(SystemRecentFolders::parentFolder("C:\\"), "");
    EXPECT_EQ(SystemRecentFolders::parentFolder("\\\\srv\\share\\f.txt"), "\\\\srv\\share");
    EXPECT_EQ(SystemRecentFolders::parentFolder("\\\\srv\\share"), "");
    EXPECT_EQ(SystemRecentFolders::parentFolder("relative"), "");
}

TEST(SystemRecentFoldersTest, MenuModelPutsCurrentAppFirstAndRoundRobinsSources) {
    using namespace system_recent_test;
    SystemRecentSnapshot system;
    system.appLastVisited = {
        {"D:\\WordLast", "WINWORD.EXE", RecentFolderSource::AppLastVisited},
        {"F:\\CodeLast", "Code.exe", RecentFolderSource::AppLastVisited},
        {"F:\\Paint", "mspaint.exe", RecentFolderSource::AppLastVisited},
    };
    system.savedOrOpened = {
        {"G:\\Saved1", "", RecentFolderSource::SavedOrOpenedFile},
        {"e:\\hist1\\", "", RecentFolderSource::SavedOrOpenedFile},
    };
    system.recentItems = {
        {"H:\\Recent1", "", RecentFolderSource::RecentItems},
        {"G:\\Saved1", "", RecentFolderSource::RecentItems},
    };
    const std::vector<std::string> history = {"D:\\Reports", "E:\\Hist1", "E:\\Hist2"};

    const auto model = SystemRecentFolders::buildMenuModel("winword.exe", "D:\\Reports", history, system, 6);
    ASSERT_EQ(model.thisApp.size(), 2u);
    EXPECT_EQ(model.thisApp[0].path, "D:\\Reports");
    EXPECT_EQ(model.thisApp[0].source, RecentFolderSource::ToolsAppMemory);
    EXPECT_EQ(model.thisApp[1].path, "D:\\WordLast");
    EXPECT_EQ(model.thisApp[1].source, RecentFolderSource::AppLastVisited);

    std::vector<std::string> recentPaths;
    for (const auto& e : model.recent) recentPaths.push_back(e.path);
    EXPECT_EQ(recentPaths, (std::vector<std::string>{
                               "E:\\Hist1", "F:\\CodeLast", "G:\\Saved1", "H:\\Recent1", "E:\\Hist2", "F:\\Paint"}));
    EXPECT_EQ(model.recent[1].processName, "Code.exe");
    EXPECT_EQ(model.totalCount(), 8u);

    // 去重后来源耗尽即停止，不会死循环
    const auto unlimited = SystemRecentFolders::buildMenuModel("winword.exe", "D:\\Reports", history, system, 100);
    EXPECT_EQ(unlimited.recent.size(), 6u);

    // 未知进程：Windows 记录的所有应用位置都归入「最近」
    const auto noProcess = SystemRecentFolders::buildMenuModel("", "", {}, system, 100);
    EXPECT_TRUE(noProcess.thisApp.empty());
    ASSERT_FALSE(noProcess.recent.empty());
    EXPECT_EQ(noProcess.recent[0].path, "D:\\WordLast");
}

TEST(SystemRecentFoldersTest, IdListRoundTripsRealFolder) {
    using namespace system_recent_test;
    ComScope com;
    ScratchRoot scratch(L"pidl");
    const std::wstring dir = scratch.dir(L"\x8D44\x6599 Folder");  // 资料 Folder：覆盖非 ASCII 路径
    const auto pidl = pidlOf(dir);
    ASSERT_FALSE(pidl.empty());
    EXPECT_EQ(SystemRecentFolders::idListToPath(pidl.data(), pidl.size()), utf8(dir));

    const std::vector<uint8_t> garbage = {7, 0, 1, 2};
    EXPECT_EQ(SystemRecentFolders::idListToPath(garbage.data(), garbage.size()), "");
}

TEST(SystemRecentFoldersTest, ReadsLastVisitedAndOpenSaveMruFromRegistry) {
    using namespace system_recent_test;
    ComScope com;
    ScratchRoot scratch(L"reg");
    const std::wstring dirA = scratch.dir(L"A");
    const std::wstring dirB = scratch.dir(L"B");
    const std::wstring fileA = scratch.file(L"A", L"a.txt");
    const std::wstring fileB = scratch.file(L"B", L"b.docx");
    const std::wstring fileB2 = scratch.file(L"B", L"other.docx");

    ScratchRegistryKey lastVisited(L"LastVisited");
    lastVisited.setBinary(L"MRUListEx", mruListEx({1, 2, 0}));
    lastVisited.setBinary(L"0", lastVisitedValue(L"Code.exe", pidlOf(dirA)));
    lastVisited.setBinary(L"1", lastVisitedValue(L"WINWORD.EXE", pidlOf(dirB)));
    lastVisited.setBinary(L"2", std::vector<uint8_t>{1, 2, 3});  // 畸形值：跳过而不是中断
    lastVisited.setBinary(L"7", lastVisitedValue(L"stale.exe", pidlOf(dirA)));  // 不在 MRU 中：忽略

    const auto apps = SystemRecentFolders::readLastVisitedFolders(HKEY_CURRENT_USER, lastVisited.path.c_str(), 10);
    ASSERT_EQ(apps.size(), 2u);
    EXPECT_EQ(apps[0].path, utf8(dirB));
    EXPECT_EQ(apps[0].processName, "WINWORD.EXE");
    EXPECT_EQ(apps[0].source, RecentFolderSource::AppLastVisited);
    EXPECT_EQ(apps[1].path, utf8(dirA));
    EXPECT_EQ(apps[1].processName, "Code.exe");
    EXPECT_EQ(SystemRecentFolders::readLastVisitedFolders(HKEY_CURRENT_USER, lastVisited.path.c_str(), 1).size(), 1u);

    ScratchRegistryKey openSave(L"OpenSave");
    openSave.setBinary(L"MRUListEx", mruListEx({0, 2, 1}));
    openSave.setBinary(L"0", pidlOf(fileB));
    openSave.setBinary(L"1", pidlOf(fileA));
    openSave.setBinary(L"2", pidlOf(fileB2));
    const auto saved = SystemRecentFolders::readSavedOrOpenedFolders(HKEY_CURRENT_USER, openSave.path.c_str(), 10);
    ASSERT_EQ(saved.size(), 2u);
    EXPECT_EQ(saved[0].path, utf8(dirB));
    EXPECT_EQ(saved[1].path, utf8(dirA));
    EXPECT_EQ(saved[0].source, RecentFolderSource::SavedOrOpenedFile);

    EXPECT_TRUE(SystemRecentFolders::readLastVisitedFolders(HKEY_CURRENT_USER, L"Software\\Tools3000UnitTest\\Missing", 10).empty());
}

TEST(SystemRecentFoldersTest, RecentItemsReaderUsesNewestShortcutsAndResolvesFolders) {
    using namespace system_recent_test;
    ComScope com;
    ScratchRoot scratch(L"lnk");
    const std::wstring recentDir = scratch.dir(L"Recent");
    scratch.dir(L"Recent\\AutomaticDestinations");  // 子目录必须被忽略
    const std::wstring folderTarget = scratch.dir(L"FolderTarget");
    const std::wstring fileTarget = scratch.file(L"FileParent", L"report.xlsx");

    const std::wstring olderLink = recentDir + L"\\FolderTarget.lnk";
    const std::wstring newerLink = recentDir + L"\\report.xlsx.lnk";
    const std::wstring garbageLink = recentDir + L"\\garbage.lnk";
    ASSERT_TRUE(createShortcut(olderLink, folderTarget));
    ASSERT_TRUE(createShortcut(newerLink, fileTarget));
    std::ofstream(std::filesystem::path(garbageLink), std::ios::binary) << "not a shell link";

    FILETIME now{};
    GetSystemTimeAsFileTime(&now);
    const ULONGLONG nowTicks = (static_cast<ULONGLONG>(now.dwHighDateTime) << 32) | now.dwLowDateTime;
    constexpr ULONGLONG kMinute = 60ULL * 10000000ULL;
    setWriteTime(olderLink, nowTicks - 10 * kMinute);
    setWriteTime(newerLink, nowTicks - 5 * kMinute);
    setWriteTime(garbageLink, nowTicks);

    const auto folders = SystemRecentFolders::readRecentItemsFolders(recentDir, 10);
    ASSERT_EQ(folders.size(), 2u);
    EXPECT_EQ(folders[0].path, utf8(scratch.dir(L"FileParent")));  // 文件快捷方式 -> 所在文件夹
    EXPECT_EQ(folders[1].path, utf8(folderTarget));                // 文件夹快捷方式 -> 文件夹本身
    EXPECT_EQ(folders[0].source, RecentFolderSource::RecentItems);
    EXPECT_EQ(SystemRecentFolders::readRecentItemsFolders(recentDir, 1).size(), 1u);
    EXPECT_TRUE(SystemRecentFolders::readRecentItemsFolders(recentDir + L"\\nope", 10).empty());
}

TEST(SystemRecentFoldersTest, LooksAvailableOnlyTouchesLocalDrives) {
    using namespace system_recent_test;
    ScratchRoot scratch(L"avail");
    const std::wstring dir = scratch.dir(L"Here");
    EXPECT_TRUE(SystemRecentFolders::looksAvailable(utf8(dir)));
    EXPECT_FALSE(SystemRecentFolders::looksAvailable(utf8(dir + L"\\missing")));
    EXPECT_FALSE(SystemRecentFolders::looksAvailable(utf8(scratch.file(L"Here", L"f.txt"))));
    EXPECT_FALSE(SystemRecentFolders::looksAvailable(""));
    EXPECT_FALSE(SystemRecentFolders::looksAvailable("relative\\x"));
    EXPECT_TRUE(SystemRecentFolders::looksAvailable("\\\\offline-server\\share"));  // 不触碰网络

    const DWORD drives = GetLogicalDrives();
    for (int i = 25; i >= 3; --i) {
        if ((drives & (1u << i)) == 0) {
            const std::string missingDrive = std::string(1, static_cast<char>('A' + i)) + ":\\Folder";
            EXPECT_FALSE(SystemRecentFolders::looksAvailable(missingDrive));
            break;
        }
    }
}

TEST(SystemRecentFoldersTest, CollectReturnsOnlyAbsoluteFoldersOutsideTemp) {
    using namespace system_recent_test;
    const auto snapshot = SystemRecentFolders::collect(5);
    wchar_t tmp[MAX_PATH + 1] = {};
    GetTempPathW(MAX_PATH + 1, tmp);
    const std::string tempKey = SystemRecentFolders::folderKey(utf8(longPathOf(tmp)));
    for (const auto* list : {&snapshot.appLastVisited, &snapshot.savedOrOpened, &snapshot.recentItems}) {
        EXPECT_LE(list->size(), 5u);
        for (const auto& e : *list) {
            ASSERT_GE(e.path.size(), 2u);
            EXPECT_TRUE(e.path[1] == ':' || (e.path[0] == '\\' && e.path[1] == '\\')) << e.path;
            EXPECT_NE(SystemRecentFolders::folderKey(e.path).rfind(tempKey, 0), 0u) << e.path;
        }
    }
}
