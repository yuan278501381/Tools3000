// ─────────────────────────────────────────────────────────────────────────────
// main.cpp — Tools3000 程序入口点
//
// 启动流程:
//   1. 单实例检测（避免重复启动）
//   2. COM 初始化
//   3. 崩溃处理器安装
//   4. 日志系统初始化
//   5. 配置管理器初始化
//   6. 创建隐藏消息窗口（消息泵）
//   7. 系统托盘图标创建
//   8. 全局快捷键注册
//   9. 手势引擎启动
//  10. GPUI 原生设置与搜索窗口（按需通过双向管道拉起）
//  11. 消息循环
// ─────────────────────────────────────────────────────────────────────────────

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>
#include <commdlg.h>
#include "core/i18n/UiI18n.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/backup/ConfigBackupService.h"
#include "core/hotkey/SharedInputCoherence.h"
#include "core/utils/SystemResourceProfile.h"
#include <objbase.h>
#include <psapi.h>
#include <sddl.h>
#include <shellapi.h>
#include <shldisp.h>
#include <shobjidl.h>
#include <winsvc.h>
#include <wtsapi32.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstddef>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <optional>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_set>
#include <vector>

#include <nlohmann/json.hpp>
#include <zlib.h>

#include "core/Tools3000Version.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/SharedGpuContext.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/WinUtils.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/QuickLookCompatPipeServer.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/ElevationPolicy.h"
#include "core/config/ConfigManager.h"
#include "core/hotkey/ContextualShortcutPolicy.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/HotkeyConflictValidator.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/stats/StatsManager.h"
#include "core/crash/CrashHandler.h"
#include "core/crash/CrashSessionTracker.h"
#include "core/audio/AppVolumeController.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/commands/ActionPipelineEngine.h"
#include "core/display/MonitorBrightnessController.h"
#include "core/lua/LuaEngine.h"
#include "core/plugin/PluginManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/update/UpdateChecker.h"
#include "core/utils/ShellContextMenuService.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/utils/FileLocksmithEngine.h"
#include "core/diagnostics/FeedbackDiagnosticService.h"
#include "core/diagnostics/FeedbackHistoryRpc.h"
#include "core/utils/SessionIsolation.h"
#include "core/ipc/AutoStartPolicy.h"
#include "tray/TrayIcon.h"
#include "ui/ExplorerTypeToSearchBridge.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/SlintClipboardWindow.h"
#include "ui/FileLocksmithWindow.h"
#include "ui/QuickLookWindow.h"
#include "ui/ShellActionCliDispatcher.h"
#include "ui/ConfigDomainSyncHostWiring.h"
#include "ui/DataDirMigrationRpc.h"
#include "core/utils/OfficeAndPdfPreview.h"
#include "ui/QuickLookPreviewHost.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/QuickTranslateZhConvertHelper.h"
#include "ui/InPlaceTextReplacer.h"
#include "ui/NativeSuperPanelHost.h"
#include "ui/NativeUiHostClient.h"
#include "ui/UiEnginePolicy.h"
#include "clipboard/ClipboardManager.h"
#include "text_expander/TextExpanderManager.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "keyboard_remapper/MouseRemapper.h"
#include "core/ipc/WindowKitController.h"
#include "ui/QuickLookNavigation.h"
#include "ui/TodoReminderService.h"
#include "ui/ToastOverlay.h"
#include "ui/PasteQueueOverlay.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/SpotlightOverlay.h"
#include "ui/ScreenAnnotatorOverlay.h"
#include "ui/SelectionTranslateTrigger.h"
#include "core/translate/TranslationService.h"
#include "core/translate/TranslateDictionaryAndTts.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/OutOfProcessShellWorker.h"
#include "core/utils/ActiveFolderDetector.h"

// ── 常量 ─────────────────────────────────────────────────────────────────────
static constexpr const wchar_t* WINDOW_CLASS_NAME = L"Tools3000_MessageWindow";
static constexpr const wchar_t* WINDOW_TITLE      = L"Tools3000MessageWindow";
static constexpr const wchar_t* MUTEX_NAME        = L"Local\\Tools3000_SingleInstance_Mutex";
static constexpr UINT WM_TOOLS3000_SHOW_SETTINGS    = WM_APP + 101;
static constexpr UINT WM_TOOLS3000_TEST_INJECT_KEY  = WM_APP + 190;
static constexpr UINT WM_TOOLS3000_TEST_CLIPBOARD_CTRL = WM_APP + 191;
static constexpr UINT_PTR TIMER_ID_QUICKLOOK_REFRESH = 0x4551;
static constexpr UINT_PTR TIMER_ID_PERFORMANCE_BASELINE = 0x4552;
static constexpr UINT_PTR TIMER_ID_FULLSCREEN_GUARD = 0x4553;
static constexpr UINT_PTR TIMER_ID_EXIT_FOR_UPDATE = 0x4554;
static constexpr UINT_PTR TIMER_ID_QUIET_IDLE_CLEANUP = 0x4558;
static constexpr UINT_PTR TIMER_ID_PERIODIC_UPDATE_CHECK = 0x4559;
static constexpr UINT_PTR TIMER_ID_UPDATE_DOWNLOAD_RETRY = 0x455A;
static constexpr UINT_PTR TIMER_ID_CONFIG_DOMAIN_SYNC = 0x455B;
static bool g_pendingUpdateCheckFromResume = false;

// ── 前向声明 ─────────────────────────────────────────────────────────────────
LRESULT CALLBACK MessageWindowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
bool checkSingleInstance();
bool hasCommandLineFlag(std::wstring_view flag);
std::optional<std::filesystem::path> commandLinePathValue(std::wstring_view prefix);
std::optional<std::wstring> commandLineStringValue(std::wstring_view prefix);
HWND createMessageWindow(HINSTANCE hInstance);
void initializeSubsystems(HWND hwnd);
void shutdownSubsystems();
void showSettingsWindow(const std::string& initialPage = "", const std::string& subTab = "");
void showTranslatorWindow(const std::string& initialText = "", bool autoTranslate = false);
void showSearchWindowForActiveEngine(const std::string& initialQuery = "", bool allowToggleMinimize = false);
bool openTodoWindowForView(const std::string& view = "", const std::string& taskId = "", std::string* outError = nullptr);

// ── 全局状态 ─────────────────────────────────────────────────────────────────
static HANDLE g_singleInstanceMutex = nullptr;
static UINT g_wmTaskbarCreated = 0;
static UINT g_wmWindowKitEditorResult = 0;
static UINT g_wmWindowKitWorkspaceCaptureResult = 0;
static UINT g_wmWindowKitQuickSwitchBounds = 0;
static UINT g_wmWindowKitWorkspaceDialogJump = 0;
static UINT g_wmWindowKitOpenWorkspaceManager = 0;
static UINT g_wmWindowKitAlwaysOnTopResult = 0;
static UINT g_wmLaunchWorkspaceRequest = 0;
static UINT g_wmPinImageRequest = 0;
static UINT g_wmOpenSettingsPageRequest = 0;
static UINT g_wmOpenTodoListRequest = 0;
static UINT g_wmShellActionRequest = 0;
static constexpr wchar_t kLaunchWorkspaceBroadcastName[] = L"Tools3000_LaunchWorkspace_Request";
static constexpr wchar_t kPinImageBroadcastName[] = L"Tools3000_PinImage_Request";
static constexpr wchar_t kOpenSettingsPageBroadcastName[] = L"Tools3000_OpenSettingsPage_Request";
static constexpr wchar_t kOpenTodoListBroadcastName[] = L"Tools3000_OpenTodoList_Request";
static std::optional<std::wstring> extractCliNamedArg(std::wstring_view flagName);
static std::optional<std::wstring> extractLaunchWorkspaceArg();
static std::optional<std::filesystem::path> g_performanceScenarioOutput;
static std::atomic<bool> g_restartLaunchStarted{false};
static HPOWERNOTIFY g_powerNotify = nullptr;
static HPOWERNOTIFY g_displayPowerNotify = nullptr;
static HWINEVENTHOOK g_fullscreenWinEventHook = nullptr;
static HWINEVENTHOOK g_fullscreenMoveSizeHook = nullptr;
static tools3000::core::SubscriptionId g_hostThemeSubId = 0;
static tools3000::core::SubscriptionId g_openTranslatorSubId = 0;
static tools3000::core::SubscriptionId g_translateSettingsSubId = 0;
static std::atomic<ULONGLONG> g_lastQuietIdleTrimTick{0};
static uint32_t g_fullscreenGuardTickCounter = 0;
static std::atomic<bool> g_quickLookEnabled{false};
static std::atomic<bool> g_searchFeatureEnabled{true};
static std::atomic<bool> g_foregroundGloballyExcluded{false};

namespace {

void syncForegroundFullscreenState(bool forceRefresh = false) {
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
        tools3000::core::KeyboardHook::instance().isRemoteSuspended();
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
        hotkeyMgr.setFullscreenExemptHotkeys(captureBypassFullscreen ? std::unordered_set<std::string>{} : std::unordered_set<std::string>(names.begin(), names.end()));
    }
    const std::string fgProcName = fg ? tools3000::core::WinUtils::getProcessNameFromWindow(fg) : std::string{};
    const auto globalExcluded = hotkeyMgr.getGlobalExcludedApps();
    const bool fgExcludedGlobally = fg && !fgProcName.empty() && tools3000::core::HotkeyManager::isProcessExcluded(fgProcName, globalExcluded, {});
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
        g_foregroundGloballyExcluded.exchange(fgExcludedGlobally, std::memory_order_acq_rel);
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
    if ((suspendHotkeysByFullscreen && !wasFullscreenSuspended) ||
        (fgExcludedGlobally && !prevGloballyExcluded)) {
        tools3000::keyboard_remapper::KeyboardRemapper::instance().resetRuntimeState();
        tools3000::keyboard_remapper::MouseRemapper::instance().resetRuntimeState();
    }

    const bool remoteActive = tools3000::core::RemoteMasterEngine::instance().isRemoteForeground() ||
                              tools3000::core::KeyboardHook::instance().isRemoteSuspended();
    // 窗口管理在明确识别的游戏全屏（或 StrictAll）、全域免打扰黑名单命中及远程桌面时静音，
    // 不因未知无边框全屏办公窗或手势全屏绕过误静默 Alt+Tab
    tools3000::core::WindowKitController::instance().syncMutedFlags(suspendWindowKit, remoteActive);

    auto& mouseHook = tools3000::core::MouseHook::instance();
    if (mouseHook.isFullscreenSuspended() != suspendGestures) {
        mouseHook.setFullscreenSuspended(suspendGestures);
        if (suspendGestures) {
            tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
        }
    }

    tools3000::ui::SpotlightOverlay::instance().refreshFullscreenBypassState(fg);
}

std::string jsonStringOr(const nlohmann::json& obj, const char* key, std::string fallback = {}) {
    if (!obj.is_object()) return fallback;
    const auto it = obj.find(key);
    if (it == obj.end() || !it->is_string()) return fallback;
    return it->get<std::string>();
}

int jsonIntOr(const nlohmann::json& obj, const char* key, int fallback = 0) {
    if (!obj.is_object()) return fallback;
    const auto it = obj.find(key);
    if (it == obj.end() || !it->is_number()) return fallback;
    return it->get<int>();
}

bool jsonBoolOr(const nlohmann::json& obj, const char* key, bool fallback = false) {
    if (!obj.is_object()) return fallback;
    const auto it = obj.find(key);
    if (it == obj.end() || !it->is_boolean()) return fallback;
    return it->get<bool>();
}

std::string trimAsciiWhitespace(std::string_view s) {
    size_t start = 0;
    while (start < s.size() && std::isspace(static_cast<unsigned char>(s[start]))) {
        ++start;
    }
    size_t end = s.size();
    while (end > start && std::isspace(static_cast<unsigned char>(s[end - 1]))) {
        --end;
    }
    return std::string(s.substr(start, end - start));
}

bool isTranslateInPlacePresetId(std::string_view id) noexcept {
    return id == "preset.translate_replace" || id == "preset.translate_inplace";
}

constexpr const char* kWorkflowHotkeyPrefix = "Workflow: ";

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

void releaseHostHotkeysAndMessageWindow(HWND& msgHwnd) {
    tools3000::core::LuaEngine::instance().shutdown();
    tools3000::core::HotkeyManager::instance().shutdown();
    if (msgHwnd && IsWindow(msgHwnd)) {
        DestroyWindow(msgHwnd);
    }
    msgHwnd = nullptr;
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
        if (tools3000::core::KeyboardHook::instance().isAnyCaptureOverlayVisible()) {
            return;
        }
        syncForegroundFullscreenState(true);
    });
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

void releaseSingleInstanceMutex() {
    if (!g_singleInstanceMutex) return;
    tools3000::core::CrashSessionTracker::markCleanShutdownIfArmed();
    ReleaseMutex(g_singleInstanceMutex);
    CloseHandle(g_singleInstanceMutex);
    g_singleInstanceMutex = nullptr;
}

HANDLE createSingleInstanceMutex() {
    HANDLE token = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return nullptr;

    DWORD tokenBytes = 0;
    GetTokenInformation(token, TokenUser, nullptr, 0, &tokenBytes);
    if (tokenBytes == 0) {
        const DWORD error = GetLastError();
        CloseHandle(token);
        SetLastError(error);
        return nullptr;
    }

    std::vector<std::byte> tokenBuffer(tokenBytes);
    if (!GetTokenInformation(token, TokenUser, tokenBuffer.data(), tokenBytes,
                             &tokenBytes)) {
        const DWORD error = GetLastError();
        CloseHandle(token);
        SetLastError(error);
        return nullptr;
    }
    CloseHandle(token);

    const auto* tokenUser = reinterpret_cast<const TOKEN_USER*>(tokenBuffer.data());
    LPWSTR sidText = nullptr;
    if (!ConvertSidToStringSidW(tokenUser->User.Sid, &sidText) || !sidText) {
        return nullptr;
    }

    // The explicit user ACE lets a standard-token successor synchronize with
    // a mutex created by the same user's elevated token. SYSTEM and local
    // administrators retain recovery access; unrelated users receive none.
    // An explicit medium integrity label prevents low-integrity processes from
    // acquiring and indefinitely holding the application hand-off barrier.
    const std::wstring sddl =
        L"D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00100001;;;" +
        std::wstring(sidText) + L")S:(ML;;NW;;;ME)";
    LocalFree(sidText);

    PSECURITY_DESCRIPTOR descriptor = nullptr;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.c_str(), SDDL_REVISION_1, &descriptor, nullptr)) {
        return nullptr;
    }

    SECURITY_ATTRIBUTES security{sizeof(security), descriptor, FALSE};
    // CreateMutexW requests MUTEX_ALL_ACCESS when the object already exists.
    // Request only the rights required by the wait/release protocol so the
    // restricted same-user ACE is sufficient across integrity levels.
    // 会话级单实例互斥体（Local\）：同一桌面会话内保持严格单实例并支持 UAC 提权交接，
    // 在 Windows Server 多管理员并发登录（Console + 多个 RDP 会话）时允许各会话独立并行运行。
    const std::wstring mutexName = tools3000::core::SessionIsolation::buildSingleInstanceMutexName(
        hasCommandLineFlag(L"--lifecycle-test-instance"), GetCurrentProcessId());
    (void)MUTEX_NAME;
    HANDLE mutex = CreateMutexExW(
        &security, mutexName.c_str(), 0, SYNCHRONIZE | MUTEX_MODIFY_STATE);
    const DWORD error = GetLastError();
    LocalFree(descriptor);
    SetLastError(error);
    return mutex;
}

HWND findGpuiWindowByTitle(const wchar_t* title) {
    if (!title || title[0] == L'\0') return nullptr;
    const DWORD gpuiPid = tools3000::ui::NativeUiHostClient::gpuiInstance().hostPid();
    HWND fallback = nullptr;
    HWND cur = nullptr;
    while ((cur = FindWindowExW(nullptr, cur, nullptr, title)) != nullptr) {
        DWORD pid = 0;
        GetWindowThreadProcessId(cur, &pid);
        if (gpuiPid != 0 && pid == gpuiPid) {
            return cur;
        }
        if (!fallback && pid != 0) {
            HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
            if (hProc) {
                wchar_t imgBuf[MAX_PATH]{};
                DWORD sz = static_cast<DWORD>(std::size(imgBuf));
                if (QueryFullProcessImageNameW(hProc, 0, imgBuf, &sz)) {
                    const std::wstring exeName = std::filesystem::path(imgBuf).filename().wstring();
                    if (_wcsicmp(exeName.c_str(), tools3000::ui::kGpuiHostExeName) == 0) {
                        fallback = cur;
                    }
                }
                CloseHandle(hProc);
            }
        }
    }
    return fallback;
}

HWND findGpuiSettingsWindow() {
    return findGpuiWindowByTitle(L"Tools3000 设置中心");
}

HWND findGpuiSearchWindow() {
    const HWND cached = tools3000::ui::QuickLookWindow::instance().gpuiSearchHwnd();
    if (cached && IsWindow(cached)) {
        return cached;
    }
    return findGpuiWindowByTitle(L"Tools3000 搜索");
}

std::wstring buildRestartParameters(bool includeWindowPos) {
    std::wstring params = L"--restart-pid=" + std::to_wstring(GetCurrentProcessId());
    if (hasCommandLineFlag(L"--silent") || hasCommandLineFlag(L"--autostart")) {
        params += L" --silent";
    }
    if (!includeWindowPos) return params;

    HWND settingsHwnd = findGpuiSettingsWindow();
    if (settingsHwnd && IsWindow(settingsHwnd) && IsWindowVisible(settingsHwnd)) {
        RECT rc{};
        if (GetWindowRect(settingsHwnd, &rc)) {
            params += L" --window-pos=" + std::to_wstring(rc.left) + L"," +
                      std::to_wstring(rc.top) + L"," +
                      std::to_wstring(rc.right - rc.left) + L"," +
                      std::to_wstring(rc.bottom - rc.top);
        }
    }
    return params;
}

bool launchElevatedSuccessor(bool includeWindowPos) {
    const std::filesystem::path exePathObj = tools3000::core::WinUtils::getExePath();
    if (exePathObj.empty()) return false;
    const std::wstring exePath = exePathObj.wstring();
    const std::wstring dirStr = exePathObj.parent_path().wstring();
    const std::wstring params = buildRestartParameters(includeWindowPos);

    SHELLEXECUTEINFOW sei{};
    sei.cbSize = sizeof(sei);
    sei.fMask = SEE_MASK_NOCLOSEPROCESS;
    sei.lpVerb = L"runas";
    sei.lpFile = exePath.c_str();
    sei.lpParameters = params.c_str();
    sei.lpDirectory = dirStr.c_str();
    sei.nShow = SW_SHOWNORMAL;
    if (!ShellExecuteExW(&sei)) {
        return false;
    }
    if (sei.hProcess) CloseHandle(sei.hProcess);
    return true;
}

bool launchSameIntegritySuccessor(bool includeWindowPos) {
    const std::filesystem::path exePathObj = tools3000::core::WinUtils::getExePath();
    if (exePathObj.empty()) return false;
    const std::wstring exePath = exePathObj.wstring();
    const std::wstring dirStr = exePathObj.parent_path().wstring();

    std::wstring commandLine = L"\"";
    commandLine += exePath;
    commandLine += L"\" ";
    commandLine += buildRestartParameters(includeWindowPos);

    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION process{};
    if (!CreateProcessW(exePath.c_str(), commandLine.data(), nullptr, nullptr, FALSE, 0,
                        nullptr, dirStr.c_str(), &startup, &process)) {
        return false;
    }
    CloseHandle(process.hProcess);
    CloseHandle(process.hThread);
    return true;
}

bool launchUnelevatedSuccessor(bool includeWindowPos) {
    const std::filesystem::path exePathObj = tools3000::core::WinUtils::getExePath();
    if (exePathObj.empty()) return false;
    const std::wstring exePath = exePathObj.wstring();
    const std::wstring dirStr = exePathObj.parent_path().wstring();

    // IPC may arrive on the main STA apartment or on a worker thread. Make the
    // launcher correct in both cases.
    const HRESULT comResult = CoInitializeEx(
        nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    const bool uninitializeCom = SUCCEEDED(comResult);
    if (FAILED(comResult) && comResult != RPC_E_CHANGED_MODE) {
        SetLastError(HRESULT_CODE(comResult));
        return false;
    }

    IShellDispatch2* shell = nullptr;
    const HRESULT createResult = CoCreateInstance(
        CLSID_Shell, nullptr, CLSCTX_LOCAL_SERVER, IID_PPV_ARGS(&shell));
    if (FAILED(createResult) || !shell) {
        if (uninitializeCom) CoUninitialize();
        SetLastError(HRESULT_CODE(createResult));
        return false;
    }

    VARIANT arguments{};
    VARIANT directory{};
    VARIANT operation{};
    VARIANT show{};
    VariantInit(&arguments);
    VariantInit(&directory);
    VariantInit(&operation);
    VariantInit(&show);
    arguments.vt = VT_BSTR;
    arguments.bstrVal = SysAllocString(buildRestartParameters(includeWindowPos).c_str());
    directory.vt = VT_BSTR;
    directory.bstrVal = SysAllocString(dirStr.c_str());
    show.vt = VT_I4;
    show.lVal = SW_SHOWNORMAL;
    const BSTR executable = SysAllocString(exePath.c_str());
    const HRESULT launchResult = executable && arguments.bstrVal && directory.bstrVal
        ? shell->ShellExecute(executable, arguments, directory, operation, show)
        : E_OUTOFMEMORY;
    if (executable) SysFreeString(executable);
    VariantClear(&arguments);
    VariantClear(&directory);
    shell->Release();
    if (uninitializeCom) CoUninitialize();
    if (FAILED(launchResult)) SetLastError(HRESULT_CODE(launchResult));
    return SUCCEEDED(launchResult);
}

// ── 短命隔离子进程多图选择器 (--worker=multi-image-dialog)，彻底杜绝主进程加载 Shell 扩展 / CLR ──
int runMultiImageDialogWorkerFromJobFile(const std::filesystem::path& jobFilePath) {
    std::ifstream ifs(jobFilePath, std::ios::binary);
    if (!ifs) return 1;
    const std::string raw((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    ifs.close();

    const nlohmann::json req = nlohmann::json::parse(raw, nullptr, false);
    if (!req.is_object()) return 1;

    const std::filesystem::path resultPath =
        tools3000::core::WinUtils::utf8ToPath(req.value("resultPath", std::string{}));
    if (resultPath.empty()) return 1;

    const std::wstring title =
        tools3000::core::WinUtils::utf8ToWstring(req.value("title", std::string{}));
    const std::wstring filterLabel =
        tools3000::core::WinUtils::utf8ToWstring(req.value("filterLabel", std::string{"Images (*.png;*.jpg;*.jpeg;*.webp)"}));
    const std::wstring filterPattern =
        tools3000::core::WinUtils::utf8ToWstring(req.value("filterPattern", std::string{"*.png;*.jpg;*.jpeg;*.webp"}));
    const size_t maxCount = std::clamp<size_t>(req.value("maxCount", static_cast<size_t>(5)), 1u, 10u);

    nlohmann::json out = {
        {"accepted", false},
        {"cancelled", false},
        {"paths", nlohmann::json::array()}
    };

    // 隐形锚点窗定位在当前光标所在显示器中心，保证对话框前置不藏背
    POINT cursorPt{};
    GetCursorPos(&cursorPt);
    int anchorX = CW_USEDEFAULT;
    int anchorY = CW_USEDEFAULT;
    if (HMONITOR hMon = MonitorFromPoint(cursorPt, MONITOR_DEFAULTTONEAREST)) {
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        if (GetMonitorInfoW(hMon, &mi)) {
            anchorX = mi.rcWork.left + (mi.rcWork.right - mi.rcWork.left) / 2;
            anchorY = mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top) / 2;
        }
    }
    AllowSetForegroundWindow(GetCurrentProcessId());
    HWND anchorHwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW, L"STATIC", L"", WS_POPUP,
        anchorX, anchorY, 1, 1,
        nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);

    IFileOpenDialog* dialog = nullptr;
    if (SUCCEEDED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&dialog))) && dialog) {
        DWORD fos = 0;
        if (SUCCEEDED(dialog->GetOptions(&fos))) {
            fos |= FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT |
                   FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT;
            dialog->SetOptions(fos);
        }
        if (!title.empty()) {
            dialog->SetTitle(title.c_str());
        }
        const COMDLG_FILTERSPEC filters[] = {
            {filterLabel.c_str(), filterPattern.c_str()},
        };
        dialog->SetFileTypes(1u, filters);
        dialog->SetFileTypeIndex(1u);

        const HRESULT showHr = dialog->Show(anchorHwnd);
        if (showHr == HRESULT_FROM_WIN32(ERROR_CANCELLED)) {
            out["cancelled"] = true;
        } else if (SUCCEEDED(showHr)) {
            IShellItemArray* items = nullptr;
            if (SUCCEEDED(dialog->GetResults(&items)) && items) {
                DWORD count = 0;
                if (SUCCEEDED(items->GetCount(&count))) {
                    const DWORD limit = (std::min)(count, static_cast<DWORD>(maxCount));
                    for (DWORD i = 0; i < limit; ++i) {
                        IShellItem* item = nullptr;
                        if (SUCCEEDED(items->GetItemAt(i, &item)) && item) {
                            PWSTR rawPath = nullptr;
                            if (SUCCEEDED(item->GetDisplayName(SIGDN_FILESYSPATH, &rawPath)) && rawPath) {
                                out["paths"].push_back(tools3000::core::WinUtils::wstringToUtf8(rawPath));
                                CoTaskMemFree(rawPath);
                            }
                            item->Release();
                        }
                    }
                }
                items->Release();
            }
            out["accepted"] = !out["paths"].empty();
        }
        dialog->Release();
    }

    if (anchorHwnd && IsWindow(anchorHwnd)) {
        DestroyWindow(anchorHwnd);
    }

    (void)tools3000::core::WinUtils::atomicWriteFileWithFlush(
        resultPath.wstring(),
        out.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace));
    return 0;
}

struct MultiImagePickOutcome {
    bool accepted = false;
    bool cancelled = false;
    std::vector<std::filesystem::path> paths;
};

MultiImagePickOutcome pickFeedbackImageFilesOutOfProcess(size_t maxCount) {
    MultiImagePickOutcome outcome{};
    const bool isZh = tools3000::core::isUiLanguageChinese();
    const std::wstring title = isZh
        ? L"选择要附加的截图文件（最多 5 张）"
        : L"Select Screenshot Images (Up to 5)";
    const std::wstring filterLabel = isZh
        ? L"图片文件 (*.png;*.jpg;*.jpeg;*.webp)"
        : L"Image Files (*.png;*.jpg;*.jpeg;*.webp)";

    const std::filesystem::path exePath = tools3000::core::WinUtils::getExePath();
    const std::wstring exeNameLower = tools3000::core::WinUtils::toLower(exePath.filename().wstring());
    if (exeNameLower == L"tools3000.exe") {
        static std::atomic<uint64_t> s_multiImgJobSeq{1};
        std::error_code ec;
        const std::filesystem::path tempDir = tools3000::core::WinUtils::getAppDataDirectory() / L"temp";
        std::filesystem::create_directories(tempDir, ec);
        const std::wstring stem = L"t3k_multi_img_" + std::to_wstring(GetCurrentProcessId()) +
                                  L"_" + std::to_wstring(s_multiImgJobSeq.fetch_add(1, std::memory_order_relaxed));
        const std::filesystem::path jobPath = tempDir / (stem + L".job.json");
        const std::filesystem::path resPath = tempDir / (stem + L".res.json");

        struct TempFileCleanup {
            std::filesystem::path p1;
            std::filesystem::path p2;
            ~TempFileCleanup() noexcept {
                std::error_code e;
                std::filesystem::remove(p1, e);
                std::filesystem::remove(p2, e);
            }
        } cleanup{jobPath, resPath};

        const nlohmann::json jobJson = {
            {"title", tools3000::core::WinUtils::wstringToUtf8(title)},
            {"filterLabel", tools3000::core::WinUtils::wstringToUtf8(filterLabel)},
            {"filterPattern", "*.png;*.jpg;*.jpeg;*.webp"},
            {"maxCount", maxCount},
            {"resultPath", tools3000::core::WinUtils::pathToUtf8(resPath)}
        };
        if (tools3000::core::WinUtils::atomicWriteFileWithFlush(
                jobPath.wstring(),
                jobJson.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace))) {
            std::wstring cmdLine = L"\"" + exePath.wstring() +
                                   L"\" --worker=multi-image-dialog --job=\"" + jobPath.wstring() + L"\"";
            STARTUPINFOW si{};
            si.cb = sizeof(si);
            PROCESS_INFORMATION pi{};
            std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
            cmdBuf.push_back(L'\0');
            if (CreateProcessW(exePath.c_str(), cmdBuf.data(), nullptr, nullptr, FALSE,
                               0, nullptr, nullptr, &si, &pi)) {
                (void)tools3000::core::WinUtils::assignProcessToCurrentJob(pi.hProcess);
                AllowSetForegroundWindow(pi.dwProcessId);
                constexpr DWORD kDialogTimeoutMs = 10u * 60u * 1000u;
                const DWORD waitRes = WaitForSingleObject(pi.hProcess, kDialogTimeoutMs);
                if (waitRes == WAIT_TIMEOUT) {
                    TerminateProcess(pi.hProcess, ERROR_TIMEOUT);
                }
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);

                std::ifstream rfs(resPath, std::ios::binary);
                if (rfs) {
                    const std::string resRaw((std::istreambuf_iterator<char>(rfs)), std::istreambuf_iterator<char>());
                    const nlohmann::json parsed = nlohmann::json::parse(resRaw, nullptr, false);
                    if (parsed.is_object()) {
                        outcome.accepted = parsed.value("accepted", false);
                        outcome.cancelled = parsed.value("cancelled", false);
                        if (parsed.contains("paths") && parsed["paths"].is_array()) {
                            for (const auto& el : parsed["paths"]) {
                                if (el.is_string() && !el.get_ref<const std::string&>().empty()) {
                                    outcome.paths.push_back(
                                        tools3000::core::WinUtils::utf8ToPath(el.get<std::string>()));
                                }
                            }
                        }
                        return outcome;
                    }
                }
            }
        }
    }

    // 极端兜底：仍严格走 OutOfProcessFileDialog 单选隔离通道，绝不在常驻主进程触发 CLR 污染
    tools3000::core::FileDialogRequest fallbackReq{};
    fallbackReq.mode = tools3000::core::FileDialogMode::OpenFile;
    fallbackReq.title = title;
    fallbackReq.filters = {{filterLabel, L"*.png;*.jpg;*.jpeg;*.webp"}};
    const auto fallbackRes = tools3000::core::OutOfProcessFileDialog::show(fallbackReq);
    outcome.accepted = fallbackRes.accepted && !fallbackRes.selectedPath.empty();
    outcome.cancelled = fallbackRes.cancelled || !outcome.accepted;
    if (outcome.accepted) {
        outcome.paths.push_back(fallbackRes.selectedPath);
    }
    return outcome;
}

}  // namespace

// ─────────────────────────────────────────────────────────────────────────────
// WinMain — 程序入口
// ─────────────────────────────────────────────────────────────────────────────
int WINAPI wWinMain(HINSTANCE hInstance, HINSTANCE /*hPrevInstance*/,
                    LPWSTR /*lpCmdLine*/, int /*nCmdShow*/) {
    if (const auto migRc = tools3000::ui::tryRunDataDirMigrationWorkerFromCmdLine(); migRc.has_value()) return *migRc;
    // 独立短命重型任务 Worker 子进程模式 (--worker=file-dialog|shell-action|shell-menu|preview-host|ocr|studio-export|record-encode|media-probe)
    // 跳过单实例互斥锁、全局钩子、托盘与主日志锁，由 OS 在退场后 100% 物理+虚拟双归零。
    if (const auto workerMode = commandLineStringValue(L"--worker="); workerMode.has_value() && !workerMode->empty()) {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        if (GetPriorityClass(GetCurrentProcess()) == HIGH_PRIORITY_CLASS) {
            SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
        }
        if (*workerMode == L"file-dialog") {
            // 系统 IFileOpenDialog / IFileSaveDialog 与第三方外壳扩展必须在 STA 套间执行
            const HRESULT staHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            int dlgExitCode = 1;
            if (const auto jobPath = commandLinePathValue(L"--job="); jobPath.has_value()) {
                dlgExitCode = tools3000::core::OutOfProcessFileDialog::runWorkerFromJobFile(*jobPath);
            }
            if (SUCCEEDED(staHr)) {
                CoUninitialize();
            }
            return dlgExitCode;
        }
        if (*workerMode == L"multi-image-dialog") {
            // 反馈多图文件多选短命隔离 STA 子进程，退出即 100% 清理 Shell 外壳扩展与 CLR
            const HRESULT staHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            int dlgExitCode = 1;
            if (const auto jobPath = commandLinePathValue(L"--job="); jobPath.has_value()) {
                dlgExitCode = runMultiImageDialogWorkerFromJobFile(*jobPath);
            }
            if (SUCCEEDED(staHr)) {
                CoUninitialize();
            }
            return dlgExitCode;
        }
        if (*workerMode == L"preview-host") {
            // 独立隔离 STA 子进程托管 Windows Shell IPreviewHandler (Office / WPS)，
            // 彻底防 COM 崩溃连坐主进程，进程退场由 OS 100% 回收内存与句柄。
            const HRESULT oleHr = OleInitialize(nullptr);
            int previewExitCode = 1;
            if (const auto jobPath = commandLinePathValue(L"--job="); jobPath.has_value()) {
                previewExitCode = tools3000::ui::runQuickLookPreviewHostWorker(*jobPath);
            }
            if (SUCCEEDED(oleHr)) {
                OleUninitialize();
            }
            return previewExitCode;
        }
        if (*workerMode == L"shell-action" || *workerMode == L"shell-worker" || *workerMode == L"shell-menu") {
            const auto jobPath = commandLinePathValue(L"--job=");
            return !jobPath ? 1 : ((*workerMode == L"shell-action" || *workerMode == L"shell-worker")
                ? tools3000::core::OutOfProcessShellWorker::runShellActionWorkerFromJobFile(*jobPath)
                : tools3000::core::OutOfProcessShellWorker::runShellMenuWorkerFromJobFile(*jobPath));
        }

        const HRESULT comHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        int exitCode = 1;

        wchar_t exePathBuf[MAX_PATH * 4]{};
        const DWORD exeLen = GetModuleFileNameW(nullptr, exePathBuf, static_cast<DWORD>(std::size(exePathBuf)));
        if (exeLen > 0 && exeLen < std::size(exePathBuf)) {
            const std::filesystem::path exeDir = std::filesystem::path(exePathBuf).parent_path();
            const std::filesystem::path pluginDll = exeDir / L"plugins" / L"Plugin_Capture.dll";
            // 与主进程 PluginManager 对齐：同时允许从 exeDir 与 plugins/ 目录解析便携版依赖 DLL
            SetDllDirectoryW(exeDir.c_str());
            HMODULE hPlugin = LoadLibraryExW(
                pluginDll.c_str(), nullptr,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
            if (!hPlugin) {
                hPlugin = LoadLibraryW(pluginDll.c_str());
            }
            if (hPlugin) {
                using RunWorkerFn = int (*)(int, const wchar_t* const*);
                auto* runFn = reinterpret_cast<RunWorkerFn>(
                    GetProcAddress(hPlugin, "Tools3000RunCaptureWorker"));
                if (runFn) {
                    int argc = 0;
                    LPWSTR* argv = CommandLineToArgvW(GetCommandLineW(), &argc);
                    if (argv && argc > 0) {
                        std::vector<const wchar_t*> constArgv(static_cast<size_t>(argc));
                        for (int i = 0; i < argc; ++i) constArgv[static_cast<size_t>(i)] = argv[i];
                        exitCode = runFn(argc, constArgv.data());
                        LocalFree(argv);
                    }
                }
                FreeLibrary(hPlugin);
            }
        }
        if (SUCCEEDED(comHr)) {
            CoUninitialize();
        }
        return exitCode;
    }

    // 提升进程优先级为 HIGH_PRIORITY_CLASS，确保在高负荷系统下鼠标手势与全局热键调度不被饿死
    SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);

    // 独立短命零常驻 File Locksmith 文件占用解锁弹窗 (--unlock "<path>" 或 --unlock=<path>)
    // 跳过单实例互斥锁、全局钩子与托盘，退出即由 OS 100% 归零全部物理与虚拟内存。
    {
        std::wstring unlockTarget;
        if (const auto inlineVal = commandLineStringValue(L"--unlock="); inlineVal.has_value() && !inlineVal->empty()) {
            unlockTarget = *inlineVal;
        } else {
            int argc = 0;
            LPWSTR* argv = CommandLineToArgvW(GetCommandLineW(), &argc);
            if (argv) {
                for (int i = 1; i + 1 < argc; ++i) {
                    if (_wcsicmp(argv[i], L"--unlock") == 0 && argv[i + 1] && argv[i + 1][0] != L'\0') {
                        unlockTarget = argv[i + 1];
                        break;
                    }
                }
                LocalFree(argv);
            }
        }
        if (!unlockTarget.empty()) {
            return tools3000::ui::runFileLocksmithWindow(hInstance, unlockTarget);
        }
    }

    // 快捷自启动注册/注销独立命令处理（专供安装包或运维脚本原子调用）
    if (hasCommandLineFlag(L"--register-autostart")) {
        CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        wchar_t exePath[MAX_PATH]{};
        GetModuleFileNameW(nullptr, exePath, MAX_PATH);
        tools3000::core::ConfigManager::instance().initialize(tools3000::core::WinUtils::getConfigDirectory());
        bool ok = tools3000::core::autostart::registerTaskCOM(exePath);
        tools3000::core::ConfigManager::instance().set("/general/autoStart", ok);
        tools3000::core::ConfigManager::instance().shutdown();
        tools3000::core::WinUtils::syncApplicationShortcuts();
        CoUninitialize();
        return ok ? 0 : 1;
    }
    if (hasCommandLineFlag(L"--unregister-autostart")) {
        tools3000::core::ConfigManager::instance().initialize(tools3000::core::WinUtils::getConfigDirectory());
        bool ok = tools3000::core::autostart::unregisterTaskCOM();
        tools3000::core::ConfigManager::instance().set("/general/autoStart", false);
        tools3000::core::ConfigManager::instance().shutdown();
        return ok ? 0 : 1;
    }
    if (hasCommandLineFlag(L"--update-shortcuts")) {
        CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        tools3000::core::WinUtils::syncApplicationShortcuts(true);
        CoUninitialize();
        return 0;
    }

    g_wmTaskbarCreated = RegisterWindowMessageW(L"TaskbarCreated");
    if (g_wmTaskbarCreated != 0) {
        ChangeWindowMessageFilter(g_wmTaskbarCreated, MSGFLT_ADD);
    }
    ChangeWindowMessageFilter(tools3000::tray::TrayIcon::WM_TRAYICON, MSGFLT_ADD);
    ChangeWindowMessageFilter(WM_TOOLS3000_SHOW_SETTINGS, MSGFLT_ADD);
    const UINT msgShowSettingsEarly = RegisterWindowMessageW(L"Tools3000_ShowSettings_Broadcast");
    if (msgShowSettingsEarly != 0) {
        ChangeWindowMessageFilter(msgShowSettingsEarly, MSGFLT_ADD);
    }
    const auto startupBeganAt = std::chrono::steady_clock::now();

    // ── 0b. 高分屏 (DPI) 感知 ─────────────────────────────────────────────
    tools3000::core::WinUtils::enableHighDpiSupport();

    // ── 1. 单实例检测 ────────────────────────────────────────────────────
    if (!checkSingleInstance()) {
        return 0;
    }

    // ── 2. COM 初始化与 Job Object 生命周期绑定 ──────────────────────────
    HRESULT hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (FAILED(hr)) {
        MessageBoxW(
            nullptr,
            tools3000::core::UiI18n::trWCstr(L"COM 初始化失败", L"Failed to initialize COM subsystem."),
            tools3000::core::UiI18n::trWCstr(L"Tools3000 错误", L"Tools3000 Error"),
            MB_OK | MB_ICONERROR | tools3000::core::resolveMessageBoxRtlFlags());
        releaseSingleInstanceMutex();
        return 1;
    }

    // 显式声明全局 Application User Model ID (AUMID)，确保 Windows 10/11 任务栏与快捷方式精准绑定
    SetCurrentProcessExplicitAppUserModelID(L"Yy1.Tools3000");
    // 声明主控宿主关机层级 (0x280, SHUTDOWN_NORETRY)：晚于子 UI 进程 (0x300) 收到系统关机广播，绝不重复重试阻塞
    tools3000::core::ProcessShutdownCoordinator::applyProcessShutdownPriority(
        tools3000::core::ProcessShutdownCoordinator::kHostShutdownLevel);

    // 同步桌面与开始菜单快捷方式 AUMID 属性，消除旧版快捷方式与图标缓存断层
    tools3000::core::WinUtils::syncApplicationShortcuts();

    // 自动检测并平滑迁移历史老自启动任务计划与注册表 (\Tools3000\ -> \Tools3000\)
    wchar_t runningExePath[MAX_PATH]{};
    GetModuleFileNameW(nullptr, runningExePath, MAX_PATH);
    tools3000::core::autostart::migrateLegacyTasksCOM(runningExePath);

    // 绑定当前进程树至 Job Object (带 KILL_ON_JOB_CLOSE 死亡绑定)
    tools3000::core::WinUtils::getProcessJobObject();

    // ── 3. 崩溃处理器 ───────────────────────────────────────────────────
    auto dumpDir = tools3000::core::WinUtils::getAppDataDirectory() / L"crashdumps";
    tools3000::core::CrashHandler::install(dumpDir);

    // ── 4. 预先探测语言设置以使首行日志即刻生效 ──────────────────────────
    std::string startupLanguage = "auto";
    const auto cfgFile = tools3000::core::WinUtils::getConfigDirectory() / L"config.json";
    std::error_code ecCfg;
    if (std::filesystem::exists(cfgFile, ecCfg)) {
        try {
            std::ifstream cf(cfgFile);
            if (cf.is_open()) {
                nlohmann::json root = nlohmann::json::parse(cf, nullptr, false);
                if (!root.is_discarded() && root.contains("general") && root["general"].contains("language")) {
                    startupLanguage = root["general"]["language"].get<std::string>();
                }
            }
        } catch (const std::exception& ex) {
            OutputDebugStringA((std::string("[Tools3000 Startup] Failed to parse startup language: ") + ex.what() + "\n").c_str());
        } catch (...) {
            OutputDebugStringA("[Tools3000 Startup] Unknown exception occurred while parsing startup language\n");
        }
    }
    tools3000::core::UiI18n::setConfiguredLanguage(startupLanguage);
    tools3000::core::Logger::setLanguage(startupLanguage);

    // ── 4a. 上一会话异常退出哨兵与临终日志快照（必须在 Logger::initialize 冲刷旧日志前执行）──
    const auto sessionStartupReport = tools3000::core::CrashSessionTracker::onProcessStartup(
        tools3000::core::WinUtils::getAppDataDirectory() / L"crashes",
        tools3000::core::WinUtils::getLogDirectory() / L"tools3000.log",
        GetCurrentProcessId(),
        tools3000::version::string());
    tools3000::core::WinUtils::setPreviousSessionEndedUncleanly(sessionStartupReport.detectedUncleanShutdown);

    // ── 4b. 日志系统初始化 ──────────────────────────────────────────────
    tools3000::core::LoggerConfig logConfig;
    logConfig.logDir = tools3000::core::WinUtils::getLogDirectory();
    logConfig.enableConsole = false;
    tools3000::core::Logger::initialize(logConfig);

    tools3000::core::TraceId::Scope mainScope;
    LOG_INFO("========================================");
    LOG_INFO("Tools3000 v{} 启动", tools3000::version::string());
    LOG_INFO("Tools3000 process identity: pid={}, sessionId={}, elevated={}",
             GetCurrentProcessId(),
             tools3000::core::SessionIsolation::currentSessionId(),
             tools3000::core::WinUtils::isCurrentProcessElevated());
    if (sessionStartupReport.detectedUncleanShutdown) {
        LOG_WARN("CrashSessionTracker: previous session ended uncleanly (prevPid={}, prevVersion={}, snapshotWritten={}, bytes={}, lines={})",
                 sessionStartupReport.previousPid,
                 sessionStartupReport.previousVersion,
                 sessionStartupReport.snapshotWritten,
                 sessionStartupReport.snapshotBytes,
                 sessionStartupReport.snapshotLines);
    }
    LOG_INFO("========================================");

    // ── 5a. 性能监控启动 ─────────────────────────────────────────────
    tools3000::core::PerformanceMonitor::instance().start();

    // ── 5. 配置管理器 ───────────────────────────────────────────────────
    if (!tools3000::core::ConfigManager::instance().initialize(
            tools3000::core::WinUtils::getConfigDirectory())) {
        LOG_ERROR("配置管理器初始化失败，应用无法安全启动");
        tools3000::core::PerformanceMonitor::instance().stop();
        tools3000::core::Logger::shutdown();
        releaseSingleInstanceMutex();
        CoUninitialize();
        return 1;
    }

    // 同步 Win32 原生弹出菜单 (CreatePopupMenu / uxtheme) 明暗主题模式，消除深色下惨白右键菜单
    tools3000::core::WinUtils::applyNativeMenuTheme();

    // 历史英文兜底用户自动平滑升级：未显式锁定英语且系统语种现已受支持时切回跟随系统 ("auto")
    tools3000::core::UiI18n::migrateFallbackEnglishPreferenceIfApplicable();

    // 同步用户语言设置与日志保留天数到原生多语言目录与日志系统 (0 锁动态切换)
    const std::string configuredLanguage =
        tools3000::core::ConfigManager::instance().get<std::string>("/general/language", "auto");
    tools3000::core::UiI18n::setConfiguredLanguage(configuredLanguage);
    tools3000::core::Logger::setLanguage(configuredLanguage);
    tools3000::core::Logger::setRetentionDays(
        tools3000::core::ConfigManager::instance().get<uint32_t>("/general/logRetentionDays", 7)
    );
    {
        const std::string configuredLogLevel =
            tools3000::core::ConfigManager::instance().get<std::string>(
                "/general/logLevel", tools3000::core::Logger::kDefaultLogLevel);
        if (configuredLogLevel == "trace") {
            tools3000::core::Logger::setLevel(spdlog::level::trace);
        } else if (configuredLogLevel == "debug") {
            tools3000::core::Logger::setLevel(spdlog::level::debug);
        } else if (configuredLogLevel == "warn") {
            tools3000::core::Logger::setLevel(spdlog::level::warn);
        } else if (configuredLogLevel == "error") {
            tools3000::core::Logger::setLevel(spdlog::level::err);
        } else {
            tools3000::core::Logger::setLevel(spdlog::level::info);
        }
    }

    // ── 5b. 检测并应用安装器生成的初始模块开关 (initial_modules.json) ──
    const auto initialModulesPath = tools3000::core::WinUtils::getExeDirectory() / L"initial_modules.json";
    std::error_code ecInit;
    if (std::filesystem::exists(initialModulesPath, ecInit)) {
        try {
            std::ifstream initFile(initialModulesPath, std::ios::binary);
            if (initFile.is_open()) {
                const std::string rawContent(
                    (std::istreambuf_iterator<char>(initFile)),
                    std::istreambuf_iterator<char>());
                initFile.close();

                std::error_code ecMeta;
                const auto writeTicks = std::filesystem::last_write_time(initialModulesPath, ecMeta)
                                            .time_since_epoch()
                                            .count();
                const uLong contentCrc = crc32(
                    crc32(0L, Z_NULL, 0),
                    reinterpret_cast<const Bytef*>(rawContent.data()),
                    static_cast<uInt>(rawContent.size()));
                const std::string stamp = std::to_string(writeTicks) + ":" +
                                          std::to_string(rawContent.size()) + ":" +
                                          std::to_string(contentCrc);
                const std::string appliedStamp =
                    tools3000::core::ConfigManager::instance().get<std::string>(
                        "/general/appliedInitialModulesStamp", "");

                if (stamp != appliedStamp) {
                    nlohmann::json patch = nlohmann::json::parse(rawContent, nullptr, false);
                    if (!patch.is_discarded() && patch.is_object()) {
                        const bool forceOverwrite = patch.value("_forceOverwrite", false);
                        patch.erase("_forceOverwrite");
                        auto& cfgMgr = tools3000::core::ConfigManager::instance();
                        const bool hasMatureUserConfig =
                            cfgMgr.has("/plugins") || cfgMgr.has("/hotkeys") ||
                            cfgMgr.has("/general/language") || cfgMgr.has("/general/appliedInitialModulesStamp");
                        if (hasMatureUserConfig && !forceOverwrite) {
                            LOG_INFO("InitialModules: existing user configuration detected; skipping initial_modules.json to preserve user modules and hotkeys");
                        } else {
                            const bool picasaEnabledByInstaller =
                                (patch.contains("plugins") && patch["plugins"].is_object() &&
                                 patch["plugins"].contains("picasa_viewer") &&
                                 patch["plugins"]["picasa_viewer"].is_object() &&
                                 patch["plugins"]["picasa_viewer"].value("enabled", false)) ||
                                (patch.contains("picasa_viewer") && patch["picasa_viewer"].is_object() &&
                                 patch["picasa_viewer"].value("enabled", false));
                            patch["general"]["appliedInitialModulesStamp"] = stamp;
                            cfgMgr.mergePatch(patch);
                            cfgMgr.flush();
                            LOG_INFO("成功从安装包初始配置同步模块开关并写入当前用户配置");

                            if (picasaEnabledByInstaller) {
                                // 若安装器已通过 runasoriginaluser 完成当前用户关联注册，则跳过二次重复调用
                                HKEY hCheckKey = nullptr;
                                const bool alreadyRegistered =
                                    (RegOpenKeyExW(
                                         HKEY_CURRENT_USER,
                                         L"Software\\Tools3000\\PicasaViewer\\Capabilities\\FileAssociations",
                                         0, KEY_READ, &hCheckKey) == ERROR_SUCCESS);
                                if (hCheckKey) {
                                    RegCloseKey(hCheckKey);
                                }
                                if (!alreadyRegistered) {
                                    const auto viewerExe =
                                        tools3000::core::WinUtils::getExeDirectory() / L"Tools3000_Picasa_Viewer.exe";
                                    const DWORD attrs = GetFileAttributesW(viewerExe.c_str());
                                    const bool safeBinary =
                                        attrs != INVALID_FILE_ATTRIBUTES &&
                                        (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0 &&
                                        (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0;
                                    if (safeBinary) {
                                        std::wstring cmdLine = L"\"" + viewerExe.wstring() + L"\" --register-silent";
                                        STARTUPINFOW si{};
                                        si.cb = sizeof(si);
                                        PROCESS_INFORMATION pi{};
                                        if (CreateProcessW(
                                                viewerExe.c_str(), cmdLine.data(), nullptr, nullptr, FALSE,
                                                CREATE_NO_WINDOW, nullptr, viewerExe.parent_path().c_str(), &si, &pi)) {
                                            CloseHandle(pi.hThread);
                                            CloseHandle(pi.hProcess);
                                            LOG_INFO("安装器初始配置已启用 Picasa 图片查看器，正在后台自动关联全部支持的图片格式");
                                        } else {
                                            LOG_WARN("安装器初始配置触发 Picasa 图片查看器自动关联失败: error={}",
                                                     GetLastError());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            std::filesystem::remove(initialModulesPath, ecInit);
        } catch (const std::exception& e) {
            LOG_ERROR("解析或应用 initial_modules.json 失败: {}", e.what());
        }
    }

    const bool elevateSuppressed = hasCommandLineFlag(L"--no-elevate") ||
        commandLinePathValue(L"--performance-baseline-output=").has_value();
    if (tools3000::core::shouldAutoElevateOnStartup(
            tools3000::core::ConfigManager::instance().get<bool>("/general/runAsAdmin", true),
            tools3000::core::WinUtils::isCurrentProcessElevated(),
            elevateSuppressed)) {
        if (launchElevatedSuccessor(false)) {
            LOG_INFO("已按设置拉起管理员实例，当前进程退出");
            tools3000::core::ConfigManager::instance().shutdown();
            tools3000::core::PerformanceMonitor::instance().stop();
            tools3000::core::Logger::shutdown();
            releaseSingleInstanceMutex();
            CoUninitialize();
            return 0;
        }
        LOG_WARN("自动提权被取消或失败，以普通权限继续运行");
    }

    // ── 6. 创建隐藏消息窗口 ─────────────────────────────────────────────
    HWND hwndMessage = createMessageWindow(hInstance);
    if (!hwndMessage) {
        LOG_ERROR("无法创建消息窗口");
        tools3000::core::ConfigManager::instance().shutdown();
        tools3000::core::PerformanceMonitor::instance().stop();
        tools3000::core::Logger::shutdown();
        releaseSingleInstanceMutex();
        CoUninitialize();
        return 1;
    }
    tools3000::core::MainThreadDispatcher::instance().initialize(hwndMessage);
    WTSRegisterSessionNotification(hwndMessage, NOTIFY_FOR_THIS_SESSION);
    g_powerNotify = RegisterSuspendResumeNotification(hwndMessage, DEVICE_NOTIFY_WINDOW_HANDLE);
    g_displayPowerNotify = RegisterPowerSettingNotification(hwndMessage, &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);

    // ── 7. 初始化其他子系统 ──────────────────────────────────────────────
    const auto cliLaunchWorkspace = extractLaunchWorkspaceArg();
    const auto cliPinImage = extractCliNamedArg(L"--pin-image");
    const auto cliOcrImage = extractCliNamedArg(L"--ocr-image");
    const auto cliShellAction = tools3000::ui::extractCliShellActionArg(extractCliNamedArg);
    const auto cliOpenSettings = extractCliNamedArg(L"--open-settings");
    const bool silentStart = hasCommandLineFlag(L"--silent") ||
                             hasCommandLineFlag(L"--autostart") ||
                             cliLaunchWorkspace.has_value() ||
                             cliPinImage.has_value() ||
                             cliOcrImage.has_value() ||
                             cliShellAction.has_value();
    initializeSubsystems(hwndMessage);
    if (cliShellAction.has_value()) {
        const std::string actionCopy = cliShellAction->first;
        const std::wstring targetCopy = cliShellAction->second;
        tools3000::core::MainThreadDispatcher::instance().postDeferred([actionCopy, targetCopy]() {
            tools3000::ui::dispatchShellContextAction(actionCopy, targetCopy);
        });
    }
    if (cliLaunchWorkspace.has_value() && !cliLaunchWorkspace->empty()) {
        const std::string wsIdUtf8 = tools3000::core::WinUtils::wstringToUtf8(*cliLaunchWorkspace);
        tools3000::core::MainThreadDispatcher::instance().post([wsIdUtf8]() {
            tools3000::core::WindowKitController::instance().launchWorkspaceById(wsIdUtf8);
        });
    }
    if (cliPinImage.has_value() && !cliPinImage->empty()) {
        const std::string imgPathUtf8 = tools3000::core::WinUtils::wstringToUtf8(*cliPinImage);
        tools3000::core::MainThreadDispatcher::instance().post([imgPathUtf8]() {
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionPinImageFileEvent{imgPathUtf8, false, false, false});
        });
    }
    if (cliOcrImage.has_value() && !cliOcrImage->empty()) {
        const std::string imgPathUtf8 = tools3000::core::WinUtils::wstringToUtf8(*cliOcrImage);
        tools3000::core::MainThreadDispatcher::instance().post([imgPathUtf8]() {
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionPinImageFileEvent{imgPathUtf8, false, false, true});
        });
    }
    if (cliOpenSettings.has_value() && !cliOpenSettings->empty()) {
        const std::string pageUtf8 = tools3000::core::WinUtils::wstringToUtf8(*cliOpenSettings);
        tools3000::core::MainThreadDispatcher::instance().postDeferred([pageUtf8]() {
            tools3000::core::MessageBridge::instance().pushEvent("settings:navigate", {
                {"page", pageUtf8}
            });
        });
    }
    tools3000::core::PerformanceMonitor::instance().recordLatency(
        "startup.core",
        std::chrono::duration<double, std::milli>(
            std::chrono::steady_clock::now() - startupBeganAt).count());

    // Dedicated benchmark commands never synthesize input into an existing
    // user session. Cold-start exits immediately after normal initialization;
    // search-first-open owns only this freshly launched process and records
    // search.hostShow latency around the GPUI search host launch path.
    if (const auto output = commandLinePathValue(L"--performance-baseline-output=")) {
        const auto scenario = commandLineStringValue(L"--performance-baseline-scenario=");
        if (!scenario) {
            writePerformanceBaselineSnapshot(*output);
            PostQuitMessage(0);
        } else if (_wcsicmp(scenario->c_str(), L"search-first-open") == 0) {
            g_performanceScenarioOutput = *output;
            const auto showBeganAt = std::chrono::steady_clock::now();
            showSearchWindowForActiveEngine("", false);
            tools3000::core::PerformanceMonitor::instance().recordLatency(
                "search.hostShow",
                std::chrono::duration<double, std::milli>(
                    std::chrono::steady_clock::now() - showBeganAt).count());
            // Keep the surface visible for one short message-pump turn so real
            // GPUI host show work completes, then cleanly hide and exit.
            SetTimer(hwndMessage, TIMER_ID_PERFORMANCE_BASELINE, 250, nullptr);
        } else {
            LOG_ERROR("Unknown performance baseline scenario: {}",
                      tools3000::core::WinUtils::wstringToUtf8(*scenario));
            PostQuitMessage(1);
        }
    }

    // 用户主动启动时直接呈现设置；开机自启动使用 --silent 静默驻留托盘。
    if (!silentStart) {
        showSettingsWindow();
        // 仅用户主动启动时反馈成功；登录自启动的 --silent 必须真正安静。
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ShowToastEvent{
                tools3000::core::trWCstr(L"Tools3000 已启动", L"Tools3000 started")});
    }

    LOG_INFO("程序启动完成，进入消息循环");

    // ── 8. 消息循环 ──────────────────────────────────────────────────────
    MSG msg{};
    int messageResult = 0;
    while ((messageResult = GetMessageW(&msg, nullptr, 0, 0)) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    if (messageResult == -1) LOG_ERROR("消息循环失败, error={}", GetLastError());

    // ── 9. 清理与退出 ────────────────────────────────────────────────────
    LOG_INFO("收到退出消息，准备清理");
    const int finalExitCode = (messageResult == -1) ? 1 : static_cast<int>(msg.wParam);
    // 顶层退场熔断守卫：正常关闭仅需 ~200ms；若任意插件/COM 在卸载期间意外死锁超过 8000ms，强制终结避免永久驻留锁文件。
    std::thread([finalExitCode]() {
        Sleep(8000);
        TerminateProcess(GetCurrentProcess(), static_cast<UINT>(finalExitCode));
    }).detach();

    shutdownSubsystems();
    releaseHostHotkeysAndMessageWindow(hwndMessage);
    releaseSingleInstanceMutex();

    // 防僵尸终结退场：
    // 此时 shutdownSubsystems()、releaseHostHotkeysAndMessageWindow()、releaseSingleInstanceMutex()
    // 及 CoUninitialize() 均已 100% 完成所有配置落盘、云端备份、钩子卸载、单实例互斥体释放与日志刷盘。
    // Windows ExitProcess() 第一步会先终止所有后台线程（导致常规看门狗线程失效），随后单线程执行
    // LdrShutdownProcess / CRT 静态析构，若底层第三方 DLL 或 COM STA 残留锁竞争将留下单线程无窗口僵尸进程
    // 锁死安装目录。此处保留 CoUninitialize() 1200ms 熔断守护，并在 CoUninitialize() 返回后直接终结进程。
    std::thread([finalExitCode]() {
        Sleep(1200);
        TerminateProcess(GetCurrentProcess(), static_cast<UINT>(finalExitCode));
    }).detach();

    CoUninitialize();
    TerminateProcess(GetCurrentProcess(), static_cast<UINT>(finalExitCode));
    return finalExitCode;
}

// ─────────────────────────────────────────────────────────────────────────────
// 内部实现
// ─────────────────────────────────────────────────────────────────────────────

namespace {

struct ParsedCommandLine {
    std::vector<std::wstring> args;

    static const ParsedCommandLine& instance() {
        static ParsedCommandLine s_instance = [] {
            ParsedCommandLine res;
            int argc = 0;
            if (LPWSTR* argv = CommandLineToArgvW(GetCommandLineW(), &argc)) {
                res.args.reserve(argc);
                for (int i = 0; i < argc; ++i) {
                    res.args.emplace_back(argv[i]);
                }
                LocalFree(argv);
            }
            return res;
        }();
        return s_instance;
    }
};

} // namespace

bool parseWindowPos(int& x, int& y, int& w, int& h) {
    const auto& args = ParsedCommandLine::instance().args;
    for (size_t i = 1; i < args.size(); ++i) {
        if (args[i].rfind(L"--window-pos=", 0) == 0) {
            std::wstring val = args[i].substr(13);
            size_t p1 = val.find(L',');
            size_t p2 = (p1 != std::wstring::npos) ? val.find(L',', p1 + 1) : std::wstring::npos;
            size_t p3 = (p2 != std::wstring::npos) ? val.find(L',', p2 + 1) : std::wstring::npos;
            if (p1 != std::wstring::npos && p2 != std::wstring::npos && p3 != std::wstring::npos) {
                try {
                    x = std::stoi(val.substr(0, p1));
                    y = std::stoi(val.substr(p1 + 1, p2 - p1 - 1));
                    w = std::stoi(val.substr(p2 + 1, p3 - p2 - 1));
                    h = std::stoi(val.substr(p3 + 1));
                    return true;
                } catch (const std::exception& error) {
                    LOG_WARN("忽略无效的 --window-pos 参数: {}", error.what());
                } catch (...) {
                    LOG_WARN("解析 --window-pos 参数时发生未知异常");
                }
            }
            break;
        }
    }
    return false;
}

bool checkSingleInstance() {
    DWORD restartPid = 0;
    const auto& args = ParsedCommandLine::instance().args;
    for (size_t i = 1; i < args.size(); ++i) {
        if (args[i].rfind(L"--restart-pid=", 0) == 0) {
            restartPid = static_cast<DWORD>(_wtoi(args[i].c_str() + 14));
        }
    }

    g_singleInstanceMutex = createSingleInstanceMutex();
    if (g_singleInstanceMutex) {
        // The mutex, rather than an arbitrary PID timeout, is the authoritative
        // hand-off barrier. The old process keeps ownership until every tray,
        // hook, plugin and UI host resource has been shut down. A successor may
        // wait, but it can never overlap and publish a second tray icon.
        constexpr DWORD RestartHandoffTimeoutMs = 30'000;
        const DWORD waitResult = WaitForSingleObject(
            g_singleInstanceMutex, restartPid > 0 ? RestartHandoffTimeoutMs : 0);
        if (waitResult == WAIT_OBJECT_0 || waitResult == WAIT_ABANDONED) {
            return true;
        }
        CloseHandle(g_singleInstanceMutex);
        g_singleInstanceMutex = nullptr;
        if (restartPid > 0) {
            // Fail closed. Starting anyway would recreate the exact dual-icon,
            // duplicate-hook and hotkey-conflict failure this barrier prevents.
            return false;
        }
    }

    // 统一查找已有运行实例的消息宿主窗口（优先查找 HWND_MESSAGE 下的纯消息窗，再回退顶层窗口）
    auto findExistingHostWindow = []() -> HWND {
        HWND hwnd = FindWindowExW(HWND_MESSAGE, nullptr, WINDOW_CLASS_NAME, nullptr);
        if (!hwnd) {
            hwnd = FindWindowW(WINDOW_CLASS_NAME, nullptr);
        }
        return hwnd;
    };

    // 若携带 --launch-workspace 参数，通过受控文件信号 + 注册消息通知已有运行实例直接拉起工作区（不唤醒设置窗口）
    if (const auto wsArg = extractLaunchWorkspaceArg(); wsArg.has_value() && !wsArg->empty()) {
        const auto cfgDir = tools3000::core::WinUtils::getConfigDirectory();
        std::error_code ec;
        std::filesystem::create_directories(cfgDir, ec);
        const auto reqPath = cfgDir / L"window_kit_cli_launch.json";
        const nlohmann::json payload = {
            {"workspaceId", tools3000::core::WinUtils::wstringToUtf8(*wsArg)}
        };
        tools3000::core::WinUtils::atomicWriteFileWithFlush(reqPath.wstring(), payload.dump());
        const UINT msgLaunch = RegisterWindowMessageW(kLaunchWorkspaceBroadcastName);
        HWND existing = findExistingHostWindow();
        if (existing && msgLaunch != 0) {
            PostMessageW(existing, msgLaunch, 0, 0);
        } else if (msgLaunch != 0) {
            PostMessageW(HWND_BROADCAST, msgLaunch, 0, 0);
        }
        return false;
    }

    // 若携带 --pin-image "<path>" 或 --ocr-image "<path>" 参数，通过受控文件信号 + 注册消息通知已有实例直接贴图或进 OCR 工作台
    const auto cliPinForward = extractCliNamedArg(L"--pin-image");
    const auto cliOcrForward = extractCliNamedArg(L"--ocr-image");
    if ((cliPinForward.has_value() && !cliPinForward->empty()) ||
        (cliOcrForward.has_value() && !cliOcrForward->empty())) {
        const bool isOcrMode = cliOcrForward.has_value() && !cliOcrForward->empty();
        const std::wstring& targetImgPath = isOcrMode ? *cliOcrForward : *cliPinForward;
        const auto cfgDir = tools3000::core::WinUtils::getConfigDirectory();
        std::error_code ec;
        std::filesystem::create_directories(cfgDir, ec);
        const auto reqPath = cfgDir / L"cli_pin_image.json";
        const nlohmann::json payload = {
            {"path", tools3000::core::WinUtils::wstringToUtf8(targetImgPath)},
            {"openOcrWorkbench", isOcrMode}
        };
        tools3000::core::WinUtils::atomicWriteFileWithFlush(reqPath.wstring(), payload.dump());
        const UINT msgPin = RegisterWindowMessageW(kPinImageBroadcastName);
        HWND existing = findExistingHostWindow();
        if (existing && msgPin != 0) {
            PostMessageW(existing, msgPin, 0, 0);
        } else if (msgPin != 0) {
            PostMessageW(HWND_BROADCAST, msgPin, 0, 0);
        }
        return false;
    }

    // 若携带 --search-folder / --quicklook / --dialog-add-favorite / --picasa-open，通过受控文件信标通知已有实例
    if (const auto cliShellForward = tools3000::ui::extractCliShellActionArg(extractCliNamedArg); cliShellForward.has_value()) {
        const std::wstring normTarget =
            tools3000::core::ShellIntegrationManager::normalizeShellTargetPath(cliShellForward->second);
        if (!normTarget.empty()) {
            (void)tools3000::core::ShellIntegrationManager::writeCliActionRequest(
                tools3000::ui::kShellActionCliFileName, cliShellForward->first, normTarget);
            AllowSetForegroundWindow(ASFW_ANY);
            const UINT msgShell = RegisterWindowMessageW(tools3000::ui::kShellActionBroadcastName);
            HWND existing = findExistingHostWindow();
            if (existing && msgShell != 0) {
                PostMessageW(existing, msgShell, 0, 0);
            } else if (msgShell != 0) {
                PostMessageW(HWND_BROADCAST, msgShell, 0, 0);
            }
        }
        return false;
    }

    // 若携带 --open-settings <page> 参数，通知已有实例打开设置并跳转指定页签
    if (const auto pageArg = extractCliNamedArg(L"--open-settings"); pageArg.has_value() && !pageArg->empty()) {
        const auto cfgDir = tools3000::core::WinUtils::getConfigDirectory();
        std::error_code ec;
        std::filesystem::create_directories(cfgDir, ec);
        const auto reqPath = cfgDir / L"cli_open_settings.json";
        const nlohmann::json payload = {
            {"page", tools3000::core::WinUtils::wstringToUtf8(*pageArg)}
        };
        tools3000::core::WinUtils::atomicWriteFileWithFlush(reqPath.wstring(), payload.dump());
        AllowSetForegroundWindow(ASFW_ANY);
        const UINT msgOpen = RegisterWindowMessageW(kOpenSettingsPageBroadcastName);
        HWND existing = findExistingHostWindow();
        if (existing && msgOpen != 0) {
            PostMessageW(existing, msgOpen, 0, 0);
        } else if (msgOpen != 0) {
            PostMessageW(HWND_BROADCAST, msgOpen, 0, 0);
        }
        return false;
    }

    // 若携带 --todo-list <list_id> 参数，通知已有实例直接打开 To Do 并切换到目标清单
    if (const auto todoArg = extractCliNamedArg(L"--todo-list"); todoArg.has_value() && !todoArg->empty()) {
        const auto cfgDir = tools3000::core::WinUtils::getConfigDirectory();
        std::error_code ec;
        std::filesystem::create_directories(cfgDir, ec);
        const auto reqPath = cfgDir / L"cli_open_todo_list.json";
        const nlohmann::json payload = {
            {"view", tools3000::core::WinUtils::wstringToUtf8(*todoArg)}
        };
        tools3000::core::WinUtils::atomicWriteFileWithFlush(reqPath.wstring(), payload.dump());
        AllowSetForegroundWindow(ASFW_ANY);
        const UINT msgTodo = RegisterWindowMessageW(kOpenTodoListBroadcastName);
        HWND existing = findExistingHostWindow();
        if (existing && msgTodo != 0) {
            PostMessageW(existing, msgTodo, 0, 0);
        } else if (msgTodo != 0) {
            PostMessageW(HWND_BROADCAST, msgTodo, 0, 0);
        }
        return false;
    }

    // 允许现有后台实例将窗口置顶于前台
    AllowSetForegroundWindow(ASFW_ANY);

    // 依然被占用时，通知已有实例唤醒并弹出设置窗口
    HWND existing = findExistingHostWindow();
    if (existing) {
        DWORD targetPid = 0;
        GetWindowThreadProcessId(existing, &targetPid);
        if (targetPid > 0) {
            AllowSetForegroundWindow(targetPid);
        }
        PostMessageW(existing, WM_TOOLS3000_SHOW_SETTINGS, 0, 0);
    } else {
        HWND settingsWnd = findGpuiSettingsWindow();
        if (settingsWnd) {
            DWORD targetPid = 0;
            GetWindowThreadProcessId(settingsWnd, &targetPid);
            if (targetPid > 0) {
                AllowSetForegroundWindow(targetPid);
            }
            ShowWindow(settingsWnd, IsIconic(settingsWnd) ? SW_RESTORE : SW_SHOW);
            SetForegroundWindow(settingsWnd);
        }
        UINT msgShow = RegisterWindowMessageW(L"Tools3000_ShowSettings_Broadcast");
        PostMessageW(HWND_BROADCAST, msgShow, 0, 0);
    }
    return false;
}

bool hasCommandLineFlag(std::wstring_view flag) {
    const auto& args = ParsedCommandLine::instance().args;
    const std::wstring target(flag);
    for (size_t i = 1; i < args.size(); ++i) {
        if (_wcsicmp(args[i].c_str(), target.c_str()) == 0) {
            return true;
        }
    }
    return false;
}

std::optional<std::filesystem::path> commandLinePathValue(std::wstring_view prefix) {
    const auto& args = ParsedCommandLine::instance().args;
    for (size_t index = 1; index < args.size(); ++index) {
        std::wstring_view argument(args[index]);
        if (argument.size() >= prefix.size() &&
            _wcsnicmp(argument.data(), prefix.data(), static_cast<int>(prefix.size())) == 0) {
            const auto rawValue = argument.substr(prefix.size());
            if (!rawValue.empty()) return std::filesystem::path(rawValue);
            break;
        }
    }
    return std::nullopt;
}

std::optional<std::wstring> commandLineStringValue(std::wstring_view prefix) {
    const auto& args = ParsedCommandLine::instance().args;
    for (size_t index = 1; index < args.size(); ++index) {
        std::wstring_view argument(args[index]);
        if (argument.size() >= prefix.size() &&
            _wcsnicmp(argument.data(), prefix.data(), static_cast<int>(prefix.size())) == 0) {
            const auto rawValue = argument.substr(prefix.size());
            if (!rawValue.empty()) return std::wstring(rawValue);
            break;
        }
    }
    return std::nullopt;
}

std::optional<std::wstring> extractCliNamedArg(std::wstring_view flagName) {
    const auto& args = ParsedCommandLine::instance().args;
    const std::wstring flagOwned(flagName);
    const std::wstring prefix = flagOwned + L"=";
    for (size_t i = 1; i < args.size(); ++i) {
        std::wstring_view arg(args[i]);
        if (arg.size() > prefix.size() &&
            _wcsnicmp(arg.data(), prefix.data(), static_cast<int>(prefix.size())) == 0) {
            return std::wstring(arg.substr(prefix.size()));
        }
        if (_wcsicmp(args[i].c_str(), flagOwned.c_str()) == 0 && i + 1 < args.size()) {
            if (!args[i + 1].empty()) {
                return args[i + 1];
            }
        }
    }
    return std::nullopt;
}

std::optional<std::wstring> extractLaunchWorkspaceArg() {
    return extractCliNamedArg(L"--launch-workspace");
}

HWND createMessageWindow(HINSTANCE hInstance) {
    WNDCLASSEXW wcex = { sizeof(WNDCLASSEXW) };
    wcex.style       = CS_DBLCLKS;
    wcex.lpfnWndProc = MessageWindowProc;
    wcex.hInstance   = hInstance;
    wcex.lpszClassName = WINDOW_CLASS_NAME;
    RegisterClassExW(&wcex);

    HWND hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        WINDOW_CLASS_NAME,
        WINDOW_TITLE,
        WS_POPUP,
        0, 0, 0, 0,
        nullptr, nullptr, hInstance, nullptr
    );

    if (hwnd) {
        // UIPI (User Interface Privilege Isolation) 防御加固：
        // 当 Tools3000 以管理员权限运行时，普通权限 Explorer 发送的托盘消息和任务栏重建广播默认会被内核阻断。
        // 通过 ChangeWindowMessageFilterEx 显式向 Explorer 放行关键生命周期消息。
        ChangeWindowMessageFilterEx(hwnd, tools3000::tray::TrayIcon::WM_TRAYICON, MSGFLT_ALLOW, nullptr);
        if (g_wmTaskbarCreated != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmTaskbarCreated, MSGFLT_ALLOW, nullptr);
        }
        ChangeWindowMessageFilterEx(hwnd, WM_COMMAND, MSGFLT_ALLOW, nullptr);
        ChangeWindowMessageFilterEx(hwnd, WM_TOOLS3000_SHOW_SETTINGS, MSGFLT_ALLOW, nullptr);
        const UINT msgShowBroadcast = RegisterWindowMessageW(L"Tools3000_ShowSettings_Broadcast");
        if (msgShowBroadcast != 0) {
            ChangeWindowMessageFilterEx(hwnd, msgShowBroadcast, MSGFLT_ALLOW, nullptr);
        }
        g_wmWindowKitEditorResult = RegisterWindowMessageW(tools3000::core::kWindowKitEditorResultMsgName);
        if (g_wmWindowKitEditorResult != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmWindowKitEditorResult, MSGFLT_ALLOW, nullptr);
        }
        g_wmWindowKitWorkspaceCaptureResult = RegisterWindowMessageW(tools3000::core::kWindowKitWorkspaceCaptureResultMsgName);
        if (g_wmWindowKitWorkspaceCaptureResult != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmWindowKitWorkspaceCaptureResult, MSGFLT_ALLOW, nullptr);
        }
        g_wmWindowKitQuickSwitchBounds = RegisterWindowMessageW(tools3000::core::kWindowKitQuickSwitchBoundsMsgName);
        if (g_wmWindowKitQuickSwitchBounds != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmWindowKitQuickSwitchBounds, MSGFLT_ALLOW, nullptr);
        }
        g_wmWindowKitWorkspaceDialogJump = RegisterWindowMessageW(tools3000::core::kWindowKitWorkspaceDialogJumpMsgName);
        if (g_wmWindowKitWorkspaceDialogJump != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmWindowKitWorkspaceDialogJump, MSGFLT_ALLOW, nullptr);
        }
        g_wmWindowKitOpenWorkspaceManager = RegisterWindowMessageW(tools3000::core::kWindowKitOpenWorkspaceManagerMsgName);
        if (g_wmWindowKitOpenWorkspaceManager != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmWindowKitOpenWorkspaceManager, MSGFLT_ALLOW, nullptr);
        }
        g_wmWindowKitAlwaysOnTopResult = RegisterWindowMessageW(tools3000::core::kWindowKitAlwaysOnTopResultMsgName);
        if (g_wmWindowKitAlwaysOnTopResult != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmWindowKitAlwaysOnTopResult, MSGFLT_ALLOW, nullptr);
        }
        g_wmLaunchWorkspaceRequest = RegisterWindowMessageW(kLaunchWorkspaceBroadcastName);
        if (g_wmLaunchWorkspaceRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmLaunchWorkspaceRequest, MSGFLT_ALLOW, nullptr);
        }
        g_wmPinImageRequest = RegisterWindowMessageW(kPinImageBroadcastName);
        if (g_wmPinImageRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmPinImageRequest, MSGFLT_ALLOW, nullptr);
        }
        g_wmOpenSettingsPageRequest = RegisterWindowMessageW(kOpenSettingsPageBroadcastName);
        if (g_wmOpenSettingsPageRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmOpenSettingsPageRequest, MSGFLT_ALLOW, nullptr);
        }
        g_wmOpenTodoListRequest = RegisterWindowMessageW(kOpenTodoListBroadcastName);
        if (g_wmOpenTodoListRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmOpenTodoListRequest, MSGFLT_ALLOW, nullptr);
        }
        g_wmShellActionRequest = RegisterWindowMessageW(tools3000::ui::kShellActionBroadcastName);
        if (g_wmShellActionRequest != 0) {
            ChangeWindowMessageFilterEx(hwnd, g_wmShellActionRequest, MSGFLT_ALLOW, nullptr);
        }
    }

    return hwnd;
}

void initializeSubsystems(HWND hwnd) {
    tools3000::ui::startHostConfigDomainSyncBridge(hwnd, TIMER_ID_CONFIG_DOMAIN_SYNC);
    g_hostThemeSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ThemeChangedEvent>(
        [](const tools3000::core::ThemeChangedEvent& ev) {
            tools3000::core::WinUtils::applyNativeMenuTheme(ev.theme);
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::activeClipboardPopupHost().applyThemeChrome();
            });
        });

    // 1. 托盘图标（内部管理并安全退订 GesturePauseChangedEvent 与 ThemeChangedEvent）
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
    tray.onRestartElevated([hwnd]() {
        tools3000::core::ConfigManager::instance().set<bool>("/general/runAsAdmin", true);
        if (g_restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) return;
        if (launchElevatedSuccessor(true)) {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        } else {
            g_restartLaunchStarted.store(false, std::memory_order_release);
        }
    });

    // 2. 统计模块
    tools3000::core::StatsManager::instance().initialize();

    // 2.5. 注册宿主级全局内置命令处理器（驻留 Tools3000Core::BuiltinCommandBus，独立于任意插件启停生命周期）
    {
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
            if (bridge.hasHandler("capture.triggerOcr")) (void)bridge.invokeHandler("capture.triggerOcr", nlohmann::json{{"presentation", "silent_copy"}});
            else tools3000::core::EventBus::instance().publish(tools3000::core::ActionTriggerOcrEvent{});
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

    // 3. 发现插件。这里只读取元数据与启停配置；实际初始化要等核心服务就绪。
    auto& pm = tools3000::core::PluginManager::instance();
    const std::filesystem::path pluginDir =
        tools3000::core::WinUtils::getExeDirectory() / L"plugins";
    pm.loadPlugins(pluginDir);

    // 4. 全局快捷键注册、全局 UI 缩放偏好与全屏智能免打扰策略初始化
    tools3000::core::WinUtils::setUiScalePreference(
        tools3000::core::ConfigManager::instance().get<std::string>(
            "/general/uiScale", "auto"));
    tools3000::core::WinUtils::setFullscreenPolicyMode(
        tools3000::core::WinUtils::parseFullscreenPolicyMode(
            tools3000::core::ConfigManager::instance().get<std::string>(
                "/general/fullscreenMode", "smart")));
    tools3000::core::HotkeyManager::instance().initialize(hwnd);
    {
        auto& cfg = tools3000::core::ConfigManager::instance();
        auto& hkMgr = tools3000::core::HotkeyManager::instance();
        const bool exclusionInitialized = cfg.get<bool>("/hotkeys/appExclusionInitialized", false);

        hkMgr.syncGlobalExcludedAppsFromConfig();

        auto rawPerHotkey = cfg.get<nlohmann::json>("/hotkeys/perHotkeyExcludedApps", nlohmann::json::object());
        if (!exclusionInitialized) {
            if (!rawPerHotkey.is_object()) {
                rawPerHotkey = nlohmann::json::object();
            }
            if (!rawPerHotkey.contains("Translate Selection")) {
                rawPerHotkey["Translate Selection"] = nlohmann::json::array({"ssms.exe", "emacs.exe", "runemacs.exe"});
            }
            cfg.set("/hotkeys/perHotkeyExcludedApps", rawPerHotkey);
            cfg.set("/hotkeys/appExclusionInitialized", true);
        }
        hkMgr.syncPerHotkeyExcludedAppsFromConfig();
        hkMgr.syncUserFullscreenExemptFromConfig();
        if (HWND initFg = GetForegroundWindow()) {
            hkMgr.updateForegroundProcess(tools3000::core::WinUtils::getProcessNameFromWindow(initFg));
        }
    }
    // 搜索主功能开关与全局热键实时联动（SSOT）：
    // 无论启动时搜索是开是关均预先登记 Toggle Search 与宿主 IPC，并严格受 featureEnabled + g_searchFeatureEnabled 控制；
    // 关闭时物理卸键、从快捷键一览表实时隐藏且绝不违反 DEMAND_START 误拉起搜索服务，开启时毫秒恢复原自定义键。
    {
        const bool searchEnabledAtLaunch = pm.isEnabledAtLaunch("search");
        g_searchFeatureEnabled.store(searchEnabledAtLaunch, std::memory_order_release);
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

        auto openSearchWithScope = [](bool forceCurrentFolderScope) {
            if (!g_searchFeatureEnabled.load(std::memory_order_acquire)) {
                return;
            }
            // 必须在 show/toggle 改变前台窗口之前捕获真实前台句柄，供全屏避让与活动文件夹探测使用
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
                // GPUI 搜索窗已在前台获焦或正处于冷启/首帧加载窗口期：
                // 零阻塞直发干净 toggle（不探测活动目录、不阻塞 search.windowShown），实现秒开秒关！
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
                // 严格对齐 DEMAND_START 契约：仅在用户显式呼出搜索窗口时标记 windowShown 并异步唤醒索引服务，
                // 且置后异步执行，绝不阻塞窗口呼出与快速二次关闭热键！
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
                } else if (e.key == "*") {
                    tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                        auto& hkMgr = tools3000::core::HotkeyManager::instance();
                        const auto prevExcluded = hkMgr.getGlobalExcludedApps();
                        hkMgr.syncGlobalExcludedAppsFromConfig();
                        hkMgr.syncUserFullscreenExemptFromConfig();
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
            [](const tools3000::core::SearchStateChangedEvent& e) {
                g_searchFeatureEnabled.store(e.enabled, std::memory_order_release);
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

        tools3000::core::MessageBridge::instance().registerHostHandler(
            "search.toggle", [toggleSearchSafe](const nlohmann::json&) -> nlohmann::json {
                if (!g_searchFeatureEnabled.load(std::memory_order_acquire)) {
                    return {{"success", false}, {"disabled", true}};
                }
                toggleSearchSafe();
                return {{"success", true}};
            });
        tools3000::core::MessageBridge::instance().registerHostHandler(
            "search.quickLook",
            [](const nlohmann::json& params) -> nlohmann::json {
                // 搜索窗口内主动按预览快捷键 / 点击预览按钮不与第三方资源管理器 QuickLook 冲突，
                // 绝不被资源管理器全局空格钩子开关 (g_quickLookEnabled) 连坐拦截，开箱即用。
                const std::string pathUtf8 = jsonStringOr(params, "path");
                if (pathUtf8.empty()) {
                    return {{"success", false}, {"error", "missing path"}};
                }
                const bool toggle = jsonBoolOr(params, "toggle", true);
                const std::wstring wpath = tools3000::ui::normalizePreviewFilePath(
                    tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
                tools3000::core::MainThreadDispatcher::instance().post([wpath, toggle]() {
                    auto& ql = tools3000::ui::QuickLookWindow::instance();
                    const bool sameFile = _wcsicmp(ql.currentFilePath().c_str(), wpath.c_str()) == 0;
                    if (!toggle) {
                        if (ql.isVisible()) {
                            if (!sameFile) {
                                ql.previewFile(wpath);
                            }
                        } else {
                            ql.show(wpath);
                        }
                        return;
                    }
                    if (ql.isVisible() && sameFile) {
                        ql.hide();
                    } else {
                        ql.show(wpath);
                    }
                });
                return {{"success", true}};
            });
        tools3000::core::MessageBridge::instance().registerAsyncHostHandler(
            "search.browseFolder",
            [](const nlohmann::json&) -> nlohmann::json {
                const HWND searchHwnd = findGpuiSearchWindow();
                struct ScopedSearchRestoreGuard {
                    HWND targetHwnd = nullptr;
                    ~ScopedSearchRestoreGuard() {
                        if (!targetHwnd) return;
                        HWND hwndToRestore = targetHwnd;
                        tools3000::core::MainThreadDispatcher::instance().post([hwndToRestore]() {
                            if (IsWindow(hwndToRestore) && IsWindowVisible(hwndToRestore)) {
                                SetForegroundWindow(hwndToRestore);
                            }
                        });
                    }
                } restoreGuard{searchHwnd};

                const bool isZh = tools3000::core::isUiLanguageChinese();
                tools3000::core::FileDialogRequest req;
                req.mode = tools3000::core::FileDialogMode::PickFolder;
                req.ownerHwnd = (searchHwnd && IsWindow(searchHwnd)) ? searchHwnd : nullptr;
                req.title = tools3000::core::trWCstrFor(
                    isZh, L"选择固定搜索目录", L"Select Folder for Pinned Search");
                const auto res = tools3000::core::OutOfProcessFileDialog::show(req);
                if (!res.accepted || res.selectedPath.empty()) {
                    return {{"accepted", false}, {"cancelled", true}};
                }
                std::filesystem::path p = res.selectedPath.lexically_normal();
                std::string pathUtf8 = tools3000::core::WinUtils::pathToUtf8(p);
                while (pathUtf8.size() > 3 && (pathUtf8.back() == '\\' || pathUtf8.back() == '/')) {
                    pathUtf8.pop_back();
                }
                return {
                    {"accepted", true},
                    {"path", pathUtf8},
                    {"projectPath", pathUtf8},
                };
            });
    }

    // 独立初始化空格快速预览开关与事件订阅（绝不耦合 search 模块启停，防止关闭搜索后空格开关失效）
    {
        auto& cfg = tools3000::core::ConfigManager::instance();
        const bool quickLookEnabled = cfg.has("/plugins/quick_look/enabled")
            ? cfg.get<bool>("/plugins/quick_look/enabled", false)
            : cfg.get<bool>("/quicklook/enabled", false);
        g_quickLookEnabled.store(quickLookEnabled, std::memory_order_release);
        tools3000::core::QuickLookSelectionRegistry::instance().reloadFromConfig();
        auto& qlCompatPipe = tools3000::core::QuickLookCompatPipeServer::instance();
        qlCompatPipe.setMessageCallback([](const tools3000::core::QuickLookPipeMessage& msg) {
            if (!g_quickLookEnabled.load(std::memory_order_acquire)) {
                return;
            }
            tools3000::core::MainThreadDispatcher::instance().post([msg]() {
                if (!g_quickLookEnabled.load(std::memory_order_acquire)) {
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
            [](const tools3000::core::QuickLookStateChangedEvent& e) {
                g_quickLookEnabled.store(e.enabled, std::memory_order_release);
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

    // 注册 Alt+X 全局划词与剪贴板轻量翻译浮窗快捷键（复用内置 TranslationService 单一事实源）
    // 严格同步主功能开关：capture / gesture 若启动时处于关闭状态，先行声明 featureEnabled=false 防止闪挂与一览表残留。
    {
        auto& hm = tools3000::core::HotkeyManager::instance();
        const bool captureEnabledAtLaunch = pm.isEnabledAtLaunch("capture");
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
            "Open Translator",
        }, captureEnabledAtLaunch);
        hm.setHotkeyFeatureEnabled("Pause Gestures", pm.isEnabledAtLaunch("gesture"));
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

    // 无弹窗静默原位翻译替换全局热键（默认 Alt+Shift+X）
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

    // 独立翻译窗口全局热键（默认 Alt+Shift+T）+ 划词浮窗展开回调 + 划词小图标/三连空格按需监听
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

    g_openTranslatorSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionOpenTranslatorEvent>(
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

    g_translateSettingsSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::TranslateSettingsChangedEvent>(
        [](const tools3000::core::TranslateSettingsChangedEvent& ev) {
            tools3000::ui::SelectionTranslateTrigger::instance().configure(
                ev.selectionIconEnabled,
                ev.selectionIconBlacklist,
                ev.tripleSpaceTranslateEnabled);
        });

    // 上下文感知原生超级面板全局热键（默认 Alt+Shift+Space，与粘贴队列 Alt+Q 零冲突）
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

    // 独立待办应用全局热键（默认 Alt+Shift+D）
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

    // 待办快速添加全局热键（默认空键零冲突，用户绑定后立刻生效，直接呼出待办并聚焦快速添加）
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

    // 同步所有启用且已绑定热键的动作流独立全局快捷键（与 Translate In-Place 单源解耦零打架）
    syncWorkflowHotkeys();

    // 注册核心基础 IPC 处理器
    tools3000::core::MessageBridge::instance().registerBuiltinHandlers();

    // 注册统一多模态动作流、超级面板与待办联动 IPC 处理器
    tools3000::core::MessageBridge::instance().registerHostHandler("workflow.getAll", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::ActionPipelineEngine::instance().buildCatalogJson();
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("workflow.save", [](const nlohmann::json& params) -> nlohmann::json {
        auto wf = tools3000::core::ActionPipelineEngine::workflowFromJson(params);
        std::string err;
        const bool ok = tools3000::core::ActionPipelineEngine::instance().saveUserWorkflow(wf, err);
        if (ok) {
            syncWorkflowHotkeys();
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "workflows"}});
        }
        return {{"success", ok}, {"error", err}, {"id", wf.id}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("workflow.delete", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string id = jsonStringOr(params, "id");
        const bool ok = tools3000::core::ActionPipelineEngine::instance().deleteUserWorkflow(id);
        if (ok) {
            syncWorkflowHotkeys();
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "workflows"}});
        }
        return {{"success", ok}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("workflow.setHotkey", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string id = trimAsciiWhitespace(jsonStringOr(params, "id"));
        const std::string rawHotkey = trimAsciiWhitespace(jsonStringOr(params, "hotkey"));
        const bool allowDangerousCommon = jsonBoolOr(params, "allowDangerousCommon", false);
        if (id.empty()) {
            return {{"success", false}, {"error", "workflow_id_empty"}, {"hotkey", ""}};
        }

        auto& hm = tools3000::core::HotkeyManager::instance();
        if (id == tools3000::ui::QuickTranslateZhConvertHelper::kPresetId) return tools3000::ui::QuickTranslateZhConvertHelper::handlePresetHotkeyUpdate(rawHotkey);

        auto validateWorkflowHotkey = [&](const std::string& raw, const std::string& hkName, const std::string& fallbackHk,
                                          std::optional<tools3000::core::HotkeyDef>& outParsed,
                                          tools3000::core::HotkeySafetyLevel& outSafety) -> std::optional<nlohmann::json> {
            outParsed = tools3000::core::HotkeyDef::fromString(raw);
            if (!outParsed || outParsed->isEmpty()) return nlohmann::json{{"success", false}, {"error", "invalid hotkey"}, {"hotkey", fallbackHk}};
            outSafety = tools3000::core::HotkeyManager::classifySafety(*outParsed);
            if (outSafety == tools3000::core::HotkeySafetyLevel::HardBlocked)
                return nlohmann::json{{"success", false}, {"error", "system_reserved_hotkey"}, {"safetyLevel", "hard_blocked"}, {"hotkey", fallbackHk}};
            if (!outParsed->isSafe(/*allowDangerousCommon=*/true)) {
                const std::string reason = tools3000::core::UiI18n::trUtf8(
                    "字母、数字与符号键不可单独绑定，请搭配 Ctrl、Alt、Win 或 Shift 使用",
                    "Letter, digit, and symbol keys cannot be bound alone; combine with Ctrl, Alt, Win, or Shift");
                return nlohmann::json{{"success", false}, {"error", reason}, {"conflictType", "unsafe"}, {"conflictWith", reason}, {"safetyLevel", "hard_blocked"}, {"hotkey", fallbackHk}};
            }
            if (outSafety == tools3000::core::HotkeySafetyLevel::DangerousCommon && !allowDangerousCommon)
                return nlohmann::json{{"success", false}, {"error", "dangerous_common_hotkey"}, {"dangerousCommon", true}, {"safetyLevel", "dangerous_common"}, {"hotkey", fallbackHk}};
            const auto conflict = hm.checkConflict(*outParsed, hkName, allowDangerousCommon);
            if (conflict.hasConflict)
                return nlohmann::json{{"success", false}, {"error", conflict.conflictWith}, {"conflictType", conflict.conflictType}, {"conflictWith", conflict.conflictWith}, {"hotkey", fallbackHk}};
            return std::nullopt;
        };

        if (isTranslateInPlacePresetId(id)) {
            constexpr const char* kTranslateHotkeyName = "Translate In-Place";
            const auto prevDef = hm.getHotkeyDef(kTranslateHotkeyName);
            const std::string prevStr = prevDef ? prevDef->toString() : "";
            const bool prevWasDangerous = prevDef && prevDef->safetyLevel() == tools3000::core::HotkeySafetyLevel::DangerousCommon;
            if (rawHotkey.empty()) {
                if (!hm.clearHotkey(kTranslateHotkeyName)) return {{"success", false}, {"error", "could not disable hotkey"}, {"hotkey", prevStr}};
                if (!tools3000::core::ConfigManager::instance().set("/hotkeys/Translate In-Place", "")) {
                    if (prevDef && !prevDef->isEmpty()) (void)hm.rebindHotkey(kTranslateHotkeyName, *prevDef, prevWasDangerous);
                    return {{"success", false}, {"error", "failed to persist hotkey"}, {"hotkey", prevStr}};
                }
                tools3000::core::HotkeyManager::syncConfirmedDangerousHotkeyConfig(kTranslateHotkeyName, {}, false);
                std::string syncErr;
                (void)tools3000::core::ActionPipelineEngine::instance().setWorkflowHotkey(id, "", syncErr);
                tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"name", kTranslateHotkeyName}, {"shortcut", ""}});
                return {{"success", true}, {"error", ""}, {"hotkey", ""}};
            }
            std::optional<tools3000::core::HotkeyDef> parsed;
            tools3000::core::HotkeySafetyLevel safety = tools3000::core::HotkeySafetyLevel::Safe;
            if (auto errResp = validateWorkflowHotkey(rawHotkey, kTranslateHotkeyName, prevStr, parsed, safety)) return *errResp;
            if (!hm.rebindHotkey(kTranslateHotkeyName, *parsed, allowDangerousCommon)) {
                const auto postConflict = hm.checkConflict(*parsed, kTranslateHotkeyName, allowDangerousCommon);
                const std::string errMsg = postConflict.hasConflict && !postConflict.conflictWith.empty() ? postConflict.conflictWith : "hotkey_conflict";
                return {{"success", false}, {"error", errMsg}, {"conflictType", postConflict.conflictType}, {"conflictWith", postConflict.conflictWith}, {"hotkey", prevStr}};
            }
            const std::string normalized = parsed->toString();
            if (!tools3000::core::ConfigManager::instance().set("/hotkeys/Translate In-Place", normalized)) {
                if (prevDef && !prevDef->isEmpty()) (void)hm.rebindHotkey(kTranslateHotkeyName, *prevDef, prevWasDangerous);
                else (void)hm.clearHotkey(kTranslateHotkeyName);
                return {{"success", false}, {"error", "failed to persist hotkey"}, {"hotkey", prevStr}};
            }
            tools3000::core::HotkeyManager::syncConfirmedDangerousHotkeyConfig(
                kTranslateHotkeyName, *parsed, allowDangerousCommon && safety == tools3000::core::HotkeySafetyLevel::DangerousCommon);
            std::string syncErr;
            (void)tools3000::core::ActionPipelineEngine::instance().setWorkflowHotkey(id, normalized, syncErr);
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"name", kTranslateHotkeyName}, {"shortcut", normalized}});
            return {{"success", true}, {"error", ""}, {"hotkey", normalized}};
        }

        tools3000::core::WorkflowDefinition wf;
        if (!tools3000::core::ActionPipelineEngine::instance().findWorkflowById(id, wf)) {
            return {{"success", false}, {"error", "workflow_not_found"}, {"hotkey", ""}};
        }
        const std::string wfHkName = std::string(kWorkflowHotkeyPrefix) + wf.id;
        std::string normalized;
        std::optional<tools3000::core::HotkeyDef> parsedWf;
        tools3000::core::HotkeySafetyLevel wfSafety = tools3000::core::HotkeySafetyLevel::Safe;
        if (!rawHotkey.empty()) {
            if (auto errResp = validateWorkflowHotkey(rawHotkey, wfHkName, wf.hotkey, parsedWf, wfSafety)) return *errResp;
            normalized = parsedWf->toString();
        }
        std::string err;
        const bool ok = tools3000::core::ActionPipelineEngine::instance().setWorkflowHotkey(wf.id, normalized, err);
        if (ok) {
            if (parsedWf && !normalized.empty()) {
                tools3000::core::HotkeyManager::syncConfirmedDangerousHotkeyConfig(
                    wfHkName, *parsedWf, allowDangerousCommon && wfSafety == tools3000::core::HotkeySafetyLevel::DangerousCommon);
            } else {
                tools3000::core::HotkeyManager::syncConfirmedDangerousHotkeyConfig(wfHkName, {}, false);
            }
            syncWorkflowHotkeys();
            tools3000::core::MessageBridge::instance().pushEvent(
                "hotkeys:changed", {{"name", wfHkName}, {"shortcut", normalized}, {"source", "workflows"}});
        }
        return {{"success", ok}, {"error", err}, {"hotkey", ok ? normalized : wf.hotkey}};
    });
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler("workflow.dryRun", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::core::ActionPipelineEngine::instance().dryRunFromJson(params);
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("workflow.execute", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string id = jsonStringOr(params, "id");
        tools3000::core::WorkflowDefinition wf;
        if (!tools3000::core::ActionPipelineEngine::instance().findWorkflowById(id, wf)) {
            return {{"success", false}, {"error", "workflow_not_found"}};
        }
        if (!wf.enabled) {
            return {{"success", false}, {"error", "workflow_disabled"}};
        }
        POINT pt{};
        GetCursorPos(&pt);
        auto snap = tools3000::ui::NativeSuperPanelHost::captureContextSnapshot(pt, GetForegroundWindow(), false);
        const bool ok = tools3000::core::ActionPipelineEngine::instance().dispatchWorkflow(id, snap);
        return {{"success", ok}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("superPanel.show", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
            POINT pt{};
            GetCursorPos(&pt);
            tools3000::ui::NativeSuperPanelHost::instance().toggleAtCursor(pt, GetForegroundWindow());
        });
        return {{"success", true}};
    });
    auto quickAddTodoViaBinary = [](const nlohmann::json& payload) -> bool {
        // 优先走常驻 GPUI 宿主管道直写（<1ms 且实时刷新已打开的待办窗）
        auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
        if (gpui.isConnected()) {
            if (gpui.sendCommand("todo", "quickAdd", payload)) {
                return true;
            }
        }
        // GPUI 已智能退场归 0 MB 时，唤起 Tools3000_GpuiHost.exe --quick-add-json 5ms 无头零 GPU 写库。
        const std::filesystem::path hostExe =
            tools3000::ui::NativeUiHostClient::resolveHostExePath(tools3000::ui::kGpuiHostExeName);
        if (hostExe.empty()) return false;
        const std::wstring jsonW = tools3000::core::WinUtils::utf8ToWstring(payload.dump());
        std::wstring escaped;
        escaped.reserve(jsonW.size() + 16);
        for (wchar_t ch : jsonW) {
            if (ch == L'"') escaped += L"\\\"";
            else escaped += ch;
        }
        std::wstring cmdLine = L"\"" + hostExe.wstring() + L"\" --quick-add-json \"" + escaped + L"\"";
        STARTUPINFOW si{};
        si.cb = sizeof(si);
        si.dwFlags = STARTF_USESHOWWINDOW;
        si.wShowWindow = SW_HIDE;
        PROCESS_INFORMATION pi{};
        if (!CreateProcessW(hostExe.c_str(), cmdLine.data(), nullptr, nullptr, FALSE,
                            CREATE_NO_WINDOW, nullptr, hostExe.parent_path().c_str(), &si, &pi)) {
            return false;
        }
        const DWORD waitRes = WaitForSingleObject(pi.hProcess, 3000);
        DWORD exitCode = 1;
        if (waitRes == WAIT_OBJECT_0) {
            GetExitCodeProcess(pi.hProcess, &exitCode);
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        return waitRes == WAIT_OBJECT_0 && exitCode == 0;
    };
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler("todo.browseAttachmentFiles", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::ui::todo_host::browseAttachmentFiles();
    });
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler("todo.browseThemeImage", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::ui::todo_host::browseThemeImageFile();
    });
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler("todo.saveClipboardAttachment", [](const nlohmann::json&) -> nlohmann::json {
        const auto attDir = tools3000::ui::TodoReminderService::defaultTodoDataDir() / L"attachments";
        return tools3000::ui::todo_host::saveClipboardToTodoAttachment(attDir);
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("todo.openAttachment", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "path_empty"}};
        }
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
        std::error_code ec;
        if (!std::filesystem::exists(wpath, ec)) {
            return {{"success", false}, {"error", "file_not_found"}};
        }
        tools3000::core::WinUtils::openFile(wpath);
        return {{"success", true}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("todo.revealAttachment", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "path_empty"}};
        }
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
        std::error_code ec;
        if (!std::filesystem::exists(wpath, ec)) {
            return {{"success", false}, {"error", "file_not_found"}};
        }
        tools3000::core::WinUtils::openFolderAndSelectItem(wpath);
        return {{"success", true}};
    });
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler("todo.printHtml", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::ui::todo_host::printHtmlDocument(jsonStringOr(params, "html"));
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("todo.openMailto", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::ui::todo_host::openMailtoList(
            jsonStringOr(params, "subject"),
            jsonStringOr(params, "body"));
    });
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler("todo.pinListShortcut", [](const nlohmann::json& params) -> nlohmann::json {
        const bool desktop = params.is_object() && params.value("desktop", false);
        const bool reveal = !params.is_object() || params.value("reveal", true);
        return tools3000::ui::todo_host::createListShortcut(
            jsonStringOr(params, "listId"),
            jsonStringOr(params, "listName"),
            desktop,
            reveal);
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("todo.copyText", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string text = jsonStringOr(params, "text");
        tools3000::core::WinUtils::copyToClipboard(text);
        return {{"success", true}};
    });
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler("todo.browseImportFile", [](const nlohmann::json&) -> nlohmann::json {
        // 在异步工作线程中以 STA 初始化 COM 并弹出原生打开文件对话框，绝不阻塞主消息泵且不改动进程当前目录
        tools3000::core::FileDialogRequest req{};
        req.mode = tools3000::core::FileDialogMode::OpenFile;
        req.title = tools3000::core::trWCstr(
            L"选择待办导入文件",
            L"Select To Do Import File");
        req.filters = {
            {L"Microsoft To Do / Backup (*.json;*.csv;*.md;*.db;*.sqlite)", L"*.json;*.csv;*.md;*.db;*.sqlite"},
            {L"All Files (*.*)", L"*.*"},
        };
        const auto dlgRes = tools3000::core::OutOfProcessFileDialog::pickOpenFile(req);
        if (dlgRes.accepted && !dlgRes.selectedPath.empty()) {
            return {
                {"success", true},
                {"canceled", false},
                {"path", tools3000::core::WinUtils::pathToUtf8(dlgRes.selectedPath)}
            };
        }
        return {{"success", true}, {"canceled", true}, {"path", ""}};
    });
    tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionAddTodoEvent>(
        [quickAddTodoViaBinary](const tools3000::core::ActionAddTodoEvent& ev) {
            if (ev.title.empty()) return;
            const bool ok = quickAddTodoViaBinary(nlohmann::json{
                {"title", ev.title},
                {"note", ev.note},
                {"sourceApp", ev.sourceApp},
                {"attachedPath", ev.attachedPath},
                {"listId", ev.listId.empty() ? "my_day" : ev.listId},
                {"inMyDay", true},
            });
            if (ok) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::UiI18n::trW(L"已添加至 Tools3000 待办「我的一天」",
                                                 L"Added to Tools3000 To Do (My Day)")});
            }
        });

    // 注册 QuickLook 快速预览 IPC 处理器
    tools3000::core::MessageBridge::instance().registerHostHandler("quicklook.previewFile", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "path_empty"}};
        }
        const std::wstring targetW = tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
        tools3000::core::MainThreadDispatcher::instance().post([targetW]() {
            tools3000::ui::QuickLookWindow::instance().show(targetW);
        });
        return {{"success", true}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("clipboard.showWindow", [](const nlohmann::json&) -> nlohmann::json {
        if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/clipboard/enabled", true)) {
            return {{"success", false}, {"error", "clipboard_disabled"}};
        }
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            tools3000::ui::activeClipboardPopupHost().show(GetModuleHandleW(nullptr));
        });
        return {{"success", true}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("quicklook.open", [](const nlohmann::json& params) -> nlohmann::json {
        std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) pathUtf8 = tools3000::core::WinUtils::wstringToUtf8(tools3000::ui::QuickLookWindow::instance().currentFilePath());
        if (!pathUtf8.empty()) {
            tools3000::core::WinUtils::openFile(tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::QuickLookWindow::instance().hide();
            });
        }
        return {{"success", true}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("quicklook.showInFolder", [](const nlohmann::json& params) -> nlohmann::json {
        std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) pathUtf8 = tools3000::core::WinUtils::wstringToUtf8(tools3000::ui::QuickLookWindow::instance().currentFilePath());
        if (!pathUtf8.empty()) {
            tools3000::core::WinUtils::openFolderAndSelectItem(tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::QuickLookWindow::instance().hide();
            });
        }
        return {{"success", true}};
    });

    // ── GPUI 原生 QuickLook 增强异步 RPC 簇 ──────────────────────────────────
    tools3000::core::MessageBridge::instance().registerAsyncRawHostHandler(
        "quicklook.inspect",
        [](const nlohmann::json& params) -> std::string {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            if (pathUtf8.empty()) {
                return R"({"exists":false,"error":"missing_path"})";
            }
            const size_t maxTextBytes = static_cast<size_t>(
                std::clamp(jsonIntOr(params, "maxTextBytes", 262144), 4096, 2 * 1024 * 1024));
            return tools3000::ui::QuickLookWindow::buildInspectPayloadJson(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), maxTextBytes);
        });

    tools3000::core::MessageBridge::instance().registerAsyncHostHandler(
        "quicklook.renderPdfPage",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const uint32_t pageIndex = static_cast<uint32_t>(std::max(0, jsonIntOr(params, "pageIndex", 0)));
            const uint32_t targetWidth = static_cast<uint32_t>(
                std::clamp(jsonIntOr(params, "targetWidthPx", 1440), 640, 2400));
            if (pathUtf8.empty()) {
                return {{"ok", false}, {"error", "missing_path"}};
            }
            auto page = tools3000::core::OfficeAndPdfPreview::renderPdfSinglePage(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), pageIndex, targetWidth);
            return {
                {"ok", page.ok},
                {"passwordProtected", page.passwordProtected},
                {"totalPageCount", page.totalPageCount},
                {"pageIndex", page.pageIndex},
                {"pageDataUri", std::move(page.pageDataUri)}
            };
        });

    tools3000::core::MessageBridge::instance().registerAsyncRawHostHandler(
        "quicklook.probeVideo",
        [](const nlohmann::json& params) -> std::string {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            if (pathUtf8.empty()) return R"({"ok":false})";
            return tools3000::ui::QuickLookWindow::probeVideoMediaJson(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
        });

    tools3000::core::MessageBridge::instance().registerAsyncHostHandler(
        "quicklook.stepSibling",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const int delta = jsonIntOr(params, "delta", 1) < 0 ? -1 : 1;
            const std::wstring baseW = pathUtf8.empty()
                ? tools3000::ui::QuickLookWindow::instance().currentFilePath()
                : tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
            const std::wstring nextW = tools3000::ui::QuickLookWindow::instance().resolveSiblingPathSync(baseW, delta);
            return {
                {"ok", !nextW.empty()},
                {"path", tools3000::core::WinUtils::wstringToUtf8(nextW)}
            };
        });

    tools3000::core::MessageBridge::instance().registerAsyncHostHandler(
        "quicklook.openWith",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const bool ok = !pathUtf8.empty() &&
                tools3000::ui::QuickLookWindow::openWithDialog(tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
            return {{"ok", ok}};
        });

    tools3000::core::MessageBridge::instance().registerAsyncHostHandler(
        "quicklook.copyImage",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const std::string dataUri = jsonStringOr(params, "dataUri");
            const bool ok = tools3000::ui::QuickLookWindow::copyImageToClipboard(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), dataUri);
            return {{"ok", ok}};
        });

    tools3000::core::MessageBridge::instance().registerAsyncHostHandler(
        "quicklook.ocrImage",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            if (pathUtf8.empty()) return {{"ok", false}, {"error", "missing_path"}};
            auto& mb = tools3000::core::MessageBridge::instance();
            if (!mb.hasHandler("ocr.recognizeImageFile")) {
                return {{"ok", false}, {"error", "ocr_plugin_unavailable"}};
            }
            const nlohmann::json rec = mb.invokeHandler("ocr.recognizeImageFile", {{"path", pathUtf8}});
            const bool ok = rec.is_object() && rec.value("success", false);
            if (ok && mb.hasHandler("ocr.openResultWindow")) {
                nlohmann::json openReq = rec;
                openReq["imagePath"] = pathUtf8;
                (void)mb.invokeHandler("ocr.openResultWindow", openReq);
            }
            return {{"ok", ok}, {"result", rec}};
        });

    tools3000::core::MessageBridge::instance().registerAsyncRawHostHandler(
        "quicklook.extractArchive",
        [](const nlohmann::json& params) -> std::string {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const std::string entryPath = jsonStringOr(params, "entryPath");
            if (pathUtf8.empty()) return R"({"ok":false,"error":"missing_path"})";
            return tools3000::ui::QuickLookWindow::extractArchiveToTempOrFolder(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), entryPath);
        });

    tools3000::core::MessageBridge::instance().registerHostHandler(
        "quicklook.stateSync",
        [](const nlohmann::json& params) -> nlohmann::json {
            const bool visible = jsonBoolOr(params, "visible", false);
            const bool pinned = jsonBoolOr(params, "pinned", false);
            const bool mediaPlaying = jsonBoolOr(params, "mediaPlaying", false);
            const uint64_t hwndU64 = (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_unsigned())
                ? params["hwnd"].get<uint64_t>()
                : static_cast<uint64_t>(std::max<int64_t>(0, params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_integer()
                    ? params["hwnd"].get<int64_t>() : 0));
            const std::string pathUtf8 = jsonStringOr(params, "path");
            tools3000::ui::QuickLookWindow::instance().syncGpuiWindowState(
                visible, pinned, static_cast<uintptr_t>(hwndU64),
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), mediaPlaying);
            return {{"ok", true}};
        });

    tools3000::core::MessageBridge::instance().registerHostHandler(
        "quicklook.syncSearchState",
        [](const nlohmann::json& params) -> nlohmann::json {
            const bool visible = jsonBoolOr(params, "visible", false);
            const uint64_t hwndU64 = (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_unsigned())
                ? params["hwnd"].get<uint64_t>()
                : static_cast<uint64_t>(std::max<int64_t>(0, params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_integer()
                    ? params["hwnd"].get<int64_t>() : 0));
            tools3000::ui::QuickLookWindow::instance().syncGpuiSearchState(
                visible, static_cast<uintptr_t>(hwndU64));
            return {{"ok", true}};
        });

    tools3000::core::MessageBridge::instance().registerHostHandler(
        "quicklook.setOfficeViewModeForHwnd",
        [](const nlohmann::json& params) -> nlohmann::json {
            const bool enabled = jsonBoolOr(params, "native", false);
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const uint64_t hwndU64 = (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_unsigned())
                ? params["hwnd"].get<uint64_t>() : 0;
            tools3000::core::MainThreadDispatcher::instance().post([enabled, pathUtf8, hwndU64]() {
                tools3000::ui::QuickLookWindow::instance().setOfficeNativeViewModeForHwnd(
                    reinterpret_cast<HWND>(static_cast<uintptr_t>(hwndU64)),
                    enabled,
                    tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
            });
            return {{"ok", true}};
        });

    // 注册打开诊断日志目录 IPC 处理器
    tools3000::core::MessageBridge::instance().registerHostHandler("app.openLogDir", [](const nlohmann::json&) -> nlohmann::json {
        std::filesystem::path logDir = tools3000::core::WinUtils::getLogDirectory();
        std::error_code ec;
        if (!std::filesystem::exists(logDir, ec)) {
            std::filesystem::create_directories(logDir, ec);
        }
        ShellExecuteW(nullptr, L"open", logDir.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
        return {{"success", true}, {"path", tools3000::core::WinUtils::wstringToUtf8(logDir.wstring())}};
    });

    // 注册通用目录打开 IPC 处理器（统一承载打开数据目录、备份目录、离线模型目录等入口）
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler("system.openFolder", [](const nlohmann::json& params) -> nlohmann::json {
        std::string rawPath = jsonStringOr(params, "path");
        std::filesystem::path target;
        if (rawPath.empty()) {
            target = tools3000::core::WinUtils::getAppDataDirectory();
        } else {
            target = std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(rawPath));
        }
        std::error_code ec;
        if (std::filesystem::is_regular_file(target, ec)) {
            const bool ok = tools3000::core::WinUtils::openFolderAndSelectItem(target.wstring());
            return {{"success", ok}, {"path", tools3000::core::WinUtils::wstringToUtf8(target.wstring())}};
        }
        if (!std::filesystem::exists(target, ec)) {
            std::filesystem::create_directories(target, ec);
        }
        const HINSTANCE hInst = ShellExecuteW(nullptr, L"open", target.wstring().c_str(), nullptr, nullptr, SW_SHOWNORMAL);
        const bool ok = reinterpret_cast<INT_PTR>(hInst) > 32;
        return {{"success", ok}, {"path", tools3000::core::WinUtils::wstringToUtf8(target.wstring())}};
    });

    // 注册立即截屏识字 IPC 处理器（直接复用 ActionTriggerOcrEvent 管线）
    tools3000::core::MessageBridge::instance().registerHostHandler("capture.startOcr", [](const nlohmann::json&) -> nlohmann::json {
        auto& bus = tools3000::core::EventBus::instance();
        if (bus.subscriberCount<tools3000::core::ActionTriggerOcrEvent>() == 0) {
            return {{"success", false}, {"error", "ocr_module_not_loaded"}};
        }
        bus.publish(tools3000::core::ActionTriggerOcrEvent{});
        return {{"success", true}};
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("system.openFileLocksmith", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "empty_path"}};
        }
        const bool ok = tools3000::core::FileLocksmithEngine::launchUnlockWindowProcess(
            tools3000::core::WinUtils::utf8ToWstring(pathUtf8), false);
        return {{"success", ok}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("system.getShellMenuConfig", [](const nlohmann::json&) -> nlohmann::json {
        bool shiftOnlyReg = false;
        const bool registered = tools3000::core::FileLocksmithEngine::isExplorerContextMenuRegistered(&shiftOnlyReg);
        auto& cfg = tools3000::core::ConfigManager::instance();
        return {
            {"enabled", registered},
            {"shiftOnly", registered ? shiftOnlyReg : cfg.get<bool>("/general/shellMenuShiftOnly", true)}
        };
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("system.updateShellMenuConfig", [](const nlohmann::json& params) -> nlohmann::json {
        const bool enabled = params.value("enabled", false);
        const bool shiftOnly = params.value("shiftOnly", true);
        auto& cfg = tools3000::core::ConfigManager::instance();
        cfg.set<bool>("/general/shellMenuLocksmithEnabled", enabled);
        cfg.set<bool>("/general/shellMenuShiftOnly", shiftOnly);
        const std::wstring verbLabel = tools3000::core::trW(
            L"使用 Tools3000 查看文件占用/解锁",
            L"Inspect File Locks with Tools3000");
        const bool ok = tools3000::core::FileLocksmithEngine::syncExplorerContextMenu(
            enabled, shiftOnly, tools3000::core::WinUtils::getExePath().wstring(), verbLabel);
        if (ok) {
            tools3000::core::MessageBridge::instance().pushEvent("fileLocksmith:stateChanged", {
                {"enabled", enabled},
                {"shiftOnly", shiftOnly}
            });
        }
        return {{"success", ok}, {"enabled", enabled}, {"shiftOnly", shiftOnly}};
    });
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler("system.browseFileLocksmithTarget", [](const nlohmann::json& params) -> nlohmann::json {
        const bool pickFolder = params.value("folder", false);
        const bool isZh = tools3000::core::isUiLanguageChinese();
        tools3000::core::FileDialogRequest req;
        req.mode = pickFolder ? tools3000::core::FileDialogMode::PickFolder
                              : tools3000::core::FileDialogMode::OpenFile;
        req.title = pickFolder
            ? tools3000::core::trWCstrFor(isZh, L"选择要检测占用的文件夹", L"Select Folder to Inspect Locks")
            : tools3000::core::trWCstrFor(isZh, L"选择要检测占用的文件", L"Select File to Inspect Locks");
        const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
        if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
            return {{"success", false}, {"cancelled", true}};
        }
        return {{"success", true}, {"path", tools3000::core::WinUtils::pathToUtf8(dlgRes.selectedPath)}};
    });

    // 方案 C 双轨应用内问题反馈与 10 维隐私脱敏诊断通道（全异步执行，绝不阻塞 UI 消息泵）
    auto populateFeedbackScreenshots = [](const nlohmann::json& params,
                                          tools3000::core::FeedbackSubmissionInput& in) {
        if (!params.is_object() || !params.contains("screenshots") || !params["screenshots"].is_array()) {
            return;
        }
        for (const auto& item : params["screenshots"]) {
            if (in.screenshots.size() >= tools3000::core::FeedbackDiagnosticService::kMaxScreenshotAttachments) {
                break;
            }
            if (!item.is_object()) continue;
            tools3000::core::FeedbackScreenshotAttachment att{};
            att.name = jsonStringOr(item, "name");
            if (att.name.empty()) att.name = jsonStringOr(item, "fileName");
            att.dataUri = jsonStringOr(item, "dataUri");
            if (item.contains("size") && item["size"].is_number_unsigned()) {
                att.byteSize = item["size"].get<size_t>();
            }
            if (!att.dataUri.empty()) {
                in.screenshots.push_back(std::move(att));
            }
        }
    };

    tools3000::core::MessageBridge::instance().markMethodAsync("feedback.preview");
    tools3000::core::MessageBridge::instance().registerHostHandler("feedback.preview", [populateFeedbackScreenshots](const nlohmann::json& params) -> nlohmann::json {
        tools3000::core::FeedbackSubmissionInput in;
        in.feedbackType = jsonStringOr(params, "feedbackType", "bug");
        in.title = jsonStringOr(params, "title");
        in.description = jsonStringOr(params, "description");
        in.stepsToReproduce = jsonStringOr(params, "stepsToReproduce");
        in.contact = jsonStringOr(params, "contact");
        in.includeLogs = params.value("includeLogs", true);
        in.submitChannel = jsonStringOr(params, "submitChannel", "github");
        in.screenshotPath = jsonStringOr(params, "screenshotPath");
        in.screenshotDataUri = jsonStringOr(params, "screenshotDataUri");
        populateFeedbackScreenshots(params, in);
        const auto preview = tools3000::core::FeedbackDiagnosticService::buildDiagnosticPreview(
            in, tools3000::core::FeedbackDiagnosticService::kDefaultLogLines);
        return {
            {"ok", true},
            {"environment", preview.environment},
            {"redactedMainLog", preview.redactedMainLog},
            {"redactedServiceLog", preview.redactedServiceLog},
            {"redactedWindowKitLog", preview.redactedWindowKitLog},
            {"redactedLatestCrash", preview.redactedLatestCrash},
            {"markdownReport", preview.markdownReport},
            {"githubIssueUrl", preview.githubIssueUrl},
            {"totalRedactions", preview.totalRedactions},
            {"relayConfigured", preview.relayConfigured},
            {"relayEndpoint", preview.relayEndpoint},
            {"bundleRequired", preview.bundleRequired}
        };
    });
    tools3000::core::MessageBridge::instance().markMethodAsync("feedback.readClipboardImage");
    tools3000::core::MessageBridge::instance().registerHostHandler("feedback.readClipboardImage", [](const nlohmann::json&) -> nlohmann::json {
        const auto att = tools3000::core::FeedbackDiagnosticService::readClipboardImageAsDataUri();
        return {
            {"ok", att.ok},
            {"tooLarge", att.tooLarge},
            {"dataUri", att.dataUri},
            {"fileName", att.fileName},
            {"byteSize", att.byteSize}
        };
    });
    tools3000::core::MessageBridge::instance().markMethodAsync("feedback.pickImageFiles");
    tools3000::core::MessageBridge::instance().registerHostHandler("feedback.pickImageFiles", [](const nlohmann::json& params) -> nlohmann::json {
        const size_t maxCount = std::clamp<size_t>(
            params.is_object() ? params.value("maxCount", tools3000::core::FeedbackDiagnosticService::kMaxScreenshotAttachments)
                               : tools3000::core::FeedbackDiagnosticService::kMaxScreenshotAttachments,
            1u,
            tools3000::core::FeedbackDiagnosticService::kMaxScreenshotAttachments);
        const auto pickRes = pickFeedbackImageFilesOutOfProcess(maxCount);
        if (!pickRes.accepted || pickRes.paths.empty()) {
            return {
                {"ok", true},
                {"cancelled", true},
                {"files", nlohmann::json::array()},
                {"skippedOversized", 0},
                {"skippedUnsupported", 0}
            };
        }
        size_t skippedOversized = 0;
        size_t skippedUnsupported = 0;
        const auto attachments = tools3000::core::FeedbackDiagnosticService::loadImageFilesAsAttachments(
            pickRes.paths,
            maxCount,
            tools3000::core::FeedbackDiagnosticService::kMaxScreenshotAttachmentBytes,
            &skippedOversized,
            &skippedUnsupported);
        nlohmann::json filesArr = nlohmann::json::array();
        for (const auto& att : attachments) {
            filesArr.push_back({
                {"name", att.name},
                {"size", att.byteSize},
                {"dataUri", att.dataUri}
            });
        }
        return {
            {"ok", true},
            {"cancelled", false},
            {"files", std::move(filesArr)},
            {"skippedOversized", skippedOversized},
            {"skippedUnsupported", skippedUnsupported}
        };
    });
    tools3000::core::MessageBridge::instance().markMethodAsync("feedback.submit");
    tools3000::core::MessageBridge::instance().registerHostHandler("feedback.submit", [populateFeedbackScreenshots](const nlohmann::json& params) -> nlohmann::json {
        if (tools3000::core::Logger::instance()) {
            tools3000::core::Logger::instance()->flush();
        }
        tools3000::core::FeedbackSubmissionInput in;
        in.feedbackType = jsonStringOr(params, "feedbackType", "bug");
        in.title = jsonStringOr(params, "title");
        in.description = jsonStringOr(params, "description");
        in.stepsToReproduce = jsonStringOr(params, "stepsToReproduce");
        in.contact = jsonStringOr(params, "contact");
        in.includeLogs = params.value("includeLogs", true);
        in.submitChannel = jsonStringOr(params, "submitChannel", "github");
        in.screenshotPath = jsonStringOr(params, "screenshotPath");
        in.screenshotDataUri = jsonStringOr(params, "screenshotDataUri");
        populateFeedbackScreenshots(params, in);
        const auto res = tools3000::core::FeedbackDiagnosticService::submitFeedback(in);
        return {
            {"ok", res.ok},
            {"mode", res.mode},
            {"requestedChannel", res.requestedChannel},
            {"relayFallbackReason", res.relayFallbackReason},
            {"bundleRequired", res.bundleRequired},
            {"trackingId", res.trackingId},
            {"issueNumber", res.issueNumber},
            {"issueUrl", res.issueUrl},
            {"exportedBundlePath", res.exportedBundlePath},
            {"exportedScreenshotPath", res.exportedScreenshotPath},
            {"exportedScreenshotPaths", res.exportedScreenshotPaths},
            {"copiedToClipboard", res.copiedToClipboard},
            {"markdownReport", res.markdownReport},
            {"errorMessage", res.errorMessage},
            {"totalRedactions", res.totalRedactions}
        };
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("feedback.revealBundle", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) return {{"success", false}};
        const bool ok = tools3000::core::WinUtils::openFolderAndSelectItem(
            tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
        return {{"success", ok}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("feedback.copyBundleFiles", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string bundleUtf8 = jsonStringOr(params, "bundlePath");
        const std::string shotUtf8 = jsonStringOr(params, "screenshotPath");
        if (bundleUtf8.empty() && shotUtf8.empty()) return {{"success", false}};
        const bool ok = tools3000::core::FeedbackDiagnosticService::copyDiagnosticFilesToClipboard(
            bundleUtf8.empty() ? std::filesystem::path{} : tools3000::core::WinUtils::utf8ToPath(bundleUtf8),
            shotUtf8.empty() ? std::filesystem::path{} : tools3000::core::WinUtils::utf8ToPath(shotUtf8));
        return {{"success", ok}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("feedback.openExternalUrl", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string url = jsonStringOr(params, "url");
        const std::string urlLower = tools3000::core::WinUtils::toLower(url);
        if (urlLower.rfind("https://github.com/yuan278501381/tools3000/", 0) != 0) {
            return {{"success", false}, {"error", "untrusted_url"}};
        }
        // 打开预填 GitHub Issue 页面前自动重刷单个 .zip 诊断包到剪贴板（截图已内置于 .zip），
        // 避免同时粘贴图片与 .zip 触发 GitHub Markdown 吞行导致 .zip 附件失效 404
        const std::string bundleUtf8 = jsonStringOr(params, "bundlePath");
        if (!bundleUtf8.empty()) {
            (void)tools3000::core::FeedbackDiagnosticService::copyDiagnosticFilesToClipboard(
                tools3000::core::WinUtils::utf8ToPath(bundleUtf8), {});
        }
        tools3000::core::WinUtils::openUrl(tools3000::core::WinUtils::utf8ToWstring(url));
        return {{"success", true}};
    });
    tools3000::core::registerFeedbackHistoryRpcHandlers();
    tools3000::ui::registerDataDirMigrationRpcHandlers(hwnd, TIMER_ID_EXIT_FOR_UPDATE);

    // 注册导出诊断日志 IPC 处理器（模态保存框 + 磁盘合并解压必须在异步池执行，严禁阻塞 UI 消息泵）
    tools3000::core::MessageBridge::instance().markMethodAsync("app.exportLogs");
    tools3000::core::MessageBridge::instance().registerHostHandler("app.exportLogs", [](const nlohmann::json& params) -> nlohmann::json {
        std::optional<std::filesystem::path> savePath;
        const std::string supplied = jsonStringOr(params, "path");
        if (!supplied.empty()) {
            savePath = tools3000::core::WinUtils::utf8ToWstring(supplied);
        } else {
            auto now = std::chrono::system_clock::now();
            auto in_time_t = std::chrono::system_clock::to_time_t(now);
            std::tm tmBuffer{};
            localtime_s(&tmBuffer, &in_time_t);
            std::wstring verW = tools3000::core::WinUtils::utf8ToWstring(tools3000::version::string());
            wchar_t defaultName[128];
            swprintf_s(defaultName, L"Tools3000_Logs_v%ls_%04d%02d%02d_%02d%02d%02d.log",
                       verW.c_str(),
                       tmBuffer.tm_year + 1900, tmBuffer.tm_mon + 1, tmBuffer.tm_mday,
                       tmBuffer.tm_hour, tmBuffer.tm_min, tmBuffer.tm_sec);

            tools3000::core::FileDialogRequest req;
            req.mode = tools3000::core::FileDialogMode::SaveFile;
            req.title = tools3000::core::trWCstr(L"导出 Tools3000 诊断日志", L"Export Tools3000 Diagnostic Logs");
            req.defaultExtension = L"log";
            req.defaultFileName = defaultName;
            req.filters = {
                {tools3000::core::trWCstr(L"日志文件 (*.log;*.txt)", L"Log Files (*.log;*.txt)"), L"*.log;*.txt"},
                {tools3000::core::trWCstr(L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
            };
            const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
            if (dlgRes.accepted && !dlgRes.selectedPath.empty()) {
                savePath = dlgRes.selectedPath;
            }
        }

        if (!savePath) {
            return {{"success", false}, {"cancelled", true}};
        }

        // 刷写日志缓存
        if (tools3000::core::Logger::instance()) {
            tools3000::core::Logger::instance()->flush();
        }

        std::filesystem::path target = *savePath;
        std::ofstream out(target, std::ios::out | std::ios::binary | std::ios::trunc);
        if (!out.is_open()) {
            return {
                {"success", false},
                {"error", tools3000::core::trUtf8Cstr("无法创建目标导出文件", "Failed to create target export file")}
            };
        }

        // 写入环境诊断头
        out << "=======================================================\n";
        out << " Tools3000 诊断日志导出报告\n";
        out << " 软件版本: " << tools3000::version::string() << "\n";
        out << " 进程 PID: " << GetCurrentProcessId() << "\n";
        out << "=======================================================\n\n";

        // 收集并排序所有当前存在的 .log 与归档 .log.gz 文件（防自吞噬循环 + UTF-8 安全文件名）
        std::filesystem::path logDir = tools3000::core::WinUtils::getLogDirectory();
        std::error_code ec;
        if (std::filesystem::exists(logDir, ec)) {
            struct LogCandidate {
                std::filesystem::path path;
                bool isGzip = false;
            };
            std::vector<LogCandidate> candidates;
            for (const auto& entry : std::filesystem::directory_iterator(logDir, ec)) {
                std::error_code entryEc;
                if (!entry.is_regular_file(entryEc)) {
                    continue;
                }
                const auto& filePath = entry.path();
                std::error_code eqEc;
                if (std::filesystem::equivalent(filePath, target, eqEc) && !eqEc) {
                    continue;
                }
                std::wstring lowerName = filePath.filename().wstring();
                if (!lowerName.empty()) {
                    CharLowerBuffW(lowerName.data(), static_cast<DWORD>(lowerName.size()));
                }
                if (lowerName.ends_with(L".log")) {
                    candidates.push_back({filePath, false});
                } else if (lowerName.ends_with(L".log.gz")) {
                    candidates.push_back({filePath, true});
                }
            }

            std::sort(candidates.begin(), candidates.end(), [](const LogCandidate& a, const LogCandidate& b) {
                return a.path.filename().wstring() < b.path.filename().wstring();
            });

            std::vector<char> chunkBuffer(64 * 1024);
            for (const auto& candidate : candidates) {
                out << ">>> File: "
                    << tools3000::core::WinUtils::wstringToUtf8(candidate.path.filename().wstring())
                    << " <<<\n";
                if (candidate.isGzip) {
                    gzFile gzIn = gzopen_w(candidate.path.c_str(), "rb");
                    if (gzIn) {
                        for (;;) {
                            const int n = gzread(gzIn, chunkBuffer.data(), static_cast<unsigned int>(chunkBuffer.size()));
                            if (n <= 0) {
                                break;
                            }
                            out.write(chunkBuffer.data(), n);
                        }
                        gzclose(gzIn);
                    }
                } else {
                    HANDLE hIn = CreateFileW(
                        candidate.path.c_str(),
                        GENERIC_READ,
                        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                        nullptr,
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL,
                        nullptr);
                    if (hIn != INVALID_HANDLE_VALUE) {
                        DWORD bytesRead = 0;
                        while (ReadFile(hIn, chunkBuffer.data(), static_cast<DWORD>(chunkBuffer.size()), &bytesRead, nullptr) &&
                               bytesRead > 0) {
                            out.write(chunkBuffer.data(), static_cast<std::streamsize>(bytesRead));
                        }
                        CloseHandle(hIn);
                    }
                }
                out << "\n\n";
            }
        }

        // 同步附带系统服务日志尾部（ProgramData\Tools3000\logs\Tools3000_Service.log，最多 512 KiB），
        // 避免排查机械盘索引、USN 追赶与服务内存占用时缺少后台服务第一手诊断上下文。
        {
            wchar_t progDataBuf[MAX_PATH]{};
            const DWORD pdLen = GetEnvironmentVariableW(L"ProgramData", progDataBuf, MAX_PATH);
            std::filesystem::path serviceLogPath = (pdLen > 0 && pdLen < MAX_PATH)
                ? (std::filesystem::path(progDataBuf) / L"Tools3000" / L"logs" / L"Tools3000_Service.log")
                : (std::filesystem::path(L"C:\\ProgramData\\Tools3000\\logs\\Tools3000_Service.log"));
            std::error_code svcEc;
            if (std::filesystem::is_regular_file(serviceLogPath, svcEc) && !svcEc) {
                HANDLE hSvc = CreateFileW(
                    serviceLogPath.c_str(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    nullptr,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    nullptr);
                if (hSvc != INVALID_HANDLE_VALUE) {
                    LARGE_INTEGER fileSize{};
                    constexpr LONGLONG kMaxServiceLogTailBytes = 512LL * 1024LL;
                    bool truncatedHead = false;
                    if (GetFileSizeEx(hSvc, &fileSize) && fileSize.QuadPart > kMaxServiceLogTailBytes) {
                        LARGE_INTEGER seekPos{};
                        seekPos.QuadPart = fileSize.QuadPart - kMaxServiceLogTailBytes;
                        if (SetFilePointerEx(hSvc, seekPos, nullptr, FILE_BEGIN)) {
                            truncatedHead = true;
                        }
                    }
                    out << ">>> File: Tools3000_Service.log (ProgramData"
                        << (truncatedHead ? ", tail 512 KiB" : "")
                        << ") <<<\n";
                    std::vector<char> svcBuf(64 * 1024);
                    DWORD bytesRead = 0;
                    bool skipPartialFirstLine = truncatedHead;
                    while (ReadFile(hSvc, svcBuf.data(), static_cast<DWORD>(svcBuf.size()), &bytesRead, nullptr) &&
                           bytesRead > 0) {
                        const char* ptr = svcBuf.data();
                        DWORD len = bytesRead;
                        if (skipPartialFirstLine) {
                            const void* nl = std::memchr(ptr, '\n', len);
                            if (nl) {
                                const size_t offset = static_cast<const char*>(nl) - ptr + 1;
                                ptr += offset;
                                len -= static_cast<DWORD>(offset);
                                skipPartialFirstLine = false;
                            } else {
                                continue;
                            }
                        }
                        if (len > 0) {
                            out.write(ptr, static_cast<std::streamsize>(len));
                        }
                    }
                    CloseHandle(hSvc);
                    out << "\n\n";
                }
            }
        }
        out.close();

        // 自动在用户配置的文件管理器中高亮选中导出的日志
        std::wstring targetStr = target.wstring();
        tools3000::core::WinUtils::openFolderAndSelectItem(targetStr);

        return {{"success", true}, {"path", tools3000::core::WinUtils::wstringToUtf8(targetStr)}};
    });

    // 注册应用一键热重启 IPC 处理器
    tools3000::core::MessageBridge::instance().registerHostHandler("app.restart", [hwnd](const nlohmann::json&) -> nlohmann::json {
        if (g_restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
            return {{"success", true}, {"alreadyRestarting", true}};
        }
        if (!launchSameIntegritySuccessor(true)) {
            const DWORD error = GetLastError();
            g_restartLaunchStarted.store(false, std::memory_order_release);
            return {{"success", false}, {"error", "failed to start successor"}, {"win32Error", error}};
        }
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        return {{"success", true}};
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("app.restartElevated", [hwnd](const nlohmann::json&) -> nlohmann::json {
        if (tools3000::core::WinUtils::isCurrentProcessElevated()) {
            return {{"success", true}, {"alreadyElevated", true}};
        }
        if (g_restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
            return {{"success", true}, {"alreadyRestarting", true}};
        }
        if (!launchElevatedSuccessor(true)) {
            const DWORD err = GetLastError();
            g_restartLaunchStarted.store(false, std::memory_order_release);
            return {
                {"success", false},
                {"cancelled", err == ERROR_CANCELLED},
                {"error", err == ERROR_CANCELLED ? "uac cancelled" : "failed to start elevated process"}
            };
        }
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        return {{"success", true}};
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("app.restartDemoted", [hwnd](const nlohmann::json&) -> nlohmann::json {
        if (!tools3000::core::WinUtils::isCurrentProcessElevated()) {
            return {{"success", true}, {"alreadyDemoted", true}};
        }
        if (g_restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
            return {{"success", true}, {"alreadyRestarting", true}};
        }
        if (!launchUnelevatedSuccessor(true)) {
            const DWORD error = GetLastError();
            g_restartLaunchStarted.store(false, std::memory_order_release);
            return {{"success", false}, {"error", "failed to start unelevated successor"},
                    {"win32Error", error}};
        }
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        return {{"success", true}};
    });

    // 注册托盘菜单 IPC 处理函数
    tools3000::core::MessageBridge::instance().registerHostHandler("tray.action", [hwnd](const nlohmann::json& params) -> nlohmann::json {
        const std::string action = jsonStringOr(params, "action");

        // 执行前先隐藏 GPUI 托盘菜单
        if (auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance(); gpui.isConnected()) {
            (void)gpui.sendCommand("tray", "hide", nlohmann::json::object());
        }

        if (action == "openSettings") {
            const std::string page = jsonStringOr(params, "page");
            showSettingsWindow(page);
        } else if (action == "openAbout") {
            showSettingsWindow("about");
        } else if (action == "search") {
            showSearchWindowForActiveEngine("", true);
        } else if (action == "todo") {
            if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)) {
                return {{"success", false}, {"error", "todo_module_disabled"}};
            }
            if (tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
                auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
                if (gpui.ensureConnected(4000)) {
                    gpui.grantForegroundToHost();
                    (void)gpui.sendCommand("todo", "show", nlohmann::json::object());
                    return {{"success", true}};
                }
            }
            tools3000::core::BuiltinCommandBus::instance().execute(tools3000::core::BuiltinCommand::OpenTodo);
        } else if (action == "clipboard") {
            tools3000::ui::activeClipboardPopupHost().show(GetModuleHandleW(nullptr));
        } else if (action == "screenshot") {
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionTriggerScreenshotEvent{});
        } else if (action == "recording") {
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionToggleRecordingEvent{});
        } else if (action == "screenAnnotator") {
            tools3000::ui::ScreenAnnotatorOverlay::instance().toggle();
        } else if (action == "pauseGesture") {
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionToggleGesturePauseEvent{});
        } else if (action == "emergencyFlush") {
            tools3000::core::RemoteMasterEngine::instance().flushModifiers(nullptr, true);
            return {{"success", true}};
        } else if (action == "restartElevated") {
            tools3000::core::ConfigManager::instance().set<bool>("/general/runAsAdmin", true);
            if (g_restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
                return {{"success", true}, {"alreadyRestarting", true}};
            }
            if (launchElevatedSuccessor(true)) {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            } else {
                const DWORD error = GetLastError();
                g_restartLaunchStarted.store(false, std::memory_order_release);
                return {{"success", false}, {"error", "failed to start elevated successor"},
                        {"win32Error", error}};
            }
        } else if (action == "restartDemoted") {
            tools3000::core::ConfigManager::instance().set<bool>("/general/runAsAdmin", false);
            if (g_restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
                return {{"success", true}, {"alreadyRestarting", true}};
            }
            if (!launchUnelevatedSuccessor(true)) {
                const DWORD error = GetLastError();
                g_restartLaunchStarted.store(false, std::memory_order_release);
                return {{"success", false}, {"error", "failed to start unelevated successor"},
                        {"win32Error", error}};
            }
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        } else if (action == "exit") {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        } else {
            return {{"success", false}, {"error", "unknown tray action"}};
        }
        return {{"success", true}};
    });

    // 5. 鼠标演示与特效 (Spotlight) Overlay 初始化与 IPC 注册
    tools3000::ui::SpotlightOverlay::instance().initialize(GetModuleHandleW(nullptr));
    tools3000::core::KeyboardHook::instance().setKeyboardActivityCallback([](DWORD vk, WPARAM wp) {
        tools3000::ui::SpotlightOverlay::instance().onKeyboardEvent(vk, wp);
    });
    // 将「光标聚光灯聚焦」正式纳入 HotkeyManager 单一事实源（支持任意快捷键与 Double+Ctrl/Alt/Shift，展示在快捷键总览）
    {
        auto& hm = tools3000::core::HotkeyManager::instance();
        hm.setExternalDoubleTapConflictChecker(nullptr);
        hm.setExternalDoubleTapYieldHandler(nullptr);

        auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
        tools3000::core::HotkeyDef initialDef{};
        if (!s.triggerHotkey.empty()) {
            if (auto parsed = tools3000::core::HotkeyDef::fromString(s.triggerHotkey)) {
                // 100% 零破坏兼容现有用户：若该热键已被其他插件/功能预先占用，绝不强行覆盖老用户的绑定
                const auto conflict = hm.checkConflict(*parsed, "Toggle Spotlight");
                if (conflict.hasConflict && conflict.conflictType == "internal") {
                    LOG_WARN("[Spotlight] Initial trigger hotkey '{}' is already bound to '{}'; leaving Spotlight shortcut unbound to preserve user bindings",
                             parsed->toString(), conflict.conflictWith);
                    s.triggerHotkey.clear();
                    s.triggerDoubleCtrl = false;
                    tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
                } else {
                    initialDef = *parsed;
                }
            }
        }
        hm.setHotkeyFeatureEnabled("Toggle Spotlight", s.enabled);
        hm.registerHotkey("Toggle Spotlight", initialDef, []() {
            const auto cur = tools3000::ui::SpotlightOverlay::instance().getSettings();
            if (!cur.enabled) return;
            auto toggleAction = []() {
                auto& spot = tools3000::ui::SpotlightOverlay::instance();
                if (!tools3000::ui::CinemaZoomEngine::instance().isActive() && spot.isSpotlightShowing()) {
                    spot.dismiss();
                } else {
                    spot.trigger();
                }
            };
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized()) {
                dispatcher.postDeferred(toggleAction);
            } else {
                toggleAction();
            }
        });
        hm.setHotkeyScope("Toggle Spotlight", "global");
        hm.setHotkeyArmed("Toggle Spotlight", s.enabled && !initialDef.isEmpty());
        tools3000::ui::SpotlightOverlay::instance().setHotkeyManagedByManager(true);
    }
    tools3000::core::MouseHook::instance().setPreInterceptor(
        [](int /*nCode*/, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
            // 鼠标任意按键点击或滚轮立即通过 1ns 原子标记熔断修饰键双击状态机，防 Ctrl+点击/滚轮误触
            if (wParam == WM_LBUTTONDOWN || wParam == WM_RBUTTONDOWN ||
                wParam == WM_MBUTTONDOWN || wParam == WM_XBUTTONDOWN ||
                wParam == WM_MOUSEWHEEL) {
                tools3000::core::KeyboardHook::instance().notifyMouseActivity();
            }
            // Issue #164：电影放大活跃期按住 Alt+左键拖动即时瞬态画圈标记（普通左键 100% 穿透）
            if (wParam == WM_LBUTTONDOWN || wParam == WM_MOUSEMOVE || wParam == WM_LBUTTONUP) {
                if (tools3000::ui::ScreenAnnotatorOverlay::instance().handleZoomQuickDrawMouseEvent(wParam, data.pt)) {
                    return true;
                }
            }
            if (wParam != WM_MOUSEWHEEL) {
                return false;
            }
            if (!tools3000::ui::CinemaZoomEngine::instance().isWheelAdjustActive()) {
                return false;
            }
            if ((GetAsyncKeyState(VK_CONTROL) & 0x8000) == 0) {
                return false;
            }
            const int wheelDelta = GET_WHEEL_DELTA_WPARAM(data.mouseData);
            if (wheelDelta == 0) {
                return false;
            }
            tools3000::ui::CinemaZoomEngine::instance().adjustZoomByWheel(wheelDelta);
            return true;
        });

    tools3000::core::EventBus::instance().subscribe<tools3000::core::SpotlightStateChangedEvent>(
        [](const tools3000::core::SpotlightStateChangedEvent& e) {
            auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
            s.enabled = e.enabled;
            tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
            auto& hm = tools3000::core::HotkeyManager::instance();
            hm.setHotkeyFeatureEnabled("Toggle Spotlight", e.enabled);
            hm.setHotkeyArmed("Toggle Spotlight", e.enabled && !s.triggerHotkey.empty());
            tools3000::core::MessageBridge::instance().pushEvent(
                "hotkeys:changed", {{"name", "Toggle Spotlight"}, {"armed", e.enabled && !s.triggerHotkey.empty()}});
            if (!e.enabled) {
                tools3000::ui::SpotlightOverlay::instance().dismiss();
            }
        }
    );

    tools3000::core::EventBus::instance().subscribe<tools3000::core::SpotlightHotkeyChangedEvent>(
        [](const tools3000::core::SpotlightHotkeyChangedEvent& e) {
            auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
            if (s.triggerHotkey != e.triggerHotkey || s.triggerDoubleCtrl != !e.triggerHotkey.empty()) {
                s.triggerHotkey = e.triggerHotkey;
                s.triggerDoubleCtrl = !e.triggerHotkey.empty();
                tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
            }
            tools3000::core::HotkeyManager::instance().setHotkeyArmed(
                "Toggle Spotlight", s.enabled && !e.triggerHotkey.empty());
        }
    );

    tools3000::core::MessageBridge::instance().registerHostHandler("spotlight.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
        return {
            {"enabled", s.enabled},
            {"triggerDoubleCtrl", s.triggerDoubleCtrl},
            {"triggerHotkey", s.triggerHotkey},
            {"triggerShakeMouse", s.triggerShakeMouse},
            {"autoBypassFullscreen", s.autoBypassFullscreen},
            {"spotlightColor", s.spotlightColor},
            {"spotlightSize", s.spotlightSize},
            {"animationDurationMs", s.animationDurationMs},
            {"holdDurationMs", s.holdDurationMs},
            {"shakeThreshold", s.shakeThreshold},
            {"shakeMinDistance", s.shakeMinDistance},
            {"spotlightAnimStyle", s.spotlightAnimStyle},
            {"doubleCtrlMode", s.doubleCtrlMode},
            {"zoomLevel", s.zoomLevel},
            {"zoomFollowCursor", s.zoomFollowCursor},
            {"zoomWheelAdjust", s.zoomWheelAdjust},
            {"clickRippleEnabled", s.clickRippleEnabled},
            {"clickRippleStyle", s.clickRippleStyle},
            {"mouseTrailEnabled", s.mouseTrailEnabled},
            {"mouseTrailStyle", s.mouseTrailStyle},
            {"mouseTrailColorMode", s.mouseTrailColorMode},
            {"leftClickColor", s.leftClickColor},
            {"rightClickColor", s.rightClickColor},
            {"middleClickColor", s.middleClickColor}
        };
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("spotlight.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
        const bool enabledProvided = params.contains("enabled") && params["enabled"].is_boolean();
        if (enabledProvided) {
            s.enabled = params["enabled"].get<bool>();
        }

        bool hotkeyChanged = false;
        std::string desiredHotkey = s.triggerHotkey;
        if (params.contains("triggerHotkey") && params["triggerHotkey"].is_string()) {
            desiredHotkey = params["triggerHotkey"].get<std::string>();
            hotkeyChanged = true;
        } else if (params.contains("triggerDoubleCtrl") && params["triggerDoubleCtrl"].is_boolean()) {
            const bool wantTrigger = params["triggerDoubleCtrl"].get<bool>();
            if (!wantTrigger) {
                desiredHotkey.clear();
                hotkeyChanged = true;
            } else if (desiredHotkey.empty()) {
                desiredHotkey = "Double+Ctrl";
                hotkeyChanged = true;
            }
        }

        if (hotkeyChanged) {
            auto& hm = tools3000::core::HotkeyManager::instance();
            if (desiredHotkey.empty()) {
                hm.clearHotkey("Toggle Spotlight");
                tools3000::core::ConfigManager::instance().set("/hotkeys/Toggle Spotlight", "");
                s.triggerHotkey.clear();
                s.triggerDoubleCtrl = false;
            } else {
                const auto parsed = tools3000::core::HotkeyDef::fromString(desiredHotkey);
                if (!parsed || !parsed->isSafe()) {
                    return {{"success", false}, {"error", "invalid hotkey"}};
                }
                const auto conflict = hm.checkConflict(*parsed, "Toggle Spotlight");
                if (conflict.hasConflict) {
                    return {
                        {"success", false},
                        {"error", conflict.conflictWith.empty()
                            ? tools3000::core::UiI18n::trUtf8("快捷键已被占用", "Shortcut is already in use")
                            : conflict.conflictWith},
                        {"conflictType", conflict.conflictType},
                        {"conflictWith", conflict.conflictWith}
                    };
                }
                if (!hm.rebindHotkey("Toggle Spotlight", *parsed)) {
                    const auto retryConflict = hm.checkConflict(*parsed, "Toggle Spotlight");
                    return {
                        {"success", false},
                        {"error", retryConflict.conflictWith.empty()
                            ? tools3000::core::UiI18n::trUtf8("快捷键已被其他程序或系统占用", "Shortcut is occupied by another app or the system")
                            : retryConflict.conflictWith},
                        {"conflictType", retryConflict.conflictType},
                        {"conflictWith", retryConflict.conflictWith}
                    };
                }
                const std::string canonical = parsed->toString();
                tools3000::core::ConfigManager::instance().set("/hotkeys/Toggle Spotlight", canonical);
                s.triggerHotkey = canonical;
                s.triggerDoubleCtrl = true;
            }
            hm.setHotkeyFeatureEnabled("Toggle Spotlight", s.enabled);
            hm.setHotkeyArmed("Toggle Spotlight", s.enabled && !s.triggerHotkey.empty());
        } else if (enabledProvided) {
            auto& hm = tools3000::core::HotkeyManager::instance();
            hm.setHotkeyFeatureEnabled("Toggle Spotlight", s.enabled);
            hm.setHotkeyArmed("Toggle Spotlight", s.enabled && !s.triggerHotkey.empty());
        }

        if (params.contains("triggerShakeMouse") && params["triggerShakeMouse"].is_boolean()) s.triggerShakeMouse = params["triggerShakeMouse"].get<bool>();
        if (params.contains("autoBypassFullscreen") && params["autoBypassFullscreen"].is_boolean()) s.autoBypassFullscreen = params["autoBypassFullscreen"].get<bool>();
        if (params.contains("spotlightColor") && params["spotlightColor"].is_string()) s.spotlightColor = params["spotlightColor"].get<std::string>();
        if (params.contains("spotlightSize") && params["spotlightSize"].is_number()) s.spotlightSize = params["spotlightSize"].get<int>();
        if (params.contains("animationDurationMs") && params["animationDurationMs"].is_number()) s.animationDurationMs = params["animationDurationMs"].get<int>();
        if (params.contains("holdDurationMs") && params["holdDurationMs"].is_number()) s.holdDurationMs = params["holdDurationMs"].get<int>();
        if (params.contains("shakeThreshold") && params["shakeThreshold"].is_number()) s.shakeThreshold = params["shakeThreshold"].get<int>();
        if (params.contains("shakeMinDistance") && params["shakeMinDistance"].is_number()) s.shakeMinDistance = params["shakeMinDistance"].get<int>();
        if (params.contains("spotlightAnimStyle") && params["spotlightAnimStyle"].is_string()) s.spotlightAnimStyle = params["spotlightAnimStyle"].get<std::string>();
        if (params.contains("doubleCtrlMode") && params["doubleCtrlMode"].is_string()) s.doubleCtrlMode = params["doubleCtrlMode"].get<std::string>();
        if (params.contains("zoomLevel") && params["zoomLevel"].is_number()) s.zoomLevel = params["zoomLevel"].get<float>();
        if (params.contains("zoomFollowCursor") && params["zoomFollowCursor"].is_boolean()) s.zoomFollowCursor = params["zoomFollowCursor"].get<bool>();
        if (params.contains("zoomWheelAdjust") && params["zoomWheelAdjust"].is_boolean()) s.zoomWheelAdjust = params["zoomWheelAdjust"].get<bool>();

        if (params.contains("clickRippleEnabled") && params["clickRippleEnabled"].is_boolean()) s.clickRippleEnabled = params["clickRippleEnabled"].get<bool>();
        if (params.contains("clickRippleStyle") && params["clickRippleStyle"].is_string()) s.clickRippleStyle = params["clickRippleStyle"].get<std::string>();
        if (params.contains("mouseTrailEnabled") && params["mouseTrailEnabled"].is_boolean()) s.mouseTrailEnabled = params["mouseTrailEnabled"].get<bool>();
        if (params.contains("mouseTrailStyle") && params["mouseTrailStyle"].is_string()) s.mouseTrailStyle = params["mouseTrailStyle"].get<std::string>();
        if (params.contains("mouseTrailColorMode") && params["mouseTrailColorMode"].is_string()) s.mouseTrailColorMode = params["mouseTrailColorMode"].get<std::string>();
        if (params.contains("leftClickColor") && params["leftClickColor"].is_string()) s.leftClickColor = params["leftClickColor"].get<std::string>();
        if (params.contains("rightClickColor") && params["rightClickColor"].is_string()) s.rightClickColor = params["rightClickColor"].get<std::string>();
        if (params.contains("middleClickColor") && params["middleClickColor"].is_string()) s.middleClickColor = params["middleClickColor"].get<std::string>();

        tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
        if (enabledProvided || hotkeyChanged) {
            tools3000::core::MessageBridge::instance().pushEvent("spotlight:stateChanged", {
                {"enabled", s.enabled},
                {"triggerHotkey", s.triggerHotkey},
                {"triggerDoubleCtrl", s.triggerDoubleCtrl},
            });
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
                {"name", "Toggle Spotlight"},
                {"shortcut", s.triggerHotkey},
            });
        }
        if (enabledProvided) {
            tools3000::core::MessageBridge::instance().pushEvent("plugins:changed", {{"id", "spotlight"}, {"enabled", s.enabled}});
        }
        return {
            {"success", true},
            {"triggerHotkey", s.triggerHotkey},
            {"triggerDoubleCtrl", s.triggerDoubleCtrl}
        };
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("spotlight.trigger", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::ui::SpotlightOverlay::instance().trigger();
        return {{"success", true}};
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("spotlight.dismiss", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::ui::SpotlightOverlay::instance().dismiss();
        return {{"success", true}};
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("spotlight.resetDefaults", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::ui::SpotlightOverlay::instance().resetDefaults();
        auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
        auto& hm = tools3000::core::HotkeyManager::instance();
        const auto defaultDef = tools3000::core::HotkeyDef::fromString("Double+Ctrl");
        bool boundDefault = false;
        if (defaultDef) {
            const auto conflict = hm.checkConflict(*defaultDef, "Toggle Spotlight");
            if (!conflict.hasConflict && hm.rebindHotkey("Toggle Spotlight", *defaultDef)) {
                boundDefault = true;
            }
        }
        if (boundDefault) {
            s.triggerHotkey = "Double+Ctrl";
            s.triggerDoubleCtrl = true;
        } else {
            hm.clearHotkey("Toggle Spotlight");
            s.triggerHotkey.clear();
            s.triggerDoubleCtrl = false;
        }
        tools3000::core::ConfigManager::instance().set("/hotkeys/Toggle Spotlight", s.triggerHotkey);
        hm.setHotkeyFeatureEnabled("Toggle Spotlight", s.enabled);
        hm.setHotkeyArmed("Toggle Spotlight", s.enabled && !s.triggerHotkey.empty());
        tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
        tools3000::core::MessageBridge::instance().pushEvent("spotlight:stateChanged", {
            {"enabled", s.enabled},
            {"triggerHotkey", s.triggerHotkey},
            {"triggerDoubleCtrl", s.triggerDoubleCtrl},
        });
        tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
            {"name", "Toggle Spotlight"},
            {"shortcut", s.triggerHotkey},
        });
        return {{"success", true}, {"triggerHotkey", s.triggerHotkey}};
    });

    // 5.2. 屏幕实时画图 / 标注子系统 (ScreenAnnotatorOverlay) 初始化、全局热键与 IPC 注册
    {
        auto& annot = tools3000::ui::ScreenAnnotatorOverlay::instance();
        annot.initialize(GetModuleHandleW(nullptr));
        const auto annotSettings = annot.getSettings();
        auto& hm = tools3000::core::HotkeyManager::instance();
        auto& cfg = tools3000::core::ConfigManager::instance();
        const std::string hkCfgPath = std::string("/hotkeys/") + tools3000::ui::kScreenAnnotatorHotkeyName;
        tools3000::core::HotkeyDef initialDef{};
        if (cfg.has(hkCfgPath)) {
            const std::string saved = cfg.get<std::string>(hkCfgPath, "");
            if (!saved.empty()) {
                if (auto parsed = tools3000::core::HotkeyDef::fromString(saved)) {
                    initialDef = *parsed;
                }
            }
        } else if (auto parsed = tools3000::core::HotkeyDef::fromString(tools3000::ui::kDefaultScreenAnnotatorHotkey)) {
            const auto conflict = hm.checkConflict(*parsed, tools3000::ui::kScreenAnnotatorHotkeyName);
            if (!conflict.hasConflict || conflict.conflictType != "internal") {
                initialDef = *parsed;
            } else {
                LOG_WARN("[ScreenAnnotator] Default hotkey '{}' conflicts with '{}'; leaving unbound",
                         parsed->toString(), conflict.conflictWith);
            }
        }
        hm.setHotkeyFeatureEnabled(tools3000::ui::kScreenAnnotatorHotkeyName, annotSettings.enabled);
        hm.registerHotkey(tools3000::ui::kScreenAnnotatorHotkeyName, initialDef, []() {
            if (!tools3000::ui::ScreenAnnotatorOverlay::instance().getSettings().enabled) return;
            tools3000::ui::ScreenAnnotatorOverlay::instance().toggle();
        });
        hm.setHotkeyScope(tools3000::ui::kScreenAnnotatorHotkeyName, "global");
        hm.setHotkeyArmed(tools3000::ui::kScreenAnnotatorHotkeyName, annotSettings.enabled && !initialDef.isEmpty());
    }
    tools3000::core::MessageBridge::instance().registerHostHandler("screenAnnotator.toggle", [](const nlohmann::json&) -> nlohmann::json {
        auto& annot = tools3000::ui::ScreenAnnotatorOverlay::instance();
        annot.toggle();
        nlohmann::json res = annot.getStateJson();
        res["success"] = true;
        return res;
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("screenAnnotator.clear", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::ui::ScreenAnnotatorOverlay::instance().clearAll();
        return {{"success", true}};
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("screenAnnotator.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::ui::ScreenAnnotatorOverlay::instance().getStateJson();
    });
    tools3000::core::MessageBridge::instance().registerHostHandler("screenAnnotator.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        auto& annot = tools3000::ui::ScreenAnnotatorOverlay::instance();
        annot.updateSettingsFromJson(params);
        const auto cur = annot.getSettings();
        auto& hm = tools3000::core::HotkeyManager::instance();
        const auto hkDef = hm.getHotkeyDef(tools3000::ui::kScreenAnnotatorHotkeyName);
        const bool armed = cur.enabled && hkDef.has_value() && !hkDef->isEmpty();
        hm.setHotkeyFeatureEnabled(tools3000::ui::kScreenAnnotatorHotkeyName, cur.enabled);
        hm.setHotkeyArmed(tools3000::ui::kScreenAnnotatorHotkeyName, armed);
        if (params.contains("enabled")) {
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
                {"name", tools3000::ui::kScreenAnnotatorHotkeyName},
                {"armed", armed},
            });
        }
        nlohmann::json res = annot.getStateJson();
        res["success"] = true;
        return res;
    });

    // 5.5. 远程协助主控单边增强引擎 (沉浸热键直通、修饰键急救冲刷、输入法智能脱敏)
    try {
        tools3000::core::RemoteMasterEngine::instance().initialize();
    } catch (const std::exception& e) {
        LOG_ERROR("[RemoteMaster] Failed to initialize: {}", e.what());
    } catch (...) {
        LOG_ERROR("[RemoteMaster] Failed to initialize: unknown exception");
    }
    tools3000::core::KeyboardHook::instance().setLowLevelKeyInterceptor([](const KBDLLHOOKSTRUCT& data, WPARAM wp) -> bool {
        if (tools3000::core::RemoteMasterEngine::instance().onLowLevelKeyboardEvent(data, wp)) {
            return true;
        }
        auto& kh = tools3000::core::KeyboardHook::instance();
        if (!kh.isFullscreenSuspended() && !kh.isRemoteSuspended() &&
            !g_foregroundGloballyExcluded.load(std::memory_order_acquire) &&
            !kh.isAnyCaptureOverlayVisible() && !kh.isNativeCaptureActive()) {
            if (tools3000::clipboard::ClipboardManager::instance().handlePasteQueueLowLevelKey(data, wp)) {
                return true;
            }
            auto& remapper = tools3000::keyboard_remapper::KeyboardRemapper::instance();
            if (remapper.isEnabled()) {
                return remapper.handleLowLevelKey(data, wp);
            }
        }
        return false;
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("remote.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::RemoteMasterEngine::instance().getSettings().toJson();
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("remote.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid payload"}};
        }
        auto s = tools3000::core::RemoteMasterEngine::instance().getSettings();
        if (params.contains("emergencyShortcut")) {
            if (!params["emergencyShortcut"].is_string()) {
                return {{"success", false}, {"error", "invalid_emergency_shortcut"}};
            }
            const std::string rawEmergency = params["emergencyShortcut"].get<std::string>();
            if (!rawEmergency.empty()) {
                const auto parsedEm = tools3000::core::RemoteMasterEngine::parseEmergencyShortcut(rawEmergency);
                if (!parsedEm.valid) {
                    return {
                        {"success", false},
                        {"error", "invalid_emergency_shortcut"},
                        {"conflictType", "unsafe"},
                        {"hotkey", rawEmergency}
                    };
                }
                tools3000::core::ModKey mods = tools3000::core::ModKey::None;
                if (parsedEm.ctrl)  mods = mods | tools3000::core::ModKey::Ctrl;
                if (parsedEm.alt)   mods = mods | tools3000::core::ModKey::Alt;
                if (parsedEm.shift) mods = mods | tools3000::core::ModKey::Shift;
                if (parsedEm.win)   mods = mods | tools3000::core::ModKey::Win;
                const tools3000::core::HotkeyDef emDef{mods, parsedEm.vk, false};
                if (tools3000::core::HotkeyManager::classifySafety(emDef) ==
                    tools3000::core::HotkeySafetyLevel::HardBlocked) {
                    return {
                        {"success", false},
                        {"error", "system_reserved_hotkey"},
                        {"safetyLevel", "hard_blocked"},
                        {"conflictType", "unsafe"},
                        {"hotkey", rawEmergency}
                    };
                }
                if (const auto err = tools3000::core::HotkeyConflictValidator::validateRemoteEmergencyShortcut(emDef)) {
                    return *err;
                }
                s.emergencyShortcut = emDef.toString();
            } else {
                s.emergencyShortcut.clear();
            }
        }
        if (params.contains("enabled") && params["enabled"].is_boolean()) {
            s.enabled = params["enabled"].get<bool>();
        }
        if (params.contains("hotkeyTunnelEnabled") && params["hotkeyTunnelEnabled"].is_boolean()) s.hotkeyTunnelEnabled = params["hotkeyTunnelEnabled"].get<bool>();
        if (params.contains("emergencyFlushEnabled") && params["emergencyFlushEnabled"].is_boolean()) s.emergencyFlushEnabled = params["emergencyFlushEnabled"].get<bool>();
        if (params.contains("doubleRightCtrlTrigger") && params["doubleRightCtrlTrigger"].is_boolean()) s.doubleRightCtrlTrigger = params["doubleRightCtrlTrigger"].get<bool>();
        if (params.contains("imeSanitizerEnabled") && params["imeSanitizerEnabled"].is_boolean()) s.imeSanitizerEnabled = params["imeSanitizerEnabled"].get<bool>();
        if (params.contains("targetProcesses") && params["targetProcesses"].is_array()) {
            s.targetProcesses.clear();
            for (const auto& item : params["targetProcesses"]) {
                if (item.is_string()) s.targetProcesses.push_back(item.get<std::string>());
            }
        }
        if (params.contains("targetClasses") && params["targetClasses"].is_array()) {
            s.targetClasses.clear();
            for (const auto& item : params["targetClasses"]) {
                if (item.is_string()) s.targetClasses.push_back(item.get<std::string>());
            }
        }
        tools3000::core::RemoteMasterEngine::instance().updateSettings(s);
        return {{"success", true}};
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("remote.emergencyFlush", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::core::RemoteMasterEngine::instance().flushModifiers(nullptr, true);
        return {{"success", true}};
    });

    // 5.6. 轻量持久化剪贴板历史引擎 (Rust 存储检索内核 + Win32 0% CPU 事件监听 + 极速面板 + 粘贴队列)
    //      启动传入 deferDiskLoad=true：主线程 0 磁盘读盘、毫秒挂接监听不漏抓；若功能开关关闭则完全 0 触盘。
    {
        auto& clipMgr = tools3000::clipboard::ClipboardManager::instance();
        clipMgr.initialize(GetModuleHandleW(nullptr), {}, true);
        clipMgr.setChangeNotifier([](const std::string& envelope) {
            tools3000::ui::activeClipboardPopupHost().pushEventJson(envelope);
        });

        auto syncPasteQueueOverlayConfig = []() {
            const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
            tools3000::ui::PasteQueueOverlay::DisplayConfig cfg{};
            cfg.showOverlay = s.enabled && s.pasteQueueShowOverlay;
            cfg.hijackCtrlV = s.pasteQueueHijackCtrlV;
            cfg.pasteHotkey = s.pasteQueuePasteHotkey;
            cfg.recordHotkey = s.pasteQueueRecordHotkey;
            tools3000::ui::PasteQueueOverlay::instance().updateDisplayConfig(cfg);
        };

        auto registerClipboardHotkey = [syncPasteQueueOverlayConfig]() {
            const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
            auto& hm = tools3000::core::HotkeyManager::instance();
            hm.unregisterHotkey("Toggle Clipboard");
            hm.unregisterHotkey("Paste Queue Next");
            hm.unregisterHotkey("Toggle Paste Queue Recording");
            hm.unregisterHotkey("Paste Queue Auto-Fill Tab");
            syncPasteQueueOverlayConfig();
            if (!s.enabled) return;

            auto resolveDef = [](const std::string& raw) -> tools3000::core::HotkeyDef {
                if (raw.empty()) return tools3000::core::HotkeyDef{};
                auto parsed = tools3000::core::HotkeyDef::fromString(raw);
                return parsed ? *parsed : tools3000::core::HotkeyDef{};
            };

            hm.registerHotkey("Toggle Clipboard", resolveDef(s.hotkey), []() {
                if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) return;
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    tools3000::ui::activeClipboardPopupHost().toggle(GetModuleHandleW(nullptr));
                });
            });

            hm.registerHotkey("Paste Queue Next", resolveDef(s.pasteQueuePasteHotkey), []() {
                if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) return;
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    auto& clipHost = tools3000::ui::activeClipboardPopupHost();
                    const HWND target = clipHost.isVisible()
                        ? clipHost.resolvePasteTargetHwnd()
                        : GetForegroundWindow();
                    if (!tools3000::clipboard::ClipboardManager::instance().pasteNextFromQueue(target)) {
                        const auto st = tools3000::clipboard::ClipboardManager::instance().getSettings();
                        const std::wstring recKey = tools3000::core::WinUtils::utf8ToWstring(
                            st.pasteQueueRecordHotkey.empty() ? "Alt+Shift+Q" : st.pasteQueueRecordHotkey);
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            tools3000::core::trFmtW(
                                L"粘贴队列为空：按 {0} 连复制入队，或在剪贴板多选入队",
                                L"Paste queue is empty: press {0} to record copies or select items in Clipboard",
                                {recKey})
                        });
                    }
                });
            }, /*preferHook=*/true);

            hm.registerHotkey("Toggle Paste Queue Recording", resolveDef(s.pasteQueueRecordHotkey), []() {
                if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) return;
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    const bool rec = tools3000::clipboard::ClipboardManager::instance().togglePasteQueueRecording();
                    const auto st = tools3000::clipboard::ClipboardManager::instance().getSettings();
                    if (!st.pasteQueueShowOverlay) {
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            rec
                                ? tools3000::core::trW(L"已开启粘贴队列录制：连续 Ctrl+C 自动入队",
                                                       L"Paste queue recording ON: press Ctrl+C to enqueue")
                                : tools3000::core::trW(L"已停止粘贴队列录制", L"Paste queue recording stopped")
                        });
                    }
                });
            });

            hm.registerHotkey("Paste Queue Auto-Fill Tab", resolveDef(s.pasteQueueAutoFillHotkey), []() {
                if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) return;
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
                    const auto snap = mgr.getPasteQueueSnapshot();
                    if (snap.autoFilling) {
                        mgr.stopPasteQueueAutoFill();
                        return;
                    }
                    auto& clipHost = tools3000::ui::activeClipboardPopupHost();
                    const HWND target = clipHost.isVisible()
                        ? clipHost.resolvePasteTargetHwnd()
                        : GetForegroundWindow();
                    if (!mgr.startPasteQueueAutoFillTab(target)) {
                        const auto st = mgr.getSettings();
                        const std::wstring recKey = tools3000::core::WinUtils::utf8ToWstring(
                            st.pasteQueueRecordHotkey.empty() ? "Alt+Shift+Q" : st.pasteQueueRecordHotkey);
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            tools3000::core::trFmtW(
                                L"粘贴队列为空：按 {0} 连复制入队，或在剪贴板多选入队",
                                L"Paste queue is empty: press {0} to record copies or select items in Clipboard",
                                {recKey})
                        });
                    }
                });
            });
        };
        registerClipboardHotkey();

        tools3000::core::EventBus::instance().subscribe<tools3000::core::ClipboardStateChangedEvent>(
            [registerClipboardHotkey](const tools3000::core::ClipboardStateChangedEvent& e) {
                tools3000::clipboard::ClipboardManager::instance().setEnabled(e.enabled);
                if (!e.enabled) {
                    tools3000::clipboard::ClipboardManager::instance().clearPasteQueue();
                    tools3000::core::MainThreadDispatcher::instance().post([]() {
                        tools3000::ui::SlintClipboardWindow::instance().cancelStartupWarmup();
                        tools3000::ui::activeClipboardPopupHost().hide();
                        tools3000::ui::destroyAllClipboardPopupHosts();
                        tools3000::ui::PasteQueueOverlay::instance().hideNow();
                    });
                } else {
                    tools3000::core::MainThreadDispatcher::instance().post([]() {
                        tools3000::ui::SlintClipboardWindow::instance().scheduleStartupWarmupIfEnabled();
                    });
                }
                registerClipboardHotkey();
                tools3000::core::MessageBridge::instance().pushEvent(
                    "hotkeys:changed", {{"source", "clipboard"}, {"enabled", e.enabled}});
            });

        tools3000::core::EventBus::instance().subscribe<tools3000::core::ClipboardHotkeysChangedEvent>(
            [syncPasteQueueOverlayConfig](const tools3000::core::ClipboardHotkeysChangedEvent& e) {
                auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
                bool changed = false;
                if (e.hasHotkey && s.hotkey != e.hotkey) {
                    s.hotkey = e.hotkey;
                    changed = true;
                }
                if (e.hasPasteQueuePasteHotkey && s.pasteQueuePasteHotkey != e.pasteQueuePasteHotkey) {
                    s.pasteQueuePasteHotkey = e.pasteQueuePasteHotkey;
                    changed = true;
                }
                if (e.hasPasteQueueRecordHotkey && s.pasteQueueRecordHotkey != e.pasteQueueRecordHotkey) {
                    s.pasteQueueRecordHotkey = e.pasteQueueRecordHotkey;
                    changed = true;
                }
                if (e.hasPasteQueueAutoFillHotkey && s.pasteQueueAutoFillHotkey != e.pasteQueueAutoFillHotkey) {
                    s.pasteQueueAutoFillHotkey = e.pasteQueueAutoFillHotkey;
                    changed = true;
                }
                if (changed) {
                    (void)tools3000::clipboard::ClipboardManager::instance().updateSettings(s);
                    syncPasteQueueOverlayConfig();
                }
            });

        auto& mb = tools3000::core::MessageBridge::instance();
        mb.registerHostHandler("clipboard.getSettings", [](const nlohmann::json&) -> nlohmann::json {
            const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
            return {
                {"enabled", s.enabled},
                {"hotkey", s.hotkey},
                {"maxItems", s.maxItems},
                {"maxDays", s.maxDays},
                {"trashRetentionDays", s.trashRetentionDays},
                {"maxImageMb", s.maxImageMb},
                {"autoPaste", s.autoPaste},
                {"plainTextByDefault", s.plainTextByDefault},
                {"captureImages", s.captureImages},
                {"captureFiles", s.captureFiles},
                {"hidePinnedInOtherCategories", s.hidePinnedInOtherCategories},
                {"hideOnBlur", s.hideOnBlur},
                {"hideOnPaste", s.hideOnPaste},
                {"hideOnPin", s.hideOnPin},
                {"dedupEnabled", s.dedupEnabled},
                {"promoteOnPaste", s.promoteOnPaste},
                {"keepOpenAfterDrag", s.keepOpenAfterDrag},
                {"singleClickPaste", s.singleClickPaste},
                {"autoFocusSearchOnShow", s.autoFocusSearchOnShow},
                {"listDensity", s.listDensity},
                {"rememberDensityPerCategory", s.rememberDensityPerCategory}, {"densityScopeHintDismissed", s.densityScopeHintDismissed || s.rememberDensityPerCategory},
                {"listDensityByCategory", tools3000::clipboard::ClipboardManager::listDensityByCategoryToJson(s.listDensityByCategory)},
                {"hasLastAnchor", s.hasLastAnchor}, {"lastX", s.lastX}, {"lastY", s.lastY}, {"lastMonitorDevice", s.lastMonitorDevice},
                {"showPreviewPane", s.showPreviewPane},
                {"minimalMode", s.minimalMode},
                {"hoverPreviewMode", s.hoverPreviewMode},
                {"windowPositionMode", s.windowPositionMode},
                {"windowWidthDip", s.windowWidthDip},
                {"singlePaneWidthDip", s.singlePaneWidthDip},
                {"splitPaneWidthDip", s.splitPaneWidthDip},
                {"windowHeightDip", s.windowHeightDip},
                {"hasFixedAnchor", s.hasFixedAnchor},
                {"fixedX", s.fixedX},
                {"fixedY", s.fixedY},
                {"fixedMonitorDevice", s.fixedMonitorDevice},
                {"lockWindowBounds", s.lockWindowBounds},
                {"excludedApps", s.excludedApps},
                {"pasteQueuePasteHotkey", s.pasteQueuePasteHotkey},
                {"pasteQueueRecordHotkey", s.pasteQueueRecordHotkey},
                {"pasteQueueAutoFillHotkey", s.pasteQueueAutoFillHotkey},
                {"pasteQueueHijackCtrlV", s.pasteQueueHijackCtrlV},
                {"pasteQueueShowOverlay", s.pasteQueueShowOverlay},
                {"pasteQueueTabDelayMs", s.pasteQueueTabDelayMs},
                {"pinPasteHotkey", tools3000::core::HotkeyManager::instance().resolveHotkeyDisplayString("Pin Paste", "F3")}
            };
        });

        mb.registerHostHandler("clipboard.updateSettings", [registerClipboardHotkey, syncPasteQueueOverlayConfig](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) return {{"success", false}, {"error", "invalid payload"}};
            auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
            const bool enabledProvided = params.contains("enabled") && params["enabled"].is_boolean();
            if (enabledProvided) s.enabled = params["enabled"].get<bool>();
            if (params.contains("maxItems") && params["maxItems"].is_number_integer()) s.maxItems = params["maxItems"].get<int>();
            if (params.contains("maxDays") && params["maxDays"].is_number_integer()) s.maxDays = params["maxDays"].get<int>();
            if (params.contains("trashRetentionDays") && params["trashRetentionDays"].is_number_integer()) s.trashRetentionDays = params["trashRetentionDays"].get<int>();
            if (params.contains("maxImageMb") && params["maxImageMb"].is_number_integer()) s.maxImageMb = params["maxImageMb"].get<int>();
            if (params.contains("autoPaste") && params["autoPaste"].is_boolean()) s.autoPaste = params["autoPaste"].get<bool>();
            if (params.contains("plainTextByDefault") && params["plainTextByDefault"].is_boolean()) s.plainTextByDefault = params["plainTextByDefault"].get<bool>();
            if (params.contains("captureImages") && params["captureImages"].is_boolean()) s.captureImages = params["captureImages"].get<bool>();
            if (params.contains("captureFiles") && params["captureFiles"].is_boolean()) s.captureFiles = params["captureFiles"].get<bool>();
            if (params.contains("hidePinnedInOtherCategories") && params["hidePinnedInOtherCategories"].is_boolean()) {
                s.hidePinnedInOtherCategories = params["hidePinnedInOtherCategories"].get<bool>();
            }
            if (params.contains("hideOnBlur") && params["hideOnBlur"].is_boolean()) {
                s.hideOnBlur = params["hideOnBlur"].get<bool>();
            }
            if (params.contains("hideOnPaste") && params["hideOnPaste"].is_boolean()) {
                s.hideOnPaste = params["hideOnPaste"].get<bool>();
            }
            if (params.contains("hideOnPin") && params["hideOnPin"].is_boolean()) s.hideOnPin = params["hideOnPin"].get<bool>();
            if (params.contains("dedupEnabled") && params["dedupEnabled"].is_boolean()) s.dedupEnabled = params["dedupEnabled"].get<bool>();
            if (params.contains("promoteOnPaste") && params["promoteOnPaste"].is_boolean()) s.promoteOnPaste = params["promoteOnPaste"].get<bool>();
            if (params.contains("keepOpenAfterDrag") && params["keepOpenAfterDrag"].is_boolean()) {
                s.keepOpenAfterDrag = params["keepOpenAfterDrag"].get<bool>();
            }
            if (params.contains("singleClickPaste") && params["singleClickPaste"].is_boolean()) {
                s.singleClickPaste = params["singleClickPaste"].get<bool>();
            }
            if (params.contains("autoFocusSearchOnShow") && params["autoFocusSearchOnShow"].is_boolean()) {
                s.autoFocusSearchOnShow = params["autoFocusSearchOnShow"].get<bool>();
            }
            (void)tools3000::clipboard::ClipboardManager::applyDensitySettingsPatch(s, params); // handles "listDensity", "rememberDensityPerCategory", "listDensityByCategory", "resetListDensityByCategory"
            bool placementChanged = false;
            if (params.contains("showPreviewPane") && params["showPreviewPane"].is_boolean()) {
                s.showPreviewPane = params["showPreviewPane"].get<bool>();
                placementChanged = true;
            }
            if (params.contains("minimalMode") && params["minimalMode"].is_boolean()) {
                s.minimalMode = params["minimalMode"].get<bool>();
                placementChanged = true;
            }
            if (params.contains("hoverPreviewMode") && params["hoverPreviewMode"].is_string()) {
                s.hoverPreviewMode = tools3000::clipboard::ClipboardManager::normalizeHoverPreviewMode(
                    params["hoverPreviewMode"].get<std::string>());
            }
            if (params.contains("windowPositionMode") && params["windowPositionMode"].is_string()) {
                s.windowPositionMode = params["windowPositionMode"].get<std::string>();
                placementChanged = true;
            }
            if (params.contains("windowWidthDip") && params["windowWidthDip"].is_number_integer()) {
                s.windowWidthDip = params["windowWidthDip"].get<int>();
                if (!s.showPreviewPane || s.minimalMode) {
                    s.singlePaneWidthDip = s.windowWidthDip;
                } else {
                    s.splitPaneWidthDip = s.windowWidthDip;
                }
                placementChanged = true;
            }
            if (params.contains("singlePaneWidthDip") && params["singlePaneWidthDip"].is_number_integer()) {
                s.singlePaneWidthDip = params["singlePaneWidthDip"].get<int>();
                placementChanged = true;
            }
            if (params.contains("splitPaneWidthDip") && params["splitPaneWidthDip"].is_number_integer()) {
                s.splitPaneWidthDip = params["splitPaneWidthDip"].get<int>();
                placementChanged = true;
            }
            if (params.contains("windowHeightDip") && params["windowHeightDip"].is_number_integer()) {
                s.windowHeightDip = params["windowHeightDip"].get<int>();
                placementChanged = true;
            }
            if (params.contains("fixedX") && params["fixedX"].is_number_integer()) {
                s.fixedX = params["fixedX"].get<int>();
                s.hasFixedAnchor = true;
                placementChanged = true;
            }
            if (params.contains("fixedY") && params["fixedY"].is_number_integer()) {
                s.fixedY = params["fixedY"].get<int>();
                s.hasFixedAnchor = true;
                placementChanged = true;
            }
            if (params.contains("fixedMonitorDevice") && params["fixedMonitorDevice"].is_string()) {
                s.fixedMonitorDevice = params["fixedMonitorDevice"].get<std::string>();
                placementChanged = true;
            }
            if (params.contains("lockWindowBounds") && params["lockWindowBounds"].is_boolean()) {
                s.lockWindowBounds = params["lockWindowBounds"].get<bool>();
                placementChanged = true;
            }
            if (params.contains("excludedApps") && params["excludedApps"].is_string()) s.excludedApps = params["excludedApps"].get<std::string>();
            bool pasteQueueConfigChanged = false;
            if (params.contains("pasteQueueHijackCtrlV") && params["pasteQueueHijackCtrlV"].is_boolean()) {
                s.pasteQueueHijackCtrlV = params["pasteQueueHijackCtrlV"].get<bool>();
                pasteQueueConfigChanged = true;
            }
            if (params.contains("pasteQueueShowOverlay") && params["pasteQueueShowOverlay"].is_boolean()) {
                s.pasteQueueShowOverlay = params["pasteQueueShowOverlay"].get<bool>();
                pasteQueueConfigChanged = true;
            }
            if (params.contains("pasteQueueTabDelayMs") && params["pasteQueueTabDelayMs"].is_number_integer()) {
                s.pasteQueueTabDelayMs = params["pasteQueueTabDelayMs"].get<int>();
                pasteQueueConfigChanged = true;
            }

            struct ClipboardHotkeyFieldSpec {
                const char* jsonKey;
                const char* regName;
                std::string* targetField;
                bool affectsPasteQueue;
            };
            const std::array<ClipboardHotkeyFieldSpec, 4> hkSpecs{{
                {"hotkey", "Toggle Clipboard", &s.hotkey, false},
                {"pasteQueuePasteHotkey", "Paste Queue Next", &s.pasteQueuePasteHotkey, true},
                {"pasteQueueRecordHotkey", "Toggle Paste Queue Recording", &s.pasteQueueRecordHotkey, true},
                {"pasteQueueAutoFillHotkey", "Paste Queue Auto-Fill Tab", &s.pasteQueueAutoFillHotkey, true},
            }};

            // 前置校验所有提交的剪贴板/粘贴队列热键字段（合法性、安全分级、批内互撞与全局冲突），失败绝不落盘
            auto& hm = tools3000::core::HotkeyManager::instance();
            std::array<std::optional<std::string>, 4> validatedValues{};
            std::unordered_map<std::string, std::string> effectiveBatchKeys;
            for (size_t i = 0; i < hkSpecs.size(); ++i) {
                const auto& spec = hkSpecs[i];
                if (!params.contains(spec.jsonKey)) {
                    if (!spec.targetField->empty()) {
                        if (const auto curDef = tools3000::core::HotkeyDef::fromString(*spec.targetField)) {
                            effectiveBatchKeys.emplace(curDef->toString(), spec.regName);
                        }
                    }
                    continue;
                }
                if (!params[spec.jsonKey].is_string()) {
                    return {{"success", false}, {"error", "invalid hotkey"}, {"field", spec.jsonKey}};
                }
                const std::string raw = params[spec.jsonKey].get<std::string>();
                if (raw.empty()) {
                    validatedValues[i] = std::string{};
                    continue;
                }
                const auto parsed = tools3000::core::HotkeyDef::fromString(raw);
                if (!parsed || !parsed->isSafe()) {
                    return {
                        {"success", false},
                        {"error", "invalid hotkey"},
                        {"conflictType", "unsafe"},
                        {"field", spec.jsonKey},
                        {"hotkey", raw}
                    };
                }
                if (tools3000::core::HotkeyManager::classifySafety(*parsed) ==
                    tools3000::core::HotkeySafetyLevel::HardBlocked) {
                    return {
                        {"success", false},
                        {"error", "system_reserved_hotkey"},
                        {"safetyLevel", "hard_blocked"},
                        {"conflictType", "unsafe"},
                        {"field", spec.jsonKey},
                        {"hotkey", raw}
                    };
                }
                const std::string canonical = parsed->toString();
                if (const auto dupIt = effectiveBatchKeys.find(canonical); dupIt != effectiveBatchKeys.end()) {
                    return {
                        {"success", false},
                        {"error", tools3000::core::UiI18n::trFmtUtf8("与 [{0}] 冲突", "Conflicts with [{0}]", {dupIt->second})},
                        {"conflictType", "internal"},
                        {"conflictWith", dupIt->second},
                        {"field", spec.jsonKey},
                        {"hotkey", canonical}
                    };
                }
                const auto conflict = hm.checkConflict(*parsed, spec.regName);
                if (conflict.hasConflict) {
                    return {
                        {"success", false},
                        {"error", conflict.conflictWith.empty() ? std::string("hotkey conflict") : conflict.conflictWith},
                        {"conflictType", conflict.conflictType},
                        {"conflictWith", conflict.conflictWith},
                        {"field", spec.jsonKey},
                        {"hotkey", canonical}
                    };
                }
                effectiveBatchKeys.emplace(canonical, spec.regName);
                validatedValues[i] = canonical;
            }

            bool hotkeyChanged = false;
            for (size_t i = 0; i < hkSpecs.size(); ++i) {
                if (!validatedValues[i].has_value()) continue;
                *hkSpecs[i].targetField = *validatedValues[i];
                tools3000::core::ConfigManager::instance().set<std::string>(
                    std::string("/hotkeys/") + hkSpecs[i].regName, *validatedValues[i]);
                hotkeyChanged = true;
                if (hkSpecs[i].affectsPasteQueue) {
                    pasteQueueConfigChanged = true;
                }
            }

            const bool saved = tools3000::clipboard::ClipboardManager::instance().updateSettings(s);
            if (placementChanged) {
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    tools3000::ui::activeClipboardPopupHost().applyPlacementSettingsNow();
                });
            }
            if (enabledProvided || hotkeyChanged) {
                registerClipboardHotkey();
                tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "clipboard"}});
            } else if (pasteQueueConfigChanged) {
                syncPasteQueueOverlayConfig();
            }
            if (enabledProvided) {
                if (!s.enabled) {
                    tools3000::clipboard::ClipboardManager::instance().clearPasteQueue();
                    tools3000::core::MainThreadDispatcher::instance().post([]() {
                        tools3000::ui::SlintClipboardWindow::instance().cancelStartupWarmup();
                        tools3000::ui::activeClipboardPopupHost().hide();
                        tools3000::ui::destroyAllClipboardPopupHosts();
                        tools3000::ui::PasteQueueOverlay::instance().hideNow();
                    });
                } else {
                    tools3000::clipboard::ClipboardManager::instance().triggerDeferredStoreLoad();
                    tools3000::core::MainThreadDispatcher::instance().post([]() {
                        tools3000::ui::SlintClipboardWindow::instance().scheduleStartupWarmupIfEnabled();
                    });
                }
                tools3000::core::MessageBridge::instance().pushEvent("clipboard:stateChanged", {{"enabled", s.enabled}});
                tools3000::core::MessageBridge::instance().pushEvent("plugins:changed", {{"id", "clipboard"}, {"enabled", s.enabled}});
            }
            return {{"success", saved}};
        });

        mb.registerHostHandler("clipboard.clearHistory", [](const nlohmann::json& params) -> nlohmann::json {
            const bool keepPinned = params.is_object() ? params.value("keepPinned", true) : true;
            const uint32_t removed = tools3000::clipboard::ClipboardManager::instance().clearHistory(keepPinned);
            return {{"success", true}, {"removed", removed}};
        });

        mb.registerHostHandler("clipboard.getStats", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::clipboard::ClipboardManager::instance().getStats();
        });

        mb.registerHostHandler("clipboard.openDataDir", [](const nlohmann::json&) -> nlohmann::json {
            const auto dir = tools3000::clipboard::ClipboardManager::instance().getDataDir();
            if (!dir.empty()) {
                ShellExecuteW(nullptr, L"open", dir.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
                return {{"success", true}};
            }
            return {{"success", false}};
        });

        tools3000::core::HotkeyManager::instance().setContextualPinPasteHandler([]() -> bool {
            auto& cw = tools3000::ui::activeClipboardPopupHost();
            const bool visible = cw.isVisible();
            const bool pinned = cw.isPinned();
            const bool fg = visible && cw.isForegroundActive();
            const uint64_t imageItemId = cw.activeSelectedImageId();
            if (!tools3000::core::shouldConsumeContextualPinPaste(visible, pinned, fg, imageItemId)) {
                return false;
            }
            const auto blobPath = tools3000::clipboard::ClipboardManager::instance().resolveImageBlobPath(imageItemId);
            std::error_code ec;
            if (blobPath.empty() || !std::filesystem::exists(blobPath, ec)) {
                return false;
            }
            // 图钉置顶态尊重用户固定意图不自动关闭面板；常规无焦点/浮窗态贴图后自动隐藏
            if (!pinned) {
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    tools3000::ui::activeClipboardPopupHost().hide();
                });
            }
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionPinImageFileEvent{
                tools3000::core::WinUtils::wstringToUtf8(blobPath.wstring()),
                false,
                false
            });
            return true;
        });

        mb.registerHostHandler("clipboard.captureFixedPlacement", [](const nlohmann::json&) -> nlohmann::json {
            bool captured = false;
            auto runCapture = [&captured]() {
                auto& cw = tools3000::ui::activeClipboardPopupHost();
                if (!cw.isVisible()) {
                    cw.show(GetModuleHandleW(nullptr));
                    captured = false;
                } else {
                    captured = cw.captureCurrentBoundsAsFixed();
                }
            };
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isOwnerThread()) {
                runCapture();
            } else {
                dispatcher.post([]() {
                    auto& cw = tools3000::ui::activeClipboardPopupHost();
                    if (!cw.isVisible()) {
                        cw.show(GetModuleHandleW(nullptr));
                    } else {
                        cw.captureCurrentBoundsAsFixed();
                    }
                });
            }
            const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
            nlohmann::json settingsSnap = {
                {"windowPositionMode", s.windowPositionMode},
                {"windowWidthDip", s.windowWidthDip},
                {"windowHeightDip", s.windowHeightDip},
                {"hasFixedAnchor", s.hasFixedAnchor},
                {"fixedX", s.fixedX},
                {"fixedY", s.fixedY},
                {"fixedMonitorDevice", s.fixedMonitorDevice},
                {"lockWindowBounds", s.lockWindowBounds}
            };
            return {
                {"success", true},
                {"captured", captured},
                {"settings", settingsSnap},
                {"windowPositionMode", s.windowPositionMode},
                {"windowWidthDip", s.windowWidthDip},
                {"windowHeightDip", s.windowHeightDip},
                {"hasFixedAnchor", s.hasFixedAnchor},
                {"fixedX", s.fixedX},
                {"fixedY", s.fixedY},
                {"fixedMonitorDevice", s.fixedMonitorDevice},
                {"lockWindowBounds", s.lockWindowBounds}
            };
        });

        mb.registerHostHandler("clipboard.resetPlacement", [](const nlohmann::json&) -> nlohmann::json {
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isOwnerThread()) {
                tools3000::ui::activeClipboardPopupHost().resetPlacementToDefault();
            } else {
                dispatcher.post([]() {
                    tools3000::ui::activeClipboardPopupHost().resetPlacementToDefault();
                });
            }
            const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
            return {
                {"success", true},
                {"settings", {
                    {"windowPositionMode", s.windowPositionMode},
                    {"windowWidthDip", s.windowWidthDip},
                    {"windowHeightDip", s.windowHeightDip},
                    {"hasFixedAnchor", s.hasFixedAnchor},
                    {"fixedX", s.fixedX},
                    {"fixedY", s.fixedY},
                    {"fixedMonitorDevice", s.fixedMonitorDevice},
                    {"lockWindowBounds", s.lockWindowBounds}
                }}
            };
        });
    }

    // 5.7. 系统级文本扩展器 (Text Expander，默认关闭 opt-in 零钩子，支持动态宏与无痕防污染展开)
    {
        tools3000::text_expander::TextExpanderManager::instance().initialize();

        auto& mb = tools3000::core::MessageBridge::instance();
        mb.registerHostHandler("textExpander.getSettings", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::text_expander::TextExpanderManager::instance().getSettingsJson();
        });
        mb.registerHostHandler("textExpander.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
            return tools3000::text_expander::TextExpanderManager::instance().updateSettings(params);
        });
        mb.registerHostHandler("textExpander.listRules", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::text_expander::TextExpanderManager::instance().listRulesJson();
        });
        mb.registerHostHandler("textExpander.upsertRule", [](const nlohmann::json& params) -> nlohmann::json {
            return tools3000::text_expander::TextExpanderManager::instance().upsertRule(params);
        });
        mb.registerHostHandler("textExpander.deleteRule", [](const nlohmann::json& params) -> nlohmann::json {
            return tools3000::text_expander::TextExpanderManager::instance().deleteRule(
                params.is_object() ? params.value("id", std::string{}) : std::string{});
        });
        mb.registerHostHandler("textExpander.toggleRule", [](const nlohmann::json& params) -> nlohmann::json {
            return tools3000::text_expander::TextExpanderManager::instance().toggleRule(
                params.is_object() ? params.value("id", std::string{}) : std::string{},
                params.is_object() ? params.value("enabled", true) : true);
        });
        mb.registerHostHandler("textExpander.importRules", [](const nlohmann::json& params) -> nlohmann::json { return tools3000::text_expander::TextExpanderManager::instance().importRules(params); });
        mb.registerHostHandler("textExpander.exportRules", [](const nlohmann::json&) -> nlohmann::json { return tools3000::text_expander::TextExpanderManager::instance().exportRulesJson(); });
        mb.registerHostHandler("textExpander.testRule", [](const nlohmann::json& params) -> nlohmann::json { return tools3000::text_expander::TextExpanderManager::instance().testRuleJson(params); });
    }
    // 5.8. KeyboardRemapper 与 MouseRemapper 统一键鼠映射与分应用改键 (出厂默认关闭，复用唯一底层钩子)
    {
        tools3000::keyboard_remapper::KeyboardRemapper::instance().initialize();
        auto& mb = tools3000::core::MessageBridge::instance();
        mb.registerHostHandler("keyboardRemapper.getSettings", [](const nlohmann::json&) -> nlohmann::json { return tools3000::keyboard_remapper::KeyboardRemapper::instance().getSettingsJson(); });
        mb.registerHostHandler("keyboardRemapper.updateSettings", [](const nlohmann::json& params) -> nlohmann::json { return tools3000::keyboard_remapper::KeyboardRemapper::instance().updateSettings(params); });
        mb.registerHostHandler("keyboardRemapper.applyPreset", [](const nlohmann::json& params) -> nlohmann::json {
            return tools3000::keyboard_remapper::KeyboardRemapper::instance().applyPreset(params.is_object() ? params.value("preset", params.value("presetId", std::string("arrows_ijkl"))) : std::string("arrows_ijkl"));
        });
        mb.registerHostHandler("keyboardRemapper.testLaunchProgram", [](const nlohmann::json& params) -> nlohmann::json {
            return tools3000::keyboard_remapper::KeyboardRemapper::instance().testLaunchProgram((params.is_object() && params.contains("program")) ? params["program"] : params);
        });
        mb.registerHostHandler("keyboardRemapper.browseProgram", [](const nlohmann::json&) -> nlohmann::json { return tools3000::keyboard_remapper::KeyboardRemapper::instance().browseProgram(nullptr); });
        tools3000::keyboard_remapper::MouseRemapper::instance().initializeAndRegisterIpc();
    }

    // 5.9. 纯 Rust 独立窗口管理引擎控制器 (Tools3000_WindowKit.exe，出厂默认全关 0 进程 0 占用)
    {
        tools3000::core::WindowKitController::instance().initialize();
        auto& mb = tools3000::core::MessageBridge::instance();
        mb.registerHostHandler("windowManager.getSettings", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::core::WindowKitController::instance().getSettingsJson();
        });
        mb.registerHostHandler("windowManager.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
            return tools3000::core::WindowKitController::instance().updateSettings(params);
        });
        mb.registerHostHandler("windowManager.execAction", [](const nlohmann::json& params) -> nlohmann::json {
            const std::string action = params.is_object() ? params.value("action", std::string{}) : std::string{};
            nlohmann::json arg = (params.is_object() && params.contains("arg")) ? params["arg"] : params;
            if (action == "open_layout_editor" || action == "openLayoutEditor") {
                if (!arg.is_object()) {
                    arg = nlohmann::json::object();
                }
                if (HWND gpuiSettings = findGpuiSettingsWindow();
                    gpuiSettings && IsWindowVisible(gpuiSettings)) {
                    arg["restoreSettingsHwnd"] = reinterpret_cast<int64_t>(gpuiSettings);
                    tools3000::core::MainThreadDispatcher::instance().post([gpuiSettings]() {
                        if (IsWindow(gpuiSettings)) {
                            ShowWindow(gpuiSettings, SW_HIDE);
                        }
                    });
                }
            }
            return tools3000::core::WindowKitController::instance().execAction(action, arg);
        });
        mb.registerHostHandler("windowManager.getMonitors", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::core::WindowKitController::instance().getMonitorsJson();
        });
        mb.registerHostHandler("windowManager.getVirtualDesktops", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::core::WindowKitController::instance().getVirtualDesktopsJson();
        });
        mb.registerHostHandler("windowManager.captureWorkspace", [](const nlohmann::json& params) -> nlohmann::json {
            const std::string name = params.is_object() ? params.value("name", std::string{}) : std::string{};
            return tools3000::core::WindowKitController::instance().captureWorkspaceJson(name);
        });
        mb.registerHostHandler("windowManager.startWorkspaceCapture", [](const nlohmann::json& params) -> nlohmann::json {
            nlohmann::json arg = params.is_object() ? params : nlohmann::json::object();
            if (HWND gpuiSettings = findGpuiSettingsWindow();
                gpuiSettings && IsWindowVisible(gpuiSettings)) {
                arg["restoreSettingsHwnd"] = reinterpret_cast<int64_t>(gpuiSettings);
                tools3000::core::MainThreadDispatcher::instance().post([gpuiSettings]() {
                    if (IsWindow(gpuiSettings)) {
                        ShowWindow(gpuiSettings, SW_HIDE);
                    }
                });
            }
            return tools3000::core::WindowKitController::instance().startWorkspaceCapture(arg);
        });
        mb.registerHostHandler("windowManager.createWorkspaceShortcut", [](const nlohmann::json& params) -> nlohmann::json {
            const std::string wsId = params.is_object() ? params.value("workspaceId", std::string{}) : std::string{};
            const std::string name = params.is_object() ? params.value("name", std::string{}) : std::string{};
            return tools3000::core::WindowKitController::instance().createWorkspaceShortcutJson(wsId, name);
        });
        mb.registerHostHandler("windowManager.auditBindings", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::core::WindowKitController::instance().auditBindingsJson();
        });
        mb.registerHostHandler("windowManager.cleanStaleBindings", [](const nlohmann::json& params) -> nlohmann::json {
            const bool cleanMonitors = params.is_object() ? params.value("cleanOfflineMonitors", true) : true;
            const bool cleanDesktops = params.is_object() ? params.value("cleanRemovedDesktops", true) : true;
            return tools3000::core::WindowKitController::instance().cleanStaleBindingsJson(cleanMonitors, cleanDesktops);
        });
        mb.registerHostHandler("windowManager.previewBorderStyle", [](const nlohmann::json& params) -> nlohmann::json {
            return tools3000::core::WindowKitController::instance().previewBorderStyle(params);
        });
        mb.registerHostHandler("windowManager.importPowerToysLayouts", [](const nlohmann::json& params) -> nlohmann::json {
            const std::string src = params.is_object() ? params.value("sourcePath", std::string{}) : std::string{};
            return tools3000::core::WindowKitController::instance().importPowerToysLayoutsJson(src);
        });
        mb.registerHostHandler("windowManager.getRuntimeStats", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::core::WindowKitController::instance().getRuntimeStatsJson();
        });
        mb.registerHostHandler("windowManager.browseFolder", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::core::WindowKitController::instance().browseWorkspaceFolderJson();
        });
        mb.registerHostHandler("windowManager.browseExecutable", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::core::WindowKitController::instance().browseWorkspaceExecutableJson();
        });
    }

    tools3000::core::MessageBridge::instance().registerHostHandler("remote.resetDefaults", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::core::RemoteMasterEngine::instance().resetDefaults();
        return {{"success", true}};
    });

    tools3000::core::MessageBridge::instance().registerHostHandler("remote.getState", [](const nlohmann::json&) -> nlohmann::json {
        return {
            {"isRemoteForeground", tools3000::core::RemoteMasterEngine::instance().isRemoteForeground()},
            {"imeSanitized", tools3000::core::RemoteMasterEngine::instance().isImeSanitized()},
            {"activeProcess", tools3000::core::RemoteMasterEngine::instance().getActiveRemoteProcess()}
        };
    });

    // 6. 键盘与鼠标核心输入总线
    // 初始化搜索窗口内快速预览快捷键无锁原子缓存（与 /search/previewShortcut 单一事实源对齐，默认 Alt+P；
    // 对未显式自定义的历史旧默认 "Alt+Space" 自动平滑迁移至 "Alt+P"，彻底解除与 Toggle Search 撞车 #105）
    {
        auto& cfg = tools3000::core::ConfigManager::instance();
        const std::string rawPreview = cfg.get<std::string>(
            "/search/previewShortcut", tools3000::core::kDefaultSearchPreviewShortcut);
        const std::string toggleSearchHk = cfg.get<std::string>(
            "/hotkeys/Toggle Search", "Alt+Space");
        const bool previewCustomized = cfg.get<bool>("/search/previewShortcutCustomized", false);
        const std::string previewStr = tools3000::core::resolveEffectiveSearchPreviewShortcut(
            rawPreview, toggleSearchHk, previewCustomized);
        if (previewStr != rawPreview) {
            cfg.set<std::string>("/search/previewShortcut", previewStr);
        }
        if (previewStr.empty()) {
            tools3000::core::KeyboardHook::instance().setSearchPreviewShortcut(tools3000::core::HotkeyDef{});
        } else if (const auto parsed = tools3000::core::HotkeyDef::fromString(previewStr);
                   parsed.has_value() &&
                   !(parsed->modifiers == tools3000::core::ModKey::Ctrl && parsed->virtualKey == VK_SPACE)) {
            tools3000::core::KeyboardHook::instance().setSearchPreviewShortcut(*parsed);
        }
    }
    tools3000::core::KeyboardHook::instance().install();
    tools3000::core::MouseHook::instance().setInjectedMousePolicy(
        tools3000::core::MouseHook::parseInjectedMousePolicy(
            tools3000::core::ConfigManager::instance().get<std::string>("/gesture/injectedMousePolicy", "auto")));
    tools3000::core::MouseHook::instance().install();

    // 6a. 最高优先级功能内上下文快捷键仲裁器（严格早于 m_hookHotkeys 与 OS RegisterHotKey，
    //     且完全脱离资源管理器 g_quickLookEnabled 空格预览开关门控）：
    //     搜索窗前台获焦或 QuickLook 处于有效预览上下文时，无论用户保持默认 Alt+P 还是自定义为
    //     F3 / Alt+X / Ctrl+Shift+O 等与全局热键同名的按键，均 100% 上下文优先响应预览开关；
    //     一旦切出搜索窗或清空预览快捷键，100% 放行归还给全局 Toggle Search / Pin Paste 等热键。
    tools3000::core::KeyboardHook::instance().setContextPriorityInterceptor(
        [](DWORD vkCode, WPARAM wParam, tools3000::core::ModKey mods) -> bool {
            if (wParam != WM_KEYDOWN && wParam != WM_SYSKEYDOWN) return false;
            const uint64_t packed = tools3000::core::KeyboardHook::instance().packedSearchPreviewShortcut();
            if (!tools3000::core::matchesPackedHotkey(packed, vkCode, mods)) {
                return false;
            }
            auto& ql = tools3000::ui::QuickLookWindow::instance();
            const bool qlVisible = ql.isVisible();
            const bool qlPinned = qlVisible && ql.isPinned();
            const bool qlFg = qlVisible && ql.isForegroundActive();
            const bool searchFg = ql.isGpuiSearchForeground();
            const auto decision = tools3000::core::resolveSearchPreviewKeyDecision({
                .captureOverlayVisible = tools3000::core::KeyboardHook::instance().isAnyCaptureOverlayVisible(),
                .quickSwitchActive = tools3000::core::SharedInputCoherence::instance().isQuickSwitchActive(),
                .previewKeyMatches = true,
                .quickLookVisible = qlVisible,
                .quickLookPinned = qlPinned,
                .quickLookForeground = qlFg,
                .searchForeground = searchFg,
            });
            if (decision == tools3000::core::SearchPreviewKeyDecision::HideQuickLook) {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    tools3000::ui::QuickLookWindow::instance().hide();
                });
                return true;
            }
            if (decision == tools3000::core::SearchPreviewKeyDecision::TriggerSearchPreview) {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    tools3000::ui::NativeUiHostClient::gpuiInstance().sendEvent(
                        "search", "tools3000:triggerQuickLook", nlohmann::json::object());
                });
                return true;
            }
            return false;
        });

    tools3000::core::KeyboardHook::instance().setKeyInterceptor([hwnd](DWORD vkCode, WPARAM wParam) -> bool {
        if (wParam != WM_KEYDOWN && wParam != WM_SYSKEYDOWN) return false;

        // 1. 资源管理器/桌面裸按空格键 (Space): 触发/关闭 QuickLook 文件预览
        //    当用户在「功能模块」中关闭空格快速预览后，此处通过原子标志 0ms 原生直通空格键（与第三方 QuickLook 零冲突）。
        //    截图或长截图浮层激活期间（Space 用于平移选区或暂停/继续滚动）严禁跨模块劫持空格键。
        //    严守 1000Hz 钩子红线：通过无锁原子位判断浮层可见态，严禁在 WH_KEYBOARD_LL 内执行 FindWindowW 或跨进程 COM。
        if (vkCode == VK_SPACE && g_quickLookEnabled.load(std::memory_order_acquire)) {
            if (!tools3000::core::KeyboardHook::instance().isAnyCaptureOverlayVisible() &&
                !tools3000::core::SharedInputCoherence::instance().isQuickSwitchActive()) {
                const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
                const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
                const bool shiftDown = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
                const bool winDown = (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0 ||
                                     (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;
                const bool hasMods = ctrlDown || altDown || shiftDown || winDown;
                if (!hasMods) {
                    auto& ql = tools3000::ui::QuickLookWindow::instance();
                    if (ql.isVisible()) {
                        if (ql.isGpuiSearchForeground()) {
                            // 焦点位于搜索窗口：放行空格键，供输入框正常键入空格或结果列表按需预览
                            return false;
                        }
                        const HWND fg = GetForegroundWindow();
                        const HWND qlHwnd = ql.getHwnd();
                        const bool quickLookFocused = fg && qlHwnd && (fg == qlHwnd || IsChild(qlHwnd, fg));
                        if (quickLookFocused) {
                            // 焦点位于 GPUI QuickLook 原生窗口内部：交由内部区分输入框/音频播放暂停与普通关闭
                            return false;
                        }
                        tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                            tools3000::ui::QuickLookWindow::instance().hide();
                        });
                        return true;
                    }
                    const HWND fgForSpace = GetForegroundWindow();
                    if (tools3000::core::QuickLookCompatPipeServer::instance().isRunning() &&
                        tools3000::core::QuickLookSelectionRegistry::isCoodeskerDesktopTakeover(fgForSpace)) {
                        // 酷呆桌面 (Coodesker) 通过 Native-x64.dll 主动向 QuickLook 兼容管道推送精确路径，
                        // 此处放行 VK_SPACE 避免钩子截胡导致永远停留在旧的 SWC_DESKTOP 选中项。
                        return false;
                    }
                    if (tools3000::core::QuickLookSelectionRegistry::instance().canHandleForegroundFast()) {
                        tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                            const auto res = tools3000::core::QuickLookSelectionRegistry::instance()
                                                 .resolveSelectedFileExForForeground();
                            if (res.status == tools3000::core::QuickLookResolveStatus::MatchedFile &&
                                !res.filePath.empty()) {
                                tools3000::ui::QuickLookWindow::instance().show(res.filePath);
                            } else if (res.status == tools3000::core::QuickLookResolveStatus::TextInputFocused) {
                                // WPF / 现代自绘文件管理器重命名或搜索过滤输入框获焦：
                                // 注入带内部魔术标签的原生空格脉冲，100% 归还空格输入且绝不重入钩子
                                INPUT spaceInputs[2]{};
                                spaceInputs[0].type = INPUT_KEYBOARD;
                                spaceInputs[0].ki.wVk = VK_SPACE;
                                spaceInputs[0].ki.dwExtraInfo =
                                    tools3000::core::KeyboardHook::kInternalKeyboardExtraInfoTag;
                                spaceInputs[1].type = INPUT_KEYBOARD;
                                spaceInputs[1].ki.wVk = VK_SPACE;
                                spaceInputs[1].ki.dwFlags = KEYEVENTF_KEYUP;
                                spaceInputs[1].ki.dwExtraInfo =
                                    tools3000::core::KeyboardHook::kInternalKeyboardExtraInfoTag;
                                SendInput(2, spaceInputs, sizeof(INPUT));
                            }
                        });
                        return true;
                    }
                }
            }
        }

        // 2. 纯裸按 ESC（绝不拦截或干扰 Ctrl+Shift+Esc 任务管理器 / Ctrl+Esc 开始菜单 / Shift+Esc 浏览器任务管理器 / Alt+Esc）：
        //    先收 QuickLook / 非前台置顶剪贴板面板；当剪贴板面板位于前台获焦时，
        //    放行 ESC 给前端执行分级退出（退出内联编辑 -> 退出分组编辑 -> 取消 Ctrl+A 多选 -> 隐藏窗口），
        //    杜绝全局钩子强吞 ESC 导致 Ctrl+A 全选残留锁死双击粘贴。
        if (vkCode == VK_ESCAPE) {
            const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
            const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
            const bool shiftDown = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
            const bool winDown = (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0 ||
                                 (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;
            if (ctrlDown || altDown || shiftDown || winDown) {
                return false;
            }
            // 屏幕实时画图无死锁逃生通道：
            // - 绘画态：若前台即画布则放行给画布自身处理（取消当前笔或退出）；若意外失焦直接兜底强制退出；
            // - 穿透态：单按 Esc 100% 放行给底层应用，450ms 内快速双击 Esc 立即清空并强制退出画板。
            auto& annot = tools3000::ui::ScreenAnnotatorOverlay::instance();
            if (annot.isActive()) {
                static std::atomic<uint64_t> s_lastAnnotPassthroughEscTickMs{0};
                if (!annot.isPassthrough()) {
                    s_lastAnnotPassthroughEscTickMs.store(0, std::memory_order_relaxed);
                    const HWND canvasHwnd = annot.canvasHwndForTesting();
                    if (canvasHwnd && GetForegroundWindow() == canvasHwnd) {
                        return false;
                    }
                    tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                        tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
                    });
                    return true;
                }
                const uint64_t nowMs = GetTickCount64();
                const uint64_t prevMs = s_lastAnnotPassthroughEscTickMs.exchange(nowMs, std::memory_order_acq_rel);
                if (tools3000::ui::shouldExitPassthroughOnDoubleEscape(prevMs, nowMs)) {
                    s_lastAnnotPassthroughEscTickMs.store(0, std::memory_order_relaxed);
                    tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                        tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
                    });
                    return true;
                }
            }
            auto& clipWnd = tools3000::ui::activeClipboardPopupHost();
            if (clipWnd.isVisible() && !clipWnd.isForegroundActive()) {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    tools3000::ui::activeClipboardPopupHost().hide();
                });
                return true;
            }
            if (tools3000::ui::QuickLookWindow::instance().isVisible()) {
                // GPUI QuickLook 位于前台获焦时放行 ESC 给内部执行分级退出（先关 Ctrl+F 页内搜索框，再关预览窗）
                if (tools3000::ui::QuickLookWindow::instance().isForegroundActive()) {
                    return false;
                }
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    tools3000::ui::QuickLookWindow::instance().hide();
                });
                return true;
            }
            tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
            });
        }

        // 3. 方向键联动：在搜索窗口或资源管理器中切换选中项时，QuickLook 自动刷新预览内容；
        //    当焦点位于 QuickLook 窗口内部时，放行单按方向键用于滚动阅读长文档，仅响应 Alt/Ctrl+Up/Down 切换文件。
        if (vkCode == VK_UP || vkCode == VK_DOWN || vkCode == VK_LEFT || vkCode == VK_RIGHT) {
            if (tools3000::ui::QuickLookWindow::instance().isVisible()) {
                const HWND fg = GetForegroundWindow();
                const HWND qlHwnd = tools3000::ui::QuickLookWindow::instance().getHwnd();
                const bool quickLookFocused = fg && qlHwnd && (fg == qlHwnd || IsChild(qlHwnd, fg));
                if (quickLookFocused) {
                    if (vkCode == VK_UP || vkCode == VK_DOWN) {
                        const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
                        const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
                        const bool winDown = (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0 ||
                                             (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;
                        if ((altDown || ctrlDown) && !winDown) {
                            const int delta = (vkCode == VK_UP) ? -1 : 1;
                            tools3000::core::MainThreadDispatcher::instance().postDeferred([delta]() {
                                if (tools3000::ui::QuickLookWindow::instance().isGpuiSearchVisible()) {
                                    tools3000::ui::NativeUiHostClient::gpuiInstance().sendEvent(
                                        "search", "tools3000:stepQuickLook", {{"delta", delta}});
                                } else {
                                    tools3000::ui::QuickLookWindow::instance().stepSiblingAsync(delta);
                                }
                            });
                            return true;
                        }
                    }
                    return false;
                }
                const bool searchFocused = tools3000::ui::QuickLookWindow::instance().isGpuiSearchForeground();
                if (searchFocused && (vkCode == VK_LEFT || vkCode == VK_RIGHT)) {
                    // 搜索框左右移动输入光标时不改变选中结果，无需触发预览刷新定时器
                    return false;
                }
                // 键盘钩子运行在独立高优先级输入线程，跨线程投递回宿主 UI 线程重置防抖定时器，杜绝跨线程 SetTimer 竞态。
                tools3000::core::MainThreadDispatcher::instance().postDeferred([hwnd]() {
                    if (hwnd && IsWindow(hwnd)) {
                        SetTimer(hwnd, TIMER_ID_QUICKLOOK_REFRESH, 35, nullptr);
                    }
                });
            }
        }

        return false;
    });

    // 6. 初始化本次启动获准加载的插件
    pm.initializePlugins();

    // 6.5. 启动前台窗口全屏/游戏感知守护（精准订阅 FOREGROUND 与 MOVESIZEEND..MINIMIZEEND，
    // 彻底避开 SCROLLINGSTART / CAPTURESTART / MENUSTART 等高频系统噪声污染 UI 主线程消息队列）
    g_fullscreenWinEventHook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        nullptr,
        FullscreenGuardWinEventProc,
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    g_fullscreenMoveSizeHook = SetWinEventHook(
        EVENT_SYSTEM_MOVESIZEEND,
        EVENT_SYSTEM_MINIMIZEEND,
        nullptr,
        FullscreenGuardWinEventProc,
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    SetTimer(hwnd, TIMER_ID_FULLSCREEN_GUARD, 2000, nullptr);
    syncForegroundFullscreenState(true);

    // 7. UI Overlay 初始化
    tools3000::ui::ToastOverlay::instance().initialize(GetModuleHandleW(nullptr));
    tools3000::ui::notifyDataDirMigrationOrFallbackOnStartup();
    tools3000::ui::PasteQueueOverlay::instance().initialize(GetModuleHandleW(nullptr));
    {
        auto& pqOverlay = tools3000::ui::PasteQueueOverlay::instance();
        const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
        pqOverlay.updateDisplayConfig({
            s.enabled && s.pasteQueueShowOverlay,
            s.pasteQueueHijackCtrlV,
            s.pasteQueuePasteHotkey,
            s.pasteQueueRecordHotkey
        });
        pqOverlay.setActionCallbacks({
            []() {
                (void)tools3000::clipboard::ClipboardManager::instance().pasteNextFromQueue(GetForegroundWindow());
            },
            []() {
                (void)tools3000::clipboard::ClipboardManager::instance().startPasteQueueAutoFillTab(GetForegroundWindow());
            },
            []() {
                tools3000::clipboard::ClipboardManager::instance().stopPasteQueueAutoFill();
            },
            []() {
                (void)tools3000::clipboard::ClipboardManager::instance().skipNextInQueue();
            },
            []() {
                tools3000::clipboard::ClipboardManager::instance().clearPasteQueue();
            },
            []() {
                tools3000::clipboard::ClipboardManager::instance().stopPasteQueueRecording();
            }
        });
        tools3000::clipboard::ClipboardManager::instance().setPasteQueueObserver(
            [](const tools3000::clipboard::PasteQueueSnapshot& snap) {
                tools3000::ui::PasteQueueOverlay::instance().updateSnapshot(snap);
            });
    }
    tools3000::ui::QuickTranslatePopupWindow::instance().initialize(GetModuleHandleW(nullptr));
    tools3000::ui::NativeSuperPanelHost::instance().initialize();

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ThemeChangedEvent>(
        [](const tools3000::core::ThemeChangedEvent&) {
            tools3000::core::WindowKitController::instance().notifyHostEnvironmentChanged();
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::QuickTranslatePopupWindow::instance().reloadTheme();
                tools3000::ui::PasteQueueOverlay::instance().refreshThemeNow();
            });
        }
    );

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ShowToastEvent>(
        [](const tools3000::core::ShowToastEvent& ev) {
            const auto message = ev.message;
            tools3000::core::MainThreadDispatcher::instance().post([message]() {
                tools3000::ui::ToastOverlay::instance().showToast(
                    tools3000::core::WinUtils::wstringToUtf8(message));
            });
        }
    );

    // 鼠标手势 / 触发角内置命令「划词与剪贴板翻译」零耦合路由（不依赖快捷键模拟）
    tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionTriggerQuickTranslateEvent>(
        [](const tools3000::core::ActionTriggerQuickTranslateEvent& ev) {
            const POINT pt = ev.cursorPt;
            const HWND targetHwnd = ev.targetHwnd;
            tools3000::core::MainThreadDispatcher::instance().post([pt, targetHwnd]() {
                HWND fg = (targetHwnd && IsWindow(targetHwnd)) ? targetHwnd : GetForegroundWindow();
                POINT effectivePt = pt;
                if (effectivePt.x == 0 && effectivePt.y == 0) {
                    GetCursorPos(&effectivePt);
                }
                const std::string configuredKey = tools3000::core::ConfigManager::instance().get<std::string>(
                    "/hotkeys/Translate Selection", "Alt+X");
                tools3000::ui::QuickTranslatePopupWindow::instance().triggerQuickTranslate(
                    effectivePt, fg, configuredKey.empty() ? "Alt+X" : configuredKey);
            });
        }
    );

    // 划词翻译浮窗快捷菜单「打开翻译设置」直达设置页「文本识别与翻译 -> 原位与划词翻译」
    tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionOpenTranslateSettingsEvent>(
        [](const tools3000::core::ActionOpenTranslateSettingsEvent&) {
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                showSettingsWindow();
                tools3000::core::MessageBridge::instance().pushEvent("settings:navigate", {
                    {"navId", "ocr"},
                    {"subTab", "translate"}
                });
            });
        }
    );

    // 8. 按硬件分层资源治理预算决定启动期预热策略：
    //    - GPUI 宿主窗口保持按需懒拉起，静默冷启动 0 冗余 UI 进程；
    //    - 历史剪贴板原生 Slint 面板仅在其功能总开关启用时，按内存/盘符(SSD vs HDD)/OS 三维画像错峰低优预热，绝不触碰搜索服务。
    tools3000::ui::SlintClipboardWindow::instance().scheduleStartupWarmupIfEnabled();
    // Debug/console startup still follows the on-demand service contract.
    // Only an explicit request to open Search may count as user activation.
    if (hasCommandLineFlag(L"--show-search")) {
        showSearchWindowForActiveEngine("", false);
    }
    if (const auto initTodoList = extractCliNamedArg(L"--todo-list"); initTodoList.has_value() && !initTodoList->empty()) {
        const std::string viewUtf8 = tools3000::core::WinUtils::wstringToUtf8(*initTodoList);
        tools3000::core::MainThreadDispatcher::instance().post([viewUtf8]() {
            (void)openTodoWindowForView(viewUtf8);
        });
    }

    // 启动零轮询待办后台提醒守护（关闭待办窗口也能准点弹出 Windows 通知 + GPUI 交互提醒卡）
    tools3000::ui::TodoReminderService::instance().start([](const tools3000::ui::TodoDueReminder& rem) {
        if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)) {
            return;
        }
        tools3000::core::MainThreadDispatcher::instance().post([rem]() {
            std::string body = rem.title;
            if (!rem.dueDate.empty()) {
                body += " · 截止 " + rem.dueDate;
            }
            if (!rem.assignee.empty()) {
                body += " · 跟进人: " + rem.assignee;
            }
            tools3000::tray::TrayIcon::instance().showNotification(
                tools3000::core::UiI18n::trW(L"Tools3000 待办提醒", L"Tools3000 To Do Reminder"),
                tools3000::core::WinUtils::utf8ToWstring(body),
                NIIF_INFO,
                10000);

            if (tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
                auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
                if (gpui.ensureConnected(3000)) {
                    (void)gpui.sendCommand("todo", "reminderDue", {
                        {"taskId", rem.taskId},
                        {"listId", rem.listId},
                        {"title", rem.title},
                        {"dueDate", rem.dueDate},
                        {"reminderAt", rem.reminderAt},
                        {"assignee", rem.assignee},
                    });
                }
            }
        });
    });

    // 注册 .t3kpack v2 备份恢复 To Do 热重载回调 (DIP)：
    // 仅当 GPUI 宿主当前已连接时推送 ("todo", "reload") 实现无感刷新，未连接时严格零拉起。
    tools3000::core::backup::TodoReloadCallback todoReloadCb{};
    todoReloadCb.onTodoRestored = []() {
        auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
        if (gpui.isConnected()) {
            const bool sent = gpui.sendCommand("todo", "reload", nlohmann::json::object());
            LOG_INFO("Main: dispatched GPUI todo reload command after backup restore (sent={})", sent);
        }
    };
    tools3000::core::backup::ConfigBackupService::instance().setTodoReloadCallback(std::move(todoReloadCb));

    // 注册配置恢复/导入/重置后置热重载回调 (DIP)：
    // 无需重启即可立刻同步超级面板热键、全部动作流热键以及文本扩展器短语库与钩子状态。
    tools3000::core::backup::PostConfigSyncCallback postConfigSyncCb{};
    postConfigSyncCb.onPostConfigSync = [](const char* source) {
        const std::string srcTag = (source && source[0] != '\0') ? std::string(source) : std::string("config_sync");

        // 1. 同步超级面板热键（兼容配置缺省回退默认 Alt+Shift+Space 与显式清空解绑），并在可见时收起刷新
        const tools3000::core::HotkeyDef superPanelFallback{
            tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, VK_SPACE};
        const std::string superPanelText = tools3000::core::ConfigManager::instance().get<std::string>(
            "/hotkeys/Super Panel", superPanelFallback.toString());
        auto& hm = tools3000::core::HotkeyManager::instance();
        if (superPanelText.empty()) {
            (void)hm.clearHotkey("Super Panel");
        } else {
            const auto targetDef =
                tools3000::core::HotkeyDef::fromString(superPanelText).value_or(superPanelFallback);
            const auto currentDef = hm.getHotkeyDef("Super Panel");
            if (!currentDef.has_value() || !(*currentDef == targetDef)) {
                (void)hm.rebindHotkey("Super Panel", targetDef);
            }
        }
        if (tools3000::ui::NativeSuperPanelHost::instance().isVisible()) {
            tools3000::ui::NativeSuperPanelHost::instance().hide();
        }

        // 2. 同步全部用户动作流与预设热键（新增注册 / 修改重绑 / 删除清理）
        syncWorkflowHotkeys();

        // 3. 热重载文本扩展器配置与磁盘短语库 (config/text_expander_rules.json) 并按启用态同步钩子
        tools3000::text_expander::TextExpanderManager::instance().reloadFromConfigAndDisk();

        // 4. 热重载屏幕实时画图配置与全局热键状态
        tools3000::ui::ScreenAnnotatorOverlay::instance().reloadFromConfig();
        const auto annotCur = tools3000::ui::ScreenAnnotatorOverlay::instance().getSettings();
        const std::string annotHkPath = std::string("/hotkeys/") + tools3000::ui::kScreenAnnotatorHotkeyName;
        const std::string annotHkText = tools3000::core::ConfigManager::instance().get<std::string>(
            annotHkPath, tools3000::ui::kDefaultScreenAnnotatorHotkey);
        bool annotHasKey = false;
        if (annotHkText.empty()) {
            (void)hm.clearHotkey(tools3000::ui::kScreenAnnotatorHotkeyName);
        } else if (const auto targetAnnot = tools3000::core::HotkeyDef::fromString(annotHkText)) {
            const auto curAnnot = hm.getHotkeyDef(tools3000::ui::kScreenAnnotatorHotkeyName);
            if (!curAnnot.has_value() || !(*curAnnot == *targetAnnot)) {
                (void)hm.rebindHotkey(tools3000::ui::kScreenAnnotatorHotkeyName, *targetAnnot);
            }
            annotHasKey = true;
        }
        hm.setHotkeyFeatureEnabled(tools3000::ui::kScreenAnnotatorHotkeyName, annotCur.enabled);
        hm.setHotkeyArmed(tools3000::ui::kScreenAnnotatorHotkeyName, annotCur.enabled && annotHasKey);

        tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", srcTag}});
        LOG_INFO("Main: post-config-sync reloaded super panel, workflows, and text expander (source={})", srcTag);
    };
    tools3000::core::backup::ConfigBackupService::instance().setPostConfigSyncCallback(std::move(postConfigSyncCb));

    // 9. 更新检查与升级后离线更新日志（What's New）状态初始化：
    //    全新安装静默锚定当前版本绝不弹窗，仅真实跨版升级后按偏好准备展示。
    tools3000::core::UpdateChecker::instance().initializeStartupChangelogState();
    tools3000::core::UpdateChecker::instance().setExitForUpdateCallback([hwnd]() {
        tools3000::core::MainThreadDispatcher::instance().post([hwnd]() {
            if (hwnd && IsWindow(hwnd)) {
                SetTimer(hwnd, TIMER_ID_EXIT_FOR_UPDATE, 180, nullptr);
            }
        });
    });
    tools3000::core::UpdateChecker::instance().setScheduleRetryCallback([hwnd](uint32_t delayMs) {
        tools3000::core::MainThreadDispatcher::instance().post([hwnd, delayMs]() {
            if (hwnd && IsWindow(hwnd)) {
                SetTimer(hwnd, TIMER_ID_UPDATE_DOWNLOAD_RETRY, (std::max)(1000u, delayMs), nullptr);
            }
        });
    });
    tools3000::core::UpdateChecker::instance().checkAsync(false);
    // 零额外线程的运行期周期更新检查（30 分钟轻触一次，由 UpdateChecker 统一执行“成功 6 小时 / 断网失败 30 分钟重试”门控）
    if (hwnd && IsWindow(hwnd)) {
        SetTimer(hwnd, TIMER_ID_PERIODIC_UPDATE_CHECK,
                 tools3000::core::UpdateChecker::PeriodicCheckTickMs, nullptr);
    }

    // 重新锚定宿主崩溃处理器，防止第三方组件初始化期间覆盖全局异常过滤器
    tools3000::core::CrashHandler::reinstallFilter();

    // 10. 绑定零额外线程的静默冷态防抖回收触发器，并在启动预热落地后预约首次冷态紧缩（清除启动期 ~35MB 一次性初始化脏页）
    tools3000::core::WinUtils::setQuietIdleTrimTrigger([hwnd](uint32_t delayMs) {
        tools3000::core::MainThreadDispatcher::instance().post([hwnd, delayMs]() {
            if (hwnd && IsWindow(hwnd)) {
                SetTimer(hwnd, TIMER_ID_QUIET_IDLE_CLEANUP, delayMs, nullptr);
            }
        });
    });
    tools3000::core::WinUtils::scheduleQuietIdleTrim(5500);
}

void shutdownSubsystems() {
    const bool osShutdown =
        tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress();
    tools3000::core::ConfigDomainSyncBridge::instance().stop();
    tools3000::core::WinUtils::setQuietIdleTrimTrigger(nullptr);
    if (g_hostThemeSubId != 0) {
        tools3000::core::EventBus::instance().unsubscribeAndWait(g_hostThemeSubId);
        g_hostThemeSubId = 0;
    }
    if (g_openTranslatorSubId != 0) {
        tools3000::core::EventBus::instance().unsubscribeAndWait(g_openTranslatorSubId);
        g_openTranslatorSubId = 0;
    }
    if (g_translateSettingsSubId != 0) {
        tools3000::core::EventBus::instance().unsubscribeAndWait(g_translateSettingsSubId);
        g_translateSettingsSubId = 0;
    }
    tools3000::ui::SelectionTranslateTrigger::instance().shutdown();
    if (g_fullscreenWinEventHook) {
        UnhookWinEvent(g_fullscreenWinEventHook);
        g_fullscreenWinEventHook = nullptr;
    }
    if (g_fullscreenMoveSizeHook) {
        UnhookWinEvent(g_fullscreenMoveSizeHook);
        g_fullscreenMoveSizeHook = nullptr;
    }
    tools3000::core::HotkeyManager::instance().setFullscreenSuspended(false);
    tools3000::core::MouseHook::instance().setFullscreenSuspended(false);
    // Withdraw the user-visible entry point before any potentially blocking
    // plugin teardown. Even if a third-party worker is slow, Explorer cannot
    // retain a clickable-looking icon for an instance already shutting down.
    tools3000::tray::TrayIcon::instance().destroy();
    tools3000::core::backup::ConfigBackupService::instance().setTodoReloadCallback({});
    tools3000::core::backup::ConfigBackupService::instance().setPostConfigSyncCallback({});
    tools3000::ui::TodoReminderService::instance().shutdown();
    tools3000::core::UpdateChecker::instance().shutdown();
    // 先关闭原生 UI 宿主与浮层入口并卸下全局输入钩子，阻止新的 IPC 请求或高频输入回调进入即将卸载的插件 DLL。
    tools3000::ui::destroyAllClipboardPopupHosts();
    tools3000::core::QuickLookCompatPipeServer::instance().stop();
    tools3000::ui::QuickLookWindow::instance().destroy();
    tools3000::ui::NativeSuperPanelHost::instance().destroy();
    tools3000::ui::NativeUiHostClient::gpuiInstance().shutdown();
    tools3000::text_expander::TextExpanderManager::instance().shutdown();
    // 先卸载独立高优先级键盘钩子并回收输入线程，确保后续 KeyboardRemapper/插件析构时零并发回调进入
    tools3000::core::KeyboardHook::instance().uninstall();
    tools3000::keyboard_remapper::KeyboardRemapper::instance().shutdown();
    tools3000::core::WindowKitController::instance().shutdown();
    tools3000::clipboard::ClipboardManager::instance().shutdown();
    tools3000::keyboard_remapper::MouseRemapper::instance().shutdown();
    tools3000::core::MouseHook::instance().setPreInterceptor(nullptr);
    tools3000::core::MouseHook::instance().uninstall();
    tools3000::ui::CinemaZoomEngine::instance().shutdown();
    tools3000::core::LuaEngine::instance().shutdown();
    tools3000::core::PluginManager::instance().shutdownPlugins();
    tools3000::core::ProcessShutdownCoordinator::stopSearchServiceOnExitIfConfigured(osShutdown);
    tools3000::core::HotkeyManager::instance().shutdown();
    tools3000::core::BuiltinCommandBus::instance().clearHandlers();
    tools3000::core::MonitorBrightnessController::instance().shutdown();
    tools3000::core::shutdownActiveFolderDetector();
    tools3000::core::AppVolumeController::instance().shutdown();
    tools3000::core::ShellContextMenuService::instance().shutdown();
    tools3000::ui::QuickTranslatePopupWindow::instance().shutdown();
    tools3000::ui::InPlaceTextReplacer::instance().shutdown();
    tools3000::core::translate::TtsPlayer::instance().shutdown();
    tools3000::ui::PasteQueueOverlay::instance().shutdown();
    tools3000::ui::ToastOverlay::instance().shutdown();
    tools3000::ui::SpotlightOverlay::instance().shutdown();
    tools3000::ui::ScreenAnnotatorOverlay::instance().shutdown();
    tools3000::core::gpu::releaseSharedGpuContext();
    tools3000::core::RemoteMasterEngine::instance().shutdown();
    tools3000::core::WinUtils::emergencyFlushInputState();
    tools3000::core::StatsManager::instance().shutdown();
    if (!tools3000::core::ProcessShutdownCoordinator::shouldSkipCloudBackupOnExit(osShutdown)) {
        tools3000::core::backup::ConfigBackupService::instance().runAutoBackupOnExitIfEnabled();
    }
    tools3000::core::PerformanceMonitor::instance().stop();
    tools3000::core::MainThreadDispatcher::instance().shutdown();
    tools3000::core::ConfigManager::instance().shutdown();
    tools3000::core::Logger::shutdown();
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

static bool isAnyHostSurfaceActive() noexcept {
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

static void cleanupQuietIdleWorkingSet(HWND hwnd) {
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
    g_lastQuietIdleTrimTick.store(GetTickCount64(), std::memory_order_release);
}

static void maybeRunIdleMemoryWatermarkTrim(HWND hwnd) {
    // 温和静默水位守卫：按物理内存层级 (8GB/16GB/32GB+) 与系统盘介质 (SSD vs HDD) 动态自适应水位与冷却周期，
    // 既根治后台长时间飘高，又在机械硬盘上防高频清页造成 pagefile 硬缺页卡顿。
    const auto& resBudgets = tools3000::core::currentAdaptiveResourceBudgets();

    const ULONGLONG kWatermarkCooldownMs = resBudgets.idleTrimCooldownMs;
    const SIZE_T kPrivateWsWatermarkBytes = resBudgets.idlePrivateWsWatermarkBytes;
    const SIZE_T kTotalWsWatermarkBytes = resBudgets.idleTotalWsWatermarkBytes;

    const ULONGLONG now = GetTickCount64();
    const ULONGLONG lastTrim = g_lastQuietIdleTrimTick.load(std::memory_order_acquire);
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

LRESULT CALLBACK MessageWindowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow(
        "MessageWindowProc", hwnd, msg, wParam, lParam,
        [&]() -> LRESULT {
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
             wParam == TIMER_ID_PERIODIC_UPDATE_CHECK ||
             wParam == TIMER_ID_UPDATE_DOWNLOAD_RETRY ||
             wParam == TIMER_ID_FULLSCREEN_GUARD ||
             wParam == TIMER_ID_QUIET_IDLE_CLEANUP)) {
            KillTimer(hwnd, wParam);
            return 0;
        }
        if (wParam == TIMER_ID_PERFORMANCE_BASELINE) {
            KillTimer(hwnd, TIMER_ID_PERFORMANCE_BASELINE);
            if (auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance(); gpui.isConnected()) {
                (void)gpui.sendCommand("search", "hide", nlohmann::json::object());
            }
            const bool wrote = g_performanceScenarioOutput &&
                writePerformanceBaselineSnapshot(*g_performanceScenarioOutput);
            g_performanceScenarioOutput.reset();
            PostQuitMessage(wrote ? 0 : 1);
            return 0;
        }
        if (wParam == TIMER_ID_QUICKLOOK_REFRESH) {
            KillTimer(hwnd, TIMER_ID_QUICKLOOK_REFRESH);
            auto& quickLook = tools3000::ui::QuickLookWindow::instance();
            if (!quickLook.isVisible()) return 0;
            if (quickLook.isGpuiSearchVisible()) {
                tools3000::ui::NativeUiHostClient::gpuiInstance().sendEvent(
                    "search", "tools3000:syncQuickLook", nlohmann::json::object());
                return 0;
            }
            if (!g_quickLookEnabled.load(std::memory_order_acquire)) return 0;
            auto selected = tools3000::core::QuickLookSelectionRegistry::instance().resolveSelectedFileForForeground();
            if (selected.has_value()) {
                const std::wstring normSelected = tools3000::ui::normalizePreviewFilePath(*selected);
                if (!normSelected.empty() && _wcsicmp(normSelected.c_str(), quickLook.currentFilePath().c_str()) != 0) {
                    quickLook.previewFile(normSelected);
                }
            }
            return 0;
        }
        if (wParam == TIMER_ID_FULLSCREEN_GUARD) {
            syncForegroundFullscreenState(false);
            if ((++g_fullscreenGuardTickCounter % 5u) == 0u) {
                maybeRunIdleMemoryWatermarkTrim(hwnd);
            }
            return 0;
        }
        if (wParam == TIMER_ID_QUIET_IDLE_CLEANUP) {
            KillTimer(hwnd, TIMER_ID_QUIET_IDLE_CLEANUP);
            cleanupQuietIdleWorkingSet(hwnd);
            return 0;
        }
        if (wParam == TIMER_ID_CONFIG_DOMAIN_SYNC) {
            KillTimer(hwnd, TIMER_ID_CONFIG_DOMAIN_SYNC);
            tools3000::core::ConfigDomainSyncBridge::instance().flushPending();
            return 0;
        }
        if (wParam == TIMER_ID_PERIODIC_UPDATE_CHECK) {
            // 无论是休眠唤醒 20s 延迟触发还是 30 分钟常规心跳，触发后均恢复 30 分钟稳态周期
            const bool isResume = std::exchange(g_pendingUpdateCheckFromResume, false);
            SetTimer(hwnd, TIMER_ID_PERIODIC_UPDATE_CHECK,
                     tools3000::core::UpdateChecker::PeriodicCheckTickMs, nullptr);
            tools3000::core::UpdateChecker::instance().onPeriodicTick(isResume);
            return 0;
        }
        if (wParam == TIMER_ID_UPDATE_DOWNLOAD_RETRY) {
            KillTimer(hwnd, TIMER_ID_UPDATE_DOWNLOAD_RETRY);
            tools3000::core::UpdateChecker::instance().onPeriodicTick(false);
            return 0;
        }
        if (wParam == TIMER_ID_EXIT_FOR_UPDATE) {
            KillTimer(hwnd, TIMER_ID_EXIT_FOR_UPDATE);
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
            return 0;
        }
        if (wParam == tools3000::tray::TrayIcon::TIMER_ID_TRAY_RETRY) {
            tools3000::tray::TrayIcon::instance().ensureCreated(hwnd);
            return 0;
        }
    }

    if (msg == WM_HOTKEY) {
        // 真实物理热键触发时零开销自检 WH_KEYBOARD_LL 健康态（若被系统静默摘除且超 3s 无回调，带 5s 冷却自动重装自愈）
        tools3000::core::KeyboardHook::instance().ensureHealthyOnExternalTrigger();
        tools3000::core::HotkeyManager::instance().handleHotkeyMessage(wParam);
        return 0;
    }

    if (msg == WM_TOOLS3000_TEST_INJECT_KEY) {
        const DWORD vkCode = static_cast<DWORD>(LOWORD(wParam));
        const bool isKeyUp = (HIWORD(wParam) != 0);
        const UINT scanCode = static_cast<UINT>(LOWORD(lParam));
        return tools3000::core::KeyboardHook::instance().injectTestKeyEvent(vkCode, scanCode, isKeyUp) ? 1 : 0;
    }

    if (msg == WM_TOOLS3000_TEST_CLIPBOARD_CTRL) {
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
    if (msg == msgShowBroadcast || msg == WM_TOOLS3000_SHOW_SETTINGS) {
        tools3000::tray::TrayIcon::instance().ensureCreated(hwnd);
        showSettingsWindow();
        return 0;
    }

    if (g_wmWindowKitEditorResult != 0 && msg == g_wmWindowKitEditorResult) {
        const bool saved = (wParam != 0);
        const bool restoreSettings = (lParam != 0);
        tools3000::core::WindowKitController::instance().handleLayoutEditorResult(saved);
        if (restoreSettings) {
            showSettingsWindow();
        }
        return 0;
    }

    if (g_wmWindowKitWorkspaceCaptureResult != 0 && msg == g_wmWindowKitWorkspaceCaptureResult) {
        const bool captured = (wParam != 0);
        const bool restoreSettings = (lParam != 0);
        tools3000::core::WindowKitController::instance().handleWorkspaceCaptureResult(captured);
        if (restoreSettings) {
            showSettingsWindow();
        }
        return 0;
    }

    if (g_wmWindowKitQuickSwitchBounds != 0 && msg == g_wmWindowKitQuickSwitchBounds) {
        tools3000::core::WindowKitController::instance().handleQuickSwitchBoundsResult();
        return 0;
    }

    if (g_wmWindowKitWorkspaceDialogJump != 0 && msg == g_wmWindowKitWorkspaceDialogJump) {
        tools3000::core::WindowKitController::instance().handleWorkspaceDialogJumpResult();
        return 0;
    }

    if (g_wmWindowKitOpenWorkspaceManager != 0 && msg == g_wmWindowKitOpenWorkspaceManager) {
        showSettingsWindow("window_manager", "workspaces");
        tools3000::core::MessageBridge::instance().pushEvent("settings:navigate", {
            {"page", "window_manager"},
            {"tabId", "workspaces"}
        });
        return 0;
    }

    if (g_wmWindowKitAlwaysOnTopResult != 0 && msg == g_wmWindowKitAlwaysOnTopResult) {
        tools3000::core::WindowKitController::instance().handleAlwaysOnTopResult(
            static_cast<int>(wParam),
            reinterpret_cast<HWND>(lParam));
        return 0;
    }

    if (g_wmLaunchWorkspaceRequest != 0 && msg == g_wmLaunchWorkspaceRequest) {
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

    if (g_wmPinImageRequest != 0 && msg == g_wmPinImageRequest) {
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

    if (g_wmShellActionRequest != 0 && msg == g_wmShellActionRequest) {
        if (const auto req = tools3000::core::ShellIntegrationManager::consumeCliActionRequest(tools3000::ui::kShellActionCliFileName);
            req.has_value()) {
            tools3000::ui::dispatchShellContextAction(req->first, req->second);
        }
        return 0;
    }

    if (g_wmOpenSettingsPageRequest != 0 && msg == g_wmOpenSettingsPageRequest) {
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

    if (g_wmOpenTodoListRequest != 0 && msg == g_wmOpenTodoListRequest) {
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

    if (g_wmTaskbarCreated != 0 && msg == g_wmTaskbarCreated) {
        LOG_INFO("检测到系统任务栏重建 (TaskbarCreated)，重新注册托盘图标");
        tools3000::tray::TrayIcon::instance().recreate();
        return 0;
    }

    if (msg == WM_SETTINGCHANGE || msg == WM_THEMECHANGED) {
        tools3000::core::WinUtils::applyNativeMenuTheme();
        tools3000::tray::TrayIcon::instance().refreshThemeIcon();
        auto& cfg = tools3000::core::ConfigManager::instance();
        const std::string configuredTheme = cfg.get<std::string>("/general/theme", "system");
        if (configuredTheme == "system") {
            tools3000::core::EventBus::instance().publish(tools3000::core::ThemeChangedEvent{
                configuredTheme, cfg.get<std::string>("/general/accentColor", "blue"), cfg.get<std::string>("/general/trayIconTheme", "system")
            });
            tools3000::core::MessageBridge::instance().broadcastAppearanceChanged(true);
        }
        return 0;
    }

    if (msg == WM_DISPLAYCHANGE) {
        tools3000::ui::CinemaZoomEngine::instance().handleSystemInterruption("display_change");
        return 0;
    }

    if (msg == WM_WTSSESSION_CHANGE) {
        tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
        tools3000::core::EventBus::instance().publish(tools3000::core::SystemSessionChangedEvent{static_cast<uint32_t>(wParam)});
        if (wParam == WTS_SESSION_LOCK || wParam == WTS_SESSION_LOGOFF) {
            LOG_INFO("检测到 Windows 系统会话锁屏或注销 (0x{:X})，主动挂起渲染并释放物理内存", wParam);
            tools3000::keyboard_remapper::KeyboardRemapper::instance().resetRuntimeState();
            tools3000::keyboard_remapper::MouseRemapper::instance().resetRuntimeState();
            tools3000::ui::CinemaZoomEngine::instance().handleSystemInterruption("session_lock_or_logoff");
            tools3000::ui::SpotlightOverlay::instance().dismiss();
            tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
            tools3000::core::WinUtils::trimWorkingSet();
        } else if (wParam == WTS_SESSION_UNLOCK) {
            LOG_INFO("检测到 Windows 系统会话解锁，恢复正常工作状态");
            g_pendingUpdateCheckFromResume = true;
            SetTimer(hwnd, TIMER_ID_PERIODIC_UPDATE_CHECK,
                     tools3000::core::UpdateChecker::ResumeCheckDelayMs, nullptr);
        }
        return 0;
    }

    if (msg == WM_POWERBROADCAST) {
        if (wParam == PBT_POWERSETTINGCHANGE && lParam != 0) {
            const auto* setting = reinterpret_cast<const POWERBROADCAST_SETTING*>(lParam);
            if (setting->PowerSetting == GUID_CONSOLE_DISPLAY_STATE && setting->DataLength >= 1) {
                if (setting->Data[0] == 0) {
                    LOG_INFO("Display power off detected (GUID_CONSOLE_DISPLAY_STATE=0); dismissing transient overlays");
                    tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
                    tools3000::ui::CinemaZoomEngine::instance().handleSystemInterruption("display_off");
                    tools3000::ui::SpotlightOverlay::instance().dismiss();
                    tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
                }
            }
            return TRUE;
        }
        tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
        tools3000::core::EventBus::instance().publish(tools3000::core::SystemPowerChangedEvent{static_cast<uint32_t>(wParam)});
        if (wParam == PBT_APMSUSPEND) {
            LOG_INFO("检测到系统进入休眠或睡眠 (0x{:X})，主动挂起渲染并释放物理内存", wParam);
            tools3000::keyboard_remapper::KeyboardRemapper::instance().resetRuntimeState();
            tools3000::keyboard_remapper::MouseRemapper::instance().resetRuntimeState();
            tools3000::ui::CinemaZoomEngine::instance().handleSystemInterruption("power_suspend");
            tools3000::ui::SpotlightOverlay::instance().dismiss();
            tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
            tools3000::core::WinUtils::trimWorkingSet();
        } else if (wParam == PBT_APMRESUMEAUTOMATIC || wParam == PBT_APMRESUMESUSPEND) {
            LOG_INFO("检测到系统从休眠或睡眠中唤醒 (0x{:X})，防御性重置输入拦截状态", wParam);
            // 延迟 20 秒等待 Wi-Fi / DHCP 网络恢复就绪后再静默检查更新与补拉失败下载
            g_pendingUpdateCheckFromResume = true;
            SetTimer(hwnd, TIMER_ID_PERIODIC_UPDATE_CHECK,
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
            if (g_fullscreenWinEventHook) { UnhookWinEvent(g_fullscreenWinEventHook); g_fullscreenWinEventHook = nullptr; }
            if (g_fullscreenMoveSizeHook) { UnhookWinEvent(g_fullscreenMoveSizeHook); g_fullscreenMoveSizeHook = nullptr; }
            tools3000::core::HotkeyManager::instance().shutdown();
            tools3000::tray::TrayIcon::instance().fastDestroyForOsShutdown();
            KillTimer(hwnd, TIMER_ID_FULLSCREEN_GUARD);
            KillTimer(hwnd, TIMER_ID_PERIODIC_UPDATE_CHECK);
            KillTimer(hwnd, TIMER_ID_UPDATE_DOWNLOAD_RETRY);
            KillTimer(hwnd, tools3000::tray::TrayIcon::TIMER_ID_TRAY_RETRY);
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
        KillTimer(hwnd, TIMER_ID_FULLSCREEN_GUARD);
        KillTimer(hwnd, TIMER_ID_PERIODIC_UPDATE_CHECK);
        KillTimer(hwnd, TIMER_ID_UPDATE_DOWNLOAD_RETRY);
        KillTimer(hwnd, TIMER_ID_CONFIG_DOMAIN_SYNC);
        if (g_fullscreenWinEventHook) {
            UnhookWinEvent(g_fullscreenWinEventHook);
            g_fullscreenWinEventHook = nullptr;
        }
        if (g_displayPowerNotify) {
            UnregisterPowerSettingNotification(g_displayPowerNotify);
            g_displayPowerNotify = nullptr;
        }
        if (g_powerNotify) {
            UnregisterSuspendResumeNotification(g_powerNotify);
            g_powerNotify = nullptr;
        }
        WTSUnRegisterSessionNotification(hwnd);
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
