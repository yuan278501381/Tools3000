#include "capture/editor/CaptureInputInternal.h"
#include "capture/core/CaptureBindings.h"
#include "capture/core/CaptureToolbarConfig.h"
#include "capture/editor/CaptureToolbarLayout.h"
#include "capture/editor/CaptureToolbarCustomizer.h"
#include "capture/core/CaptureInteractionPolicy.h"
#include "capture/editor/CaptureToolbarAccessibility.h"
#include "core/i18n/UiI18n.h"

namespace tools3000::capture {
using namespace input_detail;

bool CaptureInput::handleToolbarPanelClick(POINT point, bool release) {
    auto* panelPtr = m_state->activePopupMut<ToolbarCustomizerPopoverState>();
    if (!panelPtr) return false;
    auto& panel = *panelPtr;
    if (!panel.more && !release && isPointInsideRectF(point,panel.editRect)) {
        (void)markCaptureToolbarShortcutsHintSeen();
        auto a = panel.anchorRect;
        RECT anchor{LONG(a.left),LONG(a.top),LONG(a.right),LONG(a.bottom)};
        MapWindowPoints(m_hwnd,nullptr,reinterpret_cast<POINT*>(&anchor),2);
        closeToolbarCustomizerPopover(*m_state);
        m_renderer->invalidate();
        bindings::open(m_hwnd,bindings::Scope::Shot,anchor);
        return true;
    }
    if (panel.more && !release && isPointInsideRectF(point, panel.editRect)) {
        const auto anchor = panel.anchorRect;
        openToolbarCustomizerPopover(*m_state, anchor, m_state->toolbarLayoutSurface, &m_state->toolbarLayoutViewport);
        updateHoverCursor(point);
        m_renderer->invalidate();
        return true;
    }
    if (panel.more && release) {
        const int index = panel.dragSourceIndex;
        ToolbarButton tool{};
        const bool invoke = index >= 0 && static_cast<size_t>(index) < panel.rows.size() &&
            isPointInsideRectF(point, panel.rows[index].rowRect) &&
            captureToolForId(*m_state, panel.rows[index].id, tool);
        closeToolbarCustomizerPopover(*m_state);
        m_renderer->invalidate();
        updateHoverCursor(point);
        if (invoke && isToolbarButtonEnabled(tool, *m_state)) executeToolbarCommand(tool, true);
        return true;
    }

    bool changed = false, redraw = false;
    const bool consumed = release
        ? handleToolbarCustomizerMouseUp(*m_state, point, changed, redraw)
        : handleToolbarCustomizerMouseDown(*m_state, point, changed, redraw);
    if (changed) {
        m_state->toolbarLayoutValid = false;
        m_state->hasLockedToolbarAnchor = false;
        rebuildToolbarButtons(currentSelectionRect());
        refreshToolbarCustomizerLayout(*m_state, m_state->toolbarLayoutSurface, &m_state->toolbarLayoutViewport);
    }
    if (redraw) m_renderer->invalidate();
    if (consumed) updateHoverCursor(point);
    return consumed;
}

} // namespace tools3000::capture
