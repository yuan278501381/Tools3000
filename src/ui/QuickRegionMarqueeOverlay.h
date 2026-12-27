#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickRegionMarqueeOverlay.h — 动作流「修饰键 + 鼠标拖拽」轻量透明实时直框引擎
//
// 核心架构 (方案 B · 零全屏暗罩闪动 · FocusAssistAvoidance 合规):
//   1. RegionDragTriggerMachine：100% 离线可测纯逻辑状态机，支持正交修饰键
//      (Ctrl / Alt / Shift) + 5 种鼠标键 (Left / Right / Middle / X1 / X2) 触发器
//      （左/右键强制要求至少 1 个修饰键，中键与侧键支持无修饰键直拖）；
//      12 DIP 死区松手无损透传原点击（右键菜单/Alt+左键多光标/中键标签关闭完好无损），Esc 或另一键秒取消；
//   2. QuickRegionMarqueeOverlay：局部动态最小包围盒分层透明窗（绝不建全屏窗），
//      设置 WDA_EXCLUDEFROMCAPTURE 抓屏 100% 隐身，Direct2D/DirectWrite 绘制 2px
//      主题色选框 + 淡淡半透明填充 + 微晶毛玻璃角标胶囊（0 Emoji）；
//   3. RegionDragTriggerController：接入全局唯一 MouseHook::setRegionDragInterceptor
//      （严禁新挂第二条 WH_MOUSE_LL），无绑定规则时自动卸载 0 热路径开销，松手即隐藏并
//      同步 GDI BitBlt(SRCCOPY | CAPTUREBLT) 抓取精确物理矩形交给动作流管线执行。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_QUICKREGIONMARQUEEOVERLAY_H
#define TOOLS3000_UI_QUICKREGIONMARQUEEOVERLAY_H

#include "core/commands/ActionPipelineEngine.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "ui/ToastStyle.h"

#include <windows.h>
#include <d2d1.h>
#include "core/utils/SharedGpuContext.h"
#include <dwrite.h>
#include <wrl/client.h>

#include <algorithm>
#include <atomic>
#include <cctype>
#include <cmath>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <utility>
#include <vector>

#ifndef WDA_EXCLUDEFROMCAPTURE
#define WDA_EXCLUDEFROMCAPTURE 0x00000011
#endif

namespace tools3000::ui {

enum class MouseDragButton : uint8_t {
    None = 0,
    Right = 1,
    Left = 2,
    X1 = 3,
    X2 = 4,
    Middle = 5,
};

struct ParsedMouseDragTrigger {
    bool ctrl = false;
    bool alt = false;
    bool shift = false;
    MouseDragButton button = MouseDragButton::None;

    bool isValid() const noexcept { return button != MouseDragButton::None; }
    bool operator==(const ParsedMouseDragTrigger&) const noexcept = default;
};

struct RegionDragModifierSnapshot {
    bool ctrl = false;
    bool alt = false;
    bool shift = false;
};

struct RegionDragRule {
    std::string workflowId;
    std::string displayName;
    std::string triggerSpec;
    ParsedMouseDragTrigger parsed;
    std::vector<std::string> appWhitelist;
    std::vector<std::string> appBlacklist;
};

enum class RegionDragState : uint8_t {
    Idle = 0,
    Armed = 1,
    Dragging = 2,
};

enum class RegionDragAction : uint8_t {
    None = 0,
    ConsumedSilent = 1,
    PassthroughClick = 2,
    StartVisual = 3,
    UpdateVisual = 4,
    CancelVisual = 5,
    CommitRegion = 6,
};

struct RegionDragStepResult {
    RegionDragAction action = RegionDragAction::None;
    bool consumeEvent = false;
    std::string workflowId;
    std::string displayName;
    RECT regionRect{0, 0, 0, 0};
    POINT startPoint{0, 0};
    MouseDragButton passthroughButton = MouseDragButton::None;
    bool usedAltModifier = false;
};

/// 纯函数：解析动作流鼠标直框触发器规范（与 ActionPipelineEngine::normalizeMouseDragTrigger 100% 同源，非法值一律拒绝并返回 button=None）
inline ParsedMouseDragTrigger parseMouseDragTrigger(std::string_view raw) noexcept {
    ParsedMouseDragTrigger parsed{};
    try {
        const std::string norm = tools3000::core::ActionPipelineEngine::normalizeMouseDragTrigger(raw);
        if (norm.empty()) {
            return parsed;
        }
        size_t pos = 0;
        while (pos < norm.size()) {
            const size_t plus = norm.find('+', pos);
            const std::string_view tok = (plus == std::string::npos)
                ? std::string_view(norm).substr(pos)
                : std::string_view(norm).substr(pos, plus - pos);
            if (tok == "ctrl") {
                parsed.ctrl = true;
            } else if (tok == "alt") {
                parsed.alt = true;
            } else if (tok == "shift") {
                parsed.shift = true;
            } else if (tok == "left") {
                parsed.button = MouseDragButton::Left;
            } else if (tok == "right") {
                parsed.button = MouseDragButton::Right;
            } else if (tok == "middle") {
                parsed.button = MouseDragButton::Middle;
            } else if (tok == "x1") {
                parsed.button = MouseDragButton::X1;
            } else if (tok == "x2") {
                parsed.button = MouseDragButton::X2;
            } else {
                return ParsedMouseDragTrigger{};
            }
            if (plus == std::string::npos) {
                break;
            }
            pos = plus + 1;
        }
    } catch (...) {
        return ParsedMouseDragTrigger{};
    }
    return parsed;
}

/// 100% 可离线单测的轻量透明直框状态机（Idle -> Armed -> Dragging -> Idle）
class RegionDragTriggerMachine final {
public:
    static constexpr int kDragDeadzoneDip = 12;
    static constexpr int kMinCommitWidthPx = 8;
    static constexpr int kMinCommitHeightPx = 8;

    static int scaledDeadzonePx(float dpiScale) noexcept {
        const float s = std::clamp(dpiScale, 1.0f, 5.0f);
        return (std::max)(kDragDeadzoneDip, static_cast<int>(std::lround(static_cast<float>(kDragDeadzoneDip) * s)));
    }

    static RECT normalizeRect(POINT a, POINT b) noexcept {
        return RECT{
            (std::min)(a.x, b.x),
            (std::min)(a.y, b.y),
            (std::max)(a.x, b.x),
            (std::max)(a.y, b.y)
        };
    }

    void setRules(std::vector<RegionDragRule> rules) {
        m_rules.clear();
        m_rules.reserve(rules.size());
        for (auto& r : rules) {
            if (!r.parsed.isValid()) {
                r.parsed = parseMouseDragTrigger(r.triggerSpec);
            }
            if (!r.workflowId.empty() && r.parsed.isValid()) {
                m_rules.push_back(std::move(r));
            }
        }
        reset();
    }

    bool hasRules() const noexcept { return !m_rules.empty(); }
    RegionDragState state() const noexcept { return m_state; }
    std::string activeWorkflowId() const { return m_activeRule.workflowId; }

    void reset() noexcept {
        m_state = RegionDragState::Idle;
        m_startPt = {0, 0};
        m_currentPt = {0, 0};
        m_deadzonePx = kDragDeadzoneDip;
        m_activeRule = {};
    }

    RegionDragStepResult onMouseEvent(
        WPARAM wParam,
        POINT pt,
        DWORD mouseData,
        const RegionDragModifierSnapshot& mods,
        float dpiScale = 1.0f,
        std::string_view foregroundProcess = {}) {
        RegionDragStepResult out{};
        if (m_rules.empty()) {
            reset();
            return out;
        }

        const MouseDragButton downBtn = buttonFromDownMessage(wParam, mouseData);
        const MouseDragButton upBtn = buttonFromUpMessage(wParam, mouseData);

        if (m_state == RegionDragState::Idle) {
            if (downBtn == MouseDragButton::None) {
                return out;
            }
            for (const auto& rule : m_rules) {
                if (rule.parsed.button == downBtn &&
                    rule.parsed.ctrl == mods.ctrl &&
                    rule.parsed.alt == mods.alt &&
                    rule.parsed.shift == mods.shift &&
                    isProcessAllowedByRule(rule, foregroundProcess)) {
                    m_state = RegionDragState::Armed;
                    m_startPt = pt;
                    m_currentPt = pt;
                    m_deadzonePx = scaledDeadzonePx(dpiScale);
                    m_activeRule = rule;

                    out.action = RegionDragAction::ConsumedSilent;
                    out.consumeEvent = true;
                    out.workflowId = rule.workflowId;
                    out.displayName = rule.displayName;
                    out.startPoint = pt;
                    out.usedAltModifier = rule.parsed.alt;
                    return out;
                }
            }
            return out;
        }

        if (m_state == RegionDragState::Armed) {
            if (wParam == WM_MOUSEMOVE) {
                m_currentPt = pt;
                const int64_t dx = static_cast<int64_t>(pt.x) - static_cast<int64_t>(m_startPt.x);
                const int64_t dy = static_cast<int64_t>(pt.y) - static_cast<int64_t>(m_startPt.y);
                const int64_t thresholdSq = static_cast<int64_t>(m_deadzonePx) * static_cast<int64_t>(m_deadzonePx);
                if (dx * dx + dy * dy >= thresholdSq) {
                    m_state = RegionDragState::Dragging;
                    out.action = RegionDragAction::StartVisual;
                    out.consumeEvent = false;
                    out.workflowId = m_activeRule.workflowId;
                    out.displayName = m_activeRule.displayName;
                    out.regionRect = normalizeRect(m_startPt, m_currentPt);
                    out.startPoint = m_startPt;
                    out.usedAltModifier = m_activeRule.parsed.alt;
                }
                return out;
            }
            if (upBtn == m_activeRule.parsed.button) {
                // 未超过死区即松手：复位 Idle，要求宿主成对补发原点击，绝不吞右键菜单/普通单击
                out.action = RegionDragAction::PassthroughClick;
                out.consumeEvent = true;
                out.workflowId = m_activeRule.workflowId;
                out.startPoint = m_startPt;
                out.passthroughButton = m_activeRule.parsed.button;
                out.usedAltModifier = m_activeRule.parsed.alt;
                reset();
                return out;
            }
            if (isAnyOtherButtonDown(wParam, downBtn, m_activeRule.parsed.button)) {
                out.action = RegionDragAction::CancelVisual;
                out.consumeEvent = false;
                out.usedAltModifier = m_activeRule.parsed.alt;
                reset();
                return out;
            }
            return out;
        }

        // m_state == RegionDragState::Dragging
        if (wParam == WM_MOUSEMOVE) {
            m_currentPt = pt;
            out.action = RegionDragAction::UpdateVisual;
            out.consumeEvent = false;
            out.workflowId = m_activeRule.workflowId;
            out.displayName = m_activeRule.displayName;
            out.regionRect = normalizeRect(m_startPt, m_currentPt);
            out.startPoint = m_startPt;
            out.usedAltModifier = m_activeRule.parsed.alt;
            return out;
        }
        if (upBtn == m_activeRule.parsed.button) {
            const RECT rect = normalizeRect(m_startPt, pt);
            const int w = static_cast<int>(rect.right - rect.left);
            const int h = static_cast<int>(rect.bottom - rect.top);
            out.workflowId = m_activeRule.workflowId;
            out.displayName = m_activeRule.displayName;
            out.regionRect = rect;
            out.startPoint = m_startPt;
            out.usedAltModifier = m_activeRule.parsed.alt;
            out.consumeEvent = true;
            if (w >= kMinCommitWidthPx && h >= kMinCommitHeightPx) {
                out.action = RegionDragAction::CommitRegion;
            } else {
                out.action = RegionDragAction::CancelVisual;
            }
            reset();
            return out;
        }
        if (isAnyOtherButtonDown(wParam, downBtn, m_activeRule.parsed.button)) {
            out.action = RegionDragAction::CancelVisual;
            out.consumeEvent = true;
            out.usedAltModifier = m_activeRule.parsed.alt;
            reset();
            return out;
        }
        return out;
    }

    RegionDragStepResult onCancelKey() noexcept {
        RegionDragStepResult out{};
        if (m_state == RegionDragState::Idle) {
            return out;
        }
        const bool wasDragging = (m_state == RegionDragState::Dragging);
        out.action = RegionDragAction::CancelVisual;
        out.consumeEvent = wasDragging;
        out.usedAltModifier = m_activeRule.parsed.alt;
        reset();
        return out;
    }

private:
    static MouseDragButton buttonFromDownMessage(WPARAM wParam, DWORD mouseData) noexcept {
        switch (wParam) {
            case WM_RBUTTONDOWN: return MouseDragButton::Right;
            case WM_LBUTTONDOWN: return MouseDragButton::Left;
            case WM_MBUTTONDOWN: return MouseDragButton::Middle;
            case WM_XBUTTONDOWN: {
                const WORD xBtn = HIWORD(mouseData);
                if (xBtn == XBUTTON1) return MouseDragButton::X1;
                if (xBtn == XBUTTON2) return MouseDragButton::X2;
                return MouseDragButton::None;
            }
            default:
                return MouseDragButton::None;
        }
    }

    static MouseDragButton buttonFromUpMessage(WPARAM wParam, DWORD mouseData) noexcept {
        switch (wParam) {
            case WM_RBUTTONUP: return MouseDragButton::Right;
            case WM_LBUTTONUP: return MouseDragButton::Left;
            case WM_MBUTTONUP: return MouseDragButton::Middle;
            case WM_XBUTTONUP: {
                const WORD xBtn = HIWORD(mouseData);
                if (xBtn == XBUTTON1) return MouseDragButton::X1;
                if (xBtn == XBUTTON2) return MouseDragButton::X2;
                return MouseDragButton::None;
            }
            default:
                return MouseDragButton::None;
        }
    }

    static bool isAnyOtherButtonDown(WPARAM /*wParam*/, MouseDragButton downBtn, MouseDragButton activeBtn) noexcept {
        return downBtn != MouseDragButton::None && downBtn != activeBtn;
    }

    static bool isProcessAllowedByRule(const RegionDragRule& rule, std::string_view fgProc) noexcept {
        if (rule.appWhitelist.empty() && rule.appBlacklist.empty()) {
            return true;
        }
        if (fgProc.empty()) {
            return rule.appWhitelist.empty();
        }
        tools3000::core::WorkflowDefinition tmp{};
        tmp.appWhitelist = rule.appWhitelist;
        tmp.appBlacklist = rule.appBlacklist;
        return tools3000::core::ActionPipelineEngine::isAppAllowedForWorkflow(tmp, fgProc);
    }

    std::vector<RegionDragRule> m_rules;
    RegionDragState m_state = RegionDragState::Idle;
    POINT m_startPt{0, 0};
    POINT m_currentPt{0, 0};
    int m_deadzonePx = kDragDeadzoneDip;
    RegionDragRule m_activeRule;
};

/// 局部动态最小包围盒轻量透明实时直框窗口（零全屏暗罩、WDA_EXCLUDEFROMCAPTURE 隐身）
class QuickRegionMarqueeOverlay final {
public:
    static QuickRegionMarqueeOverlay& instance() {
        static QuickRegionMarqueeOverlay inst;
        return inst;
    }

    ~QuickRegionMarqueeOverlay() {
        destroy();
    }

    void updateSelection(const RECT& selectionRect, const std::string& workflowDisplayName) {
        if (!ensureWindow()) {
            return;
        }
        const int selW = static_cast<int>(selectionRect.right - selectionRect.left);
        const int selH = static_cast<int>(selectionRect.bottom - selectionRect.top);
        if (selW <= 0 || selH <= 0) {
            return;
        }

        const POINT centerPt{
            selectionRect.left + selW / 2,
            selectionRect.top + selH / 2
        };
        HMONITOR mon = MonitorFromPoint(centerPt, MONITOR_DEFAULTTONEAREST);
        const float nextScale = std::clamp(
            tools3000::core::WinUtils::getUiScaleForMonitor(mon),
            1.0f,
            tools3000::core::dpi::MaxEffectiveUiScale);
        if (std::abs(nextScale - m_dpiScale) >= 0.01f) {
            m_dpiScale = nextScale;
            m_textFormat.Reset();
        }
        if (!createResources()) {
            return;
        }

        MONITORINFO mi{sizeof(mi)};
        RECT monRect{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
        if (mon && GetMonitorInfoW(mon, &mi)) {
            monRect = mi.rcMonitor;
        }

        const std::wstring nameW = workflowDisplayName.empty()
            ? tools3000::core::UiI18n::trW(L"框选动作流", L"Region Workflow")
            : tools3000::core::WinUtils::utf8ToWstring(workflowDisplayName);
        const std::wstring wStr = std::to_wstring(selW);
        const std::wstring hStr = std::to_wstring(selH);
        const std::wstring badgeText = tools3000::core::trFmtW(
            L"松手：{0} · {1}×{2} · Esc 取消",
            L"Release: {0} · {1}x{2} · Esc to cancel",
            {nameW, wStr, hStr});

        const float s = m_dpiScale;
        const int padPx = static_cast<int>(std::ceil(8.0f * s));
        const int badgeH = (std::max)(26, static_cast<int>(std::ceil(28.0f * s)));
        const int badgeGap = static_cast<int>(std::ceil(8.0f * s));
        const int maxBadgeW = (std::max)(200, (std::min)(
            static_cast<int>(std::ceil(560.0f * s)),
            static_cast<int>(monRect.right - monRect.left) - 16));

        float measuredTextW = 180.0f * s;
        if (m_dwriteFactory && m_textFormat) {
            Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                    badgeText.c_str(),
                    static_cast<UINT32>(badgeText.size()),
                    m_textFormat.Get(),
                    static_cast<float>(maxBadgeW),
                    static_cast<float>(badgeH),
                    &layout)) && layout) {
                DWRITE_TEXT_METRICS metrics{};
                if (SUCCEEDED(layout->GetMetrics(&metrics))) {
                    measuredTextW = metrics.widthIncludingTrailingWhitespace;
                }
            }
        }
        const int badgeW = std::clamp(
            static_cast<int>(std::ceil(measuredTextW + 32.0f * s)),
            static_cast<int>(std::ceil(160.0f * s)),
            maxBadgeW);

        // 角标微晶胶囊优先位于选框上方，贴顶自动翻转至下方或选框内部左上角
        int badgeLeft = selectionRect.left;
        if (badgeLeft + badgeW > monRect.right - 4) {
            badgeLeft = monRect.right - 4 - badgeW;
        }
        if (badgeLeft < monRect.left + 4) {
            badgeLeft = monRect.left + 4;
        }
        int badgeTop = selectionRect.top - badgeGap - badgeH;
        if (badgeTop < monRect.top + 4) {
            const int belowTop = selectionRect.bottom + badgeGap;
            if (belowTop + badgeH <= monRect.bottom - 4) {
                badgeTop = belowTop;
            } else {
                badgeTop = (std::max)(static_cast<int>(monRect.top) + 4,
                                      static_cast<int>(selectionRect.top) + static_cast<int>(std::ceil(6.0f * s)));
            }
        }
        const RECT badgeScreenRc{badgeLeft, badgeTop, badgeLeft + badgeW, badgeTop + badgeH};

        // 严格局部最小包围盒并集（FocusAssistAvoidance 合规：绝不建立全屏透明窗口）
        const int shadowPad = static_cast<int>(std::ceil(6.0f * s));
        RECT winRc{
            (std::min)(static_cast<int>(selectionRect.left) - padPx, static_cast<int>(badgeScreenRc.left) - shadowPad),
            (std::min)(static_cast<int>(selectionRect.top) - padPx, static_cast<int>(badgeScreenRc.top) - shadowPad),
            (std::max)(static_cast<int>(selectionRect.right) + padPx, static_cast<int>(badgeScreenRc.right) + shadowPad),
            (std::max)(static_cast<int>(selectionRect.bottom) + padPx, static_cast<int>(badgeScreenRc.bottom) + shadowPad),
        };
        const int winW = (std::max)(1, static_cast<int>(winRc.right - winRc.left));
        const int winH = (std::max)(1, static_cast<int>(winRc.bottom - winRc.top));

        // 防止超大拖拽导致超高内存分配
        const RECT vScreen = tools3000::core::WinUtils::getVirtualScreenPhysicalBounds();
        const int maxAllowW = (std::max)(1, static_cast<int>(vScreen.right - vScreen.left) - 2);
        const int maxAllowH = (std::max)(1, static_cast<int>(vScreen.bottom - vScreen.top) - 2);
        const int finalW = (std::min)(winW, maxAllowW);
        const int finalH = (std::min)(winH, maxAllowH);

        if (!ensureSurface(finalW, finalH)) {
            return;
        }

        const D2D1_RECT_F localSel = D2D1::RectF(
            static_cast<float>(selectionRect.left - winRc.left),
            static_cast<float>(selectionRect.top - winRc.top),
            static_cast<float>(selectionRect.right - winRc.left),
            static_cast<float>(selectionRect.bottom - winRc.top));
        const D2D1_RECT_F localBadge = D2D1::RectF(
            static_cast<float>(badgeScreenRc.left - winRc.left),
            static_cast<float>(badgeScreenRc.top - winRc.top),
            static_cast<float>(badgeScreenRc.right - winRc.left),
            static_cast<float>(badgeScreenRc.bottom - winRc.top));

        renderFrame(finalW, finalH, winRc.left, winRc.top, localSel, localBadge, badgeText);
    }

    void hideImmediate() {
        if (m_hwnd && IsWindow(m_hwnd)) {
            ShowWindow(m_hwnd, SW_HIDE);
        }
        m_visible.store(false, std::memory_order_release);
        discardResources();
    }

    void destroy() {
        hideImmediate();
        if (m_hwnd && IsWindow(m_hwnd)) {
            DestroyWindow(m_hwnd);
        }
        m_hwnd = nullptr;
        if (m_ownerHwnd && IsWindow(m_ownerHwnd)) {
            DestroyWindow(m_ownerHwnd);
        }
        m_ownerHwnd = nullptr;
        m_dashedStroke.Reset();
        m_dwriteFactory.Reset();
        m_d2dFactory.Reset();
    }

    bool isVisible() const noexcept {
        return m_visible.load(std::memory_order_acquire);
    }

private:
    QuickRegionMarqueeOverlay() = default;
    QuickRegionMarqueeOverlay(const QuickRegionMarqueeOverlay&) = delete;
    QuickRegionMarqueeOverlay& operator=(const QuickRegionMarqueeOverlay&) = delete;

    static constexpr const wchar_t* kWindowClass = L"Tools3000_QuickRegionMarquee";

    static LRESULT CALLBACK windowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
        if (msg == WM_MOUSEACTIVATE) {
            return MA_NOACTIVATE;
        }
        if (msg == WM_NCHITTEST) {
            return HTTRANSPARENT;
        }
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    bool ensureWindow() {
        if (m_hwnd && IsWindow(m_hwnd)) {
            return true;
        }
        HINSTANCE hInst = GetModuleHandleW(nullptr);
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        if (!GetClassInfoExW(hInst, kWindowClass, &wc)) {
            wc.style = CS_HREDRAW | CS_VREDRAW;
            wc.lpfnWndProc = windowProc;
            wc.hInstance = hInst;
            wc.lpszClassName = kWindowClass;
            if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
                LOG_ERROR("QuickRegionMarqueeOverlay: failed to register window class, error={}", GetLastError());
                return false;
            }
        }
        if (!m_ownerHwnd || !IsWindow(m_ownerHwnd)) {
            m_ownerHwnd = tools3000::core::WinUtils::createOverlayHelperOwner(
                hInst, L"Tools3000_QuickRegionMarqueeOwner");
        }
        const DWORD exStyle = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW |
                              WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        m_hwnd = CreateWindowExW(
            exStyle,
            kWindowClass,
            L"",
            WS_POPUP,
            0, 0, 1, 1,
            m_ownerHwnd,
            nullptr,
            hInst,
            nullptr);
        if (!m_hwnd) {
            LOG_ERROR("QuickRegionMarqueeOverlay: CreateWindowExW failed, error={}", GetLastError());
            return false;
        }
        // 强制声明 WDA_EXCLUDEFROMCAPTURE，确保抓屏时选框自身 100% 隐身
        SetWindowDisplayAffinity(m_hwnd, WDA_EXCLUDEFROMCAPTURE);
        return true;
    }

    bool createResources() {
        if (!m_d2dFactory) {
            if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf())) || !m_d2dFactory) {
                return false;
            }
        }
        if (!m_dwriteFactory) {
            if (FAILED(DWriteCreateFactory(
                    DWRITE_FACTORY_TYPE_SHARED,
                    __uuidof(IDWriteFactory),
                    reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf()))) || !m_dwriteFactory) {
                return false;
            }
        }
        if (!m_dashedStroke) {
            const float dashes[] = {5.0f, 3.0f};
            D2D1_STROKE_STYLE_PROPERTIES props = D2D1::StrokeStyleProperties(
                D2D1_CAP_STYLE_FLAT,
                D2D1_CAP_STYLE_FLAT,
                D2D1_CAP_STYLE_FLAT,
                D2D1_LINE_JOIN_MITER,
                10.0f,
                D2D1_DASH_STYLE_CUSTOM,
                0.0f);
            (void)m_d2dFactory->CreateStrokeStyle(props, dashes, 2, &m_dashedStroke);
        }
        if (!m_renderTarget) {
            const D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
                D2D1_RENDER_TARGET_TYPE_DEFAULT,
                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
            if (FAILED(m_d2dFactory->CreateDCRenderTarget(&rtProps, &m_renderTarget)) || !m_renderTarget) {
                return false;
            }
            m_renderTarget->SetDpi(96.0f, 96.0f);
            m_renderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            (void)m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &m_fillBrush);
            (void)m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &m_strokeBrush);
            (void)m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &m_textBrush);
        }
        if (!m_textFormat) {
            const wchar_t* fontFamily = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
            const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();
            const float fontSize = (std::max)(12.0f, 12.4f * m_dpiScale);
            (void)m_dwriteFactory->CreateTextFormat(
                fontFamily,
                nullptr,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                fontSize,
                localeName,
                &m_textFormat);
            if (m_textFormat) {
                m_textFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                m_textFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                m_textFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                tools3000::core::applyUiReadingDirection(m_textFormat.Get());
                Microsoft::WRL::ComPtr<IDWriteInlineObject> ellipsis;
                if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(m_textFormat.Get(), &ellipsis)) && ellipsis) {
                    DWRITE_TRIMMING trim{};
                    trim.granularity = DWRITE_TRIMMING_GRANULARITY_CHARACTER;
                    m_textFormat->SetTrimming(&trim, ellipsis.Get());
                }
            }
        }
        return m_renderTarget && m_fillBrush && m_strokeBrush && m_textBrush && m_textFormat;
    }

    void discardResources() {
        m_textFormat.Reset();
        m_textBrush.Reset();
        m_strokeBrush.Reset();
        m_fillBrush.Reset();
        m_renderTarget.Reset();
        releaseSurface();
    }

    void releaseSurface() {
        if (m_memoryDC && m_oldBitmap) {
            SelectObject(m_memoryDC, m_oldBitmap);
        }
        m_oldBitmap = nullptr;
        if (m_memoryBitmap) {
            DeleteObject(m_memoryBitmap);
            m_memoryBitmap = nullptr;
        }
        if (m_memoryDC) {
            DeleteDC(m_memoryDC);
            m_memoryDC = nullptr;
        }
        m_surfaceW = 0;
        m_surfaceH = 0;
    }

    bool ensureSurface(int width, int height) {
        if (m_memoryDC && m_memoryBitmap && m_surfaceW == width && m_surfaceH == height) {
            return true;
        }
        releaseSurface();
        if (width <= 0 || height <= 0) return false;
        HDC screen = GetDC(nullptr);
        if (!screen) return false;
        HDC memDc = CreateCompatibleDC(screen);
        BITMAPINFO bi{};
        bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bi.bmiHeader.biWidth = width;
        bi.bmiHeader.biHeight = -height;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        void* bits = nullptr;
        HBITMAP bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
        ReleaseDC(nullptr, screen);
        if (!memDc || !bmp || !bits) {
            if (bmp) DeleteObject(bmp);
            if (memDc) DeleteDC(memDc);
            return false;
        }
        m_memoryDC = memDc;
        m_memoryBitmap = bmp;
        m_oldBitmap = static_cast<HBITMAP>(SelectObject(memDc, bmp));
        m_surfaceW = width;
        m_surfaceH = height;
        return true;
    }

    void renderFrame(
        int width,
        int height,
        int screenLeft,
        int screenTop,
        const D2D1_RECT_F& selRect,
        const D2D1_RECT_F& badgeRect,
        const std::wstring& badgeText) {
        RECT bindRc{0, 0, width, height};
        if (FAILED(m_renderTarget->BindDC(m_memoryDC, &bindRc))) {
            return;
        }

        const float s = m_dpiScale;
        const bool isDark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
        const auto accent = tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();
        const ToastGlassPalette glass = ToastGlassPalette::resolveForRuntime(isDark);

        m_renderTarget->BeginDraw();
        m_renderTarget->Clear(D2D1::ColorF(0, 0, 0, 0));

        // 1. 选区内部淡淡半透明主题色填充 (rgba(accent, 0.08))
        m_fillBrush->SetColor(D2D1::ColorF(accent.r, accent.g, accent.b, 0.08f));
        m_renderTarget->FillRectangle(selRect, m_fillBrush.Get());

        // 2. 选区外缘 1px 极淡反差描边 + 锐利 2px 主题色边框
        const float strokeW = (std::max)(2.0f, 2.0f * s);
        const D2D1_RECT_F outerHalo = D2D1::RectF(
            selRect.left - 0.8f, selRect.top - 0.8f,
            selRect.right + 0.8f, selRect.bottom + 0.8f);
        m_strokeBrush->SetColor(isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.45f)
                                       : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.65f));
        m_renderTarget->DrawRectangle(outerHalo, m_strokeBrush.Get(), strokeW + 1.0f);

        m_strokeBrush->SetColor(D2D1::ColorF(accent.r, accent.g, accent.b, 0.96f));
        m_renderTarget->DrawRectangle(selRect, m_strokeBrush.Get(), strokeW, m_dashedStroke.Get());

        // 3. 四角微精 L 形实线锚点（提升亮暗背景下角点精准对齐观感）
        const float cornerLen = (std::min)(10.0f * s, (std::min)(selRect.right - selRect.left, selRect.bottom - selRect.top) * 0.35f);
        if (cornerLen >= 4.0f) {
            const float cornerStroke = (std::max)(2.4f, 2.4f * s);
            m_strokeBrush->SetColor(D2D1::ColorF(accent.r, accent.g, accent.b, 1.0f));
            // Top-Left
            m_renderTarget->DrawLine(D2D1::Point2F(selRect.left, selRect.top), D2D1::Point2F(selRect.left + cornerLen, selRect.top), m_strokeBrush.Get(), cornerStroke);
            m_renderTarget->DrawLine(D2D1::Point2F(selRect.left, selRect.top), D2D1::Point2F(selRect.left, selRect.top + cornerLen), m_strokeBrush.Get(), cornerStroke);
            // Top-Right
            m_renderTarget->DrawLine(D2D1::Point2F(selRect.right - cornerLen, selRect.top), D2D1::Point2F(selRect.right, selRect.top), m_strokeBrush.Get(), cornerStroke);
            m_renderTarget->DrawLine(D2D1::Point2F(selRect.right, selRect.top), D2D1::Point2F(selRect.right, selRect.top + cornerLen), m_strokeBrush.Get(), cornerStroke);
            // Bottom-Left
            m_renderTarget->DrawLine(D2D1::Point2F(selRect.left, selRect.bottom), D2D1::Point2F(selRect.left + cornerLen, selRect.bottom), m_strokeBrush.Get(), cornerStroke);
            m_renderTarget->DrawLine(D2D1::Point2F(selRect.left, selRect.bottom - cornerLen), D2D1::Point2F(selRect.left, selRect.bottom), m_strokeBrush.Get(), cornerStroke);
            // Bottom-Right
            m_renderTarget->DrawLine(D2D1::Point2F(selRect.right - cornerLen, selRect.bottom), D2D1::Point2F(selRect.right, selRect.bottom), m_strokeBrush.Get(), cornerStroke);
            m_renderTarget->DrawLine(D2D1::Point2F(selRect.right, selRect.bottom - cornerLen), D2D1::Point2F(selRect.right, selRect.bottom), m_strokeBrush.Get(), cornerStroke);
        }

        // 4. 选区角标微晶毛玻璃胶囊（0 Emoji，矢量圆点指示灯 + ClearType 文字；高对比度自动切纯实底高反差描边）
        const float radius = (badgeRect.bottom - badgeRect.top) * 0.5f;
        if (!glass.isHighContrast) {
            const D2D1_ROUNDED_RECT badgeShadow = D2D1::RoundedRect(
                D2D1::RectF(badgeRect.left - 1.0f, badgeRect.top + 1.5f * s, badgeRect.right + 1.0f, badgeRect.bottom + 2.5f * s),
                radius + 1.0f, radius + 1.0f);
            m_fillBrush->SetColor(glass.shadowNear);
            m_renderTarget->FillRoundedRectangle(badgeShadow, m_fillBrush.Get());
        }

        const D2D1_ROUNDED_RECT badgeRounded = D2D1::RoundedRect(badgeRect, radius, radius);
        D2D1_COLOR_F capsuleBg = glass.bgTop;
        capsuleBg.a = glass.isHighContrast ? 1.0f : (isDark ? 0.86f : 0.90f);
        m_fillBrush->SetColor(capsuleBg);
        m_renderTarget->FillRoundedRectangle(badgeRounded, m_fillBrush.Get());

        m_strokeBrush->SetColor(glass.isHighContrast
            ? glass.outerContour
            : D2D1::ColorF(accent.r, accent.g, accent.b, isDark ? 0.55f : 0.45f));
        m_renderTarget->DrawRoundedRectangle(
            badgeRounded,
            m_strokeBrush.Get(),
            glass.isHighContrast ? (std::max)(1.6f, 1.8f * s) : (std::max)(1.0f, 1.1f * s));

        // 胶囊左侧矢量指示圆点
        const float dotR = 3.5f * s;
        const float dotCx = badgeRect.left + 12.0f * s;
        const float dotCy = (badgeRect.top + badgeRect.bottom) * 0.5f;
        m_fillBrush->SetColor(glass.isHighContrast
            ? glass.innerRimTop
            : D2D1::ColorF(accent.r, accent.g, accent.b, 0.98f));
        m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dotCx, dotCy), dotR, dotR), m_fillBrush.Get());

        // 胶囊正文
        const D2D1_RECT_F textRc = D2D1::RectF(
            dotCx + dotR + 7.0f * s,
            badgeRect.top,
            badgeRect.right - 10.0f * s,
            badgeRect.bottom);
        m_textBrush->SetColor(glass.text);
        m_renderTarget->DrawTextW(
            badgeText.c_str(),
            static_cast<UINT32>(badgeText.size()),
            m_textFormat.Get(),
            textRc,
            m_textBrush.Get(),
            D2D1_DRAW_TEXT_OPTIONS_CLIP);

        const HRESULT hr = m_renderTarget->EndDraw();
        if (hr == D2DERR_RECREATE_TARGET) {
            discardResources();
            return;
        }

        POINT dstPt{screenLeft, screenTop};
        SIZE wndSize{width, height};
        POINT srcPt{0, 0};
        BLENDFUNCTION blend{};
        blend.BlendOp = AC_SRC_OVER;
        blend.SourceConstantAlpha = 255;
        blend.AlphaFormat = AC_SRC_ALPHA;
        UpdateLayeredWindow(m_hwnd, nullptr, &dstPt, &wndSize, m_memoryDC, &srcPt, 0, &blend, ULW_ALPHA);

        if (!m_visible.load(std::memory_order_acquire) || !IsWindowVisible(m_hwnd)) {
            SetWindowPos(m_hwnd, HWND_TOPMOST, screenLeft, screenTop, width, height,
                         SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
            m_visible.store(true, std::memory_order_release);
        }
    }

    HWND m_ownerHwnd = nullptr;
    HWND m_hwnd = nullptr;
    HDC m_memoryDC = nullptr;
    HBITMAP m_memoryBitmap = nullptr;
    HBITMAP m_oldBitmap = nullptr;
    int m_surfaceW = 0;
    int m_surfaceH = 0;
    float m_dpiScale = 1.0f;
    std::atomic<bool> m_visible{false};

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> m_dashedStroke;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_fillBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_strokeBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_textBrush;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_textFormat;
};

/// 动作流轻量透明直框触发总控器（复用全局唯一 MouseHook + CancelTransientUiEvent）
class RegionDragTriggerController final {
public:
    using CommitCallback = std::function<void(const std::string& workflowId, const RECT& regionRect, const std::string& tempBmpPath)>;

    static RegionDragTriggerController& instance() {
        static RegionDragTriggerController inst;
        return inst;
    }

    void initialize(CommitCallback onCommit) {
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_onCommit = std::move(onCommit);
        }
        if (!m_cancelSubRegistered.exchange(true, std::memory_order_acq_rel)) {
            m_cancelSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::CancelTransientUiEvent>(
                [this](const tools3000::core::CancelTransientUiEvent&) {
                    handleCancelKey();
                });
        }
        reloadFromEngine();
    }

    void shutdown() {
        tools3000::core::InputArbitrator::instance().clearMouseSlot(
            tools3000::core::MouseSlotId::RegionDrag);
        if (m_cancelSubRegistered.exchange(false, std::memory_order_acq_rel) && m_cancelSubId != 0) {
            tools3000::core::EventBus::instance().unsubscribe(m_cancelSubId);
            m_cancelSubId = 0;
        }
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_machine.reset();
            m_onCommit = nullptr;
            m_hookAttached = false;
        }
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            QuickRegionMarqueeOverlay::instance().destroy();
        });
    }

    void reloadFromEngine() {
        reloadRules(tools3000::core::ActionPipelineEngine::instance().listAllWorkflows());
    }

    void reloadRules(const std::vector<tools3000::core::WorkflowDefinition>& workflows) {
        std::vector<RegionDragRule> rules;
        for (const auto& wf : workflows) {
            if (!wf.enabled || wf.mouseDragTrigger.empty()) continue;
            const ParsedMouseDragTrigger parsed = parseMouseDragTrigger(wf.mouseDragTrigger);
            if (!parsed.isValid()) continue;
            RegionDragRule r{};
            r.workflowId = wf.id;
            r.displayName = wf.name;
            r.triggerSpec = wf.mouseDragTrigger;
            r.parsed = parsed;
            r.appWhitelist = wf.appWhitelist;
            r.appBlacklist = wf.appBlacklist;
            rules.push_back(std::move(r));
        }

        bool shouldAttach = false;
        bool wasAttached = false;
        bool anyAppScoped = false;
        for (const auto& r : rules) {
            if (!r.appWhitelist.empty() || !r.appBlacklist.empty()) {
                anyAppScoped = true;
                break;
            }
        }
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_machine.setRules(std::move(rules));
            m_hasAppScopedRules = anyAppScoped;
            shouldAttach = m_machine.hasRules();
            wasAttached = m_hookAttached;
            m_hookAttached = shouldAttach;
        }

        if (!shouldAttach) {
            if (wasAttached) {
                tools3000::core::InputArbitrator::instance().clearMouseSlot(
                    tools3000::core::MouseSlotId::RegionDrag);
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    QuickRegionMarqueeOverlay::instance().hideImmediate();
                });
                LOG_INFO("RegionDragTriggerController: detached mouse drag interceptor (no active bindings)");
            }
            return;
        }

        if (!wasAttached) {
            tools3000::core::InputArbitrator::instance().setMouseSlot(
                tools3000::core::MouseSlotId::RegionDrag,
                [this](int /*nCode*/, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
                    return onRawMouseEvent(wParam, data);
                });
            LOG_INFO("RegionDragTriggerController: attached mouse drag interceptor to unified MouseHook");
        }
    }

    /// 同步使用 GDI BitBlt(SRCCOPY | CAPTUREBLT) 将精确物理屏幕矩形落盘为临时 32 位 BMP
    static bool captureRegionToTempBmp(const RECT& regionRect, std::string& outTempBmpPath) noexcept {
        outTempBmpPath.clear();
        const int w = static_cast<int>(regionRect.right - regionRect.left);
        const int h = static_cast<int>(regionRect.bottom - regionRect.top);
        if (w <= 0 || h <= 0 || w > 16384 || h > 16384) {
            return false;
        }

        HDC screenDc = GetDC(nullptr);
        if (!screenDc) return false;
        HDC memDc = CreateCompatibleDC(screenDc);
        BITMAPINFO bi{};
        bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = h;  // 标准底向上 32-bit BI_RGB BMP，OpenCV 与所有解码器 100% 兼容
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;

        void* bits = nullptr;
        HBITMAP hBmp = CreateDIBSection(screenDc, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
        if (!memDc || !hBmp || !bits) {
            if (hBmp) DeleteObject(hBmp);
            if (memDc) DeleteDC(memDc);
            ReleaseDC(nullptr, screenDc);
            return false;
        }

        HGDIOBJ oldObj = SelectObject(memDc, hBmp);
        const BOOL bltOk = BitBlt(
            memDc, 0, 0, w, h,
            screenDc, regionRect.left, regionRect.top,
            SRCCOPY | CAPTUREBLT);
        SelectObject(memDc, oldObj);
        ReleaseDC(nullptr, screenDc);

        bool wrote = false;
        if (bltOk) {
            // GDI BitBlt 写入 32-bit BI_RGB DIB 时桌面窗口 Alpha 字节通常为 0，
            // 统一置为 0xFF 避免下游 OpenCV/WIC 将预截图像误判为全透明图。
            auto* px = static_cast<uint8_t*>(bits);
            const size_t pixelCount = static_cast<size_t>(w) * static_cast<size_t>(h);
            for (size_t i = 0; i < pixelCount; ++i) {
                px[i * 4u + 3u] = 0xFFu;
            }
            std::error_code ec;
            const auto tmpDir = std::filesystem::temp_directory_path(ec);
            if (!ec) {
                static std::atomic<uint64_t> s_seq{0};
                const std::wstring fname = L"t3k_quick_region_" +
                    std::to_wstring(GetCurrentProcessId()) + L"_" +
                    std::to_wstring(GetTickCount64()) + L"_" +
                    std::to_wstring(s_seq.fetch_add(1, std::memory_order_relaxed)) + L".bmp";
                const std::filesystem::path fullPath = tmpDir / fname;

                const uint32_t pixelBytes = static_cast<uint32_t>(w) * static_cast<uint32_t>(h) * 4u;
                BITMAPFILEHEADER bfh{};
                bfh.bfType = 0x4D42;
                bfh.bfOffBits = static_cast<DWORD>(sizeof(BITMAPFILEHEADER) + sizeof(BITMAPINFOHEADER));
                bfh.bfSize = bfh.bfOffBits + pixelBytes;
                bi.bmiHeader.biSizeImage = pixelBytes;

                std::ofstream ofs(fullPath, std::ios::binary | std::ios::trunc);
                if (ofs.is_open()) {
                    ofs.write(reinterpret_cast<const char*>(&bfh), sizeof(bfh));
                    ofs.write(reinterpret_cast<const char*>(&bi.bmiHeader), sizeof(BITMAPINFOHEADER));
                    ofs.write(static_cast<const char*>(bits), static_cast<std::streamsize>(pixelBytes));
                    ofs.flush();
                    wrote = ofs.good();
                }
                if (wrote) {
                    outTempBmpPath = tools3000::core::WinUtils::pathToUtf8(fullPath);
                } else {
                    std::filesystem::remove(fullPath, ec);
                }
            }
        }

        DeleteObject(hBmp);
        DeleteDC(memDc);
        return wrote;
    }

private:
    RegionDragTriggerController() = default;
    ~RegionDragTriggerController() = default;
    RegionDragTriggerController(const RegionDragTriggerController&) = delete;
    RegionDragTriggerController& operator=(const RegionDragTriggerController&) = delete;

    static bool isCaptureOverlayVisibleNow() noexcept {
        HWND cap = FindWindowW(L"Tools3000_CaptureOverlay", nullptr);
        HWND scr = FindWindowW(L"Tools3000_ScrollCaptureOverlay", nullptr);
        return (cap && IsWindowVisible(cap)) || (scr && IsWindowVisible(scr));
    }

    static RegionDragModifierSnapshot queryLiveModifiers() noexcept {
        RegionDragModifierSnapshot mods{};
        mods.ctrl = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
        mods.alt = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
        mods.shift = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
        return mods;
    }

    static void replaySyntheticClickAsync(MouseDragButton btn) {
        std::thread([btn]() {
            INPUT inputs[2]{};
            inputs[0].type = INPUT_MOUSE;
            inputs[1].type = INPUT_MOUSE;
            inputs[0].mi.dwExtraInfo = tools3000::core::MouseHook::kInternalMouseExtraInfoTag;
            inputs[1].mi.dwExtraInfo = tools3000::core::MouseHook::kInternalMouseExtraInfoTag;
            switch (btn) {
                case MouseDragButton::Right:
                    inputs[0].mi.dwFlags = MOUSEEVENTF_RIGHTDOWN;
                    inputs[1].mi.dwFlags = MOUSEEVENTF_RIGHTUP;
                    break;
                case MouseDragButton::Left:
                    inputs[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
                    inputs[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
                    break;
                case MouseDragButton::Middle:
                    inputs[0].mi.dwFlags = MOUSEEVENTF_MIDDLEDOWN;
                    inputs[1].mi.dwFlags = MOUSEEVENTF_MIDDLEUP;
                    break;
                case MouseDragButton::X1:
                    inputs[0].mi.dwFlags = MOUSEEVENTF_XDOWN;
                    inputs[0].mi.mouseData = XBUTTON1;
                    inputs[1].mi.dwFlags = MOUSEEVENTF_XUP;
                    inputs[1].mi.mouseData = XBUTTON1;
                    break;
                case MouseDragButton::X2:
                    inputs[0].mi.dwFlags = MOUSEEVENTF_XDOWN;
                    inputs[0].mi.mouseData = XBUTTON2;
                    inputs[1].mi.dwFlags = MOUSEEVENTF_XUP;
                    inputs[1].mi.mouseData = XBUTTON2;
                    break;
                default:
                    return;
            }
            SendInput(2, inputs, sizeof(INPUT));
        }).detach();
    }

    void handleCancelKey() {
        RegionDragStepResult res{};
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            res = m_machine.onCancelKey();
        }
        if (res.action == RegionDragAction::CancelVisual) {
            if (res.usedAltModifier) {
                tools3000::core::KeyboardHook::suppressAltMenuActivation();
            }
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                QuickRegionMarqueeOverlay::instance().hideImmediate();
            });
        }
    }

    bool onRawMouseEvent(WPARAM wParam, const MSLLHOOKSTRUCT& data) {
        // 截图覆盖层或长截图活跃时完全让位
        if (isCaptureOverlayVisibleNow()) {
            RegionDragStepResult cancelRes{};
            {
                std::lock_guard<std::mutex> lock(m_mutex);
                if (m_machine.state() != RegionDragState::Idle) {
                    cancelRes = m_machine.onCancelKey();
                }
            }
            if (cancelRes.action == RegionDragAction::CancelVisual) {
                if (cancelRes.usedAltModifier) {
                    tools3000::core::KeyboardHook::suppressAltMenuActivation();
                }
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    QuickRegionMarqueeOverlay::instance().hideImmediate();
                });
            }
            return false;
        }

        // Esc 双保险检测（防止极端焦点状态下异步广播延迟）
        if ((GetAsyncKeyState(VK_ESCAPE) & 0x8000) != 0) {
            RegionDragStepResult cancelRes{};
            {
                std::lock_guard<std::mutex> lock(m_mutex);
                if (m_machine.state() != RegionDragState::Idle) {
                    cancelRes = m_machine.onCancelKey();
                }
            }
            if (cancelRes.action == RegionDragAction::CancelVisual) {
                if (cancelRes.usedAltModifier) {
                    tools3000::core::KeyboardHook::suppressAltMenuActivation();
                }
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    QuickRegionMarqueeOverlay::instance().hideImmediate();
                });
                return cancelRes.consumeEvent;
            }
        }

        const RegionDragModifierSnapshot mods = queryLiveModifiers();
        const float dpiScale = tools3000::core::dpi::scaleAtPoint(data.pt);

        RegionDragStepResult res{};
        CommitCallback commitCb;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            // 热路径快判：Idle 态忽略 WM_MOUSEMOVE / 滚轮 / 抬起，纳秒级返回
            if (m_machine.state() == RegionDragState::Idle &&
                wParam != WM_RBUTTONDOWN && wParam != WM_LBUTTONDOWN &&
                wParam != WM_MBUTTONDOWN && wParam != WM_XBUTTONDOWN) {
                return false;
            }
            std::string fgProc;
            if (m_machine.state() == RegionDragState::Idle && m_hasAppScopedRules) {
                if (auto fgOpt = tools3000::core::WinUtils::getForegroundProcessName()) {
                    fgProc = tools3000::core::WinUtils::wstringToUtf8(*fgOpt);
                }
            }
            res = m_machine.onMouseEvent(wParam, data.pt, data.mouseData, mods, dpiScale, fgProc);
            if (res.action == RegionDragAction::CommitRegion) {
                commitCb = m_onCommit;
            }
        }

        switch (res.action) {
            case RegionDragAction::PassthroughClick:
                replaySyntheticClickAsync(res.passthroughButton);
                return res.consumeEvent;

            case RegionDragAction::StartVisual:
            case RegionDragAction::UpdateVisual:
                scheduleVisualUpdate(res.regionRect, res.displayName);
                return res.consumeEvent;

            case RegionDragAction::CancelVisual:
                if (res.usedAltModifier) {
                    tools3000::core::KeyboardHook::suppressAltMenuActivation();
                }
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    QuickRegionMarqueeOverlay::instance().hideImmediate();
                });
                return res.consumeEvent;

            case RegionDragAction::CommitRegion: {
                if (res.usedAltModifier) {
                    tools3000::core::KeyboardHook::suppressAltMenuActivation();
                }
                const RECT rect = res.regionRect;
                const std::string wfId = res.workflowId;
                tools3000::core::MainThreadDispatcher::instance().post([rect, wfId, commitCb = std::move(commitCb)]() {
                    QuickRegionMarqueeOverlay::instance().hideImmediate();
                    std::string tempBmp;
                    (void)captureRegionToTempBmp(rect, tempBmp);
                    if (commitCb) {
                        commitCb(wfId, rect, tempBmp);
                    }
                });
                return res.consumeEvent;
            }

            case RegionDragAction::ConsumedSilent:
            case RegionDragAction::None:
            default:
                return res.consumeEvent;
        }
    }

    void scheduleVisualUpdate(const RECT& rect, const std::string& displayName) {
        {
            std::lock_guard<std::mutex> lock(m_visualMutex);
            m_pendingRect = rect;
            m_pendingName = displayName;
        }
        if (!m_visualQueued.exchange(true, std::memory_order_acq_rel)) {
            tools3000::core::MainThreadDispatcher::instance().post([this]() {
                m_visualQueued.store(false, std::memory_order_release);
                RECT rc{};
                std::string name;
                bool active = false;
                {
                    std::lock_guard<std::mutex> lock(m_mutex);
                    active = (m_machine.state() == RegionDragState::Dragging);
                }
                if (!active) {
                    QuickRegionMarqueeOverlay::instance().hideImmediate();
                    return;
                }
                {
                    std::lock_guard<std::mutex> lock(m_visualMutex);
                    rc = m_pendingRect;
                    name = m_pendingName;
                }
                QuickRegionMarqueeOverlay::instance().updateSelection(rc, name);
            });
        }
    }

    mutable std::mutex m_mutex;
    RegionDragTriggerMachine m_machine;
    CommitCallback m_onCommit;
    bool m_hookAttached = false;
    bool m_hasAppScopedRules = false;

    std::atomic<bool> m_cancelSubRegistered{false};
    tools3000::core::SubscriptionId m_cancelSubId = 0;

    std::mutex m_visualMutex;
    RECT m_pendingRect{0, 0, 0, 0};
    std::string m_pendingName;
    std::atomic<bool> m_visualQueued{false};
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_QUICKREGIONMARQUEEOVERLAY_H
