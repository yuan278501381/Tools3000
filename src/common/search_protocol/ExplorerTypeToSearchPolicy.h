#ifndef TOOLS3000_COMMON_SEARCH_PROTOCOL_EXPLORER_TYPE_TO_SEARCH_POLICY_H
#define TOOLS3000_COMMON_SEARCH_PROTOCOL_EXPLORER_TYPE_TO_SEARCH_POLICY_H

#include <cctype>
#include <cstddef>
#include <cstdint>
#include <cwctype>
#include <string_view>

namespace tools3000::search_protocol {

/// 仅接受纯策略所需的虚拟键码常量，避免头文件强耦合 <windows.h> 以便离线单测
struct ExplorerVirtualKey {
    static constexpr uint32_t kSpace      = 0x20;
    static constexpr uint32_t kProcessKey = 0xE5;
    static constexpr uint32_t kOemMinus   = 0xBD;
    static constexpr uint32_t kDigit0     = 0x30;
    static constexpr uint32_t kDigit9     = 0x39;
    static constexpr uint32_t kKeyA       = 0x41;
    static constexpr uint32_t kKeyZ       = 0x5A;
};

/// 默认严格关闭：100% 尊重 Windows 资源管理器原生首字母定位肌肉记忆，仅在用户主动开启后按需接管
inline constexpr bool kDefaultExplorerTypeToSearchEnabled = false;

struct ExplorerTypeToSearchContext {
    bool featureEnabled = true;
    bool settingEnabled = kDefaultExplorerTypeToSearchEnabled;
    bool isKeyDown = false;
    bool isInjected = false;
    bool ctrlDown = false;
    bool altDown = false;
    bool winDown = false;
    bool shiftDown = false;
    bool capsLockOn = false;
    bool isExplorerHostWindow = false;
    bool isFileListFocus = false;
    bool isFullscreenBypassed = false;
    bool isOwnOverlayForeground = false;
};

struct ExplorerTypeToSearchDecision {
    bool shouldTrigger = false;
    char starterChar = '\0';
};

inline bool equalsIgnoreCaseAsciiWide(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) {
        return false;
    }
    for (size_t i = 0; i < a.size(); ++i) {
        const wchar_t ca = (a[i] >= L'A' && a[i] <= L'Z') ? static_cast<wchar_t>(a[i] + (L'a' - L'A')) : a[i];
        const wchar_t cb = (b[i] >= L'A' && b[i] <= L'Z') ? static_cast<wchar_t>(b[i] + (L'a' - L'A')) : b[i];
        if (ca != cb) {
            return false;
        }
    }
    return true;
}

inline bool startsWithIgnoreCaseAsciiWide(std::wstring_view text, std::wstring_view prefix) noexcept {
    if (text.size() < prefix.size()) {
        return false;
    }
    return equalsIgnoreCaseAsciiWide(text.substr(0, prefix.size()), prefix);
}

/// 严格白名单：仅匹配 Windows 资源管理器主窗口（排除桌面 Progman/WorkerW 与 #32770 对话框）
inline bool isExplorerHostWindowClass(std::wstring_view rootClassName) noexcept {
    return equalsIgnoreCaseAsciiWide(rootClassName, L"CabinetWClass") ||
           equalsIgnoreCaseAsciiWide(rootClassName, L"ExploreWClass");
}

/// 严格排除可能承载文本输入、重命名、地址栏、搜索框或弹出菜单的控件类名
inline bool isExplorerTextInputOrPopupClass(std::wstring_view className) noexcept {
    if (className.empty()) {
        return true;
    }
    if (equalsIgnoreCaseAsciiWide(className, L"Edit") ||
        startsWithIgnoreCaseAsciiWide(className, L"RichEdit") ||
        equalsIgnoreCaseAsciiWide(className, L"ComboBox") ||
        equalsIgnoreCaseAsciiWide(className, L"ComboBoxEx32") ||
        equalsIgnoreCaseAsciiWide(className, L"AutoSuggestBox") ||
        equalsIgnoreCaseAsciiWide(className, L"SearchEditBoxWrapperClass") ||
        equalsIgnoreCaseAsciiWide(className, L"Breadcrumb Parent") ||
        equalsIgnoreCaseAsciiWide(className, L"ToolbarWindow32") ||
        equalsIgnoreCaseAsciiWide(className, L"SysTreeView32") ||
        equalsIgnoreCaseAsciiWide(className, L"Windows.UI.Core.CoreWindow") ||
        equalsIgnoreCaseAsciiWide(className, L"XamlExplorerHostIslandWindow") ||
        equalsIgnoreCaseAsciiWide(className, L"Windows.UI.Input.InputSite.WindowClass") ||
        equalsIgnoreCaseAsciiWide(className, L"#32768")) {
        return true;
    }
    return false;
}

/// 判断焦点控件是否位于 Explorer 的文件列表视图内部（DirectUIHWND / SysListView32 且祖先含 SHELLDLL_DefView）
inline bool isExplorerFileListFocus(
    std::wstring_view focusClassName,
    const std::wstring_view* ancestorClasses,
    size_t ancestorCount,
    bool hasActiveCaret,
    bool inMenuMode) noexcept {
    if (hasActiveCaret || inMenuMode) {
        return false;
    }
    if (isExplorerTextInputOrPopupClass(focusClassName)) {
        return false;
    }

    const bool isFileListLeaf =
        equalsIgnoreCaseAsciiWide(focusClassName, L"DirectUIHWND") ||
        equalsIgnoreCaseAsciiWide(focusClassName, L"SysListView32");
    if (!isFileListLeaf) {
        return false;
    }

    bool hasShellDefView = false;
    if (ancestorClasses != nullptr) {
        for (size_t i = 0; i < ancestorCount; ++i) {
            if (isExplorerTextInputOrPopupClass(ancestorClasses[i])) {
                return false;
            }
            if (equalsIgnoreCaseAsciiWide(ancestorClasses[i], L"SHELLDLL_DefView")) {
                hasShellDefView = true;
            }
        }
    }
    return hasShellDefView;
}

/// 解析直接打字起始字符（严格放行空格给 QuickLook、放行 VK_PROCESSKEY 给 IME、仅接受纯字母/数字/-/_）
inline char resolveExplorerDirectTypeStarterChar(uint32_t vkCode, bool shiftDown, bool capsLockOn) noexcept {
    if (vkCode == ExplorerVirtualKey::kSpace || vkCode == ExplorerVirtualKey::kProcessKey) {
        return '\0';
    }
    if (vkCode >= ExplorerVirtualKey::kKeyA && vkCode <= ExplorerVirtualKey::kKeyZ) {
        const bool upper = (shiftDown != capsLockOn);
        const char base = upper ? 'A' : 'a';
        return static_cast<char>(base + (vkCode - ExplorerVirtualKey::kKeyA));
    }
    if (vkCode >= ExplorerVirtualKey::kDigit0 && vkCode <= ExplorerVirtualKey::kDigit9) {
        if (shiftDown) {
            return '\0';
        }
        return static_cast<char>('0' + (vkCode - ExplorerVirtualKey::kDigit0));
    }
    if (vkCode == ExplorerVirtualKey::kOemMinus) {
        return shiftDown ? '_' : '-';
    }
    return '\0';
}

/// 单一事实源总判定：是否应拦截该首击并自动呼出 Tools3000 搜索（锁定当前 Explorer 文件夹）
inline ExplorerTypeToSearchDecision evaluateExplorerTypeToSearch(
    uint32_t vkCode,
    const ExplorerTypeToSearchContext& ctx) noexcept {
    ExplorerTypeToSearchDecision out{};
    if (!ctx.featureEnabled || !ctx.settingEnabled) {
        return out;
    }
    if (!ctx.isKeyDown || ctx.isInjected) {
        return out;
    }
    if (ctx.ctrlDown || ctx.altDown || ctx.winDown) {
        return out;
    }
    if (ctx.isFullscreenBypassed || ctx.isOwnOverlayForeground) {
        return out;
    }
    if (!ctx.isExplorerHostWindow || !ctx.isFileListFocus) {
        return out;
    }
    const char ch = resolveExplorerDirectTypeStarterChar(vkCode, ctx.shiftDown, ctx.capsLockOn);
    if (ch == '\0') {
        return out;
    }
    out.shouldTrigger = true;
    out.starterChar = ch;
    return out;
}

} // namespace tools3000::search_protocol

#endif // TOOLS3000_COMMON_SEARCH_PROTOCOL_EXPLORER_TYPE_TO_SEARCH_POLICY_H
