#include "ui/QuickLookPreviewHost.h"
#include "common/SafePathProbe.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <objbase.h>
#include <ole2.h>
#include <shlwapi.h>
#include <shobjidl.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <memory>
#include <vector>

#pragma comment(lib, "shlwapi.lib")

namespace tools3000::ui {

namespace {

constexpr wchar_t kPreviewHandlerIidStr[] = L"{8895b1c6-b41f-4c1c-a562-0d564250836f}";
constexpr wchar_t kPreviewHostWndClass[] = L"Tools3000_QuickLookPreviewHost";
constexpr uint64_t kPreviewHostLaunchTimeoutMs = 5500;
constexpr uint64_t kMaxInMemoryStreamBytes = 64ULL * 1024ULL * 1024ULL;

bool isValidGuidString(const std::wstring& value) noexcept {
    if (value.size() < 36 || value.size() > 40) return false;
    CLSID clsid{};
    return SUCCEEDED(CLSIDFromString(value.c_str(), &clsid)) && !IsEqualCLSID(clsid, CLSID_NULL);
}

std::wstring queryRegistryDefaultString(HKEY root, const std::wstring& subKey) {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(root, subKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS || !hKey) {
        return {};
    }
    wchar_t buf[128]{};
    DWORD bytes = sizeof(buf);
    DWORD type = 0;
    std::wstring out;
    if (RegQueryValueExW(hKey, nullptr, nullptr, &type, reinterpret_cast<LPBYTE>(buf), &bytes) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ) && bytes >= sizeof(wchar_t)) {
        const size_t chars = bytes / sizeof(wchar_t);
        out.assign(buf, buf + chars);
        while (!out.empty() && out.back() == L'\0') out.pop_back();
    }
    RegCloseKey(hKey);
    return out;
}

bool createInMemoryIStreamFromFileZeroLock(const std::wstring& filePath, IStream** outStream) {
    if (!outStream) return false;
    *outStream = nullptr;

    HANDLE hFile = CreateFileW(
        filePath.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }

    LARGE_INTEGER sz{};
    if (!GetFileSizeEx(hFile, &sz) || sz.QuadPart <= 0 ||
        static_cast<uint64_t>(sz.QuadPart) > kMaxInMemoryStreamBytes) {
        CloseHandle(hFile);
        return false;
    }

    const SIZE_T totalBytes = static_cast<SIZE_T>(sz.QuadPart);
    HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, totalBytes);
    if (!hMem) {
        CloseHandle(hFile);
        return false;
    }

    void* ptr = GlobalLock(hMem);
    if (!ptr) {
        GlobalFree(hMem);
        CloseHandle(hFile);
        return false;
    }

    size_t offset = 0;
    auto* dst = static_cast<uint8_t*>(ptr);
    while (offset < totalBytes) {
        const DWORD chunk = static_cast<DWORD>((std::min<size_t>)(totalBytes - offset, 1024 * 1024));
        DWORD readNow = 0;
        if (!ReadFile(hFile, dst + offset, chunk, &readNow, nullptr) || readNow == 0) {
            break;
        }
        offset += readNow;
    }
    GlobalUnlock(hMem);
    CloseHandle(hFile);

    if (offset != totalBytes) {
        GlobalFree(hMem);
        return false;
    }

    if (FAILED(CreateStreamOnHGlobal(hMem, TRUE, outStream)) || !*outStream) {
        GlobalFree(hMem);
        return false;
    }
    return true;
}

// SEH 保护 COM 调用，彻底防止老旧第三方预览插件在 Worker 中留下未捕获崩溃框
HRESULT sehDoPreview(IPreviewHandler* handler) noexcept {
    if (!handler) return E_POINTER;
    __try {
        return handler->DoPreview();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return E_FAIL;
    }
}

HRESULT sehSetWindow(IPreviewHandler* handler, HWND hwnd, const RECT* rc) noexcept {
    if (!handler) return E_POINTER;
    __try {
        return handler->SetWindow(hwnd, rc);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return E_FAIL;
    }
}

HRESULT sehSetRect(IPreviewHandler* handler, const RECT* rc) noexcept {
    if (!handler) return E_POINTER;
    __try {
        return handler->SetRect(rc);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return E_FAIL;
    }
}

void sehUnloadAndRelease(IPreviewHandler*& handler) noexcept {
    if (!handler) return;
    __try {
        handler->Unload();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
    __try {
        handler->Release();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
    handler = nullptr;
}

struct PreviewHostWorkerState {
    IPreviewHandler* handler = nullptr;
    HWND parentHwnd = nullptr;
    bool darkTheme = false;
};

LRESULT CALLBACK previewHostWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* state = reinterpret_cast<PreviewHostWorkerState*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    switch (msg) {
        case WM_ERASEBKGND:
            return 1;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            HDC hdc = BeginPaint(hwnd, &ps);
            const COLORREF bg = (state && state->darkTheme) ? RGB(24, 26, 32) : RGB(250, 250, 252);
            HBRUSH br = CreateSolidBrush(bg);
            if (br) {
                FillRect(hdc, &ps.rcPaint, br);
                DeleteObject(br);
            }
            EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_SIZE: {
            if (state && state->handler) {
                RECT rc{};
                GetClientRect(hwnd, &rc);
                (void)sehSetRect(state->handler, &rc);
            }
            return 0;
        }
        case WM_PREVIEW_HOST_CTRL_HIDE: {
            ShowWindow(hwnd, SW_HIDE);
            return 0;
        }
        case WM_PREVIEW_HOST_CTRL_SHOW: {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            return 0;
        }
        case WM_PREVIEW_HOST_CTRL_CLOSE:
        case WM_CLOSE: {
            DestroyWindow(hwnd);
            return 0;
        }
        case WM_DESTROY: {
            if (state && state->handler) {
                sehUnloadAndRelease(state->handler);
            }
            PostQuitMessage(0);
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace

bool isNativeOfficePreviewExtension(std::string_view lowerExtNoDot) noexcept {
    return lowerExtNoDot == "doc" || lowerExtNoDot == "docx" || lowerExtNoDot == "docm" ||
           lowerExtNoDot == "xls" || lowerExtNoDot == "xlsx" || lowerExtNoDot == "xlsm" ||
           lowerExtNoDot == "ppt" || lowerExtNoDot == "pptx" || lowerExtNoDot == "pptm" ||
           lowerExtNoDot == "ppsx" || lowerExtNoDot == "rtf" ||
           lowerExtNoDot == "wps" || lowerExtNoDot == "et" || lowerExtNoDot == "dps";
}

bool isNativeCadPreviewExtension(std::string_view lowerExtNoDot) noexcept {
    return lowerExtNoDot == "dwg" || lowerExtNoDot == "dwt" || lowerExtNoDot == "dws" ||
           lowerExtNoDot == "dxf" || lowerExtNoDot == "dwf" || lowerExtNoDot == "dwfx" ||
           lowerExtNoDot == "sldprt" || lowerExtNoDot == "sldasm" || lowerExtNoDot == "slddrw" ||
           lowerExtNoDot == "skp";
}

bool isNativeShellPreviewExtension(std::string_view lowerExtNoDot) noexcept {
    return isNativeOfficePreviewExtension(lowerExtNoDot) ||
           isNativeCadPreviewExtension(lowerExtNoDot);
}

std::wstring queryShellPreviewHandlerClsid(const std::wstring& extWithDot) {
    if (extWithDot.size() < 2 || extWithDot[0] != L'.') {
        return {};
    }

    // 1. 首选 Windows Shell 官方关联查询接口（自动解析 ProgID / UserChoice / SystemFileAssociations）
    wchar_t clsidBuf[128]{};
    DWORD cch = static_cast<DWORD>(std::size(clsidBuf));
    const HRESULT hr = AssocQueryStringW(
        ASSOCF_INIT_DEFAULTTOSTAR | ASSOCF_NOTRUNCATE,
        ASSOCSTR_SHELLEXTENSION,
        extWithDot.c_str(),
        kPreviewHandlerIidStr,
        clsidBuf,
        &cch);
    if (SUCCEEDED(hr) && clsidBuf[0] != L'\0') {
        std::wstring cand(clsidBuf);
        if (isValidGuidString(cand)) {
            return cand;
        }
    }

    // 2. 兜底扫描 HKCR\<ext>\ShellEx\{8895b1c6-...} 与 HKCR\SystemFileAssociations\<ext>\ShellEx\...
    const std::wstring directKey = extWithDot + L"\\ShellEx\\" + kPreviewHandlerIidStr;
    std::wstring cand = queryRegistryDefaultString(HKEY_CLASSES_ROOT, directKey);
    if (isValidGuidString(cand)) {
        return cand;
    }

    const std::wstring sysAssocKey = L"SystemFileAssociations\\" + extWithDot + L"\\ShellEx\\" + kPreviewHandlerIidStr;
    cand = queryRegistryDefaultString(HKEY_CLASSES_ROOT, sysAssocKey);
    if (isValidGuidString(cand)) {
        return cand;
    }

    return {};
}

int runQuickLookPreviewHostWorker(const std::filesystem::path& jobJsonPath) {
    std::ifstream ifs(jobJsonPath, std::ios::binary);
    if (!ifs) {
        return 2;
    }
    const auto job = nlohmann::json::parse(ifs, nullptr, false);
    if (!job.is_object()) {
        return 3;
    }

    const DWORD parentPid = job.value("parentPid", static_cast<DWORD>(0));
    const auto parentHwndVal = job.value("parentHwnd", static_cast<uint64_t>(0));
    const auto ownerHwndVal = job.value("ownerHwnd", static_cast<uint64_t>(0));
    const uint32_t sessionId = job.value("sessionId", static_cast<uint32_t>(0));
    const std::wstring clsidStr = tools3000::core::WinUtils::utf8ToWstring(job.value("clsid", ""));
    const std::wstring filePath = tools3000::core::WinUtils::utf8ToWstring(job.value("filePath", ""));
    const bool darkTheme = job.value("darkTheme", false);
    const int left = job.value("left", 100);
    const int top = job.value("top", 100);
    const int right = job.value("right", 800);
    const int bottom = job.value("bottom", 600);

    HWND parentHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(parentHwndVal));
    HWND ownerHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(ownerHwndVal));
    auto notifyParentStatus = [&](bool ok) {
        if (parentHwnd && IsWindow(parentHwnd)) {
            PostMessageW(parentHwnd, WM_QUICKLOOK_PREVIEW_HOST_STATUS,
                         static_cast<WPARAM>(sessionId), static_cast<LPARAM>(ok ? 1 : 0));
        }
    };

    if (!parentHwnd || !IsWindow(parentHwnd) || clsidStr.empty() || filePath.empty()) {
        notifyParentStatus(false);
        return 4;
    }

    const auto probe = tools3000::common::safe_path::probePathSafe(filePath);
    if (!probe.isAccessibleFile()) {
        notifyParentStatus(false);
        return 4;
    }
    const std::wstring effectiveFilePath = probe.resolvedPath;

    CLSID clsid{};
    if (FAILED(CLSIDFromString(clsidStr.c_str(), &clsid)) || IsEqualCLSID(clsid, CLSID_NULL)) {
        notifyParentStatus(false);
        return 5;
    }

    // 绑定父进程句柄：一旦主进程退出，Worker 立即退出，零孤儿残留
    HANDLE hParentProc = parentPid ? OpenProcess(SYNCHRONIZE, FALSE, parentPid) : nullptr;

    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = previewHostWndProc;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.lpszClassName = kPreviewHostWndClass;
    RegisterClassExW(&wc);

    const int width = (std::max)(120, right - left);
    const int height = (std::max)(80, bottom - top);

    PreviewHostWorkerState state{};
    state.parentHwnd = parentHwnd;
    state.darkTheme = darkTheme;

    HWND hostHwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        kPreviewHostWndClass,
        L"",
        WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        left, top, width, height,
        nullptr,
        nullptr,
        wc.hInstance,
        nullptr);
    if (!hostHwnd) {
        if (hParentProc) CloseHandle(hParentProc);
        notifyParentStatus(false);
        return 6;
    }
    SetWindowLongPtrW(hostHwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&state));

    // 向主窗口上报托管 HWND，便于实时坐标同步与清理
    PostMessageW(parentHwnd, WM_QUICKLOOK_PREVIEW_HOST_HWND,
                 static_cast<WPARAM>(sessionId), reinterpret_cast<LPARAM>(hostHwnd));

    IPreviewHandler* handler = nullptr;
    HRESULT hr = CoCreateInstance(
        clsid, nullptr, CLSCTX_LOCAL_SERVER | CLSCTX_INPROC_SERVER,
        IID_IPreviewHandler, reinterpret_cast<void**>(&handler));
    if (FAILED(hr) || !handler) {
        DestroyWindow(hostHwnd);
        if (hParentProc) CloseHandle(hParentProc);
        notifyParentStatus(false);
        return 7;
    }

    bool initialized = false;
    IStream* memStream = nullptr;

    // 优先级 1：内存 IStream（100% 零磁盘锁，预览时允许随时重命名/移动/删除源文件）
    {
        IInitializeWithStream* initStream = nullptr;
        if (SUCCEEDED(handler->QueryInterface(IID_IInitializeWithStream, reinterpret_cast<void**>(&initStream))) && initStream) {
            if (createInMemoryIStreamFromFileZeroLock(effectiveFilePath, &memStream) && memStream) {
                if (SUCCEEDED(initStream->Initialize(memStream, STGM_READ))) {
                    initialized = true;
                }
            }
            initStream->Release();
        }
    }

    // 优先级 2：IInitializeWithFile（兼容不支持流式加载的第三方预览器）
    if (!initialized) {
        IInitializeWithFile* initFile = nullptr;
        if (SUCCEEDED(handler->QueryInterface(IID_IInitializeWithFile, reinterpret_cast<void**>(&initFile))) && initFile) {
            if (SUCCEEDED(initFile->Initialize(effectiveFilePath.c_str(), STGM_READ))) {
                initialized = true;
            }
            initFile->Release();
        }
    }

    // 优先级 3：IInitializeWithItem（Shell Item 兼容通道）
    if (!initialized) {
        IInitializeWithItem* initItem = nullptr;
        if (SUCCEEDED(handler->QueryInterface(IID_IInitializeWithItem, reinterpret_cast<void**>(&initItem))) && initItem) {
            IShellItem* item = nullptr;
            if (SUCCEEDED(SHCreateItemFromParsingName(effectiveFilePath.c_str(), nullptr, IID_IShellItem, reinterpret_cast<void**>(&item))) && item) {
                if (SUCCEEDED(initItem->Initialize(item, STGM_READ))) {
                    initialized = true;
                }
                item->Release();
            }
            initItem->Release();
        }
    }

    if (!initialized) {
        if (memStream) memStream->Release();
        sehUnloadAndRelease(handler);
        DestroyWindow(hostHwnd);
        if (hParentProc) CloseHandle(hParentProc);
        notifyParentStatus(false);
        return 8;
    }

    // 尝试注入主题配色（并非所有 Handler 实现该接口，失败静默忽略）
    {
        IPreviewHandlerVisuals* visuals = nullptr;
        if (SUCCEEDED(handler->QueryInterface(IID_IPreviewHandlerVisuals, reinterpret_cast<void**>(&visuals))) && visuals) {
            visuals->SetBackgroundColor(darkTheme ? RGB(24, 26, 32) : RGB(250, 250, 252));
            visuals->SetTextColor(darkTheme ? RGB(236, 238, 244) : RGB(24, 24, 27));
            visuals->Release();
        }
    }

    RECT clientRc{0, 0, width, height};
    state.handler = handler;
    if (FAILED(sehSetWindow(handler, hostHwnd, &clientRc)) || FAILED(sehDoPreview(handler))) {
        if (memStream) memStream->Release();
        sehUnloadAndRelease(state.handler);
        DestroyWindow(hostHwnd);
        if (hParentProc) CloseHandle(hParentProc);
        notifyParentStatus(false);
        return 9;
    }

    ShowWindow(hostHwnd, SW_SHOWNOACTIVATE);
    SetWindowPos(hostHwnd, HWND_TOPMOST, left, top, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    (void)sehSetRect(state.handler, &clientRc);
    notifyParentStatus(true);

    // STA 消息泵 + 父进程保活监控（无额外监控线程，父进程退出或主窗口消失即立刻安全退出）
    bool running = true;
    while (running) {
        const DWORD handleCount = hParentProc ? 1u : 0u;
        const DWORD waitRes = MsgWaitForMultipleObjects(
            handleCount,
            hParentProc ? &hParentProc : nullptr,
            FALSE,
            250,
            QS_ALLINPUT);
        if (hParentProc && waitRes == WAIT_OBJECT_0) {
            break;
        }
        if (!IsWindow(parentHwnd)) {
            break;
        }
        if (ownerHwnd && !IsWindow(ownerHwnd)) {
            break;
        }
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            if (msg.message == WM_QUIT) {
                running = false;
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    if (IsWindow(hostHwnd)) {
        DestroyWindow(hostHwnd);
    }
    if (state.handler) {
        sehUnloadAndRelease(state.handler);
    }
    if (memStream) {
        memStream->Release();
    }
    if (hParentProc) {
        CloseHandle(hParentProc);
    }
    return 0;
}

QuickLookPreviewHostClient::~QuickLookPreviewHostClient() {
    stop();
}

void QuickLookPreviewHostClient::cleanupJobFile() {
    if (!m_jobFilePath.empty()) {
        std::error_code ec;
        std::filesystem::remove(m_jobFilePath, ec);
        m_jobFilePath.clear();
    }
}

uint32_t QuickLookPreviewHostClient::startPreview(
    HWND notifyRelayHwnd,
    const std::wstring& filePath,
    const std::wstring& clsidStr,
    const RECT& screenRect,
    bool darkTheme,
    HWND ownerQuickLookHwnd) {
    stop();

    if (!notifyRelayHwnd || !IsWindow(notifyRelayHwnd) || filePath.empty() || clsidStr.empty()) {
        return 0;
    }

    const auto probe = tools3000::common::safe_path::probePathSafe(filePath);
    if (!probe.isAccessibleFile()) {
        LOG_WARN("QuickLookPreviewHost: skipped unsafe or unavailable preview target, status={}",
                 static_cast<int>(probe.status));
        return 0;
    }
    const std::wstring& effectivePath = probe.resolvedPath;

    const std::filesystem::path exePath = tools3000::core::WinUtils::getExePath();
    if (exePath.empty()) {
        return 0;
    }

    std::error_code ec;
    const std::filesystem::path tempDir = std::filesystem::temp_directory_path(ec) / L"Tools3000_PreviewHost";
    std::filesystem::create_directories(tempDir, ec);

    const uint32_t sid = m_nextSessionId++;
    if (m_nextSessionId == 0) m_nextSessionId = 1;
    const std::wstring fname = L"job_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(sid) + L".json";
    const std::filesystem::path jobPath = tempDir / fname;

    const nlohmann::json job = {
        {"parentPid", static_cast<uint32_t>(GetCurrentProcessId())},
        {"parentHwnd", static_cast<uint64_t>(reinterpret_cast<uintptr_t>(notifyRelayHwnd))},
        {"ownerHwnd", static_cast<uint64_t>(reinterpret_cast<uintptr_t>(ownerQuickLookHwnd))},
        {"sessionId", sid},
        {"clsid", tools3000::core::WinUtils::wstringToUtf8(clsidStr)},
        {"filePath", tools3000::core::WinUtils::wstringToUtf8(effectivePath)},
        {"darkTheme", darkTheme},
        {"left", static_cast<int>(screenRect.left)},
        {"top", static_cast<int>(screenRect.top)},
        {"right", static_cast<int>(screenRect.right)},
        {"bottom", static_cast<int>(screenRect.bottom)}
    };

    if (!tools3000::core::WinUtils::atomicWriteFileWithFlush(jobPath.wstring(), job.dump())) {
        return 0;
    }

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};

    std::wstring cmdLine = L"\"" + exePath.wstring() + L"\" --worker=preview-host --job=\"" + jobPath.wstring() + L"\"";
    if (!CreateProcessW(
            exePath.wstring().c_str(),
            cmdLine.data(),
            nullptr,
            nullptr,
            FALSE,
            CREATE_NO_WINDOW | NORMAL_PRIORITY_CLASS,
            nullptr,
            exePath.parent_path().wstring().c_str(),
            &si,
            &pi)) {
        std::filesystem::remove(jobPath, ec);
        LOG_WARN("QuickLookPreviewHost: 启动隔离预览子进程失败, err={}", GetLastError());
        return 0;
    }

    tools3000::core::WinUtils::assignProcessToCurrentJob(pi.hProcess);
    CloseHandle(pi.hThread);

    m_process = pi.hProcess;
    m_workerPid = pi.dwProcessId;
    m_workerHwnd = nullptr;
    m_sessionId = sid;
    m_launchTickMs = GetTickCount64();
    m_ready = false;
    m_visible = true;
    m_lastScreenRect = screenRect;
    m_jobFilePath = jobPath;
    return sid;
}

void QuickLookPreviewHostClient::syncScreenRect(const RECT& screenRect, bool visible) {
    m_lastScreenRect = screenRect;
    m_visible = visible;
    if (!m_process || !m_workerHwnd || !IsWindow(m_workerHwnd)) return;

    const int w = (std::max)(1, static_cast<int>(screenRect.right - screenRect.left));
    const int h = (std::max)(1, static_cast<int>(screenRect.bottom - screenRect.top));
    if (visible && m_ready) {
        SetWindowPos(m_workerHwnd, HWND_TOPMOST,
                     screenRect.left, screenRect.top, w, h,
                     SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS);
    } else {
        PostMessageW(m_workerHwnd, WM_PREVIEW_HOST_CTRL_HIDE, 0, 0);
    }
}

void QuickLookPreviewHostClient::setVisible(bool visible) {
    m_visible = visible;
    if (!m_process || !m_workerHwnd || !IsWindow(m_workerHwnd)) return;
    if (visible && m_ready) {
        syncScreenRect(m_lastScreenRect, true);
    } else {
        PostMessageW(m_workerHwnd, WM_PREVIEW_HOST_CTRL_HIDE, 0, 0);
    }
}

bool QuickLookPreviewHostClient::handleWorkerStatusMessage(uint32_t sessionId, bool ready, bool& outReady) {
    outReady = false;
    if (!m_process || sessionId != m_sessionId) {
        return false;
    }
    if (ready) {
        m_ready = true;
        outReady = true;
        if (m_visible && m_workerHwnd && IsWindow(m_workerHwnd)) {
            syncScreenRect(m_lastScreenRect, true);
        } else if (m_workerHwnd && IsWindow(m_workerHwnd)) {
            PostMessageW(m_workerHwnd, WM_PREVIEW_HOST_CTRL_HIDE, 0, 0);
        }
        return true;
    }
    stop();
    outReady = false;
    return true;
}

void QuickLookPreviewHostClient::handleWorkerHwndMessage(uint32_t sessionId, HWND workerHwnd) {
    if (!m_process || sessionId != m_sessionId) return;
    m_workerHwnd = workerHwnd;
    if (m_ready) {
        syncScreenRect(m_lastScreenRect, m_visible);
    }
}

bool QuickLookPreviewHostClient::pollHealthAndTimeout(uint64_t nowTickMs) {
    if (!m_process) return false;

    const DWORD waitRes = WaitForSingleObject(m_process, 0);
    if (waitRes == WAIT_OBJECT_0) {
        LOG_WARN("QuickLookPreviewHost: 隔离预览子进程已异常退场，自动回退内置视图");
        stop();
        return true;
    }

    if (!m_ready && nowTickMs >= m_launchTickMs && (nowTickMs - m_launchTickMs) > kPreviewHostLaunchTimeoutMs) {
        LOG_WARN("QuickLookPreviewHost: 原生预览初始化超时 ({}ms)，强杀子进程并回退内置视图",
                 static_cast<unsigned long long>(nowTickMs - m_launchTickMs));
        stop();
        return true;
    }

    return false;
}

bool QuickLookPreviewHostClient::isOwnedByActiveWorker(HWND hwnd) const noexcept {
    if (!m_process || m_workerPid == 0 || !hwnd) return false;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    return pid == m_workerPid;
}

void QuickLookPreviewHostClient::stop() {
    if (m_workerHwnd && IsWindow(m_workerHwnd)) {
        PostMessageW(m_workerHwnd, WM_PREVIEW_HOST_CTRL_CLOSE, 0, 0);
    }
    if (m_process) {
        if (WaitForSingleObject(m_process, 180) != WAIT_OBJECT_0) {
            TerminateProcess(m_process, 1);
            WaitForSingleObject(m_process, 120);
        }
        CloseHandle(m_process);
        m_process = nullptr;
    }
    m_workerPid = 0;
    m_workerHwnd = nullptr;
    m_ready = false;
    m_visible = false;
    m_sessionId = 0;
    cleanupJobFile();
}

} // namespace tools3000::ui
