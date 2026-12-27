#include "capture/CaptureOcrRegistrar.h"

#include "core/utils/ThemeUtils.h"
#include "capture/PluginTranslateBridge.h"
#include "capture/core/OcrPresentationPolicy.h"
#include "capture/core/ScreenCapture.h"
#include "capture/editor/OcrPresentationCoordinator.h"
#include "capture/editor/RegionWorkflowBridge.h"
#include "capture/editor/TransientResultOverlay.h"
#include "capture/pin/PinImageContextMenu.h"
#include "capture/pin/PinWindow.h"
#include "common/CaptureWorkerCommon.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/translate/TranslateDictionaryAndTts.h"
#include "core/translate/TranslationService.h"
#include "core/translate/VlmVisionOcr.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/utils/WinUtils.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrResultWindow.h"
#include "ocr/OcrWorkerClient.h"

#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>
#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cctype>
#include <cstdint>
#include <filesystem>
#include <optional>
#include <string>
#include <utility>
#include <vector>

namespace tools3000::capture {

namespace {

void releaseOcrTransientMemory() {
    tools3000::core::WinUtils::trimWorkingSet();
}

[[maybe_unused]] std::wstring formatOcrScriptDisplayName(const std::string& scriptId, bool isZh) {
    if (scriptId == "korean") {
        return tools3000::core::trWCstrFor(isZh, L"韩语", L"Korean");
    }
    if (scriptId == "cyrillic") {
        return tools3000::core::trWCstrFor(isZh, L"西里尔文 / 俄语", L"Cyrillic / Russian");
    }
    if (scriptId == "arabic") {
        return tools3000::core::trWCstrFor(isZh, L"阿拉伯语", L"Arabic");
    }
    if (scriptId == "thai") {
        return tools3000::core::trWCstrFor(isZh, L"泰语", L"Thai");
    }
    if (scriptId == "japan") {
        return tools3000::core::trWCstrFor(isZh, L"日语", L"Japanese");
    }
    if (scriptId == "latin") {
        return tools3000::core::trWCstrFor(isZh, L"拉丁欧洲语", L"European Latin");
    }
    return tools3000::core::WinUtils::utf8ToWstring(scriptId);
}

[[maybe_unused]] std::wstring buildOcrResultStatusBadge(const tools3000::ocr::DeepOcrRunStats& stats, bool isZh) {
    // 常规快速识别保持完全静默（返回空串），仅在进入低置信度高精度精修或自动切语种时呈现极轻反馈
    if (stats.serverRefinedCount > 0) {
        return tools3000::core::trFmtW(
            L"高精度精修 {0} 处",
            L"Refined {0} lines",
            {std::to_wstring(stats.serverRefinedCount)});
    }
    if (stats.autoScriptSwitched && !stats.detectedScript.empty() && stats.detectedScript != "cjk") {
        return tools3000::core::trFmtW(
            L"自动切换: {0}",
            L"Auto script: {0}",
            {formatOcrScriptDisplayName(stats.detectedScript, isZh)});
    }
    return {};
}

void startMemoryOcrTask(
    const CaptureRegistrarContext& ctx,
    const cv::Mat& capturedImage,
    const CaptureRegion* capturedRegion = nullptr,
    std::optional<OcrCapturePresentation> presentationOverride = std::nullopt) {
    if (capturedImage.empty()) return;
    const auto ocrRunning = ctx.ocrRunning;
    const auto ocrTaskGeneration = ctx.ocrTaskGeneration;
    const auto ocrWorker = ctx.ocrWorker;
    if (!ocrRunning || !ocrTaskGeneration || !ocrWorker) return;

    const bool isZh = tools3000::core::isUiLanguageChinese();
    const uint64_t myGen = ocrTaskGeneration->fetch_add(1, std::memory_order_acq_rel) + 1;
    ocrRunning->store(true, std::memory_order_release);

    const bool hasAnchor = (capturedRegion != nullptr && capturedRegion->width > 0 && capturedRegion->height > 0);
    const RECT anchorRc = hasAnchor
        ? RECT{capturedRegion->x, capturedRegion->y, capturedRegion->x + capturedRegion->width, capturedRegion->y + capturedRegion->height}
        : RECT{};

    auto& cfg = tools3000::core::ConfigManager::instance();
    const OcrCapturePresentation presentation = presentationOverride.value_or(loadOcrCapturePresentation(cfg));

    if (presentation == OcrCapturePresentation::Ephemeral) {
        ocrRunning->store(false, std::memory_order_release);
        cv::Mat imgCopy = capturedImage.clone();
        tools3000::core::MainThreadDispatcher::instance().post([imgCopy = std::move(imgCopy), anchorRc]() {
            TransientResultOverlay::create(
                imgCopy, anchorRc, TransientResultOverlay::Mode::Ocr,
                buildTransientOverlayCallbacks(), /*startAsyncWork=*/true);
        });
        return;
    }

    const bool useWorkbench = (presentation == OcrCapturePresentation::Workbench);
    const bool usePin = (presentation == OcrCapturePresentation::Pin);
    const bool showResultWindow = useWorkbench ||
        (usePin && cfg.get<bool>("/ocr/showResultWindow", true));

    cv::Mat img = capturedImage.clone();
    const uint64_t loadingSessionToken = (useWorkbench || showResultWindow)
        ? tools3000::ocr::OcrResultWindow::instance().beginLoadingSession()
        : 0;
    if (useWorkbench) {
        cv::Mat preview = img.clone();
        tools3000::core::MainThreadDispatcher::instance().post(
            [preview = std::move(preview), hasAnchor, anchorRc, loadingSessionToken]() {
                if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                    return;
                }
                tools3000::ocr::OcrResultWindow::instance().showWorkbenchLoading(
                    preview, hasAnchor ? &anchorRc : nullptr);
            });
    } else if (showResultWindow) {
        tools3000::core::MainThreadDispatcher::instance().post(
            [isZh, hasAnchor, anchorRc, loadingSessionToken]() {
                if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                    return;
                }
                tools3000::ocr::OcrResultWindow::instance().showResult(
                    tools3000::core::trUtf8CstrFor(isZh, "正在识别...", "Recognizing..."),
                    hasAnchor ? &anchorRc : nullptr, {}, {}, tools3000::ocr::OcrTextSource::Loading);
            });
    } else {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"正在识别...", L"Recognizing...")});
    }

    const DWORD startClipSeq = GetClipboardSequenceNumber();
    ocrWorker->startChained([img = std::move(img), myGen, startClipSeq, loadingSessionToken,
                             hasAnchor, anchorRc, presentation, useWorkbench, usePin, showResultWindow,
                             ocrRunning, ocrTaskGeneration]() mutable {
        if (ocrTaskGeneration->load(std::memory_order_acquire) != myGen) {
            return;
        }
        const bool zh = tools3000::core::isUiLanguageChinese();
        struct StageCallbackGuard {
            ~StageCallbackGuard() {
                tools3000::ocr::DeepOcrEngine::instance().setStageCallback({});
            }
        } stageGuard;
        tools3000::ocr::DeepOcrEngine::instance().setStageCallback(
            [myGen, zh, showResultWindow, ocrTaskGeneration](tools3000::ocr::OcrRecognitionStage stage, uint32_t count, const std::string& detail) {
                if (ocrTaskGeneration->load(std::memory_order_acquire) != myGen) return;
                std::wstring msgW;
                std::wstring badgeW;
                tools3000::ocr::formatOcrStageFeedback(stage, count, detail, zh, msgW, badgeW);
                if (msgW.empty()) return;
                if (showResultWindow) {
                    const std::string msgUtf8 = tools3000::core::WinUtils::wstringToUtf8(msgW);
                    tools3000::core::MainThreadDispatcher::instance().post([msgUtf8, badgeW]() {
                        tools3000::ocr::OcrResultWindow::instance().updateLoadingStatus(msgUtf8, badgeW);
                    });
                } else {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msgW});
                }
            });
        try {
            auto page = tools3000::ocr::OcrEngine::instance().extractPage(img);
            if (ocrTaskGeneration->load(std::memory_order_acquire) != myGen) {
                return;
            }
            if (page.customVlmAttempted && !page.usedCustomVlm && !page.fallbackReason.empty()) {
                const bool fellBackLocal = (page.activeEngine != "custom_vlm");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    fellBackLocal
                        ? std::wstring(zh
                            ? L"自定义多模态识图不可用，已自动回退本地 OCR"
                            : L"Custom VLM OCR unavailable; automatically fell back to local OCR")
                        : std::wstring(zh
                            ? L"自定义多模态识图失败，请检查模型地址与密钥配置"
                            : L"Custom VLM OCR failed; please check endpoint URL and API key")
                });
            }
            std::wstring resultBadge;
            std::wstring resultDetail;
            tools3000::ocr::OcrEngine::formatEngineProvenance(
                page.engineSources, page.elapsedMs, zh, resultBadge, resultDetail);
            auto [fullText, source] = tools3000::ocr::collectOcrPageText(
                page.lines, page.qrCodes, /*trailingCrlf=*/true);
            const auto& ocrCfg = tools3000::core::ConfigManager::instance();
            const bool copy = shouldCopyOcrResultToClipboard(
                presentation,
                ocrCfg.get<bool>("/ocr/copyResult", true));
            bool copied = false;
            if (copy) {
                const DWORD nowClipSeq = GetClipboardSequenceNumber();
                if (startClipSeq == 0 || nowClipSeq == startClipSeq) {
                    copied = tools3000::ocr::copyOcrTextToClipboard(fullText, source, &page.lines);
                } else {
                    LOG_INFO("PluginEntry: skipped late OCR clipboard overwrite because clipboard changed (startSeq={}, nowSeq={})",
                             startClipSeq, nowClipSeq);
                }
            }

            if (useWorkbench) {
                tools3000::core::MainThreadDispatcher::instance().post(
                    [img = std::move(img), page = std::move(page), fullText = std::move(fullText), source,
                     hasAnchor, anchorRc, loadingSessionToken, resultBadge = std::move(resultBadge),
                     resultDetail = std::move(resultDetail)]() mutable {
                        if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                            LOG_INFO("PluginEntry: skipped late OCR workbench popup because loading window was dismissed (token={})",
                                     loadingSessionToken);
                            return;
                        }
                        auto payload = buildOcrWorkbenchPayload(
                            img, std::move(page), {std::move(fullText), source},
                            std::move(resultBadge), std::move(resultDetail));
                        tools3000::ocr::OcrResultWindow::instance().showWorkbenchResult(
                            payload, hasAnchor ? &anchorRc : nullptr);
                    });
            } else if (usePin) {
                tools3000::core::MainThreadDispatcher::instance().post(
                    [img = std::move(img), page = std::move(page), fullText = std::move(fullText), source,
                     hasAnchor, anchorRc, loadingSessionToken, resultBadge, resultDetail, showResultWindow, zh]() mutable {
                        RECT currentAnchor = anchorRc;
                        if (!page.lines.empty() || !page.qrCodes.empty()) {
                            CaptureRegion reg{};
                            if (hasAnchor) {
                                reg = {anchorRc.left, anchorRc.top, anchorRc.right - anchorRc.left, anchorRc.bottom - anchorRc.top};
                            }
                            const POINT spawnPos = PinWindow::calculateSmartSpawnPosition(
                                img.cols, img.rows, nullptr, hasAnchor ? &reg : nullptr, 0, 0);
                            auto pin = PinWindow::create(img, spawnPos.x, spawnPos.y, 0.0f, {}, {}, {}, false);
                            if (pin) {
                                pin->injectRecognizedPage(std::move(page.lines), std::move(page.qrCodes),
                                                          std::move(page.engineSources), page.elapsedMs);
                                if (pin->hwnd() && IsWindow(pin->hwnd())) {
                                    GetWindowRect(pin->hwnd(), &currentAnchor);
                                }
                            }
                        }
                        if (showResultWindow &&
                            tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                            tools3000::ocr::OcrResultWindow::instance().showResult(
                                fullText.empty()
                                    ? std::string(tools3000::core::trUtf8CstrFor(zh, "未识别到文字", "No text recognized"))
                                    : fullText,
                                hasAnchor ? &currentAnchor : nullptr, resultBadge, resultDetail, source);
                        }
                    });
            } else {
                std::wstring toastMsg;
                if (fullText.empty()) {
                    toastMsg = tools3000::core::trWCstrFor(zh, L"未识别到文字", L"No text recognized");
                } else {
                    toastMsg = copied
                        ? std::wstring(tools3000::core::trWCstrFor(zh, L"文字已复制到剪贴板", L"Text copied to clipboard"))
                        : std::wstring(tools3000::core::trWCstrFor(zh, L"文字识别完成", L"Text recognition completed"));
                    if (!resultBadge.empty()) toastMsg += L" (" + resultBadge + L")";
                }
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toastMsg});
                releaseOcrTransientMemory();
            }
        } catch (const std::exception& e) {
            LOG_ERROR("OCR 后台线程异常: {}", e.what());
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(zh, L"OCR 识别失败", L"OCR recognition failed")});
        } catch (...) {
            LOG_ERROR("OCR 后台线程未知异常");
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(zh, L"OCR 识别失败", L"OCR recognition failed")});
        }
        if (ocrTaskGeneration->load(std::memory_order_acquire) == myGen) {
            ocrRunning->store(false, std::memory_order_release);
        }
    });
}

void onCaptureCompletedForOcr(
    const CaptureRegistrarContext& ctx,
    const tools3000::capture::CaptureResult& result) {
    if (result.success) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_cap");
    }
    if (!ctx.ocrPending || !ctx.ocrRunning || !ctx.ocrWorker) return;
    if (!ctx.ocrPending->exchange(false)) return;
    if (!result.success || result.filePath.empty()) return;

    const bool isZh = tools3000::core::isUiLanguageChinese();
    std::string path = result.filePath;
    if (ctx.ocrRunning->exchange(true)) {
        std::error_code ec;
        std::filesystem::remove(path, ec);
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"OCR 正在识别，请稍候", L"OCR recognition in progress, please wait")});
        return;
    }
    if (!tools3000::core::ConfigManager::instance().get<bool>("/ocr/showResultWindow", true)) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"正在识别...", L"Recognizing...")});
    }
    const DWORD startClipSeq = GetClipboardSequenceNumber();
    const auto ocrRunning = ctx.ocrRunning;
    ctx.ocrWorker->start([path, startClipSeq, ocrRunning]() {
        const bool zh = tools3000::core::isUiLanguageChinese();
        struct FileStageGuard {
            ~FileStageGuard() {
                tools3000::ocr::DeepOcrEngine::instance().setStageCallback({});
            }
        } stageGuard;
        tools3000::ocr::DeepOcrEngine::instance().setStageCallback(
            [zh](tools3000::ocr::OcrRecognitionStage stage, uint32_t count, const std::string& detail) {
                std::wstring msgW;
                std::wstring badgeW;
                tools3000::ocr::formatOcrStageFeedback(stage, count, detail, zh, msgW, badgeW);
                if (msgW.empty()) return;
                const bool showWin = tools3000::core::ConfigManager::instance().get<bool>("/ocr/showResultWindow", true);
                if (showWin) {
                    const std::string msgUtf8 = tools3000::core::WinUtils::wstringToUtf8(msgW);
                    tools3000::core::MainThreadDispatcher::instance().post([msgUtf8, badgeW]() {
                        tools3000::ocr::OcrResultWindow::instance().updateLoadingStatus(msgUtf8, badgeW);
                    });
                } else {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msgW});
                }
            });
        try {
            const auto page = tools3000::ocr::OcrEngine::instance().recognizeImageFilePage(path);
            std::string text;
            const tools3000::ocr::OcrResult* prevLine = nullptr;
            for (const auto& r : page.lines) {
                if (r.text.empty()) continue;
                if (!text.empty() && prevLine != nullptr) {
                    if (!tools3000::ocr::OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
                            text, r.text, &prevLine->box, &r.box)) {
                        text += '\n';
                    }
                }
                text += r.text;
                prevLine = &r;
            }
            std::wstring resultBadge;
            std::wstring resultDetail;
            tools3000::ocr::OcrEngine::formatEngineProvenance(
                page.engineSources, page.elapsedMs, zh, resultBadge, resultDetail);
            if (text.empty()) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(zh, L"未识别到文字", L"No text recognized")});
            } else {
                const auto& ocrCfg = tools3000::core::ConfigManager::instance();
                const bool copy = shouldCopyOcrResultToClipboard(
                    loadOcrCapturePresentation(ocrCfg), ocrCfg.get<bool>("/ocr/copyResult", true));
                const bool showResult = ocrCfg.get<bool>("/ocr/showResultWindow", true);
                bool copied = false;
                if (copy) {
                    const DWORD nowClipSeq = GetClipboardSequenceNumber();
                    if (startClipSeq == 0 || nowClipSeq == startClipSeq) {
                        copied = tools3000::ocr::copyOcrTextToClipboard(
                            text, tools3000::ocr::OcrTextSource::Body, &page.lines);
                    } else {
                        LOG_INFO("PluginEntry: skipped late file OCR clipboard overwrite because clipboard changed (startSeq={}, nowSeq={})",
                                 startClipSeq, nowClipSeq);
                    }
                }
                if (showResult) {
                    tools3000::core::MainThreadDispatcher::instance().post(
                        [text = std::move(text), resultBadge, resultDetail]() {
                            tools3000::ocr::OcrResultWindow::instance().showResult(
                                text, nullptr, resultBadge, resultDetail);
                        });
                } else {
                    std::wstring toastMsg = copied
                        ? std::wstring(tools3000::core::trWCstrFor(zh, L"文字已复制到剪贴板", L"Text copied to clipboard"))
                        : std::wstring(tools3000::core::trWCstrFor(zh, L"文字识别完成", L"Text recognition completed"));
                    if (!resultBadge.empty()) {
                        toastMsg += L" (" + resultBadge + L")";
                    }
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toastMsg});
                }
            }
        } catch (const std::exception& e) {
            LOG_ERROR("OCR 后台线程异常: {}", e.what());
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(zh, L"OCR 识别失败", L"OCR recognition failed")});
        } catch (...) {
            LOG_ERROR("OCR 后台线程未知异常");
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(zh, L"OCR 识别失败", L"OCR recognition failed")});
        }
        std::error_code ec;
        std::filesystem::remove(path, ec);
        ocrRunning->store(false);
    });
}

void triggerOcrCapture(
    const CaptureRegistrarContext& ctx,
    std::optional<OcrCapturePresentation> presentationOverride = std::nullopt,
    bool allowSmartModifierBypass = false) {
    auto opts = configuredCaptureOptions();
    if (allowSmartModifierBypass) {
        opts.autoBypassFullscreen = false;
    }
    if (opts.autoBypassFullscreen) {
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
    auto& ocr = tools3000::ocr::OcrEngine::instance();
    if (!ocr.isAvailable()) {
        const bool isZh = tools3000::core::isUiLanguageChinese();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"未找到 OCR 语言包", L"No OCR language pack installed")});
        return;
    }
    LOG_INFO("OCR Capture Triggered");
    // 用户显式呼出 OCR 框选：趁拖框的 500~1500ms 异步预热独立 OCR Worker 管道握手（纯截图零触发）
    tools3000::ocr::OcrWorkerClient::instance().prewarmAsync();
    // 专项直达框选 SSOT：松手即识别交付（按住 Alt 停工具栏微调），零剪贴板/文件/历史污染
    applyDirectRegionActionCaptureDefaults(opts);
    opts.onImageCaptured = [ctx, presentationOverride](const cv::Mat& image, const CaptureRegion& reg) {
        startMemoryOcrTask(ctx, image, &reg, presentationOverride);
    };
    if (ctx.ocrPending) ctx.ocrPending->store(false);
    tools3000::capture::ScreenCapture::instance().startCapture(opts);
}

void triggerTranslateCapture() {
    auto opts = configuredCaptureOptions();
    if (opts.autoBypassFullscreen) {
        HWND fg = GetForegroundWindow();
        if (fg && tools3000::core::WinUtils::shouldBypassCaptureForWindow(fg)) {
            return;
        }
    }
    auto& ocr = tools3000::ocr::OcrEngine::instance();
    if (!ocr.isAvailable()) {
        const bool isZh = tools3000::core::isUiLanguageChinese();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"未找到 OCR 语言包", L"No OCR language pack installed")});
        return;
    }
    LOG_INFO("Capture Translate Triggered");
    // 用户显式呼出截图翻译框选：趁拖框异步预热独立 OCR Worker 管道握手（纯截图零触发）
    tools3000::ocr::OcrWorkerClient::instance().prewarmAsync();
    applyDirectRegionActionCaptureDefaults(opts);
    opts.onImageCaptured = [](const cv::Mat& image, const CaptureRegion& reg) {
        if (image.empty()) return;
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_tr");
        const RECT anchorRc{reg.x, reg.y, reg.x + reg.width, reg.y + reg.height};
        cv::Mat imgCopy = image.clone();
        tools3000::core::MainThreadDispatcher::instance().post([imgCopy = std::move(imgCopy), anchorRc]() {
            TransientResultOverlay::create(
                imgCopy, anchorRc, TransientResultOverlay::Mode::Translate,
                buildTransientOverlayCallbacks(), /*startAsyncWork=*/true);
        });
    };
    tools3000::capture::ScreenCapture::instance().startCapture(opts);
}

} // namespace

void registerCaptureOcrModule(CaptureRegistrarContext& ctx) {
    auto& mb = tools3000::core::MessageBridge::instance();
    auto& bus = tools3000::core::EventBus::instance();
    auto& hotkeys = tools3000::core::HotkeyManager::instance();
    const auto runOnUiThread = ctx.runOnUiThread;
    const auto callOnUiThread = ctx.callOnUiThread;

    ScreenCapture::instance().setCallback([ctx](const tools3000::capture::CaptureResult& result) {
        onCaptureCompletedForOcr(ctx, result);
    });

    ctx.regionOcrSilentCopySubscription = registerGestureSpatialCaptureHandlers(
        bus,
        runOnUiThread,
        [ctx](std::optional<RECT> bounds, double dpi) {
            if (!ctx.ocrTaskGeneration || !ctx.ocrRunning || !ctx.ocrWorker) return;
            dispatchSilentGestureBoundsOcrCopy(
                bounds,
                dpi,
                configuredCaptureOptions().autoBypassFullscreen,
                *ctx.ocrTaskGeneration,
                *ctx.ocrRunning,
                *ctx.ocrWorker,
                [ctx]() { triggerOcrCapture(ctx, OcrCapturePresentation::SilentCopy); },
                []() { releaseOcrTransientMemory(); });
        });

    ctx.eventSubscriptions.push_back(
        bus.subscribe<tools3000::core::ActionTriggerOcrEvent>([runOnUiThread, ctx](const tools3000::core::ActionTriggerOcrEvent&) {
            runOnUiThread([ctx]() { triggerOcrCapture(ctx); });
        }));
    ctx.eventSubscriptions.push_back(
        bus.subscribe<tools3000::core::ActionTriggerCaptureTranslateEvent>([runOnUiThread](const tools3000::core::ActionTriggerCaptureTranslateEvent&) {
            runOnUiThread([]() { triggerTranslateCapture(); });
        }));

    hotkeys.registerHotkey("OCR", configuredHotkey("OCR", {tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'O'}), [ctx]() {
        triggerOcrCapture(ctx, std::nullopt, isModifierChordFullscreenAllowedForHotkey("OCR"));
    });

    mb.registerHandler("capture.triggerOcr", [runOnUiThread, ctx](const nlohmann::json& params) -> nlohmann::json {
        std::optional<OcrCapturePresentation> overridePres;
        if (params.is_object() && params.contains("presentation") && params["presentation"].is_string()) {
            const std::string raw = params["presentation"].get<std::string>();
            if (isValidOcrPresentationString(raw)) {
                overridePres = parseOcrCapturePresentation(raw);
            }
        }
        runOnUiThread([ctx, overridePres]() {
            triggerOcrCapture(ctx, overridePres);
        });
        return {{"success", true}};
    });

    mb.registerHandler("ocr.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        auto& config = tools3000::core::ConfigManager::instance();
        const auto pres = loadOcrCapturePresentation(config);
        const auto vlmOwn = tools3000::ocr::OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/false);
        const auto vlmEffective = tools3000::ocr::OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/true);
        return {
            {"engine", config.get<std::string>("/ocr/engine", "auto")},
            {"computeBackend", tools3000::worker::normalizeOcrComputeBackend(config.get<std::string>("/ocr/computeBackend", "auto"))},
            {"workerIdleMinutes", tools3000::worker::normalizeOcrWorkerIdleMinutes(config.get<int>("/ocr/workerIdleMinutes", tools3000::worker::Constants::kOcrWorkerIdleMinutesAuto))},
            {"modelTier", config.get<std::string>("/ocr/modelTier", "mobile")},
            {"scriptMode", config.get<std::string>("/ocr/scriptMode", "auto")},
            {"language", config.get<std::string>("/ocr/language", "auto")},
            {"copyResult", config.get<bool>("/ocr/copyResult", true)},
            {"showResultWindow", config.get<bool>("/ocr/showResultWindow", true)},
            {"liveTextOnPin", config.get<bool>("/ocr/liveTextOnPin", true)},
            {"pinLiveTextOnCapture", pres == OcrCapturePresentation::Pin},
            {"capturePresentation", ocrCapturePresentationToString(pres)},
            {"lineBreakMode", loadOcrLineBreakMode(config)},
            {"resultViewMode", config.get<std::string>("/ocr/resultViewMode", "inplace")},
            {"inPlaceCanvasStyle", config.get<std::string>("/ocr/inPlaceCanvasStyle", "overlay")},
            {"rememberResultWindowSize", config.get<bool>("/ocr/rememberResultWindowSize", true)},
            {"resultWindowPlacementMode", [&]() { const auto m = config.get<std::string>("/ocr/resultWindowPlacementMode", "remember"); return (m == "remember" || m == "center" || m == "near_anchor") ? m : std::string("remember"); }()},
            {"customVlmEnabled", vlmOwn.enabled},
            {"customVlmBaseUrl", vlmOwn.baseUrl},
            {"customVlmModel", vlmOwn.model},
            {"hasCustomVlmApiKey", !vlmOwn.apiKey.empty()},
            {"customVlmApiKeyMasked", tools3000::core::translate::TranslationService::maskApiKeyForUi(vlmOwn.apiKey)},
            {"customVlmFallbackLocal", vlmOwn.fallbackLocal},
            {"customVlmReuseTranslateCreds", vlmOwn.reuseTranslateCreds},
            {"customVlmTimeoutMs", vlmOwn.timeoutMs},
            {"customVlmConfigured", tools3000::ocr::OcrEngine::isCustomVlmConfigReady(vlmEffective)},
            {"contextMenuOcrImage", tools3000::core::ShellIntegrationManager::isActionRegisteredInRegistry(tools3000::core::ShellContextAction::OcrImage)}
        };
    });

    mb.registerHandler("ocr.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object() || params.empty()) return {{"success", false}, {"error", "no settings supplied"}};
        auto trimStr = [](std::string s) -> std::string {
            size_t b = 0;
            while (b < s.size() && std::isspace(static_cast<unsigned char>(s[b]))) ++b;
            size_t e = s.size();
            while (e > b && std::isspace(static_cast<unsigned char>(s[e - 1]))) --e;
            return s.substr(b, e - b);
        };

        nlohmann::json normalized = nlohmann::json::object();
        bool touchedCustomVlm = false;
        for (const auto& [key, value] : params.items()) {
            if (key == "copyResult" || key == "showResultWindow" ||
                key == "liveTextOnPin" || key == "pinLiveTextOnCapture" ||
                key == "rememberResultWindowSize") {
                if (!value.is_boolean())
                    return {{"success", false}, {"error", "invalid boolean OCR setting: " + key}};
                normalized[key] = value;
            } else if (key == "customVlmEnabled" || key == "customVlmFallbackLocal" ||
                       key == "customVlmReuseTranslateCreds") {
                if (!value.is_boolean())
                    return {{"success", false}, {"error", "invalid boolean OCR setting: " + key}};
                normalized[key] = value;
                touchedCustomVlm = true;
            } else if (key == "clearCustomVlmApiKey") {
                if (!value.is_boolean())
                    return {{"success", false}, {"error", "invalid boolean OCR setting: clearCustomVlmApiKey"}};
                if (value.get<bool>()) {
                    normalized["customVlmApiKeyEnc"] = "";
                    normalized["customVlmApiKey"] = "";
                    touchedCustomVlm = true;
                }
            } else if (key == "customVlmBaseUrl") {
                if (!value.is_string())
                    return {{"success", false}, {"error", "invalid OCR customVlmBaseUrl"}};
                const std::string trimmedUrl = trimStr(value.get<std::string>());
                if (!trimmedUrl.empty()) {
                    std::string fullUrl;
                    if (!tools3000::core::translate::TranslationService::normalizeOpenAiChatUrl(trimmedUrl, fullUrl)) {
                        return {{"success", false}, {"error", "invalid customVlmBaseUrl (must be http:// or https://)"}};
                    }
                }
                normalized["customVlmBaseUrl"] = trimmedUrl;
                touchedCustomVlm = true;
            } else if (key == "customVlmModel") {
                if (!value.is_string())
                    return {{"success", false}, {"error", "invalid OCR customVlmModel"}};
                // 完全自由文本，不写死任何服务商或模型名称
                normalized["customVlmModel"] = trimStr(value.get<std::string>());
                touchedCustomVlm = true;
            } else if (key == "customVlmApiKey") {
                if (!value.is_string())
                    return {{"success", false}, {"error", "invalid OCR customVlmApiKey"}};
                const std::string rawKey = trimStr(value.get<std::string>());
                if (rawKey.empty()) {
                    normalized["customVlmApiKeyEnc"] = "";
                } else {
                    normalized["customVlmApiKeyEnc"] =
                        tools3000::core::translate::TranslationService::protectSecretForStorage(rawKey);
                }
                // 绝不明文持久化 API Key，同时清理任何历史明文键
                normalized["customVlmApiKey"] = "";
                touchedCustomVlm = true;
            } else if (key == "customVlmTimeoutMs") {
                if (!value.is_number_integer())
                    return {{"success", false}, {"error", "invalid OCR customVlmTimeoutMs"}};
                normalized["customVlmTimeoutMs"] = std::clamp(value.get<int>(), 3000, 60000);
                touchedCustomVlm = true;
            } else if (key == "capturePresentation") {
                if (!value.is_string() || !isValidOcrPresentationString(value.get<std::string>()))
                    return {{"success", false}, {"error", "unsupported OCR capturePresentation"}};
                const std::string p = value.get<std::string>();
                normalized["capturePresentation"] = p;
                normalized["pinLiveTextOnCapture"] = (p == "pin");
                normalized["showResultWindow"] = (p != "silent_copy");
            } else if (key == "lineBreakMode") {
                if (!value.is_string())
                    return {{"success", false}, {"error", "invalid OCR lineBreakMode"}};
                const std::string lbm = value.get<std::string>();
                if (!tools3000::ocr::OcrEngine::isValidLineBreakMode(lbm))
                    return {{"success", false}, {"error", "unsupported OCR lineBreakMode: " + lbm}};
                normalized["lineBreakMode"] = lbm;
            } else if (key == "resultViewMode") {
                if (!value.is_string())
                    return {{"success", false}, {"error", "invalid OCR resultViewMode"}};
                const std::string vm = value.get<std::string>();
                if (vm != "inplace" && vm != "split" && vm != "text")
                    return {{"success", false}, {"error", "unsupported OCR resultViewMode: " + vm}};
                normalized["resultViewMode"] = vm;
            } else if (key == "inPlaceCanvasStyle") {
                if (!value.is_string())
                    return {{"success", false}, {"error", "invalid OCR inPlaceCanvasStyle"}};
                const std::string st = value.get<std::string>();
                if (st != "overlay" && st != "clean")
                    return {{"success", false}, {"error", "unsupported OCR inPlaceCanvasStyle: " + st}};
                normalized["inPlaceCanvasStyle"] = st;
            } else if (key == "resultWindowPlacementMode") {
                if (!value.is_string()) return {{"success", false}, {"error", "invalid OCR resultWindowPlacementMode"}};
                const std::string pm = value.get<std::string>();
                if (pm != "remember" && pm != "center" && pm != "near_anchor") return {{"success", false}, {"error", "unsupported OCR resultWindowPlacementMode: " + pm}};
                normalized["resultWindowPlacementMode"] = pm;
            } else if (key == "language") {
                if (!value.is_string() || value.get<std::string>().empty())
                    return {{"success", false}, {"error", "invalid OCR language"}};
                normalized["language"] = value;
            } else if (key == "engine") {
                if (!value.is_string()) return {{"success", false}, {"error", "invalid OCR engine"}};
                const std::string eng = value.get<std::string>();
                if (eng != "auto" && eng != "ppocr_v4" && eng != "windows") return {{"success", false}, {"error", "unsupported OCR engine: " + eng}};
                normalized["engine"] = eng;
            } else if (key == "computeBackend") {
                if (!value.is_string() || !tools3000::worker::isValidOcrComputeBackendInput(value.get<std::string>()))
                    return {{"success", false}, {"error", "unsupported OCR computeBackend"}};
                normalized["computeBackend"] = tools3000::worker::normalizeOcrComputeBackend(value.get<std::string>());
            } else if (key == "workerIdleMinutes") {
                if (!value.is_number_integer()) return {{"success", false}, {"error", "invalid OCR workerIdleMinutes"}};
                normalized["workerIdleMinutes"] = tools3000::worker::normalizeOcrWorkerIdleMinutes(value.get<int>());
            } else if (key == "modelTier") {
                if (!value.is_string()) return {{"success", false}, {"error", "invalid OCR modelTier"}};
                const std::string tier = value.get<std::string>();
                if (tier != "mobile" && tier != "server") return {{"success", false}, {"error", "unsupported OCR modelTier: " + tier}};
                normalized["modelTier"] = tier;
            } else if (key == "scriptMode") {
                if (!value.is_string()) return {{"success", false}, {"error", "invalid OCR scriptMode"}};
                const std::string sm = value.get<std::string>();
                if (sm != "auto" && sm != "cjk" && sm != "japan" && sm != "korean" && sm != "cyrillic" && sm != "latin" && sm != "arabic" && sm != "thai")
                    return {{"success", false}, {"error", "unsupported OCR scriptMode: " + sm}};
                normalized["scriptMode"] = sm;
            } else if (key == "contextMenuOcrImage") {
                if (!value.is_boolean()) return {{"success", false}, {"error", "invalid boolean OCR setting: contextMenuOcrImage"}};
                if (!tools3000::core::ShellIntegrationManager::setActionEnabled(tools3000::core::ShellContextAction::OcrImage, value.get<bool>()))
                    return {{"success", false}, {"error", "failed to sync OCR explorer context menu"}};
                normalized[key] = value;
            } else {
                return {{"success", false}, {"error", "unsupported OCR setting: " + key}};
            }
        }
        // 向后兼容旧客户端仅更新 pinLiveTextOnCapture / showResultWindow 的场景
        if (!params.contains("capturePresentation")) {
            if (params.contains("pinLiveTextOnCapture")) {
                normalized["capturePresentation"] = params["pinLiveTextOnCapture"].get<bool>() ? "pin" : "workbench";
            } else if (params.contains("showResultWindow") && !params["showResultWindow"].get<bool>()) {
                normalized["capturePresentation"] = "silent_copy";
            }
        }
        const bool saved = tools3000::core::ConfigManager::instance().mergePatch({{"ocr", normalized}}, "/ocr");
        if (saved && params.contains("modelTier")) {
            tools3000::ocr::DeepOcrEngine::instance().releaseLoadedModels();
        }
        if (saved && (params.contains("computeBackend") || params.contains("workerIdleMinutes"))) {
            tools3000::ocr::OcrWorkerClient::instance().applyComputeOrIdleSettingsChange(
                params.contains("computeBackend"),
                normalized.value("computeBackend", std::string{}),
                params.contains("workerIdleMinutes"));
        }
        if (saved && (touchedCustomVlm || params.contains("engine") || params.contains("language"))) {
            tools3000::ocr::OcrEngine::instance().clearCache();
        }
        return {{"success", saved}, {"error", saved ? "" : "failed to persist settings"}};
    });

    mb.registerHandler("translate.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        return translate_bridge::serializeTranslateSettings(
            tools3000::core::translate::TranslationService::instance().loadSettings());
    });

    mb.registerHandler("translate.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object() || params.empty()) {
            return {{"success", false}, {"error", "no settings supplied"}};
        }
        auto next = tools3000::core::translate::TranslationService::instance().loadSettings();
        std::string err;
        if (!translate_bridge::applyTranslateParams(next, params, err)) {
            return {{"success", false}, {"error", err}};
        }
        bool saved = tools3000::core::translate::TranslationService::instance().saveSettings(next);
        if (saved && params.contains("capturePresentation") && params["capturePresentation"].is_string()) {
            saved = tools3000::core::ConfigManager::instance().set(
                kTranslatePresentationConfigKey, params["capturePresentation"].get<std::string>());
        }
        if (saved && params.contains("zhConvertProfile") && params["zhConvertProfile"].is_string()) {
            saved = tools3000::core::ConfigManager::instance().set(
                "/translate/zhConvertProfile", params["zhConvertProfile"].get<std::string>());
        }
        const auto reloaded = tools3000::core::translate::TranslationService::instance().loadSettings();
        const auto serialized = translate_bridge::serializeTranslateSettings(reloaded);
        if (saved) {
            tools3000::core::EventBus::instance().publish(
                tools3000::core::TranslateSettingsChangedEvent{
                    reloaded.selectionIconEnabled,
                    reloaded.selectionIconBlacklist,
                    reloaded.tripleSpaceTranslateEnabled});
            tools3000::core::MessageBridge::instance().pushEvent("translate:settingsChanged", {
                {"settings", serialized}
            });
        }
        return {
            {"success", saved},
            {"error", saved ? "" : "failed to persist translation settings"},
            {"settings", serialized}
        };
    });

    mb.registerHandler("translate.openWindow", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string text = params.is_object() ? params.value("text", std::string{}) : std::string{};
        const bool autoTr = params.is_object() ? params.value("autoTranslate", !text.empty()) : false;
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ActionOpenTranslatorEvent{text, autoTr});
        return {{"success", true}};
    });

    mb.registerHandler("translate.multiTranslate", [](const nlohmann::json& params) -> nlohmann::json {
        using namespace tools3000::core::translate;
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid request"}};
        }
        const std::string text = params.value("text", std::string{});
        if (text.empty()) {
            return {{"success", false}, {"error", "empty text"}, {"results", nlohmann::json::array()}};
        }
        const std::string sourceLang = params.value("sourceLang", std::string{"auto"});
        const std::string targetLang = params.value("targetLang", std::string{"auto"});
        const std::string promptPreset = params.value("promptPreset", std::string{});
        const bool recordHistory = params.value("recordHistory", true);
        std::vector<std::string> engines;
        if (params.contains("engines") && params["engines"].is_array()) {
            for (const auto& e : params["engines"]) {
                if (e.is_string()) engines.push_back(e.get<std::string>());
            }
        }
        const auto settings = TranslationService::instance().loadSettings();
        if (engines.empty()) {
            engines = settings.compareEngines;
        }
        const std::string uiLang = tools3000::core::UiI18n::getEffectiveLanguageTag();
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_tr_win");
        const auto multi = TranslationService::instance().translateMultiEngine(
            text, engines, sourceLang, targetLang, uiLang, promptPreset);

        nlohmann::json arr = nlohmann::json::array();
        std::string firstOkText;
        std::string firstOkProvider;
        for (const auto& item : multi.results) {
            if (item.success && firstOkText.empty() && !item.translatedText.empty()) {
                firstOkText = item.translatedText;
                firstOkProvider = item.providerId;
            }
            arr.push_back({
                {"providerId", item.providerId},
                {"displayName", item.displayName},
                {"success", item.success},
                {"text", item.translatedText},
                {"elapsedMs", item.elapsedMs},
                {"errorCode", item.errorCode},
                {"error", item.errorDetail.empty() ? item.errorCode : item.errorDetail}
            });
        }
        if (recordHistory && !firstOkText.empty()) {
            const uint64_t historyId = TranslateVault::instance().addHistory(
                text, firstOkText,
                multi.detectedSourceLang.empty() ? sourceLang : multi.detectedSourceLang,
                multi.effectiveTargetLang.empty() ? targetLang : multi.effectiveTargetLang,
                firstOkProvider,
                promptPreset.empty() ? settings.promptPreset : promptPreset);
            if (historyId != 0) {
                tools3000::core::MessageBridge::instance().pushEvent("translate:historyChanged", {
                    {"action", "add"}, {"id", historyId}
                });
            }
        }
        return {
            {"success", multi.anySuccess},
            {"detectedSourceLang", multi.detectedSourceLang},
            {"effectiveTargetLang", multi.effectiveTargetLang},
            {"results", arr}
        };
    });

    mb.registerHandler("translate.lookupWord", [](const nlohmann::json& params) -> nlohmann::json {
        using namespace tools3000::core::translate;
        const std::string word = params.is_object() ? params.value("word", std::string{}) : std::string{};
        if (!TranslateDictionary::isLookupEligibleWord(word)) {
            return {{"success", false}, {"isWord", false}, {"word", word}, {"meanings", nlohmann::json::array()}};
        }
        const auto res = TranslateDictionary::lookupWord(word);
        nlohmann::json meaningsJson = nlohmann::json::array();
        for (const auto& m : res.meanings) {
            meaningsJson.push_back({
                {"pos", m.partOfSpeech},
                {"definitions", m.definitions},
                {"examples", m.examples}
            });
        }
        return {
            {"success", res.success},
            {"isWord", res.isWord},
            {"word", res.word},
            {"phoneticUs", res.phoneticUs},
            {"phoneticUk", res.phoneticUk},
            {"audioUs", res.audioUs},
            {"audioUk", res.audioUk},
            {"meanings", meaningsJson},
            {"forms", res.forms},
            {"source", res.source},
            {"error", res.error}
        };
    });

    mb.registerHandler("translate.speakTts", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string text = params.is_object() ? params.value("text", std::string{}) : std::string{};
        const std::string lang = params.is_object() ? params.value("lang", std::string{}) : std::string{};
        const int rate = params.is_object() ? params.value("rate", 0) : 0;
        const bool ok = tools3000::core::translate::TtsPlayer::instance().speakAsync(text, lang, rate);
        return {{"success", ok}};
    });

    mb.registerHandler("translate.stopTts", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::core::translate::TtsPlayer::instance().stop();
        return {{"success", true}};
    });

    mb.registerHandler("translate.getHistory", [](const nlohmann::json& params) -> nlohmann::json {
        const int limit = params.is_object() ? std::clamp(params.value("limit", 50), 1, 200) : 50;
        const auto entries = tools3000::core::translate::TranslateVault::instance().listHistory(limit);
        nlohmann::json items = nlohmann::json::array();
        for (const auto& e : entries) {
            items.push_back({
                {"id", e.id},
                {"sourceText", e.sourceText},
                {"translatedText", e.translatedText},
                {"sourceLang", e.sourceLang},
                {"targetLang", e.targetLang},
                {"providerId", e.providerUsed},
                {"promptPreset", e.promptPreset},
                {"timestamp", std::to_string(e.timestampUnix)},
                {"timestampUnix", e.timestampUnix}
            });
        }
        return {{"success", true}, {"items", items}};
    });

    mb.registerHandler("translate.clearHistory", [](const nlohmann::json&) -> nlohmann::json {
        const bool ok = tools3000::core::translate::TranslateVault::instance().clearHistory();
        if (ok) {
            tools3000::core::MessageBridge::instance().pushEvent("translate:historyChanged", {
                {"action", "clear"}
            });
        }
        return {{"success", ok}};
    });

    mb.registerHandler("translate.getVocab", [](const nlohmann::json&) -> nlohmann::json {
        const auto entries = tools3000::core::translate::TranslateVault::instance().listVocab();
        nlohmann::json items = nlohmann::json::array();
        for (const auto& v : entries) {
            items.push_back({
                {"id", v.id},
                {"word", v.word},
                {"phonetic", v.phonetic},
                {"translation", v.translation},
                {"note", v.note},
                {"timestamp", std::to_string(v.createdAtUnix)},
                {"createdAtUnix", v.createdAtUnix}
            });
        }
        return {{"success", true}, {"items", items}};
    });

    mb.registerHandler("translate.toggleVocab", [](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid request"}};
        }
        const std::string word = params.value("word", std::string{});
        const std::string phonetic = params.value("phonetic", std::string{});
        const std::string translation = params.value("translation", std::string{});
        const std::string note = params.value("note", std::string{});
        if (word.empty()) {
            return {{"success", false}, {"error", "word is required"}};
        }
        bool saved = false;
        const bool ok = tools3000::core::translate::TranslateVault::instance().toggleVocab(
            word, phonetic, translation, note, &saved);
        const auto total = tools3000::core::translate::TranslateVault::instance().listVocab().size();
        if (ok) {
            tools3000::core::MessageBridge::instance().pushEvent("translate:vocabChanged", {
                {"action", saved ? "add" : "remove"}, {"word", word},
                {"saved", saved}, {"count", static_cast<uint64_t>(total)}
            });
        }
        return {{"success", ok}, {"saved", saved}, {"count", static_cast<uint64_t>(total)}};
    });

    mb.registerHandler("translate.exportVocab", [](const nlohmann::json& params) -> nlohmann::json {
        using namespace tools3000::core::translate;
        const std::string fmt = params.is_object() ? params.value("format", std::string{"csv"}) : std::string{"csv"};
        const bool isAnki = (fmt == "anki" || fmt == "txt");
        const auto entries = TranslateVault::instance().listVocab();
        const std::string payload = isAnki
            ? TranslateVault::formatVocabAsAnkiTsv(entries)
            : TranslateVault::formatVocabAsCsv(entries, true);

        std::wstring targetPathW;
        if (params.is_object() && params.contains("path") && params["path"].is_string() &&
            !params["path"].get_ref<const std::string&>().empty()) {
            targetPathW = tools3000::core::WinUtils::utf8ToWstring(params["path"].get<std::string>());
        } else {
            tools3000::core::FileDialogRequest req;
            req.mode = tools3000::core::FileDialogMode::SaveFile;
            req.title = isAnki
                ? tools3000::core::trW(L"导出 Anki 生词本", L"Export Vocabulary for Anki")
                : tools3000::core::trW(L"导出 CSV 生词本", L"Export Vocabulary as CSV");
            req.defaultFileName = isAnki ? L"Tools3000_Vocabulary_Anki.txt" : L"Tools3000_Vocabulary.csv";
            req.defaultExtension = isAnki ? L"txt" : L"csv";
            req.filters = isAnki
                ? std::vector<tools3000::core::FileDialogFilterSpec>{{L"Anki Text (*.txt)", L"*.txt"}}
                : std::vector<tools3000::core::FileDialogFilterSpec>{{L"CSV (*.csv)", L"*.csv"}};
            const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
            if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
                return {{"success", true}, {"cancelled", true}, {"path", ""}, {"count", static_cast<uint64_t>(entries.size())}};
            }
            targetPathW = dlgRes.selectedPath.wstring();
        }
        const bool wrote = tools3000::core::WinUtils::atomicWriteFileWithFlush(targetPathW, payload);
        return {
            {"success", wrote},
            {"cancelled", false},
            {"path", tools3000::core::WinUtils::wstringToUtf8(targetPathW)},
            {"count", static_cast<uint64_t>(entries.size())},
            {"error", wrote ? "" : "failed to write vocabulary file"}
        };
    });

    mb.registerHandler("ocr.recognizeVlm", [](const nlohmann::json& params) -> nlohmann::json {
        using namespace tools3000::core::translate;
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid request"}};
        }
        std::string b64 = params.value("base64Png", std::string{});
        if (b64.empty() && params.contains("imagePath") && params["imagePath"].is_string()) {
            const auto imgPath = std::filesystem::path(
                tools3000::core::WinUtils::utf8ToWstring(params["imagePath"].get<std::string>()));
            cv::Mat mat;
            if (PinImageContextMenu::loadImageFileAsBgra(imgPath, mat) && !mat.empty()) {
                std::vector<uint8_t> pngBuf;
                if (cv::imencode(".png", mat, pngBuf) && !pngBuf.empty()) {
                    b64 = tools3000::core::WinUtils::base64Encode(pngBuf);
                }
            }
        }
        if (b64.empty()) {
            return {{"success", false}, {"error", "image data is required"}};
        }
        const std::string modeStr = params.value("mode", std::string{"general"});
        VlmOcrMode mode = VlmOcrMode::General;
        if (modeStr == "formula") mode = VlmOcrMode::Formula;
        else if (modeStr == "table") mode = VlmOcrMode::Table;
        else if (modeStr == "handwriting") mode = VlmOcrMode::Handwriting;

        const auto settings = TranslationService::instance().loadSettings();
        const auto res = VlmVisionOcr::recognizePngBase64(b64, settings, mode);
        return {
            {"success", res.success},
            {"text", res.text},
            {"provider", res.providerName},
            {"elapsedMs", res.elapsedMs},
            {"errorCode", res.errorCode},
            {"error", res.errorDetail.empty() ? res.errorCode : res.errorDetail}
        };
    });

    mb.registerHandler("translate.testConnection", [](const nlohmann::json& params) -> nlohmann::json {
        return translate_bridge::handleTestConnection(params);
    });

    auto serializeModelStatus = []() -> nlohmann::json {
        const auto st = tools3000::ocr::DeepOcrEngine::instance().getModelStatus();
        nlohmann::json packsJson = nlohmann::json::array();
        for (const auto& p : st.scriptPacks) {
            packsJson.push_back({
                {"id", p.id},
                {"installed", p.installed},
                {"downloading", p.downloading},
                {"fileBytes", p.fileBytes},
                {"estimatedBytes", p.estimatedBytes}
            });
        }
        return {
            {"installed", st.installed},
            {"serverInstalled", st.serverInstalled},
            {"engineGeneration", st.engineGeneration},
            {"upgradeAvailable", st.upgradeAvailable},
            {"downloading", st.downloading},
            {"downloadingServer", st.downloadingServer},
            {"downloadingScriptPack", st.downloadingScriptPack},
            {"progressPercent", st.progressPercent},
            {"downloadedBytes", st.downloadedBytes},
            {"totalBytes", st.totalBytes},
            {"serverTotalBytes", st.serverTotalBytes},
            {"speedBytesPerSec", st.speedBytesPerSec},
            {"activeMirrorHost", st.activeMirrorHost},
            {"mirrorIndex", st.mirrorIndex},
            {"mirrorTotal", st.mirrorTotal},
            {"phase", st.phase},
            {"modelTier", st.modelTier},
            {"activeModelTier", st.activeModelTier},
            {"scriptMode", st.scriptMode},
            {"scriptPacks", std::move(packsJson)},
            {"state", st.state},
            {"currentFile", st.currentFile},
            {"modelDir", st.modelDir},
            {"error", st.error},
            {"safeCpuMode", tools3000::ocr::OcrWorkerClient::instance().isSafeCpuModeLatched()},
            {"safeCpuCooldownRemainingSec", tools3000::ocr::OcrWorkerClient::instance().safeCpuCooldownRemainingSeconds()},
            {"computeBackend", tools3000::ocr::DeepOcrEngine::instance().configuredComputeBackend()},
            {"workerIdleMinutes", tools3000::worker::normalizeOcrWorkerIdleMinutes(tools3000::core::ConfigManager::instance().get<int>("/ocr/workerIdleMinutes", tools3000::worker::Constants::kOcrWorkerIdleMinutesAuto))},
            {"activeBackend", tools3000::ocr::DeepOcrEngine::instance().lastActiveBackendName()},
            {"gpuDemotedByProbe", tools3000::ocr::OcrWorkerClient::instance().isGpuDemotedByProbeCache()},
            {"downloadManifest", tools3000::ocr::DeepOcrEngine::instance().buildOfflineDownloadManifestJson()}
        };
    };

    mb.registerHandler("ocr.testCustomVlm", [](const nlohmann::json& params) -> nlohmann::json {
        using namespace tools3000::core::translate;
        const bool isZh = tools3000::core::isUiLanguageChinese();
        auto trimStr = [](std::string s) -> std::string {
            size_t b = 0;
            while (b < s.size() && std::isspace(static_cast<unsigned char>(s[b]))) ++b;
            size_t e = s.size();
            while (e > b && std::isspace(static_cast<unsigned char>(s[e - 1]))) --e;
            return s.substr(b, e - b);
        };
        auto localizeVlmError = [isZh](const std::string& code, const std::string& detail) -> std::string {
            if (code == "missing_base_url") {
                return isZh
                    ? "请先填写 OpenAI 兼容接口地址 (Base URL)"
                    : "Please enter an OpenAI-compatible Base URL";
            }
            if (code == "invalid_base_url") {
                return isZh
                    ? "接口地址格式无效，请填写以 https:// 或 http:// 开头的完整地址"
                    : "Invalid Base URL format; use a valid https:// or http:// URL";
            }
            if (code == "missing_model") {
                return isZh
                    ? "请先填写多模态识图模型名称 (如 qwen-vl-max / gpt-4o / llava)"
                    : "Please specify a vision model name (e.g. gpt-4o, qwen-vl-max, llava)";
            }
            if (code == "missing_api_key") {
                return isZh
                    ? "非本机接口需要填写 API Key（或开启复用 AI 翻译凭据）"
                    : "API key is required for non-local endpoints (or enable reusing AI translation credentials)";
            }
            if (code == "vlm_model_required") {
                return isZh
                    ? "当前端点仅支持纯文本，请配置支持图像输入的多模态模型接口"
                    : "This endpoint is text-only; configure a vision-capable multimodal endpoint";
            }
            if (code == "auth_failed") {
                return isZh
                    ? "API Key 鉴权失败 (401/403)，请检查密钥或模型访问权限"
                    : "Authentication failed (401/403); verify API key and model permissions";
            }
            if (code == "rate_limited") {
                return isZh
                    ? "上游接口触发限流 (429)，请稍后重试"
                    : "Upstream API rate-limited (429); please retry shortly";
            }
            if (code == "network") {
                return std::string(isZh
                    ? "网络连接失败或请求超时，请检查网络、代理与接口地址"
                    : "Network connection failed or timed out; check connectivity, proxy, and endpoint URL") +
                    (detail.empty() ? "" : (" (" + detail + ")"));
            }
            if (code == "http_error") {
                return std::string(isZh
                    ? "接口返回 HTTP 错误，请确认该模型支持视觉图片输入"
                    : "Endpoint returned an HTTP error; confirm the model supports image input") +
                    (detail.empty() ? "" : (" (" + detail + ")"));
            }
            if (code == "invalid_response" || code == "empty_response") {
                return isZh
                    ? "模型返回了空内容或无法解析的响应格式"
                    : "Model returned empty or unparseable response content";
            }
            return detail.empty() ? code : (code + ": " + detail);
        };

        CustomVlmConfig cfg = tools3000::ocr::OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/false);
        if (params.is_object()) {
            if (params.contains("baseUrl") && params["baseUrl"].is_string()) {
                cfg.baseUrl = trimStr(params["baseUrl"].get<std::string>());
            } else if (params.contains("customVlmBaseUrl") && params["customVlmBaseUrl"].is_string()) {
                cfg.baseUrl = trimStr(params["customVlmBaseUrl"].get<std::string>());
            }
            if (params.contains("model") && params["model"].is_string()) {
                cfg.model = trimStr(params["model"].get<std::string>());
            } else if (params.contains("customVlmModel") && params["customVlmModel"].is_string()) {
                cfg.model = trimStr(params["customVlmModel"].get<std::string>());
            }
            if (params.contains("reuseTranslateCreds") && params["reuseTranslateCreds"].is_boolean()) {
                cfg.reuseTranslateCreds = params["reuseTranslateCreds"].get<bool>();
            } else if (params.contains("customVlmReuseTranslateCreds") && params["customVlmReuseTranslateCreds"].is_boolean()) {
                cfg.reuseTranslateCreds = params["customVlmReuseTranslateCreds"].get<bool>();
            }
            if (params.contains("timeoutMs") && params["timeoutMs"].is_number_integer()) {
                cfg.timeoutMs = std::clamp(params["timeoutMs"].get<int>(), 3000, 60000);
            }
            const bool explicitClearKey = params.value("clearApiKey", false) || params.value("clearCustomVlmApiKey", false);
            if (explicitClearKey) {
                cfg.apiKey.clear();
            } else if (params.contains("apiKey") && params["apiKey"].is_string()) {
                const std::string suppliedKey = trimStr(params["apiKey"].get<std::string>());
                if (!suppliedKey.empty()) cfg.apiKey = suppliedKey;
            } else if (params.contains("customVlmApiKey") && params["customVlmApiKey"].is_string()) {
                const std::string suppliedKey = trimStr(params["customVlmApiKey"].get<std::string>());
                if (!suppliedKey.empty()) cfg.apiKey = suppliedKey;
            }
        }

        if (cfg.reuseTranslateCreds || (cfg.apiKey.empty() && cfg.baseUrl.empty())) {
            const auto tr = TranslationService::instance().loadSettings();
            if (cfg.baseUrl.empty() && !tr.openaiBaseUrl.empty() &&
                !TranslationService::isKeylessPublicOpenAiUrl(tr.openaiBaseUrl)) {
                cfg.baseUrl = tr.openaiBaseUrl;
            }
            if (cfg.apiKey.empty() && !tr.openaiApiKey.empty()) {
                cfg.apiKey = tr.openaiApiKey;
            }
        }

        std::string precheckCode;
        if (!tools3000::ocr::OcrEngine::isCustomVlmConfigReady(cfg, &precheckCode)) {
            return {
                {"success", false},
                {"latencyMs", 0},
                {"recognizedText", ""},
                {"lineCount", 0},
                {"hasBboxes", false},
                {"model", cfg.model},
                {"errorCode", precheckCode},
                {"error", localizeVlmError(precheckCode, "")}
            };
        }

        // 在内存中用 Win32 GDI 渲染清晰的中英双语测试位图，零磁盘读写
        constexpr int kTestW = 520;
        constexpr int kTestH = 160;
        cv::Mat testMat(kTestH, kTestW, CV_8UC3, cv::Scalar(255, 255, 255));
        {
            HDC hdcScreen = GetDC(nullptr);
            HDC hdcMem = hdcScreen ? CreateCompatibleDC(hdcScreen) : nullptr;
            BITMAPINFO bmi{};
            bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
            bmi.bmiHeader.biWidth = kTestW;
            bmi.bmiHeader.biHeight = -kTestH;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            void* bits = nullptr;
            HBITMAP hDib = hdcMem ? CreateDIBSection(hdcMem, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0) : nullptr;
            if (hdcMem && hDib && bits) {
                HGDIOBJ oldBmp = SelectObject(hdcMem, hDib);
                RECT fullRc{0, 0, kTestW, kTestH};
                HBRUSH whiteBrush = CreateSolidBrush(RGB(255, 255, 255));
                FillRect(hdcMem, &fullRc, whiteBrush);
                DeleteObject(whiteBrush);

                SetBkMode(hdcMem, TRANSPARENT);
                SetTextColor(hdcMem, RGB(20, 24, 31));
                HFONT hFont = CreateFontW(
                    -34, 0, 0, 0, FW_SEMIBOLD, FALSE, FALSE, FALSE,
                    DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY, DEFAULT_PITCH | FF_SWISS, L"Microsoft YaHei UI");
                HGDIOBJ oldFont = hFont ? SelectObject(hdcMem, hFont) : nullptr;

                RECT line1Rc{24, 24, kTestW - 24, 78};
                RECT line2Rc{24, 86, kTestW - 24, 140};
                DrawTextW(hdcMem, L"Tools3000 OCR Test", -1, &line1Rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                DrawTextW(hdcMem, L"视觉识图测试 2026", -1, &line2Rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                if (oldFont) SelectObject(hdcMem, oldFont);
                if (hFont) DeleteObject(hFont);
                GdiFlush();

                cv::Mat bgra(kTestH, kTestW, CV_8UC4, bits);
                cv::cvtColor(bgra, testMat, cv::COLOR_BGRA2BGR);

                SelectObject(hdcMem, oldBmp);
                DeleteObject(hDib);
            }
            if (hdcMem) DeleteDC(hdcMem);
            if (hdcScreen) ReleaseDC(nullptr, hdcScreen);
        }

        const auto res = tools3000::ocr::OcrEngine::recognizeWithCustomVlm(testMat, cfg);
        return {
            {"success", res.success},
            {"latencyMs", res.elapsedMs},
            {"recognizedText", res.rawText},
            {"lineCount", static_cast<int>(res.lines.size())},
            {"hasBboxes", res.hasBboxes},
            {"model", res.modelUsed.empty() ? cfg.model : res.modelUsed},
            {"errorCode", res.errorCode},
            {"error", res.success ? "" : localizeVlmError(res.errorCode, res.errorDetail)}
        };
    });

    mb.registerHandler("ocr.getStatus", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
        const auto& ocr = tools3000::ocr::OcrEngine::instance();
        const bool deepInstalled = tools3000::ocr::DeepOcrEngine::instance().isModelInstalled();
        const auto customVlm = tools3000::ocr::OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/true);
        const bool customVlmReady = customVlm.enabled &&
                                    tools3000::ocr::OcrEngine::isCustomVlmConfigReady(customVlm);
        const std::string engPref = tools3000::core::ConfigManager::instance().get<std::string>("/ocr/engine", "auto");
        const std::string effectiveEngine = customVlmReady
            ? "custom_vlm"
            : (((engPref == "auto" || engPref == "ppocr_v4") && deepInstalled)
                ? "ppocr_v4"
                : "windows");
        return {
            {"available", ocr.isAvailable()},
            {"windowsOcrAvailable", ocr.isWindowsOcrAvailable()},
            {"deepOcrInstalled", deepInstalled},
            {"customVlmEnabled", customVlm.enabled},
            {"customVlmConfigured", customVlmReady},
            {"customVlmModel", customVlm.model},
            {"effectiveEngine", effectiveEngine},
            {"modelStatus", serializeModelStatus()}
        };
    });

    mb.registerHandler("ocr.getModelStatus", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
        return serializeModelStatus();
    });

    mb.registerHandler("ocr.downloadModel", [serializeModelStatus](const nlohmann::json& params) -> nlohmann::json {
        std::string tier = "mobile";
        if (params.is_object() && params.contains("tier") && params["tier"].is_string()) {
            const std::string reqTier = params["tier"].get<std::string>();
            if (reqTier == "server") {
                tier = "server";
            }
        }
        const bool started = tools3000::ocr::DeepOcrEngine::instance().startModelDownload(tier);
        return {
            {"success", started},
            {"modelStatus", serializeModelStatus()}
        };
    });

    mb.registerHandler("ocr.cancelModelDownload", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
        tools3000::ocr::DeepOcrEngine::instance().cancelModelDownload();
        return {
            {"success", true},
            {"modelStatus", serializeModelStatus()}
        };
    });

    mb.registerHandler("ocr.deleteServerModel", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
        const bool deleted = tools3000::ocr::DeepOcrEngine::instance().deleteServerModel();
        return {
            {"success", deleted},
            {"modelStatus", serializeModelStatus()}
        };
    });

    mb.registerHandler("ocr.downloadScriptPack", [serializeModelStatus](const nlohmann::json& params) -> nlohmann::json {
        std::string packId;
        if (params.is_object() && params.contains("packId") && params["packId"].is_string()) {
            packId = params["packId"].get<std::string>();
        }
        const bool started = !packId.empty() &&
                             tools3000::ocr::DeepOcrEngine::instance().startScriptPackDownload(packId);
        return {
            {"success", started},
            {"modelStatus", serializeModelStatus()}
        };
    });

    mb.registerHandler("ocr.deleteScriptPack", [serializeModelStatus](const nlohmann::json& params) -> nlohmann::json {
        std::string packId;
        if (params.is_object() && params.contains("packId") && params["packId"].is_string()) {
            packId = params["packId"].get<std::string>();
        }
        const bool deleted = !packId.empty() &&
                             tools3000::ocr::DeepOcrEngine::instance().deleteScriptPack(packId);
        return {
            {"success", deleted},
            {"modelStatus", serializeModelStatus()}
        };
    });

    mb.registerHandler("ocr.importOfflinePack", [serializeModelStatus](const nlohmann::json& params) -> nlohmann::json {
        std::vector<std::wstring> inputPaths = extractPathsFromImportParams(params);
        const bool pickFolder = params.is_object() && params.value("pickFolder", false);
        if (inputPaths.empty()) {
            const bool isZh = tools3000::core::isUiLanguageChinese();
            const std::wstring dlgTitle = pickFolder
                ? tools3000::core::trWCstrFor(isZh, L"选择包含离线 OCR 模型的文件夹", L"Select folder containing offline OCR models")
                : tools3000::core::trWCstrFor(isZh, L"选择离线 OCR 模型文件 (.onnx / .zip)", L"Select offline OCR model files (.onnx / .zip)");
            inputPaths = pickOfflineModelPathsViaDialog(pickFolder, dlgTitle, /*allowMultiSelect=*/true);
            if (inputPaths.empty()) {
                const auto stJson = serializeModelStatus();
                return {
                    {"success", false},
                    {"cancelled", true},
                    {"importedCount", 0},
                    {"importedFiles", nlohmann::json::array()},
                    {"summary", ""},
                    {"status", stJson},
                    {"modelStatus", stJson},
                    {"error", ""}
                };
            }
        }
        std::string summary;
        std::string err;
        std::vector<std::string> importedFiles;
        const bool ok = tools3000::ocr::DeepOcrEngine::instance().importOfflineFiles(
            inputPaths, summary, err, &importedFiles);
        const auto stJson = serializeModelStatus();
        return {
            {"success", ok},
            {"cancelled", false},
            {"importedCount", static_cast<int>(importedFiles.size())},
            {"importedFiles", importedFiles},
            {"summary", summary},
            {"status", stJson},
            {"modelStatus", stJson},
            {"error", err}
        };
    });

    mb.registerHandler("ocr.rescanModels", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
        tools3000::ocr::DeepOcrEngine::instance().rescanModels();
        const auto stJson = serializeModelStatus();
        return {
            {"success", true},
            {"status", stJson},
            {"modelStatus", stJson}
        };
    });

    mb.registerHandler("ocr.resetSafeCpuMode", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
        tools3000::ocr::OcrWorkerClient::instance().resetSafeCpuMode();
        tools3000::ocr::DeepOcrEngine::instance().resetGpuRuntimeBlacklist();
        const auto stJson = serializeModelStatus();
        return {
            {"success", true},
            {"status", stJson},
            {"modelStatus", stJson}
        };
    });

    mb.registerHandler("ocr.recognizeImageFile", [](const nlohmann::json& params) -> nlohmann::json {
        std::string path = params.value("path", "");
        if (path.empty()) return {{"success", false}, {"error", "path is required"}};
        const auto page = tools3000::ocr::OcrEngine::instance().recognizeImageFilePage(path);
        std::string text;
        const tools3000::ocr::OcrResult* prevLine = nullptr;
        for (const auto& r : page.lines) {
            if (r.text.empty()) continue;
            if (!text.empty() && prevLine != nullptr) {
                if (!tools3000::ocr::OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
                        text, r.text, &prevLine->box, &r.box)) {
                    text += '\n';
                }
            }
            text += r.text;
            prevLine = &r;
        }
        const auto& ocrCfg = tools3000::core::ConfigManager::instance();
        bool copy = params.value("copyToClipboard", ocrCfg.get<bool>("/ocr/copyResult", true));
        const std::string lineBreakMode = (params.contains("lineBreakMode") && params["lineBreakMode"].is_string())
            ? tools3000::ocr::OcrEngine::normalizeLineBreakMode(params["lineBreakMode"].get<std::string>())
            : loadOcrLineBreakMode(ocrCfg);
        const std::string formattedText =
            tools3000::ocr::formatOcrTextForClipboardWithSource(
                text, tools3000::ocr::OcrTextSource::Body, lineBreakMode, &page.lines);
        if (copy && !formattedText.empty()) tools3000::core::WinUtils::copyToClipboard(formattedText);
        return {
            {"success", true},
            {"text", formattedText},
            {"copied", copy && !formattedText.empty()},
            {"activeEngine", page.activeEngine},
            {"usedCustomVlm", page.usedCustomVlm},
            {"customVlmAttempted", page.customVlmAttempted},
            {"hasBboxes", page.customVlmHasBboxes},
            {"fallbackReason", page.fallbackReason},
            {"lineCount", static_cast<int>(page.lines.size())},
            {"elapsedMs", page.elapsedMs}
        };
    });

    mb.registerHandler("ocr.openResultWindow", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        const std::string text = params.value("text", "");
        bool hasAnchor = false;
        RECT anchorRc{};
        if (params.contains("anchorRect") && params["anchorRect"].is_object()) {
            const auto& ar = params["anchorRect"];
            anchorRc.left = ar.value("left", 0);
            anchorRc.top = ar.value("top", 0);
            anchorRc.right = ar.value("right", 0);
            anchorRc.bottom = ar.value("bottom", 0);
            hasAnchor = (anchorRc.right > anchorRc.left && anchorRc.bottom > anchorRc.top);
        }
        return callOnUiThread([text, hasAnchor, anchorRc]() -> nlohmann::json {
            auto& win = tools3000::ocr::OcrResultWindow::instance();
            win.showResult(text, hasAnchor ? &anchorRc : nullptr);
            RECT rc{};
            RECT winRc{};
            if (win.hwnd()) {
                GetClientRect(win.hwnd(), &rc);
                GetWindowRect(win.hwnd(), &winRc);
            }
            const float cw = static_cast<float>((std::max)(1L, rc.right - rc.left));
            return {
                {"success", win.hwnd() != nullptr && IsWindow(win.hwnd())},
                {"lineCount", static_cast<int>(win.lineCount())},
                {"maxScroll", win.maxScroll()},
                {"singleLineFooter", win.isFooterHintSingleLine(cw)},
                {"windowLeft", static_cast<int>(winRc.left)},
                {"windowTop", static_cast<int>(winRc.top)},
                {"windowRight", static_cast<int>(winRc.right)},
                {"windowBottom", static_cast<int>(winRc.bottom)}
            };
        });
    });

    mb.registerHandler("ocr.selectResultRange", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        return callOnUiThread([params]() -> nlohmann::json {
            auto& win = tools3000::ocr::OcrResultWindow::instance();
            if (params.contains("setMergeParagraphs") && params["setMergeParagraphs"].is_boolean()) {
                win.setMergeParagraphs(params["setMergeParagraphs"].get<bool>());
            }
            if (params.value("clear", false)) {
                win.clearSelection();
            } else if (params.value("selectAll", false)) {
                win.selectAll();
            } else if (params.contains("anchorLine") && params.contains("activeLine")) {
                tools3000::ocr::OcrResultWindow::TextPosition anchor{
                    params.value("anchorLine", 0),
                    static_cast<UINT32>((std::max)(0, params.value("anchorOffset", 0)))
                };
                tools3000::ocr::OcrResultWindow::TextPosition caret{
                    params.value("activeLine", 0),
                    static_cast<UINT32>((std::max)(0, params.value("activeOffset", 0)))
                };
                win.setSelectionRange(anchor, caret);
            }
            std::string copiedWord;
            if (params.contains("selectWordLine") && params.contains("selectWordOffset")) {
                copiedWord = win.selectAndCopyWordAt({
                    params.value("selectWordLine", 0),
                    static_cast<UINT32>((std::max)(0, params.value("selectWordOffset", 0)))
                });
            }
            if (params.contains("insertText") && params["insertText"].is_string()) {
                win.insertTextAtCaret(
                    tools3000::core::WinUtils::utf8ToWstring(params["insertText"].get<std::string>()));
            }
            if (params.value("deleteBackward", false)) {
                win.deleteBackwardAtCaret();
            }
            if (params.value("copy", false)) {
                win.copySelectionOrAll();
            }
            RECT rc{};
            if (win.hwnd()) GetClientRect(win.hwnd(), &rc);
            const float cw = static_cast<float>((std::max)(1L, rc.right - rc.left));
            return {
                {"success", true},
                {"lineCount", static_cast<int>(win.lineCount())},
                {"mergeParagraphs", win.isMergeParagraphsEnabled()},
                {"currentText", win.currentTextUtf8()},
                {"copiedWord", copiedWord},
                {"hasSelection", win.hasSelection()},
                {"selectedText", win.selectedTextUtf8()},
                {"scrollY", win.scrollY()},
                {"maxScroll", win.maxScroll()},
                {"singleLineFooter", win.isFooterHintSingleLine(cw)}
            };
        });
    });

    mb.registerHandler("ocr.closeResultWindow", [callOnUiThread](const nlohmann::json&) -> nlohmann::json {
        return callOnUiThread([]() -> nlohmann::json {
            tools3000::ocr::OcrResultWindow::instance().cleanup();
            return {{"success", true}};
        });
    });
}

} // namespace tools3000::capture
