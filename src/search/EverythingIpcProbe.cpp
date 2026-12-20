// EverythingIpcProbe.cpp — 搜索插件侧的 Everything 可用性探测实现

#include "search/EverythingIpcProbe.h"

#include "common/search_protocol/EverythingIpcProtocol.h"
#include "core/logger/Logger.h"
#include "search/ServiceStartupPolicy.h"

#include <windows.h>

#include <string>

namespace tools3000::search::everything {
namespace {

constexpr const wchar_t* kScmServiceName = L"Tools3000_SearchService";

bool queryProcessImageName(DWORD pid, std::wstring& out) {
    HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!process) return false;
    std::wstring buffer(1024, L'\0');
    DWORD size = static_cast<DWORD>(buffer.size());
    const BOOL ok = QueryFullProcessImageNameW(process, 0, buffer.data(), &size);
    CloseHandle(process);
    if (!ok) return false;
    buffer.resize(size);
    out = std::move(buffer);
    return true;
}

bool isEverythingImage(const std::wstring& image) {
    const size_t pos = image.find_last_of(L"\\/");
    const std::wstring_view name =
        (pos == std::wstring::npos) ? std::wstring_view(image) : std::wstring_view(image).substr(pos + 1);
    return CompareStringOrdinal(name.data(), static_cast<int>(name.size()),
                                tools3000::service::everything::kEverythingProcessImageName, -1, TRUE) == CSTR_EQUAL;
}

struct EnumEverythingWindowCtx {
    HWND hwnd = nullptr;
    DWORD selfPid = 0;
};

BOOL CALLBACK enumEverythingWindowProc(HWND hwnd, LPARAM lParam) {
    auto* ctx = reinterpret_cast<EnumEverythingWindowCtx*>(lParam);
    if (!ctx) return FALSE;
    wchar_t className[128]{};
    if (GetClassNameW(hwnd, className, static_cast<int>(std::size(className))) <= 0) return TRUE;
    if (CompareStringOrdinal(className, -1,
                             tools3000::service::everything::kEverythingWindowClassName, -1, TRUE) != CSTR_EQUAL) {
        return TRUE;
    }
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == 0 || pid == ctx->selfPid) return TRUE;
    std::wstring image;
    // 拿不到映像名就跳过：宁可判定不可用，也不能把探测发给 Tools3000 自己的兼容桥窗口。
    if (!queryProcessImageName(pid, image) || !isEverythingImage(image)) return TRUE;
    ctx->hwnd = hwnd;
    return FALSE;
}

HWND findEverythingWindow() {
    EnumEverythingWindowCtx ctx{};
    ctx.selfPid = GetCurrentProcessId();
    EnumWindows(enumEverythingWindowProc, reinterpret_cast<LPARAM>(&ctx));
    return ctx.hwnd;
}

}  // namespace

bool isIpcReady() {
    const HWND hwnd = findEverythingWindow();
    if (!hwnd) return false;

    DWORD_PTR result = 0;
    const LRESULT sent = SendMessageTimeoutW(
        hwnd, WM_USER, tools3000::service::everything::kProbeIsDbLoaded, 0,
        SMTO_ABORTIFHUNG | SMTO_NORMAL, 800, &result);
    return sent != 0 && result != 0;
}

bool scmServiceActive() {
    SC_HANDLE scm = OpenSCManagerW(nullptr, nullptr, SC_MANAGER_CONNECT);
    if (!scm) return false;
    SC_HANDLE service = OpenServiceW(scm, kScmServiceName, SERVICE_QUERY_STATUS);
    if (!service) {
        CloseServiceHandle(scm);
        return false;
    }
    bool active = false;
    SERVICE_STATUS_PROCESS status{};
    DWORD bytesNeeded = 0;
    if (QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO, reinterpret_cast<LPBYTE>(&status),
                             sizeof(status), &bytesNeeded)) {
        active = (status.dwCurrentState == SERVICE_RUNNING ||
                  status.dwCurrentState == SERVICE_START_PENDING);
    }
    CloseServiceHandle(service);
    CloseServiceHandle(scm);
    return active;
}

bool tryStopScmService() {
    SC_HANDLE scm = OpenSCManagerW(nullptr, nullptr, SC_MANAGER_CONNECT);
    if (!scm) return false;
    SC_HANDLE service = OpenServiceW(scm, kScmServiceName, SERVICE_STOP | SERVICE_QUERY_STATUS);
    if (!service) {
        LOG_WARN("SearchPlugin: cannot open the SCM search service to stop it (error={}), keeping the original policy",
                 GetLastError());
        CloseServiceHandle(scm);
        return false;
    }
    bool stopped = false;
    SERVICE_STATUS status{};
    if (ControlService(service, SERVICE_CONTROL_STOP, &status)) {
        for (int attempt = 0; attempt < 50; ++attempt) {
            SERVICE_STATUS_PROCESS current{};
            DWORD bytesNeeded = 0;
            if (!QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO, reinterpret_cast<LPBYTE>(&current),
                                      sizeof(current), &bytesNeeded)) {
                break;
            }
            if (current.dwCurrentState == SERVICE_STOPPED) {
                stopped = true;
                break;
            }
            Sleep(100);
        }
    } else {
        LOG_WARN("SearchPlugin: stopping the SCM search service was denied (error={}), keeping the original policy",
                 GetLastError());
    }
    CloseServiceHandle(service);
    CloseServiceHandle(scm);
    return stopped;
}

bool preferPortableService(bool forcePortable) {
    if (forcePortable) return true;
    if (!isIpcReady()) return false;

    const bool scmActive = scmServiceActive();
    const bool scmStopped = scmActive && tryStopScmService();
    const bool preferPortable =
        tools3000::search::shouldPreferPortableForEverything(true, scmActive && !scmStopped);
    if (preferPortable) {
        LOG_INFO("SearchPlugin: local Everything IPC is available{}, using the portable search process "
                 "(same-session direct IPC, zero duplicate indexing)",
                 scmStopped ? " and the running SCM search service has been stopped" : "");
    }
    return preferPortable;
}

}  // namespace tools3000::search::everything
