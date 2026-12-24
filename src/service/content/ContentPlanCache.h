#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ContentPlanCache — 渐进全文内容搜索候选计划与混合分页锚点缓存（SSOT）
//
// 核心不变量：
//   1. 日常后台增量 USN flush (`RoutineUsnFlush`) 绝不误杀进行中的渐进 `planId`；
//   2. 仅结构性变更（卷重建/卸载/排除配置变更/显式 sync/手动修剪/停机）清理候选计划，
//      同时保留 `ProgressivePlanAnchorState` 使续扫重锚零跳漏、零重复；
//   3. 记录已扫路径时自动排除仍在 `DeferredHeavyIndexQueue` 中待扫的重型下标。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SERVICE_CONTENT_CONTENTPLANCACHE_H
#define TOOLS3000_SERVICE_CONTENT_CONTENTPLANCACHE_H

#include "ContentSearchPolicy.h"
#include "../MftParser.h"
#include "../PipeClientAuth.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::service::content {

struct AdaptiveContentIoState {
    std::atomic<uint32_t> targetWorkers{0};
    std::atomic<bool> useBackgroundIo{false};
};

struct CachedContentCandidatePlan {
    uint64_t planId = 0;
    std::string signature;
    std::shared_ptr<const std::vector<ContentCandidate>> candidates;
    size_t baseCursorOffset = 0;
    std::chrono::steady_clock::time_point createdAt{};
    std::shared_ptr<AdaptiveContentIoState> ioState;
    std::shared_ptr<std::atomic<size_t>> nextScanCursor;
    std::shared_ptr<DeferredHeavyIndexQueue> deferredHeavy;
};

struct ProgressivePlanAnchorState {
    uint64_t planId = 0;
    std::string signature;
    std::unordered_set<std::wstring> scannedNormPaths;
    std::chrono::steady_clock::time_point updatedAt{};
};

struct CachedBothNameRemainder {
    uint64_t planId = 0;
    std::string signature;
    std::vector<SearchResult> remainingNames;
    size_t nextOffset = 0;
    std::chrono::steady_clock::time_point updatedAt{};
};

inline constexpr size_t kMaxCachedContentPlans = 4u;
inline constexpr size_t kMaxPlanAnchorStates = 4u;
inline constexpr auto kContentPlanCacheTtl = std::chrono::seconds(90);
inline constexpr size_t kMaxAnchorTrackedPaths = 100000u;

[[nodiscard]] inline std::wstring normalizeContentCandidatePathKey(std::wstring_view path) {
    std::wstring norm;
    norm.reserve(path.size());
    for (wchar_t ch : path) {
        norm.push_back(tools3000::service::pipe_auth::foldAsciiOrWideLower(ch));
    }
    return norm;
}

class ContentPlanCacheStore {
public:
    explicit ContentPlanCacheStore(std::chrono::seconds ttl = kContentPlanCacheTtl) noexcept
        : m_ttl(ttl) {}

    bool invalidate(ContentPlanInvalidationReason reason) {
        if (!shouldInvalidateContentPlanCache(reason)) {
            return false;
        }
        std::lock_guard<std::mutex> lock(m_mutex);
        // Clear cached candidate vectors on structural index/config changes while retaining
        // `m_anchors` so in-flight progressive queries re-anchor cleanly (`MED-16`).
        m_plans.clear();
        return true;
    }

    void clearAllForTrim() {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_plans.clear();
        m_plans.shrink_to_fit();
        m_anchors.clear();
        m_anchors.shrink_to_fit();
        m_bothRemainders.clear();
        m_bothRemainders.shrink_to_fit();
    }

    [[nodiscard]] std::optional<CachedContentCandidatePlan> lookupPlan(
        uint64_t planId,
        std::string_view signature) {
        if (planId == 0) return std::nullopt;
        const auto now = std::chrono::steady_clock::now();
        std::lock_guard<std::mutex> lock(m_mutex);
        for (auto it = m_plans.begin(); it != m_plans.end(); ++it) {
            if (it->planId == planId && it->signature == signature) {
                if (now - it->createdAt > m_ttl) {
                    m_plans.erase(it);
                    return std::nullopt;
                }
                auto hit = *it;
                hit.createdAt = now;
                m_plans.erase(it);
                m_plans.push_back(hit);
                return hit;
            }
        }
        return std::nullopt;
    }

    [[nodiscard]] std::unordered_set<std::wstring> lookupAnchorScannedPaths(
        uint64_t requestedPlanId,
        std::string_view signature) {
        const auto now = std::chrono::steady_clock::now();
        std::lock_guard<std::mutex> lock(m_mutex);
        for (const auto& state : m_anchors) {
            if ((now - state.updatedAt) <= m_ttl &&
                state.planId == requestedPlanId &&
                state.signature == signature) {
                return state.scannedNormPaths;
            }
        }
        return {};
    }

    uint64_t storePlan(
        std::string signature,
        std::shared_ptr<const std::vector<ContentCandidate>> candidates,
        size_t baseCursorOffset = 0,
        std::unordered_set<std::wstring> inheritedScannedPaths = {}) {
        const uint64_t id = m_nextPlanId.fetch_add(1, std::memory_order_relaxed);
        const auto now = std::chrono::steady_clock::now();
        std::lock_guard<std::mutex> lock(m_mutex);
        m_plans.erase(
            std::remove_if(
                m_plans.begin(),
                m_plans.end(),
                [&](const CachedContentCandidatePlan& entry) {
                    return (now - entry.createdAt) > m_ttl ||
                           entry.signature == signature;
                }),
            m_plans.end());
        while (m_plans.size() >= kMaxCachedContentPlans) {
            m_plans.erase(m_plans.begin());
        }
        m_plans.push_back(CachedContentCandidatePlan{
            id,
            signature,
            std::move(candidates),
            baseCursorOffset,
            now,
            std::make_shared<AdaptiveContentIoState>(),
            std::make_shared<std::atomic<size_t>>(0u),
            std::make_shared<DeferredHeavyIndexQueue>()
        });

        m_anchors.erase(
            std::remove_if(
                m_anchors.begin(),
                m_anchors.end(),
                [&](const ProgressivePlanAnchorState& s) {
                    return (now - s.updatedAt) > m_ttl;
                }),
            m_anchors.end());
        while (m_anchors.size() >= kMaxPlanAnchorStates) {
            m_anchors.erase(m_anchors.begin());
        }
        m_anchors.push_back(ProgressivePlanAnchorState{
            id,
            std::move(signature),
            std::move(inheritedScannedPaths),
            now
        });
        return id;
    }

    void recordScannedRange(
        uint64_t planId,
        const std::vector<ContentCandidate>& candidates,
        size_t localStart,
        size_t localEnd,
        const std::unordered_set<size_t>* deferredExcluded = nullptr,
        const std::vector<size_t>* extraCompletedIndices = nullptr) {
        if (planId == 0) return;
        const size_t clampedEnd = (std::min)(localEnd, candidates.size());
        const bool hasRange = (localStart < clampedEnd);
        const bool hasExtra = (extraCompletedIndices && !extraCompletedIndices->empty());
        if (!hasRange && !hasExtra) return;
        const auto now = std::chrono::steady_clock::now();
        std::lock_guard<std::mutex> lock(m_mutex);
        for (auto& state : m_anchors) {
            if (state.planId == planId) {
                if (hasRange) {
                    for (size_t idx = localStart; idx < clampedEnd; ++idx) {
                        if (deferredExcluded && deferredExcluded->find(idx) != deferredExcluded->end()) {
                            continue;
                        }
                        if (state.scannedNormPaths.size() < kMaxAnchorTrackedPaths) {
                            state.scannedNormPaths.insert(
                                normalizeContentCandidatePathKey(candidates[idx].fullPath));
                        }
                    }
                }
                if (hasExtra) {
                    for (size_t idx : *extraCompletedIndices) {
                        if (idx < candidates.size() && state.scannedNormPaths.size() < kMaxAnchorTrackedPaths) {
                            state.scannedNormPaths.insert(
                                normalizeContentCandidatePathKey(candidates[idx].fullPath));
                        }
                    }
                }
                state.updatedAt = now;
                break;
            }
        }
    }

    void storeBothRemainder(
        uint64_t planId,
        std::string signature,
        std::vector<SearchResult> remainingNames,
        size_t nextOffset) {
        if (planId == 0 || nextOffset >= remainingNames.size()) return;
        const auto now = std::chrono::steady_clock::now();
        std::lock_guard<std::mutex> lock(m_mutex);
        m_bothRemainders.erase(
            std::remove_if(
                m_bothRemainders.begin(),
                m_bothRemainders.end(),
                [&](const CachedBothNameRemainder& item) {
                    return (now - item.updatedAt) > m_ttl ||
                           item.planId == planId ||
                           item.signature == signature;
                }),
            m_bothRemainders.end());
        while (m_bothRemainders.size() >= kMaxCachedContentPlans) {
            m_bothRemainders.erase(m_bothRemainders.begin());
        }
        m_bothRemainders.push_back(CachedBothNameRemainder{
            planId,
            std::move(signature),
            std::move(remainingNames),
            nextOffset,
            now
        });
    }

    void rebindBothRemainderPlanId(uint64_t oldPlanId, uint64_t newPlanId, std::string_view signature) {
        if (oldPlanId == 0 || newPlanId == 0 || oldPlanId == newPlanId) return;
        std::lock_guard<std::mutex> lock(m_mutex);
        for (auto& entry : m_bothRemainders) {
            if (entry.planId == oldPlanId && entry.signature == signature) {
                entry.planId = newPlanId;
                entry.updatedAt = std::chrono::steady_clock::now();
                break;
            }
        }
    }

    [[nodiscard]] std::vector<SearchResult> consumeBothRemainder(
        uint64_t planId,
        std::string_view signature,
        size_t maxCount,
        bool& outHasMoreNames) {
        outHasMoreNames = false;
        std::vector<SearchResult> slice;
        if (planId == 0) return slice;
        const auto now = std::chrono::steady_clock::now();
        std::lock_guard<std::mutex> lock(m_mutex);
        for (auto it = m_bothRemainders.begin(); it != m_bothRemainders.end(); ++it) {
            if ((it->planId == planId || it->signature == signature) && it->signature == signature) {
                if ((now - it->updatedAt) > m_ttl || it->nextOffset >= it->remainingNames.size()) {
                    m_bothRemainders.erase(it);
                    return slice;
                }
                const size_t avail = it->remainingNames.size() - it->nextOffset;
                const size_t take = (std::min)(maxCount, avail);
                slice.reserve(take);
                for (size_t i = 0; i < take; ++i) {
                    slice.push_back(it->remainingNames[it->nextOffset + i]);
                }
                it->nextOffset += take;
                it->updatedAt = now;
                if (it->nextOffset < it->remainingNames.size()) {
                    outHasMoreNames = true;
                } else {
                    m_bothRemainders.erase(it);
                }
                return slice;
            }
        }
        return slice;
    }

    [[nodiscard]] size_t cachedPlanCount() const {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_plans.size();
    }

private:
    std::chrono::seconds m_ttl = kContentPlanCacheTtl;
    mutable std::mutex m_mutex;
    std::vector<CachedContentCandidatePlan> m_plans;
    std::vector<ProgressivePlanAnchorState> m_anchors;
    std::vector<CachedBothNameRemainder> m_bothRemainders;
    std::atomic<uint64_t> m_nextPlanId{1};
};

}  // namespace tools3000::service::content

#endif  // TOOLS3000_SERVICE_CONTENT_CONTENTPLANCACHE_H
