#include "search/InstalledAppIndex.h"
#include "search/InstalledAppPinyin.h"
#include "search/SearchTextMatcher.h"

#include "common/AtomicFile.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <knownfolders.h>
#include <propidl.h>
#include <shlobj.h>
#include <shobjidl.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cctype>
#include <cwctype>
#include <filesystem>
#include <unordered_set>

namespace tools3000::search {

namespace {

constexpr uint64_t kAppRefreshThrottleMs = 600'000ull;  // 10 分钟 TTL，过期走 SWR 后台静默热更新
constexpr size_t kMaxIndexedApps = 2048;
constexpr int kMaxStartMenuScanDepth = 4;
constexpr int kMaxPortableScanDepth = 2;
constexpr size_t kMaxFrecencyRecords = 2000;
constexpr size_t kMaxFrecencyFileBytes = 4 * 1024 * 1024;
constexpr size_t kMaxAliasesPerApp = 16;

inline constexpr GUID kFolderIdAppsFolder = {
    0x1e87508d, 0x89c2, 0x42f0, {0x8a, 0x7e, 0x64, 0x5a, 0x0f, 0x50, 0xca, 0x58}
};
inline constexpr GUID kBhidEnumItems = {
    0x94f60519, 0x2850, 0x4924, {0xaa, 0x5a, 0xd1, 0x5e, 0x84, 0x86, 0x80, 0x39}
};
inline constexpr PROPERTYKEY kPkeyAppUserModelId = {
    {0x9f4c2855, 0x9f79, 0x4b39, {0xa8, 0xd0, 0xe1, 0xd4, 0x2d, 0xe1, 0xd5, 0xf3}}, 5
};
inline constexpr PROPERTYKEY kPkeyKeywords = {
    {0xf29f85e0, 0x4ff9, 0x1068, {0xab, 0x91, 0x08, 0x00, 0x2b, 0x27, 0xb3, 0xd9}}, 5
};
inline constexpr PROPERTYKEY kPkeyLinkTargetParsingPath = {
    {0xb9b4b3fc, 0x2b51, 0x4a42, {0xb5, 0xd8, 0x32, 0x41, 0x46, 0xaf, 0xcf, 0x25}}, 2
};

struct ScopedComInit {
    HRESULT hr = E_FAIL;
    bool shouldUninit = false;

    ScopedComInit() noexcept {
        hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
        if (SUCCEEDED(hr)) {
            shouldUninit = true;
        } else if (hr == RPC_E_CHANGED_MODE) {
            hr = S_OK;
        }
    }

    ~ScopedComInit() {
        if (shouldUninit) {
            CoUninitialize();
        }
    }

    bool ok() const noexcept { return SUCCEEDED(hr); }
};

std::string trimAsciiCopy(std::string_view sv) {
    return std::string(text_match::trimAsciiView(sv));
}

std::string toLowerAsciiAndUtf8(std::string_view text) {
    return text_match::toLowerAscii(text);
}

std::string normalizePathForDedup(std::string_view rawPath) {
    std::string out = toLowerAsciiAndUtf8(trimAsciiCopy(rawPath));
    for (char& ch : out) {
        if (ch == '/') ch = '\\';
    }
    while (out.size() > 3 && out.back() == '\\') {
        out.pop_back();
    }
    return out;
}

std::string stripKnownAppExtensionLower(std::string_view name) {
    std::string lower = toLowerAsciiAndUtf8(trimAsciiCopy(name));
    static constexpr std::array<std::string_view, 5> kExts = {
        ".lnk", ".exe", ".appref-ms", ".url", ".bat"
    };
    for (const auto ext : kExts) {
        if (lower.size() > ext.size() &&
            lower.compare(lower.size() - ext.size(), ext.size(), ext) == 0) {
            lower.resize(lower.size() - ext.size());
            break;
        }
    }
    return trimAsciiCopy(lower);
}

std::string compactAlphaNumLower(std::string_view lowerText) {
    return text_match::compactAlphaNumLower(lowerText);
}

std::vector<std::string> splitLowerTokens(std::string_view text) {
    std::vector<std::string> tokens;
    std::string cur;
    for (unsigned char ch : text) {
        if (std::isspace(ch)) {
            if (!cur.empty()) {
                tokens.push_back(toLowerAsciiAndUtf8(cur));
                cur.clear();
            }
        } else {
            cur.push_back(static_cast<char>(ch));
        }
    }
    if (!cur.empty()) {
        tokens.push_back(toLowerAsciiAndUtf8(cur));
    }
    return tokens;
}

bool shouldSkipAppNameLower(std::string_view lowerName) noexcept {
    if (lowerName.empty()) return true;
    static constexpr std::array<std::string_view, 21> kNoiseTerms = {
        "uninstall", "uninst", "卸载", "help", "帮助", "readme", "说明",
        "manual", "license", "website", "homepage", "documentation",
        "release notes", "changelog", "repair", "modify", "updater",
        "crashpad", "crashreporter", "vc_redist", "elevate"
    };
    for (const auto term : kNoiseTerms) {
        if (lowerName.find(term) != std::string_view::npos) {
            return true;
        }
    }
    return false;
}

bool shouldSkipPortableExeLower(std::string_view lowerStem) noexcept {
    if (shouldSkipAppNameLower(lowerStem)) return true;
    static constexpr std::array<std::string_view, 7> kPrefixes = {
        "unins", "setup", "install", "update", "crash", "helper", "service"
    };
    for (const auto pfx : kPrefixes) {
        if (lowerStem.starts_with(pfx)) {
            return true;
        }
    }
    return false;
}

bool isGenericWrapperExeLower(std::string_view exeStemLower) noexcept {
    if (exeStemLower.empty()) return true;
    static constexpr std::array<std::string_view, 27> kWrappers = {
        "update", "updater", "squirrel", "launcher", "stub", "setup",
        "install", "installer", "uninstall", "rundll32", "msiexec",
        "wscript", "cscript", "mshta", "javaw", "java", "python", "pythonw",
        "electron", "nw", "conhost", "svchost", "explorer", "helper",
        "service", "agent", "bootstrap"
    };
    for (const auto w : kWrappers) {
        if (exeStemLower == w) return true;
    }
    return exeStemLower.starts_with("unins");
}

bool isGenericDirectoryStopWordLower(std::string_view dirLower) noexcept {
    if (dirLower.size() < 2) return true;
    if (dirLower.starts_with("app-")) return true;
    // 纯版本号目录（如 1.95.0 / v2.3.1 / 2025.2）不作为搜索别名
    if ((dirLower[0] >= '0' && dirLower[0] <= '9') &&
        dirLower.find('.') != std::string_view::npos) {
        return true;
    }
    if (dirLower.size() >= 2 && dirLower[0] == 'v' &&
        (dirLower[1] >= '0' && dirLower[1] <= '9')) {
        return true;
    }
    static constexpr std::array<std::string_view, 47> kStopDirs = {
        "program files", "program files (x86)", "programdata", "windows",
        "system32", "syswow64", "appdata", "local", "roaming", "programs",
        "common files", "users", "public", "desktop", "downloads", "documents",
        "soft", "software", "apps", "app", "tools", "tool", "utils",
        "bin", "bin64", "bin32", "application", "applications", "current",
        "resources", "release", "dist", "output", "build", "x64", "x86",
        "win64", "win32", "amd64", "arm64", "64bit", "32bit", "client",
        "main", "core", "runtime", "microsoft"
    };
    for (const auto s : kStopDirs) {
        if (dirLower == s) return true;
    }
    return false;
}

bool isGenericAumidSegmentLower(std::string_view seg) noexcept {
    if (seg.size() < 2) return true;
    static constexpr std::array<std::string_view, 14> kGeneric = {
        "app", "application", "microsoft", "windows", "desktop", "client",
        "launcher", "main", "default", "autogenerated", "windowsapps",
        "inc", "corp", "com"
    };
    for (const auto g : kGeneric) {
        if (seg == g) return true;
    }
    return false;
}

std::wstring stripWrappingQuotes(std::wstring_view raw) {
    while (!raw.empty() && (raw.front() == L' ' || raw.front() == L'\t')) {
        raw.remove_prefix(1);
    }
    while (!raw.empty() && (raw.back() == L' ' || raw.back() == L'\t' || raw.back() == L'\0')) {
        raw.remove_suffix(1);
    }
    if (raw.size() >= 2 && raw.front() == L'"' && raw.back() == L'"') {
        raw.remove_prefix(1);
        raw.remove_suffix(1);
    }
    return std::wstring(raw);
}

std::wstring expandEnvWide(const std::wstring& input) {
    if (input.find(L'%') == std::wstring::npos) {
        return input;
    }
    constexpr DWORD kBufSize = 4096;
    std::vector<wchar_t> buf(kBufSize, L'\0');
    const DWORD written = ExpandEnvironmentStringsW(input.c_str(), buf.data(), kBufSize);
    if (written == 0 || written > kBufSize) {
        return input;
    }
    return std::wstring(buf.data(), static_cast<size_t>(written - 1));
}

bool fileExistsWide(const std::wstring& wpath) noexcept {
    if (wpath.empty()) return false;
    const DWORD attrs = GetFileAttributesW(wpath.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0;
}

bool isLocalDrivePathWide(std::wstring_view wpath) noexcept {
    return wpath.size() >= 3 &&
           ((wpath[0] >= L'A' && wpath[0] <= L'Z') || (wpath[0] >= L'a' && wpath[0] <= L'z')) &&
           wpath[1] == L':' &&
           (wpath[2] == L'\\' || wpath[2] == L'/');
}

int64_t currentEpochMs() noexcept {
    return std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::system_clock::now().time_since_epoch()).count();
}

using app_pinyin::PinyinBuildComponents;
using app_pinyin::buildPinyinComponents;

void pushUniqueAlias(InstalledAppEntry& entry, std::string_view rawAlias) {
    if (entry.aliasesLower.size() >= kMaxAliasesPerApp) return;
    std::string cleaned = stripKnownAppExtensionLower(rawAlias);
    if (cleaned.size() < 2 || cleaned.size() > 64) return;
    if (cleaned == entry.stemLower || cleaned == entry.nameLower) return;
    if (shouldSkipAppNameLower(cleaned)) return;
    for (const auto& existing : entry.aliasesLower) {
        if (existing == cleaned) return;
    }
    entry.aliasesLower.push_back(std::move(cleaned));
}

void extractTargetPathAliases(std::string_view targetUtf8, std::vector<std::string>& outAliases) {
    if (targetUtf8.empty()) return;
    const std::filesystem::path targetPath = tools3000::core::WinUtils::utf8ToPath(std::string(targetUtf8));
    const std::string exeStem = toLowerAsciiAndUtf8(tools3000::core::WinUtils::pathToUtf8(targetPath.stem()));
    if (!exeStem.empty() && !isGenericWrapperExeLower(exeStem)) {
        outAliases.push_back(exeStem);
    }

    // 提取有意义的安装目录名（如 "Microsoft VS Code"）；若父目录为 bin/Application/版本号则向上追溯一层
    std::filesystem::path curDir = targetPath.parent_path();
    for (int hop = 0; hop < 2 && !curDir.empty(); ++hop) {
        const std::string dirName = toLowerAsciiAndUtf8(
            tools3000::core::WinUtils::pathToUtf8(curDir.filename()));
        if (dirName.empty()) break;
        if (!isGenericDirectoryStopWordLower(dirName)) {
            outAliases.push_back(dirName);
            break;
        }
        curDir = curDir.parent_path();
    }
}

void extractSquirrelProcessStartAlias(std::wstring_view args, std::vector<std::string>& outAliases) {
    if (args.empty()) return;
    std::wstring lower(args);
    for (wchar_t& ch : lower) {
        if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
    }
    const size_t pos = lower.find(L"--processstart");
    if (pos == std::wstring::npos) return;
    size_t i = pos + 14;
    while (i < args.size() && (args[i] == L' ' || args[i] == L'=' || args[i] == L'"')) ++i;
    const size_t start = i;
    while (i < args.size() && args[i] != L' ' && args[i] != L'"') ++i;
    if (i <= start) return;
    const std::filesystem::path procPath(args.substr(start, i - start));
    const std::string stem = toLowerAsciiAndUtf8(tools3000::core::WinUtils::pathToUtf8(procPath.stem()));
    if (!stem.empty() && !isGenericWrapperExeLower(stem)) {
        outAliases.push_back(stem);
    }
}

void extractAumidAliases(std::string_view aumidUtf8, std::vector<std::string>& outAliases) {
    const std::string_view trimmed = text_match::trimAsciiView(aumidUtf8);
    if (trimmed.empty()) return;
    const std::string lower = toLowerAsciiAndUtf8(trimmed);
    if (lower.starts_with("microsoft.autogenerated.") || lower.starts_with("{")) {
        return;
    }

    auto processPart = [&](std::string_view part) {
        if (part.empty()) return;
        // 剥离 MSIX/UWP 发布者哈希后缀（如 Microsoft.WindowsTerminal_8wekyb3d8bbwe）
        const size_t underscorePos = part.rfind('_');
        if (underscorePos != std::string_view::npos && part.size() - underscorePos >= 10) {
            part = part.substr(0, underscorePos);
        }
        // 按点分段提取有意义组件（保留大小写以支持后续驼峰分词，如 VisualStudioCode）
        size_t start = 0;
        while (start < part.size()) {
            size_t dot = part.find('.', start);
            if (dot == std::string_view::npos) dot = part.size();
            const std::string_view seg = part.substr(start, dot - start);
            const std::string segLower = toLowerAsciiAndUtf8(seg);
            if (!isGenericAumidSegmentLower(segLower) && segLower.size() <= 48) {
                // 若为驼峰写法（如 VisualStudioCode / WindowsTerminal），拆为空格词组以便词边界和全词匹配
                const auto words = text_match::extractBoundaryWordsLower(seg);
                if (words.size() >= 2) {
                    std::string spaced;
                    for (size_t wi = 0; wi < words.size(); ++wi) {
                        if (wi > 0) spaced.push_back(' ');
                        spaced += words[wi];
                    }
                    outAliases.push_back(std::move(spaced));
                }
                outAliases.push_back(segLower);
            }
            start = (dot < part.size()) ? (dot + 1) : part.size();
        }
    };

    const size_t bangPos = trimmed.find('!');
    if (bangPos != std::string_view::npos) {
        processPart(trimmed.substr(0, bangPos));
        processPart(trimmed.substr(bangPos + 1));
    } else {
        processPart(trimmed);
    }
}

struct CuratedAliasRule {
    std::array<std::string_view, 4> matchAny;
    std::array<std::string_view, 4> addAliases;
};

/// 极精简跨语种/行业习惯简称映射：仅当目标应用真实存在于本机时附加，绝不凭空生成虚拟条目
void appendCuratedAliasesInternal(InstalledAppEntry& entry) {
    static constexpr std::array<CuratedAliasRule, 35> kRules = {{
        {{"visual studio code", "microsoft vs code", "code"}, {"vscode", "vs code", "code"}},
        {{"microsoft edge", "msedge"}, {"edge", "msedge"}},
        {{"google chrome", "chrome"}, {"chrome"}},
        {{"windows terminal", "windowsterminal", "wt"}, {"wt", "terminal", "终端"}},
        {{"microsoft store", "windowsstore"}, {"微软商店", "应用商店"}},
        {{"时钟", "闹钟和时钟", "windowsalarms"}, {"clock", "alarm", "时钟", "闹钟"}},
        {{"pwsh"}, {"powershell"}},
        {{"微信", "wechat", "weixin"}, {"wechat", "weixin", "wx", "微信"}},
        {{"企业微信", "wxwork", "wecom"}, {"wecom", "wxwork", "qywx"}},
        {{"钉钉", "dingtalk"}, {"dingtalk", "dd", "钉钉"}},
        {{"飞书", "feishu", "lark"}, {"feishu", "lark", "fs", "飞书"}},
        {{"photoshop"}, {"ps", "photoshop"}},
        {{"premiere"}, {"pr", "premiere"}},
        {{"after effects"}, {"ae", "after effects"}},
        {{"illustrator"}, {"ai", "illustrator"}},
        {{"powerpoint", "powerpnt"}, {"ppt", "powerpoint"}},
        {{"microsoft word", "winword"}, {"word"}},
        {{"microsoft excel", "excel"}, {"excel"}},
        {{"notepad++"}, {"npp", "notepad++"}},
        {{"记事本", "notepad"}, {"notepad", "记事本", "jsb"}},
        {{"计算器", "calculator", "windowscalculator"}, {"calc", "calculator", "计算器", "jsq"}},
        {{"画图", "mspaint", "paint"}, {"mspaint", "paint", "画图", "ht"}},
        {{"截图工具", "snipping tool", "screensketch"}, {"snipping", "截图"}},
        {{"远程桌面连接", "remote desktop connection", "mstsc"}, {"mstsc", "rdp", "远程桌面"}},
        {{"intellij idea", "idea64"}, {"idea", "intellij"}},
        {{"pycharm", "pycharm64"}, {"pycharm"}},
        {{"webstorm", "webstorm64"}, {"webstorm"}},
        {{"android studio", "studio64"}, {"android studio"}},
        {{"7-zip", "7zfm"}, {"7z", "7zip"}},
        {{"哔哩哔哩", "bilibili"}, {"bilibili", "blbl", "b站"}},
        {{"网易云音乐", "cloudmusic"}, {"cloudmusic", "wyy", "netease"}},
        {{"qq音乐", "qqmusic"}, {"qqmusic", "qqyy"}},
        {{"telegram"}, {"tg", "telegram"}},
        {{"obs studio", "obs64"}, {"obs"}},
        {{"日历", "windowscommunicationsapps"}, {"calendar", "日历"}}
    }};

    auto entryHasToken = [&](std::string_view needle) -> bool {
        if (needle.empty()) return false;
        if (entry.stemLower == needle) return true;
        // 短词（<= 4 字节，如 "code"/"wt"）要求精确命中 stem 或 alias，避免误匹配无关软件
        if (needle.size() <= 4) {
            for (const auto& a : entry.aliasesLower) {
                if (a == needle) return true;
            }
            return false;
        }
        if (entry.stemLower.find(needle) != std::string::npos) return true;
        for (const auto& a : entry.aliasesLower) {
            if (a == needle || a.find(needle) != std::string::npos) return true;
        }
        return false;
    };

    for (const auto& rule : kRules) {
        bool hit = false;
        for (const auto m : rule.matchAny) {
            if (!m.empty() && entryHasToken(m)) {
                hit = true;
                break;
            }
        }
        if (hit) {
            for (const auto a : rule.addAliases) {
                if (!a.empty()) {
                    pushUniqueAlias(entry, a);
                }
            }
        }
    }
}

void mergeAliasesIntoEntry(
    InstalledAppEntry& existing,
    const std::string& targetPathLower,
    const std::vector<std::string>& extraAliases) {
    if (existing.targetPathLower.empty() && !targetPathLower.empty()) {
        existing.targetPathLower = targetPathLower;
    }
    for (const auto& a : extraAliases) {
        pushUniqueAlias(existing, a);
    }
    appendCuratedAliasesInternal(existing);
}

void addOrMergeEntry(
    std::vector<InstalledAppEntry>& out,
    std::unordered_map<std::string, size_t>& seenPaths,
    std::unordered_map<std::string, size_t>& seenStems,
    std::unordered_map<std::string, size_t>& seenTargets,
    std::string displayName,
    std::string utf8Path,
    std::string source,
    std::string targetPathUtf8 = {},
    std::vector<std::string> extraAliases = {}) {
    if (displayName.empty() || utf8Path.empty()) {
        return;
    }
    std::string pathLower = normalizePathForDedup(utf8Path);
    if (pathLower.empty()) {
        return;
    }
    std::string stemLower = stripKnownAppExtensionLower(displayName);
    if (stemLower.empty() || shouldSkipAppNameLower(stemLower)) {
        return;
    }

    std::string targetLower = normalizePathForDedup(targetPathUtf8);
    if (!targetPathUtf8.empty()) {
        extractTargetPathAliases(targetPathUtf8, extraAliases);
    }

    // 1. 若同物理路径已索引：仅补充归并元数据，绝不重复建项
    if (auto it = seenPaths.find(pathLower); it != seenPaths.end()) {
        mergeAliasesIntoEntry(out[it->second], targetLower, extraAliases);
        return;
    }

    // 2. 若目标可执行文件非通用包装器且已存在同名/同目标应用：跨源（StartMenu / AppsFolder / AppPaths）无损归并元数据
    bool targetUsableForMerge = false;
    if (!targetLower.empty()) {
        const std::string targetExeStem = toLowerAsciiAndUtf8(
            tools3000::core::WinUtils::pathToUtf8(
                tools3000::core::WinUtils::utf8ToPath(targetPathUtf8).stem()));
        targetUsableForMerge = !isGenericWrapperExeLower(targetExeStem);
    }

    if (targetUsableForMerge && source != "portable") {
        if (auto it = seenTargets.find(targetLower); it != seenTargets.end()) {
            extraAliases.push_back(stemLower);
            mergeAliasesIntoEntry(out[it->second], targetLower, extraAliases);
            return;
        }
    }

    if (source != "portable") {
        if (auto it = seenStems.find(stemLower); it != seenStems.end()) {
            mergeAliasesIntoEntry(out[it->second], targetLower, extraAliases);
            if (targetUsableForMerge) {
                seenTargets.try_emplace(targetLower, it->second);
            }
            return;
        }
    }

    if (out.size() >= kMaxIndexedApps) {
        return;
    }

    InstalledAppEntry entry = InstalledAppIndex::buildEntryForMatching(
        std::move(displayName),
        std::move(utf8Path),
        std::move(source),
        std::move(targetPathUtf8),
        std::move(extraAliases));

    const size_t idx = out.size();
    seenPaths.emplace(entry.pathLower, idx);
    seenStems.try_emplace(entry.stemLower, idx);
    if (targetUsableForMerge && !entry.targetPathLower.empty()) {
        seenTargets.try_emplace(entry.targetPathLower, idx);
    }
    out.push_back(std::move(entry));
}

struct ShortcutInspector {
    IShellLinkW* shellLink = nullptr;
    IPersistFile* persistFile = nullptr;

    ShortcutInspector() noexcept {
        if (SUCCEEDED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER,
                                       IID_IShellLinkW, reinterpret_cast<void**>(&shellLink))) &&
            shellLink) {
            if (FAILED(shellLink->QueryInterface(IID_IPersistFile,
                                                 reinterpret_cast<void**>(&persistFile)))) {
                persistFile = nullptr;
            }
        }
    }

    ~ShortcutInspector() {
        if (persistFile) persistFile->Release();
        if (shellLink) shellLink->Release();
    }

    void inspect(
        const std::filesystem::path& lnkPath,
        std::string& outTargetUtf8,
        std::vector<std::string>& outAliases) {
        outTargetUtf8.clear();
        if (!shellLink || !persistFile) return;
        if (FAILED(persistFile->Load(lnkPath.c_str(), STGM_READ))) {
            return;
        }

        // 严禁调用 Resolve() 或打开目标 .exe（防断网/SMB 挂起、机械盘随机读与 Defender 扫描尖峰），
        // 仅做纯本地 .lnk 文件头解析，数百条快捷方式总耗时 < 15ms
        wchar_t targetBuf[MAX_PATH * 2] = {};
        if (SUCCEEDED(shellLink->GetPath(targetBuf, static_cast<int>(std::size(targetBuf)),
                                         nullptr, SLGP_RAWPATH)) &&
            targetBuf[0] != L'\0') {
            std::wstring expanded = expandEnvWide(stripWrappingQuotes(targetBuf));
            if (!expanded.empty()) {
                outTargetUtf8 = tools3000::core::WinUtils::wstringToUtf8(expanded);
            }
        }

        wchar_t argsBuf[512] = {};
        if (SUCCEEDED(shellLink->GetArguments(argsBuf, static_cast<int>(std::size(argsBuf)))) &&
            argsBuf[0] != L'\0') {
            extractSquirrelProcessStartAlias(argsBuf, outAliases);
        }

        wchar_t descBuf[256] = {};
        if (SUCCEEDED(shellLink->GetDescription(descBuf, static_cast<int>(std::size(descBuf)))) &&
            descBuf[0] != L'\0') {
            std::string descUtf8 = trimAsciiCopy(tools3000::core::WinUtils::wstringToUtf8(descBuf));
            if (descUtf8.size() >= 2 && descUtf8.size() <= 48 &&
                descUtf8.find("http://") == std::string::npos &&
                descUtf8.find("https://") == std::string::npos) {
                outAliases.push_back(std::move(descUtf8));
            }
        }
    }
};

void scanDirectoryRecursive(
    const std::filesystem::path& root,
    int depth,
    int maxDepth,
    bool portableMode,
    std::string_view sourceName,
    ShortcutInspector* shortcutInspector,
    std::vector<InstalledAppEntry>& out,
    std::unordered_map<std::string, size_t>& seenPaths,
    std::unordered_map<std::string, size_t>& seenStems,
    std::unordered_map<std::string, size_t>& seenTargets) {
    if (depth > maxDepth || out.size() >= kMaxIndexedApps) {
        return;
    }
    std::error_code ec;
    if (!std::filesystem::exists(root, ec) || !std::filesystem::is_directory(root, ec)) {
        return;
    }
    std::filesystem::directory_iterator it(
        root, std::filesystem::directory_options::skip_permission_denied, ec);
    if (ec) {
        return;
    }
    for (const auto& entry : it) {
        if (out.size() >= kMaxIndexedApps) {
            break;
        }
        std::error_code entryEc;
        if (entry.is_symlink(entryEc)) {
            continue;
        }
        if (entry.is_directory(entryEc)) {
            if (depth < maxDepth) {
                scanDirectoryRecursive(
                    entry.path(), depth + 1, maxDepth, portableMode,
                    sourceName, shortcutInspector, out, seenPaths, seenStems, seenTargets);
            }
            continue;
        }
        if (!entry.is_regular_file(entryEc)) {
            continue;
        }
        const std::wstring extLower = tools3000::core::WinUtils::toLower(
            entry.path().extension().wstring());
        const bool allowed = portableMode
            ? (extLower == L".exe" || extLower == L".lnk")
            : (extLower == L".lnk" || extLower == L".appref-ms" || extLower == L".url");
        if (!allowed) {
            continue;
        }
        const std::string displayName = tools3000::core::WinUtils::pathToUtf8(entry.path().stem());
        const std::string stemLower = toLowerAsciiAndUtf8(displayName);
        if (portableMode && extLower == L".exe" && shouldSkipPortableExeLower(stemLower)) {
            continue;
        }
        const std::string utf8Path = tools3000::core::WinUtils::pathToUtf8(entry.path());
        std::string targetUtf8;
        std::vector<std::string> extraAliases;
        if (extLower == L".lnk" && shortcutInspector) {
            shortcutInspector->inspect(entry.path(), targetUtf8, extraAliases);
        } else if (extLower == L".exe") {
            targetUtf8 = utf8Path;
        }
        addOrMergeEntry(
            out, seenPaths, seenStems, seenTargets,
            displayName, utf8Path, std::string(sourceName),
            std::move(targetUtf8), std::move(extraAliases));
    }
}

void scanAppPathsHive(
    HKEY rootHive,
    std::vector<InstalledAppEntry>& out,
    std::unordered_map<std::string, size_t>& seenPaths,
    std::unordered_map<std::string, size_t>& seenStems,
    std::unordered_map<std::string, size_t>& seenTargets) {
    HKEY hAppPaths = nullptr;
    constexpr const wchar_t* kSubKey = L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths";
    if (RegOpenKeyExW(rootHive, kSubKey, 0, KEY_READ, &hAppPaths) != ERROR_SUCCESS || !hAppPaths) {
        return;
    }
    struct KeyGuard {
        HKEY handle;
        ~KeyGuard() { if (handle) RegCloseKey(handle); }
    } rootGuard{hAppPaths};

    wchar_t subKeyName[260] = {};
    for (DWORD idx = 0; out.size() < kMaxIndexedApps; ++idx) {
        DWORD nameLen = static_cast<DWORD>(std::size(subKeyName));
        const LONG enumRes = RegEnumKeyExW(
            hAppPaths, idx, subKeyName, &nameLen, nullptr, nullptr, nullptr, nullptr);
        if (enumRes == ERROR_NO_MORE_ITEMS) {
            break;
        }
        if (enumRes != ERROR_SUCCESS || nameLen == 0) {
            continue;
        }
        HKEY hSub = nullptr;
        if (RegOpenKeyExW(hAppPaths, subKeyName, 0, KEY_READ, &hSub) != ERROR_SUCCESS || !hSub) {
            continue;
        }
        KeyGuard subGuard{hSub};

        DWORD valueType = 0;
        DWORD byteSize = 0;
        if (RegQueryValueExW(hSub, nullptr, nullptr, &valueType, nullptr, &byteSize) != ERROR_SUCCESS ||
            (valueType != REG_SZ && valueType != REG_EXPAND_SZ) ||
            byteSize < sizeof(wchar_t) || byteSize > 8192) {
            continue;
        }
        std::wstring rawBuf(byteSize / sizeof(wchar_t) + 1, L'\0');
        if (RegQueryValueExW(
                hSub, nullptr, nullptr, &valueType,
                reinterpret_cast<LPBYTE>(rawBuf.data()), &byteSize) != ERROR_SUCCESS) {
            continue;
        }
        const size_t nullPos = rawBuf.find(L'\0');
        if (nullPos != std::wstring::npos) {
            rawBuf.resize(nullPos);
        }
        std::wstring targetPath = expandEnvWide(stripWrappingQuotes(rawBuf));
        if (targetPath.empty() || !fileExistsWide(targetPath)) {
            continue;
        }

        const std::filesystem::path targetFsPath(targetPath);
        std::string displayName = tools3000::core::WinUtils::pathToUtf8(
            std::filesystem::path(std::wstring(subKeyName, nameLen)).stem());
        if (displayName.empty()) {
            displayName = tools3000::core::WinUtils::pathToUtf8(targetFsPath.stem());
        }
        const std::string stemLower = toLowerAsciiAndUtf8(displayName);
        if (shouldSkipPortableExeLower(stemLower)) {
            continue;
        }
        const std::string utf8Path = tools3000::core::WinUtils::pathToUtf8(targetFsPath);
        addOrMergeEntry(
            out, seenPaths, seenStems, seenTargets,
            std::move(displayName), utf8Path, "app_paths", utf8Path);
    }
}

void appendPropVariantStrings(const PROPVARIANT& pv, std::vector<std::string>& out) {
    if (pv.vt == VT_LPWSTR && pv.pwszVal && pv.pwszVal[0] != L'\0') {
        out.push_back(tools3000::core::WinUtils::wstringToUtf8(pv.pwszVal));
    } else if (pv.vt == (VT_VECTOR | VT_LPWSTR)) {
        const ULONG cap = (std::min<ULONG>)(pv.calpwstr.cElems, 12u);
        for (ULONG i = 0; i < cap; ++i) {
            if (pv.calpwstr.pElems[i] && pv.calpwstr.pElems[i][0] != L'\0') {
                out.push_back(tools3000::core::WinUtils::wstringToUtf8(pv.calpwstr.pElems[i]));
            }
        }
    }
}

struct ScoredApp {
    const InstalledAppEntry* entry = nullptr;
    int score = 0;
    bool exactMatch = false;
};

int scoreAliasMatch(
    std::string_view aliasLower,
    const std::string& fullLower,
    const std::string& fullCompact,
    bool& outExactAlias) {
    outExactAlias = false;
    const std::string aliasCompact = compactAlphaNumLower(aliasLower);
    if (aliasLower == fullLower || (!fullCompact.empty() && aliasCompact == fullCompact)) {
        outExactAlias = (fullCompact.size() >= 2);
        return 925;
    }
    const auto aliasWords = text_match::extractBoundaryWordsLower(aliasLower);
    if (!fullCompact.empty() && text_match::isPureAscii(fullCompact)) {
        const auto wb = text_match::matchWordBoundaryPrefix(aliasWords, fullCompact);
        if (wb.matched) {
            const int wbScore = text_match::scoreWordBoundaryMatch(wb);
            if (wbScore >= 900 && wb.coversAllWords && wb.fullLastWord && wb.matchedWords >= 2) {
                outExactAlias = true;
            }
            return (std::max)(0, wbScore - 15);
        }
        // 支持含中文别名的全拼 / 多音 / 简拼匹配（如 Microsoft Store 别名「微软商店」-> weiruanshangdian）
        if (!text_match::isPureAscii(aliasLower)) {
            const auto py = buildPinyinComponents(aliasLower);
            if (py.hasHanzi) {
                if (fullCompact.size() >= 2 && py.fullLower == fullCompact) {
                    outExactAlias = true;
                    return 910;
                }
                for (const auto& altFull : py.altFullLowers) {
                    if (fullCompact.size() >= 2 && altFull == fullCompact) {
                        outExactAlias = true;
                        return 900;
                    }
                }
                if (fullCompact.size() >= 2 && py.acronymLower == fullCompact) {
                    outExactAlias = true;
                    return 890;
                }
                if (!py.fullLower.empty() && py.fullLower.starts_with(fullCompact)) {
                    return 805;
                }
                for (const auto& altFull : py.altFullLowers) {
                    if (altFull.starts_with(fullCompact)) {
                        return 795;
                    }
                }
                if (fullCompact.size() >= 2 && !py.syllablesLower.empty()) {
                    const auto pyWb = text_match::matchWordBoundaryPrefix(py.syllablesLower, fullCompact);
                    if (pyWb.matched && pyWb.fromFirstWord && pyWb.contiguous) {
                        return 800;
                    }
                }
                if (!py.acronymLower.empty() && py.acronymLower.starts_with(fullCompact)) {
                    return 785;
                }
                if (fullCompact.size() >= 3 && py.fullLower.find(fullCompact) != std::string::npos) {
                    return 695;
                }
            }
        }
    }
    if (aliasLower.starts_with(fullLower) ||
        (!fullCompact.empty() && aliasCompact.starts_with(fullCompact))) {
        return 815;
    }
    if (fullLower.size() >= 3 &&
        (aliasLower.find(fullLower) != std::string_view::npos ||
         (!fullCompact.empty() && aliasCompact.find(fullCompact) != std::string::npos))) {
        return 705;
    }
    return 0;
}

ScoredApp evaluateAppEntry(
    const InstalledAppEntry& entry,
    const std::string& fullLower,
    const std::string& fullCompact,
    const std::vector<std::string>& tokens) {
    ScoredApp best{};
    best.entry = &entry;

    auto consider = [&](int candScore, bool candExact) {
        if (candScore > best.score || (candScore == best.score && candExact && !best.exactMatch)) {
            best.score = candScore;
            best.exactMatch = candExact;
        }
    };

    const std::string stemCompact = compactAlphaNumLower(entry.stemLower);
    const bool asciiQuery = !fullCompact.empty() && text_match::isPureAscii(fullCompact);

    // 1. 主名称直接匹配（排序权重严格递增：原名精确 > 全拼精确 > 简拼精确 > 原名前缀 > 全拼前缀/音节混合 > 简拼前缀 > 原名包含 > 全拼包含 > 简拼包含）
    if (entry.stemLower == fullLower || entry.nameLower == fullLower ||
        (!fullCompact.empty() && stemCompact == fullCompact)) {
        consider(980, true);
    }

    if (asciiQuery && !entry.pinyinFullLower.empty()) {
        if (fullCompact.size() >= 2 && entry.pinyinFullLower == fullCompact) {
            consider(955, true);
        } else {
            for (const auto& altFull : entry.pinyinAltFullLower) {
                if (fullCompact.size() >= 2 && altFull == fullCompact) {
                    consider(945, true);
                    break;
                }
            }
        }
    }

    if (!entry.acronymLower.empty() && entry.acronymLower == fullLower) {
        consider(940, true);
    } else if (asciiQuery && fullCompact.size() >= 2 && !entry.pinyinAltAcronymsLower.empty()) {
        for (const auto& altAcr : entry.pinyinAltAcronymsLower) {
            if (altAcr == fullCompact) {
                consider(930, true);
                break;
            }
        }
    }

    if (asciiQuery && entry.pinyinFullLower.empty()) {
        const auto wb = text_match::matchWordBoundaryPrefix(entry.nameWordsLower, fullCompact);
        if (wb.matched) {
            const int wbScore = text_match::scoreWordBoundaryMatch(wb);
            const bool isFullMultiWordExact =
                wb.coversAllWords && wb.fullLastWord && wb.matchedWords >= 2;
            consider(wbScore, isFullMultiWordExact);
        }
    }

    if (entry.stemLower.starts_with(fullLower) ||
        (!fullCompact.empty() && stemCompact.starts_with(fullCompact))) {
        consider(865, false);
    }

    if (asciiQuery && !entry.pinyinFullLower.empty()) {
        if (entry.pinyinFullLower.starts_with(fullCompact)) {
            consider(840, false);
        } else {
            for (const auto& altFull : entry.pinyinAltFullLower) {
                if (altFull.starts_with(fullCompact)) {
                    consider(830, false);
                    break;
                }
            }
        }

        // 音节词边界混合匹配：支持全拼 + 首字母混合（如 "shiz" / "shizh" / "szhong" / "winanquan"）
        // 以及中段连续整词匹配（如 "闹钟和时钟" 命中 "shizhong"）；
        // 若每词仅消费 1 字符（纯简拼），交由下方简拼梯队 (940/810/670) 计分，严格保证 全拼前缀 (840) > 简拼前缀 (810)。
        if (fullCompact.size() >= 2 && !entry.pinyinSyllablesLower.empty()) {
            const auto pyWb = text_match::matchWordBoundaryPrefix(entry.pinyinSyllablesLower, fullCompact);
            const bool hasMultiCharSyllable = (static_cast<size_t>(pyWb.matchedWords) < fullCompact.size());
            if (pyWb.matched && hasMultiCharSyllable) {
                if (pyWb.coversAllWords && pyWb.fullLastWord) {
                    consider(850, false);
                } else if (pyWb.fromFirstWord && pyWb.contiguous) {
                    consider(835, false);
                } else if (pyWb.contiguous && pyWb.fullLastWord && fullCompact.size() >= 3) {
                    consider(760, false);
                } else if (pyWb.contiguous && fullCompact.size() >= 3) {
                    consider(730, false);
                } else if (pyWb.fromFirstWord && pyWb.skippedWords == 1 && fullCompact.size() >= 4) {
                    consider(700, false);
                }
            }
        }
    }

    if (!entry.acronymLower.empty() && entry.acronymLower.starts_with(fullLower)) {
        consider(810, false);
    } else if (asciiQuery && !entry.pinyinAltAcronymsLower.empty()) {
        for (const auto& altAcr : entry.pinyinAltAcronymsLower) {
            if (altAcr.starts_with(fullCompact)) {
                consider(800, false);
                break;
            }
        }
    }

    if (entry.stemLower.find(fullLower) != std::string::npos ||
        (!fullCompact.empty() && stemCompact.find(fullCompact) != std::string::npos)) {
        consider(735, false);
    }

    if (asciiQuery && fullCompact.size() >= 3 && !entry.pinyinFullLower.empty()) {
        if (entry.pinyinFullLower.find(fullCompact) != std::string::npos) {
            consider(715, false);
        } else {
            for (const auto& altFull : entry.pinyinAltFullLower) {
                if (altFull.find(fullCompact) != std::string::npos) {
                    consider(705, false);
                    break;
                }
            }
        }
    }

    if (fullLower.size() >= 2 &&
        !entry.acronymLower.empty() &&
        entry.acronymLower.find(fullLower) != std::string::npos) {
        consider(670, false);
    }

    // 2. 多源附加别名匹配（目标 exe / 父目录 / AUMID / System.Keywords / ProductName / 跨语种简称）
    for (const auto& alias : entry.aliasesLower) {
        bool aliasExact = false;
        const int aliasScore = scoreAliasMatch(alias, fullLower, fullCompact, aliasExact);
        if (aliasScore > 0) {
            consider(aliasScore, aliasExact);
        }
    }

    // 3. 多词查询（如 "vs code"、"visual code"、"微信 电脑"、"shi zhong"、"windows anquan"）：每词均可命中主名、全拼或任一别名
    if (tokens.size() > 1) {
        bool allMatched = true;
        int tokenScore = 690;
        for (const auto& tok : tokens) {
            const std::string tokCompact = compactAlphaNumLower(tok);
            const bool tokAscii = !tokCompact.empty() && text_match::isPureAscii(tokCompact);
            int tokBest = 0;
            if (entry.stemLower.find(tok) != std::string::npos ||
                (!tokCompact.empty() && stemCompact.find(tokCompact) != std::string::npos)) {
                tokBest = 45;
            } else if (tokAscii && !entry.pinyinFullLower.empty() &&
                       (entry.pinyinFullLower.find(tokCompact) != std::string::npos ||
                        std::any_of(entry.pinyinAltFullLower.begin(), entry.pinyinAltFullLower.end(),
                                    [&](const std::string& alt) {
                                        return alt.find(tokCompact) != std::string::npos;
                                    }))) {
                tokBest = 42;
            } else if (tokAscii && !entry.pinyinSyllablesLower.empty() &&
                       text_match::matchWordBoundaryPrefix(entry.pinyinSyllablesLower, tokCompact).matched) {
                tokBest = 40;
            } else if (!entry.acronymLower.empty() && entry.acronymLower.find(tok) != std::string::npos) {
                tokBest = 35;
            } else if (tokAscii &&
                       text_match::matchWordBoundaryPrefix(entry.nameWordsLower, tokCompact).matched) {
                tokBest = 40;
            } else {
                for (const auto& alias : entry.aliasesLower) {
                    if (alias.find(tok) != std::string::npos) {
                        tokBest = 35;
                        break;
                    }
                    const std::string ac = compactAlphaNumLower(alias);
                    if (!tokCompact.empty() && ac.find(tokCompact) != std::string::npos) {
                        tokBest = 30;
                        break;
                    }
                    if (tokAscii && !text_match::isPureAscii(alias)) {
                        const auto aliasPy = buildPinyinComponents(alias);
                        if (aliasPy.hasHanzi && aliasPy.fullLower.find(tokCompact) != std::string::npos) {
                            tokBest = 32;
                            break;
                        }
                    }
                }
            }
            if (tokBest == 0) {
                allMatched = false;
                break;
            }
            tokenScore += tokBest;
        }
        if (allMatched) {
            consider((std::min)(tokenScore, 930), false);
        }
    }

    if (best.score > 0) {
        if (entry.source == "start_menu") {
            best.score += 20;
        } else if (entry.source == "apps_folder") {
            best.score += 15;
        } else if (entry.source == "app_paths") {
            best.score += 5;
        }
    }
    return best;
}

bool isServiceAppShadowCandidate(const nlohmann::json& item) {
    const std::string path = item.value("path", "");
    if (path.empty()) return false;
    const std::string lower = normalizePathForDedup(path);
    if (lower.starts_with("shell:appsfolder")) {
        return true;
    }
    if (lower.ends_with(".lnk") &&
        (lower.find("\\start menu\\programs\\") != std::string::npos ||
         lower.find("\\microsoft\\windows\\start menu\\") != std::string::npos)) {
        return true;
    }
    return false;
}

bool readWholeFileUtf8Wide(const std::filesystem::path& path, std::string& outContent) {
    outContent.clear();
    HANDLE hFile = CreateFileW(
        path.wstring().c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }
    struct HandleGuard {
        HANDLE h;
        ~HandleGuard() { if (h != INVALID_HANDLE_VALUE) CloseHandle(h); }
    } guard{hFile};

    LARGE_INTEGER fileSize{};
    if (!GetFileSizeEx(hFile, &fileSize) || fileSize.QuadPart <= 0 ||
        static_cast<uint64_t>(fileSize.QuadPart) > kMaxFrecencyFileBytes) {
        return false;
    }
    outContent.resize(static_cast<size_t>(fileSize.QuadPart));
    size_t totalRead = 0;
    while (totalRead < outContent.size()) {
        const DWORD chunk = static_cast<DWORD>(
            (std::min<size_t>)(outContent.size() - totalRead, 64 * 1024));
        DWORD readNow = 0;
        if (!ReadFile(hFile, outContent.data() + totalRead, chunk, &readNow, nullptr) || readNow == 0) {
            break;
        }
        totalRead += readNow;
    }
    outContent.resize(totalRead);
    return !outContent.empty();
}

}  // namespace

RankingProfile parseRankingProfile(std::string_view raw) noexcept {
    const std::string lower = toLowerAsciiAndUtf8(trimAsciiCopy(raw));
    if (lower == "files_first" || lower == "files-first" || lower == "filesfirst") {
        return RankingProfile::FilesFirst;
    }
    if (lower == "launcher_first" || lower == "launcher-first" || lower == "launcherfirst") {
        return RankingProfile::LauncherFirst;
    }
    return RankingProfile::BalancedFrecency;
}

const char* rankingProfileToString(RankingProfile profile) noexcept {
    switch (profile) {
        case RankingProfile::FilesFirst: return "files_first";
        case RankingProfile::LauncherFirst: return "launcher_first";
        case RankingProfile::BalancedFrecency:
        default:
            return "balanced_frecency";
    }
}

std::vector<std::string> defaultResultTypeOrder() {
    return {"app", "command", "folder", "file", "bookmark", "web"};
}

std::vector<std::string> defaultResultTypeOrderForProfile(RankingProfile profile) {
    switch (profile) {
        case RankingProfile::FilesFirst:
            return {"folder", "file", "app", "command", "bookmark", "web"};
        case RankingProfile::LauncherFirst:
            return {"app", "command", "bookmark", "file", "folder", "web"};
        case RankingProfile::BalancedFrecency:
        default:
            return defaultResultTypeOrder();
    }
}

namespace {
bool isKnownResultTypeId(std::string_view id) noexcept {
    return id == "app" || id == "command" || id == "folder" ||
           id == "file" || id == "bookmark" || id == "web";
}
}  // namespace

std::vector<std::string> normalizeResultTypeOrder(const nlohmann::json& raw) {
    const auto defaults = defaultResultTypeOrder();
    std::vector<std::string> out;
    out.reserve(defaults.size());
    std::unordered_set<std::string> seen;
    if (raw.is_array()) {
        for (const auto& item : raw) {
            if (!item.is_string()) continue;
            std::string id = toLowerAsciiAndUtf8(trimAsciiCopy(item.get_ref<const std::string&>()));
            if (isKnownResultTypeId(id) && seen.insert(id).second) {
                out.push_back(std::move(id));
            }
        }
    }
    for (const auto& defId : defaults) {
        if (seen.insert(defId).second) {
            out.push_back(defId);
        }
    }
    return out;
}

std::vector<std::string> normalizeDisabledResultTypes(const nlohmann::json& raw) {
    std::vector<std::string> out;
    std::unordered_set<std::string> seen;
    if (raw.is_array()) {
        for (const auto& item : raw) {
            if (!item.is_string()) continue;
            std::string id = toLowerAsciiAndUtf8(trimAsciiCopy(item.get_ref<const std::string&>()));
            if (isKnownResultTypeId(id) && seen.insert(id).second) {
                out.push_back(std::move(id));
            }
        }
    }
    return out;
}

InstalledAppIndex& InstalledAppIndex::instance() {
    static InstalledAppIndex inst;
    return inst;
}

AppQueryParseResult InstalledAppIndex::parseAppQuery(std::string_view rawQuery) {
    AppQueryParseResult result{};
    const std::string trimmed = trimAsciiCopy(rawQuery);
    const size_t prefixLen = text_match::matchColonPrefixLength(trimmed, "app");
    if (prefixLen > 0) {
        result.isExplicitAppQuery = true;
        result.cleanQuery = trimAsciiCopy(std::string_view(trimmed).substr(prefixLen));
        return result;
    }
    result.cleanQuery = trimmed;
    return result;
}

std::string InstalledAppIndex::buildInitialsAcronym(std::string_view utf8Name) {
    const auto py = buildPinyinComponents(utf8Name);
    if (py.hasHanzi && !py.acronymLower.empty()) {
        return py.acronymLower;
    }
    return text_match::buildInitialsAcronym(utf8Name);
}

std::string InstalledAppIndex::buildFullPinyin(std::string_view utf8Name) {
    return buildPinyinComponents(utf8Name).fullLower;
}

InstalledAppEntry InstalledAppIndex::buildEntryForMatching(
    std::string displayName,
    std::string utf8Path,
    std::string source,
    std::string targetPath,
    std::vector<std::string> extraAliases) {
    InstalledAppEntry entry;
    entry.name = std::move(displayName);
    entry.path = std::move(utf8Path);
    entry.source = std::move(source);
    entry.nameLower = toLowerAsciiAndUtf8(entry.name);
    entry.stemLower = stripKnownAppExtensionLower(entry.name);
    entry.nameWordsLower = text_match::extractBoundaryWordsLower(entry.name);
    entry.acronymLower = text_match::buildInitialsAcronymFromWords(entry.nameWordsLower);
    {
        auto py = buildPinyinComponents(entry.name);
        if (py.hasHanzi) {
            if (!py.acronymLower.empty()) {
                entry.acronymLower = std::move(py.acronymLower);
            }
            entry.pinyinFullLower = std::move(py.fullLower);
            entry.pinyinSyllablesLower = std::move(py.syllablesLower);
            entry.pinyinAltFullLower = std::move(py.altFullLowers);
            entry.pinyinAltAcronymsLower = std::move(py.altAcronymsLower);
        }
    }
    entry.pathLower = normalizePathForDedup(entry.path);
    entry.targetPathLower = normalizePathForDedup(targetPath);

    if (!targetPath.empty()) {
        extractTargetPathAliases(targetPath, extraAliases);
    }
    for (const auto& a : extraAliases) {
        pushUniqueAlias(entry, a);
    }
    appendCuratedAliasesInternal(entry);
    return entry;
}

InstalledAppIndex::~InstalledAppIndex() {
    shutdown();
}

void InstalledAppIndex::setPortableAppDirs(std::vector<std::string> dirs) {
    std::vector<std::string> cleaned;
    cleaned.reserve(dirs.size());
    for (auto& dir : dirs) {
        std::string trimmed = trimAsciiCopy(dir);
        if (!trimmed.empty() && cleaned.size() < 32) {
            cleaned.push_back(std::move(trimmed));
        }
    }
    std::lock_guard<std::mutex> lock(m_mutex);
    if (cleaned != m_portableDirs) {
        m_portableDirs = std::move(cleaned);
        ++m_configVersion;
        m_dirty = true;
    }
}

std::vector<std::string> InstalledAppIndex::getPortableAppDirs() const {
    std::lock_guard<std::mutex> lock(m_mutex);
    return m_portableDirs;
}

void InstalledAppIndex::clearCache() {
    std::thread workerToJoin;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        ++m_configVersion;
        if (!m_refreshInFlight && m_refreshWorker.joinable()) {
            workerToJoin = std::move(m_refreshWorker);
        }
        m_entries.clear();
        m_entries.shrink_to_fit();
        m_lastRefreshTickMs = 0;
        m_dirty = true;
    }
    if (workerToJoin.joinable()) {
        workerToJoin.join();
    }
}

void InstalledAppIndex::shutdown() {
    m_shuttingDown.store(true, std::memory_order_release);
    std::thread workerToJoin;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        ++m_configVersion;
        if (m_refreshWorker.joinable()) {
            workerToJoin = std::move(m_refreshWorker);
        }
        m_entries.clear();
        m_entries.shrink_to_fit();
        m_lastRefreshTickMs = 0;
        m_dirty = true;
    }
    if (workerToJoin.joinable()) {
        workerToJoin.join();
    }
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_refreshInFlight = false;
    }
    m_refreshCv.notify_all();
}

std::vector<InstalledAppEntry> InstalledAppIndex::buildFreshEntries(const std::vector<std::string>& portableDirs) {
    ScopedComInit comGuard;

    std::vector<InstalledAppEntry> fresh;
    fresh.reserve(320);
    std::unordered_map<std::string, size_t> seenPaths;
    std::unordered_map<std::string, size_t> seenStems;
    std::unordered_map<std::string, size_t> seenTargets;
    seenPaths.reserve(640);
    seenStems.reserve(640);
    seenTargets.reserve(512);

    scanKnownStartMenuFolders(fresh, seenPaths, seenStems, seenTargets);
    if (comGuard.ok()) {
        scanAppsFolderShell(fresh, seenPaths, seenStems, seenTargets);
    }
    scanAppPathsRegistry(fresh, seenPaths, seenStems, seenTargets);
    scanPortableDirectories(portableDirs, fresh, seenPaths, seenStems, seenTargets);

    fresh.shrink_to_fit();
    return fresh;
}

void InstalledAppIndex::launchAsyncRefreshLocked(
    uint64_t expectedVersion,
    std::vector<std::string> portableDirs) {
    if (m_refreshInFlight || m_shuttingDown.load(std::memory_order_acquire)) {
        return;
    }
    if (m_refreshWorker.joinable()) {
        m_refreshWorker.join();
    }
    const bool isInitialColdLoad = m_entries.empty();
    m_refreshInFlight = true;
    m_refreshWorker = std::thread([this, expectedVersion, isInitialColdLoad, dirs = std::move(portableDirs)]() {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        std::vector<InstalledAppEntry> fresh;
        try {
            if (!m_shuttingDown.load(std::memory_order_acquire)) {
                ScopedComInit comGuard;
                fresh.reserve(320);
                std::unordered_map<std::string, size_t> seenPaths;
                std::unordered_map<std::string, size_t> seenStems;
                std::unordered_map<std::string, size_t> seenTargets;
                seenPaths.reserve(640);
                seenStems.reserve(640);
                seenTargets.reserve(512);

                // Phase 1 (< 25ms)：先扫 Start Menu / App Paths / 便携目录，首次冷加载立即发布快照消灭首字等待
                scanKnownStartMenuFolders(fresh, seenPaths, seenStems, seenTargets);
                scanAppPathsRegistry(fresh, seenPaths, seenStems, seenTargets);
                scanPortableDirectories(dirs, fresh, seenPaths, seenStems, seenTargets);

                if (isInitialColdLoad && !fresh.empty() &&
                    !m_shuttingDown.load(std::memory_order_acquire)) {
                    {
                        std::lock_guard<std::mutex> lock(m_mutex);
                        if (!m_shuttingDown.load(std::memory_order_acquire) &&
                            m_configVersion == expectedVersion &&
                            m_entries.empty()) {
                            m_entries = fresh;
                            m_dirty = false;
                        }
                    }
                    m_refreshCv.notify_all();
                }

                // Phase 2：继续在低优先级后台线程合入 shell:AppsFolder（UWP/Store + 官方 AUMID/Keywords）
                if (comGuard.ok() && !m_shuttingDown.load(std::memory_order_acquire)) {
                    scanAppsFolderShell(fresh, seenPaths, seenStems, seenTargets);
                }
                fresh.shrink_to_fit();
            }
        } catch (...) {
            fresh.clear();
        }
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (!m_shuttingDown.load(std::memory_order_acquire) &&
                m_configVersion == expectedVersion) {
                if (!fresh.empty() || m_entries.empty()) {
                    m_entries = std::move(fresh);
                }
                m_lastRefreshTickMs = GetTickCount64();
                m_dirty = false;
            }
            m_refreshInFlight = false;
        }
        m_refreshCv.notify_all();
    });
}

void InstalledAppIndex::warmupAsync() {
    if (m_shuttingDown.load(std::memory_order_acquire)) {
        return;
    }
    std::lock_guard<std::mutex> lock(m_mutex);
    const uint64_t now = GetTickCount64();
    const bool expired = (m_lastRefreshTickMs == 0 || now < m_lastRefreshTickMs ||
                          (now - m_lastRefreshTickMs) >= kAppRefreshThrottleMs);
    if (!m_dirty && !m_entries.empty() && !expired) {
        return;
    }
    launchAsyncRefreshLocked(m_configVersion, m_portableDirs);
}

void InstalledAppIndex::scanKnownStartMenuFolders(
    std::vector<InstalledAppEntry>& out,
    std::unordered_map<std::string, size_t>& seenPaths,
    std::unordered_map<std::string, size_t>& seenStems,
    std::unordered_map<std::string, size_t>& seenTargets) {
    ShortcutInspector inspector;
    const KNOWNFOLDERID folders[] = {
        FOLDERID_CommonPrograms,
        FOLDERID_Programs
    };
    for (const auto& folderId : folders) {
        PWSTR rawPath = nullptr;
        if (SUCCEEDED(SHGetKnownFolderPath(folderId, 0, nullptr, &rawPath)) && rawPath) {
            const std::filesystem::path dirPath(rawPath);
            CoTaskMemFree(rawPath);
            scanDirectoryRecursive(
                dirPath, 0, kMaxStartMenuScanDepth, false,
                "start_menu", &inspector, out, seenPaths, seenStems, seenTargets);
        }
    }
}

void InstalledAppIndex::scanAppsFolderShell(
    std::vector<InstalledAppEntry>& out,
    std::unordered_map<std::string, size_t>& seenPaths,
    std::unordered_map<std::string, size_t>& seenStems,
    std::unordered_map<std::string, size_t>& seenTargets) {
    IShellItem* appsFolder = nullptr;
    if (FAILED(SHGetKnownFolderItem(
            kFolderIdAppsFolder,
            KF_FLAG_DONT_VERIFY,
            nullptr,
            __uuidof(IShellItem),
            reinterpret_cast<void**>(&appsFolder))) ||
        !appsFolder) {
        return;
    }

    IEnumShellItems* enumItems = nullptr;
    const HRESULT hrEnum = appsFolder->BindToHandler(
        nullptr,
        kBhidEnumItems,
        __uuidof(IEnumShellItems),
        reinterpret_cast<void**>(&enumItems));
    appsFolder->Release();
    if (FAILED(hrEnum) || !enumItems) {
        return;
    }

    IShellItem* item = nullptr;
    ULONG fetched = 0;
    while (enumItems->Next(1, &item, &fetched) == S_OK && item != nullptr) {
        PWSTR rawDisplay = nullptr;
        PWSTR rawParsing = nullptr;
        const HRESULT hrName = item->GetDisplayName(SIGDN_NORMALDISPLAY, &rawDisplay);
        HRESULT hrParse = item->GetDisplayName(SIGDN_PARENTRELATIVEPARSING, &rawParsing);
        if (FAILED(hrParse) || !rawParsing || rawParsing[0] == L'\0') {
            if (rawParsing) {
                CoTaskMemFree(rawParsing);
                rawParsing = nullptr;
            }
            hrParse = item->GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING, &rawParsing);
        }

        std::string aumidUtf8;
        std::string targetUtf8;
        std::vector<std::string> extraAliases;

        IShellItem2* item2 = nullptr;
        if (SUCCEEDED(item->QueryInterface(__uuidof(IShellItem2), reinterpret_cast<void**>(&item2))) && item2) {
            PROPVARIANT pv;
            PropVariantInit(&pv);
            if (SUCCEEDED(item2->GetProperty(kPkeyAppUserModelId, &pv))) {
                if (pv.vt == VT_LPWSTR && pv.pwszVal && pv.pwszVal[0] != L'\0') {
                    aumidUtf8 = tools3000::core::WinUtils::wstringToUtf8(pv.pwszVal);
                }
                PropVariantClear(&pv);
            }
            PropVariantInit(&pv);
            if (SUCCEEDED(item2->GetProperty(kPkeyKeywords, &pv))) {
                appendPropVariantStrings(pv, extraAliases);
                PropVariantClear(&pv);
            }
            PropVariantInit(&pv);
            if (SUCCEEDED(item2->GetProperty(kPkeyLinkTargetParsingPath, &pv))) {
                if (pv.vt == VT_LPWSTR && pv.pwszVal && pv.pwszVal[0] != L'\0') {
                    std::wstring expanded = expandEnvWide(stripWrappingQuotes(pv.pwszVal));
                    if (!expanded.empty()) {
                        targetUtf8 = tools3000::core::WinUtils::wstringToUtf8(expanded);
                    }
                }
                PropVariantClear(&pv);
            }
            item2->Release();
        }

        item->Release();
        item = nullptr;

        std::wstring displayWide = (SUCCEEDED(hrName) && rawDisplay) ? rawDisplay : L"";
        std::wstring parsingWide = (SUCCEEDED(hrParse) && rawParsing) ? rawParsing : L"";
        if (rawDisplay) CoTaskMemFree(rawDisplay);
        if (rawParsing) CoTaskMemFree(rawParsing);

        while (!displayWide.empty() && std::iswspace(displayWide.back())) {
            displayWide.pop_back();
        }
        if (displayWide.empty() || parsingWide.empty()) {
            continue;
        }

        std::string displayName = tools3000::core::WinUtils::wstringToUtf8(displayWide);
        if (!aumidUtf8.empty()) {
            extractAumidAliases(aumidUtf8, extraAliases);
        }

        std::wstring_view appIdView = parsingWide;
        if (appIdView.starts_with(L"::{")) {
            const size_t closePos = appIdView.find(L"}\\");
            if (closePos != std::wstring_view::npos) {
                appIdView = appIdView.substr(closePos + 2);
            }
        }
        if (appIdView.empty()) {
            continue;
        }

        std::string launchPathUtf8;
        if (isLocalDrivePathWide(appIdView) || appIdView.starts_with(L"\\\\")) {
            launchPathUtf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(appIdView));
            if (targetUtf8.empty()) {
                targetUtf8 = launchPathUtf8;
            }
        } else {
            const std::string appIdUtf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(appIdView));
            if (toLowerAsciiAndUtf8(appIdUtf8).starts_with("shell:")) {
                launchPathUtf8 = appIdUtf8;
            } else {
                launchPathUtf8 = "shell:AppsFolder\\" + appIdUtf8;
            }
            if (aumidUtf8.empty()) {
                extractAumidAliases(appIdUtf8, extraAliases);
            }
        }

        addOrMergeEntry(
            out, seenPaths, seenStems, seenTargets,
            std::move(displayName),
            std::move(launchPathUtf8),
            "apps_folder",
            std::move(targetUtf8),
            std::move(extraAliases));
    }
    enumItems->Release();
}

void InstalledAppIndex::scanAppPathsRegistry(
    std::vector<InstalledAppEntry>& out,
    std::unordered_map<std::string, size_t>& seenPaths,
    std::unordered_map<std::string, size_t>& seenStems,
    std::unordered_map<std::string, size_t>& seenTargets) {
    scanAppPathsHive(HKEY_LOCAL_MACHINE, out, seenPaths, seenStems, seenTargets);
    scanAppPathsHive(HKEY_CURRENT_USER, out, seenPaths, seenStems, seenTargets);
}

void InstalledAppIndex::scanPortableDirectories(
    const std::vector<std::string>& dirs,
    std::vector<InstalledAppEntry>& out,
    std::unordered_map<std::string, size_t>& seenPaths,
    std::unordered_map<std::string, size_t>& seenStems,
    std::unordered_map<std::string, size_t>& seenTargets) {
    ShortcutInspector inspector;
    for (const auto& dirUtf8 : dirs) {
        if (dirUtf8.empty() || out.size() >= kMaxIndexedApps) {
            continue;
        }
        const std::filesystem::path dirPath = tools3000::core::WinUtils::utf8ToPath(dirUtf8);
        scanDirectoryRecursive(
            dirPath, 0, kMaxPortableScanDepth, true,
            "portable", &inspector, out, seenPaths, seenStems, seenTargets);
    }
}

void InstalledAppIndex::ensureFreshLocked(std::unique_lock<std::mutex>& lock) {
    const uint64_t now = GetTickCount64();
    const bool expired = (m_lastRefreshTickMs == 0 || now < m_lastRefreshTickMs ||
                          (now - m_lastRefreshTickMs) >= kAppRefreshThrottleMs);

    // 1. 缓存有效：0ms 命中
    if (!m_dirty && !m_entries.empty() && !expired) {
        return;
    }

    // 2. Stale-While-Revalidate (SWR)：已有历史缓存且非配置主动变更脏态 ->
    //    立刻 0ms 返回旧缓存，同时在后台低优先级线程静默热更新，彻底消灭 60s 周期同步卡顿。
    if (!m_dirty && !m_entries.empty()) {
        launchAsyncRefreshLocked(m_configVersion, m_portableDirs);
        return;
    }

    // 3. 若后台预热正好正在跑冷扫描，汇合等待至 Phase 1 (Start Menu < 25ms) 发布或整轮完成即立即返回
    if (m_refreshInFlight) {
        m_refreshCv.wait(lock, [this]() {
            return !m_entries.empty() || !m_refreshInFlight || m_shuttingDown.load(std::memory_order_acquire);
        });
        if (!m_entries.empty() && !m_dirty) {
            return;
        }
    }

    // 4. 首次冷启动或便携目录刚变更：释放锁执行磁盘/注册表扫描，再在版本匹配时原子提交
    const uint64_t expectedVersion = m_configVersion;
    const std::vector<std::string> dirsSnapshot = m_portableDirs;
    lock.unlock();
    auto fresh = buildFreshEntries(dirsSnapshot);
    lock.lock();
    if (m_configVersion == expectedVersion) {
        m_entries = std::move(fresh);
        m_lastRefreshTickMs = GetTickCount64();
        m_dirty = false;
    }
}

nlohmann::json InstalledAppIndex::searchEntriesToJson(
    const std::vector<InstalledAppEntry>& entries,
    std::string_view query,
    size_t limit,
    bool allowEmptyQuery) {
    nlohmann::json out = nlohmann::json::array();
    const std::string trimmed = trimAsciiCopy(query);
    if (trimmed.empty() && !allowEmptyQuery) {
        return out;
    }
    const size_t safeLimit = (std::clamp<size_t>)(limit == 0 ? 30u : limit, 1u, 100u);

    if (trimmed.empty()) {
        std::vector<const InstalledAppEntry*> sorted;
        sorted.reserve(entries.size());
        for (const auto& entry : entries) {
            sorted.push_back(&entry);
        }
        auto sourceOrder = [](const std::string& src) noexcept -> int {
            if (src == "start_menu") return 0;
            if (src == "apps_folder") return 1;
            if (src == "app_paths") return 2;
            return 3;
        };
        std::sort(sorted.begin(), sorted.end(), [&](const InstalledAppEntry* a, const InstalledAppEntry* b) {
            const int oa = sourceOrder(a->source);
            const int ob = sourceOrder(b->source);
            if (oa != ob) return oa < ob;
            return a->nameLower < b->nameLower;
        });
        const size_t take = (std::min)(sorted.size(), safeLimit);
        for (size_t i = 0; i < take; ++i) {
            const auto* entry = sorted[i];
            out.push_back({
                {"name", entry->name},
                {"path", entry->path},
                {"isDirectory", false},
                {"size", 0},
                {"lastWriteTime", 0},
                {"resultType", "app"},
                {"appSource", entry->source},
                {"exactAliasMatch", false},
                {"launcherScore", 500},
                {"matchRank", 500},
                {"dedupStem", entry->stemLower},
                {"runCount", 0},
                {"frecencyScore", 0.0}
            });
        }
        return out;
    }

    const std::string fullLower = toLowerAsciiAndUtf8(trimmed);
    const std::string fullCompact = compactAlphaNumLower(fullLower);
    const auto tokens = splitLowerTokens(trimmed);

    std::vector<ScoredApp> matches;
    matches.reserve(32);
    for (const auto& entry : entries) {
        ScoredApp evaluated = evaluateAppEntry(entry, fullLower, fullCompact, tokens);
        if (evaluated.score > 0) {
            matches.push_back(evaluated);
        }
    }

    std::sort(matches.begin(), matches.end(), [](const ScoredApp& a, const ScoredApp& b) {
        if (a.exactMatch != b.exactMatch) return a.exactMatch > b.exactMatch;
        if (a.score != b.score) return a.score > b.score;
        return a.entry->nameLower < b.entry->nameLower;
    });

    if (matches.size() > safeLimit) {
        matches.resize(safeLimit);
    }

    for (const auto& m : matches) {
        out.push_back({
            {"name", m.entry->name},
            {"path", m.entry->path},
            {"isDirectory", false},
            {"size", 0},
            {"lastWriteTime", 0},
            {"resultType", "app"},
            {"appSource", m.entry->source},
            {"exactAliasMatch", m.exactMatch},
            {"launcherScore", m.score},
            {"matchRank", m.score},
            {"dedupStem", m.entry->stemLower},
            {"runCount", 0},
            {"frecencyScore", 0.0}
        });
    }
    return out;
}

nlohmann::json InstalledAppIndex::searchLocalApps(
    std::string_view query,
    size_t limit,
    bool allowEmptyQuery) {
    const std::string trimmed = trimAsciiCopy(query);
    if (trimmed.empty() && !allowEmptyQuery) {
        return nlohmann::json::array();
    }

    std::unique_lock<std::mutex> lock(m_mutex);
    ensureFreshLocked(lock);
    return searchEntriesToJson(m_entries, query, limit, allowEmptyQuery);
}

// ─────────────────────────────────────────────────────────────────────────────
// LauncherFrecencyStore
// ─────────────────────────────────────────────────────────────────────────────

LauncherFrecencyStore& LauncherFrecencyStore::instance() {
    static LauncherFrecencyStore inst;
    return inst;
}

std::string LauncherFrecencyStore::normalizeKey(std::string_view rawKey) {
    std::string trimmed = trimAsciiCopy(rawKey);
    if (trimmed.empty()) return {};
    std::string lower = toLowerAsciiAndUtf8(trimmed);
    if (lower.starts_with("cmd://") || lower.starts_with("http://") || lower.starts_with("https://")) {
        return lower;
    }
    for (char& ch : lower) {
        if (ch == '/') ch = '\\';
    }
    return lower;
}

double LauncherFrecencyStore::computeScore(const FrecencyRecord& rec, int64_t nowEpochMs) noexcept {
    if (rec.runCount == 0) {
        return 0.0;
    }
    const double cappedCount = static_cast<double>((std::min<uint32_t>)(rec.runCount, 500u));
    const int64_t ageMs = (nowEpochMs > rec.lastRunEpochMs && rec.lastRunEpochMs > 0)
        ? (nowEpochMs - rec.lastRunEpochMs)
        : 0;
    constexpr int64_t kHourMs = 3'600'000ll;
    constexpr int64_t kDayMs = 24ll * kHourMs;
    double recencyBonus = 40.0;
    if (ageMs <= kDayMs) {
        recencyBonus = 500.0;
    } else if (ageMs <= 7ll * kDayMs) {
        recencyBonus = 350.0;
    } else if (ageMs <= 30ll * kDayMs) {
        recencyBonus = 180.0;
    }
    return cappedCount * 100.0 + recencyBonus;
}

std::filesystem::path LauncherFrecencyStore::resolveStoragePathLocked() const {
    if (!m_customStoragePath.empty()) {
        return m_customStoragePath;
    }
    return tools3000::core::WinUtils::getAppDataDirectory() / L"launcher_frecency.json";
}

void LauncherFrecencyStore::ensureLoadedLocked() {
    if (m_loaded) return;
    m_loaded = true;
    const auto filePath = resolveStoragePathLocked();
    std::string raw;
    if (!readWholeFileUtf8Wide(filePath, raw)) {
        return;
    }
    try {
        const auto parsed = nlohmann::json::parse(raw);
        if (!parsed.is_object()) return;
        const auto& entries = parsed.contains("entries") && parsed["entries"].is_object()
            ? parsed["entries"]
            : parsed;
        for (const auto& [k, v] : entries.items()) {
            if (!v.is_object()) continue;
            const std::string norm = normalizeKey(k);
            if (norm.empty()) continue;
            FrecencyRecord rec;
            rec.runCount = v.value("runCount", 0u);
            rec.lastRunEpochMs = v.value("lastRunEpochMs", int64_t{0});
            if (rec.runCount > 0) {
                m_records.emplace(norm, rec);
            }
        }
        pruneLocked();
    } catch (...) {
        // 损坏文件静默忽略并将在下次写入时覆盖恢复
    }
}

void LauncherFrecencyStore::pruneLocked() {
    if (m_records.size() <= kMaxFrecencyRecords) {
        return;
    }
    std::vector<std::pair<std::string, FrecencyRecord>> items;
    items.reserve(m_records.size());
    for (const auto& [k, v] : m_records) {
        items.emplace_back(k, v);
    }
    const int64_t now = currentEpochMs();
    std::sort(items.begin(), items.end(), [now](const auto& a, const auto& b) {
        const double sa = computeScore(a.second, now);
        const double sb = computeScore(b.second, now);
        if (sa != sb) return sa > sb;
        return a.second.lastRunEpochMs > b.second.lastRunEpochMs;
    });
    items.resize(kMaxFrecencyRecords);
    m_records.clear();
    for (auto& [k, v] : items) {
        m_records.emplace(std::move(k), v);
    }
}

bool LauncherFrecencyStore::persistLocked() const {
    nlohmann::json root;
    root["version"] = 1;
    nlohmann::json entries = nlohmann::json::object();
    for (const auto& [k, v] : m_records) {
        entries[k] = {
            {"runCount", v.runCount},
            {"lastRunEpochMs", v.lastRunEpochMs}
        };
    }
    root["entries"] = std::move(entries);
    const auto filePath = resolveStoragePathLocked();
    return tools3000::common::atomicWriteFileWithFlush(filePath.wstring(), root.dump());
}

void LauncherFrecencyStore::recordRun(std::string_view rawKey, int64_t nowEpochMsOverride) {
    const std::string key = normalizeKey(rawKey);
    if (key.empty()) return;
    const int64_t now = nowEpochMsOverride > 0 ? nowEpochMsOverride : currentEpochMs();
    std::lock_guard<std::mutex> lock(m_mutex);
    ensureLoadedLocked();
    auto& rec = m_records[key];
    if (rec.runCount < 1'000'000u) {
        ++rec.runCount;
    }
    rec.lastRunEpochMs = now;
    pruneLocked();
    m_dirty = !persistLocked();
}

FrecencyRecord LauncherFrecencyStore::lookup(std::string_view rawKey) {
    const std::string key = normalizeKey(rawKey);
    if (key.empty()) return {};
    std::lock_guard<std::mutex> lock(m_mutex);
    ensureLoadedLocked();
    const auto it = m_records.find(key);
    return it != m_records.end() ? it->second : FrecencyRecord{};
}

double LauncherFrecencyStore::scoreFor(std::string_view rawKey, int64_t nowEpochMsOverride) {
    const auto rec = lookup(rawKey);
    const int64_t now = nowEpochMsOverride > 0 ? nowEpochMsOverride : currentEpochMs();
    return computeScore(rec, now);
}

void LauncherFrecencyStore::applyToResults(nlohmann::json& resultsArray, int64_t nowEpochMsOverride) {
    if (!resultsArray.is_array() || resultsArray.empty()) {
        return;
    }
    const int64_t now = nowEpochMsOverride > 0 ? nowEpochMsOverride : currentEpochMs();
    std::lock_guard<std::mutex> lock(m_mutex);
    ensureLoadedLocked();
    for (auto& item : resultsArray) {
        if (!item.is_object()) continue;
        const std::string path = item.value("path", "");
        if (path.empty()) continue;
        const std::string key = normalizeKey(path);
        const auto it = m_records.find(key);
        uint32_t effectiveRunCount = item.value("runCount", 0u);
        double frecency = item.value("frecencyScore", 0.0);
        if (it != m_records.end()) {
            effectiveRunCount = (std::max)(effectiveRunCount, it->second.runCount);
            frecency = (std::max)(frecency, computeScore(it->second, now));
        } else if (effectiveRunCount > 0 && frecency <= 0.0) {
            FrecencyRecord synthetic{effectiveRunCount, now};
            frecency = computeScore(synthetic, now) * 0.5;
        }
        item["runCount"] = effectiveRunCount;
        item["frecencyScore"] = frecency;
    }
}

void LauncherFrecencyStore::flush() {
    std::lock_guard<std::mutex> lock(m_mutex);
    if (m_dirty) {
        if (persistLocked()) {
            m_dirty = false;
        }
    }
}

void LauncherFrecencyStore::clearCache() {
    std::lock_guard<std::mutex> lock(m_mutex);
    if (m_dirty) {
        (void)persistLocked();
        m_dirty = false;
    }
    m_records.clear();
    m_loaded = false;
}

void LauncherFrecencyStore::setStoragePathForTesting(const std::filesystem::path& path) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_customStoragePath = path;
    m_records.clear();
    m_loaded = false;
    m_dirty = false;
}

void LauncherFrecencyStore::resetForTesting() {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_records.clear();
    m_customStoragePath.clear();
    m_loaded = false;
    m_dirty = false;
}

// ─────────────────────────────────────────────────────────────────────────────
// 3 档可配置结果优先级融合与去重引擎
// ─────────────────────────────────────────────────────────────────────────────

nlohmann::json fuseSearchResults(
    const nlohmann::json& filesJson,
    const nlohmann::json& appsJson,
    const nlohmann::json& commandsJson,
    const nlohmann::json& bookmarksJson,
    const FusionOptions& options) {
    // 1. 收集并规范化启动项（系统命令 + 本地已安装应用）
    std::vector<nlohmann::json> launchers;
    std::unordered_map<std::string, size_t> launcherPathIdx;
    std::unordered_map<std::string, size_t> appStemIdx;

    auto ingestLaunchers = [&](const nlohmann::json& src, const char* defaultType) {
        if (!src.is_array()) return;
        for (const auto& rawItem : src) {
            if (!rawItem.is_object()) continue;
            nlohmann::json item = rawItem;
            if (!item.contains("resultType") || !item["resultType"].is_string()) {
                item["resultType"] = defaultType;
            }
            const std::string pathKey = normalizePathForDedup(item.value("path", ""));
            if (!pathKey.empty() && launcherPathIdx.find(pathKey) != launcherPathIdx.end()) {
                continue;
            }
            const size_t idx = launchers.size();
            if (!pathKey.empty()) {
                launcherPathIdx.emplace(pathKey, idx);
            }
            if (item.value("resultType", "") == "app") {
                std::string stem = item.value("dedupStem", "");
                if (stem.empty()) {
                    stem = stripKnownAppExtensionLower(item.value("name", ""));
                }
                if (!stem.empty()) {
                    appStemIdx.try_emplace(stem, idx);
                }
            }
            launchers.push_back(std::move(item));
        }
    };

    ingestLaunchers(commandsJson, "command");
    ingestLaunchers(appsJson, "app");

    // 2. 过滤服务端文件结果中的重复项（严格仅去重同路径或 StartMenu/AppsFolder 应用影子，绝不误删同名文档）
    std::vector<nlohmann::json> files;
    std::unordered_set<std::string> seenFilePaths;
    if (filesJson.is_array()) {
        files.reserve(filesJson.size());
        for (const auto& rawFile : filesJson) {
            if (!rawFile.is_object()) continue;
            const std::string pathKey = normalizePathForDedup(rawFile.value("path", ""));
            if (!pathKey.empty()) {
                auto lpIt = launcherPathIdx.find(pathKey);
                if (lpIt != launcherPathIdx.end()) {
                    auto& existing = launchers[lpIt->second];
                    const uint32_t mergedRuns = (std::max)(
                        existing.value("runCount", 0u), rawFile.value("runCount", 0u));
                    const double mergedFrecency = (std::max)(
                        existing.value("frecencyScore", 0.0), rawFile.value("frecencyScore", 0.0));
                    existing["runCount"] = mergedRuns;
                    existing["frecencyScore"] = mergedFrecency;
                    continue;
                }
                if (!seenFilePaths.insert(pathKey).second) {
                    continue;
                }
            }
            if (isServiceAppShadowCandidate(rawFile)) {
                const std::string stem = stripKnownAppExtensionLower(rawFile.value("name", ""));
                auto stemIt = appStemIdx.find(stem);
                if (stemIt != appStemIdx.end()) {
                    auto& existing = launchers[stemIt->second];
                    const uint32_t mergedRuns = (std::max)(
                        existing.value("runCount", 0u), rawFile.value("runCount", 0u));
                    const double mergedFrecency = (std::max)(
                        existing.value("frecencyScore", 0.0), rawFile.value("frecencyScore", 0.0));
                    existing["runCount"] = mergedRuns;
                    existing["frecencyScore"] = mergedFrecency;
                    continue;
                }
            }
            nlohmann::json item = rawFile;
            if (!item.contains("resultType") || !item["resultType"].is_string()) {
                item["resultType"] = "file";
            }
            files.push_back(std::move(item));
        }
    }

    // 3. 收集并去重书签结果
    std::vector<nlohmann::json> bookmarks;
    if (bookmarksJson.is_array()) {
        bookmarks.reserve(bookmarksJson.size());
        std::unordered_set<std::string> seenUrls;
        for (const auto& rawBm : bookmarksJson) {
            if (!rawBm.is_object()) continue;
            const std::string urlKey = toLowerAsciiAndUtf8(rawBm.value("path", ""));
            if (!urlKey.empty() && !seenUrls.insert(urlKey).second) {
                continue;
            }
            nlohmann::json item = rawBm;
            item["resultType"] = "bookmark";
            bookmarks.push_back(std::move(item));
        }
        std::stable_sort(bookmarks.begin(), bookmarks.end(), [](const nlohmann::json& a, const nlohmann::json& b) {
            const double fa = a.value("frecencyScore", 0.0);
            const double fb = b.value("frecencyScore", 0.0);
            if (fa != fb) return fa > fb;
            return a.value("matchRank", 0) > b.value("matchRank", 0);
        });
    }

    // 4. 启动项内部确定性排序（精确别名 -> 综合分 [launcherScore + frecencyScore] -> 命令优先 -> 名称字典序）
    auto launcherEffectiveScore = [](const nlohmann::json& item) -> double {
        const double base = static_cast<double>(
            item.value("launcherScore", item.value("matchRank", 0)));
        const double frecency = item.value("frecencyScore", 0.0);
        return base + frecency;
    };

    std::stable_sort(launchers.begin(), launchers.end(), [&](const nlohmann::json& a, const nlohmann::json& b) {
        const bool exactA = a.value("exactAliasMatch", false);
        const bool exactB = b.value("exactAliasMatch", false);
        if (exactA != exactB) return exactA > exactB;
        const double sa = launcherEffectiveScore(a);
        const double sb = launcherEffectiveScore(b);
        if (sa != sb) return sa > sb;
        const bool cmdA = a.value("resultType", "") == "command";
        const bool cmdB = b.value("resultType", "") == "command";
        if (cmdA != cmdB) return cmdA > cmdB;
        return toLowerAsciiAndUtf8(a.value("name", "")) < toLowerAsciiAndUtf8(b.value("name", ""));
    });

    // 5. 若配置了自定义结果来源优先级序列（resultTypeOrder），按用户定义的 6 类精确顺序分桶融合；
    //    排在首个文件/目录槽位之前的非文件类（app / command / bookmark）标注 topHitPinned 保护，
    //    排在文件之后的非文件类严格跟在文件后方不抢焦点，且文件夹与文件按两者相对先后精确排布。
    const size_t limit = options.maxTotalResults == 0 ? 100u : options.maxTotalResults;
    if (!options.resultTypeOrder.empty()) {
        const auto normOrder = normalizeResultTypeOrder(nlohmann::json(options.resultTypeOrder));
        const auto isDisabled = [&](const std::string& typeId) -> bool {
            return options.disabledTypes.find(typeId) != options.disabledTypes.end();
        };

        std::vector<nlohmann::json> appsBucket;
        std::vector<nlohmann::json> commandsBucket;
        for (auto& item : launchers) {
            const std::string rt = item.value("resultType", "");
            if (rt == "command") {
                if (!isDisabled("command")) commandsBucket.push_back(std::move(item));
            } else {
                if (!isDisabled("app")) appsBucket.push_back(std::move(item));
            }
        }

        std::vector<nlohmann::json> foldersBucket;
        std::vector<nlohmann::json> regularFilesBucket;
        for (auto& f : files) {
            if (f.value("isDirectory", false)) {
                if (!isDisabled("folder")) foldersBucket.push_back(std::move(f));
            } else {
                if (!isDisabled("file")) regularFilesBucket.push_back(std::move(f));
            }
        }

        if (isDisabled("bookmark")) {
            bookmarks.clear();
        }

        size_t firstFileSlot = normOrder.size();
        for (size_t i = 0; i < normOrder.size(); ++i) {
            if (normOrder[i] == "folder" || normOrder[i] == "file") {
                firstFileSlot = i;
                break;
            }
        }

        const size_t perLauncherTopCap = (std::max<size_t>)(options.balancedTopLauncherCap, 4u);
        const size_t perBookmarkTopCap = (std::max<size_t>)(options.balancedTopBookmarkCap, 4u);

        nlohmann::json merged = nlohmann::json::array();
        auto pushCapped = [&](nlohmann::json&& item) {
            if (merged.size() < limit) {
                merged.push_back(std::move(item));
            }
        };
        std::vector<nlohmann::json> weakTail;

        // Tier 0 精确别名直达：对排在文件之前的 app / command，精确别名全匹配（如敲 `env` 命中「编辑系统环境变量」）
        // 永远优先于同前置梯队中的非精确模糊命中，且同为精确命中时仍按 resultTypeOrder 严格排序。
        std::vector<nlohmann::json> nonExactApps;
        std::vector<nlohmann::json> nonExactCommands;
        size_t pinnedAppsCount = 0;
        size_t pinnedCmdsCount = 0;
        for (size_t slot = 0; slot < firstFileSlot; ++slot) {
            const std::string& tid = normOrder[slot];
            if (isDisabled(tid)) continue;
            if (tid == "app") {
                for (auto& item : appsBucket) {
                    if (item.value("exactAliasMatch", false) && pinnedAppsCount < perLauncherTopCap) {
                        item["topHitPinned"] = true;
                        ++pinnedAppsCount;
                        pushCapped(std::move(item));
                    } else {
                        nonExactApps.push_back(std::move(item));
                    }
                }
                appsBucket = std::move(nonExactApps);
            } else if (tid == "command") {
                for (auto& item : commandsBucket) {
                    if (item.value("exactAliasMatch", false) && pinnedCmdsCount < perLauncherTopCap) {
                        item["topHitPinned"] = true;
                        ++pinnedCmdsCount;
                        pushCapped(std::move(item));
                    } else {
                        nonExactCommands.push_back(std::move(item));
                    }
                }
                commandsBucket = std::move(nonExactCommands);
            }
        }

        for (size_t slot = 0; slot < normOrder.size(); ++slot) {
            const std::string& tid = normOrder[slot];
            if (tid == "web" || isDisabled(tid)) {
                continue;
            }
            const bool beforeFiles = slot < firstFileSlot;

            if (tid == "app" || tid == "command") {
                auto& src = (tid == "app") ? appsBucket : commandsBucket;
                if (beforeFiles) {
                    size_t& pinnedCount = (tid == "app") ? pinnedAppsCount : pinnedCmdsCount;
                    for (auto& item : src) {
                        const bool isExact = item.value("exactAliasMatch", false);
                        const int baseScore = item.value("launcherScore", item.value("matchRank", 0));
                        const double frecency = item.value("frecencyScore", 0.0);
                        bool qualifies = false;
                        if (options.profile == RankingProfile::LauncherFirst) {
                            qualifies = true;
                        } else if (options.profile == RankingProfile::FilesFirst) {
                            qualifies = isExact && pinnedCount < perLauncherTopCap;
                        } else {
                            qualifies = (isExact ||
                                         baseScore >= options.balancedScoreThreshold ||
                                         frecency >= options.balancedFrecencyThreshold) &&
                                        pinnedCount < perLauncherTopCap;
                        }
                        if (qualifies) {
                            item["topHitPinned"] = true;
                            ++pinnedCount;
                            pushCapped(std::move(item));
                        } else {
                            item["topHitPinned"] = false;
                            weakTail.push_back(std::move(item));
                        }
                    }
                } else {
                    for (auto& item : src) {
                        item["topHitPinned"] = false;
                        pushCapped(std::move(item));
                    }
                }
            } else if (tid == "bookmark") {
                if (beforeFiles) {
                    size_t pinnedCount = 0;
                    for (auto& bm : bookmarks) {
                        const int bmRank = bm.value("matchRank", 0);
                        const double bmFrec = bm.value("frecencyScore", 0.0);
                        bool qualifies = false;
                        if (options.profile == RankingProfile::LauncherFirst) {
                            qualifies = (bmRank >= options.balancedBookmarkScoreThreshold ||
                                         bmFrec >= options.balancedBookmarkFrecencyThreshold);
                        } else if (options.profile == RankingProfile::BalancedFrecency) {
                            qualifies = (bmRank >= options.balancedBookmarkScoreThreshold ||
                                         bmFrec >= options.balancedBookmarkFrecencyThreshold) &&
                                        pinnedCount < perBookmarkTopCap;
                        }
                        if (qualifies) {
                            bm["topHitPinned"] = true;
                            ++pinnedCount;
                            pushCapped(std::move(bm));
                        } else {
                            bm["topHitPinned"] = false;
                            weakTail.push_back(std::move(bm));
                        }
                    }
                } else {
                    for (auto& bm : bookmarks) {
                        bm["topHitPinned"] = false;
                        pushCapped(std::move(bm));
                    }
                }
            } else if (tid == "folder") {
                for (auto& dirItem : foldersBucket) {
                    pushCapped(std::move(dirItem));
                }
            } else if (tid == "file") {
                for (auto& fileItem : regularFilesBucket) {
                    pushCapped(std::move(fileItem));
                }
            }
        }

        for (auto& tailItem : weakTail) {
            pushCapped(std::move(tailItem));
        }
        return merged;
    }

    // 5 (兼容旧路径). 按 3 档配置切分顶栏与尾部启动项 / 高相关精选书签与弱匹配书签，
    //    并为顶栏置顶项标注 `topHitPinned=true`，确保前端文件列排序（如按文件名/大小/修改时间）
    //    绝不将「全部」视图顶部的高置信应用与书签打散沉底（对齐 Raycast / Spotlight / Listary）。
    std::vector<nlohmann::json> topLaunchers;
    std::vector<nlohmann::json> tailLaunchers;
    std::vector<nlohmann::json> topBookmarks;
    std::vector<nlohmann::json> tailBookmarks;

    if (options.profile == RankingProfile::LauncherFirst) {
        for (auto& item : launchers) {
            item["topHitPinned"] = true;
            topLaunchers.push_back(std::move(item));
        }
        for (auto& bm : bookmarks) {
            const int bmRank = bm.value("matchRank", 0);
            const double bmFrec = bm.value("frecencyScore", 0.0);
            if (bmRank >= options.balancedBookmarkScoreThreshold ||
                bmFrec >= options.balancedBookmarkFrecencyThreshold) {
                bm["topHitPinned"] = true;
                topBookmarks.push_back(std::move(bm));
            } else {
                tailBookmarks.push_back(std::move(bm));
            }
        }
    } else if (options.profile == RankingProfile::FilesFirst) {
        for (auto& item : launchers) {
            const bool isExact = item.value("exactAliasMatch", false);
            if (isExact && topLaunchers.size() < options.balancedTopLauncherCap) {
                item["topHitPinned"] = true;
                topLaunchers.push_back(std::move(item));
            } else {
                tailLaunchers.push_back(std::move(item));
            }
        }
        tailBookmarks = std::move(bookmarks);
    } else {
        // RankingProfile::BalancedFrecency（默认推荐）：
        //   高置信应用/命令 (Cap=3) -> 高相关精选书签 (Cap=3) -> 本地文件 -> 其余弱相关书签/应用
        for (auto& item : launchers) {
            const bool isExact = item.value("exactAliasMatch", false);
            const int baseScore = item.value("launcherScore", item.value("matchRank", 0));
            const double frecency = item.value("frecencyScore", 0.0);
            const bool qualifiesForTop = isExact ||
                baseScore >= options.balancedScoreThreshold ||
                frecency >= options.balancedFrecencyThreshold;
            if (qualifiesForTop && topLaunchers.size() < options.balancedTopLauncherCap) {
                item["topHitPinned"] = true;
                topLaunchers.push_back(std::move(item));
            } else {
                tailLaunchers.push_back(std::move(item));
            }
        }
        for (auto& bm : bookmarks) {
            const int bmRank = bm.value("matchRank", 0);
            const double bmFrec = bm.value("frecencyScore", 0.0);
            const bool qualifiesForTop =
                bmRank >= options.balancedBookmarkScoreThreshold ||
                bmFrec >= options.balancedBookmarkFrecencyThreshold;
            if (qualifiesForTop && topBookmarks.size() < options.balancedTopBookmarkCap) {
                bm["topHitPinned"] = true;
                topBookmarks.push_back(std::move(bm));
            } else {
                tailBookmarks.push_back(std::move(bm));
            }
        }
    }

    // 6. 拼装最终结果（受 maxTotalResults 约束）
    nlohmann::json merged = nlohmann::json::array();
    auto pushCapped = [&](nlohmann::json&& item) {
        if (merged.size() < limit) {
            merged.push_back(std::move(item));
        }
    };

    for (auto& item : topLaunchers) {
        pushCapped(std::move(item));
    }
    for (auto& bm : topBookmarks) {
        pushCapped(std::move(bm));
    }

    if (options.profile == RankingProfile::FilesFirst) {
        for (auto& f : files) {
            pushCapped(std::move(f));
        }
        for (auto& item : tailLaunchers) {
            pushCapped(std::move(item));
        }
        for (auto& bm : tailBookmarks) {
            pushCapped(std::move(bm));
        }
    } else {
        const size_t leadFiles = (std::min)(files.size(), options.maxLeadFilesBeforeBookmarks);
        for (size_t i = 0; i < leadFiles; ++i) {
            pushCapped(std::move(files[i]));
        }
        for (auto& bm : tailBookmarks) {
            pushCapped(std::move(bm));
        }
        for (size_t i = leadFiles; i < files.size(); ++i) {
            pushCapped(std::move(files[i]));
        }
        for (auto& item : tailLaunchers) {
            pushCapped(std::move(item));
        }
    }

    return merged;
}

}  // namespace tools3000::search
