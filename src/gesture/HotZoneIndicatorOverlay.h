#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotZoneIndicatorOverlay — 屏幕触发角/贴边无焦点微光承接指示浮层 (Issue #359)
//
// 核心特性：
//   1. 严格局部微型包围盒（贴边 ~220×6 DIP / 贴角 ~14×14 DIP），绝不触发 Focus Assist
//   2. WS_EX_NOACTIVATE + WS_EX_TOOLWINDOW + WS_EX_TOPMOST + WS_EX_LAYERED + WS_EX_TRANSPARENT
//      且拦截 WM_MOUSEACTIVATE -> MA_NOACTIVATE，100% 不抢焦、不破坏底层全屏窗口层叠
//   3. 纯 Premultiplied ARGB32 SDF 抗锯齿渲染（0 GPU 显存驻留、0.03ms 极速重绘）
//   4. 跟随系统全局动态主题强调色，并在触发动作时提供 150ms 瞬态柔光脉冲反馈
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_HOTZONE_INDICATOR_OVERLAY_H
#define TOOLS3000_GESTURE_HOTZONE_INDICATOR_OVERLAY_H

#include "gesture/HotCornerTypes.h"

#include <windows.h>
#include <atomic>
#include <mutex>
#include <thread>

namespace tools3000::gesture {

class HotZoneIndicatorOverlay {
public:
    static constexpr const wchar_t* kWindowClassName = L"Tools3000_HotZoneIndicator";

    static HotZoneIndicatorOverlay& instance();

    /// 显示或更新热区无焦点微光承接条/角落微方框（非阻塞，投递至轻量专用 UI 线程）
    void showAt(HotZone zone, const RECT& physRect, double dpiScale);

    /// 触发动作瞬态柔光确认脉冲（150ms 后自动回到常规态）
    void pulseTrigger();

    /// 隐藏指示浮层（非阻塞）
    void hide();

    /// 主题变更后刷新缓存强调色
    void reloadThemeColors();

    /// 销毁窗口并安全退出轻量线程（在 HotCornerEngine::stop 时调用）
    void shutdown();

    bool isVisible() const noexcept { return m_visible.load(std::memory_order_acquire); }
    HWND hwndForTesting() const noexcept { return m_hwnd.load(std::memory_order_acquire); }

private:
    HotZoneIndicatorOverlay() = default;
    ~HotZoneIndicatorOverlay();
    HotZoneIndicatorOverlay(const HotZoneIndicatorOverlay&) = delete;
    HotZoneIndicatorOverlay& operator=(const HotZoneIndicatorOverlay&) = delete;

    void ensureThreadStarted();
    void uiThreadMain(HANDLE readyEvent);
    void applyDesiredStateOnUiThread();
    void renderLayeredSurface(HWND hwnd, HotZone zone, int width, int height, double dpiScale, bool pulsed);

    static LRESULT CALLBACK windowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    struct DesiredState {
        bool visible = false;
        HotZone zone = HotZone::None;
        RECT rect{0, 0, 0, 0};
        double dpiScale = 1.0;
        bool pulsed = false;
        uint64_t generation = 0;
    };

    mutable std::mutex m_mutex;
    DesiredState m_desired{};
    DesiredState m_applied{};

    std::atomic<bool> m_visible{false};
    std::atomic<bool> m_threadRunning{false};
    std::atomic<DWORD> m_uiThreadId{0};
    std::atomic<HWND> m_hwnd{nullptr};
    std::atomic<bool> m_themeDirty{true};
    std::jthread m_uiThread;

    float m_accentR = 0.23f;
    float m_accentG = 0.51f;
    float m_accentB = 0.96f;
    bool m_isDarkTheme = true;
};

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_HOTZONE_INDICATOR_OVERLAY_H
