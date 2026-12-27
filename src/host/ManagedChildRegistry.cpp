// ─────────────────────────────────────────────────────────────────────────────
// ManagedChildRegistry.cpp — 宿主三类受管子进程注册表、短命 Worker 与继任者启动器
// ─────────────────────────────────────────────────────────────────────────────

#include "host/ManagedChildRegistry.h"

#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"
#include "host/HostCliAndSingleInstance.h"
#include "ui/NativeUiHostClient.h"
#include "ui/UiEnginePolicy.h"

#include <objbase.h>
#include <shellapi.h>
#include <shldisp.h>
#include <shobjidl.h>

#include <filesystem>
#include <iterator>

namespace tools3000::host {

const std::vector<ManagedChildDescriptor>& ManagedChildRegistry::descriptors() {
    static const std::vector<ManagedChildDescriptor> kDescriptors = {
        {
            "gpui_host",
            L"Tools3000_GpuiHost.exe",
            ChildProcessKind::OnDemandResident,
            ResidentLaunchPolicy::LazyOnDemand,
            false,
            true,
            4000u,
        },
        {
            "window_kit",
            L"Tools3000_WindowKit.exe",
            ChildProcessKind::OnDemandResident,
            ResidentLaunchPolicy::ConfigDrivenOnDemand,
            false,
            true,
            4500u,
        },
        {
            "search_service",
            L"Tools3000_Service.exe",
            ChildProcessKind::OnDemandResident,
            ResidentLaunchPolicy::DemandStartOnly,
            false,
            false,
            0u,
        },
        {
            "todo_quick_add_worker",
            L"Tools3000_GpuiHost.exe",
            ChildProcessKind::EphemeralWorker,
            ResidentLaunchPolicy::EphemeralJobBounded,
            false,
            true,
            3000u,
        },
        {
            "picasa_register_worker",
            L"Tools3000_Picasa_Viewer.exe",
            ChildProcessKind::EphemeralWorker,
            ResidentLaunchPolicy::EphemeralJobBounded,
            false,
            true,
            5000u,
        },
        {
            "multi_image_dialog_worker",
            L"Tools3000.exe",
            ChildProcessKind::EphemeralWorker,
            ResidentLaunchPolicy::EphemeralJobBounded,
            false,
            true,
            600000u,
        },
        {
            "integrity_successor",
            L"Tools3000.exe",
            ChildProcessKind::IntegritySuccessor,
            ResidentLaunchPolicy::HandoffSuccessor,
            false,
            false,
            30000u,
        },
    };
    return kDescriptors;
}

const ManagedChildDescriptor* ManagedChildRegistry::find(std::string_view id) {
    for (const auto& entry : descriptors()) {
        if (entry.id == id) {
            return &entry;
        }
    }
    return nullptr;
}

bool ManagedChildRegistry::canAutoLaunchOnHostStartup(std::string_view id) noexcept {
    const auto* desc = find(id);
    if (!desc) {
        return false;
    }
    // 严格遵守 DEMAND_START 契约与按需惰性拉起红线：
    // search_service / gpui_host / window_kit / worker / successor 均不得在宿主冷启阶段无条件预拉起。
    if (desc->policy == ResidentLaunchPolicy::DemandStartOnly) {
        return false;
    }
    return false;
}

bool ManagedChildRegistry::isDemandStartOnly(std::string_view id) noexcept {
    const auto* desc = find(id);
    return desc != nullptr && desc->policy == ResidentLaunchPolicy::DemandStartOnly;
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

bool quickAddTodoViaBinary(const nlohmann::json& payload) {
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
    (void)tools3000::core::WinUtils::assignProcessToCurrentJob(pi.hProcess);
    const DWORD waitRes = WaitForSingleObject(pi.hProcess, 3000);
    DWORD exitCode = 1;
    if (waitRes == WAIT_OBJECT_0) {
        GetExitCodeProcess(pi.hProcess, &exitCode);
    }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return waitRes == WAIT_OBJECT_0 && exitCode == 0;
}

void registerPicasaFromInitialModules() {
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
    if (alreadyRegistered) {
        return;
    }

    const auto viewerExe =
        tools3000::core::WinUtils::getExeDirectory() / L"Tools3000_Picasa_Viewer.exe";
    const DWORD attrs = GetFileAttributesW(viewerExe.c_str());
    const bool safeBinary =
        attrs != INVALID_FILE_ATTRIBUTES &&
        (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0 &&
        (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0;
    if (!safeBinary) {
        return;
    }

    std::wstring cmdLine = L"\"" + viewerExe.wstring() + L"\" --register-silent";
    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    if (CreateProcessW(
            viewerExe.c_str(), cmdLine.data(), nullptr, nullptr, FALSE,
            CREATE_NO_WINDOW, nullptr, viewerExe.parent_path().c_str(), &si, &pi)) {
        (void)tools3000::core::WinUtils::assignProcessToCurrentJob(pi.hProcess);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        LOG_INFO("安装器初始配置已启用 Picasa 图片查看器，正在后台自动关联全部支持的图片格式");
    } else {
        LOG_WARN("安装器初始配置触发 Picasa 图片查看器自动关联失败: error={}",
                 GetLastError());
    }
}

}  // namespace tools3000::host
