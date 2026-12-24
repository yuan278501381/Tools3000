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

    // DBNet 语义 Canary 探针校验与运行时零误杀退化复检阈值（Issue #477 防回退单一事实源）
    inline constexpr float    kDetProbeMinPeakProb            = 0.35f;  // 合成高对比文字图最低有效概率峰值
    inline constexpr float    kDetProbeMinDynamicRange        = 0.05f;  // 最低空间动态范围 (max - min)，拦截全恒定退化概率图
    inline constexpr float    kRuntimeCanarySuspiciousMaxProb = 0.05f;  // 运行期 0 quads 时疑似全零/静默退化的峰值上限
    inline constexpr int      kTextContrastMinImageDim        = 24;     // 触发高对比度文字边缘特征检测的最小边长
    inline constexpr int      kTextContrastMaxAnalysisSide    = 640;    // 降采样分析最长边上限（保障冷路径 <1ms 开销且保留小字清晰度）
    inline constexpr int      kTextContrastMinDynamicRange    = 48;     // 灰度动态范围底线（过滤纯白/纯黑/柔和低反差背景）
    inline constexpr int      kTextContrastStrongEdgeDelta    = 40;     // 强水平相邻明暗跳变阈值 (|I(x+1)-I(x-1)|)
    inline constexpr int      kTextContrastMinRowTransitions  = 6;      // 单扫描行呈现文字笔画特征的最少强水平跳变次数
    inline constexpr int      kTextContrastMinActiveRows      = 3;      // 至少具备高频文字跳变的扫描行数
    inline constexpr float    kTextContrastMinStrongEdgeRatio = 0.0015f;// 强水平边缘像素最小全图占比
} // namespace OcrComputePolicyConstants

/// WinML 推理会话职责分类（用于统一管理模型生命周期策略）
enum class WinMlSessionRole : uint8_t {
    Det = 0,
    Rec = 1,
    Cls = 2,
    ServerRec = 3,
    ExtRec = 4,
};

/// 统一决策 WinML LearningModelSessionOptions::CloseModelOnSessionCreation 策略（SSOT 纯函数）：
/// - CPU 路径 (!usingDirectMlGpu) 严禁启用 CloseModelOnSessionCreation(true) 或提前置空模型：
///   实机验证（Issue #477, Windows Server 2022 / 无合格 DirectML GPU / RDP），提前关闭或置空模型会破坏
///   WinML CPU 会话与模型权重生命周期，导致后续会话复取返回 nullptr 或静默产出全 0 概率图。
/// - DirectML GPU 路径同样必须保持模型打开，以支持多档固定形状分桶按需编译、LRU 驱逐重建以及
///   GPU 失败时无缝回退至 CPU 会话（如 ServerRec GPU -> CPU 回退）。
/// - 物理与虚拟内存回收统一由 120s 闲置自动卸载、独立 OCR Worker 进程退出及 ~WinMlContext() 先 Session 后 Model
///   逆序析构机制保障，绝不以破坏正确性换取瞬时内存。
[[nodiscard]] inline constexpr bool shouldCloseWinMlModelOnSessionCreation(
    bool usingDirectMlGpu,
    WinMlSessionRole role) noexcept {
    (void)usingDirectMlGpu;
    (void)role;
    return false;
}

/// 判断有限非空 DBNet 概率图是否退化为无空间对比度的恒定常量图（例如全 0.0 或全 0.85/1.0）
[[nodiscard]] inline constexpr bool isDegenerateConstantDetProbMap(
    const DetProbMapDiagnostics& diag) noexcept {
    return !diag.isEmpty && !diag.hasNonFinite &&
           diag.dynamicRange() < OcrComputePolicyConstants::kDetProbeMinDynamicRange;
}

/// 运行时 0 quads 零误杀哨兵动作
enum class RuntimeZeroQuadAction : uint8_t {
    None = 0,
    RunOneShotCanaryRecheck = 1,
    ImmediateBackendFault = 2,
};

/// 评估 WinML 生产检测产出 0 quads 时的运行时兜底动作（纯函数，零误杀）：
/// - 非 WinML 后端（OpenCV DNN）直接返回 None；
/// - 概率图为空或含 NaN/Inf 时，无论输入内容为何均属于物理不合法输出，立即返回 ImmediateBackendFault；
/// - 空白/纯色/渐变图（inputHasStrongTextContrast == false）绝不触发复检或拉黑，返回 None；
/// - 高对比度含文字边缘特征图出现疑似全零或恒定退化概率图且本调用尚未复检过时，返回 RunOneShotCanaryRecheck，
///   由确定性合成文字 Canary 图裁决引擎健康状态（健康则保留 WinML 零误杀，故障则无缝自动降级 OpenCV DNN）。
[[nodiscard]] inline constexpr RuntimeZeroQuadAction evaluateRuntimeZeroQuadGuard(
    bool usingWinMl,
    bool inputHasStrongTextContrast,
    const DetProbMapDiagnostics& diag,
    bool canaryAlreadyCheckedInCall) noexcept {
    if (!usingWinMl) {
        return RuntimeZeroQuadAction::None;
    }
    if (diag.isEmpty || diag.hasNonFinite) {
        return RuntimeZeroQuadAction::ImmediateBackendFault;
    }
    if (canaryAlreadyCheckedInCall || !inputHasStrongTextContrast) {
        return RuntimeZeroQuadAction::None;
    }
    const bool suspiciousZeroOrFlat =
        (diag.maxVal <= OcrComputePolicyConstants::kRuntimeCanarySuspiciousMaxProb) ||
        isDegenerateConstantDetProbMap(diag);
    return suspiciousZeroOrFlat
        ? RuntimeZeroQuadAction::RunOneShotCanaryRecheck
        : RuntimeZeroQuadAction::None;
}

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
