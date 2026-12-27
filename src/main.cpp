// ─────────────────────────────────────────────────────────────────────────────
// main.cpp — Tools3000 程序薄入口点 (宿主装配已下沉至 src/host/)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>
#include <commdlg.h>
#include <objbase.h>
#include <shobjidl.h>

#include <algorithm>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <string>
#include <thread>

#include <nlohmann/json.hpp>

#include "core/crash/CrashHandler.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/AutoStartPolicy.h"
#include "core/logger/Logger.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "host/HostCliAndSingleInstance.h"
#include "host/HostForegroundAndShortcuts.h"
#include "host/HostMessageWindow.h"
#include "host/HostStartupBootstrap.h"
#include "host/HostSubsystemLifecycle.h"
#include "ui/DataDirMigrationRpc.h"

namespace {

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

}  // namespace

// ─────────────────────────────────────────────────────────────────────────────
// WinMain — 程序入口
// ─────────────────────────────────────────────────────────────────────────────
int WINAPI wWinMain(HINSTANCE hInstance, HINSTANCE /*hPrevInstance*/,
                    LPWSTR /*lpCmdLine*/, int /*nCmdShow*/) {
    if (const auto migRc = tools3000::ui::tryRunDataDirMigrationWorkerFromCmdLine(); migRc.has_value()) {
        return *migRc;
    }

    // 最早期挂载轻量全局异常过滤器，覆盖短命 --worker / --unlock / 单实例探测与提权交接退场路径，杜绝无堆栈静默崩溃
    tools3000::core::CrashHandler::install(tools3000::core::WinUtils::getAppDataDirectory() / L"crashdumps");

    if (const auto earlyRc = tools3000::host::tryDispatchEarlyCliMode(hInstance, &runMultiImageDialogWorkerFromJobFile);
        earlyRc.has_value()) {
        return *earlyRc;
    }

    // 提升进程优先级为 HIGH_PRIORITY_CLASS，确保在高负荷系统下鼠标手势与全局热键调度不被饿死
    SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);

    tools3000::host::registerEarlyBroadcastMessages();
    const auto startupBeganAt = std::chrono::steady_clock::now();

    // ── 0b. 高分屏 (DPI) 感知 ─────────────────────────────────────────────
    tools3000::core::WinUtils::enableHighDpiSupport();

    // ── 1. 单实例检测 ────────────────────────────────────────────────────
    if (!tools3000::host::checkSingleInstance()) {
        return 0;
    }

    // ── 2. COM 初始化与 Job Object 生命周期绑定 ──────────────────────────
    const HRESULT hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (FAILED(hr)) {
        MessageBoxW(
            nullptr,
            tools3000::core::UiI18n::trWCstr(L"COM 初始化失败", L"Failed to initialize COM subsystem."),
            tools3000::core::UiI18n::trWCstr(L"Tools3000 错误", L"Tools3000 Error"),
            MB_OK | MB_ICONERROR | tools3000::core::resolveMessageBoxRtlFlags());
        tools3000::host::releaseSingleInstanceMutex();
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

    // ── 3. 崩溃处理器（重新锚定异常过滤器，防止 COM/子系统初始化覆写） ──
    tools3000::core::CrashHandler::reinstallFilter();

    // ── 4-5. 探测语言、初始化日志、性能监控与配置管理器 ─────────────────
    tools3000::host::probeStartupLanguage();
    if (!tools3000::host::initializeCoreLoggingAndConfig()) {
        return 1;
    }

    // ── 5b. 安装包初始模块补丁与按配置自动提权 ──────────────────────────
    tools3000::host::applyInitialModulesPatch();
    tools3000::host::autoElevateOnStartupIfConfigured();

    // ── 6. 创建隐藏消息窗口 ─────────────────────────────────────────────
    HWND hwndMessage = tools3000::host::createMessageWindow(hInstance);
    if (!hwndMessage) {
        LOG_ERROR("无法创建消息窗口");
        tools3000::core::ConfigManager::instance().shutdown();
        tools3000::core::PerformanceMonitor::instance().stop();
        tools3000::core::Logger::shutdown();
        tools3000::host::releaseSingleInstanceMutex();
        CoUninitialize();
        return 1;
    }
    tools3000::core::MainThreadDispatcher::instance().initialize(hwndMessage);
    tools3000::host::registerSessionAndPowerNotifications(hwndMessage);

    // ── 7. 初始化其他子系统与后置 CLI 动作 ───────────────────────────────
    const auto startupActions = tools3000::host::capturePostInitCliActions();
    tools3000::host::initializeSubsystems(hwndMessage);
    tools3000::host::dispatchPostInitCliActions(startupActions);

    tools3000::core::PerformanceMonitor::instance().recordLatency(
        "startup.core",
        std::chrono::duration<double, std::milli>(
            std::chrono::steady_clock::now() - startupBeganAt).count());

    tools3000::host::runStartupPerformanceBaselineIfRequested(hwndMessage);

    // 用户主动启动时直接呈现设置；开机自启动使用 --silent 静默驻留托盘。
    if (!startupActions.silentStart) {
        tools3000::host::showSettingsWindow();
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

    tools3000::host::shutdownSubsystems();
    tools3000::host::releaseHostHotkeysAndMessageWindow(hwndMessage);
    tools3000::host::releaseSingleInstanceMutex();

    // 防僵尸终结退场：保留 CoUninitialize() 1200ms 熔断守护，并在返回后直接终结进程。
    std::thread([finalExitCode]() {
        Sleep(1200);
        TerminateProcess(GetCurrentProcess(), static_cast<UINT>(finalExitCode));
    }).detach();

    CoUninitialize();
    TerminateProcess(GetCurrentProcess(), static_cast<UINT>(finalExitCode));
    return finalExitCode;
}
