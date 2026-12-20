#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PasteQueueEngine.h — 粘贴队列（顺序接力粘贴 / Paste Queue）纯 C++20 状态机
//
// 核心架构铁律:
//   1. 单一事实源（SSOT）+ 零 UI 反向依赖：线程安全持有当前有序队列、录制态、
//      循环态、自动连填态及游标指针，可独立开展 100% 无 HWND 确定性单元测试；
//   2. 同时兼容引用剪贴板历史条目（保留富文本/图片/文件完整格式）与按行拆分出
//      的纯文本独立片段，最大容量受控（200 条）防异常内存膨胀；
//   3. 零常驻开销：空闲态下不持有任何线程、钩子或图形表面，原子快路径 < 1ns。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CLIPBOARD_PASTEQUEUEENGINE_H
#define TOOLS3000_CLIPBOARD_PASTEQUEUEENGINE_H

#include <nlohmann/json.hpp>

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::clipboard {

/// 单条排队项：既可指向持久化历史 ID，也可承载按行拆分出的内联文本片段
struct PasteQueueItem {
    uint64_t queueItemId = 0;  ///< 队列内唯一递增标识（区分同一历史条目被重复入队）
    uint64_t historyId = 0;    ///< 剪贴板历史条目 ID（0 表示内联纯文本片段）
    std::string kind = "text"; ///< "text" | "image" | "files" | "color"
    std::string preview;       ///< 单行可读摘要（用于悬浮胶囊与面板实时预览）
    std::string inlineText;    ///< 仅 historyId == 0 时承载完整 UTF-8 文本
    std::string colorHex;      ///< 仅 kind == "color" 时携带 #RRGGBB
    uint32_t imageWidth = 0;
    uint32_t imageHeight = 0;

    bool isInlineText() const noexcept { return historyId == 0; }
};

/// 粘贴队列不可变快照（供原生 Direct2D 悬浮胶囊、WebView2 面板与测试安全消费）
struct PasteQueueSnapshot {
    bool active = false;        ///< 队列处于激活态（recording 或仍有待粘贴条目）
    bool recording = false;     ///< 正在监听连续 Ctrl+C 自动入队
    bool loopMode = false;      ///< 贴完最后一条后自动循环回到第 1 条
    bool autoFilling = false;   ///< 正在执行 Auto-Tab 连续自动填表
    size_t currentIndex = 0;    ///< 当前指向的下一条索引
    size_t consumedCount = 0;   ///< 本轮已粘贴条数
    std::vector<PasteQueueItem> items;

    bool hasPending() const noexcept { return !items.empty() && currentIndex < items.size(); }
    size_t remainingCount() const noexcept {
        return (currentIndex < items.size()) ? (items.size() - currentIndex) : 0u;
    }
    const PasteQueueItem* currentItem() const noexcept {
        return hasPending() ? &items[currentIndex] : nullptr;
    }
};

class PasteQueueEngine final {
public:
    static constexpr size_t kMaxQueueItems = 200;
    static constexpr size_t kMaxPreviewChars = 96;
    static constexpr uint64_t kRapidRecordMergeWindowMs = 650;

    PasteQueueEngine() = default;
    ~PasteQueueEngine() = default;

    PasteQueueEngine(const PasteQueueEngine&) = delete;
    PasteQueueEngine& operator=(const PasteQueueEngine&) = delete;

    /// 注册状态变更观察者（用于驱动原生悬浮胶囊重绘与向 WebView2 推送实时事件）
    void setStateObserver(std::function<void(const PasteQueueSnapshot&)> observer);

    /// 无锁 1ns 原子快路径判定（供 1000Hz 低级键盘钩子直接短路）
    bool isActiveFast() const noexcept { return m_activeFast.load(std::memory_order_acquire); }
    bool isRecordingFast() const noexcept { return m_recordingFast.load(std::memory_order_acquire); }
    bool hasPendingFast() const noexcept { return m_hasPendingFast.load(std::memory_order_acquire); }
    bool isAutoFillingFast() const noexcept { return m_autoFillingFast.load(std::memory_order_acquire); }

    /// 获取当前完整状态快照与 JSON 视图
    PasteQueueSnapshot snapshot() const;
    nlohmann::json toJson() const;

    /// 加载或追加一组排队项（replace == true 清空旧队列并从第 1 条开始）
    size_t enqueueItems(std::vector<PasteQueueItem> items, bool append = false);

    /// 追加单条排队项（供录制态自动入队或详情栏单条加入）
    bool appendItem(PasteQueueItem item);

    /// 将多行纯文本按非空行拆分为独立队列条目（过滤纯空白行并自动裁剪首尾空白）
    size_t enqueueSplitLines(std::string_view rawTextUtf8, bool append = false);

    /// 开启 / 结束 / 切换“连续 Ctrl+C 自动装弹”录制模式
    bool startRecording(bool clearExisting = false);
    void stopRecording();
    bool toggleRecording();

    /// 取出下一条待粘贴项并推进游标（首条消费时自动结束录制态；最后一条消费后若非循环则自动解散队列）
    std::optional<PasteQueueItem> consumeNext(bool* outCompletedQueue = nullptr);

    /// 跳过当前待粘贴项（若跳至末尾且非循环则解散队列）
    bool skipNext(bool* outCompletedQueue = nullptr);

    /// 回退到上一条（便于贴错重贴）
    bool stepBack();

    /// 跳转游标至指定索引
    bool jumpTo(size_t index);

    /// 按 queueItemId 移除单条排队项
    bool removeByQueueItemId(uint64_t queueItemId);

    /// 调整队列内条目顺序（fromIndex -> toIndex）
    bool moveItem(size_t fromIndex, size_t toIndex);

    /// 切换或设置循环粘贴模式
    void setLoopMode(bool loop);

    /// 标记 / 取消 Auto-Tab 连填运行态
    void setAutoFilling(bool running);

    /// 清空全部队列并退出录制态
    void clear();

    /// 供预览/拆分复用的纯工具方法
    static std::string makeSingleLinePreview(std::string_view rawUtf8, size_t maxBytes = kMaxPreviewChars);
    static std::vector<std::string> splitNonEmptyLines(std::string_view rawTextUtf8, size_t maxLines = kMaxQueueItems);
    static nlohmann::json snapshotToJson(const PasteQueueSnapshot& snap);

private:
    void syncFastFlagsLocked() noexcept;
    PasteQueueSnapshot buildSnapshotLocked() const;
    void notifyObserver(const PasteQueueSnapshot& snap) const;

    mutable std::mutex m_mutex;
    std::vector<PasteQueueItem> m_items;
    size_t m_currentIndex = 0;
    size_t m_consumedCount = 0;
    uint64_t m_nextItemId = 1;
    bool m_recording = false;
    bool m_loopMode = false;
    bool m_autoFilling = false;
    uint64_t m_lastRecordedHistoryId = 0;
    uint64_t m_lastRecordedTickMs = 0;

    std::atomic<bool> m_activeFast{false};
    std::atomic<bool> m_recordingFast{false};
    std::atomic<bool> m_hasPendingFast{false};
    std::atomic<bool> m_autoFillingFast{false};

    mutable std::mutex m_observerMutex;
    std::function<void(const PasteQueueSnapshot&)> m_observer;
};

}  // namespace tools3000::clipboard

#endif  // TOOLS3000_CLIPBOARD_PASTEQUEUEENGINE_H
