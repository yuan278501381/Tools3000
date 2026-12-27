#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SelectionTranslateTrigger.h — 划词自动小图标浮标 & 三连空格就地翻译触发器
//
// 纯头文件模块 (Header-Only, 零 CMakeLists.txt 变更, DIP 回调零耦合):
//   1. 默认双开关均关闭（selectionIconEnabled=false, tripleSpaceTranslateEnabled=false），
//      关闭时钩子热路径单次 relaxed 原子读即返回，0 窗口 0 锁 0 后台线程 0 额外负载；
//   2. 划词自动浮标：集成 SelectionTranslatePolicy 四层零剪贴板污染真实选区门控
//      （L1 WM_NCHITTEST + 文件管理器预过滤 / L2 EM_GETSEL + 后台单线程 UIA TextPattern 探针 /
//      L3 保守 I-Beam 光标与轨迹过滤 / L4 110ms UI 定时器上下文防漂移守卫），
//      彻底杜绝双击文件夹、双击扫描版 PDF 或空白处误弹；确认真实选区后在光标右下方 12px
//      弹出 28x28 DIP 玻璃拟态无焦点小翻译图标浮窗，2.8s 无悬停自动平滑淡出销毁；
//   3. 三连空格触发：无修饰键连续 3 次 VK_SPACE 总跨度 <=650ms（过滤长按自动重复与
//      任意非空格键打断），避让全屏与黑名单进程后触发 onTripleSpaceTriggered 回调。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_SELECTIONTRANSLATETRIGGER_H
#define TOOLS3000_UI_SELECTIONTRANSLATETRIGGER_H

#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "ui/SelectionTranslatePolicy.h"

#include <windows.h>
#include <ole2.h>
#include <UIAutomation.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cctype>
#include <cmath>
#include <condition_variable>
#include <cstdint>
#include <cstring>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>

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
            stopProbeWorker();
        }
        if (!tripleSpaceEnabled) {
            m_tripleSpaceResetEpoch.fetch_add(1u, std::memory_order_acq_rel);
        }

        auto& arb = tools3000::core::InputArbitrator::instance();
        if (m_shuttingDown.load(std::memory_order_acquire)) {
            arb.clearMouseSlot(tools3000::core::MouseSlotId::SelectionTranslateMouse);
            arb.clearKeyboardSlot(tools3000::core::KeyboardSlotId::TripleSpaceObserve);
            return;
        }
        if (!selectionIconEnabled) {
            arb.clearMouseSlot(tools3000::core::MouseSlotId::SelectionTranslateMouse);
            if (!tripleSpaceEnabled) {
                arb.clearKeyboardSlot(tools3000::core::KeyboardSlotId::TripleSpaceObserve);
            }
        }
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized()) {
            dispatcher.post([this]() {
                syncGlobalHooksOnUiThread();
            });
        } else {
            syncGlobalHooksOnUiThread();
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
            } else {
                m_showSeq.fetch_add(1u, std::memory_order_acq_rel);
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

            const SelectionTriggerKind triggerKind =
                draggedFarEnough ? SelectionTriggerKind::Drag : SelectionTriggerKind::DoubleClick;

            // 严禁在 WH_MOUSE_LL 热路径做进程/UIA 查询或窗口创建，立即投递到主线程进入四层门控
            const uint64_t seq = m_showSeq.fetch_add(1u, std::memory_order_acq_rel) + 1u;
            const int32_t clampedDx = static_cast<int32_t>(std::clamp<int64_t>(dx, -32768, 32767));
            const int32_t clampedDy = static_cast<int32_t>(std::clamp<int64_t>(dy, -32768, 32767));
            tools3000::core::MainThreadDispatcher::instance().post(
                [this, pt, clampedDx, clampedDy, triggerKind, seq]() {
                    onGestureCandidateOnUiThread(pt, clampedDx, clampedDy, triggerKind, seq);
                });
            return;
        }

        if (msg == WM_RBUTTONDOWN || msg == WM_MBUTTONDOWN || msg == WM_MOUSEWHEEL) {
            if (m_iconVisible.load(std::memory_order_relaxed)) {
                hideIcon();
            } else {
                m_showSeq.fetch_add(1u, std::memory_order_acq_rel);
            }
        }
    }

    inline void onGlobalKeyEvent(DWORD vkCode, bool isKeyDown, bool hasModifier) {
        if (m_shuttingDown.load(std::memory_order_relaxed)) {
            return;
        }

        if (isKeyDown) {
            const bool isNonModifierKey =
                (vkCode != VK_CONTROL && vkCode != VK_LCONTROL && vkCode != VK_RCONTROL &&
                 vkCode != VK_SHIFT && vkCode != VK_LSHIFT && vkCode != VK_RSHIFT &&
                 vkCode != VK_MENU && vkCode != VK_LMENU && vkCode != VK_RMENU);
            if (vkCode == VK_ESCAPE || isNonModifierKey) {
                if (m_iconVisible.load(std::memory_order_relaxed)) {
                    // 用户开始打字或按 Esc，轻柔收起划词浮标避免遮挡输入
                    hideIcon();
                } else if (m_selectionIconEnabled.load(std::memory_order_relaxed)) {
                    // 取消任何仍在 110ms 延迟确认期的候选弹标
                    m_showSeq.fetch_add(1u, std::memory_order_acq_rel);
                }
            }
        }

        if (!m_tripleSpaceEnabled.load(std::memory_order_relaxed)) {
            return;
        }

        const uint64_t epochNow = m_tripleSpaceResetEpoch.load(std::memory_order_acquire);
        if (m_observedResetEpoch != epochNow) {
            m_observedResetEpoch = epochNow;
            m_spaceCount = 0;
            m_spaceCurrentlyDown = false;
            m_lastSpaceDownTick = 0;
        }

        if (!isKeyDown) {
            if (vkCode == VK_SPACE) {
                m_spaceCurrentlyDown = false;
                m_lastSpaceDownTick = 0;
            }
            return;
        }

        if (hasModifier || vkCode != VK_SPACE) {
            m_spaceCount = 0;
            m_spaceCurrentlyDown = false;
            m_lastSpaceDownTick = 0;
            return;
        }

        const uint64_t now = GetTickCount64();
        // 过滤按住空格不放产生的硬件自动重复 keydown；若超时 > kDefaultTripleSpaceMaxSpanMs 则自愈防卡死
        if (m_spaceCurrentlyDown) {
            if (m_lastSpaceDownTick > 0u && now >= m_lastSpaceDownTick &&
                (now - m_lastSpaceDownTick) > static_cast<uint64_t>(kDefaultTripleSpaceMaxSpanMs)) {
                m_spaceCurrentlyDown = false;
                m_spaceCount = 0;
            } else {
                m_lastSpaceDownTick = now;
                return;
            }
        }
        m_spaceCurrentlyDown = true;
        m_lastSpaceDownTick = now;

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

        bool triggerNow = false;
        if (m_spaceCount == 3u && isTripleSpaceDetected(m_spaceTimes, kDefaultTripleSpaceMaxSpanMs)) {
            triggerNow = true;
            m_spaceCount = 0;
            m_lastTripleTriggerTick = now;
        }

        if (triggerNow) {
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized()) {
                dispatcher.post([this]() {
                    maybeTriggerTripleSpaceOnUiThread();
                });
            } else {
                maybeTriggerTripleSpaceOnUiThread();
            }
        }
    }

    inline void hideIcon() {
        m_showSeq.fetch_add(1u, std::memory_order_acq_rel);
        const bool hasWindow = m_iconVisible.load(std::memory_order_acquire) ||
                               m_iconHwnd.load(std::memory_order_acquire) != nullptr;
        const bool hasPendingTimer = m_hasPendingConfirmTimer.load(std::memory_order_acquire);
        if (!hasWindow && !hasPendingTimer) {
            return;
        }
        tools3000::core::MainThreadDispatcher::instance().post([this]() {
            cancelPendingConfirmTimerOnUiThread();
            destroyIconWindowOnUiThread();
        });
    }

    inline void shutdown() {
        m_shuttingDown.store(true, std::memory_order_release);
        m_selectionIconEnabled.store(false, std::memory_order_release);
        m_tripleSpaceEnabled.store(false, std::memory_order_release);
        m_tripleSpaceResetEpoch.fetch_add(1u, std::memory_order_acq_rel);
        m_showSeq.fetch_add(1u, std::memory_order_acq_rel);
        {
            std::lock_guard<std::mutex> lock(m_cbMutex);
            m_onSelectionIconClicked = nullptr;
            m_onTripleSpaceTriggered = nullptr;
        }
        uninstallGlobalHooksOnUiThread();
        stopProbeWorker();
        if (m_iconHwnd.load(std::memory_order_acquire) ||
            m_helperOwnerHwnd ||
            m_hasPendingConfirmTimer.load(std::memory_order_acquire)) {
            const DWORD uiTid = m_uiThreadId.load(std::memory_order_acquire);
            if (uiTid != 0 && uiTid == GetCurrentThreadId()) {
                cancelPendingConfirmTimerOnUiThread();
                destroyIconWindowOnUiThread();
                if (m_helperOwnerHwnd && IsWindow(m_helperOwnerHwnd)) {
                    DestroyWindow(m_helperOwnerHwnd);
                }
                m_helperOwnerHwnd = nullptr;
            } else {
                tools3000::core::MainThreadDispatcher::instance().post([this]() {
                    cancelPendingConfirmTimerOnUiThread();
                    destroyIconWindowOnUiThread();
                    if (m_helperOwnerHwnd && IsWindow(m_helperOwnerHwnd)) {
                        DestroyWindow(m_helperOwnerHwnd);
                    }
                    m_helperOwnerHwnd = nullptr;
                });
            }
        }
    }

    inline bool isSpaceCurrentlyDownForTesting() const noexcept {
        return m_spaceCurrentlyDown;
    }

    inline void syncGlobalHooksForTesting() {
        syncGlobalHooksOnUiThread();
    }

    inline void setShuttingDownForTesting(bool shuttingDown) noexcept {
        m_shuttingDown.store(shuttingDown, std::memory_order_release);
    }

    inline void resetTripleSpaceStateForTesting() noexcept {
        m_tripleSpaceResetEpoch.fetch_add(1u, std::memory_order_acq_rel);
        m_observedResetEpoch = m_tripleSpaceResetEpoch.load(std::memory_order_acquire);
        m_spaceCount = 0;
        m_spaceCurrentlyDown = false;
        m_lastSpaceDownTick = 0;
        m_lastTripleTriggerTick = 0;
        m_spaceTimes = {0, 0, 0};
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

    struct PendingGestureCandidate {
        bool valid = false;
        uint64_t seq = 0;
        POINT pt{0, 0};
        int32_t dragDx = 0;
        int32_t dragDy = 0;
        int32_t monitorWidthPx = 1920;
        int32_t monitorHeightPx = 1080;
        SelectionTriggerKind triggerKind = SelectionTriggerKind::Drag;
        bool hasNcHitTest = false;
        int32_t ncHitTestCode = SelectionTranslatePolicy::kHtClient;
        bool isIBeamCursor = false;
        bool isArrowOrHandCursor = false;
        HWND fgHwnd = nullptr;
        DWORD fgPid = 0;
        HWND pointHwnd = nullptr;
        std::wstring rootWindowClass;
        std::wstring pointWindowClass;
        SelectionContextSnapshot beforeCtx{};
    };

    struct ProbeWorkerRequest {
        uint64_t seq = 0;
        POINT pt{0, 0};
        int32_t dragDx = 0;
        int32_t dragDy = 0;
        int32_t monitorWidthPx = 1920;
        int32_t monitorHeightPx = 1080;
        SelectionTriggerKind triggerKind = SelectionTriggerKind::Drag;
        bool hasNcHitTest = false;
        int32_t ncHitTestCode = SelectionTranslatePolicy::kHtClient;
        bool isIBeamCursor = false;
        bool isArrowOrHandCursor = false;
        HWND fgHwnd = nullptr;
        DWORD fgPid = 0;
        HWND nativeEditHwnd = nullptr;
        bool isNativeEditControl = false;
        std::wstring rootWindowClass;
        std::wstring pointWindowClass;
        std::wstring focusControlClass;
        SelectionContextSnapshot beforeCtx{};
    };

    struct ProbeWorkerResult {
        ProbeWorkerRequest req{};
        bool nativeEditProbeSucceeded = false;
        bool nativeEditHasSelection = false;
        TextSelectionProbeState textProbeState = TextSelectionProbeState::Unavailable;
        long uiaControlTypeId = 0;
        bool uiaHitNonTextInteractiveControl = false;
    };

    static inline std::wstring readWindowClassName(HWND hwnd) noexcept {
        if (!hwnd || !IsWindow(hwnd)) return {};
        wchar_t buf[128] = {};
        const int len = GetClassNameW(hwnd, buf, static_cast<int>(std::size(buf)));
        if (len <= 0) return {};
        return std::wstring(buf, static_cast<size_t>(len));
    }

    static inline HWND queryFocusedControlHwnd(HWND fgHwnd) noexcept {
        if (!fgHwnd || !IsWindow(fgHwnd)) return nullptr;
        DWORD pid = 0;
        const DWORD tid = GetWindowThreadProcessId(fgHwnd, &pid);
        if (tid == 0) return nullptr;
        GUITHREADINFO gti{};
        gti.cbSize = sizeof(gti);
        if (!GetGUIThreadInfo(tid, &gti)) return nullptr;
        return gti.hwndFocus;
    }

    static inline SelectionContextSnapshot captureContextSnapshot(HWND fgHwnd) noexcept {
        SelectionContextSnapshot snap{};
        if (!fgHwnd || !IsWindow(fgHwnd)) return snap;
        snap.foregroundHwndToken = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(fgHwnd));
        wchar_t titleBuf[256] = {};
        // 跨进程 GetWindowTextW 由内核直读标题缓冲，绝不发送阻塞消息
        const int len = GetWindowTextW(fgHwnd, titleBuf, static_cast<int>(std::size(titleBuf)));
        if (len > 0) {
            snap.titleHash = SelectionTranslatePolicy::hashTitle(
                std::wstring_view(titleBuf, static_cast<size_t>(len)));
        } else {
            snap.titleHash = SelectionTranslatePolicy::hashTitle(std::wstring_view{});
        }
        HWND focusHwnd = queryFocusedControlHwnd(fgHwnd);
        if (focusHwnd) {
            snap.focusHwndToken = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(focusHwnd));
        }
        return snap;
    }

    static inline void captureCursorState(bool& outIsIBeam, bool& outIsArrowOrHand) noexcept {
        outIsIBeam = false;
        outIsArrowOrHand = false;
        CURSORINFO ci{};
        ci.cbSize = sizeof(ci);
        if (!GetCursorInfo(&ci) || (ci.flags & CURSOR_SHOWING) == 0 || !ci.hCursor) {
            return;
        }
        const HCURSOR hIBeam = LoadCursorW(nullptr, IDC_IBEAM);
        const HCURSOR hArrow = LoadCursorW(nullptr, IDC_ARROW);
        const HCURSOR hHand = LoadCursorW(nullptr, IDC_HAND);
        outIsIBeam = (hIBeam != nullptr && ci.hCursor == hIBeam);
        outIsArrowOrHand = (hArrow != nullptr && ci.hCursor == hArrow) ||
                           (hHand != nullptr && ci.hCursor == hHand);
    }

    static inline bool queryNcHitTestBounded(HWND hwnd, POINT pt, int32_t& outHitCode) noexcept {
        if (!hwnd || !IsWindow(hwnd)) return false;
        DWORD_PTR hitRes = 0;
        const LRESULT ok = SendMessageTimeoutW(
            hwnd,
            WM_NCHITTEST,
            0,
            MAKELPARAM(pt.x, pt.y),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            SelectionTranslatePolicy::kWin32ProbeTimeoutMs,
            &hitRes);
        if (ok == 0) return false;
        outHitCode = static_cast<int32_t>(static_cast<int16_t>(hitRes & 0xFFFFu));
        return true;
    }

    static inline bool probeNativeEditSelectionBounded(HWND editHwnd, bool& outHasSelection) noexcept {
        outHasSelection = false;
        if (!editHwnd || !IsWindow(editHwnd)) return false;
        DWORD selStart = 0;
        DWORD selEnd = 0;
        DWORD_PTR msgRes = 0;
        const LRESULT ok = SendMessageTimeoutW(
            editHwnd,
            EM_GETSEL,
            reinterpret_cast<WPARAM>(&selStart),
            reinterpret_cast<LPARAM>(&selEnd),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            SelectionTranslatePolicy::kWin32ProbeTimeoutMs,
            &msgRes);
        if (ok == 0) return false;
        outHasSelection = (selEnd > selStart);
        return true;
    }

    static inline TextSelectionProbeState probeSingleElementTextPattern(
        IUIAutomationElement* elem) noexcept {
        if (!elem) return TextSelectionProbeState::Unavailable;

        Microsoft::WRL::ComPtr<IUIAutomationTextPattern> textPattern;
        Microsoft::WRL::ComPtr<IUIAutomationTextPattern2> textPattern2;
        if (SUCCEEDED(elem->GetCurrentPatternAs(
                UIA_TextPattern2Id,
                __uuidof(IUIAutomationTextPattern2),
                reinterpret_cast<void**>(textPattern2.ReleaseAndGetAddressOf()))) &&
            textPattern2) {
            textPattern = textPattern2;
        } else {
            (void)elem->GetCurrentPatternAs(
                UIA_TextPatternId,
                __uuidof(IUIAutomationTextPattern),
                reinterpret_cast<void**>(textPattern.ReleaseAndGetAddressOf()));
        }

        if (!textPattern) {
            return TextSelectionProbeState::Unavailable;
        }

        Microsoft::WRL::ComPtr<IUIAutomationTextRangeArray> selection;
        if (FAILED(textPattern->GetSelection(selection.ReleaseAndGetAddressOf())) || !selection) {
            return TextSelectionProbeState::SupportedButEmpty;
        }

        int rangeCount = 0;
        if (FAILED(selection->get_Length(&rangeCount)) || rangeCount <= 0) {
            return TextSelectionProbeState::SupportedButEmpty;
        }

        const int safeCount = (std::min)(rangeCount, 4);
        for (int i = 0; i < safeCount; ++i) {
            Microsoft::WRL::ComPtr<IUIAutomationTextRange> range;
            if (SUCCEEDED(selection->GetElement(i, range.ReleaseAndGetAddressOf())) && range) {
                BSTR bstr = nullptr;
                if (SUCCEEDED(range->GetText(256, &bstr)) && bstr) {
                    const UINT len = SysStringLen(bstr);
                    const bool meaningful = (len > 0u) &&
                        SelectionTranslatePolicy::hasMeaningfulSelectionText(
                            std::wstring_view(bstr, len));
                    SysFreeString(bstr);
                    if (meaningful) {
                        return TextSelectionProbeState::SupportedWithNonEmptySelection;
                    }
                }
            }
        }
        return TextSelectionProbeState::SupportedButEmpty;
    }

    static inline bool elementMatchesProcess(IUIAutomationElement* elem, DWORD expectedPid) noexcept {
        if (!elem) return false;
        if (expectedPid == 0) return true;
        int pid = 0;
        if (FAILED(elem->get_CurrentProcessId(&pid))) return false;
        return static_cast<DWORD>(pid) == expectedPid;
    }

    static inline TextSelectionProbeState probeElementWithAncestors(
        IUIAutomationElement* startElem,
        IUIAutomationTreeWalker* walker,
        DWORD expectedPid,
        int maxAncestorHops,
        long* outMatchedControlType = nullptr) noexcept {
        if (!startElem || !elementMatchesProcess(startElem, expectedPid)) {
            return TextSelectionProbeState::Unavailable;
        }

        TextSelectionProbeState state = probeSingleElementTextPattern(startElem);
        if (state != TextSelectionProbeState::Unavailable) {
            if (outMatchedControlType) {
                CONTROLTYPEID ct = 0;
                if (SUCCEEDED(startElem->get_CurrentControlType(&ct))) {
                    *outMatchedControlType = ct;
                }
            }
            return state;
        }

        if (!walker || maxAncestorHops <= 0) {
            return TextSelectionProbeState::Unavailable;
        }

        Microsoft::WRL::ComPtr<IUIAutomationElement> cur = startElem;
        for (int hop = 0; hop < maxAncestorHops && cur; ++hop) {
            Microsoft::WRL::ComPtr<IUIAutomationElement> parent;
            if (FAILED(walker->GetParentElement(cur.Get(), parent.ReleaseAndGetAddressOf())) || !parent) {
                break;
            }
            if (!elementMatchesProcess(parent.Get(), expectedPid)) {
                break;
            }
            CONTROLTYPEID parentType = 0;
            (void)parent->get_CurrentControlType(&parentType);
            state = probeSingleElementTextPattern(parent.Get());
            if (state != TextSelectionProbeState::Unavailable) {
                if (outMatchedControlType) {
                    *outMatchedControlType = parentType;
                }
                return state;
            }
            if (parentType == UIA_WindowControlTypeId) {
                break;
            }
            cur = parent;
        }
        return TextSelectionProbeState::Unavailable;
    }

    static inline void CALLBACK confirmTimerProc(HWND, UINT, UINT_PTR idEvent, DWORD) {
        KillTimer(nullptr, idEvent);
        instance().onConfirmTimerFiredOnUiThread(idEvent);
    }

    inline void cancelPendingConfirmTimerOnUiThread() noexcept {
        if (m_pendingConfirmTimerId != 0) {
            KillTimer(nullptr, m_pendingConfirmTimerId);
            m_pendingConfirmTimerId = 0;
        }
        m_hasPendingConfirmTimer.store(false, std::memory_order_release);
        m_pendingCandidate.valid = false;
    }

    inline void ensureProbeWorkerStartedLocked() {
        if (m_probeThread.joinable()) {
            return;
        }
        m_probeStopRequested = false;
        m_probeThread = std::thread([this]() {
            probeWorkerLoop();
        });
    }

    inline void stopProbeWorker() {
        std::thread toJoin;
        {
            std::lock_guard<std::mutex> lock(m_probeMutex);
            m_probeStopRequested = true;
            m_hasPendingProbe = false;
            if (m_probeThread.joinable()) {
                toJoin = std::move(m_probeThread);
            }
        }
        m_probeCv.notify_all();
        if (toJoin.joinable() && toJoin.get_id() != std::this_thread::get_id()) {
            toJoin.join();
        }
    }

    inline void enqueueProbeRequest(ProbeWorkerRequest req) {
        {
            std::lock_guard<std::mutex> lock(m_probeMutex);
            if (m_shuttingDown.load(std::memory_order_acquire) ||
                !m_selectionIconEnabled.load(std::memory_order_acquire)) {
                return;
            }
            ensureProbeWorkerStartedLocked();
            m_pendingProbe = std::move(req);
            m_hasPendingProbe = true;
        }
        m_probeCv.notify_one();
    }

    inline void probeWorkerLoop() {
        const HRESULT coHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        const bool needUninit = (coHr == S_OK || coHr == S_FALSE);

        Microsoft::WRL::ComPtr<IUIAutomation> uia;
        HRESULT uiaHr = CoCreateInstance(
            CLSID_CUIAutomation8,
            nullptr,
            CLSCTX_INPROC_SERVER,
            __uuidof(IUIAutomation),
            reinterpret_cast<void**>(uia.ReleaseAndGetAddressOf()));
        if (FAILED(uiaHr) || !uia) {
            (void)CoCreateInstance(
                CLSID_CUIAutomation,
                nullptr,
                CLSCTX_INPROC_SERVER,
                __uuidof(IUIAutomation),
                reinterpret_cast<void**>(uia.ReleaseAndGetAddressOf()));
        }
        if (uia) {
            Microsoft::WRL::ComPtr<IUIAutomation2> uia2;
            if (SUCCEEDED(uia.As(&uia2)) && uia2) {
                (void)uia2->put_ConnectionTimeout(SelectionTranslatePolicy::kUiaProbeTimeoutMs);
                (void)uia2->put_TransactionTimeout(SelectionTranslatePolicy::kUiaProbeTimeoutMs);
            }
        }
        Microsoft::WRL::ComPtr<IUIAutomationTreeWalker> controlWalker;
        if (uia) {
            (void)uia->get_ControlViewWalker(controlWalker.ReleaseAndGetAddressOf());
        }

        for (;;) {
            ProbeWorkerRequest req{};
            {
                std::unique_lock<std::mutex> lock(m_probeMutex);
                m_probeCv.wait(lock, [this]() {
                    return m_probeStopRequested || m_hasPendingProbe;
                });
                if (m_probeStopRequested) {
                    break;
                }
                req = std::move(m_pendingProbe);
                m_hasPendingProbe = false;
            }

            if (m_shuttingDown.load(std::memory_order_acquire) ||
                req.seq != m_showSeq.load(std::memory_order_acquire)) {
                continue;
            }

            ProbeWorkerResult res{};
            res.req = req;

            // L2-a: 原生 Edit / RichEdit 快速 EM_GETSEL 探针（零剪贴板污染、有界 40ms）
            if (req.isNativeEditControl && req.nativeEditHwnd) {
                bool hasSel = false;
                if (probeNativeEditSelectionBounded(req.nativeEditHwnd, hasSel)) {
                    res.nativeEditProbeSucceeded = true;
                    res.nativeEditHasSelection = hasSel;
                }
            }

            // 经典 Edit/RichEdit 已通过 EM_GETSEL 得到明确结论时，跳过 UIA RPC 节省开销
            const bool classicEditClass =
                SelectionTranslatePolicy::isClassicNativeEditClassName(req.focusControlClass) ||
                SelectionTranslatePolicy::isClassicNativeEditClassName(req.pointWindowClass);
            const bool classicEditResolved =
                res.nativeEditProbeSucceeded &&
                (res.nativeEditHasSelection || classicEditClass);

            // L2-b: UIA TextPattern / TextPattern2 探针（MTA 复用单实例、超时 120ms）
            if (!classicEditResolved && uia) {
                try {
                    CONTROLTYPEID pointCtrlType = 0;
                    CONTROLTYPEID focusedCtrlType = 0;
                    bool pointNonTextInteractive = false;

                    Microsoft::WRL::ComPtr<IUIAutomationElement> pointEl;
                    if (SUCCEEDED(uia->ElementFromPoint(req.pt, pointEl.ReleaseAndGetAddressOf())) &&
                        pointEl &&
                        elementMatchesProcess(pointEl.Get(), req.fgPid)) {
                        (void)pointEl->get_CurrentControlType(&pointCtrlType);
                        pointNonTextInteractive =
                            SelectionTranslatePolicy::isNonTextInteractiveControlType(pointCtrlType);
                        res.uiaControlTypeId = pointCtrlType;
                        res.uiaHitNonTextInteractiveControl = pointNonTextInteractive;

                        if (!pointNonTextInteractive) {
                            long matchedType = 0;
                            const auto ptState = probeElementWithAncestors(
                                pointEl.Get(), controlWalker.Get(), req.fgPid, 3, &matchedType);
                            if (ptState != TextSelectionProbeState::Unavailable) {
                                res.textProbeState = ptState;
                                if (matchedType == SelectionTranslatePolicy::kUiaEditControlTypeId ||
                                    res.uiaControlTypeId == 0) {
                                    res.uiaControlTypeId = matchedType;
                                }
                            }
                        }
                    }

                    if (res.textProbeState == TextSelectionProbeState::Unavailable &&
                        !pointNonTextInteractive) {
                        Microsoft::WRL::ComPtr<IUIAutomationElement> focusedEl;
                        if (SUCCEEDED(uia->GetFocusedElement(focusedEl.ReleaseAndGetAddressOf())) &&
                            focusedEl &&
                            elementMatchesProcess(focusedEl.Get(), req.fgPid)) {
                            (void)focusedEl->get_CurrentControlType(&focusedCtrlType);
                            long matchedType = 0;
                            const auto focusState = probeElementWithAncestors(
                                focusedEl.Get(), controlWalker.Get(), req.fgPid, 2, &matchedType);
                            if (focusState != TextSelectionProbeState::Unavailable) {
                                res.textProbeState = focusState;
                                if (focusedCtrlType == SelectionTranslatePolicy::kUiaEditControlTypeId) {
                                    res.uiaControlTypeId = focusedCtrlType;
                                } else if (matchedType == SelectionTranslatePolicy::kUiaEditControlTypeId) {
                                    res.uiaControlTypeId = matchedType;
                                } else if (res.uiaControlTypeId == 0) {
                                    res.uiaControlTypeId = (matchedType != 0) ? matchedType : focusedCtrlType;
                                }
                            } else if (res.uiaControlTypeId == 0 && focusedCtrlType != 0) {
                                res.uiaControlTypeId = focusedCtrlType;
                                res.uiaHitNonTextInteractiveControl =
                                    SelectionTranslatePolicy::isNonTextInteractiveControlType(focusedCtrlType);
                            }
                        }
                    }
                } catch (...) {
                    res.textProbeState = TextSelectionProbeState::Unavailable;
                }
            }

            if (m_shuttingDown.load(std::memory_order_acquire) ||
                res.req.seq != m_showSeq.load(std::memory_order_acquire)) {
                continue;
            }

            tools3000::core::MainThreadDispatcher::instance().post([this, result = std::move(res)]() {
                finalizeProbeResultOnUiThread(result);
            });
        }

        controlWalker.Reset();
        uia.Reset();
        if (needUninit) {
            CoUninitialize();
        }
    }

    inline void onGestureCandidateOnUiThread(
        POINT pt,
        int32_t dragDx,
        int32_t dragDy,
        SelectionTriggerKind triggerKind,
        uint64_t seq) {
        if (m_shuttingDown.load(std::memory_order_acquire) ||
            !m_selectionIconEnabled.load(std::memory_order_acquire)) {
            return;
        }
        if (seq != m_showSeq.load(std::memory_order_acquire)) {
            return;
        }

        m_uiThreadId.store(GetCurrentThreadId(), std::memory_order_release);
        cancelPendingConfirmTimerOnUiThread();

        HWND fg = GetForegroundWindow();
        if (shouldSuppressForWindow(fg)) {
            return;
        }

        DWORD fgPid = 0;
        GetWindowThreadProcessId(fg, &fgPid);

        // 松手瞬间立刻采样光标与窗口上下文（避免 110ms 后光标离开文本区或窗口切换失真）
        bool isIBeam = false;
        bool isArrowOrHand = false;
        captureCursorState(isIBeam, isArrowOrHand);
        const SelectionContextSnapshot beforeCtx = captureContextSnapshot(fg);

        HWND pointHwnd = WindowFromPoint(pt);
        HWND rootHwnd = fg;
        if (pointHwnd && IsWindow(pointHwnd)) {
            HWND anc = GetAncestor(pointHwnd, GA_ROOT);
            if (anc && IsWindow(anc)) {
                DWORD ancPid = 0;
                GetWindowThreadProcessId(anc, &ancPid);
                if (ancPid == fgPid) {
                    rootHwnd = anc;
                }
            }
        }

        // L1-a: 有界 40ms WM_NCHITTEST 非客户区预过滤（绝不使用裸 SendMessageW 或 SMTO_NOTIMEOUTIFNOTHUNG）
        bool hasNcHit = false;
        int32_t ncHitCode = SelectionTranslatePolicy::kHtClient;
        if (pointHwnd && IsWindow(pointHwnd)) {
            hasNcHit = queryNcHitTestBounded(pointHwnd, pt, ncHitCode);
        }
        if ((!hasNcHit ||
             ncHitCode == SelectionTranslatePolicy::kHtTransparent ||
             ncHitCode == SelectionTranslatePolicy::kHtClient) &&
            rootHwnd && rootHwnd != pointHwnd) {
            int32_t rootHit = SelectionTranslatePolicy::kHtClient;
            if (queryNcHitTestBounded(rootHwnd, pt, rootHit) &&
                SelectionTranslatePolicy::isNonClientHitTest(rootHit)) {
                hasNcHit = true;
                ncHitCode = rootHit;
            }
        }
        if (hasNcHit && SelectionTranslatePolicy::isNonClientHitTest(ncHitCode)) {
            LOG_DEBUG(
                "SelectionTranslateTrigger: suppressed at L1 ({}, hit={})",
                SelectionTranslatePolicy::rejectReasonName(SelectionGateRejectReason::NonClientArea),
                ncHitCode);
            return;
        }

        const std::wstring rootClass = readWindowClassName(rootHwnd);
        const std::wstring pointClass = readWindowClassName(pointHwnd);
        HWND focusHwndNow = queryFocusedControlHwnd(fg);
        const std::wstring focusClassNow = readWindowClassName(focusHwndNow);

        // L1-b 快速剪枝：传统文件列表/树控件且非 Edit 重命名时直接 0ms 拦截，零定时器零 UIA 负载
        if ((SelectionTranslatePolicy::isFileListControlClass(pointClass) ||
             SelectionTranslatePolicy::isFileListControlClass(focusClassNow)) &&
            !SelectionTranslatePolicy::isNativeEditClassName(focusClassNow) &&
            !SelectionTranslatePolicy::isNativeEditClassName(pointClass)) {
            LOG_DEBUG(
                "SelectionTranslateTrigger: suppressed at L1 ({})",
                SelectionTranslatePolicy::rejectReasonName(SelectionGateRejectReason::FileManagerNonEditSurface));
            return;
        }

        HMONITOR mon = tools3000::core::dpi::monitorAtPoint(pt);
        const RECT monRect = tools3000::core::dpi::workArea(mon);

        PendingGestureCandidate cand{};
        cand.valid = true;
        cand.seq = seq;
        cand.pt = pt;
        cand.dragDx = dragDx;
        cand.dragDy = dragDy;
        cand.monitorWidthPx = (std::max)(640, static_cast<int32_t>(monRect.right - monRect.left));
        cand.monitorHeightPx = (std::max)(480, static_cast<int32_t>(monRect.bottom - monRect.top));
        cand.triggerKind = triggerKind;
        cand.hasNcHitTest = hasNcHit;
        cand.ncHitTestCode = ncHitCode;
        cand.isIBeamCursor = isIBeam;
        cand.isArrowOrHandCursor = isArrowOrHand;
        cand.fgHwnd = fg;
        cand.fgPid = fgPid;
        cand.pointHwnd = pointHwnd;
        cand.rootWindowClass = rootClass;
        cand.pointWindowClass = pointClass;
        cand.beforeCtx = beforeCtx;
        m_pendingCandidate = std::move(cand);

        // L4: 110ms UI 线程非阻塞定时器二次核对上下文，同时留足窗口让双击选词提交给 UIA
        m_pendingConfirmTimerId = SetTimer(
            nullptr, 0, SelectionTranslatePolicy::kConfirmDelayMs, confirmTimerProc);
        if (m_pendingConfirmTimerId != 0) {
            m_hasPendingConfirmTimer.store(true, std::memory_order_release);
        } else {
            onConfirmTimerFiredOnUiThread(0);
        }
    }

    inline void onConfirmTimerFiredOnUiThread(UINT_PTR timerId) {
        if (timerId != 0 && timerId != m_pendingConfirmTimerId) {
            return;
        }
        m_pendingConfirmTimerId = 0;
        m_hasPendingConfirmTimer.store(false, std::memory_order_release);

        if (!m_pendingCandidate.valid) {
            return;
        }
        PendingGestureCandidate cand = std::move(m_pendingCandidate);
        m_pendingCandidate.valid = false;

        if (m_shuttingDown.load(std::memory_order_acquire) ||
            !m_selectionIconEnabled.load(std::memory_order_acquire) ||
            cand.seq != m_showSeq.load(std::memory_order_acquire)) {
            return;
        }

        // L4 延迟上下文防漂移检查：若双击已打开新窗口或目录标题已变更，立刻取消
        HWND curFg = GetForegroundWindow();
        if (shouldSuppressForWindow(curFg)) {
            return;
        }
        const SelectionContextSnapshot afterCtx = captureContextSnapshot(curFg);
        if (SelectionTranslatePolicy::hasContextDrifted(cand.beforeCtx, afterCtx)) {
            LOG_DEBUG(
                "SelectionTranslateTrigger: suppressed at L4 ({})",
                SelectionTranslatePolicy::rejectReasonName(SelectionGateRejectReason::ContextDrifted));
            return;
        }

        HWND focusHwnd = queryFocusedControlHwnd(curFg);
        const std::wstring focusClass = readWindowClassName(focusHwnd);
        const bool focusIsEdit = SelectionTranslatePolicy::isNativeEditClassName(focusClass);
        const bool pointIsEdit = SelectionTranslatePolicy::isNativeEditClassName(cand.pointWindowClass);

        ProbeWorkerRequest req{};
        req.seq = cand.seq;
        req.pt = cand.pt;
        req.dragDx = cand.dragDx;
        req.dragDy = cand.dragDy;
        req.monitorWidthPx = cand.monitorWidthPx;
        req.monitorHeightPx = cand.monitorHeightPx;
        req.triggerKind = cand.triggerKind;
        req.hasNcHitTest = cand.hasNcHitTest;
        req.ncHitTestCode = cand.ncHitTestCode;
        req.isIBeamCursor = cand.isIBeamCursor;
        req.isArrowOrHandCursor = cand.isArrowOrHandCursor;
        req.fgHwnd = curFg;
        req.fgPid = cand.fgPid;
        req.rootWindowClass = std::move(cand.rootWindowClass);
        req.pointWindowClass = std::move(cand.pointWindowClass);
        req.focusControlClass = focusClass;
        req.beforeCtx = cand.beforeCtx;
        if (focusIsEdit && focusHwnd) {
            req.isNativeEditControl = true;
            req.nativeEditHwnd = focusHwnd;
        } else if (pointIsEdit && cand.pointHwnd && IsWindow(cand.pointHwnd)) {
            req.isNativeEditControl = true;
            req.nativeEditHwnd = cand.pointHwnd;
        }

        enqueueProbeRequest(std::move(req));
    }

    inline void finalizeProbeResultOnUiThread(const ProbeWorkerResult& res) {
        if (m_shuttingDown.load(std::memory_order_acquire) ||
            !m_selectionIconEnabled.load(std::memory_order_acquire) ||
            res.req.seq != m_showSeq.load(std::memory_order_acquire)) {
            return;
        }

        // L4 二次终检：探针异步回包期间窗口或标题若发生变化，立即取消防残影
        HWND curFg = GetForegroundWindow();
        if (shouldSuppressForWindow(curFg)) {
            return;
        }
        const SelectionContextSnapshot finalCtx = captureContextSnapshot(curFg);
        if (SelectionTranslatePolicy::hasContextDrifted(res.req.beforeCtx, finalCtx)) {
            LOG_DEBUG(
                "SelectionTranslateTrigger: suppressed at L4 final check ({})",
                SelectionTranslatePolicy::rejectReasonName(SelectionGateRejectReason::ContextDrifted));
            return;
        }

        SelectionGateInput gateIn{};
        gateIn.triggerKind = res.req.triggerKind;
        gateIn.dragDx = res.req.dragDx;
        gateIn.dragDy = res.req.dragDy;
        gateIn.monitorWidthPx = res.req.monitorWidthPx;
        gateIn.monitorHeightPx = res.req.monitorHeightPx;
        gateIn.hasNcHitTest = res.req.hasNcHitTest;
        gateIn.ncHitTestCode = res.req.ncHitTestCode;
        gateIn.rootWindowClass = res.req.rootWindowClass;
        gateIn.pointWindowClass = res.req.pointWindowClass;
        gateIn.focusControlClass = res.req.focusControlClass;
        gateIn.isNativeEditControl = res.req.isNativeEditControl;
        gateIn.nativeEditProbeSucceeded = res.nativeEditProbeSucceeded;
        gateIn.nativeEditHasSelection = res.nativeEditHasSelection;
        gateIn.textProbeState = res.textProbeState;
        gateIn.isIBeamCursor = res.req.isIBeamCursor;
        gateIn.isArrowOrHandCursor = res.req.isArrowOrHandCursor;
        gateIn.uiaControlTypeId = res.uiaControlTypeId;
        gateIn.uiaHitNonTextInteractiveControl = res.uiaHitNonTextInteractiveControl;

        const SelectionGateDecision decision = SelectionTranslatePolicy::evaluate(gateIn);
        if (!decision.allow) {
            LOG_DEBUG(
                "SelectionTranslateTrigger: suppressed ({})",
                SelectionTranslatePolicy::rejectReasonName(decision.reason));
            return;
        }

        showSelectionIconOnUiThread(res.req.pt, curFg);
    }

    inline void showSelectionIconOnUiThread(POINT pt, HWND fg) {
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

    // 三连空格状态机（无锁热路径 + epoch 自愈复位）
    std::atomic<uint64_t> m_tripleSpaceResetEpoch{0};
    uint64_t m_observedResetEpoch = 0;
    std::array<uint64_t, 3> m_spaceTimes{0, 0, 0};
    size_t m_spaceCount = 0;
    bool m_spaceCurrentlyDown = false;
    uint64_t m_lastSpaceDownTick = 0;
    uint64_t m_lastTripleTriggerTick = 0;

    inline void syncGlobalHooksOnUiThread() {
        auto& arb = tools3000::core::InputArbitrator::instance();
        if (m_shuttingDown.load(std::memory_order_acquire)) {
            arb.clearMouseSlot(tools3000::core::MouseSlotId::SelectionTranslateMouse);
            arb.clearKeyboardSlot(tools3000::core::KeyboardSlotId::TripleSpaceObserve);
            return;
        }

        const bool needMouse = m_selectionIconEnabled.load(std::memory_order_acquire);
        const bool needKey = needMouse || m_tripleSpaceEnabled.load(std::memory_order_acquire);

        if (needMouse) {
            (void)tools3000::core::MouseHook::instance().install();
            arb.setMouseSlot(
                tools3000::core::MouseSlotId::SelectionTranslateMouse,
                [](int, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
                    if ((data.flags & LLMHF_INJECTED) == 0) {
                        instance().onGlobalMouseEvent(static_cast<UINT>(wParam), data.pt);
                    }
                    return false;
                });
        } else {
            arb.clearMouseSlot(tools3000::core::MouseSlotId::SelectionTranslateMouse);
        }

        if (needKey) {
            (void)tools3000::core::KeyboardHook::instance().install();
            arb.setKeyboardSlot(
                tools3000::core::KeyboardSlotId::TripleSpaceObserve,
                [](const KBDLLHOOKSTRUCT& data, WPARAM wParam, tools3000::core::ModKey) -> bool {
                    if ((data.flags & LLKHF_INJECTED) == 0) {
                        const bool isDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
                        const bool isUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
                        if (isDown || isUp) {
                            const bool hasMod =
                                tools3000::core::KeyboardHook::instance().effectiveModifierMask() != 0;
                            instance().onGlobalKeyEvent(data.vkCode, isDown, hasMod);
                        }
                    }
                    return false;
                });
        } else {
            arb.clearKeyboardSlot(tools3000::core::KeyboardSlotId::TripleSpaceObserve);
        }
    }

    inline void uninstallGlobalHooksOnUiThread() noexcept {
        auto& arb = tools3000::core::InputArbitrator::instance();
        arb.clearMouseSlot(tools3000::core::MouseSlotId::SelectionTranslateMouse);
        arb.clearKeyboardSlot(tools3000::core::KeyboardSlotId::TripleSpaceObserve);
    }

    // 后台串行 UIA 选区探针线程状态（按需懒启，shutdown/关闭开关时优雅 join 回收）
    std::mutex m_probeMutex;
    std::condition_variable m_probeCv;
    std::thread m_probeThread;
    bool m_probeStopRequested = false;
    bool m_hasPendingProbe = false;
    ProbeWorkerRequest m_pendingProbe{};

    // 仅 UI 线程读写状态
    std::atomic<bool> m_hasPendingConfirmTimer{false};
    UINT_PTR m_pendingConfirmTimerId = 0;
    PendingGestureCandidate m_pendingCandidate{};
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
