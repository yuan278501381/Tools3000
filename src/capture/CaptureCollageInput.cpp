// ─────────────────────────────────────────────────────────────────────────────
// CaptureCollageInput.cpp — 多区拼图选区采集与交互事件处理子模块
// ─────────────────────────────────────────────────────────────────────────────

#include <windowsx.h>
#include "capture/CaptureInputInternal.h"
#include "capture/ShortcutHintOverlay.h"

namespace tools3000::capture {

void CaptureInput::startCollage(const POINT* dragOrigin) {
    auto& c = m_state->collage;
    const auto a = m_state->dragStart;
    const auto b = m_state->dragEnd;
    c = {};
    c.enabled = true;
    c.regions.emplace_back(cv::Point(a.x, a.y), cv::Point(b.x, b.y));
    ShortcutHintOverlay::instance().hide();
    if (dragOrigin) {
        c.start = c.end = cv::Point(dragOrigin->x, dragOrigin->y);
        c.dragging = true;
        SetCapture(m_hwnd);
    }
    SetCursor(LoadCursor(nullptr, IDC_CROSS));
    m_renderer->invalidate();
}

bool CaptureInput::handleCollageMessage(HWND hwnd, UINT msg, WPARAM key, LPARAM pos) {
    auto& c = m_state->collage;
    const cv::Point pt(GET_X_LPARAM(pos), GET_Y_LPARAM(pos));
    const auto frame = m_state->frozenScreen.size();
    const auto refresh = [&] {
        if (!c.active()) {
            m_state->toolbarLayoutValid = false;
            syncShortcutHintContext();
        }
        m_renderer->invalidate();
    };
    const auto perform = [&](int button) {
        if (c.regions.size() < 2 && (button == 2 || button == 4)) return;
        switch (button) {
        case 0:
            c.rejected = c.outputSize(frame, !c.horizontal).empty();
            if (!c.rejected) c.horizontal = !c.horizontal;
            break;
        case 1: c.undo(); break;
        case 2: triggerSaveSelectionAs(hwnd); return;
        case 3: c.regions.clear(); break;
        case 4: if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Copy}); return;
        default: break;
        }
        refresh();
    };
    switch (msg) {
    case WM_SETCURSOR:
        SetCursor(LoadCursor(nullptr, c.hover >= 0 && !c.dragging ? IDC_HAND : IDC_CROSS));
        return true;
    case WM_MOUSEMOVE:
        if (c.dragging) {
            c.end = pt;
            refresh();
        } else if (const int next = c.hit(pt); next != c.hover) {
            c.hover = next;
            SetCursor(LoadCursor(nullptr, next >= 0 ? IDC_HAND : IDC_CROSS));
            refresh();
        }
        return true;
    case WM_LBUTTONDBLCLK:
    case WM_LBUTTONDOWN:
        c.pressed = c.hit(pt);
        if (c.pressed < 0) {
            c.start = c.end = pt;
            c.dragging = true;
            c.rejected = false;
        }
        SetCapture(hwnd);
        refresh();
        return true;
    case WM_LBUTTONUP: {
        const int pressed = c.pressed;
        c.pressed = -1;
        if (c.dragging) {
            c.end = pt;
            c.finishDrag(frame);
        }
        if (GetCapture() == hwnd) ReleaseCapture();
        if (pressed >= 0 && c.hit(pt) == pressed) perform(pressed);
        else refresh();
        return true;
    }
    case WM_CANCELMODE:
    case WM_CAPTURECHANGED:
        c.pressed = -1;
        if (c.dragging) c.undo();
        if (msg == WM_CANCELMODE && GetCapture() == hwnd) ReleaseCapture();
        refresh();
        return true;
    case WM_RBUTTONUP:
        if (!c.dragging && c.pressed < 0) {
            if (c.hit(pt) == 2 && c.regions.size() >= 2) triggerQuickSave();
            else perform(1);
        }
        return true;
    case WM_KEYDOWN: {
        if (pos & (1LL << 30)) return true;
        const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
        if (key == VK_ESCAPE) {
            c.dragging = false;
            c.pressed = -1;
            if (GetCapture() == hwnd) ReleaseCapture();
            perform(3);
        } else if (!c.dragging && c.pressed < 0) {
            if (key == VK_TAB) perform(0);
            else if ((ctrl && key == 'Z') || key == VK_BACK) perform(1);
            else if (key == VK_RETURN || (ctrl && key == 'C')) perform(4);
            else if (ctrl && key == 'S' && c.regions.size() >= 2) {
                if (GetKeyState(VK_SHIFT) & 0x8000) triggerQuickSave();
                else perform(2);
            }
        }
        return true;
    }
    default:
        return msg == WM_CHAR || msg == WM_KEYUP || (msg >= WM_MOUSEFIRST && msg <= WM_MOUSELAST);
    }
}

} // namespace tools3000::capture
