#include "capture/CaptureEditorRegistrar.h"

#include "capture/core/CaptureHistory.h"
#include "capture/core/CaptureRegionHistory.h"
#include "capture/core/CaptureWorkflowBridge.h"
#include "capture/core/PinEditorBridge.h"
#include "capture/core/ScreenCapture.h"
#include "capture/editor/CaptureOverlay.h"
#include "capture/editor/CollageEditorWindow.h"
#include "capture/editor/RegionWorkflowBridge.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/editor/ScrollCaptureOverlay.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/utils/WinUtils.h"

#include <windows.h>

#include <algorithm>
#include <cstdint>
#include <initializer_list>
#include <string>
#include <utility>
#include <vector>

namespace tools3000::capture {

void registerCaptureEditorModule(CaptureRegistrarContext& ctx) {
    auto& mb = tools3000::core::MessageBridge::instance();
    auto& bus = tools3000::core::EventBus::instance();
    auto& hotkeys = tools3000::core::HotkeyManager::instance();
    const auto runOnUiThread = ctx.runOnUiThread;
    const auto callOnUiThread = ctx.callOnUiThread;
    const auto ocrPending = ctx.ocrPending;

    PinEditorBridge::registerHandlers(
        []() { return CaptureOverlay::instance().isOverlayVisible(); },
        [](std::vector<cv::Mat> imgs, int mode) {
            CollageEditorWindow::instance().openWithImages(std::move(imgs), static_cast<CollageLayoutMode>(mode));
        },
        [](const cv::Mat& base, const std::vector<MarkupElement>& elems, const CaptureRegion& rect,
           PinEditorBridge::EditPinnedMarkupCallback cb) {
            CaptureOverlay::instance().startEditPinnedMarkup(base, elems, rect, std::move(cb));
        },
        []() { return CaptureOverlay::instance().lastEditPinnedScreenRect(); });

    CaptureWorkflowBridge::registerHandlers(
        [](const CaptureOptions& opts, RecordScopeMode scope, RecordSelectionCallback cb) {
            auto& ov = CaptureOverlay::instance();
            if (cb) ov.setRecordCallback(std::move(cb));
            ov.startSelection(opts, OverlayMode::RecordRegion, scope);
        },
        [](RecordSelectionCallback cb) { CaptureOverlay::instance().setRecordCallback(std::move(cb)); },
        []() { return CaptureOverlay::instance().isOverlayVisible(); },
        []() { CaptureOverlay::instance().cancel(); });

    ctx.eventSubscriptions.push_back(
        bus.subscribe<tools3000::core::ActionTriggerScreenshotEvent>(
            [runOnUiThread, ocrPending](const tools3000::core::ActionTriggerScreenshotEvent& ev) {
                runOnUiThread([ev, ocrPending]() {
                    if (ocrPending) ocrPending->store(false);
                    auto opts = configuredCaptureOptions();
                    (void)applyGestureSpatialBoundsToCaptureOptions(opts, ev);
                    tools3000::capture::ScreenCapture::instance().startCapture(opts);
                });
            }));

    hotkeys.registerHotkey("Screenshot", configuredHotkey("Screenshot", {tools3000::core::ModKey::None, VK_F1}), [ocrPending]() {
        if (ocrPending) ocrPending->store(false);
        tools3000::capture::ScreenCapture::instance().startCapture(configuredCaptureOptionsForHotkey("Screenshot"));
    });
    hotkeys.registerHotkey("Repeat Last Capture", configuredHotkey("Repeat Last Capture", {tools3000::core::ModKey::Shift, VK_F1}), [ocrPending]() {
        if (ocrPending) ocrPending->store(false);
        auto opts = configuredCaptureOptionsForHotkey("Repeat Last Capture");
        opts.autoApplyLastRegion = true;
        tools3000::capture::ScreenCapture::instance().startCapture(opts);
    });
    hotkeys.registerHotkey("Delayed Capture", configuredHotkey("Delayed Capture", {}), [ocrPending]() {
        if (ocrPending) ocrPending->store(false);
        const auto opts = configuredCaptureOptionsForHotkey("Delayed Capture");
        tools3000::core::MainThreadDispatcher::instance().post([opts]() {
            tools3000::capture::ScreenCapture::instance().startDelayedCapture(opts, opts.captureDelaySeconds);
        });
    });
    hotkeys.registerHotkey("Quick Fullscreen Capture", configuredHotkey("Quick Fullscreen Capture", {}), [ocrPending]() {
        if (ocrPending) ocrPending->store(false);
        const auto opts = configuredCaptureOptionsForHotkey("Quick Fullscreen Capture");
        tools3000::core::MainThreadDispatcher::instance().post([opts]() {
            (void)tools3000::capture::ScreenCapture::instance().captureFullScreen(opts);
        });
    });
    hotkeys.registerHotkey("Quick Window Capture", configuredHotkey("Quick Window Capture", {}), [ocrPending]() {
        if (ocrPending) ocrPending->store(false);
        const HWND fg = GetForegroundWindow();
        const auto opts = configuredCaptureOptionsForHotkey("Quick Window Capture");
        tools3000::core::MainThreadDispatcher::instance().post([fg, opts]() {
            (void)tools3000::capture::ScreenCapture::instance().captureWindow(fg, opts);
        });
    });
    for (const auto& [hkName, relAct] : std::initializer_list<std::pair<const char*, const char*>>{
             {"Quick Pin Capture", "pin"}, {"Quick Copy Capture", "copy"},
             {"Quick OCR Capture", "ocr"}, {"Quick Translate Capture", "translate"}}) {
        hotkeys.registerHotkey(hkName, configuredHotkey(hkName, {}), [hkName, relAct, ocrPending]() {
            if (ocrPending) ocrPending->store(false);
            auto opts = configuredCaptureOptionsForHotkey(hkName);
            opts.afterSelectionAction = relAct;
            opts.suppressFirstRunGuide = true;
            tools3000::capture::ScreenCapture::instance().startCapture(opts);
        });
    }

    mb.registerHandler("capture.triggerScreenshot", [runOnUiThread, ocrPending](const nlohmann::json&) -> nlohmann::json {
        runOnUiThread([ocrPending]() {
            if (ocrPending) ocrPending->store(false);
            tools3000::capture::ScreenCapture::instance().startCapture(configuredCaptureOptions());
        });
        return {{"success", true}};
    });

    mb.registerHandler("capture.triggerDelayed", [runOnUiThread, ocrPending](const nlohmann::json& params) -> nlohmann::json {
        auto opts = configuredCaptureOptions();
        int delaySeconds = opts.captureDelaySeconds;
        if (params.is_object() && params.contains("delaySeconds") && params["delaySeconds"].is_number_integer()) {
            delaySeconds = std::clamp(params["delaySeconds"].get<int>(), 0, 10);
        }
        runOnUiThread([opts, delaySeconds, ocrPending]() {
            if (ocrPending) ocrPending->store(false);
            if (delaySeconds <= 0) {
                tools3000::capture::ScreenCapture::instance().startCapture(opts);
            } else {
                tools3000::capture::ScreenCapture::instance().startDelayedCapture(opts, delaySeconds);
            }
        });
        return {{"success", true}, {"delaySeconds", delaySeconds}};
    });

    mb.registerHandler("capture.triggerFullscreen", [callOnUiThread, ocrPending](const nlohmann::json&) -> nlohmann::json {
        return callOnUiThread([ocrPending]() -> nlohmann::json {
            if (ocrPending) ocrPending->store(false);
            const auto res = tools3000::capture::ScreenCapture::instance().captureFullScreen(configuredCaptureOptions());
            return {
                {"success", res.success},
                {"filePath", res.filePath},
                {"width", res.imageWidth},
                {"height", res.imageHeight},
                {"error", res.errorMessage}
            };
        });
    });

    mb.registerHandler("capture.triggerActiveWindow", [callOnUiThread, ocrPending](const nlohmann::json& params) -> nlohmann::json {
        HWND targetHwnd = nullptr;
        if (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_integer()) {
            targetHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(params["hwnd"].get<int64_t>()));
        }
        if (!targetHwnd || !IsWindow(targetHwnd)) {
            targetHwnd = GetForegroundWindow();
        }
        return callOnUiThread([targetHwnd, ocrPending]() -> nlohmann::json {
            if (ocrPending) ocrPending->store(false);
            const auto res = tools3000::capture::ScreenCapture::instance().captureWindow(
                targetHwnd, configuredCaptureOptions());
            return {
                {"success", res.success},
                {"filePath", res.filePath},
                {"width", res.imageWidth},
                {"height", res.imageHeight},
                {"error", res.errorMessage}
            };
        });
    });

    mb.registerHandler("capture.triggerWithRegion", [runOnUiThread, ocrPending](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object()) return {{"success", false}, {"error", "invalid payload"}};
        RECT targetRect{};
        std::string targetName;
        bool found = false;
        if (params.contains("id") && params["id"].is_string()) {
            CaptureRegionEntry entry{};
            if (CaptureRegionHistory::instance().findById(params["id"].get<std::string>(), entry)) {
                targetRect = entry.rect;
                targetName = entry.name;
                found = true;
            }
        }
        if (!found && params.contains("l") && params.contains("t") &&
            params.contains("r") && params.contains("b") &&
            params["l"].is_number_integer() && params["t"].is_number_integer() &&
            params["r"].is_number_integer() && params["b"].is_number_integer()) {
            targetRect = RECT{
                params["l"].get<LONG>(),
                params["t"].get<LONG>(),
                params["r"].get<LONG>(),
                params["b"].get<LONG>()
            };
            targetName = params.value("name", std::string{});
            found = CaptureRegionHistory::isValidRect(targetRect);
        }
        if (!found) {
            return {{"success", false}, {"error", "region not found"}};
        }
        runOnUiThread([targetRect, targetName, ocrPending]() {
            if (ocrPending) ocrPending->store(false);
            auto opts = configuredCaptureOptions();
            opts.hasInitialRegion = true;
            opts.initialRegion = targetRect;
            opts.initialRegionName = targetName;
            tools3000::capture::ScreenCapture::instance().startCapture(opts);
        });
        return {{"success", true}};
    });

    mb.registerHandler("capture.inspectScrollControlBar", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        return callOnUiThread([params]() -> nlohmann::json {
            const float scale = params.value("scale", 1.0f);
            const bool chinese = params.value("chinese", true);
            const bool paused = params.value("paused", false);
            const auto snap = ScrollCaptureOverlay::instance().computeControlBarLayoutForTest(scale, chinese, paused);
            nlohmann::json buttons = nlohmann::json::array();
            for (size_t i = 0; i < snap.buttonRects.size(); ++i) {
                buttons.push_back({
                    {"left", snap.buttonRects[i].left},
                    {"top", snap.buttonRects[i].top},
                    {"right", snap.buttonRects[i].right},
                    {"bottom", snap.buttonRects[i].bottom},
                    {"keycap", tools3000::core::WinUtils::wstringToUtf8(snap.keycaps[i])}
                });
            }
            return {
                {"success", true},
                {"barWidth", snap.barWidth},
                {"barHeight", snap.barHeight},
                {"dividerX", snap.dividerX},
                {"buttons", buttons}
            };
        });
    });

    mb.registerHandler("capture.scrollCaptureE2eControl", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        return callOnUiThread([params]() -> nlohmann::json {
            const std::string action = params.value("action", std::string{"state"});
            auto& sc = ScrollCapture::instance();
            auto parseMode = [](const std::string& s) {
                if (s == "manual") return ScrollMode::Manual;
                if (s == "horizontal") return ScrollMode::Horizontal;
                if (s == "freepan") return ScrollMode::FreePan;
                return ScrollMode::Auto;
            };
            if (action == "start") {
                RECT rc{params.value("left", 100), params.value("top", 100), params.value("right", 500), params.value("bottom", 400)};
                ScrollCaptureOptions opts{};
                opts.captureRect = rc;
                opts.mode = parseMode(params.value("mode", std::string{"auto"}));
                opts.interactiveHoldAtBottom = true;
                opts.isUiHotZone = [](POINT pt) { return ScrollCaptureOverlay::instance().isPointInControlZone(pt); };
                ScrollCaptureOverlay::instance().show(rc);
                sc.start(opts);
                if (!sc.isRunning()) ScrollCaptureOverlay::instance().hide();
            } else if (action == "switchDirection") {
                sc.switchDirection(parseMode(params.value("mode", std::string{"auto"})));
            } else if (action == "toggleAutoScroll") {
                sc.toggleAutoScroll();
            } else if (action == "undo") {
                sc.undoLastSegment();
            } else if (action == "finish") {
                sc.requestFinish(ScrollFinishAction::Copy);
            } else if (action == "cancel") {
                sc.requestCancel();
            }
            const SIZE dims = sc.stitchedDimensions();
            return {
                {"success", true},
                {"running", sc.isRunning()},
                {"frameCount", sc.currentFrameCount()},
                {"width", dims.cx},
                {"height", dims.cy},
                {"overlapLost", sc.isOverlapLost()},
                {"runtimeState", static_cast<int>(sc.runtimeState())},
                {"mode", static_cast<int>(sc.mode())}
            };
        });
    });

    mb.registerHandler("history.editMarkup", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        const uint64_t id = params.value("id", static_cast<uint64_t>(0));
        const int index = params.value("index", -1);
        auto& hist = tools3000::capture::CaptureHistory::instance();
        const auto entry = (id > 0) ? hist.getById(id) : hist.get(index);
        if (!entry || entry->image.empty()) {
            return {{"success", false}, {"error", "history entry not found"}};
        }
        return callOnUiThread([entry]() -> nlohmann::json {
            const bool started = tools3000::capture::CaptureOverlay::instance().startEditHistoryImage(
                entry->image, entry->region, entry->sourceApp, entry->windowTitle);
            return {{"success", started}};
        });
    });

    mb.registerHandler("capture.editImageWithSidecar", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
        const std::string p = params.value("path", std::string{});
        if (p.empty()) return {{"success", false}, {"error", "image path is required"}};
        const std::wstring wp = tools3000::core::WinUtils::utf8ToWstring(p);
        const std::string app = params.value("sourceApp", std::string{});
        const std::string title = params.value("windowTitle", std::string{});
        return callOnUiThread([wp, app, title]() -> nlohmann::json {
            return {{"success", tools3000::capture::CaptureOverlay::instance().startEditImageFileWithSidecar(wp, app, title)}};
        });
    });

    registerRegionWorkflowHandlers(mb);
}

} // namespace tools3000::capture
