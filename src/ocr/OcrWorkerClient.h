#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrWorkerClient.h — 宿主侧独立短命 OCR Worker 进程客户端
//
// 职责:
//   1. 按需拉起 Tools3000.exe --worker=ocr 子进程执行 PP-OCRv4 DirectML 推理
//   2. 通过一次性命名共享内存零拷贝传递图像、命名管道回传识别行与字符级 charBoxes
//   3. 子进程采用两阶段智能热保活：闲置 60s 仅软修剪显存与物理工作集（保留 DirectML Session 0ms 热启），
//      累计闲置 15 分钟自动退出或响应 shutdownWorker() 立即退场，主进程 0 DirectML 加载与 0 私有内存残留
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRWORKERCLIENT_H
#define TOOLS3000_OCR_OCRWORKERCLIENT_H

#include "capture/CaptureWorkerCommon.h"
#include "core/utils/ReapableThreadSlot.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrComputePolicy.h"

#include <atomic>
#include <filesystem>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

namespace tools3000::ocr {

enum class OcrWorkerExtractStatus {
    Succeeded = 0,
    WorkerUnavailable, // 当前环境不启用进程外 Worker（如单元测试默认进程内路径或 TOOLS3000_OCR_INPROC）
    WorkerFailed,      // 已启用进程外隔离但 Worker 在推理中崩溃/超时/异常，禁止回退主进程以免拖垮宿主
};

class OcrWorkerClient {
public:
    static constexpr DWORD kStageTimeoutMs = OcrComputePolicyConstants::kOcrStageTimeoutMs;
    static constexpr DWORD kColdStartTimeoutMs = OcrComputePolicyConstants::kOcrColdStartTimeoutMs;
    static constexpr int kConsecutiveTimeoutsForSafeMode = OcrComputePolicyConstants::kConsecutiveTimeoutsForSafeMode;

    static OcrWorkerClient& instance();

    /// 运行期病态慢 GPU 推理判定（转发至 OcrComputePolicy SSOT 纯函数）
    [[nodiscard]] static bool isPathologicallySlowGpuInference(const DeepOcrRunStats& stats) noexcept {
        return tools3000::ocr::isPathologicallySlowGpuInference(stats);
    }

    /// 当前运行环境是否启用进程外 OCR Worker
    bool isOutOfProcessAvailable() const;

    /// 通过独立短命子进程执行 PP-OCR 识别并返回精细隔离状态（Worker 崩溃时自动切纯 CPU 隔离重试，绝不拖垮主进程）
    OcrWorkerExtractStatus extractTextEx(
        const cv::Mat& bgrImage,
        const std::filesystem::path& modelDir,
        const std::string& modelTier,
        const std::string& scriptMode,
        std::vector<OcrResult>& outResults,
        DeepOcrRunStats& outStats,
        std::string& outActiveTier,
        const OcrStageCallback& onStage = {});

    /// 兼容旧签名封装：仅在 Worker 识别成功时返回 true
    bool extractText(
        const cv::Mat& bgrImage,
        const std::filesystem::path& modelDir,
        const std::string& modelTier,
        const std::string& scriptMode,
        std::vector<OcrResult>& outResults,
        DeepOcrRunStats& outStats,
        std::string& outActiveTier);

    /// 主动关闭当前驻留的 OCR Worker 子进程（模型卸载、切换档位、删模型、宿主退出时调用）
    void shutdownWorker();

    /// 显式进入 OCR/翻译框选时异步预拉起独立 Worker 进程并完成命名管道握手（零提前编译模型桶，对纯截图 0 开销）
    void prewarmAsync();

    /// 查询当前是否仍有存活的 OCR Worker 子进程（供测试与监控观测）
    bool isWorkerRunning() const;

    /// 查询当前活跃 Worker 的 PID（无活跃进程时返回 0）
    DWORD activeWorkerPid() const noexcept;

    /// 查询当前是否处于纯 CPU 安全降级模式（带 10 分钟冷却 TTL，到期自动自愈重探 GPU）
    bool isSafeCpuModeLatched() const noexcept;

    /// 查询纯 CPU 安全降级模式的剩余冷却秒数（0 表示未处于安全降级态）
    int safeCpuCooldownRemainingSeconds() const noexcept;

    /// 主动重置纯 CPU 安全降级状态并清除连续超时计数与慢 GPU 探针缓存（供设置页手动恢复 GPU 与测试复用）
    void resetSafeCpuMode() noexcept;

    /// 查询本地探针缓存是否因慢 GPU 自动淘汰标记了 preferCpu
    bool isGpuDemotedByProbeCache() const noexcept;

    /// 响应 ocr.updateSettings 中 computeBackend / workerIdleMinutes 变更（清缓存、解冷却并优雅重启空闲 Worker）
    void applyComputeOrIdleSettingsChange(
        bool computeBackendChanged,
        std::string_view newComputeBackend,
        bool workerIdleMinutesChanged);

    /// 测试专用：复位纯 CPU 安全模式闩锁（转发至 resetSafeCpuMode）
    void resetSafeCpuModeForTest() noexcept;

    /// 测试专用：注入自定义 Tools3000.exe 路径及可选覆盖闲置超时秒数（<=0 保持默认两阶段保活）
    void setTestOverride(bool enabled, const std::filesystem::path& workerExePath = {}, int idleSecondsOverride = 0);

private:
    OcrWorkerClient() = default;
    ~OcrWorkerClient();
    OcrWorkerClient(const OcrWorkerClient&) = delete;
    OcrWorkerClient& operator=(const OcrWorkerClient&) = delete;

    static int64_t currentUnixSeconds() noexcept;
    void engageSafeCpuCooldown(const char* reason) noexcept;

    bool ensureWorkerConnectedLocked(
        const std::filesystem::path& exePath,
        const std::string& modelTier,
        const std::filesystem::path& modelDir,
        bool safeCpuMode,
        const std::string& computeBackend,
        bool* outReusedExisting = nullptr);
    int resolveEffectiveIdleSecondsLocked() const;
    void closeWorkerLocked(bool sendShutdownCmd);
    bool isChildAliveLocked() const noexcept;
    bool runSingleRequestLocked(
        const cv::Mat& bgrImage,
        const std::filesystem::path& modelDir,
        const std::string& modelTier,
        const std::string& scriptMode,
        bool isColdStart,
        std::vector<OcrResult>& outResults,
        DeepOcrRunStats& outStats,
        std::string& outActiveTier,
        const OcrStageCallback& onStage = {},
        worker::PipeReadStatus* outReadStatus = nullptr);

    mutable std::mutex m_mutex;
    worker::ScopedHandle m_pipe;
    worker::ScopedHandle m_childProcess;
    std::atomic<DWORD> m_childPid{0};
    std::string m_workerTier;
    std::filesystem::path m_workerModelDir;
    std::string m_workerComputeBackend;
    int m_workerIdleSec = -1;
    bool m_workerUserExplicitIdle = false;
    bool m_workerSafeCpuMode = false;
    std::atomic<int64_t> m_safeCpuUntilUnixSec{0};
    std::atomic<int> m_consecutiveTimeouts{0};

    mutable std::mutex m_configMutex;
    bool m_testOverrideSet = false;
    bool m_testOverrideEnabled = false;
    std::filesystem::path m_testWorkerExePath;
    int m_idleSecondsOverride = 0;

    std::mutex m_prewarmMutex;
    tools3000::core::ReapableThreadSlot m_prewarmThread;
    std::atomic<bool> m_prewarmInFlight{false};
};

} // namespace tools3000::ocr

#endif // TOOLS3000_OCR_OCRWORKERCLIENT_H
