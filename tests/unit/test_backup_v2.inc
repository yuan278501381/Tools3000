// ─────────────────────────────────────────────────────────────────────────────
// test_backup_v2.inc — 统一 .t3kpack v2 全量可配置备份与兼容引擎单元测试
// (供 test_core_suite.cpp 引入，严格隔离临时目录，不污染用户真实配置目录)
// ─────────────────────────────────────────────────────────────────────────────

#include "clipboard/ClipboardRustFfi.h"
#include "core/backup/BackupCrypto.h"
#include "core/backup/BackupMergeCompat.h"
#include "core/backup/BackupTransport.h"
#include "core/backup/ConfigBackupService.h"

namespace {

std::filesystem::path makeBackupV2TempDir(const wchar_t* tag) {
    wchar_t tmpRoot[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tmpRoot);
    const std::filesystem::path dir =
        std::filesystem::path(tmpRoot) /
        (std::wstring(L"Tools3000_BackupV2_") + tag + L"_" +
         std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::remove_all(dir, ec);
    std::filesystem::create_directories(dir, ec);
    return dir;
}

struct ScopedTempDirCleanup {
    std::filesystem::path dir;
    ~ScopedTempDirCleanup() {
        std::error_code ec;
        std::filesystem::remove_all(dir, ec);
    }
};

std::string readTextFileAll(const std::filesystem::path& p) {
    std::ifstream ifs(p, std::ios::binary);
    if (!ifs) return {};
    return std::string((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
}

tools3000::core::backup::ClipboardBackupProvider makeMockClipboardProvider(
    nlohmann::json* outLastImportedPayload = nullptr,
    tools3000::core::backup::BackupScope* outLastImportScope = nullptr) {
    using tools3000::core::backup::BackupScope;
    using tools3000::core::backup::ClipboardBackupProvider;

    ClipboardBackupProvider provider{};
    provider.exportSnapshot = [](const BackupScope& scope, nlohmann::json& outPayload, std::string&) -> bool {
        nlohmann::json entries = nlohmann::json::array();
        int cText = 0;
        int cColor = 0;
        int cImage = 0;
        int cFile = 0;
        if (scope.clipboardText) {
            entries.push_back({
                {"kind", "text"},
                {"text", "Hello Tools3000 Backup V2"},
                {"pinned", true},
                {"groupId", "grp_1"},
            });
            ++cText;
        }
        if (scope.clipboardColor) {
            entries.push_back({
                {"kind", "color"},
                {"text", "#10B981"},
                {"colorHex", "#10B981"},
                {"pinned", false},
            });
            ++cColor;
        }
        if (scope.clipboardImage) {
            entries.push_back({
                {"kind", "image"},
                {"imageExt", "png"},
                {"imageBase64", "iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB"},
                {"imageWidth", 1},
                {"imageHeight", 1},
            });
            ++cImage;
        }
        if (scope.clipboardFile) {
            entries.push_back({
                {"kind", "files"},
                {"text", "D:\\SecretProject\\large_archive.zip"},
            });
            ++cFile;
        }
        outPayload = {
            {"version", 1},
            {"groups", nlohmann::json::array({{{"id", "grp_1"}, {"name", "Work"}, {"createdAt", 1000}}})},
            {"counts", {
                {"text", cText},
                {"color", cColor},
                {"image", cImage},
                {"file", cFile},
                {"skippedImages", 0},
            }},
            {"entries", std::move(entries)},
        };
        return true;
    };

    provider.importSnapshot = [outLastImportedPayload, outLastImportScope](
                                  const BackupScope& scope,
                                  const nlohmann::json& payload,
                                  int& outImportedCount,
                                  std::string&) -> bool {
        if (outLastImportedPayload) *outLastImportedPayload = payload;
        if (outLastImportScope) *outLastImportScope = scope;
        int imported = 0;
        if (payload.is_object() && payload.contains("entries") && payload["entries"].is_array()) {
            for (const auto& e : payload["entries"]) {
                const std::string k = e.value("kind", "");
                if ((k == "text" && scope.clipboardText) ||
                    (k == "color" && scope.clipboardColor) ||
                    (k == "image" && scope.clipboardImage) ||
                    ((k == "files" || k == "file") && scope.clipboardFile)) {
                    ++imported;
                }
            }
        }
        outImportedCount = imported;
        return true;
    };
    return provider;
}

}  // namespace

TEST(BackupPackV2Test, FullPackAndSelectiveRestoreWithTodoWalAndClipboardProvider) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"full_selective");
    ScopedTempDirCleanup cleanup{root};

    const auto dataDir = root / L"app_data";
    const auto cfgFile = dataDir / L"config" / L"config.json";
    const auto luaFile = dataDir / L"gestures" / L"scripts" / L"flow.lua";
    const auto todoDir = dataDir / L"todo";
    const auto todoSnap = todoDir / L"todo.db.json";
    const auto todoWal = todoDir / L"todo.wal.jsonl";

    std::error_code ec;
    std::filesystem::create_directories(cfgFile.parent_path(), ec);
    std::filesystem::create_directories(luaFile.parent_path(), ec);
    std::filesystem::create_directories(todoDir, ec);

    const nlohmann::json originalCfg = {
        {"general", {{"language", "zh-CN"}, {"theme", "dark"}}},
        {"hotkeys", {{"Toggle Search", "Alt+Space"}}},
        {"backup", {{"s3SecretKeyEnc", "dpapi:v1:MUST_NEVER_LEAK"}}},
        {"update", {{"lastCheckTs", 123456}}},
    };
    { std::ofstream(cfgFile, std::ios::binary) << originalCfg.dump(2); }
    { std::ofstream(luaFile, std::ios::binary) << "return 'lua_v2_script'"; }

    // 写入基础 Todo 快照 + 涵盖核心 WAL Op 的增量日志，验证导出时 100% 精确重放
    const nlohmann::json baseTodoDb = {
        {"schema_version", 2},
        {"groups", nlohmann::json::array({
            {{"id", "grp_old"}, {"name", "OldGroup"}, {"collapsed", false}},
        })},
        {"lists", nlohmann::json::array({
            {{"id", "list_1"}, {"name", "Sprint"}, {"group_id", "grp_old"}},
        })},
        {"tasks", nlohmann::json::array({
            {{"id", "task_1"}, {"list_id", "list_1"}, {"title", "Initial Title"}, {"completed", false}},
            {{"id", "task_2"}, {"list_id", "list_1"}, {"title", "To Be Deleted"}, {"completed", false}},
        })},
        {"view_prefs", nlohmann::json::object()},
    };
    { std::ofstream(todoSnap, std::ios::binary) << baseTodoDb.dump(2); }
    {
        std::ofstream wal(todoWal, std::ios::binary);
        wal << nlohmann::json{{"op", "upsert_task"}, {"task", {{"id", "task_1"}, {"list_id", "list_1"}, {"title", "Updated Via WAL"}, {"completed", true}}}}.dump() << "\n";
        wal << nlohmann::json{{"op", "delete_task"}, {"task_id", "task_2"}}.dump() << "\n";
        wal << nlohmann::json{{"op", "upsert_task"}, {"task", {{"id", "task_3"}, {"list_id", "tasks"}, {"title", "New WAL Task"}, {"important", true}}}}.dump() << "\n";
        wal << nlohmann::json{{"op", "upsert_group"}, {"group", {{"id", "grp_live"}, {"name", "ActiveGroup"}, {"collapsed", true}}}}.dump() << "\n";
        wal << nlohmann::json{{"op", "delete_group"}, {"group_id", "grp_old"}}.dump() << "\n";
        wal << nlohmann::json{{"op", "upsert_list"}, {"list", {{"id", "list_2"}, {"name", "Backlog"}, {"group_id", "grp_live"}}}}.dump() << "\n";
        wal << nlohmann::json{{"op", "upsert_view_pref"}, {"view_id", "my_day"}, {"pref", {{"theme_id", "art:aurora"}, {"sort_by", "importance"}, {"sort_asc", false}}}}.dump() << "\n";
    }

    nlohmann::json lastImportedClip;
    BackupScope lastImportScope{};
    const auto mockClip = makeMockClipboardProvider(&lastImportedClip, &lastImportScope);

    BackupScope exportScope{};
    exportScope.includeSettings = true;
    exportScope.includeGestureScripts = true;
    exportScope.includeTodo = true;
    exportScope.includeClipboard = true;
    exportScope.clipboardText = true;
    exportScope.clipboardColor = true;
    exportScope.clipboardImage = true;
    exportScope.clipboardFile = true;

    const auto packPath = root / L"full_export.t3kpack";
    const auto expRes = ConfigBackupService::exportLocalPackage(
        packPath, exportScope, false, "", originalCfg, dataDir, &mockClip);
    ASSERT_TRUE(expRes.success) << expRes.errorCode;
    ASSERT_TRUE(std::filesystem::is_regular_file(packPath, ec));

    // 校验导出前摘要预览完全准确且不泄露 /backup 凭据
    BackupPackageSummary summary{};
    std::string inspectErr;
    ASSERT_TRUE(ConfigBackupService::inspectLocalPackageFile(packPath, "", summary, inspectErr)) << inspectErr;
    EXPECT_EQ(summary.format, kBackupFormatV2);
    EXPECT_EQ(summary.schemaVersion, kBackupSchemaVersion);
    EXPECT_FALSE(summary.encrypted);
    EXPECT_TRUE(summary.hasSettings);
    EXPECT_EQ(summary.gestureScriptCount, 1);
    EXPECT_TRUE(summary.hasTodo);
    EXPECT_EQ(summary.todoTaskCount, 2);
    EXPECT_EQ(summary.todoListCount, 2);
    EXPECT_EQ(summary.todoGroupCount, 1);
    EXPECT_TRUE(summary.hasClipboard);
    EXPECT_EQ(summary.clipboardCounts.text, 1);
    EXPECT_EQ(summary.clipboardCounts.color, 1);
    EXPECT_EQ(summary.clipboardCounts.image, 1);
    EXPECT_EQ(summary.clipboardCounts.file, 1);

    const std::string rawPackText = readTextFileAll(packPath);
    EXPECT_EQ(rawPackText.find("MUST_NEVER_LEAK"), std::string::npos);

    // 破坏本机数据，准备选择性恢复验证
    { std::ofstream(cfgFile, std::ios::binary | std::ios::trunc) << R"({"general":{"theme":"corrupted"}})"; }
    std::filesystem::remove(luaFile, ec);
    { std::ofstream(todoSnap, std::ios::binary | std::ios::trunc) << R"({"schema_version":2,"groups":[],"lists":[],"tasks":[],"view_prefs":{}})"; }
    { std::ofstream(todoWal, std::ios::binary | std::ios::trunc) << R"({"op":"upsert_task","task":{"id":"stale","title":"Stale"}})" << "\n"; }

    // 选择性恢复 A：仅恢复 To Do，确认不改动 config.json、留存 todo pre-restore 备份、清空 WAL、触发重载回调
    int todoReloadCalls = 0;
    TodoReloadCallback todoCb{};
    todoCb.onTodoRestored = [&todoReloadCalls]() { ++todoReloadCalls; };

    BackupScope todoOnlyScope{};
    todoOnlyScope.includeSettings = false;
    todoOnlyScope.includeGestureScripts = false;
    todoOnlyScope.includeTodo = true;
    todoOnlyScope.includeClipboard = false;

    const auto impTodoRes = ConfigBackupService::importLocalPackage(
        packPath, todoOnlyScope, "", cfgFile, dataDir, nlohmann::json::object(), &mockClip, &todoCb);
    ASSERT_TRUE(impTodoRes.success) << impTodoRes.errorCode;
    EXPECT_EQ(impTodoRes.restoredTodoTasks, 2);
    EXPECT_EQ(todoReloadCalls, 1);
    EXPECT_FALSE(impTodoRes.preRestoreTodoBackupPath.empty());
    EXPECT_TRUE(std::filesystem::exists(
        tools3000::core::WinUtils::utf8ToWstring(impTodoRes.preRestoreTodoBackupPath), ec));
    // 未勾选设置项时，config.json 保持原状
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(cfgFile))["general"]["theme"].get<std::string>(), "corrupted");
    // WAL 必须已清空，todo.db.json 包含重放后的最新状态
    EXPECT_TRUE(readTextFileAll(todoWal).empty());
    const auto restoredTodo = nlohmann::json::parse(readTextFileAll(todoSnap));
    ASSERT_EQ(restoredTodo["tasks"].size(), 2u);
    EXPECT_EQ(restoredTodo["tasks"][0]["title"].get<std::string>(), "Updated Via WAL");
    EXPECT_EQ(restoredTodo["tasks"][1]["id"].get<std::string>(), "task_3");
    EXPECT_EQ(restoredTodo["lists"][0]["group_id"].get<std::string>(), "");
    EXPECT_EQ(restoredTodo["view_prefs"]["my_day"]["theme_id"].get<std::string>(), "art:aurora");

    // 选择性恢复 B：恢复设置 + Lua 脚本 + 仅文本/颜色剪贴板，校验留存 config pre-restore 且保护本机 /backup 子树
    BackupScope selectiveScope{};
    selectiveScope.includeSettings = true;
    selectiveScope.includeGestureScripts = true;
    selectiveScope.includeTodo = false;
    selectiveScope.includeClipboard = true;
    selectiveScope.clipboardText = true;
    selectiveScope.clipboardColor = true;
    selectiveScope.clipboardImage = false;
    selectiveScope.clipboardFile = false;

    const nlohmann::json localCredKeep = {
        {"provider", "s3"},
        {"s3SecretKeyEnc", "dpapi:v1:LOCAL_MACHINE_CRED_KEEP"},
    };
    const auto impSelRes = ConfigBackupService::importLocalPackage(
        packPath, selectiveScope, "", cfgFile, dataDir, localCredKeep, &mockClip, &todoCb);
    ASSERT_TRUE(impSelRes.success) << impSelRes.errorCode;
    EXPECT_FALSE(impSelRes.preRestoreBackupPath.empty());
    EXPECT_TRUE(std::filesystem::exists(
        tools3000::core::WinUtils::utf8ToWstring(impSelRes.preRestoreBackupPath), ec));
    EXPECT_EQ(impSelRes.restoredGestureScripts, 1);
    EXPECT_EQ(impSelRes.restoredClipboardItems, 2);
    EXPECT_EQ(todoReloadCalls, 1);  // 本次未恢复 To Do，不应重复触发回调
    EXPECT_TRUE(lastImportScope.clipboardText);
    EXPECT_TRUE(lastImportScope.clipboardColor);
    EXPECT_FALSE(lastImportScope.clipboardImage);
    EXPECT_FALSE(lastImportScope.clipboardFile);

    const auto restoredCfg = nlohmann::json::parse(readTextFileAll(cfgFile));
    EXPECT_EQ(restoredCfg["general"]["theme"].get<std::string>(), "dark");
    EXPECT_EQ(restoredCfg["backup"]["s3SecretKeyEnc"].get<std::string>(), "dpapi:v1:LOCAL_MACHINE_CRED_KEEP");
    EXPECT_EQ(readTextFileAll(luaFile), "return 'lua_v2_script'");
}

TEST(BackupPackV2Test, ClipboardTextAndColorOnlyHasZeroImageOrFileLeakage) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"clip_no_leak");
    ScopedTempDirCleanup cleanup{root};

    const auto mockClip = makeMockClipboardProvider();
    BackupScope scope{};
    scope.includeSettings = true;
    scope.includeGestureScripts = false;
    scope.includeTodo = false;
    scope.includeClipboard = true;
    scope.clipboardText = true;
    scope.clipboardColor = true;
    scope.clipboardImage = false;
    scope.clipboardFile = false;

    const nlohmann::json cfg = {{"general", {{"theme", "light"}}}};
    const auto packPath = root / L"text_color_only.t3kpack";
    const auto res = ConfigBackupService::exportLocalPackage(
        packPath, scope, false, "", cfg, root, &mockClip);
    ASSERT_TRUE(res.success) << res.errorCode;

    BackupPackageSummary summary{};
    std::string err;
    ASSERT_TRUE(ConfigBackupService::inspectLocalPackageFile(packPath, "", summary, err)) << err;
    EXPECT_EQ(summary.clipboardCounts.text, 1);
    EXPECT_EQ(summary.clipboardCounts.color, 1);
    EXPECT_EQ(summary.clipboardCounts.image, 0);
    EXPECT_EQ(summary.clipboardCounts.file, 0);

    const std::string packText = readTextFileAll(packPath);
    EXPECT_NE(packText.find("Hello Tools3000 Backup V2"), std::string::npos);
    EXPECT_NE(packText.find("#10B981"), std::string::npos);
    EXPECT_EQ(packText.find("imageBase64"), std::string::npos);
    EXPECT_EQ(packText.find("large_archive.zip"), std::string::npos);
}

TEST(BackupPackV2Test, EncryptedPackageRejectsWrongPassphraseAndTamperedPayloads) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"crypto_guard");
    ScopedTempDirCleanup cleanup{root};

    const nlohmann::json cfg = {{"general", {{"language", "en-US"}, {"theme", "dark"}}}};
    BackupScope scope{};
    scope.includeSettings = true;
    scope.includeGestureScripts = false;
    scope.includeTodo = false;
    scope.includeClipboard = false;

    // 1. 加密 .enc.t3kpack 导出 + 无口令探测 + 错口令拒绝 + 篡改密文拒绝
    const auto encPath = root / L"secret.enc.t3kpack";
    const auto expRes = ConfigBackupService::exportLocalPackage(
        encPath, scope, true, "UltraStrong#2026", cfg, root);
    ASSERT_TRUE(expRes.success) << expRes.errorCode;

    BackupPackageSummary probeSummary{};
    std::string err;
    ASSERT_TRUE(ConfigBackupService::inspectLocalPackageFile(encPath, "", probeSummary, err)) << err;
    EXPECT_TRUE(probeSummary.encrypted);
    EXPECT_TRUE(probeSummary.requiresPassphrase);

    BackupPackageSummary wrongSummary{};
    EXPECT_FALSE(ConfigBackupService::inspectLocalPackageFile(encPath, "WrongPass", wrongSummary, err));
    EXPECT_EQ(err, "decrypt_auth_failed");

    BackupPackageSummary okSummary{};
    ASSERT_TRUE(ConfigBackupService::inspectLocalPackageFile(encPath, "UltraStrong#2026", okSummary, err)) << err;
    EXPECT_TRUE(okSummary.encrypted);
    EXPECT_FALSE(okSummary.requiresPassphrase);
    EXPECT_TRUE(okSummary.hasSettings);

    auto tamperedEnc = nlohmann::json::parse(readTextFileAll(encPath));
    std::string ct = tamperedEnc["ciphertext"].get<std::string>();
    ASSERT_FALSE(ct.empty());
    ct[0] = (ct[0] == 'X') ? 'Y' : 'X';
    tamperedEnc["ciphertext"] = ct;
    ExtractedBackupPackage tamperedPkg{};
    EXPECT_FALSE(ConfigBackupService::verifyAndExtractPackage(
        tamperedEnc.dump(), "UltraStrong#2026", tamperedPkg, err));
    EXPECT_EQ(err, "decrypt_auth_failed");

    // 2. 明文 .t3kpack 篡改载荷后 SHA-256 校验严格拒绝
    const auto plainPath = root / L"plain.t3kpack";
    ASSERT_TRUE(ConfigBackupService::exportLocalPackage(plainPath, scope, false, "", cfg, root).success);
    auto tamperedPlain = nlohmann::json::parse(readTextFileAll(plainPath));
    tamperedPlain["payload"]["config"]["general"]["theme"] = "hijacked";
    EXPECT_FALSE(ConfigBackupService::verifyAndExtractPackage(
        tamperedPlain.dump(), "", tamperedPkg, err));
    EXPECT_EQ(err, "checksum_mismatch");
}

TEST(BackupPackV2Test, BackwardCompatibilityWithLegacyV1T3kbakAndRawConfigJson) {
    using namespace tools3000::core::backup;

    // 文件名分类辅助函数兼容 v2 .t3kpack / v1 .t3kbak / .json
    EXPECT_TRUE(isManagedBackupFileName("tools3000-backup-20261216-120000.t3kpack"));
    EXPECT_TRUE(isManagedBackupFileName("tools3000-backup-20261216-120000.enc.t3kpack"));
    EXPECT_TRUE(isManagedBackupFileName("tools3000-backup-20260901-080000.t3kbak"));
    EXPECT_TRUE(isManagedBackupFileName("tools3000-backup-20260901-080000.enc.t3kbak"));
    EXPECT_TRUE(isManagedBackupFileName("tools3000-backup-20260801-080000.json"));
    EXPECT_FALSE(isManagedBackupFileName("../tools3000-backup-evil.t3kpack"));
    EXPECT_TRUE(isEncryptedBackupFileName("tools3000-backup-20261216-120000.enc.t3kpack"));
    EXPECT_TRUE(isEncryptedBackupFileName("tools3000-backup-20260901-080000.enc.t3kbak"));
    EXPECT_FALSE(isEncryptedBackupFileName("tools3000-backup-20261216-120000.t3kpack"));

    const auto root = makeBackupV2TempDir(L"legacy_compat");
    ScopedTempDirCleanup cleanup{root};
    const auto dataDir = root / L"data";
    const auto cfgFile = dataDir / L"config" / L"config.json";
    std::error_code ec;
    std::filesystem::create_directories(cfgFile.parent_path(), ec);
    { std::ofstream(cfgFile, std::ios::binary) << R"({"general":{"theme":"before_import"}})"; }

    // 1. 构造 v1 历史 .enc.t3kbak 快照并验证无缝解密还原
    const nlohmann::json v1Payload = {
        {"config", {{"general", {{"theme", "v1_dark"}, {"language", "zh-CN"}}}}},
        {"customGestureScripts", {{"legacy_hook.lua", "return 42"}}},
    };
    const nlohmann::json v1Doc = {
        {"format", kBackupFormatV1},
        {"schemaVersion", kLegacyBackupSchemaVersion},
        {"encrypted", false},
        {"appVersion", "1.6.0"},
        {"exportedAt", "2026-09-01T10:00:00Z"},
        {"machineName", "LegacyPC"},
        {"sha256", BackupCrypto::sha256Hex(v1Payload.dump())},
        {"payload", v1Payload},
    };
    std::string v1EncBytes;
    std::string err;
    ASSERT_TRUE(BackupCrypto::encryptEnvelope(v1Doc.dump(), "LegacyPass#1", v1EncBytes, err)) << err;
    const auto v1File = root / L"old_snapshot.enc.t3kbak";
    { std::ofstream(v1File, std::ios::binary) << v1EncBytes; }

    BackupPackageSummary v1Sum{};
    ASSERT_TRUE(ConfigBackupService::inspectLocalPackageFile(v1File, "LegacyPass#1", v1Sum, err)) << err;
    EXPECT_EQ(v1Sum.format, kBackupFormatV1);
    EXPECT_EQ(v1Sum.schemaVersion, 1);
    EXPECT_TRUE(v1Sum.encrypted);
    EXPECT_TRUE(v1Sum.hasSettings);
    EXPECT_EQ(v1Sum.gestureScriptCount, 1);

    BackupScope restoreScope{};
    restoreScope.includeSettings = true;
    restoreScope.includeGestureScripts = true;
    const nlohmann::json localCreds = {{"provider", "folder"}, {"folderPath", "C:\\Sync"}};
    const auto impV1 = ConfigBackupService::importLocalPackage(
        v1File, restoreScope, "LegacyPass#1", cfgFile, dataDir, localCreds);
    ASSERT_TRUE(impV1.success) << impV1.errorCode;
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(cfgFile))["general"]["theme"].get<std::string>(), "v1_dark");
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(cfgFile))["backup"]["folderPath"].get<std::string>(), "C:\\Sync");
    EXPECT_EQ(readTextFileAll(dataDir / L"gestures" / L"scripts" / L"legacy_hook.lua"), "return 42");

    // 2. 构造旧版裸 config.json（无 format 信封）并验证无缝识别与安全导入
    const auto rawCfgFile = root / L"legacy_raw_config.json";
    const nlohmann::json rawCfg = {
        {"general", {{"theme", "raw_light"}, {"language", "ja-JP"}}},
        {"hotkeys", {{"Toggle Clipboard", "Alt+V"}}},
        {"backup", {{"s3SecretKeyEnc", "dpapi:v1:FOREIGN_SECRET_MUST_DROP"}}},
    };
    { std::ofstream(rawCfgFile, std::ios::binary) << rawCfg.dump(2); }

    BackupPackageSummary rawSum{};
    ASSERT_TRUE(ConfigBackupService::inspectLocalPackageFile(rawCfgFile, "", rawSum, err)) << err;
    EXPECT_EQ(rawSum.format, kLegacyConfigJsonFormat);
    EXPECT_EQ(rawSum.schemaVersion, 0);
    EXPECT_TRUE(rawSum.hasSettings);

    const auto impRaw = ConfigBackupService::importLocalPackage(
        rawCfgFile, restoreScope, "", cfgFile, dataDir, localCreds);
    ASSERT_TRUE(impRaw.success) << impRaw.errorCode;
    const auto afterRaw = nlohmann::json::parse(readTextFileAll(cfgFile));
    EXPECT_EQ(afterRaw["general"]["theme"].get<std::string>(), "raw_light");
    EXPECT_EQ(afterRaw["backup"]["folderPath"].get<std::string>(), "C:\\Sync");
    EXPECT_FALSE(afterRaw["backup"].contains("s3SecretKeyEnc"));

    // 3. 无关垃圾 JSON 必须被严格拒绝
    ExtractedBackupPackage junkPkg{};
    EXPECT_FALSE(ConfigBackupService::verifyAndExtractPackage(R"({"unrelated":123})", "", junkPkg, err));
    EXPECT_EQ(err, "unsupported_backup_schema");
}

TEST(BackupPackV2Test, CloudFolderBackupV2UsesT3kpackExtensionAndPreservesLocalCredentials) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"cloud_v2_folder");
    ScopedTempDirCleanup cleanup{root};
    const auto dataDir = root / L"app_data";
    const auto cfgFile = dataDir / L"config" / L"config.json";
    const auto syncDir = root / L"CloudSync";
    std::error_code ec;
    std::filesystem::create_directories(cfgFile.parent_path(), ec);

    const nlohmann::json cfg = {
        {"general", {{"theme", "nord"}}},
        {"backup", {{"webdavPasswordEnc", "dpapi:v1:KEEP_LOCAL"}}},
    };
    { std::ofstream(cfgFile, std::ios::binary) << cfg.dump(2); }

    ResolvedBackupConfig resolved{};
    resolved.settings.provider = BackupProviderType::Folder;
    resolved.settings.folderPath = tools3000::core::WinUtils::wstringToUtf8(syncDir.wstring());
    resolved.settings.encryptionEnabled = true;
    resolved.encryptionPassphrase = "CloudPass#V2";
    resolved.settings.scope.includeSettings = true;
    resolved.settings.scope.includeGestureScripts = true;
    resolved.settings.scope.includeTodo = false;
    resolved.settings.scope.includeClipboard = true;
    resolved.settings.scope.clipboardText = true;
    resolved.settings.scope.clipboardColor = false;
    resolved.settings.scope.clipboardImage = false;
    resolved.settings.scope.clipboardFile = false;

    const auto mockClip = makeMockClipboardProvider();
    const auto bRes = ConfigBackupService::backupWithConfig(resolved, cfg, dataDir, &mockClip);
    ASSERT_TRUE(bRes.success) << bRes.errorCode;
    EXPECT_NE(bRes.snapshotName.find(kEncryptedBackupFileExtension), std::string::npos);

    const auto lRes = ConfigBackupService::listWithConfig(resolved);
    ASSERT_TRUE(lRes.success) << lRes.errorCode;
    ASSERT_EQ(lRes.snapshots.size(), 1u);
    EXPECT_TRUE(lRes.snapshots[0].encrypted);

    { std::ofstream(cfgFile, std::ios::binary | std::ios::trunc) << R"({"general":{"theme":"wiped"}})"; }
    const nlohmann::json localCredKeep = {{"webdavPasswordEnc", "dpapi:v1:LOCAL_PRESERVED"}};
    const auto rRes = ConfigBackupService::restoreWithConfig(
        resolved, lRes.snapshots[0].id, "", cfgFile, dataDir, localCredKeep, nullptr, &mockClip, nullptr);
    ASSERT_TRUE(rRes.success) << rRes.errorCode;
    EXPECT_EQ(rRes.restoredClipboardItems, 1);
    EXPECT_FALSE(rRes.preRestoreBackupPath.empty());

    const auto finalCfg = nlohmann::json::parse(readTextFileAll(cfgFile));
    EXPECT_EQ(finalCfg["general"]["theme"].get<std::string>(), "nord");
    EXPECT_EQ(finalCfg["backup"]["webdavPasswordEnc"].get<std::string>(), "dpapi:v1:LOCAL_PRESERVED");
}

TEST(BackupPackV2Test, RealRustClipboardFfiEndToEndEncryptedPackAndRestore) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"rust_clip_ffi_e2e");
    ScopedTempDirCleanup cleanup{root};

    struct RustClipShutdownGuard {
        ~RustClipShutdownGuard() { t3k_clip_shutdown(); }
    } shutdownGuard;

    const auto srcClipDir = root / L"clip_src";
    const auto dstClipDir = root / L"clip_dst";
    const auto dataDir = root / L"app_data";
    const auto cfgFile = dataDir / L"config" / L"config.json";
    std::error_code ec;
    std::filesystem::create_directories(srcClipDir / L"blobs", ec);
    std::filesystem::create_directories(dstClipDir / L"blobs", ec);
    std::filesystem::create_directories(cfgFile.parent_path(), ec);

    // 写入真实测试图片 blob 到源剪贴板目录
    const std::string pngBytes("\x89PNG\r\n\x1a\nRUST_FFI_BACKUP_E2E_IMAGE", 34);
    { std::ofstream(srcClipDir / L"blobs" / L"shot_01.png", std::ios::binary) << pngBytes; }

    const std::string srcClipUtf8 = tools3000::core::WinUtils::wstringToUtf8(srcClipDir.wstring());
    const std::string dstClipUtf8 = tools3000::core::WinUtils::wstringToUtf8(dstClipDir.wstring());
    ASSERT_EQ(t3k_clip_init(srcClipUtf8.c_str()), 1);

    const uint64_t idText = t3k_clip_add_item(0, "Real Rust FFI Text Entry", "", 0, 0, "", "Code.exe", 0, 200, 30, "", "");
    const uint64_t idColor = t3k_clip_add_item(0, "#3B82F6", "", 0, 0, "", "Figma.exe", 0, 200, 30, "", "");
    const uint64_t idImg = t3k_clip_add_item(1, "", "shot_01.png", 640, 480, "ffi_img_hash_1", "Snip.exe", pngBytes.size(), 200, 30, "", "");
    const uint64_t idFile = t3k_clip_add_item(2, "C:\\Dummy\\no_read_needed.iso", "", 0, 0, "", "explorer.exe", 0, 200, 30, "", "");
    ASSERT_GT(idText, 0u);
    ASSERT_GT(idColor, 0u);
    ASSERT_GT(idImg, 0u);
    ASSERT_GT(idFile, 0u);
    ASSERT_EQ(t3k_clip_toggle_pin(idColor), 1);

    char* grpRaw = t3k_clip_create_group("FFI Group");
    ASSERT_NE(grpRaw, nullptr);
    const std::string grpId = nlohmann::json::parse(grpRaw).value("id", "");
    t3k_clipboard_free_string(grpRaw);
    ASSERT_FALSE(grpId.empty());
    EXPECT_EQ(t3k_clip_set_items_group(&idText, 1, grpId.c_str()), 1u);

    ClipboardBackupProvider realFfiProvider{};
    realFfiProvider.exportSnapshot = [](const BackupScope& scope, nlohmann::json& outJson, std::string& outErr) -> bool {
        char* raw = t3k_clipboard_export_filtered_json(
            scope.clipboardText ? 1 : 0,
            scope.clipboardColor ? 1 : 0,
            scope.clipboardImage ? 1 : 0,
            scope.clipboardFile ? 1 : 0,
            static_cast<uint64_t>(scope.clipboardMaxImageKb) * 1024ull,
            static_cast<uint64_t>(scope.clipboardMaxTotalImageMb) * 1024ull * 1024ull,
            static_cast<uint32_t>(scope.clipboardMaxItems));
        if (!raw) {
            outErr = "ffi_export_null";
            return false;
        }
        outJson = nlohmann::json::parse(raw);
        t3k_clipboard_free_string(raw);
        return true;
    };
    realFfiProvider.importSnapshot = [](const BackupScope& scope, const nlohmann::json& payload, int& outCount, std::string& outErr) -> bool {
        const std::string dumped = payload.dump();
        char* errRaw = nullptr;
        const int32_t count = t3k_clipboard_import_filtered_json(
            dumped.c_str(),
            scope.clipboardText ? 1 : 0,
            scope.clipboardColor ? 1 : 0,
            scope.clipboardImage ? 1 : 0,
            scope.clipboardFile ? 1 : 0,
            &errRaw);
        if (errRaw) {
            outErr.assign(errRaw);
            t3k_clipboard_free_string(errRaw);
        }
        if (count < 0) return false;
        outCount = static_cast<int>(count);
        return true;
    };

    // 导出加密 .enc.t3kpack（勾选全部 4 类剪贴板内容）
    BackupScope fullScope{};
    fullScope.includeSettings = true;
    fullScope.includeGestureScripts = false;
    fullScope.includeTodo = false;
    fullScope.includeClipboard = true;
    fullScope.clipboardText = true;
    fullScope.clipboardColor = true;
    fullScope.clipboardImage = true;
    fullScope.clipboardFile = true;

    const auto packPath = root / L"ffi_roundtrip.enc.t3kpack";
    const nlohmann::json cfg = {{"general", {{"theme", "dark"}}}};
    const auto expRes = ConfigBackupService::exportLocalPackage(
        packPath, fullScope, true, "RustFfiPass#2026", cfg, dataDir, &realFfiProvider);
    ASSERT_TRUE(expRes.success) << expRes.errorCode;
    EXPECT_EQ(expRes.summary.clipboardCounts.text, 1);
    EXPECT_EQ(expRes.summary.clipboardCounts.color, 1);
    EXPECT_EQ(expRes.summary.clipboardCounts.image, 1);
    EXPECT_EQ(expRes.summary.clipboardCounts.file, 1);

    // 切换 Rust 剪贴板内核至全新空目录并选择性恢复（仅 text + color + image，排除 file）
    t3k_clip_shutdown();
    ASSERT_EQ(t3k_clip_init(dstClipUtf8.c_str()), 1);

    BackupScope restoreScope = fullScope;
    restoreScope.clipboardFile = false;
    const auto impRes = ConfigBackupService::importLocalPackage(
        packPath, restoreScope, "RustFfiPass#2026", cfgFile, dataDir, nlohmann::json::object(), &realFfiProvider);
    ASSERT_TRUE(impRes.success) << impRes.errorCode;
    EXPECT_EQ(impRes.restoredClipboardItems, 3);

    char* statsRaw = t3k_clip_stats_json();
    ASSERT_NE(statsRaw, nullptr);
    const auto dstStats = nlohmann::json::parse(statsRaw);
    t3k_clipboard_free_string(statsRaw);
    EXPECT_EQ(dstStats.value("totalCount", 0), 3);
    EXPECT_EQ(dstStats.value("textCount", 0), 1);
    EXPECT_EQ(dstStats.value("colorCount", 0), 1);
    EXPECT_EQ(dstStats.value("imageCount", 0), 1);
    EXPECT_EQ(dstStats.value("filesCount", 0), 0);
    EXPECT_EQ(dstStats.value("pinnedCount", 0), 1);
    EXPECT_EQ(dstStats.value("groupCount", 0), 1);

    // 再次导入同一加密包，验证幂等去重：新增 0 条
    const auto impAgain = ConfigBackupService::importLocalPackage(
        packPath, restoreScope, "RustFfiPass#2026", cfgFile, dataDir, nlohmann::json::object(), &realFfiProvider);
    ASSERT_TRUE(impAgain.success) << impAgain.errorCode;
    EXPECT_EQ(impAgain.restoredClipboardItems, 0);
}

TEST(BackupPackV2Test, WorkflowsSuperPanelTextExpanderAndTranslateHistoryRoundtrip) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"wf_te_tr_roundtrip");
    ScopedTempDirCleanup cleanup{root};

    const auto dataDir = root / L"app_data";
    const auto cfgFile = dataDir / L"config" / L"config.json";
    const auto teFile = dataDir / L"config" / L"text_expander_rules.json";
    const auto trHistFile = dataDir / L"translate" / L"history.json";
    const auto trVocabFile = dataDir / L"translate" / L"vocab.json";

    std::error_code ec;
    std::filesystem::create_directories(cfgFile.parent_path(), ec);
    std::filesystem::create_directories(trHistFile.parent_path(), ec);

    const nlohmann::json originalCfg = {
        {"general", {{"language", "zh-CN"}, {"theme", "dark"}}},
        {"hotkeys", {{"Super Panel", "Ctrl+Alt+Space"}}},
        {"textExpander", {{"enabled", true}, {"restoreClipboard", true}}},
        {"workflows", {
            {"items", nlohmann::json::array({
                {{"id", "wf_1"}, {"name", "Clean PDF"}, {"enabled", true}, {"hotkey", "Ctrl+Shift+1"}},
                {{"id", "wf_2"}, {"name", "Decode URL"}, {"enabled", true}, {"hotkey", "Ctrl+Shift+2"}},
            })},
        }},
        {"backup", {{"s3SecretKeyEnc", "dpapi:v1:MUST_NOT_LEAK_AUX"}}},
    };
    const nlohmann::json originalTeRules = {
        {"version", 1},
        {"rules", nlohmann::json::array({
            {{"id", "r_1"}, {"trigger", ";mail"}, {"replacement", "dev@tools3000.local"}, {"enabled", true}},
            {{"id", "r_2"}, {"trigger", ";sig"}, {"replacement", "Best regards, Tools3000"}, {"enabled", true}},
        })},
    };
    const nlohmann::json originalTrHistory = {
        {"schemaVersion", 1},
        {"items", nlohmann::json::array({
            {{"id", 1}, {"timestampUnix", 1760000001}, {"sourceText", "hello"}, {"translatedText", "你好"}, {"sourceLang", "en"}, {"targetLang", "zh"}},
            {{"id", 2}, {"timestampUnix", 1760000002}, {"sourceText", "backup"}, {"translatedText", "备份"}, {"sourceLang", "en"}, {"targetLang", "zh"}},
        })},
    };
    const nlohmann::json originalTrVocab = {
        {"schemaVersion", 1},
        {"items", nlohmann::json::array({
            {{"id", 10}, {"createdAtUnix", 1760000003}, {"word", "resilient"}, {"phonetic", "/rɪˈzɪljənt/"}, {"translation", "有韧性的"}},
        })},
    };

    { std::ofstream(cfgFile, std::ios::binary) << originalCfg.dump(2); }
    { std::ofstream(teFile, std::ios::binary) << originalTeRules.dump(2); }
    { std::ofstream(trHistFile, std::ios::binary) << originalTrHistory.dump(2); }
    { std::ofstream(trVocabFile, std::ios::binary) << originalTrVocab.dump(2); }

    BackupScope scope{};
    scope.includeSettings = true;
    scope.includeGestureScripts = false;
    scope.includeTodo = false;
    scope.includeClipboard = false;

    // 1. 明文 .t3kpack v2 导出 -> 预览摘要校验 -> 篡改原文件 -> 还原并验证 pre_restore 与无损复原
    const auto plainPack = root / L"plain_full_settings.t3kpack";
    const auto plainExp = ConfigBackupService::exportLocalPackage(
        plainPack, scope, false, "", originalCfg, dataDir);
    ASSERT_TRUE(plainExp.success) << plainExp.errorCode;

    BackupPackageSummary plainSum{};
    std::string err;
    ASSERT_TRUE(ConfigBackupService::inspectLocalPackageFile(plainPack, "", plainSum, err)) << err;
    EXPECT_TRUE(plainSum.hasSettings);
    EXPECT_EQ(plainSum.workflowCount, 2);
    EXPECT_EQ(plainSum.textExpanderRuleCount, 2);
    EXPECT_EQ(plainSum.translateHistoryCount, 2);
    EXPECT_EQ(plainSum.translateVocabCount, 1);

    const auto sumJson = ConfigBackupService::summaryToJson(plainSum);
    EXPECT_EQ(sumJson.value("workflowCount", -1), 2);
    EXPECT_EQ(sumJson.value("textExpanderRuleCount", -1), 2);
    EXPECT_EQ(sumJson.value("translateHistoryCount", -1), 2);
    EXPECT_EQ(sumJson.value("translateVocabCount", -1), 1);

    { std::ofstream(cfgFile, std::ios::binary | std::ios::trunc) << R"({"hotkeys":{"Super Panel":"Alt+F12"},"workflows":{"items":[]}})"; }
    { std::ofstream(teFile, std::ios::binary | std::ios::trunc) << R"({"version":1,"rules":[{"id":"dirty","trigger":";x","replacement":"y"}]})"; }
    { std::ofstream(trHistFile, std::ios::binary | std::ios::trunc) << R"({"schemaVersion":1,"items":[{"id":99,"sourceText":"dirty","translatedText":"脏"}]})"; }
    { std::ofstream(trVocabFile, std::ios::binary | std::ios::trunc) << R"({"schemaVersion":1,"items":[]})"; }

    const auto plainImp = ConfigBackupService::importLocalPackage(
        plainPack, scope, "", cfgFile, dataDir, nlohmann::json::object());
    ASSERT_TRUE(plainImp.success) << plainImp.errorCode;
    EXPECT_EQ(plainImp.restoredTextExpanderRules, 2);
    EXPECT_EQ(plainImp.restoredTranslateHistory, 2);
    EXPECT_EQ(plainImp.restoredTranslateVocab, 1);
    EXPECT_NE(plainImp.preRestoreTextExpanderBackupPath.find("text_expander_rules.pre_restore_"), std::string::npos);
    EXPECT_NE(plainImp.preRestoreTranslateHistoryBackupPath.find("translate_history.pre_restore_"), std::string::npos);
    EXPECT_TRUE(std::filesystem::exists(
        tools3000::core::WinUtils::utf8ToWstring(plainImp.preRestoreTextExpanderBackupPath), ec));
    EXPECT_TRUE(std::filesystem::exists(
        tools3000::core::WinUtils::utf8ToWstring(plainImp.preRestoreTranslateHistoryBackupPath), ec));

    const auto restoredCfgPlain = nlohmann::json::parse(readTextFileAll(cfgFile));
    EXPECT_EQ(restoredCfgPlain["hotkeys"]["Super Panel"].get<std::string>(), "Ctrl+Alt+Space");
    ASSERT_EQ(restoredCfgPlain["workflows"]["items"].size(), 2u);
    EXPECT_EQ(restoredCfgPlain["workflows"]["items"][0]["id"].get<std::string>(), "wf_1");
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(teFile)), originalTeRules);
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(trHistFile)), originalTrHistory);
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(trVocabFile)), originalTrVocab);

    // 2. 加密 .enc.t3kpack v2 导出 -> 删除原文件 -> 解密还原 -> 字节/JSON 级校验
    const auto encPack = root / L"enc_full_settings.enc.t3kpack";
    const auto encExp = ConfigBackupService::exportLocalPackage(
        encPack, scope, true, "AuxSecret#2026", originalCfg, dataDir);
    ASSERT_TRUE(encExp.success) << encExp.errorCode;

    BackupPackageSummary encSum{};
    ASSERT_TRUE(ConfigBackupService::inspectLocalPackageFile(encPack, "AuxSecret#2026", encSum, err)) << err;
    EXPECT_TRUE(encSum.encrypted);
    EXPECT_EQ(encSum.workflowCount, 2);
    EXPECT_EQ(encSum.textExpanderRuleCount, 2);
    EXPECT_EQ(encSum.translateHistoryCount, 2);
    EXPECT_EQ(encSum.translateVocabCount, 1);

    std::filesystem::remove(cfgFile, ec);
    std::filesystem::remove(teFile, ec);
    std::filesystem::remove(trHistFile, ec);
    std::filesystem::remove(trVocabFile, ec);

    const auto encImp = ConfigBackupService::importLocalPackage(
        encPack, scope, "AuxSecret#2026", cfgFile, dataDir, nlohmann::json::object());
    ASSERT_TRUE(encImp.success) << encImp.errorCode;
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(teFile)), originalTeRules);
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(trHistFile)), originalTrHistory);
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(trVocabFile)), originalTrVocab);
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(cfgFile))["hotkeys"]["Super Panel"].get<std::string>(),
              "Ctrl+Alt+Space");

    // 3. 向后兼容：不含 textExpanderRules / translateHistory / translateVocab 的旧版 v2 包不得覆盖现有文件
    const nlohmann::json oldV2Payload = {
        {"config", {{"general", {{"theme", "legacy_v2_light"}}}}},
    };
    const nlohmann::json oldV2Doc = {
        {"format", kBackupFormatV2},
        {"schemaVersion", kBackupSchemaVersion},
        {"encrypted", false},
        {"appVersion", "1.9.0"},
        {"exportedAt", "2026-10-01T00:00:00Z"},
        {"machineName", "OldV2PC"},
        {"scope", ConfigBackupService::scopeToJson(scope)},
        {"sha256", BackupCrypto::sha256Hex(oldV2Payload.dump())},
        {"payload", oldV2Payload},
    };
    const auto oldV2Pack = root / L"old_v2_without_aux.t3kpack";
    { std::ofstream(oldV2Pack, std::ios::binary) << oldV2Doc.dump(2); }

    const auto oldImp = ConfigBackupService::importLocalPackage(
        oldV2Pack, scope, "", cfgFile, dataDir, nlohmann::json::object());
    ASSERT_TRUE(oldImp.success) << oldImp.errorCode;
    EXPECT_EQ(oldImp.restoredTextExpanderRules, 0);
    EXPECT_EQ(oldImp.restoredTranslateHistory, 0);
    EXPECT_EQ(oldImp.restoredTranslateVocab, 0);
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(cfgFile))["general"]["theme"].get<std::string>(),
              "legacy_v2_light");
    // 现有短语库、翻译历史与生词本 100% 完好保留，绝不被旧包抹除
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(teFile)), originalTeRules);
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(trHistFile)), originalTrHistory);
    EXPECT_EQ(nlohmann::json::parse(readTextFileAll(trVocabFile)), originalTrVocab);

    // 4. 仅含 workflows 顶层键的裸 JSON 可正确识别并统计工作流条数
    const nlohmann::json workflowsOnlyLegacy = {
        {"workflows", {{"items", nlohmann::json::array({{{"id", "wf_only"}, {"name", "Only"}}})}}},
    };
    ExtractedBackupPackage legacyWfPkg{};
    ASSERT_TRUE(ConfigBackupService::verifyAndExtractPackage(
        workflowsOnlyLegacy.dump(), "", legacyWfPkg, err)) << err;
    EXPECT_EQ(legacyWfPkg.summary.format, kLegacyConfigJsonFormat);
    EXPECT_EQ(legacyWfPkg.summary.workflowCount, 1);

    // 5. DIP 后置配置同步回调注册、通知与注销闭环校验
    std::string observedSource;
    auto& svc = ConfigBackupService::instance();
    const auto prevCb = svc.getPostConfigSyncCallback();
    svc.setPostConfigSyncCallback({[&observedSource](const char* src) {
        observedSource = src ? src : "";
    }});
    svc.notifyPostConfigSync("backup_restore");
    EXPECT_EQ(observedSource, "backup_restore");
    svc.setPostConfigSyncCallback(prevCb);
}

TEST(BackupPackV2Test, ForwardSchemaCompatAndControlledDeepMergePreserveNewFieldsAndLocalPaths) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"compat_merge");
    ScopedTempDirCleanup cleanup{root};
    const auto dataDir = root / L"data";
    const auto cfgFile = dataDir / L"config" / L"config.json";
    std::error_code ec;
    std::filesystem::create_directories(cfgFile.parent_path(), ec);

    // 1. 未来新版包（schemaVersion=3, minReaderVersion=2 + 未知顶层块）必须向前兼容安全读取
    const nlohmann::json futurePayload = {
        {"config", {
            {"general", {{"theme", "dark"}}},
            {"clipboard", {{"singlePaneWidthDip", 480}, {"splitPaneWidthDip", 860}}},
            {"capture", {{"savePath", "Z:\\OtherPC\\Captures"}}},
            {"search", {{"webEngines", nlohmann::json::array({{{"id", "kagi"}, {"url", "https://kagi.com/?q=%s"}}})}}},
        }},
        {"futureModuleV3", {{"experimentalFlag", true}}},
    };
    const nlohmann::json futureDoc = {
        {"format", kBackupFormatV2},
        {"schemaVersion", 3},
        {"minReaderVersion", 2},
        {"configSchemaVersion", 2},
        {"encrypted", false},
        {"appVersion", "2.1.0"},
        {"exportedAt", "2027-03-01T12:00:00Z"},
        {"machineName", "FuturePC"},
        {"sha256", BackupCrypto::sha256Hex(futurePayload.dump())},
        {"payload", futurePayload},
    };
    ExtractedBackupPackage futurePkg{};
    std::string err;
    ASSERT_TRUE(ConfigBackupService::verifyAndExtractPackage(
        futureDoc.dump(), "", futurePkg, err)) << err;
    EXPECT_EQ(futurePkg.summary.schemaVersion, 3);
    EXPECT_EQ(futurePkg.summary.minReaderVersion, 2);
    EXPECT_TRUE(futurePkg.summary.hasSettings);

    // 2. 不兼容破坏版（minReaderVersion=99）必须返回明确错误码 backup_requires_newer_app
    nlohmann::json breakingDoc = futureDoc;
    breakingDoc["schemaVersion"] = 99;
    breakingDoc["minReaderVersion"] = 99;
    ExtractedBackupPackage rejectedPkg{};
    EXPECT_FALSE(ConfigBackupService::verifyAndExtractPackage(
        breakingDoc.dump(), "", rejectedPkg, err));
    EXPECT_EQ(err, "backup_requires_newer_app");

    // 3. 本机已存在新版独有字段 + 本机专属保存路径；导入旧包时必须保留新键与本机路径，同时同步默认窗口尺寸与搜索引擎数组
    const nlohmann::json localCfg = {
        {"general", {{"theme", "light"}, {"brandNewFeatureV2", true}}},
        {"capture", {{"savePath", "D:\\MyLocalCaptures"}, {"quality", 95}}},
        {"clipboard", {{"singlePaneWidthDip", 420}, {"hoverPreviewMode", "always"}}},
        {"search", {{"webEngines", nlohmann::json::array({{{"id", "old_bing"}}})}}},
    };
    { std::ofstream(cfgFile, std::ios::binary) << localCfg.dump(2); }
    const auto futureFile = root / L"future_v3_compat.t3kpack";
    { std::ofstream(futureFile, std::ios::binary) << futureDoc.dump(2); }

    BackupScope scope{};
    scope.includeSettings = true;
    scope.preserveMachineLocalPaths = true;
    const nlohmann::json localBackupSub = {{"provider", "folder"}, {"folderPath", "D:\\Sync"}};
    const auto imp = ConfigBackupService::importLocalPackage(
        futureFile, scope, "", cfgFile, dataDir, localBackupSub);
    ASSERT_TRUE(imp.success) << imp.errorCode;

    const auto merged = nlohmann::json::parse(readTextFileAll(cfgFile));
    EXPECT_EQ(merged["general"]["theme"].get<std::string>(), "dark");
    EXPECT_TRUE(merged["general"]["brandNewFeatureV2"].get<bool>());
    EXPECT_EQ(merged["capture"]["savePath"].get<std::string>(), "D:\\MyLocalCaptures");
    EXPECT_EQ(merged["capture"]["quality"].get<int>(), 95);
    EXPECT_EQ(merged["clipboard"]["singlePaneWidthDip"].get<int>(), 480);
    EXPECT_EQ(merged["clipboard"]["splitPaneWidthDip"].get<int>(), 860);
    EXPECT_EQ(merged["clipboard"]["hoverPreviewMode"].get<std::string>(), "always");
    ASSERT_EQ(merged["search"]["webEngines"].size(), 1u);
    EXPECT_EQ(merged["search"]["webEngines"][0]["id"].get<std::string>(), "kagi");
    EXPECT_EQ(merged["backup"]["folderPath"].get<std::string>(), "D:\\Sync");
}

TEST(BackupPackV2Test, ApiSecretsRequireE2eeAndReencryptPortablyWithoutDamagingLocalKeys) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"api_secrets");
    ScopedTempDirCleanup cleanup{root};
    const auto dataDir = root / L"data";
    const auto cfgFile = dataDir / L"config" / L"config.json";
    std::error_code ec;
    std::filesystem::create_directories(cfgFile.parent_path(), ec);

    std::string encOpenai;
    std::string encVlm;
    ASSERT_TRUE(BackupMergeCompat::protectAppSecretDpapi("sk-openai-portable-test-999", encOpenai));
    ASSERT_TRUE(BackupMergeCompat::protectAppSecretDpapi("sk-vlm-ocr-portable-777", encVlm));
    ASSERT_EQ(encOpenai.rfind("dpapi:", 0), 0u);

    const nlohmann::json sourceCfg = {
        {"general", {{"theme", "dark"}}},
        {"translate", {{"openaiApiKey", encOpenai}, {"openaiModel", "gpt-5-mini"}}},
        {"ocr", {{"customVlmApiKeyEnc", encVlm}, {"customVlmModel", "qwen-vl"}}},
    };

    // 1. 明文导出即使勾选 includeApiSecrets，也绝不外泄明文密钥或源机 DPAPI 密文
    BackupScope scope{};
    scope.includeSettings = true;
    scope.includeGestureScripts = false;
    scope.includeTodo = false;
    scope.includeApiSecrets = true;

    const auto plainPack = root / L"plain_no_secrets.t3kpack";
    const auto plainExp = ConfigBackupService::exportLocalPackage(
        plainPack, scope, false, "", sourceCfg, dataDir);
    ASSERT_TRUE(plainExp.success) << plainExp.errorCode;
    const std::string plainText = readTextFileAll(plainPack);
    EXPECT_EQ(plainText.find("sk-openai-portable-test-999"), std::string::npos);
    EXPECT_EQ(plainText.find("sk-vlm-ocr-portable-777"), std::string::npos);
    EXPECT_EQ(plainText.find("dpapi:"), std::string::npos);

    // 恢复明文包不得破坏目标机本地已有密钥
    std::string localExistingKey;
    ASSERT_TRUE(BackupMergeCompat::protectAppSecretDpapi("sk-target-local-existing", localExistingKey));
    const nlohmann::json targetLocalCfg = {
        {"general", {{"theme", "light"}}},
        {"translate", {{"openaiApiKey", localExistingKey}}},
    };
    { std::ofstream(cfgFile, std::ios::binary) << targetLocalCfg.dump(2); }
    const auto plainImp = ConfigBackupService::importLocalPackage(
        plainPack, scope, "", cfgFile, dataDir, nlohmann::json::object());
    ASSERT_TRUE(plainImp.success) << plainImp.errorCode;
    EXPECT_EQ(plainImp.restoredApiSecrets, 0);
    const auto afterPlain = nlohmann::json::parse(readTextFileAll(cfgFile));
    std::string plainLocalAfter;
    ASSERT_TRUE(BackupMergeCompat::unprotectAppSecretDpapi(
        afterPlain["translate"]["openaiApiKey"].get<std::string>(), plainLocalAfter));
    EXPECT_EQ(plainLocalAfter, "sk-target-local-existing");

    // 2. 端到端 AES-256-GCM 加密导出时提取可移植密钥，并在目标机通过 DPAPI 重新封装落盘
    const auto encPack = root / L"enc_with_secrets.enc.t3kpack";
    const auto encExp = ConfigBackupService::exportLocalPackage(
        encPack, scope, true, "E2EE-Sync-Key#2026", sourceCfg, dataDir);
    ASSERT_TRUE(encExp.success) << encExp.errorCode;
    EXPECT_EQ(encExp.summary.apiSecretCount, 2);
    const std::string encWire = readTextFileAll(encPack);
    EXPECT_EQ(encWire.find("sk-openai-portable-test-999"), std::string::npos);

    const auto encImp = ConfigBackupService::importLocalPackage(
        encPack, scope, "E2EE-Sync-Key#2026", cfgFile, dataDir, nlohmann::json::object());
    ASSERT_TRUE(encImp.success) << encImp.errorCode;
    EXPECT_EQ(encImp.restoredApiSecrets, 2);

    const auto afterEnc = nlohmann::json::parse(readTextFileAll(cfgFile));
    std::string decryptedOpenai;
    std::string decryptedVlm;
    ASSERT_TRUE(BackupMergeCompat::unprotectAppSecretDpapi(
        afterEnc["translate"]["openaiApiKey"].get<std::string>(), decryptedOpenai));
    ASSERT_TRUE(BackupMergeCompat::unprotectAppSecretDpapi(
        afterEnc["ocr"]["customVlmApiKeyEnc"].get<std::string>(), decryptedVlm));
    EXPECT_EQ(decryptedOpenai, "sk-openai-portable-test-999");
    EXPECT_EQ(decryptedVlm, "sk-vlm-ocr-portable-777");
}

TEST(BackupPackV2Test, ManualSyncStatusDetectsNoRemoteInSyncPullPushAndConflict) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"manual_sync_state");
    ScopedTempDirCleanup cleanup{root};
    const auto syncDir = root / L"sync_folder";
    const auto dataDir = root / L"data";
    std::error_code ec;
    std::filesystem::create_directories(syncDir, ec);
    std::filesystem::create_directories(dataDir, ec);

    ResolvedBackupConfig resolved{};
    resolved.settings.enabled = true;
    resolved.settings.provider = BackupProviderType::Folder;
    resolved.settings.folderPath = WinUtils::wstringToUtf8(syncDir.wstring());
    resolved.settings.scope.includeSettings = true;
    resolved.settings.scope.includeGestureScripts = false;
    resolved.settings.scope.includeTodo = false;

    const nlohmann::json cfgA = {
        {"general", {{"theme", "dark"}}},
        {"gestures", {{"enabled", true}}},
    };

    // 1. 空云端 -> no_remote
    const auto stEmpty = ConfigBackupService::checkSyncStatusWithConfig(resolved, cfgA);
    ASSERT_TRUE(stEmpty.success) << stEmpty.errorCode;
    EXPECT_EQ(stEmpty.syncState, "no_remote");

    // 2. 推送后与本机一致 -> in_sync
    const auto pushA = ConfigBackupService::backupWithConfig(resolved, cfgA, dataDir);
    ASSERT_TRUE(pushA.success) << pushA.errorCode;
    resolved.settings.lastSyncedSnapshotId = pushA.snapshotName;
    resolved.settings.lastSyncedConfigSha256 = BackupMergeCompat::computeNormalizedConfigFingerprint(cfgA);
    const auto stSynced = ConfigBackupService::checkSyncStatusWithConfig(resolved, cfgA);
    ASSERT_TRUE(stSynced.success) << stSynced.errorCode;
    EXPECT_EQ(stSynced.syncState, "in_sync");

    // 3a. 首次关联无同步水位且本机与云端内容指纹不同 -> 强制判 conflict（由用户显式裁决推或拉，
    //     既防新电脑 B 覆盖云端，也防老电脑 A 被云端陈年旧快照静默反杀覆盖）
    ResolvedBackupConfig freshMachineB = resolved;
    freshMachineB.settings.lastSyncedSnapshotId.clear();
    freshMachineB.settings.lastSyncedConfigSha256.clear();
    const nlohmann::json defaultCfgB = {{"general", {{"theme", "light"}}}};
    const auto stFreshB = ConfigBackupService::checkSyncStatusWithConfig(freshMachineB, defaultCfgB);
    ASSERT_TRUE(stFreshB.success) << stFreshB.errorCode;
    EXPECT_EQ(stFreshB.syncState, "conflict");
    EXPECT_EQ(stFreshB.message, "sync_first_link_confirm");

    // 3b. 已有历史同步水位，本机未改动而云端出现新快照 -> 判 pull_recommended
    ResolvedBackupConfig syncedIdleB = resolved;
    syncedIdleB.settings.lastSyncedSnapshotId = "tools3000-backup-20260101-000000.t3kpack";
    syncedIdleB.settings.lastSyncedConfigSha256 = BackupMergeCompat::computeNormalizedConfigFingerprint(defaultCfgB);
    const auto stPull = ConfigBackupService::checkSyncStatusWithConfig(syncedIdleB, defaultCfgB);
    ASSERT_TRUE(stPull.success) << stPull.errorCode;
    EXPECT_EQ(stPull.syncState, "pull_recommended");

    // 4. 电脑 A 修改了手势设置、云端未变 -> push_recommended
    const nlohmann::json cfgAModified = {
        {"general", {{"theme", "dark"}}},
        {"gestures", {{"enabled", false}}},
    };
    const auto stPush = ConfigBackupService::checkSyncStatusWithConfig(resolved, cfgAModified);
    ASSERT_TRUE(stPush.success) << stPush.errorCode;
    EXPECT_EQ(stPush.syncState, "push_recommended");

    // 5. 云端已出现新快照（模拟电脑 B 推送）且本机也改了配置 -> conflict
    ResolvedBackupConfig staleA = resolved;
    staleA.settings.lastSyncedSnapshotId = "tools3000-backup-20260101-000000.t3kpack";
    const auto stConflict = ConfigBackupService::checkSyncStatusWithConfig(staleA, cfgAModified);
    ASSERT_TRUE(stConflict.success) << stConflict.errorCode;
    EXPECT_EQ(stConflict.syncState, "conflict");
}

TEST(BackupPackV2Test, LegacyBackupMergeResetsAbsentMigrationSentinelsWhilePreservingExplicitOnes) {
    using namespace tools3000::core::backup;

    const nlohmann::json localNewCfg = {
        {"gesture", {
            {"enabled", true},
            {"profiles", nlohmann::json::array({{{"name", "default"}, {"mappings", nlohmann::json::array({{{"gestureCode", "U+WheelUp"}}})}}})},
            {"goldenPresetsV170Migrated", true},
            {"rockerPresetsV1Migrated", true},
            {"edgeAppVolumePresetV1Migrated", true},
            {"edgeBrightnessPresetV1Migrated", true},
        }},
        {"search", {
            {"enabled", true},
            {"explicitContentOnlyV1Migrated", true},
        }},
        {"spotlight", {
            {"holdDurationMs", 500},
            {"holdDurationV2Migrated", true},
        }},
    };

    // 1. 恢复来自旧版本的快照：覆写了 /gesture 与 /search，但未包含 v1.7.0 新增迁移哨兵，也未包含 /spotlight
    const nlohmann::json legacyIncoming = {
        {"gesture", {
            {"enabled", true},
            {"profiles", nlohmann::json::array({{{"name", "default"}, {"mappings", nlohmann::json::array({{{"gestureCode", "L"}}})}}})},
            {"edgeBrightnessPresetV1Migrated", true},
        }},
        {"search", {
            {"enabled", true},
        }},
    };

    const auto mergedLegacy = BackupMergeCompat::mergeRestoredConfigJson(
        localNewCfg, legacyIncoming, nlohmann::json::object(), nlohmann::json::object(), ConfigMergeOptions{});

    // 缺席的布尔迁移哨兵必须显式复位为 false（防止 ConfigManager::fromJsonString mergePatch 复活内存旧 true）
    ASSERT_TRUE(mergedLegacy.mergedConfig["gesture"].contains("goldenPresetsV170Migrated"));
    EXPECT_FALSE(mergedLegacy.mergedConfig["gesture"]["goldenPresetsV170Migrated"].get<bool>());
    EXPECT_FALSE(mergedLegacy.mergedConfig["gesture"]["rockerPresetsV1Migrated"].get<bool>());
    EXPECT_FALSE(mergedLegacy.mergedConfig["gesture"]["edgeAppVolumePresetV1Migrated"].get<bool>());
    // 旧快照显式声明的哨兵保持原值
    EXPECT_TRUE(mergedLegacy.mergedConfig["gesture"]["edgeBrightnessPresetV1Migrated"].get<bool>());
    // 同理覆盖其他模块的通用 *Migrated 哨兵
    ASSERT_TRUE(mergedLegacy.mergedConfig["search"].contains("explicitContentOnlyV1Migrated"));
    EXPECT_FALSE(mergedLegacy.mergedConfig["search"]["explicitContentOnlyV1Migrated"].get<bool>());
    // 未被旧快照触碰的 /spotlight 模块哨兵必须毫发无损保留为 true
    EXPECT_TRUE(mergedLegacy.mergedConfig["spotlight"]["holdDurationV2Migrated"].get<bool>());

    // 2. 恢复同版本快照（显式携带 goldenPresetsV170Migrated=true，代表用户刻意删减了部分预置）：
    //    哨兵必须严格保持 true，绝不强行复活用户主动删除的手势
    const nlohmann::json sameVersionIncoming = {
        {"gesture", {
            {"enabled", true},
            {"profiles", nlohmann::json::array({{{"name", "default"}, {"mappings", nlohmann::json::array()}}})},
            {"goldenPresetsV170Migrated", true},
            {"rockerPresetsV1Migrated", true},
            {"edgeAppVolumePresetV1Migrated", true},
            {"edgeBrightnessPresetV1Migrated", true},
        }},
    };
    const auto mergedSameVer = BackupMergeCompat::mergeRestoredConfigJson(
        localNewCfg, sameVersionIncoming, nlohmann::json::object(), nlohmann::json::object(), ConfigMergeOptions{});
    EXPECT_TRUE(mergedSameVer.mergedConfig["gesture"]["goldenPresetsV170Migrated"].get<bool>());
    EXPECT_TRUE(mergedSameVer.mergedConfig["gesture"]["rockerPresetsV1Migrated"].get<bool>());
    EXPECT_TRUE(mergedSameVer.mergedConfig["gesture"]["edgeAppVolumePresetV1Migrated"].get<bool>());
}

TEST(BackupPackV2Test, SaveSettingsFromSyncActionPreservesExistingConnectionFieldsAndDefaultPrefix) {
    using namespace tools3000::core::backup;

    CloudBackupSettings current{};
    current.enabled = true;
    current.provider = BackupProviderType::S3;
    current.keepCount = 10;
    current.folderPath = "D:\\Sync\\Tools3000Backups";
    current.webdavUrl = "https://dav.example.com/t3k";
    current.webdavUsername = "alice";
    current.s3Endpoint = "https://acct.r2.cloudflarestorage.com";
    current.s3Region = "auto";
    current.s3Bucket = "prod-bucket";
    current.s3Prefix = "custom-prefix/";
    current.s3AccessKeyId = "AKIA_KEEP_ME";

    // 1. 来自同步/立即备份动作的空表单保存绝不得擦空硬盘上原本完好的 S3/WebDAV/Folder 连接字段
    const nlohmann::json emptySyncParams = {
        {"enabled", true},
        {"provider", "s3"},
        {"keepCount", 15},
        {"fromSyncAction", true},
        {"folderPath", ""},
        {"webdavUrl", ""},
        {"webdavUsername", ""},
        {"s3Endpoint", ""},
        {"s3Region", ""},
        {"s3Bucket", ""},
        {"s3Prefix", ""},
        {"s3AccessKeyId", ""},
        {"scope", {{"includeTodo", false}}},
    };
    CloudBackupSettings afterSync{};
    CloudBackupSecretUpdates syncSecrets{};
    BackupMergeCompat::applySettingsUpdateParams(current, emptySyncParams, afterSync, syncSecrets);
    EXPECT_EQ(afterSync.s3Endpoint, "https://acct.r2.cloudflarestorage.com");
    EXPECT_EQ(afterSync.s3Region, "auto");
    EXPECT_EQ(afterSync.s3Bucket, "prod-bucket");
    EXPECT_EQ(afterSync.s3Prefix, "custom-prefix/");
    EXPECT_EQ(afterSync.s3AccessKeyId, "AKIA_KEEP_ME");
    EXPECT_EQ(afterSync.webdavUrl, "https://dav.example.com/t3k");
    EXPECT_EQ(afterSync.webdavUsername, "alice");
    EXPECT_EQ(afterSync.folderPath, "D:\\Sync\\Tools3000Backups");
    // 同步动作附带的合法非连接配置改动（keepCount / scope）正常生效
    EXPECT_EQ(afterSync.keepCount, 15);
    EXPECT_FALSE(afterSync.scope.includeTodo);
    EXPECT_FALSE(syncSecrets.updateS3SecretKey);

    // 2. preserveEmptyConnectionFields=true 时允许更新非空字段，同时保护空字段
    const nlohmann::json partialParams = {
        {"preserveEmptyConnectionFields", true},
        {"s3Endpoint", "   "},
        {"s3Bucket", "renamed-bucket"},
    };
    CloudBackupSettings afterPartial{};
    CloudBackupSecretUpdates partialSecrets{};
    BackupMergeCompat::applySettingsUpdateParams(current, partialParams, afterPartial, partialSecrets);
    EXPECT_EQ(afterPartial.s3Endpoint, "https://acct.r2.cloudflarestorage.com");
    EXPECT_EQ(afterPartial.s3Bucket, "renamed-bucket");

    // 3. 用户显式点击「保存备份配置」（不带 fromSyncAction / preserveEmptyConnectionFields）允许正常修改或清空
    const nlohmann::json explicitClearParams = {
        {"s3Endpoint", ""},
        {"s3Bucket", ""},
        {"clearS3SecretKey", true},
    };
    CloudBackupSettings afterExplicit{};
    CloudBackupSecretUpdates explicitSecrets{};
    BackupMergeCompat::applySettingsUpdateParams(current, explicitClearParams, afterExplicit, explicitSecrets);
    EXPECT_TRUE(afterExplicit.s3Endpoint.empty());
    EXPECT_TRUE(afterExplicit.s3Bucket.empty());
    EXPECT_TRUE(explicitSecrets.updateS3SecretKey);
    EXPECT_TRUE(explicitSecrets.s3SecretKey.empty());

    // 4. 隔离临时 ConfigManager 验证 saveSettings 对空 s3Prefix / s3Region 规范化与同步保护闭环
    const auto tempCfgDir = makeBackupV2TempDir(L"save_settings_guard");
    struct ScopedConfigRestore {
        std::filesystem::path dir;
        ~ScopedConfigRestore() {
            tools3000::core::ConfigManager::instance().shutdown();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } cfgGuard{tempCfgDir};

    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    CloudBackupSettings emptyPrefixDraft = current;
    emptyPrefixDraft.s3Region = "  ";
    emptyPrefixDraft.s3Prefix = "  ";
    CloudBackupSecretUpdates initSecrets{};
    initSecrets.updateS3SecretKey = true;
    initSecrets.s3SecretKey = "SUPER_SECRET_S3_KEY";
    ASSERT_TRUE(ConfigBackupService::instance().saveSettings(emptyPrefixDraft, initSecrets));

    const auto loaded = ConfigBackupService::instance().getSettings();
    EXPECT_EQ(loaded.s3Endpoint, "https://acct.r2.cloudflarestorage.com");
    EXPECT_EQ(loaded.s3Region, "auto");
    EXPECT_EQ(loaded.s3Prefix, "tools3000-backups/");
    EXPECT_EQ(loaded.s3Bucket, "prod-bucket");
    EXPECT_EQ(loaded.s3AccessKeyId, "AKIA_KEEP_ME");
    EXPECT_TRUE(loaded.hasS3SecretKey);

    // 再次模拟空表单 fromSyncAction=true 写入并落盘：所有 S3 凭据与默认前缀必须纹丝不动
    CloudBackupSettings syncedNext{};
    CloudBackupSecretUpdates syncedSec{};
    BackupMergeCompat::applySettingsUpdateParams(loaded, emptySyncParams, syncedNext, syncedSec);
    ASSERT_TRUE(ConfigBackupService::instance().saveSettings(syncedNext, syncedSec));
    const auto reloaded = ConfigBackupService::instance().getSettings();
    EXPECT_EQ(reloaded.s3Endpoint, "https://acct.r2.cloudflarestorage.com");
    EXPECT_EQ(reloaded.s3Bucket, "prod-bucket");
    EXPECT_EQ(reloaded.s3AccessKeyId, "AKIA_KEEP_ME");
    EXPECT_EQ(reloaded.s3Prefix, "tools3000-backups/");
    EXPECT_TRUE(reloaded.hasS3SecretKey);
}

TEST(BackupPackV2Test, AutoBackupOnExitGuardsDedupTodoChangesAndRemoteConflicts) {
    using namespace tools3000::core::backup;

    const auto root = makeBackupV2TempDir(L"auto_exit_guards");
    ScopedTempDirCleanup cleanup{root};
    const auto syncDir = root / L"sync_folder";
    const auto dataDir = root / L"data";
    const auto todoDir = dataDir / L"todo";
    std::error_code ec;
    std::filesystem::create_directories(syncDir, ec);
    std::filesystem::create_directories(todoDir, ec);

    const auto todoSnap = todoDir / L"todo.db.json";
    const auto todoWal = todoDir / L"todo.wal.jsonl";
    { std::ofstream(todoSnap, std::ios::binary) << R"({"schema_version":2,"tasks":[]})"; }

    const nlohmann::json cfgA = {
        {"general", {{"theme", "dark"}}},
        {"gestures", {{"enabled", true}}},
    };
    const nlohmann::json cfgModified = {
        {"general", {{"theme", "light"}}},
        {"gestures", {{"enabled", true}}},
    };

    ResolvedBackupConfig resolved{};
    resolved.settings.enabled = true;
    resolved.settings.autoBackupOnExit = true;
    resolved.settings.provider = BackupProviderType::Folder;
    resolved.settings.folderPath = WinUtils::wstringToUtf8(syncDir.wstring());
    resolved.settings.scope.includeSettings = true;
    resolved.settings.scope.includeGestureScripts = false;
    resolved.settings.scope.includeTodo = true;
    resolved.settings.scope.includeClipboard = false;

    // 1. 首次空云端 -> 允许上传
    const auto evalFirst = ConfigBackupService::evaluateAutoBackupOnExitWithConfig(resolved, cfgA, dataDir);
    EXPECT_EQ(evalFirst.action, AutoBackupExitAction::ProceedUpload);

    // 推送首份快照并记录同步水位（使用未来时间戳模拟同步后本机无新增文件修改）
    const auto push1 = ConfigBackupService::backupWithConfig(resolved, cfgA, dataDir);
    ASSERT_TRUE(push1.success) << push1.errorCode;
    resolved.settings.lastSyncedSnapshotId = push1.snapshotName;
    resolved.settings.lastSyncedConfigSha256 = BackupMergeCompat::computeNormalizedConfigFingerprint(cfgA);
    resolved.settings.lastSyncedAtIso = "2099-01-01T00:00:00Z";

    // 2. 配置指纹一致且 Todo 未晚于 lastSyncedAtIso 修改 -> 必须跳过重复上传
    const auto evalNoChange = ConfigBackupService::evaluateAutoBackupOnExitWithConfig(resolved, cfgA, dataDir);
    EXPECT_EQ(evalNoChange.action, AutoBackupExitAction::SkipNoLocalChanges);

    // 3. 配置指纹一致，但勾选了 includeTodo 且待办 WAL 晚于 lastSyncedAtIso 写入 -> 绝不误跳过
    {
        std::ofstream wal(todoWal, std::ios::binary | std::ios::trunc);
        wal << R"({"op":"upsert_task","task":{"id":"t1","title":"New Task"}})" << "\n";
    }
    ResolvedBackupConfig todoUpdated = resolved;
    todoUpdated.settings.lastSyncedAtIso = "2020-01-01T00:00:00Z";
    const auto evalTodoChanged = ConfigBackupService::evaluateAutoBackupOnExitWithConfig(todoUpdated, cfgA, dataDir);
    EXPECT_EQ(evalTodoChanged.action, AutoBackupExitAction::ProceedUpload);

    // 4. 关闭 includeTodo 时，同样仅 Todo 更新、配置未变 -> 继续防重跳过
    ResolvedBackupConfig todoExcluded = todoUpdated;
    todoExcluded.settings.scope.includeTodo = false;
    const auto evalTodoExcluded = ConfigBackupService::evaluateAutoBackupOnExitWithConfig(todoExcluded, cfgA, dataDir);
    EXPECT_EQ(evalTodoExcluded.action, AutoBackupExitAction::SkipNoLocalChanges);

    // 5. 本机配置变更且远端仍停留在 lastSyncedSnapshotId -> 允许上传
    const auto evalLocalMod = ConfigBackupService::evaluateAutoBackupOnExitWithConfig(resolved, cfgModified, dataDir);
    EXPECT_EQ(evalLocalMod.action, AutoBackupExitAction::ProceedUpload);

    // 6. 另一台设备推送了更新快照 -> 退出自动备份严禁盲推覆盖，必须返回 SkipRemoteConflict
    const std::string newerRemoteName = "tools3000-backup-20991231-235959.t3kpack";
    { std::ofstream(syncDir / WinUtils::utf8ToWstring(newerRemoteName), std::ios::binary) << "{}"; }
    const auto evalConflict = ConfigBackupService::evaluateAutoBackupOnExitWithConfig(resolved, cfgModified, dataDir);
    EXPECT_EQ(evalConflict.action, AutoBackupExitAction::SkipRemoteConflict);
    EXPECT_EQ(evalConflict.remoteLatestSnapshotId, newerRemoteName);

    // 7. 未建立过同步水位的新设备面对已有远端快照 -> 同样防盲推覆盖冲突
    ResolvedBackupConfig unlinked = resolved;
    unlinked.settings.lastSyncedSnapshotId.clear();
    unlinked.settings.lastSyncedConfigSha256.clear();
    const auto evalUnlinked = ConfigBackupService::evaluateAutoBackupOnExitWithConfig(unlinked, cfgModified, dataDir);
    EXPECT_EQ(evalUnlinked.action, AutoBackupExitAction::SkipRemoteConflict);
    EXPECT_EQ(evalUnlinked.remoteLatestSnapshotId, newerRemoteName);

    // 8. 未启用或凭据不完整的 S3 -> SkipDisabledOrIncomplete
    ResolvedBackupConfig incompleteS3 = resolved;
    incompleteS3.settings.provider = BackupProviderType::S3;
    incompleteS3.settings.s3Endpoint = "https://r2.example.com";
    incompleteS3.settings.s3Bucket = "bkt";
    incompleteS3.settings.s3AccessKeyId = "ak";
    incompleteS3.s3SecretKey.clear();
    const auto evalIncompleteS3 = ConfigBackupService::evaluateAutoBackupOnExitWithConfig(incompleteS3, cfgModified, dataDir);
    EXPECT_EQ(evalIncompleteS3.action, AutoBackupExitAction::SkipDisabledOrIncomplete);
}

TEST(BackupMergeCompatTest, TranslateProfilesSecretSanitizeAndPortableRestore) {
    using tools3000::core::backup::BackupMergeCompat;
    using tools3000::core::backup::ConfigMergeOptions;

    std::string encKey;
    std::string encAppId;
    ASSERT_TRUE(BackupMergeCompat::protectAppSecretDpapi("sk-baidu-secret-9988", encKey));
    ASSERT_TRUE(BackupMergeCompat::protectAppSecretDpapi("202600001234", encAppId));

    nlohmann::json fullCfg = {
        {"general", {{"language", "zh-CN"}}},
        {"translate", {
            {"activeProfileId", "baidu_work"},
            {"profiles", nlohmann::json::array({
                {
                    {"id", "baidu_work"},
                    {"kind", "baidu"},
                    {"displayName", "Baidu Work"},
                    {"baseUrl", ""},
                    {"model", ""},
                    {"apiKeyEnc", encKey},
                    {"appIdEnc", encAppId},
                    {"region", ""},
                    {"enabled", true},
                    {"priority", 10}
                }
            })}
        }}
    };

    const std::string fpWithSecret = BackupMergeCompat::computeNormalizedConfigFingerprint(fullCfg);

    nlohmann::json sanitized = fullCfg;
    nlohmann::json portableSecrets;
    const int extracted = BackupMergeCompat::sanitizeAndExtractApiSecrets(sanitized, true, portableSecrets);
    ASSERT_EQ(extracted, 2);
    EXPECT_EQ(portableSecrets.value("translate.profile.baidu_work.apiKey", ""), "sk-baidu-secret-9988");
    EXPECT_EQ(portableSecrets.value("translate.profile.baidu_work.appId", ""), "202600001234");
    EXPECT_FALSE(sanitized["translate"]["profiles"][0].contains("apiKeyEnc"));
    EXPECT_FALSE(sanitized["translate"]["profiles"][0].contains("appIdEnc"));

    // 剥离密文后的配置与原配置必须算出 100% 相同跨机指纹
    EXPECT_EQ(BackupMergeCompat::computeNormalizedConfigFingerprint(sanitized), fpWithSecret);

    // 模拟恢复到目标机并从加密包重封装多槽位密钥
    ConfigMergeOptions opts;
    opts.applyPortableApiSecrets = true;
    nlohmann::json localCfg = {{"general", {{"language", "zh-CN"}}}};
    const auto merged = BackupMergeCompat::mergeRestoredConfigJson(
        localCfg, sanitized, nlohmann::json::object(), portableSecrets, opts);
    EXPECT_EQ(merged.restoredApiSecrets, 2);
    ASSERT_TRUE(merged.mergedConfig["translate"]["profiles"][0].contains("apiKeyEnc"));
    ASSERT_TRUE(merged.mergedConfig["translate"]["profiles"][0].contains("appIdEnc"));

    std::string restoredKey;
    std::string restoredAppId;
    ASSERT_TRUE(BackupMergeCompat::unprotectAppSecretDpapi(
        merged.mergedConfig["translate"]["profiles"][0]["apiKeyEnc"].get<std::string>(), restoredKey));
    ASSERT_TRUE(BackupMergeCompat::unprotectAppSecretDpapi(
        merged.mergedConfig["translate"]["profiles"][0]["appIdEnc"].get<std::string>(), restoredAppId));
    EXPECT_EQ(restoredKey, "sk-baidu-secret-9988");
    EXPECT_EQ(restoredAppId, "202600001234");

    // 合并未携带密钥的远端配置不得抹掉本机已有槽位密钥
    ConfigMergeOptions noSecretOpts;
    noSecretOpts.applyPortableApiSecrets = false;
    const auto keepLocal = BackupMergeCompat::mergeRestoredConfigJson(
        merged.mergedConfig, sanitized, nlohmann::json::object(), nlohmann::json::object(), noSecretOpts);
    const auto& keepProf = keepLocal.mergedConfig["translate"]["profiles"][0];
    EXPECT_TRUE(keepProf.contains("apiKeyEnc"));
    EXPECT_TRUE(keepProf.contains("appIdEnc"));
}
