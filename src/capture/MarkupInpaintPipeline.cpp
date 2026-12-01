#include "capture/MarkupInpaintPipeline.h"

#include "capture/TextReplaceEngine.h"
#include "core/logger/Logger.h"
#include "core/utils/SystemResourceProfile.h"

#include <opencv2/imgproc.hpp>
#include <opencv2/photo.hpp>

#include <windows.h>

#include <algorithm>
#include <chrono>
#include <cmath>

namespace tools3000::capture {

namespace {

constexpr int kPreviewMaxSide = 128;
constexpr int kPreviewMaxMaskPixels = 12000;
constexpr int kRefineMaxSide = 280;
constexpr int kRefineMaxMaskPixels = 40000;
constexpr size_t kMaxPendingQueueDepth = 4;
constexpr uint64_t kModelStatusCacheTtlMs = 2000ULL;

inline uint64_t fnv1aMix(uint64_t h, uint64_t v) noexcept {
    h ^= v;
    h *= 1099511628211ULL;
    return h;
}

uint64_t hashMatSampled(const cv::Mat& img) noexcept {
    if (img.empty()) return 0;
    uint64_t h = 14695981039346656037ULL;
    h = fnv1aMix(h, static_cast<uint64_t>(img.cols));
    h = fnv1aMix(h, static_cast<uint64_t>(img.rows));
    h = fnv1aMix(h, static_cast<uint64_t>(img.type()));

    const int stepY = (std::max)(1, img.rows / 24);
    const int stepX = (std::max)(1, img.cols / 24);
    const int ch = img.channels();
    for (int y = 0; y < img.rows; y += stepY) {
        const uint8_t* row = img.ptr<uint8_t>(y);
        for (int x = 0; x < img.cols; x += stepX) {
            const uint8_t* px = row + static_cast<size_t>(x) * static_cast<size_t>(ch);
            uint64_t packed = 0;
            for (int c = 0; c < ch && c < 4; ++c) {
                packed = (packed << 8) | static_cast<uint64_t>(px[c]);
            }
            h = fnv1aMix(h, packed);
        }
    }
    // 补采四角与中心防边缘微小差异漏检
    const int ys[3] = {0, img.rows / 2, img.rows - 1};
    const int xs[3] = {0, img.cols / 2, img.cols - 1};
    for (int y : ys) {
        const uint8_t* row = img.ptr<uint8_t>(y);
        for (int x : xs) {
            const uint8_t* px = row + static_cast<size_t>(x) * static_cast<size_t>(ch);
            uint64_t packed = 0;
            for (int c = 0; c < ch && c < 4; ++c) {
                packed = (packed << 8) | static_cast<uint64_t>(px[c]);
            }
            h = fnv1aMix(h, packed);
        }
    }
    return h;
}

}  // namespace

int computeInpaintContextPadding(int roiW, int roiH, int userStrength, bool forAiModel) noexcept {
    const int safeStrength = std::clamp(userStrength, 1, 32);
    if (forAiModel) {
        const int minSide = (std::max)(1, (std::min)(roiW, roiH));
        const int proportional = static_cast<int>(std::lround(static_cast<double>(minSide) * 0.55));
        const int strengthBoost = safeStrength * 3;
        return std::clamp((std::max)({48, proportional, strengthBoost}), 48, 160);
    }
    return std::clamp((std::max)(24, safeStrength * 3), 24, 64);
}

InpaintCacheKey computeInpaintCacheKey(const cv::Mat& contextBgr,
                                       const cv::Mat& mask255,
                                       int userStrength) noexcept {
    InpaintCacheKey key{};
    key.contentHash = hashMatSampled(contextBgr);
    key.maskHash = hashMatSampled(mask255);
    key.width = contextBgr.cols;
    key.height = contextBgr.rows;
    key.strength = std::clamp(userStrength, 1, 32);
    return key;
}

void blendInpaintResultFeathered(const cv::Mat& originalBgr,
                                 const cv::Mat& repairedBgr,
                                 const cv::Mat& mask255,
                                 int featherRadiusPx,
                                 cv::Mat& outBgr) {
    if (originalBgr.empty() || repairedBgr.empty() || mask255.empty() ||
        originalBgr.size() != repairedBgr.size() || originalBgr.size() != mask255.size() ||
        originalBgr.type() != CV_8UC3 || repairedBgr.type() != CV_8UC3) {
        outBgr = repairedBgr.clone();
        return;
    }

    const int minDim = (std::min)(originalBgr.cols, originalBgr.rows);
    const int clampedFeather = std::clamp(featherRadiusPx, 0, 6);
    if (clampedFeather <= 0 || minDim < 12) {
        outBgr = originalBgr.clone();
        repairedBgr.copyTo(outBgr, mask255);
        return;
    }

    // 仅向 mask 内部做极窄 2~3px 软边平滑：保证 mask 外部像素 100% 保持原图零污染，内部接缝自然过渡
    cv::Mat softMask;
    const int ksize = clampedFeather * 2 + 1;
    cv::GaussianBlur(mask255, softMask, cv::Size(ksize, ksize), 0.0);

    outBgr.create(originalBgr.size(), CV_8UC3);
    for (int y = 0; y < originalBgr.rows; ++y) {
        const auto* origRow = originalBgr.ptr<cv::Vec3b>(y);
        const auto* repRow = repairedBgr.ptr<cv::Vec3b>(y);
        const uint8_t* hardRow = mask255.ptr<uint8_t>(y);
        const uint8_t* softRow = softMask.ptr<uint8_t>(y);
        auto* dstRow = outBgr.ptr<cv::Vec3b>(y);

        for (int x = 0; x < originalBgr.cols; ++x) {
            if (hardRow[x] == 0) {
                dstRow[x] = origRow[x];
                continue;
            }
            const int a = static_cast<int>(softRow[x]);
            if (a >= 252) {
                dstRow[x] = repRow[x];
            } else {
                // 保障 mask 内部最小融合权重 >= 65%，杜绝残影透出，同时边缘柔顺无锯齿
                const int effA = 166 + ((a * 89) >> 8);
                const int invA = 255 - effA;
                dstRow[x][0] = static_cast<uint8_t>((static_cast<int>(repRow[x][0]) * effA + static_cast<int>(origRow[x][0]) * invA + 127) / 255);
                dstRow[x][1] = static_cast<uint8_t>((static_cast<int>(repRow[x][1]) * effA + static_cast<int>(origRow[x][1]) * invA + 127) / 255);
                dstRow[x][2] = static_cast<uint8_t>((static_cast<int>(repRow[x][2]) * effA + static_cast<int>(origRow[x][2]) * invA + 127) / 255);
            }
        }
    }
}

bool renderFastPyramidTelea(const cv::Mat& subBgr,
                            const cv::Mat& mask255,
                            int userStrength,
                            bool interactivePreview,
                            cv::Mat& outBgr) {
    if (subBgr.empty() || mask255.empty() || subBgr.size() != mask255.size() ||
        subBgr.type() != CV_8UC3 || mask255.type() != CV_8UC1) {
        return false;
    }

    const int safeStrength = std::clamp(userStrength, 1, 32);
    const int maxSideLimit = interactivePreview ? kPreviewMaxSide : kRefineMaxSide;
    const int maxMaskBudget = interactivePreview ? kPreviewMaxMaskPixels : kRefineMaxMaskPixels;

    // 将用户强度 (1..32) 映射到 OpenCV TELEA 数学最优半径区间 [2.5, 4.5]，彻底消除 O(R^2) 爆炸
    const double normStrength = std::clamp(static_cast<double>(safeStrength - 2) / 14.0, 0.0, 1.0);
    const double teleaRadius = interactivePreview
        ? 2.5
        : (2.5 + normStrength * 2.0);

    const int maxSide = (std::max)(subBgr.cols, subBgr.rows);
    double scale = 1.0;
    if (maxSide > maxSideLimit) {
        scale = static_cast<double>(maxSideLimit) / static_cast<double>(maxSide);
    }

    const int maskPixels = cv::countNonZero(mask255);
    if (maskPixels <= 0) {
        outBgr = subBgr.clone();
        return true;
    }
    if (maskPixels > maxMaskBudget) {
        const double areaScale = std::sqrt(static_cast<double>(maxMaskBudget) / static_cast<double>(maskPixels));
        scale = (std::min)(scale, areaScale);
    }
    scale = std::clamp(scale, 0.12, 1.0);

    cv::Mat rawRepaired;
    if (scale < 0.995) {
        const int workW = (std::max)(8, static_cast<int>(std::lround(subBgr.cols * scale)));
        const int workH = (std::max)(8, static_cast<int>(std::lround(subBgr.rows * scale)));
        cv::Mat smallBgr;
        cv::Mat smallMask;
        cv::resize(subBgr, smallBgr, cv::Size(workW, workH), 0.0, 0.0, cv::INTER_AREA);
        cv::resize(mask255, smallMask, cv::Size(workW, workH), 0.0, 0.0, cv::INTER_NEAREST);
        cv::threshold(smallMask, smallMask, 127, 255, cv::THRESH_BINARY);

        // 下采样后确保掩码非空并做 1px 轻度膨胀，避免上采样边界把被擦物体边缘颜色吸进来
        if (cv::countNonZero(smallMask) > 0) {
            cv::Mat kernel = cv::getStructuringElement(cv::MORPH_ELLIPSE, cv::Size(3, 3));
            cv::Mat dilatedMask;
            cv::dilate(smallMask, dilatedMask, kernel);
            // 仅在膨胀后仍保留四周已知上下文像素时采用膨胀掩码
            if (cv::countNonZero(dilatedMask) < workW * workH - (std::max)(4, (workW + workH) / 4)) {
                smallMask = std::move(dilatedMask);
            }
            cv::Mat smallOut;
            cv::inpaint(smallBgr, smallMask, smallOut, teleaRadius, cv::INPAINT_TELEA);
            cv::resize(smallOut, rawRepaired, subBgr.size(), 0.0, 0.0,
                       interactivePreview ? cv::INTER_LINEAR : cv::INTER_CUBIC);
        } else {
            rawRepaired = subBgr.clone();
        }
    } else {
        cv::inpaint(subBgr, mask255, rawRepaired, teleaRadius, cv::INPAINT_TELEA);
    }

    if (rawRepaired.empty()) {
        return false;
    }

    const int featherPx = interactivePreview ? 0 : std::clamp(2 + (safeStrength >= 10 ? 1 : 0), 2, 3);
    blendInpaintResultFeathered(subBgr, rawRepaired, mask255, featherPx, outBgr);
    return !outBgr.empty();
}

// ─────────────────────────────────────────────────────────────────────────────
// InpaintAsyncRefiner 实现
// ─────────────────────────────────────────────────────────────────────────────

InpaintAsyncRefiner& InpaintAsyncRefiner::instance() {
    static InpaintAsyncRefiner inst;
    static std::once_flag s_initBudgetOnce;
    std::call_once(s_initBudgetOnce, [&]() {
        const auto& budgets = tools3000::core::currentAdaptiveResourceBudgets();
        inst.configureMemoryBudget(budgets.inpaintCacheMaxBytes, budgets.inpaintCacheMaxEntries);
    });
    return inst;
}

InpaintAsyncRefiner::~InpaintAsyncRefiner() {
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_stop = true;
        m_queue.clear();
        m_queuedOrRunningKeys.clear();
        m_warmupQueued = false;
    }
    m_cv.notify_all();
    m_doneCv.notify_all();
    if (m_worker.joinable()) {
        m_worker.join();
    }
}

void InpaintAsyncRefiner::configureMemoryBudget(size_t maxBytes, size_t maxEntries) noexcept {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_maxCacheBytes = (std::max)(static_cast<size_t>(2ULL * 1024ULL * 1024ULL), maxBytes);
    m_maxCacheEntries = (std::max)(static_cast<size_t>(4), maxEntries);
    evictCacheLocked();
}

bool InpaintAsyncRefiner::isAiRefinementAvailable() const noexcept {
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_testInferenceFn) {
            return m_testForceAvailable;
        }
    }

    const uint64_t now = GetTickCount64();
    const uint64_t last = m_modelCheckTickMs.load(std::memory_order_acquire);
    if (last != 0 && (now - last) < kModelStatusCacheTtlMs) {
        return m_cachedModelInstalled.load(std::memory_order_acquire);
    }

    const bool installed = AiInpaintEngine::instance().isModelInstalled();
    m_cachedModelInstalled.store(installed, std::memory_order_release);
    m_modelCheckTickMs.store(now == 0 ? 1ULL : now, std::memory_order_release);
    return installed;
}

void InpaintAsyncRefiner::invalidateModelStatusCache() noexcept {
    m_modelCheckTickMs.store(0, std::memory_order_release);
}

void InpaintAsyncRefiner::warmupModelAsync() {
    if (!isAiRefinementAvailable()) {
        return;
    }
    if (AiInpaintEngine::instance().isSessionLoaded()) {
        return;
    }

    std::lock_guard<std::mutex> lock(m_mutex);
    if (m_stop || m_warmupQueued || m_testInferenceFn) {
        return;
    }
    ensureWorkerStartedLocked();
    m_warmupQueued = true;
    PendingTask task;
    task.epoch = m_sessionEpoch;
    task.isWarmupOnly = true;
    m_queue.push_front(std::move(task));
    m_cv.notify_one();
}

bool InpaintAsyncRefiner::tryGetAiRefinedPatch(const InpaintCacheKey& key, cv::Mat& outContextBgr) {
    std::lock_guard<std::mutex> lock(m_mutex);
    auto it = m_lruMap.find(key);
    if (it == m_lruMap.end()) {
        return false;
    }
    m_lruList.splice(m_lruList.begin(), m_lruList, it->second);
    outContextBgr = it->second->repairedContextBgr;
    return !outContextBgr.empty();
}

bool InpaintAsyncRefiner::requestAsyncAiRefine(const InpaintCacheKey& key,
                                               const cv::Mat& contextBgr,
                                               const cv::Mat& eraseMask255,
                                               std::function<void()> onReady) {
    if (contextBgr.empty() || eraseMask255.empty() || contextBgr.size() != eraseMask255.size() ||
        contextBgr.type() != CV_8UC3 || eraseMask255.type() != CV_8UC1) {
        return false;
    }
    if (!isAiRefinementAvailable()) {
        return false;
    }

    std::lock_guard<std::mutex> lock(m_mutex);
    if (m_stop) {
        return false;
    }
    if (m_lruMap.find(key) != m_lruMap.end()) {
        return true;
    }
    if (m_queuedOrRunningKeys.find(key) != m_queuedOrRunningKeys.end()) {
        return true;
    }

    ensureWorkerStartedLocked();

    // 队列封顶保护：保留最新 kMaxPendingQueueDepth 项，防连续画框时积压过期任务占用内存
    while (m_queue.size() >= kMaxPendingQueueDepth) {
        auto it = m_queue.begin();
        while (it != m_queue.end() && it->isWarmupOnly) {
            ++it;
        }
        if (it == m_queue.end()) break;
        m_queuedOrRunningKeys.erase(it->key);
        m_queue.erase(it);
    }

    PendingTask task;
    task.epoch = m_sessionEpoch;
    task.key = key;
    task.contextBgr = contextBgr.clone();
    task.eraseMask255 = eraseMask255.clone();
    task.onReady = std::move(onReady);
    task.isWarmupOnly = false;

    m_queuedOrRunningKeys.insert(key);
    m_queue.push_back(std::move(task));
    m_cv.notify_one();
    return true;
}

bool InpaintAsyncRefiner::waitForPendingAi(uint32_t timeoutMs) {
    std::unique_lock<std::mutex> lock(m_mutex);
    if (m_queue.empty() && m_inFlightCount == 0) {
        return false;
    }
    const uint64_t beforeCompleted = m_completedCount;
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(timeoutMs);
    m_doneCv.wait_until(lock, deadline, [this]() {
        return m_stop || (m_queue.empty() && m_inFlightCount == 0);
    });
    return m_completedCount > beforeCompleted;
}

bool InpaintAsyncRefiner::hasPendingTasks() const noexcept {
    std::lock_guard<std::mutex> lock(m_mutex);
    return !m_queue.empty() || m_inFlightCount > 0;
}

void InpaintAsyncRefiner::invalidateSessionAndClearCache() {
    std::lock_guard<std::mutex> lock(m_mutex);
    ++m_sessionEpoch;
    m_queue.clear();
    m_queuedOrRunningKeys.clear();
    m_warmupQueued = false;
    m_lruMap.clear();
    m_lruList.clear();
    m_currentCacheBytes = 0;
}

void InpaintAsyncRefiner::clearCache() {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_lruMap.clear();
    m_lruList.clear();
    m_currentCacheBytes = 0;
}

size_t InpaintAsyncRefiner::cachedBytes() const noexcept {
    std::lock_guard<std::mutex> lock(m_mutex);
    return m_currentCacheBytes;
}

size_t InpaintAsyncRefiner::cachedEntries() const noexcept {
    std::lock_guard<std::mutex> lock(m_mutex);
    return m_lruList.size();
}

void InpaintAsyncRefiner::setTestBackendOverride(InferenceFn fn, bool forceAvailable) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_testInferenceFn = std::move(fn);
    m_testForceAvailable = forceAvailable;
    ++m_sessionEpoch;
    m_queue.clear();
    m_queuedOrRunningKeys.clear();
    m_warmupQueued = false;
    m_lruMap.clear();
    m_lruList.clear();
    m_currentCacheBytes = 0;
}

void InpaintAsyncRefiner::ensureWorkerStartedLocked() {
    if (m_workerStarted) return;
    m_workerStarted = true;
    m_worker = std::thread([this]() { workerLoop(); });
}

void InpaintAsyncRefiner::workerLoop() {
    while (true) {
        PendingTask task;
        InferenceFn customFn;
        {
            std::unique_lock<std::mutex> lock(m_mutex);
            m_cv.wait(lock, [this]() { return m_stop || !m_queue.empty(); });
            if (m_stop) {
                return;
            }
            task = std::move(m_queue.front());
            m_queue.pop_front();
            if (task.isWarmupOnly) {
                m_warmupQueued = false;
            }
            customFn = m_testInferenceFn;
            ++m_inFlightCount;
        }

        bool producedNewResult = false;
        std::function<void()> readyCallback;

        if (task.isWarmupOnly) {
            if (!customFn) {
                AiInpaintEngine::instance().warmupSession();
            }
        } else {
            const auto t0 = std::chrono::steady_clock::now();
            cv::Mat repairedRaw;
            bool ok = false;
            if (customFn) {
                ok = customFn(task.contextBgr, task.eraseMask255, repairedRaw);
            } else {
                const cv::Rect fullCtx(0, 0, task.contextBgr.cols, task.contextBgr.rows);
                ok = AiInpaintEngine::instance().inpaintRegion(
                    task.contextBgr, fullCtx, task.eraseMask255, repairedRaw);
            }

            if (ok && !repairedRaw.empty() && repairedRaw.size() == task.contextBgr.size()) {
                cv::Mat feathered;
                blendInpaintResultFeathered(task.contextBgr, repairedRaw, task.eraseMask255, 3, feathered);
                const double elapsedMs = std::chrono::duration<double, std::milli>(
                    std::chrono::steady_clock::now() - t0).count();
                LOG_DEBUG("InpaintAsyncRefiner: AI refinement completed {}x{} in {:.1f}ms",
                          task.contextBgr.cols, task.contextBgr.rows, elapsedMs);

                std::lock_guard<std::mutex> lock(m_mutex);
                if (!m_stop && task.epoch == m_sessionEpoch) {
                    putCacheLocked(task.key, std::move(feathered));
                    ++m_completedCount;
                    producedNewResult = true;
                    readyCallback = std::move(task.onReady);
                }
            }
        }

        {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (!task.isWarmupOnly) {
                m_queuedOrRunningKeys.erase(task.key);
            }
            if (m_inFlightCount > 0) {
                --m_inFlightCount;
            }
            if (m_queue.empty() && m_inFlightCount == 0) {
                m_doneCv.notify_all();
            }
        }

        if (producedNewResult && readyCallback) {
            try {
                readyCallback();
            } catch (...) {
                // 吞掉异步回调异常，避免影响后台工作线程稳定性
            }
        }
    }
}

void InpaintAsyncRefiner::putCacheLocked(const InpaintCacheKey& key, cv::Mat repairedBgr) {
    if (repairedBgr.empty()) return;
    const size_t bytes = repairedBgr.total() * repairedBgr.elemSize();
    auto it = m_lruMap.find(key);
    if (it != m_lruMap.end()) {
        m_currentCacheBytes -= it->second->bytes;
        it->second->repairedContextBgr = std::move(repairedBgr);
        it->second->bytes = bytes;
        m_currentCacheBytes += bytes;
        m_lruList.splice(m_lruList.begin(), m_lruList, it->second);
    } else {
        m_lruList.push_front(CacheNode{key, std::move(repairedBgr), bytes});
        m_lruMap[key] = m_lruList.begin();
        m_currentCacheBytes += bytes;
    }
    evictCacheLocked();
}

void InpaintAsyncRefiner::evictCacheLocked() {
    while (m_lruList.size() > 1 &&
           (m_lruList.size() > m_maxCacheEntries || m_currentCacheBytes > m_maxCacheBytes)) {
        const auto& tail = m_lruList.back();
        m_currentCacheBytes -= tail.bytes;
        m_lruMap.erase(tail.key);
        m_lruList.pop_back();
    }
}

}  // namespace tools3000::capture
