#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <userenv.h>

#include <algorithm>
#include <cwctype>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::service::detail {

inline wchar_t fastTowLower(wchar_t ch) noexcept {
    if (ch >= L'A' && ch <= L'Z') {
        return static_cast<wchar_t>(ch + (L'a' - L'A'));
    }
    if (ch < 0x80 || (ch >= 0x2000 && ch <= 0x9FFF)) {
        return ch;
    }
    return static_cast<wchar_t>(std::towlower(ch));
}

inline std::wstring toLowerWide(std::wstring_view text) {
    std::wstring result;
    result.reserve(text.size());
    for (wchar_t ch : text) {
        result.push_back(fastTowLower(ch));
    }
    return result;
}

inline std::wstring normalizePathSeparators(std::wstring_view text) {
    std::wstring result;
    result.reserve(text.size());
    for (wchar_t ch : text) {
        result.push_back(ch == L'/' ? L'\\' : ch);
    }
    return result;
}

inline void stripOuterQuotes(std::wstring& value) {
    if (value.size() >= 2 && value.front() == L'"' && value.back() == L'"') {
        value = value.substr(1, value.size() - 2);
    } else if (!value.empty() && value.front() == L'"') {
        value.erase(0, 1);
    }
}

struct RawQueryToken {
    std::wstring text;
    bool quotedLiteral = false;
};

inline bool startsWithAsciiOrExactNoCase(std::wstring_view str, std::wstring_view prefix) noexcept {
    if (str.size() < prefix.size()) return false;
    for (size_t i = 0; i < prefix.size(); ++i) {
        if (fastTowLower(str[i]) != fastTowLower(prefix[i])) return false;
    }
    return true;
}

inline constexpr std::wstring_view kKnownOperatorPrefixes[] = {
    L"content:", L"内容:", L"文档内容:", L"c:",
    L"file:", L"文件:", L"folder:", L"dir:", L"文件夹:", L"目录:",
    L"ext:", L"后缀:", L"path:", L"路径:", L"parent:", L"p:",
    L"regex:", L"r:", L"exact:", L"wfn:", L"wholefilename:",
    L"ww:", L"wholeword:", L"startwith:", L"endwith:",
    L"empty:", L"len:", L"depth:", L"parents:",
    L"dupe:", L"namedupe:", L"name-dupe:", L"重复:",
    L"sizedupe:", L"size-dupe:", L"同大小:",
    L"case:", L"cs:", L"pinyin:", L"py:", L"nopy:",
    L"size:", L"大小:",
    L"dm:", L"datemodified:", L"date:", L"modified:", L"日期:", L"修改日期:",
    L"dc:", L"datecreated:", L"创建日期:",
    L"sort:", L"orderby:",
    L"doc:", L"docs:", L"document:", L"文档:",
    L"pic:", L"img:", L"image:", L"图片:",
    L"video:", L"vid:", L"视频:",
    L"audio:", L"音频:",
    L"archive:", L"zip:", L"压缩包:",
    L"code:", L"代码:"
};

// 将非引号词元中已知过滤前缀后的全角冒号 `：`（U+FF1A）归一化为半角 `:`，
// 确保中文输入法下直接键入 `文档内容：update OWOR`、`内容：合同`、`doc：方案` 均无缝生效。
inline void normalizeFullwidthOperatorColon(std::wstring& token) {
    const size_t fwPos = token.find(L'\xFF1A');
    if (fwPos == std::wstring::npos || fwPos == 0 || fwPos > 16) return;
    const size_t asciiPos = token.find(L':');
    if (asciiPos != std::wstring::npos && asciiPos < fwPos) return;

    std::wstring probe = token.substr(0, fwPos);
    probe.push_back(L':');
    std::wstring_view pv(probe);
    if (!pv.empty() && pv.front() == L'!') pv.remove_prefix(1);

    for (std::wstring_view known : kKnownOperatorPrefixes) {
        if (pv.size() == known.size() && startsWithAsciiOrExactNoCase(pv, known)) {
            token[fwPos] = L':';
            return;
        }
    }
}

inline bool isDrivePathStart(std::wstring_view sv) noexcept {
    return sv.size() >= 3 && std::iswalpha(sv[0]) && sv[1] == L':' &&
           (sv[2] == L'\\' || sv[2] == L'/');
}

inline bool isUncPathStart(std::wstring_view sv) noexcept {
    return sv.size() >= 3 && sv[0] == L'\\' && sv[1] == L'\\' &&
           sv[2] != L'\\' && sv[2] != L'/';
}

inline bool isKnownSearchOperatorStopToken(const std::wstring& rawText) {
    if (rawText.empty()) return true;
    if (rawText == L"|" || rawText == L"OR" || rawText == L"or") return true;
    if (rawText.front() == L'!') return true;
    if (rawText.find(L'|') != std::wstring::npos) return true;

    std::wstring normalized = rawText;
    normalizeFullwidthOperatorColon(normalized);
    const std::wstring_view sv(normalized);

    // 裸盘符 `X:`、新盘符路径 `X:\...` 或新 UNC 路径 `\\...`
    if (sv.size() >= 2 && std::iswalpha(sv[0]) && sv[1] == L':') {
        if (sv.size() == 2 || sv[2] == L'\\' || sv[2] == L'/') {
            return true;
        }
    }
    if (isUncPathStart(sv)) {
        return true;
    }

    for (std::wstring_view op : kKnownOperatorPrefixes) {
        if (startsWithAsciiOrExactNoCase(sv, op)) {
            return true;
        }
    }

    static constexpr std::wstring_view kExtraStopPrefixes[] = {
        L"extension:", L"created:", L"app:", L"bm:", L"b:", L"cmd:",
        L"set:", L"setting:", L"settings:"
    };
    for (std::wstring_view op : kExtraStopPrefixes) {
        if (startsWithAsciiOrExactNoCase(sv, op)) {
            return true;
        }
    }
    return false;
}

inline bool hasInvalidWin32PathQueryChars(std::wstring_view path) noexcept {
    for (wchar_t ch : path) {
        if (ch == L'*' || ch == L'?' || ch == L'<' || ch == L'>' || ch == L'"' || ch == L'|') {
            return true;
        }
    }
    return false;
}

inline bool isLocalFastDrive(wchar_t driveLetter) noexcept {
    wchar_t root[4] = {
        static_cast<wchar_t>(std::towupper(driveLetter)),
        L':',
        L'\\',
        L'\0',
    };
    const UINT dtype = GetDriveTypeW(root);
    // 严格仅放行本机低延迟固定磁盘与内存盘；屏蔽可移动慢 U 盘/空读卡器 (DRIVE_REMOVABLE)、
    // 映射网盘 (DRIVE_REMOTE) 与光驱 (DRIVE_CDROM)，杜绝每次击键阻塞。
    return dtype == DRIVE_FIXED || dtype == DRIVE_RAMDISK;
}

inline bool isExistingWin32Directory(const std::wstring& path) noexcept {
    if (path.size() < 3 || hasInvalidWin32PathQueryChars(path)) {
        return false;
    }
    // 仅对本机低延迟固定盘/内存盘探测 GetFileAttributesW；
    // UNC 网络路径、离线映射网盘（DRIVE_REMOTE）、光驱与可移动盘绝不在解析热路径发起阻塞探测，
    // 统一走优先级 B 反斜杠路径段合并。
    if (!isDrivePathStart(path) || !isLocalFastDrive(path[0])) {
        return false;
    }
    const DWORD attr = GetFileAttributesW(path.c_str());
    return attr != INVALID_FILE_ATTRIBUTES && (attr & FILE_ATTRIBUTE_DIRECTORY) != 0;
}

inline std::wstring expandEnvStrings(const std::wstring& input) {
    if (input.find(L'%') == std::wstring::npos) return input;

    // If the current thread is impersonating a pipe client user (`MED-13`), expand
    // against that user's environment block rather than the `LocalSystem` process block.
    HANDLE hThreadToken = nullptr;
    if (OpenThreadToken(GetCurrentThread(), TOKEN_QUERY | TOKEN_DUPLICATE, TRUE, &hThreadToken) ||
        OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &hThreadToken)) {
        constexpr DWORD kMaxExpanded = 4096;
        std::vector<wchar_t> userBuf(kMaxExpanded, L'\0');
        const BOOL ok = ExpandEnvironmentStringsForUserW(
            hThreadToken, input.c_str(), userBuf.data(), kMaxExpanded);
        CloseHandle(hThreadToken);
        if (ok) {
            userBuf.back() = L'\0';
            std::wstring userExpanded(userBuf.data());
            if (!userExpanded.empty()) {
                return userExpanded;
            }
        }
    }

    DWORD needed = ExpandEnvironmentStringsW(input.c_str(), nullptr, 0);
    if (needed == 0) return input;
    std::wstring expanded(needed, L'\0');
    DWORD result = ExpandEnvironmentStringsW(input.c_str(), &expanded[0], needed);
    if (result == 0 || result > needed) return input;
    expanded.resize(result - 1);

    // Guard against `LocalSystem` expanding `%APPDATA%` / `%USERPROFILE%` into `systemprofile`
    // when no user token is bound (`MED-13`).
    const std::wstring lowerExpanded = toLowerWide(expanded);
    if (lowerExpanded.find(L"\\system32\\config\\systemprofile") != std::wstring::npos) {
        const std::wstring lowerInput = toLowerWide(input);
        if (lowerInput.find(L"systemprofile") == std::wstring::npos) {
            return input;
        }
    }
    return expanded;
}

inline std::vector<RawQueryToken> tokenizeRawQuery(const std::wstring& workingQuery) {
    std::vector<RawQueryToken> rawTokens;
    size_t i = 0;
    while (i < workingQuery.size()) {
        while (i < workingQuery.size() && iswspace(workingQuery[i])) ++i;
        if (i >= workingQuery.size()) break;

        if (workingQuery[i] == L'"') {
            size_t start = ++i;
            while (i < workingQuery.size() && workingQuery[i] != L'"') ++i;
            std::wstring quoted = workingQuery.substr(start, i - start);
            if (i < workingQuery.size()) ++i;
            // If immediately followed by non-space characters (unlikely, e.g. "foo"bar), append them as unquoted
            if (i < workingQuery.size() && !iswspace(workingQuery[i])) {
                size_t tailStart = i;
                bool inQuotes = false;
                while (i < workingQuery.size() && (inQuotes || !iswspace(workingQuery[i]))) {
                    if (workingQuery[i] == L'"') inQuotes = !inQuotes;
                    ++i;
                }
                quoted += workingQuery.substr(tailStart, i - tailStart);
                rawTokens.push_back(RawQueryToken{std::move(quoted), false});
            } else {
                rawTokens.push_back(RawQueryToken{std::move(quoted), true});
            }
        } else {
            size_t start = i;
            bool inQuotes = false;
            while (i < workingQuery.size() && (inQuotes || !iswspace(workingQuery[i]))) {
                if (workingQuery[i] == L'"') {
                    inQuotes = !inQuotes;
                }
                ++i;
            }
            rawTokens.push_back(RawQueryToken{workingQuery.substr(start, i - start), false});
        }
    }
    return rawTokens;
}

// 对未加引号的含空格路径前缀进行贪婪智能合并（Issue #273）：
// 优先级 A：在单次解析总探测预算（最多 12 次本地固定盘 GetFileAttributesW）内命中真实磁盘目录的最长前缀
//          （自动补齐末尾 `\` 精确限定目录内部）；
// 优先级 B：超出预算、离线、UNC 或非固定盘时，按包含 `\`/`/` 的最远路径延续段零 I/O 语法兜底合并。
inline constexpr size_t kMaxCoalesceTotalDiskProbes = 12;

inline void coalesceUnquotedSpacePathTokens(std::vector<RawQueryToken>& tokens,
                                            size_t* outDiskProbeCount = nullptr) {
    if (outDiskProbeCount) *outDiskProbeCount = 0;
    if (tokens.size() < 2) return;

    constexpr size_t kMaxLookaheadTokens = 8;
    constexpr size_t kMaxTotalDiskProbes = kMaxCoalesceTotalDiskProbes;
    size_t totalDiskProbes = 0;
    std::vector<RawQueryToken> result;
    result.reserve(tokens.size());

    for (size_t i = 0; i < tokens.size(); ++i) {
        const auto& headTok = tokens[i];
        if (headTok.quotedLiteral || headTok.text.empty() || i + 1 >= tokens.size()) {
            result.push_back(headTok);
            continue;
        }

        std::wstring normalizedHead = headTok.text;
        normalizeFullwidthOperatorColon(normalizedHead);
        std::wstring_view body(normalizedHead);

        bool hasNeg = false;
        if (!body.empty() && body.front() == L'!') {
            hasNeg = true;
            body.remove_prefix(1);
        }

        std::wstring opPrefix;
        bool isParentOp = false;
        static constexpr std::wstring_view kPathScopePrefixes[] = {
            L"path:", L"路径:", L"parent:", L"p:"
        };
        for (std::wstring_view pfx : kPathScopePrefixes) {
            if (startsWithAsciiOrExactNoCase(body, pfx)) {
                opPrefix.assign(body.substr(0, pfx.size()));
                isParentOp = (pfx == L"parent:" || pfx == L"p:");
                body.remove_prefix(pfx.size());
                break;
            }
        }

        // 若前缀后本身带引号（例如 path:"C:\Program Files"），已由词法器完整保护，无需二次合并
        if (body.empty() || body.front() == L'"' ||
            (!isDrivePathStart(body) && !isUncPathStart(body))) {
            result.push_back(headTok);
            continue;
        }

        std::wstring candidate = normalizePathSeparators(body);
        // 起始词元自身已以路径分隔符收尾（如 `c:\`、`c:\logs\`），表示路径前缀已完结，绝不吞并后续独立词元
        if (!candidate.empty() && candidate.back() == L'\\') {
            result.push_back(headTok);
            continue;
        }

        // 仅本机固定盘/内存盘允许进入磁盘存在性探测；UNC 及非固定盘严格零磁盘探测直走离线兜底
        const bool canProbeHeadDrive = isDrivePathStart(body) && isLocalFastDrive(body[0]);

        size_t bestDiskDirEnd = std::wstring::npos;
        std::wstring bestDiskDirPath;
        size_t bestSlashEnd = std::wstring::npos;
        std::wstring bestSlashPath;

        const size_t maxEnd = (std::min)(tokens.size(), i + 1 + kMaxLookaheadTokens);
        for (size_t j = i + 1; j < maxEnd; ++j) {
            const auto& nextTok = tokens[j];
            if (nextTok.quotedLiteral || nextTok.text.empty()) {
                break;
            }
            if (isKnownSearchOperatorStopToken(nextTok.text)) {
                break;
            }
            if (!candidate.empty() && candidate.back() == L'\\') {
                break;
            }

            const bool nextHasSep =
                nextTok.text.find(L'\\') != std::wstring::npos ||
                nextTok.text.find(L'/') != std::wstring::npos;

            candidate.push_back(L' ');
            candidate.append(normalizePathSeparators(nextTok.text));

            if (canProbeHeadDrive &&
                totalDiskProbes < kMaxTotalDiskProbes &&
                candidate.size() >= 3 &&
                !hasInvalidWin32PathQueryChars(candidate)) {
                ++totalDiskProbes;
                const DWORD attr = GetFileAttributesW(candidate.c_str());
                if (attr != INVALID_FILE_ATTRIBUTES && (attr & FILE_ATTRIBUTE_DIRECTORY) != 0) {
                    bestDiskDirEnd = j;
                    bestDiskDirPath = candidate;
                }
            }
            if (nextHasSep) {
                bestSlashEnd = j;
                bestSlashPath = candidate;
            }

            if (!candidate.empty() && candidate.back() == L'\\') {
                break;
            }
        }

        // 同前缀目录防腰斩保护：若命中了较短的真实目录（如 `C:\Temp\My App`），
        // 但后续包含路径分隔符的词元拼接后对应真实存在的更长路径段（如 `C:\Temp\My App 2026\file.txt`），
        // 则优先按完整路径段合并而不拦腰截断（同样受单次总探测预算约束）。
        bool preferSlashOverShortDiskDir = false;
        if (bestDiskDirEnd != std::wstring::npos &&
            bestSlashEnd != std::wstring::npos &&
            bestSlashEnd > bestDiskDirEnd &&
            bestSlashPath.size() > bestDiskDirPath.size() + 1) {
            const size_t nextSep = bestSlashPath.find(L'\\', bestDiskDirPath.size() + 1);
            const std::wstring extendedSeg = (nextSep != std::wstring::npos)
                ? bestSlashPath.substr(0, nextSep)
                : bestSlashPath;
            if (canProbeHeadDrive &&
                totalDiskProbes < kMaxTotalDiskProbes &&
                !hasInvalidWin32PathQueryChars(extendedSeg)) {
                ++totalDiskProbes;
                if (GetFileAttributesW(extendedSeg.c_str()) != INVALID_FILE_ATTRIBUTES) {
                    preferSlashOverShortDiskDir = true;
                }
            }
        }

        if (bestDiskDirEnd != std::wstring::npos && !preferSlashOverShortDiskDir) {
            if (!isParentOp && !bestDiskDirPath.empty() && bestDiskDirPath.back() != L'\\') {
                bestDiskDirPath.push_back(L'\\');
            }
            if (hasNeg || !opPrefix.empty()) {
                std::wstring merged;
                if (hasNeg) merged.push_back(L'!');
                merged.append(opPrefix);
                merged.append(bestDiskDirPath);
                result.push_back(RawQueryToken{std::move(merged), false});
            } else {
                result.push_back(RawQueryToken{std::move(bestDiskDirPath), true});
            }
            i = bestDiskDirEnd;
        } else if (bestSlashEnd != std::wstring::npos) {
            if (hasNeg || !opPrefix.empty()) {
                std::wstring merged;
                if (hasNeg) merged.push_back(L'!');
                merged.append(opPrefix);
                merged.append(bestSlashPath);
                result.push_back(RawQueryToken{std::move(merged), false});
            } else {
                result.push_back(RawQueryToken{std::move(bestSlashPath), true});
            }
            i = bestSlashEnd;
        } else {
            result.push_back(headTok);
        }
    }

    if (outDiskProbeCount) *outDiskProbeCount = totalDiskProbes;
    tokens = std::move(result);
}

} // namespace tools3000::service::detail
