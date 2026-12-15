#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TrayPlacement.h — 托盘菜单多屏/高DPI/第三方 Dock 锚点决议与双方向定位纯算法
//
// 设计目标:
//   1. 彻底解决上下双屏交界线压边（y == upper.bottom == lower.top）导致
//      MonitorFromPoint 将菜单误判到下方副屏的问题；
//   2. 彻底解决副屏任务栏或第三方顶部 Dock（如 RustFiles Dock）右键时，
//      被 Shell_NotifyIconGetRect 拉回主屏任务栏或 wParam=uID 伪坐标飞屏的问题；
//   3. 支持屏幕底部向上弹出与屏幕顶部（顶部任务栏/顶部 Dock）向下弹出双方向自适应，
//      所有坐标均严格钳制在目标显示器的工作区内。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_TRAY_TRAYPLACEMENT_H
#define TOOLS3000_TRAY_TRAYPLACEMENT_H

#include <windows.h>
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace tools3000::tray {

/// 托盘锚点决议输入快照（纯数据结构，便于零 Win32 副作用单元测试）
struct TrayAnchorInput {
    POINT requestedPt{0, 0};
    bool hasRequestedCoords = false;
    uintptr_t requestedMonitorId = 0;

    POINT cursorPt{0, 0};
    bool hasCursorPt = false;
    uintptr_t cursorMonitorId = 0;

    RECT iconRect{0, 0, 0, 0};
    bool hasIconRect = false;
    uintptr_t iconMonitorId = 0;

    POINT fallbackPt{0, 0};
    int maxCursorDeviationPx = 180;
    int iconHitTolerancePx = 64;
};

/// 托盘锚点决议输出
struct ResolvedTrayAnchor {
    POINT anchor{0, 0};
    uintptr_t preferredMonitorId = 0;
    bool usedCursor = false;
};

/// 纯函数：决议右键托盘菜单应锚定的物理坐标与首选显示器 ID。
/// 规则优先级：
///   1. 当消息显式携带坐标（如 NOTIFYICON_VERSION_4 WM_CONTEXTMENU）且落在有效显示器上时：
///      - 若存在真实光标且两者跨屏（如上下双屏交界线压边误判下屏、混合 DPI 漂移、或第三方 Dock
///        误把 uID=1 当坐标传入形成 (1,0)）或距离偏差超过 maxCursorDeviationPx，果断以真实光标为准；
///      - 否则采用消息携带坐标（精准贴合系统托盘图标）。
///   2. 当消息未携带坐标（如 WM_RBUTTONUP 兼容协议、第三方 Dock 转发或键盘 (-1,-1)）时：
///      - 若存在真实光标：仅当原生图标矩形位于同一显示器且光标确实在图标容差范围内才对齐图标中心，
///        否则直接使用真实光标坐标（杜绝副屏任务栏/顶部 Dock 被拉回下方主屏系统托盘）；
///      - 仅在无真实光标时才回退原生图标中心，最后兜底主屏安全角。
inline ResolvedTrayAnchor resolveTrayMenuAnchor(const TrayAnchorInput& in) noexcept {
    auto absDiff = [](LONG a, LONG b) noexcept -> int64_t {
        const int64_t d = static_cast<int64_t>(a) - static_cast<int64_t>(b);
        return d < 0 ? -d : d;
    };

    const bool requestedValid = in.hasRequestedCoords && in.requestedMonitorId != 0;
    const bool cursorValid = in.hasCursorPt && in.cursorMonitorId != 0;
    const bool iconValid = in.hasIconRect && in.iconMonitorId != 0 &&
                           (in.iconRect.right > in.iconRect.left) &&
                           (in.iconRect.bottom > in.iconRect.top);

    if (requestedValid) {
        if (cursorValid) {
            const bool crossMonitor = (in.requestedMonitorId != in.cursorMonitorId);
            const bool deviatedTooFar =
                absDiff(in.requestedPt.x, in.cursorPt.x) > in.maxCursorDeviationPx ||
                absDiff(in.requestedPt.y, in.cursorPt.y) > in.maxCursorDeviationPx;
            if (crossMonitor || deviatedTooFar) {
                return {in.cursorPt, in.cursorMonitorId, true};
            }
        }
        return {in.requestedPt, in.requestedMonitorId, false};
    }

    if (cursorValid) {
        if (iconValid && in.iconMonitorId == in.cursorMonitorId) {
            const LONG tol = static_cast<LONG>((std::max)(in.iconHitTolerancePx, 0));
            if (in.cursorPt.x >= in.iconRect.left - tol &&
                in.cursorPt.x <= in.iconRect.right + tol &&
                in.cursorPt.y >= in.iconRect.top - tol &&
                in.cursorPt.y <= in.iconRect.bottom + tol) {
                const POINT iconCenter{
                    in.iconRect.left + (in.iconRect.right - in.iconRect.left) / 2,
                    in.iconRect.top + (in.iconRect.bottom - in.iconRect.top) / 2
                };
                return {iconCenter, in.iconMonitorId, false};
            }
        }
        return {in.cursorPt, in.cursorMonitorId, true};
    }

    if (iconValid) {
        const POINT iconCenter{
            in.iconRect.left + (in.iconRect.right - in.iconRect.left) / 2,
            in.iconRect.top + (in.iconRect.bottom - in.iconRect.top) / 2
        };
        return {iconCenter, in.iconMonitorId, false};
    }

    return {in.fallbackPt, 0, false};
}

/// 纯函数：计算托盘悬浮卡片左上角物理坐标，支持屏幕底部向上弹出与屏幕顶部（顶部任务栏/Dock）向下弹出，
/// 并将结果 100% 钳制在目标显示器 workArea 内，杜绝上下双屏越界到相邻屏幕。
inline POINT computeTrayWindowOrigin(POINT anchor, int width, int height,
                                     const RECT& workArea, LONG margin) noexcept {
    const LONG safeMargin = (std::max)(margin, LONG{0});
    const LONG minX = workArea.left + safeMargin;
    const LONG maxX = (std::max)(minX, workArea.right - static_cast<LONG>(width) - safeMargin);
    const LONG minY = workArea.top + safeMargin;
    const LONG maxY = (std::max)(minY, workArea.bottom - static_cast<LONG>(height) - safeMargin);

    const LONG x = std::clamp<LONG>(
        static_cast<LONG>(anchor.x - width / 2), minX, maxX);

    const LONG preferredAboveY = static_cast<LONG>(anchor.y) - static_cast<LONG>(height) - safeMargin;
    const LONG preferredBelowY = static_cast<LONG>(anchor.y) + safeMargin;
    const LONG spaceAbove = static_cast<LONG>(anchor.y) - minY;
    const LONG spaceBelow = (workArea.bottom - safeMargin) - static_cast<LONG>(anchor.y);

    // 常规底部任务栏优先向上弹出；当锚点位于屏幕上沿（顶部任务栏/顶部 Dock）上方空间不足且下方空间更充裕时向下弹出
    const LONG rawY = (preferredAboveY < minY && spaceBelow > spaceAbove)
        ? preferredBelowY
        : preferredAboveY;

    const LONG y = std::clamp<LONG>(rawY, minY, maxY);
    return {x, y};
}

/// 判定针对原生 TrackPopupMenuEx 在当前锚点处应采用底部对齐（向上展开）还是顶部对齐（向下展开）
inline bool shouldTrayMenuOpenDownward(POINT anchor, const RECT& workArea) noexcept {
    const LONG midY = workArea.top + (workArea.bottom - workArea.top) / 2;
    return anchor.y < midY;
}

/// 运行期辅助：针对上下双屏交界线压边（y == 下屏 top == 上屏 bottom）校正目标显示器归属。
/// Win32 矩形为半开区间 [top, bottom)，点击上屏底边任务栏若传入 y == upper.bottom 会被
/// MonitorFromPoint 误判归属下方副屏；此函数结合真实光标与上邻 2px 边界探针精准锁回实际屏幕。
inline HMONITOR resolveMonitorForTrayAnchor(POINT anchor) noexcept {
    HMONITOR mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    POINT cur{};
    if (GetCursorPos(&cur)) {
        HMONITOR curMon = MonitorFromPoint(cur, MONITOR_DEFAULTTONULL);
        if (curMon && curMon != mon) {
            MONITORINFO mi{};
            mi.cbSize = sizeof(mi);
            if (GetMonitorInfoW(mon, &mi)) {
                const LONG distToTop = std::abs(anchor.y - mi.rcMonitor.top);
                const LONG distToBottom = std::abs(anchor.y - mi.rcMonitor.bottom);
                const LONG dx = std::abs(anchor.x - cur.x);
                const LONG dy = std::abs(anchor.y - cur.y);
                // 锚点紧贴两屏水平交界线且光标就在邻近区域内，直接锁定光标所在屏幕
                if ((distToTop <= 8 || distToBottom <= 8) && dx <= 180 && dy <= 180) {
                    return curMon;
                }
            }
        }
    }
    return mon;
}

/// 判断指定窗口是否属于任务栏或托盘溢出窗口白名单 (Shell_TrayWnd, Shell_SecondaryTrayWnd, NotifyIconOverflowWindow, TopLevelWindowForOverflowXamlIsland, XamlExplorerHostIslandWindow, TrayNotifyWnd, SysPager, ToolbarWindow32)
inline bool isTaskbarOrOverflowWindow(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return false;
    auto matchClass = [](HWND h) {
        wchar_t cls[128] = {};
        if (GetClassNameW(h, cls, static_cast<int>(sizeof(cls) / sizeof(cls[0]))) == 0) return false;
        if (_wcsicmp(cls, L"Shell_TrayWnd") == 0 ||
            _wcsicmp(cls, L"Shell_SecondaryTrayWnd") == 0 ||
            _wcsicmp(cls, L"NotifyIconOverflowWindow") == 0 ||
            _wcsicmp(cls, L"TopLevelWindowForOverflowXamlIsland") == 0 ||
            _wcsicmp(cls, L"XamlExplorerHostIslandWindow") == 0 ||
            _wcsicmp(cls, L"TrayNotifyWnd") == 0 ||
            _wcsicmp(cls, L"SysPager") == 0 ||
            _wcsicmp(cls, L"ToolbarWindow32") == 0) {
            return true;
        }
        // 对 Windows 11 WinUI/XAML 岛屿窗口增强检测 (DesktopWindowContentBridge 归属于 Shell 进程时属于任务栏/托盘)
        if (_wcsicmp(cls, L"Windows.UI.Composition.DesktopWindowContentBridge") == 0) {
            HWND shell = GetShellWindow();
            if (shell) {
                DWORD shellPid = 0, targetPid = 0;
                GetWindowThreadProcessId(shell, &shellPid);
                GetWindowThreadProcessId(h, &targetPid);
                if (shellPid != 0 && targetPid == shellPid) return true;
            }
        }
        return false;
    };
    if (matchClass(hwnd)) return true;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (root && root != hwnd && matchClass(root)) return true;
    return false;
}

}  // namespace tools3000::tray

#endif  // TOOLS3000_TRAY_TRAYPLACEMENT_H
