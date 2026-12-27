// ─────────────────────────────────────────────────────────────────────────────
// HostForegroundAndShortcuts.cpp — 前台全屏仲裁、工作流热键与核心宿主窗口调度
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostForegroundAndShortcuts.h"

#include "core/commands/ActionPipelineEngine.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/logger/Logger.h"
#include "core/lua/LuaEngine.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/stats/StatsManager.h"
#include "core/utils/ActiveFolderDetector.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"
#include "host/HostCliAndSingleInstance.h"
#include "host/HostRuntimeState.h"
#include "host/ManagedChildRegistry.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "keyboard_remapper/MouseRemapper.h"
#include "text_expander/TextExpanderManager.h"
#include "tray/TrayIcon.h"
#include "ui/NativeSuperPanelHost.h"
#include "ui/NativeUiHostClient.h"
#include "ui/QuickLookWindow.h"
#include "ui/QuickTranslateZhConvertHelper.h"
#include "ui/SpotlightOverlay.h"

#include <atomic>
#include <thread>
#include <unordered_map>
#include <unordered_set>

namespace tools3000::host {

HWND findGpuiSearchWindow() {
    const HWND cached = tools3000::ui::QuickLookWindow::instance().gpuiSearchHwnd();
    if (cached && IsWindow(cached)) {
        return cached;
    }
    return findGpuiWindowByTitle(L"Tools3000 搜索");
}

void syncForegroundFullscreenState(bool forceRefresh) {
    static HWND s_lastValidFg = nullptr;
    HWND fg = GetForegroundWindow();
    if (!fg && s_lastValidFg && IsWindow(s_lastValidFg) &&
        IsWindowVisible(s_lastValidFg) && !IsIconic(s_lastValidFg)) {
        fg = s_lastValidFg;
    } else if (fg) {
        s_lastValidFg = fg;
    } else {
        s_lastValidFg = nullptr;
    }

    // 零分配指纹短路守卫：周期兜底定时器触发时若前台窗口句柄、尺寸、样式与配置版本号均未变更，
    // 跳过 ConfigManager 锁、JSON 查表与外壳进程路径查询，彻底消除闲置态高频唤醒与软缺页。
    struct ForegroundFingerprint {
        HWND hwnd = nullptr;
        RECT rect{};
        LONG_PTR style = 0;
        LONG_PTR exStyle = 0;
        bool iconic = false;
        bool zoomed = false;
        bool remoteActive = false;
        uint64_t configVersion = 0;
        bool valid = false;
    };
    // 远控前景一致性对账自愈：若原远控窗已失焦/隐藏/销毁则即时解除热键静音，杜绝单次 WinEvent 漏报引发永久挂起
    tools3000::core::RemoteMasterEngine::instance().reconcileForegroundState();
    const bool remoteActiveNow =
        tools3000::core::RemoteMasterEngine::instance().isRemoteForeground() ||
        tools3000::core::InputArbitrator::instance().hasContextBit(
            tools3000::core::InputContextBits::kRemoteSuspended);
    static ForegroundFingerprint s_lastFingerprint{};
    ForegroundFingerprint cur{};
    cur.hwnd = fg;
    cur.remoteActive = remoteActiveNow;
    cur.configVersion = tools3000::core::ConfigManager::instance().version();
    cur.valid = true;
    if (fg) {
        GetWindowRect(fg, &cur.rect);
        cur.style = GetWindowLongPtrW(fg, GWL_STYLE);
        cur.exStyle = GetWindowLongPtrW(fg, GWL_EXSTYLE);
        cur.iconic = IsIconic(fg) != FALSE;
        cur.zoomed = IsZoomed(fg) != FALSE;
    }
    const bool hwndChanged = (!s_lastFingerprint.valid || cur.hwnd != s_lastFingerprint.hwnd);
    if (!forceRefresh && s_lastFingerprint.valid &&
        cur.hwnd == s_lastFingerprint.hwnd &&
        cur.style == s_lastFingerprint.style &&
        cur.exStyle == s_lastFingerprint.exStyle &&
        cur.iconic == s_lastFingerprint.iconic &&
        cur.zoomed == s_lastFingerprint.zoomed &&
        cur.remoteActive == s_lastFingerprint.remoteActive &&
        cur.configVersion == s_lastFingerprint.configVersion &&
        EqualRect(&cur.rect, &s_lastFingerprint.rect)) {
        return;
    }
    s_lastFingerprint = cur;
    if (hwndChanged) {
        tools3000::text_expander::TextExpanderManager::instance().notifyForegroundChanged();
        if (fg) tools3000::core::prewarmActiveFolderForWindow(fg);
    }

    auto& hotkeyMgr = tools3000::core::HotkeyManager::instance();
    const bool captureBypassFullscreen = tools3000::core::ConfigManager::instance().get<bool>("/capture/autoBypassFullscreen", true);
    static bool s_captureExemptSynced = false, s_lastCaptureBypass = true;
    if (forceRefresh || !s_captureExemptSynced || s_lastCaptureBypass != captureBypassFullscreen) {
        s_captureExemptSynced = true;
        s_lastCaptureBypass = captureBypassFullscreen;
        const auto& names = tools3000::core::HotkeyManager::captureFamilyHotkeyNames();
        hotkeyMgr.setFullscreenExemptHotkeys(captureBypassFullscreen
            ? std::unordered_set<std::string>{}
            : std::unordered_set<std::string>(names.begin(), names.end()));
    }
    const std::string fgProcName = fg ? tools3000::core::WinUtils::getProcessNameFromWindow(fg) : std::string{};
    const auto globalExcluded = hotkeyMgr.getGlobalExcludedApps();
    const bool fgExcludedGlobally = fg && !fgProcName.empty() &&
        tools3000::core::HotkeyManager::isProcessExcluded(fgProcName, globalExcluded, {});
    const bool gestureBypassEnabled = tools3000::core::ConfigManager::instance().get<bool>("/gesture/autoBypassFullscreen", true);
    const auto policyMode = tools3000::core::WinUtils::getFullscreenPolicyMode();
    auto desiredFullscreenScope = tools3000::core::FullscreenSuspendScope::None;
    if (fg && tools3000::core::WinUtils::shouldSuspendHotkeysForWindow(fg, policyMode)) {
        desiredFullscreenScope = (policyMode == tools3000::core::FullscreenPolicyMode::StrictAll)
            ? tools3000::core::FullscreenSuspendScope::StrictAll
            : (tools3000::core::WinUtils::isWindowFullscreen(fg)
                   ? tools3000::core::FullscreenSuspendScope::SmartFullscreen
                   : tools3000::core::FullscreenSuspendScope::BareSingleKeysOnly);
    }
    const bool suspendHotkeysByFullscreen = (desiredFullscreenScope != tools3000::core::FullscreenSuspendScope::None);
    const bool suspendWindowKit =
        fg && (fgExcludedGlobally || tools3000::core::WinUtils::shouldSuspendWindowKitForWindow(fg));
    const bool suspendGestures =
        fg && (fgExcludedGlobally ||
               (gestureBypassEnabled && tools3000::core::WinUtils::shouldSuspendGesturesForWindow(fg)));

    tools3000::keyboard_remapper::KeyboardRemapper::instance().updateForegroundProcess(fgProcName);
    tools3000::keyboard_remapper::MouseRemapper::instance().updateForegroundProcess(fgProcName);
    const bool prevGloballyExcluded =
        HostRuntimeState::instance().setForegroundGloballyExcluded(fgExcludedGlobally);
    const auto prevFullscreenScope = hotkeyMgr.fullscreenSuspendScope();
    const bool wasFullscreenSuspended = (prevFullscreenScope != tools3000::core::FullscreenSuspendScope::None);
    // 严格顺序保证 HotkeyManager 的 suspendedByFullscreen 与 suspendedByApp 双向无死锁、切出必恢复：
    // - 退出全屏挂起时先解除全屏挂起再刷新前台进程（确保 app 排除切出后立即可重挂 OS 热键）；
    // - 同时进入全屏与全局排除进程时先置全屏挂起再置 app 排除（确保两者标记同态）。
    if (!suspendHotkeysByFullscreen) {
        if (wasFullscreenSuspended) {
            hotkeyMgr.setFullscreenSuspendScope(tools3000::core::FullscreenSuspendScope::None);
        }
        hotkeyMgr.updateForegroundProcess(fgProcName);
    } else if (fgExcludedGlobally) {
        if (prevFullscreenScope != desiredFullscreenScope) {
            hotkeyMgr.setFullscreenSuspendScope(desiredFullscreenScope);
        }
        hotkeyMgr.updateForegroundProcess(fgProcName);
    } else {
        hotkeyMgr.updateForegroundProcess(fgProcName);
        if (prevFullscreenScope != desiredFullscreenScope) {
            hotkeyMgr.setFullscreenSuspendScope(desiredFullscreenScope);
        }
    }
    tools3000::keyboard_remapper::KeyboardRemapper::instance().setFullscreenSuspended(suspendHotkeysByFullscreen);
    if ((suspendHotkeysByFullscreen && !wasFullscreenSuspended) ||
        (fgExcludedGlobally && !prevGloballyExcluded)) {
        tools3000::keyboard_remapper::KeyboardRemapper::instance().resetRuntimeState();
        tools3000::keyboard_remapper::MouseRemapper::instance().resetRuntimeState();
    }

    const bool remoteActive =
        tools3000::core::RemoteMasterEngine::instance().isRemoteForeground() ||
        tools3000::core::InputArbitrator::instance().hasContextBit(
            tools3000::core::InputContextBits::kRemoteSuspended);
    // 窗口管理在明确识别的游戏全屏（或 StrictAll）、全域免打扰黑名单命中及远程桌面时静音，
    // 不因未知无边框全屏办公窗或手势全屏绕过误静默 Alt+Tab
    tools3000::core::WindowKitController::instance().syncMutedFlags(suspendWindowKit, remoteActive);

    auto& arb = tools3000::core::InputArbitrator::instance();
    if (arb.hasContextBit(tools3000::core::InputContextBits::kFullscreenGestures) != suspendGestures) {
        arb.setContextBit(tools3000::core::InputContextBits::kFullscreenGestures, suspendGestures);
        if (suspendGestures) {
            tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
        }
    }

    tools3000::ui::SpotlightOverlay::instance().refreshFullscreenBypassState(fg);
}

void CALLBACK FullscreenGuardWinEventProc(
    HWINEVENTHOOK /*hWinEventHook*/,
    DWORD event,
    HWND /*hwnd*/,
    LONG idObject,
    LONG /*idChild*/,
    DWORD /*dwEventThread*/,
    DWORD /*dwmsEventTime*/) {
    tools3000::core::invokeVoidWinCallbackNoThrow("FullscreenGuardWinEventProc", [&]() {
        if (idObject != OBJID_WINDOW) {
            return;
        }
        if (event != EVENT_SYSTEM_FOREGROUND &&
            event != EVENT_SYSTEM_MOVESIZEEND &&
            event != EVENT_SYSTEM_MINIMIZESTART &&
            event != EVENT_SYSTEM_MINIMIZEEND) {
            return;
        }
        if (tools3000::core::InputArbitrator::instance().hasContextBit(
                tools3000::core::InputContextBits::kAnyCaptureOverlayMask)) {
            return;
        }
        syncForegroundFullscreenState(true);
    });
}

void startFullscreenGuard(HWND hwnd) {
    auto& state = HostRuntimeState::instance();
    state.fullscreenWinEventHook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        nullptr,
        FullscreenGuardWinEventProc,
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    state.fullscreenMoveSizeHook = SetWinEventHook(
        EVENT_SYSTEM_MOVESIZEEND,
        EVENT_SYSTEM_MINIMIZEEND,
        nullptr,
        FullscreenGuardWinEventProc,
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    SetTimer(hwnd, kTimerFullscreenGuard, 2000, nullptr);
    syncForegroundFullscreenState(true);
}

void stopFullscreenGuard() {
    auto& state = HostRuntimeState::instance();
    if (state.fullscreenWinEventHook) {
        UnhookWinEvent(state.fullscreenWinEventHook);
        state.fullscreenWinEventHook = nullptr;
    }
    if (state.fullscreenMoveSizeHook) {
        UnhookWinEvent(state.fullscreenMoveSizeHook);
        state.fullscreenMoveSizeHook = nullptr;
    }
}

void syncWorkflowHotkeys() {
    auto& hm = tools3000::core::HotkeyManager::instance();
    const auto workflows = tools3000::core::ActionPipelineEngine::instance().listAllWorkflows();

    std::unordered_map<std::string, std::pair<std::string, tools3000::core::HotkeyDef>> desired;
    for (const auto& wf : workflows) {
        if (isTranslateInPlacePresetId(wf.id) || wf.id == tools3000::ui::QuickTranslateZhConvertHelper::kPresetId) continue;
        if (!wf.enabled || wf.hotkey.empty()) {
            continue;
        }
        const auto parsed = tools3000::core::HotkeyDef::fromString(wf.hotkey);
        if (!parsed || parsed->isEmpty()) {
            continue;
        }
        if (tools3000::core::HotkeyManager::classifySafety(*parsed) ==
            tools3000::core::HotkeySafetyLevel::HardBlocked) {
            continue;
        }
        desired.emplace(std::string(kWorkflowHotkeyPrefix) + wf.id, std::make_pair(wf.id, *parsed));
    }

    // Remove stale workflow hotkeys (disabled, cleared, or deleted workflows) with zero residue.
    for (const auto& entry : hm.getAllHotkeys()) {
        if (entry.name.rfind(kWorkflowHotkeyPrefix, 0) == 0 && desired.find(entry.name) == desired.end()) {
            hm.unregisterHotkey(entry.name);
        }
    }

    // Register or rebind active workflow hotkeys.
    for (const auto& [hkName, wfSpec] : desired) {
        const std::string& wfId = wfSpec.first;
        const tools3000::core::HotkeyDef& def = wfSpec.second;
        const auto existing = hm.getHotkeyDef(hkName);
        if (existing.has_value()) {
            if (!(*existing == def)) {
                (void)hm.rebindHotkey(hkName, def);
            }
            continue;
        }
        (void)hm.registerHotkey(hkName, def, [wfId]() {
            HWND fg = GetForegroundWindow();
            if (fg && (tools3000::core::WinUtils::shouldSuspendHotkeysForWindow(fg) ||
                       tools3000::core::WinUtils::isWindowGloballyExcluded(fg))) {
                return;
            }
            POINT cursorPt{};
            GetCursorPos(&cursorPt);
            std::thread([wfId, cursorPt, fg]() {
                tools3000::core::WorkflowDefinition wf;
                if (!tools3000::core::ActionPipelineEngine::instance().findWorkflowById(wfId, wf) || !wf.enabled) {
                    return;
                }
                const bool needSelectionCopy =
                    (wf.inputSource == "selected_text" || wf.inputSource == "smart_auto") &&
                    wf.outputAction != "replace_inplace";
                const auto snap = tools3000::ui::NativeSuperPanelHost::captureContextSnapshot(
                    cursorPt, fg, needSelectionCopy);
                (void)tools3000::core::ActionPipelineEngine::instance().dispatchWorkflow(wfId, snap);
            }).detach();
        });
    }
}

bool openTodoWindowForView(const std::string& view, const std::string& taskId, std::string* outError) {
    if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)) {
        if (outError) *outError = "todo_module_disabled";
        return false;
    }
    if (tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
        auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
        if (gpui.ensureConnected(4000)) {
            gpui.grantForegroundToHost();
            nlohmann::json payload = {{"view", view}};
            if (!taskId.empty()) {
                payload["taskId"] = taskId;
            }
            (void)gpui.sendCommand("todo", "show", payload);
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_td");
            return true;
        }
    }
    if (outError) *outError = "todo_binary_missing";
    return false;
}

void showSettingsWindow(const std::string& initialPage, const std::string& subTab) {
    tools3000::tray::TrayIcon::instance().ensureCreated();
    if (!tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
        return;
    }
    auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
    if (gpui.ensureConnected(4000)) {
        gpui.grantForegroundToHost();
        nlohmann::json payload = nlohmann::json::object();
        if (!initialPage.empty()) payload["page"] = initialPage;
        if (!subTab.empty()) payload["subTab"] = subTab;
        static std::atomic<bool> s_restartWindowPosConsumed{false};
        if (!s_restartWindowPosConsumed.exchange(true, std::memory_order_acq_rel)) {
            int wx = -1, wy = -1, ww = -1, wh = -1;
            if (parseWindowPos(wx, wy, ww, wh) && ww > 0 && wh > 0) {
                payload["windowPos"] = {{"x", wx}, {"y", wy}, {"width", ww}, {"height", wh}};
            }
        }
        gpui.sendCommand("settings", "show", payload);
    }
}

void showTranslatorWindow(const std::string& initialText, bool autoTranslate) {
    tools3000::tray::TrayIcon::instance().ensureCreated();
    if (!tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
        return;
    }
    auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
    if (gpui.ensureConnected(4000)) {
        gpui.grantForegroundToHost();
        nlohmann::json payload = nlohmann::json::object();
        if (!initialText.empty()) {
            payload["text"] = initialText;
        }
        payload["autoTranslate"] = autoTranslate;
        gpui.sendCommand("translator", "show", payload);
    }
}

void showSearchWindowForActiveEngine(const std::string& initialQuery, bool allowToggleMinimize) {
    if (!tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
        return;
    }
    // 严格对齐 DEMAND_START 契约：仅在用户显式呼出搜索窗口时标记 windowShown 并异步唤醒索引服务
    tools3000::core::MessageBridge::instance().handleMessage(
        R"({"id":0,"method":"search.windowShown","params":{}})");
    tools3000::core::MessageBridge::instance().handleMessageAsync(
        R"({"id":0,"method":"search.warmup","params":{}})", [](std::string) {});
    auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
    if (gpui.ensureConnected(4000)) {
        gpui.grantForegroundToHost();
        gpui.sendCommand(
            "search",
            allowToggleMinimize ? "toggle" : "show",
            {{"initialQuery", initialQuery}});
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_sch");
    }
}

void releaseHostHotkeysAndMessageWindow(HWND& msgHwnd) {
    tools3000::core::LuaEngine::instance().shutdown();
    tools3000::core::HotkeyManager::instance().shutdown();
    if (msgHwnd && IsWindow(msgHwnd)) {
        DestroyWindow(msgHwnd);
    }
    msgHwnd = nullptr;
}

}  // namespace tools3000::host
