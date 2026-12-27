// ─────────────────────────────────────────────────────────────────────────────
// QuickLookSelectionProvider.cpp — 空格快速预览多管理器/桌面策略分发引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/QuickLookDialogPolicy.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/utils/ArkeIntegrationClient.h"
#include "core/utils/DirectoryOpusHelper.h"
#include "core/utils/XyplorerIntegrationClient.h"
#include "core/utils/WinUtils.h"
#include "core/utils/WindowContextResolver.h"

#include <windows.h>
#include <commctrl.h>
#include <exdisp.h>
#include <shlobj.h>
#include <uiautomation.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <cwctype>
#include <filesystem>

using Microsoft::WRL::ComPtr;

namespace tools3000::core {

namespace {

constexpr const char* kCfgAdapterTc = "/quickLook/adapters/totalCommander";
constexpr const char* kCfgAdapterCoodesker = "/quickLook/adapters/coodesker";
constexpr const char* kCfgAdapterOneCommander = "/quickLook/adapters/oneCommander";
constexpr const char* kCfgAdapterArke = "/quickLook/adapters/arke";
constexpr const char* kCfgAdapterDirectoryOpus = "/quickLook/adapters/directoryOpus";
constexpr const char* kCfgAdapterDesktop360 = "/quickLook/adapters/desktop360";
constexpr const char* kCfgAdapterFileDialog = "/quickLook/adapters/fileDialog";
constexpr const char* kCfgAdapterXyplorer = "/quickLook/adapters/xyplorer";

struct ScopedStaComGuard {
    HRESULT hr = E_FAIL;
    ScopedStaComGuard() noexcept
        : hr(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)) {}
    ~ScopedStaComGuard() noexcept {
        if (SUCCEEDED(hr)) {
            CoUninitialize();
        }
    }
    ScopedStaComGuard(const ScopedStaComGuard&) = delete;
    ScopedStaComGuard& operator=(const ScopedStaComGuard&) = delete;
};

std::wstring toLowerW(std::wstring_view sv) {
    std::wstring out(sv);
    std::transform(out.begin(), out.end(), out.begin(),
                   [](wchar_t ch) { return static_cast<wchar_t>(std::towlower(ch)); });
    return out;
}

bool containsInsensitiveW(std::wstring_view hay, std::wstring_view needle) noexcept {
    if (needle.empty() || hay.size() < needle.size()) return false;
    for (size_t i = 0; i + needle.size() <= hay.size(); ++i) {
        bool match = true;
        for (size_t j = 0; j < needle.size(); ++j) {
            if (std::towlower(hay[i + j]) != std::towlower(needle[j])) {
                match = false;
                break;
            }
        }
        if (match) return true;
    }
    return false;
}

std::wstring getClassNameW(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return {};
    wchar_t buf[128]{};
    const int len = GetClassNameW(hwnd, buf, static_cast<int>(std::size(buf)));
    return len > 0 ? std::wstring(buf, static_cast<size_t>(len)) : std::wstring{};
}

/// 轻量进程名获取（单槽位缓存最近 PID，保证 1000Hz 钩子热路径零重复 OpenProcess）
std::wstring getProcessNameLowerFast(HWND hwnd) noexcept {
    if (!hwnd) return {};
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == 0) return {};

    static std::mutex s_cacheMutex;
    static DWORD s_cachedPid = 0;
    static std::wstring s_cachedLower;
    {
        std::lock_guard lock(s_cacheMutex);
        if (s_cachedPid == pid) {
            return s_cachedLower;
        }
    }

    std::wstring result;
    HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (proc) {
        wchar_t pathBuf[MAX_PATH * 2]{};
        DWORD sz = static_cast<DWORD>(std::size(pathBuf));
        if (QueryFullProcessImageNameW(proc, 0, pathBuf, &sz) && sz > 0) {
            std::wstring_view full(pathBuf, sz);
            const size_t slash = full.find_last_of(L"\\/");
            const std::wstring_view base = (slash != std::wstring_view::npos) ? full.substr(slash + 1) : full;
            result = toLowerW(base);
        }
        CloseHandle(proc);
    }

    {
        std::lock_guard lock(s_cacheMutex);
        s_cachedPid = pid;
        s_cachedLower = result;
    }
    return result;
}

bool pathExistsFast(const std::wstring& path) noexcept {
    if (path.empty()) return false;
    if (path.size() >= 4 && path[0] == L'\\' && path[1] == L'\\') {
        return true;
    }
    return GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES;
}

std::wstring getKnownFolderW(REFKNOWNFOLDERID id) {
    PWSTR raw = nullptr;
    if (SUCCEEDED(SHGetKnownFolderPath(id, 0, nullptr, &raw)) && raw) {
        std::wstring out(raw);
        CoTaskMemFree(raw);
        return out;
    }
    return {};
}

struct FocusedUiaSnapshot {
    std::wstring name;
    std::wstring helpText;
    std::wstring value;
    int controlType = 0;
    bool isEditableTextInput = false;
    std::vector<std::wstring> candidateLabels;
};

void pushUniqueLabel(std::vector<std::wstring>& out, const std::wstring& s) {
    if (s.empty() || out.size() >= 16) return;
    for (const auto& existing : out) {
        if (existing == s) return;
    }
    out.push_back(s);
}

std::wstring grabBstrAndFree(BSTR b) {
    if (!b) return {};
    std::wstring s(b);
    SysFreeString(b);
    return s;
}

void collectElementCandidateLabels(IUIAutomation* uia, IUIAutomationElement* elem, std::vector<std::wstring>& out) {
    if (!elem || out.size() >= 16) return;
    BSTR bHelp = nullptr;
    if (SUCCEEDED(elem->get_CurrentHelpText(&bHelp)) && bHelp) {
        pushUniqueLabel(out, grabBstrAndFree(bHelp));
    }
    ComPtr<IUIAutomationValuePattern> valPat;
    if (SUCCEEDED(elem->GetCurrentPatternAs(UIA_ValuePatternId, IID_PPV_ARGS(&valPat))) && valPat) {
        BSTR bVal = nullptr;
        if (SUCCEEDED(valPat->get_CurrentValue(&bVal)) && bVal) {
            pushUniqueLabel(out, grabBstrAndFree(bVal));
        }
    }
    BSTR bName = nullptr;
    if (SUCCEEDED(elem->get_CurrentName(&bName)) && bName) {
        pushUniqueLabel(out, grabBstrAndFree(bName));
    }
    if (!uia || out.size() >= 16) return;

    VARIANT varText;
    VariantInit(&varText);
    varText.vt = VT_I4;
    varText.lVal = UIA_TextControlTypeId;
    ComPtr<IUIAutomationCondition> textCond;
    if (SUCCEEDED(uia->CreatePropertyCondition(UIA_ControlTypePropertyId, varText, &textCond)) && textCond) {
        ComPtr<IUIAutomationElementArray> texts;
        if (SUCCEEDED(elem->FindAll(TreeScope_Subtree, textCond.Get(), &texts)) && texts) {
            int count = 0;
            texts->get_Length(&count);
            const int capped = (std::min)(count, 8);
            for (int i = 0; i < capped && out.size() < 16; ++i) {
                ComPtr<IUIAutomationElement> child;
                if (FAILED(texts->GetElement(i, &child)) || !child) continue;
                BSTR bChildName = nullptr;
                if (SUCCEEDED(child->get_CurrentName(&bChildName)) && bChildName) {
                    pushUniqueLabel(out, grabBstrAndFree(bChildName));
                }
            }
        }
    }
}

/// 仅查询当前唯一 UIA 焦点元素及其浅层容器/选中项（零全树遍历，典型耗时 < 3ms）
FocusedUiaSnapshot queryFocusedUiaElementSnapshot(bool expandItemCandidates = false) {
    FocusedUiaSnapshot snap{};
    ScopedStaComGuard com;
    ComPtr<IUIAutomation> uia;
    if (FAILED(CoCreateInstance(CLSID_CUIAutomation, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&uia))) || !uia) {
        return snap;
    }
    ComPtr<IUIAutomationElement> focused;
    if (FAILED(uia->GetFocusedElement(&focused)) || !focused) {
        return snap;
    }

    CONTROLTYPEID ct = 0;
    if (SUCCEEDED(focused->get_CurrentControlType(&ct))) {
        snap.controlType = static_cast<int>(ct);
    }

    bool hasEditableValue = false;
    ComPtr<IUIAutomationValuePattern> valPat;
    if (SUCCEEDED(focused->GetCurrentPatternAs(UIA_ValuePatternId, IID_PPV_ARGS(&valPat))) && valPat) {
        BOOL isReadOnly = TRUE;
        if (SUCCEEDED(valPat->get_CurrentIsReadOnly(&isReadOnly)) && isReadOnly == FALSE) {
            hasEditableValue = true;
        }
        BSTR bVal = nullptr;
        if (SUCCEEDED(valPat->get_CurrentValue(&bVal)) && bVal) {
            snap.value = grabBstrAndFree(bVal);
        }
    }
    snap.isEditableTextInput = QuickLookSelectionRegistry::isUiaTextInputControl(snap.controlType, hasEditableValue);

    BSTR bName = nullptr;
    if (SUCCEEDED(focused->get_CurrentName(&bName)) && bName) {
        snap.name = grabBstrAndFree(bName);
    }
    BSTR bHelp = nullptr;
    if (SUCCEEDED(focused->get_CurrentHelpText(&bHelp)) && bHelp) {
        snap.helpText = grabBstrAndFree(bHelp);
    }

    if (!expandItemCandidates || snap.isEditableTextInput) {
        return snap;
    }

    pushUniqueLabel(snap.candidateLabels, snap.helpText);
    pushUniqueLabel(snap.candidateLabels, snap.value);
    pushUniqueLabel(snap.candidateLabels, snap.name);

    // 1. 若焦点是 ListItem / DataItem / TreeItem 或其内部 DataGridCell，提取当前节点与向上 2 层父项的浅层文本子元素
    collectElementCandidateLabels(uia.Get(), focused.Get(), snap.candidateLabels);

    ComPtr<IUIAutomationTreeWalker> walker;
    if (SUCCEEDED(uia->get_ControlViewWalker(&walker)) && walker) {
        ComPtr<IUIAutomationElement> cur = focused;
        for (int depth = 0; depth < 2 && cur; ++depth) {
            ComPtr<IUIAutomationElement> parent;
            if (FAILED(walker->GetParentElement(cur.Get(), &parent)) || !parent) break;
            CONTROLTYPEID parentCt = 0;
            if (SUCCEEDED(parent->get_CurrentControlType(&parentCt)) &&
                (parentCt == UIA_ListItemControlTypeId ||
                 parentCt == UIA_DataItemControlTypeId ||
                 parentCt == UIA_TreeItemControlTypeId)) {
                collectElementCandidateLabels(uia.Get(), parent.Get(), snap.candidateLabels);
                break;
            }
            cur = parent;
        }
    }

    // 2. 若焦点停在 List / DataGrid / Tree 容器本身，尝试通过 SelectionPattern 取出当前选中首项
    ComPtr<IUIAutomationSelectionPattern> selPat;
    if (SUCCEEDED(focused->GetCurrentPatternAs(UIA_SelectionPatternId, IID_PPV_ARGS(&selPat))) && selPat) {
        ComPtr<IUIAutomationElementArray> selItems;
        if (SUCCEEDED(selPat->GetCurrentSelection(&selItems)) && selItems) {
            int selCount = 0;
            selItems->get_Length(&selCount);
            if (selCount > 0) {
                ComPtr<IUIAutomationElement> firstSel;
                if (SUCCEEDED(selItems->GetElement(0, &firstSel)) && firstSel) {
                    collectElementCandidateLabels(uia.Get(), firstSel.Get(), snap.candidateLabels);
                }
            }
        }
    }
    return snap;
}

std::optional<std::wstring> extractExistingFilePathFromRawText(std::wstring_view text) {
    if (text.empty()) return std::nullopt;
    std::wstring s(text);
    // 清理引号和前后空白
    while (!s.empty() && std::iswspace(s.front())) s.erase(s.begin());
    while (!s.empty() && std::iswspace(s.back())) s.pop_back();
    if (s.size() >= 2 && s.front() == L'"' && s.back() == L'"') {
        s = s.substr(1, s.size() - 2);
    }
    if (s.size() >= 3 && std::iswalpha(s[0]) && s[1] == L':' && (s[2] == L'\\' || s[2] == L'/')) {
        for (auto& ch : s) {
            if (ch == L'/') ch = L'\\';
        }
        if (pathExistsFast(s)) {
            return s;
        }
    }
    if (s.size() >= 5 && s[0] == L'\\' && s[1] == L'\\' && s[2] != L'\\') {
        return s;
    }
    return std::nullopt;
}

std::optional<std::wstring> matchedPathOrNull(QuickLookResolveResult res) {
    if (res.status == QuickLookResolveStatus::MatchedFile && !res.filePath.empty()) {
        return res.filePath;
    }
    return std::nullopt;
}

std::optional<std::wstring> resolveFromUiaCandidateLabels(
    const FocusedUiaSnapshot& uia,
    const std::vector<std::wstring>& dirs) {
    for (const auto& raw : uia.candidateLabels) {
        if (auto direct = extractExistingFilePathFromRawText(raw); direct.has_value()) {
            return direct;
        }
    }
    if (dirs.empty()) return std::nullopt;
    for (const auto& raw : uia.candidateLabels) {
        const std::wstring itemName = QuickLookSelectionRegistry::parseOneCommanderItemName(raw);
        if (itemName.empty()) continue;
        if (auto hit = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(itemName, dirs);
            hit.has_value()) {
            return hit;
        }
    }
    return std::nullopt;
}

std::wstring readListBoxFocusedTextBounded(HWND listBoxHwnd) {
    if (!listBoxHwnd || !IsWindow(listBoxHwnd)) return {};
    // 纯自绘且无 LBS_HASSTRINGS 的 ListBox 在 LB_GETTEXT 时写入的是 4/8 字节指针而非文本，必须过滤
    const LONG_PTR style = GetWindowLongPtrW(listBoxHwnd, GWL_STYLE);
    const bool isOwnerDraw = (style & (LBS_OWNERDRAWFIXED | LBS_OWNERDRAWVARIABLE)) != 0;
    if (isOwnerDraw && (style & LBS_HASSTRINGS) == 0) {
        return {};
    }
    DWORD_PTR curSelRes = 0;
    if (!SendMessageTimeoutW(listBoxHwnd, LB_GETCURSEL, 0, 0,
                             SMTO_ABORTIFHUNG | SMTO_BLOCK, 60, &curSelRes)) {
        return {};
    }
    const LRESULT idx = static_cast<LRESULT>(curSelRes);
    if (idx < 0) return {};

    DWORD_PTR textLenRes = 0;
    if (!SendMessageTimeoutW(listBoxHwnd, LB_GETTEXTLEN, static_cast<WPARAM>(idx), 0,
                             SMTO_ABORTIFHUNG | SMTO_BLOCK, 60, &textLenRes)) {
        return {};
    }
    const LRESULT textLen = static_cast<LRESULT>(textLenRes);
    if (textLen <= 0 || textLen > 4096) return {};

    std::wstring buf(static_cast<size_t>(textLen) + 2, L'\0');
    DWORD_PTR copied = 0;
    if (!SendMessageTimeoutW(listBoxHwnd, LB_GETTEXT, static_cast<WPARAM>(idx),
                             reinterpret_cast<LPARAM>(buf.data()),
                             SMTO_ABORTIFHUNG | SMTO_BLOCK, 60, &copied)) {
        return {};
    }
    buf.resize(wcsnlen(buf.c_str(), buf.size()));
    return buf;
}

bool equalsInsensitiveW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) {
            return false;
        }
    }
    return true;
}

bool startsWithInsensitiveW(std::wstring_view hay, std::wstring_view prefix) noexcept {
    if (prefix.empty() || hay.size() < prefix.size()) return false;
    for (size_t i = 0; i < prefix.size(); ++i) {
        if (std::towlower(hay[i]) != std::towlower(prefix[i])) {
            return false;
        }
    }
    return true;
}

bool endsWithInsensitiveW(std::wstring_view hay, std::wstring_view suffix) noexcept {
    if (suffix.empty() || hay.size() < suffix.size()) return false;
    const size_t offset = hay.size() - suffix.size();
    for (size_t i = 0; i < suffix.size(); ++i) {
        if (std::towlower(hay[offset + i]) != std::towlower(suffix[i])) {
            return false;
        }
    }
    return true;
}

bool isDirectoryOpusNonListControlClass(std::wstring_view className) noexcept {
    if (className.empty()) return false;
    return QuickLookSelectionRegistry::isTextInputControlClass(className) ||
           tools3000::core::isDirectoryOpusPathControlClass(className) ||
           equalsInsensitiveW(className, L"dopus.tree") ||
           equalsInsensitiveW(className, L"dopus.metapane") ||
           equalsInsensitiveW(className, L"dopus.findfield") ||
           equalsInsensitiveW(className, L"dopus.searchfield") ||
           equalsInsensitiveW(className, L"dopus.fayt") ||
           equalsInsensitiveW(className, L"dopus.commandfield") ||
           startsWithInsensitiveW(className, L"dopus.inlinerename") ||
           equalsInsensitiveW(className, L"dopus.utilitypanel");
}

bool hasVisibleDirectEditChildFast(HWND parentHwnd) noexcept {
    if (!parentHwnd || !IsWindow(parentHwnd)) return false;
    for (HWND child = FindWindowExW(parentHwnd, nullptr, L"Edit", nullptr);
         child != nullptr;
         child = FindWindowExW(parentHwnd, child, L"Edit", nullptr)) {
        if (IsWindowVisible(child)) {
            return true;
        }
    }
    return false;
}

bool isHwndOrAncestorDesktop360Layer(HWND candidate, HWND stopRoot) noexcept {
    HWND cur = candidate;
    for (int depth = 0; depth < 6 && cur && IsWindow(cur); ++depth) {
        const std::wstring cls = getClassNameW(cur);
        const std::wstring proc = getProcessNameLowerFast(cur);
        if (QuickLookSelectionRegistry::isDesktop360Window(cls, proc)) {
            return true;
        }
        if (cur == stopRoot) break;
        cur = GetParent(cur);
    }
    return false;
}

std::wstring readTopWindowTitleFastW(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return {};
    wchar_t buf[512]{};
    const int len = GetWindowTextW(hwnd, buf, static_cast<int>(std::size(buf)));
    return len > 0 ? std::wstring(buf, static_cast<size_t>(len)) : std::wstring{};
}

bool isTargetProcess32Bit(HANDLE hProc) noexcept {
    if (!hProc) return false;
    using IsWow64Process2Fn = BOOL(WINAPI*)(HANDLE, USHORT*, USHORT*);
    static const auto s_isWow64Process2 = []() -> IsWow64Process2Fn {
        if (HMODULE k32 = GetModuleHandleW(L"kernel32.dll")) {
            return reinterpret_cast<IsWow64Process2Fn>(GetProcAddress(k32, "IsWow64Process2"));
        }
        return nullptr;
    }();
    if (s_isWow64Process2) {
        USHORT processMachine = IMAGE_FILE_MACHINE_UNKNOWN;
        USHORT nativeMachine = IMAGE_FILE_MACHINE_UNKNOWN;
        if (s_isWow64Process2(hProc, &processMachine, &nativeMachine)) {
            if (processMachine == IMAGE_FILE_MACHINE_I386 ||
                processMachine == IMAGE_FILE_MACHINE_ARM ||
                processMachine == IMAGE_FILE_MACHINE_ARMNT) {
                return true;
            }
            if (processMachine == IMAGE_FILE_MACHINE_AMD64 ||
                processMachine == IMAGE_FILE_MACHINE_ARM64) {
                return false;
            }
            // processMachine == UNKNOWN means native architecture; on 64-bit Windows that is 64-bit.
            return nativeMachine == IMAGE_FILE_MACHINE_I386 ||
                   nativeMachine == IMAGE_FILE_MACHINE_ARM ||
                   nativeMachine == IMAGE_FILE_MACHINE_ARMNT;
        }
    }
    BOOL isWow64 = FALSE;
    if (IsWow64Process(hProc, &isWow64)) {
        return isWow64 != FALSE;
    }
    return false;
}

#pragma pack(push, 4)
struct LvItemW32 {
    UINT mask;
    int iItem;
    int iSubItem;
    UINT state;
    UINT stateMask;
    uint32_t pszText;
    int cchTextMax;
    int iImage;
    int32_t lParam;
    int iIndent;
    int iGroupId;
    UINT cColumns;
    uint32_t puColumns;
    uint32_t piColFmt;
    int iGroup;
};
#pragma pack(pop)
static_assert(sizeof(LvItemW32) == 60, "32-bit LVITEMW layout must match Win32 ABI");

HWND findVisibleListViewChildBounded(HWND rootHwnd, int maxVisits = 64) noexcept {
    if (!rootHwnd || !IsWindow(rootHwnd)) return nullptr;
    if (equalsInsensitiveW(getClassNameW(rootHwnd), L"SysListView32")) {
        return rootHwnd;
    }
    struct SearchCtx {
        HWND found = nullptr;
        int visited = 0;
        int limit = 64;
    } ctx{nullptr, 0, maxVisits};
    EnumChildWindows(
        rootHwnd,
        [](HWND child, LPARAM lp) -> BOOL {
            auto* c = reinterpret_cast<SearchCtx*>(lp);
            if (++c->visited > c->limit) return FALSE;
            if (!IsWindowVisible(child)) return TRUE;
            if (equalsInsensitiveW(getClassNameW(child), L"SysListView32")) {
                c->found = child;
                return FALSE;
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));
    return ctx.found;
}

bool hasCoodeskerDesktopChildLayers(HWND hostHwnd) noexcept {
    if (!hostHwnd || !IsWindow(hostHwnd)) return false;

    if (FindWindowExW(hostHwnd, nullptr, L"_cls_desk_", nullptr) != nullptr ||
        FindWindowExW(hostHwnd, nullptr, L"_cls_shellbrowser_", nullptr) != nullptr) {
        return true;
    }

    HWND defView = FindWindowExW(hostHwnd, nullptr, L"SHELLDLL_DefView", nullptr);
    if (!defView) return false;

    if (FindWindowExW(defView, nullptr, L"_cls_desk_", nullptr) != nullptr ||
        FindWindowExW(defView, nullptr, L"_cls_shellbrowser_", nullptr) != nullptr) {
        return true;
    }

    HWND listView = FindWindowExW(defView, nullptr, L"SysListView32", nullptr);
    if (listView) {
        if (FindWindowExW(listView, nullptr, L"_cls_shellbrowser_", nullptr) != nullptr ||
            FindWindowExW(listView, nullptr, L"_cls_desk_", nullptr) != nullptr) {
            return true;
        }
    }
    return false;
}

bool isDesktopWindowTakenOverByCoodesker(HWND fgRoot) noexcept {
    if (hasCoodeskerDesktopChildLayers(fgRoot)) {
        return true;
    }

    HWND progman = FindWindowW(L"Progman", nullptr);
    if (progman && progman != fgRoot && hasCoodeskerDesktopChildLayers(progman)) {
        return true;
    }

    // 兼容 Win10/Win11 SHELLDLL_DefView 托管在兄弟 WorkerW 下的桌面拓扑（有界最多扫 16 个）
    HWND worker = nullptr;
    for (int i = 0; i < 16; ++i) {
        worker = FindWindowExW(nullptr, worker, L"WorkerW", nullptr);
        if (!worker) break;
        if (worker == fgRoot) continue;
        if (FindWindowExW(worker, nullptr, L"SHELLDLL_DefView", nullptr) != nullptr) {
            if (hasCoodeskerDesktopChildLayers(worker)) {
                return true;
            }
            break;
        }
    }
    return false;
}

bool isHwndOrAncestorCoodeskerLayer(HWND candidate, HWND stopRoot) noexcept {
    HWND cur = candidate;
    for (int depth = 0; depth < 6 && cur && IsWindow(cur); ++depth) {
        const std::wstring cls = getClassNameW(cur);
        const std::wstring proc = getProcessNameLowerFast(cur);
        if (QuickLookSelectionRegistry::isCoodeskerWindow(cls, proc)) {
            return true;
        }
        if (cur == stopRoot) break;
        cur = GetParent(cur);
    }
    return false;
}

// ── Provider 1: Windows 资源管理器与原生桌面 (100% 复用原稳健实现) ───────────

class ExplorerDesktopQuickLookProvider final : public IQuickLookSelectionProvider {
public:
    const char* id() const noexcept override { return "explorer_desktop"; }
    bool isEnabled(uint32_t) const noexcept override { return true; }

    bool canHandleFast(
        HWND fgRoot,
        std::wstring_view rootClass,
        std::wstring_view,
        HWND focusHwnd,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept override {
        if (hasCaret || inMenuMode) {
            return false;
        }
        if (rootClass != L"CabinetWClass" &&
            rootClass != L"ExploreWClass" &&
            rootClass != L"Progman" &&
            rootClass != L"WorkerW") {
            return false;
        }
        if (!focusClass.empty() && QuickLookSelectionRegistry::isTextInputControlClass(focusClass)) {
            return false;
        }
        // 防串台保护：若桌面已被酷呆桌面 (_cls_desk_ / _cls_shellbrowser_) 或 360 桌面分区盒托管层接管，
        // 严禁走原生 Explorer 桌面回退读取 SWC_DESKTOP 残留旧项！
        if (rootClass == L"Progman" || rootClass == L"WorkerW") {
            if (QuickLookSelectionRegistry::isCoodeskerDesktopTakeover(fgRoot)) {
                return false;
            }
            if (focusHwnd &&
                (QuickLookSelectionRegistry::instance().adapterMask() & QuickLookAdapterMask::kDesktop360) != 0 &&
                isHwndOrAncestorDesktop360Layer(focusHwnd, fgRoot)) {
                return false;
            }
        }
        return WinUtils::isExplorerWindowReadyForQuickLook(fgRoot);
    }

    std::optional<std::wstring> resolveSelectedFile(HWND) const override {
        return WinUtils::getSelectedExplorerFile();
    }
};

// ── Provider 1.5: Windows #32770 标准文件对话框 (打开/保存/选择文件夹) ───────

std::wstring readWindowTextBoundedW(HWND hwnd, size_t maxChars, UINT timeoutMs) {
    if (!hwnd || !IsWindow(hwnd) || maxChars < 2) return {};
    std::wstring buf(maxChars, L'\0');
    DWORD_PTR copied = 0;
    if (!SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            static_cast<WPARAM>(maxChars),
            reinterpret_cast<LPARAM>(buf.data()),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            timeoutMs,
            &copied)) {
        return {};
    }
    if (copied == 0) return {};
    const size_t len = (std::min)(static_cast<size_t>(copied), maxChars - 1);
    buf.resize(wcsnlen(buf.c_str(), len));
    return buf;
}

bool isVisibleNonEmptyRectDialog(HWND hwnd) noexcept {
    if (!hwnd || !IsWindowVisible(hwnd)) return false;
    RECT rc{};
    return GetWindowRect(hwnd, &rc) && rc.right > rc.left && rc.bottom > rc.top;
}

bool isDirectBreadcrumbParentDialog(HWND hwnd) noexcept {
    HWND parent = hwnd ? GetParent(hwnd) : nullptr;
    return parent && getClassNameW(parent) == L"Breadcrumb Parent";
}

bool hasAddressBandAncestorDialog(HWND hwnd, HWND stopRoot) noexcept {
    HWND cur = hwnd ? GetParent(hwnd) : nullptr;
    for (int depth = 0; depth < 5 && cur && cur != stopRoot && IsWindow(cur); ++depth) {
        const std::wstring cls = getClassNameW(cur);
        if (cls == L"Address Band Root" ||
            cls == L"Breadcrumb Parent" ||
            cls == L"ReBarWindow32") {
            return true;
        }
        cur = GetParent(cur);
    }
    return false;
}

HWND findChildEditBoundedDialog(HWND container) noexcept {
    if (!container || !IsWindow(container)) return nullptr;
    if (equalsInsensitiveW(getClassNameW(container), L"Edit")) {
        return container;
    }
    struct EditSearchCtx {
        HWND found = nullptr;
        int visited = 0;
    } ctx{};
    EnumChildWindows(
        container,
        [](HWND child, LPARAM lp) -> BOOL {
            auto* c = reinterpret_cast<EditSearchCtx*>(lp);
            if (++c->visited > 16) return FALSE;
            if (equalsInsensitiveW(getClassNameW(child), L"Edit")) {
                c->found = child;
                return FALSE;
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));
    return ctx.found;
}

struct FileDialogControlRefs {
    HWND directBreadcrumbToolbar = nullptr;
    HWND hiddenBreadcrumbToolbar = nullptr;
    std::vector<HWND> fallbackAddressToolbars;
    HWND addressEdit41477 = nullptr;
    HWND fileNameCombo1148 = nullptr;
    HWND fileNameEdit1152 = nullptr;
    HWND legacyLookInCombo1137 = nullptr;
};

FileDialogControlRefs scanFileDialogControlsBounded(HWND fgRoot) {
    FileDialogControlRefs refs{};
    if (!fgRoot || !IsWindow(fgRoot)) return refs;

    refs.fileNameCombo1148 = GetDlgItem(fgRoot, 1148);
    refs.fileNameEdit1152 = GetDlgItem(fgRoot, 1152);
    refs.legacyLookInCombo1137 = GetDlgItem(fgRoot, 1137);

    struct ScanCtx {
        HWND root = nullptr;
        FileDialogControlRefs* refs = nullptr;
        int visited = 0;
    } ctx{fgRoot, &refs, 0};

    EnumChildWindows(
        fgRoot,
        [](HWND child, LPARAM lp) -> BOOL {
            auto* c = reinterpret_cast<ScanCtx*>(lp);
            if (++c->visited > 256) return FALSE;
            const std::wstring cls = getClassNameW(child);
            if (cls.empty()) return TRUE;

            if (cls == L"ToolbarWindow32") {
                if (isDirectBreadcrumbParentDialog(child)) {
                    if (isVisibleNonEmptyRectDialog(child)) {
                        if (!c->refs->directBreadcrumbToolbar) {
                            c->refs->directBreadcrumbToolbar = child;
                        }
                    } else if (!c->refs->hiddenBreadcrumbToolbar) {
                        c->refs->hiddenBreadcrumbToolbar = child;
                    }
                } else if (c->refs->fallbackAddressToolbars.size() < 6 &&
                           isVisibleNonEmptyRectDialog(child) &&
                           hasAddressBandAncestorDialog(child, c->root)) {
                    c->refs->fallbackAddressToolbars.push_back(child);
                }
                return TRUE;
            }

            const int ctrlId = GetDlgCtrlID(child);
            if (ctrlId == 41477 && equalsInsensitiveW(cls, L"Edit")) {
                if (!c->refs->addressEdit41477 || IsWindowVisible(child)) {
                    c->refs->addressEdit41477 = child;
                }
            } else if (ctrlId == 1148 && !c->refs->fileNameCombo1148 &&
                       (equalsInsensitiveW(cls, L"ComboBoxEx32") ||
                        equalsInsensitiveW(cls, L"ComboBox") ||
                        equalsInsensitiveW(cls, L"Edit"))) {
                c->refs->fileNameCombo1148 = child;
            } else if (ctrlId == 1152 && !c->refs->fileNameEdit1152 &&
                       equalsInsensitiveW(cls, L"Edit")) {
                c->refs->fileNameEdit1152 = child;
            } else if (ctrlId == 1137 && !c->refs->legacyLookInCombo1137 &&
                       (equalsInsensitiveW(cls, L"ComboBoxEx32") ||
                        equalsInsensitiveW(cls, L"ComboBox"))) {
                c->refs->legacyLookInCombo1137 = child;
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));

    return refs;
}

std::wstring resolveDialogDirFromText(std::wstring_view rawText) {
    const DialogBreadcrumbDirResult parsed = parseDialogBreadcrumbDirectory(rawText);
    if (!parsed.absoluteDir.empty() && pathExistsFast(parsed.absoluteDir)) {
        return parsed.absoluteDir;
    }
    if (!parsed.specialFolderName.empty()) {
        const std::wstring knownDir =
            QuickLookSelectionRegistry::resolveDialogKnownFolderDirectory(parsed.specialFolderName);
        if (!knownDir.empty() && pathExistsFast(knownDir)) {
            return knownDir;
        }
    }
    return {};
}

std::wstring resolveFileDialogCurrentDirectory(const FileDialogControlRefs& refs) {
    // 1. 最高优先级：Breadcrumb Parent 下的标准面包屑 ToolbarWindow32
    if (refs.directBreadcrumbToolbar) {
        const std::wstring text = readWindowTextBoundedW(refs.directBreadcrumbToolbar, 1024, 120);
        if (auto dir = resolveDialogDirFromText(text); !dir.empty()) {
            return dir;
        }
    }

    // 2. 兜底：Address Band Root / ReBarWindow32 下的可见 ToolbarWindow32（优先绝对路径，其次 KnownFolder）
    std::wstring fallbackSpecialName;
    for (HWND tb : refs.fallbackAddressToolbars) {
        const std::wstring text = readWindowTextBoundedW(tb, 1024, 120);
        const DialogBreadcrumbDirResult parsed = parseDialogBreadcrumbDirectory(text);
        if (!parsed.absoluteDir.empty() && pathExistsFast(parsed.absoluteDir)) {
            return parsed.absoluteDir;
        }
        if (fallbackSpecialName.empty() && !parsed.specialFolderName.empty()) {
            fallbackSpecialName = parsed.specialFolderName;
        }
    }
    if (!fallbackSpecialName.empty()) {
        const std::wstring knownDir =
            QuickLookSelectionRegistry::resolveDialogKnownFolderDirectory(fallbackSpecialName);
        if (!knownDir.empty() && pathExistsFast(knownDir)) {
            return knownDir;
        }
    }

    // 3. 兜底：隐藏面包屑 Toolbar / 地址栏 Edit 41477 / 经典 GetOpenFileName 查找范围下拉框 1137
    if (refs.hiddenBreadcrumbToolbar) {
        const std::wstring text = readWindowTextBoundedW(refs.hiddenBreadcrumbToolbar, 1024, 120);
        if (auto dir = resolveDialogDirFromText(text); !dir.empty()) {
            return dir;
        }
    }
    if (refs.addressEdit41477) {
        const std::wstring text = readWindowTextBoundedW(refs.addressEdit41477, 1024, 120);
        if (auto dir = resolveDialogDirFromText(text); !dir.empty()) {
            return dir;
        }
    }
    if (refs.legacyLookInCombo1137) {
        const std::wstring text = readWindowTextBoundedW(refs.legacyLookInCombo1137, 512, 80);
        if (auto dir = resolveDialogDirFromText(text); !dir.empty()) {
            return dir;
        }
    }
    return {};
}

std::wstring readFileDialogFileNameEditCandidate(const FileDialogControlRefs& refs) {
    if (refs.fileNameCombo1148 && IsWindow(refs.fileNameCombo1148)) {
        HWND targetEdit = findChildEditBoundedDialog(refs.fileNameCombo1148);
        if (!targetEdit) {
            targetEdit = refs.fileNameCombo1148;
        }
        const std::wstring raw = readWindowTextBoundedW(targetEdit, 1024, 80);
        const std::wstring parsed = parseDialogFileNameEditCandidate(raw);
        if (!parsed.empty()) {
            return parsed;
        }
    }
    if (refs.fileNameEdit1152 && IsWindow(refs.fileNameEdit1152)) {
        const std::wstring raw = readWindowTextBoundedW(refs.fileNameEdit1152, 1024, 80);
        const std::wstring parsed = parseDialogFileNameEditCandidate(raw);
        if (!parsed.empty()) {
            return parsed;
        }
    }
    return {};
}

class FileDialogQuickLookProvider final : public IQuickLookSelectionProvider {
public:
    const char* id() const noexcept override { return "file_dialog"; }
    bool isEnabled(uint32_t mask) const noexcept override {
        return (mask & QuickLookAdapterMask::kFileDialog) != 0;
    }

    bool canHandleFast(
        HWND fgRoot,
        std::wstring_view rootClass,
        std::wstring_view,
        HWND focusHwnd,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept override {
        if (rootClass != L"#32770" || hasCaret || inMenuMode || !focusHwnd || focusClass.empty()) {
            return false;
        }
        // 微秒级收集 focusHwnd 向上最多 6 层父窗口类名（零 COM / 零 UIA / 零阻塞 IPC）
        std::array<std::wstring, 6> ancestorBufs;
        std::array<std::wstring_view, 6> ancestorViews;
        size_t ancestorCount = 0;
        HWND cur = GetParent(focusHwnd);
        while (ancestorCount < ancestorBufs.size() && cur && cur != fgRoot && IsWindow(cur)) {
            ancestorBufs[ancestorCount] = getClassNameW(cur);
            if (!ancestorBufs[ancestorCount].empty()) {
                ancestorViews[ancestorCount] = ancestorBufs[ancestorCount];
                ++ancestorCount;
            }
            cur = GetParent(cur);
        }
        if (!evaluateFileDialogFastPath(
                rootClass,
                focusClass,
                ancestorViews.data(),
                ancestorCount,
                hasCaret,
                inMenuMode)) {
            return false;
        }
        if (hasVisibleDirectEditChildFast(focusHwnd)) {
            return false;
        }
        return true;
    }

    std::optional<std::wstring> resolveSelectedFile(HWND fgRoot) const override {
        auto res = resolveSelectedFileEx(fgRoot);
        if (res.status == QuickLookResolveStatus::MatchedFile && !res.filePath.empty()) {
            return res.filePath;
        }
        return std::nullopt;
    }

    QuickLookResolveResult resolveSelectedFileEx(HWND fgRoot) const override {
        QuickLookResolveResult out{};
        if (!fgRoot || !IsWindow(fgRoot)) return out;

        // 1. 单点局部 UIA 焦点探测 (< 2ms)：若处于可编辑文本控件（如 F2 内联重命名），立刻归还空格输入
        const FocusedUiaSnapshot uia = queryFocusedUiaElementSnapshot(/*expandItemCandidates=*/true);
        if (uia.isEditableTextInput) {
            out.status = QuickLookResolveStatus::TextInputFocused;
            return out;
        }

        // 2. 获取当前焦点控件句柄与类名
        HWND focusHwnd = nullptr;
        const DWORD fgTid = GetWindowThreadProcessId(fgRoot, nullptr);
        GUITHREADINFO gti{};
        gti.cbSize = sizeof(gti);
        if (fgTid != 0 && GetGUIThreadInfo(fgTid, &gti) && gti.hwndFocus) {
            focusHwnd = gti.hwndFocus;
        } else {
            GUITHREADINFO globalGti{};
            globalGti.cbSize = sizeof(globalGti);
            if (GetGUIThreadInfo(0, &globalGti) && globalGti.hwndFocus) {
                focusHwnd = globalGti.hwndFocus;
            }
        }
        const std::wstring focusClass = focusHwnd ? getClassNameW(focusHwnd) : std::wstring{};

        // 3. 获取焦点选中项名称：SysListView32 优先有界直读，DirectUIHWND 优先单点 UIA 焦点
        std::wstring focusedItemName;
        if (focusHwnd && equalsInsensitiveW(focusClass, L"SysListView32")) {
            focusedItemName = QuickLookSelectionRegistry::readListViewFocusedTextBounded(focusHwnd);
        } else if (focusHwnd && equalsInsensitiveW(focusClass, L"SHELLDLL_DefView")) {
            if (HWND lv = findVisibleListViewChildBounded(focusHwnd, 8)) {
                focusedItemName = QuickLookSelectionRegistry::readListViewFocusedTextBounded(lv);
            }
        }

        const bool uiaFocusedContainer =
            (uia.controlType == UIA_ListControlTypeId ||
             uia.controlType == UIA_DataGridControlTypeId ||
             uia.controlType == UIA_TreeControlTypeId);
        if (focusedItemName.empty() && !uiaFocusedContainer && !uia.name.empty()) {
            focusedItemName = uia.name;
        }

        // 4. 单次有界扫描 #32770 控件，读取底部文件名编辑框候选
        const FileDialogControlRefs refs = scanFileDialogControlsBounded(fgRoot);
        const std::wstring editCandidate = readFileDialogFileNameEditCandidate(refs);

        // 5. 若 editCandidate 本身是已存在的绝对路径且与焦点项一致（或焦点项为空）直接采用
        if (!editCandidate.empty() &&
            isAbsoluteDialogPath(editCandidate) &&
            pathExistsFast(editCandidate) &&
            doesAbsolutePathMatchFocusedItem(editCandidate, focusedItemName)) {
            out.status = QuickLookResolveStatus::MatchedFile;
            out.filePath = editCandidate;
            return out;
        }

        // 6. 解析 #32770 当前真实磁盘目录
        const std::wstring currentDir = resolveFileDialogCurrentDirectory(refs);
        if (currentDir.empty() || !pathExistsFast(currentDir)) {
            for (const auto& raw : uia.candidateLabels) {
                if (auto direct = extractExistingFilePathFromRawText(raw); direct.has_value()) {
                    out.status = QuickLookResolveStatus::MatchedFile;
                    out.filePath = std::move(*direct);
                    return out;
                }
            }
            return out;
        }

        const std::vector<std::wstring> candidateDirs{currentDir};
        auto tryResolveName = [&](std::wstring_view rawFocused) -> std::optional<std::wstring> {
            const std::wstring bestName = selectBestDialogItemName(rawFocused, editCandidate);
            if (!bestName.empty()) {
                if (auto hit = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(bestName, candidateDirs);
                    hit.has_value()) {
                    return hit;
                }
                // 若 bestName 为编辑框追加扩展名变体但磁盘无该文件（例如另存为框残留 photo.png 而焦点在 photo 文件夹），
                // 精准回退原始焦点项名
                if (!rawFocused.empty() && !equalsInsensitiveW(bestName, rawFocused)) {
                    if (auto hitFocus = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(
                            rawFocused, candidateDirs);
                        hitFocus.has_value()) {
                        return hitFocus;
                    }
                }
            }
            return std::nullopt;
        };

        if (auto hit = tryResolveName(focusedItemName); hit.has_value()) {
            out.status = QuickLookResolveStatus::MatchedFile;
            out.filePath = std::move(*hit);
            return out;
        }

        // 7. 兜底遍历 UIA 候选标签（严禁以非法列文本反向触发 editCandidate 污染）
        for (const auto& rawLabel : uia.candidateLabels) {
            if (rawLabel.empty()) continue;
            if (uiaFocusedContainer && rawLabel == uia.name) continue;
            if (rawLabel == focusedItemName) continue;
            if (auto direct = extractExistingFilePathFromRawText(rawLabel); direct.has_value()) {
                out.status = QuickLookResolveStatus::MatchedFile;
                out.filePath = std::move(*direct);
                return out;
            }
            const std::wstring cleanLabel = detail::sanitizeAndTrimDialogText(rawLabel);
            if (!detail::isValidSingleItemName(cleanLabel)) continue;
            if (auto hit = tryResolveName(cleanLabel); hit.has_value()) {
                out.status = QuickLookResolveStatus::MatchedFile;
                out.filePath = std::move(*hit);
                return out;
            }
        }

        return out;
    }
};

// ── Provider 2: Total Commander (TTOTAL_CMD 左右双面板无污染解析) ────────────

class TotalCommanderQuickLookProvider final : public IQuickLookSelectionProvider {
public:
    const char* id() const noexcept override { return "total_commander"; }
    bool isEnabled(uint32_t mask) const noexcept override {
        return (mask & QuickLookAdapterMask::kTotalCommander) != 0;
    }

    bool canHandleFast(
        HWND,
        std::wstring_view rootClass,
        std::wstring_view,
        HWND focusHwnd,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept override {
        if (rootClass != L"TTOTAL_CMD") return false;
        if (hasCaret || inMenuMode) return false;
        if (!focusHwnd || focusClass.empty()) return false;
        if (QuickLookSelectionRegistry::isTextInputControlClass(focusClass)) return false;
        return QuickLookSelectionRegistry::isTotalCommanderListClass(focusClass);
    }

    std::optional<std::wstring> resolveSelectedFile(HWND fgRoot) const override {
        if (!fgRoot || !IsWindow(fgRoot)) return std::nullopt;
        const WindowContextInfo ctx = resolveWindowContext(fgRoot);
        const std::wstring activeDir = WinUtils::utf8ToWstring(ctx.workingDir);
        if (activeDir.empty()) return std::nullopt;

        const std::vector<std::wstring> dirs{activeDir};

        // 轨 1: 优先查询唯一 UIA 焦点列表项（零剪贴板污染，支持自定义视图与长路径）
        const FocusedUiaSnapshot uia = queryFocusedUiaElementSnapshot();
        if (auto direct = extractExistingFilePathFromRawText(uia.helpText); direct.has_value()) {
            return direct;
        }
        if (auto direct = extractExistingFilePathFromRawText(uia.value); direct.has_value()) {
            return direct;
        }
        if (!uia.name.empty()) {
            const std::wstring itemName = QuickLookSelectionRegistry::parseTotalCommanderItemName(uia.name);
            if (!itemName.empty()) {
                if (auto resolved = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(itemName, dirs);
                    resolved.has_value()) {
                    return resolved;
                }
            }
        }

        // 轨 2: 回退读取当前焦点 TMyListBox/LCLListBox 的 LB_GETCURSEL + LB_GETTEXT（依然零剪贴板污染）
        const DWORD tid = GetWindowThreadProcessId(fgRoot, nullptr);
        GUITHREADINFO gti{};
        gti.cbSize = sizeof(gti);
        if (tid != 0 && GetGUIThreadInfo(tid, &gti) && gti.hwndFocus) {
            const std::wstring rawLb = readListBoxFocusedTextBounded(gti.hwndFocus);
            const std::wstring itemName = QuickLookSelectionRegistry::parseTotalCommanderItemName(rawLb);
            if (!itemName.empty()) {
                if (auto resolved = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(itemName, dirs);
                    resolved.has_value()) {
                    return resolved;
                }
            }
        }

        return std::nullopt;
    }
};

// ── Provider 3: Coodesker 酷呆桌面 (普通桌面收纳盒 + 文件夹映射盒全适配) ─────

class CoodeskerQuickLookProvider final : public IQuickLookSelectionProvider {
public:
    const char* id() const noexcept override { return "coodesker"; }
    bool isEnabled(uint32_t mask) const noexcept override {
        return (mask & QuickLookAdapterMask::kCoodesker) != 0;
    }

    bool canHandleFast(
        HWND fgRoot,
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        HWND focusHwnd,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept override {
        bool matched = QuickLookSelectionRegistry::isCoodeskerWindow(rootClass, processNameLower);
        // 兼容酷呆桌面将自绘层 (_cls_desk_) 与映射文件夹盒 (_cls_shellbrowser_) 托管于 Progman/WorkerW 的拓扑
        if (!matched && (rootClass == L"Progman" || rootClass == L"WorkerW")) {
            if (focusHwnd) {
                const std::wstring focusProc = getProcessNameLowerFast(focusHwnd);
                matched = QuickLookSelectionRegistry::isCoodeskerWindow(focusClass, focusProc) ||
                          isHwndOrAncestorCoodeskerLayer(focusHwnd, fgRoot);
            }
            if (!matched) {
                matched = isDesktopWindowTakenOverByCoodesker(fgRoot);
            }
        }
        if (!matched) {
            return false;
        }
        if (hasCaret || inMenuMode) return false;
        if (!focusClass.empty() && QuickLookSelectionRegistry::isTextInputControlClass(focusClass)) {
            return false;
        }
        return true;
    }

    std::optional<std::wstring> resolveSelectedFile(HWND fgRoot) const override {
        auto res = resolveSelectedFileEx(fgRoot);
        if (res.status == QuickLookResolveStatus::MatchedFile && !res.filePath.empty()) {
            return res.filePath;
        }
        return std::nullopt;
    }

    QuickLookResolveResult resolveSelectedFileEx(HWND fgRoot) const override {
        QuickLookResolveResult out{};
        if (!fgRoot || !IsWindow(fgRoot)) return out;

        // 1. 优先尝试标准 UIA 焦点元素（酷呆映射盒/常规盒若暴露真实图标名/Tooltip 路径可直接命中）
        const FocusedUiaSnapshot uia = queryFocusedUiaElementSnapshot(/*expandItemCandidates=*/true);
        if (uia.isEditableTextInput) {
            out.status = QuickLookResolveStatus::TextInputFocused;
            return out;
        }
        for (const auto& raw : uia.candidateLabels) {
            if (auto direct = extractExistingFilePathFromRawText(raw); direct.has_value()) {
                out.status = QuickLookResolveStatus::MatchedFile;
                out.filePath = std::move(*direct);
                return out;
            }
        }

        // 2. 构建候选目录优先级列表：映射盒标题/子控件目录 -> 用户桌面 -> 公共桌面
        std::vector<std::wstring> candidateDirs;
        auto pushUniqueDir = [&](const std::wstring& dir) {
            if (dir.empty() || !pathExistsFast(dir)) return;
            for (const auto& existing : candidateDirs) {
                if (_wcsicmp(existing.c_str(), dir.c_str()) == 0) return;
            }
            candidateDirs.push_back(dir);
        };

        const WindowContextInfo ctx = resolveWindowContext(fgRoot);
        if (!ctx.workingDir.empty()) {
            pushUniqueDir(WinUtils::utf8ToWstring(ctx.workingDir));
        }
        pushUniqueDir(getKnownFolderW(FOLDERID_Desktop));
        pushUniqueDir(getKnownFolderW(FOLDERID_PublicDesktop));

        // 3. 若 UIA 返回了图标名称，在候选目录中做精确匹配 + 隐藏扩展名 / .lnk / .url 解析
        for (const auto& raw : uia.candidateLabels) {
            if (raw.empty()) continue;
            if (auto hit = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(raw, candidateDirs);
                hit.has_value()) {
                out.status = QuickLookResolveStatus::MatchedFile;
                out.filePath = std::move(*hit);
                return out;
            }
        }

        // 4. 防串台铁律：当焦点位于 _cls_shellbrowser_ 或桌面被酷呆 _cls_desk_ 接管时，
        //    绝对严禁盲目回退 WinUtils::getSelectedExplorerFile() 的 SWC_DESKTOP 残留旧项！
        //    由 QuickLookCompatPipeServer 接收酷呆主动推送的真实绝对路径完成精准预览。
        if (QuickLookSelectionRegistry::isCoodeskerDesktopTakeover(fgRoot)) {
            return out;
        }
        return out;
    }
};

// ── Provider 4: OneCommander (WPF CurrentPathGet + UIA 焦点零剪贴板解析) ──────

class OneCommanderQuickLookProvider final : public IQuickLookSelectionProvider {
public:
    const char* id() const noexcept override { return "onecommander"; }
    bool isEnabled(uint32_t mask) const noexcept override {
        return (mask & QuickLookAdapterMask::kOneCommander) != 0;
    }

    bool canHandleFast(
        HWND,
        std::wstring_view,
        std::wstring_view processNameLower,
        HWND,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept override {
        if (!QuickLookSelectionRegistry::isOneCommanderWindow(processNameLower)) {
            return false;
        }
        if (hasCaret || inMenuMode) return false;
        if (!focusClass.empty() && QuickLookSelectionRegistry::isTextInputControlClass(focusClass)) {
            return false;
        }
        return true;
    }

    std::optional<std::wstring> resolveSelectedFile(HWND fgRoot) const override {
        return matchedPathOrNull(resolveSelectedFileEx(fgRoot));
    }

    QuickLookResolveResult resolveSelectedFileEx(HWND fgRoot) const override {
        QuickLookResolveResult out{};
        if (!fgRoot || !IsWindow(fgRoot)) return out;

        const FocusedUiaSnapshot uia = queryFocusedUiaElementSnapshot(/*expandItemCandidates=*/true);
        if (uia.isEditableTextInput) {
            // WPF 重命名/搜索过滤/路径编辑框获焦：绝不预览并通知钩子层安全透传原始空格
            out.status = QuickLookResolveStatus::TextInputFocused;
            return out;
        }

        // 1. 先检查是否有直接暴露的完整绝对路径（Tooltip / Value / Name），零额外目录查询
        if (auto direct = resolveFromUiaCandidateLabels(uia, {}); direct.has_value()) {
            out.status = QuickLookResolveStatus::MatchedFile;
            out.filePath = std::move(*direct);
            return out;
        }

        // 2. 毫秒级直取 OneCommander 官方 AutomationId="CurrentPathGet" 当前激活面板目录并匹配候选文件名
        const std::wstring activeDir = queryOneCommanderCurrentPathW(fgRoot);
        if (activeDir.empty()) return out;
        if (auto hit = resolveFromUiaCandidateLabels(uia, {activeDir}); hit.has_value()) {
            out.status = QuickLookResolveStatus::MatchedFile;
            out.filePath = std::move(*hit);
        }
        return out;
    }
};

// ── Provider 5: Arke (官方 v1 命名管道 + WM_COPYDATA 原生选中项解析) ──────────

class ArkeQuickLookProvider final : public IQuickLookSelectionProvider {
public:
    const char* id() const noexcept override { return "arke"; }
    bool isEnabled(uint32_t mask) const noexcept override {
        return (mask & QuickLookAdapterMask::kArke) != 0;
    }

    bool canHandleFast(
        HWND,
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        HWND,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept override {
        if (!QuickLookSelectionRegistry::isArkeWindow(rootClass, processNameLower)) {
            return false;
        }
        if (hasCaret || inMenuMode) return false;
        if (!focusClass.empty() && QuickLookSelectionRegistry::isTextInputControlClass(focusClass)) {
            return false;
        }
        return true;
    }

    std::optional<std::wstring> resolveSelectedFile(HWND fgRoot) const override {
        return matchedPathOrNull(resolveSelectedFileEx(fgRoot));
    }

    QuickLookResolveResult resolveSelectedFileEx(HWND fgRoot) const override {
        QuickLookResolveResult out{};
        if (!fgRoot || !IsWindow(fgRoot)) return out;

        // 防止在 Arke 路径栏、命令面板或重命名输入框中误吞空格
        const FocusedUiaSnapshot uia = queryFocusedUiaElementSnapshot(/*expandItemCandidates=*/false);
        if (uia.isEditableTextInput) {
            out.status = QuickLookResolveStatus::TextInputFocused;
            return out;
        }

        const auto snap = ArkeIntegrationClient::queryWindowState(fgRoot, /*includeSelection=*/true);
        if (!snap.valid || snap.activeSelectionPathsUtf8.empty()) {
            return out;
        }
        for (const auto& selUtf8 : snap.activeSelectionPathsUtf8) {
            const std::wstring pathW = WinUtils::utf8ToWstring(selUtf8);
            if (!pathW.empty() && pathExistsFast(pathW)) {
                out.status = QuickLookResolveStatus::MatchedFile;
                out.filePath = pathW;
                return out;
            }
        }
        return out;
    }
};

// ── Provider 6: Directory Opus 13 (官方 dopusrt /info listsel + 路径/UIA 回退) ─

class DirectoryOpusQuickLookProvider final : public IQuickLookSelectionProvider {
public:
    const char* id() const noexcept override { return "directory_opus"; }
    bool isEnabled(uint32_t mask) const noexcept override {
        return (mask & QuickLookAdapterMask::kDirectoryOpus) != 0;
    }

    bool canHandleFast(
        HWND fgRoot,
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        HWND focusHwnd,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept override {
        if (!QuickLookSelectionRegistry::evaluateDirectoryOpusFastPath(
                rootClass, processNameLower, focusClass, hasCaret, inMenuMode)) {
            return false;
        }
        // 额外 Win32 运行时护栏：校验焦点祖先不包含地址栏/搜索/内联重命名等非列表容器，且无可见行内重命名 Edit
        if (focusHwnd && IsWindow(focusHwnd)) {
            if (hasVisibleDirectEditChildFast(focusHwnd)) {
                return false;
            }
            HWND cur = GetParent(focusHwnd);
            for (int depth = 0; depth < 4 && cur && cur != fgRoot && IsWindow(cur); ++depth) {
                if (isDirectoryOpusNonListControlClass(getClassNameW(cur))) {
                    return false;
                }
                cur = GetParent(cur);
            }
        }
        return true;
    }

    std::optional<std::wstring> resolveSelectedFile(HWND fgRoot) const override {
        return matchedPathOrNull(resolveSelectedFileEx(fgRoot));
    }

    QuickLookResolveResult resolveSelectedFileEx(HWND fgRoot) const override {
        QuickLookResolveResult out{};
        if (!fgRoot || !IsWindow(fgRoot)) return out;

        // 轨 0（UIA 编辑框护栏）：确保地址栏、FAYT 快速过滤框或内联重命名编辑框获焦时安全透传空格
        const FocusedUiaSnapshot uiaFast = queryFocusedUiaElementSnapshot(/*expandItemCandidates=*/false);
        if (uiaFast.isEditableTextInput) {
            out.status = QuickLookResolveStatus::TextInputFocused;
            return out;
        }

        // 轨 1（官方金标准）：dopusrt.exe /info <xml>,listsel 零剪贴板查询当前 Lister 选中文件/目录
        const auto selectedFiles = tools3000::core::queryDirectoryOpusSelectedFiles(fgRoot, 220);
        for (const auto& path : selectedFiles) {
            if (!path.empty() && pathExistsFast(path)) {
                out.status = QuickLookResolveStatus::MatchedFile;
                out.filePath = path;
                return out;
            }
        }

        // 轨 2（稳态回退）：dopusrt.exe /info <xml>,paths 获取当前激活目录 + UIA 焦点列表项名称解析
        const DirectoryOpusSnapshot dirSnap = tools3000::core::queryDirectoryOpusPaths(fgRoot, 180);
        if (dirSnap.targetListerMatchedVirtualOnly) {
            return out;
        }

        std::vector<std::wstring> candidateDirs;
        auto pushUniqueDir = [&](const std::wstring& dir) {
            if (dir.empty() || !pathExistsFast(dir)) return;
            for (const auto& existing : candidateDirs) {
                if (_wcsicmp(existing.c_str(), dir.c_str()) == 0) return;
            }
            candidateDirs.push_back(dir);
        };
        if (!dirSnap.activeFolderW.empty()) {
            pushUniqueDir(dirSnap.activeFolderW);
        }
        if (candidateDirs.empty()) {
            const WindowContextInfo ctx = resolveWindowContext(fgRoot);
            if (!ctx.workingDir.empty()) {
                pushUniqueDir(WinUtils::utf8ToWstring(ctx.workingDir));
            }
        }
        if (candidateDirs.empty()) {
            return out;
        }

        const FocusedUiaSnapshot uia = queryFocusedUiaElementSnapshot(/*expandItemCandidates=*/true);
        if (uia.isEditableTextInput) {
            out.status = QuickLookResolveStatus::TextInputFocused;
            return out;
        }
        if (auto hit = resolveFromUiaCandidateLabels(uia, candidateDirs); hit.has_value()) {
            out.status = QuickLookResolveStatus::MatchedFile;
            out.filePath = std::move(*hit);
            return out;
        }
        return out;
    }
};

// ── Provider 7: 360 桌面助手 (独立分区盒 + 托管桌面 3 级零污染解析) ──────────

class Desktop360QuickLookProvider final : public IQuickLookSelectionProvider {
public:
    const char* id() const noexcept override { return "desktop360"; }
    bool isEnabled(uint32_t mask) const noexcept override {
        return (mask & QuickLookAdapterMask::kDesktop360) != 0;
    }

    bool canHandleFast(
        HWND fgRoot,
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        HWND focusHwnd,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept override {
        const std::wstring focusProc = focusHwnd ? getProcessNameLowerFast(focusHwnd) : std::wstring{};
        bool matched = QuickLookSelectionRegistry::evaluateDesktop360FastPath(
            rootClass, processNameLower, focusClass, focusProc, hasCaret, inMenuMode);
        if (!matched && !hasCaret && !inMenuMode &&
            (rootClass == L"Progman" || rootClass == L"WorkerW") && focusHwnd) {
            if (focusClass.empty() || !QuickLookSelectionRegistry::isTextInputControlClass(focusClass)) {
                matched = isHwndOrAncestorDesktop360Layer(focusHwnd, fgRoot);
            }
        }
        if (!matched) {
            return false;
        }
        if (focusHwnd && IsWindow(focusHwnd) && hasVisibleDirectEditChildFast(focusHwnd)) {
            return false;
        }
        return true;
    }

    std::optional<std::wstring> resolveSelectedFile(HWND fgRoot) const override {
        auto res = resolveSelectedFileEx(fgRoot);
        if (res.status == QuickLookResolveStatus::MatchedFile && !res.filePath.empty()) {
            return res.filePath;
        }
        return std::nullopt;
    }

    QuickLookResolveResult resolveSelectedFileEx(HWND fgRoot) const override {
        QuickLookResolveResult out{};
        if (!fgRoot || !IsWindow(fgRoot)) return out;

        const std::wstring rootClass = getClassNameW(fgRoot);
        const std::wstring procLower = getProcessNameLowerFast(fgRoot);
        const bool isStandalone360Box = QuickLookSelectionRegistry::isDesktop360Window(rootClass, procLower);

        // 获取当前焦点控件句柄（供标题目录提取、L2 SysListView32 读取与 L3 安全回退共用）
        HWND focusHwnd = nullptr;
        const DWORD fgTid = GetWindowThreadProcessId(fgRoot, nullptr);
        GUITHREADINFO gti{};
        gti.cbSize = sizeof(gti);
        if (fgTid != 0 && GetGUIThreadInfo(fgTid, &gti) && gti.hwndFocus) {
            focusHwnd = gti.hwndFocus;
        } else {
            GUITHREADINFO globalGti{};
            globalGti.cbSize = sizeof(globalGti);
            if (GetGUIThreadInfo(0, &globalGti) && globalGti.hwndFocus) {
                focusHwnd = globalGti.hwndFocus;
            }
        }

        // 构建候选目录优先级列表：映射盒标题/控件目录 -> 用户桌面 -> 公共桌面
        std::vector<std::wstring> candidateDirs;
        auto pushUniqueDir = [&](const std::wstring& dir) {
            if (dir.empty() || !pathExistsFast(dir)) return;
            for (const auto& existing : candidateDirs) {
                if (_wcsicmp(existing.c_str(), dir.c_str()) == 0) return;
            }
            candidateDirs.push_back(dir);
        };

        const std::wstring titleDir = extractExistingDirectoryFromText(readTopWindowTitleFastW(fgRoot));
        if (!titleDir.empty()) {
            pushUniqueDir(titleDir);
        }
        if (focusHwnd && focusHwnd != fgRoot) {
            const std::wstring focusTitleDir = extractExistingDirectoryFromText(readTopWindowTitleFastW(focusHwnd));
            if (!focusTitleDir.empty()) {
                pushUniqueDir(focusTitleDir);
            }
        }
        const std::wstring userHomeW = WinUtils::utf8ToWstring(getUserHomeDirectoryUtf8());
        const WindowContextInfo ctx = resolveWindowContext(fgRoot);
        if (!ctx.workingDir.empty()) {
            const std::wstring ctxDirW = WinUtils::utf8ToWstring(ctx.workingDir);
            if (!ctxDirW.empty() && _wcsicmp(ctxDirW.c_str(), userHomeW.c_str()) != 0) {
                pushUniqueDir(ctxDirW);
            }
        }
        pushUniqueDir(getKnownFolderW(FOLDERID_Desktop));
        pushUniqueDir(getKnownFolderW(FOLDERID_PublicDesktop));

        // L1（UIA 焦点元素）：编辑框立即透传空格；优先直取完整路径，再按候选目录解析（含隐藏扩展名与 .lnk/.url）
        const FocusedUiaSnapshot uia = queryFocusedUiaElementSnapshot(/*expandItemCandidates=*/true);
        if (uia.isEditableTextInput) {
            out.status = QuickLookResolveStatus::TextInputFocused;
            return out;
        }
        for (const auto& raw : uia.candidateLabels) {
            if (auto direct = extractExistingFilePathFromRawText(raw); direct.has_value()) {
                out.status = QuickLookResolveStatus::MatchedFile;
                out.filePath = std::move(*direct);
                return out;
            }
        }
        for (const auto& raw : uia.candidateLabels) {
            if (raw.empty()) continue;
            if (auto hit = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(raw, candidateDirs);
                hit.has_value()) {
                out.status = QuickLookResolveStatus::MatchedFile;
                out.filePath = std::move(*hit);
                return out;
            }
        }

        // L2（托管 SysListView32 选中项安全有界读取）：仅限标准 SysListView32，严格 RAII 防内存泄漏
        HWND targetListView = nullptr;
        if (focusHwnd && IsWindow(focusHwnd)) {
            if (equalsInsensitiveW(getClassNameW(focusHwnd), L"SysListView32")) {
                targetListView = focusHwnd;
            } else {
                targetListView = findVisibleListViewChildBounded(focusHwnd, 32);
            }
        }
        if (!targetListView && isStandalone360Box) {
            targetListView = findVisibleListViewChildBounded(fgRoot, 64);
        }
        if (targetListView) {
            const std::wstring lvText = QuickLookSelectionRegistry::readListViewFocusedTextBounded(targetListView);
            if (!lvText.empty()) {
                if (auto direct = extractExistingFilePathFromRawText(lvText); direct.has_value()) {
                    out.status = QuickLookResolveStatus::MatchedFile;
                    out.filePath = std::move(*direct);
                    return out;
                }
                if (auto hit = QuickLookSelectionRegistry::resolveItemInCandidateDirectories(lvText, candidateDirs);
                    hit.has_value()) {
                    out.status = QuickLookResolveStatus::MatchedFile;
                    out.filePath = std::move(*hit);
                    return out;
                }
            }
        }

        // L3（未接管原生桌面安全回退）：仅当根窗口为 Progman/WorkerW 且焦点位于标准原生 SysListView32
        // 而非 360 独立盒子/360 托管层时，才安全回退 Explorer 原生选中项，杜绝跨盒串台
        const bool isDesktopHost = (rootClass == L"Progman" || rootClass == L"WorkerW");
        if (isDesktopHost && !isStandalone360Box &&
            focusHwnd && IsWindow(focusHwnd) &&
            equalsInsensitiveW(getClassNameW(focusHwnd), L"SysListView32") &&
            !isHwndOrAncestorDesktop360Layer(focusHwnd, fgRoot) &&
            !QuickLookSelectionRegistry::isCoodeskerDesktopTakeover(fgRoot)) {
            if (auto nativeSel = WinUtils::getSelectedExplorerFile(); nativeSel.has_value() && !nativeSel->empty()) {
                out.status = QuickLookResolveStatus::MatchedFile;
                out.filePath = std::move(*nativeSel);
                return out;
            }
        }
        return out;
    }
};

// ── Provider 8: XYplorer (官方 WM_COPYDATA 零剪贴板查询 + UIA 回退) ──────────

class XyplorerQuickLookProvider final : public IQuickLookSelectionProvider {
public:
    const char* id() const noexcept override { return "xyplorer"; }
    bool isEnabled(uint32_t mask) const noexcept override {
        return (mask & QuickLookAdapterMask::kXyplorer) != 0;
    }

    bool canHandleFast(
        HWND fgRoot,
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        HWND focusHwnd,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept override {
        if (!XyplorerIntegrationClient::evaluateFastPath(
                rootClass, processNameLower, focusClass, hasCaret, inMenuMode)) {
            return false;
        }
        // 仅当焦点位于具体列表子控件时检查内联重命名 Edit 子窗；顶层表单常驻可见地址栏/过滤框不可误杀
        return !(focusHwnd && focusHwnd != fgRoot && IsWindow(focusHwnd) &&
                 hasVisibleDirectEditChildFast(focusHwnd));
    }

    std::optional<std::wstring> resolveSelectedFile(HWND fgRoot) const override {
        return matchedPathOrNull(resolveSelectedFileEx(fgRoot));
    }

    QuickLookResolveResult resolveSelectedFileEx(HWND fgRoot) const override {
        QuickLookResolveResult out{};
        if (!fgRoot || !IsWindow(fgRoot)) return out;

        // 轨 0（UIA 编辑框护栏）：地址栏/过滤框/内联重命名获焦时安全透传空格
        const FocusedUiaSnapshot uiaFast = queryFocusedUiaElementSnapshot(/*expandItemCandidates=*/false);
        if (uiaFast.isEditableTextInput) {
            out.status = QuickLookResolveStatus::TextInputFocused;
            return out;
        }

        // 轨 1（官方金标准）：WM_COPYDATA (4194305) 执行 copydata <replyHwnd>, "$r", 2 零剪贴板回传路径
        const XyplorerSelectionReply reply = XyplorerIntegrationClient::querySelectedItems(
            fgRoot, XyplorerIntegrationClient::kCopyDataTimeoutMs, /*requireExistingOnDisk=*/true);
        if (!reply.selectedPaths.empty()) {
            out.status = QuickLookResolveStatus::MatchedFile;
            out.filePath = reply.selectedPaths.front();
            return out;
        }
        LOG_DEBUG("XyplorerQuickLookProvider: WM_COPYDATA empty/unreachable (ipcSucceeded={}, rawLen={}), falling back to UIA",
                  reply.ipcSucceeded, reply.rawReply.size());

        // 轨 2（优雅回退）：IPC 不可达时走单点 UIA 焦点标签 + 标题/控件目录解析（零剪贴板污染）
        std::vector<std::wstring> dirs;
        if (const std::wstring titleDir = extractExistingDirectoryFromText(readTopWindowTitleFastW(fgRoot));
            !titleDir.empty()) {
            dirs.push_back(titleDir);
        } else {
            const WindowContextInfo ctx = resolveWindowContext(fgRoot);
            if (!ctx.workingDir.empty()) {
                dirs.push_back(WinUtils::utf8ToWstring(ctx.workingDir));
            }
        }
        const FocusedUiaSnapshot uia = queryFocusedUiaElementSnapshot(/*expandItemCandidates=*/true);
        if (uia.isEditableTextInput) {
            out.status = QuickLookResolveStatus::TextInputFocused;
            return out;
        }
        if (auto hit = resolveFromUiaCandidateLabels(uia, dirs); hit.has_value()) {
            out.status = QuickLookResolveStatus::MatchedFile;
            out.filePath = std::move(*hit);
            return out;
        }
        return out;
    }
};

struct CollectedQuickLookFocus {
    HWND focusHwnd = nullptr;
    std::wstring focusClass;
    bool hasCaret = false;
    bool inMenuMode = false;
    bool blockedByInputOrForeignFocus = false;
};

bool isHwndInTreeOrDesktopOrCoodesker(HWND candidate, HWND fgRoot, std::wstring_view rootClass) noexcept {
    if (!candidate) return true;
    if (!IsWindow(candidate)) return false;
    HWND candRoot = GetAncestor(candidate, GA_ROOT);
    if (!candRoot) candRoot = candidate;
    if (candRoot == fgRoot || candidate == fgRoot) {
        return true;
    }
    // 桌面场景下允许兄弟 WorkerW/Progman 宿主树以及 Coodesker 托管桌面盒子（各 Provider 内部继续精筛）
    if (rootClass == L"Progman" || rootClass == L"WorkerW") {
        const std::wstring candRootCls = getClassNameW(candRoot);
        if (candRootCls == L"Progman" || candRootCls == L"WorkerW") {
            return true;
        }
        const std::wstring candProc = getProcessNameLowerFast(candidate);
        const std::wstring candCls = getClassNameW(candidate);
        if (QuickLookSelectionRegistry::isCoodeskerWindow(candCls, candProc) ||
            QuickLookSelectionRegistry::isCoodeskerWindow(candRootCls, candProc) ||
            QuickLookSelectionRegistry::isDesktop360Window(candCls, candProc) ||
            QuickLookSelectionRegistry::isDesktop360Window(candRootCls, candProc)) {
            return true;
        }
    }
    return false;
}

CollectedQuickLookFocus collectQuickLookFocusContext(
    HWND fgRoot,
    std::wstring_view rootClass,
    bool checkGlobalForegroundThread) noexcept {
    CollectedQuickLookFocus out{};
    constexpr DWORD kMenuFlags = GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE;

    auto hasActiveCaret = [](const GUITHREADINFO& gti) noexcept -> bool {
        if (!gti.hwndCaret || !IsWindow(gti.hwndCaret)) return false;
        const bool visible = (IsWindowVisible(gti.hwndCaret) != FALSE);
        const bool belongs = !gti.hwndFocus || gti.hwndCaret == gti.hwndFocus ||
                             (IsChild(gti.hwndFocus, gti.hwndCaret) != FALSE);
        return QuickLookSelectionRegistry::isBlockingCaretWindow(true, visible, gti.hwndFocus != nullptr, belongs);
    };

    HWND fgFocus = nullptr;
    std::wstring fgFocusClass;
    const DWORD fgTid = GetWindowThreadProcessId(fgRoot, nullptr);
    GUITHREADINFO fgGti{};
    fgGti.cbSize = sizeof(fgGti);
    if (fgTid != 0 && GetGUIThreadInfo(fgTid, &fgGti)) {
        fgFocus = fgGti.hwndFocus;
        out.hasCaret = out.hasCaret || hasActiveCaret(fgGti);
        out.inMenuMode = out.inMenuMode || ((fgGti.flags & kMenuFlags) != 0);
        if (fgFocus) {
            fgFocusClass = getClassNameW(fgFocus);
        }
    }

    HWND globalFocus = nullptr;
    std::wstring globalFocusClass;
    if (checkGlobalForegroundThread) {
        GUITHREADINFO globalGti{};
        globalGti.cbSize = sizeof(globalGti);
        if (GetGUIThreadInfo(0, &globalGti)) {
            globalFocus = globalGti.hwndFocus;
            out.hasCaret = out.hasCaret || hasActiveCaret(globalGti);
            out.inMenuMode = out.inMenuMode || ((globalGti.flags & kMenuFlags) != 0);
            if (globalFocus) {
                globalFocusClass = getClassNameW(globalFocus);
            }
            if (!isHwndInTreeOrDesktopOrCoodesker(globalGti.hwndActive, fgRoot, rootClass) ||
                !isHwndInTreeOrDesktopOrCoodesker(globalGti.hwndFocus, fgRoot, rootClass)) {
                out.blockedByInputOrForeignFocus = true;
            }
        }
    }

    if ((!fgFocusClass.empty() && QuickLookSelectionRegistry::isTextInputControlClass(fgFocusClass)) ||
        (!globalFocusClass.empty() && QuickLookSelectionRegistry::isTextInputControlClass(globalFocusClass))) {
        out.blockedByInputOrForeignFocus = true;
    }

    if (fgFocus) {
        out.focusHwnd = fgFocus;
        out.focusClass = std::move(fgFocusClass);
    } else if (globalFocus) {
        out.focusHwnd = globalFocus;
        out.focusClass = std::move(globalFocusClass);
    }
    return out;
}

}  // namespace

// ── QuickLookSelectionRegistry 实现 ──────────────────────────────────────────

QuickLookResolveResult IQuickLookSelectionProvider::resolveSelectedFileEx(HWND fgRoot) const {
    QuickLookResolveResult out{};
    if (auto sel = resolveSelectedFile(fgRoot); sel.has_value() && !sel->empty()) {
        out.status = QuickLookResolveStatus::MatchedFile;
        out.filePath = std::move(*sel);
    }
    return out;
}

QuickLookSelectionRegistry& QuickLookSelectionRegistry::instance() {
    static QuickLookSelectionRegistry inst;
    return inst;
}

QuickLookSelectionRegistry::QuickLookSelectionRegistry() {
    // Coodesker 与 360 桌面助手优先于 ExplorerDesktop 注册，确保托管桌面与分区盒绝不误落至 SWC_DESKTOP 残留选中项
    m_providers.push_back(std::make_shared<CoodeskerQuickLookProvider>());
    m_providers.push_back(std::make_shared<Desktop360QuickLookProvider>());
    m_providers.push_back(std::make_shared<ExplorerDesktopQuickLookProvider>());
    m_providers.push_back(std::make_shared<FileDialogQuickLookProvider>());
    m_providers.push_back(std::make_shared<DirectoryOpusQuickLookProvider>());
    m_providers.push_back(std::make_shared<TotalCommanderQuickLookProvider>());
    m_providers.push_back(std::make_shared<OneCommanderQuickLookProvider>());
    m_providers.push_back(std::make_shared<ArkeQuickLookProvider>());
    m_providers.push_back(std::make_shared<XyplorerQuickLookProvider>());
}

void QuickLookSelectionRegistry::registerProvider(std::shared_ptr<IQuickLookSelectionProvider> provider) {
    if (!provider) return;
    std::lock_guard lock(m_providersMutex);
    m_providers.push_back(std::move(provider));
}

void QuickLookSelectionRegistry::reloadFromConfig() {
    auto& cfg = ConfigManager::instance();
    QuickLookAdapterSettings s{};
    s.totalCommander = cfg.get<bool>(kCfgAdapterTc, true);
    s.coodesker = cfg.get<bool>(kCfgAdapterCoodesker, true);
    s.oneCommander = cfg.get<bool>(kCfgAdapterOneCommander, true);
    s.arke = cfg.get<bool>(kCfgAdapterArke, true);
    s.directoryOpus = cfg.get<bool>(kCfgAdapterDirectoryOpus, true);
    s.desktop360 = cfg.get<bool>(kCfgAdapterDesktop360, true);
    s.fileDialog = cfg.get<bool>(kCfgAdapterFileDialog, true);
    s.xyplorer = cfg.get<bool>(kCfgAdapterXyplorer, true);
    setAdapterSettings(s);
}

void QuickLookSelectionRegistry::setAdapterSettings(const QuickLookAdapterSettings& settings) {
    uint32_t mask = 0;
    if (settings.totalCommander) mask |= QuickLookAdapterMask::kTotalCommander;
    if (settings.coodesker) mask |= QuickLookAdapterMask::kCoodesker;
    if (settings.oneCommander) mask |= QuickLookAdapterMask::kOneCommander;
    if (settings.arke) mask |= QuickLookAdapterMask::kArke;
    if (settings.directoryOpus) mask |= QuickLookAdapterMask::kDirectoryOpus;
    if (settings.desktop360) mask |= QuickLookAdapterMask::kDesktop360;
    if (settings.fileDialog) mask |= QuickLookAdapterMask::kFileDialog;
    if (settings.xyplorer) mask |= QuickLookAdapterMask::kXyplorer;
    m_adapterMask.store(mask, std::memory_order_release);
}

QuickLookAdapterSettings QuickLookSelectionRegistry::getAdapterSettings() const noexcept {
    const uint32_t mask = m_adapterMask.load(std::memory_order_acquire);
    QuickLookAdapterSettings s{};
    s.totalCommander = (mask & QuickLookAdapterMask::kTotalCommander) != 0;
    s.coodesker = (mask & QuickLookAdapterMask::kCoodesker) != 0;
    s.oneCommander = (mask & QuickLookAdapterMask::kOneCommander) != 0;
    s.arke = (mask & QuickLookAdapterMask::kArke) != 0;
    s.directoryOpus = (mask & QuickLookAdapterMask::kDirectoryOpus) != 0;
    s.desktop360 = (mask & QuickLookAdapterMask::kDesktop360) != 0;
    s.fileDialog = (mask & QuickLookAdapterMask::kFileDialog) != 0;
    s.xyplorer = (mask & QuickLookAdapterMask::kXyplorer) != 0;
    return s;
}

uint32_t QuickLookSelectionRegistry::adapterMask() const noexcept {
    return m_adapterMask.load(std::memory_order_acquire);
}

bool QuickLookSelectionRegistry::isTextInputControlClass(std::wstring_view focusClass) noexcept {
    return WinUtils::isQuickLookTextInputOrImeClass(focusClass);
}

bool QuickLookSelectionRegistry::isUiaTextInputControl(int controlTypeId, bool hasEditableValuePattern) noexcept {
    if (controlTypeId == UIA_EditControlTypeId ||
        controlTypeId == UIA_DocumentControlTypeId ||
        controlTypeId == UIA_ComboBoxControlTypeId) {
        return true;
    }
    if (hasEditableValuePattern &&
        controlTypeId != UIA_ListItemControlTypeId &&
        controlTypeId != UIA_DataItemControlTypeId &&
        controlTypeId != UIA_TreeItemControlTypeId &&
        controlTypeId != UIA_ListControlTypeId &&
        controlTypeId != UIA_DataGridControlTypeId &&
        controlTypeId != UIA_TreeControlTypeId) {
        return true;
    }
    return false;
}

bool QuickLookSelectionRegistry::isTotalCommanderListClass(std::wstring_view focusClass) noexcept {
    if (focusClass.empty()) return false;
    return containsInsensitiveW(focusClass, L"TMyListBox") ||
           containsInsensitiveW(focusClass, L"LCLListBox") ||
           containsInsensitiveW(focusClass, L"TStringGrid");
}

bool QuickLookSelectionRegistry::isCoodeskerWindow(
    std::wstring_view rootClass,
    std::wstring_view processNameLower) noexcept {
    if (equalsInsensitiveW(processNameLower, L"coodesker.exe") ||
        equalsInsensitiveW(processNameLower, L"coodesker64.exe") ||
        equalsInsensitiveW(processNameLower, L"coodesker-x64.exe")) {
        return true;
    }
    return containsInsensitiveW(rootClass, L"Coodesker") ||
           equalsInsensitiveW(rootClass, L"_cls_desk_") ||
           equalsInsensitiveW(rootClass, L"_cls_shellbrowser_");
}

bool QuickLookSelectionRegistry::isCoodeskerDesktopTakeover(HWND fgHwnd) noexcept {
    if (!fgHwnd || !IsWindow(fgHwnd)) return false;
    if ((instance().adapterMask() & QuickLookAdapterMask::kCoodesker) == 0) {
        return false;
    }

    HWND fgRoot = GetAncestor(fgHwnd, GA_ROOT);
    if (!fgRoot) fgRoot = fgHwnd;

    const std::wstring rootClass = getClassNameW(fgRoot);
    const std::wstring procLower = getProcessNameLowerFast(fgRoot);
    if (isCoodeskerWindow(rootClass, procLower)) {
        return true;
    }

    if (rootClass == L"Progman" || rootClass == L"WorkerW") {
        if (fgHwnd != fgRoot && isHwndOrAncestorCoodeskerLayer(fgHwnd, fgRoot)) {
            return true;
        }
        const DWORD fgTid = GetWindowThreadProcessId(fgRoot, nullptr);
        GUITHREADINFO gti{};
        gti.cbSize = sizeof(gti);
        if (fgTid != 0 && GetGUIThreadInfo(fgTid, &gti) && gti.hwndFocus) {
            if (isHwndOrAncestorCoodeskerLayer(gti.hwndFocus, fgRoot)) {
                return true;
            }
        }
        GUITHREADINFO globalGti{};
        globalGti.cbSize = sizeof(globalGti);
        if (GetGUIThreadInfo(0, &globalGti) && globalGti.hwndFocus) {
            if (isHwndOrAncestorCoodeskerLayer(globalGti.hwndFocus, fgRoot)) {
                return true;
            }
        }
        if (isDesktopWindowTakenOverByCoodesker(fgRoot)) {
            return true;
        }
    }
    return false;
}

bool QuickLookSelectionRegistry::isOneCommanderWindow(std::wstring_view processNameLower) noexcept {
    return processNameLower == L"onecommander.exe" || processNameLower == L"onecommanderv3.exe";
}

bool QuickLookSelectionRegistry::isArkeWindow(
    std::wstring_view rootClass,
    std::wstring_view processNameLower) noexcept {
    if (rootClass == L"ArkeWindow.Popup") {
        return false;
    }
    if (rootClass == L"ArkeWindow") {
        return true;
    }
    return processNameLower == L"arke.exe";
}

bool QuickLookSelectionRegistry::isDirectoryOpusWindow(
    std::wstring_view rootClass,
    std::wstring_view processNameLower) noexcept {
    if (!equalsInsensitiveW(rootClass, L"dopus.lister")) {
        return false;
    }
    if (processNameLower.empty()) {
        return true;
    }
    const size_t slash = processNameLower.find_last_of(L"\\/");
    const std::wstring_view base =
        (slash != std::wstring_view::npos) ? processNameLower.substr(slash + 1) : processNameLower;
    return equalsInsensitiveW(base, L"dopus.exe");
}

bool QuickLookSelectionRegistry::isDirectoryOpusFileListClass(std::wstring_view focusClass) noexcept {
    if (focusClass.empty()) return false;
    if (isDirectoryOpusNonListControlClass(focusClass)) {
        return false;
    }
    return equalsInsensitiveW(focusClass, L"dopus.filedisplay") ||
           equalsInsensitiveW(focusClass, L"dopus.filedisplaycontainer") ||
           equalsInsensitiveW(focusClass, L"dopus.viewpane") ||
           equalsInsensitiveW(focusClass, L"dopus.lister");
}

bool QuickLookSelectionRegistry::evaluateDirectoryOpusFastPath(
    std::wstring_view rootClass,
    std::wstring_view processNameLower,
    std::wstring_view focusClass,
    bool hasCaret,
    bool inMenuMode) noexcept {
    if (hasCaret || inMenuMode) return false;
    if (!isDirectoryOpusWindow(rootClass, processNameLower)) return false;
    if (focusClass.empty()) return false;
    if (isTextInputControlClass(focusClass)) return false;
    return isDirectoryOpusFileListClass(focusClass);
}

bool QuickLookSelectionRegistry::isXyplorerWindow(
    std::wstring_view rootClass,
    std::wstring_view processNameLower) noexcept {
    return XyplorerIntegrationClient::isXyplorerWindow(rootClass, processNameLower);
}

bool QuickLookSelectionRegistry::isXyplorerFileListClass(std::wstring_view focusClass) noexcept {
    return XyplorerIntegrationClient::isXyplorerFileListClass(focusClass);
}

bool QuickLookSelectionRegistry::evaluateXyplorerFastPath(
    std::wstring_view rootClass,
    std::wstring_view processNameLower,
    std::wstring_view focusClass,
    bool hasCaret,
    bool inMenuMode) noexcept {
    return XyplorerIntegrationClient::evaluateFastPath(
        rootClass, processNameLower, focusClass, hasCaret, inMenuMode);
}

bool QuickLookSelectionRegistry::isDesktop360Window(
    std::wstring_view rootClass,
    std::wstring_view processNameLower) noexcept {
    if (!processNameLower.empty()) {
        const size_t slash = processNameLower.find_last_of(L"\\/");
        const std::wstring_view base =
            (slash != std::wstring_view::npos) ? processNameLower.substr(slash + 1) : processNameLower;
        // 明确排除 360 浏览器 / 普通浏览器 / 编辑器 / 原生资源管理器，避免误伤
        if (equalsInsensitiveW(base, L"360se.exe") ||
            equalsInsensitiveW(base, L"360chrome.exe") ||
            equalsInsensitiveW(base, L"360chromex.exe") ||
            equalsInsensitiveW(base, L"chrome.exe") ||
            equalsInsensitiveW(base, L"msedge.exe") ||
            equalsInsensitiveW(base, L"firefox.exe") ||
            equalsInsensitiveW(base, L"code.exe") ||
            equalsInsensitiveW(base, L"notepad.exe") ||
            equalsInsensitiveW(base, L"explorer.exe")) {
            return false;
        }
        if (endsWithInsensitiveW(base, L".exe")) {
            if (startsWithInsensitiveW(base, L"360desktop") ||
                startsWithInsensitiveW(base, L"360desk") ||
                startsWithInsensitiveW(base, L"desktopmgr") ||
                startsWithInsensitiveW(base, L"360safebox")) {
                return true;
            }
        }
    }
    if (rootClass.empty()) return false;
    return containsInsensitiveW(rootClass, L"360Desktop") ||
           containsInsensitiveW(rootClass, L"360Desk") ||
           containsInsensitiveW(rootClass, L"Q360Desk") ||
           containsInsensitiveW(rootClass, L"DeskBox") ||
           containsInsensitiveW(rootClass, L"DesktopMgr");
}

bool QuickLookSelectionRegistry::evaluateDesktop360FastPath(
    std::wstring_view rootClass,
    std::wstring_view processNameLower,
    std::wstring_view focusClass,
    std::wstring_view focusProcessNameLower,
    bool hasCaret,
    bool inMenuMode) noexcept {
    if (hasCaret || inMenuMode) return false;
    if (!focusClass.empty() && isTextInputControlClass(focusClass)) {
        return false;
    }
    if (isDesktop360Window(rootClass, processNameLower)) {
        return true;
    }
    if ((rootClass == L"Progman" || rootClass == L"WorkerW") &&
        (!focusClass.empty() || !focusProcessNameLower.empty())) {
        return isDesktop360Window(focusClass, focusProcessNameLower);
    }
    return false;
}

std::wstring QuickLookSelectionRegistry::readListViewFocusedTextBounded(HWND listViewHwnd) {
    if (!listViewHwnd || !IsWindow(listViewHwnd)) return {};
    if (!equalsInsensitiveW(getClassNameW(listViewHwnd), L"SysListView32")) {
        return {};
    }

    auto queryIndex = [&](UINT flags) noexcept -> int {
        DWORD_PTR res = 0;
        if (!SendMessageTimeoutW(
                listViewHwnd,
                LVM_GETNEXTITEM,
                static_cast<WPARAM>(-1),
                MAKELPARAM(flags, 0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                60,
                &res)) {
            return -1;
        }
        return static_cast<int>(static_cast<LRESULT>(res));
    };

    int idx = queryIndex(LVNI_FOCUSED | LVNI_SELECTED);
    if (idx < 0) {
        idx = queryIndex(LVNI_SELECTED);
    }
    if (idx < 0) {
        return {};
    }

    constexpr size_t kMaxChars = 512;
    DWORD pid = 0;
    GetWindowThreadProcessId(listViewHwnd, &pid);
    if (pid == 0) return {};

    // 同进程快路径（零 VirtualAllocEx，支持离线单测与本地控件）
    if (pid == GetCurrentProcessId()) {
        wchar_t textBuf[kMaxChars]{};
        LVITEMW lvi{};
        lvi.mask = LVIF_TEXT;
        lvi.iItem = idx;
        lvi.iSubItem = 0;
        lvi.pszText = textBuf;
        lvi.cchTextMax = static_cast<int>(kMaxChars);
        DWORD_PTR copied = 0;
        if (!SendMessageTimeoutW(
                listViewHwnd,
                LVM_GETITEMTEXTW,
                static_cast<WPARAM>(idx),
                reinterpret_cast<LPARAM>(&lvi),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                60,
                &copied)) {
            return {};
        }
        textBuf[kMaxChars - 1] = L'\0';
        return std::wstring(textBuf, wcsnlen(textBuf, kMaxChars));
    }

    struct ScopedProcHandle {
        HANDLE h = nullptr;
        ~ScopedProcHandle() {
            if (h) CloseHandle(h);
        }
    } proc{OpenProcess(
        PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_QUERY_LIMITED_INFORMATION,
        FALSE,
        pid)};
    if (!proc.h) {
        return {};
    }

    const bool target32 = isTargetProcess32Bit(proc.h);
    const size_t itemStructSize = target32 ? sizeof(LvItemW32) : sizeof(LVITEMW);
    const size_t textOffset = (itemStructSize + 15u) & ~static_cast<size_t>(15u);
    const size_t totalBytes = textOffset + kMaxChars * sizeof(wchar_t);

    struct ScopedRemoteMem {
        HANDLE hProc = nullptr;
        void* addr = nullptr;
        ~ScopedRemoteMem() {
            if (hProc && addr) {
                VirtualFreeEx(hProc, addr, 0, MEM_RELEASE);
            }
        }
    } remote{proc.h, VirtualAllocEx(proc.h, nullptr, totalBytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)};
    if (!remote.addr) {
        return {};
    }

    const uintptr_t remoteBase = reinterpret_cast<uintptr_t>(remote.addr);
    const uintptr_t remoteTextAddr = remoteBase + textOffset;
    if (target32) {
        if (remoteTextAddr > 0xFFFFFFFFull) {
            return {};
        }
        LvItemW32 lvi32{};
        lvi32.mask = LVIF_TEXT;
        lvi32.iItem = idx;
        lvi32.iSubItem = 0;
        lvi32.pszText = static_cast<uint32_t>(remoteTextAddr);
        lvi32.cchTextMax = static_cast<int>(kMaxChars);
        SIZE_T written = 0;
        if (!WriteProcessMemory(proc.h, remote.addr, &lvi32, sizeof(lvi32), &written) ||
            written != sizeof(lvi32)) {
            return {};
        }
    } else {
        LVITEMW lvi64{};
        lvi64.mask = LVIF_TEXT;
        lvi64.iItem = idx;
        lvi64.iSubItem = 0;
        lvi64.pszText = reinterpret_cast<LPWSTR>(remoteTextAddr);
        lvi64.cchTextMax = static_cast<int>(kMaxChars);
        SIZE_T written = 0;
        if (!WriteProcessMemory(proc.h, remote.addr, &lvi64, sizeof(lvi64), &written) ||
            written != sizeof(lvi64)) {
            return {};
        }
    }

    DWORD_PTR msgRes = 0;
    if (!SendMessageTimeoutW(
            listViewHwnd,
            LVM_GETITEMTEXTW,
            static_cast<WPARAM>(idx),
            reinterpret_cast<LPARAM>(remote.addr),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            60,
            &msgRes)) {
        return {};
    }

    wchar_t localBuf[kMaxChars]{};
    SIZE_T bytesRead = 0;
    if (!ReadProcessMemory(
            proc.h,
            reinterpret_cast<LPCVOID>(remoteTextAddr),
            localBuf,
            sizeof(localBuf),
            &bytesRead) ||
        bytesRead < sizeof(wchar_t)) {
        return {};
    }
    localBuf[kMaxChars - 1] = L'\0';
    return std::wstring(localBuf, wcsnlen(localBuf, kMaxChars));
}

std::wstring QuickLookSelectionRegistry::parseOneCommanderItemName(std::wstring_view rawItemText) {
    if (rawItemText.empty()) return {};
    size_t cut = rawItemText.find_first_of(L"\t\r\n");
    std::wstring s(cut == std::wstring_view::npos ? rawItemText : rawItemText.substr(0, cut));
    while (!s.empty() && std::iswspace(s.front())) s.erase(s.begin());
    while (!s.empty() && std::iswspace(s.back())) s.pop_back();
    if (s.empty() || s == L"." || s == L".." ||
        s.find(L'\\') != std::wstring::npos || s.find(L'/') != std::wstring::npos ||
        s.find(L':') != std::wstring::npos || s.find(L'*') != std::wstring::npos ||
        s.find(L'?') != std::wstring::npos || s.find(L'<') != std::wstring::npos ||
        s.find(L'>') != std::wstring::npos || s.find(L'|') != std::wstring::npos) {
        return {};
    }
    return s;
}

std::wstring QuickLookSelectionRegistry::parseTotalCommanderItemName(std::wstring_view rawItemText) {
    if (rawItemText.empty()) return {};

    // 截断首个 Tab / 换行之后的列元信息（大小/日期/属性）
    size_t cut = rawItemText.find_first_of(L"\t\r\n");
    std::wstring s(cut == std::wstring_view::npos ? rawItemText : rawItemText.substr(0, cut));

    while (!s.empty() && std::iswspace(s.front())) s.erase(s.begin());
    while (!s.empty() && std::iswspace(s.back())) s.pop_back();
    if (s.empty()) return {};

    // 剥离 TC 目录显示方括号 "[SubFolder]" -> "SubFolder"
    if (s.size() >= 2 && s.front() == L'[' && s.back() == L']') {
        s = s.substr(1, s.size() - 2);
        while (!s.empty() && std::iswspace(s.front())) s.erase(s.begin());
        while (!s.empty() && std::iswspace(s.back())) s.pop_back();
    }

    // 过滤目录占位导航项 "." / ".." 以及非法路径分隔符
    if (s.empty() || s == L"." || s == L".." ||
        s.find(L'\\') != std::wstring::npos || s.find(L'/') != std::wstring::npos) {
        return {};
    }
    return s;
}

std::optional<std::wstring> QuickLookSelectionRegistry::resolveItemInCandidateDirectories(
    std::wstring_view itemName,
    const std::vector<std::wstring>& candidateDirs) {
    if (itemName.empty() || candidateDirs.empty()) return std::nullopt;

    std::wstring cleanName(itemName);
    while (!cleanName.empty() && std::iswspace(cleanName.front())) cleanName.erase(cleanName.begin());
    while (!cleanName.empty() && std::iswspace(cleanName.back())) cleanName.pop_back();
    if (cleanName.empty() || cleanName == L"." || cleanName == L"..") {
        return std::nullopt;
    }

    auto joinDir = [](const std::wstring& dir, const std::wstring& name) -> std::wstring {
        if (dir.empty()) return name;
        if (dir.back() == L'\\' || dir.back() == L'/') return dir + name;
        return dir + L"\\" + name;
    };

    // 第 1 轮：精确文件名 / 文件夹名直接命中（O(1) GetFileAttributesW）
    for (const auto& dir : candidateDirs) {
        const std::wstring exact = joinDir(dir, cleanName);
        if (pathExistsFast(exact)) {
            return exact;
        }
    }

    // 第 2 轮：快捷方式 (.lnk / .url) 隐含扩展名命中（桌面图标极常见）
    for (const auto& dir : candidateDirs) {
        for (const wchar_t* ext : {L".lnk", L".url"}) {
            const std::wstring candidate = joinDir(dir, cleanName + ext);
            if (pathExistsFast(candidate)) {
                return candidate;
            }
        }
    }

    // 第 3 轮：Windows 开启「隐藏已知文件扩展名」时，按 stem 大小写不敏感扫描目录（单目录有界保护）
    std::error_code ec;
    for (const auto& dir : candidateDirs) {
        if (!std::filesystem::is_directory(dir, ec)) continue;
        size_t visited = 0;
        for (const auto& entry : std::filesystem::directory_iterator(dir, ec)) {
            if (ec || ++visited > 512) break;
            const std::wstring stem = entry.path().stem().wstring();
            if (_wcsicmp(stem.c_str(), cleanName.c_str()) == 0) {
                return entry.path().wstring();
            }
        }
    }

    return std::nullopt;
}

std::wstring QuickLookSelectionRegistry::resolveDialogKnownFolderDirectory(std::wstring_view specialFolderName) {
    const std::wstring target = detail::sanitizeAndTrimDialogText(specialFolderName);
    if (target.empty()) {
        return {};
    }

    struct KnownFolderSpec {
        const KNOWNFOLDERID* id;
        DialogKnownFolderKind kind;
    };
    static constexpr KnownFolderSpec kSpecs[] = {
        {&FOLDERID_Desktop,   DialogKnownFolderKind::Desktop},
        {&FOLDERID_Documents, DialogKnownFolderKind::Documents},
        {&FOLDERID_Downloads, DialogKnownFolderKind::Downloads},
        {&FOLDERID_Pictures,  DialogKnownFolderKind::Pictures},
        {&FOLDERID_Music,     DialogKnownFolderKind::Music},
        {&FOLDERID_Videos,    DialogKnownFolderKind::Videos},
        {&FOLDERID_Profile,   DialogKnownFolderKind::Profile},
    };

    ScopedStaComGuard com;

    // 轨 1：遍历 Windows KnownFolder 并通过 SHGetFileInfoW(SHGFI_DISPLAYNAME) 匹配当前 OS 语言真实显示名
    for (const auto& spec : kSpecs) {
        const std::wstring path = getKnownFolderW(*spec.id);
        if (path.empty() || !pathExistsFast(path)) continue;

        PIDLIST_ABSOLUTE pidl = nullptr;
        if (SUCCEEDED(SHGetKnownFolderIDList(*spec.id, 0, nullptr, &pidl)) && pidl) {
            PWSTR dispName = nullptr;
            const HRESULT hrName = SHGetNameFromIDList(pidl, SIGDN_NORMALDISPLAY, &dispName);
            CoTaskMemFree(pidl);
            if (SUCCEEDED(hrName) && dispName) {
                const bool matched = (dispName[0] != L'\0') && equalsInsensitiveW(dispName, target);
                CoTaskMemFree(dispName);
                if (matched) {
                    return path;
                }
            }
        }

        const size_t slash = path.find_last_of(L"\\/");
        const std::wstring_view leaf =
            (slash != std::wstring::npos) ? std::wstring_view(path).substr(slash + 1) : std::wstring_view(path);
        if (!leaf.empty() && equalsInsensitiveW(leaf, target)) {
            return path;
        }
    }

    // 轨 2：常见中英文别名兜底（保障跨语种或无桌面 desktop.ini 时同样精准解析）
    const DialogKnownFolderKind aliasKind = matchDialogKnownFolderAlias(target);
    if (aliasKind != DialogKnownFolderKind::None) {
        for (const auto& spec : kSpecs) {
            if (spec.kind == aliasKind) {
                const std::wstring path = getKnownFolderW(*spec.id);
                if (!path.empty() && pathExistsFast(path)) {
                    return path;
                }
                break;
            }
        }
    }

    return {};
}

bool QuickLookSelectionRegistry::canHandleForegroundFast() const noexcept {
    HWND fg = GetForegroundWindow();
    if (!fg || !IsWindow(fg) || IsIconic(fg)) return false;
    HWND fgRoot = GetAncestor(fg, GA_ROOT);
    if (!fgRoot) fgRoot = fg;

    const std::wstring rootClass = getClassNameW(fgRoot);
    const std::wstring procLower = getProcessNameLowerFast(fgRoot);

    const CollectedQuickLookFocus focus = collectQuickLookFocusContext(
        fgRoot, rootClass, /*checkGlobalForegroundThread=*/true);
    if (focus.hasCaret || focus.inMenuMode || focus.blockedByInputOrForeignFocus) {
        return false;
    }

    const uint32_t mask = m_adapterMask.load(std::memory_order_acquire);
    std::lock_guard lock(m_providersMutex);
    for (const auto& provider : m_providers) {
        if (!provider || !provider->isEnabled(mask)) continue;
        if (provider->canHandleFast(
                fgRoot, rootClass, procLower,
                focus.focusHwnd, focus.focusClass,
                focus.hasCaret, focus.inMenuMode)) {
            return true;
        }
    }
    return false;
}

std::optional<std::wstring> QuickLookSelectionRegistry::resolveSelectedFileForForeground() const {
    return resolveSelectedFileForWindow(GetForegroundWindow());
}

std::optional<std::wstring> QuickLookSelectionRegistry::resolveSelectedFileForWindow(HWND fgHwnd) const {
    auto res = resolveSelectedFileExForWindow(fgHwnd);
    if (res.status == QuickLookResolveStatus::MatchedFile && !res.filePath.empty()) {
        return res.filePath;
    }
    return std::nullopt;
}

QuickLookResolveResult QuickLookSelectionRegistry::resolveSelectedFileExForForeground() const {
    return resolveSelectedFileExForWindow(GetForegroundWindow());
}

QuickLookResolveResult QuickLookSelectionRegistry::resolveSelectedFileExForWindow(HWND fgHwnd) const {
    QuickLookResolveResult out{};
    if (!fgHwnd || !IsWindow(fgHwnd) || IsIconic(fgHwnd)) return out;
    HWND fgRoot = GetAncestor(fgHwnd, GA_ROOT);
    if (!fgRoot) fgRoot = fgHwnd;

    const std::wstring rootClass = getClassNameW(fgRoot);
    const std::wstring procLower = getProcessNameLowerFast(fgRoot);

    const HWND curFg = GetForegroundWindow();
    HWND curFgRoot = curFg ? GetAncestor(curFg, GA_ROOT) : nullptr;
    if (!curFgRoot) curFgRoot = curFg;
    const bool isCurrentForeground = (curFgRoot == fgRoot);

    const CollectedQuickLookFocus focus = collectQuickLookFocusContext(
        fgRoot, rootClass, /*checkGlobalForegroundThread=*/isCurrentForeground);
    if (focus.hasCaret || focus.inMenuMode || focus.blockedByInputOrForeignFocus) {
        return out;
    }

    const uint32_t mask = m_adapterMask.load(std::memory_order_acquire);
    std::vector<std::shared_ptr<IQuickLookSelectionProvider>> matched;
    {
        std::lock_guard lock(m_providersMutex);
        for (const auto& provider : m_providers) {
            if (!provider || !provider->isEnabled(mask)) continue;
            if (provider->canHandleFast(
                    fgRoot, rootClass, procLower,
                    focus.focusHwnd, focus.focusClass,
                    focus.hasCaret, focus.inMenuMode)) {
                matched.push_back(provider);
            }
        }
    }

    for (const auto& provider : matched) {
        try {
            QuickLookResolveResult res = provider->resolveSelectedFileEx(fgRoot);
            if (res.status == QuickLookResolveStatus::MatchedFile && !res.filePath.empty()) {
                return res;
            }
            if (res.status == QuickLookResolveStatus::TextInputFocused) {
                return res;
            }
        } catch (const std::exception& ex) {
            LOG_WARN("QuickLookSelectionRegistry: provider {} threw exception: {}", provider->id(), ex.what());
        } catch (...) {
            LOG_WARN("QuickLookSelectionRegistry: provider {} threw unknown exception", provider->id());
        }
    }
    return out;
}

}  // namespace tools3000::core
