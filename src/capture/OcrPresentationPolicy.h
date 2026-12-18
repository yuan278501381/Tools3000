#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrPresentationPolicy.h — 文字识别 (OCR) 与截图翻译呈现模式单一事实源策略
//
// 职责:
//   1. 彻底解耦「文字识别 / 截图翻译」与「桌面常驻贴图 (PinWindow)」的强绑定；
//   2. 定义 OCR 呈现策略 (workbench / ephemeral / pin / silent_copy)
//      与截图翻译呈现策略 (ephemeral / workbench / pin)；
//   3. 平滑兼容历史配置键 (/ocr/pinLiveTextOnCapture, /ocr/showResultWindow)，
//      默认 OCR 走独立原位工作台 (workbench)，截图翻译走原地无痕浮层 (ephemeral)。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_OCRPRESENTATIONPOLICY_H
#define TOOLS3000_CAPTURE_OCRPRESENTATIONPOLICY_H

#include "core/config/ConfigManager.h"
#include "ocr/OcrEngine.h"

#include <cstdint>
#include <string>
#include <string_view>

namespace tools3000::capture {

enum class OcrCapturePresentation : uint8_t {
    Workbench  = 0,  // 独立原位工作台（默认：支持原位划字/版面还原/左右对照/窗内翻译/一键转贴图，不自动贴图）
    Ephemeral  = 1,  // 原地无痕浮层（独立于贴图池，Esc 秒散，支持 0ms 一键转贴图）
    Pin        = 2,  // 原地生成常驻贴图（经典 Live Text 贴图模式）
    SilentCopy = 3,  // 仅静默识别并复制文本，不弹窗不贴图
};

enum class TranslateCapturePresentation : uint8_t {
    Ephemeral = 0,   // 原地无痕译图浮层（默认：独立于贴图池，Esc 秒散，支持 0ms 一键转贴图）
    Workbench = 1,   // 独立原位工作台（在工作台内呈现原位译图 + 对照文本）
    Pin       = 2,   // 原地生成常驻贴图并执行原位翻译
};

inline constexpr const char* kOcrPresentationConfigKey = "/ocr/capturePresentation";
inline constexpr const char* kTranslatePresentationConfigKey = "/translate/capturePresentation";

inline bool isValidOcrPresentationString(std::string_view value) noexcept {
    return value == "workbench" || value == "ephemeral" || value == "pin" || value == "silent_copy";
}

inline OcrCapturePresentation parseOcrCapturePresentation(std::string_view value) noexcept {
    if (value == "ephemeral") return OcrCapturePresentation::Ephemeral;
    if (value == "pin") return OcrCapturePresentation::Pin;
    if (value == "silent_copy") return OcrCapturePresentation::SilentCopy;
    return OcrCapturePresentation::Workbench;
}

inline const char* ocrCapturePresentationToString(OcrCapturePresentation mode) noexcept {
    switch (mode) {
        case OcrCapturePresentation::Ephemeral: return "ephemeral";
        case OcrCapturePresentation::Pin: return "pin";
        case OcrCapturePresentation::SilentCopy: return "silent_copy";
        case OcrCapturePresentation::Workbench:
        default: return "workbench";
    }
}

inline bool isValidTranslatePresentationString(std::string_view value) noexcept {
    return value == "ephemeral" || value == "workbench" || value == "pin";
}

inline TranslateCapturePresentation parseTranslateCapturePresentation(std::string_view value) noexcept {
    if (value == "workbench") return TranslateCapturePresentation::Workbench;
    if (value == "pin") return TranslateCapturePresentation::Pin;
    return TranslateCapturePresentation::Ephemeral;
}

inline const char* translateCapturePresentationToString(TranslateCapturePresentation mode) noexcept {
    switch (mode) {
        case TranslateCapturePresentation::Workbench: return "workbench";
        case TranslateCapturePresentation::Pin: return "pin";
        case TranslateCapturePresentation::Ephemeral:
        default: return "ephemeral";
    }
}

/// 读取生效的 OCR 识别后呈现模式（优先读取新键 /ocr/capturePresentation；未设置时按历史偏好优雅兼容）
inline OcrCapturePresentation loadOcrCapturePresentation(const tools3000::core::ConfigManager& config) {
    if (config.has(kOcrPresentationConfigKey)) {
        const std::string raw = config.get<std::string>(kOcrPresentationConfigKey, "workbench");
        if (isValidOcrPresentationString(raw)) {
            return parseOcrCapturePresentation(raw);
        }
    }
    // 兼容历史用户显式关闭所有结果窗口的「静默仅复制」习惯
    const bool hasLegacyShow = config.has("/ocr/showResultWindow");
    const bool hasLegacyPin = config.has("/ocr/pinLiveTextOnCapture");
    if (hasLegacyShow && !config.get<bool>("/ocr/showResultWindow", true)) {
        if (hasLegacyPin && config.get<bool>("/ocr/pinLiveTextOnCapture", false)) {
            return OcrCapturePresentation::Pin;
        }
        return OcrCapturePresentation::SilentCopy;
    }
    return OcrCapturePresentation::Workbench;
}

/// 读取生效的截图翻译呈现模式（默认原地无痕浮层，彻底独立于贴图池）
inline TranslateCapturePresentation loadTranslateCapturePresentation(const tools3000::core::ConfigManager& config) {
    if (config.has(kTranslatePresentationConfigKey)) {
        const std::string raw = config.get<std::string>(kTranslatePresentationConfigKey, "ephemeral");
        if (isValidTranslatePresentationString(raw)) {
            return parseTranslateCapturePresentation(raw);
        }
    }
    return TranslateCapturePresentation::Ephemeral;
}

/// 判断本次 OCR 识别结果是否应写入剪贴板（SilentCopy 模式下强制写入，忽略历史 /ocr/copyResult == false，杜绝既不弹窗又不复制的黑洞）
inline constexpr bool shouldCopyOcrResultToClipboard(
    OcrCapturePresentation presentation,
    bool configuredCopyResult) noexcept {
    return presentation == OcrCapturePresentation::SilentCopy || configuredCopyResult;
}

/// 读取生效的 OCR 文本换行处理模式（"preserve" | "smart_merge" | "single_line"，默认 "preserve"）
inline std::string loadOcrLineBreakMode(const tools3000::core::ConfigManager& config) {
    return tools3000::ocr::OcrEngine::normalizeLineBreakMode(
        config.get<std::string>(
            tools3000::ocr::OcrEngine::kLineBreakModeConfigKey,
            tools3000::ocr::OcrEngine::kLineBreakModePreserve));
}

/// 按当前 /ocr/lineBreakMode 格式化待写入剪贴板的 OCR 文本（绝不修改 OcrResult 原位坐标框）
inline std::string formatOcrTextForClipboard(
    const std::string& rawMultiLineUtf8,
    const tools3000::core::ConfigManager& config,
    tools3000::ocr::OcrTextSource source = tools3000::ocr::OcrTextSource::Body,
    const std::vector<tools3000::ocr::OcrResult>* layoutLines = nullptr) {
    return tools3000::ocr::formatOcrTextForClipboardWithSource(
        rawMultiLineUtf8, source, loadOcrLineBreakMode(config), layoutLines);
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_OCRPRESENTATIONPOLICY_H
