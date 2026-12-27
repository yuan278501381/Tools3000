// ─────────────────────────────────────────────────────────────────────────────
// HostSubsystemCommandAndSearchWiring.cpp — 托盘、内置命令、搜索、QuickLook与翻译热键装配
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostSubsystemWiring.h"

#include "core/commands/ActionPipelineEngine.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/logger/Logger.h"
#include "core/translate/TranslationService.h"
#include "core/utils/ActiveFolderDetector.h"
#include "core/utils/QuickLookCompatPipeServer.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/WinUtils.h"
#include "host/HostForegroundAndShortcuts.h"
#include "host/HostIpcRouter.h"
#include "host/HostRuntimeState.h"
#include "host/ManagedChildRegistry.h"
#include "tray/TrayIcon.h"
#include "ui/ExplorerTypeToSearchBridge.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/InPlaceTextReplacer.h"
#include "ui/NativeSuperPanelHost.h"
#include "ui/NativeUiHostClient.h"
#include "ui/QuickLookWindow.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/QuickTranslateZhConvertHelper.h"
#include "ui/ScreenAnnotatorOverlay.h"
#include "ui/SelectionTranslateTrigger.h"

#include <atomic>
#include <string>

namespace tools3000::host {

void registerBuiltinCommandHandlers() {
    using tools3000::core::BuiltinCommand;
    auto& cmdBus = tools3000::core::BuiltinCommandBus::instance();
    cmdBus.registerHandler(BuiltinCommand::TakeScreenshot, []() {
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionTriggerScreenshotEvent{});
        });
    });
    cmdBus.registerHandler(BuiltinCommand::StartRecording, []() {
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionToggleRecordingEvent{});
        });
    });
    cmdBus.registerHandler(BuiltinCommand::ToggleSearch, []() {
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            tools3000::core::MessageBridge::instance().handleMessage(R"({"method":"search.toggle"})");
        });
    });
    cmdBus.registerHandler(BuiltinCommand::PasteAsPin, []() {
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            tools3000::core::MessageBridge::instance().handleMessage(R"({"method":"capture.pasteAsPin"})");
        });
    });
    cmdBus.registerHandler(BuiltinCommand::QuickTranslate, []() {
        POINT cursorPt{};
        GetCursorPos(&cursorPt);
        HWND fg = GetForegroundWindow();
        tools3000::core::MainThreadDispatcher::instance().post([cursorPt, fg]() {
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionTriggerQuickTranslateEvent{cursorPt, fg});
        });
    });
    cmdBus.registerHandler(BuiltinCommand::WindowKitNextZone, []() {
        tools3000::core::WindowKitController::instance().execAction("move_next_zone");
    });
    cmdBus.registerHandler(BuiltinCommand::WindowKitPrevZone, []() {
        tools3000::core::WindowKitController::instance().execAction("move_prev_zone");
    });
    cmdBus.registerHandler(BuiltinCommand::WindowKitRestoreZone, []() {
        tools3000::core::WindowKitController::instance().execAction("restore_from_zone");
    });
    cmdBus.registerHandler(BuiltinCommand::WindowKitMoveNextMonitor, []() {
        tools3000::core::WindowKitController::instance().execAction("move_next_monitor");
    });
    cmdBus.registerContextHandler(BuiltinCommand::WindowKitMinimizeToTray, [](const tools3000::core::CommandExecutionContext& ctx) {
        HWND target = nullptr;
        if (!ctx.preferForegroundWindow && ctx.targetWindow != nullptr) {
            HWND candidate = static_cast<HWND>(ctx.targetWindow);
            if (IsWindow(candidate)) {
                HWND root = GetAncestor(candidate, GA_ROOT);
                target = root ? root : candidate;
            }
        }
        if (!target) {
            target = GetForegroundWindow();
        }
        if (target && tools3000::core::isProtectedSystemShellWindow(target)) {
            return;
        }
        nlohmann::json arg = nlohmann::json::object();
        if (target && IsWindow(target)) {
            arg["hwnd"] = reinterpret_cast<int64_t>(target);
        }
        const auto res = tools3000::core::WindowKitController::instance().execAction("minimize_to_tray", arg);
        if (!res.value("success", false)) {
            const std::string err = res.value("error", std::string{});
            if (err == "tray_minimize_disabled" || err == "window kit is not running") {
                tools3000::core::BuiltinCommandBus::instance().emitFeedbackToast(
                    tools3000::core::trUtf8(
                        "请先在「窗口管理」中启用「托盘收纳」",
                        "Enable Minimize to Tray in Window Manager first"),
                    2200);
            }
        }
    });
    cmdBus.registerHandler(BuiltinCommand::WindowKitQuickSwitch, []() {
        tools3000::core::WindowKitController::instance().execAction("open_quick_switch");
    });
    cmdBus.registerHandler(BuiltinCommand::WindowKitOpenLayoutEditor, []() {
        tools3000::core::WindowKitController::instance().execAction("open_layout_editor");
    });
    cmdBus.registerParamHandler(BuiltinCommand::WindowKitApplyLayout, [](const std::string& layoutId) {
        if (layoutId.empty()) {
            tools3000::core::WindowKitController::instance().execAction("open_layout_editor");
        } else {
            tools3000::core::WindowKitController::instance().execAction(
                "apply_layout_by_id", {{"layoutId", layoutId}});
        }
    });
    cmdBus.registerParamHandler(BuiltinCommand::WindowKitLaunchWorkspace, [](const std::string& workspaceId) {
        if (workspaceId.empty()) {
            tools3000::core::WindowKitController::instance().execAction("launch_workspace", 0);
        } else {
            tools3000::core::WindowKitController::instance().execAction(
                "launch_workspace", {{"workspaceId", workspaceId}});
        }
    });
    cmdBus.registerHandler(BuiltinCommand::WindowKitStartWorkspaceCapture, []() {
        tools3000::core::WindowKitController::instance().startWorkspaceCapture();
    });
    cmdBus.registerHandler(BuiltinCommand::WindowKitRestoreAllTray, []() {
        tools3000::core::WindowKitController::instance().execAction("restore_all_tray");
    });
    cmdBus.registerHandler(BuiltinCommand::WindowKitRescueOffscreen, []() {
        tools3000::core::WindowKitController::instance().execAction("rescue_offscreen");
    });
    cmdBus.registerHandler(BuiltinCommand::TranslateInPlaceReplace, []() {
        POINT cursorPt{};
        GetCursorPos(&cursorPt);
        HWND fg = GetForegroundWindow();
        tools3000::ui::InPlaceTextReplacer::instance().triggerSilentTranslateReplace(cursorPt, fg);
    });
    cmdBus.registerHandler(BuiltinCommand::OpenSuperPanel, []() {
        POINT cursorPt{};
        GetCursorPos(&cursorPt);
        HWND fg = GetForegroundWindow();
        tools3000::ui::NativeSuperPanelHost::instance().toggleAtCursor(cursorPt, fg);
    });
    cmdBus.registerHandler(BuiltinCommand::CaptureRegionOcr, []() {
        tools3000::core::EventBus::instance().publish(tools3000::core::ActionTriggerOcrEvent{});
    });
    cmdBus.registerHandler(BuiltinCommand::CaptureRegionOcrSilentCopy, []() {
        auto& bridge = tools3000::core::MessageBridge::instance();
        if (bridge.hasHandler("capture.triggerOcr")) {
            (void)bridge.invokeHandler("capture.triggerOcr", nlohmann::json{{"presentation", "silent_copy"}});
        } else {
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionTriggerOcrEvent{});
        }
    });
    cmdBus.registerHandler(BuiltinCommand::CaptureRegionTranslate, []() {
        tools3000::core::EventBus::instance().publish(tools3000::core::ActionTriggerCaptureTranslateEvent{});
    });
    cmdBus.registerContextHandler(BuiltinCommand::ExecuteWorkflow, [](const tools3000::core::CommandExecutionContext& ctx) {
        if (ctx.param.empty()) return;
        POINT cursorPt{};
        GetCursorPos(&cursorPt);
        HWND targetHwnd = static_cast<HWND>(ctx.targetWindow);
        HWND fg = (targetHwnd && IsWindow(targetHwnd)) ? targetHwnd : GetForegroundWindow();
        auto snap = tools3000::ui::NativeSuperPanelHost::captureContextSnapshot(cursorPt, fg, false);
        (void)tools3000::core::ActionPipelineEngine::instance().dispatchWorkflow(ctx.param, snap);
    });
    cmdBus.registerHandler(BuiltinCommand::OpenTodo, []() {
        if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)) {
            return;
        }
        if (tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
            auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
            if (gpui.ensureConnected(4000)) {
                gpui.grantForegroundToHost();
                (void)gpui.sendCommand("todo", "show", nlohmann::json::object());
            }
        }
    });
    cmdBus.registerHandler(BuiltinCommand::ToggleScreenAnnotator, []() {
        tools3000::ui::ScreenAnnotatorOverlay::instance().toggle();
    });
}

void wireTrayCallbacks(HWND hwnd) {
    auto& state = HostRuntimeState::instance();
    auto& tray = tools3000::tray::TrayIcon::instance();
    tray.create(hwnd);

    tray.onOpenSettings([]() { showSettingsWindow(); });
    tray.onExit([hwnd]() { PostMessageW(hwnd, WM_CLOSE, 0, 0); });

    tray.onScreenshot([]() { tools3000::core::EventBus::instance().publish(tools3000::core::ActionTriggerScreenshotEvent{}); });
    tray.onRecording([]() { tools3000::core::EventBus::instance().publish(tools3000::core::ActionToggleRecordingEvent{}); });
    tray.onSearch([]() {
        showSearchWindowForActiveEngine("", true);
    });
    tray.onClipboard([]() {
        tools3000::ui::activeClipboardPopupHost().show(GetModuleHandleW(nullptr));
    });
    tray.onPauseGesture([]() { tools3000::core::EventBus::instance().publish(tools3000::core::ActionToggleGesturePauseEvent{}); });
    tray.onQuickFeature([](const std::string& feature) {
        auto& bus = tools3000::core::EventBus::instance();
        auto& cfg = tools3000::core::ConfigManager::instance();
        auto warnDisabled = [&bus](const wchar_t* zh, const wchar_t* en) {
            bus.publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstr(zh, en)});
        };
        if (feature == "screenshot") {
            if (bus.subscriberCount<tools3000::core::ActionTriggerScreenshotEvent>() == 0) {
                warnDisabled(L"请先在「功能模块」中开启截图与录屏", L"Enable Capture & Recording in Modules first");
                return;
            }
            bus.publish(tools3000::core::ActionTriggerScreenshotEvent{});
            return;
        }
        if (feature == "recording") {
            if (bus.subscriberCount<tools3000::core::ActionToggleRecordingEvent>() == 0) {
                warnDisabled(L"请先在「功能模块」中开启截图与录屏", L"Enable Capture & Recording in Modules first");
                return;
            }
            bus.publish(tools3000::core::ActionToggleRecordingEvent{});
            return;
        }
        if (feature == "ocr") {
            if (bus.subscriberCount<tools3000::core::ActionTriggerOcrEvent>() == 0) {
                warnDisabled(L"请先在「功能模块」中开启截图与录屏", L"Enable Capture & Recording in Modules first");
                return;
            }
            bus.publish(tools3000::core::ActionTriggerOcrEvent{});
            return;
        }
        if (feature == "pin_paste") {
            if (!tools3000::core::MessageBridge::instance().hasHandler("capture.pasteAsPin")) {
                warnDisabled(L"请先在「功能模块」中开启截图与录屏", L"Enable Capture & Recording in Modules first");
                return;
            }
            tools3000::core::MessageBridge::instance().handleMessage(R"({"method":"capture.pasteAsPin"})");
            return;
        }
        if (feature == "clipboard") {
            if (!cfg.get<bool>("/plugins/clipboard/enabled", true)) {
                warnDisabled(L"请先在「功能模块」中开启剪贴板历史", L"Enable Clipboard History in Modules first");
                return;
            }
            tools3000::ui::activeClipboardPopupHost().show(GetModuleHandleW(nullptr));
            return;
        }
        if (feature == "search") {
            if (!cfg.get<bool>("/plugins/search/enabled", true)) {
                warnDisabled(L"请先在「功能模块」中开启全局秒搜", L"Enable Quick Search in Modules first");
                return;
            }
            showSearchWindowForActiveEngine("", true);
            return;
        }
        if (feature == "translate") {
            POINT cursorPt{};
            GetCursorPos(&cursorPt);
            bus.publish(tools3000::core::ActionTriggerQuickTranslateEvent{cursorPt, nullptr});
            return;
        }
        if (feature == "pause_gesture") {
            bus.publish(tools3000::core::ActionToggleGesturePauseEvent{});
            return;
        }
    });
    tray.onRestartElevated([hwnd, &state]() {
        tools3000::core::ConfigManager::instance().set<bool>("/general/runAsAdmin", true);
        if (state.restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) return;
        if (launchElevatedSuccessor(true)) {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        } else {
            state.restartLaunchStarted.store(false, std::memory_order_release);
        }
    });
}

void setupSearchSubsystem(bool searchEnabledAtLaunch) {
    auto& state = HostRuntimeState::instance();
    state.searchFeatureEnabled.store(searchEnabledAtLaunch, std::memory_order_release);
    auto& hkMgrSearch = tools3000::core::HotkeyManager::instance();
    hkMgrSearch.setHotkeysFeatureEnabled({"Toggle Search", "Search In Current Folder", "Takeover Win+S Search"}, searchEnabledAtLaunch);
    tools3000::ui::ExplorerTypeToSearchBridge::instance().install(searchEnabledAtLaunch);

    const tools3000::core::HotkeyDef searchFallback{tools3000::core::ModKey::Alt, VK_SPACE};
    const auto searchText = tools3000::core::ConfigManager::instance().get<std::string>("/hotkeys/Toggle Search", searchFallback.toString());
    const auto searchHotkey = searchText.empty() ? tools3000::core::HotkeyDef{}
        : tools3000::core::HotkeyDef::fromString(searchText).value_or(searchFallback);
    const auto folderSearchText = tools3000::core::ConfigManager::instance().get<std::string>("/hotkeys/Search In Current Folder", "");
    const auto folderSearchHotkey = folderSearchText.empty() ? tools3000::core::HotkeyDef{}
        : tools3000::core::HotkeyDef::fromString(folderSearchText).value_or(tools3000::core::HotkeyDef{});
    const tools3000::core::HotkeyDef winSDef{tools3000::core::ModKey::Win, 'S'};
    const auto takeoverWinSHotkey = (tools3000::core::ConfigManager::instance().get<bool>("/search/takeoverWinS", false) && !(searchHotkey == winSDef))
        ? winSDef : tools3000::core::HotkeyDef{};

    auto openSearchWithScope = [&state](bool forceCurrentFolderScope) {
        if (!state.searchFeatureEnabled.load(std::memory_order_acquire)) {
            return;
        }
        HWND prevFg = GetForegroundWindow();
        auto& cfg = tools3000::core::ConfigManager::instance();
        if (cfg.get<bool>("/search/autoBypassFullscreen", true)) {
            if (prevFg && tools3000::core::WinUtils::shouldBypassOverlaysForWindow(prevFg)) {
                LOG_INFO("前台处于全屏独占应用，自动免打扰跳过搜索窗口呼出: hwnd=0x{:X}", reinterpret_cast<uintptr_t>(prevFg));
                return;
            }
        }
        if (!tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
            return;
        }
        const bool autoScopeEnabled = cfg.get<bool>("/search/autoScopeActiveFolder", false);
        auto& qlInst = tools3000::ui::QuickLookWindow::instance();
        const HWND liveGpuiSearchHwnd = findGpuiSearchWindow();
        const bool gpuiSearchVisibleNow =
            liveGpuiSearchHwnd != nullptr && IsWindow(liveGpuiSearchHwnd) && IsWindowVisible(liveGpuiSearchHwnd);
        const bool isGpuiSearchSelf =
            qlInst.isGpuiSearchForeground() ||
            (gpuiSearchVisibleNow && prevFg != nullptr &&
             (prevFg == liveGpuiSearchHwnd || IsChild(liveGpuiSearchHwnd, prevFg)));

        static std::atomic<uint64_t> s_lastGpuiToggleDispatchMs{0};
        static std::atomic<uint64_t> s_searchScopeEpoch{0};
        const uint64_t nowMs = GetTickCount64();
        const uint64_t prevDispatchMs = s_lastGpuiToggleDispatchMs.load(std::memory_order_acquire);
        const bool rapidToggleWhileOpening =
            !forceCurrentFolderScope && prevDispatchMs != 0 &&
            nowMs >= prevDispatchMs && (nowMs - prevDispatchMs) <= 850;
        auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
        if (!forceCurrentFolderScope && (isGpuiSearchSelf || rapidToggleWhileOpening)) {
            s_lastGpuiToggleDispatchMs.store(0, std::memory_order_release);
            s_searchScopeEpoch.fetch_add(1, std::memory_order_acq_rel);
            if (gpui.ensureConnected(4000)) {
                gpui.sendCommand("search", "toggle", {{"initialQuery", ""}});
            }
            return;
        }
        const bool wantScope = (forceCurrentFolderScope || autoScopeEnabled) && !isGpuiSearchSelf;
        std::string detectedFolder = wantScope ? tools3000::core::detectActiveFolderForSearch(prevFg, forceCurrentFolderScope) : std::string{};
        if (gpui.ensureConnected(4000)) {
            const uint64_t scopeEpoch = s_searchScopeEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
            gpui.grantForegroundToHost();
            s_lastGpuiToggleDispatchMs.store(nowMs, std::memory_order_release);
            gpui.sendCommand("search", forceCurrentFolderScope ? "show" : "toggle", {{"initialQuery", ""}, {"folderScope", detectedFolder}, {"syncFolderScope", true}});
            if (wantScope && detectedFolder.empty()) {
                tools3000::core::resolveActiveFolderAsyncFallback(prevFg, [scopeEpoch](std::string lateFolder) {
                    if (lateFolder.empty() || s_searchScopeEpoch.load(std::memory_order_acquire) != scopeEpoch) return;
                    if (HWND sh = findGpuiSearchWindow(); sh && IsWindowVisible(sh))
                        (void)tools3000::ui::NativeUiHostClient::gpuiInstance().sendEvent("search", "tools3000:setFolderScope", {{"folderScope", lateFolder}});
                });
            }
            // 严格对齐 DEMAND_START 契约：仅在用户显式呼出搜索窗口时标记 windowShown 并异步唤醒索引服务
            tools3000::core::MessageBridge::instance().handleMessageAsync(
                R"({"id":0,"method":"search.windowShown","params":{}})", [](std::string) {});
            tools3000::core::MessageBridge::instance().handleMessageAsync(
                R"({"id":0,"method":"search.warmup","params":{}})", [](std::string) {});
        }
    };
    auto toggleSearchSafe = [openSearchWithScope]() { openSearchWithScope(false); };
    hkMgrSearch.registerHotkey("Toggle Search", searchHotkey, toggleSearchSafe);
    hkMgrSearch.registerHotkey("Search In Current Folder", folderSearchHotkey, [openSearchWithScope]() { openSearchWithScope(true); });
    hkMgrSearch.registerHotkey("Takeover Win+S Search", takeoverWinSHotkey, toggleSearchSafe, true);

    auto pushGpuiMemoryPolicyNow = []() {
        auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
        if (!gpui.isConnected()) return;
        auto& cfg = tools3000::core::ConfigManager::instance();
        const std::string policy = cfg.get<std::string>(
            "/general/gpuiMemoryPolicy",
            tools3000::core::currentDefaultGpuiMemoryPolicyId());
        const bool keepSearch = cfg.get<bool>("/search/keepWindowResident", false);
        const bool isHdd = tools3000::core::currentAppDataDriveRotational() ||
                           tools3000::core::currentHostHardwareSnapshot().systemDriveRotational;
        (void)gpui.sendCommand("*", "setMemoryPolicy", {
            {"policy", policy},
            {"keepSearchResident", keepSearch},
            {"isHdd", isHdd},
        });
    };
    tools3000::ui::NativeUiHostClient::gpuiInstance().registerReadyListener(
        "gpui_memory_policy_sync",
        [pushGpuiMemoryPolicyNow](const nlohmann::json&) {
            pushGpuiMemoryPolicyNow();
        });

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ConfigChangedEvent>(
        [pushGpuiMemoryPolicyNow](const tools3000::core::ConfigChangedEvent& e) {
            if (e.key == "/search/keepWindowResident") {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([pushGpuiMemoryPolicyNow]() {
                    pushGpuiMemoryPolicyNow();
                });
            } else if (e.key == "/general/gpuiMemoryPolicy") {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([pushGpuiMemoryPolicyNow]() {
                    pushGpuiMemoryPolicyNow();
                });
            } else if (e.key == "/perf/trimMemoryRequested") {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
                    if (gpui.isConnected()) {
                        (void)gpui.sendCommand("*", "trimMemory", nlohmann::json::object());
                    }
                });
            } else if (e.key == "/hotkeys/globalExcludedApps") {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    syncForegroundFullscreenState(true);
                    tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
                        {"source", "globalExcludedApps"},
                        {"globalExcludedApps", tools3000::core::HotkeyManager::instance().getGlobalExcludedApps()}
                    });
                });
            } else if (e.key == "/hotkeys/fullscreenExempt" ||
                       e.key == "/general/fullscreenMode" ||
                       e.key == "/gesture/autoBypassFullscreen" ||
                       e.key == "/capture" ||
                       e.key == "/capture/autoBypassFullscreen") {
                const bool reloadUserExempt = (e.key == "/hotkeys/fullscreenExempt");
                tools3000::core::MainThreadDispatcher::instance().postDeferred([reloadUserExempt]() {
                    if (reloadUserExempt) {
                        tools3000::core::HotkeyManager::instance().syncUserFullscreenExemptFromConfig();
                    }
                    syncForegroundFullscreenState(true);
                });
            } else if (e.key == "/hotkeys/forceHookHotkeys") {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    tools3000::core::HotkeyManager::instance().syncForceHookHotkeysFromConfig();
                });
            } else if (e.key == "*") {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    auto& hkMgr = tools3000::core::HotkeyManager::instance();
                    const auto prevExcluded = hkMgr.getGlobalExcludedApps();
                    hkMgr.syncGlobalExcludedAppsFromConfig();
                    hkMgr.syncUserFullscreenExemptFromConfig();
                    hkMgr.syncForceHookHotkeysFromConfig();
                    const auto nextExcluded = hkMgr.getGlobalExcludedApps();
                    syncForegroundFullscreenState(true);
                    if (nextExcluded != prevExcluded) {
                        tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
                            {"source", "configReload"},
                            {"globalExcludedApps", nextExcluded}
                        });
                    }
                });
            }
        });

    tools3000::core::EventBus::instance().subscribe<tools3000::core::SearchStateChangedEvent>(
        [&state](const tools3000::core::SearchStateChangedEvent& e) {
            state.searchFeatureEnabled.store(e.enabled, std::memory_order_release);
            tools3000::core::HotkeyManager::instance().setHotkeysFeatureEnabled(
                {"Toggle Search", "Search In Current Folder", "Takeover Win+S Search"}, e.enabled);
            if (!e.enabled) {
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
                    if (gpui.isConnected()) {
                        (void)gpui.sendCommand("search", "hide", nlohmann::json::object());
                    }
                });
            }
        });

    HostIpcQuickLookSearchRoutes::registerSearchRoutes(toggleSearchSafe);
}

void setupQuickLookSubsystem() {
    auto& state = HostRuntimeState::instance();
    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool quickLookEnabled = cfg.has("/plugins/quick_look/enabled")
        ? cfg.get<bool>("/plugins/quick_look/enabled", false)
        : cfg.get<bool>("/quicklook/enabled", false);
    state.quickLookEnabled.store(quickLookEnabled, std::memory_order_release);
    tools3000::core::QuickLookSelectionRegistry::instance().reloadFromConfig();
    auto& qlCompatPipe = tools3000::core::QuickLookCompatPipeServer::instance();
    qlCompatPipe.setMessageCallback([&state](const tools3000::core::QuickLookPipeMessage& msg) {
        if (!state.quickLookEnabled.load(std::memory_order_acquire)) {
            return;
        }
        tools3000::core::MainThreadDispatcher::instance().post([msg, &state]() {
            if (!state.quickLookEnabled.load(std::memory_order_acquire)) {
                return;
            }
            auto& ql = tools3000::ui::QuickLookWindow::instance();
            switch (msg.command) {
                case tools3000::core::QuickLookPipeCommand::Toggle: {
                    if (ql.isVisible()) {
                        const std::wstring cur = ql.currentFilePath();
                        if (msg.path.empty() || (!cur.empty() && _wcsicmp(cur.c_str(), msg.path.c_str()) == 0)) {
                            ql.hide();
                            return;
                        }
                    }
                    if (!msg.path.empty()) {
                        ql.show(msg.path);
                    }
                    break;
                }
                case tools3000::core::QuickLookPipeCommand::Switch:
                    if (ql.isVisible() && !msg.path.empty()) {
                        ql.previewFile(msg.path);
                    }
                    break;
                case tools3000::core::QuickLookPipeCommand::Invoke:
                    if (!msg.path.empty()) {
                        ql.show(msg.path);
                    }
                    break;
                case tools3000::core::QuickLookPipeCommand::RunAndClose:
                    if (!msg.path.empty()) {
                        tools3000::core::WinUtils::openFile(msg.path);
                    }
                    ql.hide();
                    break;
                case tools3000::core::QuickLookPipeCommand::Close:
                case tools3000::core::QuickLookPipeCommand::Forget:
                case tools3000::core::QuickLookPipeCommand::Quit:
                    ql.hide();
                    break;
                default:
                    break;
            }
        });
    });
    if (quickLookEnabled) {
        (void)qlCompatPipe.start(false);
    }
    tools3000::core::EventBus::instance().subscribe<tools3000::core::QuickLookStateChangedEvent>(
        [&state](const tools3000::core::QuickLookStateChangedEvent& e) {
            state.quickLookEnabled.store(e.enabled, std::memory_order_release);
            if (e.enabled) {
                (void)tools3000::core::QuickLookCompatPipeServer::instance().start(false);
            } else {
                tools3000::core::QuickLookCompatPipeServer::instance().stop();
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    tools3000::ui::QuickLookWindow::instance().destroy();
                });
            }
        });
}

void setupTranslateAndPanelHotkeys(
    bool captureEnabledAtLaunch,
    bool gestureEnabledAtLaunch,
    tools3000::core::SubscriptionId& outOpenTranslatorSubId,
    tools3000::core::SubscriptionId& outTranslateSettingsSubId) {
    {
        auto& hm = tools3000::core::HotkeyManager::instance();
        hm.setHotkeysFeatureEnabled({
            "Screenshot",
            "Repeat Last Capture",
            "Record",
            "Quick Fullscreen Record",
            "Record Pause",
            "Record Snapshot",
            "OCR",
            "Pin Toggle",
            "Pin Paste",
            "Pin Hide All",
            "Pin Arrange",
            "Mute System Audio",
            "Mute Microphone",
            "Translate Selection",
        }, captureEnabledAtLaunch);
        hm.setHotkeyFeatureEnabled("Pause Gestures", gestureEnabledAtLaunch);
    }
    const tools3000::core::HotkeyDef translateFallback{tools3000::core::ModKey::Alt, 'X'};
    const auto translateText = tools3000::core::ConfigManager::instance().get<std::string>(
        "/hotkeys/Translate Selection", translateFallback.toString());
    const auto translateHotkey = translateText.empty() ? tools3000::core::HotkeyDef{}
        : tools3000::core::HotkeyDef::fromString(translateText).value_or(translateFallback);
    tools3000::core::HotkeyManager::instance().registerHotkey("Translate Selection", translateHotkey, []() {
        HWND fg = GetForegroundWindow();
        if (fg && (tools3000::core::WinUtils::shouldSuspendHotkeysForWindow(fg) ||
                   tools3000::core::WinUtils::isWindowGloballyExcluded(fg))) {
            return;
        }
        POINT cursorPt{};
        GetCursorPos(&cursorPt);
        const std::string configuredKey = tools3000::core::ConfigManager::instance().get<std::string>(
            "/hotkeys/Translate Selection", "Alt+X");
        tools3000::ui::QuickTranslatePopupWindow::instance().triggerQuickTranslate(
            cursorPt, fg, configuredKey.empty() ? "Alt+X" : configuredKey);
    });

    const tools3000::core::HotkeyDef replaceTranslateFallback{
        tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'X'};
    const auto replaceTranslateText = tools3000::core::ConfigManager::instance().get<std::string>(
        "/hotkeys/Translate In-Place", replaceTranslateFallback.toString());
    const auto replaceTranslateHotkey = replaceTranslateText.empty() ? tools3000::core::HotkeyDef{}
        : tools3000::core::HotkeyDef::fromString(replaceTranslateText).value_or(replaceTranslateFallback);
    tools3000::core::HotkeyManager::instance().registerHotkey("Translate In-Place", replaceTranslateHotkey, []() {
        HWND fg = GetForegroundWindow();
        if (fg && (tools3000::core::WinUtils::shouldSuspendHotkeysForWindow(fg) ||
                   tools3000::core::WinUtils::isWindowGloballyExcluded(fg))) {
            return;
        }
        POINT cursorPt{};
        GetCursorPos(&cursorPt);
        tools3000::ui::InPlaceTextReplacer::instance().triggerSilentTranslateReplace(cursorPt, fg);
    });
    tools3000::ui::QuickTranslateZhConvertHelper::registerHostIntegrations();

    const tools3000::core::HotkeyDef openTranslatorFallback{
        tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'T'};
    const auto openTranslatorText = tools3000::core::ConfigManager::instance().get<std::string>(
        "/hotkeys/Open Translator", openTranslatorFallback.toString());
    const auto openTranslatorHotkey = openTranslatorText.empty() ? tools3000::core::HotkeyDef{}
        : tools3000::core::HotkeyDef::fromString(openTranslatorText).value_or(openTranslatorFallback);
    tools3000::core::HotkeyManager::instance().registerHotkey("Open Translator", openTranslatorHotkey, []() {
        HWND fg = GetForegroundWindow();
        if (fg && (tools3000::core::WinUtils::shouldSuspendHotkeysForWindow(fg) ||
                   tools3000::core::WinUtils::isWindowGloballyExcluded(fg))) {
            return;
        }
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            showTranslatorWindow("", false);
        });
    });

    tools3000::ui::QuickTranslatePopupWindow::instance().setOpenTranslatorWindowCallback(
        [](const std::string& sourceTextUtf8, const std::string& /*sourceLang*/, const std::string& /*targetLang*/) {
            tools3000::core::MainThreadDispatcher::instance().post([text = sourceTextUtf8]() {
                showTranslatorWindow(text, !text.empty());
            });
        });

    outOpenTranslatorSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionOpenTranslatorEvent>(
        [](const tools3000::core::ActionOpenTranslatorEvent& ev) {
            tools3000::core::MainThreadDispatcher::instance().post([text = ev.text, autoTr = ev.autoTranslate]() {
                showTranslatorWindow(text, autoTr);
            });
        });

    {
        auto& selTrigger = tools3000::ui::SelectionTranslateTrigger::instance();
        selTrigger.setOnSelectionIconClicked([](POINT anchorPt, HWND sourceHwnd) {
            const std::string configuredKey = tools3000::core::ConfigManager::instance().get<std::string>(
                "/hotkeys/Translate Selection", "Alt+X");
            tools3000::ui::QuickTranslatePopupWindow::instance().triggerQuickTranslate(
                anchorPt, sourceHwnd, configuredKey.empty() ? "Alt+X" : configuredKey);
        });
        selTrigger.setOnTripleSpaceTriggered([](POINT anchorPt, HWND sourceHwnd) {
            tools3000::ui::InPlaceTextReplacer::instance().triggerTripleSpaceLineTranslate(anchorPt, sourceHwnd);
        });
        const auto trInit = tools3000::core::translate::TranslationService::instance().loadSettings();
        selTrigger.configure(
            trInit.selectionIconEnabled,
            trInit.selectionIconBlacklist,
            trInit.tripleSpaceTranslateEnabled);
    }

    outTranslateSettingsSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::TranslateSettingsChangedEvent>(
        [](const tools3000::core::TranslateSettingsChangedEvent& ev) {
            tools3000::ui::SelectionTranslateTrigger::instance().configure(
                ev.selectionIconEnabled,
                ev.selectionIconBlacklist,
                ev.tripleSpaceTranslateEnabled);
        });

    const tools3000::core::HotkeyDef superPanelFallback{
        tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, VK_SPACE};
    const auto superPanelText = tools3000::core::ConfigManager::instance().get<std::string>(
        "/hotkeys/Super Panel", superPanelFallback.toString());
    const auto superPanelHotkey = superPanelText.empty() ? tools3000::core::HotkeyDef{}
        : tools3000::core::HotkeyDef::fromString(superPanelText).value_or(superPanelFallback);
    tools3000::core::HotkeyManager::instance().registerHotkey("Super Panel", superPanelHotkey, []() {
        HWND fg = GetForegroundWindow();
        if (fg && (tools3000::core::WinUtils::shouldSuspendHotkeysForWindow(fg) ||
                   tools3000::core::WinUtils::isWindowGloballyExcluded(fg))) {
            return;
        }
        POINT cursorPt{};
        GetCursorPos(&cursorPt);
        tools3000::ui::NativeSuperPanelHost::instance().toggleAtCursor(cursorPt, fg);
    });

    const tools3000::core::HotkeyDef openTodoFallback{
        tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'D'};
    const auto openTodoText = tools3000::core::ConfigManager::instance().get<std::string>(
        "/hotkeys/Open To Do", openTodoFallback.toString());
    const auto openTodoHotkey = openTodoText.empty() ? tools3000::core::HotkeyDef{}
        : tools3000::core::HotkeyDef::fromString(openTodoText).value_or(openTodoFallback);
    tools3000::core::HotkeyManager::instance().registerHotkey("Open To Do", openTodoHotkey, []() {
        if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)) {
            return;
        }
        tools3000::core::BuiltinCommandBus::instance().execute(tools3000::core::BuiltinCommand::OpenTodo);
    });

    const auto quickAddTodoText = tools3000::core::ConfigManager::instance().get<std::string>(
        "/hotkeys/Quick Add Todo", "");
    const auto quickAddTodoHotkey = quickAddTodoText.empty()
        ? tools3000::core::HotkeyDef{}
        : tools3000::core::HotkeyDef::fromString(quickAddTodoText).value_or(tools3000::core::HotkeyDef{});
    tools3000::core::HotkeyManager::instance().registerHotkey("Quick Add Todo", quickAddTodoHotkey, []() {
        if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)) {
            return;
        }
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            if (tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
                auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
                if (gpui.ensureConnected(4000)) {
                    gpui.grantForegroundToHost();
                    (void)gpui.sendCommand("todo", "show", nlohmann::json{
                        {"view", "my_day"},
                        {"focusQuickAdd", true}
                    });
                    return;
                }
            }
            tools3000::core::BuiltinCommandBus::instance().execute(tools3000::core::BuiltinCommand::OpenTodo);
        });
    });

    syncWorkflowHotkeys();
}

}  // namespace tools3000::host
