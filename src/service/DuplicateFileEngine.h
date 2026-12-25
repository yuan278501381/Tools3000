#pragma once
#ifndef TOOLS3000_SERVICE_DUPLICATEFILEENGINE_H
#define TOOLS3000_SERVICE_DUPLICATEFILEENGINE_H

// ─────────────────────────────────────────────────────────────────────────────
// DuplicateFileEngine.h — 全局跨多卷重复文件过滤与直觉分组排序引擎 (SSOT)
// 供 MftParser.h 尾部引入（依赖完整的 MftParser / SearchExpression 定义），
// 统一服务于 openViewport、runNameSearch 与单卷 MftParser::Search。
// ─────────────────────────────────────────────────────────────────────────────

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cwctype>
#include <memory>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

namespace tools3000::service {

inline constexpr size_t kMaxDuplicateFilterCandidates = 2000000u;

struct DuplicateFilterResult {
    size_t totalGroups = 0;
    bool truncatedCandidates = false;
};

namespace dupe_detail {

inline wchar_t foldLowerFastDupe(wchar_t ch) noexcept {
    if (ch >= L'A' && ch <= L'Z') {
        return static_cast<wchar_t>(ch - L'A' + L'a');
    }
    if (ch < 0x80) {
        return ch;
    }
    return static_cast<wchar_t>(std::towlower(ch));
}

inline uint64_t hashLowerNameFnv1a64(std::wstring_view name) noexcept {
    uint64_t h = 14695981039346656037ULL;
    for (wchar_t ch : name) {
        const uint16_t lo = static_cast<uint16_t>(foldLowerFastDupe(ch));
        h ^= static_cast<uint64_t>(lo & 0xFFu);
        h *= 1099511628211ULL;
        h ^= static_cast<uint64_t>(lo >> 8);
        h *= 1099511628211ULL;
    }
    return h == 0ULL ? 1ULL : h;
}

inline int compareWidePathIgnoreCase(const std::wstring& a, const std::wstring& b) noexcept {
    const int cmp = _wcsicmp(a.c_str(), b.c_str());
    if (cmp != 0) return cmp;
    if (a < b) return -1;
    if (a > b) return 1;
    return 0;
}

inline std::vector<std::pair<size_t, size_t>> normalizeVolumeSpansForHits(
    const std::vector<std::shared_ptr<MftParser>>& volumes,
    const std::vector<ViewportSlotHit>& hits,
    const std::vector<std::pair<size_t, size_t>>& existingSpans) {
    if (existingSpans.size() == volumes.size()) {
        bool valid = true;
        for (size_t vi = 0; vi < existingSpans.size(); ++vi) {
            if (existingSpans[vi].first > existingSpans[vi].second ||
                existingSpans[vi].second > hits.size()) {
                valid = false;
                break;
            }
        }
        if (valid) {
            return existingSpans;
        }
    }
    return {};
}

}  // namespace dupe_detail

/// 跨多卷全局两遍哈希重复文件过滤（SSOT）：
/// - `FileName` (`dupe:` / `重复:`)：按文件名不区分大小写找出计数 >= 2 的重复文件，自动排除目录；
/// - `FileSize` (`sizedupe:` / `同大小:`)：按精确字节大小 `fileSize > 0` 找出计数 >= 2 的同大小重复文件，
///   自动排除目录与 0 字节空文件；并尊重 `kMaxDuplicateFilterCandidates` 安全上限防止 OOM。
inline DuplicateFilterResult filterDuplicateViewportHits(
    const std::vector<std::shared_ptr<MftParser>>& volumes,
    SearchDuplicateMode mode,
    std::vector<ViewportSlotHit>& inOutHits,
    std::vector<std::pair<size_t, size_t>>& inOutVolumeSpans,
    const MftParser::CancellationCheck& isCancelled = {}) {
    DuplicateFilterResult result{};
    if (mode == SearchDuplicateMode::None || inOutHits.empty() || volumes.empty()) {
        return result;
    }
    if (isCancelled && isCancelled()) {
        inOutHits.clear();
        inOutVolumeSpans.assign(volumes.size(), {0u, 0u});
        return result;
    }

    if (inOutHits.size() > kMaxDuplicateFilterCandidates) {
        inOutHits.resize(kMaxDuplicateFilterCandidates);
        result.truncatedCandidates = true;
        for (auto& sp : inOutVolumeSpans) {
            if (sp.first > kMaxDuplicateFilterCandidates) sp.first = kMaxDuplicateFilterCandidates;
            if (sp.second > kMaxDuplicateFilterCandidates) sp.second = kMaxDuplicateFilterCandidates;
        }
    }

    const size_t n = inOutHits.size();
    const size_t volCount = volumes.size();

    const auto validSpans = dupe_detail::normalizeVolumeSpansForHits(volumes, inOutHits, inOutVolumeSpans);
    std::vector<std::vector<size_t>> volHitIndices;
    if (validSpans.empty()) {
        volHitIndices.resize(volCount);
        for (size_t i = 0; i < n; ++i) {
            if (inOutHits[i].volumeIdx < volCount) {
                volHitIndices[inOutHits[i].volumeIdx].push_back(i);
            }
        }
    }

    auto forEachVolumeHitIndices = [&](size_t vi, auto&& fn) {
        if (!validSpans.empty()) {
            const auto [bIdx, eIdx] = validSpans[vi];
            for (size_t idx = bIdx; idx < eIdx; ++idx) {
                fn(idx);
            }
        } else if (vi < volHitIndices.size()) {
            for (size_t idx : volHitIndices[vi]) {
                fn(idx);
            }
        }
    };

    std::vector<uint8_t> keepMask(n, 0);

    if (mode == SearchDuplicateMode::FileSize) {
        constexpr size_t kSmallDupeHydrateThreshold = 4096u;
        constexpr uint32_t kSmallDupeHydrateBudgetMs = 150u;
        if (n <= kSmallDupeHydrateThreshold) {
            for (size_t vi = 0; vi < volCount; ++vi) {
                if (!volumes[vi] || volumes[vi]->isExternalFolderVolume() || volumes[vi]->isRotationalDisk()) {
                    continue;
                }
                std::vector<size_t> hitIndices;
                std::vector<uint32_t> slotsToCheck;
                forEachVolumeHitIndices(vi, [&](size_t idx) {
                    if ((inOutHits[idx].flags & 1u) == 0u) {
                        hitIndices.push_back(idx);
                        slotsToCheck.push_back(inOutHits[idx].slotIdx);
                    }
                });
                if (!slotsToCheck.empty()) {
                    volumes[vi]->hydrateSmallUnhydratedSizesBounded(slotsToCheck, kSmallDupeHydrateBudgetMs, isCancelled);
                    // 关键防退化：水合若触发只读基线 promoteBaselineToDelta 迁槽，旧 baseSlot 已被掩蔽，
                    // 必须立刻将刷新后的逻辑 slotIdx 写回 inOutHits，否则后续 store.at() 会读出 nullptr！
                    for (size_t k = 0; k < hitIndices.size(); ++k) {
                        inOutHits[hitIndices[k]].slotIdx = slotsToCheck[k];
                    }
                }
            }
        }

        std::vector<uint64_t> hitSizes(n, 0ULL);
        std::unordered_map<uint64_t, uint32_t> sizeCounts;
        sizeCounts.reserve((std::min<size_t>)(n, 65536u));

        for (size_t vi = 0; vi < volCount; ++vi) {
            if (isCancelled && isCancelled()) {
                inOutHits.clear();
                inOutVolumeSpans.assign(volCount, {0u, 0u});
                return result;
            }
            if (!volumes[vi]) continue;
            volumes[vi]->withReadLock([&](const FileIndexStore& store) {
                size_t localCount = 0;
                forEachVolumeHitIndices(vi, [&](size_t idx) {
                    if (((localCount++ & 0xFFFu) == 0) && isCancelled && isCancelled()) return;
                    const auto* rec = store.at(inOutHits[idx].slotIdx);
                    if (!rec || rec->isDirectory()) return;
                    const uint64_t sz = store.fileSizeOf(*rec);
                    if (sz == 0ULL) return;
                    hitSizes[idx] = sz;
                    ++sizeCounts[sz];
                });
            });
        }
        if (isCancelled && isCancelled()) {
            inOutHits.clear();
            inOutVolumeSpans.assign(volCount, {0u, 0u});
            return result;
        }

        for (const auto& [sz, cnt] : sizeCounts) {
            if (cnt >= 2u) {
                ++result.totalGroups;
            }
        }
        for (size_t i = 0; i < n; ++i) {
            if (hitSizes[i] != 0ULL) {
                const auto it = sizeCounts.find(hitSizes[i]);
                if (it != sizeCounts.end() && it->second >= 2u) {
                    keepMask[i] = 1u;
                }
            }
        }
    } else if (mode == SearchDuplicateMode::FileName) {
        std::vector<uint64_t> hitHashes(n, 0ULL);
        std::unordered_map<uint64_t, uint32_t> hashCounts;
        hashCounts.reserve((std::min<size_t>)(n, 65536u));

        for (size_t vi = 0; vi < volCount; ++vi) {
            if (isCancelled && isCancelled()) {
                inOutHits.clear();
                inOutVolumeSpans.assign(volCount, {0u, 0u});
                return result;
            }
            if (!volumes[vi]) continue;
            volumes[vi]->withReadLock([&](const FileIndexStore& store) {
                FileViewScratch scratch;
                size_t localCount = 0;
                forEachVolumeHitIndices(vi, [&](size_t idx) {
                    if (((localCount++ & 0xFFFu) == 0) && isCancelled && isCancelled()) return;
                    const auto* rec = store.at(inOutHits[idx].slotIdx);
                    if (!rec || rec->isDirectory()) return;
                    const FileRecord view = store.view(*rec, scratch);
                    if (view.fileName.empty()) return;
                    const uint64_t h = dupe_detail::hashLowerNameFnv1a64(view.fileName);
                    hitHashes[idx] = h;
                    ++hashCounts[h];
                });
            });
        }
        if (isCancelled && isCancelled()) {
            inOutHits.clear();
            inOutVolumeSpans.assign(volCount, {0u, 0u});
            return result;
        }

        std::unordered_map<std::wstring, uint32_t> exactNameCounts;
        size_t candidateDupSlots = 0;
        for (size_t i = 0; i < n; ++i) {
            if (hitHashes[i] != 0ULL) {
                const auto it = hashCounts.find(hitHashes[i]);
                if (it != hashCounts.end() && it->second >= 2u) {
                    ++candidateDupSlots;
                } else {
                    hitHashes[i] = 0ULL;
                }
            }
        }
        hashCounts.clear();
        exactNameCounts.reserve((std::min<size_t>)(candidateDupSlots, 65536u));

        if (candidateDupSlots > 0u) {
            for (size_t vi = 0; vi < volCount; ++vi) {
                if (isCancelled && isCancelled()) {
                    inOutHits.clear();
                    inOutVolumeSpans.assign(volCount, {0u, 0u});
                    return result;
                }
                if (!volumes[vi]) continue;
                volumes[vi]->withReadLock([&](const FileIndexStore& store) {
                    FileViewScratch scratch;
                    size_t localCount = 0;
                    forEachVolumeHitIndices(vi, [&](size_t idx) {
                        if (hitHashes[idx] == 0ULL) return;
                        if (((localCount++ & 0xFFFu) == 0) && isCancelled && isCancelled()) return;
                        const auto* rec = store.at(inOutHits[idx].slotIdx);
                        if (!rec || rec->isDirectory()) {
                            hitHashes[idx] = 0ULL;
                            return;
                        }
                        const FileRecord view = store.view(*rec, scratch);
                        if (view.fileName.empty()) {
                            hitHashes[idx] = 0ULL;
                            return;
                        }
                        std::wstring lowerName = SearchExpression::normalize(view.fileName);
                        ++exactNameCounts[std::move(lowerName)];
                    });
                });
            }
            if (isCancelled && isCancelled()) {
                inOutHits.clear();
                inOutVolumeSpans.assign(volCount, {0u, 0u});
                return result;
            }

            for (const auto& [name, cnt] : exactNameCounts) {
                if (cnt >= 2u) {
                    ++result.totalGroups;
                }
            }

            for (size_t vi = 0; vi < volCount; ++vi) {
                if (isCancelled && isCancelled()) {
                    inOutHits.clear();
                    inOutVolumeSpans.assign(volCount, {0u, 0u});
                    return result;
                }
                if (!volumes[vi]) continue;
                volumes[vi]->withReadLock([&](const FileIndexStore& store) {
                    FileViewScratch scratch;
                    size_t localCount = 0;
                    forEachVolumeHitIndices(vi, [&](size_t idx) {
                        if (hitHashes[idx] == 0ULL) return;
                        if (((localCount++ & 0xFFFu) == 0) && isCancelled && isCancelled()) return;
                        const auto* rec = store.at(inOutHits[idx].slotIdx);
                        if (!rec || rec->isDirectory()) return;
                        const FileRecord view = store.view(*rec, scratch);
                        const std::wstring lowerName = SearchExpression::normalize(view.fileName);
                        const auto it = exactNameCounts.find(lowerName);
                        if (it != exactNameCounts.end() && it->second >= 2u) {
                            keepMask[idx] = 1u;
                        }
                    });
                });
            }
        }
    }

    if (isCancelled && isCancelled()) {
        inOutHits.clear();
        inOutVolumeSpans.assign(volCount, {0u, 0u});
        return result;
    }

    std::vector<ViewportSlotHit> compacted;
    compacted.reserve(n / 4u + 16u);
    inOutVolumeSpans.assign(volCount, {0u, 0u});
    for (size_t vi = 0; vi < volCount; ++vi) {
        const size_t beginOut = compacted.size();
        forEachVolumeHitIndices(vi, [&](size_t idx) {
            if (keepMask[idx] != 0u) {
                compacted.push_back(inOutHits[idx]);
            }
        });
        inOutVolumeSpans[vi] = {beginOut, compacted.size()};
    }
    inOutHits = std::move(compacted);
    return result;
}

/// 重复文件直觉默认分组排序：
/// - `FileSize` (`sizedupe:`)：按 `fileSize` 降序 + 完整路径不区分大小写升序（最大浪费空间排最前，同组紧挨）；
/// - `FileName` (`dupe:`)：按 `filename` 不区分大小写升序 + `fileSize` 降序 + 路径升序（同名文件紧挨）。
inline bool sortDuplicateViewportHits(
    const std::vector<std::shared_ptr<MftParser>>& volumes,
    SearchDuplicateMode mode,
    const std::vector<ViewportSlotHit>& hits,
    std::vector<ViewportSortKeyEntry>& outKeys,
    const MftParser::CancellationCheck& isCancelled = {}) {
    outKeys.clear();
    if (hits.empty()) {
        return true;
    }
    if (isCancelled && isCancelled()) {
        return false;
    }

    const size_t n = hits.size();
    const size_t volCount = volumes.size();
    std::vector<std::vector<size_t>> volBuckets(volCount);
    for (size_t i = 0; i < n; ++i) {
        if (hits[i].volumeIdx < volCount) {
            volBuckets[hits[i].volumeIdx].push_back(i);
        }
    }

    if (mode == SearchDuplicateMode::FileSize) {
        struct SizeDupeItem {
            uint64_t fileSize = 0;
            uint32_t slotIdx = 0;
            uint16_t volumeIdx = 0;
            uint64_t frn = 0;
            std::wstring fullPath;
        };
        std::vector<SizeDupeItem> items(n);
        for (size_t vi = 0; vi < volCount; ++vi) {
            if (isCancelled && isCancelled()) return false;
            if (!volumes[vi] || volBuckets[vi].empty()) continue;
            volumes[vi]->withReadLock([&](const FileIndexStore& store) {
                for (size_t idx : volBuckets[vi]) {
                    const auto& h = hits[idx];
                    items[idx].slotIdx = h.slotIdx;
                    items[idx].volumeIdx = h.volumeIdx;
                    if (const auto* rec = store.at(h.slotIdx)) {
                        items[idx].fileSize = rec->isDirectory() ? 0ULL : store.fileSizeOf(*rec);
                        items[idx].frn = rec->frn;
                    }
                }
            });
        }
        if (isCancelled && isCancelled()) return false;

        std::sort(items.begin(), items.end(), [](const SizeDupeItem& a, const SizeDupeItem& b) noexcept {
            if (a.fileSize != b.fileSize) return a.fileSize > b.fileSize;
            if (a.volumeIdx != b.volumeIdx) return a.volumeIdx < b.volumeIdx;
            return a.slotIdx < b.slotIdx;
        });

        constexpr size_t kMaxExactPathGroupSize = 8192u;
        constexpr size_t kMaxTotalExactPaths = 262144u;
        std::vector<std::pair<size_t, size_t>> groupsNeedingPathSort;
        std::vector<std::vector<size_t>> pathBuildBuckets(volCount);
        size_t scheduledPaths = 0;
        for (size_t i = 0; i < n;) {
            size_t j = i + 1;
            while (j < n && items[j].fileSize == items[i].fileSize) {
                ++j;
            }
            const size_t gLen = j - i;
            if (gLen >= 2u && gLen <= kMaxExactPathGroupSize &&
                scheduledPaths + gLen <= kMaxTotalExactPaths) {
                groupsNeedingPathSort.emplace_back(i, j);
                for (size_t k = i; k < j; ++k) {
                    if (items[k].volumeIdx < volCount && items[k].frn != 0ULL) {
                        pathBuildBuckets[items[k].volumeIdx].push_back(k);
                    }
                }
                scheduledPaths += gLen;
            }
            i = j;
        }

        for (size_t vi = 0; vi < volCount; ++vi) {
            if (isCancelled && isCancelled()) return false;
            if (!volumes[vi] || pathBuildBuckets[vi].empty()) continue;
            const auto& vol = volumes[vi];
            vol->withReadLock([&](const FileIndexStore&) {
                size_t cnt = 0;
                for (size_t itemIdx : pathBuildBuckets[vi]) {
                    if (((cnt++ & 0x3FFu) == 0) && isCancelled && isCancelled()) return;
                    items[itemIdx].fullPath = vol->buildFullPathLocked(items[itemIdx].frn);
                }
            });
        }
        if (isCancelled && isCancelled()) return false;

        for (const auto& [gBegin, gEnd] : groupsNeedingPathSort) {
            std::sort(
                items.begin() + static_cast<std::ptrdiff_t>(gBegin),
                items.begin() + static_cast<std::ptrdiff_t>(gEnd),
                [](const SizeDupeItem& a, const SizeDupeItem& b) noexcept {
                    const int cmp = dupe_detail::compareWidePathIgnoreCase(a.fullPath, b.fullPath);
                    if (cmp != 0) return cmp < 0;
                    if (a.volumeIdx != b.volumeIdx) return a.volumeIdx < b.volumeIdx;
                    return a.slotIdx < b.slotIdx;
                });
        }

        outKeys.resize(n);
        for (size_t i = 0; i < n; ++i) {
            outKeys[i] = ViewportSortKeyEntry{
                UINT64_MAX - items[i].fileSize,
                items[i].slotIdx,
                items[i].volumeIdx,
                0u
            };
        }
        return true;
    }

    if (mode == SearchDuplicateMode::FileName) {
        struct NameDupeItem {
            std::wstring lowerName;
            uint64_t fileSize = 0;
            uint32_t slotIdx = 0;
            uint16_t volumeIdx = 0;
            uint64_t frn = 0;
            std::wstring fullPath;
        };
        std::vector<NameDupeItem> items(n);
        for (size_t vi = 0; vi < volCount; ++vi) {
            if (isCancelled && isCancelled()) return false;
            if (!volumes[vi] || volBuckets[vi].empty()) continue;
            volumes[vi]->withReadLock([&](const FileIndexStore& store) {
                FileViewScratch scratch;
                size_t cnt = 0;
                for (size_t idx : volBuckets[vi]) {
                    if (((cnt++ & 0xFFFu) == 0) && isCancelled && isCancelled()) return;
                    const auto& h = hits[idx];
                    items[idx].slotIdx = h.slotIdx;
                    items[idx].volumeIdx = h.volumeIdx;
                    if (const auto* rec = store.at(h.slotIdx)) {
                        const FileRecord view = store.view(*rec, scratch);
                        items[idx].lowerName = SearchExpression::normalize(view.fileName);
                        items[idx].fileSize = rec->isDirectory() ? 0ULL : store.fileSizeOf(*rec);
                        items[idx].frn = rec->frn;
                    }
                }
            });
        }
        if (isCancelled && isCancelled()) return false;

        std::sort(items.begin(), items.end(), [](const NameDupeItem& a, const NameDupeItem& b) noexcept {
            if (a.lowerName != b.lowerName) return a.lowerName < b.lowerName;
            if (a.fileSize != b.fileSize) return a.fileSize > b.fileSize;
            if (a.volumeIdx != b.volumeIdx) return a.volumeIdx < b.volumeIdx;
            return a.slotIdx < b.slotIdx;
        });

        constexpr size_t kMaxExactPathGroupSize = 4096u;
        constexpr size_t kMaxTotalExactPaths = 131072u;
        std::vector<std::pair<size_t, size_t>> tieGroups;
        std::vector<std::vector<size_t>> pathBuildBuckets(volCount);
        size_t scheduledPaths = 0;
        for (size_t i = 0; i < n;) {
            size_t j = i + 1;
            while (j < n &&
                   items[j].lowerName == items[i].lowerName &&
                   items[j].fileSize == items[i].fileSize) {
                ++j;
            }
            const size_t gLen = j - i;
            if (gLen >= 2u && gLen <= kMaxExactPathGroupSize &&
                scheduledPaths + gLen <= kMaxTotalExactPaths) {
                tieGroups.emplace_back(i, j);
                for (size_t k = i; k < j; ++k) {
                    if (items[k].volumeIdx < volCount && items[k].frn != 0ULL) {
                        pathBuildBuckets[items[k].volumeIdx].push_back(k);
                    }
                }
                scheduledPaths += gLen;
            }
            i = j;
        }
        for (size_t vi = 0; vi < volCount; ++vi) {
            if (isCancelled && isCancelled()) return false;
            if (!volumes[vi] || pathBuildBuckets[vi].empty()) continue;
            const auto& vol = volumes[vi];
            vol->withReadLock([&](const FileIndexStore&) {
                for (size_t itemIdx : pathBuildBuckets[vi]) {
                    items[itemIdx].fullPath = vol->buildFullPathLocked(items[itemIdx].frn);
                }
            });
        }
        if (isCancelled && isCancelled()) return false;

        for (const auto& [gBegin, gEnd] : tieGroups) {
            std::sort(
                items.begin() + static_cast<std::ptrdiff_t>(gBegin),
                items.begin() + static_cast<std::ptrdiff_t>(gEnd),
                [](const NameDupeItem& a, const NameDupeItem& b) noexcept {
                    const int cmp = dupe_detail::compareWidePathIgnoreCase(a.fullPath, b.fullPath);
                    if (cmp != 0) return cmp < 0;
                    if (a.volumeIdx != b.volumeIdx) return a.volumeIdx < b.volumeIdx;
                    return a.slotIdx < b.slotIdx;
                });
        }

        outKeys.resize(n);
        for (size_t i = 0; i < n; ++i) {
            outKeys[i] = ViewportSortKeyEntry{
                static_cast<uint64_t>(i),
                items[i].slotIdx,
                items[i].volumeIdx,
                0u
            };
        }
        return true;
    }

    return true;
}

/// 面向已物化 `SearchResult` 列表的重复文件过滤与默认分组排序（供单卷 `MftParser::Search` 与非管理员 ACL 复核复用）。
inline size_t filterAndSortDuplicateSearchResults(
    std::vector<SearchResult>& inOutResults,
    SearchDuplicateMode mode) {
    if (mode == SearchDuplicateMode::None || inOutResults.empty()) {
        return 0u;
    }

    inOutResults.erase(
        std::remove_if(inOutResults.begin(), inOutResults.end(),
                       [](const SearchResult& r) { return r.isDirectory; }),
        inOutResults.end());

    size_t groupCount = 0u;
    if (mode == SearchDuplicateMode::FileSize) {
        std::unordered_map<uint64_t, uint32_t> counts;
        counts.reserve(inOutResults.size());
        for (const auto& r : inOutResults) {
            if (r.fileSize > 0ULL) {
                ++counts[r.fileSize];
            }
        }
        for (const auto& [sz, cnt] : counts) {
            if (cnt >= 2u) ++groupCount;
        }
        inOutResults.erase(
            std::remove_if(inOutResults.begin(), inOutResults.end(),
                           [&counts](const SearchResult& r) {
                               if (r.fileSize == 0ULL) return true;
                               const auto it = counts.find(r.fileSize);
                               return it == counts.end() || it->second < 2u;
                           }),
            inOutResults.end());
        std::sort(inOutResults.begin(), inOutResults.end(),
                  [](const SearchResult& a, const SearchResult& b) noexcept {
                      if (a.fileSize != b.fileSize) return a.fileSize > b.fileSize;
                      return dupe_detail::compareWidePathIgnoreCase(a.fullPath, b.fullPath) < 0;
                  });
        return groupCount;
    }

    if (mode == SearchDuplicateMode::FileName) {
        std::unordered_map<std::wstring, uint32_t> counts;
        counts.reserve(inOutResults.size());
        std::vector<std::wstring> lowerNames;
        lowerNames.reserve(inOutResults.size());
        for (const auto& r : inOutResults) {
            std::wstring lower = SearchExpression::normalize(r.fileName);
            if (!lower.empty()) {
                ++counts[lower];
            }
            lowerNames.push_back(std::move(lower));
        }
        for (const auto& [nm, cnt] : counts) {
            if (cnt >= 2u) ++groupCount;
        }
        struct TaggedRes {
            SearchResult res;
            std::wstring lowerName;
        };
        std::vector<TaggedRes> kept;
        kept.reserve(inOutResults.size());
        for (size_t i = 0; i < inOutResults.size(); ++i) {
            if (!lowerNames[i].empty()) {
                const auto it = counts.find(lowerNames[i]);
                if (it != counts.end() && it->second >= 2u) {
                    kept.push_back(TaggedRes{std::move(inOutResults[i]), std::move(lowerNames[i])});
                }
            }
        }
        std::sort(kept.begin(), kept.end(),
                  [](const TaggedRes& a, const TaggedRes& b) noexcept {
                      if (a.lowerName != b.lowerName) return a.lowerName < b.lowerName;
                      if (a.res.fileSize != b.res.fileSize) return a.res.fileSize > b.res.fileSize;
                      return dupe_detail::compareWidePathIgnoreCase(a.res.fullPath, b.res.fullPath) < 0;
                  });
        inOutResults.clear();
        inOutResults.reserve(kept.size());
        for (auto& t : kept) {
            inOutResults.push_back(std::move(t.res));
        }
        return groupCount;
    }

    return 0u;
}

/// 跨多卷全局重复文件查询端到端执行器（供 `runNameSearch` / 兼容通道复用）：
/// 先跨全部活跃卷收集完整候选并两遍哈希判重与直觉分组排序，再按需物化前 `maxCount`
///（非管理员预留余量用于 ACL 过滤并二次确认重复组计数 >= 2，防跨用户存在性侧信道）。
template <typename PathAllowedFn, typename NormalizePathKeyFn>
inline std::vector<SearchResult> runCrossVolumeDuplicateSearch(
    const std::vector<std::shared_ptr<MftParser>>& activeParsers,
    const std::wstring& queryStr,
    const SearchExpression& activeExpr,
    const SearchExcludeOptions& excludeOpts,
    const SearchParseOptions& parseOpts,
    const MftParser::CancellationCheck& isCancelled,
    size_t maxCount,
    bool isAdmin,
    PathAllowedFn&& isPathAllowed,
    NormalizePathKeyFn&& normalizePathKey) {
    std::vector<ViewportSlotHit> allHits;
    std::vector<std::pair<size_t, size_t>> volumeSpans;
    volumeSpans.reserve(activeParsers.size());
    for (size_t vi = 0; vi < activeParsers.size(); ++vi) {
        if (isCancelled && isCancelled()) return {};
        const size_t before = allHits.size();
        activeParsers[vi]->CollectViewportSlots(
            static_cast<uint16_t>(vi),
            queryStr,
            excludeOpts,
            isCancelled,
            parseOpts,
            allHits,
            &activeExpr);
        volumeSpans.emplace_back(before, allHits.size());
    }
    if ((isCancelled && isCancelled()) || allHits.empty()) return {};

    (void)filterDuplicateViewportHits(
        activeParsers, activeExpr.duplicateMode(), allHits, volumeSpans, isCancelled);
    if ((isCancelled && isCancelled()) || allHits.empty()) return {};

    std::vector<ViewportSortKeyEntry> sortedKeys;
    if (!sortDuplicateViewportHits(
            activeParsers, activeExpr.duplicateMode(), allHits, sortedKeys, isCancelled)) {
        return {};
    }
    allHits.clear();
    allHits.shrink_to_fit();

    const size_t matBudget = isAdmin
        ? (std::min)(sortedKeys.size(), maxCount)
        : (std::min)(sortedKeys.size(), (std::max)(maxCount * 4u, static_cast<size_t>(512)));

    std::vector<std::vector<uint32_t>> volSlotIds(activeParsers.size());
    std::vector<std::vector<size_t>> volPositions(activeParsers.size());
    for (size_t i = 0; i < matBudget; ++i) {
        const uint16_t vi = sortedKeys[i].volumeIdx;
        if (vi < activeParsers.size() && activeParsers[vi]) {
            volSlotIds[vi].push_back(sortedKeys[i].slotIdx);
            volPositions[vi].push_back(i);
        }
    }
    std::vector<SearchResult> materialized(matBudget);
    std::vector<uint8_t> populated(matBudget, 0);
    for (size_t vi = 0; vi < activeParsers.size(); ++vi) {
        if (isCancelled && isCancelled()) return {};
        if (volSlotIds[vi].empty()) continue;
        auto rows = activeParsers[vi]->MaterializeViewportSlice(
            volSlotIds[vi], /*hydrateMissingMetadata=*/false);
        const size_t cnt = (std::min)(rows.size(), volPositions[vi].size());
        for (size_t k = 0; k < cnt; ++k) {
            if (!rows[k].fullPath.empty()) {
                materialized[volPositions[vi][k]] = std::move(rows[k]);
                populated[volPositions[vi][k]] = 1u;
            }
        }
    }

    std::vector<SearchResult> results;
    results.reserve(matBudget);
    std::unordered_set<std::wstring> seenFullPaths;
    for (size_t i = 0; i < matBudget; ++i) {
        if (!populated[i]) continue;
        auto& cand = materialized[i];
        if (!isPathAllowed(cand.fullPath)) {
            continue;
        }
        if (!seenFullPaths.insert(normalizePathKey(cand.fullPath)).second) {
            continue;
        }
        results.push_back(std::move(cand));
    }
    if (!isAdmin) {
        (void)filterAndSortDuplicateSearchResults(results, activeExpr.duplicateMode());
    }
    if (results.size() > maxCount) {
        results.resize(maxCount);
    }
    return results;
}

}  // namespace tools3000::service

#endif  // TOOLS3000_SERVICE_DUPLICATEFILEENGINE_H
