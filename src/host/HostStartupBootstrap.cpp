// ─────────────────────────────────────────────────────────────────────────────
// HostStartupBootstrap.cpp — 宿主启动引导、短命 Worker 分发与 CLI 后置动作实现
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostStartupBootstrap.h"

#include "core/config/ConfigManager.h"
#include "core/crash/CrashHandler.h"
#include "core/crash/CrashSessionTracker.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/AutoStartPolicy.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/logger/Logger.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/Tools3000Version.h"
#include "core/utils/ElevationPolicy.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/OutOfProcessShellWorker.h"
#include "core/utils/SessionIsolation.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"
#include "host/HostCliAndSingleInstance.h"
#include "host/HostForegroundAndShortcuts.h"
#include "host/HostMessageWindow.h"
#include "host/HostRuntimeState.h"
#include "host/ManagedChildRegistry.h"
#include "tray/TrayIcon.h"
#include "ui/FileLocksmithWindow.h"
#include "ui/QuickLookOfficePdfWorker.h"
#include "ui/QuickLookPreviewHost.h"
#include "ui/QuickLookVideoHost.h"
#include "ui/ShellActionCliDispatcher.h"

#include <objbase.h>
#include <shellapi.h>
#include <zlib.h>

#include <chrono>
#include <fstream>
#include <iterator>
#include <nlohmann/json.hpp>
#include <vector>

namespace tools3000::host {

std::optional<int> tryDispatchEarlyCliMode(HINSTANCE hInstance, MultiImageDialogWorkerFn multiImageWorkerFn) {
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
            if (multiImageWorkerFn != nullptr) {
                if (const auto jobPath = commandLinePathValue(L"--job="); jobPath.has_value()) {
                    dlgExitCode = multiImageWorkerFn(*jobPath);
                }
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
        if (*workerMode == L"office-pdf") {
            // 独立隔离短命进程：调用本机 LibreOffice / PowerPoint / WPS 静默导出缓存 PDF
            const auto jobPath = commandLinePathValue(L"--job=");
            return jobPath ? tools3000::ui::runQuickLookOfficePdfWorker(*jobPath) : 1;
        }
        if (*workerMode == L"video-player") {
            // 独立隔离 STA 子进程：动态加载 Windows 原生 MFPlay 硬解视频并严格隔离句柄
            const HRESULT oleHr = OleInitialize(nullptr);
            int videoExitCode = 1;
            if (const auto jobPath = commandLinePathValue(L"--job="); jobPath.has_value()) {
                videoExitCode = tools3000::ui::runQuickLookVideoPlayerWorker(*jobPath);
            }
            if (SUCCEEDED(oleHr)) {
                OleUninitialize();
            }
            return videoExitCode;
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

    return std::nullopt;
}

void registerEarlyBroadcastMessages() {
    auto& state = HostRuntimeState::instance();
    state.wmTaskbarCreated = RegisterWindowMessageW(L"TaskbarCreated");
    if (state.wmTaskbarCreated != 0) {
        ChangeWindowMessageFilter(state.wmTaskbarCreated, MSGFLT_ADD);
    }
    ChangeWindowMessageFilter(tools3000::tray::TrayIcon::WM_TRAYICON, MSGFLT_ADD);
    ChangeWindowMessageFilter(kWmShowSettings, MSGFLT_ADD);
    const UINT msgShowSettingsEarly = RegisterWindowMessageW(L"Tools3000_ShowSettings_Broadcast");
    if (msgShowSettingsEarly != 0) {
        ChangeWindowMessageFilter(msgShowSettingsEarly, MSGFLT_ADD);
    }
}

void probeStartupLanguage() {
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
}

bool initializeCoreLoggingAndConfig() {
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
        return false;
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
    return true;
}

void applyInitialModulesPatch() {
    const auto initialModulesPath = tools3000::core::WinUtils::getExeDirectory() / L"initial_modules.json";
    std::error_code ecInit;
    if (!std::filesystem::exists(initialModulesPath, ecInit)) {
        return;
    }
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
                            registerPicasaFromInitialModules();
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

void autoElevateOnStartupIfConfigured() {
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
            // 全部持久化资源与单实例锁已安全释放，与正常退出路径保持一致跳过 LdrShutdownProcess 静态析构竞态
            ::TerminateProcess(::GetCurrentProcess(), 0);
        }
        LOG_WARN("自动提权被取消或失败，以普通权限继续运行");
    }
}

StartupCliActions capturePostInitCliActions() {
    StartupCliActions actions{};
    actions.cliLaunchWorkspace = extractLaunchWorkspaceArg();
    actions.cliPinImage = extractCliNamedArg(L"--pin-image");
    actions.cliOcrImage = extractCliNamedArg(L"--ocr-image");
    actions.cliShellAction = tools3000::ui::extractCliShellActionArg(extractCliNamedArg);
    actions.cliOpenSettings = extractCliNamedArg(L"--open-settings");
    actions.silentStart = hasCommandLineFlag(L"--silent") ||
                          hasCommandLineFlag(L"--autostart") ||
                          actions.cliLaunchWorkspace.has_value() ||
                          actions.cliPinImage.has_value() ||
                          actions.cliOcrImage.has_value() ||
                          actions.cliShellAction.has_value();
    return actions;
}

void dispatchPostInitCliActions(const StartupCliActions& actions) {
    if (actions.cliShellAction.has_value()) {
        const std::string actionCopy = actions.cliShellAction->first;
        const std::wstring targetCopy = actions.cliShellAction->second;
        tools3000::core::MainThreadDispatcher::instance().postDeferred([actionCopy, targetCopy]() {
            tools3000::ui::dispatchShellContextAction(actionCopy, targetCopy);
        });
    }
    if (actions.cliLaunchWorkspace.has_value() && !actions.cliLaunchWorkspace->empty()) {
        const std::string wsIdUtf8 = tools3000::core::WinUtils::wstringToUtf8(*actions.cliLaunchWorkspace);
        tools3000::core::MainThreadDispatcher::instance().post([wsIdUtf8]() {
            tools3000::core::WindowKitController::instance().launchWorkspaceById(wsIdUtf8);
        });
    }
    if (actions.cliPinImage.has_value() && !actions.cliPinImage->empty()) {
        const std::string imgPathUtf8 = tools3000::core::WinUtils::wstringToUtf8(*actions.cliPinImage);
        tools3000::core::MainThreadDispatcher::instance().post([imgPathUtf8]() {
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionPinImageFileEvent{imgPathUtf8, false, false, false});
        });
    }
    if (actions.cliOcrImage.has_value() && !actions.cliOcrImage->empty()) {
        const std::string imgPathUtf8 = tools3000::core::WinUtils::wstringToUtf8(*actions.cliOcrImage);
        tools3000::core::MainThreadDispatcher::instance().post([imgPathUtf8]() {
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionPinImageFileEvent{imgPathUtf8, false, false, true});
        });
    }
    if (actions.cliOpenSettings.has_value() && !actions.cliOpenSettings->empty()) {
        const std::string pageUtf8 = tools3000::core::WinUtils::wstringToUtf8(*actions.cliOpenSettings);
        tools3000::core::MainThreadDispatcher::instance().postDeferred([pageUtf8]() {
            tools3000::core::MessageBridge::instance().pushEvent("settings:navigate", {
                {"page", pageUtf8}
            });
        });
    }
}

void runStartupPerformanceBaselineIfRequested(HWND hwndMessage) {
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
            HostRuntimeState::instance().performanceScenarioOutput = *output;
            const auto showBeganAt = std::chrono::steady_clock::now();
            showSearchWindowForActiveEngine("", false);
            tools3000::core::PerformanceMonitor::instance().recordLatency(
                "search.hostShow",
                std::chrono::duration<double, std::milli>(
                    std::chrono::steady_clock::now() - showBeganAt).count());
            // Keep the surface visible for one short message-pump turn so real
            // GPUI host show work completes, then cleanly hide and exit.
            SetTimer(hwndMessage, kTimerPerformanceBaseline, 250, nullptr);
        } else {
            LOG_ERROR("Unknown performance baseline scenario: {}",
                      tools3000::core::WinUtils::wstringToUtf8(*scenario));
            PostQuitMessage(1);
        }
    }
}

}  // namespace tools3000::host
