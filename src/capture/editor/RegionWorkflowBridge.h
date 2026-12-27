#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// RegionWorkflowBridge.h — 框选区域多模态动作流 2.0 执行桥接 (Plugin_Capture)
//
// 核心职责:
//   1. 注册 IPC 处理器 "capture.runRegionWorkflow" 与 "capture.decodeQrImageFile"，
//      严格保持 Plugin_Capture -> Tools3000Core 单向依赖（零反向依赖 ui/）；
//   2. 统一承接「轻量透明直框松手抓屏」与「交互式 region_capture 选区」两条触发源，
//      直接复用 OcrEngine::extractPage / VlmVisionOcr / OcrEngine::detectQrCodes /
//      dispatchTranslatedCapture / PinWindow::create / ClipboardUtils / CaptureHistory
//      以及 ActionPipelineEngine::runTextPipeline，实现真正的图像 -> 文本 -> 输出多步串联。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_REGIONWORKFLOWBRIDGE_H
#define TOOLS3000_CAPTURE_REGIONWORKFLOWBRIDGE_H

#include "capture/core/CaptureHistory.h"
#include "capture/core/ClipboardUtils.h"
#include "capture/editor/OcrPresentationCoordinator.h"
#include "capture/pin/PinWindow.h"
#include "capture/core/ScreenCapture.h"
#include "core/commands/ActionPipelineEngine.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/translate/TranslationService.h"
#include "core/translate/VlmVisionOcr.h"
#include "core/utils/ReapableThreadSlot.h"
#include "core/utils/WinUtils.h"
#include "ocr/OcrEngine.h"

#include <opencv2/core.hpp>
#include <opencv2/imgcodecs.hpp>
#include <shlobj.h>
#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cctype>
#include <cmath>
#include <filesystem>
#include <functional>
#include <optional>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

namespace tools3000::capture {

/// 单一事实源：单意图直达区域动作（框选识字 / 框选译图 / 框选扫码 / 交互式框选动作流等）的松手即交付选项。
/// 彻底关闭原始截图剪贴板、自动落盘与历史污染，开启 autoConfirmOnRelease（按住 Alt 仍可停工具栏微调）。
inline void applyDirectRegionActionCaptureDefaults(CaptureOptions& opts) noexcept {
    opts.copyToClipboard = false;
    opts.saveToFile = false;
    opts.savePath.clear();
    opts.recordHistory = false;
    opts.afterSelectionAction = "copy";
    opts.autoConfirmOnRelease = true;
    opts.suppressFirstRunGuide = true;
}

namespace region_workflow_detail {

using tools3000::capture::applyDirectRegionActionCaptureDefaults;

inline std::string trimAscii(std::string_view s) {
    size_t a = 0;
    while (a < s.size() && std::isspace(static_cast<unsigned char>(s[a]))) ++a;
    size_t b = s.size();
    while (b > a && std::isspace(static_cast<unsigned char>(s[b - 1]))) --b;
    return std::string(s.substr(a, b - a));
}

inline ImageFormat resolveConfiguredImageFormat() {
    const std::string raw = tools3000::core::ConfigManager::instance().get<std::string>("/capture/format", "png");
    if (raw == "jpg" || raw == "jpeg") return ImageFormat::JPEG;
    if (raw == "webp") return ImageFormat::WebP;
    if (raw == "bmp") return ImageFormat::BMP;
    return ImageFormat::PNG;
}

inline int resolveConfiguredImageQuality() {
    return std::clamp(
        tools3000::core::ConfigManager::instance().get<int>("/capture/quality", 90),
        1,
        100);
}

inline std::string saveTextOutputToFile(const std::string& utf8Text) {
    std::filesystem::path baseDir = resolveConfiguredCaptureSaveDirectory();
    if (baseDir.empty()) {
        PWSTR docsPath = nullptr;
        if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_Documents, 0, nullptr, &docsPath)) && docsPath) {
            baseDir = std::filesystem::path(docsPath) / L"Tools3000";
            CoTaskMemFree(docsPath);
        } else {
            baseDir = tools3000::core::WinUtils::getAppDataDirectory() / L"Exports";
        }
    }
    std::error_code ec;
    std::filesystem::create_directories(baseDir, ec);
    const std::wstring fileName = buildTimestampedCaptureFileName(L"Tools3000_Workflow", L"txt");
    const std::filesystem::path fullPath = baseDir / fileName;
    if (!tools3000::core::WinUtils::atomicWriteFileWithFlush(fullPath.wstring(), utf8Text)) {
        return {};
    }
    return tools3000::core::WinUtils::pathToUtf8(fullPath);
}

inline bool isVisionStepName(std::string_view step) noexcept {
    return step == "ocr" || step == "ocr_extract" || step == "ocr_vlm" ||
           step == "image_translate" || step == "qr_decode" ||
           step == "image_copy" || step == "image_save";
}

/// 构造交互式框选多模态动作流的标准化截图选项（SSOT：松手即交付，Alt 停工具栏微调，不污染剪贴板与历史）
inline CaptureOptions buildInteractiveRegionWorkflowCaptureOptions() {
    CaptureOptions opts{};
    applyDirectRegionActionCaptureDefaults(opts);
    opts.autoDetectWindow = true;
    opts.showShortcutHints = tools3000::core::ConfigManager::instance().get<bool>(
        "/capture/showShortcutHints", true);
    return opts;
}

/// 从 capture.runRegionWorkflow 参数中解析精确屏幕物理矩形（同时兼容顶层 x/y/width/height 与嵌套 regionRect）
inline CaptureRegion resolveRegionRectFromParams(const nlohmann::json& params) noexcept {
    CaptureRegion region{0, 0, 0, 0};
    if (!params.is_object()) return region;
    auto intField = [](const nlohmann::json& obj, const char* key, int fallback) noexcept -> int {
        auto it = obj.find(key);
        if (it != obj.end() && it->is_number_integer()) {
            return it->get<int>();
        }
        return fallback;
    };
    region.x = intField(params, "x", 0);
    region.y = intField(params, "y", 0);
    region.width = intField(params, "width", 0);
    region.height = intField(params, "height", 0);
    if (region.width <= 0 || region.height <= 0) {
        auto rrIt = params.find("regionRect");
        if (rrIt != params.end() && rrIt->is_object()) {
            const auto& rr = *rrIt;
            if (rr.contains("width") && rr.contains("height")) {
                region.x = intField(rr, "x", intField(rr, "left", 0));
                region.y = intField(rr, "y", intField(rr, "top", 0));
                region.width = intField(rr, "width", 0);
                region.height = intField(rr, "height", 0);
            } else if (rr.contains("left") && rr.contains("top") &&
                       rr.contains("right") && rr.contains("bottom")) {
                region.x = intField(rr, "left", 0);
                region.y = intField(rr, "top", 0);
                region.width = intField(rr, "right", 0) - region.x;
                region.height = intField(rr, "bottom", 0) - region.y;
            }
        }
    }
    return region;
}

/// 判定交互式框选动作流在后台执行前是否应弹出轻柔识别进度提示：
/// - 静默输出与原位译图（自带浮层进度 HUD）不重复弹提示；
/// - 纯即时图像复制/保存或本地扫码（毫秒级完成）无需过程提示；
/// - 含 OCR / VLM 识图或会隐式触发 OCR 的文本变换/翻译/外部脚本步骤时给出即时进度反馈。
inline bool shouldEmitRegionWorkflowProgressToast(
    const tools3000::core::WorkflowDefinition& wf) noexcept {
    if (wf.outputAction == "silent" || wf.id == "preset.capture_translate") {
        return false;
    }
    bool needsAsyncRecognitionOrPipeline = false;
    for (const auto& step : wf.steps) {
        if (step == "image_translate") {
            return false;
        }
        if (step == "ocr" || step == "ocr_extract" || step == "ocr_vlm" ||
            !isVisionStepName(step)) {
            needsAsyncRecognitionOrPipeline = true;
        }
    }
    return needsAsyncRecognitionOrPipeline;
}

inline void publishFriendlyWorkflowErrorToast(const std::string& errorCode) {
    std::wstring msg;
    if (errorCode == "ocr_empty") {
        msg = tools3000::core::UiI18n::trW(
            L"未在框选区域中识别到有效文字",
            L"No readable text detected in the selected region");
    } else if (errorCode == "qr_not_found") {
        msg = tools3000::core::UiI18n::trW(
            L"未在框选区域中检测到二维码或条码",
            L"No QR code or barcode detected in the selected region");
    } else if (errorCode == "vlm_model_required" || errorCode == "missing_api_key") {
        msg = tools3000::core::UiI18n::trW(
            L"请先在翻译或 OCR 设置中配置多模态视觉模型后再使用 AI 识图",
            L"Configure a vision-capable multimodal model first to use AI VLM OCR");
    } else if (errorCode == "invalid_json") {
        msg = tools3000::core::UiI18n::trW(
            L"输入内容不是合法的 JSON 格式",
            L"Input content is not valid JSON");
    } else if (errorCode == "invalid_timestamp") {
        msg = tools3000::core::UiI18n::trW(
            L"无法识别为有效的 Unix 时间戳或日期时间",
            L"Input is not a valid Unix timestamp or date-time string");
    } else if (errorCode == "regex_pattern_empty" || errorCode.rfind("regex_error", 0) == 0) {
        msg = tools3000::core::UiI18n::trW(
            L"正则表达式模式为空或语法无效",
            L"Regular expression pattern is empty or invalid");
    } else {
        msg = tools3000::core::UiI18n::trW(
            L"框选动作流执行未产生有效结果",
            L"Region workflow produced no valid output");
    }
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{std::move(msg)});
}

inline tools3000::core::WorkflowDefinition resolveWorkflowFromParams(const nlohmann::json& params) {
    tools3000::core::WorkflowDefinition wf{};
    wf.inputSource = "region_capture";
    wf.outputAction = "copy_clipboard";
    wf.targetLang = "auto";

    if (!params.is_object()) return wf;

    const std::string workflowId = params.value("workflowId", std::string{});
    if (!workflowId.empty()) {
        (void)tools3000::core::ActionPipelineEngine::instance().findWorkflowById(workflowId, wf);
        if (wf.id.empty()) {
            wf.id = workflowId;
        }
    }
    if (params.contains("steps") && params["steps"].is_array()) {
        wf.steps.clear();
        for (const auto& s : params["steps"]) {
            if (s.is_string() && !s.get<std::string>().empty()) {
                wf.steps.push_back(s.get<std::string>());
            }
        }
    }
    if (params.contains("outputAction") && params["outputAction"].is_string()) {
        wf.outputAction = params["outputAction"].get<std::string>();
    } else if (params.contains("output") && params["output"].is_string()) {
        wf.outputAction = params["output"].get<std::string>();
    }
    if (params.contains("targetLang") && params["targetLang"].is_string()) {
        wf.targetLang = params["targetLang"].get<std::string>();
    }
    if (params.contains("stepPattern") && params["stepPattern"].is_string()) {
        wf.stepPattern = params["stepPattern"].get<std::string>();
    }
    if (params.contains("stepReplacement") && params["stepReplacement"].is_string()) {
        wf.stepReplacement = params["stepReplacement"].get<std::string>();
    }
    if (params.contains("luaScript") && params["luaScript"].is_string()) {
        wf.luaScript = params["luaScript"].get<std::string>();
    }
    if (params.contains("externalScript") && params["externalScript"].is_object()) {
        wf.externalScript = tools3000::core::externalScriptSpecFromJson(params["externalScript"]);
    }
    if (params.contains("externalInterpreterPath") && params["externalInterpreterPath"].is_string()) {
        const std::string p = trimAscii(params["externalInterpreterPath"].get<std::string>());
        wf.externalInterpreterPath = p;
        if (!p.empty()) {
            wf.externalScript.externalInterpreterPath = p;
            if (trimAscii(wf.externalScript.interpreterPath).empty()) {
                wf.externalScript.interpreterPath = p;
            }
        }
    }
    return wf;
}

inline nlohmann::json deliverRegionTextOutput(
    const tools3000::core::WorkflowDefinition& wf,
    const std::string& text,
    const CaptureRegion& region) {
    const std::string& outAction = wf.outputAction;

    if (outAction == "silent") {
        return {{"success", true}, {"outputKind", "text"}, {"text", text}};
    }

    if (outAction == "open_translator") {
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ActionOpenTranslatorEvent{text, true});
        return {{"success", true}, {"outputKind", "text"}, {"text", text}};
    }

    if (outAction == "popup_translate") {
        auto& bridge = tools3000::core::MessageBridge::instance();
        if (bridge.hasHandler("superpanel.showQuickTranslate")) {
            (void)bridge.invokeHandler("superpanel.showQuickTranslate", nlohmann::json{
                {"text", text},
                {"x", region.x + region.width / 2},
                {"y", region.y + region.height / 2},
                {"targetLang", wf.targetLang},
            });
        } else {
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionOpenTranslatorEvent{text, true});
        }
        return {{"success", true}, {"outputKind", "text"}, {"text", text}};
    }

    if (outAction == "pin_clipboard") {
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ActionPinTextEvent{text});
        return {{"success", true}, {"outputKind", "text"}, {"text", text}};
    }

    if (outAction == "send_to_todo") {
        tools3000::core::ActionAddTodoEvent ev;
        const bool truncated = text.size() > 120;
        ev.title = truncated ? tools3000::core::WinUtils::truncateUtf8Head(text, 120) : text;
        ev.note = truncated ? text : std::string{};
        tools3000::core::EventBus::instance().publish(ev);
        return {{"success", true}, {"outputKind", "text"}, {"text", text}};
    }

    if (outAction == "web_search") {
        const std::wstring url = tools3000::core::buildWebSearchUrl(
            tools3000::core::WinUtils::utf8ToWstring(text));
        if (!url.empty()) {
            (void)tools3000::core::WinUtils::openUrl(url);
        }
        return {{"success", true}, {"outputKind", "text"}, {"text", text}};
    }

    if (outAction == "save_file") {
        const std::string savedPath = saveTextOutputToFile(text);
        if (savedPath.empty()) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(
                    L"动作流输出文本保存失败",
                    L"Failed to save workflow output to file")});
            return {{"success", false}, {"error", "save_file_failed"}};
        }
        const std::wstring fileNameW = tools3000::core::WinUtils::utf8ToPath(savedPath).filename().wstring();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trFmtW(
                L"已保存动作流结果至 {0}",
                L"Saved workflow output to {0}",
                {fileNameW})});
        return {{"success", true}, {"outputKind", "text"}, {"text", text}, {"savedPath", savedPath}};
    }

    if (outAction == "toast") {
        std::string preview = tools3000::core::WinUtils::truncateUtf8Head(trimAscii(text), 160);
        if (text.size() > preview.size()) {
            preview += "...";
        }
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ShowToastEvent{tools3000::core::WinUtils::utf8ToWstring(preview)});
        return {{"success", true}, {"outputKind", "text"}, {"text", text}};
    }

    // copy_clipboard 及 replace_inplace（框选源无焦点文本可原位替换，安全落盘至剪贴板）
    (void)tools3000::core::WinUtils::copyToClipboard(text);
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
        tools3000::core::UiI18n::trW(
            L"已执行动作流并复制到剪贴板",
            L"Action workflow completed and copied to clipboard")});
    return {{"success", true}, {"outputKind", "text"}, {"text", text}};
}

}  // namespace region_workflow_detail

/// 区域直达多模态动作流语义类型（供 C++ 模块直调复用 executeRegionWorkflowOnMat）
enum class RegionWorkflowKind {
    OcrCopy = 0,       // 离线 OCR 识别并静默复制到剪贴板（含字数轻柔 Toast）
    OcrTranslate = 1,  // 区域原位译图
    QrDecodeCopy = 2,  // 二维码/条码解码并复制
};

/// 统计 UTF-8 文本有效非空白字符数（按 Unicode 码点计数，跳过 ASCII 空白与全角空格 U+3000）
inline size_t countUtf8NonWhitespaceCodePoints(std::string_view utf8) noexcept {
    size_t count = 0;
    size_t i = 0;
    while (i < utf8.size()) {
        const unsigned char b = static_cast<unsigned char>(utf8[i]);
        if (b < 0x80) {
            if (!std::isspace(b)) {
                ++count;
            }
            ++i;
            continue;
        }
        // 全角空格 U+3000 (E3 80 80) 视为视觉空白，不计入有效字数
        if (b == 0xE3 && i + 2 < utf8.size() &&
            static_cast<unsigned char>(utf8[i + 1]) == 0x80 &&
            static_cast<unsigned char>(utf8[i + 2]) == 0x80) {
            i += 3;
            continue;
        }
        // 非连续字节 (10xxxxxx) 均代表一个 Unicode 码点起点
        if ((b & 0xC0) != 0x80) {
            ++count;
        }
        ++i;
    }
    return count;
}

/// 按语义类型构造标准化的区域动作流定义（单一事实源）
inline tools3000::core::WorkflowDefinition makeRegionWorkflowDefinition(RegionWorkflowKind kind) {
    tools3000::core::WorkflowDefinition wf{};
    wf.inputSource = "region_capture";
    wf.targetLang = "auto";
    switch (kind) {
        case RegionWorkflowKind::OcrCopy:
            wf.id = "gesture.spatial_ocr_copy";
            wf.steps = {"ocr"};
            wf.outputAction = "copy_clipboard";
            break;
        case RegionWorkflowKind::OcrTranslate:
            wf.id = "preset.capture_translate";
            wf.steps = {"image_translate"};
            wf.outputAction = "popup_translate";
            break;
        case RegionWorkflowKind::QrDecodeCopy:
            wf.id = "gesture.spatial_qr_copy";
            wf.steps = {"qr_decode"};
            wf.outputAction = "copy_clipboard";
            break;
    }
    return wf;
}

/// 对已截取的选区图像执行完整多模态动作流（图像步骤 + 任意后续文本步骤 + 输出动作）
inline nlohmann::json executeRegionWorkflowOnMat(
    const cv::Mat& capturedImage,
    const CaptureRegion& region,
    const tools3000::core::WorkflowDefinition& wf) {
    if (capturedImage.empty()) {
        return {{"success", false}, {"error", "empty_image"}};
    }

    const bool silentMode = (wf.outputAction == "silent");
    bool pushedHistory = false;
    auto pushHistoryOnce = [&](const std::string& savedPath = {}) {
        if (pushedHistory) return;
        CaptureHistory::instance().push(capturedImage, region, savedPath);
        pushedHistory = true;
    };

    bool didImageCopy = false;
    bool didImageSave = false;
    bool didImageTranslate = false;
    std::string savedImagePath;

    bool hasText = false;
    std::string currentText;

    auto ensureOcrExtracted = [&]() -> bool {
        if (hasText) return true;
        auto page = tools3000::ocr::OcrEngine::instance().extractPage(capturedImage);
        auto fullText = tools3000::ocr::collectOcrPageText(page.lines, page.qrCodes);
        if (region_workflow_detail::trimAscii(fullText.text).empty()) {
            return false;
        }
        currentText = std::move(fullText.text);
        hasText = true;
        return true;
    };

    // 内置原位译图预设保持原位覆盖译图体验（若额外含 image_save/image_copy 也会顺带执行）
    if (wf.id == "preset.capture_translate") {
        cv::Mat imgCopy = capturedImage.clone();
        tools3000::core::MainThreadDispatcher::instance().post([region, imgCopy = std::move(imgCopy)]() {
            dispatchTranslatedCapture(region, imgCopy);
        });
        return {{"success", true}, {"outputKind", "image"}, {"mode", "image_translate"}};
    }

    // 顺序遍历全部步骤：视觉步骤产出文本或执行图像动作，文本步骤实时接入 ActionPipelineEngine::runTextPipeline
    size_t idx = 0;
    while (idx < wf.steps.size()) {
        const std::string& step = wf.steps[idx];
        if (step == "image_copy") {
            (void)ClipboardUtils::copyImageToClipboard(capturedImage, L"", nullptr, &region);
            pushHistoryOnce();
            didImageCopy = true;
            ++idx;
            continue;
        }
        if (step == "image_save") {
            savedImagePath = ScreenCapture::instance().saveCapturedImage(
                capturedImage,
                region_workflow_detail::resolveConfiguredImageFormat(),
                region_workflow_detail::resolveConfiguredImageQuality());
            pushHistoryOnce(savedImagePath);
            didImageSave = !savedImagePath.empty();
            ++idx;
            continue;
        }
        if (step == "image_translate") {
            cv::Mat imgCopy = capturedImage.clone();
            tools3000::core::MainThreadDispatcher::instance().post([region, imgCopy = std::move(imgCopy)]() {
                dispatchTranslatedCapture(region, imgCopy);
            });
            didImageTranslate = true;
            ++idx;
            continue;
        }
        if (step == "ocr" || step == "ocr_extract") {
            auto page = tools3000::ocr::OcrEngine::instance().extractPage(capturedImage);
            auto fullText = tools3000::ocr::collectOcrPageText(page.lines, page.qrCodes);
            if (region_workflow_detail::trimAscii(fullText.text).empty()) {
                if (!silentMode) region_workflow_detail::publishFriendlyWorkflowErrorToast("ocr_empty");
                return {{"success", false}, {"error", "ocr_empty"}};
            }
            currentText = std::move(fullText.text);
            hasText = true;
            ++idx;
            continue;
        }
        if (step == "ocr_vlm") {
            std::string recognized;
            std::string errCode;
            const auto customCfg = tools3000::ocr::OcrEngine::loadCustomVlmConfig(true);
            if (customCfg.enabled && tools3000::ocr::OcrEngine::isCustomVlmConfigReady(customCfg)) {
                const auto vlmRes = tools3000::ocr::OcrEngine::recognizeWithCustomVlm(capturedImage, customCfg);
                if (vlmRes.success && !region_workflow_detail::trimAscii(vlmRes.rawText).empty()) {
                    recognized = vlmRes.rawText;
                } else {
                    errCode = vlmRes.errorCode.empty() ? "vlm_failed" : vlmRes.errorCode;
                }
            } else {
                std::vector<uint8_t> pngBuf;
                if (cv::imencode(".png", capturedImage, pngBuf) && !pngBuf.empty()) {
                    const std::string b64 = tools3000::core::WinUtils::base64Encode(pngBuf);
                    const auto settings = tools3000::core::translate::TranslationService::instance().loadSettings();
                    const auto vlmRes = tools3000::core::translate::VlmVisionOcr::recognizePngBase64(
                        b64, settings, tools3000::core::translate::VlmOcrMode::General);
                    if (vlmRes.success && !region_workflow_detail::trimAscii(vlmRes.text).empty()) {
                        recognized = vlmRes.text;
                    } else {
                        errCode = vlmRes.errorCode.empty() ? "vlm_model_required" : vlmRes.errorCode;
                    }
                } else {
                    errCode = "encode_failed";
                }
            }
            if (recognized.empty()) {
                if (!silentMode) region_workflow_detail::publishFriendlyWorkflowErrorToast(errCode);
                return {{"success", false}, {"error", errCode}};
            }
            currentText = std::move(recognized);
            hasText = true;
            ++idx;
            continue;
        }
        if (step == "qr_decode") {
            const auto qrs = tools3000::ocr::OcrEngine::detectQrCodes(capturedImage);
            std::string joined;
            for (const auto& q : qrs) {
                const std::string t = region_workflow_detail::trimAscii(q.text);
                if (t.empty()) continue;
                if (!joined.empty()) joined.push_back('\n');
                joined += t;
            }
            if (joined.empty()) {
                if (!silentMode) region_workflow_detail::publishFriendlyWorkflowErrorToast("qr_not_found");
                return {{"success", false}, {"error", "qr_not_found"}};
            }
            currentText = std::move(joined);
            hasText = true;
            ++idx;
            continue;
        }

        // 连续收集所有非视觉文本步骤，交给 ActionPipelineEngine::runTextPipeline 统一顺序执行
        if (!hasText) {
            if (!ensureOcrExtracted()) {
                if (!silentMode) region_workflow_detail::publishFriendlyWorkflowErrorToast("ocr_empty");
                return {{"success", false}, {"error", "ocr_empty"}};
            }
        }
        tools3000::core::WorkflowDefinition textStage = wf;
        textStage.steps.clear();
        while (idx < wf.steps.size() && !region_workflow_detail::isVisionStepName(wf.steps[idx])) {
            textStage.steps.push_back(wf.steps[idx]);
            ++idx;
        }
        const auto textRes = tools3000::core::ActionPipelineEngine::instance().runTextPipeline(textStage, currentText);
        if (!textRes.success) {
            if (!silentMode) region_workflow_detail::publishFriendlyWorkflowErrorToast(textRes.error);
            return {{"success", false}, {"error", textRes.error}};
        }
        currentText = textRes.output;
        hasText = true;
    }

    // 文本结果交付
    if (hasText) {
        return region_workflow_detail::deliverRegionTextOutput(wf, currentText, region);
    }

    // 纯图像输出交付
    if (didImageTranslate) {
        return {{"success", true}, {"outputKind", "image"}, {"mode", "image_translate"}, {"savedPath", savedImagePath}};
    }
    if (wf.outputAction == "pin_clipboard") {
        pushHistoryOnce(savedImagePath);
        cv::Mat imgCopy = capturedImage.clone();
        tools3000::core::MainThreadDispatcher::instance().post([region, imgCopy = std::move(imgCopy)]() {
            const POINT spawn = PinWindow::calculateSmartSpawnPosition(
                imgCopy.cols, imgCopy.rows, nullptr, &region, 0, 0);
            (void)PinWindow::create(imgCopy, spawn.x, spawn.y);
        });
        return {{"success", true}, {"outputKind", "image"}, {"mode", "pin_clipboard"}, {"savedPath", savedImagePath}};
    }
    if (wf.outputAction == "popup_translate") {
        cv::Mat imgCopy = capturedImage.clone();
        tools3000::core::MainThreadDispatcher::instance().post([region, imgCopy = std::move(imgCopy)]() {
            dispatchTranslatedCapture(region, imgCopy);
        });
        return {{"success", true}, {"outputKind", "image"}, {"mode", "image_translate"}};
    }
    if (wf.outputAction == "save_file" && !didImageSave) {
        savedImagePath = ScreenCapture::instance().saveCapturedImage(
            capturedImage,
            region_workflow_detail::resolveConfiguredImageFormat(),
            region_workflow_detail::resolveConfiguredImageQuality());
        pushHistoryOnce(savedImagePath);
        didImageSave = !savedImagePath.empty();
    }
    if ((wf.outputAction == "copy_clipboard" || (!didImageCopy && !didImageSave)) && !didImageCopy) {
        (void)ClipboardUtils::copyImageToClipboard(capturedImage, L"", nullptr, &region);
        pushHistoryOnce(savedImagePath);
        didImageCopy = true;
    }

    if (!silentMode) {
        if (didImageSave && didImageCopy) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(
                    L"选区图像已保存并复制到剪贴板",
                    L"Region image saved and copied to clipboard")});
        } else if (didImageSave) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(
                    L"选区图像已保存至截图目录",
                    L"Region image saved to screenshots folder")});
        } else if (didImageCopy) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(
                    L"选区图像已复制到剪贴板",
                    L"Region image copied to clipboard")});
        }
    }

    return {
        {"success", true},
        {"outputKind", "image"},
        {"copied", didImageCopy},
        {"savedPath", savedImagePath},
    };
}

/// C++ 直调重载：按 RegionWorkflowKind 复用 executeRegionWorkflowOnMat 执行区域多模态动作流
/// - RegionWorkflowKind::OcrCopy：零黑幕静默识别并带剪贴板防覆写保护写入剪贴板，发送含字数的轻柔 Toast
inline nlohmann::json executeRegionWorkflowOnMat(
    const cv::Mat& capturedImage,
    const CaptureRegion& region,
    RegionWorkflowKind kind,
    DWORD expectedClipboardSeq = 0) {
    if (kind != RegionWorkflowKind::OcrCopy) {
        return executeRegionWorkflowOnMat(capturedImage, region, makeRegionWorkflowDefinition(kind));
    }

    auto wf = makeRegionWorkflowDefinition(RegionWorkflowKind::OcrCopy);
    wf.outputAction = "silent";
    auto res = executeRegionWorkflowOnMat(capturedImage, region, wf);

    if (!res.value("success", false)) {
        const std::string err = res.value("error", std::string{});
        std::wstring msg = (err == "ocr_empty")
            ? tools3000::core::UiI18n::trW(L"未在画框区域内识别到文字", L"No text recognized in the drawn region")
            : tools3000::core::UiI18n::trW(L"无感 OCR 识别失败", L"Silent OCR recognition failed");
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{std::move(msg)});
        return res;
    }

    const std::string text = res.value("text", std::string{});
    const size_t charCount = countUtf8NonWhitespaceCodePoints(text);
    const DWORD nowClipSeq = GetClipboardSequenceNumber();
    const bool clipUnchanged = (expectedClipboardSeq == 0 || nowClipSeq == expectedClipboardSeq);
    bool copied = false;
    if (clipUnchanged) {
        copied = tools3000::core::WinUtils::copyToClipboard(text);
    } else {
        LOG_INFO("RegionWorkflowBridge: skipped late silent OCR clipboard overwrite (startSeq={}, nowSeq={})",
                 expectedClipboardSeq, nowClipSeq);
    }

    std::wstring toastMsg;
    if (copied) {
        toastMsg = tools3000::core::trFmtW(L"已识别并复制 {0} 字", L"Recognized and copied {0} chars", {std::to_wstring(charCount)});
    } else if (!clipUnchanged) {
        toastMsg = tools3000::core::trFmtW(L"已识别 {0} 字（剪贴板已更新，未覆盖）", L"Recognized {0} chars (clipboard changed; skipped overwrite)", {std::to_wstring(charCount)});
    } else {
        toastMsg = tools3000::core::trFmtW(L"已识别 {0} 字，但写入剪贴板失败", L"Recognized {0} chars, but clipboard copy failed", {std::to_wstring(charCount)});
    }
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{std::move(toastMsg)});

    res["copied"] = copied;
    res["charCount"] = charCount;
    return res;
}

/// 获取当前物理虚拟桌面包围盒 RECT（完整支持多显示器负坐标）
inline RECT getVirtualScreenBoundsRect() noexcept {
    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    return RECT{vx, vy, vx + vw, vy + vh};
}

/// 解析手势空间选区生效的物理 DPI 缩放因子（优先采信手势侧采集的合法 DPI，缺失时按目标显示器实测）
inline double resolveSpatialDpiScaleForRect(const RECT& bounds, double hintScale) noexcept {
    if (std::isfinite(hintScale) && hintScale >= 1.0 && hintScale <= 4.0) {
        return hintScale;
    }
    if (HMONITOR hMon = MonitorFromRect(&bounds, MONITOR_DEFAULTTONEAREST)) {
        const float scale = tools3000::core::WinUtils::getUiScaleForMonitor(hMon);
        if (std::isfinite(scale) && scale >= 1.0f) {
            return std::clamp(static_cast<double>(scale), 1.0, 4.0);
        }
    }
    return 1.0;
}

/// 将 ActionTriggerScreenshotEvent 中的可选手势画框选区安全套用到 CaptureOptions（无效或过小时静默保持普通自由框选）
inline bool applyGestureSpatialBoundsToCaptureOptions(
    CaptureOptions& opts,
    const tools3000::core::ActionTriggerScreenshotEvent& ev) noexcept {
    if (!ev.initialRegion.has_value()) {
        return false;
    }
    const double dpiScale = resolveSpatialDpiScaleForRect(*ev.initialRegion, ev.dpiScale);
    const auto normalized = tools3000::core::normalizeSpatialCaptureRect(
        *ev.initialRegion,
        getVirtualScreenBoundsRect(),
        dpiScale,
        tools3000::core::kDefaultGestureSpatialMinEdgeDp,
        tools3000::core::kDefaultGestureSpatialScreenshotPaddingDp);
    if (!normalized.has_value()) {
        LOG_INFO("RegionWorkflowBridge: screenshot spatial bounds too small or invalid; falling back to free selection");
        return false;
    }
    opts.hasInitialRegion = true;
    opts.initialRegion = *normalized;
    opts.initialRegionName = ev.initialRegionName;
    opts.afterSelectionAction = "toolbar";
    opts.suppressFirstRunGuide = true;
    return true;
}

/// 无感画框 OCR 并自动复制：同步清屏后无黑幕直抓该矩形并投递至共享后台 OCR 工作线程；
/// 轨迹过小/缺失/抓屏失败时平滑降级为交互式一步框选 OCR 并复制。
inline void dispatchSilentGestureBoundsOcrCopy(
    std::optional<RECT> rawBounds,
    double dpiScaleHint,
    bool autoBypassFullscreen,
    std::atomic<uint64_t>& ocrTaskGeneration,
    std::atomic<bool>& ocrRunning,
    tools3000::core::ReapableThreadSlot& ocrWorker,
    std::function<void()> fallbackInteractiveSilentCopy,
    std::function<void()> onCompletedTrimMemory) {
    if (autoBypassFullscreen) {
        HWND fg = GetForegroundWindow();
        if (fg && tools3000::core::WinUtils::shouldBypassCaptureForWindow(fg)) {
            return;
        }
    } else {
        HWND fg = GetForegroundWindow();
        if (fg && tools3000::core::WinUtils::isWindowGloballyExcluded(fg)) {
            return;
        }
    }

    std::optional<RECT> normalizedRect;
    if (rawBounds.has_value()) {
        const double dpiScale = resolveSpatialDpiScaleForRect(*rawBounds, dpiScaleHint);
        normalizedRect = tools3000::core::normalizeSpatialCaptureRect(
            *rawBounds,
            getVirtualScreenBoundsRect(),
            dpiScale,
            tools3000::core::kDefaultGestureSpatialMinEdgeDp,
            tools3000::core::kDefaultGestureSpatialOcrPaddingDp);
    }

    if (!normalizedRect.has_value()) {
        LOG_INFO("RegionWorkflowBridge: gesture spatial bounds unavailable or too small; falling back to interactive silent-copy OCR");
        if (fallbackInteractiveSilentCopy) fallbackInteractiveSilentCopy();
        return;
    }

    if (!tools3000::ocr::OcrEngine::instance().isAvailable()) {
        const bool isZh = tools3000::core::isUiLanguageChinese();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"未找到 OCR 语言包", L"No OCR language pack installed")});
        return;
    }

    const CaptureRegion region{
        normalizedRect->left,
        normalizedRect->top,
        normalizedRect->right - normalizedRect->left,
        normalizedRect->bottom - normalizedRect->top
    };
    if (!region.isValid()) {
        if (fallbackInteractiveSilentCopy) fallbackInteractiveSilentCopy();
        return;
    }

    cv::Mat captured;
    CaptureOptions capOpts{};
    capOpts.copyToClipboard = false;
    capOpts.saveToFile = false;
    capOpts.recordHistory = false;
    capOpts.includeCursor = false;
    capOpts.onImageCaptured = [&captured](const cv::Mat& img, const CaptureRegion&) {
        if (!img.empty()) {
            captured = img.clone();
        }
    };
    (void)ScreenCapture::instance().captureRegion(region, capOpts);
    if (captured.empty()) {
        LOG_WARN("RegionWorkflowBridge: silent gesture-bounds capture failed ({}x{} at {},{}); falling back to interactive silent-copy OCR",
                 region.width, region.height, region.x, region.y);
        if (fallbackInteractiveSilentCopy) fallbackInteractiveSilentCopy();
        return;
    }

    LOG_INFO("RegionWorkflowBridge: silent gesture-bounds OCR triggered ({}x{} at {},{})",
             region.width, region.height, region.x, region.y);

    const uint64_t myGen = ocrTaskGeneration.fetch_add(1, std::memory_order_acq_rel) + 1;
    ocrRunning.store(true, std::memory_order_release);
    const DWORD startClipSeq = GetClipboardSequenceNumber();
    ocrWorker.startChained([img = std::move(captured), region, myGen, startClipSeq,
                            &ocrTaskGeneration, &ocrRunning,
                            trimMem = std::move(onCompletedTrimMemory)]() mutable {
        if (ocrTaskGeneration.load(std::memory_order_acquire) != myGen) {
            return;
        }
        try {
            (void)executeRegionWorkflowOnMat(img, region, RegionWorkflowKind::OcrCopy, startClipSeq);
        } catch (const std::exception& e) {
            LOG_ERROR("RegionWorkflowBridge: silent gesture-bounds OCR worker exception: {}", e.what());
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(L"无感 OCR 识别失败", L"Silent OCR recognition failed")});
        } catch (...) {
            LOG_ERROR("RegionWorkflowBridge: silent gesture-bounds OCR worker unknown exception");
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(L"无感 OCR 识别失败", L"Silent OCR recognition failed")});
        }
        if (trimMem) {
            trimMem();
        }
        if (ocrTaskGeneration.load(std::memory_order_acquire) == myGen) {
            ocrRunning.store(false, std::memory_order_release);
        }
    });
}

/// 统一注册 Issue #445 空间手势截屏/无感 OCR 内置命令处理器与 EventBus 订阅（供 Plugin_Capture 初始化复用）
inline tools3000::core::SubscriptionId registerGestureSpatialCaptureHandlers(
    tools3000::core::EventBus& bus,
    std::function<void(tools3000::core::MainThreadDispatcher::Task)> runOnUiThread,
    std::function<void(std::optional<RECT>, double)> onSilentRegionOcrCopy) {
    auto& cmdBus = tools3000::core::BuiltinCommandBus::instance();
    cmdBus.registerContextHandler(
        tools3000::core::BuiltinCommand::TakeScreenshotFromGestureBounds,
        [](const tools3000::core::CommandExecutionContext& ctx) {
            tools3000::core::ActionTriggerScreenshotEvent ev{};
            ev.initialRegion = ctx.spatialBounds;
            ev.dpiScale = ctx.spatialDpiScale;
            if (ctx.spatialBounds.has_value()) {
                ev.initialRegionName = tools3000::core::UiI18n::trUtf8("手势画框选区", "Gesture Drawn Region");
            }
            tools3000::core::EventBus::instance().publish(ev);
        });
    cmdBus.registerContextHandler(
        tools3000::core::BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds,
        [](const tools3000::core::CommandExecutionContext& ctx) {
            tools3000::core::ActionTriggerRegionOcrSilentCopyEvent ev{};
            ev.initialRegion = ctx.spatialBounds;
            ev.dpiScale = ctx.spatialDpiScale;
            tools3000::core::EventBus::instance().publish(ev);
        });
    return bus.subscribe<tools3000::core::ActionTriggerRegionOcrSilentCopyEvent>(
        [runOnUi = std::move(runOnUiThread),
         onOcr = std::move(onSilentRegionOcrCopy)](const tools3000::core::ActionTriggerRegionOcrSilentCopyEvent& ev) {
            runOnUi([onOcr, region = ev.initialRegion, dpi = ev.dpiScale]() {
                if (onOcr) onOcr(region, dpi);
            });
        });
}

/// 对称注销 Issue #445 空间手势内置命令处理器与 EventBus 订阅（卸载零连坐）
inline void unregisterGestureSpatialCaptureHandlers(
    tools3000::core::EventBus& bus,
    tools3000::core::SubscriptionId& regionOcrSilentCopySub) {
    auto& cmdBus = tools3000::core::BuiltinCommandBus::instance();
    cmdBus.unregisterHandler(tools3000::core::BuiltinCommand::TakeScreenshotFromGestureBounds);
    cmdBus.unregisterHandler(tools3000::core::BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds);
    bus.unsubscribeAndWait(regionOcrSilentCopySub);
    regionOcrSilentCopySub = 0;
}

/// 在 Plugin_Capture::initialize() 中一键注册动作流区域桥接处理器（卸载时由 capture. 前缀自动清理）
inline void registerRegionWorkflowHandlers(tools3000::core::MessageBridge& mb) {
    mb.registerHandler("capture.runRegionWorkflow", [](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid_params"}};
        }

        const auto wf = region_workflow_detail::resolveWorkflowFromParams(params);
        const bool interactive = params.value("interactive", false);
        CaptureRegion region = region_workflow_detail::resolveRegionRectFromParams(params);
        const std::string tempImagePath = params.value("tempImagePath", std::string{});
        const std::string explicitImagePath = params.value("imagePath", std::string{});
        const bool isTempImage = !tempImagePath.empty();
        const std::string preCapturedImagePath = isTempImage ? tempImagePath : explicitImagePath;

        // 交互式框选模式：仅在显式 interactive=true，或未提供预截图像且未提供合法矩形时拉起交互式截图选区
        if (interactive || (preCapturedImagePath.empty() && !region.isValid())) {
            tools3000::core::MainThreadDispatcher::instance().post([wf]() {
                CaptureOptions opts = region_workflow_detail::buildInteractiveRegionWorkflowCaptureOptions();
                opts.onImageCaptured = [wf](const cv::Mat& img, const CaptureRegion& reg) {
                    if (img.empty()) return;
                    if (region_workflow_detail::shouldEmitRegionWorkflowProgressToast(wf)) {
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            tools3000::core::UiI18n::trW(L"正在识别...", L"Recognizing...")});
                    }
                    cv::Mat clone = img.clone();
                    std::thread([clone = std::move(clone), reg, wf]() {
                        try {
                            (void)executeRegionWorkflowOnMat(clone, reg, wf);
                        } catch (const std::exception& e) {
                            LOG_ERROR("RegionWorkflowBridge: interactive workflow worker exception: {}", e.what());
                            if (wf.outputAction != "silent") {
                                region_workflow_detail::publishFriendlyWorkflowErrorToast("workflow_exception");
                            }
                        } catch (...) {
                            LOG_ERROR("RegionWorkflowBridge: interactive workflow worker unknown exception");
                            if (wf.outputAction != "silent") {
                                region_workflow_detail::publishFriendlyWorkflowErrorToast("workflow_exception");
                            }
                        }
                    }).detach();
                };
                ScreenCapture::instance().startCapture(opts);
            });
            return {{"success", true}, {"mode", "interactive"}};
        }

        cv::Mat captured;

        // 1. 若直框触发器已于松手瞬间 GDI BitBlt 落盘临时 BMP（或调用方传入预截图像路径），直接加载并保留精确 region 锚点
        if (!preCapturedImagePath.empty()) {
            const std::filesystem::path imgPath = tools3000::core::WinUtils::utf8ToPath(preCapturedImagePath);
            captured = ClipboardUtils::loadImageFromFile(imgPath.wstring());
            if (isTempImage) {
                std::error_code ec;
                std::filesystem::remove(imgPath, ec);
            }
            if (!captured.empty() && (region.width <= 0 || region.height <= 0)) {
                region.width = captured.cols;
                region.height = captured.rows;
            }
        }

        // 2. 未提供临时图或加载失败时，直接使用 ScreenCapture 无覆盖层精确截取该 RECT（绝不弹出工具栏）
        if (captured.empty() && region.isValid()) {
            CaptureOptions opts{};
            opts.copyToClipboard = false;
            opts.saveToFile = false;
            opts.recordHistory = false;
            opts.includeCursor = false;
            opts.onImageCaptured = [&captured](const cv::Mat& img, const CaptureRegion&) {
                if (!img.empty()) {
                    captured = img.clone();
                }
            };
            (void)ScreenCapture::instance().captureRegion(region, opts);
        }

        if (captured.empty()) {
            LOG_WARN("RegionWorkflowBridge: failed to capture region ({}x{} at {},{})",
                     region.width, region.height, region.x, region.y);
            return {{"success", false}, {"error", "region_capture_failed"}};
        }

        if (region_workflow_detail::shouldEmitRegionWorkflowProgressToast(wf)) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(L"正在识别...", L"Recognizing...")});
        }

        return executeRegionWorkflowOnMat(captured, region, wf);
    });
    mb.markMethodAsync("capture.runRegionWorkflow");

    mb.registerHandler("capture.decodeQrImageFile", [](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object() || !params.contains("path") || !params["path"].is_string()) {
            return {{"success", false}, {"error", "path_required"}};
        }
        const std::string pathUtf8 = params["path"].get<std::string>();
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "path_empty"}};
        }
        const cv::Mat img = ClipboardUtils::loadImageFromFile(tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
        if (img.empty()) {
            return {{"success", false}, {"error", "image_load_failed"}};
        }
        const auto qrs = tools3000::ocr::OcrEngine::detectQrCodes(img);
        std::string joined;
        for (const auto& q : qrs) {
            const std::string t = region_workflow_detail::trimAscii(q.text);
            if (t.empty()) continue;
            if (!joined.empty()) joined.push_back('\n');
            joined += t;
        }
        if (joined.empty()) {
            return {{"success", false}, {"error", "qr_not_found"}};
        }
        return {{"success", true}, {"text", joined}};
    });
    mb.markMethodAsync("capture.decodeQrImageFile");
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_REGIONWORKFLOWBRIDGE_H
