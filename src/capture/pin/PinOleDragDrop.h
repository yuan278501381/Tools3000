#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinOleDragDrop — 贴图原生 OLE 文件与文本智能双轨拖出引擎
//                  (IDropSource + IDataObject + DoDragDrop + 安全兜底粘贴)
//
// 职责:
//   1. PinDropSource (IDropSource)：支持左键 (MK_LBUTTON) 与右键 (MK_RBUTTON) 拖拽发起，
//      支持 Esc 与反键取消，提供非 OLE 输入框落点安全光标提示；
//   2. PinFileDataObject (IDataObject)：单本地文件 CF_HDROP + TYMED_HGLOBAL，
//      用于图片/已标注贴图/原 GIF 动图拖出；
//   3. isFileContainerWindow / PinTextDataObject (IDataObject)：落点感知动态格式协商——
//      - 悬停于文件容器（资源管理器、桌面 SHELLDLL_DefView、DOpus/TC/Files/OneCommander/
//        XYplorer/Q-Dir/FreeCommander/Listary/7-Zip/WinRAR 等）时仅暴露 CF_HDROP，
//        并惰性落盘 UTF-8 无 BOM .txt 至 %TEMP%\Tools3000\DragOut\t_<ts>_<seq>\<name>.txt；
//      - 悬停于非文件容器（微信/QQ/浏览器/编辑器/IDE 等）时仅暴露 CF_UNICODETEXT + CF_TEXT，
//        绝不同时暴露 CF_HDROP，防止聊天软件误发 .txt 附件；
//   4. 安全兜底：当文本拖拽在非文件容器的外部安全客户区松手且目标未消费 OLE 数据时，
//      执行剪贴板无损备份/恢复 + 单击激活落点 + 粘贴快捷键兜底；
//      若目标已消费 OLE 数据，严格禁止重复粘贴。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINOLEDRAGDROP_H
#define TOOLS3000_CAPTURE_PINOLEDRAGDROP_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/pin/PinFileNamingPolicy.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <wrl/client.h>

#include <opencv2/core.hpp>
#include <opencv2/imgcodecs.hpp>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <cwchar>
#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <utility>
#include <vector>

namespace tools3000::capture {

/// 纯策略常量（杜绝魔术字面量）
namespace PinDragOutConstants {
    inline constexpr float kMinRightDragThresholdPx = 6.0f;
    inline constexpr float kBaseRightDragThresholdDip = 6.0f;
    inline constexpr size_t kMaxTextDragStemCodepoints = 48u;
    inline constexpr size_t kMaxClipboardBackupBytesPerFormat = 32u * 1024u * 1024u;
    inline constexpr ULONG_PTR kInternalMouseInjectedTag = 0x54334B52u;
    inline constexpr ULONG_PTR kInternalKeyboardInjectedTag = 0x54334B42u;
} // namespace PinDragOutConstants

/// 纯策略：判定当前贴图是否应走文本双轨智能拖出
/// （仅当存在原始纯文本、无二次标注覆盖且未处于译图展示态时走文本双轨；否则保留图片/画图心血按图片拖出）
inline constexpr bool shouldUseTextDualTrackDrag(bool hasPinnedSourceText,
                                                 bool hasMarkupElements,
                                                 bool isShowingTranslation) noexcept {
    return hasPinnedSourceText && !hasMarkupElements && !isShowingTranslation;
}

/// 纯策略：计算右键拖动触发阈值（至少 6px，高 DPI 下按比例缩放）
inline float computeRightDragOutThresholdPx(float dpiScale) noexcept {
    const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    return (std::max)(
        PinDragOutConstants::kMinRightDragThresholdPx,
        PinDragOutConstants::kBaseRightDragThresholdDip * safeScale);
}

/// 纯策略：判定右键拖动欧氏距离是否达到启动 OLE 拖出阈值（短点 < 阈值弹菜单，拖动 >= 阈值导出）
inline bool hasExceededRightDragOutThreshold(POINT downScreenPt,
                                             POINT curScreenPt,
                                             float dpiScale) noexcept {
    const float dx = static_cast<float>(curScreenPt.x - downScreenPt.x);
    const float dy = static_cast<float>(curScreenPt.y - downScreenPt.y);
    const float threshold = computeRightDragOutThresholdPx(dpiScale);
    return (dx * dx + dy * dy) >= (threshold * threshold);
}

namespace detail {

inline bool equalsIgnoreCaseAsciiW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        const wchar_t ca = (a[i] >= L'A' && a[i] <= L'Z') ? static_cast<wchar_t>(a[i] - L'A' + L'a') : a[i];
        const wchar_t cb = (b[i] >= L'A' && b[i] <= L'Z') ? static_cast<wchar_t>(b[i] - L'A' + L'a') : b[i];
        if (ca != cb) return false;
    }
    return true;
}

inline std::wstring queryWindowClassNameW(HWND hwnd) noexcept {
    if (!hwnd || !::IsWindow(hwnd)) return {};
    wchar_t buf[128]{};
    const int len = ::GetClassNameW(hwnd, buf, static_cast<int>(std::size(buf)));
    if (len <= 0) return {};
    return std::wstring(buf, static_cast<size_t>(len));
}

inline std::wstring queryProcessExeLowerW(HWND hwnd) noexcept {
    if (!hwnd || !::IsWindow(hwnd)) return {};
    const std::wstring procPath = tools3000::core::WinUtils::getProcessPathFromWindow(hwnd);
    if (procPath.empty()) return {};
    return tools3000::core::WinUtils::toLower(std::filesystem::path(procPath).filename().wstring());
}

inline bool isDesktopShellRootClassW(std::wstring_view className) noexcept {
    return equalsIgnoreCaseAsciiW(className, L"Progman") ||
           equalsIgnoreCaseAsciiW(className, L"WorkerW");
}

inline bool isShellTaskbarOrChromeClassW(std::wstring_view className) noexcept {
    return equalsIgnoreCaseAsciiW(className, L"Shell_TrayWnd") ||
           equalsIgnoreCaseAsciiW(className, L"Shell_SecondaryTrayWnd") ||
           equalsIgnoreCaseAsciiW(className, L"NotifyIconOverflowWindow") ||
           equalsIgnoreCaseAsciiW(className, L"TopLevelWindowForOverflowXamlIsland") ||
           equalsIgnoreCaseAsciiW(className, L"Windows.UI.Core.CoreWindow");
}

inline bool isBrowserProcessExeLowerW(std::wstring_view exeLower) noexcept {
    return equalsIgnoreCaseAsciiW(exeLower, L"chrome.exe") ||
           equalsIgnoreCaseAsciiW(exeLower, L"msedge.exe") ||
           equalsIgnoreCaseAsciiW(exeLower, L"brave.exe") ||
           equalsIgnoreCaseAsciiW(exeLower, L"vivaldi.exe") ||
           equalsIgnoreCaseAsciiW(exeLower, L"arc.exe") ||
           equalsIgnoreCaseAsciiW(exeLower, L"opera.exe") ||
           equalsIgnoreCaseAsciiW(exeLower, L"firefox.exe") ||
           equalsIgnoreCaseAsciiW(exeLower, L"zen.exe") ||
           equalsIgnoreCaseAsciiW(exeLower, L"waterfox.exe");
}

enum class PinFallbackPasteShortcut : uint8_t {
    CtrlV = 0,
    CtrlShiftV = 1,
    ShiftInsert = 2,
};

inline PinFallbackPasteShortcut classifyTerminalPasteShortcut(
    std::wstring_view rootClassName,
    std::wstring_view exeLower,
    bool& outIsTerminal) noexcept {
    outIsTerminal = true;
    if (equalsIgnoreCaseAsciiW(rootClassName, L"CASCADIA_HOSTING_WINDOW_CLASS") ||
        equalsIgnoreCaseAsciiW(rootClassName, L"org.wezfurlong.wezterm") ||
        equalsIgnoreCaseAsciiW(rootClassName, L"WarpTerminal") ||
        equalsIgnoreCaseAsciiW(exeLower, L"windowsterminal.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"wt.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"openconsole.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"wezterm-gui.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"alacritty.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"kitty.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"warp.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"tabby.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"hyper.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"rio.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"ghostty.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"windterm.exe")) {
        return PinFallbackPasteShortcut::CtrlShiftV;
    }
    if (equalsIgnoreCaseAsciiW(rootClassName, L"mintty") ||
        equalsIgnoreCaseAsciiW(rootClassName, L"PuTTY") ||
        equalsIgnoreCaseAsciiW(exeLower, L"mintty.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"putty.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"xshell.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"mobaxterm.exe")) {
        return PinFallbackPasteShortcut::ShiftInsert;
    }
    if (equalsIgnoreCaseAsciiW(rootClassName, L"ConsoleWindowClass") ||
        equalsIgnoreCaseAsciiW(rootClassName, L"VirtualConsoleClass") ||
        equalsIgnoreCaseAsciiW(exeLower, L"conhost.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"cmd.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"powershell.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"pwsh.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"conemu64.exe") ||
        equalsIgnoreCaseAsciiW(exeLower, L"conemu.exe")) {
        return PinFallbackPasteShortcut::CtrlV;
    }
    outIsTerminal = false;
    return PinFallbackPasteShortcut::CtrlV;
}

inline bool isPointNearRectPx(POINT pt, const RECT& rc, int padPx) noexcept {
    return rc.right > rc.left && rc.bottom > rc.top &&
           pt.x >= rc.left - padPx && pt.x <= rc.right + padPx &&
           pt.y >= rc.top - padPx && pt.y <= rc.bottom + padPx;
}

} // namespace detail

/// 纯策略：判定子控件类名是否为原生文本编辑框（如桌面/资源管理器 F2 重命名 Edit 框）
inline bool isInlineTextEditChildClass(std::wstring_view childClassName) noexcept {
    return detail::equalsIgnoreCaseAsciiW(childClassName, L"Edit") ||
           detail::equalsIgnoreCaseAsciiW(childClassName, L"RichEdit20W") ||
           detail::equalsIgnoreCaseAsciiW(childClassName, L"RichEdit20A") ||
           detail::equalsIgnoreCaseAsciiW(childClassName, L"RICHEDIT50W") ||
           detail::equalsIgnoreCaseAsciiW(childClassName, L"RichEditD2DPT") ||
           detail::equalsIgnoreCaseAsciiW(childClassName, L"Scintilla") ||
           detail::equalsIgnoreCaseAsciiW(childClassName, L"DirectUIEdit");
}

/// 纯策略：识别常见文件容器窗口（资源管理器、桌面 SHELLDLL_DefView、第三方文件管理器及归档窗）。
/// 绝不将裸 explorer.exe（可能为任务栏/开始菜单）或桌面无 DefView 态误判为文件容器。
inline bool isFileContainerWindow(std::wstring_view className,
                                  std::wstring_view exeLower,
                                  bool isDesktopShellWithDefView) noexcept {
    // 1. Windows 桌面（仅当挂载 SHELLDLL_DefView 且当前非桌面图标重命名 Edit 态）
    if (isDesktopShellWithDefView && detail::isDesktopShellRootClassW(className)) {
        return true;
    }

    // 2. 明确文件容器窗口类名（Windows Explorer / Directory Opus / Total Commander / WinRAR / 7-Zip）
    if (detail::equalsIgnoreCaseAsciiW(className, L"CabinetWClass") ||
        detail::equalsIgnoreCaseAsciiW(className, L"ExploreWClass") ||
        detail::equalsIgnoreCaseAsciiW(className, L"dopus.lister") ||
        detail::equalsIgnoreCaseAsciiW(className, L"TTOTAL_CMD") ||
        detail::equalsIgnoreCaseAsciiW(className, L"WinRarWindow")) {
        return true;
    }
    if (detail::equalsIgnoreCaseAsciiW(className, L"FM") &&
        (exeLower.empty() || detail::equalsIgnoreCaseAsciiW(exeLower, L"7zfm.exe"))) {
        return true;
    }

    // 3. 明确第三方文件管理器与归档管理器进程名
    static constexpr std::array<std::wstring_view, 17> kFileManagerExes = {
        L"dopus.exe",
        L"totalcmd.exe",
        L"totalcmd64.exe",
        L"files.exe",
        L"onecommander.exe",
        L"xyplorer.exe",
        L"q-dir.exe",
        L"q-dir_x64.exe",
        L"freecommander.exe",
        L"freecommanderxe.exe",
        L"listary.exe",
        L"7zfm.exe",
        L"winrar.exe",
        L"bandizip.exe",
        L"doublecmd.exe",
        L"multicommander.exe",
        L"peazip.exe",
    };
    for (const auto& candidate : kFileManagerExes) {
        if (detail::equalsIgnoreCaseAsciiW(exeLower, candidate)) {
            return true;
        }
    }
    if (detail::equalsIgnoreCaseAsciiW(exeLower, L"explorer++.exe")) {
        return true;
    }

    return false;
}

/// 纯策略：判定文本双轨拖出结束时是否应启用安全粘贴兜底
/// 铁律：只要目标已消费 OLE 数据（effect != DROPEFFECT_NONE 或 oleTextRead / oleFileRead）
/// 或用户按 Esc/反键取消，或落点在文件容器/非安全客户区，严禁触发 Ctrl+V 兜底，杜绝双次粘贴！
inline constexpr bool shouldEngageTextDropPasteFallback(HRESULT dragHr,
                                                        DWORD effect,
                                                        bool cancelledByUser,
                                                        bool releasedDragButton,
                                                        bool oleTextRead,
                                                        bool oleFileRead,
                                                        bool isOverFileContainer,
                                                        bool isSafeExternalClient) noexcept {
    if (dragHr != DRAGDROP_S_DROP) {
        return false;
    }
    if (cancelledByUser || !releasedDragButton) {
        return false;
    }
    if (effect != DROPEFFECT_NONE || oleTextRead || oleFileRead) {
        return false;
    }
    if (isOverFileContainer || !isSafeExternalClient) {
        return false;
    }
    return true;
}

/// 纯策略：为文本贴图 .txt 拖出提取安全文件名主干（不含 .txt 后缀，UTF-8）
/// 优先级：自定义备注 > 正文首行非空白内容清洗限长；若均为空则返回空串由调用方回退默认名。
inline std::string deriveTextDragFileStemUtf8(std::wstring_view text,
                                              std::string_view preferredNoteUtf8 = {}) {
    auto finalizeStem = [](std::string stem, size_t maxCodepoints) -> std::string {
        if (stem.empty()) return {};
        stem = PinFileNamingPolicy::truncateUtf8Codepoints(stem, maxCodepoints);
        size_t b = 0;
        while (b < stem.size() && (stem[b] == ' ' || stem[b] == '.' || stem[b] == '_')) ++b;
        size_t e = stem.size();
        while (e > b && (stem[e - 1] == ' ' || stem[e - 1] == '.' || stem[e - 1] == '_')) --e;
        stem = stem.substr(b, e - b);
        if (stem.empty()) return {};
        if (PinFileNamingPolicy::isWindowsReservedDeviceName(stem)) {
            stem.push_back('_');
        }
        return stem;
    };

    const std::string safeNote = PinFileNamingPolicy::sanitizeNoteForFilename(preferredNoteUtf8);
    if (!safeNote.empty()) {
        return finalizeStem(safeNote, PinFileNamingPolicy::kMaxFilenameCodepoints);
    }

    // 扫描正文首个非空白行
    size_t pos = 0;
    const size_t n = text.size();
    std::wstring firstNonEmptyLine;
    while (pos < n) {
        size_t lineEnd = pos;
        while (lineEnd < n && text[lineEnd] != L'\r' && text[lineEnd] != L'\n') {
            ++lineEnd;
        }
        std::wstring_view line = text.substr(pos, lineEnd - pos);
        auto isBlankChar = [](wchar_t ch) noexcept -> bool {
            return ch == L' ' || ch == L'\t' || ch == L'\v' || ch == L'\f' || ch == L'\u3000';
        };
        while (!line.empty() && isBlankChar(line.front())) line.remove_prefix(1);
        while (!line.empty() && isBlankChar(line.back())) line.remove_suffix(1);
        if (!line.empty()) {
            firstNonEmptyLine.assign(line.begin(), line.end());
            break;
        }
        pos = lineEnd;
        while (pos < n && (text[pos] == L'\r' || text[pos] == L'\n')) {
            ++pos;
        }
    }

    if (firstNonEmptyLine.empty()) {
        return {};
    }
    const std::string lineUtf8 = tools3000::core::WinUtils::wstringToUtf8(firstNonEmptyLine);
    const std::string safeLine = PinFileNamingPolicy::sanitizeNoteForFilename(lineUtf8);
    return finalizeStem(safeLine, PinDragOutConstants::kMaxTextDragStemCodepoints);
}

namespace detail {

inline bool isDesktopActivelyRenamingAtPoint(HWND desktopRootHwnd, POINT screenPt) noexcept {
    if (!desktopRootHwnd || !::IsWindow(desktopRootHwnd)) return false;
    const DWORD tid = ::GetWindowThreadProcessId(desktopRootHwnd, nullptr);
    if (tid == 0) return false;
    GUITHREADINFO gti{};
    gti.cbSize = sizeof(gti);
    if (!::GetGUIThreadInfo(tid, &gti) || !gti.hwndFocus || !::IsWindow(gti.hwndFocus)) {
        return false;
    }
    const std::wstring focusCls = queryWindowClassNameW(gti.hwndFocus);
    if (!isInlineTextEditChildClass(focusCls)) {
        return false;
    }
    RECT editRc{};
    if (!::GetWindowRect(gti.hwndFocus, &editRc)) {
        return false;
    }
    const float dpi = std::clamp(tools3000::core::WinUtils::getUiScale(desktopRootHwnd), 1.0f, 4.0f);
    const int padPx = static_cast<int>(std::lround(18.0f * dpi));
    return isPointNearRectPx(screenPt, editRc, padPx);
}

inline bool hasDesktopDefViewShellLayer(HWND hitHwnd, HWND rootHwnd, POINT screenPt) noexcept {
    if (!rootHwnd || !::IsWindow(rootHwnd)) return false;
    const std::wstring rootCls = queryWindowClassNameW(rootHwnd);
    if (!isDesktopShellRootClassW(rootCls)) return false;

    // 桌面图标 F2 重命名态绝不视作文件容器，确保能向重命名框拖入纯文本
    if (isDesktopActivelyRenamingAtPoint(rootHwnd, screenPt)) {
        return false;
    }

    // 沿命中链检查 SHELLDLL_DefView，或直接探测顶层子窗 SHELLDLL_DefView
    HWND walk = hitHwnd;
    for (int depth = 0; depth < 6 && walk && ::IsWindow(walk); ++depth) {
        const std::wstring cls = queryWindowClassNameW(walk);
        if (equalsIgnoreCaseAsciiW(cls, L"SHELLDLL_DefView")) {
            return true;
        }
        if (walk == rootHwnd) break;
        walk = ::GetParent(walk);
    }
    return ::FindWindowExW(rootHwnd, nullptr, L"SHELLDLL_DefView", nullptr) != nullptr;
}

inline bool isCursorOverSourceWindow(HWND sourcePinHwnd, POINT screenPt) noexcept {
    if (!sourcePinHwnd || !::IsWindow(sourcePinHwnd)) return false;
    HWND hit = ::WindowFromPoint(screenPt);
    if (!hit || !::IsWindow(hit)) return false;
    HWND root = ::GetAncestor(hit, GA_ROOT);
    if (!root) root = hit;
    return hit == sourcePinHwnd || root == sourcePinHwnd || ::IsChild(sourcePinHwnd, hit);
}

/// 实时探测指定屏幕坐标是否正悬停在文件容器窗口上
inline bool isPointOverFileContainerWindow(POINT screenPt, HWND sourcePinHwnd) noexcept {
    HWND hit = ::WindowFromPoint(screenPt);
    if (!hit || !::IsWindow(hit)) return false;
    HWND root = ::GetAncestor(hit, GA_ROOT);
    if (!root) root = hit;
    if (sourcePinHwnd && (hit == sourcePinHwnd || root == sourcePinHwnd || ::IsChild(sourcePinHwnd, hit))) {
        return false;
    }

    // 若命中文件管理器内部的原生文本编辑框（如 F2 重命名 / 传统地址栏 Edit），走纯文本而非文件容器
    const std::wstring hitCls = queryWindowClassNameW(hit);
    if (isInlineTextEditChildClass(hitCls)) {
        return false;
    }

    const std::wstring rootCls = queryWindowClassNameW(root);
    if (isShellTaskbarOrChromeClassW(rootCls)) {
        return false;
    }

    const bool hasDefView = hasDesktopDefViewShellLayer(hit, root, screenPt);
    const std::wstring exeLower = queryProcessExeLowerW(root);
    return isFileContainerWindow(rootCls, exeLower, hasDefView);
}

inline bool isCursorOverFileContainerWindow(HWND sourcePinHwnd) noexcept {
    POINT pt{};
    if (!::GetCursorPos(&pt)) return false;
    return isPointOverFileContainerWindow(pt, sourcePinHwnd);
}

struct SafeExternalTextDropTarget {
    HWND rootHwnd = nullptr;
    bool inClientArea = false;
    bool isTerminal = false;
    bool isWebHost = false;
    bool preserveNativeEdit = false;
    PinFallbackPasteShortcut shortcut = PinFallbackPasteShortcut::CtrlV;
};

inline LPARAM packScreenPointToLParam(POINT pt) noexcept {
    const uint32_t ux = static_cast<uint16_t>(static_cast<int16_t>(std::clamp(pt.x, -32768L, 32767L)));
    const uint32_t uy = static_cast<uint16_t>(static_cast<int16_t>(std::clamp(pt.y, -32768L, 32767L)));
    return static_cast<LPARAM>(ux | (uy << 16));
}

inline bool isSafeClientHitTestCode(LRESULT hitCode, bool deepInsideBody) noexcept {
    switch (hitCode) {
        case HTCLIENT:
            return true;
        case HTTRANSPARENT:
        case HTNOWHERE:
            return deepInsideBody;
        default:
            return false;
    }
}

/// 解析文本双轨安全兜底落点：仅放行外部非文件容器应用的安全客户区，
/// 严防误操作自身窗口、桌面空白、任务栏、标题栏或窗口边框/系统按钮区。
inline SafeExternalTextDropTarget resolveSafeExternalTextDropTarget(
    POINT screenPt,
    HWND sourcePinHwnd) noexcept {
    SafeExternalTextDropTarget out{};
    HWND hit = ::WindowFromPoint(screenPt);
    if (!hit || !::IsWindow(hit)) return out;
    HWND root = ::GetAncestor(hit, GA_ROOT);
    if (!root) root = hit;

    if (sourcePinHwnd && (hit == sourcePinHwnd || root == sourcePinHwnd || ::IsChild(sourcePinHwnd, hit))) {
        return out;
    }
    DWORD targetPid = 0;
    ::GetWindowThreadProcessId(root, &targetPid);
    if (targetPid == 0 || targetPid == ::GetCurrentProcessId()) {
        return out;
    }

    const std::wstring rootCls = queryWindowClassNameW(root);
    if (isShellTaskbarOrChromeClassW(rootCls)) {
        return out;
    }

    const std::wstring hitCls = queryWindowClassNameW(hit);
    const bool hitNativeEdit = isInlineTextEditChildClass(hitCls);

    // 桌面仅在图标重命名 Edit 激活且落点命中时放行，桌面空白严禁触发粘贴兜底
    if (isDesktopShellRootClassW(rootCls)) {
        if (hitNativeEdit || isDesktopActivelyRenamingAtPoint(root, screenPt)) {
            out.rootHwnd = root;
            out.inClientArea = true;
            out.preserveNativeEdit = true;
        }
        return out;
    }

    // 文件容器空白区不应走文本粘贴兜底（但命中其内部原生 Edit 框时放行）
    const std::wstring exeLower = queryProcessExeLowerW(root);
    if (!hitNativeEdit && isFileContainerWindow(rootCls, exeLower, false)) {
        return out;
    }

    out.rootHwnd = root;
    out.shortcut = classifyTerminalPasteShortcut(rootCls, exeLower, out.isTerminal);

    const bool isChromiumWidget = equalsIgnoreCaseAsciiW(rootCls, L"Chrome_WidgetWin_1");
    const bool isMozillaWidget = equalsIgnoreCaseAsciiW(rootCls, L"MozillaWindowClass");
    out.isWebHost = isChromiumWidget || isMozillaWidget || isBrowserProcessExeLowerW(exeLower);

    if (hitNativeEdit) {
        out.inClientArea = true;
        out.preserveNativeEdit = (::GetForegroundWindow() == root);
        return out;
    }

    RECT rc{};
    if (!::GetWindowRect(root, &rc)) {
        return out;
    }

    const float dpi = std::clamp(tools3000::core::WinUtils::getUiScale(root), 1.0f, 4.0f);
    const LONG edgeMargin = static_cast<LONG>(std::lround(7.0f * dpi));
    const LONG topBarGuard = static_cast<LONG>(std::lround((out.isWebHost ? 40.0f : 38.0f) * dpi));
    const LONG winBtnsWidth = static_cast<LONG>(std::lround(150.0f * dpi));
    const LONG winBtnsHeight = static_cast<LONG>(std::lround(42.0f * dpi));

    const bool insideOuterSafeBounds =
        (screenPt.x > rc.left + edgeMargin && screenPt.x < rc.right - edgeMargin &&
         screenPt.y > rc.top + edgeMargin && screenPt.y < rc.bottom - edgeMargin);
    const bool inTopRightWindowControls =
        (screenPt.x >= rc.right - winBtnsWidth && screenPt.y <= rc.top + winBtnsHeight);

    if (!insideOuterSafeBounds || inTopRightWindowControls) {
        return out;
    }

    const bool deepInsideBody = (screenPt.y > rc.top + topBarGuard);
    if ((isChromiumWidget || isMozillaWidget) && deepInsideBody) {
        out.inClientArea = true;
        return out;
    }

    const LPARAM hitLParam = packScreenPointToLParam(screenPt);
    HWND queryTarget = (hit != root &&
                        !equalsIgnoreCaseAsciiW(hitCls, L"DRAG_BAR_WINDOW_CLASS") &&
                        !equalsIgnoreCaseAsciiW(hitCls, L"NonClientIslandWindow"))
                           ? hit
                           : root;
    DWORD_PTR hitTest = HTCLIENT;
    if (::SendMessageTimeoutW(
            queryTarget,
            WM_NCHITTEST,
            0,
            hitLParam,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            50,
            &hitTest) != 0) {
        out.inClientArea = isSafeClientHitTestCode(static_cast<LRESULT>(hitTest), deepInsideBody);
    } else {
        out.inClientArea = deepInsideBody;
    }
    return out;
}

class ScopedOleInit {
public:
    ScopedOleInit() noexcept {
        const HRESULT hr = ::OleInitialize(nullptr);
        if (hr == S_OK || hr == S_FALSE) {
            m_shouldUninit = true;
            m_ready = true;
        } else {
            m_shouldUninit = false;
            m_ready = false;
        }
    }

    ~ScopedOleInit() noexcept {
        if (m_shouldUninit) {
            ::OleUninitialize();
        }
    }

    ScopedOleInit(const ScopedOleInit&) = delete;
    ScopedOleInit& operator=(const ScopedOleInit&) = delete;

    bool ready() const noexcept { return m_ready; }

private:
    bool m_shouldUninit = false;
    bool m_ready = false;
};

inline bool writeAllBytesToFileW(const std::wstring& path, const void* data, size_t sizeBytes) noexcept {
    if (path.empty() || (!data && sizeBytes > 0)) return false;
    HANDLE hFile = ::CreateFileW(
        path.c_str(),
        GENERIC_WRITE,
        FILE_SHARE_READ,
        nullptr,
        CREATE_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }
    bool ok = true;
    const auto* bytes = static_cast<const uint8_t*>(data);
    size_t offset = 0;
    while (offset < sizeBytes) {
        const size_t remaining = sizeBytes - offset;
        const DWORD chunk = static_cast<DWORD>(remaining > 0x40000000u ? 0x40000000u : remaining);
        DWORD written = 0;
        if (!::WriteFile(hFile, bytes + offset, chunk, &written, nullptr) || written == 0) {
            ok = false;
            break;
        }
        offset += written;
    }
    ::CloseHandle(hFile);
    return ok;
}

inline bool writeAllBytesToFileW(const std::wstring& path, const std::vector<uint8_t>& data) noexcept {
    if (data.empty()) return false;
    return writeAllBytesToFileW(path, data.data(), data.size());
}

inline void cleanupExpiredDragOutFiles(const std::filesystem::path& dir) noexcept {
    std::error_code ec;
    if (!std::filesystem::exists(dir, ec)) return;
    const auto now = std::filesystem::file_time_type::clock::now();
    constexpr auto kMaxAge = std::chrono::hours(2);

    for (auto it = std::filesystem::directory_iterator(dir, ec);
         !ec && it != std::filesystem::directory_iterator();
         it.increment(ec)) {
        std::error_code itemEc;
        const auto mtime = it->last_write_time(itemEc);
        if (itemEc || !(now > mtime && (now - mtime) > kMaxAge)) continue;
        const std::wstring name = it->path().filename().wstring();
        if (it->is_regular_file(itemEc) && !itemEc && name.rfind(L"Tools3000_Pin_", 0) == 0) {
            std::filesystem::remove(it->path(), itemEc);
        } else if (it->is_directory(itemEc) && !itemEc &&
                   (name.rfind(L"n_", 0) == 0 || name.rfind(L"t_", 0) == 0)) {
            std::filesystem::remove_all(it->path(), itemEc);
        }
    }
}

inline HGLOBAL allocDropFilesHGlobal(const std::wstring& filePath) noexcept {
    if (filePath.empty()) return nullptr;
    const size_t pathCharsWithDoubleNull = filePath.size() + 2u;
    const size_t totalBytes = sizeof(DROPFILES) + pathCharsWithDoubleNull * sizeof(wchar_t);

    HGLOBAL hGlobal = ::GlobalAlloc(GHND | GMEM_SHARE, totalBytes);
    if (!hGlobal) return nullptr;

    void* mem = ::GlobalLock(hGlobal);
    if (!mem) {
        ::GlobalFree(hGlobal);
        return nullptr;
    }

    auto* dropFiles = static_cast<DROPFILES*>(mem);
    dropFiles->pFiles = static_cast<DWORD>(sizeof(DROPFILES));
    dropFiles->pt = {0, 0};
    dropFiles->fNC = FALSE;
    dropFiles->fWide = TRUE;

    auto* pathDst = reinterpret_cast<wchar_t*>(static_cast<uint8_t*>(mem) + sizeof(DROPFILES));
    std::wmemcpy(pathDst, filePath.c_str(), filePath.size());
    pathDst[filePath.size()] = L'\0';
    pathDst[filePath.size() + 1u] = L'\0';

    ::GlobalUnlock(hGlobal);
    return hGlobal;
}

inline HGLOBAL allocUnicodeTextHGlobal(const std::wstring& text) noexcept {
    const size_t totalBytes = (text.size() + 1u) * sizeof(wchar_t);
    HGLOBAL hGlobal = ::GlobalAlloc(GHND | GMEM_SHARE, totalBytes);
    if (!hGlobal) return nullptr;
    auto* dst = static_cast<wchar_t*>(::GlobalLock(hGlobal));
    if (!dst) {
        ::GlobalFree(hGlobal);
        return nullptr;
    }
    if (!text.empty()) {
        std::wmemcpy(dst, text.c_str(), text.size());
    }
    dst[text.size()] = L'\0';
    ::GlobalUnlock(hGlobal);
    return hGlobal;
}

inline HGLOBAL allocAnsiTextHGlobal(const std::wstring& text) noexcept {
    const int needed = text.empty()
        ? 0
        : ::WideCharToMultiByte(
              CP_ACP, 0, text.c_str(), static_cast<int>(text.size()),
              nullptr, 0, nullptr, nullptr);
    if (!text.empty() && needed <= 0) {
        return nullptr;
    }
    const size_t totalBytes = static_cast<size_t>(needed) + 1u;
    HGLOBAL hGlobal = ::GlobalAlloc(GHND | GMEM_SHARE, totalBytes);
    if (!hGlobal) return nullptr;
    auto* dst = static_cast<char*>(::GlobalLock(hGlobal));
    if (!dst) {
        ::GlobalFree(hGlobal);
        return nullptr;
    }
    if (needed > 0) {
        const int written = ::WideCharToMultiByte(
            CP_ACP, 0, text.c_str(), static_cast<int>(text.size()),
            dst, needed, nullptr, nullptr);
        if (written <= 0) {
            ::GlobalUnlock(hGlobal);
            ::GlobalFree(hGlobal);
            return nullptr;
        }
        dst[static_cast<size_t>(written)] = '\0';
    } else {
        dst[0] = '\0';
    }
    ::GlobalUnlock(hGlobal);
    return hGlobal;
}

struct ClipboardBackupEntry {
    UINT format = 0;
    std::vector<uint8_t> bytes;
};

inline bool isSafeBackupClipboardFormat(UINT fmt) noexcept {
    if (fmt == CF_UNICODETEXT || fmt == CF_TEXT || fmt == CF_OEMTEXT ||
        fmt == CF_HDROP || fmt == CF_DIB || fmt == CF_DIBV5 || fmt == CF_LOCALE) {
        return true;
    }
    static const UINT s_htmlFmt = ::RegisterClipboardFormatW(L"HTML Format");
    static const UINT s_rtfFmt = ::RegisterClipboardFormatW(L"Rich Text Format");
    static const UINT s_pngFmt = ::RegisterClipboardFormatW(L"PNG");
    return (s_htmlFmt != 0 && fmt == s_htmlFmt) ||
           (s_rtfFmt != 0 && fmt == s_rtfFmt) ||
           (s_pngFmt != 0 && fmt == s_pngFmt);
}

inline void setClipboardPrivacyExcludeFlagsLocked() noexcept {
    static const UINT s_excludeMonitorFmt =
        ::RegisterClipboardFormatW(L"ExcludeClipboardContentFromMonitorProcessing");
    static const UINT s_canIncludeHistoryFmt =
        ::RegisterClipboardFormatW(L"CanIncludeInClipboardHistory");

    auto putZeroDword = [](UINT fmt) {
        if (fmt == 0) return;
        HGLOBAL hFlag = ::GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, sizeof(DWORD));
        if (!hFlag) return;
        if (!::SetClipboardData(fmt, hFlag)) {
            ::GlobalFree(hFlag);
        }
    };
    putZeroDword(s_excludeMonitorFmt);
    putZeroDword(s_canIncludeHistoryFmt);
}

inline bool backupAndWriteTempUnicodeClipboard(
    const std::wstring& text,
    std::vector<ClipboardBackupEntry>& outBackup,
    bool& outHadPriorFormats,
    DWORD& outSeqAfterWrite) {
    outBackup.clear();
    outHadPriorFormats = false;
    outSeqAfterWrite = 0;

    tools3000::core::ScopedClipboardSession clipboard;
    if (!clipboard.open(nullptr, /*maxAttempts=*/8, /*retryDelayMs=*/12)) {
        return false;
    }

    UINT fmt = 0;
    while ((fmt = ::EnumClipboardFormats(fmt)) != 0) {
        outHadPriorFormats = true;
        if (!isSafeBackupClipboardFormat(fmt)) continue;
        HANDLE hData = ::GetClipboardData(fmt);
        if (!hData) continue;
        const SIZE_T sz = ::GlobalSize(hData);
        if (sz == 0 || sz > PinDragOutConstants::kMaxClipboardBackupBytesPerFormat) continue;
        const void* src = ::GlobalLock(hData);
        if (!src) continue;
        ClipboardBackupEntry entry;
        entry.format = fmt;
        entry.bytes.resize(sz);
        std::memcpy(entry.bytes.data(), src, sz);
        ::GlobalUnlock(hData);
        outBackup.push_back(std::move(entry));
    }

    if (!::EmptyClipboard()) {
        return false;
    }

    HGLOBAL hText = allocUnicodeTextHGlobal(text);
    if (!hText || !::SetClipboardData(CF_UNICODETEXT, hText)) {
        if (hText) ::GlobalFree(hText);
        return false;
    }
    setClipboardPrivacyExcludeFlagsLocked();
    clipboard.close();
    outSeqAfterWrite = ::GetClipboardSequenceNumber();
    return true;
}

inline void restoreClipboardIfUnchanged(const std::vector<ClipboardBackupEntry>& backup,
                                        bool hadPriorFormats,
                                        DWORD expectedSeq) noexcept {
    if (expectedSeq != 0 && ::GetClipboardSequenceNumber() != expectedSeq) {
        return;
    }
    tools3000::core::ScopedClipboardSession clipboard;
    if (!clipboard.open(nullptr, /*maxAttempts=*/8, /*retryDelayMs=*/12)) {
        return;
    }
    if (expectedSeq != 0 && ::GetClipboardSequenceNumber() != expectedSeq) {
        return;
    }
    if (::EmptyClipboard()) {
        if (hadPriorFormats) {
            for (const auto& entry : backup) {
                if (entry.bytes.empty()) continue;
                HGLOBAL hMem = ::GlobalAlloc(GMEM_MOVEABLE, entry.bytes.size());
                if (!hMem) continue;
                void* dst = ::GlobalLock(hMem);
                if (!dst) {
                    ::GlobalFree(hMem);
                    continue;
                }
                std::memcpy(dst, entry.bytes.data(), entry.bytes.size());
                ::GlobalUnlock(hMem);
                if (!::SetClipboardData(entry.format, hMem)) {
                    ::GlobalFree(hMem);
                }
            }
        }
        setClipboardPrivacyExcludeFlagsLocked();
    }
}

inline void sendFallbackClickAt(POINT screenPt) noexcept {
    const int vx = ::GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = ::GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = (std::max)(1, ::GetSystemMetrics(SM_CXVIRTUALSCREEN));
    const int vh = (std::max)(1, ::GetSystemMetrics(SM_CYVIRTUALSCREEN));

    const double normX = static_cast<double>(screenPt.x - vx) * 65535.0 /
                         static_cast<double>((std::max)(1, vw - 1));
    const double normY = static_cast<double>(screenPt.y - vy) * 65535.0 /
                         static_cast<double>((std::max)(1, vh - 1));
    const LONG absX = std::clamp(static_cast<LONG>(std::lround(normX)), 0L, 65535L);
    const LONG absY = std::clamp(static_cast<LONG>(std::lround(normY)), 0L, 65535L);

    auto emitMouse = [absX, absY](DWORD flag) {
        INPUT in{};
        in.type = INPUT_MOUSE;
        in.mi.dx = absX;
        in.mi.dy = absY;
        in.mi.dwFlags = flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        in.mi.dwExtraInfo = PinDragOutConstants::kInternalMouseInjectedTag;
        ::SendInput(1u, &in, sizeof(INPUT));
    };

    emitMouse(MOUSEEVENTF_MOVE);
    ::Sleep(10);
    emitMouse(MOUSEEVENTF_LEFTDOWN);
    ::Sleep(14);
    emitMouse(MOUSEEVENTF_LEFTUP);
}

inline void dispatchSafeTextDropPasteFallbackAsync(std::wstring text,
                                                   SafeExternalTextDropTarget target,
                                                   POINT dropScreenPt,
                                                   DWORD dragButtonMask) {
    std::thread([text = std::move(text), target, dropScreenPt, dragButtonMask]() {
        const bool swapped = (::GetSystemMetrics(SM_SWAPBUTTON) != 0);
        const int releaseVk = (dragButtonMask == MK_RBUTTON)
            ? (swapped ? VK_LBUTTON : VK_RBUTTON)
            : (swapped ? VK_RBUTTON : VK_LBUTTON);
        for (int i = 0; i < 10 && (::GetAsyncKeyState(releaseVk) & 0x8000) != 0; ++i) {
            ::Sleep(8);
        }

        if (!target.rootHwnd || !::IsWindow(target.rootHwnd)) {
            return;
        }

        std::vector<ClipboardBackupEntry> backup;
        bool hadPriorFormats = false;
        DWORD seqAfterWrite = 0;
        if (!backupAndWriteTempUnicodeClipboard(text, backup, hadPriorFormats, seqAfterWrite)) {
            LOG_WARN("PinOleDragDrop: skipped text drop fallback because clipboard was busy");
            return;
        }

        const bool wasFg = (::GetForegroundWindow() == target.rootHwnd);
        if (!wasFg) {
            ::AllowSetForegroundWindow(ASFW_ANY);
            (void)tools3000::core::WinUtils::activateWindowForeground(target.rootHwnd);
            for (int waited = 0; waited < 180; waited += 10) {
                if (::GetForegroundWindow() == target.rootHwnd) {
                    break;
                }
                ::Sleep(10);
            }
            ::Sleep(28);
        } else if (target.isWebHost && !target.preserveNativeEdit) {
            ::Sleep(28);
        }

        if (!target.isTerminal && !target.preserveNativeEdit) {
            sendFallbackClickAt(dropScreenPt);
            ::Sleep(target.isWebHost ? 105 : 45);
        } else {
            ::Sleep(24);
        }

        const HWND fgNow = ::GetForegroundWindow();
        DWORD fgPid = 0;
        if (fgNow) {
            ::GetWindowThreadProcessId(fgNow, &fgPid);
        }
        if (fgPid == 0 || fgPid == ::GetCurrentProcessId()) {
            restoreClipboardIfUnchanged(backup, hadPriorFormats, seqAfterWrite);
            return;
        }

        std::vector<INPUT> inputs;
        inputs.reserve(12);
        auto pushKey = [&inputs](WORD vk, DWORD flags) {
            INPUT in{};
            in.type = INPUT_KEYBOARD;
            in.ki.wVk = vk;
            in.ki.wScan = static_cast<WORD>(::MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
            if (vk == VK_INSERT || vk == VK_RCONTROL || vk == VK_RMENU) {
                in.ki.dwFlags = flags | KEYEVENTF_EXTENDEDKEY;
            } else {
                in.ki.dwFlags = flags;
            }
            in.ki.dwExtraInfo = PinDragOutConstants::kInternalKeyboardInjectedTag;
            inputs.push_back(in);
        };

        if ((::GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) pushKey(VK_CONTROL, KEYEVENTF_KEYUP);
        if ((::GetAsyncKeyState(VK_MENU) & 0x8000) != 0) pushKey(VK_MENU, KEYEVENTF_KEYUP);
        if ((::GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) pushKey(VK_SHIFT, KEYEVENTF_KEYUP);
        if ((::GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) pushKey(VK_LWIN, KEYEVENTF_KEYUP);
        if ((::GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) pushKey(VK_RWIN, KEYEVENTF_KEYUP);

        switch (target.shortcut) {
            case PinFallbackPasteShortcut::CtrlShiftV:
                pushKey(VK_CONTROL, 0);
                pushKey(VK_SHIFT, 0);
                pushKey('V', 0);
                pushKey('V', KEYEVENTF_KEYUP);
                pushKey(VK_SHIFT, KEYEVENTF_KEYUP);
                pushKey(VK_CONTROL, KEYEVENTF_KEYUP);
                break;
            case PinFallbackPasteShortcut::ShiftInsert:
                pushKey(VK_SHIFT, 0);
                pushKey(VK_INSERT, 0);
                pushKey(VK_INSERT, KEYEVENTF_KEYUP);
                pushKey(VK_SHIFT, KEYEVENTF_KEYUP);
                break;
            case PinFallbackPasteShortcut::CtrlV:
            default:
                pushKey(VK_CONTROL, 0);
                pushKey('V', 0);
                pushKey('V', KEYEVENTF_KEYUP);
                pushKey(VK_CONTROL, KEYEVENTF_KEYUP);
                break;
        }
        ::SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));

        ::Sleep(180);
        restoreClipboardIfUnchanged(backup, hadPriorFormats, seqAfterWrite);
    }).detach();
}

} // namespace detail

/// 标准 OLE IDropSource 实现（支持左键/右键拖动发起、Esc 与反键取消、落点光标反馈）
class PinDropSource final : public IDropSource {
public:
    explicit PinDropSource(DWORD dragMouseButtonMask = MK_LBUTTON,
                           HWND sourcePinHwnd = nullptr,
                           bool enableTextFallbackCursor = false) noexcept
        : m_dragButtonMask((dragMouseButtonMask == MK_RBUTTON) ? MK_RBUTTON : MK_LBUTTON),
          m_sourcePinHwnd(sourcePinHwnd),
          m_enableTextFallbackCursor(enableTextFallbackCursor) {}

    // IUnknown
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppvObject) override {
        if (!ppvObject) return E_POINTER;
        *ppvObject = nullptr;
        if (riid == IID_IUnknown || riid == IID_IDropSource) {
            *ppvObject = static_cast<IDropSource*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return m_refCount.fetch_add(1, std::memory_order_relaxed) + 1;
    }

    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG remaining = m_refCount.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (remaining == 0) {
            delete this;
        }
        return remaining;
    }

    // IDropSource
    HRESULT STDMETHODCALLTYPE QueryContinueDrag(BOOL fEscapePressed, DWORD grfKeyState) override {
        const DWORD oppositeMask = (m_dragButtonMask == MK_RBUTTON) ? MK_LBUTTON : MK_RBUTTON;
        if (fEscapePressed || (grfKeyState & oppositeMask) != 0) {
            m_cancelledByUser.store(true, std::memory_order_release);
            return DRAGDROP_S_CANCEL;
        }
        if ((grfKeyState & m_dragButtonMask) == 0) {
            m_releasedDragButton.store(true, std::memory_order_release);
            return DRAGDROP_S_DROP;
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GiveFeedback(DWORD dwEffect) override {
        if (m_enableTextFallbackCursor && dwEffect == DROPEFFECT_NONE && m_sourcePinHwnd != nullptr) {
            POINT pt{};
            if (::GetCursorPos(&pt) && !detail::isPointOverFileContainerWindow(pt, m_sourcePinHwnd)) {
                const auto target = detail::resolveSafeExternalTextDropTarget(pt, m_sourcePinHwnd);
                if (target.rootHwnd != nullptr && target.inClientArea) {
                    static HCURSOR s_arrowCursor = ::LoadCursorW(nullptr, IDC_ARROW);
                    if (s_arrowCursor) {
                        ::SetCursor(s_arrowCursor);
                        return S_OK;
                    }
                }
            }
        }
        return DRAGDROP_S_USEDEFAULTCURSORS;
    }

    DWORD dragButtonMask() const noexcept { return m_dragButtonMask; }
    bool wasCancelledByUser() const noexcept { return m_cancelledByUser.load(std::memory_order_acquire); }
    bool wasReleasedDragButton() const noexcept { return m_releasedDragButton.load(std::memory_order_acquire); }

private:
    ~PinDropSource() noexcept = default;
    DWORD m_dragButtonMask = MK_LBUTTON;
    HWND m_sourcePinHwnd = nullptr;
    bool m_enableTextFallbackCursor = false;
    std::atomic<bool> m_cancelledByUser{false};
    std::atomic<bool> m_releasedDragButton{false};
    std::atomic<ULONG> m_refCount{1};
};

/// 标准 OLE IDataObject 实现（提供单个本地文件路径的 CF_HDROP + TYMED_HGLOBAL 数据）
class PinFileDataObject final : public IDataObject {
public:
    explicit PinFileDataObject(std::wstring filePath)
        : m_filePath(std::move(filePath)) {}

    // IUnknown
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppvObject) override {
        if (!ppvObject) return E_POINTER;
        *ppvObject = nullptr;
        if (riid == IID_IUnknown || riid == IID_IDataObject) {
            *ppvObject = static_cast<IDataObject*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return m_refCount.fetch_add(1, std::memory_order_relaxed) + 1;
    }

    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG remaining = m_refCount.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (remaining == 0) {
            delete this;
        }
        return remaining;
    }

    // IDataObject
    HRESULT STDMETHODCALLTYPE GetData(FORMATETC* pFormatEtcIn, STGMEDIUM* pMedium) override {
        if (!pFormatEtcIn || !pMedium) {
            return E_INVALIDARG;
        }
        std::memset(pMedium, 0, sizeof(STGMEDIUM));

        const HRESULT matchHr = validateFormatEtc(*pFormatEtcIn);
        if (FAILED(matchHr)) {
            return matchHr;
        }
        if (m_filePath.empty()) {
            return DV_E_FORMATETC;
        }

        HGLOBAL hGlobal = detail::allocDropFilesHGlobal(m_filePath);
        if (!hGlobal) {
            return E_OUTOFMEMORY;
        }

        pMedium->tymed = TYMED_HGLOBAL;
        pMedium->hGlobal = hGlobal;
        pMedium->pUnkForRelease = nullptr;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetDataHere(FORMATETC* /*pFormatEtc*/, STGMEDIUM* /*pMedium*/) override {
        return E_NOTIMPL;
    }

    HRESULT STDMETHODCALLTYPE QueryGetData(FORMATETC* pFormatEtc) override {
        if (!pFormatEtc) {
            return E_INVALIDARG;
        }
        return validateFormatEtc(*pFormatEtc);
    }

    HRESULT STDMETHODCALLTYPE GetCanonicalFormatEtc(FORMATETC* /*pFormatEtcIn*/,
                                                    FORMATETC* pFormatEtcOut) override {
        if (!pFormatEtcOut) {
            return E_INVALIDARG;
        }
        pFormatEtcOut->ptd = nullptr;
        return DATA_S_SAMEFORMATETC;
    }

    HRESULT STDMETHODCALLTYPE SetData(FORMATETC* /*pFormatEtc*/,
                                      STGMEDIUM* /*pMedium*/,
                                      BOOL /*fRelease*/) override {
        return E_NOTIMPL;
    }

    HRESULT STDMETHODCALLTYPE EnumFormatEtc(DWORD dwDirection,
                                            IEnumFORMATETC** ppEnumFormatEtc) override {
        if (!ppEnumFormatEtc) {
            return E_POINTER;
        }
        *ppEnumFormatEtc = nullptr;
        if (dwDirection != DATADIR_GET) {
            return E_NOTIMPL;
        }
        FORMATETC fmt{};
        fmt.cfFormat = CF_HDROP;
        fmt.ptd = nullptr;
        fmt.dwAspect = DVASPECT_CONTENT;
        fmt.lindex = -1;
        fmt.tymed = TYMED_HGLOBAL;
        return ::SHCreateStdEnumFmtEtc(1, &fmt, ppEnumFormatEtc);
    }

    HRESULT STDMETHODCALLTYPE DAdvise(FORMATETC* /*pFormatEtc*/,
                                      DWORD /*advf*/,
                                      IAdviseSink* /*pAdvSink*/,
                                      DWORD* /*pdwConnection*/) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }

    HRESULT STDMETHODCALLTYPE DUnadvise(DWORD /*dwConnection*/) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }

    HRESULT STDMETHODCALLTYPE EnumDAdvise(IEnumSTATDATA** /*ppEnumAdvise*/) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }

private:
    ~PinFileDataObject() noexcept = default;

    static HRESULT validateFormatEtc(const FORMATETC& fmt) noexcept {
        if (fmt.cfFormat != CF_HDROP) {
            return DV_E_FORMATETC;
        }
        if (fmt.dwAspect != DVASPECT_CONTENT) {
            return DV_E_DVASPECT;
        }
        if (fmt.lindex != -1) {
            return DV_E_LINDEX;
        }
        if ((fmt.tymed & TYMED_HGLOBAL) == 0) {
            return DV_E_TYMED;
        }
        return S_OK;
    }

    std::wstring m_filePath;
    std::atomic<ULONG> m_refCount{1};
};

class PinOleDragDrop;

/// 落点感知动态格式协商 OLE IDataObject（专用于文本类贴图双轨拖出）：
/// - 悬停文件容器时：仅暴露 CF_HDROP，并惰性落盘 UTF-8 无 BOM .txt 文件；
/// - 悬停非文件容器时：仅暴露 CF_UNICODETEXT 与 CF_TEXT，绝不暴露 CF_HDROP！
class PinTextDataObject final : public IDataObject {
public:
    using FileContainerProbe = std::function<bool()>;

    PinTextDataObject(std::wstring text,
                      std::string preferredNoteUtf8 = {},
                      HWND sourcePinHwnd = nullptr,
                      FileContainerProbe fileContainerProbe = {})
        : m_text(std::move(text)),
          m_preferredNoteUtf8(std::move(preferredNoteUtf8)),
          m_sourcePinHwnd(sourcePinHwnd),
          m_fileContainerProbe(std::move(fileContainerProbe)) {}

    // IUnknown
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppvObject) override {
        if (!ppvObject) return E_POINTER;
        *ppvObject = nullptr;
        if (riid == IID_IUnknown || riid == IID_IDataObject) {
            *ppvObject = static_cast<IDataObject*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return m_refCount.fetch_add(1, std::memory_order_relaxed) + 1;
    }

    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG remaining = m_refCount.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (remaining == 0) {
            delete this;
        }
        return remaining;
    }

    // IDataObject
    HRESULT STDMETHODCALLTYPE GetData(FORMATETC* pFormatEtcIn, STGMEDIUM* pMedium) override;

    HRESULT STDMETHODCALLTYPE GetDataHere(FORMATETC* /*pFormatEtc*/, STGMEDIUM* /*pMedium*/) override {
        return E_NOTIMPL;
    }

    HRESULT STDMETHODCALLTYPE QueryGetData(FORMATETC* pFormatEtc) override {
        if (!pFormatEtc) return E_INVALIDARG;
        return validateFormatEtc(*pFormatEtc, isOverFileContainerNow());
    }

    HRESULT STDMETHODCALLTYPE GetCanonicalFormatEtc(FORMATETC* pFormatEtcIn,
                                                    FORMATETC* pFormatEtcOut) override {
        if (!pFormatEtcOut) return E_INVALIDARG;
        if (pFormatEtcIn) {
            *pFormatEtcOut = *pFormatEtcIn;
        }
        pFormatEtcOut->ptd = nullptr;
        return DATA_S_SAMEFORMATETC;
    }

    HRESULT STDMETHODCALLTYPE SetData(FORMATETC* /*pFormatEtc*/,
                                      STGMEDIUM* /*pMedium*/,
                                      BOOL /*fRelease*/) override {
        return E_NOTIMPL;
    }

    HRESULT STDMETHODCALLTYPE EnumFormatEtc(DWORD dwDirection,
                                            IEnumFORMATETC** ppEnumFormatEtc) override {
        if (!ppEnumFormatEtc) return E_POINTER;
        *ppEnumFormatEtc = nullptr;
        if (dwDirection != DATADIR_GET) {
            return E_NOTIMPL;
        }

        if (isOverFileContainerNow()) {
            FORMATETC hdropFmt{};
            hdropFmt.cfFormat = CF_HDROP;
            hdropFmt.ptd = nullptr;
            hdropFmt.dwAspect = DVASPECT_CONTENT;
            hdropFmt.lindex = -1;
            hdropFmt.tymed = TYMED_HGLOBAL;
            return ::SHCreateStdEnumFmtEtc(1, &hdropFmt, ppEnumFormatEtc);
        }

        FORMATETC textFmts[2]{};
        textFmts[0].cfFormat = CF_UNICODETEXT;
        textFmts[0].ptd = nullptr;
        textFmts[0].dwAspect = DVASPECT_CONTENT;
        textFmts[0].lindex = -1;
        textFmts[0].tymed = TYMED_HGLOBAL;

        textFmts[1].cfFormat = CF_TEXT;
        textFmts[1].ptd = nullptr;
        textFmts[1].dwAspect = DVASPECT_CONTENT;
        textFmts[1].lindex = -1;
        textFmts[1].tymed = TYMED_HGLOBAL;
        return ::SHCreateStdEnumFmtEtc(2, textFmts, ppEnumFormatEtc);
    }

    HRESULT STDMETHODCALLTYPE DAdvise(FORMATETC* /*pFormatEtc*/,
                                      DWORD /*advf*/,
                                      IAdviseSink* /*pAdvSink*/,
                                      DWORD* /*pdwConnection*/) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }

    HRESULT STDMETHODCALLTYPE DUnadvise(DWORD /*dwConnection*/) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }

    HRESULT STDMETHODCALLTYPE EnumDAdvise(IEnumSTATDATA** /*ppEnumAdvise*/) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }

    bool wasOleTextRead() const noexcept { return m_oleTextRead.load(std::memory_order_acquire); }
    bool wasOleFileRead() const noexcept { return m_oleFileRead.load(std::memory_order_acquire); }
    std::wstring lazyTempFilePath() const {
        std::lock_guard<std::mutex> lock(m_tempPathMutex);
        return m_lazyTempFilePath;
    }

private:
    ~PinTextDataObject() noexcept = default;

    bool isOverFileContainerNow() const noexcept {
        if (m_fileContainerProbe) {
            return m_fileContainerProbe();
        }
        return detail::isCursorOverFileContainerWindow(m_sourcePinHwnd);
    }

    bool isCursorOnOwnSourceWindow() const noexcept {
        if (m_fileContainerProbe || !m_sourcePinHwnd) {
            return false;
        }
        POINT pt{};
        if (!::GetCursorPos(&pt)) return false;
        return detail::isCursorOverSourceWindow(m_sourcePinHwnd, pt);
    }

    static HRESULT validateFormatEtc(const FORMATETC& fmt, bool overFileContainer) noexcept {
        if (fmt.dwAspect != DVASPECT_CONTENT && fmt.dwAspect != 0) {
            return DV_E_DVASPECT;
        }
        if (fmt.lindex != -1 && fmt.lindex != 0) {
            return DV_E_LINDEX;
        }
        if ((fmt.tymed & TYMED_HGLOBAL) == 0) {
            return DV_E_TYMED;
        }
        if (overFileContainer) {
            return (fmt.cfFormat == CF_HDROP) ? S_OK : DV_E_FORMATETC;
        }
        if (fmt.cfFormat == CF_UNICODETEXT || fmt.cfFormat == CF_TEXT) {
            return S_OK;
        }
        return DV_E_FORMATETC;
    }

    std::wstring ensureTempTextFileCreated() const;

    std::wstring m_text;
    std::string m_preferredNoteUtf8;
    HWND m_sourcePinHwnd = nullptr;
    FileContainerProbe m_fileContainerProbe;
    mutable std::once_flag m_tempFileOnce;
    mutable std::mutex m_tempPathMutex;
    mutable std::wstring m_lazyTempFilePath;
    mutable std::atomic<bool> m_oleTextRead{false};
    mutable std::atomic<bool> m_oleFileRead{false};
    std::atomic<ULONG> m_refCount{1};
};

/// 贴图 OLE 拖出静态工具入口
class PinOleDragDrop {
public:
    /// 准备用于拖拽的图片本地文件路径：
    /// 若 preferredExistingFile 指向已存在的有效文件（例如 GIF 动图源文件），零拷贝直接复用；
    /// 否则无损编码为 PNG 写入 %TEMP%\Tools3000\DragOut\... 并顺带清理超过 2 小时的历史临时文件。
    static std::wstring writeTempPinDragFile(const cv::Mat& bgrOrBgraImage,
                                             std::wstring_view preferredExistingFile = {},
                                             std::string_view preferredNoteUtf8 = {}) {
        if (!preferredExistingFile.empty()) {
            std::error_code ec;
            const std::filesystem::path existingPath(preferredExistingFile);
            if (std::filesystem::exists(existingPath, ec) &&
                std::filesystem::is_regular_file(existingPath, ec)) {
                auto canonical = std::filesystem::weakly_canonical(existingPath, ec);
                return ec ? existingPath.wstring() : canonical.wstring();
            }
        }

        if (bgrOrBgraImage.empty()) {
            return {};
        }

        const std::filesystem::path dragDir = resolveDragOutDirectory();
        if (dragDir.empty()) {
            return {};
        }

        // 惰性清理超过 2 小时的历史临时拖拽图片与备注/文本子目录，防止磁盘堆积
        detail::cleanupExpiredDragOutFiles(dragDir);

        const auto [nowMs, seq] = nextTempSequence();
        std::error_code ec;
        std::filesystem::path fullPath;
        const std::string safeNote = PinFileNamingPolicy::sanitizeNoteForFilename(preferredNoteUtf8);
        if (!safeNote.empty()) {
            // 有备注时落盘至独立序列子目录 %TEMP%\Tools3000\DragOut\n_<ts>_<seq>\<备注>.png
            const std::filesystem::path subDir =
                dragDir / (L"n_" + std::to_wstring(nowMs) + L"_" + std::to_wstring(seq));
            std::filesystem::create_directories(subDir, ec);
            if (!ec) {
                fullPath = subDir / (tools3000::core::WinUtils::utf8ToWstring(safeNote) + L".png");
            }
        }
        if (fullPath.empty()) {
            const std::wstring fileName =
                L"Tools3000_Pin_" + std::to_wstring(nowMs) + L"_" + std::to_wstring(seq) + L".png";
            fullPath = dragDir / fileName;
        }

        std::vector<uint8_t> pngBytes;
        try {
            if (!cv::imencode(".png", bgrOrBgraImage, pngBytes) || pngBytes.empty()) {
                return {};
            }
        } catch (...) {
            return {};
        }

        const std::wstring fullPathW = fullPath.wstring();
        if (!detail::writeAllBytesToFileW(fullPathW, pngBytes)) {
            return {};
        }
        return fullPathW;
    }

    /// 惰性写出 UTF-8 无 BOM 文本拖出文件至 %TEMP%\Tools3000\DragOut\t_<ts>_<seq>\<name>.txt
    /// 文件名优先取贴图备注，否则从正文首行清洗提取安全文件名；独立序列子目录永不撞名并享受 2 小时自动清理。
    static std::wstring writeTempPinTextDragFile(std::wstring_view text,
                                                 std::string_view preferredNoteUtf8 = {}) {
        if (text.empty()) {
            return {};
        }

        const std::filesystem::path dragDir = resolveDragOutDirectory();
        if (dragDir.empty()) {
            return {};
        }

        detail::cleanupExpiredDragOutFiles(dragDir);

        const auto [nowMs, seq] = nextTempSequence();
        std::error_code ec;
        const std::filesystem::path subDir =
            dragDir / (L"t_" + std::to_wstring(nowMs) + L"_" + std::to_wstring(seq));
        std::filesystem::create_directories(subDir, ec);
        if (ec) {
            return {};
        }

        const std::string stemUtf8 = deriveTextDragFileStemUtf8(text, preferredNoteUtf8);
        const std::wstring stemW = stemUtf8.empty()
            ? std::wstring(L"Tools3000_PinText")
            : tools3000::core::WinUtils::utf8ToWstring(stemUtf8);
        const std::filesystem::path fullPath = subDir / (stemW + L".txt");

        const std::string utf8Content = tools3000::core::WinUtils::wstringToUtf8(std::wstring(text));
        const std::wstring fullPathW = fullPath.wstring();
        if (!detail::writeAllBytesToFileW(fullPathW, utf8Content.data(), utf8Content.size())) {
            return {};
        }
        return fullPathW;
    }

    /// 发起原生 Windows OLE 图片/文件拖拽会话（支持左键与右键拖动发起）
    static bool startImageFileDrag(const cv::Mat& image,
                                   std::wstring_view existingFilePath = {},
                                   std::string_view preferredNoteUtf8 = {},
                                   DWORD dragMouseButtonMask = MK_LBUTTON) {
        const std::wstring filePath = writeTempPinDragFile(image, existingFilePath, preferredNoteUtf8);
        if (filePath.empty()) {
            return false;
        }

        detail::ScopedOleInit ole;
        if (!ole.ready()) {
            return false;
        }

        Microsoft::WRL::ComPtr<IDataObject> dataObj;
        dataObj.Attach(new PinFileDataObject(filePath));

        Microsoft::WRL::ComPtr<IDropSource> dropSource;
        dropSource.Attach(new PinDropSource(dragMouseButtonMask));

        DWORD effect = DROPEFFECT_NONE;
        const HRESULT hr = ::DoDragDrop(dataObj.Get(), dropSource.Get(), DROPEFFECT_COPY, &effect);
        return (hr == DRAGDROP_S_DROP) && (effect != DROPEFFECT_NONE);
    }

    /// 发起文本类贴图双轨智能拖出会话：
    /// - 拖入输入框/聊天框/编辑器：仅暴露 CF_UNICODETEXT + CF_TEXT（必要时安全剪贴板备份/恢复 + 粘贴兜底）；
    /// - 拖入文件夹/桌面/文件管理器：仅暴露 CF_HDROP，惰性落盘 UTF-8 无 BOM .txt 文件。
    static bool startTextDualTrackDrag(std::wstring_view text,
                                       std::string_view preferredNoteUtf8 = {},
                                       HWND sourcePinHwnd = nullptr,
                                       DWORD dragMouseButtonMask = MK_LBUTTON) {
        if (text.empty()) {
            return false;
        }

        detail::ScopedOleInit ole;
        if (!ole.ready()) {
            return false;
        }

        const DWORD normalizedBtnMask = (dragMouseButtonMask == MK_RBUTTON) ? MK_RBUTTON : MK_LBUTTON;

        Microsoft::WRL::ComPtr<PinTextDataObject> dataObj;
        dataObj.Attach(new PinTextDataObject(
            std::wstring(text), std::string(preferredNoteUtf8), sourcePinHwnd));

        Microsoft::WRL::ComPtr<PinDropSource> dropSource;
        dropSource.Attach(new PinDropSource(
            normalizedBtnMask, sourcePinHwnd, /*enableTextFallbackCursor=*/true));

        DWORD effect = DROPEFFECT_NONE;
        const HRESULT hr = ::DoDragDrop(dataObj.Get(), dropSource.Get(), DROPEFFECT_COPY, &effect);

        const bool oleAccepted = (hr == DRAGDROP_S_DROP) && (effect != DROPEFFECT_NONE);
        if (oleAccepted) {
            LOG_INFO("PinOleDragDrop: text dual-track OLE drop accepted (effect={}, textRead={}, fileRead={})",
                     static_cast<unsigned>(effect),
                     dataObj->wasOleTextRead() ? "true" : "false",
                     dataObj->wasOleFileRead() ? "true" : "false");
            return true;
        }

        POINT dropPt{};
        const bool gotPt = (::GetCursorPos(&dropPt) != FALSE);
        const bool overFileContainer = gotPt && detail::isPointOverFileContainerWindow(dropPt, sourcePinHwnd);
        const auto safeTarget = gotPt
            ? detail::resolveSafeExternalTextDropTarget(dropPt, sourcePinHwnd)
            : detail::SafeExternalTextDropTarget{};

        if (shouldEngageTextDropPasteFallback(
                hr,
                effect,
                dropSource->wasCancelledByUser(),
                dropSource->wasReleasedDragButton(),
                dataObj->wasOleTextRead(),
                dataObj->wasOleFileRead(),
                overFileContainer,
                safeTarget.rootHwnd != nullptr && safeTarget.inClientArea)) {
            LOG_INFO("PinOleDragDrop: engaging safe text paste fallback at ({}, {}) (rightButton={}, terminal={}, webHost={})",
                     dropPt.x,
                     dropPt.y,
                     normalizedBtnMask == MK_RBUTTON ? "true" : "false",
                     safeTarget.isTerminal ? "true" : "false",
                     safeTarget.isWebHost ? "true" : "false");
            detail::dispatchSafeTextDropPasteFallbackAsync(
                std::wstring(text), safeTarget, dropPt, normalizedBtnMask);
            return true;
        }

        LOG_INFO("PinOleDragDrop: text dual-track drag ended without drop (hr=0x{:08X}, effect={}, cancelled={}, textRead={}, fileRead={}, fileContainer={})",
                 static_cast<unsigned>(hr),
                 static_cast<unsigned>(effect),
                 dropSource->wasCancelledByUser() ? "true" : "false",
                 dataObj->wasOleTextRead() ? "true" : "false",
                 dataObj->wasOleFileRead() ? "true" : "false",
                 overFileContainer ? "true" : "false");
        return false;
    }

private:
    static std::filesystem::path resolveDragOutDirectory() {
        std::error_code ec;
        std::filesystem::path tempRoot = std::filesystem::temp_directory_path(ec);
        if (ec || tempRoot.empty()) {
            wchar_t tmpBuf[MAX_PATH]{};
            const DWORD len = ::GetTempPathW(MAX_PATH, tmpBuf);
            if (len == 0 || len >= MAX_PATH) {
                return {};
            }
            tempRoot = std::filesystem::path(tmpBuf);
        }
        const std::filesystem::path dragDir = tempRoot / L"Tools3000" / L"DragOut";
        std::filesystem::create_directories(dragDir, ec);
        if (ec) {
            return {};
        }
        return dragDir;
    }

    static std::pair<int64_t, uint64_t> nextTempSequence() noexcept {
        static std::atomic<uint64_t> s_seq{0};
        const uint64_t seq = s_seq.fetch_add(1, std::memory_order_relaxed) + 1u;
        const auto nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                               std::chrono::system_clock::now().time_since_epoch())
                               .count();
        return {static_cast<int64_t>(nowMs), seq};
    }
};

inline std::wstring PinTextDataObject::ensureTempTextFileCreated() const {
    std::call_once(m_tempFileOnce, [this]() {
        std::wstring created = PinOleDragDrop::writeTempPinTextDragFile(m_text, m_preferredNoteUtf8);
        std::lock_guard<std::mutex> lock(m_tempPathMutex);
        m_lazyTempFilePath = std::move(created);
    });
    std::lock_guard<std::mutex> lock(m_tempPathMutex);
    return m_lazyTempFilePath;
}

inline HRESULT STDMETHODCALLTYPE PinTextDataObject::GetData(
    FORMATETC* pFormatEtcIn, STGMEDIUM* pMedium) {
    if (!pFormatEtcIn || !pMedium) {
        return E_INVALIDARG;
    }
    std::memset(pMedium, 0, sizeof(STGMEDIUM));

    const bool overFileContainer = isOverFileContainerNow();
    const HRESULT matchHr = validateFormatEtc(*pFormatEtcIn, overFileContainer);
    if (FAILED(matchHr)) {
        return matchHr;
    }

    HGLOBAL hGlobal = nullptr;
    if (pFormatEtcIn->cfFormat == CF_HDROP) {
        const std::wstring filePath = ensureTempTextFileCreated();
        if (filePath.empty()) {
            return DV_E_FORMATETC;
        }
        hGlobal = detail::allocDropFilesHGlobal(filePath);
        if (!hGlobal) {
            return E_OUTOFMEMORY;
        }
        if (!isCursorOnOwnSourceWindow()) {
            m_oleFileRead.store(true, std::memory_order_release);
        }
    } else if (pFormatEtcIn->cfFormat == CF_UNICODETEXT) {
        hGlobal = detail::allocUnicodeTextHGlobal(m_text);
        if (!hGlobal) {
            return E_OUTOFMEMORY;
        }
        if (!isCursorOnOwnSourceWindow()) {
            m_oleTextRead.store(true, std::memory_order_release);
        }
    } else if (pFormatEtcIn->cfFormat == CF_TEXT) {
        hGlobal = detail::allocAnsiTextHGlobal(m_text);
        if (!hGlobal) {
            return E_OUTOFMEMORY;
        }
        if (!isCursorOnOwnSourceWindow()) {
            m_oleTextRead.store(true, std::memory_order_release);
        }
    } else {
        return DV_E_FORMATETC;
    }

    pMedium->tymed = TYMED_HGLOBAL;
    pMedium->hGlobal = hGlobal;
    pMedium->pUnkForRelease = nullptr;
    return S_OK;
}

/// 命名空间级便捷自由函数转发
inline std::wstring writeTempPinDragFile(const cv::Mat& bgrOrBgraImage,
                                         std::wstring_view preferredExistingFile = {},
                                         std::string_view preferredNoteUtf8 = {}) {
    return PinOleDragDrop::writeTempPinDragFile(bgrOrBgraImage, preferredExistingFile, preferredNoteUtf8);
}

inline std::wstring writeTempPinTextDragFile(std::wstring_view text,
                                             std::string_view preferredNoteUtf8 = {}) {
    return PinOleDragDrop::writeTempPinTextDragFile(text, preferredNoteUtf8);
}

inline bool startImageFileDrag(const cv::Mat& image,
                               std::wstring_view existingFilePath = {},
                               std::string_view preferredNoteUtf8 = {},
                               DWORD dragMouseButtonMask = MK_LBUTTON) {
    return PinOleDragDrop::startImageFileDrag(
        image, existingFilePath, preferredNoteUtf8, dragMouseButtonMask);
}

inline bool startTextDualTrackDrag(std::wstring_view text,
                                   std::string_view preferredNoteUtf8 = {},
                                   HWND sourcePinHwnd = nullptr,
                                   DWORD dragMouseButtonMask = MK_LBUTTON) {
    return PinOleDragDrop::startTextDualTrackDrag(
        text, preferredNoteUtf8, sourcePinHwnd, dragMouseButtonMask);
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINOLEDRAGDROP_H
