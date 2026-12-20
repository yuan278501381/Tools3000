#include "MftParser.h"
#include "PathExclusionMatcher.h"
#include "PinyinEngine.h"
#include "QueryThreadPool.h"
#include "SensitivePathGuard.h"
#include "ShortcutPathUtils.h"
#include "content/ContentSearchEngine.h"
#include <spdlog/spdlog.h>
#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <iostream>
#include <cwctype>
#include <unordered_set>


namespace {

std::wstring normalize(std::wstring_view value) {
    return SearchExpression::normalize(value);
}

uint64_t fileTimeToUint64(const FILETIME& value) noexcept {
    ULARGE_INTEGER raw{};
    raw.LowPart = value.dwLowDateTime;
    raw.HighPart = value.dwHighDateTime;
    return raw.QuadPart;
}

using tools3000::service::isShortcutFileNameWide;
using tools3000::service::isShortcutStoredRecord;
using tools3000::service::shouldExcludeNonDirRecord;

enum class HydrateResult {
    Valid,
    RejectedRecycleBin,
    GhostNotFound
};

// Pure in-memory shadow-path filter (Recycle Bin / Windows & Office Recent shortcuts) so
// every candidate is filtered in microseconds with zero disk I/O even on slow rotational HDDs.
bool isRejectedShadowPath(const std::wstring& fullPath, bool allowRecycleBin, bool allowRecentShadow) {
    if (allowRecycleBin && allowRecentShadow) {
        return false;
    }
    const std::wstring lowerPath = normalize(fullPath);
    if (!allowRecycleBin &&
        (lowerPath.find(L"\\$recycle.bin") != std::wstring::npos ||
         lowerPath.find(L"/$recycle.bin") != std::wstring::npos)) {
        return true;
    }
    if (!allowRecentShadow &&
        (lowerPath.find(L"\\microsoft\\windows\\recent\\") != std::wstring::npos ||
         lowerPath.find(L"/microsoft/windows/recent/") != std::wstring::npos ||
         lowerPath.find(L"\\microsoft\\office\\recent\\") != std::wstring::npos ||
         lowerPath.find(L"/microsoft/office/recent/") != std::wstring::npos)) {
        return true;
    }
    return false;
}

// FSCTL_ENUM_USN_DATA is deliberately fast, but its records do not contain a
// file's size or creation time; USN_RECORD::TimeStamp is also the journal event
// time rather than the authoritative last-write time. Hydrate only the small
// top viewport result slice within a strict I/O time budget so mechanical HDDs
// never stall for seconds scanning thousands of off-screen matches.
//
// Real-time verification: if GetFileAttributesExW indicates the file physically
// does not exist on disk (ERROR_FILE_NOT_FOUND or ERROR_PATH_NOT_FOUND), return
// GhostNotFound so the caller can drop the phantom node and prune it from the store.
HydrateResult hydrateResultProperties(SearchResult& result) {
    if (result.fullPath.empty()) {
        return HydrateResult::GhostNotFound;
    }
    // 对浏览器密码/Cookie/密钥库及 Windows 凭据存储目录零句柄触碰，避免触发杀软浏览器密码保护盾误报
    if (tools3000::service::SensitivePathGuard::shouldSkipMetadataHandleTouch(result.fileName, result.fullPath)) {
        return HydrateResult::Valid;
    }
    WIN32_FILE_ATTRIBUTE_DATA data{};
    if (!GetFileAttributesExW(result.fullPath.c_str(), GetFileExInfoStandard, &data)) {
        DWORD err = GetLastError();
        if (err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND ||
            err == ERROR_INVALID_NAME || err == ERROR_BAD_PATHNAME ||
            err == ERROR_DIRECTORY || err == ERROR_NOT_READY ||
            err == ERROR_INVALID_DRIVE) {
            return HydrateResult::GhostNotFound;
        }
        return HydrateResult::Valid;
    }

    const uint64_t preservedDirSize = result.fileSize;
    result.isDirectory = (data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
    result.fileAttributes = data.dwFileAttributes;
    result.creationTime = fileTimeToUint64(data.ftCreationTime);
    result.lastWriteTime = fileTimeToUint64(data.ftLastWriteTime);
    result.lastAccessTime = fileTimeToUint64(data.ftLastAccessTime);
    result.fileSize = result.isDirectory
        ? preservedDirSize
        : (static_cast<uint64_t>(data.nFileSizeHigh) << 32) | data.nFileSizeLow;
    return HydrateResult::Valid;
}

double computeExtensionSignalOffset(
    std::wstring_view extView,
    std::wstring_view normFileName,
    bool explicitLock,
    bool explicitLog
) noexcept {
    if (!explicitLock &&
        (normFileName == L"package-lock.json" ||
         normFileName == L"pnpm-lock.yaml" ||
         normFileName == L"yarn.lock" ||
         normFileName == L"cargo.lock" ||
         normFileName == L"composer.lock" ||
         normFileName == L"poetry.lock" ||
         normFileName == L"uv.lock")) {
        return -350.0;
    }

    if (extView.empty() || extView.size() > 16) return 0.0;
    wchar_t lowerExt[16];
    for (size_t i = 0; i < extView.size(); ++i) {
        lowerExt[i] = static_cast<wchar_t>(std::towlower(extView[i]));
    }
    const std::wstring_view ext(lowerExt, extView.size());

    if (!explicitLock && ext == L"lock") {
        return -350.0;
    }
    if (!explicitLog && ext == L"log") {
        // 机器运行日志（如 vmware.log / 应用滚动日志）体积大且极易因当天修改时间抢占业务文档前排，默认显著降权
        return -1600.0;
    }
    if (ext == L"md" || ext == L"markdown" || ext == L"txt" ||
        ext == L"docx" || ext == L"doc" || ext == L"xlsx" || ext == L"xls" ||
        ext == L"pptx" || ext == L"ppt" || ext == L"pdf" || ext == L"rtf" ||
        ext == L"sql" || ext == L"py" || ext == L"ts" || ext == L"tsx" ||
        ext == L"js" || ext == L"jsx" || ext == L"cpp" || ext == L"c" ||
        ext == L"h" || ext == L"hpp" || ext == L"cs" || ext == L"java" ||
        ext == L"go" || ext == L"rs" || ext == L"vue" || ext == L"svelte" ||
        ext == L"ch" || ext == L"pld" || ext == L"ps1" || ext == L"sh" || ext == L"lua") {
        return 90.0;
    }
    if (ext == L"yaml" || ext == L"yml" || ext == L"toml" || ext == L"ini" ||
        ext == L"conf" || ext == L"config" || ext == L"json" || ext == L"jsonc" ||
        ext == L"xml") {
        return 35.0;
    }
    if (ext == L"html" || ext == L"htm" || ext == L"csv" || ext == L"tsv") {
        return -60.0;
    }
    return 0.0;
}

}  // namespace

std::vector<SearchResult> MftParser::Search(const std::wstring& query, int limit,
                                           const SearchExcludeOptions& excludeOpts,
                                           const CancellationCheck& isCancelled,
                                           const SearchParseOptions& parseOpts) {
    m_LastSearchPathBuildCount.store(0, std::memory_order_relaxed);
    if (query.empty() || limit <= 0 || (isCancelled && isCancelled())) return {};
    const auto expr = SearchExpression::parse(query, parseOpts);
    return Search(query, expr, limit, excludeOpts, isCancelled, parseOpts);
}

std::vector<SearchResult> MftParser::Search(const std::wstring& query,
                                           const SearchExpression& expr,
                                           int limit,
                                           const SearchExcludeOptions& excludeOpts,
                                           const CancellationCheck& isCancelled,
                                           const SearchParseOptions& parseOpts) {
    m_LastSearchPathBuildCount.store(0, std::memory_order_relaxed);
    std::vector<SearchResult> results;
    if (query.empty() || limit <= 0 || (isCancelled && isCancelled())) return results;

    const std::wstring lowerQuery = normalize(query);
    const std::wstring cacheQueryKey = parseOpts.caseSensitive ? query : lowerQuery;
    const bool queryExplicitRecycle = lowerQuery.find(L"recycle") != std::wstring::npos;
    const bool queryExplicitRecent = lowerQuery.find(L"recent") != std::wstring::npos ||
                                     lowerQuery.find(L"lnk") != std::wstring::npos;
    const auto searchAllowedExts = expr.hasContentFilter()
        ? tools3000::service::content::ContentSearchEngine::instance().buildAllowedExtensionSnapshot()
        : tools3000::service::content::AllowedExtensionSnapshot{};

    struct HydratedStat {
        uint64_t frn = 0;
        uint64_t fileSize = 0;
        uint64_t creationTime = 0;
        uint64_t lastWriteTime = 0;
    };

    auto eqAsciiLower = [](std::wstring_view s, std::wstring_view lowerLit) noexcept -> bool {
        if (s.size() != lowerLit.size()) return false;
        for (size_t i = 0; i < s.size(); ++i) {
            wchar_t ch = s[i];
            if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
            if (ch != lowerLit[i]) return false;
        }
        return true;
    };

    auto containsLower = [](std::wstring_view haystack, std::wstring_view lowerNeedle) noexcept -> bool {
        if (lowerNeedle.empty()) return true;
        if (haystack.size() < lowerNeedle.size()) return false;
        const size_t maxPos = haystack.size() - lowerNeedle.size();
        const wchar_t first = lowerNeedle[0];
        for (size_t i = 0; i <= maxPos; ++i) {
            wchar_t ch = haystack[i];
            if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
            else if (ch >= 0x80 && (ch < 0x2000 || ch > 0x9FFF)) ch = static_cast<wchar_t>(std::towlower(ch));
            if (ch == first) {
                bool ok = true;
                for (size_t j = 1; j < lowerNeedle.size(); ++j) {
                    wchar_t cj = haystack[i + j];
                    if (cj >= L'A' && cj <= L'Z') cj = static_cast<wchar_t>(cj - L'A' + L'a');
                    else if (cj >= 0x80 && (cj < 0x2000 || cj > 0x9FFF)) cj = static_cast<wchar_t>(std::towlower(cj));
                    if (cj != lowerNeedle[j]) {
                        ok = false;
                        break;
                    }
                }
                if (ok) return true;
            }
        }
        return false;
    };

    tools3000::service::PathExclusionMatcher excludeMatcher;
    excludeMatcher.compile(excludeOpts.patterns);
    const bool allExcludePatternsSingleSegment = excludeMatcher.hasOnlySingleSegmentPatterns();

    struct DirExcludeCacheMeta {
        bool excluded = false;
        uint8_t dirClassFlags = 0;
        uint8_t dirStateBits = 0;
        int32_t folderPriority = 200;
    };

    const wchar_t driveW = static_cast<wchar_t>(m_DriveLetter);
    const uint64_t rootClauseMask = expr.computeDirectorySegmentMask(std::wstring_view(&driveW, 1));
    const int32_t baseDrivePriority = (m_DriveLetter != 'C' && m_DriveLetter != 'c') ? 800 : 200;

    // 查询获取共享锁之前先合并冷态待处理 USN 变更，保证 100% 实时零漏文件且绝不产生锁升级死锁
    flushPendingUsnChanges();

    std::shared_lock lock(m_MapMutex);
    const uint64_t generation = m_IndexGeneration.load(std::memory_order_acquire);

    const bool hasSeparableClauses = expr.hasSeparablePathGroups();
    struct FlatMaskSlot {
        DWORDLONG frn = UINT64_MAX;
        uint64_t mask = 0;
    };
    constexpr size_t kFlatMaskCacheSize = 4096;
    constexpr size_t kFlatMaskCacheMask = kFlatMaskCacheSize - 1;
    auto hashFrnSlot = [](DWORDLONG frn) noexcept -> size_t {
        uint64_t x = frn;
        x ^= x >> 33;
        x *= 0xff51afd7ed558ccdULL;
        x ^= x >> 33;
        return static_cast<size_t>(x) & kFlatMaskCacheMask;
    };

    // `LOW-07`: Allow deep directory ancestor chains up to 512 levels with explicit cycle
    // detection so deeply nested folders (>64 levels) never escape blacklist/exclusion rules.
    constexpr size_t kMaxAncestorChainDepth = 512;

    auto getFastDirClauseMask = [&](DWORDLONG parentFrn,
                                    DWORDLONG& lastMaskParentFrn,
                                    uint64_t& lastDirMask,
                                    std::vector<FlatMaskSlot>& maskCache,
                                    tools3000::service::FileViewScratch& dirScratch) -> uint64_t {
        if (!hasSeparableClauses) {
            return 0ULL;
        }
        if (parentFrn == 0) {
            return rootClauseMask;
        }
        if (parentFrn == lastMaskParentFrn) {
            return lastDirMask;
        }
        if (maskCache.empty()) {
            maskCache.resize(kFlatMaskCacheSize);
        }
        const size_t topSlot = hashFrnSlot(parentFrn);
        if (maskCache[topSlot].frn == parentFrn) {
            lastMaskParentFrn = parentFrn;
            lastDirMask = maskCache[topSlot].mask;
            return lastDirMask;
        }

        DWORDLONG chain[kMaxAncestorChainDepth];
        size_t chainLen = 0;
        DWORDLONG cur = parentFrn;
        uint64_t baseMask = rootClauseMask;

        while (cur != 0 && chainLen < kMaxAncestorChainDepth) {
            const size_t s = hashFrnSlot(cur);
            if (maskCache[s].frn == cur) {
                baseMask = maskCache[s].mask;
                break;
            }
            chain[chainLen++] = cur;
            const auto* node = m_Store.find(cur);
            if (!node) {
                break;
            }
            const FileRecord dirRec = m_Store.view(*node, dirScratch);
            const DWORDLONG nextParent = dirRec.parentFileReferenceNumber;
            if (dirRec.fileName.empty() || dirRec.fileName == L"." ||
                nextParent == cur || nextParent == 0) {
                if (dirRec.fileName.empty() || dirRec.fileName == L".") {
                    --chainLen;
                }
                break;
            }
            if (std::find(chain, chain + chainLen, nextParent) != (chain + chainLen)) {
                break;
            }
            cur = nextParent;
        }

        for (size_t idx = chainLen; idx > 0; --idx) {
            const DWORDLONG stepFrn = chain[idx - 1];
            const auto* node = m_Store.find(stepFrn);
            if (node) {
                const FileRecord dirRec = m_Store.view(*node, dirScratch);
                if (!dirRec.fileName.empty() && dirRec.fileName != L".") {
                    baseMask |= expr.computeDirectorySegmentMask(
                        dirRec.fileName, dirRec.pinyinInitials, dirRec.pinyinFull);
                }
            }
            maskCache[hashFrnSlot(stepFrn)] = FlatMaskSlot{stepFrn, baseMask};
        }
        lastMaskParentFrn = parentFrn;
        lastDirMask = baseMask;
        return baseMask;
    };

    auto isAncestorExcludedByPattern = [&](DWORDLONG parentFrn,
                                           DWORDLONG& lastExParentFrn,
                                           bool& lastExResult,
                                           std::unordered_map<DWORDLONG, bool>& exCache,
                                           tools3000::service::FileViewScratch& dirScratch) -> bool {
        if (excludeMatcher.singleSegmentPatterns().empty() || parentFrn == 0) {
            return false;
        }
        if (parentFrn == lastExParentFrn) {
            return lastExResult;
        }
        auto it = exCache.find(parentFrn);
        if (it != exCache.end()) {
            lastExParentFrn = parentFrn;
            lastExResult = it->second;
            return lastExResult;
        }

        DWORDLONG chain[kMaxAncestorChainDepth];
        size_t chainLen = 0;
        DWORDLONG cur = parentFrn;
        bool excluded = false;
        while (cur != 0 && chainLen < kMaxAncestorChainDepth) {
            auto cIt = exCache.find(cur);
            if (cIt != exCache.end()) {
                excluded = cIt->second;
                break;
            }
            chain[chainLen++] = cur;
            const auto* node = m_Store.find(cur);
            if (!node) break;
            const FileRecord dirRec = m_Store.view(*node, dirScratch);
            const DWORDLONG nextParent = dirRec.parentFileReferenceNumber;
            if (dirRec.fileName.empty() || dirRec.fileName == L"." ||
                nextParent == cur || nextParent == 0) {
                if (dirRec.fileName.empty() || dirRec.fileName == L".") {
                    --chainLen;
                }
                break;
            }
            if (std::find(chain, chain + chainLen, nextParent) != (chain + chainLen)) {
                break;
            }
            cur = nextParent;
        }

        for (size_t idx = chainLen; idx > 0; --idx) {
            const DWORDLONG stepFrn = chain[idx - 1];
            if (!excluded) {
                const auto* node = m_Store.find(stepFrn);
                if (node) {
                    const FileRecord dirRec = m_Store.view(*node, dirScratch);
                    if (excludeMatcher.matchesSingleSegmentName(dirRec.fileName, /*isDirectory=*/true)) {
                        excluded = true;
                    }
                }
            }
            exCache.emplace(stepFrn, excluded);
        }
        lastExParentFrn = parentFrn;
        lastExResult = excluded;
        return excluded;
    };

    auto resolveFallbackTier = [&](const tools3000::service::StoredFileRecord& stored,
                                   const FileRecord& record,
                                   uint8_t& outDirClassFlags,
                                   uint8_t& outPathTier,
                                   int& outPriority) {
        if (stored.isTierComputed()) {
            outDirClassFlags = stored.dirClassFlags;
            outPathTier = stored.pathTier();
            outPriority = stored.folderPriority();
            return;
        }
        // Fallback when an incremental orphan node has not yet had hierarchy metadata computed.
        uint8_t parentClassFlags = 0;
        uint8_t parentStateBits = 0;
        int32_t parentPriority = baseDrivePriority;
        if (record.parentFileReferenceNumber != 0) {
            const auto* pNode = m_Store.find(record.parentFileReferenceNumber);
            if (pNode != nullptr) {
                parentClassFlags = pNode->dirClassFlags;
                parentStateBits = pNode->dirStateBits;
                parentPriority = pNode->folderPriority();
            }
        }
        outDirClassFlags = parentClassFlags;
        int32_t computedPrio = parentPriority;
        tools3000::service::computeLeafTierAndPriority(
            record.fileName,
            record.isDirectory,
            record.parentFileReferenceNumber,
            parentClassFlags,
            parentStateBits,
            parentPriority,
            outPathTier,
            computedPrio);
        outPriority = computedPrio;
    };

    enum class CandidateEvalResult : uint8_t {
        Rejected = 0,
        MatchedInMemory = 1,
        NeedsLockFreeStat = 2,
    };

    struct RankedCandidate {
        DWORDLONG id = 0;
        uint32_t recordSlot = tools3000::service::FileIndexStore::kEmptySlot;
        int rank = 7;
        int folderPriority = 200;
        uint8_t pathTier = tools3000::service::kPathTierPrimaryUser;
        bool exactStemMatch = false;
    };

    struct PendingStatCandidate {
        DWORDLONG id = 0;
        uint64_t dirMask = 0;
        std::wstring fileName;
        std::wstring normalizedName;
        std::wstring pinyinInitials;
        std::wstring pinyinFull;
        std::wstring fullPath;
        bool isDirectory = false;
        uint32_t fileAttributes = 0;
        uint64_t fileSize = 0;
        uint64_t creationTime = 0;
        uint64_t lastWriteTime = 0;
        int folderPriority = 200;
        uint8_t pathTier = tools3000::service::kPathTierPrimaryUser;
    };

    auto testCandidate = [&](DWORDLONG id,
                             const tools3000::service::StoredFileRecord& stored,
                             const FileRecord& record,
                             uint64_t dirClauseMask,
                             DWORDLONG& lastExParentFrn,
                             bool& lastExResult,
                             std::unordered_map<DWORDLONG, bool>& localExCache,
                             tools3000::service::FileViewScratch& dirScratch,
                             std::wstring& outBuiltPath,
                             int& outPriority,
                             uint8_t& outPathTier) -> CandidateEvalResult {
        if (excludeOpts.excludeHidden && (record.fileAttributes & FILE_ATTRIBUTE_HIDDEN)) {
            return CandidateEvalResult::Rejected;
        }
        if (excludeOpts.excludeSystem && (record.fileAttributes & FILE_ATTRIBUTE_SYSTEM)) {
            return CandidateEvalResult::Rejected;
        }
        if (excludeOpts.excludeFolders && record.isDirectory) {
            return CandidateEvalResult::Rejected;
        }
        if (!record.isDirectory && (excludeOpts.excludeFiles || excludeOpts.excludeShortcuts)) {
            if (shouldExcludeNonDirRecord(excludeOpts, isShortcutFileNameWide(record.fileName))) {
                return CandidateEvalResult::Rejected;
            }
        }

        // 1. Prune directories and unsupported extensions early for content queries.
        if (expr.hasContentFilter()) {
            if (record.isDirectory) return CandidateEvalResult::Rejected;
            const size_t dotPos = record.fileName.rfind(L'.');
            if (dotPos == std::wstring::npos) return CandidateEvalResult::Rejected;
            const std::wstring_view ext = std::wstring_view(record.fileName).substr(dotPos + 1);
            if (!searchAllowedExts.contains(ext)) {
                return CandidateEvalResult::Rejected;
            }
        }

        bool hasLazyPath = false;
        auto getPath = [&]() -> const std::wstring& {
            if (!hasLazyPath) {
                outBuiltPath = buildFullPath(id);
                hasLazyPath = true;
            }
            return outBuiltPath;
        };

        // 2. Lock-free in-memory evaluation (`P-02` & `U-05`): ZERO disk I/O under `m_MapMutex`,
        // and slash path fragments (`A\B\C`) short-circuit via ancestor bitmask + leaf prefix.
        SearchExpression::InMemoryMatchStatus matchStatus = SearchExpression::InMemoryMatchStatus::Matched;
        if (expr.isFullySeparable()) {
            if (!expr.matchesSeparable(record, driveW, dirClauseMask)) {
                return CandidateEvalResult::Rejected;
            }
        } else {
            matchStatus = expr.evaluateInMemoryWithDirMask(
                record, driveW, dirClauseMask, stored.isMetadataHydrated(), getPath);
            if (matchStatus == SearchExpression::InMemoryMatchStatus::Rejected) {
                return CandidateEvalResult::Rejected;
            }
        }

        // 3. Consume precomputed `dirClassFlags`, `pathTier`, and `folderPriority` in O(1) (`P-02`).
        uint8_t dirClassFlags = 0;
        resolveFallbackTier(stored, record, dirClassFlags, outPathTier, outPriority);

        if (expr.hasContentFilter() &&
            (dirClassFlags & tools3000::service::kDirClassContentSysPruned) != 0) {
            return CandidateEvalResult::Rejected;
        }
        if (!queryExplicitRecycle) {
            if ((dirClassFlags & tools3000::service::kDirClassRecycleBin) != 0 ||
                (record.isDirectory && eqAsciiLower(record.fileName, L"$recycle.bin"))) {
                return CandidateEvalResult::Rejected;
            }
        }
        if (!queryExplicitRecent &&
            (dirClassFlags & tools3000::service::kDirClassRecentDir) != 0) {
            return CandidateEvalResult::Rejected;
        }
        if (!excludeMatcher.empty()) {
            if (isAncestorExcludedByPattern(
                    record.parentFileReferenceNumber, lastExParentFrn, lastExResult, localExCache, dirScratch)) {
                return CandidateEvalResult::Rejected;
            }
            if (excludeMatcher.matchesSingleSegmentName(record.fileName, record.isDirectory)) {
                return CandidateEvalResult::Rejected;
            }
            if (!allExcludePatternsSingleSegment) {
                const std::wstring& p = getPath();
                const std::wstring lowerP = tools3000::service::PathExclusionMatcher::normalizePathForMatch(p);
                if (excludeMatcher.matchesNormalizedFullPath(lowerP, /*checkSingleSegmentInPath=*/false)) {
                    return CandidateEvalResult::Rejected;
                }
            }
        }

        if (matchStatus == SearchExpression::InMemoryMatchStatus::NeedsDiskStat) {
            (void)getPath();
            return CandidateEvalResult::NeedsLockFreeStat;
        }
        return CandidateEvalResult::MatchedInMemory;
    };

    // 相关性与路径分层联合校准（#122 双保险）：
    // 1. 开启 matchPath 时，纯路径或「目录 + 文件名」拼凑命中统一降级至 GenericShortcut 层（不高于全词命中文件名）；
    // 2. 精确全文件名命中（rank == 0，如 Program Files 下的 chrome.exe 或 System32 下的 notepad.exe）
    //    从 SystemAppData 提升至 PrimaryUser 同级，避免用户目录的非精确模糊命中压过目标程序。
    auto effectiveSingleDriveTier = [&expr](uint8_t rawTier, int rank) noexcept -> uint8_t {
        if (expr.isDirectoryFallbackRank(rank)) {
            if (rawTier < tools3000::service::kPathTierGenericShortcut) {
                return tools3000::service::kPathTierGenericShortcut;
            }
            return rawTier;
        }
        if (!expr.hasContentFilter() && rank == 0 &&
            rawTier == tools3000::service::kPathTierSystemAppData) {
            return tools3000::service::kPathTierPrimaryUser;
        }
        return rawTier;
    };

    std::vector<DWORDLONG> candidates;
    bool canNarrow = false;
    {
        std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
        if (generation == m_CachedGeneration && !m_CachedQuery.empty() &&
            !expr.requiresFullPath() &&
            excludeOpts.excludeHidden == m_CachedExcludeHidden &&
            excludeOpts.excludeSystem == m_CachedExcludeSystem &&
            excludeOpts.excludeFolders == m_CachedExcludeFolders &&
            excludeOpts.excludeFiles == m_CachedExcludeFiles &&
            excludeOpts.excludeShortcuts == m_CachedExcludeShortcuts &&
            excludeOpts.patterns == m_CachedExcludePatterns &&
            parseOpts == m_CachedParseOptions &&
            cacheQueryKey.rfind(m_CachedQuery, 0) == 0 &&
            cacheQueryKey.find_first_of(L"*?|/\\: \t\r\n") == std::wstring::npos &&
            m_CachedQuery.find_first_of(L"*?|/\\: \t\r\n") == std::wstring::npos) {
            candidates = m_CachedCandidates;
            canNarrow = true;
        }
    }

    std::vector<RankedCandidate> ranked;
    std::vector<PendingStatCandidate> pendingStatCandidates;
    std::vector<HydratedStat> hydratedStats;

    // `HIGH-14`: Check cancellation at high frequency (every 64 items for regex queries,
    // every 256 items otherwise) so `m_MapMutex` shared lock is promptly released.
    const size_t cancelMask = expr.hasRegexClause() ? 0x3Fu : 0xFFu;

    auto appendPendingStat = [](std::vector<PendingStatCandidate>& vec,
                                DWORDLONG id,
                                uint64_t dirMask,
                                const FileRecord& record,
                                std::wstring&& fullPath,
                                int fPriority,
                                uint8_t pTier) {
        if (vec.size() >= 65536) {
            return;
        }
        const bool sameInitials = (record.pinyinInitials.data() == record.fileName.data());
        const bool sameFull = (record.pinyinFull.data() == record.fileName.data());
        PendingStatCandidate item;
        item.id = id;
        item.dirMask = dirMask;
        item.fileName = std::wstring(record.fileName);
        item.normalizedName = std::wstring(record.normalizedName);
        if (!sameInitials) {
            item.pinyinInitials = std::wstring(record.pinyinInitials);
        }
        if (!sameFull) {
            item.pinyinFull = std::wstring(record.pinyinFull);
        }
        item.fullPath = std::move(fullPath);
        item.isDirectory = record.isDirectory;
        item.fileAttributes = record.fileAttributes;
        item.fileSize = record.fileSize;
        item.creationTime = record.creationTime;
        item.lastWriteTime = record.lastWriteTime;
        item.folderPriority = fPriority;
        item.pathTier = pTier;
        vec.push_back(std::move(item));
    };

    if (canNarrow) {
        std::vector<DWORDLONG> filtered;
        filtered.reserve(std::min<size_t>(candidates.size(), 65536));
        ranked.reserve(std::min<size_t>(candidates.size(), 65536));
        std::vector<FlatMaskSlot> flatMaskCache;
        DWORDLONG lastMaskParentFrn = UINT64_MAX;
        uint64_t lastDirClauseMask = 0;
        std::unordered_map<DWORDLONG, bool> localExCache;
        DWORDLONG lastExParentFrn = UINT64_MAX;
        bool lastExResult = false;
        std::wstring scratchPath;
        tools3000::service::FileViewScratch candScratch;
        tools3000::service::FileViewScratch dirScratch;
        size_t checked = 0;
        for (const auto id : candidates) {
            if (((checked++ & cancelMask) == 0) && isCancelled && isCancelled()) return results;
            const uint32_t slotIdx = m_Store.findSlotIndex(id);
            if (slotIdx == tools3000::service::FileIndexStore::kEmptySlot) continue;
            const auto* stored = m_Store.at(slotIdx);
            if (!stored) continue;
            try {
                const FileRecord record = m_Store.view(*stored, candScratch);
                const uint64_t dirMask = getFastDirClauseMask(
                    record.parentFileReferenceNumber, lastMaskParentFrn, lastDirClauseMask, flatMaskCache, dirScratch);
                int fPriority = 0;
                uint8_t pTier = tools3000::service::kPathTierPrimaryUser;
                scratchPath.clear();
                const CandidateEvalResult eval = testCandidate(
                    id, *stored, record, dirMask, lastExParentFrn, lastExResult, localExCache, dirScratch, scratchPath, fPriority, pTier);
                if (eval == CandidateEvalResult::MatchedInMemory) {
                    filtered.push_back(id);
                    const int rnk = expr.calculateRank(record);
                    const bool exactStem = expr.isExactStemMatch(record);
                    ranked.push_back({id, slotIdx, rnk, fPriority, effectiveSingleDriveTier(pTier, rnk), exactStem});
                } else if (eval == CandidateEvalResult::NeedsLockFreeStat) {
                    appendPendingStat(pendingStatCandidates, id, dirMask, record, std::move(scratchPath), fPriority, pTier);
                }
            } catch (...) {
            }
        }
        candidates = std::move(filtered);
    } else {
        const size_t totalRecords = m_Store.slotCount();
        const unsigned int hwThreads = std::thread::hardware_concurrency();
        unsigned int numThreads = (hwThreads <= 2) ? (std::max)(1u, hwThreads) : (std::min)(hwThreads, 16u);
        if (totalRecords < 10000) numThreads = 1;

        const size_t chunkSize = (totalRecords + numThreads - 1) / numThreads;
        unsigned int activeThreads = 0;
        for (unsigned int t = 0; t < numThreads; ++t) {
            if (t * chunkSize < totalRecords) {
                ++activeThreads;
            }
        }

        std::vector<std::vector<DWORDLONG>> threadCandidates(activeThreads);
        std::vector<std::vector<RankedCandidate>> threadRanked(activeThreads);
        std::vector<std::vector<PendingStatCandidate>> threadPendingStat(activeThreads);
        std::vector<std::vector<FlatMaskSlot>> threadFlatMaskCaches(activeThreads);

        const bool useOptimisticDirPreFilter = expr.isFullySeparable() && hasSeparableClauses;
        const uint64_t negMask = expr.getNegatedSeparableGroupMask();
        uint64_t maximalDirMasks[8] = {rootClauseMask & ~negMask};
        size_t maximalDirMaskCount = 1;

        // Pass 1 (optional): compute directory mask antichain across pooled workers without barriers.
        if (useOptimisticDirPreFilter && activeThreads > 0) {
            std::vector<std::vector<uint64_t>> threadDirMasks(activeThreads);
            tools3000::service::QueryThreadPool::instance().parallelFor(activeThreads, [&](size_t t) {
                const size_t startIdx = t * chunkSize;
                const size_t endIdx = (std::min)(startIdx + chunkSize, totalRecords);
                auto& flatMaskCache = threadFlatMaskCaches[t];
                DWORDLONG lastMaskParentFrn = UINT64_MAX;
                uint64_t lastDirClauseMask = 0;
                auto& localMasks = threadDirMasks[t];
                tools3000::service::FileViewScratch candScratch;
                tools3000::service::FileViewScratch dirScratch;
                for (size_t i = startIdx; i < endIdx; ++i) {
                    if (((i - startIdx) & cancelMask) == 0 && isCancelled && isCancelled()) break;
                    const auto* stored = m_Store.at(i);
                    if (!stored || !stored->isDirectory()) continue;
                    const FileRecord dirRec = m_Store.view(*stored, candScratch);
                    if (dirRec.fileName.empty() || dirRec.fileName == L".") continue;
                    const uint64_t segMask = expr.computeDirectorySegmentMask(
                        dirRec.fileName, dirRec.pinyinInitials, dirRec.pinyinFull);
                    if (segMask != 0) {
                        const uint64_t parentMask = getFastDirClauseMask(
                            dirRec.parentFileReferenceNumber, lastMaskParentFrn, lastDirClauseMask, flatMaskCache, dirScratch);
                        const uint64_t rawFullMask = parentMask | segMask;
                        if ((rawFullMask & negMask) == 0 && rawFullMask != 0 &&
                            std::find(localMasks.begin(), localMasks.end(), rawFullMask) == localMasks.end()) {
                            localMasks.push_back(rawFullMask);
                        }
                    }
                }
            });

            if (isCancelled && isCancelled()) return results;

            std::vector<uint64_t> allMasks;
            if ((rootClauseMask & negMask) == 0) {
                allMasks.push_back(rootClauseMask);
            }
            for (const auto& tm : threadDirMasks) {
                for (uint64_t m : tm) {
                    if (std::find(allMasks.begin(), allMasks.end(), m) == allMasks.end()) {
                        allMasks.push_back(m);
                    }
                }
            }
            std::vector<uint64_t> antichain;
            for (size_t i = 0; i < allMasks.size(); ++i) {
                bool dominated = false;
                for (size_t j = 0; j < allMasks.size(); ++j) {
                    if (i != j && (allMasks[i] & allMasks[j]) == allMasks[i] &&
                        allMasks[i] != allMasks[j]) {
                        dominated = true;
                        break;
                    }
                }
                if (!dominated) {
                    antichain.push_back(allMasks[i]);
                }
            }
            if (antichain.empty()) {
                maximalDirMasks[0] = rootClauseMask & ~negMask;
                maximalDirMaskCount = 1;
            } else if (antichain.size() <= 8) {
                maximalDirMaskCount = antichain.size();
                for (size_t k = 0; k < maximalDirMaskCount; ++k) {
                    maximalDirMasks[k] = antichain[k];
                }
            } else {
                uint64_t unionMask = 0;
                for (uint64_t m : antichain) unionMask |= m;
                maximalDirMasks[0] = unionMask;
                maximalDirMaskCount = 1;
            }
        }

        // Pass 2: scan index shards across reusable `QueryThreadPool` (`P-02`).
        if (activeThreads > 0) {
            tools3000::service::QueryThreadPool::instance().parallelFor(activeThreads, [&](size_t t) {
                const size_t startIdx = t * chunkSize;
                const size_t endIdx = (std::min)(startIdx + chunkSize, totalRecords);
                auto& flatMaskCache = threadFlatMaskCaches[t];
                DWORDLONG lastMaskParentFrn = UINT64_MAX;
                uint64_t lastDirClauseMask = 0;
                auto& localCand = threadCandidates[t];
                auto& localRank = threadRanked[t];
                auto& localPendingStat = threadPendingStat[t];
                localCand.reserve(256);
                localRank.reserve(256);
                std::unordered_map<DWORDLONG, bool> localExCache;
                DWORDLONG lastExParentFrn = UINT64_MAX;
                bool lastExResult = false;
                std::wstring scratchPath;
                tools3000::service::FileViewScratch candScratch;
                tools3000::service::FileViewScratch dirScratch;

                for (size_t i = startIdx; i < endIdx; ++i) {
                    if (((i - startIdx) & cancelMask) == 0 && isCancelled && isCancelled()) break;
                    const auto* stored = m_Store.at(i);
                    if (!stored) continue;
                    const FileRecord record = m_Store.view(*stored, candScratch);
                    if (useOptimisticDirPreFilter) {
                        bool possible = false;
                        for (size_t m = 0; m < maximalDirMaskCount; ++m) {
                            if (expr.matchesSeparable(record, driveW, maximalDirMasks[m])) {
                                possible = true;
                                break;
                            }
                        }
                        if (!possible) {
                            continue;
                        }
                    }
                    const DWORDLONG id = record.fileReferenceNumber;
                    const uint64_t dirMask = getFastDirClauseMask(
                        record.parentFileReferenceNumber, lastMaskParentFrn, lastDirClauseMask, flatMaskCache, dirScratch);
                    int fPriority = 0;
                    uint8_t pTier = tools3000::service::kPathTierPrimaryUser;
                    scratchPath.clear();
                    const CandidateEvalResult eval = testCandidate(
                        id, *stored, record, dirMask, lastExParentFrn, lastExResult, localExCache, dirScratch, scratchPath, fPriority, pTier);
                    if (eval == CandidateEvalResult::MatchedInMemory) {
                        localCand.push_back(id);
                        const int rnk = expr.calculateRank(record);
                        const bool exactStem = expr.isExactStemMatch(record);
                        localRank.push_back({id, static_cast<uint32_t>(i), rnk, fPriority, effectiveSingleDriveTier(pTier, rnk), exactStem});
                    } else if (eval == CandidateEvalResult::NeedsLockFreeStat) {
                        appendPendingStat(localPendingStat, id, dirMask, record, std::move(scratchPath), fPriority, pTier);
                    }
                }
            });
        }

        if (isCancelled && isCancelled()) return results;

        size_t totalFound = 0;
        size_t totalPendingStat = 0;
        for (unsigned int t = 0; t < activeThreads; ++t) {
            totalFound += threadCandidates[t].size();
            totalPendingStat += threadPendingStat[t].size();
        }

        candidates.reserve(totalFound);
        ranked.reserve(totalFound);
        pendingStatCandidates.reserve(totalPendingStat);
        for (unsigned int t = 0; t < activeThreads; ++t) {
            candidates.insert(candidates.end(),
                              std::make_move_iterator(threadCandidates[t].begin()),
                              std::make_move_iterator(threadCandidates[t].end()));
            ranked.insert(ranked.end(),
                          std::make_move_iterator(threadRanked[t].begin()),
                          std::make_move_iterator(threadRanked[t].end()));
            pendingStatCandidates.insert(pendingStatCandidates.end(),
                                         std::make_move_iterator(threadPendingStat[t].begin()),
                                         std::make_move_iterator(threadPendingStat[t].end()));
        }
    }

    const auto compareRank = [&expr, this](const RankedCandidate& a, const RankedCandidate& b) {
        if (a.pathTier != b.pathTier) return a.pathTier < b.pathTier;
        if (a.rank != b.rank) return a.rank < b.rank;
        if (a.exactStemMatch != b.exactStemMatch) return a.exactStemMatch > b.exactStemMatch;
        if (a.folderPriority != b.folderPriority) return a.folderPriority > b.folderPriority;
        const auto* recA = m_Store.at(a.recordSlot);
        const auto* recB = m_Store.at(b.recordSlot);
        if (!recA || !recB) return recA != nullptr;
        if (expr.hasContentFilter()) {
            return recA->lastWriteSec > recB->lastWriteSec;
        }
        if (recA->lastWriteSec != recB->lastWriteSec) {
            return recA->lastWriteSec > recB->lastWriteSec;
        }
        if (recA->nameLength() != recB->nameLength()) {
            return recA->nameLength() < recB->nameLength();
        }
        const int cmp = m_Store.compareNamesIgnoreCase(*recA, *recB);
        if (cmp != 0) return cmp < 0;
        return m_Store.compareNamesExact(*recA, *recB) < 0;
    };

    std::vector<DWORDLONG> resultIds;
    std::vector<uint8_t> resultHydrated;

    if (pendingStatCandidates.empty()) {
        if (isCancelled && isCancelled()) return results;
        const size_t resultCount = std::min(ranked.size(), static_cast<size_t>(limit));
        if (resultCount < ranked.size()) {
            std::partial_sort(ranked.begin(), ranked.begin() + resultCount, ranked.end(), compareRank);
        } else {
            std::sort(ranked.begin(), ranked.end(), compareRank);
        }

        {
            std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
            if (!expr.requiresFullPath() &&
                cacheQueryKey.find_first_of(L"*?|/\\: \t\r\n") == std::wstring::npos) {
                m_CachedQuery = cacheQueryKey;
                m_CachedCandidates = std::move(candidates);
                m_CachedGeneration = generation;
                m_CachedExcludeHidden = excludeOpts.excludeHidden;
                m_CachedExcludeSystem = excludeOpts.excludeSystem;
                m_CachedExcludeFolders = excludeOpts.excludeFolders;
                m_CachedExcludeFiles = excludeOpts.excludeFiles;
                m_CachedExcludeShortcuts = excludeOpts.excludeShortcuts;
                m_CachedExcludePatterns = excludeOpts.patterns;
                m_CachedParseOptions = parseOpts;
            } else {
                m_CachedQuery.clear();
                m_CachedCandidates.clear();
                m_CachedExcludePatterns.clear();
            }
        }

        results.reserve(resultCount);
        resultIds.reserve(resultCount);
        resultHydrated.reserve(resultCount);
        for (size_t i = 0; i < resultCount; ++i) {
            const auto& candidate = ranked[i];
            const auto* rec = m_Store.at(candidate.recordSlot);
            if (!rec) continue;
            results.push_back(SearchResult{
                m_Store.copyFileName(*rec),
                buildFullPath(candidate.id),
                rec->isDirectory(),
                m_Store.fileSizeOf(*rec),
                m_Store.creationTimeOf(*rec),
                m_Store.lastWriteTimeOf(*rec),
                candidate.rank,
                candidate.folderPriority,
                candidate.pathTier,
                0ULL,
                rec->unpackAttributes(),
            });
            resultIds.push_back(candidate.id);
            resultHydrated.push_back(rec->isMetadataHydrated() ? 1u : 0u);
        }

        // Never hold the index lock across filesystem I/O.
        lock.unlock();
    } else {
        // Materialize in-memory matches before unlocking `m_MapMutex`, then resolve
        // unhydrated `size:` / `dm:` candidates in parallel strictly OUTSIDE `m_MapMutex` (`P-02`).
        struct OwnedRankedItem {
            DWORDLONG id = 0;
            std::wstring fileName;
            std::wstring fullPath;
            bool isDirectory = false;
            uint64_t fileSize = 0;
            uint64_t creationTime = 0;
            uint64_t lastWriteTime = 0;
            int rank = 7;
            int folderPriority = 200;
            uint8_t pathTier = tools3000::service::kPathTierPrimaryUser;
            uint32_t fileAttributes = 0;
            bool metadataHydrated = false;
            bool exactStemMatch = false;
        };

        std::vector<OwnedRankedItem> ownedRanked;
        ownedRanked.reserve(ranked.size() + pendingStatCandidates.size());
        for (const auto& r : ranked) {
            const auto* rec = m_Store.at(r.recordSlot);
            if (!rec) continue;
            ownedRanked.push_back(OwnedRankedItem{
                r.id,
                m_Store.copyFileName(*rec),
                buildFullPath(r.id),
                rec->isDirectory(),
                m_Store.fileSizeOf(*rec),
                m_Store.creationTimeOf(*rec),
                m_Store.lastWriteTimeOf(*rec),
                r.rank,
                r.folderPriority,
                r.pathTier,
                rec->unpackAttributes(),
                rec->isMetadataHydrated(),
                r.exactStemMatch,
            });
        }
        {
            std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
            m_CachedQuery.clear();
            m_CachedCandidates.clear();
            m_CachedExcludePatterns.clear();
        }

        // Release `m_MapMutex` BEFORE any disk stat calls so `UsnListenerLoop` never blocks!
        lock.unlock();

        if (isCancelled && isCancelled()) return results;

        const size_t pendingCount = pendingStatCandidates.size();
        const size_t statBatchSize = 64;
        const size_t numStatBatches = (pendingCount + statBatchSize - 1) / statBatchSize;
        std::vector<std::vector<OwnedRankedItem>> batchMatched(numStatBatches);
        std::vector<std::vector<HydratedStat>> batchHydrated(numStatBatches);

        tools3000::service::QueryThreadPool::instance().parallelFor(numStatBatches, [&](size_t bIdx) {
            const size_t start = bIdx * statBatchSize;
            const size_t end = (std::min)(start + statBatchSize, pendingCount);
            auto& localHits = batchMatched[bIdx];
            auto& localStats = batchHydrated[bIdx];
            for (size_t k = start; k < end; ++k) {
                if (isCancelled && isCancelled()) break;
                auto& item = pendingStatCandidates[k];
                uint64_t fSize = item.fileSize;
                uint64_t cTime = item.creationTime;
                uint64_t mTime = item.lastWriteTime;
                const bool statOk = queryFrnDiskMetadata(item.id, item.fullPath, fSize, cTime, mTime);
                if (statOk) {
                    item.fileSize = fSize;
                    item.creationTime = cTime;
                    item.lastWriteTime = mTime;
                    localStats.push_back(HydratedStat{item.id, fSize, cTime, mTime});
                } else if (isRealTimeValidationEnabled()) {
                    continue;
                }

                FileRecord viewRec{};
                viewRec.fileReferenceNumber = item.id;
                viewRec.fileName = item.fileName;
                viewRec.normalizedName = item.normalizedName;
                viewRec.pinyinInitials = item.pinyinInitials.empty()
                    ? std::wstring_view(item.fileName)
                    : std::wstring_view(item.pinyinInitials);
                viewRec.pinyinFull = !item.pinyinFull.empty()
                    ? std::wstring_view(item.pinyinFull)
                    : (item.pinyinInitials.empty() ? std::wstring_view(item.fileName) : std::wstring_view{});
                viewRec.isDirectory = item.isDirectory;
                viewRec.fileAttributes = item.fileAttributes;
                viewRec.fileSize = item.fileSize;
                viewRec.creationTime = item.creationTime;
                viewRec.lastWriteTime = item.lastWriteTime;

                const auto status = expr.evaluateInMemoryWithDirMask(
                    viewRec, driveW, item.dirMask, /*isMetadataHydrated=*/true,
                    [&item]() { return item.fullPath; });
                if (status == SearchExpression::InMemoryMatchStatus::Matched) {
                    const int rnk = expr.calculateRank(viewRec);
                    const bool exactStem = expr.isExactStemMatch(viewRec);
                    localHits.push_back(OwnedRankedItem{
                        item.id,
                        std::move(item.fileName),
                        std::move(item.fullPath),
                        item.isDirectory,
                        item.fileSize,
                        item.creationTime,
                        item.lastWriteTime,
                        rnk,
                        item.folderPriority,
                        effectiveSingleDriveTier(item.pathTier, rnk),
                        item.fileAttributes,
                        statOk,
                        exactStem,
                    });
                }
            }
        });

        if (isCancelled && isCancelled()) return results;

        for (size_t bIdx = 0; bIdx < numStatBatches; ++bIdx) {
            ownedRanked.insert(ownedRanked.end(),
                               std::make_move_iterator(batchMatched[bIdx].begin()),
                               std::make_move_iterator(batchMatched[bIdx].end()));
            hydratedStats.insert(hydratedStats.end(),
                                 batchHydrated[bIdx].begin(),
                                 batchHydrated[bIdx].end());
        }

        const auto compareOwned = [&expr](const OwnedRankedItem& a, const OwnedRankedItem& b) {
            if (a.pathTier != b.pathTier) return a.pathTier < b.pathTier;
            if (a.rank != b.rank) return a.rank < b.rank;
            if (a.exactStemMatch != b.exactStemMatch) return a.exactStemMatch > b.exactStemMatch;
            if (expr.hasContentFilter()) {
                if (a.folderPriority != b.folderPriority) return a.folderPriority > b.folderPriority;
                return a.lastWriteTime > b.lastWriteTime;
            }
            if (a.folderPriority != b.folderPriority) return a.folderPriority > b.folderPriority;
            if (a.lastWriteTime != b.lastWriteTime) return a.lastWriteTime > b.lastWriteTime;
            if (a.fileName.size() != b.fileName.size()) return a.fileName.size() < b.fileName.size();
            const int cmp = _wcsnicmp(a.fileName.data(), b.fileName.data(), a.fileName.size());
            if (cmp != 0) return cmp < 0;
            return a.fileName < b.fileName;
        };

        const size_t resultCount = std::min(ownedRanked.size(), static_cast<size_t>(limit));
        if (resultCount < ownedRanked.size()) {
            std::partial_sort(ownedRanked.begin(), ownedRanked.begin() + resultCount, ownedRanked.end(), compareOwned);
        } else {
            std::sort(ownedRanked.begin(), ownedRanked.end(), compareOwned);
        }

        results.reserve(resultCount);
        resultIds.reserve(resultCount);
        resultHydrated.reserve(resultCount);
        for (size_t i = 0; i < resultCount; ++i) {
            auto& item = ownedRanked[i];
            results.push_back(SearchResult{
                std::move(item.fileName),
                std::move(item.fullPath),
                item.isDirectory,
                item.fileSize,
                item.creationTime,
                item.lastWriteTime,
                item.rank,
                item.folderPriority,
                item.pathTier,
                0ULL,
                item.fileAttributes,
            });
            resultIds.push_back(item.id);
            resultHydrated.push_back(item.metadataHydrated ? 1u : 0u);
        }
    }

    std::vector<SearchResult> validatedResults;
    validatedResults.reserve(results.size());
    std::vector<DWORDLONG> ghostFrns;
    const bool validateDiskExistence = isRealTimeValidationEnabled();
    const bool usnListening = m_IsListening.load(std::memory_order_acquire);

    // Bounded viewport-first disk hydration:
    // Previously `maxResultLimit == 0` expanded to 10,000 results/volume and synchronously invoked
    // `GetFileAttributesExW` on EVERY hit, causing 4s..20s stalls on mechanical HDDs.
    // Now shadow-path filtering runs 100% in memory, while disk stat hydration is strictly
    // bounded to the top viewport hits within a hard latency budget (24 hits / 50ms on HDD,
    // 100 hits / 80ms on SSD) so every search returns in milliseconds.
    constexpr size_t kHddDiskHydrateMaxItems = 24;
    constexpr size_t kSsdDiskHydrateMaxItems = 100;
    constexpr size_t kHddUsnTrustedTopWindow = 16;
    constexpr size_t kSsdUsnTrustedTopWindow = 48;
    constexpr auto kHddDiskHydrateBudget = std::chrono::milliseconds(50);
    constexpr auto kSsdDiskHydrateBudget = std::chrono::milliseconds(80);

    const size_t maxDiskStats = m_IsRotationalDisk ? kHddDiskHydrateMaxItems : kSsdDiskHydrateMaxItems;
    const size_t usnTrustedTop = m_IsRotationalDisk ? kHddUsnTrustedTopWindow : kSsdUsnTrustedTopWindow;
    const auto diskHydrateBudget = m_IsRotationalDisk ? kHddDiskHydrateBudget : kSsdDiskHydrateBudget;
    const auto hydrateStartTime = std::chrono::steady_clock::now();
    size_t diskStatsPerformed = 0;
    bool diskHydrateBudgetExhausted = false;

    for (size_t i = 0; i < results.size(); ++i) {
        if (isCancelled && isCancelled()) {
            validatedResults.clear();
            break;
        }
        if (results[i].fullPath.empty()) {
            if (validateDiskExistence) {
                ghostFrns.push_back(resultIds[i]);
            }
            continue;
        }
        if (isRejectedShadowPath(results[i].fullPath, queryExplicitRecycle, queryExplicitRecent)) {
            if (validateDiskExistence && !queryExplicitRecycle &&
                (results[i].fullPath.find(L"$Recycle.Bin") != std::wstring::npos ||
                 results[i].fullPath.find(L"$RECYCLE.BIN") != std::wstring::npos)) {
                ghostFrns.push_back(resultIds[i]);
            }
            continue;
        }

        const bool alreadyHydrated = (i < resultHydrated.size() && resultHydrated[i] != 0);
        const bool skipViaUsnTrust = usnListening && alreadyHydrated && (validatedResults.size() >= usnTrustedTop);
        const bool shouldDiskStat = !diskHydrateBudgetExhausted &&
                                    !skipViaUsnTrust &&
                                    (diskStatsPerformed < maxDiskStats);
        if (!shouldDiskStat) {
            validatedResults.push_back(std::move(results[i]));
            continue;
        }

        const bool neededStat = !alreadyHydrated ||
                                (!results[i].isDirectory && results[i].fileSize == 0) ||
                                (results[i].lastWriteTime == 0);
        const HydrateResult status = hydrateResultProperties(results[i]);
        ++diskStatsPerformed;
        if ((diskStatsPerformed & 0x03u) == 0 &&
            (std::chrono::steady_clock::now() - hydrateStartTime) >= diskHydrateBudget) {
            diskHydrateBudgetExhausted = true;
        }

        if (status == HydrateResult::Valid) {
            if (neededStat && (results[i].fileSize != 0 || results[i].lastWriteTime != 0)) {
                hydratedStats.push_back(HydratedStat{
                    resultIds[i],
                    results[i].fileSize,
                    results[i].creationTime,
                    results[i].lastWriteTime
                });
            }
            validatedResults.push_back(std::move(results[i]));
        } else if (status == HydrateResult::GhostNotFound) {
            if (validateDiskExistence) {
                ghostFrns.push_back(resultIds[i]);
            } else {
                // In mock / in-memory test mode without physical files on disk, keep the mock result
                validatedResults.push_back(std::move(results[i]));
            }
        }
    }

    if (!ghostFrns.empty() || !hydratedStats.empty()) {
        std::unique_lock writeLock(m_MapMutex);
        for (const auto& st : hydratedStats) {
            m_Store.updateMetadata(st.frn, st.fileSize, st.creationTime, st.lastWriteTime);
        }
        bool anyErased = false;
        for (DWORDLONG ghostId : ghostFrns) {
            anyErased = m_Store.erase(ghostId) || anyErased;
        }
        if (anyErased) {
            m_Store.compactIfSparse();
            m_FileCount.store(m_Store.size(), std::memory_order_release);
            m_IndexGeneration.fetch_add(1, std::memory_order_release);
            std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
            m_CachedQuery.clear();
            m_CachedCandidates.clear();
            m_CachedExcludePatterns.clear();
        }
    }
    return validatedResults;
}

std::vector<ContentCandidate> MftParser::CollectContentCandidates(
    const SearchExpression& fileFilterExpr,
    const ContentCandidateOptions& options,
    const CancellationCheck& isCancelled
) const {
    std::vector<ContentCandidate> collected;
    if (isCancelled && isCancelled()) return collected;

    constexpr uint64_t MaxContentCandidateBytes = 100ULL * 1024ULL * 1024ULL;
    const std::wstring& normQuery = fileFilterExpr.getNormalizedQuery();
    const bool explicitRecycle = normQuery.find(L"recycle") != std::wstring::npos;
    const bool explicitRecent = normQuery.find(L"recent") != std::wstring::npos ||
                                normQuery.find(L"lnk") != std::wstring::npos;
    const bool explicitWindows = normQuery.find(L"windows") != std::wstring::npos ||
                                 normQuery.find(L"winsxs") != std::wstring::npos ||
                                 normQuery.find(L"system32") != std::wstring::npos;
    const bool explicitSystemDirs = explicitWindows ||
                                    normQuery.find(L"appdata") != std::wstring::npos ||
                                    normQuery.find(L"programdata") != std::wstring::npos ||
                                    normQuery.find(L"program files") != std::wstring::npos ||
                                    normQuery.find(L"program") != std::wstring::npos;
    const bool explicitNodeModules = normQuery.find(L"node_modules") != std::wstring::npos ||
                                     normQuery.find(L"bower_components") != std::wstring::npos;
    const bool explicitVcs = normQuery.find(L".git") != std::wstring::npos ||
                             normQuery.find(L".svn") != std::wstring::npos;
    const bool explicitCache = normQuery.find(L"cache") != std::wstring::npos ||
                               normQuery.find(L"pycache") != std::wstring::npos ||
                               normQuery.find(L"gradle") != std::wstring::npos ||
                               normQuery.find(L"webview") != std::wstring::npos ||
                               normQuery.find(L"gemini") != std::wstring::npos ||
                               normQuery.find(L"cursor") != std::wstring::npos ||
                               normQuery.find(L"codex") != std::wstring::npos ||
                               normQuery.find(L"claude") != std::wstring::npos ||
                               normQuery.find(L"copilot") != std::wstring::npos ||
                               normQuery.find(L"windsurf") != std::wstring::npos ||
                               normQuery.find(L".tmp") != std::wstring::npos ||
                               normQuery.find(L"backup") != std::wstring::npos ||
                               normQuery.find(L"vscode") != std::wstring::npos;
    const bool explicitDeps = normQuery.find(L"venv") != std::wstring::npos ||
                              normQuery.find(L"site-packages") != std::wstring::npos ||
                              normQuery.find(L"cargo") != std::wstring::npos ||
                              normQuery.find(L"rustup") != std::wstring::npos ||
                              normQuery.find(L"nuget") != std::wstring::npos ||
                              normQuery.find(L"vcpkg") != std::wstring::npos ||
                              normQuery.find(L"pkg") != std::wstring::npos ||
                              normQuery.find(L"sdk") != std::wstring::npos ||
                              normQuery.find(L"ndk") != std::wstring::npos ||
                              normQuery.find(L"jdk") != std::wstring::npos ||
                              normQuery.find(L"jre") != std::wstring::npos ||
                              normQuery.find(L"groovy") != std::wstring::npos ||
                              normQuery.find(L"python") != std::wstring::npos ||
                              normQuery.find(L"m2") != std::wstring::npos ||
                              normQuery.find(L"pub-cache") != std::wstring::npos ||
                              normQuery.find(L"packages") != std::wstring::npos;
    const bool explicitBuild = normQuery.find(L"target") != std::wstring::npos ||
                               normQuery.find(L"cmakefiles") != std::wstring::npos ||
                               normQuery.find(L"build") != std::wstring::npos ||
                               normQuery.find(L"dist") != std::wstring::npos ||
                               normQuery.find(L"release") != std::wstring::npos ||
                               normQuery.find(L"coverage") != std::wstring::npos ||
                               normQuery.find(L"obj") != std::wstring::npos;
    const bool explicitLock = normQuery.find(L"lock") != std::wstring::npos;
    const bool explicitLog = normQuery.find(L"log") != std::wstring::npos;

    tools3000::service::PathExclusionMatcher contentExcludeMatcher;
    contentExcludeMatcher.compile(options.excludeOpts.patterns);

    struct NormalizedDialogPriority {
        std::wstring pathLower;
        double score = 0.0;
    };
    std::vector<NormalizedDialogPriority> normalizedPriorities;
    normalizedPriorities.reserve(options.dialogPriorities.size());
    for (const auto& [rawPath, rawScore] : options.dialogPriorities) {
        std::wstring clean = normalize(rawPath);
        while (clean.size() > 3 && (clean.back() == L'\\' || clean.back() == L'/')) {
            clean.pop_back();
        }
        if (!clean.empty()) {
            normalizedPriorities.push_back(NormalizedDialogPriority{std::move(clean), rawScore});
        }
    }

    const auto allowedExts =
        tools3000::service::content::ContentSearchEngine::instance().buildAllowedExtensionSnapshot(
            options.formatFilter);
    if (allowedExts.maxExtLength == 0) {
        return collected;
    }

    FILETIME collectNowFt{};
    GetSystemTimeAsFileTime(&collectNowFt);
    const uint64_t collectNowU64 = (static_cast<uint64_t>(collectNowFt.dwHighDateTime) << 32) |
                                   static_cast<uint64_t>(collectNowFt.dwLowDateTime);

    std::shared_lock lock(m_MapMutex);
    const size_t totalSlots = m_Store.slotCount();
    if (totalSlots == 0) return collected;

    struct CachedFolderNode {
        bool pruned = false;
        uint64_t dirClauseMask = 0;
        std::wstring fullDirPath;
        std::wstring lowerDirPath;
        double basePriority = 200.0;
    };

    const bool hasFileFilter = !fileFilterExpr.isEmpty();
    const bool filterHasSeparableGroups = hasFileFilter && fileFilterExpr.hasSeparablePathGroups();
    const bool filterIsFullySeparable = hasFileFilter && fileFilterExpr.isFullySeparable();

    const bool isNonSystemDrive = (m_DriveLetter != 'C' && m_DriveLetter != 'c');
    const wchar_t driveW = static_cast<wchar_t>(m_DriveLetter);
    const uint64_t rootContentClauseMask = filterHasSeparableGroups
        ? fileFilterExpr.computeDirectorySegmentMask(std::wstring_view(&driveW, 1))
        : 0ULL;

    auto resolveFolderNode = [&](DWORDLONG parentFrn,
                                 std::unordered_map<DWORDLONG, CachedFolderNode>& folderCache,
                                 tools3000::service::FileViewScratch& dirScratch) -> const CachedFolderNode& {
        auto it = folderCache.find(parentFrn);
        if (it != folderCache.end()) {
            return it->second;
        }

        CachedFolderNode node;
        node.dirClauseMask = rootContentClauseMask;
        if (parentFrn == 0) {
            node.fullDirPath = {driveW, L':'};
            node.lowerDirPath = {static_cast<wchar_t>(std::towlower(driveW)), L':'};
            node.basePriority = isNonSystemDrive ? 2500.0 : 900.0;
            return folderCache.emplace(parentFrn, std::move(node)).first->second;
        }

        std::vector<const tools3000::service::StoredFileRecord*> segments;
        segments.reserve(16);
        bool prunedByAlwaysNoise = false;
        bool prunedByDevNoise = false;
        bool hasSystemProgramSeg = false;
        bool hasAppDataSeg = false;
        bool hasWorkspaceSeg = false;
        bool hasDesktopSeg = false;
        bool hasDocsSeg = false;
        bool hasDownloadsSeg = false;
        bool hasUsersSeg = false;
        bool hasChatSeg = false;
        bool hasLowValueSeg = false;
        bool hasSecondaryArtifactSeg = false;
        bool hasHiddenDotSeg = false;
        bool hasPkgSeg = false;
        bool hasModSeg = false;
        bool hasPythonRootSeg = false;
        bool hasLibSeg = false;
        bool hasSdkRootSeg = false;

        DWORDLONG visited[512];
        size_t visitedLen = 0;
        DWORDLONG cur = parentFrn;
        for (size_t depth = 0; depth < 512; ++depth) {
            if (visitedLen < 512) {
                visited[visitedLen++] = cur;
            }
            const auto* storedDir = m_Store.find(cur);
            if (!storedDir) break;
            const FileRecord dirRec = m_Store.view(*storedDir, dirScratch);
            if (!dirRec.fileName.empty() && dirRec.fileName != L".") {
                if (filterHasSeparableGroups) {
                    node.dirClauseMask |= fileFilterExpr.computeDirectorySegmentMask(
                        dirRec.fileName, dirRec.pinyinInitials, dirRec.pinyinFull);
                }
                segments.push_back(storedDir);
                const std::wstring segNorm = normalize(dirRec.fileName);
                if (segNorm.size() >= 2 && segNorm[0] == L'.') {
                    hasHiddenDotSeg = true;
                }
                if (segNorm == L"pkg") hasPkgSeg = true;
                if (segNorm == L"mod") hasModSeg = true;
                if (segNorm == L"lib") hasLibSeg = true;
                if (segNorm.starts_with(L"python3") || segNorm.starts_with(L"python2") ||
                    segNorm == L"python" || segNorm.starts_with(L"anaconda") ||
                    segNorm.starts_with(L"miniconda")) {
                    hasPythonRootSeg = true;
                }
                if (segNorm.find(L"androidsdk") != std::wstring::npos ||
                    segNorm.find(L"andriodsdk") != std::wstring::npos ||
                    segNorm.find(L"android-sdk") != std::wstring::npos ||
                    segNorm.find(L"android_sdk") != std::wstring::npos ||
                    segNorm == L"sdk" || segNorm == L"sdks" || segNorm == L"ndk") {
                    hasSdkRootSeg = true;
                }
                if (!explicitRecycle &&
                    (segNorm == L"$recycle.bin" || segNorm == L"system volume information")) {
                    prunedByAlwaysNoise = true;
                } else if (!explicitWindows &&
                           (segNorm == L"winsxs" || segNorm == L"servicing" ||
                            segNorm == L"prefetch" || segNorm == L"driverstore")) {
                    prunedByAlwaysNoise = true;
                } else if (!explicitNodeModules &&
                           (segNorm == L"node_modules" || segNorm == L"bower_components" ||
                            segNorm == L"jspm_packages")) {
                    prunedByAlwaysNoise = true;
                } else if (!explicitVcs &&
                           (segNorm == L".git" || segNorm == L".svn" || segNorm == L".hg")) {
                    prunedByAlwaysNoise = true;
                } else if (!explicitCache &&
                           (segNorm == L"gpucache" || segNorm == L"code cache" ||
                            segNorm == L"shadercache" || segNorm == L"dawncache" ||
                            segNorm == L"dawnwebgpucache" || segNorm == L"inetcache" ||
                            segNorm == L"webcache" || segNorm == L"cefcache" ||
                            segNorm == L"browsercache" || segNorm == L"ebwebview" ||
                            segNorm == L"webview2" || segNorm == L"crashpad" ||
                            segNorm == L"__pycache__" || segNorm == L".pytest_cache" ||
                            segNorm == L".mypy_cache" || segNorm == L".ruff_cache" ||
                            segNorm == L".parcel-cache" || segNorm == L".vite" ||
                            segNorm == L".pnpm-store" || segNorm == L".yarn" ||
                            segNorm == L"npm-cache" || segNorm == L"go-build" ||
                            segNorm == L".gradle" || segNorm == L".gemini" ||
                            segNorm == L".cursor" || segNorm == L".vscode-server" ||
                            segNorm == L".codex" || segNorm == L".claude" ||
                            segNorm == L".copilot" || segNorm == L".windsurf" ||
                            segNorm == L".trae" || segNorm == L".aider" ||
                            segNorm == L".tmp" || segNorm == L".temp" ||
                            segNorm == L".cache" || segNorm == L".npm" ||
                            segNorm == L".pnpm" || segNorm == L".bun" ||
                            segNorm == L".deno" || segNorm == L".local" ||
                            segNorm.starts_with(L"plugins-backup-"))) {
                    prunedByAlwaysNoise = true;
                } else if (!explicitDeps &&
                           (segNorm == L".venv" || segNorm == L"venv" ||
                            segNorm == L"site-packages" || segNorm == L"dist-packages" ||
                            segNorm == L".tox" || segNorm == L".nox" ||
                            segNorm == L".cargo" || segNorm == L".rustup" ||
                            segNorm == L".nuget" || segNorm == L".m2" ||
                            segNorm == L".ivy2" || segNorm == L".sbt" ||
                            segNorm == L".pub-cache" || segNorm == L".dart_tool" ||
                            segNorm == L".conda" || segNorm == L"vcpkg" ||
                            segNorm == L"vcpkg_installed" || segNorm == L"ndk" ||
                            segNorm.starts_with(L"jdk") || segNorm.starts_with(L"jre") ||
                            segNorm.starts_with(L"groovy-"))) {
                    prunedByDevNoise = true;
                } else if (!explicitBuild &&
                           (segNorm == L"target" || segNorm == L"cmakefiles" ||
                            segNorm == L"obj" || segNorm == L"build-x64" ||
                            segNorm == L"build-arm64" || segNorm == L".next" ||
                            segNorm == L".nuxt" || segNorm == L".svelte-kit" ||
                            segNorm == L".turbo" || segNorm == L".output" ||
                            segNorm == L"coverage" || segNorm == L"playwright-report" ||
                            segNorm == L"test-results")) {
                    prunedByDevNoise = true;
                } else if (segNorm == L"temp" || segNorm == L"tmp" || segNorm == L".vs" ||
                           segNorm == L"cache" || segNorm == L"caches") {
                    hasLowValueSeg = true;
                } else if (!explicitBuild &&
                           (segNorm == L"dist" || segNorm == L"out" ||
                            segNorm == L"build" || segNorm == L".build" ||
                            segNorm == L"release" || segNorm == L"debug" ||
                            segNorm == L"vendor" || segNorm == L"third_party" ||
                            segNorm == L"thirdparty" || segNorm == L"3rdparty" ||
                            segNorm == L"sapb1help" || segNorm == L"javadoc" ||
                            segNorm == L"apidocs")) {
                    hasSecondaryArtifactSeg = true;
                } else if (segNorm == L"xwechat_files" || segNorm == L"xwechat" ||
                           segNorm == L"wechat files" || segNorm == L"tencent files" ||
                           segNorm == L"nt_qq" || segNorm == L"wxwork" || segNorm == L"wecom" ||
                           segNorm == L"dingtalk" || segNorm == L"feishu" || segNorm == L"lark" ||
                           segNorm == L"telegram desktop" || segNorm == L"filestorage" ||
                           segNorm == L"file_recv" || segNorm == L"filerecv" || segNorm == L"msgattach") {
                    hasChatSeg = true;
                } else if (segNorm == L"appdata") {
                    hasAppDataSeg = true;
                } else if (segNorm == L"programdata" || segNorm == L"program files" ||
                           segNorm == L"program files (x86)" || segNorm == L"windows") {
                    hasSystemProgramSeg = true;
                } else if (segNorm == L"desktop") {
                    hasDesktopSeg = true;
                } else if (segNorm == L"documents") {
                    hasDocsSeg = true;
                } else if (segNorm == L"downloads") {
                    hasDownloadsSeg = true;
                } else if (segNorm == L"users") {
                    hasUsersSeg = true;
                } else if (segNorm == L"repo" || segNorm == L"repos" || segNorm == L"workspace" ||
                           segNorm == L"projects" || segNorm == L"work" || segNorm == L"docs" ||
                           segNorm == L"code" || segNorm == L"src" || segNorm == L"source" ||
                           segNorm == L"dev" || segNorm == L"github") {
                    hasWorkspaceSeg = true;
                }
            }
            if (dirRec.parentFileReferenceNumber == cur || dirRec.parentFileReferenceNumber == 0) {
                break;
            }
            if (std::find(visited, visited + visitedLen, dirRec.parentFileReferenceNumber) !=
                (visited + visitedLen)) {
                break;
            }
            cur = dirRec.parentFileReferenceNumber;
        }

        // 组合路径型三方依赖/SDK 剪枝：例如 go\pkg\mod、Python314\Lib、AndroidSDK\*
        if (!explicitDeps) {
            if ((hasPkgSeg && hasModSeg) || (hasPythonRootSeg && hasLibSeg) || hasSdkRootSeg) {
                prunedByDevNoise = true;
            }
        }

        node.fullDirPath.reserve(128);
        node.fullDirPath.push_back(driveW);
        node.fullDirPath.push_back(L':');
        for (auto rIt = segments.rbegin(); rIt != segments.rend(); ++rIt) {
            node.fullDirPath.push_back(L'\\');
            m_Store.appendNameTo(**rIt, node.fullDirPath);
        }
        node.lowerDirPath = normalize(node.fullDirPath);

        if (prunedByAlwaysNoise ||
            tools3000::service::SensitivePathGuard::isSensitiveCredentialDirectoryPath(node.lowerDirPath)) {
            node.pruned = true;
            return folderCache.emplace(parentFrn, std::move(node)).first->second;
        }

        double bestDialogBoost = 0.0;
        double multiHitBonus = 0.0;
        size_t matchedDialogCount = 0;
        for (const auto& dp : normalizedPriorities) {
            const bool isBoundaryPrefix =
                (node.lowerDirPath.size() == dp.pathLower.size() && node.lowerDirPath == dp.pathLower) ||
                (node.lowerDirPath.size() > dp.pathLower.size() &&
                 node.lowerDirPath.starts_with(dp.pathLower) &&
                 node.lowerDirPath[dp.pathLower.size()] == L'\\');
            if (isBoundaryPrefix) {
                ++matchedDialogCount;
                const double specificity =
                    static_cast<double>((std::min<size_t>)(dp.pathLower.size(), 120)) * 30.0;
                const double candidateBoost = dp.score + specificity;
                if (candidateBoost > bestDialogBoost) {
                    bestDialogBoost = candidateBoost;
                }
                if (matchedDialogCount > 1) {
                    multiHitBonus = (std::min)(1200.0, multiHitBonus + 400.0);
                }
            }
        }
        const bool explicitlyPinnedByDialog = (matchedDialogCount > 0);

        if (prunedByDevNoise) {
            node.pruned = true;
            return folderCache.emplace(parentFrn, std::move(node)).first->second;
        }

        if (!explicitSystemDirs && !explicitlyPinnedByDialog) {
            if (hasSystemProgramSeg || (hasAppDataSeg && !hasChatSeg)) {
                node.pruned = true;
                return folderCache.emplace(parentFrn, std::move(node)).first->second;
            }
        }

        if (!explicitWindows &&
            (node.lowerDirPath.find(L"\\windows\\system32") != std::wstring::npos ||
             node.lowerDirPath.find(L"\\windows\\syswow64") != std::wstring::npos ||
             node.lowerDirPath.find(L"\\windows\\installer") != std::wstring::npos)) {
            node.pruned = true;
            return folderCache.emplace(parentFrn, std::move(node)).first->second;
        }
        if (!explicitRecent &&
            (node.lowerDirPath.find(L"\\microsoft\\windows\\recent") != std::wstring::npos ||
             node.lowerDirPath.find(L"\\microsoft\\office\\recent") != std::wstring::npos)) {
            node.pruned = true;
            return folderCache.emplace(parentFrn, std::move(node)).first->second;
        }

        if (!contentExcludeMatcher.empty()) {
            if (contentExcludeMatcher.matchesNormalizedFullPath(node.lowerDirPath, /*checkSingleSegmentInPath=*/true, /*isDirectory=*/true)) {
                node.pruned = true;
                return folderCache.emplace(parentFrn, std::move(node)).first->second;
            }
        }

        if (hasLowValueSeg || hasHiddenDotSeg) {
            node.basePriority = 15.0 + bestDialogBoost * 0.25;
        } else if (hasSecondaryArtifactSeg) {
            node.basePriority = 60.0 + bestDialogBoost * 0.5;
        } else if (hasChatSeg) {
            node.basePriority = 900.0 + bestDialogBoost;
        } else if (hasSystemProgramSeg || hasAppDataSeg) {
            node.basePriority = 20.0 + bestDialogBoost;
        } else {
            // 中西文工作区平权评分（根治排序倒挂）：
            // 桌面 / 文档 / 非系统盘用户业务根目录（如 D:\Chosen\中文项目）与自有代码仓处于第一梯队，
            // 不再让英文 `repo`/`src` 词元压倒真实业务目录或桌面文件。
            double score = 300.0;
            if (isNonSystemDrive) {
                score += 2600.0;
            }
            const size_t slashDepth = segments.size();
            if (slashDepth <= 5) {
                score += static_cast<double>(6 - slashDepth) * 260.0;
            }
            if (hasWorkspaceSeg) {
                score += isNonSystemDrive ? 900.0 : 2100.0;
            }
            if ((!options.desktopDirLower.empty() && node.lowerDirPath.starts_with(options.desktopDirLower)) ||
                hasDesktopSeg) {
                score += 4200.0;
            } else if ((!options.documentsDirLower.empty() && node.lowerDirPath.starts_with(options.documentsDirLower)) ||
                       hasDocsSeg) {
                score += 4000.0;
            } else if ((!options.downloadsDirLower.empty() && node.lowerDirPath.starts_with(options.downloadsDirLower)) ||
                       hasDownloadsSeg) {
                score += 2600.0;
            } else if ((!options.userProfileDirLower.empty() && node.lowerDirPath.starts_with(options.userProfileDirLower)) ||
                       hasUsersSeg) {
                score += 800.0;
            }
            score += bestDialogBoost + multiHitBonus;
            node.basePriority = score;
        }

        return folderCache.emplace(parentFrn, std::move(node)).first->second;
    };

    const unsigned int hwThreads = std::thread::hardware_concurrency();
    unsigned int numThreads = (hwThreads <= 2) ? (std::max)(1u, hwThreads) : (std::min)(hwThreads, 12u);
    if (totalSlots < 16384) {
        numThreads = 1;
    }

    const size_t chunkSize = (totalSlots + numThreads - 1) / numThreads;
    unsigned int activeBuckets = 0;
    for (unsigned int t = 0; t < numThreads; ++t) {
        if (t * chunkSize < totalSlots) {
            ++activeBuckets;
        }
    }

    struct DeferredContentStatItem {
        uint64_t frn = 0;
        uint64_t dirMask = 0;
        std::wstring fileName;
        std::wstring normalizedName;
        std::wstring pinyinInitials;
        std::wstring pinyinFull;
        std::wstring fullPath;
        uint32_t fileAttributes = 0;
        ContentCandidate candidate;
    };

    std::vector<std::vector<ContentCandidate>> threadBuckets(activeBuckets);
    std::vector<std::vector<DeferredContentStatItem>> threadDeferredStats(activeBuckets);

    const size_t cancelMask = fileFilterExpr.hasRegexClause() ? 0x3Fu : 0xFFu;

    auto scanRange = [&](size_t bucketIdx, size_t startIdx, size_t endIdx) {
        try {
            auto& localOut = threadBuckets[bucketIdx];
            auto& localDeferred = threadDeferredStats[bucketIdx];
            localOut.reserve((std::min<size_t>)((endIdx - startIdx) / 32 + 64, 16384));
            std::unordered_map<DWORDLONG, CachedFolderNode> localFolderCache;
            localFolderCache.reserve(2048);
            tools3000::service::FileViewScratch candScratch;
            tools3000::service::FileViewScratch dirScratch;

            for (size_t i = startIdx; i < endIdx; ++i) {
                if (((i - startIdx) & cancelMask) == 0 && isCancelled && isCancelled()) {
                    break;
                }
                const auto* stored = m_Store.at(i);
                if (!stored) continue;
                const FileRecord record = m_Store.view(*stored, candScratch);
                if (record.isDirectory) continue;

                if (options.excludeOpts.excludeHidden && (record.fileAttributes & FILE_ATTRIBUTE_HIDDEN)) continue;
                if (options.excludeOpts.excludeSystem && (record.fileAttributes & FILE_ATTRIBUTE_SYSTEM)) continue;
                if (tools3000::service::content::isCloudPlaceholderAttributes(record.fileAttributes)) continue;
                if (record.fileSize > MaxContentCandidateBytes) continue;

                const std::wstring_view normName = record.normalizedName;
                if (normName.size() >= 2 && normName[0] == L'~' && normName[1] == L'$') {
                    continue;
                }

                const size_t dotPos = record.fileName.rfind(L'.');
                if (dotPos == std::wstring_view::npos || dotPos + 1 >= record.fileName.size()) {
                    continue;
                }
                const std::wstring_view extView = record.fileName.substr(dotPos + 1);
                if (!allowedExts.contains(extView)) {
                    continue;
                }

                const CachedFolderNode& dirNode = resolveFolderNode(
                    record.parentFileReferenceNumber, localFolderCache, dirScratch);
                if (dirNode.pruned) {
                    continue;
                }

                std::wstring builtFullPath;
                auto buildFullPathNow = [&]() -> std::wstring& {
                    if (builtFullPath.empty()) {
                        builtFullPath.reserve(dirNode.fullDirPath.size() + 1 + record.fileName.size());
                        builtFullPath += dirNode.fullDirPath;
                        builtFullPath.push_back(L'\\');
                        builtFullPath += record.fileName;
                    }
                    return builtFullPath;
                };

                bool needsDeferredStat = false;
                if (hasFileFilter) {
                    if (filterIsFullySeparable) {
                        if (!fileFilterExpr.matchesSeparable(record, driveW, dirNode.dirClauseMask)) {
                            continue;
                        }
                    } else {
                        auto getFullPath = [&]() -> std::wstring {
                            return buildFullPathNow();
                        };
                        const auto status = fileFilterExpr.evaluateInMemoryWithDirMask(
                            record, driveW, dirNode.dirClauseMask, stored->isMetadataHydrated(), getFullPath);
                        if (status == SearchExpression::InMemoryMatchStatus::Rejected) {
                            continue;
                        }
                        if (status == SearchExpression::InMemoryMatchStatus::NeedsDiskStat) {
                            needsDeferredStat = true;
                        }
                    }
                }

                std::wstring finalPath = std::move(buildFullPathNow());
                if (!contentExcludeMatcher.empty()) {
                    if (contentExcludeMatcher.matchesSingleSegmentName(record.fileName)) {
                        continue;
                    }
                    if (!contentExcludeMatcher.hasOnlySingleSegmentPatterns()) {
                        const std::wstring lowerFinal =
                            tools3000::service::PathExclusionMatcher::normalizePathForMatch(finalPath);
                        if (contentExcludeMatcher.matchesNormalizedFullPath(lowerFinal, /*checkSingleSegmentInPath=*/false)) {
                            continue;
                        }
                    }
                }

                double extOffset = computeExtensionSignalOffset(extView, normName, explicitLock, explicitLog);
                const bool heavyFormat = tools3000::service::content::isHeavyContentExtension(extView);
                if (!explicitLock) {
                    if (normName.ends_with(L".min.js") || normName.ends_with(L".min.css") ||
                        normName.ends_with(L".bundle.js") || normName.ends_with(L".chunk.js") ||
                        normName.ends_with(L".js.map")) {
                        extOffset -= 2200.0;
                    }
                    if (record.fileSize > 0 && record.fileSize <= 2ULL * 1024ULL * 1024ULL) {
                        extOffset += 160.0;
                    } else if (heavyFormat && record.fileSize > 4ULL * 1024ULL * 1024ULL) {
                        // 超大重型文档（>4MB 扫描件 PDF/超大表格）排在同段轻型 Office/PDF 之后，防止首屏阻塞
                        extOffset -= 480.0;
                    } else if (record.fileSize > 25ULL * 1024ULL * 1024ULL) {
                        extOffset -= 260.0;
                    }
                }
                double recencyBoost = 0.0;
                if (record.lastWriteTime > 0 && collectNowU64 > record.lastWriteTime) {
                    const uint64_t ageDays = (collectNowU64 - record.lastWriteTime) / 864000000000ULL;
                    if (ageDays <= 7ULL) recencyBoost = 450.0;
                    else if (ageDays <= 30ULL) recencyBoost = 240.0;
                    else if (ageDays <= 180ULL) recencyBoost = 100.0;
                }
                ContentCandidate cand{
                    .fileName = std::wstring(record.fileName),
                    .fullPath = std::move(finalPath),
                    .fileSize = record.fileSize,
                    .creationTime = record.creationTime,
                    .lastWriteTime = record.lastWriteTime,
                    .priorityScore = (std::max)(1.0, dirNode.basePriority + extOffset + recencyBoost),
                    .isHeavyFormat = heavyFormat,
                    .isRotationalDisk = m_IsRotationalDisk,
                    .driveLetter = m_DriveLetter,
                    .physicalDiskNumber = m_PhysicalDiskNumber,
                    .hasPhysicalDiskNumber = m_HasPhysicalDiskNumber
                };

                if (needsDeferredStat) {
                    if (localDeferred.size() < 32768) {
                        const bool sameInit = (record.pinyinInitials.data() == record.fileName.data());
                        const bool sameFull = (record.pinyinFull.data() == record.fileName.data());
                        localDeferred.push_back(DeferredContentStatItem{
                            record.fileReferenceNumber,
                            dirNode.dirClauseMask,
                            cand.fileName,
                            std::wstring(record.normalizedName),
                            sameInit ? std::wstring{} : std::wstring(record.pinyinInitials),
                            sameFull ? std::wstring{} : std::wstring(record.pinyinFull),
                            cand.fullPath,
                            record.fileAttributes,
                            std::move(cand),
                        });
                    }
                } else {
                    localOut.push_back(std::move(cand));
                }
            }
        } catch (...) {
        }
    };

    if (activeBuckets > 0) {
        tools3000::service::QueryThreadPool::instance().parallelFor(activeBuckets, [&](size_t t) {
            const size_t startIdx = t * chunkSize;
            const size_t endIdx = (std::min)(startIdx + chunkSize, totalSlots);
            scanRange(t, startIdx, endIdx);
        });
    }

    lock.unlock();
    if (isCancelled && isCancelled()) return collected;

    size_t totalFound = 0;
    size_t totalDeferred = 0;
    for (size_t b = 0; b < activeBuckets; ++b) {
        totalFound += threadBuckets[b].size();
        totalDeferred += threadDeferredStats[b].size();
    }
    collected.reserve(totalFound + totalDeferred);
    for (auto& b : threadBuckets) {
        collected.insert(
            collected.end(),
            std::make_move_iterator(b.begin()),
            std::make_move_iterator(b.end())
        );
    }

    if (totalDeferred > 0) {
        for (auto& db : threadDeferredStats) {
            for (auto& dItem : db) {
                if (isCancelled && isCancelled()) return {};
                uint64_t fSize = dItem.candidate.fileSize;
                uint64_t cTime = dItem.candidate.creationTime;
                uint64_t mTime = dItem.candidate.lastWriteTime;
                if (queryFrnDiskMetadata(dItem.frn, dItem.fullPath, fSize, cTime, mTime)) {
                    dItem.candidate.fileSize = fSize;
                    dItem.candidate.creationTime = cTime;
                    dItem.candidate.lastWriteTime = mTime;
                }
                if (dItem.candidate.fileSize > MaxContentCandidateBytes) {
                    continue;
                }
                FileRecord recView{};
                recView.fileReferenceNumber = dItem.frn;
                recView.fileName = dItem.fileName;
                recView.normalizedName = dItem.normalizedName;
                recView.pinyinInitials = dItem.pinyinInitials.empty()
                    ? std::wstring_view(dItem.fileName)
                    : std::wstring_view(dItem.pinyinInitials);
                recView.pinyinFull = !dItem.pinyinFull.empty()
                    ? std::wstring_view(dItem.pinyinFull)
                    : (dItem.pinyinInitials.empty() ? std::wstring_view(dItem.fileName) : std::wstring_view{});
                recView.isDirectory = false;
                recView.fileAttributes = dItem.fileAttributes;
                recView.fileSize = dItem.candidate.fileSize;
                recView.creationTime = dItem.candidate.creationTime;
                recView.lastWriteTime = dItem.candidate.lastWriteTime;

                if (fileFilterExpr.evaluateInMemoryWithDirMask(
                        recView, driveW, dItem.dirMask, /*isMetadataHydrated=*/true,
                        [&dItem]() { return dItem.fullPath; }) ==
                    SearchExpression::InMemoryMatchStatus::Matched) {
                    collected.push_back(std::move(dItem.candidate));
                }
            }
        }
    }

    auto comparePriority = [](const ContentCandidate& a, const ContentCandidate& b) {
        if (a.priorityScore != b.priorityScore) return a.priorityScore > b.priorityScore;
        return a.lastWriteTime > b.lastWriteTime;
    };

    const size_t cap = options.maxCandidates > 0 ? options.maxCandidates : collected.size();
    if (collected.size() > cap) {
        std::nth_element(collected.begin(), collected.begin() + cap, collected.end(), comparePriority);
        collected.resize(cap);
    }
    std::sort(collected.begin(), collected.end(), comparePriority);
    return collected;
}

void MftParser::releaseQueryCaches() {
    std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
    m_CachedQuery.clear();
    m_CachedQuery.shrink_to_fit();
    m_CachedCandidates.clear();
    m_CachedCandidates.shrink_to_fit();
    m_CachedExcludePatterns.clear();
    m_CachedExcludePatterns.shrink_to_fit();
    m_CachedGeneration = 0;
}

namespace {

inline uint16_t foldLowerCodeUnit(wchar_t ch) noexcept {
    if (ch >= L'A' && ch <= L'Z') {
        return static_cast<uint16_t>(ch - L'A' + L'a');
    }
    if (ch < 0x80 || (ch >= 0x2000 && ch <= 0x9FFF)) {
        return static_cast<uint16_t>(ch);
    }
    return static_cast<uint16_t>(std::towlower(ch));
}

inline void packNamePrefixKey4(const tools3000::service::FileIndexStore& store,
                               const tools3000::service::StoredFileRecord& rec,
                               uint64_t& outPrimary,
                               uint16_t& outChar5) noexcept {
    std::string_view asciiView;
    std::wstring_view wideView;
    store.rawNameView(rec, asciiView, wideView);
    uint16_t c[5] = {0, 0, 0, 0, 0};
    if (!asciiView.empty()) {
        const size_t n = (std::min)(asciiView.size(), static_cast<size_t>(5));
        for (size_t i = 0; i < n; ++i) {
            unsigned char b = static_cast<unsigned char>(asciiView[i]);
            if (b >= 'A' && b <= 'Z') b = static_cast<unsigned char>(b - 'A' + 'a');
            c[i] = static_cast<uint16_t>(b);
        }
    } else if (!wideView.empty()) {
        const size_t n = (std::min)(wideView.size(), static_cast<size_t>(5));
        for (size_t i = 0; i < n; ++i) {
            c[i] = foldLowerCodeUnit(wideView[i]);
        }
    }
    outPrimary = (static_cast<uint64_t>(c[0]) << 48) |
                 (static_cast<uint64_t>(c[1]) << 32) |
                 (static_cast<uint64_t>(c[2]) << 16) |
                 static_cast<uint64_t>(c[3]);
    outChar5 = c[4];
}

inline void packExtPrefixKey4(const tools3000::service::FileIndexStore& store,
                              const tools3000::service::StoredFileRecord& rec,
                              uint64_t& outPrimary,
                              uint16_t& outChar5) noexcept {
    if (rec.isDirectory()) {
        outPrimary = 0;
        outChar5 = 0;
        return;
    }
    std::string_view asciiView;
    std::wstring_view wideView;
    store.rawNameView(rec, asciiView, wideView);
    uint16_t c[5] = {0, 0, 0, 0, 0};
    bool hasExt = false;
    if (!asciiView.empty()) {
        const size_t dot = asciiView.rfind('.');
        if (dot != std::string_view::npos && dot > 0 && dot + 1 < asciiView.size()) {
            hasExt = true;
            const std::string_view ext = asciiView.substr(dot + 1);
            const size_t n = (std::min)(ext.size(), static_cast<size_t>(5));
            for (size_t i = 0; i < n; ++i) {
                unsigned char b = static_cast<unsigned char>(ext[i]);
                if (b >= 'A' && b <= 'Z') b = static_cast<unsigned char>(b - 'A' + 'a');
                c[i] = static_cast<uint16_t>(b);
            }
        }
    } else if (!wideView.empty()) {
        const size_t dot = wideView.rfind(L'.');
        if (dot != std::wstring_view::npos && dot > 0 && dot + 1 < wideView.size()) {
            hasExt = true;
            const std::wstring_view ext = wideView.substr(dot + 1);
            const size_t n = (std::min)(ext.size(), static_cast<size_t>(5));
            for (size_t i = 0; i < n; ++i) {
                c[i] = foldLowerCodeUnit(ext[i]);
            }
        }
    }
    if (!hasExt) {
        outPrimary = 1;
        outChar5 = 0;
        return;
    }
    outPrimary = (static_cast<uint64_t>(c[0]) << 48) |
                 (static_cast<uint64_t>(c[1]) << 32) |
                 (static_cast<uint64_t>(c[2]) << 16) |
                 static_cast<uint64_t>(c[3]);
    if (outPrimary <= 1) {
        outPrimary = 2;
    }
    outChar5 = c[4];
}

inline void packPathPrefixKey(const tools3000::service::FileIndexStore& store,
                              char driveLetter,
                              const tools3000::service::StoredFileRecord& rec,
                              uint64_t& outPrimary,
                              uint16_t& outSecondary) noexcept {
    const uint64_t driveByte = static_cast<uint64_t>(
        static_cast<unsigned char>(std::toupper(static_cast<unsigned char>(driveLetter))));
    uint16_t p0 = 0;
    uint16_t p1 = 0;
    uint16_t p2 = 0;
    if (rec.parentFrn != 0) {
        if (const auto* parent = store.find(rec.parentFrn)) {
            uint64_t pPrimary = 0;
            uint16_t p5 = 0;
            packNamePrefixKey4(store, *parent, pPrimary, p5);
            p0 = static_cast<uint16_t>((pPrimary >> 48) & 0xFFFFu);
            p1 = static_cast<uint16_t>((pPrimary >> 32) & 0xFFFFu);
            p2 = static_cast<uint16_t>((pPrimary >> 16) & 0xFFFFu);
        }
    }
    outPrimary = (driveByte << 56) |
                 (static_cast<uint64_t>(p0) << 40) |
                 (static_cast<uint64_t>(p1) << 24) |
                 (static_cast<uint64_t>(p2) << 8) |
                 static_cast<uint64_t>((rec.parentFrn ^ (rec.parentFrn >> 17)) & 0xFFu);
    outSecondary = static_cast<uint16_t>((rec.parentFrn ^ (rec.parentFrn >> 16)) & 0xFFFFu);
}

inline uint64_t packRelevanceSortKey(const ViewportSlotHit& hit,
                                     const tools3000::service::StoredFileRecord& rec,
                                     bool promotedByFrecency,
                                     FolderFileOrder folderFileOrder = FolderFileOrder::Mixed) noexcept {
    uint64_t kindBit = 0ULL;
    if (folderFileOrder == FolderFileOrder::FoldersFirst) {
        kindBit = rec.isDirectory() ? 0ULL : 1ULL;
    } else if (folderFileOrder == FolderFileOrder::FilesFirst) {
        kindBit = rec.isDirectory() ? 1ULL : 0ULL;
    }
    const uint64_t effTier = promotedByFrecency
        ? static_cast<uint64_t>(tools3000::service::kPathTierAppLauncher)
        : static_cast<uint64_t>(hit.pathTier & 0x07u);
    const uint64_t clampedRank = static_cast<uint64_t>(
        std::clamp<int>(hit.matchRank, 0, 31));
    const uint64_t notExactStem = (hit.flags & 0x02u) ? 0ULL : 1ULL;
    const uint64_t invFolderPrio = static_cast<uint64_t>(
        4095 - std::clamp<int>(hit.folderPriority, 0, 4095));
    const uint64_t invMtime = static_cast<uint64_t>(UINT32_MAX - rec.lastWriteSec);
    const uint64_t nameLen = static_cast<uint64_t>(rec.nameLength() & 0x3FFu);
    return (kindBit << 63) |
           (effTier << 60) |
           (clampedRank << 55) |
           (notExactStem << 54) |
           (invFolderPrio << 42) |
           (invMtime << 10) |
           nameLen;
}

}  // namespace

bool MftParser::BuildDirectChunkTable(const SearchExcludeOptions& excludeOpts,
                                      const CancellationCheck& isCancelled,
                                      DirectVolumeChunkTable& outTable) {
    outTable.totalLive = 0;
    outTable.chunkPrefixSums.clear();
    if (isCancelled && isCancelled()) return false;
    if (excludeOpts.excludeFolders && excludeOpts.excludeFiles && excludeOpts.excludeShortcuts) return true;

    flushPendingUsnChanges();

    tools3000::service::PathExclusionMatcher excludeMatcher;
    excludeMatcher.compile(excludeOpts.patterns);
    const bool hasExcludes = !excludeMatcher.empty();
    const bool allSingleSeg = excludeMatcher.hasOnlySingleSegmentPatterns();

    auto eqAsciiLower = [](std::wstring_view s, std::wstring_view lowerLit) noexcept -> bool {
        if (s.size() != lowerLit.size()) return false;
        for (size_t i = 0; i < s.size(); ++i) {
            wchar_t ch = s[i];
            if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
            if (ch != lowerLit[i]) return false;
        }
        return true;
    };

    std::shared_lock lock(m_MapMutex);
    const size_t totalSlots = m_Store.slotCount();
    if (totalSlots == 0) return true;

    const size_t numChunks = (totalSlots + kDirectChunkSlots - 1) / kDirectChunkSlots;
    std::vector<uint32_t> chunkCounts(numChunks, 0);

    const unsigned int hw = std::thread::hardware_concurrency();
    const size_t workerCount = (numChunks < 4) ? 1u : static_cast<size_t>(std::clamp(hw, 1u, 16u));
    const size_t chunksPerWorker = (numChunks + workerCount - 1) / workerCount;
    size_t activeWorkers = 0;
    for (size_t w = 0; w < workerCount; ++w) {
        if (w * chunksPerWorker < numChunks) ++activeWorkers;
    }

    constexpr size_t kMaxAncestorDepth = 512;
    auto isAncestorExcluded = [&](DWORDLONG parentFrn,
                                  DWORDLONG& lastParent,
                                  bool& lastRes,
                                  std::unordered_map<DWORDLONG, bool>& exCache,
                                  tools3000::service::FileViewScratch& dirScratch) -> bool {
        if (excludeMatcher.singleSegmentPatterns().empty() || parentFrn == 0) return false;
        if (parentFrn == lastParent) return lastRes;
        auto it = exCache.find(parentFrn);
        if (it != exCache.end()) {
            lastParent = parentFrn;
            lastRes = it->second;
            return lastRes;
        }
        DWORDLONG chain[kMaxAncestorDepth];
        size_t chainLen = 0;
        DWORDLONG cur = parentFrn;
        bool excluded = false;
        while (cur != 0 && chainLen < kMaxAncestorDepth) {
            auto cIt = exCache.find(cur);
            if (cIt != exCache.end()) { excluded = cIt->second; break; }
            chain[chainLen++] = cur;
            const auto* node = m_Store.find(cur);
            if (!node) break;
            const FileRecord dirRec = m_Store.view(*node, dirScratch);
            const DWORDLONG nextParent = dirRec.parentFileReferenceNumber;
            if (dirRec.fileName.empty() || dirRec.fileName == L"." ||
                nextParent == cur || nextParent == 0) {
                if (dirRec.fileName.empty() || dirRec.fileName == L".") --chainLen;
                break;
            }
            if (std::find(chain, chain + chainLen, nextParent) != (chain + chainLen)) break;
            cur = nextParent;
        }
        for (size_t idx = chainLen; idx > 0; --idx) {
            const DWORDLONG stepFrn = chain[idx - 1];
            if (!excluded) {
                if (const auto* node = m_Store.find(stepFrn)) {
                    const FileRecord dirRec = m_Store.view(*node, dirScratch);
                    if (excludeMatcher.matchesSingleSegmentName(dirRec.fileName, /*isDirectory=*/true)) {
                        excluded = true;
                    }
                }
            }
            exCache.emplace(stepFrn, excluded);
        }
        lastParent = parentFrn;
        lastRes = excluded;
        return excluded;
    };

    tools3000::service::QueryThreadPool::instance().parallelFor(activeWorkers, [&](size_t w) {
        const size_t cStart = w * chunksPerWorker;
        const size_t cEnd = (std::min)(cStart + chunksPerWorker, numChunks);
        std::unordered_map<DWORDLONG, bool> exCache;
        DWORDLONG lastParent = UINT64_MAX;
        bool lastRes = false;
        tools3000::service::FileViewScratch candScratch;
        tools3000::service::FileViewScratch dirScratch;

        for (size_t c = cStart; c < cEnd; ++c) {
            if (isCancelled && isCancelled()) break;
            const size_t s0 = c * kDirectChunkSlots;
            const size_t s1 = (std::min)(s0 + kDirectChunkSlots, totalSlots);
            uint32_t live = 0;
            for (size_t i = s0; i < s1; ++i) {
                const auto* stored = m_Store.at(i);
                if (!stored) continue;
                const uint32_t attrs = stored->unpackAttributes();
                if (excludeOpts.excludeHidden && (attrs & FILE_ATTRIBUTE_HIDDEN)) continue;
                if (excludeOpts.excludeSystem && (attrs & FILE_ATTRIBUTE_SYSTEM)) continue;
                const bool isDir = stored->isDirectory();
                if (excludeOpts.excludeFolders && isDir) continue;
                if (!isDir && (excludeOpts.excludeFiles || excludeOpts.excludeShortcuts) &&
                    shouldExcludeNonDirRecord(excludeOpts, isShortcutStoredRecord(m_Store, *stored))) {
                    continue;
                }
                if (stored->isTierComputed()) {
                    if ((stored->dirClassFlags & tools3000::service::kDirClassRecycleBin) != 0 ||
                        (stored->dirClassFlags & tools3000::service::kDirClassRecentDir) != 0) {
                        continue;
                    }
                }
                if (stored->nameLength() == 0) continue;
                if (hasExcludes) {
                    if (isAncestorExcluded(stored->parentFrn, lastParent, lastRes, exCache, dirScratch)) {
                        continue;
                    }
                    const FileRecord record = m_Store.view(*stored, candScratch);
                    if (record.fileName.empty() || record.fileName == L".") continue;
                    if (record.isDirectory && eqAsciiLower(record.fileName, L"$recycle.bin")) continue;
                    if (excludeMatcher.matchesSingleSegmentName(record.fileName, record.isDirectory)) continue;
                    if (!allSingleSeg) {
                        const std::wstring p = buildFullPath(stored->frn);
                        const std::wstring lowerP = tools3000::service::PathExclusionMatcher::normalizePathForMatch(p);
                        if (excludeMatcher.matchesNormalizedFullPath(lowerP, false)) continue;
                    }
                }
                ++live;
            }
            chunkCounts[c] = live;
        }
    });

    if (isCancelled && isCancelled()) return false;

    outTable.chunkPrefixSums.resize(numChunks);
    uint64_t running = 0;
    for (size_t c = 0; c < numChunks; ++c) {
        running += chunkCounts[c];
        outTable.chunkPrefixSums[c] = running;
    }
    outTable.totalLive = running;
    return true;
}

void MftParser::ResolveDirectChunkRange(const DirectVolumeChunkTable& table,
                                        size_t localOffset,
                                        size_t count,
                                        const SearchExcludeOptions& excludeOpts,
                                        std::vector<uint32_t>& outSlots) const {
    if (count == 0 || localOffset >= table.totalLive || table.chunkPrefixSums.empty()) return;

    tools3000::service::PathExclusionMatcher excludeMatcher;
    excludeMatcher.compile(excludeOpts.patterns);
    const bool hasExcludes = !excludeMatcher.empty();
    const bool allSingleSeg = excludeMatcher.hasOnlySingleSegmentPatterns();

    auto eqAsciiLower = [](std::wstring_view s, std::wstring_view lowerLit) noexcept -> bool {
        if (s.size() != lowerLit.size()) return false;
        for (size_t i = 0; i < s.size(); ++i) {
            wchar_t ch = s[i];
            if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
            if (ch != lowerLit[i]) return false;
        }
        return true;
    };

    // O(log(N/4096)) 定位起始分块
    const uint64_t target = static_cast<uint64_t>(localOffset);
    auto it = std::upper_bound(table.chunkPrefixSums.begin(), table.chunkPrefixSums.end(), target);
    if (it == table.chunkPrefixSums.end()) return;
    size_t chunkIdx = static_cast<size_t>(it - table.chunkPrefixSums.begin());
    uint64_t seenBeforeChunk = (chunkIdx == 0) ? 0ULL : table.chunkPrefixSums[chunkIdx - 1];
    size_t toSkip = static_cast<size_t>(target - seenBeforeChunk);

    std::shared_lock lock(m_MapMutex);
    const size_t totalSlots = m_Store.slotCount();
    std::unordered_map<DWORDLONG, bool> exCache;
    DWORDLONG lastParent = UINT64_MAX;
    bool lastRes = false;
    tools3000::service::FileViewScratch candScratch;
    tools3000::service::FileViewScratch dirScratch;

    constexpr size_t kMaxAncestorDepth = 512;
    auto isAncestorExcluded = [&](DWORDLONG parentFrn) -> bool {
        if (excludeMatcher.singleSegmentPatterns().empty() || parentFrn == 0) return false;
        if (parentFrn == lastParent) return lastRes;
        auto cit = exCache.find(parentFrn);
        if (cit != exCache.end()) {
            lastParent = parentFrn;
            lastRes = cit->second;
            return lastRes;
        }
        DWORDLONG chain[kMaxAncestorDepth];
        size_t chainLen = 0;
        DWORDLONG cur = parentFrn;
        bool excluded = false;
        while (cur != 0 && chainLen < kMaxAncestorDepth) {
            auto cIt = exCache.find(cur);
            if (cIt != exCache.end()) { excluded = cIt->second; break; }
            chain[chainLen++] = cur;
            const auto* node = m_Store.find(cur);
            if (!node) break;
            const FileRecord dirRec = m_Store.view(*node, dirScratch);
            const DWORDLONG nextParent = dirRec.parentFileReferenceNumber;
            if (dirRec.fileName.empty() || dirRec.fileName == L"." ||
                nextParent == cur || nextParent == 0) {
                if (dirRec.fileName.empty() || dirRec.fileName == L".") --chainLen;
                break;
            }
            if (std::find(chain, chain + chainLen, nextParent) != (chain + chainLen)) break;
            cur = nextParent;
        }
        for (size_t idx = chainLen; idx > 0; --idx) {
            const DWORDLONG stepFrn = chain[idx - 1];
            if (!excluded) {
                if (const auto* node = m_Store.find(stepFrn)) {
                    const FileRecord dirRec = m_Store.view(*node, dirScratch);
                    if (excludeMatcher.matchesSingleSegmentName(dirRec.fileName, /*isDirectory=*/true)) {
                        excluded = true;
                    }
                }
            }
            exCache.emplace(stepFrn, excluded);
        }
        lastParent = parentFrn;
        lastRes = excluded;
        return excluded;
    };

    outSlots.reserve(outSlots.size() + count);
    size_t collected = 0;
    const size_t startSlot = chunkIdx * kDirectChunkSlots;
    for (size_t i = startSlot; i < totalSlots && collected < count; ++i) {
        const auto* stored = m_Store.at(i);
        if (!stored) continue;
        const uint32_t attrs = stored->unpackAttributes();
        if (excludeOpts.excludeHidden && (attrs & FILE_ATTRIBUTE_HIDDEN)) continue;
        if (excludeOpts.excludeSystem && (attrs & FILE_ATTRIBUTE_SYSTEM)) continue;
        const bool isDir = stored->isDirectory();
        if (excludeOpts.excludeFolders && isDir) continue;
        if (!isDir && (excludeOpts.excludeFiles || excludeOpts.excludeShortcuts) &&
            shouldExcludeNonDirRecord(excludeOpts, isShortcutStoredRecord(m_Store, *stored))) {
            continue;
        }
        if (stored->isTierComputed()) {
            if ((stored->dirClassFlags & tools3000::service::kDirClassRecycleBin) != 0 ||
                (stored->dirClassFlags & tools3000::service::kDirClassRecentDir) != 0) {
                continue;
            }
        }
        if (stored->nameLength() == 0) continue;
        if (hasExcludes) {
            if (isAncestorExcluded(stored->parentFrn)) continue;
            const FileRecord record = m_Store.view(*stored, candScratch);
            if (record.fileName.empty() || record.fileName == L".") continue;
            if (record.isDirectory && eqAsciiLower(record.fileName, L"$recycle.bin")) continue;
            if (excludeMatcher.matchesSingleSegmentName(record.fileName, record.isDirectory)) continue;
            if (!allSingleSeg) {
                const std::wstring p = buildFullPath(stored->frn);
                const std::wstring lowerP = tools3000::service::PathExclusionMatcher::normalizePathForMatch(p);
                if (excludeMatcher.matchesNormalizedFullPath(lowerP, false)) continue;
            }
        }
        if (toSkip > 0) {
            --toSkip;
            continue;
        }
        outSlots.push_back(static_cast<uint32_t>(i));
        ++collected;
    }
}

void MftParser::CollectViewportSlots(uint16_t volumeIdx,
                                     const std::wstring& query,
                                     const SearchExcludeOptions& excludeOpts,
                                     const CancellationCheck& isCancelled,
                                     const SearchParseOptions& parseOpts,
                                     std::vector<ViewportSlotHit>& outHits,
                                     const SearchExpression* preParsedExpr) {
    if (isCancelled && isCancelled()) return;
    if (excludeOpts.excludeFolders && excludeOpts.excludeFiles && excludeOpts.excludeShortcuts) return;

    flushPendingUsnChanges();

    tools3000::service::PathExclusionMatcher excludeMatcher;
    excludeMatcher.compile(excludeOpts.patterns);
    const bool allExcludePatternsSingleSegment = excludeMatcher.hasOnlySingleSegmentPatterns();

    auto eqAsciiLower = [](std::wstring_view s, std::wstring_view lowerLit) noexcept -> bool {
        if (s.size() != lowerLit.size()) return false;
        for (size_t i = 0; i < s.size(); ++i) {
            wchar_t ch = s[i];
            if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
            if (ch != lowerLit[i]) return false;
        }
        return true;
    };

    const bool isEmptyQuery = query.empty();
    const std::wstring lowerQuery = isEmptyQuery ? std::wstring{} : normalize(query);
    std::optional<SearchExpression> ownedExpr;
    const SearchExpression* exprPtr = preParsedExpr;
    if (!isEmptyQuery && exprPtr == nullptr) {
        ownedExpr.emplace(SearchExpression::parse(query, parseOpts));
        exprPtr = &(*ownedExpr);
    }
    const SearchExpression emptyExpr{};
    const SearchExpression& expr = (isEmptyQuery || exprPtr == nullptr) ? emptyExpr : *exprPtr;
    const bool queryExplicitRecycle = !isEmptyQuery && lowerQuery.find(L"recycle") != std::wstring::npos;
    const bool queryExplicitRecent = !isEmptyQuery && (lowerQuery.find(L"recent") != std::wstring::npos ||
                                                       lowerQuery.find(L"lnk") != std::wstring::npos);

    const wchar_t driveW = static_cast<wchar_t>(m_DriveLetter);
    const uint64_t rootClauseMask = isEmptyQuery
        ? 0ULL
        : expr.computeDirectorySegmentMask(std::wstring_view(&driveW, 1));
    const int32_t baseDrivePriority = (m_DriveLetter != 'C' && m_DriveLetter != 'c') ? 800 : 200;

    constexpr size_t kFlatMaskCacheSize = 4096;
    constexpr size_t kFlatMaskCacheMask = kFlatMaskCacheSize - 1;
    constexpr size_t kMaxAncestorChainDepth = 512;

    struct FlatMaskSlot {
        DWORDLONG frn = UINT64_MAX;
        uint64_t mask = 0;
    };

    auto hashFrnSlot = [](DWORDLONG frn) noexcept -> size_t {
        uint64_t x = frn;
        x ^= x >> 33;
        x *= 0xff51afd7ed558ccdULL;
        x ^= x >> 33;
        return static_cast<size_t>(x) & kFlatMaskCacheMask;
    };

    std::shared_lock lock(m_MapMutex);
    const size_t totalRecords = m_Store.slotCount();
    if (totalRecords == 0) return;

    const unsigned int hwThreads = std::thread::hardware_concurrency();
    unsigned int numThreads = (hwThreads <= 2) ? (std::max)(1u, hwThreads) : (std::min)(hwThreads, 16u);
    if (totalRecords < 10000) numThreads = 1;

    const size_t chunkSize = (totalRecords + numThreads - 1) / numThreads;
    unsigned int activeThreads = 0;
    for (unsigned int t = 0; t < numThreads; ++t) {
        if (t * chunkSize < totalRecords) ++activeThreads;
    }
    if (activeThreads == 0) return;

    auto isAncestorExcludedByPattern = [&](DWORDLONG parentFrn,
                                           DWORDLONG& lastExParentFrn,
                                           bool& lastExResult,
                                           std::unordered_map<DWORDLONG, bool>& exCache,
                                           tools3000::service::FileViewScratch& dirScratch) -> bool {
        if (excludeMatcher.singleSegmentPatterns().empty() || parentFrn == 0) {
            return false;
        }
        if (parentFrn == lastExParentFrn) {
            return lastExResult;
        }
        auto it = exCache.find(parentFrn);
        if (it != exCache.end()) {
            lastExParentFrn = parentFrn;
            lastExResult = it->second;
            return lastExResult;
        }
        DWORDLONG chain[kMaxAncestorChainDepth];
        size_t chainLen = 0;
        DWORDLONG cur = parentFrn;
        bool excluded = false;
        while (cur != 0 && chainLen < kMaxAncestorChainDepth) {
            auto cIt = exCache.find(cur);
            if (cIt != exCache.end()) {
                excluded = cIt->second;
                break;
            }
            chain[chainLen++] = cur;
            const auto* node = m_Store.find(cur);
            if (!node) break;
            const FileRecord dirRec = m_Store.view(*node, dirScratch);
            const DWORDLONG nextParent = dirRec.parentFileReferenceNumber;
            if (dirRec.fileName.empty() || dirRec.fileName == L"." ||
                nextParent == cur || nextParent == 0) {
                if (dirRec.fileName.empty() || dirRec.fileName == L".") --chainLen;
                break;
            }
            if (std::find(chain, chain + chainLen, nextParent) != (chain + chainLen)) break;
            cur = nextParent;
        }
        for (size_t idx = chainLen; idx > 0; --idx) {
            const DWORDLONG stepFrn = chain[idx - 1];
            if (!excluded) {
                const auto* node = m_Store.find(stepFrn);
                if (node) {
                    const FileRecord dirRec = m_Store.view(*node, dirScratch);
                    if (excludeMatcher.matchesSingleSegmentName(dirRec.fileName, /*isDirectory=*/true)) {
                        excluded = true;
                    }
                }
            }
            exCache.emplace(stepFrn, excluded);
        }
        lastExParentFrn = parentFrn;
        lastExResult = excluded;
        return excluded;
    };

    // ── 快速路径：空查询全盘浏览 (Everything 打开即列出全部 350 万~500 万文件) ──
    if (isEmptyQuery) {
        std::vector<std::vector<ViewportSlotHit>> threadHits(activeThreads);
        tools3000::service::QueryThreadPool::instance().parallelFor(activeThreads, [&](size_t t) {
            const size_t startIdx = t * chunkSize;
            const size_t endIdx = (std::min)(startIdx + chunkSize, totalRecords);
            auto& localHits = threadHits[t];
            localHits.reserve(endIdx - startIdx);
            std::unordered_map<DWORDLONG, bool> localExCache;
            DWORDLONG lastExParentFrn = UINT64_MAX;
            bool lastExResult = false;
            tools3000::service::FileViewScratch candScratch;
            tools3000::service::FileViewScratch dirScratch;
            const bool hasExcludes = !excludeMatcher.empty();

            for (size_t i = startIdx; i < endIdx; ++i) {
                if (((i - startIdx) & 0x3FFu) == 0 && isCancelled && isCancelled()) break;
                const auto* stored = m_Store.at(i);
                if (!stored) continue;
                const uint32_t attrs = stored->unpackAttributes();
                if (excludeOpts.excludeHidden && (attrs & FILE_ATTRIBUTE_HIDDEN)) continue;
                if (excludeOpts.excludeSystem && (attrs & FILE_ATTRIBUTE_SYSTEM)) continue;
                const bool isDir = stored->isDirectory();
                if (excludeOpts.excludeFolders && isDir) continue;
                if (!isDir && (excludeOpts.excludeFiles || excludeOpts.excludeShortcuts) &&
                    shouldExcludeNonDirRecord(excludeOpts, isShortcutStoredRecord(m_Store, *stored))) {
                    continue;
                }
                if (stored->isTierComputed()) {
                    if ((stored->dirClassFlags & tools3000::service::kDirClassRecycleBin) != 0 ||
                        (stored->dirClassFlags & tools3000::service::kDirClassRecentDir) != 0) {
                        continue;
                    }
                }
                if (hasExcludes) {
                    if (isAncestorExcludedByPattern(
                            stored->parentFrn, lastExParentFrn, lastExResult, localExCache, dirScratch)) {
                        continue;
                    }
                    const FileRecord record = m_Store.view(*stored, candScratch);
                    if (record.fileName.empty() || record.fileName == L".") continue;
                    if (record.isDirectory && eqAsciiLower(record.fileName, L"$recycle.bin")) continue;
                    if (excludeMatcher.matchesSingleSegmentName(record.fileName, record.isDirectory)) continue;
                    if (!allExcludePatternsSingleSegment) {
                        const std::wstring p = buildFullPath(stored->frn);
                        const std::wstring lowerP = tools3000::service::PathExclusionMatcher::normalizePathForMatch(p);
                        if (excludeMatcher.matchesNormalizedFullPath(lowerP, false)) continue;
                    }
                } else {
                    if (stored->nameLength() == 0) continue;
                }

                localHits.push_back(ViewportSlotHit{
                    static_cast<uint32_t>(i),
                    volumeIdx,
                    stored->pathTier(),
                    stored->isDirectory() ? uint8_t{1} : uint8_t{0},
                    0,
                    static_cast<int16_t>(stored->folderPriority()),
                    stored->lastWriteSec,
                });
            }
        });

        if (isCancelled && isCancelled()) return;
        size_t addedTotal = 0;
        for (const auto& th : threadHits) addedTotal += th.size();
        outHits.reserve(outHits.size() + addedTotal);
        for (auto& th : threadHits) {
            outHits.insert(outHits.end(), th.begin(), th.end());
        }
        return;
    }

    // ── 通用路径：任意搜索表达式的全量槽位收集（零截断，支持 500 万行）──
    const bool hasSeparableClauses = expr.hasSeparablePathGroups();
    const size_t cancelMask = expr.hasRegexClause() ? 0x3Fu : 0xFFu;

    auto getFastDirClauseMask = [&](DWORDLONG parentFrn,
                                    DWORDLONG& lastMaskParentFrn,
                                    uint64_t& lastDirMask,
                                    std::vector<FlatMaskSlot>& maskCache,
                                    tools3000::service::FileViewScratch& dirScratch) -> uint64_t {
        if (!hasSeparableClauses) return 0ULL;
        if (parentFrn == 0) return rootClauseMask;
        if (parentFrn == lastMaskParentFrn) return lastDirMask;
        if (maskCache.empty()) maskCache.resize(kFlatMaskCacheSize);
        const size_t topSlot = hashFrnSlot(parentFrn);
        if (maskCache[topSlot].frn == parentFrn) {
            lastMaskParentFrn = parentFrn;
            lastDirMask = maskCache[topSlot].mask;
            return lastDirMask;
        }
        DWORDLONG chain[kMaxAncestorChainDepth];
        size_t chainLen = 0;
        DWORDLONG cur = parentFrn;
        uint64_t baseMask = rootClauseMask;
        while (cur != 0 && chainLen < kMaxAncestorChainDepth) {
            const size_t s = hashFrnSlot(cur);
            if (maskCache[s].frn == cur) {
                baseMask = maskCache[s].mask;
                break;
            }
            chain[chainLen++] = cur;
            const auto* node = m_Store.find(cur);
            if (!node) break;
            const FileRecord dirRec = m_Store.view(*node, dirScratch);
            const DWORDLONG nextParent = dirRec.parentFileReferenceNumber;
            if (dirRec.fileName.empty() || dirRec.fileName == L"." ||
                nextParent == cur || nextParent == 0) {
                if (dirRec.fileName.empty() || dirRec.fileName == L".") --chainLen;
                break;
            }
            if (std::find(chain, chain + chainLen, nextParent) != (chain + chainLen)) break;
            cur = nextParent;
        }
        for (size_t idx = chainLen; idx > 0; --idx) {
            const DWORDLONG stepFrn = chain[idx - 1];
            const auto* node = m_Store.find(stepFrn);
            if (node) {
                const FileRecord dirRec = m_Store.view(*node, dirScratch);
                if (!dirRec.fileName.empty() && dirRec.fileName != L".") {
                    baseMask |= expr.computeDirectorySegmentMask(
                        dirRec.fileName, dirRec.pinyinInitials, dirRec.pinyinFull);
                }
            }
            maskCache[hashFrnSlot(stepFrn)] = FlatMaskSlot{stepFrn, baseMask};
        }
        lastMaskParentFrn = parentFrn;
        lastDirMask = baseMask;
        return baseMask;
    };

    auto effectiveTier = [&expr](uint8_t rawTier, int rank) noexcept -> uint8_t {
        if (expr.isDirectoryFallbackRank(rank)) {
            return rawTier < tools3000::service::kPathTierGenericShortcut
                ? tools3000::service::kPathTierGenericShortcut
                : rawTier;
        }
        if (!expr.hasContentFilter() && rank == 0 &&
            rawTier == tools3000::service::kPathTierSystemAppData) {
            return tools3000::service::kPathTierPrimaryUser;
        }
        return rawTier;
    };

    std::vector<std::vector<FlatMaskSlot>> threadFlatMaskCaches(activeThreads);
    const bool useOptimisticDirPreFilter = expr.isFullySeparable() && hasSeparableClauses;
    const uint64_t negMask = expr.getNegatedSeparableGroupMask();
    uint64_t maximalDirMasks[8] = {rootClauseMask & ~negMask};
    size_t maximalDirMaskCount = 1;

    if (useOptimisticDirPreFilter) {
        std::vector<std::vector<uint64_t>> threadDirMasks(activeThreads);
        tools3000::service::QueryThreadPool::instance().parallelFor(activeThreads, [&](size_t t) {
            const size_t startIdx = t * chunkSize;
            const size_t endIdx = (std::min)(startIdx + chunkSize, totalRecords);
            auto& flatMaskCache = threadFlatMaskCaches[t];
            DWORDLONG lastMaskParentFrn = UINT64_MAX;
            uint64_t lastDirClauseMask = 0;
            auto& localMasks = threadDirMasks[t];
            tools3000::service::FileViewScratch candScratch;
            tools3000::service::FileViewScratch dirScratch;
            for (size_t i = startIdx; i < endIdx; ++i) {
                if (((i - startIdx) & cancelMask) == 0 && isCancelled && isCancelled()) break;
                const auto* stored = m_Store.at(i);
                if (!stored || !stored->isDirectory()) continue;
                const FileRecord dirRec = m_Store.view(*stored, candScratch);
                if (dirRec.fileName.empty() || dirRec.fileName == L".") continue;
                const uint64_t segMask = expr.computeDirectorySegmentMask(
                    dirRec.fileName, dirRec.pinyinInitials, dirRec.pinyinFull);
                if (segMask != 0) {
                    const uint64_t parentMask = getFastDirClauseMask(
                        dirRec.parentFileReferenceNumber, lastMaskParentFrn, lastDirClauseMask, flatMaskCache, dirScratch);
                    const uint64_t rawFullMask = parentMask | segMask;
                    if ((rawFullMask & negMask) == 0 && rawFullMask != 0 &&
                        std::find(localMasks.begin(), localMasks.end(), rawFullMask) == localMasks.end()) {
                        localMasks.push_back(rawFullMask);
                    }
                }
            }
        });
        if (isCancelled && isCancelled()) return;

        std::vector<uint64_t> allMasks;
        if ((rootClauseMask & negMask) == 0) allMasks.push_back(rootClauseMask);
        for (const auto& tm : threadDirMasks) {
            for (uint64_t m : tm) {
                if (std::find(allMasks.begin(), allMasks.end(), m) == allMasks.end()) allMasks.push_back(m);
            }
        }
        std::vector<uint64_t> antichain;
        for (size_t i = 0; i < allMasks.size(); ++i) {
            bool dominated = false;
            for (size_t j = 0; j < allMasks.size(); ++j) {
                if (i != j && (allMasks[i] & allMasks[j]) == allMasks[i] && allMasks[i] != allMasks[j]) {
                    dominated = true;
                    break;
                }
            }
            if (!dominated) antichain.push_back(allMasks[i]);
        }
        if (antichain.empty()) {
            maximalDirMasks[0] = rootClauseMask & ~negMask;
            maximalDirMaskCount = 1;
        } else if (antichain.size() <= 8) {
            maximalDirMaskCount = antichain.size();
            for (size_t k = 0; k < maximalDirMaskCount; ++k) maximalDirMasks[k] = antichain[k];
        } else {
            uint64_t unionMask = 0;
            for (uint64_t m : antichain) unionMask |= m;
            maximalDirMasks[0] = unionMask;
            maximalDirMaskCount = 1;
        }
    }

    struct PendingViewportStat {
        uint32_t slotIdx = 0;
        DWORDLONG frn = 0;
        uint64_t dirMask = 0;
        std::wstring fileName;
        std::wstring normalizedName;
        std::wstring pinyinInitials;
        std::wstring pinyinFull;
        std::wstring fullPath;
        bool isDirectory = false;
        uint32_t fileAttributes = 0;
        uint64_t fileSize = 0;
        uint64_t creationTime = 0;
        uint64_t lastWriteTime = 0;
        int32_t folderPriority = 200;
        uint8_t pathTier = tools3000::service::kPathTierPrimaryUser;
    };

    std::vector<std::vector<ViewportSlotHit>> threadHits(activeThreads);
    std::vector<std::vector<PendingViewportStat>> threadPending(activeThreads);

    tools3000::service::QueryThreadPool::instance().parallelFor(activeThreads, [&](size_t t) {
        const size_t startIdx = t * chunkSize;
        const size_t endIdx = (std::min)(startIdx + chunkSize, totalRecords);
        auto& flatMaskCache = threadFlatMaskCaches[t];
        DWORDLONG lastMaskParentFrn = UINT64_MAX;
        uint64_t lastDirClauseMask = 0;
        auto& localHits = threadHits[t];
        auto& localPending = threadPending[t];
        localHits.reserve(512);
        std::unordered_map<DWORDLONG, bool> localExCache;
        DWORDLONG lastExParentFrn = UINT64_MAX;
        bool lastExResult = false;
        std::wstring scratchPath;
        tools3000::service::FileViewScratch candScratch;
        tools3000::service::FileViewScratch dirScratch;

        for (size_t i = startIdx; i < endIdx; ++i) {
            if (((i - startIdx) & cancelMask) == 0 && isCancelled && isCancelled()) break;
            const auto* stored = m_Store.at(i);
            if (!stored) continue;
            const uint32_t attrs = stored->unpackAttributes();
            if (excludeOpts.excludeHidden && (attrs & FILE_ATTRIBUTE_HIDDEN)) continue;
            if (excludeOpts.excludeSystem && (attrs & FILE_ATTRIBUTE_SYSTEM)) continue;
            const bool isDir = stored->isDirectory();
            if (excludeOpts.excludeFolders && isDir) continue;
            if (!isDir && (excludeOpts.excludeFiles || excludeOpts.excludeShortcuts) &&
                shouldExcludeNonDirRecord(excludeOpts, isShortcutStoredRecord(m_Store, *stored))) {
                continue;
            }

            const FileRecord record = m_Store.view(*stored, candScratch);
            if (useOptimisticDirPreFilter) {
                bool possible = false;
                for (size_t m = 0; m < maximalDirMaskCount; ++m) {
                    if (expr.matchesSeparable(record, driveW, maximalDirMasks[m])) {
                        possible = true;
                        break;
                    }
                }
                if (!possible) continue;
            }

            const DWORDLONG id = record.fileReferenceNumber;
            const uint64_t dirMask = getFastDirClauseMask(
                record.parentFileReferenceNumber, lastMaskParentFrn, lastDirClauseMask, flatMaskCache, dirScratch);

            bool hasLazyPath = false;
            scratchPath.clear();
            auto getPath = [&]() -> const std::wstring& {
                if (!hasLazyPath) {
                    scratchPath = buildFullPath(id);
                    hasLazyPath = true;
                }
                return scratchPath;
            };

            SearchExpression::InMemoryMatchStatus matchStatus = SearchExpression::InMemoryMatchStatus::Matched;
            if (expr.isFullySeparable()) {
                if (!expr.matchesSeparable(record, driveW, dirMask)) continue;
            } else {
                matchStatus = expr.evaluateInMemoryWithDirMask(
                    record, driveW, dirMask, stored->isMetadataHydrated(), getPath);
                if (matchStatus == SearchExpression::InMemoryMatchStatus::Rejected) continue;
            }

            uint8_t dirClassFlags = 0;
            uint8_t pTier = tools3000::service::kPathTierPrimaryUser;
            int32_t fPriority = baseDrivePriority;
            if (stored->isTierComputed()) {
                dirClassFlags = stored->dirClassFlags;
                pTier = stored->pathTier();
                fPriority = stored->folderPriority();
            } else {
                uint8_t parentClassFlags = 0;
                uint8_t parentStateBits = 0;
                int32_t parentPriority = baseDrivePriority;
                if (record.parentFileReferenceNumber != 0) {
                    if (const auto* pNode = m_Store.find(record.parentFileReferenceNumber)) {
                        parentClassFlags = pNode->dirClassFlags;
                        parentStateBits = pNode->dirStateBits;
                        parentPriority = pNode->folderPriority();
                    }
                }
                dirClassFlags = parentClassFlags;
                tools3000::service::computeLeafTierAndPriority(
                    record.fileName, record.isDirectory, record.parentFileReferenceNumber,
                    parentClassFlags, parentStateBits, parentPriority, pTier, fPriority);
            }

            if (!queryExplicitRecycle &&
                ((dirClassFlags & tools3000::service::kDirClassRecycleBin) != 0 ||
                 (record.isDirectory && eqAsciiLower(record.fileName, L"$recycle.bin")))) {
                continue;
            }
            if (!queryExplicitRecent &&
                (dirClassFlags & tools3000::service::kDirClassRecentDir) != 0) {
                continue;
            }
            if (!excludeMatcher.empty()) {
                if (isAncestorExcludedByPattern(
                        record.parentFileReferenceNumber, lastExParentFrn, lastExResult, localExCache, dirScratch)) {
                    continue;
                }
                if (excludeMatcher.matchesSingleSegmentName(record.fileName, record.isDirectory)) continue;
                if (!allExcludePatternsSingleSegment) {
                    const std::wstring& p = getPath();
                    const std::wstring lowerP = tools3000::service::PathExclusionMatcher::normalizePathForMatch(p);
                    if (excludeMatcher.matchesNormalizedFullPath(lowerP, false)) continue;
                }
            }

            if (matchStatus == SearchExpression::InMemoryMatchStatus::NeedsDiskStat) {
                if (localPending.size() < 8192) {
                    (void)getPath();
                    PendingViewportStat ps;
                    ps.slotIdx = static_cast<uint32_t>(i);
                    ps.frn = id;
                    ps.dirMask = dirMask;
                    ps.fileName = std::wstring(record.fileName);
                    ps.normalizedName = std::wstring(record.normalizedName);
                    if (record.pinyinInitials.data() != record.fileName.data()) {
                        ps.pinyinInitials = std::wstring(record.pinyinInitials);
                    }
                    if (record.pinyinFull.data() != record.fileName.data()) {
                        ps.pinyinFull = std::wstring(record.pinyinFull);
                    }
                    ps.fullPath = std::move(scratchPath);
                    ps.isDirectory = record.isDirectory;
                    ps.fileAttributes = record.fileAttributes;
                    ps.fileSize = record.fileSize;
                    ps.creationTime = record.creationTime;
                    ps.lastWriteTime = record.lastWriteTime;
                    ps.folderPriority = fPriority;
                    ps.pathTier = pTier;
                    localPending.push_back(std::move(ps));
                }
                continue;
            }

            const int rnk = expr.calculateRank(record);
            const bool exactStem = expr.isExactStemMatch(record);
            uint8_t hitFlags = (record.isDirectory ? 1u : 0u) | (exactStem ? 2u : 0u);
            localHits.push_back(ViewportSlotHit{
                static_cast<uint32_t>(i),
                volumeIdx,
                effectiveTier(pTier, rnk),
                hitFlags,
                static_cast<int16_t>(rnk),
                static_cast<int16_t>(fPriority),
                stored->lastWriteSec,
            });
        }
    });

    lock.unlock();

    if (isCancelled && isCancelled()) return;

    size_t totalDirect = 0;
    size_t totalPending = 0;
    for (unsigned int t = 0; t < activeThreads; ++t) {
        totalDirect += threadHits[t].size();
        totalPending += threadPending[t].size();
    }
    outHits.reserve(outHits.size() + totalDirect + totalPending);
    for (unsigned int t = 0; t < activeThreads; ++t) {
        outHits.insert(outHits.end(), threadHits[t].begin(), threadHits[t].end());
    }

    if (totalPending > 0) {
        std::vector<PendingViewportStat> allPending;
        allPending.reserve(totalPending);
        for (unsigned int t = 0; t < activeThreads; ++t) {
            allPending.insert(allPending.end(),
                              std::make_move_iterator(threadPending[t].begin()),
                              std::make_move_iterator(threadPending[t].end()));
        }
        struct HydratedSlot {
            uint64_t frn = 0;
            uint64_t size = 0;
            uint64_t ctime = 0;
            uint64_t mtime = 0;
        };
        const size_t batchSize = 64;
        const size_t numBatches = (allPending.size() + batchSize - 1) / batchSize;
        std::vector<std::vector<ViewportSlotHit>> batchHits(numBatches);
        std::vector<std::vector<HydratedSlot>> batchHydrated(numBatches);
        tools3000::service::QueryThreadPool::instance().parallelFor(numBatches, [&](size_t bIdx) {
            const size_t s = bIdx * batchSize;
            const size_t e = (std::min)(s + batchSize, allPending.size());
            auto& bh = batchHits[bIdx];
            auto& bhy = batchHydrated[bIdx];
            for (size_t k = s; k < e; ++k) {
                if (isCancelled && isCancelled()) break;
                auto& item = allPending[k];
                uint64_t fSize = item.fileSize;
                uint64_t cTime = item.creationTime;
                uint64_t mTime = item.lastWriteTime;
                const bool statOk = queryFrnDiskMetadata(item.frn, item.fullPath, fSize, cTime, mTime);
                if (statOk) {
                    item.fileSize = fSize;
                    item.creationTime = cTime;
                    item.lastWriteTime = mTime;
                    bhy.push_back(HydratedSlot{item.frn, fSize, cTime, mTime});
                } else if (isRealTimeValidationEnabled()) {
                    continue;
                }
                FileRecord viewRec{};
                viewRec.fileReferenceNumber = item.frn;
                viewRec.fileName = item.fileName;
                viewRec.normalizedName = item.normalizedName;
                viewRec.pinyinInitials = item.pinyinInitials.empty()
                    ? std::wstring_view(item.fileName)
                    : std::wstring_view(item.pinyinInitials);
                viewRec.pinyinFull = !item.pinyinFull.empty()
                    ? std::wstring_view(item.pinyinFull)
                    : (item.pinyinInitials.empty() ? std::wstring_view(item.fileName) : std::wstring_view{});
                viewRec.isDirectory = item.isDirectory;
                viewRec.fileAttributes = item.fileAttributes;
                viewRec.fileSize = item.fileSize;
                viewRec.creationTime = item.creationTime;
                viewRec.lastWriteTime = item.lastWriteTime;
                if (expr.evaluateInMemoryWithDirMask(
                        viewRec, driveW, item.dirMask, true,
                        [&item]() { return item.fullPath; }) == SearchExpression::InMemoryMatchStatus::Matched) {
                    const int rnk = expr.calculateRank(viewRec);
                    const bool exactStem = expr.isExactStemMatch(viewRec);
                    const uint8_t flags = (item.isDirectory ? 1u : 0u) | (exactStem ? 2u : 0u);
                    bh.push_back(ViewportSlotHit{
                        item.slotIdx,
                        volumeIdx,
                        effectiveTier(item.pathTier, rnk),
                        flags,
                        static_cast<int16_t>(rnk),
                        static_cast<int16_t>(item.folderPriority),
                        tools3000::service::FileIndexStore::fileTimeToUnixSec(item.lastWriteTime),
                    });
                }
            }
        });
        if (!(isCancelled && isCancelled())) {
            for (auto& bh : batchHits) {
                outHits.insert(outHits.end(), bh.begin(), bh.end());
            }
            bool anyHydrated = false;
            for (const auto& bhy : batchHydrated) {
                if (!bhy.empty()) { anyHydrated = true; break; }
            }
            if (anyHydrated) {
                std::unique_lock writeLock(m_MapMutex);
                for (const auto& bhy : batchHydrated) {
                    for (const auto& hs : bhy) {
                        m_Store.updateMetadata(hs.frn, hs.size, hs.ctime, hs.mtime);
                    }
                }
            }
        }
    }
}

void MftParser::ExtractViewportSortKeys(
    const std::vector<ViewportSlotHit>& hits,
    size_t beginIdx,
    size_t endIdx,
    ViewportSortField sortField,
    bool emptyQuery,
    const tools3000::service::db::RunHistorySnapshot* runHistorySnap,
    const std::unordered_set<std::wstring>* runHistoryBasenamesLower,
    std::vector<ViewportSortKeyEntry>& outKeys,
    const CancellationCheck& isCancelled,
    FolderFileOrder folderFileOrder) const {
    if (beginIdx >= endIdx || endIdx > hits.size()) return;
    const size_t count = endIdx - beginIdx;
    const bool hasRunHistory = (runHistorySnap != nullptr && !runHistorySnap->empty() &&
                                runHistoryBasenamesLower != nullptr && !runHistoryBasenamesLower->empty());

    std::shared_lock lock(m_MapMutex);

    const unsigned int hwThreads = std::thread::hardware_concurrency();
    unsigned int numThreads = (count < 20000) ? 1u : std::clamp(hwThreads, 1u, 12u);
    const size_t chunk = (count + numThreads - 1) / numThreads;
    unsigned int active = 0;
    for (unsigned int t = 0; t < numThreads; ++t) {
        if (t * chunk < count) ++active;
    }

    tools3000::service::QueryThreadPool::instance().parallelFor(active, [&](size_t t) {
        const size_t lo = beginIdx + t * chunk;
        const size_t hi = (std::min)(lo + chunk, endIdx);
        tools3000::service::FileViewScratch scratch;

        for (size_t idx = lo; idx < hi; ++idx) {
            if (((idx - lo) & 0x7FFu) == 0 && isCancelled && isCancelled()) break;
            const auto& h = hits[idx];
            const auto* rec = m_Store.at(h.slotIdx);
            ViewportSortKeyEntry entry{};
            entry.slotIdx = h.slotIdx;
            entry.volumeIdx = h.volumeIdx;
            if (!rec) {
                entry.primaryKey = UINT64_MAX;
                outKeys[idx] = entry;
                continue;
            }

            switch (sortField) {
                case ViewportSortField::Name: {
                    packNamePrefixKey4(m_Store, *rec, entry.primaryKey, entry.secondaryKey);
                    break;
                }
                case ViewportSortField::Path: {
                    packPathPrefixKey(m_Store, m_DriveLetter, *rec, entry.primaryKey, entry.secondaryKey);
                    break;
                }
                case ViewportSortField::Size: {
                    entry.primaryKey = rec->isDirectory() ? 0ULL : m_Store.fileSizeOf(*rec);
                    entry.secondaryKey = rec->isDirectory() ? 0u : 1u;
                    break;
                }
                case ViewportSortField::Modified: {
                    entry.primaryKey = static_cast<uint64_t>(rec->lastWriteSec);
                    entry.secondaryKey = rec->isDirectory() ? 1u : 0u;
                    break;
                }
                case ViewportSortField::Created: {
                    const uint64_t ctime = m_Store.creationTimeOf(*rec);
                    entry.primaryKey = (ctime != 0) ? ctime : m_Store.lastWriteTimeOf(*rec);
                    entry.secondaryKey = rec->isDirectory() ? 1u : 0u;
                    break;
                }
                case ViewportSortField::Accessed: {
                    entry.primaryKey = m_Store.lastWriteTimeOf(*rec);
                    entry.secondaryKey = rec->isDirectory() ? 1u : 0u;
                    break;
                }
                case ViewportSortField::Ext:
                case ViewportSortField::Type: {
                    packExtPrefixKey4(m_Store, *rec, entry.primaryKey, entry.secondaryKey);
                    break;
                }
                case ViewportSortField::Attributes: {
                    entry.primaryKey = static_cast<uint64_t>(rec->unpackAttributes());
                    entry.secondaryKey = rec->isDirectory() ? 1u : 0u;
                    break;
                }
                case ViewportSortField::RunCount: {
                    uint64_t rc = 0;
                    if (hasRunHistory) {
                        const FileRecord view = m_Store.view(*rec, scratch);
                        if (runHistoryBasenamesLower->find(std::wstring(view.normalizedName)) !=
                            runHistoryBasenamesLower->end()) {
                            const std::wstring full = buildFullPath(rec->frn);
                            rc = runHistorySnap->getRunCount(full);
                        }
                    }
                    entry.primaryKey = rc;
                    entry.secondaryKey = static_cast<uint16_t>(rec->lastWriteSec >> 16);
                    break;
                }
                case ViewportSortField::Relevance:
                default: {
                    if (emptyQuery) {
                        // Everything 空查询默认体验：按名称自然升序铺陈全盘文件
                        packNamePrefixKey4(m_Store, *rec, entry.primaryKey, entry.secondaryKey);
                    } else {
                        bool promoted = false;
                        uint16_t frecBonus = 0;
                        if (hasRunHistory) {
                            const FileRecord view = m_Store.view(*rec, scratch);
                            if (runHistoryBasenamesLower->find(std::wstring(view.normalizedName)) !=
                                runHistoryBasenamesLower->end()) {
                                const std::wstring full = buildFullPath(rec->frn);
                                const auto st = runHistorySnap->lookup(full);
                                if (st.frecencyScore >= 300.0) {
                                    promoted = true;
                                }
                                if (st.frecencyScore > 0.0) {
                                    frecBonus = static_cast<uint16_t>(
                                        (std::min)(65535.0, st.frecencyScore * 10.0));
                                }
                            }
                        }
                        entry.primaryKey = packRelevanceSortKey(h, *rec, promoted, folderFileOrder);
                        entry.secondaryKey = static_cast<uint16_t>(UINT16_MAX - frecBonus);
                    }
                    break;
                }
            }

            outKeys[idx] = entry;
        }
    });
}

std::vector<SearchResult> MftParser::MaterializeViewportSlice(
    const std::vector<uint32_t>& slotIndices,
    bool hydrateMissingMetadata) {
    std::vector<SearchResult> out;
    out.reserve(slotIndices.size());
    if (slotIndices.empty()) return out;

    struct SliceMeta {
        uint64_t frn = 0;
        bool alreadyHydrated = false;
        bool valid = false;
    };
    std::vector<SliceMeta> metas(slotIndices.size());

    {
        std::shared_lock lock(m_MapMutex);
        for (size_t i = 0; i < slotIndices.size(); ++i) {
            const auto* rec = m_Store.at(slotIndices[i]);
            if (!rec) {
                out.push_back(SearchResult{});
                continue;
            }
            metas[i] = SliceMeta{rec->frn, rec->isMetadataHydrated(), true};
            out.push_back(SearchResult{
                m_Store.copyFileName(*rec),
                buildFullPath(rec->frn),
                rec->isDirectory(),
                m_Store.fileSizeOf(*rec),
                m_Store.creationTimeOf(*rec),
                m_Store.lastWriteTimeOf(*rec),
                0,
                rec->folderPriority(),
                rec->pathTier(),
                0ULL,
                rec->unpackAttributes(),
            });
        }
    }

    if (!hydrateMissingMetadata) {
        return out;
    }

    // 严格低预算按页水化：翻页响应必须锁定 < 15ms（机械盘 < 6ms），不阻塞 144FPS 拖拽滚动条
    const auto budget = m_IsRotationalDisk
        ? std::chrono::milliseconds(6)
        : std::chrono::milliseconds(15);
    const size_t maxStats = m_IsRotationalDisk ? 16u : 64u;
    const auto t0 = std::chrono::steady_clock::now();
    size_t statsDone = 0;

    struct HydratedEntry {
        uint64_t frn = 0;
        uint64_t size = 0;
        uint64_t ctime = 0;
        uint64_t mtime = 0;
    };
    std::vector<HydratedEntry> toWriteBack;
    toWriteBack.reserve(32);

    for (size_t i = 0; i < out.size(); ++i) {
        if (!metas[i].valid || out[i].fullPath.empty()) continue;
        const bool needsStat = !metas[i].alreadyHydrated ||
                               (!out[i].isDirectory && out[i].fileSize == 0) ||
                               out[i].creationTime == 0 ||
                               out[i].lastAccessTime == 0;
        if (!needsStat) continue;
        if (statsDone >= maxStats) break;
        if ((statsDone & 0x03u) == 0 && (std::chrono::steady_clock::now() - t0) >= budget) break;

        if (hydrateResultProperties(out[i]) == HydrateResult::Valid) {
            if (!metas[i].alreadyHydrated && (out[i].fileSize != 0 || out[i].lastWriteTime != 0)) {
                toWriteBack.push_back(HydratedEntry{
                    metas[i].frn, out[i].fileSize, out[i].creationTime, out[i].lastWriteTime});
            }
        }
        ++statsDone;
    }

    if (!toWriteBack.empty()) {
        std::unique_lock writeLock(m_MapMutex);
        for (const auto& e : toWriteBack) {
            m_Store.updateMetadata(e.frn, e.size, e.ctime, e.mtime);
        }
    }

    return out;
}


