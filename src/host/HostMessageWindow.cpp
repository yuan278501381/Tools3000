// ─────────────────────────────────────────────────────────────────────────────
// HostMessageWindow.cpp — 宿主消息泵窗口、系统事件处理与冷态内存回收实现
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostMessageWindow.h"

#include "clipboard/ClipboardManager.h"
#include "core/config/ConfigDomainSyncBridge.h"
#include "core/config/ConfigManager.h"
#include "core/crash/CrashSessionTracker.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/logger/Logger.h"
#include "core/lua/LuaEngine.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/stats/StatsManager.h"
#include "core/update/UpdateChecker.h"
#include "core/utils/AutoThemeScheduler.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/RuntimeCapabilities.h"
#include "core/utils/SharedGpuContext.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/utils/SystemPowerPolicy.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"
#include "host/HostForegroundAndShortcuts.h"
#include "host/HostRuntimeState.h"
#include "host/ManagedChildRegistry.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "keyboard_remapper/MouseRemapper.h"
#include "tray/TrayIcon.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/NativeUiHostClient.h"
#include "ui/QuickLookNavigation.h"
#include "ui/QuickLookWindow.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/ScreenAnnotatorOverlay.h"
#include "ui/ShellActionCliDispatcher.h"
#include "ui/SpotlightOverlay.h"

#include <psapi.h>
#include <wtsapi32.h>

#include <fstream>
#include <iterator>
#include <nlohmann/json.hpp>
#include <utility>

namespace tools3000::host {

HWND createMessageWindow(HINSTANCE hInstance) {
    WNDCLASSEXW wcex = { sizeof(WNDCLASSEXW) };
    wcex.style = CS_DBLCLKS;
    wcex.lpfnWndProc = MessageWindowProc;
    wcex.hInstance = hInstance;
    wcex.lpszClassName = kMessageWindowClassName;
    RegisterClassExW(&wcex);

    HWND hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kMessageWindowClassName,
        kMessageWindowTitle,
        WS_POPUP,
        0, 0, 0, 0,
        nullptr, nullptr, hInstance, nullptr
    );

    if (hwnd) {
        auto& state = HostRuntimeState::instance();
        // UIPI (User Interface Privilege Isolation) 防御加固：
        // 当 Tools3000 以管理员权限运行时，普通权限 Explorer 发送的托盘消息和任务栏重建广播默认会被内核阻断。
        // 通过 ChangeWindowMessageFilterEx 显式向 Explorer 放行关键生命周期消息。
        ChangeWindowMessageFilterEx(hwnd, tools3000::tray::TrayIcon::WM_TRAYICON, MSGFLT_ALLOW, nullptr);
        if (state.wmTaskbarCreated != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmTaskbarCreated, MSGFLT_ALLOW, nullptr);
        }
        ChangeWindowMessageFilterEx(hwnd, WM_COMMAND, MSGFLT_ALLOW, nullptr);
        ChangeWindowMessageFilterEx(hwnd, kWmShowSettings, MSGFLT_ALLOW, nullptr);
        const UINT msgShowBroadcast = RegisterWindowMessageW(L"Tools3000_ShowSettings_Broadcast");
        if (msgShowBroadcast != 0) {
            ChangeWindowMessageFilterEx(hwnd, msgShowBroadcast, MSGFLT_ALLOW, nullptr);
        }
        state.wmWindowKitEditorResult = RegisterWindowMessageW(tools3000::core::kWindowKitEditorResultMsgName);
        if (state.wmWindowKitEditorResult != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmWindowKitEditorResult, MSGFLT_ALLOW, nullptr);
        }
        state.wmWindowKitWorkspaceCaptureResult = RegisterWindowMessageW(tools3000::core::kWindowKitWorkspaceCaptureResultMsgName);
        if (state.wmWindowKitWorkspaceCaptureResult != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmWindowKitWorkspaceCaptureResult, MSGFLT_ALLOW, nullptr);
        }
        state.wmWindowKitQuickSwitchBounds = RegisterWindowMessageW(tools3000::core::kWindowKitQuickSwitchBoundsMsgName);
        if (state.wmWindowKitQuickSwitchBounds != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmWindowKitQuickSwitchBounds, MSGFLT_ALLOW, nullptr);
        }
        state.wmWindowKitWorkspaceDialogJump = RegisterWindowMessageW(tools3000::core::kWindowKitWorkspaceDialogJumpMsgName);
        if (state.wmWindowKitWorkspaceDialogJump != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmWindowKitWorkspaceDialogJump, MSGFLT_ALLOW, nullptr);
        }
        state.wmWindowKitOpenWorkspaceManager = RegisterWindowMessageW(tools3000::core::kWindowKitOpenWorkspaceManagerMsgName);
        if (state.wmWindowKitOpenWorkspaceManager != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmWindowKitOpenWorkspaceManager, MSGFLT_ALLOW, nullptr);
        }
        state.wmWindowKitAlwaysOnTopResult = RegisterWindowMessageW(tools3000::core::kWindowKitAlwaysOnTopResultMsgName);
        if (state.wmWindowKitAlwaysOnTopResult != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmWindowKitAlwaysOnTopResult, MSGFLT_ALLOW, nullptr);
        }
        state.wmLaunchWorkspaceRequest = RegisterWindowMessageW(kLaunchWorkspaceBroadcastName);
        if (state.wmLaunchWorkspaceRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmLaunchWorkspaceRequest, MSGFLT_ALLOW, nullptr);
        }
        state.wmPinImageRequest = RegisterWindowMessageW(kPinImageBroadcastName);
        if (state.wmPinImageRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmPinImageRequest, MSGFLT_ALLOW, nullptr);
        }
        state.wmOpenSettingsPageRequest = RegisterWindowMessageW(kOpenSettingsPageBroadcastName);
        if (state.wmOpenSettingsPageRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmOpenSettingsPageRequest, MSGFLT_ALLOW, nullptr);
        }
        state.wmOpenTodoListRequest = RegisterWindowMessageW(kOpenTodoListBroadcastName);
        if (state.wmOpenTodoListRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmOpenTodoListRequest, MSGFLT_ALLOW, nullptr);
        }
        state.wmShellActionRequest = RegisterWindowMessageW(tools3000::ui::kShellActionBroadcastName);
        if (state.wmShellActionRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, state.wmShellActionRequest, MSGFLT_ALLOW, nullptr);
        }
    }

    return hwnd;
}

void registerSessionAndPowerNotifications(HWND hwnd) {
    auto& state = HostRuntimeState::instance();
    WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
    state.powerNotify = RegisterSuspendResumeNotification(hwnd, DEVICE_NOTIFY_WINDOW_HANDLE);
    state.displayPowerNotify = RegisterPowerSettingNotification(hwnd, &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
}

void unregisterSessionAndPowerNotifications(HWND hwnd) {
    auto& state = HostRuntimeState::instance();
    if (state.displayPowerNotify) {
        UnregisterPowerSettingNotification(state.displayPowerNotify);
        state.displayPowerNotify = nullptr;
    }
    if (state.powerNotify) {
        UnregisterSuspendResumeNotification(state.powerNotify);
        state.powerNotify = nullptr;
    }
    WTSUnRegisterSessionNotification(hwnd);
}

bool writePerformanceBaselineSnapshot(const std::filesystem::path& outputPath) {
    std::error_code error;
    const auto parent = outputPath.parent_path();
    const std::string outputUtf8 = tools3000::core::WinUtils::pathToUtf8(outputPath);
    if (parent.empty() || !std::filesystem::is_directory(parent, error) || error) {
        LOG_ERROR("Performance baseline output directory is unavailable: {}", outputUtf8);
        return false;
    }
    nlohmann::json snapshot = {
        {"schemaVersion", 1},
        {"processId", GetCurrentProcessId()},
        {"metrics", tools3000::core::PerformanceMonitor::instance().getMetricsJson()}
    };
    const auto temporary = outputPath.wstring() + L".partial";
    {
        std::ofstream stream(temporary, std::ios::binary | std::ios::trunc);
        if (!stream) {
            LOG_ERROR("Cannot create performance baseline snapshot: {}", outputUtf8);
            return false;
        }
        stream << snapshot.dump(2) << '\n';
        stream.flush();
        if (!stream) {
            stream.close();
            std::filesystem::remove(temporary, error);
            LOG_ERROR("Cannot write performance baseline snapshot: {}", outputUtf8);
            return false;
        }
    }
    std::filesystem::rename(temporary, outputPath, error);
    if (error) {
        std::filesystem::remove(temporary, error);
        LOG_ERROR("Cannot finalize performance baseline snapshot: {}", outputUtf8);
        return false;
    }
    return true;
}

bool isAnyHostSurfaceActive() noexcept {
    const bool mousePressed =
        ((GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_RBUTTON) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_MBUTTON) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_XBUTTON1) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_XBUTTON2) & 0x8000) != 0);
    if (mousePressed) return true;
    HWND gpuiSettings = findGpuiSettingsWindow();
    const bool gpuiSettingsVisible = gpuiSettings && IsWindowVisible(gpuiSettings);
    return tools3000::core::KeyboardHook::instance().isAnyCaptureOverlayVisible() ||
           tools3000::core::KeyboardHook::instance().isRecordingMode() ||
           tools3000::ui::SpotlightOverlay::instance().isActive() ||
           tools3000::ui::ScreenAnnotatorOverlay::instance().isActive() ||
           gpuiSettingsVisible ||
           tools3000::ui::QuickLookWindow::instance().isGpuiSearchVisible() ||
           tools3000::ui::isAnyClipboardPopupVisible() ||
           tools3000::ui::QuickLookWindow::instance().isVisible() ||
           tools3000::ui::QuickTranslatePopupWindow::instance().isVisible();
}

void cleanupQuietIdleWorkingSet(HWND hwnd) {
    // 若用户当前正在使用设置页、搜索窗、剪贴板、QuickLook、截图/录屏浮层或正按住鼠标键，
    // 直接跳过本次工作集修剪，待全部界面真正隐藏后由 60s 水位守卫自然完成低内存回收。
    (void)hwnd;
    if (isAnyHostSurfaceActive()) {
        return;
    }

    // 严禁传入 dwUnloadDelay = 0：按系统版本自适应宽限期（Win11 10s / Win10 与老 Server 15s）杜绝异步 COM 工厂被提前强拆。
    const auto& resBudgets = tools3000::core::currentAdaptiveResourceBudgets();
    CoFreeUnusedLibrariesEx(resBudgets.idleComUnloadGraceMs, 0);
    // 静默冷态顺手清退共享 DXGI/D2D1 表面池，确保已销毁全屏 SwapChain 异步退役帧彻底归还系统提交内存
    tools3000::core::gpu::trimSharedGpuDevice();
    // force=true 绕过 2s 节流，但 allowHddEviction=false 严守机械硬盘零 pagefile 换页保护。
    tools3000::core::WinUtils::trimWorkingSet(true, false);
    HostRuntimeState::instance().lastQuietIdleTrimTick.store(GetTickCount64(), std::memory_order_release);
}

void maybeRunIdleMemoryWatermarkTrim(HWND hwnd) {
    // 温和静默水位守卫：按物理内存层级 (8GB/16GB/32GB+) 与系统盘介质 (SSD vs HDD) 动态自适应水位与冷却周期，
    // 既根治后台长时间飘高，又在机械硬盘上防高频清页造成 pagefile 硬缺页卡顿。
    const auto& resBudgets = tools3000::core::currentAdaptiveResourceBudgets();

    const ULONGLONG kWatermarkCooldownMs = resBudgets.idleTrimCooldownMs;
    const SIZE_T kPrivateWsWatermarkBytes = resBudgets.idlePrivateWsWatermarkBytes;
    const SIZE_T kTotalWsWatermarkBytes = resBudgets.idleTotalWsWatermarkBytes;

    const ULONGLONG now = GetTickCount64();
    const ULONGLONG lastTrim = HostRuntimeState::instance().lastQuietIdleTrimTick.load(std::memory_order_acquire);
    if (lastTrim != 0 && now >= lastTrim && (now - lastTrim) < kWatermarkCooldownMs) {
        return;
    }
    if (isAnyHostSurfaceActive()) {
        return;
    }

    struct ProcessMemoryCountersEx2Abi {
        DWORD cb;
        DWORD PageFaultCount;
        SIZE_T PeakWorkingSetSize;
        SIZE_T WorkingSetSize;
        SIZE_T QuotaPeakPagedPoolUsage;
        SIZE_T QuotaPagedPoolUsage;
        SIZE_T QuotaPeakNonPagedPoolUsage;
        SIZE_T QuotaNonPagedPoolUsage;
        SIZE_T PagefileUsage;
        SIZE_T PeakPagefileUsage;
        SIZE_T PrivateUsage;
        SIZE_T PrivateWorkingSetSize;
        ULONG64 SharedCommitUsage;
    };

    bool overWatermark = false;
    ProcessMemoryCountersEx2Abi pmc2{};
    pmc2.cb = sizeof(pmc2);
    if (GetProcessMemoryInfo(GetCurrentProcess(),
                             reinterpret_cast<PPROCESS_MEMORY_COUNTERS>(&pmc2),
                             pmc2.cb)) {
        overWatermark = (pmc2.PrivateWorkingSetSize >= kPrivateWsWatermarkBytes) ||
                        (pmc2.WorkingSetSize >= kTotalWsWatermarkBytes);
    } else {
        PROCESS_MEMORY_COUNTERS_EX pmc{};
        pmc.cb = sizeof(pmc);
        if (GetProcessMemoryInfo(GetCurrentProcess(),
                                 reinterpret_cast<PPROCESS_MEMORY_COUNTERS>(&pmc),
                                 pmc.cb)) {
            overWatermark = (pmc.WorkingSetSize >= kTotalWsWatermarkBytes);
        }
    }

    if (overWatermark) {
        cleanupQuietIdleWorkingSet(hwnd);
    }
}

void cleanupOnSessionLock() {
    tools3000::keyboard_remapper::KeyboardRemapper::instance().resetRuntimeState();
    tools3000::keyboard_remapper::MouseRemapper::instance().resetRuntimeState();
    tools3000::ui::CinemaZoomEngine::instance().handleSystemInterruption("session_lock_or_logoff");
    tools3000::ui::SpotlightOverlay::instance().dismiss();
    tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
    tools3000::core::WinUtils::trimWorkingSet();
}

void cleanupOnPowerSuspend() {
    tools3000::keyboard_remapper::KeyboardRemapper::instance().resetRuntimeState();
    tools3000::keyboard_remapper::MouseRemapper::instance().resetRuntimeState();
    tools3000::ui::CinemaZoomEngine::instance().handleSystemInterruption("power_suspend");
    tools3000::ui::SpotlightOverlay::instance().dismiss();
    tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
    tools3000::core::WinUtils::trimWorkingSet();
}

LRESULT CALLBACK MessageWindowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow(
        "MessageWindowProc", hwnd, msg, wParam, lParam,
        [&]() -> LRESULT {
            auto& state = HostRuntimeState::instance();
            if (msg == tools3000::core::MainThreadDispatcher::MessageId) {
                tools3000::core::MainThreadDispatcher::instance().drain();
                return 0;
            }
            if (msg == (WM_USER + 100)) {
                tools3000::tray::TrayIcon::instance().handleMessage(wParam, lParam);
                return 0;
            }
            if (msg == WM_COMMAND) {
                EndMenu();
                tools3000::tray::TrayIcon::instance().fireCallback(static_cast<tools3000::tray::TrayMenuId>(LOWORD(wParam)));
                return 0;
            }

            if (msg == WM_TIMER) {
                if (tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress() &&
                    (wParam == tools3000::tray::TrayIcon::TIMER_ID_TRAY_RETRY ||
                     wParam == tools3000::core::HotkeyManager::TIMER_ID_RECONCILE_RETRY ||
                     wParam == kTimerPeriodicUpdateCheck ||
                     wParam == kTimerUpdateDownloadRetry ||
                     wParam == kTimerFullscreenGuard ||
                     wParam == kTimerQuietIdleCleanup)) {
                    KillTimer(hwnd, wParam);
                    return 0;
                }
                if (wParam == kTimerPerformanceBaseline) {
                    KillTimer(hwnd, kTimerPerformanceBaseline);
                    if (auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance(); gpui.isConnected()) {
                        (void)gpui.sendCommand("search", "hide", nlohmann::json::object());
                    }
                    const bool wrote = state.performanceScenarioOutput &&
                        writePerformanceBaselineSnapshot(*state.performanceScenarioOutput);
                    state.performanceScenarioOutput.reset();
                    PostQuitMessage(wrote ? 0 : 1);
                    return 0;
                }
                if (wParam == kTimerQuickLookRefresh) {
                    KillTimer(hwnd, kTimerQuickLookRefresh);
                    auto& quickLook = tools3000::ui::QuickLookWindow::instance();
                    if (!quickLook.isVisible()) return 0;
                    if (quickLook.isGpuiSearchVisible()) {
                        tools3000::ui::NativeUiHostClient::gpuiInstance().sendEvent(
                            "search", "tools3000:syncQuickLook", nlohmann::json::object());
                        return 0;
                    }
                    if (!state.quickLookEnabled.load(std::memory_order_acquire)) return 0;
                    auto selected = tools3000::core::QuickLookSelectionRegistry::instance().resolveSelectedFileForForeground();
                    if (selected.has_value()) {
                        const std::wstring normSelected = tools3000::ui::normalizePreviewFilePath(*selected);
                        if (!normSelected.empty() && _wcsicmp(normSelected.c_str(), quickLook.currentFilePath().c_str()) != 0) {
                            quickLook.previewFile(normSelected);
                        }
                    }
                    return 0;
                }
                if (wParam == kTimerFullscreenGuard) {
                    syncForegroundFullscreenState(false);
                    tools3000::core::AutoThemeScheduler::instance().onHeartbeatTick();
                    if ((++state.fullscreenGuardTickCounter % 5u) == 0u) {
                        maybeRunIdleMemoryWatermarkTrim(hwnd);
                    }
                    return 0;
                }
                if (wParam == kTimerQuietIdleCleanup) {
                    KillTimer(hwnd, kTimerQuietIdleCleanup);
                    cleanupQuietIdleWorkingSet(hwnd);
                    return 0;
                }
                if (wParam == kTimerConfigDomainSync) {
                    KillTimer(hwnd, kTimerConfigDomainSync);
                    tools3000::core::ConfigDomainSyncBridge::instance().flushPending();
                    return 0;
                }
                if (wParam == kTimerPeriodicUpdateCheck) {
                    // 无论是休眠唤醒 20s 延迟触发还是 30 分钟常规心跳，触发后均恢复 30 分钟稳态周期
                    const bool isResume = std::exchange(state.pendingUpdateCheckFromResume, false);
                    SetTimer(hwnd, kTimerPeriodicUpdateCheck,
                             tools3000::core::UpdateChecker::PeriodicCheckTickMs, nullptr);
                    tools3000::core::UpdateChecker::instance().onPeriodicTick(isResume);
                    return 0;
                }
                if (wParam == kTimerUpdateDownloadRetry) {
                    KillTimer(hwnd, kTimerUpdateDownloadRetry);
                    tools3000::core::UpdateChecker::instance().onPeriodicTick(false);
                    return 0;
                }
                if (wParam == kTimerExitForUpdate) {
                    KillTimer(hwnd, kTimerExitForUpdate);
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    return 0;
                }
                if (wParam == tools3000::tray::TrayIcon::TIMER_ID_TRAY_RETRY) {
                    tools3000::tray::TrayIcon::instance().ensureCreated(hwnd);
                    return 0;
                }
                if (wParam == tools3000::core::HotkeyManager::TIMER_ID_RECONCILE_RETRY) {
                    const auto summary = tools3000::core::HotkeyManager::instance().handleReconcileTimer();
                    if (summary.recovered > 0) {
                        tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
                            {"source", "reconcile_timer"},
                            {"recovered", summary.recovered},
                        });
                    }
                    return 0;
                }
            }

            if (msg == WM_HOTKEY) {
                // 真实物理热键触发时零开销自检 WH_KEYBOARD_LL 健康态（若被系统静默摘除且超 3s 无回调，带 5s 冷却自动重装自愈）
                tools3000::core::KeyboardHook::instance().ensureHealthyOnExternalTrigger();
                tools3000::core::HotkeyManager::instance().handleHotkeyMessage(wParam);
                return 0;
            }

            if (msg == kWmTestInjectKey) {
                const DWORD vkCode = static_cast<DWORD>(LOWORD(wParam));
                const bool isKeyUp = (HIWORD(wParam) != 0);
                const UINT scanCode = static_cast<UINT>(LOWORD(lParam));
                return tools3000::core::KeyboardHook::instance().injectTestKeyEvent(vkCode, scanCode, isKeyUp) ? 1 : 0;
            }

            if (msg == kWmTestClipboardCtrl) {
                wchar_t testFlag[8]{};
                if (GetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", testFlag, 8) == 0 || testFlag[0] != L'1') {
                    return 0;
                }
                auto& clipHost = tools3000::ui::activeClipboardPopupHost();
                switch (static_cast<UINT>(wParam)) {
                    case 0:
                        clipHost.hide();
                        return 1;
                    case 1:
                        clipHost.show(GetModuleHandleW(nullptr));
                        return 1;
                    case 2:
                        clipHost.toggle(GetModuleHandleW(nullptr));
                        return 1;
                    case 3:
                        return clipHost.isVisible() ? 1 : 0;
                    case 4:
                        return reinterpret_cast<LRESULT>(
                            tools3000::clipboard::ClipboardManager::activeClipboardPopupHwnd());
                    default:
                        return 0;
                }
            }

            static UINT msgShowBroadcast = RegisterWindowMessageW(L"Tools3000_ShowSettings_Broadcast");
            if (msg == msgShowBroadcast || msg == kWmShowSettings) {
                tools3000::tray::TrayIcon::instance().ensureCreated(hwnd);
                showSettingsWindow();
                return 0;
            }

            if (state.wmWindowKitEditorResult != 0 && msg == state.wmWindowKitEditorResult) {
                const bool saved = (wParam != 0);
                const bool restoreSettings = (lParam != 0);
                tools3000::core::WindowKitController::instance().handleLayoutEditorResult(saved);
                if (restoreSettings) {
                    showSettingsWindow();
                }
                return 0;
            }

            if (state.wmWindowKitWorkspaceCaptureResult != 0 && msg == state.wmWindowKitWorkspaceCaptureResult) {
                const bool captured = (wParam != 0);
                const bool restoreSettings = (lParam != 0);
                tools3000::core::WindowKitController::instance().handleWorkspaceCaptureResult(captured);
                if (restoreSettings) {
                    showSettingsWindow();
                }
                return 0;
            }

            if (state.wmWindowKitQuickSwitchBounds != 0 && msg == state.wmWindowKitQuickSwitchBounds) {
                tools3000::core::WindowKitController::instance().handleQuickSwitchBoundsResult();
                return 0;
            }

            if (state.wmWindowKitWorkspaceDialogJump != 0 && msg == state.wmWindowKitWorkspaceDialogJump) {
                tools3000::core::WindowKitController::instance().handleWorkspaceDialogJumpResult();
                return 0;
            }

            if (state.wmWindowKitOpenWorkspaceManager != 0 && msg == state.wmWindowKitOpenWorkspaceManager) {
                showSettingsWindow("window_manager", "workspaces");
                tools3000::core::MessageBridge::instance().pushEvent("settings:navigate", {
                    {"page", "window_manager"},
                    {"tabId", "workspaces"}
                });
                return 0;
            }

            if (state.wmWindowKitAlwaysOnTopResult != 0 && msg == state.wmWindowKitAlwaysOnTopResult) {
                tools3000::core::WindowKitController::instance().handleAlwaysOnTopResult(
                    static_cast<int>(wParam),
                    reinterpret_cast<HWND>(lParam));
                return 0;
            }

            if (state.wmLaunchWorkspaceRequest != 0 && msg == state.wmLaunchWorkspaceRequest) {
                const auto reqPath = tools3000::core::WinUtils::getConfigDirectory() / L"window_kit_cli_launch.json";
                std::ifstream ifs(reqPath, std::ios::binary);
                std::string raw((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
                ifs.close();
                std::error_code ec;
                std::filesystem::remove(reqPath, ec);
                if (!raw.empty()) {
                    const auto parsed = nlohmann::json::parse(raw, nullptr, false);
                    if (parsed.is_object()) {
                        const std::string wsId = parsed.value("workspaceId", std::string{});
                        if (!wsId.empty()) {
                            tools3000::core::WindowKitController::instance().launchWorkspaceById(wsId);
                        }
                    }
                }
                return 0;
            }

            if (state.wmPinImageRequest != 0 && msg == state.wmPinImageRequest) {
                const auto reqPath = tools3000::core::WinUtils::getConfigDirectory() / L"cli_pin_image.json";
                std::ifstream ifs(reqPath, std::ios::binary);
                std::string raw((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
                ifs.close();
                std::error_code ec;
                std::filesystem::remove(reqPath, ec);
                if (!raw.empty()) {
                    const auto parsed = nlohmann::json::parse(raw, nullptr, false);
                    if (parsed.is_object()) {
                        const std::string imgPath = parsed.value("path", std::string{});
                        const bool openOcrWorkbench = parsed.value("openOcrWorkbench", false);
                        if (!imgPath.empty()) {
                            tools3000::core::EventBus::instance().publish(
                                tools3000::core::ActionPinImageFileEvent{imgPath, false, false, openOcrWorkbench});
                        }
                    }
                }
                return 0;
            }

            if (state.wmShellActionRequest != 0 && msg == state.wmShellActionRequest) {
                if (const auto req = tools3000::core::ShellIntegrationManager::consumeCliActionRequest(
                        tools3000::ui::kShellActionCliFileName);
                    req.has_value()) {
                    tools3000::ui::dispatchShellContextAction(req->first, req->second);
                }
                return 0;
            }

            if (state.wmOpenSettingsPageRequest != 0 && msg == state.wmOpenSettingsPageRequest) {
                const auto reqPath = tools3000::core::WinUtils::getConfigDirectory() / L"cli_open_settings.json";
                std::ifstream ifs(reqPath, std::ios::binary);
                std::string raw((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
                ifs.close();
                std::error_code ec;
                std::filesystem::remove(reqPath, ec);
                std::string page;
                if (!raw.empty()) {
                    const auto parsed = nlohmann::json::parse(raw, nullptr, false);
                    if (parsed.is_object()) {
                        page = parsed.value("page", std::string{});
                    }
                }
                showSettingsWindow(page);
                if (!page.empty()) {
                    tools3000::core::MessageBridge::instance().pushEvent("settings:navigate", {
                        {"page", page}
                    });
                }
                return 0;
            }

            if (state.wmOpenTodoListRequest != 0 && msg == state.wmOpenTodoListRequest) {
                const auto reqPath = tools3000::core::WinUtils::getConfigDirectory() / L"cli_open_todo_list.json";
                std::ifstream ifs(reqPath, std::ios::binary);
                std::string raw((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
                ifs.close();
                std::error_code ec;
                std::filesystem::remove(reqPath, ec);
                std::string viewUtf8;
                if (!raw.empty()) {
                    const auto parsed = nlohmann::json::parse(raw, nullptr, false);
                    if (parsed.is_object()) {
                        viewUtf8 = parsed.value("view", std::string{});
                    }
                }
                (void)openTodoWindowForView(viewUtf8);
                return 0;
            }

            if (state.wmTaskbarCreated != 0 && msg == state.wmTaskbarCreated) {
                LOG_INFO("检测到系统任务栏重建 (TaskbarCreated)，重新注册托盘图标");
                tools3000::tray::TrayIcon::instance().recreate();
                return 0;
            }

            if (msg == WM_SETTINGCHANGE || msg == WM_THEMECHANGED) {
                tools3000::core::RuntimeCapabilities::instance().refresh();
                tools3000::core::WinUtils::applyNativeMenuTheme();
                tools3000::tray::TrayIcon::instance().refreshThemeIcon();
                auto& cfg = tools3000::core::ConfigManager::instance();
                const std::string configuredTheme = cfg.get<std::string>("/general/theme", "system");
                if (configuredTheme == "system") {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ThemeChangedEvent{
                        configuredTheme,
                        cfg.get<std::string>("/general/accentColor", "blue"),
                        cfg.get<std::string>("/general/trayIconTheme", "system")
                    });
                    tools3000::core::MessageBridge::instance().broadcastAppearanceChanged(true);
                }
                return 0;
            }

            if (msg == WM_DISPLAYCHANGE) {
                tools3000::core::RuntimeCapabilities::instance().refresh();
                tools3000::ui::CinemaZoomEngine::instance().handleSystemInterruption("display_change");
                return 0;
            }

            if (msg == WM_WTSSESSION_CHANGE) {
                tools3000::core::RuntimeCapabilities::instance().refresh();
                const auto sessionEvent = static_cast<uint32_t>(wParam);
                if (tools3000::core::SystemPowerPolicy::shouldBroadcastSessionInterruption(sessionEvent)) {
                    tools3000::core::EventBus::instance().publish(tools3000::core::SystemSessionChangedEvent{sessionEvent});
                }
                if (tools3000::core::SystemPowerPolicy::shouldCancelTransientUiOnSessionChange(sessionEvent)) {
                    tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
                }
                if (tools3000::core::SystemPowerPolicy::isSessionDepartureEvent(sessionEvent)) {
                    tools3000::core::InputArbitrator::instance().setContextBit(
                        tools3000::core::InputContextBits::kSystemSessionLocked, true);
                    LOG_INFO("检测到 Windows 系统会话锁屏或注销 (0x{:X})，主动挂起渲染并释放物理内存", wParam);
                    cleanupOnSessionLock();
                } else if (wParam == WTS_SESSION_UNLOCK ||
                           wParam == WTS_CONSOLE_CONNECT ||
                           wParam == WTS_REMOTE_CONNECT ||
                           wParam == WTS_SESSION_LOGON) {
                    tools3000::core::InputArbitrator::instance().setContextBit(
                        tools3000::core::InputContextBits::kSystemSessionLocked, false);
                    if (wParam == WTS_SESSION_UNLOCK) {
                        LOG_INFO("检测到 Windows 系统会话解锁，恢复正常工作状态");
                        state.pendingUpdateCheckFromResume = true;
                        SetTimer(hwnd, kTimerPeriodicUpdateCheck,
                                 tools3000::core::UpdateChecker::ResumeCheckDelayMs, nullptr);
                    }
                }
                return 0;
            }

            if (msg == WM_POWERBROADCAST) {
                tools3000::core::RuntimeCapabilities::instance().refresh();
                if (wParam == PBT_POWERSETTINGCHANGE && lParam != 0) {
                    const auto* setting = reinterpret_cast<const POWERBROADCAST_SETTING*>(lParam);
                    if (setting->PowerSetting == GUID_CONSOLE_DISPLAY_STATE && setting->DataLength >= 1) {
                        if (setting->Data[0] == 0) {
                            LOG_INFO("Display power off detected (GUID_CONSOLE_DISPLAY_STATE=0); dismissing transient overlays");
                            tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
                            tools3000::ui::CinemaZoomEngine::instance().handleSystemInterruption("display_off");
                            tools3000::ui::SpotlightOverlay::instance().dismiss();
                            tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
                        } else if (setting->Data[0] == 1) {
                            LOG_INFO("Display power on detected (GUID_CONSOLE_DISPLAY_STATE=1)");
                        }
                    }
                    return TRUE;
                }
                const auto powerEvent = static_cast<uint32_t>(wParam);
                if (!tools3000::core::SystemPowerPolicy::shouldBroadcastPowerInterruption(powerEvent)) {
                    return TRUE;
                }
                tools3000::core::EventBus::instance().publish(tools3000::core::SystemPowerChangedEvent{powerEvent});
                tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
                if (tools3000::core::SystemPowerPolicy::isPowerSuspendEvent(powerEvent)) {
                    tools3000::core::InputArbitrator::instance().setContextBit(
                        tools3000::core::InputContextBits::kSystemPowerSuspended, true);
                    LOG_INFO("检测到系统进入休眠或睡眠 (0x{:X})，主动挂起渲染并释放物理内存", wParam);
                    cleanupOnPowerSuspend();
                } else if (tools3000::core::SystemPowerPolicy::isPowerResumeEvent(powerEvent)) {
                    tools3000::core::InputArbitrator::instance().setContextBit(
                        tools3000::core::InputContextBits::kSystemPowerSuspended, false);
                    LOG_INFO("检测到系统从休眠或睡眠中唤醒 (0x{:X})，防御性重置输入拦截状态", wParam);
                    tools3000::core::AutoThemeScheduler::instance().onPowerResume();
                    // 延迟 20 秒等待 Wi-Fi / DHCP 网络恢复就绪后再静默检查更新与补拉失败下载
                    state.pendingUpdateCheckFromResume = true;
                    SetTimer(hwnd, kTimerPeriodicUpdateCheck,
                             tools3000::core::UpdateChecker::ResumeCheckDelayMs, nullptr);
                }
                return TRUE;
            }

            if (msg == WM_QUERYENDSESSION) {
                tools3000::core::ProcessShutdownCoordinator::instance().onQueryEndSession();
                tools3000::ui::NativeUiHostClient::gpuiInstance().setAutoRestartEnabled(false);
                LOG_INFO("收到系统关机询问 (WM_QUERYENDSESSION, lParam=0x{:X})，放行并暂停子进程自动重启", static_cast<uint64_t>(lParam));
                return TRUE;
            }

            if (msg == WM_ENDSESSION) {
                const bool ending = (wParam != FALSE);
                const DWORD flags = static_cast<DWORD>(lParam);
                auto& coord = tools3000::core::ProcessShutdownCoordinator::instance();
                coord.onEndSession(ending, flags);
                if (!ending) {
                    tools3000::ui::NativeUiHostClient::gpuiInstance().setAutoRestartEnabled(true);
                    LOG_INFO("系统关机已取消 (WM_ENDSESSION=FALSE)，恢复子进程守护");
                    return 0;
                }
                LOG_INFO("收到系统确认关机 (WM_ENDSESSION=TRUE, flags=0x{:X})，启动极速关机快车道", flags);
                tools3000::core::FastShutdownCallbacks cbs;
                cbs.detachHooksAndShell = [hwnd]() {
                    EndMenu();
                    tools3000::core::KeyboardHook::instance().fastDetachForOsShutdown();
                    tools3000::core::MouseHook::instance().fastDetachForOsShutdown();
                    stopFullscreenGuard();
                    tools3000::core::HotkeyManager::instance().shutdown();
                    tools3000::tray::TrayIcon::instance().fastDestroyForOsShutdown();
                    KillTimer(hwnd, kTimerFullscreenGuard);
                    KillTimer(hwnd, kTimerPeriodicUpdateCheck);
                    KillTimer(hwnd, kTimerUpdateDownloadRetry);
                    KillTimer(hwnd, tools3000::tray::TrayIcon::TIMER_ID_TRAY_RETRY);
                    KillTimer(hwnd, tools3000::core::HotkeyManager::TIMER_ID_RECONCILE_RETRY);
                };
                cbs.flushLocalState = []() {
                    (void)tools3000::core::ConfigManager::instance().flush();
                    tools3000::core::StatsManager::instance().flushForShutdown();
                };
                cbs.finalizeCleanMarkerAndLogs = []() {
                    tools3000::core::CrashSessionTracker::markCleanShutdownIfArmed();
                    tools3000::core::Logger::flush();
                };
                coord.executeFastShutdown(cbs);
                return 0;
            }

            if (msg == WM_CLOSE || msg == WM_DESTROY) {
                EndMenu();
                KillTimer(hwnd, kTimerFullscreenGuard);
                KillTimer(hwnd, kTimerPeriodicUpdateCheck);
                KillTimer(hwnd, kTimerUpdateDownloadRetry);
                KillTimer(hwnd, kTimerConfigDomainSync);
                KillTimer(hwnd, tools3000::core::HotkeyManager::TIMER_ID_RECONCILE_RETRY);
                stopFullscreenGuard();
                unregisterSessionAndPowerNotifications(hwnd);
                // 幂等预释放全局系统热键与 Lua 热键，防止重启交接期间旧消息窗口继续占用 RegisterHotKey
                tools3000::core::LuaEngine::instance().shutdown();
                tools3000::core::HotkeyManager::instance().shutdown();
                tools3000::core::WinUtils::emergencyFlushInputState();
                PostQuitMessage(0);
                return 0;
            }

            return DefWindowProcW(hwnd, msg, wParam, lParam);
        });
}

}  // namespace tools3000::host
