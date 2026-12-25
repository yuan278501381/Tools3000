// ─────────────────────────────────────────────────────────────────────────────
// test_search_suite.cpp — 文件索引、拼音与全文内容搜索领域单元测试编译单元
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <shellapi.h>
#include <zlib.h>

#include "common/AtomicFile.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/utils/WinUtils.h"
#include "core/utils/PathOperations.h"
#include "search/EverythingIpcBridge.h"
#include "search/SearchPropertyExtractor.h"
#include "search/ServiceStartupPolicy.h"
#include "search/UserFolderIndexWorker.h"
#include "common/search_protocol/FolderIndexStore.h"
#include "service/PipeEndpoint.h"
#include "service/PipeClientAuth.h"
#include "service/PipeProtocol.h"
#include "service/PinyinEngine.h"
#include "service/SearchCancellation.h"
#include "service/SearchExpression.h"
#include "service/SearchRequestLimits.h"
#include "service/DeltaSidecar.h"
#include "service/ServiceLifecyclePolicy.h"
#include "service/ServiceMemoryPolicy.h"
#include "service/MftParser.h"
#include "service/ViewportSession.h"
#include "service/SensitivePathGuard.h"
#include "service/content/ContentSearchEngine.h"
#include "service/content/ContentSearchPolicy.h"
#include "service/content/ContentPlanCache.h"
#include "service/content/OutOfProcessIFilterRunner.h"
#include "service/content/PlainTextExtractor.h"
#include "service/content/ZipXmlExtractor.h"
#include "service/content/PsdAiExtractor.h"
#include "service/content/DxfExtractor.h"
#include "service/content/PdfExtractor.h"
#include "service/db/RunHistoryManager.h"
#include "service/db/SearchHistoryManager.h"
#include "service/db/DatabaseManager.h"

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <future>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <tuple>
#include <vector>

#include "test_search.inc"
#include "test_search_folder_index.inc"
#include "test_search_ifilter_isolation.inc"

namespace {

struct OwnedIpcTestRecord {
    std::wstring name;
    std::wstring normName;
    std::wstring fullPath;
    wchar_t drive = L'D';
    bool isDir = false;
    uint64_t size = 0;

    FileRecord view() const noexcept {
        FileRecord r{};
        r.fileName = name;
        r.normalizedName = normName;
        r.isDirectory = isDir;
        r.fileSize = size;
        return r;
    }
};

OwnedIpcTestRecord makeOwnedIpcRecord(const std::wstring& fullPath,
                                      bool isDir = false,
                                      uint64_t size = 0) {
    OwnedIpcTestRecord out{};
    out.fullPath = fullPath;
    out.isDir = isDir;
    out.size = size;
    if (fullPath.size() >= 2 && fullPath[1] == L':') {
        out.drive = fullPath[0];
    }
    const size_t slash = fullPath.find_last_of(L"\\/");
    out.name = (slash == std::wstring::npos) ? fullPath : fullPath.substr(slash + 1);
    out.normName = SearchExpression::normalize(out.name);
    return out;
}

} // namespace

TEST(EverythingIpcBridgeTest, DirectoryOpusQueryTranslationAndModifierStacking) {
    using namespace tools3000::search;
    using namespace EverythingIpcConstants;

    auto runTranslate = [](const std::wstring& raw, uint32_t flags = 0) {
        EverythingIpcQuery q{};
        q.searchString = raw;
        q.searchFlags = flags;
        std::string outQ;
        bool outMatchPath = false;
        bool outCase = false;
        EverythingIpcBridge::translateExternalQuery(q, outQ, outMatchPath, outCase);
        return std::tuple<std::string, bool, bool>{outQ, outMatchPath, outCase};
    };

    // 1. Directory Opus 13 局部目录 + <*open*> / <open> / <foo|bar> 分组剥离
    {
        const auto [q1, mp1, cs1] = runTranslate(
            L"\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" <*open*>");
        EXPECT_EQ(q1, "\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" *open*");
        EXPECT_FALSE(mp1);
        EXPECT_FALSE(cs1);

        const auto [q2, mp2, cs2] = runTranslate(L"\"D:\\Download\\Tools3000\\\" <open>");
        EXPECT_EQ(q2, "\"D:\\Download\\Tools3000\\\" open");
        EXPECT_FALSE(mp2);
        EXPECT_FALSE(cs2);

        const auto [q3, mp3, cs3] = runTranslate(L"<foo|bar>");
        EXPECT_EQ(q3, "foo | bar");
        EXPECT_FALSE(mp3);
        EXPECT_FALSE(cs3);

        const auto [q4, mp4, cs4] = runTranslate(L"path:\"D:\\Download\\\" <*open*>");
        EXPECT_EQ(q4, "path:\"D:\\Download\\\" *open*");
        EXPECT_FALSE(mp4);
        EXPECT_FALSE(cs4);
    }

    // 2. 多修饰符堆叠 + infolder:/nosubfolders:/startwith:path:/path:startwith:/nowildcards:/child:
    {
        const auto [q1, mp1, cs1] = runTranslate(
            L"path:\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" nopath:nocase:wildcards:*open*");
        EXPECT_EQ(q1, "path:\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" nopath:*open*");
        EXPECT_FALSE(mp1);
        EXPECT_FALSE(cs1);

        const auto [q2, mp2, cs2] = runTranslate(L"startwith:path:\"D:\\Download\\\" open");
        EXPECT_EQ(q2, "path:\"D:\\Download\\*\" open");
        EXPECT_FALSE(mp2);

        const auto [q3, mp3, cs3] = runTranslate(L"path:startwith:\"D:\\Download\\\" open");
        EXPECT_EQ(q3, "path:\"D:\\Download\\*\" open");
        EXPECT_FALSE(mp3);

        const auto [q4, mp4, cs4] = runTranslate(L"infolder:\"D:\\Download\\Tools3000\" open");
        EXPECT_EQ(q4, "parent:\"D:\\Download\\Tools3000\" open");
        EXPECT_FALSE(mp4);

        const auto [q5, mp5, cs5] = runTranslate(L"nosubfolders:\"D:\\Download\\Tools3000\" *open*");
        EXPECT_EQ(q5, "parent:\"D:\\Download\\Tools3000\" *open*");
        EXPECT_FALSE(mp5);

        const auto [q6, mp6, cs6] = runTranslate(
            L"nocase:nowfn:noww:nodiacritics:noascii:utf8:noregex:open");
        EXPECT_EQ(q6, "open");
        EXPECT_FALSE(mp6);
        EXPECT_FALSE(cs6);

        const auto [q7, mp7, cs7] = runTranslate(L"nowildcards:*open*");
        EXPECT_EQ(q7, "nowildcards:*open*");
        EXPECT_FALSE(mp7);

        const auto [q8, mp8, cs8] = runTranslate(L"file:nopath:nocase:wildcards:*open*");
        EXPECT_EQ(q8, "file: nopath:*open*");
        EXPECT_FALSE(mp8);

        const auto [q9, mp9, cs9] = runTranslate(L"\"D:\\Download\\\" child:readme.txt");
        EXPECT_EQ(q9, "\"D:\\Download\\\" folder:");
        EXPECT_FALSE(mp9);
    }

    // 3. 比较运算符 (< / >) 与正则具名捕获组不受分组剥离误伤
    {
        const auto [q1, mp1, cs1] = runTranslate(L"size:>10mb dm:<=2026-10-01 <*open*>");
        EXPECT_EQ(q1, "size:>10mb dm:<=2026-10-01 *open*");
        EXPECT_FALSE(mp1);

        const auto [q2, mp2, cs2] = runTranslate(L"(?<word>open\\d+)", kFlagRegex);
        EXPECT_EQ(q2, "regex:(?<word>open\\d+)");
        EXPECT_FALSE(mp2);
    }

    // 4. searchFlags (kFlagMatchWholeWord / kFlagMatchPath / kFlagMatchCase) 与纯路径/空查询
    {
        const auto [q1, mp1, cs1] = runTranslate(L"\"D:\\Download\\\" open", kFlagMatchWholeWord);
        EXPECT_EQ(q1, "\"D:\\Download\\\" ww:open");
        EXPECT_FALSE(mp1);
        EXPECT_FALSE(cs1);

        const auto [q2, mp2, cs2] = runTranslate(L"\"D:\\Download\\\" noww:open", kFlagMatchWholeWord);
        EXPECT_EQ(q2, "\"D:\\Download\\\" open");

        const auto [q3, mp3, cs3] = runTranslate(L"\"D:\\Download\\\"", kFlagMatchPath | kFlagMatchCase);
        EXPECT_EQ(q3, "\"D:\\Download\\\"");
        EXPECT_TRUE(mp3);
        EXPECT_TRUE(cs3);

        const auto [q4, mp4, cs4] = runTranslate(L"   ");
        EXPECT_EQ(q4, "*");
        EXPECT_FALSE(mp4);
        EXPECT_FALSE(cs4);
    }
}

TEST(EverythingIpcBridgeTest, SearchExpressionMatchesDirectoryOpusQueriesWithMatchPathFalse) {
    using namespace tools3000::search;
    using namespace EverythingIpcConstants;

    const auto opencv = makeOwnedIpcRecord(
        L"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\opencv_core4.dll", false, 20ULL * 1024ULL * 1024ULL);
    const auto openh264 = makeOwnedIpcRecord(
        L"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\openh264-7.dll", false, 2ULL * 1024ULL * 1024ULL);
    const auto nestedOpen = makeOwnedIpcRecord(
        L"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\sub\\open_nested.dll", false, 4096ULL);
    const auto openDirReadme = makeOwnedIpcRecord(
        L"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\open_dir\\readme.txt", false, 1024ULL);
    const auto otherOpen = makeOwnedIpcRecord(
        L"D:\\Other\\open.txt", false, 512ULL);
    const auto siblingDownloads = makeOwnedIpcRecord(
        L"D:\\Downloads\\open.txt", false, 512ULL);

    SearchParseOptions opts{};
    opts.pinyinEnabled = false;
    opts.matchPath = false;
    opts.caseSensitive = false;

    auto matchAllViaDirectAndBridge = [&](const std::wstring& queryStr,
                                          bool expectOpencv,
                                          bool expectOpenh264,
                                          bool expectNested,
                                          bool expectOpenDirReadme,
                                          bool expectOther,
                                          bool expectSiblingDownloads) {
        // 链路 A：直接由 SearchExpression::parse 解析
        {
            const SearchExpression expr = SearchExpression::parse(queryStr, opts);
            EXPECT_EQ(expr.matches(opencv.view(), opencv.drive, opencv.fullPath), expectOpencv);
            EXPECT_EQ(expr.matches(openh264.view(), openh264.drive, openh264.fullPath), expectOpenh264);
            EXPECT_EQ(expr.matches(nestedOpen.view(), nestedOpen.drive, nestedOpen.fullPath), expectNested);
            EXPECT_EQ(expr.matches(openDirReadme.view(), openDirReadme.drive, openDirReadme.fullPath), expectOpenDirReadme);
            EXPECT_EQ(expr.matches(otherOpen.view(), otherOpen.drive, otherOpen.fullPath), expectOther);
            EXPECT_EQ(expr.matches(siblingDownloads.view(), siblingDownloads.drive, siblingDownloads.fullPath), expectSiblingDownloads);
        }
        // 链路 B：先经 EverythingIpcBridge::translateExternalQuery 再交给 SearchExpression::parse
        {
            EverythingIpcQuery ipcQ{};
            ipcQ.searchString = queryStr;
            ipcQ.searchFlags = 0;
            std::string translatedUtf8;
            bool outMatchPath = false;
            bool outCase = false;
            EverythingIpcBridge::translateExternalQuery(ipcQ, translatedUtf8, outMatchPath, outCase);
            SearchParseOptions bridgedOpts = opts;
            bridgedOpts.matchPath = outMatchPath;
            bridgedOpts.caseSensitive = outCase;
            const SearchExpression expr = SearchExpression::parse(
                tools3000::core::WinUtils::utf8ToWstring(translatedUtf8), bridgedOpts);
            EXPECT_EQ(expr.matches(opencv.view(), opencv.drive, opencv.fullPath), expectOpencv);
            EXPECT_EQ(expr.matches(openh264.view(), openh264.drive, openh264.fullPath), expectOpenh264);
            EXPECT_EQ(expr.matches(nestedOpen.view(), nestedOpen.drive, nestedOpen.fullPath), expectNested);
            EXPECT_EQ(expr.matches(openDirReadme.view(), openDirReadme.drive, openDirReadme.fullPath), expectOpenDirReadme);
            EXPECT_EQ(expr.matches(otherOpen.view(), otherOpen.drive, otherOpen.fullPath), expectOther);
            EXPECT_EQ(expr.matches(siblingDownloads.view(), siblingDownloads.drive, siblingDownloads.fullPath), expectSiblingDownloads);
        }
    };

    // 1. DOpus 13 典型局部搜索："D:\Download\Tools3000-v1.6.34-win-x64-portable\" <*open*> / open / *open*
    matchAllViaDirectAndBridge(
        L"\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" <*open*>",
        /*opencv=*/true, /*openh264=*/true, /*nested=*/true,
        /*openDirReadme=*/true, /*other=*/false, /*siblingDownloads=*/false);
    matchAllViaDirectAndBridge(
        L"\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" open",
        /*opencv=*/true, /*openh264=*/true, /*nested=*/true,
        /*openDirReadme=*/false, /*other=*/false, /*siblingDownloads=*/false);
    matchAllViaDirectAndBridge(
        L"path:\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" <*open*>",
        /*opencv=*/true, /*openh264=*/true, /*nested=*/true,
        /*openDirReadme=*/true, /*other=*/false, /*siblingDownloads=*/false);

    // 2. 多修饰符堆叠 nopath:nocase:wildcards:*open*：严格仅匹配文件名，排除 open_dir\readme.txt 与 D:\Other\open.txt
    matchAllViaDirectAndBridge(
        L"path:\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" nopath:nocase:wildcards:*open*",
        /*opencv=*/true, /*openh264=*/true, /*nested=*/true,
        /*openDirReadme=*/false, /*other=*/false, /*siblingDownloads=*/false);

    // 3. startwith:path:"D:\Download\" open & path:startwith:"D:\Download\" open：严格前缀匹配，排除 D:\Downloads 与 D:\Other
    matchAllViaDirectAndBridge(
        L"startwith:path:\"D:\\Download\\\" open",
        /*opencv=*/true, /*openh264=*/true, /*nested=*/true,
        /*openDirReadme=*/false, /*other=*/false, /*siblingDownloads=*/false);
    matchAllViaDirectAndBridge(
        L"path:startwith:\"D:\\Download\\\" open",
        /*opencv=*/true, /*openh264=*/true, /*nested=*/true,
        /*openDirReadme=*/false, /*other=*/false, /*siblingDownloads=*/false);

    // 4. infolder: / nosubfolders: 仅命中直接子项，严格排除 sub\open_nested.dll 与 D:\Other\open.txt
    matchAllViaDirectAndBridge(
        L"infolder:\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\" open",
        /*opencv=*/true, /*openh264=*/true, /*nested=*/false,
        /*openDirReadme=*/false, /*other=*/false, /*siblingDownloads=*/false);
    matchAllViaDirectAndBridge(
        L"nosubfolders:\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\" *open*",
        /*opencv=*/true, /*openh264=*/true, /*nested=*/false,
        /*openDirReadme=*/false, /*other=*/false, /*siblingDownloads=*/false);

    // 5. 显式 path:Download open（无 '\' 且 matchPath = false）必须无条件走全路径匹配并兼容 dirMask 预过滤
    {
        const SearchExpression expr = SearchExpression::parse(L"path:Download open", opts);
        EXPECT_TRUE(expr.requiresFullPath());
        EXPECT_TRUE(expr.matches(opencv.view(), opencv.drive, opencv.fullPath));
        EXPECT_TRUE(expr.matches(openh264.view(), openh264.drive, openh264.fullPath));
        EXPECT_FALSE(expr.matches(otherOpen.view(), otherOpen.drive, otherOpen.fullPath));

        const uint64_t maskDownload =
            expr.computeDirectorySegmentMask(L"D") |
            expr.computeDirectorySegmentMask(L"Download") |
            expr.computeDirectorySegmentMask(L"Tools3000-v1.6.34-win-x64-portable");
        const uint64_t maskOther =
            expr.computeDirectorySegmentMask(L"D") |
            expr.computeDirectorySegmentMask(L"Other");
        EXPECT_TRUE(expr.matchesWithDirMask(
            opencv.view(), opencv.drive, maskDownload, [&]() { return opencv.fullPath; }));
        EXPECT_FALSE(expr.matchesWithDirMask(
            otherOpen.view(), otherOpen.drive, maskOther, [&]() { return otherOpen.fullPath; }));
    }

    // 6. size:>10mb <*open*>：确保分组展开保留比较符，仅命中 20MB 的 opencv_core4.dll
    {
        const SearchExpression expr = SearchExpression::parse(
            L"\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" size:>10mb <*open*>", opts);
        EXPECT_TRUE(expr.matches(opencv.view(), opencv.drive, opencv.fullPath));
        EXPECT_FALSE(expr.matches(openh264.view(), openh264.drive, openh264.fullPath));
        EXPECT_FALSE(expr.matches(otherOpen.view(), otherOpen.drive, otherOpen.fullPath));
    }

    // 7. 分组与顶层管道符混合 (foo|<bar> / <opencv>|<openh264>)：防解析死循环并保留 OR 语义
    {
        const SearchExpression expr = SearchExpression::parse(
            L"\"D:\\Download\\Tools3000-v1.6.34-win-x64-portable\\\" <*opencv*>|<*openh264*>", opts);
        EXPECT_TRUE(expr.matches(opencv.view(), opencv.drive, opencv.fullPath));
        EXPECT_TRUE(expr.matches(openh264.view(), openh264.drive, openh264.fullPath));
        EXPECT_FALSE(expr.matches(nestedOpen.view(), nestedOpen.drive, nestedOpen.fullPath));
        EXPECT_FALSE(expr.matches(otherOpen.view(), otherOpen.drive, otherOpen.fullPath));
    }
}

TEST(EverythingIpcBridgeTest, ExtendedWmUserCapabilityProbesPreserveDemandStart) {
    using namespace tools3000::search;
    using namespace EverythingIpcConstants;

    const std::wstring testClass =
        L"TOOLS3000_EVERYTHING_CAPS_TEST_" + std::to_wstring(GetCurrentProcessId());
    EverythingIpcBridge bridge;
    std::atomic<int> queryInvocations{0};

    ASSERT_TRUE(bridge.start(
        [&](const EverythingIpcQuery&) -> EverythingIpcQueryReply {
            queryInvocations.fetch_add(1, std::memory_order_acq_rel);
            return {};
        },
        []() { return false; },
        testClass.c_str()));

    ASSERT_TRUE(bridge.status().active);
    ASSERT_NE(bridge.hwnd(), nullptr);

    // Everything 1.4 快速排序能力探测命令 (409..415) 必须全部返回 1
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFastSort, kSortNameAsc), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFastPathSort, 0), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFastSizeSort, 0), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFastExtensionSort, 0), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFastDateCreatedSort, 0), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFastDateModifiedSort, 0), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFastDateAccessedSort, 0), 1);

    // Everything 1.4 索引元数据字段探测命令 (419)：文件大小/时间/属性返回 1，文件夹大小与未知项返回 0
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFileInfoIndexed, kFileInfoFileSize), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFileInfoIndexed, kFileInfoFolderSize), 0);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFileInfoIndexed, kFileInfoDateCreated), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFileInfoIndexed, kFileInfoDateModified), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFileInfoIndexed, kFileInfoDateAccessed), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFileInfoIndexed, kFileInfoAttributes), 1);
    EXPECT_EQ(SendMessageW(bridge.hwnd(), WM_USER, kCmdIsFileInfoIndexed, 99), 0);

    // 严格遵守 DEMAND_START：任意 WM_USER 能力探测绝不得触发后端 QueryHandler 唤醒搜索服务
    EXPECT_EQ(queryInvocations.load(std::memory_order_acquire), 0);

    bridge.stop();
    EXPECT_FALSE(bridge.status().active);
}

TEST(SearchServicePortablePathsTest, PortableDataRootRedirectsDbAndHistoryAwayFromSystemProfile) {
    struct ScopedEnvRestore {
        std::wstring name;
        bool hadPrev = false;
        std::wstring prevVal;

        explicit ScopedEnvRestore(std::wstring envName) : name(std::move(envName)) {
            const DWORD len = GetEnvironmentVariableW(name.c_str(), nullptr, 0);
            if (len > 0) {
                std::vector<wchar_t> buf(len, L'\0');
                const DWORD copied = GetEnvironmentVariableW(name.c_str(), buf.data(), len);
                if (copied < len) {
                    hadPrev = true;
                    prevVal.assign(buf.data(), copied);
                }
            }
        }
        ~ScopedEnvRestore() {
            if (hadPrev) {
                SetEnvironmentVariableW(name.c_str(), prevVal.c_str());
            } else {
                SetEnvironmentVariableW(name.c_str(), nullptr);
            }
        }
    };

    auto toLowerAsciiPath = [](std::wstring s) {
        for (wchar_t& ch : s) {
            if (ch == L'/') ch = L'\\';
            if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
        }
        return s;
    };

    auto toCanonicalLowerPath = [&](const std::filesystem::path& p) {
        std::error_code canonEc;
        const std::filesystem::path canonical = std::filesystem::weakly_canonical(p, canonEc);
        return toLowerAsciiPath((!canonEc && !canonical.empty()) ? canonical.wstring() : p.wstring());
    };

    const std::filesystem::path tempRoot =
        std::filesystem::temp_directory_path() /
        (L"Tools3000_ServicePortablePathTest_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    ASSERT_TRUE(std::filesystem::create_directories(tempRoot, ec));

    const auto prevDbPath = tools3000::service::db::DatabaseManager::instance().getDbPath();
    const auto prevSearchPath = tools3000::service::db::SearchHistoryManager::instance().getFilePath();
    const auto prevRunPath = tools3000::service::db::RunHistoryManager::instance().getFilePath();

    {
        ScopedEnvRestore envGuard(L"TOOLS3000_DATA_ROOT");
        ASSERT_TRUE(SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", tempRoot.c_str()));

        // GitHub Runner 等环境 %TEMP% 可能为 8.3 短路径 (RUNNER~1)，而 DatabaseManager::init 会经
        // GetFinalPathNameByHandleW 规范化为长路径 (runneradmin)；统一按 weakly_canonical 对比。
        const std::wstring normRoot = toCanonicalLowerPath(tempRoot);

        // 1. DatabaseManager 默认路径必须严格落盘在便携数据目录下，绝不落入 systemprofile
        tools3000::service::db::DatabaseManager dbMgr;
        dbMgr.init(L"");
        const std::wstring resolvedDb = toCanonicalLowerPath(dbMgr.getDbPath());
        EXPECT_NE(resolvedDb.find(normRoot), std::wstring::npos) << "resolvedDb=" << dbMgr.getDbPath().c_str();
        EXPECT_EQ(resolvedDb.find(L"\\system32\\config\\systemprofile\\"), std::wstring::npos);
        EXPECT_TRUE(resolvedDb.ends_with(L"\\tools3000.db"));

        // 2. SearchHistoryManager 默认初始化与同用户客户端绑定均落盘到 <portableRoot>\service_user_data
        auto& searchMgr = tools3000::service::db::SearchHistoryManager::instance();
        searchMgr.init(L"");
        const std::wstring resolvedSearchInit = toCanonicalLowerPath(searchMgr.getFilePath());
        EXPECT_NE(resolvedSearchInit.find(normRoot), std::wstring::npos);
        EXPECT_NE(resolvedSearchInit.find(L"\\service_user_data\\search history.csv"), std::wstring::npos);
        EXPECT_EQ(resolvedSearchInit.find(L"\\system32\\config\\systemprofile\\"), std::wstring::npos);

        ASSERT_TRUE(searchMgr.bindClientUserContext(nullptr, /*isSameUserProcessSid=*/true, L""));
        const std::wstring resolvedSearchBound = toCanonicalLowerPath(searchMgr.getFilePath());
        EXPECT_NE(resolvedSearchBound.find(normRoot), std::wstring::npos);
        EXPECT_NE(resolvedSearchBound.find(L"\\service_user_data\\search history.csv"), std::wstring::npos);
        searchMgr.recordSearch(L"portable_search_probe");
        ASSERT_TRUE(searchMgr.save());
        EXPECT_TRUE(std::filesystem::is_regular_file(tempRoot / L"service_user_data" / L"Search History.csv", ec));

        // 3. RunHistoryManager 默认初始化与同用户客户端绑定均落盘到 <portableRoot>\service_user_data
        auto& runMgr = tools3000::service::db::RunHistoryManager::instance();
        runMgr.init(L"");
        const std::wstring resolvedRunInit = toCanonicalLowerPath(runMgr.getFilePath());
        EXPECT_NE(resolvedRunInit.find(normRoot), std::wstring::npos);
        EXPECT_NE(resolvedRunInit.find(L"\\service_user_data\\run history.csv"), std::wstring::npos);
        EXPECT_EQ(resolvedRunInit.find(L"\\system32\\config\\systemprofile\\"), std::wstring::npos);

        ASSERT_TRUE(runMgr.bindClientUserContext(nullptr, /*isSameUserProcessSid=*/true, L""));
        const std::wstring resolvedRunBound = toCanonicalLowerPath(runMgr.getFilePath());
        EXPECT_NE(resolvedRunBound.find(normRoot), std::wstring::npos);
        EXPECT_NE(resolvedRunBound.find(L"\\service_user_data\\run history.csv"), std::wstring::npos);
        runMgr.recordRun(L"D:\\Portable\\demo.exe");
        ASSERT_TRUE(runMgr.flush());
        EXPECT_TRUE(std::filesystem::is_regular_file(tempRoot / L"service_user_data" / L"Run History.csv", ec));
    }

    if (!prevDbPath.empty()) {
        tools3000::service::db::DatabaseManager::instance().init(prevDbPath);
    }
    if (!prevSearchPath.empty()) {
        tools3000::service::db::SearchHistoryManager::instance().init(prevSearchPath);
    }
    if (!prevRunPath.empty()) {
        tools3000::service::db::RunHistoryManager::instance().init(prevRunPath);
    }
    std::filesystem::remove_all(tempRoot, ec);
}
