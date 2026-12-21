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

#include "capture/CaptureHistory.h"
#include "capture/ClipboardUtils.h"
#include "capture/OcrPresentationCoordinator.h"
#include "capture/PinWindow.h"
#include "capture/ScreenCapture.h"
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
#include "core/utils/WinUtils.h"
#include "ocr/OcrEngine.h"

#include <opencv2/core.hpp>
#include <opencv2/imgcodecs.hpp>
#include <shlobj.h>
#include <windows.h>

#include <algorithm>
#include <cctype>
#include <filesystem>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

namespace tools3000::capture {

namespace region_workflow_detail {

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

/// 在 Plugin_Capture::initialize() 中一键注册动作流区域桥接处理器（卸载时由 capture. 前缀自动清理）
inline void registerRegionWorkflowHandlers(tools3000::core::MessageBridge& mb) {
    mb.registerHandler("capture.runRegionWorkflow", [](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid_params"}};
        }

        const auto wf = region_workflow_detail::resolveWorkflowFromParams(params);
        const bool interactive = params.value("interactive", false);
        const int x = params.value("x", 0);
        const int y = params.value("y", 0);
        const int width = params.value("width", 0);
        const int height = params.value("height", 0);
        const std::string tempImagePath = params.value("tempImagePath", std::string{});

        // 交互式框选模式：拉起截图选区并在松手后回调至同一套 executeRegionWorkflowOnMat 管线
        if (interactive || (tempImagePath.empty() && (width <= 0 || height <= 0))) {
            tools3000::core::MainThreadDispatcher::instance().post([wf]() {
                CaptureOptions opts{};
                opts.copyToClipboard = false;
                opts.saveToFile = false;
                opts.recordHistory = false;
                opts.autoDetectWindow = true;
                opts.showShortcutHints = true;
                opts.afterSelectionAction = "copy";
                opts.onImageCaptured = [wf](const cv::Mat& img, const CaptureRegion& reg) {
                    if (img.empty()) return;
                    cv::Mat clone = img.clone();
                    std::thread([clone = std::move(clone), reg, wf]() {
                        (void)executeRegionWorkflowOnMat(clone, reg, wf);
                    }).detach();
                };
                ScreenCapture::instance().startCapture(opts);
            });
            return {{"success", true}, {"mode", "interactive"}};
        }

        CaptureRegion region{x, y, width, height};
        cv::Mat captured;

        // 1. 若直框触发器已于松手瞬间 GDI BitBlt 落盘临时 BMP，则直接加载并立即清理临时文件
        if (!tempImagePath.empty()) {
            const std::filesystem::path bmpPath = tools3000::core::WinUtils::utf8ToPath(tempImagePath);
            captured = ClipboardUtils::loadImageFromFile(bmpPath.wstring());
            std::error_code ec;
            std::filesystem::remove(bmpPath, ec);
            if (!captured.empty() && (region.width <= 0 || region.height <= 0)) {
                region.width = captured.cols;
                region.height = captured.rows;
            }
        }

        // 2. 未提供临时图或加载失败时，直接使用 ScreenCapture 无覆盖层精确截取该 RECT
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
