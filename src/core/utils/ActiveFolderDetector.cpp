// ─────────────────────────────────────────────────────────────────────────────
// ActiveFolderDetector.cpp — 非阻塞跨文件管理器活动目录探测器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/ActiveFolderDetector.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/DirectoryOpusHelper.h"
#include "core/utils/RustyFilesFolderHelper.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <ole2.h>
#include <exdisp.h>
#include <shlobj.h>
#include <shlwapi.h>
#include <uiautomation.h>
#include <wrl/client.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cwctype>
#include <functional>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace tools3000::core {

namespace {

constexpr uint32_t kDefaultExplorerTimeoutMs = 80;
constexpr uint32_t kForcedExplorerTimeoutMs = 120;
constexpr uint32_t kDopusSearchTimeoutMs = 220;
constexpr uint32_t kDopusForcedSearchTimeoutMs = 260;
constexpr uint32_t kDopusPrewarmTimeoutMs = 260;
constexpr uint64_t kDopusWarmCacheMaxAgeMs = 2500;
constexpr uint32_t kDopusAsyncFallbackTimeoutMs = 450;
constexpr uint32_t kRustyFilesSearchTimeoutMs = 110;
constexpr uint32_t kRustyFilesForcedSearchTimeoutMs = 160;
constexpr uint32_t kUiaConnectionTimeoutMs = 70;
constexpr int kMaxUiaScanElements = 32;

bool equalsAsciiIgnoreCaseW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) return false;
    }
    return true;
}

enum class ManagerFamily : uint8_t {
    None = 0,
    WindowsExplorer,
    TotalCommander,
    DirectoryOpus,
    Xyplorer,
    QDir,
    ModernThirdParty,
    RustyFiles,
    WinRar,
};

struct ScopedStaCom {
    HRESULT hr = E_FAIL;
    ScopedStaCom() noexcept
        : hr(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)) {}
    ~ScopedStaCom() {
        if (SUCCEEDED(hr)) {
            CoUninitialize();
        }
    }
    ScopedStaCom(const ScopedStaCom&) = delete;
    ScopedStaCom& operator=(const ScopedStaCom&) = delete;
};

int hexDigitVal(wchar_t ch) noexcept {
    if (ch >= L'0' && ch <= L'9') return ch - L'0';
    if (ch >= L'a' && ch <= L'f') return 10 + (ch - L'a');
    if (ch >= L'A' && ch <= L'F') return 10 + (ch - L'A');
    return -1;
}

bool startsWithFileUri(std::wstring_view s) noexcept {
    if (s.size() < 7) return false;
    static constexpr wchar_t kPrefix[7] = {L'f', L'i', L'l', L'e', L':', L'/', L'/'};
    for (size_t i = 0; i < 7; ++i) {
        if (std::towlower(s[i]) != kPrefix[i]) return false;
    }
    return true;
}

std::wstring decodePercentUtf8(std::wstring_view encoded) {
    std::wstring out;
    out.reserve(encoded.size());
    std::string byteRun;

    auto flushBytes = [&]() {
        if (byteRun.empty()) return;
        int wlen = MultiByteToWideChar(
            CP_UTF8, MB_ERR_INVALID_CHARS, byteRun.data(), static_cast<int>(byteRun.size()), nullptr, 0);
        UINT cp = CP_UTF8;
        DWORD flags = MB_ERR_INVALID_CHARS;
        if (wlen <= 0) {
            cp = CP_ACP;
            flags = 0;
            wlen = MultiByteToWideChar(cp, flags, byteRun.data(), static_cast<int>(byteRun.size()), nullptr, 0);
        }
        if (wlen > 0) {
            std::wstring decoded(static_cast<size_t>(wlen), L'\0');
            MultiByteToWideChar(cp, flags, byteRun.data(), static_cast<int>(byteRun.size()), decoded.data(), wlen);
            out += decoded;
        }
        byteRun.clear();
    };

    for (size_t i = 0; i < encoded.size(); ++i) {
        if (encoded[i] == L'%' && i + 2 < encoded.size()) {
            const int hi = hexDigitVal(encoded[i + 1]);
            const int lo = hexDigitVal(encoded[i + 2]);
            if (hi >= 0 && lo >= 0) {
                byteRun.push_back(static_cast<char>((hi << 4) | lo));
                i += 2;
                continue;
            }
        }
        flushBytes();
        out.push_back(encoded[i]);
    }
    flushBytes();
    return out;
}

std::wstring decodeFileUriFallback(std::wstring_view uri) {
    if (!startsWithFileUri(uri)) return {};
    const size_t endPos = uri.find_first_of(L"?#");
    std::wstring body(uri.substr(7, endPos == std::wstring_view::npos ? std::wstring_view::npos : (endPos - 7)));

    bool isUnc = false;
    if (!body.empty() && (body[0] == L'/' || body[0] == L'\\')) {
        size_t slashCount = 0;
        while (slashCount < body.size() && (body[slashCount] == L'/' || body[slashCount] == L'\\')) {
            ++slashCount;
        }
        if (slashCount >= 2) {
            isUnc = true;
        }
        body.erase(0, slashCount);
    } else if (body.size() >= 10) {
        std::wstring hostLower = body.substr(0, 10);
        for (auto& ch : hostLower) ch = static_cast<wchar_t>(std::towlower(ch));
        if (hostLower == L"localhost/" || hostLower == L"localhost\\") {
            body.erase(0, 10);
        } else {
            isUnc = true;
        }
    } else if (!body.empty()) {
        if (!(body.size() >= 2 && std::iswalpha(body[0]) && (body[1] == L':' || body[1] == L'|'))) {
            isUnc = true;
        }
    }

    std::wstring decoded = decodePercentUtf8(body);
    if (decoded.empty()) return {};
    if (!isUnc && decoded.size() >= 2 && std::iswalpha(decoded[0]) && decoded[1] == L'|') {
        decoded[1] = L':';
    }
    for (auto& ch : decoded) {
        if (ch == L'/') ch = L'\\';
    }
    if (isUnc) {
        decoded = L"\\\\" + decoded;
    }
    return decoded;
}

bool isDirectoryValidFast(const std::wstring& path) noexcept {
    if (path.empty()) return false;
    if (path.size() >= 4 && path[0] == L'\\' && path[1] == L'\\') {
        return true;  // UNC 路径避免阻塞网络探测
    }
    const DWORD attrs = GetFileAttributesW(path.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
}

bool isArchiveExtensionFast(std::wstring_view path) noexcept {
    const size_t sep = path.find_last_of(L"\\/");
    const std::wstring_view name = (sep == std::wstring_view::npos) ? path : path.substr(sep + 1);
    const size_t dot = name.rfind(L'.');
    if (dot == std::wstring_view::npos || dot == 0 || dot + 1 >= name.size()) return false;
    std::wstring ext(name.substr(dot));
    for (auto& ch : ext) ch = static_cast<wchar_t>(std::towlower(ch));
    static constexpr std::wstring_view kExts[] = {
        L".rar", L".zip", L".7z", L".tar", L".gz", L".bz2", L".xz",
        L".tgz", L".tbz2", L".txz", L".zst", L".iso", L".cab", L".jar",
        L".arj", L".lzh", L".ace", L".uue", L".zipx", L".rev", L".001"
    };
    for (const auto& candidate : kExts) {
        if (ext == candidate) return true;
    }
    return false;
}

std::wstring parentDirectoryOfPath(std::wstring path) {
    while (path.size() > 3 && (path.back() == L'\\' || path.back() == L'/')) {
        path.pop_back();
    }
    const size_t sep = path.find_last_of(L"\\/");
    if (sep == std::wstring::npos || sep == 0) return {};
    if (sep == 2 && std::iswalpha(path[0]) && path[1] == L':') {
        return path.substr(0, 3);
    }
    return path.substr(0, sep);
}

std::wstring resolveValidDirectoryOrArchiveParent(const std::wstring& candidate) {
    if (candidate.empty()) return {};
    if (isDirectoryValidFast(candidate)) {
        return candidate;
    }
    const bool isUnc = candidate.size() >= 4 && candidate[0] == L'\\' && candidate[1] == L'\\';
    bool shouldDowngradeToParent = isArchiveExtensionFast(candidate);
    if (!shouldDowngradeToParent && !isUnc) {
        const DWORD attrs = GetFileAttributesW(candidate.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
            shouldDowngradeToParent = true;
        }
    }
    if (shouldDowngradeToParent) {
        const std::wstring parent = parentDirectoryOfPath(candidate);
        if (!parent.empty() && isDirectoryValidFast(parent)) {
            return parent;
        }
    }
    return {};
}

bool hasComboBoxAncestor(HWND hwnd) noexcept {
    HWND cur = GetParent(hwnd);
    for (int depth = 0; depth < 3 && cur; ++depth, cur = GetParent(cur)) {
        wchar_t cls[32]{};
        if (GetClassNameW(cur, cls, static_cast<int>(std::size(cls))) > 0 &&
            (wcscmp(cls, L"ComboBox") == 0 || wcscmp(cls, L"ComboBoxEx32") == 0)) {
            return true;
        }
    }
    return false;
}

std::wstring readWindowTextFast(HWND hwnd, size_t maxChars = MAX_PATH * 2) {
    if (!hwnd || !IsWindow(hwnd) || maxChars < 2) return {};
    std::wstring buf(maxChars, L'\0');
    DWORD_PTR copied = 0;
    if (!SendMessageTimeoutW(hwnd, WM_GETTEXT, static_cast<WPARAM>(maxChars),
                             reinterpret_cast<LPARAM>(buf.data()),
                             SMTO_ABORTIFHUNG | SMTO_BLOCK, 30, &copied) ||
        copied == 0) {
        return {};
    }
    buf.resize((std::min)(static_cast<size_t>(copied), maxChars - 1));
    return buf;
}

ManagerFamily classifyWindowFamily(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return ManagerFamily::None;
    wchar_t cls[96]{};
    const int clsLen = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    const std::wstring_view clsView = (clsLen > 0) ? std::wstring_view(cls, static_cast<size_t>(clsLen)) : std::wstring_view{};
    if (clsView == L"CabinetWClass" || clsView == L"ExploreWClass") {
        return ManagerFamily::WindowsExplorer;
    }
    if (clsView == L"TTOTAL_CMD") {
        return ManagerFamily::TotalCommander;
    }
    if (equalsAsciiIgnoreCaseW(clsView, L"dopus.lister")) {
        return ManagerFamily::DirectoryOpus;
    }
    if (clsView == L"WinRarWindow") {
        return ManagerFamily::WinRar;
    }
    try {
        std::string proc = WinUtils::getProcessNameFromWindow(hwnd);
        if (proc.empty()) return ManagerFamily::None;
        std::transform(proc.begin(), proc.end(), proc.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (proc == "winrar.exe" && clsView != L"#32770") return ManagerFamily::WinRar;
        if (proc == "totalcmd.exe" || proc == "totalcmd64.exe") return ManagerFamily::TotalCommander;
        if (proc == "dopus.exe" && clsView != L"#32770") return ManagerFamily::DirectoryOpus;
        if (proc == "xyplorer.exe") return ManagerFamily::Xyplorer;
        if (proc == "q-dir.exe" || proc == "q-dir_x64.exe") return ManagerFamily::QDir;
        if (isRustyFilesProcessNameUtf8(proc) && clsView != L"#32770") {
            return ManagerFamily::RustyFiles;
        }
        if (proc == "files.exe" || proc == "onecommander.exe" || proc == "onecommander.v3.exe") {
            return ManagerFamily::ModernThirdParty;
        }
    } catch (...) {
    }
    return ManagerFamily::None;
}

HWND findActiveShellTabHwnd(HWND explorerTopHwnd) noexcept {
    if (!explorerTopHwnd || !IsWindow(explorerTopHwnd)) return nullptr;
    HWND firstFallback = nullptr;
    for (HWND tab = FindWindowExW(explorerTopHwnd, nullptr, L"ShellTabWindowClass", nullptr);
         tab != nullptr;
         tab = FindWindowExW(explorerTopHwnd, tab, L"ShellTabWindowClass", nullptr)) {
        if (!firstFallback) firstFallback = tab;
        if (IsWindowVisible(tab)) {
            return tab;
        }
    }
    return firstFallback;
}

std::string queryExplorerFolderOnSta(HWND targetTopHwnd) {
    if (!targetTopHwnd || !IsWindow(targetTopHwnd)) return {};
    ComPtr<IShellWindows> shellWindows;
    if (FAILED(CoCreateInstance(CLSID_ShellWindows, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&shellWindows))) ||
        !shellWindows) {
        return {};
    }

    HWND activeTabHwnd = findActiveShellTabHwnd(targetTopHwnd);
    long count = 0;
    shellWindows->get_Count(&count);
    for (long i = 0; i < count; ++i) {
        VARIANT vIndex;
        VariantInit(&vIndex);
        vIndex.vt = VT_I4;
        vIndex.lVal = i;

        ComPtr<IDispatch> disp;
        if (FAILED(shellWindows->Item(vIndex, &disp)) || !disp) continue;
        ComPtr<IWebBrowserApp> app;
        if (FAILED(disp.As(&app)) || !app) continue;

        HWND topHwnd = nullptr;
        app->get_HWND(reinterpret_cast<SHANDLE_PTR*>(&topHwnd));
        if (topHwnd != targetTopHwnd) continue;

        bool isExactActiveTab = true;
        if (activeTabHwnd) {
            isExactActiveTab = false;
            ComPtr<IServiceProvider> sp;
            if (SUCCEEDED(app.As(&sp)) && sp) {
                ComPtr<IShellBrowser> shellBrowser;
                if (SUCCEEDED(sp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&shellBrowser))) && shellBrowser) {
                    HWND browserHwnd = nullptr;
                    if (SUCCEEDED(shellBrowser->GetWindow(&browserHwnd)) && browserHwnd) {
                        isExactActiveTab = (browserHwnd == activeTabHwnd);
                    }
                }
            }
        }
        if (!isExactActiveTab) continue;

        BSTR bstrUrl = nullptr;
        if (SUCCEEDED(app->get_LocationURL(&bstrUrl)) && bstrUrl) {
            std::wstring url(bstrUrl);
            SysFreeString(bstrUrl);
            return normalizeFolderScopePath(url);
        }
        // 已匹配到当前激活标签页但它是虚拟页（主页/此电脑/控制面板）
        return {};
    }
    return {};
}

std::wstring extractValidDirFromUiaElement(IUIAutomationElement* elem) {
    if (!elem) return {};

    // 1. ValuePattern（DOpus 13 现代地址栏/编辑控件与 Files/OneCommander 地址栏）
    ComPtr<IUIAutomationValuePattern> valPat;
    if (SUCCEEDED(elem->GetCurrentPatternAs(UIA_ValuePatternId, IID_PPV_ARGS(&valPat))) && valPat) {
        BSTR bstr = nullptr;
        if (SUCCEEDED(valPat->get_CurrentValue(&bstr)) && bstr) {
            std::wstring val(bstr);
            SysFreeString(bstr);
            const std::wstring dir = extractDirectoryPathFromText(val);
            if (!dir.empty() && isDirectoryValidFast(dir)) {
                return dir;
            }
        }
    }

    // 2. UIA Name（DOpus 13 面包屑/地址栏常将当前完整路径或 "Address: C:\..." 暴露于 Name）
    BSTR nameBstr = nullptr;
    if (SUCCEEDED(elem->get_CurrentName(&nameBstr)) && nameBstr) {
        std::wstring name(nameBstr);
        SysFreeString(nameBstr);
        const std::wstring dir = extractDirectoryPathFromText(name);
        if (!dir.empty() && isDirectoryValidFast(dir)) {
            return dir;
        }
    }

    // 3. MSAA LegacyIAccessible Value（兼容自绘 Win32 控件与旧皮肤）
    ComPtr<IUIAutomationLegacyIAccessiblePattern> legacyPat;
    if (SUCCEEDED(elem->GetCurrentPatternAs(UIA_LegacyIAccessiblePatternId, IID_PPV_ARGS(&legacyPat))) && legacyPat) {
        BSTR legacyVal = nullptr;
        if (SUCCEEDED(legacyPat->get_CurrentValue(&legacyVal)) && legacyVal) {
            std::wstring val(legacyVal);
            SysFreeString(legacyVal);
            const std::wstring dir = extractDirectoryPathFromText(val);
            if (!dir.empty() && isDirectoryValidFast(dir)) {
                return dir;
            }
        }
    }
    return {};
}

ComPtr<IUIAutomationCondition> createClassNameCondition(IUIAutomation* uia, const wchar_t* className) {
    if (!uia || !className) return {};
    BSTR bstr = SysAllocString(className);
    if (!bstr) return {};
    VARIANT var{};
    VariantInit(&var);
    var.vt = VT_BSTR;
    var.bstrVal = bstr;
    ComPtr<IUIAutomationCondition> cond;
    (void)uia->CreatePropertyCondition(UIA_ClassNamePropertyId, var, &cond);
    VariantClear(&var);
    return cond;
}

ComPtr<IUIAutomationCondition> createControlTypeCondition(IUIAutomation* uia, CONTROLTYPEID controlType) {
    if (!uia) return {};
    VARIANT var{};
    VariantInit(&var);
    var.vt = VT_I4;
    var.lVal = controlType;
    ComPtr<IUIAutomationCondition> cond;
    (void)uia->CreatePropertyCondition(UIA_ControlTypePropertyId, var, &cond);
    return cond;
}

ComPtr<IUIAutomationCondition> combineOrCondition(
    IUIAutomation* uia,
    const ComPtr<IUIAutomationCondition>& acc,
    const ComPtr<IUIAutomationCondition>& next) {
    if (!next) return acc;
    if (!acc) return next;
    ComPtr<IUIAutomationCondition> merged;
    if (SUCCEEDED(uia->CreateOrCondition(acc.Get(), next.Get(), &merged)) && merged) {
        return merged;
    }
    return acc;
}

std::string queryFolderViaUiaOnSta(HWND targetTopHwnd, ManagerFamily family,
                                   const std::vector<HWND>& hintChildHwnds) {
    if (!targetTopHwnd || !IsWindow(targetTopHwnd)) return {};

    // RustyFiles (GPUI AccessKit) 与现代第三方自绘管理器：走统一扩展有界 UIA（支持面包屑片段组装）
    if (family == ManagerFamily::RustyFiles || family == ManagerFamily::ModernThirdParty) {
        const std::wstring title = readWindowTextFast(targetTopHwnd);
        const std::wstring titleHint = extractFolderNameHintFromTitleW(title);
        const std::wstring dir = queryModernManagerFolderViaUiaBounded(
            targetTopHwnd,
            /*includeBreadcrumbControls=*/true,
            kRustyFilesMaxUiaScanElements,
            kUiaConnectionTimeoutMs,
            titleHint);
        return dir.empty() ? std::string{} : normalizeFolderScopePath(dir);
    }

    ComPtr<IUIAutomation> uia;
    HRESULT hr = CoCreateInstance(
        __uuidof(CUIAutomation8), nullptr, CLSCTX_INPROC_SERVER,
        __uuidof(IUIAutomation), reinterpret_cast<void**>(uia.GetAddressOf()));
    if (FAILED(hr) || !uia) {
        hr = CoCreateInstance(
            __uuidof(CUIAutomation), nullptr, CLSCTX_INPROC_SERVER,
            __uuidof(IUIAutomation), reinterpret_cast<void**>(uia.GetAddressOf()));
    }
    if (FAILED(hr) || !uia) return {};

    ComPtr<IUIAutomation2> uia2;
    if (SUCCEEDED(uia.As(&uia2)) && uia2) {
        (void)uia2->put_ConnectionTimeout(kUiaConnectionTimeoutMs);
        (void)uia2->put_TransactionTimeout(kUiaConnectionTimeoutMs);
    }

    // 快速通道（1~3ms）：直接针对 Win32 已定位的 DOpus 路径栏子控件句柄读取 UIA，免整树扫描
    for (HWND childHwnd : hintChildHwnds) {
        if (!childHwnd || !IsWindow(childHwnd)) continue;
        ComPtr<IUIAutomationElement> elem;
        if (SUCCEEDED(uia->ElementFromHandle(childHwnd, &elem)) && elem) {
            const std::wstring dir = extractValidDirFromUiaElement(elem.Get());
            if (!dir.empty()) {
                return normalizeFolderScopePath(dir);
            }
        }
    }

    ComPtr<IUIAutomationElement> root;
    if (FAILED(uia->ElementFromHandle(targetTopHwnd, &root)) || !root) {
        return {};
    }

    ComPtr<IUIAutomationCondition> cond = createControlTypeCondition(uia.Get(), UIA_EditControlTypeId);
    if (family == ManagerFamily::DirectoryOpus) {
        cond = combineOrCondition(uia.Get(), cond, createControlTypeCondition(uia.Get(), UIA_ComboBoxControlTypeId));
        cond = combineOrCondition(uia.Get(), cond, createClassNameCondition(uia.Get(), L"dopus.pathfield"));
        cond = combineOrCondition(uia.Get(), cond, createClassNameCondition(uia.Get(), L"dopus.lister.pathfield"));
        cond = combineOrCondition(uia.Get(), cond, createClassNameCondition(uia.Get(), L"dopus.breadcrumb"));
        cond = combineOrCondition(uia.Get(), cond, createClassNameCondition(uia.Get(), L"dopus.lister.breadcrumb"));
    }
    if (!cond) return {};

    ComPtr<IUIAutomationElementArray> matched;
    if (FAILED(root->FindAll(TreeScope_Descendants, cond.Get(), &matched)) || !matched) {
        return {};
    }

    int count = 0;
    matched->get_Length(&count);
    const int capped = (std::min)(count, family == ManagerFamily::DirectoryOpus ? kMaxUiaScanElements : 24);
    std::wstring fallbackDir;
    for (int i = 0; i < capped; ++i) {
        ComPtr<IUIAutomationElement> elem;
        if (FAILED(matched->GetElement(i, &elem)) || !elem) continue;

        bool isPreferredDopus = false;
        if (family == ManagerFamily::DirectoryOpus) {
            BSTR clsBstr = nullptr;
            if (SUCCEEDED(elem->get_CurrentClassName(&clsBstr)) && clsBstr) {
                isPreferredDopus = isDirectoryOpusPathControlClass(std::wstring_view(clsBstr));
                SysFreeString(clsBstr);
            }
        }

        const std::wstring dir = extractValidDirFromUiaElement(elem.Get());
        if (dir.empty()) continue;
        if (isPreferredDopus || family != ManagerFamily::DirectoryOpus) {
            return normalizeFolderScopePath(dir);
        }
        if (fallbackDir.empty()) {
            fallbackDir = dir;
        }
    }
    if (!fallbackDir.empty()) {
        return normalizeFolderScopePath(fallbackDir);
    }
    return {};
}

class StaFolderProbeService {
public:
    enum class ProbeKind : uint8_t {
        Explorer = 0,
        UiaFallback = 1,
    };

    static StaFolderProbeService& instance() {
        static StaFolderProbeService svc;
        return svc;
    }

    std::string probeExplorerWithTimeout(HWND targetTopHwnd, uint32_t timeoutMs) noexcept {
        return submitAndWait(ProbeKind::Explorer, targetTopHwnd, ManagerFamily::WindowsExplorer, {}, timeoutMs);
    }

    std::string probeUiaWithTimeout(HWND targetTopHwnd, ManagerFamily family,
                                    const std::vector<HWND>& hintChildHwnds, uint32_t timeoutMs) noexcept {
        return submitAndWait(ProbeKind::UiaFallback, targetTopHwnd, family, hintChildHwnds, timeoutMs);
    }

    void shutdown() noexcept {
        std::thread toJoin;
        {
            std::lock_guard lock(m_mutex);
            m_shuttingDown = true;
            m_running = false;
            m_hasPending = false;
            m_wakeCv.notify_all();
            m_doneCv.notify_all();
            toJoin = std::move(m_worker);
        }
        if (toJoin.joinable() && toJoin.get_id() != std::this_thread::get_id()) {
            toJoin.join();
        }
    }

    ~StaFolderProbeService() {
        shutdown();
    }

private:
    StaFolderProbeService() = default;

    std::string submitAndWait(ProbeKind kind, HWND targetTopHwnd, ManagerFamily family,
                              const std::vector<HWND>& hintChildHwnds, uint32_t timeoutMs) noexcept {
        try {
            std::unique_lock lock(m_mutex);
            if (m_shuttingDown) return {};
            ensureWorkerStartedLocked();
            if (!m_running) return {};

            const uint64_t reqId = ++m_nextRequestId;
            m_pendingRequestId = reqId;
            m_pendingKind = kind;
            m_pendingHwnd = targetTopHwnd;
            m_pendingFamily = family;
            m_pendingHints = hintChildHwnds;
            m_hasPending = true;
            m_wakeCv.notify_one();

            const auto deadline = std::chrono::steady_clock::now() +
                std::chrono::milliseconds((std::max<uint32_t>)(timeoutMs, 10u));
            const bool done = m_doneCv.wait_until(lock, deadline, [this, reqId]() {
                return !m_running || m_completedRequestId >= reqId;
            });
            if (done && m_completedRequestId == reqId) {
                return m_completedPath;
            }
            return {};
        } catch (...) {
            return {};
        }
    }

    void ensureWorkerStartedLocked() {
        if (m_running || m_shuttingDown) return;
        m_running = true;
        m_worker = std::thread(&StaFolderProbeService::workerLoop, this);
    }

    void workerLoop() {
        ScopedStaCom comGuard;
        while (true) {
            uint64_t reqId = 0;
            ProbeKind kind = ProbeKind::Explorer;
            HWND targetHwnd = nullptr;
            ManagerFamily family = ManagerFamily::None;
            std::vector<HWND> hints;
            {
                std::unique_lock lock(m_mutex);
                m_wakeCv.wait(lock, [this]() {
                    return !m_running || m_hasPending;
                });
                if (!m_running) break;
                reqId = m_pendingRequestId;
                kind = m_pendingKind;
                targetHwnd = m_pendingHwnd;
                family = m_pendingFamily;
                hints = std::move(m_pendingHints);
                m_pendingHints.clear();
                m_hasPending = false;
            }

            std::string resolved;
            try {
                if (kind == ProbeKind::Explorer) {
                    resolved = queryExplorerFolderOnSta(targetHwnd);
                } else {
                    resolved = queryFolderViaUiaOnSta(targetHwnd, family, hints);
                }
            } catch (...) {
                resolved.clear();
            }

            {
                std::lock_guard lock(m_mutex);
                m_completedRequestId = reqId;
                m_completedPath = std::move(resolved);
            }
            m_doneCv.notify_all();
        }
    }

    std::mutex m_mutex;
    std::condition_variable m_wakeCv;
    std::condition_variable m_doneCv;
    std::thread m_worker;
    bool m_running = false;
    bool m_shuttingDown = false;
    bool m_hasPending = false;
    uint64_t m_nextRequestId = 0;
    uint64_t m_pendingRequestId = 0;
    uint64_t m_completedRequestId = 0;
    ProbeKind m_pendingKind = ProbeKind::Explorer;
    HWND m_pendingHwnd = nullptr;
    ManagerFamily m_pendingFamily = ManagerFamily::None;
    std::vector<HWND> m_pendingHints;
    std::string m_completedPath;
};

bool hasHorizontalOverlap(const RECT& a, const RECT& b) noexcept {
    const LONG overlap = (std::min)(a.right, b.right) - (std::max)(a.left, b.left);
    return overlap > 16;
}

std::string queryThirdPartyManagerFolder(HWND topHwnd, ManagerFamily family, uint32_t timeoutMs) {
    if (!topHwnd || !IsWindow(topHwnd)) return {};

    if (family == ManagerFamily::DirectoryOpus) {
        const uint32_t dopusBudgetMs = std::clamp(timeoutMs, 80u, 500u);
        const auto dopusSnap = queryDirectoryOpusPaths(topHwnd, dopusBudgetMs);
        if (dopusSnap.valid && !dopusSnap.activeFolderW.empty() &&
            isDirectoryValidFast(dopusSnap.activeFolderW)) {
            return normalizeFolderScopePath(dopusSnap.activeFolderW);
        }
    }

    if (family == ManagerFamily::RustyFiles) {
        // 通道 1：窗口标题完整路径（0 开销）
        const std::wstring title = readWindowTextFast(topHwnd);
        const std::wstring fromTitle = extractFullDirectoryPathFromTitleW(title, /*verifyExists=*/true);
        if (!fromTitle.empty()) {
            return normalizeFolderScopePath(fromTitle);
        }

        // 通道 2：会话/状态文件增量缓存读取 + 多标签标题文件夹名消歧
        const auto sessionSnap = queryRustyFilesSessionForWindow(topHwnd, title);
        if (sessionSnap.valid && !sessionSnap.activeFolderW.empty()) {
            return normalizeFolderScopePath(sessionSnap.activeFolderW);
        }

        // 通道 3：扩展有界 UIA 探测（独立 STA 线程严格超时 + 面包屑片段组装）
        const uint32_t uiaBudgetMs = std::clamp(timeoutMs, 60u, 150u);
        const std::string fromUia = StaFolderProbeService::instance().probeUiaWithTimeout(
            topHwnd, family, {}, uiaBudgetMs);
        if (!fromUia.empty()) {
            return fromUia;
        }

        // 通道 4：开放窗口 GlobalAtom 属性与目标进程非默认 CWD 兜底
        const std::wstring fallbackDir = queryRustyFilesFallbackFolderForWindow(topHwnd);
        if (!fallbackDir.empty()) {
            return normalizeFolderScopePath(fallbackDir);
        }
        return {};
    }

    if (family == ManagerFamily::ModernThirdParty) {
        const std::wstring title = readWindowTextFast(topHwnd);
        const std::wstring extracted = extractDirectoryPathFromText(title);
        if (!extracted.empty() && isDirectoryValidFast(extracted)) {
            return normalizeFolderScopePath(extracted);
        }
        const uint32_t uiaBudgetMs = std::clamp(timeoutMs, 60u, 140u);
        return StaFolderProbeService::instance().probeUiaWithTimeout(topHwnd, family, {}, uiaBudgetMs);
    }

    RECT focusRect{};
    bool hasFocusRect = false;
    if (family == ManagerFamily::DirectoryOpus) {
        const DWORD tid = GetWindowThreadProcessId(topHwnd, nullptr);
        GUITHREADINFO gti{};
        gti.cbSize = sizeof(gti);
        if (tid != 0 && GetGUIThreadInfo(tid, &gti) && gti.hwndFocus && IsWindow(gti.hwndFocus)) {
            hasFocusRect = GetWindowRect(gti.hwndFocus, &focusRect) != FALSE;
        }
    }

    struct ScanCtx {
        ManagerFamily family;
        bool hasFocusRect = false;
        RECT focusRect{};
        std::wstring focusedPreferred;
        std::wstring preferred;
        std::wstring fallback;
        std::vector<HWND> focusedPathHints;
        std::vector<HWND> otherPathHints;
    };
    ScanCtx ctx{family, hasFocusRect, focusRect, {}, {}, {}, {}, {}};

    EnumChildWindows(topHwnd, [](HWND child, LPARAM lParam) -> BOOL {
        auto* c = reinterpret_cast<ScanCtx*>(lParam);
        if (!IsWindowVisible(child)) return TRUE;
        wchar_t cls[96]{};
        if (GetClassNameW(child, cls, static_cast<int>(std::size(cls))) <= 0) return TRUE;
        const std::wstring_view clsView(cls);

        bool isPreferred = false;
        bool isCandidate = false;
        switch (c->family) {
            case ManagerFamily::TotalCommander:
                isPreferred = (clsView == L"TPathPanel");
                isCandidate = isPreferred || clsView == L"Window" || clsView == L"TMyPanel";
                break;
            case ManagerFamily::DirectoryOpus:
                isPreferred = isDirectoryOpusPathControlClass(clsView);
                isCandidate = isPreferred || clsView == L"Edit";
                break;
            case ManagerFamily::Xyplorer:
                isPreferred = (clsView == L"ThunderRT6TextBox");
                isCandidate = isPreferred || clsView == L"Edit";
                break;
            case ManagerFamily::QDir:
                isPreferred = (clsView == L"Edit");
                isCandidate = isPreferred || clsView == L"ComboBox";
                break;
            case ManagerFamily::WinRar:
                isPreferred = (clsView == L"Edit" && hasComboBoxAncestor(child));
                isCandidate = isPreferred || clsView == L"Edit" || clsView == L"ComboBox" || clsView == L"ComboBoxEx32";
                break;
            default:
                break;
        }
        if (!isCandidate) return TRUE;

        bool matchesFocusPane = false;
        if (c->family == ManagerFamily::DirectoryOpus && isPreferred) {
            RECT childRect{};
            if (c->hasFocusRect && GetWindowRect(child, &childRect)) {
                matchesFocusPane = hasHorizontalOverlap(c->focusRect, childRect);
            }
            if (matchesFocusPane) {
                if (c->focusedPathHints.size() < 4) c->focusedPathHints.push_back(child);
            } else {
                if (c->otherPathHints.size() < 4) c->otherPathHints.push_back(child);
            }
        }

        const std::wstring raw = readWindowTextFast(child);
        const std::wstring extracted = extractDirectoryPathFromText(raw);
        const std::wstring resolvedDir = (c->family == ManagerFamily::WinRar)
            ? resolveValidDirectoryOrArchiveParent(extracted)
            : (isDirectoryValidFast(extracted) ? extracted : std::wstring{});
        if (!resolvedDir.empty()) {
            if (isPreferred) {
                if (c->family == ManagerFamily::DirectoryOpus && matchesFocusPane && c->focusedPreferred.empty()) {
                    c->focusedPreferred = resolvedDir;
                    return FALSE;
                }
                if (c->preferred.empty()) {
                    c->preferred = resolvedDir;
                    if (c->family != ManagerFamily::DirectoryOpus || !c->hasFocusRect) {
                        return FALSE;
                    }
                }
            } else if (c->fallback.empty()) {
                c->fallback = resolvedDir;
            }
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&ctx));

    const std::wstring& chosen = !ctx.focusedPreferred.empty()
        ? ctx.focusedPreferred
        : (!ctx.preferred.empty() ? ctx.preferred : ctx.fallback);
    if (!chosen.empty()) {
        return normalizeFolderScopePath(chosen);
    }

    const std::wstring title = readWindowTextFast(topHwnd);
    const std::wstring fromTitle = extractDirectoryPathFromText(title);
    const std::wstring resolvedTitleDir = (family == ManagerFamily::WinRar)
        ? resolveValidDirectoryOrArchiveParent(fromTitle)
        : (isDirectoryValidFast(fromTitle) ? fromTitle : std::wstring{});
    if (!resolvedTitleDir.empty()) {
        return normalizeFolderScopePath(resolvedTitleDir);
    }

    // Directory Opus 13 现代面包屑/地址栏有界 UIA 兜底（当 dopusrt.exe 不可用或超时且 WM_GETTEXT/标题无路径时）
    if (family == ManagerFamily::DirectoryOpus) {
        std::vector<HWND> hints;
        hints.reserve(ctx.focusedPathHints.size() + ctx.otherPathHints.size());
        hints.insert(hints.end(), ctx.focusedPathHints.begin(), ctx.focusedPathHints.end());
        hints.insert(hints.end(), ctx.otherPathHints.begin(), ctx.otherPathHints.end());
        const uint32_t uiaBudgetMs = std::clamp(timeoutMs / 2u, 60u, 140u);
        return StaFolderProbeService::instance().probeUiaWithTimeout(topHwnd, family, hints, uiaBudgetMs);
    }
    return {};
}

class AsyncFallbackProbeService {
public:
    static AsyncFallbackProbeService& instance() {
        static AsyncFallbackProbeService svc;
        return svc;
    }

    void enqueue(HWND rootHwnd, ManagerFamily family, std::function<void(std::string)> onResolved) noexcept {
        try {
            if (!rootHwnd || !IsWindow(rootHwnd) || !onResolved) return;
            std::lock_guard lock(m_mutex);
            if (m_shuttingDown) return;
            ensureWorkerStartedLocked();
            if (!m_running) return;
            m_pendingHwnd = rootHwnd;
            m_pendingFamily = family;
            m_pendingCallback = std::move(onResolved);
            m_hasPending = true;
            m_wakeCv.notify_one();
        } catch (...) {
        }
    }

    void shutdown() noexcept {
        std::thread toJoin;
        {
            std::lock_guard lock(m_mutex);
            m_shuttingDown = true;
            m_running = false;
            m_hasPending = false;
            m_pendingCallback = nullptr;
            m_wakeCv.notify_all();
            toJoin = std::move(m_worker);
        }
        if (toJoin.joinable() && toJoin.get_id() != std::this_thread::get_id()) {
            toJoin.join();
        }
    }

    ~AsyncFallbackProbeService() {
        shutdown();
    }

private:
    AsyncFallbackProbeService() = default;

    void ensureWorkerStartedLocked() {
        if (m_running || m_shuttingDown) return;
        m_running = true;
        m_worker = std::thread(&AsyncFallbackProbeService::workerLoop, this);
    }

    void workerLoop() {
        while (true) {
            HWND targetHwnd = nullptr;
            ManagerFamily family = ManagerFamily::None;
            std::function<void(std::string)> callback;
            {
                std::unique_lock lock(m_mutex);
                m_wakeCv.wait(lock, [this]() {
                    return !m_running || m_shuttingDown || m_hasPending;
                });
                if (!m_running || m_shuttingDown) break;
                targetHwnd = m_pendingHwnd;
                family = m_pendingFamily;
                callback = std::move(m_pendingCallback);
                m_pendingCallback = nullptr;
                m_hasPending = false;
            }

            if (!targetHwnd || !IsWindow(targetHwnd) || !callback) continue;
            std::string resolved;
            try {
                const uint32_t budgetMs = (family == ManagerFamily::DirectoryOpus)
                    ? kDopusAsyncFallbackTimeoutMs : 220u;
                resolved = queryThirdPartyManagerFolder(targetHwnd, family, budgetMs);
            } catch (...) {
                resolved.clear();
            }

            if (resolved.empty()) continue;
            bool shuttingDownNow = false;
            {
                std::lock_guard lock(m_mutex);
                shuttingDownNow = m_shuttingDown || !m_running;
            }
            if (!shuttingDownNow) {
                try {
                    StatsManager::instance().recordFeatureUsage("use_fm_3p");
                    callback(std::move(resolved));
                } catch (...) {
                }
            }
        }
    }

    std::mutex m_mutex;
    std::condition_variable m_wakeCv;
    std::thread m_worker;
    bool m_running = false;
    bool m_shuttingDown = false;
    bool m_hasPending = false;
    HWND m_pendingHwnd = nullptr;
    ManagerFamily m_pendingFamily = ManagerFamily::None;
    std::function<void(std::string)> m_pendingCallback;
};

void stripUnmatchedEnclosingDelimiters(std::wstring& candidate, wchar_t prevChar) {
    auto trimPairedTail = [&](wchar_t openCh, wchar_t closeCh) {
        if (prevChar != openCh) return;
        while (!candidate.empty() && candidate.back() == closeCh) {
            int balance = 0;
            for (wchar_t c : candidate) {
                if (c == openCh) ++balance;
                else if (c == closeCh) --balance;
            }
            // 仅当闭合括号超出内部配对数（属于外层包裹括号）时才剥离，绝不误伤 Program Files (x86)
            if (balance < 0) {
                candidate.pop_back();
                while (!candidate.empty() && std::iswspace(candidate.back())) {
                    candidate.pop_back();
                }
            } else {
                break;
            }
        }
    };
    trimPairedTail(L'(', L')');
    trimPairedTail(L'[', L']');
}

}  // namespace

std::string normalizeFolderScopePath(std::wstring_view rawPath) {
    while (!rawPath.empty() && (std::iswspace(rawPath.front()) || rawPath.front() == L'"')) {
        rawPath.remove_prefix(1);
    }
    while (!rawPath.empty() && (std::iswspace(rawPath.back()) || rawPath.back() == L'"')) {
        rawPath.remove_suffix(1);
    }
    if (rawPath.empty()) return {};

    std::wstring local;
    if (startsWithFileUri(rawPath)) {
        // 优先走自研 RFC 3986 UTF-8 百分号解码器：Windows shlwapi!PathCreateFromUrlW 会把 %E6%B5%8B 等 UTF-8 字节误按 Latin-1 扩展成乱码
        local = decodeFileUriFallback(rawPath);
        if (local.empty()) {
            const std::wstring rawOwned(rawPath);
            DWORD cap = static_cast<DWORD>((std::max<size_t>)(MAX_PATH + 1, rawOwned.size() + 32));
            std::wstring localBuf(cap, L'\0');
            DWORD pathLen = cap;
            HRESULT hr = PathCreateFromUrlW(rawOwned.c_str(), localBuf.data(), &pathLen, 0);
            if (hr == E_POINTER && pathLen > cap && pathLen < 65536) {
                localBuf.assign(static_cast<size_t>(pathLen) + 4, L'\0');
                DWORD retryLen = pathLen + 4;
                hr = PathCreateFromUrlW(rawOwned.c_str(), localBuf.data(), &retryLen, 0);
            }
            if (SUCCEEDED(hr)) {
                localBuf.resize(wcslen(localBuf.c_str()));
                if (!localBuf.empty() && !startsWithFileUri(localBuf)) {
                    local = std::move(localBuf);
                }
            }
        }
    } else {
        local.assign(rawPath);
    }

    if (local.empty()) return {};
    for (auto& ch : local) {
        if (ch == L'/') ch = L'\\';
    }
    // 剥离 \\?\UNC\ 与 \\?\ 长路径前缀
    if (local.size() > 8 && equalsAsciiIgnoreCaseW(std::wstring_view(local).substr(0, 8), L"\\\\?\\UNC\\")) {
        local = L"\\\\" + local.substr(8);
    } else if (local.size() > 4 && local.compare(0, 4, L"\\\\?\\") == 0) {
        local.erase(0, 4);
    }
    // 校验必须是合法盘符路径 (C:\...) 或 UNC 路径 (\\server\share)
    const bool isDrivePath = local.size() >= 2 && std::iswalpha(local[0]) && local[1] == L':';
    const bool isUncPath = local.size() >= 5 && local[0] == L'\\' && local[1] == L'\\' && local[2] != L'\\';
    if (!isDrivePath && !isUncPath) {
        return {};
    }
    if (isDrivePath) {
        local[0] = static_cast<wchar_t>(std::towupper(local[0]));
        if (local.size() == 2) {
            local.push_back(L'\\');
        } else if (local[2] != L'\\') {
            return {};
        }
        while (local.size() > 3 && local.back() == L'\\') {
            local.pop_back();
        }
    } else {
        while (local.size() > 2 && local.back() == L'\\') {
            local.pop_back();
        }
        if (local.find(L'\\', 2) == std::wstring::npos) {
            return {};
        }
    }

    // 禁止嵌入引号/换行等破坏查询词边界的非法控制字符
    for (wchar_t ch : local) {
        if (ch == L'"' || ch == L'\r' || ch == L'\n' || ch == L'\0') {
            return {};
        }
    }
    return WinUtils::wstringToUtf8(local);
}

std::wstring extractDirectoryPathFromText(std::wstring_view rawText) {
    if (rawText.empty()) return {};
    std::wstring text(rawText);

    auto scanEnd = [&](size_t startPos) -> size_t {
        size_t end = startPos;
        while (end < text.size()) {
            const wchar_t ch = text[end];
            if (ch == L'*' || ch == L'?' || ch == L'>' || ch == L'<' || ch == L'|' || ch == L'"' ||
                ch == L'\r' || ch == L'\n') {
                break;
            }
            // 识别窗口标题常见应用后缀分隔符 (" - " / " — " / " – ")，保留目录名内部连字符 (如 my-app)
            if (ch == L' ' && end + 2 < text.size() &&
                (text[end + 1] == L'-' || text[end + 1] == L'\u2014' || text[end + 1] == L'\u2013') &&
                text[end + 2] == L' ') {
                break;
            }
            ++end;
        }
        return end;
    };

    // 1. 优先提取本地盘符路径（清理 Total Commander `D:\Projects\*.*>` 与 DOpus/Files 标题后缀/外层括号）
    for (size_t i = 0; i + 2 < text.size(); ++i) {
        if (std::iswalpha(text[i]) && text[i + 1] == L':' && (text[i + 2] == L'\\' || text[i + 2] == L'/')) {
            if (i > 0 && (std::iswalnum(text[i - 1]) || text[i - 1] == L'_')) {
                continue;
            }
            const size_t end = scanEnd(i + 3);
            std::wstring candidate = text.substr(i, end - i);
            while (!candidate.empty() && (std::iswspace(candidate.back()) || candidate.back() == L'-')) {
                candidate.pop_back();
            }
            if (i > 0) {
                stripUnmatchedEnclosingDelimiters(candidate, text[i - 1]);
            }
            for (auto& ch : candidate) {
                if (ch == L'/') ch = L'\\';
            }
            while (candidate.size() > 3 && candidate.back() == L'\\') {
                candidate.pop_back();
            }
            if (candidate.size() >= 3) {
                return candidate;
            }
        }
    }

    // 2. 支持 UNC 共享路径提取（如 `\\fileserver\share\docs - Directory Opus`）
    for (size_t i = 0; i + 4 < text.size(); ++i) {
        if (text[i] == L'\\' && text[i + 1] == L'\\' && text[i + 2] != L'\\' && text[i + 2] != L'?' &&
            !std::iswspace(text[i + 2])) {
            if (i > 0 && (text[i - 1] == L':' || text[i - 1] == L'\\' || std::iswalnum(text[i - 1]))) {
                continue;
            }
            const size_t end = scanEnd(i + 2);
            std::wstring candidate = text.substr(i, end - i);
            while (!candidate.empty() && (std::iswspace(candidate.back()) || candidate.back() == L'-')) {
                candidate.pop_back();
            }
            if (i > 0) {
                stripUnmatchedEnclosingDelimiters(candidate, text[i - 1]);
            }
            for (auto& ch : candidate) {
                if (ch == L'/') ch = L'\\';
            }
            while (candidate.size() > 2 && candidate.back() == L'\\') {
                candidate.pop_back();
            }
            const size_t shareSlash = candidate.find(L'\\', 2);
            if (shareSlash != std::wstring::npos && shareSlash + 1 < candidate.size()) {
                return candidate;
            }
        }
    }
    return {};
}

bool isSupportedFileManagerWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root || !IsWindow(root)) root = hwnd;
    return classifyWindowFamily(root) != ManagerFamily::None;
}

void prewarmActiveFolderForWindow(HWND fgHwnd) noexcept {
    if (!fgHwnd || !IsWindow(fgHwnd)) return;
    if (isDirectoryOpusWindow(fgHwnd)) {
        prewarmDirectoryOpusPathsAsync(fgHwnd, kDopusPrewarmTimeoutMs);
    }
}

std::string detectActiveFolderForWindow(HWND fgHwnd, uint32_t timeoutMs) noexcept {
    try {
        if (!fgHwnd || !IsWindow(fgHwnd)) return {};
        HWND root = GetAncestor(fgHwnd, GA_ROOT);
        if (!root || !IsWindow(root)) root = fgHwnd;

        const ManagerFamily family = classifyWindowFamily(root);
        if (family == ManagerFamily::None) {
            return {};
        }
        if (family == ManagerFamily::WindowsExplorer) {
            return StaFolderProbeService::instance().probeExplorerWithTimeout(root, timeoutMs);
        }
        std::string resolvedPath = queryThirdPartyManagerFolder(root, family, timeoutMs);
        if (!resolvedPath.empty() && family != ManagerFamily::WinRar) {
            StatsManager::instance().recordFeatureUsage("use_fm_3p");
        }
        return resolvedPath;
    } catch (const std::exception& ex) {
        LOG_WARN("[ActiveFolderDetector] Probe failed gracefully: {}", ex.what());
        return {};
    } catch (...) {
        return {};
    }
}

std::string detectActiveFolderForSearch(HWND fgHwnd, bool forceCurrentFolderScope) noexcept {
    try {
        if (!fgHwnd || !IsWindow(fgHwnd)) return {};
        HWND root = GetAncestor(fgHwnd, GA_ROOT);
        if (!root || !IsWindow(root)) root = fgHwnd;

        const ManagerFamily family = classifyWindowFamily(root);
        if (family == ManagerFamily::None) {
            return {};
        }
        if (family == ManagerFamily::DirectoryOpus) {
            // 优先 0ms 命中前台切入预热缓存（含同窗标题指纹一致性校验）
            const auto cached = tryGetCachedDirectoryOpusPaths(root, kDopusWarmCacheMaxAgeMs);
            if (cached.valid && !cached.activeFolderW.empty() &&
                isDirectoryValidFast(cached.activeFolderW)) {
                StatsManager::instance().recordFeatureUsage("use_fm_3p");
                return normalizeFolderScopePath(cached.activeFolderW);
            }
            const uint32_t budgetMs = forceCurrentFolderScope
                ? kDopusForcedSearchTimeoutMs : kDopusSearchTimeoutMs;
            return detectActiveFolderForWindow(root, budgetMs);
        }

        if (family == ManagerFamily::RustyFiles) {
            const uint32_t budgetMs = forceCurrentFolderScope
                ? kRustyFilesForcedSearchTimeoutMs : kRustyFilesSearchTimeoutMs;
            return detectActiveFolderForWindow(root, budgetMs);
        }

        const uint32_t budgetMs = forceCurrentFolderScope
            ? kForcedExplorerTimeoutMs : kDefaultExplorerTimeoutMs;
        return detectActiveFolderForWindow(root, budgetMs);
    } catch (const std::exception& ex) {
        LOG_WARN("[ActiveFolderDetector] Search folder probe failed gracefully: {}", ex.what());
        return {};
    } catch (...) {
        return {};
    }
}

void resolveActiveFolderAsyncFallback(HWND fgHwnd, std::function<void(std::string)> onResolved) noexcept {
    try {
        if (!fgHwnd || !IsWindow(fgHwnd) || !onResolved) return;
        HWND root = GetAncestor(fgHwnd, GA_ROOT);
        if (!root || !IsWindow(root)) root = fgHwnd;
        const ManagerFamily family = classifyWindowFamily(root);
        if (family != ManagerFamily::DirectoryOpus &&
            family != ManagerFamily::ModernThirdParty &&
            family != ManagerFamily::RustyFiles) {
            return;
        }
        AsyncFallbackProbeService::instance().enqueue(root, family, std::move(onResolved));
    } catch (...) {
    }
}

void shutdownActiveFolderDetector() noexcept {
    shutdownDirectoryOpusHelper();
    AsyncFallbackProbeService::instance().shutdown();
    StaFolderProbeService::instance().shutdown();
}

}  // namespace tools3000::core
