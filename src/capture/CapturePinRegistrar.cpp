#include "capture/CapturePinRegistrar.h"

#include "capture/core/CaptureHistory.h"
#include "capture/core/MarkupEngine.h"
#include "capture/editor/OcrPresentationCoordinator.h"
#include "capture/pin/PinBorderChromeWindow.h"
#include "capture/pin/PinFloatingBarWindow.h"
#include "capture/pin/PinGroupBarOverlay.h"
#include "capture/pin/PinGroupManager.h"
#include "capture/pin/PinImageContextMenu.h"
#include "capture/pin/PinNotePopup.h"
#include "capture/pin/PinWindow.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrResultWindow.h"

#include <windows.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <filesystem>
#include <optional>
#include <string>
#include <thread>
#include <vector>

namespace tools3000::capture {

void registerCapturePinModule(CaptureRegistrarContext& ctx) {
    auto& mb = tools3000::core::MessageBridge::instance();
    auto& bus = tools3000::core::EventBus::instance();
    auto& hotkeys = tools3000::core::HotkeyManager::instance();
    const auto callOnUiThread = ctx.callOnUiThread;

    PinGroupPalette::ensureLoadedFromConfig();

    hotkeys.registerHotkey("Pin Toggle", configuredHotkey("Pin Toggle", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'X'}), []() {
        tools3000::capture::PinWindow::toggleClickThroughUnderCursor();
    });
    hotkeys.registerHotkey("Pin Paste", configuredHotkey("Pin Paste", {tools3000::core::ModKey::None, VK_F3}), []() {
        if (tools3000::core::HotkeyManager::instance().tryInvokeContextualPinPaste()) {
            return;
        }
        tools3000::capture::PinWindow::pasteNextHistoryOrClipboard();
    });
    hotkeys.registerHotkey("Pin Undo Close", configuredHotkey("Pin Undo Close", {tools3000::core::ModKey::Shift, VK_F3}), []() {
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            (void)tools3000::capture::PinWindow::undoLastClosed();
        });
    });
    hotkeys.registerHotkey("Pin Hide All", configuredHotkey("Pin Hide All", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'H'}), []() {
        tools3000::capture::PinWindow::toggleHideAll();
    });
    hotkeys.registerHotkey("Pin Arrange", configuredHotkey("Pin Arrange", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'G'}), []() {
        tools3000::capture::PinWindow::arrangeAll();
    });

    mb.registerHandler("capture.undoClosePin", [callOnUiThread](const nlohmann::json&) -> nlohmann::json {
        return callOnUiThread([]() -> nlohmann::json {
            const auto restored = tools3000::capture::PinWindow::undoLastClosed();
            return {
                {"success", true},
                {"restored", static_cast<bool>(restored)},
                {"remaining", static_cast<uint64_t>(tools3000::capture::PinWindow::closedRecycleCount())}
            };
        });
    });

    mb.registerHandler("capture.pinGifFile", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object() || !params.contains("path") || !params["path"].is_string()) {
            return {{"success", false}, {"error", "path is required"}};
        }
        const std::string pathUtf8 = params["path"].get<std::string>();
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "path is empty"}};
        }
        const std::wstring pathW = tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
        return callOnUiThread([pathW]() -> nlohmann::json {
            const auto pin = tools3000::capture::PinWindow::createFromGifFile(pathW);
            return {{"success", static_cast<bool>(pin)}};
        });
    });

    mb.registerHandler("capture.pinImageFile", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        std::string path = params.value("path", "");
        const bool autoOcr = params.value("autoOcr", false);
        const bool autoTranslate = params.value("autoTranslate", false);
        if (path.empty()) return {{"success", false}, {"error", "path is required"}};
        try {
            const auto filePath = std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(path));
            if (!std::filesystem::exists(filePath)) return {{"success", false}, {"error", "file not found"}};
            cv::Mat image;
            if (PinImageContextMenu::loadImageFileAsBgra(filePath, image) && !image.empty()) {
                return callOnUiThread([img = std::move(image), autoOcr, autoTranslate]() -> nlohmann::json {
                    const auto pin = tools3000::capture::PinWindow::createWithAutoFit(img, tools3000::capture::PinSpawnOrigin::ImageFile);
                    if (pin) {
                        if (autoTranslate) {
                            pin->translateInPlace(false, false);
                        } else if (autoOcr) {
                            pin->extractText();
                        }
                    }
                    return {{"success", static_cast<bool>(pin)}};
                });
            }
        } catch (const std::exception& e) {
            LOG_ERROR("贴图文件加载失败: {}", e.what());
            return {{"success", false}, {"error", e.what()}};
        }
        return {{"success", false}, {"error", "unsupported or invalid image"}};
    });

    ctx.eventSubscriptions.push_back(
        bus.subscribe<tools3000::core::ActionPinTextEvent>(
            [](const tools3000::core::ActionPinTextEvent& ev) {
                if (ev.text.empty()) return;
                const std::wstring textW = tools3000::core::WinUtils::utf8ToWstring(ev.text);
                if (textW.empty()) return;
                auto runPin = [textW, clipId = ev.clipboardItemId, hash = ev.imageHash, note = ev.initialNoteUtf8, keepFocus = ev.preserveCallerFocus, avoid = ev.avoidRect]() {
                    const int slot = keepFocus ? tools3000::capture::clipboardPinCascadeTracker().nextSlot(GetTickCount64()) : -1;
                    auto pin = tools3000::capture::PinWindow::createFromText(textW, keepFocus ? &avoid : nullptr, slot, !keepFocus);
                    if (!pin) {
                        const bool isZh = tools3000::core::isUiLanguageChinese();
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            tools3000::core::trWCstrFor(
                                isZh,
                                L"当前文本为空，无法生成桌面贴图",
                                L"Text is empty and cannot be pinned to screen")});
                    } else if (clipId > 0 || !hash.empty() || !note.empty()) {
                        pin->setNoteOrigin(clipId, hash, note, /*broadcastSync=*/false);
                    }
                };
                auto& disp = tools3000::core::MainThreadDispatcher::instance();
                if (disp.isInitialized()) {
                    disp.post(std::move(runPin));
                } else {
                    runPin();
                }
            }));

    ctx.eventSubscriptions.push_back(
        bus.subscribe<tools3000::core::ActionPinImageFileEvent>(
            [](const tools3000::core::ActionPinImageFileEvent& ev) {
                if (ev.path.empty()) return;
                std::thread([path = ev.path, autoOcr = ev.autoOcr, autoTranslate = ev.autoTranslate,
                             openOcrWorkbench = ev.openOcrWorkbench, keepFocus = ev.preserveCallerFocus, avoid = ev.avoidRect,
                             clipId = ev.clipboardItemId, hash = ev.imageHash, note = ev.initialNoteUtf8]() {
                    try {
                        const auto filePath = std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(path));
                        cv::Mat image;
                        if (!PinImageContextMenu::loadImageFileAsBgra(filePath, image) || image.empty()) {
                            const bool isZh = tools3000::core::isUiLanguageChinese();
                            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                tools3000::core::trWCstrFor(isZh, L"无法贴图该图片文件，请检查格式或文件是否存在", L"Unable to pin image file; check format or path")});
                            return;
                        }
                        if (openOcrWorkbench) {
                            const uint64_t loadingSessionToken =
                                tools3000::ocr::OcrResultWindow::instance().beginLoadingSession();
                            tools3000::core::MainThreadDispatcher::instance().post(
                                [imgPreview = image.clone(), loadingSessionToken]() {
                                    if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                                        return;
                                    }
                                    const bool zh = tools3000::core::isUiLanguageChinese();
                                    tools3000::ocr::OcrResultWindow::instance().showWorkbenchLoading(
                                        imgPreview, nullptr,
                                        tools3000::core::trWCstrFor(zh, L"识别中", L"Recognizing"));
                                });
                            auto page = tools3000::ocr::OcrEngine::instance().extractPage(image);
                            if (page.customVlmAttempted && !page.usedCustomVlm && !page.fallbackReason.empty()) {
                                const bool zhNotify = isEffectiveUiChinese();
                                const bool fellBackLocal = (page.activeEngine != "custom_vlm");
                                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                    fellBackLocal
                                        ? std::wstring(zhNotify
                                            ? L"自定义多模态识图不可用，已自动回退本地 OCR"
                                            : L"Custom VLM OCR unavailable; automatically fell back to local OCR")
                                        : std::wstring(zhNotify
                                            ? L"自定义多模态识图失败，请检查模型地址与密钥配置"
                                            : L"Custom VLM OCR failed; please check endpoint URL and API key")
                                });
                            }
                            auto fullText = tools3000::ocr::collectOcrPageText(page.lines, page.qrCodes);
                            const auto& ocrCfg = tools3000::core::ConfigManager::instance();
                            const bool copy = ocrCfg.get<bool>("/ocr/copyResult", true);
                            if (copy && tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                                tools3000::ocr::copyOcrTextToClipboard(fullText.text, fullText.source, &page.lines);
                            }
                            const bool zhNow = isEffectiveUiChinese();
                            std::wstring badge;
                            std::wstring detail;
                            tools3000::ocr::OcrEngine::formatEngineProvenance(
                                page.engineSources, page.elapsedMs, zhNow, badge, detail);
                            tools3000::core::MainThreadDispatcher::instance().post(
                                [img = std::move(image), page = std::move(page), fullText = std::move(fullText),
                                 loadingSessionToken, badge = std::move(badge), detail = std::move(detail)]() mutable {
                                    if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                                        LOG_INFO("PluginEntry: skipped late file-OCR workbench popup because loading window was dismissed (token={})",
                                                 loadingSessionToken);
                                        return;
                                    }
                                    auto payload = buildOcrWorkbenchPayload(
                                        img, std::move(page), std::move(fullText),
                                        std::move(badge), std::move(detail));
                                    tools3000::ocr::OcrResultWindow::instance().showWorkbenchResult(payload, nullptr);
                                });
                            return;
                        }
                        tools3000::core::MainThreadDispatcher::instance().post(
                            [img = std::move(image), autoOcr, autoTranslate, clipId, hash, note, keepFocus, avoid]() {
                                const int slot = keepFocus ? tools3000::capture::clipboardPinCascadeTracker().nextSlot(GetTickCount64()) : -1;
                                const auto pin = tools3000::capture::PinWindow::createWithAutoFit(img, tools3000::capture::PinSpawnOrigin::ImageFile, nullptr, nullptr, 0, 0, keepFocus ? &avoid : nullptr, slot, !keepFocus);
                                if (pin) {
                                    if (clipId > 0 || !hash.empty() || !note.empty()) {
                                        pin->setNoteOrigin(clipId, hash, note, /*broadcastSync=*/false);
                                    }
                                    if (autoTranslate) {
                                        pin->translateInPlace(false, false);
                                    } else if (autoOcr) {
                                        pin->extractText();
                                    }
                                }
                            });
                    } catch (...) {
                    }
                }).detach();
            }));

    ctx.eventSubscriptions.push_back(
        bus.subscribe<tools3000::core::ImageNoteSyncEvent>(
            [](const tools3000::core::ImageNoteSyncEvent& ev) {
                if (ev.origin != "clipboard") return;
                tools3000::core::MainThreadDispatcher::instance().post(
                    [clipId = ev.clipboardItemId, hash = ev.imageHash, note = ev.noteUtf8]() {
                        tools3000::capture::PinWindow::applySyncedNoteFromClipboard(clipId, hash, note);
                    });
            }));

    mb.registerHandler("capture.pasteAsPin", [callOnUiThread](const nlohmann::json&) -> nlohmann::json {
        return callOnUiThread([]() -> nlohmann::json {
            auto pin = tools3000::capture::PinWindow::pasteNextHistoryOrClipboard();
            return {{"success", static_cast<bool>(pin)}};
        });
    });

    mb.registerHandler("capture.inspectPinNoteState", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        return callOnUiThread([params]() -> nlohmann::json {
            auto pin = tools3000::capture::PinWindow::latestInstance();
            if (!pin || !pin->isAlive()) {
                return {{"success", false}, {"error", "no active pin window"}};
            }
            if (params.value("openEditor", false)) {
                pin->openNoteEditor();
            }
            if (params.contains("closeCommit") && params["closeCommit"].is_boolean()) {
                PinNotePopup::instance().close(params["closeCommit"].get<bool>());
            }
            HWND popHwnd = PinNotePopup::instance().popupHwnd();
            HWND editHwnd = PinNotePopup::instance().editHwnd();
            HWND fgHwnd = GetForegroundWindow();
            HWND focusHwnd = GetFocus();
            HWND barHwnd = FindWindowW(L"Tools3000_PinFloatingBarWindow", nullptr);
            const bool barVisible = (barHwnd != nullptr && IsWindowVisible(barHwnd) != FALSE);
            return {
                {"success", true},
                {"note", pin->noteUtf8()},
                {"popupOpen", PinNotePopup::instance().isOpen()},
                {"popupHwnd", reinterpret_cast<std::uintptr_t>(popHwnd)},
                {"editHwnd", reinterpret_cast<std::uintptr_t>(editHwnd)},
                {"fgHwnd", reinterpret_cast<std::uintptr_t>(fgHwnd)},
                {"focusHwnd", reinterpret_cast<std::uintptr_t>(focusHwnd)},
                {"floatingBarVisible", barVisible}
            };
        });
    });

    mb.registerHandler("capture.inspectPinOcrState", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        return callOnUiThread([params]() -> nlohmann::json {
            auto pin = tools3000::capture::PinWindow::latestInstance();
            if (!pin || !pin->isAlive()) {
                return {{"success", false}, {"error", "no active pin window"}};
            }
            if (params.contains("mockBlocks") && params["mockBlocks"].is_array()) {
                std::vector<tools3000::capture::PinOcrBlock> blocks;
                for (const auto& item : params["mockBlocks"]) {
                    tools3000::capture::PinOcrBlock b;
                    b.text = item.value("text", "");
                    b.origBox = cv::Rect(
                        item.value("x", 0),
                        item.value("y", 0),
                        item.value("w", 40),
                        item.value("h", 18));
                    b.layoutRegionId = item.value("layoutRegionId", 0);
                    b.alignedRowId = item.value("alignedRowId", -1);
                    blocks.push_back(std::move(b));
                }
                pin->setOcrBlocksForTest(std::move(blocks));
            }
            if (params.contains("mockQrCodes") && params["mockQrCodes"].is_array()) {
                std::vector<tools3000::ocr::OcrQrResult> qrs;
                for (const auto& item : params["mockQrCodes"]) {
                    tools3000::ocr::OcrQrResult q;
                    q.text = item.value("text", "");
                    q.boundingBox = cv::Rect(
                        item.value("x", 0),
                        item.value("y", 0),
                        item.value("w", 48),
                        item.value("h", 48));
                    qrs.push_back(std::move(q));
                }
                pin->setQrCodesForTest(std::move(qrs));
            }
            if (params.value("copyTable", false)) {
                pin->copySelectedOrAllAsTable();
            }
            if (params.value("selectAll", false)) {
                pin->selectAllText();
            }
            if (params.value("copySelected", false)) {
                pin->copySelectedText();
            }
            if (params.value("copyAll", false)) {
                pin->copyAllText();
            }
            if (params.value("extractText", false)) {
                pin->extractText();
            }
            if (params.value("openComparisonPanel", false)) {
                pin->openOcrComparisonPanel();
            }
            if (params.value("clearSelection", false)) {
                pin->clearTextSelection();
            }
            if (params.value("toggleSelectionMode", false)) {
                pin->toggleTextSelectionMode();
            }
            if (params.value("triggerEnsureOcr", false)) {
                pin->ensureOcrExecutedAsync();
            }
            if (params.contains("setTheme") && params["setTheme"].is_string()) {
                tools3000::core::ConfigManager::instance().set<std::string>(
                    "/general/theme", params["setTheme"].get<std::string>());
            }
            if (params.contains("forceHover") && params["forceHover"].is_boolean()) {
                pin->forceHoverStateForTest(params["forceHover"].get<bool>());
            }
            if (params.contains("setScale") && params["setScale"].is_number()) {
                pin->setScale(params["setScale"].get<float>());
            }
            if (params.contains("setOpacity") && params["setOpacity"].is_number()) {
                pin->setOpacity(params["setOpacity"].get<float>());
            }
            if (params.contains("setOcrInFlight") && params["setOcrInFlight"].is_boolean()) {
                pin->setOcrInFlightForTest(params["setOcrInFlight"].get<bool>());
            }
            if (params.contains("setMarkupColorIndex") && params["setMarkupColorIndex"].is_number_integer()) {
                pin->setTextMarkupColorIndex(params["setMarkupColorIndex"].get<int>());
            }
            if (params.contains("annotateMode") && params["annotateMode"].is_string()) {
                const std::string modeStr = params["annotateMode"].get<std::string>();
                if (modeStr == "highlight") {
                    pin->annotateSelectedText(tools3000::capture::TextMarkupMode::Highlight);
                } else if (modeStr == "wavy") {
                    pin->annotateSelectedText(tools3000::capture::TextMarkupMode::WavyUnderline);
                } else if (modeStr == "underline") {
                    pin->annotateSelectedText(tools3000::capture::TextMarkupMode::StraightUnderline);
                }
            }
            if (params.value("undoMarkup", false)) {
                pin->undoPinMarkup();
            }
            if (params.value("redoMarkup", false)) {
                pin->redoPinMarkup();
            }
            if (params.value("startTextReplace", false)) {
                pin->startInPlaceTextReplace();
            }
            if (params.contains("replaceTypeText") && params["replaceTypeText"].is_string()) {
                const std::wstring typed = tools3000::core::WinUtils::utf8ToWstring(
                    params["replaceTypeText"].get<std::string>());
                for (wchar_t ch : typed) {
                    pin->handleTextReplaceChar(ch);
                }
            }
            if (params.contains("commitTextReplace") && params["commitTextReplace"].is_boolean()) {
                pin->commitInPlaceTextReplace(params["commitTextReplace"].get<bool>());
            }
            if (params.value("forceRender", false)) {
                pin->renderForTest();
            }
            if (params.contains("applyEditedRects") && params["applyEditedRects"].is_array()) {
                const cv::Mat cleanBase = pin->cleanBaseImage().empty()
                    ? pin->sourceImage().clone()
                    : pin->cleanBaseImage().clone();
                tools3000::capture::MarkupEngine engine;
                engine.setBaseImage(cleanBase);
                if (params.value("appendExistingMarkup", true)) {
                    engine.importElements(pin->markupElements());
                }
                for (const auto& item : params["applyEditedRects"]) {
                    const int x1 = item.value("x1", 0);
                    const int y1 = item.value("y1", 0);
                    const int x2 = item.value("x2", 20);
                    const int y2 = item.value("y2", 20);
                    tools3000::capture::MarkupColor col{
                        static_cast<uint8_t>(std::clamp(item.value("r", 239), 0, 255)),
                        static_cast<uint8_t>(std::clamp(item.value("g", 68), 0, 255)),
                        static_cast<uint8_t>(std::clamp(item.value("b", 68), 0, 255)),
                        255
                    };
                    auto* rectElem = engine.drawRectangle(cv::Point(x1, y1), cv::Point(x2, y2), col, 2.0f);
                    if (rectElem && item.value("fill", false)) {
                        rectElem->fill = true;
                    }
                }
                const cv::Mat precomp = engine.getCompositeImage(false);
                pin->applyEditedMarkup(cleanBase, engine.exportElements(), precomp);
            }
            RECT winRc{};
            if (pin->hwnd()) GetWindowRect(pin->hwnd(), &winRc);
            int sampleB = -1, sampleG = -1, sampleR = -1;
            if (params.contains("sampleX") && params.contains("sampleY") && !pin->sourceImage().empty()) {
                const int sx = std::clamp(params.value("sampleX", 0), 0, pin->sourceImage().cols - 1);
                const int sy = std::clamp(params.value("sampleY", 0), 0, pin->sourceImage().rows - 1);
                const cv::Mat& srcImg = pin->sourceImage();
                if (srcImg.channels() >= 3) {
                    const uint8_t* rowPtr = srcImg.ptr<uint8_t>(sy) + sx * srcImg.channels();
                    sampleB = rowPtr[0];
                    sampleG = rowPtr[1];
                    sampleR = rowPtr[2];
                }
            }
            const auto tbRect = pin->hoverToolbarRect();
            const auto txtRect = pin->textButtonRect();
            const auto invRect = pin->invertButtonRect();
            const auto& extBar = tools3000::capture::PinFloatingBarWindow::instance();
            const bool extBarActive = extBar.isVisible() && extBar.ownerHwnd() == pin->hwnd();
            const RECT extPanelRc = extBarActive ? extBar.panelScreenRect() : RECT{};
            const double effectiveToolbarW = (tbRect.right > tbRect.left)
                ? static_cast<double>(tbRect.right - tbRect.left)
                : static_cast<double>((std::max)(0L, extPanelRc.right - extPanelRc.left));
            const double effectiveToolbarH = (tbRect.bottom > tbRect.top)
                ? static_cast<double>(tbRect.bottom - tbRect.top)
                : static_cast<double>((std::max)(0L, extPanelRc.bottom - extPanelRc.top));
            const bool effectiveToolbarIsDark = extBarActive ? extBar.lastRenderedIsDark() : pin->lastToolbarIsDark();
            RECT extTextBtnRc{}, extInvertBtnRc{}, extGroupBtnRc{};
            const bool hasExtTextBtn = extBarActive && extBar.itemScreenRectByCommand(4 /*kPinBtnText*/, extTextBtnRc);
            const bool hasExtInvertBtn = extBarActive && extBar.itemScreenRectByCommand(2 /*kPinBtnInvert*/, extInvertBtnRc);
            const bool hasExtGroupBtn = extBarActive && extBar.itemScreenRectByCommand(9 /*kPinBtnGroupBadge*/, extGroupBtnRc);
            const auto& borderChrome = tools3000::capture::PinBorderChromeWindow::instance();
            const bool borderActiveForPin = borderChrome.isVisibleFor(pin->hwnd());
            const RECT borderTopStrip = borderActiveForPin
                ? borderChrome.activeStripRectForOwnerForTest(pin->hwnd(), 0)
                : RECT{};
            const auto copyFloatingRect = pin->copyFloatingButtonRect();
            const auto copyTblRect = pin->copyTableFloatingButtonRect();
            const auto openPnlRect = pin->openPanelFloatingButtonRect();
            const auto hlRect = pin->highlightFloatingButtonRect();
            const auto wavyRect = pin->wavyFloatingButtonRect();
            const auto ulRect = pin->underlineFloatingButtonRect();
            const auto trRect = pin->textReplaceFloatingButtonRect();
            const auto trDragRect = pin->textReplaceDragHandleRect();
            const auto undoFloatingRect = pin->undoFloatingButtonRect();
            std::string latestTextReplaceText;
            double latestTextReplaceOffsetX = 0.0;
            double latestTextReplaceOffsetY = 0.0;
            for (auto it = pin->markupElements().rbegin(); it != pin->markupElements().rend(); ++it) {
                if (it->tool == tools3000::capture::MarkupTool::TextReplace) {
                    latestTextReplaceText = it->text;
                    latestTextReplaceOffsetX = it->replaceOffsetX;
                    latestTextReplaceOffsetY = it->replaceOffsetY;
                    break;
                }
            }
            return {
                {"success", true},
                {"pinHwnd", static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(pin->hwnd()))},
                {"textSelectionMode", pin->isTextSelectionMode()},
                {"selectedBlockCount", static_cast<int>(pin->selectedTextBlockCount())},
                {"selectedText", pin->selectedTextUtf8()},
                {"hasDetectedTable", pin->hasDetectedTable()},
                {"qrCodeCount", static_cast<int>(pin->qrCodeCount())},
                {"hoveredBlockIndex", pin->hoveredBlockIndex()},
                {"copyTableBtnVisible", copyTblRect.right > copyTblRect.left},
                {"openPanelBtnVisible", openPnlRect.right > openPnlRect.left},
                {"highlightBtnVisible", hlRect.right > hlRect.left},
                {"wavyBtnVisible", wavyRect.right > wavyRect.left},
                {"underlineBtnVisible", ulRect.right > ulRect.left},
                {"textReplaceBtnVisible", trRect.right > trRect.left},
                {"editingTextReplace", pin->isEditingTextReplace()},
                {"latestTextReplaceText", latestTextReplaceText},
                {"latestTextReplaceOffsetX", latestTextReplaceOffsetX},
                {"latestTextReplaceOffsetY", latestTextReplaceOffsetY},
                {"trDragHandleVisible", trDragRect.right > trDragRect.left},
                {"trDragHandleCenterX", static_cast<int>(std::lround((trDragRect.left + trDragRect.right) * 0.5f))},
                {"trDragHandleCenterY", static_cast<int>(std::lround((trDragRect.top + trDragRect.bottom) * 0.5f))},
                {"undoBtnVisible", undoFloatingRect.right > undoFloatingRect.left},
                {"canUndoPinMarkup", pin->canUndoPinMarkup()},
                {"canRedoPinMarkup", pin->canRedoPinMarkup()},
                {"textMarkupColorIndex", pin->textMarkupColorIndex()},
                {"ocrReady", pin->isOcrReady()},
                {"ocrInFlight", pin->isOcrInFlight()},
                {"ocrRunCount", pin->ocrRunCount()},
                {"ocrPanelText", tools3000::ocr::OcrResultWindow::instance().currentTextUtf8()},
                {"globalOcrWorkers", tools3000::capture::PinWindow::globalActiveOcrWorkerCount()},
                {"origWidth", pin->origWidth()},
                {"origHeight", pin->origHeight()},
                {"scale", pin->scale()},
                {"cleanWidth", pin->cleanBaseImage().cols},
                {"cleanHeight", pin->cleanBaseImage().rows},
                {"sourceWidth", pin->sourceImage().cols},
                {"sourceHeight", pin->sourceImage().rows},
                {"markupCount", static_cast<int>(pin->markupElements().size())},
                {"windowWidth", static_cast<int>(winRc.right - winRc.left)},
                {"windowHeight", static_cast<int>(winRc.bottom - winRc.top)},
                {"sampleB", sampleB},
                {"sampleG", sampleG},
                {"sampleR", sampleR},
                {"isGeneratedCard", pin->isGeneratedCard()},
                {"groupId", pin->groupId()},
                {"pinnedSourceText", tools3000::core::WinUtils::wstringToUtf8(pin->pinnedSourceText())},
                {"hoverToolbarVisible", pin->isHoverToolbarVisible()},
                {"inCanvasToolbarVisible", tbRect.right > tbRect.left && tbRect.bottom > tbRect.top},
                {"externalToolbarVisible", extBarActive},
                {"toolbarExternalHwnd", static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(extBarActive ? extBar.hwnd() : nullptr))},
                {"toolbarDockSide", extBarActive ? static_cast<int>(extBar.activeDockSide()) : -1},
                {"toolbarPanelLeft", static_cast<int>(extPanelRc.left)},
                {"toolbarPanelTop", static_cast<int>(extPanelRc.top)},
                {"toolbarPanelRight", static_cast<int>(extPanelRc.right)},
                {"toolbarPanelBottom", static_cast<int>(extPanelRc.bottom)},
                {"toolbarWidth", effectiveToolbarW},
                {"toolbarHeight", effectiveToolbarH},
                {"textBtnCenterX", static_cast<int>(std::lround((txtRect.left + txtRect.right) * 0.5f))},
                {"textBtnCenterY", static_cast<int>(std::lround((txtRect.top + txtRect.bottom) * 0.5f))},
                {"invertBtnCenterX", static_cast<int>(std::lround((invRect.left + invRect.right) * 0.5f))},
                {"invertBtnCenterY", static_cast<int>(std::lround((invRect.top + invRect.bottom) * 0.5f))},
                {"extTextBtnScreenX", hasExtTextBtn ? static_cast<int>((extTextBtnRc.left + extTextBtnRc.right) / 2) : 0},
                {"extTextBtnScreenY", hasExtTextBtn ? static_cast<int>((extTextBtnRc.top + extTextBtnRc.bottom) / 2) : 0},
                {"extInvertBtnScreenX", hasExtInvertBtn ? static_cast<int>((extInvertBtnRc.left + extInvertBtnRc.right) / 2) : 0},
                {"extInvertBtnScreenY", hasExtInvertBtn ? static_cast<int>((extInvertBtnRc.top + extInvertBtnRc.bottom) / 2) : 0},
                {"extGroupBtnScreenX", hasExtGroupBtn ? static_cast<int>((extGroupBtnRc.left + extGroupBtnRc.right) / 2) : 0},
                {"extGroupBtnScreenY", hasExtGroupBtn ? static_cast<int>((extGroupBtnRc.top + extGroupBtnRc.bottom) / 2) : 0},
                {"borderChromeVisible", borderActiveForPin},
                {"borderChromeCaptureExcluded", borderActiveForPin && borderChrome.isCaptureExcluded()},
                {"borderChromeTopStripBottom", static_cast<int>(borderTopStrip.bottom)},
                {"showBorder", pin->showBorder()},
                {"showShadow", pin->showShadow()},
                {"isBorderlessPure", pin->isBorderlessPureMode()},
                {"copyFloatingCenterX", static_cast<int>(std::lround((copyFloatingRect.left + copyFloatingRect.right) * 0.5f))},
                {"copyFloatingCenterY", static_cast<int>(std::lround((copyFloatingRect.top + copyFloatingRect.bottom) * 0.5f))},
                {"pressedToolbarBtn", pin->pressedToolbarBtn()},
                {"isDragging", pin->isDragging()},
                {"isInverted", pin->isInverted()},
                {"isFolded", pin->isFolded()},
                {"opacity", pin->opacity()},
                {"lastChromeIsDark", pin->lastChromeIsDark()},
                {"lastToolbarIsDark", effectiveToolbarIsDark},
                {"lastRenderedPixelGrid", pin->lastRenderedPixelGrid()},
                {"lastRenderedOcrBadge", pin->lastRenderedOcrBadge()},
                {"activeHudBadgeText", tools3000::core::WinUtils::wstringToUtf8(pin->activeHudBadgeText())}
            };
        });
    });

    mb.registerHandler("capture.pinGroupControl", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        return callOnUiThread([params]() -> nlohmann::json {
            tools3000::capture::PinGroupPalette::ensureLoadedFromConfig();
            int autoAssignedGroup = 0;
            bool metaChanged = false;

            if (params.contains("updateGroupMeta") && params["updateGroupMeta"].is_object()) {
                const auto& meta = params["updateGroupMeta"];
                const int gid = meta.value("id", 0);
                if (gid >= tools3000::capture::PinGroupConstants::kMinGroupId &&
                    gid <= tools3000::capture::PinGroupConstants::kMaxGroupId) {
                    std::optional<std::wstring> newName;
                    std::optional<std::string> newColor;
                    if (meta.contains("name") && meta["name"].is_string()) {
                        newName = tools3000::core::WinUtils::utf8ToWstring(meta["name"].get<std::string>());
                    }
                    if (meta.contains("colorHex") && meta["colorHex"].is_string()) {
                        newColor = meta["colorHex"].get<std::string>();
                    }
                    std::optional<std::wstring_view> nameView = newName.has_value()
                        ? std::optional<std::wstring_view>(*newName) : std::nullopt;
                    std::optional<std::string_view> colorView = newColor.has_value()
                        ? std::optional<std::string_view>(*newColor) : std::nullopt;
                    if (tools3000::capture::PinGroupPalette::setGroupCustomization(gid, nameView, colorView)) {
                        if (meta.value("ensureCreated", false)) {
                            tools3000::capture::PinWindow::ensureExplicitGroupCreated(gid);
                        }
                        metaChanged = true;
                    }
                }
            }
            if (params.contains("renameGroup") && params["renameGroup"].is_object()) {
                const auto& rn = params["renameGroup"];
                const int gid = rn.value("id", 0);
                if (rn.contains("name") && rn["name"].is_string()) {
                    const std::wstring wname = tools3000::core::WinUtils::utf8ToWstring(rn["name"].get<std::string>());
                    if (tools3000::capture::PinGroupPalette::setGroupName(gid, wname)) {
                        metaChanged = true;
                    }
                }
            }
            if (params.contains("recolorGroup") && params["recolorGroup"].is_object()) {
                const auto& rc = params["recolorGroup"];
                const int gid = rc.value("id", 0);
                if (rc.contains("colorHex") && rc["colorHex"].is_string()) {
                    if (tools3000::capture::PinGroupPalette::setGroupColor(gid, rc["colorHex"].get<std::string>())) {
                        metaChanged = true;
                    }
                }
            }
            if (params.contains("resetGroupMeta") && params["resetGroupMeta"].is_number_integer()) {
                tools3000::capture::PinGroupPalette::resetGroupCustomization(params["resetGroupMeta"].get<int>());
                metaChanged = true;
            }
            if (params.value("resetAllGroupMeta", false)) {
                tools3000::capture::PinGroupPalette::resetAllCustomizations();
                metaChanged = true;
            }
            int createdGroup = 0;
            size_t affectedCount = 0;
            if (params.contains("assignLatestGroup") && params["assignLatestGroup"].is_number_integer()) {
                if (auto pin = tools3000::capture::PinWindow::latestInstance()) {
                    pin->setGroupId(params["assignLatestGroup"].get<int>());
                }
            }
            if (params.value("createNewGroup", false)) {
                const bool assignLatest = params.value("assignLatestToNewGroup", false);
                auto targetPin = assignLatest ? tools3000::capture::PinWindow::latestInstance() : nullptr;
                createdGroup = tools3000::capture::PinWindow::createAndActivateNewGroup(targetPin.get());
            }
            if (params.value("autoGroupUngrouped", false)) {
                autoAssignedGroup = tools3000::capture::PinWindow::groupAllUngrouped();
            }
            if (params.contains("filterGroup") && params["filterGroup"].is_number_integer()) {
                tools3000::capture::PinWindow::setActiveGroupFilter(params["filterGroup"].get<int>());
            }
            if (params.contains("arrangeGroup") && params["arrangeGroup"].is_number_integer()) {
                tools3000::capture::PinWindow::arrangeGroup(params["arrangeGroup"].get<int>());
            }
            if (params.contains("dissolveGroup") && params["dissolveGroup"].is_number_integer()) {
                affectedCount = tools3000::capture::PinWindow::dissolveGroup(params["dissolveGroup"].get<int>());
            }
            if (params.contains("setGroupBarMode") && params["setGroupBarMode"].is_string()) {
                const auto mode = tools3000::capture::PinGroupBarOverlay::parseDisplayMode(
                    params["setGroupBarMode"].get<std::string>());
                tools3000::core::ConfigManager::instance().set(
                    "/capture/pinGroupBarMode",
                    std::string(tools3000::capture::PinGroupBarOverlay::displayModeToString(mode)));
                tools3000::capture::PinWindow::refreshAllVisualsAndGroupBar();
            }
            if (params.contains("closeGroup") && params["closeGroup"].is_number_integer()) {
                affectedCount = tools3000::capture::PinWindow::closeGroup(params["closeGroup"].get<int>());
            }
            if (params.value("toggleHideAll", false)) {
                tools3000::capture::PinWindow::toggleHideAll();
            }
            if (params.value("arrangeAll", false)) {
                tools3000::capture::PinWindow::arrangeAll();
            }
            if (params.value("closeAll", false)) {
                tools3000::capture::PinWindow::closeAll();
            }

            const bool zh = tools3000::core::isUiLanguageChinese();
            nlohmann::json groupCounts = nlohmann::json::array();
            nlohmann::json groupsJson = nlohmann::json::array();
            if (metaChanged) {
                tools3000::capture::PinWindow::refreshAllVisualsAndGroupBar();
            }
            const int activeFilter = tools3000::capture::PinWindow::activeGroupFilter();
            nlohmann::json catalogJson = nlohmann::json::array();
            nlohmann::json palettePresetsJson = nlohmann::json::array();
            const auto& presets = tools3000::capture::PinGroupPalette::presetPaletteHexes();
            for (int idx = 0; idx < static_cast<int>(presets.size()); ++idx) {
                palettePresetsJson.push_back({
                    {"slot", idx + 1},
                    {"hex", std::string(presets[static_cast<size_t>(idx)])},
                    {"name", tools3000::core::WinUtils::wstringToUtf8(
                        std::wstring(tools3000::capture::PinGroupPalette::presetColorName(idx + 1, zh)))}
                });
            }
            for (int g = 0; g <= tools3000::capture::PinGroupConstants::kMaxGroupId; ++g) {
                const int cnt = static_cast<int>(tools3000::capture::PinWindow::countInGroup(g));
                groupCounts.push_back(cnt);
                if (g >= tools3000::capture::PinGroupConstants::kMinGroupId) {
                    const bool isCreated = tools3000::capture::PinWindow::isExplicitGroupCreated(g);
                    const bool hasCustom = tools3000::capture::PinGroupPalette::hasCustomization(g);
                    auto buildEntry = [&]() -> nlohmann::json {
                        return {
                            {"id", g},
                            {"count", cnt},
                            {"explicitCreated", isCreated},
                            {"hasCustomization", hasCustom},
                            {"shortLabel", tools3000::core::WinUtils::wstringToUtf8(
                                tools3000::capture::PinGroupPalette::shortLabel(g, zh))},
                            {"fullLabel", tools3000::core::WinUtils::wstringToUtf8(
                                tools3000::capture::PinGroupPalette::fullLabel(g, zh))},
                            {"customName", tools3000::core::WinUtils::wstringToUtf8(
                                tools3000::capture::PinGroupPalette::customName(g))},
                            {"customColorHex", tools3000::capture::PinGroupPalette::customColorHex(g)},
                            {"defaultColorHex", tools3000::capture::PinGroupPalette::defaultHex(g)},
                            {"colorHex", tools3000::capture::PinGroupPalette::accentHex(g)}
                        };
                    };
                    if (g <= tools3000::capture::PinGroupConstants::kDefaultQuickGroupCount ||
                        cnt > 0 || isCreated || activeFilter == g || hasCustom) {
                        catalogJson.push_back(buildEntry());
                    }
                    if (cnt > 0 || isCreated || activeFilter == g || hasCustom) {
                        groupsJson.push_back({
                            {"id", g},
                            {"count", cnt},
                            {"explicitCreated", isCreated},
                            {"shortLabel", tools3000::core::WinUtils::wstringToUtf8(
                                tools3000::capture::PinGroupPalette::shortLabel(g, zh))},
                            {"fullLabel", tools3000::core::WinUtils::wstringToUtf8(
                                tools3000::capture::PinGroupPalette::fullLabel(g, zh))},
                            {"customName", tools3000::core::WinUtils::wstringToUtf8(
                                tools3000::capture::PinGroupPalette::customName(g))},
                            {"customColorHex", tools3000::capture::PinGroupPalette::customColorHex(g)},
                            {"defaultColorHex", tools3000::capture::PinGroupPalette::defaultHex(g)},
                            {"hasCustomization", hasCustom},
                            {"colorHex", tools3000::capture::PinGroupPalette::accentHex(g)}
                        });
                    }
                }
            }
            const int ungroupedCount = groupCounts.empty() ? 0 : groupCounts[0].get<int>();
            auto latest = tools3000::capture::PinWindow::latestInstance();
            return {
                {"success", true},
                {"totalCount", static_cast<int>(tools3000::capture::PinWindow::count())},
                {"ungroupedCount", ungroupedCount},
                {"activeFilter", activeFilter},
                {"allHidden", tools3000::capture::PinWindow::isAllHidden()},
                {"groupBarVisible", tools3000::capture::PinGroupBarOverlay::instance().isVisible()},
                {"groupBarMode", tools3000::capture::PinGroupBarOverlay::displayModeToString(
                    tools3000::capture::PinGroupBarOverlay::loadConfiguredDisplayMode())},
                {"latestGroupId", latest ? latest->groupId() : 0},
                {"latestHwnd", latest ? static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(latest->hwnd())) : 0ULL},
                {"autoAssignedGroup", autoAssignedGroup},
                {"createdGroup", createdGroup},
                {"affectedCount", static_cast<int>(affectedCount)},
                {"maxGroupId", tools3000::capture::PinGroupConstants::kMaxGroupId},
                {"nextAvailableGroupId", tools3000::capture::PinWindow::nextAvailableGroupId()},
                {"palettePresets", std::move(palettePresetsJson)},
                {"catalog", std::move(catalogJson)},
                {"groupCounts", std::move(groupCounts)},
                {"groups", std::move(groupsJson)}
            };
        });
    });

    mb.registerHandler("history.open", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        const uint64_t id = params.value("id", static_cast<uint64_t>(0));
        const int index = params.value("index", -1);
        auto& hist = tools3000::capture::CaptureHistory::instance();
        const auto entry = (id > 0) ? hist.getById(id) : hist.get(index);
        if (!entry || entry->image.empty()) {
            return {{"success", false}, {"error", "history entry not found"}};
        }
        return callOnUiThread([entry]() -> nlohmann::json {
            const auto& reg = entry->region;
            const auto pin = tools3000::capture::PinWindow::createWithAutoFit(
                entry->image, tools3000::capture::PinSpawnOrigin::CaptureHistory, nullptr, (reg.width > 0 && reg.height > 0) ? &reg : nullptr);
            return {{"success", static_cast<bool>(pin)}};
        });
    });

    PinWindow::initializeSessionPersistence(
        tools3000::core::WinUtils::previousSessionEndedUncleanly(),
        [](size_t count, bool fromCrash) {
            if (!fromCrash || count == 0) return;
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trFmtW(L"已从上次异常退出中自动恢复 {0} 张贴图", L"Recovered {0} pin(s) from unexpected shutdown", {std::to_wstring(count)})});
        });
}

} // namespace tools3000::capture
