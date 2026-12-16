// ─────────────────────────────────────────────────────────────────────────────
// ScreenCapture.cpp — 屏幕截图核心引擎实现
//
// 截图方案:
//   - 主方案: BitBlt GDI 截图（兼容性最好）
//   - 使用 OpenCV 编码/解码图像
//   - 剪贴板: CF_DIB + CF_BITMAP 双格式写入
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/ScreenCapture.h"
#include "core/i18n/UiI18n.h"
#include "capture/ClipboardUtils.h"
#include "capture/WatermarkRenderer.h"
#include "capture/CaptureBackend.h"
#include "capture/CursorOverlay.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "capture/CaptureOverlay.h"
#include "capture/CaptureInteractionPolicy.h"
#include "core/logger/Logger.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/utils/TraceId.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/WinUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/config/ConfigManager.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrResultWindow.h"
#include "capture/ScrollCapture.h"
#include "capture/ScrollCaptureOverlay.h"
#include "capture/ScrollCaptureEditorOverlay.h"
#include "capture/PinWindow.h"
#include "capture/PinBorderChromeWindow.h"
#include "capture/CaptureHistory.h"
#include "capture/OcrPresentationCoordinator.h"
#include "capture/CaptureFeedbackSound.h"
#include <commdlg.h>
#include <dwmapi.h>
#include <array>
#include <algorithm>
#include "capture/ShortcutHintOverlay.h"
#include "common/AtomicFile.h"

#include <opencv2/opencv.hpp>
#include <chrono>
#include <iomanip>
#include <sstream>
#include <filesystem>
#include <fstream>
#include <thread>

namespace tools3000::capture {

namespace {
void releaseScrollCaptureWorkingSet() {
    tools3000::core::WinUtils::trimWorkingSet();
}

bool useChineseCaptureToast() {
    return tools3000::core::isUiLanguageChinese();
}
} // namespace

ScreenCapture& ScreenCapture::instance() {
    static ScreenCapture inst;
    return inst;
}

bool ScreenCapture::initialize(HINSTANCE hInstance) {
    m_hInstance = hInstance;

    // 初始化截图覆盖层
    auto& overlay = CaptureOverlay::instance();
    overlay.initialize(hInstance);
    overlay.setClosedCallback([this]() { m_capturing.store(false); });
    overlay.setCallback([this](const CaptureRegion& region, const cv::Mat& markedImage,
                               const CaptureCompletion& completion) {
        tools3000::core::TraceId::Scope scope;
        CaptureResult result;
        result.region = region;
        result.imageWidth = markedImage.cols;
        result.imageHeight = markedImage.rows;

        const CaptureOptions activeOpts = m_activeOptions;
        const auto decision = resolveCaptureDeliveryDecision(activeOpts, completion);
        const bool isZh = useChineseCaptureToast();

        // 底片纯净、出口压印：内存直达回调（如 OCR）使用无水印原图 markedImage，保存文件与复制剪贴板自动压印企业/品牌水印
        const bool needsExportWatermark = !markedImage.empty() &&
            (decision.shouldSaveExplicitly || decision.shouldSaveAutomatically ||
             decision.shouldCopyToClipboard || decision.shouldPromptSaveAsFallback);
        const cv::Mat deliverableImage = needsExportWatermark
            ? WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(markedImage)
            : markedImage;
        const bool deliverableMatchesMarked =
            (!deliverableImage.empty() && deliverableImage.data == markedImage.data);

        const bool wantsSave = (decision.shouldSaveExplicitly || decision.shouldSaveAutomatically) && !deliverableImage.empty();
        const auto saveFormat = decision.shouldSaveExplicitly ? completion.format : activeOpts.format;
        const bool isQuickSave = (completion.action == CaptureCompletionAction::QuickSave);

        // 单次极速 PNG 编码复用管线：
        // - 需同时写盘 (PNG) 与复制剪贴板时，只编码一次 sharedPngBytes 供文件保存、剪贴板 PNG/CF_HDROP 与历史记录共享；
        // - 自动保存场景关闭阻塞式 FlushFileBuffers（仍保留完整重解析点校验与原子替换），让首帧交付与剪贴板写入毫秒直达；
        // - 若自动保存为非 PNG 格式（JPG/WebP/BMP）且需复制剪贴板，优先写剪贴板并弹出 Toast，再写非 PNG 文件，不拖慢粘贴手感。
        std::vector<uint8_t> sharedPngBytes;
        const bool needsSharedPng =
            !deliverableImage.empty() &&
            (decision.shouldCopyToClipboard || (wantsSave && saveFormat == ImageFormat::PNG));
        if (needsSharedPng) {
            sharedPngBytes = encodeImage(deliverableImage, ImageFormat::PNG, activeOpts.quality);
        }

        const bool saveBeforeClipboard =
            wantsSave && (decision.shouldSaveExplicitly || saveFormat == ImageFormat::PNG || !decision.shouldCopyToClipboard);
        bool deliverySoundPlayed = false;
        auto performDiskSave = [&]() {
            std::vector<uint8_t> nonPngEncoded;
            const std::vector<uint8_t>* encodedPtr = &sharedPngBytes;
            if (saveFormat != ImageFormat::PNG) {
                nonPngEncoded = encodeImage(deliverableImage, saveFormat, activeOpts.quality);
                encodedPtr = &nonPngEncoded;
            }
            if (encodedPtr && !encodedPtr->empty()) {
                const std::string path = decision.shouldSaveExplicitly
                    ? completion.filePath
                    : activeOpts.savePath.empty()
                        ? generateSavePath(saveFormat)
                        : activeOpts.savePath;
                const bool flushToDisk = decision.shouldSaveExplicitly;
                result.filePath = saveToFile(*encodedPtr, path, saveFormat, flushToDisk);
                if (!result.filePath.empty() && !deliverySoundPlayed) {
                    deliverySoundPlayed = playCaptureFeedbackSound(isQuickSave
                        ? CaptureFeedbackCue::QuickSave
                        : CaptureFeedbackCue::Save);
                }
                if (decision.shouldSaveExplicitly) {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        result.filePath.empty()
                            ? (tools3000::core::trWCstrFor(isZh, L"截图保存失败", L"Failed to save screenshot"))
                            : (tools3000::core::trWCstrFor(isZh, L"截图已保存", L"Screenshot saved"))});
                }
            }
        };

        if (saveBeforeClipboard) {
            performDiskSave();
        }

        // 复制到剪贴板：仅在显式复制 (Copy) 或用户开启了 copyToClipboard 时写入，绝不在关闭开关或快捷键 OCR 时污染剪贴板
        bool copiedOk = false;
        if (decision.shouldCopyToClipboard && !deliverableImage.empty()) {
            const std::wstring widePath = tools3000::core::WinUtils::utf8ToWstring(result.filePath);
            int padX = (deliverableImage.cols > region.width && region.width > 0) ? (deliverableImage.cols - region.width) / 2 : 0;
            int padY = (deliverableImage.rows > region.height && region.height > 0) ? (deliverableImage.rows - region.height) / 2 : 0;
            const std::vector<uint8_t>* preEncoded = sharedPngBytes.empty() ? nullptr : &sharedPngBytes;
            copiedOk = copyToClipboard(deliverableImage, widePath, &region, padX, padY, preEncoded);
            if (copiedOk && !deliverySoundPlayed) {
                deliverySoundPlayed = playCaptureFeedbackSound(isQuickSave
                    ? CaptureFeedbackCue::QuickSave
                    : CaptureFeedbackCue::Copy);
            }
            if (!isQuickSave) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"截图已复制到剪贴板", L"Screenshot copied to clipboard")});
            }
        }

        if (wantsSave && !saveBeforeClipboard) {
            performDiskSave();
        }
        if (isQuickSave) {
            if (result.filePath.empty()) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"截图保存失败", L"Failed to save screenshot")});
            } else if (copiedOk) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"截图已保存并复制到剪贴板", L"Screenshot saved and copied to clipboard")});
            } else {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"截图已保存", L"Screenshot saved")});
            }
        } else if (!decision.shouldCopyToClipboard &&
                   !decision.shouldSaveExplicitly &&
                   decision.shouldSaveAutomatically &&
                   !decision.shouldInvokeMemoryCallback) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                result.filePath.empty()
                    ? (tools3000::core::trWCstrFor(isZh, L"截图保存失败", L"Failed to save screenshot"))
                    : (tools3000::core::trWCstrFor(isZh, L"截图已保存", L"Screenshot saved"))});
        } else if (!decision.shouldCopyToClipboard &&
                   !decision.shouldSaveExplicitly &&
                   !decision.shouldSaveAutomatically &&
                   !decision.shouldInvokeMemoryCallback) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                decision.shouldRecordHistory
                    ? (tools3000::core::trWCstrFor(isZh, L"截图已完成（已存入历史）", L"Screenshot completed (saved to history)"))
                    : (tools3000::core::trWCstrFor(isZh, L"截图已完成", L"Screenshot completed"))});
        }

        if (decision.shouldRecordHistory) {
            const std::vector<uint8_t>* historyPreEncoded =
                (deliverableMatchesMarked && !sharedPngBytes.empty()) ? &sharedPngBytes : nullptr;
            CaptureHistory::instance().push(markedImage, region, result.filePath, historyPreEncoded);
        }

        result.success = true;
        LOG_INFO("截图完成: {}x{}", result.imageWidth, result.imageHeight);

        if (decision.shouldInvokeMemoryCallback && !markedImage.empty()) {
            activeOpts.onImageCaptured(markedImage, region);
        }

        if (m_callback) m_callback(result);
    });

    overlay.setOcrCallback([this](const CaptureRegion& region, const cv::Mat& cropped) {
        if (cropped.empty()) return;
        const bool isZh = useChineseCaptureToast();
        const uint64_t myGen = m_ocrGeneration.fetch_add(1, std::memory_order_acq_rel) + 1;
        m_ocrRunning.store(true, std::memory_order_release);

        auto& cfg = tools3000::core::ConfigManager::instance();
        const bool shiftHeld = (GetKeyState(VK_SHIFT) < 0);
        const OcrCapturePresentation presentation = shiftHeld
            ? OcrCapturePresentation::SilentCopy
            : loadOcrCapturePresentation(cfg);

        cv::Mat img = cropped.clone();
        CaptureRegion capturedReg = region;
        RECT anchorRc{
            capturedReg.x,
            capturedReg.y,
            capturedReg.x + (std::max)(1, capturedReg.width),
            capturedReg.y + (std::max)(1, capturedReg.height)
        };

        // 原地无痕浮层模式：直接由独立浮层接管异步识别（绝不进入 PinWindow 贴图池）
        if (presentation == OcrCapturePresentation::Ephemeral) {
            m_ocrRunning.store(false, std::memory_order_release);
            TransientResultOverlay::create(
                img, anchorRc, TransientResultOverlay::Mode::Ocr,
                buildTransientOverlayCallbacks(), /*startAsyncWork=*/true);
            return;
        }

        const bool usePin = (presentation == OcrCapturePresentation::Pin);
        const bool useWorkbench = (presentation == OcrCapturePresentation::Workbench);
        const bool showResultWindow = useWorkbench ||
            (usePin && cfg.get<bool>("/ocr/showResultWindow", true));

        std::weak_ptr<PinWindow> weakLivePin;
        if (usePin) {
            auto livePin = PinWindow::create(
                img, capturedReg.x, capturedReg.y, 0.0f, {}, {}, {}, /*autoStartLiveOcr=*/false);
            if (livePin) {
                livePin->setOcrInFlightForTest(true);
                if (livePin->hwnd() && IsWindow(livePin->hwnd())) {
                    GetWindowRect(livePin->hwnd(), &anchorRc);
                    InvalidateRect(livePin->hwnd(), nullptr, FALSE);
                }
                weakLivePin = livePin;
            }
        }

        if (useWorkbench) {
            tools3000::ocr::OcrResultWindow::instance().showWorkbenchLoading(img, &anchorRc);
        } else if (showResultWindow) {
            tools3000::ocr::OcrResultWindow::instance().showResult(
                tools3000::core::trUtf8CstrFor(isZh, "正在识别...", "Recognizing..."),
                &anchorRc);
        } else if (!usePin) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(isZh, L"正在识别...", L"Recognizing...")});
        }

        std::string traceId = tools3000::core::TraceId::current();
        std::jthread prevWorker = std::move(m_ocrWorker);
        m_ocrWorker = std::jthread([this, prev = std::move(prevWorker), img = std::move(img),
                                    weakLivePin, anchorRc, presentation, usePin, useWorkbench,
                                    myGen, traceId]() mutable {
            if (prev.joinable()) {
                prev.join();
            }
            if (m_ocrGeneration.load(std::memory_order_acquire) != myGen) {
                if (weakLivePin.lock()) {
                    tools3000::core::MainThreadDispatcher::instance().post([weakLivePin]() {
                        if (auto stalePin = weakLivePin.lock()) {
                            stalePin->setOcrInFlightForTest(false);
                        }
                    });
                }
                return;
            }

            tools3000::core::TraceId::setCurrent(traceId);
            const bool zh = useChineseCaptureToast();
            std::string displayText;
            bool recognizedNonEmpty = false;
            bool copiedToClipboard = false;
            bool recognitionFailed = false;
            tools3000::ocr::OcrPageExtraction page;
            try {
                page = tools3000::ocr::OcrEngine::instance().extractPage(img);
                std::string fullText;
                for (const auto& r : page.lines) fullText += r.text + "\r\n";
                if (fullText.empty() && !page.qrCodes.empty()) {
                    for (const auto& q : page.qrCodes) fullText += q.text + "\r\n";
                }
                if (!fullText.empty()) {
                    recognizedNonEmpty = true;
                    const bool shouldCopy = shouldCopyOcrResultToClipboard(
                        presentation,
                        tools3000::core::ConfigManager::instance().get<bool>("/ocr/copyResult", true));
                    if (m_ocrGeneration.load(std::memory_order_acquire) == myGen && shouldCopy) {
                        tools3000::core::WinUtils::copyToClipboard(fullText);
                        copiedToClipboard = true;
                    }
                    LOG_INFO("OCR 提取完成, 行数={}", page.lines.size());
                    displayText = std::move(fullText);
                } else {
                    LOG_WARN("OCR 未提取到文字");
                    displayText = tools3000::core::trUtf8CstrFor(zh, "未识别到文字", "No text recognized");
                }
            } catch (const std::exception& e) {
                LOG_ERROR("OCR(覆盖层) 异常: {}", e.what());
                recognitionFailed = true;
                displayText = tools3000::core::trUtf8CstrFor(zh, "识别失败", "Recognition failed");
            } catch (...) {
                LOG_ERROR("OCR(覆盖层) 未知异常");
                recognitionFailed = true;
                displayText = tools3000::core::trUtf8CstrFor(zh, "识别失败", "Recognition failed");
            }

            if (m_ocrGeneration.load(std::memory_order_acquire) != myGen) {
                if (weakLivePin.lock()) {
                    tools3000::core::MainThreadDispatcher::instance().post([weakLivePin]() {
                        if (auto stalePin = weakLivePin.lock()) {
                            stalePin->setOcrInFlightForTest(false);
                        }
                    });
                }
                return;
            }
            m_ocrRunning.store(false, std::memory_order_release);

            const bool hasLiveContent = !page.lines.empty() || !page.qrCodes.empty();
            std::wstring ocrBadge;
            std::wstring ocrDetail;
            tools3000::ocr::OcrEngine::formatEngineProvenance(
                page.engineSources, page.elapsedMs, zh, ocrBadge, ocrDetail);
            if (useWorkbench) {
                tools3000::core::MainThreadDispatcher::instance().post(
                    [img = std::move(img), page = std::move(page),
                     text = std::move(displayText), anchorRc,
                     ocrBadge = std::move(ocrBadge), ocrDetail = std::move(ocrDetail)]() mutable {
                        auto payload = buildOcrWorkbenchPayload(
                            img, std::move(page), std::move(text),
                            std::move(ocrBadge), std::move(ocrDetail));
                        tools3000::ocr::OcrResultWindow::instance().showWorkbenchResult(payload, &anchorRc);
                    });
            } else if (usePin) {
                const bool shouldShowPanel = tools3000::core::ConfigManager::instance().get<bool>("/ocr/showResultWindow", true);
                tools3000::core::MainThreadDispatcher::instance().post(
                    [weakLivePin, hasLiveContent, anchorRc,
                     lines = std::move(page.lines), qrs = std::move(page.qrCodes),
                     sources = std::move(page.engineSources), elapsedMs = page.elapsedMs,
                     ocrBadge = std::move(ocrBadge), ocrDetail = std::move(ocrDetail),
                     shouldShowPanel, text = displayText]() mutable {
                        RECT currentAnchor = anchorRc;
                        if (auto pin = weakLivePin.lock()) {
                            if (hasLiveContent) {
                                pin->injectRecognizedPage(std::move(lines), std::move(qrs), std::move(sources), elapsedMs);
                                if (pin->hwnd() && IsWindow(pin->hwnd())) {
                                    GetWindowRect(pin->hwnd(), &currentAnchor);
                                }
                            } else {
                                pin->setOcrInFlightForTest(false);
                                pin->close();
                            }
                        }
                        if (shouldShowPanel) {
                            tools3000::ocr::OcrResultWindow::instance().showResult(
                                text, hasLiveContent ? &currentAnchor : nullptr, ocrBadge, ocrDetail);
                        }
                    });
            } else {
                std::wstring toastMsg;
                if (recognitionFailed) {
                    toastMsg = tools3000::core::trWCstrFor(zh, L"识别失败", L"Recognition failed");
                } else if (!recognizedNonEmpty) {
                    toastMsg = tools3000::core::trWCstrFor(zh, L"未识别到文字", L"No text recognized");
                } else if (copiedToClipboard) {
                    toastMsg = tools3000::core::trWCstrFor(zh, L"OCR 识别完成并已复制", L"OCR completed and copied");
                } else {
                    toastMsg = tools3000::core::trWCstrFor(zh, L"OCR 识别完成", L"OCR completed");
                }
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{std::move(toastMsg)});
                tools3000::core::WinUtils::trimWorkingSet();
            }
            (void)presentation;
        });
    });

    overlay.setTranslateCallback([](const CaptureRegion& region, const cv::Mat& cropped) {
        dispatchTranslatedCapture(region, cropped);
    });

    ScrollCapture::instance().setProgressCallback([](const cv::Mat& preview, int frameCount) {
        ScrollCaptureOverlay::instance().updatePreview(preview, frameCount);
    });
    ScrollCapture::instance().setCompletionCallback([this](const ScrollCaptureResult& result) {
        tools3000::core::TraceId::Scope scope;
        tools3000::core::MainThreadDispatcher::instance().post([] {
            ShortcutHintOverlay::instance().hide();
            ScrollCaptureOverlay::instance().hide();
        });
        if (result.cancelled || result.action == ScrollFinishAction::Cancelled) {
            releaseScrollCaptureWorkingSet();
            return;
        }
        if (!result.success || result.stitchedImage.empty()) {
            LOG_ERROR("长截图失败: {}", result.errorMessage);
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                useChineseCaptureToast()
                    ? L"长截图失败，请重试"
                    : L"Scrolling capture failed, please retry"});
            releaseScrollCaptureWorkingSet();
            return;
        }

        // Smartisan 零切屏流：默认 Confirm / Copy / Pin / SaveAs / QuickSave 均按实时胶片舱原位裁切结果直接秒交付；
        // 仅当用户显式点击胶片舱「标注」按钮 (ScrollFinishAction::Annotate) 时，按需携完整原图 + 当前裁切区间打开全功能精修工作台。
        if (result.action == ScrollFinishAction::Annotate) {
            cv::Mat stitchedCopy = result.stitchedImage.clone();
            const int frames = result.frameCount;
            const ScrollCropRange initialCrop{
                result.cropTopRow,
                result.cropBottomRow > 0 ? result.cropBottomRow : result.stitchedImage.rows,
                0,
                result.stitchedImage.cols
            };
            tools3000::core::MainThreadDispatcher::instance().post([this, stitchedCopy, frames, initialCrop]() {
                if (initialCrop.isModified(stitchedCopy.cols, stitchedCopy.rows)) {
                    ScrollCaptureEditorOverlay::instance().setPendingInitialCropRange(initialCrop);
                }
                const bool opened = ScrollCaptureEditorOverlay::instance().show(
                    stitchedCopy, frames,
                    [this](const cv::Mat& editedImg, ScrollFinishAction finalAction, int outFrames) {
                        if (finalAction == ScrollFinishAction::Cancelled || editedImg.empty()) {
                            releaseScrollCaptureWorkingSet();
                            return;
                        }
                        finishScrollCaptureDelivery(editedImg, static_cast<int>(finalAction), outFrames);
                    });
                if (!opened) {
                    finishScrollCaptureDelivery(stitchedCopy, static_cast<int>(ScrollFinishAction::Confirm), frames);
                }
            });
            return;
        }

        finishScrollCaptureDelivery(result.stitchedImage, static_cast<int>(result.action), result.frameCount);
    });

    LOG_INFO("截图引擎已初始化");
    return true;
}

void ScreenCapture::finishScrollCaptureDelivery(const cv::Mat& finalImage, int finishActionCode, int frameCount) {
    if (finalImage.empty()) {
        releaseScrollCaptureWorkingSet();
        return;
    }
    const bool isZh = useChineseCaptureToast();
    const auto action = static_cast<ScrollFinishAction>(finishActionCode);
    const ScrollDeliveryIntent deliveryIntent =
        (action == ScrollFinishAction::Copy)      ? ScrollDeliveryIntent::Copy :
        (action == ScrollFinishAction::QuickSave) ? ScrollDeliveryIntent::QuickSave :
        (action == ScrollFinishAction::Pin)       ? ScrollDeliveryIntent::Pin :
        (action == ScrollFinishAction::SaveAs)    ? ScrollDeliveryIntent::SaveAs :
                                                    ScrollDeliveryIntent::Confirm;
    const auto delivery = resolveScrollCaptureDeliveryDecision(m_activeOptions, deliveryIntent);
    const bool forceSave = (action == ScrollFinishAction::QuickSave);
    const bool shouldCopy = delivery.shouldCopyToClipboard;
    const bool shouldSave = delivery.shouldSaveAutomatically;
    std::vector<uint8_t> sharedPngBytes;
    if (shouldCopy || (shouldSave && m_activeOptions.format == ImageFormat::PNG)) {
        sharedPngBytes = encodeImage(finalImage, ImageFormat::PNG, m_activeOptions.quality);
    }

    std::string savedPath;
    if (shouldSave && m_activeOptions.format == ImageFormat::PNG && !sharedPngBytes.empty()) {
        std::string path = m_activeOptions.savePath.empty()
            ? generateSavePath(m_activeOptions.format)
            : m_activeOptions.savePath;
        savedPath = saveToFile(sharedPngBytes, path, m_activeOptions.format, forceSave);
    }

    bool copied = false;
    if (shouldCopy) {
        const std::wstring wideSavedPath = tools3000::core::WinUtils::utf8ToWstring(savedPath);
        const std::vector<uint8_t>* preEncoded = sharedPngBytes.empty() ? nullptr : &sharedPngBytes;
        copied = copyToClipboard(finalImage, wideSavedPath, nullptr, 0, 0, preEncoded);
    }

    if (shouldSave && m_activeOptions.format != ImageFormat::PNG) {
        auto encoded = encodeImage(finalImage, m_activeOptions.format, m_activeOptions.quality);
        if (!encoded.empty()) {
            std::string path = m_activeOptions.savePath.empty()
                ? generateSavePath(m_activeOptions.format)
                : m_activeOptions.savePath;
            savedPath = saveToFile(encoded, path, m_activeOptions.format, forceSave);
        }
    }
    CaptureRegion historyRegion{};
    historyRegion.width = finalImage.cols;
    historyRegion.height = finalImage.rows;
    if (delivery.shouldRecordHistory) {
        CaptureHistory::instance().push(
            finalImage,
            historyRegion,
            savedPath,
            sharedPngBytes.empty() ? nullptr : &sharedPngBytes);
    }

    if (action == ScrollFinishAction::Pin) {
        cv::Mat pinnedImg = finalImage;
        tools3000::core::MainThreadDispatcher::instance().post([pinnedImg]() {
            POINT cur{};
            GetCursorPos(&cur);
            const HMONITOR mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
            MONITORINFO mi{sizeof(mi)};
            float initialScale = 1.0f;
            int workW = 1920;
            int workH = 1080;
            RECT workRect{0, 0, 1920, 1080};
            if (GetMonitorInfoW(mon, &mi)) {
                workRect = mi.rcWork;
                workW = std::max(1L, workRect.right - workRect.left);
                workH = std::max(1L, workRect.bottom - workRect.top);
            }
            const float maxFitH = static_cast<float>(workH) * 0.84f;
            const float maxFitW = static_cast<float>(workW) * 0.80f;
            if (pinnedImg.rows > maxFitH || pinnedImg.cols > maxFitW) {
                initialScale = std::clamp(
                    std::min(maxFitW / pinnedImg.cols, maxFitH / pinnedImg.rows),
                    0.18f, 1.0f);
            }
            const int dispW = static_cast<int>(std::lround(pinnedImg.cols * initialScale));
            const int dispH = static_cast<int>(std::lround(pinnedImg.rows * initialScale));
            const int spawnX = workRect.left + (workW - dispW) / 2;
            const int spawnY = workRect.top + (workH - dispH) / 2;
            (void)PinWindow::create(
                pinnedImg, spawnX, spawnY,
                0.0f, {}, {}, {}, true, {}, initialScale);
            releaseScrollCaptureWorkingSet();
        });
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            copied
                ? (tools3000::core::trWCstrFor(isZh, L"长截图已贴图并复制", L"Long screenshot pinned and copied"))
                : (tools3000::core::trWCstrFor(isZh, L"长截图已贴图", L"Long screenshot pinned"))});
        LOG_INFO("长截图已保存，共 {} 帧", frameCount);
        return;
    }

    // 仅在显式另存为时弹出文件目录对话框；关闭自动保存后确认长截图不再擅自弹窗
    const bool promptSaveAs = (action == ScrollFinishAction::SaveAs);
    if (promptSaveAs) {
        cv::Mat imgToSave = finalImage;
        const ImageFormat defFmt = m_activeOptions.format;
        const int quality = m_activeOptions.quality;
        const bool recordHistoryOnExplicitSave = m_activeOptions.recordHistory && !delivery.shouldRecordHistory;
        tools3000::core::MainThreadDispatcher::instance().post([this, imgToSave, defFmt, quality, historyRegion, recordHistoryOnExplicitSave]() {
            const wchar_t* defExt = (defFmt == ImageFormat::JPEG) ? L"jpg"
                                  : (defFmt == ImageFormat::BMP)  ? L"bmp"
                                  : (defFmt == ImageFormat::WebP) ? L"webp" : L"png";
            tools3000::core::FileDialogRequest req;
            req.mode = tools3000::core::FileDialogMode::SaveFile;
            req.defaultExtension = defExt;
            req.defaultFileName = buildTimestampedCaptureFileName(L"Tools3000_LongCapture", defExt);
            req.initialDirectory = resolveConfiguredCaptureSaveDirectory();
            req.initialFilterIndex = (defFmt == ImageFormat::JPEG) ? 2u
                                   : (defFmt == ImageFormat::BMP)  ? 3u
                                   : (defFmt == ImageFormat::WebP) ? 4u : 1u;
            req.filters = {
                {L"PNG Image (*.png)", L"*.png"},
                {L"JPEG Image (*.jpg;*.jpeg)", L"*.jpg;*.jpeg"},
                {L"Bitmap (*.bmp)", L"*.bmp"},
                {L"WebP Image (*.webp)", L"*.webp"},
            };
            const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
            if (dlgRes.accepted && !dlgRes.selectedPath.empty()) {
                std::filesystem::path selected = dlgRes.selectedPath;
                ImageFormat chosenFmt = ImageFormat::PNG;
                if (dlgRes.selectedFilterIndex == 2) chosenFmt = ImageFormat::JPEG;
                else if (dlgRes.selectedFilterIndex == 3) chosenFmt = ImageFormat::BMP;
                else if (dlgRes.selectedFilterIndex == 4) chosenFmt = ImageFormat::WebP;
                if (!selected.has_extension()) {
                    selected += (chosenFmt == ImageFormat::JPEG) ? L".jpg"
                              : (chosenFmt == ImageFormat::BMP)  ? L".bmp"
                              : (chosenFmt == ImageFormat::WebP) ? L".webp" : L".png";
                }
                auto encoded = encodeImage(imgToSave, chosenFmt, quality);
                if (!encoded.empty()) {
                    const std::string savedFilePath =
                        saveToFile(encoded, tools3000::core::WinUtils::wstringToUtf8(selected.wstring()), chosenFmt);
                    if (recordHistoryOnExplicitSave && !savedFilePath.empty()) {
                        CaptureHistory::instance().push(imgToSave, historyRegion, savedFilePath);
                    }
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        savedFilePath.empty()
                            ? (useChineseCaptureToast() ? L"截图保存失败" : L"Failed to save screenshot")
                            : (useChineseCaptureToast() ? L"长截图已保存" : L"Long screenshot saved")});
                }
            }
            releaseScrollCaptureWorkingSet();
        });
        LOG_INFO("长截图已保存，共 {} 帧", frameCount);
        return;
    }

    if (forceSave) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            savedPath.empty()
                ? (tools3000::core::trWCstrFor(isZh, L"截图保存失败", L"Failed to save screenshot"))
                : (tools3000::core::trWCstrFor(isZh, L"长截图已保存", L"Long screenshot saved"))});
    } else {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            savedPath.empty()
                ? (copied
                    ? (tools3000::core::trWCstrFor(isZh, L"长截图已复制到剪贴板", L"Long screenshot copied to clipboard"))
                    : (tools3000::core::trWCstrFor(isZh, L"长截图已完成", L"Long screenshot completed")))
                : (tools3000::core::trWCstrFor(isZh, L"长截图已保存", L"Long screenshot saved"))});
    }
    LOG_INFO("长截图已保存，共 {} 帧", frameCount);
    releaseScrollCaptureWorkingSet();
}

void ScreenCapture::shutdown() {
    ScrollCapture::instance().shutdown();
    ScrollCaptureOverlay::instance().hide();
    ScrollCaptureEditorOverlay::instance().hide();
    if (m_ocrWorker.joinable()) m_ocrWorker.join();
    m_ocrRunning.store(false);
    CaptureOverlay::instance().shutdown();
    m_capturing.store(false);
    LOG_INFO("截图引擎已关闭");
}

// ─────────────────────────────────────────────────────────────────────────────
// 截图入口
// ─────────────────────────────────────────────────────────────────────────────

void ScreenCapture::startCapture(const CaptureOptions& options) {
    if (options.autoBypassFullscreen) {
        HWND fg = GetForegroundWindow();
        if (fg && tools3000::core::WinUtils::shouldBypassCaptureForWindow(fg)) {
            LOG_INFO("前台处于全屏独占应用，自动免打扰跳过截图: hwnd=0x{:X}", reinterpret_cast<uintptr_t>(fg));
            return;
        }
    }

    // 防御性状态自愈：如果底层覆盖层已闲置，强制重置 m_capturing 标志
    if (CaptureOverlay::instance().state() == OverlayState::Idle) {
        m_capturing.store(false);
    }

    bool expected = false;
    if (!m_capturing.compare_exchange_strong(expected, true)) {
        LOG_WARN("截图已在进行中");
        return;
    }

    tools3000::core::TraceId::Scope scope;
    m_activeOptions = options;

    // 启动区域选择覆盖层
    CaptureOverlay::instance().startSelection(options);

}

CaptureResult ScreenCapture::captureFullScreen(const CaptureOptions& options) {
    tools3000::core::TraceId::Scope scope;
    LOG_INFO("执行全屏截图");

    // 获取虚拟屏幕区域（多显示器）
    CaptureRegion fullRegion;
    fullRegion.x = GetSystemMetrics(SM_XVIRTUALSCREEN);
    fullRegion.y = GetSystemMetrics(SM_YVIRTUALSCREEN);
    fullRegion.width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    fullRegion.height = GetSystemMetrics(SM_CYVIRTUALSCREEN);

    return captureRegion(fullRegion, options);
}

CaptureResult ScreenCapture::captureWindow(HWND hwnd, const CaptureOptions& options) {
    tools3000::core::TraceId::Scope scope;

    if (!hwnd) {
        hwnd = GetForegroundWindow();
    }
    if (!hwnd || !IsWindow(hwnd)) {
        return { false, "", {}, 0, 0, useChineseCaptureToast() ? "无效的窗口句柄" : "Invalid window handle" };
    }

    RECT rc{};
    if (FAILED(DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &rc, sizeof(rc))) ||
        rc.right <= rc.left || rc.bottom <= rc.top) {
        if (!GetWindowRect(hwnd, &rc)) {
            return { false, "", {}, 0, 0, useChineseCaptureToast() ? "获取窗口区域失败" : "Failed to query window bounds" };
        }
    }

    // 与虚拟桌面边界求交集，避免最大化/多屏溢出隐形边框导致截取越界
    const int vLeft = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vTop = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vRight = vLeft + GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int vBottom = vTop + GetSystemMetrics(SM_CYVIRTUALSCREEN);
    if (vRight > vLeft && vBottom > vTop) {
        rc.left = (std::max)(rc.left, static_cast<LONG>(vLeft));
        rc.top = (std::max)(rc.top, static_cast<LONG>(vTop));
        rc.right = (std::min)(rc.right, static_cast<LONG>(vRight));
        rc.bottom = (std::min)(rc.bottom, static_cast<LONG>(vBottom));
    }

    CaptureRegion region;
    region.x = rc.left;
    region.y = rc.top;
    region.width = rc.right - rc.left;
    region.height = rc.bottom - rc.top;

    LOG_INFO("截取窗口: hwnd={}, region=({},{})x{}x{}",
             reinterpret_cast<uintptr_t>(hwnd), region.x, region.y, region.width, region.height);

    return captureRegion(region, options);
}

CaptureResult ScreenCapture::captureRegion(const CaptureRegion& region, const CaptureOptions& options) {
    tools3000::core::TraceId::Scope scope;
    CaptureResult result;

    if (!region.isValid() || region.width > 32768 || region.height > 32768) {
        result.errorMessage = useChineseCaptureToast() ? "无效的截图区域" : "Invalid capture region";
        LOG_ERROR("截图失败: {}", result.errorMessage);
        return result;
    }

    m_activeOptions = options;
    const bool isZh = useChineseCaptureToast();

    // 截取屏幕
    tools3000::core::PerfTimer captureTimer("screenshot");
    auto image = captureScreen(region);
    captureTimer.stop();
    if (!image || image->empty()) {
        result.errorMessage = isZh ? "屏幕截图失败" : "Screen capture failed";
        LOG_ERROR("截图失败: {}", result.errorMessage);
        return result;
    }

    result.region = region;
    result.imageWidth = image->cols;
    result.imageHeight = image->rows;

    // 遵循全局导出水印策略（与区域截图交付链一致）
    const bool needsExportWatermark = (options.copyToClipboard || options.saveToFile);
    const cv::Mat deliverableImage = needsExportWatermark
        ? WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(*image)
        : *image;
    const bool deliverableMatchesRaw =
        (!deliverableImage.empty() && deliverableImage.data == image->data);

    std::vector<uint8_t> sharedPngBytes;
    if (options.copyToClipboard || (options.saveToFile && options.format == ImageFormat::PNG)) {
        sharedPngBytes = encodeImage(deliverableImage, ImageFormat::PNG, options.quality);
    }

    bool deliverySoundPlayed = false;

    // 保存到文件（PNG 格式先写盘到 OS 页缓存再供剪贴板 CF_HDROP 复用，0 重复编码）
    if (options.saveToFile && options.format == ImageFormat::PNG && !sharedPngBytes.empty()) {
        std::string path = options.savePath.empty()
            ? generateSavePath(options.format)
            : options.savePath;
        result.filePath = saveToFile(sharedPngBytes, path, options.format, /*flushToDisk=*/false);
        if (!result.filePath.empty()) {
            LOG_INFO("截图已保存: path={}, size={}KB", result.filePath, sharedPngBytes.size() / 1024);
            deliverySoundPlayed = playCaptureFeedbackSound(CaptureFeedbackCue::QuickSave);
        }
    }

    // 复制到剪贴板
    bool copiedOk = false;
    if (options.copyToClipboard) {
        const std::wstring widePath = tools3000::core::WinUtils::utf8ToWstring(result.filePath);
        const std::vector<uint8_t>* preEncoded = sharedPngBytes.empty() ? nullptr : &sharedPngBytes;
        copiedOk = copyToClipboard(deliverableImage, widePath, &region, 0, 0, preEncoded);
        if (copiedOk) {
            LOG_DEBUG("截图已复制到剪贴板");
            if (!deliverySoundPlayed) {
                deliverySoundPlayed = playCaptureFeedbackSound(CaptureFeedbackCue::Copy);
            }
        } else {
            LOG_WARN("复制到剪贴板失败");
        }
    }

    // 非 PNG 格式在复制到剪贴板后再编码落盘
    if (options.saveToFile && options.format != ImageFormat::PNG) {
        auto encoded = encodeImage(deliverableImage, options.format, options.quality);
        if (!encoded.empty()) {
            std::string path = options.savePath.empty()
                ? generateSavePath(options.format)
                : options.savePath;
            result.filePath = saveToFile(encoded, path, options.format, /*flushToDisk=*/false);
            if (!result.filePath.empty()) {
                LOG_INFO("截图已保存: path={}, size={}KB", result.filePath, encoded.size() / 1024);
                if (!deliverySoundPlayed) {
                    deliverySoundPlayed = playCaptureFeedbackSound(CaptureFeedbackCue::QuickSave);
                }
            }
        }
    }

    // 写入截图历史记录
    if (options.recordHistory) {
        const std::vector<uint8_t>* historyPreEncoded =
            (deliverableMatchesRaw && !sharedPngBytes.empty()) ? &sharedPngBytes : nullptr;
        CaptureHistory::instance().push(*image, region, result.filePath, historyPreEncoded);
    }

    result.success = true;
    LOG_INFO("截图完成: {}x{}, format={}", result.imageWidth, result.imageHeight,
             formatExtension(options.format));

    // 静默直抓完成轻盈反馈提示（内存回调模式如 OCR 不打扰用户）
    if (!options.onImageCaptured) {
        std::wstring toastMsg;
        if (!result.filePath.empty() && copiedOk) {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已保存并复制到剪贴板", L"Screenshot saved and copied to clipboard");
        } else if (!result.filePath.empty()) {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已保存", L"Screenshot saved");
        } else if (copiedOk) {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已复制到剪贴板", L"Screenshot copied to clipboard");
        } else if (options.recordHistory) {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已完成（已存入历史）", L"Screenshot completed (saved to history)");
        } else {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已完成", L"Screenshot completed");
        }
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{std::move(toastMsg)});
    } else {
        options.onImageCaptured(*image, region);
    }

    if (m_callback) {
        m_callback(result);
    }

    return result;
}

// ─────────────────────────────────────────────────────────────────────────────
// 统一屏幕截取策略（加速后端 + 降级方案）
// ─────────────────────────────────────────────────────────────────────────────

std::unique_ptr<cv::Mat> ScreenCapture::captureScreen(const CaptureRegion& region) {
    struct ScopedBorderSuspend {
        ScopedBorderSuspend() noexcept { PinBorderChromeWindow::instance().suspendForCapture(); }
        ~ScopedBorderSuspend() noexcept { PinBorderChromeWindow::instance().resumeAfterCapture(); }
    } borderGuard;
    auto backend = createCaptureBackend();
    std::string backendError;
    if (backend && backend->initialize(region, backendError)) {
        CaptureFrameView frame;
        if (backend->capture(frame, backendError) && frame.data && frame.width > 0 && frame.height > 0) {
            if (m_activeOptions.includeCursor) {
                CursorOverlay cursorOverlay;
                cursorOverlay.applyPermanent(frame, region, true);
            }
            auto mat = std::make_unique<cv::Mat>();
            if (frame.format == CapturePixelFormat::Bgr24) {
                *mat = cv::Mat(frame.height, frame.width, CV_8UC3, frame.data, frame.stride).clone();
            } else {
                cv::Mat bgra(frame.height, frame.width, CV_8UC4, frame.data, frame.stride);
                cv::cvtColor(bgra, *mat, cv::COLOR_BGRA2BGR);
            }
            backend->releaseFrame();
            backend->shutdown();
            return mat;
        }
        backend->releaseFrame();
        backend->shutdown();
    }
    return captureScreenBitBlt(region);
}

// ─────────────────────────────────────────────────────────────────────────────
// BitBlt 屏幕截取
// ─────────────────────────────────────────────────────────────────────────────

std::unique_ptr<cv::Mat> ScreenCapture::captureScreenBitBlt(const CaptureRegion& region) {
    struct GdiCaptureGuard {
        HDC screen = nullptr;
        HDC memory = nullptr;
        HBITMAP bitmap = nullptr;
        HGDIOBJ previous = nullptr;
        ~GdiCaptureGuard() {
            if (memory && previous && previous != HGDI_ERROR) SelectObject(memory, previous);
            if (bitmap) DeleteObject(bitmap);
            if (memory) DeleteDC(memory);
            if (screen) ReleaseDC(nullptr, screen);
        }
    } resources;

    resources.screen = GetDC(nullptr);
    if (!resources.screen) {
        LOG_ERROR("获取屏幕 DC 失败, error={}", GetLastError());
        return nullptr;
    }
    resources.memory = CreateCompatibleDC(resources.screen);
    if (!resources.memory) {
        LOG_ERROR("创建截图内存 DC 失败, error={}", GetLastError());
        return nullptr;
    }

    BITMAPINFO bitmapInfo{};
    bitmapInfo.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bitmapInfo.bmiHeader.biWidth = region.width;
    bitmapInfo.bmiHeader.biHeight = -region.height; // top-down，避免后续翻转
    bitmapInfo.bmiHeader.biPlanes = 1;
    bitmapInfo.bmiHeader.biBitCount = 24;           // 直接得到 OpenCV BGR
    bitmapInfo.bmiHeader.biCompression = BI_RGB;
    void* pixels = nullptr;
    resources.bitmap = CreateDIBSection(
        resources.screen, &bitmapInfo, DIB_RGB_COLORS, &pixels, nullptr, 0);
    if (!resources.bitmap || !pixels) {
        LOG_ERROR("创建截图 DIBSection 失败, error={}", GetLastError());
        return nullptr;
    }
    resources.previous = SelectObject(resources.memory, resources.bitmap);
    if (!resources.previous || resources.previous == HGDI_ERROR) {
        LOG_ERROR("选择截图位图失败, error={}", GetLastError());
        return nullptr;
    }

    // BitBlt 截取屏幕区域
    BOOL ok = BitBlt(resources.memory, 0, 0, region.width, region.height,
                     resources.screen, region.x, region.y, SRCCOPY | CAPTUREBLT);

    if (!ok) {
        LOG_ERROR("BitBlt 失败, error={}", GetLastError());
        return nullptr;
    }

    // DIBSection 已经是顶向 BGR。由于位图内存随 HBITMAP 销毁，返回前仅需
    // 一次紧凑 clone；相比旧路径省去 32 位临时图和 BGRA→BGR 颜色转换。
    const size_t stride = (static_cast<size_t>(region.width) * 3U + 3U) & ~size_t{3U};
    const cv::Mat dibView(region.height, region.width, CV_8UC3, pixels, stride);
    auto image = std::make_unique<cv::Mat>(dibView.clone());

    if (m_activeOptions.includeCursor && image && !image->empty()) {
        CaptureFrameView frameView;
        frameView.data = image->data;
        frameView.width = image->cols;
        frameView.height = image->rows;
        frameView.stride = static_cast<int>(image->step[0]);
        frameView.format = CapturePixelFormat::Bgr24;
        CursorOverlay cursorOverlay;
        cursorOverlay.applyPermanent(frameView, region, true);
    }

    return image;
}

// ─────────────────────────────────────────────────────────────────────────────
// 图像编码
// ─────────────────────────────────────────────────────────────────────────────

std::vector<uint8_t> ScreenCapture::encodeImage(const cv::Mat& image, ImageFormat format, int quality) {
    std::vector<uint8_t> buffer;
    std::vector<int> params;

    switch (format) {
        case ImageFormat::PNG:
            // 无损极速压缩级别 1：比默认 level 6 快 3~5 倍，大幅压缩首次截图完成到剪贴板/落盘的同步延迟
            params = { cv::IMWRITE_PNG_COMPRESSION, 1 };
            cv::imencode(".png", image, buffer, params);
            break;

        case ImageFormat::JPEG:
            params = { cv::IMWRITE_JPEG_QUALITY, quality };
            cv::imencode(".jpg", image, buffer, params);
            break;

        case ImageFormat::WebP:
            params = { cv::IMWRITE_WEBP_QUALITY, quality };
            cv::imencode(".webp", image, buffer, params);
            break;

        case ImageFormat::BMP:
            cv::imencode(".bmp", image, buffer);
            break;
    }

    return buffer;
}

// ─────────────────────────────────────────────────────────────────────────────
// 剪贴板
// ─────────────────────────────────────────────────────────────────────────────

bool ScreenCapture::copyToClipboard(const cv::Mat& image,
                                    const std::wstring& filePath,
                                    const CaptureRegion* sourceRegion,
                                    int padX,
                                    int padY,
                                    const std::vector<uint8_t>* preEncodedPng) {
    return ClipboardUtils::copyImageToClipboard(image, filePath, nullptr, sourceRegion, padX, padY, preEncodedPng);
}

// ─────────────────────────────────────────────────────────────────────────────
// 文件操作
// ─────────────────────────────────────────────────────────────────────────────

std::string ScreenCapture::saveToFile(const std::vector<uint8_t>& data, 
                                       const std::string& path,
                                       [[maybe_unused]] ImageFormat format,
                                       bool flushToDisk) {
    try {
        if (data.empty() || path.empty()) {
            LOG_ERROR("保存截图失败: 数据或路径为空");
            return "";
        }
        // 确保目录存在
        const auto widePath = tools3000::core::WinUtils::utf8ToWstring(path);
        auto dir = std::filesystem::path(widePath).parent_path();
        if (!dir.empty()) {
            std::error_code ec;
            std::filesystem::create_directories(dir, ec);
            if (ec) {
                LOG_ERROR("无法创建截图保存目录: path={}, error={}", path, ec.message());
                return "";
            }
        }

        if (!tools3000::common::atomicWriteBinaryFileWithFlush(widePath, data.data(), data.size(), flushToDisk)) {
            LOG_ERROR("原子写入或刷新截图文件失败: {}", path);
            return "";
        }

        return path;
    } catch (const std::exception& e) {
        LOG_ERROR("保存截图失败: {}", e.what());
        return "";
    }
}

std::string ScreenCapture::saveCapturedImage(const cv::Mat& image,
                                             ImageFormat format,
                                             int quality,
                                             const std::string& explicitPath,
                                             bool applyGlobalWatermark) {
    if (image.empty()) {
        return "";
    }
    const cv::Mat deliverable = applyGlobalWatermark
        ? WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(image)
        : image;
    const auto encoded = encodeImage(deliverable, format, std::clamp(quality, 1, 100));
    if (encoded.empty()) {
        return "";
    }
    const std::string targetPath = explicitPath.empty()
        ? generateSavePath(format)
        : explicitPath;
    return saveToFile(encoded, targetPath, format);
}

std::string ScreenCapture::generateSavePath(ImageFormat format) const {
    auto now = std::chrono::system_clock::now();
    auto time_t = std::chrono::system_clock::to_time_t(now);
    auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(
        now.time_since_epoch()) % 1000;

    std::tm localTime{};
    localtime_s(&localTime, &time_t);

    std::ostringstream oss;
    oss << "Tools3000_" 
        << std::put_time(&localTime, "%Y%m%d_%H%M%S")
        << "_" << std::setfill('0') << std::setw(3) << ms.count()
        << "." << formatExtension(format);

    // 优先使用用户在设置中配置的截图保存目录；为空时自动回退至默认 Screenshots 目录
    auto& config = tools3000::core::ConfigManager::instance();
    const std::string configuredDir = config.get<std::string>("/capture/saveDirectory", "");
    const std::string legacyDir = config.get<std::string>("/capture/savePath", "");
    const std::filesystem::path saveDir = resolveCaptureSaveDirectoryPath(
        configuredDir, legacyDir, tools3000::core::WinUtils::getAppDataDirectory());
    return tools3000::core::WinUtils::wstringToUtf8((saveDir / oss.str()).wstring());
}

std::filesystem::path resolveConfiguredCaptureSaveDirectory() {
    auto& config = tools3000::core::ConfigManager::instance();
    const std::string configuredDir = config.get<std::string>("/capture/saveDirectory", "");
    const std::string legacyDir = config.get<std::string>("/capture/savePath", "");
    const std::filesystem::path saveDir = resolveCaptureSaveDirectoryPath(
        configuredDir, legacyDir, tools3000::core::WinUtils::getAppDataDirectory());
    std::error_code ec;
    if (!saveDir.empty() && std::filesystem::exists(saveDir, ec) && std::filesystem::is_directory(saveDir, ec)) {
        return saveDir;
    }
    return {};
}

std::string ScreenCapture::formatExtension(ImageFormat format) {
    switch (format) {
        case ImageFormat::PNG:  return "png";
        case ImageFormat::JPEG: return "jpg";
        case ImageFormat::WebP: return "webp";
        case ImageFormat::BMP:  return "bmp";
        default: return "png";
    }
}

}  // namespace tools3000::capture
