#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// BuiltinCommandBus — 全进程统一内置命令总线 (驻留 Tools3000Core.dll)
//
// 架构特性:
//   1. 单一事实源 (SSOT): 统一承载全部 60 项内置命令枚举与执行管线，
//      供鼠标手势 (Plugin_Gesture.dll)、屏幕触发角、键盘映射 (KeyboardRemapper) 无耦合共用。
//   2. 跨 DLL 单例安全: TOOLS3000CORE_API 导出唯一单例，彻底消除静态对象跨模块双单例陷阱。
//   3. 零连坐故障隔离: 所有执行入口内置顶层异常屏障与受保护系统壳层窗口拦截，
//      单个命令失败或目标窗口异常绝不外泄崩溃宿主进程；插件停用仅注销自有 Handler。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_COMMANDS_BUILTINCOMMANDBUS_H
#define TOOLS3000_CORE_COMMANDS_BUILTINCOMMANDBUS_H

#include "core/utils/Export.h"

#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <functional>
#include <optional>
#include <shared_mutex>
#include <string>
#include <string_view>
#include <unordered_map>

namespace tools3000::core {

// ─────────────────────────────────────────────────────────────────────────────
// CloseTabFallbackPolicy — 关闭标签页手势/命令 (Ctrl+W / CloseTab) 策略 SSOT (Issue #435)
//
// 驻留 Core 公共头供 BuiltinCommandBus 与 Plugin_Gesture 零反向依赖共用：
//   - Passthrough (默认, #341): 忠实透传 Ctrl+W 给目标窗口关闭当前标签页/文档，
//     仅对 Tools3000 自身无标签原生窗与极小显式单窗宿主升格关窗；
//   - SmartClose: 已知现代多标签应用透传 Ctrl+W，非多标签普通窗口直接升格关窗
//     (WM_SYSCOMMAND/SC_CLOSE + WM_CLOSE，40ms 仍在则补发 Alt+F4)。
//   - Windows 桌面/任务栏/系统弹出菜单在所有模式下均严格禁止关窗。
// ─────────────────────────────────────────────────────────────────────────────
enum class CloseTabFallbackPolicy : unsigned char {
    Passthrough = 0,
    SmartClose = 1,
};

inline constexpr CloseTabFallbackPolicy parseCloseTabFallbackPolicy(std::string_view value) noexcept {
    auto asciiLower = [](char c) constexpr noexcept -> char {
        return (c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : c;
    };
    auto eqIgnoreCase = [&](std::string_view a, std::string_view b) constexpr noexcept -> bool {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            if (asciiLower(a[i]) != asciiLower(b[i])) return false;
        }
        return true;
    };
    if (eqIgnoreCase(value, "smart_close") || eqIgnoreCase(value, "smartclose")) {
        return CloseTabFallbackPolicy::SmartClose;
    }
    return CloseTabFallbackPolicy::Passthrough;
}

inline constexpr const char* closeTabFallbackPolicyToString(CloseTabFallbackPolicy policy) noexcept {
    return policy == CloseTabFallbackPolicy::SmartClose ? "smart_close" : "passthrough";
}

inline constexpr bool isValidCloseTabFallbackPolicyString(std::string_view value) noexcept {
    return value == "passthrough" || value == "smart_close";
}

/// Tools3000 自身顶层原生窗口类名统一前缀
inline constexpr bool isTools3000UiClassNameCore(std::wstring_view cls) noexcept {
    constexpr std::wstring_view kPrefix = L"Tools3000_";
    return cls.size() >= kPrefix.size() && cls.substr(0, kPrefix.size()) == kPrefix;
}

/// Windows 桌面、任务栏、托盘、弹出菜单等系统外壳窗口类名（严禁作为关窗目标）
inline constexpr bool isSystemDesktopOrShellClassNameCore(std::wstring_view cls) noexcept {
    if (cls.empty()) return false;
    return cls == L"Shell_TrayWnd" ||
           cls == L"Shell_SecondaryTrayWnd" ||
           cls == L"TrayNotifyWnd" ||
           cls == L"MSTaskListWClass" ||
           cls == L"MSTaskSwWClass" ||
           cls == L"TrayClockWClass" ||
           cls == L"NotifyIconOverflowWindow" ||
           cls == L"TopLevelWindowForOverflowXamlIsland" ||
           cls == L"TaskListThumbnailWnd" ||
           cls == L"Progman" ||
           cls == L"WorkerW" ||
           cls == L"SHELLDLL_DefView" ||
           cls == L"SysListView32" ||
           cls == L"ReBarWindow32" ||
           cls == L"#32768" ||
           cls == L"Windows.UI.Core.CoreWindow" ||
           cls == L"XamlExplorerHostIslandWindow" ||
           cls == L"DV2ControlHost";
}

/// 明确不支持 Ctrl+W 关闭标签页的已知无标签单窗宿主专有类名黑名单（宁缺毋滥）
inline constexpr bool isNonTabbedSingleWindowHostClassNameCore(std::wstring_view cls) noexcept {
    return cls == L"OrpheusBrowserHost" ||
           cls == L"WeChatMainWndForPC";
}

/// 识别已知支持 Ctrl+W 关闭当前标签页/文档的现代多标签应用（供 SmartClose 模式精准透传）：
/// - 严禁将 Chrome_WidgetWin_1 / Qt* / ApplicationFrameWindow 等通用容器类名直接列入白名单，
///   改由具体进程名精确识别 Chromium 浏览器与 Electron 多标签 IDE，避免误判 QQ 音乐/网易云/Discord 等单窗宿主；
/// - 严禁将 explorer.exe 笼统列入进程白名单，资源管理器多标签窗口仅通过 CabinetWClass 精确匹配。
inline constexpr bool isKnownMultiTabWindow(
    std::wstring_view className,
    std::string_view processExeLower) noexcept {
    // 1. 高置信度专有多标签窗口类名（不含通用框架类名）
    if (className == L"MozillaWindowClass" ||
        className == L"CabinetWClass" ||
        className == L"Notepad" ||
        className == L"PX_WINDOW_CLASS" ||
        className == L"SUMATRA_PDF_FRAME" ||
        className == L"AcrobatSDIWindow" ||
        className == L"Notepad++" ||
        className == L"CASCADIA_HOSTING_WINDOW_CLASS" ||
        className == L"SunAwtFrame" ||
        className == L"classFoxitReader" ||
        className == L"classFoxitPhantom" ||
        className == L"OpusApp" ||
        className == L"XLMAIN" ||
        className == L"PPTFrameClass" ||
        className == L"TTOTAL_CMD" ||
        className == L"dopus.lister") {
        return true;
    }

    if (processExeLower.empty()) {
        return false;
    }

    // 兼容完整路径或大写进程名，零分配截取 basename 并按 ASCII 小写比对
    const size_t slashPos = processExeLower.find_last_of("\\/");
    const std::string_view exe = (slashPos == std::string_view::npos)
        ? processExeLower
        : processExeLower.substr(slashPos + 1);
    if (exe.empty()) {
        return false;
    }

    auto asciiLower = [](char c) constexpr noexcept -> char {
        return (c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : c;
    };
    auto eqIgnoreCase = [&](std::string_view a, std::string_view b) constexpr noexcept -> bool {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            if (asciiLower(a[i]) != asciiLower(b[i])) return false;
        }
        return true;
    };

    static constexpr std::string_view kMultiTabExes[] = {
        // 现代浏览器
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "brave.exe",
        "vivaldi.exe",
        "opera.exe",
        "opera_gx.exe",
        "arc.exe",
        "waterfox.exe",
        "librewolf.exe",
        "zen.exe",
        "360chrome.exe",
        "360chromex.exe",
        "360se.exe",
        "qqbrowser.exe",
        "sogouexplorer.exe",
        "centbrowser.exe",
        "thorium.exe",
        "floorp.exe",
        "yandex.exe",
        "chromium.exe",
        "maxthon.exe",
        // 多标签文件管理器（explorer.exe 由 CabinetWClass 精确识别，不放此处）
        "dopus.exe",
        "totalcmd.exe",
        "totalcmd64.exe",
        "onecommander.exe",
        "files.exe",
        "rustyfiles.exe",
        "xyplorer.exe",
        "q-dir.exe",
        "doublecmd.exe",
        // 现代多标签编辑器 / IDE / 终端 / 文档阅读与设计工具
        "code.exe",
        "code - insiders.exe",
        "cursor.exe",
        "windsurf.exe",
        "antigravity.exe",
        "zed.exe",
        "sublime_text.exe",
        "notepad++.exe",
        "windowsterminal.exe",
        "wezterm-gui.exe",
        "alacritty.exe",
        "tabby.exe",
        "mobaxterm.exe",
        "xshell.exe",
        "finalshell.exe",
        "sumatrapdf.exe",
        "acrobat.exe",
        "acrord32.exe",
        "foxitpdfreader.exe",
        "foxitpdfeditor.exe",
        "wps.exe",
        "et.exe",
        "wpp.exe",
        "winword.exe",
        "excel.exe",
        "powerpnt.exe",
        "obsidian.exe",
        "idea64.exe",
        "pycharm64.exe",
        "clion64.exe",
        "webstorm64.exe",
        "goland64.exe",
        "rider64.exe",
        "datagrip64.exe",
        "phpstorm64.exe",
        "studio64.exe",
        "devenv.exe",
        "notepad.exe",
        "typora.exe",
        "figma.exe",
        "photoshop.exe",
    };

    for (const std::string_view known : kMultiTabExes) {
        if (eqIgnoreCase(exe, known)) {
            return true;
        }
    }
    return false;
}

/// 关闭标签页动作 (Ctrl+W / BuiltinCommand::CloseTab) 是否应升格为直接关闭目标窗口 (SSOT)：
/// 1. 系统桌面/任务栏/系统弹出菜单严禁关窗；
/// 2. Tools3000 自身无标签原生窗与显式单窗宿主始终升格关窗；
/// 3. Passthrough (#341 默认)：其余一律透传 Ctrl+W；
/// 4. SmartClose：已知多标签应用透传 Ctrl+W，其余可识别的非多标签普通窗口直接升格关窗。
inline constexpr bool shouldCloseWindowForCloseTabAction(
    std::wstring_view className,
    CloseTabFallbackPolicy policy,
    std::string_view processExeLower = {}) noexcept {
    if (isSystemDesktopOrShellClassNameCore(className)) {
        return false;
    }
    if (isTools3000UiClassNameCore(className)) {
        return true;
    }
    if (isNonTabbedSingleWindowHostClassNameCore(className)) {
        return true;
    }
    if (policy == CloseTabFallbackPolicy::Passthrough) {
        return false;
    }
    if (className.empty() && processExeLower.empty()) {
        return false;
    }
    return !isKnownMultiTabWindow(className, processExeLower);
}

inline constexpr DWORD kCoreCloseObserveTimeoutMs = 40;

/// 全局内置命令枚举（数值顺序为全链路持久化 SSOT，只追加不重排）
enum class BuiltinCommand {
    CloseWindow = 0,                  // 0: 关闭窗口
    CloseTab = 1,                     // 1: 关闭标签页
    MaximizeWindow = 2,               // 2: 最大化/还原
    MinimizeWindow = 3,               // 3: 最小化当前窗口
    RestoreWindow = 4,                // 4: 还原窗口
    ShowDesktop = 5,                  // 5: 显示桌面
    SwitchDesktop = 6,                // 6: 切换虚拟桌面
    TaskView = 7,                     // 7: 任务视图
    LockScreen = 8,                   // 8: 锁屏
    PauseGestures = 9,                // 9: 暂停/恢复鼠标手势
    TakeScreenshot = 10,              // 10: 屏幕截图
    StartRecording = 11,              // 11: 开始/停止录屏
    RestoreClosedTab = 12,            // 12: 恢复最近关闭的标签页
    ToggleTopmost = 13,               // 13: 窗口置顶切换
    ToggleWindowTransparency = 14,    // 14: 窗口透明度切换
    WebSearch = 15,                   // 15: 选中文本直接网页搜索
    ToggleSearch = 16,                // 16: 全局秒搜
    ShowRadialMenu = 17,              // 17: 已下线槽位保留
    PasteAsPin = 18,                  // 18: 剪贴板贴图
    MediaNext = 19,                   // 19: 下一曲
    MediaPrev = 20,                   // 20: 上一曲
    MediaPlayPause = 21,              // 21: 播放/暂停
    VolumeUp = 22,                    // 22: 系统音量加
    VolumeDown = 23,                  // 23: 系统音量减
    VolumeMute = 24,                  // 24: 系统静音切换
    PrevVirtualDesktop = 25,          // 25: 上一个虚拟桌面
    NextVirtualDesktop = 26,          // 26: 下一个虚拟桌面
    DeleteKey = 27,                   // 27: Delete 键
    BackspaceKey = 28,                // 28: Backspace 键
    BrightnessUp = 29,                // 29: 调高屏幕亮度
    BrightnessDown = 30,              // 30: 调低屏幕亮度
    QuickTranslate = 31,              // 31: 划词翻译
    WindowKitNextZone = 32,           // 32: 移至下一个分区
    WindowKitPrevZone = 33,           // 33: 移至上一个分区
    WindowKitRestoreZone = 34,        // 34: 脱离分区恢复大小
    WindowKitMoveNextMonitor = 35,    // 35: 移至下一台显示器
    WindowKitMinimizeToTray = 36,     // 36: 最小化到系统托盘
    WindowKitQuickSwitch = 37,        // 37: 窗口快速切换器
    WindowKitOpenLayoutEditor = 38,   // 38: 打开分屏布局管理器
    WindowKitApplyLayout = 39,        // 39: 切换指定分屏布局 (param = layoutId)
    WindowKitLaunchWorkspace = 40,    // 40: 一键启动桌面工作区 (param = workspaceId)
    WindowKitStartWorkspaceCapture = 41, // 41: 工作区捕获摆拍
    WindowKitRestoreAllTray = 42,     // 42: 还原全部托盘收纳窗口
    WindowKitRescueOffscreen = 43,    // 43: 找回越界离屏窗口
    AppVolumeUp = 44,                 // 44: 调高当前应用音量
    AppVolumeDown = 45,               // 45: 调低当前应用音量
    AppVolumeMute = 46,               // 46: 静音当前应用
    ShowStartMenu = 47,               // 47: 显示开始菜单
    ScrollToTop = 48,                 // 48: 回到顶部（跨应用智能滚顶）
    ScrollToBottom = 49,              // 49: 滚动到底部（跨应用智能滚底）
    DisableGesturesForCurrentApp = 50,// 50: 将当前应用加入手势免打扰黑名单
    TranslateInPlaceReplace = 51,     // 51: 无弹窗静默原位翻译替换选中文本
    OpenSuperPanel = 52,              // 52: 呼出上下文感知原生超级面板
    CaptureRegionOcr = 53,            // 53: 框选区域一步离线 OCR 识字
    CaptureRegionTranslate = 54,      // 54: 框选区域一步原位译图
    ExecuteWorkflow = 55,             // 55: 执行指定多模态动作流 (param = workflowId/presetId)
    OpenTodo = 56,                    // 56: 打开纯 Rust 独立任务栏待办中心
    ToggleScreenAnnotator = 57,       // 57: 开启/切换屏幕实时画图与标注
    ConvertChineseScript = 58,        // 58: 离线简繁互转并静默原位替换选中文本
    CaptureRegionOcrSilentCopy = 59,  // 59: 一步框选离线 OCR 并自动静默复制到剪贴板（免弹窗免二次截图）
    TakeScreenshotFromGestureBounds = 60,           // 60: 画框即截图（按手势轨迹包围盒自动预选并可手动微调）
    CaptureRegionOcrSilentCopyFromGestureBounds = 61, // 61: 画框无感 OCR 并自动复制（按手势轨迹包围盒直接静默识别并写入剪贴板）
    ToggleDesktopIcons = 62,                        // 62: 切换桌面图标显示/隐藏
    PrevDesktop = PrevVirtualDesktop,
    NextDesktop = NextVirtualDesktop,
    SwitchDesktopLeft = PrevVirtualDesktop,
    SwitchDesktopRight = NextVirtualDesktop
};

inline constexpr BuiltinCommand kMaxBuiltinCommand =
    BuiltinCommand::ToggleDesktopIcons;
inline constexpr uint64_t kVolumeFeedbackSoundMinIntervalMs = 150;
inline constexpr uint32_t kSystemVolumeFeedbackDelayMs = 25;
inline constexpr int kDefaultGestureSpatialMinEdgeDp = 44;
inline constexpr int kDefaultGestureSpatialScreenshotPaddingDp = 6;
inline constexpr int kDefaultGestureSpatialOcrPaddingDp = 8;
inline constexpr LONG kMinClampedSpatialCaptureEdgePx = 8;

/// 纯几何策略（SSOT）：校验原始手势轨迹包围盒、按 DPI 四周施加温和安全外扩并严格钳位至虚拟屏幕边界。
/// - 轨迹逻辑宽或高任一边小于 minEdgeDp（如随手画的极小符号框 < 44dp）时返回 std::nullopt，
///   提示下游优雅回退普通自由框选，绝不强行截取无意义微小方格；
/// - 有效时按 dpiScale 施加 paddingDp 安全外扩，避免手绘轨迹贴边切掉文字首尾字符；
/// - 完整兼容多显示器负坐标虚拟桌面边界钳位。
inline std::optional<RECT> normalizeSpatialCaptureRect(
    RECT rawBounds,
    RECT virtualScreenBounds,
    double dpiScale = 1.0,
    int minEdgeDp = kDefaultGestureSpatialMinEdgeDp,
    int paddingDp = kDefaultGestureSpatialScreenshotPaddingDp) noexcept {
    if (virtualScreenBounds.right <= virtualScreenBounds.left ||
        virtualScreenBounds.bottom <= virtualScreenBounds.top) {
        return std::nullopt;
    }
    if (rawBounds.right <= rawBounds.left || rawBounds.bottom <= rawBounds.top) {
        return std::nullopt;
    }

    const double safeScale = (std::isfinite(dpiScale) && dpiScale > 0.0)
        ? (std::clamp)(dpiScale, 1.0, 4.0)
        : 1.0;

    const int64_t rawWidth = static_cast<int64_t>(rawBounds.right) - static_cast<int64_t>(rawBounds.left);
    const int64_t rawHeight = static_cast<int64_t>(rawBounds.bottom) - static_cast<int64_t>(rawBounds.top);
    if (minEdgeDp > 0) {
        const double minEdgePx = static_cast<double>(minEdgeDp) * safeScale;
        if (static_cast<double>(rawWidth) < minEdgePx - 1e-6 ||
            static_cast<double>(rawHeight) < minEdgePx - 1e-6) {
            return std::nullopt;
        }
    }

    const int64_t padPx = (paddingDp > 0)
        ? static_cast<int64_t>(std::llround(static_cast<double>(paddingDp) * safeScale))
        : 0;

    const int64_t vLeft = static_cast<int64_t>(virtualScreenBounds.left);
    const int64_t vTop = static_cast<int64_t>(virtualScreenBounds.top);
    const int64_t vRight = static_cast<int64_t>(virtualScreenBounds.right);
    const int64_t vBottom = static_cast<int64_t>(virtualScreenBounds.bottom);

    const int64_t left = (std::clamp)(static_cast<int64_t>(rawBounds.left) - padPx, vLeft, vRight);
    const int64_t top = (std::clamp)(static_cast<int64_t>(rawBounds.top) - padPx, vTop, vBottom);
    const int64_t right = (std::clamp)(static_cast<int64_t>(rawBounds.right) + padPx, vLeft, vRight);
    const int64_t bottom = (std::clamp)(static_cast<int64_t>(rawBounds.bottom) + padPx, vTop, vBottom);

    const int64_t clampedW = right - left;
    const int64_t clampedH = bottom - top;
    const int64_t minClampedEdge = (minEdgeDp > 0)
        ? static_cast<int64_t>(kMinClampedSpatialCaptureEdgePx)
        : 1;
    if (clampedW < minClampedEdge || clampedH < minClampedEdge) {
        return std::nullopt;
    }

    return RECT{
        static_cast<LONG>(left),
        static_cast<LONG>(top),
        static_cast<LONG>(right),
        static_cast<LONG>(bottom)
    };
}

inline constexpr bool isValidBuiltinCommandIndex(int index) noexcept {
    return index >= static_cast<int>(BuiltinCommand::CloseWindow) &&
           index <= static_cast<int>(kMaxBuiltinCommand);
}

inline constexpr bool isValidBuiltinCommandValue(int value) noexcept {
    return isValidBuiltinCommandIndex(value);
}

/// 判断命令是否为作用于活动窗口的窗口管理类动作（供单键 Esc 右键菜单优先透传护栏使用）
inline constexpr bool isWindowManagementBuiltinCommand(BuiltinCommand cmd) noexcept {
    switch (cmd) {
        case BuiltinCommand::CloseWindow:
        case BuiltinCommand::MaximizeWindow:
        case BuiltinCommand::MinimizeWindow:
        case BuiltinCommand::RestoreWindow:
        case BuiltinCommand::ToggleTopmost:
        case BuiltinCommand::ToggleWindowTransparency:
        case BuiltinCommand::WindowKitMinimizeToTray:
        case BuiltinCommand::WindowKitNextZone:
        case BuiltinCommand::WindowKitPrevZone:
        case BuiltinCommand::WindowKitRestoreZone:
        case BuiltinCommand::WindowKitMoveNextMonitor:
            return true;
        default:
            return false;
    }
}

/// 判断命令在键盘长按时是否应允许连续触发（仅调节类动作允许平滑连发，其余一律防重触发）
inline constexpr bool isRepeatableBuiltinCommand(BuiltinCommand cmd) noexcept {
    switch (cmd) {
        case BuiltinCommand::VolumeUp:
        case BuiltinCommand::VolumeDown:
        case BuiltinCommand::AppVolumeUp:
        case BuiltinCommand::AppVolumeDown:
        case BuiltinCommand::BrightnessUp:
        case BuiltinCommand::BrightnessDown:
            return true;
        default:
            return false;
    }
}

/// 命令执行上下文
struct CommandExecutionContext {
    void* targetWindow = nullptr;
    std::string param;
    /// true = 键盘触发模式（优先锁定当前前台焦点窗口，不飘向副屏鼠标下窗口）
    /// false = 鼠标手势模式（优先使用 targetWindow，缺失时回退前台或光标下窗口）
    bool preferForegroundWindow = false;
    /// 可选手势轨迹物理屏幕坐标包围盒（正交透传给画框截图 / 画框无感 OCR 等空间内置动作）
    std::optional<RECT> spatialBounds = std::nullopt;
    /// 可选触发显示器 DPI 缩放因子 (1.0..4.0，默认 1.0)
    double spatialDpiScale = 1.0;
};

using BuiltinCommandContext = CommandExecutionContext;

/// RFC 3986 标准 UTF-8 百分号编码
TOOLS3000CORE_API std::string urlEncodeUtf8(std::string_view utf8);

/// 根据选中文本与搜索引擎构造安全的网页搜索或直达 URL
TOOLS3000CORE_API std::wstring buildWebSearchUrl(std::wstring_view rawText, std::string_view engine = "");

/// 判断窗口是否为受保护的系统桌面/任务栏壳层窗口（严禁最小化/关闭/置顶/半透明）
TOOLS3000CORE_API bool isProtectedSystemShellWindow(HWND hwnd) noexcept;

/// 跨虚拟桌面分步确定性切换管线 (next = true 下一桌面, false 上一桌面)
TOOLS3000CORE_API void executeCoreStagedDesktopSwitch(bool next) noexcept;

/// 统一发送轻量组合键（内部封装 SendInput + 防粘滞释放 + 异常安全）
TOOLS3000CORE_API void sendCoreCommandKeyCombo(uint8_t modifiers, uint16_t vk, void* targetWindow = nullptr) noexcept;

class TOOLS3000CORE_API BuiltinCommandBus {
public:
    using Handler = std::function<void()>;
    using ParamHandler = std::function<void(const std::string&)>;
    using ContextHandler = std::function<void(const CommandExecutionContext&)>;
    using FeedbackToastSink = std::function<bool(const std::string& textUtf8, int durationMs)>;
    using KeySenderHook = std::function<void(uint8_t modifiers, uint16_t vk, void* targetWindow)>;
    using TargetWindowResolverHook = std::function<void*(void* candidate)>;

    static BuiltinCommandBus& instance();

    void registerHandler(BuiltinCommand cmd, Handler handler);
    void registerParamHandler(BuiltinCommand cmd, ParamHandler handler);
    void registerContextHandler(BuiltinCommand cmd, ContextHandler handler);
    void unregisterHandler(BuiltinCommand cmd);
    void clearHandlers();
    bool hasHandler(BuiltinCommand cmd) const;

    /// 可选挂载手势 OSD 反馈通道（如 GestureTrailOverlay），卸载时调用 clear，未挂载自动回退 EventBus Toast
    void setFeedbackToastSink(FeedbackToastSink sink);
    void clearFeedbackToastSink();

    /// 供已注册上下文命令处理器统一推送轻量反馈提示
    void emitFeedbackToast(const std::string& utf8Text, int durationMs) const noexcept;

    /// 音量调节提示音回馈开关（默认关闭；带 150ms 节流与零常驻线程原生异步播放）
    void setVolumeFeedbackSoundEnabled(bool enabled) noexcept;
    bool isVolumeFeedbackSoundEnabled() const noexcept;
    void reloadVolumeFeedbackSoundFromConfig() noexcept;

    /// 关闭标签页手势/命令策略 (Issue #435 SSOT)：Passthrough (默认) vs SmartClose
    void setCloseTabFallbackPolicy(CloseTabFallbackPolicy policy) noexcept;
    CloseTabFallbackPolicy closeTabFallbackPolicy() const noexcept;
    void reloadCloseTabFallbackPolicyFromConfig() noexcept;

    /// 纯策略函数：判定本次音量调节是否应播放提示音（便于零音频硬件离线单测覆盖）
    static bool shouldPlayVolumeFeedbackSound(
        bool enabled,
        bool muted,
        uint64_t nowMs,
        uint64_t lastPlayedMs) noexcept;

    /// 可选挂载手势专用按键注入与窗口目标解析器（卸载时清除，未挂载时 Core 自带原生安全实现）
    void setGestureExecutionHooks(KeySenderHook keySender, TargetWindowResolverHook targetResolver);
    void clearGestureExecutionHooks();

    /// 零连坐异常隔离执行器：任意异常内部吞并记录，绝不外泄崩溃调用线程或宿主
    void execute(BuiltinCommand cmd, const CommandExecutionContext& ctx = {}) const noexcept;

    /// 兼容旧签名便捷重载
    void execute(BuiltinCommand cmd, void* targetWindow, const std::string& param = {}) const noexcept;

private:
    BuiltinCommandBus();
    ~BuiltinCommandBus();
    BuiltinCommandBus(const BuiltinCommandBus&) = delete;
    BuiltinCommandBus& operator=(const BuiltinCommandBus&) = delete;

    bool dispatchRegisteredHandler(BuiltinCommand cmd, const CommandExecutionContext& ctx) const noexcept;
    void scheduleVolumeFeedbackSound(bool muted, bool delayForSystemVolumeKey) const noexcept;
    HWND resolveTargetHwnd(const CommandExecutionContext& ctx) const noexcept;
    void dispatchComboKey(uint8_t modifiers, uint16_t vk, const CommandExecutionContext& ctx, bool globalBroadcast) const noexcept;

    mutable std::shared_mutex m_mutex;
    std::unordered_map<BuiltinCommand, Handler> m_handlers;
    std::unordered_map<BuiltinCommand, ParamHandler> m_paramHandlers;
    std::unordered_map<BuiltinCommand, ContextHandler> m_contextHandlers;
    FeedbackToastSink m_toastSink;
    KeySenderHook m_gestureKeySender;
    TargetWindowResolverHook m_gestureTargetResolver;
    std::atomic<bool> m_volumeFeedbackSoundEnabled{false};
    std::atomic<CloseTabFallbackPolicy> m_closeTabFallbackPolicy{CloseTabFallbackPolicy::Passthrough};
    mutable std::atomic<uint64_t> m_lastVolumeSoundTickMs{0};
    mutable std::mutex m_volumeTimerMutex;
    mutable void* m_volumeSoundTimer = nullptr;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_COMMANDS_BUILTINCOMMANDBUS_H
