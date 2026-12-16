#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrPresentationCoordinator.h — OCR 与截图翻译呈现编排协调器 (SSOT)
//
// 职责:
//   - 将 OcrResultWindow (独立原位工作台)、TransientResultOverlay (原地无痕浮层)
//     与 PinWindow (桌面常驻贴图) 通过 DIP 回调无缝衔接，零循环依赖、零重复编排；
//   - 保证从「无痕浮层 / 工作台」点击「转为贴图」时 0ms 零重算注入已有识别与译图；
//   - 统一分发 ScreenCapture 与 PluginEntry 的全部识字 / 截图翻译入口。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_OCRPRESENTATIONCOORDINATOR_H
#define TOOLS3000_CAPTURE_OCRPRESENTATIONCOORDINATOR_H

#include "capture/CaptureHistory.h"
#include "capture/OcrPresentationPolicy.h"
#include "capture/PinWindow.h"
#include "capture/TransientResultOverlay.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/translate/TranslateDictionaryAndTts.h"
#include "core/translate/TranslationService.h"
#include "core/translate/VlmVisionOcr.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrResultWindow.h"

#include <opencv2/core.hpp>
#include <opencv2/imgcodecs.hpp>
#include <windows.h>

#include <memory>
#include <string>
#include <thread>
#include <utility>

namespace tools3000::capture {

inline void releaseTranslatedWorkbenchMemory() {
    tools3000::core::WinUtils::trimWorkingSet();
}

inline bool isEffectiveUiChinese() noexcept {
    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
    return lang == tools3000::core::UiLanguage::ZhCN ||
           lang == tools3000::core::UiLanguage::ZhTW;
}

inline std::vector<tools3000::ocr::OcrResult> buildWorkbenchTranslatedBlocks(
    const std::vector<TranslationParagraph>& paragraphs) {
    std::vector<tools3000::ocr::OcrResult> blocks;
    blocks.reserve(paragraphs.size());
    for (const auto& p : paragraphs) {
        if (p.translatedText.empty()) continue;
        tools3000::ocr::OcrResult item{};
        item.text = p.translatedText;
        item.box = (p.renderedRect.width > 0 && p.renderedRect.height > 0) ? p.renderedRect : p.unionRect;
        item.confidence = 1.0f;
        blocks.push_back(std::move(item));
    }
    return blocks;
}

inline tools3000::ocr::OcrWorkbenchPayload buildOcrWorkbenchPayload(
    const cv::Mat& sourceImage,
    tools3000::ocr::OcrPageExtraction page,
    std::string fullText,
    std::wstring statusBadge,
    std::wstring statusDetail,
    tools3000::ocr::OcrWorkbenchTranslation initialTranslation = {},
    bool autoOpenTranslated = false) {
    tools3000::ocr::OcrWorkbenchPayload payload{};
    payload.sourceImage = sourceImage.clone();
    payload.lines = std::move(page.lines);
    payload.qrCodes = std::move(page.qrCodes);
    payload.engineSources = std::move(page.engineSources);
    payload.elapsedMs = page.elapsedMs;
    payload.fullText = std::move(fullText);
    payload.statusBadge = std::move(statusBadge);
    payload.statusDetail = std::move(statusDetail);
    payload.initialTranslation = std::move(initialTranslation);
    payload.autoOpenTranslated = autoOpenTranslated;

    // 共享不可变快照给 DIP 回调，避免大图像反复拷贝
    auto sharedImg = std::make_shared<cv::Mat>(payload.sourceImage.clone());
    auto sharedLines = std::make_shared<std::vector<tools3000::ocr::OcrResult>>(payload.lines);
    auto sharedQrs = std::make_shared<std::vector<tools3000::ocr::OcrQrResult>>(payload.qrCodes);
    auto sharedSources = std::make_shared<std::vector<tools3000::ocr::OcrEngineSource>>(payload.engineSources);
    const long long elapsed = payload.elapsedMs;

    payload.onPinToDesktop = [sharedImg, sharedLines, sharedQrs, sharedSources, elapsed](
                                 const RECT& windowRect,
                                 const tools3000::ocr::OcrWorkbenchTranslation* trans) -> bool {
        if (!sharedImg || sharedImg->empty()) return false;
        CaptureRegion hintRegion{
            windowRect.left,
            windowRect.top,
            (std::max)(1, static_cast<int>(windowRect.right - windowRect.left)),
            (std::max)(1, static_cast<int>(windowRect.bottom - windowRect.top))
        };
        const POINT spawnPos = PinWindow::calculateSmartSpawnPosition(
            sharedImg->cols, sharedImg->rows, nullptr, &hintRegion, 0, 0);
        auto pin = PinWindow::create(
            *sharedImg, spawnPos.x, spawnPos.y, 0.0f, {}, {}, {}, /*autoStartLiveOcr=*/false);
        if (!pin) return false;
        if (!sharedLines->empty() || !sharedQrs->empty()) {
            pin->injectRecognizedPage(*sharedLines, *sharedQrs, *sharedSources, elapsed);
        }
        if (trans && !trans->translatedImage.empty()) {
            std::vector<TranslationParagraph> singleBlock;
            if (!trans->translatedText.empty()) {
                TranslationParagraph blk{};
                blk.translatedText = trans->translatedText;
                singleBlock.push_back(std::move(blk));
            }
            pin->injectPrecomputedTranslation(
                trans->translatedImage.clone(),
                std::move(singleBlock),
                {}, {}, trans->providerBadge, {}, true);
        }
        return true;
    };

    payload.onRequestTranslate = [sharedImg, sharedLines, sharedQrs](
                                     uint64_t /*requestId*/,
                                     const std::string& targetLangCode,
                                     tools3000::ocr::OcrWorkbenchPayload::TranslateDeliverFn deliver) {
        if (!sharedImg || sharedImg->empty() || !deliver) return;
        std::string traceId = tools3000::core::TraceId::current();
        std::thread([sharedImg, sharedLines, sharedQrs, targetLangCode,
                     deliver = std::move(deliver), traceId = std::move(traceId)]() mutable {
            tools3000::core::TraceId::setCurrent(traceId);
            auto out = executeInPlaceTranslationPipeline(
                *sharedImg, *sharedLines, *sharedQrs, targetLangCode);
            tools3000::ocr::OcrWorkbenchTranslation wbTrans{};
            wbTrans.translatedImage = std::move(out.translatedImage);
            wbTrans.translatedText = std::move(out.translatedText);
            wbTrans.providerBadge = std::move(out.providerShort);
            wbTrans.translatedBlocks = buildWorkbenchTranslatedBlocks(out.paragraphs);
            wbTrans.targetLangCode = out.effectiveTargetLang;
            deliver(out.success, std::move(wbTrans), std::move(out.friendlyError));
            releaseTranslatedWorkbenchMemory();
        }).detach();
    };

    payload.onRequestSpeakTts = [](const std::string& textUtf8) {
        if (textUtf8.empty()) return;
        tools3000::core::translate::TtsPlayer::instance().speakAsync(textUtf8);
    };

    payload.onRequestLookupOrSearch = [](const std::string& textUtf8) {
        if (textUtf8.empty()) return;
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ActionOpenTranslatorEvent{textUtf8, true});
    };

    payload.onRequestRoiReRecognize = [](const cv::Mat& roiImage,
                                         tools3000::ocr::OcrWorkbenchPayload::RoiReRecognizeDeliverFn deliver) {
        if (roiImage.empty() || !deliver) return;
        cv::Mat roiClone = roiImage.clone();
        std::string traceId = tools3000::core::TraceId::current();
        std::thread([roiClone = std::move(roiClone), deliver = std::move(deliver), traceId = std::move(traceId)]() mutable {
            tools3000::core::TraceId::setCurrent(traceId);
            auto page = tools3000::ocr::OcrEngine::instance().extractPage(roiClone);
            std::string roiText;
            for (const auto& l : page.lines) {
                if (!roiText.empty()) roiText += "\r\n";
                roiText += l.text;
            }
            const bool ok = !roiText.empty();
            deliver(ok, std::move(page.lines), std::move(roiText));
        }).detach();
    };

    payload.onRequestVlmOcr = [](const cv::Mat& image,
                                 int vlmModeInt,
                                 tools3000::ocr::OcrWorkbenchPayload::VlmOcrDeliverFn deliver) {
        if (image.empty() || !deliver) return;
        cv::Mat imgClone = image.clone();
        std::string traceId = tools3000::core::TraceId::current();
        std::thread([imgClone = std::move(imgClone), vlmModeInt, deliver = std::move(deliver),
                     traceId = std::move(traceId)]() mutable {
            tools3000::core::TraceId::setCurrent(traceId);
            std::vector<uint8_t> pngBuf;
            if (!cv::imencode(".png", imgClone, pngBuf) || pngBuf.empty()) {
                deliver(false, {}, {}, "Failed to encode image as PNG");
                return;
            }
            const std::string b64 = tools3000::core::WinUtils::base64Encode(pngBuf);
            const auto settings = tools3000::core::translate::TranslationService::instance().loadSettings();
            const auto mode = static_cast<tools3000::core::translate::VlmOcrMode>(
                std::clamp(vlmModeInt, 0, 3));
            const auto res = tools3000::core::translate::VlmVisionOcr::recognizePngBase64(b64, settings, mode);
            deliver(res.success, res.text, res.providerName,
                    res.errorDetail.empty() ? res.errorCode : res.errorDetail);
        }).detach();
    };

    payload.onDroppedImageFile = [](const std::wstring& imageFilePath) {
        if (imageFilePath.empty()) return;
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ActionPinImageFileEvent{
                tools3000::core::WinUtils::wstringToUtf8(imageFilePath),
                /*autoOcr=*/false,
                /*autoTranslate=*/false,
                /*openOcrWorkbench=*/true});
    };

    payload.onEditTranslatedBlock = [](const cv::Mat& currentTranslatedImg,
                                       const cv::Mat& sourceImg,
                                       size_t blockIndex,
                                       const std::string& newTranslatedText) -> cv::Mat {
        const auto& blocks = tools3000::ocr::OcrResultWindow::instance().translatedBlocksSnapshot();
        if (blockIndex >= blocks.size()) {
            return currentTranslatedImg;
        }
        const cv::Rect& b = blocks[blockIndex].box;
        const RECT rc{b.x, b.y, b.x + b.width, b.y + b.height};
        const std::string lang = tools3000::ocr::OcrResultWindow::instance().translationTargetLangCode();
        return InPlaceTranslateEngine::rerenderSingleTranslatedBlock(
            currentTranslatedImg, sourceImg, rc, newTranslatedText, lang.empty() ? "zh" : lang);
    };

    payload.onRequestReRecognize = [sharedImg](
                                       tools3000::ocr::OcrWorkbenchPayload::ReRecognizeDeliverFn deliver) {
        if (!sharedImg || sharedImg->empty() || !deliver) return;
        std::string traceId = tools3000::core::TraceId::current();
        std::thread([sharedImg, deliver = std::move(deliver), traceId = std::move(traceId)]() mutable {
            tools3000::core::TraceId::setCurrent(traceId);
            auto newPage = tools3000::ocr::OcrEngine::instance().extractPage(*sharedImg);
            std::string newFullText;
            for (const auto& r : newPage.lines) {
                if (!newFullText.empty()) newFullText += "\r\n";
                newFullText += r.text;
            }
            if (newFullText.empty() && !newPage.qrCodes.empty()) {
                for (const auto& q : newPage.qrCodes) {
                    if (!newFullText.empty()) newFullText += "\r\n";
                    newFullText += q.text;
                }
            }
            const auto& cfg = tools3000::core::ConfigManager::instance();
            const bool copy = cfg.get<bool>("/ocr/copyResult", true);
            if (!newFullText.empty() && copy) {
                tools3000::core::WinUtils::copyToClipboard(
                    formatOcrTextForClipboard(newFullText, cfg));
            }
            const bool zhNow = isEffectiveUiChinese();
            std::wstring badge;
            std::wstring detail;
            tools3000::ocr::OcrEngine::formatEngineProvenance(
                newPage.engineSources, newPage.elapsedMs, zhNow, badge, detail);
            auto refreshed = buildOcrWorkbenchPayload(
                *sharedImg, std::move(newPage), std::move(newFullText),
                std::move(badge), std::move(detail));
            deliver(std::move(refreshed));
            releaseTranslatedWorkbenchMemory();
        }).detach();
    };

    return payload;
}

inline TransientResultOverlay::Callbacks buildTransientOverlayCallbacks() {
    TransientResultOverlay::Callbacks cbs{};
    cbs.onPinToDesktop = [](const TransientResultOverlay::PromotionSnapshot& snap) -> bool {
        if (snap.sourceImage.empty()) return false;
        auto pin = PinWindow::create(
            snap.sourceImage, snap.screenPos.x, snap.screenPos.y,
            0.0f, {}, {}, {}, /*autoStartLiveOcr=*/false);
        if (!pin) return false;
        if (!snap.ocrLines.empty() || !snap.qrCodes.empty()) {
            pin->injectRecognizedPage(snap.ocrLines, snap.qrCodes, snap.engineSources, snap.ocrElapsedMs);
        }
        if (!snap.translatedImage.empty()) {
            pin->injectPrecomputedTranslation(
                snap.translatedImage.clone(),
                snap.translatedParagraphs,
                snap.targetLang,
                snap.providerUsed,
                snap.providerShort,
                snap.providerDetail,
                snap.showingTranslation);
        }
        return true;
    };

    cbs.onOpenInWorkbench = [](const TransientResultOverlay::PromotionSnapshot& snap) -> bool {
        if (snap.sourceImage.empty()) return false;
        tools3000::ocr::OcrPageExtraction page{};
        page.lines = snap.ocrLines;
        page.qrCodes = snap.qrCodes;
        page.engineSources = snap.engineSources;
        page.elapsedMs = snap.ocrElapsedMs;

        std::string fullText;
        for (const auto& l : page.lines) {
            if (!fullText.empty()) fullText += "\r\n";
            fullText += l.text;
        }
        const bool zh = isEffectiveUiChinese();
        std::wstring badge;
        std::wstring detail;
        tools3000::ocr::OcrEngine::formatEngineProvenance(
            page.engineSources, page.elapsedMs, zh, badge, detail);

        tools3000::ocr::OcrWorkbenchTranslation initialTrans{};
        if (!snap.translatedImage.empty()) {
            initialTrans.translatedImage = snap.translatedImage.clone();
            initialTrans.translatedText = InPlaceTranslateEngine::joinTranslatedTexts(snap.translatedParagraphs);
            initialTrans.providerBadge = snap.providerShort;
            initialTrans.translatedBlocks = buildWorkbenchTranslatedBlocks(snap.translatedParagraphs);
            initialTrans.targetLangCode = snap.targetLang;
        }

        RECT anchorRc{
            snap.screenPos.x, snap.screenPos.y,
            snap.screenPos.x + snap.sourceImage.cols,
            snap.screenPos.y + snap.sourceImage.rows
        };
        auto payload = buildOcrWorkbenchPayload(
            snap.sourceImage, std::move(page), std::move(fullText),
            std::move(badge), std::move(detail),
            std::move(initialTrans), snap.showingTranslation);
        tools3000::ocr::OcrResultWindow::instance().showWorkbenchResult(payload, &anchorRc);
        return true;
    };
    return cbs;
}

/// 统一分发「截图翻译」入口：按 /translate/capturePresentation 路由（默认原地无痕浮层，不入贴图池）
inline void dispatchTranslatedCapture(const CaptureRegion& region, const cv::Mat& cropped) {
    if (cropped.empty()) return;
    cv::Mat img = cropped.clone();
    CaptureRegion capturedReg = region;
    const auto& captureCfg = tools3000::core::ConfigManager::instance();
    if (captureCfg.get<bool>("/capture/copyToClipboard", true) ||
        captureCfg.get<bool>("/capture/saveToFile", true)) {
        CaptureHistory::instance().push(img, capturedReg);
    }

    const RECT anchorRc{
        capturedReg.x,
        capturedReg.y,
        capturedReg.x + (std::max)(1, capturedReg.width),
        capturedReg.y + (std::max)(1, capturedReg.height)
    };

    const auto mode = loadTranslateCapturePresentation(tools3000::core::ConfigManager::instance());
    if (mode == TranslateCapturePresentation::Pin) {
        const POINT spawnPos = PinWindow::calculateSmartSpawnPosition(
            img.cols, img.rows, nullptr, &capturedReg, 0, 0);
        auto livePin = PinWindow::create(
            img, spawnPos.x, spawnPos.y, 0.0f, {}, {}, {}, /*autoStartLiveOcr=*/false);
        if (livePin) {
            livePin->translateInPlace(/*selectedOnly=*/false);
        }
        return;
    }

    if (mode == TranslateCapturePresentation::Workbench) {
        const bool zh = isEffectiveUiChinese();
        tools3000::ocr::OcrResultWindow::instance().showWorkbenchLoading(
            img, &anchorRc, zh ? L"原位翻译" : L"Translate");
        std::string traceId = tools3000::core::TraceId::current();
        std::thread([img = std::move(img), anchorRc, traceId = std::move(traceId)]() mutable {
            tools3000::core::TraceId::setCurrent(traceId);
            auto page = tools3000::ocr::OcrEngine::instance().extractPage(img);
            auto transOut = executeInPlaceTranslationPipeline(img, page.lines, page.qrCodes);
            std::string fullText;
            for (const auto& r : page.lines) {
                if (!fullText.empty()) fullText += "\r\n";
                fullText += r.text;
            }
            const bool zhNow = isEffectiveUiChinese();
            std::wstring badge;
            std::wstring detail;
            tools3000::ocr::OcrEngine::formatEngineProvenance(
                page.engineSources, page.elapsedMs, zhNow, badge, detail);

            tools3000::ocr::OcrWorkbenchTranslation wbTrans{};
            if (transOut.success) {
                wbTrans.translatedImage = std::move(transOut.translatedImage);
                wbTrans.translatedText = std::move(transOut.translatedText);
                wbTrans.providerBadge = std::move(transOut.providerShort);
                wbTrans.translatedBlocks = buildWorkbenchTranslatedBlocks(transOut.paragraphs);
                wbTrans.targetLangCode = std::move(transOut.effectiveTargetLang);
            } else if (!transOut.friendlyError.empty()) {
                tools3000::core::EventBus::instance().publish(
                    tools3000::core::ShowToastEvent{transOut.friendlyError});
            }

            tools3000::core::MainThreadDispatcher::instance().post(
                [img = std::move(img), page = std::move(page), fullText = std::move(fullText),
                 badge = std::move(badge), detail = std::move(detail),
                 wbTrans = std::move(wbTrans), anchorRc, ok = transOut.success]() mutable {
                    auto payload = buildOcrWorkbenchPayload(
                        img, std::move(page), std::move(fullText),
                        std::move(badge), std::move(detail),
                        std::move(wbTrans), ok);
                    tools3000::ocr::OcrResultWindow::instance().showWorkbenchResult(payload, &anchorRc);
                });
            releaseTranslatedWorkbenchMemory();
        }).detach();
        return;
    }

    // 默认 Ephemeral：独立原地无痕浮层（100% 脱离 PinWindow 贴图池）
    TransientResultOverlay::create(
        img, anchorRc, TransientResultOverlay::Mode::Translate,
        buildTransientOverlayCallbacks(), /*startAsyncWork=*/true);
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_OCRPRESENTATIONCOORDINATOR_H
