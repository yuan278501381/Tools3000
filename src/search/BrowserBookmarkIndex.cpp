// ─────────────────────────────────────────────────────────────────────────────
// BrowserBookmarkIndex.cpp — 零依赖离线浏览器书签极速索引实现
// ─────────────────────────────────────────────────────────────────────────────

#include "search/BrowserBookmarkIndex.h"
#include "search/SearchTextMatcher.h"

#include "core/utils/WinUtils.h"

#include <windows.h>
#include <shlobj.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <fstream>
#include <unordered_set>

namespace tools3000::search {

namespace {

constexpr size_t kMaxBookmarkFileBytes = 8u * 1024u * 1024u;
constexpr size_t kMaxFirefoxDbBytes = 128u * 1024u * 1024u;
constexpr size_t kMaxTotalBookmarks = 8000u;
constexpr int kStatThrottleSeconds = 10;
constexpr uint64_t kUnixToWebkitEpochMicros = 11644473600000000ull;

std::string toLowerAscii(std::string_view s) {
    return text_match::toLowerAscii(s);
}

std::string_view trimView(std::string_view sv) noexcept {
    return text_match::trimAsciiView(sv);
}

std::string extractHostLowerFromLowerUrl(std::string_view urlLower) {
    const size_t schemeEnd = urlLower.find("://");
    if (schemeEnd == std::string_view::npos) return {};
    const size_t hostStart = schemeEnd + 3;
    const size_t hostEnd = urlLower.find_first_of("/?#:@", hostStart);
    if (hostEnd == std::string_view::npos) {
        return std::string(urlLower.substr(hostStart));
    }
    if (hostEnd <= hostStart) return {};
    return std::string(urlLower.substr(hostStart, hostEnd - hostStart));
}

void populateBookmarkDerivedFields(BookmarkEntry& entry) {
    entry.titleLower = toLowerAscii(entry.title);
    entry.urlLower = toLowerAscii(entry.url);
    entry.hostLower = extractHostLowerFromLowerUrl(entry.urlLower);
    entry.folderLower = toLowerAscii(entry.folderPath);
    entry.titleWordsLower = text_match::extractBoundaryWordsLower(entry.title);
    entry.titleAcronymLower = text_match::buildInitialsAcronymFromWords(entry.titleWordsLower);
    entry.folderAcronymLower = text_match::buildInitialsAcronym(entry.folderPath);
}

std::vector<std::string> splitTermsLower(std::string_view query) {
    std::vector<std::string> terms;
    size_t i = 0;
    while (i < query.size()) {
        while (i < query.size() && std::isspace(static_cast<unsigned char>(query[i]))) ++i;
        if (i >= query.size()) break;
        const size_t start = i;
        while (i < query.size() && !std::isspace(static_cast<unsigned char>(query[i]))) ++i;
        terms.push_back(toLowerAscii(query.substr(start, i - start)));
    }
    return terms;
}

uint64_t parseChromiumDateMicros(const nlohmann::json& node) noexcept {
    if (!node.is_object()) return 0;
    auto it = node.find("date_added");
    if (it == node.end()) return 0;
    if (it->is_string()) {
        const auto& s = it->get_ref<const std::string&>();
        uint64_t v = 0;
        for (char c : s) {
            if (c < '0' || c > '9') return 0;
            v = v * 10u + static_cast<uint64_t>(c - '0');
        }
        return v;
    }
    if (it->is_number_unsigned()) return it->get<uint64_t>();
    if (it->is_number_integer() && it->get<int64_t>() > 0) {
        return static_cast<uint64_t>(it->get<int64_t>());
    }
    return 0;
}

void walkChromiumNode(
    const nlohmann::json& node,
    const std::string& folderPrefix,
    std::string_view browserSource,
    std::unordered_set<std::string>& seenUrls,
    std::vector<BookmarkEntry>& out,
    size_t maxEntries,
    int depth) {
    if (depth > 32 || out.size() >= maxEntries || !node.is_object()) return;
    const std::string type = node.value("type", "");
    if (type == "url") {
        const std::string url = node.value("url", "");
        if (!BrowserBookmarkIndex::isSafeHttpUrl(url)) return;
        const std::string urlLower = toLowerAscii(url);
        std::string dedupKey = toLowerAscii(browserSource);
        dedupKey.push_back('\n');
        dedupKey.append(urlLower);
        if (!seenUrls.insert(std::move(dedupKey)).second) return;

        std::string title = node.value("name", "");
        if (title.empty()) title = url;

        BookmarkEntry entry;
        entry.title = std::move(title);
        entry.url = url;
        entry.folderPath = folderPrefix;
        entry.browserSource = std::string(browserSource);
        entry.dateAddedMicros = parseChromiumDateMicros(node);
        populateBookmarkDerivedFields(entry);
        out.push_back(std::move(entry));
        return;
    }

    const auto childrenIt = node.find("children");
    if (childrenIt == node.end() || !childrenIt->is_array()) return;

    const std::string nodeName = node.value("name", "");
    std::string nextFolder = folderPrefix;
    if (!nodeName.empty()) {
        if (!nextFolder.empty()) nextFolder += " / ";
        nextFolder += nodeName;
    }

    for (const auto& child : *childrenIt) {
        if (out.size() >= maxEntries) break;
        walkChromiumNode(child, nextFolder, browserSource, seenUrls, out, maxEntries, depth + 1);
    }
}

std::filesystem::path getLocalAppDataPath() {
    wchar_t path[MAX_PATH]{};
    if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_LOCAL_APPDATA, nullptr, 0, path))) {
        return std::filesystem::path(path);
    }
    return {};
}

std::filesystem::path getRoamingAppDataPath() {
    wchar_t path[MAX_PATH]{};
    if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_APPDATA, nullptr, 0, path))) {
        return std::filesystem::path(path);
    }
    return {};
}

bool shouldSkipChromiumProfileSubdir(std::string_view lowerDirName) noexcept {
    if (lowerDirName.empty() || lowerDirName == "default") return true;
    static constexpr std::array<std::string_view, 11> kSkipped = {
        "system profile", "guest profile", "snapshots", "crashpad",
        "shadercache", "grshadercache", "graphite dawn cache",
        "optguideondevicemodel", "widevinecdm", "pnacl", "subresource filter"
    };
    for (const auto s : kSkipped) {
        if (lowerDirName == s) return true;
    }
    return false;
}

constexpr size_t kMaxFaviconCacheEntries = 512u;
constexpr int kSqliteOk = 0;
constexpr int kSqliteRow = 100;
constexpr int kSqliteOpenReadonly = 0x00000001;
constexpr int kSqliteOpenUri = 0x00000040;

struct WinSqlite3Api {
    using OpenV2Fn = int(__stdcall*)(const char*, void**, int, const char*);
    using CloseFn = int(__stdcall*)(void*);
    using PrepareV2Fn = int(__stdcall*)(void*, const char*, int, void**, const char**);
    using BindTextFn = int(__stdcall*)(void*, int, const char*, int, void(*)(void*));
    using StepFn = int(__stdcall*)(void*);
    using ColumnBlobFn = const void*(__stdcall*)(void*, int);
    using ColumnBytesFn = int(__stdcall*)(void*, int);
    using ColumnTextFn = const unsigned char*(__stdcall*)(void*, int);
    using ColumnInt64Fn = int64_t(__stdcall*)(void*, int);
    using FinalizeFn = int(__stdcall*)(void*);

    HMODULE module = nullptr;
    OpenV2Fn openV2 = nullptr;
    CloseFn close = nullptr;
    PrepareV2Fn prepareV2 = nullptr;
    BindTextFn bindText = nullptr;
    StepFn step = nullptr;
    ColumnBlobFn columnBlob = nullptr;
    ColumnBytesFn columnBytes = nullptr;
    ColumnTextFn columnText = nullptr;
    ColumnInt64Fn columnInt64 = nullptr;
    FinalizeFn finalize = nullptr;
    bool ready = false;

    static const WinSqlite3Api& instance() noexcept {
        static const WinSqlite3Api s_api = []() {
            WinSqlite3Api api;
            api.module = LoadLibraryW(L"winsqlite3.dll");
            if (!api.module) return api;
            api.openV2 = reinterpret_cast<OpenV2Fn>(GetProcAddress(api.module, "sqlite3_open_v2"));
            api.close = reinterpret_cast<CloseFn>(GetProcAddress(api.module, "sqlite3_close"));
            api.prepareV2 = reinterpret_cast<PrepareV2Fn>(GetProcAddress(api.module, "sqlite3_prepare_v2"));
            api.bindText = reinterpret_cast<BindTextFn>(GetProcAddress(api.module, "sqlite3_bind_text"));
            api.step = reinterpret_cast<StepFn>(GetProcAddress(api.module, "sqlite3_step"));
            api.columnBlob = reinterpret_cast<ColumnBlobFn>(GetProcAddress(api.module, "sqlite3_column_blob"));
            api.columnBytes = reinterpret_cast<ColumnBytesFn>(GetProcAddress(api.module, "sqlite3_column_bytes"));
            api.columnText = reinterpret_cast<ColumnTextFn>(GetProcAddress(api.module, "sqlite3_column_text"));
            api.columnInt64 = reinterpret_cast<ColumnInt64Fn>(GetProcAddress(api.module, "sqlite3_column_int64"));
            api.finalize = reinterpret_cast<FinalizeFn>(GetProcAddress(api.module, "sqlite3_finalize"));
            api.ready = api.openV2 && api.close && api.prepareV2 && api.bindText &&
                        api.step && api.columnBlob && api.columnBytes && api.finalize;
            return api;
        }();
        return s_api;
    }
};

std::string buildSqliteFileUri(const std::filesystem::path& dbPath, const char* queryFlags) {
    const std::string utf8 = tools3000::core::WinUtils::pathToUtf8(dbPath);
    std::string encoded;
    encoded.reserve(utf8.size() + 32);
    encoded.append("file:///");
    static constexpr char kHex[] = "0123456789ABCDEF";
    for (unsigned char ch : utf8) {
        if (ch == '\\') {
            encoded.push_back('/');
        } else if (ch == '?' || ch == '#' || ch == '%' || ch == ' ') {
            encoded.push_back('%');
            encoded.push_back(kHex[(ch >> 4) & 0x0F]);
            encoded.push_back(kHex[ch & 0x0F]);
        } else {
            encoded.push_back(static_cast<char>(ch));
        }
    }
    if (queryFlags && queryFlags[0] != '\0') {
        encoded.push_back('?');
        encoded.append(queryFlags);
    }
    return encoded;
}

void loadFirefoxPlacesBookmarks(
    const std::filesystem::path& dbPath,
    std::string_view browserSource,
    std::unordered_set<std::string>& seenUrls,
    std::vector<BookmarkEntry>& out,
    size_t maxEntries) {
    const auto& sql = WinSqlite3Api::instance();
    if (!sql.ready || !sql.columnText || !sql.columnInt64 || out.size() >= maxEntries) {
        return;
    }

    auto tryOpen = [&](const char* flags) -> void* {
        void* db = nullptr;
        const std::string uri = buildSqliteFileUri(dbPath, flags);
        if (sql.openV2(uri.c_str(), &db, kSqliteOpenReadonly | kSqliteOpenUri, nullptr) == kSqliteOk && db) {
            return db;
        }
        if (db) sql.close(db);
        return nullptr;
    };

    void* db = tryOpen("mode=ro&nolock=1");
    if (!db) {
        db = tryOpen("mode=ro&immutable=1");
    }
    if (!db) return;

    struct DbGuard {
        const WinSqlite3Api& api;
        void* handle;
        ~DbGuard() { if (handle) api.close(handle); }
    } dbGuard{sql, db};

    static constexpr const char* kFirefoxSql =
        "SELECT b.title, p.url, COALESCE(parent.title, ''), COALESCE(b.dateAdded, 0) "
        "FROM moz_bookmarks b "
        "JOIN moz_places p ON b.fk = p.id "
        "LEFT JOIN moz_bookmarks parent ON b.parent = parent.id "
        "WHERE b.type = 1 AND p.url IS NOT NULL AND (p.url LIKE 'https://%' OR p.url LIKE 'http://%') "
        "ORDER BY b.dateAdded DESC LIMIT 4000";

    void* stmt = nullptr;
    if (sql.prepareV2(db, kFirefoxSql, -1, &stmt, nullptr) != kSqliteOk || !stmt) {
        return;
    }
    struct StmtGuard {
        const WinSqlite3Api& api;
        void* handle;
        ~StmtGuard() { if (handle) api.finalize(handle); }
    } stmtGuard{sql, stmt};

    while (out.size() < maxEntries && sql.step(stmt) == kSqliteRow) {
        const unsigned char* urlRaw = sql.columnText(stmt, 1);
        if (!urlRaw || urlRaw[0] == '\0') continue;
        std::string url(reinterpret_cast<const char*>(urlRaw));
        if (!BrowserBookmarkIndex::isSafeHttpUrl(url)) continue;
        const std::string urlLower = toLowerAscii(url);
        std::string dedupKey = toLowerAscii(browserSource);
        dedupKey.push_back('\n');
        dedupKey.append(urlLower);
        if (!seenUrls.insert(std::move(dedupKey)).second) continue;

        const unsigned char* titleRaw = sql.columnText(stmt, 0);
        const unsigned char* folderRaw = sql.columnText(stmt, 2);
        const int64_t ffMicros = sql.columnInt64(stmt, 3);

        BookmarkEntry entry;
        entry.title = (titleRaw && titleRaw[0] != '\0')
            ? std::string(reinterpret_cast<const char*>(titleRaw))
            : url;
        entry.url = std::move(url);
        entry.folderPath = (folderRaw && folderRaw[0] != '\0')
            ? std::string(reinterpret_cast<const char*>(folderRaw))
            : "";
        entry.browserSource = std::string(browserSource);
        entry.dateAddedMicros = ffMicros > 0
            ? (static_cast<uint64_t>(ffMicros) + kUnixToWebkitEpochMicros)
            : 0ull;
        populateBookmarkDerivedFields(entry);
        out.push_back(std::move(entry));
    }
}

}  // namespace

BrowserBookmarkIndex& BrowserBookmarkIndex::instance() {
    static BrowserBookmarkIndex inst;
    return inst;
}

bool BrowserBookmarkIndex::isSafeHttpUrl(std::string_view url) noexcept {
    if (url.size() < 10 || url.size() > 2048) return false;
    auto starts = [&](std::string_view prefix) {
        if (url.size() < prefix.size()) return false;
        for (size_t i = 0; i < prefix.size(); ++i) {
            const char c = (url[i] >= 'A' && url[i] <= 'Z') ? static_cast<char>(url[i] + 32) : url[i];
            if (c != prefix[i]) return false;
        }
        return true;
    };
    if (!starts("https://") && !starts("http://")) return false;
    for (unsigned char c : url) {
        if (c < 0x20 || c == 0x7f) return false;
    }
    return true;
}

BookmarkQueryParseResult BrowserBookmarkIndex::parseBookmarkQuery(std::string_view rawQuery) {
    const std::string_view trimmed = trimView(rawQuery);
    if (const size_t bmLen = text_match::matchColonPrefixLength(trimmed, "bm"); bmLen > 0) {
        return {true, std::string(trimView(trimmed.substr(bmLen)))};
    }
    if (const size_t bLen = text_match::matchColonPrefixLength(trimmed, "b"); bLen > 0) {
        // 严格放行 B 盘路径（b:\... / b:/...），避免抢占真实盘符文件搜索
        if (bLen == 2 && trimmed.size() >= 3 && (trimmed[2] == '\\' || trimmed[2] == '/')) {
            return {false, std::string(trimmed)};
        }
        return {true, std::string(trimView(trimmed.substr(bLen)))};
    }
    return {false, std::string(trimmed)};
}

bool BrowserBookmarkIndex::shouldMixBookmarksInGeneralQuery(std::string_view rawQuery) noexcept {
    const std::string_view trimmed = trimView(rawQuery);
    if (trimmed.size() < 2) return false;

    // 若包含显式盘符路径（如 C:\）或绝对路径分隔符，说明用户明确找本地文件，绝不混入网页书签
    if (trimmed.find('\\') != std::string_view::npos) return false;
    if (trimmed.size() >= 2 && std::isalpha(static_cast<unsigned char>(trimmed[0])) && trimmed[1] == ':') {
        return false;
    }

    // 排除所有显式文件搜索操作符与专用前缀，做到 100% 零语法冲突
    static constexpr std::array<std::string_view, 50> kFileOps = {
        "content:", "c:", "ext:", "path:", "parent:", "p:", "file:", "folder:", "dir:",
        "size:", "dm:", "date:", "modified:", "dc:", "datecreated:", "regex:", "r:",
        "case:", "cs:", "exact:", "wfn:", "wholefilename:", "ww:", "wholeword:",
        "startwith:", "endwith:", "empty:", "len:", "depth:", "parents:",
        "dupe:", "sizedupe:", "namedupe:", "size-dupe:", "name-dupe:",
        "app:", "cmd:", "bm:", "set:", "setting:", "settings:",
        "doc:", "pic:", "img:", "image:", "code:", "video:", "audio:", "archive:", "zip:"
    };
    const std::string low = toLowerAscii(trimmed);
    static constexpr std::array<std::string_view, 10> kZhFileOps = {
        "内容:", "后缀:", "大小:", "日期:", "修改日期:", "创建日期:", "路径:", "文件夹:",
        "重复:", "同大小:"
    };
    for (const auto& zop : kZhFileOps) {
        if (low.find(zop) != std::string::npos) return false;
    }
    for (const auto& op : kFileOps) {
        const size_t pos = low.find(op);
        if (pos != std::string::npos && (pos == 0 || std::isspace(static_cast<unsigned char>(low[pos - 1])))) {
            return false;
        }
    }
    // 排除纯通配符查询（如 *.png）
    if (trimmed.find('*') != std::string_view::npos || trimmed.find('?') != std::string_view::npos) {
        return false;
    }
    return true;
}

void BrowserBookmarkIndex::parseChromiumBookmarkJson(
    const nlohmann::json& root,
    std::string_view browserSource,
    std::vector<BookmarkEntry>& out,
    size_t maxEntries) {
    if (!root.is_object()) return;
    const auto rootsIt = root.find("roots");
    if (rootsIt == root.end() || !rootsIt->is_object()) return;

    std::unordered_set<std::string> seenUrls;
    seenUrls.reserve(out.size() + 256);
    for (const auto& existing : out) {
        std::string k = toLowerAscii(existing.browserSource);
        k.push_back('\n');
        k.append(existing.urlLower);
        seenUrls.insert(std::move(k));
    }

    for (const auto& [key, subtree] : rootsIt->items()) {
        if (out.size() >= maxEntries) break;
        if (key == "sync_transaction_version") continue;
        walkChromiumNode(subtree, "", browserSource, seenUrls, out, maxEntries, 0);
    }
}

std::vector<BrowserBookmarkIndex::TrackedBookmarkSource>
BrowserBookmarkIndex::discoverChromiumProfilesInDir(
    const std::filesystem::path& userDataDir,
    const char* browserName) {
    std::vector<TrackedBookmarkSource> found;
    if (!browserName || userDataDir.empty()) return found;

    std::error_code ec;
    if (!std::filesystem::is_directory(userDataDir, ec)) {
        return found;
    }

    // 1. 优先收录直接位于目录根部或 Default 下的 Bookmarks（兼容 Opera / Chrome / Edge 默认配置）
    const auto directFile = userDataDir / L"Bookmarks";
    if (std::filesystem::is_regular_file(directFile, ec)) {
        found.push_back({directFile, browserName, false});
    } else {
        ec.clear();
    }
    const auto defaultFile = userDataDir / L"Default" / L"Bookmarks";
    if (std::filesystem::is_regular_file(defaultFile, ec)) {
        found.push_back({defaultFile, browserName, false});
    } else {
        ec.clear();
    }

    // 2. 动态枚举全部用户 Profile 目录（修复硬编码 1..5 漏扫 Profile 6/10 及自定义名目录的问题）
    std::vector<std::filesystem::path> extraProfileFiles;
    std::filesystem::directory_iterator it(
        userDataDir, std::filesystem::directory_options::skip_permission_denied, ec);
    if (!ec) {
        for (const auto& entry : it) {
            if (extraProfileFiles.size() >= 32) break;
            std::error_code entryEc;
            if (!entry.is_directory(entryEc) || entry.is_symlink(entryEc)) {
                continue;
            }
            const std::string dirLower = toLowerAscii(
                tools3000::core::WinUtils::pathToUtf8(entry.path().filename()));
            if (shouldSkipChromiumProfileSubdir(dirLower)) {
                continue;
            }
            const auto bmFile = entry.path() / L"Bookmarks";
            if (std::filesystem::is_regular_file(bmFile, entryEc)) {
                extraProfileFiles.push_back(bmFile);
            }
        }
    }
    std::sort(extraProfileFiles.begin(), extraProfileFiles.end());
    for (auto& p : extraProfileFiles) {
        found.push_back({std::move(p), browserName, false});
    }
    return found;
}

std::vector<BrowserBookmarkIndex::TrackedBookmarkSource> BrowserBookmarkIndex::discoverLocalBookmarkFiles() {
    std::vector<TrackedBookmarkSource> sources;
    const auto localAppData = getLocalAppDataPath();
    const auto roamingAppData = getRoamingAppDataPath();

    struct BrowserDef {
        const wchar_t* relUserData;
        const char* displayName;
    };

    if (!localAppData.empty()) {
        static constexpr std::array<BrowserDef, 10> kLocalChromiumBrowsers = {{
            {L"Microsoft\\Edge\\User Data", "Edge"},
            {L"Microsoft\\Edge Beta\\User Data", "Edge"},
            {L"Google\\Chrome\\User Data", "Chrome"},
            {L"Google\\Chrome Beta\\User Data", "Chrome"},
            {L"BraveSoftware\\Brave-Browser\\User Data", "Brave"},
            {L"Vivaldi\\User Data", "Vivaldi"},
            {L"Chromium\\User Data", "Chromium"},
            {L"Arc\\User Data", "Arc"},
            {L"360ChromeX\\Chrome\\User Data", "360Chrome"},
            {L"Tencent\\QQBrowser\\User Data", "QQBrowser"},
        }};
        for (const auto& b : kLocalChromiumBrowsers) {
            auto discovered = discoverChromiumProfilesInDir(localAppData / b.relUserData, b.displayName);
            for (auto& src : discovered) {
                sources.push_back(std::move(src));
            }
        }
    }

    if (!roamingAppData.empty()) {
        static constexpr std::array<BrowserDef, 2> kRoamingChromiumBrowsers = {{
            {L"Opera Software\\Opera Stable", "Opera"},
            {L"Opera Software\\Opera GX Stable", "Opera"},
        }};
        for (const auto& b : kRoamingChromiumBrowsers) {
            auto discovered = discoverChromiumProfilesInDir(roamingAppData / b.relUserData, b.displayName);
            for (auto& src : discovered) {
                sources.push_back(std::move(src));
            }
        }

        // Firefox 只读 places.sqlite 书签库自动发现
        std::error_code ec;
        const auto ffProfilesRoot = roamingAppData / L"Mozilla" / L"Firefox" / L"Profiles";
        if (std::filesystem::is_directory(ffProfilesRoot, ec)) {
            std::filesystem::directory_iterator it(
                ffProfilesRoot, std::filesystem::directory_options::skip_permission_denied, ec);
            if (!ec) {
                size_t ffCount = 0;
                for (const auto& entry : it) {
                    if (ffCount >= 8) break;
                    std::error_code entryEc;
                    if (!entry.is_directory(entryEc) || entry.is_symlink(entryEc)) continue;
                    const auto placesDb = entry.path() / L"places.sqlite";
                    if (std::filesystem::is_regular_file(placesDb, entryEc)) {
                        sources.push_back({placesDb, "Firefox", true});
                        ++ffCount;
                    }
                }
            }
        }
    }

    return sources;
}

void BrowserBookmarkIndex::refreshIfNeededLocked() {
    const auto now = std::chrono::steady_clock::now();
    if (m_loadedOnce &&
        std::chrono::duration_cast<std::chrono::seconds>(now - m_lastCheckTime).count() < kStatThrottleSeconds) {
        return;
    }
    m_lastCheckTime = now;

    const auto sources = discoverLocalBookmarkFiles();
    bool anyChanged = !m_loadedOnce || (sources.size() != m_fileMtimes.size());
    std::unordered_map<std::wstring, std::filesystem::file_time_type> nextMtimes;
    nextMtimes.reserve(sources.size());

    std::error_code ec;
    for (const auto& src : sources) {
        const auto mtime = std::filesystem::last_write_time(src.filePath, ec);
        if (ec) {
            ec.clear();
            continue;
        }
        const std::wstring key = src.filePath.wstring();
        nextMtimes.emplace(key, mtime);
        const auto prev = m_fileMtimes.find(key);
        if (prev == m_fileMtimes.end() || prev->second != mtime) {
            anyChanged = true;
        }
    }

    if (!anyChanged) return;

    std::vector<BookmarkEntry> fresh;
    fresh.reserve(512);
    std::unordered_set<std::string> seenFirefoxUrls;
    for (const auto& src : sources) {
        if (fresh.size() >= kMaxTotalBookmarks) break;
        const auto sz = std::filesystem::file_size(src.filePath, ec);
        const size_t maxBytes = src.isFirefoxSqlite ? kMaxFirefoxDbBytes : kMaxBookmarkFileBytes;
        if (ec || sz == 0 || sz > maxBytes) {
            ec.clear();
            continue;
        }
        if (src.isFirefoxSqlite) {
            if (seenFirefoxUrls.empty() && !fresh.empty()) {
                seenFirefoxUrls.reserve(fresh.size() + 256);
                for (const auto& existing : fresh) {
                    std::string k = toLowerAscii(existing.browserSource);
                    k.push_back('\n');
                    k.append(existing.urlLower);
                    seenFirefoxUrls.insert(std::move(k));
                }
            }
            loadFirefoxPlacesBookmarks(
                src.filePath, src.browserName, seenFirefoxUrls, fresh, kMaxTotalBookmarks);
            continue;
        }
        std::ifstream ifs(src.filePath, std::ios::binary);
        if (!ifs) continue;
        try {
            auto parsed = nlohmann::json::parse(ifs, nullptr, false);
            if (!parsed.is_discarded()) {
                parseChromiumBookmarkJson(parsed, src.browserName, fresh, kMaxTotalBookmarks);
            }
        } catch (...) {
            // 忽略单个损坏或正在写入的浏览器书签文件，绝不崩溃
        }
    }

    m_entries = std::move(fresh);
    m_fileMtimes = std::move(nextMtimes);
    m_loadedOnce = true;
}

namespace {

std::string normalizeBookmarkFolderPathLower(std::string_view raw) {
    std::string out;
    out.reserve(raw.size());
    size_t i = 0;
    while (i < raw.size()) {
        size_t j = i;
        while (j < raw.size() && raw[j] != '/' && raw[j] != '\\') {
            ++j;
        }
        const std::string_view seg = trimView(raw.substr(i, j - i));
        if (!seg.empty()) {
            if (!out.empty()) out.push_back('/');
            for (unsigned char ch : seg) {
                const char c = static_cast<char>(ch);
                out.push_back((c >= 'A' && c <= 'Z') ? static_cast<char>(c + ('a' - 'A')) : c);
            }
        }
        i = (j < raw.size()) ? (j + 1) : j;
    }
    return out;
}

bool bookmarkFolderMatchesRule(std::string_view entryFolderLower, std::string_view ruleFolderLower) noexcept {
    if (entryFolderLower.empty() || ruleFolderLower.empty()) return false;
    if (entryFolderLower == ruleFolderLower) return true;
    // 前缀匹配（排除某目录及其所有子目录，如 "工作" 命中 "工作/项目A"，不误伤 "工作日"）
    if (entryFolderLower.size() > ruleFolderLower.size() &&
        entryFolderLower.starts_with(ruleFolderLower) &&
        entryFolderLower[ruleFolderLower.size()] == '/') {
        return true;
    }
    // 任意嵌套子段边界匹配（如 "临时" 命中 "收藏夹栏/临时" 与 "收藏夹栏/临时/草稿"，不误伤 "临时工"）
    size_t pos = 0;
    while ((pos = entryFolderLower.find(ruleFolderLower, pos)) != std::string_view::npos) {
        const bool leftOk = (pos == 0 || entryFolderLower[pos - 1] == '/');
        const size_t endPos = pos + ruleFolderLower.size();
        const bool rightOk = (endPos == entryFolderLower.size() || entryFolderLower[endPos] == '/');
        if (leftOk && rightOk) return true;
        pos += 1;
    }
    return false;
}

}  // namespace

bool BrowserBookmarkIndex::isEntryExcluded(
    const BookmarkEntry& entry,
    const BookmarkFilterConfig& filter) {
    if (filter.excludedBrowsers.empty() && filter.excludedFolders.empty()) {
        return false;
    }
    const std::string browserLower = toLowerAscii(entry.browserSource);
    for (const auto& exBrowser : filter.excludedBrowsers) {
        const std::string exLow = toLowerAscii(trimView(exBrowser));
        if (!exLow.empty() && exLow == browserLower) {
            return true;
        }
    }
    if (!filter.excludedFolders.empty() && !entry.folderPath.empty()) {
        const std::string normEntryFolder = normalizeBookmarkFolderPathLower(entry.folderPath);
        for (const auto& rawRule : filter.excludedFolders) {
            const std::string_view trimmed = trimView(rawRule);
            if (trimmed.empty()) continue;
            const size_t colonPos = trimmed.find(':');
            if (colonPos != std::string_view::npos && colonPos > 0 && colonPos + 1 < trimmed.size()) {
                const std::string ruleBrowser = toLowerAscii(trimView(trimmed.substr(0, colonPos)));
                const std::string ruleFolder = normalizeBookmarkFolderPathLower(trimmed.substr(colonPos + 1));
                if (!ruleBrowser.empty() && ruleBrowser == browserLower &&
                    bookmarkFolderMatchesRule(normEntryFolder, ruleFolder)) {
                    return true;
                }
            } else {
                const std::string ruleFolder = normalizeBookmarkFolderPathLower(trimmed);
                if (bookmarkFolderMatchesRule(normEntryFolder, ruleFolder)) {
                    return true;
                }
            }
        }
    }
    return false;
}

nlohmann::json BrowserBookmarkIndex::searchEntriesToJson(
    const std::vector<BookmarkEntry>& entries,
    std::string_view query,
    size_t limit,
    int minScore,
    const BookmarkFilterConfig* filter) {
    const auto terms = splitTermsLower(query);
    const size_t cap = limit == 0 ? 50u : (std::min<size_t>)(limit, 200u);

    struct ScoredBookmark {
        const BookmarkEntry* entry;
        int score;
    };
    std::vector<ScoredBookmark> hits;
    hits.reserve((std::min<size_t>)(entries.size(), 256u));

    for (const auto& item : entries) {
        if (filter && isEntryExcluded(item, *filter)) {
            continue;
        }
        if (terms.empty()) {
            hits.push_back({&item, 50});
            continue;
        }

        int totalScore = 0;
        bool allMatched = true;
        for (const auto& term : terms) {
            const std::string termCompact = text_match::compactAlphaNumLower(term);
            int termScore = 0;

            if (item.titleLower == term) {
                termScore = 130;
            } else if (item.titleLower.starts_with(term)) {
                termScore = 105;
            } else if (!item.titleAcronymLower.empty() && item.titleAcronymLower == term) {
                // 拼音首字母或英文词首全命中（如 blbl -> 哔哩哔哩、zh -> 知乎）
                termScore = 98;
            } else if (!termCompact.empty() && text_match::isPureAscii(termCompact)) {
                const auto wb = text_match::matchWordBoundaryPrefix(item.titleWordsLower, termCompact);
                if (wb.matched) {
                    termScore = (wb.contiguous && (wb.coversAllWords || wb.fullLastWord)) ? 92 : 82;
                }
            }

            if (termScore < 80 && item.titleLower.find(term) != std::string::npos) {
                termScore = 80;
            }
            if (termScore < 74 && !item.titleAcronymLower.empty()) {
                if (item.titleAcronymLower.starts_with(term)) {
                    termScore = 74;
                } else if (term.size() >= 2 && item.titleAcronymLower.find(term) != std::string::npos) {
                    termScore = 62;
                }
            }
            if (termScore < 72 && !item.hostLower.empty() && item.hostLower.find(term) != std::string::npos) {
                termScore = 72;
            }
            if (termScore < 58 && item.urlLower.find(term) != std::string::npos) {
                termScore = 58;
            }
            if (termScore < 42) {
                if (item.folderLower.find(term) != std::string::npos) {
                    termScore = 42;
                } else if (term.size() >= 2 && !item.folderAcronymLower.empty() &&
                           item.folderAcronymLower.find(term) != std::string::npos) {
                    termScore = 38;
                }
            }

            if (termScore == 0) {
                allMatched = false;
                break;
            }
            totalScore += termScore;
        }

        if (allMatched && totalScore >= minScore) {
            hits.push_back({&item, totalScore});
        }
    }

    std::stable_sort(hits.begin(), hits.end(), [](const ScoredBookmark& a, const ScoredBookmark& b) {
        if (a.score != b.score) return a.score > b.score;
        return a.entry->dateAddedMicros > b.entry->dateAddedMicros;
    });

    // 过滤完成后再按 URL 输出去重：既防止同 URL 跨浏览器刷屏，又确保排除 Edge 后 Chrome 同 URL 书签自动接棒呈现
    nlohmann::json arr = nlohmann::json::array();
    std::unordered_set<std::string> emittedUrls;
    emittedUrls.reserve((std::min<size_t>)(hits.size(), cap));
    for (const auto& hit : hits) {
        if (arr.size() >= cap) break;
        const auto& e = *hit.entry;
        if (!emittedUrls.insert(e.urlLower).second) continue;
        // Chromium WebKit 1601 微秒 * 10 = Windows FILETIME 100ns 刻度，天然兼容前端时间格式化器
        const uint64_t fileTime = e.dateAddedMicros > 0 ? e.dateAddedMicros * 10u : 0u;
        arr.push_back({
            {"name", e.title},
            {"path", e.url},
            {"isDirectory", false},
            {"resultType", "bookmark"},
            {"browserSource", e.browserSource},
            {"bookmarkFolder", e.folderPath},
            {"creationTime", fileTime},
            {"lastWriteTime", fileTime},
            {"matchRank", hit.score}
        });
    }
    return arr;
}

nlohmann::json BrowserBookmarkIndex::searchLocalBookmarks(
    std::string_view query,
    size_t limit,
    int minScore,
    const BookmarkFilterConfig* filter) {
    std::lock_guard<std::mutex> lock(m_mutex);
    refreshIfNeededLocked();
    return searchEntriesToJson(m_entries, query, limit, minScore, filter);
}

std::vector<DiscoveredBrowserSummary> BrowserBookmarkIndex::getDiscoveredBrowsersSummary() {
    std::lock_guard<std::mutex> lock(m_mutex);
    refreshIfNeededLocked();
    std::unordered_map<std::string, size_t> counts;
    for (const auto& item : m_entries) {
        if (!item.browserSource.empty()) {
            counts[item.browserSource] += 1;
        }
    }
    std::vector<DiscoveredBrowserSummary> out;
    out.reserve(counts.size());
    for (const auto& [browser, cnt] : counts) {
        out.push_back({browser, cnt});
    }
    std::sort(out.begin(), out.end(), [](const DiscoveredBrowserSummary& a, const DiscoveredBrowserSummary& b) {
        if (a.count != b.count) return a.count > b.count;
        return a.browser < b.browser;
    });
    return out;
}

void BrowserBookmarkIndex::clearCache() {
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_entries.clear();
        m_entries.shrink_to_fit();
        m_fileMtimes.clear();
        m_loadedOnce = false;
    }
    {
        std::lock_guard<std::mutex> flock(m_faviconMutex);
        m_faviconCache.clear();
    }
}

namespace {

const char* detectImageMimeFromBytes(const uint8_t* data, size_t size) noexcept {
    if (!data || size < 4) return nullptr;
    if (size >= 8 && data[0] == 0x89 && data[1] == 'P' && data[2] == 'N' && data[3] == 'G') {
        return "image/png";
    }
    if (size >= 12 && data[0] == 'R' && data[1] == 'I' && data[2] == 'F' && data[3] == 'F' &&
        data[8] == 'W' && data[9] == 'E' && data[10] == 'B' && data[11] == 'P') {
        return "image/webp";
    }
    if (data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF) {
        return "image/jpeg";
    }
    if (data[0] == 0x00 && data[1] == 0x00 && data[2] == 0x01 && data[3] == 0x00) {
        return "image/x-icon";
    }
    if (size >= 6 && data[0] == 'G' && data[1] == 'I' && data[2] == 'F' && data[3] == '8') {
        return "image/gif";
    }
    return nullptr;
}

std::string queryFaviconBlobFromDb(const std::filesystem::path& dbPath,
                                   const std::string& exactUrl,
                                   const std::vector<std::string>& originPrefixes) {
    const auto& sql = WinSqlite3Api::instance();
    if (!sql.ready) return {};

    auto tryOpen = [&](const char* flags) -> void* {
        void* db = nullptr;
        const std::string uri = buildSqliteFileUri(dbPath, flags);
        if (sql.openV2(uri.c_str(), &db, kSqliteOpenReadonly | kSqliteOpenUri, nullptr) == kSqliteOk && db) {
            return db;
        }
        if (db) sql.close(db);
        return nullptr;
    };

    void* db = tryOpen("mode=ro&nolock=1");
    if (!db) {
        db = tryOpen("mode=ro&immutable=1");
    }
    if (!db) return {};

    struct DbGuard {
        const WinSqlite3Api& api;
        void* handle;
        ~DbGuard() { if (handle) api.close(handle); }
    } dbGuard{sql, db};

    auto runBlobQuery = [&](const char* querySql,
                            const std::string& bind1,
                            const std::string* bind2) -> std::string {
        void* stmt = nullptr;
        if (sql.prepareV2(db, querySql, -1, &stmt, nullptr) != kSqliteOk || !stmt) {
            return {};
        }
        struct StmtGuard {
            const WinSqlite3Api& api;
            void* handle;
            ~StmtGuard() { if (handle) api.finalize(handle); }
        } stmtGuard{sql, stmt};

        sql.bindText(stmt, 1, bind1.c_str(), static_cast<int>(bind1.size()), nullptr);
        if (bind2) {
            sql.bindText(stmt, 2, bind2->c_str(), static_cast<int>(bind2->size()), nullptr);
        }
        if (sql.step(stmt) != kSqliteRow) {
            return {};
        }
        const void* blob = sql.columnBlob(stmt, 0);
        const int blobBytes = sql.columnBytes(stmt, 0);
        if (!blob || blobBytes < 4 || blobBytes > 256 * 1024) {
            return {};
        }
        const auto* bytes = static_cast<const uint8_t*>(blob);
        const char* mime = detectImageMimeFromBytes(bytes, static_cast<size_t>(blobBytes));
        if (!mime) {
            return {};
        }
        std::vector<uint8_t> buf(bytes, bytes + blobBytes);
        return std::string("data:") + mime + ";base64," + tools3000::core::WinUtils::base64Encode(buf);
    };

    // 1. 精确 URL 命中（利用 icon_mapping_page_url_idx 索引，<0.1ms）
    static constexpr const char* kExactSql =
        "SELECT fb.image_data FROM icon_mapping im "
        "JOIN favicon_bitmaps fb ON im.icon_id = fb.icon_id "
        "WHERE im.page_url = ?1 AND fb.image_data IS NOT NULL "
        "ORDER BY CASE WHEN fb.width >= 32 THEN 0 ELSE 1 END, fb.width DESC LIMIT 1";
    if (!exactUrl.empty()) {
        std::string hit = runBlobQuery(kExactSql, exactUrl, nullptr);
        if (!hit.empty()) return hit;
    }

    // 2. Origin / 根域名前缀 B-Tree 范围命中（ASCII '/' + 1 == '0'，纯索引范围扫描 <0.1ms）
    static constexpr const char* kPrefixSql =
        "SELECT fb.image_data FROM icon_mapping im "
        "JOIN favicon_bitmaps fb ON im.icon_id = fb.icon_id "
        "WHERE im.page_url >= ?1 AND im.page_url < ?2 AND fb.image_data IS NOT NULL "
        "ORDER BY CASE WHEN fb.width >= 32 THEN 0 ELSE 1 END, fb.width DESC LIMIT 1";
    for (const auto& prefix : originPrefixes) {
        if (prefix.size() < 10 || prefix.back() != '/') continue;
        std::string upperBound = prefix;
        upperBound.back() = static_cast<char>('/' + 1); // '0'
        std::string hit = runBlobQuery(kPrefixSql, prefix, &upperBound);
        if (!hit.empty()) return hit;
    }
    return {};
}

std::wstring queryAppPathExeForBrowser(const wchar_t* exeName) {
    if (!exeName || !exeName[0]) return {};
    const std::wstring subKey = std::wstring(L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\") + exeName;
    for (HKEY hive : {HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE}) {
        HKEY hKey = nullptr;
        if (RegOpenKeyExW(hive, subKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS || !hKey) {
            continue;
        }
        wchar_t buf[1024]{};
        DWORD bytes = sizeof(buf);
        DWORD type = 0;
        const LONG res = RegQueryValueExW(hKey, nullptr, nullptr, &type,
                                          reinterpret_cast<LPBYTE>(buf), &bytes);
        RegCloseKey(hKey);
        if (res == ERROR_SUCCESS && (type == REG_SZ || type == REG_EXPAND_SZ) && buf[0] != L'\0') {
            std::wstring path(buf);
            if (path.size() >= 2 && path.front() == L'"' && path.back() == L'"') {
                path = path.substr(1, path.size() - 2);
            }
            if (GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES) {
                return path;
            }
        }
    }
    return {};
}

std::string resolveBrowserFallbackNativeIcon(std::string_view browserSource) {
    const std::string lower = toLowerAscii(browserSource);
    const wchar_t* exeName = nullptr;
    if (lower == "chrome") exeName = L"chrome.exe";
    else if (lower == "edge") exeName = L"msedge.exe";
    else if (lower == "brave") exeName = L"brave.exe";
    else if (lower == "vivaldi") exeName = L"vivaldi.exe";
    else if (lower == "firefox") exeName = L"firefox.exe";

    if (exeName) {
        const std::wstring exePath = queryAppPathExeForBrowser(exeName);
        if (!exePath.empty()) {
            return tools3000::core::WinUtils::getFileTypeIconBase64(L".exe", false, exePath);
        }
    }
    return tools3000::core::WinUtils::getFileTypeIconBase64(L".url", false);
}

std::vector<std::string> buildOriginFallbackPrefixes(const std::string& originLower) {
    std::vector<std::string> prefixes;
    if (originLower.empty()) return prefixes;
    prefixes.push_back(originLower);

    // 若为子域名（如 https://zhuanlan.zhihu.com/），补充尝试 https://www.zhihu.com/ 与 https://zhihu.com/
    const size_t schemeEnd = originLower.find("://");
    if (schemeEnd == std::string::npos) return prefixes;
    const std::string scheme = originLower.substr(0, schemeEnd + 3);
    std::string host = originLower.substr(schemeEnd + 3);
    if (!host.empty() && host.back() == '/') host.pop_back();
    const size_t colonPos = host.find(':');
    if (colonPos != std::string::npos) host.resize(colonPos);

    const size_t firstDot = host.find('.');
    if (firstDot != std::string::npos) {
        const std::string parentHost = host.substr(firstDot + 1);
        if (parentHost.find('.') != std::string::npos) {
            if (host.starts_with("www.")) {
                prefixes.push_back(scheme + parentHost + "/");
            } else {
                prefixes.push_back(scheme + "www." + parentHost + "/");
                prefixes.push_back(scheme + parentHost + "/");
            }
        } else if (!host.starts_with("www.")) {
            prefixes.push_back(scheme + "www." + host + "/");
        }
    }
    return prefixes;
}

}  // namespace

std::string BrowserBookmarkIndex::extractOriginLower(std::string_view url) {
    if (!isSafeHttpUrl(url)) return {};
    const size_t schemeEnd = url.find("://");
    if (schemeEnd == std::string_view::npos) return {};
    const size_t hostStart = schemeEnd + 3;
    const size_t pathStart = url.find_first_of("/?#", hostStart);
    const std::string_view originPart = (pathStart == std::string_view::npos)
        ? url
        : url.substr(0, pathStart);
    if (originPart.size() <= hostStart) return {};
    std::string out = toLowerAscii(originPart);
    out.push_back('/');
    return out;
}

std::string BrowserBookmarkIndex::getBookmarkIconBase64(std::string_view url,
                                                        std::string_view browserSource) {
    if (!isSafeHttpUrl(url)) {
        return resolveBrowserFallbackNativeIcon(browserSource);
    }

    const std::string urlStr(url);
    const std::string originLower = extractOriginLower(url);
    const std::string cacheKey = !originLower.empty() ? originLower : toLowerAscii(url);

    {
        std::lock_guard<std::mutex> lock(m_faviconMutex);
        auto it = m_faviconCache.find(cacheKey);
        if (it != m_faviconCache.end()) {
            return it->second;
        }
    }

    const auto sources = discoverLocalBookmarkFiles();
    std::vector<std::filesystem::path> faviconDbs;
    faviconDbs.reserve(sources.size());

    const std::string preferredBrowser = toLowerAscii(browserSource);
    std::error_code ec;
    // 优先检索与该书签归属浏览器一致的 Favicons 库，其次检索其余本机浏览器
    for (int pass = 0; pass < 2; ++pass) {
        for (const auto& src : sources) {
            if (src.isFirefoxSqlite) continue;
            const bool isPreferred = !preferredBrowser.empty() &&
                                     toLowerAscii(src.browserName) == preferredBrowser;
            if ((pass == 0 && !isPreferred) || (pass == 1 && isPreferred)) {
                continue;
            }
            const auto favPath = src.filePath.parent_path() / L"Favicons";
            if (std::filesystem::is_regular_file(favPath, ec)) {
                faviconDbs.push_back(favPath);
            } else {
                ec.clear();
            }
        }
    }

    const auto originPrefixes = buildOriginFallbackPrefixes(originLower);
    std::string iconDataUri;
    for (const auto& dbPath : faviconDbs) {
        iconDataUri = queryFaviconBlobFromDb(dbPath, urlStr, originPrefixes);
        if (!iconDataUri.empty()) {
            break;
        }
    }

    if (iconDataUri.empty()) {
        iconDataUri = resolveBrowserFallbackNativeIcon(browserSource);
    }

    if (!iconDataUri.empty()) {
        std::lock_guard<std::mutex> lock(m_faviconMutex);
        if (m_faviconCache.size() >= kMaxFaviconCacheEntries) {
            m_faviconCache.clear();
        }
        m_faviconCache[cacheKey] = iconDataUri;
    }
    return iconDataUri;
}

}  // namespace tools3000::search
