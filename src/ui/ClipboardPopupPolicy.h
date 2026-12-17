#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ClipboardPopupPolicy.h — 剪贴板原生悬浮面板纯策略与多屏混合 DPI 定位求解器 (SSOT)
//
// 职责 (SRP / 零 WebView2 依赖 / 零 HWND 离线可测):
//   1. 多屏混合 DPI 零错乱定位求解器（follow_mouse / remember_last / fixed + 拔副屏归一化回退）；
//   2. 无焦点悬浮态失焦自动隐藏与热键显隐裁决（含拖拽驻留、不关粘贴宽限与 hideOnBlur 门控）；
//   3. 合法粘贴目标前台窗口过滤与归一化。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_CLIPBOARDPOPUPPOLICY_H
#define TOOLS3000_UI_CLIPBOARDPOPUPPOLICY_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "clipboard/ClipboardManager.h"
#include "core/utils/DpiUtils.h"

#include <windows.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <string>
#include <vector>

namespace tools3000::ui {

struct ClipboardPopupPolicy {
    static constexpr int MIN_WINDOW_WIDTH_DIP = 380;
    static constexpr int MIN_WINDOW_HEIGHT_DIP = 360;
    static constexpr uint64_t NATIVE_DRAG_HIDE_GRACE_MS = 1200;
    static constexpr uint64_t PASTE_KEEP_OPEN_GRACE_MS = 1200;

    /// 纯数学多屏定位描述与求解输入（支持 100% 无 HWND 确定性多屏混合 DPI 单元测试）
    struct MonitorLayoutTarget {
        std::string deviceName;
        RECT workArea{};
        unsigned dpi = 96;
        bool isPrimary = false;
    };

    struct PlacementInput {
        std::string mode = "follow_mouse";  // "follow_mouse" | "remember_last" | "fixed"
        int widthDip = 760;
        int heightDip = 560;
        bool hasAnchor = false;
        int anchorX = 0;
        int anchorY = 0;
        double anchorRelX = 0.5;
        double anchorRelY = 0.38;
        std::string anchorMonitorDevice;
    };

    struct ResolvedPlacement {
        RECT rect{};
        unsigned targetDpi = 96;
        std::string targetMonitorDevice;
        bool usedFallbackMonitor = false;
    };

    /// 世界级多屏零错乱定位求解器：
    /// - follow_mouse: 恒定居中于当前活动/鼠标显示器黄金视区，严格按目标屏 DPI 换算逻辑 DIP 宽高；
    /// - remember_last / fixed: 优先命中记录显示器与精确坐标；当外接副屏拔掉时按相对锚点安全回退主屏可见区，绝不掉出屏幕外。
    static inline ResolvedPlacement resolveTargetPlacement(
        const PlacementInput& input,
        const std::vector<MonitorLayoutTarget>& monitors,
        const std::string& activeMonitorDevice) noexcept {
        ResolvedPlacement out{};
        if (monitors.empty()) {
            out.rect = RECT{100, 100, 100 + std::clamp(input.widthDip, MIN_WINDOW_WIDTH_DIP, 2400),
                            100 + std::clamp(input.heightDip, MIN_WINDOW_HEIGHT_DIP, 1600)};
            out.targetDpi = 96;
            return out;
        }

        auto findByDevice = [&](const std::string& dev) -> const MonitorLayoutTarget* {
            if (dev.empty()) return nullptr;
            for (const auto& m : monitors) {
                if (_stricmp(m.deviceName.c_str(), dev.c_str()) == 0) return &m;
            }
            return nullptr;
        };
        auto findPrimary = [&]() -> const MonitorLayoutTarget* {
            for (const auto& m : monitors) {
                if (m.isPrimary) return &m;
            }
            return &monitors.front();
        };

        const MonitorLayoutTarget* activeMon = findByDevice(activeMonitorDevice);
        if (!activeMon) activeMon = findPrimary();

        const bool useSavedAnchor =
            (input.mode == "fixed" || input.mode == "remember_last") && input.hasAnchor;

        const MonitorLayoutTarget* targetMon = activeMon;
        bool exactMonitorFound = false;
        if (useSavedAnchor) {
            if (const auto* byDev = findByDevice(input.anchorMonitorDevice)) {
                targetMon = byDev;
                exactMonitorFound = true;
            } else {
                // 兼容仅填写了 X/Y 坐标但未绑定设备名的场景：按坐标落点反查显示器
                for (const auto& m : monitors) {
                    if (input.anchorX >= m.workArea.left && input.anchorX < m.workArea.right &&
                        input.anchorY >= m.workArea.top && input.anchorY < m.workArea.bottom) {
                        targetMon = &m;
                        exactMonitorFound = true;
                        break;
                    }
                }
                if (!exactMonitorFound) {
                    targetMon = findPrimary();
                    out.usedFallbackMonitor = true;
                }
            }
        }

        const RECT work = targetMon->workArea;
        const unsigned dpi = (targetMon->dpi >= 72) ? targetMon->dpi : 96u;
        const float scale = tools3000::core::dpi::scaleForDpi(dpi);
        const int minW = tools3000::core::dpi::scaleMetric(MIN_WINDOW_WIDTH_DIP, scale);
        const int minH = tools3000::core::dpi::scaleMetric(MIN_WINDOW_HEIGHT_DIP, scale);
        const int workW = (std::max)(minW, static_cast<int>(work.right - work.left));
        const int workH = (std::max)(minH, static_cast<int>(work.bottom - work.top));

        const int desiredDipW = std::clamp(input.widthDip, MIN_WINDOW_WIDTH_DIP, 2400);
        const int desiredDipH = std::clamp(input.heightDip, MIN_WINDOW_HEIGHT_DIP, 1600);
        int targetW = std::clamp(tools3000::core::dpi::scaleMetric(desiredDipW, scale), minW, workW);
        int targetH = std::clamp(tools3000::core::dpi::scaleMetric(desiredDipH, scale), minH, workH);

        int x = 0;
        int y = 0;
        if (!useSavedAnchor) {
            // follow_mouse 或首次尚未记录锚点：在当前活动显示器黄金视区居中（左右预留边距防紧贴）
            const int maxCenterW = (std::max)(minW, workW - 32);
            const int maxCenterH = (std::max)(minH, workH - 32);
            targetW = (std::min)(targetW, maxCenterW);
            targetH = (std::min)(targetH, maxCenterH);
            x = work.left + (workW - targetW) / 2;
            y = work.top + static_cast<int>((workH - targetH) * 0.38);
        } else if (exactMonitorFound) {
            // 精准落位至已记录显示器坐标，并严密钳制不掉出工作区边界
            x = std::clamp(input.anchorX, static_cast<int>(work.left), static_cast<int>(work.right - targetW));
            y = std::clamp(input.anchorY, static_cast<int>(work.top), static_cast<int>(work.bottom - targetH));
        } else {
            // 目标外接副屏已断开：按归一化相对比例平滑回退至主屏对应可视位置，插回副屏后自动恢复原固定位
            const double relX = std::clamp(input.anchorRelX, 0.0, 1.0);
            const double relY = std::clamp(input.anchorRelY, 0.0, 1.0);
            x = work.left + static_cast<int>(std::lround((workW - targetW) * relX));
            y = work.top + static_cast<int>(std::lround((workH - targetH) * relY));
            x = std::clamp(x, static_cast<int>(work.left), static_cast<int>(work.right - targetW));
            y = std::clamp(y, static_cast<int>(work.top), static_cast<int>(work.bottom - targetH));
        }

        out.rect = RECT{x, y, x + targetW, y + targetH};
        out.targetDpi = dpi;
        out.targetMonitorDevice = targetMon->deviceName;
        return out;
    }

    /// 过滤空句柄、自身及其子窗口与不可见/任务栏窗口，归一化为顶层 GA_ROOT 句柄
    static inline HWND resolveValidTargetForegroundHwnd(HWND candidate, HWND selfHwnd) noexcept {
        return tools3000::clipboard::ClipboardManager::normalizeValidTargetHwnd(candidate, selfHwnd);
    }

    /// 判定按下呼出热键时应隐藏还是强力前置显示（冷启等待中或掉到后台被遮挡时一律前置显示；无焦点置顶悬浮态下再次按热键即刻隐藏）
    static constexpr bool shouldHideOnToggle(
        bool visible,
        bool pendingReveal,
        bool foregroundActive,
        bool focusPreserving = false) noexcept {
        return visible && !pendingReveal && (focusPreserving || foregroundActive);
    }

    /// 判定失焦时是否允许自动隐藏剪贴板窗口（受 hideOnBlur 总控；置顶、缩放、原生拖拽、拖拽驻留期、拖拽及不关粘贴宽限期内严禁误隐藏）
    static inline bool shouldAutoHideOnDeactivate(
        bool visible,
        bool pendingReveal,
        bool pinned,
        bool inSizeMove,
        bool inNativeDrag,
        uint64_t nowTick,
        uint64_t showTick,
        uint64_t lastNativeDragEndTick,
        bool dragSessionHold = false,
        bool hideOnBlurEnabled = true,
        uint64_t lastPasteKeepOpenTick = 0) noexcept {
        if (!hideOnBlurEnabled || !visible || pendingReveal || pinned || inSizeMove || inNativeDrag || dragSessionHold) {
            return false;
        }
        if (nowTick >= showTick && (nowTick - showTick) <= 200) {
            return false;
        }
        if (lastNativeDragEndTick != 0 &&
            nowTick >= lastNativeDragEndTick &&
            (nowTick - lastNativeDragEndTick) < NATIVE_DRAG_HIDE_GRACE_MS) {
            return false;
        }
        if (lastPasteKeepOpenTick != 0 &&
            nowTick >= lastPasteKeepOpenTick &&
            (nowTick - lastPasteKeepOpenTick) < PASTE_KEEP_OPEN_GRACE_MS) {
            return false;
        }
        return true;
    }

    /// 判定全局鼠标窗外点击事件是否应触发失焦自动隐藏检查（#117 双保险核心策略）：
    /// - 窗口不可见、非鼠标按键按下或点击落在面板自身矩形内：直接忽略；
    /// - 处于无焦点打开态 (!focusActivated)：立即触发失焦隐藏判定；
    /// - 处于激活态 (focusActivated) 但真实 Win32 前台窗口已非自身 (!foregroundMatchesSelf)：
    ///   防止激活态与真实前台失步导致点击桌面空白处无法收起，同样触发隐藏判定。
    static constexpr bool shouldTriggerOutsideClickHideCheck(
        bool visible,
        bool isMouseButtonDown,
        bool pointInsideWindow,
        bool focusActivated,
        bool foregroundMatchesSelf) noexcept {
        if (!visible || !isMouseButtonDown || pointInsideWindow) {
            return false;
        }
        return !focusActivated || !foregroundMatchesSelf;
    }

    /// 判定收到异步 windowActivated 动作时是否应确认进入交互激活态：
    /// 必须同时满足窗口仍可见、Win32 前台句柄确实归属本窗且已摘除 WS_EX_NOACTIVATE，
    /// 彻底阻断 winit::show() 期间瞬态 WM_ACTIVATE 误将无焦点悬浮态改写为激活态。
    static constexpr bool shouldAcceptWindowActivated(
        bool visible,
        bool foregroundMatchesSelf,
        bool hasNoActivateExStyle) noexcept {
        return visible && foregroundMatchesSelf && !hasNoActivateExStyle;
    }

    /// 判定异步 windowDeactivated / hideWindow 事件的 showEpoch 是否仍然有效（防止旧关闭态反杀刚重开的新窗口）
    static constexpr bool isPopupActionEpochFresh(uint64_t requestEpoch, uint64_t currentEpoch) noexcept {
        return requestEpoch == 0 || requestEpoch >= currentEpoch;
    }

    /// 判定底层物理滚轮事件 (WM_MOUSEWHEEL / WM_MOUSEHWHEEL) 是否应由无焦点剪贴板浮窗接管转发：
    /// - 仅在浮窗可见、有效、未处拖移缩放或原生 OLE 拖拽期间触发；
    /// - 若浮窗自身已是 Win32 前台活动窗口，直接返回 false 交由系统原生路由（零多事）；
    /// - 若按下 Ctrl/Alt/Win（如电影放大、WindowKit 调透明度）或按住右/中/侧键（摇杆手势），优先让位；
    /// - 仅当物理光标落在浮窗矩形内且无更高 Z 序非穿透窗口遮挡时返回 true，彻底绕开系统 MouseWheelRouting=0 限制。
    static constexpr bool shouldForwardHoverWheelToPopup(
        bool visible,
        bool hasValidHwnd,
        bool inSizeMove,
        bool inNativeDrag,
        bool foregroundMatchesSelf,
        bool pointUnoccludedOnPopup,
        bool blockedModifierDown,
        bool mouseGestureButtonDown) noexcept {
        if (!visible || !hasValidHwnd || inSizeMove || inNativeDrag) {
            return false;
        }
        if (foregroundMatchesSelf) {
            return false;
        }
        if (blockedModifierDown || mouseGestureButtonDown) {
            return false;
        }
        return pointUnoccludedOnPopup;
    }

    /// 按 Win32 WM_MOUSEWHEEL / WM_MOUSEHWHEEL 契约合成转发 WPARAM：
    /// 高 16 位原样保留 MSLLHOOKSTRUCT.mouseData 原始滚轮增量（完整兼容高精度触控板与无极滚轮），
    /// 低 16 位精确填充 Shift / 左键状态（支持 Shift+滚轮横向滚动）。
    static constexpr WPARAM buildWheelForwardWParam(
        DWORD mouseData,
        bool shiftDown,
        bool leftButtonDown) noexcept {
        const uint16_t wheelDeltaBits = static_cast<uint16_t>((mouseData >> 16) & 0xFFFFu);
        uint16_t keyFlags = 0;
        if (shiftDown) keyFlags |= static_cast<uint16_t>(MK_SHIFT);
        if (leftButtonDown) keyFlags |= static_cast<uint16_t>(MK_LBUTTON);
        return static_cast<WPARAM>((static_cast<uint32_t>(wheelDeltaBits) << 16) | static_cast<uint32_t>(keyFlags));
    }

    /// 按 Win32 WM_MOUSEWHEEL / WM_MOUSEHWHEEL 契约将屏幕物理坐标打包为有符号 16 位 LPARAM（副屏负坐标安全）
    static constexpr LPARAM buildWheelForwardLParam(POINT screenPt) noexcept {
        const uint32_t lo = static_cast<uint16_t>(static_cast<int16_t>(screenPt.x));
        const uint32_t hi = static_cast<uint16_t>(static_cast<int16_t>(screenPt.y));
        return static_cast<LPARAM>(lo | (hi << 16));
    }
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_CLIPBOARDPOPUPPOLICY_H
