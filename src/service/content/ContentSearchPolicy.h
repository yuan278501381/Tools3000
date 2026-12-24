#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ContentSearchPolicy — 全文内容搜索领域策略单一事实源（零 Win32 运行时副作用）
//
// 职责：
//   1. 三层快慢分级调度与显式重格式豁免（FastText / StructuredDoc / HeavyComOrPdf）；
//   2. Bulkhead 舱壁并发闸门（同一分片严控重型提取并发度，防止全部 worker 陷入 COM IFilter 长尾）；
//   3. 跨渐进切片重型延后队列（确保 Bulkhead 非阻塞让行下 100% 零漏扫）；
//   4. 毒丸慢文件有界 LRU 负缓存熔断器（path + size + mtime + TTL 自动失效）；
//   5. 渐进计划缓存失效契约（保护进行中的 planId 免遭日常增量 USN flush 误杀）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SERVICE_CONTENT_CONTENTSEARCHPOLICY_H
#define TOOLS3000_SERVICE_CONTENT_CONTENTSEARCHPOLICY_H

#include "IContentExtractor.h"
#include "../SearchExpression.h"
#include "../ServiceMemoryPolicy.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstddef>
#include <cstdint>
#include <cwctype>
#include <deque>
#include <list>
#include <mutex>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace tools3000::service::content {

// ── 常量契约（零硬编码）───────────────────────────────────────────────────────
inline constexpr uint64_t kLargeStructuredDocBytes = 4ULL * 1024ULL * 1024ULL;
inline constexpr size_t kDefaultFastLaneStrictLeadCount = 4096u;
inline constexpr size_t kDefaultStructuredHeavyStride = 32u;
inline constexpr size_t kDefaultComHeavyDeferHorizon = 16384u;
inline constexpr size_t kDefaultComHeavyStride = 64u;
inline constexpr size_t kMaxDeferredHeavyQueuePerSlice = 32u;

inline constexpr int64_t kSlowFileTripThresholdMs = 1000;
inline constexpr uint64_t kSlowFileNegativeCacheTtlMs = 10ULL * 60ULL * 1000ULL;
inline constexpr size_t kSlowFileNegativeCacheMaxEntries = 2048u;

// ── 1. 三层快慢分级与显式重格式豁免 ───────────────────────────────────────────
enum class ContentCandidateLane : uint8_t {
    FastText = 0,       // 纯文本/代码/SQL/Markdown/JSON/YAML/配置/脚本（微秒~毫秒级，零 COM）
    StructuredDoc = 1,  // 轻量现代纯内存流式 XML 文档（<= 4 MiB .docx/.xlsx/.pptx/.odt/.epub 等，高频可取消）
    HeavyComOrPdf = 2,  // 高风险 COM IFilter (.doc/.xls/.ppt/.wps/.rtf 等)、.pdf、超大型重文档、设计稿
};

[[nodiscard]] inline std::wstring_view extractExtensionView(std::wstring_view pathOrName) noexcept {
    const size_t sep = pathOrName.find_last_of(L"\\/");
    const std::wstring_view leaf = (sep == std::wstring_view::npos) ? pathOrName : pathOrName.substr(sep + 1);
    const size_t dot = leaf.rfind(L'.');
    if (dot == std::wstring_view::npos || dot + 1 >= leaf.size()) {
        return {};
    }
    return leaf.substr(dot + 1);
}

[[nodiscard]] inline std::string extractSanitizedExtensionUtf8(std::wstring_view pathOrName) {
    const std::wstring_view ext = extractExtensionView(pathOrName);
    if (ext.empty()) return "none";
    std::string out;
    out.reserve((std::min<size_t>)(ext.size(), 16u));
    for (size_t i = 0; i < ext.size() && out.size() < 16u; ++i) {
        const wchar_t ch = ext[i];
        if (ch >= L'A' && ch <= L'Z') {
            out.push_back(static_cast<char>(ch - L'A' + L'a'));
        } else if ((ch >= L'a' && ch <= L'z') || (ch >= L'0' && ch <= L'9') || ch == L'_' || ch == L'-') {
            out.push_back(static_cast<char>(ch));
        } else {
            out.push_back('?');
        }
    }
    return out.empty() ? std::string("none") : out;
}

/// 判定是否为高风险 COM IFilter / 旧版二进制 OLE2 / 易长尾阻塞格式
[[nodiscard]] inline bool isHighRiskComIFilterExtension(std::wstring_view rawExt) noexcept {
    while (!rawExt.empty() && rawExt.front() == L'.') {
        rawExt.remove_prefix(1);
    }
    if (rawExt.empty() || rawExt.size() > 8) return false;
    wchar_t buf[8];
    for (size_t i = 0; i < rawExt.size(); ++i) {
        wchar_t ch = rawExt[i];
        if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
        buf[i] = ch;
    }
    const std::wstring_view ext(buf, rawExt.size());
    return ext == L"doc" || ext == L"dot" ||
           ext == L"xls" || ext == L"xlt" || ext == L"xlsb" ||
           ext == L"ppt" || ext == L"pot" ||
           ext == L"wps" || ext == L"wpt" ||
           ext == L"et"  || ext == L"ett" ||
           ext == L"dps" || ext == L"dpt" ||
           ext == L"rtf" || ext == L"msg" ||
           ext == L"chm" || ext == L"one";
}

/// 判定是否为纯内存 ZipXml 可流式高频取消的现代文档扩展名
[[nodiscard]] inline bool isPureMemoryZipXmlExtension(std::wstring_view rawExt) noexcept {
    while (!rawExt.empty() && rawExt.front() == L'.') {
        rawExt.remove_prefix(1);
    }
    if (rawExt.empty() || rawExt.size() > 8) return false;
    wchar_t buf[8];
    for (size_t i = 0; i < rawExt.size(); ++i) {
        wchar_t ch = rawExt[i];
        if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
        buf[i] = ch;
    }
    const std::wstring_view ext(buf, rawExt.size());
    return ext == L"docx" || ext == L"docm" || ext == L"dotx" ||
           ext == L"xlsx" || ext == L"xlsm" || ext == L"xltx" ||
           ext == L"pptx" || ext == L"pptm" || ext == L"potx" ||
           ext == L"odt"  || ext == L"ods"  || ext == L"odp"  ||
           ext == L"epub" || ext == L"xmind";
}

/// 三层快慢分级判定（单一事实源）
[[nodiscard]] inline ContentCandidateLane classifyContentCandidateLane(
    std::wstring_view fileNameOrPath,
    uint64_t fileSize,
    bool isHeavyFormat) noexcept {
    if (!isHeavyFormat) {
        return ContentCandidateLane::FastText;
    }
    const std::wstring_view ext = extractExtensionView(fileNameOrPath);
    if (!ext.empty() &&
        !isHighRiskComIFilterExtension(ext) &&
        isPureMemoryZipXmlExtension(ext) &&
        fileSize <= kLargeStructuredDocBytes) {
        return ContentCandidateLane::StructuredDoc;
    }
    return ContentCandidateLane::HeavyComOrPdf;
}

/// 判定用户查询是否显式只针对重型文档扩展名（如 `ext:pdf`、`ext:doc;docx`、`*.pdf`、`report.doc`）：
/// - 若是，则豁免快慢车道后置，完全遵循用户显式意图按优先级直出；
/// - 若是通用全文查询或混合宏（如 `doc:` 宏本身包含 txt/md/csv 等大量轻文本），仍保持快车道领跑不被慢文件阻塞。
[[nodiscard]] inline bool queryExplicitlyTargetsHeavyFormat(const SearchExpression& fileFilterExpr) noexcept {
    if (fileFilterExpr.isEmpty()) {
        return false;
    }
    for (const auto& group : fileFilterExpr.getOrGroups()) {
        for (const auto& clause : group.clauses) {
            if (clause.isNegated) continue;
            if (clause.filterType == SearchFilterType::Extension) {
                if (clause.extList.empty()) continue;
                bool allHeavy = true;
                for (const auto& ext : clause.extList) {
                    if (!isHeavyContentExtension(ext)) {
                        allHeavy = false;
                        break;
                    }
                }
                if (allHeavy) {
                    return true;
                }
            } else if (clause.filterType == SearchFilterType::None ||
                       clause.filterType == SearchFilterType::EndsWith ||
                       clause.filterType == SearchFilterType::Exact) {
                const std::wstring_view pat = clause.pattern;
                const size_t dot = pat.rfind(L'.');
                if (dot != std::wstring_view::npos && dot + 1 < pat.size()) {
                    const std::wstring_view tail = pat.substr(dot + 1);
                    if (tail.find(L'*') == std::wstring_view::npos &&
                        tail.find(L'?') == std::wstring_view::npos &&
                        isHeavyContentExtension(tail)) {
                        return true;
                    }
                }
            }
        }
    }
    return false;
}

struct ContentLaneScheduleConfig {
    size_t fastLaneStrictLeadCount = kDefaultFastLaneStrictLeadCount;
    size_t structuredHeavyStride = kDefaultStructuredHeavyStride;
    size_t comHeavyDeferHorizon = kDefaultComHeavyDeferHorizon;
    size_t comHeavyStride = kDefaultComHeavyStride;
};

/// 三层快慢分级候选排布（SSD/全局调度 + 可选 HDD 介质聚簇内保快慢）：
/// - explicitHeavyTarget == true：严格按 (priorityScore DESC, lastWriteTime DESC) 排序；
/// - explicitHeavyTarget == false：
///   1) 前 `fastLaneStrictLeadCount` 个 100% 为纯净 `FastText`（冷启动首屏 0 重型阻塞）；
///   2) 之后继续以高步长 `structuredHeavyStride` 穿插 `StructuredDoc`（轻量可取消 OOXML）；
///   3) `HeavyComOrPdf`（旧版 .doc/.xls/.ppt/.wps/.pdf/大文档）推迟到 `comHeavyDeferHorizon`
///      （或全部 FastText 扫完）之后再以低步长 `comHeavyStride` 温和穿插并收尾；
/// - 若存在机械盘候选：SSD 候选整体前置；HDD 候选按物理盘 -> 车道分层（非显式重格式时）-> 目录簇优先 -> 路径顺序读，
///   既避免磁头随机寻道，又防止冷盘重型目录簇饿死同盘纯文本。
template <typename CandidateT>
inline void scheduleContentCandidatesWithLanes(
    std::vector<CandidateT>& candidates,
    bool explicitHeavyTarget,
    const ContentLaneScheduleConfig& cfg = {}) {
    if (candidates.size() <= 1u) {
        return;
    }

    auto comparePriority = [](const CandidateT& a, const CandidateT& b) noexcept {
        if (a.priorityScore != b.priorityScore) return a.priorityScore > b.priorityScore;
        return a.lastWriteTime > b.lastWriteTime;
    };

    if (explicitHeavyTarget) {
        std::stable_sort(candidates.begin(), candidates.end(), comparePriority);
    } else {
        std::vector<CandidateT> fastLane;
        std::vector<CandidateT> structuredLane;
        std::vector<CandidateT> heavyComLane;
        fastLane.reserve(candidates.size());

        for (auto& cand : candidates) {
            const auto lane = classifyContentCandidateLane(cand.fileName, cand.fileSize, cand.isHeavyFormat);
            if (lane == ContentCandidateLane::FastText) {
                fastLane.push_back(std::move(cand));
            } else if (lane == ContentCandidateLane::StructuredDoc) {
                structuredLane.push_back(std::move(cand));
            } else {
                heavyComLane.push_back(std::move(cand));
            }
        }

        std::stable_sort(fastLane.begin(), fastLane.end(), comparePriority);
        std::stable_sort(structuredLane.begin(), structuredLane.end(), comparePriority);
        std::stable_sort(heavyComLane.begin(), heavyComLane.end(), comparePriority);

        candidates.clear();
        candidates.reserve(fastLane.size() + structuredLane.size() + heavyComLane.size());

        const size_t leadCount = (std::min)(cfg.fastLaneStrictLeadCount, fastLane.size());
        size_t fi = 0;
        size_t si = 0;
        size_t hi = 0;

        // 阶段 1：纯净快车道领跑段（零重型文档、零 PDF、零 COM IFilter）
        while (fi < leadCount) {
            candidates.push_back(std::move(fastLane[fi++]));
        }

        const size_t structStride = (std::max<size_t>)(1u, cfg.structuredHeavyStride);
        const size_t comStride = (std::max<size_t>)(1u, cfg.comHeavyStride);
        size_t fastEmittedSinceStruct = 0;
        size_t fastEmittedSinceCom = 0;

        // 阶段 2：剩余快车道主导推进，按步长温和穿插现代轻量文档，并在越过 comHeavyDeferHorizon 后低密度穿插高风险重文档
        while (fi < fastLane.size()) {
            candidates.push_back(std::move(fastLane[fi++]));
            ++fastEmittedSinceStruct;
            ++fastEmittedSinceCom;

            if (si < structuredLane.size() && fastEmittedSinceStruct >= structStride) {
                candidates.push_back(std::move(structuredLane[si++]));
                fastEmittedSinceStruct = 0;
            }
            if (hi < heavyComLane.size() &&
                candidates.size() >= cfg.comHeavyDeferHorizon &&
                fastEmittedSinceCom >= comStride) {
                candidates.push_back(std::move(heavyComLane[hi++]));
                fastEmittedSinceCom = 0;
            }
        }

        // 阶段 3：快车道耗尽后，优先排空轻量结构化文档，再推进剩余高风险 COM IFilter / PDF 文档
        while (si < structuredLane.size()) {
            candidates.push_back(std::move(structuredLane[si++]));
        }
        while (hi < heavyComLane.size()) {
            candidates.push_back(std::move(heavyComLane[hi++]));
        }
    }

    // 介质分流重排（纯 SSD 机器 O(N) 探测后 0 拷贝 0 排序直接返回）：
    // SSD 候选整体前置；HDD 候选按物理盘 -> 车道分组（非显式重格式时保快慢）-> 目录簇高优 -> 目录 -> 路径顺序读。
    const bool anyRotationalCandidate = std::any_of(
        candidates.begin(), candidates.end(),
        [](const CandidateT& c) noexcept { return c.isRotationalDisk; });
    if (!anyRotationalCandidate) {
        return;
    }

    std::vector<CandidateT> ssdPart;
    std::vector<CandidateT> hddPart;
    ssdPart.reserve(candidates.size());
    for (auto& c : candidates) {
        if (c.isRotationalDisk) {
            hddPart.push_back(std::move(c));
        } else {
            ssdPart.push_back(std::move(c));
        }
    }

    auto parentDirOf = [](const std::wstring& p) noexcept -> std::wstring_view {
        const size_t pos = p.find_last_of(L'\\');
        return pos == std::wstring::npos ? std::wstring_view(p) : std::wstring_view(p).substr(0, pos);
    };
    auto diskKeyOf = [](const CandidateT& c) noexcept -> uint64_t {
        return tools3000::service::rotationalDiskBucketKey(
            tools3000::service::ContentSliceCandidateMeta{
                c.isRotationalDisk, c.physicalDiskNumber, c.hasPhysicalDiskNumber});
    };

    std::unordered_map<std::wstring_view, double> clusterBest;
    clusterBest.reserve(hddPart.size() / 4 + 16);
    for (const auto& c : hddPart) {
        auto [it, inserted] = clusterBest.try_emplace(parentDirOf(c.fullPath), c.priorityScore);
        if (!inserted && c.priorityScore > it->second) it->second = c.priorityScore;
    }

    struct HddSortKey {
        uint64_t disk = 0;
        uint8_t laneGroup = 0;
        double clusterBest = 0.0;
        std::wstring_view dir;
        size_t idx = 0;
    };
    std::vector<HddSortKey> keys;
    keys.reserve(hddPart.size());
    for (size_t i = 0; i < hddPart.size(); ++i) {
        const auto& c = hddPart[i];
        const auto dir = parentDirOf(c.fullPath);
        const uint8_t laneGroup = explicitHeavyTarget
            ? uint8_t{0}
            : static_cast<uint8_t>(classifyContentCandidateLane(c.fileName, c.fileSize, c.isHeavyFormat));
        keys.push_back(HddSortKey{diskKeyOf(c), laneGroup, clusterBest[dir], dir, i});
    }
    std::stable_sort(keys.begin(), keys.end(),
        [&hddPart](const HddSortKey& a, const HddSortKey& b) {
            if (a.disk != b.disk) return a.disk < b.disk;
            if (a.laneGroup != b.laneGroup) return a.laneGroup < b.laneGroup;
            if (a.dir != b.dir) {
                if (a.clusterBest != b.clusterBest) return a.clusterBest > b.clusterBest;
                return a.dir < b.dir;
            }
            return hddPart[a.idx].fullPath < hddPart[b.idx].fullPath;
        });

    candidates.clear();
    candidates.reserve(ssdPart.size() + hddPart.size());
    for (auto& c : ssdPart) candidates.push_back(std::move(c));
    for (const auto& k : keys) candidates.push_back(std::move(hddPart[k.idx]));
}

// ── 2. Bulkhead 舱壁并发闸门 + 跨切片零漏扫延后队列 ────────────────────────────

/// 计算同一分片内允许同时进入重型格式提取的最大 worker 上限（严格限制在 1~2 路）：
/// 确保绝大多数工作线程永远畅通停留在快车道，彻底杜绝全部线程同时陷入 COM IFilter 长尾。
[[nodiscard]] constexpr size_t computeHeavyBulkheadLimit(size_t totalWorkers) noexcept {
    if (totalWorkers <= 3u) {
        return 1u;
    }
    return 2u;
}

class HeavyFormatBulkhead {
public:
    class ScopedPermit {
    public:
        ScopedPermit() noexcept = default;
        ScopedPermit(HeavyFormatBulkhead* owner, bool acquired) noexcept
            : m_owner(owner), m_acquired(acquired) {}
        ~ScopedPermit() noexcept { release(); }

        ScopedPermit(const ScopedPermit&) = delete;
        ScopedPermit& operator=(const ScopedPermit&) = delete;
        ScopedPermit(ScopedPermit&& other) noexcept
            : m_owner(other.m_owner), m_acquired(other.m_acquired) {
            other.m_owner = nullptr;
            other.m_acquired = false;
        }
        ScopedPermit& operator=(ScopedPermit&& other) noexcept {
            if (this != &other) {
                release();
                m_owner = other.m_owner;
                m_acquired = other.m_acquired;
                other.m_owner = nullptr;
                other.m_acquired = false;
            }
            return *this;
        }

        [[nodiscard]] bool acquired() const noexcept { return m_acquired; }

        void release() noexcept {
            if (m_owner && m_acquired) {
                m_owner->releaseOne();
                m_acquired = false;
            }
        }

    private:
        HeavyFormatBulkhead* m_owner = nullptr;
        bool m_acquired = false;
    };

    explicit HeavyFormatBulkhead(size_t maxConcurrent) noexcept
        : m_maxConcurrent(maxConcurrent > 0u ? maxConcurrent : 1u) {}

    [[nodiscard]] ScopedPermit tryAcquire() noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_active >= m_maxConcurrent) {
            return ScopedPermit{};
        }
        ++m_active;
        if (m_active > m_peakActive) {
            m_peakActive = m_active;
        }
        return ScopedPermit(this, true);
    }

    template <typename StopPred>
    [[nodiscard]] ScopedPermit acquireOrStop(
        StopPred&& shouldStop,
        std::chrono::milliseconds pollInterval = std::chrono::milliseconds(25)) {
        std::unique_lock<std::mutex> lock(m_mutex);
        while (m_active >= m_maxConcurrent) {
            if (shouldStop()) {
                return ScopedPermit{};
            }
            m_cv.wait_for(lock, pollInterval, [&]() {
                return m_active < m_maxConcurrent || shouldStop();
            });
        }
        if (shouldStop()) {
            return ScopedPermit{};
        }
        ++m_active;
        if (m_active > m_peakActive) {
            m_peakActive = m_active;
        }
        return ScopedPermit(this, true);
    }

    void notifyAll() noexcept {
        {
            std::lock_guard<std::mutex> lock(m_mutex);
        }
        m_cv.notify_all();
    }

    [[nodiscard]] size_t maxConcurrent() const noexcept { return m_maxConcurrent; }

    [[nodiscard]] size_t activeCount() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_active;
    }

    [[nodiscard]] size_t peakActiveCount() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_peakActive;
    }

private:
    void releaseOne() noexcept {
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (m_active > 0u) {
                --m_active;
            }
        }
        m_cv.notify_one();
    }

    mutable std::mutex m_mutex;
    std::condition_variable m_cv;
    size_t m_maxConcurrent = 1u;
    size_t m_active = 0u;
    size_t m_peakActive = 0u;
};

/// 线程安全跨切片重型延后队列：
/// 当 Bulkhead 舱壁满载时，其余 worker 将重型候选下标无阻塞压入该队列并继续横扫快车道；
/// 下一次渐进续扫或同次全扫收尾阶段按序消费，保证 100% 零漏扫、零重复。
class DeferredHeavyIndexQueue {
public:
    void push(size_t idx) {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_queue.push_back(idx);
        m_approxSize.store(m_queue.size(), std::memory_order_release);
    }

    bool tryPop(size_t& outIdx) {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_queue.empty()) {
            return false;
        }
        outIdx = m_queue.front();
        m_queue.pop_front();
        m_approxSize.store(m_queue.size(), std::memory_order_release);
        return true;
    }

    [[nodiscard]] size_t approxSize() const noexcept {
        return m_approxSize.load(std::memory_order_acquire);
    }

    [[nodiscard]] bool empty() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_queue.empty();
    }

    [[nodiscard]] std::unordered_set<size_t> snapshotPendingSet() const {
        std::lock_guard<std::mutex> lock(m_mutex);
        return std::unordered_set<size_t>(m_queue.begin(), m_queue.end());
    }

private:
    mutable std::mutex m_mutex;
    std::deque<size_t> m_queue;
    std::atomic<size_t> m_approxSize{0u};
};

// ── 3. 毒丸慢文件有界 LRU 负缓存熔断器（Slow-File Circuit Breaker）─────────────

class SlowFileCircuitBreaker {
public:
    explicit SlowFileCircuitBreaker(
        size_t maxEntries = kSlowFileNegativeCacheMaxEntries,
        uint64_t ttlMs = kSlowFileNegativeCacheTtlMs) noexcept
        : m_maxEntries(maxEntries > 0u ? maxEntries : 1u)
        , m_ttlMs(ttlMs > 0ULL ? ttlMs : 1ULL) {}

    static SlowFileCircuitBreaker& instance() {
        static SlowFileCircuitBreaker breaker;
        return breaker;
    }

    /// 零磁盘 I/O 快筛：判断该路径当前是否存在于负缓存表中（99.9% 正常文件直接 O(1) miss）
    [[nodiscard]] bool hasCandidateEntry(std::wstring_view fullPath) const {
        if (m_approxCount.load(std::memory_order_acquire) == 0u) {
            return false;
        }
        const std::wstring key = normalizePathKey(fullPath);
        if (key.empty()) return false;
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_index.find(key) != m_index.end();
    }

    /// 校验 `(path, fileSize, lastWriteTime)` 是否命中熔断且仍在 TTL 内：
    /// - 命中且有效 -> 提升 LRU 并返回 `true`（0ms 跳过毒丸文件）；
    /// - 文件大小或修改时间已变，或超过 TTL -> 立即自动摘除并返回 `false`（恢复可搜）。
    [[nodiscard]] bool shouldSkip(
        std::wstring_view fullPath,
        uint64_t fileSize,
        uint64_t lastWriteTime,
        uint64_t nowMs) {
        if (m_approxCount.load(std::memory_order_acquire) == 0u) {
            return false;
        }
        const std::wstring key = normalizePathKey(fullPath);
        if (key.empty()) return false;

        std::lock_guard<std::mutex> lock(m_mutex);
        const auto it = m_index.find(key);
        if (it == m_index.end()) {
            return false;
        }
        const Entry& entry = *(it->second);
        const bool expired = (nowMs >= entry.expiresAtMs) || (nowMs < entry.recordedAtMs);
        const bool stampChanged = (entry.fileSize != fileSize) || (entry.lastWriteTime != lastWriteTime);
        if (expired || stampChanged) {
            m_lru.erase(it->second);
            m_index.erase(it);
            m_approxCount.store(m_index.size(), std::memory_order_release);
            return false;
        }
        m_lru.splice(m_lru.begin(), m_lru, it->second);
        return true;
    }

    /// 登记慢文件毒丸条目至有界 LRU 负缓存
    void recordSlowFile(
        std::wstring_view fullPath,
        uint64_t fileSize,
        uint64_t lastWriteTime,
        uint64_t elapsedMs,
        uint64_t nowMs) {
        const std::wstring key = normalizePathKey(fullPath);
        if (key.empty()) return;

        std::lock_guard<std::mutex> lock(m_mutex);
        const auto existing = m_index.find(key);
        if (existing != m_index.end()) {
            m_lru.erase(existing->second);
            m_index.erase(existing);
        }
        while (m_lru.size() >= m_maxEntries) {
            const Entry& victim = m_lru.back();
            m_index.erase(victim.key);
            m_lru.pop_back();
        }
        const uint64_t expiresAt = (UINT64_MAX - nowMs < m_ttlMs) ? UINT64_MAX : (nowMs + m_ttlMs);
        m_lru.push_front(Entry{
            .key = key,
            .fileSize = fileSize,
            .lastWriteTime = lastWriteTime,
            .recordedAtMs = nowMs,
            .expiresAtMs = expiresAt,
            .lastElapsedMs = elapsedMs,
        });
        m_index[key] = m_lru.begin();
        m_approxCount.store(m_index.size(), std::memory_order_release);
    }

    void clear() {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_lru.clear();
        m_index.clear();
        m_approxCount.store(0u, std::memory_order_release);
    }

    [[nodiscard]] size_t size() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_index.size();
    }

private:
    struct Entry {
        std::wstring key;
        uint64_t fileSize = 0;
        uint64_t lastWriteTime = 0;
        uint64_t recordedAtMs = 0;
        uint64_t expiresAtMs = 0;
        uint64_t lastElapsedMs = 0;
    };

    static std::wstring normalizePathKey(std::wstring_view path) {
        std::wstring norm;
        norm.reserve(path.size());
        for (wchar_t ch : path) {
            norm.push_back(ch == L'/' ? L'\\' : static_cast<wchar_t>(std::towlower(ch)));
        }
        return norm;
    }

    size_t m_maxEntries = kSlowFileNegativeCacheMaxEntries;
    uint64_t m_ttlMs = kSlowFileNegativeCacheTtlMs;
    mutable std::mutex m_mutex;
    std::list<Entry> m_lru;
    std::unordered_map<std::wstring, typename std::list<Entry>::iterator> m_index;
    std::atomic<size_t> m_approxCount{0u};
};

// ── 4. 渐进计划缓存失效契约（保护进行中 planId 免遭普通 USN flush 误杀）──────

enum class ContentPlanInvalidationReason : uint8_t {
    RoutineUsnFlush = 0,      // 日常后台增量 USN flush：保留进行中渐进计划缓存，由短 TTL 自然过期
    VolumeRebuild = 1,        // 卷全量重建
    VolumeMountOrUnload = 2,  // 卷动态挂载 / 卸载 / 移除
    ExcludeConfigChanged = 3, // 排除卷/目录配置变更
    ManualMemoryTrim = 4,     // 手动内存清理或空闲冷修剪
    ExplicitSyncCatchUp = 5,  // 用户/客户端显式 catchup/sync
    ServiceShutdown = 6,      // 服务停机清理
};

[[nodiscard]] constexpr bool shouldInvalidateContentPlanCache(
    ContentPlanInvalidationReason reason) noexcept {
    return reason != ContentPlanInvalidationReason::RoutineUsnFlush;
}

}  // namespace tools3000::service::content

#endif  // TOOLS3000_SERVICE_CONTENT_CONTENTSEARCHPOLICY_H
