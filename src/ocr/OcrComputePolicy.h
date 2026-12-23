#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrComputePolicy.h — 离线 OCR 计算后端路由、慢 GPU 延迟感知淘汰与超限阈值 (SSOT)
//
// 职责:
//   1. 单一事实源定义独立 OCR Worker 冷启超时、熔断重试阈值与探针/运行期慢 GPU 判定常量
//   2. 提供 100% 离线可测的无状态纯函数：探针期慢 GPU 对比判定、运行期病态慢 GPU 推理判定
//   3. 保持零 WinRT / D3D11 依赖，供 OcrWorkerClient、DeepOcrEngine、PluginEntry 与单测共享
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRCOMPUTEPOLICY_H
#define TOOLS3000_OCR_OCRCOMPUTEPOLICY_H

#include "ocr/DeepOcrEngine.h"

#include <cstddef>
#include <cstdint>
#include <string_view>

namespace tools3000::ocr {

namespace OcrComputePolicyConstants {
    inline constexpr uint32_t kOcrStageTimeoutMs              = 45000u; // 常规多行长图单阶段心跳续期超时 45s
    inline constexpr uint32_t kOcrColdStartTimeoutMs          = 30000u; // 首次冷启/DirectML 着色器编译预算收紧至 30s（原 90s）
    inline constexpr int64_t  kSafeCpuCooldownSeconds         = 600;    // 安全 CPU 模式冷却 TTL 10 分钟
    inline constexpr int      kConsecutiveTimeoutsForSafeMode = 1;      // 首次 DirectML 超时立即锁存安全 CPU 冷却，绝不让用户二次白等

    // 探针期慢 GPU 自动淘汰阈值（仅 "auto" 模式生效）
    inline constexpr int64_t  kSlowGpuProbeTotalThresholdMs   = 6000;   // DirectML 编译+自检总耗时 > 6000ms 触发 CPU 基准对比
    inline constexpr int64_t  kSlowGpuProbeInferThresholdMs   = 2500;   // DirectML 单次自检推理耗时 > 2500ms 触发 CPU 基准对比
    inline constexpr int64_t  kSlowGpuProbeMinInferForRatioMs = 1000;   // 触发 2x 推理倍数淘汰的最低 GPU 推理绝对值基线

    // 运行期病态慢 GPU 推理判定阈值（精准覆盖 Issue #454 单行 19.2s，绝不误判大批量多行长图）
    inline constexpr int64_t  kSlowGpuRuntimeRecThresholdMs   = 6000;   // 少行图识别阶段耗时 >= 6000ms
    inline constexpr int64_t  kSlowGpuRuntimeTotalThresholdMs = 10000;  // 少行图端到端总耗时 >= 10000ms
    inline constexpr size_t   kSlowGpuRuntimeMaxStrips        = 4u;     // 仅针对 <= 4 条文本行的短图
} // namespace OcrComputePolicyConstants

/// 探针期是否触发 CPU 基准对比测速（常规健康 GPU 编译 < 6s 且推理 < 2.5s 时零额外开销）
[[nodiscard]] inline constexpr bool isGpuProbeSlowCandidate(
    int64_t gpuCompileAndProbeMs,
    int64_t gpuSelfTestInferMs) noexcept {
    return gpuCompileAndProbeMs > OcrComputePolicyConstants::kSlowGpuProbeTotalThresholdMs ||
           gpuSelfTestInferMs > OcrComputePolicyConstants::kSlowGpuProbeInferThresholdMs;
}

/// 探针期慢 GPU 对比淘汰判定（纯函数）：
/// - 仅在已命中慢探针候选且 CPU 基准测速有效 (cpuSelfTestMs > 0) 时生效；
/// - 若 GPU 自检推理本身慢于 CPU 2 倍以上且 >= 1000ms，则淘汰 GPU；
/// - 若 GPU 编译+自检总耗时 > 6000ms 且 GPU 推理本身也不快于 CPU (gpuSelfTestInferMs >= cpuSelfTestMs)，则淘汰 GPU；
/// - 若 GPU 仅首次冷编稍慢但推理显著快于 CPU（如编译 7s、推理 80ms vs CPU 350ms），保留 GPU（后续有探针缓存跳过编译）。
[[nodiscard]] inline constexpr bool shouldDemoteSlowGpuByBenchmark(
    int64_t gpuCompileAndProbeMs,
    int64_t gpuSelfTestInferMs,
    int64_t cpuSelfTestMs) noexcept {
    if (!isGpuProbeSlowCandidate(gpuCompileAndProbeMs, gpuSelfTestInferMs) || cpuSelfTestMs <= 0) {
        return false;
    }
    const bool inferMuchSlower =
        (gpuSelfTestInferMs >= OcrComputePolicyConstants::kSlowGpuProbeMinInferForRatioMs) &&
        (cpuSelfTestMs * 2 < gpuSelfTestInferMs);
    const bool compileAndInferBothSlow =
        (gpuCompileAndProbeMs > OcrComputePolicyConstants::kSlowGpuProbeTotalThresholdMs) &&
        (gpuSelfTestInferMs >= cpuSelfTestMs);
    return inferMuchSlower || compileAndInferBothSlow;
}

/// 运行期病态慢 GPU 推理判定（纯函数）：
/// - 若 stats.activeBackend 明确标注为非 DirectML GPU 后端（如 winml_cpu / opencv_dnn_cpu），直接返回 false；
/// - 若 stripCount <= 4 且 (recMs >= 6000 || totalMs >= 10000)，判定为病态慢 GPU 推理，应立即锁存 CPU 冷却并淘汰慢 GPU；
/// - 多行长图 (stripCount > 4) 绝不误判。
[[nodiscard]] inline bool isPathologicallySlowGpuInference(const DeepOcrRunStats& stats) noexcept {
    if (!stats.activeBackend.empty() && stats.activeBackend != "winml_dml_gpu") {
        return false;
    }
    if (stats.stripCount > OcrComputePolicyConstants::kSlowGpuRuntimeMaxStrips) {
        return false;
    }
    return stats.recMs >= OcrComputePolicyConstants::kSlowGpuRuntimeRecThresholdMs ||
           stats.totalMs >= OcrComputePolicyConstants::kSlowGpuRuntimeTotalThresholdMs;
}

} // namespace tools3000::ocr

#endif // TOOLS3000_OCR_OCRCOMPUTEPOLICY_H
