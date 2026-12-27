#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinRecycleBin — 贴图销毁有界撤销回收栈 (Bounded Undo Stack for Closed Pins)
//
// 职责:
//   1. 保存贴图关闭瞬间的完整可还原状态（PNG 无损压缩像素、干净底图、矢量标注、
//      纯文本卡片元数据、OCR 缓存、GIF 动图路径、坐标/缩放/透明度/滤镜/分组）
//   2. 严格双上限内存治理（默认最多 10 张 / 总内存硬上限 64 MiB，超限时 FIFO 淘汰最旧项）
//   3. 线程安全，既提供全局单例 instance()，也支持独立实例供单元测试验证
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINRECYCLEBIN_H
#define TOOLS3000_CAPTURE_PINRECYCLEBIN_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/core/MarkupEngine.h"
#include "capture/core/PinOcrTypes.h"

#include <cstddef>
#include <cstdint>
#include <deque>
#include <mutex>
#include <optional>
#include <string>
#include <utility>
#include <vector>

namespace tools3000::capture {

/// 单张已关闭贴图的可还原快照
struct ClosedPinSnapshot {
    std::vector<uint8_t> compressedImagePng;
    std::vector<uint8_t> compressedCleanBasePng;
    std::vector<MarkupElement> markupElements;
    std::wstring sourceText;
    std::vector<PinOcrBlock> precomputedTextBlocks;
    std::wstring gifFilePath;

    int x = 0;
    int y = 0;
    float scale = 1.0f;
    float opacity = 1.0f;
    float cardCornerRadius = 0.0f;
    bool inverted = false;
    bool grayscale = false;
    bool showShadow = true;
    bool showBorder = true;
    int groupId = 0;

    /// 估算该快照占用的堆内存与对象字节数（用于有界回收栈容量核算）
    size_t approxBytes() const noexcept {
        size_t bytes = sizeof(ClosedPinSnapshot);
        bytes += compressedImagePng.size();
        bytes += compressedCleanBasePng.size();
        bytes += sourceText.size() * sizeof(wchar_t);
        bytes += gifFilePath.size() * sizeof(wchar_t);

        for (const auto& elem : markupElements) {
            bytes += sizeof(MarkupElement);
            bytes += elem.penPoints.size() * sizeof(cv::Point);
            bytes += elem.textSpans.size() * sizeof(cv::Rect);
            bytes += elem.text.size();
            bytes += elem.fontFamily.size();
            bytes += elem.watermarkText.size();
            bytes += elem.replaceOriginalText.size();
            bytes += elem.replaceCharBoxes.size() * sizeof(cv::Rect);
        }

        for (const auto& blk : precomputedTextBlocks) {
            bytes += sizeof(PinOcrBlock);
            bytes += blk.text.size();
            bytes += blk.charBoxes.size() * sizeof(cv::Rect);
        }

        return bytes;
    }

    /// 判定该快照是否包含有效可恢复载荷（压缩图像或 GIF 文件路径至少其一非空）
    bool hasRestorablePayload() const noexcept {
        return !compressedImagePng.empty() || !gifFilePath.empty();
    }
};

/// 线程安全有界贴图回收栈（LIFO 弹出最新，FIFO 淘汰最旧）
class PinRecycleBin {
public:
    static constexpr size_t kMaxItems = 10;
    static constexpr size_t kMaxBytes = 64u * 1024u * 1024u; // 64 MiB 硬上限

    explicit PinRecycleBin(size_t maxItems = kMaxItems,
                           size_t maxBytes = kMaxBytes) noexcept
        : m_maxItems(maxItems), m_maxBytes(maxBytes) {}

    /// 进程内全局贴图回收栈单例
    static PinRecycleBin& instance() noexcept {
        static PinRecycleBin s_bin;
        return s_bin;
    }

    /// 压入一条关闭贴图快照；超条数或超字节硬上限时自动从最旧端 FIFO 淘汰
    void push(ClosedPinSnapshot snap) {
        if (!snap.hasRestorablePayload()) {
            return;
        }
        const size_t entryBytes = snap.approxBytes();

        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_maxItems == 0 || m_maxBytes == 0 || entryBytes > m_maxBytes) {
            return;
        }

        while (!m_entries.empty() &&
               (m_entries.size() >= m_maxItems || m_totalBytes + entryBytes > m_maxBytes)) {
            const size_t evictedBytes = m_entries.front().approxBytes();
            m_entries.pop_front();
            m_totalBytes = (evictedBytes <= m_totalBytes) ? (m_totalBytes - evictedBytes) : 0u;
        }

        m_entries.push_back(std::move(snap));
        m_totalBytes += entryBytes;
    }

    /// 弹出最近关闭的一条贴图快照（LIFO）
    std::optional<ClosedPinSnapshot> popLatest() {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_entries.empty()) {
            return std::nullopt;
        }
        ClosedPinSnapshot latest = std::move(m_entries.back());
        m_entries.pop_back();
        const size_t poppedBytes = latest.approxBytes();
        m_totalBytes = (poppedBytes <= m_totalBytes) ? (m_totalBytes - poppedBytes) : 0u;
        return latest;
    }

    /// 当前回收栈内可恢复的贴图数量
    size_t count() const {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_entries.size();
    }

    /// 当前回收栈估算总内存字节数
    size_t totalBytes() const {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_totalBytes;
    }

    /// 清空全部回收记录并释放内存
    void clear() {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_entries.clear();
        m_totalBytes = 0;
    }

private:
    size_t m_maxItems = kMaxItems;
    size_t m_maxBytes = kMaxBytes;
    mutable std::mutex m_mutex;
    std::deque<ClosedPinSnapshot> m_entries;
    size_t m_totalBytes = 0;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINRECYCLEBIN_H
