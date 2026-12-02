#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MarkupInpaintPipeline.h — 截图标注「智能消除」双引擎异步渐进修复管线 (SSOT)
//
// 架构目标 (零主线程卡顿 · 世界级画质 · 跨硬件内存收敛 · 零连坐):
//   1. 极速金字塔纯算法引擎 (renderFastPyramidTelea):
//      - 彻底解耦用户强度 (1..32) 与 OpenCV TELEA O(R^2) 核心半径 (物理锁定 2.5..4.5)；
//      - 按像素预算自动分级降采样（拖拽交互预览 <= 128px 约 1~4ms，静止精修 <= 280px 约 6~18ms）；
//      - 配合 2~3px 边缘羽化融合消除硬边色差，相比全分辨率 R=16 提速 250~1000 倍。
//   2. 已装 MI-GAN 512 DirectML GPU 异步精修引擎 (InpaintAsyncRefiner):
//      - T=0ms 立即输出极速金字塔 Telea 瞬时结果（0ms 阻塞 UI 主线程）；
//      - 若本地已安装 MI-GAN 512 模型，由单飞有界后台工作线程在充分上下文 ROI 上执行 GPU 推理，
//        完成后写入有界 LRU 缓存并通知覆盖层无闪烁 0ms 替换；
//      - 切到智能消除工具时后台静默预热会话；导出确认时有界短等待落袋；结束截图即清空缓存归还内存。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_MARKUP_INPAINT_PIPELINE_H
#define TOOLS3000_CAPTURE_MARKUP_INPAINT_PIPELINE_H

#include <opencv2/core.hpp>

#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <functional>
#include <list>
#include <mutex>
#include <thread>
#include <unordered_map>
#include <unordered_set>

namespace tools3000::capture {

struct MarkupElement;

/// 智能消除渲染质量层级（供 MarkupEngine 滤镜 ROI 缓存区分预览/精修/AI成品）
enum class InpaintQualityTier : uint8_t {
    InteractivePreview = 0, // 拖动/缩放/旋转期间 1~4ms 极速预览 LOD
    FastTelea          = 1, // 静止态 1~18ms 精确平面或极速金字塔 Telea 瞬时修复
    AiRefined          = 2  // 复杂自然纹理下的后台 MI-GAN 无痕精修成品
};

/// 智能消除局部背景场景分类（MECE 三分法：彻底阻断纯色/UI 截屏被自然照片 GAN 脑补出鬼影字）
enum class InpaintSceneKind : uint8_t {
    CleanSolidOrGradient = 0, // 纯色或平滑线性渐变 UI 背景（含文字行中局部消除）-> 离群鲁棒二维平面精准无痕消除
    SmoothOrStructuredUi = 1, // 跨双色 UI 区块边界或矢量纯块界面 -> 结构保持金字塔 Telea（禁止自然照片 GAN 幻觉）
    ComplexTexture       = 2  // 真实自然照片/高频连续纹理 -> 0ms 金字塔 Telea + 后台 MI-GAN 精修与质量门禁
};

/// 局部背景拓扑与离群鲁棒二维渐变平面分析结果
struct InpaintBackgroundAnalysis {
    InpaintSceneKind sceneKind = InpaintSceneKind::ComplexTexture;
    float originX = 0.0f;
    float originY = 0.0f;
    float c0[3] = {0.0f, 0.0f, 0.0f};
    float cx[3] = {0.0f, 0.0f, 0.0f};
    float cy[3] = {0.0f, 0.0f, 0.0f};
    float inlierRatio = 0.0f;
    float inlierStd = 255.0f;
    float secondPeakRatio = 0.0f;
    float texturedPixelRatio = 0.0f;
    float medianRingGrad = 0.0f;
    bool crossesDistinctRegionBoundary = false;

    cv::Vec3b evalPlaneAt(float x, float y) const noexcept {
        const float dx = x - originX;
        const float dy = y - originY;
        const auto clampU8 = [](float v) noexcept -> uint8_t {
            if (v <= 0.0f) return 0u;
            if (v >= 255.0f) return 255u;
            return static_cast<uint8_t>(v + 0.5f);
        };
        return cv::Vec3b(
            clampU8(c0[0] + cx[0] * dx + cy[0] * dy),
            clampU8(c0[1] + cx[1] * dx + cy[1] * dy),
            clampU8(c0[2] + cx[2] * dx + cy[2] * dy));
    }
};

/// 分析待消除区周边环形背景拓扑：自动剔除同行紧邻文字离群像素，输出精确平面模型与场景路由结论 (< 0.3ms)
InpaintBackgroundAnalysis analyzeInpaintBackground(const cv::Mat& subBgr,
                                                   const cv::Mat& mask255) noexcept;

/// 纯色/平滑渐变 UI 背景专属消除：按鲁棒二维线性平面精准填补，0 邻字拖尾、0 鬼影乱码、0 色差方框 (< 1.5ms)
bool renderCleanPlaneInpaint(const cv::Mat& subBgr,
                             const cv::Mat& mask255,
                             const InpaintBackgroundAnalysis& analysis,
                             cv::Mat& outBgr);

/// 校正 MI-GAN 输出相对于原图外围已知背景的通道色偏，消除深浅纯色区常见的矩形补丁痕迹
void calibrateAiColorShift(const cv::Mat& originalBgr,
                           const cv::Mat& mask255,
                           cv::Mat& inOutRepairedBgr) noexcept;

/// AI 精修客观防幻觉质量验收门禁：拦截在平滑/文字行周边凭空生成高频鬼影字或剧烈色块崩溃的劣质输出
bool validateAiInpaintQuality(const cv::Mat& originalBgr,
                              const cv::Mat& aiRepairedBgr,
                              const cv::Mat& mask255) noexcept;

/// 智能消除图元主渲染入口（同时支持极速金字塔 Telea 与后台异步 MI-GAN AI 精修替换，返回本次渲染质量层级）
InpaintQualityTier renderInpaintElementWithPipeline(cv::Mat& canvas,
                                                    const MarkupElement& element,
                                                    bool interactivePreview,
                                                    const std::function<void()>& onAsyncAiReady);

/// 智能消除 AI 精修缓存键（按局部上下文图像指纹 + 掩码几何哈希，零跨截图错贴）
struct InpaintCacheKey {
    uint64_t contentHash = 0;
    uint64_t maskHash = 0;
    int width = 0;
    int height = 0;
    int strength = 0;

    bool operator==(const InpaintCacheKey& o) const noexcept {
        return contentHash == o.contentHash &&
               maskHash == o.maskHash &&
               width == o.width &&
               height == o.height &&
               strength == o.strength;
    }
};

struct InpaintCacheKeyHash {
    size_t operator()(const InpaintCacheKey& k) const noexcept {
        uint64_t h = k.contentHash ^ (k.maskHash * 0x9E3779B97F4A7C15ULL);
        h ^= (static_cast<uint64_t>(static_cast<uint32_t>(k.width)) << 32) |
             static_cast<uint64_t>(static_cast<uint32_t>(k.height));
        h ^= static_cast<uint64_t>(static_cast<uint32_t>(k.strength)) * 0xBF58476D1CE4E5B9ULL;
        h ^= (h >> 30);
        h *= 0xBF58476D1CE4E5B9ULL;
        h ^= (h >> 27);
        return static_cast<size_t>(h);
    }
};

/// 计算智能消除上下文外扩边距（纯算法与 MI-GAN 模型各自取最佳纹理取材半径）
int computeInpaintContextPadding(int roiW, int roiH, int userStrength, bool forAiModel) noexcept;

/// 计算 BGR 子图 + 掩码的快速采样内容指纹（< 0.05ms，用于精确匹配 AI 精修缓存）
InpaintCacheKey computeInpaintCacheKey(const cv::Mat& contextBgr,
                                       const cv::Mat& mask255,
                                       int userStrength) noexcept;

/// 第 1 层：极速金字塔自适应 Telea 修复（纯 CPU，交互预览 <4ms / 静止精修 <18ms，含边缘羽化融合）
bool renderFastPyramidTelea(const cv::Mat& subBgr,
                            const cv::Mat& mask255,
                            int userStrength,
                            bool interactivePreview,
                            cv::Mat& outBgr);

/// 将修复后子图与原图按 2~3px 软边羽化无缝融合（仅在待修复区与极窄接缝带混合，零污染周边原图）
void blendInpaintResultFeathered(const cv::Mat& originalBgr,
                                 const cv::Mat& repairedBgr,
                                 const cv::Mat& mask255,
                                 int featherRadiusPx,
                                 cv::Mat& outBgr);

/// 第 2 层：有界单飞后台 AI 精修调度器与 LRU 补丁缓存（0 线程泄漏 · 0 主线程阻塞 · 退出即归还内存）
class InpaintAsyncRefiner {
public:
    /// 自定义推理后端签名（仅供单测注入 Mock，默认走 AiInpaintEngine::instance().inpaintRegion）
    using InferenceFn = std::function<bool(const cv::Mat& contextBgr,
                                           const cv::Mat& eraseMask255,
                                           cv::Mat& outRepairedBgr)>;

    static InpaintAsyncRefiner& instance();

    /// 配置 LRU 缓存内存上限（字节）与条目上限（供跨硬件内存画像动态下发）
    void configureMemoryBudget(size_t maxBytes, size_t maxEntries) noexcept;

    /// 查询 AI 修复模型是否可用（带 2000ms 内存 TTL 缓存，杜绝 HDD 热路径频繁 stat）
    bool isAiRefinementAvailable() const noexcept;

    /// 使模型可用性缓存立即失效（下载完成 / 删除模型时调用）
    void invalidateModelStatusCache() noexcept;

    /// 后台静默预热 MI-GAN DirectML 会话（选中智能消除工具时调用，无模型则 0 开销立即返回）
    void warmupModelAsync();

    /// O(1) 无阻塞查询已完成的 AI 精修成品补丁（返回与 contextRoi 等大的 CV_8UC3）
    bool tryGetAiRefinedPatch(const InpaintCacheKey& key, cv::Mat& outContextBgr);

    /// 异步投递 AI 精修任务（自动去重 + 队列封顶保留最新 4 项 + 完成后经 onReady 回调唤醒重绘）
    /// 返回 true 表示已受理或正在队列中，false 表示模型未安装或参数无效
    bool requestAsyncAiRefine(const InpaintCacheKey& key,
                              const cv::Mat& contextBgr,
                              const cv::Mat& eraseMask255,
                              std::function<void()> onReady);

    /// 导出前有界等待当前进行中的 AI 精修完成（返回 true 表示期间至少有 1 项 AI 精修新落袋）
    bool waitForPendingAi(uint32_t timeoutMs);

    /// 查询当前是否有后台 AI 精修任务在队列或执行中
    bool hasPendingTasks() const noexcept;

    /// 截图结束/取消时立即递增会话 epoch、丢弃过期任务并清空全部临时缓存归还内存
    void invalidateSessionAndClearCache();

    /// 仅清空缓存（保留 epoch 与会话，用于内存回收/测试）
    void clearCache();

    /// 获取当前 LRU 缓存占用字节数与条目数（供内存治理监控与单测断言）
    size_t cachedBytes() const noexcept;
    size_t cachedEntries() const noexcept;

    /// 单元测试钩子：注入/清除 Mock 推理后端（传入 nullptr 恢复真实 AiInpaintEngine）
    void setTestBackendOverride(InferenceFn fn, bool forceAvailable = false);

private:
    struct CacheNode {
        InpaintCacheKey key;
        cv::Mat repairedContextBgr;
        size_t bytes = 0;
    };

    struct PendingTask {
        uint64_t epoch = 0;
        InpaintCacheKey key;
        cv::Mat contextBgr;
        cv::Mat eraseMask255;
        std::function<void()> onReady;
        bool isWarmupOnly = false;
    };

    InpaintAsyncRefiner() = default;
    ~InpaintAsyncRefiner();
    InpaintAsyncRefiner(const InpaintAsyncRefiner&) = delete;
    InpaintAsyncRefiner& operator=(const InpaintAsyncRefiner&) = delete;

    void ensureWorkerStartedLocked();
    void workerLoop();
    void putCacheLocked(const InpaintCacheKey& key, cv::Mat repairedBgr);
    void evictCacheLocked();

    mutable std::mutex m_mutex;
    std::condition_variable m_cv;
    std::condition_variable m_doneCv;

    std::thread m_worker;
    bool m_workerStarted = false;
    bool m_stop = false;

    uint64_t m_sessionEpoch = 1;
    uint64_t m_completedCount = 0;
    size_t m_inFlightCount = 0;

    std::deque<PendingTask> m_queue;
    std::unordered_set<InpaintCacheKey, InpaintCacheKeyHash> m_queuedOrRunningKeys;
    std::unordered_set<InpaintCacheKey, InpaintCacheKeyHash> m_rejectedKeys;
    bool m_warmupQueued = false;

    // 有界 LRU 缓存
    size_t m_maxCacheBytes = 24ULL * 1024ULL * 1024ULL;
    size_t m_maxCacheEntries = 32;
    size_t m_currentCacheBytes = 0;
    std::list<CacheNode> m_lruList;
    std::unordered_map<InpaintCacheKey, std::list<CacheNode>::iterator, InpaintCacheKeyHash> m_lruMap;

    // 模型安装状态 2000ms TTL 缓存（杜绝 HDD 频繁 stat）
    mutable std::atomic<uint64_t> m_modelCheckTickMs{0};
    mutable std::atomic<bool> m_cachedModelInstalled{false};

    // 单测注入钩子
    InferenceFn m_testInferenceFn;
    bool m_testForceAvailable = false;
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_MARKUP_INPAINT_PIPELINE_H
