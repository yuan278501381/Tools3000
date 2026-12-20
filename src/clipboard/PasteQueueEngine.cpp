// ─────────────────────────────────────────────────────────────────────────────
// PasteQueueEngine.cpp — 粘贴队列（顺序接力粘贴 / Paste Queue）状态机实现
// ─────────────────────────────────────────────────────────────────────────────

#include "clipboard/PasteQueueEngine.h"

#include "core/stats/StatsManager.h"

#include <algorithm>
#include <cctype>
#include <chrono>
#include <utility>

namespace tools3000::clipboard {

namespace {

bool isUtf8ContinuationByte(unsigned char b) noexcept {
    return (b & 0xC0u) == 0x80u;
}

std::string truncateUtf8Safely(std::string_view input, size_t maxBytes) {
    if (input.size() <= maxBytes) {
        return std::string(input);
    }
    if (maxBytes <= 3) {
        return std::string(input.substr(0, maxBytes));
    }
    size_t cut = maxBytes - 3;
    while (cut > 0 && isUtf8ContinuationByte(static_cast<unsigned char>(input[cut]))) {
        --cut;
    }
    std::string out(input.substr(0, cut));
    out.append("...");
    return out;
}

std::string trimWhitespaceUtf8(std::string_view sv) {
    size_t s = 0;
    while (s < sv.size() && (sv[s] == ' ' || sv[s] == '\t' || sv[s] == '\r' || sv[s] == '\n')) {
        ++s;
    }
    size_t e = sv.size();
    while (e > s && (sv[e - 1] == ' ' || sv[e - 1] == '\t' || sv[e - 1] == '\r' || sv[e - 1] == '\n')) {
        --e;
    }
    return std::string(sv.substr(s, e - s));
}

}  // namespace

std::string PasteQueueEngine::makeSingleLinePreview(std::string_view rawUtf8, size_t maxBytes) {
    std::string normalized;
    normalized.reserve((std::min)(rawUtf8.size(), maxBytes + 16));
    bool prevSpace = true;
    for (char ch : rawUtf8) {
        const bool isWs = (ch == '\r' || ch == '\n' || ch == '\t' || ch == ' ');
        if (isWs) {
            if (!prevSpace) {
                normalized.push_back(' ');
                prevSpace = true;
            }
        } else {
            normalized.push_back(ch);
            prevSpace = false;
        }
        if (normalized.size() > maxBytes + 8) {
            break;
        }
    }
    while (!normalized.empty() && normalized.back() == ' ') {
        normalized.pop_back();
    }
    return truncateUtf8Safely(normalized, maxBytes);
}

std::vector<std::string> PasteQueueEngine::splitNonEmptyLines(std::string_view rawTextUtf8, size_t maxLines) {
    std::vector<std::string> lines;
    if (rawTextUtf8.empty() || maxLines == 0) {
        return lines;
    }

    size_t start = 0;
    while (start <= rawTextUtf8.size() && lines.size() < maxLines) {
        const size_t nl = rawTextUtf8.find('\n', start);
        const std::string_view segment = (nl == std::string_view::npos)
            ? rawTextUtf8.substr(start)
            : rawTextUtf8.substr(start, nl - start);
        std::string cleaned = trimWhitespaceUtf8(segment);
        if (!cleaned.empty()) {
            lines.push_back(std::move(cleaned));
        }
        if (nl == std::string_view::npos) {
            break;
        }
        start = nl + 1;
    }
    return lines;
}

nlohmann::json PasteQueueEngine::snapshotToJson(const PasteQueueSnapshot& snap) {
    nlohmann::json arr = nlohmann::json::array();
    for (size_t i = 0; i < snap.items.size(); ++i) {
        const auto& it = snap.items[i];
        arr.push_back({
            {"queueItemId", it.queueItemId},
            {"historyId", it.historyId},
            {"kind", it.kind},
            {"preview", it.preview},
            {"colorHex", it.colorHex},
            {"imageWidth", it.imageWidth},
            {"imageHeight", it.imageHeight},
            {"isInlineText", it.isInlineText()},
            {"index", i},
            {"isCurrent", snap.hasPending() && i == snap.currentIndex},
            {"isDone", i < snap.currentIndex}
        });
    }

    nlohmann::json nextJson = nullptr;
    if (const auto* cur = snap.currentItem()) {
        nextJson = {
            {"queueItemId", cur->queueItemId},
            {"historyId", cur->historyId},
            {"kind", cur->kind},
            {"preview", cur->preview},
            {"colorHex", cur->colorHex},
            {"imageWidth", cur->imageWidth},
            {"imageHeight", cur->imageHeight},
            {"isInlineText", cur->isInlineText()}
        };
    }

    return {
        {"active", snap.active},
        {"recording", snap.recording},
        {"loopMode", snap.loopMode},
        {"autoFilling", snap.autoFilling},
        {"currentIndex", snap.currentIndex},
        {"consumedCount", snap.consumedCount},
        {"totalCount", snap.items.size()},
        {"remainingCount", snap.remainingCount()},
        {"hasPending", snap.hasPending()},
        {"nextItem", std::move(nextJson)},
        {"items", std::move(arr)}
    };
}

void PasteQueueEngine::setStateObserver(std::function<void(const PasteQueueSnapshot&)> observer) {
    std::lock_guard<std::mutex> lock(m_observerMutex);
    m_observer = std::move(observer);
}

void PasteQueueEngine::syncFastFlagsLocked() noexcept {
    const bool hasPending = !m_items.empty() && m_currentIndex < m_items.size();
    const bool active = m_recording || hasPending;
    m_activeFast.store(active, std::memory_order_release);
    m_recordingFast.store(m_recording, std::memory_order_release);
    m_hasPendingFast.store(hasPending, std::memory_order_release);
    m_autoFillingFast.store(m_autoFilling, std::memory_order_release);
}

PasteQueueSnapshot PasteQueueEngine::buildSnapshotLocked() const {
    PasteQueueSnapshot snap{};
    snap.recording = m_recording;
    snap.loopMode = m_loopMode;
    snap.autoFilling = m_autoFilling;
    snap.currentIndex = m_currentIndex;
    snap.consumedCount = m_consumedCount;
    snap.items = m_items;
    snap.active = snap.recording || snap.hasPending();
    return snap;
}

void PasteQueueEngine::notifyObserver(const PasteQueueSnapshot& snap) const {
    std::function<void(const PasteQueueSnapshot&)> obs;
    {
        std::lock_guard<std::mutex> lock(m_observerMutex);
        obs = m_observer;
    }
    if (obs) {
        obs(snap);
    }
}

PasteQueueSnapshot PasteQueueEngine::snapshot() const {
    std::lock_guard<std::mutex> lock(m_mutex);
    return buildSnapshotLocked();
}

nlohmann::json PasteQueueEngine::toJson() const {
    return snapshotToJson(snapshot());
}

size_t PasteQueueEngine::enqueueItems(std::vector<PasteQueueItem> items, bool append) {
    if (items.empty()) {
        return 0;
    }

    PasteQueueSnapshot snap{};
    size_t added = 0;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (!append) {
            m_items.clear();
            m_currentIndex = 0;
            m_consumedCount = 0;
            m_recording = false;
            m_autoFilling = false;
        }
        for (auto& item : items) {
            if (m_items.size() >= kMaxQueueItems) {
                break;
            }
            if (item.kind.empty()) {
                item.kind = "text";
            }
            if (item.preview.empty()) {
                item.preview = makeSingleLinePreview(item.inlineText);
            } else {
                item.preview = makeSingleLinePreview(item.preview);
            }
            item.queueItemId = m_nextItemId++;
            m_items.push_back(std::move(item));
            ++added;
        }
        if (m_currentIndex > m_items.size()) {
            m_currentIndex = m_items.size();
        }
        syncFastFlagsLocked();
        snap = buildSnapshotLocked();
    }

    if (added > 0) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_pq");
        notifyObserver(snap);
    }
    return added;
}

bool PasteQueueEngine::appendItem(PasteQueueItem item) {
    // 录制态下，若上游工具（如 Quicker 划词清洗）在短窗内二次写回被去重合并为同一 historyId，
    // 直接就地刷新队尾预览而非重复追加第二条排队项；手工非录制态添加仍允许自由重复入队。
    const uint64_t nowTick = static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now().time_since_epoch())
            .count());
    PasteQueueSnapshot updatedSnap{};
    bool updatedTailInPlace = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_recording &&
            item.historyId != 0 &&
            !m_items.empty() &&
            m_items.back().historyId == item.historyId &&
            m_lastRecordedHistoryId == item.historyId &&
            nowTick >= m_lastRecordedTickMs &&
            (nowTick - m_lastRecordedTickMs) <= kRapidRecordMergeWindowMs) {
            auto& tail = m_items.back();
            tail.kind = item.kind.empty() ? "text" : item.kind;
            tail.preview = item.preview.empty()
                ? makeSingleLinePreview(item.inlineText)
                : makeSingleLinePreview(item.preview);
            tail.colorHex = item.colorHex;
            tail.imageWidth = item.imageWidth;
            tail.imageHeight = item.imageHeight;
            m_lastRecordedTickMs = nowTick;
            updatedSnap = buildSnapshotLocked();
            updatedTailInPlace = true;
        }
    }
    if (updatedTailInPlace) {
        notifyObserver(updatedSnap);
        return true;
    }

    const uint64_t histId = item.historyId;
    std::vector<PasteQueueItem> batch;
    batch.push_back(std::move(item));
    const bool ok = enqueueItems(std::move(batch), true) > 0;
    if (ok && histId != 0) {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_recording) {
            m_lastRecordedHistoryId = histId;
            m_lastRecordedTickMs = nowTick;
        }
    }
    return ok;
}

size_t PasteQueueEngine::enqueueSplitLines(std::string_view rawTextUtf8, bool append) {
    const auto lines = splitNonEmptyLines(rawTextUtf8, kMaxQueueItems);
    if (lines.empty()) {
        return 0;
    }
    std::vector<PasteQueueItem> batch;
    batch.reserve(lines.size());
    for (const auto& line : lines) {
        PasteQueueItem item{};
        item.historyId = 0;
        item.kind = "text";
        item.preview = makeSingleLinePreview(line);
        item.inlineText = line;
        batch.push_back(std::move(item));
    }
    return enqueueItems(std::move(batch), append);
}

bool PasteQueueEngine::startRecording(bool clearExisting) {
    PasteQueueSnapshot snap{};
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (clearExisting) {
            m_items.clear();
            m_currentIndex = 0;
            m_consumedCount = 0;
            m_autoFilling = false;
        }
        m_recording = true;
        syncFastFlagsLocked();
        snap = buildSnapshotLocked();
    }
    tools3000::core::StatsManager::instance().recordFeatureUsage("use_pq");
    notifyObserver(snap);
    return true;
}

void PasteQueueEngine::stopRecording() {
    PasteQueueSnapshot snap{};
    bool changed = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_recording) {
            m_recording = false;
            changed = true;
            syncFastFlagsLocked();
            snap = buildSnapshotLocked();
        }
    }
    if (changed) {
        notifyObserver(snap);
    }
}

bool PasteQueueEngine::toggleRecording() {
    PasteQueueSnapshot snap{};
    bool nowRecording = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_recording) {
            m_recording = false;
            nowRecording = false;
        } else {
            // 若旧队列已经全部消耗完或为空，重新开启录制时干净起新队列
            if (m_items.empty() || m_currentIndex >= m_items.size()) {
                m_items.clear();
                m_currentIndex = 0;
                m_consumedCount = 0;
            }
            m_autoFilling = false;
            m_recording = true;
            nowRecording = true;
        }
        syncFastFlagsLocked();
        snap = buildSnapshotLocked();
    }
    if (nowRecording) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_pq");
    }
    notifyObserver(snap);
    return nowRecording;
}

std::optional<PasteQueueItem> PasteQueueEngine::consumeNext(bool* outCompletedQueue) {
    if (outCompletedQueue) {
        *outCompletedQueue = false;
    }

    std::optional<PasteQueueItem> popped;
    PasteQueueSnapshot snap{};
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_items.empty() || m_currentIndex >= m_items.size()) {
            return std::nullopt;
        }

        // 一旦开始消费粘贴，自动结束“连复制录制”态，防止后续误复制继续污染弹夹
        m_recording = false;
        popped = m_items[m_currentIndex];
        ++m_currentIndex;
        ++m_consumedCount;

        if (m_currentIndex >= m_items.size()) {
            if (m_loopMode && !m_items.empty()) {
                m_currentIndex = 0;
            } else {
                m_items.clear();
                m_currentIndex = 0;
                m_consumedCount = 0;
                m_autoFilling = false;
                if (outCompletedQueue) {
                    *outCompletedQueue = true;
                }
            }
        }

        syncFastFlagsLocked();
        snap = buildSnapshotLocked();
    }

    if (popped.has_value()) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_pq");
    }
    notifyObserver(snap);
    return popped;
}

bool PasteQueueEngine::skipNext(bool* outCompletedQueue) {
    if (outCompletedQueue) {
        *outCompletedQueue = false;
    }

    PasteQueueSnapshot snap{};
    bool skipped = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_items.empty() || m_currentIndex >= m_items.size()) {
            return false;
        }
        ++m_currentIndex;
        skipped = true;
        if (m_currentIndex >= m_items.size()) {
            if (m_loopMode && !m_items.empty()) {
                m_currentIndex = 0;
            } else {
                m_items.clear();
                m_currentIndex = 0;
                m_consumedCount = 0;
                m_recording = false;
                m_autoFilling = false;
                if (outCompletedQueue) {
                    *outCompletedQueue = true;
                }
            }
        }
        syncFastFlagsLocked();
        snap = buildSnapshotLocked();
    }

    if (skipped) {
        notifyObserver(snap);
    }
    return skipped;
}

bool PasteQueueEngine::stepBack() {
    PasteQueueSnapshot snap{};
    bool moved = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_items.empty()) {
            return false;
        }
        if (m_currentIndex > 0) {
            --m_currentIndex;
            moved = true;
        } else if (m_loopMode && m_items.size() > 1) {
            m_currentIndex = m_items.size() - 1;
            moved = true;
        }
        if (moved) {
            syncFastFlagsLocked();
            snap = buildSnapshotLocked();
        }
    }
    if (moved) {
        notifyObserver(snap);
    }
    return moved;
}

bool PasteQueueEngine::jumpTo(size_t index) {
    PasteQueueSnapshot snap{};
    bool changed = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (index >= m_items.size() || index == m_currentIndex) {
            return false;
        }
        m_currentIndex = index;
        changed = true;
        syncFastFlagsLocked();
        snap = buildSnapshotLocked();
    }
    if (changed) {
        notifyObserver(snap);
    }
    return changed;
}

bool PasteQueueEngine::removeByQueueItemId(uint64_t queueItemId) {
    if (queueItemId == 0) {
        return false;
    }

    PasteQueueSnapshot snap{};
    bool removed = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        const auto it = std::find_if(m_items.begin(), m_items.end(), [queueItemId](const PasteQueueItem& item) {
            return item.queueItemId == queueItemId;
        });
        if (it == m_items.end()) {
            return false;
        }
        const size_t removedIdx = static_cast<size_t>(std::distance(m_items.begin(), it));
        m_items.erase(it);
        removed = true;

        if (m_items.empty()) {
            m_currentIndex = 0;
            m_consumedCount = 0;
            m_autoFilling = false;
        } else if (removedIdx < m_currentIndex) {
            --m_currentIndex;
        } else if (m_currentIndex >= m_items.size()) {
            if (m_loopMode) {
                m_currentIndex = 0;
            } else {
                m_items.clear();
                m_currentIndex = 0;
                m_consumedCount = 0;
                m_recording = false;
                m_autoFilling = false;
            }
        }
        syncFastFlagsLocked();
        snap = buildSnapshotLocked();
    }

    if (removed) {
        notifyObserver(snap);
    }
    return removed;
}

bool PasteQueueEngine::moveItem(size_t fromIndex, size_t toIndex) {
    PasteQueueSnapshot snap{};
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (fromIndex >= m_items.size() || toIndex >= m_items.size() || fromIndex == toIndex) {
            return false;
        }
        PasteQueueItem moved = std::move(m_items[fromIndex]);
        m_items.erase(m_items.begin() + static_cast<std::ptrdiff_t>(fromIndex));
        m_items.insert(m_items.begin() + static_cast<std::ptrdiff_t>(toIndex), std::move(moved));

        if (fromIndex < m_currentIndex && toIndex >= m_currentIndex) {
            --m_currentIndex;
        } else if (fromIndex >= m_currentIndex && toIndex < m_currentIndex) {
            ++m_currentIndex;
        }
        syncFastFlagsLocked();
        snap = buildSnapshotLocked();
    }
    notifyObserver(snap);
    return true;
}

void PasteQueueEngine::setLoopMode(bool loop) {
    PasteQueueSnapshot snap{};
    bool changed = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_loopMode != loop) {
            m_loopMode = loop;
            changed = true;
            syncFastFlagsLocked();
            snap = buildSnapshotLocked();
        }
    }
    if (changed) {
        notifyObserver(snap);
    }
}

void PasteQueueEngine::setAutoFilling(bool running) {
    PasteQueueSnapshot snap{};
    bool changed = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_autoFilling != running) {
            m_autoFilling = running;
            changed = true;
            syncFastFlagsLocked();
            snap = buildSnapshotLocked();
        }
    }
    if (changed) {
        notifyObserver(snap);
    }
}

void PasteQueueEngine::clear() {
    PasteQueueSnapshot snap{};
    bool hadState = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        hadState = !m_items.empty() || m_recording || m_autoFilling || m_currentIndex != 0 || m_consumedCount != 0;
        m_items.clear();
        m_currentIndex = 0;
        m_consumedCount = 0;
        m_recording = false;
        m_autoFilling = false;
        syncFastFlagsLocked();
        snap = buildSnapshotLocked();
    }
    if (hadState) {
        notifyObserver(snap);
    }
}

}  // namespace tools3000::clipboard
