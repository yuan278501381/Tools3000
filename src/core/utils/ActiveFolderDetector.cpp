// ─────────────────────────────────────────────────────────────────────────────
// ActiveFolderDetector.cpp — 非阻塞跨文件管理器活动目录探测器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/ActiveFolderDetector.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/ArkeIntegrationClient.h"
#include "core/utils/DirectoryOpusHelper.h"
#include "core/utils/FileManagerAdapterRegistry.h"
#include "core/utils/RustyFilesFolderHelper.h"
#include "core/utils/WindowContextResolver.h"
#include "core/utils/XyplorerIntegrationClient.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <knownfolders.h>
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
#include <cstddef>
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
constexpr uint32_t kDopusSearchTimeoutMs = 320;
constexpr uint32_t kDopusForcedSearchTimeoutMs = 380;
constexpr uint32_t kDopusPrewarmTimeoutMs = 500;
constexpr uint64_t kDopusWarmCacheMaxAgeMs = 2500;
constexpr uint32_t kDopusAsyncFallbackTimeoutMs = 1000;
constexpr uint32_t kRustyFilesSearchTimeoutMs = 110;
constexpr uint32_t kRustyFilesForcedSearchTimeoutMs = 160;
constexpr uint32_t kUiaConnectionTimeoutMs = 70;
constexpr int kMaxUiaScanElements = 32;
constexpr int kDopusMaxUiaScanElements = 64;

bool equalsAsciiIgnoreCaseW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) return false;
    }
    return true;
}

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

FileManagerKind classifyWindowKind(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return FileManagerKind::None;
    wchar_t cls[96]{};
    const int clsLen = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    const std::wstring_view clsView = (clsLen > 0) ? std::wstring_view(cls, static_cast<size_t>(clsLen)) : std::wstring_view{};

    // 极速无进程查询通道：直接命中高置信度专属窗口类名（Explorer/TC/DOpus/Arke/WinRAR）
    const FileManagerKind byClass = FileManagerAdapterRegistry::identifyFileManager(std::string_view{}, clsView);
    if (byClass != FileManagerKind::None) {
        return byClass;
    }

    try {
        const std::string proc = WinUtils::getProcessNameFromWindow(hwnd);
        if (proc.empty()) return FileManagerKind::None;
        return FileManagerAdapterRegistry::identifyFileManager(proc, clsView);
    } catch (...) {
    }
    return FileManagerKind::None;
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

void collectUniqueUiaElementTexts(IUIAutomationElement* elem, std::vector<std::wstring>& outTexts) {
    outTexts.clear();
    if (!elem) return;

    auto pushUnique = [&](std::wstring_view raw) {
        if (raw.empty() || raw.size() > 1024u) return;
        const std::wstring cleaned = rustyfiles_detail::trimW(rustyfiles_detail::stripBidiChars(raw));
        if (cleaned.empty()) return;
        for (const auto& existing : outTexts) {
            if (rustyfiles_detail::equalsIgnoreCaseW(existing, cleaned)) {
                return;
            }
        }
        outTexts.push_back(cleaned);
    };

    // 1. ValuePattern（DOpus 13 现代地址栏/编辑控件与 Files/OneCommander 地址栏）
    ComPtr<IUIAutomationValuePattern> valPat;
    if (SUCCEEDED(elem->GetCurrentPatternAs(UIA_ValuePatternId, IID_PPV_ARGS(&valPat))) && valPat) {
        BSTR bstr = nullptr;
        if (SUCCEEDED(valPat->get_CurrentValue(&bstr)) && bstr) {
            std::wstring val(bstr);
            SysFreeString(bstr);
            pushUnique(val);
        }
    }

    // 2. UIA Name（DOpus 13 面包屑按钮与地址栏常将目录片段或完整路径暴露于 Name）
    BSTR nameBstr = nullptr;
    if (SUCCEEDED(elem->get_CurrentName(&nameBstr)) && nameBstr) {
        std::wstring name(nameBstr);
        SysFreeString(nameBstr);
        pushUnique(name);
    }

    // 3. MSAA LegacyIAccessible Value（兼容自绘 Win32 控件与旧皮肤）
    ComPtr<IUIAutomationLegacyIAccessiblePattern> legacyPat;
    if (SUCCEEDED(elem->GetCurrentPatternAs(UIA_LegacyIAccessiblePatternId, IID_PPV_ARGS(&legacyPat))) && legacyPat) {
        BSTR legacyVal = nullptr;
        if (SUCCEEDED(legacyPat->get_CurrentValue(&legacyVal)) && legacyVal) {
            std::wstring val(legacyVal);
            SysFreeString(legacyVal);
            pushUnique(val);
        }
    }
}

std::wstring extractValidDirFromUiaElement(IUIAutomationElement* elem) {
    std::vector<std::wstring> texts;
    collectUniqueUiaElementTexts(elem, texts);
    for (const auto& text : texts) {
        const std::wstring dir = extractDirectoryPathFromText(text);
        if (!dir.empty() && isDirectoryValidFast(dir)) {
            return dir;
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

std::wstring inspectDopusBreadcrumbContainerUia(
    IUIAutomation* uia,
    IUIAutomationElement* containerElem,
    std::wstring_view titleFolderHint,
    const std::chrono::steady_clock::time_point& deadline,
    std::wstring& outDriveRootFallback) {
    if (!uia || !containerElem) return {};

    std::vector<std::wstring> tokens;
    tokens.reserve(32);
    std::vector<std::wstring> elemTexts;
    elemTexts.reserve(4);

    auto inspectNodeTexts = [&](IUIAutomationElement* node) -> std::wstring {
        collectUniqueUiaElementTexts(node, elemTexts);
        for (const auto& txt : elemTexts) {
            const std::wstring directDir = extractDirectoryPathFromText(txt);
            if (!directDir.empty() && isDirectoryValidFast(directDir)) {
                if (!isDriveRootOnlyW(directDir)) {
                    return directDir;
                }
                if (outDriveRootFallback.empty()) {
                    outDriveRootFallback = directDir;
                }
            }
            if (txt.size() <= 240u) {
                tokens.push_back(txt);
            }
        }
        return {};
    };

    if (const std::wstring selfHit = inspectNodeTexts(containerElem); !selfHit.empty()) {
        return selfHit;
    }

    ComPtr<IUIAutomationCondition> childCond = createControlTypeCondition(uia, UIA_ButtonControlTypeId);
    childCond = combineOrCondition(uia, childCond, createControlTypeCondition(uia, UIA_TextControlTypeId));
    childCond = combineOrCondition(uia, childCond, createControlTypeCondition(uia, UIA_EditControlTypeId));
    childCond = combineOrCondition(uia, childCond, createControlTypeCondition(uia, UIA_SplitButtonControlTypeId));
    childCond = combineOrCondition(uia, childCond, createControlTypeCondition(uia, UIA_MenuItemControlTypeId));
    childCond = combineOrCondition(uia, childCond, createControlTypeCondition(uia, UIA_ComboBoxControlTypeId));
    childCond = combineOrCondition(uia, childCond, createControlTypeCondition(uia, UIA_ListItemControlTypeId));

    if (childCond && std::chrono::steady_clock::now() < deadline) {
        ComPtr<IUIAutomationElementArray> children;
        if (SUCCEEDED(containerElem->FindAll(TreeScope_Descendants, childCond.Get(), &children)) && children) {
            int count = 0;
            children->get_Length(&count);
            const int capped = (std::min)(count, 48);
            for (int i = 0; i < capped; ++i) {
                if (std::chrono::steady_clock::now() >= deadline) break;
                ComPtr<IUIAutomationElement> child;
                if (FAILED(children->GetElement(i, &child)) || !child) continue;
                if (const std::wstring hit = inspectNodeTexts(child.Get()); !hit.empty()) {
                    return hit;
                }
            }
        }
    }

    if (!tokens.empty()) {
        const std::wstring assembled = assembleBreadcrumbDirectoryPathW(
            tokens,
            [](std::wstring_view p) { return isDirectoryValidFast(std::wstring(p)); },
            titleFolderHint);
        if (!assembled.empty()) {
            if (!isDriveRootOnlyW(assembled)) {
                return assembled;
            }
            if (outDriveRootFallback.empty()) {
                outDriveRootFallback = assembled;
            }
        }
    }
    return {};
}

std::string queryFolderViaUiaOnSta(HWND targetTopHwnd, FileManagerKind kind,
                                   const std::vector<HWND>& hintChildHwnds) {
    if (!targetTopHwnd || !IsWindow(targetTopHwnd)) return {};

    const ProbeStrategy strategy = FileManagerAdapterRegistry::probeStrategyOf(kind);
    const std::wstring title = readWindowTextFast(targetTopHwnd);
    const std::wstring titleHint = extractFolderHintFromManagerTitleW(title, kind);

    // RustyFiles (GPUI AccessKit) 与现代第三方自绘管理器：走统一扩展有界 UIA（支持面包屑片段组装）
    if (strategy == ProbeStrategy::RustyFilesMultiChannel ||
        strategy == ProbeStrategy::ModernUiaAndTitle ||
        strategy == ProbeStrategy::OneCommanderUia) {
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

    const auto deadline = std::chrono::steady_clock::now() +
        std::chrono::milliseconds(kUiaConnectionTimeoutMs + 55u);
    std::wstring driveRootFallback;

    // 快速通道（1~5ms）：直接针对 Win32 已按焦点窗格排序定位的 DOpus 路径栏/面包屑子控件做 UIA 读取与面包屑组装
    for (HWND childHwnd : hintChildHwnds) {
        if (std::chrono::steady_clock::now() >= deadline) break;
        if (!childHwnd || !IsWindow(childHwnd)) continue;
        ComPtr<IUIAutomationElement> elem;
        if (SUCCEEDED(uia->ElementFromHandle(childHwnd, &elem)) && elem) {
            if (kind == FileManagerKind::DirectoryOpus) {
                const std::wstring dir = inspectDopusBreadcrumbContainerUia(
                    uia.Get(), elem.Get(), titleHint, deadline, driveRootFallback);
                if (!dir.empty()) {
                    return normalizeFolderScopePath(dir);
                }
            } else {
                const std::wstring dir = extractValidDirFromUiaElement(elem.Get());
                if (!dir.empty()) {
                    return normalizeFolderScopePath(dir);
                }
            }
        }
    }

    ComPtr<IUIAutomationElement> root;
    if (FAILED(uia->ElementFromHandle(targetTopHwnd, &root)) || !root) {
        return driveRootFallback.empty() ? std::string{} : normalizeFolderScopePath(driveRootFallback);
    }

    ComPtr<IUIAutomationCondition> cond = createControlTypeCondition(uia.Get(), UIA_EditControlTypeId);
    if (kind == FileManagerKind::DirectoryOpus) {
        cond = combineOrCondition(uia.Get(), cond, createControlTypeCondition(uia.Get(), UIA_ComboBoxControlTypeId));
        cond = combineOrCondition(uia.Get(), cond, createControlTypeCondition(uia.Get(), UIA_ButtonControlTypeId));
        cond = combineOrCondition(uia.Get(), cond, createControlTypeCondition(uia.Get(), UIA_TextControlTypeId));
        cond = combineOrCondition(uia.Get(), cond, createControlTypeCondition(uia.Get(), UIA_SplitButtonControlTypeId));
        cond = combineOrCondition(uia.Get(), cond, createControlTypeCondition(uia.Get(), UIA_MenuItemControlTypeId));
        cond = combineOrCondition(uia.Get(), cond, createClassNameCondition(uia.Get(), L"dopus.pathfield"));
        cond = combineOrCondition(uia.Get(), cond, createClassNameCondition(uia.Get(), L"dopus.lister.pathfield"));
        cond = combineOrCondition(uia.Get(), cond, createClassNameCondition(uia.Get(), L"dopus.breadcrumb"));
        cond = combineOrCondition(uia.Get(), cond, createClassNameCondition(uia.Get(), L"dopus.lister.breadcrumb"));
    }
    if (!cond) {
        return driveRootFallback.empty() ? std::string{} : normalizeFolderScopePath(driveRootFallback);
    }

    ComPtr<IUIAutomationElementArray> matched;
    if (FAILED(root->FindAll(TreeScope_Descendants, cond.Get(), &matched)) || !matched) {
        return driveRootFallback.empty() ? std::string{} : normalizeFolderScopePath(driveRootFallback);
    }

    int count = 0;
    matched->get_Length(&count);
    const int capped = (std::min)(count, kind == FileManagerKind::DirectoryOpus ? kDopusMaxUiaScanElements : 24);
    std::wstring fallbackDir;
    std::vector<std::wstring> allBreadcrumbTokens;
    std::vector<std::wstring> elemTexts;
    if (kind == FileManagerKind::DirectoryOpus) {
        allBreadcrumbTokens.reserve(static_cast<size_t>(capped));
    }

    for (int i = 0; i < capped; ++i) {
        if (std::chrono::steady_clock::now() >= deadline) break;
        ComPtr<IUIAutomationElement> elem;
        if (FAILED(matched->GetElement(i, &elem)) || !elem) continue;

        bool isPreferredDopus = false;
        if (kind == FileManagerKind::DirectoryOpus) {
            BSTR clsBstr = nullptr;
            if (SUCCEEDED(elem->get_CurrentClassName(&clsBstr)) && clsBstr) {
                isPreferredDopus = isDirectoryOpusPathControlClass(std::wstring_view(clsBstr));
                SysFreeString(clsBstr);
            }
        }

        collectUniqueUiaElementTexts(elem.Get(), elemTexts);
        for (const auto& txt : elemTexts) {
            const std::wstring dir = extractDirectoryPathFromText(txt);
            if (!dir.empty() && isDirectoryValidFast(dir)) {
                if (kind == FileManagerKind::DirectoryOpus && isDriveRootOnlyW(dir)) {
                    // 纯盘符根暂存而不立刻返回，避免截断后续面包屑子目录片段
                    if (driveRootFallback.empty()) {
                        driveRootFallback = dir;
                    }
                } else if (isPreferredDopus || kind != FileManagerKind::DirectoryOpus) {
                    return normalizeFolderScopePath(dir);
                } else if (fallbackDir.empty()) {
                    fallbackDir = dir;
                }
            }
            if (kind == FileManagerKind::DirectoryOpus && txt.size() <= 240u) {
                allBreadcrumbTokens.push_back(txt);
            }
        }
    }

    if (kind == FileManagerKind::DirectoryOpus && !allBreadcrumbTokens.empty()) {
        const std::wstring assembled = assembleBreadcrumbDirectoryPathW(
            allBreadcrumbTokens,
            [](std::wstring_view p) { return isDirectoryValidFast(std::wstring(p)); },
            titleHint);
        if (!assembled.empty() && !isDriveRootOnlyW(assembled)) {
            return normalizeFolderScopePath(assembled);
        }
        if (!fallbackDir.empty()) {
            return normalizeFolderScopePath(fallbackDir);
        }
        if (!assembled.empty()) {
            return normalizeFolderScopePath(assembled);
        }
    } else if (!fallbackDir.empty()) {
        return normalizeFolderScopePath(fallbackDir);
    }

    if (!driveRootFallback.empty()) {
        return normalizeFolderScopePath(driveRootFallback);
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
        return submitAndWait(ProbeKind::Explorer, targetTopHwnd, FileManagerKind::WindowsExplorer, {}, timeoutMs);
    }

    std::string probeUiaWithTimeout(HWND targetTopHwnd, FileManagerKind kind,
                                    const std::vector<HWND>& hintChildHwnds, uint32_t timeoutMs) noexcept {
        return submitAndWait(ProbeKind::UiaFallback, targetTopHwnd, kind, hintChildHwnds, timeoutMs);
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

    std::string submitAndWait(ProbeKind kind, HWND targetTopHwnd, FileManagerKind fmKind,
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
            m_pendingFmKind = fmKind;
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
            FileManagerKind fmKind = FileManagerKind::None;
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
                fmKind = m_pendingFmKind;
                hints = std::move(m_pendingHints);
                m_pendingHints.clear();
                m_hasPending = false;
            }

            std::string resolved;
            try {
                if (kind == ProbeKind::Explorer) {
                    resolved = queryExplorerFolderOnSta(targetHwnd);
                } else {
                    resolved = queryFolderViaUiaOnSta(targetHwnd, fmKind, hints);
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
    FileManagerKind m_pendingFmKind = FileManagerKind::None;
    std::vector<HWND> m_pendingHints;
    std::string m_completedPath;
};

bool hasHorizontalOverlap(const RECT& a, const RECT& b) noexcept {
    const LONG overlap = (std::min)(a.right, b.right) - (std::max)(a.left, b.left);
    return overlap > 16;
}

std::string queryThirdPartyManagerFolder(HWND topHwnd, FileManagerKind kind, uint32_t timeoutMs) {
    if (!topHwnd || !IsWindow(topHwnd)) return {};

    const ProbeStrategy strategy = FileManagerAdapterRegistry::probeStrategyOf(kind);

    if (strategy == ProbeStrategy::ArkePipe) {
        const auto arkeSnap = ArkeIntegrationClient::queryWindowState(topHwnd, /*includeSelection=*/false);
        if (arkeSnap.valid && !arkeSnap.activeFolderUtf8.empty()) {
            const std::wstring activeW = WinUtils::utf8ToWstring(arkeSnap.activeFolderUtf8);
            if (isDirectoryValidFast(activeW)) {
                return normalizeFolderScopePath(activeW);
            }
        }
        return {};
    }

    // XYplorer 原生 WM_COPYDATA 优先通道：支持双栏当前激活面板与隐藏地址栏场景，失败自动回退 Win32 子控件
    if (kind == FileManagerKind::Xyplorer) {
        const uint32_t xyBudgetMs = std::clamp(timeoutMs, 80u, 250u);
        if (auto xyDir = XyplorerIntegrationClient::queryActiveFolder(topHwnd, xyBudgetMs);
            xyDir.has_value() && isDirectoryValidFast(*xyDir)) {
            return normalizeFolderScopePath(*xyDir);
        }
    }

    if (strategy == ProbeStrategy::DopusRtAndWin32) {
        const uint32_t dopusBudgetMs = std::clamp(timeoutMs, 120u, 1000u);
        const auto dopusSnap = queryDirectoryOpusPaths(topHwnd, dopusBudgetMs);
        if (dopusSnap.valid && !dopusSnap.activeFolderW.empty() &&
            isDirectoryValidFast(dopusSnap.activeFolderW)) {
            LOG_DEBUG_L("Directory Opus 目录探测命中 dopusrt 官方通道 (budget={}ms)",
                        "Directory Opus folder probe hit official dopusrt channel (budget={}ms)",
                        dopusBudgetMs);
            return normalizeFolderScopePath(dopusSnap.activeFolderW);
        }
        if (dopusSnap.targetListerMatchedVirtualOnly) {
            LOG_DEBUG_L("Directory Opus 目标窗口当前位于虚拟路径（如 coll://），跳过回退探测以避免误限定",
                        "Directory Opus target lister is on a virtual location (e.g. coll://); skipping fallback probes");
            return {};
        }
    }

    if (strategy == ProbeStrategy::OneCommanderUia) {
        const std::wstring ocDir = queryOneCommanderCurrentPathW(topHwnd);
        if (!ocDir.empty() && isDirectoryValidFast(ocDir)) {
            return normalizeFolderScopePath(ocDir);
        }
        const std::wstring title = readWindowTextFast(topHwnd);
        const std::wstring extracted = extractDirectoryPathFromText(title);
        if (!extracted.empty() && isDirectoryValidFast(extracted)) {
            return normalizeFolderScopePath(extracted);
        }
        const uint32_t uiaBudgetMs = std::clamp(timeoutMs, 60u, 140u);
        return StaFolderProbeService::instance().probeUiaWithTimeout(topHwnd, kind, {}, uiaBudgetMs);
    }

    if (strategy == ProbeStrategy::RustyFilesMultiChannel) {
        // 通道 1：窗口标题完整路径/盘符相对路径/UNC/~/（0 开销）
        const std::wstring title = readWindowTextFast(topHwnd);
        const std::wstring fromTitle = extractFullDirectoryPathFromTitleW(title, /*verifyExists=*/true);
        if (!fromTitle.empty()) {
            return normalizeFolderScopePath(fromTitle);
        }

        // 通道 2：会话/状态文件（含 settings.toml / session.json / bookmarks / recent）增量缓存读取 + 多标签标题消歧
        const auto sessionSnap = queryRustyFilesSessionForWindow(topHwnd, title);
        if (sessionSnap.valid && !sessionSnap.activeFolderW.empty()) {
            return normalizeFolderScopePath(sessionSnap.activeFolderW);
        }

        // 通道 3：扩展有界 UIA 探测（独立 STA 线程严格超时 + 面包屑片段组装）
        const uint32_t uiaBudgetMs = std::clamp(timeoutMs, 60u, 150u);
        const std::string fromUia = StaFolderProbeService::instance().probeUiaWithTimeout(
            topHwnd, kind, {}, uiaBudgetMs);
        if (!fromUia.empty()) {
            return fromUia;
        }

        // 通道 4 & 5 (L3)：开放窗口 GlobalAtom 属性 -> 非默认 CWD -> 受控进程目录句柄只读兜底
        const std::wstring fallbackDir = queryRustyFilesFallbackFolderForWindow(topHwnd, title);
        if (!fallbackDir.empty()) {
            return normalizeFolderScopePath(fallbackDir);
        }
        return {};
    }

    if (strategy == ProbeStrategy::ModernUiaAndTitle) {
        const std::wstring title = readWindowTextFast(topHwnd);
        const std::wstring extracted = extractDirectoryPathFromText(title);
        if (!extracted.empty() && isDirectoryValidFast(extracted)) {
            return normalizeFolderScopePath(extracted);
        }
        const uint32_t uiaBudgetMs = std::clamp(timeoutMs, 60u, 140u);
        return StaFolderProbeService::instance().probeUiaWithTimeout(topHwnd, kind, {}, uiaBudgetMs);
    }

    RECT focusRect{};
    bool hasFocusRect = false;
    if (kind == FileManagerKind::DirectoryOpus) {
        const DWORD tid = GetWindowThreadProcessId(topHwnd, nullptr);
        GUITHREADINFO gti{};
        gti.cbSize = sizeof(gti);
        if (tid != 0 && GetGUIThreadInfo(tid, &gti) && gti.hwndFocus && IsWindow(gti.hwndFocus)) {
            hasFocusRect = GetWindowRect(gti.hwndFocus, &focusRect) != FALSE;
        }
    }

    struct ScanCtx {
        FileManagerKind kind;
        bool hasFocusRect = false;
        RECT focusRect{};
        std::wstring focusedPreferred;
        std::wstring preferred;
        std::wstring fallback;
        std::vector<HWND> focusedPathHints;
        std::vector<HWND> otherPathHints;
    };
    ScanCtx ctx{kind, hasFocusRect, focusRect, {}, {}, {}, {}, {}};

    EnumChildWindows(topHwnd, [](HWND child, LPARAM lParam) -> BOOL {
        auto* c = reinterpret_cast<ScanCtx*>(lParam);
        if (!IsWindowVisible(child)) return TRUE;
        wchar_t cls[96]{};
        if (GetClassNameW(child, cls, static_cast<int>(std::size(cls))) <= 0) return TRUE;
        const std::wstring_view clsView(cls);

        bool isPreferred = false;
        bool isCandidate = false;
        switch (c->kind) {
            case FileManagerKind::TotalCommander:
                isPreferred = (clsView == L"TPathPanel");
                isCandidate = isPreferred || clsView == L"Window" || clsView == L"TMyPanel";
                break;
            case FileManagerKind::DirectoryOpus:
                isPreferred = isDirectoryOpusPathControlClass(clsView);
                isCandidate = isPreferred || clsView == L"Edit";
                break;
            case FileManagerKind::Xyplorer:
                isPreferred = (clsView == L"ThunderRT6TextBox");
                isCandidate = isPreferred || clsView == L"Edit";
                break;
            case FileManagerKind::QDir:
                isPreferred = (clsView == L"Edit");
                isCandidate = isPreferred || clsView == L"ComboBox";
                break;
            case FileManagerKind::WinRar:
                isPreferred = (clsView == L"Edit" && hasComboBoxAncestor(child));
                isCandidate = isPreferred || clsView == L"Edit" || clsView == L"ComboBox" || clsView == L"ComboBoxEx32";
                break;
            default:
                break;
        }
        if (!isCandidate) return TRUE;

        bool matchesFocusPane = false;
        if (c->kind == FileManagerKind::DirectoryOpus && isPreferred) {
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
        const std::wstring resolvedDir = (c->kind == FileManagerKind::WinRar)
            ? resolveValidDirectoryOrArchiveParent(extracted)
            : (isDirectoryValidFast(extracted) ? extracted : std::wstring{});
        if (!resolvedDir.empty()) {
            if (isPreferred) {
                if (c->kind == FileManagerKind::DirectoryOpus && matchesFocusPane && c->focusedPreferred.empty()) {
                    c->focusedPreferred = resolvedDir;
                    return FALSE;
                }
                if (c->preferred.empty()) {
                    c->preferred = resolvedDir;
                    if (c->kind != FileManagerKind::DirectoryOpus || !c->hasFocusRect) {
                        return FALSE;
                    }
                }
            } else if (c->fallback.empty()) {
                c->fallback = resolvedDir;
            }
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&ctx));

    const std::wstring title = readWindowTextFast(topHwnd);
    const std::wstring dopusTitleHint = (kind == FileManagerKind::DirectoryOpus)
        ? extractFolderHintFromManagerTitleW(title, kind)
        : std::wstring{};

    const std::wstring& chosen = !ctx.focusedPreferred.empty()
        ? ctx.focusedPreferred
        : (!ctx.preferred.empty() ? ctx.preferred : ctx.fallback);
    std::wstring deferredDopusDriveRoot;
    if (!chosen.empty()) {
        // 若 DOpus 标题显示处于具体子目录，但 Win32 子控件仅拿到盘符根（如辅助控件文本），先暂存继续让 UIA 面包屑拼全子目录
        if (kind == FileManagerKind::DirectoryOpus &&
            isDriveRootOnlyW(chosen) &&
            !dopusTitleHint.empty() &&
            !doesFolderPathMatchTitleHintW(chosen, dopusTitleHint)) {
            deferredDopusDriveRoot = chosen;
        } else {
            if (kind == FileManagerKind::DirectoryOpus) {
                LOG_DEBUG_L("Directory Opus 目录探测命中 Win32 子控件通道",
                            "Directory Opus folder probe hit Win32 child control channel");
            }
            return normalizeFolderScopePath(chosen);
        }
    }

    const std::wstring fromTitle = extractDirectoryPathFromText(title);
    const std::wstring resolvedTitleDir = (kind == FileManagerKind::WinRar)
        ? resolveValidDirectoryOrArchiveParent(fromTitle)
        : (isDirectoryValidFast(fromTitle) ? fromTitle : std::wstring{});
    if (!resolvedTitleDir.empty()) {
        if (kind == FileManagerKind::DirectoryOpus) {
            LOG_DEBUG_L("Directory Opus 目录探测命中窗口标题通道",
                        "Directory Opus folder probe hit window title channel");
        }
        return normalizeFolderScopePath(resolvedTitleDir);
    }

    // Directory Opus 13 现代面包屑/地址栏有界 UIA 兜底（含面包屑片段组装）与受控进程目录句柄兜底
    if (kind == FileManagerKind::DirectoryOpus) {
        std::vector<HWND> hints;
        hints.reserve(ctx.focusedPathHints.size() + ctx.otherPathHints.size());
        hints.insert(hints.end(), ctx.focusedPathHints.begin(), ctx.focusedPathHints.end());
        hints.insert(hints.end(), ctx.otherPathHints.begin(), ctx.otherPathHints.end());
        const uint32_t uiaBudgetMs = std::clamp(timeoutMs / 2u, 80u, 160u);
        const std::string fromUia = StaFolderProbeService::instance().probeUiaWithTimeout(
            topHwnd, kind, hints, uiaBudgetMs);
        if (!fromUia.empty()) {
            LOG_DEBUG_L("Directory Opus 目录探测命中 UIA 面包屑兜底通道 (hints={}, budget={}ms)",
                        "Directory Opus folder probe hit UIA breadcrumb fallback channel (hints={}, budget={}ms)",
                        hints.size(), uiaBudgetMs);
            return fromUia;
        }

        // L3 受控兜底：仅当标题包含明确的非盘符子目录名提示且进程目录句柄末级名精确匹配时采纳，零误报
        if (!dopusTitleHint.empty() &&
            rustyfiles_detail::extractDriveRootFromTokenW(dopusTitleHint).empty()) {
            const std::wstring fromHandle = queryProcessDirectoryHandleFallbackW(topHwnd, dopusTitleHint);
            if (!fromHandle.empty() &&
                isDirectoryValidFast(fromHandle) &&
                doesFolderPathMatchTitleHintW(fromHandle, dopusTitleHint)) {
                LOG_DEBUG_L("Directory Opus 目录探测命中进程目录句柄与标题消歧兜底通道",
                            "Directory Opus folder probe hit process directory handle with title-hint disambiguation fallback");
                return normalizeFolderScopePath(fromHandle);
            }
        }

        if (!deferredDopusDriveRoot.empty()) {
            return normalizeFolderScopePath(deferredDopusDriveRoot);
        }
        LOG_DEBUG_L("Directory Opus 全部探测通道均未命中活动目录 (hints={}, hasTitleHint={})",
                    "Directory Opus all probe channels missed active folder (hints={}, hasTitleHint={})",
                    hints.size(), !dopusTitleHint.empty());
    }
    return {};
}

class AsyncFallbackProbeService {
public:
    static AsyncFallbackProbeService& instance() {
        static AsyncFallbackProbeService svc;
        return svc;
    }

    void enqueue(HWND rootHwnd, FileManagerKind kind, std::function<void(std::string)> onResolved) noexcept {
        try {
            if (!rootHwnd || !IsWindow(rootHwnd) || !onResolved) return;
            std::lock_guard lock(m_mutex);
            if (m_shuttingDown) return;
            ensureWorkerStartedLocked();
            if (!m_running) return;
            m_pendingHwnd = rootHwnd;
            m_pendingKind = kind;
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
            FileManagerKind kind = FileManagerKind::None;
            std::function<void(std::string)> callback;
            {
                std::unique_lock lock(m_mutex);
                m_wakeCv.wait(lock, [this]() {
                    return !m_running || m_shuttingDown || m_hasPending;
                });
                if (!m_running || m_shuttingDown) break;
                targetHwnd = m_pendingHwnd;
                kind = m_pendingKind;
                callback = std::move(m_pendingCallback);
                m_pendingCallback = nullptr;
                m_hasPending = false;
            }

            if (!targetHwnd || !IsWindow(targetHwnd) || !callback) continue;
            std::string resolved;
            try {
                const uint32_t budgetMs = (kind == FileManagerKind::DirectoryOpus)
                    ? kDopusAsyncFallbackTimeoutMs : 220u;
                resolved = queryThirdPartyManagerFolder(targetHwnd, kind, budgetMs);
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
                    if (FileManagerAdapterRegistry::isRealFileManager(kind)) {
                        StatsManager::instance().recordFeatureUsage("use_fm_3p");
                    }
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
    FileManagerKind m_pendingKind = FileManagerKind::None;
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
    const std::wstring bidiCleaned = rustyfiles_detail::stripBidiChars(rawPath);
    rawPath = bidiCleaned;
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
    std::wstring text = rustyfiles_detail::stripBidiChars(rawText);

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
    return FileManagerAdapterRegistry::isSupported(classifyWindowKind(root));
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

        const FileManagerKind kind = classifyWindowKind(root);
        if (kind == FileManagerKind::None) {
            return {};
        }
        if (kind == FileManagerKind::WindowsExplorer) {
            return StaFolderProbeService::instance().probeExplorerWithTimeout(root, timeoutMs);
        }
        std::string resolvedPath = queryThirdPartyManagerFolder(root, kind, timeoutMs);
        if (!resolvedPath.empty() && FileManagerAdapterRegistry::isRealFileManager(kind)) {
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

        const FileManagerKind kind = classifyWindowKind(root);
        if (kind == FileManagerKind::None) {
            return {};
        }
        if (kind == FileManagerKind::DirectoryOpus) {
            // 优先 0ms 命中前台切入预热缓存（含同窗标题指纹一致性校验）
            const auto cached = tryGetCachedDirectoryOpusPaths(root, kDopusWarmCacheMaxAgeMs);
            if (cached.valid && !cached.activeFolderW.empty() &&
                isDirectoryValidFast(cached.activeFolderW)) {
                LOG_DEBUG_L("Directory Opus 目录探测命中 0ms 预热缓存",
                            "Directory Opus folder probe hit 0ms warm cache");
                StatsManager::instance().recordFeatureUsage("use_fm_3p");
                return normalizeFolderScopePath(cached.activeFolderW);
            }
            if (cached.targetListerMatchedVirtualOnly) {
                LOG_DEBUG_L("Directory Opus 预热缓存确认目标窗口位于虚拟路径，跳过搜索作用域限定",
                            "Directory Opus warm cache confirmed target lister is on a virtual location; skipping folder scope");
                return {};
            }
            const uint32_t budgetMs = forceCurrentFolderScope
                ? kDopusForcedSearchTimeoutMs : kDopusSearchTimeoutMs;
            return detectActiveFolderForWindow(root, budgetMs);
        }

        if (kind == FileManagerKind::RustyFiles) {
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
        const FileManagerKind kind = classifyWindowKind(root);
        if (!FileManagerAdapterRegistry::supportsAsyncFallback(kind)) {
            return;
        }
        AsyncFallbackProbeService::instance().enqueue(root, kind, std::move(onResolved));
    } catch (...) {
    }
}

void shutdownActiveFolderDetector() noexcept {
    shutdownDirectoryOpusHelper();
    AsyncFallbackProbeService::instance().shutdown();
    StaFolderProbeService::instance().shutdown();
}

// ── 远程进程只读 PEB、扩展有界 UIA 与 L3 受控进程目录句柄探测实现 (Tools3000Core.dll 导出) ──

namespace rustyfiles_detail {

RemoteProcessHints queryRemoteProcessHintsSafe(DWORD pid) {
    RemoteProcessHints result{};
    if (pid == 0) return result;

    // 仅在 64 位原生宿主下对同位宽 64 位目标进程读取标准 PEB 结构（兼容 x64 与 ARM64）
    if constexpr (sizeof(void*) == 8) {
        using NtQueryInformationProcessFn = LONG(NTAPI*)(
            HANDLE ProcessHandle,
            ULONG ProcessInformationClass,
            PVOID ProcessInformation,
            ULONG ProcessInformationLength,
            PULONG ReturnLength);

        static const NtQueryInformationProcessFn pNtQuery = []() -> NtQueryInformationProcessFn {
            HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
            if (!ntdll) return nullptr;
            return reinterpret_cast<NtQueryInformationProcessFn>(
                GetProcAddress(ntdll, "NtQueryInformationProcess"));
        }();
        if (!pNtQuery) return result;

        HANDLE hProcess = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, FALSE, pid);
        if (!hProcess) return result;

        struct ScopedHandle {
            HANDLE h = nullptr;
            ~ScopedHandle() {
                if (h) CloseHandle(h);
            }
        } guard{hProcess};

        BOOL isWow64 = FALSE;
        if (IsWow64Process(hProcess, &isWow64) && isWow64) {
            return result;
        }

        struct ProcessBasicInfo64 {
            uint64_t exitStatus = 0;
            uint64_t pebBaseAddress = 0;
            uint64_t affinityMask = 0;
            uint64_t basePriority = 0;
            uint64_t uniqueProcessId = 0;
            uint64_t inheritedFromPid = 0;
        };
        ProcessBasicInfo64 pbi{};
        ULONG retLen = 0;
        constexpr ULONG kProcessBasicInformation = 0;
        if (pNtQuery(hProcess, kProcessBasicInformation, &pbi, sizeof(pbi), &retLen) < 0 ||
            pbi.pebBaseAddress == 0) {
            return result;
        }

        // 64 位 PEB 偏移 0x20 为 ProcessParameters 指针
        constexpr uintptr_t kPebProcessParametersOffset = 0x20u;
        uint64_t procParamsAddr = 0;
        SIZE_T bytesRead = 0;
        if (!ReadProcessMemory(
                hProcess,
                reinterpret_cast<LPCVOID>(static_cast<uintptr_t>(pbi.pebBaseAddress) + kPebProcessParametersOffset),
                &procParamsAddr,
                sizeof(procParamsAddr),
                &bytesRead) ||
            bytesRead != sizeof(procParamsAddr) || procParamsAddr == 0) {
            return result;
        }

        struct UnicodeString64 {
            uint16_t length = 0;
            uint16_t maximumLength = 0;
            uint32_t padding = 0;
            uint64_t buffer = 0;
        };
        constexpr uintptr_t kParamsCwdOffset = 0x38u;
        constexpr uintptr_t kParamsEnvOffset = 0x80u;

        UnicodeString64 cwdUs{};
        if (ReadProcessMemory(
                hProcess,
                reinterpret_cast<LPCVOID>(static_cast<uintptr_t>(procParamsAddr) + kParamsCwdOffset),
                &cwdUs,
                sizeof(cwdUs),
                &bytesRead) &&
            bytesRead == sizeof(cwdUs) &&
            cwdUs.buffer != 0 &&
            cwdUs.length >= 4 &&
            cwdUs.length <= kRustyFilesMaxRemoteCwdBytes &&
            (cwdUs.length % sizeof(wchar_t)) == 0) {
            std::wstring cwdBuf(cwdUs.length / sizeof(wchar_t), L'\0');
            if (ReadProcessMemory(
                    hProcess,
                    reinterpret_cast<LPCVOID>(static_cast<uintptr_t>(cwdUs.buffer)),
                    cwdBuf.data(),
                    cwdUs.length,
                    &bytesRead) &&
                bytesRead == cwdUs.length) {
                while (!cwdBuf.empty() && cwdBuf.back() == L'\0') cwdBuf.pop_back();
                result.cwdW = std::move(cwdBuf);
            }
        }

        uint64_t envAddr = 0;
        if (ReadProcessMemory(
                hProcess,
                reinterpret_cast<LPCVOID>(static_cast<uintptr_t>(procParamsAddr) + kParamsEnvOffset),
                &envAddr,
                sizeof(envAddr),
                &bytesRead) &&
            bytesRead == sizeof(envAddr) && envAddr != 0) {
            MEMORY_BASIC_INFORMATION mbi{};
            if (VirtualQueryEx(hProcess, reinterpret_cast<LPCVOID>(static_cast<uintptr_t>(envAddr)), &mbi, sizeof(mbi)) == sizeof(mbi) &&
                mbi.State == MEM_COMMIT) {
                const uintptr_t regionEnd = reinterpret_cast<uintptr_t>(mbi.BaseAddress) + mbi.RegionSize;
                const uintptr_t envStart = static_cast<uintptr_t>(envAddr);
                if (regionEnd > envStart) {
                    const size_t readableBytes = (std::min<size_t>)(regionEnd - envStart, kRustyFilesMaxRemoteEnvBytes);
                    const size_t wcharCap = readableBytes / sizeof(wchar_t);
                    if (wcharCap >= 4) {
                        std::wstring envBlock(wcharCap, L'\0');
                        if (ReadProcessMemory(
                                hProcess,
                                reinterpret_cast<LPCVOID>(envStart),
                                envBlock.data(),
                                wcharCap * sizeof(wchar_t),
                                &bytesRead) &&
                            bytesRead >= 4) {
                            const size_t actualChars = bytesRead / sizeof(wchar_t);
                            size_t pos = 0;
                            while (pos < actualChars) {
                                size_t nulPos = envBlock.find(L'\0', pos);
                                if (nulPos == std::wstring::npos || nulPos >= actualChars) break;
                                if (nulPos == pos) break;  // 双 NUL 结束环境块
                                const std::wstring_view entry(envBlock.data() + pos, nulPos - pos);
                                const size_t eqPos = entry.find(L'=');
                                if (eqPos != std::wstring_view::npos && eqPos > 0) {
                                    if (equalsIgnoreCaseW(entry.substr(0, eqPos), L"RUSTYFILES_CONFIG_DIR")) {
                                        result.configDirW = trimW(entry.substr(eqPos + 1));
                                        break;
                                    }
                                }
                                pos = nulPos + 1;
                            }
                        }
                    }
                }
            }
        }
    }  // if constexpr (sizeof(void*) == 8)

    return result;
}

}  // namespace rustyfiles_detail

std::wstring queryModernManagerFolderViaUiaBounded(
    HWND topHwnd,
    bool includeBreadcrumbControls,
    int maxElements,
    uint32_t uiaTimeoutMs,
    std::wstring_view titleFolderHint) {
    if (!topHwnd || !IsWindow(topHwnd)) return {};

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
        (void)uia2->put_ConnectionTimeout(uiaTimeoutMs);
        (void)uia2->put_TransactionTimeout(uiaTimeoutMs);
    }

    ComPtr<IUIAutomationElement> root;
    if (FAILED(uia->ElementFromHandle(topHwnd, &root)) || !root) {
        return {};
    }

    ComPtr<IUIAutomationCondition> cond = createControlTypeCondition(uia.Get(), UIA_EditControlTypeId);
    cond = combineOrCondition(uia.Get(), cond, createControlTypeCondition(uia.Get(), UIA_ComboBoxControlTypeId));
    if (includeBreadcrumbControls) {
        cond = combineOrCondition(uia.Get(), cond, createControlTypeCondition(uia.Get(), UIA_TextControlTypeId));
        cond = combineOrCondition(uia.Get(), cond, createControlTypeCondition(uia.Get(), UIA_ButtonControlTypeId));
    }
    if (!cond) return {};

    ComPtr<IUIAutomationElementArray> matched;
    if (FAILED(root->FindAll(TreeScope_Descendants, cond.Get(), &matched)) || !matched) {
        return {};
    }

    int count = 0;
    matched->get_Length(&count);
    const int capped = (std::min)(count, (std::max)(maxElements, 1));
    const auto deadline = std::chrono::steady_clock::now() +
        std::chrono::milliseconds(uiaTimeoutMs + 35u);

    std::vector<std::wstring> breadcrumbTokens;
    std::wstring driveRootFallback;
    if (includeBreadcrumbControls) {
        breadcrumbTokens.reserve(static_cast<size_t>(capped));
    }

    for (int i = 0; i < capped; ++i) {
        if (std::chrono::steady_clock::now() >= deadline) {
            break;
        }
        ComPtr<IUIAutomationElement> elem;
        if (FAILED(matched->GetElement(i, &elem)) || !elem) continue;

        auto inspectText = [&](std::wstring_view rawText) -> std::wstring {
            if (rawText.empty()) return {};
            const std::wstring dir = extractFullDirectoryPathFromTitleW(rawText, /*verifyExists=*/true);
            if (!dir.empty()) {
                if (!includeBreadcrumbControls || !isDriveRootOnlyW(dir)) {
                    return dir;
                }
                if (driveRootFallback.empty()) {
                    driveRootFallback = dir;
                }
            }
            if (includeBreadcrumbControls && rawText.size() <= 240u) {
                const std::wstring trimmed = rustyfiles_detail::trimW(rawText);
                if (!trimmed.empty()) {
                    breadcrumbTokens.push_back(trimmed);
                }
            }
            return {};
        };

        std::vector<std::wstring> elemTexts;
        collectUniqueUiaElementTexts(elem.Get(), elemTexts);
        for (const auto& txt : elemTexts) {
            const std::wstring hit = inspectText(txt);
            if (!hit.empty()) return hit;
        }
    }

    if (includeBreadcrumbControls && !breadcrumbTokens.empty()) {
        const std::wstring assembled = assembleBreadcrumbDirectoryPathW(
            breadcrumbTokens,
            [](std::wstring_view p) { return isDirectoryValidFast(std::wstring(p)); },
            titleFolderHint);
        if (!assembled.empty()) {
            return assembled;
        }
    }
    return driveRootFallback;
}

namespace {

bool isEqualOrSubpathIgnoreCaseW(
    std::wstring_view candidateNorm,
    std::wstring_view rootRaw) {
    const std::wstring root = normalizeRustyFilesDirectoryW(rootRaw);
    if (candidateNorm.empty() || root.empty()) return false;
    if (rustyfiles_detail::equalsIgnoreCaseW(candidateNorm, root)) return true;
    if (candidateNorm.size() <= root.size()) return false;
    if (!rustyfiles_detail::equalsIgnoreCaseW(candidateNorm.substr(0, root.size()), root)) return false;
    if (root.back() == L'\\') return true;
    return candidateNorm[root.size()] == L'\\';
}

bool containsBlockedNoiseSegmentW(std::wstring_view normalizedDir) noexcept {
    static constexpr std::wstring_view kBlockedSegments[] = {
        L"$recycle.bin",
        L"system volume information",
        L"config.msi",
        L"msocache",
        L"recovery",
        L"perflogs",
        L"winsxs",
        L"appdata",
        L"programdata",
        L"program files",
        L"program files (x86)"
    };
    size_t pos = 0;
    while (pos < normalizedDir.size()) {
        size_t sep = normalizedDir.find(L'\\', pos);
        if (sep == std::wstring_view::npos) sep = normalizedDir.size();
        const std::wstring_view seg = normalizedDir.substr(pos, sep - pos);
        if (!seg.empty()) {
            for (const auto& blocked : kBlockedSegments) {
                if (rustyfiles_detail::equalsIgnoreCaseW(seg, blocked)) {
                    return true;
                }
            }
        }
        pos = (sep < normalizedDir.size()) ? (sep + 1) : sep;
    }
    return false;
}

int computeNormalizedDirectoryDepthW(std::wstring_view normalizedDir) noexcept {
    if (normalizedDir.empty()) return -1;
    if (isDriveRootOnlyW(normalizedDir)) return 0;
    int depth = 0;
    size_t start = 0;
    if (normalizedDir.size() >= 3 && std::iswalpha(normalizedDir[0]) &&
        normalizedDir[1] == L':' && normalizedDir[2] == L'\\') {
        start = 3;
    } else if (normalizedDir.size() >= 2 && normalizedDir[0] == L'\\' && normalizedDir[1] == L'\\') {
        const size_t shareSep = normalizedDir.find(L'\\', 2);
        if (shareSep == std::wstring_view::npos) return 0;
        const size_t afterShare = normalizedDir.find(L'\\', shareSep + 1);
        if (afterShare == std::wstring_view::npos) return 0;
        start = afterShare + 1;
    }
    while (start < normalizedDir.size()) {
        const size_t sep = normalizedDir.find(L'\\', start);
        if (sep == std::wstring_view::npos) {
            if (start < normalizedDir.size()) ++depth;
            break;
        }
        if (sep > start) ++depth;
        start = sep + 1;
    }
    return depth;
}

struct ScopedWinHandle {
    HANDLE h = nullptr;
    ScopedWinHandle() noexcept = default;
    explicit ScopedWinHandle(HANDLE handle) noexcept : h(handle) {}
    ~ScopedWinHandle() { reset(); }
    ScopedWinHandle(const ScopedWinHandle&) = delete;
    ScopedWinHandle& operator=(const ScopedWinHandle&) = delete;
    void reset(HANDLE next = nullptr) noexcept {
        if (h && h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
        }
        h = next;
    }
    HANDLE get() const noexcept { return h; }
    bool valid() const noexcept { return h != nullptr && h != INVALID_HANDLE_VALUE; }
};

}  // namespace

bool isNoiseDirectoryForHandleProbeW(
    std::wstring_view rawPath,
    const ProcessDirHandleFilterContext& ctx) {
    const std::wstring norm = normalizeRustyFilesDirectoryW(rawPath);
    if (norm.empty()) return true;

    // 1. 过滤应用自身安装目录、Windows、Program Files、ProgramData、AppData、Temp 及其全部子树
    if (isEqualOrSubpathIgnoreCaseW(norm, ctx.processExeDirW)) return true;
    if (isEqualOrSubpathIgnoreCaseW(norm, ctx.windowsDirW)) return true;
    if (isEqualOrSubpathIgnoreCaseW(norm, ctx.programFilesDirW)) return true;
    if (isEqualOrSubpathIgnoreCaseW(norm, ctx.programFilesX86DirW)) return true;
    if (isEqualOrSubpathIgnoreCaseW(norm, ctx.programDataDirW)) return true;
    if (isEqualOrSubpathIgnoreCaseW(norm, ctx.appDataDirW)) return true;
    if (isEqualOrSubpathIgnoreCaseW(norm, ctx.localAppDataDirW)) return true;
    if (isEqualOrSubpathIgnoreCaseW(norm, ctx.tempDirW)) return true;

    // 2. 精确过滤用户根目录自身（如 C:\Users\alice），保留其下的真实工作子目录
    const std::wstring userProfileNorm = normalizeRustyFilesDirectoryW(ctx.userProfileDirW);
    if (!userProfileNorm.empty()) {
        if (rustyfiles_detail::equalsIgnoreCaseW(norm, userProfileNorm)) {
            return true;
        }
        const std::wstring userAppData = userProfileNorm + L"\\AppData";
        if (isEqualOrSubpathIgnoreCaseW(norm, userAppData)) {
            return true;
        }
    }

    // 3. 过滤系统盘根目录自身（如 C:\）
    const std::wstring winNorm = normalizeRustyFilesDirectoryW(ctx.windowsDirW);
    if (winNorm.size() >= 3 && std::iswalpha(winNorm[0]) && winNorm[1] == L':' && isDriveRootOnlyW(norm)) {
        if (rustyfiles_detail::toLowerAsciiW(norm[0]) == rustyfiles_detail::toLowerAsciiW(winNorm[0])) {
            return true;
        }
    }

    // 4. 过滤系统保留卷目录与常见噪声分段
    if (containsBlockedNoiseSegmentW(norm)) {
        return true;
    }

    return false;
}

std::wstring selectBestDirectoryFromHandleCandidatesW(
    const std::vector<std::wstring>& rawCandidates,
    const ProcessDirHandleFilterContext& ctx,
    std::wstring_view windowTitle) {
    if (rawCandidates.empty()) return {};

    struct CandidateScore {
        std::wstring pathW;
        bool titleMatched = false;
        int depth = 0;
        size_t recencyIndex = 0;
    };

    const auto titleHints = extractFolderNameHintsFromTitleW(windowTitle);
    std::vector<CandidateScore> filtered;
    filtered.reserve(rawCandidates.size());

    for (size_t i = 0; i < rawCandidates.size(); ++i) {
        const std::wstring norm = normalizeRustyFilesDirectoryW(rawCandidates[i]);
        if (norm.empty() || isNoiseDirectoryForHandleProbeW(norm, ctx)) {
            continue;
        }

        bool updatedExisting = false;
        for (auto& existing : filtered) {
            if (rustyfiles_detail::equalsIgnoreCaseW(existing.pathW, norm)) {
                existing.recencyIndex = i;
                updatedExisting = true;
                break;
            }
        }
        if (updatedExisting) continue;

        bool matchedTitle = false;
        for (const auto& hint : titleHints) {
            if (doesFolderPathMatchTitleHintW(norm, hint)) {
                matchedTitle = true;
                break;
            }
        }
        filtered.push_back(CandidateScore{
            norm,
            matchedTitle,
            computeNormalizedDirectoryDepthW(norm),
            i
        });
    }

    if (filtered.empty()) return {};

    auto bestIt = std::max_element(filtered.begin(), filtered.end(), [](const CandidateScore& a, const CandidateScore& b) {
        if (a.titleMatched != b.titleMatched) return !a.titleMatched && b.titleMatched;
        if (a.depth != b.depth) return a.depth < b.depth;
        return a.recencyIndex < b.recencyIndex;
    });
    return bestIt->pathW;
}

ProcessDirHandleFilterContext buildDefaultProcessDirHandleFilterContextW(HWND topHwnd) {
    ProcessDirHandleFilterContext ctx{};
    if (topHwnd && IsWindow(topHwnd)) {
        const std::wstring exePath = WinUtils::getProcessPathFromWindow(topHwnd);
        const size_t sep = exePath.find_last_of(L"\\/");
        if (sep != std::wstring::npos) {
            ctx.processExeDirW = exePath.substr(0, sep);
        }
    }

    wchar_t winDirBuf[MAX_PATH]{};
    const UINT winLen = GetWindowsDirectoryW(winDirBuf, static_cast<UINT>(std::size(winDirBuf)));
    if (winLen > 0 && winLen < std::size(winDirBuf)) {
        ctx.windowsDirW.assign(winDirBuf, winLen);
    }

    ctx.programFilesDirW = rustyfiles_detail::getKnownFolderPathW(FOLDERID_ProgramFiles, L"ProgramFiles");
    ctx.programFilesX86DirW = rustyfiles_detail::getKnownFolderPathW(FOLDERID_ProgramFilesX86, L"ProgramFiles(x86)");
    ctx.programDataDirW = rustyfiles_detail::getKnownFolderPathW(FOLDERID_ProgramData, L"ProgramData");
    ctx.userProfileDirW = rustyfiles_detail::getKnownFolderPathW(FOLDERID_Profile, L"USERPROFILE");
    ctx.appDataDirW = rustyfiles_detail::getKnownFolderPathW(FOLDERID_RoamingAppData, L"APPDATA");
    ctx.localAppDataDirW = rustyfiles_detail::getKnownFolderPathW(FOLDERID_LocalAppData, L"LOCALAPPDATA");

    wchar_t tempBuf[MAX_PATH + 2]{};
    const DWORD tempLen = GetTempPathW(static_cast<DWORD>(std::size(tempBuf)), tempBuf);
    if (tempLen > 0 && tempLen < std::size(tempBuf)) {
        ctx.tempDirW.assign(tempBuf, tempLen);
    }
    return ctx;
}

std::wstring queryProcessDirectoryHandleFallbackW(
    HWND topHwnd,
    std::wstring_view windowTitle) {
    if (!topHwnd || !IsWindow(topHwnd)) return {};

    DWORD targetPid = 0;
    GetWindowThreadProcessId(topHwnd, &targetPid);
    if (targetPid == 0 || targetPid == GetCurrentProcessId()) {
        return {};
    }

    using NtQuerySystemInformationFn = LONG(NTAPI*)(
        ULONG SystemInformationClass,
        PVOID SystemInformation,
        ULONG SystemInformationLength,
        PULONG ReturnLength);

    static const NtQuerySystemInformationFn pNtQuerySystemInformation = []() -> NtQuerySystemInformationFn {
        HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
        if (!ntdll) return nullptr;
        return reinterpret_cast<NtQuerySystemInformationFn>(
            GetProcAddress(ntdll, "NtQuerySystemInformation"));
    }();
    if (!pNtQuerySystemInformation) return {};

    const auto startTime = std::chrono::steady_clock::now();
    const auto deadline = startTime + std::chrono::milliseconds(kRustyFilesDirHandleProbeBudgetMs);

    ScopedWinHandle targetProc(OpenProcess(PROCESS_DUP_HANDLE, FALSE, targetPid));
    if (!targetProc.valid()) {
        return {};  // 降权容错：目标进程提权或受保护时静默返回空
    }

    wchar_t winDirBuf[MAX_PATH]{};
    const UINT winLen = GetWindowsDirectoryW(winDirBuf, static_cast<UINT>(std::size(winDirBuf)));
    if (winLen == 0 || winLen >= std::size(winDirBuf)) return {};
    ScopedWinHandle sentinelDir(CreateFileW(
        winDirBuf,
        0,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS,
        nullptr));
    if (!sentinelDir.valid()) return {};

    struct SystemHandleTableEntryInfoEx {
        PVOID Object;
        ULONG_PTR UniqueProcessId;
        ULONG_PTR HandleValue;
        ULONG GrantedAccess;
        USHORT CreatorBackTraceIndex;
        USHORT ObjectTypeIndex;
        ULONG HandleAttributes;
        ULONG Reserved;
    };
    struct SystemHandleInformationExHeader {
        ULONG_PTR NumberOfHandles;
        ULONG_PTR Reserved;
        SystemHandleTableEntryInfoEx Handles[1];
    };

    constexpr ULONG kSystemExtendedHandleInformation = 64u;
    constexpr LONG kStatusInfoLengthMismatch = static_cast<LONG>(0xC0000004u);

    std::vector<uint8_t> buffer;
    size_t bufSize = kRustyFilesInitialHandleInfoBytes;
    LONG status = kStatusInfoLengthMismatch;
    for (int attempt = 0; attempt < kRustyFilesMaxHandleQueryRetries; ++attempt) {
        if (std::chrono::steady_clock::now() >= deadline) {
            return {};
        }
        buffer.resize(bufSize);
        ULONG retLen = 0;
        status = pNtQuerySystemInformation(
            kSystemExtendedHandleInformation,
            buffer.data(),
            static_cast<ULONG>(buffer.size()),
            &retLen);
        if (status >= 0) {
            break;
        }
        if (status != kStatusInfoLengthMismatch) {
            return {};
        }
        const size_t nextSize = (retLen > bufSize)
            ? static_cast<size_t>(retLen) + 65536u
            : bufSize * 2u;
        if (nextSize > kRustyFilesMaxHandleInfoBytes) {
            return {};
        }
        bufSize = nextSize;
    }
    if (status < 0 || buffer.size() < sizeof(SystemHandleInformationExHeader)) {
        return {};
    }

    const auto* info = reinterpret_cast<const SystemHandleInformationExHeader*>(buffer.data());
    const size_t maxEntriesByBuf =
        (buffer.size() - offsetof(SystemHandleInformationExHeader, Handles)) /
        sizeof(SystemHandleTableEntryInfoEx);
    const size_t totalHandles = (std::min)(static_cast<size_t>(info->NumberOfHandles), maxEntriesByBuf);

    const ULONG_PTR selfPid = static_cast<ULONG_PTR>(GetCurrentProcessId());
    const ULONG_PTR sentinelVal = reinterpret_cast<ULONG_PTR>(sentinelDir.get());
    const ULONG_PTR targetPidKey = static_cast<ULONG_PTR>(targetPid);

    bool foundFileTypeIndex = false;
    USHORT fileObjectTypeIndex = 0;
    std::vector<std::pair<ULONG_PTR, USHORT>> targetHandles;
    targetHandles.reserve(128);

    for (size_t i = 0; i < totalHandles; ++i) {
        const auto& entry = info->Handles[i];
        if (!foundFileTypeIndex &&
            entry.UniqueProcessId == selfPid &&
            entry.HandleValue == sentinelVal) {
            fileObjectTypeIndex = entry.ObjectTypeIndex;
            foundFileTypeIndex = true;
        } else if (entry.UniqueProcessId == targetPidKey) {
            if (targetHandles.size() < kRustyFilesMaxTargetPidCollectedHandles) {
                targetHandles.emplace_back(entry.HandleValue, entry.ObjectTypeIndex);
            }
        }
    }
    sentinelDir.reset();

    if (!foundFileTypeIndex || targetHandles.empty()) {
        return {};
    }

    std::vector<std::wstring> rawDirCandidates;
    rawDirCandidates.reserve(16);
    wchar_t pathBuf[1024]{};
    size_t inspectedCount = 0;

    for (const auto& [handleVal, typeIdx] : targetHandles) {
        if (typeIdx != fileObjectTypeIndex) {
            continue;
        }
        if (inspectedCount >= kRustyFilesMaxDirHandleInspectCount ||
            std::chrono::steady_clock::now() >= deadline) {
            break;
        }
        ++inspectedCount;

        HANDLE rawDup = nullptr;
        if (!DuplicateHandle(
                targetProc.get(),
                reinterpret_cast<HANDLE>(handleVal),
                GetCurrentProcess(),
                &rawDup,
                0,
                FALSE,
                DUPLICATE_SAME_ACCESS) ||
            !rawDup) {
            continue;
        }
        ScopedWinHandle dup(rawDup);

        // 防内核死锁红线：仅允许对 FILE_TYPE_DISK 句柄查询路径，严禁触碰 Pipe/Socket/Char 句柄！
        if (GetFileType(dup.get()) != FILE_TYPE_DISK) {
            continue;
        }

        BY_HANDLE_FILE_INFORMATION bhfi{};
        if (!GetFileInformationByHandle(dup.get(), &bhfi) ||
            (bhfi.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0) {
            continue;
        }

        const DWORD pathLen = GetFinalPathNameByHandleW(
            dup.get(),
            pathBuf,
            static_cast<DWORD>(std::size(pathBuf)),
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
        if (pathLen > 0 && pathLen < std::size(pathBuf)) {
            rawDirCandidates.emplace_back(pathBuf, pathLen);
        }
    }

    if (rawDirCandidates.empty()) {
        return {};
    }

    const ProcessDirHandleFilterContext filterCtx = buildDefaultProcessDirHandleFilterContextW(topHwnd);
    return selectBestDirectoryFromHandleCandidatesW(rawDirCandidates, filterCtx, windowTitle);
}

namespace {

bool isInlineBreadcrumbArrowCharW(wchar_t ch) noexcept {
    return ch == L'>' || ch == L'\u203A' || ch == L'\u00BB' ||
           ch == L'\u2192' || ch == L'\u25B8' || ch == L'\u25B6' ||
           ch == L'\u25BE' || ch == L'\u25BC';
}

bool isBreadcrumbNoiseOrSeparatorTokenW(std::wstring_view tok) noexcept {
    if (rustyfiles_detail::isSeparatorOnlyBreadcrumbToken(tok)) {
        return true;
    }
    for (wchar_t ch : tok) {
        if (std::iswspace(ch) || isInlineBreadcrumbArrowCharW(ch) ||
            ch == L'\u2026' || ch == L'\u22EF' || ch == L'\\') {
            continue;
        }
        return false;
    }
    return true;
}

bool isManagerBrandTitleSegmentW(std::wstring_view seg, FileManagerKind kind) noexcept {
    const std::wstring_view trimmed = rustyfiles_detail::trimViewW(seg);
    if (trimmed.empty()) return true;
    if (kind == FileManagerKind::DirectoryOpus) {
        return equalsAsciiIgnoreCaseW(trimmed, L"Directory Opus") ||
               equalsAsciiIgnoreCaseW(trimmed, L"Directory Opus Pro") ||
               equalsAsciiIgnoreCaseW(trimmed, L"Directory Opus Light") ||
               equalsAsciiIgnoreCaseW(trimmed, L"DOpus");
    }
    if (const auto* desc = FileManagerAdapterRegistry::findDescriptor(kind)) {
        if (fm_registry_detail::equalsAsciiIgnoreCaseWA(trimmed, desc->displayName)) {
            return true;
        }
    }
    return false;
}

}  // namespace

std::wstring extractFolderHintFromManagerTitleW(
    std::wstring_view rawTitle,
    FileManagerKind kind) {
    const auto hints = extractFolderNameHintsFromTitleW(rawTitle);
    for (const auto& seg : hints) {
        if (!isManagerBrandTitleSegmentW(seg, kind)) {
            return seg;
        }
    }
    return {};
}

std::wstring assembleBreadcrumbDirectoryPathW(
    const std::vector<std::wstring>& rawTokens,
    const std::function<bool(std::wstring_view)>& existsFn,
    std::wstring_view titleFolderHint) {
    if (rawTokens.empty() || !existsFn) return {};

    // 1. 预处理：剥离 Bidi 字符并拆分内联箭头面包屑文本（如 "本地磁盘 (D:) > Work > Project"）
    std::vector<std::wstring> tokens;
    tokens.reserve(rawTokens.size() + 8);
    for (const auto& rawTok : rawTokens) {
        const std::wstring cleaned = rustyfiles_detail::trimW(rustyfiles_detail::stripBidiChars(rawTok));
        if (cleaned.empty()) continue;

        bool hasInlineArrow = false;
        for (wchar_t ch : cleaned) {
            if (isInlineBreadcrumbArrowCharW(ch)) {
                hasInlineArrow = true;
                break;
            }
        }
        if (!hasInlineArrow) {
            if (!isBreadcrumbNoiseOrSeparatorTokenW(cleaned)) {
                tokens.push_back(cleaned);
            }
            continue;
        }

        size_t segStart = 0;
        for (size_t i = 0; i <= cleaned.size(); ++i) {
            if (i == cleaned.size() || isInlineBreadcrumbArrowCharW(cleaned[i])) {
                const std::wstring part = rustyfiles_detail::trimW(
                    std::wstring_view(cleaned).substr(segStart, i - segStart));
                if (!part.empty() && !isBreadcrumbNoiseOrSeparatorTokenW(part)) {
                    tokens.push_back(part);
                }
                segStart = i + 1;
            }
        }
    }
    if (tokens.empty()) return {};

    // 2. 枚举每个盘符根 / UNC 根 / 完整折叠前缀作为起点，贪婪向后延伸并按标题提示与深度择优
    struct Candidate {
        std::wstring pathW;
        int depth = -1;
        bool matchesHint = false;
    };
    Candidate best{};

    auto considerCandidate = [&](const std::wstring& pathW) {
        if (pathW.empty()) return;
        const int depth = computeNormalizedDirectoryDepthW(pathW);
        if (depth < 0) return;
        const bool hintMatch = !titleFolderHint.empty() &&
                               doesFolderPathMatchTitleHintW(pathW, titleFolderHint);
        const bool better = best.pathW.empty() ||
            (hintMatch && !best.matchesHint) ||
            (hintMatch == best.matchesHint && depth > best.depth);
        if (better) {
            best = Candidate{pathW, depth, hintMatch};
        }
    };

    for (size_t i = 0; i < tokens.size(); ++i) {
        std::wstring basePath;
        size_t nextIdx = i + 1;

        // 起点 A：单片段自带完整路径或折叠前缀（如 "D:\Work" 后接 "Project"，或直接 "D:\Work\Project"）
        const std::wstring full = extractFullDirectoryPathFromTitleW(tokens[i], /*verifyExists=*/false);
        if (!full.empty() && existsFn(full)) {
            basePath = full;
        } else {
            // 起点 B：盘符根（如 "D:" / "D:\" / "本地磁盘 (D:)" / "Data (D:)"）或分段 UNC 根
            std::wstring root = rustyfiles_detail::extractDriveRootFromTokenW(tokens[i]);
            if (root.empty()) {
                const std::wstring& t0 = tokens[i];
                if (t0.size() >= 3 && t0[0] == L'\\' && t0[1] == L'\\' &&
                    t0.find(L'\\', 2) == std::wstring::npos && i + 1 < tokens.size()) {
                    const std::wstring& share = tokens[i + 1];
                    if (rustyfiles_detail::isSafePathSegmentName(share)) {
                        root = t0 + L"\\" + share;
                        nextIdx = i + 2;
                    }
                }
            }
            if (!root.empty()) {
                const std::wstring normRoot = normalizeRustyFilesDirectoryW(root);
                if (!normRoot.empty() && existsFn(normRoot)) {
                    basePath = normRoot;
                }
            }
        }
        if (basePath.empty()) continue;

        std::wstring current = basePath;
        considerCandidate(current);
        bool skippedMirrorOnce = false;
        for (size_t j = nextIdx; j < tokens.size(); ++j) {
            const std::wstring& tok = tokens[j];
            if (isBreadcrumbNoiseOrSeparatorTokenW(tok)) {
                continue;
            }
            if (!rustyfiles_detail::isSafePathSegmentName(tok)) {
                break;
            }
            std::wstring nextPath = current;
            if (nextPath.back() != L'\\') nextPath.push_back(L'\\');
            nextPath.append(tok);
            if (existsFn(nextPath)) {
                current = std::move(nextPath);
                considerCandidate(current);
                skippedMirrorOnce = false;
                continue;
            }
            // 容错：若 UIA 容器与其内部文本子节点重复暴露了当前末级目录名（且磁盘上无同名嵌套子目录），允许跳过 1 次继续向后拼接
            const std::wstring curLeaf = extractLastPathComponentW(current);
            if (!skippedMirrorOnce && !curLeaf.empty() && !isDriveRootOnlyW(current) &&
                rustyfiles_detail::equalsIgnoreCaseW(tok, curLeaf)) {
                skippedMirrorOnce = true;
                continue;
            }
            break;
        }
    }

    return best.pathW;
}

}  // namespace tools3000::core
