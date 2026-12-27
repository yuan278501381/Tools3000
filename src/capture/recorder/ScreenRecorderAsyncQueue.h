// ─────────────────────────────────────────────────────────────────────────────
// ScreenRecorderAsyncQueue.h — 录屏有界环形帧槽异步编码队列与多核色彩/帧辅助 (Header-Only)
//
// 职责：
//   1. AsyncVideoEncodeQueue：有界预分配环形帧槽池（默认 3 槽），将抓帧/合成线程与
//      远端/进程内编码器及音频复用完全解耦，零逐帧大内存分配、满载安全丢帧、严格守卫
//      PTS 单调递增、停止/异常时优雅 Drain 排空全部在途帧并归还大内存；
//   2. 当调用方在引入 FFmpeg/OpenCV 后定义 TOOLS3000_SCREENRECORDER_ENABLE_CODEC_HELPERS
//      再次包含本头时，额外提供单一事实源（SSOT）的多核并行 BT.709 BGRA32/BGR24 ->
//      NV12/YUV420P 快速转换器、YUV 黑底预填充、以及 Studio 实时代理牌组帧采样辅助，
//      避免 ScreenRecorder.h 向外部引入 FFmpeg 头文件污染。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SCREENRECORDERASYNCQUEUE_H
#define TOOLS3000_CAPTURE_SCREENRECORDERASYNCQUEUE_H

#include "capture/core/CaptureBackend.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstring>
#include <deque>
#include <exception>
#include <functional>
#include <mutex>
#include <thread>
#include <utility>
#include <vector>

namespace tools3000::capture {

/// 有界环形帧槽池与异步视频编码流水线（抓帧与编码解耦、零逐帧大内存分配、严守 PTS 单调性）
class AsyncVideoEncodeQueue {
public:
    static constexpr size_t kDefaultSlotCount = 3;

    struct FrameSlot {
        std::vector<uint8_t> pixels;
        int width = 0;
        int height = 0;
        int stride = 0;
        CapturePixelFormat format = CapturePixelFormat::Bgra32;
        int64_t pts = 0;
        bool isKeyFrame = false;
        bool reuseLastEncoded = false;
    };

    enum class EnqueueStatus {
        Enqueued,
        DroppedFull,
        RejectedClosed,
    };

    using VideoEncodeCallback = std::function<bool(const FrameSlot& slot, double& outEncodeMs)>;
    using AudioPumpCallback = std::function<void()>;

    explicit AsyncVideoEncodeQueue(size_t capacity = kDefaultSlotCount)
        : m_capacity((std::max<size_t>)(1u, (std::min<size_t>)(capacity, 8u))) {
        m_slots.resize(m_capacity);
    }

    ~AsyncVideoEncodeQueue() {
        drainAndStop();
    }

    AsyncVideoEncodeQueue(const AsyncVideoEncodeQueue&) = delete;
    AsyncVideoEncodeQueue& operator=(const AsyncVideoEncodeQueue&) = delete;

    /// 启动异步编码消费线程（保证底层编码器与复用器始终单写者访问）
    void start(VideoEncodeCallback videoCallback, AudioPumpCallback audioCallback = nullptr) {
        drainAndStop();
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_slots.resize(m_capacity);
            m_freeIndices.clear();
            m_pendingIndices.clear();
            for (size_t i = 0; i < m_capacity; ++i) {
                m_freeIndices.push_back(i);
            }
            m_videoCallback = std::move(videoCallback);
            m_audioCallback = std::move(audioCallback);
            m_running = true;
            m_draining = false;
            m_encodeFailed = false;
            m_inFlightProducers = 0;
            m_hasEnqueuedPts = false;
            m_lastEnqueuedPts = -1;
            m_encodedCount = 0;
            m_droppedCount = 0;
            m_lastEncodeMs = 0.0;
        }
        m_worker = std::thread([this]() { workerLoop(); });
    }

    /// 非阻塞入队一帧像素数据：槽位满载时安全丢帧并计入 droppedCount，绝不阻塞抓帧循环
    EnqueueStatus enqueuePixelFrame(
        const uint8_t* data,
        int width,
        int height,
        int stride,
        CapturePixelFormat format,
        int64_t pts,
        bool isKeyFrame) {
        if (!data || width <= 0 || height <= 0 || stride <= 0) {
            return EnqueueStatus::RejectedClosed;
        }
        const int bpp = (format == CapturePixelFormat::Bgra32) ? 4 : 3;
        const int packedStride = width * bpp;
        if (stride < packedStride) {
            return EnqueueStatus::RejectedClosed;
        }

        size_t slotIdx = static_cast<size_t>(-1);
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (!m_running || m_draining || m_encodeFailed) {
                return EnqueueStatus::RejectedClosed;
            }
            if (m_freeIndices.empty()) {
                ++m_droppedCount;
                return EnqueueStatus::DroppedFull;
            }
            slotIdx = m_freeIndices.front();
            m_freeIndices.pop_front();
            ++m_inFlightProducers;
        }

        // 阶段 2：完全无锁将捕获像素拷入独占预分配槽位，避免持锁阻塞消费线程归还其他槽位
        FrameSlot& slot = m_slots[slotIdx];
        const size_t totalBytes = static_cast<size_t>(packedStride) * static_cast<size_t>(height);
        if (slot.pixels.size() != totalBytes) {
            slot.pixels.resize(totalBytes);
        }
        if (stride == packedStride) {
            std::memcpy(slot.pixels.data(), data, totalBytes);
        } else {
            for (int y = 0; y < height; ++y) {
                std::memcpy(
                    slot.pixels.data() + static_cast<size_t>(y) * static_cast<size_t>(packedStride),
                    data + static_cast<size_t>(y) * static_cast<size_t>(stride),
                    static_cast<size_t>(packedStride));
            }
        }
        slot.width = width;
        slot.height = height;
        slot.stride = packedStride;
        slot.format = format;
        slot.isKeyFrame = isKeyFrame;
        slot.reuseLastEncoded = false;

        bool accepted = false;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            --m_inFlightProducers;
            if (!m_running || m_encodeFailed) {
                m_freeIndices.push_back(slotIdx);
            } else {
                int64_t monotonicPts = pts;
                if (m_hasEnqueuedPts && monotonicPts <= m_lastEnqueuedPts) {
                    monotonicPts = m_lastEnqueuedPts + 1;
                }
                m_hasEnqueuedPts = true;
                m_lastEnqueuedPts = monotonicPts;
                slot.pts = monotonicPts;
                m_pendingIndices.push_back(slotIdx);
                accepted = true;
            }
        }
        m_cv.notify_all();
        return accepted ? EnqueueStatus::Enqueued : EnqueueStatus::RejectedClosed;
    }

    /// 非阻塞入队一帧安全桌面复用占位帧（零大内存拷贝）
    EnqueueStatus enqueueReuseLastFrame(int64_t pts) {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (!m_running || m_draining || m_encodeFailed) {
            return EnqueueStatus::RejectedClosed;
        }
        if (m_freeIndices.empty()) {
            ++m_droppedCount;
            return EnqueueStatus::DroppedFull;
        }
        const size_t slotIdx = m_freeIndices.front();
        m_freeIndices.pop_front();

        FrameSlot& slot = m_slots[slotIdx];
        slot.reuseLastEncoded = true;
        slot.isKeyFrame = false;
        int64_t monotonicPts = pts;
        if (m_hasEnqueuedPts && monotonicPts <= m_lastEnqueuedPts) {
            monotonicPts = m_lastEnqueuedPts + 1;
        }
        m_hasEnqueuedPts = true;
        m_lastEnqueuedPts = monotonicPts;
        slot.pts = monotonicPts;
        m_pendingIndices.push_back(slotIdx);
        m_cv.notify_one();
        return EnqueueStatus::Enqueued;
    }

    /// 优雅排空全部已入队在途帧、汇合消费线程并释放全部槽位缓冲（幂等、零死锁）
    void drainAndStop() {
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (!m_running && !m_worker.joinable()) {
                return;
            }
            m_draining = true;
        }
        m_cv.notify_all();

        if (m_worker.joinable() && std::this_thread::get_id() != m_worker.get_id()) {
            m_worker.join();
        }

        std::lock_guard<std::mutex> lock(m_mutex);
        m_running = false;
        m_draining = false;
        m_pendingIndices.clear();
        m_freeIndices.clear();
        m_videoCallback = nullptr;
        m_audioCallback = nullptr;
        for (auto& slot : m_slots) {
            std::vector<uint8_t>{}.swap(slot.pixels);
            slot.width = 0;
            slot.height = 0;
            slot.stride = 0;
            slot.reuseLastEncoded = false;
        }
    }

    bool isRunning() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_running;
    }

    bool hasEncodeError() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_encodeFailed;
    }

    int64_t encodedCount() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_encodedCount;
    }

    int64_t droppedCount() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_droppedCount;
    }

    double lastEncodeMs() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_lastEncodeMs;
    }

    size_t pendingDepth() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_pendingIndices.size();
    }

    int64_t lastEnqueuedPts() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_lastEnqueuedPts;
    }

private:
    void workerLoop() {
        tools3000::core::TraceId::Scope traceScope;
        while (true) {
            size_t slotIdx = static_cast<size_t>(-1);
            bool shouldExit = false;
            {
                std::unique_lock<std::mutex> lock(m_mutex);
                if (m_pendingIndices.empty() && !m_encodeFailed &&
                    !(m_draining && m_inFlightProducers == 0)) {
                    m_cv.wait_for(lock, std::chrono::milliseconds(10), [this]() {
                        return !m_pendingIndices.empty() || m_encodeFailed ||
                               (m_draining && m_inFlightProducers == 0);
                    });
                }
                if (!m_pendingIndices.empty() && !m_encodeFailed) {
                    slotIdx = m_pendingIndices.front();
                    m_pendingIndices.pop_front();
                } else if (m_encodeFailed) {
                    while (!m_pendingIndices.empty()) {
                        m_freeIndices.push_back(m_pendingIndices.front());
                        m_pendingIndices.pop_front();
                    }
                    shouldExit = true;
                } else if (m_draining && m_inFlightProducers == 0 && m_pendingIndices.empty()) {
                    shouldExit = true;
                }
            }

            if (shouldExit) {
                break;
            }

            if (slotIdx != static_cast<size_t>(-1)) {
                double encodeMs = 0.0;
                bool ok = false;
                try {
                    ok = m_videoCallback ? m_videoCallback(m_slots[slotIdx], encodeMs) : true;
                } catch (const std::exception& ex) {
                    LOG_ERROR("AsyncVideoEncodeQueue: video encode callback exception: {}", ex.what());
                    ok = false;
                } catch (...) {
                    LOG_ERROR("AsyncVideoEncodeQueue: video encode callback unknown exception");
                    ok = false;
                }

                {
                    std::lock_guard<std::mutex> lock(m_mutex);
                    m_freeIndices.push_back(slotIdx);
                    if (ok) {
                        ++m_encodedCount;
                        m_lastEncodeMs = encodeMs;
                    } else {
                        m_encodeFailed = true;
                    }
                }
                m_cv.notify_all();
            }

            if (m_audioCallback && !hasEncodeError()) {
                try {
                    m_audioCallback();
                } catch (const std::exception& ex) {
                    LOG_WARN("AsyncVideoEncodeQueue: audio pump exception: {}", ex.what());
                } catch (...) {
                    LOG_WARN("AsyncVideoEncodeQueue: audio pump unknown exception");
                }
            }
        }
    }

    size_t m_capacity = kDefaultSlotCount;
    std::vector<FrameSlot> m_slots;
    mutable std::mutex m_mutex;
    std::condition_variable m_cv;
    std::deque<size_t> m_freeIndices;
    std::deque<size_t> m_pendingIndices;
    std::thread m_worker;
    VideoEncodeCallback m_videoCallback;
    AudioPumpCallback m_audioCallback;
    bool m_running = false;
    bool m_draining = false;
    bool m_encodeFailed = false;
    size_t m_inFlightProducers = 0;
    bool m_hasEnqueuedPts = false;
    int64_t m_lastEnqueuedPts = -1;
    int64_t m_encodedCount = 0;
    int64_t m_droppedCount = 0;
    double m_lastEncodeMs = 0.0;
};

/// RAII 异步编码队列排空守卫（保障任意退出路径或异常下 100% 排空并汇合消费线程）
class ScopedAsyncQueueDrain {
public:
    using OnDrainedFn = std::function<void(int64_t)>;

    explicit ScopedAsyncQueueDrain(AsyncVideoEncodeQueue& queue, OnDrainedFn onDrained = nullptr)
        : m_queue(queue), m_onDrained(std::move(onDrained)) {}

    ~ScopedAsyncQueueDrain() { drainNow(); }

    void arm() noexcept { m_active = true; }

    void drainNow() {
        if (!m_active) return;
        m_active = false;
        m_queue.drainAndStop();
        if (m_onDrained) {
            m_onDrained(m_queue.encodedCount());
        }
    }

private:
    AsyncVideoEncodeQueue& m_queue;
    OnDrainedFn m_onDrained;
    bool m_active = false;
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_SCREENRECORDERASYNCQUEUE_H

// ─────────────────────────────────────────────────────────────────────────────
// 可选编解码/帧处理辅助区：仅由已引入 FFmpeg 与 OpenCV 的实现单元按需启用
// （避免 ScreenRecorder.h 向外部调用方泄漏 FFmpeg 头文件依赖）
// ─────────────────────────────────────────────────────────────────────────────
#if defined(TOOLS3000_SCREENRECORDER_ENABLE_CODEC_HELPERS) && \
    !defined(TOOLS3000_CAPTURE_SCREENRECORDERASYNCQUEUE_CODEC_HELPERS_H)
#define TOOLS3000_CAPTURE_SCREENRECORDERASYNCQUEUE_CODEC_HELPERS_H

#include <cmath>
#include <opencv2/core.hpp>
#include <opencv2/core/utility.hpp>
#include <opencv2/imgproc.hpp>

namespace tools3000::capture {

namespace detail {

template <int Bpp>
inline void convertPackedBgrRowsToNv12Bt709(
    const uint8_t* src,
    int width,
    int srcStride,
    uint8_t* dstY,
    int yStride,
    uint8_t* dstUv,
    int uvStride,
    int pairStart,
    int pairEnd) noexcept {
    for (int pairY = pairStart; pairY < pairEnd; ++pairY) {
        const int y = pairY * 2;
        const uint8_t* sRow0 = src + static_cast<size_t>(y) * static_cast<size_t>(srcStride);
        const uint8_t* sRow1 = sRow0 + static_cast<size_t>(srcStride);
        uint8_t* dY0 = dstY + static_cast<size_t>(y) * static_cast<size_t>(yStride);
        uint8_t* dY1 = dY0 + static_cast<size_t>(yStride);
        uint8_t* dUv = dstUv + static_cast<size_t>(pairY) * static_cast<size_t>(uvStride);

        for (int x = 0; x < width; x += 2) {
            const uint8_t* p00 = sRow0 + static_cast<size_t>(x) * Bpp;
            const uint8_t* p01 = p00 + Bpp;
            const uint8_t* p10 = sRow1 + static_cast<size_t>(x) * Bpp;
            const uint8_t* p11 = p10 + Bpp;

            const int b00 = p00[0], g00 = p00[1], r00 = p00[2];
            const int b01 = p01[0], g01 = p01[1], r01 = p01[2];
            const int b10 = p10[0], g10 = p10[1], r10 = p10[2];
            const int b11 = p11[0], g11 = p11[1], r11 = p11[2];

            dY0[x]     = static_cast<uint8_t>(((47 * r00 + 157 * g00 + 16 * b00 + 128) >> 8) + 16);
            dY0[x + 1] = static_cast<uint8_t>(((47 * r01 + 157 * g01 + 16 * b01 + 128) >> 8) + 16);
            dY1[x]     = static_cast<uint8_t>(((47 * r10 + 157 * g10 + 16 * b10 + 128) >> 8) + 16);
            dY1[x + 1] = static_cast<uint8_t>(((47 * r11 + 157 * g11 + 16 * b11 + 128) >> 8) + 16);

            const int rAvg = (r00 + r01 + r10 + r11 + 2) >> 2;
            const int gAvg = (g00 + g01 + g10 + g11 + 2) >> 2;
            const int bAvg = (b00 + b01 + b10 + b11 + 2) >> 2;

            const int u = ((-26 * rAvg - 86 * gAvg + 112 * bAvg + 128) >> 8) + 128;
            const int v = ((112 * rAvg - 102 * gAvg - 10 * bAvg + 128) >> 8) + 128;
            dUv[x]     = static_cast<uint8_t>(std::clamp(u, 16, 240));
            dUv[x + 1] = static_cast<uint8_t>(std::clamp(v, 16, 240));
        }
    }
}

template <int Bpp>
inline void convertPackedBgrRowsToYuv420pBt709(
    const uint8_t* src,
    int width,
    int srcStride,
    uint8_t* dstY,
    int yStride,
    uint8_t* dstU,
    int uStride,
    uint8_t* dstV,
    int vStride,
    int pairStart,
    int pairEnd) noexcept {
    for (int pairY = pairStart; pairY < pairEnd; ++pairY) {
        const int y = pairY * 2;
        const uint8_t* sRow0 = src + static_cast<size_t>(y) * static_cast<size_t>(srcStride);
        const uint8_t* sRow1 = sRow0 + static_cast<size_t>(srcStride);
        uint8_t* dY0 = dstY + static_cast<size_t>(y) * static_cast<size_t>(yStride);
        uint8_t* dY1 = dY0 + static_cast<size_t>(yStride);
        uint8_t* dU = dstU + static_cast<size_t>(pairY) * static_cast<size_t>(uStride);
        uint8_t* dV = dstV + static_cast<size_t>(pairY) * static_cast<size_t>(vStride);

        for (int x = 0; x < width; x += 2) {
            const uint8_t* p00 = sRow0 + static_cast<size_t>(x) * Bpp;
            const uint8_t* p01 = p00 + Bpp;
            const uint8_t* p10 = sRow1 + static_cast<size_t>(x) * Bpp;
            const uint8_t* p11 = p10 + Bpp;

            const int b00 = p00[0], g00 = p00[1], r00 = p00[2];
            const int b01 = p01[0], g01 = p01[1], r01 = p01[2];
            const int b10 = p10[0], g10 = p10[1], r10 = p10[2];
            const int b11 = p11[0], g11 = p11[1], r11 = p11[2];

            dY0[x]     = static_cast<uint8_t>(((47 * r00 + 157 * g00 + 16 * b00 + 128) >> 8) + 16);
            dY0[x + 1] = static_cast<uint8_t>(((47 * r01 + 157 * g01 + 16 * b01 + 128) >> 8) + 16);
            dY1[x]     = static_cast<uint8_t>(((47 * r10 + 157 * g10 + 16 * b10 + 128) >> 8) + 16);
            dY1[x + 1] = static_cast<uint8_t>(((47 * r11 + 157 * g11 + 16 * b11 + 128) >> 8) + 16);

            const int rAvg = (r00 + r01 + r10 + r11 + 2) >> 2;
            const int gAvg = (g00 + g01 + g10 + g11 + 2) >> 2;
            const int bAvg = (b00 + b01 + b10 + b11 + 2) >> 2;

            const int u = ((-26 * rAvg - 86 * gAvg + 112 * bAvg + 128) >> 8) + 128;
            const int v = ((112 * rAvg - 102 * gAvg - 10 * bAvg + 128) >> 8) + 128;
            const int halfX = x >> 1;
            dU[halfX] = static_cast<uint8_t>(std::clamp(u, 16, 240));
            dV[halfX] = static_cast<uint8_t>(std::clamp(v, 16, 240));
        }
    }
}

}  // namespace detail

/// 单一事实源：多核并行 BT.709 定点 BGRA32/BGR24 -> NV12/YUV420P 转换器。
/// 消除 4K 单线程 sws_scale 与 33MB 中间拷贝；非标格式或尺寸自动返回 false 由调用方回退 safeSwsScalePackedToAvFrame。
inline bool tryFastParallelBgrToYuv420AvFrame(
    const uint8_t* srcData,
    int srcStride,
    int width,
    int height,
    int bpp,
    AVFrame* dstFrame) noexcept {
    if (!srcData || !dstFrame || width < 2 || height < 2 ||
        (width & 1) != 0 || (height & 1) != 0 ||
        dstFrame->width != width || dstFrame->height != height ||
        (bpp != 3 && bpp != 4) || srcStride < width * bpp) {
        return false;
    }

    const int pairCount = height / 2;
    const bool useParallel = (static_cast<int64_t>(width) * static_cast<int64_t>(height) >= 65536LL);

    if (dstFrame->format == AV_PIX_FMT_NV12) {
        if (!dstFrame->data[0] || !dstFrame->data[1] ||
            dstFrame->linesize[0] < width || dstFrame->linesize[1] < width) {
            return false;
        }
        auto runRange = [&](const cv::Range& r) {
            if (bpp == 4) {
                detail::convertPackedBgrRowsToNv12Bt709<4>(
                    srcData, width, srcStride,
                    dstFrame->data[0], dstFrame->linesize[0],
                    dstFrame->data[1], dstFrame->linesize[1],
                    r.start, r.end);
            } else {
                detail::convertPackedBgrRowsToNv12Bt709<3>(
                    srcData, width, srcStride,
                    dstFrame->data[0], dstFrame->linesize[0],
                    dstFrame->data[1], dstFrame->linesize[1],
                    r.start, r.end);
            }
        };
        if (useParallel) cv::parallel_for_(cv::Range(0, pairCount), runRange);
        else runRange(cv::Range(0, pairCount));
        return true;
    }

    if (dstFrame->format == AV_PIX_FMT_YUV420P) {
        if (!dstFrame->data[0] || !dstFrame->data[1] || !dstFrame->data[2] ||
            dstFrame->linesize[0] < width ||
            dstFrame->linesize[1] < width / 2 ||
            dstFrame->linesize[2] < width / 2) {
            return false;
        }
        auto runRange = [&](const cv::Range& r) {
            if (bpp == 4) {
                detail::convertPackedBgrRowsToYuv420pBt709<4>(
                    srcData, width, srcStride,
                    dstFrame->data[0], dstFrame->linesize[0],
                    dstFrame->data[1], dstFrame->linesize[1],
                    dstFrame->data[2], dstFrame->linesize[2],
                    r.start, r.end);
            } else {
                detail::convertPackedBgrRowsToYuv420pBt709<3>(
                    srcData, width, srcStride,
                    dstFrame->data[0], dstFrame->linesize[0],
                    dstFrame->data[1], dstFrame->linesize[1],
                    dstFrame->data[2], dstFrame->linesize[2],
                    r.start, r.end);
            }
        };
        if (useParallel) cv::parallel_for_(cv::Range(0, pairCount), runRange);
        else runRange(cv::Range(0, pairCount));
        return true;
    }

    return false;
}

/// 为 NV12/YUV420P 编码上下文/帧统一写入 BT.709 Studio Range 色彩元数据
inline void applyBt709MetadataIfYuv420(AVCodecContext* ctx) noexcept {
    if (!ctx) return;
    if (ctx->pix_fmt == AV_PIX_FMT_NV12 || ctx->pix_fmt == AV_PIX_FMT_YUV420P) {
        ctx->colorspace = AVCOL_SPC_BT709;
        ctx->color_primaries = AVCOL_PRI_BT709;
        ctx->color_trc = AVCOL_TRC_BT709;
        ctx->color_range = AVCOL_RANGE_MPEG;
    }
}

/// 预填充安全中性黑平面（Y=16, UV=128），杜绝未初始化 YUV(0,0,0) 草绿色像素
inline void fillNeutralBlackYuvAvFrame(AVFrame* frame) noexcept {
    if (!frame) return;
    if (frame->format == AV_PIX_FMT_NV12 || frame->format == AV_PIX_FMT_YUV420P) {
        frame->colorspace = AVCOL_SPC_BT709;
        frame->color_primaries = AVCOL_PRI_BT709;
        frame->color_trc = AVCOL_TRC_BT709;
        frame->color_range = AVCOL_RANGE_MPEG;
    }
    if (frame->format == AV_PIX_FMT_NV12 || frame->format == AV_PIX_FMT_NV21) {
        if (frame->data[0] && frame->linesize[0] > 0) {
            std::memset(frame->data[0], 16, static_cast<size_t>(frame->linesize[0]) * static_cast<size_t>(frame->height));
        }
        if (frame->data[1] && frame->linesize[1] > 0) {
            std::memset(frame->data[1], 128, static_cast<size_t>(frame->linesize[1]) * static_cast<size_t>((frame->height + 1) / 2));
        }
    } else if (frame->format == AV_PIX_FMT_YUV420P || frame->format == AV_PIX_FMT_YUVJ420P) {
        const uint8_t yBlack = (frame->format == AV_PIX_FMT_YUVJ420P) ? 0 : 16;
        if (frame->data[0] && frame->linesize[0] > 0) {
            std::memset(frame->data[0], yBlack, static_cast<size_t>(frame->linesize[0]) * static_cast<size_t>(frame->height));
        }
        if (frame->data[1] && frame->linesize[1] > 0) {
            std::memset(frame->data[1], 128, static_cast<size_t>(frame->linesize[1]) * static_cast<size_t>((frame->height + 1) / 2));
        }
        if (frame->data[2] && frame->linesize[2] > 0) {
            std::memset(frame->data[2], 128, static_cast<size_t>(frame->linesize[2]) * static_cast<size_t>((frame->height + 1) / 2));
        }
    }
}

/// 演播室实时代理牌组采样辅助：保持最多 maxFrames 帧 640px 面积积分代理图（零阻塞 60FPS 录屏）
inline void appendStudioProxyPreviewFrame(
    const CaptureFrameView& captured,
    int width,
    int height,
    int maxLongSide,
    int maxFrames,
    int64_t frameIndex,
    int64_t& nextLiveDeckFrameIdx,
    int64_t& liveDeckStepFrames,
    std::mutex& studioDataMutex,
    std::vector<cv::Mat>& livePreviewDeck) {
    if (!captured.data || width <= 0 || height <= 0 || frameIndex < nextLiveDeckFrameIdx) {
        return;
    }
    const int srcType = (captured.format == CapturePixelFormat::Bgra32) ? CV_8UC4 : CV_8UC3;
    cv::Mat rawWrap(height, width, srcType, const_cast<uint8_t*>(captured.data), static_cast<size_t>(captured.stride));
    const int longSide = (std::max)(width, height);
    const double scale = (longSide > maxLongSide)
        ? (static_cast<double>(maxLongSide) / static_cast<double>(longSide))
        : 1.0;
    const int dstW = (std::max)(2, static_cast<int>(std::round(width * scale)) & ~1);
    const int dstH = (std::max)(2, static_cast<int>(std::round(height * scale)) & ~1);
    cv::Mat scaled, previewBgr;
    if (dstW != width || dstH != height) {
        cv::resize(rawWrap, scaled, cv::Size(dstW, dstH), 0.0, 0.0, cv::INTER_AREA);
    } else {
        scaled = rawWrap;
    }
    if (scaled.channels() == 4) {
        cv::cvtColor(scaled, previewBgr, cv::COLOR_BGRA2BGR);
    } else {
        previewBgr = scaled.clone();
    }
    if (previewBgr.empty()) return;

    std::lock_guard<std::mutex> studioLock(studioDataMutex);
    while (nextLiveDeckFrameIdx <= frameIndex) {
        if (livePreviewDeck.size() >= static_cast<size_t>(maxFrames)) {
            size_t dstIdx = 0;
            for (size_t srcIdx = 0; srcIdx < livePreviewDeck.size(); srcIdx += 2) {
                livePreviewDeck[dstIdx++] = std::move(livePreviewDeck[srcIdx]);
            }
            livePreviewDeck.resize(dstIdx);
            liveDeckStepFrames *= 2;
        }
        if (nextLiveDeckFrameIdx + liveDeckStepFrames <= frameIndex && !livePreviewDeck.empty()) {
            livePreviewDeck.push_back(livePreviewDeck.back());
        } else {
            livePreviewDeck.push_back(previewBgr);
        }
        nextLiveDeckFrameIdx += liveDeckStepFrames;
    }
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_SCREENRECORDER_ENABLE_CODEC_HELPERS
