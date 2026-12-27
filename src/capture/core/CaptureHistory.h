#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureHistory — 截图历史记录管理器
//
// 职责:
//   1. 环形缓冲区存储最近 N 次截图（默认 20 次）
//   2. 每次截图确认后自动推入历史
//   3. 支持历史回放浏览（通过 / 键在覆盖层中激活）
//   4. 线程安全：截图线程推入、UI 线程读取
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREHISTORY_H
#define TOOLS3000_CAPTURE_CAPTUREHISTORY_H

#include "capture/core/ScreenCapture.h"

#include <opencv2/core.hpp>
#include <cstdint>
#include <deque>
#include <memory>
#include <mutex>
#include <string>
#include <chrono>
#include <optional>
#include <vector>

namespace tools3000::capture {

/// 历史记录条目
struct HistoryEntry {
    uint64_t id = 0;                   // 单调递增稳定 ID（防止并发推入导致位置索引漂移误删）
    cv::Mat image;                     // 截图图像（按需从 compressedPng 无损解码还原）
    std::vector<uint8_t> compressedPng;// PNG 压缩字节缓存（常驻内存，替代未压缩全尺寸原图）
    cv::Mat thumbnail;                 // 缩略图（宽度 160px，用于预览）
    CaptureRegion region;              // 截取区域
    int imageWidth = 0;                // 原始图像像素宽（零解码快速查询）
    int imageHeight = 0;               // 原始图像像素高（零解码快速查询）
    uint64_t contentFingerprint = 0;   // 预计算 64-bit 全像素 FNV-1a 指纹（push 时计算一次，F3 贴图零解码去重）
    std::string timestamp;             // ISO 8601 时间戳
    std::string filePath;              // 保存路径（如有）
    std::string cacheFilePath;         // 内部缓存 PNG 路径（仅未另存剪贴板截图持久化使用）
    std::string sourceApp;             // 来源应用进程名（如 "Code.exe"）
    std::string windowTitle;           // 来源窗口标题
    bool starred = false;              // 星标收藏标记（豁免容量/内存自动淘汰）

    /// 生成缩略图
    static cv::Mat createThumbnail(const cv::Mat& source, int maxWidth = 160);
};

/// 历史记录零解码轻量元数据（供连续历史贴图 F3 快速决策，严禁触发磁盘读图与 PNG 解码）
struct HistoryEntryMetadata {
    uint64_t id = 0;
    CaptureRegion region;
    int imageWidth = 0;
    int imageHeight = 0;
    uint64_t contentFingerprint = 0;
    std::string timestamp;
    std::string filePath;
    std::string sourceApp;
    std::string windowTitle;
    bool starred = false;
};

/// 截图历史记录管理器
class CaptureHistory {
public:
    static CaptureHistory& instance();

    /// 单一事实源：计算图像的 64-bit 全像素 FNV-1a 指纹（仅哈希 RGB 3 通道，消除 BGR/BGRA 封装差异）
    static uint64_t computeImageFingerprint(const cv::Mat& image) noexcept;

    /// 将截图推入历史记录
    /// @param image 最终截图（带标注）
    /// @param region 截取区域
    /// @param filePath 保存路径（可为空）
    /// @param preEncodedPng 可选的已编码 PNG 字节流（无磁盘背书时直接复用，避免二次 PNG 编码）
    /// @param sourceApp 来源应用进程名（如 "Code.exe"，可为空）
    /// @param windowTitle 来源窗口标题（可为空）
    void push(const cv::Mat& image, const CaptureRegion& region,
              const std::string& filePath = "",
              const std::vector<uint8_t>* preEncodedPng = nullptr,
              const std::string& sourceApp = "",
              const std::string& windowTitle = "");

    /// 获取指定索引的历史记录（0 = 最新，自动按需无损解码原图）
    std::optional<HistoryEntry> get(int index) const;

    /// 按稳定条目 ID 获取历史记录（防并发位移，自动按需无损解码原图）
    std::optional<HistoryEntry> getById(uint64_t id) const;

    /// 零解码轻量读取指定索引的元数据与预计算指纹（O(1) 内存读取，不触磁盘也不解码 PNG）
    std::optional<HistoryEntryMetadata> getMetadata(int index) const;

    /// 轻量获取指定索引或 ID 的缩略图（零原图解码开销）
    std::optional<cv::Mat> getThumbnail(int index) const;
    std::optional<cv::Mat> getThumbnailById(uint64_t id) const;

    /// 当前常驻内存总字节数（缩略图 + PNG 压缩流）
    size_t totalMemoryBytes() const noexcept;

    /// 当前历史记录数量
    int count() const;

    /// 移除指定索引的历史记录（0 = 最新）
    /// @return 是否成功移除
    bool remove(int index);

    /// 按稳定条目 ID 移除历史记录（防并发位移误删）
    bool removeById(uint64_t id);

    /// 设置或取消历史条目的星标收藏标记（星标条目豁免容量与内存自动淘汰）
    bool setStarred(uint64_t id, bool starred);

    /// 查询指定历史条目是否已星标收藏
    bool isStarred(uint64_t id) const;

    /// 清空历史记录（默认包含星标，传 false 可保留星标收藏）
    void clear(bool includeStarred = true);

    /// 设置最大历史记录数
    void setMaxSize(int maxSize);

    /// 获取最大历史记录数
    int maxSize() const;

    /// 获取所有条目的元数据（不含图像数据，用于 IPC 列表展示）
    /// 返回 JSON 数组: [{id, index, timestamp, width, height, filePath, sourceApp, windowTitle, starred}, ...]
    std::string toMetadataJson() const;

    /// 持久化开关与磁盘缓存生命周期契约（默认开启）
    void setPersistEnabled(bool enabled);
    bool isPersistEnabled() const;
    void loadFromDiskIfNeeded();
    void saveToDiskAsync();
    void clearPersistedCache();

private:
    struct PersistCoordinator;

    CaptureHistory();
    ~CaptureHistory();
    CaptureHistory(const CaptureHistory&) = delete;
    CaptureHistory& operator=(const CaptureHistory&) = delete;

    mutable std::deque<HistoryEntry> m_entries;
    uint64_t m_nextId = 1;
    int m_maxSize = 20;
    mutable size_t m_totalBytes = 0;
    bool m_persistEnabled = true;
    std::wstring m_loadedCacheDir;
    std::shared_ptr<PersistCoordinator> m_persist;
    static constexpr size_t MAX_MEMORY_BYTES = 32ull * 1024ull * 1024ull;
    static constexpr uint64_t MAX_DISK_CACHE_BYTES = 120ull * 1024ull * 1024ull;
    mutable std::mutex m_mutex;
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTUREHISTORY_H
