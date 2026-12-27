// ─────────────────────────────────────────────────────────────────────────────
// CaptureCollageInput.cpp — 多区拼图选区采集与交互事件处理子模块
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureBindings.h"
#include <windowsx.h>
#include "capture/editor/CaptureInputInternal.h"
#include "capture/editor/CollageEditorWindow.h"
#include "capture/core/ShortcutHintOverlay.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"

namespace tools3000::capture {

bool CaptureInput::updateCollageHoverCursor(POINT point) {
    if (!m_state->collage.active()) return false;
    HCURSOR cursor = nullptr;
    if (m_state->collage.hit(cv::Point(point.x, point.y)) >= 0) {
        cursor = LoadCursorW(nullptr, IDC_HAND);
    } else {
        const POINT screen = m_state->logicalToScreenPoint(point, m_hwnd);
        const auto monitor = m_state->monitorCanvasRects.size() > 1
            ? MonitorFromPoint(screen, MONITOR_DEFAULTTONEAREST) : nullptr;
        if (!m_collageCrosshair || monitor != m_collageCursorMonitor) {
            const float scale = monitor
                ? core::WinUtils::getUiScaleForMonitor(monitor)
                : m_state->dpiScale;
            m_collageCursorMonitor = monitor;
            m_collageCrosshair = getBeautifulCrosshairCursor(scale);
        }
        cursor = m_collageCrosshair;
    }
    if (!cursor) cursor = LoadCursorW(nullptr, IDC_ARROW);
    if (cursor && GetCursor() != cursor) SetCursor(cursor);
    ensureCursorVisible();
    return true;
}

void CaptureInput::handleCollageKeyTransition(UINT msg, WPARAM wParam) {
    auto& collage = m_state->collage;
    if (!collage.enabled || collage.active()) return;
    const bool ctrlKey = wParam == VK_CONTROL || wParam == VK_LCONTROL || wParam == VK_RCONTROL;
    const bool down = ctrlKey && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN);
    const bool reset = msg == WM_KILLFOCUS || msg == WM_CANCELMODE ||
        (msg == WM_ACTIVATE && LOWORD(wParam) == WA_INACTIVE) ||
        (ctrlKey && (msg == WM_KEYUP || msg == WM_SYSKEYUP));
    if ((down || reset) && collage.ctrlHeld != down) {
        collage.ctrlHeld = down;
        if (m_state->canStartCollage()) {
            if (down || msg == WM_KEYUP || msg == WM_SYSKEYUP)
                updateHoverCursor(m_state->currentCursor);
            m_renderer->invalidate();
        }
    }
}

bool CaptureInput::collageCtrlPressed(WPARAM flags) const {
    const bool ctrlMsg = (flags & MK_CONTROL) != 0;
    const bool ctrlThread = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
    const bool ctrlAsync = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
    return m_state->collage.isCtrlPressed(ctrlMsg, ctrlThread, ctrlAsync);
}

bool CaptureInput::tryStartCollageFromPointer(POINT point, WPARAM wParam) {
    if (!m_state || isPointInSelection(point) || !collageCtrlPressed(wParam)) return false;
    if (!m_state->canStartCollage()) {
        LOG_DEBUG("[Collage] Ctrl+drag blocked: enabled={} active={} mode={} hist={} long={} mark={} multi={} state={} elems={} activeElem={}",
                  m_state->collage.enabled, m_state->collage.active(),
                  static_cast<int>(m_state->overlayMode()), m_state->isHistoryMode(),
                  m_state->isLongImageMode(), m_state->isMarking,
                  m_state->isDrawingMultiPointLine, static_cast<int>(m_state->state.load()),
                  m_state->markup.elementCount(), m_state->activeElement != nullptr);
        return false;
    }
    startCollage(&point);
    return m_state->collage.active();
}

void CaptureInput::startCollage(const POINT* dragOrigin) {
    auto& c = m_state->collage;
    const auto a = m_state->dragStart;
    const auto b = m_state->dragEnd;
    const auto frame = m_state->frozenScreen.size();
    const cv::Rect first = CaptureCollage::clipFirstRegion(
        cv::Point(a.x, a.y), cv::Point(b.x, b.y), frame);
    if (first.width < 2 || first.height < 2) {
        LOG_DEBUG("[Collage] startCollage aborted: invalid first rect {}x{} in frame {}x{}",
                  first.width, first.height, frame.width, frame.height);
        return;
    }
    c = {};
    c.enabled = true;
    c.regions.push_back(first);
    if (dragOrigin) {
        m_state->currentCursor = *dragOrigin;
        c.start = c.end = cv::Point(dragOrigin->x, dragOrigin->y);
        c.dragging = true;
        if (m_hwnd && GetCapture() != m_hwnd && IsWindow(m_hwnd)) {
            SetCapture(m_hwnd);
        }
    }
    ShortcutHintOverlay::instance().hide();
    m_collageCrosshair = nullptr;
    updateHoverCursor(m_state->currentCursor);
    if (m_renderer) {
        m_renderer->invalidate();
    }
    LOG_DEBUG("[Collage] started via {}", dragOrigin ? "Ctrl+pointer" : "menu");
}

bool CaptureInput::handleCollageMessage(HWND hwnd, UINT msg, WPARAM key, LPARAM pos) {
    auto& c = m_state->collage;
    const cv::Point pt(GET_X_LPARAM(pos), GET_Y_LPARAM(pos));
    const auto frame = m_state->frozenScreen.size();
    const auto trackPointer = [&] {
        m_state->currentCursor = {pt.x, pt.y};
        c.hover = c.hit(pt);
        updateHoverCursor(m_state->currentCursor);
    };
    const auto refresh = [&] {
        if (!c.active()) {
            m_state->toolbarLayoutValid = false;
            syncShortcutHintContext();
            if (msg != WM_CANCELMODE && msg != WM_CAPTURECHANGED)
                updateHoverCursor(m_state->currentCursor);
        }
        m_renderer->invalidate();
    };
    const auto perform = [&](int button) {
        if (c.regions.size() < 2 && (button == 2 || button == 4 || button == 7)) return;
        switch (button) {
        case 0:
            c.rejected = c.outputSize(frame, !c.horizontal).empty();
            if (!c.rejected) c.horizontal = !c.horizontal;
            break;
        case 1: c.undo(); break;
        case 2: triggerSaveSelectionAs(hwnd); return;
        case 3: c.regions.clear(); break;
        case 5: {
            auto r = c.buttons[5];
            RECT anchor{r.x,r.y,r.x+r.width,r.y+r.height};
            MapWindowPoints(hwnd,nullptr,reinterpret_cast<POINT*>(&anchor),2);
            bindings::open(hwnd,bindings::Scope::Collage,anchor);
            break;
        }
        case 4: if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Copy}); return;
        case 6: {
            if (c.regions.empty() || m_state->frozenScreen.empty()) return;
            std::vector<cv::Mat> crops;
            crops.reserve(c.regions.size());
            const cv::Rect bounds(cv::Point{}, m_state->frozenScreen.size());
            for (const auto& r : c.regions) {
                const cv::Rect clipped = r & bounds;
                if (clipped.width >= 2 && clipped.height >= 2) {
                    crops.push_back(m_state->frozenScreen(clipped).clone());
                }
            }
            if (crops.empty()) return;
            const auto initialMode = c.horizontal
                ? CollageLayoutMode::Horizontal
                : CollageLayoutMode::Vertical;
            if (m_cancelCb) m_cancelCb();
            tools3000::core::MainThreadDispatcher::instance().post(
                [imgs = std::move(crops), initialMode]() mutable {
                    CollageEditorWindow::instance().openWithImages(std::move(imgs), initialMode);
                });
            return;
        }
        case 7: if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Pin}); return;
        default: break;
        }
        refresh();
    };
    switch (msg) {
    case WM_SETCURSOR:
        return false; // Normal mouse handling queries the current client position.
    case WM_MOUSEMOVE: {
        const int previous = c.hover;
        trackPointer();
        if (c.dragging) {
            c.end = pt;
            refresh();
        } else if (previous != c.hover) {
            refresh();
        }
        return true;
    }
    case WM_LBUTTONDBLCLK:
    case WM_LBUTTONDOWN:
        c.pressed = c.hit(pt);
        if (c.pressed < 0) {
            c.start = c.end = pt;
            c.dragging = true;
            c.rejected = false;
        }
        if (GetCapture() != hwnd) SetCapture(hwnd);
        trackPointer();
        refresh();
        return true;
    case WM_LBUTTONUP: {
        const int pressed = c.pressed;
        c.pressed = -1;
        if (c.dragging) {
            c.end = pt;
            c.finishDrag(frame);
            LOG_DEBUG("[Collage] finishDrag: regions={} rejected={}", c.regions.size(), c.rejected);
        }
        trackPointer();
        // The overlay owns capture for the whole F1 session, including the
        // interval between regions. Its close path releases capture.
        if (pressed >= 0 && c.hit(pt) == pressed) perform(pressed);
        else refresh();
        return true;
    }
    case WM_CANCELMODE:
    case WM_CAPTURECHANGED: {
        // 自身重新 SetCapture(hwnd) 或重入切换捕获时绝不误取消当前拼图拖拽
        if (msg == WM_CAPTURECHANGED &&
            !CaptureCollage::shouldCancelOnCaptureChanged(
                static_cast<uintptr_t>(pos), reinterpret_cast<uintptr_t>(hwnd))) {
            return true;
        }
        c.pressed = -1;
        if (c.dragging) {
            LOG_DEBUG("[Collage] capture lost/cancelled (msg={}), undoing drag", msg);
            c.undo();
        }
        if (msg == WM_CANCELMODE && GetCapture() == hwnd) ReleaseCapture();
        refresh();
        return true;
    }
    case WM_RBUTTONUP:
        if (!c.dragging && c.pressed < 0) {
            trackPointer();
            if (c.hit(pt) == 2 && c.regions.size() >= 2) triggerQuickSave();
            else perform(1);
        }
        return true;
    case WM_SYSKEYDOWN:
    case WM_KEYDOWN: {
        if (pos & (1LL << 30)) return true;
        const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
        if (key == VK_ESCAPE) {
            c.dragging = false;
            c.pressed = -1;
            perform(3);
        } else if (!c.dragging && c.pressed < 0) {
            const auto down = [](int vk){ return (GetKeyState(vk)&0x8000)!=0; };
            if (key == VK_SPACE && !ctrl && !down(VK_SHIFT) && !down(VK_MENU) && !down(VK_LWIN) && !down(VK_RWIN)) {
                perform(6);
                return true;
            }
            if (auto* cmd = bindings::match(bindings::Scope::Collage,key,ctrl,down(VK_SHIFT),
                    down(VK_MENU),down(VK_LWIN)||down(VK_RWIN))) {
                if (cmd->id=="join.axis") perform(0);
                else if (cmd->id=="join.undo") perform(1);
                else if (cmd->id=="join.done" || cmd->id=="join.copy") perform(4);
                else if (cmd->id=="join.save") perform(2);
                else if (cmd->id=="join.quick" && c.regions.size()>=2) triggerQuickSave();
            }
        }
        return true;
    }
    default:
        return msg == WM_CHAR || msg == WM_KEYUP || (msg >= WM_MOUSEFIRST && msg <= WM_MOUSELAST);
    }
}

} // namespace tools3000::capture
