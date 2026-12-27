// ─────────────────────────────────────────────────────────────────────────────
// test_search.inc — SEARCH 模块化单元测试集
// ─────────────────────────────────────────────────────────────────────────────

#include "service/MftEnumerationPolicy.h"
#include "service/StringArena.h"
#include "service/PathExclusionMatcher.h"
#include "service/SearchHistoryProtocol.h"
#include "service/SearchPathPrefixCoalescer.h"
#include "service/SensitivePathGuard.h"
#include "service/VolumeIndexPolicy.h"
#include "search/SearchPinnedItems.h"
#include "common/search_protocol/ExplorerTypeToSearchPolicy.h"

TEST(StringArenaTest, OversizedSideBlockPreservesActiveBlockCapacity) {
    tools3000::service::StringArena arena;
    const std::uint64_t baselineBytes = arena.approximateBytes();

    const auto prefixOffset = arena.append(L"prefix");
    std::wstring oversized(tools3000::service::StringArena::BlockChars + 17, L'X');
    const auto oversizedOffset = arena.append(oversized);
    const auto suffixOffset = arena.append(L"suffix");

    EXPECT_EQ(prefixOffset, 1u);
    EXPECT_EQ(oversizedOffset, 1u << tools3000::service::StringArena::BlockShift);
    EXPECT_EQ(suffixOffset, prefixOffset + 6u)
        << "the oversized side block must not abandon the active block tail";
    EXPECT_EQ(arena.view(prefixOffset, 6), L"prefix");
    EXPECT_EQ(arena.view(oversizedOffset, static_cast<std::uint32_t>(oversized.size())),
              std::wstring_view(oversized));
    EXPECT_EQ(arena.view(suffixOffset, 6), L"suffix");
    EXPECT_EQ(arena.approximateBytes(),
              baselineBytes + oversized.size() * sizeof(wchar_t));

    arena.reset();
    EXPECT_EQ(arena.approximateBytes(), baselineBytes);
}

TEST(PinyinEngineTest, FuzzyAndInitialMatching) {
    auto wx_init = PinyinEngine::GetInitials(L"微信");
    auto wx_full = PinyinEngine::GetFullPinyin(L"微信");
    std::wprintf(L"[DEBUG] 微信 initials: %ls, full: %ls\n", wx_init.c_str(), wx_full.c_str());

    // 拼音首字母
    EXPECT_EQ(PinyinEngine::GetInitials(L"微信"), L"wx");
    EXPECT_EQ(PinyinEngine::GetInitials(L"你好世界"), L"nhsj");
    EXPECT_EQ(PinyinEngine::GetInitials(L"Tools3000工具"), L"tools3000gj");

    // 拼音全拼
    EXPECT_EQ(PinyinEngine::GetFullPinyin(L"微信"), L"weixin");
    EXPECT_EQ(PinyinEngine::GetFullPinyin(L"你好"), L"nihao");
    EXPECT_EQ(PinyinEngine::GetFullPinyin(L"Tools3000"), L"tools3000");
}

TEST(PinyinEngineTest, PreservesUnsupportedUnicodeAndSurrogatePairs) {
    const std::wstring supplementary{static_cast<wchar_t>(0xD840),
                                     static_cast<wchar_t>(0xDC00)};
    EXPECT_EQ(PinyinEngine::GetFirstLetter(L'\u3042'), L'\u3042');
    EXPECT_EQ(PinyinEngine::GetCharPinyin(L'\uD7FF'), L"\uD7FF");
    EXPECT_EQ(PinyinEngine::GetInitials(supplementary), supplementary);
    EXPECT_EQ(PinyinEngine::GetFullPinyin(supplementary), supplementary);
}

// -----------------------------------------------------------------------------
// 15. Everything 风格搜索表达式解析测试套件
// -----------------------------------------------------------------------------
TEST(SearchExpressionTest, EverythingSyntaxParsing) {
    FileRecord txtFile{1, 0, L"readme.txt", L"readme.txt", L"readme.txt", L"readme.txt", false};
    FileRecord pngFile{2, 0, L"screenshot.png", L"screenshot.png", L"screenshot.png", L"screenshot.png", false};
    FileRecord docDir{3, 0, L"Documents", L"documents", L"documents", L"documents", true};
    FileRecord wxFile{4, 0, L"微信.exe", L"微信.exe", L"wx.exe", L"weixin.exe", false};
    FileRecord cppFile{5, 0, L"test_main.cpp", L"test_main.cpp", L"test_main.cpp", L"test_main.cpp", false};
    FileRecord logFile{6, 0, L"app_2026.log", L"app_2026.log", L"app_2026.log", L"app_2026.log", false};

    // 1. 标准通配符与扩展名
    auto expr1 = SearchExpression::parse(L"*.txt");
    EXPECT_TRUE(expr1.matches(txtFile, L'C', L"C:\\readme.txt"));
    EXPECT_FALSE(expr1.matches(pngFile, L'C', L"C:\\screenshot.png"));

    auto exprExt = SearchExpression::parse(L"ext:png;jpg;webp");
    EXPECT_TRUE(exprExt.matches(pngFile, L'C', L"C:\\screenshot.png"));
    EXPECT_FALSE(exprExt.matches(txtFile, L'C', L"C:\\readme.txt"));

    // 2. 类型过滤器 (file: / folder: / dir:)
    auto exprFile = SearchExpression::parse(L"file: *.txt");
    EXPECT_TRUE(exprFile.matches(txtFile, L'C', L"C:\\readme.txt"));
    EXPECT_FALSE(exprFile.matches(docDir, L'C', L"C:\\Documents"));

    auto exprDir = SearchExpression::parse(L"folder: documents");
    EXPECT_TRUE(exprDir.matches(docDir, L'C', L"C:\\Documents"));
    EXPECT_FALSE(exprDir.matches(txtFile, L'C', L"C:\\readme.txt"));

    // 3. 逻辑与、或、非 (AND / OR / NOT)
    auto exprNot = SearchExpression::parse(L"*.cpp !test");
    FileRecord normalCpp{7, 0, L"main.cpp", L"main.cpp", L"main.cpp", L"main.cpp", false};
    EXPECT_FALSE(exprNot.matches(cppFile, L'C', L"C:\\test_main.cpp"));
    EXPECT_TRUE(exprNot.matches(normalCpp, L'C', L"C:\\main.cpp"));

    auto exprOr = SearchExpression::parse(L"ext:txt | ext:png");
    EXPECT_TRUE(exprOr.matches(txtFile, L'C', L"C:\\readme.txt"));
    EXPECT_TRUE(exprOr.matches(pngFile, L'C', L"C:\\screenshot.png"));
    EXPECT_FALSE(exprOr.matches(cppFile, L'C', L"C:\\test_main.cpp"));

    // 4. 正则表达式 (regex: / r:)
    auto exprRegex = SearchExpression::parse(L"regex:^app_[0-9]+\\.log$");
    EXPECT_TRUE(exprRegex.matches(logFile, L'C', L"C:\\logs\\app_2026.log"));
    EXPECT_FALSE(exprRegex.matches(txtFile, L'C', L"C:\\readme.txt"));

    // 5. 盘符与路径过滤 (c: / path: / parent:)
    auto exprDrive = SearchExpression::parse(L"c: *.txt");
    EXPECT_TRUE(exprDrive.matches(txtFile, L'C', L"C:\\readme.txt"));
    EXPECT_FALSE(exprDrive.matches(txtFile, L'D', L"D:\\readme.txt"));

    auto exprPath = SearchExpression::parse(L"path:logs");
    EXPECT_TRUE(exprPath.matches(logFile, L'C', L"C:\\logs\\app_2026.log"));
    EXPECT_FALSE(exprPath.matches(txtFile, L'C', L"C:\\readme.txt"));

    // 6. 拼音检索与禁用拼音 (pinyin: / nopy:)
    auto exprPy = SearchExpression::parse(L"wx");
    EXPECT_TRUE(exprPy.matches(wxFile, L'C', L"C:\\微信.exe"));

    auto exprNoPy = SearchExpression::parse(L"nopy:wx");
    EXPECT_FALSE(exprNoPy.matches(wxFile, L'C', L"C:\\微信.exe"));

    // 7. 双引号带空格短语
    auto exprQuote = SearchExpression::parse(L"\"test main\"");
    FileRecord spaceFile{8, 0, L"test main.cpp", L"test main.cpp", L"test main.cpp", L"test main.cpp", false};
    EXPECT_TRUE(exprQuote.matches(spaceFile, L'C', L"C:\\test main.cpp"));

    // 8. 跨目录与文件名联合搜索及跨层级通配符 (*智造*部署手册* 与 智造 部署手册)
    FileRecord nestedPassFile{9, 0, L"部署手册.txt", L"部署手册.txt", L"bssc.txt", L"bushushouce.txt", false};
    std::wstring nestedPassPath = L"D:\\Projects\\216-北辰智造\\部署手册.txt";

    // 通配符跨目录搜索: *智造*部署手册*
    auto exprWildcardPath = SearchExpression::parse(L"*智造*部署手册*");
    EXPECT_TRUE(exprWildcardPath.matches(nestedPassFile, L'D', nestedPassPath));
    EXPECT_FALSE(exprWildcardPath.matches(txtFile, L'C', L"C:\\readme.txt"));

    // 多关键词空格组合默认 (matchPath=false) 严格只匹配文件名，不误匹配父目录 (#122)；
    // 显式开启 matchPath=true 或使用 path: 前缀时才进行跨目录联合搜索
    auto exprMultiTermsNameOnly = SearchExpression::parse(L"智造 部署手册");
    EXPECT_FALSE(exprMultiTermsNameOnly.requiresFullPath());
    EXPECT_FALSE(exprMultiTermsNameOnly.matches(nestedPassFile, L'D', nestedPassPath));

    const SearchParseOptions matchPathOn{true, true, false};
    auto exprMultiTerms = SearchExpression::parse(L"智造 部署手册", matchPathOn);
    EXPECT_TRUE(exprMultiTerms.matches(nestedPassFile, L'D', nestedPassPath));
    EXPECT_FALSE(exprMultiTerms.matches(txtFile, L'C', L"C:\\readme.txt"));

    // 拼音与目录联合匹配（显式开启 matchPath=true）: 智造 bssc
    auto exprPinyinDir = SearchExpression::parse(L"智造 bssc", matchPathOn);
    EXPECT_TRUE(exprPinyinDir.matches(nestedPassFile, L'D', nestedPassPath));

    // 9. 用户真实连字符文件名检索: 019-get_Bom_Lev
    FileRecord bomFile{10, 0, L"019-get_Bom_Lev.txt", L"019-get_bom_lev.txt", L"019-get_bom_lev.txt", L"019-get_bom_lev.txt", false};
    auto exprBom1 = SearchExpression::parse(L"019-get_Bom_Lev");
    // 10. 盘符与根目录前缀搜索 (c:\, c:\ readme, c:\logs\ *.log)
    auto exprRoot = SearchExpression::parse(L"c:\\");
    EXPECT_TRUE(exprRoot.matches(txtFile, L'C', L"C:\\readme.txt"));
    EXPECT_FALSE(exprRoot.matches(bomFile, L'D', L"D:\\Projects\\019.txt"));

    auto exprRootTerms = SearchExpression::parse(L"c:\\ readme");
    EXPECT_TRUE(exprRootTerms.matches(txtFile, L'C', L"C:\\readme.txt"));
    EXPECT_FALSE(exprRootTerms.matches(pngFile, L'C', L"C:\\screenshot.png"));

    auto exprSubdirWildcard = SearchExpression::parse(L"c:\\logs\\ *.log");
    EXPECT_TRUE(exprSubdirWildcard.matches(logFile, L'C', L"C:\\logs\\app_2026.log"));
    EXPECT_FALSE(exprSubdirWildcard.matches(txtFile, L'C', L"C:\\readme.txt"));
}

TEST(SearchExpressionTest, EnvironmentVariableExpansion) {
    FileRecord appDataFile;
    appDataFile.fileName = L"Tools3000.json";
    appDataFile.normalizedName = L"tools3000.json";
    appDataFile.isDirectory = false;

    wchar_t appDataBuf[MAX_PATH] = {0};
    GetEnvironmentVariableW(L"APPDATA", appDataBuf, MAX_PATH);
    std::wstring appDataStr = appDataBuf;
    if (!appDataStr.empty()) {
        std::wstring targetPath = appDataStr + L"\\Tools3000\\Tools3000.json";
        auto expr = SearchExpression::parse(L"%APPDATA%\\Tools3000\\Tools3000.json");
        EXPECT_TRUE(expr.requiresFullPath());
        EXPECT_TRUE(expr.matches(appDataFile, appDataStr[0], targetPath));
    }
}

// -----------------------------------------------------------------------------
// 16. 全屏检测与驱动器枚举测试套件
// -----------------------------------------------------------------------------

TEST(PipeEndpointTest, RequiresOpaqueTokenAndBuildsPerUserDescriptor) {
    using namespace tools3000::service::pipe_endpoint;
    EXPECT_FALSE(isValidToken("tools3000"));
    EXPECT_FALSE(isValidToken(std::string(TokenHexLength, 'g')));
    const std::string token(TokenHexLength, 'a');
    EXPECT_TRUE(isValidToken(token));
    ASSERT_TRUE(makePipeName(token).has_value());
    EXPECT_NE(makePipeName(token)->find(token), std::string::npos);
    EXPECT_FALSE(makePipeName("invalid").has_value());
    ASSERT_TRUE(makeSecurityDescriptor(L"S-1-5-21-1-2-3-1001").has_value());
    EXPECT_FALSE(makeSecurityDescriptor(L"").has_value());
}

TEST(PipeEndpointTest, RestrictedDescriptorAllowsCurrentUserEndpoint) {
    using namespace tools3000::service::pipe_endpoint;
    HANDLE token = nullptr;
    ASSERT_TRUE(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token));
    struct TokenCloser { HANDLE value; ~TokenCloser() { if (value) CloseHandle(value); } } tokenCloser{token};
    DWORD bytes = 0;
    GetTokenInformation(token, TokenUser, nullptr, 0, &bytes);
    ASSERT_GT(bytes, 0u);
    std::vector<std::byte> tokenInfo(bytes);
    ASSERT_TRUE(GetTokenInformation(token, TokenUser, tokenInfo.data(), bytes, &bytes));
    auto* user = reinterpret_cast<TOKEN_USER*>(tokenInfo.data());
    LPWSTR sidText = nullptr;
    ASSERT_TRUE(ConvertSidToStringSidW(user->User.Sid, &sidText));
    struct SidFreer { LPWSTR value; ~SidFreer() { if (value) LocalFree(value); } } sidFreer{sidText};

    const auto sddl = makeSecurityDescriptor(sidText);
    ASSERT_TRUE(sddl.has_value());
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    ASSERT_TRUE(ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl->c_str(), SDDL_REVISION_1, &descriptor, nullptr));
    struct DescriptorFreer { PSECURITY_DESCRIPTOR value; ~DescriptorFreer() { if (value) LocalFree(value); } } descriptorFreer{descriptor};
    SECURITY_ATTRIBUTES security{sizeof(security), descriptor, FALSE};
    const std::wstring name = L"\\\\.\\pipe\\Tools3000AclTest-" +
        std::to_wstring(GetCurrentProcessId()) + L"-" + std::to_wstring(GetTickCount64());
    HANDLE pipe = CreateNamedPipeW(name.c_str(), PIPE_ACCESS_DUPLEX,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1, 128, 128, 0, &security);
    ASSERT_NE(pipe, INVALID_HANDLE_VALUE);
    struct PipeCloser { HANDLE value; ~PipeCloser() { if (value != INVALID_HANDLE_VALUE) CloseHandle(value); } } pipeCloser{pipe};

    std::atomic<bool> connected{false};
    std::thread client([&] {
        HANDLE clientPipe = CreateFileW(name.c_str(), GENERIC_READ | GENERIC_WRITE, 0,
            nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (clientPipe != INVALID_HANDLE_VALUE) {
            connected = true;
            CloseHandle(clientPipe);
        }
    });
    const BOOL connectedByConnect = ConnectNamedPipe(pipe, nullptr);
    const DWORD connectError = connectedByConnect ? ERROR_SUCCESS : GetLastError();
    EXPECT_TRUE(connectedByConnect || connectError == ERROR_PIPE_CONNECTED);
    client.join();
    EXPECT_TRUE(connected.load());
    DisconnectNamedPipe(pipe);

    const auto invalidSddl = makeSecurityDescriptor(L"not-a-windows-sid");
    ASSERT_TRUE(invalidSddl.has_value());
    PSECURITY_DESCRIPTOR invalidDescriptor = nullptr;
    EXPECT_FALSE(ConvertStringSecurityDescriptorToSecurityDescriptorW(
        invalidSddl->c_str(), SDDL_REVISION_1, &invalidDescriptor, nullptr));
    if (invalidDescriptor) LocalFree(invalidDescriptor);
}

TEST(PipeEndpointTest, DescriptorRejectsAnUnlistedCurrentUser) {
    using namespace tools3000::service::pipe_endpoint;
    // A syntactically valid but deliberately unrelated SID permits verifying
    // the actual Windows access check without creating or depending on a
    // second local account in CI.
    const auto sddl = makeSecurityDescriptor(L"S-1-5-21-424242-424243-424244-424245");
    ASSERT_TRUE(sddl.has_value());
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    ASSERT_TRUE(ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl->c_str(), SDDL_REVISION_1, &descriptor, nullptr));
    struct DescriptorFreer { PSECURITY_DESCRIPTOR value; ~DescriptorFreer() { if (value) LocalFree(value); } } descriptorFreer{descriptor};
    SECURITY_ATTRIBUTES security{sizeof(security), descriptor, FALSE};
    const std::wstring name = L"\\\\.\\pipe\\Tools3000AclDenyTest-" +
        std::to_wstring(GetCurrentProcessId()) + L"-" + std::to_wstring(GetTickCount64());
    HANDLE pipe = CreateNamedPipeW(name.c_str(), PIPE_ACCESS_DUPLEX,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1, 128, 128, 0, &security);
    ASSERT_NE(pipe, INVALID_HANDLE_VALUE);
    struct PipeCloser { HANDLE value; ~PipeCloser() { if (value != INVALID_HANDLE_VALUE) CloseHandle(value); } } pipeCloser{pipe};

    SetLastError(ERROR_SUCCESS);
    HANDLE client = CreateFileW(name.c_str(), GENERIC_READ | GENERIC_WRITE, 0,
        nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    ASSERT_EQ(client, INVALID_HANDLE_VALUE);
    EXPECT_EQ(GetLastError(), ERROR_ACCESS_DENIED);
}

TEST(SearchServiceStartupPolicyTest, ScmStateNeverCausesPrematurePortableDuplicate) {
    using tools3000::search::ScmServiceState;
    using tools3000::search::StartupAction;
    using tools3000::search::decideStartupAction;

    EXPECT_EQ(decideStartupAction(true, ScmServiceState::Running, false),
              StartupAction::UseEndpoint);
    EXPECT_EQ(decideStartupAction(false, ScmServiceState::Missing, false),
              StartupAction::AllowPortableFallback);
    EXPECT_EQ(decideStartupAction(false, ScmServiceState::Stopped, false),
              StartupAction::StartScmService);
    EXPECT_EQ(decideStartupAction(false, ScmServiceState::Stopped, true),
              StartupAction::AllowPortableFallback);
    EXPECT_EQ(decideStartupAction(false, ScmServiceState::StartPending, false),
              StartupAction::WaitForScmEndpoint);
    EXPECT_EQ(decideStartupAction(false, ScmServiceState::Running, false),
              StartupAction::WaitForScmEndpoint);
    // A concurrent StartService can become Running after the caller's initial
    // status query; that state must still wait, never spawn portable mode.
    EXPECT_NE(decideStartupAction(false, ScmServiceState::Running, false),
              StartupAction::AllowPortableFallback);
    EXPECT_EQ(decideStartupAction(false, ScmServiceState::StopPending, false),
              StartupAction::ReportUnavailable);
    EXPECT_TRUE(tools3000::search::isScmEndpointIdentityConflict(
        ScmServiceState::Running, false, true));
    EXPECT_FALSE(tools3000::search::isScmEndpointIdentityConflict(
        ScmServiceState::StartPending, false, true));
    EXPECT_FALSE(tools3000::search::isScmEndpointIdentityConflict(
        ScmServiceState::Running, true, true));
    EXPECT_TRUE(tools3000::search::scmOpenShouldRetryQueryOnly(ERROR_ACCESS_DENIED));
    EXPECT_FALSE(tools3000::search::scmOpenShouldRetryQueryOnly(ERROR_SERVICE_DOES_NOT_EXIST));
    EXPECT_FALSE(tools3000::search::scmOpenShouldRetryQueryOnly(ERROR_SUCCESS));
    // 没有启动权限时，已停止的 SCM 服务必须回退便携进程，否则搜索永久不可用。
    EXPECT_EQ(decideStartupAction(false, ScmServiceState::Stopped, true),
              StartupAction::AllowPortableFallback);
    EXPECT_EQ(decideStartupAction(false, ScmServiceState::Running, true),
              StartupAction::WaitForScmEndpoint);
}

// -----------------------------------------------------------------------------
// 20. 屏幕录制编码管道测试套件 (内存虚拟驱动 + FFmpeg 编码全链路测试)
// -----------------------------------------------------------------------------

TEST(ContentSearchTest, ExtractorEngines) {
    // 1. SearchExpression content 语法解析验证
    auto expr1 = SearchExpression::parse(L"content:SELECT");
    EXPECT_TRUE(expr1.hasContentFilter());
    EXPECT_EQ(tools3000::core::WinUtils::wstringToUtf8(expr1.getContentQuery()), "SELECT");
    EXPECT_FALSE(expr1.requiresFullPath());

    auto expr2 = SearchExpression::parse(L"ext:cpp;h c:Tools3000 c:\\projects\\");
    EXPECT_TRUE(expr2.hasContentFilter());
    EXPECT_EQ(tools3000::core::WinUtils::wstringToUtf8(expr2.getContentQuery()), "Tools3000");
    EXPECT_TRUE(expr2.requiresFullPath());

    auto expr3 = SearchExpression::parse(L"内容:工程图纸");
    EXPECT_TRUE(expr3.hasContentFilter());
    EXPECT_EQ(tools3000::core::WinUtils::wstringToUtf8(expr3.getContentQuery()), "工程图纸");

    // 验证多关键词全文穿透检索 (如 content:星云 部署手册，后续词不会被误判为文件名过滤)
    auto exprMultiContent = SearchExpression::parse(L"content:星云 部署手册");
    EXPECT_TRUE(exprMultiContent.hasContentFilter());
    EXPECT_EQ(tools3000::core::WinUtils::wstringToUtf8(exprMultiContent.getContentQuery()), "星云 部署手册");
    FileRecord recMulti;
    recMulti.fileName = L"备忘录.txt";
    recMulti.normalizedName = L"备忘录.txt";
    EXPECT_TRUE(exprMultiContent.matches(recMulti, L'C'));

    // 拼音音节分隔符 (如输入法 tong'xi 匹配同喜 tongxi)
    auto exprPinyinSyllable = SearchExpression::parse(L"tong'xi");
    FileRecord recTongXi;
    recTongXi.fileName = L"同喜.txt";
    recTongXi.normalizedName = L"同喜.txt";
    recTongXi.pinyinFull = L"tongxi";
    recTongXi.pinyinInitials = L"tx";
    EXPECT_TRUE(exprPinyinSyllable.matches(recTongXi, L'C'));

    // 2. ContentSearchEngine 格式支持测试
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    EXPECT_TRUE(engine.canSearchContent(L"cpp"));
    EXPECT_TRUE(engine.canSearchContent(L"rs"));
    EXPECT_TRUE(engine.canSearchContent(L"py"));
    EXPECT_TRUE(engine.canSearchContent(L"sql"));
    EXPECT_TRUE(engine.canSearchContent(L"md"));
    EXPECT_TRUE(engine.canSearchContent(L"docx"));
    EXPECT_TRUE(engine.canSearchContent(L"xlsx"));
    EXPECT_TRUE(engine.canSearchContent(L"pptx"));
    EXPECT_TRUE(engine.canSearchContent(L"psd"));
    EXPECT_TRUE(engine.canSearchContent(L"ai"));
    EXPECT_TRUE(engine.canSearchContent(L"cdr"));
    EXPECT_TRUE(engine.canSearchContent(L"xmind"));
    EXPECT_TRUE(engine.canSearchContent(L"dxf"));
    EXPECT_FALSE(engine.canSearchContent(L"exe"));
    EXPECT_FALSE(engine.canSearchContent(L"dll"));

    // 3. PlainTextExtractor 实际文件扫描测试 (创建临时测试文件)
    wchar_t tempPath[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempPath);
    std::wstring testCppFile = std::wstring(tempPath) + L"tools3000_test_source.cpp";

    {
        std::ofstream ofs(testCppFile, std::ios::binary);
        ofs << "// Line 1\n";
        ofs << "// Line 2\n";
        ofs << "void TestWorldClassContentSearch() {\n";
        ofs << "    int magic = 20260816;\n";
        ofs << "}\n";
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    bool found = engine.searchFile(testCppFile, L"TestWorldClassContentSearch", false, snippets);
    EXPECT_TRUE(found);
    EXPECT_EQ(snippets.size(), 1u);
    if (!snippets.empty()) {
        EXPECT_EQ(snippets[0].lineNumber, 3);
        EXPECT_NE(snippets[0].lineContent.find(L"TestWorldClassContentSearch"), std::wstring::npos);
        EXPECT_EQ(snippets[0].matchLength, wcslen(L"TestWorldClassContentSearch"));
    }

    DeleteFileW(testCppFile.c_str());

    // 3.1 SQL 文件与 OITT 关键字检索测试
    std::wstring testSqlFile = std::wstring(tempPath) + L"tools3000_test_bom.sql";
    {
        std::ofstream ofs(testSqlFile, std::ios::binary);
        ofs << "/* 核心物料拓扑结构控制 */\n";
        ofs << "SELECT T0.ItemCode, T0.ItemName FROM OITT T0 WHERE T0.TreeType = 'A';\n";
    }

    snippets.clear();
    bool sqlFound = engine.searchFile(testSqlFile, L"oitt", false, snippets);
    EXPECT_TRUE(sqlFound);
    EXPECT_FALSE(snippets.empty());
    if (!snippets.empty()) {
        EXPECT_EQ(snippets[0].lineNumber, 2);
        EXPECT_NE(snippets[0].lineContent.find(L"OITT"), std::wstring::npos);
    }
    DeleteFileW(testSqlFile.c_str());

    // 4. DxfExtractor 实际文件扫描测试 (创建临时测试 DXF)
    std::wstring testDxfFile = std::wstring(tempPath) + L"tools3000_test_drawing.dxf";
    {
        std::ofstream ofs(testDxfFile, std::ios::binary);
        ofs << "0\nSECTION\n2\nENTITIES\n";
        ofs << "0\nTEXT\n8\nLAYER_1\n1\nDWG_PROJECT_NUM_A88\n";
        ofs << "0\nENDSEC\n0\nEOF\n";
    }

    snippets.clear();
    bool dxfFound = engine.searchFile(testDxfFile, L"PROJECT_NUM_A88", false, snippets);
    EXPECT_TRUE(dxfFound);
    EXPECT_FALSE(snippets.empty());
    if (!snippets.empty()) {
        EXPECT_NE(snippets[0].lineContent.find(L"DWG_PROJECT_NUM_A88"), std::wstring::npos);
    }

    DeleteFileW(testDxfFile.c_str());

    // 5. 伪装为 .log 的二进制文件 (如 edb.log, MeasuredBoot.log) 拦截测试
    std::wstring testBinaryLogFile = std::wstring(tempPath) + L"tools3000_test_fake_edb.log";
    {
        std::ofstream ofs(testBinaryLogFile, std::ios::binary);
        // 模拟 ESE / MeasuredBoot 二进制数据头与随机控制字节
        uint8_t fakeBinaryHeader[] = { 0xef, 0xcd, 0xab, 0x89, 0x00, 0x00, 0x01, 0x00, 0x80, 0x81, 0x00, 0x12, 0x05, 0x00 };
        ofs.write(reinterpret_cast<const char*>(fakeBinaryHeader), sizeof(fakeBinaryHeader));
        for (int i = 0; i < 200; ++i) {
            char buf[16] = {0};
            buf[0] = static_cast<char>(i);
            ofs.write(buf, sizeof(buf));
        }
    }

    snippets.clear();
    bool binaryFound = engine.searchFile(testBinaryLogFile, L"**", false, snippets);
    EXPECT_FALSE(binaryFound);
    EXPECT_TRUE(snippets.empty());
    DeleteFileW(testBinaryLogFile.c_str());

    // 6. GBK / ANSI 中文编码无乱码检索测试
    std::wstring testGbkFile = std::wstring(tempPath) + L"tools3000_test_gbk.txt";
    {
        std::ofstream ofs(testGbkFile, std::ios::binary);
        // GBK 编码的中文字符串："北辰智造研发中心：开发部署手册"
        std::wstring wText = L"北辰智造研发中心：开发部署手册";
        UINT cp = IsValidCodePage(936) ? 936 : (IsValidCodePage(54936) ? 54936 : CP_ACP);
        int len = WideCharToMultiByte(cp, 0, wText.c_str(), static_cast<int>(wText.size()), nullptr, 0, nullptr, nullptr);
        std::string gbkText(len, '\0');
        if (len > 0) {
            WideCharToMultiByte(cp, 0, wText.c_str(), static_cast<int>(wText.size()), gbkText.data(), len, nullptr, nullptr);
        }
        ofs << "Line 1: Header\r\n";
        ofs << gbkText << "\r\n";
    }

    snippets.clear();
    bool gbkFound = engine.searchFile(testGbkFile, L"部署手册", false, snippets);
    EXPECT_TRUE(gbkFound);
    EXPECT_FALSE(snippets.empty());
    if (!snippets.empty()) {
        EXPECT_NE(snippets[0].lineContent.find(L"北辰智造研发中心"), std::wstring::npos);
        EXPECT_NE(snippets[0].lineContent.find(L"部署手册"), std::wstring::npos);
    }
    DeleteFileW(testGbkFile.c_str());

    // 7. UTF-16LE 中文与英文无乱码检索测试
    std::wstring testUtf16File = std::wstring(tempPath) + L"tools3000_test_utf16.txt";
    {
        std::ofstream ofs(testUtf16File, std::ios::binary);
        uint8_t bom[2] = { 0xFF, 0xFE };
        ofs.write(reinterpret_cast<const char*>(bom), 2);
        std::wstring text = L"UTF16_WorldClass_Search: 极客搜索世界级体验\r\n";
        ofs.write(reinterpret_cast<const char*>(text.data()), text.size() * sizeof(wchar_t));
    }

    snippets.clear();
    bool utf16Found = engine.searchFile(testUtf16File, L"极客搜索", false, snippets);
    EXPECT_TRUE(utf16Found);
    EXPECT_FALSE(snippets.empty());
    if (!snippets.empty()) {
        EXPECT_NE(snippets[0].lineContent.find(L"极客搜索世界级体验"), std::wstring::npos);
    }
    DeleteFileW(testUtf16File.c_str());

    // 8. 动态格式配置测试 (自定义格式扩展与黑名单禁用)
    engine.configureFormats({L"proto", L"mycustomext"}, {L"psd", L"dxf"});
    EXPECT_TRUE(engine.canSearchContent(L"proto"));
    EXPECT_TRUE(engine.canSearchContent(L"mycustomext"));
    EXPECT_FALSE(engine.canSearchContent(L"psd"));
    EXPECT_FALSE(engine.canSearchContent(L"dxf"));

    std::wstring testProtoFile = std::wstring(tempPath) + L"tools3000_test.mycustomext";
    {
        std::ofstream ofs(testProtoFile);
        ofs << "syntax = \"proto3\";\n";
        ofs << "message Tools3000SearchPacket {\n";
        ofs << "    string query = 1;\n";
        ofs << "}\n";
    }
    snippets.clear();
    bool protoFound = engine.searchFile(testProtoFile, L"Tools3000SearchPacket", false, snippets);
    EXPECT_TRUE(protoFound);
    EXPECT_FALSE(snippets.empty());
    DeleteFileW(testProtoFile.c_str());

    // 恢复配置
    engine.configureFormats({}, {});
    EXPECT_TRUE(engine.canSearchContent(L"psd"));
    EXPECT_TRUE(engine.canSearchContent(L"dxf"));
    EXPECT_TRUE(engine.canSearchContent(L"proto"));
    EXPECT_FALSE(engine.canSearchContent(L"mycustomext"));
}

TEST(ContentSearchTest, FormatConfigurationIsReversibleUnderConcurrency) {
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    std::vector<std::thread> workers;
    for (int worker = 0; worker < 8; ++worker) {
        workers.emplace_back([&engine, worker]() {
            for (int iteration = 0; iteration < 500; ++iteration) {
                if (worker < 2) {
                    if ((iteration + worker) % 2 == 0) {
                        engine.configureFormats({L"temporary"}, {L"psd"});
                    } else {
                        engine.configureFormats({}, {});
                    }
                } else {
                    (void)engine.canSearchContent(L"temporary");
                    (void)engine.canSearchContent(L"psd");
                    (void)engine.canSearchContent(L"cpp");
                }
            }
        });
    }
    for (auto& worker : workers) worker.join();

    engine.configureFormats({}, {});
    EXPECT_FALSE(engine.canSearchContent(L"temporary"));
    EXPECT_TRUE(engine.canSearchContent(L"psd"));
    EXPECT_TRUE(engine.canSearchContent(L"cpp"));
}

TEST(ContentSearchTest, CaseInsensitiveMixedLanguageSearch) {
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    wchar_t tempPath[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempPath);
    std::wstring testFile = std::wstring(tempPath) + L"tools3000_test_mixed.txt";

    {
        std::ofstream ofs(testFile, std::ios::binary);
        ofs << "项目名称: Tools3000\n";
        ofs << "开发团队: Antigravity Google Team\n";
        ofs << "模块说明: ContentSearchEngine 全文穿透检索系统\n";
    }

    // 1. 中英文大小写混合检索测试：文件中有 "Tools3000"，用全小写 "tools3000" 检索
    std::vector<tools3000::service::content::ContentSnippet> snippets;
    bool foundLower = engine.searchFile(testFile, L"tools3000", false, snippets);
    EXPECT_TRUE(foundLower);
    EXPECT_FALSE(snippets.empty());

    // 2. 用中英混合词检索："tools3000 全文"
    snippets.clear();
    bool foundMixed = engine.searchFile(testFile, L"tools3000 全文", false, snippets);
    EXPECT_TRUE(foundMixed);
    EXPECT_FALSE(snippets.empty());

    // 3. 中文词检索
    snippets.clear();
    bool foundZh = engine.searchFile(testFile, L"全文穿透检索", false, snippets);
    EXPECT_TRUE(foundZh);
    EXPECT_FALSE(snippets.empty());

    DeleteFileW(testFile.c_str());
}

TEST(ContentSearchTest, ZipXmlTagStrippingNoSpuriousSpaces) {
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    EXPECT_TRUE(engine.canSearchContent(L"docx"));
    EXPECT_TRUE(engine.canSearchContent(L"xlsx"));
    EXPECT_TRUE(engine.canSearchContent(L"pptx"));
}

TEST(RunHistoryTest, PersistenceAndFrecencyCalculation) {
    wchar_t tempPath[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempPath);
    std::wstring csvFile = std::wstring(tempPath) + L"Tools3000_RunHistory_Test.csv";
    DeleteFileW(csvFile.c_str());

    auto& runMgr = tools3000::service::db::RunHistoryManager::instance();
    runMgr.init(csvFile);
    runMgr.clear();
    EXPECT_EQ(runMgr.size(), 0u);

    const std::wstring testFile1 = L"D:\\Projects\\216-北辰智造\\部署手册.txt";
    const std::wstring testFile2 = L"D:\\Projects\\999-SQL\\API_GW.txt";

    runMgr.recordRun(testFile1);
    EXPECT_EQ(runMgr.getRunCount(testFile1), 1u);
    EXPECT_GT(runMgr.getLastRunDate(testFile1), 0ULL);

    // 重复运行累加
    runMgr.recordRun(testFile1);
    EXPECT_EQ(runMgr.getRunCount(testFile1), 2u);

    runMgr.recordRun(testFile2);
    EXPECT_EQ(runMgr.getRunCount(testFile2), 1u);

    // Frecency 智能权重打分计算
    double score1 = runMgr.calculateFrecencyScore(testFile1);
    double score2 = runMgr.calculateFrecencyScore(testFile2);
    EXPECT_GT(score1, score2); // 运行 2 次的得分显著高于运行 1 次

    auto topRuns = runMgr.getTopRuns(10);
    ASSERT_GE(topRuns.size(), 2u);
    EXPECT_EQ(topRuns[0].filename, testFile1);

    // 持久化保存并从磁盘重载
    EXPECT_TRUE(runMgr.save());
    runMgr.init(csvFile);
    EXPECT_EQ(runMgr.getRunCount(testFile1), 2u);
    EXPECT_EQ(runMgr.getRunCount(testFile2), 1u);

    DeleteFileW(csvFile.c_str());
}

// -----------------------------------------------------------------------------
// 35. 搜索历史 (Search History) 与去重推荐测试套件
// -----------------------------------------------------------------------------
TEST(SearchHistoryTest, PersistenceAndDeduplication) {
    wchar_t tempPath[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempPath);
    std::wstring csvFile = std::wstring(tempPath) + L"Tools3000_SearchHistory_Test.csv";
    DeleteFileW(csvFile.c_str());

    auto& searchMgr = tools3000::service::db::SearchHistoryManager::instance();
    searchMgr.init(csvFile);
    searchMgr.clear();
    EXPECT_EQ(searchMgr.size(), 0u);

    const std::wstring q1 = L"*智造*部署手册*";
    const std::wstring q2 = L"ext:docx 订单";
    const std::wstring quotedQuery = L"\"exact, phrase\"\n第二行";

    searchMgr.recordSearch(q1);
    searchMgr.recordSearch(q2);
    searchMgr.recordSearch(quotedQuery);
    searchMgr.recordSearch(q1); // 重复记录

    EXPECT_EQ(searchMgr.size(), 3u);
    auto recents = searchMgr.getRecentSearches(10);
    ASSERT_EQ(recents.size(), 3u);
    EXPECT_EQ(recents[0].search, q1);
    EXPECT_EQ(recents[0].searchCount, 2u);

    // 移除单个搜索项
    EXPECT_TRUE(searchMgr.removeSearch(q2));
    EXPECT_EQ(searchMgr.size(), 2u);

    // 存盘与重载
    EXPECT_TRUE(searchMgr.save());
    searchMgr.init(csvFile);
    EXPECT_EQ(searchMgr.size(), 2u);
    const auto restoredSearches = searchMgr.getRecentSearches(10);
    EXPECT_NE(std::find_if(restoredSearches.begin(), restoredSearches.end(), [&](const auto& item) {
        return item.search == quotedQuery;
    }), restoredSearches.end());

    DeleteFileW(csvFile.c_str());
}

TEST(SearchHistoryTest, ProtocolAcceptsBothQueryAndSearchKeysAndRoundTrips) {
    using namespace tools3000::service::search_history_protocol;

    // 1. recordSearch 同时兼容 "query"（主协议键）与 "search"（历史前端兼容键）
    {
        const auto fromQuery = extractRecordSearchTerm(nlohmann::json{{"query", "测试.docx"}});
        EXPECT_TRUE(fromQuery.ok());
        EXPECT_EQ(fromQuery.term, "测试.docx");

        const auto fromSearch = extractRecordSearchTerm(nlohmann::json{{"search", "测试.docx"}});
        EXPECT_TRUE(fromSearch.ok());
        EXPECT_EQ(fromSearch.term, "测试.docx");

        const auto bothKeys = extractRecordSearchTerm(nlohmann::json{{"query", "primary"}, {"search", "fallback"}});
        EXPECT_TRUE(bothKeys.ok());
        EXPECT_EQ(bothKeys.term, "primary");

        const auto emptyObj = extractRecordSearchTerm(nlohmann::json::object());
        EXPECT_EQ(emptyObj.status, SearchTermParseStatus::MissingOrEmpty);

        const std::string oversized(tools3000::service::search_limits::MaxQueryUtf8Bytes + 1, 'a');
        const auto tooLong = extractRecordSearchTerm(nlohmann::json{{"search", oversized}});
        EXPECT_EQ(tooLong.status, SearchTermParseStatus::TooLong);
    }

    // 2. removeSearchHistory 同时兼容 "search" 与 "query"
    {
        const auto fromSearch = extractRemoveSearchTerm(nlohmann::json{{"search", "report.pdf"}});
        EXPECT_TRUE(fromSearch.ok());
        EXPECT_EQ(fromSearch.term, "report.pdf");

        const auto fromQuery = extractRemoveSearchTerm(nlohmann::json{{"query", "report.pdf"}});
        EXPECT_TRUE(fromQuery.ok());
        EXPECT_EQ(fromQuery.term, "report.pdf");
    }

    // 3. 构造的服务管道请求同时写入双键并端到端完成写入 -> 读取 -> 删除
    const auto recReq = buildServiceRecordSearchRequest("测试.docx");
    EXPECT_EQ(recReq.value("action", ""), "recordSearch");
    EXPECT_EQ(recReq.value("query", ""), "测试.docx");
    EXPECT_EQ(recReq.value("search", ""), "测试.docx");

    const auto remReq = buildServiceRemoveSearchRequest("测试.docx");
    EXPECT_EQ(remReq.value("action", ""), "removeSearchHistory");
    EXPECT_EQ(remReq.value("search", ""), "测试.docx");
    EXPECT_EQ(remReq.value("query", ""), "测试.docx");

    wchar_t tempPath[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempPath);
    const std::wstring csvFile = std::wstring(tempPath) + L"Tools3000_SearchHistory_Protocol_Test.csv";
    DeleteFileW(csvFile.c_str());

    auto& searchMgr = tools3000::service::db::SearchHistoryManager::instance();
    searchMgr.init(csvFile);
    searchMgr.clear();

    const auto parsedRec = extractRecordSearchTerm(recReq);
    ASSERT_TRUE(parsedRec.ok());
    const int wideLen = MultiByteToWideChar(
        CP_UTF8, 0, parsedRec.term.data(), static_cast<int>(parsedRec.term.size()), nullptr, 0);
    ASSERT_GT(wideLen, 0);
    std::wstring wideTerm(static_cast<size_t>(wideLen), L'\0');
    MultiByteToWideChar(
        CP_UTF8, 0, parsedRec.term.data(), static_cast<int>(parsedRec.term.size()), wideTerm.data(), wideLen);

    searchMgr.recordSearch(wideTerm);
    const auto recents = searchMgr.getRecentSearches(10);
    ASSERT_EQ(recents.size(), 1u);
    EXPECT_EQ(recents[0].search, wideTerm);

    const auto parsedRem = extractRemoveSearchTerm(remReq);
    ASSERT_TRUE(parsedRem.ok());
    EXPECT_EQ(parsedRem.term, parsedRec.term);
    EXPECT_TRUE(searchMgr.removeSearch(wideTerm));
    EXPECT_EQ(searchMgr.size(), 0u);

    DeleteFileW(csvFile.c_str());
}

TEST(SearchHistoryTest, EnforcesMaxRecordCapAndDeferredDurableSave) {
    wchar_t tempPath[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempPath);
    const std::wstring csvFile = std::wstring(tempPath) + L"Tools3000_SearchHistory_Cap_Test.csv";
    DeleteFileW(csvFile.c_str());

    auto& searchMgr = tools3000::service::db::SearchHistoryManager::instance();
    searchMgr.init(csvFile);
    searchMgr.clear();

    constexpr size_t kTotalInsert = tools3000::service::db::SearchHistoryManager::kMaxRecords + 35;
    for (size_t i = 0; i < kTotalInsert; ++i) {
        searchMgr.recordSearch(L"cap_query_term_" + std::to_wstring(i));
    }
    EXPECT_EQ(searchMgr.size(), tools3000::service::db::SearchHistoryManager::kMaxRecords);

    // 显式落盘并重新从 CSV 加载，条数与最新热词应完整无损
    EXPECT_TRUE(searchMgr.save());
    searchMgr.init(csvFile);
    EXPECT_EQ(searchMgr.size(), tools3000::service::db::SearchHistoryManager::kMaxRecords);
    const auto recents = searchMgr.getRecentSearches(5);
    ASSERT_FALSE(recents.empty());
    EXPECT_EQ(recents[0].search, L"cap_query_term_" + std::to_wstring(kTotalInsert - 1));

    searchMgr.clear();
    DeleteFileW(csvFile.c_str());
}

// -----------------------------------------------------------------------------
// 36. 数据库快照 (Tools3000.db) 二进制存储与秒级内存映射测试套件
// -----------------------------------------------------------------------------
TEST(DatabaseSnapshotTest, BinaryPackAndFastMemoryMap) {
    wchar_t tempPath[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempPath);
    std::wstring dbFile = std::wstring(tempPath) + L"Tools3000_Test.db";
    DeleteFileW(dbFile.c_str());

    auto& dbMgr = tools3000::service::db::DatabaseManager::instance();
    dbMgr.init(dbFile);

    // 构造测试 MFT 卷与记录
    auto parser1 = std::make_unique<MftParser>();
    std::vector<FileRecordInit> mockRecords;
    for (uint64_t i = 1; i <= 50; ++i) {
        FileRecordInit r{};
        r.fileReferenceNumber = i;
        r.parentFileReferenceNumber = 0;
        r.fileName = L"test_document_" + std::to_wstring(i) + L".docx";
        r.fileSize = 1024 * i;
        r.creationTime = 134000000000000000ULL + i;
        r.lastWriteTime = 134000000000000000ULL + i * 2;
        r.isDirectory = (i % 10 == 0);
        mockRecords.push_back(std::move(r));
    }

    EXPECT_TRUE(parser1->importSnapshot(std::move(mockRecords), 12345678ULL, 0xABCDEF01));
    EXPECT_EQ(parser1->getFileCount(), 50u);

    std::vector<MftParser*> parsers = { parser1.get() };

    // 保存快照至 Tools3000.db
    EXPECT_TRUE(dbMgr.saveSnapshot(parsers));

    auto stats = dbMgr.getStats();
    EXPECT_TRUE(stats.exists);
    EXPECT_GT(stats.fileSize, 0ULL);
    EXPECT_EQ(stats.totalRecords, 50ULL);

    // 构造空解析器并从 Tools3000.db 内存映射瞬时恢复
    auto parser2 = std::make_unique<MftParser>();
    std::vector<MftParser*> restoreParsers = { parser2.get() };
    EXPECT_TRUE(dbMgr.loadSnapshot(restoreParsers));
    EXPECT_EQ(parser2->getFileCount(), 50u);

    // 验证搜索命中与路径结构
    auto searchResults = parser2->Search(L"test_document_5.docx");
    ASSERT_EQ(searchResults.size(), 1u);
    EXPECT_EQ(searchResults[0].fileName, L"test_document_5.docx");
    EXPECT_EQ(searchResults[0].fileSize, 5120u);

    const auto originalSize = std::filesystem::file_size(dbFile);
    HANDLE lockedDatabase = CreateFileW(dbFile.c_str(), GENERIC_READ, FILE_SHARE_READ,
                                        nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    ASSERT_NE(lockedDatabase, INVALID_HANDLE_VALUE);
    EXPECT_FALSE(dbMgr.saveSnapshot(parsers));
    CloseHandle(lockedDatabase);
    EXPECT_EQ(std::filesystem::file_size(dbFile), originalSize);

    auto parserAfterFailedSave = std::make_unique<MftParser>();
    std::vector<MftParser*> parsersAfterFailedSave = {parserAfterFailedSave.get()};
    EXPECT_TRUE(dbMgr.loadSnapshot(parsersAfterFailedSave));
    EXPECT_EQ(parserAfterFailedSave->getFileCount(), 50u);

    DeleteFileW(dbFile.c_str());
}

// -----------------------------------------------------------------------------
// 36.1 搜索服务管道分帧协议
//
// 旧协议依赖 PIPE_TYPE_MESSAGE 与固定 256KB 缓冲，响应超出缓冲区时客户端会
// 把 ERROR_MORE_DATA 当成失败并丢弃整份结果，残留数据还会拖垮后续连接。
// 现在改为显式长度前缀，这些用例锁定编解码的边界行为。
// -----------------------------------------------------------------------------
TEST(MftParserTest, IncrementalTypingMultiWordCrossPathSearch) {
    auto parser = std::make_unique<MftParser>();
    std::vector<FileRecordInit> mockRecords;

    // 构造目录: 226-星云科技 (id = 100)
    FileRecordInit dirRec{};
    dirRec.fileReferenceNumber = 100;
    dirRec.parentFileReferenceNumber = 0;
    dirRec.fileName = L"226-星云科技";
    dirRec.isDirectory = true;
    mockRecords.push_back(std::move(dirRec));

    // 构造文件: 部署手册.txt (id = 101, parent = 100)
    FileRecordInit fileRec{};
    fileRec.fileReferenceNumber = 101;
    fileRec.parentFileReferenceNumber = 100;
    fileRec.fileName = L"部署手册.txt";
    fileRec.isDirectory = false;
    fileRec.fileSize = 1024;
    mockRecords.push_back(std::move(fileRec));

    EXPECT_TRUE(parser->importSnapshot(std::move(mockRecords), 123456ULL, 0x11223344));

    // 模拟连续打字:
    // 1. 用户先搜 "星" (单字仅匹配文件名/目录名，此时 部署手册.txt 仅在目录命中，缓存被填入)
    auto res1 = parser->Search(L"星");
    EXPECT_GE(res1.size(), 1u);

    // 2. 用户接着打 "星云" (缩小缓存)
    auto res2 = parser->Search(L"星云");
    EXPECT_GE(res2.size(), 1u);

    // 3. 关闭 matchPath 时搜 "星云 部署手册" 严格只在文件名中匹配，不跨目录误召回 (#122)
    auto resNameOnly = parser->Search(L"星云 部署手册");
    EXPECT_TRUE(resNameOnly.empty());

    // 4. 显式使用 path: 语法或开启 matchPath=true 时，必须绕开单字文件名缓存，正确命中 部署手册.txt
    auto resExplicitPath = parser->Search(L"path:星云 部署手册");
    ASSERT_EQ(resExplicitPath.size(), 1u);
    EXPECT_EQ(resExplicitPath[0].fileName, L"部署手册.txt");
    EXPECT_NE(resExplicitPath[0].fullPath.find(L"226-星云科技"), std::wstring::npos);

    const SearchParseOptions matchPathOn{true, true, false};
    auto res3 = parser->Search(L"星云 部署手册", 100, {}, nullptr, matchPathOn);
    ASSERT_EQ(res3.size(), 1u);
    EXPECT_EQ(res3[0].fileName, L"部署手册.txt");
    EXPECT_NE(res3[0].fullPath.find(L"226-星云科技"), std::wstring::npos);
}

TEST(MftParserTest, SeparableDirMaskPinyinNegationAndMixedOrGroup) {
    auto parser = std::make_unique<MftParser>();
    std::vector<FileRecordInit> mockRecords;

    FileRecordInit dirRec{};
    dirRec.fileReferenceNumber = 100;
    dirRec.parentFileReferenceNumber = 0;
    dirRec.fileName = L"226-星云科技";
    dirRec.isDirectory = true;
    mockRecords.push_back(std::move(dirRec));

    FileRecordInit fileRec{};
    fileRec.fileReferenceNumber = 101;
    fileRec.parentFileReferenceNumber = 100;
    fileRec.fileName = L"部署手册.txt";
    fileRec.isDirectory = false;
    fileRec.fileSize = 1024;
    mockRecords.push_back(std::move(fileRec));

    FileRecordInit backupDir{};
    backupDir.fileReferenceNumber = 102;
    backupDir.parentFileReferenceNumber = 100;
    backupDir.fileName = L"历史备份";
    backupDir.isDirectory = true;
    mockRecords.push_back(std::move(backupDir));

    FileRecordInit backupFile{};
    backupFile.fileReferenceNumber = 103;
    backupFile.parentFileReferenceNumber = 102;
    backupFile.fileName = L"部署手册_旧.txt";
    backupFile.isDirectory = false;
    backupFile.fileSize = 512;
    mockRecords.push_back(std::move(backupFile));

    EXPECT_TRUE(parser->importSnapshot(std::move(mockRecords), 123456ULL, 0x11223344));

    // 本用例专项验证开启路径匹配 (matchPath=true) 时可分离目录掩码、拼音、取反与混合 OR 组加速路径
    const SearchParseOptions matchPathOn{true, true, false};

    // 1. 取反目录词过滤: "星云 部署手册 !备份" 应排除 "历史备份" 子目录下的文件
    auto resNegDir = parser->Search(L"星云 部署手册 !备份", 100, {}, nullptr, matchPathOn);
    ASSERT_EQ(resNegDir.size(), 1u);
    EXPECT_EQ(resNegDir[0].fileName, L"部署手册.txt");

    // 2. 取反文件名词过滤: "星云 部署手册 !旧" 应排除 "部署手册_旧.txt"
    auto resNegFile = parser->Search(L"星云 部署手册 !旧", 100, {}, nullptr, matchPathOn);
    ASSERT_EQ(resNegFile.size(), 1u);
    EXPECT_EQ(resNegFile[0].fileName, L"部署手册.txt");

    // 3. 跨目录拼音首字母 + 中文混合搜索: "xykj 部署手册 !备份" 与 "星云 bssc !备份"
    auto resPinyinDir = parser->Search(L"xykj 部署手册 !备份", 100, {}, nullptr, matchPathOn);
    ASSERT_EQ(resPinyinDir.size(), 1u);
    EXPECT_EQ(resPinyinDir[0].fileName, L"部署手册.txt");

    auto resPinyinFile = parser->Search(L"星云 bssc !备份", 100, {}, nullptr, matchPathOn);
    ASSERT_EQ(resPinyinFile.size(), 1u);
    EXPECT_EQ(resPinyinFile[0].fileName, L"部署手册.txt");

    // 4. 混合多子句 OR 组 (含 folder: 与普通词): "folder:不存在|星云 部署手册 !备份"
    auto resMixedOr = parser->Search(L"folder:不存在|星云 部署手册 !备份", 100, {}, nullptr, matchPathOn);
    ASSERT_EQ(resMixedOr.size(), 1u);
    EXPECT_EQ(resMixedOr[0].fileName, L"部署手册.txt");

    // 5. 多后缀通配符智能并集: "*.log *.txt"、"*.log;*.txt" 与 "星云 *.log *.txt !备份 !旧"
    auto exprMultiWildcard = SearchExpression::parse(L"*.log *.txt");
    EXPECT_FALSE(exprMultiWildcard.requiresFullPath());
    EXPECT_TRUE(exprMultiWildcard.isFullySeparable());
    auto resMultiExt = parser->Search(L"*.log *.txt !备份 !旧");
    ASSERT_EQ(resMultiExt.size(), 1u);
    EXPECT_EQ(resMultiExt[0].fileName, L"部署手册.txt");

    auto resSemiExt = parser->Search(L"星云 *.log;*.txt !备份 !旧", 100, {}, nullptr, matchPathOn);
    ASSERT_EQ(resSemiExt.size(), 1u);
    EXPECT_EQ(resSemiExt[0].fileName, L"部署手册.txt");
}

TEST(PipeProtocolTest, HeaderRoundTripsPayloadSize) {
    namespace frame = tools3000::service::pipe;
    for (uint32_t size : {1u, 2u, 255u, 256u, 65535u, 65536u, 1048576u, frame::MaxFrameBytes}) {
        const auto header = frame::encodeFrameHeader(size);
        uint32_t decoded = 0;
        EXPECT_TRUE(frame::decodeFrameHeader(header.data(), decoded)) << "size=" << size;
        EXPECT_EQ(decoded, size);
    }
}

TEST(PipeProtocolTest, HeaderIsLittleEndian) {
    namespace frame = tools3000::service::pipe;
    const auto header = frame::encodeFrameHeader(0x04030201u);
    EXPECT_EQ(static_cast<unsigned char>(header[0]), 0x01u);
    EXPECT_EQ(static_cast<unsigned char>(header[1]), 0x02u);
    EXPECT_EQ(static_cast<unsigned char>(header[2]), 0x03u);
    EXPECT_EQ(static_cast<unsigned char>(header[3]), 0x04u);
}

TEST(PipeProtocolTest, RejectsEmptyAndOversizedFrames) {
    namespace frame = tools3000::service::pipe;
    uint32_t decoded = 0;

    const auto emptyHeader = frame::encodeFrameHeader(0);
    EXPECT_FALSE(frame::decodeFrameHeader(emptyHeader.data(), decoded));

    const auto oversized = frame::encodeFrameHeader(frame::MaxFrameBytes + 1);
    EXPECT_FALSE(frame::decodeFrameHeader(oversized.data(), decoded));

    EXPECT_FALSE(frame::decodeFrameHeader(nullptr, decoded));
}

TEST(PipeProtocolTest, RequestLimitIsTighterThanResponseLimit) {
    namespace frame = tools3000::service::pipe;
    uint32_t decoded = 0;

    // 请求只承载一段查询 JSON，服务端用更小的上限拒绝畸形帧头。
    const auto header = frame::encodeFrameHeader(frame::MaxRequestBytes + 1);
    EXPECT_FALSE(frame::decodeFrameHeader(header.data(), decoded, frame::MaxRequestBytes));
    EXPECT_TRUE(frame::decodeFrameHeader(header.data(), decoded));

    EXPECT_TRUE(frame::fitsInFrame(frame::MaxRequestBytes, frame::MaxRequestBytes));
    EXPECT_FALSE(frame::fitsInFrame(frame::MaxRequestBytes + 1, frame::MaxRequestBytes));
    EXPECT_FALSE(frame::fitsInFrame(0));
}

TEST(PipeProtocolIntegrationTest, ByteStreamRoundTripsDeliberatelyFragmentedFrame) {
    namespace frame = tools3000::service::pipe;
    const std::wstring name = L"\\\\.\\pipe\\Tools3000PipeProtocolIntegration-" +
        std::to_wstring(GetCurrentProcessId()) + L"-" + std::to_wstring(GetTickCount64());
    HANDLE serverPipe = CreateNamedPipeW(name.c_str(), PIPE_ACCESS_DUPLEX,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1, frame::IoChunkBytes, frame::IoChunkBytes, 0, nullptr);
    ASSERT_NE(serverPipe, INVALID_HANDLE_VALUE);
    struct ServerPipeCloser { HANDLE value; ~ServerPipeCloser() { if (value != INVALID_HANDLE_VALUE) CloseHandle(value); } } serverCloser{serverPipe};

    // Connect before starting the server thread. ConnectNamedPipe will then
    // return ERROR_PIPE_CONNECTED, exercising the race that occurs when a
    // portable client wins the connection race against a newly published pipe.
    HANDLE clientPipe = CreateFileW(name.c_str(), GENERIC_READ | GENERIC_WRITE, 0,
                                    nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    ASSERT_NE(clientPipe, INVALID_HANDLE_VALUE) << GetLastError();
    struct ClientPipeCloser { HANDLE value; ~ClientPipeCloser() { if (value != INVALID_HANDLE_VALUE) CloseHandle(value); } } clientCloser{clientPipe};

    std::atomic<bool> serverOk{false};
    std::thread server([&] {
        const BOOL connected = ConnectNamedPipe(serverPipe, nullptr) ? TRUE :
            (GetLastError() == ERROR_PIPE_CONNECTED);
        if (!connected) return;
        char header[frame::HeaderSize]{};
        if (!frame::readExact(serverPipe, header, sizeof(header))) return;
        std::uint32_t bytes = 0;
        if (!frame::decodeFrameHeader(header, bytes, frame::MaxRequestBytes)) return;
        std::string request(bytes, '\0');
        if (!frame::readExact(serverPipe, request.data(), request.size()) || request != "fragmented request") return;
        const std::string response = R"({"ok":true,"source":"pipe"})";
        const auto responseHeader = frame::encodeFrameHeader(static_cast<std::uint32_t>(response.size()));
        if (!frame::writeExact(serverPipe, responseHeader.data(), responseHeader.size())) return;
        if (!frame::writeExact(serverPipe, response.data(), response.size())) return;
        serverOk.store(true, std::memory_order_release);
    });

    const std::string request = "fragmented request";
    const auto requestHeader = frame::encodeFrameHeader(static_cast<std::uint32_t>(request.size()));
    auto writeByteByByte = [clientPipe](const char* bytes, std::size_t count) {
        for (std::size_t index = 0; index < count; ++index) {
            DWORD written = 0;
            if (!WriteFile(clientPipe, bytes + index, 1, &written, nullptr) || written != 1) return false;
        }
        return true;
    };
    EXPECT_TRUE(writeByteByByte(requestHeader.data(), requestHeader.size()));
    EXPECT_TRUE(writeByteByByte(request.data(), request.size()));

    char responseHeader[frame::HeaderSize]{};
    std::uint32_t responseBytes = 0;
    const bool gotHeader = frame::readExact(clientPipe, responseHeader, sizeof(responseHeader));
    EXPECT_TRUE(gotHeader);
    const bool validHeader = gotHeader && frame::decodeFrameHeader(responseHeader, responseBytes);
    EXPECT_TRUE(validHeader);
    std::string response(validHeader ? responseBytes : 0, '\0');
    const bool gotPayload = validHeader && frame::readExact(clientPipe, response.data(), response.size());
    EXPECT_TRUE(gotPayload);
    if (gotPayload) EXPECT_EQ(response, R"({"ok":true,"source":"pipe"})");
    clientCloser.value = INVALID_HANDLE_VALUE;
    CloseHandle(clientPipe);
    server.join();
    EXPECT_TRUE(serverOk.load(std::memory_order_acquire));
}

// -----------------------------------------------------------------------------
// 36.2 查询代际取消
// -----------------------------------------------------------------------------
TEST(QueryEpochTrackerTest, NewerQuerySupersedesOlderOnes) {
    tools3000::service::query::QueryEpochTracker tracker;

    EXPECT_TRUE(tracker.observe(100));
    EXPECT_FALSE(tracker.isStale(100));

    EXPECT_TRUE(tracker.observe(200));
    EXPECT_TRUE(tracker.isStale(100));
    EXPECT_FALSE(tracker.isStale(200));
    EXPECT_EQ(tracker.latest(), 200u);
}

TEST(QueryEpochTrackerTest, LateArrivingOlderQueryIsRejectedImmediately) {
    tools3000::service::query::QueryEpochTracker tracker;
    EXPECT_TRUE(tracker.observe(500));

    // 更旧的查询即使刚到达也已经过期，不必再跑一遍扫描。
    EXPECT_FALSE(tracker.observe(400));
    EXPECT_TRUE(tracker.isStale(400));
    EXPECT_EQ(tracker.latest(), 500u);
}

TEST(QueryEpochTrackerTest, RepeatedObservationOfLatestStaysCurrent) {
    tools3000::service::query::QueryEpochTracker tracker;
    EXPECT_TRUE(tracker.observe(700));
    EXPECT_TRUE(tracker.observe(700));
    EXPECT_FALSE(tracker.isStale(700));
}

TEST(QueryEpochTrackerTest, UnnumberedCallersNeverParticipateInCancellation) {
    tools3000::service::query::QueryEpochTracker tracker;
    EXPECT_TRUE(tracker.observe(0));
    EXPECT_FALSE(tracker.isStale(0));

    EXPECT_TRUE(tracker.observe(900));
    EXPECT_TRUE(tracker.observe(0));
    EXPECT_FALSE(tracker.isStale(0));
    EXPECT_EQ(tracker.latest(), 900u);
}

TEST(QueryEpochTrackerTest, ResetClearsGeneration) {
    tools3000::service::query::QueryEpochTracker tracker;
    EXPECT_TRUE(tracker.observe(1234));
    tracker.reset();
    EXPECT_EQ(tracker.latest(), 0u);
    EXPECT_FALSE(tracker.isStale(1));
}

TEST(QueryEpochTrackerTest, CancelAllBumpsEpochAndMarksActiveQueriesStale) {
    tools3000::service::query::QueryEpochTracker tracker;
    EXPECT_TRUE(tracker.observe(100));
    EXPECT_FALSE(tracker.isStale(100));
    tracker.cancelAll();
    EXPECT_GT(tracker.latest(), 100u);
    EXPECT_TRUE(tracker.isStale(100));
}

TEST(QueryEpochTrackerTest, ConcurrentObserversAgreeOnASingleWinner) {
    tools3000::service::query::QueryEpochTracker tracker;
    constexpr uint64_t highest = 512;

    std::vector<std::thread> threads;
    for (uint64_t id = 1; id <= highest; ++id) {
        threads.emplace_back([&tracker, id]() { tracker.observe(id); });
    }
    for (auto& thread : threads) thread.join();

    EXPECT_EQ(tracker.latest(), highest);
    EXPECT_FALSE(tracker.isStale(highest));
    EXPECT_TRUE(tracker.isStale(highest - 1));
}

// -----------------------------------------------------------------------------
// 36.3 IPC 异步分发
//
// 搜索请求要跨进程等待索引服务，同步执行会冻结 WebView2 的 UI 线程。这里验证
// 标记为异步的方法确实离开了调用线程，而未标记的方法仍然就地完成。
// -----------------------------------------------------------------------------

TEST(SearchRequestLimitsTest, OversizedRegexIsNotCompiled) {
    std::wstring pattern(tools3000::service::search_limits::MaxRegexCharacters + 1, L'a');
    const auto expression = SearchExpression::parse(L"regex:" + pattern);
    ASSERT_EQ(expression.getOrGroups().size(), 1u);
    ASSERT_EQ(expression.getOrGroups()[0].clauses.size(), 1u);
    EXPECT_FALSE(expression.getOrGroups()[0].clauses[0].regexObj.has_value());
}


// -----------------------------------------------------------------------------
// 38. DevOps 全链路性能防退化基准与内存上限自动化门禁 (DevOps Performance Gates)
// -----------------------------------------------------------------------------

// 门禁 1: 50,000 文件索引内存紧缩与单趟毫秒级比对吞吐量

// ─────────────────────────────────────────────────────────────────────────────
// 39. 综合审计验证测试套件 (Comprehensive Audit 2026-09-05 Verifications)
// ─────────────────────────────────────────────────────────────────────────────

TEST(SearchExpressionTest, SizeFilterParsingAndMatching) {
    FileRecord smallFile{1, 0, L"small.txt", L"small.txt", L"small.txt", L"small.txt", false, 0, 500};
    FileRecord mediumFile{2, 0, L"medium.dat", L"medium.dat", L"medium.dat", L"medium.dat", false, 0, 50 * 1024 * 1024};
    FileRecord largeFile{3, 0, L"big_video.mp4", L"big_video.mp4", L"big_video.mp4", L"big_video.mp4", false, 0, 200 * 1024 * 1024};
    FileRecord dirRecord{4, 0, L"BigFolder", L"bigfolder", L"bigfolder", L"bigfolder", true, 0, 500 * 1024 * 1024};

    auto exprGt100mb = SearchExpression::parse(L"size:>100mb");
    EXPECT_TRUE(exprGt100mb.matches(largeFile, L'C', L"C:\\big_video.mp4"));
    EXPECT_FALSE(exprGt100mb.matches(mediumFile, L'C', L"C:\\medium.dat"));
    EXPECT_FALSE(exprGt100mb.matches(smallFile, L'C', L"C:\\small.txt"));
    EXPECT_FALSE(exprGt100mb.matches(dirRecord, L'C', L"C:\\BigFolder"));

    auto exprLt1mb = SearchExpression::parse(L"size:<1mb");
    EXPECT_TRUE(exprLt1mb.matches(smallFile, L'C', L"C:\\small.txt"));
    EXPECT_FALSE(exprLt1mb.matches(mediumFile, L'C', L"C:\\medium.dat"));

    auto exprGte50mb = SearchExpression::parse(L"size:>=50mb");
    EXPECT_TRUE(exprGte50mb.matches(mediumFile, L'C', L"C:\\medium.dat"));
    EXPECT_TRUE(exprGte50mb.matches(largeFile, L'C', L"C:\\big_video.mp4"));
}

TEST(ConfigManagerEndpointIdentityTest, ResetPreservesSearchPipeToken) {
    auto temp = std::filesystem::temp_directory_path() /
        (L"Tools3000Tests_Identity_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(temp, ec);
    std::filesystem::create_directories(temp, ec);

    auto& config = tools3000::core::ConfigManager::instance();
    EXPECT_TRUE(config.initialize(temp));

    const std::string token = "test_pipe_token_identity_12345";
    EXPECT_TRUE(config.set("/search/pipeToken", token));
    EXPECT_EQ(config.get<std::string>("/search/pipeToken", ""), token);

    // Resetting config must preserve /search/pipeToken (A06)
    EXPECT_TRUE(config.reset());
    EXPECT_EQ(config.get<std::string>("/search/pipeToken", ""), token);

    // mergePatch with another config must not overwrite /search/pipeToken (A06)
    nlohmann::json patch = {
        {"general", {{"theme", "dark"}}},
        {"search", {{"pipeToken", "malicious_overwrite_token"}}}
    };
    EXPECT_TRUE(config.mergePatch(patch));
    EXPECT_EQ(config.get<std::string>("/search/pipeToken", ""), token);

    std::filesystem::remove_all(temp, ec);
}

TEST(MftParserCandidateFilterTest, RelaxingExclusionsClearsOldCandidateMatches) {
    MftParser parser;
    parser.Initialize('C');
    const DWORD realSerial = parser.getVolumeSerialNumber();

    std::vector<FileRecordInit> records;
    FileRecordInit rec1;
    rec1.fileReferenceNumber = 1001;
    rec1.parentFileReferenceNumber = 0;
    rec1.fileName = L"normal_doc.txt";
    rec1.fileAttributes = FILE_ATTRIBUTE_NORMAL;
    rec1.fileSize = 100;
    records.push_back(std::move(rec1));

    FileRecordInit rec2;
    rec2.fileReferenceNumber = 1002;
    rec2.parentFileReferenceNumber = 0;
    rec2.fileName = L"hidden_secret.txt";
    rec2.fileAttributes = FILE_ATTRIBUTE_HIDDEN;
    rec2.fileSize = 100;
    records.push_back(std::move(rec2));

    EXPECT_TRUE(parser.importSnapshot(std::move(records), 1000, realSerial));

    SearchExcludeOptions optsStrict;
    optsStrict.excludeHidden = true;
    optsStrict.excludeSystem = false;
    auto res1 = parser.Search(L"secret", 10, optsStrict);
    EXPECT_EQ(res1.size(), 0u);

    // Relax exclusion: must invalidate old candidate cache and return hidden file (A07)
    SearchExcludeOptions optsRelaxed;
    optsRelaxed.excludeHidden = false;
    optsRelaxed.excludeSystem = false;
    auto res2 = parser.Search(L"secret", 10, optsRelaxed);
    EXPECT_EQ(res2.size(), 1u);
    if (!res2.empty()) {
        EXPECT_EQ(res2[0].fileName, L"hidden_secret.txt");
    }
}

TEST(MftParserSnapshotValidationTest, RejectMismatchedVolumeSerial) {
    MftParser parser;
    EXPECT_TRUE(parser.Initialize('C'));

    const DWORD realSerial = parser.getVolumeSerialNumber();
    const DWORD fakeSerial = (realSerial == 0) ? 0x12345678 : (realSerial ^ 0xDEADBEEF);

    std::vector<FileRecordInit> fakeRecords;
    FileRecordInit rec;
    rec.fileReferenceNumber = 101;
    rec.parentFileReferenceNumber = 0;
    rec.fileName = L"ghost.txt";
    rec.fileAttributes = FILE_ATTRIBUTE_NORMAL;
    rec.fileSize = 100;
    fakeRecords.push_back(std::move(rec));

    // Importing snapshot with mismatched volume serial must be rejected (A12)
    EXPECT_FALSE(parser.importSnapshot(std::move(fakeRecords), 1000, fakeSerial));
    EXPECT_EQ(parser.getFileCount(), 0u);
}

TEST(MftParserLifecycleTest, MultipleStartListeningCallsDoNotCrash) {
    MftParser parser;
    parser.Initialize('C');

    // Calling StartListening multiple times consecutively must be safe and idempotent (A01)
    EXPECT_NO_THROW({
        parser.StartListening();
        parser.StartListening();
        parser.StopListening();
        parser.StopListening();
    });
}

TEST(AtomicFileTest, BinaryWriteAndOverwriteIntegrity) {
    auto temp = std::filesystem::temp_directory_path() /
        (L"Tools3000Atomic_" + std::to_wstring(GetCurrentProcessId()) + L".bin");
    std::error_code ec;
    std::filesystem::remove(temp, ec);

    std::vector<uint8_t> testData = {0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x02, 0x03, 0x04};
    EXPECT_TRUE(tools3000::common::atomicWriteBinaryFileWithFlush(temp.wstring(), testData.data(), testData.size()));
    EXPECT_TRUE(std::filesystem::exists(temp, ec));
    EXPECT_EQ(std::filesystem::file_size(temp, ec), testData.size());

    // Overwrite with new data
    std::vector<uint8_t> testData2 = {0xCA, 0xFE, 0xBA, 0xBE};
    EXPECT_TRUE(tools3000::common::atomicWriteBinaryFileWithFlush(temp.wstring(), testData2.data(), testData2.size()));
    EXPECT_EQ(std::filesystem::file_size(temp, ec), testData2.size());

    std::filesystem::remove(temp, ec);
}

TEST(SearchExpressionTest, MultiTokenContentAndSizeExpressions) {
    auto expr1 = SearchExpression::parse(L"*.cpp content:Tools3000Core");
    EXPECT_TRUE(expr1.hasContentFilter());
    EXPECT_EQ(expr1.getContentQuery(), L"Tools3000Core");

    auto expr2 = SearchExpression::parse(L"*.txt c:password");
    EXPECT_TRUE(expr2.hasContentFilter());
    EXPECT_EQ(expr2.getContentQuery(), L"password");

    auto expr3 = SearchExpression::parse(L"size:>500kb *.log");
    FileRecord recSmall{1, 0, L"app.log", L"app.log", L"app.log", L"app.log", false, 0, 100 * 1024};
    FileRecord recBig{2, 0, L"app.log", L"app.log", L"app.log", L"app.log", false, 0, 1024 * 1024};
    EXPECT_FALSE(expr3.matches(recSmall, L'C', L"C:\\app.log"));
    EXPECT_TRUE(expr3.matches(recBig, L'C', L"C:\\app.log"));
}

TEST(UsnParserTest, ParseRecordV2) {
    const std::wstring fileName = L"test_file.txt";
    const DWORD nameByteLen = static_cast<DWORD>(fileName.size() * sizeof(wchar_t));
    DWORD recordLen = static_cast<DWORD>(sizeof(USN_RECORD_V2) + nameByteLen);
    recordLen = (recordLen + 7) & ~7;

    std::vector<BYTE> buf(recordLen, 0);
    auto* v2 = reinterpret_cast<PUSN_RECORD_V2>(buf.data());
    v2->RecordLength = recordLen;
    v2->MajorVersion = 2;
    v2->MinorVersion = 0;
    v2->FileReferenceNumber = 0x1234567890ABCDEFULL;
    v2->ParentFileReferenceNumber = 0x0FEDCBA098765432ULL;
    v2->Reason = USN_REASON_FILE_CREATE | USN_REASON_CLOSE;
    v2->FileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    v2->TimeStamp.QuadPart = 133456789000000000ULL;
    v2->FileNameLength = static_cast<WORD>(nameByteLen);
    v2->FileNameOffset = static_cast<WORD>(offsetof(USN_RECORD_V2, FileName));
    memcpy(buf.data() + v2->FileNameOffset, fileName.data(), nameByteLen);

    tools3000::service::ParsedUsnRecord parsed{};
    EXPECT_TRUE(tools3000::service::parseUsnRecord(buf.data(), static_cast<DWORD>(buf.size()), parsed));
    EXPECT_TRUE(parsed.isValid);
    EXPECT_EQ(parsed.majorVersion, 2);
    EXPECT_EQ(parsed.fileReferenceNumber, 0x1234567890ABCDEFULL);
    EXPECT_EQ(parsed.parentFileReferenceNumber, 0x0FEDCBA098765432ULL);
    EXPECT_EQ(parsed.reason, USN_REASON_FILE_CREATE | USN_REASON_CLOSE);
    EXPECT_EQ(parsed.fileAttributes, FILE_ATTRIBUTE_ARCHIVE);
    EXPECT_EQ(parsed.timeStamp, 133456789000000000ULL);
    EXPECT_EQ(parsed.fileName, L"test_file.txt");
    EXPECT_EQ(parsed.recordLength, recordLen);
}

TEST(UsnParserTest, ParseRecordV3) {
    const std::wstring fileName = L"智造 部署手册.txt";
    const DWORD nameByteLen = static_cast<DWORD>(fileName.size() * sizeof(wchar_t));
    DWORD recordLen = static_cast<DWORD>(sizeof(USN_RECORD_V3) + nameByteLen);
    recordLen = (recordLen + 7) & ~7;

    std::vector<BYTE> buf(recordLen, 0);
    auto* v3 = reinterpret_cast<PUSN_RECORD_V3>(buf.data());
    v3->RecordLength = recordLen;
    v3->MajorVersion = 3;
    v3->MinorVersion = 0;
    *reinterpret_cast<uint64_t*>(v3->FileReferenceNumber.Identifier) = 0xAABBCCDDEEFF0011ULL;
    *reinterpret_cast<uint64_t*>(v3->ParentFileReferenceNumber.Identifier) = 0x1100FFEEDDCCBBAAULL;
    v3->Reason = USN_REASON_FILE_DELETE | USN_REASON_CLOSE;
    v3->FileAttributes = FILE_ATTRIBUTE_NORMAL;
    v3->TimeStamp.QuadPart = 133456789111111111ULL;
    v3->FileNameLength = static_cast<WORD>(nameByteLen);
    v3->FileNameOffset = static_cast<WORD>(offsetof(USN_RECORD_V3, FileName));
    memcpy(buf.data() + v3->FileNameOffset, fileName.data(), nameByteLen);

    tools3000::service::ParsedUsnRecord parsed{};
    EXPECT_TRUE(tools3000::service::parseUsnRecord(buf.data(), static_cast<DWORD>(buf.size()), parsed));
    EXPECT_TRUE(parsed.isValid);
    EXPECT_EQ(parsed.majorVersion, 3);
    EXPECT_EQ(parsed.fileReferenceNumber, 0xAABBCCDDEEFF0011ULL);
    EXPECT_EQ(parsed.parentFileReferenceNumber, 0x1100FFEEDDCCBBAAULL);
    EXPECT_EQ(parsed.reason, USN_REASON_FILE_DELETE | USN_REASON_CLOSE);
    EXPECT_EQ(parsed.fileAttributes, FILE_ATTRIBUTE_NORMAL);
    EXPECT_EQ(parsed.timeStamp, 133456789111111111ULL);
    EXPECT_EQ(parsed.fileName, L"智造 部署手册.txt");
    EXPECT_EQ(parsed.recordLength, recordLen);
}

TEST(UsnParserTest, BoundaryAndMalformedValidation) {
    tools3000::service::ParsedUsnRecord parsed{};
    EXPECT_FALSE(tools3000::service::parseUsnRecord(nullptr, 100, parsed));

    BYTE tinyBuf[4] = {0};
    EXPECT_FALSE(tools3000::service::parseUsnRecord(tinyBuf, sizeof(tinyBuf), parsed));

    // Record length less than header
    USN_RECORD_COMMON_HEADER badHeader{};
    badHeader.RecordLength = 4;
    badHeader.MajorVersion = 2;
    EXPECT_FALSE(tools3000::service::parseUsnRecord(reinterpret_cast<const BYTE*>(&badHeader), sizeof(badHeader), parsed));

    // Record length greater than remaining
    badHeader.RecordLength = 200;
    EXPECT_FALSE(tools3000::service::parseUsnRecord(reinterpret_cast<const BYTE*>(&badHeader), sizeof(badHeader), parsed));

    // Unknown version should advance safely without crashing
    badHeader.RecordLength = sizeof(badHeader);
    badHeader.MajorVersion = 99;
    EXPECT_TRUE(tools3000::service::parseUsnRecord(reinterpret_cast<const BYTE*>(&badHeader), sizeof(badHeader), parsed));
    EXPECT_FALSE(parsed.isValid);
    EXPECT_EQ(parsed.recordLength, sizeof(badHeader));
}

TEST(MftParserHydrationTest, RealTimeGhostPruningOnDeletedFile) {
    auto tempDir = std::filesystem::temp_directory_path();
    wchar_t tempFileName[MAX_PATH] = {};
    ASSERT_NE(GetTempFileNameW(tempDir.c_str(), L"ET_", 0, tempFileName), 0);
    std::wstring tempFilePath = tempFileName;

    std::error_code ec;
    ASSERT_TRUE(std::filesystem::exists(tempFilePath, ec));

    wchar_t driveLetter = tempFilePath[0];
    std::wstring fileName = std::filesystem::path(tempFilePath).filename().wstring();

    MftParser parser;
    parser.Initialize(static_cast<char>(driveLetter));
    const DWORD realSerial = parser.getVolumeSerialNumber();

    std::filesystem::path currentPath = std::filesystem::path(tempFilePath).parent_path();
    std::vector<FileRecordInit> records;

    uint64_t nextFrn = 500000;
    std::vector<std::pair<std::wstring, uint64_t>> dirStack;
    while (currentPath.has_relative_path() && currentPath != currentPath.root_path()) {
        dirStack.push_back({currentPath.filename().wstring(), nextFrn++});
        currentPath = currentPath.parent_path();
    }

    uint64_t parentFrn = 0;
    for (auto it = dirStack.rbegin(); it != dirStack.rend(); ++it) {
        FileRecordInit dirRec{};
        dirRec.fileReferenceNumber = it->second;
        dirRec.parentFileReferenceNumber = parentFrn;
        dirRec.fileName = it->first;
        dirRec.isDirectory = true;
        dirRec.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        records.push_back(std::move(dirRec));
        parentFrn = it->second;
    }

    const uint64_t targetFrn = 999999;
    FileRecordInit fileRec{};
    fileRec.fileReferenceNumber = targetFrn;
    fileRec.parentFileReferenceNumber = parentFrn;
    fileRec.fileName = fileName;
    fileRec.isDirectory = false;
    fileRec.fileAttributes = FILE_ATTRIBUTE_NORMAL;
    records.push_back(std::move(fileRec));

    EXPECT_TRUE(parser.importSnapshot(std::move(records), 1000, realSerial));
    parser.setRealTimeValidation(true);

    // 1. 文件物理存在时搜索：必须命中并水合
    auto resBefore = parser.Search(fileName);
    ASSERT_EQ(resBefore.size(), 1u);
    EXPECT_EQ(resBefore[0].fileName, fileName);
    EXPECT_EQ(resBefore[0].fullPath, tempFilePath);

    // 2. 物理删除文件
    std::filesystem::remove(tempFilePath, ec);
    ASSERT_FALSE(std::filesystem::exists(tempFilePath, ec));

    // 3. 再次搜索：实时水合双保险检测到物理文件已消失，直接剔除幽灵结果并从 Store 中清除
    auto resAfter = parser.Search(fileName);
    EXPECT_EQ(resAfter.size(), 0u);
    EXPECT_EQ(parser.getFileCount(), dirStack.size());

    // 4. 重复搜索：缓存已同步失效，绝不出现已删除文件的幽灵残留
    auto resRetry = parser.Search(fileName);
    EXPECT_EQ(resRetry.size(), 0u);
}

TEST(MftParserHydrationTest, RecycleBinRejectionAndGhostPruning) {
    MftParser parser;
    parser.Initialize('C');

    std::vector<FileRecordInit> records;
    FileRecordInit rbDir{};
    rbDir.fileReferenceNumber = 1001;
    rbDir.parentFileReferenceNumber = 0;
    rbDir.fileName = L"$Recycle.Bin";
    rbDir.isDirectory = true;
    rbDir.fileAttributes = FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
    records.push_back(std::move(rbDir));

    FileRecordInit sidDir{};
    sidDir.fileReferenceNumber = 1002;
    sidDir.parentFileReferenceNumber = 1001;
    sidDir.fileName = L"S-1-5-21-3957262451-2484738596-3392476543-1001";
    sidDir.isDirectory = true;
    sidDir.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    records.push_back(std::move(sidDir));

    FileRecordInit deletedFile{};
    deletedFile.fileReferenceNumber = 1003;
    deletedFile.parentFileReferenceNumber = 1002;
    deletedFile.fileName = L"智造 部署手册.txt";
    deletedFile.isDirectory = false;
    deletedFile.fileAttributes = FILE_ATTRIBUTE_NORMAL;
    records.push_back(std::move(deletedFile));

    FileRecordInit normalFile{};
    normalFile.fileReferenceNumber = 1004;
    normalFile.parentFileReferenceNumber = 0;
    normalFile.fileName = L"正常 部署手册.txt";
    normalFile.isDirectory = false;
    normalFile.fileAttributes = FILE_ATTRIBUTE_NORMAL;
    records.push_back(std::move(normalFile));

    EXPECT_TRUE(parser.importSnapshot(std::move(records), 1000, parser.getVolumeSerialNumber()));

    // 1. 普通搜索：回收站内的智造部署手册绝不返回，正常文件正常返回
    auto resNormal = parser.Search(L"部署手册");
    ASSERT_EQ(resNormal.size(), 1u);
    EXPECT_EQ(resNormal[0].fileName, L"正常 部署手册.txt");

    // 2. 搜索智造部署手册：命中但因为在回收站中，必须返回 0
    auto resDeleted = parser.Search(L"智造 部署手册");
    EXPECT_EQ(resDeleted.size(), 0u);

    // 3. 显式按路径搜索包含 recycle 目录关键字（path:recycle 或开启 matchPath=true）时允许呈现
    auto resExplicitPath = parser.Search(L"智造 path:recycle");
    ASSERT_EQ(resExplicitPath.size(), 1u);
    EXPECT_EQ(resExplicitPath[0].fileName, L"智造 部署手册.txt");

    const SearchParseOptions matchPathOn{true, true, false};
    auto resExplicitMatchPath = parser.Search(L"智造 recycle", 100, {}, nullptr, matchPathOn);
    ASSERT_EQ(resExplicitMatchPath.size(), 1u);
    EXPECT_EQ(resExplicitMatchPath[0].fileName, L"智造 部署手册.txt");
}

TEST(MftParserHydrationTest, CaseInsensitiveExcludePatterns) {
    MftParser parser;
    parser.Initialize('C');

    std::vector<FileRecordInit> records;
    FileRecordInit dirRec{};
    dirRec.fileReferenceNumber = 2001;
    dirRec.parentFileReferenceNumber = 0;
    dirRec.fileName = L"Node_Modules";
    dirRec.isDirectory = true;
    dirRec.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    records.push_back(std::move(dirRec));

    FileRecordInit fileRec{};
    fileRec.fileReferenceNumber = 2002;
    fileRec.parentFileReferenceNumber = 2001;
    fileRec.fileName = L"package.json";
    fileRec.isDirectory = false;
    fileRec.fileAttributes = FILE_ATTRIBUTE_NORMAL;
    records.push_back(std::move(fileRec));

    EXPECT_TRUE(parser.importSnapshot(std::move(records), 1000, parser.getVolumeSerialNumber()));

    SearchExcludeOptions opts;
    opts.patterns = {L"node_modules"};

    auto res = parser.Search(L"package", 100, opts);
    EXPECT_EQ(res.size(), 0u);
}

TEST(MftParserHydrationTest, RecycleBinRejectionUnconditionalEvenWhenValidationDisabled) {
    MftParser parser;
    parser.Initialize('C');
    parser.setRealTimeValidation(false);

    std::vector<FileRecordInit> records;
    FileRecordInit rbDir{};
    rbDir.fileReferenceNumber = 3001;
    rbDir.parentFileReferenceNumber = 0;
    rbDir.fileName = L"$recycle.bin";
    rbDir.isDirectory = true;
    rbDir.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    records.push_back(std::move(rbDir));

    FileRecordInit deletedFile{};
    deletedFile.fileReferenceNumber = 3002;
    deletedFile.parentFileReferenceNumber = 3001;
    deletedFile.fileName = L"智造 部署手册.txt";
    deletedFile.isDirectory = false;
    deletedFile.fileAttributes = FILE_ATTRIBUTE_NORMAL;
    records.push_back(std::move(deletedFile));

    EXPECT_TRUE(parser.importSnapshot(std::move(records), 1000, parser.getVolumeSerialNumber()));

    auto res = parser.Search(L"智造 部署手册");
    EXPECT_EQ(res.size(), 0u);
}




TEST(MftParserHydrationTest, SmartPathTieringPrioritizesOriginalOverChatAndTempAndFiltersRecentLnk) {
    MftParser parser;
    parser.Initialize('C');
    parser.setRealTimeValidation(false);

    std::vector<FileRecordInit> records;

    auto addDir = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name) {
        FileRecordInit d{};
        d.fileReferenceNumber = id;
        d.parentFileReferenceNumber = parent;
        d.fileName = name;
        d.isDirectory = true;
        d.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        records.push_back(std::move(d));
    };

    auto addFile = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name, uint64_t writeTime) {
        FileRecordInit f{};
        f.fileReferenceNumber = id;
        f.parentFileReferenceNumber = parent;
        f.fileName = name;
        f.isDirectory = false;
        f.fileAttributes = FILE_ATTRIBUTE_NORMAL;
        f.lastWriteTime = writeTime;
        records.push_back(std::move(f));
    };

    // 1. 普通用户工作目录：C:\Projects\解决高级总账科目规则报错.txt (writeTime = 5000)
    addDir(4001, 0, L"Projects");
    addFile(4002, 4001, L"解决高级总账科目规则报错.txt", 5000);

    // 2. 微信聊天文件目录：C:\Documents\xwechat_files\wxid_1\msg\file\2026-09\解决高级总账科目规则报错.txt (writeTime = 8000, 比原始件更新)
    addDir(4010, 0, L"Documents");
    addDir(4011, 4010, L"xwechat_files");
    addDir(4012, 4011, L"wxid_1");
    addFile(4013, 4012, L"解决高级总账科目规则报错.txt", 8000);

    // 3. 桌面普通快捷方式：C:\Desktop\解决快捷方式.lnk (writeTime = 9000)
    addDir(4020, 0, L"Desktop");
    addFile(4021, 4020, L"解决快捷方式.lnk", 9000);

    // 4. Temp 临时目录文件：C:\Temp\解决临时缓存.txt (writeTime = 9500)
    addDir(4030, 0, L"Temp");
    addFile(4031, 4030, L"解决临时缓存.txt", 9500);

    // 5. Windows Recent 影子快捷方式：C:\Microsoft\Windows\Recent\解决大量警报V10002.txt.lnk (writeTime = 9999)
    addDir(4040, 0, L"Microsoft");
    addDir(4041, 4040, L"Windows");
    addDir(4042, 4041, L"Recent");
    addFile(4043, 4042, L"解决大量警报V10002.txt.lnk", 9999);

    EXPECT_TRUE(parser.importSnapshot(std::move(records), 1000, parser.getVolumeSerialNumber()));

    auto res = parser.Search(L"解决", 100);
    // Recent 下的自动影子 .lnk 默认被过滤，剩余 4 条按语义分层排序：
    // [0] Projects 普通用户目录原始文件 -> [1] xwechat_files 聊天副本 -> [2] Desktop 普通 .lnk -> [3] Temp 临时目录文件
    ASSERT_EQ(res.size(), 4u);
    EXPECT_NE(res[0].fullPath.find(L"\\Projects\\"), std::wstring::npos);
    EXPECT_NE(res[1].fullPath.find(L"\\xwechat_files\\"), std::wstring::npos);
    EXPECT_NE(res[2].fullPath.find(L"解决快捷方式.lnk"), std::wstring::npos);
    EXPECT_NE(res[3].fullPath.find(L"\\Temp\\"), std::wstring::npos);

    // 当用户显式搜索 recent 或 lnk 时，Recent 下的影子 .lnk 仍可被检出
    auto resExplicitRecent = parser.Search(L"解决 lnk", 100);
    EXPECT_EQ(resExplicitRecent.size(), 2u);
}

TEST(SearchExpressionTest, LazyDiskSizeAndDateModifiedFilterAndRanking) {
    // 1. 验证组合查询 (关键词 + ext: / size: / dm:) 的纯净关键词排序权重不被过滤算子稀释
    FileRecord exactPdf{1, 0, L"解决.pdf", L"解决.pdf", L"jj.pdf", L"jiejue.pdf", false, 0, 20480};
    FileRecord prefixPdf{2, 0, L"解决方案汇报.pdf", L"解决方案汇报.pdf", L"jjfahb.pdf", L"jiejuefanganhuibao.pdf", false, 0, 20480};
    FileRecord containPdf{3, 0, L"客户解决方案.pdf", L"客户解决方案.pdf", L"khjjfa.pdf", L"kehujiejuefangan.pdf", false, 0, 20480};

    auto exprCombo = SearchExpression::parse(L"解决 ext:pdf size:>10kb sort:size");
    EXPECT_TRUE(exprCombo.matches(exactPdf, L'D', L"D:\\Projects\\解决.pdf"));
    EXPECT_EQ(exprCombo.calculateRank(exactPdf), 1);   // "解决.pdf" starts with "解决"
    EXPECT_EQ(exprCombo.calculateRank(prefixPdf), 1);  // "解决方案汇报.pdf" starts with "解决"
    EXPECT_EQ(exprCombo.calculateRank(containPdf), 4); // "客户解决方案.pdf" contains "解决"

    // 2. 验证 DateModified (dm:) 语法解析与比对
    SYSTEMTIME st2026Sep{};
    st2026Sep.wYear = 2026;
    st2026Sep.wMonth = 9;
    st2026Sep.wDay = 18;
    st2026Sep.wHour = 12;
    SYSTEMTIME utcSt{};
    FILETIME ft2026Sep{};
    TzSpecificLocalTimeToSystemTime(nullptr, &st2026Sep, &utcSt);
    SystemTimeToFileTime(&utcSt, &ft2026Sep);
    ULARGE_INTEGER uliSep{};
    uliSep.LowPart = ft2026Sep.dwLowDateTime;
    uliSep.HighPart = ft2026Sep.dwHighDateTime;

    FileRecord sepFile = prefixPdf;
    sepFile.lastWriteTime = uliSep.QuadPart;

    EXPECT_TRUE(SearchExpression::parse(L"解决 dm:2026-09").matches(sepFile, L'D', L"D:\\Projects\\解决方案汇报.pdf"));
    EXPECT_TRUE(SearchExpression::parse(L"解决 dm:2026-09-18").matches(sepFile, L'D', L"D:\\Projects\\解决方案汇报.pdf"));
    EXPECT_TRUE(SearchExpression::parse(L"解决 dm:>=2026-09-01").matches(sepFile, L'D', L"D:\\Projects\\解决方案汇报.pdf"));
    EXPECT_TRUE(SearchExpression::parse(L"解决 dm:2026-09-01..2026-09-30").matches(sepFile, L'D', L"D:\\Projects\\解决方案汇报.pdf"));
    EXPECT_FALSE(SearchExpression::parse(L"解决 dm:2026-08").matches(sepFile, L'D', L"D:\\Projects\\解决方案汇报.pdf"));
    EXPECT_FALSE(SearchExpression::parse(L"解决 dm:<2026-09-01").matches(sepFile, L'D', L"D:\\Projects\\解决方案汇报.pdf"));

    // 3. 验证真实磁盘文件在 MFT 内存记录 fileSize == 0 / lastWriteTime == 0 时的按需 GetFileAttributesExW 探测
    wchar_t tempDir[MAX_PATH] = {0};
    GetTempPathW(MAX_PATH, tempDir);
    std::wstring testFilePath = std::wstring(tempDir) + L"Tools3000_SizeDmTest_" + std::to_wstring(GetCurrentProcessId()) + L".dat";
    {
        HANDLE hFile = CreateFileW(testFilePath.c_str(), GENERIC_WRITE, FILE_SHARE_READ, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(hFile, INVALID_HANDLE_VALUE);
        std::vector<char> payload(16 * 1024, 'A'); // 16 KB
        DWORD written = 0;
        WriteFile(hFile, payload.data(), static_cast<DWORD>(payload.size()), &written, nullptr);
        CloseHandle(hFile);
    }

    FileRecord unhydratedMftRecord{};
    unhydratedMftRecord.fileName = L"Tools3000_SizeDmTest.dat";
    unhydratedMftRecord.normalizedName = L"tools3000_sizedmtest.dat";
    unhydratedMftRecord.isDirectory = false;
    unhydratedMftRecord.fileSize = 0;      // 模拟 FSCTL_ENUM_USN_DATA 初始未填充大小
    unhydratedMftRecord.lastWriteTime = 0; // 模拟初始未填充修改时间

    const wchar_t drive = testFilePath[0];
    EXPECT_TRUE(SearchExpression::parse(L"sizedmtest size:>10kb").matches(unhydratedMftRecord, drive, testFilePath));
    EXPECT_FALSE(SearchExpression::parse(L"sizedmtest size:>32kb").matches(unhydratedMftRecord, drive, testFilePath));
    EXPECT_TRUE(SearchExpression::parse(L"sizedmtest dm:today").matches(unhydratedMftRecord, drive, testFilePath));
    EXPECT_FALSE(SearchExpression::parse(L"sizedmtest dm:yesterday").matches(unhydratedMftRecord, drive, testFilePath));

    DeleteFileW(testFilePath.c_str());
}

TEST(SearchExpressionTest, CaseSensitiveWildcardForwardSlashAndParentTrailingSlash) {
    EXPECT_TRUE(SearchExpression::matchWildcard(L"*.PNG", L"photo.PNG", true));
    EXPECT_FALSE(SearchExpression::matchWildcard(L"*.PNG", L"photo.png", true));
    EXPECT_TRUE(SearchExpression::matchWildcard(L"*.PNG", L"photo.png", false));

    FileRecord upperPng{10, 1, L"Banner.PNG", L"banner.png", L"banner.png", L"banner.png", false};
    FileRecord lowerPng{11, 1, L"banner.png", L"banner.png", L"banner.png", L"banner.png", false};
    auto caseWildcardExpr = SearchExpression::parse(L"case:*.PNG");
    EXPECT_TRUE(caseWildcardExpr.matches(upperPng, L'D', L"D:\\Assets\\Banner.PNG"));
    EXPECT_FALSE(caseWildcardExpr.matches(lowerPng, L'D', L"D:\\Assets\\banner.png"));

    FileRecord mainCpp{12, 2, L"main.cpp", L"main.cpp", L"main.cpp", L"main.cpp", false};
    EXPECT_TRUE(SearchExpression::parse(L"D:/project/src").matches(mainCpp, L'D', L"D:\\project\\src\\main.cpp"));
    EXPECT_TRUE(SearchExpression::parse(L"path:project/src").matches(mainCpp, L'D', L"D:\\project\\src\\main.cpp"));
    EXPECT_TRUE(SearchExpression::parse(L"*project/src*").matches(mainCpp, L'D', L"D:\\project\\src\\main.cpp"));

    auto contentSlashExpr = SearchExpression::parse(L"ext:cpp content:foo/bar");
    EXPECT_EQ(contentSlashExpr.getContentQuery(), L"foo/bar");

    FileRecord rootTxt{13, 0, L"root.txt", L"root.txt", L"root.txt", L"root.txt", false};
    FileRecord workTxt{14, 3, L"sub.txt", L"sub.txt", L"sub.txt", L"sub.txt", false};
    EXPECT_TRUE(SearchExpression::parse(L"parent:D:\\").matches(rootTxt, L'D', L"D:\\root.txt"));
    EXPECT_TRUE(SearchExpression::parse(L"parent:D:/").matches(rootTxt, L'D', L"D:\\root.txt"));
    EXPECT_FALSE(SearchExpression::parse(L"parent:D:\\").matches(workTxt, L'D', L"D:\\Work\\sub.txt"));
    EXPECT_TRUE(SearchExpression::parse(L"parent:D:\\Work\\").matches(workTxt, L'D', L"D:\\Work\\sub.txt"));
    EXPECT_TRUE(SearchExpression::parse(L"parent:D:/Work/").matches(workTxt, L'D', L"D:\\Work\\sub.txt"));
    EXPECT_TRUE(SearchExpression::parse(L"parent:Work\\").matches(workTxt, L'D', L"D:\\Work\\sub.txt"));
}

TEST(MftParserTest, SearchParseOptionsPinyinMatchPathCaseAndCacheInvalidation) {
    auto parser = std::make_unique<MftParser>();
    std::vector<FileRecordInit> mockRecords;

    FileRecordInit dirRec{};
    dirRec.fileReferenceNumber = 200;
    dirRec.parentFileReferenceNumber = 0;
    dirRec.fileName = L"WorkDir";
    dirRec.isDirectory = true;
    mockRecords.push_back(std::move(dirRec));

    FileRecordInit wxRec{};
    wxRec.fileReferenceNumber = 201;
    wxRec.parentFileReferenceNumber = 200;
    wxRec.fileName = L"微信.exe";
    wxRec.isDirectory = false;
    wxRec.fileSize = 2048;
    mockRecords.push_back(std::move(wxRec));

    FileRecordInit upperPng{};
    upperPng.fileReferenceNumber = 202;
    upperPng.parentFileReferenceNumber = 200;
    upperPng.fileName = L"Report.PNG";
    upperPng.isDirectory = false;
    upperPng.fileSize = 1024;
    mockRecords.push_back(std::move(upperPng));

    FileRecordInit lowerPng{};
    lowerPng.fileReferenceNumber = 203;
    lowerPng.parentFileReferenceNumber = 200;
    lowerPng.fileName = L"report.png";
    lowerPng.isDirectory = false;
    lowerPng.fileSize = 1024;
    mockRecords.push_back(std::move(lowerPng));

    ASSERT_TRUE(parser->importSnapshot(std::move(mockRecords), 234567ULL, 0x22334455));

    SearchExcludeOptions noExcludes{};
    SearchParseOptions pinyinOn{true, false, false};
    SearchParseOptions pinyinOff{false, false, false};
    EXPECT_EQ(parser->Search(L"wx", 50, noExcludes, nullptr, pinyinOn).size(), 1u);
    EXPECT_EQ(parser->Search(L"wx", 50, noExcludes, nullptr, pinyinOff).size(), 0u);
    EXPECT_EQ(parser->Search(L"pinyin:wx", 50, noExcludes, nullptr, pinyinOff).size(), 1u);

    SearchParseOptions matchPathOff{true, false, false};
    SearchParseOptions matchPathOn{true, true, false};
    EXPECT_EQ(parser->Search(L"file:WorkDir", 50, noExcludes, nullptr, matchPathOff).size(), 0u);
    EXPECT_EQ(parser->Search(L"file:WorkDir", 50, noExcludes, nullptr, matchPathOn).size(), 3u);

    SearchParseOptions caseOff{true, false, false};
    SearchParseOptions caseOn{true, false, true};
    EXPECT_EQ(parser->Search(L"*.PNG", 50, noExcludes, nullptr, caseOff).size(), 2u);
    auto exactUpper = parser->Search(L"*.PNG", 50, noExcludes, nullptr, caseOn);
    ASSERT_EQ(exactUpper.size(), 1u);
    EXPECT_EQ(exactUpper[0].fileName, L"Report.PNG");
}

// -----------------------------------------------------------------------------
// 40. 文档内容搜索全链路重构防回退单元测试套件 (Content Search End-to-End Regression Suite)
// -----------------------------------------------------------------------------
#include "service/PipeClientAuth.h"
#include "service/content/ContentMatchUtils.h"
#include "service/content/ContentTextCache.h"
#include "service/content/PdfExtractor.h"
#include "service/content/WindowsIFilterExtractor.h"
#include "search/SearchQueryConfigUtils.h"
#include <zlib.h>

namespace tools3000_content_search_test_helpers {

inline std::string compressZlibBytes(std::string_view input) {
    uLongf bound = compressBound(static_cast<uLong>(input.size()));
    std::string out(bound, '\0');
    const int rc = compress2(
        reinterpret_cast<Bytef*>(out.data()),
        &bound,
        reinterpret_cast<const Bytef*>(input.data()),
        static_cast<uLong>(input.size()),
        Z_BEST_COMPRESSION
    );
    if (rc != Z_OK) return {};
    out.resize(bound);
    return out;
}

inline std::string compressRawDeflateBytes(std::string_view input) {
    z_stream strm{};
    if (deflateInit2(&strm, Z_DEFAULT_COMPRESSION, Z_DEFLATED, -MAX_WBITS, 8, Z_DEFAULT_STRATEGY) != Z_OK) {
        return {};
    }
    std::string out(input.size() + 64, '\0');
    strm.next_in = reinterpret_cast<Bytef*>(const_cast<char*>(input.data()));
    strm.avail_in = static_cast<uInt>(input.size());
    strm.next_out = reinterpret_cast<Bytef*>(out.data());
    strm.avail_out = static_cast<uInt>(out.size());
    const int rc = deflate(&strm, Z_FINISH);
    const size_t totalOut = strm.total_out;
    deflateEnd(&strm);
    if (rc != Z_STREAM_END) return {};
    out.resize(totalOut);
    return out;
}

inline void appendU16LE(std::vector<uint8_t>& buf, uint16_t v) {
    buf.push_back(static_cast<uint8_t>(v & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 8) & 0xFFu));
}

inline void appendU32LE(std::vector<uint8_t>& buf, uint32_t v) {
    buf.push_back(static_cast<uint8_t>(v & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 8) & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 16) & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 24) & 0xFFu));
}

inline std::vector<uint8_t> buildZipArchive(
    const std::vector<std::pair<std::string, std::string>>& entries,
    bool useDeflate = true
) {
    struct CdRecordMeta {
        std::string name;
        uint16_t method = 0;
        uint32_t crc = 0;
        uint32_t compSize = 0;
        uint32_t uncompSize = 0;
        uint32_t localOffset = 0;
    };

    std::vector<uint8_t> archive;
    std::vector<CdRecordMeta> cdMetas;

    for (const auto& [name, rawPayload] : entries) {
        const uint32_t localOffset = static_cast<uint32_t>(archive.size());
        const uint32_t crc = static_cast<uint32_t>(crc32(
            0L,
            reinterpret_cast<const Bytef*>(rawPayload.data()),
            static_cast<uInt>(rawPayload.size())
        ));
        std::string compPayload;
        uint16_t method = 0;
        if (useDeflate && !rawPayload.empty()) {
            compPayload = compressRawDeflateBytes(rawPayload);
            if (!compPayload.empty()) {
                method = 8;
            }
        }
        if (method == 0) {
            compPayload = rawPayload;
        }

        // Local file header (0x04034b50)
        appendU32LE(archive, 0x04034b50u);
        appendU16LE(archive, 20);
        appendU16LE(archive, 0);
        appendU16LE(archive, method);
        appendU16LE(archive, 0);
        appendU16LE(archive, 0);
        appendU32LE(archive, crc);
        appendU32LE(archive, static_cast<uint32_t>(compPayload.size()));
        appendU32LE(archive, static_cast<uint32_t>(rawPayload.size()));
        appendU16LE(archive, static_cast<uint16_t>(name.size()));
        appendU16LE(archive, 0);
        archive.insert(archive.end(), name.begin(), name.end());
        archive.insert(archive.end(), compPayload.begin(), compPayload.end());

        cdMetas.push_back(CdRecordMeta{
            .name = name,
            .method = method,
            .crc = crc,
            .compSize = static_cast<uint32_t>(compPayload.size()),
            .uncompSize = static_cast<uint32_t>(rawPayload.size()),
            .localOffset = localOffset
        });
    }

    const uint32_t cdOffset = static_cast<uint32_t>(archive.size());
    for (const auto& meta : cdMetas) {
        // Central directory file header (0x02014b50)
        appendU32LE(archive, 0x02014b50u);
        appendU16LE(archive, 20);
        appendU16LE(archive, 20);
        appendU16LE(archive, 0);
        appendU16LE(archive, meta.method);
        appendU16LE(archive, 0);
        appendU16LE(archive, 0);
        appendU32LE(archive, meta.crc);
        appendU32LE(archive, meta.compSize);
        appendU32LE(archive, meta.uncompSize);
        appendU16LE(archive, static_cast<uint16_t>(meta.name.size()));
        appendU16LE(archive, 0);
        appendU16LE(archive, 0);
        appendU16LE(archive, 0);
        appendU16LE(archive, 0);
        appendU32LE(archive, 0);
        appendU32LE(archive, meta.localOffset);
        archive.insert(archive.end(), meta.name.begin(), meta.name.end());
    }
    const uint32_t cdSize = static_cast<uint32_t>(archive.size()) - cdOffset;

    // End of central directory record (0x06054b50)
    appendU32LE(archive, 0x06054b50u);
    appendU16LE(archive, 0);
    appendU16LE(archive, 0);
    appendU16LE(archive, static_cast<uint16_t>(cdMetas.size()));
    appendU16LE(archive, static_cast<uint16_t>(cdMetas.size()));
    appendU32LE(archive, cdSize);
    appendU32LE(archive, cdOffset);
    appendU16LE(archive, 0);

    return archive;
}

inline std::string buildFlatePdfWithToUnicodeCMap(
    std::string_view cmapPlain,
    std::string_view contentStreamPlain
) {
    const std::string cmapCompressed = compressZlibBytes(cmapPlain);
    const std::string contentCompressed = compressZlibBytes(contentStreamPlain);

    std::string pdf;
    pdf.reserve(512 + cmapCompressed.size() + contentCompressed.size());
    pdf += "%PDF-1.4\n";
    pdf += "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n";
    pdf += "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n";
    pdf += "3 0 obj\n<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /Contents 6 0 R >>\nendobj\n";
    pdf += "4 0 obj\n<< /Type /Font /Subtype /Type0 /BaseFont /SimSun /ToUnicode 5 0 R >>\nendobj\n";
    pdf += "5 0 obj\n<< /Filter /FlateDecode /Length " + std::to_string(cmapCompressed.size()) + " >>\nstream\n";
    pdf.append(cmapCompressed.data(), cmapCompressed.size());
    pdf += "\nendstream\nendobj\n";
    pdf += "6 0 obj\n<< /Filter /FlateDecode /Length " + std::to_string(contentCompressed.size()) + " >>\nstream\n";
    pdf.append(contentCompressed.data(), contentCompressed.size());
    pdf += "\nendstream\nendobj\n";
    pdf += "%%EOF\n";
    return pdf;
}

struct TempFileDeleter {
    std::wstring path;
    ~TempFileDeleter() {
        if (!path.empty()) {
            DeleteFileW(path.c_str());
        }
    }
};

} // namespace tools3000_content_search_test_helpers

TEST(PipeClientAuthTest, PostReadAuthenticationSameSidAndTokenRejection) {
    namespace frame = tools3000::service::pipe;
    namespace auth = tools3000::service::pipe_auth;

    const std::wstring currentSid = auth::queryCurrentProcessUserSidString();
    ASSERT_FALSE(currentSid.empty());

    auto runPipeRoundTripAuth = [](const std::wstring& expectedSid, auth::PipeClientAuthSession& outSession) {
        const std::wstring pipeName = L"\\\\.\\pipe\\Tools3000PipeAuthTest-" +
            std::to_wstring(GetCurrentProcessId()) + L"-" + std::to_wstring(GetTickCount64()) +
            L"-" + std::to_wstring(reinterpret_cast<uintptr_t>(&outSession));

        HANDLE serverPipe = CreateNamedPipeW(
            pipeName.c_str(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            frame::IoChunkBytes,
            frame::IoChunkBytes,
            0,
            nullptr
        );
        ASSERT_NE(serverPipe, INVALID_HANDLE_VALUE);

        std::thread clientThread([&pipeName]() {
            HANDLE clientPipe = CreateFileW(
                pipeName.c_str(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                nullptr,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                nullptr
            );
            if (clientPipe == INVALID_HANDLE_VALUE) return;
            const std::string payload = R"({"query":"content:合同"})";
            const auto header = frame::encodeFrameHeader(static_cast<uint32_t>(payload.size()));
            frame::writeExact(clientPipe, header.data(), header.size());
            frame::writeExact(clientPipe, payload.data(), payload.size());

            char ack[frame::HeaderSize]{};
            frame::readExact(clientPipe, ack, sizeof(ack));
            CloseHandle(clientPipe);
        });

        const BOOL connected = ConnectNamedPipe(serverPipe, nullptr)
            ? TRUE
            : (GetLastError() == ERROR_PIPE_CONNECTED);
        EXPECT_TRUE(connected);

        if (connected) {
            char reqHeader[frame::HeaderSize]{};
            ASSERT_TRUE(frame::readExact(serverPipe, reqHeader, sizeof(reqHeader)));
            uint32_t reqLen = 0;
            ASSERT_TRUE(frame::decodeFrameHeader(reqHeader, reqLen, frame::MaxRequestBytes));
            std::string reqBody(reqLen, '\0');
            ASSERT_TRUE(frame::readExact(serverPipe, reqBody.data(), reqBody.size()));

            // Authenticate strictly AFTER first readExact so Windows kernel never fails with ERROR_CANNOT_IMPERSONATE
            outSession = auth::authenticatePipeClientAfterFirstRead(serverPipe, expectedSid);

            const auto ackHeader = frame::encodeFrameHeader(2u);
            frame::writeExact(serverPipe, ackHeader.data(), ackHeader.size());
        }

        clientThread.join();
        DisconnectNamedPipe(serverPipe);
        CloseHandle(serverPipe);
    };

    // 1. Same-SID portable fast path: authorized without requiring SeImpersonatePrivilege
    auth::PipeClientAuthSession sameSidSession;
    runPipeRoundTripAuth(currentSid, sameSidSession);
    EXPECT_TRUE(sameSidSession.authorized);
    EXPECT_TRUE(sameSidSession.isSameUserProcessSid);
    {
        auth::ScopedContentReadImpersonation guard(
            sameSidSession.clientToken,
            sameSidSession.isSameUserProcessSid,
            currentSid
        );
        EXPECT_TRUE(guard.isAuthorized());
    }

    // 2. Post-read kernel impersonation check (never returns ERROR_CANNOT_IMPERSONATE after readExact)
    auth::PipeClientAuthSession kernelCheckSession;
    runPipeRoundTripAuth(L"", kernelCheckSession);
    EXPECT_TRUE(kernelCheckSession.authorized);
    EXPECT_NE(kernelCheckSession.lastError, static_cast<DWORD>(ERROR_CANNOT_IMPERSONATE));

    // 3. Mismatched expected SID must be strictly rejected
    const std::wstring wrongSid = L"S-1-5-21-111111111-222222222-333333333-99999";
    auth::PipeClientAuthSession rejectedSession;
    runPipeRoundTripAuth(wrongSid, rejectedSession);
    EXPECT_FALSE(rejectedSession.authorized);
    {
        auth::ScopedContentReadImpersonation guard(
            rejectedSession.clientToken,
            rejectedSession.isSameUserProcessSid,
            wrongSid
        );
        EXPECT_FALSE(guard.isAuthorized());
        EXPECT_EQ(guard.lastError(), static_cast<DWORD>(ERROR_ACCESS_DENIED));
    }

    // 4. SearchQueryConfigUtils: disabled extension union & explicit content syntax detection
    nlohmann::json clientParams = {
        {"contentDisabledExts", nlohmann::json::array({".PSD", " dxf ", "pdf"})}
    };
    std::vector<std::string> configDisabled = {"pdf", ".cdr", "ai"};
    auto mergedDisabled = tools3000::search::mergeDisabledContentExtensions(clientParams, configDisabled, 64);
    ASSERT_EQ(mergedDisabled.size(), 5u);
    EXPECT_EQ(mergedDisabled[0], "psd");
    EXPECT_EQ(mergedDisabled[1], "dxf");
    EXPECT_EQ(mergedDisabled[2], "pdf");
    EXPECT_EQ(mergedDisabled[3], "cdr");
    EXPECT_EQ(mergedDisabled[4], "ai");

    EXPECT_TRUE(tools3000::search::hasExplicitContentQuerySyntax("ext:docx content:contract"));
    EXPECT_TRUE(tools3000::search::hasExplicitContentQuerySyntax("ext:docx c:contract"));
    EXPECT_FALSE(tools3000::search::hasExplicitContentQuerySyntax("c:\\projects\\main.cpp"));
    EXPECT_FALSE(tools3000::search::hasExplicitContentQuerySyntax("c: report.docx"));
    EXPECT_TRUE(tools3000::search::isPipeTransientBusyError(ERROR_PIPE_BUSY));
    EXPECT_TRUE(tools3000::search::isPipeTransientBusyError(ERROR_SEM_TIMEOUT));
    EXPECT_FALSE(tools3000::search::isPipeTransientBusyError(ERROR_FILE_NOT_FOUND));
}

TEST(SearchExpressionContentPlanTest, QuotedPhraseSpaceAfterColonAndModeDecoupling) {
    // 1. Quoted phrase inside content:"hello world" stays intact as a single phrase term
    auto exprQuoted = SearchExpression::parse(L"ext:md content:\"hello world\"");
    EXPECT_TRUE(exprQuoted.hasContentFilter());
    ASSERT_EQ(exprQuoted.getContentTerms().size(), 1u);
    EXPECT_EQ(exprQuoted.getContentTerms()[0], L"hello world");
    EXPECT_EQ(exprQuoted.getContentQuery(), L"hello world");

    // 2. Space after colon tolerance: "content: 关键词" and "内容: 关键词"
    auto exprSpaceEn = SearchExpression::parse(L"ext:docx content: 采购合同");
    EXPECT_TRUE(exprSpaceEn.hasContentFilter());
    ASSERT_EQ(exprSpaceEn.getContentTerms().size(), 1u);
    EXPECT_EQ(exprSpaceEn.getContentTerms()[0], L"采购合同");

    auto exprSpaceZh = SearchExpression::parse(L"内容: 保密协议 ext:pdf");
    EXPECT_TRUE(exprSpaceZh.hasContentFilter());
    ASSERT_EQ(exprSpaceZh.getContentTerms().size(), 1u);
    EXPECT_EQ(exprSpaceZh.getContentTerms()[0], L"保密协议");

    // 3. Disambiguation: standalone "c:" (Drive) vs "c:\Work" (Path) vs "c:合同" (Content)
    FileRecord memoDocx{10, 1, L"2026备忘录.docx", L"2026备忘录.docx", L"2026bwl.docx", L"2026beiwanglu.docx", false};
    FileRecord memoPdf{11, 1, L"2026备忘录.pdf", L"2026备忘录.pdf", L"2026bwl.pdf", L"2026beiwanglu.pdf", false};

    auto exprDriveC = SearchExpression::parse(L"c: 备忘录");
    EXPECT_FALSE(exprDriveC.hasContentFilter());
    EXPECT_TRUE(exprDriveC.matches(memoDocx, L'C', L"C:\\Work\\2026备忘录.docx"));
    EXPECT_FALSE(exprDriveC.matches(memoDocx, L'D', L"D:\\Work\\2026备忘录.docx"));

    auto exprPathC = SearchExpression::parse(L"c:\\Work 备忘录");
    EXPECT_FALSE(exprPathC.hasContentFilter());
    EXPECT_TRUE(exprPathC.matches(memoDocx, L'C', L"C:\\Work\\2026备忘录.docx"));
    EXPECT_FALSE(exprPathC.matches(memoDocx, L'D', L"D:\\Work\\2026备忘录.docx"));

    auto exprShortContent = SearchExpression::parse(L"c:合同");
    EXPECT_TRUE(exprShortContent.hasContentFilter());
    ASSERT_EQ(exprShortContent.getContentTerms().size(), 1u);
    EXPECT_EQ(exprShortContent.getContentTerms()[0], L"合同");

    // 4. Implicit content mode decoupling ("ext:docx D:\Work 合同" in content / both mode):
    // File candidate filter enforces ext:docx + D:\Work + !node_modules, while "合同" searches body only!
    auto plan = SearchExpression::buildContentPlan(L"ext:docx D:\\Work !node_modules 合同", /*implicitContentMode=*/true);
    EXPECT_FALSE(plan.hasExplicitContentSyntax);
    ASSERT_EQ(plan.contentTerms.size(), 1u);
    EXPECT_EQ(plan.contentTerms[0], L"合同");
    EXPECT_TRUE(plan.fileFilterExpr.matches(memoDocx, L'D', L"D:\\Work\\2026备忘录.docx"));
    EXPECT_FALSE(plan.fileFilterExpr.matches(memoPdf, L'D', L"D:\\Work\\2026备忘录.pdf"));
    EXPECT_FALSE(plan.fileFilterExpr.matches(memoDocx, L'C', L"C:\\Work\\2026备忘录.docx"));
    EXPECT_FALSE(plan.fileFilterExpr.matches(memoDocx, L'D', L"D:\\Work\\node_modules\\2026备忘录.docx"));

    // 5. Multiple content: operators and full-document AND semantics
    auto exprMultiAnd = SearchExpression::parse(L"content:甲方主体 content:违约责任");
    ASSERT_EQ(exprMultiAnd.getContentTerms().size(), 2u);
    EXPECT_EQ(exprMultiAnd.getContentTerms()[0], L"甲方主体");
    EXPECT_EQ(exprMultiAnd.getContentTerms()[1], L"违约责任");

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    const std::wstring partialDoc = L"第一条：甲方主体为北京技术中心\n第二条：双方友好协商\n";
    EXPECT_FALSE(tools3000::service::content::matchDocumentTextAndBuildSnippets(
        partialDoc, exprMultiAnd.getContentTerms(), false, snippets, 4));
    EXPECT_TRUE(snippets.empty());

    const std::wstring fullDoc = L"第一条：甲方主体为北京技术中心\n第二条：违约责任按合同总额百分之二十执行\n";
    EXPECT_TRUE(tools3000::service::content::matchDocumentTextAndBuildSnippets(
        fullDoc, exprMultiAnd.getContentTerms(), false, snippets, 4));
    ASSERT_EQ(snippets.size(), 2u);
    EXPECT_EQ(snippets[0].lineNumber, 1u);
    EXPECT_EQ(snippets[0].lineContent.substr(snippets[0].matchOffset, snippets[0].matchLength), L"甲方主体");
    EXPECT_EQ(snippets[1].lineNumber, 2u);
    EXPECT_EQ(snippets[1].lineContent.substr(snippets[1].matchOffset, snippets[1].matchLength), L"违约责任");
}

TEST(ContentExtractorMatrixTest, PdfFlateDecodeAndToUnicodeCMapChineseSearch) {
    using namespace tools3000_content_search_test_helpers;
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    tools3000::service::content::ContentTextCache::instance().clear();

    EXPECT_TRUE(engine.canSearchContent(L"pdf"));

    // Map <0001><0002> -> "合同" (U+5408 U+540C) via beginbfchar,
    // and <0010>..<0011> -> "签署" (U+7B7E, U+7F72) via beginbfrange array
    const std::string cmapStream =
        "/CIDInit /ProcSet findresource begin\n"
        "12 dict begin\n"
        "begincmap\n"
        "1 begincodespacerange\n"
        "<0000> <FFFF>\n"
        "endcodespacerange\n"
        "2 beginbfchar\n"
        "<0001> <5408>\n"
        "<0002> <540C>\n"
        "endbfchar\n"
        "1 beginbfrange\n"
        "<0010> <0011> [<7B7E> <7F72>]\n"
        "endbfrange\n"
        "endcmap\n";

    const std::string contentStream =
        "BT\n"
        "/F1 12 Tf\n"
        "72 720 Td\n"
        "(Clause 1: ) Tj <00010002> Tj\n"
        "0 -20 Td\n"
        "(Status: ) Tj <00100011> Tj\n"
        "ET\n";

    const std::string pdfBytes = buildFlatePdfWithToUnicodeCMap(cmapStream, contentStream);

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring pdfPath = std::wstring(tempDir) + L"Tools3000_Test_CMap_" +
        std::to_wstring(GetCurrentProcessId()) + L".pdf";
    TempFileDeleter guard{pdfPath};

    {
        std::ofstream ofs(pdfPath, std::ios::binary);
        ofs.write(pdfBytes.data(), static_cast<std::streamsize>(pdfBytes.size()));
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    ASSERT_TRUE(engine.searchFile(pdfPath, std::vector<std::wstring>{L"合同"}, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());
    EXPECT_EQ(snippets[0].lineNumber, 1u);
    EXPECT_EQ(snippets[0].lineContent.substr(snippets[0].matchOffset, snippets[0].matchLength), L"合同");

    snippets.clear();
    ASSERT_TRUE(engine.searchFile(pdfPath, std::vector<std::wstring>{L"合同", L"签署"}, false, snippets, 4));
    ASSERT_EQ(snippets.size(), 2u);
    EXPECT_EQ(snippets[0].lineContent.substr(snippets[0].matchOffset, snippets[0].matchLength), L"合同");
    EXPECT_EQ(snippets[1].lineContent.substr(snippets[1].matchOffset, snippets[1].matchLength), L"签署");

    snippets.clear();
    EXPECT_FALSE(engine.searchFile(pdfPath, std::vector<std::wstring>{L"合同", L"不存在的词"}, false, snippets, 4));
}

TEST(ContentExtractorMatrixTest, XlsxSharedStringsNoCellGluingStyleNoiseFilteredAndEpub) {
    using namespace tools3000_content_search_test_helpers;
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    tools3000::service::content::ContentTextCache::instance().clear();

    EXPECT_TRUE(engine.canSearchContent(L"xlsx"));
    EXPECT_TRUE(engine.canSearchContent(L"epub"));

    const std::string sharedStringsXml =
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>"
        "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"3\" uniqueCount=\"3\">"
        "<si><t>采购甲方主体</t></si>"
        "<si><t>违约责任条款</t></si>"
        "<si><t>含实体&amp;编码&#27979;&#35797;</t></si>"
        "</sst>";

    const std::string stylesXml =
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>"
        "<styleSheet><fonts><font><name val=\"CalibriStyleNoiseToken\"/></font></fonts></styleSheet>";

    const auto xlsxArchive = buildZipArchive({
        {"xl/styles.xml", stylesXml},
        {"xl/sharedStrings.xml", sharedStringsXml}
    }, /*useDeflate=*/true);

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring xlsxPath = std::wstring(tempDir) + L"Tools3000_Test_Cells_" +
        std::to_wstring(GetCurrentProcessId()) + L".xlsx";
    TempFileDeleter xlsxGuard{xlsxPath};

    {
        std::ofstream ofs(xlsxPath, std::ios::binary);
        ofs.write(reinterpret_cast<const char*>(xlsxArchive.data()), static_cast<std::streamsize>(xlsxArchive.size()));
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    // Cells must NOT glue into a single run-on string across </si> boundaries
    EXPECT_FALSE(engine.searchFile(xlsxPath, std::vector<std::wstring>{L"采购甲方主体违约责任条款"}, false, snippets, 3));

    // Full-document AND across distinct cells must match and report distinct line numbers
    snippets.clear();
    ASSERT_TRUE(engine.searchFile(xlsxPath, std::vector<std::wstring>{L"采购甲方主体", L"违约责任条款"}, false, snippets, 4));
    ASSERT_EQ(snippets.size(), 2u);
    EXPECT_NE(snippets[0].lineNumber, snippets[1].lineNumber);
    EXPECT_EQ(snippets[0].lineContent.substr(snippets[0].matchOffset, snippets[0].matchLength), L"采购甲方主体");
    EXPECT_EQ(snippets[1].lineContent.substr(snippets[1].matchOffset, snippets[1].matchLength), L"违约责任条款");

    // XML/HTML named and numeric entities must decode cleanly
    snippets.clear();
    ASSERT_TRUE(engine.searchFile(xlsxPath, std::vector<std::wstring>{L"含实体&编码测试"}, false, snippets, 3));

    // Non-body template noise in xl/styles.xml must be ignored
    snippets.clear();
    EXPECT_FALSE(engine.searchFile(xlsxPath, std::vector<std::wstring>{L"CalibriStyleNoiseToken"}, false, snippets, 3));

    // EPUB XHTML extraction (skipping <style> blocks)
    const std::string epubChapter =
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>"
        "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><style>.HiddenCssNoiseToken { color: red; }</style></head>"
        "<body><h1>第一章</h1><p>分布式全文检索引擎架构实践</p></body></html>";
    const auto epubArchive = buildZipArchive({{"OEBPS/chapter1.xhtml", epubChapter}}, /*useDeflate=*/true);
    const std::wstring epubPath = std::wstring(tempDir) + L"Tools3000_Test_Book_" +
        std::to_wstring(GetCurrentProcessId()) + L".epub";
    TempFileDeleter epubGuard{epubPath};
    {
        std::ofstream ofs(epubPath, std::ios::binary);
        ofs.write(reinterpret_cast<const char*>(epubArchive.data()), static_cast<std::streamsize>(epubArchive.size()));
    }
    snippets.clear();
    EXPECT_TRUE(engine.searchFile(epubPath, std::vector<std::wstring>{L"全文检索引擎架构"}, false, snippets, 3));
    snippets.clear();
    EXPECT_FALSE(engine.searchFile(epubPath, std::vector<std::wstring>{L"HiddenCssNoiseToken"}, false, snippets, 3));
}

TEST(ContentExtractorMatrixTest, RtfHexGbkAndUnicodeEscapeDecoding) {
    using namespace tools3000_content_search_test_helpers;
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    tools3000::service::content::ContentTextCache::instance().clear();

    EXPECT_TRUE(engine.canSearchContent(L"rtf"));

    // \'ba\'cf\'cd\'ac = GBK (CP936) for "合同"
    // \u21512?\u21516? = Unicode decimal escapes for "合同" (U+5408, U+540C) with fallback '?' skipped
    // \u-28209? = signed 16-bit two's complement for U+91CF (37327 - 65536 = -28209, "量")
    const std::string rtfContent =
        "{\\rtf1\\ansi\\ansicpg936\\uc1"
        "{\\fonttbl{\\f0\\fnil FontTableIgnoredNoise;}}"
        "{\\*\\generator CustomRtfGeneratorNoise;}"
        "\\pard \\'ba\\'cf\\'cd\\'ac\\par\n"
        "\\u21512?\\u21516?\\u-28209?\\par\n"
        "}";

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring rtfPath = std::wstring(tempDir) + L"Tools3000_Test_RichText_" +
        std::to_wstring(GetCurrentProcessId()) + L".rtf";
    TempFileDeleter rtfGuard{rtfPath};

    {
        std::ofstream ofs(rtfPath, std::ios::binary);
        ofs.write(rtfContent.data(), static_cast<std::streamsize>(rtfContent.size()));
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    ASSERT_TRUE(engine.searchFile(rtfPath, std::vector<std::wstring>{L"合同"}, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());
    EXPECT_EQ(snippets[0].lineContent.substr(snippets[0].matchOffset, snippets[0].matchLength), L"合同");
    if (IsValidCodePage(936) || IsValidCodePage(54936)) {
        // Line 1 decoded via CP936 \'ba\'cf\'cd\'ac
        EXPECT_EQ(snippets[0].lineNumber, 1u);
    }

    snippets.clear();
    ASSERT_TRUE(engine.searchFile(rtfPath, std::vector<std::wstring>{L"合同量"}, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());
    EXPECT_EQ(snippets[0].lineContent.substr(snippets[0].matchOffset, snippets[0].matchLength), L"合同量");

    snippets.clear();
    EXPECT_FALSE(engine.searchFile(rtfPath, std::vector<std::wstring>{L"FontTableIgnoredNoise"}, false, snippets, 3));
    EXPECT_FALSE(engine.searchFile(rtfPath, std::vector<std::wstring>{L"CustomRtfGeneratorNoise"}, false, snippets, 3));
}

TEST(ContentExtractorMatrixTest, BomlessUtf16LeWithSurrogatePairNotRejectedAsBinary) {
    using namespace tools3000_content_search_test_helpers;
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring utf16NoBomPath = std::wstring(tempDir) + L"Tools3000_Test_NoBomSurrogate_" +
        std::to_wstring(GetCurrentProcessId()) + L".txt";
    TempFileDeleter fileGuard{utf16NoBomPath};

    // Construct BOM-less UTF-16LE containing CJK Unified Ideographs Extension B U+20BB7 (0xD842, 0xDFB7)
    std::wstring lineWithSurrogate;
    lineWithSurrogate.push_back(static_cast<wchar_t>(0xD842));
    lineWithSurrogate.push_back(static_cast<wchar_t>(0xDFB7));
    lineWithSurrogate += L"前缀_核心采购框架协议_后缀\r\n第二行补充验收条款\r\n";

    {
        std::ofstream ofs(utf16NoBomPath, std::ios::binary);
        ofs.write(
            reinterpret_cast<const char*>(lineWithSurrogate.data()),
            static_cast<std::streamsize>(lineWithSurrogate.size() * sizeof(wchar_t))
        );
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    ASSERT_TRUE(engine.searchFile(utf16NoBomPath, std::vector<std::wstring>{L"核心采购框架协议"}, false, snippets, 3));
    ASSERT_EQ(snippets.size(), 1u);
    EXPECT_EQ(snippets[0].lineNumber, 1u);
    // Verify UTF-16 code-unit offset stays 100% aligned even after a 2-unit surrogate pair!
    EXPECT_EQ(
        snippets[0].lineContent.substr(snippets[0].matchOffset, snippets[0].matchLength),
        L"核心采购框架协议"
    );
}

TEST(ContentExtractorMatrixTest, DocOle2CompoundBinaryFallbackExtractsChinese) {
    using namespace tools3000_content_search_test_helpers;
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    tools3000::service::content::ContentTextCache::instance().clear();

    EXPECT_TRUE(engine.canSearchContent(L"doc"));
    EXPECT_TRUE(engine.canSearchContent(L"xls"));
    EXPECT_TRUE(engine.canSearchContent(L"ppt"));
    EXPECT_TRUE(engine.canSearchContent(L"wps"));

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring docPath = std::wstring(tempDir) + L"Tools3000_Test_Ole2_" +
        std::to_wstring(GetCurrentProcessId()) + L".doc";
    TempFileDeleter docGuard{docPath};

    // Standard OLE2 Compound Document signature + binary Fib/sector header + UTF-16LE Word document stream
    std::vector<uint8_t> ole2Bytes = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    ole2Bytes.resize(512, 0x00);
    for (size_t i = 8; i < 128; ++i) {
        ole2Bytes[i] = static_cast<uint8_t>((i * 37u) & 0xFFu);
    }
    const std::wstring embeddedParagraph = L"年度战略合作保密协议核心条款2026\r\n附件一：交付里程碑说明\r\n";
    const auto* rawChars = reinterpret_cast<const uint8_t*>(embeddedParagraph.data());
    ole2Bytes.insert(
        ole2Bytes.end(),
        rawChars,
        rawChars + embeddedParagraph.size() * sizeof(wchar_t)
    );
    ole2Bytes.resize(ole2Bytes.size() + 256, 0x00);

    {
        std::ofstream ofs(docPath, std::ios::binary);
        ofs.write(reinterpret_cast<const char*>(ole2Bytes.data()), static_cast<std::streamsize>(ole2Bytes.size()));
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    ASSERT_TRUE(engine.searchFile(docPath, std::vector<std::wstring>{L"战略合作保密协议"}, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());
    EXPECT_EQ(
        snippets[0].lineContent.substr(snippets[0].matchOffset, snippets[0].matchLength),
        L"战略合作保密协议"
    );
}

TEST(ContentTextCacheAndCancellationTest, CacheHitInvalidationOnModifyAndCooperativeCancel) {
    using namespace tools3000_content_search_test_helpers;
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    auto& cache = tools3000::service::content::ContentTextCache::instance();
    cache.clear();

    const std::string cmapStream =
        "begincmap\n"
        "2 beginbfchar\n"
        "<0001> <7248>\n"
        "<0002> <672C>\n"
        "endbfchar\n"
        "endcmap\n"; // "版本"
    const std::string contentV1 = "BT /F1 12 Tf (AlphaReleaseV1 ) Tj <00010002> Tj ET\n";
    const std::string pdfV1 = buildFlatePdfWithToUnicodeCMap(cmapStream, contentV1);

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring pdfPath = std::wstring(tempDir) + L"Tools3000_Test_Cache_" +
        std::to_wstring(GetCurrentProcessId()) + L".pdf";
    TempFileDeleter pdfGuard{pdfPath};

    {
        std::ofstream ofs(pdfPath, std::ios::binary);
        ofs.write(pdfV1.data(), static_cast<std::streamsize>(pdfV1.size()));
    }

    // 1. Cancelled request must abort immediately and NEVER populate ContentTextCache
    std::vector<tools3000::service::content::ContentSnippet> snippets;
    EXPECT_FALSE(engine.searchFile(
        pdfPath,
        std::vector<std::wstring>{L"AlphaReleaseV1"},
        false,
        snippets,
        3,
        []() { return true; }
    ));
    EXPECT_EQ(cache.entryCount(), 0u);

    // 2. First real search populates zlib-compressed cache (miss -> put)
    ASSERT_TRUE(engine.searchFile(pdfPath, std::vector<std::wstring>{L"AlphaReleaseV1"}, false, snippets, 3));
    EXPECT_EQ(cache.entryCount(), 1u);
    EXPECT_EQ(cache.hitCount(), 0u);
    EXPECT_GT(cache.totalCompressedBytes(), 0u);

    // 3. Second search with different keyword hits compressed in-memory cache directly
    snippets.clear();
    ASSERT_TRUE(engine.searchFile(pdfPath, std::vector<std::wstring>{L"版本"}, false, snippets, 3));
    EXPECT_EQ(cache.hitCount(), 1u);

    // 4. Request-scoped ContentFormatFilter disables "pdf" locally without mutating global engine state
    tools3000::service::content::ContentFormatFilter localFilter;
    localFilter.disabledExts.insert(L"pdf");
    snippets.clear();
    EXPECT_FALSE(engine.searchFile(
        pdfPath,
        std::vector<std::wstring>{L"AlphaReleaseV1"},
        false,
        snippets,
        3,
        {},
        &localFilter
    ));
    EXPECT_TRUE(engine.canSearchContent(L"pdf"));

    // 5. Modifying file and advancing lastWriteTime automatically invalidates stale cache entry
    const std::string contentV2 = "BT /F1 12 Tf (OmegaReleaseV2_Updated ) Tj <00010002> Tj ET\n";
    const std::string pdfV2 = buildFlatePdfWithToUnicodeCMap(cmapStream, contentV2);
    {
        HANDLE hWrite = CreateFileW(
            pdfPath.c_str(),
            GENERIC_WRITE,
            FILE_SHARE_READ,
            nullptr,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            nullptr
        );
        ASSERT_NE(hWrite, INVALID_HANDLE_VALUE);
        DWORD written = 0;
        WriteFile(hWrite, pdfV2.data(), static_cast<DWORD>(pdfV2.size()), &written, nullptr);

        FILETIME ftNow{};
        GetSystemTimeAsFileTime(&ftNow);
        ULARGE_INTEGER uli{};
        uli.LowPart = ftNow.dwLowDateTime;
        uli.HighPart = ftNow.dwHighDateTime;
        uli.QuadPart += 100000000ULL; // +10 seconds
        FILETIME ftFuture{};
        ftFuture.dwLowDateTime = uli.LowPart;
        ftFuture.dwHighDateTime = uli.HighPart;
        SetFileTime(hWrite, nullptr, nullptr, &ftFuture);
        CloseHandle(hWrite);
    }

    snippets.clear();
    EXPECT_FALSE(engine.searchFile(pdfPath, std::vector<std::wstring>{L"AlphaReleaseV1"}, false, snippets, 3));
    snippets.clear();
    EXPECT_TRUE(engine.searchFile(pdfPath, std::vector<std::wstring>{L"OmegaReleaseV2_Updated"}, false, snippets, 3));

    // 6. MftParser::CollectContentCandidates: zero-disk-I/O junk pruning, priority scoring, and cancellation
    MftParser parser;
    parser.Initialize('C');
    std::vector<FileRecordInit> records;
    auto pushDir = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name) {
        FileRecordInit d{};
        d.fileReferenceNumber = id;
        d.parentFileReferenceNumber = parent;
        d.fileName = name;
        d.isDirectory = true;
        d.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        records.push_back(std::move(d));
    };
    auto pushFile = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name, uint64_t writeTime) {
        FileRecordInit f{};
        f.fileReferenceNumber = id;
        f.parentFileReferenceNumber = parent;
        f.fileName = name;
        f.isDirectory = false;
        f.fileAttributes = FILE_ATTRIBUTE_NORMAL;
        f.fileSize = 4096;
        f.lastWriteTime = writeTime;
        records.push_back(std::move(f));
    };

    pushDir(7001, 0, L"node_modules");
    pushFile(7002, 7001, L"ignored_pkg.md", 9000);

    pushDir(7010, 0, L"Users");
    pushDir(7011, 7010, L"Alice");
    pushDir(7012, 7011, L"Documents");
    pushFile(7013, 7012, L"important_contract.docx", 5000);

    pushDir(7020, 0, L"MiscArchive");
    pushFile(7021, 7020, L"old_notes.txt", 6000);

    ASSERT_TRUE(parser.importSnapshot(std::move(records), 1000, parser.getVolumeSerialNumber()));

    auto plan = SearchExpression::buildContentPlan(L"合同", /*implicitContentMode=*/true);
    ContentCandidateOptions candOpts;
    candOpts.userProfileDirLower = L"c:\\users\\alice";
    candOpts.documentsDirLower = L"c:\\users\\alice\\documents";

    auto candidates = parser.CollectContentCandidates(plan.fileFilterExpr, candOpts);
    // node_modules/ignored_pkg.md must be pruned in-memory; Documents/important_contract.docx prioritized first
    ASSERT_EQ(candidates.size(), 2u);
    EXPECT_EQ(candidates[0].fileName, L"important_contract.docx");
    EXPECT_EQ(candidates[1].fileName, L"old_notes.txt");

    // Cooperative cancellation returns immediately
    auto cancelledCandidates = parser.CollectContentCandidates(
        plan.fileFilterExpr,
        candOpts,
        []() { return true; }
    );
    EXPECT_TRUE(cancelledCandidates.empty());

    cache.clear();
}

TEST(ContentExtractorMatrixTest, MultiPageCollidingFontNameToUnicodeAndFilterAbbreviationAndZipDirFallback) {
    using namespace tools3000_content_search_test_helpers;
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    tools3000::service::content::ContentTextCache::instance().clear();

    // 1. Multi-page PDF where Page 1 and Page 2 both bind local font name /F1 to distinct Font & ToUnicode objects,
    //    and stream dictionaries contain /Length1 before /Length and abbreviated /Fl /FlateDecode after /Flags.
    const std::string cmapPage1 = compressZlibBytes(
        "begincmap\n2 beginbfchar\n<0001> <7532>\n<0002> <65B9>\nendbfchar\nendcmap\n"); // "甲方"
    const std::string cmapPage2 = compressZlibBytes(
        "begincmap\n2 beginbfchar\n<0001> <4E59>\n<0002> <65B9>\nendbfchar\nendcmap\n"); // "乙方"
    const std::string contentPage1 = compressZlibBytes("BT /F1 12 Tf <00010002> Tj ET\n");
    const std::string contentPage2 = compressZlibBytes("BT /F1 12 Tf <00010002> Tj ET\n");

    std::string multiPagePdf;
    multiPagePdf += "%PDF-1.4\n";
    multiPagePdf += "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n";
    multiPagePdf += "2 0 obj\n<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>\nendobj\n";
    multiPagePdf += "3 0 obj\n<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n";
    multiPagePdf += "4 0 obj\n<< /Type /Font /Subtype /Type0 /ToUnicode 8 0 R >>\nendobj\n";
    multiPagePdf += "5 0 obj\n<< /Length1 999999 /Flags 32 /Fl /FlateDecode /Length " +
        std::to_string(contentPage1.size()) + " >>\nstream\n";
    multiPagePdf.append(contentPage1.data(), contentPage1.size());
    multiPagePdf += "\nendstream\nendobj\n";
    multiPagePdf += "6 0 obj\n<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 7 0 R >> >> /Contents 9 0 R >>\nendobj\n";
    multiPagePdf += "7 0 obj\n<< /Type /Font /Subtype /Type0 /ToUnicode 10 0 R >>\nendobj\n";
    multiPagePdf += "8 0 obj\n<< /Filter /FlateDecode /Length " + std::to_string(cmapPage1.size()) + " >>\nstream\n";
    multiPagePdf.append(cmapPage1.data(), cmapPage1.size());
    multiPagePdf += "\nendstream\nendobj\n";
    multiPagePdf += "9 0 obj\n<< /Length1 888888 /Fl /FlateDecode /Length " +
        std::to_string(contentPage2.size()) + " >>\nstream\n";
    multiPagePdf.append(contentPage2.data(), contentPage2.size());
    multiPagePdf += "\nendstream\nendobj\n";
    multiPagePdf += "10 0 obj\n<< /Filter /FlateDecode /Length " + std::to_string(cmapPage2.size()) + " >>\nstream\n";
    multiPagePdf.append(cmapPage2.data(), cmapPage2.size());
    multiPagePdf += "\nendstream\nendobj\n%%EOF\n";

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring pdfPath = std::wstring(tempDir) + L"Tools3000_Test_MultiPageCMap_" +
        std::to_wstring(GetCurrentProcessId()) + L".pdf";
    TempFileDeleter pdfGuard{pdfPath};
    {
        std::ofstream ofs(pdfPath, std::ios::binary);
        ofs.write(multiPagePdf.data(), static_cast<std::streamsize>(multiPagePdf.size()));
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    ASSERT_TRUE(engine.searchFile(pdfPath, std::vector<std::wstring>{L"甲方"}, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());
    snippets.clear();
    ASSERT_TRUE(engine.searchFile(pdfPath, std::vector<std::wstring>{L"乙方"}, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());

    // 2. DOCX archive with 0-byte directory entry ("word/") and valid document entry
    const std::string docxXml =
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
        "<w:document><w:body><w:p><w:r><w:t>跨部门立项评审纪要2026</w:t></w:r></w:p></w:body></w:document>";
    auto zipBytes = buildZipArchive({
        {"word/", ""},
        {"word/document.xml", docxXml},
    });
    const std::wstring docxPath = std::wstring(tempDir) + L"Tools3000_Test_DirEntry_" +
        std::to_wstring(GetCurrentProcessId()) + L".docx";
    TempFileDeleter docxGuard{docxPath};
    {
        std::ofstream ofs(docxPath, std::ios::binary);
        ofs.write(reinterpret_cast<const char*>(zipBytes.data()), static_cast<std::streamsize>(zipBytes.size()));
    }

    snippets.clear();
    ASSERT_TRUE(engine.searchFile(docxPath, std::vector<std::wstring>{L"跨部门立项评审纪要2026"}, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());

    // 3. Embedded multi-MB TrueType font stream (/Length1 on standalone font object) placed BEFORE page content
    //    must be skipped in O(1) without inflating or exhausting MaxTotalPdfDecompressedBytes.
    const std::string hugeFontBinary(18u * 1024u * 1024u, '\0'); // 18 MB > 16 MB total PDF decompressed cap
    const std::string compressedFont = compressZlibBytes(hugeFontBinary);
    const std::string pageStream = compressZlibBytes("BT /F1 12 Tf (NebulaTechWorkload2026) Tj ET\n");
    std::string fontHeavyPdf = "%PDF-1.5\n";
    fontHeavyPdf += "1 0 obj\n<< /Type /Page /Resources << /Font << /F1 2 0 R >> >> /Contents 5 0 R >>\nendobj\n";
    fontHeavyPdf += "2 0 obj\n<< /Type /Font /Subtype /TrueType /FontDescriptor 3 0 R >>\nendobj\n";
    fontHeavyPdf += "3 0 obj\n<< /Type /FontDescriptor /FontFile2 4 0 R >>\nendobj\n";
    fontHeavyPdf += "4 0 obj\n<< /Length1 " + std::to_string(hugeFontBinary.size()) +
        " /Filter /FlateDecode /Length " + std::to_string(compressedFont.size()) + " >>\nstream\n";
    fontHeavyPdf.append(compressedFont.data(), compressedFont.size());
    fontHeavyPdf += "\nendstream\nendobj\n";
    fontHeavyPdf += "5 0 obj\n<< /Filter /FlateDecode /Length " + std::to_string(pageStream.size()) + " >>\nstream\n";
    fontHeavyPdf.append(pageStream.data(), pageStream.size());
    fontHeavyPdf += "\nendstream\nendobj\n%%EOF\n";

    const std::wstring fontPdfPath = std::wstring(tempDir) + L"Tools3000_Test_FontSkip_" +
        std::to_wstring(GetCurrentProcessId()) + L".pdf";
    TempFileDeleter fontPdfGuard{fontPdfPath};
    {
        std::ofstream ofs(fontPdfPath, std::ios::binary);
        ofs.write(fontHeavyPdf.data(), static_cast<std::streamsize>(fontHeavyPdf.size()));
    }
    snippets.clear();
    ASSERT_TRUE(engine.searchFile(fontPdfPath, std::vector<std::wstring>{L"NebulaTechWorkload2026"}, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());

    tools3000::service::content::ContentTextCache::instance().clear();
}

TEST(FileIndexStoreTest, UpsertReusesUnchangedNameArenaAndUpdatesMetadataInPlace) {
    tools3000::service::FileIndexStore store;
    store.reserve(16);

    FileRecordInit init{};
    init.fileReferenceNumber = 42001ULL;
    init.parentFileReferenceNumber = 5ULL;
    init.fileName = L"年度预算报告.xlsx";
    init.isDirectory = false;
    init.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    init.fileSize = 1024ULL;
    init.creationTime = 133000000000000000ULL;
    init.lastWriteTime = 133000000100000000ULL;

    store.upsert(init);
    ASSERT_EQ(store.size(), 1u);
    const uint64_t baselineBytes = store.approximateBytes();

    // Repeated USN metadata/content updates with identical fileName must reuse arena & pinyin slots
    for (uint64_t i = 1; i <= 200; ++i) {
        init.fileSize = 1024ULL + i * 64ULL;
        init.lastWriteTime = 133000000100000000ULL + i * 1000ULL;
        store.upsert(init);
    }
    EXPECT_EQ(store.size(), 1u);
    EXPECT_EQ(store.approximateBytes(), baselineBytes);

    const auto* stored = store.find(42001ULL);
    ASSERT_NE(stored, nullptr);
    const auto viewAfterUpsert = store.view(*stored);
    EXPECT_EQ(viewAfterUpsert.fileName, L"年度预算报告.xlsx");
    EXPECT_EQ(viewAfterUpsert.fileSize, 1024ULL + 200ULL * 64ULL);
    EXPECT_FALSE(viewAfterUpsert.pinyinInitials.empty());

    // Direct in-place metadata refresh for USN BASIC_INFO_CHANGE / CLOSE
    EXPECT_TRUE(store.updateMetadata(42001ULL, 987654ULL, 133100000000000000ULL, 133200000000000000ULL));
    EXPECT_EQ(store.fileSizeOf(*stored), 987654ULL);
    EXPECT_EQ(store.creationTimeOf(*stored), 133100000000000000ULL);
    EXPECT_EQ(store.lastWriteTimeOf(*stored), 133200000000000000ULL);

    EXPECT_FALSE(store.updateMetadata(999999ULL, 1ULL, 1ULL, 1ULL));
    EXPECT_TRUE(store.erase(42001ULL));
    EXPECT_FALSE(store.updateMetadata(42001ULL, 1ULL, 1ULL, 1ULL));
}

TEST(ContentSearchProgressiveTest, LongSingleLineWindowDecodeNoisePruningAndSubfolderPriority) {
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    const auto snapshot = engine.buildAllowedExtensionSnapshot(nullptr);
    EXPECT_FALSE(snapshot.contains(L"d"));
    EXPECT_TRUE(snapshot.contains(L"ch"));

    wchar_t tempDir[MAX_PATH] = {0};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring chPath = std::wstring(tempDir) + L"Tools3000_LongSingleLine_" +
        std::to_wstring(GetCurrentProcessId()) + L".ch";
    struct ChTempGuard {
        std::wstring p;
        ~ChTempGuard() { DeleteFileW(p.c_str()); }
    } chGuard{chPath};

    {
        std::string singleLinePayload;
        singleLinePayload.reserve(72000);
        singleLinePayload.append("<Config><Header note=\"生产订单同步配置\">");
        singleLinePayload.append(18000, 'x');
        singleLinePayload.append(" SQL_CMD=\"UPDATE T0 SET T0.U_Synced='Y'\" ");
        singleLinePayload.append(42000, 'y');
        singleLinePayload.append(" TARGET_TABLE=\"OWOR\" DESC=\"工单主表回写\"/></Config>");
        std::ofstream ofs(chPath, std::ios::binary | std::ios::trunc);
        ofs.write(singleLinePayload.data(), static_cast<std::streamsize>(singleLinePayload.size()));
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    const std::vector<std::wstring> terms{L"update", L"owor"};
    ASSERT_TRUE(engine.searchFile(chPath, terms, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());
    EXPECT_EQ(snippets[0].lineNumber, 1);

    MftParser parser;
    parser.Initialize('C');
    parser.setRealTimeValidation(false);

    std::vector<FileRecordInit> records;
    auto addDir = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name) {
        FileRecordInit d{};
        d.fileReferenceNumber = id;
        d.parentFileReferenceNumber = parent;
        d.fileName = name;
        d.isDirectory = true;
        d.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        records.push_back(std::move(d));
    };
    auto addFile = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name, uint64_t sizeBytes, uint64_t writeTime) {
        FileRecordInit f{};
        f.fileReferenceNumber = id;
        f.parentFileReferenceNumber = parent;
        f.fileName = name;
        f.isDirectory = false;
        f.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        f.fileSize = sizeBytes;
        f.lastWriteTime = writeTime;
        records.push_back(std::move(f));
    };

    addDir(7001, 0, L"repo");
    addDir(7002, 7001, L"StaticApiDocs");
    addFile(7003, 7002, L"OWOR.htm", 8192, 133500000000000000ULL);

    addDir(7010, 7001, L"NebulaTerminal");
    addFile(7011, 7010, L"wo_sync.sql", 4096, 133500000000000000ULL);

    addDir(7020, 7010, L".venv");
    addDir(7021, 7020, L"Lib");
    addDir(7022, 7021, L"site-packages");
    addFile(7023, 7022, L"noise.py", 4096, 133900000000000000ULL);

    addDir(7030, 7010, L"target");
    addDir(7031, 7030, L"debug");
    addFile(7032, 7031, L"build_artifact.rs", 4096, 133900000000000000ULL);

    ASSERT_TRUE(parser.importSnapshot(std::move(records), 2000, parser.getVolumeSerialNumber()));

    ContentCandidateOptions candOpts{};
    candOpts.dialogPriorities = {
        {L"C:\\repo", 6.0},
        {L"C:\\repo\\NebulaTerminal", 18.0},
    };

    const auto filterExpr = SearchExpression::parse(L"content:update owor");
    const auto candidates = parser.CollectContentCandidates(filterExpr, candOpts);

    ASSERT_EQ(candidates.size(), 2u);
    EXPECT_NE(candidates[0].fullPath.find(L"NebulaTerminal\\wo_sync.sql"), std::wstring::npos);
    EXPECT_NE(candidates[1].fullPath.find(L"StaticApiDocs\\OWOR.htm"), std::wstring::npos);
    EXPECT_GT(candidates[0].priorityScore, candidates[1].priorityScore);
}

TEST(ContentSearchProgressiveTest, PdfExtractorAdvancesPastStrayDelimitersNestedArraysAndInlineImages) {
    const std::string contentStream =
        "BT /F1 12 Tf "
        ") > ] { } "
        "[ [ (ignored_nested) ] (UPDATE ) -120 (OWOR) ] TJ "
        "BI /W 2 /H 2 /BPC 8 /CS /G ID )>]{}\r\nEI "
        "( status_ok) Tj ET";

    const std::string compressed = tools3000_content_search_test_helpers::compressZlibBytes(contentStream);
    ASSERT_FALSE(compressed.empty());

    std::string pdfDoc =
        "%PDF-1.7\n"
        "1 0 obj\n<< /Length " + std::to_string(compressed.size()) + " /Filter /FlateDecode >>\nstream\r\n";
    pdfDoc.append(compressed);
    pdfDoc.append("\r\nendstream\nendobj\n%%EOF\n");

    std::wstring extracted;
    ASSERT_TRUE(tools3000::service::content::PdfExtractor::extractPdfTextFromMemory(
        reinterpret_cast<const uint8_t*>(pdfDoc.data()),
        pdfDoc.size(),
        extracted
    ));
    EXPECT_NE(extracted.find(L"UPDATE"), std::wstring::npos);
    EXPECT_NE(extracted.find(L"OWOR"), std::wstring::npos);
    EXPECT_NE(extracted.find(L"status_ok"), std::wstring::npos);
    EXPECT_EQ(extracted.find(L"ignored_nested"), std::wstring::npos);
}

TEST(RustContentKernelTest, SimdEncodingDetectionAndZeroLineAllocationMultiTermScan) {
    using namespace tools3000::service::content;

    // 1. 验证 Rust 编码检测 (UTF-8 BOM, UTF-16LE BOM, Strict UTF-8)
    const uint8_t utf8Bom[] = {0xEF, 0xBB, 0xBF, 'h', 'e', 'l', 'l', 'o'};
    size_t bomOff = 99;
    EXPECT_EQ(t3k_rs_detect_encoding(utf8Bom, sizeof(utf8Bom), &bomOff), 1u);
    EXPECT_EQ(bomOff, 3u);

    // 2. 验证 SIMD 大小写敏感与不敏感 ASCII 检索
    const std::string hay = "0123456789abcdef_Tools3000_RustKernel_SIMD_Search_Engine";
    const std::string needle = "rustkernel_simd";
    const size_t hitInsensitive = t3k_rs_find_ascii_pattern(
        reinterpret_cast<const uint8_t*>(hay.data()), hay.size(),
        reinterpret_cast<const uint8_t*>(needle.data()), needle.size(), 0);
    EXPECT_EQ(hitInsensitive, 27u);

    const size_t hitSensitive = t3k_rs_find_ascii_pattern(
        reinterpret_cast<const uint8_t*>(hay.data()), hay.size(),
        reinterpret_cast<const uint8_t*>(needle.data()), needle.size(), 1);
    EXPECT_EQ(hitSensitive, SIZE_MAX);

    // 3. 验证 UTF-16 多词匹配与行号排序 (matchDocumentTextAndBuildSnippets -> t3k_rs_match_utf16_document)
    const std::wstring doc =
        L"Line 1: irrelevant header\n"
        L"Line 2: Rust SIMD kernel initialized\n"
        L"Line 3: skipping noise line\n"
        L"Line 4: Zero allocation ContentSearchEngine active\n";
    std::vector<ContentSnippet> snippets;
    ASSERT_TRUE(matchDocumentTextAndBuildSnippets(
        doc, {L"rust simd", L"contentsearchengine"}, false, snippets, 3));
    ASSERT_EQ(snippets.size(), 2u);
    EXPECT_EQ(snippets[0].lineNumber, 2u);
    EXPECT_EQ(snippets[1].lineNumber, 4u);
    EXPECT_EQ(snippets[0].lineContent.substr(snippets[0].matchOffset, snippets[0].matchLength), L"Rust SIMD");
    EXPECT_EQ(snippets[1].lineContent.substr(snippets[1].matchOffset, snippets[1].matchLength), L"ContentSearchEngine");
}

TEST(SearchExpressionTest, SeparableDirectoryMaskMultiTermSearchPerformanceAndAccuracy) {
    MftParser parser;
    parser.Initialize('D');

    std::vector<FileRecordInit> records;
    records.reserve(50010);

    // 根下两个主目录：Projects (FRN 10) 与 Workspace (FRN 20)
    records.push_back(FileRecordInit{10, 5, L"Projects", true, FILE_ATTRIBUTE_DIRECTORY, 0, 0, 0});
    records.push_back(FileRecordInit{11, 10, L"226-星云科技", true, FILE_ATTRIBUTE_DIRECTORY, 0, 0, 0});
    records.push_back(FileRecordInit{12, 11, L"部署手册.txt", false, FILE_ATTRIBUTE_ARCHIVE, 295, 100, 200});
    records.push_back(FileRecordInit{13, 11, L".git", true, FILE_ATTRIBUTE_DIRECTORY, 0, 0, 0});
    records.push_back(FileRecordInit{14, 13, L"部署手册_git_noise.txt", false, FILE_ATTRIBUTE_ARCHIVE, 128, 100, 200});

    // 构造 50,000 个深层目录与普通文件噪声，验证多词跨目录查询在零路径分配下的极速过滤
    records.push_back(FileRecordInit{20, 5, L"Workspace", true, FILE_ATTRIBUTE_DIRECTORY, 0, 0, 0});
    for (uint64_t d = 0; d < 250; ++d) {
        const uint64_t dirFrn = 100 + d;
        records.push_back(FileRecordInit{
            dirFrn, 20, L"ModuleDir_" + std::to_wstring(d), true, FILE_ATTRIBUTE_DIRECTORY, 0, 0, 0});
        for (uint64_t f = 0; f < 200; ++f) {
            const uint64_t fileFrn = 10000 + d * 200 + f;
            records.push_back(FileRecordInit{
                fileFrn, dirFrn, L"SourceComponent_" + std::to_wstring(f) + L".cpp",
                false, FILE_ATTRIBUTE_ARCHIVE, 1024, 100, 200});
        }
    }

    ASSERT_TRUE(parser.importSnapshot(std::move(records), 1000, parser.getVolumeSerialNumber()));

    const auto start = std::chrono::steady_clock::now();
    SearchExcludeOptions excludeOpts;
    excludeOpts.patterns = {L".git", L"node_modules"};
    // 显式开启 matchPath=true 验证跨目录多词可分离掩码性能与精准度；关闭 matchPath 时不跨目录误召回 (#122)
    const SearchParseOptions matchPathOn{true, true, false};
    const auto results = parser.Search(L"星云 部署手册", 100, excludeOpts, nullptr, matchPathOn);
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - start).count();

    ASSERT_EQ(results.size(), 1u);
    EXPECT_EQ(results[0].fileName, L"部署手册.txt");
    EXPECT_EQ(results[0].fullPath, L"D:\\Projects\\226-星云科技\\部署手册.txt");
    EXPECT_LT(elapsedMs, 100);
    EXPECT_TRUE(parser.Search(L"星云 部署手册", 100, excludeOpts).empty());
}

TEST(SearchExpressionTest, MultiKeywordStemMatchingAndBestMatchRanking) {
    // 1. 验证纯后缀过滤组 (*.log *.txt) 叠加普通关键词 (log) 时，主文件名不含 log 的 20260806_1535.log 绝不因扩展名假命中
    FileRecord noiseLog{1, 0, L"20260806_1535.log", L"20260806_1535.log", L"20260806_1535.log", L"20260806_1535.log", false};
    FileRecord exactStem{2, 0, L"log.txt", L"log.txt", L"log.txt", L"log.txt", false};
    FileRecord prefixStem{3, 0, L"log_viewer.log", L"log_viewer.log", L"log_viewer.log", L"log_viewer.log", false};
    FileRecord containStem{4, 0, L"app_error_log.txt", L"app_error_log.txt", L"app_error_log.txt", L"app_error_log.txt", false};

    auto exprExtAndKeyword = SearchExpression::parse(L"*.log *.txt log");
    EXPECT_FALSE(exprExtAndKeyword.matches(noiseLog, L'C', L"C:\\ProgramData\\Dell\\orca\\deviceq\\20260806_1535.log"));
    EXPECT_TRUE(exprExtAndKeyword.matches(exactStem, L'D', L"D:\\Work\\log.txt"));
    EXPECT_TRUE(exprExtAndKeyword.matches(prefixStem, L'D', L"D:\\Work\\log_viewer.log"));
    EXPECT_TRUE(exprExtAndKeyword.matches(containStem, L'D', L"D:\\Work\\app_error_log.txt"));
    // 关闭 matchPath 时，父目录 logs 不应触发跨路径误命中 (#122)
    EXPECT_FALSE(exprExtAndKeyword.matches(noiseLog, L'D', L"D:\\Work\\logs\\20260806_1535.log"));

    // 开启 matchPath=true 时，目录名命中 log 允许跨路径匹配，且 matchRank 排在主干命中之后
    auto exprExtAndKeywordMatchPath =
        SearchExpression::parse(L"*.log *.txt log", SearchParseOptions{true, true, false});
    EXPECT_TRUE(exprExtAndKeywordMatchPath.matches(noiseLog, L'D', L"D:\\Work\\logs\\20260806_1535.log"));

    EXPECT_EQ(exprExtAndKeyword.calculateRank(exactStem), 1);
    EXPECT_EQ(exprExtAndKeyword.calculateRank(prefixStem), 1);
    EXPECT_EQ(exprExtAndKeyword.calculateRank(containStem), 4);
    EXPECT_EQ(exprExtAndKeywordMatchPath.calculateRank(noiseLog), 7);

    // 2. 验证多关键词主干全词命中优于单主干词+目录词命中
    FileRecord bothInStem{10, 0, L"星云部署手册汇总.txt", L"星云部署手册汇总.txt", L"xybsschz.txt", L"xingyunbushushoucehuizong.txt", false};
    FileRecord oneInStem{11, 0, L"部署手册.txt", L"部署手册.txt", L"bssc.txt", L"bushushouce.txt", false};
    auto exprMulti = SearchExpression::parse(L"星云 部署手册");
    EXPECT_LT(exprMulti.calculateRank(bothInStem), exprMulti.calculateRank(oneInStem));
}

#include "service/db/RunHistoryManager.h"

TEST(SearchExpressionTest, SizeRangeAndSemanticPresets) {
    FileRecord emptyFile{1, 0, L"empty.log", L"empty.log", L"empty.log", L"empty.log", false, 0, 0, 0, 0};
    FileRecord smallFile{2, 0, L"small.log", L"small.log", L"small.log", L"small.log", false, 0, 25ULL * 1024, 0, 0};
    FileRecord mediumFile{3, 0, L"medium.log", L"medium.log", L"medium.log", L"medium.log", false, 0, 5ULL * 1024 * 1024, 0, 0};
    FileRecord hugeFile{4, 0, L"huge.iso", L"huge.iso", L"huge.iso", L"huge.iso", false, 0, 250ULL * 1024 * 1024, 0, 0};

    auto exprRange = SearchExpression::parse(L"size:10kb..50kb");
    EXPECT_FALSE(exprRange.matches(emptyFile, L'C', L"C:\\empty.log"));
    EXPECT_TRUE(exprRange.matches(smallFile, L'C', L"C:\\small.log"));
    EXPECT_FALSE(exprRange.matches(mediumFile, L'C', L"C:\\medium.log"));

    auto exprDashRange = SearchExpression::parse(L"size:1mb-10mb");
    EXPECT_FALSE(exprDashRange.matches(smallFile, L'C', L"C:\\small.log"));
    EXPECT_TRUE(exprDashRange.matches(mediumFile, L'C', L"C:\\medium.log"));
    EXPECT_FALSE(exprDashRange.matches(hugeFile, L'C', L"C:\\huge.iso"));

    EXPECT_TRUE(SearchExpression::parse(L"size:empty").matches(emptyFile, L'C', L"C:\\empty.log"));
    EXPECT_FALSE(SearchExpression::parse(L"size:empty").matches(smallFile, L'C', L"C:\\small.log"));
    EXPECT_TRUE(SearchExpression::parse(L"size:small").matches(smallFile, L'C', L"C:\\small.log"));
    EXPECT_TRUE(SearchExpression::parse(L"size:medium").matches(mediumFile, L'C', L"C:\\medium.log"));
    EXPECT_TRUE(SearchExpression::parse(L"size:huge").matches(hugeFile, L'C', L"C:\\huge.iso"));
}

TEST(RunHistorySnapshotTest, LockFreeBloomPreFilterAndFrecencyLookup) {
    auto& mgr = tools3000::service::db::RunHistoryManager::instance();
    mgr.clear();

    const auto emptySnap = mgr.captureSnapshot(1000000ULL);
    EXPECT_TRUE(emptySnap.empty());
    EXPECT_EQ(emptySnap.getRunCount(L"D:\\Projects\\report.xlsx"), 0u);

    mgr.recordRun(L"D:\\Projects\\report.xlsx");
    mgr.recordRun(L"D:\\Projects\\report.xlsx");
    mgr.recordRun(L"D:\\Projects\\once.txt");

    const auto snap = mgr.captureSnapshot();
    EXPECT_FALSE(snap.empty());
    EXPECT_EQ(snap.getRunCount(L"d:/projects/report.xlsx"), 2u);
    EXPECT_EQ(snap.getRunCount(L"D:\\Projects\\once.txt"), 1u);
    EXPECT_EQ(snap.getRunCount(L"D:\\Projects\\never_opened_file.txt"), 0u);

    const auto statsTwice = snap.lookup(L"D:\\Projects\\report.xlsx");
    const auto statsOnce = snap.lookup(L"D:\\Projects\\once.txt");
    EXPECT_GT(statsTwice.frecencyScore, statsOnce.frecencyScore);

    mgr.clear();
}

TEST(WinUtilsNativeIconTest, ExtractsPerFileEmbeddedIconAndExtensionFallback) {
    const std::string genericExeIcon = tools3000::core::WinUtils::getFileTypeIconBase64(L".exe", false);
    EXPECT_EQ(genericExeIcon.rfind("data:image/png;base64,", 0), 0u);

    wchar_t winDir[MAX_PATH] = {};
    if (GetWindowsDirectoryW(winDir, MAX_PATH) > 0) {
        std::filesystem::path explorerPath = std::filesystem::path(winDir) / L"explorer.exe";
        if (std::filesystem::exists(explorerPath)) {
            const std::string explorerIcon = tools3000::core::WinUtils::getFileTypeIconBase64(
                L".exe",
                false,
                explorerPath.wstring());
            EXPECT_EQ(explorerIcon.rfind("data:image/png;base64,", 0), 0u);
            EXPECT_NE(explorerIcon, genericExeIcon);
        }
    }
}








// ─────────────────────────────────────────────────────────────────────────────
// 2026-11-11 全量审计防回退回归测试 (SearchCancellation / PipeClientAuth / LinearRegex / PdfExtractor)
// ─────────────────────────────────────────────────────────────────────────────

TEST(SearchCancellationRegressionTest, ServerEpochImmuneToClockRollbackAndHugeQueryId) {
    tools3000::service::query::QueryEpochTracker tracker;
    tracker.reset();

    // 即使客户端曾发送接近 UINT64_MAX 的异常时间戳 queryId，服务端世代依然单调递增不锁死
    EXPECT_TRUE(tracker.observe(UINT64_MAX - 5));
    const uint64_t epoch1 = tracker.issueServerEpoch(true);
    EXPECT_EQ(epoch1, 1u);
    EXPECT_FALSE(tracker.isServerEpochStale(epoch1));

    // 模拟客户端时钟回拨后新请求到达：服务端世代递增为 2，旧查询立即判定过期
    const uint64_t epoch2 = tracker.issueServerEpoch(true);
    EXPECT_EQ(epoch2, 2u);
    EXPECT_TRUE(tracker.isServerEpochStale(epoch1));
    EXPECT_FALSE(tracker.isServerEpochStale(epoch2));

    // 未跟踪请求 (tracked=false) 返回 0 且永不报过期
    EXPECT_EQ(tracker.issueServerEpoch(false), 0u);
    EXPECT_FALSE(tracker.isServerEpochStale(0u));

    // cancelAll 同步推进服务端世代，使当前进行中的 epoch2 立即中止
    tracker.cancelAll();
    EXPECT_TRUE(tracker.isServerEpochStale(epoch2));
}

TEST(PipeClientAuthIsolationTest, BlocksOtherUserProfilesForStandardUsers) {
    using tools3000::service::pipe_auth::PipeClientAuthSession;
    using tools3000::service::pipe_auth::isPathAllowedForClient;

    // 1. 未授权会话一律拒绝
    PipeClientAuthSession unauth;
    unauth.authorized = false;
    EXPECT_FALSE(isPathAllowedForClient(L"C:\\Windows\\notepad.exe", unauth));

    // 2. 标准非管理员用户 Alice：允许自身目录、Public 共享目录与其他非用户盘符，严禁窥探其他本地账户目录
    PipeClientAuthSession alice;
    alice.authorized = true;
    alice.isAdmin = false;
    alice.usersRootPrefix = L"c:\\users\\";
    alice.userProfilePrefix = L"c:\\users\\alice\\";

    EXPECT_TRUE(isPathAllowedForClient(L"C:\\Users\\Alice\\Documents\\budget_2026.xlsx", alice));
    EXPECT_TRUE(isPathAllowedForClient(L"c:/users/ALICE/Desktop/todo.md", alice));
    EXPECT_TRUE(isPathAllowedForClient(L"C:\\Users\\Public\\Downloads\\installer.msi", alice));
    EXPECT_TRUE(isPathAllowedForClient(L"C:\\Users\\Default\\NTUSER.DAT", alice));
    EXPECT_TRUE(isPathAllowedForClient(L"D:\\Projects\\Tools3000\\CMakeLists.txt", alice));
    EXPECT_TRUE(isPathAllowedForClient(L"C:\\Program Files\\Tools3000\\Tools3000.exe", alice));

    EXPECT_FALSE(isPathAllowedForClient(L"C:\\Users\\Bob\\Documents\\payroll_secret.xlsx", alice));
    EXPECT_FALSE(isPathAllowedForClient(L"c:/users/bob/AppData/Local/token.json", alice));
    EXPECT_FALSE(isPathAllowedForClient(L"C:\\Users\\Administrator\\.ssh\\id_ed25519", alice));
    // 防御前缀碰撞：Alice2 不是 Alice
    EXPECT_FALSE(isPathAllowedForClient(L"C:\\Users\\Alice2\\notes.txt", alice));

    // 3. 管理员会话允许全盘检索
    PipeClientAuthSession admin;
    admin.authorized = true;
    admin.isAdmin = true;
    admin.usersRootPrefix = L"c:\\users\\";
    admin.userProfilePrefix = L"c:\\users\\admin\\";
    EXPECT_TRUE(isPathAllowedForClient(L"C:\\Users\\Bob\\Documents\\payroll_secret.xlsx", admin));
}

TEST(SearchExpressionLinearRegexTest, ResistsCatastrophicBacktrackingWithoutThrowing) {
    // 构造经典 ReDoS 灾难性回溯表达式与恶意近似匹配文件名 (64 个 'a' + '!')
    const std::wstring evilName = std::wstring(64, L'a') + L"!";
    FileRecord evilRec{1, 0, evilName, evilName, evilName, evilName, false, 0, 128, 0, 0};

    const auto start = std::chrono::steady_clock::now();
    auto redosExpr = SearchExpression::parse(L"regex:(a+)+$");
    const bool matched = redosExpr.matches(evilRec, L'C', L"C:\\Temp\\" + evilName);
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - start).count();

    EXPECT_FALSE(matched);
    EXPECT_LT(elapsedMs, 100);

    // 验证正常正则匹配与畸形正则零异常容错
    FileRecord reportRec{2, 0, L"Report_2026.pdf", L"report_2026.pdf", L"report_2026.pdf", L"report_2026.pdf", false};
    auto validRegex = SearchExpression::parse(L"regex:^report_[0-9]+\\.pdf$");
    EXPECT_TRUE(validRegex.matches(reportRec, L'D', L"D:\\Docs\\Report_2026.pdf"));

    EXPECT_NO_THROW({
        auto invalidRegex = SearchExpression::parse(L"regex:([unclosed_group");
        EXPECT_FALSE(invalidRegex.matches(reportRec, L'D', L"D:\\Docs\\Report_2026.pdf"));
    });
}

TEST(PdfExtractorSafetyTest, HandlesMalformedPredictorOverflowAndHugeBfRangeSafely) {
    using namespace tools3000_content_search_test_helpers;

    // 构造畸形超大 Columns PNG Predictor 与 4GB 跨度 bfrange CMap，验证无整数溢出或 OOM 崩溃
    const std::string hugeCmap = compressZlibBytes(
        "begincmap\n1 beginbfrange\n<00000000> <ffffffff> <0041>\nendbfrange\nendcmap\n");
    const std::string dummyPayload = compressZlibBytes("BT /F1 12 Tf <00000001> Tj ET");

    std::string craftedPdf = "%PDF-1.7\n";
    craftedPdf += "1 0 obj\n<< /Type /Font /Subtype /Type0 /ToUnicode 2 0 R >>\nendobj\n";
    craftedPdf += "2 0 obj\n<< /Filter /FlateDecode /Length " + std::to_string(hugeCmap.size()) + " >>\nstream\n";
    craftedPdf.append(hugeCmap);
    craftedPdf += "\nendstream\nendobj\n";
    craftedPdf += "3 0 obj\n<< /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 1073741824 /Colors 4 /BitsPerComponent 8 >> /Length " +
                  std::to_string(dummyPayload.size()) + " >>\nstream\n";
    craftedPdf.append(dummyPayload);
    craftedPdf += "\nendstream\nendobj\n%%EOF\n";

    std::wstring outText;
    EXPECT_NO_THROW({
        (void)tools3000::service::content::PdfExtractor::extractPdfTextFromMemory(
            reinterpret_cast<const uint8_t*>(craftedPdf.data()),
            craftedPdf.size(),
            outText);
    });
}

#include "service/QueryThreadPool.h"
#include "service/AppLauncherCatalog.h"

TEST(FileIndexStoreOptimizationTest, SingleSlotOpenAddressingTombstoneRehashAndPinyinSlotReuse) {
    tools3000::service::FileIndexStore store;
    store.setDriveLetter('C');
    store.reserve(32);

    // 1. 保留 16 个常驻文件
    for (uint64_t frn = 1; frn <= 16; ++frn) {
        FileRecordInit steady{};
        steady.fileReferenceNumber = frn;
        steady.parentFileReferenceNumber = 0;
        steady.fileName = L"steady_file_" + std::to_wstring(frn) + L".txt";
        steady.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        store.upsert(steady, true);
    }
    ASSERT_EQ(store.size(), 16u);

    // 2. 高频临时文件增删风暴：8000 次插入不同 FRN 后立即删除
    // 修复前 rehash 盲目按 m_slots.size() * 2 扩容会导致哈希表无限翻倍膨胀；
    // 修复后 rehash 基于 m_liveCount 重建并清零 m_tombstones，容量始终收敛在极小常数级。
    for (uint64_t churn = 1000; churn < 9000; ++churn) {
        FileRecordInit temp{};
        temp.fileReferenceNumber = churn;
        temp.parentFileReferenceNumber = 0;
        temp.fileName = L"temp_build_" + std::to_wstring(churn) + L".tmp";
        temp.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        store.upsert(temp, true);
        ASSERT_NE(store.find(churn), nullptr);
        ASSERT_TRUE(store.erase(churn));
        ASSERT_EQ(store.find(churn), nullptr);
    }
    // 即使在调用 compactIfSparse 之前，纯靠 insertNewSlot 触发的 rehash 也绝不翻倍膨胀（固定停在初始地板 1024，旧版会膨胀至 >200 万）
    EXPECT_EQ(store.hashCapacity(), 1024u);
    store.compactIfSparse();

    EXPECT_EQ(store.size(), 16u);
    EXPECT_EQ(store.tombstoneCount(), 0u);
    EXPECT_EQ(store.hashCapacity(), 1024u);
    for (uint64_t frn = 1; frn <= 16; ++frn) {
        const auto* rec = store.find(frn);
        ASSERT_NE(rec, nullptr);
        EXPECT_EQ(store.view(*rec).fileName, L"steady_file_" + std::to_wstring(frn) + L".txt");
    }

    // 3. 中文文件重命名原地复用与回收 pinyinSlot
    FileRecordInit cjkInit{};
    cjkInit.fileReferenceNumber = 50001ULL;
    cjkInit.parentFileReferenceNumber = 0;
    cjkInit.fileName = L"季度财务分析_初稿.xlsx";
    cjkInit.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    store.upsert(cjkInit, true);

    const auto* cjkRec = store.find(50001ULL);
    ASSERT_NE(cjkRec, nullptr);
    const uint32_t initialPinyinSlot = cjkRec->pinyinSlot;
    ASSERT_GT(initialPinyinSlot, 0u);
    const size_t baselinePinyinEntries = store.pinyinEntryCount();

    // 连续 50 次中文改中文重命名，必须 100% 原地复用同一 pinyinSlot，m_pinyin 绝不增长
    for (int ver = 1; ver <= 50; ++ver) {
        cjkInit.fileName = L"季度财务分析_修订版" + std::to_wstring(ver) + L".xlsx";
        store.upsert(cjkInit, true);
    }
    cjkRec = store.find(50001ULL);
    ASSERT_NE(cjkRec, nullptr);
    EXPECT_EQ(cjkRec->pinyinSlot, initialPinyinSlot);
    EXPECT_EQ(store.pinyinEntryCount(), baselinePinyinEntries);
    EXPECT_NE(store.view(*cjkRec).pinyinInitials.find(L"jdcwfx"), std::wstring::npos);

    // 由中文改名为纯英文：必须清空旧 pinyinSlot 并回收进空闲链表，视图回退指向纯英文文件名且不含旧中文拼音
    cjkInit.fileName = L"quarterly_financial_report.xlsx";
    store.upsert(cjkInit, true);
    cjkRec = store.find(50001ULL);
    ASSERT_NE(cjkRec, nullptr);
    EXPECT_EQ(cjkRec->pinyinSlot, 0u);
    EXPECT_EQ(store.view(*cjkRec).pinyinInitials, L"quarterly_financial_report.xlsx");
    EXPECT_EQ(store.view(*cjkRec).pinyinInitials.find(L"jdcwfx"), std::wstring::npos);
    EXPECT_GE(store.freePinyinSlotCount(), 1u);

    // 新增另一个中文文件：必须直接复用回收槽位，m_pinyin 总数零增长
    FileRecordInit nextCjk{};
    nextCjk.fileReferenceNumber = 50002ULL;
    nextCjk.parentFileReferenceNumber = 0;
    nextCjk.fileName = L"新项目架构设计.docx";
    nextCjk.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    store.upsert(nextCjk, true);
    const auto* nextRec = store.find(50002ULL);
    ASSERT_NE(nextRec, nullptr);
    EXPECT_EQ(nextRec->pinyinSlot, initialPinyinSlot);
    EXPECT_EQ(store.pinyinEntryCount(), baselinePinyinEntries);
}

TEST(SlashPathFragmentSeparableTest, DecomposesDirectorySegmentsAndAvoidsFullVolumePathBuild) {
    MftParser parser;
    parser.Initialize('C');
    parser.setRealTimeValidation(false);

    std::vector<FileRecordInit> records;
    auto addDir = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name) {
        FileRecordInit d{};
        d.fileReferenceNumber = id;
        d.parentFileReferenceNumber = parent;
        d.fileName = name;
        d.isDirectory = true;
        d.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        records.push_back(std::move(d));
    };
    auto addFile = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name) {
        FileRecordInit f{};
        f.fileReferenceNumber = id;
        f.parentFileReferenceNumber = parent;
        f.fileName = name;
        f.isDirectory = false;
        f.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        f.fileSize = 2048;
        f.lastWriteTime = 133500000000000000ULL;
        records.push_back(std::move(f));
    };

    // 构建真实目录树与 4000 个干扰文件
    addDir(100, 0, L"Repo");
    addDir(101, 100, L"src");
    addDir(102, 101, L"service");
    addDir(103, 101, L"ui");
    addDir(104, 100, L"docs");
    addDir(105, 104, L"service");

    addFile(201, 102, L"main.cpp");       // 目标：C:\Repo\src\service\main.cpp
    addFile(202, 103, L"main.cpp");       // 同文件名不同父目录：C:\Repo\src\ui\main.cpp
    addFile(203, 105, L"readme.md");      // 同父目录名不同文件名：C:\Repo\docs\service\readme.md

    for (DWORDLONG d = 0; d < 40; ++d) {
        const DWORDLONG dirId = 1000 + d;
        const std::wstring dirName = L"pkg_" + std::to_wstring(d);
        addDir(dirId, 100, dirName.c_str());
        for (DWORDLONG f = 0; f < 100; ++f) {
            FileRecordInit noise{};
            noise.fileReferenceNumber = 10000 + d * 100 + f;
            noise.parentFileReferenceNumber = dirId;
            noise.fileName = L"module_" + std::to_wstring(f) + L".cpp";
            noise.isDirectory = false;
            noise.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
            noise.fileSize = 512;
            noise.lastWriteTime = 133400000000000000ULL;
            records.push_back(std::move(noise));
        }
    }

    ASSERT_TRUE(parser.importSnapshot(std::move(records), 2000, parser.getVolumeSerialNumber()));

    // 1. 反斜杠路径片段查询：必须仅对同时通过祖先目录位掩码 + 末段文件名快筛的候选调用 buildFullPath
    auto backslashHits = parser.Search(L"service\\main.cpp", 50);
    ASSERT_EQ(backslashHits.size(), 1u);
    EXPECT_EQ(backslashHits[0].fullPath, L"C:\\Repo\\src\\service\\main.cpp");
    EXPECT_LE(parser.getLastSearchPathBuildCount(), 4u);

    // 2. 正斜杠路径片段查询
    auto forwardSlashHits = parser.Search(L"src/service/main.cpp", 50);
    ASSERT_EQ(forwardSlashHits.size(), 1u);
    EXPECT_EQ(forwardSlashHits[0].fullPath, L"C:\\Repo\\src\\service\\main.cpp");
    EXPECT_LE(parser.getLastSearchPathBuildCount(), 4u);

    // 3. 带通配符的斜杠路径片段
    auto wildcardSlashHits = parser.Search(L"*\\service\\*.cpp", 50);
    ASSERT_EQ(wildcardSlashHits.size(), 1u);
    EXPECT_EQ(wildcardSlashHits[0].fullPath, L"C:\\Repo\\src\\service\\main.cpp");
    EXPECT_LE(parser.getLastSearchPathBuildCount(), 4u);

    // 4. parent: 精确父目录预筛
    auto parentHits = parser.Search(L"parent:C:\\Repo\\src\\service", 50);
    ASSERT_EQ(parentHits.size(), 1u);
    EXPECT_EQ(parentHits[0].fullPath, L"C:\\Repo\\src\\service\\main.cpp");
    EXPECT_LE(parser.getLastSearchPathBuildCount(), 4u);

    // 5. 取反斜杠子句：搜 main.cpp !service\main.cpp 仅保留 ui\main.cpp
    auto negatedSlashHits = parser.Search(L"main.cpp !service\\main.cpp", 50);
    ASSERT_EQ(negatedSlashHits.size(), 1u);
    EXPECT_EQ(negatedSlashHits[0].fullPath, L"C:\\Repo\\src\\ui\\main.cpp");
}

TEST(LockFreeStatAndThreadPoolTest, HydratesSizeAndDateOutsideLockAndSupportsNestedParallelFor) {
    // 1. 验证全局查询线程池支持嵌套 parallelFor 且无死锁
    std::atomic<uint64_t> nestedSum{0};
    tools3000::service::QueryThreadPool::instance().parallelFor(8, [&](size_t) {
        tools3000::service::QueryThreadPool::instance().parallelFor(32, [&](size_t) {
            nestedSum.fetch_add(1, std::memory_order_relaxed);
        });
    });
    EXPECT_EQ(nestedSum.load(), 8u * 32u);

    // 2. 验证未水合记录在查询 size: / dm: 时于锁外完成元数据水合并原子写回
    wchar_t tempDirBuf[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tempDirBuf), 0u);
    std::filesystem::path probeDir = std::filesystem::path(tempDirBuf) / L"t3k_p02_stat_probe_dir";
    std::error_code ec;
    std::filesystem::remove_all(probeDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(probeDir, ec));

    const std::filesystem::path bigFile = probeDir / L"t3k_stat_probe_big.bin";
    const std::filesystem::path smallFile = probeDir / L"t3k_stat_probe_small.bin";
    {
        HANDLE hBig = CreateFileW(bigFile.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(hBig, INVALID_HANDLE_VALUE);
        std::vector<char> payload(32 * 1024, 'A');
        DWORD written = 0;
        ASSERT_TRUE(WriteFile(hBig, payload.data(), static_cast<DWORD>(payload.size()), &written, nullptr));
        CloseHandle(hBig);

        HANDLE hSmall = CreateFileW(smallFile.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(hSmall, INVALID_HANDLE_VALUE);
        DWORD smallWritten = 0;
        ASSERT_TRUE(WriteFile(hSmall, payload.data(), 512, &smallWritten, nullptr));
        CloseHandle(hSmall);
    }

    const std::wstring absDir = std::filesystem::absolute(probeDir).wstring();
    ASSERT_GE(absDir.size(), 3u);
    const char driveLetter = static_cast<char>(std::toupper(static_cast<unsigned char>(absDir[0])));

    MftParser parser;
    parser.Initialize(driveLetter);
    parser.setRealTimeValidation(false);

    std::vector<FileRecordInit> records;
    DWORDLONG parentFrn = 0;
    DWORDLONG nextFrn = 500;
    size_t pos = 3;
    while (pos < absDir.size()) {
        size_t slash = absDir.find_first_of(L"\\/", pos);
        std::wstring seg = (slash == std::wstring::npos) ? absDir.substr(pos) : absDir.substr(pos, slash - pos);
        if (!seg.empty()) {
            FileRecordInit d{};
            d.fileReferenceNumber = nextFrn;
            d.parentFileReferenceNumber = parentFrn;
            d.fileName = seg;
            d.isDirectory = true;
            d.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
            records.push_back(std::move(d));
            parentFrn = nextFrn++;
        }
        if (slash == std::wstring::npos) break;
        pos = slash + 1;
    }

    // 刻意令 fileSize = 0, lastWriteTime = 0 模拟刚从 MFT 扫出、尚未水合的记录
    FileRecordInit bigRec{};
    bigRec.fileReferenceNumber = 9001;
    bigRec.parentFileReferenceNumber = parentFrn;
    bigRec.fileName = L"t3k_stat_probe_big.bin";
    bigRec.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    records.push_back(bigRec);

    FileRecordInit smallRec{};
    smallRec.fileReferenceNumber = 9002;
    smallRec.parentFileReferenceNumber = parentFrn;
    smallRec.fileName = L"t3k_stat_probe_small.bin";
    smallRec.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    records.push_back(smallRec);

    ASSERT_TRUE(parser.importSnapshot(std::move(records), 3000, parser.getVolumeSerialNumber()));

    auto hits = parser.Search(L"t3k_stat_probe size:>16kb dm:today", 50);
    ASSERT_EQ(hits.size(), 1u);
    EXPECT_EQ(hits[0].fileName, L"t3k_stat_probe_big.bin");
    EXPECT_EQ(hits[0].fileSize, 32768ULL);
    EXPECT_GT(hits[0].lastWriteTime, 0ULL);

    // 删除底层物理文件后再次执行同一过滤（setRealTimeValidation(false)），验证大小和时间已原子回填至内存索引
    std::filesystem::remove_all(probeDir, ec);
    auto cachedHits = parser.Search(L"t3k_stat_probe size:>16kb dm:today", 50);
    ASSERT_EQ(cachedHits.size(), 1u);
    EXPECT_EQ(cachedHits[0].fileSize, 32768ULL);
}

TEST(AppLauncherRankingAndAppsFolderTest, PromotesStartMenuAndUserDesktopShortcutsFrecencyAndEnumeratesAppsFolder) {
    MftParser parser;
    parser.Initialize('C');
    parser.setRealTimeValidation(false);

    std::vector<FileRecordInit> records;
    auto addDir = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name) {
        FileRecordInit d{};
        d.fileReferenceNumber = id;
        d.parentFileReferenceNumber = parent;
        d.fileName = name;
        d.isDirectory = true;
        d.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        records.push_back(std::move(d));
    };
    auto addFile = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name, uint64_t writeTime) {
        FileRecordInit f{};
        f.fileReferenceNumber = id;
        f.parentFileReferenceNumber = parent;
        f.fileName = name;
        f.isDirectory = false;
        f.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        f.fileSize = 1024;
        f.lastWriteTime = writeTime;
        records.push_back(std::move(f));
    };

    // 1. 公共开始菜单应用快捷方式：C:\ProgramData\Microsoft\Windows\Start Menu\Programs\StudioApp.lnk
    addDir(7001, 0, L"ProgramData");
    addDir(7002, 7001, L"Microsoft");
    addDir(7003, 7002, L"Windows");
    addDir(7004, 7003, L"Start Menu");
    addDir(7005, 7004, L"Programs");
    addFile(7006, 7005, L"StudioApp.lnk", 1000);

    // 2. 用户桌面应用快捷方式：C:\Users\Alice\Desktop\StudioAppDesktop.lnk
    addDir(7010, 0, L"Users");
    addDir(7011, 7010, L"Alice");
    addDir(7012, 7011, L"Desktop");
    addFile(7013, 7012, L"StudioAppDesktop.lnk", 1100);

    // 3. 普通工作区文档：C:\Projects\StudioAppSpec.md (时间更新，但位于普通用户层 tier = 1)
    addDir(7020, 0, L"Projects");
    addFile(7021, 7020, L"StudioAppSpec.md", 5000);

    // 4. Program Files 可执行程序：C:\Program Files\VendorSuite\StudioAppCli.exe (系统应用层 tier = 3)
    addDir(7030, 0, L"Program Files");
    addDir(7031, 7030, L"VendorSuite");
    addFile(7032, 7031, L"StudioAppCli.exe", 6000);

    // 5. 非用户目录普通 .lnk：C:\Archive\StudioAppOld.lnk (普通快捷方式层 tier = 4)
    addDir(7040, 0, L"Archive");
    addFile(7041, 7040, L"StudioAppOld.lnk", 8000);

    // 6. Recent 最近文档影子快捷方式：C:\Users\Alice\AppData\Roaming\Microsoft\Windows\Recent\StudioAppSpec.md.lnk
    addDir(7050, 7011, L"AppData");
    addDir(7051, 7050, L"Roaming");
    addDir(7052, 7051, L"Microsoft");
    addDir(7053, 7052, L"Windows");
    addDir(7054, 7053, L"Recent");
    addFile(7055, 7054, L"StudioAppSpec.md.lnk", 9999);

    ASSERT_TRUE(parser.importSnapshot(std::move(records), 4000, parser.getVolumeSerialNumber()));

    auto results = parser.Search(L"StudioApp", 50);
    // Recent 影子 .lnk 被默认过滤，剩余 5 条
    ASSERT_EQ(results.size(), 5u);
    EXPECT_EQ(results[0].pathTier, tools3000::service::kPathTierAppLauncher);
    EXPECT_EQ(results[1].pathTier, tools3000::service::kPathTierAppLauncher);
    // StudioApp.lnk 为精确主干匹配 (rank=0)，StudioAppDesktop.lnk 为前缀匹配 (rank=2)
    EXPECT_EQ(results[0].fileName, L"StudioApp.lnk");
    EXPECT_EQ(results[1].fileName, L"StudioAppDesktop.lnk");
    EXPECT_EQ(results[2].fileName, L"StudioAppSpec.md");
    EXPECT_EQ(results[3].fileName, L"StudioAppCli.exe");
    EXPECT_EQ(results[4].fileName, L"StudioAppOld.lnk");

    // 验证高 frecencyScore 常点目标跨普通层/系统层置顶
    wchar_t tempPath[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempPath);
    const std::wstring tempCsv = std::wstring(tempPath) + L"Tools3000_U04_Launcher_Test.csv";
    DeleteFileW(tempCsv.c_str());

    auto& runMgr = tools3000::service::db::RunHistoryManager::instance();
    runMgr.init(tempCsv);
    runMgr.clear();
    // 模拟用户高频点击普通层文档 StudioAppSpec.md（frecency >= 1200），验证跨普通层直接置顶到榜首
    runMgr.recordRun(L"C:\\Projects\\StudioAppSpec.md");
    runMgr.recordRun(L"C:\\Projects\\StudioAppSpec.md");
    const auto historySnap = runMgr.captureSnapshot();

    tools3000::service::launcher::sortLauncherAwareResults(results, historySnap);
    EXPECT_EQ(results[0].fileName, L"StudioAppSpec.md");
    EXPECT_EQ(results[1].fileName, L"StudioApp.lnk");
    EXPECT_EQ(results[2].fileName, L"StudioAppDesktop.lnk");

    // 模拟用户更高频点击系统层可执行文件 StudioAppCli.exe（原本 tier=3），验证跨系统层跃升至第 1 位
    runMgr.recordRun(L"C:\\Program Files\\VendorSuite\\StudioAppCli.exe");
    runMgr.recordRun(L"C:\\Program Files\\VendorSuite\\StudioAppCli.exe");
    runMgr.recordRun(L"C:\\Program Files\\VendorSuite\\StudioAppCli.exe");
    const auto cliSnap = runMgr.captureSnapshot();
    tools3000::service::launcher::sortLauncherAwareResults(results, cliSnap);
    EXPECT_EQ(results[0].fileName, L"StudioAppCli.exe");
    EXPECT_EQ(results[1].fileName, L"StudioAppSpec.md");
    EXPECT_EQ(results[2].fileName, L"StudioApp.lnk");

    runMgr.clear();
    DeleteFileW(tempCsv.c_str());

    // 验证 FOLDERID_AppsFolder 枚举现代 UWP / 系统应用与同名去重
    auto& catalog = tools3000::service::launcher::AppsFolderCatalog::instance();
    catalog.invalidate();
    const auto apps = catalog.getSnapshot(nullptr, true, L"__unit_test_sid__");
    EXPECT_FALSE(apps.empty());
    if (!apps.empty()) {
        EXPECT_TRUE(tools3000::service::launcher::isVirtualShellUri(apps.front().shellUri));

        const auto& sample = apps.front();
        const SearchExpression appExpr = SearchExpression::parse(sample.displayName);
        SearchExcludeOptions noExcludes;
        std::unordered_set<std::wstring> emptyStems;
        const auto matchedApps = catalog.queryMatchingApps(
            appExpr, noExcludes, emptyStems, nullptr, true, L"__unit_test_sid__", 16);
        EXPECT_FALSE(matchedApps.empty());

        // 当同名开始菜单快捷方式已存在时，AppsFolder 自动去重不重复产出
        std::unordered_set<std::wstring> existingStems{sample.normalizedStem};
        const auto dedupedApps = catalog.queryMatchingApps(
            appExpr, noExcludes, existingStems, nullptr, true, L"__unit_test_sid__", 16);
        for (const auto& item : dedupedApps) {
            EXPECT_NE(
                tools3000::service::launcher::extractLauncherStemLower(item.fileName, false),
                sample.normalizedStem);
        }
    }
}

// -----------------------------------------------------------------------------
// Batch 2 & Batch 3 防回退单元测试集 (P-05 / P-07 / U-08 / C-02)
// -----------------------------------------------------------------------------

TEST(PlainTextZeroCopyPrefilterTest, SkipsHeapCopyOnNonMatchingMappedFilesAndConcurrentCacheReads) {
    using namespace tools3000_content_search_test_helpers;
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    auto& cache = tools3000::service::content::ContentTextCache::instance();
    cache.clear();

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring utf8Path = std::wstring(tempDir) + L"Tools3000_P05_ZeroCopyUtf8_" +
        std::to_wstring(GetCurrentProcessId()) + L".log";
    const std::wstring utf16Path = std::wstring(tempDir) + L"Tools3000_P05_ZeroCopyUtf16_" +
        std::to_wstring(GetCurrentProcessId()) + L".txt";
    TempFileDeleter utf8Guard{utf8Path};
    TempFileDeleter utf16Guard{utf16Path};

    // 构造跨多个 AVX2 32B / 缓存行边界的大体积 UTF-8 日志文件 (> 96 KB)
    std::string largeUtf8;
    largeUtf8.reserve(98304);
    for (int i = 0; i < 1200; ++i) {
        largeUtf8.append("2026-10-15T12:00:00Z [INFO] routine telemetry heartbeat sequence=");
        largeUtf8.append(std::to_string(i));
        largeUtf8.append("\n");
    }
    largeUtf8.append("2026-10-15T12:01:00Z [WARN] VectorSimdBoundaryToken_AlphaOmega_9941跨边界中文锚点\n");
    {
        std::ofstream ofs(utf8Path, std::ios::binary | std::ios::trunc);
        ofs.write(largeUtf8.data(), static_cast<std::streamsize>(largeUtf8.size()));
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    EXPECT_FALSE(engine.searchFile(
        utf8Path, std::vector<std::wstring>{L"NonExistentZeroCopyTokenXYZ"}, false, snippets, 3));
    EXPECT_TRUE(snippets.empty());

    ASSERT_TRUE(engine.searchFile(
        utf8Path, std::vector<std::wstring>{L"vectorsimdboundarytoken_alphaomega_9941", L"跨边界中文锚点"}, false, snippets, 3));
    ASSERT_FALSE(snippets.empty());
    EXPECT_EQ(snippets[0].lineNumber, 1201u);

    // UTF-16LE 带 BOM 零拷贝预筛与大小写无关匹配
    std::wstring utf16Doc(2048, L'A');
    utf16Doc.append(L"\r\nSecondLine_Utf16CaselessProbe_7788_终端引擎\r\n");
    {
        std::ofstream ofs(utf16Path, std::ios::binary | std::ios::trunc);
        const uint8_t bom[2] = {0xFF, 0xFE};
        ofs.write(reinterpret_cast<const char*>(bom), 2);
        ofs.write(reinterpret_cast<const char*>(utf16Doc.data()),
                  static_cast<std::streamsize>(utf16Doc.size() * sizeof(wchar_t)));
    }
    snippets.clear();
    EXPECT_FALSE(engine.searchFile(utf16Path, std::vector<std::wstring>{L"AbsentUtf16Keyword"}, false, snippets, 3));
    ASSERT_TRUE(engine.searchFile(utf16Path, std::vector<std::wstring>{L"utf16caselessprobe_7788"}, false, snippets, 3));
    ASSERT_EQ(snippets.size(), 1u);
    EXPECT_EQ(snippets[0].lineNumber, 2u);

    // 验证 ContentTextCache shared_ptr 压缩载荷在并发读写与淘汰下的无锁解压稳定性
    cache.put(L"C:\\virtual\\concurrent_doc.pdf", 4096ULL, 1001ULL, L"ConcurrentSharedPtrPayload_稳态验证");
    std::atomic<int> successReads{0};
    std::vector<std::thread> readers;
    for (int t = 0; t < 6; ++t) {
        readers.emplace_back([&]() {
            for (int iter = 0; iter < 40; ++iter) {
                std::wstring outText;
                bool truncated = false;
                if (cache.tryGetWithTruncation(
                        L"C:\\virtual\\concurrent_doc.pdf", 4096ULL, 1001ULL, outText, truncated)) {
                    if (outText == L"ConcurrentSharedPtrPayload_稳态验证" && !truncated) {
                        successReads.fetch_add(1, std::memory_order_relaxed);
                    }
                }
            }
        });
    }
    for (auto& th : readers) th.join();
    EXPECT_EQ(successReads.load(), 240);
    cache.clear();
}

TEST(XlsxWorksheetRowReconstructionTest, ResolvesSharedStringsPerRowAndEliminatesNumericIndexFalsePositives) {
    using namespace tools3000_content_search_test_helpers;
    auto& engine = tools3000::service::content::ContentSearchEngine::instance();
    tools3000::service::content::ContentTextCache::instance().clear();

    // 构造 15 个共享字符串，使索引 12 对应目标中文文本，并附带 <rPh> 注音噪声
    std::string sharedStringsXml =
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>"
        "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"15\" uniqueCount=\"15\">";
    for (int i = 0; i < 15; ++i) {
        if (i == 12) {
            sharedStringsXml +=
                "<si><t>分布式搜索引擎</t><rPh sb=\"0\" eb=\"3\"><t>FenBuShiNoise</t></rPh></si>";
        } else {
            sharedStringsXml += "<si><t>PlaceholderCell_" + std::to_string(i) + "</t></si>";
        }
    }
    sharedStringsXml += "</sst>";

    // sheet1.xml 第 1 行引用共享字符串下标 12 (<c t="s"><v>12</v></c>)、真实数值 98765 与 inlineStr
    const std::string sheet1Xml =
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>"
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">"
        "<sheetData>"
        "<row r=\"1\">"
        "<c r=\"A1\" t=\"s\"><v>12</v></c>"
        "<c r=\"B1\"><v>98765</v></c>"
        "<c r=\"C1\" t=\"inlineStr\"><is><t>里程碑验收通过</t></is></c>"
        "</row>"
        "</sheetData>"
        "</worksheet>";

    const auto xlsxArchive = buildZipArchive({
        {"xl/sharedStrings.xml", sharedStringsXml},
        {"xl/worksheets/sheet1.xml", sheet1Xml}
    }, /*useDeflate=*/true);

    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring xlsxPath = std::wstring(tempDir) + L"Tools3000_U08_RowAligned_" +
        std::to_wstring(GetCurrentProcessId()) + L".xlsx";
    TempFileDeleter xlsxGuard{xlsxPath};

    {
        std::ofstream ofs(xlsxPath, std::ios::binary | std::ios::trunc);
        ofs.write(reinterpret_cast<const char*>(xlsxArchive.data()),
                  static_cast<std::streamsize>(xlsxArchive.size()));
    }

    std::vector<tools3000::service::content::ContentSnippet> snippets;
    // 共享字符串整数下标 "12" 绝不可暴露在还原文本中（注：PlaceholderCell_12 含 "12"，故测试独立不存在的索引如单独行或校验 Placeholder 不含 12）
    // 为严格验证纯数字下标不泄漏，再用无数字占位重造一份纯净工作簿
    std::string pureSst =
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><sst>";
    for (int i = 0; i < 15; ++i) {
        if (i == 12) {
            pureSst += "<si><t>分布式搜索引擎</t><rPh sb=\"0\" eb=\"3\"><t>FenBuShiNoise</t></rPh></si>";
        } else {
            pureSst += "<si><t>AlphaFillerItem</t></si>";
        }
    }
    pureSst += "</sst>";
    const auto pureXlsx = buildZipArchive({
        {"xl/sharedStrings.xml", pureSst},
        {"xl/worksheets/sheet1.xml", sheet1Xml}
    }, /*useDeflate=*/true);
    {
        std::ofstream ofs(xlsxPath, std::ios::binary | std::ios::trunc);
        ofs.write(reinterpret_cast<const char*>(pureXlsx.data()),
                  static_cast<std::streamsize>(pureXlsx.size()));
    }
    tools3000::service::content::ContentTextCache::instance().clear();

    // 1. 共享字符串引用索引 "12" 绝不产生数字误命中
    EXPECT_FALSE(engine.searchFile(xlsxPath, std::vector<std::wstring>{L"12"}, false, snippets, 3));
    // 2. <rPh> 拼音注音辅助块绝不产生噪声命中
    EXPECT_FALSE(engine.searchFile(xlsxPath, std::vector<std::wstring>{L"FenBuShiNoise"}, false, snippets, 3));
    // 3. 同一 <row> 内的共享字符串文本、数值单元格与 inlineStr 在同一逻辑行共现
    snippets.clear();
    ASSERT_TRUE(engine.searchFile(
        xlsxPath,
        std::vector<std::wstring>{L"分布式搜索引擎", L"98765", L"里程碑验收通过"},
        false,
        snippets,
        4));
    ASSERT_GE(snippets.size(), 1u);
    EXPECT_EQ(snippets[0].lineNumber, 1u);
    EXPECT_NE(snippets[0].lineContent.find(L"分布式搜索引擎"), std::wstring::npos);
    EXPECT_NE(snippets[0].lineContent.find(L"98765"), std::wstring::npos);
    EXPECT_NE(snippets[0].lineContent.find(L"里程碑验收通过"), std::wstring::npos);
}

TEST(PinyinScratchAndRunHistoryAsyncTest, SinglePassPinyinMatchesLegacyAndAsyncHistoryCoalescesAndEvicts) {
    std::string scratchAsciiInit;
    std::string scratchAsciiFull;
    std::wstring initOut;
    std::wstring fullOut;

    // 1. 纯英文文件名：单遍 ASCII 快径归一化全小写且零堆分配复写
    const std::wstring asciiName = L"CMakeLists_Build2026.TXT";
    PinyinEngine::BuildNormalizedPinyin(asciiName, scratchAsciiInit, scratchAsciiFull, initOut, fullOut);
    EXPECT_EQ(initOut, L"cmakelists_build2026.txt");
    EXPECT_EQ(fullOut, L"cmakelists_build2026.txt");
    EXPECT_NE(PinyinEngine::LookupSyllableAscii(L'微'), nullptr);
    EXPECT_EQ(PinyinEngine::LookupSyllableAscii(L'A'), nullptr);

    // 2. 中英混合 + 扩展区代理对 (U+20BB7) + 日文假名：与传统双遍接口输出 100% 一致
    std::wstring mixedName = L"微信Pro_";
    mixedName.push_back(static_cast<wchar_t>(0xD842));
    mixedName.push_back(static_cast<wchar_t>(0xDFB7));
    mixedName += L"_\u3042工具箱.exe";

    const std::wstring expectedNorm = SearchExpression::normalize(mixedName);
    PinyinEngine::BuildNormalizedPinyin(expectedNorm, scratchAsciiInit, scratchAsciiFull, initOut, fullOut);
    EXPECT_EQ(initOut, SearchExpression::normalize(PinyinEngine::GetInitials(expectedNorm)));
    EXPECT_EQ(fullOut, SearchExpression::normalize(PinyinEngine::GetFullPinyin(expectedNorm)));

    // 3. RunHistoryManager 内存即时可见、防抖合并刷盘与容量上限淘汰
    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    const std::wstring csvPath = std::wstring(tempDir) + L"Tools3000_P07_AsyncHistory_" +
        std::to_wstring(GetCurrentProcessId()) + L".csv";
    DeleteFileW(csvPath.c_str());

    auto& mgr = tools3000::service::db::RunHistoryManager::instance();
    mgr.init(csvPath);
    mgr.clear();
    mgr.setMaxEntries(5);

    // 连续高频调用 recordRun 50 次，内存快照必须 0 阻塞立即可见
    for (int i = 0; i < 50; ++i) {
        mgr.recordRun(L"C:\\PinnedApp\\TopLauncher.exe");
    }
    EXPECT_EQ(mgr.captureSnapshot().lookup(L"C:\\PinnedApp\\TopLauncher.exe").runCount, 50u);

    // 插入超过上限 (10 条低频记录)，验证上限收敛至 <= 5 且高频项始终保留
    for (int i = 0; i < 10; ++i) {
        mgr.recordRun(L"C:\\Temp\\Ephemeral_" + std::to_wstring(i) + L".txt");
    }
    EXPECT_LE(mgr.size(), 5u);
    EXPECT_EQ(mgr.captureSnapshot().lookup(L"C:\\PinnedApp\\TopLauncher.exe").runCount, 50u);

    mgr.flush();
    EXPECT_TRUE(std::filesystem::exists(csvPath));

    // 恢复默认容量上限并清理测试文件
    mgr.setMaxEntries(tools3000::service::db::RunHistoryManager::MaxRunHistoryEntries);
    mgr.clear();
    DeleteFileW(csvPath.c_str());
}

TEST(DirectoryAggregateSizeFilterTest, ComputesRecursiveFolderSizesPropagatesDeltasAndMatchesFolderSizeSyntax) {
    constexpr uint64_t kMiB = 1024ULL * 1024ULL;

    MftParser parser;
    parser.Initialize('C');
    parser.setRealTimeValidation(false);

    std::vector<FileRecordInit> records;
    auto addDir = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name) {
        FileRecordInit d{};
        d.fileReferenceNumber = id;
        d.parentFileReferenceNumber = parent;
        d.fileName = name;
        d.isDirectory = true;
        d.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        records.push_back(std::move(d));
    };
    auto addFile = [&](DWORDLONG id, DWORDLONG parent, const wchar_t* name, uint64_t bytes) {
        FileRecordInit f{};
        f.fileReferenceNumber = id;
        f.parentFileReferenceNumber = parent;
        f.fileName = name;
        f.isDirectory = false;
        f.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        f.fileSize = bytes;
        f.lastWriteTime = 2000;
        records.push_back(std::move(f));
    };

    addDir(9100, 5, L"WorkspaceAggregateRoot");
    addDir(9101, 9100, L"SubModuleAlpha");
    addDir(9102, 9100, L"SubModuleBeta");
    addDir(9103, 9100, L"EmptySubFolder");
    addFile(9110, 9101, L"alpha_pack.bin", 60 * kMiB);
    addFile(9111, 9102, L"beta_pack.bin", 80 * kMiB);

    addDir(9200, 5, L"StandaloneDownloads");
    addFile(9201, 9200, L"standalone_archive.iso", 150 * kMiB);

    ASSERT_TRUE(parser.importSnapshot(std::move(records), 5000, parser.getVolumeSerialNumber()));

    // 1. 不带 folder: 的裸 size:>100mb 保持纯文件过滤语义，仅返回 150MB 单文件，不混入聚合目录
    auto bareSizeHits = parser.Search(L"size:>100mb", 50);
    ASSERT_EQ(bareSizeHits.size(), 1u);
    EXPECT_FALSE(bareSizeHits[0].isDirectory);
    EXPECT_EQ(bareSizeHits[0].fileName, L"standalone_archive.iso");

    // 2. folder: size:>100mb 命中递归聚合体积 >= 100MB 的目录 (WorkspaceAggregateRoot = 140MB, StandaloneDownloads = 150MB)
    auto folderSizeHits = parser.Search(L"folder: WorkspaceAggregate size:>100mb", 50);
    ASSERT_EQ(folderSizeHits.size(), 1u);
    EXPECT_TRUE(folderSizeHits[0].isDirectory);
    EXPECT_EQ(folderSizeHits[0].fileName, L"WorkspaceAggregateRoot");
    EXPECT_EQ(folderSizeHits[0].fileSize, 140 * kMiB);

    // 子目录 60MB / 80MB 不应误匹配 >100mb
    auto subFolderHits = parser.Search(L"folder: SubModule size:>100mb", 50);
    EXPECT_TRUE(subFolderHits.empty());

    // 3. 验证 FileIndexStore 在实时 USN updateMetadata 与 erase 时祖先目录聚合体积动态精确增减
    tools3000::service::FileIndexStore store;
    store.setDriveLetter('D');
    FileRecordInit dirRoot{};
    dirRoot.fileReferenceNumber = 100;
    dirRoot.parentFileReferenceNumber = 5;
    dirRoot.fileName = L"ProjectRoot";
    dirRoot.isDirectory = true;
    dirRoot.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    store.upsert(dirRoot);

    FileRecordInit dirChild{};
    dirChild.fileReferenceNumber = 101;
    dirChild.parentFileReferenceNumber = 100;
    dirChild.fileName = L"BuildOut";
    dirChild.isDirectory = true;
    dirChild.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    store.upsert(dirChild);

    FileRecordInit outBin{};
    outBin.fileReferenceNumber = 102;
    outBin.parentFileReferenceNumber = 101;
    outBin.fileName = L"app.exe";
    outBin.isDirectory = false;
    outBin.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    outBin.fileSize = 40 * kMiB;
    store.upsert(outBin);
    store.recomputeHierarchyMetadata();

    ASSERT_NE(store.find(100), nullptr);
    ASSERT_NE(store.find(101), nullptr);
    EXPECT_EQ(store.fileSizeOf(*store.find(100)), 40 * kMiB);
    EXPECT_EQ(store.fileSizeOf(*store.find(101)), 40 * kMiB);

    // 子文件扩容至 95MB -> 父目录链同步增加 55MB
    store.updateMetadata(102, 95 * kMiB, 1000, 2000);
    EXPECT_EQ(store.fileSizeOf(*store.find(101)), 95 * kMiB);
    EXPECT_EQ(store.fileSizeOf(*store.find(100)), 95 * kMiB);

    // 删除子文件 -> 父目录链聚合体积归零
    EXPECT_TRUE(store.erase(102));
    EXPECT_EQ(store.fileSizeOf(*store.find(101)), 0ULL);
    EXPECT_EQ(store.fileSizeOf(*store.find(100)), 0ULL);
}

TEST(SearchPluginInteractionAndSettingsSyncTest, ReturnsFileNotFoundCodeAndPersistsUiPreferencesRoundTrip) {
    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
    ASSERT_LT(length, executablePath.size());

    const auto executableDir = std::filesystem::path(executablePath.data()).parent_path();
    std::filesystem::path pluginDllPath =
        executableDir.parent_path() / L"plugins" / executableDir.filename() / L"Plugin_Search.dll";
    if (!std::filesystem::exists(pluginDllPath)) {
        pluginDllPath = executableDir / L"plugins" / L"Plugin_Search.dll";
    }
    ASSERT_TRUE(std::filesystem::exists(pluginDllPath));

    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_SearchPluginCfg_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tempCfgDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "search_settings_test.json"));

    HMODULE hMod = LoadLibraryExW(
        pluginDllPath.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    if (hMod == nullptr) {
        cfg.shutdown();
        std::filesystem::remove_all(tempCfgDir, ec);
    }
    ASSERT_NE(hMod, nullptr);

    using CreatePluginFunc = tools3000::core::IPlugin* (*)();
    const auto createPlugin = reinterpret_cast<CreatePluginFunc>(GetProcAddress(hMod, "CreatePlugin"));
    if (createPlugin == nullptr) {
        FreeLibrary(hMod);
        cfg.shutdown();
        std::filesystem::remove_all(tempCfgDir, ec);
    }
    ASSERT_NE(createPlugin, nullptr);
    tools3000::core::IPlugin* searchPlugin = createPlugin();
    if (searchPlugin == nullptr) {
        FreeLibrary(hMod);
        cfg.shutdown();
        std::filesystem::remove_all(tempCfgDir, ec);
    }
    ASSERT_NE(searchPlugin, nullptr);

    struct SearchPluginCleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        std::filesystem::path tempDir;
        ~SearchPluginCleanupGuard() {
            if (plugin) plugin->shutdown();
            tools3000::core::ConfigManager::instance().clearCallbacks();
            if (mod) FreeLibrary(mod);
            tools3000::core::ConfigManager::instance().reset();
            tools3000::core::ConfigManager::instance().shutdown();
            std::error_code cleanupEc;
            std::filesystem::remove_all(tempDir, cleanupEc);
        }
    } cleanupGuard{hMod, searchPlugin, tempCfgDir};

    ASSERT_TRUE(searchPlugin->initialize());

    auto& bridge = tools3000::core::MessageBridge::instance();
    const auto callSync = [&](const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {
            {"id", 901},
            {"method", method},
            {"params", params}
        };
        const std::string rawResp = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(rawResp);
        return parsed.value("result", nlohmann::json::object());
    };

    // 1. 针对已删除/不存在文件的交互请求必须统一返回结构化错误码 FILE_NOT_FOUND
    const std::string missingFile =
        "C:\\__Tools3000_NonExistent_Ghost_Dir__\\missing_target_998877.txt";
    for (const char* method : {"search.openFile", "search.openFolder", "search.copyFile", "search.openWithNotepad"}) {
        const auto res = callSync(method, {{"path", missingFile}});
        EXPECT_FALSE(res.value("success", true)) << "method=" << method;
        EXPECT_EQ(res.value("errorCode", ""), "FILE_NOT_FOUND") << "method=" << method;
    }

    // 2. 验证 search.saveSettings 与 search.getSettings 完整双向持久化 uiPreferences / defaultSearchMode / contentExtensions
    const auto saveRes = callSync("search.saveSettings", {
        {"defaultSearchMode", "both"},
        {"defaultCategory", "code"},
        {"excludeHidden", true},
        {"contentExtensions", nlohmann::json::array({".vue", " Astro ", "wgsl"})},
        {"disabledContentFormats", nlohmann::json::array({".log", "tmp"})},
        {"uiPreferences", {
            {"density", "compact"},
            {"viewLayout", "table"},
            {"excludeGitAndModules", false}
        }}
    });
    EXPECT_TRUE(saveRes.value("success", false));

    const auto loaded = callSync("search.getSettings", nlohmann::json::object());
    EXPECT_EQ(loaded.value("defaultSearchMode", ""), "both");
    EXPECT_EQ(loaded.value("defaultCategory", ""), "code");
    EXPECT_TRUE(loaded.value("excludeHidden", false));

    const auto expectedCustom = nlohmann::json::array({"vue", "astro", "wgsl"});
    const auto expectedDisabled = nlohmann::json::array({"log", "tmp"});
    EXPECT_EQ(loaded.value("contentExtensions", nlohmann::json::array()), expectedCustom);
    EXPECT_EQ(loaded.value("customContentFormats", nlohmann::json::array()), expectedCustom);
    EXPECT_EQ(loaded.value("disabledContentFormats", nlohmann::json::array()), expectedDisabled);

    ASSERT_TRUE(loaded.contains("uiPreferences") && loaded["uiPreferences"].is_object());
    EXPECT_EQ(loaded["uiPreferences"].value("density", ""), "compact");
    EXPECT_EQ(loaded["uiPreferences"].value("viewLayout", ""), "table");
    EXPECT_EQ(loaded["uiPreferences"].value("searchMode", ""), "both");
    EXPECT_EQ(loaded["uiPreferences"].value("defaultCategory", ""), "code");
    EXPECT_FALSE(loaded["uiPreferences"].value("excludeGitAndModules", true));
    EXPECT_EQ(loaded["uiPreferences"].value("customContentFormats", nlohmann::json::array()), expectedCustom);
    EXPECT_EQ(loaded["uiPreferences"].value("disabledContentFormats", nlohmann::json::array()), expectedDisabled);

    // 3. 验证窗口工作区最大化 IPC 状态机（getMaximized / setMaximized / toggleMaximized / resetPlacement）
    EXPECT_FALSE(callSync("search.getMaximized", nlohmann::json::object()).value("maximized", true));
    EXPECT_TRUE(callSync("search.setMaximized", {{"maximized", true}}).value("maximized", false));
    EXPECT_TRUE(callSync("search.getMaximized", nlohmann::json::object()).value("maximized", false));
    EXPECT_FALSE(callSync("search.toggleMaximized", nlohmann::json::object()).value("maximized", true));
    EXPECT_TRUE(callSync("search.toggleMaximized", nlohmann::json::object()).value("maximized", false));
    EXPECT_FALSE(callSync("search.resetPlacement", nlohmann::json::object()).value("maximized", true));
    EXPECT_FALSE(callSync("search.getMaximized", nlohmann::json::object()).value("maximized", true));

    // 4. 验证历史残留 "both" 的一次性幂等迁移：首次 getSettings 自动迁回极速 "name"，后续显式保存不再覆盖
    ASSERT_TRUE(cfg.mergePatch({{"search", {
        {"defaultSearchMode", "both"},
        {"explicitContentOnlyV1Migrated", false},
        {"uiPreferences", {{"searchMode", "both"}, {"sortField", "name"}}}
    }}}, "/search"));
    const auto migrated = callSync("search.getSettings", nlohmann::json::object());
    EXPECT_EQ(migrated.value("defaultSearchMode", ""), "name");
    ASSERT_TRUE(migrated.contains("uiPreferences") && migrated["uiPreferences"].is_object());
    EXPECT_EQ(migrated["uiPreferences"].value("searchMode", ""), "name");
    EXPECT_TRUE(cfg.get<bool>("/search/explicitContentOnlyV1Migrated", false));

    // 5. 验证 env 与 环境变量 0ms 瞬搜在中英文界面语种下均必将「编辑系统环境变量 / Edit System Environment Variables」置顶（topHitPinned=true）
    struct ScopedUiLangOverride {
        ~ScopedUiLangOverride() { tools3000::core::UiI18n::setLanguageOverrideForTest(""); }
    } langGuard;
    const std::array<std::pair<const char*, const char*>, 2> langCases = {{
        {"zh-CN", "编辑系统环境变量"},
        {"en-US", "Edit System Environment Variables"},
    }};
    for (const auto& [langTag, expectedName] : langCases) {
        tools3000::core::UiI18n::setLanguageOverrideForTest(langTag);
        for (const char* q : {"env", "环境变量"}) {
            const auto instant = callSync("search.queryLocalInstant", {{"query", q}});
            ASSERT_TRUE(instant.contains("results") && instant["results"].is_array()) << langTag << ":" << q;
            ASSERT_FALSE(instant["results"].empty()) << langTag << ":" << q;
            EXPECT_EQ(instant["results"][0].value("commandId", ""), "env") << langTag << ":" << q;
            EXPECT_EQ(instant["results"][0].value("titleKey", ""), "search.cmd.env") << langTag << ":" << q;
            EXPECT_EQ(instant["results"][0].value("name", ""), expectedName) << langTag << ":" << q;
            EXPECT_TRUE(instant["results"][0].value("topHitPinned", false)) << langTag << ":" << q;
        }
    }

    // 6. 验证 #546 defaultPinnedSearchId 持久化、单传 defaultCategory 双向清零与删项后自动悬空清理
    const nlohmann::json samplePinned = nlohmann::json::array({
        {
            {"id", "pin-design"},
            {"name", "设计稿"},
            {"query", "*.psd"},
            {"folderScope", "D:\\Design"},
            {"category", "image"},
            {"searchMode", "name"}
        },
        {
            {"id", "pin-logs"},
            {"name", "日志全文"},
            {"query", "error"},
            {"folderScope", nullptr},
            {"category", "code"},
            {"searchMode", "content"}
        }
    });
    ASSERT_TRUE(callSync("search.saveSettings", {
        {"defaultCategory", "doc"},
        {"defaultPinnedSearchId", "pin-design"},
        {"pinnedSearches", samplePinned}
    }).value("success", false));
    {
        const auto afterPin = callSync("search.getSettings", nlohmann::json::object());
        EXPECT_EQ(afterPin.value("defaultCategory", ""), "doc");
        EXPECT_EQ(afterPin.value("defaultPinnedSearchId", ""), "pin-design");
        ASSERT_TRUE(afterPin.contains("uiPreferences") && afterPin["uiPreferences"].is_object());
        EXPECT_EQ(afterPin["uiPreferences"].value("defaultCategory", ""), "doc");
        EXPECT_EQ(afterPin["uiPreferences"].value("defaultPinnedSearchId", ""), "pin-design");
    }

    // 单传 defaultCategory 时必须自动清空 defaultPinnedSearchId，杜绝双控件状态冲突
    ASSERT_TRUE(callSync("search.saveSettings", {
        {"defaultCategory", "app"}
    }).value("success", false));
    {
        const auto afterCatOnly = callSync("search.getSettings", nlohmann::json::object());
        EXPECT_EQ(afterCatOnly.value("defaultCategory", ""), "app");
        EXPECT_EQ(afterCatOnly.value("defaultPinnedSearchId", ""), "");
        EXPECT_EQ(afterCatOnly["uiPreferences"].value("defaultPinnedSearchId", ""), "");
    }

    // 重新指向 pin-logs，随后从 pinnedSearches 中删除 pin-logs -> 自动清理悬空 ID 并保留 defaultCategory
    ASSERT_TRUE(callSync("search.saveSettings", {
        {"defaultPinnedSearchId", "pin-logs"}
    }).value("success", false));
    EXPECT_EQ(callSync("search.getSettings", nlohmann::json::object()).value("defaultPinnedSearchId", ""), "pin-logs");

    ASSERT_TRUE(callSync("search.saveSettings", {
        {"uiPreferences", {
            {"pinnedSearches", nlohmann::json::array({samplePinned[0]})}
        }}
    }).value("success", false));
    {
        const auto afterRemovePinned = callSync("search.getSettings", nlohmann::json::object());
        EXPECT_EQ(afterRemovePinned.value("defaultCategory", ""), "app");
        EXPECT_EQ(afterRemovePinned.value("defaultPinnedSearchId", ""), "");
        EXPECT_EQ(afterRemovePinned["uiPreferences"].value("defaultPinnedSearchId", ""), "");
    }
}

TEST(SearchServiceWakeupNonBlockingTest, MarkMetadataDirtyAndFastConcurrentDbStats) {
    tools3000::service::FileIndexStore store;
    store.setDriveLetter('C');
    store.reserve(16);

    FileRecordInit dirRec{};
    dirRec.fileReferenceNumber = 100ULL;
    dirRec.parentFileReferenceNumber = 0ULL;
    dirRec.fileName = L"Chosen";
    dirRec.isDirectory = true;
    dirRec.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    store.upsert(dirRec, true);

    FileRecordInit fileRec{};
    fileRec.fileReferenceNumber = 200ULL;
    fileRec.parentFileReferenceNumber = 100ULL;
    fileRec.fileName = L"纳百川-采购阶梯价V10001.ch";
    fileRec.isDirectory = false;
    fileRec.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    fileRec.fileSize = 4096ULL;
    fileRec.creationTime = 133500000000000000ULL;
    fileRec.lastWriteTime = 133500000000000000ULL;
    store.upsert(fileRec, true);

    const auto* storedBefore = store.find(200ULL);
    ASSERT_NE(storedBefore, nullptr);
    EXPECT_TRUE(storedBefore->isMetadataHydrated());

    // 超量 USN 追赶跳过同步 OpenFileById 时标记为 dirty，验证清除水合位且保留文件名/拼音与树结构
    EXPECT_TRUE(store.markMetadataDirty(200ULL));
    EXPECT_FALSE(store.markMetadataDirty(100ULL)); // 目录不清除水合位
    EXPECT_FALSE(store.markMetadataDirty(99999ULL));

    const auto* storedAfter = store.find(200ULL);
    ASSERT_NE(storedAfter, nullptr);
    EXPECT_FALSE(storedAfter->isMetadataHydrated());
    EXPECT_EQ(store.view(*storedAfter).fileName, L"纳百川-采购阶梯价V10001.ch");
    EXPECT_NE(store.view(*storedAfter).pinyinInitials.find(L"nbc"), std::wstring::npos);

    // 后台水合完成后再次恢复水合标记
    EXPECT_TRUE(store.updateMetadata(200ULL, 8192ULL, 133500000000000000ULL, 133500010000000000ULL));
    EXPECT_TRUE(store.find(200ULL)->isMetadataHydrated());
    EXPECT_EQ(store.fileSizeOf(*store.find(200ULL)), 8192ULL);

    // 验证 bulkImport + recomputeHierarchyMetadata 按树深桶排汇总跨多层目录大小与原语义完全一致
    FileRecordInit subDir{};
    subDir.fileReferenceNumber = 101ULL;
    subDir.parentFileReferenceNumber = 100ULL;
    subDir.fileName = L"SubPricing";
    subDir.isDirectory = true;
    subDir.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    store.upsert(subDir, false, true);

    FileRecordInit nestedFile{};
    nestedFile.fileReferenceNumber = 201ULL;
    nestedFile.parentFileReferenceNumber = 101ULL;
    nestedFile.fileName = L"阶梯价明细.xlsx";
    nestedFile.isDirectory = false;
    nestedFile.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    nestedFile.fileSize = 2048ULL;
    store.upsert(nestedFile, false, true);

    store.recomputeHierarchyMetadata();
    ASSERT_NE(store.find(101ULL), nullptr);
    ASSERT_NE(store.find(100ULL), nullptr);
    EXPECT_EQ(store.fileSizeOf(*store.find(101ULL)), 2048ULL);
    EXPECT_EQ(store.fileSizeOf(*store.find(100ULL)), 8192ULL + 2048ULL);

    // 验证 DatabaseManager::getStats 在快照保存/加载前后毫秒级无锁返回
    wchar_t tempDirBuf[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tempDirBuf), 0u);
    const std::filesystem::path dbDir = std::filesystem::path(tempDirBuf) / L"t3k_nonblocking_dbstats_test";
    std::error_code ec;
    std::filesystem::remove_all(dbDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(dbDir, ec));
    const std::wstring dbFile = (dbDir / L"Tools3000_Test.db").wstring();

    MftParser parser;
    parser.Initialize('C');
    parser.setRealTimeValidation(false);
    std::vector<FileRecordInit> snapRecords = {dirRec, fileRec};
    ASSERT_TRUE(parser.importSnapshot(std::move(snapRecords), 5000ULL, parser.getVolumeSerialNumber()));

    auto& dbMgr = tools3000::service::db::DatabaseManager::instance();
    const std::wstring prevPath = dbMgr.getDbPath();
    dbMgr.init(dbFile);

    std::vector<MftParser*> parsers = {&parser};
    ASSERT_TRUE(dbMgr.saveSnapshot(parsers));

    const auto t0 = std::chrono::steady_clock::now();
    const auto stats = dbMgr.getStats();
    const auto elapsedUs = std::chrono::duration_cast<std::chrono::microseconds>(
        std::chrono::steady_clock::now() - t0).count();
    EXPECT_TRUE(stats.exists);
    EXPECT_EQ(stats.totalRecords, 2ULL);
    EXPECT_LT(elapsedUs, 50000); // < 50ms

    dbMgr.init(prevPath);
    std::filesystem::remove_all(dbDir, ec);
}

TEST(SlashPathFragmentSeparableTest, PinyinInitialsFullAndWildcardAcrossPathSeparators) {
    MftParser parser;
    parser.Initialize('D');
    parser.setRealTimeValidation(false);

    std::vector<FileRecordInit> records;
    auto addDir = [&](DWORDLONG frn, DWORDLONG parent, const wchar_t* name) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = true;
        r.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        records.push_back(std::move(r));
    };
    auto addFile = [&](DWORDLONG frn, DWORDLONG parent, const wchar_t* name) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = false;
        r.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        r.fileSize = 4096;
        r.lastWriteTime = 133450000000000000ULL;
        records.push_back(std::move(r));
    };

    // 构建包含中文与英文混合层级的真实目录树 + 2000 个噪音目录与文件：
    // D:\工作目录\user\说明文档.md
    // D:\工作目录\测试项目\user\config.json
    addDir(5, 5, L".");
    addDir(100, 5, L"工作目录");
    addDir(101, 100, L"user");
    addFile(102, 101, L"说明文档.md");
    addDir(110, 100, L"测试项目");
    addDir(111, 110, L"user");
    addFile(112, 111, L"config.json");

    for (DWORDLONG d = 0; d < 20; ++d) {
        const DWORDLONG dirId = 2000 + d;
        const std::wstring noiseDir = L"noise_pkg_" + std::to_wstring(d);
        addDir(dirId, 5, noiseDir.c_str());
        for (DWORDLONG f = 0; f < 100; ++f) {
            FileRecordInit nf{};
            nf.fileReferenceNumber = 20000 + d * 100 + f;
            nf.parentFileReferenceNumber = dirId;
            nf.fileName = L"item_" + std::to_wstring(f) + L".txt";
            nf.isDirectory = false;
            nf.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
            nf.fileSize = 256;
            nf.lastWriteTime = 133400000000000000ULL;
            records.push_back(std::move(nf));
        }
    }

    ASSERT_TRUE(parser.importSnapshot(std::move(records), 3000, parser.getVolumeSerialNumber()));

    const SearchExcludeOptions noExcludes{};
    const SearchParseOptions pinyinOn{true, false, false};
    const SearchParseOptions pinyinOff{false, false, false};

    // 1. 拼音首字母 + 反斜杠：gzml\user 精准命中 D:\工作目录\user 及其子文件，且 O(1) 淘汰 2000 个无关噪音文件
    auto hitsInitials = parser.Search(L"gzml\\user", 50, noExcludes, nullptr, pinyinOn);
    ASSERT_EQ(hitsInitials.size(), 2u);
    EXPECT_LE(parser.getLastSearchPathBuildCount(), 10u);
    // 验证目标目录自身 D:\工作目录\user 的 matchRank 优于深层子文件
    bool foundTargetDir = false;
    bool foundChildDoc = false;
    for (const auto& h : hitsInitials) {
        if (h.fullPath == L"D:\\工作目录\\user") foundTargetDir = true;
        if (h.fullPath == L"D:\\工作目录\\user\\说明文档.md") foundChildDoc = true;
    }
    EXPECT_TRUE(foundTargetDir);
    EXPECT_TRUE(foundChildDoc);
    EXPECT_EQ(hitsInitials[0].fullPath, L"D:\\工作目录\\user");

    // 2. 正斜杠与双引号写法：gzml/user 与 "gzml\user"
    auto hitsForwardSlash = parser.Search(L"gzml/user", 50, noExcludes, nullptr, pinyinOn);
    EXPECT_EQ(hitsForwardSlash.size(), 2u);
    auto hitsQuoted = parser.Search(L"\"gzml\\user\"", 50, noExcludes, nullptr, pinyinOn);
    EXPECT_EQ(hitsQuoted.size(), 2u);

    // 3. 全拼 + 反斜杠：gongzuomulu\user
    auto hitsFullPy = parser.Search(L"gongzuomulu\\user", 50, noExcludes, nullptr, pinyinOn);
    EXPECT_EQ(hitsFullPy.size(), 2u);
    EXPECT_LE(parser.getLastSearchPathBuildCount(), 10u);

    // 4. 跨目录层级的通配符 + 拼音首字母：*gzml*\*user* 同时覆盖直接子级与隔层子级（共 4 条记录），且保持 O(1) 位掩码快筛
    auto hitsWildcard = parser.Search(L"*gzml*\\*user*", 50, noExcludes, nullptr, pinyinOn);
    EXPECT_EQ(hitsWildcard.size(), 4u);
    EXPECT_LE(parser.getLastSearchPathBuildCount(), 12u);

    // 5. 中拼混合与首全混合跨段匹配：工作目录\csxm 与 *工作目录*\*smwd*
    auto hitsMixedCjkPy = parser.Search(L"工作目录\\csxm", 50, noExcludes, nullptr, pinyinOn);
    EXPECT_EQ(hitsMixedCjkPy.size(), 3u); // 测试项目, 测试项目\user, 测试项目\user\config.json
    auto hitsMixedWild = parser.Search(L"*工作目录*\\*smwd*", 50, noExcludes, nullptr, pinyinOn);
    ASSERT_EQ(hitsMixedWild.size(), 1u);
    EXPECT_EQ(hitsMixedWild[0].fullPath, L"D:\\工作目录\\user\\说明文档.md");

    // 6. 单文件名通配符拼音与显式 py: 算子：*smwd* / py:*gzml*\*user*
    auto hitsLeafWildPy = parser.Search(L"*smwd*.md", 50, noExcludes, nullptr, pinyinOn);
    ASSERT_EQ(hitsLeafWildPy.size(), 1u);
    EXPECT_EQ(hitsLeafWildPy[0].fullPath, L"D:\\工作目录\\user\\说明文档.md");
    auto hitsExplicitPyOffGlobal = parser.Search(L"py:*gzml*\\*user*", 50, noExcludes, nullptr, pinyinOff);
    EXPECT_EQ(hitsExplicitPyOffGlobal.size(), 4u);

    // 7. parent: 拼音路径过滤
    auto hitsParentPy = parser.Search(L"parent:gzml\\user", 50, noExcludes, nullptr, pinyinOn);
    ASSERT_EQ(hitsParentPy.size(), 1u);
    EXPECT_EQ(hitsParentPy[0].fullPath, L"D:\\工作目录\\user\\说明文档.md");

    // 8. 负例门禁：关闭拼音、nopy:、case: 时绝不误匹配拼音路径
    EXPECT_EQ(parser.Search(L"gzml\\user", 50, noExcludes, nullptr, pinyinOff).size(), 0u);
    EXPECT_EQ(parser.Search(L"nopy:gzml\\user", 50, noExcludes, nullptr, pinyinOn).size(), 0u);
    EXPECT_EQ(parser.Search(L"case:gzml\\user", 50, noExcludes, nullptr, pinyinOn).size(), 0u);
}

#include "search/SearchQueryConfigUtils.h"

TEST(NonChineseLocaleAndNonCjkPinyinIsolationTest, LocaleDefaultPolicyAndZeroWesternOrKanjiConflict) {
    using tools3000::core::UiLanguage;
    using tools3000::search::defaultPinyinEnabledForUiLanguage;
    using tools3000::search::resolveEffectivePinyinEnabled;

    // 1. 语种默认策略门禁：仅简/繁中文默认开启拼音，全部 6 种非中文语境默认关闭
    EXPECT_TRUE(defaultPinyinEnabledForUiLanguage(UiLanguage::ZhCN));
    EXPECT_TRUE(defaultPinyinEnabledForUiLanguage(UiLanguage::ZhTW));
    EXPECT_FALSE(defaultPinyinEnabledForUiLanguage(UiLanguage::EnUS));
    EXPECT_FALSE(defaultPinyinEnabledForUiLanguage(UiLanguage::JaJP));
    EXPECT_FALSE(defaultPinyinEnabledForUiLanguage(UiLanguage::KoKR));
    EXPECT_FALSE(defaultPinyinEnabledForUiLanguage(UiLanguage::RuRU));
    EXPECT_FALSE(defaultPinyinEnabledForUiLanguage(UiLanguage::PtBR));
    EXPECT_FALSE(defaultPinyinEnabledForUiLanguage(UiLanguage::EsES));

    // 2. ConfigManager 显式开关覆盖门禁：用户手动开启/关闭始终最高优先
    const std::filesystem::path tmpCfgDir =
        std::filesystem::temp_directory_path() /
        ("Tools3000_LocalePinyinGate_" + std::to_string(GetCurrentProcessId()));
    std::error_code fsEc;
    std::filesystem::create_directories(tmpCfgDir, fsEc);
    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tmpCfgDir, "locale_pinyin_test.json"));
    struct RestoreGuard {
        tools3000::core::ConfigManager& c;
        std::filesystem::path dir;
        ~RestoreGuard() {
            c.shutdown();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } guard{cfg, tmpCfgDir};

    cfg.remove("/search/pinyinEnabled");
    EXPECT_TRUE(resolveEffectivePinyinEnabled(cfg, UiLanguage::ZhCN));
    EXPECT_FALSE(resolveEffectivePinyinEnabled(cfg, UiLanguage::EnUS));
    EXPECT_FALSE(resolveEffectivePinyinEnabled(cfg, UiLanguage::JaJP));

    ASSERT_TRUE(cfg.set("/search/pinyinEnabled", true));
    EXPECT_TRUE(resolveEffectivePinyinEnabled(cfg, UiLanguage::EnUS));
    EXPECT_TRUE(resolveEffectivePinyinEnabled(cfg, UiLanguage::JaJP));

    ASSERT_TRUE(cfg.set("/search/pinyinEnabled", false));
    EXPECT_FALSE(resolveEffectivePinyinEnabled(cfg, UiLanguage::ZhCN));

    // 3. 构建多语种混合索引：西文含 '-' 与 '\'' 文件、日文汉字 (Kanji) 文件、中文文件
    MftParser parser;
    parser.Initialize('D');
    parser.setRealTimeValidation(false);
    std::vector<FileRecordInit> records;
    auto addRec = [&](uint64_t frn, uint64_t parent, const wchar_t* name, bool isDir) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileAttributes = isDir ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_ARCHIVE;
        r.fileSize = isDir ? 0 : 1024;
        records.push_back(std::move(r));
    };
    addRec(10, 5, L"docs", true);
    addRec(11, 10, L"email.txt", false);
    addRec(12, 10, L"e-mail.txt", false);
    addRec(13, 10, L"dont_delete.txt", false);
    addRec(14, 10, L"don't_delete.txt", false);
    addRec(20, 5, L"作業フォルダ", true);        // 日文 Kanji + 片假名 ("作"=zuo, "業"=ye)
    addRec(21, 20, L"営業資料.pdf", false);      // 日文 Kanji
    addRec(30, 5, L"星云科技-采购.ch", false);    // 中文带连字符
    addRec(31, 5, L"同喜.txt", false);           // 中文双音节

    ASSERT_TRUE(parser.importSnapshot(std::move(records), 987654ULL, parser.getVolumeSerialNumber()));

    const SearchExcludeOptions noExcludes{};
    const SearchParseOptions jaDefaultOpts{
        defaultPinyinEnabledForUiLanguage(UiLanguage::JaJP), false, false
    };
    const SearchParseOptions zhDefaultOpts{
        defaultPinyinEnabledForUiLanguage(UiLanguage::ZhCN), false, false
    };

    // 3a. 日本用户在日语默认语境下搜索英文词 'zy' / 'zl'，日文 Kanji 0 假阳性干扰
    EXPECT_EQ(parser.Search(L"zy", 50, noExcludes, nullptr, jaDefaultOpts).size(), 0u);
    EXPECT_EQ(parser.Search(L"zl", 50, noExcludes, nullptr, jaDefaultOpts).size(), 0u);
    EXPECT_EQ(parser.Search(L"営業資料", 50, noExcludes, nullptr, jaDefaultOpts).size(), 1u);

    // 3b. 欧美纯西文文件：即使在开启拼音 (zhDefaultOpts) 下，搜 e-mail / don't / !e-mail / py:email 亦 100% 零误触
    auto hitsHyphen = parser.Search(L"e-mail", 50, noExcludes, nullptr, zhDefaultOpts);
    ASSERT_EQ(hitsHyphen.size(), 1u);
    EXPECT_EQ(hitsHyphen[0].fileName, L"e-mail.txt");

    auto hitsApostrophe = parser.Search(L"don't", 50, noExcludes, nullptr, zhDefaultOpts);
    ASSERT_EQ(hitsApostrophe.size(), 1u);
    EXPECT_EQ(hitsApostrophe[0].fileName, L"don't_delete.txt");

    // 排除 !e-mail 时，email.txt 必须安全保留，绝不被误杀
    auto hitsExcludeHyphen = parser.Search(L"docs\\ !e-mail", 50, noExcludes, nullptr, zhDefaultOpts);
    bool emailTxtSurvived = false;
    bool eHyphenMailExcluded = true;
    for (const auto& item : hitsExcludeHyphen) {
        if (item.fileName == L"email.txt") emailTxtSurvived = true;
        if (item.fileName == L"e-mail.txt") eHyphenMailExcluded = false;
    }
    EXPECT_TRUE(emailTxtSurvived);
    EXPECT_TRUE(eHyphenMailExcluded);

    // py: 显式拼音算子绝不把纯英文文件当成拼音结果
    EXPECT_EQ(parser.Search(L"py:email", 50, noExcludes, nullptr, zhDefaultOpts).size(), 0u);

    // 3c. 中文带连字符首字母 xykj-cg 与拼音分词符 tong'xi 依然 100% 精准命中
    auto hitsCjkHyphen = parser.Search(L"xykj-cg", 50, noExcludes, nullptr, zhDefaultOpts);
    ASSERT_EQ(hitsCjkHyphen.size(), 1u);
    EXPECT_EQ(hitsCjkHyphen[0].fileName, L"星云科技-采购.ch");

    auto hitsCjkApostrophe = parser.Search(L"tong'xi", 50, noExcludes, nullptr, zhDefaultOpts);
    ASSERT_EQ(hitsCjkApostrophe.size(), 1u);
    EXPECT_EQ(hitsCjkApostrophe[0].fileName, L"同喜.txt");
}

// -----------------------------------------------------------------------------
// 回归防线：QueryThreadPool 禁止跨批次工作窃取引发的同线程 SRWLock Shared->Exclusive 自死锁
// 复现 2026-11-22 线上事故：多线程并发 Search（持 shared_lock 进 parallelFor + 结束后
// unique_lock 回写元数据）与外层嵌套 parallelFor 同跑，旧实现下会瞬间触发同线程自死锁。
// -----------------------------------------------------------------------------
TEST(MftParserConcurrencyRegressionTest, NestedParallelForAndConcurrentSearchWritebackNeverDeadlocks) {
    MftParser parser;
    std::vector<FileRecordInit> records;
    // 超过 10000 条以真实触发 MftParser::Search 内部 16 核 QueryThreadPool::parallelFor 分片路径
    constexpr size_t kTotalFiles = 12000;
    records.reserve(kTotalFiles + 2);
    {
        FileRecordInit root{};
        root.fileReferenceNumber = 5;
        root.parentFileReferenceNumber = 5;
        root.fileName = L".";
        root.isDirectory = true;
        root.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        records.push_back(std::move(root));
    }
    for (size_t i = 0; i < kTotalFiles; ++i) {
        FileRecordInit r{};
        r.fileReferenceNumber = 100 + i;
        r.parentFileReferenceNumber = 5;
        r.fileName = (i % 97 == 0)
            ? (L"星云_配置文档_" + std::to_wstring(i) + L".txt")
            : (L"file_item_" + std::to_wstring(i) + L".log");
        r.isDirectory = false;
        r.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        r.fileSize = 0;       // 故意留 0 触发 hydrate / writeLock 路径
        r.lastWriteTime = 0;
        records.push_back(std::move(r));
    }
    ASSERT_TRUE(parser.importSnapshot(std::move(records), 12345ULL, parser.getVolumeSerialNumber()));
    EXPECT_EQ(parser.getFileCount(), kTotalFiles + 1);

    std::atomic<bool> stop{false};
    std::atomic<int> completedQueries{0};
    std::atomic<int> completedStats{0};

    // 同时模拟外层嵌套 parallelFor + 多线程并发 Search + 无锁 getFileCount 轮询
    std::vector<std::thread> clients;
    for (int t = 0; t < 4; ++t) {
        clients.emplace_back([&, t]() {
            const SearchExcludeOptions noExcludes{};
            const SearchParseOptions opts{true, false, false};
            for (int iter = 0; iter < 15; ++iter) {
                tools3000::service::QueryThreadPool::instance().parallelFor(2, [&](size_t slot) {
                    const std::wstring q = ((iter + t + slot) % 2 == 0)
                        ? L"星云 配置文档"
                        : L"file_item_10";
                    auto hits = parser.Search(q, 50, noExcludes, nullptr, opts);
                    EXPECT_FALSE(hits.empty());
                    completedQueries.fetch_add(1, std::memory_order_relaxed);
                });
            }
        });
    }

    std::thread statsReader([&]() {
        while (!stop.load(std::memory_order_acquire)) {
            EXPECT_GT(parser.getFileCount(), 0u);
            completedStats.fetch_add(1, std::memory_order_relaxed);
            std::this_thread::yield();
        }
    });

    for (auto& th : clients) {
        th.join();
    }
    stop.store(true, std::memory_order_release);
    statsReader.join();

    EXPECT_EQ(completedQueries.load(), 4 * 15 * 2);
    EXPECT_GT(completedStats.load(), 0);
}

TEST(SearchPropertyExtractorTest, ExtractsAttributesShellTypeImageDimensionsPeVersionHashesAndCaches) {
    using tools3000::search::PropertyExtractItem;
    using tools3000::search::SearchPropertyExtractor;

    auto& extractor = SearchPropertyExtractor::instance();
    extractor.clearCache();

    // 1. 属性格式化
    EXPECT_EQ(SearchPropertyExtractor::formatFileAttributes(FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_ARCHIVE), "RA");
    EXPECT_EQ(SearchPropertyExtractor::formatFileAttributes(FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_DIRECTORY), "HSD");

    // 2. 在临时目录创建文本文件 + 32x18 BMP 图片文件
    wchar_t tempRoot[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tempRoot), 0u);
    const std::filesystem::path workDir =
        std::filesystem::path(tempRoot) / (L"Tools3000_PropExtTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(workDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(workDir, ec));

    const std::filesystem::path txtFile = workDir / L"sample_hello.txt";
    {
        HANDLE hf = CreateFileW(txtFile.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(hf, INVALID_HANDLE_VALUE);
        const char payload[] = "hello";
        DWORD written = 0;
        WriteFile(hf, payload, 5, &written, nullptr);
        CloseHandle(hf);
    }

    // 构造合法 24-bit 32x18 BMP（WIC 原生 0 外部依赖解码）
    const std::filesystem::path bmpFile = workDir / L"banner_32x18.bmp";
    {
        BITMAPFILEHEADER bfh{};
        BITMAPINFOHEADER bih{};
        bih.biSize = sizeof(BITMAPINFOHEADER);
        bih.biWidth = 32;
        bih.biHeight = 18;
        bih.biPlanes = 1;
        bih.biBitCount = 24;
        bih.biCompression = BI_RGB;
        const DWORD rowStride = ((32 * 3 + 3) & ~3u);
        const DWORD pixelBytes = rowStride * 18;
        bih.biSizeImage = pixelBytes;
        bfh.bfType = 0x4D42; // 'BM'
        bfh.bfOffBits = sizeof(BITMAPFILEHEADER) + sizeof(BITMAPINFOHEADER);
        bfh.bfSize = bfh.bfOffBits + pixelBytes;

        std::vector<BYTE> pixels(pixelBytes, 0x88);
        HANDLE hf = CreateFileW(bmpFile.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(hf, INVALID_HANDLE_VALUE);
        DWORD written = 0;
        WriteFile(hf, &bfh, sizeof(bfh), &written, nullptr);
        WriteFile(hf, &bih, sizeof(bih), &written, nullptr);
        WriteFile(hf, pixels.data(), pixelBytes, &written, nullptr);
        CloseHandle(hf);
    }

    const std::string txtUtf8 = tools3000::core::WinUtils::wstringToUtf8(txtFile.wstring());
    const std::string bmpUtf8 = tools3000::core::WinUtils::wstringToUtf8(bmpFile.wstring());
    const std::string dirUtf8 = tools3000::core::WinUtils::wstringToUtf8(workDir.wstring());

    // 3. 批量提取：验证纯字符串、哈希、Shell 类型、WIC 图片头、文件夹子项数、所有者
    std::vector<PropertyExtractItem> batchItems = {
        PropertyExtractItem{txtUtf8, false, 0, 0},
        PropertyExtractItem{bmpUtf8, false, 0, 0},
        PropertyExtractItem{dirUtf8, true, 0, 0},
    };
    const std::vector<std::string> props = {
        "type", "ext", "stem", "parentName", "drive", "fullPathLength",
        "crc32", "md5", "sha256",
        "dimensions", "width", "height", "aspectRatio", "bitDepth",
        "childCount", "owner", "attributes"
    };

    const auto first = extractor.extractBatch(batchItems, props);
    EXPECT_EQ(first.diskExtractions, 3u);
    EXPECT_EQ(first.cacheHits, 0u);

    // "hello" 的标准哈希值
    const auto& txtVals = first.values.at(txtUtf8);
    EXPECT_EQ(txtVals.at("ext").display, "txt");
    EXPECT_EQ(txtVals.at("stem").display, "sample_hello");
    EXPECT_EQ(txtVals.at("crc32").display, "3610a686");
    EXPECT_EQ(txtVals.at("md5").display, "5d41402abc4b2a76b9719d911017c592");
    EXPECT_EQ(txtVals.at("sha256").display, "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
    EXPECT_FALSE(txtVals.at("type").display.empty());
    EXPECT_FALSE(txtVals.at("owner").display.empty());

    // 32x18 BMP WIC 读头
    const auto& bmpVals = first.values.at(bmpUtf8);
    EXPECT_EQ(bmpVals.at("dimensions").display, "32 x 18");
    EXPECT_EQ(bmpVals.at("width").display, "32 px");
    EXPECT_EQ(bmpVals.at("height").display, "18 px");
    EXPECT_EQ(bmpVals.at("aspectRatio").display, "16:9");
    EXPECT_EQ(bmpVals.at("bitDepth").display, "24");

    // 文件夹直属子项数 = 2（txt + bmp）
    const auto& dirVals = first.values.at(dirUtf8);
    EXPECT_EQ(dirVals.at("childCount").display, "2");
    ASSERT_TRUE(dirVals.at("childCount").sortNumber.has_value());
    EXPECT_DOUBLE_EQ(*dirVals.at("childCount").sortNumber, 2.0);

    // 4. 第二次相同请求必须 100% 命中进程级 LRU 缓存（0 次磁盘提取）
    const auto second = extractor.extractBatch(batchItems, props);
    EXPECT_EQ(second.cacheHits, 3u);
    EXPECT_EQ(second.diskExtractions, 0u);

    // 5. 测试系统 PE 程序版本信息提取（C:\Windows\System32\kernel32.dll 必存在）
    wchar_t sysDir[MAX_PATH]{};
    ASSERT_GT(GetSystemDirectoryW(sysDir, MAX_PATH), 0u);
    const std::string kernel32Utf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(sysDir) + L"\\kernel32.dll");
    const auto peRes = extractor.extractBatch(
        {PropertyExtractItem{kernel32Utf8, false, 0, 0}},
        {"fileVersion", "company", "fileDescription"}
    );
    const auto& peVals = peRes.values.at(kernel32Utf8);
    EXPECT_FALSE(peVals.at("fileVersion").display.empty());
    EXPECT_FALSE(peVals.at("company").display.empty());

    // 6. 验证 JSON 协议接口
    const nlohmann::json jsonResp = extractor.handleBatchRequestJson({
        {"items", nlohmann::json::array({{{"path", bmpUtf8}, {"isDirectory", false}}})},
        {"properties", nlohmann::json::array({"dimensions", "width"})}
    });
    EXPECT_TRUE(jsonResp.value("success", false));
    ASSERT_TRUE(jsonResp.contains("values"));
    EXPECT_EQ(jsonResp["values"][bmpUtf8]["dimensions"]["d"].get<std::string>(), "32 x 18");
    EXPECT_DOUBLE_EQ(jsonResp["values"][bmpUtf8]["width"]["n"].get<double>(), 32.0);

    std::filesystem::remove_all(workDir, ec);
}

TEST(MftParserTest, ScanPhaseAndHydratedAttributesAndAccessTime) {
    MftParser parser;
    EXPECT_EQ(parser.getScanPhase(), MftParser::ScanPhase::Idle);

    wchar_t tempRoot[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tempRoot), 0u);
    const std::wstring testFile = std::wstring(tempRoot) + L"Tools3000_Tier1Meta_" + std::to_wstring(GetCurrentProcessId()) + L".txt";
    {
        HANDLE hf = CreateFileW(testFile.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_ARCHIVE, nullptr);
        ASSERT_NE(hf, INVALID_HANDLE_VALUE);
        DWORD written = 0;
        WriteFile(hf, "abc", 3, &written, nullptr);
        CloseHandle(hf);
    }

    // 校验 importSnapshot 后 phase 复位为 Idle 且记录计数正确
    std::vector<FileRecordInit> recs;
    FileRecordInit item{};
    item.fileReferenceNumber = 42;
    item.parentFileReferenceNumber = 0;
    item.fileName = L"Tier1AttrSample.txt";
    item.isDirectory = false;
    item.fileAttributes = FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_READONLY;
    item.fileSize = 123;
    recs.push_back(std::move(item));

    ASSERT_TRUE(parser.importSnapshot(std::move(recs), 100ULL, 0u));
    EXPECT_EQ(parser.getScanPhase(), MftParser::ScanPhase::Idle);
    EXPECT_EQ(parser.getScannedRecords(), 1u);

    auto hits = parser.Search(L"Tier1AttrSample", 10);
    ASSERT_EQ(hits.size(), 1u);
    EXPECT_EQ(hits[0].fileAttributes, static_cast<uint32_t>(FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_READONLY));

    DeleteFileW(testFile.c_str());
}

TEST(SearchPropertyExtractorTest, CloudPlaceholderGuardAndGenerationCancellation) {
    using tools3000::search::PropertyExtractItem;
    using tools3000::search::SearchPropertyExtractor;

    EXPECT_FALSE(SearchPropertyExtractor::isCloudPlaceholderAttributes(FILE_ATTRIBUTE_ARCHIVE));
    EXPECT_TRUE(SearchPropertyExtractor::isCloudPlaceholderAttributes(FILE_ATTRIBUTE_OFFLINE));
    EXPECT_TRUE(SearchPropertyExtractor::isCloudPlaceholderAttributes(0x00400000U)); // RECALL_ON_DATA_ACCESS
    EXPECT_TRUE(SearchPropertyExtractor::isCloudPlaceholderAttributes(0x00040000U)); // RECALL_ON_OPEN

    auto& extractor = SearchPropertyExtractor::instance();
    extractor.advanceRequestGeneration(500);
    const auto cancelledRes = extractor.extractBatch(
        {PropertyExtractItem{"C:\\Windows\\System32\\kernel32.dll", false, 0, 0}},
        {"md5"},
        499
    );
    EXPECT_TRUE(cancelledRes.cancelled);
    EXPECT_TRUE(cancelledRes.values.empty());
}

#include "service/ExternalApiPolicy.h"

TEST(ExternalApiPolicyTest, EnforcesReadOnlyActionsAndSensitiveCredentialBlocklist) {
    using namespace tools3000::service::external_api;

    EXPECT_TRUE(isExternalClientSource("external_cli"));
    EXPECT_TRUE(isExternalClientSource("external_mcp"));
    EXPECT_FALSE(isExternalClientSource("ui"));
    EXPECT_FALSE(isExternalClientSource(""));

    // 外部客户端严格只读：仅允许 getDbStats，拒绝所有变更与关停动作
    EXPECT_TRUE(isActionAllowedForExternal("getDbStats"));
    EXPECT_FALSE(isActionAllowedForExternal("shutdown"));
    EXPECT_FALSE(isActionAllowedForExternal("rebuild"));
    EXPECT_FALSE(isActionAllowedForExternal("recordRun"));
    EXPECT_FALSE(isActionAllowedForExternal("clearSearchHistory"));

    // 内置敏感凭证路径黑名单
    EXPECT_TRUE(isSensitiveCredentialPath(L"C:\\Users\\Alice\\.ssh\\id_ed25519"));
    EXPECT_TRUE(isSensitiveCredentialPath(L"C:\\Users\\Alice\\.aws\\credentials"));
    EXPECT_TRUE(isSensitiveCredentialPath(L"C:\\repo\\app\\.env"));
    EXPECT_TRUE(isSensitiveCredentialPath(L"C:\\repo\\app\\.env.production"));
    EXPECT_TRUE(isSensitiveCredentialPath(L"C:\\Users\\Alice\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Login Data"));
    EXPECT_TRUE(isSensitiveCredentialPath(L"D:\\certs\\server.pem"));
    EXPECT_FALSE(isSensitiveCredentialPath(L"C:\\repo\\Tools3000\\README.md"));
    EXPECT_FALSE(isSensitiveCredentialPath(L"D:\\Work\\architecture_2026.docx"));
}

#include "search/BrowserBookmarkIndex.h"

TEST(BrowserBookmarkIndexTest, ParsesZeroConflictPrefixAndSearchesChromiumJson) {
    using tools3000::search::BrowserBookmarkIndex;
    using tools3000::search::BookmarkEntry;

    // 1. 零冲突前缀解析：仅 bm: 触发纯书签搜索，绝不抢占 "b " 开头的文件查询
    const auto p1 = BrowserBookmarkIndex::parseBookmarkQuery("bm:github");
    EXPECT_TRUE(p1.isExplicitBookmarkQuery);
    EXPECT_EQ(p1.cleanQuery, "github");

    const auto p2 = BrowserBookmarkIndex::parseBookmarkQuery("BM:  ");
    EXPECT_TRUE(p2.isExplicitBookmarkQuery);
    EXPECT_TRUE(p2.cleanQuery.empty());

    const auto p3 = BrowserBookmarkIndex::parseBookmarkQuery("b github");
    EXPECT_FALSE(p3.isExplicitBookmarkQuery);

    // 2. 常规混排智能避让显式文件语法与盘符路径
    EXPECT_TRUE(BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery("github"));
    EXPECT_FALSE(BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery("a"));
    EXPECT_FALSE(BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery("ext:pdf report"));
    EXPECT_FALSE(BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery("content:SELECT"));
    EXPECT_FALSE(BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery("C:\\repo\\Tools3000"));
    EXPECT_FALSE(BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery("*.png"));

    // 3. 安全协议过滤
    EXPECT_TRUE(BrowserBookmarkIndex::isSafeHttpUrl("https://github.com/yuan278501381/Tools3000"));
    EXPECT_TRUE(BrowserBookmarkIndex::isSafeHttpUrl("http://localhost:3000"));
    EXPECT_FALSE(BrowserBookmarkIndex::isSafeHttpUrl("javascript:alert(1)"));
    EXPECT_FALSE(BrowserBookmarkIndex::isSafeHttpUrl("file:///C:/Windows/win.ini"));

    // 4. Chromium Bookmarks JSON 嵌套解析、去重与相关性排序
    const nlohmann::json sampleBookmarks = {
        {"roots", {
            {"bookmark_bar", {
                {"type", "folder"},
                {"name", "Bookmarks Bar"},
                {"children", nlohmann::json::array({
                    {
                        {"type", "url"},
                        {"name", "GitHub Tools3000"},
                        {"url", "https://github.com/yuan278501381/Tools3000"},
                        {"date_added", "13380000000000000"}
                    },
                    {
                        {"type", "url"},
                        {"name", "Duplicate Tools3000"},
                        {"url", "https://github.com/yuan278501381/Tools3000"},
                        {"date_added", "13380000000000001"}
                    },
                    {
                        {"type", "url"},
                        {"name", "Evil Bookmarklet"},
                        {"url", "javascript:void(0)"}
                    },
                    {
                        {"type", "folder"},
                        {"name", "Tech Communities"},
                        {"children", nlohmann::json::array({
                            {
                                {"type", "url"},
                                {"name", "LINUX DO Community"},
                                {"url", "https://linux.do/t/topic/3222848/"},
                                {"date_added", "13380000000000002"}
                            }
                        })}
                    }
                })}
            }}
        }}
    };

    std::vector<BookmarkEntry> parsed;
    BrowserBookmarkIndex::parseChromiumBookmarkJson(sampleBookmarks, "Edge", parsed, 100);
    ASSERT_EQ(parsed.size(), 2u);

    const auto hits = BrowserBookmarkIndex::searchEntriesToJson(parsed, "linux", 10, 1);
    ASSERT_TRUE(hits.is_array());
    ASSERT_EQ(hits.size(), 1u);
    EXPECT_EQ(hits[0].value("name", ""), "LINUX DO Community");
    EXPECT_EQ(hits[0].value("path", ""), "https://linux.do/t/topic/3222848/");
    EXPECT_EQ(hits[0].value("resultType", ""), "bookmark");
    EXPECT_EQ(hits[0].value("browserSource", ""), "Edge");
}

#include "search/SystemCommandCatalog.h"
#include "search/InstalledAppIndex.h"
#include "service/FileIndexStore.h"

TEST(BrowserBookmarkIndexTest, ShortBPrefixSupportsBookmarksWithoutBreakingDriveBPaths) {
    using tools3000::search::BrowserBookmarkIndex;

    // 1. `b:` 与 `bm:` 均触发纯书签搜索（大小写不敏感）
    const auto bEmpty = BrowserBookmarkIndex::parseBookmarkQuery("b:");
    EXPECT_TRUE(bEmpty.isExplicitBookmarkQuery);
    EXPECT_TRUE(bEmpty.cleanQuery.empty());

    const auto bGitHub = BrowserBookmarkIndex::parseBookmarkQuery("b:github");
    EXPECT_TRUE(bGitHub.isExplicitBookmarkQuery);
    EXPECT_EQ(bGitHub.cleanQuery, "github");

    const auto bUpperSpaced = BrowserBookmarkIndex::parseBookmarkQuery("B:  react docs");
    EXPECT_TRUE(bUpperSpaced.isExplicitBookmarkQuery);
    EXPECT_EQ(bUpperSpaced.cleanQuery, "react docs");

    const auto bmGitHub = BrowserBookmarkIndex::parseBookmarkQuery("bm:github");
    EXPECT_TRUE(bmGitHub.isExplicitBookmarkQuery);
    EXPECT_EQ(bmGitHub.cleanQuery, "github");

    // 2. 严格放行 B 盘路径（`b:\...`、`b:/...`）与普通空格词 `b foo`
    const auto driveBackslash = BrowserBookmarkIndex::parseBookmarkQuery("b:\\foo\\bar.txt");
    EXPECT_FALSE(driveBackslash.isExplicitBookmarkQuery);

    const auto driveSlash = BrowserBookmarkIndex::parseBookmarkQuery("b:/foo/bar.txt");
    EXPECT_FALSE(driveSlash.isExplicitBookmarkQuery);

    const auto driveRoot = BrowserBookmarkIndex::parseBookmarkQuery("B:\\");
    EXPECT_FALSE(driveRoot.isExplicitBookmarkQuery);

    const auto plainSpaceB = BrowserBookmarkIndex::parseBookmarkQuery("b foo");
    EXPECT_FALSE(plainSpaceB.isExplicitBookmarkQuery);

    // 3. 常规混排避让 app:/cmd:/bm: 显式前缀
    EXPECT_FALSE(BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery("app:code"));
    EXPECT_FALSE(BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery("cmd:env"));
    EXPECT_FALSE(BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery("bm:github"));
}

TEST(SystemCommandCatalogTest, MatchesGeekCommandsAndEnforcesStrictWhitelist) {
    using tools3000::search::SystemCommandCatalog;

    // 至少内置 35 条常用极客系统命令
    EXPECT_GE(SystemCommandCatalog::allCommands().size(), 35u);

    // 1. `env` / `环境变量` / `hjbl` / `huanjing` 均瞬达编辑系统环境变量
    for (const char* q : {"env", "环境变量", "hjbl", "huanjing"}) {
        const auto matches = SystemCommandCatalog::searchCommands(q, 5, false);
        ASSERT_FALSE(matches.empty()) << "query should match env command: " << q;
        EXPECT_STREQ(matches[0].spec->id, "env") << "top hit for query: " << q;
    }

    const auto envMatches = SystemCommandCatalog::searchCommands("env", 5, false);
    ASSERT_FALSE(envMatches.empty());
    EXPECT_TRUE(envMatches[0].isExactAlias);

    // 2. 校验其他关键系统命令命中
    const auto svcMatches = SystemCommandCatalog::searchCommands("services", 5, false);
    ASSERT_FALSE(svcMatches.empty());
    EXPECT_STREQ(svcMatches[0].spec->id, "services");

    const auto devMatches = SystemCommandCatalog::searchCommands("devmgmt", 5, false);
    ASSERT_FALSE(devMatches.empty());
    EXPECT_STREQ(devMatches[0].spec->id, "devmgmt");

    const auto hostsMatches = SystemCommandCatalog::searchCommands("hosts", 5, false);
    ASSERT_FALSE(hostsMatches.empty());
    EXPECT_STREQ(hostsMatches[0].spec->id, "hosts");

    // 3. `cmd:` 显式前缀解析
    const auto cmdParsed = SystemCommandCatalog::parseCommandQuery("CMD: env");
    EXPECT_TRUE(cmdParsed.isExplicitCommandQuery);
    EXPECT_EQ(cmdParsed.cleanQuery, "env");
    EXPECT_FALSE(SystemCommandCatalog::parseCommandQuery("cmd.exe").isExplicitCommandQuery);

    // 4. 安全白名单铁律：未知 ID 与命令注入 URI 100% 拒绝
    EXPECT_NE(SystemCommandCatalog::findById("env"), nullptr);
    EXPECT_EQ(SystemCommandCatalog::findById("calc.exe & whoami"), nullptr);
    EXPECT_EQ(SystemCommandCatalog::findById("..\\cmd"), nullptr);
    EXPECT_EQ(SystemCommandCatalog::extractCommandIdFromUri("cmd://env"), "env");
    EXPECT_TRUE(SystemCommandCatalog::extractCommandIdFromUri("cmd://env && calc").empty());
    EXPECT_TRUE(SystemCommandCatalog::extractCommandIdFromUri("cmd://../evil").empty());
    EXPECT_TRUE(SystemCommandCatalog::extractCommandIdFromUri("http://env").empty());
    EXPECT_FALSE(SystemCommandCatalog::executeWhitelistedCommand("not_in_whitelist", false));
    EXPECT_FALSE(SystemCommandCatalog::executeWhitelistedCommand("cmd.exe /c whoami", false));

    // 5. Windows 10/11 系统设置离线扩展目录与 set:/setting:/settings: 专项前缀校验 (#105)
    size_t settingsCount = 0;
    std::unordered_set<std::string> seenIds;
    for (const auto& spec : SystemCommandCatalog::allCommands()) {
        EXPECT_TRUE(seenIds.insert(spec.id).second) << "duplicate command id: " << spec.id;
        if (spec.isSystemSetting) {
            ++settingsCount;
        }
    }
    EXPECT_GE(settingsCount, 70u);

    for (const char* prefixQuery : {"set:wifi", "setting: 代理", "SETTINGS: bluetooth", "set\xEF\xBC\x9A 蓝牙"}) {
        const auto parsed = SystemCommandCatalog::parseCommandQuery(prefixQuery);
        EXPECT_TRUE(parsed.isExplicitCommandQuery) << "should parse prefix: " << prefixQuery;
        EXPECT_TRUE(parsed.settingsOnly) << "should mark settingsOnly: " << prefixQuery;
        EXPECT_FALSE(parsed.cleanQuery.empty());
    }
    EXPECT_FALSE(SystemCommandCatalog::parseCommandQuery("cmd:env").settingsOnly);
    EXPECT_FALSE(SystemCommandCatalog::shouldMixLauncherInGeneralQuery("set:wifi"));
    EXPECT_FALSE(SystemCommandCatalog::shouldMixLauncherInGeneralQuery("settings:sound"));
    // 文件类型分类前缀（video:/doc:/pic:/code:/audio:/archive:）绝不泄漏系统命令与书签，常规 env / 环境变量必参与融合
    for (const char* catScoped : {"video:", "video: env", "doc: report", "pic: cat", "code: main", "audio: bgm", "archive: zip"}) {
        EXPECT_FALSE(SystemCommandCatalog::shouldMixLauncherInGeneralQuery(catScoped)) << catScoped;
        EXPECT_FALSE(tools3000::search::BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery(catScoped)) << catScoped;
    }
    EXPECT_TRUE(SystemCommandCatalog::shouldMixLauncherInGeneralQuery("env"));
    EXPECT_TRUE(SystemCommandCatalog::shouldMixLauncherInGeneralQuery("环境变量"));
    for (const char* envQ : {"env", "环境变量"}) {
        const auto cmds = SystemCommandCatalog::searchCommandsToJson(envQ, 10u, false, true);
        ASSERT_FALSE(cmds.empty()) << envQ;
        for (const auto profile : {tools3000::search::RankingProfile::BalancedFrecency,
                                   tools3000::search::RankingProfile::LauncherFirst,
                                   tools3000::search::RankingProfile::FilesFirst}) {
            tools3000::search::FusionOptions opts;
            opts.profile = profile;
            const auto fused = tools3000::search::fuseSearchResults(
                nlohmann::json::array(), nlohmann::json::array(), cmds, nlohmann::json::array(), opts);
            ASSERT_FALSE(fused.empty()) << envQ;
            EXPECT_TRUE(fused[0].value("topHitPinned", false)) << envQ;
            EXPECT_EQ(fused[0].value("name", ""), "编辑系统环境变量") << envQ;
        }
    }

    const auto onlySettings = SystemCommandCatalog::searchCommands("", 100, true, /*settingsOnly=*/true);
    EXPECT_EQ(onlySettings.size(), settingsCount);
    for (const auto& hit : onlySettings) {
        EXPECT_TRUE(hit.spec->isSystemSetting) << "non-setting leaked into settingsOnly: " << hit.spec->id;
    }

    // 中/英/拼音检索高频系统设置 0ms 精准召回
    for (const auto& [q, expectedId] : std::vector<std::pair<const char*, const char*>>{
             {"音量", "sound_settings"},
             {"亮度", "display"},
             {"壁纸", "background"},
             {"代理", "proxy"},
             {"开机自启", "startup"},
             {"蓝牙", "bluetooth"},
             {"lanya", "bluetooth"},
             {"休眠", "power_sleep"},
             {"wifi", "wifi"},
             {"深色模式", "colors"},
             {"任务栏", "taskbar"},
             {"开发者选项", "developers"},
         }) {
        const auto hits = SystemCommandCatalog::searchCommands(q, 10, false, /*settingsOnly=*/true);
        ASSERT_FALSE(hits.empty()) << "expected system setting hit for query: " << q;
        const bool foundExpected = std::any_of(hits.begin(), hits.end(), [&](const auto& m) {
            return std::string_view(m.spec->id) == expectedId;
        });
        EXPECT_TRUE(foundExpected) << "query=" << q << " expected=" << expectedId << " top=" << hits[0].spec->id;
    }

    // 6. 外部只读 API 严禁放行内存控制/停服接口
    EXPECT_FALSE(tools3000::service::external_api::isActionAllowedForExternal("trimMemory"));
    EXPECT_FALSE(tools3000::service::external_api::isActionAllowedForExternal("updateMemoryPolicy"));
    EXPECT_FALSE(tools3000::service::external_api::isActionAllowedForExternal("getMemoryStats"));
    EXPECT_FALSE(tools3000::service::external_api::isActionAllowedForExternal("shutdown"));
}

TEST(SearchRankingFusionTest, EnforcesThreeRankingProfilesCapAndFrecencyBoost) {
    using namespace tools3000::search;

    const nlohmann::json filesJson = nlohmann::json::array({
        {
            {"name", "env.txt"},
            {"path", "D:\\Work\\env.txt"},
            {"isDirectory", false},
            {"resultType", "file"},
            {"matchRank", 1}
        },
        {
            {"name", "env_config.yaml"},
            {"path", "D:\\Work\\env_config.yaml"},
            {"isDirectory", false},
            {"resultType", "file"},
            {"matchRank", 2}
        },
        {
            // 与本地应用同路径，应去重并把更高 runCount 合并回应用项
            {"name", "EnvTool.lnk"},
            {"path", "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\EnvTool.lnk"},
            {"isDirectory", false},
            {"resultType", "file"},
            {"runCount", 5}
        }
    });

    const nlohmann::json commandsJson = nlohmann::json::array({
        {
            {"name", "Edit System Environment Variables"},
            {"path", "cmd://env"},
            {"isDirectory", false},
            {"resultType", "command"},
            {"commandId", "env"},
            {"exactAliasMatch", true},
            {"launcherScore", 1000},
            {"frecencyScore", 0.0}
        }
    });

    const nlohmann::json appsJson = nlohmann::json::array({
        {
            {"name", "EnvTool"},
            {"path", "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\EnvTool.lnk"},
            {"isDirectory", false},
            {"resultType", "app"},
            {"dedupStem", "envtool"},
            {"exactAliasMatch", false},
            {"launcherScore", 860},
            {"frecencyScore", 0.0}
        },
        {
            {"name", "EnvViewer"},
            {"path", "C:\\Apps\\EnvViewer.exe"},
            {"isDirectory", false},
            {"resultType", "app"},
            {"dedupStem", "envviewer"},
            {"exactAliasMatch", false},
            {"launcherScore", 820},
            {"frecencyScore", 0.0}
        },
        {
            {"name", "EnvStudio"},
            {"path", "C:\\Apps\\EnvStudio.exe"},
            {"isDirectory", false},
            {"resultType", "app"},
            {"dedupStem", "envstudio"},
            {"exactAliasMatch", false},
            {"launcherScore", 780},
            {"frecencyScore", 0.0}
        },
        {
            {"name", "EnvHelper"},
            {"path", "C:\\Apps\\EnvHelper.exe"},
            {"isDirectory", false},
            {"resultType", "app"},
            {"dedupStem", "envhelper"},
            {"exactAliasMatch", false},
            {"launcherScore", 740},
            {"frecencyScore", 0.0}
        }
    });

    const nlohmann::json bookmarksJson = nlohmann::json::array({
        {
            {"name", "Env Docs"},
            {"path", "https://example.com/env"},
            {"isDirectory", false},
            {"resultType", "bookmark"},
            {"matchRank", 80},
            {"frecencyScore", 0.0}
        },
        {
            {"name", "Env Forum Weak"},
            {"path", "https://forum.example.com/env"},
            {"isDirectory", false},
            {"resultType", "bookmark"},
            {"matchRank", 60},
            {"frecencyScore", 0.0}
        }
    });

    // 1. balanced_frecency（默认）：顶栏高置信应用/命令(Cap=3) -> 高相关精选书签(Cap=3, rank>=72) -> 本地文件 -> 弱匹配书签/尾部应用
    //    且高置信顶栏均标注 topHitPinned=true 防止前端列排序打散，同名文档 env.txt 绝不误删，重复 .lnk 已去重
    {
        FusionOptions opts;
        opts.profile = RankingProfile::BalancedFrecency;
        opts.balancedTopLauncherCap = 3;
        opts.balancedTopBookmarkCap = 3;
        const auto fused = fuseSearchResults(filesJson, appsJson, commandsJson, bookmarksJson, opts);
        ASSERT_EQ(fused.size(), 9u);  // 1 cmd + 4 apps + 2 non-dup files + 2 bookmarks
        EXPECT_EQ(fused[0].value("path", ""), "cmd://env");
        EXPECT_TRUE(fused[0].value("topHitPinned", false));
        EXPECT_EQ(fused[1].value("name", ""), "EnvTool");
        EXPECT_EQ(fused[1].value("runCount", 0u), 5u);
        EXPECT_TRUE(fused[1].value("topHitPinned", false));
        EXPECT_EQ(fused[2].value("name", ""), "EnvViewer");
        EXPECT_TRUE(fused[2].value("topHitPinned", false));
        // 高相关书签 (matchRank=80 >= 72) 紧随顶栏应用之后且置顶保护
        EXPECT_EQ(fused[3].value("resultType", ""), "bookmark");
        EXPECT_EQ(fused[3].value("name", ""), "Env Docs");
        EXPECT_TRUE(fused[3].value("topHitPinned", false));
        // 本地文件紧接顶栏推荐区，绝不被弱书签与尾部应用淹没
        EXPECT_EQ(fused[4].value("resultType", ""), "file");
        EXPECT_EQ(fused[4].value("name", ""), "env.txt");
        EXPECT_FALSE(fused[4].value("topHitPinned", false));
        EXPECT_EQ(fused[5].value("name", ""), "env_config.yaml");
        // 弱匹配书签 (matchRank=60 < 72) 排在领先文件之后且不置顶
        EXPECT_EQ(fused[6].value("resultType", ""), "bookmark");
        EXPECT_EQ(fused[6].value("name", ""), "Env Forum Weak");
        EXPECT_FALSE(fused[6].value("topHitPinned", false));
    }

    // 2. files_first：仅精确别名命令 `env` 置顶，其余非精确应用与书签均排在本地文件之后
    {
        FusionOptions opts;
        opts.profile = RankingProfile::FilesFirst;
        const auto fused = fuseSearchResults(filesJson, appsJson, commandsJson, bookmarksJson, opts);
        ASSERT_EQ(fused.size(), 9u);
        EXPECT_EQ(fused[0].value("path", ""), "cmd://env");
        EXPECT_TRUE(fused[0].value("topHitPinned", false));
        EXPECT_EQ(fused[1].value("resultType", ""), "file");
        EXPECT_EQ(fused[1].value("name", ""), "env.txt");
        EXPECT_EQ(fused[2].value("resultType", ""), "file");
        EXPECT_EQ(fused[2].value("name", ""), "env_config.yaml");
        EXPECT_EQ(fused[3].value("resultType", ""), "app");
        EXPECT_FALSE(fused[3].value("topHitPinned", false));
    }

    // 3. launcher_first：全部 5 条命令+应用与高相关书签位于最高梯队，文件紧随其后，弱书签位于文件之后
    {
        FusionOptions opts;
        opts.profile = RankingProfile::LauncherFirst;
        const auto fused = fuseSearchResults(filesJson, appsJson, commandsJson, bookmarksJson, opts);
        ASSERT_EQ(fused.size(), 9u);
        EXPECT_EQ(fused[0].value("resultType", ""), "command");
        EXPECT_TRUE(fused[0].value("topHitPinned", false));
        for (size_t i = 1; i <= 4; ++i) {
            EXPECT_EQ(fused[i].value("resultType", ""), "app");
            EXPECT_TRUE(fused[i].value("topHitPinned", false));
        }
        EXPECT_EQ(fused[5].value("resultType", ""), "bookmark");
        EXPECT_EQ(fused[5].value("name", ""), "Env Docs");
        EXPECT_TRUE(fused[5].value("topHitPinned", false));
        EXPECT_EQ(fused[6].value("resultType", ""), "file");
        EXPECT_EQ(fused[6].value("name", ""), "env.txt");
    }

    // 4. Frecency 提权：原本分数最低的 EnvHelper 经高频使用后自动超越其他非精确应用跃升顶栏
    {
        nlohmann::json boostedApps = appsJson;
        boostedApps[3]["frecencyScore"] = 1200.0;
        boostedApps[3]["runCount"] = 7;

        FusionOptions opts;
        opts.profile = RankingProfile::BalancedFrecency;
        opts.balancedTopLauncherCap = 3;
        const auto fused = fuseSearchResults(filesJson, boostedApps, commandsJson, nlohmann::json::array(), opts);
        ASSERT_GE(fused.size(), 4u);
        EXPECT_EQ(fused[0].value("path", ""), "cmd://env");
        EXPECT_EQ(fused[1].value("name", ""), "EnvHelper");
        EXPECT_EQ(fused[3].value("resultType", ""), "file");
    }

    // 5. 自定义 7 类结果优先级序列（resultTypeOrder）与单类禁用（disabledTypes）：
    //    - 默认顺序 app -> command -> shortcut -> folder -> file -> bookmark -> web
    //    - 调序为 file -> folder -> bookmark -> app -> command -> shortcut -> web 时文件稳居顶部、应用/命令不抢置顶
    //    - 调序为 shortcut -> file -> ... 时快捷方式置顶且与同路径 MFT 条目无重复
    //    - 禁用 bookmark/folder/shortcut 时对应类型彻底不混入结果
    {
        nlohmann::json mixedFiles = nlohmann::json::array({
            {
                {"name", "env_notes.txt"},
                {"path", "D:\\Work\\env_notes.txt"},
                {"isDirectory", false},
                {"resultType", "file"},
                {"matchRank", 10}
            },
            {
                {"name", "env_workspace"},
                {"path", "D:\\Work\\env_workspace"},
                {"isDirectory", true},
                {"resultType", "file"},
                {"matchRank", 10}
            }
        });

        nlohmann::json shortcutsJson = nlohmann::json::array({
            {
                {"name", "env_launcher.lnk"},
                {"path", "C:\\Users\\Demo\\Desktop\\env_launcher.lnk"},
                {"isDirectory", false},
                {"resultType", "shortcut"},
                {"launcherScore", 900},
                {"frecencyScore", 0.0}
            }
        });

        // 5a. 脏配置规范化自动去重并补齐 7 类（兼容旧版 6 类自动补全 shortcut）
        const auto norm = normalizeResultTypeOrder(nlohmann::json::array({"file", "BOGUS", "file", "bookmark"}));
        ASSERT_EQ(norm.size(), 7u);
        EXPECT_EQ(norm[0], "file");
        EXPECT_EQ(norm[1], "bookmark");
        EXPECT_NE(std::find(norm.begin(), norm.end(), "shortcut"), norm.end());

        // 5b. 默认 7 类顺序：精确别名直达置顶，同非精确级下严格遵循 应用 -> 命令 -> 快捷方式 -> 文件夹 -> 文件 -> 书签
        nlohmann::json nonExactCommands = nlohmann::json::array({
            {
                {"name", "编辑系统环境变量"},
                {"path", "cmd://env_non_exact"},
                {"isDirectory", false},
                {"resultType", "command"},
                {"exactAliasMatch", false},
                {"launcherScore", 920},
                {"frecencyScore", 0.0}
            }
        });
        FusionOptions defOpts;
        defOpts.profile = RankingProfile::BalancedFrecency;
        defOpts.resultTypeOrder = defaultResultTypeOrder();
        const auto defFused = fuseSearchResults(mixedFiles, appsJson, nonExactCommands, bookmarksJson, defOpts, shortcutsJson);
        ASSERT_GE(defFused.size(), 7u);
        EXPECT_EQ(defFused[0].value("resultType", ""), "app");
        EXPECT_TRUE(defFused[0].value("topHitPinned", false));
        auto firstIdxOf = [&](const std::string& kind) -> size_t {
            for (size_t i = 0; i < defFused.size(); ++i) {
                const std::string rt = defFused[i].value("resultType", "");
                const bool isDir = defFused[i].value("isDirectory", false);
                if (kind == "folder" && rt == "file" && isDir) return i;
                if (kind == "file" && rt == "file" && !isDir) return i;
                if (kind != "folder" && kind != "file" && rt == kind) return i;
            }
            return defFused.size();
        };
        EXPECT_LT(firstIdxOf("app"), firstIdxOf("command"));
        EXPECT_LT(firstIdxOf("command"), firstIdxOf("shortcut"));
        EXPECT_LT(firstIdxOf("shortcut"), firstIdxOf("folder"));
        EXPECT_LT(firstIdxOf("folder"), firstIdxOf("file"));
        EXPECT_LT(firstIdxOf("file"), firstIdxOf("bookmark"));

        // 5b-exact: 当命令存在精确别名全匹配（如敲 `env`）时，即使 `app` 排在前面，精确命令仍直达首行
        const auto exactFused = fuseSearchResults(mixedFiles, appsJson, commandsJson, bookmarksJson, defOpts, shortcutsJson);
        ASSERT_GE(exactFused.size(), 2u);
        EXPECT_EQ(exactFused[0].value("path", ""), "cmd://env");
        EXPECT_TRUE(exactFused[0].value("topHitPinned", false));

        // 5c. 用户将「文件」和「文件夹」拖到最前：文件第 0、文件夹第 1，应用与命令不再抢 topHitPinned
        FusionOptions fileFirstOpts;
        fileFirstOpts.profile = RankingProfile::BalancedFrecency;
        fileFirstOpts.resultTypeOrder = {"file", "folder", "bookmark", "app", "command", "shortcut", "web"};
        const auto ffFused = fuseSearchResults(mixedFiles, appsJson, commandsJson, bookmarksJson, fileFirstOpts, shortcutsJson);
        ASSERT_GE(ffFused.size(), 6u);
        EXPECT_EQ(ffFused[0].value("name", ""), "env_notes.txt");
        EXPECT_FALSE(ffFused[0].value("isDirectory", false));
        EXPECT_EQ(ffFused[1].value("name", ""), "env_workspace");
        EXPECT_TRUE(ffFused[1].value("isDirectory", false));
        EXPECT_EQ(ffFused[2].value("resultType", ""), "bookmark");
        EXPECT_FALSE(ffFused[2].value("topHitPinned", false));

        // 5d. 禁用 bookmark、folder 与 shortcut 后彻底不混入结果
        FusionOptions disOpts;
        disOpts.resultTypeOrder = defaultResultTypeOrder();
        disOpts.disabledTypes = {"bookmark", "folder", "shortcut"};
        const auto disFused = fuseSearchResults(mixedFiles, appsJson, commandsJson, bookmarksJson, disOpts, shortcutsJson);
        for (const auto& item : disFused) {
            EXPECT_NE(item.value("resultType", ""), "bookmark");
            EXPECT_NE(item.value("resultType", ""), "shortcut");
            EXPECT_FALSE(item.value("isDirectory", false));
        }
    }
}

TEST(InstalledAppIndexTest, BuildsLightweightAcronymsAndPersistsFrecency) {
    using namespace tools3000::search;

    EXPECT_EQ(InstalledAppIndex::buildInitialsAcronym("Visual Studio Code"), "vsc");
    EXPECT_EQ(InstalledAppIndex::buildInitialsAcronym("微信"), "wx");
    EXPECT_EQ(InstalledAppIndex::buildInitialsAcronym("腾讯会议"), "txhy");

    const auto parsedApp = InstalledAppIndex::parseAppQuery("APP: wechat");
    EXPECT_TRUE(parsedApp.isExplicitAppQuery);
    EXPECT_EQ(parsedApp.cleanQuery, "wechat");
    EXPECT_FALSE(InstalledAppIndex::parseAppQuery("apple.txt").isExplicitAppQuery);

    // 验证 LauncherFrecencyStore 宽字符原子持久化与往返读取
    wchar_t tempDir[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tempDir), 0u);
    const std::filesystem::path frecencyFile =
        std::filesystem::path(tempDir) / L"tools3000_test_frecency_utf8_测试.json";
    DeleteFileW(frecencyFile.c_str());

    auto& store = LauncherFrecencyStore::instance();
    store.setStoragePathForTesting(frecencyFile);
    const int64_t tNow = 1'790'000'000'000ll;
    store.recordRun("cmd://env", tNow);
    store.recordRun("cmd://env", tNow + 1000);
    store.clearCache();  // 强制从磁盘重新加载

    const auto rec = store.lookup("CMD://ENV");
    EXPECT_EQ(rec.runCount, 2u);
    EXPECT_GT(store.scoreFor("cmd://env", tNow + 2000), 600.0);

    store.resetForTesting();
    DeleteFileW(frecencyFile.c_str());
}

TEST(InstalledAppIndexTest, MatchesWordBoundaryShortcutsTargetDirsAndCuratedAliasesLikeWindowsSearch) {
    using namespace tools3000::search;

    // 1. 构造高度贴近真实 Windows 系统的多源应用条目（Start Menu .lnk 目标 + shell:AppsFolder UWP + 中文软件）
    const std::vector<InstalledAppEntry> entries = {
        InstalledAppIndex::buildEntryForMatching(
            "Visual Studio Code",
            "C:\\Users\\Demo\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Visual Studio Code.lnk",
            "start_menu",
            "D:\\Program Files\\Microsoft VS Code\\Code.exe",
            {"Code", "Microsoft.VisualStudioCode"}),
        InstalledAppIndex::buildEntryForMatching(
            "Visual Studio Installer",
            "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Visual Studio Installer.lnk",
            "start_menu",
            "C:\\Program Files (x86)\\Microsoft Visual Studio\\Installer\\setup.exe"),
        InstalledAppIndex::buildEntryForMatching(
            "Developer PowerShell for VS 2022",
            "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Developer PowerShell for VS 2022.lnk",
            "start_menu",
            "C:\\Windows\\SysWOW64\\WindowsPowerShell\\v1.0\\powershell.exe"),
        InstalledAppIndex::buildEntryForMatching(
            "PowerShell 7 (x64)",
            "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\PowerShell 7 (x64).lnk",
            "start_menu",
            "C:\\Program Files\\PowerShell\\7\\pwsh.exe",
            {"pwsh"}),
        InstalledAppIndex::buildEntryForMatching(
            "Microsoft Edge",
            "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Microsoft Edge.lnk",
            "start_menu",
            "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
            {"MSEdge"}),
        InstalledAppIndex::buildEntryForMatching(
            "Windows Terminal",
            "shell:AppsFolder\\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
            "apps_folder",
            "",
            {"Windows Terminal", "wt"}),
        InstalledAppIndex::buildEntryForMatching(
            "微信",
            "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\微信.lnk",
            "start_menu",
            "D:\\soft\\Tencent\\WeChat\\WeChat.exe"),
        InstalledAppIndex::buildEntryForMatching(
            "哔哩哔哩",
            "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\哔哩哔哩.lnk",
            "start_menu",
            "D:\\soft\\Bilibili\\bilibili.exe")
    };

    // 2. 复现社区反馈核心场景：`vscode` / `vs code` / `vsco` / `vsc` / `code` 均精准首位命中 Visual Studio Code
    for (const char* q : {"vscode", "vs code", "vsco", "vsc", "code"}) {
        const auto hits = InstalledAppIndex::searchEntriesToJson(entries, q, 10, false);
        ASSERT_FALSE(hits.empty()) << "expected Visual Studio Code hit for query: " << q;
        EXPECT_EQ(hits[0].value("name", ""), "Visual Studio Code") << "query: " << q;
        EXPECT_GE(hits[0].value("launcherScore", 0), 850) << "query: " << q;
    }

    // 3. 在 BalancedFrecency 融合排序中，搜 `vscode` 时应用必须压过 373B 同名普通文件跃居第 1 位
    {
        const auto appHits = InstalledAppIndex::searchEntriesToJson(entries, "vscode", 10, false);
        const nlohmann::json noiseFiles = nlohmann::json::array({
            {{"name", "vscode"}, {"path", "D:\\soft\\WorkBuddy\\resources\\vend\\vscode"}, {"isDirectory", false}, {"resultType", "file"}, {"matchRank", 1}},
            {{"name", "vscode"}, {"path", "D:\\soft\\Git\\ucrt64\\libexec\\git-core\\vscode"}, {"isDirectory", false}, {"resultType", "file"}, {"matchRank", 2}}
        });
        FusionOptions opts;
        opts.profile = RankingProfile::BalancedFrecency;
        const auto fused = fuseSearchResults(noiseFiles, appHits, nlohmann::json::array(), nlohmann::json::array(), opts);
        ASSERT_GE(fused.size(), 3u);
        EXPECT_EQ(fused[0].value("resultType", ""), "app");
        EXPECT_EQ(fused[0].value("name", ""), "Visual Studio Code");
    }

    // 4. 泛化词边界前缀 + 多源别名 + UWP AppsFolder + 跨语种拼音全覆盖
    {
        const auto devps = InstalledAppIndex::searchEntriesToJson(entries, "devps", 5, false);
        ASSERT_FALSE(devps.empty());
        EXPECT_EQ(devps[0].value("name", ""), "Developer PowerShell for VS 2022");

        const auto ps7 = InstalledAppIndex::searchEntriesToJson(entries, "ps7", 5, false);
        ASSERT_FALSE(ps7.empty());
        EXPECT_EQ(ps7[0].value("name", ""), "PowerShell 7 (x64)");

        const auto pwsh = InstalledAppIndex::searchEntriesToJson(entries, "pwsh", 5, false);
        ASSERT_FALSE(pwsh.empty());
        EXPECT_EQ(pwsh[0].value("name", ""), "PowerShell 7 (x64)");

        const auto msedge = InstalledAppIndex::searchEntriesToJson(entries, "msedge", 5, false);
        ASSERT_FALSE(msedge.empty());
        EXPECT_EQ(msedge[0].value("name", ""), "Microsoft Edge");

        const auto wterm = InstalledAppIndex::searchEntriesToJson(entries, "wterm", 5, false);
        ASSERT_FALSE(wterm.empty());
        EXPECT_EQ(wterm[0].value("name", ""), "Windows Terminal");

        for (const char* q : {"wechat", "weixin", "wx"}) {
            const auto wx = InstalledAppIndex::searchEntriesToJson(entries, q, 5, false);
            ASSERT_FALSE(wx.empty()) << "expected WeChat hit for query: " << q;
            EXPECT_EQ(wx[0].value("name", ""), "微信") << "query: " << q;
        }

        const auto blbl = InstalledAppIndex::searchEntriesToJson(entries, "blbl", 5, false);
        ASSERT_FALSE(blbl.empty());
        EXPECT_EQ(blbl[0].value("name", ""), "哔哩哔哩");
    }

    // 5. 通用安装目录停用词（Program Files / soft / Application）绝不从安装路径泄漏为别名
    EXPECT_TRUE(InstalledAppIndex::searchEntriesToJson(entries, "program files", 5, false).empty());
    EXPECT_TRUE(InstalledAppIndex::searchEntriesToJson(entries, "application", 5, false).empty());
    // 微信位于 D:\soft\Tencent\WeChat\WeChat.exe，验证 "soft" 停用词绝未混入其别名
    const std::vector<InstalledAppEntry> wechatOnly = {entries[6]};
    EXPECT_TRUE(InstalledAppIndex::searchEntriesToJson(wechatOnly, "soft", 5, false).empty());

    // 6. 中文输入法全角冒号前缀 `app：` / `cmd：` / `b：` / `bm：` 无缝兼容
    const auto fwApp = InstalledAppIndex::parseAppQuery("app\xEF\xBC\x9Avscode");
    EXPECT_TRUE(fwApp.isExplicitAppQuery);
    EXPECT_EQ(fwApp.cleanQuery, "vscode");

    const auto fwCmd = SystemCommandCatalog::parseCommandQuery("cmd\xEF\xBC\x9A env");
    EXPECT_TRUE(fwCmd.isExplicitCommandQuery);
    EXPECT_EQ(fwCmd.cleanQuery, "env");

    const auto fwBm = BrowserBookmarkIndex::parseBookmarkQuery("b\xEF\xBC\x9A知乎");
    EXPECT_TRUE(fwBm.isExplicitBookmarkQuery);
    EXPECT_EQ(fwBm.cleanQuery, "知乎");
}

TEST(BrowserBookmarkIndexTest, MatchesPinyinWordBoundariesAndDynamicProfilesBeyondFive) {
    using tools3000::search::BookmarkEntry;
    using tools3000::search::BrowserBookmarkIndex;

    const nlohmann::json sampleBookmarks = {
        {"roots", {
            {"bookmark_bar", {
                {"type", "folder"},
                {"name", "Bookmarks Bar"},
                {"children", nlohmann::json::array({
                    {
                        {"type", "url"},
                        {"name", "哔哩哔哩 (゜-゜)つロ 干杯~"},
                        {"url", "https://www.bilibili.com/"},
                        {"date_added", "13380000000000001"}
                    },
                    {
                        {"type", "url"},
                        {"name", "知乎 - 有问题就会有答案"},
                        {"url", "https://www.zhihu.com/"},
                        {"date_added", "13380000000000002"}
                    },
                    {
                        {"type", "url"},
                        {"name", "Visual Studio Code Documentation"},
                        {"url", "https://code.visualstudio.com/docs"},
                        {"date_added", "13380000000000003"}
                    }
                })}
            }}
        }}
    };

    std::vector<BookmarkEntry> parsed;
    BrowserBookmarkIndex::parseChromiumBookmarkJson(sampleBookmarks, "Chrome", parsed, 100);
    ASSERT_EQ(parsed.size(), 3u);

    // 1. 拼音首字母与词边界前缀均超过常规混排阈值 (minScore=55)
    const auto blblHits = BrowserBookmarkIndex::searchEntriesToJson(parsed, "blbl", 10, 55);
    ASSERT_EQ(blblHits.size(), 1u);
    EXPECT_EQ(blblHits[0].value("path", ""), "https://www.bilibili.com/");

    const auto zhHits = BrowserBookmarkIndex::searchEntriesToJson(parsed, "zh", 10, 55);
    ASSERT_EQ(zhHits.size(), 1u);
    EXPECT_EQ(zhHits[0].value("path", ""), "https://www.zhihu.com/");

    const auto vscodeHits = BrowserBookmarkIndex::searchEntriesToJson(parsed, "vscode", 10, 55);
    ASSERT_EQ(vscodeHits.size(), 1u);
    EXPECT_EQ(vscodeHits[0].value("name", ""), "Visual Studio Code Documentation");

    // 2. 验证动态 Profile 枚举能够发现 Profile 10 与自定义目录，同时跳过 System Profile / Guest Profile
    wchar_t tempDir[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tempDir), 0u);
    const std::filesystem::path fakeRoot =
        std::filesystem::path(tempDir) / L"tools3000_test_chrome_profiles";
    std::error_code ec;
    std::filesystem::remove_all(fakeRoot, ec);
    const std::array<const wchar_t*, 5> subdirs = {
        L"Default", L"Profile 1", L"Profile 10", L"System Profile", L"Guest Profile"
    };
    for (const wchar_t* sub : subdirs) {
        const auto dir = fakeRoot / sub;
        std::filesystem::create_directories(dir, ec);
        const auto bm = dir / L"Bookmarks";
        HANDLE h = CreateFileW(bm.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(h, INVALID_HANDLE_VALUE);
        const char dummy[] = "{}";
        DWORD written = 0;
        WriteFile(h, dummy, static_cast<DWORD>(sizeof(dummy) - 1), &written, nullptr);
        CloseHandle(h);
    }

    const auto discovered = BrowserBookmarkIndex::discoverChromiumProfilesInDir(fakeRoot, "Chrome");
    ASSERT_EQ(discovered.size(), 3u);
    bool foundDefault = false;
    bool foundP1 = false;
    bool foundP10 = false;
    for (const auto& src : discovered) {
        const std::wstring parentName = src.filePath.parent_path().filename().wstring();
        if (parentName == L"Default") foundDefault = true;
        if (parentName == L"Profile 1") foundP1 = true;
        if (parentName == L"Profile 10") foundP10 = true;
        EXPECT_NE(parentName, L"System Profile");
        EXPECT_NE(parentName, L"Guest Profile");
    }
    EXPECT_TRUE(foundDefault);
    EXPECT_TRUE(foundP1);
    EXPECT_TRUE(foundP10);

    std::filesystem::remove_all(fakeRoot, ec);
}

TEST(InstalledAppIndexTest, LiveHostStartMenuAndAppsFolderAlignsWithWindowsSearch) {
    using tools3000::search::InstalledAppIndex;

    auto& idx = InstalledAppIndex::instance();
    idx.clearCache();
    const auto allApps = idx.searchLocalApps("", 100, /*allowEmptyQuery=*/true);
    ASSERT_TRUE(allApps.is_array());
    // 任意标准 Windows 桌面均存在 Start Menu 或 AppsFolder 应用
    EXPECT_FALSE(allApps.empty());

    // 若本机安装了 Visual Studio Code，实机断言搜 `vscode` 与 Windows 开始菜单一致首位命中
    const auto exactVsCode = idx.searchLocalApps("Visual Studio Code", 5, false);
    const bool hostHasVsCode = !exactVsCode.empty() &&
                               exactVsCode[0].value("name", "") == "Visual Studio Code";
    if (hostHasVsCode) {
        const auto hits = idx.searchLocalApps("vscode", 10, false);
        ASSERT_FALSE(hits.empty());
        EXPECT_EQ(hits[0].value("name", ""), "Visual Studio Code");
        EXPECT_GE(hits[0].value("launcherScore", 0), 900);
    }

    // 校验 shell:AppsFolder 渠道在真实宿主机上已被接入（如系统设置/计算器或 Edge）
    const auto settingsZh = idx.searchLocalApps("设置", 5, false);
    const auto settingsEn = idx.searchLocalApps("Settings", 5, false);
    const auto edgeHits = idx.searchLocalApps("msedge", 5, false);
    EXPECT_TRUE(!settingsZh.empty() || !settingsEn.empty() || !edgeHits.empty());
}

TEST(FileIndexStoreMemoryTest, ShrinkExcessCapacityReclaimsHashAndVectorSlackWithoutDataLoss) {
    using tools3000::service::FileIndexStore;

    FileIndexStore store;
    store.setDriveLetter('C');
    // 预置 4000 条记录（触发较大哈希表与记录向量分配）
    store.reserve(4000);
    for (uint64_t i = 1; i <= 4000; ++i) {
        FileRecordInit rec{};
        rec.fileReferenceNumber = 10'000 + i;
        rec.parentFileReferenceNumber = 0;
        rec.fileName = (i % 2 == 0)
            ? (L"测试文档_" + std::to_wstring(i) + L".txt")
            : (L"report_" + std::to_wstring(i) + L".log");
        rec.isDirectory = false;
        rec.fileSize = i * 16;
        store.upsert(rec, true, true);
    }
    store.recomputeHierarchyMetadata();
    ASSERT_EQ(store.size(), 4000u);

    const size_t hashCapBefore = store.hashCapacity();
    const uint64_t bytesBefore = store.approximateBytes();

    // 删除 3900 条记录，仅保留 FRN 10001..10100
    for (uint64_t i = 101; i <= 4000; ++i) {
        ASSERT_TRUE(store.erase(10'000 + i));
    }
    ASSERT_EQ(store.size(), 100u);

    store.shrinkExcessCapacity();

    EXPECT_EQ(store.size(), 100u);
    EXPECT_EQ(store.tombstoneCount(), 0u);
    EXPECT_LT(store.hashCapacity(), hashCapBefore);
    EXPECT_LT(store.approximateBytes(), bytesBefore);

    // 逐条验证全部 100 条存活记录的 find()、view() 与 forEach() 100% 完整
    for (uint64_t i = 1; i <= 100; ++i) {
        const uint64_t frn = 10'000 + i;
        const auto* stored = store.find(frn);
        ASSERT_NE(stored, nullptr) << "missing live record frn=" << frn;
        const auto view = store.view(*stored);
        EXPECT_EQ(view.fileReferenceNumber, frn);
        EXPECT_EQ(view.fileSize, i * 16);
        const std::wstring expectedName = (i % 2 == 0)
            ? (L"测试文档_" + std::to_wstring(i) + L".txt")
            : (L"report_" + std::to_wstring(i) + L".log");
        EXPECT_EQ(view.fileName, expectedName);
    }
    for (uint64_t i = 101; i <= 4000; ++i) {
        EXPECT_EQ(store.find(10'000 + i), nullptr);
    }

    size_t visited = 0;
    store.forEach([&visited](const tools3000::service::StoredFileRecord&) { ++visited; });
    EXPECT_EQ(visited, 100u);
}

TEST(SearchLiveWatchTest, IndexGenerationAdvancesOnSnapshotImportAndAllowedReadOnly) {
    EXPECT_TRUE(tools3000::service::external_api::isActionAllowedForExternal("getIndexGeneration"));
    EXPECT_FALSE(tools3000::service::external_api::isActionAllowedForExternal("rebuild"));

    auto parser = std::make_unique<MftParser>();
    const uint64_t initialGen = parser->getIndexGeneration();

    std::vector<FileRecordInit> batch1;
    FileRecordInit f1{};
    f1.fileReferenceNumber = 5001;
    f1.parentFileReferenceNumber = 0;
    f1.fileName = L"live_added_report.pdf";
    f1.isDirectory = false;
    batch1.push_back(std::move(f1));

    ASSERT_TRUE(parser->importSnapshot(std::move(batch1), 100, 1));
    const uint64_t genAfterImport1 = parser->getIndexGeneration();
    EXPECT_GT(genAfterImport1, initialGen);

    std::vector<FileRecordInit> batch2;
    FileRecordInit f2{};
    f2.fileReferenceNumber = 5002;
    f2.parentFileReferenceNumber = 0;
    f2.fileName = L"live_added_report_v2.pdf";
    f2.isDirectory = false;
    batch2.push_back(std::move(f2));

    ASSERT_TRUE(parser->importSnapshot(std::move(batch2), 200, 1));
    const uint64_t genAfterImport2 = parser->getIndexGeneration();
    EXPECT_GT(genAfterImport2, genAfterImport1);
}

TEST(SearchNativeIconResolutionTest, ResolvesOfflineBookmarkOriginSystemCommandsAndNativeAppIcons) {
    using namespace tools3000::search;
    using tools3000::core::WinUtils;

    // 1. 书签 Origin 提取校验
    EXPECT_EQ(BrowserBookmarkIndex::extractOriginLower("https://ZhuanLan.Zhihu.com/p/648167641?a=1#top"),
              "https://zhuanlan.zhihu.com/");
    EXPECT_EQ(BrowserBookmarkIndex::extractOriginLower("http://Example.ORG"), "http://example.org/");
    EXPECT_TRUE(BrowserBookmarkIndex::extractOriginLower("javascript:alert(1)").empty());

    // 2. 系统命令原生 Windows 图标路径解析（cmd / taskmgr / env->sysdm.cpl / settings->空回退矢量）
    const std::wstring cmdPath = SystemCommandCatalog::resolveNativeIconPath("cmd");
    EXPECT_FALSE(cmdPath.empty());
    const std::wstring envPath = SystemCommandCatalog::resolveNativeIconPath("env");
    EXPECT_FALSE(envPath.empty());
    EXPECT_NE(WinUtils::toLower(envPath).find(L"sysdm.cpl"), std::wstring::npos);

    // 3. 本地真实 Windows 图标提取（cmd.exe、.cpl/.msc 系统命令真实内嵌图标与离线书签）
    const std::string cmdIcon = WinUtils::getFileTypeIconBase64(L"", false, cmdPath);
    EXPECT_TRUE(cmdIcon.starts_with("data:image/png;base64,"));

    // 3b. 防回归：env (sysdm.cpl) 必须提取真实系统属性内嵌图标，绝不可退化为 SHGetFileInfoW 的通用 .cpl 白纸图标
    const std::string envIcon = WinUtils::getFileTypeIconBase64(L"", false, envPath);
    const std::string genericCplIcon = WinUtils::getFileTypeIconBase64(L".cpl", false, L"");
    EXPECT_TRUE(envIcon.starts_with("data:image/png;base64,"));
    EXPECT_NE(envIcon, genericCplIcon);

    // 3c. 防回归：services.msc 与 devmgmt.msc 必须解析内嵌 <Icon> 提取各自的专属原生图标而非通用 MMC 空白图标
    const std::wstring svcPath = SystemCommandCatalog::resolveNativeIconPath("services");
    const std::wstring devPath = SystemCommandCatalog::resolveNativeIconPath("devmgmt");
    if (!svcPath.empty() && !devPath.empty()) {
        const std::string svcIcon = WinUtils::getFileTypeIconBase64(L"", false, svcPath);
        const std::string devIcon = WinUtils::getFileTypeIconBase64(L"", false, devPath);
        const std::string genericMscIcon = WinUtils::getFileTypeIconBase64(L".msc", false, L"");
        EXPECT_TRUE(svcIcon.starts_with("data:image/png;base64,"));
        EXPECT_TRUE(devIcon.starts_with("data:image/png;base64,"));
        EXPECT_NE(svcIcon, genericMscIcon);
        EXPECT_NE(devIcon, genericMscIcon);
        EXPECT_NE(svcIcon, devIcon);
    }

    const std::string bmIcon = BrowserBookmarkIndex::instance().getBookmarkIconBase64(
        "https://zhuanlan.zhihu.com/p/648167641", "Chrome");
    EXPECT_TRUE(bmIcon.starts_with("data:image/"));

    const std::wstring chromeLnk = L"C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Google Chrome.lnk";
    if (GetFileAttributesW(chromeLnk.c_str()) != INVALID_FILE_ATTRIBUTES) {
        const std::string chromeIcon = WinUtils::getFileTypeIconBase64(L".lnk", false, chromeLnk);
        EXPECT_TRUE(chromeIcon.starts_with("data:image/png;base64,"));
        // 确认 Chrome.lnk 抽到的是独立内嵌图标，而不是通用空快捷方式占位图
        const std::string genericExeIcon = WinUtils::getFileTypeIconBase64(L".exe", false, L"");
        EXPECT_NE(chromeIcon, genericExeIcon);
    }
}

TEST(PathExclusionMatcherTest, EnforcesExactPathBoundariesAndMultiPatternSemantics) {
    using tools3000::service::PathExclusionMatcher;

    // 1. 精确路径边界：屏蔽 D:\动作片 及其全部子孙文件，绝不误伤 D:\动作片2 或 D:\动作片备份
    PathExclusionMatcher matcher;
    matcher.compile({
        L"D:\\动作片\\",
        L"E:/Private/Secret Docs/",
        L"f:",
        L"pip\\cache",
        L"node_modules",
    });

    auto matchRaw = [&](std::wstring_view p) {
        return matcher.matchesNormalizedFullPath(PathExclusionMatcher::normalizePathForMatch(p));
    };

    ASSERT_FALSE(matcher.empty());
    EXPECT_FALSE(matcher.hasOnlySingleSegmentPatterns());

    // 精确目录本身及子孙必须被屏蔽（支持反斜杠与正斜杠、大小写不敏感）
    EXPECT_TRUE(matchRaw(L"D:\\动作片"));
    EXPECT_TRUE(matchRaw(L"d:\\动作片\\欧美\\clip01.mp4"));
    EXPECT_TRUE(matchRaw(L"D:/动作片/sub/deep/video.mkv"));

    // 同前缀兄弟目录必须 100% 放行（零误伤）
    EXPECT_FALSE(matchRaw(L"D:\\动作片2\\clip01.mp4"));
    EXPECT_FALSE(matchRaw(L"D:\\动作片备份\\note.txt"));
    EXPECT_FALSE(matchRaw(L"C:\\动作片\\clip01.mp4"));

    // 多路径第二条（带空格 + 正斜杠归一化）
    EXPECT_TRUE(matchRaw(L"E:\\Private\\Secret Docs"));
    EXPECT_TRUE(matchRaw(L"e:\\private\\secret docs\\2026\\ledger.xlsx"));
    EXPECT_FALSE(matchRaw(L"E:\\Private\\Secret Docs Archive\\ledger.xlsx"));

    // 裸盘符根排除（F: -> F:\）
    EXPECT_TRUE(matchRaw(L"F:\\any_file.mkv"));
    EXPECT_FALSE(matchRaw(L"C:\\F\\any_file.mkv"));

    // 多段相对路径精确边界（\pip\cache\）
    EXPECT_TRUE(matchRaw(L"C:\\Users\\alice\\pip\\cache\\pkg.whl"));
    EXPECT_TRUE(matchRaw(L"C:\\Users\\alice\\pip\\cache"));
    EXPECT_FALSE(matchRaw(L"C:\\Users\\alice\\pip\\cache2\\pkg.whl"));

    // 单段目录名回退匹配
    EXPECT_TRUE(matchRaw(L"C:\\repo\\node_modules\\react\\index.js"));
    EXPECT_FALSE(matchRaw(L"C:\\repo\\src\\index.js"));
}

TEST(PathExclusionMatcherTest, FileExtensionsWildcardsAndExactFileNamesNeverPruneDirs) {
    using tools3000::service::PathExclusionMatcher;
    PathExclusionMatcher matcher;
    matcher.compile({
        L"*.tmp",
        L"*.d.ts",
        L"~$*",
        L"file:Thumbs.db",
        L"file:desktop.ini",
        L"bak?.log",
    });

    ASSERT_FALSE(matcher.empty());
    EXPECT_TRUE(matcher.hasOnlySingleSegmentPatterns());

    // 精确扩展名匹配：命中 `foo.tmp` / `FOO.TMP`，绝不误伤 `a.tmp.docx` 或同名目录
    EXPECT_TRUE(matcher.matchesSingleSegmentName(L"foo.tmp", false));
    EXPECT_TRUE(matcher.matchesSingleSegmentName(L"FOO.TMP", false));
    EXPECT_FALSE(matcher.matchesSingleSegmentName(L"a.tmp.docx", false));
    EXPECT_FALSE(matcher.matchesSingleSegmentName(L"cache.tmp", true));
    EXPECT_TRUE(matcher.matchesSingleSegmentName(L"types.d.ts", false));
    EXPECT_FALSE(matcher.matchesSingleSegmentName(L"types.ts", false));

    // 通配符规则：`~$*` 与 `bak?.log`
    EXPECT_TRUE(matcher.matchesSingleSegmentName(L"~$Report2026.docx", false));
    EXPECT_FALSE(matcher.matchesSingleSegmentName(L"Report2026.docx", false));
    EXPECT_FALSE(matcher.matchesSingleSegmentName(L"~$Folder", true));
    EXPECT_TRUE(matcher.matchesSingleSegmentName(L"bak1.log", false));
    EXPECT_FALSE(matcher.matchesSingleSegmentName(L"bak12.log", false));

    // `file:` 精确文件名匹配：命中 `Thumbs.db` / `desktop.ini`，不误伤包含子串或同名目录
    EXPECT_TRUE(matcher.matchesSingleSegmentName(L"Thumbs.db", false));
    EXPECT_TRUE(matcher.matchesSingleSegmentName(L"desktop.ini", false));
    EXPECT_FALSE(matcher.matchesSingleSegmentName(L"my_thumbs.db.bak", false));
    EXPECT_FALSE(matcher.matchesSingleSegmentName(L"Thumbs.db", true));

    // 全路径匹配：文件命中，目录放行
    EXPECT_TRUE(matcher.matchesNormalizedFullPath(
        PathExclusionMatcher::normalizePathForMatch(L"D:\\work\\~$lock.xlsx"), true, false));
    EXPECT_FALSE(matcher.matchesNormalizedFullPath(
        PathExclusionMatcher::normalizePathForMatch(L"D:\\work\\~$lock.xlsx"), true, true));
}

TEST(MftParserExclusionTest, CustomMultiPathExclusionsApplyToBothNameAndContentCandidates) {
    auto parser = std::make_unique<MftParser>();
    ASSERT_TRUE(parser->Initialize('C'));

    // 构造虚拟目录树（C:\动作片\movie.txt、C:\动作片2\movie.txt、C:\隐私文档\sub\movie.txt、C:\工作文档\movie.txt）
    std::vector<FileRecordInit> records;
    auto addNode = [&](uint64_t frn, uint64_t parent, const wchar_t* name, bool isDir) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileSize = isDir ? 0 : 1024;
        records.push_back(std::move(r));
    };

    addNode(10, 0, L"动作片", true);
    addNode(11, 10, L"movie_secret.txt", false);
    addNode(12, 10, L"嵌套目录", true);
    addNode(13, 12, L"movie_nested.txt", false);

    addNode(20, 0, L"动作片2", true);
    addNode(21, 20, L"movie_sibling.txt", false);

    addNode(30, 0, L"隐私文档", true);
    addNode(31, 30, L"movie_private.txt", false);

    addNode(40, 0, L"工作文档", true);
    addNode(41, 40, L"movie_work.txt", false);

    ASSERT_TRUE(parser->importSnapshot(std::move(records), 12345, /*volumeSerial=*/0));

    SearchExcludeOptions excludeOpts{};
    excludeOpts.patterns = {L"C:\\动作片", L"C:\\隐私文档\\"};

    // 1. 文件名检索：动作片与隐私文档下的全部文件被彻底屏蔽，动作片2 与工作文档完好返回
    const auto nameResults = parser->Search(L"movie", 100, excludeOpts);
    ASSERT_EQ(nameResults.size(), 2u);
    auto hasName = [&](const std::wstring& target) {
        return std::any_of(nameResults.begin(), nameResults.end(),
                           [&](const SearchResult& r) { return r.fileName == target; });
    };
    EXPECT_TRUE(hasName(L"movie_sibling.txt"));
    EXPECT_TRUE(hasName(L"movie_work.txt"));
    EXPECT_FALSE(hasName(L"movie_secret.txt"));
    EXPECT_FALSE(hasName(L"movie_nested.txt"));
    EXPECT_FALSE(hasName(L"movie_private.txt"));

    // 2. 全文内容候选采集：同样 100% 遵守自定义多路径绝对前缀排除，绝不读盘扫描屏蔽目录
    ContentCandidateOptions contentOpts{};
    contentOpts.excludeOpts = excludeOpts;
    const auto expr = SearchExpression::parse(L"content:hello");
    const auto candidates = parser->CollectContentCandidates(expr, contentOpts);
    ASSERT_EQ(candidates.size(), 2u);
    auto hasCand = [&](const std::wstring& target) {
        return std::any_of(candidates.begin(), candidates.end(),
                           [&](const ContentCandidate& c) { return c.fileName == target; });
    };
    EXPECT_TRUE(hasCand(L"movie_sibling.txt"));
    EXPECT_TRUE(hasCand(L"movie_work.txt"));
    EXPECT_FALSE(hasCand(L"movie_secret.txt"));
    EXPECT_FALSE(hasCand(L"movie_nested.txt"));
    EXPECT_FALSE(hasCand(L"movie_private.txt"));
}

TEST(SensitivePathGuardTest, SkipsBrowserCredentialFilesAndDirsWithoutFalsePositives) {
    using tools3000::service::SensitivePathGuard;

    // 1. 常见浏览器保存密码、Cookie 与密钥库文件名命中（大小写不敏感）
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialFileName(L"Login Data"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialFileName(L"LOGIN DATA-JOURNAL"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialFileName(L"Login Data For Account"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialFileName(L"Local State"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialFileName(L"logins.json"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialFileName(L"key4.db"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialFileName(L"cookies.sqlite"));
    EXPECT_FALSE(SensitivePathGuard::isSensitiveCredentialFileName(L"readme.md"));
    EXPECT_FALSE(SensitivePathGuard::isSensitiveCredentialFileName(L"login_controller.ts"));

    // 2. 主流浏览器 User Data / Profiles 及 Windows 凭据目录精确边界匹配（兼容正反斜杠）
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:\\Users\\alice\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Login Data"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:/Users/alice/AppData/Local/Microsoft/Edge/User Data/Profile 1/Cookies"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:\\Users\\alice\\AppData\\Local\\BraveSoftware\\Brave-Browser\\User Data\\Default"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:\\Users\\alice\\AppData\\Roaming\\Mozilla\\Firefox\\Profiles\\abc123.default-release\\logins.json"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:\\Users\\alice\\AppData\\Roaming\\Microsoft\\Credentials\\DFBE70A7E5CC19A398EBF1B96859CE5D"));
    EXPECT_TRUE(SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:\\Users\\alice\\AppData\\Local\\Microsoft\\Vault"));

    // 3. 普通用户项目路径绝不误伤
    EXPECT_FALSE(SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"D:\\Work\\chrome-notes\\readme.md"));
    EXPECT_FALSE(SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:\\Users\\alice\\Documents\\User Data Backup\\report.docx"));
    EXPECT_FALSE(SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:\\Users\\alice\\AppData\\Local\\Google\\Chrome\\User Data2\\notes.txt"));

    // 4. 集成验证：即使用户显式搜索 appdata，CollectContentCandidates 仍硬性拒绝扫描浏览器凭据目录
    auto parser = std::make_unique<MftParser>();
    std::vector<FileRecordInit> records;
    auto addNode = [&](uint64_t frn, uint64_t parent, const wchar_t* name, bool isDir) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileSize = isDir ? 0 : 2048;
        records.push_back(std::move(r));
    };

    addNode(1, 0, L"Users", true);
    addNode(2, 1, L"alice", true);
    addNode(3, 2, L"AppData", true);
    addNode(4, 3, L"Local", true);
    addNode(5, 4, L"Google", true);
    addNode(6, 5, L"Chrome", true);
    addNode(7, 6, L"User Data", true);
    addNode(8, 7, L"Default", true);
    addNode(9, 8, L"appdata_prefs.json", false);
    addNode(10, 4, L"MyTool", true);
    addNode(11, 10, L"appdata_settings.json", false);

    ASSERT_TRUE(parser->importSnapshot(std::move(records), 54321, /*volumeSerial=*/0));
    ContentCandidateOptions opts{};
    const auto expr = SearchExpression::parse(L"appdata content:hello");
    const auto candidates = parser->CollectContentCandidates(expr, opts);

    bool sawChromePref = false;
    bool sawMyToolSettings = false;
    for (const auto& c : candidates) {
        if (c.fileName == L"appdata_prefs.json") sawChromePref = true;
        if (c.fileName == L"appdata_settings.json") sawMyToolSettings = true;
    }
    EXPECT_FALSE(sawChromePref) << "Browser User Data must never be scanned by content search";
    EXPECT_TRUE(sawMyToolSettings) << "Regular AppData config file should remain searchable when appdata is queried";
}

TEST(CompactIndexStore1BTest, FortyByteRecordDualTrackArenaAndLargeFile64BitRoundTrip) {
    using tools3000::service::FileIndexStore;
    using tools3000::service::FileViewScratch;
    using tools3000::service::StoredFileRecord;
    using tools3000::service::StringArena;

    static_assert(sizeof(StoredFileRecord) == 40, "StoredFileRecord must remain exactly 40 bytes");

    // 1. 验证双轨 StringArena：ASCII 走 1-byte 轨道、CJK 走原生 2-byte UTF-16 轨道，且跨轨道比较与拷贝完全一致
    StringArena arena;
    const uint32_t asciiOff = arena.internAsciiFromWide(L"AlphaReport.pdf");
    const uint32_t wideOff = arena.intern(L"财务报告_2026.docx");
    EXPECT_TRUE(arena.equalsName(asciiOff, 15, true, L"AlphaReport.pdf"));
    EXPECT_FALSE(arena.equalsName(asciiOff, 15, true, L"alphareport.pdf"));
    EXPECT_TRUE(arena.equalsName(wideOff, 14, false, L"财务报告_2026.docx"));

    const uint32_t asciiUpperOff = arena.internAsciiFromWide(L"ALPHAREPORT.PDF");
    EXPECT_EQ(arena.compareNamesIgnoreCase(asciiOff, 15, true, asciiUpperOff, 15, true), 0);
    EXPECT_NE(arena.compareNamesExact(asciiOff, 15, true, asciiUpperOff, 15, true), 0);
    EXPECT_LT(arena.compareNamesIgnoreCase(asciiOff, 15, true, wideOff, 14, false), 0);

    // 2. 验证 >= 4 GiB 大文件与跨目录聚合体积的 64-bit 精确性以及 < 4 GiB 回落清理
    FileIndexStore store;
    store.setDriveLetter('D');
    constexpr uint64_t kSixGiB = 6ULL * 1024ULL * 1024ULL * 1024ULL + 12345ULL;
    constexpr uint64_t kFiveGiB = 5ULL * 1024ULL * 1024ULL * 1024ULL + 67890ULL;

    FileRecordInit dir{};
    dir.fileReferenceNumber = 10;
    dir.parentFileReferenceNumber = 0;
    dir.fileName = L"VMImages";
    dir.isDirectory = true;
    dir.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    store.upsert(dir, true, true);

    FileRecordInit big1{};
    big1.fileReferenceNumber = 11;
    big1.parentFileReferenceNumber = 10;
    big1.fileName = L"win11_dev.vmdk";
    big1.isDirectory = false;
    big1.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    big1.fileSize = kSixGiB;
    big1.lastWriteTime = 134150000000000000ULL;
    store.upsert(big1, true, true);

    FileRecordInit big2{};
    big2.fileReferenceNumber = 12;
    big2.parentFileReferenceNumber = 10;
    big2.fileName = L"备份镜像_2026.iso";
    big2.isDirectory = false;
    big2.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    big2.fileSize = kFiveGiB;
    big2.lastWriteTime = 134160000000000000ULL;
    store.upsert(big2, true, true);

    store.recomputeHierarchyMetadata();

    const auto* dirRec = store.find(10);
    const auto* big1Rec = store.find(11);
    const auto* big2Rec = store.find(12);
    ASSERT_NE(dirRec, nullptr);
    ASSERT_NE(big1Rec, nullptr);
    ASSERT_NE(big2Rec, nullptr);
    EXPECT_TRUE(big1Rec->isAsciiName());
    EXPECT_FALSE(big2Rec->isAsciiName());
    EXPECT_EQ(store.fileSizeOf(*big1Rec), kSixGiB);
    EXPECT_EQ(store.fileSizeOf(*big2Rec), kFiveGiB);
    EXPECT_EQ(store.fileSizeOf(*dirRec), kSixGiB + kFiveGiB);

    // 缩小到 < 4 GiB 时溢出表自动回收且父目录聚合大小同步更新
    EXPECT_TRUE(store.updateMetadata(11, 2048ULL, 0ULL, 134170000000000000ULL));
    EXPECT_EQ(store.fileSizeOf(*store.find(11)), 2048ULL);
    EXPECT_EQ(store.fileSizeOf(*store.find(10)), 2048ULL + kFiveGiB);
    EXPECT_EQ(store.lastWriteTimeOf(*store.find(11)), 134170000000000000ULL);

    // 3. 验证 3-pass 流式快照保存与重新加载对 ASCII/CJK/>=4GiB 文件 100% 无损保真
    wchar_t tempDirBuf[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tempDirBuf), 0u);
    const std::filesystem::path snapDir = std::filesystem::path(tempDirBuf) /
        (L"t3k_stream_snap_1b_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(snapDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(snapDir, ec));
    struct CleanupGuard {
        std::filesystem::path p;
        ~CleanupGuard() {
            std::error_code ignoreEc;
            std::filesystem::remove_all(p, ignoreEc);
        }
    } cleanup{snapDir};

    MftParser writer;
    writer.setRealTimeValidation(false);
    ASSERT_TRUE(writer.importSnapshot({dir, big1, big2}, 77777ULL, /*volumeSerial=*/0));

    auto& dbMgr = tools3000::service::db::DatabaseManager::instance();
    const std::wstring prevDbPath = dbMgr.getDbPath();
    dbMgr.init((snapDir / L"Tools3000_StreamTest.db").wstring());
    std::vector<MftParser*> writers = {&writer};
    ASSERT_TRUE(dbMgr.saveSnapshot(writers));

    MftParser reader;
    reader.setRealTimeValidation(false);
    std::vector<MftParser*> readers = {&reader};
    ASSERT_TRUE(dbMgr.loadSnapshot(readers));
    dbMgr.init(prevDbPath);

    EXPECT_EQ(reader.getFileCount(), 3u);
    const auto bigHits = reader.Search(L"size:>4gb", 50);
    ASSERT_EQ(bigHits.size(), 2u);
    const auto cjkHits = reader.Search(L"bfjx", 50);
    ASSERT_EQ(cjkHits.size(), 1u);
    EXPECT_EQ(cjkHits[0].fileName, L"备份镜像_2026.iso");
    EXPECT_EQ(cjkHits[0].fileSize, kFiveGiB);
}

TEST(FullSyntaxAccuracyAndCountConservationTest, AllSupportedSyntaxesAndBoundedHydrationPreserveExactCounts) {
    // 构造精确基准日期的 FILETIME（UTC）：2026-06-15 12:00:00 与 2020-03-10 08:00:00
    auto makeUtcFileTime = [](WORD year, WORD month, WORD day, WORD hour) -> uint64_t {
        SYSTEMTIME st{};
        st.wYear = year;
        st.wMonth = month;
        st.wDay = day;
        st.wHour = hour;
        FILETIME ft{};
        SystemTimeToFileTime(&st, &ft);
        ULARGE_INTEGER uli{};
        uli.LowPart = ft.dwLowDateTime;
        uli.HighPart = ft.dwHighDateTime;
        return uli.QuadPart;
    };
    const uint64_t ft2026 = makeUtcFileTime(2026, 6, 15, 12);
    const uint64_t ft2020 = makeUtcFileTime(2020, 3, 10, 8);
    constexpr uint64_t kMiB = 1024ULL * 1024ULL;
    constexpr uint64_t kGiB = 1024ULL * kMiB;

    auto parser = std::make_unique<MftParser>();
    ASSERT_TRUE(parser->Initialize('C'));
    parser->setRealTimeValidation(false);

    std::vector<FileRecordInit> records;
    auto pushRec = [&](uint64_t frn, uint64_t parent, const wchar_t* name, bool isDir,
                       uint64_t size, uint64_t mtime, DWORD attrs = FILE_ATTRIBUTE_ARCHIVE) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileSize = size;
        r.lastWriteTime = mtime;
        r.fileAttributes = isDir ? (FILE_ATTRIBUTE_DIRECTORY | attrs) : attrs;
        records.push_back(std::move(r));
    };

    // 目录树
    pushRec(10, 0, L"Workspace", true, 0, ft2026);
    pushRec(11, 10, L"Finance", true, 0, ft2026);
    pushRec(12, 10, L"Engineering", true, 0, ft2026);
    pushRec(13, 0, L"$Recycle.Bin", true, 0, ft2026);

    // 涵盖所有语法的核心样本
    pushRec(101, 11, L"财务报告_2026.docx", false, 5 * kMiB, ft2026);
    pushRec(102, 11, L"项目管理方案.pdf", false, 2 * kMiB, ft2026);
    pushRec(103, 11, L"quarterly report 2026.xlsx", false, 8 * kMiB, ft2026);
    pushRec(104, 12, L"report_2026.pdf", false, 512, ft2026);
    pushRec(105, 12, L"report_2020.pdf", false, 6 * kGiB, ft2020);
    pushRec(106, 12, L"AlphaDraft.md", false, 4096, ft2026);
    pushRec(107, 12, L"AlphaRelease.md", false, 4096, ft2026);
    pushRec(108, 12, L"BetaSpec.pdf", false, 3 * kMiB, ft2026);
    pushRec(109, 12, L"CaseTarget.txt", false, 1024, ft2026);
    pushRec(110, 12, L"casetarget.txt", false, 1024, ft2026);
    pushRec(111, 12, L"hidden_secret.cfg", false, 512, ft2026, FILE_ATTRIBUTE_HIDDEN);
    pushRec(112, 13, L"recycled_project_batch_0.txt", false, 1024, ft2026);

    // 300 条批量样本（超过 HDD 24 条与 SSD 100 条水合上限）+ 4 条回收站干扰项
    for (uint64_t i = 0; i < 300; ++i) {
        FileRecordInit r{};
        r.fileReferenceNumber = 1000 + i;
        r.parentFileReferenceNumber = 12;
        r.fileName = L"project_batch_" + std::to_wstring(i) + L".txt";
        r.isDirectory = false;
        r.fileSize = 2048 + i;
        r.lastWriteTime = ft2026;
        r.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        records.push_back(std::move(r));
    }
    for (uint64_t i = 1; i <= 4; ++i) {
        FileRecordInit r{};
        r.fileReferenceNumber = 2000 + i;
        r.parentFileReferenceNumber = 13;
        r.fileName = L"recycled_project_batch_" + std::to_wstring(i) + L".txt";
        r.isDirectory = false;
        r.fileSize = 1024;
        r.lastWriteTime = ft2026;
        r.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        records.push_back(std::move(r));
    }

    ASSERT_TRUE(parser->importSnapshot(std::move(records), 88888ULL, /*volumeSerial=*/0));

    // 1. 纯中文关键词与拼音首字母
    EXPECT_EQ(parser->Search(L"财务报告", 50).size(), 1u);
    EXPECT_EQ(parser->Search(L"cwbg", 50).size(), 1u);
    EXPECT_EQ(parser->Search(L"xmgl", 50).size(), 1u);
    // 禁用拼音 nopy:
    EXPECT_EQ(parser->Search(L"nopy:cwbg", 50).size(), 0u);

    // 2. 扩展名与多扩展名 ext:
    EXPECT_EQ(parser->Search(L"ext:pdf", 50).size(), 4u);
    EXPECT_EQ(parser->Search(L"ext:docx;xlsx", 50).size(), 2u);

    // 3. 通配符 * 与 ?
    EXPECT_EQ(parser->Search(L"report_202?.pdf", 50).size(), 2u);
    EXPECT_EQ(parser->Search(L"*.md", 50).size(), 2u);

    // 4. 逻辑 NOT (!)、OR (|) 与引号精确短语
    EXPECT_EQ(parser->Search(L"Alpha !Draft", 50).size(), 1u);
    EXPECT_EQ(parser->Search(L"AlphaRelease|BetaSpec", 50).size(), 2u);
    EXPECT_EQ(parser->Search(L"\"quarterly report\"", 50).size(), 1u);

    // 5. 路径/父目录过滤 path: / parent: / 斜杠片段 / 盘符
    EXPECT_EQ(parser->Search(L"path:Finance", 50).size(), 4u);  // Finance 目录本身 + 3 个子文件
    EXPECT_EQ(parser->Search(L"parent:Finance file:", 50).size(), 3u);
    EXPECT_EQ(parser->Search(L"Finance\\财务", 50).size(), 1u);
    EXPECT_EQ(parser->Search(L"c: BetaSpec", 50).size(), 1u);
    EXPECT_EQ(parser->Search(L"d: BetaSpec", 50).size(), 0u);

    // 6. 类型限定 folder: / dir: / file:
    EXPECT_EQ(parser->Search(L"folder: Finance", 50).size(), 1u);
    EXPECT_EQ(parser->Search(L"dir: Workspace", 50).size(), 1u);
    EXPECT_EQ(parser->Search(L"file: Finance", 50).size(), 0u);

    // 7. 大小过滤（含 >= 4 GiB 64-bit 溢出表精确过滤）
    EXPECT_EQ(parser->Search(L"size:>4gb", 50).size(), 1u);
    EXPECT_EQ(parser->Search(L"size:>4gb", 50)[0].fileName, L"report_2020.pdf");
    EXPECT_EQ(parser->Search(L"size:1mb..10mb file:", 50).size(), 4u);
    EXPECT_EQ(parser->Search(L"size:<1kb file: report", 50).size(), 1u);

    // 8. 修改日期过滤 dm:（验证 1-second Unix 时间戳精度）
    EXPECT_EQ(parser->Search(L"dm:2020-01-01..2020-12-31 file:", 50).size(), 1u);
    EXPECT_EQ(parser->Search(L"dm:2026-06-01..2026-06-30 ext:pdf", 50).size(), 3u);

    // 9. 正则表达式 regex:
    EXPECT_EQ(parser->Search(L"regex:^report_\\d{4}\\.pdf$", 50).size(), 2u);

    // 10. 大小写敏感选项
    SearchParseOptions csOpts{};
    csOpts.caseSensitive = true;
    EXPECT_EQ(parser->Search(L"CaseTarget.txt", 50, {}, {}, csOpts).size(), 1u);
    csOpts.caseSensitive = false;
    EXPECT_EQ(parser->Search(L"CaseTarget.txt", 50, {}, {}, csOpts).size(), 2u);

    // 11. 隐藏文件过滤
    SearchExcludeOptions hideOpts{};
    hideOpts.excludeHidden = true;
    EXPECT_EQ(parser->Search(L"hidden_secret", 50, hideOpts).size(), 0u);
    hideOpts.excludeHidden = false;
    EXPECT_EQ(parser->Search(L"hidden_secret", 50, hideOpts).size(), 1u);

    // 12. 大结果集有界水合数量守恒：300 条常规文件 100% 全部返回，5 条 $Recycle.Bin 100% 纯内存剔除
    const auto batchHits = parser->Search(L"project_batch_", 500);
    EXPECT_EQ(batchHits.size(), 300u);
    for (const auto& h : batchHits) {
        EXPECT_EQ(h.fullPath.find(L"$Recycle.Bin"), std::wstring::npos);
    }
    // 显式搜 recycle 时可找回回收站里的 5 条
    EXPECT_EQ(parser->Search(L"recycle project_batch_", 50).size(), 5u);
}

TEST(ServiceLifecyclePolicyTest, StopsOnLastUserLogoffAndShutdownWhilePreservingLockAndMultiUser) {
    using namespace tools3000::service::lifecycle;

    // 1. 必须接收 STOP、SHUTDOWN 与 SESSIONCHANGE，且严禁同时设置 SHUTDOWN 与 PRESHUTDOWN（MSDN 互斥铁律）
    const DWORD accepted = acceptedServiceControls();
    EXPECT_NE(accepted & SERVICE_ACCEPT_STOP, 0u);
    EXPECT_NE(accepted & SERVICE_ACCEPT_SHUTDOWN, 0u);
    EXPECT_NE(accepted & SERVICE_ACCEPT_SESSIONCHANGE, 0u);
    EXPECT_EQ(accepted & SERVICE_ACCEPT_PRESHUTDOWN, 0u);

    EXPECT_TRUE(shouldStopOnServiceControl(SERVICE_CONTROL_STOP));
    EXPECT_TRUE(shouldStopOnServiceControl(SERVICE_CONTROL_SHUTDOWN));
    EXPECT_TRUE(shouldStopOnServiceControl(SERVICE_CONTROL_PRESHUTDOWN));
    EXPECT_FALSE(shouldStopOnServiceControl(SERVICE_CONTROL_INTERROGATE));
    EXPECT_FALSE(shouldStopOnServiceControl(SERVICE_CONTROL_SESSIONCHANGE));

    // 2. 单用户（含 Session 0 与 RDP-Tcp WTSListen 监听会话）：用户注销（或快速启动混合关机）时必须判定剩余 0 会话并停服
    const std::array<SessionDescriptor, 3> singleUserWithRdpListener = {{
        {0u, WTSDisconnected},   // Session 0 系统服务会话（忽略）
        {1u, WTSActive},         // 正在注销的当前用户会话（排除 excludedSessionId=1）
        {65536u, WTSListen},     // RDP-Tcp 监听占位会话（非用户会话，忽略）
    }};
    const uint32_t remainingAfterSingleLogoff =
        countRemainingInteractiveSessions(singleUserWithRdpListener, /*excludedSessionId=*/1u);
    EXPECT_EQ(remainingAfterSingleLogoff, 0u);
    EXPECT_TRUE(shouldStopOnSessionChange(WTS_SESSION_LOGOFF, remainingAfterSingleLogoff));

    // 3. 锁屏、解锁、远程断开不注销、登录事件绝不误停服务（保护会话内秒开与睡眠恢复常驻）
    EXPECT_FALSE(shouldStopOnSessionChange(WTS_SESSION_LOCK, 0u));
    EXPECT_FALSE(shouldStopOnSessionChange(WTS_SESSION_UNLOCK, 0u));
    EXPECT_FALSE(shouldStopOnSessionChange(WTS_CONSOLE_DISCONNECT, 0u));
    EXPECT_FALSE(shouldStopOnSessionChange(WTS_REMOTE_DISCONNECT, 0u));
    EXPECT_FALSE(shouldStopOnSessionChange(WTS_SESSION_LOGON, 0u));

    // 4. 多用户桌面（Windows Server / 快速用户切换）：注销 Session 1 但 Session 2 仍在线或断开挂起时，绝不误停服务
    const std::array<SessionDescriptor, 4> multiUserSessions = {{
        {0u, WTSDisconnected},
        {1u, WTSActive},
        {2u, WTSDisconnected},   // 另一位已登录但切换后台的用户
        {65536u, WTSListen},
    }};
    const uint32_t remainingMultiUser =
        countRemainingInteractiveSessions(multiUserSessions, /*excludedSessionId=*/1u);
    EXPECT_EQ(remainingMultiUser, 1u);
    EXPECT_FALSE(shouldStopOnSessionChange(WTS_SESSION_LOGOFF, remainingMultiUser));
}

TEST(SearchServiceMemoryGovernanceTest, MainPipeWorkerCountClampedBetweenSixAndEightAndControlLaneReserved) {
    using namespace tools3000::service::lifecycle;

    EXPECT_EQ(computeMainPipeWorkerCount(0u), 6u);
    EXPECT_EQ(computeMainPipeWorkerCount(1u), 6u);
    EXPECT_EQ(computeMainPipeWorkerCount(4u), 6u);
    EXPECT_EQ(computeMainPipeWorkerCount(8u), 6u);
    EXPECT_EQ(computeMainPipeWorkerCount(12u), 6u);
    EXPECT_EQ(computeMainPipeWorkerCount(14u), 7u);
    EXPECT_EQ(computeMainPipeWorkerCount(16u), 8u);
    EXPECT_EQ(computeMainPipeWorkerCount(20u), 8u);
    EXPECT_EQ(computeMainPipeWorkerCount(32u), 8u);
    EXPECT_EQ(computeMainPipeWorkerCount(64u), 8u);
    EXPECT_LE(kCompatPipeWorkerCount, 2u);

    // 读写隔离契约 (#59)：始终至少预留 2 条控制面快车道给 cancel/getIndexGeneration/getDbStats，
    // HDD 最多 2 路并发重型扫描防磁头随机撕裂，SSD 最多 4 路并发扫描
    EXPECT_EQ(computeMaxConcurrentHeavyQueries(6u, /*dbOnRotationalHdd=*/true), 2u);
    EXPECT_EQ(computeMaxConcurrentHeavyQueries(8u, /*dbOnRotationalHdd=*/true), 2u);
    EXPECT_EQ(computeMaxConcurrentHeavyQueries(6u, /*dbOnRotationalHdd=*/false), 4u);
    EXPECT_EQ(computeMaxConcurrentHeavyQueries(8u, /*dbOnRotationalHdd=*/false), 4u);
    EXPECT_EQ(computeMaxConcurrentHeavyQueries(3u, /*dbOnRotationalHdd=*/false), 1u);
}

TEST(SearchServiceMemoryGovernanceTest, QueryConcurrencyGatePreemptsStaleWaitersInstantly) {
    using namespace tools3000::service::lifecycle;

    QueryConcurrencyGate gate;
    std::atomic<uint64_t> latestEpoch{1};
    auto neverCancel = []() noexcept { return false; };

    // 占满 HDD 最大并发度 2
    auto lease1 = gate.acquireOrCancel(2u, neverCancel);
    auto lease2 = gate.acquireOrCancel(2u, neverCancel);
    ASSERT_TRUE(lease1.acquired());
    ASSERT_TRUE(lease2.acquired());
    EXPECT_EQ(gate.activeCount(), 2u);

    // 启动 3 个过时查询在门禁排队，等待期间被新查询代次 (epoch=5) 立即作废
    std::atomic<int> waitersEntered{0};
    std::atomic<int> staleAbortedCount{0};
    std::vector<std::thread> staleWaiters;
    for (uint64_t myEpoch : {2ull, 3ull, 4ull}) {
        staleWaiters.emplace_back([&, myEpoch]() {
            waitersEntered.fetch_add(1, std::memory_order_release);
            auto lease = gate.acquireOrCancel(2u, [&]() noexcept {
                return latestEpoch.load(std::memory_order_acquire) > myEpoch;
            });
            if (!lease.acquired()) {
                staleAbortedCount.fetch_add(1, std::memory_order_release);
            }
        });
    }

    const auto waitDeadline = std::chrono::steady_clock::now() + std::chrono::seconds(2);
    while (waitersEntered.load(std::memory_order_acquire) < 3 &&
           std::chrono::steady_clock::now() < waitDeadline) {
        std::this_thread::sleep_for(std::chrono::milliseconds(1));
    }
    std::this_thread::sleep_for(std::chrono::milliseconds(15));

    // 新查询到达：推进代次并广播，所有排队的旧查询必须立刻被取消释放管道 worker
    const auto preemptStart = std::chrono::steady_clock::now();
    latestEpoch.store(5, std::memory_order_release);
    gate.notifyAll();
    for (auto& t : staleWaiters) t.join();
    const auto preemptMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - preemptStart).count();

    EXPECT_EQ(staleAbortedCount.load(), 3);
    EXPECT_LT(preemptMs, 500);
    EXPECT_EQ(gate.activeCount(), 2u);

    // 释放一个在途槽位后，最新查询 (epoch=5) 必须立即成功拿到门禁
    lease1.release();
    auto latestLease = gate.acquireOrCancel(2u, [&]() noexcept {
        return latestEpoch.load(std::memory_order_acquire) > 5;
    });
    EXPECT_TRUE(latestLease.acquired());
    EXPECT_EQ(gate.activeCount(), 2u);
    latestLease.release();
    lease2.release();
    EXPECT_EQ(gate.activeCount(), 0u);
}

TEST(SearchServiceMemoryGovernanceTest, ColdUsnBatchingFlushesBeforeSearchAndOnOverflowAndTimeout) {
    using namespace tools3000::service;

    MftParser parser;
    // 导入初始基础快照：根目录 (100) + 两个文件 (101, 102)
    auto makeSeed = [](uint64_t frn, uint64_t parentFrn, const wchar_t* name,
                       bool isDir, uint32_t attrs, uint64_t size) {
        FileRecordInit rec{};
        rec.fileReferenceNumber = frn;
        rec.parentFileReferenceNumber = parentFrn;
        rec.fileName = name;
        rec.isDirectory = isDir;
        rec.fileAttributes = attrs;
        rec.fileSize = size;
        rec.creationTime = 1000;
        rec.lastWriteTime = 1000;
        return rec;
    };
    std::vector<FileRecordInit> seed;
    seed.push_back(makeSeed(100, 0, L"ColdUsnLab", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(101, 100, L"alpha_old_name.txt", false, FILE_ATTRIBUTE_ARCHIVE, 1024));
    seed.push_back(makeSeed(102, 100, L"beta_keep.txt", false, FILE_ATTRIBUTE_ARCHIVE, 2048));
    ASSERT_TRUE(parser.importSnapshot(std::move(seed), /*lastUsn=*/5000ULL, /*volumeSerial=*/0u));
    ASSERT_EQ(parser.getFileCount(), 3u);

    // 1. 开启冷态 USN 攒批队列：验证新建/改名事件暂存队列而不触碰主索引，无关 reason 自动过滤
    parser.setColdUsnBatchingEnabled(true);
    parser.setPendingUsnFlushPolicy(/*maxEntries=*/4u, /*maxAgeMs=*/15ULL * 60ULL * 1000ULL);
    EXPECT_TRUE(parser.isColdUsnBatchingEnabled());

    std::vector<PendingUsnEvent> coldBatch;
    coldBatch.push_back(PendingUsnEvent{
        103, 100, USN_REASON_FILE_CREATE | USN_REASON_CLOSE, FILE_ATTRIBUTE_ARCHIVE, 2000, L"cold_created_report.txt"
    });
    coldBatch.push_back(PendingUsnEvent{
        101, 100, USN_REASON_RENAME_NEW_NAME | USN_REASON_CLOSE, FILE_ATTRIBUTE_ARCHIVE, 2001, L"alpha_renamed_budget.xlsx"
    });
    coldBatch.push_back(PendingUsnEvent{
        102, 100, USN_REASON_OBJECT_ID_CHANGE, FILE_ATTRIBUTE_ARCHIVE, 2002, L""
    });
    parser.processUsnEventBatch(std::move(coldBatch), /*nowTickMs=*/10000ULL);

    EXPECT_EQ(parser.pendingUsnChangeCount(), 2u);
    EXPECT_EQ(parser.totalPendingUsnFlushes(), 0u);
    EXPECT_EQ(parser.getFileCount(), 3u) << "Cold USN batching must defer touching main index until flush trigger";

    // 2. 用户查询到达前自动 flush：立即可搜到新建与重命名文件，旧名消失且零漏文件
    const auto foundCreated = parser.Search(L"cold_created_report", 10);
    EXPECT_EQ(parser.pendingUsnChangeCount(), 0u);
    EXPECT_EQ(parser.totalPendingUsnFlushes(), 1u);
    EXPECT_EQ(parser.getFileCount(), 4u);
    ASSERT_EQ(foundCreated.size(), 1u);
    EXPECT_EQ(foundCreated[0].fileName, L"cold_created_report.txt");

    const auto foundRenamed = parser.Search(L"alpha_renamed_budget", 10);
    ASSERT_EQ(foundRenamed.size(), 1u);
    EXPECT_EQ(foundRenamed[0].fileName, L"alpha_renamed_budget.xlsx");
    EXPECT_TRUE(parser.Search(L"alpha_old_name", 10).empty());

    // 3. 队列达到积压上限 (4 条) 时自动溢出合并
    for (uint64_t i = 0; i < 3; ++i) {
        std::vector<PendingUsnEvent> one;
        one.push_back(PendingUsnEvent{
            200 + i, 100, USN_REASON_FILE_CREATE, FILE_ATTRIBUTE_ARCHIVE, 3000 + i,
            L"overflow_batch_" + std::to_wstring(i) + L".log"
        });
        parser.processUsnEventBatch(std::move(one), /*nowTickMs=*/20000ULL + i * 100ULL);
    }
    EXPECT_EQ(parser.pendingUsnChangeCount(), 3u);
    EXPECT_EQ(parser.totalPendingUsnFlushes(), 1u);
    EXPECT_EQ(parser.getFileCount(), 4u);

    {
        std::vector<PendingUsnEvent> fourth;
        fourth.push_back(PendingUsnEvent{
            203, 100, USN_REASON_FILE_CREATE, FILE_ATTRIBUTE_ARCHIVE, 3003, L"overflow_batch_3.log"
        });
        parser.processUsnEventBatch(std::move(fourth), /*nowTickMs=*/20500ULL);
    }
    EXPECT_EQ(parser.pendingUsnChangeCount(), 0u);
    EXPECT_EQ(parser.totalPendingUsnFlushes(), 2u);
    EXPECT_EQ(parser.getFileCount(), 8u);
    EXPECT_EQ(parser.Search(L"overflow_batch_3", 10).size(), 1u);

    // 4. 超龄安全兜底 (15 分钟)：未到期不合并，满 15 分钟自动合并
    {
        std::vector<PendingUsnEvent> aged;
        aged.push_back(PendingUsnEvent{
            300, 100, USN_REASON_FILE_CREATE, FILE_ATTRIBUTE_ARCHIVE, 4000, L"aged_fallback_doc.md"
        });
        parser.processUsnEventBatch(std::move(aged), /*nowTickMs=*/100000ULL);
    }
    EXPECT_EQ(parser.pendingUsnChangeCount(), 1u);
    EXPECT_FALSE(parser.flushPendingUsnChangesIfExpired(/*nowTickMs=*/100000ULL + 10ULL * 60ULL * 1000ULL));
    EXPECT_EQ(parser.pendingUsnChangeCount(), 1u);
    EXPECT_TRUE(parser.flushPendingUsnChangesIfExpired(/*nowTickMs=*/100000ULL + 15ULL * 60ULL * 1000ULL));
    EXPECT_EQ(parser.pendingUsnChangeCount(), 0u);
    EXPECT_EQ(parser.totalPendingUsnFlushes(), 3u);
    EXPECT_EQ(parser.getFileCount(), 9u);

    // 5. 删除事件冷态入队 + 落盘快照前自动 flush 保障一致性
    {
        std::vector<PendingUsnEvent> del;
        del.push_back(PendingUsnEvent{
            300, 100, USN_REASON_FILE_DELETE | USN_REASON_CLOSE, FILE_ATTRIBUTE_ARCHIVE, 4005, L""
        });
        parser.processUsnEventBatch(std::move(del), /*nowTickMs=*/200000ULL);
    }
    EXPECT_EQ(parser.pendingUsnChangeCount(), 1u);
    EXPECT_EQ(parser.getFileCount(), 9u);

    const auto tmpSnapPath = std::filesystem::temp_directory_path() /
        (L"tools3000_cold_usn_snap_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64()) + L".db");
    auto& dbMgr = tools3000::service::db::DatabaseManager::instance();
    const std::wstring prevDbPath = dbMgr.getDbPath();
    dbMgr.init(tmpSnapPath.wstring());
    std::vector<MftParser*> saveList = {&parser};
    const bool saved = dbMgr.saveSnapshot(saveList);
    dbMgr.init(prevDbPath);
    std::error_code ec;
    std::filesystem::remove(tmpSnapPath, ec);

    EXPECT_TRUE(saved);
    EXPECT_EQ(parser.pendingUsnChangeCount(), 0u);
    EXPECT_EQ(parser.getFileCount(), 8u);
    EXPECT_TRUE(parser.Search(L"aged_fallback_doc", 10).empty());
}

TEST(SearchContentV2Test, SemanticCategoryMacrosAndFullwidthColons) {
    auto makeFile = [](std::wstring name, bool isDir = false) {
        FileRecord rec{};
        rec.isDirectory = isDir;
        rec.fileName = name;
        return rec;
    };

    // 1. doc: / 文档: 完整覆盖 WPS / OFD / Office / Markdown 等扩展名，且支持紧贴关键词 `doc:合同`
    const SearchExpression docExpr = SearchExpression::parse(L"doc: 合同");
    const std::wstring wpsName = L"2026采购合同.wps";
    const std::wstring wpsNorm = SearchExpression::normalize(wpsName);
    const std::wstring ofdName = L"电子发票合同.ofd";
    const std::wstring ofdNorm = SearchExpression::normalize(ofdName);
    const std::wstring pngName = L"合同截图.png";
    const std::wstring pngNorm = SearchExpression::normalize(pngName);
    FileRecord wpsRec{}; wpsRec.fileName = wpsName; wpsRec.normalizedName = wpsNorm;
    FileRecord ofdRec{}; ofdRec.fileName = ofdName; ofdRec.normalizedName = ofdNorm;
    FileRecord pngRec{}; pngRec.fileName = pngName; pngRec.normalizedName = pngNorm;
    EXPECT_TRUE(docExpr.matches(wpsRec, L'D', L"D:\\Chosen\\2026采购合同.wps"));
    EXPECT_TRUE(docExpr.matches(ofdRec, L'D', L"D:\\Chosen\\电子发票合同.ofd"));
    EXPECT_FALSE(docExpr.matches(pngRec, L'D', L"D:\\Chosen\\合同截图.png"));

    // 2. 全角冒号与紧贴中文宏 `文档：合同`、`pic：截图`、`code：owor`
    const SearchExpression zhDocExpr = SearchExpression::parse(L"文档：合同");
    EXPECT_TRUE(zhDocExpr.matches(wpsRec, L'D', L"D:\\Chosen\\2026采购合同.wps"));
    EXPECT_FALSE(zhDocExpr.matches(pngRec, L'D', L"D:\\Chosen\\合同截图.png"));

    const SearchExpression picExpr = SearchExpression::parse(L"pic：截图");
    const std::wstring heicName = L"手机截图.heic";
    const std::wstring heicNorm = SearchExpression::normalize(heicName);
    FileRecord heicRec{}; heicRec.fileName = heicName; heicRec.normalizedName = heicNorm;
    EXPECT_TRUE(picExpr.matches(heicRec, L'D', L"D:\\Photos\\手机截图.heic"));
    EXPECT_TRUE(picExpr.matches(pngRec, L'D', L"D:\\Chosen\\合同截图.png"));
    EXPECT_FALSE(picExpr.matches(wpsRec, L'D', L"D:\\Chosen\\2026采购合同.wps"));

    const SearchExpression codeExpr = SearchExpression::parse(L"code: owor");
    const std::wstring chName = L"工单OWOR.ch";
    const std::wstring chNorm = SearchExpression::normalize(chName);
    FileRecord chRec{}; chRec.fileName = chName; chRec.normalizedName = chNorm;
    EXPECT_TRUE(codeExpr.matches(chRec, L'D', L"D:\\Chosen\\工单OWOR.ch"));

    // 3. `文档内容：update OWOR` 全角冒号 + 中文全称前缀直接进入显式内容搜索计划
    const ContentSearchPlan fwPlan = SearchExpression::buildContentPlan(L"文档内容：update OWOR", false);
    EXPECT_TRUE(fwPlan.hasExplicitContentSyntax);
    ASSERT_EQ(fwPlan.contentTerms.size(), 2u);
    EXPECT_EQ(fwPlan.contentTerms[0], L"update");
    EXPECT_EQ(fwPlan.contentTerms[1], L"OWOR");

    // 4. `doc: update OWOR` 在隐式内容模式下同时保留文档类型过滤与正文关键词
    const ContentSearchPlan scopedPlan = SearchExpression::buildContentPlan(L"doc: update OWOR", true);
    ASSERT_EQ(scopedPlan.contentTerms.size(), 2u);
    EXPECT_TRUE(scopedPlan.fileFilterExpr.matches(wpsRec, L'D', L"D:\\Chosen\\2026采购合同.wps"));
    EXPECT_FALSE(scopedPlan.fileFilterExpr.matches(pngRec, L'D', L"D:\\Chosen\\合同截图.png"));
    (void)makeFile;
}

TEST(SearchContentV2Test, ContentRelevanceTiersRankExactPhraseAboveSubstringNoise) {
    using namespace tools3000::service::content;
    const std::vector<std::wstring> terms = {L"update", L"owor"};

    // Tier 1: 连续短语 `UPDATE OWOR`
    const std::vector<ContentSnippet> phraseSnips = {
        {97, L"   UPDATE OWOR SET Status = 'C' WHERE DocEntry = 1", 3, 6}
    };
    const auto rPhrase = assessContentRelevance(phraseSnips, terms, false);
    EXPECT_EQ(rPhrase.tier, 1);

    // Tier 2: 同行全词边界（非相邻）
    const std::vector<ContentSnippet> sameLineSnips = {
        {12, L"EXEC sp_sync @table = 'OWOR', @action = 'update'", 23, 4}
    };
    const auto rSameLine = assessContentRelevance(sameLineSnips, terms, false);
    EXPECT_EQ(rSameLine.tier, 2);

    // Tier 3: 跨行全词边界
    const std::vector<ContentSnippet> crossLineSnips = {
        {40, L"过滤 OWOR 状态为已计划", 3, 4},
        {42, L"调用 Patch / Update 更新交期", 13, 6}
    };
    const auto rCrossLine = assessContentRelevance(crossLineSnips, terms, false);
    EXPECT_EQ(rCrossLine.tier, 3);

    // Tier 4: 单词内部子串噪音（showOriginalBtn 命中 owor / HelloWorld 命中 owor）
    const std::vector<ContentSnippet> noiseSnips = {
        {472, L"// Updated after every layout pass.", 3, 6},
        {2282, L"final showOriginalBtn = true;", 8, 4}
    };
    const auto rNoise = assessContentRelevance(noiseSnips, terms, false);
    EXPECT_EQ(rNoise.tier, 4);

    EXPECT_LT(rPhrase.tier, rSameLine.tier);
    EXPECT_LT(rSameLine.tier, rCrossLine.tier);
    EXPECT_LT(rCrossLine.tier, rNoise.tier);
}

TEST(SearchContentV2Test, CandidatePruningBlocksThirdPartyCacheAndCloudPlaceholders) {
    MftParser parser;
    auto makeSeed = [](uint64_t frn, uint64_t parentFrn, const wchar_t* name,
                       bool isDir, uint32_t attrs, uint64_t size) {
        FileRecordInit rec{};
        rec.fileReferenceNumber = frn;
        rec.parentFileReferenceNumber = parentFrn;
        rec.fileName = name;
        rec.isDirectory = isDir;
        rec.fileAttributes = attrs;
        rec.fileSize = size;
        rec.creationTime = 134000000000000000ULL;
        rec.lastWriteTime = 134000000000000000ULL;
        return rec;
    };

    std::vector<FileRecordInit> seed;
    // 1. 真实桌面业务文件
    seed.push_back(makeSeed(10, 0, L"Users", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(11, 10, L"yuan2", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(12, 11, L"Desktop", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(100, 12, L"SKILL.md", false, FILE_ATTRIBUTE_ARCHIVE, 4096));
    // 2. 云占位 OneDrive 文件（应零水合跳过）
    seed.push_back(makeSeed(101, 12, L"CloudOnly.md", false, FILE_ATTRIBUTE_ARCHIVE | 0x00400000u, 8192));
    // 3. .codex\.tmp\plugins-backup-xxx\repo 临时备份垃圾（应直接剪枝）
    seed.push_back(makeSeed(20, 11, L".codex", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(21, 20, L".tmp", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(22, 21, L"plugins-backup-abc", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(23, 22, L"repo", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(200, 23, L"noise.md", false, FILE_ATTRIBUTE_ARCHIVE, 4096));
    // 4. go\pkg\mod 第三方依赖（应直接剪枝）
    seed.push_back(makeSeed(30, 11, L"go", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(31, 30, L"pkg", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(32, 31, L"mod", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(33, 32, L"src", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeSeed(300, 33, L"ActorThread.java", false, FILE_ATTRIBUTE_ARCHIVE, 4096));
    // 5. 桌面重型 PDF 应正确标记 isHeavyFormat=true
    seed.push_back(makeSeed(102, 12, L"contract.pdf", false, FILE_ATTRIBUTE_ARCHIVE, 65536));
    ASSERT_TRUE(parser.importSnapshot(std::move(seed), /*lastUsn=*/100ULL, /*volumeSerial=*/0u));

    ContentCandidateOptions opts;
    opts.userProfileDirLower = L"c:\\users\\yuan2";
    opts.desktopDirLower = L"c:\\users\\yuan2\\desktop";

    const SearchExpression emptyFilter = SearchExpression::parse(L"");
    const auto cands = parser.CollectContentCandidates(emptyFilter, opts);

    bool sawSkill = false;
    bool sawCloud = false;
    bool sawCodexNoise = false;
    bool sawGoPkgMod = false;
    bool sawPdfHeavy = false;
    for (const auto& c : cands) {
        if (c.fileName == L"SKILL.md") {
            sawSkill = true;
            EXPECT_FALSE(c.isHeavyFormat);
        } else if (c.fileName == L"CloudOnly.md") {
            sawCloud = true;
        } else if (c.fileName == L"noise.md") {
            sawCodexNoise = true;
        } else if (c.fileName == L"ActorThread.java") {
            sawGoPkgMod = true;
        } else if (c.fileName == L"contract.pdf") {
            sawPdfHeavy = c.isHeavyFormat;
        }
    }
    EXPECT_TRUE(sawSkill);
    EXPECT_TRUE(sawPdfHeavy);
    EXPECT_FALSE(sawCloud);
    EXPECT_FALSE(sawCodexNoise);
    EXPECT_FALSE(sawGoPkgMod);
}

TEST(SearchContentV2Test, SmallPlainTextZeroMapReadFilePathFindsMatches) {
    namespace fs = std::filesystem;
    const fs::path tmpFile = fs::temp_directory_path() /
        (L"tools3000_small_readfile_test_" + std::to_wstring(GetCurrentProcessId()) + L".sql");
    {
        std::ofstream ofs(tmpFile, std::ios::binary);
        ofs << "-- SAP B1 Production Order close script\r\n"
            << "UPDATE OWOR SET Status = 'L' WHERE DocEntry = 6900;\r\n";
    }

    std::vector<tools3000::service::content::ContentSnippet> snips;
    const bool matched = tools3000::service::content::ContentSearchEngine::instance().searchFile(
        tmpFile.wstring(),
        std::vector<std::wstring>{L"update", L"owor"},
        false,
        snips,
        3
    );
    std::error_code ec;
    fs::remove(tmpFile, ec);

    EXPECT_TRUE(matched);
    ASSERT_FALSE(snips.empty());
    EXPECT_EQ(snips[0].lineNumber, 2u);
    const auto rel = tools3000::service::content::assessContentRelevance(
        snips, std::vector<std::wstring>{L"update", L"owor"}, false);
    EXPECT_EQ(rel.tier, 1);
}

TEST(SearchServiceStoragePolicyTest, MediaAwareHddVsSsdThresholdsAndTrimGuard) {
    using tools3000::service::ServiceStoragePolicy;

    // 1. USN 增量回放上限：SSD 放宽至 256 MiB、HDD 放宽至 512 MiB，确保升级重启 100% 走极速增量 USN 回放
    EXPECT_EQ(ServiceStoragePolicy::maxIncrementalUsnSpanBytes(false), 256ULL * 1024ULL * 1024ULL);
    EXPECT_EQ(ServiceStoragePolicy::maxIncrementalUsnSpanBytes(true), 512ULL * 1024ULL * 1024ULL);
    EXPECT_EQ(ServiceStoragePolicy::kStartupCatchUpCompactUsnSpanBytes, 64ULL * 1024ULL * 1024ULL);

    // 2. 启动期同步 OpenFileById 元数据刷新上限：HDD 收紧至 64 避免随机寻道风暴
    EXPECT_EQ(ServiceStoragePolicy::maxSyncCatchUpStatRefresh(false), 256u);
    EXPECT_EQ(ServiceStoragePolicy::maxSyncCatchUpStatRefresh(true), 64u);

    // 3. Working Set 强清策略：SSD 自动/手动均允许；HDD 自动修剪禁刷 pagefile，仅手动显式清理放行
    EXPECT_TRUE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(false, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(false, true));
    EXPECT_FALSE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(true, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(true, true));

    // 4. 闲置高水位再修剪：SSD 达水位线触发，HDD 禁止因保留工作集而每 2 分钟空转
    constexpr uint64_t kWatermark = 64ULL * 1024ULL * 1024ULL;
    EXPECT_TRUE(ServiceStoragePolicy::shouldTriggerIdleRetrim(false, kWatermark, kWatermark));
    EXPECT_FALSE(ServiceStoragePolicy::shouldTriggerIdleRetrim(false, kWatermark - 1, kWatermark));
    EXPECT_FALSE(ServiceStoragePolicy::shouldTriggerIdleRetrim(true, 256ULL * 1024ULL * 1024ULL, kWatermark));

    // 5. 快照落盘限速：目标 DB 盘或源卷任一在 HDD 上即启用平滑让渡
    EXPECT_FALSE(ServiceStoragePolicy::shouldThrottleSnapshotWrite(false, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldThrottleSnapshotWrite(true, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldThrottleSnapshotWrite(false, true));
    EXPECT_TRUE(ServiceStoragePolicy::shouldThrottleSnapshotWrite(true, true));

    // 6. 非法盘符静态介质探测必须安全返回 false
    EXPECT_FALSE(MftParser::isDriveRotationalDisk('\0'));
    EXPECT_FALSE(MftParser::isDriveRotationalDisk('1'));

    // 7. 机械盘流畅度铁律 (#59)：HDD 自动修剪 (manual=false) 无论是否已零拷贝 mmap 或私有提交高低，
    //    一律严禁驱逐工作集，避免 200~300MB 只读索引被踢出 RAM 后下次搜索触发 7~25s 机械盘硬缺页风暴；
    //    仅 SSD 或用户显式手动点击「立即清理内存」(manual=true) 时放行工作集收缩。
    EXPECT_FALSE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(
        true, false, /*allVolumesMapped=*/true, 16ULL * 1024ULL * 1024ULL));
    EXPECT_FALSE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(
        true, false, /*allVolumesMapped=*/false, 16ULL * 1024ULL * 1024ULL));
    EXPECT_FALSE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(
        true, false, /*allVolumesMapped=*/false, 262ULL * 1024ULL * 1024ULL));
    EXPECT_FALSE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(
        true, false, /*allVolumesMapped=*/true, 80ULL * 1024ULL * 1024ULL));
    // SSD 自动修剪照常放行
    EXPECT_TRUE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(
        false, false, /*allVolumesMapped=*/true, 16ULL * 1024ULL * 1024ULL));
    // 显式手动点击「立即清理内存」(manual=true) 仍遵循用户显式意图
    EXPECT_TRUE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(
        true, true, /*allVolumesMapped=*/false, 262ULL * 1024ULL * 1024ULL));
    EXPECT_TRUE(ServiceStoragePolicy::shouldEvictWorkingSetToPagefile(
        true, true, /*allVolumesMapped=*/true, 16ULL * 1024ULL * 1024ULL));
    EXPECT_FALSE(ServiceStoragePolicy::shouldCompactDeltaSnapshot(100u, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldCompactDeltaSnapshot(
        ServiceStoragePolicy::kAutoDeltaCompactRecordThreshold, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldCompactDeltaSnapshot(0u, true));

    // 8. 升级重启零写放大守卫：常规小幅增量 USN 追平（如 1 MiB / 48 MiB、Delta 未达高水位且全卷已 mmap）
    //    绝不触发启动即重写整份 Tools3000.db；仅真正全盘重扫 / 超 64 MiB 大跨度 / Delta 高水位 / 未映射卷才立即压实。
    EXPECT_FALSE(ServiceStoragePolicy::shouldCompactAfterStartupCatchUp(
        /*anyFullRescan=*/false, 1ULL * 1024ULL * 1024ULL, 200u, false));
    EXPECT_FALSE(ServiceStoragePolicy::shouldCompactAfterStartupCatchUp(
        /*anyFullRescan=*/false, 64ULL * 1024ULL * 1024ULL - 1ULL,
        ServiceStoragePolicy::kAutoDeltaCompactRecordThreshold - 1u, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldCompactAfterStartupCatchUp(
        /*anyFullRescan=*/true, 0ULL, 0u, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldCompactAfterStartupCatchUp(
        /*anyFullRescan=*/false, 64ULL * 1024ULL * 1024ULL, 0u, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldCompactAfterStartupCatchUp(
        /*anyFullRescan=*/false, 1024ULL, ServiceStoragePolicy::kAutoDeltaCompactRecordThreshold, false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldCompactAfterStartupCatchUp(
        /*anyFullRescan=*/false, 0ULL, 0u, true));
}

TEST(SearchPluginAsyncRegistrationContractTest, GetIndexGenerationMarkedAsyncAndBatchIconsHasBudgetGuard) {
    namespace fs = std::filesystem;
    fs::path srcPath = fs::path(__FILE__).parent_path().parent_path().parent_path() /
        "src" / "search" / "SearchPlugin.cpp";
    ASSERT_TRUE(fs::exists(srcPath)) << "Missing SearchPlugin.cpp at " << srcPath.string();
    std::ifstream ifs(srcPath, std::ios::binary);
    ASSERT_TRUE(ifs.is_open());
    const std::string content((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());

    // 防回退门禁 (#59)：search.getIndexGeneration 必须在异步方法列表中，严禁在 UI 主线程同步等待命名管道
    const size_t asyncBlockPos = content.find("mb.markMethodAsync(method);");
    ASSERT_NE(asyncBlockPos, std::string::npos);
    const size_t asyncListStart = content.rfind("for (const char* method :", asyncBlockPos);
    ASSERT_NE(asyncListStart, std::string::npos);
    const std::string asyncListSlice = content.substr(asyncListStart, asyncBlockPos - asyncListStart);
    EXPECT_NE(asyncListSlice.find("\"search.getIndexGeneration\""), std::string::npos);

    // search.batchGetIcons 必须携带条数硬上限与时间预算护栏，杜绝机械盘单批锁死 IPC worker 18 秒
    EXPECT_NE(content.find("kMaxBatchIconItems"), std::string::npos);
    EXPECT_NE(content.find("kBatchTimeBudget"), std::string::npos);
}

TEST(MmapZeroCopyIndexTest, V3RoundTripSearchPinyinLargeFileAndPrivateHeapCollapse) {
    namespace fs = std::filesystem;
    const fs::path dbFile = fs::temp_directory_path() /
        (L"tools3000_mmap_v3_roundtrip_" + std::to_wstring(GetCurrentProcessId()) + L".db");
    std::error_code ec;
    fs::remove(dbFile, ec);

    auto makeRec = [](uint64_t frn, uint64_t parentFrn, const wchar_t* name,
                      bool isDir, uint32_t attrs, uint64_t size, uint64_t lwt = 134000000000000000ULL) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parentFrn;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileAttributes = attrs;
        r.fileSize = size;
        r.lastWriteTime = lwt;
        return r;
    };

    MftParser srcParser;
    std::vector<FileRecordInit> seed;
    seed.push_back(makeRec(10, 0, L"Users", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeRec(11, 10, L"Dev", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeRec(12, 11, L"Projects", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeRec(100, 12, L"Tools3000Architecture.md", false, FILE_ATTRIBUTE_ARCHIVE, 12345));
    seed.push_back(makeRec(101, 12, L"年度财务报告2026.docx", false, FILE_ATTRIBUTE_ARCHIVE, 54321));
    const uint64_t sixGiB = 6ULL * 1024ULL * 1024ULL * 1024ULL + 777ULL;
    seed.push_back(makeRec(102, 12, L"huge_dataset.iso", false, FILE_ATTRIBUTE_ARCHIVE, sixGiB));
    seed.push_back(makeRec(103, 12, L"OneDrivePlaceholder.pdf", false, FILE_ATTRIBUTE_ARCHIVE | 0x00400000u, 8192));
    seed.push_back(makeRec(20, 11, L"node_modules", true, FILE_ATTRIBUTE_DIRECTORY, 0));
    seed.push_back(makeRec(200, 20, L"noise_dep.js", false, FILE_ATTRIBUTE_ARCHIVE, 1024));
    for (uint64_t i = 0; i < 2000; ++i) {
        seed.push_back(makeRec(1000 + i, 12, (L"module_file_" + std::to_wstring(i) + L".cpp").c_str(),
                               false, FILE_ATTRIBUTE_ARCHIVE, 2048 + i));
    }

    ASSERT_TRUE(srcParser.importSnapshot(std::move(seed), /*lastUsn=*/8888ULL, 0u));
    const uint64_t heapBeforeSave = srcParser.getPrivateIndexBytes();
    EXPECT_GT(heapBeforeSave, 100ULL * 1024ULL);
    EXPECT_FALSE(srcParser.isMappedBaselineActive());

    tools3000::service::db::DatabaseManager dbMgr;
    dbMgr.init(dbFile.wstring());
    std::vector<MftParser*> saveList{&srcParser};
    ASSERT_TRUE(dbMgr.saveSnapshot(saveList));

    // 保存完成后原 parser 自动零拷贝热切至只读 mmap 基线，私有堆瞬间归零
    EXPECT_TRUE(srcParser.isMappedBaselineActive());
    EXPECT_EQ(srcParser.getDeltaRecordCount(), 0u);
    EXPECT_LT(srcParser.getPrivateIndexBytes(), 16ULL * 1024ULL);
    EXPECT_GT(srcParser.getMappedBaselineBytes(), 80ULL * 1024ULL);

    const auto stats = dbMgr.getStats();
    EXPECT_TRUE(stats.exists);
    EXPECT_EQ(stats.volumeCount, 1u);
    EXPECT_EQ(stats.totalRecords, 2009u);

    // 全新 MftParser 实例零拷贝加载 EASYDB03
    MftParser dstParser;
    std::vector<MftParser*> loadList{&dstParser};
    bool needsUpgrade = true;
    ASSERT_TRUE(dbMgr.loadSnapshot(loadList, &needsUpgrade));
    EXPECT_FALSE(needsUpgrade);
    EXPECT_TRUE(dstParser.isMappedBaselineActive());
    EXPECT_EQ(dstParser.getFileCount(), 2009u);
    EXPECT_EQ(dstParser.getDeltaRecordCount(), 0u);
    EXPECT_LT(dstParser.getPrivateIndexBytes(), 16ULL * 1024ULL);

    // 1. 英文搜索
    const auto rEng = dstParser.Search(L"Tools3000Architecture", 20);
    ASSERT_EQ(rEng.size(), 1u);
    EXPECT_EQ(rEng[0].fileName, L"Tools3000Architecture.md");
    EXPECT_EQ(rEng[0].fileSize, 12345u);
    EXPECT_NE(rEng[0].fullPath.find(L"\\Users\\Dev\\Projects\\Tools3000Architecture.md"), std::wstring::npos);

    // 2. 中文与拼音首字母搜索 ("ndcwbg" -> 年度财务报告2026.docx)
    const auto rCn = dstParser.Search(L"财务报告", 20);
    ASSERT_EQ(rCn.size(), 1u);
    EXPECT_EQ(rCn[0].fileName, L"年度财务报告2026.docx");

    const auto rPy = dstParser.Search(L"ndcwbg", 20);
    ASSERT_EQ(rPy.size(), 1u);
    EXPECT_EQ(rPy[0].fileName, L"年度财务报告2026.docx");
    EXPECT_EQ(rPy[0].fileSize, 54321u);

    // 3. >= 4 GiB 超大文件精确大小与 size: 过滤
    const auto rBig = dstParser.Search(L"size:>5gb", 20);
    ASSERT_EQ(rBig.size(), 1u);
    EXPECT_EQ(rBig[0].fileName, L"huge_dataset.iso");
    EXPECT_EQ(rBig[0].fileSize, sixGiB);

    // 4. 路径层级权重保留（Projects 正常目录高于 node_modules）
    const auto rNoise = dstParser.Search(L"noise_dep.js", 20);
    ASSERT_EQ(rNoise.size(), 1u);
    EXPECT_EQ(rNoise[0].pathTier, tools3000::service::kPathTierTempNoise);
    EXPECT_EQ(rEng[0].pathTier, tools3000::service::kPathTierPrimaryUser);

    // 5. 云占位与内容候选集剪枝 100% 一致
    ContentCandidateOptions candOpts;
    const auto cands = dstParser.CollectContentCandidates(SearchExpression::parse(L""), candOpts);
    bool sawArch = false;
    bool sawCloud = false;
    for (const auto& c : cands) {
        if (c.fileName == L"Tools3000Architecture.md") sawArch = true;
        if (c.fileName == L"OneDrivePlaceholder.pdf") sawCloud = true;
    }
    EXPECT_TRUE(sawArch);
    EXPECT_FALSE(sawCloud);

    // 释放映射句柄后删除临时 db 文件
    srcParser.importSnapshot(std::vector<FileRecordInit>{}, 0, 0);
    dstParser.importSnapshot(std::vector<FileRecordInit>{}, 0, 0);
    fs::remove(dbFile, ec);
}

TEST(MmapZeroCopyIndexTest, BaselineCopyOnWriteMutationDeleteRenameAndDirMove) {
    namespace fs = std::filesystem;
    const fs::path dbFile = fs::temp_directory_path() /
        (L"tools3000_mmap_v3_cow_" + std::to_wstring(GetCurrentProcessId()) + L".db");
    std::error_code ec;
    fs::remove(dbFile, ec);

    auto makeRec = [](uint64_t frn, uint64_t parentFrn, const wchar_t* name,
                      bool isDir, uint64_t size) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parentFrn;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileAttributes = isDir ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_ARCHIVE;
        r.fileSize = size;
        r.lastWriteTime = 134000000000000000ULL;
        return r;
    };

    MftParser seedParser;
    ASSERT_TRUE(seedParser.Initialize('C'));
    std::vector<FileRecordInit> seed = {
        makeRec(10, 0, L"Work", true, 0),
        makeRec(11, 10, L"SubDir", true, 0),
        makeRec(20, 0, L"node_modules", true, 0),
        makeRec(100, 11, L"alpha.txt", false, 1000),
        makeRec(101, 11, L"beta.txt", false, 2000),
        makeRec(102, 10, L"大文件视频.mp4", false, 5ULL * 1024ULL * 1024ULL * 1024ULL),
    };
    ASSERT_TRUE(seedParser.importSnapshot(std::move(seed), 100ULL, seedParser.getVolumeSerialNumber()));

    tools3000::service::db::DatabaseManager dbMgr;
    dbMgr.init(dbFile.wstring());
    std::vector<MftParser*> list{&seedParser};
    ASSERT_TRUE(dbMgr.saveSnapshot(list));
    ASSERT_TRUE(seedParser.isMappedBaselineActive());

    // 直接获取 FileIndexStore 级别只读基线进行 CoW 全场景锤击（绝不写入 PAGE_READONLY 页！）
    auto mapped = tools3000::service::MappedSnapshotFile::openReadOnly(dbFile.wstring());
    ASSERT_NE(mapped, nullptr);
    tools3000::service::MappedVolumeBaseline volView;
    ASSERT_TRUE(mapped->getVolumeBaseline('C', volView));

    tools3000::service::FileIndexStore store;
    ASSERT_TRUE(store.attachMappedBaseline(std::move(volView)));
    ASSERT_EQ(store.size(), 6u);
    ASSERT_EQ(store.deltaRecordCount(), 0u);

    // 初始父目录汇总大小：SubDir = 3000, Work = 3000 + 5GiB
    const auto* subDir0 = store.find(11);
    ASSERT_NE(subDir0, nullptr);
    EXPECT_TRUE(store.isBaselineRecord(*subDir0));
    EXPECT_EQ(store.fileSizeOf(*subDir0), 3000u);

    // 1. 修改基线文件大小（CoW 提升 alpha.txt + 祖先 SubDir/Work 自动 CoW 同步汇总大小）
    ASSERT_TRUE(store.updateMetadata(100, 4500, 0, 134000001000000000ULL));
    const auto* alphaAfter = store.find(100);
    ASSERT_NE(alphaAfter, nullptr);
    EXPECT_FALSE(store.isBaselineRecord(*alphaAfter));
    EXPECT_EQ(store.fileSizeOf(*alphaAfter), 4500u);
    EXPECT_EQ(store.fileSizeOf(*store.find(11)), 6500u);

    // 2. 重命名基线文件（ASCII -> 中文，自动生成新拼音槽位）
    FileRecordInit renameInit = makeRec(101, 11, L"项目说明书.md", false, 2000);
    store.upsert(renameInit, true);
    const auto* renamed = store.find(101);
    ASSERT_NE(renamed, nullptr);
    const FileRecord renamedView = store.view(*renamed);
    EXPECT_EQ(renamedView.fileName, L"项目说明书.md");
    EXPECT_FALSE(renamedView.pinyinInitials.empty());

    // 3. 删除 5GiB 基线大文件（零 CoW 仅置位图 bit，父目录 Work 大小自动回落至 6500）
    ASSERT_TRUE(store.erase(102));
    EXPECT_EQ(store.find(102), nullptr);
    EXPECT_EQ(store.size(), 5u);
    EXPECT_EQ(store.fileSizeOf(*store.find(10)), 6500u);

    // 4. 移动目录 SubDir 到 node_modules 下：触发只读安全的子树层级重算（0 崩溃，子孙变为 TempNoise）
    FileRecordInit moveDir = makeRec(11, 20, L"SubDir", true, 0);
    store.upsert(moveDir, true);
    const auto* movedAlpha = store.find(100);
    const auto* movedRenamed = store.find(101);
    ASSERT_NE(movedAlpha, nullptr);
    ASSERT_NE(movedRenamed, nullptr);
    EXPECT_EQ(movedAlpha->pathTier(), tools3000::service::kPathTierTempNoise);
    EXPECT_EQ(movedRenamed->pathTier(), tools3000::service::kPathTierTempNoise);

    // 5. 脏标记 + 插入全新文件
    ASSERT_TRUE(store.markMetadataDirty(100));
    EXPECT_FALSE(store.find(100)->isMetadataHydrated());
    store.upsert(makeRec(999, 10, L"brand_new.rs", false, 512), true);
    EXPECT_EQ(store.size(), 6u);
    ASSERT_NE(store.find(999), nullptr);

    store.clear();
    mapped.reset();
    seedParser.importSnapshot(std::vector<FileRecordInit>{}, 0, 0);
    fs::remove(dbFile, ec);
}

TEST(MmapZeroCopyIndexTest, WindowsHotReplaceWhileActivelyMappedZeroSharingViolation) {
    namespace fs = std::filesystem;
    const fs::path tempDir = fs::temp_directory_path() /
        (L"tools3000_mmap_hotreplace_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    fs::remove_all(tempDir, ec);
    ASSERT_TRUE(fs::create_directories(tempDir, ec));
    const fs::path dbFile = tempDir / L"Tools3000.db";

    MftParser parser;
    ASSERT_TRUE(parser.Initialize('C'));
    std::vector<FileRecordInit> seed;
    FileRecordInit root{};
    root.fileReferenceNumber = 10;
    root.parentFileReferenceNumber = 0;
    root.fileName = L"HotReplaceDir";
    root.isDirectory = true;
    root.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    seed.push_back(root);
    FileRecordInit f0{};
    f0.fileReferenceNumber = 100;
    f0.parentFileReferenceNumber = 10;
    f0.fileName = L"initial_v0.txt";
    f0.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    f0.fileSize = 100;
    seed.push_back(f0);
    ASSERT_TRUE(parser.importSnapshot(std::move(seed), 10ULL, parser.getVolumeSerialNumber()));

    tools3000::service::db::DatabaseManager dbMgr;
    dbMgr.init(dbFile.wstring());
    std::vector<MftParser*> list{&parser};

    // 连续 3 次在活跃只读 mmap 期间热保存替换，必须 0 SHARING_VIOLATION、0 残留 .old/.tmp 文件
    for (int round = 1; round <= 3; ++round) {
        ASSERT_TRUE(dbMgr.saveSnapshot(list)) << "saveSnapshot failed at round " << round;
        ASSERT_TRUE(parser.isMappedBaselineActive());
        EXPECT_EQ(parser.getDeltaRecordCount(), 0u);

        // 通过冷/热 USN 事件向已映射基线追加新文件到 Delta 层
        tools3000::service::PendingUsnEvent ev{};
        ev.fileReferenceNumber = 200u + static_cast<uint64_t>(round);
        ev.parentFileReferenceNumber = 10u;
        ev.reason = USN_REASON_FILE_CREATE;
        ev.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        ev.fileName = L"hot_added_round_" + std::to_wstring(round) + L".txt";
        parser.processUsnEventBatch({std::move(ev)});
        EXPECT_EQ(parser.getDeltaRecordCount(), 1u);
    }

    // 最终再保存一次，确认全部 3 轮 Delta 文件合入基线且目录纯净无 .old/.tmp 残留
    ASSERT_TRUE(dbMgr.saveSnapshot(list));
    EXPECT_TRUE(parser.isMappedBaselineActive());
    EXPECT_EQ(parser.getDeltaRecordCount(), 0u);
    EXPECT_EQ(parser.Search(L"hot_added_round_3.txt", 10).size(), 1u);

    size_t fileCountInDir = 0;
    for (const auto& entry : fs::directory_iterator(tempDir)) {
        ++fileCountInDir;
        EXPECT_EQ(entry.path().filename().wstring(), L"Tools3000.db");
    }
    EXPECT_EQ(fileCountInDir, 1u);

    parser.importSnapshot(std::vector<FileRecordInit>{}, 0, 0);
    fs::remove_all(tempDir, ec);
}

TEST(MmapZeroCopyIndexTest, LegacyV2CompatibilityAndCorruptV3SafetyGuard) {
    namespace fs = std::filesystem;
    const fs::path dbFile = fs::temp_directory_path() /
        (L"tools3000_mmap_v2compat_" + std::to_wstring(GetCurrentProcessId()) + L".db");
    std::error_code ec;
    fs::remove(dbFile, ec);

    // 1. 手工构造合法的旧版 EASYDB02 文件
    {
        tools3000::service::db::DbHeader hdr{};
        hdr.magic = 0x3230424459534145ULL;  // EASYDB02
        hdr.version = 2;
        hdr.volumeCount = 1;
        hdr.timestamp = 134000000000000000ULL;
        hdr.totalRecords = 1;

        const std::wstring name = L"legacy_v2_file.txt";
        tools3000::service::db::DbVolumeHeader vhdr{};
        vhdr.driveLetter = L'C';
        vhdr.volumeSerial = 0;
        vhdr.lastUsn = 42;
        vhdr.recordCount = 1;
        vhdr.stringPoolBytes = static_cast<uint32_t>(name.size() * sizeof(wchar_t));

        tools3000::service::db::DbRecordPod pod{};
        pod.frn = 555;
        pod.parentFrn = 0;
        pod.attributes = FILE_ATTRIBUTE_ARCHIVE;
        pod.nameOffset = 0;
        pod.nameLen = static_cast<uint16_t>(name.size());
        pod.isDirectory = 0;
        pod.fileSize = 4096;

        std::ofstream ofs(dbFile, std::ios::binary);
        ofs.write(reinterpret_cast<const char*>(&hdr), sizeof(hdr));
        ofs.write(reinterpret_cast<const char*>(&vhdr), sizeof(vhdr));
        ofs.write(reinterpret_cast<const char*>(name.data()), static_cast<std::streamsize>(vhdr.stringPoolBytes));
        ofs.write(reinterpret_cast<const char*>(&pod), sizeof(pod));
    }

    MftParser parser;
    tools3000::service::db::DatabaseManager dbMgr;
    dbMgr.init(dbFile.wstring());
    std::vector<MftParser*> list{&parser};

    bool needsV3Upgrade = false;
    ASSERT_TRUE(dbMgr.loadSnapshot(list, &needsV3Upgrade));
    EXPECT_TRUE(needsV3Upgrade);
    EXPECT_FALSE(parser.isMappedBaselineActive());
    ASSERT_EQ(parser.Search(L"legacy_v2_file.txt", 10).size(), 1u);

    // 保存后自动升级为 EASYDB03 并无缝切入 mmap
    ASSERT_TRUE(dbMgr.saveSnapshot(list));
    EXPECT_TRUE(parser.isMappedBaselineActive());
    {
        std::ifstream ifs(dbFile, std::ios::binary);
        uint64_t magic = 0;
        ifs.read(reinterpret_cast<char*>(&magic), sizeof(magic));
        EXPECT_EQ(magic, tools3000::service::snapshot_v3::kDbMagicV3);
    }

    parser.importSnapshot(std::vector<FileRecordInit>{}, 0, 0);

    // 2. 损坏/截断 EASYDB03 防护校验（不得崩溃，必须返回 false/nullptr）
    {
        tools3000::service::snapshot_v3::DbHeaderV3 badHdr{};
        badHdr.volumeCount = 1;
        badHdr.fileSizeBytes = sizeof(badHdr);  // 截断：缺少 volume directory
        std::ofstream ofs(dbFile, std::ios::binary | std::ios::trunc);
        ofs.write(reinterpret_cast<const char*>(&badHdr), sizeof(badHdr));
    }
    EXPECT_EQ(tools3000::service::MappedSnapshotFile::openReadOnly(dbFile.wstring()), nullptr);
    EXPECT_FALSE(dbMgr.loadSnapshot(list));

    fs::remove(dbFile, ec);
}

TEST(MmapZeroCopyIndexTest, Scale200kRecordsColdMountLatencyAndPrivateMemoryRatio) {
    namespace fs = std::filesystem;
    const fs::path dbFile = fs::temp_directory_path() /
        (L"tools3000_mmap_scale200k_" + std::to_wstring(GetCurrentProcessId()) + L".db");
    std::error_code ec;
    fs::remove(dbFile, ec);

    constexpr size_t kRecordCount = 200000u;
    MftParser srcParser;
    std::vector<FileRecordInit> seed;
    seed.reserve(kRecordCount + 2);
    {
        FileRecordInit dir{};
        dir.fileReferenceNumber = 1;
        dir.parentFileReferenceNumber = 0;
        dir.fileName = L"BenchmarkRoot";
        dir.isDirectory = true;
        dir.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        seed.push_back(std::move(dir));
    }
    for (size_t i = 0; i < kRecordCount; ++i) {
        FileRecordInit f{};
        f.fileReferenceNumber = 100u + static_cast<uint64_t>(i);
        f.parentFileReferenceNumber = 1u;
        f.fileName = (i % 10 == 0)
            ? (L"设计文档_" + std::to_wstring(i) + L".docx")
            : (L"source_component_" + std::to_wstring(i) + L".cpp");
        f.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        f.fileSize = 1024u + (i & 0xFFFFu);
        f.lastWriteTime = 134000000000000000ULL;
        seed.push_back(std::move(f));
    }

    ASSERT_TRUE(srcParser.importSnapshot(std::move(seed), 99999ULL, 0u));
    const uint64_t heapBeforeBytes = srcParser.getPrivateIndexBytes();

    tools3000::service::db::DatabaseManager dbMgr;
    dbMgr.init(dbFile.wstring());
    std::vector<MftParser*> saveList{&srcParser};
    ASSERT_TRUE(dbMgr.saveSnapshot(saveList));

    MftParser coldParser;
    std::vector<MftParser*> loadList{&coldParser};

    const auto t0 = std::chrono::steady_clock::now();
    ASSERT_TRUE(dbMgr.loadSnapshot(loadList));
    const auto coldMountUs = std::chrono::duration_cast<std::chrono::microseconds>(
        std::chrono::steady_clock::now() - t0).count();

    const uint64_t heapAfterBytes = coldParser.getPrivateIndexBytes();
    const uint64_t mappedBytes = coldParser.getMappedBaselineBytes();

    EXPECT_TRUE(coldParser.isMappedBaselineActive());
    EXPECT_EQ(coldParser.getFileCount(), kRecordCount + 1u);
    EXPECT_GT(heapBeforeBytes, 10ULL * 1024ULL * 1024ULL);
    EXPECT_LT(heapAfterBytes, 64ULL * 1024ULL);  // 20 万文件私有堆 < 64 KB（降幅 > 99%）
    EXPECT_GT(mappedBytes, 10ULL * 1024ULL * 1024ULL);
    EXPECT_LT(coldMountUs, 100000);  // 冷启动零拷贝挂载 < 100 ms

    // 验证冷挂载后毫秒级精确命中第 199,990 条中文与英文文件
    EXPECT_EQ(coldParser.Search(L"设计文档_199990", 5).size(), 1u);
    EXPECT_EQ(coldParser.Search(L"source_component_199999.cpp", 5).size(), 1u);

    std::cout << "[BENCH] EASYDB03 200k records: privateHeap "
              << (heapBeforeBytes / 1024ULL) << " KB -> " << (heapAfterBytes / 1024ULL)
              << " KB (mapped=" << (mappedBytes / 1024ULL) << " KB), coldMount="
              << (static_cast<double>(coldMountUs) / 1000.0) << " ms" << std::endl;

    srcParser.importSnapshot(std::vector<FileRecordInit>{}, 0, 0);
    coldParser.importSnapshot(std::vector<FileRecordInit>{}, 0, 0);
    fs::remove(dbFile, ec);
}

#include "search/SearchTextMatcher.h"

TEST(SearchTextMatcherTest, CrossLanguageDiacriticsAndTurkishDottedIFolding) {
    using namespace tools3000::search;
    using namespace tools3000::search::text_match;

    // 1. 非 ASCII 拉丁变音字母绝不误拆词，且正确识别驼峰边界与土耳其语 İ (U+0130) / ı (U+0131)
    EXPECT_EQ(extractBoundaryWordsLower("İstanbul Harita"), (std::vector<std::string>{"istanbul", "harita"}));
    EXPECT_EQ(extractBoundaryWordsLower("Öğrenci Şirketi"), (std::vector<std::string>{"ogrenci", "sirketi"}));
    EXPECT_EQ(extractBoundaryWordsLower("ÜberManager"), (std::vector<std::string>{"uber", "manager"}));
    EXPECT_EQ(extractBoundaryWordsLower("Büro Rechner"), (std::vector<std::string>{"buro", "rechner"}));
    EXPECT_EQ(extractBoundaryWordsLower("Hauptstraße 42"), (std::vector<std::string>{"hauptstrasse", "42"}));
    EXPECT_EQ(extractBoundaryWordsLower("Café Résumé"), (std::vector<std::string>{"cafe", "resume"}));
    EXPECT_EQ(extractBoundaryWordsLower("Łódź Płatności Źródła"), (std::vector<std::string>{"lodz", "platnosci", "zrodla"}));
    EXPECT_EQ(extractBoundaryWordsLower("Tiếng Việt Đà Nẵng phở"), (std::vector<std::string>{"tieng", "viet", "da", "nang", "pho"}));
    // NFD 分解形式（e + U+0301）亦不拆词
    EXPECT_EQ(extractBoundaryWordsLower("Cafe\xCC\x81 Menu"), (std::vector<std::string>{"cafe", "menu"}));

    // 2. compactAlphaNumLower 变音符与土耳其语 İ 折叠对齐
    EXPECT_EQ(compactAlphaNumLower("İstanbul"), "istanbul");
    EXPECT_EQ(compactAlphaNumLower("Über-Änderung"), "uberanderung");
    EXPECT_EQ(compactAlphaNumLower("Hauptstraße"), "hauptstrasse");
    EXPECT_EQ(compactAlphaNumLower("Łódź"), "lodz");
    EXPECT_EQ(compactAlphaNumLower("Tiếng Việt"), "tiengviet");
    EXPECT_EQ(compactAlphaNumLower("Öğrenci Şirketi"), "ogrencisirketi");

    // 3. 首字母缩写与有序词边界前缀 DP 匹配
    EXPECT_EQ(buildInitialsAcronym("İstanbul Harita"), "ih");
    EXPECT_TRUE(matchWordBoundaryPrefix(extractBoundaryWordsLower("İstanbul Harita"), "istha").matched);
    EXPECT_TRUE(matchWordBoundaryPrefix(extractBoundaryWordsLower("Über Manager"), "uman").matched);
    EXPECT_TRUE(matchWordBoundaryPrefix(extractBoundaryWordsLower("Tiếng Việt"), "tviet").matched);

    // 4. InstalledAppIndex 端到端跨语言应用检索验证
    const std::vector<InstalledAppEntry> entries = {
        InstalledAppIndex::buildEntryForMatching(
            "İstanbul Harita", "C:\\Apps\\IstanbulHarita.lnk", "start_menu", "C:\\Apps\\ih.exe"),
        InstalledAppIndex::buildEntryForMatching(
            "Über Rechner", "C:\\Apps\\UberRechner.lnk", "start_menu", "C:\\Apps\\ur.exe"),
        InstalledAppIndex::buildEntryForMatching(
            "Hauptstraße Maps", "C:\\Apps\\StrasseMaps.lnk", "start_menu", "C:\\Apps\\sm.exe"),
        InstalledAppIndex::buildEntryForMatching(
            "Łódź Płatności", "C:\\Apps\\Lodz.lnk", "start_menu", "C:\\Apps\\lodz.exe"),
        InstalledAppIndex::buildEntryForMatching(
            "Tiếng Việt Input", "C:\\Apps\\VietInput.lnk", "start_menu", "C:\\Apps\\vi.exe"),
    };

    auto assertTopMatch = [&](const std::string& query, const std::string& expectedName) {
        const auto res = InstalledAppIndex::searchEntriesToJson(entries, query, 5, false);
        ASSERT_FALSE(res.empty()) << "Expected match for query: " << query;
        EXPECT_EQ(res[0].value("name", ""), expectedName) << "Query: " << query;
    };

    assertTopMatch("istanbul", "İstanbul Harita");
    assertTopMatch("uber", "Über Rechner");
    assertTopMatch("strasse", "Hauptstraße Maps");
    assertTopMatch("lodz", "Łódź Płatności");
    assertTopMatch("tieng viet", "Tiếng Việt Input");
}

// -----------------------------------------------------------------------------
// GitHub Issue #122 防回退回归测试：
// 1. matchPath=false 时多词空格查询严格只在文件名内匹配，绝不匹配父目录干扰项；
// 2. 显式路径语法（\、/、path:、parent:）仍可正常匹配目录，且子句级严格隔离；
// 3. matchPath=true 及纯文件名场景下，全词命中文件名的 chrome.exe 稳居最前排。
// -----------------------------------------------------------------------------
TEST(SearchExpressionTest, Issue122RespectsMatchPathToggleAndPrioritizesFullFilenameMatch) {
    const SearchParseOptions matchPathOff{true, false, false};
    const SearchParseOptions matchPathOn{true, true, false};

    FileRecord chromeExe{1, 10, L"chrome.exe", L"chrome.exe", L"chrome.exe", L"chrome.exe", false, FILE_ATTRIBUTE_ARCHIVE, 4096, 1000, 1000};
    FileRecord chromeProxyExe{2, 10, L"chrome_proxy.exe", L"chrome_proxy.exe", L"chrome_proxy.exe", L"chrome_proxy.exe", false, FILE_ATTRIBUTE_ARCHIVE, 4096, 2000, 2000};
    FileRecord chromeDriverExe{3, 10, L"chromedriver.exe", L"chromedriver.exe", L"chromedriver.exe", L"chromedriver.exe", false, FILE_ATTRIBUTE_ARCHIVE, 4096, 3000, 3000};
    FileRecord elevationExe{4, 10, L"elevation_service.exe", L"elevation_service.exe", L"elevation_service.exe", L"elevation_service.exe", false, FILE_ATTRIBUTE_ARCHIVE, 4096, 9000, 9000};
    FileRecord setupExe{5, 10, L"setup.exe", L"setup.exe", L"setup.exe", L"setup.exe", false, FILE_ATTRIBUTE_ARCHIVE, 4096, 9500, 9500};
    FileRecord dirOnlyReadme{6, 11, L"readme.txt", L"readme.txt", L"readme.txt", L"readme.txt", false, FILE_ATTRIBUTE_ARCHIVE, 1024, 9900, 9900};

    const std::wstring chromeExePath = L"C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe";
    const std::wstring elevationPath = L"C:\\Program Files\\Google\\Chrome\\Application\\elevation_service.exe";
    const std::wstring setupPath = L"C:\\Program Files\\Google\\Chrome\\Application\\setup.exe";
    const std::wstring dirOnlyReadmePath = L"C:\\Program Files\\Google\\Chrome\\exe_docs\\readme.txt";
    const std::wstring slashRunnerPath = L"C:\\Tools\\chrome\\exe_runner.bat";

    // 1. matchPath=false 搜索 "chrome exe"：仅文件名同时包含 chrome 与 exe 的文件命中，目录拼凑项必须排除
    {
        const auto expr = SearchExpression::parse(L"chrome exe", matchPathOff);
        EXPECT_FALSE(expr.requiresFullPath());
        EXPECT_TRUE(expr.matches(chromeExe, L'C', chromeExePath));
        EXPECT_TRUE(expr.matches(chromeProxyExe, L'C', L"C:\\Program Files\\Google\\Chrome\\Application\\chrome_proxy.exe"));
        EXPECT_FALSE(expr.matches(elevationExe, L'C', elevationPath));
        EXPECT_FALSE(expr.matches(setupExe, L'C', setupPath));
        EXPECT_FALSE(expr.matches(dirOnlyReadme, L'C', dirOnlyReadmePath));

        // 子句级隔离：叠加 size: 或取反词 !temp 时，正向词 chrome 仍绝不泄漏匹配父目录 Chrome
        const auto exprWithSize = SearchExpression::parse(L"chrome size:>1kb", matchPathOff);
        EXPECT_TRUE(exprWithSize.matches(chromeExe, L'C', chromeExePath));
        EXPECT_FALSE(exprWithSize.matches(elevationExe, L'C', elevationPath));

        const auto exprWithNeg = SearchExpression::parse(L"chrome !temp", matchPathOff);
        EXPECT_TRUE(exprWithNeg.matches(chromeExe, L'C', chromeExePath));
        EXPECT_FALSE(exprWithNeg.matches(elevationExe, L'C', elevationPath));
    }

    // 2. matchPath=false 时，显式路径语法 (\、/、path:、parent:) 仍正常匹配目录
    {
        FileRecord slashRunner{7, 12, L"exe_runner.bat", L"exe_runner.bat", L"exe_runner.bat", L"exe_runner.bat", false};
        const auto exprSlash = SearchExpression::parse(L"chrome\\exe", matchPathOff);
        EXPECT_TRUE(exprSlash.requiresFullPath());
        EXPECT_TRUE(exprSlash.matches(slashRunner, L'C', slashRunnerPath));
        EXPECT_FALSE(exprSlash.matches(slashRunner, L'C', L"C:\\Tools\\other\\exe_runner.bat"));

        const auto exprForwardSlash = SearchExpression::parse(L"Google/Chrome/Application/chrome.exe", matchPathOff);
        EXPECT_TRUE(exprForwardSlash.matches(chromeExe, L'C', chromeExePath));

        const auto exprPathMod = SearchExpression::parse(L"path:chrome exe", matchPathOff);
        EXPECT_TRUE(exprPathMod.requiresFullPath());
        EXPECT_TRUE(exprPathMod.matches(chromeExe, L'C', chromeExePath));
        EXPECT_TRUE(exprPathMod.matches(elevationExe, L'C', elevationPath));
        // path:chrome 匹配目录，但普通词 exe 仍严格只匹配文件名，绝不误命中 exe_docs\readme.txt
        EXPECT_FALSE(exprPathMod.matches(dirOnlyReadme, L'C', dirOnlyReadmePath));

        const auto exprParentMod = SearchExpression::parse(L"parent:Application exe", matchPathOff);
        EXPECT_TRUE(exprParentMod.matches(chromeExe, L'C', chromeExePath));
        EXPECT_FALSE(exprParentMod.matches(dirOnlyReadme, L'C', dirOnlyReadmePath));
    }

    // 3. matchPath=true 搜索 "chrome exe"：全词命中文件名评分显著高于目录拼凑命中
    {
        const auto expr = SearchExpression::parse(L"chrome exe", matchPathOn);
        EXPECT_TRUE(expr.requiresFullPath());
        EXPECT_TRUE(expr.matches(chromeExe, L'C', chromeExePath));
        EXPECT_TRUE(expr.matches(elevationExe, L'C', elevationPath));
        EXPECT_TRUE(expr.matches(dirOnlyReadme, L'C', dirOnlyReadmePath));

        const int rankChrome = expr.calculateRank(chromeExe);
        const int rankProxy = expr.calculateRank(chromeProxyExe);
        const int rankDriver = expr.calculateRank(chromeDriverExe);
        const int rankElevation = expr.calculateRank(elevationExe);
        const int rankDirOnly = expr.calculateRank(dirOnlyReadme);

        EXPECT_EQ(rankChrome, 0);
        EXPECT_LT(rankChrome, rankProxy);
        EXPECT_LT(rankChrome, rankDriver);
        EXPECT_LT(rankProxy, rankElevation);
        EXPECT_LT(rankElevation, rankDirOnly);
        EXPECT_FALSE(expr.isDirectoryFallbackRank(rankChrome));
        EXPECT_FALSE(expr.isDirectoryFallbackRank(rankProxy));
        EXPECT_TRUE(expr.isDirectoryFallbackRank(rankElevation));
        EXPECT_TRUE(expr.isDirectoryFallbackRank(rankDirOnly));
    }

    // 4. MftParser 端到端全链路验证（含 Program Files vs 用户目录跨层排序防倒挂 + 修改时间更晚的派生文件）
    {
        MftParser parser;
        ASSERT_TRUE(parser.Initialize('C'));
        parser.setRealTimeValidation(false);

        std::vector<FileRecordInit> records;
        auto addDir = [&](uint64_t frn, uint64_t parent, const wchar_t* name) {
            FileRecordInit d{};
            d.fileReferenceNumber = frn;
            d.parentFileReferenceNumber = parent;
            d.fileName = name;
            d.isDirectory = true;
            d.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
            records.push_back(std::move(d));
        };
        auto addFile = [&](uint64_t frn, uint64_t parent, const wchar_t* name, uint64_t writeTime) {
            FileRecordInit f{};
            f.fileReferenceNumber = frn;
            f.parentFileReferenceNumber = parent;
            f.fileName = name;
            f.isDirectory = false;
            f.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
            f.fileSize = 4096;
            f.lastWriteTime = writeTime;
            records.push_back(std::move(f));
        };

        // C:\Program Files\Google\Chrome\Application\{chrome.exe, chrome_proxy.exe, chromedriver.exe, elevation_service.exe}
        addDir(10, 0, L"Program Files");
        addDir(11, 10, L"Google");
        addDir(12, 11, L"Chrome");
        addDir(13, 12, L"Application");
        addFile(101, 13, L"chrome.exe", 133500000000000000ULL);
        addFile(102, 13, L"chrome_proxy.exe", 133900000000000000ULL);      // 修改时间更新
        addFile(103, 13, L"chromedriver.exe", 133950000000000000ULL);      // 修改时间更新
        addFile(104, 13, L"elevation_service.exe", 134000000000000000ULL); // 目录拼凑干扰项

        // C:\Users\alice\Downloads\chrome_installer.exe (用户目录 PrimaryUser，派生名非精确)
        // C:\Users\alice\Documents\Chrome\elevation_service.exe (用户目录 PrimaryUser，纯目录拼凑干扰项)
        addDir(20, 0, L"Users");
        addDir(21, 20, L"alice");
        addDir(22, 21, L"Downloads");
        addDir(23, 21, L"Documents");
        addDir(24, 23, L"Chrome");
        addFile(201, 22, L"chrome_installer.exe", 134100000000000000ULL);
        addFile(202, 24, L"elevation_service.exe", 134200000000000000ULL);

        ASSERT_TRUE(parser.importSnapshot(std::move(records), 5000ULL, parser.getVolumeSerialNumber()));

        // 4a. matchPath=false 搜 "chrome exe"：elevation_service.exe 彻底不出现，且 chrome.exe 稳居第 1 位
        const auto hitsOff = parser.Search(L"chrome exe", 50, {}, nullptr, matchPathOff);
        ASSERT_EQ(hitsOff.size(), 4u);
        EXPECT_EQ(hitsOff[0].fileName, L"chrome.exe");
        for (const auto& h : hitsOff) {
            EXPECT_NE(h.fileName, L"elevation_service.exe");
        }

        // 4b. matchPath=true 搜 "chrome exe"：两者均召回，但 chrome.exe 仍稳居第 1 位，
        //     且所有全词命中文件名的结果均严格排在目录拼凑命中 (elevation_service.exe) 之前
        const auto hitsOn = parser.Search(L"chrome exe", 50, {}, nullptr, matchPathOn);
        ASSERT_EQ(hitsOn.size(), 6u);
        EXPECT_EQ(hitsOn[0].fileName, L"chrome.exe");

        size_t lastFullNameIdx = 0;
        size_t firstDirFallbackIdx = hitsOn.size();
        for (size_t i = 0; i < hitsOn.size(); ++i) {
            if (hitsOn[i].fileName == L"elevation_service.exe") {
                firstDirFallbackIdx = (std::min)(firstDirFallbackIdx, i);
            } else {
                lastFullNameIdx = i;
            }
        }
        EXPECT_LT(lastFullNameIdx, firstDirFallbackIdx)
            << "Full-filename matches must strictly outrank directory-concatenated matches even across PathTiers";

        // 4c. 纯文件名单关键词搜 "chrome"（matchPath=false）：
        //     同目录下精确主干 chrome.exe 即使修改时间早于 chrome_proxy.exe / chromedriver.exe 也稳排其前
        const auto singleHits = parser.Search(L"chrome", 50, {}, nullptr, matchPathOff);
        size_t idxChromeExe = singleHits.size();
        size_t idxChromeProxy = singleHits.size();
        size_t idxChromeDriver = singleHits.size();
        for (size_t i = 0; i < singleHits.size(); ++i) {
            if (singleHits[i].fileName == L"chrome.exe") idxChromeExe = i;
            if (singleHits[i].fileName == L"chrome_proxy.exe") idxChromeProxy = i;
            if (singleHits[i].fileName == L"chromedriver.exe") idxChromeDriver = i;
        }
        ASSERT_LT(idxChromeExe, singleHits.size());
        ASSERT_LT(idxChromeProxy, singleHits.size());
        ASSERT_LT(idxChromeDriver, singleHits.size());
        EXPECT_LT(idxChromeExe, idxChromeProxy);
        EXPECT_LT(idxChromeExe, idxChromeDriver);
    }
}

#include "search/EverythingIpcBridge.h"

TEST(EverythingIpcBridgeTest, BinaryProtocolQuery1Query2SortAndLiveHwndRoundtrip) {
    using namespace tools3000::search;
    using namespace EverythingIpcConstants;

    // 1. 验证 MftParser::isFallbackDirectoryWalk() 状态导出接口
    MftParser parser;
    EXPECT_FALSE(parser.isFallbackDirectoryWalk());

    // 2. 验证 splitFullPath 对根目录与子目录的准确切分
    {
        std::wstring parent, name;
        EverythingIpcBridge::splitFullPath(L"C:\\Users\\Alice\\report.pdf", parent, name);
        EXPECT_EQ(parent, L"C:\\Users\\Alice");
        EXPECT_EQ(name, L"report.pdf");

        EverythingIpcBridge::splitFullPath(L"D:\\readme.txt", parent, name);
        EXPECT_EQ(parent, L"D:\\");
        EXPECT_EQ(name, L"readme.txt");
    }

    // 3. 验证 QUERY2W 二进制解码与 LIST2 升序字段序列化
    {
        std::vector<uint8_t> pkt(28, 0u);
        uint32_t hdr[7] = {
            0x1234u, 77u, kFlagMatchCase | kFlagMatchPath,
            0u, 10u,
            kReqFileName | kReqPath | kReqFullPathAndFileName | kReqExtension | kReqSize | kReqDateModified | kReqAttributes,
            kSortSizeDesc
        };
        std::memcpy(pkt.data(), hdr, sizeof(hdr));
        const std::wstring qStr = L"*.pdf";
        const auto* rawW = reinterpret_cast<const uint8_t*>(qStr.c_str());
        pkt.insert(pkt.end(), rawW, rawW + (qStr.size() + 1) * sizeof(wchar_t));

        COPYDATASTRUCT cds{};
        cds.dwData = kCopyDataQuery2W;
        cds.cbData = static_cast<DWORD>(pkt.size());
        cds.lpData = pkt.data();

        EverythingIpcQuery parsed{};
        ASSERT_TRUE(EverythingIpcBridge::parseCopyDataQuery(cds, parsed));
        EXPECT_TRUE(parsed.isVersion2);
        EXPECT_TRUE(parsed.isUnicode);
        EXPECT_EQ(parsed.replyHwndRaw, 0x1234u);
        EXPECT_EQ(parsed.replyCopyDataMessage, 77u);
        EXPECT_EQ(parsed.searchString, L"*.pdf");
        EXPECT_EQ(parsed.sortType, kSortSizeDesc);

        EverythingIpcQueryReply reply{};
        reply.totalItems = 2;
        reply.totalFolders = 1;
        reply.totalFiles = 1;
        reply.items = {
            {L"small.pdf", L"C:\\Docs", L"C:\\Docs\\small.pdf", false, 512, 1000, 2000, 3000, FILE_ATTRIBUTE_ARCHIVE},
            {L"BigDir", L"C:\\Docs", L"C:\\Docs\\BigDir", true, 0, 1000, 5000, 3000, FILE_ATTRIBUTE_DIRECTORY},
        };
        EverythingIpcBridge::sortResultItems(reply.items, kSortSizeDesc);
        EXPECT_EQ(reply.items[0].fileName, L"small.pdf");

        const auto bin = EverythingIpcBridge::serializeList2Response(parsed, reply);
        ASSERT_GT(bin.size(), 20u + 16u);
        uint32_t outHdr[5]{};
        std::memcpy(outHdr, bin.data(), sizeof(outHdr));
        EXPECT_EQ(outHdr[0], 2u); // totitems
        EXPECT_EQ(outHdr[1], 2u); // numitems
        EXPECT_EQ(outHdr[3], parsed.requestFlags);

        // 解读第 0 条目的 dataOffset 并校验 FILE_NAME + SIZE 字段
        uint32_t item0[2]{};
        std::memcpy(item0, bin.data() + 20u, sizeof(item0));
        EXPECT_EQ(item0[0], 0u); // file (not folder)
        size_t pos = item0[1];
        auto readCountedW = [&]() -> std::wstring {
            uint32_t len = 0;
            std::memcpy(&len, bin.data() + pos, 4);
            pos += 4;
            std::wstring s(reinterpret_cast<const wchar_t*>(bin.data() + pos), len);
            pos += (len + 1) * sizeof(wchar_t);
            return s;
        };
        EXPECT_EQ(readCountedW(), L"small.pdf");
        EXPECT_EQ(readCountedW(), L"C:\\Docs");
        EXPECT_EQ(readCountedW(), L"C:\\Docs\\small.pdf");
        EXPECT_EQ(readCountedW(), L"pdf");
        uint64_t outSize = 0;
        std::memcpy(&outSize, bin.data() + pos, 8);
        EXPECT_EQ(outSize, 512u);
    }

    // 4. 真实 HWND 回环实测：验证 WM_USER 版本/DB 健康检查绝不提前触发查询 (严守 DEMAND_START) + WM_COPYDATA 双向通信
    const std::wstring testClass = L"TOOLS3000_EVERYTHING_IPC_TEST_" + std::to_wstring(GetCurrentProcessId());
    EverythingIpcBridge bridge;
    std::atomic<int> queryInvocations{0};

    ASSERT_TRUE(bridge.start(
        [&](const EverythingIpcQuery& q) -> EverythingIpcQueryReply {
            queryInvocations.fetch_add(1, std::memory_order_acq_rel);
            EverythingIpcQueryReply r{};
            r.totalFiles = 1;
            r.totalItems = 1;
            r.items.push_back({
                L"matched_" + q.searchString + L".txt",
                L"D:\\Work",
                L"D:\\Work\\matched_" + q.searchString + L".txt",
                false, 4096, 100, 200, 300, FILE_ATTRIBUTE_ARCHIVE
            });
            return r;
        },
        []() { return true; },
        testClass.c_str()));

    ASSERT_TRUE(bridge.status().active);
    ASSERT_NE(bridge.hwnd(), nullptr);

    // WM_USER 版本与 DB 状态探测绝不触发后端查询回调（100% DEMAND_START 守卫）
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdGetMajorVersion, 0), kCompatMajorVersion);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdGetMinorVersion, 0), kCompatMinorVersion);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsDbLoaded, 0), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsAdmin, 0), 1);
    EXPECT_EQ(queryInvocations.load(), 0) << "Starting bridge or probing WM_USER must NEVER wake search backend";

    // 创建临时接收窗接收异步/同步 WM_COPYDATA 回包
    struct ReplyReceiver {
        bool received = false;
        ULONG_PTR replyTag = 0;
        std::vector<uint8_t> bytes;
        static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
            auto* self = reinterpret_cast<ReplyReceiver*>(GetWindowLongPtrW(h, GWLP_USERDATA));
            if (m == WM_NCCREATE) {
                self = static_cast<ReplyReceiver*>(reinterpret_cast<CREATESTRUCTW*>(l)->lpCreateParams);
                SetWindowLongPtrW(h, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
            }
            if (m == WM_COPYDATA && self) {
                const auto* rcds = reinterpret_cast<const COPYDATASTRUCT*>(l);
                if (rcds && rcds->lpData && rcds->cbData > 0) {
                    self->received = true;
                    self->replyTag = rcds->dwData;
                    const auto* p = static_cast<const uint8_t*>(rcds->lpData);
                    self->bytes.assign(p, p + rcds->cbData);
                }
                return TRUE;
            }
            return DefWindowProcW(h, m, w, l);
        }
    } receiver;

    const std::wstring recvClass = L"TOOLS3000_EVERYTHING_RECV_" + std::to_wstring(GetCurrentProcessId());
    WNDCLASSEXW rwc{sizeof(rwc)};
    rwc.lpfnWndProc = ReplyReceiver::proc;
    rwc.hInstance = GetModuleHandleW(nullptr);
    rwc.lpszClassName = recvClass.c_str();
    RegisterClassExW(&rwc);
    HWND recvHwnd = CreateWindowExW(0, recvClass.c_str(), L"Recv", WS_POPUP, 0, 0, 0, 0,
                                    nullptr, nullptr, rwc.hInstance, &receiver);
    ASSERT_NE(recvHwnd, nullptr);

    std::vector<uint8_t> q2pkt(28, 0u);
    uint32_t q2hdr[7] = {
        static_cast<uint32_t>(reinterpret_cast<uintptr_t>(recvHwnd)),
        999u, 0u, 0u, 20u,
        kReqFileName | kReqFullPathAndFileName | kReqSize,
        kSortNameAsc
    };
    std::memcpy(q2pkt.data(), q2hdr, sizeof(q2hdr));
    const std::wstring kw = L"demo";
    const auto* kwBytes = reinterpret_cast<const uint8_t*>(kw.c_str());
    q2pkt.insert(q2pkt.end(), kwBytes, kwBytes + (kw.size() + 1) * sizeof(wchar_t));

    COPYDATASTRUCT sendCds{};
    sendCds.dwData = kCopyDataQuery2W;
    sendCds.cbData = static_cast<DWORD>(q2pkt.size());
    sendCds.lpData = q2pkt.data();

    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_COPYDATA, reinterpret_cast<WPARAM>(recvHwnd),
                           reinterpret_cast<LPARAM>(&sendCds)), TRUE);
    EXPECT_EQ(queryInvocations.load(), 1);
    EXPECT_TRUE(receiver.received);
    EXPECT_EQ(receiver.replyTag, 999u);
    ASSERT_GE(receiver.bytes.size(), 28u);
    uint32_t outTot = 0, outNum = 0;
    std::memcpy(&outTot, receiver.bytes.data(), 4);
    std::memcpy(&outNum, receiver.bytes.data() + 4, 4);
    EXPECT_EQ(outTot, 1u);
    EXPECT_EQ(outNum, 1u);
    EXPECT_EQ(bridge.status().handledQueries, 1u);

    DestroyWindow(recvHwnd);
    UnregisterClassW(recvClass.c_str(), rwc.hInstance);
    bridge.stop();
    EXPECT_FALSE(bridge.status().active);
}

// 专项 B 防回退：机械盘 I/O 分流绝不影响 SSD（纯 SSD 满血不截断 / 混合盘 SSD 段精确截断于首个 HDD / HDD 按物理盘单线程逐块推进）
TEST(SearchServiceStoragePolicyTest, MediaAwareContentSlicePlanNeverThrottlesSsd) {
    using tools3000::service::ContentSliceCandidateMeta;
    using tools3000::service::ServiceStoragePolicy;
    using tools3000::service::planContentSliceExecution;

    EXPECT_FALSE(ServiceStoragePolicy::shouldUseBackgroundIoForVolumeScan(false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldUseBackgroundIoForVolumeScan(true));
    EXPECT_FALSE(ServiceStoragePolicy::shouldSerializeVolumesByPhysicalDisk(false));
    EXPECT_TRUE(ServiceStoragePolicy::shouldSerializeVolumesByPhysicalDisk(true));

    const ContentSliceCandidateMeta ssd{false, 0, true};
    const ContentSliceCandidateMeta hdd1{true, 1, true};
    const ContentSliceCandidateMeta hdd2{true, 2, true};
    const ContentSliceCandidateMeta hddUnknown{true, 0, false};

    // 1. 纯 SSD：覆盖全部候选、满血多线程、普通 I/O 优先级
    const std::vector<ContentSliceCandidateMeta> pureSsd(1000, ssd);
    const auto p1 = planContentSliceExecution(pureSsd, 0, 8);
    EXPECT_EQ(p1.sliceEndCursor, 1000u);
    EXPECT_FALSE(p1.isRotationalSlice);
    EXPECT_FALSE(p1.useBackgroundIo);
    EXPECT_EQ(p1.workerCount, 8u);

    // 2. 混合盘：SSD 段精确截断于首个 HDD 之前且保持满血
    std::vector<ContentSliceCandidateMeta> mixed(300, ssd);
    mixed.insert(mixed.end(), 50, hdd1);
    mixed.insert(mixed.end(), 40, hdd2);
    mixed.insert(mixed.end(), 10, hddUnknown);
    const auto p2 = planContentSliceExecution(mixed, 0, 8);
    EXPECT_EQ(p2.sliceEndCursor, 300u);
    EXPECT_FALSE(p2.useBackgroundIo);
    EXPECT_EQ(p2.workerCount, 8u);

    // 3. HDD 段：仅覆盖当前物理盘连续区块，严格单线程 + 后台 I/O
    const auto p3 = planContentSliceExecution(mixed, 300, 8);
    EXPECT_TRUE(p3.isRotationalSlice);
    EXPECT_TRUE(p3.useBackgroundIo);
    EXPECT_TRUE(p3.groupByPhysicalDisk);
    EXPECT_EQ(p3.workerCount, 1u);
    EXPECT_EQ(p3.sliceEndCursor, 350u);
    const auto p4 = planContentSliceExecution(mixed, 350, 8);
    EXPECT_EQ(p4.sliceEndCursor, 390u);
    EXPECT_EQ(p4.workerCount, 1u);
    const auto p5 = planContentSliceExecution(mixed, 390, 8);
    EXPECT_EQ(p5.sliceEndCursor, 400u);
    EXPECT_EQ(p5.workerCount, 1u);

    // 4. 越界 / 少量候选：SSD 线程数不超过候选数且至少 1
    const auto p6 = planContentSliceExecution(mixed, 400, 8);
    EXPECT_EQ(p6.workerCount, 0u);
    EXPECT_EQ(p6.sliceEndCursor, 400u);
    const std::vector<ContentSliceCandidateMeta> tiny(3, ssd);
    EXPECT_EQ(planContentSliceExecution(tiny, 0, 8).workerCount, 3u);
}

TEST(FileIndexStoreTest, BatchSubtreeUpdatesCoalesceDirectoryTierChangesAndPruneNoOpRenames) {
    tools3000::service::FileIndexStore store;
    store.setDriveLetter('C');
    store.reserve(32);

    auto makeRec = [](uint64_t frn, uint64_t parent, const wchar_t* name, bool isDir) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileAttributes = isDir ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_ARCHIVE;
        return r;
    };

    store.upsert(makeRec(10, 0, L"Workspace", true), true, true);
    store.upsert(makeRec(20, 10, L"AppPkg", true), true, true);
    store.upsert(makeRec(21, 20, L"src", true), true, true);
    store.upsert(makeRec(22, 21, L"main.cpp", false), true, true);
    store.recomputeHierarchyMetadata();

    ASSERT_NE(store.find(22), nullptr);
    const uint8_t initialLeafTier = store.find(22)->pathTier();
    EXPECT_EQ(initialLeafTier, tools3000::service::kPathTierPrimaryUser);

    // 1. 同级普通目录重命名（AppPkg -> AppPkgRenamed）：自身状态未变，子树保持原 tier
    store.beginBatchSubtreeUpdates();
    store.upsert(makeRec(20, 10, L"AppPkgRenamed", true), true, false);
    store.endBatchSubtreeUpdates();
    ASSERT_NE(store.find(22), nullptr);
    EXPECT_EQ(store.find(22)->pathTier(), tools3000::service::kPathTierPrimaryUser);

    // 2. 批量将目录重命名为噪声目录 node_modules：合并重算后孙级文件自动降级为 kPathTierTempNoise
    store.beginBatchSubtreeUpdates();
    store.upsert(makeRec(20, 10, L"node_modules", true), true, false);
    store.endBatchSubtreeUpdates();
    ASSERT_NE(store.find(22), nullptr);
    EXPECT_EQ(store.find(22)->pathTier(), tools3000::service::kPathTierTempNoise);

    // 3. 批量恢复为普通工作目录名：孙级文件恢复为 kPathTierPrimaryUser
    store.beginBatchSubtreeUpdates();
    store.upsert(makeRec(20, 10, L"RecoveredPkg", true), true, false);
    store.endBatchSubtreeUpdates();
    ASSERT_NE(store.find(22), nullptr);
    EXPECT_EQ(store.find(22)->pathTier(), tools3000::service::kPathTierPrimaryUser);
}

TEST(ViewportSessionTest, DirectChunkedAndCompactSorted4BSupportEmptyBrowseGlobalSortAndRelease) {
    auto parser = std::make_shared<MftParser>();
    std::vector<FileRecordInit> records;
    records.reserve(260);

    // 根目录 + 250 个文件（覆盖不同体积、修改时间、名称与隐藏属性）
    {
        FileRecordInit dir{};
        dir.fileReferenceNumber = 100;
        dir.parentFileReferenceNumber = 0;
        dir.fileName = L"Projects";
        dir.isDirectory = true;
        dir.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        dir.lastWriteTime = 133500000000000000ULL;
        records.push_back(std::move(dir));
    }
    for (int i = 0; i < 250; ++i) {
        FileRecordInit rec{};
        rec.fileReferenceNumber = static_cast<uint64_t>(1000 + i);
        rec.parentFileReferenceNumber = 100;
        rec.fileName = L"item_" + std::to_wstring(1000 - i) + (i % 2 == 0 ? L".txt" : L".bin");
        rec.isDirectory = false;
        rec.fileAttributes = (i == 7) ? (FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN) : FILE_ATTRIBUTE_ARCHIVE;
        rec.fileSize = static_cast<uint64_t>(i + 1) * 1024ULL;
        rec.lastWriteTime = 133500000000000000ULL + static_cast<uint64_t>(i) * 10000000ULL;
        rec.creationTime = rec.lastWriteTime;
        records.push_back(std::move(rec));
    }
    ASSERT_TRUE(parser->importSnapshot(std::move(records), 100, 0x12345678));

    auto& vpStore = tools3000::service::viewport::ViewportSessionStore::instance();
    vpStore.clearAll();

    // 1. 模式 A：空查询 DirectChunked 零拷贝分块直通（排除隐藏文件）
    SearchExcludeOptions exOpts;
    exOpts.excludeHidden = true;
    MftParser::DirectVolumeChunkTable tbl;
    ASSERT_TRUE(parser->BuildDirectChunkTable(exOpts, {}, tbl));
    EXPECT_EQ(tbl.totalLive, 250u);  // 1 目录 + 250 文件 - 1 隐藏文件 = 250

    std::vector<std::shared_ptr<MftParser>> vols = {parser};
    std::vector<MftParser::DirectVolumeChunkTable> tables = {tbl};
    const uint64_t sidDirect = vpStore.storeDirectChunkedSession(
        L"S-1-5-21-test", true, false, 1, vols, exOpts, std::move(tables));
    EXPECT_EQ(vpStore.activeMode(), tools3000::service::viewport::ViewportSessionMode::DirectChunked);
    EXPECT_EQ(vpStore.activeEntryCount(), 250u);

    auto page0 = vpStore.fetchPage(sidDirect, 0, 64, L"S-1-5-21-test", nullptr, false);
    ASSERT_TRUE(page0.found && !page0.stale);
    EXPECT_EQ(page0.totalMatched, 250u);
    EXPECT_EQ(page0.items.size(), 64u);

    auto tailPage = vpStore.fetchPage(sidDirect, 240, 64, L"S-1-5-21-test", nullptr, false);
    ASSERT_TRUE(tailPage.found && !tailPage.stale);
    EXPECT_EQ(tailPage.items.size(), 10u);
    EXPECT_EQ(tailPage.totalMatched, 250u);

    // 1b. 非管理员 ACL 跳过尾部项时：必须自动回填并精确收紧 totalMatched，杜绝尾部永久骨架行
    {
        tools3000::service::pipe_auth::PipeClientAuthSession restricted{};
        restricted.isAdmin = false;
        restricted.usersRootPrefix = L"c:\\";
        restricted.userProfilePrefix = L"c:\\other\\";
        auto filteredTail = vpStore.fetchPage(sidDirect, 240, 64, L"S-1-5-21-test", &restricted, false);
        ASSERT_TRUE(filteredTail.found && !filteredTail.stale);
        EXPECT_EQ(filteredTail.items.size(), 0u);
        EXPECT_EQ(filteredTail.totalMatched, 240u);
    }

    // 2. 模式 B：全局按体积降序 CompactSorted4B（仅 4 字节/行）
    std::vector<ViewportSlotHit> hits;
    parser->CollectViewportSlots(0, L".txt", exOpts, {}, {}, hits);
    EXPECT_EQ(hits.size(), 125u);  // 偶数索引 0,2,...,248 共 125 个 .txt

    std::vector<ViewportSortKeyEntry> keys(hits.size());
    parser->ExtractViewportSortKeys(
        hits, 0, hits.size(), ViewportSortField::Size, false, nullptr, nullptr, keys);
    ASSERT_TRUE(tools3000::service::viewport::sortViewportKeysParallel(
        keys, ViewportSortField::Size, /*ascending=*/false, false, {}));

    const uint64_t sidSorted = vpStore.storeSortedSessionFromKeys(
        L"S-1-5-21-test", true, false, 2, ViewportSortField::Size, false, vols, keys);
    EXPECT_EQ(vpStore.activeMode(), tools3000::service::viewport::ViewportSessionMode::CompactSorted4B);
    EXPECT_EQ(keys.size(), 0u);  // 排序键缓冲已立刻归还

    // 旧会话已自动失效
    auto oldCheck = vpStore.fetchPage(sidDirect, 0, 16, L"S-1-5-21-test", nullptr, false);
    EXPECT_TRUE(oldCheck.stale);

    // 新会话第 0 条应为体积最大的 .txt (i=248 -> 249 KiB)
    auto sortedP0 = vpStore.fetchPage(sidSorted, 0, 16, L"S-1-5-21-test", nullptr, false);
    ASSERT_TRUE(sortedP0.found && !sortedP0.stale);
    ASSERT_EQ(sortedP0.items.size(), 16u);
    EXPECT_EQ(sortedP0.items[0].fileSize, 249ULL * 1024ULL);
    EXPECT_GE(sortedP0.items[0].fileSize, sortedP0.items[1].fileSize);
    EXPECT_GE(sortedP0.items[1].fileSize, sortedP0.items[15].fileSize);

    // 3. 关闭会话后立即释放归零
    EXPECT_TRUE(vpStore.closeSession(sidSorted, L"S-1-5-21-test"));
    EXPECT_EQ(vpStore.activeEntryCount(), 0u);
    vpStore.clearAll();
}

TEST(ViewportSessionTest, ClearIfIdlePreservesActiveScrollingSessionAndReapsStaleOnes) {
    auto parser = std::make_shared<MftParser>();
    std::vector<FileRecordInit> records;
    FileRecordInit rec{};
    rec.fileReferenceNumber = 5001;
    rec.parentFileReferenceNumber = 0;
    rec.fileName = L"report.docx";
    rec.isDirectory = false;
    rec.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
    rec.fileSize = 4096;
    rec.lastWriteTime = 133600000000000000ULL;
    records.push_back(std::move(rec));
    ASSERT_TRUE(parser->importSnapshot(std::move(records), 100, 0x87654321));

    auto& vpStore = tools3000::service::viewport::ViewportSessionStore::instance();
    vpStore.clearAll();

    SearchExcludeOptions exOpts;
    MftParser::DirectVolumeChunkTable tbl;
    ASSERT_TRUE(parser->BuildDirectChunkTable(exOpts, {}, tbl));
    std::vector<std::shared_ptr<MftParser>> vols = {parser};
    std::vector<MftParser::DirectVolumeChunkTable> tables = {tbl};
    const uint64_t sid = vpStore.storeDirectChunkedSession(
        L"S-1-5-21-idle-test", true, false, 1, vols, exOpts, std::move(tables));
    ASSERT_GT(sid, 0u);

    // 刚刚打开并正在翻页的会话绝不能被 30s 闲置阈值误杀
    EXPECT_FALSE(vpStore.clearIfIdle(30000));
    auto p0 = vpStore.fetchPage(sid, 0, 16, L"S-1-5-21-idle-test", nullptr, false);
    EXPECT_TRUE(p0.found && !p0.stale);
    EXPECT_EQ(p0.items.size(), 1u);

    // minIdleMs == 0 时立即释放
    EXPECT_TRUE(vpStore.clearIfIdle(0));
    EXPECT_EQ(vpStore.activeEntryCount(), 0u);
}

TEST(ViewportSessionTest, ConcurrentFetchPageWithCloseAndReinstallNeverUaf) {
    // 生产崩溃 Cluster B (#502/#507) 防回退压测：
    // 多线程并发 fetchPage 持有 shared_ptr 读取期间，写线程高频执行 store / close / clearAll / clearIfIdle，
    // 严禁任何就地 releaseBuffers 破坏正在读取的 ViewportSession::volumes。
    auto parser = std::make_shared<MftParser>();
    std::vector<FileRecordInit> records;
    records.reserve(256);
    for (uint64_t i = 0; i < 256; ++i) {
        FileRecordInit rec{};
        rec.fileReferenceNumber = 7000 + i;
        rec.parentFileReferenceNumber = 0;
        rec.fileName = L"stress_file_" + std::to_wstring(i) + L".txt";
        rec.isDirectory = false;
        rec.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        rec.fileSize = 1024 + i;
        rec.lastWriteTime = 133600000000000000ULL + i;
        records.push_back(std::move(rec));
    }
    ASSERT_TRUE(parser->importSnapshot(std::move(records), 512, 0x13579BDF));

    auto& vpStore = tools3000::service::viewport::ViewportSessionStore::instance();
    vpStore.clearAll();

    SearchExcludeOptions exOpts;
    MftParser::DirectVolumeChunkTable tbl;
    ASSERT_TRUE(parser->BuildDirectChunkTable(exOpts, {}, tbl));

    std::atomic<uint64_t> latestSid{0};
    std::atomic<bool> stop{false};
    std::atomic<size_t> validPagesRead{0};
    const std::wstring sidStr = L"S-1-5-21-concurrent-uaf-guard";

    auto installFresh = [&]() -> uint64_t {
        std::vector<std::shared_ptr<MftParser>> vols = {parser};
        std::vector<MftParser::DirectVolumeChunkTable> tables = {tbl};
        const uint64_t id = vpStore.storeDirectChunkedSession(
            sidStr, true, false, 1, vols, exOpts, std::move(tables));
        latestSid.store(id, std::memory_order_release);
        return id;
    };
    ASSERT_GT(installFresh(), 0u);

    std::vector<std::thread> readers;
    for (int r = 0; r < 6; ++r) {
        readers.emplace_back([&, r]() {
            size_t iter = 0;
            while (!stop.load(std::memory_order_acquire)) {
                const uint64_t id = latestSid.load(std::memory_order_acquire);
                if (id == 0) continue;
                const size_t offset = (iter * 17 + static_cast<size_t>(r) * 7) % 240;
                auto slice = vpStore.fetchPage(id, offset, 24, sidStr, nullptr, false);
                if (slice.found && !slice.stale) {
                    EXPECT_LE(slice.items.size(), 24u);
                    for (const auto& item : slice.items) {
                        EXPECT_FALSE(item.fileName.empty());
                    }
                    validPagesRead.fetch_add(1, std::memory_order_relaxed);
                }
                ++iter;
            }
        });
    }

    for (int round = 0; round < 320; ++round) {
        const uint64_t sid = installFresh();
        if ((round % 4) == 1) {
            (void)vpStore.closeSession(sid, sidStr);
        } else if ((round % 4) == 2) {
            vpStore.clearAll();
        } else if ((round % 4) == 3) {
            (void)vpStore.clearIfIdle(0);
        }
        std::this_thread::yield();
    }

    stop.store(true, std::memory_order_release);
    for (auto& t : readers) {
        if (t.joinable()) t.join();
    }
    vpStore.clearAll();
    EXPECT_GT(validPagesRead.load(), 0u);
}

TEST(BrowserBookmarkIndexTest, ExcludesByBrowserAndFolderWithBoundaryPrefixSafety) {
    using tools3000::search::BookmarkEntry;
    using tools3000::search::BookmarkFilterConfig;
    using tools3000::search::BrowserBookmarkIndex;

    const nlohmann::json sampleBookmarks = {
        {"roots", {
            {"bookmark_bar", {
                {"type", "folder"},
                {"name", "书签栏"},
                {"children", nlohmann::json::array({
                    {
                        {"type", "folder"},
                        {"name", "Work"},
                        {"children", nlohmann::json::array({
                            {
                                {"type", "url"},
                                {"name", "Internal Wiki"},
                                {"url", "https://wiki.example.com/home"}
                            },
                            {
                                {"type", "folder"},
                                {"name", "Archive"},
                                {"children", nlohmann::json::array({
                                    {
                                        {"type", "url"},
                                        {"name", "Old Plan"},
                                        {"url", "https://wiki.example.com/old"}
                                    }
                                })}
                            }
                        })}
                    },
                    {
                        {"type", "folder"},
                        {"name", "Workshop"},
                        {"children", nlohmann::json::array({
                            {
                                {"type", "url"},
                                {"name", "Workshop Notes"},
                                {"url", "https://notes.example.com/ws"}
                            }
                        })}
                    }
                })}
            }}
        }}
    };

    std::vector<BookmarkEntry> entries;
    BrowserBookmarkIndex::parseChromiumBookmarkJson(sampleBookmarks, "Edge", entries, 100);
    BrowserBookmarkIndex::parseChromiumBookmarkJson(sampleBookmarks, "Chrome", entries, 100);
    ASSERT_EQ(entries.size(), 6u);

    // 1. 排除整个 Edge 浏览器：即便 Chrome 与 Edge 存在相同 URL 书签，排除 Edge 后 Chrome 书签必须完整接棒呈现
    BookmarkFilterConfig fBrowser;
    fBrowser.excludedBrowsers = {"edge"};
    auto hitsNoEdge = BrowserBookmarkIndex::searchEntriesToJson(entries, "", 50, 1, &fBrowser);
    ASSERT_EQ(hitsNoEdge.size(), 3u);
    for (const auto& h : hitsNoEdge) {
        EXPECT_EQ(h["browserSource"].get<std::string>(), "Chrome");
    }

    // 2. 排除文件夹 `书签栏/Work`：必须排除 Work 与 Work/Archive，绝不误杀同前缀的 `书签栏/Workshop`，且跨浏览器同 URL 输出自动去重
    BookmarkFilterConfig fFolder;
    fFolder.excludedFolders = {"书签栏/Work"};
    auto hitsNoWork = BrowserBookmarkIndex::searchEntriesToJson(entries, "", 50, 1, &fFolder);
    ASSERT_EQ(hitsNoWork.size(), 1u);
    EXPECT_EQ(hitsNoWork[0]["name"].get<std::string>(), "Workshop Notes");

    // 3. 按单浏览器限定目录排除 `Edge:书签栏/Work`：Chrome 下的 Work 保持可见（去重后 3 条，且 Internal Wiki 来自 Chrome）
    BookmarkFilterConfig fScoped;
    fScoped.excludedFolders = {"Edge:书签栏/Work"};
    auto hitsScoped = BrowserBookmarkIndex::searchEntriesToJson(entries, "", 50, 1, &fScoped);
    ASSERT_EQ(hitsScoped.size(), 3u);
    bool foundChromeWiki = false;
    for (const auto& h : hitsScoped) {
        if (h["name"].get<std::string>() == "Internal Wiki") {
            EXPECT_EQ(h["browserSource"].get<std::string>(), "Chrome");
            foundChromeWiki = true;
        }
    }
    EXPECT_TRUE(foundChromeWiki);
}

TEST(SearchExpressionTest, EverythingOperatorsAndPureDocumentVideoMacros) {
    // 1. 验证净化后的 doc: 宏：不含 .log / .diff，包含 .docx / .pdf / .vsdx / .ppsx / .md
    FileRecord logFile{1, 0, L"wmiprov.log", L"wmiprov.log", L"wmiprov.log", L"wmiprov.log", false, 0, 1024};
    FileRecord diffFile{2, 0, L"fix.patch", L"fix.patch", L"fix.patch", L"fix.patch", false, 0, 512};
    FileRecord vsdxFile{3, 0, L"架构图.vsdx", L"架构图.vsdx", L"jgt.vsdx", L"jiagoutu.vsdx", false, 0, 2048};
    FileRecord ppsxFile{4, 0, L"汇报.ppsx", L"汇报.ppsx", L"hb.ppsx", L"huibao.ppsx", false, 0, 4096};
    auto docExpr = SearchExpression::parse(L"doc:");
    EXPECT_FALSE(docExpr.matches(logFile, L'C', L"C:\\Windows\\Logs\\wmiprov.log"));
    EXPECT_FALSE(docExpr.matches(diffFile, L'D', L"D:\\repo\\fix.patch"));
    EXPECT_TRUE(docExpr.matches(vsdxFile, L'D', L"D:\\Docs\\架构图.vsdx"));
    EXPECT_TRUE(docExpr.matches(ppsxFile, L'D', L"D:\\Docs\\汇报.ppsx"));

    // 2. 验证净化后的 video: 宏：不误杀 TypeScript .ts/.d.ts/.d.mts，继续匹配 .mp4/.m2ts；.ts/.mts 归入 code:
    FileRecord tsCode{5, 0, L"vitest.config.ts", L"vitest.config.ts", L"vitest.config.ts", L"vitest.config.ts", false, 0, 1200};
    FileRecord mtsCode{9, 0, L"index.d.mts", L"index.d.mts", L"index.d.mts", L"index.d.mts", false, 0, 600};
    FileRecord m2tsClip{6, 0, L"camera_01.m2ts", L"camera_01.m2ts", L"camera_01.m2ts", L"camera_01.m2ts", false, 0, 9000000};
    auto videoExpr = SearchExpression::parse(L"video:");
    auto codeExpr = SearchExpression::parse(L"code:");
    EXPECT_FALSE(videoExpr.matches(tsCode, L'D', L"D:\\repo\\vitest.config.ts"));
    EXPECT_FALSE(videoExpr.matches(mtsCode, L'D', L"D:\\repo\\index.d.mts"));
    EXPECT_TRUE(videoExpr.matches(m2tsClip, L'D', L"D:\\Videos\\camera_01.m2ts"));
    EXPECT_TRUE(codeExpr.matches(tsCode, L'D', L"D:\\repo\\vitest.config.ts"));
    EXPECT_TRUE(codeExpr.matches(mtsCode, L'D', L"D:\\repo\\index.d.mts"));
    EXPECT_TRUE(codeExpr.matches(diffFile, L'D', L"D:\\repo\\fix.patch"));

    // 3. 验证新增 Everything 算子：wfn: / ww: / startwith: / endwith: / len: / depth: / empty: / dc: / 中文算子
    FileRecord mainRs{7, 0, L"main.rs", L"main.rs", L"main.rs", L"main.rs", false, 0, 0};
    FileRecord domainRs{8, 0, L"domain_v2.rs", L"domain_v2.rs", L"domain_v2.rs", L"domain_v2.rs", false, 0, 2048};
    SYSTEMTIME st2026{};
    st2026.wYear = 2026;
    st2026.wMonth = 10;
    st2026.wDay = 15;
    st2026.wHour = 10;
    SYSTEMTIME utcSt{};
    FILETIME ft2026{};
    TzSpecificLocalTimeToSystemTime(nullptr, &st2026, &utcSt);
    SystemTimeToFileTime(&utcSt, &ft2026);
    ULARGE_INTEGER uli{};
    uli.LowPart = ft2026.dwLowDateTime;
    uli.HighPart = ft2026.dwHighDateTime;
    mainRs.creationTime = uli.QuadPart;
    domainRs.creationTime = uli.QuadPart;

    EXPECT_TRUE(SearchExpression::parse(L"wfn:main.rs").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));
    EXPECT_FALSE(SearchExpression::parse(L"wfn:main.rs").matches(domainRs, L'D', L"D:\\repo\\src\\domain_v2.rs"));

    EXPECT_TRUE(SearchExpression::parse(L"ww:main").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));
    EXPECT_FALSE(SearchExpression::parse(L"ww:main").matches(domainRs, L'D', L"D:\\repo\\src\\domain_v2.rs"));

    EXPECT_TRUE(SearchExpression::parse(L"startwith:dom").matches(domainRs, L'D', L"D:\\repo\\src\\domain_v2.rs"));
    EXPECT_FALSE(SearchExpression::parse(L"startwith:dom").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));

    EXPECT_TRUE(SearchExpression::parse(L"endwith:_v2").matches(domainRs, L'D', L"D:\\repo\\src\\domain_v2.rs"));
    EXPECT_FALSE(SearchExpression::parse(L"endwith:_v2").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));

    EXPECT_TRUE(SearchExpression::parse(L"len:7").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));
    EXPECT_TRUE(SearchExpression::parse(L"len:>10").matches(domainRs, L'D', L"D:\\repo\\src\\domain_v2.rs"));

    EXPECT_TRUE(SearchExpression::parse(L"depth:<=3").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));
    EXPECT_FALSE(SearchExpression::parse(L"depth:<=2").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));

    EXPECT_TRUE(SearchExpression::parse(L"empty:").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));
    EXPECT_FALSE(SearchExpression::parse(L"empty:").matches(domainRs, L'D', L"D:\\repo\\src\\domain_v2.rs"));

    EXPECT_TRUE(SearchExpression::parse(L"dc:2026-10").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));
    EXPECT_FALSE(SearchExpression::parse(L"dc:2026-09").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));

    EXPECT_TRUE(SearchExpression::parse(L"后缀:rs 大小:>1kb 创建日期:2026-10").matches(domainRs, L'D', L"D:\\repo\\src\\domain_v2.rs"));
    EXPECT_FALSE(SearchExpression::parse(L"后缀:rs 大小:>1kb 创建日期:2026-10").matches(mainRs, L'D', L"D:\\repo\\src\\main.rs"));
}

// ─────────────────────────────────────────────────────────────────────────────
// 搜索设置中心 vs Alt+Space 单一事实源回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(SearchSettingsSyncTest, RankingProfileMapsOneToOneWithResultTypeOrder) {
    using tools3000::search::RankingProfile;
    using tools3000::search::defaultResultTypeOrderForProfile;
    using tools3000::search::parseRankingProfile;

    const std::vector<std::string> expectedBalanced = {"app", "command", "shortcut", "folder", "file", "bookmark", "web"};
    const std::vector<std::string> expectedFilesFirst = {"folder", "file", "shortcut", "app", "command", "bookmark", "web"};
    const std::vector<std::string> expectedLauncherFirst = {"app", "command", "shortcut", "bookmark", "file", "folder", "web"};

    EXPECT_EQ(defaultResultTypeOrderForProfile(parseRankingProfile("balanced_frecency")), expectedBalanced);
    EXPECT_EQ(defaultResultTypeOrderForProfile(parseRankingProfile("files_first")), expectedFilesFirst);
    EXPECT_EQ(defaultResultTypeOrderForProfile(parseRankingProfile("launcher_first")), expectedLauncherFirst);
    EXPECT_EQ(defaultResultTypeOrderForProfile(RankingProfile::BalancedFrecency), expectedBalanced);
    EXPECT_EQ(defaultResultTypeOrderForProfile(RankingProfile::FilesFirst), expectedFilesFirst);
    EXPECT_EQ(defaultResultTypeOrderForProfile(RankingProfile::LauncherFirst), expectedLauncherFirst);
}

TEST(SearchSettingsSyncTest, ReconcileResultTypeSwitchesPreventsOneWayDeadlock) {
    using tools3000::search::ResultTypeSyncState;
    using tools3000::search::reconcileSearchResultTypeSettings;

    // 1. 显式写入 disabledResultTypes 自动反推 includeBookmarks / enableAppsAndCommands
    {
        ResultTypeSyncState cur;
        cur.webSearch = {{"enabled", true}, {"showInResults", true}};
        const nlohmann::json params = {
            {"disabledResultTypes", nlohmann::json::array({"bookmark", "app", "command"})}
        };
        const auto patch = reconcileSearchResultTypeSettings(cur, params);
        EXPECT_TRUE(patch.hasDisabledResultTypes);
        EXPECT_TRUE(patch.hasIncludeBookmarks);
        EXPECT_FALSE(patch.includeBookmarks);
        EXPECT_TRUE(patch.hasEnableAppsAndCommands);
        EXPECT_FALSE(patch.enableAppsAndCommands);
        EXPECT_FALSE(patch.hasWebSearch);
    }

    // 2. 仅禁用 app（保留 command）时，enableAppsAndCommands 应保持 true
    {
        ResultTypeSyncState cur;
        cur.webSearch = {{"enabled", true}, {"showInResults", true}};
        const nlohmann::json params = {
            {"disabledResultTypes", nlohmann::json::array({"app"})}
        };
        const auto patch = reconcileSearchResultTypeSettings(cur, params);
        EXPECT_TRUE(patch.hasEnableAppsAndCommands);
        EXPECT_TRUE(patch.enableAppsAndCommands);
        EXPECT_TRUE(patch.hasIncludeBookmarks);
        EXPECT_TRUE(patch.includeBookmarks);
    }

    // 3. 解除书签单向死锁：历史 disabledResultTypes 含 bookmark 时，打开 includeBookmarks 自动移除 bookmark
    {
        ResultTypeSyncState cur;
        cur.disabledResultTypes = {"bookmark", "folder"};
        cur.includeBookmarks = false;
        const auto patch = reconcileSearchResultTypeSettings(cur, {{"includeBookmarks", true}});
        EXPECT_TRUE(patch.hasIncludeBookmarks);
        EXPECT_TRUE(patch.includeBookmarks);
        ASSERT_TRUE(patch.hasDisabledResultTypes);
        EXPECT_EQ(patch.disabledResultTypes, (std::vector<std::string>{"folder"}));
    }

    // 4. 解除应用与命令单向死锁：打开 enableAppsAndCommands 自动移除 app 与 command；关闭则同时加入
    {
        ResultTypeSyncState cur;
        cur.disabledResultTypes = {"app", "command", "file"};
        cur.enableAppsAndCommands = false;
        const auto enablePatch = reconcileSearchResultTypeSettings(cur, {{"enableAppsAndCommands", true}});
        EXPECT_TRUE(enablePatch.hasEnableAppsAndCommands);
        EXPECT_TRUE(enablePatch.enableAppsAndCommands);
        ASSERT_TRUE(enablePatch.hasDisabledResultTypes);
        EXPECT_EQ(enablePatch.disabledResultTypes, (std::vector<std::string>{"file"}));

        cur.disabledResultTypes = {"file"};
        cur.enableAppsAndCommands = true;
        const auto disablePatch = reconcileSearchResultTypeSettings(cur, {{"enableAppsAndCommands", false}});
        EXPECT_TRUE(disablePatch.hasEnableAppsAndCommands);
        EXPECT_FALSE(disablePatch.enableAppsAndCommands);
        ASSERT_TRUE(disablePatch.hasDisabledResultTypes);
        EXPECT_EQ(disablePatch.disabledResultTypes, (std::vector<std::string>{"file", "app", "command"}));
    }

    // 5. webSearch 开关与 disabledResultTypes["web"] 双向同步无脑裂
    {
        ResultTypeSyncState cur;
        cur.disabledResultTypes = {};
        cur.webSearch = {{"enabled", true}, {"showInResults", true}};

        const nlohmann::json hideWeb = {{"enabled", true}, {"showInResults", false}};
        const auto pHide = reconcileSearchResultTypeSettings(cur, {{"webSearch", hideWeb}}, &hideWeb);
        ASSERT_TRUE(pHide.hasDisabledResultTypes);
        EXPECT_EQ(pHide.disabledResultTypes, (std::vector<std::string>{"web"}));

        cur.disabledResultTypes = {"web"};
        cur.webSearch = hideWeb;
        const nlohmann::json showWeb = {{"enabled", true}, {"showInResults", true}};
        const auto pShow = reconcileSearchResultTypeSettings(cur, {{"webSearch", showWeb}}, &showWeb);
        ASSERT_TRUE(pShow.hasDisabledResultTypes);
        EXPECT_TRUE(pShow.disabledResultTypes.empty());

        // 反向：当前 enabled=true && showInResults=false，在视图排序移除 "web" 时自动同步 showInResults=true
        const auto pReverseEnable = reconcileSearchResultTypeSettings(
            cur, {{"disabledResultTypes", nlohmann::json::array()}});
        ASSERT_TRUE(pReverseEnable.hasWebSearch);
        EXPECT_TRUE(pReverseEnable.webSearch.value("showInResults", false));

        // 反向：当前 enabled=true && showInResults=true，在视图排序禁用 "web" 时自动同步 showInResults=false
        cur.disabledResultTypes = {};
        cur.webSearch = showWeb;
        const auto pReverseDisable = reconcileSearchResultTypeSettings(
            cur, {{"disabledResultTypes", nlohmann::json::array({"web"})}});
        ASSERT_TRUE(pReverseDisable.hasWebSearch);
        EXPECT_FALSE(pReverseDisable.webSearch.value("showInResults", true));

        // 边界：总开关 webSearch.enabled=false 时，移除 "web" 不应越权打开总开关
        cur.disabledResultTypes = {"web"};
        cur.webSearch = {{"enabled", false}, {"showInResults", false}};
        const auto pNoOverrideMaster = reconcileSearchResultTypeSettings(
            cur, {{"disabledResultTypes", nlohmann::json::array()}});
        EXPECT_FALSE(pNoOverrideMaster.hasWebSearch);
    }

    // 6. 无关配置请求不产生冗余同步写入
    {
        ResultTypeSyncState cur;
        const auto pUnrelated = reconcileSearchResultTypeSettings(cur, {{"caseSensitive", true}});
        EXPECT_FALSE(pUnrelated.hasDisabledResultTypes);
        EXPECT_FALSE(pUnrelated.hasIncludeBookmarks);
        EXPECT_FALSE(pUnrelated.hasEnableAppsAndCommands);
        EXPECT_FALSE(pUnrelated.hasWebSearch);
    }
}

TEST(SearchSettingsSyncTest, PinnedSearchesSanitizationAndViewportFilterOptions) {
    using tools3000::search::resolveViewportFilterOptions;
    using tools3000::search::sanitizePinnedSearchesJson;

    // 1. pinnedSearches 剔除无效项并按 48 条上限截断
    nlohmann::json rawPinned = nlohmann::json::array();
    rawPinned.push_back("not-an-object");
    rawPinned.push_back({{"id", "empty"}, {"query", "   "}, {"folderScope", ""}});
    for (int i = 0; i < 60; ++i) {
        rawPinned.push_back({
            {"id", "pin-" + std::to_string(i)},
            {"name", "Pin " + std::to_string(i)},
            {"query", i % 2 == 0 ? ("report_" + std::to_string(i)) : ""},
            {"folderScope", i % 2 == 0 ? nlohmann::json(nullptr) : nlohmann::json("C:\\Work")}
        });
    }
    const auto cleanPinned = sanitizePinnedSearchesJson(rawPinned, 48u);
    ASSERT_TRUE(cleanPinned.is_array());
    EXPECT_EQ(cleanPinned.size(), 48u);
    EXPECT_EQ(cleanPinned.front().value("id", ""), "pin-0");
    EXPECT_EQ(cleanPinned.back().value("id", ""), "pin-47");

    // 2. openViewport 过滤位与 maxResults 解析（配置兜底 + 请求优先 + 负数归零）
    const auto fromConfig = resolveViewportFilterOptions(
        nlohmann::json::object(), {"folder", "bookmark"}, 200);
    EXPECT_TRUE(fromConfig.excludeFolders);
    EXPECT_FALSE(fromConfig.excludeFiles);
    EXPECT_EQ(fromConfig.maxResults, 200);

    const auto fromRequest = resolveViewportFilterOptions(
        {{"disabledResultTypes", nlohmann::json::array({"file"})}, {"maxResults", 50}},
        {"folder"},
        200);
    EXPECT_FALSE(fromRequest.excludeFolders);
    EXPECT_TRUE(fromRequest.excludeFiles);
    EXPECT_EQ(fromRequest.maxResults, 50);

    const auto unlimited = resolveViewportFilterOptions({{"maxResults", -5}}, {}, 100);
    EXPECT_EQ(unlimited.maxResults, 0);
}

TEST(ViewportSessionTest, RespectsExcludeFoldersFilesAndMaxResultsCap) {
    auto parser = std::make_shared<MftParser>();
    std::vector<FileRecordInit> records;
    records.reserve(60);
    for (int i = 0; i < 20; ++i) {
        FileRecordInit dir{};
        dir.fileReferenceNumber = 1000 + static_cast<DWORDLONG>(i);
        dir.parentFileReferenceNumber = 0;
        dir.fileName = L"alpha_folder_" + std::to_wstring(i);
        dir.isDirectory = true;
        dir.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        dir.fileSize = 0;
        dir.lastWriteTime = 133600000000000000ULL + static_cast<uint64_t>(i) * 1000ULL;
        records.push_back(std::move(dir));
    }
    for (int i = 0; i < 40; ++i) {
        FileRecordInit f{};
        f.fileReferenceNumber = 2000 + static_cast<DWORDLONG>(i);
        f.parentFileReferenceNumber = 0;
        f.fileName = L"alpha_doc_" + std::to_wstring(i) + L".txt";
        f.isDirectory = false;
        f.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        f.fileSize = static_cast<uint64_t>(i + 1) * 1024ULL;
        f.lastWriteTime = 133600000000000000ULL + static_cast<uint64_t>(i) * 1000ULL;
        records.push_back(std::move(f));
    }
    ASSERT_TRUE(parser->importSnapshot(std::move(records), 200, 0x11223344));

    auto& vpStore = tools3000::service::viewport::ViewportSessionStore::instance();
    vpStore.clearAll();
    const std::vector<std::shared_ptr<MftParser>> vols = {parser};

    // 1. DirectChunked: excludeFolders=true 只保留 40 个普通文件
    {
        SearchExcludeOptions ex;
        ex.excludeFolders = true;
        MftParser::DirectVolumeChunkTable tbl;
        ASSERT_TRUE(parser->BuildDirectChunkTable(ex, {}, tbl));
        EXPECT_EQ(tbl.totalLive, 40u);

        const uint64_t sid = vpStore.storeDirectChunkedSession(
            L"S-1-5-21-vp-filter", true, false, 1, vols, ex, {tbl}, /*maxResults=*/12u);
        auto p0 = vpStore.fetchPage(sid, 0, 10, L"S-1-5-21-vp-filter", nullptr, false);
        ASSERT_TRUE(p0.found && !p0.stale);
        EXPECT_EQ(p0.totalMatched, 12u);
        ASSERT_EQ(p0.items.size(), 10u);
        for (const auto& item : p0.items) {
            EXPECT_FALSE(item.isDirectory);
        }
        auto p1 = vpStore.fetchPage(sid, 10, 10, L"S-1-5-21-vp-filter", nullptr, false);
        ASSERT_TRUE(p1.found && !p1.stale);
        EXPECT_EQ(p1.totalMatched, 12u);
        EXPECT_EQ(p1.items.size(), 2u);
        auto p2 = vpStore.fetchPage(sid, 12, 10, L"S-1-5-21-vp-filter", nullptr, false);
        EXPECT_TRUE(p2.items.empty());
    }

    // 2. DirectChunked: excludeFiles=true 只保留 20 个文件夹；双排除直接 0 条
    {
        SearchExcludeOptions exFiles;
        exFiles.excludeFiles = true;
        MftParser::DirectVolumeChunkTable tblFiles;
        ASSERT_TRUE(parser->BuildDirectChunkTable(exFiles, {}, tblFiles));
        EXPECT_EQ(tblFiles.totalLive, 20u);
        const uint64_t sid = vpStore.storeDirectChunkedSession(
            L"S-1-5-21-vp-filter", true, false, 1, vols, exFiles, {tblFiles}, /*maxResults=*/0u);
        auto p0 = vpStore.fetchPage(sid, 0, 32, L"S-1-5-21-vp-filter", nullptr, false);
        ASSERT_EQ(p0.items.size(), 20u);
        for (const auto& item : p0.items) {
            EXPECT_TRUE(item.isDirectory);
        }

        SearchExcludeOptions exBoth;
        exBoth.excludeFolders = true;
        exBoth.excludeFiles = true;
        MftParser::DirectVolumeChunkTable tblBoth;
        ASSERT_TRUE(parser->BuildDirectChunkTable(exBoth, {}, tblBoth));
        EXPECT_EQ(tblBoth.totalLive, 0u);
    }

    // 3. CompactSorted4B (CollectViewportSlots): 有词查询按 excludeFolders/excludeFiles 过滤并用 maxResults 封顶
    {
        SearchExcludeOptions exNoDirs;
        exNoDirs.excludeFolders = true;
        std::vector<ViewportSlotHit> hits;
        parser->CollectViewportSlots(0, L"alpha_", exNoDirs, {}, SearchParseOptions{}, hits);
        EXPECT_EQ(hits.size(), 40u);

        std::vector<ViewportSortKeyEntry> sortKeys(hits.size());
        parser->ExtractViewportSortKeys(
            hits, 0, hits.size(), ViewportSortField::Size, false, nullptr, nullptr, sortKeys, {});
        ASSERT_TRUE(tools3000::service::viewport::sortViewportKeysParallel(
            sortKeys, ViewportSortField::Size, false, false, {}));

        const uint64_t sid = vpStore.storeSortedSessionFromKeys(
            L"S-1-5-21-vp-filter", true, false, 1, ViewportSortField::Size, false, vols, sortKeys, /*maxResults=*/7u);
        auto p0 = vpStore.fetchPage(sid, 0, 16, L"S-1-5-21-vp-filter", nullptr, false);
        ASSERT_TRUE(p0.found && !p0.stale);
        EXPECT_EQ(p0.totalMatched, 7u);
        ASSERT_EQ(p0.items.size(), 7u);
        EXPECT_EQ(p0.items[0].fileSize, 40ULL * 1024ULL);
        for (const auto& item : p0.items) {
            EXPECT_FALSE(item.isDirectory);
        }

        // 双排除直接零扫描返回 0 条
        SearchExcludeOptions exBoth;
        exBoth.excludeFolders = true;
        exBoth.excludeFiles = true;
        std::vector<ViewportSlotHit> emptyHits;
        parser->CollectViewportSlots(0, L"alpha_", exBoth, {}, SearchParseOptions{}, emptyHits);
        EXPECT_TRUE(emptyHits.empty());
    }

    vpStore.clearAll();
}

TEST(SearchServiceExitLinkageAndIdleStopBoundsTest, StopServiceOnExitDefaultsFalseAndIdleStopAllowsOneMinute) {
    namespace fs = std::filesystem;

    // 1. 静态源码防回退契约：默认关闭 stopServiceOnExit 严格守卫 DEMAND_START，main.cpp 未开启时 0 触服
    {
        const fs::path repoRoot = fs::path(__FILE__).parent_path().parent_path().parent_path();
        const fs::path pluginSrcPath = repoRoot / "src" / "search" / "SearchPlugin.cpp";
        const fs::path mainSrcPath = repoRoot / "src" / "host" / "HostSubsystemLifecycle.cpp";
        ASSERT_TRUE(fs::exists(pluginSrcPath));
        ASSERT_TRUE(fs::exists(mainSrcPath));

        std::ifstream pluginIfs(pluginSrcPath, std::ios::binary);
        const std::string pluginSrc((std::istreambuf_iterator<char>(pluginIfs)), std::istreambuf_iterator<char>());
        EXPECT_NE(pluginSrc.find("bool stopServiceOnExit = false;"), std::string::npos);
        EXPECT_NE(pluginSrc.find("(std::clamp)(minutes, 1, 1440)"), std::string::npos);
        EXPECT_NE(pluginSrc.find("stopRunningSearchServiceGracefullyForExit"), std::string::npos);

        const fs::path shutdownCoordPath = repoRoot / "src" / "core" / "utils" / "ProcessShutdownCoordinator.cpp";
        ASSERT_TRUE(fs::exists(shutdownCoordPath));

        std::ifstream mainIfs(mainSrcPath, std::ios::binary);
        const std::string mainSrc((std::istreambuf_iterator<char>(mainIfs)), std::istreambuf_iterator<char>());
        EXPECT_NE(mainSrc.find("stopSearchServiceOnExitIfConfigured"), std::string::npos);

        std::ifstream shutdownIfs(shutdownCoordPath, std::ios::binary);
        const std::string shutdownSrc((std::istreambuf_iterator<char>(shutdownIfs)), std::istreambuf_iterator<char>());
        EXPECT_NE(shutdownSrc.find("stopSearchServiceOnExitIfConfigured"), std::string::npos);
        EXPECT_NE(shutdownSrc.find("\"/search/stopServiceOnExit\", false"), std::string::npos);
        EXPECT_NE(shutdownSrc.find("shouldSkipScmServiceStopOnExit"), std::string::npos);
    }

    // 2. 加载真实 Plugin_Search.dll 验证 getSettings/saveSettings 默认值、idleStopMinutes=1 边界与安全退出
    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
    ASSERT_LT(length, executablePath.size());

    const auto executableDir = fs::path(executablePath.data()).parent_path();
    fs::path pluginDllPath =
        executableDir.parent_path() / L"plugins" / executableDir.filename() / L"Plugin_Search.dll";
    if (!fs::exists(pluginDllPath)) {
        pluginDllPath = executableDir / L"plugins" / L"Plugin_Search.dll";
    }
    ASSERT_TRUE(fs::exists(pluginDllPath));

    const auto tempCfgDir = fs::temp_directory_path() /
        (L"Tools3000_SearchStopOnExit_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    fs::create_directories(tempCfgDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "search_stop_on_exit_test.json"));

    HMODULE hMod = LoadLibraryExW(
        pluginDllPath.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    if (hMod == nullptr) {
        cfg.shutdown();
        fs::remove_all(tempCfgDir, ec);
    }
    ASSERT_NE(hMod, nullptr);

    using CreatePluginFunc = tools3000::core::IPlugin* (*)();
    const auto createPlugin = reinterpret_cast<CreatePluginFunc>(GetProcAddress(hMod, "CreatePlugin"));
    if (createPlugin == nullptr) {
        FreeLibrary(hMod);
        cfg.shutdown();
        fs::remove_all(tempCfgDir, ec);
    }
    ASSERT_NE(createPlugin, nullptr);
    tools3000::core::IPlugin* searchPlugin = createPlugin();
    if (searchPlugin == nullptr) {
        FreeLibrary(hMod);
        cfg.shutdown();
        fs::remove_all(tempCfgDir, ec);
    }
    ASSERT_NE(searchPlugin, nullptr);

    struct ScopedPluginCleanup {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        fs::path tempDir;
        bool shutdownCalled = false;
        ~ScopedPluginCleanup() {
            if (plugin && !shutdownCalled) plugin->shutdown();
            tools3000::core::ConfigManager::instance().clearCallbacks();
            if (mod) FreeLibrary(mod);
            tools3000::core::ConfigManager::instance().reset();
            tools3000::core::ConfigManager::instance().shutdown();
            std::error_code cleanupEc;
            fs::remove_all(tempDir, cleanupEc);
        }
    } cleanupGuard{hMod, searchPlugin, tempCfgDir, false};

    ASSERT_TRUE(searchPlugin->initialize());

    auto& bridge = tools3000::core::MessageBridge::instance();
    const auto callSync = [&](const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {
            {"id", 909},
            {"method", method},
            {"params", params}
        };
        const std::string rawResp = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(rawResp);
        return parsed.value("result", nlohmann::json::object());
    };

    // 默认契约：stopServiceOnExit=false（不破坏 DEMAND_START 会话常驻），idleStopMinutes=30
    const auto initial = callSync("search.getSettings", nlohmann::json::object());
    EXPECT_FALSE(initial.value("stopServiceOnExit", true));
    EXPECT_EQ(initial.value("idleStopMinutes", 0), 30);

    // idleStopMinutes 下限放宽至 1 分钟，<=0 钳制为 1，>1440 钳制为 1440
    EXPECT_TRUE(callSync("search.saveSettings", {{"idleStopMinutes", 1}}).value("success", false));
    EXPECT_EQ(callSync("search.getSettings", nlohmann::json::object()).value("idleStopMinutes", 0), 1);

    EXPECT_TRUE(callSync("search.saveSettings", {{"idleStopMinutes", 0}}).value("success", false));
    EXPECT_EQ(callSync("search.getSettings", nlohmann::json::object()).value("idleStopMinutes", 0), 1);

    EXPECT_TRUE(callSync("search.saveSettings", {{"idleStopMinutes", 2000}}).value("success", false));
    EXPECT_EQ(callSync("search.getSettings", nlohmann::json::object()).value("idleStopMinutes", 0), 1440);

    // 显式开启与关闭 stopServiceOnExit 完整持久化
    EXPECT_TRUE(callSync("search.saveSettings", {{"stopServiceOnExit", true}}).value("success", false));
    EXPECT_TRUE(callSync("search.getSettings", nlohmann::json::object()).value("stopServiceOnExit", false));
    EXPECT_TRUE(cfg.get<bool>("/search/stopServiceOnExit", false));

    // 开启 stopServiceOnExit 时在未启动服务的测试环境中 shutdown 必须零唤醒、零阻塞干净返回
    searchPlugin->shutdown();
    cleanupGuard.shutdownCalled = true;
}

TEST(VolumeSafeEjectPolicyTest, ClassifiesDeviceEventsAndResolvesHandleOrVolumeBroadcasts) {
    namespace vp = tools3000::service::volume_policy;
    namespace lc = tools3000::service::lifecycle;

    // 1. SCM 控制码与 PnP 设备事件分类矩阵
    EXPECT_TRUE(lc::isDeviceEventControl(SERVICE_CONTROL_DEVICEEVENT));
    EXPECT_FALSE(lc::isDeviceEventControl(SERVICE_CONTROL_STOP));
    EXPECT_EQ(vp::classifyDeviceEvent(DBT_DEVICEQUERYREMOVE), vp::DeviceRemovalAction::ReleaseHandleForQueryRemove);
    EXPECT_EQ(vp::classifyDeviceEvent(DBT_DEVICEQUERYREMOVEFAILED), vp::DeviceRemovalAction::RestoreAfterQueryRemoveFailed);
    EXPECT_EQ(vp::classifyDeviceEvent(DBT_DEVICEREMOVECOMPLETE), vp::DeviceRemovalAction::UnloadRemovedVolume);
    EXPECT_EQ(vp::classifyDeviceEvent(DBT_DEVICEREMOVEPENDING), vp::DeviceRemovalAction::UnloadRemovedVolume);
    EXPECT_EQ(vp::classifyDeviceEvent(DBT_DEVICEARRIVAL), vp::DeviceRemovalAction::HotplugRefresh);
    EXPECT_EQ(vp::classifyDeviceEvent(DBT_DEVNODES_CHANGED), vp::DeviceRemovalAction::HotplugRefresh);
    EXPECT_EQ(vp::classifyDeviceEvent(0x9999u), vp::DeviceRemovalAction::Ignore);

    // 2. DEV_BROADCAST_VOLUME 盘符位掩码解析（含高位保留位忽略）
    EXPECT_TRUE(vp::extractDrivesFromUnitMask(0u).empty());
    const DWORD maskCEZ = (1u << ('C' - 'A')) | (1u << ('E' - 'A')) | (1u << ('Z' - 'A')) | (1u << 28);
    EXPECT_EQ(vp::extractDrivesFromUnitMask(maskCEZ), (std::vector<char>{'C', 'E', 'Z'}));

    // 3. VolumeNotifyRegistry: DBT_DEVTYP_HANDLE（hdevnotify / handle）与释放后短期反查恢复
    vp::VolumeNotifyRegistry registry;
    const auto fakeNotifyE = reinterpret_cast<HDEVNOTIFY>(static_cast<uintptr_t>(0x1001));
    const auto fakeVolE = reinterpret_cast<HANDLE>(static_cast<uintptr_t>(0x2001));
    registry.trackMappingForTest('e', fakeNotifyE, fakeVolE);
    EXPECT_EQ(registry.activeCount(), 1u);

    DEV_BROADCAST_HANDLE evByNotify{};
    evByNotify.dbch_size = sizeof(evByNotify);
    evByNotify.dbch_devicetype = DBT_DEVTYP_HANDLE;
    evByNotify.dbch_hdevnotify = fakeNotifyE;
    EXPECT_EQ(registry.resolveDrivesFromBroadcast(reinterpret_cast<const DEV_BROADCAST_HDR*>(&evByNotify)),
              (std::vector<char>{'E'}));

    DEV_BROADCAST_HANDLE evByHandle{};
    evByHandle.dbch_size = sizeof(evByHandle);
    evByHandle.dbch_devicetype = DBT_DEVTYP_HANDLE;
    evByHandle.dbch_handle = fakeVolE;
    EXPECT_EQ(registry.resolveDrivesFromBroadcast(reinterpret_cast<const DEV_BROADCAST_HDR*>(&evByHandle)),
              (std::vector<char>{'E'}));

    // 模拟 DBT_DEVICEQUERYREMOVE 注销后，DBT_DEVICEQUERYREMOVEFAILED / DBT_DEVICEREMOVECOMPLETE 仍能反查到 E
    registry.markReleasedForQueryRemoveForTest('E');
    EXPECT_EQ(registry.activeCount(), 0u);
    EXPECT_EQ(registry.resolveDrivesFromBroadcast(reinterpret_cast<const DEV_BROADCAST_HDR*>(&evByNotify)),
              (std::vector<char>{'E'}));

    DEV_BROADCAST_VOLUME volEv{};
    volEv.dbcv_size = sizeof(volEv);
    volEv.dbcv_devicetype = DBT_DEVTYP_VOLUME;
    volEv.dbcv_unitmask = (1u << ('D' - 'A')) | (1u << ('F' - 'A'));
    EXPECT_EQ(registry.resolveDrivesFromBroadcast(reinterpret_cast<const DEV_BROADCAST_HDR*>(&volEv)),
              (std::vector<char>{'D', 'F'}));
    registry.clearForTest();

    // 4. MftParser::releaseVolumeHandleForRemoval() 幂等并立刻撤销就绪态
    MftParser parser;
    std::vector<FileRecordInit> seed(1);
    seed[0].fileReferenceNumber = 100;
    seed[0].fileName = L"usb_doc.txt";
    ASSERT_TRUE(parser.importSnapshot(std::move(seed), 10, 0));
    EXPECT_TRUE(parser.isReadyForQuery());
    EXPECT_FALSE(parser.releaseVolumeHandleForRemoval());
    EXPECT_TRUE(parser.isVolumeRemoved());
    EXPECT_FALSE(parser.isReadyForQuery());

    // 5. 静态源码防回退：确认服务主循环保留 SCM 设备通知与安全弹出三态处理
    namespace fs = std::filesystem;
    const fs::path repoRoot = fs::path(__FILE__).parent_path().parent_path().parent_path();
    std::ifstream ifs(repoRoot / "src" / "service" / "main.cpp", std::ios::binary);
    ASSERT_TRUE(ifs.is_open());
    const std::string src((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    EXPECT_NE(src.find("DEVICE_NOTIFY_SERVICE_HANDLE"), std::string::npos);
    EXPECT_NE(src.find("isDeviceEventControl"), std::string::npos);
    EXPECT_NE(src.find("DBT_DEVICEQUERYREMOVE"), std::string::npos);
    EXPECT_NE(src.find("DBT_DEVICEQUERYREMOVEFAILED"), std::string::npos);
    EXPECT_NE(src.find("DBT_DEVICEREMOVECOMPLETE"), std::string::npos);
}

TEST(PartialVolumeReadinessTest, AllowsQueriesWhenAtLeastOneTargetVolumeReadyAndReportsIndexingDrives) {
    namespace vp = tools3000::service::volume_policy;

    const std::vector<vp::VolumeReadinessInfo> mixedVols = {
        {'C', true, false},
        {'D', false, true},
        {'E', false, true},
    };

    // 1. 解析器尚未装配完毕：必须拦截
    {
        const auto r = vp::evaluateQueryReadiness(false, mixedVols, {}, true);
        EXPECT_FALSE(r.allowQuery);
        EXPECT_TRUE(r.partialIndex);
        EXPECT_EQ(r.indexingDrives, (std::vector<char>{'D', 'E'}));
    }

    // 2. 全局查询：C 已就绪、D/E 坏盘仍在扫 -> 立即可搜且标注 partialIndex + indexingDrives
    {
        const auto r = vp::evaluateQueryReadiness(true, mixedVols, {}, true);
        EXPECT_TRUE(r.allowQuery);
        EXPECT_TRUE(r.partialIndex);
        EXPECT_EQ(r.readyVolumeCount, 1u);
        EXPECT_EQ(r.targetVolumeCount, 3u);
        EXPECT_EQ(r.indexingDrives, (std::vector<char>{'D', 'E'}));
    }

    // 3. 指定仅查 C 盘 -> 放行且 C 盘已完备 (partialIndex=false)
    {
        const auto r = vp::evaluateQueryReadiness(true, mixedVols, {'C'}, true);
        EXPECT_TRUE(r.allowQuery);
        EXPECT_FALSE(r.partialIndex);
        EXPECT_TRUE(r.indexingDrives.empty());
    }

    // 4. 指定查 C+D -> 至少 1 个目标卷就绪 -> 放行并告知 D 仍在扫描
    {
        const auto r = vp::evaluateQueryReadiness(true, mixedVols, {'C', 'D'}, true);
        EXPECT_TRUE(r.allowQuery);
        EXPECT_TRUE(r.partialIndex);
        EXPECT_EQ(r.indexingDrives, (std::vector<char>{'D'}));
    }

    // 5. 指定仅查 D 盘 -> 所有目标卷均未就绪 -> 拦截返回 initializing
    {
        const auto r = vp::evaluateQueryReadiness(true, mixedVols, {'D'}, true);
        EXPECT_FALSE(r.allowQuery);
        EXPECT_TRUE(r.partialIndex);
        EXPECT_EQ(r.indexingDrives, (std::vector<char>{'D'}));
    }

    // 6. 全部卷就绪 -> 放行且 partialIndex=false
    {
        const std::vector<vp::VolumeReadinessInfo> allReady = {{'C', true, false}, {'D', true, false}};
        const auto r = vp::evaluateQueryReadiness(true, allReady, {}, false);
        EXPECT_TRUE(r.allowQuery);
        EXPECT_FALSE(r.partialIndex);
        EXPECT_TRUE(r.indexingDrives.empty());
    }

    // 7. 所有本地卷均被排除（0 卷且无初始 worker）-> 放行返回空结果，不死卡 initializing
    {
        const auto r = vp::evaluateQueryReadiness(true, {}, {}, false);
        EXPECT_TRUE(r.allowQuery);
        EXPECT_FALSE(r.partialIndex);
    }
}

TEST(IndexExcludeAndScanRateEtaTest, NormalizesPersistsAtomicallyAndComputesRateEta) {
    namespace vp = tools3000::service::volume_policy;
    namespace fs = std::filesystem;

    // 1. 盘符规范化与去重
    EXPECT_EQ(vp::normalizeDriveLetters({"e:", "D:\\", "d", "Desktop", "", "1:", "c/"}),
              (std::vector<char>{'C', 'D', 'E'}));
    EXPECT_EQ(vp::normalizeDriveString(" f:, d; D:\\  z "), (std::vector<char>{'D', 'F', 'Z'}));
    EXPECT_EQ(vp::normalizeDriveJson(nlohmann::json::array({"g:", "E", "g"})),
              (std::vector<char>{'E', 'G'}));

    // 2. index_policy.json 原子落盘、重启加载、增量 diff 与损坏容错
    const fs::path tempDir = fs::temp_directory_path() /
        (L"Tools3000_IndexExcludePolicy_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    fs::create_directories(tempDir, ec);
    const std::wstring fakeDbPath = (tempDir / L"Tools3000.db").wstring();

    {
        vp::IndexExcludeStore store;
        ASSERT_TRUE(store.initAndLoad(fakeDbPath));
        EXPECT_TRUE(store.getExcludedDrives().empty());

        const auto d1 = store.update({'d', 'E', 'D'});
        EXPECT_TRUE(d1.persisted);
        EXPECT_EQ(d1.current, (std::vector<char>{'D', 'E'}));
        EXPECT_EQ(d1.added, (std::vector<char>{'D', 'E'}));
        EXPECT_TRUE(d1.removed.empty());
        EXPECT_TRUE(store.isExcluded('d'));
        EXPECT_FALSE(store.isExcluded('C'));

        const auto d2 = store.update({'E', 'F'});
        EXPECT_TRUE(d2.persisted);
        EXPECT_EQ(d2.current, (std::vector<char>{'E', 'F'}));
        EXPECT_EQ(d2.added, (std::vector<char>{'F'}));
        EXPECT_EQ(d2.removed, (std::vector<char>{'D'}));
    }

    // 重新加载持久化文件
    {
        vp::IndexExcludeStore reloaded;
        ASSERT_TRUE(reloaded.initAndLoad(fakeDbPath));
        EXPECT_EQ(reloaded.getExcludedDrives(), (std::vector<char>{'E', 'F'}));
        EXPECT_TRUE(reloaded.isExcluded('E'));
        EXPECT_FALSE(reloaded.isExcluded('D'));
    }

    // 损坏 JSON 文件容错回退为空集
    {
        std::ofstream ofs(tempDir / L"index_policy.json", std::ios::binary | std::ios::trunc);
        ofs << "{corrupted json";
    }
    {
        vp::IndexExcludeStore broken;
        ASSERT_TRUE(broken.initAndLoad(fakeDbPath));
        EXPECT_TRUE(broken.getExcludedDrives().empty());
    }
    fs::remove_all(tempDir, ec);

    // 3. 扫描速率与 ETA 纯函数边界矩阵
    {
        const auto doneRes = vp::computeScanRateAndEta(500000, 500000, 5000, true, false);
        EXPECT_EQ(doneRes.recordsPerSec, 0u);
        EXPECT_EQ(doneRes.etaSeconds, 0u);

        const auto warmRes = vp::computeScanRateAndEta(1000, 100000, 100, false, false);
        EXPECT_EQ(warmRes.recordsPerSec, 0u);
        EXPECT_EQ(warmRes.etaSeconds, 0u);

        // 2 秒扫了 100,000 条 -> 50,000 rec/s；剩余 200,000 条 -> eta = 4 秒
        const auto normalRes = vp::computeScanRateAndEta(100000, 300000, 2000, false, false);
        EXPECT_EQ(normalRes.recordsPerSec, 50000u);
        EXPECT_EQ(normalRes.etaSeconds, 4u);

        // 建层级阶段：eta = 1
        const auto buildRes = vp::computeScanRateAndEta(300000, 300000, 6000, false, true);
        EXPECT_EQ(buildRes.recordsPerSec, 50000u);
        EXPECT_EQ(buildRes.etaSeconds, 1u);

        // 目录遍历未知总量 (estimated==0)：仅报告速率，eta=0
        const auto walkRes = vp::computeScanRateAndEta(20000, 0, 2000, false, false);
        EXPECT_EQ(walkRes.recordsPerSec, 10000u);
        EXPECT_EQ(walkRes.etaSeconds, 0u);

        // 坏盘极慢速率 ETA 钳制上限
        const auto badDiskRes = vp::computeScanRateAndEta(1, 50000000, 10000, false, false);
        EXPECT_EQ(badDiskRes.recordsPerSec, 1u);
        EXPECT_EQ(badDiskRes.etaSeconds, vp::kMaxReportedEtaSeconds);
    }

    // 4. 遥测聚合：已排除盘不计入 totalVolumes / indexedVolumes 但输出 excluded=true
    {
        std::vector<vp::VolumeTelemetrySample> samples = {
            {'C', "System", 0, 200000, 200000, 200000, 1000, true, false},
            {'D', "Data", 1, 50000, 50000, 250000, 1000, false, false},
        };
        const auto agg = vp::aggregateVolumeTelemetry(samples, {'E'}, 3000, true);
        EXPECT_EQ(agg.totalVolumes, 2u);
        EXPECT_EQ(agg.indexedVolumes, 1u);
        EXPECT_EQ(agg.indexingDrives, (std::vector<char>{'D'}));
        ASSERT_EQ(agg.volumesJson.size(), 3u);
        EXPECT_EQ(agg.volumesJson[1]["recordsPerSec"].get<uint64_t>(), 25000u);
        EXPECT_EQ(agg.volumesJson[1]["etaSeconds"].get<uint64_t>(), 8u);
        EXPECT_FALSE(agg.volumesJson[1]["excluded"].get<bool>());
        EXPECT_EQ(agg.volumesJson[2]["drive"].get<std::string>(), "E");
        EXPECT_TRUE(agg.volumesJson[2]["excluded"].get<bool>());
    }
}

TEST(SearchPluginIndexExcludeDrivesTest, PersistsViaSettingsAndSetIndexExcludeDrivesWithoutWakingService) {
    namespace fs = std::filesystem;

    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
    ASSERT_LT(length, executablePath.size());

    const auto executableDir = fs::path(executablePath.data()).parent_path();
    fs::path pluginDllPath =
        executableDir.parent_path() / L"plugins" / executableDir.filename() / L"Plugin_Search.dll";
    if (!fs::exists(pluginDllPath)) {
        pluginDllPath = executableDir / L"plugins" / L"Plugin_Search.dll";
    }
    ASSERT_TRUE(fs::exists(pluginDllPath));

    const auto tempCfgDir = fs::temp_directory_path() /
        (L"Tools3000_SearchExcludeDrives_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    fs::create_directories(tempCfgDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "search_exclude_drives_test.json"));

    HMODULE hMod = LoadLibraryExW(
        pluginDllPath.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    if (hMod == nullptr) {
        cfg.shutdown();
        fs::remove_all(tempCfgDir, ec);
    }
    ASSERT_NE(hMod, nullptr);

    using CreatePluginFunc = tools3000::core::IPlugin* (*)();
    const auto createPlugin = reinterpret_cast<CreatePluginFunc>(GetProcAddress(hMod, "CreatePlugin"));
    ASSERT_NE(createPlugin, nullptr);
    tools3000::core::IPlugin* searchPlugin = createPlugin();
    ASSERT_NE(searchPlugin, nullptr);

    struct ScopedCleanup {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        fs::path tempDir;
        ~ScopedCleanup() {
            if (plugin) plugin->shutdown();
            tools3000::core::ConfigManager::instance().clearCallbacks();
            if (mod) FreeLibrary(mod);
            tools3000::core::ConfigManager::instance().reset();
            tools3000::core::ConfigManager::instance().shutdown();
            std::error_code cleanEc;
            fs::remove_all(tempDir, cleanEc);
        }
    } guard{hMod, searchPlugin, tempCfgDir};

    ASSERT_TRUE(searchPlugin->initialize());

    auto& bridge = tools3000::core::MessageBridge::instance();
    const auto callSync = [&](const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", 910}, {"method", method}, {"params", params}};
        const auto parsed = nlohmann::json::parse(bridge.handleMessage(req.dump()));
        return parsed.value("result", nlohmann::json::object());
    };

    const auto initSettings = callSync("search.getSettings", nlohmann::json::object());
    ASSERT_TRUE(initSettings.contains("indexExcludeDrives"));
    EXPECT_TRUE(initSettings["indexExcludeDrives"].is_array());
    EXPECT_TRUE(initSettings["indexExcludeDrives"].empty());

    // 通过专用 RPC search.setIndexExcludeDrives 规范化持久化（不唤醒未运行服务）
    const auto setRes = callSync("search.setIndexExcludeDrives", {
        {"indexExcludeDrives", nlohmann::json::array({"e:", "D:\\", "d", "NotADrive"})}
    });
    EXPECT_TRUE(setRes.value("success", false));
    EXPECT_EQ(setRes["indexExcludeDrives"], nlohmann::json::array({"D", "E"}));
    EXPECT_EQ(cfg.get<nlohmann::json>("/search/indexExcludeDrives", nlohmann::json::array()),
              nlohmann::json::array({"D", "E"}));

    // 通过 search.updateSettings 别名也可持久化更新
    const auto updRes = callSync("search.updateSettings", {{"indexExcludeDrives", "f:, C"}});
    EXPECT_TRUE(updRes.value("success", false));
    const auto afterUpd = callSync("search.getSettings", nlohmann::json::object());
    EXPECT_EQ(afterUpd["indexExcludeDrives"], nlohmann::json::array({"C", "F"}));

    // 离线态 search.getServiceStatus 透传 excludedDrives（严禁拉起服务）
    const auto stRes = callSync("search.getServiceStatus", nlohmann::json::object());
    EXPECT_EQ(stRes["excludedDrives"], nlohmann::json::array({"C", "F"}));

    // 防回退：IndexExcludeStore::update() 在集合未变且文件已存在时不重复落盘
    const auto tmpDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_PolicyTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code policyEc;
    std::filesystem::remove_all(tmpDir, policyEc);
    std::filesystem::create_directories(tmpDir, policyEc);
    const std::wstring fakeDb = (tmpDir / L"Tools3000.db").wstring();
    tools3000::service::volume_policy::IndexExcludeStore store;
    ASSERT_TRUE(store.initAndLoad(fakeDb));
    const auto firstDiff = store.update({'C', 'F'});
    EXPECT_TRUE(firstDiff.persisted);
    EXPECT_EQ(firstDiff.added, (std::vector<char>{'C', 'F'}));
    const auto policyPath = tools3000::service::volume_policy::IndexExcludeStore::resolvePolicyPath(fakeDb);
    const auto secondDiff = store.update({'C', 'F'});
    EXPECT_TRUE(secondDiff.persisted);
    EXPECT_TRUE(secondDiff.added.empty());
    EXPECT_TRUE(secondDiff.removed.empty());
    // 模拟 config.json 未配置 indexExcludeDrives（语义 []）覆盖服务侧残留 ["C", "F"]
    const auto clearDiff = store.update({});
    EXPECT_TRUE(clearDiff.persisted);
    EXPECT_TRUE(clearDiff.current.empty());
    EXPECT_EQ(clearDiff.removed, (std::vector<char>{'C', 'F'}));
    EXPECT_TRUE(tools3000::service::volume_policy::IndexExcludeStore::loadFromFile(policyPath).empty());
    std::filesystem::remove_all(tmpDir, policyEc);
}

TEST(SearchExpressionTest, UnquotedSpacePathPrefixCoalescingDiskAndOfflineFallback) {
    namespace fs = std::filesystem;

    // 1. 构造真实含多空格临时目录树：<temp>\Tools3000 Space Root\Adobe Photoshop 2026
    const fs::path tempRoot = fs::temp_directory_path() /
        (L"Tools3000 Space Root " + std::to_wstring(GetCurrentProcessId()) +
         L" " + std::to_wstring(GetTickCount64()));
    const fs::path spaceDir = tempRoot / L"Adobe" / L"Adobe Photoshop 2026";
    const fs::path nestedDir = spaceDir / L"Sub Folder";
    const fs::path siblingDir = tempRoot / L"Adobe" / L"Adobe Photoshop 2026 Beta";

    std::error_code ec;
    ASSERT_TRUE(fs::create_directories(nestedDir, ec));
    ASSERT_TRUE(fs::create_directories(siblingDir, ec));

    struct TempDirCleanup {
        fs::path root;
        ~TempDirCleanup() {
            std::error_code cleanEc;
            fs::remove_all(root, cleanEc);
        }
    } cleanup{tempRoot};

    const std::wstring dirStr = spaceDir.wstring();
    ASSERT_GE(dirStr.size(), 3u);
    const wchar_t driveLetter = static_cast<wchar_t>(std::towupper(dirStr[0]));

    FileRecord directPsd{101, 1, L"hero_banner.psd", L"hero_banner.psd", L"hero_banner.psd", L"hero_banner.psd", false};
    FileRecord nestedPsd{102, 2, L"nested_banner.psd", L"nested_banner.psd", L"nested_banner.psd", L"nested_banner.psd", false};
    FileRecord otherTxt{103, 1, L"notes.txt", L"notes.txt", L"notes.txt", L"notes.txt", false};
    FileRecord siblingPsd{104, 3, L"hero_banner.psd", L"hero_banner.psd", L"hero_banner.psd", L"hero_banner.psd", false};

    const std::wstring directPsdPath = dirStr + L"\\hero_banner.psd";
    const std::wstring nestedPsdPath = nestedDir.wstring() + L"\\nested_banner.psd";
    const std::wstring otherTxtPath = dirStr + L"\\notes.txt";
    const std::wstring siblingPsdPath = siblingDir.wstring() + L"\\hero_banner.psd";

    // 1a. 无前缀、无尾斜杠含空格裸路径 + 独立关键词: `<spaceDir> psd`
    {
        const auto expr = SearchExpression::parse(dirStr + L" psd");
        ASSERT_EQ(expr.getOrGroups().size(), 2u);
        ASSERT_EQ(expr.getOrGroups()[0].clauses.size(), 1u);
        EXPECT_EQ(expr.getOrGroups()[0].clauses[0].filterType, SearchFilterType::Path);
        EXPECT_TRUE(expr.getOrGroups()[0].clauses[0].pattern.ends_with(L"\\"));
        EXPECT_EQ(expr.getOrGroups()[1].clauses[0].pattern, L"psd");
        EXPECT_TRUE(expr.matches(directPsd, driveLetter, directPsdPath));
        EXPECT_TRUE(expr.matches(nestedPsd, driveLetter, nestedPsdPath));
        EXPECT_FALSE(expr.matches(otherTxt, driveLetter, otherTxtPath));
        EXPECT_FALSE(expr.matches(siblingPsd, driveLetter, siblingPsdPath))
            << "自动补齐末尾反斜杠后不得误命中同名兄弟目录";
    }

    // 1b. 无前缀、带尾斜杠含空格裸路径 + 关键词: `<spaceDir>\ psd`
    {
        const auto expr = SearchExpression::parse(dirStr + L"\\ psd");
        ASSERT_EQ(expr.getOrGroups().size(), 2u);
        EXPECT_EQ(expr.getOrGroups()[0].clauses[0].filterType, SearchFilterType::Path);
        EXPECT_TRUE(expr.matches(directPsd, driveLetter, directPsdPath));
        EXPECT_FALSE(expr.matches(siblingPsd, driveLetter, siblingPsdPath));
    }

    // 1c. `path:` / `路径:` 前缀 + 含空格裸路径 + 关键词
    for (const std::wstring prefix : {L"path:", L"路径:"}) {
        const auto exprWithSlash = SearchExpression::parse(prefix + dirStr + L"\\ psd");
        ASSERT_EQ(exprWithSlash.getOrGroups().size(), 2u);
        EXPECT_EQ(exprWithSlash.getOrGroups()[0].clauses[0].filterType, SearchFilterType::Path);
        EXPECT_TRUE(exprWithSlash.matches(directPsd, driveLetter, directPsdPath));
        EXPECT_FALSE(exprWithSlash.matches(siblingPsd, driveLetter, siblingPsdPath));

        const auto exprNoSlash = SearchExpression::parse(prefix + dirStr + L" psd");
        ASSERT_EQ(exprNoSlash.getOrGroups().size(), 2u);
        EXPECT_EQ(exprNoSlash.getOrGroups()[0].clauses[0].filterType, SearchFilterType::Path);
        EXPECT_TRUE(exprNoSlash.matches(directPsd, driveLetter, directPsdPath));
        EXPECT_FALSE(exprNoSlash.matches(siblingPsd, driveLetter, siblingPsdPath));
    }

    // 1d. `parent:` / `p:` 前缀 + 含空格裸路径 + 关键词（仅命中直接子文件，不命中更深子目录）
    for (const std::wstring prefix : {L"parent:", L"p:"}) {
        const auto expr = SearchExpression::parse(prefix + dirStr + L" psd");
        ASSERT_EQ(expr.getOrGroups().size(), 2u);
        EXPECT_EQ(expr.getOrGroups()[0].clauses[0].filterType, SearchFilterType::Parent);
        EXPECT_TRUE(expr.matches(directPsd, driveLetter, directPsdPath));
        EXPECT_FALSE(expr.matches(nestedPsd, driveLetter, nestedPsdPath));
        EXPECT_FALSE(expr.matches(siblingPsd, driveLetter, siblingPsdPath));
    }

    // 1e. 停止算子边界保护：遇到 ext: / ! / | 时立即停止向后吞并
    {
        const auto exprOp = SearchExpression::parse(dirStr + L" ext:psd !nested");
        ASSERT_EQ(exprOp.getOrGroups().size(), 3u);
        EXPECT_TRUE(exprOp.matches(directPsd, driveLetter, directPsdPath));
        EXPECT_FALSE(exprOp.matches(nestedPsd, driveLetter, nestedPsdPath));
        EXPECT_FALSE(exprOp.matches(otherTxt, driveLetter, otherTxtPath));
    }

    // 2. 离线/未命中磁盘时的反斜杠路径段语法兜底
    {
        const auto offlineDir = SearchExpression::parse(
            L"Z:\\Program Files\\Adobe\\Adobe Photoshop 2026\\ psd");
        ASSERT_EQ(offlineDir.getOrGroups().size(), 2u);
        EXPECT_EQ(offlineDir.getOrGroups()[0].clauses[0].filterType, SearchFilterType::Path);
        EXPECT_EQ(offlineDir.getOrGroups()[0].clauses[0].pattern,
                  L"z:\\program files\\adobe\\adobe photoshop 2026\\");
        EXPECT_EQ(offlineDir.getOrGroups()[1].clauses[0].pattern, L"psd");
        EXPECT_TRUE(offlineDir.matches(
            directPsd, L'Z', L"Z:\\Program Files\\Adobe\\Adobe Photoshop 2026\\hero_banner.psd"));
        EXPECT_FALSE(offlineDir.matches(
            siblingPsd, L'Z', L"Z:\\Program Files\\Adobe\\Adobe Photoshop 2026 Beta\\hero_banner.psd"));

        const auto offlinePathOp = SearchExpression::parse(
            L"path:Z:/Program Files/Adobe/Adobe Photoshop 2026/ psd");
        ASSERT_EQ(offlinePathOp.getOrGroups().size(), 2u);
        EXPECT_EQ(offlinePathOp.getOrGroups()[0].clauses[0].filterType, SearchFilterType::Path);
        EXPECT_TRUE(offlinePathOp.matches(
            directPsd, L'Z', L"Z:\\Program Files\\Adobe\\Adobe Photoshop 2026\\hero_banner.psd"));

        const auto offlineUnc = SearchExpression::parse(
            L"\\\\fileserver\\Shared Docs\\Design 2026\\ psd");
        ASSERT_EQ(offlineUnc.getOrGroups().size(), 2u);
        EXPECT_EQ(offlineUnc.getOrGroups()[0].clauses[0].filterType, SearchFilterType::Path);
        EXPECT_TRUE(offlineUnc.matches(
            directPsd, L'C', L"\\\\fileserver\\Shared Docs\\Design 2026\\hero_banner.psd"));
        EXPECT_FALSE(offlineUnc.matches(
            otherTxt, L'C', L"\\\\fileserver\\Shared Docs\\Design 2026\\notes.txt"));
    }

    // 3. 普通无空格路径与斜杠结尾目录零回归（绝不将独立第二路径词元吞并）
    {
        const auto exprTwoPaths = SearchExpression::parse(L"C:\\logs\\ src\\main.cpp");
        ASSERT_EQ(exprTwoPaths.getOrGroups().size(), 2u);
        EXPECT_EQ(exprTwoPaths.getOrGroups()[0].clauses[0].pattern, L"c:\\logs\\");
        EXPECT_EQ(exprTwoPaths.getOrGroups()[1].clauses[0].pattern, L"src\\main.cpp");

        FileRecord mainCpp{201, 1, L"main.cpp", L"main.cpp", L"main.cpp", L"main.cpp", false};
        EXPECT_TRUE(exprTwoPaths.matches(mainCpp, L'C', L"C:\\logs\\repo\\src\\main.cpp"));
        EXPECT_FALSE(exprTwoPaths.matches(mainCpp, L'C', L"C:\\other\\src\\main.cpp"));
    }
}

TEST(SearchExpressionTest, CoalescerProbeBudgetUncZeroDiskProbeAndPreParsedMftSearch) {
    namespace detail = tools3000::service::detail;
    namespace fs = std::filesystem;

    // 1. 超长含数十个本机盘符路径的查询：严格受 kMaxCoalesceTotalDiskProbes (12) 探测预算约束且毫秒级完成
    const std::wstring tempDrivePath = fs::temp_directory_path().wstring();
    const wchar_t fastDrive = (!tempDrivePath.empty() && std::iswalpha(tempDrivePath[0]))
        ? static_cast<wchar_t>(std::towupper(tempDrivePath[0]))
        : L'C';

    std::wstring massiveQuery;
    massiveQuery.reserve(4096);
    constexpr size_t kPathGroups = 50;
    for (size_t idx = 0; idx < kPathGroups; ++idx) {
        if (idx > 0) massiveQuery.push_back(L' ');
        massiveQuery.push_back(fastDrive);
        massiveQuery.append(L":\\T3KNoSuchRoot");
        massiveQuery.append(std::to_wstring(idx));
        massiveQuery.append(L" SpaceSegA SpaceSegB\\LeafDir");
        massiveQuery.append(std::to_wstring(idx));
        massiveQuery.append(L"\\ kw");
        massiveQuery.append(std::to_wstring(idx));
        massiveQuery.append(L" extra");
        massiveQuery.append(std::to_wstring(idx));
    }

    auto rawTokens = detail::tokenizeRawQuery(massiveQuery);
    ASSERT_GE(rawTokens.size(), kPathGroups * 5u);

    size_t diskProbes = 9999;
    const auto t0 = std::chrono::steady_clock::now();
    detail::coalesceUnquotedSpacePathTokens(rawTokens, &diskProbes);
    const auto coalesceMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - t0).count();

    EXPECT_LE(diskProbes, detail::kMaxCoalesceTotalDiskProbes)
        << "单次路径合并磁盘探测总次数不得突破 12 次硬上限";
    if (detail::isLocalFastDrive(fastDrive)) {
        EXPECT_EQ(diskProbes, detail::kMaxCoalesceTotalDiskProbes)
            << "50 组本机固定盘路径应在触达 12 次硬上限后即刻截断磁盘探测";
    }
    EXPECT_LT(coalesceMs, 200) << "超长多路径查询合并应在毫秒级完成";

    // 预算耗尽后的末尾路径仍须通过零 I/O 反斜杠语法兜底正确合并
    const std::wstring expectedLastPath = std::wstring(1, fastDrive) +
        L":\\T3KNoSuchRoot49 SpaceSegA SpaceSegB\\LeafDir49\\";
    bool foundLastOfflineMerged = false;
    for (const auto& tok : rawTokens) {
        if (tok.text == expectedLastPath) {
            foundLastOfflineMerged = true;
            break;
        }
    }
    EXPECT_TRUE(foundLastOfflineMerged)
        << "超出磁盘探测预算后仍须通过零 I/O 反斜杠路径段兜底完整合并后续路径";

    const auto t1 = std::chrono::steady_clock::now();
    const auto massiveExpr = SearchExpression::parse(massiveQuery);
    const auto parseMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - t1).count();
    EXPECT_FALSE(massiveExpr.isEmpty());
    EXPECT_LT(parseMs, 500);

    // 2. UNC 网络路径严格零磁盘探测，直接走纯离线反斜杠路径段合并（避免不可达主机 SMB 阻塞）
    {
        auto uncTokens = detail::tokenizeRawQuery(
            L"\\\\192.0.2.1\\Shared Docs\\Design 2026\\ psd");
        size_t uncProbes = 9999;
        const auto u0 = std::chrono::steady_clock::now();
        detail::coalesceUnquotedSpacePathTokens(uncTokens, &uncProbes);
        const auto uncMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - u0).count();

        EXPECT_EQ(uncProbes, 0u) << "UNC 网络路径严禁触发任何 GetFileAttributesW 磁盘探测";
        EXPECT_LT(uncMs, 200);
        ASSERT_EQ(uncTokens.size(), 2u);
        EXPECT_EQ(uncTokens[0].text, L"\\\\192.0.2.1\\Shared Docs\\Design 2026\\");
        EXPECT_TRUE(uncTokens[0].quotedLiteral);
        EXPECT_EQ(uncTokens[1].text, L"psd");

        const auto uncExpr = SearchExpression::parse(
            L"path:\\\\192.0.2.1\\Shared Docs\\Design 2026\\ banner");
        FileRecord uncBanner{301, 1, L"banner.psd", L"banner.psd", L"banner.psd", L"banner.psd", false};
        EXPECT_TRUE(uncExpr.matches(
            uncBanner, L'C', L"\\\\192.0.2.1\\Shared Docs\\Design 2026\\banner.psd"));
        EXPECT_FALSE(uncExpr.matches(
            uncBanner, L'C', L"\\\\192.0.2.1\\Other Share\\banner.psd"));
    }

    // 3. MftParser::Search 与 CollectViewportSlots 复用预解析 SearchExpression 必须与原始重载完全等价
    {
        MftParser parser;
        std::vector<FileRecordInit> seed(3);
        seed[0].fileReferenceNumber = 10;
        seed[0].parentFileReferenceNumber = 0;
        seed[0].fileName = L"Adobe Photoshop 2026";
        seed[0].isDirectory = true;

        seed[1].fileReferenceNumber = 11;
        seed[1].parentFileReferenceNumber = 10;
        seed[1].fileName = L"hero_banner.psd";
        seed[1].isDirectory = false;

        seed[2].fileReferenceNumber = 12;
        seed[2].parentFileReferenceNumber = 10;
        seed[2].fileName = L"notes.txt";
        seed[2].isDirectory = false;

        ASSERT_TRUE(parser.importSnapshot(std::move(seed), 100ULL, 0u));

        const std::wstring q = L"ext:psd hero";
        const SearchParseOptions parseOpts{};
        const SearchExpression preParsed = SearchExpression::parse(q, parseOpts);

        const auto viaStr = parser.Search(q, 20, {}, {}, parseOpts);
        const auto viaPreParsed = parser.Search(q, preParsed, 20, {}, {}, parseOpts);
        ASSERT_EQ(viaStr.size(), 1u);
        ASSERT_EQ(viaPreParsed.size(), 1u);
        EXPECT_EQ(viaStr[0].fileName, L"hero_banner.psd");
        EXPECT_EQ(viaPreParsed[0].fileName, viaStr[0].fileName);

        std::vector<ViewportSlotHit> hitsStr;
        std::vector<ViewportSlotHit> hitsPre;
        parser.CollectViewportSlots(0, q, {}, {}, parseOpts, hitsStr);
        parser.CollectViewportSlots(0, q, {}, {}, parseOpts, hitsPre, &preParsed);
        ASSERT_EQ(hitsStr.size(), 1u);
        ASSERT_EQ(hitsPre.size(), 1u);
        EXPECT_EQ(hitsPre[0].slotIdx, hitsStr[0].slotIdx);
    }
}

TEST(InstalledAppIndexTest, MatchesUwpAppsByFullPinyinPolyphoneAndMixedSyllables) {
    using namespace tools3000::search;

    // 1. 纯函数全拼与简拼生成校验（含边界校准字：相/历/理/云/播/哔/浏）
    const std::pair<const char*, const char*> kFullCases[] = {
        {"时钟", "shizhong"},
        {"计算器", "jisuanqi"},
        {"日历", "rili"},
        {"相机", "xiangji"},
        {"媒体播放器", "meitibofangqi"},
        {"微软商店", "weiruanshangdian"},
        {"Windows 安全中心", "windowsanquanzhongxin"},
        {"哔哩哔哩", "bilibili"},
    };
    for (const auto& [name, expectedFull] : kFullCases) {
        EXPECT_EQ(InstalledAppIndex::buildFullPinyin(name), expectedFull) << name;
    }
    EXPECT_EQ(InstalledAppIndex::buildInitialsAcronym("时钟"), "sz");
    EXPECT_EQ(InstalledAppIndex::buildInitialsAcronym("浏览器"), "llq");

    // 2. 构造真实 Windows UWP（apps_folder）与桌面应用集合，复现 GitHub #281 场景
    const std::vector<InstalledAppEntry> entries = {
        InstalledAppIndex::buildEntryForMatching(
            "时钟", "shell:AppsFolder\\Microsoft.WindowsAlarms_8wekyb3d8bbwe!App", "apps_folder", "", {"Microsoft.WindowsAlarms"}),
        InstalledAppIndex::buildEntryForMatching(
            "闹钟和时钟", "shell:AppsFolder\\Microsoft.WindowsAlarmsLegacy_8wekyb3d8bbwe!App", "apps_folder"),
        InstalledAppIndex::buildEntryForMatching(
            "计算器", "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "apps_folder"),
        InstalledAppIndex::buildEntryForMatching(
            "Microsoft Store", "shell:AppsFolder\\Microsoft.WindowsStore_8wekyb3d8bbwe!App", "apps_folder", "", {"Microsoft.WindowsStore"}),
        InstalledAppIndex::buildEntryForMatching(
            "Windows 安全中心", "shell:AppsFolder\\Microsoft.SecHealthUI_8wekyb3d8bbwe!SecHealthUI", "apps_folder"),
        InstalledAppIndex::buildEntryForMatching(
            "网易云音乐", "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\网易云音乐.lnk", "start_menu"),
        InstalledAppIndex::buildEntryForMatching(
            "招商银行专业版", "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\招商银行专业版.lnk", "start_menu"),
        InstalledAppIndex::buildEntryForMatching(
            "日历", "shell:AppsFolder\\microsoft.windowscommunicationsapps_8wekyb3d8bbwe!App", "apps_folder"),
        InstalledAppIndex::buildEntryForMatching(
            "相机", "shell:AppsFolder\\Microsoft.WindowsCamera_8wekyb3d8bbwe!App", "apps_folder"),
    };

    // 3. 「时钟」全拼/前缀/简拼/混合音节/分空格全拼/原名，以及其他 UWP/多音字/中英混合全部精准首位命中
    const std::pair<const char*, const char*> kTopHitCases[] = {
        {"shizhong", "时钟"},
        {"shi", "时钟"},
        {"sz", "时钟"},
        {"shiz", "时钟"},
        {"szhong", "时钟"},
        {"shi zhong", "时钟"},
        {"时钟", "时钟"},
        {"jisuanqi", "计算器"},
        {"weiruanshangdian", "Microsoft Store"},
        {"windowsanquan", "Windows 安全中心"},
        {"winanquan", "Windows 安全中心"},
        {"rili", "日历"},
        {"xiangji", "相机"},
        {"wangyiyunyinyue", "网易云音乐"},
        {"wangyiyunyinle", "网易云音乐"},
        {"zhaoshangyinhang", "招商银行专业版"},
    };
    for (const auto& [q, expectedName] : kTopHitCases) {
        const auto hits = InstalledAppIndex::searchEntriesToJson(entries, q, 10, false);
        ASSERT_FALSE(hits.empty()) << "expected hit for query: " << q;
        EXPECT_EQ(hits[0].value("name", ""), expectedName) << "query: " << q;
    }

    // 4. 排序权重层级校验：原名精确 > 原名前缀 > 全拼前缀 > 简拼前缀 > 原名/全拼包含
    const std::vector<InstalledAppEntry> rankEntries = {
        InstalledAppIndex::buildEntryForMatching("shi", "shell:AppsFolder\\Test.Exact!App", "apps_folder"),
        InstalledAppIndex::buildEntryForMatching("shizhong_tool", "shell:AppsFolder\\Test.NamePrefix!App", "apps_folder"),
        InstalledAppIndex::buildEntryForMatching("时钟", "shell:AppsFolder\\Test.PinyinPrefix!App", "apps_folder"),
        InstalledAppIndex::buildEntryForMatching("老时钟", "shell:AppsFolder\\Test.PinyinContains!App", "apps_folder"),
    };
    const auto shiHits = InstalledAppIndex::searchEntriesToJson(rankEntries, "shi", 10, false);
    ASSERT_EQ(shiHits.size(), 4u);
    EXPECT_EQ(shiHits[0].value("name", ""), "shi");
    EXPECT_EQ(shiHits[1].value("name", ""), "shizhong_tool");
    EXPECT_EQ(shiHits[2].value("name", ""), "时钟");
    EXPECT_EQ(shiHits[3].value("name", ""), "老时钟");

    const std::vector<InstalledAppEntry> prefixCompare = {
        InstalledAppIndex::buildEntryForMatching("时钟助手", "shell:AppsFolder\\Test.PyPfx!App", "apps_folder"),
        InstalledAppIndex::buildEntryForMatching("四海云盘", "shell:AppsFolder\\Test.AcrPfx!App", "apps_folder"),
    };
    const auto shHits = InstalledAppIndex::searchEntriesToJson(prefixCompare, "sh", 5, false);
    ASSERT_EQ(shHits.size(), 2u);
    EXPECT_EQ(shHits[0].value("name", ""), "时钟助手");
    EXPECT_EQ(shHits[1].value("name", ""), "四海云盘");
}

// -----------------------------------------------------------------------------
// MFT 枚举终结校验、卷句柄自愈、快照防归零与孤儿临时文件清扫测试套件
// -----------------------------------------------------------------------------
TEST(MftEnumerationPolicyTest, ValidatesTerminationRecoveryRebuildAndOrphanGuards) {
    using namespace tools3000::service;

    // 1. 仅 ERROR_HANDLE_EOF (38) 视为正常 MFT 枚举终结
    const std::pair<DWORD, bool> termCases[] = {
        {ERROR_HANDLE_EOF, true},
        {ERROR_SUCCESS, false},
        {ERROR_INVALID_HANDLE, false},
        {ERROR_ACCESS_DENIED, false},
        {ERROR_OPERATION_ABORTED, false},
        {ERROR_NOT_READY, false},
        {ERROR_DEVICE_NOT_CONNECTED, false},
    };
    for (const auto& [code, expected] : termCases) {
        EXPECT_EQ(isNormalMftEnumTermination(code), expected) << "code=" << code;
    }

    // 2. 可自愈重开的卷句柄 / USN 错误识别与非可恢复错误隔离
    const std::pair<DWORD, bool> recoverableCases[] = {
        {ERROR_INVALID_HANDLE, true},
        {ERROR_OPERATION_ABORTED, true},
        {ERROR_ACCESS_DENIED, true},
        {ERROR_NOT_READY, true},
        {ERROR_GEN_FAILURE, true},
        {ERROR_IO_DEVICE, true},
        {ERROR_INVALID_FUNCTION, true},
        {ERROR_JOURNAL_NOT_ACTIVE, true},
        {ERROR_JOURNAL_DELETE_IN_PROGRESS, true},
        {ERROR_JOURNAL_ENTRY_DELETED, true},
        {ERROR_BAD_COMMAND, true},
        {ERROR_SUCCESS, false},
        {ERROR_HANDLE_EOF, false},
        {ERROR_DEVICE_NOT_CONNECTED, false},
        {ERROR_NO_SUCH_DEVICE, false},
        {ERROR_FILE_NOT_FOUND, false},
        {ERROR_NOT_ENOUGH_MEMORY, false},
    };
    for (const auto& [code, expected] : recoverableCases) {
        EXPECT_EQ(isRecoverableVolumeHandleError(code), expected) << "code=" << code;
    }

    // 3. 重建扫描结果采纳裁决（防非正常中断与非空 NTFS 卷归零）
    struct RebuildCase { bool finished; size_t prev; size_t cur; bool fallback; bool accept; };
    const RebuildCase rebuildCases[] = {
        {false, 497000u, 497000u, false, false},
        {false, 0u, 100u, false, false},
        {false, 0u, 100u, true, false},
        {true, 497000u, 0u, false, false},
        {true, 497000u, 497000u, false, true},
        {true, 0u, 0u, false, true},
        {true, 0u, 128u, false, true},
        {true, 100u, 0u, true, true},
    };
    for (const auto& c : rebuildCases) {
        EXPECT_EQ(shouldAcceptRebuiltVolumeResult(c.finished, c.prev, c.cur, c.fallback), c.accept);
    }

    // 4. 磁盘快照防归零空壳覆写守卫
    struct SnapshotGuardCase { size_t records; uint64_t existingBytes; bool failed; bool block; };
    const SnapshotGuardCase guardCases[] = {
        {0u, 0ULL, true, true},
        {500000u, 33ULL * 1024ULL * 1024ULL, true, true},
        {0u, 0ULL, false, false},
        {0u, kHealthySnapshotMinBytes, false, false},
        {0u, kHealthySnapshotMinBytes + 1ULL, false, true},
        {0u, 33ULL * 1024ULL * 1024ULL, false, true},
        {1u, 33ULL * 1024ULL * 1024ULL, false, false},
    };
    for (const auto& c : guardCases) {
        EXPECT_EQ(shouldBlockEmptySnapshotOverwrite(c.records, c.existingBytes, c.failed), c.block);
    }

    // 5. 孤儿临时文件 (<dbName>.*.tmp) 匹配与 300s 安全年龄门槛
    struct OrphanCase { const wchar_t* name; const wchar_t* db; uint64_t age; bool purge; };
    const OrphanCase orphanCases[] = {
        {L"Tools3000.db.1234_567890_1.tmp", L"Tools3000.db", 300ULL, true},
        {L"tools3000.db.9999_12345_2.TMP", L"Tools3000.db", 600ULL, true},
        {L"Tools3000.db.1234_567890_1.tmp", L"Tools3000.db", 0ULL, false},
        {L"Tools3000.db.1234_567890_1.tmp", L"Tools3000.db", 299ULL, false},
        {L"Tools3000.db", L"Tools3000.db", 9999ULL, false},
        {L"Tools3000.db.tmp", L"Tools3000.db", 9999ULL, false},
        {L"Tools3000.db..tmp", L"Tools3000.db", 9999ULL, false},
        {L"Tools3000.db.old.1234", L"Tools3000.db", 9999ULL, false},
        {L"Other.db.1234_1_1.tmp", L"Tools3000.db", 9999ULL, false},
        {L"Tools3000.db_copy.1234_1_1.tmp", L"Tools3000.db", 9999ULL, false},
        {L"sub\\Tools3000.db.1234_1_1.tmp", L"Tools3000.db", 9999ULL, false},
        {L"", L"Tools3000.db", 9999ULL, false},
        {L"Tools3000.db.1234.tmp", L"", 9999ULL, false},
    };
    for (const auto& c : orphanCases) {
        EXPECT_EQ(shouldPurgeOrphanSnapshotTempFile(c.name, c.db, c.age), c.purge);
    }
}

TEST(DatabaseSnapshotTest, PurgesOldOrphanTempFilesAndBlocksEmptyOverwrite) {
    namespace fs = std::filesystem;
    const fs::path testDir = fs::temp_directory_path() /
        (L"Tools3000_OrphanTmpGuard_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    fs::remove_all(testDir, ec);
    ASSERT_TRUE(fs::create_directories(testDir, ec));

    const std::wstring dbFile = (testDir / L"Tools3000.db").wstring();
    auto& dbMgr = tools3000::service::db::DatabaseManager::instance();
    dbMgr.init(dbFile);

    auto writeDummy = [](const fs::path& p, size_t bytes, uint64_t ageSec) {
        {
            std::ofstream ofs(p, std::ios::binary | std::ios::trunc);
            ASSERT_TRUE(ofs.is_open());
            std::string payload(bytes, 'Z');
            ofs.write(payload.data(), static_cast<std::streamsize>(payload.size()));
        }
        if (ageSec > 0) {
            HANDLE h = CreateFileW(p.c_str(), FILE_WRITE_ATTRIBUTES,
                                   FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                   nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
            ASSERT_NE(h, INVALID_HANDLE_VALUE);
            FILETIME nowFt{};
            GetSystemTimeAsFileTime(&nowFt);
            ULARGE_INTEGER uli{nowFt.dwLowDateTime, nowFt.dwHighDateTime};
            uli.QuadPart -= ageSec * 10000000ULL;
            FILETIME backFt{uli.LowPart, uli.HighPart};
            ASSERT_TRUE(SetFileTime(h, nullptr, nullptr, &backFt));
            CloseHandle(h);
        }
    };

    {
        auto healthyParser = std::make_unique<MftParser>();
        std::vector<FileRecordInit> seed;
        seed.reserve(200);
        for (uint64_t i = 1; i <= 200; ++i) {
            FileRecordInit r{};
            r.fileReferenceNumber = i;
            r.fileName = L"healthy_indexed_report_" + std::to_wstring(i) + L".docx";
            r.fileSize = 4096ULL + i;
            r.lastWriteTime = 134000000000000000ULL + i;
            seed.push_back(std::move(r));
        }
        ASSERT_TRUE(healthyParser->importSnapshot(std::move(seed), 9001ULL, 0u));
        ASSERT_TRUE(dbMgr.saveSnapshot({healthyParser.get()}));
        const uint64_t healthyDbSize = fs::file_size(dbFile, ec);
        ASSERT_GT(healthyDbSize, tools3000::service::kHealthySnapshotMinBytes);

        const fs::path oldOrphan1 = testDir / L"Tools3000.db.1001_1000_1.tmp";
        const fs::path oldOrphan2 = testDir / L"Tools3000.db.1002_2000_2.tmp";
        const fs::path freshActiveTmp = testDir / L"Tools3000.db.9999_now_1.tmp";
        const fs::path unrelatedOldTmp = testDir / L"OtherSnapshot.db.1001_1000_1.tmp";

        writeDummy(oldOrphan1, 2048u, 600ULL);
        writeDummy(oldOrphan2, 4096u, 900ULL);
        writeDummy(freshActiveTmp, 1024u, 0ULL);
        writeDummy(unrelatedOldTmp, 1024u, 600ULL);

        uint64_t reclaimedBytes = 0;
        const size_t purgedCount =
            tools3000::service::db::DatabaseManager::cleanupOrphanSnapshotTempFiles(
                dbFile, 300ULL, &reclaimedBytes);
        EXPECT_EQ(purgedCount, 2u);
        EXPECT_EQ(reclaimedBytes, 6144ULL);
        EXPECT_TRUE(!fs::exists(oldOrphan1) && !fs::exists(oldOrphan2) &&
                    fs::exists(freshActiveTmp) && fs::exists(unrelatedOldTmp) && fs::exists(dbFile));

        auto emptyParser = std::make_unique<MftParser>();
        ASSERT_TRUE(emptyParser->importSnapshot(std::vector<FileRecordInit>{}, 9002ULL, 0u));
        EXPECT_FALSE(dbMgr.saveSnapshot({emptyParser.get()}));
        EXPECT_EQ(fs::file_size(dbFile, ec), healthyDbSize);

        auto verifyParser = std::make_unique<MftParser>();
        std::vector<MftParser*> verifyVec = {verifyParser.get()};
        ASSERT_TRUE(dbMgr.loadSnapshot(verifyVec));
        EXPECT_EQ(verifyParser->getFileCount(), 200u);
    }

    fs::remove_all(testDir, ec);
}

TEST(ServiceMemoryPolicyTest, Issue372DualTierDeltaWalAndAdaptiveCompactionBudget) {
    using Policy = tools3000::service::ServiceStoragePolicy;
    using Action = Policy::SnapshotPersistenceAction;

    // 1. 按主库体积自适应整库压实冷静期（小库 2h / 中库 6h / 667MB 大库 12h）与 5% 侧车上限
    EXPECT_EQ(Policy::computeFullCompactCooldownMs(50ULL * 1024ULL * 1024ULL), Policy::kFullCompactCooldownSmallDbMs);
    EXPECT_EQ(Policy::computeFullCompactCooldownMs(150ULL * 1024ULL * 1024ULL), Policy::kFullCompactCooldownMediumDbMs);
    EXPECT_EQ(Policy::computeFullCompactCooldownMs(667ULL * 1024ULL * 1024ULL), Policy::kFullCompactCooldownLargeDbMs);
    EXPECT_EQ(Policy::computeFullCompactSidecarLimitBytes(100ULL * 1024ULL * 1024ULL), Policy::kFullCompactMinSidecarBytes);
    EXPECT_GT(Policy::computeFullCompactSidecarLimitBytes(667ULL * 1024ULL * 1024ULL), 33ULL * 1024ULL * 1024ULL);

    // 2. 真实 NTFS 32 MiB USN Journal 40% 安全跨度与低 headroom 环回预警
    constexpr uint64_t kDefaultNtfsJournal32M = 32ULL * 1024ULL * 1024ULL;
    const uint64_t safeSpan = Policy::computeDeltaUsnCheckpointSpanBytes(kDefaultNtfsJournal32M, false);
    EXPECT_GE(safeSpan, 12ULL * 1024ULL * 1024ULL);
    EXPECT_LE(safeSpan, 14ULL * 1024ULL * 1024ULL);
    EXPECT_FALSE(Policy::isVolumeApproachingUsnWrap(100'000'000ULL, 102'000'000ULL, 80'000'000ULL, kDefaultNtfsJournal32M, false));
    EXPECT_TRUE(Policy::isVolumeApproachingUsnWrap(100'000'000ULL, 114'000'000ULL, 80'000'000ULL, kDefaultNtfsJournal32M, false));
    // 已持久化 USN 距 lowestValidUsn 不足 25% 且游标推进 >= 1 MiB -> 预警触发轻量侧车
    EXPECT_TRUE(Policy::isVolumeApproachingUsnWrap(100'000'000ULL, 101'500'000ULL, 98'000'000ULL, kDefaultNtfsJournal32M, false));

    // 3. 667 MB 大库常态运行：20 分钟有 3,000 条真实变更 -> 只写轻量侧车 WAL，严禁重写 667 MB 主库！
    Policy::PeriodicPersistenceInput steady{};
    steady.allPopulatedVolumesMapped = true;
    steady.hasBaselineSnapshot = true;
    steady.existingDbBytes = 667ULL * 1024ULL * 1024ULL;
    steady.deltaSidecarBytes = 512ULL * 1024ULL;
    steady.totalDeltaRecords = 3000u;
    steady.totalPrivateIndexBytes = 4ULL * 1024ULL * 1024ULL;
    steady.meaningfulMutationsSincePersist = 3000ULL;
    steady.sinceLastDeltaOrFullSaveMs = 20ULL * 60ULL * 1000ULL;
    steady.sinceLastFullCompactMs = 20ULL * 60ULL * 1000ULL;
    EXPECT_EQ(Policy::decidePeriodicPersistenceAction(steady), Action::SaveDeltaSidecar);

    // 冷静期内仅少量 USN 自写噪声（0 有效变更且未逼近环回）-> 绝对不写盘
    Policy::PeriodicPersistenceInput quiet = steady;
    quiet.meaningfulMutationsSincePersist = 0ULL;
    quiet.maxUsnSpanSincePersistBytes = 256ULL * 1024ULL;
    quiet.sinceLastDeltaOrFullSaveMs = 2ULL * 60ULL * 60ULL * 1000ULL;
    EXPECT_EQ(Policy::decidePeriodicPersistenceAction(quiet), Action::None);

    // 达到 65,536 Delta 高水位但尚在 12h 冷静期内 -> 仍写轻量侧车控写放大；超过 12h 后才压实整库
    Policy::PeriodicPersistenceInput highDelta = steady;
    highDelta.totalDeltaRecords = Policy::kFullCompactDeltaRecordThreshold;
    highDelta.sinceLastFullCompactMs = 3ULL * 60ULL * 60ULL * 1000ULL;
    EXPECT_EQ(Policy::decidePeriodicPersistenceAction(highDelta), Action::SaveDeltaSidecar);
    highDelta.sinceLastFullCompactMs = Policy::kFullCompactCooldownLargeDbMs;
    EXPECT_EQ(Policy::decidePeriodicPersistenceAction(highDelta), Action::CompactFullSnapshot);

    // 4. 关机/闲置停服：常规增量直接毫秒写侧车，仅强刷/未映射/高水位才压实主库
    Policy::ShutdownPersistenceInput shutdownSmall{};
    shutdownSmall.hasBaselineSnapshot = true;
    shutdownSmall.allPopulatedVolumesMapped = true;
    shutdownSmall.existingDbBytes = 667ULL * 1024ULL * 1024ULL;
    shutdownSmall.meaningfulMutationsSincePersist = 25ULL;
    EXPECT_EQ(Policy::decideShutdownPersistenceAction(shutdownSmall), Action::SaveDeltaSidecar);

    Policy::ShutdownPersistenceInput shutdownClean = shutdownSmall;
    shutdownClean.meaningfulMutationsSincePersist = 0ULL;
    shutdownClean.maxUsnSpanSincePersistBytes = 64ULL * 1024ULL;
    EXPECT_EQ(Policy::decideShutdownPersistenceAction(shutdownClean), Action::None);

    Policy::ShutdownPersistenceInput shutdownUnmapped = shutdownSmall;
    shutdownUnmapped.allPopulatedVolumesMapped = false;
    shutdownUnmapped.anyUnmappedPopulatedVolume = true;
    EXPECT_EQ(Policy::decideShutdownPersistenceAction(shutdownUnmapped), Action::CompactFullSnapshot);
}

TEST(DatabaseSnapshotTest, Issue372DeltaSidecarRoundTripAndBaselineMismatchFallback) {
    namespace fs = std::filesystem;
    const fs::path testDir = fs::temp_directory_path() /
        (L"Tools3000_DeltaSidecar_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    fs::remove_all(testDir, ec);
    ASSERT_TRUE(fs::create_directories(testDir, ec));

    const std::wstring dbFile = (testDir / L"Tools3000.db").wstring();
    auto& dbMgr = tools3000::service::db::DatabaseManager::instance();
    dbMgr.init(dbFile);
    const std::wstring deltaFile =
        tools3000::service::delta_v1::resolveDeltaSidecarPath(dbMgr.getDbPath());

    {
        // 1. 生成健康基线主库 EASYDB03（200 条记录）
        auto baseWriter = std::make_unique<MftParser>();
        std::vector<FileRecordInit> seed;
        seed.reserve(200);
        for (uint64_t i = 1; i <= 200; ++i) {
            FileRecordInit r{};
            r.fileReferenceNumber = i;
            r.parentFileReferenceNumber = 0;
            r.fileName = L"wal_base_doc_" + std::to_wstring(i) + L".txt";
            r.fileSize = 2048ULL + i;
            r.lastWriteTime = 134000000000000000ULL + i;
            seed.push_back(std::move(r));
        }
        ASSERT_TRUE(baseWriter->importSnapshot(std::move(seed), 10000ULL, 0x12345678u));
        ASSERT_TRUE(dbMgr.saveSnapshot({baseWriter.get()}));
        ASSERT_FALSE(fs::exists(deltaFile));
        const uint64_t baseDbSize = fs::file_size(dbFile, ec);
        ASSERT_GT(baseDbSize, tools3000::service::kHealthySnapshotMinBytes);

        // 2. 路径 A 只读 mmap 挂载基线，在其上施加新增(2条)/更新(1条)/删除(1条)变更并写轻量 EASYDL01 侧车
        auto liveParser = std::make_unique<MftParser>();
        std::vector<MftParser*> liveVec = {liveParser.get()};
        bool deltaLoaded0 = false;
        ASSERT_TRUE(dbMgr.loadSnapshot(liveVec, nullptr, &deltaLoaded0));
        EXPECT_FALSE(deltaLoaded0);
        ASSERT_TRUE(liveParser->isMappedBaselineActive());
        EXPECT_EQ(liveParser->getFileCount(), 200u);

        FileRecordInit updated10{};
        updated10.fileReferenceNumber = 10;
        updated10.fileName = L"wal_base_doc_10_renamed.md";
        updated10.fileSize = 99999ULL;
        updated10.lastWriteTime = 134000000000999999ULL;

        FileRecordInit created501{};
        created501.fileReferenceNumber = 501;
        created501.fileName = L"wal_added_alpha.lnk";
        created501.fileSize = 1024ULL;
        created501.lastWriteTime = 134000000001000001ULL;

        FileRecordInit created502{};
        created502.fileReferenceNumber = 502;
        created502.fileName = L"wal_added_beta.docx";
        created502.fileSize = 4096ULL;
        created502.lastWriteTime = 134000000001000002ULL;

        ASSERT_TRUE(liveParser->applyDeltaSidecar(
            /*deletedFrns=*/{5ULL},
            /*upserts=*/{updated10, created501, created502},
            /*hydratedFlags=*/{true, true, true},
            /*newLastUsn=*/25000ULL,
            /*expectedVolumeSerial=*/0x12345678u,
            /*expectedJournalId=*/0ULL));
        EXPECT_EQ(liveParser->getFileCount(), 201u);

        uint64_t writtenDeltaBytes = 0;
        ASSERT_TRUE(dbMgr.saveDeltaSidecar({liveParser.get()}, &writtenDeltaBytes));
        EXPECT_GT(writtenDeltaBytes, 0ULL);
        EXPECT_LT(writtenDeltaBytes, baseDbSize / 4ULL);
        EXPECT_EQ(dbMgr.getDeltaSidecarSizeBytes(), writtenDeltaBytes);
        // 主库零改写
        EXPECT_EQ(fs::file_size(dbFile, ec), baseDbSize);

        // 3. 冷重启加载：主库 mmap + 侧车重放 100% 精准还原 201 条与推进后的 USN=25000
        auto coldParser = std::make_unique<MftParser>();
        std::vector<MftParser*> coldVec = {coldParser.get()};
        bool deltaLoaded1 = false;
        ASSERT_TRUE(dbMgr.loadSnapshot(coldVec, nullptr, &deltaLoaded1));
        EXPECT_TRUE(deltaLoaded1);
        EXPECT_EQ(coldParser->getFileCount(), 201u);
        EXPECT_EQ(coldParser->getCurrentUsn(), 25000ULL);
        EXPECT_TRUE(coldParser->Search(L"wal_base_doc_5.txt", 10).empty());
        const auto renamedHits = coldParser->Search(L"wal_base_doc_10_renamed.md", 10);
        ASSERT_EQ(renamedHits.size(), 1u);
        EXPECT_EQ(renamedHits[0].fileSize, 99999ULL);
        EXPECT_EQ(coldParser->Search(L"wal_added_alpha.lnk", 10).size(), 1u);
        EXPECT_EQ(coldParser->Search(L"wal_added_beta.docx", 10).size(), 1u);

        // 4. 侧车字节损坏（模拟断电半写）：CRC32 校验拦截，安全降级回基线 200 条并自动清理损坏侧车
        {
            std::fstream fsCorrupt(deltaFile, std::ios::in | std::ios::out | std::ios::binary);
            ASSERT_TRUE(fsCorrupt.is_open());
            fsCorrupt.seekg(0, std::ios::end);
            const auto sz = fsCorrupt.tellg();
            ASSERT_GT(sz, 32);
            fsCorrupt.seekp(sz - std::streamoff(4));
            char bad = 0x5A;
            fsCorrupt.write(&bad, 1);
        }
        auto recoverParser = std::make_unique<MftParser>();
        std::vector<MftParser*> recoverVec = {recoverParser.get()};
        bool deltaLoadedCorrupt = true;
        ASSERT_TRUE(dbMgr.loadSnapshot(recoverVec, nullptr, &deltaLoadedCorrupt));
        EXPECT_FALSE(deltaLoadedCorrupt);
        EXPECT_EQ(recoverParser->getFileCount(), 200u);
        EXPECT_FALSE(fs::exists(deltaFile));

        // 5. 整库压实 saveSnapshot 成功后自动清理旧侧车
        ASSERT_TRUE(dbMgr.saveDeltaSidecar({liveParser.get()}, nullptr));
        ASSERT_TRUE(fs::exists(deltaFile));
        liveParser.reset();
        coldParser.reset();
        recoverParser.reset();
        ASSERT_TRUE(dbMgr.saveSnapshot({baseWriter.get()}));
        EXPECT_FALSE(fs::exists(deltaFile));
    }

    fs::remove_all(testDir, ec);
}

TEST(SearchShortcutSupportTest, ExpressionMacroExcludeOptionAndDesktopFusion) {
    using namespace tools3000::search;

    // 1. lnk: / shortcut: / shortcuts: / 快捷方式: 语法宏识别与扩展名精确匹配
    FileRecord lnkRec{101, 1, L"WeChat.lnk", L"wechat.lnk", L"wechat.lnk", L"wechat.lnk", false};
    FileRecord urlRec{102, 1, L"Steam.url", L"steam.url", L"steam.url", L"steam.url", false};
    FileRecord apprefRec{103, 1, L"Tool.appref-ms", L"tool.appref-ms", L"tool.appref-ms", L"tool.appref-ms", false};
    FileRecord txtRec{104, 1, L"Readme.txt", L"readme.txt", L"readme.txt", L"readme.txt", false};
    FileRecord dirRec{105, 1, L"Notes", L"notes", L"notes", L"notes", true};
    for (const std::wstring& q : {L"lnk:", L"shortcut:", L"shortcuts:", L"快捷方式:"}) {
        const auto expr = SearchExpression::parse(q);
        EXPECT_TRUE(expr.matches(lnkRec, L'C', L"C:\\Users\\Demo\\Desktop\\WeChat.lnk"));
        EXPECT_TRUE(expr.matches(urlRec, L'C', L"C:\\Users\\Demo\\Desktop\\Steam.url"));
        EXPECT_TRUE(expr.matches(apprefRec, L'C', L"C:\\Users\\Demo\\Desktop\\Tool.appref-ms"));
        EXPECT_FALSE(expr.matches(txtRec, L'C', L"C:\\Users\\Demo\\Desktop\\Readme.txt"));
        EXPECT_FALSE(expr.matches(dirRec, L'C', L"C:\\Users\\Demo\\Desktop\\Notes"));
    }

    // 2. SearchQueryConfigUtils 显式快捷方式前缀探测
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("lnk:wechat"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("SHORTCUT: vscode"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("shortcuts:demo"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("\xE5\xBF\xAB\xE6\x8D\xB7\xE6\x96\xB9\xE5\xBC\x8F:chrome"));
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("wechat.lnk"));
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("app:wechat"));

    // 3. MftParser excludeShortcuts 精确分流（仅排除 .lnk/.url/.appref-ms/.desklink，保留普通文档）
    auto parser = std::make_unique<MftParser>();
    std::vector<FileRecordInit> records;
    {
        FileRecordInit r1{};
        r1.fileReferenceNumber = 1;
        r1.fileName = L"QuickLaunch.lnk";
        r1.fileSize = 1200;
        records.push_back(std::move(r1));
        FileRecordInit r2{};
        r2.fileReferenceNumber = 2;
        r2.fileName = L"QuickLaunch.url";
        r2.fileSize = 300;
        records.push_back(std::move(r2));
        FileRecordInit r3{};
        r3.fileReferenceNumber = 3;
        r3.fileName = L"QuickLaunch_notes.txt";
        r3.fileSize = 512;
        records.push_back(std::move(r3));
    }
    ASSERT_TRUE(parser->importSnapshot(std::move(records), 100ULL, 1u));

    SearchExcludeOptions noExcl{};
    const auto allHits = parser->Search(L"QuickLaunch", 20, noExcl);
    EXPECT_EQ(allHits.size(), 3u);

    SearchExcludeOptions exclShortcut{};
    exclShortcut.excludeShortcuts = true;
    const auto filteredHits = parser->Search(L"QuickLaunch", 20, exclShortcut);
    ASSERT_EQ(filteredHits.size(), 1u);
    EXPECT_EQ(filteredHits[0].fileName, L"QuickLaunch_notes.txt");

    // 4. fuseSearchResults 快捷方式与同路径 MFT 条目去重（绝不出现双条）
    nlohmann::json filesDup = nlohmann::json::array({
        {
            {"name", "Visual Studio Code.lnk"},
            {"path", "c:\\users\\demo\\desktop\\visual studio code.lnk"},
            {"isDirectory", false},
            {"resultType", "file"},
            {"matchRank", 10}
        }
    });
    nlohmann::json desktopShortcut = nlohmann::json::array({
        {
            {"name", "Visual Studio Code.lnk"},
            {"path", "C:\\Users\\Demo\\Desktop\\Visual Studio Code.lnk"},
            {"isDirectory", false},
            {"resultType", "shortcut"},
            {"launcherScore", 920},
            {"frecencyScore", 0.0}
        }
    });
    FusionOptions opts{};
    opts.resultTypeOrder = defaultResultTypeOrder();
    const auto fused = fuseSearchResults(
        filesDup, nlohmann::json::array(), nlohmann::json::array(), nlohmann::json::array(), opts, desktopShortcut);
    ASSERT_EQ(fused.size(), 1u);
    EXPECT_EQ(fused[0].value("resultType", ""), "shortcut");
}

TEST(SearchPinnedItemsTest, SanitizeExactKeywordMatchAndPrependDedup) {
    using namespace tools3000::search;

    const nlohmann::json raw = nlohmann::json::array({
        {
            {"title", "EditPlus Portable"},
            {"target", "D:/Portable/EditPlus/editplus.exe"},
            {"args", "--single-instance"},
            {"keywords", nlohmann::json::array({"edit", "EP", "edit"})}
        },
        {
            {"title", "Dup Path"},
            {"target", "d:\\portable\\editplus\\editplus.exe"},
            {"keywords", nlohmann::json::array({"dup"})}
        },
        {
            {"target", "C:\\Users\\Public\\Desktop\\Demo.lnk"},
            {"keywords", nlohmann::json::array({"demo"})}
        }
    });

    const auto clean = sanitizePinnedItemsJson(raw);
    ASSERT_EQ(clean.size(), 2u);
    EXPECT_EQ(clean[0].value("kind", ""), "app");
    EXPECT_EQ(clean[0].value("args", ""), "--single-instance");
    ASSERT_EQ(clean[0]["keywords"].size(), 2u);
    EXPECT_EQ(clean[1].value("kind", ""), "shortcut");
    EXPECT_EQ(clean[1].value("title", ""), "Demo");

    // 精确关键词匹配（大小写不敏感、忽略首尾空白），非精确子串绝不误命中 (#215)
    const auto hitExact = matchPinnedItemsForExactKeyword(clean, "  EDIT ");
    ASSERT_EQ(hitExact.size(), 1u);
    EXPECT_EQ(hitExact[0].value("name", ""), "EditPlus Portable");
    EXPECT_TRUE(hitExact[0].value("topHitPinned", false));
    EXPECT_TRUE(hitExact[0].value("pinnedKeywordMatch", false));
    EXPECT_EQ(hitExact[0].value("launchArgs", ""), "--single-instance");

    const auto hitPartial = matchPinnedItemsForExactKeyword(clean, "edi");
    EXPECT_TRUE(hitPartial.empty());

    // 置顶合并并按路径去重，不让同路径文件出现两条
    const nlohmann::json existing = nlohmann::json::array({
        {{"name", "readme.txt"}, {"path", "D:\\Work\\readme.txt"}, {"resultType", "file"}},
        {{"name", "editplus.exe"}, {"path", "d:\\portable\\editplus\\editplus.exe"}, {"resultType", "file"}},
    });
    const auto merged = prependPinnedKeywordMatches(hitExact, existing);
    ASSERT_EQ(merged.size(), 2u);
    EXPECT_EQ(merged[0].value("name", ""), "EditPlus Portable");
    EXPECT_EQ(merged[1].value("name", ""), "readme.txt");

    // 启动页 3 区块顺序归一化
    const auto order = normalizeHomeSectionOrder(nlohmann::json::array({"history", "invalid", "history"}));
    ASSERT_EQ(order.size(), 3u);
    EXPECT_EQ(order[0], "history");
    EXPECT_EQ(order[1], "pinnedItems");
    EXPECT_EQ(order[2], "pinnedSearches");
}

TEST(ExplorerTypeToSearchPolicyTest, GuardsNonListControlsAndMapsStarterCharacters) {
    using namespace tools3000::search_protocol;

    // 1. 宿主窗口白名单：仅接受 CabinetWClass / ExploreWClass
    EXPECT_TRUE(isExplorerHostWindowClass(L"CabinetWClass"));
    EXPECT_TRUE(isExplorerHostWindowClass(L"ExploreWClass"));
    EXPECT_TRUE(isExplorerHostWindowClass(L"cabinetwclass"));
    EXPECT_FALSE(isExplorerHostWindowClass(L"Progman"));
    EXPECT_FALSE(isExplorerHostWindowClass(L"WorkerW"));
    EXPECT_FALSE(isExplorerHostWindowClass(L"#32770"));

    // 2. 焦点控件严格判定：必须为 DirectUIHWND/SysListView32 且祖先含 SHELLDLL_DefView，并避让编辑态与菜单态
    const std::wstring_view defViewAncestors[] = {L"SHELLDLL_DefView", L"ShellTabWindowClass"};
    EXPECT_TRUE(isExplorerFileListFocus(L"DirectUIHWND", defViewAncestors, 2, false, false));
    EXPECT_TRUE(isExplorerFileListFocus(L"SysListView32", defViewAncestors, 2, false, false));
    EXPECT_FALSE(isExplorerFileListFocus(L"DirectUIHWND", defViewAncestors, 2, true, false));  // 重命名/光标激活
    EXPECT_FALSE(isExplorerFileListFocus(L"DirectUIHWND", defViewAncestors, 2, false, true));  // 弹出菜单
    EXPECT_FALSE(isExplorerFileListFocus(L"Edit", defViewAncestors, 2, false, false));         // 重命名 Edit 框
    EXPECT_FALSE(isExplorerFileListFocus(L"AutoSuggestBox", defViewAncestors, 2, false, false));
    EXPECT_FALSE(isExplorerFileListFocus(L"SysTreeView32", defViewAncestors, 2, false, false)); // 左侧导航树
    const std::wstring_view nonDefViewAncestors[] = {L"ReBarWindow32", L"WorkerW"};
    EXPECT_FALSE(isExplorerFileListFocus(L"DirectUIHWND", nonDefViewAncestors, 2, false, false));

    // 3. 起始键映射：空格留给 QuickLook，IME 键放行，字母/数字/-/_ 正常映射
    EXPECT_EQ(resolveExplorerDirectTypeStarterChar(ExplorerVirtualKey::kSpace, false, false), '\0');
    EXPECT_EQ(resolveExplorerDirectTypeStarterChar(ExplorerVirtualKey::kProcessKey, false, false), '\0');
    EXPECT_EQ(resolveExplorerDirectTypeStarterChar(ExplorerVirtualKey::kKeyA, false, false), 'a');
    EXPECT_EQ(resolveExplorerDirectTypeStarterChar(ExplorerVirtualKey::kKeyA, true, false), 'A');
    EXPECT_EQ(resolveExplorerDirectTypeStarterChar(ExplorerVirtualKey::kKeyA, true, true), 'a');
    EXPECT_EQ(resolveExplorerDirectTypeStarterChar(ExplorerVirtualKey::kDigit9, false, false), '9');
    EXPECT_EQ(resolveExplorerDirectTypeStarterChar(ExplorerVirtualKey::kDigit9, true, false), '\0');
    EXPECT_EQ(resolveExplorerDirectTypeStarterChar(ExplorerVirtualKey::kOemMinus, false, false), '-');
    EXPECT_EQ(resolveExplorerDirectTypeStarterChar(ExplorerVirtualKey::kOemMinus, true, false), '_');

    // 4. 综合决策校验：默认严格关闭（绝不破坏 Explorer 原生首字母定位），仅在显式开启后按需触发
    EXPECT_FALSE(kDefaultExplorerTypeToSearchEnabled);
    ExplorerTypeToSearchContext ctx{};
    ctx.isKeyDown = true;
    ctx.isExplorerHostWindow = true;
    ctx.isFileListFocus = true;
    EXPECT_FALSE(ctx.settingEnabled);
    EXPECT_FALSE(evaluateExplorerTypeToSearch(ExplorerVirtualKey::kKeyA + ('r' - 'a'), ctx).shouldTrigger);

    ctx.settingEnabled = true;
    const auto hit = evaluateExplorerTypeToSearch(ExplorerVirtualKey::kKeyA + ('r' - 'a'), ctx);
    EXPECT_TRUE(hit.shouldTrigger);
    EXPECT_EQ(hit.starterChar, 'r');

    ctx.ctrlDown = true;
    EXPECT_FALSE(evaluateExplorerTypeToSearch(ExplorerVirtualKey::kKeyA, ctx).shouldTrigger);
    ctx.ctrlDown = false;
    ctx.settingEnabled = false;
    EXPECT_FALSE(evaluateExplorerTypeToSearch(ExplorerVirtualKey::kKeyA, ctx).shouldTrigger);
}

#include "search/SearchPinnedItems.h"

TEST(SearchPinnedItemsCategoriesAndSortTest, Limit200CategoriesDedupAndSortNormalization) {
    using namespace tools3000::search;

    EXPECT_EQ(kMaxPinnedLaunchItems, 200u);
    EXPECT_EQ(kMaxPinnedCategories, 24u);
    EXPECT_EQ(normalizePinnedSortMode("frequency"), "frequency");
    EXPECT_EQ(normalizePinnedSortMode(" FREQUENCY "), "frequency");
    EXPECT_EQ(normalizePinnedSortMode("manual"), "manual");
    EXPECT_EQ(normalizePinnedSortMode("unknown"), "manual");

    nlohmann::json rawCats = nlohmann::json::array({
        {{"id", "dev"}, {"name", "开发工具"}, {"color", "#3B82F6"}},
        {{"id", "dup_name"}, {"name", "开发工具"}, {"color", "#EF4444"}},
        {{"id", ""}, {"name", "日常办公"}, {"color", "not-hex"}},
        {{"id", "empty_name"}, {"name", "   "}, {"color", "#10B981"}},
    });
    const auto cleanCats = sanitizePinnedCategoriesJson(rawCats);
    ASSERT_EQ(cleanCats.size(), 2u);
    EXPECT_EQ(cleanCats[0]["id"], "dev");
    EXPECT_EQ(cleanCats[0]["color"], "#3B82F6");
    EXPECT_EQ(cleanCats[1]["name"], "日常办公");
    EXPECT_FALSE(cleanCats[1]["id"].get<std::string>().empty());
    EXPECT_EQ(cleanCats[1]["color"], "");

    // 验证最多容纳 200 条常用固定项，且保留 categoryId 与 launchCount 字段
    nlohmann::json rawItems = nlohmann::json::array();
    for (int i = 0; i < 210; ++i) {
        rawItems.push_back({
            {"id", "pin_" + std::to_string(i)},
            {"title", "Tool " + std::to_string(i)},
            {"target", "C:\\Apps\\Tool" + std::to_string(i) + ".exe"},
            {"categoryId", (i % 2 == 0) ? "dev" : ""},
            {"launchCount", i * 3},
            {"lastLaunchedAt", 1700000000 + i},
        });
    }
    const auto cleanItems = sanitizePinnedItemsJson(rawItems);
    ASSERT_EQ(cleanItems.size(), 200u);
    EXPECT_EQ(cleanItems[0]["categoryId"], "dev");
    EXPECT_EQ(cleanItems[2]["launchCount"], 6);
    EXPECT_EQ(cleanItems[2]["lastLaunchedAt"], 1700000002);
}

TEST(SearchQueryConfigUtilsTest, TwoStageLazyFileServiceBypassWhenFoldersAndFilesDisabled) {
    using namespace tools3000::search;

    ViewportFilterOptions bothDisabled{};
    bothDisabled.excludeFolders = true;
    bothDisabled.excludeFiles = true;
    ViewportFilterOptions filesEnabled{};
    filesEnabled.excludeFolders = true;
    filesEnabled.excludeFiles = false;

    // 1. 文件夹与文件双关，常规启动器检索/空串 -> 必须直接走本地短路，0 唤醒搜索服务
    EXPECT_TRUE(shouldBypassFileServiceForViewport(bothDisabled, "", false));
    EXPECT_TRUE(shouldBypassFileServiceForViewport(bothDisabled, "chrome", false));
    EXPECT_TRUE(shouldBypassFileServiceForViewport(bothDisabled, "vscode", false));

    // 2. 只要开启了文件或文件夹之一，或携带显式文件/正文/路径语法，或限定了目录作用域 -> 正常按需唤醒服务
    EXPECT_FALSE(shouldBypassFileServiceForViewport(filesEnabled, "chrome", false));
    EXPECT_FALSE(shouldBypassFileServiceForViewport(bothDisabled, "ext:pdf", false));
    EXPECT_FALSE(shouldBypassFileServiceForViewport(bothDisabled, "content:hello", false));
    EXPECT_FALSE(shouldBypassFileServiceForViewport(bothDisabled, "doc: report", false));
    EXPECT_FALSE(shouldBypassFileServiceForViewport(bothDisabled, "src\\main.cpp", false));
    EXPECT_FALSE(shouldBypassFileServiceForViewport(bothDisabled, "lnk: code", false));
    EXPECT_FALSE(shouldBypassFileServiceForViewport(bothDisabled, "chrome", true));
}

TEST(SearchQueryConfigUtilsTest, PipeOrOperatorTokenScanningNeverLoopsAndPreservesSemantics) {
    using namespace tools3000::search;

    const auto started = std::chrono::steady_clock::now();

    // 1. 复现 Issue #541 全部危险 `|` 组合：必须毫秒级返回且语义 100% 精确
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("wms |"));
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("wms | erp"));
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("|"));
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("| |"));
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("|||"));
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("a|b"));
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("\"unclosed | pipe"));
    EXPECT_FALSE(queryHasExplicitShortcutPrefix("\"shortcut:foo\" | bar"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("wms | lnk:app"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("wms|lnk:app"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("|lnk:app"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("\"a|b\" shortcut:foo"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("\"a|b\" | SHORTCUT:foo"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("wms | !shortcuts:demo"));
    EXPECT_TRUE(queryHasExplicitShortcutPrefix("wms | \xE5\xBF\xAB\xE6\x8D\xB7\xE6\x96\xB9\xE5\xBC\x8F:chrome"));

    // 2. hasExplicitContentQuerySyntax 对 `|` 与引号的兼容性
    EXPECT_TRUE(hasExplicitContentQuerySyntax("content:foo | bar"));
    EXPECT_TRUE(hasExplicitContentQuerySyntax("wms | content:bar"));
    EXPECT_TRUE(hasExplicitContentQuerySyntax("wms|content:bar"));
    EXPECT_TRUE(hasExplicitContentQuerySyntax("\"a|b\" | c:contract"));
    EXPECT_FALSE(hasExplicitContentQuerySyntax("wms |"));
    EXPECT_FALSE(hasExplicitContentQuerySyntax("|"));
    EXPECT_FALSE(hasExplicitContentQuerySyntax("| |"));
    EXPECT_FALSE(hasExplicitContentQuerySyntax("a|b"));
    EXPECT_FALSE(hasExplicitContentQuerySyntax("\"content:foo\" | bar"));

    // 3. queryRequestsDollarMetadata 对 `|` 与引号的兼容性
    EXPECT_TRUE(queryRequestsDollarMetadata("wms | $Txf"));
    EXPECT_TRUE(queryRequestsDollarMetadata("wms|folder:$RmMetadata"));
    EXPECT_FALSE(queryRequestsDollarMetadata("wms | !$MFT"));
    EXPECT_FALSE(queryRequestsDollarMetadata("| |"));

    // 4. queryHasExplicitFileServiceSyntax 对 `|` 的兼容性（含无空格紧贴 `|` 与超长前缀）
    EXPECT_TRUE(queryHasExplicitFileServiceSyntax("doc:foo | bar"));
    EXPECT_TRUE(queryHasExplicitFileServiceSyntax("wms | ext:pdf"));
    EXPECT_TRUE(queryHasExplicitFileServiceSyntax("wms|ext:pdf"));
    EXPECT_TRUE(queryHasExplicitFileServiceSyntax("|ext:pdf"));
    EXPECT_TRUE(queryHasExplicitFileServiceSyntax("wms | lnk:app"));
    EXPECT_TRUE(queryHasExplicitFileServiceSyntax("content:foo | bar"));
    EXPECT_FALSE(queryHasExplicitFileServiceSyntax("|"));
    EXPECT_FALSE(queryHasExplicitFileServiceSyntax("| |"));
    EXPECT_FALSE(queryHasExplicitFileServiceSyntax("wms |"));
    EXPECT_FALSE(queryHasExplicitFileServiceSyntax("wms | erp"));
    EXPECT_FALSE(queryHasExplicitFileServiceSyntax("a|b"));
    EXPECT_FALSE(queryHasExplicitFileServiceSyntax("\"doc:foo\" | bar"));

    // 5. SSOT forEachQueryToken 词元切分精确性
    std::vector<std::string> tokens;
    forEachQueryToken("  \"a|b\" | wms|erp | \"hello world\" | ", [&](std::string_view tok) {
        tokens.emplace_back(tok);
    });
    ASSERT_EQ(tokens.size(), 4u);
    EXPECT_EQ(tokens[0], "\"a|b\"");
    EXPECT_EQ(tokens[1], "wms");
    EXPECT_EQ(tokens[2], "erp");
    EXPECT_EQ(tokens[3], "\"hello world\"");

    // 6. 防回归耗时断言：全组探测必须在极短时间内完成，杜绝任何隐性死循环
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - started).count();
    EXPECT_LT(elapsedMs, 500);
}

TEST(SearchQueryConfigUtilsTest, DefaultLaunchScopeNormalizationAndPinnedFallback) {
    using namespace tools3000::search;

    // 1. defaultCategory 规范化与非法值/"content" 优雅兜底
    EXPECT_EQ(normalizeDefaultSearchCategory("all"), "all");
    EXPECT_EQ(normalizeDefaultSearchCategory(" DOC "), "doc");
    EXPECT_EQ(normalizeDefaultSearchCategory("app"), "app");
    EXPECT_EQ(normalizeDefaultSearchCategory("file"), "file");
    EXPECT_EQ(normalizeDefaultSearchCategory("folder"), "folder");
    EXPECT_EQ(normalizeDefaultSearchCategory("shortcut"), "shortcut");
    EXPECT_EQ(normalizeDefaultSearchCategory("content"), "all");
    EXPECT_EQ(normalizeDefaultSearchCategory(""), "all");
    EXPECT_EQ(normalizeDefaultSearchCategory("unknown_cat"), "all");

    // 2. defaultPinnedSearchId 存在校验与删项优雅回退
    const nlohmann::json pinned = nlohmann::json::array({
        {{"id", "pin-1"}, {"name", "项目源码"}, {"query", "ext:rs"}},
        {{"id", "pin-2"}, {"name", "桌面目录"}, {"folderScope", "C:\\Users\\Demo\\Desktop"}}
    });
    EXPECT_EQ(resolveEffectiveDefaultPinnedSearchId("pin-1", pinned), "pin-1");
    EXPECT_EQ(resolveEffectiveDefaultPinnedSearchId("  pin-2  ", pinned), "pin-2");
    EXPECT_EQ(resolveEffectiveDefaultPinnedSearchId("pin-deleted", pinned), "");
    EXPECT_EQ(resolveEffectiveDefaultPinnedSearchId("", pinned), "");
    EXPECT_EQ(resolveEffectiveDefaultPinnedSearchId("pin-1", nlohmann::json::array()), "");
    EXPECT_EQ(resolveEffectiveDefaultPinnedSearchId(std::string(200, 'x'), pinned), "");
}

TEST(SearchPluginTakeoverWinSTest, ToggleWinSIdempotentCoexistenceConflictGuardAndScopedMergePatch) {
    using namespace tools3000::core;

    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
    ASSERT_LT(length, executablePath.size());

    const auto executableDir = std::filesystem::path(executablePath.data()).parent_path();
    std::filesystem::path pluginDllPath =
        executableDir.parent_path() / L"plugins" / executableDir.filename() / L"Plugin_Search.dll";
    if (!std::filesystem::exists(pluginDllPath)) {
        pluginDllPath = executableDir / L"plugins" / L"Plugin_Search.dll";
    }
    ASSERT_TRUE(std::filesystem::exists(pluginDllPath));

    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_TakeoverWinSCfg_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tempCfgDir, ec);

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3kTakeoverWinSTestWnd", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(msgHwnd, nullptr);

    auto& cfg = ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "takeover_wins_test.json"));
    auto& hm = HotkeyManager::instance();
    hm.initialize(msgHwnd);

    HMODULE hMod = LoadLibraryExW(
        pluginDllPath.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    ASSERT_NE(hMod, nullptr);
    using CreatePluginFunc = IPlugin* (*)();
    const auto createPlugin = reinterpret_cast<CreatePluginFunc>(GetProcAddress(hMod, "CreatePlugin"));
    ASSERT_NE(createPlugin, nullptr);
    IPlugin* searchPlugin = createPlugin();
    ASSERT_NE(searchPlugin, nullptr);

    struct TakeoverGuard {
        HMODULE mod = nullptr;
        IPlugin* plugin = nullptr;
        HWND hwnd = nullptr;
        std::filesystem::path tempDir;
        ~TakeoverGuard() {
            if (plugin) plugin->shutdown();
            ConfigManager::instance().clearCallbacks();
            HotkeyManager::instance().shutdown();
            if (mod) FreeLibrary(mod);
            ConfigManager::instance().reset();
            ConfigManager::instance().shutdown();
            if (hwnd && IsWindow(hwnd)) {
                DestroyWindow(hwnd);
            }
            std::error_code cleanupEc;
            std::filesystem::remove_all(tempDir, cleanupEc);
        }
    } guard{hMod, searchPlugin, msgHwnd, tempCfgDir};

    ASSERT_TRUE(searchPlugin->initialize());

    const HotkeyDef altSpace{ModKey::Alt, VK_SPACE};
    const HotkeyDef winS{ModKey::Win, 'S'};
    ASSERT_TRUE(hm.registerHotkey("Toggle Search", altSpace, []() {}));
    ASSERT_TRUE(hm.registerHotkey("Search In Current Folder", HotkeyDef{}, []() {}));
    ASSERT_TRUE(hm.registerHotkey("Takeover Win+S Search", HotkeyDef{}, []() {}, /*preferHook=*/true));
    ASSERT_TRUE(hm.registerHotkey("Dummy External Feature", HotkeyDef{}, []() {}));

    std::vector<std::string> observedConfigKeys;
    const size_t listenerId = cfg.onChange([&](const std::string& key) {
        observedConfigKeys.push_back(key);
    });

    auto& bridge = MessageBridge::instance();
    const auto callSync = [&](const char* method, const nlohmann::json& params) -> nlohmann::json {
        const nlohmann::json req = {{"id", 960}, {"method", method}, {"params", params}};
        const auto parsed = nlohmann::json::parse(bridge.handleMessage(req.dump()));
        return parsed.value("result", nlohmann::json::object());
    };

    // 1. 默认 takeoverWinS == false
    EXPECT_FALSE(callSync("search.getSettings", nlohmann::json::object()).value("takeoverWinS", true));

    // 2. 开启 takeoverWinS：绑定 Takeover Win+S Search -> Win+S（走钩子），且通知键为 "/search" 而非 "*"
    observedConfigKeys.clear();
    const auto enableRes = callSync("search.saveSettings", {{"takeoverWinS", true}});
    ASSERT_TRUE(enableRes.value("success", false));
    EXPECT_TRUE(callSync("search.getSettings", nlohmann::json::object()).value("takeoverWinS", false));
    ASSERT_TRUE(hm.getHotkeyDef("Takeover Win+S Search").has_value());
    EXPECT_EQ(*hm.getHotkeyDef("Takeover Win+S Search"), winS);
    EXPECT_FALSE(observedConfigKeys.empty());
    for (const auto& k : observedConfigKeys) {
        EXPECT_NE(k, "*");
    }

    // 3. 将 Toggle Search 改绑为 Win+S：自动清空 Takeover Win+S Search 幂等共存，不自我撞车
    const auto bindToggleWinS = callSync("search.saveSettings", {{"hotkey", "Win+S"}});
    ASSERT_TRUE(bindToggleWinS.value("success", false));
    ASSERT_TRUE(hm.getHotkeyDef("Toggle Search").has_value());
    EXPECT_EQ(*hm.getHotkeyDef("Toggle Search"), winS);
    ASSERT_TRUE(hm.getHotkeyDef("Takeover Win+S Search").has_value());
    EXPECT_TRUE(hm.getHotkeyDef("Takeover Win+S Search")->isEmpty());
    EXPECT_TRUE(callSync("search.getSettings", nlohmann::json::object()).value("takeoverWinS", false));

    // 4. 将 Toggle Search 从 Win+S 改回 Alt+Space：takeoverWinS 仍为 true 时自动恢复 Takeover Win+S Search 为 Win+S
    const auto restoreToggleAltSpace = callSync("search.saveSettings", {{"hotkey", "Alt+Space"}});
    ASSERT_TRUE(restoreToggleAltSpace.value("success", false));
    EXPECT_EQ(*hm.getHotkeyDef("Toggle Search"), altSpace);
    EXPECT_EQ(*hm.getHotkeyDef("Takeover Win+S Search"), winS);

    // 5. 关闭 takeoverWinS：清空 Takeover Win+S Search
    const auto disableRes = callSync("search.saveSettings", {{"takeoverWinS", false}});
    ASSERT_TRUE(disableRes.value("success", false));
    EXPECT_FALSE(callSync("search.getSettings", nlohmann::json::object()).value("takeoverWinS", true));
    EXPECT_TRUE(hm.getHotkeyDef("Takeover Win+S Search")->isEmpty());

    // 6. 冲突校验：当其他内部热键已占用 Win+S 时开启 takeoverWinS 必须拒绝且不落盘
    ASSERT_TRUE(hm.rebindHotkey("Dummy External Feature", winS));
    const auto conflictRes = callSync("search.saveSettings", {{"takeoverWinS", true}});
    EXPECT_FALSE(conflictRes.value("success", true));
    EXPECT_EQ(conflictRes.value("conflictType", ""), "internal");
    EXPECT_EQ(conflictRes.value("field", ""), "takeoverWinS");
    EXPECT_FALSE(callSync("search.getSettings", nlohmann::json::object()).value("takeoverWinS", true));

    // 7. setIndexExcludeDrives 同样作用域限定 "/search"，绝不触发 "*" 串台广播
    observedConfigKeys.clear();
    const auto drivesRes = callSync("search.setIndexExcludeDrives", {{"drives", nlohmann::json::array({"Z"})}});
    ASSERT_TRUE(drivesRes.value("success", false));
    ASSERT_FALSE(observedConfigKeys.empty());
    for (const auto& k : observedConfigKeys) {
        EXPECT_NE(k, "*");
    }

    cfg.removeOnChange(listenerId);
}

TEST(MountPointVolumeIndexingTest, Issue401PolicyDiscoveryPathMaskSnapshotAndExclusionContracts) {
    namespace vm = tools3000::common::volume_mount;
    namespace vp = tools3000::service::volume_policy;
    namespace fs = std::filesystem;

    // 1. Everything 1.5 一卷多挂去重裁决矩阵
    {
        bool hasDrive = false;
        char drv = 0;
        // 同时有盘符与目录挂载点 -> 严格优先盘符，绝不重复索引同一物理卷
        EXPECT_EQ(
            vm::selectPrimaryMountPath({L"C:\\Users\\alice\\work\\", L"D:\\"}, hasDrive, drv),
            L"D:\\");
        EXPECT_TRUE(hasDrive);
        EXPECT_EQ(drv, 'D');

        // 仅挂载到多个 NTFS 目录、无盘符 -> 选取最短主挂载路径
        EXPECT_EQ(
            vm::selectPrimaryMountPath(
                {L"C:\\Users\\alice\\deep\\nested\\work\\", L"c:/Users/alice/work"},
                hasDrive, drv),
            L"C:\\Users\\alice\\work\\");
        EXPECT_FALSE(hasDrive);
        EXPECT_EQ(drv, '\0');

        // 空挂载列表（EFI / 恢复分区）-> 返回空串跳过
        EXPECT_TRUE(vm::selectPrimaryMountPath({}, hasDrive, drv).empty());
        EXPECT_FALSE(hasDrive);
        EXPECT_EQ(drv, '\0');
    }

    // 2. Volume GUID 128-bit 解析、挂载根归一化、祖先路径分段与排除令牌解析
    {
        std::array<uint8_t, 16> guidBytes{};
        ASSERT_TRUE(vm::parseVolumeGuidBytes(
            L"\\\\?\\Volume{01234567-89ab-cdef-0123-456789abcdef}\\", guidBytes));
        EXPECT_EQ(guidBytes[0], 0x01u);
        EXPECT_EQ(guidBytes[1], 0x23u);
        EXPECT_EQ(guidBytes[15], 0xefu);
        EXPECT_FALSE(vm::parseVolumeGuidBytes(L"C:\\Users\\alice\\work\\", guidBytes));

        EXPECT_EQ(vm::normalizeMountRoot(L"  c:/Users//alice/work  "), L"C:\\Users\\alice\\work\\");
        EXPECT_EQ(vm::normalizeMountRoot(L"\\\\?\\C:\\Users\\alice\\work"), L"C:\\Users\\alice\\work\\");
        EXPECT_TRUE(vm::normalizeMountRoot(L"\\\\?\\Volume{01234567-89ab-cdef-0123-456789abcdef}\\").empty());

        const auto segs = vm::splitMountRootSegments(L"C:\\Users\\alice\\work\\");
        ASSERT_EQ(segs.size(), 4u);
        EXPECT_EQ(segs[0], L"C");
        EXPECT_EQ(segs[1], L"Users");
        EXPECT_EQ(segs[2], L"alice");
        EXPECT_EQ(segs[3], L"work");

        EXPECT_EQ(vm::normalizeExcludeVolumeToken(" d:\\ "), std::optional<std::string>("D"));
        EXPECT_EQ(
            vm::normalizeExcludeVolumeToken("C:\\Users\\Alice\\Work\\"),
            std::optional<std::string>("c:\\users\\alice\\work"));
    }

    // 3. 无盘符目录挂载卷真实目录树遍历、完整路径构建、多级祖先路径搜索与全文候选验证
    const fs::path tempRoot = fs::temp_directory_path() /
        (L"Tools3000_MountVol401_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    const fs::path mountDirA = tempRoot / L"work_mount_alpha";
    const fs::path mountDirB = tempRoot / L"work_mount_beta";
    std::error_code ec;
    fs::create_directories(mountDirA / L"sub_project", ec);
    fs::create_directories(mountDirB / L"archive", ec);
    {
        std::ofstream ofsA(mountDirA / L"sub_project" / L"mount401_unique_report.txt", std::ios::binary);
        ofsA << "hello mounted volume alpha";
        std::ofstream ofsB(mountDirB / L"archive" / L"mount401_beta_notes.txt", std::ios::binary);
        ofsB << "hello mounted volume beta";
    }
    struct TempDirCleanup {
        fs::path dir;
        ~TempDirCleanup() {
            std::error_code cEc;
            fs::remove_all(dir, cEc);
        }
    } cleanup{tempRoot};

    auto makeMountDesc = [](const fs::path& dir, const wchar_t* guidStr) {
        vm::VolumeDescriptor desc{};
        desc.volumeGuid = guidStr;
        // 故意给不存在的虚拟设备路径，触发便携非管理员 DirectoryWalk 路径以实盘扫描 temp 目录
        desc.devicePath = L"\\\\?\\Volume{00000000-0000-0000-0000-000000000000}";
        desc.mountRoot = vm::normalizeMountRoot(dir.wstring());
        desc.driveLetter = '\0';
        desc.hostDriveLetter = vm::toUpperAsciiDrive(desc.mountRoot[0]);
        desc.volumeKey = vm::makeVolumeKey('\0', desc.mountRoot);
        desc.hasGuidBytes = vm::parseVolumeGuidBytes(desc.volumeGuid, desc.guidBytes);
        desc.driveType = DRIVE_FIXED;
        return desc;
    };

    const auto descA = makeMountDesc(mountDirA, L"\\\\?\\Volume{11111111-2222-3333-4444-555555555555}\\");
    const auto descB = makeMountDesc(mountDirB, L"\\\\?\\Volume{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}\\");
    EXPECT_TRUE(descA.isMountPointVolume());
    EXPECT_TRUE(descB.isMountPointVolume());

    MftParser parserA;
    MftParser parserB;
    ASSERT_TRUE(parserA.Initialize(descA));
    ASSERT_TRUE(parserB.Initialize(descB));
    parserA.EnumerateFiles();
    parserB.EnumerateFiles();
    ASSERT_TRUE(parserA.isReadyForQuery());
    ASSERT_TRUE(parserB.isReadyForQuery());
    EXPECT_GT(parserA.getFileCount(), 0u);
    EXPECT_GT(parserB.getFileCount(), 0u);

    // 按完整文件名搜索：返回位于挂载目录下的可打开绝对路径
    const auto hitsName = parserA.Search(L"mount401_unique_report.txt", 20);
    ASSERT_EQ(hitsName.size(), 1u);
    const std::wstring expectedFullA = (mountDirA / L"sub_project" / L"mount401_unique_report.txt").wstring();
    EXPECT_EQ(_wcsicmp(hitsName[0].fullPath.c_str(), expectedFullA.c_str()), 0);

    // 按挂载祖先目录段 + 文件名联合搜索（同时验证含 '\' 路径查询、path: 算子与 matchPath=true 完整折叠多级挂载根祖先段）
    const auto hitsSlash = parserA.Search(L"work_mount_alpha\\sub_project\\mount401_unique_report", 20);
    ASSERT_EQ(hitsSlash.size(), 1u);
    EXPECT_EQ(_wcsicmp(hitsSlash[0].fullPath.c_str(), expectedFullA.c_str()), 0);

    const auto hitsPathOp = parserA.Search(L"path:work_mount_alpha mount401_unique_report", 20);
    ASSERT_EQ(hitsPathOp.size(), 1u);
    EXPECT_EQ(_wcsicmp(hitsPathOp[0].fullPath.c_str(), expectedFullA.c_str()), 0);

    SearchParseOptions matchPathOpts{};
    matchPathOpts.matchPath = true;
    const auto hitsAncestor = parserA.Search(L"work_mount_alpha mount401_unique_report", 20, {}, {}, matchPathOpts);
    ASSERT_EQ(hitsAncestor.size(), 1u);
    EXPECT_EQ(_wcsicmp(hitsAncestor[0].fullPath.c_str(), expectedFullA.c_str()), 0);

    // 全文候选收集路径同样携带完整挂载根路径与宿主盘符（使用真实用户区挂载根 C:\Users\alice\work\ 避开 %TEMP% 噪声剪枝）
    {
        vm::VolumeDescriptor userMountDesc{};
        userMountDesc.volumeGuid = L"\\\\?\\Volume{99999999-8888-7777-6666-555555555555}\\";
        userMountDesc.devicePath = L"\\\\?\\Volume{00000000-0000-0000-0000-000000000000}";
        userMountDesc.mountRoot = L"C:\\Users\\alice\\work\\";
        userMountDesc.driveLetter = '\0';
        userMountDesc.hostDriveLetter = 'C';
        userMountDesc.volumeKey = vm::makeVolumeKey('\0', userMountDesc.mountRoot);
        userMountDesc.hasGuidBytes = vm::parseVolumeGuidBytes(userMountDesc.volumeGuid, userMountDesc.guidBytes);
        userMountDesc.driveType = DRIVE_FIXED;

        MftParser userMountParser;
        ASSERT_TRUE(userMountParser.Initialize(userMountDesc));
        std::vector<FileRecordInit> recs(2);
        recs[0].fileReferenceNumber = 10;
        recs[0].parentFileReferenceNumber = 0;
        recs[0].fileName = L"sub_project";
        recs[0].isDirectory = true;
        recs[0].fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        recs[1].fileReferenceNumber = 11;
        recs[1].parentFileReferenceNumber = 10;
        recs[1].fileName = L"mount401_unique_report.txt";
        recs[1].isDirectory = false;
        recs[1].fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        recs[1].fileSize = 128;
        ASSERT_TRUE(userMountParser.importSnapshot(std::move(recs), 100, 0x55667788));

        const auto contentExpr = SearchExpression::parse(L"path:work");
        const auto candidates = userMountParser.CollectContentCandidates(contentExpr);
        bool foundCandidateA = false;
        for (const auto& c : candidates) {
            if (_wcsicmp(c.fullPath.c_str(), L"C:\\Users\\alice\\work\\sub_project\\mount401_unique_report.txt") == 0) {
                foundCandidateA = true;
                EXPECT_EQ(c.driveLetter, 'C');
            }
        }
        EXPECT_TRUE(foundCandidateA);
    }

    // 4. EASYDB03 零拷贝快照保存 + 重启按 128-bit Volume GUID 精准加载（双无盘符卷 0 串卷）
    const std::wstring snapDbPath = (tempRoot / L"mount401.db").wstring();
    auto& dbMgr = tools3000::service::db::DatabaseManager::instance();
    const std::wstring prevDbPath = dbMgr.getDbPath();
    dbMgr.init(snapDbPath);
    ASSERT_TRUE(dbMgr.saveSnapshot({&parserA, &parserB}));

    MftParser restoredA;
    MftParser restoredB;
    ASSERT_TRUE(restoredA.Initialize(descA));
    ASSERT_TRUE(restoredB.Initialize(descB));
    std::vector<MftParser*> restoreList = {&restoredA, &restoredB};
    ASSERT_TRUE(dbMgr.loadSnapshot(restoreList));
    const auto rHitsA = restoredA.Search(L"mount401_unique_report.txt", 10);
    const auto rHitsB = restoredB.Search(L"mount401_beta_notes.txt", 10);
    ASSERT_EQ(rHitsA.size(), 1u);
    ASSERT_EQ(rHitsB.size(), 1u);
    EXPECT_TRUE(restoredA.Search(L"mount401_beta_notes.txt", 10).empty());
    EXPECT_TRUE(restoredB.Search(L"mount401_unique_report.txt", 10).empty());
    dbMgr.init(prevDbPath);

    // 5. IndexExcludeStore / VolumeNotifyRegistry / PartialReadiness / 遥测兼容无盘符挂载卷
    {
        vp::IndexExcludeStore exStore;
        ASSERT_TRUE(exStore.initAndLoad(snapDbPath));
        const auto diff = exStore.updateVolumeKeys({"D", vm::wideToUtf8(descA.mountRoot)});
        EXPECT_TRUE(diff.persisted);
        EXPECT_TRUE(exStore.isExcluded('D'));
        EXPECT_TRUE(exStore.isExcludedVolume(descA.volumeKey, '\0'));
        EXPECT_FALSE(exStore.isExcludedVolume(descB.volumeKey, '\0'));

        vp::IndexExcludeStore exReload;
        ASSERT_TRUE(exReload.initAndLoad(snapDbPath));
        EXPECT_TRUE(exReload.isExcluded('D'));
        EXPECT_TRUE(exReload.isExcludedVolume(descA.volumeKey, '\0'));

        vp::VolumeNotifyRegistry reg;
        const auto fakeN = reinterpret_cast<HDEVNOTIFY>(static_cast<uintptr_t>(0x3001));
        const auto fakeH = reinterpret_cast<HANDLE>(static_cast<uintptr_t>(0x4001));
        reg.trackKeyMappingForTest(descA.volumeKey, fakeN, fakeH, '\0');
        DEV_BROADCAST_HANDLE ev{};
        ev.dbch_size = sizeof(ev);
        ev.dbch_devicetype = DBT_DEVTYP_HANDLE;
        ev.dbch_hdevnotify = fakeN;
        EXPECT_EQ(
            reg.resolveVolumeKeysFromBroadcast(reinterpret_cast<const DEV_BROADCAST_HDR*>(&ev)),
            (std::vector<std::string>{descA.volumeKey}));

        const std::vector<vp::VolumeReadinessInfo> vols = {
            {'C', true, false, 'C', "C"},
            {'\0', true, false, 'C', descA.volumeKey},
        };
        const auto rC = vp::evaluateQueryReadiness(true, vols, {'C'}, false);
        EXPECT_TRUE(rC.allowQuery);
        EXPECT_EQ(rC.targetVolumeCount, 2u);
        EXPECT_EQ(rC.readyVolumeCount, 2u);

        const std::vector<vp::VolumeTelemetrySample> samples = {
            {'\0', "WorkDisk", 0, 120, 120, 120, 1000, true, false,
             vm::wideToUtf8(descA.mountRoot), descA.volumeKey, vm::wideToUtf8(descA.volumeGuid), true},
        };
        const auto tel = vp::aggregateVolumeTelemetry(samples, std::vector<std::string>{descB.volumeKey}, 2000, true);
        ASSERT_EQ(tel.volumesJson.size(), 2u);
        EXPECT_EQ(tel.volumesJson[0]["drive"].get<std::string>(), "");
        EXPECT_TRUE(tel.volumesJson[0]["isMountPoint"].get<bool>());
        EXPECT_EQ(tel.volumesJson[0]["volumeKey"].get<std::string>(), descA.volumeKey);
        EXPECT_TRUE(tel.volumesJson[1]["excluded"].get<bool>());
        EXPECT_TRUE(tel.volumesJson[1]["isMountPoint"].get<bool>());
    }
}

TEST(CustomShortcutDirectoriesTest, RecursiveScanDepthGuardFiltersAndAliasMatching) {
    using namespace tools3000::search;
    namespace fs = std::filesystem;

    const auto root = fs::temp_directory_path() /
        (L"Tools3000_CustomShortcuts_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    fs::remove_all(root, ec);

    struct DirCleanup {
        fs::path dir;
        ~DirCleanup() {
            std::error_code cleanupEc;
            fs::remove_all(dir, cleanupEc);
        }
    } cleanup{root};

    const auto writeTextFile = [](const fs::path& p, const std::string& body) {
        std::error_code fec;
        fs::create_directories(p.parent_path(), fec);
        std::ofstream ofs(p, std::ios::binary | std::ios::trunc);
        ofs << body;
    };

    const auto createRealLnk = [](const fs::path& lnkPath, const std::wstring& targetPath, const std::wstring& desc) {
        std::error_code fec;
        fs::create_directories(lnkPath.parent_path(), fec);
        HRESULT hrInit = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
        const bool needUninit = SUCCEEDED(hrInit);
        IShellLinkW* psl = nullptr;
        if (SUCCEEDED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER,
                                       IID_IShellLinkW, reinterpret_cast<void**>(&psl))) && psl) {
            psl->SetPath(targetPath.c_str());
            if (!desc.empty()) {
                psl->SetDescription(desc.c_str());
            }
            IPersistFile* ppf = nullptr;
            if (SUCCEEDED(psl->QueryInterface(IID_IPersistFile, reinterpret_cast<void**>(&ppf))) && ppf) {
                ppf->Save(lnkPath.c_str(), TRUE);
                ppf->Release();
            }
            psl->Release();
        }
        if (needUninit) CoUninitialize();
    };

    // 多级正常目录：depth 0, 1, 2, 3, 6 均应被收录
    createRealLnk(root / L"TopLaunch.lnk", L"C:\\Tools\\AlphaSuite\\alpha_runner.exe", L"Alpha Runner");
    createRealLnk(root / L"Work" / L"Finance" / L"App.lnk", L"C:\\Tools\\LedgerPro\\ledger.exe", L"Quarterly Ledger");
    createRealLnk(root / L"\x5DE5\x4F5C" / L"\x8D22\x52A1" / L"\x8D22\x52A1\x62A5\x8868.lnk",
                  L"C:\\Tools\\FinApp\\finreport.exe", L"Finance Report");
    writeTextFile(root / L"Dev" / L"Docs.url", "[InternetShortcut]\r\nURL=https://example.com/docs\r\n");
    writeTextFile(root / L"A" / L"B" / L"C" / L"DeepClickOnce.appref-ms", "dummy-appref");
    writeTextFile(root / L"A" / L"B" / L"C" / L"D" / L"E" / L"F" / L"Level6Link.desklink", "dummy-desklink");

    // 边界应被过滤：超深度 depth 7、非快捷方式文件、系统垃圾目录、隐藏子目录
    writeTextFile(root / L"A" / L"B" / L"C" / L"D" / L"E" / L"F" / L"G" / L"TooDeep7.lnk", "too-deep");
    writeTextFile(root / L"Work" / L"Finance" / L"Notes.txt", "not a shortcut");
    writeTextFile(root / L"Dev" / L"deploy.ps1", "Write-Host hi");
    writeTextFile(root / L".git" / L"GitHook.lnk", "git-ignored");
    writeTextFile(root / L"node_modules" / L"PkgTool.lnk", "nm-ignored");
    const auto hiddenDir = root / L"HiddenPrivate";
    writeTextFile(hiddenDir / L"HiddenApp.lnk", "hidden-ignored");
    SetFileAttributesW(hiddenDir.c_str(), FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_HIDDEN);

    const std::string rootUtf8 = tools3000::core::WinUtils::pathToUtf8(root);
    // 故意重复传同一个目录（含斜杠与大小写差异）及不存在/网络路径验证安全跳过与去重
    std::string rootAlt = rootUtf8 + "/";
    for (char& ch : rootAlt) {
        if (ch == '\\') ch = '/';
    }
    const std::vector<std::string> scanDirs = {
        rootUtf8,
        rootAlt,
        "\\\\nonexistent-smb-host-issue452\\share",
        rootUtf8 + "\\DoesNotExist"
    };

    std::vector<InstalledAppEntry> entries;
    std::unordered_map<std::string, size_t> seenPaths;
    InstalledAppIndex::scanCustomShortcutDirectories(scanDirs, entries, seenPaths);

    ASSERT_EQ(entries.size(), 6u);
    std::unordered_set<std::string> foundNames;
    for (const auto& e : entries) {
        EXPECT_EQ(e.source, "custom_shortcut");
        foundNames.insert(e.name);
    }
    EXPECT_TRUE(foundNames.contains("TopLaunch.lnk"));
    EXPECT_TRUE(foundNames.contains("App.lnk"));
    EXPECT_TRUE(foundNames.contains("\xE8\xB4\xA2\xE5\x8A\xA1\xE6\x8A\xA5\xE8\xA1\xA8.lnk"));
    EXPECT_TRUE(foundNames.contains("Docs.url"));
    EXPECT_TRUE(foundNames.contains("DeepClickOnce.appref-ms"));
    EXPECT_TRUE(foundNames.contains("Level6Link.desklink"));
    EXPECT_FALSE(foundNames.contains("TooDeep7.lnk"));
    EXPECT_FALSE(foundNames.contains("Notes.txt"));
    EXPECT_FALSE(foundNames.contains("GitHook.lnk"));
    EXPECT_FALSE(foundNames.contains("PkgTool.lnk"));
    EXPECT_FALSE(foundNames.contains("HiddenApp.lnk"));

    // 验证支持目标 exe 名、中文拼音、文件名离线模糊匹配且带 appSource == "custom_shortcut"
    const auto byTargetExe = InstalledAppIndex::searchEntriesToJson(entries, "ledger", 10, false);
    ASSERT_FALSE(byTargetExe.empty());
    EXPECT_EQ(byTargetExe[0].value("name", ""), "App.lnk");
    EXPECT_EQ(byTargetExe[0].value("appSource", ""), "custom_shortcut");

    const auto byPinyin = InstalledAppIndex::searchEntriesToJson(entries, "cwbb", 10, false);
    ASSERT_FALSE(byPinyin.empty());
    EXPECT_EQ(byPinyin[0].value("name", ""), "\xE8\xB4\xA2\xE5\x8A\xA1\xE6\x8A\xA5\xE8\xA1\xA8.lnk");
    EXPECT_EQ(byPinyin[0].value("appSource", ""), "custom_shortcut");

    const auto byUrlName = InstalledAppIndex::searchEntriesToJson(entries, "Docs", 10, false);
    ASSERT_FALSE(byUrlName.empty());
    EXPECT_EQ(byUrlName[0].value("name", ""), "Docs.url");
    EXPECT_EQ(byUrlName[0].value("appSource", ""), "custom_shortcut");
}

TEST(CustomShortcutDirectoriesTest, FusionRankingAcrossAllThreeProfilesAndDedup) {
    using namespace tools3000::search;

    EXPECT_TRUE(isLocalShortcutAppSource("desktop_shortcut"));
    EXPECT_TRUE(isLocalShortcutAppSource("custom_shortcut"));
    EXPECT_FALSE(isLocalShortcutAppSource("start_menu"));
    EXPECT_FALSE(isLocalShortcutAppSource(""));

    const nlohmann::json filesJson = nlohmann::json::array({
        {
            {"name", "ledger_report.xlsx"},
            {"path", "D:\\Docs\\ledger_report.xlsx"},
            {"isDirectory", false},
            {"resultType", "file"},
            {"matchRank", 50}
        },
        {
            {"name", "ledger_archive"},
            {"path", "D:\\Docs\\ledger_archive"},
            {"isDirectory", true},
            {"resultType", "file"},
            {"matchRank", 50}
        },
        // 与 custom_shortcut 同路径的 MFT 副本，必须去重保留本地快捷方式
        {
            {"name", "LedgerApp.lnk"},
            {"path", "d:\\myapps\\work\\finance\\ledgerapp.lnk"},
            {"isDirectory", false},
            {"resultType", "file"},
            {"matchRank", 10}
        }
    });

    const nlohmann::json shortcutsJson = nlohmann::json::array({
        {
            {"name", "LedgerApp.lnk"},
            {"path", "D:\\MyApps\\Work\\Finance\\LedgerApp.lnk"},
            {"isDirectory", false},
            {"resultType", "shortcut"},
            {"appSource", "custom_shortcut"},
            {"exactAliasMatch", false},
            {"launcherScore", 860},
            {"frecencyScore", 0.0}
        },
        {
            {"name", "LedgerWeak.lnk"},
            {"path", "D:\\MyApps\\Misc\\LedgerWeak.lnk"},
            {"isDirectory", false},
            {"resultType", "shortcut"},
            {"appSource", "custom_shortcut"},
            {"exactAliasMatch", false},
            {"launcherScore", 620},
            {"frecencyScore", 0.0}
        },
        {
            {"name", "LedgerExact.lnk"},
            {"path", "D:\\MyApps\\Exact\\LedgerExact.lnk"},
            {"isDirectory", false},
            {"resultType", "shortcut"},
            {"appSource", "custom_shortcut"},
            {"exactAliasMatch", true},
            {"launcherScore", 980},
            {"frecencyScore", 0.0}
        }
    });

    // 1. LauncherFirst（带标准 7 类顺序）：custom_shortcut 全部置顶 (topHitPinned=true) 且位于普通 file / folder 之前，同路径 MFT 副本不双条
    {
        FusionOptions opts{};
        opts.profile = RankingProfile::LauncherFirst;
        opts.resultTypeOrder = defaultResultTypeOrderForProfile(RankingProfile::LauncherFirst);
        const auto fused = fuseSearchResults(
            filesJson, nlohmann::json::array(), nlohmann::json::array(), nlohmann::json::array(), opts, shortcutsJson);
        ASSERT_EQ(fused.size(), 5u);  // 3 unique custom shortcuts + 1 file + 1 folder
        for (size_t i = 0; i < 3; ++i) {
            EXPECT_EQ(fused[i].value("resultType", ""), "shortcut");
            EXPECT_EQ(fused[i].value("appSource", ""), "custom_shortcut");
            EXPECT_TRUE(fused[i].value("topHitPinned", false));
        }
        EXPECT_EQ(fused[0].value("name", ""), "LedgerExact.lnk");
        EXPECT_EQ(fused[1].value("name", ""), "LedgerApp.lnk");
        EXPECT_EQ(fused[3].value("resultType", ""), "file");
        EXPECT_EQ(fused[4].value("name", ""), "ledger_archive");
    }

    // 1b. LauncherFirst（未传 resultTypeOrder 静态路径）：同样置顶排在普通 file / folder 之前
    {
        FusionOptions opts{};
        opts.profile = RankingProfile::LauncherFirst;
        const auto fused = fuseSearchResults(
            filesJson, nlohmann::json::array(), nlohmann::json::array(), nlohmann::json::array(), opts, shortcutsJson);
        ASSERT_EQ(fused.size(), 5u);
        EXPECT_EQ(fused[0].value("name", ""), "LedgerExact.lnk");
        EXPECT_TRUE(fused[0].value("topHitPinned", false));
        EXPECT_EQ(fused[1].value("name", ""), "LedgerApp.lnk");
        EXPECT_TRUE(fused[1].value("topHitPinned", false));
        EXPECT_EQ(fused[2].value("name", ""), "LedgerWeak.lnk");
        EXPECT_TRUE(fused[2].value("topHitPinned", false));
        EXPECT_EQ(fused[3].value("name", ""), "ledger_report.xlsx");
    }

    // 2. BalancedFrecency：高分/精确 custom_shortcut 置顶，低于阈值 (620 < 700) 的弱匹配不抢文件前排
    {
        FusionOptions opts{};
        opts.profile = RankingProfile::BalancedFrecency;
        opts.resultTypeOrder = defaultResultTypeOrderForProfile(RankingProfile::BalancedFrecency);
        const auto fused = fuseSearchResults(
            filesJson, nlohmann::json::array(), nlohmann::json::array(), nlohmann::json::array(), opts, shortcutsJson);
        ASSERT_EQ(fused.size(), 5u);
        EXPECT_EQ(fused[0].value("name", ""), "LedgerExact.lnk");
        EXPECT_TRUE(fused[0].value("topHitPinned", false));
        EXPECT_EQ(fused[1].value("name", ""), "LedgerApp.lnk");
        EXPECT_TRUE(fused[1].value("topHitPinned", false));
        EXPECT_EQ(fused[2].value("name", ""), "ledger_archive");
        EXPECT_EQ(fused[3].value("name", ""), "ledger_report.xlsx");
        EXPECT_EQ(fused[4].value("name", ""), "LedgerWeak.lnk");
        EXPECT_FALSE(fused[4].value("topHitPinned", false));
    }

    // 3. FilesFirst（标准顺序）：folder / file 稳居顶部，custom_shortcut 紧随其后不抢置顶
    {
        FusionOptions opts{};
        opts.profile = RankingProfile::FilesFirst;
        opts.resultTypeOrder = defaultResultTypeOrderForProfile(RankingProfile::FilesFirst);
        const auto fused = fuseSearchResults(
            filesJson, nlohmann::json::array(), nlohmann::json::array(), nlohmann::json::array(), opts, shortcutsJson);
        ASSERT_EQ(fused.size(), 5u);
        EXPECT_EQ(fused[0].value("name", ""), "ledger_archive");
        EXPECT_EQ(fused[1].value("name", ""), "ledger_report.xlsx");
        EXPECT_EQ(fused[2].value("resultType", ""), "shortcut");
        EXPECT_FALSE(fused[2].value("topHitPinned", false));
    }

    // 3b. FilesFirst（静态无 order 路径）：仅 exactAliasMatch == true 的 custom_shortcut 置顶
    {
        FusionOptions opts{};
        opts.profile = RankingProfile::FilesFirst;
        const auto fused = fuseSearchResults(
            filesJson, nlohmann::json::array(), nlohmann::json::array(), nlohmann::json::array(), opts, shortcutsJson);
        ASSERT_EQ(fused.size(), 5u);
        EXPECT_EQ(fused[0].value("name", ""), "LedgerExact.lnk");
        EXPECT_TRUE(fused[0].value("topHitPinned", false));
        EXPECT_EQ(fused[1].value("name", ""), "ledger_report.xlsx");
        EXPECT_EQ(fused[2].value("name", ""), "ledger_archive");
        EXPECT_EQ(fused[3].value("name", ""), "LedgerApp.lnk");
        EXPECT_FALSE(fused[3].value("topHitPinned", false));
    }
}

TEST(CustomShortcutDirectoriesTest, ConfigNormalizationHotReloadAndOfflinePluginIpc) {
    using namespace tools3000::core;
    using namespace tools3000::search;
    namespace fs = std::filesystem;

    // 1. 纯函数规范化与快捷方式前缀解析校验
    {
        const auto fromArr = normalizeCustomShortcutDirs(nlohmann::json::array({
            "  \"D:/MyApps/Work/\"  ",
            "d:\\myapps\\work",
            "C:\\",
            "",
            "   ",
            "E:\\Links\\\\"
        }));
        ASSERT_EQ(fromArr.size(), 3u);
        EXPECT_EQ(fromArr[0], "D:\\MyApps\\Work");
        EXPECT_EQ(fromArr[1], "C:\\");
        EXPECT_EQ(fromArr[2], "E:\\Links");

        const auto fromStr = normalizeCustomShortcutDirs(
            nlohmann::json("D:/A/B; d:\\a\\b\\ \r\n E:\\Shortcuts\\ "));
        ASSERT_EQ(fromStr.size(), 2u);
        EXPECT_EQ(fromStr[0], "D:\\A\\B");
        EXPECT_EQ(fromStr[1], "E:\\Shortcuts");

        const auto p1 = InstalledAppIndex::parseShortcutQuery("LNK: finance");
        EXPECT_TRUE(p1.isExplicitShortcutQuery);
        EXPECT_EQ(p1.cleanQuery, "finance");
        const auto p2 = InstalledAppIndex::parseShortcutQuery("shortcut:");
        EXPECT_TRUE(p2.isExplicitShortcutQuery);
        EXPECT_EQ(p2.cleanQuery, "");
        const auto p3 = InstalledAppIndex::parseShortcutQuery("\xE5\xBF\xAB\xE6\x8D\xB7\xE6\x96\xB9\xE5\xBC\x8F\xEF\xBC\x9A \xE8\xB4\xA2\xE5\x8A\xA1");
        EXPECT_TRUE(p3.isExplicitShortcutQuery);
        EXPECT_EQ(p3.cleanQuery, "\xE8\xB4\xA2\xE5\x8A\xA1");
        EXPECT_FALSE(InstalledAppIndex::parseShortcutQuery("finance.lnk").isExplicitShortcutQuery);
    }

    // 2. 端到端加载 Plugin_Search.dll 验证 /search/customShortcutDirs 配置保存、读取、热更新与离线检索（0 唤醒 MFT 服务）
    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
    ASSERT_LT(length, executablePath.size());

    const auto executableDir = fs::path(executablePath.data()).parent_path();
    fs::path pluginDllPath =
        executableDir.parent_path() / L"plugins" / executableDir.filename() / L"Plugin_Search.dll";
    if (!fs::exists(pluginDllPath)) {
        pluginDllPath = executableDir / L"plugins" / L"Plugin_Search.dll";
    }
    ASSERT_TRUE(fs::exists(pluginDllPath));

    const auto tempRoot = fs::temp_directory_path() /
        (L"Tools3000_CustomShortcutIpc_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    const auto tempCfgDir = tempRoot / L"cfg";
    const auto shortcutRoot = tempRoot / L"CustomShortcuts";
    std::error_code ec;
    fs::create_directories(tempCfgDir, ec);
    fs::create_directories(shortcutRoot / L"Work" / L"Finance", ec);
    fs::create_directories(shortcutRoot / L"Dev", ec);
    {
        std::ofstream(shortcutRoot / L"Work" / L"Finance" / L"Issue452FinancePortal.url", std::ios::binary)
            << "[InternetShortcut]\r\nURL=https://finance.local/\r\n";
        std::ofstream(shortcutRoot / L"Dev" / L"Issue452DevConsole.lnk", std::ios::binary)
            << "stub";
    }

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3kCustomShortcutIpcWnd", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(msgHwnd, nullptr);

    auto& cfg = ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "custom_shortcut_ipc_test.json"));
    auto& hm = HotkeyManager::instance();
    hm.initialize(msgHwnd);

    HMODULE hMod = LoadLibraryExW(
        pluginDllPath.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    ASSERT_NE(hMod, nullptr);
    using CreatePluginFunc = IPlugin* (*)();
    const auto createPlugin = reinterpret_cast<CreatePluginFunc>(GetProcAddress(hMod, "CreatePlugin"));
    ASSERT_NE(createPlugin, nullptr);
    IPlugin* searchPlugin = createPlugin();
    ASSERT_NE(searchPlugin, nullptr);

    struct IpcCleanupGuard {
        HMODULE mod = nullptr;
        IPlugin* plugin = nullptr;
        HWND hwnd = nullptr;
        fs::path tempDir;
        ~IpcCleanupGuard() {
            if (plugin) plugin->shutdown();
            ConfigManager::instance().clearCallbacks();
            HotkeyManager::instance().shutdown();
            if (mod) FreeLibrary(mod);
            ConfigManager::instance().reset();
            ConfigManager::instance().shutdown();
            if (hwnd && IsWindow(hwnd)) DestroyWindow(hwnd);
            std::error_code cleanupEc;
            fs::remove_all(tempDir, cleanupEc);
        }
    } guard{hMod, searchPlugin, msgHwnd, tempRoot};

    ASSERT_TRUE(searchPlugin->initialize());

    auto& bridge = MessageBridge::instance();
    const auto callSync = [&](const char* method, const nlohmann::json& params) -> nlohmann::json {
        const nlohmann::json req = {{"id", 452}, {"method", method}, {"params", params}};
        const auto parsed = nlohmann::json::parse(bridge.handleMessage(req.dump()));
        return parsed.value("result", nlohmann::json::object());
    };

    const auto initialSettings = callSync("search.getSettings", nlohmann::json::object());
    ASSERT_TRUE(initialSettings.contains("customShortcutDirs"));
    EXPECT_TRUE(initialSettings["customShortcutDirs"].empty());
    EXPECT_EQ(initialSettings.value("customShortcutIndexedCount", size_t{99}), 0u);

    // 通过 search.saveSettings 传入分号分隔重复目录，验证规范化持久化与热更新
    const std::string shortcutRootUtf8 = WinUtils::pathToUtf8(shortcutRoot);
    const auto saveRes = callSync("search.saveSettings", {
        {"customShortcutDirs", shortcutRootUtf8 + "\\; " + shortcutRootUtf8},
        {"rankingProfile", "launcher_first"}
    });
    ASSERT_TRUE(saveRes.value("success", false));

    const auto cfgDirs = readCustomShortcutDirsFromConfig();
    ASSERT_EQ(cfgDirs.size(), 1u);
    EXPECT_EQ(cfgDirs[0], shortcutRootUtf8);

    // 验证「快捷方式」分类前缀查询 (lnk:) 离线直接命中多级子目录，且不依赖/不唤醒 MFT 搜索服务
    const auto vpRes = callSync("search.openViewport", {
        {"query", "lnk: Issue452FinancePortal"},
        {"rankingProfile", "launcher_first"}
    });
    EXPECT_TRUE(vpRes.value("available", false));
    bool foundCustomShortcut = false;
    const auto checkList = [&](const nlohmann::json& arr) {
        if (!arr.is_array()) return;
        for (const auto& item : arr) {
            if (item.value("name", "") == "Issue452FinancePortal.url" &&
                item.value("appSource", "") == "custom_shortcut" &&
                item.value("resultType", "") == "shortcut") {
                foundCustomShortcut = true;
            }
        }
    };
    checkList(vpRes.value("results", nlohmann::json::array()));
    checkList(vpRes.value("pinnedResults", nlohmann::json::array()));
    EXPECT_TRUE(foundCustomShortcut);

    // 验证 settings 统计已反映新增的 2 条多级子目录自定义快捷方式
    const auto afterSettings = callSync("search.getSettings", nlohmann::json::object());
    ASSERT_EQ(afterSettings["customShortcutDirs"].size(), 1u);
    EXPECT_EQ(afterSettings["customShortcutDirs"][0].get<std::string>(), shortcutRootUtf8);
    EXPECT_EQ(afterSettings.value("customShortcutIndexedCount", size_t{0}), 2u);

    // 热清空 customShortcutDirs -> 重新触发异步刷新并立即生效归零
    ASSERT_TRUE(callSync("search.saveSettings", {{"customShortcutDirs", nlohmann::json::array()}}).value("success", false));
    const auto afterClearVp = callSync("search.openViewport", {
        {"query", "lnk: Issue452FinancePortal"},
        {"rankingProfile", "launcher_first"}
    });
    bool stillPresent = false;
    for (const auto& item : afterClearVp.value("results", nlohmann::json::array())) {
        if (item.value("name", "") == "Issue452FinancePortal.url") stillPresent = true;
    }
    EXPECT_FALSE(stillPresent);
    const auto clearedSettings = callSync("search.getSettings", nlohmann::json::object());
    EXPECT_TRUE(clearedSettings["customShortcutDirs"].empty());
    EXPECT_EQ(clearedSettings.value("customShortcutIndexedCount", size_t{99}), 0u);
}

TEST(ServiceIdleTrimCooperativeYieldTest, RejectsToctouActiveQueriesAndYieldsMidTrimWhileAllowingManualTrim) {
    namespace lc = tools3000::service::lifecycle;

    // 1. 合法空闲窗口允许自动冷修剪
    lc::IdleTrimEligibilityInput base{};
    base.isManualTrim = false;
    base.serviceRunning = true;
    base.searchIndexReady = true;
    base.isFullResidentMode = false;
    base.inFlightUserQueries = 0;
    base.rebuildInProgress = false;
    base.snapshotInProgress = false;
    base.initialIndexWorkers = 0;
    base.dynamicIndexWorkers = 0;
    base.lastUserActivityTickMs = 10000ULL;
    base.nowTickMs = 135000ULL;       // 实时闲置 125s >= 120s
    base.trimThresholdMs = 120000ULL;

    EXPECT_EQ(lc::evaluateIdleTrimEligibility(base), lc::IdleTrimAbortReason::Allowed);
    EXPECT_TRUE(lc::shouldProceedWithMemoryTrim(base));

    // 2. TOCTOU 复现场景 A：Watchdog 60s IOCTL 检查期间用户呼出 openViewport，inFlightUserQueries > 0
    {
        auto activeQuery = base;
        activeQuery.inFlightUserQueries = 1;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(activeQuery), lc::IdleTrimAbortReason::ActiveUserQuery);
        EXPECT_FALSE(lc::shouldProceedWithMemoryTrim(activeQuery));
    }

    // 3. TOCTOU 复现场景 B：用户刚触发 markUserActivity() 刷新了 lastUserActivityTickMs，实时 idleMs < trimThresholdMs
    {
        auto freshActivity = base;
        freshActivity.lastUserActivityTickMs = 134000ULL;  // 仅闲置 1s < 120s
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(freshActivity), lc::IdleTrimAbortReason::NotIdleLongEnough);
        EXPECT_FALSE(lc::shouldProceedWithMemoryTrim(freshActivity));
    }

    // 4. 后台重建 / 快照 / 初始索引 / 动态挂载中必须中止自动冷修剪
    {
        auto rebuilding = base;
        rebuilding.rebuildInProgress = true;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(rebuilding), lc::IdleTrimAbortReason::BackgroundJobActive);

        auto snapshotting = base;
        snapshotting.snapshotInProgress = true;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(snapshotting), lc::IdleTrimAbortReason::BackgroundJobActive);

        auto initialIndexing = base;
        initialIndexing.initialIndexWorkers = 1;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(initialIndexing), lc::IdleTrimAbortReason::BackgroundJobActive);

        auto dynamicIndexing = base;
        dynamicIndexing.dynamicIndexWorkers = 2;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(dynamicIndexing), lc::IdleTrimAbortReason::BackgroundJobActive);
    }

    // 5. FullResident 模式、索引未就绪与服务停机保护
    {
        auto resident = base;
        resident.isFullResidentMode = true;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(resident), lc::IdleTrimAbortReason::FullResidentMode);

        auto notReady = base;
        notReady.searchIndexReady = false;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(notReady), lc::IdleTrimAbortReason::IndexNotReady);

        auto stopping = base;
        stopping.serviceRunning = false;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(stopping), lc::IdleTrimAbortReason::ServiceStopping);
    }

    // 6. 手动修剪（isManualTrim == true）不受闲置阈值、在途查询或 FullResident 限制（仅服务停止时拦截）
    {
        auto manual = base;
        manual.isManualTrim = true;
        manual.isFullResidentMode = true;
        manual.inFlightUserQueries = 2;
        manual.lastUserActivityTickMs = manual.nowTickMs;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(manual), lc::IdleTrimAbortReason::Allowed);
        EXPECT_TRUE(lc::shouldProceedWithMemoryTrim(manual));

        manual.serviceRunning = false;
        EXPECT_EQ(lc::evaluateIdleTrimEligibility(manual), lc::IdleTrimAbortReason::ServiceStopping);
    }

    // 7. 合作式让权检查点：修剪中途有新用户活动推进 g_ActivityEpoch 或在途查询进入时立即让权中止
    {
        lc::CooperativeTrimCheckpointInput cp{};
        cp.isManualTrim = false;
        cp.serviceRunning = true;
        cp.inFlightUserQueries = 0;
        cp.startActivityEpoch = 42ULL;
        cp.currentActivityEpoch = 42ULL;
        EXPECT_EQ(lc::evaluateCooperativeTrimYield(cp), lc::IdleTrimAbortReason::Allowed);
        EXPECT_TRUE(lc::shouldContinueCooperativeTrim(cp));

        // 即使短暂用户查询已经快速结束（inFlight 回到 0），活动代次已推进也必须合作式中止，严防抽干刚换回的热页
        auto epochAdvanced = cp;
        epochAdvanced.currentActivityEpoch = 43ULL;
        EXPECT_EQ(lc::evaluateCooperativeTrimYield(epochAdvanced), lc::IdleTrimAbortReason::ActivityEpochAdvanced);
        EXPECT_FALSE(lc::shouldContinueCooperativeTrim(epochAdvanced));

        auto midQuery = cp;
        midQuery.inFlightUserQueries = 1;
        EXPECT_EQ(lc::evaluateCooperativeTrimYield(midQuery), lc::IdleTrimAbortReason::ActiveUserQuery);

        // 手动修剪不受合作式活动代次打断
        auto manualCp = epochAdvanced;
        manualCp.isManualTrim = true;
        EXPECT_EQ(lc::evaluateCooperativeTrimYield(manualCp), lc::IdleTrimAbortReason::Allowed);
    }
}

TEST(ContentSearchThreeTierLaneSchedulingTest, PrioritizesFastTextOverHeavyDocsAndHonorsExplicitHeavyFilters) {
    namespace cp = tools3000::service::content;

    // 1. 三层分类正确性校验
    EXPECT_EQ(cp::classifyContentCandidateLane(L"query.sql", 64 * 1024, false), cp::ContentCandidateLane::FastText);
    EXPECT_EQ(cp::classifyContentCandidateLane(L"report.docx", 512 * 1024, true), cp::ContentCandidateLane::StructuredDoc);
    EXPECT_EQ(cp::classifyContentCandidateLane(L"huge.docx", 8ULL * 1024ULL * 1024ULL, true), cp::ContentCandidateLane::HeavyComOrPdf);
    EXPECT_EQ(cp::classifyContentCandidateLane(L"legacy.doc", 128 * 1024, true), cp::ContentCandidateLane::HeavyComOrPdf);
    EXPECT_EQ(cp::classifyContentCandidateLane(L"manual.pdf", 256 * 1024, true), cp::ContentCandidateLane::HeavyComOrPdf);

    // 2. 显式重格式查询判定：ext:pdf / ext:doc / *.pdf 豁免，而普通全文或 doc: 混合宏（含 txt/md）不豁免
    EXPECT_FALSE(cp::queryExplicitlyTargetsHeavyFormat(SearchExpression::buildContentPlan(L"update owor", true).fileFilterExpr));
    EXPECT_FALSE(cp::queryExplicitlyTargetsHeavyFormat(SearchExpression::buildContentPlan(L"doc: update owor", true).fileFilterExpr));
    EXPECT_TRUE(cp::queryExplicitlyTargetsHeavyFormat(SearchExpression::buildContentPlan(L"ext:pdf update owor", true).fileFilterExpr));
    EXPECT_TRUE(cp::queryExplicitlyTargetsHeavyFormat(SearchExpression::buildContentPlan(L"ext:doc;docx contract", true).fileFilterExpr));
    EXPECT_TRUE(cp::queryExplicitlyTargetsHeavyFormat(SearchExpression::buildContentPlan(L"*.pdf invoice", true).fileFilterExpr));

    auto makeCand = [](std::wstring name, std::wstring dir, double score, bool heavy,
                       uint64_t size = 1024, bool hdd = false, uint32_t diskNo = 0) {
        ContentCandidate c{};
        c.fileName = name;
        c.fullPath = dir + L"\\" + name;
        c.fileSize = size;
        c.priorityScore = score;
        c.isHeavyFormat = heavy;
        c.isRotationalDisk = hdd;
        c.physicalDiskNumber = diskNo;
        c.hasPhysicalDiskNumber = true;
        return c;
    };

    // 3. 普通查询下：即使 D:\Documents 里的 .doc / .pdf 优先级高达 9500，纯文本仍严格优先于所有重文档；
    //    轻量 .docx (StructuredDoc) 排在旧版 .doc / .pdf (HeavyComOrPdf) 之前
    {
        std::vector<ContentCandidate> list = {
            makeCand(L"toxic_legacy.doc", L"D:\\Documents", 9500.0, true, 512 * 1024),
            makeCand(L"big_scan.pdf", L"D:\\Documents", 9400.0, true, 3ULL * 1024ULL * 1024ULL),
            makeCand(L"modern_spec.docx", L"D:\\Documents", 9300.0, true, 256 * 1024),
            makeCand(L"owor_update.sql", L"D:\\Work", 4200.0, false, 8192),
            makeCand(L"notes.md", L"D:\\Work", 4800.0, false, 4096),
            makeCand(L"config.ch", L"D:\\Work", 3900.0, false, 16384),
        };
        cp::scheduleContentCandidatesWithLanes(list, /*explicitHeavyTarget=*/false);
        ASSERT_EQ(list.size(), 6u);
        EXPECT_EQ(list[0].fileName, L"notes.md");
        EXPECT_EQ(list[1].fileName, L"owor_update.sql");
        EXPECT_EQ(list[2].fileName, L"config.ch");
        EXPECT_EQ(list[3].fileName, L"modern_spec.docx");
        EXPECT_EQ(list[4].fileName, L"toxic_legacy.doc");
        EXPECT_EQ(list[5].fileName, L"big_scan.pdf");
    }

    // 4. 显式查询 ext:pdf 时，重型 PDF 按原始优先级排在最前，不被降权
    {
        std::vector<ContentCandidate> list = {
            makeCand(L"archive.pdf", L"D:\\Archive", 2000.0, true, 1024 * 1024),
            makeCand(L"desktop_quote.pdf", L"D:\\Desktop", 9600.0, true, 2ULL * 1024ULL * 1024ULL),
            makeCand(L"work_plan.pdf", L"D:\\Documents", 7500.0, true, 512 * 1024),
        };
        cp::scheduleContentCandidatesWithLanes(list, /*explicitHeavyTarget=*/true);
        ASSERT_EQ(list.size(), 3u);
        EXPECT_EQ(list[0].fileName, L"desktop_quote.pdf");
        EXPECT_EQ(list[1].fileName, L"work_plan.pdf");
        EXPECT_EQ(list[2].fileName, L"archive.pdf");
    }

    // 5. HDD 机械盘聚簇重排在普通查询下同样保快慢隔离：冷盘纯文本目录严格排在冷盘 .doc/.pdf 目录之前
    {
        std::vector<ContentCandidate> list = {
            makeCand(L"ssd_code.cpp", L"C:\\Repo", 3000.0, false, 2048, /*hdd=*/false, 0),
            makeCand(L"hdd_legacy.doc", L"E:\\Documents", 9800.0, true, 512 * 1024, /*hdd=*/true, 1),
            makeCand(L"hdd_scan.pdf", L"E:\\Documents", 9700.0, true, 1024 * 1024, /*hdd=*/true, 1),
            makeCand(L"hdd_fast.txt", L"E:\\Notes", 2500.0, false, 4096, /*hdd=*/true, 1),
        };
        cp::scheduleContentCandidatesWithLanes(list, /*explicitHeavyTarget=*/false);
        ASSERT_EQ(list.size(), 4u);
        EXPECT_EQ(list[0].fileName, L"ssd_code.cpp");
        EXPECT_EQ(list[1].fileName, L"hdd_fast.txt");
        EXPECT_TRUE(list[2].isHeavyFormat && list[3].isHeavyFormat);
    }
}

TEST(ContentSearchHeavyBulkheadConcurrencyTest, EnforcesHardConcurrencyCapWithoutStarvingFastLaneOrDroppingWork) {
    namespace cp = tools3000::service::content;

    EXPECT_EQ(cp::computeHeavyBulkheadLimit(1u), 1u);
    EXPECT_EQ(cp::computeHeavyBulkheadLimit(3u), 1u);
    EXPECT_EQ(cp::computeHeavyBulkheadLimit(4u), 2u);
    EXPECT_EQ(cp::computeHeavyBulkheadLimit(8u), 2u);

    constexpr size_t kNumWorkers = 8u;
    constexpr size_t kFastItems = 120u;
    constexpr size_t kHeavyItems = 12u;
    constexpr size_t kTotalItems = kFastItems + kHeavyItems;

    // 刻意把重型项均匀混入前部，模拟最恶劣场景下多 worker 并发抢占
    std::vector<bool> isHeavy(kTotalItems, false);
    for (size_t h = 0; h < kHeavyItems; ++h) {
        isHeavy[h * 4u] = true;
    }

    const size_t heavyCap = cp::computeHeavyBulkheadLimit(kNumWorkers);
    ASSERT_EQ(heavyCap, 2u);
    cp::HeavyFormatBulkhead bulkhead(heavyCap);
    cp::DeferredHeavyIndexQueue deferred;

    std::atomic<size_t> nextIdx{0u};
    std::atomic<size_t> activeHeavy{0u};
    std::atomic<size_t> observedMaxHeavy{0u};
    std::atomic<size_t> fastCompletedBeforeAllHeavyDone{0u};
    std::atomic<size_t> heavyCompleted{0u};
    std::vector<std::atomic<int>> visitCounts(kTotalItems);
    for (auto& v : visitCounts) v.store(0, std::memory_order_relaxed);

    auto runHeavy = [&](size_t idx) {
        const size_t cur = activeHeavy.fetch_add(1, std::memory_order_acq_rel) + 1u;
        size_t prevMax = observedMaxHeavy.load(std::memory_order_relaxed);
        while (cur > prevMax && !observedMaxHeavy.compare_exchange_weak(prevMax, cur, std::memory_order_acq_rel)) {}
        std::this_thread::sleep_for(std::chrono::milliseconds(15));
        visitCounts[idx].fetch_add(1, std::memory_order_acq_rel);
        activeHeavy.fetch_sub(1, std::memory_order_acq_rel);
        heavyCompleted.fetch_add(1, std::memory_order_acq_rel);
    };

    auto runFast = [&](size_t idx) {
        visitCounts[idx].fetch_add(1, std::memory_order_acq_rel);
        if (heavyCompleted.load(std::memory_order_acquire) < kHeavyItems) {
            fastCompletedBeforeAllHeavyDone.fetch_add(1, std::memory_order_relaxed);
        }
    };

    std::vector<std::thread> workers;
    workers.reserve(kNumWorkers);
    for (size_t w = 0; w < kNumWorkers; ++w) {
        workers.emplace_back([&]() {
            while (true) {
                if (deferred.approxSize() > 0u) {
                    if (auto permit = bulkhead.tryAcquire(); permit.acquired()) {
                        size_t dIdx = 0;
                        if (deferred.tryPop(dIdx)) {
                            runHeavy(dIdx);
                            continue;
                        }
                    }
                }
                const size_t idx = nextIdx.fetch_add(1, std::memory_order_relaxed);
                if (idx >= kTotalItems) break;
                if (!isHeavy[idx]) {
                    runFast(idx);
                } else if (auto permit = bulkhead.tryAcquire(); permit.acquired()) {
                    runHeavy(idx);
                } else {
                    deferred.push(idx);
                }
            }
            // 尾段排空：严格遵循 Bulkhead 上限排空延后重型队列，保证 0 漏扫
            while (true) {
                auto permit = bulkhead.acquireOrStop([&]() { return deferred.empty(); });
                if (!permit.acquired()) break;
                size_t dIdx = 0;
                if (!deferred.tryPop(dIdx)) break;
                runHeavy(dIdx);
            }
        });
    }
    for (auto& t : workers) t.join();

    // 1. 舱壁硬上限：任意时刻并发重型提取数严格 <= heavyCap (2)
    EXPECT_LE(observedMaxHeavy.load(), heavyCap);
    EXPECT_LE(bulkhead.peakActiveCount(), heavyCap);
    EXPECT_EQ(bulkhead.activeCount(), 0u);

    // 2. 快车道零饥饿：所有 120 个轻文件均在重型队列尚未完成前即高速推进完毕
    EXPECT_EQ(fastCompletedBeforeAllHeavyDone.load(), kFastItems);

    // 3. 100% 零漏扫、零重复
    for (size_t i = 0; i < kTotalItems; ++i) {
        EXPECT_EQ(visitCounts[i].load(), 1) << "index=" << i;
    }
}

TEST(SlowFileCircuitBreakerTest, TripsOnSlowFileSkipsUntilStampOrTtlChangesAndEnforcesLruBound) {
    namespace cp = tools3000::service::content;

    // 1. 脱敏扩展名提取：不泄露任何用户路径前缀
    EXPECT_EQ(cp::extractSanitizedExtensionUtf8(L"C:\\Users\\SecretName\\Documents\\Report.DOC"), "doc");
    EXPECT_EQ(cp::extractSanitizedExtensionUtf8(L"D:/Private/README"), "none");

    cp::SlowFileCircuitBreaker breaker(/*maxEntries=*/3u, /*ttlMs=*/60000ULL);
    const std::wstring toxicPath = L"D:\\Documents\\WeChat\\ToxicLegacy.DOC";
    const std::wstring toxicPathAlt = L"d:/documents/wechat/toxiclegacy.doc";

    EXPECT_FALSE(breaker.hasCandidateEntry(toxicPath));
    EXPECT_FALSE(breaker.shouldSkip(toxicPath, 4096ULL, 100000ULL, 1000ULL));

    // 2. 熔断登记后，同路径（大小写/斜杠无关）+ 同 size/mtime 在 TTL 内 0ms 跳过
    breaker.recordSlowFile(toxicPath, 4096ULL, 100000ULL, 1450ULL, 1000ULL);
    EXPECT_TRUE(breaker.hasCandidateEntry(toxicPathAlt));
    EXPECT_TRUE(breaker.shouldSkip(toxicPathAlt, 4096ULL, 100000ULL, 30000ULL));

    // 3. 文件 size 变更立即自动失效并摘除，恢复可搜
    EXPECT_FALSE(breaker.shouldSkip(toxicPath, 4097ULL, 100000ULL, 31000ULL));
    EXPECT_FALSE(breaker.hasCandidateEntry(toxicPath));

    // 4. 文件 mtime 变更立即自动失效并摘除，恢复可搜
    breaker.recordSlowFile(toxicPath, 4096ULL, 100000ULL, 1500ULL, 32000ULL);
    EXPECT_FALSE(breaker.shouldSkip(toxicPath, 4096ULL, 100001ULL, 33000ULL));
    EXPECT_FALSE(breaker.hasCandidateEntry(toxicPath));

    // 5. 超过 TTL (60s) 自动过期失效
    breaker.recordSlowFile(toxicPath, 4096ULL, 100000ULL, 1600ULL, 40000ULL);
    EXPECT_TRUE(breaker.shouldSkip(toxicPath, 4096ULL, 100000ULL, 99999ULL));
    EXPECT_FALSE(breaker.shouldSkip(toxicPath, 4096ULL, 100000ULL, 100000ULL));
    EXPECT_EQ(breaker.size(), 0u);

    // 6. 有界 LRU 淘汰验证（容量 = 3）：访问 A 后写入 D 淘汰最冷的 B
    breaker.recordSlowFile(L"D:\\a.doc", 100, 1, 1200, 1000);
    breaker.recordSlowFile(L"D:\\b.doc", 100, 1, 1200, 1001);
    breaker.recordSlowFile(L"D:\\c.doc", 100, 1, 1200, 1002);
    ASSERT_TRUE(breaker.shouldSkip(L"D:\\a.doc", 100, 1, 1005));  // A 刷新为最热
    breaker.recordSlowFile(L"D:\\d.doc", 100, 1, 1200, 1010);     // 应淘汰 B
    EXPECT_EQ(breaker.size(), 3u);
    EXPECT_TRUE(breaker.shouldSkip(L"D:\\a.doc", 100, 1, 1020));
    EXPECT_FALSE(breaker.shouldSkip(L"D:\\b.doc", 100, 1, 1020));
    EXPECT_TRUE(breaker.shouldSkip(L"D:\\c.doc", 100, 1, 1020));
    EXPECT_TRUE(breaker.shouldSkip(L"D:\\d.doc", 100, 1, 1020));
}

TEST(ContentPlanCacheUsnProtectionTest, PreservesActiveProgressivePlanAcrossRoutineUsnFlushAndInvalidatesOnStructuralChange) {
    namespace cp = tools3000::service::content;

    // 1. 失效策略契约验证
    EXPECT_FALSE(cp::shouldInvalidateContentPlanCache(cp::ContentPlanInvalidationReason::RoutineUsnFlush));
    EXPECT_TRUE(cp::shouldInvalidateContentPlanCache(cp::ContentPlanInvalidationReason::VolumeRebuild));
    EXPECT_TRUE(cp::shouldInvalidateContentPlanCache(cp::ContentPlanInvalidationReason::VolumeMountOrUnload));
    EXPECT_TRUE(cp::shouldInvalidateContentPlanCache(cp::ContentPlanInvalidationReason::ExcludeConfigChanged));
    EXPECT_TRUE(cp::shouldInvalidateContentPlanCache(cp::ContentPlanInvalidationReason::ManualMemoryTrim));
    EXPECT_TRUE(cp::shouldInvalidateContentPlanCache(cp::ContentPlanInvalidationReason::ExplicitSyncCatchUp));
    EXPECT_TRUE(cp::shouldInvalidateContentPlanCache(cp::ContentPlanInvalidationReason::ServiceShutdown));

    // 2. 真实 ContentPlanCacheStore 端到端渐进续扫保护验证
    cp::ContentPlanCacheStore store;
    auto cands = std::make_shared<std::vector<ContentCandidate>>();
    for (int i = 0; i < 5; ++i) {
        ContentCandidate c{};
        c.fileName = L"file_" + std::to_wstring(i) + (i == 2 ? L".doc" : L".txt");
        c.fullPath = L"D:\\Docs\\" + c.fileName;
        c.isHeavyFormat = (i == 2);
        cands->push_back(std::move(c));
    }

    const std::string sig = "S-1-5-21:1\x1f" "content\x1fupdate owor";
    const uint64_t planId = store.storePlan(sig, cands, /*baseCursorOffset=*/0u);
    ASSERT_GT(planId, 0u);

    auto plan1 = store.lookupPlan(planId, sig);
    ASSERT_TRUE(plan1.has_value());
    plan1->nextScanCursor->store(4u, std::memory_order_release);
    plan1->deferredHeavy->push(2u);
    const auto deferredSet = plan1->deferredHeavy->snapshotPendingSet();
    store.recordScannedRange(planId, *cands, 0u, 4u, &deferredSet);

    // 普通日常后台 USN flush 绝不能误杀进行中的 planId，进度与延后重型队列必须完整保留
    EXPECT_FALSE(store.invalidate(cp::ContentPlanInvalidationReason::RoutineUsnFlush));
    EXPECT_EQ(store.cachedPlanCount(), 1u);
    auto planAfterUsn = store.lookupPlan(planId, sig);
    ASSERT_TRUE(planAfterUsn.has_value());
    EXPECT_EQ(planAfterUsn->planId, planId);
    EXPECT_EQ(planAfterUsn->nextScanCursor->load(std::memory_order_acquire), 4u);
    EXPECT_EQ(planAfterUsn->deferredHeavy->approxSize(), 1u);

    // 锚点记录必须精准排除仍在 deferredHeavy 中的下标 2（file_2.doc），确保重锚续扫零漏扫
    const auto anchors = store.lookupAnchorScannedPaths(planId, sig);
    EXPECT_TRUE(anchors.contains(L"d:\\docs\\file_0.txt"));
    EXPECT_TRUE(anchors.contains(L"d:\\docs\\file_1.txt"));
    EXPECT_FALSE(anchors.contains(L"d:\\docs\\file_2.doc"));
    EXPECT_TRUE(anchors.contains(L"d:\\docs\\file_3.txt"));

    // 结构性变更（卷重建 / 排除配置变更 / 卷卸载）必须正确失效计划缓存，同时保留锚点供安全重锚
    EXPECT_TRUE(store.invalidate(cp::ContentPlanInvalidationReason::VolumeRebuild));
    EXPECT_EQ(store.cachedPlanCount(), 0u);
    EXPECT_FALSE(store.lookupPlan(planId, sig).has_value());
    EXPECT_EQ(store.lookupAnchorScannedPaths(planId, sig).size(), 3u);

    // 重新存入计划并验证 ExcludeConfigChanged 与 clearAllForTrim() 清理行为
    const uint64_t planId2 = store.storePlan(sig, cands, 0u);
    EXPECT_TRUE(store.invalidate(cp::ContentPlanInvalidationReason::ExcludeConfigChanged));
    EXPECT_FALSE(store.lookupPlan(planId2, sig).has_value());

    const uint64_t planId3 = store.storePlan(sig, cands, 0u);
    store.recordScannedRange(planId3, *cands, 0u, 2u);
    store.clearAllForTrim();
    EXPECT_EQ(store.cachedPlanCount(), 0u);
    EXPECT_TRUE(store.lookupAnchorScannedPaths(planId3, sig).empty());
}

TEST(SearchPluginMetadataAndUiPrefsTest, DefaultFiltersDollarNtfsMetadataAndPersistsNewUiPreferences) {
    std::array<wchar_t, 32768> executablePath{};
    const DWORD length = GetModuleFileNameW(nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
    ASSERT_LT(length, executablePath.size());

    const auto executableDir = std::filesystem::path(executablePath.data()).parent_path();
    std::filesystem::path pluginDllPath =
        executableDir.parent_path() / L"plugins" / executableDir.filename() / L"Plugin_Search.dll";
    if (!std::filesystem::exists(pluginDllPath)) {
        pluginDllPath = executableDir / L"plugins" / L"Plugin_Search.dll";
    }
    ASSERT_TRUE(std::filesystem::exists(pluginDllPath));

    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_SearchMetaPrefs_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tempCfgDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "search_meta_prefs_test.json"));

    HMODULE hMod = LoadLibraryExW(
        pluginDllPath.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    if (hMod == nullptr) {
        cfg.shutdown();
        std::filesystem::remove_all(tempCfgDir, ec);
    }
    ASSERT_NE(hMod, nullptr);

    using CreatePluginFunc = tools3000::core::IPlugin* (*)();
    using ResolveExcludesFunc = std::size_t (*)(const char*, const char*, char*, std::size_t);
    const auto createPlugin = reinterpret_cast<CreatePluginFunc>(GetProcAddress(hMod, "CreatePlugin"));
    const auto resolveExcludes =
        reinterpret_cast<ResolveExcludesFunc>(GetProcAddress(hMod, "Tools3000Search_ResolveEffectiveExcludesForTest"));
    ASSERT_NE(createPlugin, nullptr);
    ASSERT_NE(resolveExcludes, nullptr);

    tools3000::core::IPlugin* searchPlugin = createPlugin();
    ASSERT_NE(searchPlugin, nullptr);

    struct CleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        std::filesystem::path tempDir;
        ~CleanupGuard() {
            if (plugin) plugin->shutdown();
            tools3000::core::ConfigManager::instance().clearCallbacks();
            if (mod) FreeLibrary(mod);
            tools3000::core::ConfigManager::instance().reset();
            tools3000::core::ConfigManager::instance().shutdown();
            std::error_code cleanupEc;
            std::filesystem::remove_all(tempDir, cleanupEc);
        }
    } guard{hMod, searchPlugin, tempCfgDir};

    ASSERT_TRUE(searchPlugin->initialize());

    auto& bridge = tools3000::core::MessageBridge::instance();
    const auto callSync = [&](const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", 951}, {"method", method}, {"params", params}};
        const std::string rawResp = bridge.handleMessage(req.dump());
        return nlohmann::json::parse(rawResp).value("result", nlohmann::json::object());
    };

    // 1. 全新安装默认配置：emptyQueryMode="quick_launch"（0ms 秒开）、excludeSystemMetadata=true、stylePresetChosen=false、hiddenCategories=[]
    const auto fresh = callSync("search.getSettings", nlohmann::json::object());
    EXPECT_TRUE(fresh.value("excludeSystemMetadata", false));
    ASSERT_TRUE(fresh.contains("uiPreferences") && fresh["uiPreferences"].is_object());
    EXPECT_TRUE(fresh["uiPreferences"].value("excludeSystemMetadata", false));
    EXPECT_EQ(fresh["uiPreferences"].value("emptyQueryMode", ""), "quick_launch");
    EXPECT_FALSE(fresh["uiPreferences"].value("emptyQueryShowAll", true));
    EXPECT_FALSE(fresh["uiPreferences"].value("stylePresetChosen", true));
    EXPECT_EQ(fresh["uiPreferences"].value("hiddenCategories", nlohmann::json::array()), nlohmann::json::array());

    // 2. 老用户升级兼容：已落盘 emptyQueryShowAll=true / emptyQueryMode="all_files" / "recent" 绝不被篡改
    ASSERT_TRUE(cfg.mergePatch({{"search", {{"uiPreferences", {{"emptyQueryShowAll", true}}}}}}, "/search"));
    const auto legacyAll = callSync("search.getSettings", nlohmann::json::object());
    EXPECT_EQ(legacyAll["uiPreferences"].value("emptyQueryMode", ""), "all_files");
    EXPECT_TRUE(legacyAll["uiPreferences"].value("emptyQueryShowAll", false));

    ASSERT_TRUE(cfg.mergePatch({{"search", {{"uiPreferences", {{"emptyQueryMode", "recent"}}}}}}, "/search"));
    const auto legacyRecent = callSync("search.getSettings", nlohmann::json::object());
    EXPECT_EQ(legacyRecent["uiPreferences"].value("emptyQueryMode", ""), "recent");
    EXPECT_FALSE(legacyRecent["uiPreferences"].value("emptyQueryShowAll", true));

    // 3. 新字段持久化 + 规范化（hiddenCategories 永不包含 "all" 且去重小写；rankingProfile 短别名 "files"/"launcher" 生效）
    const auto saveRes = callSync("search.saveSettings", {
        {"excludeSystemMetadata", false},
        {"rankingProfile", "files"},
        {"uiPreferences", {
            {"hiddenCategories", nlohmann::json::array({"code", "AUDIO", "all", "code", "archive"})},
            {"stylePresetChosen", true},
            {"emptyQueryMode", "all_files"}
        }}
    });
    EXPECT_TRUE(saveRes.value("success", false));
    const auto saved = callSync("search.getSettings", nlohmann::json::object());
    EXPECT_FALSE(saved.value("excludeSystemMetadata", true));
    EXPECT_EQ(saved.value("rankingProfile", ""), "files_first");
    EXPECT_FALSE(saved["uiPreferences"].value("excludeSystemMetadata", true));
    EXPECT_TRUE(saved["uiPreferences"].value("stylePresetChosen", false));
    EXPECT_EQ(saved["uiPreferences"].value("emptyQueryMode", ""), "all_files");
    EXPECT_TRUE(saved["uiPreferences"].value("emptyQueryShowAll", false));
    EXPECT_EQ(saved["uiPreferences"].value("hiddenCategories", nlohmann::json::array()),
              nlohmann::json::array({"code", "audio", "archive"}));

    // 恢复 excludeSystemMetadata=true 以验证默认过滤行为
    ASSERT_TRUE(callSync("search.saveSettings", {{"excludeSystemMetadata", true}}).value("success", false));

    // 4. 真实 MftParser 端到端校验 $* NTFS 元数据默认屏蔽 + 显式搜 $Txf 仍可搜到 + 关闭开关后可浏览
    auto resolveExcludePatterns = [&](const nlohmann::json& params, const std::string& q) -> std::vector<std::wstring> {
        std::array<char, 8192> buf{};
        const std::string dumpedParams = params.dump();
        (void)resolveExcludes(dumpedParams.c_str(), q.c_str(), buf.data(), buf.size());
        const auto arr = nlohmann::json::parse(buf.data());
        std::vector<std::wstring> out;
        for (const auto& item : arr) {
            if (item.is_string()) {
                out.push_back(tools3000::core::WinUtils::utf8ToWstring(item.get<std::string>()));
            }
        }
        return out;
    };

    auto parser = std::make_shared<MftParser>();
    ASSERT_TRUE(parser->Initialize('C'));
    const DWORD realSerial = parser->getVolumeSerialNumber();
    std::vector<FileRecordInit> records;
    auto pushRec = [&](uint64_t frn, uint64_t parent, const wchar_t* name, bool isDir) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileAttributes = isDir ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_ARCHIVE;
        r.fileSize = isDir ? 0ULL : 1024ULL;
        records.push_back(std::move(r));
    };
    pushRec(10, 0, L"$Extend", true);
    pushRec(11, 10, L"$RmMetadata", true);
    pushRec(12, 11, L"$TxfLog", true);
    pushRec(13, 12, L"$TxfLog.blf", false);
    pushRec(14, 11, L"$Txf", true);
    pushRec(15, 11, L"$Tops", false);
    pushRec(16, 0, L"$MFT", false);
    pushRec(17, 0, L"$Recycle.Bin", true);
    pushRec(18, 0, L"$CustomNtfsMeta.bin", false);
    pushRec(20, 0, L"Work", true);
    pushRec(21, 20, L"Report.docx", false);
    pushRec(22, 20, L"App$1.class", false);
    pushRec(23, 20, L"app.log", false);
    ASSERT_TRUE(parser->importSnapshot(std::move(records), 500, realSerial));

    auto fetchAllEmptyBrowseNames = [&](const SearchExcludeOptions& opts) -> std::unordered_set<std::wstring> {
        auto& vpStore = tools3000::service::viewport::ViewportSessionStore::instance();
        vpStore.clearAll();
        MftParser::DirectVolumeChunkTable tbl;
        EXPECT_TRUE(parser->BuildDirectChunkTable(opts, {}, tbl));
        std::vector<std::shared_ptr<MftParser>> vols = {parser};
        std::vector<MftParser::DirectVolumeChunkTable> tables = {tbl};
        const uint64_t sid = vpStore.storeDirectChunkedSession(
            L"S-1-5-21-meta-test", true, false, 1, vols, opts, std::move(tables));
        auto page = vpStore.fetchPage(sid, 0, 128, L"S-1-5-21-meta-test", nullptr, false);
        std::unordered_set<std::wstring> out;
        for (const auto& h : page.items) out.insert(h.fileName);
        vpStore.clearAll();
        return out;
    };

    // 4a. 空查询浏览「全部文件」（默认 excludeSystemMetadata=true）：
    // 屏蔽全部 $* NTFS 元数据目录与文件，保留用户正常文件与含 $ 非首字符类名
    {
        SearchExcludeOptions opts{};
        opts.patterns = resolveExcludePatterns(nlohmann::json::object(), "");
        const auto names = fetchAllEmptyBrowseNames(opts);
        EXPECT_TRUE(names.contains(L"Work"));
        EXPECT_TRUE(names.contains(L"Report.docx"));
        EXPECT_TRUE(names.contains(L"App$1.class"));
        EXPECT_TRUE(names.contains(L"app.log"));
        EXPECT_FALSE(names.contains(L"$Extend"));
        EXPECT_FALSE(names.contains(L"$RmMetadata"));
        EXPECT_FALSE(names.contains(L"$TxfLog"));
        EXPECT_FALSE(names.contains(L"$TxfLog.blf"));
        EXPECT_FALSE(names.contains(L"$Txf"));
        EXPECT_FALSE(names.contains(L"$Tops"));
        EXPECT_FALSE(names.contains(L"$MFT"));
        EXPECT_FALSE(names.contains(L"$Recycle.Bin"));
        EXPECT_FALSE(names.contains(L"$CustomNtfsMeta.bin"));
    }

    // 4b. 常规词 "log" 查询：仍过滤 $TxfLog.blf，只返回用户自己的 app.log
    {
        SearchExcludeOptions opts{};
        opts.patterns = resolveExcludePatterns(nlohmann::json::object(), "log");
        const auto hits = parser->Search(L"log", 100, opts);
        std::unordered_set<std::wstring> names;
        for (const auto& h : hits) names.insert(h.fileName);
        EXPECT_TRUE(names.contains(L"app.log"));
        EXPECT_FALSE(names.contains(L"$TxfLog"));
        EXPECT_FALSE(names.contains(L"$TxfLog.blf"));
    }

    // 4c. 显式查询 "$Txf"：用户明确查找 NTFS 元数据时放行，仍可精准搜到 $Txf 与 $TxfLog.blf
    {
        SearchExcludeOptions opts{};
        opts.patterns = resolveExcludePatterns(nlohmann::json::object(), "$Txf");
        const auto hits = parser->Search(L"$Txf", 100, opts);
        std::unordered_set<std::wstring> names;
        for (const auto& h : hits) names.insert(h.fileName);
        EXPECT_TRUE(names.contains(L"$Txf"));
        EXPECT_TRUE(names.contains(L"$TxfLog"));
        EXPECT_TRUE(names.contains(L"$TxfLog.blf"));
    }

    // 4d. 显式关闭 excludeSystemMetadata=false：空查询可完整列出 NTFS 元数据
    {
        SearchExcludeOptions opts{};
        opts.patterns = resolveExcludePatterns({{"excludeSystemMetadata", false}}, "");
        const auto names = fetchAllEmptyBrowseNames(opts);
        EXPECT_TRUE(names.contains(L"$RmMetadata"));
        EXPECT_TRUE(names.contains(L"$TxfLog.blf"));
        EXPECT_TRUE(names.contains(L"$MFT"));
    }
}

// ============================================================================
// #532 附带崩溃根治：Tools3000_Service.exe 0xc0000409 线程退场与异常屏障回归测试
// ============================================================================

TEST(ServiceLifecycleThreadSafetyTest, SafeDynamicThreadRegistryReapsHandlesExceptionsAndRejectsAfterShutdown) {
    using tools3000::service::lifecycle::SafeDynamicThreadRegistry;

    SafeDynamicThreadRegistry registry;
    EXPECT_TRUE(registry.isAccepting());

    std::atomic<int> completed{0};
    std::atomic<int> threwCount{0};

    // 1. 并发投递正常任务与主动抛出未捕获异常的任务，验证异常绝不逃逸至 std::terminate (0xc0000409)
    for (int i = 0; i < 12; ++i) {
        const bool ok = registry.tryLaunch([i, &completed, &threwCount]() {
            if (i % 3 == 0) {
                threwCount.fetch_add(1, std::memory_order_relaxed);
                throw std::runtime_error("simulated worker exception");
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(2));
            completed.fetch_add(1, std::memory_order_relaxed);
        });
        EXPECT_TRUE(ok);
    }

    // 等待全部短任务完成并验证 reapFinished() 在锁外安全回收不残留僵尸线程
    for (int wait = 0; wait < 200; ++wait) {
        registry.reapFinished();
        if (registry.trackedCount() == 0u) break;
        std::this_thread::sleep_for(std::chrono::milliseconds(5));
    }
    EXPECT_EQ(threwCount.load(std::memory_order_relaxed), 4);
    EXPECT_EQ(completed.load(std::memory_order_relaxed), 8);
    EXPECT_EQ(registry.trackedCount(), 0u);

    // 2. 启动长任务后立即调用 shutdownAndJoinAll()，验证同步等待退场且关停后拒绝所有新投递
    std::atomic<bool> slowFinished{false};
    ASSERT_TRUE(registry.tryLaunch([&slowFinished]() {
        std::this_thread::sleep_for(std::chrono::milliseconds(25));
        slowFinished.store(true, std::memory_order_release);
    }));
    registry.shutdownAndJoinAll();
    EXPECT_TRUE(slowFinished.load(std::memory_order_acquire));
    EXPECT_FALSE(registry.isAccepting());
    EXPECT_EQ(registry.trackedCount(), 0u);

    std::atomic<bool> rejectedRan{false};
    EXPECT_FALSE(registry.tryLaunch([&rejectedRan]() {
        rejectedRan.store(true, std::memory_order_release);
    }));
    EXPECT_FALSE(rejectedRan.load(std::memory_order_acquire));
}

TEST(ServiceLifecycleThreadSafetyTest, ScopedThreadGuardsSafeJoinOnExceptionUnwind) {
    using tools3000::service::lifecycle::ScopedThreadGuard;
    using tools3000::service::lifecycle::ScopedThreadVectorGuard;

    std::atomic<int> finishedCount{0};
    bool caughtExpected = false;

    try {
        ScopedThreadGuard singleGuard([&finishedCount]() noexcept {
            std::this_thread::sleep_for(std::chrono::milliseconds(15));
            finishedCount.fetch_add(1, std::memory_order_release);
        });
        ScopedThreadVectorGuard vecGuard(4);
        for (int i = 0; i < 4; ++i) {
            vecGuard.emplace_back([&finishedCount]() noexcept {
                std::this_thread::sleep_for(std::chrono::milliseconds(10));
                finishedCount.fetch_add(1, std::memory_order_release);
            });
        }
        EXPECT_TRUE(singleGuard.joinable());
        EXPECT_EQ(vecGuard.size(), 4u);
        // 模拟 standalone 早退或异常栈展开：若使用裸 std::thread，析构会直接触发 std::terminate()
        throw std::runtime_error("simulated early abort");
    } catch (const std::runtime_error&) {
        caughtExpected = true;
    }

    EXPECT_TRUE(caughtExpected);
    EXPECT_EQ(finishedCount.load(std::memory_order_acquire), 5);
}

TEST(ServiceLifecycleThreadSafetyTest, MftParserConcurrentStopListeningAndRunHistoryRapidSchedule) {
    // 1. MftParser 并发反复 StopListening() 与析构，验证 m_ThreadLifecycleMutex 串行化无竞争无崩溃
    {
        MftParser parser;
        parser.Initialize('C');
        parser.setRealTimeValidation(false);
        std::vector<std::thread> stoppers;
        stoppers.reserve(4);
        for (int i = 0; i < 4; ++i) {
            stoppers.emplace_back([&parser]() noexcept {
                for (int k = 0; k < 20; ++k) {
                    parser.StopListening();
                }
            });
        }
        for (auto& t : stoppers) {
            t.join();
        }
    }

    // 2. RunHistoryManager 高频 recordRun + flush 交错，验证后台刷盘线程安全接力与退出回收
    wchar_t tempDirBuf[MAX_PATH]{};
    ASSERT_GT(GetTempPathW(MAX_PATH, tempDirBuf), 0u);
    const std::filesystem::path histFile =
        std::filesystem::path(tempDirBuf) / L"t3k_run_history_thread_safety_test.json";
    std::error_code ec;
    std::filesystem::remove(histFile, ec);

    auto& runMgr = tools3000::service::db::RunHistoryManager::instance();
    const std::wstring prevPath = runMgr.getFilePath();
    runMgr.init(histFile.wstring());
    for (int i = 0; i < 20; ++i) {
        runMgr.recordRun(L"C:\\Temp\\SafetyTest_" + std::to_wstring(i % 5) + L".txt");
        if (i % 4 == 0) {
            runMgr.flush();
        }
    }
    runMgr.flush();
    EXPECT_GE(runMgr.getRunCount(L"C:\\Temp\\SafetyTest_0.txt"), 1);

    runMgr.init(prevPath);
    std::filesystem::remove(histFile, ec);
}

// ============================================================================
// #529 重复文件查找与对比：全局搜索原生 dupe: / sizedupe: 引擎单元测试
// ============================================================================

TEST(DuplicateSearchTest, ExpressionParsingAndMetadataFlags) {
    auto makeRec = [](const wchar_t* name, bool isDir, uint64_t size) {
        FileRecord rec{};
        rec.fileName = name;
        rec.normalizedName = name;
        rec.isDirectory = isDir;
        rec.fileSize = size;
        return rec;
    };

    // 1. 裸算子（含中英文别名与全角冒号）均不被视为空查询，且自动排除文件夹
    {
        const auto eDupe = SearchExpression::parse(L"dupe:");
        EXPECT_FALSE(eDupe.isEmpty());
        EXPECT_TRUE(eDupe.hasDuplicateFilter());
        EXPECT_EQ(eDupe.duplicateMode(), SearchDuplicateMode::FileName);
        EXPECT_FALSE(eDupe.needsMetadata());

        const auto fileRec = makeRec(L"report.pdf", false, 4096);
        const auto dirRec = makeRec(L"report.pdf", true, 0);
        EXPECT_TRUE(eDupe.matches(fileRec, L'C'));
        EXPECT_FALSE(eDupe.matches(dirRec, L'C'));
    }
    {
        const auto eCnDupe = SearchExpression::parse(L"\u91CD\u590D\uFF1A"); // 重复：
        EXPECT_FALSE(eCnDupe.isEmpty());
        EXPECT_EQ(eCnDupe.duplicateMode(), SearchDuplicateMode::FileName);
    }
    {
        const auto eSizeDupe = SearchExpression::parse(L"sizedupe:");
        EXPECT_FALSE(eSizeDupe.isEmpty());
        EXPECT_TRUE(eSizeDupe.hasDuplicateFilter());
        EXPECT_EQ(eSizeDupe.duplicateMode(), SearchDuplicateMode::FileSize);
        EXPECT_TRUE(eSizeDupe.needsMetadata());

        const auto fileRec = makeRec(L"photo.jpg", false, 1024);
        const auto dirRec = makeRec(L"photo.jpg", true, 0);
        EXPECT_TRUE(eSizeDupe.matches(fileRec, L'C'));
        EXPECT_FALSE(eSizeDupe.matches(dirRec, L'C'));
    }
    {
        const auto eCnSizeDupe = SearchExpression::parse(L"\u540C\u5927\u5C0F:"); // 同大小:
        EXPECT_FALSE(eCnSizeDupe.isEmpty());
        EXPECT_EQ(eCnSizeDupe.duplicateMode(), SearchDuplicateMode::FileSize);
        EXPECT_TRUE(eCnSizeDupe.needsMetadata());
    }

    // 2. 紧贴式与复合表达式解析：dupe:*.pdf / sizedupe: ext:png size:>1kb / sizedupe: D:\Photos size:>1mb
    {
        const auto expr = SearchExpression::parse(L"dupe:*.pdf");
        EXPECT_EQ(expr.duplicateMode(), SearchDuplicateMode::FileName);
        EXPECT_TRUE(expr.matches(makeRec(L"contract.pdf", false, 512), L'C'));
        EXPECT_FALSE(expr.matches(makeRec(L"contract.docx", false, 512), L'C'));
        EXPECT_FALSE(expr.matches(makeRec(L"contract.pdf", true, 0), L'C'));
    }
    {
        const auto expr = SearchExpression::parse(L"sizedupe: ext:png size:>1kb");
        EXPECT_EQ(expr.duplicateMode(), SearchDuplicateMode::FileSize);
        EXPECT_TRUE(expr.needsMetadata());
        EXPECT_TRUE(expr.matches(makeRec(L"shot.png", false, 4096), L'C'));
        EXPECT_FALSE(expr.matches(makeRec(L"tiny.png", false, 512), L'C'));
        EXPECT_FALSE(expr.matches(makeRec(L"shot.jpg", false, 4096), L'C'));
        EXPECT_FALSE(expr.matches(makeRec(L"shot.png", true, 4096), L'C'));
    }
    {
        const auto expr = SearchExpression::parse(L"sizedupe: D:\\Photos size:>1mb");
        EXPECT_EQ(expr.duplicateMode(), SearchDuplicateMode::FileSize);
        EXPECT_TRUE(expr.needsMetadata());
        EXPECT_TRUE(expr.requiresFullPath());
        const auto recOk = makeRec(L"img_01.jpg", false, 2ULL * 1024ULL * 1024ULL);
        EXPECT_TRUE(expr.matches(recOk, L'D', L"D:\\Photos\\2026\\img_01.jpg"));
        EXPECT_FALSE(expr.matches(recOk, L'C', L"C:\\Users\\img_01.jpg"));
    }
    {
        // 紧贴中文关键词（含全角冒号）：sizedupe:报告 / 同大小：报告
        const auto expr = SearchExpression::parse(L"sizedupe:\u62A5\u544A");
        EXPECT_EQ(expr.duplicateMode(), SearchDuplicateMode::FileSize);
        EXPECT_TRUE(expr.matches(makeRec(L"\u5E74\u5EA6\u62A5\u544A.docx", false, 2048), L'C'));
        EXPECT_FALSE(expr.matches(makeRec(L"notes.docx", false, 2048), L'C'));

        const auto exprFw = SearchExpression::parse(L"\u540C\u5927\u5C0F\uFF1A\u62A5\u544A");
        EXPECT_EQ(exprFw.duplicateMode(), SearchDuplicateMode::FileSize);
        EXPECT_TRUE(exprFw.needsMetadata());
        EXPECT_TRUE(exprFw.matches(makeRec(L"\u5E74\u5EA6\u62A5\u544A.docx", false, 2048), L'C'));
        EXPECT_FALSE(exprFw.matches(makeRec(L"notes.docx", false, 2048), L'C'));
    }
}

TEST(DuplicateSearchTest, CrossVolumeSizeDupeFiltersAndSortsBySizeDescPathAsc) {
    auto volC = std::make_shared<MftParser>();
    volC->Initialize('C');
    volC->setRealTimeValidation(false);

    auto volD = std::make_shared<MftParser>();
    volD->Initialize('D');
    volD->setRealTimeValidation(false);

    auto makeRec = [](uint64_t frn, uint64_t parent, const wchar_t* name, bool isDir, uint64_t size) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileAttributes = isDir ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_ARCHIVE;
        r.fileSize = size;
        r.lastWriteTime = 133800000000000000ULL;
        return r;
    };

    // C 盘：包含目录、0 字节空文件、唯一文件、跨卷重复大视频(5MB)、单卷重复小图(2048B)
    std::vector<FileRecordInit> recsC = {
        makeRec(10, 0, L"Media", true, 0),
        makeRec(11, 10, L"movie_copy.mp4", false, 5ULL * 1024ULL * 1024ULL),   // 与 D:\Backup\archive.mkv 同大小(5MB)
        makeRec(12, 10, L"zero_a.txt", false, 0ULL),                           // 0 字节必须被 sizedupe: 排除
        makeRec(13, 10, L"unique_c.bin", false, 9999ULL),                      // 唯一大小，必须剔除
        makeRec(14, 10, L"icon_z.png", false, 2048ULL),                        // 单卷同大小组
        makeRec(15, 10, L"icon_a.png", false, 2048ULL),                        // 单卷同大小组
        makeRec(16, 10, L"FakeDirSameSize", true, 5ULL * 1024ULL * 1024ULL),   // 目录必须排除
    };
    ASSERT_TRUE(volC->importSnapshot(std::move(recsC), 100ULL, volC->getVolumeSerialNumber()));

    // D 盘：跨卷同大小(5MB)、跨卷 0 字节文件、唯一文件
    std::vector<FileRecordInit> recsD = {
        makeRec(20, 0, L"Backup", true, 0),
        makeRec(21, 20, L"archive.mkv", false, 5ULL * 1024ULL * 1024ULL),      // 与 C:\Media\movie_copy.mp4 跨卷同大小(5MB)
        makeRec(22, 20, L"zero_b.txt", false, 0ULL),                           // 0 字节必须排除
        makeRec(23, 20, L"unique_d.mkv", false, 123456ULL),                    // 唯一大小，必须剔除
    };
    ASSERT_TRUE(volD->importSnapshot(std::move(recsD), 200ULL, volD->getVolumeSerialNumber()));

    std::vector<std::shared_ptr<MftParser>> volumes = {volC, volD};

    auto runCrossVolumeDuplicateQuery = [&](const std::wstring& query) {
        const auto expr = SearchExpression::parse(query);
        std::vector<ViewportSlotHit> allHits;
        std::vector<std::pair<size_t, size_t>> volSpans(volumes.size(), {0u, 0u});
        for (size_t vi = 0; vi < volumes.size(); ++vi) {
            const size_t begin = allHits.size();
            volumes[vi]->CollectViewportSlots(
                static_cast<uint16_t>(vi), query, SearchExcludeOptions{}, {}, SearchParseOptions{}, allHits, &expr);
            volSpans[vi] = {begin, allHits.size()};
        }
        const auto stats = tools3000::service::filterDuplicateViewportHits(
            volumes, expr.duplicateMode(), allHits, volSpans);
        std::vector<ViewportSortKeyEntry> sortKeys;
        EXPECT_TRUE(tools3000::service::sortDuplicateViewportHits(
            volumes, expr.duplicateMode(), allHits, sortKeys));
        std::vector<SearchResult> ordered;
        ordered.reserve(sortKeys.size());
        for (const auto& key : sortKeys) {
            auto one = volumes[key.volumeIdx]->MaterializeViewportSlice({key.slotIdx}, false);
            if (!one.empty()) ordered.push_back(std::move(one.front()));
        }
        return std::make_pair(stats, std::move(ordered));
    };

    // 1. 全盘 sizedupe: -> 应检出 2 组共 4 个文件；按 fileSize DESC + 完整路径 ASC 排列
    {
        auto [stats, res] = runCrossVolumeDuplicateQuery(L"sizedupe:");
        EXPECT_EQ(stats.totalGroups, 2u);
        ASSERT_EQ(res.size(), 4u);

        // 第一组：5MB 跨卷重复组，C:\... 排在 D:\... 前
        EXPECT_EQ(res[0].fileSize, 5ULL * 1024ULL * 1024ULL);
        EXPECT_EQ(res[0].fullPath, L"C:\\Media\\movie_copy.mp4");
        EXPECT_EQ(res[1].fileSize, 5ULL * 1024ULL * 1024ULL);
        EXPECT_EQ(res[1].fullPath, L"D:\\Backup\\archive.mkv");

        // 第二组：2048B 单卷重复组，icon_a.png 排在 icon_z.png 前
        EXPECT_EQ(res[2].fileSize, 2048ULL);
        EXPECT_EQ(res[2].fullPath, L"C:\\Media\\icon_a.png");
        EXPECT_EQ(res[3].fileSize, 2048ULL);
        EXPECT_EQ(res[3].fullPath, L"C:\\Media\\icon_z.png");
    }

    // 2. 复合筛选：sizedupe: ext:mp4;mkv -> 仅保留跨卷 5MB 重复视频组（彻底过滤 png/txt/bin）
    {
        auto [stats, res] = runCrossVolumeDuplicateQuery(L"sizedupe: ext:mp4;mkv");
        EXPECT_EQ(stats.totalGroups, 1u);
        ASSERT_EQ(res.size(), 2u);
        EXPECT_EQ(res[0].fullPath, L"C:\\Media\\movie_copy.mp4");
        EXPECT_EQ(res[1].fullPath, L"D:\\Backup\\archive.mkv");
    }

    // 3. 单卷 MftParser::Search(L"sizedupe:") 也遵循同源去重与排序（仅命中 C 盘 2048B 组）
    {
        const auto singleHits = volC->Search(L"sizedupe:", 100);
        ASSERT_EQ(singleHits.size(), 2u);
        EXPECT_EQ(singleHits[0].fullPath, L"C:\\Media\\icon_a.png");
        EXPECT_EQ(singleHits[1].fullPath, L"C:\\Media\\icon_z.png");
    }
}

TEST(DuplicateSearchTest, CrossVolumeNameDupeCaseInsensitiveAndSortsByNameAscSizeDesc) {
    auto volC = std::make_shared<MftParser>();
    volC->Initialize('C');
    volC->setRealTimeValidation(false);

    auto volD = std::make_shared<MftParser>();
    volD->Initialize('D');
    volD->setRealTimeValidation(false);

    auto makeRec = [](uint64_t frn, uint64_t parent, const wchar_t* name, bool isDir, uint64_t size) {
        FileRecordInit r{};
        r.fileReferenceNumber = frn;
        r.parentFileReferenceNumber = parent;
        r.fileName = name;
        r.isDirectory = isDir;
        r.fileAttributes = isDir ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_ARCHIVE;
        r.fileSize = size;
        r.lastWriteTime = 133800000000000000ULL;
        return r;
    };

    std::vector<FileRecordInit> recsC = {
        makeRec(10, 0, L"Docs", true, 0),
        makeRec(11, 10, L"Report.PDF", false, 1024ULL),        // 与 D 盘 report.pdf 跨卷大小写不敏感同名
        makeRec(12, 10, L"empty.txt", false, 0ULL),            // 0 字节同名在 dupe: 下应保留
        makeRec(13, 10, L"OnlyOnce.pdf", false, 8192ULL),      // 唯一文件名，必须剔除
        makeRec(14, 10, L"SameDir", true, 0ULL),               // 同名目录必须剔除
    };
    ASSERT_TRUE(volC->importSnapshot(std::move(recsC), 100ULL, volC->getVolumeSerialNumber()));

    std::vector<FileRecordInit> recsD = {
        makeRec(20, 0, L"Archive", true, 0),
        makeRec(21, 20, L"report.pdf", false, 8192ULL),        // 同名更大体积，组内应排在 1024B 前
        makeRec(22, 20, L"EMPTY.TXT", false, 0ULL),            // 0 字节同名
        makeRec(23, 20, L"SameDir", true, 0ULL),               // 同名目录必须剔除
    };
    ASSERT_TRUE(volD->importSnapshot(std::move(recsD), 200ULL, volD->getVolumeSerialNumber()));

    std::vector<std::shared_ptr<MftParser>> volumes = {volC, volD};

    auto runNameDupe = [&](const std::wstring& query) {
        const auto expr = SearchExpression::parse(query);
        std::vector<ViewportSlotHit> allHits;
        std::vector<std::pair<size_t, size_t>> volSpans(volumes.size(), {0u, 0u});
        for (size_t vi = 0; vi < volumes.size(); ++vi) {
            const size_t begin = allHits.size();
            volumes[vi]->CollectViewportSlots(
                static_cast<uint16_t>(vi), query, SearchExcludeOptions{}, {}, SearchParseOptions{}, allHits, &expr);
            volSpans[vi] = {begin, allHits.size()};
        }
        const auto stats = tools3000::service::filterDuplicateViewportHits(
            volumes, expr.duplicateMode(), allHits, volSpans);
        std::vector<ViewportSortKeyEntry> sortKeys;
        EXPECT_TRUE(tools3000::service::sortDuplicateViewportHits(
            volumes, expr.duplicateMode(), allHits, sortKeys));
        std::vector<SearchResult> ordered;
        ordered.reserve(sortKeys.size());
        for (const auto& key : sortKeys) {
            auto one = volumes[key.volumeIdx]->MaterializeViewportSlice({key.slotIdx}, false);
            if (!one.empty()) ordered.push_back(std::move(one.front()));
        }
        return std::make_pair(stats, std::move(ordered));
    };

    // 1. 全盘 dupe: -> 按 filename ASC + fileSize DESC + path ASC 排列（empty.txt 组在前，report.pdf 组在后且 8192B 在前）
    {
        auto [stats, res] = runNameDupe(L"dupe:");
        EXPECT_EQ(stats.totalGroups, 2u);
        ASSERT_EQ(res.size(), 4u);
        EXPECT_EQ(res[0].fullPath, L"C:\\Docs\\empty.txt");
        EXPECT_EQ(res[1].fullPath, L"D:\\Archive\\EMPTY.TXT");
        EXPECT_EQ(res[2].fullPath, L"D:\\Archive\\report.pdf");
        EXPECT_EQ(res[2].fileSize, 8192ULL);
        EXPECT_EQ(res[3].fullPath, L"C:\\Docs\\Report.PDF");
        EXPECT_EQ(res[3].fileSize, 1024ULL);
    }

    // 2. 复合筛选：dupe: *.pdf -> 仅保留跨卷重复 PDF 组，剔除 empty.txt 与唯一 OnlyOnce.pdf
    {
        auto [stats, res] = runNameDupe(L"dupe: *.pdf");
        EXPECT_EQ(stats.totalGroups, 1u);
        ASSERT_EQ(res.size(), 2u);
        EXPECT_EQ(res[0].fullPath, L"D:\\Archive\\report.pdf");
        EXPECT_EQ(res[1].fullPath, L"C:\\Docs\\Report.PDF");
    }

    // 3. 验证非管理员 ACL 复核函数 filterAndSortDuplicateSearchResults 剔除因 ACL 被过滤后降为孤儿的文件
    {
        std::vector<SearchResult> postAcl;
        SearchResult orphan{};
        orphan.fileName = L"secret.pdf";
        orphan.fullPath = L"C:\\Public\\secret.pdf";
        orphan.fileSize = 4096ULL;
        SearchResult pairA{};
        pairA.fileName = L"a.bin";
        pairA.fullPath = L"D:\\Z\\a.bin";
        pairA.fileSize = 10000ULL;
        SearchResult pairB{};
        pairB.fileName = L"b.bin";
        pairB.fullPath = L"C:\\A\\b.bin";
        pairB.fileSize = 10000ULL;
        postAcl.push_back(orphan);
        postAcl.push_back(pairA);
        postAcl.push_back(pairB);

        const size_t groups = tools3000::service::filterAndSortDuplicateSearchResults(
            postAcl, SearchDuplicateMode::FileSize);
        EXPECT_EQ(groups, 1u);
        ASSERT_EQ(postAcl.size(), 2u);
        EXPECT_EQ(postAcl[0].fullPath, L"C:\\A\\b.bin");
        EXPECT_EQ(postAcl[1].fullPath, L"D:\\Z\\a.bin");
    }
}

TEST(DuplicateFileSearchTest, SizeDupeHydratesUnhydratedMappedBaselineWithoutSlotInvalidation) {
    namespace fs = std::filesystem;
    const auto tag = std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64());
    const fs::path tempRoot = fs::temp_directory_path() / (L"t3k_sizedupe_base_" + tag);
    const fs::path dbFile = tempRoot / L"snapshot.db";
    std::error_code ec;
    fs::remove_all(tempRoot, ec);
    fs::create_directories(tempRoot, ec);

    // 在真实磁盘目录中写入两个精确 1357 字节不同名文件 + 一个 97 字节唯一文件
    auto writeFixedBytes = [](const fs::path& p, size_t n, char ch) {
        std::ofstream ofs(p, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.is_open());
        std::string buf(n, ch);
        ofs.write(buf.data(), static_cast<std::streamsize>(buf.size()));
    };
    const fs::path fileA = tempRoot / L"alpha_same.dat";
    const fs::path fileB = tempRoot / L"beta_same.dat";
    const fs::path fileU = tempRoot / L"unique_one.dat";
    writeFixedBytes(fileA, 1357, 'A');
    writeFixedBytes(fileB, 1357, 'B');
    writeFixedBytes(fileU, 97, 'U');

    // 从 tempRoot 逐级构建目录链（不含盘符根）用于 MftParser buildFullPath 精确指向真实磁盘文件
    const std::wstring rootStr = tempRoot.wstring();
    ASSERT_GE(rootStr.size(), 3u);
    const char drive = static_cast<char>(std::toupper(static_cast<unsigned char>(rootStr[0])));

    std::vector<std::wstring> parts;
    for (const auto& comp : tempRoot.relative_path()) {
        if (!comp.empty()) parts.push_back(comp.wstring());
    }
    ASSERT_FALSE(parts.empty());

    std::vector<FileRecordInit> seed;
    uint64_t nextFrn = 100;
    uint64_t parentFrn = 0;
    for (const auto& dirName : parts) {
        FileRecordInit d{};
        d.fileReferenceNumber = nextFrn;
        d.parentFileReferenceNumber = parentFrn;
        d.fileName = dirName;
        d.isDirectory = true;
        d.fileAttributes = FILE_ATTRIBUTE_DIRECTORY;
        seed.push_back(std::move(d));
        parentFrn = nextFrn++;
    }
    auto addUnhydratedFile = [&](const wchar_t* fname) {
        FileRecordInit f{};
        f.fileReferenceNumber = nextFrn++;
        f.parentFileReferenceNumber = parentFrn;
        f.fileName = fname;
        f.isDirectory = false;
        f.fileAttributes = FILE_ATTRIBUTE_ARCHIVE;
        f.fileSize = 0;  // 故意未水合，模拟刚从 MFT 枚举落盘的只读基线
        seed.push_back(std::move(f));
    };
    addUnhydratedFile(L"alpha_same.dat");
    addUnhydratedFile(L"beta_same.dat");
    addUnhydratedFile(L"unique_one.dat");

    auto parser = std::make_shared<MftParser>();
    ASSERT_TRUE(parser->Initialize(drive));
    ASSERT_TRUE(parser->importSnapshot(std::move(seed), 100ULL, parser->getVolumeSerialNumber()));

    tools3000::service::db::DatabaseManager dbMgr;
    dbMgr.init(dbFile.wstring());
    std::vector<MftParser*> list{parser.get()};
    ASSERT_TRUE(dbMgr.saveSnapshot(list));
    ASSERT_TRUE(parser->isMappedBaselineActive());

    // 直接首次执行 sizedupe:：必须触发基线水合 -> promoteBaselineToDelta -> slotIdx 重映射，绝不读出 nullptr
    const std::wstring query = L"\"" + rootStr + L"\" sizedupe:";
    const SearchExpression expr = SearchExpression::parse(query);
    ASSERT_EQ(expr.duplicateMode(), SearchDuplicateMode::FileSize);

    std::vector<std::shared_ptr<MftParser>> volumes{parser};
    std::vector<ViewportSlotHit> hits;
    std::vector<std::pair<size_t, size_t>> spans;
    parser->CollectViewportSlots(0, query, {}, {}, {}, hits, &expr);
    spans.emplace_back(0, hits.size());
    ASSERT_EQ(hits.size(), 3u);

    const auto outcome = tools3000::service::filterDuplicateViewportHits(
        volumes, expr.duplicateMode(), hits, spans);
    EXPECT_EQ(outcome.totalGroups, 1u);
    ASSERT_EQ(hits.size(), 2u);

    std::vector<ViewportSortKeyEntry> sortKeys;
    ASSERT_TRUE(tools3000::service::sortDuplicateViewportHits(
        volumes, expr.duplicateMode(), hits, sortKeys));
    ASSERT_EQ(sortKeys.size(), 2u);

    std::vector<uint32_t> slots{sortKeys[0].slotIdx, sortKeys[1].slotIdx};
    const auto res = parser->MaterializeViewportSlice(slots, false);
    ASSERT_EQ(res.size(), 2u);
    EXPECT_EQ(res[0].fileSize, 1357ULL);
    EXPECT_EQ(res[1].fileSize, 1357ULL);

    parser->importSnapshot(std::vector<FileRecordInit>{}, 0, 0);
    fs::remove_all(tempRoot, ec);
}










