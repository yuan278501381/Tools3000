// ─────────────────────────────────────────────────────────────────────────────
// test_data_dir_migration.inc — 自定义数据目录 (#496) 与两阶段冷迁移回归测试集
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/DataDirMigrationManager.h"
#include "ui/DataDirMigrationRpc.h"

namespace {

std::wstring makeIsolatedMigrationTestRegSubKey(const wchar_t* suffix) {
    return L"Software\\Tools3000_Test_DataDirMigration_" +
           std::to_wstring(GetCurrentProcessId()) + L"_" + suffix;
}

std::filesystem::path makeMigrationTestTempDir(const wchar_t* tag) {
    std::error_code ec;
    const auto base = std::filesystem::temp_directory_path(ec) /
        (L"Tools3000_DataDirMigTest_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()) + L"_" + tag);
    std::filesystem::remove_all(base, ec);
    ec.clear();
    std::filesystem::create_directories(base, ec);
    // GitHub Actions windows-latest 等环境的 %TEMP% 可能携带 8.3 短名（如 C:\Users\RUNNER~1\...），
    // 而 DataDirMigrationManager 规范化输出会将其展开为完整长路径，因此测试基准目录统一展开为长路径。
    const std::wstring raw = base.wstring();
    const DWORD needed = GetLongPathNameW(raw.c_str(), nullptr, 0);
    if (needed > 1) {
        std::wstring longBuf(needed, L'\0');
        const DWORD written = GetLongPathNameW(raw.c_str(), longBuf.data(), needed);
        if (written > 0 && written < needed) {
            longBuf.resize(written);
            return std::filesystem::path(std::move(longBuf));
        }
    }
    return base;
}

void writeMigrationTestFile(const std::filesystem::path& filePath, const std::string& content) {
    std::error_code ec;
    std::filesystem::create_directories(filePath.parent_path(), ec);
    std::ofstream ofs(filePath, std::ios::binary | std::ios::trunc);
    ASSERT_TRUE(ofs.is_open()) << WinUtils::pathToUtf8(filePath);
    ofs.write(content.data(), static_cast<std::streamsize>(content.size()));
    ofs.close();
}

std::string readMigrationTestFile(const std::filesystem::path& filePath) {
    std::ifstream ifs(filePath, std::ios::binary);
    if (!ifs.is_open()) return {};
    return std::string((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
}

wchar_t findUnusedDriveLetterForMigrationTest() {
    const DWORD mask = GetLogicalDrives();
    for (wchar_t ch = L'Z'; ch >= L'E'; --ch) {
        const DWORD bit = 1u << static_cast<unsigned>(ch - L'A');
        if ((mask & bit) == 0) {
            return ch;
        }
    }
    return L'Q';
}

struct ScopedMigrationTestEnv {
    std::wstring regSubKey;
    std::filesystem::path tempRoot;
    bool hadDataRootEnv = false;
    std::wstring savedDataRootEnv;

    ScopedMigrationTestEnv(const wchar_t* tag, bool bindWinUtilsSubKey = false)
        : regSubKey(makeIsolatedMigrationTestRegSubKey(tag)),
          tempRoot(makeMigrationTestTempDir(tag)) {
        const DWORD len = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr, 0);
        if (len > 1) {
            std::wstring buf(len, L'\0');
            const DWORD copied = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", buf.data(), len);
            if (copied > 0 && copied < len) {
                buf.resize(copied);
                hadDataRootEnv = true;
                savedDataRootEnv = std::move(buf);
            }
        }
        RegDeleteTreeW(HKEY_CURRENT_USER, regSubKey.c_str());
        if (bindWinUtilsSubKey) {
            WinUtils::setCustomDataDirectoryRegistrySubKeyForTesting(regSubKey);
        }
    }

    ~ScopedMigrationTestEnv() {
        WinUtils::setCustomDataDirectoryRegistrySubKeyForTesting(L"");
        if (hadDataRootEnv) {
            SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", savedDataRootEnv.c_str());
        } else {
            SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr);
        }
        RegDeleteTreeW(HKEY_CURRENT_USER, regSubKey.c_str());
        std::error_code ec;
        std::filesystem::remove_all(tempRoot, ec);
    }
};

}  // namespace

TEST(DataDirMigrationTest, WhitelistMatchesOnlyTools3000ManagedEntries) {
    // 托管目录白名单（忽略大小写）
    const wchar_t* allowedEntries[] = {
        L"config", L"Config", L"clipboard", L"todo", L"pins", L"gestures",
        L"translate", L"ocr", L"models", L"cache", L"backups", L"logs",
        L"exports", L"crashdumps", L"crashes", L"temp", L"search", L"plugins",
        L"history", L"screenshots", L"Screenshots", L"recordings", L"thumbnails",
        L"studio", L"data", L"stats", L"locales", L"updates", L"feedback",
        L"tools3000.db", L"Tools3000.db", L"tools3000.db.delta",
        L"feedback_history.json", L"search_history.json", L"run_history.json",
        L"todo_layout.json", L"config.json", L"config.json.bak"
    };
    for (const wchar_t* name : allowedEntries) {
        EXPECT_TRUE(WinUtils::isKnownTools3000DataEntry(name))
            << "Expected whitelisted entry: " << WinUtils::wstringToUtf8(name);
    }

    // 非托管用户条目必须全部拒绝
    const wchar_t* rejectedEntries[] = {
        L"", L"MyPhotos", L"Documents", L"important.docx", L"notes.txt",
        L"Windows", L"Program Files", L"tools3000.exe", L".git", L"node_modules"
    };
    for (const wchar_t* name : rejectedEntries) {
        EXPECT_FALSE(WinUtils::isKnownTools3000DataEntry(name))
            << "Expected non-whitelisted entry: " << WinUtils::wstringToUtf8(name);
    }
}

TEST(DataDirMigrationTest, WinUtilsPriorityChainAndOfflineFallbackPreservesRegistry) {
    ScopedMigrationTestEnv env(L"Priority", /*bindWinUtilsSubKey=*/true);
    SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr);
    WinUtils::invalidateCustomDataDirectoryCache();

    // 若当前测试 exe 同级目录恰好处于便携模式，跳过 HKCU 优先级断言但保持无副作用
    if (WinUtils::isPortableMode()) {
        GTEST_SKIP() << "Test binary directory is in portable mode";
    }

    const auto defaultDir = WinUtils::getDefaultStandardDataDirectory();
    ASSERT_FALSE(defaultDir.empty());

    // 1. 默认态（无 HKCU 指针）
    EXPECT_FALSE(WinUtils::readConfiguredCustomDataDirectory().has_value());
    EXPECT_FALSE(WinUtils::isUsingCustomDataDirectory());
    EXPECT_FALSE(WinUtils::isCustomDataDirectoryFallbackActive());
    EXPECT_EQ(_wcsicmp(WinUtils::getAppDataDirectory().c_str(), defaultDir.c_str()), 0);

    // 2. 写入有效可写 HKCU 自定义目录指针 -> 立即生效
    const auto customDir = env.tempRoot / L"CustomDataRoot";
    ASSERT_TRUE(DataDirMigrationManager::writeCustomDataDirPointer(customDir, env.regSubKey));
    WinUtils::invalidateCustomDataDirectoryCache();

    const auto configured = WinUtils::readConfiguredCustomDataDirectory();
    ASSERT_TRUE(configured.has_value());
    EXPECT_EQ(_wcsicmp(configured->c_str(), customDir.c_str()), 0);
    const auto activeCustom = WinUtils::getAppDataDirectory();
    std::error_code ec;
    EXPECT_TRUE(std::filesystem::equivalent(activeCustom, customDir, ec));
    EXPECT_TRUE(WinUtils::isUsingCustomDataDirectory());
    EXPECT_FALSE(WinUtils::isCustomDataDirectoryFallbackActive());

    // 3. TOOLS3000_DATA_ROOT 环境变量最高优先级覆盖 HKCU
    const auto envOverrideDir = env.tempRoot / L"EnvOverrideRoot";
    SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", envOverrideDir.c_str());
    const auto activeEnv = WinUtils::getAppDataDirectory();
    ec.clear();
    EXPECT_TRUE(std::filesystem::equivalent(activeEnv, envOverrideDir, ec));
    EXPECT_FALSE(WinUtils::isUsingCustomDataDirectory());

    // 4. 模拟离线外接磁盘（不存在的盘符）-> 优雅回退至默认目录且绝对不删除/篡改 HKCU 值！
    SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr);
    const wchar_t unusedDrive = findUnusedDriveLetterForMigrationTest();
    const std::filesystem::path offlineDir =
        std::wstring{unusedDrive, L':', L'\\'} + L"Tools3000_Offline_External_Drive";
    ASSERT_TRUE(DataDirMigrationManager::writeCustomDataDirPointer(offlineDir, env.regSubKey));
    WinUtils::invalidateCustomDataDirectoryCache();

    const auto fallbackActive = WinUtils::getAppDataDirectory();
    EXPECT_EQ(_wcsicmp(fallbackActive.c_str(), defaultDir.c_str()), 0);
    EXPECT_TRUE(WinUtils::isCustomDataDirectoryFallbackActive());
    EXPECT_FALSE(WinUtils::isUsingCustomDataDirectory());
    // 注册表值必须原封不动保留
    const auto stillConfigured = WinUtils::readConfiguredCustomDataDirectory();
    ASSERT_TRUE(stillConfigured.has_value());
    EXPECT_EQ(_wcsicmp(stillConfigured->c_str(), offlineDir.c_str()), 0);

    // 5. UNC 路径写在 HKCU 中时也安全回退且不破坏注册表值
    ASSERT_TRUE(DataDirMigrationManager::writeCustomDataDirPointer(
        L"\\\\nonexistent-server\\share\\Tools3000", env.regSubKey));
    WinUtils::invalidateCustomDataDirectoryCache();
    EXPECT_EQ(_wcsicmp(WinUtils::getAppDataDirectory().c_str(), defaultDir.c_str()), 0);
    EXPECT_TRUE(WinUtils::isCustomDataDirectoryFallbackActive());
    EXPECT_FALSE(WinUtils::isUsingCustomDataDirectory());
}

TEST(DataDirMigrationTest, InspectTargetSixPointValidationRejectsAllUnsafeTargets) {
    ScopedMigrationTestEnv env(L"Inspect");
    const auto currentDir = env.tempRoot / L"CurrentData";
    const auto defaultDir = env.tempRoot / L"DefaultData";
    const auto exeDir = env.tempRoot / L"AppBin";
    std::error_code ec;
    std::filesystem::create_directories(currentDir / L"config", ec);
    std::filesystem::create_directories(exeDir, ec);
    writeMigrationTestFile(currentDir / L"config" / L"config.json", R"({"version": 1})");

    auto makeBase = [&]() {
        DataDirInspectInput in{};
        in.currentDir = currentDir;
        in.defaultDir = defaultDir;
        in.exeDir = exeDir;
        in.isPortable = false;
        return in;
    };

    // 1. 便携模式拦截
    {
        auto in = makeBase();
        in.isPortable = true;
        in.rawTargetDir = env.tempRoot / L"AnyTarget";
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "portable_mode");
    }

    // 2. 空路径拦截
    {
        auto in = makeBase();
        in.rawTargetDir = L"   ";
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "empty_path");
    }

    // 3. UNC 网络共享路径拦截
    for (const wchar_t* unc : {L"\\\\fileserver\\share\\Tools3000", L"//fileserver/share/Tools3000"}) {
        auto in = makeBase();
        in.rawTargetDir = unc;
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "unc_network_path");
    }

    // 4. 非绝对路径拦截
    for (const wchar_t* rel : {L"relative\\data", L"C:relative_no_slash"}) {
        auto in = makeBase();
        in.rawTargetDir = rel;
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "not_absolute");
    }

    // 5. 盘符根目录拦截
    for (const wchar_t* root : {L"C:\\", L"D:\\"}) {
        auto in = makeBase();
        in.rawTargetDir = root;
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "drive_root");
    }

    // 6. 系统受保护目录 / 应用安装目录 / %USERPROFILE% 根目录拦截
    {
        wchar_t winDirBuf[MAX_PATH]{};
        ASSERT_GT(GetWindowsDirectoryW(winDirBuf, MAX_PATH), 0u);
        auto in = makeBase();
        in.rawTargetDir = std::filesystem::path(winDirBuf) / L"Tools3000Test";
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "system_protected_dir");
    }
    {
        wchar_t pfBuf[MAX_PATH]{};
        if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_PROGRAM_FILES, nullptr, 0, pfBuf))) {
            auto in = makeBase();
            in.rawTargetDir = std::filesystem::path(pfBuf) / L"Tools3000CustomData";
            const auto r = DataDirMigrationManager::inspectTarget(in);
            EXPECT_FALSE(r.ok);
            EXPECT_EQ(r.reason, "system_protected_dir");
        }
    }
    {
        wchar_t pdBuf[MAX_PATH]{};
        if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_COMMON_APPDATA, nullptr, 0, pdBuf))) {
            auto in = makeBase();
            in.rawTargetDir = std::filesystem::path(pdBuf) / L"Tools3000CustomData";
            const auto r = DataDirMigrationManager::inspectTarget(in);
            EXPECT_FALSE(r.ok);
            EXPECT_EQ(r.reason, "system_protected_dir");
        }
    }
    {
        auto in = makeBase();
        in.rawTargetDir = exeDir / L"SubData";
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "system_protected_dir");
    }
    {
        wchar_t profileBuf[MAX_PATH]{};
        if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_PROFILE, nullptr, 0, profileBuf))) {
            auto in = makeBase();
            in.rawTargetDir = std::filesystem::path(profileBuf);
            const auto r = DataDirMigrationManager::inspectTarget(in);
            EXPECT_FALSE(r.ok);
            EXPECT_EQ(r.reason, "system_protected_dir");
        }
    }

    // 7. 同目录 / 子目录 / 父目录循环拦截
    {
        auto in = makeBase();
        in.rawTargetDir = currentDir;
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "same_directory");
    }
    {
        auto in = makeBase();
        in.rawTargetDir = currentDir / L"nested_target";
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "inside_current_dir");
    }
    {
        auto in = makeBase();
        in.rawTargetDir = currentDir.parent_path();
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "contains_current_dir");
    }

    // 8. 不信任重解析点拦截（指向 %SystemRoot% 的 NTFS Junction）
    {
        wchar_t winDirBuf[MAX_PATH]{};
        ASSERT_GT(GetWindowsDirectoryW(winDirBuf, MAX_PATH), 0u);
        const auto junctionPath = env.tempRoot / L"EvilJunctionToWindows";
        const std::wstring cmdLine =
            L"cmd.exe /c mklink /J \"" + junctionPath.wstring() + L"\" \"" + std::wstring(winDirBuf) + L"\"";
        std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
        cmdBuf.push_back(L'\0');
        STARTUPINFOW si{};
        si.cb = sizeof(si);
        PROCESS_INFORMATION pi{};
        if (CreateProcessW(nullptr, cmdBuf.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) {
            WaitForSingleObject(pi.hProcess, 5000);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
        }
        const DWORD attrs = GetFileAttributesW(junctionPath.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
            auto in = makeBase();
            in.rawTargetDir = junctionPath / L"SubDir";
            const auto r = DataDirMigrationManager::inspectTarget(in);
            EXPECT_FALSE(r.ok);
            EXPECT_EQ(r.reason, "untrusted_reparse");
            // 务必仅移除 Junction 本身，绝不递归删除其目标
            RemoveDirectoryW(junctionPath.c_str());
        }
    }

    // 9. 不可写目录拦截（不存在的盘符 + 目标路径为普通文件）
    {
        auto in = makeBase();
        const wchar_t unusedDrive = findUnusedDriveLetterForMigrationTest();
        in.rawTargetDir = std::wstring{unusedDrive, L':', L'\\'} + L"NonExistentDriveData";
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "not_writable");
    }
    {
        const auto blockingFile = env.tempRoot / L"ExistingPlainFile.txt";
        writeMigrationTestFile(blockingFile, "not a directory");
        auto in = makeBase();
        in.rawTargetDir = blockingFile;
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "not_writable");
    }

    // 10. 磁盘空间不足拦截（< sourceBytes * 5 / 4 + 64MB）
    {
        auto in = makeBase();
        in.rawTargetDir = env.tempRoot / L"LowSpaceTarget";
        in.simulatedTargetFreeBytesForTest = 32ULL * 1024ULL * 1024ULL;
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_FALSE(r.ok);
        EXPECT_EQ(r.reason, "insufficient_space");
        EXPECT_FALSE(r.canMigrate);
    }

    // 11. 预检零污染守卫：合法但尚不存在的目标路径探测完毕后绝不残留空目录
    {
        const auto neverCreated = env.tempRoot / L"ZeroPollutionNewTarget" / L"DeepChild";
        auto in = makeBase();
        in.rawTargetDir = neverCreated;
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_TRUE(r.ok) << r.reason;
        EXPECT_TRUE(r.canMigrate);
        EXPECT_FALSE(r.requiresSubdir);
        EXPECT_FALSE(r.hasExistingData);
        EXPECT_FALSE(std::filesystem::exists(env.tempRoot / L"ZeroPollutionNewTarget", ec));
    }
}

TEST(DataDirMigrationTest, InspectTargetDetectsExistingDataNonEmptyAndResetDefault) {
    ScopedMigrationTestEnv env(L"StateDetect");
    const auto currentDir = env.tempRoot / L"Current";
    const auto defaultDir = env.tempRoot / L"SimulatedDefault";
    std::error_code ec;
    std::filesystem::create_directories(currentDir / L"config", ec);
    writeMigrationTestFile(currentDir / L"config" / L"config.json", R"({"lang":"zh-CN"})");

    // 1. 空目录 -> 直接作为 effectiveTargetDir
    {
        const auto emptyDir = env.tempRoot / L"EmptyTarget";
        std::filesystem::create_directories(emptyDir, ec);
        DataDirInspectInput in{currentDir, emptyDir, false, defaultDir, env.tempRoot / L"Bin"};
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_TRUE(r.ok) << r.reason;
        EXPECT_FALSE(r.hasExistingData);
        EXPECT_FALSE(r.requiresSubdir);
        EXPECT_FALSE(r.canAdopt);
        EXPECT_TRUE(r.canMigrate);
        EXPECT_EQ(_wcsicmp(r.effectiveTargetDir.c_str(), emptyDir.c_str()), 0);
    }

    // 2. 非空无关用户目录 -> 自动隔离至 Tools3000Data 子目录
    {
        const auto userDir = env.tempRoot / L"UserDocuments";
        writeMigrationTestFile(userDir / L"Tax2026.pdf", "personal file");
        DataDirInspectInput in{currentDir, userDir, false, defaultDir, env.tempRoot / L"Bin"};
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_TRUE(r.ok) << r.reason;
        EXPECT_FALSE(r.hasExistingData);
        EXPECT_TRUE(r.requiresSubdir);
        EXPECT_FALSE(r.canAdopt);
        EXPECT_TRUE(r.canMigrate);
        EXPECT_EQ(_wcsicmp(r.effectiveTargetDir.c_str(), (userDir / L"Tools3000Data").c_str()), 0);
    }

    // 3. 含已有 Tools3000 数据目录 -> 支持直接沿用 (adoptDir) 或迁移至干净子目录 (Tools3000Data)
    {
        const auto existingDir = env.tempRoot / L"ExistingToolsData";
        writeMigrationTestFile(existingDir / L"config" / L"config.json", R"({"existing":true})");
        DataDirInspectInput in{currentDir, existingDir, false, defaultDir, env.tempRoot / L"Bin"};
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_TRUE(r.ok) << r.reason;
        EXPECT_TRUE(r.hasExistingData);
        EXPECT_FALSE(r.requiresSubdir);
        EXPECT_TRUE(r.canAdopt);
        EXPECT_TRUE(r.canMigrate);
        EXPECT_EQ(_wcsicmp(r.adoptDir.c_str(), existingDir.c_str()), 0);
        EXPECT_EQ(_wcsicmp(r.effectiveTargetDir.c_str(), (existingDir / L"Tools3000Data").c_str()), 0);
    }

    // 4. resetToDefault=true 即使默认目录非空也直接落入 defaultDir（绝不嵌套 Tools3000Data）
    {
        writeMigrationTestFile(defaultDir / L"logs" / L"old.log", "old log");
        DataDirInspectInput in{currentDir, defaultDir, false, defaultDir, env.tempRoot / L"Bin", true};
        const auto r = DataDirMigrationManager::inspectTarget(in);
        EXPECT_TRUE(r.ok) << r.reason;
        EXPECT_FALSE(r.requiresSubdir);
        EXPECT_EQ(_wcsicmp(r.effectiveTargetDir.c_str(), defaultDir.c_str()), 0);
    }
}

TEST(DataDirMigrationTest, ExecuteMigrationSuccessCopiesWhitelistedVerifiesAndPreservesUnrelatedFiles) {
    ScopedMigrationTestEnv env(L"MigrateOk");
    const auto sourceDir = env.tempRoot / L"SourceData";
    const auto targetDir = env.tempRoot / L"TargetData_迁移目录";
    const auto resultFile = env.tempRoot / L"migrate_result.json";

    // 4 个关键数据文件 + 3 个普通托管文件
    const std::string cfgPayload = R"({"theme":"dark","custom":true})";
    const std::string clipPayload = "SQLITE_SIMULATED_CLIPBOARD_DB_BYTES_1234567890";
    const std::string todoDbPayload = R"({"tasks":[{"id":"t1","title":"ship 496"}]})";
    const std::string todoWalPayload = "{\"op\":\"add\",\"id\":\"t1\"}\n";
    const std::string gesturePayload = R"({"profiles":[]})";
    const std::string logPayload = "[INFO] sample log line\n";
    const std::string fbPayload = R"({"items":[]})";

    writeMigrationTestFile(sourceDir / L"config" / L"config.json", cfgPayload);
    writeMigrationTestFile(sourceDir / L"clipboard" / L"clipboard.db", clipPayload);
    writeMigrationTestFile(sourceDir / L"todo" / L"todo.db.json", todoDbPayload);
    writeMigrationTestFile(sourceDir / L"todo" / L"todo.wal.jsonl", todoWalPayload);
    writeMigrationTestFile(sourceDir / L"gestures" / L"profiles.json", gesturePayload);
    writeMigrationTestFile(sourceDir / L"logs" / L"app.log", logPayload);
    writeMigrationTestFile(sourceDir / L"feedback_history.json", fbPayload);

    // 瞬态锁文件（必须跳过复制）
    writeMigrationTestFile(sourceDir / L"config" / L"config.lock", "lock");
    writeMigrationTestFile(sourceDir / L"todo" / L"staging.tmp", "tmp");
    writeMigrationTestFile(sourceDir / L"clipboard" / L"clipboard.shm", "shm");
    writeMigrationTestFile(sourceDir / L"logs" / L"worker.pid", "9999");

    // 非白名单用户私人文件与目录（绝不复制且清理阶段 100% 保留！）
    writeMigrationTestFile(sourceDir / L"MyPersonalNotes.txt", "do not delete me");
    writeMigrationTestFile(sourceDir / L"PersonalPhotos" / L"family.jpg", "jpeg-bytes");

    DataDirMigrationJob job{};
    job.mode = "migrate";
    job.sourceDir = sourceDir;
    job.targetDir = targetDir;
    job.parentPid = 0;
    job.relaunchExe.clear();
    job.cleanupSource = true;
    job.waitForParent = false;
    job.resultFilePath = resultFile;

    const auto res = DataDirMigrationManager::executeMigrationJob(job, env.regSubKey);
    ASSERT_TRUE(res.ok) << res.errorCode << ": " << res.errorMessage;
    EXPECT_EQ(res.mode, "migrate");
    EXPECT_EQ(res.copiedFiles, 7u);
    EXPECT_GT(res.copiedBytes, 0u);

    // 验证全部托管文件精确到达目标目录
    EXPECT_EQ(readMigrationTestFile(targetDir / L"config" / L"config.json"), cfgPayload);
    EXPECT_EQ(readMigrationTestFile(targetDir / L"clipboard" / L"clipboard.db"), clipPayload);
    EXPECT_EQ(readMigrationTestFile(targetDir / L"todo" / L"todo.db.json"), todoDbPayload);
    EXPECT_EQ(readMigrationTestFile(targetDir / L"todo" / L"todo.wal.jsonl"), todoWalPayload);
    EXPECT_EQ(readMigrationTestFile(targetDir / L"gestures" / L"profiles.json"), gesturePayload);
    EXPECT_EQ(readMigrationTestFile(targetDir / L"logs" / L"app.log"), logPayload);
    EXPECT_EQ(readMigrationTestFile(targetDir / L"feedback_history.json"), fbPayload);

    // 验证瞬态锁文件与非托管用户文件均未被复制
    std::error_code ec;
    EXPECT_FALSE(std::filesystem::exists(targetDir / L"config" / L"config.lock", ec));
    EXPECT_FALSE(std::filesystem::exists(targetDir / L"todo" / L"staging.tmp", ec));
    EXPECT_FALSE(std::filesystem::exists(targetDir / L"clipboard" / L"clipboard.shm", ec));
    EXPECT_FALSE(std::filesystem::exists(targetDir / L"logs" / L"worker.pid", ec));
    EXPECT_FALSE(std::filesystem::exists(targetDir / L"MyPersonalNotes.txt", ec));
    EXPECT_FALSE(std::filesystem::exists(targetDir / L"PersonalPhotos", ec));

    // 验证源目录托管条目已安全清理，但用户私人文件与源目录壳 100% 完好无损！
    EXPECT_FALSE(std::filesystem::exists(sourceDir / L"config", ec));
    EXPECT_FALSE(std::filesystem::exists(sourceDir / L"clipboard", ec));
    EXPECT_FALSE(std::filesystem::exists(sourceDir / L"todo", ec));
    EXPECT_FALSE(std::filesystem::exists(sourceDir / L"feedback_history.json", ec));
    EXPECT_EQ(readMigrationTestFile(sourceDir / L"MyPersonalNotes.txt"), "do not delete me");
    EXPECT_EQ(readMigrationTestFile(sourceDir / L"PersonalPhotos" / L"family.jpg"), "jpeg-bytes");

    // 验证 HKCU 隔离键已原子切换至新目标目录
    const auto ptr = DataDirMigrationManager::readCustomDataDirPointer(env.regSubKey);
    ASSERT_TRUE(ptr.has_value());
    EXPECT_EQ(_wcsicmp(ptr->c_str(), targetDir.c_str()), 0);

    // 验证结果文件落盘可读
    const auto persistedRes = DataDirMigrationManager::readResultFile(resultFile);
    ASSERT_TRUE(persistedRes.has_value());
    EXPECT_TRUE(persistedRes->ok);
    EXPECT_EQ(persistedRes->copiedFiles, 7u);

    // 验证纯白名单源目录在清理完毕变空后会自动回收源目录本身
    const auto pureSource = env.tempRoot / L"PureTools3000Source";
    const auto pureTarget = env.tempRoot / L"PureTools3000Target";
    writeMigrationTestFile(pureSource / L"config" / L"config.json", cfgPayload);
    DataDirMigrationJob pureJob{};
    pureJob.mode = "migrate";
    pureJob.sourceDir = pureSource;
    pureJob.targetDir = pureTarget;
    pureJob.cleanupSource = true;
    pureJob.waitForParent = false;
    pureJob.resultFilePath = env.tempRoot / L"pure_result.json";
    const auto pureRes = DataDirMigrationManager::executeMigrationJob(pureJob, env.regSubKey);
    ASSERT_TRUE(pureRes.ok);
    EXPECT_FALSE(std::filesystem::exists(pureSource, ec));
}

TEST(DataDirMigrationTest, ExecuteAdoptAndResetDefaultModes) {
    ScopedMigrationTestEnv env(L"AdoptReset");
    const auto sourceDir = env.tempRoot / L"Source";
    const auto adoptTarget = env.tempRoot / L"ExistingArchive";
    const auto missingCfgTarget = env.tempRoot / L"MissingConfigDir";
    const auto simDefaultDir = env.tempRoot / L"SimDefault";

    writeMigrationTestFile(sourceDir / L"config" / L"config.json", R"({"from":"source"})");
    writeMigrationTestFile(adoptTarget / L"config" / L"config.json", R"({"from":"archive"})");
    std::error_code ec;
    std::filesystem::create_directories(missingCfgTarget, ec);

    // 1. adopt 缺失 config/config.json 必须拒绝且不触碰 HKCU
    {
        DataDirMigrationJob badAdopt{};
        badAdopt.mode = "adopt";
        badAdopt.sourceDir = sourceDir;
        badAdopt.targetDir = missingCfgTarget;
        badAdopt.waitForParent = false;
        badAdopt.resultFilePath = env.tempRoot / L"bad_adopt.json";
        const auto res = DataDirMigrationManager::executeMigrationJob(badAdopt, env.regSubKey);
        EXPECT_FALSE(res.ok);
        EXPECT_EQ(res.errorCode, "adopt_config_missing");
        EXPECT_FALSE(DataDirMigrationManager::readCustomDataDirPointer(env.regSubKey).has_value());
    }

    // 2. adopt 有效已有数据目录 -> 仅切换 HKCU 指针，绝不改动源目录
    {
        DataDirMigrationJob goodAdopt{};
        goodAdopt.mode = "adopt";
        goodAdopt.sourceDir = sourceDir;
        goodAdopt.targetDir = adoptTarget;
        goodAdopt.cleanupSource = false;
        goodAdopt.waitForParent = false;
        goodAdopt.resultFilePath = env.tempRoot / L"good_adopt.json";
        const auto res = DataDirMigrationManager::executeMigrationJob(goodAdopt, env.regSubKey);
        ASSERT_TRUE(res.ok) << res.errorCode;
        const auto ptr = DataDirMigrationManager::readCustomDataDirPointer(env.regSubKey);
        ASSERT_TRUE(ptr.has_value());
        EXPECT_EQ(_wcsicmp(ptr->c_str(), adoptTarget.c_str()), 0);
        EXPECT_EQ(readMigrationTestFile(sourceDir / L"config" / L"config.json"), R"({"from":"source"})");
    }

    // 3. reset_default -> 复制回默认目录并删除 HKCU DataDir 指针
    {
        DataDirMigrationJob resetJob{};
        resetJob.mode = "reset_default";
        resetJob.sourceDir = adoptTarget;
        resetJob.targetDir = simDefaultDir;
        resetJob.cleanupSource = true;
        resetJob.waitForParent = false;
        resetJob.resultFilePath = env.tempRoot / L"reset_result.json";
        const auto res = DataDirMigrationManager::executeMigrationJob(resetJob, env.regSubKey);
        ASSERT_TRUE(res.ok) << res.errorCode;
        EXPECT_FALSE(DataDirMigrationManager::readCustomDataDirPointer(env.regSubKey).has_value());
        EXPECT_EQ(readMigrationTestFile(simDefaultDir / L"config" / L"config.json"), R"({"from":"archive"})");
        EXPECT_FALSE(std::filesystem::exists(adoptTarget / L"config", ec));
    }
}

TEST(DataDirMigrationTest, ExecuteMigrationAtomicRollbackOnLockedCriticalFile) {
    ScopedMigrationTestEnv env(L"Rollback");
    const auto oldCustomDir = env.tempRoot / L"OldCustom";
    const auto newTargetDir = env.tempRoot / L"NewTarget";
    writeMigrationTestFile(oldCustomDir / L"config" / L"config.json", R"({"critical":true})");
    writeMigrationTestFile(oldCustomDir / L"clipboard" / L"clipboard.db", "CLIPBOARD_BYTES");
    ASSERT_TRUE(DataDirMigrationManager::writeCustomDataDirPointer(oldCustomDir, env.regSubKey));

    // 以排他共享模式 (dwShareMode = 0) 锁定关键文件 config.json，触发关键文件复制失败
    HANDLE hExclusiveLock = CreateFileW(
        (oldCustomDir / L"config" / L"config.json").c_str(),
        GENERIC_READ | GENERIC_WRITE,
        0,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    ASSERT_NE(hExclusiveLock, INVALID_HANDLE_VALUE);

    DataDirMigrationJob job{};
    job.mode = "migrate";
    job.sourceDir = oldCustomDir;
    job.targetDir = newTargetDir;
    job.cleanupSource = true;
    job.waitForParent = false;
    job.resultFilePath = env.tempRoot / L"rollback_result.json";

    const auto res = DataDirMigrationManager::executeMigrationJob(job, env.regSubKey);
    CloseHandle(hExclusiveLock);

    EXPECT_FALSE(res.ok);
    EXPECT_EQ(res.errorCode, "critical_copy_failed");

    // 关键原子性断言：HKCU 指针仍严格指向旧目录，源目录全部文件毫发无损
    const auto ptr = DataDirMigrationManager::readCustomDataDirPointer(env.regSubKey);
    ASSERT_TRUE(ptr.has_value());
    EXPECT_EQ(_wcsicmp(ptr->c_str(), oldCustomDir.c_str()), 0);
    EXPECT_EQ(readMigrationTestFile(oldCustomDir / L"config" / L"config.json"), R"({"critical":true})");
    EXPECT_EQ(readMigrationTestFile(oldCustomDir / L"clipboard" / L"clipboard.db"), "CLIPBOARD_BYTES");
}

TEST(DataDirMigrationTest, JobAndResultSerializationSupportsUnicodePaths) {
    ScopedMigrationTestEnv env(L"UnicodeSerde");
    const auto jobFile = env.tempRoot / L"任务_job.json";
    const auto resultFile = env.tempRoot / L"结果_result.json";

    DataDirMigrationJob inJob{};
    inJob.mode = "migrate";
    inJob.sourceDir = env.tempRoot / L"源目录_中文";
    inJob.targetDir = env.tempRoot / L"目标目录_日本語_한글";
    inJob.parentPid = 12345;
    inJob.relaunchExe = env.tempRoot / L"Tools3000.exe";
    inJob.cleanupSource = true;
    inJob.waitForParent = false;
    inJob.resultFilePath = resultFile;

    ASSERT_TRUE(DataDirMigrationManager::writeJobFile(jobFile, inJob));
    const auto outJob = DataDirMigrationManager::readJobFile(jobFile);
    ASSERT_TRUE(outJob.has_value());
    EXPECT_EQ(outJob->mode, inJob.mode);
    EXPECT_EQ(outJob->sourceDir, inJob.sourceDir);
    EXPECT_EQ(outJob->targetDir, inJob.targetDir);
    EXPECT_EQ(outJob->parentPid, inJob.parentPid);
    EXPECT_EQ(outJob->relaunchExe, inJob.relaunchExe);
    EXPECT_EQ(outJob->cleanupSource, inJob.cleanupSource);
    EXPECT_EQ(outJob->waitForParent, inJob.waitForParent);
    EXPECT_EQ(outJob->resultFilePath, inJob.resultFilePath);
}

TEST(DataDirMigrationTest, RpcInspectAndGeneralSettingsContract) {
    ScopedMigrationTestEnv env(L"RpcContract");
    const auto tempDataDir = env.tempRoot / L"IsolatedAppData";
    std::error_code ec;
    std::filesystem::create_directories(tempDataDir / L"config", ec);
    SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", tempDataDir.c_str());

    struct RpcGuard {
        ~RpcGuard() {
            MessageBridge::instance().clearHandlers();
            ConfigManager::instance().shutdown();
        }
    } guard;

    ASSERT_TRUE(ConfigManager::instance().initialize(tempDataDir / L"config", "config.json"));
    auto& bridge = MessageBridge::instance();
    bridge.clearHandlers();
    bridge.registerBuiltinHandlers();
    tools3000::ui::registerDataDirMigrationRpcHandlers(nullptr, 0);

    // 1. general.getSettings 暴露全部 5 个数据目录状态字段
    const auto settings = bridge.invokeHandler("general.getSettings", nlohmann::json::object());
    EXPECT_TRUE(settings.contains("dataDirectory"));
    EXPECT_TRUE(settings.contains("defaultDataDirectory"));
    EXPECT_TRUE(settings.contains("isCustomDataDir"));
    EXPECT_TRUE(settings.contains("customDataDirFallbackActive"));
    EXPECT_TRUE(settings.contains("configuredCustomDataDirectory"));
    EXPECT_TRUE(settings["dataDirectory"].is_string());
    EXPECT_TRUE(settings["defaultDataDirectory"].is_string());
    EXPECT_TRUE(settings["isCustomDataDir"].is_boolean());
    EXPECT_TRUE(settings["customDataDirFallbackActive"].is_boolean());
    EXPECT_TRUE(settings["configuredCustomDataDirectory"].is_string());

    // 2. system.inspectDataDirTarget JSON 契约完整校验
    const auto validTarget = env.tempRoot / L"RpcValidTarget";
    const auto okResp = bridge.invokeHandler("system.inspectDataDirTarget", {
        {"path", WinUtils::pathToUtf8(validTarget)},
        {"resetToDefault", false},
    });
    for (const char* key : {
             "ok", "reason", "reasonMessage", "currentDir", "rawTargetDir",
             "effectiveTargetDir", "adoptDir", "hasExistingData", "requiresSubdir",
             "canAdopt", "canMigrate", "sourceBytes", "targetFreeBytes"}) {
        EXPECT_TRUE(okResp.contains(key)) << "Missing JSON contract key: " << key;
    }
    EXPECT_TRUE(okResp.value("ok", false)) << okResp.dump();
    EXPECT_TRUE(okResp.value("canMigrate", false));

    const auto uncResp = bridge.invokeHandler("system.inspectDataDirTarget", {
        {"path", R"(\\server\share\Tools3000)"},
    });
    EXPECT_FALSE(uncResp.value("ok", true));
    EXPECT_EQ(uncResp.value("reason", ""), "unc_network_path");
}
