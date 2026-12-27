#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ClipboardPopupPolicy.h — 剪贴板原生悬浮面板纯策略与多屏混合 DPI 定位求解器 (SSOT)
//
// 职责 (SRP / 零 WebView2 依赖 / 零 HWND 离线可测):
//   1. 多屏混合 DPI 零错乱定位求解器（follow_mouse / center / remember_last / fixed + 拔副屏归一化回退）；
//   2. 固定弹窗宽/高锁定与单双栏自适应宽度策略（#159 / #518）；
//   3. 无焦点悬浮态失焦自动隐藏与热键显隐裁决（含拖拽驻留、不关粘贴宽限与 hideOnBlur 门控）；
//   4. 合法粘贴目标前台窗口过滤与归一化。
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
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::ui {

struct ClipboardPopupPolicy {
    static constexpr int MIN_WINDOW_WIDTH_DIP = 380;
    static constexpr int MIN_WINDOW_HEIGHT_DIP = 360;
    static constexpr int DEFAULT_SINGLE_PANE_WIDTH_DIP = 420;
    static constexpr int MAX_SINGLE_PANE_WIDTH_DIP = 1200;
    static constexpr int MIN_SPLIT_PANE_WIDTH_DIP = 560;
    static constexpr int DEFAULT_SPLIT_PANE_WIDTH_DIP = 760;
    static constexpr uint64_t NATIVE_DRAG_HIDE_GRACE_MS = 1200;
    static constexpr uint64_t PASTE_KEEP_OPEN_GRACE_MS = 1200;
    static constexpr uint64_t HOVER_PREVIEW_POST_DRAG_GUARD_MS = 250;

    /// 判断当前配置是否处于单栏（无右侧详情栏）形态（#159）
    static constexpr bool isEffectiveSinglePaneMode(bool showPreviewPane, bool minimalMode) noexcept {
        return !showPreviewPane || minimalMode;
    }

    /// 按单/双栏形态解析生效逻辑宽度 (DIP)（#159）
    static constexpr int effectiveWidthDipForMode(
        bool showPreviewPane,
        bool minimalMode,
        int singlePaneWidthDip,
        int splitPaneWidthDip) noexcept {
        if (isEffectiveSinglePaneMode(showPreviewPane, minimalMode)) {
            return std::clamp(singlePaneWidthDip, MIN_WINDOW_WIDTH_DIP, MAX_SINGLE_PANE_WIDTH_DIP);
        }
        return std::clamp(splitPaneWidthDip, MIN_SPLIT_PANE_WIDTH_DIP, 2400);
    }

    /// 解析剪贴板配置当前生效的逻辑弹窗宽度 (DIP)（#159 + #518 + #553）：
    /// - 开启 lockWindowBounds（锁定/固定弹窗尺寸）时，严格采用 windowWidthDip（380..2400），
    ///   单栏/双栏/极简模式切换绝不发生宽度漂移；
    /// - 未锁定时：
    ///   1. 若 windowWidthDip 已与当前栏位宽度一致，直接返回；
    ///   2. 若属于仅切换单/双栏标志而未同步 windowWidthDip 的遗留结构（windowWidthDip 仍等于另一栏
    ///      记忆宽度且未突破当前栏位软边界），则回落当前栏位宽度；
    ///   3. 其余所有情形一律优先采用 windowWidthDip，彻底杜绝旧 splitPaneWidthDip / singlePaneWidthDip
    ///      吞掉用户设置页或 updateSettings 写入的新弹出宽度。
    static inline int resolveEffectiveWidthDip(
        const tools3000::clipboard::ClipboardSettings& cfg) noexcept {
        const int clampedWindowW = std::clamp(cfg.windowWidthDip, MIN_WINDOW_WIDTH_DIP, 2400);
        if (cfg.lockWindowBounds) {
            return clampedWindowW;
        }
        const bool isSingle = isEffectiveSinglePaneMode(cfg.showPreviewPane, cfg.minimalMode);
        const int modeW = effectiveWidthDipForMode(
            cfg.showPreviewPane, cfg.minimalMode, cfg.singlePaneWidthDip, cfg.splitPaneWidthDip);
        if (clampedWindowW == modeW) {
            return modeW;
        }
        if (isSingle) {
            if (cfg.singlePaneWidthDip == MAX_SINGLE_PANE_WIDTH_DIP && clampedWindowW > MAX_SINGLE_PANE_WIDTH_DIP) {
                return clampedWindowW;
            }
            const int otherSplitW = std::clamp(cfg.splitPaneWidthDip, MIN_SPLIT_PANE_WIDTH_DIP, 2400);
            if (clampedWindowW == otherSplitW && otherSplitW != modeW) {
                return modeW;
            }
            return clampedWindowW;
        }
        if (cfg.splitPaneWidthDip == MIN_SPLIT_PANE_WIDTH_DIP && clampedWindowW < MIN_SPLIT_PANE_WIDTH_DIP) {
            return clampedWindowW;
        }
        const int otherSingleW = std::clamp(cfg.singlePaneWidthDip, MIN_WINDOW_WIDTH_DIP, MAX_SINGLE_PANE_WIDTH_DIP);
        if (clampedWindowW == otherSingleW && otherSingleW != modeW) {
            return modeW;
        }
        return clampedWindowW;
    }

    /// 判定用户在弹窗上手动拖拽缩放边缘后，是否应自动将新宽高持久化回写设置（#553 策略 1 · 零新开关）：
    /// - 仅在 "remember_last"（记住上次位置与大小）且未开启 lockWindowBounds 时持久化回写；
    /// - 在 "follow_mouse" / "center" / "fixed" 模式下，日常缩放仅在当前可见会话内临时展开视野，
    ///   严禁覆写设置页预设的弹出宽高，下次隐藏重新呼出时恢复设置页预设尺寸；
    /// - "fixed" 模式下如需更新固定坐标与尺寸，仅通过显式「固定当前位置与尺寸 (captureCurrentBoundsAsFixed)」捕获。
    static constexpr bool shouldPersistInteractiveResize(
        std::string_view windowPositionMode,
        bool lockWindowBounds) noexcept {
        return !lockWindowBounds && windowPositionMode == "remember_last";
    }

    /// 切换单栏/双栏时的窗口宽度平滑伸缩求解器（#159）：
    /// - 保持顶边 Y 与物理高度不变；
    /// - 优先固定左边缘向右伸展/收缩；若展开后右缘超出当前显示器工作区，则优雅向左回退贴齐右缘绝不掉出屏幕。
    static inline RECT computeModeResizeRect(
        const RECT& currentRect,
        const RECT& monitorWorkArea,
        unsigned dpi,
        int targetWidthDip) noexcept {
        const unsigned safeDpi = (dpi >= 72u) ? dpi : 96u;
        const float scale = tools3000::core::dpi::scaleForDpi(safeDpi);
        const int minW = tools3000::core::dpi::scaleMetric(MIN_WINDOW_WIDTH_DIP, scale);
        const int workW = (std::max)(minW, static_cast<int>(monitorWorkArea.right - monitorWorkArea.left));
        const int desiredDipW = std::clamp(targetWidthDip, MIN_WINDOW_WIDTH_DIP, 2400);
        const int nextW = std::clamp(tools3000::core::dpi::scaleMetric(desiredDipW, scale), minW, workW);
        const int curH = (std::max)(
            tools3000::core::dpi::scaleMetric(MIN_WINDOW_HEIGHT_DIP, scale),
            static_cast<int>(currentRect.bottom - currentRect.top));

        int nextLeft = currentRect.left;
        if (nextLeft + nextW > monitorWorkArea.right) {
            nextLeft = monitorWorkArea.right - nextW;
        }
        if (nextLeft < monitorWorkArea.left) {
            nextLeft = monitorWorkArea.left;
        }
        int nextTop = currentRect.top;
        if (nextTop + curH > monitorWorkArea.bottom) {
            nextTop = monitorWorkArea.bottom - curH;
        }
        if (nextTop < monitorWorkArea.top) {
            nextTop = monitorWorkArea.top;
        }
        return RECT{nextLeft, nextTop, nextLeft + nextW, nextTop + curH};
    }

    /// 判定在当前模式下是否应启用卡片悬停窗外放大预览 (#160)
    static inline bool shouldShowHoverPreview(
        std::string_view hoverPreviewMode,
        bool showPreviewPane,
        bool minimalMode) noexcept {
        if (hoverPreviewMode == "off") {
            return false;
        }
        if (hoverPreviewMode == "always") {
            return true;
        }
        return isEffectiveSinglePaneMode(showPreviewPane, minimalMode);
    }

    /// 判定剪贴板悬停预览显示请求 (hoverPreviewShow) 是否允许放行 (#567 拖拽竞态根治 SSOT)：
    /// - 面板不可见、缩放/拖移中、原生拖拽中或当前模式禁用悬停预览 -> 拒绝；
    /// - 异步投递期间悬停代际已推进 (requestHoverGen < currentHoverGen) -> 拒绝过期在途请求；
    /// - 实时物理光标未落在剪贴板面板内或已被更高 Z 序非穿透窗口遮挡 -> 拒绝；
    /// - 原生拖拽刚结束的短冷却窗 (HOVER_PREVIEW_POST_DRAG_GUARD_MS) 内拒绝，阻断 DoDragDrop 吞掉
    ///   WM_MOUSELEAVE 后 Slint 残留 has-hover 重派的幽灵预览。
    static constexpr bool shouldAcceptHoverPreviewShow(
        bool visible,
        bool inSizeMove,
        bool inNativeDrag,
        bool policyAllowed,
        uint64_t requestHoverGen,
        uint64_t currentHoverGen,
        bool cursorUnoccludedOnPopup,
        uint64_t nowTick,
        uint64_t lastNativeDragEndTick) noexcept {
        if (!visible || inSizeMove || inNativeDrag || !policyAllowed) {
            return false;
        }
        if (requestHoverGen < currentHoverGen) {
            return false;
        }
        if (!cursorUnoccludedOnPopup) {
            return false;
        }
        if (lastNativeDragEndTick != 0 &&
            nowTick >= lastNativeDragEndTick &&
            (nowTick - lastNativeDragEndTick) < HOVER_PREVIEW_POST_DRAG_GUARD_MS) {
            return false;
        }
        return true;
    }

    /// 判定双击/打开剪贴板图片时是否应启动内置 Picasa 看图器 (#160 兼容旧调用)
    static constexpr bool shouldUseBuiltinPicasaViewer(
        bool picasaPluginEnabled,
        bool viewerExeExists) noexcept {
        return picasaPluginEnabled && viewerExeExists;
    }

    /// 剪贴板图片原图打开策略（按 Windows 系统默认打开方式优先，无默认程序时回退内置 Picasa）
    enum class ImageOpenStrategy : uint8_t {
        SystemDefault = 0,
        BuiltinPicasaFallback = 1,
    };

    static constexpr ImageOpenStrategy resolveImageOpenStrategy(
        bool hasSystemDefaultAssoc,
        bool picasaViewerExists) noexcept {
        if (hasSystemDefaultAssoc) {
            return ImageOpenStrategy::SystemDefault;
        }
        return picasaViewerExists
            ? ImageOpenStrategy::BuiltinPicasaFallback
            : ImageOpenStrategy::SystemDefault;
    }

    /// 纯数学多屏定位描述与求解输入（支持 100% 无 HWND 确定性多屏混合 DPI 单元测试）
    struct MonitorLayoutTarget {
        std::string deviceName;
        RECT workArea{};
        unsigned dpi = 96;
        bool isPrimary = false;
    };

    struct PlacementInput {
        std::string mode = "follow_mouse";  // "follow_mouse" | "center" | "remember_last" | "fixed"
        int widthDip = 760;
        int heightDip = 560;
        bool hasAnchor = false;
        int anchorX = 0;
        int anchorY = 0;
        double anchorRelX = 0.5;
        double anchorRelY = 0.38;
        std::string anchorMonitorDevice;
        bool hasCursorPos = false;
        int cursorX = 0;
        int cursorY = 0;
    };

    struct ResolvedPlacement {
        RECT rect{};
        unsigned targetDpi = 96;
        std::string targetMonitorDevice;
        bool usedFallbackMonitor = false;
    };

    /// 世界级多屏零错乱定位求解器（4 种显式定位模式，100% 向后兼容，#521）：
    /// - follow_mouse: 有实时光标坐标时锚定在光标附近（右下方优先，靠边智能翻转并严格钳制于光标屏工作区内，绝不压任务栏）；无光标坐标时安全回退黄金居中；
    /// - center: 恒定居中于当前活动显示器黄金视区（(workW-targetW)/2, (workH-targetH)*0.38）；
    /// - remember_last: 记住上次拖动位置，首次拖动前回退黄金居中；拔副屏按相对锚点平滑回退主屏；
    /// - fixed: 精准落位于固定坐标 (fixedX, fixedY)；未绑定设备名时按坐标反查/吸附最近显示器并安全钳制。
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
        auto distSqToRect = [](int px, int py, const RECT& r) -> int64_t {
            const int64_t dx = (px < r.left) ? (static_cast<int64_t>(r.left) - px)
                                             : ((px >= r.right) ? (static_cast<int64_t>(px) - r.right + 1) : 0);
            const int64_t dy = (py < r.top) ? (static_cast<int64_t>(r.top) - py)
                                            : ((py >= r.bottom) ? (static_cast<int64_t>(py) - r.bottom + 1) : 0);
            return dx * dx + dy * dy;
        };
        auto findContainingMonitor = [&](int px, int py) -> const MonitorLayoutTarget* {
            for (const auto& m : monitors) {
                if (px >= m.workArea.left && px < m.workArea.right &&
                    py >= m.workArea.top && py < m.workArea.bottom) {
                    return &m;
                }
            }
            return nullptr;
        };
        auto findNearestMonitor = [&](int px, int py) -> const MonitorLayoutTarget* {
            const MonitorLayoutTarget* best = &monitors.front();
            int64_t bestDist = distSqToRect(px, py, best->workArea);
            for (size_t i = 1; i < monitors.size(); ++i) {
                const int64_t d = distSqToRect(px, py, monitors[i].workArea);
                if (d < bestDist) {
                    bestDist = d;
                    best = &monitors[i];
                }
            }
            return best;
        };

        const MonitorLayoutTarget* activeMonByDev = findByDevice(activeMonitorDevice);
        const MonitorLayoutTarget* activeMon = activeMonByDev ? activeMonByDev : findPrimary();

        const bool isFollowMouse = (input.mode == "follow_mouse");
        const bool useCursorPlacement = isFollowMouse && input.hasCursorPos;
        const bool useSavedAnchor =
            (input.mode == "fixed" || input.mode == "remember_last") && input.hasAnchor;

        const MonitorLayoutTarget* targetMon = activeMon;
        bool exactMonitorFound = false;
        if (useCursorPlacement) {
            if (const auto* hit = findContainingMonitor(input.cursorX, input.cursorY)) {
                targetMon = hit;
            } else if (activeMonByDev &&
                       distSqToRect(input.cursorX, input.cursorY, activeMonByDev->workArea) <= 200LL * 200LL) {
                // 光标落在任务栏/屏边非工作区时，优先尊重 Win32 MonitorFromPoint 给出的活动屏设备名
                targetMon = activeMonByDev;
            } else {
                targetMon = findNearestMonitor(input.cursorX, input.cursorY);
            }
        } else if (useSavedAnchor) {
            if (!input.anchorMonitorDevice.empty()) {
                if (const auto* byDev = findByDevice(input.anchorMonitorDevice)) {
                    targetMon = byDev;
                    exactMonitorFound = true;
                } else {
                    targetMon = findPrimary();
                    out.usedFallbackMonitor = true;
                }
            } else if (const auto* hit = findContainingMonitor(input.anchorX, input.anchorY)) {
                // 仅填写了 X/Y 坐标且未绑定设备名：按坐标落点反查目标显示器
                targetMon = hit;
                exactMonitorFound = true;
            } else {
                // 未绑定设备名且手动输入的坐标贴边/位于任务栏区：吸附到最近显示器并按边界钳制
                targetMon = findNearestMonitor(input.anchorX, input.anchorY);
                exactMonitorFound = true;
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
        if (useCursorPlacement) {
            // follow_mouse 实时光标跟随：优先在光标右下方舒适展开，触边自动智能翻转，并严格钳制于工作区内（绝不遮挡任务栏）
            const int pad = tools3000::core::dpi::scaleMetric(8, scale);
            const int offsetX = tools3000::core::dpi::scaleMetric(12, scale);
            const int offsetY = tools3000::core::dpi::scaleMetric(16, scale);
            const int safeLeft = (workW > targetW + pad * 2) ? (work.left + pad) : static_cast<int>(work.left);
            const int safeRight = (workW > targetW + pad * 2) ? (work.right - pad) : static_cast<int>(work.right);
            const int safeTop = (workH > targetH + pad * 2) ? (work.top + pad) : static_cast<int>(work.top);
            const int safeBottom = (workH > targetH + pad * 2) ? (work.bottom - pad) : static_cast<int>(work.bottom);
            const int maxLeft = (std::max)(static_cast<int>(work.left), safeRight - targetW);
            const int maxTop = (std::max)(static_cast<int>(work.top), safeBottom - targetH);

            const int prefX = input.cursorX + offsetX;
            if (prefX >= safeLeft && prefX + targetW <= safeRight) {
                x = prefX;
            } else if (input.cursorX - offsetX - targetW >= safeLeft &&
                       input.cursorX - offsetX <= safeRight) {
                x = input.cursorX - offsetX - targetW;
            } else {
                x = std::clamp(prefX, safeLeft, maxLeft);
            }

            const int prefY = input.cursorY + offsetY;
            if (prefY >= safeTop && prefY + targetH <= safeBottom) {
                y = prefY;
            } else if (input.cursorY - offsetY - targetH >= safeTop &&
                       input.cursorY - offsetY <= safeBottom) {
                y = input.cursorY - offsetY - targetH;
            } else {
                y = std::clamp(prefY, safeTop, maxTop);
            }

            x = std::clamp(x, static_cast<int>(work.left), static_cast<int>(work.right - targetW));
            y = std::clamp(y, static_cast<int>(work.top), static_cast<int>(work.bottom - targetH));
        } else if (!useSavedAnchor) {
            // center、无光标坐标的 follow_mouse 回退，或首次尚未记录锚点的 remember_last/fixed：在当前活动显示器黄金视区居中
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

    /// 判定在剪贴板中执行「贴图到屏幕」后是否应自动关闭剪贴板面板 (#472)：
    /// - 面板已置顶 (windowPinned) 时恒定保持打开；
    /// - 附带自动 OCR 或原位翻译 (autoOcr || autoTranslate) 时需展示结果工作台，自动收起未置顶面板防遮挡；
    /// - 纯贴图（图片 / 文本 / 色卡）严格遵循独立配置 hideOnPin。
    static constexpr bool shouldHideClipboardAfterPin(
        bool hideOnPin,
        bool windowPinned,
        bool autoOcr,
        bool autoTranslate) noexcept {
        if (windowPinned) {
            return false;
        }
        if (autoOcr || autoTranslate) {
            return true;
        }
        return hideOnPin;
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

    /// 按用户全局界面缩放倍率等比换算剪贴板面板逻辑 DIP 尺寸
    static inline int scaleDipByUiMultiplier(int baseDip, float mult) noexcept {
        return (std::max)(1, static_cast<int>(std::lround(baseDip * mult)));
    }

    /// 根据当前剪贴板配置与目标显示器 UI 缩放倍率构造定位求解输入（#453 fixed 与 remember_last 锚点彻底隔离，#518 宽/高锁定直通）
    static inline PlacementInput buildScaledPlacementInput(
        const tools3000::clipboard::ClipboardSettings& cfg,
        float uiScale) {
        PlacementInput pin{};
        pin.mode = tools3000::clipboard::ClipboardManager::normalizeWindowPositionMode(cfg.windowPositionMode);
        pin.widthDip = scaleDipByUiMultiplier(resolveEffectiveWidthDip(cfg), uiScale);
        pin.heightDip = scaleDipByUiMultiplier(std::clamp(cfg.windowHeightDip, MIN_WINDOW_HEIGHT_DIP, 1600), uiScale);
        if (pin.mode == "fixed") {
            pin.hasAnchor = cfg.hasFixedAnchor;
            pin.anchorX = cfg.fixedX;
            pin.anchorY = cfg.fixedY;
            pin.anchorRelX = cfg.fixedRelX;
            pin.anchorRelY = cfg.fixedRelY;
            pin.anchorMonitorDevice = cfg.fixedMonitorDevice;
        } else if (pin.mode == "remember_last") {
            if (cfg.hasLastAnchor) {
                pin.hasAnchor = true;
                pin.anchorX = cfg.lastX;
                pin.anchorY = cfg.lastY;
                pin.anchorRelX = cfg.lastRelX;
                pin.anchorRelY = cfg.lastRelY;
                pin.anchorMonitorDevice = cfg.lastMonitorDevice;
            } else if (cfg.hasFixedAnchor) {
                // 兼容尚未建立独立 last* 锚点的旧配置，平滑回退读取 fixed*
                pin.hasAnchor = true;
                pin.anchorX = cfg.fixedX;
                pin.anchorY = cfg.fixedY;
                pin.anchorRelX = cfg.fixedRelX;
                pin.anchorRelY = cfg.fixedRelY;
                pin.anchorMonitorDevice = cfg.fixedMonitorDevice;
            } else {
                pin.hasAnchor = false;
            }
        } else {
            pin.hasAnchor = false;
        }
        return pin;
    }

    /// 按当前生效单/双栏形态独立持久化记忆宽度 (DIP)
    static inline void persistModeWidthDip(
        tools3000::clipboard::ClipboardSettings& s,
        int dipW) noexcept {
        s.windowWidthDip = std::clamp(dipW, MIN_WINDOW_WIDTH_DIP, 2400);
        if (isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode)) {
            s.singlePaneWidthDip = std::clamp(dipW, MIN_WINDOW_WIDTH_DIP, MAX_SINGLE_PANE_WIDTH_DIP);
        } else {
            s.splitPaneWidthDip = std::clamp(dipW, MIN_SPLIT_PANE_WIDTH_DIP, 2400);
        }
    }

    /// 统一应用设置页提交的窗口定位与尺寸补丁（main.cpp clipboard.updateSettings 与离线单测唯一事实源，#518/#521）：
    /// - 归一化 windowPositionMode（follow_mouse / center / remember_last / fixed）；
    /// - 修改 fixedX / fixedY 时自动置 hasFixedAnchor = true，且若未显式提供 fixedMonitorDevice 则清空旧设备绑定，确保跨屏手填坐标立即生效；
    /// - 修改 windowWidthDip 时立即同步当前栏位宽度（singlePaneWidthDip / splitPaneWidthDip），避免旧栏位宽度覆盖新设定；
    /// - 仅切换 showPreviewPane / minimalMode 且未锁定尺寸时，同步 windowWidthDip 为目标栏位宽度。
    static inline bool applyPlacementSettingsPatch(
        tools3000::clipboard::ClipboardSettings& s,
        const nlohmann::json& params) {
        if (!params.is_object()) return false;
        bool placementChanged = false;
        const bool wasSingle = isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode);
        bool paneToggled = false;

        if (params.contains("showPreviewPane") && params["showPreviewPane"].is_boolean()) {
            s.showPreviewPane = params["showPreviewPane"].get<bool>();
            paneToggled = true;
            placementChanged = true;
        }
        if (params.contains("minimalMode") && params["minimalMode"].is_boolean()) {
            s.minimalMode = params["minimalMode"].get<bool>();
            paneToggled = true;
            placementChanged = true;
        }
        if (params.contains("windowPositionMode") && params["windowPositionMode"].is_string()) {
            s.windowPositionMode = tools3000::clipboard::ClipboardManager::normalizeWindowPositionMode(
                params["windowPositionMode"].get<std::string>());
            placementChanged = true;
        }
        if (params.contains("lockWindowBounds") && params["lockWindowBounds"].is_boolean()) {
            s.lockWindowBounds = params["lockWindowBounds"].get<bool>();
            placementChanged = true;
        }

        auto tryReadIntParam = [&](const char* key, int& outVal) -> bool {
            if (!params.contains(key)) return false;
            const auto& v = params[key];
            if (v.is_number_integer()) {
                outVal = v.get<int>();
                return true;
            }
            if (v.is_number() && !v.is_boolean()) {
                outVal = static_cast<int>(std::lround(v.get<double>()));
                return true;
            }
            return false;
        };

        int parsedInt = 0;
        const bool widthProvided = tryReadIntParam("windowWidthDip", parsedInt);
        if (widthProvided) {
            persistModeWidthDip(s, parsedInt);
            placementChanged = true;
        }
        const bool singleProvided = tryReadIntParam("singlePaneWidthDip", parsedInt);
        if (singleProvided) {
            s.singlePaneWidthDip = std::clamp(parsedInt, MIN_WINDOW_WIDTH_DIP, MAX_SINGLE_PANE_WIDTH_DIP);
            if (!widthProvided && isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode) && !s.lockWindowBounds) {
                s.windowWidthDip = s.singlePaneWidthDip;
            }
            placementChanged = true;
        }
        const bool splitProvided = tryReadIntParam("splitPaneWidthDip", parsedInt);
        if (splitProvided) {
            s.splitPaneWidthDip = std::clamp(parsedInt, MIN_SPLIT_PANE_WIDTH_DIP, 2400);
            if (!widthProvided && !isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode) && !s.lockWindowBounds) {
                s.windowWidthDip = s.splitPaneWidthDip;
            }
            placementChanged = true;
        }
        if (paneToggled && !widthProvided && !s.lockWindowBounds && !singleProvided && !splitProvided) {
            const bool nowSingle = isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode);
            if (wasSingle != nowSingle) {
                s.windowWidthDip = effectiveWidthDipForMode(
                    s.showPreviewPane, s.minimalMode, s.singlePaneWidthDip, s.splitPaneWidthDip);
            }
        }
        if (tryReadIntParam("windowHeightDip", parsedInt)) {
            s.windowHeightDip = std::clamp(parsedInt, MIN_WINDOW_HEIGHT_DIP, 1600);
            placementChanged = true;
        }

        const bool hasFixedMonParam =
            params.contains("fixedMonitorDevice") && params["fixedMonitorDevice"].is_string();
        bool fixedCoordEdited = false;
        if (params.contains("hasFixedAnchor") && params["hasFixedAnchor"].is_boolean()) {
            s.hasFixedAnchor = params["hasFixedAnchor"].get<bool>();
            placementChanged = true;
        }
        if (tryReadIntParam("fixedX", parsedInt)) {
            s.fixedX = parsedInt;
            s.hasFixedAnchor = true;
            fixedCoordEdited = true;
            placementChanged = true;
        }
        if (tryReadIntParam("fixedY", parsedInt)) {
            s.fixedY = parsedInt;
            s.hasFixedAnchor = true;
            fixedCoordEdited = true;
            placementChanged = true;
        }
        if (hasFixedMonParam) {
            s.fixedMonitorDevice = params["fixedMonitorDevice"].get<std::string>();
            placementChanged = true;
        } else if (fixedCoordEdited) {
            s.fixedMonitorDevice.clear();
        }
        return placementChanged;
    }

    struct BoundsChangedOutcome {
        bool settingsChanged = false;
        bool lastAnchorUpdated = false;
        bool sizeUpdated = false;
    };

    /// 窗口边界变更正交持久化策略 (#453 + #518/#521 + #553 策略 1)：
    /// - remember_last: 更新独立记忆锚点 last*（绝不触碰 fixed*），且仅在 !lockWindowBounds 时更新宽高 DIP；
    /// - fixed / follow_mouse / center: 日常手动拖拽移动与缩放仅在当前可见会话内临时生效，
    ///   严禁自动回写覆写设置页预设的 windowWidthDip / windowHeightDip / singlePaneWidthDip / splitPaneWidthDip 或 fixed* 锚点；
    ///   下次隐藏重开严格恢复按设置页设定的弹出宽高显示（fixed 模式下仅通过显式 captureCurrentBoundsAsFixed 更新）。
    static inline BoundsChangedOutcome applyBoundsChangedToSettings(
        tools3000::clipboard::ClipboardSettings& s,
        int left,
        int top,
        int dipW,
        int dipH,
        bool hasMonitorAnchorInfo,
        double relX,
        double relY,
        const std::string& monitorDevice) {
        BoundsChangedOutcome out{};
        const std::string mode =
            tools3000::clipboard::ClipboardManager::normalizeWindowPositionMode(s.windowPositionMode);
        if (mode != "remember_last") {
            return out;
        }
        const bool isSingle = isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode);
        const int curModeW = isSingle ? s.singlePaneWidthDip : s.splitPaneWidthDip;
        const bool sizeChanged = shouldPersistInteractiveResize(mode, s.lockWindowBounds) &&
            (s.windowWidthDip != dipW || curModeW != dipW || s.windowHeightDip != dipH);

        if (!hasMonitorAnchorInfo) {
            if (sizeChanged) {
                persistModeWidthDip(s, dipW);
                s.windowHeightDip = dipH;
                out.settingsChanged = true;
                out.sizeUpdated = true;
            }
            return out;
        }
        const double clampedRelX = std::clamp(relX, 0.0, 1.0);
        const double clampedRelY = std::clamp(relY, 0.0, 1.0);
        const bool anchorChanged =
            !s.hasLastAnchor || s.lastX != left || s.lastY != top || s.lastMonitorDevice != monitorDevice;
        if (sizeChanged) {
            persistModeWidthDip(s, dipW);
            s.windowHeightDip = dipH;
            out.sizeUpdated = true;
        }
        if (anchorChanged) {
            s.hasLastAnchor = true;
            s.lastX = left;
            s.lastY = top;
            s.lastRelX = clampedRelX;
            s.lastRelY = clampedRelY;
            s.lastMonitorDevice = monitorDevice;
            out.lastAnchorUpdated = true;
        }
        out.settingsChanged = out.sizeUpdated || out.lastAnchorUpdated;
        return out;
    }

    /// 零分配快速提取查询快照 JSON 中的无符号整数字段（用于首屏快路径判断是否需阶段 2 全量补齐）
    static inline uint64_t extractJsonUnsignedFieldFast(
        const std::string& raw,
        std::string_view keyPattern) noexcept {
        const size_t pos = raw.find(keyPattern);
        if (pos == std::string::npos) return 0;
        size_t i = pos + keyPattern.size();
        while (i < raw.size() && (raw[i] == ' ' || raw[i] == '\t')) ++i;
        uint64_t val = 0;
        bool any = false;
        while (i < raw.size() && raw[i] >= '0' && raw[i] <= '9') {
            any = true;
            val = val * 10u + static_cast<uint64_t>(raw[i] - '0');
            ++i;
        }
        return any ? val : 0;
    }

    /// 零反序列化快速扫描快照 JSON 中的去重来源应用进程名列表（用于后台按需增量补齐图标）
    static inline std::vector<std::string> extractUniqueSourceAppsFast(const std::string& raw) {
        std::vector<std::string> apps;
        constexpr std::string_view needle = "\"sourceApp\":\"";
        std::unordered_set<std::string> seen;
        size_t pos = 0;
        while ((pos = raw.find(needle, pos)) != std::string::npos) {
            pos += needle.size();
            const size_t end = raw.find('"', pos);
            if (end == std::string::npos) break;
            if (end > pos) {
                std::string app = raw.substr(pos, end - pos);
                if (seen.insert(app).second) {
                    apps.push_back(std::move(app));
                }
            }
            pos = end + 1;
        }
        return apps;
    }

    /// 无焦点保护态低级键盘钩子导航指令解析结果
    struct OverlayNavCommand {
        const char* navKey = nullptr;
        int digit = 0;
        bool needInteractiveFocus = false;
        bool suppressAltMenu = false;

        constexpr bool valid() const noexcept { return navKey != nullptr; }
    };

    /// 纯策略解析无焦点悬浮态按键路由指令（含方向键/翻页/回车粘贴/Ctrl+F/Ctrl+P/Alt+1..9 及未钉住快捷操作）
    static constexpr OverlayNavCommand resolveOverlayNavCommand(
        DWORD vk,
        bool ctrl,
        bool alt,
        bool shift,
        bool win,
        bool pinned) noexcept {
        if (win) return {};
        if (!ctrl && !alt && !shift && vk == VK_ESCAPE) return {"Escape", 0, false, false};
        if (!ctrl && !alt && (vk == VK_UP || vk == VK_DOWN)) {
            return {vk == VK_UP ? "ArrowUp" : "ArrowDown", 0, false, false};
        }
        if (!ctrl && !alt && !shift && (vk == VK_PRIOR || vk == VK_NEXT)) {
            return {vk == VK_PRIOR ? "PageUp" : "PageDown", 0, false, false};
        }
        if (!ctrl && !alt && vk == VK_RETURN) return {"Enter", 0, false, false};
        if (!ctrl && !alt && !shift && vk == VK_F2) return {"EditNote", 0, true, false};
        if (ctrl && !alt && !shift && vk == 'F') return {"FocusSearch", 0, true, false};
        if (ctrl && !alt && !shift && vk == 'P') return {"TogglePin", 0, false, false};
        if (alt && !ctrl && !shift && (vk == VK_UP || vk == VK_DOWN || vk == VK_HOME)) {
            const char* navKey = (vk == VK_UP) ? "PinMoveUp"
                : ((vk == VK_DOWN) ? "PinMoveDown" : "PinMoveTop");
            return {navKey, 0, false, true};
        }
        if (alt && !ctrl && ((vk >= '1' && vk <= '9') || (vk >= VK_NUMPAD1 && vk <= VK_NUMPAD9))) {
            const int d = (vk >= '1' && vk <= '9')
                ? static_cast<int>(vk - '0')
                : static_cast<int>(vk - VK_NUMPAD0);
            return {"AltDigit", d, false, true};
        }
        if (!pinned && !ctrl && !alt && !shift && vk == VK_HOME) return {"Home", 0, false, false};
        if (!pinned && !ctrl && !alt && !shift && vk == VK_END) return {"End", 0, false, false};
        if (!pinned && !ctrl && !alt && !shift && vk == VK_DELETE) return {"Delete", 0, false, false};
        if (!pinned && ctrl && !alt && !shift && vk == 'A') return {"SelectAll", 0, false, false};
        return {};
    }

    /// 无焦点键盘钩子门闩状态迁移指令 (#560)
    enum class OverlayKeyboardNavArmTransition : int8_t {
        Keep = 0,
        Arm = 1,
        Disarm = -1,
    };

    /// 判定虚拟键是否属于纯修饰键或键盘锁定键（按下时绝不触发外部打字礼貌退让，避免破坏 Shift+Enter / Alt+1..9 / Ctrl+F）
    static constexpr bool isPureModifierOrLockKey(DWORD vk) noexcept {
        switch (vk) {
            case VK_SHIFT:
            case VK_LSHIFT:
            case VK_RSHIFT:
            case VK_CONTROL:
            case VK_LCONTROL:
            case VK_RCONTROL:
            case VK_MENU:
            case VK_LMENU:
            case VK_RMENU:
            case VK_LWIN:
            case VK_RWIN:
            case VK_CAPITAL:
            case VK_NUMLOCK:
            case VK_SCROLL:
                return true;
            default:
                return false;
        }
    }

    /// 判定未命中剪贴板导航指令的按键是否属于外部窗口正常文本/编辑输入键 (#560)：
    /// - 携带 Ctrl / Alt / Win 修饰键时返回 false（保护不关窗连续粘贴时的合成 Ctrl+V 及全局快捷键）；
    /// - 纯修饰键与锁定键返回 false（避免按下 Shift/Ctrl/Alt 前缀时提前退让）；
    /// - 普通字母、数字、小键盘数字/运算符、空格、退格、Tab、左右方向键、Insert/Delete/Home/End、
    ///   OEM 标点及 IME/Unicode 输入键返回 true（允许带 Shift 输入大写或符号），立即礼貌退让把后续 Enter/↑/↓/Esc 归还外部窗口。
    static constexpr bool shouldDisarmOverlayKeyboardNavOnKeyDown(
        DWORD vk,
        bool ctrl,
        bool alt,
        bool win) noexcept {
        if (ctrl || alt || win || isPureModifierOrLockKey(vk)) {
            return false;
        }
        if ((vk >= 'A' && vk <= 'Z') || (vk >= '0' && vk <= '9')) {
            return true;
        }
        if (vk >= VK_NUMPAD0 && vk <= VK_DIVIDE) {
            return true;
        }
        if ((vk >= VK_OEM_1 && vk <= VK_OEM_3) ||
            (vk >= VK_OEM_4 && vk <= VK_OEM_8) ||
            vk == VK_OEM_102) {
            return true;
        }
        switch (vk) {
            case VK_SPACE:
            case VK_BACK:
            case VK_TAB:
            case VK_LEFT:
            case VK_RIGHT:
            case VK_INSERT:
            case VK_DELETE:
            case VK_HOME:
            case VK_END:
            case VK_PROCESSKEY:
            case VK_PACKET:
                return true;
            default:
                return false;
        }
    }

    /// 判定鼠标按下事件对无焦点键盘导航门闩的武装/退让迁移 (#560)：
    /// - 面板不可见、非鼠标按下、或处于原生拖放/拖移缩放期间：保持原态 (Keep)；
    /// - 鼠标按在面板矩形内部：立即重新武装 (Arm)；
    /// - 鼠标按在面板矩形外部：立即礼貌退让 (Disarm)，绝不干扰失焦隐藏策略。
    static constexpr OverlayKeyboardNavArmTransition resolveOverlayKeyboardNavTransitionOnMouseDown(
        bool visible,
        bool isMouseButtonDown,
        bool pointInsideWindow,
        bool inNativeDrag,
        bool inSizeMove) noexcept {
        if (!visible || !isMouseButtonDown || inNativeDrag || inSizeMove) {
            return OverlayKeyboardNavArmTransition::Keep;
        }
        return pointInsideWindow
            ? OverlayKeyboardNavArmTransition::Arm
            : OverlayKeyboardNavArmTransition::Disarm;
    }

    /// 判定前台窗口切换 (EVENT_SYSTEM_FOREGROUND) 是否应让无焦点键盘导航门闩礼貌退让 (#560)：
    /// 仅当切换到非本面板的有效外部窗口、且与呼出前记录的原目标窗口不同（用户主动切去另一应用）时退让；
    /// 切回同一原目标窗口（如不关窗粘贴归焦）不误退让。
    static constexpr bool shouldDisarmOverlayKeyboardNavOnForegroundChange(
        HWND newValidExternalRoot,
        HWND previousForegroundRoot) noexcept {
        return newValidExternalRoot != nullptr && newValidExternalRoot != previousForegroundRoot;
    }

    /// 判定 Slint 面板发回的 UI 动作是否属于用户主动面板交互，应重新武装键盘导航门闩 (#560)：
    /// 严格排除后台被动刷新/同步动作（如 clipboard:updated 伴随的 setActivePreviewTarget / getItem / query / windowDeactivated），
    /// 杜绝外部窗口 Ctrl+C 刷新列表时偷偷重新武装截胡后续 Enter。
    static inline bool shouldRearmOverlayKeyboardNavOnUiAction(std::string_view action) noexcept {
        return action == "requestFocus" ||
               action == "pasteItem" ||
               action == "pasteItemsBatch" ||
               action == "togglePin" ||
               action == "movePinnedItem" ||
               action == "reorderPinnedItem" ||
               action == "deleteItem" ||
               action == "deleteItems" ||
               action == "clearHistory" ||
               action == "updateHidePinned" ||
               action == "setListDensity" ||
               action == "resolveDensityScopeHint" ||
               action == "setShowPreviewPane" ||
               action == "setMinimalMode" ||
               action == "setWindowPinned" ||
               action == "toggleMaximize" ||
               action == "toggleFixedPlacement" ||
               action == "splitRatioChanged" ||
               action == "createGroup" ||
               action == "renameGroup" ||
               action == "deleteGroup" ||
               action == "setItemsGroup" ||
               action == "pinItem" ||
               action == "pinImage" ||
               action == "setItemNote" ||
               action == "updateItemText" ||
               action == "copyRawText" ||
               action == "queryTrash" ||
               action == "exitTrashMode" ||
               action == "restoreTrashItems" ||
               action == "restoreAllTrash" ||
               action == "purgeTrashItems" ||
               action == "emptyTrash" ||
               action == "queueToggleRecord" ||
               action == "queueEnqueueIds" ||
               action == "queueEnqueueSplitLines" ||
               action == "queueStepBack" ||
               action == "queueSkipNext" ||
               action == "queueJumpTo" ||
               action == "queueRemoveItem" ||
               action == "queueMoveItem" ||
               action == "queueSetLoopMode" ||
               action == "queueClear";
    }

    struct OverlayNavKeyDownDecision {
        bool consume = false;
        bool nextArmed = false;
        OverlayNavCommand command{};
    };

    /// 无焦点态 WM_KEYDOWN / WM_SYSKEYDOWN 键盘钩子路由与礼貌退让门闩单一事实源裁决 (#560)
    static constexpr OverlayNavKeyDownDecision evaluateOverlayNavKeyDown(
        DWORD vk,
        bool ctrl,
        bool alt,
        bool shift,
        bool win,
        bool pinned,
        bool undoToastActive,
        bool armed) noexcept {
        if (!armed) {
            return OverlayNavKeyDownDecision{false, false, {}};
        }
        OverlayNavCommand cmd = resolveOverlayNavCommand(vk, ctrl, alt, shift, win, pinned);
        if (!cmd.valid() && undoToastActive && ctrl && !alt && !shift && !win && vk == 'Z') {
            cmd = {"UndoTrash", 0, false, false};
        }
        if (cmd.valid()) {
            return OverlayNavKeyDownDecision{true, true, cmd};
        }
        const bool disarm = shouldDisarmOverlayKeyboardNavOnKeyDown(vk, ctrl, alt, win);
        return OverlayNavKeyDownDecision{false, !disarm, {}};
    }

    /// 成对清理已消费导航键的 KEYUP（即使期间门闩已退让，仍必须消费对应抬起事件杜绝卡键，#560）
    static inline bool consumeTrackedOverlayNavKeyUp(
        DWORD vk,
        std::unordered_set<DWORD>& consumedNavVks) {
        return consumedNavVks.erase(vk) > 0;
    }

    /// 从动作 JSON 对象中安全提取 uint64 ID 列表（供宿主动作路由共用）
    static inline std::vector<uint64_t> extractJsonUint64Array(
        const nlohmann::json& msg,
        const char* key) {
        std::vector<uint64_t> ids;
        if (msg.contains(key) && msg[key].is_array()) {
            for (const auto& v : msg[key]) {
                if (v.is_number_unsigned() || v.is_number_integer()) {
                    ids.push_back(v.get<uint64_t>());
                }
            }
        }
        return ids;
    }

    /// 从自定义语言包 UI JSON 提取剪贴板作用域词条覆盖（支持扁平键 "clipboard.xxx" 与嵌套对象）
    static inline nlohmann::json extractClipboardCustomLanguageOverrides(const std::string& uiJson) {
        nlohmann::json customOverrides = nlohmann::json::object();
        if (uiJson.empty()) return customOverrides;
        try {
            const auto parsed = nlohmann::json::parse(uiJson);
            if (!parsed.is_object()) return customOverrides;
            for (auto it = parsed.begin(); it != parsed.end(); ++it) {
                if (it.key().rfind("clipboard.", 0) == 0 && it.value().is_string()) {
                    customOverrides[it.key().substr(10)] = it.value().get<std::string>();
                }
            }
            if (parsed.contains("clipboard") && parsed["clipboard"].is_object()) {
                for (auto it = parsed["clipboard"].begin(); it != parsed["clipboard"].end(); ++it) {
                    if (it.value().is_string()) {
                        customOverrides[it.key()] = it.value().get<std::string>();
                    }
                }
            }
        } catch (...) {
        }
        return customOverrides;
    }
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_CLIPBOARDPOPUPPOLICY_H
