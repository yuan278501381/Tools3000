// ─────────────────────────────────────────────────────────────────────────────
// CaptureInputCommands.cpp — 截图工具栏命令执行与下拉菜单提交子模块
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureBindings.h"
#include <algorithm>
#include "core/i18n/UiI18n.h"
#include "core/stats/StatsManager.h"
#include "capture/CaptureFeedbackSound.h"
#include <windowsx.h>
#include "capture/CaptureInputInternal.h"
#include "capture/CaptureOverlay.h"
#include "capture/CaptureHistory.h"
#include "capture/CaptureHistoryRecallHelper.h"
#include "capture/CaptureRegionHistory.h"
#include "capture/ClipboardUtils.h"
#include "capture/PinWindow.h"
#include "capture/ScreenCapture.h"
#include "capture/ScrollCapture.h"
#include "capture/ScrollCaptureOverlay.h"
#include "capture/ScrollCaptureEditorOverlay.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/CornerRadiusHelper.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/CaptureToolbarCustomizer.h"
#include "capture/CaptureToolbarAccessibility.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureShortcutPolicy.h"
#include "capture/CaptureTextEditor.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureStylePopover.h"
#include "capture/CaptureColorDialog.h"
#include "capture/CaptureHoverMenuPolicy.h"
#include "capture/CaptureHudPalette.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/MarkupArrowGeometry.h"
#include "capture/MarkupCurvedText.h"
#include "capture/CaptureMarkupPreferences.h"
#include "capture/CaptureFilenameTemplate.h"
#include "capture/WatermarkRenderer.h"
#include "capture/TextAnnotationHelper.h"
#include "ocr/OcrEngine.h"
#include "core/config/ConfigManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/accessibility/OverlayAnnouncement.h"
#include "core/logger/Logger.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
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

void CaptureInput::executeToolbarCommand(const ToolbarButton& button, bool pointerClick) {
    // CaptureInput only receives window messages on the overlay UI thread. The
    // announcement therefore never calls UIA/Win32 from a hook or worker
    // thread, and remains invisible to sighted users.
    tools3000::core::accessibility::announceOverlay(
        m_hwnd, toolbarButtonAccessibleName(button));

    if (button.command == ToolbarCommand::StartCollage) {
        if (m_state->canStartCollage()) startCollage(nullptr);
        return;
    }
    // Opening the menu must not commit a partially drawn line or deselect the active object.
    if (button.command == ToolbarCommand::ToggleToolbarCustomizer) {
        if (m_state->toolbarCustomizer.visible) closeToolbarCustomizerPopover(*m_state);
        else {
            closeAllCapturePopups(*m_state, false);
            const auto surf = m_state->toolbarLayoutSurface;
            openToolbarCustomizerPopover(*m_state, button.rect, surf, &m_state->toolbarLayoutViewport, true);
        }
        if (m_renderer) m_renderer->invalidate();
        return;
    }
    if (m_state->isDrawingMultiPointLine) {
        const bool keepMultiPointAlive =
            (button.command == ToolbarCommand::SelectColor ||
             button.command == ToolbarCommand::ChooseCustomColor ||
             button.command == ToolbarCommand::CycleStrokeWidth ||
             button.command == ToolbarCommand::ToggleLineStyleDropdown ||
             button.command == ToolbarCommand::SelectLineStyle ||
             button.command == ToolbarCommand::ToggleCurveMode ||
             button.command == ToolbarCommand::ToggleLineArrow ||
             button.command == ToolbarCommand::ToggleStartCapDropdown ||
             button.command == ToolbarCommand::SelectStartCap ||
             button.command == ToolbarCommand::ToggleEndCapDropdown ||
             button.command == ToolbarCommand::SelectEndCap);
        if (!keepMultiPointAlive) {
            const bool shouldCommit =
                (button.command != ToolbarCommand::Cancel &&
                 button.command != ToolbarCommand::Clear);
            finalizeMultiPointLine(shouldCommit);
        }
    }

    // 仅在切换其他工具或执行重置/确认时退出选中态；改颜色/属性或选择相同工具时保留当前激活元素
    if (button.command != ToolbarCommand::SelectColor &&
        button.command != ToolbarCommand::ChooseCustomColor &&
        button.command != ToolbarCommand::ToggleFill &&
        button.command != ToolbarCommand::ToggleTextOutline &&
        button.command != ToolbarCommand::SelectTextOutlineColor &&
        button.command != ToolbarCommand::ToggleCurvedTextMode &&
        button.command != ToolbarCommand::ToggleTextFontDropdown &&
        button.command != ToolbarCommand::ToggleTextStyleDropdown &&
        button.command != ToolbarCommand::SelectTextColorTarget &&
        button.command != ToolbarCommand::SelectColorChannel &&
        button.command != ToolbarCommand::ClearColorChannel &&
        button.command != ToolbarCommand::ToggleArrowShadow &&
        button.command != ToolbarCommand::ToggleArrowAppearanceDropdown &&
        button.command != ToolbarCommand::CycleStrokeWidth &&
        button.command != ToolbarCommand::CycleElementCornerRadius &&
        button.command != ToolbarCommand::ToggleLineStyleDropdown &&
        button.command != ToolbarCommand::SelectLineStyle &&
        button.command != ToolbarCommand::ToggleArrowStyleDropdown &&
        button.command != ToolbarCommand::SelectArrowStyle &&
        button.command != ToolbarCommand::ToggleCurveMode &&
        button.command != ToolbarCommand::ToggleLineArrow &&
        button.command != ToolbarCommand::ToggleStartCapDropdown &&
        button.command != ToolbarCommand::SelectStartCap &&
        button.command != ToolbarCommand::ToggleEndCapDropdown &&
        button.command != ToolbarCommand::SelectEndCap &&
        button.command != ToolbarCommand::SelectMosaicType &&
        button.command != ToolbarCommand::ToggleEffectBrushMode &&
        button.command != ToolbarCommand::SelectTextMarkupMode &&
        button.command != ToolbarCommand::ToggleNumberShape &&
        button.command != ToolbarCommand::ToggleNumberFormatDropdown &&
        button.command != ToolbarCommand::ToggleSpotlightShape &&
        button.command != ToolbarCommand::CycleSpotlightDim &&
        button.command != ToolbarCommand::CycleMagnifierScale &&
        button.command != ToolbarCommand::ToggleMagnifierCallout &&
        button.command != ToolbarCommand::ToggleMagnifierCalloutStyleDropdown &&
        button.command != ToolbarCommand::ResetNumberCounter &&
        button.command != ToolbarCommand::ToggleBeautyShell &&
        button.command != ToolbarCommand::ToggleCaptureWatermark &&
        button.command != ToolbarCommand::CycleBeautyStyle &&
        button.command != ToolbarCommand::CycleBeautyMacTheme &&
        button.command != ToolbarCommand::CycleBeautyBg &&
        button.command != ToolbarCommand::CycleBeautyPadding &&
        button.command != ToolbarCommand::CycleBeautyRadius &&
        button.command != ToolbarCommand::SideCycleAspectRatio &&
        button.command != ToolbarCommand::SideInvertSelection &&
        button.command != ToolbarCommand::RecordToggleKeycast &&
        button.command != ToolbarCommand::RecordToggleSystemAudio &&
        button.command != ToolbarCommand::RecordToggleMicrophone &&
        button.command != ToolbarCommand::RecordSelectMicSource &&
        button.command != ToolbarCommand::RecordToggleFormat &&
        button.command != ToolbarCommand::RecordCycleFps &&
        button.command != ToolbarCommand::RecordCycleQuality &&
        button.command != ToolbarCommand::RecordCycleClickEffect &&
        button.command != ToolbarCommand::RecordToggleSettingsMenu &&
        button.command != ToolbarCommand::SelectTool) {
        if (m_state->activeElement) {
            m_state->activeElement->isActive = false;
            m_state->activeElement->isEditing = false;
            if (m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->text.empty()) {
                m_state->markup.removeElement(m_state->activeElement->id);
            }
            m_state->activeElement = nullptr;
            resetCoalescedUndo(*m_state);
            m_renderer->markMarkupDirty();
        }
    }

    auto formatHexColor = [](const MarkupColor& c) -> std::string {
        char buf[16]{};
        snprintf(buf, sizeof(buf), "#%02x%02x%02x", c.r, c.g, c.b);
        return std::string(buf);
    };

    switch (button.command) {
        case ToolbarCommand::SelectTool:
            if (!button.isSecondary) {
                toggleOrSetTool(button.tool);
            } else {
                setCurrentTool(button.tool);
            }
            return;

        case ToolbarCommand::SelectColor: {
            const bool forText = (button.tool == MarkupTool::Text || m_state->currentTool == MarkupTool::Text ||
                                  (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text));
            const bool altHeld = (GetKeyState(VK_MENU) & 0x8000) != 0;

            if (forText && m_state->currentTextColorTarget != TextColorTarget::Text) {
                auto& cfg = tools3000::core::ConfigManager::instance();
                if (m_state->currentTextColorTarget == TextColorTarget::Outline) {
                    m_state->currentTextOutline = true;
                    m_state->currentTextOutlineColor = button.color;
                    if (m_state->currentOutlineWidth <= 0) m_state->currentOutlineWidth = 2;
                    cfg.set<bool>("/capture/markup/text/outline", true);
                    cfg.set<std::string>("/capture/markup/text/outlineColor", formatHexColor(button.color));
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->textOutline = true;
                        m_state->activeElement->textOutlineColor = button.color;
                        m_state->activeElement->hasCustomOutline = true;
                        if (m_state->activeElement->outlineThickness <= 0.05f) {
                            m_state->activeElement->outlineThickness = static_cast<float>(m_state->currentOutlineWidth);
                        }
                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                    }
                } else if (m_state->currentTextColorTarget == TextColorTarget::BoxBorder) {
                    const bool isCurved = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text)
                        ? m_state->activeElement->isCurvedText
                        : m_state->currentCurvedTextMode;
                    m_state->currentTextBoxBorderColor = button.color;
                    if (isCurved) {
                        m_state->currentCurvedTextShowPath = true;
                        cfg.set<bool>("/capture/markup/text/curvedShowPath", true);
                    } else {
                        m_state->currentTextBoxBorder = true;
                        cfg.set<bool>("/capture/markup/text/boxBorder", true);
                    }
                    cfg.set<std::string>("/capture/markup/text/boxBorderColor", formatHexColor(button.color));
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->textBoxBorderColor = button.color;
                        if (m_state->activeElement->isCurvedText) {
                            m_state->activeElement->curvedTextShowPath = true;
                        } else {
                            m_state->activeElement->textBoxBorder = true;
                        }
                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                    }
                } else if (m_state->currentTextColorTarget == TextColorTarget::BoxFill) {
                    m_state->currentTextBoxFill = true;
                    m_state->currentTextBoxFillColor = button.color;
                    m_state->currentFillMode = false;
                    cfg.set<bool>("/capture/markup/text/boxFill", true);
                    cfg.set<std::string>("/capture/markup/text/boxFillColor", formatHexColor(button.color));
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->textBoxFill = true;
                        m_state->activeElement->textBoxFillColor = button.color;
                        m_state->activeElement->fill = false;
                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                    }
                }
                m_state->toolbarLayoutValid = false;
                break;
            }

            const bool forShape = !forText &&
                                  (button.tool == MarkupTool::Rectangle || button.tool == MarkupTool::Ellipse ||
                                   m_state->currentTool == MarkupTool::Rectangle || m_state->currentTool == MarkupTool::Ellipse);
            if (forShape) {
                if (m_state->currentShapeColorChannel == 1) {
                    m_state->currentShapeFillColor = button.color;
                    m_state->currentFillMode = true;
                    if (m_state->activeElement &&
                        (m_state->activeElement->tool == MarkupTool::Rectangle ||
                         m_state->activeElement->tool == MarkupTool::Ellipse)) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        if (!m_state->activeElement->fill) {
                            m_state->activeElement->textOutlineColor = m_state->activeElement->color;
                            m_state->activeElement->outlineThickness = m_state->currentShapeBorderEnabled
                                ? m_state->activeElement->thickness
                                : 0.0f;
                            m_state->activeElement->hasCustomOutline = true;
                            m_state->activeElement->fill = true;
                        }
                        m_state->activeElement->color = button.color;
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                    }
                } else {
                    m_state->currentColor = button.color;
                    m_state->currentShapeBorderEnabled = true;
                    m_state->saveCurrentToToolFamily(m_state->currentTool);
                    if (m_state->activeElement &&
                        (m_state->activeElement->tool == MarkupTool::Rectangle ||
                         m_state->activeElement->tool == MarkupTool::Ellipse)) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        if (m_state->activeElement->fill) {
                            m_state->activeElement->textOutlineColor = button.color;
                            m_state->activeElement->hasCustomOutline = true;
                            if (m_state->activeElement->outlineThickness <= 0.05f) {
                                m_state->activeElement->outlineThickness = static_cast<float>(std::clamp(m_state->currentStrokeWidth, 1, 30));
                            }
                        } else {
                            m_state->activeElement->color = button.color;
                        }
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                    }
                }
                m_state->toolbarLayoutValid = false;
                break;
            }

            const bool editBorder = (m_state->isEditingOutlineColor || altHeld) &&
                                    button.tool != MarkupTool::Magnifier &&
                                    m_state->currentTool != MarkupTool::Magnifier;
            if (editBorder) {
                const bool isArrow = (button.tool == MarkupTool::Arrow || m_state->currentTool == MarkupTool::Arrow ||
                                      (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Arrow));
                int activeW = m_state->currentOutlineWidth;
                if (isArrow) {
                    m_state->currentArrowOutlineColor = button.color;
                    if (m_state->currentArrowOutlineWidth <= 0) m_state->currentArrowOutlineWidth = 2;
                    activeW = m_state->currentArrowOutlineWidth;
                } else {
                    m_state->currentTextOutlineColor = button.color;
                    if (m_state->currentOutlineWidth <= 0) m_state->currentOutlineWidth = 2;
                    activeW = m_state->currentOutlineWidth;
                }
                if (m_state->activeElement) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->textOutlineColor = button.color;
                    m_state->activeElement->hasCustomOutline = true;
                    if (!isArrow) {
                        m_state->activeElement->textOutline = true;
                    }
                    if (m_state->activeElement->outlineThickness <= 0.05f) {
                        m_state->activeElement->outlineThickness = static_cast<float>(activeW);
                    }
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                }
            } else {
                if (button.tool == MarkupTool::Magnifier || m_state->currentTool == MarkupTool::Magnifier) {
                    m_state->currentMagnifierColor = button.color;
                } else {
                    m_state->currentColor = button.color;
                }
                m_state->saveCurrentToToolFamily(m_state->currentTool);
                if (m_state->activeElement && m_state->activeElement->color != button.color) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->color = button.color;
                    if (m_state->activeElement->tool == MarkupTool::Spotlight) {
                        m_state->currentSpotlightBorder = true;
                        m_state->activeElement->spotlightShowBorder = true;
                    }
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                }
            }
            m_state->toolbarLayoutValid = false;
            break;
        }

        case ToolbarCommand::ChooseCustomColor: {
            static COLORREF customCustColors[16] = {
                RGB(239, 68, 68),   RGB(249, 115, 22),  RGB(234, 179, 8),   RGB(34, 197, 94),
                RGB(59, 130, 246),  RGB(139, 92, 246),  RGB(236, 72, 153),  RGB(20, 184, 166),
                RGB(15, 23, 42),    RGB(51, 65, 85),    RGB(100, 116, 139), RGB(255, 255, 255),
                RGB(124, 58, 237),  RGB(225, 29, 72),   RGB(2, 132, 199),   RGB(16, 185, 129)
            };

            int virX = GetSystemMetrics(SM_XVIRTUALSCREEN);
            int virY = GetSystemMetrics(SM_YVIRTUALSCREEN);
            RECT winRc{};
            if (m_hwnd && IsWindow(m_hwnd) && GetWindowRect(m_hwnd, &winRc)) {
                virX = winRc.left;
                virY = winRc.top;
            }
            POINT btnCenterScreen{};
            if (button.rect.right > button.rect.left) {
                btnCenterScreen.x = virX + static_cast<int>((button.rect.left + button.rect.right) * 0.5f);
                btnCenterScreen.y = virY + static_cast<int>((button.rect.top + button.rect.bottom) * 0.5f);
            } else {
                GetCursorPos(&btnCenterScreen);
            }
            const float topLocal = (m_state->primaryToolbarRect.bottom > m_state->primaryToolbarRect.top)
                ? std::min(m_state->primaryToolbarRect.top,
                           (m_state->secondaryToolbarRect.bottom > m_state->secondaryToolbarRect.top)
                               ? m_state->secondaryToolbarRect.top
                               : m_state->primaryToolbarRect.top)
                : static_cast<float>(btnCenterScreen.y - virY - 24);
            const float bottomLocal = (m_state->secondaryToolbarRect.bottom > m_state->secondaryToolbarRect.top)
                ? std::max(m_state->primaryToolbarRect.bottom, m_state->secondaryToolbarRect.bottom)
                : ((m_state->primaryToolbarRect.bottom > m_state->primaryToolbarRect.top)
                       ? m_state->primaryToolbarRect.bottom
                       : static_cast<float>(btnCenterScreen.y - virY + 24));

            const bool forMagnifier = (button.tool == MarkupTool::Magnifier || m_state->currentTool == MarkupTool::Magnifier);
            const bool forText = (button.tool == MarkupTool::Text || m_state->currentTool == MarkupTool::Text ||
                                  (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text));
            const bool forShape = !forMagnifier && !forText &&
                                  (button.tool == MarkupTool::Rectangle || button.tool == MarkupTool::Ellipse ||
                                   m_state->currentTool == MarkupTool::Rectangle || m_state->currentTool == MarkupTool::Ellipse);
            const bool altHeld = (GetKeyState(VK_MENU) & 0x8000) != 0;
            const bool editBorder = (m_state->isEditingOutlineColor || altHeld) && !forMagnifier && !forText && !forShape;
            MarkupColor initCol = m_state->resolveActivePaletteColor(m_state->currentTool);

            CaptureColorDialogRequest dlgReq{};
            dlgReq.ownerHwnd = m_hwnd;
            dlgReq.anchorCenterScreen = btnCenterScreen;
            dlgReq.toolbarTopScreen = virY + static_cast<int>(topLocal);
            dlgReq.toolbarBottomScreen = virY + static_cast<int>(bottomLocal);
            dlgReq.initialColor = RGB(initCol.r, initCol.g, initCol.b);
            dlgReq.customColors = customCustColors;

            ReleaseCapture();
            m_state->hoverMenu.modalDialogActive = true;
            cancelHoverMenuTimers(m_hwnd);
            const auto dlgRes = showCaptureColorDialog(dlgReq);
            m_state->hoverMenu.modalDialogActive = false;
            if (m_hwnd && IsWindow(m_hwnd)) {
                SetWindowPos(m_hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                             SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                SetForegroundWindow(m_hwnd);
                SetFocus(m_hwnd);
            }
            if (dlgRes.accepted) {
                const uint8_t r = GetRValue(dlgRes.chosenColor);
                const uint8_t g = GetGValue(dlgRes.chosenColor);
                const uint8_t b = GetBValue(dlgRes.chosenColor);
                const uint8_t keepAlpha = (initCol.a > 0) ? initCol.a : 255;
                m_state->customColor = MarkupColor(r, g, b, keepAlpha);
                m_state->hasCustomColor = true;
                auto& cfg = tools3000::core::ConfigManager::instance();
                const std::string hexStr = formatHexColor(m_state->customColor);

                if (forText && m_state->currentTextColorTarget != TextColorTarget::Text) {
                    if (m_state->currentTextColorTarget == TextColorTarget::Outline) {
                        m_state->currentTextOutline = true;
                        m_state->currentTextOutlineColor = m_state->customColor;
                        if (m_state->currentOutlineWidth <= 0) m_state->currentOutlineWidth = 2;
                        cfg.set<bool>("/capture/markup/text/outline", true);
                        cfg.set<std::string>("/capture/markup/text/outlineColor", hexStr);
                        if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                            m_state->markup.pushUndoSnapshot();
                            resetCoalescedUndo(*m_state);
                            m_state->activeElement->textOutline = true;
                            m_state->activeElement->textOutlineColor = m_state->customColor;
                            m_state->activeElement->hasCustomOutline = true;
                            m_state->activeElement->textRenderSize = cv::Size(0, 0);
                            m_renderer->markMarkupDirty();
                        }
                    } else if (m_state->currentTextColorTarget == TextColorTarget::BoxBorder) {
                        const bool isCurved = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text)
                            ? m_state->activeElement->isCurvedText
                            : m_state->currentCurvedTextMode;
                        m_state->currentTextBoxBorderColor = m_state->customColor;
                        if (isCurved) {
                            m_state->currentCurvedTextShowPath = true;
                            cfg.set<bool>("/capture/markup/text/curvedShowPath", true);
                        } else {
                            m_state->currentTextBoxBorder = true;
                            cfg.set<bool>("/capture/markup/text/boxBorder", true);
                        }
                        cfg.set<std::string>("/capture/markup/text/boxBorderColor", hexStr);
                        if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                            m_state->markup.pushUndoSnapshot();
                            resetCoalescedUndo(*m_state);
                            m_state->activeElement->textBoxBorderColor = m_state->customColor;
                            if (m_state->activeElement->isCurvedText) m_state->activeElement->curvedTextShowPath = true;
                            else m_state->activeElement->textBoxBorder = true;
                            m_state->activeElement->textRenderSize = cv::Size(0, 0);
                            m_renderer->markMarkupDirty();
                        }
                    } else if (m_state->currentTextColorTarget == TextColorTarget::BoxFill) {
                        m_state->currentTextBoxFill = true;
                        m_state->currentTextBoxFillColor = m_state->customColor;
                        m_state->currentFillMode = false;
                        cfg.set<bool>("/capture/markup/text/boxFill", true);
                        cfg.set<std::string>("/capture/markup/text/boxFillColor", hexStr);
                        if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                            m_state->markup.pushUndoSnapshot();
                            resetCoalescedUndo(*m_state);
                            m_state->activeElement->textBoxFill = true;
                            m_state->activeElement->textBoxFillColor = m_state->customColor;
                            m_state->activeElement->fill = false;
                            m_state->activeElement->textRenderSize = cv::Size(0, 0);
                            m_renderer->markMarkupDirty();
                        }
                    }
                } else if (forShape) {
                    if (m_state->currentShapeColorChannel == 1) {
                        m_state->currentShapeFillColor = m_state->customColor;
                        m_state->currentFillMode = true;
                        if (m_state->activeElement &&
                            (m_state->activeElement->tool == MarkupTool::Rectangle ||
                             m_state->activeElement->tool == MarkupTool::Ellipse)) {
                            m_state->markup.pushUndoSnapshot();
                            resetCoalescedUndo(*m_state);
                            if (!m_state->activeElement->fill) {
                                m_state->activeElement->textOutlineColor = m_state->activeElement->color;
                                m_state->activeElement->outlineThickness = m_state->currentShapeBorderEnabled
                                    ? m_state->activeElement->thickness
                                    : 0.0f;
                                m_state->activeElement->hasCustomOutline = true;
                                m_state->activeElement->fill = true;
                            }
                            m_state->activeElement->color = m_state->customColor;
                            m_renderer->markMarkupDirty();
                        }
                    } else {
                        m_state->currentColor = m_state->customColor;
                        m_state->currentShapeBorderEnabled = true;
                        m_state->saveCurrentToToolFamily(m_state->currentTool);
                        if (m_state->activeElement &&
                            (m_state->activeElement->tool == MarkupTool::Rectangle ||
                             m_state->activeElement->tool == MarkupTool::Ellipse)) {
                            m_state->markup.pushUndoSnapshot();
                            resetCoalescedUndo(*m_state);
                            if (m_state->activeElement->fill) {
                                m_state->activeElement->textOutlineColor = m_state->customColor;
                                m_state->activeElement->hasCustomOutline = true;
                                if (m_state->activeElement->outlineThickness <= 0.05f) {
                                    m_state->activeElement->outlineThickness = static_cast<float>(std::clamp(m_state->currentStrokeWidth, 1, 30));
                                }
                            } else {
                                m_state->activeElement->color = m_state->customColor;
                            }
                            m_renderer->markMarkupDirty();
                        }
                    }
                } else if (editBorder) {
                    const bool isArrow = (button.tool == MarkupTool::Arrow || m_state->currentTool == MarkupTool::Arrow ||
                                          (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Arrow));
                    int activeW = m_state->currentOutlineWidth;
                    if (isArrow) {
                        m_state->currentArrowOutlineColor = m_state->customColor;
                        if (m_state->currentArrowOutlineWidth <= 0) m_state->currentArrowOutlineWidth = 2;
                        activeW = m_state->currentArrowOutlineWidth;
                    } else {
                        m_state->currentTextOutlineColor = m_state->customColor;
                        if (m_state->currentOutlineWidth <= 0) m_state->currentOutlineWidth = 2;
                        activeW = m_state->currentOutlineWidth;
                    }
                    if (m_state->activeElement) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->textOutlineColor = m_state->customColor;
                        m_state->activeElement->hasCustomOutline = true;
                        if (!isArrow) {
                            m_state->activeElement->textOutline = true;
                        }
                        if (m_state->activeElement->outlineThickness <= 0.05f) {
                            m_state->activeElement->outlineThickness = static_cast<float>(activeW);
                        }
                        m_renderer->markMarkupDirty();
                    }
                } else {
                    if (forMagnifier) {
                        m_state->currentMagnifierColor = m_state->customColor;
                    } else {
                        m_state->currentColor = m_state->customColor;
                    }
                    m_state->saveCurrentToToolFamily(m_state->currentTool);
                    if (m_state->activeElement && m_state->activeElement->color != m_state->customColor) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->color = m_state->customColor;
                        m_renderer->markMarkupDirty();
                    }
                }
                cfg.set<std::string>("/capture/customColor", hexStr);
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleFill:
            if (button.tool == MarkupTool::Magnifier || m_state->currentTool == MarkupTool::Magnifier) {
                m_state->magnifierShowBadge = !m_state->magnifierShowBadge;
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Magnifier) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->fill = m_state->magnifierShowBadge;
                    m_renderer->markMarkupDirty();
                }
            } else if (button.tool == MarkupTool::Spotlight || m_state->currentTool == MarkupTool::Spotlight) {
                m_state->currentSpotlightBorder = !m_state->currentSpotlightBorder;
                tools3000::core::ConfigManager::instance().set<bool>(
                    "/capture/markup/spotlightBorder", m_state->currentSpotlightBorder);
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Spotlight) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->spotlightShowBorder = m_state->currentSpotlightBorder;
                    m_renderer->markMarkupDirty();
                }
            } else {
                m_state->currentFillMode = !m_state->currentFillMode;
                if (!m_state->currentFillMode) {
                    m_state->isEditingOutlineColor = false;
                    if (m_state->sliderPopup.type == SliderPopupType::OutlineWidth) {
                        m_state->sliderPopup.type = SliderPopupType::None;
                    }
                }
                if (m_state->activeElement) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->fill = m_state->currentFillMode;
                    if (m_state->currentFillMode &&
                        (m_state->activeElement->tool == MarkupTool::Rectangle ||
                         m_state->activeElement->tool == MarkupTool::Ellipse)) {
                        m_state->activeElement->outlineThickness = static_cast<float>(m_state->currentShapeBorderWidth);
                        m_state->activeElement->textOutlineColor = m_state->currentShapeBorderColor;
                        m_state->activeElement->hasCustomOutline =
                            (m_state->currentShapeBorderWidth != 2 || !m_state->currentShapeBorderColor.isAuto());
                    }
                    m_renderer->markMarkupDirty();
                }
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;

        case ToolbarCommand::ToggleTextOutline: {
            const bool isShapeOrArrowBorder = (button.tool == MarkupTool::Arrow) ||
                ((button.tool == MarkupTool::Rectangle || button.tool == MarkupTool::Ellipse) && m_state->currentFillMode);
            const bool isTextTool = !isShapeOrArrowBorder;
            const bool shiftHeld = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
            const bool zh = tools3000::core::isUiLanguageChinese();
            if (isTextTool && !shiftHeld) {
                m_state->currentTextOutline = !m_state->currentTextOutline;
                if (!m_state->currentTextOutline) {
                    m_state->isEditingOutlineColor = false;
                } else {
                    m_state->currentTextOutlineColor = MarkupColor::Auto();
                }
                tools3000::core::ConfigManager::instance().set<bool>(
                    "/capture/markup/text/outline", m_state->currentTextOutline);
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->textOutline = m_state->currentTextOutline;
                    if (m_state->currentTextOutline) {
                        m_state->activeElement->textOutlineColor = MarkupColor::Auto();
                    }
                    m_renderer->markMarkupDirty();
                }
                m_state->loupeToastUntil = GetTickCount() + 1500;
                m_state->loupeToastMessage = m_state->currentTextOutline
                    ? (tools3000::core::trWCstrFor(zh, L"文字描边: 已开启", L"Text Outline: ON"))
                    : (tools3000::core::trWCstrFor(zh, L"文字描边: 已关闭", L"Text Outline: OFF"));
            } else {
                m_state->isEditingOutlineColor = !m_state->isEditingOutlineColor;
                if (m_state->isEditingOutlineColor) {
                    if (isTextTool) {
                        m_state->currentTextOutline = true;
                        if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text &&
                            !m_state->activeElement->textOutline) {
                            m_state->markup.pushUndoSnapshot();
                            resetCoalescedUndo(*m_state);
                            m_state->activeElement->textOutline = true;
                            m_renderer->markMarkupDirty();
                        }
                    }
                    closeAllCapturePopups(*m_state, false);
                    m_state->sliderPopup.type = SliderPopupType::OutlineWidth;
                } else if (m_state->sliderPopup.type == SliderPopupType::OutlineWidth) {
                    m_state->sliderPopup.type = SliderPopupType::None;
                }
                m_state->loupeToastUntil = GetTickCount() + 1800;
                m_state->loupeToastMessage = m_state->isEditingOutlineColor
                    ? (tools3000::core::trWCstrFor(zh, L"边框模式已开启：右侧色块改边框色，拖动滑块或滚轮调边框粗细", L"Border Mode ON: Pick border color on right, scroll/drag for border width"))
                    : (tools3000::core::trWCstrFor(zh, L"已切回主填充色模式", L"Switched back to Fill Color mode"));
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::SelectTextOutlineColor: {
            m_state->currentTextOutline = true;
            m_state->currentTextOutlineColor = button.color;
            auto& cfg = tools3000::core::ConfigManager::instance();
            cfg.set<bool>("/capture/markup/text/outline", true);
            if (button.color.isAuto()) {
                cfg.set<std::string>("/capture/markup/text/outlineColor", "auto");
            } else if (button.color == MarkupColor::Black()) {
                cfg.set<std::string>("/capture/markup/text/outlineColor", "black");
            } else if (button.color == MarkupColor::White()) {
                cfg.set<std::string>("/capture/markup/text/outlineColor", "white");
            } else {
                cfg.set<std::string>("/capture/markup/text/outlineColor", formatHexColor(button.color));
            }
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->textOutline = true;
                m_state->activeElement->textOutlineColor = button.color;
                m_state->activeElement->textRenderSize = cv::Size(0, 0);
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleCurvedTextMode: {
            const bool zh = tools3000::core::isUiLanguageChinese();
            const bool nextCurved = (button.intParam == 1);
            m_state->currentCurvedTextMode = nextCurved;
            if (nextCurved && m_state->currentTextColorTarget == TextColorTarget::BoxFill) {
                m_state->currentTextColorTarget = TextColorTarget::Text;
            }
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text &&
                m_state->activeElement->isCurvedText != nextCurved) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                auto& el = *m_state->activeElement;
                el.isCurvedText = nextCurved;
                el.rotationDeg = 0.0f;
                if (nextCurved) {
                    const cv::Rect oldBox = el.getBoundingBox();
                    const float p0x = static_cast<float>(oldBox.x);
                    const float p3x = static_cast<float>(oldBox.x + (std::max)(220, oldBox.width));
                    const float py = static_cast<float>(oldBox.y + oldBox.height / 2 + 16);
                    const auto cp = curved_text::buildDefaultCurvedTextPoints({p0x, py}, {p3x, py}, 260.0f);
                    el.penPoints.resize(4);
                    for (size_t i = 0; i < 4; ++i) {
                        el.penPoints[i] = cv::Point(static_cast<int>(std::lround(cp[i].x)),
                                                    static_cast<int>(std::lround(cp[i].y)));
                    }
                    el.startPt = el.penPoints[0];
                    el.endPt = el.penPoints[3];
                    el.textAlign = TextAlign::Center;
                    el.curvedTextShowPath = m_state->currentCurvedTextShowPath;
                    el.curvedTextShowEndDots = m_state->currentCurvedTextShowEndDots;
                    el.curvedTextPathStyle = m_state->currentCurvedTextPathStyle;
                } else {
                    el.penPoints.clear();
                    el.textRenderSize = cv::Size(0, 0);
                }
                m_renderer->markMarkupDirty();
            }
            m_state->loupeToastUntil = GetTickCount() + 1600;
            m_state->loupeToastMessage = nextCurved
                ? tools3000::core::trWCstrFor(zh, L"曲线文字模式：在画布拖绘弧线或轻点放置，拖动绿柄调节弯曲", L"Curved Text: Drag arc or click to place, drag green handles to bend")
                : tools3000::core::trWCstrFor(zh, L"普通文字模式", L"Regular Text Mode");
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleTextFontDropdown: {
            openDropdownMenu(DropdownType::TextFontFamily, button.rect);
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleTextStyleDropdown: {
            openDropdownMenu(DropdownType::TextStylePanel, button.rect);
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::SelectTextColorTarget: {
            const auto target = static_cast<TextColorTarget>(std::clamp(button.intParam, 0, 3));
            // 方案二：带物理按钮矩形的交互直接展开/收起专属属性微面板（开关 + 10色块 + 专属精调就地完成）
            if (button.rect.right > button.rect.left) {
                const auto spType = resolveStylePopoverForButton(button, *m_state);
                if (m_state->stylePopover.type == spType) {
                    const DWORD elapsed = GetTickCount() - m_state->stylePopover.openedTick;
                    if (m_state->stylePopover.openedByHover && elapsed <= HoverMenuTiming::kClickGuardMs) {
                        // 悬停刚弹出时的顺手点击：确认保持打开，绝不反手误关
                        m_state->stylePopover.openedByHover = false;
                        m_state->hoverMenu.openedByHover = false;
                    } else {
                        closeStylePopover(*m_state);
                    }
                } else {
                    openStylePopover(*m_state, spType, button.rect, false);
                }
                m_renderer->invalidate();
                break;
            }

            // 无物理矩形调用（键盘/无障碍/自动化兼容）：保留直接切换通道与开关逻辑
            const bool zh = tools3000::core::isUiLanguageChinese();
            const bool alreadySelected = (m_state->currentTextColorTarget == target);
            auto& cfg = tools3000::core::ConfigManager::instance();
            const bool isCurved = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text)
                ? m_state->activeElement->isCurvedText
                : m_state->currentCurvedTextMode;

            m_state->currentTextColorTarget = target;
            m_state->isEditingOutlineColor = (target == TextColorTarget::Outline);

            if (target == TextColorTarget::Outline) {
                const bool nextOn = alreadySelected ? !m_state->currentTextOutline : true;
                m_state->currentTextOutline = nextOn;
                cfg.set<bool>("/capture/markup/text/outline", nextOn);
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->textOutline = nextOn;
                    m_state->activeElement->textOutlineColor = m_state->currentTextOutlineColor;
                    m_state->activeElement->textRenderSize = cv::Size(0, 0);
                    m_renderer->markMarkupDirty();
                }
                m_state->loupeToastUntil = GetTickCount() + 1400;
                m_state->loupeToastMessage = nextOn
                    ? tools3000::core::trWCstrFor(zh, L"描边已开启：右侧选色或切回 Auto 自适应", L"Outline ON: Pick color or Auto on right")
                    : tools3000::core::trWCstrFor(zh, L"文字描边已关闭", L"Text Outline OFF");
            } else if (target == TextColorTarget::BoxBorder) {
                if (isCurved) {
                    const bool nextOn = alreadySelected ? !m_state->currentCurvedTextShowPath : true;
                    m_state->currentCurvedTextShowPath = nextOn;
                    cfg.set<bool>("/capture/markup/text/curvedShowPath", nextOn);
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->curvedTextShowPath = nextOn;
                        m_state->activeElement->textBoxBorderColor = m_state->currentTextBoxBorderColor;
                        m_renderer->markMarkupDirty();
                    }
                    m_state->loupeToastUntil = GetTickCount() + 1400;
                    m_state->loupeToastMessage = nextOn
                        ? tools3000::core::trWCstrFor(zh, L"曲线底线已显示：右侧可改底线颜色", L"Curve Line Shown: Pick line color on right")
                        : tools3000::core::trWCstrFor(zh, L"曲线底线已隐藏 (拱形艺术字)", L"Curve Line Hidden (Arched Art)");
                } else {
                    const bool nextOn = alreadySelected ? !m_state->currentTextBoxBorder : true;
                    m_state->currentTextBoxBorder = nextOn;
                    cfg.set<bool>("/capture/markup/text/boxBorder", nextOn);
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->textBoxBorder = nextOn;
                        m_state->activeElement->textBoxBorderColor = m_state->currentTextBoxBorderColor;
                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                        m_renderer->markMarkupDirty();
                    }
                    m_state->loupeToastUntil = GetTickCount() + 1400;
                    m_state->loupeToastMessage = nextOn
                        ? tools3000::core::trWCstrFor(zh, L"文字外框已开启：右侧选择外框颜色", L"Text Border ON: Pick border color on right")
                        : tools3000::core::trWCstrFor(zh, L"文字外框已关闭", L"Text Border OFF");
                }
            } else if (target == TextColorTarget::BoxFill) {
                const bool nextOn = alreadySelected ? !m_state->currentTextBoxFill : true;
                m_state->currentTextBoxFill = nextOn;
                if (nextOn) m_state->currentFillMode = false;
                cfg.set<bool>("/capture/markup/text/boxFill", nextOn);
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->textBoxFill = nextOn;
                    m_state->activeElement->textBoxFillColor = m_state->currentTextBoxFillColor;
                    if (nextOn) m_state->activeElement->fill = false;
                    m_state->activeElement->textRenderSize = cv::Size(0, 0);
                    m_renderer->markMarkupDirty();
                }
                m_state->loupeToastUntil = GetTickCount() + 1400;
                m_state->loupeToastMessage = nextOn
                    ? tools3000::core::trWCstrFor(zh, L"文字背景填充已开启：右侧选择填充色", L"Text Fill ON: Pick fill color on right")
                    : tools3000::core::trWCstrFor(zh, L"文字背景填充已关闭", L"Text Fill OFF");
            } else {
                m_state->loupeToastUntil = GetTickCount() + 1200;
                m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"当前编辑: 文字主色", L"Editing: Text Color");
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::SelectColorChannel: {
            const bool zh = tools3000::core::isUiLanguageChinese();
            const bool isArrow = (button.tool == MarkupTool::Arrow || m_state->currentTool == MarkupTool::Arrow);
            if (!isArrow && button.rect.right > button.rect.left) {
                // 方案二：矩形/椭圆边框与填充色卡点击展开/收起专属属性微面板
                const auto spType = resolveStylePopoverForButton(button, *m_state);
                if (m_state->stylePopover.type == spType) {
                    const DWORD elapsed = GetTickCount() - m_state->stylePopover.openedTick;
                    if (m_state->stylePopover.openedByHover && elapsed <= HoverMenuTiming::kClickGuardMs) {
                        m_state->stylePopover.openedByHover = false;
                        m_state->hoverMenu.openedByHover = false;
                    } else {
                        closeStylePopover(*m_state);
                    }
                } else {
                    openStylePopover(*m_state, spType, button.rect, false);
                }
                m_renderer->invalidate();
                break;
            }
            if (!isArrow) {
                // 矩形/椭圆平等双通道：0=边框色，1=填充色（高亮态再点可快捷开关，且始终支持右侧 ∅ 无色一键关闭 + 自动防双关隐形）
                const int targetCh = (button.intParam == 1) ? 1 : 0;
                const bool alreadyHere = (m_state->currentShapeColorChannel == targetCh);
                auto syncActiveShape = [&]() {
                    if (!m_state->activeElement ||
                        (m_state->activeElement->tool != MarkupTool::Rectangle &&
                         m_state->activeElement->tool != MarkupTool::Ellipse)) {
                        return;
                    }
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    auto& el = *m_state->activeElement;
                    const bool fillOn = m_state->currentFillMode;
                    const bool borderOn = m_state->currentShapeBorderEnabled || !fillOn;
                    el.fill = fillOn;
                    if (fillOn) {
                        el.color = m_state->currentShapeFillColor;
                        el.textOutlineColor = m_state->currentColor;
                        el.hasCustomOutline = true;
                        el.outlineThickness = borderOn ? static_cast<float>(std::clamp(m_state->currentStrokeWidth, 1, 30)) : 0.0f;
                    } else {
                        el.color = m_state->currentColor;
                        el.hasCustomOutline = false;
                        el.textOutlineColor = MarkupColor::Auto();
                        el.thickness = static_cast<float>(std::clamp(m_state->currentStrokeWidth, 1, 30));
                    }
                    m_renderer->markMarkupDirty();
                };

                if (targetCh == 1) {
                    if (alreadyHere && m_state->currentFillMode) {
                        // 关闭填充 -> 自动保底开启边框并回到边框通道
                        m_state->currentFillMode = false;
                        m_state->currentShapeBorderEnabled = true;
                        m_state->currentShapeColorChannel = 0;
                        syncActiveShape();
                        m_state->loupeToastUntil = GetTickCount() + 1400;
                        m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已关闭填充 (空心边框)", L"Fill OFF (Outline Only)");
                    } else {
                        m_state->currentShapeColorChannel = 1;
                        m_state->currentFillMode = true;
                        syncActiveShape();
                        m_state->loupeToastUntil = GetTickCount() + 1400;
                        m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"填充已开启 · 右侧选色或点无色关闭", L"Fill ON · Pick color or None to turn off");
                    }
                } else {
                    if (alreadyHere && m_state->currentShapeBorderEnabled) {
                        // 关闭边框 -> 自动保底开启填充，杜绝隐形幽灵图形
                        m_state->currentShapeBorderEnabled = false;
                        if (!m_state->currentFillMode) {
                            m_state->currentFillMode = true;
                        }
                        m_state->currentShapeColorChannel = 1;
                        syncActiveShape();
                        m_state->loupeToastUntil = GetTickCount() + 1400;
                        m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已关闭边框 (纯色填充)", L"Border OFF (Solid Fill)");
                    } else {
                        m_state->currentShapeColorChannel = 0;
                        m_state->currentShapeBorderEnabled = true;
                        syncActiveShape();
                        m_state->loupeToastUntil = GetTickCount() + 1400;
                        m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"当前编辑: 图形边框色 · 右侧选色或点无色关闭", L"Editing: Shape Border Color · Pick color or None");
                    }
                }
                m_state->toolbarLayoutValid = false;
                m_renderer->invalidate();
                break;
            }

            const bool wantBorder = (button.intParam == 1);
            const bool alreadyBorder = m_state->isEditingOutlineColor;
            if (!wantBorder) {
                m_state->isEditingOutlineColor = false;
                if (m_state->sliderPopup.type == SliderPopupType::OutlineWidth) {
                    m_state->sliderPopup.type = SliderPopupType::None;
                }
                m_state->loupeToastUntil = GetTickCount() + 1300;
                m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"当前编辑: 箭身主色", L"Editing: Arrow Main Color");
            } else if (alreadyBorder && m_state->currentArrowOutlineWidth > 0) {
                m_state->currentArrowOutlineWidth = 0;
                m_state->isEditingOutlineColor = false;
                if (m_state->sliderPopup.type == SliderPopupType::OutlineWidth) {
                    m_state->sliderPopup.type = SliderPopupType::None;
                }
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Arrow) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->outlineThickness = 0.0f;
                    m_state->activeElement->hasCustomOutline = false;
                    m_renderer->markMarkupDirty();
                }
                m_state->loupeToastUntil = GetTickCount() + 1400;
                m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"箭头描边已关闭", L"Arrow Outline OFF");
            } else {
                m_state->isEditingOutlineColor = true;
                if (m_state->currentArrowOutlineWidth <= 0) {
                    m_state->currentArrowOutlineWidth = 2;
                }
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Arrow) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->hasCustomOutline = true;
                    m_state->activeElement->outlineThickness = static_cast<float>(m_state->currentArrowOutlineWidth);
                    m_state->activeElement->textOutlineColor = m_state->currentArrowOutlineColor;
                    m_renderer->markMarkupDirty();
                }
                m_state->loupeToastUntil = GetTickCount() + 1500;
                m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"箭头描边已开启：右侧选描边色，滚轮调粗细", L"Arrow Outline ON: Pick color on right, scroll width");
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ClearColorChannel: {
            const bool zh = tools3000::core::isUiLanguageChinese();
            const MarkupTool t = (button.tool != MarkupTool::Rectangle || m_state->currentTool == MarkupTool::Rectangle)
                ? m_state->currentTool
                : button.tool;
            if (t == MarkupTool::Rectangle || t == MarkupTool::Ellipse) {
                auto syncActiveShape = [&]() {
                    if (!m_state->activeElement ||
                        (m_state->activeElement->tool != MarkupTool::Rectangle &&
                         m_state->activeElement->tool != MarkupTool::Ellipse)) {
                        return;
                    }
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    auto& el = *m_state->activeElement;
                    const bool fillOn = m_state->currentFillMode;
                    const bool borderOn = m_state->currentShapeBorderEnabled || !fillOn;
                    el.fill = fillOn;
                    if (fillOn) {
                        el.color = m_state->currentShapeFillColor;
                        el.textOutlineColor = m_state->currentColor;
                        el.hasCustomOutline = true;
                        el.outlineThickness = borderOn ? static_cast<float>(std::clamp(m_state->currentStrokeWidth, 1, 30)) : 0.0f;
                    } else {
                        el.color = m_state->currentColor;
                        el.hasCustomOutline = false;
                        el.textOutlineColor = MarkupColor::Auto();
                        el.thickness = static_cast<float>(std::clamp(m_state->currentStrokeWidth, 1, 30));
                    }
                    m_renderer->markMarkupDirty();
                };
                if (m_state->currentShapeColorChannel == 1) {
                    m_state->currentFillMode = false;
                    m_state->currentShapeBorderEnabled = true;
                    syncActiveShape();
                    m_state->loupeToastUntil = GetTickCount() + 1400;
                    m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已关闭填充 (空心边框)", L"Fill OFF (Outline Only)");
                } else {
                    m_state->currentShapeBorderEnabled = false;
                    if (!m_state->currentFillMode) {
                        m_state->currentFillMode = true;
                    }
                    m_state->currentShapeColorChannel = 1;
                    syncActiveShape();
                    m_state->loupeToastUntil = GetTickCount() + 1400;
                    m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已关闭边框 (纯色填充)", L"Border OFF (Solid Fill)");
                }
            } else if (t == MarkupTool::Text) {
                auto& cfg = tools3000::core::ConfigManager::instance();
                if (m_state->currentTextColorTarget == TextColorTarget::Outline) {
                    m_state->currentTextOutline = false;
                    cfg.set<bool>("/capture/markup/text/outline", false);
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->textOutline = false;
                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                        m_renderer->markMarkupDirty();
                    }
                    m_state->loupeToastUntil = GetTickCount() + 1400;
                    m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"文字描边已关闭", L"Text Outline OFF");
                } else if (m_state->currentTextColorTarget == TextColorTarget::BoxBorder) {
                    const bool isCurved = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text)
                        ? m_state->activeElement->isCurvedText
                        : m_state->currentCurvedTextMode;
                    if (isCurved) {
                        m_state->currentCurvedTextShowPath = false;
                        cfg.set<bool>("/capture/markup/text/curvedShowPath", false);
                    } else {
                        m_state->currentTextBoxBorder = false;
                        cfg.set<bool>("/capture/markup/text/boxBorder", false);
                    }
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        if (m_state->activeElement->isCurvedText) m_state->activeElement->curvedTextShowPath = false;
                        else m_state->activeElement->textBoxBorder = false;
                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                        m_renderer->markMarkupDirty();
                    }
                    m_state->loupeToastUntil = GetTickCount() + 1400;
                    m_state->loupeToastMessage = isCurved
                        ? tools3000::core::trWCstrFor(zh, L"曲线底线已隐藏 (拱形艺术字)", L"Curve Line Hidden (Arched Art)")
                        : tools3000::core::trWCstrFor(zh, L"文字外框已关闭", L"Text Border OFF");
                } else if (m_state->currentTextColorTarget == TextColorTarget::BoxFill) {
                    m_state->currentTextBoxFill = false;
                    m_state->currentFillMode = false;
                    cfg.set<bool>("/capture/markup/text/boxFill", false);
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        m_state->markup.pushUndoSnapshot();
                        resetCoalescedUndo(*m_state);
                        m_state->activeElement->textBoxFill = false;
                        m_state->activeElement->fill = false;
                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                        m_renderer->markMarkupDirty();
                    }
                    m_state->loupeToastUntil = GetTickCount() + 1400;
                    m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"文字背景填充已关闭", L"Text Fill OFF");
                }
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleArrowAppearanceDropdown: {
            openDropdownMenu(DropdownType::ArrowAppearancePanel, button.rect);
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleArrowShadow: {
            const bool zh = tools3000::core::isUiLanguageChinese();
            const bool curShadow = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Arrow)
                ? m_state->activeElement->textShadow
                : m_state->currentArrowShadow;
            const bool nextShadow = !curShadow;
            m_state->currentArrowShadow = nextShadow;
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Arrow) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->textShadow = nextShadow;
                m_renderer->markMarkupDirty();
            }
            m_state->loupeToastUntil = GetTickCount() + 1400;
            m_state->loupeToastMessage = nextShadow
                ? tools3000::core::trWCstrFor(zh, L"箭头柔和投影: 已开启", L"Arrow Drop Shadow: ON")
                : tools3000::core::trWCstrFor(zh, L"箭头柔和投影: 已关闭", L"Arrow Drop Shadow: OFF");
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::CycleStrokeWidth: {
            const auto spType = resolveStylePopoverForButton(button, *m_state);
            if (spType != StylePopoverType::None) {
                if (m_state->stylePopover.type == spType) {
                    closeStylePopover(*m_state);
                    m_state->hoverMenu.active = false;
                    m_state->hoverMenu.openedByHover = false;
                } else {
                    triggerHoverExpandableButton(button, false);
                    return;
                }
                m_state->toolbarLayoutValid = false;
                m_renderer->invalidate();
                break;
            }
            if (m_state->sliderPopup.type == SliderPopupType::StrokeWidth ||
                m_state->sliderPopup.type == SliderPopupType::MosaicBlockSize ||
                m_state->sliderPopup.type == SliderPopupType::TextFontSize) {
                m_state->sliderPopup.type = SliderPopupType::None;
                m_state->hoverMenu.active = false;
                m_state->hoverMenu.openedByHover = false;
            } else {
                triggerHoverExpandableButton(button, false);
                return;
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleEffectBrushMode: {
            const bool wantFreehand = (button.intParam != 0);
            m_state->effectFreehandMode = wantFreehand;
            const bool zh = tools3000::core::isUiLanguageChinese();
            m_state->loupeToastUntil = GetTickCount() + 1300;
            m_state->loupeToastMessage = wantFreehand
                ? tools3000::core::trWCstrFor(zh, L"已切换为自由画笔涂抹", L"Switched to Freehand Brush")
                : tools3000::core::trWCstrFor(zh, L"已切换为矩形框选", L"Switched to Rectangle Box");
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::SideToggleCornerRadius: {
            if (m_state->sliderPopup.type == SliderPopupType::SelectionCornerRadius) {
                m_state->sliderPopup.type = SliderPopupType::None;
                m_state->hoverMenu.active = false;
                m_state->hoverMenu.openedByHover = false;
            } else {
                triggerHoverExpandableButton(button, false);
                return;
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::SideResetSelection: {
            m_state->cornerRadius = 0.0f;
            if (m_state->beautyShell.enabled) {
                m_state->beautyShell.cornerRadius = 0.0f;
            }
            m_state->aspectRatio = AspectRatioPreset::Free;
            if (m_state->isLongImageMode()) {
                m_state->dragStart = {0, 0};
                m_state->dragEnd = {m_state->longCanvas.docWidth, m_state->longCanvas.docHeight};
                const bool zh = tools3000::core::isUiLanguageChinese();
                m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已恢复完整长图与直角输出", L"Restored full long image");
                m_state->loupeToastUntil = GetTickCount() + 1400;
            }
            closeAllCapturePopups(*m_state, false);
            m_state->toolbarLayoutValid = false;
            prepareMarkupBase();
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::SideInvertSelection: {
            // 全屏/全幅长图扩展与原选区双向切换
            const int virX = GetSystemMetrics(SM_XVIRTUALSCREEN);
            const int virY = GetSystemMetrics(SM_YVIRTUALSCREEN);
            const int curLeft = std::min(m_state->dragStart.x, m_state->dragEnd.x);
            const int curTop = std::min(m_state->dragStart.y, m_state->dragEnd.y);
            const int curRight = std::max(m_state->dragStart.x, m_state->dragEnd.x);
            const int curBottom = std::max(m_state->dragStart.y, m_state->dragEnd.y);

            RECT fullLocal{0, 0,
                           m_state->frozenScreen.empty() ? GetSystemMetrics(SM_CXVIRTUALSCREEN) : m_state->frozenScreen.cols,
                           m_state->frozenScreen.empty() ? GetSystemMetrics(SM_CYVIRTUALSCREEN) : m_state->frozenScreen.rows};
            if (m_state->isLongImageMode()) {
                fullLocal = {0, 0, m_state->longCanvas.docWidth, m_state->longCanvas.docHeight};
            } else {
                POINT centerScreen{virX + (curLeft + curRight) / 2, virY + (curTop + curBottom) / 2};
                HMONITOR hMon = MonitorFromPoint(centerScreen, MONITOR_DEFAULTTONEAREST);
                MONITORINFO mi{};
                mi.cbSize = sizeof(mi);
                if (hMon && GetMonitorInfoW(hMon, &mi)) {
                    fullLocal.left = mi.rcMonitor.left - virX;
                    fullLocal.top = mi.rcMonitor.top - virY;
                    fullLocal.right = mi.rcMonitor.right - virX;
                    fullLocal.bottom = mi.rcMonitor.bottom - virY;
                }
            }

            const bool isAlreadyFullMonitor =
                std::abs(curLeft - fullLocal.left) <= 2 &&
                std::abs(curTop - fullLocal.top) <= 2 &&
                std::abs(curRight - fullLocal.right) <= 2 &&
                std::abs(curBottom - fullLocal.bottom) <= 2;

            const bool zh = tools3000::core::isUiLanguageChinese();
            if (isAlreadyFullMonitor && m_state->hasSavedSelectionBeforeInvert &&
                m_state->savedSelectionBeforeInvert.right > m_state->savedSelectionBeforeInvert.left &&
                m_state->savedSelectionBeforeInvert.bottom > m_state->savedSelectionBeforeInvert.top) {
                m_state->dragStart = {m_state->savedSelectionBeforeInvert.left, m_state->savedSelectionBeforeInvert.top};
                m_state->dragEnd = {m_state->savedSelectionBeforeInvert.right, m_state->savedSelectionBeforeInvert.bottom};
                m_state->hasSavedSelectionBeforeInvert = false;
                if (m_state->mode == OverlayMode::RecordRegion) {
                    m_state->recordSetup.scopeMode = m_state->recordSetup.lockTargetWindow
                        ? RecordScopeMode::Window
                        : RecordScopeMode::Region;
                }
                m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已还原上次选区", L"Restored previous selection");
            } else {
                m_state->savedSelectionBeforeInvert = {curLeft, curTop, curRight, curBottom};
                m_state->hasSavedSelectionBeforeInvert = true;
                m_state->dragStart = {fullLocal.left, fullLocal.top};
                m_state->dragEnd = {fullLocal.right, fullLocal.bottom};
                if (m_state->mode == OverlayMode::RecordRegion) {
                    m_state->recordSetup.scopeMode = RecordScopeMode::Fullscreen;
                    m_state->recordSetup.lockTargetWindow = false;
                    m_state->recordSetup.targetWindowHwnd = nullptr;
                    m_state->recordSetup.targetWindowTitle.clear();
                }
                m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已选中当前屏幕", L"Selected current screen");
            }
            m_state->loupeToastUntil = GetTickCount() + 1400;
            m_state->toolbarLayoutValid = false;
            prepareMarkupBase();
            m_renderer->markMarkupDirty();
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::CycleElementCornerRadius: {
            if (m_state->sliderPopup.type == SliderPopupType::CornerRadius) {
                m_state->sliderPopup.type = SliderPopupType::None;
                m_state->hoverMenu.active = false;
                m_state->hoverMenu.openedByHover = false;
            } else {
                triggerHoverExpandableButton(button, false);
                return;
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleLineStyleDropdown: {
            const bool reopeningSame = (m_state->openSubmenu == SubmenuType::LineStyle);
            closeAllCapturePopups(*m_state, false);
            m_state->openSubmenu = reopeningSame ? SubmenuType::None : SubmenuType::LineStyle;
            break;
        }

        case ToolbarCommand::SelectLineStyle:
            m_state->currentLineStyle = button.lineStyleParam;
            m_state->openSubmenu = SubmenuType::None;
            if (m_state->activeElement && m_state->activeElement->lineStyle != m_state->currentLineStyle) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->lineStyle = m_state->currentLineStyle;
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            break;

        case ToolbarCommand::ToggleArrowStyleDropdown: {
            const bool reopeningSame = (m_state->openSubmenu == SubmenuType::ArrowStyle);
            closeAllCapturePopups(*m_state, false);
            m_state->openSubmenu = reopeningSame ? SubmenuType::None : SubmenuType::ArrowStyle;
            break;
        }

        case ToolbarCommand::SelectArrowStyle:
            m_state->currentArrowStyle = button.arrowStyleParam;
            switch (m_state->currentArrowStyle) {
                case ArrowStyle::Thin:
                    m_state->currentStartCap = LineCapStyle::None;
                    m_state->currentEndCap = LineCapStyle::OpenArrow;
                    break;
                case ArrowStyle::Tech:
                case ArrowStyle::SweepFade:
                case ArrowStyle::CubicRibbon:
                case ArrowStyle::HollowTapered:
                    m_state->currentStartCap = LineCapStyle::None;
                    m_state->currentEndCap = LineCapStyle::StealthArrow;
                    break;
                case ArrowStyle::DoubleEnded:
                    m_state->currentStartCap = LineCapStyle::SolidTriangle;
                    m_state->currentEndCap = LineCapStyle::SolidTriangle;
                    break;
                case ArrowStyle::Standard:
                default:
                    m_state->currentStartCap = LineCapStyle::None;
                    m_state->currentEndCap = LineCapStyle::SolidTriangle;
                    break;
            }
            m_state->openSubmenu = SubmenuType::None;
            if (m_state->activeElement) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->arrowStyle = m_state->currentArrowStyle;
                if (m_state->currentArrowStyle == ArrowStyle::SweepFade) {
                    m_state->activeElement->smoothCurve = true;
                    if (m_state->activeElement->penPoints.size() != 3) {
                        const auto cpts = arrow_geom::buildDefaultSweepFadeControlPoints(
                            {static_cast<float>(m_state->activeElement->startPt.x), static_cast<float>(m_state->activeElement->startPt.y)},
                            {static_cast<float>(m_state->activeElement->endPt.x), static_cast<float>(m_state->activeElement->endPt.y)});
                        m_state->activeElement->penPoints = {
                            m_state->activeElement->startPt,
                            cv::Point(static_cast<int>(std::lround(cpts[1].x)), static_cast<int>(std::lround(cpts[1].y))),
                            m_state->activeElement->endPt
                        };
                    }
                } else if (m_state->currentArrowStyle == ArrowStyle::CubicRibbon) {
                    m_state->activeElement->smoothCurve = true;
                    if (m_state->activeElement->penPoints.size() != 4) {
                        const auto cpts = arrow_geom::buildDefaultCubicRibbonControlPoints(
                            {static_cast<float>(m_state->activeElement->startPt.x), static_cast<float>(m_state->activeElement->startPt.y)},
                            {static_cast<float>(m_state->activeElement->endPt.x), static_cast<float>(m_state->activeElement->endPt.y)});
                        m_state->activeElement->penPoints = {
                            m_state->activeElement->startPt,
                            cv::Point(static_cast<int>(std::lround(cpts[1].x)), static_cast<int>(std::lround(cpts[1].y))),
                            cv::Point(static_cast<int>(std::lround(cpts[2].x)), static_cast<int>(std::lround(cpts[2].y))),
                            m_state->activeElement->endPt
                        };
                    }
                } else if (m_state->currentArrowStyle == ArrowStyle::HollowTapered) {
                    m_state->activeElement->smoothCurve = false;
                    m_state->activeElement->penPoints.clear();
                } else if (m_state->activeElement->penPoints.size() == 4) {
                    m_state->activeElement->penPoints.clear();
                }
                if (m_state->activeElement->hasCustomCaps) {
                    m_state->activeElement->startCap = m_state->currentStartCap;
                    m_state->activeElement->endCap = m_state->currentEndCap;
                }
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;

        case ToolbarCommand::ToggleCurveMode:
            MultiPointLinePolicy::applyCurveModeButton(*m_state, button.intParam);
            if (m_state->activeElement &&
                (m_state->activeElement->tool == MarkupTool::Line ||
                 m_state->activeElement->tool == MarkupTool::Arrow ||
                 m_state->activeElement->tool == MarkupTool::Pen)) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->smoothCurve = m_state->currentSmoothCurve;
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;

        case ToolbarCommand::ToggleLineArrow:
            m_state->currentLineArrowEnabled = !m_state->currentLineArrowEnabled;
            if (m_state->currentLineArrowEnabled &&
                m_state->currentStartCap == LineCapStyle::None &&
                m_state->currentEndCap == LineCapStyle::None) {
                m_state->currentEndCap = LineCapStyle::StealthArrow;
            }
            if (!m_state->currentLineArrowEnabled &&
                (m_state->openSubmenu == SubmenuType::StartCapStyle ||
                 m_state->openSubmenu == SubmenuType::EndCapStyle)) {
                m_state->openSubmenu = SubmenuType::None;
            }
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Line) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->hasCustomCaps = m_state->currentLineArrowEnabled;
                m_state->activeElement->startCap = m_state->currentStartCap;
                m_state->activeElement->endCap = m_state->currentEndCap;
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;

        case ToolbarCommand::ToggleStartCapDropdown: {
            const bool reopeningSame = (m_state->openSubmenu == SubmenuType::StartCapStyle);
            closeAllCapturePopups(*m_state, false);
            m_state->openSubmenu = reopeningSame ? SubmenuType::None : SubmenuType::StartCapStyle;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::SelectStartCap:
        case ToolbarCommand::SelectEndCap: {
            const LineCapStyle chosenCap = static_cast<LineCapStyle>(std::clamp(button.intParam, 0, 9));
            if (button.command == ToolbarCommand::SelectStartCap) {
                m_state->currentStartCap = chosenCap;
            } else {
                m_state->currentEndCap = chosenCap;
            }
            m_state->currentLineArrowEnabled = true;
            m_state->openSubmenu = SubmenuType::None;
            if (m_state->currentStartCap == LineCapStyle::None && m_state->currentEndCap == LineCapStyle::OpenArrow) {
                m_state->currentArrowStyle = ArrowStyle::Thin;
            } else if (m_state->currentStartCap == LineCapStyle::None && m_state->currentEndCap == LineCapStyle::StealthArrow) {
                m_state->currentArrowStyle = ArrowStyle::Tech;
            } else if (m_state->currentStartCap != LineCapStyle::None && m_state->currentEndCap != LineCapStyle::None) {
                m_state->currentArrowStyle = ArrowStyle::DoubleEnded;
            } else {
                m_state->currentArrowStyle = ArrowStyle::Standard;
            }
            if (m_state->activeElement &&
                (m_state->activeElement->tool == MarkupTool::Line ||
                 m_state->activeElement->tool == MarkupTool::Arrow)) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->hasCustomCaps = true;
                m_state->activeElement->startCap = m_state->currentStartCap;
                m_state->activeElement->endCap = m_state->currentEndCap;
                m_state->activeElement->arrowStyle = m_state->currentArrowStyle;
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleEndCapDropdown: {
            const bool reopeningSame = (m_state->openSubmenu == SubmenuType::EndCapStyle);
            closeAllCapturePopups(*m_state, false);
            m_state->openSubmenu = reopeningSame ? SubmenuType::None : SubmenuType::EndCapStyle;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::SelectMosaicType:
            m_state->currentMosaicType = button.intParam;
            m_state->openSubmenu = SubmenuType::None;
            if (m_state->currentTool == MarkupTool::Mosaic || m_state->currentTool == MarkupTool::Blur) {
                m_state->currentTool = (button.intParam == 1) ? MarkupTool::Blur : MarkupTool::Mosaic;
            }
            if (m_state->activeElement &&
                (m_state->activeElement->tool == MarkupTool::Mosaic || m_state->activeElement->tool == MarkupTool::Blur)) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->tool = (button.intParam == 1) ? MarkupTool::Blur : MarkupTool::Mosaic;
                m_state->activeElement->mosaicBlockSize = (button.intParam == 1)
                    ? (std::max)(5, m_state->currentStrokeWidth * 3)
                    : (std::max)(4, m_state->currentStrokeWidth * 2);
                m_state->currentTool = m_state->activeElement->tool;
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;

        case ToolbarCommand::SelectTextMarkupMode: {
            m_state->currentTextMarkupMode = static_cast<TextMarkupMode>(
                std::clamp(button.intParam, 0, static_cast<int>(TextMarkupMode::RectRegion)));
            m_state->openSubmenu = SubmenuType::None;
            if (m_state->currentTextMarkupMode != TextMarkupMode::RectRegion) {
                ensureSelectionOcrForTextMarkup();
            }
            if (m_state->activeElement && !m_state->activeElement->textSpans.empty() &&
                m_state->currentTextMarkupMode != TextMarkupMode::RectRegion) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                if (m_state->currentTextMarkupMode == TextMarkupMode::Highlight) {
                    m_state->activeElement->tool = MarkupTool::Highlight;
                    m_state->activeElement->color.a = 220;
                } else {
                    m_state->activeElement->tool = MarkupTool::Line;
                    m_state->activeElement->color.a = 255;
                    m_state->activeElement->lineStyle =
                        (m_state->currentTextMarkupMode == TextMarkupMode::WavyUnderline) ? LineStyle::Wavy : LineStyle::Solid;
                }
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            updateHoverCursor(m_state->currentCursor);
            break;
        }

        case ToolbarCommand::ToggleBeautyShell: {
            m_state->beautyShell.enabled = !m_state->beautyShell.enabled;
            if (m_state->beautyShell.enabled) m_state->isMarkupToolActive = false;
            tools3000::core::ConfigManager::instance().set<bool>(
                "/capture/beautyShellEnabled", m_state->beautyShell.enabled);
            if (!m_state->beautyShell.enabled &&
                (m_state->dropdownMenu.type == DropdownType::BeautyShellStyle ||
                 m_state->dropdownMenu.type == DropdownType::BeautyShellMacTheme ||
                 m_state->dropdownMenu.type == DropdownType::BeautyShellBg ||
                 m_state->dropdownMenu.type == DropdownType::BeautyShellPadding ||
                 m_state->dropdownMenu.type == DropdownType::BeautyShellRadius)) {
                closeDropdownMenu(*m_state, false);
            }
            const bool zh = tools3000::core::isUiLanguageChinese();
            m_state->loupeToastUntil = GetTickCount() + 1500;
            m_state->loupeToastMessage = m_state->beautyShell.enabled
                ? (tools3000::core::trWCstrFor(zh, L"已开启美化外壳", L"Beauty Shell enabled"))
                : (tools3000::core::trWCstrFor(zh, L"已关闭美化外壳", L"Beauty Shell disabled"));
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::CycleBeautyStyle: {
            openDropdownMenu(DropdownType::BeautyShellStyle, button.rect);
            break;
        }

        case ToolbarCommand::CycleBeautyMacTheme: {
            openDropdownMenu(DropdownType::BeautyShellMacTheme, button.rect);
            break;
        }

        case ToolbarCommand::CycleBeautyBg: {
            openDropdownMenu(DropdownType::BeautyShellBg, button.rect);
            break;
        }

        case ToolbarCommand::CycleBeautyPadding: {
            openDropdownMenu(DropdownType::BeautyShellPadding, button.rect);
            break;
        }

        case ToolbarCommand::CycleBeautyRadius: {
            openDropdownMenu(DropdownType::BeautyShellRadius, button.rect);
            break;
        }

        case ToolbarCommand::RecordToggleFormat: {
            openDropdownMenu(DropdownType::RecordFormat, button.rect);
            break;
        }

        case ToolbarCommand::RecordCycleFps: {
            openDropdownMenu(DropdownType::RecordFps, button.rect);
            break;
        }

        case ToolbarCommand::RecordCycleQuality: {
            openDropdownMenu(DropdownType::RecordQuality, button.rect);
            break;
        }

        case ToolbarCommand::RecordCycleClickEffect: {
            openDropdownMenu(DropdownType::RecordClickEffect, button.rect);
            break;
        }

        case ToolbarCommand::RecordToggleKeycast: {
            m_state->recordSetup.includeKeycast = !m_state->recordSetup.includeKeycast;
            tools3000::core::ConfigManager::instance().set<bool>(
                "/recording/includeKeycast", m_state->recordSetup.includeKeycast);
            const bool zh = tools3000::core::isUiLanguageChinese();
            m_state->loupeToastUntil = GetTickCount() + 1500;
            m_state->loupeToastMessage = m_state->recordSetup.includeKeycast
                ? (tools3000::core::trWCstrFor(zh, L"按键回显: 已开启", L"Keycast: ON"))
                : (tools3000::core::trWCstrFor(zh, L"按键回显: 已关闭", L"Keycast: OFF"));
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::RecordToggleWindowLock: {
            openDropdownMenu(DropdownType::RecordScopePicker, button.rect);
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::RecordToggleSystemAudio: {
            if (m_state->recordSetup.format != RecordFormat::GIF) {
                m_state->recordSetup.captureSystemAudio = !m_state->recordSetup.captureSystemAudio;
                tools3000::core::ConfigManager::instance().set<bool>(
                    "/recording/captureSystemAudio", m_state->recordSetup.captureSystemAudio);
                const bool zh = tools3000::core::isUiLanguageChinese();
                m_state->loupeToastUntil = GetTickCount() + 1500;
                m_state->loupeToastMessage = m_state->recordSetup.captureSystemAudio
                    ? (tools3000::core::trWCstrFor(zh, L"系统声音: 已开启", L"System Audio: ON"))
                    : (tools3000::core::trWCstrFor(zh, L"系统声音: 已关闭", L"System Audio: OFF"));
                m_state->toolbarLayoutValid = false;
                m_renderer->invalidate();
            }
            break;
        }

        case ToolbarCommand::RecordToggleMicrophone: {
            if (m_state->recordSetup.format != RecordFormat::GIF) {
                m_state->recordSetup.captureMicrophone = !m_state->recordSetup.captureMicrophone;
                tools3000::core::ConfigManager::instance().set<bool>(
                    "/recording/captureMicrophone", m_state->recordSetup.captureMicrophone);
                const bool zh = tools3000::core::isUiLanguageChinese();
                m_state->loupeToastUntil = GetTickCount() + 1500;
                m_state->loupeToastMessage = m_state->recordSetup.captureMicrophone
                    ? (tools3000::core::trWCstrFor(zh, L"麦克风: 已开启", L"Microphone: ON"))
                    : (tools3000::core::trWCstrFor(zh, L"麦克风: 已静音", L"Microphone: Muted"));
                m_state->toolbarLayoutValid = false;
                m_renderer->invalidate();
            }
            break;
        }

        case ToolbarCommand::RecordSelectMicSource: {
            if (m_state->recordSetup.format != RecordFormat::GIF) {
                D2D1_RECT_F splitAnchor = button.rect;
                for (const auto& tb : m_state->toolbarButtons) {
                    if (tb.command == ToolbarCommand::RecordToggleMicrophone) {
                        splitAnchor.left = (std::min)(splitAnchor.left, tb.rect.left);
                        splitAnchor.right = (std::max)(splitAnchor.right, tb.rect.right);
                        break;
                    }
                }
                openDropdownMenu(DropdownType::RecordMicSource, splitAnchor);
            }
            break;
        }

        case ToolbarCommand::RecordToggleSettingsMenu: {
            openDropdownMenu(DropdownType::RecordMoreSettings, button.rect);
            break;
        }

        case ToolbarCommand::RecordStartConfirm: {
            if (m_confirmCb) m_confirmCb({});
            break;
        }

        case ToolbarCommand::SideCycleAspectRatio: {
            int cur = static_cast<int>(m_state->aspectRatio);
            int next = (cur + 1) % static_cast<int>(AspectRatioPreset::COUNT);
            m_state->aspectRatio = static_cast<AspectRatioPreset>(next);
            enforceAspectRatioOnCurrentSelection();
            const bool zh = tools3000::core::isUiLanguageChinese();
            static const wchar_t* ratioNamesZh[] = { L"自由比例", L"16:9 宽屏", L"4:3 标清", L"1:1 正方形", L"黄金比例 (1.618:1)" };
            static const wchar_t* ratioNamesEn[] = { L"Free", L"16:9 Widescreen", L"4:3 Standard", L"1:1 Square", L"Golden Ratio (1.618:1)" };
            const wchar_t* rname = (next >= 0 && next < 5)
                ? tools3000::core::trWCstrFor(zh, ratioNamesZh[next], ratioNamesEn[next])
                : tools3000::core::trWCstrFor(zh, L"自由比例", L"Free");
            m_state->loupeToastUntil = GetTickCount() + 1500;
            m_state->loupeToastMessage = (tools3000::core::trWCstrFor(zh, L"选区比例: ", L"Aspect Ratio: ")) + std::wstring(rname);
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleNumberShape: {
            const NumberBadgeShape targetShape = (button.intParam == static_cast<int>(NumberBadgeShape::RoundedSquare))
                ? NumberBadgeShape::RoundedSquare
                : NumberBadgeShape::Circle;
            if (button.tool == MarkupTool::Magnifier || m_state->currentTool == MarkupTool::Magnifier) {
                m_state->currentMagnifierShape = targetShape;
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Magnifier &&
                    m_state->activeElement->numberShape != targetShape) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->numberShape = targetShape;
                    m_renderer->markMarkupDirty();
                }
            } else {
                m_state->currentNumberShape = targetShape;
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number &&
                    m_state->activeElement->numberShape != targetShape) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    m_state->activeElement->numberShape = targetShape;
                    m_renderer->markMarkupDirty();
                }
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleNumberFormatDropdown: {
            m_state->sliderPopup.type = SliderPopupType::None;
            openDropdownMenu(DropdownType::NumberFormat, button.rect);
            break;
        }

        case ToolbarCommand::ToggleMagnifierCalloutStyleDropdown: {
            m_state->sliderPopup.type = SliderPopupType::None;
            openDropdownMenu(DropdownType::MagnifierCalloutStyle, button.rect);
            break;
        }

        case ToolbarCommand::ToggleSpotlightShape: {
            const bool wantEllipse = (button.intParam == 1);
            m_state->currentSpotlightEllipse = wantEllipse;
            tools3000::core::ConfigManager::instance().set<bool>(
                "/capture/markup/spotlightEllipse", m_state->currentSpotlightEllipse);
            if (m_state->currentSpotlightEllipse && m_state->sliderPopup.type == SliderPopupType::CornerRadius) {
                m_state->sliderPopup.type = SliderPopupType::None;
            }
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Spotlight &&
                m_state->activeElement->fill != wantEllipse) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->fill = wantEllipse;
                m_state->activeElement->spotlightEllipse = wantEllipse;
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::CycleSpotlightDim: {
            if (m_state->sliderPopup.type == SliderPopupType::SpotlightDim) {
                m_state->sliderPopup.type = SliderPopupType::None;
                m_state->hoverMenu.active = false;
                m_state->hoverMenu.openedByHover = false;
            } else {
                triggerHoverExpandableButton(button, false);
                return;
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::CycleMagnifierScale: {
            const float curScale = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Magnifier)
                ? m_state->activeElement->magnifierScale
                : m_state->dynamicMagnifierScale;
            float nextScale = 2.0f;
            if (curScale < 1.75f) nextScale = 2.0f;
            else if (curScale < 2.5f) nextScale = 3.0f;
            else if (curScale < 3.5f) nextScale = 4.0f;
            else nextScale = 1.5f;

            m_state->dynamicMagnifierScale = nextScale;
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Magnifier) {
                m_state->markup.pushUndoSnapshot();
                resetCoalescedUndo(*m_state);
                m_state->activeElement->magnifierScale = nextScale;
                m_renderer->markMarkupDirty();
            }
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ToggleMagnifierCallout: {
            const float curDpi = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
            const bool zh = tools3000::core::isUiLanguageChinese();
            const bool wantCallout = (button.intParam == 1);
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Magnifier) {
                auto* elem = m_state->activeElement;
                const bool unsetEnd = !elem->hasLeaderArrow && elem->endPt.x == 0 && elem->endPt.y == 0 &&
                                      (elem->startPt.x != 0 || elem->startPt.y != 0);
                const cv::Point lc = unsetEnd ? elem->startPt : elem->endPt;
                const bool currentlyOffset = std::hypot(static_cast<double>(lc.x - elem->startPt.x),
                                                        static_cast<double>(lc.y - elem->startPt.y)) > 8.0;
                if (wantCallout != currentlyOffset) {
                    m_state->markup.pushUndoSnapshot();
                    resetCoalescedUndo(*m_state);
                    if (!wantCallout) {
                        elem->endPt = elem->startPt;
                        elem->hasLeaderArrow = false;
                    } else {
                        const auto sel = currentSelectionRect();
                        const int selW = std::max(1, static_cast<int>(std::round(sel.right - sel.left)));
                        const int selH = std::max(1, static_cast<int>(std::round(sel.bottom - sel.top)));
                        elem->endPt = computeSmartMagnifierCalloutCenter(
                            elem->startPt, elem->magnifierRadius, elem->magnifierScale, selW, selH, curDpi);
                        elem->hasLeaderArrow = std::hypot(static_cast<double>(elem->endPt.x - elem->startPt.x),
                                                          static_cast<double>(elem->endPt.y - elem->startPt.y)) > 8.0;
                    }
                    m_renderer->markMarkupDirty();
                }
            }
            m_state->magnifierCalloutMode = wantCallout;
            if (!wantCallout && m_state->dropdownMenu.type == DropdownType::MagnifierCalloutStyle) {
                closeDropdownMenu(*m_state, false);
            }
            tools3000::core::ConfigManager::instance().set<bool>(
                "/capture/markup/magnifier/calloutMode", m_state->magnifierCalloutMode);
            m_state->loupeToastUntil = GetTickCount() + 1500;
            m_state->loupeToastMessage = m_state->magnifierCalloutMode
                ? (tools3000::core::trWCstrFor(zh, L"已切换为引出放大镜", L"Callout magnifier"))
                : (tools3000::core::trWCstrFor(zh, L"已切换为原位放大镜", L"In-place magnifier"));
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ResetNumberCounter: {
            const NumberFormat targetFmt = (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number)
                ? m_state->activeElement->numberFormat
                : m_state->currentNumberFormat;
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Number) {
                m_state->activeElement->isActive = false;
                m_state->activeElement = nullptr;
                m_renderer->markMarkupDirty();
            }
            m_state->markup.resetNumber(1, targetFmt);
            const bool zh = tools3000::core::isUiLanguageChinese();
            const std::wstring firstLabel = formatNumberBadgeLabel(1, targetFmt);
            m_state->loupeToastUntil = GetTickCount() + 1400;
            m_state->loupeToastMessage = zh
                ? (L"当前序列起始已重置为 " + firstLabel)
                : (L"Sequence reset to " + firstLabel);
            m_state->toolbarLayoutValid = false;
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::Undo:
            m_state->activeElement = nullptr;
            m_state->isManipulating = false;
            m_state->hasManipulateSnapshot = false;
            m_state->hasManipulateStartElement = false;
            m_state->dragHandle = HitArea::None;
            resetCoalescedUndo(*m_state);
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
            break;

        case ToolbarCommand::Redo:
            m_state->activeElement = nullptr;
            m_state->isManipulating = false;
            m_state->hasManipulateSnapshot = false;
            m_state->hasManipulateStartElement = false;
            m_state->dragHandle = HitArea::None;
            resetCoalescedUndo(*m_state);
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
            break;

        case ToolbarCommand::Clear:
            m_state->activeElement = nullptr;
            m_state->isManipulating = false;
            m_state->hasManipulateSnapshot = false;
            m_state->hasManipulateStartElement = false;
            m_state->dragHandle = HitArea::None;
            resetCoalescedUndo(*m_state);
            m_state->markup.clearElementsUndoable();
            m_renderer->markMarkupDirty();
            m_state->toolbarLayoutValid = false;
            prepareMarkupBase();
            m_renderer->invalidate();
            break;

        case ToolbarCommand::ToggleCornerRadius: {
            if (m_state->beautyShell.enabled) {
                static const std::array<float, 7> radiuses = {0.0f, 8.0f, 10.0f, 12.0f, 16.0f, 24.0f, 32.0f};
                auto it = std::find_if(radiuses.begin(), radiuses.end(), [&](float r) {
                    return std::abs(r - m_state->beautyShell.cornerRadius) < 1.0f;
                });
                if (it == radiuses.end()) {
                    m_state->beautyShell.cornerRadius = 16.0f;
                } else {
                    size_t nextIdx = (std::distance(radiuses.begin(), it) + 1) % radiuses.size();
                    m_state->beautyShell.cornerRadius = radiuses[nextIdx];
                }
                tools3000::core::ConfigManager::instance().set<int>(
                    "/capture/beautyShellRadius", static_cast<int>(std::round(m_state->beautyShell.cornerRadius)));
            } else {
                float cfgMaxRadius = static_cast<float>(tools3000::core::ConfigManager::instance().get<double>("/screenshot/maxCornerRadius", 60.0));
                static const std::array<float, 6> radiuses = {0.0f, 8.0f, 14.0f, 24.0f, 40.0f, 60.0f};
                auto it = std::find_if(radiuses.begin(), radiuses.end(), [&](float r) {
                    return std::abs(r - m_state->cornerRadius) < 1.0f;
                });
                if (it == radiuses.end()) {
                    m_state->cornerRadius = 8.0f;
                } else {
                    size_t nextIdx = (std::distance(radiuses.begin(), it) + 1) % radiuses.size();
                    m_state->cornerRadius = std::min(radiuses[nextIdx], cfgMaxRadius);
                }
                tools3000::core::ConfigManager::instance().set<double>(
                    "/screenshot/cornerRadius", static_cast<double>(m_state->cornerRadius));
            }
            prepareMarkupBase();
            m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ExtractText:
            if (m_state->ocrCallback) {
                int x1 = std::min(m_state->dragStart.x, m_state->dragEnd.x);
                int y1 = std::min(m_state->dragStart.y, m_state->dragEnd.y);
                int w = std::abs(m_state->dragEnd.x - m_state->dragStart.x);
                int h = std::abs(m_state->dragEnd.y - m_state->dragStart.y);
                if (w <= 0 || h <= 0) break;
                prepareMarkupBase();

                cv::Mat cropped;
                if (m_state->markup.elementCount() > 0) cropped = m_state->markup.getCompositeImage();
                else { cropped = cropOffsetMarkupBase(m_state->activeBaseImage(), m_state->activeBaseOrigin(), cv::Rect(x1, y1, w, h)); capture_history_recall::resolveFullResIfUnedited(*m_state, cv::Rect(x1, y1, w, h), cropped); }

                int offsetX = GetSystemMetrics(SM_XVIRTUALSCREEN);
                int offsetY = GetSystemMetrics(SM_YVIRTUALSCREEN);
                RECT winRc{};
                if (m_hwnd && IsWindow(m_hwnd) && GetWindowRect(m_hwnd, &winRc)) {
                    offsetX = winRc.left;
                    offsetY = winRc.top;
                }
                CaptureRegion region{x1 + offsetX, y1 + offsetY, w, h};
                if (!m_state->isLongImageMode() && !m_state->historyMode && !CaptureOverlay::instance().isEditingPinned()) {
                    CaptureRegionHistory::instance().record(RECT{
                        region.x, region.y, region.x + region.width, region.y + region.height});
                }
                if (m_state->isLongImageMode()) {
                    const D2D1_RECT_F anchor = m_state->toolbarAnchorRect();
                    region = CaptureRegion{
                        offsetX + static_cast<int>(std::lround(anchor.left)),
                        offsetY + static_cast<int>(std::lround(anchor.top)),
                        std::max(120, static_cast<int>(std::lround(anchor.right - anchor.left))),
                        std::max(120, static_cast<int>(std::lround(anchor.bottom - anchor.top)))
                    };
                }
                auto ocrCb = m_state->ocrCallback;
                if(m_cancelCb) m_cancelCb(); 
                ocrCb(region, cropped);
            }
            break;

        case ToolbarCommand::Translate:
            if (m_state->translateCallback) {
                int x1 = std::min(m_state->dragStart.x, m_state->dragEnd.x);
                int y1 = std::min(m_state->dragStart.y, m_state->dragEnd.y);
                int w = std::abs(m_state->dragEnd.x - m_state->dragStart.x);
                int h = std::abs(m_state->dragEnd.y - m_state->dragStart.y);
                if (w <= 0 || h <= 0) break;
                prepareMarkupBase();

                cv::Mat cropped;
                if (m_state->markup.elementCount() > 0) cropped = m_state->markup.getCompositeImage();
                else { cropped = cropOffsetMarkupBase(m_state->activeBaseImage(), m_state->activeBaseOrigin(), cv::Rect(x1, y1, w, h)); capture_history_recall::resolveFullResIfUnedited(*m_state, cv::Rect(x1, y1, w, h), cropped); }

                int offsetX = GetSystemMetrics(SM_XVIRTUALSCREEN);
                int offsetY = GetSystemMetrics(SM_YVIRTUALSCREEN);
                RECT winRc{};
                if (m_hwnd && IsWindow(m_hwnd) && GetWindowRect(m_hwnd, &winRc)) {
                    offsetX = winRc.left;
                    offsetY = winRc.top;
                }
                CaptureRegion region{x1 + offsetX, y1 + offsetY, w, h};
                if (!m_state->isLongImageMode() && !m_state->historyMode && !CaptureOverlay::instance().isEditingPinned()) {
                    CaptureRegionHistory::instance().record(RECT{
                        region.x, region.y, region.x + region.width, region.y + region.height});
                }
                if (m_state->isLongImageMode()) {
                    const D2D1_RECT_F anchor = m_state->toolbarAnchorRect();
                    region = CaptureRegion{
                        offsetX + static_cast<int>(std::lround(anchor.left)),
                        offsetY + static_cast<int>(std::lround(anchor.top)),
                        std::max(120, static_cast<int>(std::lround(anchor.right - anchor.left))),
                        std::max(120, static_cast<int>(std::lround(anchor.bottom - anchor.top)))
                    };
                }
                auto trCb = m_state->translateCallback;
                if (m_cancelCb) m_cancelCb();
                trCb(region, cropped);
            }
            break;

        case ToolbarCommand::ScanQrCode:
            triggerExplicitQrScan();
            break;

        case ToolbarCommand::PinWindow: {
            if (m_state->isMarking) {
                finishMarkup(m_state->currentCursor);
            }
            if (m_state->isLongImageMode() || CaptureOverlay::instance().isEditingPinned()) {
                if (m_confirmCb) {
                    m_confirmCb({CaptureCompletionAction::Pin});
                }
                break;
            }
            int x1 = std::min(m_state->dragStart.x, m_state->dragEnd.x);
            int y1 = std::min(m_state->dragStart.y, m_state->dragEnd.y);
            int x2 = std::max(m_state->dragStart.x, m_state->dragEnd.x);
            int y2 = std::max(m_state->dragStart.y, m_state->dragEnd.y);
            int w = x2 - x1;
            int h = y2 - y1;
            if (w <= 0 || h <= 0) break;
            prepareMarkupBase();

            cv::Mat cleanBase = cropMarkupBase(m_state->frozenScreen, cv::Rect(x1, y1, w, h));
            capture_history_recall::resolveFullResIfUnedited(*m_state, cv::Rect(x1, y1, w, h), cleanBase);
            std::vector<MarkupElement> initialElements = m_state->markup.exportElements();
            cv::Mat cropped;
            if (m_state->markup.elementCount() > 0) cropped = m_state->markup.getCompositeImage();
            else cropped = cleanBase;
            int offsetX = GetSystemMetrics(SM_XVIRTUALSCREEN);
            int offsetY = GetSystemMetrics(SM_YVIRTUALSCREEN);
            RECT winRc{};
            if (m_hwnd && IsWindow(m_hwnd) && GetWindowRect(m_hwnd, &winRc)) {
                offsetX = winRc.left;
                offsetY = winRc.top;
            }
            CaptureRegion reg{x1 + offsetX, y1 + offsetY, w, h, m_state->cornerRadius};
            if (!m_state->historyMode) CaptureRegionHistory::instance().record(RECT{reg.x, reg.y, reg.x + reg.width, reg.y + reg.height});

            const bool bakedDecorations =
                (m_state->beautyShell.enabled || m_state->cornerRadius > 0.5f) && !cropped.empty();
            if (m_state->beautyShell.enabled && !cropped.empty()) {
                cropped = applyBeautyShell(cropped, m_state->beautyShell);
                tools3000::core::StatsManager::instance().recordFeatureUsage("use_cap_beauty");
            } else if (m_state->cornerRadius > 0.5f && !cropped.empty()) {
                cropped = applyRoundedCorners(cropped, m_state->cornerRadius);
            }
            if (bakedDecorations) {
                cleanBase = cropped;
                initialElements.clear();
            }

            int padX = (cropped.cols > reg.width && reg.width > 0) ? (cropped.cols - reg.width) / 2 : 0;
            int padY = (cropped.rows > reg.height && reg.height > 0) ? (cropped.rows - reg.height) / 2 : 0;

            const bool cfgCopyToClipboard =
                tools3000::core::ConfigManager::instance().get<bool>("/capture/copyToClipboard", true);
            const bool cfgSaveToFile =
                tools3000::core::ConfigManager::instance().get<bool>("/capture/saveToFile", true);

            // 若用户开启「自动复制到剪贴板」，优先写入剪贴板并复用单次极速 PNG 字节流给历史记录，避免二次编码卡顿
            std::vector<uint8_t> pinSharedPng;
            if (cfgCopyToClipboard) {
                const cv::Mat clipboardCopy = WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(cropped);
                if (!clipboardCopy.empty()) {
                    cv::imencode(".png", clipboardCopy, pinSharedPng, {cv::IMWRITE_PNG_COMPRESSION, 1});
                }
                const std::vector<uint8_t>* preEncoded = pinSharedPng.empty() ? nullptr : &pinSharedPng;
                const bool pinCopiedOk =
                    ClipboardUtils::copyImageToClipboard(clipboardCopy, L"", nullptr, &reg, padX, padY, preEncoded);
                if (!pinCopiedOk) {
                    LOG_WARN("CaptureInputCommands: pin auto-copy to clipboard failed; scheduling background retry");
                    ScreenCapture::instance().scheduleClipboardCopyRetry(
                        clipboardCopy, L"", &reg, padX, padY, pinSharedPng,
                        /*recordedHistory=*/(cfgCopyToClipboard || cfgSaveToFile),
                        /*emitSuccessToast=*/false);
                }
                if (clipboardCopy.data != cropped.data) {
                    pinSharedPng.clear();
                }
            }
            // 规则 A（方案 B2）：当「自动复制」与「自动保存」双关时，桌面贴图保持临时悬浮态，不偷偷记入截图历史
            if (cfgCopyToClipboard || cfgSaveToFile) {
                CaptureHistory::instance().push(
                    cropped, reg, "",
                    pinSharedPng.empty() ? nullptr : &pinSharedPng,
                    m_state->sourceApp, m_state->sourceWindowTitle);
            }

            // 计算智能贴图坐标（原位对齐并避让重叠）
            POINT spawnPos = PinWindow::calculateSmartSpawnPosition(cropped.cols, cropped.rows, nullptr, &reg, padX, padY);

            // 先关闭截图覆盖层
            if (m_cancelCb) m_cancelCb();

            // 精确原位贴图（携带 1:1 无损底图与独立矢量图元，支持后续任意缩放态无损增删改）
            PinWindow::create(cropped, spawnPos.x, spawnPos.y, 0.0f, {}, cleanBase, std::move(initialElements));
            playCaptureFeedbackSound(CaptureFeedbackCue::Paste);
            break;
        }

        case ToolbarCommand::ToggleCaptureWatermark: {
            const bool zh = tools3000::core::isUiLanguageChinese();
            const auto wmCfg = WatermarkRenderer::loadGlobalCaptureConfig();
            m_state->loupeToastUntil = GetTickCount() + 1500;
            if (wmCfg.policyForced) { m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"水印已由企业策略强制锁定", L"Watermark locked by policy"); }
            else { const bool nextOn = !wmCfg.enabled; WatermarkRenderer::setGlobalCaptureWatermarkEnabled(nextOn); m_state->loupeToastMessage = nextOn ? tools3000::core::trWCstrFor(zh, L"截图水印: 已开启", L"Capture Watermark: On") : tools3000::core::trWCstrFor(zh, L"截图水印: 已关闭", L"Capture Watermark: Off"); }
            m_state->toolbarLayoutValid = false; if (m_hwnd) SetTimer(m_hwnd, RENDER_TIMER_ID, 16, nullptr); if (m_renderer) m_renderer->invalidate();
            break;
        }

        case ToolbarCommand::ScrollCapture: {
            if (m_state->historyMode) { exitHistoryRecallToLive(m_hwnd); return; }
            // 1 键直入长截图（彻底移除前置悬停下拉菜单）：默认进入纵向手动就绪态，
            // 仅当用户在设置中显式开启 /capture/scrollAutoStart 时入场自动滚轮；
            // 方向切换与自动滚动开关统一收口至长截图悬浮控制栏，保留 Alt/Shift 快捷手势。
            const bool autoStart = tools3000::core::ConfigManager::instance().get<bool>("/capture/scrollAutoStart", false);
            const auto mode = pointerClick && (GetKeyState(VK_SHIFT) & 0x8000) ? ScrollMode::FreePan :
                              pointerClick && (GetKeyState(VK_MENU) & 0x8000) ? ScrollMode::Horizontal :
                              ScrollMode::Auto;
            launchScrollCaptureWithMode(mode, mode == ScrollMode::Auto ? std::optional<bool>(autoStart) : std::optional<bool>(false));
            break;
        }

        case ToolbarCommand::StartRecord: {
            if (m_state->mode == OverlayMode::RecordRegion) {
                if (m_confirmCb) m_confirmCb({});
            } else {
                transitionToRecordMode(*m_state);
                if (m_renderer) {
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                }
            }
            break;
        }

        case ToolbarCommand::Copy:
            if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Copy});
            break;

        case ToolbarCommand::QuickSave:
            if (resolveToolbarCompletionAction(button.command, false) == CaptureCompletionAction::SaveAs)
                triggerSaveSelectionAs(m_hwnd);
            else triggerQuickSave();
            break;

        case ToolbarCommand::Confirm:
            if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Default});
            break;

        case ToolbarCommand::Cancel:
            if(m_cancelCb) m_cancelCb();
            break;
    }

    switch (button.command) {
        case ToolbarCommand::SelectColor:
        case ToolbarCommand::ChooseCustomColor:
        case ToolbarCommand::ToggleFill:
        case ToolbarCommand::ToggleTextOutline:
        case ToolbarCommand::SelectTextOutlineColor:
        case ToolbarCommand::ToggleCurvedTextMode:
        case ToolbarCommand::SelectTextColorTarget:
        case ToolbarCommand::SelectColorChannel:
        case ToolbarCommand::ClearColorChannel:
        case ToolbarCommand::ToggleArrowShadow:
        case ToolbarCommand::SelectLineStyle:
        case ToolbarCommand::SelectArrowStyle:
        case ToolbarCommand::ToggleCurveMode:
        case ToolbarCommand::ToggleLineArrow:
        case ToolbarCommand::SelectStartCap:
        case ToolbarCommand::SelectEndCap:
        case ToolbarCommand::SelectMosaicType:
        case ToolbarCommand::SelectTextMarkupMode:
        case ToolbarCommand::ToggleNumberShape:
        case ToolbarCommand::ToggleSpotlightShape:
        case ToolbarCommand::CycleMagnifierScale:
        case ToolbarCommand::ToggleMagnifierCallout:
            saveUserMarkupPreferences(*m_state);
            break;
        default:
            break;
    }

    // 统一跟踪多项二级菜单的触发按钮矩形，确保点击或悬停打开后移出安全走廊均能优雅自动收起
    if (isHoverExpandableToolbarButton(button, *m_state) &&
        isHoverMenuCurrentlyOpenForButton(*m_state, button) &&
        button.rect.right > button.rect.left) {
        m_state->hoverMenu.active = true;
        m_state->hoverMenu.triggerCommand = button.command;
        m_state->hoverMenu.triggerIntParam = button.intParam;
        m_state->hoverMenu.triggerTool = button.tool;
        m_state->hoverMenu.triggerRect = button.rect;
        m_state->hoverMenu.pendingOpen = false;
        m_state->hoverMenu.pendingClose = false;
    }
}

void CaptureInput::cancelHoverMenuTimers(HWND hwnd) noexcept {
    if (hwnd && IsWindow(hwnd)) {
        KillTimer(hwnd, HOVER_MENU_TIMER_ID);
    }
    if (m_state) {
        m_state->hoverMenu.pendingOpen = false;
        m_state->hoverMenu.pendingClose = false;
    }
}

void CaptureInput::triggerHoverExpandableButton(const ToolbarButton& btn, bool openedByHover) {
    if (!m_state || !isHoverExpandableToolbarButton(btn, *m_state)) return;

    const auto spType = resolveStylePopoverForButton(btn, *m_state);
    if (spType != StylePopoverType::None) {
        openStylePopover(*m_state, spType, btn.rect, openedByHover);
    } else {
        switch (btn.command) {
            case ToolbarCommand::ToggleLineStyleDropdown:
                closeAllCapturePopups(*m_state, false);
                m_state->openSubmenu = SubmenuType::LineStyle;
                break;
            case ToolbarCommand::ToggleArrowStyleDropdown:
                closeAllCapturePopups(*m_state, false);
                m_state->openSubmenu = SubmenuType::ArrowStyle;
                break;
            case ToolbarCommand::ToggleStartCapDropdown:
                closeAllCapturePopups(*m_state, false);
                m_state->openSubmenu = SubmenuType::StartCapStyle;
                break;
            case ToolbarCommand::ToggleEndCapDropdown:
                closeAllCapturePopups(*m_state, false);
                m_state->openSubmenu = SubmenuType::EndCapStyle;
                break;
            case ToolbarCommand::ToggleTextFontDropdown:
                openDropdownMenu(DropdownType::TextFontFamily, btn.rect);
                break;
            case ToolbarCommand::ToggleTextStyleDropdown:
                openDropdownMenu(DropdownType::TextStylePanel, btn.rect);
                break;
            case ToolbarCommand::ToggleArrowAppearanceDropdown:
                openDropdownMenu(DropdownType::ArrowAppearancePanel, btn.rect);
                break;
            case ToolbarCommand::ToggleNumberFormatDropdown:
                openDropdownMenu(DropdownType::NumberFormat, btn.rect);
                break;
            case ToolbarCommand::ToggleMagnifierCalloutStyleDropdown:
                openDropdownMenu(DropdownType::MagnifierCalloutStyle, btn.rect);
                break;
            case ToolbarCommand::CycleBeautyStyle:
                openDropdownMenu(DropdownType::BeautyShellStyle, btn.rect);
                break;
            case ToolbarCommand::CycleBeautyMacTheme:
                openDropdownMenu(DropdownType::BeautyShellMacTheme, btn.rect);
                break;
            case ToolbarCommand::CycleBeautyBg:
                openDropdownMenu(DropdownType::BeautyShellBg, btn.rect);
                break;
            case ToolbarCommand::CycleBeautyPadding:
                openDropdownMenu(DropdownType::BeautyShellPadding, btn.rect);
                break;
            case ToolbarCommand::CycleBeautyRadius:
                openDropdownMenu(DropdownType::BeautyShellRadius, btn.rect);
                break;
            case ToolbarCommand::CycleStrokeWidth:
                closeAllCapturePopups(*m_state, false);
                m_state->sliderPopup.popupRect = {};
                m_state->sliderPopup.isDragging = false;
                m_state->sliderPopup.type = (m_state->currentTool == MarkupTool::Mosaic || m_state->currentTool == MarkupTool::Blur)
                    ? SliderPopupType::MosaicBlockSize
                    : (m_state->currentTool == MarkupTool::Text)
                    ? SliderPopupType::TextFontSize
                    : SliderPopupType::StrokeWidth;
                break;
            case ToolbarCommand::CycleElementCornerRadius:
                closeAllCapturePopups(*m_state, false);
                m_state->sliderPopup.popupRect = {};
                m_state->sliderPopup.isDragging = false;
                m_state->sliderPopup.type = SliderPopupType::CornerRadius;
                break;
            case ToolbarCommand::SideToggleCornerRadius:
                closeAllCapturePopups(*m_state, false);
                m_state->sliderPopup.popupRect = {};
                m_state->sliderPopup.isDragging = false;
                m_state->sliderPopup.type = SliderPopupType::SelectionCornerRadius;
                break;
            case ToolbarCommand::CycleSpotlightDim:
                closeAllCapturePopups(*m_state, false);
                m_state->sliderPopup.popupRect = {};
                m_state->sliderPopup.isDragging = false;
                m_state->sliderPopup.type = SliderPopupType::SpotlightDim;
                break;
            case ToolbarCommand::RecordToggleFormat:
                openDropdownMenu(DropdownType::RecordFormat, btn.rect);
                break;
            case ToolbarCommand::RecordCycleFps:
                openDropdownMenu(DropdownType::RecordFps, btn.rect);
                break;
            case ToolbarCommand::RecordCycleQuality:
                openDropdownMenu(DropdownType::RecordQuality, btn.rect);
                break;
            case ToolbarCommand::RecordCycleClickEffect:
                openDropdownMenu(DropdownType::RecordClickEffect, btn.rect);
                break;
            case ToolbarCommand::RecordToggleSettingsMenu:
                openDropdownMenu(DropdownType::RecordMoreSettings, btn.rect);
                break;
            case ToolbarCommand::RecordSelectMicSource: {
                if (m_state->recordSetup.format == RecordFormat::GIF) return;
                D2D1_RECT_F splitAnchor = btn.rect;
                for (const auto& tb : m_state->toolbarButtons) {
                    if (tb.command == ToolbarCommand::RecordToggleMicrophone) {
                        splitAnchor.left = (std::min)(splitAnchor.left, tb.rect.left);
                        splitAnchor.right = (std::max)(splitAnchor.right, tb.rect.right);
                        break;
                    }
                }
                openDropdownMenu(DropdownType::RecordMicSource, splitAnchor);
                break;
            }
            default:
                return;
        }
    }

    const DWORD now = GetTickCount();
    m_state->hoverMenu.active = true;
    m_state->hoverMenu.openedByHover = openedByHover;
    m_state->hoverMenu.openedTick = now;
    m_state->hoverMenu.triggerCommand = btn.command;
    m_state->hoverMenu.triggerIntParam = btn.intParam;
    m_state->hoverMenu.triggerTool = btn.tool;
    m_state->hoverMenu.triggerRect = btn.rect;
    m_state->hoverMenu.pendingOpen = false;
    m_state->hoverMenu.pendingClose = false;
    m_state->toolbarLayoutValid = false;
    if (m_renderer) m_renderer->invalidate();
}

void CaptureInput::updateHoverMenuStateOnMouseMove(HWND hwnd, POINT pt, bool isAnyDragActive) {
    if (!m_state || m_state->hoverMenu.modalDialogActive) return;
    const auto ovState = m_state->state.load();
    if (ovState != OverlayState::Selected && ovState != OverlayState::Marking) {
        cancelHoverMenuTimers(hwnd);
        return;
    }
    if (isAnyDragActive || m_state->sliderPopup.isDragging ||
        (GetKeyState(VK_LBUTTON) & 0x8000) != 0) {
        cancelHoverMenuTimers(hwnd);
        return;
    }

    auto& hm = m_state->hoverMenu;
    const float rawScale = (m_state->toolbarLayoutScale > 0.1f) ? m_state->toolbarLayoutScale : m_state->dpiScale;
    const float scale = std::clamp(rawScale > 0.0f ? rawScale : 1.0f, 0.85f, 6.0f);

    // 1. 探测当前悬停的工具栏按钮（若按钮为多项二级菜单触发器，支持 95ms 防误扫展开或 0ms 跨菜单瞬切）
    ToolbarButton* hoveredBtn = hitTestToolbar(pt);
    const bool onExpandableBtn = hoveredBtn && isHoverExpandableToolbarButton(*hoveredBtn, *m_state);

    const bool anyHoverManagedPopupOpen =
        (m_state->stylePopover.type != StylePopoverType::None) ||
        (m_state->dropdownMenu.type != DropdownType::None) ||
        (m_state->openSubmenu != SubmenuType::None) ||
        (m_state->sliderPopup.type != SliderPopupType::None);

    if (onExpandableBtn) {
        if (isHoverMenuCurrentlyOpenForButton(*m_state, *hoveredBtn)) {
            hm.active = true;
            hm.triggerRect = hoveredBtn->rect;
            hm.pendingOpen = false;
            if (hm.pendingClose) {
                hm.pendingClose = false;
                if (hwnd && IsWindow(hwnd)) KillTimer(hwnd, HOVER_MENU_TIMER_ID);
            }
            return;
        }

        // 已有其他多项菜单/滑块面板展开时：0ms 立即无缝切换（类似 macOS 菜单栏丝滑体验）
        if (anyHoverManagedPopupOpen) {
            if (hwnd && IsWindow(hwnd)) KillTimer(hwnd, HOVER_MENU_TIMER_ID);
            triggerHoverExpandableButton(*hoveredBtn, true);
            return;
        }

        // 当前无弹窗（尺寸菜单正在打开时不打扰）
        if (!m_state->isSizeMenuOpen) {
            const bool alreadyPendingSame = hm.pendingOpen &&
                isSameHoverMenuTrigger(*hoveredBtn, hm.pendingOpenCmd, hm.pendingOpenIntParam, hm.pendingOpenTool);
            if (!alreadyPendingSame) {
                hm.pendingOpen = true;
                hm.pendingClose = false;
                hm.pendingOpenCmd = hoveredBtn->command;
                hm.pendingOpenIntParam = hoveredBtn->intParam;
                hm.pendingOpenTool = hoveredBtn->tool;
                hm.pendingOpenRect = hoveredBtn->rect;
                if (hwnd && IsWindow(hwnd)) {
                    SetTimer(hwnd, HOVER_MENU_TIMER_ID, HoverMenuTiming::kOpenDelayMs, nullptr);
                }
            } else {
                hm.pendingOpenRect = hoveredBtn->rect;
            }
        }
        return;
    }

    // 离开多项触发按钮：取消待展开定时器
    if (hm.pendingOpen) {
        hm.pendingOpen = false;
        if (!hm.pendingClose && hwnd && IsWindow(hwnd)) {
            KillTimer(hwnd, HOVER_MENU_TIMER_ID);
        }
    }

    // 2. 若当前有多项二级菜单处于展开态，检测是否位于「触发按钮 + 弹出面板 + 级联子面板 + 桥接走廊」安全区内
    if (anyHoverManagedPopupOpen && hm.active) {
        D2D1_RECT_F popupRc{}, childRc{};
        resolveActiveHoverMenuBounds(*m_state, popupRc, childRc);
        // 刚刚展开但尚未完成首帧绘制导致 popupRect 为空时，仅看触发按钮容差，不误关
        if (popupRc.right <= popupRc.left &&
            pt.x >= hm.triggerRect.left - 8.0f * scale && pt.x <= hm.triggerRect.right + 8.0f * scale &&
            pt.y >= hm.triggerRect.top - 8.0f * scale && pt.y <= hm.triggerRect.bottom + 8.0f * scale) {
            hm.pendingClose = false;
            return;
        }
        if (isPointInHoverMenuSafeZone(pt, hm.triggerRect, popupRc, childRc, scale)) {
            if (hm.pendingClose) {
                hm.pendingClose = false;
                if (hwnd && IsWindow(hwnd)) KillTimer(hwnd, HOVER_MENU_TIMER_ID);
            }
        } else if (!hm.pendingClose) {
            hm.pendingClose = true;
            if (hwnd && IsWindow(hwnd)) {
                SetTimer(hwnd, HOVER_MENU_TIMER_ID, HoverMenuTiming::kCloseDelayMs, nullptr);
            }
        }
    }
}

void CaptureInput::handleHoverMenuTimer(HWND hwnd) {
    if (hwnd && IsWindow(hwnd)) {
        KillTimer(hwnd, HOVER_MENU_TIMER_ID);
    }
    if (!m_state || m_state->hoverMenu.modalDialogActive) return;

    auto& hm = m_state->hoverMenu;
    const POINT pt = m_state->currentCursor;
    const float rawScale = (m_state->toolbarLayoutScale > 0.1f) ? m_state->toolbarLayoutScale : m_state->dpiScale;
    const float scale = std::clamp(rawScale > 0.0f ? rawScale : 1.0f, 0.85f, 6.0f);

    if (hm.pendingOpen) {
        hm.pendingOpen = false;
        if (m_state->isMarking || m_state->isManipulating || m_state->dragging ||
            m_state->isAdjustingSelection || m_state->isAdjustingCornerRadius ||
            m_state->isDraggingToolbar || m_state->isSelectingText ||
            (GetKeyState(VK_LBUTTON) & 0x8000) != 0) {
            return;
        }
        ToolbarButton* hoveredBtn = hitTestToolbar(pt);
        if (hoveredBtn &&
            isHoverExpandableToolbarButton(*hoveredBtn, *m_state) &&
            isSameHoverMenuTrigger(*hoveredBtn, hm.pendingOpenCmd, hm.pendingOpenIntParam, hm.pendingOpenTool)) {
            triggerHoverExpandableButton(*hoveredBtn, true);
        }
        return;
    }

    if (hm.pendingClose) {
        hm.pendingClose = false;
        if (m_state->sliderPopup.isDragging || (GetKeyState(VK_LBUTTON) & 0x8000) != 0) {
            return;
        }
        const bool anyHoverManagedPopupOpen =
            (m_state->stylePopover.type != StylePopoverType::None) ||
            (m_state->dropdownMenu.type != DropdownType::None) ||
            (m_state->openSubmenu != SubmenuType::None) ||
            (m_state->sliderPopup.type != SliderPopupType::None);
        if (!anyHoverManagedPopupOpen || !hm.active) return;

        D2D1_RECT_F popupRc{}, childRc{};
        resolveActiveHoverMenuBounds(*m_state, popupRc, childRc);
        if (!isPointInHoverMenuSafeZone(pt, hm.triggerRect, popupRc, childRc, scale)) {
            if (m_state->stylePopover.type != StylePopoverType::None) {
                closeStylePopover(*m_state);
            }
            if (m_state->dropdownMenu.type != DropdownType::None) {
                closeDropdownMenu(*m_state, true);
            }
            m_state->openSubmenu = SubmenuType::None;
            m_state->sliderPopup.type = SliderPopupType::None;
            m_state->sliderPopup.isDragging = false;
            hm.active = false;
            hm.openedByHover = false;
            if (m_renderer) m_renderer->invalidate();
        }
    }
}

void CaptureInput::commitPendingMarkupForDelivery() {
    if (!m_state) return;
    if (m_state->isDrawingMultiPointLine) {
        finalizeMultiPointLine(true);
    }
    if (m_state->isMarking) {
        finishMarkup(m_state->currentCursor);
    }
    if (m_state->activeElement) {
        m_state->activeElement->isActive = false;
        m_state->activeElement->isEditing = false;
        m_state->isSelectingText = false;
        if (m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->text.empty()) {
            m_state->markup.removeElement(m_state->activeElement->id);
        }
        m_state->activeElement = nullptr;
        resetCoalescedUndo(*m_state);
        if (m_renderer) {
            m_renderer->markMarkupDirty();
        }
    }
}

void CaptureInput::triggerQuickSave() {
    if (!m_state) return;
    closeAllCapturePopups(*m_state, false);
    commitPendingMarkupForDelivery();
    if (m_confirmCb) {
        m_confirmCb({CaptureCompletionAction::QuickSave});
    }
}

void CaptureInput::triggerSaveSelectionAs(HWND hwnd) {
    if (!m_state) return;
    closeAllCapturePopups(*m_state, false);
    commitPendingMarkupForDelivery();
    if (m_state->isLongImageMode()) {
        if (m_confirmCb) {
            m_confirmCb({CaptureCompletionAction::SaveAs});
        }
        return;
    }
    const auto defaultExtension = extensionForFormat(m_state->options.format);
    auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string extUtf8 = tools3000::core::WinUtils::wstringToUtf8(defaultExtension);
    const std::string defNameUtf8 = formatSaveAsCaptureFilenameNow(
        cfg.get<std::string>("/capture/saveAsFilenameTemplate", "Tools3000_{datetime}"),
        cfg.get<std::string>("/capture/filenameTemplate", "Tools3000_{datetime}"),
        "Tools3000", extUtf8);
    tools3000::core::FileDialogRequest req;
    req.mode = tools3000::core::FileDialogMode::SaveFile;
    req.ownerHwnd = hwnd;
    req.defaultExtension = defaultExtension;
    req.defaultFileName = tools3000::core::WinUtils::utf8ToWstring(defNameUtf8);
    req.initialDirectory = resolveConfiguredCaptureSaveDirectory();
    req.initialFilterIndex = filterIndexForFormat(m_state->options.format);
    req.filters = {
        {L"PNG Image (*.png)", L"*.png"},
        {L"JPEG Image (*.jpg;*.jpeg)", L"*.jpg;*.jpeg"},
        {L"Bitmap (*.bmp)", L"*.bmp"},
        {L"WebP Image (*.webp)", L"*.webp"},
    };
    ReleaseCapture();
    m_state->hoverMenu.modalDialogActive = true;
    cancelHoverMenuTimers(hwnd);
    const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
    m_state->hoverMenu.modalDialogActive = false;
    drainPendingEscapeMessages(hwnd);
    if (dlgRes.accepted && !dlgRes.selectedPath.empty()) {
        std::filesystem::path selected = dlgRes.selectedPath;
        if (!selected.has_extension()) {
            selected += L".";
            selected += extensionForFormat(formatForSavePath(selected, dlgRes.selectedFilterIndex));
        }
        if (m_confirmCb) {
            m_confirmCb({
                CaptureCompletionAction::SaveAs,
                tools3000::core::WinUtils::wstringToUtf8(selected.wstring()),
                formatForSavePath(selected, dlgRes.selectedFilterIndex)});
        }
    } else if (hwnd && IsWindow(hwnd)) {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                     SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        if (m_renderer) {
            m_renderer->invalidate();
        }
    }
}


void CaptureInput::openDropdownMenu(DropdownType type, const D2D1_RECT_F& anchorRect) {
    if (!m_state) return;
    tools3000::capture::openDropdownMenu(*m_state, type, anchorRect);
    if (m_renderer) m_renderer->invalidate();
}

void CaptureInput::launchScrollCaptureWithMode(ScrollMode mode, std::optional<bool> startAutoScrollOverride) {
    if (!m_state) return;
    int x1 = std::min(m_state->dragStart.x, m_state->dragEnd.x), y1 = std::min(m_state->dragStart.y, m_state->dragEnd.y);
    int w = std::abs(m_state->dragEnd.x - m_state->dragStart.x), h = std::abs(m_state->dragEnd.y - m_state->dragStart.y);
    int offsetX = GetSystemMetrics(SM_XVIRTUALSCREEN), offsetY = GetSystemMetrics(SM_YVIRTUALSCREEN);
    RECT winRc{};
    if (m_hwnd && IsWindow(m_hwnd) && GetWindowRect(m_hwnd, &winRc)) { offsetX = winRc.left; offsetY = winRc.top; }
    RECT capRect = {x1 + offsetX, y1 + offsetY, x1 + offsetX + w, y1 + offsetY + h};
    if (!m_state->isLongImageMode() && !CaptureOverlay::instance().isEditingPinned()) CaptureRegionHistory::instance().record(capRect);
    ShortcutHintOverlay::instance().hide();
    if (m_cancelCb) m_cancelCb();
    ScrollCaptureOptions opts;
    opts.captureRect = capRect;
    opts.mode = mode;
    opts.startAutoScroll = startAutoScrollOverride;
    opts.interactiveHoldAtBottom = true;
    opts.isUiHotZone = [](POINT pt) { return ScrollCaptureOverlay::instance().isPointInControlZone(pt); };
    ScrollCaptureOverlay::instance().show(capRect);
    ScrollCapture::instance().start(opts);
    if (!ScrollCapture::instance().isRunning()) ScrollCaptureOverlay::instance().hide();
}

void CaptureInput::commitDropdownSelection(DropdownType type, int id) {
    if (!m_state) return;
    if (type==DropdownType::RecordMoreSettings && id==9001) {
        const auto r = m_state->primaryToolbarRect;
        RECT anchor{LONG(r.left),LONG(r.top),LONG(r.right),LONG(r.bottom)};
        MapWindowPoints(m_hwnd,nullptr,reinterpret_cast<POINT*>(&anchor),2);
        closeDropdownMenu(*m_state,false);
        m_renderer->invalidate();
        bindings::open(m_hwnd,bindings::Scope::Record,anchor);
        return;
    }
    tools3000::capture::commitDropdownSelection(*m_state, type, id);
    if (m_renderer) {
        if ((type == DropdownType::MagnifierCalloutStyle ||
             type == DropdownType::TextFontFamily ||
             type == DropdownType::TextStylePanel ||
             type == DropdownType::ArrowAppearancePanel) &&
            m_state->activeElement) {
            m_renderer->markMarkupDirty();
        }
        m_renderer->invalidate();
    }
}

} // namespace tools3000::capture
