#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// GestureInputPolicy — 手势触发键与取消条件的纯判定
//
// 这些规则必须能在没有钩子、没有窗口的情况下单独验证：一旦写进 MouseHook /
// GestureEngine 的回调里，再测就要装全局钩子。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_GESTUREINPUTPOLICY_H
#define TOOLS3000_GESTURE_GESTUREINPUTPOLICY_H

#include <windows.h>
#include "gesture/MouseHook.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <string_view>
#include <string>

#ifndef WS_EX_NOREDIRECTIONBITMAP
#define WS_EX_NOREDIRECTIONBITMAP 0x00200000L
#endif

namespace tools3000::gesture {

// 轨迹位图独立回收。空闲设备可复用 3/5/9 分钟，避免每隔几十秒重新加载驱动。
// 无法监听内存压力时退回通用浮层预算，收到低内存信号时在空闲点立即释放。
inline constexpr uint32_t gestureDeviceIdleBudgetMs(
    uint32_t overlayBudgetMs, bool monitoring, bool lowMemory) noexcept {
    if (lowMemory) return 0;
    return monitoring ? 12u * overlayBudgetMs : overlayBudgetMs;
}

/// 左键手势触发合法性校验：仅当对应边缘确实开启了滑动/左键手势或全局显式开启左键时才允许拦截
inline bool isLeftButtonGestureAllowed(ScreenEdgeZone activeEdge, uint8_t modifiers, uint32_t triggerMask) noexcept {
    (void)modifiers;
    if (activeEdge == ScreenEdgeZone::Left) {
        return (triggerMask & (GestureTriggerMask::EdgeLeftSlide | GestureTriggerMask::Left)) != 0;
    }
    if (activeEdge == ScreenEdgeZone::Right) {
        return (triggerMask & (GestureTriggerMask::EdgeRightSlide | GestureTriggerMask::Left)) != 0;
    }
    if (activeEdge == ScreenEdgeZone::Bottom) {
        return (triggerMask & (GestureTriggerMask::EdgeBottomSlide | GestureTriggerMask::Left)) != 0;
    }
    if (activeEdge == ScreenEdgeZone::Top) {
        return (triggerMask & (GestureTriggerMask::EdgeTopSlide | GestureTriggerMask::EdgeTopLeft | GestureTriggerMask::Left)) != 0;
    }
    return (triggerMask & GestureTriggerMask::Left) != 0;
}

/// 生成符合规范的完整手势编码: [EdgePrefix+][ModPrefix+][TriggerPrefix+]bareCode
inline std::string formatFullGestureCode(ScreenEdgeZone edge, uint8_t modifiers,
                                         MouseEventType triggerDown,
                                         std::string_view bareCode) {
    std::string code;
    code.reserve(32);
    if (edge == ScreenEdgeZone::Top)         code += "TopEdge+";
    else if (edge == ScreenEdgeZone::Bottom) code += "BottomEdge+";
    else if (edge == ScreenEdgeZone::Left)   code += "LeftEdge+";
    else if (edge == ScreenEdgeZone::Right)  code += "RightEdge+";

    if (modifiers & MOUSE_MOD_CTRL)  code += "Ctrl+";
    if (modifiers & MOUSE_MOD_ALT)   code += "Alt+";
    if (modifiers & MOUSE_MOD_SHIFT) code += "Shift+";

    if (triggerDown == MouseEventType::MiddleDown)      code += "Middle+";
    else if (triggerDown == MouseEventType::X1Down)    code += "X1+";
    else if (triggerDown == MouseEventType::X2Down)    code += "X2+";
    else if (triggerDown == MouseEventType::LeftDown)  code += "Left+";

    code.append(bareCode.data(), bareCode.size());
    return code;
}

/// 纯策略判定：带前缀的手势编码未精确命中时，是否允许回退匹配无前缀的右键裸编码。
/// 现代多触发键体系下（右键与中键/侧键/左键/修饰键/边缘独立并存），严禁跨键串台回退；
/// 仅在旧版单键替代模式（显式禁用右键且顶层主触发键设为 MiddleOnly/X1Only/X2Only）时，
/// 才允许对应唯一主按键（无边缘、无键盘修饰键）消费裸编码。
inline constexpr bool allowsBareRightCodeFallback(
    std::string_view requiredPrefix,
    TriggerMode configuredTriggerMode,
    bool rightTriggerEnabled) noexcept {
    if (requiredPrefix.empty() || rightTriggerEnabled) {
        return false;
    }
    if (configuredTriggerMode == TriggerMode::MiddleOnly) {
        return requiredPrefix == "Middle+";
    }
    if (configuredTriggerMode == TriggerMode::X1Only) {
        return requiredPrefix == "X1+";
    }
    if (configuredTriggerMode == TriggerMode::X2Only) {
        return requiredPrefix == "X2+";
    }
    return false;
}

/// 判定是否为鼠标滚轮滚动事件
inline bool isWheelEvent(MouseEventType type) noexcept {
    return type == MouseEventType::WheelUp || type == MouseEventType::WheelDown;
}

/// 获取滚轮事件对应的裸手势编码 ("WheelUp" / "WheelDown")
inline const char* wheelBareCode(MouseEventType type) noexcept {
    if (type == MouseEventType::WheelUp) return "WheelUp";
    if (type == MouseEventType::WheelDown) return "WheelDown";
    return "";
}

/// 判定手势触发键抬起时是否应当抑制右键上下文菜单（滚轮手势已执行或识别到有效划动手势）
inline bool shouldSuppressContextMenuOnRelease(bool wheelExecuted, bool strokeExecuted) noexcept {
    return wheelExecuted || strokeExecuted;
}

/// 判定物理虚拟按键码是否对应当前的触发事件类型。
/// 注意：在低级鼠标钩子 WH_MOUSE_LL 拦截按下后，Windows 内核不会更新全局按键状态数组 gafAsyncKeyState，
/// 严禁在手势 Move / 看门狗热路径中使用 GetAsyncKeyState 检测触发键物理状态！
inline int physicalVkForTriggerDown(MouseEventType downEvent) noexcept {
    switch (downEvent) {
        case MouseEventType::RightDown:  return VK_RBUTTON;
        case MouseEventType::MiddleDown: return VK_MBUTTON;
        case MouseEventType::X1Down:     return VK_XBUTTON1;
        case MouseEventType::X2Down:     return VK_XBUTTON2;
        case MouseEventType::LeftDown:   return VK_LBUTTON;
        default:                         return 0;
    }
}

/// 判定虚拟桌面切换手势是否处于防抖/节流冷却期中 (默认最小间隔 120ms)
inline bool isDesktopSwitchThrottled(int64_t elapsedMs, int64_t minIntervalMs = 120) noexcept {
    return elapsedMs >= 0 && elapsedMs < minIntervalMs;
}

/// 将屏幕边缘枚举映射为对应的边缘中键单击触发位掩码
inline constexpr uint32_t edgeMiddleClickMaskForZone(ScreenEdgeZone edgeZone) noexcept {
    switch (edgeZone) {
        case ScreenEdgeZone::Top:    return GestureTriggerMask::EdgeTopMiddleClick;
        case ScreenEdgeZone::Bottom: return GestureTriggerMask::EdgeBottomMiddleClick;
        case ScreenEdgeZone::Left:   return GestureTriggerMask::EdgeLeftMiddleClick;
        case ScreenEdgeZone::Right:  return GestureTriggerMask::EdgeRightMiddleClick;
        default:                     return GestureTriggerMask::None;
    }
}

/// 将屏幕边缘枚举映射为对应的边缘滑动触发位掩码
inline constexpr uint32_t edgeSlideMaskForZone(ScreenEdgeZone edgeZone) noexcept {
    switch (edgeZone) {
        case ScreenEdgeZone::Top:    return GestureTriggerMask::EdgeTopSlide;
        case ScreenEdgeZone::Bottom: return GestureTriggerMask::EdgeBottomSlide;
        case ScreenEdgeZone::Left:   return GestureTriggerMask::EdgeLeftSlide;
        case ScreenEdgeZone::Right:  return GestureTriggerMask::EdgeRightSlide;
        default:                     return GestureTriggerMask::None;
    }
}

/// 将屏幕边缘枚举映射为 Profile triggerStates 中对应的边缘中键单击键名
inline constexpr const char* edgeMiddleClickTriggerKeyForZone(ScreenEdgeZone edgeZone) noexcept {
    switch (edgeZone) {
        case ScreenEdgeZone::Top:    return "edge_top_middle_click";
        case ScreenEdgeZone::Bottom: return "edge_bottom_middle_click";
        case ScreenEdgeZone::Left:   return "edge_left_middle_click";
        case ScreenEdgeZone::Right:  return "edge_right_middle_click";
        default:                     return "";
    }
}

/// 将屏幕边缘枚举映射为 Profile triggerStates 中对应的边缘滑动键名
inline constexpr const char* edgeSlideTriggerKeyForZone(ScreenEdgeZone edgeZone) noexcept {
    switch (edgeZone) {
        case ScreenEdgeZone::Top:    return "edge_top_slide";
        case ScreenEdgeZone::Bottom: return "edge_bottom_slide";
        case ScreenEdgeZone::Left:   return "edge_left_slide";
        case ScreenEdgeZone::Right:  return "edge_right_slide";
        default:                     return "";
    }
}

/// 从已大写化的手势编码推导其所需的屏幕边缘触发器键名（非边缘手势返回空串）。
/// 与前端 gesture_required_trigger_key 保持 100% 单一事实源同构，保障边缘预置与触发掩码开箱自动联动。
inline constexpr std::string_view requiredEdgeTriggerKeyForUpperCode(std::string_view upper) noexcept {
    enum class EdgeId { None, Top, Bottom, Left, Right };
    EdgeId edge = EdgeId::None;
    std::string_view rest;
    if (upper.starts_with("TOPEDGE+")) { edge = EdgeId::Top; rest = upper.substr(8); }
    else if (upper.starts_with("BOTTOMEDGE+")) { edge = EdgeId::Bottom; rest = upper.substr(11); }
    else if (upper.starts_with("LEFTEDGE+")) { edge = EdgeId::Left; rest = upper.substr(9); }
    else if (upper.starts_with("RIGHTEDGE+")) { edge = EdgeId::Right; rest = upper.substr(10); }
    else { return {}; }

    bool isMiddleBtn = false;
    while (true) {
        if (rest.starts_with("CTRL+")) { rest.remove_prefix(5); continue; }
        if (rest.starts_with("ALT+")) { rest.remove_prefix(4); continue; }
        if (rest.starts_with("SHIFT+")) { rest.remove_prefix(6); continue; }
        if (rest.starts_with("MIDDLE+")) { isMiddleBtn = true; rest.remove_prefix(7); continue; }
        if (rest.starts_with("LEFT+")) { rest.remove_prefix(5); continue; }
        if (rest.starts_with("RIGHT+")) { rest.remove_prefix(6); continue; }
        if (rest.starts_with("X1+")) { rest.remove_prefix(3); continue; }
        if (rest.starts_with("X2+")) { rest.remove_prefix(3); continue; }
        break;
    }
    const bool isWheel = (rest == "WHEELUP" || rest == "WHEELDOWN");
    const bool isMClick = isMiddleBtn && (rest == "CLICK");
    switch (edge) {
        case EdgeId::Top:
            return isWheel ? "edge_top_wheel" : (isMClick ? "edge_top_middle_click" : "edge_top_slide");
        case EdgeId::Bottom:
            return isWheel ? "edge_bottom_wheel" : (isMClick ? "edge_bottom_middle_click" : "edge_bottom_slide");
        case EdgeId::Left:
            return isWheel ? "edge_left_wheel" : (isMClick ? "edge_left_middle_click" : "edge_left_slide");
        case EdgeId::Right:
            return isWheel ? "edge_right_wheel" : (isMClick ? "edge_right_middle_click" : "edge_right_slide");
        default:
            return {};
    }
}

/// 判定指定屏幕边缘区域是否启用了独立中键单击触发位
inline constexpr bool isEdgeMiddleClickAllowed(uint32_t triggerMask, ScreenEdgeZone edgeZone) noexcept {
    const uint32_t bit = edgeMiddleClickMaskForZone(edgeZone);
    return bit != GestureTriggerMask::None && (triggerMask & bit) != 0;
}

/// 判定指定屏幕边缘区域是否启用了中键滑动手势（区别于仅开启边缘中键单击）
inline constexpr bool isEdgeMiddleSlideAllowed(uint32_t triggerMask, ScreenEdgeZone edgeZone) noexcept {
    if (edgeZone == ScreenEdgeZone::None) return false;
    if (edgeZone == ScreenEdgeZone::Top) {
        return (triggerMask & (GestureTriggerMask::EdgeTopSlide | GestureTriggerMask::EdgeTopMiddle)) != 0;
    }
    return (triggerMask & edgeSlideMaskForZone(edgeZone)) != 0;
}

/// 判定指定屏幕边缘区域是否启用了对应的按键滑动或边缘中键单击触发位
inline bool isEdgeTriggerAllowedForButton(MouseEventType type, uint32_t triggerMask,
                                          ScreenEdgeZone edgeZone) noexcept {
    if (edgeZone == ScreenEdgeZone::None) return false;
    switch (edgeZone) {
        case ScreenEdgeZone::Top:
            if (type == MouseEventType::RightDown) {
                return (triggerMask & (GestureTriggerMask::EdgeTopSlide | GestureTriggerMask::EdgeTopRight)) != 0;
            }
            if (type == MouseEventType::MiddleDown) {
                return (triggerMask & (GestureTriggerMask::EdgeTopSlide | GestureTriggerMask::EdgeTopMiddle |
                                       GestureTriggerMask::EdgeTopMiddleClick)) != 0;
            }
            return (triggerMask & GestureTriggerMask::EdgeTopSlide) != 0;
        case ScreenEdgeZone::Bottom:
            if (type == MouseEventType::MiddleDown) {
                return (triggerMask & (GestureTriggerMask::EdgeBottomSlide |
                                       GestureTriggerMask::EdgeBottomMiddleClick)) != 0;
            }
            return (triggerMask & GestureTriggerMask::EdgeBottomSlide) != 0;
        case ScreenEdgeZone::Left:
            if (type == MouseEventType::MiddleDown) {
                return (triggerMask & (GestureTriggerMask::EdgeLeftSlide |
                                       GestureTriggerMask::EdgeLeftMiddleClick)) != 0;
            }
            return (triggerMask & GestureTriggerMask::EdgeLeftSlide) != 0;
        case ScreenEdgeZone::Right:
            if (type == MouseEventType::MiddleDown) {
                return (triggerMask & (GestureTriggerMask::EdgeRightSlide |
                                       GestureTriggerMask::EdgeRightMiddleClick)) != 0;
            }
            return (triggerMask & GestureTriggerMask::EdgeRightSlide) != 0;
        default:
            return false;
    }
}

/// 当前触发模式与触发掩码下，这个按下事件是否应当开始一笔手势。
inline bool isGestureTriggerDown(MouseEventType type, TriggerMode mode,
                                 uint32_t triggerMask = GestureTriggerMask::AllTriggers,
                                 ScreenEdgeZone edgeZone = ScreenEdgeZone::None) noexcept {
    if (type == MouseEventType::RightDown) {
        if (triggerMask != GestureTriggerMask::AllTriggers &&
            (triggerMask & GestureTriggerMask::Right) == 0 &&
            !isEdgeTriggerAllowedForButton(type, triggerMask, edgeZone)) {
            return false;
        }
        return mode == TriggerMode::RightOnly || mode == TriggerMode::Both || mode == TriggerMode::All;
    }
    if (type == MouseEventType::MiddleDown) {
        // 屏幕边缘中键单击独立于全局 TriggerMode（即便处于 RightOnly 且关闭全局中键手势也可生效）
        if (isEdgeMiddleClickAllowed(triggerMask, edgeZone)) {
            return true;
        }
        if (triggerMask != GestureTriggerMask::AllTriggers &&
            (triggerMask & GestureTriggerMask::Middle) == 0 &&
            !isEdgeTriggerAllowedForButton(type, triggerMask, edgeZone)) {
            return false;
        }
        return mode == TriggerMode::MiddleOnly || mode == TriggerMode::Both || mode == TriggerMode::All;
    }
    if (type == MouseEventType::X1Down) {
        if (triggerMask != GestureTriggerMask::AllTriggers &&
            (triggerMask & GestureTriggerMask::X1) == 0 &&
            !isEdgeTriggerAllowedForButton(type, triggerMask, edgeZone)) {
            return false;
        }
        return mode == TriggerMode::Both || mode == TriggerMode::All || mode == TriggerMode::X1Only;
    }
    if (type == MouseEventType::X2Down) {
        if (triggerMask != GestureTriggerMask::AllTriggers &&
            (triggerMask & GestureTriggerMask::X2) == 0 &&
            !isEdgeTriggerAllowedForButton(type, triggerMask, edgeZone)) {
            return false;
        }
        return mode == TriggerMode::Both || mode == TriggerMode::All || mode == TriggerMode::X2Only;
    }
    if (type == MouseEventType::LeftDown) {
        if (triggerMask == GestureTriggerMask::AllTriggers && edgeZone == ScreenEdgeZone::None) {
            return true; // 兼容旧单测无掩码传参
        }
        return isLeftButtonGestureAllowed(edgeZone, 0, triggerMask);
    }
    return false;
}

/// 与按下配对的抬起事件。必须按实际按下的键配对，不能用配置项里的默认右键。
inline MouseEventType triggerUpFor(MouseEventType downEvent) noexcept {
    switch (downEvent) {
        case MouseEventType::MiddleDown: return MouseEventType::MiddleUp;
        case MouseEventType::X1Down:     return MouseEventType::X1Up;
        case MouseEventType::X2Down:     return MouseEventType::X2Up;
        case MouseEventType::LeftDown:   return MouseEventType::LeftUp;
        default:                         return MouseEventType::RightUp;
    }
}

/// 追踪过程中这些事件应立刻取消手势并放行（非当前触发键的其他鼠标键按下）。
/// 与当前触发键相同的再次按下不取消：那是状态机失步时的噪声，由钩子侧闩锁处理。
inline bool cancelsGestureTracking(MouseEventType type, MouseEventType activeTriggerDown) noexcept {
    if (type == MouseEventType::LeftDown || type == MouseEventType::LeftUp) {
        return activeTriggerDown != MouseEventType::LeftDown;
    }
    if (type == MouseEventType::RightDown && activeTriggerDown != MouseEventType::RightDown) {
        return true;
    }
    if (type == MouseEventType::MiddleDown && activeTriggerDown != MouseEventType::MiddleDown) {
        return true;
    }
    if (type == MouseEventType::X1Down && activeTriggerDown != MouseEventType::X1Down) {
        return true;
    }
    if (type == MouseEventType::X2Down && activeTriggerDown != MouseEventType::X2Down) {
        return true;
    }
    return false;
}

inline bool shouldShowGestureResultToast(bool recognized, bool hasResultText,
                                         bool excessive) noexcept {
    return excessive || (recognized && hasResultText);
}

/// 绘制过程中覆盖层只扩大、不收缩、不挪原点；否则卡片一闪窗口就搬一次，轨迹会抽搐。
inline void growOverlayRect(int& left, int& top, int& right, int& bottom,
                            int originX, int originY, int width, int height) noexcept {
    if (width <= 0 || height <= 0) return;
    left = (std::min)(left, originX);
    top = (std::min)(top, originY);
    right = (std::max)(right, originX + width);
    bottom = (std::max)(bottom, originY + height);
}

inline int snapDown(int value, int grid) noexcept {
    if (grid <= 0) return value;
    if (value >= 0) return (value / grid) * grid;
    return -(((-value + grid - 1) / grid) * grid);
}

inline int snapUp(int value, int grid) noexcept {
    if (grid <= 0) return value;
    if (value >= 0) return ((value + grid - 1) / grid) * grid;
    return -((-value / grid) * grid);
}

/// 阶梯扩容与包围盒步进计算 (1024px 充裕步进，128px 防抖回差，锁定空间原点防抽搐)
inline void computeOverlaySurfaceBounds(
    int left, int top, int right, int bottom,
    int originX, int originY, int currentW, int currentH,
    bool isLive,
    int virtualX, int virtualY, int virtualW, int virtualH,
    int& outLeft, int& outTop, int& outRight, int& outBottom) noexcept {
    constexpr int kPad = 128;
    constexpr int kMin = 1024;
    constexpr int kScreenMargin = 64;

    const int boundLeft = virtualX - kScreenMargin;
    const int boundTop = virtualY - kScreenMargin;
    const int boundRight = virtualX + virtualW + kScreenMargin;
    const int boundBottom = virtualY + virtualH + kScreenMargin;

    if (!isLive || currentW <= 0 || currentH <= 0) {
        // 初始手势帧：以起始点为中心预分配 1024x1024 充裕包围盒，向各方向提供 >= 500px 缓冲空间
        const int centerX = (left + right) / 2;
        const int centerY = (top + bottom) / 2;
        int expLeft = centerX - kMin / 2;
        int expTop = centerY - kMin / 2;
        int expRight = expLeft + kMin;
        int expBottom = expTop + kMin;

        // 若起点靠近虚拟屏边缘，平滑平移以完整容纳 1024x1024 视口
        if (expLeft < boundLeft) {
            expRight = (std::min)(boundRight, expRight + (boundLeft - expLeft));
            expLeft = boundLeft;
        }
        if (expRight > boundRight) {
            expLeft = (std::max)(boundLeft, expLeft - (expRight - boundRight));
            expRight = boundRight;
        }
        if (expTop < boundTop) {
            expBottom = (std::min)(boundBottom, expBottom + (boundTop - expTop));
            expTop = boundTop;
        }
        if (expBottom > boundBottom) {
            expTop = (std::max)(boundTop, expTop - (expBottom - boundBottom));
            expBottom = boundBottom;
        }

        // 与 snapDown 对齐保证边界整齐
        if (virtualX >= 0 && expLeft < virtualX) expLeft = virtualX;
        if (virtualY >= 0 && expTop < virtualY) expTop = virtualY;
        if (expRight - expLeft < kMin) expRight = (std::min)(boundRight, expLeft + kMin);
        if (expBottom - expTop < kMin) expBottom = (std::min)(boundBottom, expTop + kMin);

        outLeft = expLeft;
        outTop = expTop;
        outRight = expRight;
        outBottom = expBottom;
        return;
    }

    // 活态划动中 (isLive = true)：死锁已确立的原点 (originX, originY)，绝不轻易平移窗口原点引起抽搐
    int expLeft = originX;
    int expTop = originY;
    int expRight = originX + currentW;
    int expBottom = originY + currentH;

    if (left - kPad < expLeft) {
        expLeft = snapDown(left - kPad, 512);
        expLeft = (std::max)(expLeft, boundLeft);
    }
    if (top - kPad < expTop) {
        expTop = snapDown(top - kPad, 512);
        expTop = (std::max)(expTop, boundTop);
    }
    if (right + kPad > expRight) {
        expRight = snapUp(right + kPad, 512);
        expRight = (std::min)(expRight, boundRight);
    }
    if (bottom + kPad > expBottom) {
        expBottom = snapUp(bottom + kPad, 512);
        expBottom = (std::min)(expBottom, boundBottom);
    }

    outLeft = expLeft;
    outTop = expTop;
    outRight = expRight;
    outBottom = expBottom;
}

inline bool overlaySurfaceContains(int left, int top, int right, int bottom,
                                   int originX, int originY, int width, int height) noexcept {
    return width > 0 && height > 0 &&
           left >= originX && top >= originY &&
           right <= originX + width && bottom <= originY + height;
}

/// 上一笔留下的超大 DIB 即使几何上还能装下当前轨迹，也不能继续拿来提交：
/// UpdateLayeredWindow 一张近乎整屏的位图，短手势会一帧都画不出来。
inline bool overlayCanReuseSurface(int neededW, int neededH,
                                   int existingW, int existingH,
                                   int maxAreaFactor) noexcept {
    if (neededW <= 0 || neededH <= 0 || existingW <= 0 || existingH <= 0) return false;
    if (maxAreaFactor <= 0) return false;
    const long long neededArea = static_cast<long long>(neededW) * neededH;
    const long long existingArea = static_cast<long long>(existingW) * existingH;
    return existingArea <= neededArea * static_cast<long long>(maxAreaFactor);
}

/// 轨迹与结果卡片始终是无激活、鼠标穿透的工具窗口。无论调用方传入
/// 什么历史样式，都必须剥离 APPWINDOW，否则 Explorer 会为临时覆盖层
/// 创建任务栏按钮。
inline LONG_PTR normalizeGestureOverlayExStyle(LONG_PTR current) noexcept {
    constexpr LONG_PTR required = WS_EX_LAYERED | WS_EX_TRANSPARENT |
                                  WS_EX_TOPMOST | WS_EX_NOACTIVATE |
                                  WS_EX_TOOLWINDOW;
    return (current | required) & ~static_cast<LONG_PTR>(WS_EX_APPWINDOW);
}

/// DirectComposition 硬件合成窗口扩展样式：
/// 同时保留 WS_EX_NOREDIRECTIONBITMAP（零 GDI 重定向表面，4K 屏立省 ~30MB 显存）
/// 与 WS_EX_LAYERED | WS_EX_TRANSPARENT（Windows 内核跨线程/跨进程点击穿透必备，缺 WS_EX_LAYERED 会拦截下方窗口点击）。
inline LONG_PTR normalizeGestureCompositorOverlayExStyle(LONG_PTR current) noexcept {
    constexpr LONG_PTR required = WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT |
                                  WS_EX_TOPMOST | WS_EX_NOACTIVATE |
                                  WS_EX_TOOLWINDOW;
    constexpr LONG_PTR forbidden = WS_EX_APPWINDOW;
    return (current | required) & ~forbidden;
}

inline bool gestureOverlayIsTaskbarSafe(LONG_PTR exStyle) noexcept {
    return (exStyle & WS_EX_TOOLWINDOW) != 0 &&
           (exStyle & WS_EX_APPWINDOW) == 0 &&
           (exStyle & WS_EX_NOACTIVATE) != 0;
}

/// 全屏覆盖层几何避让跨度计算 (FocusAssistAvoidance & Taskbar Z-Order Protection)：
/// 当无边框 WS_POPUP 覆盖层尺寸严格等于显示器物理边界 (rcWindow == rcMonitor, 如 3456x2160) 时，
/// Windows Shell (explorer.exe CRudeAppManager) 会误判为全屏独占窗口，强制将任务栏 (Shell_TrayWnd)
/// 降级至 Z 序最底层，导致最大化窗口下方的后台非最大化窗口底部越过任务栏显露出来。
/// 主动缩减 1 像素 (vw - 1, vh - 1) 结合 NonRudeHWND 窗口属性，从物理几何与内核属性双重阻断全屏独占误判。
inline constexpr int computeFullscreenAvoidanceSpan(int rawSpan) noexcept {
    return rawSpan > 1 ? (rawSpan - 1) : 1;
}

/// 虚拟屏显示拓扑几何快照（与手势全屏覆盖层坐标一致）
struct DisplayTopologyGeometry {
    int virtualX = 0;
    int virtualY = 0;
    int virtualW = 0;
    int virtualH = 0;
};

/// 显示拓扑/DPI 变更时的无锁执行计划
struct DisplayChangePlan {
    bool ignoreInvalidDisplay = false;
    bool geometryChanged = false;
    bool needWindowReposition = false;
    bool needSurfaceRelease = false;
    DisplayTopologyGeometry nextGeometry{};
};

/// 规划 WM_DISPLAYCHANGE / WM_DPICHANGED 下的覆盖层拓扑同步动作：
/// 1. 笔记本合盖、息屏或无有效输出时 GetSystemMetrics(SM_CXVIRTUALSCREEN/CY) 可能返回 0：
///    必须忽略无效拓扑并保留原几何，严禁缩成 1x1 后在亮屏唤醒时引发剧烈跨 DPI 重入；
/// 2. 仅当虚拟屏几何真实发生变化时才执行 SetWindowPos（消灭空闲释放表面后相同分辨率反复触发 SetWindowPos 的放大器缺陷）；
/// 3. 仅当当前真实持有 DComp/SwapChain 表面且几何变化或显式要求重置时才释放旧表面。
inline constexpr DisplayChangePlan planGestureDisplayTopologyUpdate(
    int rawVirtualX,
    int rawVirtualY,
    int rawVirtualW,
    int rawVirtualH,
    const DisplayTopologyGeometry& currentGeometry,
    bool hasLiveCompositorSurface,
    bool forceSurfaceReset = false) noexcept {
    DisplayChangePlan plan{};
    if (rawVirtualW <= 0 || rawVirtualH <= 0) {
        plan.ignoreInvalidDisplay = true;
        plan.nextGeometry = currentGeometry;
        return plan;
    }

    plan.nextGeometry.virtualX = rawVirtualX;
    plan.nextGeometry.virtualY = rawVirtualY;
    plan.nextGeometry.virtualW = computeFullscreenAvoidanceSpan(rawVirtualW);
    plan.nextGeometry.virtualH = computeFullscreenAvoidanceSpan(rawVirtualH);

    const bool changed = (currentGeometry.virtualX != plan.nextGeometry.virtualX) ||
                         (currentGeometry.virtualY != plan.nextGeometry.virtualY) ||
                         (currentGeometry.virtualW != plan.nextGeometry.virtualW) ||
                         (currentGeometry.virtualH != plan.nextGeometry.virtualH);
    plan.geometryChanged = changed;
    plan.needWindowReposition = changed;
    plan.needSurfaceRelease = hasLiveCompositorSurface && (changed || forceSurfaceReset);
    return plan;
}

/// 松手结果卡片必须真正画出来，淡出时钟才能走。否则动作已经执行，用户只看到空白。
inline bool gestureFrameReadyToFade(bool trailPresented, bool toastRequired,
                                    bool toastPresented) noexcept {
    if (!trailPresented) return false;
    return !toastRequired || toastPresented;
}

/// 实时命中不要跟着方向编码每个拐点闪灰：刚命中过的动作保持一小段，直到稳定未匹配或换了新动作。
inline bool keepLiveGestureMatch(bool hasNewMatch, bool hadMatch,
                                 DWORD unmatchedElapsedMs, DWORD holdMs) noexcept {
    if (hasNewMatch) return true;
    if (!hadMatch) return false;
    return unmatchedElapsedMs < holdMs;
}

inline constexpr DWORD kLiveGestureMatchHoldMs = 120;

inline float clampTrailOutlineWidth(float width) noexcept {
    if (!std::isfinite(width) || width <= 0.0f) return 0.0f;
    return (std::min)(width, 8.0f);
}

/// 白色描边作为最外圈：核心宽度 + 两侧描边。
inline float trailOutlineWidenWidth(float coreWidth, float outlineWidth) noexcept {
    if (coreWidth <= 0.0f || outlineWidth <= 0.0f) return 0.0f;
    return coreWidth + outlineWidth * 2.0f;
}

/// 淡出时钟必须从第一帧真正画出来之后才走。若从松手瞬间起算，重建整屏
/// DIB 的耗时会被算进淡出窗口里，结果动作已经执行、轨迹和 Toast 一帧都没有。
inline bool gestureFadeShouldFinish(bool clockStarted, DWORD elapsedMs,
                                    DWORD fadeHoldMs, DWORD fadeOutMs) noexcept {
    if (!clockStarted) return false;
    return elapsedMs >= fadeHoldMs + fadeOutMs;
}

inline float gestureFadeAlpha(bool clockStarted, DWORD elapsedMs,
                              DWORD fadeHoldMs, DWORD fadeOutMs) noexcept {
    if (!clockStarted || elapsedMs <= fadeHoldMs) return 1.0f;
    if (fadeOutMs == 0) return 0.0f;
    const float progress = std::clamp(
        static_cast<float>(elapsedMs - fadeHoldMs) / static_cast<float>(fadeOutMs),
        0.0f, 1.0f);
    const float ease = 1.0f - progress;
    return ease * ease;
}

/// 手势松手命中成功时的【高光成功脉冲 (Success Flash Pulse)】强度计算 (0.0f ~ 1.0f)
/// 前 pulseHoldMs (默认 110ms，满足 100ms~150ms 饱满明亮高光规范) 维持 100% 满额高光与白光呼吸冲刷，
/// 随后 pulseFadeMs (默认 80ms) 经平滑二次衰减曲线自然过渡至 0.0，使卡片无缝回归稳态主题色展示
inline float gestureSuccessPulseIntensity(bool isFading, bool isSuccess, bool clockStarted,
                                          DWORD elapsedMs, DWORD pulseHoldMs = 110,
                                          DWORD pulseFadeMs = 80) noexcept {
    if (!isFading || !isSuccess) return 0.0f;
    if (!clockStarted || elapsedMs <= pulseHoldMs) return 1.0f;
    if (pulseFadeMs == 0 || elapsedMs >= pulseHoldMs + pulseFadeMs) return 0.0f;
    const float progress = std::clamp(
        static_cast<float>(elapsedMs - pulseHoldMs) / static_cast<float>(pulseFadeMs),
        0.0f, 1.0f);
    const float ease = 1.0f - progress;
    return ease * ease;
}

/// 计算成功高光脉冲下的背景 RGB (向纯白适度提亮 25% 以呈现饱满通透的高光主题色)
inline tools3000::core::AccentColorRGB computeSuccessPulseBgColor(
    const tools3000::core::AccentColorRGB& baseRgb, float pulseIntensity) noexcept {
    const float clampedIntensity = std::clamp(pulseIntensity, 0.0f, 1.0f);
    float r = (std::min)(1.0f, baseRgb.r + (1.0f - baseRgb.r) * 0.25f * clampedIntensity);
    float g = (std::min)(1.0f, baseRgb.g + (1.0f - baseRgb.g) * 0.25f * clampedIntensity);
    float b = (std::min)(1.0f, baseRgb.b + (1.0f - baseRgb.b) * 0.25f * clampedIntensity);
    return { r, g, b };
}

/// 计算成功高光脉冲下的白光高光冲刷透明度 (前 100ms~150ms 纯白微晶呼吸冲刷，峰值提升至 0.38f)
inline float computeSuccessPulseFlashAlpha(float pulseIntensity, float fadeAlpha) noexcept {
    const float clampedIntensity = std::clamp(pulseIntensity, 0.0f, 1.0f);
    const float clampedFade = std::clamp(fadeAlpha, 0.0f, 1.0f);
    return 0.38f * clampedIntensity * clampedFade;
}

/// 计算成功高光脉冲下的微晶边框厚度 (基线 2.6f 像素，峰值高光时动态微胀至 3.4f 像素，随 DPI 缩放)
inline float computeSuccessPulseBorderWidth(float baseWidth, float pulseIntensity, float scale) noexcept {
    const float clampedIntensity = std::clamp(pulseIntensity, 0.0f, 1.0f);
    const float expansion = 0.8f * clampedIntensity; // 峰值 +0.8f 物理微晶膨胀
    return (baseWidth + expansion) * scale;
}

/// auto：跟随全局强调色；custom：用手势页里的自定义 HEX。
inline tools3000::core::AccentColorRGB resolveGestureTrailRgb(
    std::string_view colorMode,
    std::string_view customHex,
    const tools3000::core::AccentColorRGB& accentRgb) noexcept {
    if (colorMode == "custom" && !customHex.empty()) {
        return tools3000::core::parseHexColor(std::string(customHex));
    }
    return accentRgb;
}

inline bool gestureTrailUsesLightPalette(std::string_view theme,
                                         bool systemAppsUseLight) noexcept {
    if (theme == "light") return true;
    if (theme == "system") return systemAppsUseLight;
    return false;
}

/// Tools3000 自己的顶层窗口类名统一用 Tools3000_ 前缀（与 Core SSOT 共用）。
inline bool isTools3000UiClassName(std::wstring_view cls) noexcept {
    return tools3000::core::isTools3000UiClassNameCore(cls);
}

/// 轨迹 / toast 覆盖层：TOPMOST 分层窗，松手时光标一定压在笔迹上。
/// Tools3000 内部补发原生鼠标事件专属签名 ("T3KR")：
/// 低级鼠标钩子检测到该签名时无条件放行，彻底阻断生产及 E2E 注入测试模式下的补发自环递归。
inline constexpr ULONG_PTR kSelfReinjectMouseExtraInfo = 0x54334B52;

/// 补发普通点击时按下与抬起之间的自然按压驻留时长 (毫秒)：
/// Windows 11 XAML / WinUI 3 InputSite 易丢弃 0ms 同帧合并的 SendInput(2, [DOWN, UP])，
/// 拆分为独立 DOWN -> 10ms -> UP 可确保合法的时间戳差值与完整点击状态迁移。
inline constexpr DWORD kReinjectClickHoldMs = 10;

/// 将鼠标触发按下事件映射为 Profile triggerStates 键名
inline constexpr const char* triggerKeyForDownEvent(MouseEventType type) noexcept {
    switch (type) {
        case MouseEventType::RightDown:  return "right";
        case MouseEventType::MiddleDown: return "middle";
        case MouseEventType::X1Down:     return "xbutton1";
        case MouseEventType::X2Down:     return "xbutton2";
        case MouseEventType::LeftDown:   return "left";
        default:                         return "";
    }
}

/// 识别 Windows 主/副屏任务栏主体宿主及子控件类名
inline bool isTaskbarHostClassName(std::wstring_view cls) noexcept {
    return cls == L"Shell_TrayWnd" ||
           cls == L"Shell_SecondaryTrayWnd" ||
           cls == L"TrayNotifyWnd" ||
           cls == L"MSTaskListWClass" ||
           cls == L"MSTaskSwWClass" ||
           cls == L"TrayClockWClass";
}

/// 识别 Windows 系统瞬态壳层交互弹窗（托盘隐藏图标溢出区、任务栏悬停缩略图、Jump List 与经典右键菜单）：
/// 这些窗口本身就是菜单或托盘控制面板，右键点击必须始终 0ms 原生直通，绝不允许手势钩子拦截吞噬。
inline bool isSystemTransientShellMenuClassName(std::wstring_view cls) noexcept {
    return cls == L"NotifyIconOverflowWindow" ||
           cls == L"TopLevelWindowForOverflowXamlIsland" ||
           cls == L"TaskListThumbnailWnd" ||
           cls == L"XamlExplorerHostIslandWindow" ||
           cls == L"#32768";
}

/// 识别 Windows 任务栏与系统托盘窗口（包括主任务栏、多显示器副任务栏、托盘通知区、悬停缩略图与 Win10/Win11 托盘溢出浮窗）
inline bool isSystemTrayOrTaskbar(std::wstring_view cls) noexcept {
    return isTaskbarHostClassName(cls) ||
           cls == L"NotifyIconOverflowWindow" ||
           cls == L"TopLevelWindowForOverflowXamlIsland" ||
           cls == L"TaskListThumbnailWnd";
}

inline bool isGestureOverlayClassName(std::wstring_view cls) noexcept {
    return cls == L"Tools3000_GestureOverlay";
}

inline bool isGesturePassThroughClassName(std::wstring_view cls) noexcept {
    return isGestureOverlayClassName(cls) ||
           cls == L"Tools3000_ToastOverlay" ||
           cls == L"Tools3000_ShortcutHintOverlay" ||
           cls == L"Tools3000_KeycastOverlay";
}

/// Tools3000 自身交互浮层类名白名单：在这些窗口激活或位于光标下方时，
/// 手势钩子必须 100% 放行物理右键按下/移动/松开与边缘滚轮，严禁拦截吞噬。
inline bool isGestureExemptInteractiveClassName(std::wstring_view cls) noexcept {
    return cls == L"Tools3000_CaptureOverlay" ||
           cls == L"Tools3000_ScrollCaptureOverlay" ||
           cls == L"Tools3000_ScrollCaptureControlBar" ||
           cls == L"Tools3000_ScrollCaptureDock" ||
           cls == L"Tools3000_PinWindow" ||
           cls == L"Tools3000_PinContextMenuRoot" ||
           cls == L"Tools3000_PinContextMenuSub" ||
           cls == L"Tools3000_PinGroupBarOverlay" ||
           cls == L"Tools3000_PinGroupInlineEditPopup" ||
           cls == L"Tools3000_OcrResult" ||
           cls == L"Tools3000_OcrResultWindow" ||
           cls == L"Tools3000_QuickTranslatePopup" ||
           cls == L"Tools3000_DialogRibbon" ||
           cls == L"Tools3000_DialogRibbonOverlay" ||
           cls == L"Tools3000_ScreenAnnotatorCanvas" ||
           cls == L"Tools3000_ScreenAnnotatorToolbar" ||
           cls == L"Tools3000_PinAnnotationToolbar" ||
           cls == L"Tools3000_CollageEditorWindow";
}

/// 检查是否存在全局模态交互浮层处于可见状态（如全屏截图、长截图穿透框、非穿透态屏幕画板）
inline bool isGestureGlobalModalOverlayVisible() noexcept {
    auto visibleByClass = [](const wchar_t* clsName, bool requireInteractive) noexcept -> bool {
        HWND hwnd = nullptr;
        for (int guard = 0; guard < 32 && (hwnd = FindWindowExW(nullptr, hwnd, clsName, nullptr)) != nullptr; ++guard) {
            if (!IsWindowVisible(hwnd)) continue;
            if (requireInteractive && (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TRANSPARENT) != 0) {
                continue;
            }
            return true;
        }
        return false;
    };
    return visibleByClass(L"Tools3000_CaptureOverlay", false) ||
           visibleByClass(L"Tools3000_ScrollCaptureOverlay", false) ||
           visibleByClass(L"Tools3000_ScreenAnnotatorCanvas", true);
}

/// 识别 Windows 桌面顶层宿主窗口（Progman 或直接承载 SHELLDLL_DefView 的 WorkerW，避免误伤普通无桌面视图的 WorkerW）
inline bool isDesktopHostWindow(HWND hwnd, std::wstring_view cls) noexcept {
    if (!hwnd) return false;
    if (cls == L"Progman") return true;
    if (cls == L"WorkerW") {
        return FindWindowExW(hwnd, nullptr, L"SHELLDLL_DefView", nullptr) != nullptr;
    }
    return false;
}

/// 钩子按下瞬间光标命中的目标窗口分类结果（单次 WindowFromPoint 扫描即可同时判定）
struct GestureHookPointClassification {
    HWND rootHwnd = nullptr;
    bool isExemptOverlay = false;
    bool isTransientShellMenu = false;
    bool isTaskbarHost = false;
    bool isDesktopHost = false;
};

/// 单次低开销判定指定物理坐标下的窗口分类（自动穿透 Tools3000 自身覆盖层，遍历自身/GA_ROOT/GA_ROOTOWNER）
inline GestureHookPointClassification classifyGestureHookPoint(POINT pt) noexcept {
    GestureHookPointClassification result{};
    if (isGestureGlobalModalOverlayVisible()) {
        result.isExemptOverlay = true;
        return result;
    }

    HWND hit = WindowFromPoint(pt);
    if (!hit || !IsWindow(hit)) {
        return result;
    }

    wchar_t hitCls[128]{};
    GetClassNameW(hit, hitCls, static_cast<int>(std::size(hitCls)));
    if (isGesturePassThroughClassName(hitCls)) {
        int guard = 0;
        for (HWND cur = GetTopWindow(nullptr); cur != nullptr && guard < 512; cur = GetWindow(cur, GW_HWNDNEXT), ++guard) {
            if (!IsWindowVisible(cur)) continue;
            RECT rc{};
            if (!GetWindowRect(cur, &rc) || !PtInRect(&rc, pt)) continue;
            wchar_t curCls[128]{};
            if (GetClassNameW(cur, curCls, static_cast<int>(std::size(curCls))) <= 0) continue;
            if (isGesturePassThroughClassName(curCls)) continue;
            hit = cur;
            break;
        }
    }

    auto classifySingle = [&](HWND w, bool checkDesktop) noexcept {
        if (!w || !IsWindow(w)) return;
        wchar_t buf[128]{};
        if (GetClassNameW(w, buf, static_cast<int>(std::size(buf))) <= 0) return;
        const std::wstring_view cls(buf);
        if (isGestureExemptInteractiveClassName(cls)) result.isExemptOverlay = true;
        if (isSystemTransientShellMenuClassName(cls)) result.isTransientShellMenu = true;
        if (isTaskbarHostClassName(cls)) result.isTaskbarHost = true;
        if (checkDesktop && !result.isDesktopHost && isDesktopHostWindow(w, cls)) {
            result.isDesktopHost = true;
        }
    };

    classifySingle(hit, true);
    const HWND root = GetAncestor(hit, GA_ROOT);
    result.rootHwnd = (root && IsWindow(root)) ? root : hit;
    if (root && root != hit) {
        classifySingle(root, true);
    }
    const HWND rootOwner = GetAncestor(hit, GA_ROOTOWNER);
    if (rootOwner && rootOwner != hit && rootOwner != root) {
        classifySingle(rootOwner, false);
    }
    return result;
}

/// 纯策略判定：在 WH_MOUSE_LL 按下/滚轮瞬间是否应当 0ms 原生放行该事件（绝不吞掉物理按键）
inline constexpr bool shouldBypassHookForTargetWindow(
    bool isExemptOverlay,
    bool isTransientShellMenu,
    bool isTaskbarHost,
    WPARAM wParam,
    bool bypassTaskbarRightClick,
    bool bypassTaskbarMiddleClick,
    bool bypassTaskbarAll,
    bool isDesktopHost = false,
    bool bypassDesktopRightClick = false,
    bool bypassDesktopMiddleClick = false,
    bool bypassDesktopAll = false,
    bool isRecentBypassedGame = false) noexcept {
    if (isExemptOverlay || isRecentBypassedGame) {
        return true;
    }
    if (isTransientShellMenu) {
        return wParam == WM_RBUTTONDOWN ||
               wParam == WM_MBUTTONDOWN ||
               wParam == WM_XBUTTONDOWN ||
               wParam == WM_LBUTTONDOWN;
    }
    if (isTaskbarHost) {
        if (bypassTaskbarAll) {
            return true;
        }
        if (wParam == WM_RBUTTONDOWN && bypassTaskbarRightClick) {
            return true;
        }
        if (wParam == WM_MBUTTONDOWN && bypassTaskbarMiddleClick) {
            return true;
        }
    }
    if (isDesktopHost) {
        if (bypassDesktopAll) {
            return true;
        }
        if (wParam == WM_RBUTTONDOWN && bypassDesktopRightClick) {
            return true;
        }
        if (wParam == WM_MBUTTONDOWN && bypassDesktopMiddleClick) {
            return true;
        }
    }
    return false;
}

/// 专业右键密集软件内置避让条目元数据（单一事实源：前后端共用，严禁多头维护名单）
struct ProRightClickAppPreset {
    std::string_view processName;
    std::string_view displayName;
    std::string_view category; // "cad" | "eda" | "dcc3d"
};

/// 高置信度专业 CAD / UG / EDA / 3D 建模软件清单：
/// 这些软件将右键作为核心实时拖拽/视口旋转/径向菜单/命令确认键，默认 0ms 原生放行右键，
/// 同时保留中键/侧键及副屏非冲突窗口手势，并允许用户在应用作用域中对任意软件单独覆盖开启。
inline constexpr ProRightClickAppPreset kProRightClickAppPresets[] = {
    // ── 工业机械 CAD / CAE / BIM ─────────────────────────────────────────────
    {"acad.exe",                        "AutoCAD",              "cad"},
    {"zwcad.exe",                       "ZWCAD",                "cad"},
    {"gcad.exe",                        "GstarCAD",             "cad"},
    {"caxa*.exe",                       "CAXA CAD",             "cad"},
    {"ugraf.exe",                       "Siemens NX (UG)",      "cad"},
    {"sldworks.exe",                    "SolidWorks",           "cad"},
    {"cnext.exe",                       "CATIA",                "cad"},
    {"xtop.exe",                        "Creo / Pro/ENGINEER",  "cad"},
    {"inventor.exe",                    "Autodesk Inventor",    "cad"},
    {"fusion360.exe",                   "Autodesk Fusion",      "cad"},
    {"rhino.exe",                       "Rhinoceros 3D",        "cad"},
    {"revit.exe",                       "Autodesk Revit",       "cad"},
    {"sketchup.exe",                    "SketchUp",             "cad"},
    {"microstation.exe",                "MicroStation",         "cad"},
    {"mastercam.exe",                   "Mastercam",            "cad"},
    // ── EDA 电子电路与 PCB 设计 ──────────────────────────────────────────────
    {"x2.exe",                          "Altium Designer",      "eda"},
    {"lceda-pro.exe",                   "EasyEDA Pro",          "eda"},
    {"pcbnew.exe",                      "KiCad PCB",            "eda"},
    {"eeschema.exe",                    "KiCad Schematic",      "eda"},
    {"kicad.exe",                       "KiCad",                "eda"},
    {"allegro.exe",                     "Cadence Allegro",      "eda"},
    {"powerpcb.exe",                    "PADS Layout",          "eda"},
    // ── 3D DCC / 建模 / 雕刻 / 游戏引擎 ──────────────────────────────────────
    {"blender.exe",                     "Blender",              "dcc3d"},
    {"maya.exe",                        "Autodesk Maya",        "dcc3d"},
    {"3dsmax.exe",                      "3ds Max",              "dcc3d"},
    {"cinema 4d.exe",                   "Cinema 4D",            "dcc3d"},
    {"houdini.exe",                     "Houdini",              "dcc3d"},
    {"houdinifx.exe",                   "Houdini FX",           "dcc3d"},
    {"zbrush.exe",                      "ZBrush",               "dcc3d"},
    {"unrealeditor.exe",                "Unreal Engine",        "dcc3d"},
    {"ue4editor.exe",                   "Unreal Engine 4",      "dcc3d"},
    {"unity.exe",                       "Unity Editor",         "dcc3d"},
    {"adobe substance 3d painter.exe",  "Substance 3D Painter", "dcc3d"},
};

/// 零分配判断进程名是否命中高置信度专业右键密集软件清单（支持不区分大小写与安全单星号通配符如 caxa*.exe）
inline constexpr bool isProfessionalRightClickAppProcess(std::string_view exeName) noexcept {
    if (exeName.empty()) {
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
    auto matchPattern = [&](std::string_view name, std::string_view pattern) constexpr noexcept -> bool {
        const size_t star = pattern.find('*');
        if (star == std::string_view::npos) {
            return eqIgnoreCase(name, pattern);
        }
        const std::string_view prefix = pattern.substr(0, star);
        const std::string_view suffix = pattern.substr(star + 1);
        if (name.size() < prefix.size() + suffix.size()) {
            return false;
        }
        return eqIgnoreCase(name.substr(0, prefix.size()), prefix) &&
               eqIgnoreCase(name.substr(name.size() - suffix.size()), suffix);
    };

    for (const auto& preset : kProRightClickAppPresets) {
        if (matchPattern(exeName, preset.processName)) {
            return true;
        }
    }
    return false;
}

/// 零分配判断进程名是否命中高置信度专业中键视口交互软件（CAD / UG / EDA / 3D 建模软件普遍使用中键拖动旋转或平移视口）
inline constexpr bool isProfessionalMiddleClickAppProcess(std::string_view exeName) noexcept {
    return isProfessionalRightClickAppProcess(exeName);
}

/// 纯策略判定：在 WH_MOUSE_LL 入口结合全量绕行与前台按位按键绕行掩码（支持多屏窗口矩形限定）
inline constexpr bool shouldBypassForegroundEventMask(
    bool bypassAll,
    uint32_t bypassButtonMask,
    bool restrictToRect,
    POINT pt,
    RECT rect,
    WPARAM wParam,
    DWORD mouseData = 0) noexcept {
    const bool inTargetRegion = !restrictToRect ||
        (pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom);
    if (!inTargetRegion) {
        return false;
    }
    if (bypassAll) {
        return true;
    }
    if (bypassButtonMask == 0) {
        return false;
    }
    if ((wParam == WM_RBUTTONDOWN || wParam == WM_RBUTTONUP) &&
        (bypassButtonMask & GestureTriggerMask::Right) != 0) {
        return true;
    }
    if ((wParam == WM_MBUTTONDOWN || wParam == WM_MBUTTONUP) &&
        (bypassButtonMask & GestureTriggerMask::Middle) != 0) {
        return true;
    }
    if (wParam == WM_XBUTTONDOWN || wParam == WM_XBUTTONUP) {
        const WORD xbtn = static_cast<WORD>((mouseData >> 16) & 0xFFFFu);
        const uint32_t bit = (xbtn == XBUTTON2) ? GestureTriggerMask::X2 : GestureTriggerMask::X1;
        if ((bypassButtonMask & bit) != 0) {
            return true;
        }
    }
    if ((wParam == WM_LBUTTONDOWN || wParam == WM_LBUTTONUP) &&
        (bypassButtonMask & GestureTriggerMask::Left) != 0) {
        return true;
    }
    return false;
}

/// 纯策略判定：在 WH_MOUSE_LL 入口结合全量绕行与前台单右键绕行（兼容旧调用方）
inline constexpr bool shouldBypassForegroundEvent(
    bool bypassAll,
    bool bypassRightOnly,
    bool restrictToRect,
    POINT pt,
    RECT rect,
    WPARAM wParam) noexcept {
    return shouldBypassForegroundEventMask(
        bypassAll,
        bypassRightOnly ? GestureTriggerMask::Right : 0u,
        restrictToRect,
        pt,
        rect,
        wParam,
        0);
}

/// 检查指定物理坐标处是否命中自身交互浮层或全局模态浮层
inline bool isGestureExemptOverlayActiveAtPoint(POINT pt) noexcept {
    return classifyGestureHookPoint(pt).isExemptOverlay;
}

/// 起始静止超时纯策略判定：按下触发键后尚未跨过起始识别阈值且无已识别方向，驻留超过 timeoutMs 时取消手势并还原原生按键
inline constexpr bool shouldTriggerInitialTimeout(bool hasMovedBeyondThreshold,
                                                  bool hasDirections,
                                                  int64_t elapsedMs,
                                                  int timeoutMs) noexcept {
    return !hasMovedBeyondThreshold && !hasDirections &&
           timeoutMs > 0 && elapsedMs >= static_cast<int64_t>(timeoutMs);
}

inline constexpr int kMinPauseCancelMs = 400;
inline constexpr int kMaxPauseCancelMs = 2000;
inline constexpr int kDefaultPauseCancelMs = 700;
inline constexpr int kPauseCancelJitterRadiusSq = 36; // 6px 抗抖半径平方

/// 划动中途停顿自动取消超时阈值安全钳制 [400, 2000] ms
inline constexpr int clampPauseCancelMs(int ms) noexcept {
    return ms < kMinPauseCancelMs ? kMinPauseCancelMs
         : (ms > kMaxPauseCancelMs ? kMaxPauseCancelMs : ms);
}

/// 判定光标相对停顿锚点是否产生超过抗抖半径的有效位移 (默认 6px -> dx*dx + dy*dy >= 36)
inline constexpr bool hasMovedBeyondPauseAnchor(int curX, int curY,
                                                int anchorX, int anchorY,
                                                int jitterRadiusSq = kPauseCancelJitterRadiusSq) noexcept {
    const int64_t dx = static_cast<int64_t>(curX) - static_cast<int64_t>(anchorX);
    const int64_t dy = static_cast<int64_t>(curY) - static_cast<int64_t>(anchorY);
    return (dx * dx + dy * dy) >= static_cast<int64_t>(jitterRadiusSq);
}

/// 手势划动中途停顿超时自动取消纯策略判定 (Pause-to-Cancel)：
/// 严格区别于起笔前的 initialTimeoutMs，仅在已跨过 minSegmentDistance 进入正式划动、
/// 且尚未瞬发/滚轮/取消时生效。
inline constexpr bool shouldTriggerPauseCancel(bool pauseCancelEnabled,
                                               bool hasMovedBeyondThreshold,
                                               bool instantExecuted,
                                               bool wheelExecuted,
                                               bool alreadyPauseCanceled,
                                               int64_t pausedElapsedMs,
                                               int pauseCancelMs) noexcept {
    if (!pauseCancelEnabled) return false;
    if (!hasMovedBeyondThreshold) return false;
    if (instantExecuted || wheelExecuted || alreadyPauseCanceled) return false;
    if (pauseCancelMs <= 0) return false;
    return pausedElapsedMs >= static_cast<int64_t>(clampPauseCancelMs(pauseCancelMs));
}

/// 连续乱画 8 秒触发的拟人「无语」彩蛋标记（UTF-8 三圆点，呈现红底白三点胶囊）
inline constexpr const char* kGestureSpeechlessMarker = "\xE2\x80\xA2\xE2\x80\xA2\xE2\x80\xA2";
inline constexpr int64_t kGestureSpeechlessThresholdMs = 8000;
inline constexpr int64_t kGestureWatchdogIdleTimeoutMs = 10000;
inline constexpr int64_t kGestureWatchdogMaxActiveMs = 30000;
inline constexpr DWORD kGestureSpeechlessFadeHoldMs = 680;
inline constexpr DWORD kGestureSpeechlessFadeOutMs = 260;

/// 判定给定动作文本是否为 8 秒乱画「无语红底三白点」彩蛋标记
inline constexpr bool isGestureSpeechlessMarker(std::string_view text) noexcept {
    return text == kGestureSpeechlessMarker;
}

/// 判定是否应当进入 8 秒乱画无语彩蛋态（需已进入有效划动且未瞬发/滚轮/停顿取消）
inline constexpr bool shouldTriggerGestureSpeechless(bool hasMovedBeyondThreshold,
                                                     bool instantExecuted,
                                                     bool wheelExecuted,
                                                     bool pauseCanceled,
                                                     int64_t elapsedMs) noexcept {
    return hasMovedBeyondThreshold &&
           !instantExecuted &&
           !wheelExecuted &&
           !pauseCanceled &&
           elapsedMs >= kGestureSpeechlessThresholdMs;
}

/// 手势看门狗防卡死熔断判定：
/// - 10 秒内完全无新钩子事件输入（丢松手/失步僵死）-> 立即安全熔断；
/// - 持续活跃乱画时绝不提前误杀（保证 8 秒红底白三点无语彩蛋完整触发并持续响应），
///   仅在达到 30 秒总时长硬上限时强制熔断防极端状态机锁死。
inline constexpr bool shouldWatchdogAbortGesture(int64_t totalElapsedMs,
                                                 int64_t idleSinceLastEventMs) noexcept {
    return idleSinceLastEventMs >= kGestureWatchdogIdleTimeoutMs ||
           totalElapsedMs >= kGestureWatchdogMaxActiveMs;
}

/// 识别 Windows 系统级外壳、桌面、任务栏、开始菜单与弹出菜单窗口
/// 这些窗口绝不允许作为手势关闭窗口的目标（严禁发送 SC_CLOSE / Alt+F4）
inline bool isSystemDesktopOrShellWindow(std::wstring_view cls) noexcept {
    return tools3000::core::isSystemDesktopOrShellClassNameCore(cls);
}

/// 识别 Windows 桌面、资源管理器文件夹窗口、通用文件对话框及外壳视图控件。
/// 在这些窗口与控件中，左键点击与拖拽为 Windows 原生核心交互（框选、移动、复制、多选等），
/// 绝对禁止作为左键手势拦截，确保人类桌面文件拖拽与文件管理 100% 原生穿透。
inline bool isDesktopOrFileManagerWindow(std::wstring_view cls) noexcept {
    if (cls.empty()) return false;
    if (isSystemDesktopOrShellWindow(cls)) return true;
    return cls == L"CabinetWClass" ||
           cls == L"ExploreWClass" ||
           cls == L"DirectUIHWND" ||
           cls == L"#32770";
}

/// 从覆盖层往下找真实窗口时，不可见、覆盖层、几何上不含该点的候选都跳过。
inline bool gestureHitTestShouldSkipCandidate(bool visible, bool overlayClass,
                                              bool containsPoint) noexcept {
    return !visible || overlayClass || !containsPoint;
}

/// 手势命中窗口：跳过轨迹/Toast 这类穿透覆盖层，但设置窗、搜索窗仍是合法目标。
inline bool gestureHitTestAcceptsWindow(bool visible, bool passThrough,
                                        bool cloaked, bool containsPoint) noexcept {
    return visible && !passThrough && !cloaked && containsPoint;
}

enum class GestureTargetMode : unsigned char {
    UnderPointer = 0,
    Foreground = 1,
};

inline GestureTargetMode parseGestureTargetMode(std::string_view value) noexcept {
    return value == "foreground" ? GestureTargetMode::Foreground
                                 : GestureTargetMode::UnderPointer;
}

inline const char* gestureTargetModeKey(GestureTargetMode mode) noexcept {
    return mode == GestureTargetMode::Foreground ? "foreground" : "underPointer";
}

/// 0=起点下方, 1=终点下方, 2=前台窗口, -1=放弃。
/// underPointer 不用前台窗口兜底，否则画在设置窗上会打到背后的 Chrome。
inline int pickGestureTargetSlot(GestureTargetMode mode,
                                 bool startOk, bool endOk, bool foregroundOk) noexcept {
    if (mode == GestureTargetMode::Foreground) {
        return foregroundOk ? 2 : -1;
    }
    if (startOk) return 0;
    if (endOk) return 1;
    return -1;
}

/// 屏幕边缘手势目标选择策略 (Issue #359)：
/// 鼠标位于屏幕物理外缘时，若当前前台是一个非最大化小窗且背后垫着全屏应用，
/// 按边缘 0px 坐标命中会击中背后全屏窗并触发 SetForegroundWindow 覆盖小窗破坏 Z-order。
/// 因此屏幕边缘触发 (isEdgeTriggered == true) 时，只要存在有效前台窗口即锁定前台窗口 (slot 2)，
/// 绝不拉起背后全屏应用；非边缘手势则 100% 沿用 pickGestureTargetSlot。
inline int pickEffectiveGestureTargetSlot(GestureTargetMode mode,
                                          bool isEdgeTriggered,
                                          bool startOk,
                                          bool endOk,
                                          bool foregroundOk) noexcept {
    if (isEdgeTriggered) {
        if (foregroundOk) return 2;
        if (startOk) return 0;
        if (endOk) return 1;
        return -1;
    }
    return pickGestureTargetSlot(mode, startOk, endOk, foregroundOk);
}

/// Alt+F4 应直接向目标窗口投递关闭，而不是再合成按键（覆盖层抢前台时 SendInput 会打空）。
inline bool keyStrokeShouldPostClose(uint8_t modifiers, uint16_t virtualKey) noexcept {
    const uint8_t withoutAlt = static_cast<uint8_t>(modifiers & ~static_cast<uint8_t>(MOD_ALT));
    return withoutAlt == 0 && (modifiers & MOD_ALT) != 0 && virtualKey == VK_F4;
}

inline bool keyStrokeIsCtrlW(uint8_t modifiers, uint16_t virtualKey) noexcept {
    const uint8_t withoutCtrl = static_cast<uint8_t>(modifiers & ~static_cast<uint8_t>(MOD_CONTROL));
    return withoutCtrl == 0 && (modifiers & MOD_CONTROL) != 0 && virtualKey == 'W';
}

/// 关闭标签页手势策略 SSOT（与 Core BuiltinCommandBus 100% 共用，零反向依赖）
using CloseTabFallbackPolicy = tools3000::core::CloseTabFallbackPolicy;
using tools3000::core::parseCloseTabFallbackPolicy;
using tools3000::core::closeTabFallbackPolicyToString;
using tools3000::core::isValidCloseTabFallbackPolicyString;
using tools3000::core::isKnownMultiTabWindow;
using tools3000::core::shouldCloseWindowForCloseTabAction;

/// 明确不支持 Ctrl+W 关闭标签页的已知无标签单窗宿主专有类名黑名单（宁缺毋滥）。
/// 仅登记 100% 厂商专有且无多标签概念的单窗宿主；严禁加入 Qt / UWP 等通用框架类名，
/// 避免误伤 Sublime Text、SumatraPDF、Adobe Acrobat、Notepad++、Windows Terminal、
/// JetBrains IDE、WPS、Qt 多标签编辑器等一切支持 Ctrl+W 关闭当前标签/文档的第三方应用。
inline bool isNonTabbedSingleWindowHostClassName(std::wstring_view cls) noexcept {
    return tools3000::core::isNonTabbedSingleWindowHostClassNameCore(cls);
}

/// CEF / Electron / Qt / UWP 等生产力宿主：即使无边框铺满屏幕，也不应按游戏全屏免打扰。
/// （逻辑已下沉至微内核 WinUtils 保持单一事实源与跨模块复用）
inline bool isProductivityToolkitClassName(std::wstring_view cls) noexcept {
    return tools3000::core::WinUtils::isProductivityToolkitClassName(cls);
}

/// 仅对真正的全屏独占（游戏/播放器）免打扰；IDE / 浏览器 / CEF / Qt 全屏继续手势。
inline bool shouldAutoBypassFullscreenGestures(bool isFullscreen,
                                               bool isProductivityClass) noexcept {
    return tools3000::core::WinUtils::shouldBypassFullscreenInteractions(isFullscreen, isProductivityClass);
}

/// Chromium / Electron 用 WS_EX_NOREDIRECTIONBITMAP 走 DirectComposition。
/// 普通 UpdateLayeredWindow 分层窗即使 TOPMOST，也会被合成到这类窗口下面。
inline bool windowUsesCompositorSurface(LONG_PTR exStyle) noexcept {
    return (exStyle & WS_EX_NOREDIRECTIONBITMAP) != 0;
}

/// 沉底让路期间不要把覆盖层拉回来；丢失 TOPMOST 位且未沉底时才补插队。
/// 下一笔 beginTrail 会无条件 raise，不依赖这个 exstyle 位。
inline bool overlayPresentShouldForceTopmost(bool hasTopmostExStyle,
                                             bool yieldedBelow) noexcept {
    return !yieldedBelow && !hasTopmostExStyle;
}

/// 画在 Tools3000 自己的原生窗口上时，关闭标签页应关掉该窗口，而不是把 Ctrl+W 透传进无标签页界面。
inline bool keyStrokeShouldDismissTools3000Ui(uint8_t modifiers, uint16_t virtualKey) noexcept {
    if (keyStrokeShouldPostClose(modifiers, virtualKey)) return true;
    return keyStrokeIsCtrlW(modifiers, virtualKey);
}

/// 判定手势按键是否应升格为直接关闭目标窗口（投递 WM_CLOSE + 兜底 Alt+F4）：
/// - 系统桌面 (Progman/WorkerW)、任务栏 (Shell_TrayWnd) 与菜单等系统级外壳窗口严禁关窗；
/// - Alt+F4 一律关窗；
/// - Ctrl+W 遵循 CloseTabFallbackPolicy (Issue #435)：
///   - Passthrough (#341 默认)：忠实透传 Ctrl+W 给目标窗口，仅对 Tools3000 无标签原生窗与极小显式单窗黑名单升格关窗；
///   - SmartClose：已知多标签应用透传 Ctrl+W，其余可识别非多标签普通窗口直接升格关窗。
inline bool keyStrokeShouldCloseWindow(
    uint8_t modifiers,
    uint16_t virtualKey,
    std::wstring_view className,
    CloseTabFallbackPolicy policy = CloseTabFallbackPolicy::Passthrough,
    std::string_view processExeLower = {}) noexcept {
    if (isSystemDesktopOrShellWindow(className)) return false;
    if (keyStrokeShouldPostClose(modifiers, virtualKey)) return true;
    if (!keyStrokeIsCtrlW(modifiers, virtualKey)) return false;
    return shouldCloseWindowForCloseTabAction(className, policy, processExeLower);
}

/// 关窗目标走 owner 链：CEF 内嵌宿主往往是顶层窗，真正该关的是 GA_ROOTOWNER。
/// 严禁向桌面、任务栏等系统核心外壳窗口投递关闭请求。
inline HWND resolveCloseableWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return nullptr;
    auto isBlocked = [](HWND h) noexcept -> bool {
        if (!h || !IsWindow(h)) return false;
        wchar_t clsBuf[128]{};
        if (GetClassNameW(h, clsBuf, static_cast<int>(std::size(clsBuf)))) {
            if (isSystemDesktopOrShellWindow(clsBuf)) return true;
        }
        return false;
    };
    if (isBlocked(hwnd)) return nullptr;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (root && isBlocked(root)) return nullptr;
    HWND ownerRoot = GetAncestor(hwnd, GA_ROOTOWNER);
    if (ownerRoot && isBlocked(ownerRoot)) return nullptr;
    return ownerRoot ? ownerRoot : (root ? root : hwnd);
}

inline constexpr DWORD kCloseObserveTimeoutMs = 40;

inline bool windowStillAcceptsClose(bool isWindow, bool isVisible) noexcept {
    return isWindow && isVisible;
}

/// 已投递关闭且窗口还在，才补发 Alt+F4，避免 Chrome 一类宿主被关两次。
inline bool closeShouldSendKeyFallback(bool posted, bool stillAcceptsClose) noexcept {
    return posted && stillAcceptsClose;
}

/// 目标进程相对本进程的完整性。Medium 钩子看不到 High/System 窗口上的鼠标。
enum class ProcessIntegrityRelation : unsigned char {
    SameOrLower = 0,
    Higher = 1,
    Unknown = 2,
};

/// QUERY_LIMITED 对同用户进程通常成功；QUERY_INFORMATION / TOKEN_QUERY
/// 在目标完整性更高时会被 UIPI 拒绝（ACCESS_DENIED）。令牌里的 elevated
/// 只有 token 查询成功时才可信。
inline ProcessIntegrityRelation classifyProcessIntegrityQuery(
    bool queryLimitedOk,
    bool queryInformationOk,
    bool tokenQueryOk,
    bool targetTokenElevated,
    bool selfElevated) noexcept {
    if (!queryLimitedOk) return ProcessIntegrityRelation::Unknown;
    if (!queryInformationOk || !tokenQueryOk) {
        return selfElevated ? ProcessIntegrityRelation::Unknown
                            : ProcessIntegrityRelation::Higher;
    }
    if (targetTokenElevated && !selfElevated) {
        return ProcessIntegrityRelation::Higher;
    }
    return ProcessIntegrityRelation::SameOrLower;
}

inline bool lowLevelHookCanObserveTarget(ProcessIntegrityRelation rel) noexcept {
    return rel != ProcessIntegrityRelation::Higher;
}

inline bool shouldWarnGestureIntegrityBlocked(ProcessIntegrityRelation rel,
                                              bool tools3000Ui) noexcept {
    return rel == ProcessIntegrityRelation::Higher && !tools3000Ui;
}

/// 手势专用异步渲染工作线程优先级策略：采用最高优先级杜绝高负载丢帧与时钟抖动
constexpr int gestureRenderThreadPriority() noexcept {
    return THREAD_PRIORITY_HIGHEST;
}

/// 轨迹点推入即时唤醒与节流合并策略 (F13):
/// 1. 持有有效 HWND 且渲染循环处于休眠(renderLoopActive == false)时，立即唤醒渲染，杜绝粗粒度时钟截断延迟；
/// 2. 当渲染循环已处于活跃节拍(renderLoopActive == true)时，返回 false，抑制冗余的 SetEvent 系统调用风暴。
constexpr bool gestureShouldWakeRenderImmediately(bool hasHwnd, bool renderLoopActive = false) noexcept {
    return hasHwnd && !renderLoopActive;
}

/// 物理光标尖端原子同步插值策略：
/// 在非淡出态且已有轨迹点时，若物理光标位移平方达到阈值（默认 1.0px^2），原子补入尖端点抹平 DWM 合成相位差
inline bool gestureShouldInterpolateCursorTip(bool isFading, bool hasPoints,
                                              float cursorX, float cursorY,
                                              float lastX, float lastY,
                                              float minDistanceSq = 1.0f) noexcept {
    if (isFading || !hasPoints) return false;
    const float dx = cursorX - lastX;
    const float dy = cursorY - lastY;
    return (dx * dx + dy * dy) >= minDistanceSq;
}

// ─────────────────────────────────────────────────────────────────────────────
// Feature F10: 动态物理显示器刷新率与 QPC 节拍计算纯策略
// ─────────────────────────────────────────────────────────────────────────────

inline constexpr uint32_t kMinDisplayFrequencyHz = 60;
inline constexpr uint32_t kMaxDisplayFrequencyHz = 360;
inline constexpr uint32_t kDefaultDisplayFrequencyHz = 60;

/// 物理显示器刷新率安全钳制规则：
/// 1. 原始频率 <= 1 时（驱动默认或虚拟机占位），安全回退至默认 60Hz
/// 2. 原始频率在 (1, 60) 之间时（如 24Hz/30Hz/59Hz），钳制向上提至 60Hz，保障桌面手势基础跟手度
/// 3. 原始频率在 [60, 360] 之间时，原样采用真实物理硬件刷新率（如 75, 120, 144, 165, 240, 360）
/// 4. 原始频率 > 360 时（如 540Hz 极端模式），钳制上限至 360Hz，杜绝 GPU 指令堆叠
inline constexpr uint32_t clampDisplayFrequency(uint32_t rawHz) noexcept {
    if (rawHz <= 1) {
        return kDefaultDisplayFrequencyHz;
    }
    if (rawHz < kMinDisplayFrequencyHz) {
        return kMinDisplayFrequencyHz;
    }
    if (rawHz > kMaxDisplayFrequencyHz) {
        return kMaxDisplayFrequencyHz;
    }
    return rawHz;
}

/// 计算单帧物理周期的 QPC Ticks 计数
inline constexpr uint64_t computeFramePeriodTicks(uint64_t qpcFrequency, uint32_t refreshRateHz) noexcept {
    const uint32_t safeHz = clampDisplayFrequency(refreshRateHz);
    return qpcFrequency > 0 ? (qpcFrequency / safeHz) : 0;
}

/// 计算单帧物理周期的浮点毫秒数 (用于平滑动画与统计)
inline constexpr double computeFramePeriodMs(uint32_t refreshRateHz) noexcept {
    const uint32_t safeHz = clampDisplayFrequency(refreshRateHz);
    return 1000.0 / static_cast<double>(safeHz);
}

/// 基于 QPC 测量已流逝 Ticks 计算到下一帧截止点所需等待的毫秒数 (向下取整，0 表示应即刻渲染)
inline constexpr DWORD computePacingWaitMs(uint64_t elapsedTicks, uint64_t framePeriodTicks, uint64_t qpcFrequency) noexcept {
    if (framePeriodTicks == 0 || qpcFrequency == 0 || elapsedTicks >= framePeriodTicks) {
        return 0;
    }
    const uint64_t remainingTicks = framePeriodTicks - elapsedTicks;
    return static_cast<DWORD>((remainingTicks * 1000) / qpcFrequency);
}

/// 空间包围盒高速命中判定：检查光标坐标是否落在指定显示器物理区域内 (含半开区间 [left, right), [top, bottom))
inline constexpr bool isPointInMonitorRect(const RECT& rc, POINT pt) noexcept {
    return pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom;
}

// ─────────────────────────────────────────────────────────────────────────────
// 累积手势包围盒管线 (Cumulative Bounding Box Pipeline) 纯计算策略
// ─────────────────────────────────────────────────────────────────────────────

/// 计算手势笔画外扩脏矩形安全裕量 (包含笔画线宽、柔光外发光、头部发光晶体与抗锯齿余量)
inline int computeTrailDirtyMargin(float lineWidth, float dpiScale) noexcept {
    const float coreW = (std::max)(lineWidth * dpiScale, 4.0f);
    return static_cast<int>(std::ceil(coreW * 2.5f + 16.0f * dpiScale)) + 8;
}

/// 合并并严格双向钳制累积手势脏矩形至虚拟表面边界
inline RECT unionAndClampStrokeDirtyRect(const RECT& prevAccumulated, const RECT& currentBox, int surfaceW, int surfaceH) noexcept {
    if (surfaceW <= 0 || surfaceH <= 0) {
        return RECT{0, 0, (std::max)(1, surfaceW), (std::max)(1, surfaceH)};
    }

    const bool prevEmpty = IsRectEmpty(&prevAccumulated);
    const bool currEmpty = IsRectEmpty(&currentBox);

    RECT dirtyRect{ 0, 0, 0, 0 };
    if (prevEmpty && currEmpty) {
        dirtyRect = { 0, 0, 1, 1 };
    } else if (prevEmpty) {
        dirtyRect = currentBox;
    } else if (currEmpty) {
        dirtyRect = prevAccumulated;
    } else {
        UnionRect(&dirtyRect, &prevAccumulated, &currentBox);
    }

    // 严格双向钳制，数学级保证 0 <= left < right <= surfaceW 以及 0 <= top < bottom <= surfaceH
    dirtyRect.left = (std::max)(0L, (std::min)(static_cast<LONG>(surfaceW - 1), dirtyRect.left));
    dirtyRect.top = (std::max)(0L, (std::min)(static_cast<LONG>(surfaceH - 1), dirtyRect.top));
    dirtyRect.right = (std::max)(static_cast<LONG>(dirtyRect.left + 1), (std::min)(static_cast<LONG>(surfaceW), dirtyRect.right));
    dirtyRect.bottom = (std::max)(static_cast<LONG>(dirtyRect.top + 1), (std::min)(static_cast<LONG>(surfaceH), dirtyRect.bottom));
    return dirtyRect;
}

/// 计算指定轨迹点集的几何外接包围盒 (含外扩安全裕量并严格双向钳制在虚拟表面边界内)
template <typename PointType>
inline RECT computeTrailPointsBoundingBox(
    const std::vector<PointType>& points,
    int originX,
    int originY,
    int surfaceW,
    int surfaceH,
    float lineWidth,
    float dpiScale) noexcept {
    if (points.empty() || surfaceW <= 0 || surfaceH <= 0) {
        return RECT{0, 0, (std::max)(1, surfaceW), (std::max)(1, surfaceH)};
    }

    const int margin = computeTrailDirtyMargin(lineWidth, dpiScale);

    int minX = INT_MAX, minY = INT_MAX, maxX = INT_MIN, maxY = INT_MIN;
    for (size_t i = 0; i < points.size(); ++i) {
        const int px = static_cast<int>(points[i].x) - originX;
        const int py = static_cast<int>(points[i].y) - originY;
        minX = (std::min)(minX, px);
        minY = (std::min)(minY, py);
        maxX = (std::max)(maxX, px);
        maxY = (std::max)(maxY, py);
    }

    RECT r;
    r.left = (std::max)(0L, (std::min)(static_cast<LONG>(surfaceW - 1), static_cast<LONG>(minX - margin)));
    r.top = (std::max)(0L, (std::min)(static_cast<LONG>(surfaceH - 1), static_cast<LONG>(minY - margin)));
    r.right = (std::max)(static_cast<LONG>(r.left + 1), (std::min)(static_cast<LONG>(surfaceW), static_cast<LONG>(maxX + margin + 1)));
    r.bottom = (std::max)(static_cast<LONG>(r.top + 1), (std::min)(static_cast<LONG>(surfaceH), static_cast<LONG>(maxY + margin + 1)));
    return r;
}

// ─────────────────────────────────────────────────────────────────────────────
// 局部滞回 DXGI SwapChain / DComp 原子视口规划策略 (零原地 ResizeBuffers · 零错拍跳动)
// ─────────────────────────────────────────────────────────────────────────────

inline constexpr int kLocalTrailDefaultSpan = 1024;
inline constexpr int kLocalTrailGrowthPad = 192;
inline constexpr int kLocalTrailGrowthQuant = 512;
inline constexpr int kLocalTrailMaxReusableSpan = 1280;

struct LocalTrailViewportPlan {
    int x = 0;
    int y = 0;
    int width = 0;
    int height = 0;
    bool requiresSurfaceReplace = false;
    bool requiresOffsetOrBindCommit = false;
};

/// 规划局部硬件轨迹视口的坐标、尺寸与原子切换策略：
/// 1. 常规手势以 1024x1024 起步（向各方向提供 512px 充裕半径），98%+ 手势全程 0 次中途扩容；
/// 2. 活态越界扩容或已绑定状态下的视口原点平移，一律标记 requiresSurfaceReplace = true，
///    指示渲染管线走「离屏创建新表面 -> 按新坐标系完成首帧绘制与 Present -> 单次 DComp::Commit
///    原子更新 SetOffsetX/Y + SetContent -> 释放旧表面」闭环，彻底根除原地 ResizeBuffers 白闪
///    与 DXGI Present / DComp SetOffset 异步错拍引发的轨迹跳动；
/// 3. 巨幅扩容采用 512px 大步进量化与 192px 前瞻裕量，单笔跨屏手势最多仅触发 1~2 次原子替换。
inline LocalTrailViewportPlan planLocalTrailViewport(
    int left, int top, int right, int bottom,
    int curX, int curY, int curW, int curH,
    bool hasSurface,
    bool contentBound,
    bool liveStroke,
    int virtualX, int virtualY, int virtualW, int virtualH,
    int maxTextureDim) noexcept {
    LocalTrailViewportPlan plan{};
    const int safeVirtualW = (std::max)(64, virtualW);
    const int safeVirtualH = (std::max)(64, virtualH);
    const int safeMaxDim = (std::max)(64, maxTextureDim);
    const int maxW = (std::max)(64, (std::min)(safeVirtualW, safeMaxDim));
    const int maxH = (std::max)(64, (std::min)(safeVirtualH, safeMaxDim));
    const int vRight = virtualX + safeVirtualW;
    const int vBottom = virtualY + safeVirtualH;

    const int clampedL = std::clamp(left, virtualX, vRight - 1);
    const int clampedT = std::clamp(top, virtualY, vBottom - 1);
    const int clampedR = std::clamp(right, clampedL + 1, vRight);
    const int clampedB = std::clamp(bottom, clampedT + 1, vBottom);

    // 1. 稳态快速命中：当前局部视口完全容纳本帧包围盒，直接复用（零重建、零偏移变更）
    if (hasSurface && curW > 0 && curH > 0 &&
        clampedL >= curX &&
        clampedT >= curY &&
        clampedR <= curX + curW &&
        clampedB <= curY + curH) {
        if (liveStroke || (curW <= kLocalTrailMaxReusableSpan && curH <= kLocalTrailMaxReusableSpan)) {
            plan.x = curX;
            plan.y = curY;
            plan.width = curW;
            plan.height = curH;
            plan.requiresSurfaceReplace = false;
            plan.requiresOffsetOrBindCommit = !contentBound;
            return plan;
        }
    }

    // 2. 新笔划起步（!liveStroke）：以起点居中构建 1024x1024 局部视口，支持已解绑轻量表面零重建瞬移复用
    if (!liveStroke) {
        const int neededW = clampedR - clampedL + kLocalTrailGrowthPad * 2;
        const int neededH = clampedB - clampedT + kLocalTrailGrowthPad * 2;
        int wantW = (std::min)(maxW, (std::max)(kLocalTrailDefaultSpan, ((neededW + 255) / 256) * 256));
        int wantH = (std::min)(maxH, (std::max)(kLocalTrailDefaultSpan, ((neededH + 255) / 256) * 256));

        if (hasSurface && curW >= wantW && curH >= wantH &&
            curW <= kLocalTrailMaxReusableSpan && curH <= kLocalTrailMaxReusableSpan) {
            wantW = curW;
            wantH = curH;
        }

        const int cx = (clampedL + clampedR) / 2;
        const int cy = (clampedT + clampedB) / 2;
        int vx = std::clamp(cx - wantW / 2, virtualX, (std::max)(virtualX, vRight - wantW));
        int vy = std::clamp(cy - wantH / 2, virtualY, (std::max)(virtualY, vBottom - wantH));
        if (clampedL < vx) vx = std::clamp(clampedL, virtualX, (std::max)(virtualX, vRight - wantW));
        if (clampedR > vx + wantW) vx = std::clamp(clampedR - wantW, virtualX, (std::max)(virtualX, vRight - wantW));
        if (clampedT < vy) vy = std::clamp(clampedT, virtualY, (std::max)(virtualY, vBottom - wantH));
        if (clampedB > vy + wantH) vy = std::clamp(clampedB - wantH, virtualY, (std::max)(virtualY, vBottom - wantH));

        const bool sameSize = hasSurface && (curW == wantW) && (curH == wantH);
        const bool originChanged = !hasSurface || (vx != curX) || (vy != curY);
        // 若上一笔表面仍绑定在旧坐标上（如淡出中途跨屏打断起手），严禁往旧 SwapChain 写入新坐标内容再 Commit 偏移，
        // 必须离屏新建替换，彻底消灭首帧闪现在旧位置的错拍跳动。
        const bool mustReplace = !sameSize || (contentBound && originChanged);

        plan.x = vx;
        plan.y = vy;
        plan.width = wantW;
        plan.height = wantH;
        plan.requiresSurfaceReplace = mustReplace;
        plan.requiresOffsetOrBindCommit = mustReplace || !contentBound || originChanged;
        return plan;
    }

    // 3. 活态划动中越界扩容：求旧视口与新包围盒并集，按 512px 大步进量化，强制走离屏原子替换
    int targetL = clampedL - kLocalTrailGrowthPad;
    int targetT = clampedT - kLocalTrailGrowthPad;
    int targetR = clampedR + kLocalTrailGrowthPad;
    int targetB = clampedB + kLocalTrailGrowthPad;
    if (hasSurface && curW > 0 && curH > 0) {
        targetL = (std::min)(curX, targetL);
        targetT = (std::min)(curY, targetT);
        targetR = (std::max)(curX + curW, targetR);
        targetB = (std::max)(curY + curH, targetB);
    }

    const int rawSpanW = (std::max)(1, targetR - targetL);
    const int rawSpanH = (std::max)(1, targetB - targetT);
    int newW = (std::min)(maxW, ((rawSpanW + kLocalTrailGrowthQuant - 1) / kLocalTrailGrowthQuant) * kLocalTrailGrowthQuant);
    int newH = (std::min)(maxH, ((rawSpanH + kLocalTrailGrowthQuant - 1) / kLocalTrailGrowthQuant) * kLocalTrailGrowthQuant);
    newW = (std::max)(newW, (std::min)(maxW, kLocalTrailDefaultSpan));
    newH = (std::max)(newH, (std::min)(maxH, kLocalTrailDefaultSpan));
    if (hasSurface) {
        newW = (std::min)(maxW, (std::max)(newW, curW));
        newH = (std::min)(maxH, (std::max)(newH, curH));
    }

    int vx = std::clamp(targetL, virtualX, (std::max)(virtualX, vRight - newW));
    int vy = std::clamp(targetT, virtualY, (std::max)(virtualY, vBottom - newH));
    if (clampedL < vx) vx = std::clamp(clampedL, virtualX, (std::max)(virtualX, vRight - newW));
    if (clampedR > vx + newW) vx = std::clamp(clampedR - newW, virtualX, (std::max)(virtualX, vRight - newW));
    if (clampedT < vy) vy = std::clamp(clampedT, virtualY, (std::max)(virtualY, vBottom - newH));
    if (clampedB > vy + newH) vy = std::clamp(clampedB - newH, virtualY, (std::max)(virtualY, vBottom - newH));

    const bool sameSize = hasSurface && (curW == newW) && (curH == newH);
    const bool originChanged = !hasSurface || (vx != curX) || (vy != curY);
    const bool mustReplace = !sameSize || (contentBound && originChanged);

    plan.x = vx;
    plan.y = vy;
    plan.width = newW;
    plan.height = newH;
    plan.requiresSurfaceReplace = mustReplace;
    plan.requiresOffsetOrBindCommit = mustReplace || !contentBound || originChanged;
    return plan;
}

// ─────────────────────────────────────────────────────────────────────────────
// 战役 2 纯策略：修饰键临时放行 (bypassModifier)、双键摇杆手势 (Rocker)、HUD 位置夹紧
// ─────────────────────────────────────────────────────────────────────────────

/// 按住指定修饰键临时放行鼠标手势（优先于修饰键手势前缀）
enum class GestureBypassModifier : uint8_t {
    None  = 0,
    Alt   = 1,
    Shift = 2,
    Ctrl  = 3
};

inline GestureBypassModifier parseGestureBypassModifier(std::string_view value) noexcept {
    if (value == "alt")   return GestureBypassModifier::Alt;
    if (value == "shift") return GestureBypassModifier::Shift;
    if (value == "ctrl")  return GestureBypassModifier::Ctrl;
    return GestureBypassModifier::None;
}

inline const char* gestureBypassModifierToString(GestureBypassModifier mod) noexcept {
    switch (mod) {
        case GestureBypassModifier::Alt:   return "alt";
        case GestureBypassModifier::Shift: return "shift";
        case GestureBypassModifier::Ctrl:  return "ctrl";
        case GestureBypassModifier::None:
        default:                           return "none";
    }
}

inline bool isValidBypassModifierString(std::string_view value) noexcept {
    return value == "none" || value == "alt" || value == "shift" || value == "ctrl";
}

inline constexpr bool isBypassModifierActiveInMask(GestureBypassModifier mod, uint8_t modifiersMask) noexcept {
    switch (mod) {
        case GestureBypassModifier::Alt:   return (modifiersMask & MOUSE_MOD_ALT) != 0;
        case GestureBypassModifier::Shift: return (modifiersMask & MOUSE_MOD_SHIFT) != 0;
        case GestureBypassModifier::Ctrl:  return (modifiersMask & MOUSE_MOD_CTRL) != 0;
        case GestureBypassModifier::None:
        default:                           return false;
    }
}

inline bool isBypassModifierPhysicallyPressed(GestureBypassModifier mod) noexcept {
    switch (mod) {
        case GestureBypassModifier::Alt:   return (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
        case GestureBypassModifier::Shift: return (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
        case GestureBypassModifier::Ctrl:  return (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
        case GestureBypassModifier::None:
        default:                           return false;
    }
}

/// 规范双键摇杆手势编码与防误伤移动阈值 (< 6px)
inline constexpr const char* kRockerCodeRightLeft = "RButton+LClick";
inline constexpr const char* kRockerCodeLeftRight = "LButton+RClick";
inline constexpr const char* kRockerCodeRightMiddle = "RButton+MClick";
inline constexpr const char* kRockerCodeLeftMiddle = "LButton+MClick";
inline constexpr int kRockerLeftDragMaxDistancePx = 6;
inline constexpr int kRockerLeftDragMaxDistanceSq = kRockerLeftDragMaxDistancePx * kRockerLeftDragMaxDistancePx;

/// 判定光标位移是否严格在左键摇杆防误伤半径 (< 6px) 内（用于防止文字框选与文件拖拽误触）
inline constexpr bool isWithinRockerLeftMoveLimit(POINT startPt, POINT curPt,
                                                  int maxDistSq = kRockerLeftDragMaxDistanceSq) noexcept {
    const int64_t dx = static_cast<int64_t>(curPt.x) - static_cast<int64_t>(startPt.x);
    const int64_t dy = static_cast<int64_t>(curPt.y) - static_cast<int64_t>(startPt.y);
    return (dx * dx + dy * dy) < static_cast<int64_t>(maxDistSq);
}

/// 纯策略判定：按住右键点左键摇杆 (RButton+LClick) 是否应当被拦截触发
inline constexpr bool canTriggerRightLeftRocker(
    bool rockerEnabled,
    bool rightLeftBound,
    bool rightTriggerTracking,
    bool hasMovedBeyondStrokeThreshold,
    bool bypassActive) noexcept {
    return rockerEnabled && rightLeftBound && rightTriggerTracking &&
           !hasMovedBeyondStrokeThreshold && !bypassActive;
}

/// 纯策略判定：按住右键点中键摇杆 (RButton+MClick) 是否应当被拦截触发
inline constexpr bool canTriggerRightMiddleRocker(
    bool rockerEnabled,
    bool rightMiddleBound,
    bool rightTriggerTracking,
    bool hasMovedBeyondStrokeThreshold,
    bool bypassActive) noexcept {
    return rockerEnabled && rightMiddleBound && rightTriggerTracking &&
           !hasMovedBeyondStrokeThreshold && !bypassActive;
}

/// 纯策略判定：按住左键点右键摇杆 (LButton+RClick) 是否应当被拦截触发
inline constexpr bool canTriggerLeftRightRocker(
    bool rockerEnabled,
    bool leftRightBound,
    bool leftButtonHeld,
    bool withinMoveLimit,
    bool bypassActive) noexcept {
    return rockerEnabled && leftRightBound && leftButtonHeld &&
           withinMoveLimit && !bypassActive;
}

/// 纯策略判定：按住左键点中键摇杆 (LButton+MClick) 是否应当被拦截触发
inline constexpr bool canTriggerLeftMiddleRocker(
    bool rockerEnabled,
    bool leftMiddleBound,
    bool leftButtonHeld,
    bool withinMoveLimit,
    bool bypassActive) noexcept {
    return rockerEnabled && leftMiddleBound && leftButtonHeld &&
           withinMoveLimit && !bypassActive;
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #570: 同触发键下原地滚轮与摇杆无缝连续触发纯策略 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

/// 追踪态下非主触发按键按下的策略裁决结果
enum class TrackingSecondaryButtonDecision : uint8_t {
    CancelAndPassThrough = 0, // 取消追踪并放行（原有默认取消行为）
    StrokeSuffix = 1,         // 已划出方向轨迹 -> 尝试轨迹末端修饰后缀 (如 U+LClick / R+LClick)
    RightHoldRocker = 2,      // 按住右键原地或已进入原地滚轮/摇杆连招 -> 尝试右键摇杆 (RButton+LClick / RButton+MClick)
    SwallowInPlaceCombo = 3   // 已进入原地滚轮/摇杆连招但当前按键非可用摇杆 -> 静默吞噬并保持吞右键菜单
};

/// 追踪态下滚轮事件的策略裁决结果
enum class TrackingWheelDecision : uint8_t {
    PassThrough = 0,          // 忽略并放行（瞬发/停顿取消/无语彩蛋已激活）
    StrokeSuffixOnly = 1,     // 已执行轨迹末端修饰后缀 -> 继续走轨迹后缀
    TryStrokeSuffixFirst = 2, // 已超拖拽阈值且未进入原地连招 -> 先试轨迹后缀，若成有效方向但未命中则放行，否则回落原地滚轮
    InPlaceWheel = 3          // 原地或已进入原地滚轮/摇杆连招 -> 直接走原地滚轮手势
};

/// 判定当前手势追踪会话是否已进入「原地滚轮/摇杆连招模式」：
/// 同一次主触发键按住期间一旦触发过原地滚轮或原地摇杆，且未触发轨迹后缀/瞬发/停顿取消/无语彩蛋，
/// 即锁定为原地连招模式，后续允许滚轮与摇杆任意次数自由交替触发，不受手部自然漂移打断。
inline constexpr bool isInPlaceWheelRockerComboActive(
    bool wheelExecuted,
    bool rockerExecuted,
    bool suffixExecuted,
    bool instantExecuted,
    bool pauseCanceled,
    bool speechlessShown) noexcept {
    return (wheelExecuted || rockerExecuted) &&
           !suffixExecuted && !instantExecuted &&
           !pauseCanceled && !speechlessShown;
}

/// 判定追踪态下的鼠标移动是否应忽略（不再采集轨迹点、不置位画线阈值、不绘制轨迹红线）：
/// 当本会话已触发瞬发/停顿取消/轨迹后缀，或已进入原地滚轮/摇杆连招模式时返回 true。
inline constexpr bool shouldIgnoreTrackingMove(
    bool instantExecuted,
    bool pauseCanceled,
    bool wheelExecuted,
    bool rockerExecuted,
    bool suffixExecuted) noexcept {
    return instantExecuted || pauseCanceled || wheelExecuted || rockerExecuted || suffixExecuted;
}

/// 纯策略判定：按住右键追踪态下触发摇杆前，是否应因位移超出最小手势段阈值而拒绝摇杆。
/// 尚未进入原地连招时保留原有距离护栏；已进入原地滚轮/摇杆连招模式后忽略手部自然漂移。
inline constexpr bool shouldRejectRightHoldRockerByDrift(
    bool inPlaceComboActive,
    bool movedBeyondStrokeThreshold) noexcept {
    return !inPlaceComboActive && movedBeyondStrokeThreshold;
}

/// 纯策略裁决：追踪态下收到非主触发按键按下事件 (LeftDown/MiddleDown/X1Down/X2Down/RightDown) 的路由决策。
inline constexpr TrackingSecondaryButtonDecision decideTrackingSecondaryButtonDown(
    MouseEventType activeTriggerDown,
    MouseEventType incomingButtonDown,
    bool movedBeyondThreshold,
    bool rockerEnabled,
    bool wheelExecuted,
    bool rockerExecuted,
    bool suffixExecuted,
    bool instantExecuted,
    bool pauseCanceled,
    bool speechlessShown) noexcept {
    if (instantExecuted || pauseCanceled || speechlessShown) {
        return TrackingSecondaryButtonDecision::CancelAndPassThrough;
    }
    const bool inPlaceCombo = isInPlaceWheelRockerComboActive(
        wheelExecuted, rockerExecuted, suffixExecuted,
        instantExecuted, pauseCanceled, speechlessShown);
    if (inPlaceCombo) {
        if (activeTriggerDown == MouseEventType::RightDown && rockerEnabled &&
            (incomingButtonDown == MouseEventType::LeftDown || incomingButtonDown == MouseEventType::MiddleDown)) {
            return TrackingSecondaryButtonDecision::RightHoldRocker;
        }
        return TrackingSecondaryButtonDecision::SwallowInPlaceCombo;
    }
    if (movedBeyondThreshold) {
        return TrackingSecondaryButtonDecision::StrokeSuffix;
    }
    if (activeTriggerDown == MouseEventType::RightDown && rockerEnabled && !suffixExecuted &&
        (incomingButtonDown == MouseEventType::LeftDown || incomingButtonDown == MouseEventType::MiddleDown)) {
        return TrackingSecondaryButtonDecision::RightHoldRocker;
    }
    return TrackingSecondaryButtonDecision::CancelAndPassThrough;
}

/// 纯策略裁决：追踪态下收到滚轮事件 (WheelUp/WheelDown) 的路由决策。
inline constexpr TrackingWheelDecision decideTrackingWheelEvent(
    bool movedBeyondThreshold,
    bool wheelExecuted,
    bool rockerExecuted,
    bool suffixExecuted,
    bool instantExecuted,
    bool pauseCanceled,
    bool speechlessShown) noexcept {
    if (instantExecuted || pauseCanceled || speechlessShown) {
        return TrackingWheelDecision::PassThrough;
    }
    if (suffixExecuted) {
        return TrackingWheelDecision::StrokeSuffixOnly;
    }
    if (isInPlaceWheelRockerComboActive(
            wheelExecuted, rockerExecuted, suffixExecuted,
            instantExecuted, pauseCanceled, speechlessShown)) {
        return TrackingWheelDecision::InPlaceWheel;
    }
    return movedBeyondThreshold
        ? TrackingWheelDecision::TryStrokeSuffixFirst
        : TrackingWheelDecision::InPlaceWheel;
}

// ─────────────────────────────────────────────────────────────────────────────
// 轨迹末端修饰键后缀 (Issue #272: [Prefixes+]DirectionTrack+Suffix) 纯策略 (SSOT)
// 支持 7 种后缀：+LClick / +MClick / +RClick / +WheelUp / +WheelDown / +X1Click / +X2Click
// 严格区分无轨迹双键摇杆 (RButton+LClick 等) 与无轨迹滚轮 (WheelUp / TopEdge+WheelUp)
// ─────────────────────────────────────────────────────────────────────────────

namespace StrokeSuffixMask {
    static constexpr uint32_t None      = 0u;
    static constexpr uint32_t LClick    = 1u << 0;
    static constexpr uint32_t MClick    = 1u << 1;
    static constexpr uint32_t RClick    = 1u << 2;
    static constexpr uint32_t WheelUp   = 1u << 3;
    static constexpr uint32_t WheelDown = 1u << 4;
    static constexpr uint32_t X1Click   = 1u << 5;
    static constexpr uint32_t X2Click   = 1u << 6;
    static constexpr uint32_t AnyClick  = LClick | MClick | RClick | X1Click | X2Click;
    static constexpr uint32_t AnyWheel  = WheelUp | WheelDown;
    static constexpr uint32_t All       = AnyClick | AnyWheel;
}

/// 将鼠标事件类型映射为规范轨迹末端后缀编码（不支持的事件返回空串 ""）
inline constexpr const char* strokeSuffixCodeForEvent(MouseEventType type) noexcept {
    switch (type) {
        case MouseEventType::LeftDown:   return "LClick";
        case MouseEventType::MiddleDown: return "MClick";
        case MouseEventType::RightDown:  return "RClick";
        case MouseEventType::WheelUp:    return "WheelUp";
        case MouseEventType::WheelDown:  return "WheelDown";
        case MouseEventType::X1Down:     return "X1Click";
        case MouseEventType::X2Down:     return "X2Click";
        default:                         return "";
    }
}

/// 将鼠标事件类型映射为对应的轨迹末端后缀位掩码
inline constexpr uint32_t strokeSuffixMaskBitForEvent(MouseEventType type) noexcept {
    switch (type) {
        case MouseEventType::LeftDown:   return StrokeSuffixMask::LClick;
        case MouseEventType::MiddleDown: return StrokeSuffixMask::MClick;
        case MouseEventType::RightDown:  return StrokeSuffixMask::RClick;
        case MouseEventType::WheelUp:    return StrokeSuffixMask::WheelUp;
        case MouseEventType::WheelDown:  return StrokeSuffixMask::WheelDown;
        case MouseEventType::X1Down:     return StrokeSuffixMask::X1Click;
        case MouseEventType::X2Down:     return StrokeSuffixMask::X2Click;
        default:                         return StrokeSuffixMask::None;
    }
}

/// 零分配将后缀名称归一化为 7 种规范后缀字面量（大小写不敏感；非法返回空视图）
inline constexpr std::string_view canonicalStrokeSuffixCode(std::string_view raw) noexcept {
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
    if (eqIgnoreCase(raw, "LClick"))    return "LClick";
    if (eqIgnoreCase(raw, "MClick"))    return "MClick";
    if (eqIgnoreCase(raw, "RClick"))    return "RClick";
    if (eqIgnoreCase(raw, "WheelUp"))   return "WheelUp";
    if (eqIgnoreCase(raw, "WheelDown")) return "WheelDown";
    if (eqIgnoreCase(raw, "X1Click"))   return "X1Click";
    if (eqIgnoreCase(raw, "X2Click"))   return "X2Click";
    return {};
}

/// 将后缀名称（大小写不敏感）映射为对应的位掩码
inline constexpr uint32_t strokeSuffixMaskBitForName(std::string_view suffix) noexcept {
    const std::string_view canon = canonicalStrokeSuffixCode(suffix);
    if (canon == "LClick")    return StrokeSuffixMask::LClick;
    if (canon == "MClick")    return StrokeSuffixMask::MClick;
    if (canon == "RClick")    return StrokeSuffixMask::RClick;
    if (canon == "WheelUp")   return StrokeSuffixMask::WheelUp;
    if (canon == "WheelDown") return StrokeSuffixMask::WheelDown;
    if (canon == "X1Click")   return StrokeSuffixMask::X1Click;
    if (canon == "X2Click")   return StrokeSuffixMask::X2Click;
    return StrokeSuffixMask::None;
}

/// 零分配判定给定段是否为合法方向轨迹编码（由 '-' 连接的 1+ 个 8 方向令牌：U/D/L/R/UL/UR/DL/DR）
inline constexpr bool isDirectionTrackSegment(std::string_view seg) noexcept {
    if (seg.empty()) {
        return false;
    }
    auto asciiUpper = [](char c) constexpr noexcept -> char {
        return (c >= 'a' && c <= 'z') ? static_cast<char>(c - 'a' + 'A') : c;
    };
    auto isValidDirToken = [&](std::string_view tok) constexpr noexcept -> bool {
        if (tok.size() == 1) {
            const char c = asciiUpper(tok[0]);
            return c == 'U' || c == 'D' || c == 'L' || c == 'R';
        }
        if (tok.size() == 2) {
            const char c0 = asciiUpper(tok[0]);
            const char c1 = asciiUpper(tok[1]);
            return (c0 == 'U' && (c1 == 'L' || c1 == 'R')) ||
                   (c0 == 'D' && (c1 == 'L' || c1 == 'R')) ||
                   ((c0 == 'L' || c0 == 'R') && (c1 == 'U' || c1 == 'D'));
        }
        return false;
    };

    size_t pos = 0;
    size_t count = 0;
    while (pos <= seg.size()) {
        const size_t dash = seg.find('-', pos);
        const std::string_view tok = (dash == std::string_view::npos)
            ? seg.substr(pos)
            : seg.substr(pos, dash - pos);
        if (!isValidDirToken(tok)) {
            return false;
        }
        ++count;
        if (dash == std::string_view::npos) {
            break;
        }
        pos = dash + 1;
        if (pos == seg.size()) {
            return false; // 拒绝尾随 '-'
        }
    }
    return count > 0;
}

/// 从完整手势编码中提取轨迹末端后缀：
/// 仅当最后一段 '+' 之前紧邻有效方向轨迹段 (U / D-R 等) 且尾部为 7 种合法后缀之一时，
/// 才识别为轨迹末端修饰后缀并返回规范后缀字面量，同时通过 outWithoutSuffix 返回剥离后缀后的编码；
/// 严格区分纯摇杆 (RButton+LClick / LButton+RClick / RButton+MClick) 与纯滚轮 (WheelUp / TopEdge+WheelUp)。
inline constexpr std::string_view extractStrokeSuffixFromCode(
    std::string_view code,
    std::string_view& outWithoutSuffix) noexcept {
    outWithoutSuffix = code;
    const size_t lastPlus = code.rfind('+');
    if (lastPlus == std::string_view::npos || lastPlus == 0 || lastPlus + 1 >= code.size()) {
        return {};
    }
    const std::string_view tail = code.substr(lastPlus + 1);
    const std::string_view canonSuffix = canonicalStrokeSuffixCode(tail);
    if (canonSuffix.empty()) {
        return {};
    }
    const std::string_view head = code.substr(0, lastPlus);
    const size_t prevPlus = head.rfind('+');
    const std::string_view trackSeg = (prevPlus == std::string_view::npos)
        ? head
        : head.substr(prevPlus + 1);
    if (!isDirectionTrackSegment(trackSeg)) {
        return {};
    }
    outWithoutSuffix = head;
    return canonSuffix;
}

/// 纯策略判定：在已划出有效轨迹的追踪状态下，到来的后缀按键/滚轮事件是否允许触发轨迹末端修饰手势。
/// 1. 严禁同键自叠 (如 RightDown 追踪期间绝不触发 +RClick，LeftDown 绝不触发 +LClick 等)；
/// 2. 必须已移动跨过手势段阈值 (hasMovedBeyondThreshold == true)，与无轨迹摇杆/原地滚轮彻底分离；
/// 3. 处于屏幕直录模式 (inScreenRecord == true) 或已绑定对应后缀位掩码时返回 true。
inline constexpr bool canTriggerStrokeSuffix(
    uint32_t boundSuffixMask,
    MouseEventType activeTriggerDown,
    MouseEventType incomingDown,
    bool hasMovedBeyondThreshold,
    bool inScreenRecord) noexcept {
    if (!hasMovedBeyondThreshold) {
        return false;
    }
    if (activeTriggerDown == MouseEventType::Move) {
        return false;
    }
    if (incomingDown == activeTriggerDown) {
        return false;
    }
    const uint32_t bit = strokeSuffixMaskBitForEvent(incomingDown);
    if (bit == StrokeSuffixMask::None) {
        return false;
    }
    return inScreenRecord || ((boundSuffixMask & bit) != 0);
}

/// 轨迹 HUD 提示胶囊显示位置策略
enum class GestureHudPosition : uint8_t {
    Bottom = 0,
    Center = 1,
    Cursor = 2
};

inline GestureHudPosition parseGestureHudPosition(std::string_view value) noexcept {
    if (value == "center") return GestureHudPosition::Center;
    if (value == "cursor") return GestureHudPosition::Cursor;
    return GestureHudPosition::Bottom;
}

inline const char* gestureHudPositionToString(GestureHudPosition pos) noexcept {
    switch (pos) {
        case GestureHudPosition::Center: return "center";
        case GestureHudPosition::Cursor: return "cursor";
        case GestureHudPosition::Bottom:
        default:                         return "bottom";
    }
}

inline bool isValidHudPositionString(std::string_view value) noexcept {
    return value == "bottom" || value == "center" || value == "cursor";
}

/// 纯几何计算：按 hudPosition 计算 HUD 提示胶囊中心坐标，并严格夹紧在显示器工作区安全边界内绝不出屏
inline POINT computeGestureHudCenter(
    GestureHudPosition position,
    const RECT& workArea,
    POINT cursorPt,
    int boxW,
    int boxH,
    float dpiScale = 1.0f) noexcept {
    const float safeScale = (std::isfinite(dpiScale) && dpiScale > 0.0f) ? dpiScale : 1.0f;
    const int workH = (std::max)(1, static_cast<int>(workArea.bottom - workArea.top));
    const int safeW = (std::max)(1, boxW);
    const int safeH = (std::max)(1, boxH);
    const int margin = (std::max)(8, static_cast<int>(std::lround(16.0f * safeScale)));

    int cx = (workArea.left + workArea.right) / 2;
    int cy = workArea.top + static_cast<int>(static_cast<float>(workH) * 0.82f);

    if (position == GestureHudPosition::Center) {
        cx = (workArea.left + workArea.right) / 2;
        cy = (workArea.top + workArea.bottom) / 2;
    } else if (position == GestureHudPosition::Cursor) {
        const int offsetX = static_cast<int>(std::lround(24.0f * safeScale));
        const int offsetY = static_cast<int>(std::lround(28.0f * safeScale));
        cx = cursorPt.x + offsetX + safeW / 2;
        cy = cursorPt.y + offsetY + safeH / 2;
        if (cx + safeW / 2 > workArea.right - margin) {
            cx = cursorPt.x - offsetX - safeW / 2;
        }
        if (cy + safeH / 2 > workArea.bottom - margin) {
            cy = cursorPt.y - offsetY - safeH / 2;
        }
    }

    const int minCx = workArea.left + margin + safeW / 2;
    const int maxCx = workArea.right - margin - safeW / 2;
    const int minCy = workArea.top + margin + safeH / 2;
    const int maxCy = workArea.bottom - margin - safeH / 2;

    if (minCx <= maxCx) {
        cx = std::clamp(cx, minCx, maxCx);
    } else {
        cx = (workArea.left + workArea.right) / 2;
    }
    if (minCy <= maxCy) {
        cy = std::clamp(cy, minCy, maxCy);
    } else {
        cy = (workArea.top + workArea.bottom) / 2;
    }
    return POINT{cx, cy};
}

/// 判断鼠标事件是否为五键之一的按下事件
inline constexpr bool isMouseButtonDownEvent(MouseEventType type) noexcept {
    return type == MouseEventType::LeftDown || type == MouseEventType::MiddleDown ||
           type == MouseEventType::RightDown || type == MouseEventType::X1Down ||
           type == MouseEventType::X2Down;
}

/// 判断两点间欧氏位移是否已达到或超过阈值距离
inline bool hasMovedBeyondDistance(POINT start, POINT cur, double minDistPx) noexcept {
    const int64_t dx = static_cast<int64_t>(cur.x) - static_cast<int64_t>(start.x);
    const int64_t dy = static_cast<int64_t>(cur.y) - static_cast<int64_t>(start.y);
    return static_cast<double>(dx * dx + dy * dy) >= minDistPx * minDistPx;
}

/// 将轨迹末端后缀规范名格式化为中/英文人类可读展示文本（零 Emoji）
inline const char* strokeSuffixDisplayLabel(std::string_view suffix, bool zh) noexcept {
    if (suffix == "LClick")    return zh ? "左键" : "Left Click";
    if (suffix == "MClick")    return zh ? "中键" : "Middle Click";
    if (suffix == "RClick")    return zh ? "右键" : "Right Click";
    if (suffix == "WheelUp")   return zh ? "滚轮上" : "Wheel Up";
    if (suffix == "WheelDown") return zh ? "滚轮下" : "Wheel Down";
    if (suffix == "X1Click")   return zh ? "侧键X1" : "X1 Click";
    if (suffix == "X2Click")   return zh ? "侧键X2" : "X2 Click";
    return "";
}

/// 轨迹末端修饰键配对抬起吞噬位（与 5 个鼠标物理按键一一对应）
inline constexpr uint8_t suffixSwallowBitForDown(MouseEventType type) noexcept {
    switch (type) {
        case MouseEventType::RightDown:  return 1u << 0;
        case MouseEventType::MiddleDown: return 1u << 1;
        case MouseEventType::X1Down:     return 1u << 2;
        case MouseEventType::X2Down:     return 1u << 3;
        case MouseEventType::LeftDown:   return 1u << 4;
        default:                         return 0;
    }
}

inline constexpr uint8_t suffixSwallowBitForUp(MouseEventType type) noexcept {
    switch (type) {
        case MouseEventType::RightUp:  return 1u << 0;
        case MouseEventType::MiddleUp: return 1u << 1;
        case MouseEventType::X1Up:     return 1u << 2;
        case MouseEventType::X2Up:     return 1u << 3;
        case MouseEventType::LeftUp:   return 1u << 4;
        default:                       return 0;
    }
}

inline constexpr const char* screenEdgeToString(ScreenEdgeZone edge) noexcept {
    switch (edge) {
        case ScreenEdgeZone::Top:    return "top";
        case ScreenEdgeZone::Bottom: return "bottom";
        case ScreenEdgeZone::Left:   return "left";
        case ScreenEdgeZone::Right:  return "right";
        default:                     return "none";
    }
}

inline constexpr const char* triggerDownToString(MouseEventType triggerDown) noexcept {
    switch (triggerDown) {
        case MouseEventType::MiddleDown: return "middle";
        case MouseEventType::X1Down:     return "x1";
        case MouseEventType::X2Down:     return "x2";
        case MouseEventType::LeftDown:   return "left";
        default:                         return "right";
    }
}

inline constexpr uint32_t edgeWheelMaskForZone(ScreenEdgeZone edgeZone) noexcept {
    switch (edgeZone) {
        case ScreenEdgeZone::Top:    return GestureTriggerMask::EdgeTopWheel;
        case ScreenEdgeZone::Bottom: return GestureTriggerMask::EdgeBottomWheel;
        case ScreenEdgeZone::Left:   return GestureTriggerMask::EdgeLeftWheel;
        case ScreenEdgeZone::Right:  return GestureTriggerMask::EdgeRightWheel;
        default:                     return GestureTriggerMask::None;
    }
}

inline bool isScreenRecordTriggerDown(const MouseEvent& event, uint32_t mask) noexcept {
    switch (event.type) {
        case MouseEventType::RightDown:
        case MouseEventType::MiddleDown:
        case MouseEventType::X1Down:
        case MouseEventType::X2Down: {
            const uint32_t btnBit = (event.type == MouseEventType::RightDown) ? GestureTriggerMask::Right
                : (event.type == MouseEventType::MiddleDown) ? GestureTriggerMask::Middle
                : (event.type == MouseEventType::X1Down) ? GestureTriggerMask::X1
                : GestureTriggerMask::X2;
            return ((mask & btnBit) != 0) ||
                   (event.edgeZone != ScreenEdgeZone::None &&
                    isEdgeTriggerAllowedForButton(event.type, mask, event.edgeZone));
        }
        case MouseEventType::LeftDown:
            if (event.modifiers == 0 && event.edgeZone == ScreenEdgeZone::None) return false;
            if (event.edgeZone != ScreenEdgeZone::None) {
                return isLeftButtonGestureAllowed(event.edgeZone, event.modifiers, mask);
            }
            return (mask & GestureTriggerMask::Left) != 0;
        default:
            return false;
    }
}

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_GESTUREINPUTPOLICY_H
