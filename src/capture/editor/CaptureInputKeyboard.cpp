// ─────────────────────────────────────────────────────────────────────────────
// CaptureInputKeyboard.cpp — 截图键盘快捷键、IME 输入法、滚轮与渲染定时器消息子模块
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureBindings.h"
#include <algorithm>
#include "core/i18n/UiI18n.h"
#include <windowsx.h>
#include "capture/editor/CaptureInputInternal.h"
#include "capture/core/NumberBadgeMetrics.h"
#include "capture/editor/CaptureOverlay.h"
#include "capture/core/CaptureHistory.h"
#include "capture/editor/CaptureHistoryRecallHelper.h"
#include "capture/core/CaptureRegionHistory.h"
#include "capture/core/ClipboardUtils.h"
#include "capture/pin/PinWindow.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/editor/ScrollCaptureOverlay.h"
#include "capture/editor/ScrollCaptureEditorOverlay.h"
#include "capture/core/ShortcutHintOverlay.h"
#include "capture/core/CornerRadiusHelper.h"
#include "capture/editor/CaptureToolbarLayout.h"
#include "capture/editor/CaptureToolbarCustomizer.h"
#include "capture/editor/CaptureToolbarAccessibility.h"
#include "capture/core/CaptureDetectionMotion.h"
#include "capture/core/CaptureSelectionGeometry.h"
#include "capture/core/CaptureInteractionPolicy.h"
#include "capture/core/CaptureShortcutPolicy.h"
#include "capture/core/CaptureActionShortcutsConfig.h"
#include "capture/core/CaptureTextEditor.h"
#include "capture/editor/CaptureDropdownMenu.h"
#include "capture/core/CaptureMarkupPreferences.h"
#include "capture/core/CaptureHudPalette.h"
#include "capture/core/MarkupBaseHelper.h"
#include "capture/core/MarkupTransform2D.h"
#include "capture/core/WatermarkRenderer.h"
#include "capture/core/TextAnnotationHelper.h"
#include "ocr/OcrEngine.h"
#include "core/config/ConfigManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/accessibility/OverlayAnnouncement.h"
#include "core/logger/Logger.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"
#include "core/events/EventBus.h"
#include <windows.h>
#include <dwmapi.h>
#include <commdlg.h>
#include <imm.h>
#include <array>
#include <cwchar>
#include <cwctype>
#include <cmath>
#include <filesystem>

namespace tools3000::capture {

using namespace input_detail;

bool CaptureInput::applyExplicitRegionSelection(
    HWND hwnd,
    const RECT& rawScreenRect,
    const std::string& labelUtf8) {
    if (!m_state || !m_renderer) {
        return false;
    }

    const POINT org = m_state->resolveLogicalOrigin(hwnd);
    const int originX = org.x;
    const int originY = org.y;
    const auto canvasSz = m_renderer->logicalCanvasSize();
    int surfaceW = !m_state->frozenScreen.empty()
        ? m_state->frozenScreen.cols
        : (canvasSz.width > 0.5f ? static_cast<int>(std::lround(canvasSz.width)) : GetSystemMetrics(SM_CXVIRTUALSCREEN));
    int surfaceH = !m_state->frozenScreen.empty()
        ? m_state->frozenScreen.rows
        : (canvasSz.height > 0.5f ? static_cast<int>(std::lround(canvasSz.height)) : GetSystemMetrics(SM_CYVIRTUALSCREEN));

    if (surfaceW < CaptureRegionHistory::kMinDimension ||
        surfaceH < CaptureRegionHistory::kMinDimension) {
        return false;
    }

    const RECT virtualBounds{originX, originY, originX + surfaceW, originY + surfaceH};
    const RECT primaryBounds{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    RECT screenRect{};
    if (!CaptureRegionHistory::sanitizeToBounds(rawScreenRect, virtualBounds, screenRect, &primaryBounds)) {
        return false;
    }

    const LONG localLeft = std::clamp<LONG>(screenRect.left - originX, 0, surfaceW);
    const LONG localTop = std::clamp<LONG>(screenRect.top - originY, 0, surfaceH);
    const LONG localRight = std::clamp<LONG>(screenRect.right - originX, 0, surfaceW);
    const LONG localBottom = std::clamp<LONG>(screenRect.bottom - originY, 0, surfaceH);
    if ((localRight - localLeft) < CaptureRegionHistory::kMinDimension ||
        (localBottom - localTop) < CaptureRegionHistory::kMinDimension) {
        return false;
    }

    if (HMONITOR hMon = MonitorFromRect(&screenRect, MONITOR_DEFAULTTONEAREST)) {
        const float newScale = tools3000::core::WinUtils::getUiScaleForMonitor(hMon);
        if (std::abs(newScale - m_state->dpiScale) >= 0.01f) {
            m_state->dpiScale = newScale;
            if (!m_renderer->updateDpiScale(newScale)) {
                LOG_WARN("Failed to update capture overlay DPI resources for explicit region: dpi={}",
                         static_cast<UINT>(std::lround(newScale * 96.0f)));
            }
        }
    }

    closeAllCapturePopups(*m_state, false);
    if (m_state->activeElement) {
        m_state->activeElement->isActive = false;
        m_state->activeElement->isEditing = false;
        if (m_state->activeElement->tool == MarkupTool::Text &&
            m_state->activeElement->text.empty()) {
            m_state->markup.removeElement(m_state->activeElement->id);
        }
        m_state->activeElement = nullptr;
        resetCoalescedUndo(*m_state);
    }

    m_state->dragging = false;
    m_state->isMarking = false;
    m_state->isManipulating = false;
    m_state->hasManipulateStartElement = false;
    m_state->isAdjustingSelection = false;
    m_state->hasSelAdjustStart = false;
    m_state->isAdjustingCornerRadius = false;
    m_state->isDraggingToolbar = false;
    m_state->isSelectingText = false;
    m_state->isTextMarkupStreaming = false;
    cancelPendingCoarseDetection(hwnd);
    m_state->detectedWindow = {};
    m_state->animDetectedWindowRect = {};
    m_state->targetDetectedWindowRect = {};
    m_state->animVelocity = {};
    m_state->isHierarchyAnimating = false;
    m_lastHierarchyAnimQpc = 0;
    m_state->hierarchyBadgeFadeOutUntil = 0;
    m_state->hierarchyBadgeText.clear();

    m_state->dragStart = {localLeft, localTop};
    m_state->dragEnd = {localRight, localBottom};
    m_state->hasSavedSelectionBeforeInvert = false;
    m_state->hasCustomToolbarPos = false;
    m_state->hasLockedToolbarAnchor = false;
    clearSelectionQrState();
    m_state->state = OverlayState::Selected;
    m_state->isMarkupToolActive = false;
    m_state->toolbarLayoutValid = false;

    prepareMarkupBase();
    rebuildToolbarButtons(currentSelectionRect());

    const bool zh = tools3000::core::isUiLanguageChinese();
    const int selW = static_cast<int>(localRight - localLeft);
    const int selH = static_cast<int>(localBottom - localTop);
    const std::wstring wName = labelUtf8.empty()
        ? std::wstring{}
        : tools3000::core::WinUtils::utf8ToWstring(labelUtf8);
    m_state->loupeToastUntil = GetTickCount() + 1400;
    m_state->loupeToastMessage =
        std::wstring(tools3000::core::trWCstrFor(zh, L"历史选区 ", L"Recent Region ")) +
        (wName.empty() ? L"" : (wName + L" ")) +
        L"(" + std::to_wstring(selW) + L"x" + std::to_wstring(selH) + L")";
    if (hwnd && IsWindow(hwnd)) {
        SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
    }

    m_renderer->markMarkupDirty();
    m_renderer->invalidate();
    updateHoverCursor(m_state->currentCursor);
    syncShortcutHintContext();
    return true;
}

bool CaptureInput::applyHistoryRegionSelection(HWND hwnd, bool stepNewer) {
    if (!m_state || !m_renderer) {
        return false;
    }

    const POINT org = m_state->resolveLogicalOrigin(hwnd);
    const int originX = org.x;
    const int originY = org.y;
    const auto canvasSz = m_renderer->logicalCanvasSize();
    int surfaceW = !m_state->frozenScreen.empty()
        ? m_state->frozenScreen.cols
        : (canvasSz.width > 0.5f ? static_cast<int>(std::lround(canvasSz.width)) : GetSystemMetrics(SM_CXVIRTUALSCREEN));
    int surfaceH = !m_state->frozenScreen.empty()
        ? m_state->frozenScreen.rows
        : (canvasSz.height > 0.5f ? static_cast<int>(std::lround(canvasSz.height)) : GetSystemMetrics(SM_CYVIRTUALSCREEN));

    if (surfaceW < CaptureRegionHistory::kMinDimension ||
        surfaceH < CaptureRegionHistory::kMinDimension) {
        return false;
    }

    const RECT virtualBounds{
        originX,
        originY,
        originX + surfaceW,
        originY + surfaceH
    };
    const RECT primaryBounds{
        0,
        0,
        GetSystemMetrics(SM_CXSCREEN),
        GetSystemMetrics(SM_CYSCREEN)
    };

    auto& history = CaptureRegionHistory::instance();
    RECT screenRect{};
    std::string regionName;
    const bool stepped = stepNewer
        ? history.stepNewer(virtualBounds, screenRect, &primaryBounds, &regionName)
        : history.stepOlder(virtualBounds, screenRect, &primaryBounds, &regionName);
    if (!stepped) {
        return false;
    }

    if (!applyExplicitRegionSelection(hwnd, screenRect, regionName)) {
        return false;
    }

    const bool zh = tools3000::core::isUiLanguageChinese();
    const int curIdx = history.cursorIndex();
    const std::size_t total = history.size();
    const int selW = static_cast<int>(m_state->dragEnd.x - m_state->dragStart.x);
    const int selH = static_cast<int>(m_state->dragEnd.y - m_state->dragStart.y);
    const std::wstring wName = regionName.empty()
        ? std::wstring{}
        : (L" · " + tools3000::core::WinUtils::utf8ToWstring(regionName));
    m_state->loupeToastUntil = GetTickCount() + 1400;
    m_state->loupeToastMessage =
        std::wstring(tools3000::core::trWCstrFor(zh, L"历史选区 ", L"Recent Region ")) +
        std::to_wstring((curIdx >= 0) ? (curIdx + 1) : 1) + L"/" +
        std::to_wstring((std::max<std::size_t>)(1, total)) +
        wName +
        L" (" + std::to_wstring(selW) + L"x" + std::to_wstring(selH) + L")";
    m_renderer->invalidate();
    return true;
}

void CaptureInput::showNoHistoryRegionToast(HWND hwnd) {
    if (!m_state || !m_renderer) return;
    const bool zh = tools3000::core::isUiLanguageChinese();
    m_state->loupeToastUntil = GetTickCount() + 1200;
    m_state->loupeToastMessage = tools3000::core::trWCstrFor(
        zh, L"暂无历史截图区域", L"No recent capture regions");
    if (hwnd && IsWindow(hwnd)) {
        SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
    }
    m_renderer->invalidate();
}

LRESULT CaptureInput::handleKeyAndWheelMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    switch (msg) {
        case WM_IME_STARTCOMPOSITION: {
            if (this && m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->isEditing) {
                syncImeCompositionWindow(hwnd);
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        }

        case WM_IME_COMPOSITION: {
            if (this && m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->isEditing) {
                if (lParam & GCS_RESULTSTR) {
                    HIMC hImc = ImmGetContext(hwnd);
                    if (hImc) {
                        LONG bytes = ImmGetCompositionStringW(hImc, GCS_RESULTSTR, nullptr, 0);
                        if (bytes > 0) {
                            std::wstring resultStr(bytes / sizeof(wchar_t), L'\0');
                            ImmGetCompositionStringW(hImc, GCS_RESULTSTR, &resultStr[0], bytes);

                            pushCoalescedElementUndo(*m_state, 650);
                            std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(m_state->activeElement->text);
                            CaptureTextEditor::insertText(
                                wstr,
                                m_state->activeElement->textCaret,
                                m_state->activeElement->textSelAnchor,
                                resultStr);
                            m_state->activeElement->text = tools3000::core::WinUtils::wstringToUtf8(wstr);
                            m_state->activeElement->textLastCaretTick = GetTickCount();
                            m_state->textPreferredCaretX = -1.0f;
                            ensureActiveTextBoundsAfterEdit(*m_state->activeElement);
                            m_renderer->markMarkupDirty();
                            m_renderer->invalidate();
                        }
                        ImmReleaseContext(hwnd, hImc);
                        syncImeCompositionWindow(hwnd);
                        return 0; // 消费输入法上屏文字，防止 DefWindowProcW 再次派发导致重复
                    }
                }
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        }

        case WM_IME_CHAR: {
            return 0;
        }

        case WM_CHAR: {
            if (this && m_state->sizeInlineEdit.active) {
                const wchar_t ch = static_cast<wchar_t>(wParam);
                auto& edit = m_state->sizeInlineEdit;
                if (ch >= L'0' && ch <= L'9') {
                    std::wstring& buf = edit.editingHeight ? edit.heightBuf : edit.widthBuf;
                    if (edit.replaceOnFirstDigit) {
                        buf.clear();
                        edit.replaceOnFirstDigit = false;
                    }
                    if (buf.size() < 5u) {
                        buf.push_back(ch);
                    }
                    edit.lastInputTick = GetTickCount();
                    m_renderer->invalidate();
                } else if (ch == L'x' || ch == L'X' || ch == L'*' || ch == L'\u00D7' || ch == L' ' || ch == L',') {
                    if (!edit.editingHeight) {
                        edit.editingHeight = true;
                        edit.replaceOnFirstDigit = true;
                        edit.lastInputTick = GetTickCount();
                        m_renderer->invalidate();
                    }
                }
                return 0;
            }
            if (this && m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->isEditing) {
                wchar_t ch = static_cast<wchar_t>(wParam);
                if (ch == 0x08 || ch == 0x7F) { // Backspace / Ctrl+Backspace
                    std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(m_state->activeElement->text);
                    if (!wstr.empty() || CaptureTextEditor::hasSelection(m_state->activeElement->textCaret, m_state->activeElement->textSelAnchor)) {
                        pushCoalescedElementUndo(*m_state, 650);
                    }
                    if (CaptureTextEditor::backspace(
                            wstr,
                            m_state->activeElement->textCaret,
                            m_state->activeElement->textSelAnchor,
                            ch == 0x7F)) {
                        m_state->activeElement->text = tools3000::core::WinUtils::wstringToUtf8(wstr);
                        ensureActiveTextBoundsAfterEdit(*m_state->activeElement);
                    }
                    m_state->activeElement->textLastCaretTick = GetTickCount();
                    m_state->textPreferredCaretX = -1.0f;
                    syncImeCompositionWindow(hwnd);
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                } else if (ch == 0x0D) { // Enter: 在当前光标处插入换行符（或替换选区为换行）
                    pushCoalescedElementUndo(*m_state, 650);
                    std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(m_state->activeElement->text);
                    CaptureTextEditor::insertText(
                        wstr,
                        m_state->activeElement->textCaret,
                        m_state->activeElement->textSelAnchor,
                        L"\n");
                    m_state->activeElement->text = tools3000::core::WinUtils::wstringToUtf8(wstr);
                    m_state->activeElement->textLastCaretTick = GetTickCount();
                    m_state->textPreferredCaretX = -1.0f;
                    ensureActiveTextBoundsAfterEdit(*m_state->activeElement);
                    syncImeCompositionWindow(hwnd);
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                } else if (ch == 0x0A) { // Ctrl+Enter: 结束文本编辑
                    m_state->activeElement->isEditing = false;
                    m_state->isSelectingText = false;
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                    syncShortcutHintContext();
                } else if (ch >= 0x20 || ch == 0x09) {
                    pushCoalescedElementUndo(*m_state, 650);
                    std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(m_state->activeElement->text);
                    CaptureTextEditor::insertText(
                        wstr,
                        m_state->activeElement->textCaret,
                        m_state->activeElement->textSelAnchor,
                        std::wstring(1, ch));
                    m_state->activeElement->text = tools3000::core::WinUtils::wstringToUtf8(wstr);
                    m_state->activeElement->textLastCaretTick = GetTickCount();
                    m_state->textPreferredCaretX = -1.0f;
                    ensureActiveTextBoundsAfterEdit(*m_state->activeElement);
                    syncImeCompositionWindow(hwnd);
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                }
                return 0;
            }
            break;
        }

        case WM_MOUSEWHEEL: {
            if (!this) break;
            CaptureShortcutPolicy::cancelShiftTapCandidate(m_state->shiftTapCandidate);
            short zDelta = GET_WHEEL_DELTA_WPARAM(wParam);

            // 1. 选区前/未拖拽状态：滚轮切换探测窗口层级 (子控件 <-> 父容器 <-> 顶级窗口 <-> 全屏)
            if (((int)m_state->state.load() == (int)OverlayState::Idle ||
                 (int)m_state->state.load() == (int)OverlayState::Selecting) && !m_state->dragging) {
                if (!m_state->detectedWindowHierarchy.empty()) {
                    if (zDelta != 0) {
                        stepDetectedWindowHierarchy(hwnd, zDelta > 0 ? 1 : -1);
                    }
                    return 0;
                }
            }

            POINT wheelPt = m_state->currentCursor;
            if (lParam != 0) {
                POINT screenWheelPt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                if (m_state->hasLogicalCanvasBounds) {
                    wheelPt = m_state->screenToLogicalPoint(screenWheelPt, hwnd);
                } else if (hwnd && IsWindow(hwnd)) {
                    ScreenToClient(hwnd, &screenWheelPt);
                    wheelPt = screenWheelPt;
                } else {
                    wheelPt = screenWheelPt;
                }
            }

            // 1.5 长下拉菜单（如展开后的系统字体库）优先响应滚轮平滑滚动
            if (auto* dm = m_state->activePopupMut<DropdownMenuState>(); zDelta != 0 && dm && dm->items.size() > 12) {
                const auto& mrc = dm->menuRect;
                if (wheelPt.x >= mrc.left && wheelPt.x <= mrc.right && wheelPt.y >= mrc.top && wheelPt.y <= mrc.bottom) {
                    const int visibleRows = (dm->visibleItemCount > 0) ? dm->visibleItemCount : 12;
                    const int maxOff = (std::max)(0, static_cast<int>(dm->items.size()) - visibleRows);
                    const int step = (zDelta > 0) ? -3 : 3;
                    dm->scrollOffset = std::clamp(dm->scrollOffset + step, 0, maxOff);
                    m_renderer->invalidate();
                    return 0;
                }
            }

            const ToolbarButton* hoveredColorBtn = hitTestToolbar(wheelPt);
            const bool ctrlDown = ((GET_KEYSTATE_WPARAM(wParam) & MK_CONTROL) != 0) ||
                                  ((GetKeyState(VK_CONTROL) & 0x8000) != 0);
            const bool shiftDown = ((GET_KEYSTATE_WPARAM(wParam) & MK_SHIFT) != 0) ||
                                   ((GetKeyState(VK_SHIFT) & 0x8000) != 0);
            const bool ctrlOrShiftWheel = ctrlDown || shiftDown;
            const float wheelDpi = (m_state->dpiScale > 0.0f) ? m_state->dpiScale : 1.0f;

            if (zDelta != 0 && hoveredColorBtn != nullptr &&
                (hoveredColorBtn->command == ToolbarCommand::ChooseCustomColor ||
                 hoveredColorBtn->command == ToolbarCommand::SelectColor)) {
                const int delta = (zDelta > 0) ? 1 : -1;
                pushCoalescedElementUndo(*m_state, 450);
                adjustPaletteColorByWheel(*m_state, hoveredColorBtn->tool, delta, ctrlDown);
                m_renderer->markMarkupDirty();
                m_renderer->invalidate();
                return 0;
            }

            auto showWheelFeedbackToast = [&](const std::wstring& msg) {
                if (msg.empty()) return;
                m_state->loupeToastMessage = msg;
                m_state->loupeToastUntil = GetTickCount() + 950;
                if (hwnd && IsWindow(hwnd)) {
                    SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                }
            };

            const ToolbarButton* wheelBtn = hoveredColorBtn ? hoveredColorBtn : hitTestToolbar(wheelPt);
            bool runAttributeAdjustment = false;
            bool wheelOnActiveElement = false;

            if (m_state->isLongImageMode()) {
                const auto route = resolveLongImageWheelRoute(
                    *m_state, wheelPt, wheelBtn != nullptr, ctrlDown, shiftDown);
                if (route == LongImageWheelRoute::CanvasZoom ||
                    route == LongImageWheelRoute::CanvasScrollHorizontal ||
                    route == LongImageWheelRoute::CanvasScrollVertical) {
                    const float wx = static_cast<float>(wheelPt.x);
                    const float wy = static_cast<float>(wheelPt.y);
                    if (route == LongImageWheelRoute::CanvasZoom) {
                        const auto anchorDoc = m_state->screenToDoc(wx, wy);
                        const float factor = (zDelta > 0) ? 1.15f : (1.0f / 1.15f);
                        const float newZoom = std::clamp(m_state->longCanvas.zoom * factor, 0.15f, 4.0f);
                        m_state->longCanvas.zoom = newZoom;
                        const auto& stg = m_state->longCanvas.stageRect;
                        const float pad = 20.0f * wheelDpi;
                        m_state->longCanvas.scrollX = stg.left + pad + anchorDoc.x * newZoom - wx;
                        m_state->longCanvas.scrollY = stg.top + pad + anchorDoc.y * newZoom - wy;
                        m_state->clampLongCanvasScroll();
                    } else if (route == LongImageWheelRoute::CanvasScrollHorizontal) {
                        m_state->longCanvas.scrollX -= (static_cast<float>(zDelta) / 120.0f) * 148.0f * wheelDpi;
                        m_state->clampLongCanvasScroll();
                    } else {
                        m_state->longCanvas.scrollY -= (static_cast<float>(zDelta) / 120.0f) * 148.0f * wheelDpi;
                        m_state->clampLongCanvasScroll();
                    }
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }
                if ((route == LongImageWheelRoute::ActiveMagnifier ||
                     route == LongImageWheelRoute::ActiveElementAttribute) &&
                    m_state->activeElement && zDelta != 0) {
                    const int delta = (zDelta > 0) ? 1 : -1;
                    pushCoalescedElementUndo(*m_state, 450);
                    const auto outcome = applyWheelAdjustmentToActiveElement(
                        *m_state, *m_state->activeElement, delta, shiftDown, wheelDpi);
                    if (outcome.kind == WheelAdjustedKind::SpotlightDim) {
                        tools3000::core::ConfigManager::instance().set<int>(
                            "/capture/markup/spotlightDim", outcome.intValue);
                    } else if (outcome.kind == WheelAdjustedKind::TextFontSize) {
                        ensureActiveTextBoundsAfterEdit(*m_state->activeElement);
                        tools3000::core::ConfigManager::instance().set<double>(
                            "/capture/markup/text/fontSize", static_cast<double>(outcome.floatValue));
                    }
                    const bool zh = tools3000::core::isUiLanguageChinese();
                    switch (outcome.kind) {
                        case WheelAdjustedKind::MagnifierRadius:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"放大镜半径: ", L"Magnifier Radius: ")) +
                                std::to_wstring(outcome.intValue) + L" px");
                            break;
                        case WheelAdjustedKind::MagnifierScale: {
                            wchar_t scaleBuf[32]{};
                            swprintf_s(scaleBuf, L"%.2fx", outcome.floatValue);
                            showWheelFeedbackToast((tools3000::core::trWCstrFor(zh, L"放大倍率: ", L"Magnifier: ")) + std::wstring(scaleBuf));
                            break;
                        }
                        case WheelAdjustedKind::CornerRadius:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"圆角半径: ", L"Corner Radius: ")) +
                                std::to_wstring(outcome.intValue) + L" px");
                            break;
                        case WheelAdjustedKind::SpotlightDim:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"聚光灯暗度: ", L"Spotlight Dim: ")) +
                                std::to_wstring(outcome.intValue) + L"%");
                            break;
                        case WheelAdjustedKind::TextFontSize:
                        case WheelAdjustedKind::TextReplaceFontSize:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"文字字号: ", L"Font Size: ")) +
                                std::to_wstring(outcome.intValue) + L" px");
                            break;
                        case WheelAdjustedKind::StepSize:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"序号大小: ", L"Step Size: ")) + std::to_wstring(outcome.intValue));
                            break;
                        case WheelAdjustedKind::MosaicSize:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"马赛克强度: ", L"Mosaic Size: ")) +
                                std::to_wstring(outcome.intValue) + L" px");
                            break;
                        case WheelAdjustedKind::BlurStrength:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"模糊强度: ", L"Blur Strength: ")) +
                                std::to_wstring(outcome.intValue) + L" px");
                            break;
                        case WheelAdjustedKind::InpaintRadius:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"消除笔半径: ", L"Inpaint Radius: ")) +
                                std::to_wstring(outcome.intValue) + L" px");
                            break;
                        case WheelAdjustedKind::WatermarkSize:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"水印大小: ", L"Watermark Size: ")) +
                                std::to_wstring(outcome.intValue) + L" px");
                            break;
                        case WheelAdjustedKind::StrokeWidth:
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"线条粗细: ", L"Stroke Width: ")) +
                                std::to_wstring(outcome.intValue) + L" px");
                            break;
                        case WheelAdjustedKind::None:
                        default:
                            break;
                    }
                    saveUserMarkupPreferences(*m_state);
                    m_renderer->markMarkupDirty();
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }
                if (zDelta != 0) {
                    runAttributeAdjustment = true;
                    wheelOnActiveElement = false;
                }
            } else {
                MarkupElement* hoveredMag = isPointInSelection(wheelPt)
                    ? findHoveredMagnifierElement(*m_state, toMarkupPoint(wheelPt))
                    : nullptr;

                if (hoveredMag != nullptr ||
                    (!m_state->isMarkupToolActive && m_state->activeElement &&
                     m_state->activeElement->tool == MarkupTool::Magnifier)) {
                    MarkupElement* targetMag = hoveredMag ? hoveredMag : m_state->activeElement;
                    if (m_state->activeElement && m_state->activeElement != targetMag) {
                        m_state->activeElement->isActive = false;
                        m_state->activeElement->isEditing = false;
                    }
                    m_state->activeElement = targetMag;
                    targetMag->isActive = true;
                    pushCoalescedElementUndo(*m_state, 450);
                    if (ctrlOrShiftWheel) {
                        const int stepPx = (std::max)(4, static_cast<int>(std::lround(6.0f * wheelDpi)));
                        const int minR = static_cast<int>(std::lround(24.0f * wheelDpi));
                        const int oldRx = targetMag->effectiveMagnifierRx();
                        const int oldRy = targetMag->effectiveMagnifierRy();
                        const int deltaR = (zDelta > 0) ? stepPx : -stepPx;
                        targetMag->magnifierRadius = std::clamp(oldRx + deltaR, minR, 420);
                        targetMag->magnifierRadiusY = std::clamp(oldRy + deltaR, minR, 420);
                    } else {
                        targetMag->magnifierScale = std::clamp(
                            targetMag->magnifierScale + ((zDelta > 0) ? 0.25f : -0.25f), 1.5f, 6.0f);
                        m_state->dynamicMagnifierScale = targetMag->magnifierScale;
                    }
                    saveUserMarkupPreferences(*m_state);
                    m_renderer->markMarkupDirty();
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }
                if (m_state->isMarkupToolActive && m_state->currentTool == MarkupTool::Magnifier &&
                    !m_state->isMarking && !m_state->isManipulating) {
                    if (ctrlOrShiftWheel) {
                        m_state->dynamicMagnifierRadius = std::clamp(
                            m_state->dynamicMagnifierRadius + ((zDelta > 0) ? 6 : -6), 28, 240);
                    } else {
                        m_state->dynamicMagnifierScale = std::clamp(
                            m_state->dynamicMagnifierScale + ((zDelta > 0) ? 0.25f : -0.25f), 1.5f, 6.0f);
                    }
                    saveUserMarkupPreferences(*m_state);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }
                const auto* activeSliderPre = m_state->activePopupAs<SliderPopupState>();
                const SliderPopupType sliderTypePre = activeSliderPre ? activeSliderPre->type : SliderPopupType::None;
                const bool activeSupportsWheel =
                    (m_state->activeElement != nullptr && m_state->activeElement->isActive &&
                     supportsWheelAttributeAdjustment(m_state->activeElement->tool) &&
                     m_state->activeElement->tool != MarkupTool::Magnifier);
                runAttributeAdjustment =
                    (zDelta != 0) &&
                    (sliderTypePre != SliderPopupType::None || wheelBtn != nullptr ||
                     ((int)m_state->state.load() == (int)OverlayState::Selected &&
                      ((supportsWheelAttributeAdjustment(m_state->currentTool) &&
                        m_state->currentTool != MarkupTool::Magnifier) ||
                       activeSupportsWheel)));
                wheelOnActiveElement = (sliderTypePre == SliderPopupType::None && wheelBtn == nullptr && activeSupportsWheel);
            }

            if (runAttributeAdjustment) {
                const auto* activeSlider = m_state->activePopupAs<SliderPopupState>();
                const SliderPopupType sliderType = activeSlider ? activeSlider->type : SliderPopupType::None;
                const int delta = (zDelta > 0) ? 1 : -1;
                const bool showWheelToast = m_state->isLongImageMode() && wheelOnActiveElement;
                const bool zh = showWheelToast ? tools3000::core::isUiLanguageChinese() : false;
                const ToolbarCommand wheelCmd = wheelBtn ? wheelBtn->command : ToolbarCommand::SelectTool;
                const MarkupTool effectiveTool =
                    (wheelOnActiveElement && m_state->activeElement != nullptr)
                        ? m_state->activeElement->tool
                        : m_state->currentTool;

                if (wheelCmd == ToolbarCommand::CycleBeautyRadius) {
                    float newRad = std::clamp(m_state->beautyShell.cornerRadius + static_cast<float>(delta * 2), 0.0f, 32.0f);
                    m_state->beautyShell.cornerRadius = newRad;
                    tools3000::core::ConfigManager::instance().set<int>(
                        "/capture/beautyShellRadius", static_cast<int>(std::round(newRad)));
                    prepareMarkupBase();
                } else if (sliderType == SliderPopupType::SelectionCornerRadius ||
                           wheelCmd == ToolbarCommand::SideToggleCornerRadius ||
                           wheelCmd == ToolbarCommand::ToggleCornerRadius) {
                    if (m_state->beautyShell.enabled) {
                        float newRad = std::clamp(m_state->beautyShell.cornerRadius + static_cast<float>(delta * 2), 0.0f, 32.0f);
                        m_state->beautyShell.cornerRadius = newRad;
                        tools3000::core::ConfigManager::instance().set<int>(
                            "/capture/beautyShellRadius", static_cast<int>(std::round(newRad)));
                    } else {
                        float newRad = std::clamp(m_state->cornerRadius + static_cast<float>(delta * 2), 0.0f, 80.0f);
                        m_state->cornerRadius = newRad;
                        tools3000::core::ConfigManager::instance().set<double>(
                            "/screenshot/cornerRadius", static_cast<double>(newRad));
                    }
                    prepareMarkupBase();
                } else if (sliderType == SliderPopupType::CornerRadius ||
                           wheelCmd == ToolbarCommand::CycleElementCornerRadius ||
                           (shiftDown && (!wheelOnActiveElement || supportsWheelCornerRadiusAdjustment(effectiveTool)))) {
                    const float baseRad = (m_state->activeElement && supportsWheelCornerRadiusAdjustment(m_state->activeElement->tool))
                        ? m_state->activeElement->cornerRadius
                        : m_state->currentElementCornerRadius;
                    const float newRad = std::clamp(baseRad + static_cast<float>(delta * 2), 0.0f, 40.0f);
                    m_state->currentElementCornerRadius = newRad;
                    if (m_state->activeElement) {
                        pushCoalescedElementUndo(*m_state, 450);
                        m_state->activeElement->cornerRadius = newRad;
                    }
                    if (showWheelToast) {
                        showWheelFeedbackToast(
                            (tools3000::core::trWCstrFor(zh, L"圆角半径: ", L"Corner Radius: ")) +
                            std::to_wstring(static_cast<int>(std::lround(newRad))) + L" px");
                    }
                } else if (sliderType == SliderPopupType::SpotlightDim ||
                           wheelCmd == ToolbarCommand::CycleSpotlightDim ||
                           (wheelCmd != ToolbarCommand::CycleStrokeWidth && effectiveTool == MarkupTool::Spotlight)) {
                    const float baseAlpha = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Spotlight)
                        ? m_state->activeElement->spotlightDimAlpha
                        : m_state->currentSpotlightDimAlpha;
                    const int curPct = static_cast<int>(std::round(baseAlpha * 100.0f));
                    const int newPct = std::clamp(curPct + delta * 3, 15, 85);
                    m_state->currentSpotlightDimAlpha = static_cast<float>(newPct) / 100.0f;
                    tools3000::core::ConfigManager::instance().set<int>("/capture/markup/spotlightDim", newPct);
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Spotlight) {
                        pushCoalescedElementUndo(*m_state, 450);
                        m_state->activeElement->spotlightDimAlpha = m_state->currentSpotlightDimAlpha;
                    }
                    if (showWheelToast) {
                        showWheelFeedbackToast(
                            (tools3000::core::trWCstrFor(zh, L"聚光灯暗度: ", L"Spotlight Dim: ")) +
                            std::to_wstring(newPct) + L"%");
                    }
                } else if (sliderType == SliderPopupType::OutlineWidth ||
                           wheelCmd == ToolbarCommand::ToggleTextOutline ||
                           (wheelCmd == ToolbarCommand::SelectColorChannel && wheelBtn != nullptr &&
                            wheelBtn->tool == MarkupTool::Arrow && wheelBtn->intParam == 1) ||
                           (wheelCmd == ToolbarCommand::SelectTextColorTarget && wheelBtn != nullptr &&
                            (wheelBtn->intParam == static_cast<int>(TextColorTarget::Outline) ||
                             wheelBtn->intParam == static_cast<int>(TextColorTarget::BoxBorder)))) {
                    if (wheelCmd == ToolbarCommand::SelectTextColorTarget && wheelBtn != nullptr &&
                        wheelBtn->intParam == static_cast<int>(TextColorTarget::BoxBorder)) {
                        const float curBw = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text)
                            ? m_state->activeElement->textBoxBorderWidth
                            : m_state->currentTextBoxBorderWidth;
                        const float newBw = std::clamp(std::round(curBw) + static_cast<float>(delta), 1.0f, 8.0f);
                        m_state->currentTextBoxBorderWidth = newBw;
                        tools3000::core::ConfigManager::instance().set<double>("/capture/markup/text/boxBorderWidth", static_cast<double>(newBw));
                        if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                            pushCoalescedElementUndo(*m_state, 450);
                            m_state->activeElement->textBoxBorderWidth = newBw;
                            if (m_state->activeElement->isCurvedText) m_state->activeElement->curvedTextShowPath = true;
                            else m_state->activeElement->textBoxBorder = true;
                            m_state->activeElement->textRenderSize = cv::Size(0, 0);
                        }
                        if (showWheelToast) {
                            const std::wstring wStr = std::to_wstring(static_cast<int>(std::lround(newBw)));
                            showWheelFeedbackToast(tools3000::core::trFmtW(L"外框/底线粗细: {0} px", L"Border/Line Width: {0} px", {wStr}));
                        }
                    } else if (effectiveTool == MarkupTool::Arrow) {
                        const int curOutW = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Arrow)
                            ? (m_state->activeElement->hasCustomOutline
                                   ? static_cast<int>(std::round(m_state->activeElement->outlineThickness))
                                   : 0)
                            : m_state->currentArrowOutlineWidth;
                        const int newOutW = std::clamp(curOutW + delta, 0, 12);
                        m_state->currentArrowOutlineWidth = newOutW;
                        if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Arrow) {
                            pushCoalescedElementUndo(*m_state, 450);
                            m_state->activeElement->outlineThickness = static_cast<float>(newOutW);
                            m_state->activeElement->hasCustomOutline = (newOutW > 0);
                            if (newOutW > 0 && m_state->activeElement->textOutlineColor.isAuto()) {
                                m_state->activeElement->textOutlineColor = m_state->currentArrowOutlineColor;
                            }
                        }
                        if (showWheelToast) {
                            const std::wstring wStr = std::to_wstring(newOutW);
                            showWheelFeedbackToast(tools3000::core::trFmtW(L"箭头描边粗细: {0} px", L"Arrow Outline Width: {0} px", {wStr}));
                        }
                    } else if (effectiveTool == MarkupTool::Rectangle || effectiveTool == MarkupTool::Ellipse) {
                        const int curOutW = (m_state->activeElement && m_state->activeElement->hasCustomOutline)
                            ? static_cast<int>(std::round(m_state->activeElement->outlineThickness))
                            : m_state->currentShapeBorderWidth;
                        const int newOutW = std::clamp(curOutW + delta, 0, 12);
                        m_state->currentShapeBorderWidth = newOutW;
                        if (m_state->activeElement &&
                            (m_state->activeElement->tool == MarkupTool::Rectangle ||
                             m_state->activeElement->tool == MarkupTool::Ellipse)) {
                            pushCoalescedElementUndo(*m_state, 450);
                            m_state->activeElement->outlineThickness = static_cast<float>(newOutW);
                            m_state->activeElement->hasCustomOutline = true;
                        }
                        if (showWheelToast) {
                            const std::wstring wStr = std::to_wstring(newOutW);
                            showWheelFeedbackToast(tools3000::core::trFmtW(L"边框粗细: {0} px", L"Border Width: {0} px", {wStr}));
                        }
                    } else {
                        const int curOutW = (m_state->activeElement && m_state->activeElement->hasCustomOutline)
                            ? static_cast<int>(std::round(m_state->activeElement->outlineThickness))
                            : m_state->currentOutlineWidth;
                        const int newOutW = std::clamp(curOutW + delta, 0, 12);
                        m_state->currentOutlineWidth = newOutW;
                        if (effectiveTool == MarkupTool::Text) {
                            m_state->currentTextOutline = (newOutW > 0);
                        }
                        if (m_state->activeElement) {
                            pushCoalescedElementUndo(*m_state, 450);
                            m_state->activeElement->outlineThickness = static_cast<float>(newOutW);
                            m_state->activeElement->hasCustomOutline = true;
                            m_state->activeElement->textOutline = (newOutW > 0);
                            if (m_state->activeElement->tool == MarkupTool::Text) {
                                m_state->activeElement->textRenderSize = cv::Size(0, 0);
                            }
                        }
                        if (showWheelToast && effectiveTool == MarkupTool::Text) {
                            const std::wstring wStr = std::to_wstring(newOutW);
                            showWheelFeedbackToast(tools3000::core::trFmtW(L"文字描边粗细: {0} px", L"Text Outline Width: {0} px", {wStr}));
                        }
                    }
                } else if (effectiveTool == MarkupTool::Magnifier &&
                           sliderType == SliderPopupType::None &&
                           wheelCmd != ToolbarCommand::CycleStrokeWidth) {
                    if (ctrlOrShiftWheel) {
                        m_state->dynamicMagnifierRadius = std::clamp(
                            m_state->dynamicMagnifierRadius + ((zDelta > 0) ? 6 : -6), 28, 240);
                    } else {
                        m_state->dynamicMagnifierScale = std::clamp(
                            m_state->dynamicMagnifierScale + ((zDelta > 0) ? 0.25f : -0.25f), 1.5f, 6.0f);
                    }
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Magnifier) {
                        pushCoalescedElementUndo(*m_state, 450);
                        if (ctrlOrShiftWheel) {
                            const int stepPx = (std::max)(4, static_cast<int>(std::lround(6.0f * wheelDpi)));
                            const int minR = static_cast<int>(std::lround(24.0f * wheelDpi));
                            const int oldRx = m_state->activeElement->effectiveMagnifierRx();
                            const int oldRy = m_state->activeElement->effectiveMagnifierRy();
                            const int deltaR = (zDelta > 0) ? stepPx : -stepPx;
                            m_state->activeElement->magnifierRadius = std::clamp(oldRx + deltaR, minR, 420);
                            m_state->activeElement->magnifierRadiusY = std::clamp(oldRy + deltaR, minR, 420);
                        } else {
                            m_state->activeElement->magnifierScale = m_state->dynamicMagnifierScale;
                        }
                    }
                } else if (sliderType == SliderPopupType::TextFontSize ||
                           effectiveTool == MarkupTool::Text ||
                           effectiveTool == MarkupTool::TextReplace) {
                    const float curDpi = resolveElementDpiScale(m_state->dpiScale);
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        pushCoalescedElementUndo(*m_state, 450);
                        const float elemDpi = resolveElementDpiScale(
                            m_state->activeElement->dpiScale > 0.0f ? m_state->activeElement->dpiScale : curDpi);
                        const float curLogical = resolveLogicalFontSizeFromPhysical(m_state->activeElement->fontSize, elemDpi);
                        const float newLogical = std::clamp(std::round(curLogical) + static_cast<float>(delta * 2), 10.0f, 144.0f);
                        m_state->activeElement->fontSize = resolvePhysicalFontSizeFromLogical(newLogical, elemDpi);
                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                        ensureActiveTextBoundsAfterEdit(*m_state->activeElement);
                        const int logicalInt = static_cast<int>(std::lround(newLogical));
                        m_state->currentStrokeWidth = logicalInt;
                        m_state->familyText.strokeWidth = logicalInt;
                        tools3000::core::ConfigManager::instance().set<double>(
                            "/capture/markup/text/fontSize", static_cast<double>(logicalInt));
                        if (showWheelToast) {
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"文字字号: ", L"Font Size: ")) +
                                std::to_wstring(logicalInt) + L" px");
                        }
                    } else if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::TextReplace) {
                        pushCoalescedElementUndo(*m_state, 450);
                        const float newPhysSize = std::clamp(
                            m_state->activeElement->fontSize + static_cast<float>(delta),
                            8.0f, 144.0f * curDpi);
                        m_state->activeElement->fontSize = newPhysSize;
                        if (showWheelToast) {
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"文字字号: ", L"Font Size: ")) +
                                std::to_wstring(static_cast<int>(std::lround(newPhysSize))) + L" px");
                        }
                    } else {
                        const float curLogical = static_cast<float>(
                            tools3000::core::ConfigManager::instance().get<double>(
                                "/capture/markup/text/fontSize", static_cast<double>(kDefaultTextLogicalFontSize)));
                        const float newLogical = std::clamp(std::round(curLogical) + static_cast<float>(delta * 2), 10.0f, 144.0f);
                        const int logicalInt = static_cast<int>(std::lround(newLogical));
                        m_state->currentStrokeWidth = logicalInt;
                        m_state->familyText.strokeWidth = logicalInt;
                        tools3000::core::ConfigManager::instance().set<double>(
                            "/capture/markup/text/fontSize", static_cast<double>(logicalInt));
                    }
                } else if (effectiveTool == MarkupTool::Eraser) {
                    const int step = (zDelta > 0) ? 2 : -2;
                    m_state->eraserRadius = std::clamp(m_state->eraserRadius + step, 8, 60);
                    if (auto* sp = m_state->activePopupMut<StylePopoverState>();
                        sp && sp->type == StylePopoverType::EraserStyle) {
                        sp->sliderValue = m_state->eraserRadius;
                    }
                    if (showWheelToast) {
                        showWheelFeedbackToast(
                            (tools3000::core::trWCstrFor(zh, L"橡皮擦半径: ", L"Eraser Radius: ")) +
                            std::to_wstring(m_state->eraserRadius) + L" px");
                    }
                } else if (m_state->effectFreehandMode &&
                           (effectiveTool == MarkupTool::Mosaic ||
                            effectiveTool == MarkupTool::Blur ||
                            effectiveTool == MarkupTool::Inpaint)) {
                    const int step = (zDelta > 0) ? 2 : -2;
                    m_state->effectBrushWidth = std::clamp(m_state->effectBrushWidth + step, 8, 64);
                    if (auto* sp = m_state->activePopupMut<StylePopoverState>();
                        sp && sp->type == StylePopoverType::EffectBrushStyle) {
                        sp->sliderValue = m_state->effectBrushWidth;
                    }
                    if (m_state->activeElement && m_state->activeElement->isFreehandMask &&
                        (m_state->activeElement->tool == MarkupTool::Mosaic ||
                         m_state->activeElement->tool == MarkupTool::Blur ||
                         m_state->activeElement->tool == MarkupTool::Inpaint)) {
                        pushCoalescedElementUndo(*m_state, 450);
                        m_state->activeElement->thickness = static_cast<float>(m_state->effectBrushWidth);
                        m_state->markup.invalidateFilterAndUnderlayCache();
                    }
                    if (showWheelToast) {
                        showWheelFeedbackToast(
                            (tools3000::core::trWCstrFor(zh, L"涂抹笔刷: ", L"Brush Width: ")) +
                            std::to_wstring(m_state->effectBrushWidth) + L" px");
                    }
                } else if (effectiveTool == MarkupTool::Number) {
                    const float curThick = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number)
                        ? m_state->activeElement->thickness : static_cast<float>(m_state->currentStrokeWidth);
                    const float curExplicit = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number)
                        ? m_state->activeElement->numberSizeScale : m_state->currentNumberSizeScale;
                    const float nextScale = stepNumberSizeScale(resolveNumberSizeScale(curThick, curExplicit), delta);
                    m_state->currentNumberSizeScale = nextScale;
                    m_state->currentStrokeWidth = std::clamp(static_cast<int>(std::lround((nextScale - 0.76f) / 0.08f)), 1, 28);
                    m_state->saveCurrentToToolFamily(effectiveTool);
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number) {
                        pushCoalescedElementUndo(*m_state, 450);
                        m_state->activeElement->numberSizeScale = nextScale;
                        m_state->activeElement->thickness = static_cast<float>(m_state->currentStrokeWidth);
                    }
                    if (showWheelToast) {
                        showWheelFeedbackToast(
                            (tools3000::core::trWCstrFor(zh, L"序号大小: ", L"Step Size: ")) + formatNumberSizeLabel(nextScale));
                    }
                } else {
                    const int maxW = (sliderType == SliderPopupType::MosaicBlockSize ||
                                      effectiveTool == MarkupTool::Mosaic ||
                                      effectiveTool == MarkupTool::Blur) ? 32 : 28;
                    int baseW = m_state->currentStrokeWidth;
                    if (m_state->activeElement &&
                        m_state->activeElement->tool != MarkupTool::Text &&
                        m_state->activeElement->tool != MarkupTool::TextReplace &&
                        m_state->activeElement->tool != MarkupTool::Magnifier &&
                        m_state->activeElement->tool != MarkupTool::Highlight) {
                        baseW = resolveActiveElementStrokeBaseWidth(
                            *m_state->activeElement, m_state->currentStrokeWidth, maxW);
                    }
                    const int newW = std::clamp(baseW + delta, 1, maxW);
                    m_state->currentStrokeWidth = newW;
                    m_state->saveCurrentToToolFamily(effectiveTool);
                    if (m_state->activeElement) {
                        pushCoalescedElementUndo(*m_state, 450);
                        m_state->activeElement->thickness = static_cast<float>(newW);
                        if ((m_state->activeElement->tool == MarkupTool::Rectangle ||
                             m_state->activeElement->tool == MarkupTool::Ellipse) &&
                            m_state->activeElement->fill && m_state->currentShapeBorderEnabled) {
                            m_state->activeElement->hasCustomOutline = true;
                            m_state->activeElement->outlineThickness = static_cast<float>(newW);
                        } else if (m_state->activeElement->tool == MarkupTool::Mosaic) {
                            m_state->activeElement->mosaicBlockSize = (std::max)(4, newW * 2);
                        } else if (m_state->activeElement->tool == MarkupTool::Blur) {
                            m_state->activeElement->mosaicBlockSize = (std::max)(5, newW * 3);
                        } else if (m_state->activeElement->tool == MarkupTool::Inpaint) {
                            m_state->activeElement->inpaintRadius = std::clamp(newW, 2, 16);
                        } else if (m_state->activeElement->tool == MarkupTool::Watermark) {
                            const float curDpi = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
                            m_state->activeElement->fontSize = std::clamp(12.0f + static_cast<float>(newW) * 1.5f, 12.0f, 64.0f) * curDpi;
                        }
                    }
                    if (showWheelToast) {
                        if (effectiveTool == MarkupTool::Number) {
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"序号大小: ", L"Step Size: ")) + std::to_wstring(newW));
                        } else if (effectiveTool == MarkupTool::Mosaic) {
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"马赛克强度: ", L"Mosaic Size: ")) +
                                std::to_wstring((std::max)(4, newW * 2)) + L" px");
                        } else if (effectiveTool == MarkupTool::Blur) {
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"模糊强度: ", L"Blur Strength: ")) +
                                std::to_wstring((std::max)(5, newW * 3)) + L" px");
                        } else if (effectiveTool == MarkupTool::Inpaint) {
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"消除笔半径: ", L"Inpaint Radius: ")) +
                                std::to_wstring(std::clamp(newW, 2, 16)) + L" px");
                        } else {
                            showWheelFeedbackToast(
                                (tools3000::core::trWCstrFor(zh, L"线条粗细: ", L"Stroke Width: ")) +
                                std::to_wstring(newW) + L" px");
                        }
                    }
                }
                saveUserMarkupPreferences(*m_state);
                m_renderer->markMarkupDirty();
                m_state->toolbarLayoutValid = false;
                m_renderer->invalidate();
            }
            return 0;
        }


        case WM_SYSKEYUP:
        case WM_KEYUP: {
            if (!this) break;
            const bool allowTextInput = isTextInputActive();
            m_imeGuard.sync(hwnd, allowTextInput);
            wParam = tools3000::core::WindowImeGuard::resolveShortcutVirtualKey(
                hwnd, wParam, lParam, allowTextInput);
            const auto mods = CaptureShortcutPolicy::queryAndHealLiveModifiers(
                msg, lParam, &m_state->collage.ctrlHeld);
            const bool ctrl = mods.ctrl;
            const bool alt = mods.alt;
            const auto keyCtx = CaptureShortcutPolicy::snapshotFromState(*m_state);
            const auto decision = CaptureShortcutPolicy::resolveKeyUp(
                m_state->shiftTapCandidate, keyCtx, wParam, ctrl, alt);
            if (decision.action == CaptureShortcutAction::CycleColorFormat) {
                const int nextIdx = (static_cast<int>(m_state->colorFormat) + 1) %
                                    static_cast<int>(ColorFormatType::COUNT);
                m_state->colorFormat = static_cast<ColorFormatType>(nextIdx);
                m_state->colorFormatHex = (m_state->colorFormat == ColorFormatType::HEX);
                const bool zh = tools3000::core::isUiLanguageChinese();
                const wchar_t* fmtName = CaptureShortcutPolicy::colorFormatShortName(m_state->colorFormat);
                m_state->loupeToastUntil = GetTickCount() + 1200;
                m_state->loupeToastMessage = (tools3000::core::trWCstrFor(zh, L"取色格式: ", L"Color Format: ")) +
                                             std::wstring(fmtName);
                SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                m_renderer->invalidate();
            }
            return 0;
        }

        case WM_SYSKEYDOWN:
        case WM_KEYDOWN: {
            if (!this) break;

            // 非文字编辑态下防御性同步关闭 IME，并兜底将残余 VK_PROCESSKEY (0xE5) 反解为物理按键（如 R / Shift+R）
            const bool allowTextInput = isTextInputActive();
            m_imeGuard.sync(hwnd, allowTextInput);
            wParam = tools3000::core::WindowImeGuard::resolveShortcutVirtualKey(
                hwnd, wParam, lParam, allowTextInput);

            const auto mods = CaptureShortcutPolicy::queryAndHealLiveModifiers(
                msg, lParam, &m_state->collage.ctrlHeld);
            const bool ctrl = mods.ctrl;
            const bool shift = mods.shift;
            const bool alt = mods.alt;
            const bool win = mods.win;
            const bool isAutoRepeat = ((lParam & (static_cast<LPARAM>(1) << 30)) != 0);

            CaptureShortcutPolicy::updateShiftTapOnKeyDown(
                m_state->shiftTapCandidate, wParam, isAutoRepeat, ctrl, alt);

            if (wParam == VK_ESCAPE && m_state->isPopupActive<ToolbarCustomizerPopoverState>()) {
                closeToolbarCustomizerPopover(*m_state);
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }
            const auto keyCtx = CaptureShortcutPolicy::snapshotFromState(*m_state);
            // 原地精确尺寸输入模式优先接管键盘，Esc 仅退出尺寸输入而绝不取消整个截图
            if (m_state->sizeInlineEdit.active) {
                auto& edit = m_state->sizeInlineEdit;
                if (wParam == VK_ESCAPE) {
                    cancelSizeInlineEdit();
                    return 0;
                }
                if (wParam == VK_RETURN) {
                    commitSizeInlineEdit(hwnd);
                    return 0;
                }
                if (wParam == VK_TAB) {
                    edit.editingHeight = !edit.editingHeight;
                    edit.replaceOnFirstDigit = true;
                    edit.lastInputTick = GetTickCount();
                    m_renderer->invalidate();
                    return 0;
                }
                if (wParam == VK_LEFT) {
                    edit.editingHeight = false;
                    edit.replaceOnFirstDigit = false;
                    edit.lastInputTick = GetTickCount();
                    m_renderer->invalidate();
                    return 0;
                }
                if (wParam == VK_RIGHT) {
                    edit.editingHeight = true;
                    edit.replaceOnFirstDigit = false;
                    edit.lastInputTick = GetTickCount();
                    m_renderer->invalidate();
                    return 0;
                }
                if (wParam == VK_BACK) {
                    std::wstring& buf = edit.editingHeight ? edit.heightBuf : edit.widthBuf;
                    edit.replaceOnFirstDigit = false;
                    if (!buf.empty()) {
                        buf.pop_back();
                    } else if (edit.editingHeight) {
                        edit.editingHeight = false;
                    }
                    edit.lastInputTick = GetTickCount();
                    m_renderer->invalidate();
                    return 0;
                }
                // 其余按键在精确尺寸编辑态下拦截，避免误触发 R/M/E/Space 等全局工具快捷键
                return 0;
            }
            if (m_state->isDrawingMultiPointLine && !ctrl && !alt) {
                if (wParam == VK_BACK || wParam == VK_DELETE) {
                    if (MultiPointLinePolicy::popLastVertex(*m_state)) {
                        finalizeMultiPointLine(false);
                    } else {
                        m_renderer->invalidate();
                    }
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }
                if (wParam == VK_RETURN || wParam == VK_SPACE) {
                    finalizeMultiPointLine(m_state->multiPointDocVertices.size() >= 2);
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }
                if (wParam == VK_ESCAPE) {
                    finalizeMultiPointLine(false);
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }
            }
            if (m_state->isLongImageMode() && !keyCtx.editingText && !ctrl && !alt) {
                const auto& stg = m_state->longCanvas.stageRect;
                const float pageStep = (std::max)(120.0f, (stg.bottom - stg.top) * 0.82f);
                if (wParam == VK_HOME) {
                    m_state->scrollLongCanvasToDocRow(static_cast<float>(std::min(m_state->dragStart.y, m_state->dragEnd.y)), 0.12f);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }
                if (wParam == VK_END) {
                    m_state->scrollLongCanvasToDocRow(static_cast<float>(std::max(m_state->dragStart.y, m_state->dragEnd.y)), 0.82f);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }
                if (wParam == VK_PRIOR || wParam == VK_NEXT) {
                    m_state->longCanvas.scrollY += (wParam == VK_PRIOR) ? -pageStep : pageStep;
                    m_state->clampLongCanvasScroll();
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }
                if (wParam == VK_SPACE) {
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }
            }
            const bool hasSelection = (keyCtx.overlayState == OverlayState::Selected ||
                                       keyCtx.overlayState == OverlayState::Marking);
            // 激活可旋转标注图元的键盘精密旋转（Alt+←/→ ±1°；Alt+Shift+←/→ ±15°；Alt+0 一键归零）
            if (alt && !ctrl && hasSelection && !keyCtx.editingText &&
                m_state->activeElement && m_state->activeElement->isActive &&
                m_state->activeElement->supportsRotation()) {
                if (wParam == VK_LEFT || wParam == VK_RIGHT) {
                    const float stepDeg = (shift ? 15.0f : 1.0f) * ((wParam == VK_RIGHT) ? 1.0f : -1.0f);
                    pushCoalescedElementUndo(*m_state, 450);
                    const float nextDeg = transform2d::normalizeAngleDeg(m_state->activeElement->rotationDeg + stepDeg);
                    m_state->activeElement->rotationDeg = nextDeg;
                    const bool isZh = tools3000::core::isUiLanguageChinese();
                    transform2d::RotationSnapResult snap{nextDeg, shift, false};
                    m_state->loupeToastMessage = transform2d::formatRotationToast(snap, isZh);
                    m_state->loupeToastUntil = GetTickCount() + 1200;
                    SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                    return 0;
                }
                if (wParam == '0' || wParam == VK_NUMPAD0) {
                    if (transform2d::isRotated(m_state->activeElement->rotationDeg)) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->rotationDeg = 0.0f;
                        const bool isZh = tools3000::core::isUiLanguageChinese();
                        transform2d::RotationSnapResult zeroSnap{0.0f, true, false};
                        m_state->loupeToastMessage = transform2d::formatRotationToast(zeroSnap, isZh);
                        m_state->loupeToastUntil = GetTickCount() + 1200;
                        SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                    }
                    return 0;
                }
            }
            // '?' (Shift+/) 一键在「极简核心提示条 / 完整快捷键速查表」之间平滑切换，
            // 优先于 '/' 历史回放，且忽略长按自动连发以防闪烁抖动。
            if (!ctrl && !alt && !win && shift && wParam == VK_OEM_2 &&
                keyCtx.overlayState != OverlayState::Idle &&
                !keyCtx.editingText) {
                if (!isAutoRepeat && m_state->options.showShortcutHints) {
                    if (!ShortcutHintOverlay::instance().isVisible()) {
                        syncShortcutHintContext();
                    }
                    ShortcutHintOverlay::instance().toggleExpanded();
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                }
                return 0;
            }
            const auto actionShortcuts = loadCaptureActionShortcutsFromConfig();
            const auto* activeSl = m_state->activePopupAs<SliderPopupState>();
            const bool bindable = hasSelection && keyCtx.mode == OverlayMode::Screenshot &&
                !keyCtx.editingText && !m_state->isMarking && !m_state->isManipulating &&
                !m_state->isDrawingMultiPointLine && !m_state->isPopupActive<DropdownMenuState>();
            const auto* bound = bindable ? bindings::match(bindings::Scope::Shot,wParam,ctrl,shift,alt,win) : nullptr;
            const bool matchesSelectedCoreAction =
                hasSelection && (keyCtx.mode == OverlayMode::Screenshot) &&
                !keyCtx.editingText &&
                (bound || actionShortcuts.pin.matches(wParam, ctrl, shift, alt, win) ||
                 actionShortcuts.ocr.matches(wParam, ctrl, shift, alt, win) ||
                 actionShortcuts.translate.matches(wParam, ctrl, shift, alt, win) ||
                 (!m_state->isLongImageMode() && actionShortcuts.scrollCapture.matches(wParam, ctrl, shift, alt, win)));
            const std::string configuredCycleKey =
                tools3000::core::ConfigManager::instance().get<std::string>("/capture/regionHistoryKey", "R");
            const WPARAM regionCycleVk = CaptureRegionHistory::parseCycleKeyVk(configuredCycleKey);
            if (!ctrl && !alt && !win && !matchesSelectedCoreAction && regionCycleVk != 0 && wParam == regionCycleVk &&
                (CaptureRegionHistory::instance().maxEntries() > 0 || CaptureRegionHistory::instance().hasHistory()) &&
                keyCtx.overlayState != OverlayState::Idle &&
                !keyCtx.editingText &&
                !m_state->isHistoryMode() &&
                !m_state->isLongImageMode() &&
                !CaptureOverlay::instance().isEditingPinned() &&
                !m_state->dragging &&
                !m_state->isMarking &&
                !m_state->isDrawingMultiPointLine &&
                !m_state->isManipulating &&
                !m_state->isAdjustingSelection &&
                !m_state->isAdjustingCornerRadius &&
                !m_state->isDraggingToolbar &&
                !(activeSl && activeSl->isDragging) &&
                !m_state->isSelectingText &&
                !m_state->isTextMarkupStreaming &&
                !m_state->isMarkupToolActive) {
                if (CaptureRegionHistory::instance().hasHistory()) {
                    applyHistoryRegionSelection(hwnd, shift);
                    return 0;
                }
                if (!hasSelection || shift) {
                    showNoHistoryRegionToast(hwnd);
                    return 0;
                }
            }
            auto decision = CaptureShortcutPolicy::resolveKeyDown(
                keyCtx, wParam, ctrl, shift, alt, actionShortcuts, win);
            if (bound) {
                const auto id = bound->id;
                // Legacy configurable actions already use the context-aware policy.
                if (id=="record" || id=="collage") {
                    ToolbarButton button{};
                    if (!isAutoRepeat && !m_state->isLongImageMode() && captureToolForId(*m_state,id,button)
                        && isToolbarButtonEnabled(button,*m_state)) executeToolbarCommand(button);
                    return 0;
                }
                if (id=="eraser") {
                    if (!isAutoRepeat) toggleOrSetTool(MarkupTool::Eraser);
                    return 0;
                }
                if (id=="aspect_ratio") {
                    if (!isAutoRepeat) {
                        const D2D1_RECT_F anchor = (m_state->sizeHudAspectBadgeRect.right > m_state->sizeHudAspectBadgeRect.left)
                            ? m_state->sizeHudAspectBadgeRect : m_state->sizeHudRect;
                        openOrToggleAspectRatioPopup(anchor);
                    }
                    return 0;
                }
                if (id!="pin" && id!="ocr" && id!="qrcode" && id!="translate" && id!="scroll" &&
                    bindings::get(id).canonical!=bound->initial) {
                    // Resolve the command through the original guards without synthesizing keyboard events.
                    const auto builtin = parseCaptureActionShortcut(bound->initial);
                    decision = CaptureShortcutPolicy::resolveKeyDown(keyCtx,builtin.vk,builtin.ctrl,
                        builtin.shift,builtin.alt,CaptureActionShortcuts{},builtin.win);
                }
            } else if (bindable && bindings::replacesDefault(wParam,ctrl,shift,alt,win)) {
                return 0;
            }

            switch (decision.action) {
                case CaptureShortcutAction::None:
                    if (msg == WM_SYSKEYDOWN && wParam == VK_F4) {
                        if (m_cancelCb) m_cancelCb();
                        return 0;
                    }
                    // 截屏覆盖层不将未消费的 WM_SYSKEYDOWN (如 Alt+Z 长按重复) 透传给 DefWindowProcW，
                    // 防止触发系统菜单 / 蜂鸣 / WM_CANCELMODE 打断框选拖拽 (#580)
                    return 0;

                case CaptureShortcutAction::ConsumeInHistoryMode:
                case CaptureShortcutAction::CycleColorFormat:
                    return 0;

                case CaptureShortcutAction::ToggleHistoryMode:
                    if (m_state->isHistoryMode()) {
                        exitHistoryRecallToLive(hwnd);
                    } else {
                        enterOrStepHistoryRecall(hwnd, 0);
                    }
                    return 0;

                case CaptureShortcutAction::StepHistoryPrev:
                case CaptureShortcutAction::StepHistoryNext:
                    enterOrStepHistoryRecall(
                        hwnd,
                        decision.action == CaptureShortcutAction::StepHistoryPrev ? +1 : -1);
                    return 0;

                case CaptureShortcutAction::ExitHistoryMode:
                    exitHistoryRecallToLive(hwnd);
                    return 0;

                case CaptureShortcutAction::MoveCursorPixels: {
                    POINT screenPt{};
                    GetCursorPos(&screenPt);
                    screenPt.x += decision.dx;
                    screenPt.y += decision.dy;
                    SetCursorPos(screenPt.x, screenPt.y);

                    POINT clientPt = screenPt;
                    if (m_state->hasLogicalCanvasBounds) {
                        clientPt = m_state->screenToLogicalPoint(screenPt, hwnd);
                    } else {
                        ScreenToClient(hwnd, &clientPt);
                    }
                    const POINT prevCursor = m_state->currentCursor;
                    m_state->currentCursor = clientPt;

                    if (m_state->dragging) {
                        const bool liveSpace = !tools3000::core::WinUtils::isAutomatedTestEnvironment() &&
                            ((GetAsyncKeyState(VK_SPACE) & 0x8000) != 0);
                        if (shouldPanSelectionDuringDrag(liveSpace, m_state->dragStart, m_state->dragEnd, m_state->dragSpacePanActive)) {
                            const int pdx = clientPt.x - prevCursor.x;
                            const int pdy = clientPt.y - prevCursor.y;
                            m_state->dragStart.x += pdx;
                            m_state->dragStart.y += pdy;
                            m_state->dragEnd.x += pdx;
                            m_state->dragEnd.y += pdy;
                            m_state->dragSpacePanActive = true;
                        } else {
                            m_state->dragSpacePanActive = false;
                            m_state->dragEnd = clientPt;
                            const float targetRatio = getTargetAspectRatio(m_state->aspectRatio);
                            if (targetRatio > 0.0f) {
                                const float rdx = static_cast<float>(m_state->dragEnd.x - m_state->dragStart.x);
                                const float rdy = static_cast<float>(m_state->dragEnd.y - m_state->dragStart.y);
                                const float signX = (rdx >= 0.0f) ? 1.0f : -1.0f;
                                const float signY = (rdy >= 0.0f) ? 1.0f : -1.0f;
                                const float curW = std::abs(rdx);
                                const float curH = std::abs(rdy);
                                if (curW / targetRatio >= curH) {
                                    m_state->dragEnd.y = static_cast<LONG>(m_state->dragStart.y + signY * (curW / targetRatio));
                                } else {
                                    m_state->dragEnd.x = static_cast<LONG>(m_state->dragStart.x + signX * (curH * targetRatio));
                                }
                            }
                        }
                        m_state->lastMousePos = clientPt;
                    } else if (m_state->options.autoDetectWindow &&
                               m_state->state.load() == OverlayState::Selecting) {
                        const bool preserveHierarchy = shouldPreserveUserLockedHierarchy(
                            m_state->detectedWindowHierarchyUserLocked,
                            clientPt,
                            m_state->detectedWindow,
                            screenPt,
                            m_state->detectedWindowHierarchyLockAnchorScreenPt,
                            m_state->dpiScale);
                        if (!preserveHierarchy) {
                            m_state->detectedWindowHierarchyUserLocked = false;
                            updateWindowDetectionAtCursor(hwnd, screenPt, /*allowAsyncRefine=*/true);
                        }
                        m_state->lastMousePos = clientPt;
                    }
                    m_renderer->invalidate();
                    return 0;
                }

                case CaptureShortcutAction::NudgeSelectionOrElement:
                    if (m_state->activeElement) {
                        pushCoalescedElementUndo(*m_state, 450);
                        m_state->activeElement->moveBy(decision.dx, decision.dy);
                        m_renderer->markMarkupDirty();
                    } else {
                        adjustSelection(HitArea::Body, decision.dx, decision.dy);
                        prepareMarkupBase();
                    }
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;

                case CaptureShortcutAction::ResizeSelectionByKey:
                    adjustSelection(decision.resizeHandle, decision.dx, decision.dy);
                    prepareMarkupBase();
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;

                case CaptureShortcutAction::StepWindowHierarchy:
                    stepDetectedWindowHierarchy(hwnd, decision.intDelta);
                    return 0;

                case CaptureShortcutAction::CopyCurrentPixelColor:
                case CaptureShortcutAction::CopyAlternatePixelColor: {
                    int cr = 0, cg = 0, cb = 0;
                    const POINT samplePt = m_state->screenToDocPoint(m_state->currentCursor);
                    if (m_renderer->sampleScreenColor(
                            samplePt.x, samplePt.y, cr, cg, cb, *m_state)) {
                        const ColorFormatType fmt =
                            (decision.action == CaptureShortcutAction::CopyAlternatePixelColor)
                                ? CaptureShortcutPolicy::alternateColorFormat(m_state->colorFormat)
                                : m_state->colorFormat;
                        const std::string colorText = formatColorText(fmt, cr, cg, cb);
                        tools3000::core::WinUtils::copyToClipboard(colorText);
                        m_state->loupeToastUntil = GetTickCount() + 1500;
                        const bool zh = tools3000::core::isUiLanguageChinese();
                        const std::wstring wColorText = tools3000::core::WinUtils::utf8ToWstring(colorText);
                        const wchar_t* fmtName = CaptureShortcutPolicy::colorFormatShortName(fmt);
                        m_state->loupeToastMessage = (tools3000::core::trWCstrFor(zh, L"已复制 ", L"Copied ")) +
                                                     std::wstring(fmtName) + L": " + wColorText;
                        if (hasSelection) {
                            m_state->currentColor = MarkupColor(
                                static_cast<uint8_t>(cr), static_cast<uint8_t>(cg), static_cast<uint8_t>(cb));
                            if (m_state->activeElement) {
                                m_state->markup.pushUndoSnapshot();
                                resetCoalescedUndo(*m_state);
                                m_state->activeElement->color = m_state->currentColor;
                                m_renderer->markMarkupDirty();
                            }
                            m_state->toolbarLayoutValid = false;
                        } else {
                            // #392 纯取色态（尚未拉选区）按 C/Shift+C/K/I 复制色值后，若开启自动退出则弹系统 Toast 并收起截图层
                            const bool autoExitEnabled =
                                tools3000::core::ConfigManager::instance().get<bool>(
                                    "/capture/copyColorAutoExit", true);
                            if (CaptureShortcutPolicy::shouldAutoExitAfterColorCopy(
                                    autoExitEnabled,
                                    hasSelection,
                                    m_state->overlayMode() == OverlayMode::Screenshot)) {
                                tools3000::core::EventBus::instance().publish(
                                    tools3000::core::ShowToastEvent{m_state->loupeToastMessage});
                                m_state->dragging = false;
                                m_state->isMarking = false;
                                m_state->isManipulating = false;
                                ShortcutHintOverlay::instance().hide();
                                if (m_cancelCb) {
                                    m_cancelCb();
                                }
                                return 0;
                            }
                        }
                        SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                        m_renderer->invalidate();
                    }
                    return 0;
                }

                case CaptureShortcutAction::SelectFullScreen:
                    m_state->dragging = false;
                    m_state->dragStart = {0, 0};
                    m_state->dragEnd = {m_state->frozenScreen.cols, m_state->frozenScreen.rows};
                    m_state->aspectRatio = AspectRatioPreset::Free;
                    m_state->state = OverlayState::Selected;
                    m_state->isMarkupToolActive = false;
                    m_state->toolbarLayoutValid = false;
                    prepareMarkupBase();
                    m_renderer->invalidate();
                    syncShortcutHintContext();
                    return 0;

                case CaptureShortcutAction::LockAspectRatio:
                    m_state->aspectRatio = decision.aspectPreset;
                    if (m_state->dragging) {
                        float canvasMaxW = 0.0f, canvasMaxH = 0.0f;
                        if (m_renderer && m_renderer->getRenderTarget()) {
                            const auto sz = m_renderer->logicalCanvasSize();
                            canvasMaxW = sz.width;
                            canvasMaxH = sz.height;
                        } else if (!m_state->frozenScreen.empty()) {
                            canvasMaxW = static_cast<float>(m_state->frozenScreen.cols);
                            canvasMaxH = static_cast<float>(m_state->frozenScreen.rows);
                        }
                        m_state->dragEnd = resolveConstrainedDragEnd(
                            m_state->dragStart, m_state->currentCursor, m_state->aspectRatio, canvasMaxW, canvasMaxH);
                    } else if (m_state->state.load() == OverlayState::Selected ||
                               m_state->state.load() == OverlayState::Marking) {
                        enforceAspectRatioOnCurrentSelection();
                    }
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;

                case CaptureShortcutAction::AdjustNumberCounter: {
                    const NumberFormat targetFmt = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number)
                        ? m_state->activeElement->numberFormat
                        : m_state->currentNumberFormat;
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number) {
                        pushCoalescedElementUndo(*m_state, 450);
                        m_state->activeElement->numberValue =
                            (std::max)(1, m_state->activeElement->numberValue + decision.intDelta);
                        m_renderer->markMarkupDirty();
                    } else {
                        const int nextNum = (std::max)(1, m_state->markup.currentNumber(targetFmt) + decision.intDelta);
                        m_state->markup.resetNumber(nextNum, targetFmt);
                    }
                    const int shownNum = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number)
                        ? m_state->activeElement->numberValue
                        : m_state->markup.currentNumber(targetFmt);
                    const bool zh = tools3000::core::isUiLanguageChinese();
                    const std::wstring shownLabel = formatNumberBadgeLabel(shownNum, targetFmt);
                    m_state->loupeToastUntil = GetTickCount() + 1200;
                    m_state->loupeToastMessage = (tools3000::core::trWCstrFor(zh, L"当前序号: ", L"Step ")) + shownLabel;
                    SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }

                case CaptureShortcutAction::AdjustCornerRadius: {
                    if (decision.intDelta < 0) {
                        if (m_state->beautyShell.enabled) {
                            static const std::array<float, 7> radiuses = {0.0f, 8.0f, 10.0f, 12.0f, 16.0f, 24.0f, 32.0f};
                            for (int i = static_cast<int>(radiuses.size()) - 1; i >= 0; --i) {
                                if (radiuses[i] < m_state->beautyShell.cornerRadius - 0.5f) {
                                    m_state->beautyShell.cornerRadius = radiuses[i];
                                    break;
                                }
                                if (i == 0) m_state->beautyShell.cornerRadius = 0.0f;
                            }
                            tools3000::core::ConfigManager::instance().set<int>(
                                "/capture/beautyShellRadius", static_cast<int>(std::round(m_state->beautyShell.cornerRadius)));
                        } else {
                            const float cfgMaxRadius = static_cast<float>(
                                tools3000::core::ConfigManager::instance().get<double>("/screenshot/maxCornerRadius", 60.0));
                            static const std::array<float, 6> radiuses = {0.0f, 8.0f, 14.0f, 24.0f, 40.0f, 60.0f};
                            for (int i = static_cast<int>(radiuses.size()) - 1; i >= 0; --i) {
                                if (radiuses[i] <= cfgMaxRadius && radiuses[i] < m_state->cornerRadius - 0.5f) {
                                    m_state->cornerRadius = radiuses[i];
                                    break;
                                }
                                if (i == 0) m_state->cornerRadius = 0.0f;
                            }
                            tools3000::core::ConfigManager::instance().set<double>(
                                "/screenshot/cornerRadius", static_cast<double>(m_state->cornerRadius));
                        }
                    } else {
                        if (m_state->beautyShell.enabled) {
                            static const std::array<float, 7> radiuses = {0.0f, 8.0f, 10.0f, 12.0f, 16.0f, 24.0f, 32.0f};
                            for (size_t i = 0; i < radiuses.size(); ++i) {
                                if (radiuses[i] > m_state->beautyShell.cornerRadius + 0.5f) {
                                    m_state->beautyShell.cornerRadius = radiuses[i];
                                    break;
                                }
                                if (i == radiuses.size() - 1) m_state->beautyShell.cornerRadius = 32.0f;
                            }
                            tools3000::core::ConfigManager::instance().set<int>(
                                "/capture/beautyShellRadius", static_cast<int>(std::round(m_state->beautyShell.cornerRadius)));
                        } else {
                            const float cfgMaxRadius = static_cast<float>(
                                tools3000::core::ConfigManager::instance().get<double>("/screenshot/maxCornerRadius", 60.0));
                            static const std::array<float, 6> radiuses = {0.0f, 8.0f, 14.0f, 24.0f, 40.0f, 60.0f};
                            for (size_t i = 0; i < radiuses.size(); ++i) {
                                if (radiuses[i] <= cfgMaxRadius && radiuses[i] > m_state->cornerRadius + 0.5f) {
                                    m_state->cornerRadius = radiuses[i];
                                    break;
                                }
                                if (i == radiuses.size() - 1) m_state->cornerRadius = (std::min)(60.0f, cfgMaxRadius);
                            }
                            tools3000::core::ConfigManager::instance().set<double>(
                                "/screenshot/cornerRadius", static_cast<double>(m_state->cornerRadius));
                        }
                    }
                    prepareMarkupBase();
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }

                case CaptureShortcutAction::AdjustStrokeWidth: {
                    if (m_state->currentTool == MarkupTool::Text ||
                        (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text)) {
                        const float curDpi = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
                        if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                            pushCoalescedElementUndo(*m_state, 450);
                            const float newPhysSize = std::clamp(
                                m_state->activeElement->fontSize + static_cast<float>(decision.intDelta * 2),
                                10.0f, 144.0f * curDpi);
                            m_state->activeElement->fontSize = newPhysSize;
                            m_state->activeElement->textRenderSize = cv::Size(0, 0);
                            m_renderer->markMarkupDirty();
                            const double newLogical = std::clamp(static_cast<double>(newPhysSize / curDpi), 10.0, 144.0);
                            m_state->familyText.strokeWidth = static_cast<int>(std::lround(newLogical));
                            if (m_state->currentTool == MarkupTool::Text) m_state->currentStrokeWidth = m_state->familyText.strokeWidth;
                            tools3000::core::ConfigManager::instance().set<double>("/capture/markup/text/fontSize", newLogical);
                        } else {
                            const float curLogical = static_cast<float>(
                                tools3000::core::ConfigManager::instance().get<double>(
                                    "/capture/markup/text/fontSize", 18.0));
                            const float newLogical = std::clamp(
                                curLogical + static_cast<float>(decision.intDelta * 2), 10.0f, 144.0f);
                            m_state->familyText.strokeWidth = static_cast<int>(std::lround(newLogical));
                            if (m_state->currentTool == MarkupTool::Text) m_state->currentStrokeWidth = m_state->familyText.strokeWidth;
                            tools3000::core::ConfigManager::instance().set<double>(
                                "/capture/markup/text/fontSize", static_cast<double>(newLogical));
                        }
                    } else if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number) {
                        const float nextScale = stepNumberSizeScale(
                            resolveNumberSizeScale(m_state->activeElement->thickness, m_state->activeElement->numberSizeScale),
                            decision.intDelta);
                        pushCoalescedElementUndo(*m_state, 450);
                        m_state->currentNumberSizeScale = nextScale;
                        m_state->activeElement->numberSizeScale = nextScale;
                        m_state->currentStrokeWidth = std::clamp(static_cast<int>(std::lround((nextScale - 0.76f) / 0.08f)), 1, 28);
                        m_state->activeElement->thickness = static_cast<float>(m_state->currentStrokeWidth);
                        m_renderer->markMarkupDirty();
                    } else {
                        m_state->currentStrokeWidth = std::clamp(m_state->currentStrokeWidth + decision.intDelta, 1, 60);
                        if (m_state->activeElement) {
                            pushCoalescedElementUndo(*m_state, 450);
                            const int val = m_state->currentStrokeWidth;
                            m_state->activeElement->thickness = static_cast<float>(val);
                            if (m_state->activeElement->tool == MarkupTool::Mosaic) {
                                m_state->activeElement->mosaicBlockSize = (std::max)(4, val * 2);
                            } else if (m_state->activeElement->tool == MarkupTool::Blur) {
                                m_state->activeElement->mosaicBlockSize = (std::max)(5, val * 3);
                            } else if (m_state->activeElement->tool == MarkupTool::Inpaint) {
                                m_state->activeElement->inpaintRadius = std::clamp(val, 2, 16);
                            } else if (m_state->activeElement->tool == MarkupTool::Watermark) {
                                const float curDpi = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
                                m_state->activeElement->fontSize =
                                    std::clamp(12.0f + static_cast<float>(val) * 1.5f, 12.0f, 64.0f) * curDpi;
                            }
                            m_renderer->markMarkupDirty();
                        }
                    }
                    m_state->saveCurrentToToolFamily(m_state->currentTool);
                    saveUserMarkupPreferences(*m_state);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }

                case CaptureShortcutAction::ToggleMarkupTool:
                    toggleOrSetTool(decision.tool);
                    return 0;

                case CaptureShortcutAction::SelectPresetColor:
                    if (m_state->currentTool == MarkupTool::Magnifier ||
                        (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Magnifier)) {
                        m_state->currentMagnifierColor = decision.color;
                        if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Magnifier) {
                            m_state->markup.pushUndoSnapshot();
                            resetCoalescedUndo(*m_state);
                            m_state->activeElement->color = decision.color;
                            m_renderer->markMarkupDirty();
                        }
                    } else {
                        m_state->currentColor = decision.color;
                        if (m_state->activeElement) {
                            m_state->markup.pushUndoSnapshot();
                            resetCoalescedUndo(*m_state);
                            m_state->activeElement->color = decision.color;
                            m_renderer->markMarkupDirty();
                        }
                    }
                    m_state->saveCurrentToToolFamily(m_state->currentTool);
                    saveUserMarkupPreferences(*m_state);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;

                case CaptureShortcutAction::ToggleBeautyShell: {
                    const bool zh = tools3000::core::isUiLanguageChinese();
                    m_state->beautyShell.enabled = !m_state->beautyShell.enabled;
                    saveBeautyShellPreferences(m_state->beautyShell);
                    if (const auto* dm = m_state->activePopupAs<DropdownMenuState>(); !m_state->beautyShell.enabled && dm &&
                        (dm->type == DropdownType::BeautyShellStyle || dm->type == DropdownType::BeautyShellMacTheme ||
                         dm->type == DropdownType::BeautyShellBg || dm->type == DropdownType::BeautyShellPadding ||
                         dm->type == DropdownType::BeautyShellRadius || dm->type == DropdownType::BeautyShellTornEdges ||
                         dm->type == DropdownType::BeautyShellMinimalStyle)) {
                        closeDropdownMenu(*m_state, false);
                    }
                    m_state->loupeToastUntil = GetTickCount() + 1500;
                    m_state->loupeToastMessage = m_state->beautyShell.enabled
                        ? (tools3000::core::trWCstrFor(zh, L"已开启美化外壳", L"Beauty Shell enabled"))
                        : (tools3000::core::trWCstrFor(zh, L"已关闭美化外壳", L"Beauty Shell disabled"));
                    SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }

                case CaptureShortcutAction::CycleBeautyShellTheme: {
                    const bool zh = tools3000::core::isUiLanguageChinese();
                    m_state->beautyShell.enabled = true;
                    tools3000::core::ConfigManager::instance().set<bool>("/capture/beautyShellEnabled", true);
                    if (m_state->beautyShell.style == BeautyShellStyle::MacOsWindow) {
                        const int curMac = static_cast<int>(m_state->beautyShell.macTheme);
                        const int nextMac = (curMac + 1) % static_cast<int>(BeautyMacTheme::COUNT);
                        m_state->beautyShell.macTheme = static_cast<BeautyMacTheme>(nextMac);
                        tools3000::core::ConfigManager::instance().set<std::string>(
                            "/capture/beautyShellMacTheme", beautyMacThemeToString(m_state->beautyShell.macTheme));
                        const std::wstring macName = (m_state->beautyShell.macTheme == BeautyMacTheme::Light)
                            ? tools3000::core::trWCstrFor(zh, L"浅色顶栏", L"Light Bar")
                            : (m_state->beautyShell.macTheme == BeautyMacTheme::Dark
                                ? tools3000::core::trWCstrFor(zh, L"深色顶栏", L"Dark Bar")
                                : tools3000::core::trWCstrFor(zh, L"自动适配", L"Auto Match"));
                        m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"窗口顶栏: ", L"Window Bar: ") + macName;
                    } else {
                        const int cur = static_cast<int>(m_state->beautyShell.bgType);
                        const int next = (cur + 1) % static_cast<int>(BeautyBackgroundType::COUNT);
                        m_state->beautyShell.bgType = static_cast<BeautyBackgroundType>(next);
                        static constexpr std::array<const char*, 8> themeKeys = {
                            "aurora_purple", "sunrise_coral", "emerald_sea", "obsidian_dark",
                            "minimal_light", "airy_glacier", "dusk_mountains", "misty_lake_dawn"
                        };
                        tools3000::core::ConfigManager::instance().set<std::string>(
                            "/capture/beautyShellTheme",
                            (next >= 0 && static_cast<size_t>(next) < themeKeys.size()) ? themeKeys[next] : "sunrise_coral");
                        static constexpr std::array<const wchar_t*, 8> bgNamesZh = {
                            L"极光紫", L"日落珊瑚", L"翡翠海", L"曜石黑",
                            L"极简浅灰", L"晴空薄荷", L"暮色苍山", L"拂晓湖山"
                        };
                        static constexpr std::array<const wchar_t*, 8> bgNamesEn = {
                            L"Aurora Purple", L"Sunrise Coral", L"Emerald Sea", L"Obsidian Dark",
                            L"Minimal Light", L"Glacier Mint", L"Dusk Peaks", L"Misty Lake"
                        };
                        const std::wstring name = (next >= 0 && static_cast<size_t>(next) < bgNamesZh.size())
                            ? tools3000::core::trWCstrFor(zh, bgNamesZh[next], bgNamesEn[next])
                            : tools3000::core::trWCstrFor(zh, L"自定义", L"Custom");
                        m_state->loupeToastMessage = (tools3000::core::trWCstrFor(zh, L"外壳质感: ", L"Shell Theme: ")) + name;
                    }
                    m_state->loupeToastUntil = GetTickCount() + 1500;
                    SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }

                case CaptureShortcutAction::CycleBeautyShellPadding: {
                    const bool zh = tools3000::core::isUiLanguageChinese();
                    m_state->beautyShell.enabled = true;
                    if (m_state->beautyShell.style == BeautyShellStyle::MacOsWindow) {
                        m_state->beautyShell.style = BeautyShellStyle::Canvas;
                        tools3000::core::ConfigManager::instance().set<std::string>("/capture/beautyShellStyle", "canvas");
                    }
                    int nextPad = kBeautyPaddingPresets[0];
                    for (size_t i = 0; i < kBeautyPaddingPresets.size(); ++i) {
                        if (m_state->beautyShell.padding <= kBeautyPaddingPresets[i]) {
                            nextPad = kBeautyPaddingPresets[(i + 1) % kBeautyPaddingPresets.size()];
                            break;
                        }
                        if (i + 1 == kBeautyPaddingPresets.size()) {
                            nextPad = kBeautyPaddingPresets[0];
                        }
                    }
                    m_state->beautyShell.padding = nextPad;
                    tools3000::core::ConfigManager::instance().set<int>("/capture/beautyShellPadding", nextPad);
                    tools3000::core::ConfigManager::instance().set<bool>("/capture/beautyShellEnabled", true);
                    m_state->loupeToastUntil = GetTickCount() + 1400;
                    m_state->loupeToastMessage = (nextPad == kBeautyPaddingAuto)
                        ? tools3000::core::trWCstrFor(zh, L"外壳留白: 智能 (按画幅)", L"Shell Padding: Auto")
                        : (tools3000::core::trWCstrFor(zh, L"外壳留白: ", L"Shell Padding: ") +
                           std::to_wstring(nextPad) + L"px");
                    SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;
                }

                case CaptureShortcutAction::ReEditSelectedText: {
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        const std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(m_state->activeElement->text);
                        m_state->activeElement->isEditing = true;
                        m_state->isSelectingText = false;
                        if (decision.selectAllOnTextEdit && !wstr.empty()) {
                            CaptureTextEditor::selectAll(
                                wstr, m_state->activeElement->textCaret, m_state->activeElement->textSelAnchor);
                        } else {
                            m_state->activeElement->textCaret = wstr.size();
                            m_state->activeElement->textSelAnchor = wstr.size();
                        }
                        m_state->activeElement->textLastCaretTick = GetTickCount();
                        m_state->textPreferredCaretX = -1.0f;
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                        SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                        syncShortcutHintContext();
                    }
                    return 0;
                }

                case CaptureShortcutAction::DeleteSelectedElement:
                    if (m_state->activeElement) {
                        resetCoalescedUndo(*m_state);
                        m_state->markup.removeElement(m_state->activeElement->id);
                        m_state->activeElement = nullptr;
                        m_renderer->markMarkupDirty();
                        m_state->toolbarLayoutValid = false;
                        m_renderer->invalidate();
                        syncShortcutHintContext();
                    }
                    return 0;

                case CaptureShortcutAction::UndoMarkup:
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement = nullptr;
                    m_state->isManipulating = false;
                    m_state->hasManipulateStartElement = false;
                    m_state->dragHandle = HitArea::None;
                    m_state->markup.undo();
                    for (const auto& el : m_state->markup.elements()) {
                        if (el) {
                            el->isActive = false;
                            el->isEditing = false;
                        }
                    }
                    m_renderer->markMarkupDirty();
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;

                case CaptureShortcutAction::RedoMarkup:
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement = nullptr;
                    m_state->isManipulating = false;
                    m_state->hasManipulateStartElement = false;
                    m_state->dragHandle = HitArea::None;
                    m_state->markup.redo();
                    for (const auto& el : m_state->markup.elements()) {
                        if (el) {
                            el->isActive = false;
                            el->isEditing = false;
                        }
                    }
                    m_renderer->markMarkupDirty();
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;

                case CaptureShortcutAction::ClearAllMarkup:
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement = nullptr;
                    m_state->isManipulating = false;
                    m_state->hasManipulateStartElement = false;
                    m_state->dragHandle = HitArea::None;
                    m_state->markup.clearElementsUndoable();
                    m_renderer->markMarkupDirty();
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    return 0;

                case CaptureShortcutAction::ExtractTextFromSelection: {
                    ToolbarButton ocrBtn;
                    ocrBtn.command = ToolbarCommand::ExtractText;
                    executeToolbarCommand(ocrBtn);
                    return 0;
                }

                case CaptureShortcutAction::PinSelection: {
                    ToolbarButton pinBtn;
                    pinBtn.command = ToolbarCommand::PinWindow;
                    executeToolbarCommand(pinBtn);
                    return 0;
                }

                case CaptureShortcutAction::TranslateSelection: {
                    ToolbarButton trBtn;
                    trBtn.command = ToolbarCommand::Translate;
                    executeToolbarCommand(trBtn);
                    return 0;
                }

                case CaptureShortcutAction::ScanQrCodeSelection: {
                    if (!hasSelection) {
                        if (m_state->detectedWindow.right > m_state->detectedWindow.left &&
                            m_state->detectedWindow.bottom > m_state->detectedWindow.top) {
                            m_state->dragStart = {static_cast<LONG>(m_state->detectedWindow.left),
                                                  static_cast<LONG>(m_state->detectedWindow.top)};
                            m_state->dragEnd = {static_cast<LONG>(m_state->detectedWindow.right),
                                                static_cast<LONG>(m_state->detectedWindow.bottom)};
                            m_state->cornerRadius = m_state->detectedWindowCornerRadius;
                            m_state->state = OverlayState::Selected;
                            m_state->toolbarLayoutValid = false;
                            prepareMarkupBase();
                            rebuildToolbarButtons(currentSelectionRect());
                            syncShortcutHintContext();
                        } else {
                            return 0;
                        }
                    }
                    triggerExplicitQrScan();
                    return 0;
                }

                case CaptureShortcutAction::StartScrollCapture: {
                    ToolbarButton scrollBtn;
                    scrollBtn.command = ToolbarCommand::ScrollCapture;
                    executeToolbarCommand(scrollBtn);
                    return 0;
                }

                case CaptureShortcutAction::SaveSelectionAs: {
                    triggerSaveSelectionAs(hwnd);
                    return 0;
                }

                case CaptureShortcutAction::QuickSaveSelection: {
                    triggerQuickSave();
                    return 0;
                }

                case CaptureShortcutAction::ConfirmOrCommitUi:
                    if (const auto* dm = m_state->activePopupAs<DropdownMenuState>(); dm && dm->type != DropdownType::None) {
                        if (dm->hoveredIndex >= 0 && dm->hoveredIndex < static_cast<int>(dm->items.size())) {
                            commitDropdownSelection(dm->type, dm->items[dm->hoveredIndex].id);
                        } else {
                            closeDropdownMenu(*m_state, false);
                        }
                        m_renderer->invalidate();
                        return 0;
                    }
                    if (hasAnyCapturePopupOpen(*m_state)) {
                        closeAllCapturePopups(*m_state, false);
                        m_renderer->invalidate();
                        return 0;
                    }
                    if (m_state->isMarking) {
                        finishMarkup(m_state->currentCursor);
                    }
                    if (hasSelection) {
                        if (m_state->isRecordMode()) {
                            if (m_confirmCb) m_confirmCb({});
                        } else {
                            if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Default});
                        }
                        return 0;
                    }
                    if (m_state->detectedWindow.right > m_state->detectedWindow.left &&
                        m_state->detectedWindow.bottom > m_state->detectedWindow.top) {
                        m_state->dragStart = {static_cast<LONG>(m_state->detectedWindow.left),
                                             static_cast<LONG>(m_state->detectedWindow.top)};
                        m_state->dragEnd = {static_cast<LONG>(m_state->detectedWindow.right),
                                           static_cast<LONG>(m_state->detectedWindow.bottom)};
                        m_state->cornerRadius = m_state->detectedWindowCornerRadius;
                        m_state->state = OverlayState::Selected;
                        prepareMarkupBase();
                        if (m_state->isRecordMode()) {
                            if (m_confirmCb) m_confirmCb({});
                        } else {
                            if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Default});
                        }
                    }
                    return 0;

                case CaptureShortcutAction::CopySelectionAndFinish:
                    if (m_state->isMarking) {
                        finishMarkup(m_state->currentCursor);
                    }
                    if (hasSelection) {
                        if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Copy});
                    } else if (m_state->dragging) {
                        m_state->dragging = false;
                        m_state->state = OverlayState::Selected;
                        prepareMarkupBase();
                        if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Copy});
                    } else if (m_state->detectedWindow.right > m_state->detectedWindow.left &&
                               m_state->detectedWindow.bottom > m_state->detectedWindow.top) {
                        m_state->dragStart = {static_cast<LONG>(m_state->detectedWindow.left),
                                             static_cast<LONG>(m_state->detectedWindow.top)};
                        m_state->dragEnd = {static_cast<LONG>(m_state->detectedWindow.right),
                                           static_cast<LONG>(m_state->detectedWindow.bottom)};
                        m_state->cornerRadius = m_state->detectedWindowCornerRadius;
                        m_state->state = OverlayState::Selected;
                        prepareMarkupBase();
                        if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Copy});
                    }
                    return 0;

                case CaptureShortcutAction::HierarchicalEscape: {
                    CaptureEscapeContext escCtx;
                    escCtx.mode = m_state->overlayMode();
                    escCtx.overlayState = keyCtx.overlayState;
                    escCtx.hasOpenPopup = hasAnyCapturePopupOpen(*m_state);
                    escCtx.editingText = (keyCtx.editingText && m_state->activeElement != nullptr);
                    escCtx.hasAnyMarkup = m_state->markup.hasAnyMarkup();
                    escCtx.hasActiveElement = (m_state->activeElement != nullptr);
                    escCtx.isMarkupToolActive = m_state->isMarkupToolActive;
                    escCtx.dragging = m_state->dragging;
                    escCtx.isLongImageMode = m_state->isLongImageMode();
                    escCtx.historyMode = m_state->isHistoryMode();

                    switch (CaptureShortcutPolicy::resolveEscapeStep(escCtx)) {
                        case CaptureEscapeStep::ClosePopups:
                            closeAllCapturePopups(*m_state, true);
                            m_renderer->invalidate();
                            break;

                        case CaptureEscapeStep::ExitTextEdit:
                            if (m_state->activeElement) {
                                m_state->activeElement->isEditing = false;
                                m_state->isSelectingText = false;
                                if (m_state->activeElement->text.empty()) {
                                    m_state->markup.removeElement(m_state->activeElement->id);
                                    m_state->activeElement = nullptr;
                                }
                                m_renderer->markMarkupDirty();
                                m_renderer->invalidate();
                                syncShortcutHintContext();
                            }
                            break;

                        case CaptureEscapeStep::ExitMarkupEditing:
                            if (m_state->activeElement) {
                                m_state->activeElement->isActive = false;
                                m_state->activeElement = nullptr;
                            }
                            m_state->isMarkupToolActive = false;
                            closeAllCapturePopups(*m_state, true);
                            m_state->toolbarLayoutValid = false;
                            m_renderer->markMarkupDirty();
                            m_renderer->invalidate();
                            updateHoverCursor(m_state->currentCursor);
                            syncShortcutHintContext();
                            break;

                        case CaptureEscapeStep::ExitHistoryMode:
                            exitHistoryRecallToLive(hwnd);
                            break;

                        case CaptureEscapeStep::CancelOverlay:
                            m_state->dragging = false;
                            m_state->isMarking = false;
                            m_state->isManipulating = false;
                            ShortcutHintOverlay::instance().hide();
                            if (m_cancelCb) m_cancelCb();
                            break;
                    }
                    return 0;
                }

                case CaptureShortcutAction::DelegateToTextEditor: {
                    if (!m_state->activeElement) return 0;
                    const bool zh = tools3000::core::isUiLanguageChinese();
                    auto& elem = *m_state->activeElement;
                    std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(elem.text);

                    if (ctrl && (wParam == 'A' || wParam == 'a')) {
                        CaptureTextEditor::selectAll(wstr, elem.textCaret, elem.textSelAnchor);
                        elem.textLastCaretTick = GetTickCount();
                        m_state->textPreferredCaretX = -1.0f;
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                        return 0;
                    }

                    if (ctrl && (wParam == 'C' || wParam == 'c')) {
                        if (CaptureTextEditor::hasSelection(elem.textCaret, elem.textSelAnchor)) {
                            const std::wstring sub = CaptureTextEditor::selectedText(wstr, elem.textCaret, elem.textSelAnchor);
                            if (!sub.empty()) {
                                tools3000::core::WinUtils::copyToClipboard(sub, hwnd);
                                m_state->loupeToastUntil = GetTickCount() + 1400;
                                m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已复制选中文字", L"Selected text copied");
                                SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                                m_renderer->invalidate();
                            }
                        } else if (!wstr.empty()) {
                            tools3000::core::WinUtils::copyToClipboard(wstr, hwnd);
                            m_state->loupeToastUntil = GetTickCount() + 1400;
                            m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已复制标注文字", L"Annotation text copied");
                            SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                            m_renderer->invalidate();
                        }
                        return 0;
                    }

                    if (ctrl && (wParam == 'X' || wParam == 'x')) {
                        if (CaptureTextEditor::hasSelection(elem.textCaret, elem.textSelAnchor)) {
                            const std::wstring sub = CaptureTextEditor::selectedText(wstr, elem.textCaret, elem.textSelAnchor);
                            if (!sub.empty()) {
                                m_state->markup.pushUndoSnapshot();
                                resetCoalescedUndo(*m_state);
                                tools3000::core::WinUtils::copyToClipboard(sub, hwnd);
                                CaptureTextEditor::insertText(wstr, elem.textCaret, elem.textSelAnchor, L"");
                                elem.text = tools3000::core::WinUtils::wstringToUtf8(wstr);
                                elem.textRenderSize = cv::Size(0, 0);
                                elem.textLastCaretTick = GetTickCount();
                                m_state->textPreferredCaretX = -1.0f;
                                m_state->loupeToastUntil = GetTickCount() + 1400;
                                m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已剪切选中文字", L"Selected text cut");
                                SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                                m_renderer->markMarkupDirty();
                                m_renderer->invalidate();
                            }
                        }
                        return 0;
                    }

                    if (ctrl && (wParam == 'V' || wParam == 'v')) {
                        std::wstring clipWstr;
                        {
                            tools3000::core::ScopedClipboardSession clipSession;
                            if (clipSession.open(nullptr, 4, 5)) {
                                if (IsClipboardFormatAvailable(CF_UNICODETEXT)) {
                                    if (HANDLE hData = GetClipboardData(CF_UNICODETEXT)) {
                                        if (const wchar_t* pText = static_cast<const wchar_t*>(GlobalLock(hData))) {
                                            clipWstr = pText;
                                            GlobalUnlock(hData);
                                        }
                                    }
                                }
                            }
                        }
                        if (!clipWstr.empty()) {
                            (void)insertTextIntoActiveTextEditor(hwnd, clipWstr);
                        }
                        return 0;
                    }

                    if (wParam == VK_LEFT) {
                        CaptureTextEditor::moveLeft(wstr, elem.textCaret, elem.textSelAnchor, shift, ctrl);
                        elem.textLastCaretTick = GetTickCount();
                        m_state->textPreferredCaretX = -1.0f;
                        syncImeCompositionWindow(hwnd);
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                        return 0;
                    }

                    if (wParam == VK_RIGHT) {
                        CaptureTextEditor::moveRight(wstr, elem.textCaret, elem.textSelAnchor, shift, ctrl);
                        elem.textLastCaretTick = GetTickCount();
                        m_state->textPreferredCaretX = -1.0f;
                        syncImeCompositionWindow(hwnd);
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                        return 0;
                    }

                    if (wParam == VK_HOME) {
                        if (elem.isCurvedText) {
                            elem.textCaret = 0;
                            if (!shift) elem.textSelAnchor = 0;
                        } else {
                            const float maxContentW = syncTextElementWrapWidth(elem);
                            const auto typo = CaptureTextEditor::makeTypographySpec(
                                elem.fontFamily, elem.fontBold, elem.fontItalic, elem.fontUnderline,
                                static_cast<int>(elem.textAlign), elem.textMaxWidth, elem.hasCustomTextWidth, elem.fontSize);
                            const auto layout = CaptureTextEditor::buildLayout(wstr, elem.fontSize, maxContentW, typo);
                            CaptureTextEditor::moveHomeInLayout(layout, wstr, elem.textCaret, elem.textSelAnchor, shift, ctrl);
                        }
                        elem.textLastCaretTick = GetTickCount();
                        m_state->textPreferredCaretX = -1.0f;
                        syncImeCompositionWindow(hwnd);
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                        return 0;
                    }

                    if (wParam == VK_END) {
                        if (elem.isCurvedText) {
                            elem.textCaret = wstr.size();
                            if (!shift) elem.textSelAnchor = wstr.size();
                        } else {
                            const float maxContentW = syncTextElementWrapWidth(elem);
                            const auto typo = CaptureTextEditor::makeTypographySpec(
                                elem.fontFamily, elem.fontBold, elem.fontItalic, elem.fontUnderline,
                                static_cast<int>(elem.textAlign), elem.textMaxWidth, elem.hasCustomTextWidth, elem.fontSize);
                            const auto layout = CaptureTextEditor::buildLayout(wstr, elem.fontSize, maxContentW, typo);
                            CaptureTextEditor::moveEndInLayout(layout, wstr, elem.textCaret, elem.textSelAnchor, shift, ctrl);
                        }
                        elem.textLastCaretTick = GetTickCount();
                        m_state->textPreferredCaretX = -1.0f;
                        syncImeCompositionWindow(hwnd);
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                        return 0;
                    }

                    if (wParam == VK_UP || wParam == VK_DOWN) {
                        if (!elem.isCurvedText) {
                            const float maxContentW = syncTextElementWrapWidth(elem);
                            const auto typo = CaptureTextEditor::makeTypographySpec(
                                elem.fontFamily, elem.fontBold, elem.fontItalic, elem.fontUnderline,
                                static_cast<int>(elem.textAlign), elem.textMaxWidth, elem.hasCustomTextWidth, elem.fontSize);
                            const auto layout = CaptureTextEditor::buildLayout(wstr, elem.fontSize, maxContentW, typo);
                            CaptureTextEditor::moveVertical(
                                layout, wstr, elem.textCaret, elem.textSelAnchor,
                                (wParam == VK_UP) ? -1 : 1, shift, m_state->textPreferredCaretX);
                            elem.textLastCaretTick = GetTickCount();
                            syncImeCompositionWindow(hwnd);
                            m_renderer->markMarkupDirty();
                            m_renderer->invalidate();
                        }
                        return 0;
                    }

                    if (wParam == VK_DELETE) {
                        if (!wstr.empty() || CaptureTextEditor::hasSelection(elem.textCaret, elem.textSelAnchor)) {
                            pushCoalescedElementUndo(*m_state, 650);
                        }
                        if (CaptureTextEditor::deleteForward(wstr, elem.textCaret, elem.textSelAnchor, ctrl)) {
                            elem.text = tools3000::core::WinUtils::wstringToUtf8(wstr);
                            ensureActiveTextBoundsAfterEdit(elem);
                        }
                        elem.textLastCaretTick = GetTickCount();
                        m_state->textPreferredCaretX = -1.0f;
                        syncImeCompositionWindow(hwnd);
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                        return 0;
                    }
                    return 0;
                }
            }
            return 0;
        }

        case WM_TIMER: {
            if (this && wParam == COARSE_DETECT_DEFER_TIMER_ID) {
                handleCoarseDetectDeferTimer(hwnd);
                return 0;
            }
            if (this && wParam == DETECT_EXPANSION_DWELL_TIMER_ID) {
                handleExpansionDwellTimer(hwnd);
                return 0;
            }
            if (this && wParam == DETECT_FAST_SWEEP_SETTLE_TIMER_ID) {
                handleFastSweepSettleTimer(hwnd);
                return 0;
            }
            if (this && wParam == DETECT_HOVER_DEBOUNCE_TIMER_ID) {
                handleHoverDebounceTimer(hwnd);
                return 0;
            }
            if (this && wParam == HOVER_MENU_TIMER_ID) {
                handleHoverMenuTimer(hwnd);
                return 0;
            }
            if (this && wParam == SELECTION_QR_DEBOUNCE_TIMER_ID) {
                handleSelectionQrDebounceTimer(hwnd);
                return 0;
            }
            if (this && wParam == RENDER_TIMER_ID) {
                if (m_state->isFadingOut) {
                    DWORD elapsed = GetTickCount() - m_state->fadeOutStart;
                    if (elapsed >= 150) {
                        if (m_cancelCb) m_cancelCb();
                    } else {
                        float alpha = 1.0f - (elapsed / 150.0f);
                        SetLayeredWindowAttributes(hwnd, 0, static_cast<BYTE>(alpha * 255), LWA_ALPHA);
                    }
                    return 0;
                }

                // 父子层级切换微动效（真实 QPC 流逝时钟 + 子步进临界阻尼弹簧，~90ms 干脆收口且抗掉帧）
                if (m_state->isHierarchyAnimating) {
                    LARGE_INTEGER nowQpc{}, freqQpc{};
                    QueryPerformanceCounter(&nowQpc);
                    QueryPerformanceFrequency(&freqQpc);
                    const float realDt = computeClampedQpcDtSeconds(
                        nowQpc.QuadPart, m_lastHierarchyAnimQpc, freqQpc.QuadPart);
                    m_lastHierarchyAnimQpc = nowQpc.QuadPart;

                    const float springStiffness = m_state->hierarchyAnimFastExpansion
                        ? kExpansionSpringStiffness
                        : kHierarchySpringStiffness;
                    const float springDamping = m_state->hierarchyAnimFastExpansion
                        ? kExpansionSpringDamping
                        : kHierarchySpringDamping;
                    const bool settled = stepSelectionSpringRectWithParams(
                        m_state->animDetectedWindowRect,
                        m_state->targetDetectedWindowRect,
                        m_state->animVelocity,
                        realDt,
                        springStiffness,
                        springDamping);
                    if (settled) {
                        m_state->isHierarchyAnimating = false;
                        m_state->hierarchyAnimFastExpansion = false;
                        m_lastHierarchyAnimQpc = 0;
                    }
                    m_renderer->invalidate();
                } else {
                    m_lastHierarchyAnimQpc = 0;
                }
                
                // 长图 Smartisan 首尾裁切标尺拖至上下视口边缘时 60fps 平滑自动滚屏与切口同步推进
                bool edgeAutoScrolling = false;
                if (m_state->isLongImageMode() && m_state->isAdjustingSelection &&
                    (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0) {
                    const float curScale = std::clamp(m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f, 1.0f, 5.0f);
                    const float edgeZone = 44.0f * curScale;
                    const auto& stg = m_state->longCanvas.stageRect;
                    const float cy = static_cast<float>(m_state->currentCursor.y);
                    float scrollDelta = 0.0f;
                    if (cy < stg.top + edgeZone) {
                        const float ratio = std::clamp((stg.top + edgeZone - cy) / edgeZone, 0.0f, 1.0f);
                        scrollDelta = -(3.5f + ratio * 24.0f) * curScale;
                    } else if (cy > stg.bottom - edgeZone) {
                        const float ratio = std::clamp((cy - (stg.bottom - edgeZone)) / edgeZone, 0.0f, 1.0f);
                        scrollDelta = (3.5f + ratio * 24.0f) * curScale;
                    }
                    if (std::abs(scrollDelta) > 0.1f) {
                        edgeAutoScrolling = true;
                        const float prevScrollY = m_state->longCanvas.scrollY;
                        m_state->longCanvas.scrollY += scrollDelta;
                        m_state->clampLongCanvasScroll();
                        if (std::abs(m_state->longCanvas.scrollY - prevScrollY) > 0.1f) {
                            const auto curDoc = m_state->screenToDoc(
                                static_cast<float>(m_state->currentCursor.x), cy);
                            if (m_state->hasSelAdjustStart) {
                                const int totalDx = static_cast<int>(std::lround(curDoc.x - m_state->selAdjustStartDocPt.x));
                                const int totalDy = static_cast<int>(std::lround(curDoc.y - m_state->selAdjustStartDocPt.y));
                                adjustSelectionFromSnapshot(m_state->selAdjustStartRect, m_state->selAdjustHandle, totalDx, totalDy);
                                m_state->longCanvas.lastSelAdjustDocPt = curDoc;
                            } else {
                                const int dx = static_cast<int>(std::trunc(curDoc.x - m_state->longCanvas.lastSelAdjustDocPt.x));
                                const int dy = static_cast<int>(std::trunc(curDoc.y - m_state->longCanvas.lastSelAdjustDocPt.y));
                                if (dx != 0 || dy != 0) {
                                    adjustSelection(m_state->selAdjustHandle, dx, dy);
                                    m_state->longCanvas.lastSelAdjustDocPt.x += static_cast<float>(dx);
                                    m_state->longCanvas.lastSelAdjustDocPt.y += static_cast<float>(dy);
                                }
                            }
                            m_renderer->invalidate();
                        }
                    }
                }

                // 取色放大镜：复制成功提示的存续期间持续重绘，到期后再渲染一帧将其清除
                if (m_state->loupeToastUntil != 0) {
                    m_renderer->invalidate();
                    if (GetTickCount() >= m_state->loupeToastUntil) m_state->loupeToastUntil = 0;
                }
                // 文字编辑期间仅当 480ms 光标显隐状态发生翻转且未处于拖拽精灵期时重算标注图层，避免打断 120FPS 平移或每 16ms 全画布克隆重绘。
                bool editingText = m_state->activeElement &&
                                   m_state->activeElement->tool == MarkupTool::Text &&
                                   m_state->activeElement->isEditing;
                if (editingText && !m_state->isManipulating && !m_renderer->isElementDragSpriteActive()) {
                    const auto* elem = m_state->activeElement;
                    const uint32_t nowTick = GetTickCount();
                    const bool recentlyMoved = (elem->textLastCaretTick != 0) &&
                                               ((nowTick - elem->textLastCaretTick) < 520u);
                    const bool showCursor = recentlyMoved || ((nowTick / 480u) % 2u == 0u) || elem->text.empty();
                    if (m_renderer->needsRender()) {
                        m_lastEditedElementId = elem->id;
                        m_lastTextCaretVisible = showCursor;
                    } else if (elem->id != m_lastEditedElementId || showCursor != m_lastTextCaretVisible) {
                        m_lastEditedElementId = elem->id;
                        m_lastTextCaretVisible = showCursor;
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                    }
                } else {
                    m_lastEditedElementId = 0;
                }
                if (m_renderer->needsRender()) {
                    m_renderer->clearNeedsRender();
                    InvalidateRect(hwnd, nullptr, FALSE);
                }

                // 动效已结束且微晶徽章已过淡出时间、无取色提示、无文字编辑，销毁计时器实现零空闲开销
                if (!m_state->isHierarchyAnimating &&
                    !edgeAutoScrolling &&
                    GetTickCount() >= m_state->hierarchyBadgeFadeOutUntil &&
                    m_state->loupeToastUntil == 0 && !editingText) {
                    KillTimer(hwnd, RENDER_TIMER_ID);
                }
            }
            return 0;
        }

        default:
            return DefWindowProcW(hwnd, msg, wParam, lParam);
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

bool CaptureInput::insertTextIntoActiveTextEditor(HWND hwnd, const std::wstring& rawText) {
    if (!m_state || !m_renderer || rawText.empty() || !isTextInputActive()) {
        return false;
    }
    auto& elem = *m_state->activeElement;
    std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(elem.text);
    std::wstring normalized;
    normalized.reserve(rawText.size());
    for (size_t i = 0; i < rawText.size(); ++i) {
        if (rawText[i] == L'\r') {
            if (i + 1 < rawText.size() && rawText[i + 1] == L'\n') continue;
            normalized.push_back(L'\n');
        } else {
            normalized.push_back(rawText[i]);
        }
    }
    m_state->markup.pushUndoSnapshot();
    resetCoalescedUndo(*m_state);
    CaptureTextEditor::insertText(wstr, elem.textCaret, elem.textSelAnchor, normalized);
    elem.text = tools3000::core::WinUtils::wstringToUtf8(wstr);
    ensureActiveTextBoundsAfterEdit(elem);
    elem.textLastCaretTick = GetTickCount();
    m_state->textPreferredCaretX = -1.0f;
    HWND targetHwnd = hwnd ? hwnd : m_hwnd;
    if (targetHwnd && IsWindow(targetHwnd)) {
        syncImeCompositionWindow(targetHwnd);
        SetTimer(targetHwnd, RENDER_TIMER_ID, 16, nullptr);
    }
    m_renderer->markMarkupDirty();
    m_renderer->invalidate();
    return true;
}

void CaptureInput::cancelPendingHoverDebounce(HWND hwnd) noexcept {
    m_hasPendingHoverDebounce = false;
    HWND targetHwnd = hwnd ? hwnd : m_hwnd;
    if (targetHwnd && IsWindow(targetHwnd)) {
        KillTimer(targetHwnd, DETECT_HOVER_DEBOUNCE_TIMER_ID);
    }
}

void CaptureInput::handleHoverDebounceTimer(HWND hwnd) {
    if (hwnd && IsWindow(hwnd)) {
        KillTimer(hwnd, DETECT_HOVER_DEBOUNCE_TIMER_ID);
    }
    if (!m_hasPendingHoverDebounce || !m_state ||
        m_state->state.load() != OverlayState::Selecting ||
        m_state->dragging || !m_state->options.autoDetectWindow ||
        m_state->detectedWindowHierarchyUserLocked) {
        m_hasPendingHoverDebounce = false;
        return;
    }
    const POINT targetPt = m_pendingHoverDebounceScreenPt;
    m_hasPendingHoverDebounce = false;
    m_lastHoverProbeMs = steadyClockNowMs();
    updateWindowDetectionAtCursor(hwnd, targetPt, /*allowAsyncRefine=*/true);
    if (m_renderer) {
        m_renderer->invalidate();
    }
}

void CaptureInput::reapplyDetectionGranularity(HWND hwnd) {
    if (!m_state || m_state->detectedWindowCandidates.empty()) {
        return;
    }
    const auto candidates = m_state->detectedWindowCandidates;
    applyDetectedCandidates(candidates, /*animate=*/true, hwnd, /*fastExpansionAnim=*/true);
    if (m_renderer) {
        m_renderer->invalidate();
    }
}

void CaptureInput::enterOrStepHistoryRecall(HWND hwnd, int delta) {
    if (!m_state || !m_renderer || m_state->isLongImageMode() ||
        m_state->isModelessPinEditMode() || CaptureOverlay::instance().isEditingPinned()) {
        return;
    }
    const int total = CaptureHistory::instance().count();
    if (total <= 0) {
        const bool zh = tools3000::core::isUiLanguageChinese();
        m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"暂无历史截图", L"No capture history");
        m_state->loupeToastUntil = GetTickCount() + 1800;
        if (hwnd && IsWindow(hwnd)) SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
        m_renderer->invalidate();
        return;
    }
    const auto* hr = m_state->historyRecallState();
    const int targetIdx = hr ? std::clamp(hr->historyIndex + delta, 0, total - 1) : 0;
    if (hr && targetIdx == hr->historyIndex) {
        m_renderer->invalidate();
        return;
    }
    cancelAllDetectionStabilizers(hwnd);
    if (!capture_history_recall::mountHistoryEntryAsLiveCanvas(*m_state, hwnd, targetIdx)) {
        return;
    }
    m_renderer->markMarkupDirty();
    m_renderer->updateScreenBitmap(m_state->frozenScreen);
    m_renderer->invalidate();
    updateHoverCursor(m_state->currentCursor);
    syncShortcutHintContext();
}

void CaptureInput::exitHistoryRecallToLive(HWND hwnd) {
    if (!m_state || !m_renderer || !m_state->isHistoryMode()) {
        return;
    }
    cancelAllDetectionStabilizers(hwnd);
    if (!capture_history_recall::restoreLiveScreenFromHistoryRecall(*m_state)) {
        return;
    }
    m_renderer->markMarkupDirty();
    m_renderer->updateScreenBitmap(m_state->frozenScreen);
    m_renderer->invalidate();
    updateHoverCursor(m_state->currentCursor);
    syncShortcutHintContext();
}

} // namespace tools3000::capture
