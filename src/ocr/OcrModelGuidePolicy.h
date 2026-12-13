#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrModelGuidePolicy.h — 高精度离线 OCR 模型一键引导与自动续接识别纯策略 (SSOT)
//
// 职责 (SRP / 零 HWND / 零引擎依赖，100% 离线可单测):
//   1. 裁决截图 OCR 工作台是否展示「启用高精度离线 OCR」轻量引导胶囊；
//   2. 裁决模型下载完成后是否自动以高精度引擎重新识别当前截图；
//   3. 裁决贴图既有 Windows OCR 缓存在模型就绪后是否失效以无缝升级。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRMODELGUIDEPOLICY_H
#define TOOLS3000_OCR_OCRMODELGUIDEPOLICY_H

#include "ocr/OcrEngine.h"

#include <algorithm>
#include <string_view>
#include <vector>

namespace tools3000::ocr {

struct OcrModelGuidePolicy {
    /// 持久化「暂不提示」开关（用户点击引导胶囊右侧 x 后写入）
    static constexpr const char* kDismissConfigKey = "/ocr/dismissDeepModelGuide";
    /// 一键下载的默认轻量模型档位（约 30 MiB）
    static constexpr const char* kDefaultDownloadTier = "mobile";
    /// 下载进度轮询间隔
    static constexpr unsigned kProgressPollIntervalMs = 250u;

    static constexpr std::string_view kWindowsOcrSourceId = "windows_ocr";

    /// 本次识别是否经由系统 Windows OCR 回退（或识别为空 / 未知来源）
    static bool usedWindowsOcrFallback(const std::vector<OcrEngineSource>& sources) noexcept {
        if (sources.empty()) return true;
        return std::any_of(sources.begin(), sources.end(), [](const OcrEngineSource& s) {
            return !s.isAuxiliary && std::string_view(s.id) == kWindowsOcrSourceId;
        });
    }

    /// 是否展示一键启用高精度离线 OCR 引导胶囊：
    /// - 已安装：绝不打扰；
    /// - 下载进行中：始终展示实时进度（即便此前点过暂不提示，用户已主动发起下载）；
    /// - 已暂不提示：不展示；
    /// - 本次结果来自 Windows OCR 回退或识别为空：展示。
    static bool shouldOfferDeepOcrUpgrade(
        bool deepModelInstalled,
        bool downloading,
        bool dismissed,
        const std::vector<OcrEngineSource>& sources) noexcept {
        if (deepModelInstalled) return false;
        if (downloading) return true;
        if (dismissed) return false;
        return usedWindowsOcrFallback(sources);
    }

    /// 模型下载完成后是否自动以高精度引擎重新识别当前截图
    static constexpr bool shouldAutoRerunAfterDeepOcrReady(
        bool waitingForDownload,
        bool nowInstalled,
        bool hasRerunCallback) noexcept {
        return waitingForDownload && nowInstalled && hasRerunCallback;
    }

    /// 贴图既有识别缓存是否应失效以无缝升级为高精度离线引擎
    static constexpr bool shouldInvalidatePinWindowsOcrCache(
        bool hadCachedResult,
        bool cachedFromWindowsOcr,
        bool deepModelNowInstalled) noexcept {
        return hadCachedResult && cachedFromWindowsOcr && deepModelNowInstalled;
    }

    static constexpr int clampDownloadProgressPercent(int progress) noexcept {
        return progress < 0 ? 0 : (progress > 100 ? 100 : progress);
    }
};

}  // namespace tools3000::ocr

#endif  // TOOLS3000_OCR_OCRMODELGUIDEPOLICY_H
