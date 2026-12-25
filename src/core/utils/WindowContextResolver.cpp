// ─────────────────────────────────────────────────────────────────────────────
// WindowContextResolver.cpp — 窗口上下文工作路径提取与命令行安全启动实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/WindowContextResolver.h"
#include "core/logger/Logger.h"
#include "core/utils/ArkeIntegrationClient.h"
#include "core/utils/DirectoryOpusHelper.h"
#include "core/utils/FileManagerAdapterRegistry.h"
#include "core/utils/XyplorerIntegrationClient.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <dwmapi.h>
#include <exdisp.h>
#include <psapi.h>
#include <shldisp.h>
#include <shlobj.h>
#include <shlwapi.h>
#include <shellapi.h>
#include <uiautomation.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <cwctype>
#include <filesystem>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace tools3000::core {

namespace {

struct ScopedStaCom {
    HRESULT hr = E_FAIL;
    ScopedStaCom() noexcept
        : hr(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)) {}
    ~ScopedStaCom() noexcept {
        if (SUCCEEDED(hr)) {
            CoUninitialize();
        }
    }
    ScopedStaCom(const ScopedStaCom&) = delete;
    ScopedStaCom& operator=(const ScopedStaCom&) = delete;
};

std::wstring readWindowTextSafe(HWND hwnd, size_t maxChars = 1024) {
    if (!hwnd || !IsWindow(hwnd) || maxChars < 2) return {};
    std::wstring buf(maxChars, L'\0');
    DWORD_PTR copied = 0;
    if (!SendMessageTimeoutW(hwnd, WM_GETTEXT, static_cast<WPARAM>(maxChars),
                             reinterpret_cast<LPARAM>(buf.data()),
                             SMTO_ABORTIFHUNG | SMTO_BLOCK, 80, &copied) ||
        copied == 0) {
        return {};
    }
    buf.resize((std::min)(static_cast<size_t>(copied), maxChars - 1));
    return buf;
}

std::wstring getWindowClassNameW(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return {};
    wchar_t cls[128]{};
    const int len = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    return len > 0 ? std::wstring(cls, static_cast<size_t>(len)) : std::wstring{};
}

bool isDirectoryExistingFast(const std::wstring& path) noexcept {
    if (path.empty()) return false;
    if (path.size() >= 4 && path[0] == L'\\' && path[1] == L'\\') {
        return true;  // UNC 共享目录不作同步网络阻塞探测
    }
    const DWORD attrs = GetFileAttributesW(path.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
}

bool isWindowCloakedSafe(HWND hwnd) noexcept {
    if (!hwnd) return false;
    BOOL cloaked = FALSE;
    if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked)))) {
        return cloaked != FALSE;
    }
    return false;
}

std::wstring decodeShellLocationUrl(const std::wstring& rawUrl) {
    if (rawUrl.empty()) return {};
    if (rawUrl.size() >= 7 && _wcsnicmp(rawUrl.c_str(), L"file://", 7) == 0) {
        DWORD cap = static_cast<DWORD>((std::max<size_t>)(MAX_PATH + 1, rawUrl.size() + 32));
        std::wstring buf(cap, L'\0');
        DWORD len = cap;
        HRESULT hr = PathCreateFromUrlW(rawUrl.c_str(), buf.data(), &len, 0);
        if (hr == E_POINTER && len > cap && len < 65536) {
            buf.assign(static_cast<size_t>(len) + 4, L'\0');
            DWORD retry = len + 4;
            hr = PathCreateFromUrlW(rawUrl.c_str(), buf.data(), &retry, 0);
        }
        if (SUCCEEDED(hr)) {
            buf.resize(wcslen(buf.c_str()));
            if (!buf.empty() && _wcsnicmp(buf.c_str(), L"file://", 7) != 0) {
                return buf;
            }
        }
    }
    return {};
}

HWND findActiveShellTabForExplorer(HWND explorerRoot) noexcept {
    if (!explorerRoot || !IsWindow(explorerRoot)) return nullptr;

    // 1. 优先沿焦点控件向上回溯 ShellTabWindowClass（Win11 多标签最精准）
    const DWORD tid = GetWindowThreadProcessId(explorerRoot, nullptr);
    GUITHREADINFO gti{};
    gti.cbSize = sizeof(gti);
    if (tid != 0 && GetGUIThreadInfo(tid, &gti) && gti.hwndFocus) {
        for (HWND cur = gti.hwndFocus; cur && cur != explorerRoot; cur = GetParent(cur)) {
            if (getWindowClassNameW(cur) == L"ShellTabWindowClass") {
                return cur;
            }
        }
    }

    // 2. 次选遍历可见且未 Cloak 的顶层 ShellTabWindowClass
    HWND firstVisible = nullptr;
    for (HWND tab = FindWindowExW(explorerRoot, nullptr, L"ShellTabWindowClass", nullptr);
         tab != nullptr;
         tab = FindWindowExW(explorerRoot, tab, L"ShellTabWindowClass", nullptr)) {
        if (!IsWindowVisible(tab)) continue;
        if (!firstVisible) firstVisible = tab;
        if (!isWindowCloakedSafe(tab)) {
            return tab;
        }
    }
    return firstVisible;
}

std::wstring queryExplorerActiveFolderW(HWND explorerRoot) {
    if (!explorerRoot || !IsWindow(explorerRoot)) return {};
    ScopedStaCom com;
    ComPtr<IShellWindows> shellWindows;
    if (FAILED(CoCreateInstance(CLSID_ShellWindows, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&shellWindows))) ||
        !shellWindows) {
        return {};
    }

    const HWND activeTab = findActiveShellTabForExplorer(explorerRoot);
    long count = 0;
    shellWindows->get_Count(&count);
    std::wstring fallbackFolder;

    for (long i = 0; i < count; ++i) {
        VARIANT vi;
        VariantInit(&vi);
        vi.vt = VT_I4;
        vi.lVal = i;
        ComPtr<IDispatch> disp;
        const HRESULT hr = shellWindows->Item(vi, &disp);
        VariantClear(&vi);
        if (FAILED(hr) || !disp) continue;

        ComPtr<IWebBrowserApp> app;
        if (FAILED(disp.As(&app)) || !app) continue;

        HWND hwnd = nullptr;
        app->get_HWND(reinterpret_cast<SHANDLE_PTR*>(&hwnd));
        if (hwnd != explorerRoot) continue;

        BSTR urlBstr = nullptr;
        if (FAILED(app->get_LocationURL(&urlBstr)) || !urlBstr) continue;
        std::wstring url(urlBstr);
        SysFreeString(urlBstr);

        std::wstring folder = decodeShellLocationUrl(url);
        if (folder.empty()) continue;

        bool exactTab = (activeTab == nullptr);
        if (!exactTab) {
            ComPtr<IServiceProvider> sp;
            ComPtr<IShellBrowser> sb;
            HWND browserHwnd = nullptr;
            if (SUCCEEDED(app.As(&sp)) && sp &&
                SUCCEEDED(sp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&sb))) && sb &&
                SUCCEEDED(sb->GetWindow(&browserHwnd)) && browserHwnd == activeTab) {
                exactTab = true;
            }
        }
        if (exactTab) {
            return folder;
        }
        if (fallbackFolder.empty()) {
            fallbackFolder = std::move(folder);
        }
    }
    return fallbackFolder;
}

/// 精准提取 Total Commander 当前激活面板路径（结合焦点列表区与 TPathPanel 水平半区匹配）
std::wstring queryTotalCommanderActiveFolderW(HWND tcHwnd) {
    if (!tcHwnd || !IsWindow(tcHwnd)) return {};

    RECT focusRect{};
    bool hasFocusRect = false;
    const DWORD tid = GetWindowThreadProcessId(tcHwnd, nullptr);
    GUITHREADINFO gti{};
    gti.cbSize = sizeof(gti);
    if (tid != 0 && GetGUIThreadInfo(tid, &gti) && gti.hwndFocus &&
        GetWindowRect(gti.hwndFocus, &focusRect)) {
        hasFocusRect = (focusRect.right > focusRect.left);
    }

    struct PanelCandidate {
        std::wstring path;
        RECT rect{};
        bool preferredClass = false;
    };
    std::vector<PanelCandidate> candidates;

    EnumChildWindows(tcHwnd, [](HWND child, LPARAM lp) -> BOOL {
        if (!IsWindowVisible(child)) return TRUE;
        auto* list = reinterpret_cast<std::vector<PanelCandidate>*>(lp);
        const std::wstring cls = getWindowClassNameW(child);
        const bool isPreferred = (cls == L"TPathPanel");
        const bool isCandidate = isPreferred || cls == L"Window" || cls == L"TMyPanel";
        if (!isCandidate) return TRUE;

        const std::wstring raw = readWindowTextSafe(child, 1024);
        const std::wstring dir = extractExistingDirectoryFromText(raw);
        if (!dir.empty()) {
            RECT rc{};
            GetWindowRect(child, &rc);
            list->push_back({dir, rc, isPreferred});
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&candidates));

    if (candidates.empty()) {
        return extractExistingDirectoryFromText(readWindowTextSafe(tcHwnd, 1024));
    }

    auto scoreCandidate = [&](const PanelCandidate& c) -> int64_t {
        int64_t score = c.preferredClass ? 100000 : 0;
        if (hasFocusRect) {
            const LONG focusCx = (focusRect.left + focusRect.right) / 2;
            const LONG candCx = (c.rect.left + c.rect.right) / 2;
            // 同水平面板（水平中心距离近、位于焦点列表上方）得分最高
            const LONG dx = std::abs(focusCx - candCx);
            score -= static_cast<int64_t>(dx) * 4;
            if (c.rect.left <= focusCx && focusCx <= c.rect.right) {
                score += 20000;
            }
            if (c.rect.bottom <= focusRect.top + 80) {
                score += 5000;
            }
        }
        return score;
    };

    const auto best = std::max_element(
        candidates.begin(), candidates.end(),
        [&](const PanelCandidate& a, const PanelCandidate& b) {
            return scoreCandidate(a) < scoreCandidate(b);
        });
    return best != candidates.end() ? best->path : std::wstring{};
}

std::wstring queryChildControlsFolderW(HWND topHwnd, std::initializer_list<const wchar_t*> classes) {
    struct Ctx {
        const wchar_t* const* clsBegin;
        const wchar_t* const* clsEnd;
        std::wstring result;
    };
    Ctx ctx{classes.begin(), classes.end(), {}};
    EnumChildWindows(topHwnd, [](HWND child, LPARAM lp) -> BOOL {
        auto* c = reinterpret_cast<Ctx*>(lp);
        if (!c->result.empty()) return FALSE;
        if (!IsWindowVisible(child)) return TRUE;
        const std::wstring cls = getWindowClassNameW(child);
        for (auto it = c->clsBegin; it != c->clsEnd; ++it) {
            if (cls == *it) {
                const std::wstring dir = extractExistingDirectoryFromText(readWindowTextSafe(child, 1024));
                if (!dir.empty()) {
                    c->result = dir;
                    return FALSE;
                }
            }
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&ctx));
    return ctx.result;
}

std::wstring getKnownFolderPathW(REFKNOWNFOLDERID id) {
    PWSTR raw = nullptr;
    if (SUCCEEDED(SHGetKnownFolderPath(id, 0, nullptr, &raw)) && raw) {
        std::wstring out(raw);
        CoTaskMemFree(raw);
        return out;
    }
    return {};
}

std::wstring getProcessDirectoryIfUserAppW(HWND hwnd) {
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == 0) return {};
    HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!proc) return {};
    wchar_t pathBuf[MAX_PATH * 2]{};
    DWORD size = static_cast<DWORD>(std::size(pathBuf));
    std::wstring exePath;
    if (QueryFullProcessImageNameW(proc, 0, pathBuf, &size) && size > 0) {
        exePath.assign(pathBuf, size);
    }
    CloseHandle(proc);
    if (exePath.empty()) return {};

    std::filesystem::path p(exePath);
    const std::wstring parent = p.parent_path().wstring();
    if (parent.empty() || !isDirectoryExistingFast(parent)) return {};

    // 避免把 Windows\System32 或 Windows\SysWOW64 作为默认工作目录返回给用户终端
    std::wstring lower = parent;
    std::transform(lower.begin(), lower.end(), lower.begin(),
                   [](wchar_t ch) { return static_cast<wchar_t>(std::towlower(ch)); });
    if (lower.find(L"\\windows\\system32") != std::wstring::npos ||
        lower.find(L"\\windows\\syswow64") != std::wstring::npos) {
        return {};
    }
    return parent;
}

bool launchViaDesktopExplorerCom(
    const std::wstring& exePath,
    const std::wstring& args,
    const std::wstring& workingDir,
    const std::wstring& verb,
    int nShow) {
    ScopedStaCom com;
    ComPtr<IShellWindows> shellWindows;
    if (FAILED(CoCreateInstance(CLSID_ShellWindows, nullptr, CLSCTX_LOCAL_SERVER, IID_PPV_ARGS(&shellWindows))) ||
        !shellWindows) {
        return false;
    }

    VARIANT vEmpty;
    VariantInit(&vEmpty);
    long desktopHwnd = 0;
    ComPtr<IDispatch> desktopDisp;
    if (FAILED(shellWindows->FindWindowSW(&vEmpty, &vEmpty, SWC_DESKTOP, &desktopHwnd, SWFO_NEEDDISPATCH, &desktopDisp)) ||
        !desktopDisp) {
        return false;
    }

    ComPtr<IServiceProvider> sp;
    ComPtr<IShellBrowser> sb;
    ComPtr<IShellView> sv;
    ComPtr<IDispatch> bgDisp;
    ComPtr<IShellFolderViewDual> folderView;
    ComPtr<IDispatch> appDisp;
    ComPtr<IShellDispatch2> shellDisp;
    if (FAILED(desktopDisp.As(&sp)) || !sp ||
        FAILED(sp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&sb))) || !sb ||
        FAILED(sb->QueryActiveShellView(&sv)) || !sv ||
        FAILED(sv->GetItemObject(SVGIO_BACKGROUND, IID_PPV_ARGS(&bgDisp))) || !bgDisp ||
        FAILED(bgDisp.As(&folderView)) || !folderView ||
        FAILED(folderView->get_Application(&appDisp)) || !appDisp ||
        FAILED(appDisp.As(&shellDisp)) || !shellDisp) {
        return false;
    }

    BSTR bstrFile = SysAllocString(exePath.c_str());
    VARIANT vArgs, vDir, vVerb, vShow;
    VariantInit(&vArgs);
    VariantInit(&vDir);
    VariantInit(&vVerb);
    VariantInit(&vShow);
    vArgs.vt = VT_BSTR;
    vArgs.bstrVal = SysAllocString(args.c_str());
    vDir.vt = VT_BSTR;
    vDir.bstrVal = SysAllocString(workingDir.c_str());
    vVerb.vt = VT_BSTR;
    vVerb.bstrVal = SysAllocString(verb.c_str());
    vShow.vt = VT_I4;
    vShow.lVal = nShow;

    const HRESULT hr = shellDisp->ShellExecute(bstrFile, vArgs, vDir, vVerb, vShow);
    SysFreeString(bstrFile);
    VariantClear(&vArgs);
    VariantClear(&vDir);
    VariantClear(&vVerb);
    VariantClear(&vShow);
    return SUCCEEDED(hr);
}

bool launchHiddenViaUnelevatedToken(
    const std::wstring& exePath,
    const std::wstring& args,
    const std::wstring& workingDir) {
    HWND shellWnd = GetShellWindow();
    if (!shellWnd) return false;
    DWORD shellPid = 0;
    GetWindowThreadProcessId(shellWnd, &shellPid);
    if (shellPid == 0) return false;

    HANDLE shellProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, shellPid);
    if (!shellProc) return false;

    HANDLE shellToken = nullptr;
    HANDLE dupToken = nullptr;
    bool ok = false;
    if (OpenProcessToken(shellProc, TOKEN_DUPLICATE, &shellToken) && shellToken) {
        if (DuplicateTokenEx(
                shellToken,
                TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_QUERY |
                    TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID,
                nullptr,
                SecurityImpersonation,
                TokenPrimary,
                &dupToken) &&
            dupToken) {
            std::wstring cmdLine = L"\"" + exePath + L"\"";
            if (!args.empty()) {
                cmdLine += L" ";
                cmdLine += args;
            }
            std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
            cmdBuf.push_back(L'\0');

            STARTUPINFOW si{};
            si.cb = sizeof(si);
            si.dwFlags = STARTF_USESHOWWINDOW;
            si.wShowWindow = SW_HIDE;
            PROCESS_INFORMATION pi{};
            const wchar_t* cwd = workingDir.empty() ? nullptr : workingDir.c_str();
            if (CreateProcessWithTokenW(
                    dupToken,
                    LOGON_WITH_PROFILE,
                    nullptr,
                    cmdBuf.data(),
                    CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                    nullptr,
                    cwd,
                    &si,
                    &pi) != FALSE) {
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
                ok = true;
            }
            CloseHandle(dupToken);
        }
        CloseHandle(shellToken);
    }
    CloseHandle(shellProc);
    return ok;
}

bool launchHiddenDirectCreateProcess(
    const std::wstring& exePath,
    const std::wstring& args,
    const std::wstring& workingDir) {
    std::wstring cmdLine = L"\"" + exePath + L"\"";
    if (!args.empty()) {
        cmdLine += L" ";
        cmdLine += args;
    }
    std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
    cmdBuf.push_back(L'\0');

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};
    const wchar_t* cwd = workingDir.empty() ? nullptr : workingDir.c_str();
    if (CreateProcessW(
            nullptr,
            cmdBuf.data(),
            nullptr,
            nullptr,
            FALSE,
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            nullptr,
            cwd,
            &si,
            &pi) == FALSE) {
        return false;
    }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return true;
}

}  // namespace

std::wstring extractDirectoryCandidateFromText(std::wstring_view rawText) {
    if (rawText.empty()) return {};

    std::wstring s;
    s.reserve(rawText.size());
    for (wchar_t ch : rawText) {
        if (ch == 0x200E || ch == 0x200F ||
            (ch >= 0x202A && ch <= 0x202E) ||
            (ch >= 0x2066 && ch <= 0x2069)) {
            continue;
        }
        if (ch == L'\r' || ch == L'\n') break;
        s.push_back(ch);
    }

    auto trimSpaces = [](std::wstring& str) {
        while (!str.empty() && std::iswspace(str.front())) str.erase(str.begin());
        while (!str.empty() && std::iswspace(str.back())) str.pop_back();
    };
    trimSpaces(s);
    if (s.empty()) return {};

    // 清洗 Total Commander 路径栏尾缀（如 "D:\Work\*.*" / "D:\Work\*.pdf" / "D:\Work\>"）
    while (!s.empty() && (s.back() == L'>' || std::iswspace(s.back()))) {
        s.pop_back();
    }
    const size_t wildPos = s.find(L'*');
    if (wildPos != std::wstring::npos) {
        const size_t slashBeforeWild = s.find_last_of(L"\\/", wildPos);
        if (slashBeforeWild != std::wstring::npos) {
            s.erase(slashBeforeWild + (slashBeforeWild == 2 && s[1] == L':' ? 1 : 0));
        }
    }
    trimSpaces(s);

    // 剥离成对引号
    if (s.size() >= 2 && s.front() == L'"' && s.back() == L'"') {
        s = s.substr(1, s.size() - 2);
        trimSpaces(s);
    }

    // 定位盘符 (X:\ 或 X:/) 或 UNC (\\server\share) 起点
    size_t startPos = std::wstring::npos;
    for (size_t i = 0; i + 2 < s.size(); ++i) {
        if (std::iswalpha(s[i]) && s[i + 1] == L':' && (s[i + 2] == L'\\' || s[i + 2] == L'/')) {
            if (i == 0 || !std::iswalnum(s[i - 1])) {
                startPos = i;
                break;
            }
        }
    }
    if (startPos == std::wstring::npos) {
        const size_t uncPos = s.find(L"\\\\");
        if (uncPos != std::wstring::npos && uncPos + 3 < s.size() && s[uncPos + 2] != L'\\') {
            startPos = uncPos;
        }
    }
    if (startPos == std::wstring::npos) {
        if (s.size() == 2 && std::iswalpha(s[0]) && s[1] == L':') {
            return s + L"\\";
        }
        return {};
    }

    std::wstring candidate = s.substr(startPos);
    // 剥离常见窗体标题尾缀（如 "D:\Work - Visual Studio Code" / "D:\Work - Total Commander"）
    for (const wchar_t* sep : {L" - ", L" — ", L" | ", L" [", L" ("}) {
        const size_t pos = candidate.find(sep);
        if (pos != std::wstring::npos && pos >= 2) {
            candidate.erase(pos);
        }
    }
    trimSpaces(candidate);

    for (wchar_t& ch : candidate) {
        if (ch == L'/') ch = L'\\';
    }
    while (candidate.size() > 3 && candidate.back() == L'\\') {
        candidate.pop_back();
    }
    if (candidate.size() == 2 && std::iswalpha(candidate[0]) && candidate[1] == L':') {
        candidate.push_back(L'\\');
    }
    return candidate;
}

std::wstring extractExistingDirectoryFromText(std::wstring_view rawText) {
    const std::wstring candidate = extractDirectoryCandidateFromText(rawText);
    if (candidate.empty()) return {};
    if (isDirectoryExistingFast(candidate)) {
        return candidate;
    }
    // 若文本指向某文件，则安全回落至其父目录
    const DWORD attrs = GetFileAttributesW(candidate.c_str());
    if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
        const std::wstring parent = std::filesystem::path(candidate).parent_path().wstring();
        if (!parent.empty() && isDirectoryExistingFast(parent)) {
            return parent;
        }
    }
    return {};
}

std::string getUserHomeDirectoryUtf8() {
    wchar_t buf[MAX_PATH * 2]{};
    const DWORD len = GetEnvironmentVariableW(L"USERPROFILE", buf, static_cast<DWORD>(std::size(buf)));
    if (len > 0 && len < std::size(buf)) {
        return WinUtils::wstringToUtf8(std::wstring(buf, len));
    }
    const std::wstring profile = getKnownFolderPathW(FOLDERID_Profile);
    if (!profile.empty()) {
        return WinUtils::wstringToUtf8(profile);
    }
    return "C:\\";
}

std::wstring queryOneCommanderCurrentPathW(HWND oneCommanderRoot) {
    if (!oneCommanderRoot || !IsWindow(oneCommanderRoot)) return {};

    ScopedStaCom com;
    ComPtr<IUIAutomation> uia;
    if (FAILED(CoCreateInstance(CLSID_CUIAutomation, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&uia))) || !uia) {
        return {};
    }
    ComPtr<IUIAutomationElement> root;
    if (FAILED(uia->ElementFromHandle(oneCommanderRoot, &root)) || !root) {
        return {};
    }

    auto readElementDir = [](IUIAutomationElement* elem) -> std::wstring {
        if (!elem) return {};
        ComPtr<IUIAutomationValuePattern> valPat;
        if (SUCCEEDED(elem->GetCurrentPatternAs(UIA_ValuePatternId, IID_PPV_ARGS(&valPat))) && valPat) {
            BSTR bVal = nullptr;
            if (SUCCEEDED(valPat->get_CurrentValue(&bVal)) && bVal) {
                std::wstring raw(bVal);
                SysFreeString(bVal);
                const std::wstring dir = extractExistingDirectoryFromText(raw);
                if (!dir.empty()) return dir;
            }
        }
        BSTR bName = nullptr;
        if (SUCCEEDED(elem->get_CurrentName(&bName)) && bName) {
            std::wstring raw(bName);
            SysFreeString(bName);
            const std::wstring dir = extractExistingDirectoryFromText(raw);
            if (!dir.empty()) return dir;
        }
        return {};
    };

    VARIANT varAutoId;
    VariantInit(&varAutoId);
    varAutoId.vt = VT_BSTR;
    varAutoId.bstrVal = SysAllocString(L"CurrentPathGet");
    ComPtr<IUIAutomationCondition> cond;
    const HRESULT condHr = uia->CreatePropertyCondition(UIA_AutomationIdPropertyId, varAutoId, &cond);
    VariantClear(&varAutoId);
    if (SUCCEEDED(condHr) && cond) {
        // 1. O(1) 优先直查 OneCommander 顶层直接子元素（与官方 Listary 插件同构，零全树开销）
        ComPtr<IUIAutomationElement> child;
        if (SUCCEEDED(root->FindFirst(TreeScope_Children, cond.Get(), &child)) && child) {
            if (auto dir = readElementDir(child.Get()); !dir.empty()) {
                return dir;
            }
        }
        // 2. 兼容部分 OneCommander 版本将 CurrentPathGet 嵌套于子容器中的布局
        ComPtr<IUIAutomationElement> desc;
        if (SUCCEEDED(root->FindFirst(TreeScope_Descendants, cond.Get(), &desc)) && desc) {
            if (auto dir = readElementDir(desc.Get()); !dir.empty()) {
                return dir;
            }
        }
    }

    // 3. 兜底尝试窗口标题路径提取
    return extractExistingDirectoryFromText(readWindowTextSafe(oneCommanderRoot, 512));
}

WindowContextInfo resolveWindowContext(HWND targetHwnd) {
    WindowContextInfo info{};
    HWND root = targetHwnd;
    if (root && IsWindow(root)) {
        if (HWND ancestor = GetAncestor(root, GA_ROOT); ancestor && IsWindow(ancestor)) {
            root = ancestor;
        }
    } else {
        root = GetForegroundWindow();
    }

    if (root && IsWindow(root)) {
        info.windowTitle = WinUtils::wstringToUtf8(readWindowTextSafe(root, 512));
        info.processName = WinUtils::getProcessNameFromWindow(root);
        const std::wstring cls = getWindowClassNameW(root);

        std::wstring resolvedDirW;
        if (cls == L"CabinetWClass" || cls == L"ExploreWClass") {
            info.isFileManager = true;
            resolvedDirW = queryExplorerActiveFolderW(root);
            if (auto sel = WinUtils::getSelectedExplorerFile(); sel.has_value()) {
                info.selectedFile = WinUtils::wstringToUtf8(*sel);
                if (resolvedDirW.empty()) {
                    resolvedDirW = extractExistingDirectoryFromText(*sel);
                }
            }
        } else if (cls == L"Progman" || cls == L"WorkerW") {
            info.isFileManager = true;
            resolvedDirW = getKnownFolderPathW(FOLDERID_Desktop);
            if (auto sel = WinUtils::getSelectedExplorerFile(); sel.has_value()) {
                info.selectedFile = WinUtils::wstringToUtf8(*sel);
            }
        } else if (cls == L"TTOTAL_CMD") {
            info.isFileManager = true;
            resolvedDirW = queryTotalCommanderActiveFolderW(root);
        } else if (cls == L"dopus.lister") {
            info.isFileManager = true;
            const auto dopusSnap = queryDirectoryOpusPaths(root, 120);
            if (dopusSnap.valid && !dopusSnap.activeFolderW.empty() &&
                isDirectoryExistingFast(dopusSnap.activeFolderW)) {
                resolvedDirW = dopusSnap.activeFolderW;
            }
            if (resolvedDirW.empty()) {
                resolvedDirW = queryChildControlsFolderW(
                    root,
                    {L"dopus.pathfield", L"dopus.lister.pathfield", L"dopus.breadcrumb",
                     L"dopus.lister.breadcrumb", L"Edit"});
            }
        } else if (cls == L"ArkeWindow") {
            info.isFileManager = true;
            const auto arkeState = ArkeIntegrationClient::queryWindowState(root, /*includeSelection=*/true);
            if (arkeState.valid) {
                if (!arkeState.activeFolderUtf8.empty()) {
                    const std::wstring dirW = WinUtils::utf8ToWstring(arkeState.activeFolderUtf8);
                    if (isDirectoryExistingFast(dirW)) {
                        resolvedDirW = dirW;
                    }
                }
                if (!arkeState.activeSelectionPathsUtf8.empty()) {
                    info.selectedFile = arkeState.activeSelectionPathsUtf8.front();
                }
            }
        } else if (_stricmp(info.processName.c_str(), "OneCommander.exe") == 0 ||
                   _stricmp(info.processName.c_str(), "OneCommanderV3.exe") == 0) {
            info.isFileManager = true;
            resolvedDirW = queryOneCommanderCurrentPathW(root);
        } else if (FileManagerAdapterRegistry::identifyFileManager(info.processName, cls) ==
                   FileManagerKind::Xyplorer) {
            info.isFileManager = true;
            if (auto xyDir = XyplorerIntegrationClient::queryActiveFolder(root, 120);
                xyDir.has_value() && isDirectoryExistingFast(*xyDir)) {
                resolvedDirW = *xyDir;
            }
            if (resolvedDirW.empty()) {
                resolvedDirW = extractExistingDirectoryFromText(readWindowTextSafe(root, 512));
            }
            if (resolvedDirW.empty()) {
                resolvedDirW = queryChildControlsFolderW(root, {L"ThunderRT6TextBox", L"Edit"});
            }
        } else if (cls == L"#32770") {
            resolvedDirW = queryChildControlsFolderW(root, {L"ToolbarWindow32", L"Edit"});
        } else {
            // 通用应用：先从窗口标题提取有效本地目录，其次 XYplorer/Q-Dir 类子控件，再回退用户程序目录
            resolvedDirW = extractExistingDirectoryFromText(readWindowTextSafe(root, 512));
            if (resolvedDirW.empty()) {
                resolvedDirW = queryChildControlsFolderW(root, {L"ThunderRT6TextBox", L"Edit"});
            }
            if (resolvedDirW.empty()) {
                resolvedDirW = getProcessDirectoryIfUserAppW(root);
            }
        }

        if (!resolvedDirW.empty()) {
            info.workingDir = WinUtils::wstringToUtf8(resolvedDirW);
        }
    }

    if (info.workingDir.empty()) {
        info.workingDir = getUserHomeDirectoryUtf8();
    }
    return info;
}

std::string readClipboardPlainTextSnapshot(size_t maxChars) {
    if (!IsClipboardFormatAvailable(CF_UNICODETEXT)) return {};
    std::wstring outW;
    {
        ScopedClipboardSession clipSession;
        if (!clipSession.open(nullptr, 4, 5)) return {};
        if (HANDLE hData = GetClipboardData(CF_UNICODETEXT)) {
            if (const auto* raw = static_cast<const wchar_t*>(GlobalLock(hData))) {
                const size_t len = wcsnlen(raw, maxChars);
                outW.assign(raw, len);
                GlobalUnlock(hData);
            }
        }
    }
    return WinUtils::wstringToUtf8(outW);
}

std::wstring findCommandExecutableOnSystem(std::wstring_view exeName) {
    if (exeName.empty()) return {};
    const std::wstring name(exeName);
    wchar_t foundBuf[MAX_PATH * 2]{};
    if (SearchPathW(nullptr, name.c_str(), nullptr, static_cast<DWORD>(std::size(foundBuf)), foundBuf, nullptr) > 0) {
        return std::wstring(foundBuf);
    }

    // 额外探测 PowerShell 7 标准安装路径与 Windows Terminal LocalAppData 别名目录
    auto probe = [](const std::filesystem::path& p) -> std::wstring {
        std::error_code ec;
        if (!p.empty() && std::filesystem::is_regular_file(p, ec)) {
            return p.wstring();
        }
        return {};
    };

    if (_wcsicmp(name.c_str(), L"pwsh.exe") == 0) {
        wchar_t pf[MAX_PATH]{};
        if (GetEnvironmentVariableW(L"ProgramFiles", pf, static_cast<DWORD>(std::size(pf))) > 0) {
            if (auto hit = probe(std::filesystem::path(pf) / L"PowerShell" / L"7" / L"pwsh.exe"); !hit.empty()) {
                return hit;
            }
        }
    } else if (_wcsicmp(name.c_str(), L"wt.exe") == 0) {
        wchar_t localApp[MAX_PATH]{};
        if (GetEnvironmentVariableW(L"LOCALAPPDATA", localApp, static_cast<DWORD>(std::size(localApp))) > 0) {
            if (auto hit = probe(std::filesystem::path(localApp) / L"Microsoft" / L"WindowsApps" / L"wt.exe"); !hit.empty()) {
                return hit;
            }
        }
    }
    return {};
}

bool launchShellCommand(
    const std::wstring& exePath,
    const std::wstring& args,
    const std::wstring& workingDir,
    bool hiddenWindow,
    bool runAsAdmin) {
    if (exePath.empty()) return false;

    const bool currentlyElevated = WinUtils::isCurrentProcessElevated();
    const std::wstring safeDir = (!workingDir.empty() && isDirectoryExistingFast(workingDir))
        ? workingDir
        : WinUtils::utf8ToWstring(getUserHomeDirectoryUtf8());

    if (hiddenWindow) {
        if (!runAsAdmin && currentlyElevated) {
            if (launchHiddenViaUnelevatedToken(exePath, args, safeDir)) {
                return true;
            }
        }
        if (runAsAdmin && !currentlyElevated) {
            SHELLEXECUTEINFOW sei{};
            sei.cbSize = sizeof(sei);
            sei.fMask = SEE_MASK_ASYNCOK | SEE_MASK_FLAG_NO_UI;
            sei.lpVerb = L"runas";
            sei.lpFile = exePath.c_str();
            sei.lpParameters = args.empty() ? nullptr : args.c_str();
            sei.lpDirectory = safeDir.empty() ? nullptr : safeDir.c_str();
            sei.nShow = SW_HIDE;
            return ShellExecuteExW(&sei) != FALSE;
        }
        return launchHiddenDirectCreateProcess(exePath, args, safeDir);
    }

    // 可见终端窗口路径
    AllowSetForegroundWindow(ASFW_ANY);
    if (!runAsAdmin && currentlyElevated) {
        if (launchViaDesktopExplorerCom(exePath, args, safeDir, L"open", SW_SHOWNORMAL)) {
            return true;
        }
    }

    SHELLEXECUTEINFOW sei{};
    sei.cbSize = sizeof(sei);
    sei.fMask = SEE_MASK_ASYNCOK | SEE_MASK_FLAG_NO_UI;
    sei.lpVerb = runAsAdmin ? L"runas" : L"open";
    sei.lpFile = exePath.c_str();
    sei.lpParameters = args.empty() ? nullptr : args.c_str();
    sei.lpDirectory = safeDir.empty() ? nullptr : safeDir.c_str();
    sei.nShow = SW_SHOWNORMAL;
    if (ShellExecuteExW(&sei) != FALSE) {
        return true;
    }

    LOG_WARN("WindowContextResolver: launchShellCommand failed, error={}, exe={}",
             GetLastError(), WinUtils::wstringToUtf8(exePath));
    return false;
}

}  // namespace tools3000::core
