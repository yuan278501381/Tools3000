// ─────────────────────────────────────────────────────────────────────────────
// DeepOcrEngineCanary.cpp — PP-OCR 语义 Canary 探针诊断、运行时状态与后端策略控制
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "ocr/DeepOcrEngineInternal.h"
#include "ocr/OcrComputePolicy.h"
#include "ocr/OcrProbeCache.h"
#include "ocr/OcrWorkerClient.h"
#include "core/config/ConfigManager.h"

#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <cfloat>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <string>

namespace tools3000::ocr {

DetProbMapDiagnostics DeepOcrEngine::analyzeDetProbabilityMap(
    const cv::Mat& probMap,
    float binaryThresh) noexcept {
    DetProbMapDiagnostics diag{};
    if (probMap.empty() || probMap.type() != CV_32FC1) {
        diag.isEmpty = true;
        return diag;
    }

    int rows = probMap.rows;
    int cols = probMap.cols;
    cv::Mat map2d;
    if (probMap.dims == 2) {
        map2d = probMap;
    } else if (probMap.dims == 4 && probMap.size[0] == 1 && probMap.size[1] == 1 &&
               probMap.size[2] > 0 && probMap.size[3] > 0 && probMap.isContinuous()) {
        rows = probMap.size[2];
        cols = probMap.size[3];
        map2d = cv::Mat(rows, cols, CV_32FC1, const_cast<float*>(probMap.ptr<float>()));
    } else {
        diag.isEmpty = true;
        return diag;
    }

    if (rows <= 0 || cols <= 0) {
        diag.isEmpty = true;
        return diag;
    }

    const size_t total = static_cast<size_t>(rows) * static_cast<size_t>(cols);
    diag.isEmpty = false;
    diag.totalPixels = total;

    float minVal = FLT_MAX;
    float maxVal = -FLT_MAX;
    double sumVal = 0.0;
    size_t aboveCount = 0u;
    for (int y = 0; y < rows; ++y) {
        const float* row = map2d.ptr<float>(y);
        for (int x = 0; x < cols; ++x) {
            const float v = row[x];
            if (!std::isfinite(v)) {
                diag.hasNonFinite = true;
                return diag;
            }
            if (v < minVal) minVal = v;
            if (v > maxVal) maxVal = v;
            sumVal += static_cast<double>(v);
            if (v >= binaryThresh) {
                ++aboveCount;
            }
        }
    }
    diag.minVal = minVal;
    diag.maxVal = maxVal;
    diag.meanVal = static_cast<float>(sumVal / static_cast<double>(total));
    diag.aboveBinaryThreshPixels = aboveCount;
    return diag;
}

cv::Mat DeepOcrEngine::buildSyntheticOcrCanaryImage() {
    cv::Mat img(96, 320, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::putText(img, "TOOLS 2026", cv::Point(24, 66),
                cv::FONT_HERSHEY_SIMPLEX, 1.35, cv::Scalar(18, 18, 18), 3, cv::LINE_AA);
    return img;
}

bool DeepOcrEngine::hasStrongTextLikeEdgeContrast(const cv::Mat& bgr) {
    if (bgr.empty() ||
        bgr.cols < OcrComputePolicyConstants::kTextContrastMinImageDim ||
        bgr.rows < OcrComputePolicyConstants::kTextContrastMinImageDim) {
        return false;
    }

    cv::Mat gray;
    if (bgr.channels() == 3) {
        cv::cvtColor(bgr, gray, cv::COLOR_BGR2GRAY);
    } else if (bgr.channels() == 4) {
        cv::cvtColor(bgr, gray, cv::COLOR_BGRA2GRAY);
    } else if (bgr.channels() == 1) {
        gray = bgr;
    } else {
        return false;
    }
    if (gray.type() != CV_8UC1) {
        return false;
    }

    const int maxSide = (std::max)(gray.cols, gray.rows);
    if (maxSide > OcrComputePolicyConstants::kTextContrastMaxAnalysisSide) {
        const double scale = static_cast<double>(OcrComputePolicyConstants::kTextContrastMaxAnalysisSide) /
                             static_cast<double>(maxSide);
        const int scaledW = (std::max)(
            OcrComputePolicyConstants::kTextContrastMinImageDim,
            static_cast<int>(std::lround(static_cast<double>(gray.cols) * scale)));
        const int scaledH = (std::max)(
            OcrComputePolicyConstants::kTextContrastMinImageDim,
            static_cast<int>(std::lround(static_cast<double>(gray.rows) * scale)));
        cv::Mat resized;
        cv::resize(gray, resized, cv::Size(scaledW, scaledH), 0.0, 0.0, cv::INTER_AREA);
        gray = std::move(resized);
    }

    uint8_t minLum = 255u;
    uint8_t maxLum = 0u;
    for (int y = 0; y < gray.rows; ++y) {
        const uint8_t* row = gray.ptr<uint8_t>(y);
        for (int x = 0; x < gray.cols; ++x) {
            if (row[x] < minLum) minLum = row[x];
            if (row[x] > maxLum) maxLum = row[x];
        }
    }
    if (static_cast<int>(maxLum) - static_cast<int>(minLum) <
        OcrComputePolicyConstants::kTextContrastMinDynamicRange) {
        return false;
    }

    size_t totalStrongEdgePixels = 0u;
    int activeTextLikeRows = 0;
    const int rows = gray.rows;
    const int cols = gray.cols;
    const int deltaThresh = OcrComputePolicyConstants::kTextContrastStrongEdgeDelta;
    for (int y = 0; y < rows; ++y) {
        const uint8_t* row = gray.ptr<uint8_t>(y);
        int rowTransitions = 0;
        bool prevWasStrong = false;
        for (int x = 1; x + 1 < cols; ++x) {
            const int grad = std::abs(static_cast<int>(row[x + 1]) - static_cast<int>(row[x - 1]));
            if (grad >= deltaThresh) {
                ++totalStrongEdgePixels;
                if (!prevWasStrong) {
                    ++rowTransitions;
                    prevWasStrong = true;
                }
            } else {
                prevWasStrong = false;
            }
        }
        if (rowTransitions >= OcrComputePolicyConstants::kTextContrastMinRowTransitions) {
            ++activeTextLikeRows;
        }
    }

    const size_t interiorPixels = static_cast<size_t>(rows) * static_cast<size_t>((std::max)(1, cols - 2));
    const float strongEdgeRatio = static_cast<float>(totalStrongEdgePixels) /
                                  static_cast<float>((std::max<size_t>)(1u, interiorPixels));
    return activeTextLikeRows >= OcrComputePolicyConstants::kTextContrastMinActiveRows &&
           strongEdgeRatio >= OcrComputePolicyConstants::kTextContrastMinStrongEdgeRatio;
}

bool DeepOcrEngine::validateDetProbeProbabilityMap(
    const cv::Mat& probMap,
    float* outMaxProb,
    std::string& outReason) {
    outReason.clear();
    if (outMaxProb) *outMaxProb = 0.0f;
    const DetProbMapDiagnostics diag = analyzeDetProbabilityMap(probMap);
    if (diag.isEmpty) {
        outReason = "det_prob_empty_or_bad_type";
        return false;
    }
    if (diag.hasNonFinite) {
        outReason = "det_prob_non_finite";
        return false;
    }
    if (outMaxProb) *outMaxProb = diag.maxVal;
    if (diag.maxVal < OcrComputePolicyConstants::kDetProbeMinPeakProb) {
        char buf[96]{};
        std::snprintf(buf, sizeof(buf), "det_prob_peak_too_low=%.4f(min=%.4f,mean=%.4f)",
                      diag.maxVal, diag.minVal, diag.meanVal);
        outReason = buf;
        return false;
    }
    if (isDegenerateConstantDetProbMap(diag)) {
        char buf[96]{};
        std::snprintf(buf, sizeof(buf), "det_prob_constant_map=%.4f(min=%.4f,max=%.4f)",
                      diag.meanVal, diag.minVal, diag.maxVal);
        outReason = buf;
        return false;
    }
    return true;
}

bool DeepOcrEngine::validateRecProbeDecodedOutput(
    const CtcDecodeOutput& decoded,
    std::string& outReason) {
    outReason.clear();
    size_t nonSpaceChars = 0;
    for (const auto& ch : decoded.chars) {
        if (!ch.utf8Char.empty() && ch.utf8Char != " " && ch.utf8Char != "\t") {
            ++nonSpaceChars;
        }
    }
    constexpr size_t kMinProbeDecodedChars = 2u;
    constexpr float kMinProbeConfidence = 0.30f;
    if (nonSpaceChars < kMinProbeDecodedChars) {
        outReason = "rec_decoded_too_short=" + std::to_string(nonSpaceChars);
        return false;
    }
    if (!std::isfinite(decoded.confidence) || decoded.confidence < kMinProbeConfidence) {
        char buf[64]{};
        std::snprintf(buf, sizeof(buf), "rec_low_confidence=%.3f", decoded.confidence);
        outReason = buf;
        return false;
    }
    return true;
}

void DeepOcrEngine::setStageCallback(OcrStageCallback cb) {
    std::lock_guard<std::mutex> lock(m_stageCbMutex);
    m_stageCallback = std::move(cb);
}

OcrStageCallback DeepOcrEngine::currentStageCallback() const {
    std::lock_guard<std::mutex> lock(m_stageCbMutex);
    return m_stageCallback;
}

void DeepOcrEngine::notifyStage(OcrRecognitionStage stage, uint32_t count, const std::string& detail) const {
    OcrStageCallback cb;
    {
        std::lock_guard<std::mutex> lock(m_stageCbMutex);
        cb = m_stageCallback;
    }
    if (cb) {
        try {
            cb(stage, count, detail);
        } catch (...) {
        }
    }
}

void DeepOcrEngine::notifyHeartbeat(const std::string& detail) const {
    notifyStage(OcrRecognitionStage::Heartbeat, 0u, detail);
}

bool DeepOcrEngine::isWarmAndLoaded() const noexcept {
    return m_modelsLoadedAtomic.load(std::memory_order_acquire);
}

size_t DeepOcrEngine::activeSessionCount() const noexcept {
    return m_activeSessionCountAtomic.load(std::memory_order_acquire);
}

DeepOcrRunStats DeepOcrEngine::lastRunStats() const noexcept {
    std::lock_guard<std::mutex> sl(m_statsMutex);
    return m_lastRunStats;
}

void DeepOcrEngine::setComputeBackendOverrideForWorker(const std::string& backend) {
    std::lock_guard<std::mutex> lock(m_pathMutex);
    m_workerComputeBackendOverride = backend.empty() ? std::string{} : worker::normalizeOcrComputeBackend(backend);
}

std::string DeepOcrEngine::configuredComputeBackend() const {
    {
        std::lock_guard<std::mutex> lock(m_pathMutex);
        if (!m_workerComputeBackendOverride.empty()) {
            return m_workerComputeBackendOverride;
        }
    }
    try {
        return worker::normalizeOcrComputeBackend(
            tools3000::core::ConfigManager::instance().get<std::string>("/ocr/computeBackend", "auto"));
    } catch (...) {
        return "auto";
    }
}

void DeepOcrEngine::setForceCpuOnlyModeForWorker(bool forceCpu) noexcept {
    m_forceCpuOnlyForWorker.store(forceCpu, std::memory_order_release);
}

bool DeepOcrEngine::isForceCpuOnlyMode() const noexcept {
    if (m_forceCpuOnlyForWorker.load(std::memory_order_acquire) ||
        m_gpuRuntimeBlacklisted.load(std::memory_order_acquire) ||
        configuredComputeBackend() == "cpu") {
        return true;
    }
    return worker::envFlagEnabled(L"TOOLS3000_OCR_FORCE_CPU");
}

bool DeepOcrEngine::isForceOpenCvDnnEnabled() const noexcept {
    if (m_forceOpenCvDnnForTest.load(std::memory_order_acquire)) {
        return true;
    }
    return worker::envFlagEnabled(L"TOOLS3000_OCR_FORCE_OPENCV_DNN");
}

void DeepOcrEngine::setSelfTestFailInjectionForTest(SelfTestFailInjectionForTest mode) noexcept {
    m_selfTestFailInjectionForTest.store(static_cast<int>(mode), std::memory_order_release);
}

std::string DeepOcrEngine::lastActiveBackendName() const {
    switch (m_activeBackendKind.load(std::memory_order_acquire)) {
        case 1: return "winml_dml_gpu";
        case 2: return "winml_cpu";
        case 3: return "opencv_dnn_cpu";
        default: return "none";
    }
}

bool DeepOcrEngine::isGpuRuntimeBlacklisted() const noexcept {
    return m_gpuRuntimeBlacklisted.load(std::memory_order_acquire);
}

void DeepOcrEngine::resetGpuRuntimeBlacklist() noexcept {
    m_gpuRuntimeBlacklisted.store(false, std::memory_order_release);
    OcrProbeCache::invalidate();
}

void DeepOcrEngine::resetCpuSafeModeForTest() noexcept {
    m_forceCpuOnlyForWorker.store(false, std::memory_order_release);
    m_gpuRuntimeBlacklisted.store(false, std::memory_order_release);
    m_winMlRuntimeBlacklisted.store(false, std::memory_order_release);
    m_selfTestFailInjectionForTest.store(0, std::memory_order_release);
}

void DeepOcrEngine::setIdleUnloadTimeoutForTest(int seconds) noexcept {
    m_idleUnloadTimeoutSec.store(seconds, std::memory_order_release);
    m_idleCv.notify_all();
}

void DeepOcrEngine::touchActivityAndScheduleIdleUnload() {
    if (m_shuttingDown.load(std::memory_order_acquire)) return;
    if (m_idleUnloadTimeoutSec.load(std::memory_order_acquire) <= 0) return;
    std::lock_guard<std::mutex> lock(m_idleMutex);
    m_lastActivityTime = std::chrono::steady_clock::now();
    if (!m_idleUnloadThread.joinable() || m_idleUnloadThread.isFinished()) {
        m_idleUnloadThread.startChained([this](std::stop_token st) {
            idleUnloadWorkerLoop(st);
        });
    }
    m_idleCv.notify_all();
}

namespace {

bool loadPatchedOpenCvCpuNet(
    const std::filesystem::path& modelPath,
    int height,
    int width,
    cv::dnn::Net& targetNet) {
    if (!targetNet.empty()) {
        return true;
    }
    if (modelPath.empty()) {
        return false;
    }
    try {
        std::vector<uint8_t> rawBytes;
        if (!deep_ocr_detail::readFileBytes(modelPath, rawBytes)) {
            return false;
        }
        std::vector<uint8_t> patchedBytes;
        const bool patched = DeepOcrEngine::patchOnnxGraphInputShape(
            rawBytes.data(), rawBytes.size(), {1, 3, height, width}, patchedBytes);
        const auto& src = patched ? patchedBytes : rawBytes;
        targetNet = cv::dnn::readNetFromONNX(reinterpret_cast<const char*>(src.data()), src.size());
        if (targetNet.empty()) {
            return false;
        }
        targetNet.setPreferableBackend(cv::dnn::DNN_BACKEND_OPENCV);
        targetNet.setPreferableTarget(cv::dnn::DNN_TARGET_CPU);
        return true;
    } catch (...) {
        targetNet = cv::dnn::Net{};
        return false;
    }
}

} // namespace

bool DeepOcrEngine::ensureOpenCvClsNetLoadedLocked() {
    return loadPatchedOpenCvCpuNet(
        m_loadedClsModelPath, DeepOcrConstants::kClsImgHeight, DeepOcrConstants::kClsImgWidth, m_clsNet);
}

bool DeepOcrEngine::ensureOpenCvRecLongNetLoadedLocked() {
    return loadPatchedOpenCvCpuNet(
        m_loadedRecModelPath, DeepOcrConstants::kRecImgHeight, DeepOcrConstants::kRecLongBucketWidth, m_recNetLong);
}

void DeepOcrEngine::resetLoadedModelStateLocked() {
    m_modelsLoaded = false;
    m_bucketsPrecompiled = false;
    m_useWinMl = false;
    m_loadedModelDir.clear();
    m_loadedClsModelPath.clear();
    m_loadedRecModelPath.clear();
    m_loadedModelTier.clear();
    m_loadedEngineGen.clear();
    m_loadedComputeBackend.clear();
    m_loadedGpuProbeSignature.clear();
    m_detNet = cv::dnn::Net{};
    m_clsNet = cv::dnn::Net{};
    m_recNetShort = cv::dnn::Net{};
    m_recNetLong = cv::dnn::Net{};
    m_dictKeys.clear();
}

} // namespace tools3000::ocr
