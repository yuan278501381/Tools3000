#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// EmptySpaceDoubleClick — 桌面与任务栏空白处左键双击检测与安全命中判定
//
// 职责:
//   1. 定义空白处左键双击规范编码 ("LDBL") 与系统时间/空间容差匹配器（纯逻辑可单测）
//   2. 提供零远程内存注入的桌面/任务栏空白处双重判定（Win32 窗口链 + UIA/MSAA 探针，Fail-Closed）
//   3. 严格避免误触发桌面图标、重命名框、任务栏按钮、开始按钮、系统托盘与第三方嵌入组件（如 TrafficMonitor）
//   4. 承载存量用户一次性默认关闭预设迁移与运行时零开销原子状态同步
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_EMPTYSPACEDOUBLECLICK_H
#define TOOLS3000_GESTURE_EMPTYSPACEDOUBLECLICK_H

#include "gesture/GestureProfile.h"

#include <windows.h>

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <cwctype>
#include <functional>
#include <string>
#include <string_view>
#include <unordered_map>
#include <vector>

namespace tools3000::gesture {

/// 桌面/任务栏空白处左键双击规范手势编码（SSOT，与 Rust GPUI 端 1:1 对齐）
inline constexpr const char* kEmptySpaceDoubleClickCode = "LDBL";
inline constexpr const char* kDesktopSpecialProfileName = "special_desktop";
inline constexpr const char* kTaskbarSpecialProfileName = "special_taskbar";

/// 系统双击时间/空间阈值安全常量（零魔术字面量）
inline constexpr int64_t kMinDoubleClickIntervalMs = 100;
inline constexpr int64_t kMaxDoubleClickIntervalMs = 1500;
inline constexpr int64_t kDefaultDoubleClickIntervalMs = 500;
inline constexpr int kMinDoubleClickRadiusPx = 4;
inline constexpr DWORD kUiaEmptySpaceTimeoutMs = 200;

/// UIA ControlType 稳定常量（与 UIAutomationClient.h 1:1 对齐，零头文件污染便于离线纯单测）
inline constexpr int kUiaCtrlTypeButton = 50000;
inline constexpr int kUiaCtrlTypeCheckBox = 50002;
inline constexpr int kUiaCtrlTypeEdit = 50004;
inline constexpr int kUiaCtrlTypeHyperlink = 50005;
inline constexpr int kUiaCtrlTypeImage = 50006;
inline constexpr int kUiaCtrlTypeListItem = 50007;
inline constexpr int kUiaCtrlTypeList = 50008;
inline constexpr int kUiaCtrlTypeMenuItem = 50011;
inline constexpr int kUiaCtrlTypeTabItem = 50019;
inline constexpr int kUiaCtrlTypeText = 50020;
inline constexpr int kUiaCtrlTypeToolBar = 50021;
inline constexpr int kUiaCtrlTypeCustom = 50025;
inline constexpr int kUiaCtrlTypeGroup = 50026;
inline constexpr int kUiaCtrlTypeDataItem = 50029;
inline constexpr int kUiaCtrlTypeSplitButton = 50031;
inline constexpr int kUiaCtrlTypeWindow = 50032;
inline constexpr int kUiaCtrlTypePane = 50033;

/// MSAA 角色稳定常量（与 oleacc.h 1:1 对齐）
inline constexpr long kMsaaRoleWindow = 9;
inline constexpr long kMsaaRoleClient = 10;
inline constexpr long kMsaaRolePane = 16;
inline constexpr long kMsaaRoleList = 33;
inline constexpr long kMsaaRoleListItem = 34;

/// 空白处命中目标分类
enum class EmptySpaceHitTarget : uint8_t {
    None = 0,
    Desktop = 1,
    Taskbar = 2
};

/// 双击时间与空间半径阈值
struct DoubleClickThreshold {
    int64_t maxIntervalMs = kDefaultDoubleClickIntervalMs;
    int maxDeltaX = kMinDoubleClickRadiusPx;
    int maxDeltaY = kMinDoubleClickRadiusPx;
};

/// UIA 叶子元素与直接父元素元数据快照（供纯策略判定与单元测试）
struct UiaEmptySpaceSnapshot {
    bool querySucceeded = false;
    int controlType = 0;
    std::wstring className;
    std::wstring automationId;
    std::wstring parentClassName;
    std::wstring parentAutomationId;
};

/// MSAA 桌面命中快照（仅在 UIA 不可用时作为桌面安全回退）
struct MsaaDesktopSnapshot {
    bool querySucceeded = false;
    bool isChildSelf = false;
    long role = 0;
};

/// 零分配判断手势编码是否为“空白处左键双击 (LDBL)”（大小写不敏感，容忍首尾空白）
inline constexpr bool isEmptySpaceDoubleClickCode(std::string_view code) noexcept {
    while (!code.empty() && (code.front() == ' ' || code.front() == '\t')) {
        code.remove_prefix(1);
    }
    while (!code.empty() && (code.back() == ' ' || code.back() == '\t')) {
        code.remove_suffix(1);
    }
    if (code.size() != 4) {
        return false;
    }
    auto up = [](char c) constexpr noexcept -> char {
        return (c >= 'a' && c <= 'z') ? static_cast<char>(c - 'a' + 'A') : c;
    };
    return up(code[0]) == 'L' && up(code[1]) == 'D' && up(code[2]) == 'B' && up(code[3]) == 'L';
}

/// 检查指定 Profile 是否启用了空白处左键双击 ("LDBL") 有效动作
inline bool hasEnabledEmptySpaceDoubleClickInProfile(const GestureProfile& profile) noexcept {
    const auto mapping = profile.findMapping(kEmptySpaceDoubleClickCode);
    return mapping.has_value() && mapping->enabled && mapping->action.type != ActionType::None;
}

/// 综合判定桌面或任务栏配置集中是否存在任一启用的 "LDBL" 映射（决定热路径 m_leftDoubleClickArmed 开关）
inline bool hasAnyEnabledEmptySpaceDoubleClickPreset(
    const std::unordered_map<std::string, GestureProfile>& profiles) noexcept {
    if (const auto itDesktop = profiles.find(kDesktopSpecialProfileName);
        itDesktop != profiles.end() && hasEnabledEmptySpaceDoubleClickInProfile(itDesktop->second)) {
        return true;
    }
    if (const auto itTaskbar = profiles.find(kTaskbarSpecialProfileName);
        itTaskbar != profiles.end() && hasEnabledEmptySpaceDoubleClickInProfile(itTaskbar->second)) {
        return true;
    }
    return false;
}

/// 纯逻辑左键双击时间/空间状态机（防修饰键干扰、防拖拽后单击误判、防三连击双触发）
class EmptySpaceDoubleClickMatcher {
public:
    void reset() noexcept {
        m_hasFirstClick = false;
        m_leftPressed = false;
        m_dragExceededDuringHold = false;
        m_firstClickPt = {0, 0};
        m_firstClickMs = 0;
    }

    /// 左键按住期间指针移动：一旦超出双击容差半径立即清除首击资格，避免“框选/拖拽后紧接单击”误判为双击
    void onPointerMove(POINT pt, const DoubleClickThreshold& threshold) noexcept {
        if (!m_leftPressed || m_dragExceededDuringHold) {
            return;
        }
        const int safeDx = (std::max)(1, threshold.maxDeltaX);
        const int safeDy = (std::max)(1, threshold.maxDeltaY);
        const int64_t dx = std::llabs(static_cast<int64_t>(pt.x) - static_cast<int64_t>(m_firstClickPt.x));
        const int64_t dy = std::llabs(static_cast<int64_t>(pt.y) - static_cast<int64_t>(m_firstClickPt.y));
        if (dx > safeDx || dy > safeDy) {
            m_dragExceededDuringHold = true;
            m_hasFirstClick = false;
        }
    }

    /// 左键抬起通知：若抬起坐标已偏离首击超过双击容差，立即取消首击资格（防无 Move 包时拖拽后误判双击）
    void onLeftUp(POINT pt, const DoubleClickThreshold& threshold) noexcept {
        if (m_leftPressed && m_hasFirstClick) {
            const int safeDx = (std::max)(1, threshold.maxDeltaX);
            const int safeDy = (std::max)(1, threshold.maxDeltaY);
            const int64_t dx = std::llabs(static_cast<int64_t>(pt.x) - static_cast<int64_t>(m_firstClickPt.x));
            const int64_t dy = std::llabs(static_cast<int64_t>(pt.y) - static_cast<int64_t>(m_firstClickPt.y));
            if (dx > safeDx || dy > safeDy) {
                m_dragExceededDuringHold = true;
                m_hasFirstClick = false;
            }
        }
        m_leftPressed = false;
    }

    /// 兼容无坐标重载（单元测试简化调用）
    void onLeftUp() noexcept {
        m_leftPressed = false;
    }

    /// 处理左键按下事件：命中有效双击时返回 true 并立即消费复位（杜绝三连击连续双触发）
    bool onLeftDown(POINT pt, int64_t nowMs, uint8_t modifiers, const DoubleClickThreshold& threshold) noexcept {
        if (modifiers != 0) {
            reset();
            return false;
        }
        const int64_t safeMaxInterval = std::clamp(
            threshold.maxIntervalMs, kMinDoubleClickIntervalMs, kMaxDoubleClickIntervalMs);
        const int safeDx = (std::max)(1, threshold.maxDeltaX);
        const int safeDy = (std::max)(1, threshold.maxDeltaY);

        if (m_hasFirstClick && !m_dragExceededDuringHold) {
            const int64_t dt = nowMs - m_firstClickMs;
            const int64_t dx = std::llabs(static_cast<int64_t>(pt.x) - static_cast<int64_t>(m_firstClickPt.x));
            const int64_t dy = std::llabs(static_cast<int64_t>(pt.y) - static_cast<int64_t>(m_firstClickPt.y));
            if (dt >= 0 && dt <= safeMaxInterval && dx <= safeDx && dy <= safeDy) {
                // 命中双击：立即消费首击状态，第 3 次点击将重新开始新一轮计时
                m_hasFirstClick = false;
                m_leftPressed = true;
                m_dragExceededDuringHold = false;
                m_firstClickPt = pt;
                m_firstClickMs = nowMs;
                return true;
            }
        }

        m_hasFirstClick = true;
        m_leftPressed = true;
        m_dragExceededDuringHold = false;
        m_firstClickPt = pt;
        m_firstClickMs = nowMs;
        return false;
    }

    bool hasPendingFirstClick() const noexcept { return m_hasFirstClick; }

private:
    bool m_hasFirstClick = false;
    bool m_leftPressed = false;
    bool m_dragExceededDuringHold = false;
    POINT m_firstClickPt{0, 0};
    int64_t m_firstClickMs = 0;
};

namespace detail {

inline bool equalsIgnoreCaseWide(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) return false;
    }
    return true;
}

inline bool containsIgnoreCaseWide(std::wstring_view haystack, std::wstring_view needle) noexcept {
    if (needle.empty() || haystack.size() < needle.size()) return false;
    for (size_t i = 0; i + needle.size() <= haystack.size(); ++i) {
        bool matched = true;
        for (size_t j = 0; j < needle.size(); ++j) {
            if (std::towlower(haystack[i + j]) != std::towlower(needle[j])) {
                matched = false;
                break;
            }
        }
        if (matched) return true;
    }
    return false;
}

}  // namespace detail

/// 纯策略：校验 Win32 窗口父链是否属于桌面空白处候选（含图标隐藏后命中 SHELLDLL_DefView/Progman/WorkerW）
inline bool isDesktopCandidateWindowChain(
    std::wstring_view hitClass,
    const std::vector<std::wstring>& ancestorClasses,
    bool rootHasShellDefView,
    uint32_t hitPid,
    uint32_t rootPid) noexcept {
    if (hitClass.empty()) return false;
    // 拦截嵌入桌面的第三方进程窗口（如第三方桌面小组件/桌面整理面板）
    if (hitPid != 0 && rootPid != 0 && hitPid != rootPid) return false;

    const std::wstring_view rootClass = ancestorClasses.empty()
        ? hitClass
        : std::wstring_view(ancestorClasses.back());
    const bool validDesktopRoot =
        (rootClass == L"Progman") ||
        (rootClass == L"WorkerW" && rootHasShellDefView);
    if (!validDesktopRoot) return false;

    // 显式排除桌面内联重命名编辑框、菜单与按钮子控件
    if (detail::equalsIgnoreCaseWide(hitClass, L"Edit") ||
        hitClass == L"#32768" ||
        detail::equalsIgnoreCaseWide(hitClass, L"Button")) {
        return false;
    }

    if (hitClass == L"SysListView32") {
        // 桌面 SysListView32 必须位于 SHELLDLL_DefView 下，彻底隔离普通文件夹/对话窗列表
        for (const auto& anc : ancestorClasses) {
            if (anc == L"SHELLDLL_DefView") {
                return true;
            }
        }
        return false;
    }
    if (hitClass == L"SHELLDLL_DefView" || hitClass == L"Progman") {
        return true;
    }
    if (hitClass == L"WorkerW") {
        return rootHasShellDefView;
    }
    return false;
}

/// 纯策略：校验 Win32 窗口父链是否属于任务栏空白处候选（严防第三方内嵌组件与托盘/开始按钮误触）
inline bool isTaskbarCandidateWindowChain(
    std::wstring_view hitClass,
    const std::vector<std::wstring>& ancestorClasses,
    uint32_t hitPid,
    uint32_t rootPid) noexcept {
    if (hitClass.empty()) return false;
    // 关键护栏：TrafficMonitor / EverythingToolbar 等通过 SetParent 嵌入任务栏的第三方进程组件
    // 与 Shell_TrayWnd 进程 PID 不同，此处 O(1) 100% 精准排除！
    if (hitPid != 0 && rootPid != 0 && hitPid != rootPid) return false;

    const std::wstring_view rootClass = ancestorClasses.empty()
        ? hitClass
        : std::wstring_view(ancestorClasses.back());
    if (rootClass != L"Shell_TrayWnd" && rootClass != L"Shell_SecondaryTrayWnd") {
        return false;
    }

    auto isBlockedTaskbarChildClass = [](std::wstring_view cls) noexcept -> bool {
        return cls == L"Start" ||
               cls == L"TrayButton" ||
               cls == L"TrayNotifyWnd" ||
               cls == L"SysPager" ||
               cls == L"ToolbarWindow32" ||
               cls == L"TrayClockWClass" ||
               cls == L"ClockButton" ||
               cls == L"TrayShowDesktopButtonWClass" ||
               cls == L"Button" ||
               cls == L"SearchBox" ||
               cls == L"TrayDummySearchControl" ||
               cls == L"Edit" ||
               cls == L"NotifyIconOverflowWindow" ||
               cls == L"TopLevelWindowForOverflowXamlIsland" ||
               cls == L"TaskListThumbnailWnd" ||
               cls == L"XamlExplorerHostIslandWindow" ||
               cls == L"#32768";
    };

    if (isBlockedTaskbarChildClass(hitClass)) {
        return false;
    }
    // 检查中间子容器（排除末尾 rootClass 本身）
    for (size_t i = 0; i + 1 < ancestorClasses.size(); ++i) {
        if (isBlockedTaskbarChildClass(ancestorClasses[i])) {
            return false;
        }
    }
    return true;
}

/// 纯策略：校验 UIA 叶子元素是否严格对应桌面空白处（Fail-Closed：绝不误触发图标/文字/重命名框）
inline bool isDesktopEmptySpaceUiaHit(const UiaEmptySpaceSnapshot& snap) noexcept {
    if (!snap.querySucceeded) {
        return false;
    }
    return snap.controlType == kUiaCtrlTypeList ||
           snap.controlType == kUiaCtrlTypePane ||
           snap.controlType == kUiaCtrlTypeWindow;
}

/// 纯策略：校验 MSAA 桌面回退探针是否严格对应桌面空白处（Fail-Closed）
inline bool isDesktopEmptySpaceMsaaHit(const MsaaDesktopSnapshot& snap) noexcept {
    if (!snap.querySucceeded || !snap.isChildSelf) {
        return false;
    }
    return snap.role == kMsaaRoleList ||
           snap.role == kMsaaRoleClient ||
           snap.role == kMsaaRoleWindow ||
           snap.role == kMsaaRolePane;
}

/// 纯策略：校验 UIA 叶子元素是否严格对应 Win10/Win11 任务栏空白处（Fail-Closed）
inline bool isTaskbarEmptySpaceUiaHit(const UiaEmptySpaceSnapshot& snap) noexcept {
    if (!snap.querySucceeded) {
        return false;
    }

    static constexpr std::wstring_view kBlockedTokens[] = {
        L"SystemTray",
        L"TrayNotify",
        L"TrayClock",
        L"Notification",
        L"ControlCenter",
        L"Chevron",
        L"ShowDesktop",
        L"StartButton",
        L"Search",
        L"TaskView",
        L"Widgets",
        L"Widget",
        L"Copilot",
        L"Chat",
        L"Appid:",
        L"TaskListButton",
        L"TaskListLabeled",
        L"ToggleButton",
        L"OmniButton",
        L"NormalButton",
        L"Clock",
        L"InputIndicator",
        L"PenWorkspace",
        L"TouchKeyboard",
        L"VirtualTouchpad",
        L"MeetNow",
        L"NewsAndInterests",
        L"Cortana",
        L"Overflow",
    };

    auto hitsBlockedToken = [&](std::wstring_view text) noexcept -> bool {
        if (text.empty()) return false;
        for (const auto token : kBlockedTokens) {
            if (detail::containsIgnoreCaseWide(text, token)) {
                return true;
            }
        }
        return false;
    };

    if (hitsBlockedToken(snap.className) ||
        hitsBlockedToken(snap.automationId) ||
        hitsBlockedToken(snap.parentClassName) ||
        hitsBlockedToken(snap.parentAutomationId)) {
        return false;
    }

    if (snap.controlType == kUiaCtrlTypePane || snap.controlType == kUiaCtrlTypeWindow) {
        return true;
    }

    if (snap.controlType == kUiaCtrlTypeToolBar) {
        // Win10 经典任务栏应用列表空白尾部为 MSTaskListWClass (ToolBar)，严禁放行托盘 ToolbarWindow32
        return snap.className == L"MSTaskListWClass" ||
               snap.className == L"MSTaskSwWClass" ||
               snap.className == L"ReBarWindow32" ||
               snap.className == L"Shell_TrayWnd" ||
               snap.className == L"Shell_SecondaryTrayWnd";
    }

    if (snap.controlType == kUiaCtrlTypeGroup || snap.controlType == kUiaCtrlTypeCustom) {
        // Win11 XAML 任务栏空白画布背景容器显式白名单
        static constexpr std::wstring_view kAllowedTaskbarCanvasTokens[] = {
            L"TaskbarFrame",
            L"TaskbarBackground",
            L"RootGrid",
            L"DesktopWindowContentBridge",
            L"Shell_TrayWnd",
            L"Shell_SecondaryTrayWnd",
        };
        for (const auto token : kAllowedTaskbarCanvasTokens) {
            if (detail::containsIgnoreCaseWide(snap.className, token) ||
                detail::containsIgnoreCaseWide(snap.automationId, token)) {
                return true;
            }
        }
    }

    return false;
}

/// 查询当前系统双击时间与空间容差阈值
DoubleClickThreshold querySystemDoubleClickThreshold() noexcept;

/// 实机空白处安全探测（运行在后台工作线程：Win32 窗口链 + 进程外 UIA/MSAA，零远程内存注入，Fail-Closed）
EmptySpaceHitTarget probeEmptySpaceAtPoint(
    POINT pt,
    bool allowDesktop,
    bool allowTaskbar,
    HWND* outRootHwnd = nullptr) noexcept;

/// 一次性安全迁移存量用户配置：向已保存的 special_desktop / special_taskbar 注入默认关闭的 LDBL 预设
bool migrateEmptySpaceDoubleClickPresets(
    std::unordered_map<std::string, GestureProfile>& loadedProfiles);

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_EMPTYSPACEDOUBLECLICK_H
