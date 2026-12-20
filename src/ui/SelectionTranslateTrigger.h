#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SelectionTranslateTrigger.h — 划词自动小图标浮标 & 三连空格就地翻译触发器
//
// 纯头文件模块 (Header-Only, 零 CMakeLists.txt 变更, DIP 回调零耦合):
//   1. 默认双开关均关闭（selectionIconEnabled=false, tripleSpaceTranslateEnabled=false），
//      关闭时钩子热路径单次 relaxed 原子读即返回，0 窗口 0 锁 0 额外负载；
//   2. 划词自动浮标：左键拖拽 >14px 松手或双击选词松手，避让全屏与黑名单进程，
//      光标右下方 12px 弹出 28x28 DIP 玻璃拟态无焦点小翻译图标浮窗，
//      2.8s 无悬停自动平滑淡出销毁，点击即触发 onSelectionIconClicked 回调；
//   3. 三连空格触发：无修饰键连续 3 次 VK_SPACE 总跨度 <=650ms（过滤长按自动重复与
//      任意非空格键打断），避让全屏与黑名单进程后触发 onTripleSpaceTriggered 回调。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_SELECTIONTRANSLATETRIGGER_H
#define TOOLS3000_UI_SELECTIONTRANSLATETRIGGER_H

#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <windows.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cctype>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>

namespace tools3000::ui {

class SelectionTranslateTrigger final {
public:
    static constexpr int kIconSizeDip = 28;
    static constexpr int kIconOffsetDip = 12;
    static constexpr int kDragThresholdPx = 14;
    static constexpr UINT kAutoHideDelayMs = 2800u;
    static constexpr UINT kFadeIntervalMs = 20u;
    static constexpr uint32_t kDefaultTripleSpaceMaxSpanMs = 650u;

    static inline SelectionTranslateTrigger& instance() {
        static SelectionTranslateTrigger inst;
        return inst;
    }

    SelectionTranslateTrigger() = default;
    ~SelectionTranslateTrigger() {
        shutdown();
    }

    SelectionTranslateTrigger(const SelectionTranslateTrigger&) = delete;
    SelectionTranslateTrigger& operator=(const SelectionTranslateTrigger&) = delete;

    // ── 纯策略静态方法（100% 离线可单测） ─────────────────────────────────────

    /// 大小写无关匹配进程名是否在黑名单 CSV 中（兼容带路径及是否带 .exe 后缀）
    static inline bool isProcessBlacklisted(
        std::string_view processExeName,
        std::string_view blacklistCsv) noexcept {
        const auto extractFileLower = [](std::string_view raw) -> std::string {
            size_t s = 0;
            while (s < raw.size() && std::isspace(static_cast<unsigned char>(raw[s]))) ++s;
            size_t e = raw.size();
            while (e > s && std::isspace(static_cast<unsigned char>(raw[e - 1]))) --e;
            std::string_view trimmed = raw.substr(s, e - s);
            const size_t slash = trimmed.find_last_of("\\/");
            if (slash != std::string_view::npos) {
                trimmed = trimmed.substr(slash + 1u);
            }
            std::string out(trimmed);
            std::transform(out.begin(), out.end(), out.begin(), [](unsigned char c) {
                return static_cast<char>(std::tolower(c));
            });
            return out;
        };
        const auto stripExeSuffix = [](std::string_view lowerName) noexcept -> std::string_view {
            if (lowerName.size() > 4u &&
                lowerName.substr(lowerName.size() - 4u) == ".exe") {
                return lowerName.substr(0, lowerName.size() - 4u);
            }
            return lowerName;
        };

        const std::string procLower = extractFileLower(processExeName);
        if (procLower.empty() || blacklistCsv.empty()) return false;
        const std::string_view procStem = stripExeSuffix(procLower);

        size_t pos = 0;
        while (pos <= blacklistCsv.size()) {
            const size_t delim = blacklistCsv.find_first_of(",;\r\n", pos);
            const std::string_view token = (delim == std::string_view::npos)
                ? blacklistCsv.substr(pos)
                : blacklistCsv.substr(pos, delim - pos);
            const std::string itemLower = extractFileLower(token);
            if (!itemLower.empty()) {
                if (itemLower == procLower || stripExeSuffix(itemLower) == procStem) {
                    return true;
                }
            }
            if (delim == std::string_view::npos) break;
            pos = delim + 1u;
        }
        return false;
    }

    /// 校验连续 3 次空格时间戳是否构成有效三连空格（单调非减且总跨度 <= maxSpanMs）
    static inline bool isTripleSpaceDetected(
        const std::array<uint64_t, 3>& timestampsMs,
        uint32_t maxSpanMs = kDefaultTripleSpaceMaxSpanMs) noexcept {
        if (timestampsMs[0] == 0u) return false;
        if (timestampsMs[1] < timestampsMs[0] || timestampsMs[2] < timestampsMs[1]) {
            return false;
        }
        return (timestampsMs[2] - timestampsMs[0]) <= static_cast<uint64_t>(maxSpanMs);
    }

    // ── 运行期配置与回调注册 ─────────────────────────────────────────────────

    inline void configure(
        bool selectionIconEnabled,
        const std::string& blacklistCsv,
        bool tripleSpaceEnabled) {
        m_selectionIconEnabled.store(selectionIconEnabled, std::memory_order_release);
        m_tripleSpaceEnabled.store(tripleSpaceEnabled, std::memory_order_release);
        {
            std::lock_guard<std::mutex> lock(m_cfgMutex);
            m_blacklistCsv = blacklistCsv;
        }
        if (!selectionIconEnabled) {
            hideIcon();
        }
        if (!tripleSpaceEnabled) {
            std::lock_guard<std::mutex> lock(m_keyMutex);
            m_spaceCount = 0;
            m_spaceCurrentlyDown = false;
        }
        if (!m_shuttingDown.load(std::memory_order_acquire)) {
            tools3000::core::MainThreadDispatcher::instance().post([this]() {
                syncGlobalHooksOnUiThread();
            });
        }
    }

    inline void setOnSelectionIconClicked(std::function<void(POINT anchorPt, HWND sourceHwnd)> cb) {
        std::lock_guard<std::mutex> lock(m_cbMutex);
        m_onSelectionIconClicked = std::move(cb);
    }

    inline void setOnTripleSpaceTriggered(std::function<void(POINT anchorPt, HWND sourceHwnd)> cb) {
        std::lock_guard<std::mutex> lock(m_cbMutex);
        m_onTripleSpaceTriggered = std::move(cb);
    }

    // ── 全局鼠标与键盘事件接入（钩子热路径零阻塞） ────────────────────────────

    inline void onGlobalMouseEvent(UINT msg, POINT pt) {
        if (!m_selectionIconEnabled.load(std::memory_order_relaxed) ||
            m_shuttingDown.load(std::memory_order_relaxed)) {
            return;
        }

        if (msg == WM_LBUTTONDOWN) {
            // 若点击落在小翻译图标自身窗口上，交给浮窗自身处理点击事件，不提前隐藏
            if (isPointInsideIconWindow(pt)) {
                m_lbtnDown.store(false, std::memory_order_relaxed);
                return;
            }
            if (m_iconVisible.load(std::memory_order_relaxed)) {
                hideIcon();
            }
            const uint64_t now = GetTickCount64();
            const LONG prevUpX = m_lastLbtnUpX.load(std::memory_order_relaxed);
            const LONG prevUpY = m_lastLbtnUpY.load(std::memory_order_relaxed);
            const uint64_t prevUpTick = m_lastLbtnUpTick.load(std::memory_order_relaxed);
            const uint32_t dblMs = (std::min)(static_cast<uint32_t>(GetDoubleClickTime()), 600u);
            const bool isDoubleClick =
                (prevUpTick > 0u) &&
                (now >= prevUpTick) &&
                ((now - prevUpTick) <= dblMs) &&
                (std::abs(pt.x - prevUpX) <= 6) &&
                (std::abs(pt.y - prevUpY) <= 6);

            m_lbtnDownX.store(pt.x, std::memory_order_relaxed);
            m_lbtnDownY.store(pt.y, std::memory_order_relaxed);
            m_isDoubleClickDrag.store(isDoubleClick, std::memory_order_relaxed);
            m_lbtnDown.store(true, std::memory_order_relaxed);
            return;
        }

        if (msg == WM_LBUTTONUP) {
            if (!m_lbtnDown.exchange(false, std::memory_order_relaxed)) {
                return;
            }
            const LONG downX = m_lbtnDownX.load(std::memory_order_relaxed);
            const LONG downY = m_lbtnDownY.load(std::memory_order_relaxed);
            const bool isDbl = m_isDoubleClickDrag.exchange(false, std::memory_order_relaxed);
            const uint64_t now = GetTickCount64();

            m_lastLbtnUpX.store(pt.x, std::memory_order_relaxed);
            m_lastLbtnUpY.store(pt.y, std::memory_order_relaxed);
            m_lastLbtnUpTick.store(now, std::memory_order_relaxed);

            const int64_t dx = static_cast<int64_t>(pt.x) - static_cast<int64_t>(downX);
            const int64_t dy = static_cast<int64_t>(pt.y) - static_cast<int64_t>(downY);
            const bool draggedFarEnough =
                (dx * dx + dy * dy) > (static_cast<int64_t>(kDragThresholdPx) * kDragThresholdPx);

            if (!draggedFarEnough && !isDbl) {
                return;
            }

            // 严禁在 WH_MOUSE_LL 热路径做进程查询或窗口创建，立即投递到主线程评估
            const uint64_t seq = m_showSeq.fetch_add(1u, std::memory_order_acq_rel) + 1u;
            tools3000::core::MainThreadDispatcher::instance().post([this, pt, seq]() {
                maybeShowSelectionIconOnUiThread(pt, seq);
            });
            return;
        }

        if (msg == WM_RBUTTONDOWN || msg == WM_MBUTTONDOWN || msg == WM_MOUSEWHEEL) {
            if (m_iconVisible.load(std::memory_order_relaxed)) {
                hideIcon();
            }
        }
    }

    inline void onGlobalKeyEvent(DWORD vkCode, bool isKeyDown, bool hasModifier) {
        if (m_shuttingDown.load(std::memory_order_relaxed)) {
            return;
        }

        if (isKeyDown && m_iconVisible.load(std::memory_order_relaxed)) {
            // 用户开始打字或按 Esc，轻柔收起划词浮标避免遮挡输入
            if (vkCode == VK_ESCAPE ||
                (vkCode != VK_CONTROL && vkCode != VK_LCONTROL && vkCode != VK_RCONTROL &&
                 vkCode != VK_SHIFT && vkCode != VK_LSHIFT && vkCode != VK_RSHIFT &&
                 vkCode != VK_MENU && vkCode != VK_LMENU && vkCode != VK_RMENU)) {
                hideIcon();
            }
        }

        if (!m_tripleSpaceEnabled.load(std::memory_order_relaxed)) {
            return;
        }

        bool triggerNow = false;
        {
            std::lock_guard<std::mutex> lock(m_keyMutex);
            if (!isKeyDown) {
                if (vkCode == VK_SPACE) {
                    m_spaceCurrentlyDown = false;
                }
                return;
            }

            if (hasModifier || vkCode != VK_SPACE) {
                m_spaceCount = 0;
                m_spaceCurrentlyDown = false;
                return;
            }

            // 过滤按住空格不放产生的硬件自动重复 keydown，仅计真实分立敲击
            if (m_spaceCurrentlyDown) {
                return;
            }
            m_spaceCurrentlyDown = true;

            const uint64_t now = GetTickCount64();
            if (m_lastTripleTriggerTick > 0u && now >= m_lastTripleTriggerTick &&
                (now - m_lastTripleTriggerTick) < 400u) {
                m_spaceCount = 0;
                return;
            }

            if (m_spaceCount < 3u) {
                m_spaceTimes[m_spaceCount++] = now;
            } else {
                m_spaceTimes[0] = m_spaceTimes[1];
                m_spaceTimes[1] = m_spaceTimes[2];
                m_spaceTimes[2] = now;
            }

            if (m_spaceCount == 3u && isTripleSpaceDetected(m_spaceTimes, kDefaultTripleSpaceMaxSpanMs)) {
                triggerNow = true;
                m_spaceCount = 0;
                m_lastTripleTriggerTick = now;
            }
        }

        if (triggerNow) {
            tools3000::core::MainThreadDispatcher::instance().post([this]() {
                maybeTriggerTripleSpaceOnUiThread();
            });
        }
    }

    inline void hideIcon() {
        m_showSeq.fetch_add(1u, std::memory_order_acq_rel);
        if (!m_iconVisible.load(std::memory_order_acquire) &&
            m_iconHwnd.load(std::memory_order_acquire) == nullptr) {
            return;
        }
        tools3000::core::MainThreadDispatcher::instance().post([this]() {
            destroyIconWindowOnUiThread();
        });
    }

    inline void shutdown() {
        m_shuttingDown.store(true, std::memory_order_release);
        m_selectionIconEnabled.store(false, std::memory_order_release);
        m_tripleSpaceEnabled.store(false, std::memory_order_release);
        {
            std::lock_guard<std::mutex> lock(m_cbMutex);
            m_onSelectionIconClicked = nullptr;
            m_onTripleSpaceTriggered = nullptr;
        }
        if (m_mouseHook || m_keyboardHook) {
            uninstallGlobalHooksOnUiThread();
        }
        if (m_iconHwnd.load(std::memory_order_acquire) || m_helperOwnerHwnd) {
            const DWORD uiTid = m_uiThreadId.load(std::memory_order_acquire);
            if (uiTid != 0 && uiTid == GetCurrentThreadId()) {
                destroyIconWindowOnUiThread();
                if (m_helperOwnerHwnd && IsWindow(m_helperOwnerHwnd)) {
                    DestroyWindow(m_helperOwnerHwnd);
                }
                m_helperOwnerHwnd = nullptr;
            } else {
                tools3000::core::MainThreadDispatcher::instance().post([this]() {
                    destroyIconWindowOnUiThread();
                    if (m_helperOwnerHwnd && IsWindow(m_helperOwnerHwnd)) {
                        DestroyWindow(m_helperOwnerHwnd);
                    }
                    m_helperOwnerHwnd = nullptr;
                });
            }
        }
    }

private:
    static constexpr const wchar_t* kIconClassName = L"Tools3000_SelectionTranslateBadge";
    static constexpr UINT_PTR kTimerAutoHide = 0x53A1;
    static constexpr UINT_PTR kTimerFadeOut = 0x53A2;

    inline bool isPointInsideIconWindow(POINT pt) const noexcept {
        HWND hwnd = m_iconHwnd.load(std::memory_order_acquire);
        if (!hwnd || !IsWindow(hwnd) || !IsWindowVisible(hwnd)) return false;
        RECT rc{};
        if (!GetWindowRect(hwnd, &rc)) return false;
        return PtInRect(&rc, pt) != FALSE;
    }

    inline bool shouldSuppressForWindow(HWND fgHwnd) const {
        if (!fgHwnd || !IsWindow(fgHwnd)) return true;
        if (tools3000::core::WinUtils::isDesktopWindow(fgHwnd) ||
            tools3000::core::WinUtils::isTaskbarWindow(fgHwnd)) {
            return true;
        }
        DWORD pid = 0;
        GetWindowThreadProcessId(fgHwnd, &pid);
        if (pid == 0 || pid == GetCurrentProcessId()) {
            return true;
        }
        if (tools3000::core::WinUtils::isWindowFullscreen(fgHwnd) ||
            tools3000::core::WinUtils::shouldBypassOverlaysForWindow(fgHwnd) ||
            tools3000::core::WinUtils::isWindowGloballyExcluded(fgHwnd)) {
            return true;
        }
        std::string blacklist;
        {
            std::lock_guard<std::mutex> lock(m_cfgMutex);
            blacklist = m_blacklistCsv;
        }
        if (!blacklist.empty()) {
            const std::string procName = tools3000::core::WinUtils::getProcessNameFromWindow(fgHwnd);
            if (!procName.empty() && isProcessBlacklisted(procName, blacklist)) {
                return true;
            }
        }
        return false;
    }

    inline void maybeTriggerTripleSpaceOnUiThread() {
        if (m_shuttingDown.load(std::memory_order_acquire) ||
            !m_tripleSpaceEnabled.load(std::memory_order_acquire)) {
            return;
        }
        HWND fg = GetForegroundWindow();
        if (shouldSuppressForWindow(fg)) {
            return;
        }
        POINT pt{};
        GetCursorPos(&pt);

        std::function<void(POINT, HWND)> cb;
        {
            std::lock_guard<std::mutex> lock(m_cbMutex);
            cb = m_onTripleSpaceTriggered;
        }
        if (cb) {
            LOG_INFO("SelectionTranslateTrigger: triple-space translate triggered");
            cb(pt, fg);
        }
    }

    inline void maybeShowSelectionIconOnUiThread(POINT pt, uint64_t seq) {
        if (m_shuttingDown.load(std::memory_order_acquire) ||
            !m_selectionIconEnabled.load(std::memory_order_acquire)) {
            return;
        }
        if (seq != m_showSeq.load(std::memory_order_acquire)) {
            return;
        }
        HWND fg = GetForegroundWindow();
        if (shouldSuppressForWindow(fg)) {
            return;
        }

        m_uiThreadId.store(GetCurrentThreadId(), std::memory_order_release);
        HINSTANCE hInst = GetModuleHandleW(nullptr);
        if (!m_classRegistered) {
            WNDCLASSEXW wc{};
            wc.cbSize = sizeof(wc);
            wc.lpfnWndProc = iconWndProc;
            wc.hInstance = hInst;
            wc.hCursor = LoadCursor(nullptr, IDC_HAND);
            wc.lpszClassName = kIconClassName;
            RegisterClassExW(&wc);
            m_classRegistered = true;
        }
        if (!m_helperOwnerHwnd || !IsWindow(m_helperOwnerHwnd)) {
            m_helperOwnerHwnd = tools3000::core::WinUtils::createOverlayHelperOwner(
                hInst, L"Tools3000_SelectionTriggerOwner");
        }

        HMONITOR mon = tools3000::core::dpi::monitorAtPoint(pt);
        const float scale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
        const RECT work = tools3000::core::dpi::workArea(mon);
        const int sizePx = tools3000::core::dpi::scaleMetric(kIconSizeDip, scale);
        const int offsetPx = tools3000::core::dpi::scaleMetric(kIconOffsetDip, scale);

        int x = pt.x + offsetPx;
        int y = pt.y + offsetPx;
        if (x + sizePx + 8 > work.right) x = pt.x - sizePx - offsetPx;
        if (y + sizePx + 8 > work.bottom) y = pt.y - sizePx - offsetPx;
        x = std::clamp(x, static_cast<int>(work.left) + 6, (std::max)(static_cast<int>(work.left) + 6, static_cast<int>(work.right) - sizePx - 6));
        y = std::clamp(y, static_cast<int>(work.top) + 6, (std::max)(static_cast<int>(work.top) + 6, static_cast<int>(work.bottom) - sizePx - 6));

        HWND hwnd = m_iconHwnd.load(std::memory_order_acquire);
        if (!hwnd || !IsWindow(hwnd)) {
            hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                kIconClassName,
                L"",
                WS_POPUP,
                x, y, sizePx, sizePx,
                m_helperOwnerHwnd,
                nullptr,
                hInst,
                this);
            if (!hwnd) return;
            SetPropW(hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
            tools3000::core::WinUtils::allowWindowCapture(hwnd);
            m_iconHwnd.store(hwnd, std::memory_order_release);
        }

        m_anchorPt = pt;
        m_sourceHwnd = fg;
        m_hovered = false;
        m_trackingLeave = false;
        m_fadingOut = false;
        m_currentAlpha = 255;
        m_currentSizePx = sizePx;

        KillTimer(hwnd, kTimerFadeOut);
        SetWindowPos(
            hwnd, HWND_TOPMOST, x, y, sizePx, sizePx,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
        paintIconLayered(hwnd, sizePx, m_hovered, m_currentAlpha);
        m_iconVisible.store(true, std::memory_order_release);
        SetTimer(hwnd, kTimerAutoHide, kAutoHideDelayMs, nullptr);
    }

    inline void destroyIconWindowOnUiThread() {
        m_iconVisible.store(false, std::memory_order_release);
        m_hovered = false;
        m_trackingLeave = false;
        m_fadingOut = false;
        HWND hwnd = m_iconHwnd.exchange(nullptr, std::memory_order_acq_rel);
        if (hwnd && IsWindow(hwnd)) {
            KillTimer(hwnd, kTimerAutoHide);
            KillTimer(hwnd, kTimerFadeOut);
            DestroyWindow(hwnd);
        }
    }

    static inline float distPointToSegment(float px, float py, float ax, float ay, float bx, float by) noexcept {
        const float vx = bx - ax;
        const float vy = by - ay;
        const float wx = px - ax;
        const float wy = py - ay;
        const float lenSq = vx * vx + vy * vy;
        const float t = (lenSq > 1e-6f) ? std::clamp((wx * vx + wy * vy) / lenSq, 0.0f, 1.0f) : 0.0f;
        const float dx = px - (ax + t * vx);
        const float dy = py - (ay + t * vy);
        return std::sqrt(dx * dx + dy * dy);
    }

    static inline void paintIconLayered(HWND hwnd, int sizePx, bool hovered, BYTE masterAlpha) {
        if (!hwnd || !IsWindow(hwnd) || sizePx < 16) return;

        BITMAPINFO bmi{};
        bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi.bmiHeader.biWidth = sizePx;
        bmi.bmiHeader.biHeight = -sizePx;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        void* bits = nullptr;
        HDC screenDc = GetDC(nullptr);
        HDC memDc = CreateCompatibleDC(screenDc);
        HBITMAP dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
        if (!dib || !bits) {
            if (dib) DeleteObject(dib);
            if (memDc) DeleteDC(memDc);
            if (screenDc) ReleaseDC(nullptr, screenDc);
            return;
        }

        std::memset(bits, 0, static_cast<size_t>(sizePx) * static_cast<size_t>(sizePx) * 4u);
        const bool dark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
        const auto accent = tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();

        const float s = static_cast<float>(sizePx);
        const float half = s * 0.5f;
        const float radius = s * 0.28f;
        const float inset = 1.2f;
        const float boxHalf = half - inset;

        // 归一化矢量「A / 译」几何折线段集合（零 Emoji，高 DPI 矢量清晰锐利）
        struct Seg { float x0, y0, x1, y1; };
        const std::array<Seg, 7> glyphSegs = {{
            // 左侧 "A" 字形
            {0.23f * s, 0.72f * s, 0.36f * s, 0.28f * s},
            {0.36f * s, 0.28f * s, 0.49f * s, 0.72f * s},
            {0.28f * s, 0.56f * s, 0.44f * s, 0.56f * s},
            // 右侧简洁翻译横竖符 ("文" 抽象几何)
            {0.56f * s, 0.36f * s, 0.78f * s, 0.36f * s},
            {0.67f * s, 0.26f * s, 0.67f * s, 0.36f * s},
            {0.74f * s, 0.37f * s, 0.58f * s, 0.71f * s},
            {0.60f * s, 0.45f * s, 0.77f * s, 0.71f * s},
        }};
        const float strokeHalfW = (std::max)(0.85f, s * 0.042f);

        auto* px = static_cast<uint8_t*>(bits);
        for (int y = 0; y < sizePx; ++y) {
            for (int x = 0; x < sizePx; ++x) {
                const float fx = static_cast<float>(x) + 0.5f;
                const float fy = static_cast<float>(y) + 0.5f;

                // 圆角矩形 SDF
                const float qx = std::abs(fx - half) - (boxHalf - radius);
                const float qy = std::abs(fy - half) - (boxHalf - radius);
                const float sdf =
                    std::sqrt((std::max)(qx, 0.0f) * (std::max)(qx, 0.0f) +
                              (std::max)(qy, 0.0f) * (std::max)(qy, 0.0f)) +
                    (std::min)((std::max)(qx, qy), 0.0f) - radius;

                if (sdf > 1.0f) continue;

                const float fillCov = std::clamp(0.5f - sdf, 0.0f, 1.0f);
                const float borderCov = std::clamp(1.15f - std::abs(sdf + 0.55f), 0.0f, 1.0f);

                float r = hovered
                    ? accent.r
                    : (dark ? 26.0f / 255.0f : 252.0f / 255.0f);
                float g = hovered
                    ? accent.g
                    : (dark ? 30.0f / 255.0f : 253.0f / 255.0f);
                float b = hovered
                    ? accent.b
                    : (dark ? 41.0f / 255.0f : 255.0f / 255.0f);
                float a = fillCov * (hovered ? 0.98f : (dark ? 0.93f : 0.96f));

                // 精致边框
                if (borderCov > 0.0f) {
                    const float br = hovered ? 1.0f : accent.r;
                    const float bg = hovered ? 1.0f : accent.g;
                    const float bb = hovered ? 1.0f : accent.b;
                    const float ba = borderCov * (hovered ? 0.45f : (dark ? 0.55f : 0.48f));
                    r = br * ba + r * (1.0f - ba);
                    g = bg * ba + g * (1.0f - ba);
                    b = bb * ba + b * (1.0f - ba);
                    a = (std::max)(a, ba);
                }

                // 矢量符号反走样覆盖
                float minDist = 999.0f;
                for (const auto& seg : glyphSegs) {
                    minDist = (std::min)(minDist, distPointToSegment(fx, fy, seg.x0, seg.y0, seg.x1, seg.y1));
                }
                const float fgCov = std::clamp(strokeHalfW + 0.55f - minDist, 0.0f, 1.0f);
                if (fgCov > 0.0f) {
                    const float fr = hovered ? 1.0f : (dark ? 241.0f / 255.0f : accent.r * 0.85f);
                    const float fg = hovered ? 1.0f : (dark ? 245.0f / 255.0f : accent.g * 0.85f);
                    const float fb = hovered ? 1.0f : (dark ? 249.0f / 255.0f : accent.b * 0.85f);
                    r = fr * fgCov + r * (1.0f - fgCov);
                    g = fg * fgCov + g * (1.0f - fgCov);
                    b = fb * fgCov + b * (1.0f - fgCov);
                    a = (std::max)(a, fgCov);
                }

                const size_t idx = (static_cast<size_t>(y) * static_cast<size_t>(sizePx) + static_cast<size_t>(x)) * 4u;
                const uint8_t outA = static_cast<uint8_t>(std::clamp(a * 255.0f, 0.0f, 255.0f));
                px[idx + 0] = static_cast<uint8_t>(std::clamp(b * outA, 0.0f, 255.0f));
                px[idx + 1] = static_cast<uint8_t>(std::clamp(g * outA, 0.0f, 255.0f));
                px[idx + 2] = static_cast<uint8_t>(std::clamp(r * outA, 0.0f, 255.0f));
                px[idx + 3] = outA;
            }
        }

        HGDIOBJ oldBmp = SelectObject(memDc, dib);
        SIZE wndSize{sizePx, sizePx};
        POINT srcPt{0, 0};
        BLENDFUNCTION bf{};
        bf.BlendOp = AC_SRC_OVER;
        bf.SourceConstantAlpha = masterAlpha;
        bf.AlphaFormat = AC_SRC_ALPHA;
        UpdateLayeredWindow(hwnd, screenDc, nullptr, &wndSize, memDc, &srcPt, 0, &bf, ULW_ALPHA);

        SelectObject(memDc, oldBmp);
        DeleteObject(dib);
        DeleteDC(memDc);
        ReleaseDC(nullptr, screenDc);
    }

    static inline LRESULT CALLBACK iconWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
        SelectionTranslateTrigger* self = nullptr;
        if (msg == WM_NCCREATE) {
            const auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
            self = static_cast<SelectionTranslateTrigger*>(cs->lpCreateParams);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        } else {
            self = reinterpret_cast<SelectionTranslateTrigger*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        }
        if (self) {
            return self->handleIconMessage(hwnd, msg, wParam, lParam);
        }
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    inline LRESULT handleIconMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
        switch (msg) {
            case WM_MOUSEACTIVATE:
                return MA_NOACTIVATE;
            case WM_SETCURSOR:
                SetCursor(LoadCursor(nullptr, IDC_HAND));
                return TRUE;
            case WM_MOUSEMOVE: {
                if (!m_trackingLeave) {
                    TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
                    TrackMouseEvent(&tme);
                    m_trackingLeave = true;
                }
                if (!m_hovered || m_fadingOut) {
                    m_hovered = true;
                    m_fadingOut = false;
                    m_currentAlpha = 255;
                    KillTimer(hwnd, kTimerAutoHide);
                    KillTimer(hwnd, kTimerFadeOut);
                    paintIconLayered(hwnd, m_currentSizePx, true, m_currentAlpha);
                }
                return 0;
            }
            case WM_MOUSELEAVE: {
                m_trackingLeave = false;
                if (m_hovered) {
                    m_hovered = false;
                    paintIconLayered(hwnd, m_currentSizePx, false, m_currentAlpha);
                    SetTimer(hwnd, kTimerAutoHide, 1400u, nullptr);
                }
                return 0;
            }
            case WM_LBUTTONDOWN: {
                const POINT anchor = m_anchorPt;
                const HWND srcHwnd = m_sourceHwnd;
                destroyIconWindowOnUiThread();

                std::function<void(POINT, HWND)> cb;
                {
                    std::lock_guard<std::mutex> lock(m_cbMutex);
                    cb = m_onSelectionIconClicked;
                }
                if (cb) {
                    LOG_INFO("SelectionTranslateTrigger: selection badge clicked");
                    cb(anchor, srcHwnd);
                }
                return 0;
            }
            case WM_TIMER: {
                if (wParam == kTimerAutoHide) {
                    KillTimer(hwnd, kTimerAutoHide);
                    if (!m_hovered) {
                        m_fadingOut = true;
                        SetTimer(hwnd, kTimerFadeOut, kFadeIntervalMs, nullptr);
                    }
                    return 0;
                }
                if (wParam == kTimerFadeOut) {
                    if (m_hovered) {
                        KillTimer(hwnd, kTimerFadeOut);
                        return 0;
                    }
                    if (m_currentAlpha <= 32) {
                        destroyIconWindowOnUiThread();
                    } else {
                        m_currentAlpha = static_cast<BYTE>(m_currentAlpha - 32);
                        paintIconLayered(hwnd, m_currentSizePx, false, m_currentAlpha);
                    }
                    return 0;
                }
                break;
            }
            default:
                break;
        }
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    std::atomic<bool> m_selectionIconEnabled{false};
    std::atomic<bool> m_tripleSpaceEnabled{false};
    std::atomic<bool> m_shuttingDown{false};
    std::atomic<bool> m_iconVisible{false};
    std::atomic<HWND> m_iconHwnd{nullptr};
    std::atomic<DWORD> m_uiThreadId{0};
    std::atomic<uint64_t> m_showSeq{0};

    // 鼠标拖拽/双击状态（无锁原子，钩子热路径 0 锁）
    std::atomic<bool> m_lbtnDown{false};
    std::atomic<bool> m_isDoubleClickDrag{false};
    std::atomic<LONG> m_lbtnDownX{0};
    std::atomic<LONG> m_lbtnDownY{0};
    std::atomic<LONG> m_lastLbtnUpX{0};
    std::atomic<LONG> m_lastLbtnUpY{0};
    std::atomic<uint64_t> m_lastLbtnUpTick{0};

    // 配置与回调锁
    mutable std::mutex m_cfgMutex;
    std::string m_blacklistCsv;
    std::mutex m_cbMutex;
    std::function<void(POINT anchorPt, HWND sourceHwnd)> m_onSelectionIconClicked;
    std::function<void(POINT anchorPt, HWND sourceHwnd)> m_onTripleSpaceTriggered;

    // 三连空格状态机
    std::mutex m_keyMutex;
    std::array<uint64_t, 3> m_spaceTimes{0, 0, 0};
    size_t m_spaceCount = 0;
    bool m_spaceCurrentlyDown = false;
    uint64_t m_lastTripleTriggerTick = 0;

    static inline LRESULT CALLBACK lowLevelMouseProc(int nCode, WPARAM wParam, LPARAM lParam) {
        if (nCode == HC_ACTION && lParam != 0) {
            const auto* info = reinterpret_cast<const MSLLHOOKSTRUCT*>(lParam);
            if ((info->flags & LLMHF_INJECTED) == 0) {
                instance().onGlobalMouseEvent(static_cast<UINT>(wParam), info->pt);
            }
        }
        return CallNextHookEx(nullptr, nCode, wParam, lParam);
    }

    static inline LRESULT CALLBACK lowLevelKeyboardProc(int nCode, WPARAM wParam, LPARAM lParam) {
        if (nCode == HC_ACTION && lParam != 0) {
            const auto* info = reinterpret_cast<const KBDLLHOOKSTRUCT*>(lParam);
            if ((info->flags & LLKHF_INJECTED) == 0) {
                const bool isDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
                const bool isUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
                if (isDown || isUp) {
                    const bool hasMod =
                        (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0 ||
                        (GetAsyncKeyState(VK_MENU) & 0x8000) != 0 ||
                        (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0 ||
                        (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0 ||
                        (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;
                    instance().onGlobalKeyEvent(info->vkCode, isDown, hasMod);
                }
            }
        }
        return CallNextHookEx(nullptr, nCode, wParam, lParam);
    }

    inline void syncGlobalHooksOnUiThread() {
        const bool needMouse = !m_shuttingDown.load(std::memory_order_acquire) &&
                               m_selectionIconEnabled.load(std::memory_order_acquire);
        const bool needKey = !m_shuttingDown.load(std::memory_order_acquire) &&
                             m_tripleSpaceEnabled.load(std::memory_order_acquire);
        if (needMouse && !m_mouseHook) {
            m_mouseHook = SetWindowsHookExW(WH_MOUSE_LL, lowLevelMouseProc, GetModuleHandleW(nullptr), 0);
        } else if (!needMouse && m_mouseHook) {
            UnhookWindowsHookEx(m_mouseHook);
            m_mouseHook = nullptr;
        }
        if (needKey && !m_keyboardHook) {
            m_keyboardHook = SetWindowsHookExW(WH_KEYBOARD_LL, lowLevelKeyboardProc, GetModuleHandleW(nullptr), 0);
        } else if (!needKey && m_keyboardHook) {
            UnhookWindowsHookEx(m_keyboardHook);
            m_keyboardHook = nullptr;
        }
    }

    inline void uninstallGlobalHooksOnUiThread() noexcept {
        if (m_mouseHook) {
            UnhookWindowsHookEx(m_mouseHook);
            m_mouseHook = nullptr;
        }
        if (m_keyboardHook) {
            UnhookWindowsHookEx(m_keyboardHook);
            m_keyboardHook = nullptr;
        }
    }

    // 仅 UI 线程读写状态
    HHOOK m_mouseHook = nullptr;
    HHOOK m_keyboardHook = nullptr;
    HWND m_helperOwnerHwnd = nullptr;
    bool m_classRegistered = false;
    POINT m_anchorPt{0, 0};
    HWND m_sourceHwnd = nullptr;
    bool m_hovered = false;
    bool m_trackingLeave = false;
    bool m_fadingOut = false;
    BYTE m_currentAlpha = 255;
    int m_currentSizePx = 28;
};

} // namespace tools3000::ui

#endif // TOOLS3000_UI_SELECTIONTRANSLATETRIGGER_H
