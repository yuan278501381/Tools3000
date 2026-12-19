// ─────────────────────────────────────────────────────────────────────────────
// CaptureInputMouse.cpp — 截图鼠标事件（左/中/右键、拖拽选区、双击与悬浮光标）子模块
// ─────────────────────────────────────────────────────────────────────────────

#include <algorithm>
#include "core/i18n/UiI18n.h"
#include <windowsx.h>
#include "capture/CaptureInputInternal.h"
#include "capture/CaptureOverlay.h"
#include "capture/CaptureHistory.h"
#include "capture/ClipboardUtils.h"
#include "capture/PinWindow.h"
#include "capture/ScrollCapture.h"
#include "capture/ScrollCaptureOverlay.h"
#include "capture/ScrollCaptureEditorOverlay.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/CornerRadiusHelper.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/CaptureToolbarConfig.h"
#include "capture/CaptureToolbarCustomizer.h"
#include "capture/CaptureToolbarAccessibility.h"
#include "capture/CaptureSelectionGeometry.h"
#include "capture/WgcWindowCaptureBackend.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureShortcutPolicy.h"
#include "capture/CaptureActionShortcutsConfig.h"
#include "capture/CaptureTextEditor.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureStylePopover.h"
#include "capture/CaptureHoverMenuPolicy.h"
#include "capture/CaptureMarkupPreferences.h"
#include "capture/CaptureHudPalette.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/MarkupTransform2D.h"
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
#include "core/utils/WinUtils.h"
#include "core/events/EventBus.h"
#include <windows.h>
#include <dwmapi.h>
#include <shellapi.h>
#include <commdlg.h>
#include <imm.h>
#include <array>
#include <cwchar>
#include <cwctype>
#include <cmath>
#include <filesystem>

namespace tools3000::capture {

using namespace input_detail;

namespace {

inline cv::Point2f computeTextLocalRel(const MarkupElement& elem, cv::Point markupPt) noexcept {
    cv::Point2f ptF(static_cast<float>(markupPt.x), static_cast<float>(markupPt.y));
    if (transform2d::isRotated(elem.rotationDeg)) {
        const cv::Rect bbox = elem.getBoundingBox();
        ptF = transform2d::worldToLocal(ptF, transform2d::rectCenter(bbox), elem.rotationDeg);
    }
    return cv::Point2f(ptF.x - static_cast<float>(elem.startPt.x),
                       ptF.y - static_cast<float>(elem.startPt.y));
}

} // namespace

LRESULT CaptureInput::handleMouseMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    switch (msg) {
        case WM_SETCURSOR: {
            if (!this || !m_state) break;
            ensureCursorVisible();
            POINT pt{};
            GetCursorPos(&pt);
            ScreenToClient(hwnd, &pt);
            updateHoverCursor(pt);
            return TRUE;
        }
        case WM_MBUTTONDOWN:
        case WM_XBUTTONDOWN: {
            const bool isMiddle = (msg == WM_MBUTTONDOWN);
            const WPARAM btnVk = isMiddle
                ? VK_MBUTTON
                : (GET_XBUTTON_WPARAM(wParam) == XBUTTON1 ? VK_XBUTTON1 : VK_XBUTTON2);
            if (isMiddle && this && m_state && m_state->isLongImageMode()) {
                POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                m_state->longCanvas.middleButtonPanning = true;
                m_state->longCanvas.panLastCursor = pt;
                updateHoverCursor(pt);
                return 0;
            }
            // 普通截图模式下：1) 中键落在主工具栏或拖拽柄上消费以供就地隐藏定制；2) 若动作绑定了当前鼠标键则消费按下防系统干扰。
            if (this && m_state && m_state->mode == OverlayMode::Screenshot) {
                const auto curState = m_state->state.load();
                if (isMiddle && (curState == OverlayState::Selected || curState == OverlayState::Marking)) {
                    const POINT mpt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                    if (!m_state->isPointBlockedByCapturePopup(mpt) &&
                        (isPointInsideRectF(mpt, m_state->primaryToolbarRect) ||
                         isPointInsideRectF(mpt, m_state->toolbarGripRect))) {
                        return 0;
                    }
                }
                const auto sc = loadCaptureActionShortcutsFromConfig();
                if (sc.pin.vk == btnVk || sc.ocr.vk == btnVk || sc.translate.vk == btnVk ||
                    sc.qrCode.vk == btnVk || sc.scrollCapture.vk == btnVk) {
                    return isMiddle ? 0 : TRUE;
                }
            }
            break;
        }
        case WM_MBUTTONUP:
        case WM_XBUTTONUP: {
            const bool isMiddle = (msg == WM_MBUTTONUP);
            const WPARAM btnVk = isMiddle
                ? VK_MBUTTON
                : (GET_XBUTTON_WPARAM(wParam) == XBUTTON1 ? VK_XBUTTON1 : VK_XBUTTON2);
            if (isMiddle && this && m_state && m_state->longCanvas.middleButtonPanning) {
                m_state->longCanvas.middleButtonPanning = false;
                POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                updateHoverCursor(pt);
                return 0;
            }
            if (this && m_state && m_state->mode == OverlayMode::Screenshot) {
                const bool editingText = (m_state->activeElement != nullptr &&
                                          m_state->activeElement->tool == MarkupTool::Text &&
                                          m_state->activeElement->isEditing);
                if (!editingText && !m_state->dragging && !m_state->isMarking) {
                    const auto curStateNow = m_state->state.load();
                    const bool hasSelNow = (curStateNow == OverlayState::Selected ||
                                            curStateNow == OverlayState::Marking);
                    const POINT mpt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                    if (isMiddle && hasSelNow && !m_state->isPointBlockedByCapturePopup(mpt) &&
                        (isPointInsideRectF(mpt, m_state->primaryToolbarRect) ||
                         isPointInsideRectF(mpt, m_state->toolbarGripRect))) {
                        handleToolbarMiddleClick(mpt);
                        return 0;
                    }
                    const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
                    const bool shift = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
                    const bool alt = (GetKeyState(VK_MENU) & 0x8000) != 0;
                    const bool win = ((GetKeyState(VK_LWIN) & 0x8000) != 0) ||
                                     ((GetKeyState(VK_RWIN) & 0x8000) != 0);
                    const auto actionShortcuts = loadCaptureActionShortcutsFromConfig();
                    auto curState = m_state->state.load();
                    const bool hasSel = (curState == OverlayState::Selected || curState == OverlayState::Marking);

                    // 在未锁定选区的预选态（Selecting）按绑定鼠标键点击自动识别窗口时，先锁选该窗口再执行动作
                    CaptureKeyContext midCtx{};
                    midCtx.mode = OverlayMode::Screenshot;
                    midCtx.overlayState = hasSel ? curState : OverlayState::Selected;
                    midCtx.isLongImageMode = m_state->isLongImageMode();
                    const auto decision = CaptureShortcutPolicy::resolveKeyDown(
                        midCtx, btnVk, ctrl, shift, alt, actionShortcuts, win);

                    auto dispatchMidAction = [&]() -> bool {
                        ToolbarButton btn{};
                        switch (decision.action) {
                            case CaptureShortcutAction::PinSelection:             btn.command = ToolbarCommand::PinWindow; break;
                            case CaptureShortcutAction::ExtractTextFromSelection: btn.command = ToolbarCommand::ExtractText; break;
                            case CaptureShortcutAction::TranslateSelection:       btn.command = ToolbarCommand::Translate; break;
                            case CaptureShortcutAction::ScanQrCodeSelection:      btn.command = ToolbarCommand::ScanQrCode; break;
                            case CaptureShortcutAction::StartScrollCapture:       btn.command = ToolbarCommand::ScrollCapture; break;
                            default: return false;
                        }
                        if (!hasSel) {
                            if (m_state->detectedWindow.right <= m_state->detectedWindow.left ||
                                m_state->detectedWindow.bottom <= m_state->detectedWindow.top) {
                                return false;
                            }
                            m_state->dragStart = {static_cast<LONG>(m_state->detectedWindow.left),
                                                  static_cast<LONG>(m_state->detectedWindow.top)};
                            m_state->dragEnd = {static_cast<LONG>(m_state->detectedWindow.right),
                                                static_cast<LONG>(m_state->detectedWindow.bottom)};
                            m_state->cornerRadius = m_state->detectedWindowCornerRadius;
                            m_state->state = OverlayState::Selected;
                            prepareMarkupBase();
                        }
                        executeToolbarCommand(btn);
                        return true;
                    };

                    if (dispatchMidAction()) {
                        return isMiddle ? 0 : TRUE;
                    }
                }
            }
            break;
        }
        case WM_LBUTTONDOWN: {
            if (!this) break;
            CaptureShortcutPolicy::cancelShiftTapCandidate(m_state->shiftTapCandidate);
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
            POINT point{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};

            if ((int)m_state->state.load() == (int)OverlayState::Selected || (int)m_state->state.load() == (int)OverlayState::Marking) {
                // 0. 如果滑块微浮岛弹窗处于展开状态，优先响应无级滑块轨道点击与拖拽
                if (m_state->sliderPopup.type != SliderPopupType::None) {
                    float px = static_cast<float>(point.x);
                    float py = static_cast<float>(point.y);
                    auto pr = m_state->sliderPopup.popupRect;
                    if (px >= pr.left && px <= pr.right && py >= pr.top && py <= pr.bottom) {
                        // 检测是否点击或拖拽滑动轨道
                        auto tr = m_state->sliderPopup.trackRect;
                        if (px >= tr.left - 8.0f && px <= tr.right + 8.0f && py >= tr.top - 12.0f && py <= tr.bottom + 12.0f) {
                            if (m_state->activeElement &&
                                m_state->sliderPopup.type != SliderPopupType::SelectionCornerRadius) {
                                m_state->markup.pushUndoSnapshot();
                                resetCoalescedUndo(*m_state);
                            }
                            m_state->sliderPopup.isDragging = true;
                            float pct = std::clamp((px - tr.left) / (tr.right - tr.left), 0.0f, 1.0f);
                            int val = m_state->sliderPopup.minValue + static_cast<int>(std::round(pct * (m_state->sliderPopup.maxValue - m_state->sliderPopup.minValue)));
                            if (m_state->sliderPopup.type == SliderPopupType::SelectionCornerRadius) {
                                if (m_state->beautyShell.enabled) {
                                    m_state->beautyShell.cornerRadius = static_cast<float>(val);
                                    tools3000::core::ConfigManager::instance().set<int>("/capture/beautyShellRadius", val);
                                } else {
                                    m_state->cornerRadius = static_cast<float>(val);
                                    tools3000::core::ConfigManager::instance().set<double>("/screenshot/cornerRadius", static_cast<double>(val));
                                }
                                prepareMarkupBase();
                            } else if (m_state->sliderPopup.type == SliderPopupType::CornerRadius) {
                                m_state->currentElementCornerRadius = static_cast<float>(val);
                            } else if (m_state->sliderPopup.type == SliderPopupType::SpotlightDim) {
                                m_state->currentSpotlightDimAlpha = static_cast<float>(std::clamp(val, 15, 85)) / 100.0f;
                                tools3000::core::ConfigManager::instance().set<int>("/capture/markup/spotlightDim", std::clamp(val, 15, 85));
                            } else if (m_state->sliderPopup.type == SliderPopupType::TextFontSize) {
                                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                                    m_state->activeElement->fontSize = static_cast<float>(val);
                                    ensureActiveTextBoundsAfterEdit(*m_state->activeElement);
                                }
                                const float curDpi = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
                                tools3000::core::ConfigManager::instance().set<double>("/capture/markup/text/fontSize", static_cast<double>(val) / curDpi);
                            } else if (m_state->sliderPopup.type == SliderPopupType::OutlineWidth) {
                                const int clampedW = std::clamp(val, 0, 12);
                                if (m_state->currentTool == MarkupTool::Arrow) {
                                    m_state->currentArrowOutlineWidth = clampedW;
                                } else if (m_state->currentTool == MarkupTool::Rectangle || m_state->currentTool == MarkupTool::Ellipse) {
                                    m_state->currentShapeBorderWidth = clampedW;
                                } else {
                                    m_state->currentOutlineWidth = clampedW;
                                    if (m_state->currentTool == MarkupTool::Text) {
                                        m_state->currentTextOutline = (clampedW > 0);
                                    }
                                }
                            } else {
                                m_state->currentStrokeWidth = val;
                            }
                            if (m_state->activeElement) {
                                if (m_state->sliderPopup.type == SliderPopupType::CornerRadius) {
                                    m_state->activeElement->cornerRadius = static_cast<float>(val);
                                } else if (m_state->sliderPopup.type == SliderPopupType::SpotlightDim) {
                                    if (m_state->activeElement->tool == MarkupTool::Spotlight) {
                                        m_state->activeElement->spotlightDimAlpha = m_state->currentSpotlightDimAlpha;
                                    }
                                } else if (m_state->sliderPopup.type == SliderPopupType::TextFontSize) {
                                    m_state->activeElement->fontSize = static_cast<float>(val);
                                    m_state->activeElement->textRenderSize = cv::Size(0, 0);
                                } else if (m_state->sliderPopup.type == SliderPopupType::OutlineWidth) {
                                    const int clampedW = std::clamp(val, 0, 12);
                                    m_state->activeElement->outlineThickness = static_cast<float>(clampedW);
                                    if (m_state->activeElement->tool == MarkupTool::Arrow) {
                                        m_state->activeElement->hasCustomOutline = (clampedW > 0);
                                        if (clampedW > 0 && m_state->activeElement->textOutlineColor.isAuto()) {
                                            m_state->activeElement->textOutlineColor = m_state->currentArrowOutlineColor;
                                        }
                                    } else {
                                        m_state->activeElement->hasCustomOutline = true;
                                        if (m_state->activeElement->tool == MarkupTool::Text) {
                                            m_state->activeElement->textOutline = (clampedW > 0);
                                            m_state->activeElement->textRenderSize = cv::Size(0, 0);
                                        }
                                    }
                                } else if (m_state->sliderPopup.type != SliderPopupType::SelectionCornerRadius) {
                                    m_state->activeElement->thickness = static_cast<float>(val);
                                    if ((m_state->activeElement->tool == MarkupTool::Rectangle ||
                                         m_state->activeElement->tool == MarkupTool::Ellipse) &&
                                        m_state->activeElement->fill && m_state->currentShapeBorderEnabled) {
                                        m_state->activeElement->hasCustomOutline = true;
                                        m_state->activeElement->outlineThickness = static_cast<float>(val);
                                    } else if (m_state->activeElement->tool == MarkupTool::Mosaic) {
                                        m_state->activeElement->mosaicBlockSize = (std::max)(4, val * 2);
                                    } else if (m_state->activeElement->tool == MarkupTool::Blur) {
                                        m_state->activeElement->mosaicBlockSize = (std::max)(5, val * 3);
                                    } else if (m_state->activeElement->tool == MarkupTool::Inpaint) {
                                        m_state->activeElement->inpaintRadius = std::clamp(val, 2, 16);
                                    } else if (m_state->activeElement->tool == MarkupTool::Watermark) {
                                        const float curDpi = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
                                        m_state->activeElement->fontSize = std::clamp(12.0f + static_cast<float>(val) * 1.5f, 12.0f, 64.0f) * curDpi;
                                    }
                                }
                                m_state->saveCurrentToToolFamily(m_state->currentTool);
                                m_renderer->markMarkupDirty();
                            }
                            m_state->toolbarLayoutValid = false;
                            m_renderer->invalidate();
                            return 0;
                        }
                        return 0;
                    } else {
                        // 检测点击是否落在当前滑块对应的触发按钮上：
                        // 1) 若 450ms 内顺手点击刚悬停展开的滑块按钮 -> 视为确认锁定保持打开（防反手闪关）
                        // 2) 若再次点击原触发按钮 -> 干净收起，不再穿透重开
                        ToolbarButton* hitBtn = hitTestToolbar(point);
                        const bool clickedSameSliderTrigger =
                            hitBtn && isHoverMenuCurrentlyOpenForButton(*m_state, *hitBtn);
                        if (clickedSameSliderTrigger &&
                            m_state->hoverMenu.active &&
                            m_state->hoverMenu.openedByHover &&
                            (GetTickCount() - m_state->hoverMenu.openedTick) <= HoverMenuTiming::kClickGuardMs) {
                            m_state->hoverMenu.openedByHover = false;
                            m_renderer->invalidate();
                            return 0;
                        }
                        m_state->sliderPopup.type = SliderPopupType::None;
                        m_state->sliderPopup.isDragging = false;
                        m_state->hoverMenu.active = false;
                        m_state->hoverMenu.openedByHover = false;
                        m_renderer->invalidate();
                        if (clickedSameSliderTrigger) {
                            return 0;
                        }
                    }
                }

                float px = static_cast<float>(point.x);
                float py = static_cast<float>(point.y);

                // 0.5 主动识别二维码多码微晶结果浮窗（点击复制/安全打开链接，默认操作后自动退出截图，按住 Ctrl 保留继续标注）
                if (m_state->qrResultPopup.visible) {
                    const auto hitQrRect = [&](const D2D1_RECT_F& rc) {
                        return rc.right > rc.left && rc.bottom > rc.top &&
                               px >= rc.left && px <= rc.right && py >= rc.top && py <= rc.bottom;
                    };
                    if (hitQrRect(m_state->qrResultPopup.panelRect)) {
                        if (hitQrRect(m_state->qrResultPopup.closeRect)) {
                            m_state->qrResultPopup.reset();
                            m_state->toolbarLayoutValid = false;
                            m_renderer->invalidate();
                            return 0;
                        }
                        const bool keepOpen = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
                        for (const auto& row : m_state->qrResultPopup.rows) {
                            if (row.isUrl && hitQrRect(row.openRect)) {
                                const std::string safeUrl = extractSafeHttpUrl(row.text);
                                if (!safeUrl.empty()) {
                                    const std::wstring wUrl = tools3000::core::WinUtils::utf8ToWstring(safeUrl);
                                    HINSTANCE execRes = ShellExecuteW(
                                        nullptr, L"open", wUrl.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
                                    if (reinterpret_cast<INT_PTR>(execRes) > 32) {
                                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                            tools3000::core::trWCstr(L"已打开二维码链接", L"Opened QR link")});
                                    } else {
                                        tools3000::core::WinUtils::copyToClipboard(wUrl, hwnd);
                                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                            tools3000::core::trWCstr(L"已复制二维码链接", L"Copied QR link")});
                                    }
                                    if (!keepOpen && m_cancelCb) {
                                        m_cancelCb();
                                    }
                                }
                                return 0;
                            }
                            if (hitQrRect(row.copyRect) || hitQrRect(row.rowRect)) {
                                tools3000::core::WinUtils::copyToClipboard(
                                    tools3000::core::WinUtils::utf8ToWstring(row.text), hwnd);
                                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                    row.isUrl
                                        ? tools3000::core::trWCstr(L"已复制二维码链接", L"Copied QR link")
                                        : tools3000::core::trWCstr(L"已复制二维码内容到剪贴板", L"Copied QR code content to clipboard")});
                                if (!keepOpen && m_cancelCb) {
                                    m_cancelCb();
                                }
                                return 0;
                            }
                        }
                        return 0; // 点击在浮窗留白区，消费事件不穿透
                    } else {
                        const ToolbarButton* hitBtn = hitTestToolbar(point);
                        const bool clickedQrTrigger = (hitBtn && hitBtn->command == ToolbarCommand::ScanQrCode);
                        m_state->qrResultPopup.reset();
                        m_state->toolbarLayoutValid = false;
                        m_renderer->invalidate();
                        if (clickedQrTrigger) {
                            return 0; // 点击工具栏二维码按钮完成 Toggle 收起，防立刻重开
                        }
                    }
                }

                // 0.5 原地精确尺寸输入模式点击路由（切换宽/高输入框，点击外部退出输入）
                if (m_state->sizeInlineEdit.active) {
                    const auto inEditR = [&](const D2D1_RECT_F& r) {
                        return r.right > r.left && px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
                    };
                    if (inEditR(m_state->sizeInlineEdit.widthBoxRect)) {
                        m_state->sizeInlineEdit.editingHeight = false;
                        m_state->sizeInlineEdit.replaceOnFirstDigit = false;
                        m_state->sizeInlineEdit.lastInputTick = GetTickCount();
                        m_renderer->invalidate();
                        return 0;
                    }
                    if (inEditR(m_state->sizeInlineEdit.heightBoxRect)) {
                        m_state->sizeInlineEdit.editingHeight = true;
                        m_state->sizeInlineEdit.replaceOnFirstDigit = false;
                        m_state->sizeInlineEdit.lastInputTick = GetTickCount();
                        m_renderer->invalidate();
                        return 0;
                    }
                    if (inEditR(m_state->sizeHudRect)) {
                        return 0;
                    }
                    cancelSizeInlineEdit();
                }

                // 1. 严格按渲染 Z 序自顶向下检测已展开弹出层（尺寸菜单 / 下拉菜单 / 样式子菜单），优先级高于底层 HUD 与二维码胶囊
                if (m_state->isSizeMenuOpen) {
                    auto mr = m_state->sizeMenuRect;
                    if (px >= mr.left && px <= mr.right && py >= mr.top && py <= mr.bottom) {
                        const float scale = std::clamp(m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f, 1.0f, 5.0f);
                        const auto lay = computeSizeMenuLayoutFromRect(mr, scale);
                        const auto inR = [&](const D2D1_RECT_F& r) {
                            return px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
                        };

                        if (inR(lay.segmentTrackRect)) {
                            const float segMidX = (lay.segmentTrackRect.left + lay.segmentTrackRect.right) * 0.5f;
                            m_state->sizeUnit = (px <= segMidX)
                                ? CaptureState::SizeUnit::Pixel
                                : CaptureState::SizeUnit::DeviceIndependentPixel;
                            tools3000::core::ConfigManager::instance().set<std::string>(
                                "/capture/sizeUnit",
                                m_state->sizeUnit == CaptureState::SizeUnit::DeviceIndependentPixel ? "dp" : "px");
                        } else if (inR(lay.positionRowRect)) {
                            m_state->showPositionInHud = !m_state->showPositionInHud;
                            tools3000::core::ConfigManager::instance().set<bool>(
                                "/capture/showSizePosition", m_state->showPositionInHud);
                        } else if (inR(lay.unitRowRect)) {
                            m_state->showUnitInHud = !m_state->showUnitInHud;
                            tools3000::core::ConfigManager::instance().set<bool>(
                                "/capture/showSizeUnit", m_state->showUnitInHud);
                        } else if (inR(lay.customSizeRowRect)) {
                            beginSizeInlineEdit(hwnd);
                            return 0;
                        } else {
                            for (size_t i = 0; i < CaptureSelectionGeometry::kCommonSizePresets.size(); ++i) {
                                if (inR(lay.presetChipRects[i])) {
                                    const auto& preset = CaptureSelectionGeometry::kCommonSizePresets[i];
                                    applyExactSelectionDimensions(hwnd, preset.width, preset.height);
                                    return 0;
                                }
                            }
                        }
                        m_renderer->invalidate();
                        return 0;
                    } else {
                        auto hr = m_state->sizeHudRect;
                        m_state->isSizeMenuOpen = false;
                        m_renderer->invalidate();
                        // 若点击的就是尺寸胶囊自身，则已完成 Toggle 收起，直接返回
                        if (px >= hr.left && px <= hr.right && py >= hr.top && py <= hr.bottom) {
                            return 0;
                        }
                    }
                }

                if (m_state->toolbarCustomizer.visible && handleToolbarPanelClick(point, false)) return 0;

                // 1.1 方案二独立属性微面板（边框 / 填充 / 字色 / 描边 / 外框 / 背景填充 / 形态与笔刷 / 橡皮擦）点击路由
                if (m_state->stylePopover.type != StylePopoverType::None) {
                    const int hitIdx = hitTestStylePopover(*m_state, px, py);
                    if (hitIdx >= 0) {
                        if (m_state->stylePopover.hitItems[hitIdx].kind == StylePopoverHitKind::SliderTrack) {
                            m_state->stylePopover.isDraggingSlider = true;
                            if (m_state->stylePopover.type == StylePopoverType::EffectBrushStyle &&
                                m_state->activeElement &&
                                (m_state->activeElement->tool == MarkupTool::Mosaic ||
                                 m_state->activeElement->tool == MarkupTool::Blur ||
                                 m_state->activeElement->tool == MarkupTool::Inpaint)) {
                                m_state->markup.pushUndoSnapshot();
                            }
                            bool markupDirty = false;
                            if (applyStylePopoverSliderAtX(*m_state, px, markupDirty) && markupDirty) {
                                m_renderer->markMarkupDirty();
                            }
                            m_renderer->invalidate();
                            return 0;
                        }
                        bool markupDirty = false;
                        const auto res = applyStylePopoverItem(*m_state, hitIdx, markupDirty);
                        if (res == StylePopoverCommitResult::RequestCustomColor) {
                            ToolbarButton customBtn{};
                            customBtn.command = ToolbarCommand::ChooseCustomColor;
                            customBtn.tool = m_state->currentTool;
                            customBtn.rect = m_state->stylePopover.popupRect;
                            executeToolbarCommand(customBtn);
                            m_renderer->invalidate();
                            return 0;
                        }
                        if (markupDirty) {
                            m_renderer->markMarkupDirty();
                        }
                        m_renderer->invalidate();
                        return 0;
                    }
                    const auto popRc = m_state->stylePopover.popupRect;
                    if (popRc.right > popRc.left && px >= popRc.left && px <= popRc.right &&
                        py >= popRc.top && py <= popRc.bottom) {
                        return 0; // 面板内边距点击不穿透底层
                    }
                    const auto anchorRc = m_state->stylePopover.anchorButtonRect;
                    const bool clickedSameAnchor =
                        anchorRc.right > anchorRc.left &&
                        px >= anchorRc.left && px <= anchorRc.right &&
                        py >= anchorRc.top && py <= anchorRc.bottom;
                    if (clickedSameAnchor &&
                        m_state->stylePopover.openedByHover &&
                        (GetTickCount() - m_state->stylePopover.openedTick) <= HoverMenuTiming::kClickGuardMs) {
                        // 悬停刚打开时的顺手点击：确认保持打开，避免反手闪关
                        m_state->stylePopover.openedByHover = false;
                        m_state->hoverMenu.openedByHover = false;
                        m_renderer->invalidate();
                        return 0;
                    }
                    closeStylePopover(*m_state);
                    m_state->hoverMenu.active = false;
                    m_state->hoverMenu.openedByHover = false;
                    m_renderer->invalidate();
                    if (clickedSameAnchor) {
                        return 0;
                    }
                }

                // 1.2 微晶下拉菜单（聚光灯/几何图形、序号样式、美化外壳、录屏设置及二级级联菜单）点击与面板内边距防穿透
                if (m_state->dropdownMenu.type != DropdownType::None) {
                    auto handlePostDropdownCommit = [&]() {
                        if (m_state->recordSetup.requestOpenMoreSettings) {
                            m_state->recordSetup.requestOpenMoreSettings = false;
                            tools3000::capture::closeDropdownMenu(*m_state, false);
                            if (m_cancelCb) m_cancelCb();
                            tools3000::core::MainThreadDispatcher::instance().post([]() {
                                tools3000::core::MessageBridge::instance().invokeHandler(
                                    "tray.action", {{"action", "openSettings"}, {"page", "capture"}});
                            });
                            return;
                        }
                        if (m_state->recordSetup.requestReselectRegion) {
                            m_state->recordSetup.requestReselectRegion = false;
                            tools3000::capture::closeDropdownMenu(*m_state, false);
                            m_state->state = OverlayState::Selecting;
                            m_state->dragStart = {0, 0};
                            m_state->dragEnd = {0, 0};
                            m_state->toolbarLayoutValid = false;
                            syncShortcutHintContext();
                            m_renderer->invalidate();
                            return;
                        }
                        m_renderer->invalidate();
                    };

                    if (m_state->dropdownMenu.activeParentIndex >= 0 &&
                        m_state->dropdownMenu.activeParentIndex < static_cast<int>(m_state->dropdownMenu.items.size())) {
                        const auto& parent = m_state->dropdownMenu.items[m_state->dropdownMenu.activeParentIndex];
                        if (parent.hasChildMenu && !parent.childItems.empty()) {
                            for (const auto& cItem : parent.childItems) {
                                if (px >= cItem.rect.left && px <= cItem.rect.right &&
                                    py >= cItem.rect.top && py <= cItem.rect.bottom) {
                                    commitDropdownSelection(m_state->dropdownMenu.type, cItem.id);
                                    handlePostDropdownCommit();
                                    return 0;
                                }
                            }
                            const auto cmRect = m_state->dropdownMenu.childMenuRect;
                            if (cmRect.right > cmRect.left &&
                                px >= cmRect.left && px <= cmRect.right &&
                                py >= cmRect.top && py <= cmRect.bottom) {
                                return 0;
                            }
                        }
                    }

                    int hitItem = -1;
                    for (int i = 0; i < static_cast<int>(m_state->dropdownMenu.items.size()); ++i) {
                        const auto& item = m_state->dropdownMenu.items[i];
                        if (item.rect.right > item.rect.left &&
                            px >= item.rect.left && px <= item.rect.right &&
                            py >= item.rect.top && py <= item.rect.bottom) {
                            hitItem = i;
                            break;
                        }
                    }
                    if (hitItem >= 0) {
                        const auto& item = m_state->dropdownMenu.items[hitItem];
                        if (item.isSeparator) {
                            return 0;
                        }
                        if (item.hasChildMenu) {
                            m_state->dropdownMenu.activeParentIndex = hitItem;
                            m_state->dropdownMenu.hoveredIndex = hitItem;
                            m_state->dropdownMenu.hoveredChildIndex = -1;
                            m_renderer->invalidate();
                            return 0;
                        }
                        commitDropdownSelection(m_state->dropdownMenu.type, item.id);
                        handlePostDropdownCommit();
                        return 0;
                    }
                    const auto dmRect = m_state->dropdownMenu.menuRect;
                    if (dmRect.right > dmRect.left && px >= dmRect.left && px <= dmRect.right &&
                        py >= dmRect.top && py <= dmRect.bottom) {
                        return 0; // 点击在下拉面板内边距中，消费事件防止穿透底层控件
                    }
                    const auto anchorRc = m_state->dropdownMenu.anchorButtonRect;
                    const bool clickedAnchor = anchorRc.right > anchorRc.left &&
                        px >= anchorRc.left && px <= anchorRc.right &&
                        py >= anchorRc.top && py <= anchorRc.bottom;
                    if (clickedAnchor &&
                        m_state->hoverMenu.openedByHover &&
                        (GetTickCount() - m_state->hoverMenu.openedTick) <= HoverMenuTiming::kClickGuardMs) {
                        m_state->hoverMenu.openedByHover = false;
                        m_renderer->invalidate();
                        return 0;
                    }
                    tools3000::capture::closeDropdownMenu(*m_state, true);
                    m_state->hoverMenu.active = false;
                    m_state->hoverMenu.openedByHover = false;
                    m_renderer->invalidate();
                    if (clickedAnchor) {
                        return 0; // 点击原触发按钮完成 Toggle 收起，避免立刻重开或误切换工具
                    }
                }

                // 1.3 线型 / 箭头样式子菜单点击与外部自动收起（Press-then-Release）
                SubmenuType dismissedSubmenu = SubmenuType::None;
                if (m_state->openSubmenu != SubmenuType::None) {
                    for (size_t si = 0; si < m_state->submenuButtons.size(); ++si) {
                        const auto& sbtn = m_state->submenuButtons[si];
                        if (px >= sbtn.rect.left && px <= sbtn.rect.right &&
                            py >= sbtn.rect.top && py <= sbtn.rect.bottom) {
                            beginToolbarButtonPress(hwnd, sbtn, static_cast<int>(si), /*isSubmenu=*/true, false);
                            return 0;
                        }
                    }
                    const auto smRect = m_state->openSubmenuRect;
                    if (smRect.right > smRect.left && px >= smRect.left && px <= smRect.right &&
                        py >= smRect.top && py <= smRect.bottom) {
                        return 0;
                    }
                    const auto hmTrig = m_state->hoverMenu.triggerRect;
                    if (hmTrig.right > hmTrig.left &&
                        px >= hmTrig.left && px <= hmTrig.right &&
                        py >= hmTrig.top && py <= hmTrig.bottom &&
                        m_state->hoverMenu.openedByHover &&
                        (GetTickCount() - m_state->hoverMenu.openedTick) <= HoverMenuTiming::kClickGuardMs) {
                        m_state->hoverMenu.openedByHover = false;
                        m_renderer->invalidate();
                        return 0;
                    }
                    dismissedSubmenu = m_state->openSubmenu;
                    m_state->openSubmenu = SubmenuType::None;
                    m_state->hoverMenu.active = false;
                    m_state->hoverMenu.openedByHover = false;
                    m_renderer->invalidate();
                }

                // 2. 检测工具栏手柄与工具栏按钮（高于尺寸胶囊与二维码胶囊，防止拖拽后的工具栏被底层胶囊抢走点击）
                HitArea selHit = HitArea::None;
                rebuildToolbarButtons(currentSelectionRect());
                if (m_state->toolbarGripRect.right > m_state->toolbarGripRect.left &&
                    px >= m_state->toolbarGripRect.left && px <= m_state->toolbarGripRect.right &&
                    py >= m_state->toolbarGripRect.top && py <= m_state->toolbarGripRect.bottom) {
                    closeAllCapturePopups(*m_state, true);
                    m_state->isDraggingToolbar = true;
                    m_state->toolbarDragOffset = D2D1::Point2F(
                        px - m_state->primaryToolbarRect.left,
                        py - m_state->primaryToolbarRect.top);
                    updateHoverCursor(point);
                    m_renderer->invalidate();
                    return 0;
                }
                if (tryBeginInlineToolbarDrag(*m_state, point)) { closeAllCapturePopups(*m_state, true); m_renderer->invalidate(); return 0; }
                if (auto* button = hitTestToolbar(point)) {
                    if (dismissedSubmenu != SubmenuType::None) {
                        const bool sameSubmenuTrigger =
                            (dismissedSubmenu == SubmenuType::LineStyle && button->command == ToolbarCommand::ToggleLineStyleDropdown) ||
                            (dismissedSubmenu == SubmenuType::ArrowStyle && button->command == ToolbarCommand::ToggleArrowStyleDropdown) ||
                            (dismissedSubmenu == SubmenuType::StartCapStyle && button->command == ToolbarCommand::ToggleStartCapDropdown) ||
                            (dismissedSubmenu == SubmenuType::EndCapStyle && button->command == ToolbarCommand::ToggleEndCapDropdown);
                        if (sameSubmenuTrigger) {
                            m_renderer->invalidate();
                            return 0;
                        }
                    }
                    // 主工具栏形状组按钮（第 1 个）：已激活形状/聚光灯时点击右下角小箭头区，松手后弹出「几何图形 / 聚光灯」切换菜单
                    bool openShapeDropdown = false;
                    if (!button->isSecondary && !m_state->toolbarButtons.empty() &&
                        button == &m_state->toolbarButtons[0] && button->hasDropdown &&
                        m_state->mode == OverlayMode::Screenshot) {
                        const float curScale = (m_state->toolbarLayoutScale > 0.1f) ? m_state->toolbarLayoutScale : (m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f);
                        const bool isShapeOrSpotActive = m_state->isMarkupToolActive &&
                            (m_state->currentTool == MarkupTool::Rectangle ||
                             m_state->currentTool == MarkupTool::Ellipse ||
                             m_state->currentTool == MarkupTool::Line ||
                             m_state->currentTool == MarkupTool::Spotlight);
                        openShapeDropdown = isShapeOrSpotActive && px >= button->rect.right - 11.0f * curScale;
                    }
                    beginToolbarButtonPress(hwnd, *button, -1, /*isSubmenu=*/false, openShapeDropdown);
                    return 0;
                }

                // 若点击落在悬浮工具栏玻璃底板的按钮间隙内，直接消费事件，防止穿透到底层画布误画标注或挪动选区
                auto inToolbarPanel = [&](const D2D1_RECT_F& rc) {
                    return rc.right > rc.left && px >= rc.left && px <= rc.right && py >= rc.top && py <= rc.bottom;
                };
                if (inToolbarPanel(m_state->primaryToolbarRect) ||
                    inToolbarPanel(m_state->secondaryToolbarRect) ||
                    inToolbarPanel(m_state->selectionSideRect)) {
                    return 0;
                }

                // 2.3. 长图精修工作台专属导航舱（顶部首尾速跳/重置/缩放胶囊 + 右侧全景 Minimap + Space 临时抓手）
                if (m_state->isLongImageMode()) {
                    const float curScale = std::clamp(m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f, 1.0f, 5.0f);
                    if (inToolbarPanel(m_state->longCanvas.topHeaderRect)) {
                        closeAllCapturePopups(*m_state, true);
                        if (inToolbarPanel(m_state->longCanvas.btnJumpTopRect)) {
                            const float topDocRow = static_cast<float>(std::min(m_state->dragStart.y, m_state->dragEnd.y));
                            m_state->scrollLongCanvasToDocRow(topDocRow, 0.12f);
                            m_state->toolbarLayoutValid = false;
                            m_renderer->invalidate();
                        } else if (inToolbarPanel(m_state->longCanvas.btnJumpBottomRect)) {
                            const float botDocRow = static_cast<float>(std::max(m_state->dragStart.y, m_state->dragEnd.y));
                            m_state->scrollLongCanvasToDocRow(botDocRow, 0.82f);
                            m_state->toolbarLayoutValid = false;
                            m_renderer->invalidate();
                        } else if (inToolbarPanel(m_state->longCanvas.btnResetCropRect)) {
                            m_state->dragStart = {0, 0};
                            m_state->dragEnd = {m_state->longCanvas.docWidth, m_state->longCanvas.docHeight};
                            prepareMarkupBase();
                            const bool zh = tools3000::core::isUiLanguageChinese();
                            m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已无损恢复完整长图", L"Restored full long image");
                            m_state->loupeToastUntil = GetTickCount() + 1400;
                            SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                            m_state->toolbarLayoutValid = false;
                            m_renderer->invalidate();
                        } else if (inToolbarPanel(m_state->longCanvas.btnZoomToggleRect)) {
                            const auto& stg = m_state->longCanvas.stageRect;
                            const auto centerDoc = m_state->screenToDoc(
                                (stg.left + stg.right) * 0.5f,
                                (stg.top + stg.bottom) * 0.5f);
                            const float fitZ = std::clamp(m_state->longCanvas.fitZoom, 0.15f, 4.0f);
                            if (std::abs(m_state->longCanvas.zoom - 1.0f) > 0.03f) {
                                m_state->longCanvas.zoom = 1.0f;
                            } else {
                                m_state->longCanvas.zoom = (std::abs(fitZ - 1.0f) > 0.03f) ? fitZ : 0.75f;
                            }
                            m_state->longCanvas.scrollX = 0.0f;
                            m_state->scrollLongCanvasToDocRow(centerDoc.y, 0.5f);
                            m_state->toolbarLayoutValid = false;
                            m_renderer->invalidate();
                        }
                        updateHoverCursor(point);
                        return 0;
                    }

                    if (inToolbarPanel(m_state->longCanvas.minimapPanelRect)) {
                        closeAllCapturePopups(*m_state, true);
                        const auto& mmImg = m_state->longCanvas.minimapImageRect;
                        const int curTop = std::min(m_state->dragStart.y, m_state->dragEnd.y);
                        const int curBot = std::max(m_state->dragStart.y, m_state->dragEnd.y);
                        const float mmTopY = ScrollCaptureEditorOverlay::mapImageRowToMinimapY(
                            curTop, mmImg, m_state->longCanvas.docHeight);
                        const float mmBotY = ScrollCaptureEditorOverlay::mapImageRowToMinimapY(
                            curBot, mmImg, m_state->longCanvas.docHeight);
                        const float hitBand = 9.5f * curScale;

                        if (px >= mmImg.left - 10.0f * curScale && px <= mmImg.right + 10.0f * curScale &&
                            std::abs(py - mmTopY) <= hitBand) {
                            m_state->longCanvas.dragMode = CaptureState::LongCanvasDragMode::MinimapCropTop;
                        } else if (px >= mmImg.left - 10.0f * curScale && px <= mmImg.right + 10.0f * curScale &&
                                   std::abs(py - mmBotY) <= hitBand) {
                            m_state->longCanvas.dragMode = CaptureState::LongCanvasDragMode::MinimapCropBottom;
                        } else {
                            m_state->longCanvas.dragMode = CaptureState::LongCanvasDragMode::MinimapViewport;
                            const int targetRow = ScrollCaptureEditorOverlay::mapMinimapYToImageRow(
                                py, mmImg, m_state->longCanvas.docHeight);
                            m_state->scrollLongCanvasToDocRow(static_cast<float>(targetRow), 0.5f);
                            m_state->toolbarLayoutValid = false;
                            m_renderer->invalidate();
                        }
                        updateHoverCursor(point);
                        return 0;
                    }

                    if (((GetKeyState(VK_SPACE) & 0x8000) != 0) && inToolbarPanel(m_state->longCanvas.stageRect)) {
                        m_state->longCanvas.dragMode = CaptureState::LongCanvasDragMode::PanCanvas;
                        m_state->longCanvas.panLastCursor = point;
                        updateHoverCursor(point);
                        return 0;
                    }
                }

                // 2.4. 检测是否点击尺寸胶囊（HUD）：命中比例锁定微晶徽章时一键解锁回自由模式，否则展开尺寸菜单
                auto hr = m_state->sizeHudRect;
                if (px >= hr.left && px <= hr.right && py >= hr.top && py <= hr.bottom) {
                    const auto& ar = m_state->sizeHudAspectBadgeRect;
                    if (m_state->aspectRatio != AspectRatioPreset::Free &&
                        ar.right > ar.left && ar.bottom > ar.top &&
                        px >= ar.left && px <= ar.right && py >= ar.top && py <= ar.bottom) {
                        m_state->aspectRatio = AspectRatioPreset::Free;
                        m_state->sizeHudAspectBadgeRect = D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);
                        closeAllCapturePopups(*m_state, true);
                        m_state->toolbarLayoutValid = false;
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            tools3000::core::trWCstr(L"已解除比例锁定（自由模式）", L"Aspect ratio unlocked (Free)")});
                        m_renderer->invalidate();
                        return 0;
                    }
                    const bool willOpen = !m_state->isSizeMenuOpen;
                    closeAllCapturePopups(*m_state, true);
                    m_state->isSizeMenuOpen = willOpen;
                    m_renderer->invalidate();
                    return 0;
                }

                // 2.5. 检测是否点击二维码胶囊 Chip（支持多码切换 / 一键打开安全 URL / 一键复制内容；
                //      默认执行复制或打开后自动关闭截图覆盖层，按住 Ctrl 点击可保留截图框继续标注/贴图）
                if (!m_state->detectedQrText.empty() && m_state->qrChipRect.right > m_state->qrChipRect.left) {
                    const auto hitRect = [&](const D2D1_RECT_F& rc) {
                        return rc.right > rc.left && rc.bottom > rc.top &&
                               px >= rc.left && px <= rc.right && py >= rc.top && py <= rc.bottom;
                    };
                    if (hitRect(m_state->qrChipRect)) {
                        const bool keepOpen = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
                        if (m_state->detectedQrItems.size() > 1 && hitRect(m_state->qrChipCycleRect)) {
                            m_state->activeQrIndex = (m_state->activeQrIndex + 1) % m_state->detectedQrItems.size();
                            m_state->detectedQrText = m_state->detectedQrItems[m_state->activeQrIndex];
                            m_state->detectedQrIsUrl = !extractSafeHttpUrl(m_state->detectedQrText).empty();
                            m_renderer->invalidate();
                            return 0;
                        }
                        if (m_state->detectedQrIsUrl && hitRect(m_state->qrChipOpenRect)) {
                            const std::string safeUrl = extractSafeHttpUrl(m_state->detectedQrText);
                            if (!safeUrl.empty()) {
                                const std::wstring wUrl = tools3000::core::WinUtils::utf8ToWstring(safeUrl);
                                HINSTANCE execRes = ShellExecuteW(nullptr, L"open", wUrl.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
                                if (reinterpret_cast<INT_PTR>(execRes) > 32) {
                                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                        tools3000::core::trWCstr(L"已打开二维码链接", L"Opened QR link")});
                                } else {
                                    tools3000::core::WinUtils::copyToClipboard(wUrl, hwnd);
                                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                        tools3000::core::trWCstr(L"已复制二维码链接", L"Copied QR link")});
                                }
                                if (!keepOpen && m_cancelCb) {
                                    m_cancelCb();
                                }
                            }
                            return 0;
                        }
                        tools3000::core::WinUtils::copyToClipboard(
                            tools3000::core::WinUtils::utf8ToWstring(m_state->detectedQrText), hwnd);
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            m_state->detectedQrIsUrl
                                ? tools3000::core::trWCstr(L"已复制二维码链接", L"Copied QR link")
                                : tools3000::core::trWCstr(L"已复制二维码内容到剪贴板", L"Copied QR code content to clipboard")});
                        if (!keepOpen && m_cancelCb) {
                            m_cancelCb();
                        }
                        return 0;
                    }
                }

                const bool inSelection = isPointInSelection(point);
                cv::Point local = inSelection ? toMarkupPoint(point) : cv::Point{0, 0};
                const float markupHandleScale = m_state->resolveMarkupHandleScale();

                // 3. 选区控制点/外框拉伸手柄检测 (优先级高于画布标注元素，彻底解决正在编辑文本时外框手柄被文本框抢占的严重缺陷；
                //    若光标正直接命中当前激活矩形标注的内角圆角手柄，则将同位圆角优先权让位给激活图元)
                int cornerIdx = -1;
                selHit = hitTestSelectionBox(point, &cornerIdx);
                if (selHit == HitArea::CornerRadius &&
                    m_state->activeElement && m_state->activeElement->isActive &&
                    m_state->activeElement->supportsCornerRadiusHandles()) {
                    const auto selRectForCorner = currentSelectionRect();
                    const auto rawDocForCorner = m_state->screenToDoc(px, py);
                    const cv::Point rawLocalForCorner(
                        static_cast<int>(std::lround(rawDocForCorner.x - selRectForCorner.left)),
                        static_cast<int>(std::lround(rawDocForCorner.y - selRectForCorner.top)));
                    const cv::Point cornerTestLocal = inSelection ? local : rawLocalForCorner;
                    if (m_state->activeElement->hitTestEx(cornerTestLocal, 5, markupHandleScale) == HitArea::CornerRadius) {
                        selHit = HitArea::None;
                    }
                }

                if (selHit == HitArea::CornerRadius || (selHit != HitArea::None && selHit != HitArea::Body)) {
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->isEditing) {
                        m_state->activeElement->isEditing = false;
                        if (m_state->activeElement->text.empty()) {
                            m_state->markup.removeElement(m_state->activeElement->id);
                            m_state->activeElement = nullptr;
                        }
                        m_renderer->markMarkupDirty();
                        syncShortcutHintContext();
                    }
                    if (selHit == HitArea::CornerRadius) {
                        m_state->isAdjustingCornerRadius = true;
                        m_state->cornerDragStartRadius = m_state->effectiveCornerRadius();
                        m_state->cornerDragStartPos = point;
                        m_state->cornerDragIndex = (cornerIdx >= 0) ? cornerIdx : 0;
                        updateHoverCursor(point);
                        return 0;
                    }
                    m_state->isAdjustingSelection = true;
                    m_state->selAdjustHandle = selHit;
                    m_state->selAdjustLast = point;
                    m_state->selAdjustStartRect = {
                        std::min(m_state->dragStart.x, m_state->dragEnd.x),
                        std::min(m_state->dragStart.y, m_state->dragEnd.y),
                        std::max(m_state->dragStart.x, m_state->dragEnd.x),
                        std::max(m_state->dragStart.y, m_state->dragEnd.y)
                    };
                    m_state->selAdjustStartDocPt = m_state->screenToDoc(px, py);
                    m_state->hasSelAdjustStart = true;
                    m_state->longCanvas.lastSelAdjustDocPt = m_state->selAdjustStartDocPt;
                    updateHoverCursor(point);
                    return 0;
                }

                // 录屏选区模式下：选区边框带 (HitArea::Body) 用于整体移动录屏选区
                if (m_state->mode == OverlayMode::RecordRegion && selHit == HitArea::Body) {
                    m_state->isAdjustingSelection = true;
                    m_state->selAdjustHandle = HitArea::Body;
                    m_state->selAdjustLast = point;
                    m_state->selAdjustStartRect = {
                        std::min(m_state->dragStart.x, m_state->dragEnd.x),
                        std::min(m_state->dragStart.y, m_state->dragEnd.y),
                        std::max(m_state->dragStart.x, m_state->dragEnd.x),
                        std::max(m_state->dragStart.y, m_state->dragEnd.y)
                    };
                    m_state->selAdjustStartDocPt = m_state->screenToDoc(px, py);
                    m_state->hasSelAdjustStart = true;
                    m_state->longCanvas.lastSelAdjustDocPt = m_state->selAdjustStartDocPt;
                    updateHoverCursor(point);
                    return 0;
                }

                if (!inSelection && selHit == HitArea::Body) {
                    if (m_state->isDrawingMultiPointLine) {
                        finalizeMultiPointLine(true);
                    }
                    m_state->isAdjustingSelection = true;
                    m_state->selAdjustHandle = HitArea::Body;
                    m_state->selAdjustLast = point;
                    m_state->selAdjustStartRect = {
                        std::min(m_state->dragStart.x, m_state->dragEnd.x),
                        std::min(m_state->dragStart.y, m_state->dragEnd.y),
                        std::max(m_state->dragStart.x, m_state->dragEnd.x),
                        std::max(m_state->dragStart.y, m_state->dragEnd.y)
                    };
                    m_state->selAdjustStartDocPt = m_state->screenToDoc(px, py);
                    m_state->hasSelAdjustStart = true;
                    m_state->longCanvas.lastSelAdjustDocPt = m_state->selAdjustStartDocPt;
                    updateHoverCursor(point);
                    return 0;
                }

                // 3.5 多点连线创作态优先消费左键落点（不被画布既有标注图元拦截抢焦）
                if (m_state->isDrawingMultiPointLine) {
                    if (!inSelection) {
                        finalizeMultiPointLine(m_state->multiPointDocVertices.size() >= 2);
                        updateHoverCursor(point);
                        return 0;
                    }
                    const POINT rawDocPt = m_state->screenToDocPoint(point);
                    const bool shiftHeld = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
                    if (MultiPointLinePolicy::appendVertexOrCloseLoop(*m_state, rawDocPt, shiftHeld)) {
                        finalizeMultiPointLine(true);
                        updateHoverCursor(point);
                        return 0;
                    }
                    m_renderer->invalidate();
                    updateHoverCursor(point);
                    return 0;
                }

                // 4. 检测当前处于激活态的标注元素（包括棒棒糖旋转柄、矩形内角圆角把手、8 方向拉伸手柄与文本框）
                if (m_state->activeElement && m_state->activeElement->isActive) {
                    const auto selRectF = currentSelectionRect();
                    const auto rawDocPt = m_state->screenToDoc(px, py);
                    const cv::Point rawLocal(
                        static_cast<int>(std::lround(rawDocPt.x - selRectF.left)),
                        static_cast<int>(std::lround(rawDocPt.y - selRectF.top)));
                    const cv::Point testLocal = inSelection ? local : rawLocal;
                    HitArea activeElemHit = m_state->activeElement->hitTestEx(testLocal, 5, markupHandleScale);
                    if (!inSelection && (activeElemHit == HitArea::Body || activeElemHit == HitArea::TextMoveBorder)) {
                        activeElemHit = HitArea::None;
                    }
                    if (activeElemHit != HitArea::None) {
                        if (m_state->activeElement->tool == MarkupTool::Text) {
                            const bool altDown = (GetKeyState(VK_MENU) & 0x8000) != 0;
                            if (m_state->activeElement->isEditing && activeElemHit == HitArea::Body && !altDown &&
                                !m_state->activeElement->isCurvedText) {
                                // 编辑态下点击普通文字内容区：定位字符级光标，开启按住左键拖拽划词选中（绝不拖走整个文本框）
                                const std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(m_state->activeElement->text);
                                const float maxContentW = syncTextElementWrapWidth(*m_state->activeElement);
                                const auto typo = CaptureTextEditor::makeTypographySpec(
                                    m_state->activeElement->fontFamily, m_state->activeElement->fontBold,
                                    m_state->activeElement->fontItalic, m_state->activeElement->fontUnderline,
                                    static_cast<int>(m_state->activeElement->textAlign),
                                    m_state->activeElement->textMaxWidth, m_state->activeElement->hasCustomTextWidth,
                                    m_state->activeElement->fontSize);
                                const auto layout = CaptureTextEditor::buildLayout(
                                    wstr, m_state->activeElement->fontSize, maxContentW, typo);
                                const cv::Point2f relPt = computeTextLocalRel(*m_state->activeElement, testLocal);
                                const size_t hitIdx = CaptureTextEditor::hitTestCaretIndex(layout, wstr, relPt.x, relPt.y);
                                const bool shiftDown = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
                                m_state->activeElement->textCaret = hitIdx;
                                if (!shiftDown) {
                                    m_state->activeElement->textSelAnchor = hitIdx;
                                }
                                m_state->activeElement->textLastCaretTick = GetTickCount();
                                m_state->textPreferredCaretX = -1.0f;
                                m_state->isSelectingText = true;
                                m_state->isManipulating = false;
                                m_state->hasManipulateStartElement = false;
                                m_state->lastMousePos = point;
                                SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                                syncImeCompositionWindow(hwnd);
                                m_renderer->markMarkupDirty();
                                m_renderer->invalidate();
                                updateHoverCursor(point);
                                return 0;
                            }
                            if (activeElemHit == HitArea::TextMoveBorder ||
                                (m_state->activeElement->isEditing && activeElemHit == HitArea::Body &&
                                 (altDown || m_state->activeElement->isCurvedText))) {
                                // 点击外围聚焦虚线框环带（或按住 Alt 拖内部）：保持编辑态并平移整个文本框
                                m_state->isSelectingText = false;
                                m_state->manipulateStartSnapshot = m_state->markup.captureSnapshot();
                                m_state->hasManipulateSnapshot = true;
                                m_state->manipulateStartElement = *m_state->activeElement;
                                m_state->manipulateStartDocPt = m_state->screenToDoc(px, py);
                                m_state->hasManipulateStartElement = true;
                                resetCoalescedUndo(*m_state);
                                m_state->dragHandle = HitArea::TextMoveBorder;
                                m_state->isManipulating = true;
                                m_state->lastMousePos = point;
                                m_state->longCanvas.lastManipulateDocPt = m_state->manipulateStartDocPt;
                                m_renderer->beginElementDragSprite(*m_state, m_state->activeElement->id);
                                m_renderer->invalidate();
                                updateHoverCursor(point);
                                return 0;
                            }
                            if (!m_state->activeElement->isEditing && activeElemHit == HitArea::Body) {
                                m_state->isSelectingText = false;
                                m_state->manipulateStartSnapshot = m_state->markup.captureSnapshot();
                                m_state->hasManipulateSnapshot = true;
                                m_state->manipulateStartElement = *m_state->activeElement;
                                m_state->manipulateStartDocPt = m_state->screenToDoc(px, py);
                                m_state->hasManipulateStartElement = true;
                                resetCoalescedUndo(*m_state);
                                m_state->textManipulateStart = point;
                                m_state->dragHandle = HitArea::None;
                                m_state->isManipulating = true;
                                m_state->lastMousePos = point;
                                m_state->longCanvas.lastManipulateDocPt = m_state->manipulateStartDocPt;
                                m_renderer->beginElementDragSprite(*m_state, m_state->activeElement->id);
                                m_renderer->invalidate();
                                updateHoverCursor(point);
                                return 0;
                            }
                            m_state->isSelectingText = false;
                        }

                        if (activeElemHit == HitArea::Rotate && m_state->activeElement->supportsRotation()) {
                            const cv::Rect bbox = m_state->activeElement->getBoundingBox();
                            m_state->rotateCenterMarkupPt = transform2d::rectCenter(bbox);
                            m_state->rotateStartElementDeg = m_state->activeElement->rotationDeg;
                            m_state->rotateStartPointerDeg = transform2d::radToDeg(std::atan2(
                                static_cast<float>(rawLocal.y) - m_state->rotateCenterMarkupPt.y,
                                static_cast<float>(rawLocal.x) - m_state->rotateCenterMarkupPt.x));
                            m_state->rotateImageSnapAngles = transform2d::detectLocalImageDominantAngles(
                                m_state->markup.getBaseImage(), bbox);
                        }

                        if (activeElemHit == HitArea::CornerRadius) {
                            m_state->cornerDragStartPos = point;
                            m_state->cornerDragStartRadius = m_state->activeElement->cornerRadius;
                            const cv::Rect rectBox = m_state->activeElement->getBoundingBox();
                            const cv::Point2f testPtF = transform2d::isRotated(m_state->activeElement->rotationDeg)
                                ? transform2d::worldToLocal(
                                      cv::Point2f(static_cast<float>(testLocal.x), static_cast<float>(testLocal.y)),
                                      transform2d::rectCenter(rectBox), m_state->activeElement->rotationDeg)
                                : cv::Point2f(static_cast<float>(testLocal.x), static_cast<float>(testLocal.y));
                            const int hitIdx = CornerRadiusHelper::hitTestHandlesForPixelRadius(
                                static_cast<float>(rectBox.x), static_cast<float>(rectBox.y),
                                static_cast<float>(rectBox.x + rectBox.width), static_cast<float>(rectBox.y + rectBox.height),
                                m_state->activeElement->cornerRadius,
                                testPtF.x, testPtF.y,
                                markupHandleScale,
                                CornerRadiusHelper::kDirectHoverRadiusLogical * markupHandleScale,
                                false);
                            m_state->cornerDragIndex = (hitIdx >= 0) ? hitIdx : 0;
                        }

                        LOG_DEBUG("CaptureInput: active element handle selected hitArea={}, tool={}",
                                  static_cast<int>(activeElemHit), static_cast<int>(m_state->activeElement->tool));
                        m_state->manipulateStartSnapshot = m_state->markup.captureSnapshot();
                        m_state->hasManipulateSnapshot = true;
                        m_state->manipulateStartElement = *m_state->activeElement;
                        m_state->manipulateStartDocPt = m_state->screenToDoc(px, py);
                        m_state->hasManipulateStartElement = true;
                        resetCoalescedUndo(*m_state);
                        m_state->dragHandle = (activeElemHit == HitArea::Body) ? HitArea::None : activeElemHit;
                        m_state->isManipulating = true;
                        m_state->lastMousePos = point;
                        m_state->longCanvas.lastManipulateDocPt = m_state->manipulateStartDocPt;
                        if (m_state->dragHandle == HitArea::None) {
                            m_renderer->beginElementDragSprite(*m_state, m_state->activeElement->id);
                        }
                        m_renderer->invalidate();
                        updateHoverCursor(point);
                        return 0;
                    }
                }

                // 5. 选区内部点击流转：画笔橡皮擦直达 vs 未激活元素选中 vs 空白区域开始绘制
                if (inSelection) {
                    if (m_state->isMarkupToolActive && m_state->currentTool == MarkupTool::Eraser) {
                        if (m_state->activeElement) {
                            m_state->activeElement->isActive = false;
                            m_state->activeElement->isEditing = false;
                            if (m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->text.empty()) {
                                m_state->markup.removeElement(m_state->activeElement->id);
                            }
                            m_state->activeElement = nullptr;
                        }
                        prepareMarkupBase();
                        if (m_state->markupBaseReady) {
                            m_state->eraserStartSnapshot = m_state->markup.captureSnapshot();
                            m_state->hasEraserSnapshot = true;
                            m_state->eraserMutated = false;
                            m_state->isErasingStroke = true;
                            m_state->hasLastEraserPt = false;
                            applyEraserStrokeStep(point);
                        }
                        return 0;
                    }

                    // 测试是否命中画布上的其他标注元素（空心未填充矩形只命中描边轮廓，不遮挡内部绘制）
                    HitResult hit = m_state->markup.getElementAtEx(local, 5, markupHandleScale);
                    if (hit.element) {
                        if (m_state->activeElement && m_state->activeElement != hit.element) {
                            m_state->activeElement->isActive = false;
                            m_state->activeElement->isEditing = false;
                            if (m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->text.empty()) {
                                m_state->markup.removeElement(m_state->activeElement->id);
                            }
                        }

                        m_state->activeElement = hit.element;
                        m_state->activeElement->isActive = true;
                        m_state->isSelectingText = false;

                        // 全标注工具二次编辑框架：先保存当前工具族参数，再同步命中元素的全部真实属性
                        m_state->saveCurrentToToolFamily(m_state->currentTool);
                        m_state->isMarkupToolActive = true;
                        m_state->currentTool = hit.element->tool;
                        if (hit.element->tool == MarkupTool::Mosaic ||
                            hit.element->tool == MarkupTool::Blur ||
                            hit.element->tool == MarkupTool::Inpaint) {
                            m_state->effectFreehandMode = hit.element->isFreehandMask;
                            if (hit.element->isFreehandMask) {
                                m_state->effectBrushWidth = std::clamp(
                                    static_cast<int>(std::lround(hit.element->thickness)), 8, 64);
                            }
                        }
                        m_state->isEditingOutlineColor = false;
                        m_state->currentShapeColorChannel = 0;
                        m_state->currentStrokeWidth = static_cast<int>(std::round(hit.element->thickness));
                        m_state->currentLineStyle = hit.element->lineStyle;
                        m_state->currentArrowStyle = hit.element->arrowStyle;
                        m_state->currentSmoothCurve = hit.element->smoothCurve;
                        if (hit.element->tool == MarkupTool::Line) {
                            m_state->currentLineArrowEnabled = hit.element->hasCustomCaps;
                        }
                        if (hit.element->hasCustomCaps) {
                            m_state->currentStartCap = hit.element->startCap;
                            m_state->currentEndCap = hit.element->endCap;
                        } else if (hit.element->tool == MarkupTool::Arrow) {
                            switch (hit.element->arrowStyle) {
                                case ArrowStyle::Thin:
                                    m_state->currentStartCap = LineCapStyle::None;
                                    m_state->currentEndCap = LineCapStyle::OpenArrow;
                                    break;
                                case ArrowStyle::Tech:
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
                        }
                        m_state->currentElementCornerRadius = hit.element->cornerRadius;
                        if (hit.element->tool == MarkupTool::Magnifier) {
                            m_state->currentMagnifierColor = hit.element->color;
                            m_state->magnifierShowBadge = hit.element->fill;
                            m_state->currentMagnifierShape = hit.element->numberShape;
                            m_state->dynamicMagnifierScale = hit.element->magnifierScale;
                            const bool unsetEnd = !hit.element->hasLeaderArrow &&
                                                  hit.element->endPt.x == 0 && hit.element->endPt.y == 0 &&
                                                  (hit.element->startPt.x != 0 || hit.element->startPt.y != 0);
                            const cv::Point lc = unsetEnd ? hit.element->startPt : hit.element->endPt;
                            m_state->magnifierCalloutMode =
                                std::hypot(static_cast<double>(lc.x - hit.element->startPt.x),
                                           static_cast<double>(lc.y - hit.element->startPt.y)) > 8.0;
                        } else if (hit.element->tool == MarkupTool::Spotlight) {
                            m_state->currentColor = hit.element->color;
                            m_state->currentSpotlightEllipse = hit.element->spotlightEllipse;
                            m_state->currentSpotlightDimAlpha = hit.element->spotlightDimAlpha;
                            m_state->currentSpotlightBorder = hit.element->spotlightShowBorder;
                        } else {
                            m_state->currentColor = hit.element->color;
                            m_state->currentFillMode = hit.element->fill;
                            m_state->currentNumberShape = hit.element->numberShape;
                            if (hit.element->tool == MarkupTool::Number) {
                                m_state->currentNumberFormat = hit.element->numberFormat;
                                m_state->currentNumberHideLabel = hit.element->hideNumberLabel;
                            }
                        }
                        if (hit.element->tool == MarkupTool::Blur) {
                            m_state->currentMosaicType = 1;
                        } else if (hit.element->tool == MarkupTool::Mosaic) {
                            m_state->currentMosaicType = 0;
                        }
                        if (hit.element->tool == MarkupTool::Text) {
                            m_state->currentTextOutline = hit.element->textOutline;
                            m_state->currentTextOutlineColor = hit.element->textOutlineColor;
                            m_state->currentTextFontFamily = hit.element->fontFamily;
                            m_state->currentTextBold = hit.element->fontBold;
                            m_state->currentTextItalic = hit.element->fontItalic;
                            m_state->currentTextUnderline = hit.element->fontUnderline;
                            m_state->currentTextAlign = hit.element->textAlign;
                            m_state->currentTextBoxBorder = hit.element->textBoxBorder;
                            m_state->currentTextBoxBorderColor = hit.element->textBoxBorderColor;
                            m_state->currentTextBoxBorderWidth = hit.element->textBoxBorderWidth;
                            m_state->currentTextBoxBorderStyle = hit.element->textBoxBorderStyle;
                            m_state->currentTextBoxCornerRadius = hit.element->textBoxCornerRadius;
                            m_state->currentTextBoxFill = hit.element->textBoxFill;
                            m_state->currentTextBoxFillColor = hit.element->textBoxFillColor;
                            m_state->currentTextShadow = hit.element->textShadow;
                            m_state->currentCurvedTextMode = hit.element->isCurvedText;
                            m_state->currentCurvedTextShowPath = hit.element->curvedTextShowPath;
                            m_state->currentCurvedTextShowEndDots = hit.element->curvedTextShowEndDots;
                            m_state->currentCurvedTextPathStyle = hit.element->curvedTextPathStyle;
                            if (hit.element->isCurvedText && m_state->currentTextColorTarget == TextColorTarget::BoxFill) {
                                m_state->currentTextColorTarget = TextColorTarget::Text;
                            }
                        } else if (hit.element->tool == MarkupTool::Arrow) {
                            m_state->currentArrowShadow = hit.element->textShadow;
                            m_state->currentArrowOutlineWidth = hit.element->hasCustomOutline
                                ? std::clamp(static_cast<int>(std::round(hit.element->outlineThickness)), 0, 12)
                                : 0;
                            if (hit.element->hasCustomOutline && !hit.element->textOutlineColor.isAuto()) {
                                m_state->currentArrowOutlineColor = hit.element->textOutlineColor;
                            }
                        } else if (hit.element->tool == MarkupTool::Rectangle || hit.element->tool == MarkupTool::Ellipse) {
                            m_state->currentFillMode = hit.element->fill;
                            if (hit.element->fill) {
                                m_state->currentShapeFillColor = hit.element->color;
                                const bool hasBorder = !(hit.element->hasCustomOutline && hit.element->outlineThickness <= 0.05f);
                                m_state->currentShapeBorderEnabled = hasBorder;
                                if (hasBorder) {
                                    m_state->currentColor = hit.element->textOutlineColor.isAuto()
                                        ? hit.element->color
                                        : hit.element->textOutlineColor;
                                    const int bw = hit.element->hasCustomOutline
                                        ? static_cast<int>(std::round(hit.element->outlineThickness))
                                        : static_cast<int>(std::round(hit.element->thickness));
                                    if (bw > 0) m_state->currentStrokeWidth = std::clamp(bw, 1, 30);
                                } else {
                                    m_state->currentShapeColorChannel = 1;
                                }
                            } else {
                                m_state->currentShapeBorderEnabled = true;
                                m_state->currentColor = hit.element->color;
                            }
                        } else if (hit.element->hasCustomOutline) {
                            m_state->currentOutlineWidth = static_cast<int>(std::round(hit.element->outlineThickness));
                            m_state->currentTextOutlineColor = hit.element->textOutlineColor;
                        }
                        m_state->saveCurrentToToolFamily(m_state->currentTool);
                        m_state->toolbarLayoutValid = false;

                        m_state->activeElement->isEditing = false;
                        if (hit.element->tool == MarkupTool::Text) {
                            m_state->textManipulateStart = point;
                        }

                        if (hit.area == HitArea::CornerRadius) {
                            m_state->cornerDragStartPos = point;
                            m_state->cornerDragStartRadius = m_state->activeElement->cornerRadius;
                            if (m_state->activeElement->supportsCornerRadiusHandles()) {
                                const cv::Rect rectBox = m_state->activeElement->getBoundingBox();
                                const cv::Point2f testPtF = transform2d::isRotated(m_state->activeElement->rotationDeg)
                                    ? transform2d::worldToLocal(
                                          cv::Point2f(static_cast<float>(local.x), static_cast<float>(local.y)),
                                          transform2d::rectCenter(rectBox), m_state->activeElement->rotationDeg)
                                    : cv::Point2f(static_cast<float>(local.x), static_cast<float>(local.y));
                                const int hitIdx = CornerRadiusHelper::hitTestHandlesForPixelRadius(
                                    static_cast<float>(rectBox.x), static_cast<float>(rectBox.y),
                                    static_cast<float>(rectBox.x + rectBox.width), static_cast<float>(rectBox.y + rectBox.height),
                                    m_state->activeElement->cornerRadius,
                                    testPtF.x, testPtF.y,
                                    markupHandleScale,
                                    CornerRadiusHelper::kDirectHoverRadiusLogical * markupHandleScale,
                                    false);
                                m_state->cornerDragIndex = (hitIdx >= 0) ? hitIdx : 0;
                            }
                        }

                        m_state->manipulateStartSnapshot = m_state->markup.captureSnapshot();
                        m_state->hasManipulateSnapshot = true;
                        m_state->manipulateStartElement = *m_state->activeElement;
                        m_state->manipulateStartDocPt = m_state->screenToDoc(px, py);
                        m_state->hasManipulateStartElement = true;
                        resetCoalescedUndo(*m_state);
                        m_state->dragHandle = (hit.area == HitArea::Body || hit.area == HitArea::TextMoveBorder)
                            ? HitArea::None
                            : hit.area;
                        m_state->isManipulating = true;
                        m_state->lastMousePos = point;
                        m_state->longCanvas.lastManipulateDocPt = m_state->manipulateStartDocPt;
                        if (!(m_state->dragHandle == HitArea::None &&
                              m_renderer->beginElementDragSprite(*m_state, m_state->activeElement->id))) {
                            m_renderer->markMarkupDirty();
                        }
                        m_renderer->invalidate();
                        updateHoverCursor(point);
                        return 0;
                    }

                    // 点击在空白区域：
                    // 若此前正在编辑文本，点击空白区域应提交并退出文本编辑
                    bool wasEditingText = false;
                    m_state->isSelectingText = false;
                    if (m_state->activeElement) {
                        if (m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->isEditing) {
                            wasEditingText = true;
                        }
                        m_state->activeElement->isActive = false;
                        m_state->activeElement->isEditing = false;
                        if (m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->text.empty()) {
                            m_state->markup.removeElement(m_state->activeElement->id);
                        }
                        m_state->activeElement = nullptr;
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                    }

                    // 若刚退出文本编辑态，仅提交并恢复就绪态，不立即连续落点新建第二个文本框
                    if (wasEditingText && m_state->currentTool == MarkupTool::Text) {
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                        updateHoverCursor(point);
                        syncShortcutHintContext();
                        return 0;
                    }
                    if (wasEditingText) {
                        syncShortcutHintContext();
                    }

                    // 若未激活标注工具：长图模式下抓手上下平移画布，普通截图下整体拖拽调整选区位置
                    if (!m_state->isMarkupToolActive) {
                        if (m_state->isLongImageMode()) {
                            m_state->longCanvas.dragMode = CaptureState::LongCanvasDragMode::PanCanvas;
                            m_state->longCanvas.panLastCursor = point;
                        } else {
                            m_state->isAdjustingSelection = true;
                            m_state->selAdjustHandle = HitArea::Body;
                            m_state->selAdjustLast = point;
                            m_state->selAdjustStartRect = {
                                std::min(m_state->dragStart.x, m_state->dragEnd.x),
                                std::min(m_state->dragStart.y, m_state->dragEnd.y),
                                std::max(m_state->dragStart.x, m_state->dragEnd.x),
                                std::max(m_state->dragStart.y, m_state->dragEnd.y)
                            };
                            m_state->selAdjustStartDocPt = m_state->screenToDoc(px, py);
                            m_state->hasSelAdjustStart = true;
                            m_state->longCanvas.lastSelAdjustDocPt = m_state->selAdjustStartDocPt;
                        }
                        updateHoverCursor(point);
                        return 0;
                    }

                    // 在选区内部空白区域立即启动新标注绘制流程
                    beginMarkup(point);
                    return 0;
                }
                // All normal toolbar, resize and annotation targets have priority over Ctrl+drag.
                auto& collage = m_state->collage;
                if (collage.enabled && (wParam & MK_CONTROL) && !m_state->historyMode &&
                    !m_state->isLongImageMode() && !m_state->isMarkupToolActive &&
                    m_state->markup.elementCount() == 0 && !m_state->activeElement &&
                    m_state->state.load() == OverlayState::Selected) {
                    const auto a = m_state->dragStart;
                    const auto b = m_state->dragEnd;
                    collage = {};
                    collage.enabled = true;
                    collage.regions.emplace_back(cv::Point(a.x, a.y), cv::Point(b.x, b.y));
                    collage.start = collage.end = cv::Point(point.x, point.y);
                    collage.dragging = true;
                    ShortcutHintOverlay::instance().hide();
                    SetCapture(hwnd);
                    m_renderer->invalidate();
                    return 0;
                }
                // 长图模式下点击舞台内已裁除暗罩或两侧留白区域：取消编辑/选中并开启抓手浏览画布
                if (m_state->isLongImageMode() && inToolbarPanel(m_state->longCanvas.stageRect)) {
                    if (m_state->activeElement) {
                        m_state->activeElement->isActive = false;
                        m_state->activeElement->isEditing = false;
                        if (m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->text.empty()) {
                            m_state->markup.removeElement(m_state->activeElement->id);
                        }
                        m_state->activeElement = nullptr;
                        m_renderer->markMarkupDirty();
                        syncShortcutHintContext();
                    }
                    m_state->longCanvas.dragMode = CaptureState::LongCanvasDragMode::PanCanvas;
                    m_state->longCanvas.panLastCursor = point;
                    m_renderer->invalidate();
                    updateHoverCursor(point);
                }
                return 0;
            }

            // 录屏取景态 (Selecting)：优先响应顶部悬浮模式舱 (选区域 / 选窗口 / 选全屏) 及其下拉菜单
            if (m_state->mode == OverlayMode::RecordRegion && !m_state->dragging) {
                const float px = static_cast<float>(point.x);
                const float py = static_cast<float>(point.y);
                auto inRectF = [&](const D2D1_RECT_F& r) -> bool {
                    return r.right > r.left && r.bottom > r.top &&
                           px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
                };

                if (m_state->dropdownMenu.type != DropdownType::None) {
                    int hitIdx = -1;
                    for (int i = 0; i < static_cast<int>(m_state->dropdownMenu.items.size()); ++i) {
                        const auto& item = m_state->dropdownMenu.items[i];
                        if (inRectF(item.rect)) {
                            hitIdx = i;
                            break;
                        }
                    }
                    if (hitIdx >= 0) {
                        const auto& item = m_state->dropdownMenu.items[hitIdx];
                        if (!item.isSeparator && item.id >= 0) {
                            commitDropdownSelection(m_state->dropdownMenu.type, item.id);
                            if (m_state->state.load() == OverlayState::Selected) {
                                prepareMarkupBase();
                                syncShortcutHintContext();
                            }
                            m_renderer->invalidate();
                            updateHoverCursor(point);
                        }
                        return 0;
                    }
                    if (inRectF(m_state->dropdownMenu.menuRect)) {
                        return 0;
                    }
                    const bool clickedSameAnchor = inRectF(m_state->dropdownMenu.anchorButtonRect);
                    tools3000::capture::closeDropdownMenu(*m_state, false);
                    m_renderer->invalidate();
                    if (clickedSameAnchor) {
                        updateHoverCursor(point);
                        return 0;
                    }
                }

                if (inRectF(m_state->recordModeDock.dockRect)) {
                    const bool zh = tools3000::core::isUiLanguageChinese();
                    if (inRectF(m_state->recordModeDock.btnRegionRect)) {
                        tools3000::capture::closeDropdownMenu(*m_state, false);
                        m_state->recordSetup.scopeMode = RecordScopeMode::Region;
                        m_state->recordSetup.lockTargetWindow = false;
                        m_state->recordSetup.targetWindowHwnd = nullptr;
                        m_state->recordSetup.targetWindowTitle.clear();
                        m_state->loupeToastMessage = tools3000::core::trWCstrFor(
                            zh, L"区域录制模式：按住鼠标左键拖拽框选区域", L"Region mode: drag to select recording area");
                        m_state->loupeToastUntil = GetTickCount() + 1800;
                        m_renderer->invalidate();
                    } else if (inRectF(m_state->recordModeDock.btnWindowRect)) {
                        m_state->recordSetup.scopeMode = RecordScopeMode::Window;
                        openDropdownMenu(DropdownType::RecordWindowPicker, m_state->recordModeDock.btnWindowRect);
                        m_renderer->invalidate();
                    } else if (inRectF(m_state->recordModeDock.btnFullscreenRect)) {
                        if (m_state->recordSetup.cachedMonitors.size() > 1) {
                            openDropdownMenu(DropdownType::RecordMonitorPicker, m_state->recordModeDock.btnFullscreenRect);
                        } else {
                            tools3000::capture::closeDropdownMenu(*m_state, false);
                            commitDropdownSelection(DropdownType::RecordMonitorPicker, 2000);
                            prepareMarkupBase();
                            syncShortcutHintContext();
                        }
                        m_renderer->invalidate();
                    }
                    updateHoverCursor(point);
                    return 0;
                }
            }

            // 若在 32ms 跨窗粗框宽限期内用户直接点击了新窗口，先把该粗框落位再进入拖拽/点选，防止误吸附旧窗口；
            // 同窗口 135ms 缝隙扩张滞后与高速扫屏探针直接取消，严格保证“眼前亮哪框就点哪框” (WYSIWYG)。
            cancelPendingExpansionDwell(hwnd);
            cancelPendingFastSweepProbe(hwnd);
            flushPendingCoarseDetection(hwnd, /*requirePointMatch=*/true, point);

            m_state->dragStart = point;
            m_state->dragEnd = m_state->dragStart;
            m_state->lastMousePos = point;
            m_state->dragging = true;
            m_state->dragSpacePanActive = false;
            m_state->state = OverlayState::Selecting;
            m_state->isMarkupToolActive = false;
            if (m_state->options.showShortcutHints) {
                ShortcutHintOverlay::instance().show(
                    m_state->mode == OverlayMode::RecordRegion
                        ? ShortcutHintContext::RecordSelecting
                        : ShortcutHintContext::CaptureSelecting);
            }
            return 0;
        }

        case WM_MOUSEMOVE: {
            if (!this) break;

            // 高回报率鼠标严格保序合并：仅当队头鼠标消息确为 WM_MOUSEMOVE 且非画笔涂鸦/非工具栏按压态时吸收
            if (CaptureToolbarPressState::canCoalesceMouseMove(
                    m_state->isMarking && m_state->currentTool == MarkupTool::Pen, m_state->pressedToolbarButton.active)) {
                MSG nextMouse{}, coalesced{};
                for (int drained = 0; drained < 32 &&
                     PeekMessageW(&nextMouse, hwnd, WM_MOUSEFIRST, WM_MOUSELAST, PM_NOREMOVE) &&
                     CaptureToolbarPressState::shouldAbsorbNextMouseMessage(nextMouse.message) &&
                     PeekMessageW(&coalesced, hwnd, WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE); ++drained) {
                    wParam = coalesced.wParam; lParam = coalesced.lParam;
                }
            }

            m_state->currentCursor = {GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};

            // Mouse coordinates are client-relative while monitor APIs require
            // virtual-desktop screen coordinates (which may also be negative).
            // 在预选/拖拽阶段或手动跨屏拖拽工具栏时动态同步光标所在显示器 DPI；
            // 选区一旦锁定 (Selected/Marking)，避免鼠标无意掠过异构 DPI 副屏导致已锁定工具栏剧烈缩倍闪跳。
            const auto curOverlayState = m_state->state.load();
            const bool followCursorDpi =
                (curOverlayState == OverlayState::Selecting) ||
                m_state->dragging ||
                m_state->isDraggingToolbar;
            if (followCursorDpi) {
                POINT screenPoint = m_state->currentCursor;
                ClientToScreen(hwnd, &screenPoint);
                HMONITOR hMon = MonitorFromPoint(screenPoint, MONITOR_DEFAULTTONEAREST);
                if (hMon != m_lastDpiMonitor) {
                    m_lastDpiMonitor = hMon;
                    const UINT dpiX = tools3000::core::dpi::effectiveDpiForMonitor(hMon);
                    const float newScale = tools3000::core::dpi::scaleForDpi(dpiX);
                    if (std::abs(newScale - m_state->dpiScale) >= 0.01f) {
                        m_state->dpiScale = newScale;
                        m_state->toolbarLayoutValid = false;
                        if (!m_renderer->updateDpiScale(newScale)) {
                            LOG_WARN("截图覆盖层 DPI 文本资源更新失败: dpi={}", dpiX);
                        }
                        m_renderer->invalidate();
                    }
                }
            }

            if ((int)m_state->state.load() == (int)OverlayState::Selected ||
                (int)m_state->state.load() == (int)OverlayState::Marking) {
                const auto& gr = m_state->toolbarGripRect;
                const bool gripHover = (gr.right > gr.left &&
                                        m_state->currentCursor.x >= gr.left &&
                                        m_state->currentCursor.x <= gr.right &&
                                        m_state->currentCursor.y >= gr.top &&
                                        m_state->currentCursor.y <= gr.bottom);
                if (gripHover != m_state->isToolbarGripHovered) {
                    m_state->isToolbarGripHovered = gripHover;
                    m_renderer->invalidate();
                }

                if (m_state->isLongImageMode()) {
                    const float cpx = static_cast<float>(m_state->currentCursor.x);
                    const float cpy = static_cast<float>(m_state->currentCursor.y);
                    const auto inBtn = [&](const D2D1_RECT_F& rc) {
                        return rc.right > rc.left && cpx >= rc.left && cpx <= rc.right && cpy >= rc.top && cpy <= rc.bottom;
                    };
                    int hovHdr = -1;
                    if (inBtn(m_state->longCanvas.btnJumpTopRect)) hovHdr = 0;
                    else if (inBtn(m_state->longCanvas.btnJumpBottomRect)) hovHdr = 1;
                    else if (inBtn(m_state->longCanvas.btnResetCropRect)) hovHdr = 2;
                    else if (inBtn(m_state->longCanvas.btnZoomToggleRect)) hovHdr = 3;
                    if (hovHdr != m_state->longCanvas.hoveredHeaderBtn) {
                        m_state->longCanvas.hoveredHeaderBtn = hovHdr;
                        m_renderer->invalidate();
                    }
                }
            }

            if (m_state->isLongImageMode() &&
                (m_state->longCanvas.middleButtonPanning ||
                 m_state->longCanvas.dragMode != CaptureState::LongCanvasDragMode::None)) {
                const bool mbHeld = (wParam & MK_MBUTTON) != 0;
                const bool lbHeld = (wParam & MK_LBUTTON) != 0;
                if (m_state->longCanvas.middleButtonPanning && !mbHeld) {
                    m_state->longCanvas.middleButtonPanning = false;
                }
                if (m_state->longCanvas.dragMode != CaptureState::LongCanvasDragMode::None && !lbHeld) {
                    m_state->longCanvas.dragMode = CaptureState::LongCanvasDragMode::None;
                }

                if (m_state->longCanvas.middleButtonPanning ||
                    m_state->longCanvas.dragMode == CaptureState::LongCanvasDragMode::PanCanvas) {
                    const float dx = static_cast<float>(m_state->currentCursor.x - m_state->longCanvas.panLastCursor.x);
                    const float dy = static_cast<float>(m_state->currentCursor.y - m_state->longCanvas.panLastCursor.y);
                    m_state->longCanvas.scrollX -= dx;
                    m_state->longCanvas.scrollY -= dy;
                    m_state->clampLongCanvasScroll();
                    m_state->longCanvas.panLastCursor = m_state->currentCursor;
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }

                if (m_state->longCanvas.dragMode == CaptureState::LongCanvasDragMode::MinimapViewport) {
                    const int targetRow = ScrollCaptureEditorOverlay::mapMinimapYToImageRow(
                        static_cast<float>(m_state->currentCursor.y),
                        m_state->longCanvas.minimapImageRect,
                        m_state->longCanvas.docHeight);
                    m_state->scrollLongCanvasToDocRow(static_cast<float>(targetRow), 0.5f);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }

                if (m_state->longCanvas.dragMode == CaptureState::LongCanvasDragMode::MinimapCropTop ||
                    m_state->longCanvas.dragMode == CaptureState::LongCanvasDragMode::MinimapCropBottom) {
                    const bool isTop = (m_state->longCanvas.dragMode == CaptureState::LongCanvasDragMode::MinimapCropTop);
                    const int mappedRow = ScrollCaptureEditorOverlay::mapMinimapYToImageRow(
                        static_cast<float>(m_state->currentCursor.y),
                        m_state->longCanvas.minimapImageRect,
                        m_state->longCanvas.docHeight);
                    ScrollCropRange cand{
                        std::min(m_state->dragStart.y, m_state->dragEnd.y),
                        std::max(m_state->dragStart.y, m_state->dragEnd.y),
                        std::min(m_state->dragStart.x, m_state->dragEnd.x),
                        std::max(m_state->dragStart.x, m_state->dragEnd.x)
                    };
                    if (isTop) cand.topRow = mappedRow;
                    else cand.bottomRow = mappedRow;
                    const auto clamped = ScrollCaptureEditorOverlay::clampScrollCropRange(
                        cand, m_state->longCanvas.docWidth, m_state->longCanvas.docHeight,
                        ScrollCaptureEditorOverlay::kMinCropDimensionPx, isTop ? 1 : 2);
                    m_state->dragStart = {clamped.leftCol, clamped.topRow};
                    m_state->dragEnd = {clamped.rightCol, clamped.bottomRow};
                    m_state->scrollLongCanvasToDocRow(
                        static_cast<float>(isTop ? clamped.topRow : clamped.bottomRow),
                        isTop ? 0.24f : 0.76f);
                    if (m_state->markup.hasAnyMarkup()) {
                        rebuildMarkupBase();
                        m_renderer->markMarkupDirty();
                    } else {
                        m_state->markupBaseReady = false;
                        m_state->markupBaseRect = {0, 0, 0, 0};
                    }
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }
            }

            if (m_state->toolbarCustomizer.inlineDragActive) {
                if ((wParam & MK_LBUTTON) == 0) { m_state->toolbarCustomizer.resetInlineDrag(); m_renderer->invalidate(); }
                else {
                    const float sc = (m_state->toolbarLayoutScale > 0.1f) ? m_state->toolbarLayoutScale : (m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f);
                    updateInlineToolbarDrag(*m_state, m_state->currentCursor, sc);
                    m_renderer->invalidate(); m_state->lastMousePos = m_state->currentCursor; return 0;
                }
            }
            if (m_state->toolbarCustomizer.visible) {
                bool needsRedraw = false;
                handleToolbarCustomizerMouseMove(*m_state, m_state->currentCursor, needsRedraw);
                if (needsRedraw) m_renderer->invalidate();
                m_state->lastMousePos = m_state->currentCursor;
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->isDraggingToolbar) {
                if ((wParam & MK_LBUTTON) == 0) {
                    m_state->isDraggingToolbar = false;
                } else {
                    m_state->hasCustomToolbarPos = true;
                    m_state->customToolbarOrigin = D2D1::Point2F(
                        static_cast<float>(m_state->currentCursor.x) - m_state->toolbarDragOffset.x,
                        static_cast<float>(m_state->currentCursor.y) - m_state->toolbarDragOffset.y);
                    m_state->toolbarLayoutValid = false;
                    m_renderer->invalidate();
                    m_state->lastMousePos = m_state->currentCursor;
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }
            }

            if (m_state->pressedToolbarButton.active) {
                const bool leftDown = (wParam & MK_LBUTTON) != 0;
                MSG pendingUp{};
                const bool hasQueuedUp = !leftDown && hwnd &&
                    PeekMessageW(&pendingUp, hwnd, WM_LBUTTONUP, WM_LBUTTONUP, PM_NOREMOVE) != 0;
                if (CaptureToolbarPressState::shouldCancelPressOnMoveWithoutLeftButton(true, leftDown, hasQueuedUp)) {
                    const auto snap = m_state->pressedToolbarButton.takeAndReset();
                    if (snap.acquiredCapture && hwnd && GetCapture() == hwnd) ReleaseCapture();
                    m_renderer->invalidate();
                } else {
                    m_renderer->invalidate();
                    m_state->lastMousePos = m_state->currentCursor;
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }
            }

            if (m_state->stylePopover.type != StylePopoverType::None) {
                const float mx = static_cast<float>(m_state->currentCursor.x);
                const float my = static_cast<float>(m_state->currentCursor.y);
                const int hoverPop = hitTestStylePopover(*m_state, mx, my);
                if (hoverPop != m_state->stylePopover.hoveredHitIndex) {
                    m_state->stylePopover.hoveredHitIndex = hoverPop;
                    m_renderer->invalidate();
                }
            }

            if (m_state->dropdownMenu.type != DropdownType::None) {
                const float mx = static_cast<float>(m_state->currentCursor.x);
                const float my = static_cast<float>(m_state->currentCursor.y);
                const auto cmRect = m_state->dropdownMenu.childMenuRect;
                const bool inChildMenu =
                    cmRect.right > cmRect.left &&
                    mx >= cmRect.left && mx <= cmRect.right &&
                    my >= cmRect.top && my <= cmRect.bottom;
                if (inChildMenu &&
                    m_state->dropdownMenu.activeParentIndex >= 0 &&
                    m_state->dropdownMenu.activeParentIndex < static_cast<int>(m_state->dropdownMenu.items.size())) {
                    int hoverChild = -1;
                    const auto& cItems = m_state->dropdownMenu.items[m_state->dropdownMenu.activeParentIndex].childItems;
                    for (int c = 0; c < static_cast<int>(cItems.size()); ++c) {
                        const auto& ci = cItems[c];
                        if (mx >= ci.rect.left && mx <= ci.rect.right &&
                            my >= ci.rect.top && my <= ci.rect.bottom) {
                            hoverChild = c;
                            break;
                        }
                    }
                    m_state->dropdownMenu.hoveredChildIndex = hoverChild;
                    tools3000::capture::updateDropdownHover(*m_state, m_state->dropdownMenu.activeParentIndex);
                } else {
                    int hoverItem = -1;
                    for (int i = 0; i < static_cast<int>(m_state->dropdownMenu.items.size()); ++i) {
                        const auto& item = m_state->dropdownMenu.items[i];
                        if (item.isSeparator || item.rect.right <= item.rect.left) continue;
                        if (mx >= item.rect.left && mx <= item.rect.right &&
                            my >= item.rect.top && my <= item.rect.bottom) {
                            hoverItem = i;
                            break;
                        }
                    }
                    if (hoverItem >= 0) {
                        m_state->dropdownMenu.hoveredChildIndex = -1;
                        m_state->dropdownMenu.activeParentIndex =
                            m_state->dropdownMenu.items[hoverItem].hasChildMenu ? hoverItem : -1;
                        tools3000::capture::updateDropdownHover(*m_state, hoverItem);
                    } else {
                        // 主菜单与子菜单之间的横向跨越桥接防抖走廊，避免移向子菜单途中闪断收起
                        bool inBridgeGap = false;
                        if (cmRect.right > cmRect.left && m_state->dropdownMenu.activeParentIndex >= 0) {
                            const auto dmRect = m_state->dropdownMenu.menuRect;
                            const float gapLeft = (std::min)(dmRect.left, cmRect.left) - 4.0f;
                            const float gapRight = (std::max)(dmRect.right, cmRect.right) + 4.0f;
                            const float gapTop = (std::min)(dmRect.top, cmRect.top) - 4.0f;
                            const float gapBottom = (std::max)(dmRect.bottom, cmRect.bottom) + 4.0f;
                            if (mx >= gapLeft && mx <= gapRight && my >= gapTop && my <= gapBottom) {
                                inBridgeGap = true;
                            }
                        }
                        if (!inBridgeGap) {
                            m_state->dropdownMenu.hoveredChildIndex = -1;
                            tools3000::capture::updateDropdownHover(*m_state, -1);
                        }
                    }
                }
                m_renderer->invalidate();
            }

            if (m_state->stylePopover.isDraggingSlider) {
                bool markupDirty = false;
                if (applyStylePopoverSliderAtX(*m_state, static_cast<float>(m_state->currentCursor.x), markupDirty) &&
                    markupDirty) {
                    m_renderer->markMarkupDirty();
                }
                m_renderer->invalidate();
                return 0;
            }

            if (m_state->isErasingStroke) {
                applyEraserStrokeStep(m_state->currentCursor);
                m_state->lastMousePos = m_state->currentCursor;
                return 0;
            }

            if (m_state->sliderPopup.isDragging) {
                float px = static_cast<float>(m_state->currentCursor.x);
                auto tr = m_state->sliderPopup.trackRect;
                float pct = std::clamp((px - tr.left) / (tr.right - tr.left), 0.0f, 1.0f);
                int val = m_state->sliderPopup.minValue + static_cast<int>(std::round(pct * (m_state->sliderPopup.maxValue - m_state->sliderPopup.minValue)));
                if (m_state->sliderPopup.type == SliderPopupType::SelectionCornerRadius) {
                    if (m_state->beautyShell.enabled) {
                        m_state->beautyShell.cornerRadius = static_cast<float>(val);
                        tools3000::core::ConfigManager::instance().set<int>("/capture/beautyShellRadius", val);
                    } else {
                        m_state->cornerRadius = static_cast<float>(val);
                        tools3000::core::ConfigManager::instance().set<double>("/screenshot/cornerRadius", static_cast<double>(val));
                    }
                    prepareMarkupBase();
                } else if (m_state->sliderPopup.type == SliderPopupType::CornerRadius) {
                    m_state->currentElementCornerRadius = static_cast<float>(val);
                } else if (m_state->sliderPopup.type == SliderPopupType::SpotlightDim) {
                    m_state->currentSpotlightDimAlpha = static_cast<float>(std::clamp(val, 15, 85)) / 100.0f;
                    tools3000::core::ConfigManager::instance().set<int>("/capture/markup/spotlightDim", std::clamp(val, 15, 85));
                } else if (m_state->sliderPopup.type == SliderPopupType::TextFontSize) {
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                        m_state->activeElement->fontSize = static_cast<float>(val);
                        ensureActiveTextBoundsAfterEdit(*m_state->activeElement);
                    }
                    const float curDpi = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
                    tools3000::core::ConfigManager::instance().set<double>("/capture/markup/text/fontSize", static_cast<double>(val) / curDpi);
                } else if (m_state->sliderPopup.type == SliderPopupType::OutlineWidth) {
                    const int clampedW = std::clamp(val, 0, 12);
                    if (m_state->currentTool == MarkupTool::Arrow) {
                        m_state->currentArrowOutlineWidth = clampedW;
                    } else if (m_state->currentTool == MarkupTool::Rectangle || m_state->currentTool == MarkupTool::Ellipse) {
                        m_state->currentShapeBorderWidth = clampedW;
                    } else {
                        m_state->currentOutlineWidth = clampedW;
                        if (m_state->currentTool == MarkupTool::Text) {
                            m_state->currentTextOutline = (clampedW > 0);
                        }
                    }
                } else {
                    m_state->currentStrokeWidth = val;
                    m_state->saveCurrentToToolFamily(m_state->currentTool);
                }
                if (m_state->activeElement) {
                    if (m_state->sliderPopup.type == SliderPopupType::CornerRadius) {
                        m_state->activeElement->cornerRadius = static_cast<float>(val);
                    } else if (m_state->sliderPopup.type == SliderPopupType::SpotlightDim) {
                        if (m_state->activeElement->tool == MarkupTool::Spotlight) {
                            m_state->activeElement->spotlightDimAlpha = m_state->currentSpotlightDimAlpha;
                        }
                    } else if (m_state->sliderPopup.type == SliderPopupType::TextFontSize) {
                        m_state->activeElement->fontSize = static_cast<float>(val);
                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                    } else if (m_state->sliderPopup.type == SliderPopupType::OutlineWidth) {
                        const int clampedW = std::clamp(val, 0, 12);
                        m_state->activeElement->outlineThickness = static_cast<float>(clampedW);
                        if (m_state->activeElement->tool == MarkupTool::Arrow) {
                            m_state->activeElement->hasCustomOutline = (clampedW > 0);
                            if (clampedW > 0 && m_state->activeElement->textOutlineColor.isAuto()) {
                                m_state->activeElement->textOutlineColor = m_state->currentArrowOutlineColor;
                            }
                        } else {
                            m_state->activeElement->hasCustomOutline = true;
                            if (m_state->activeElement->tool == MarkupTool::Text) {
                                m_state->activeElement->textOutline = (clampedW > 0);
                                m_state->activeElement->textRenderSize = cv::Size(0, 0);
                            }
                        }
                    } else if (m_state->sliderPopup.type != SliderPopupType::SelectionCornerRadius) {
                        m_state->activeElement->thickness = static_cast<float>(val);
                        if ((m_state->activeElement->tool == MarkupTool::Rectangle ||
                             m_state->activeElement->tool == MarkupTool::Ellipse) &&
                            m_state->activeElement->fill && m_state->currentShapeBorderEnabled) {
                            m_state->activeElement->hasCustomOutline = true;
                            m_state->activeElement->outlineThickness = static_cast<float>(val);
                        } else if (m_state->activeElement->tool == MarkupTool::Mosaic) {
                            m_state->activeElement->mosaicBlockSize = (std::max)(4, val * 2);
                        } else if (m_state->activeElement->tool == MarkupTool::Blur) {
                            m_state->activeElement->mosaicBlockSize = (std::max)(5, val * 3);
                        } else if (m_state->activeElement->tool == MarkupTool::Inpaint) {
                            m_state->activeElement->inpaintRadius = std::clamp(val, 2, 16);
                        } else if (m_state->activeElement->tool == MarkupTool::Watermark) {
                            const float curDpi = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
                            m_state->activeElement->fontSize = std::clamp(12.0f + static_cast<float>(val) * 1.5f, 12.0f, 64.0f) * curDpi;
                        }
                    }
                    m_renderer->markMarkupDirty();
                }
                m_state->toolbarLayoutValid = false;
                m_renderer->invalidate();
                return 0;
            }

            if (m_state->isSelectingText) {
                if ((wParam & MK_LBUTTON) == 0 || !m_state->activeElement ||
                    m_state->activeElement->tool != MarkupTool::Text || !m_state->activeElement->isEditing) {
                    m_state->isSelectingText = false;
                } else {
                    const cv::Point localPt = toMarkupPoint(m_state->currentCursor);
                    const cv::Point2f relPt = computeTextLocalRel(*m_state->activeElement, localPt);
                    const std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(m_state->activeElement->text);
                    const float maxContentW = syncTextElementWrapWidth(*m_state->activeElement);
                    const auto typo = CaptureTextEditor::makeTypographySpec(
                        m_state->activeElement->fontFamily, m_state->activeElement->fontBold,
                        m_state->activeElement->fontItalic, m_state->activeElement->fontUnderline,
                        static_cast<int>(m_state->activeElement->textAlign),
                        m_state->activeElement->textMaxWidth, m_state->activeElement->hasCustomTextWidth,
                        m_state->activeElement->fontSize);
                    const auto layout = CaptureTextEditor::buildLayout(
                        wstr, m_state->activeElement->fontSize, maxContentW, typo);
                    const size_t newCaret = CaptureTextEditor::hitTestCaretIndex(layout, wstr, relPt.x, relPt.y);
                    if (newCaret != m_state->activeElement->textCaret) {
                        m_state->activeElement->textCaret = newCaret;
                        m_state->activeElement->textLastCaretTick = GetTickCount();
                        m_state->textPreferredCaretX = -1.0f;
                        m_renderer->markMarkupDirty();
                        m_renderer->invalidate();
                    }
                    m_state->lastMousePos = m_state->currentCursor;
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }
            }

            if (m_state->isAdjustingCornerRadius) {
                // 以选区中心为基准：往内拉增加圆角，往外推减小圆角（兼容长图缩放矩阵）
                const float zoom = m_state->isLongImageMode() ? (std::max)(0.05f, m_state->longCanvas.zoom) : 1.0f;
                auto r = m_state->docRectToScreen(currentSelectionRect());
                float cfgMaxRadius = m_state->beautyShell.enabled ? 32.0f : static_cast<float>(tools3000::core::ConfigManager::instance().get<double>("/screenshot/maxCornerRadius", 60.0));
                const float currentDpiScale = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
                const float selCornerDragScale = m_state->isLongImageMode() ? 1.0f : currentDpiScale;
                float newScreenR = CornerRadiusHelper::calculateDraggedRadius(
                    r.left, r.top, r.right, r.bottom,
                    static_cast<float>(m_state->cornerDragStartPos.x),
                    static_cast<float>(m_state->cornerDragStartPos.y),
                    m_state->cornerDragStartRadius * zoom,
                    static_cast<float>(m_state->currentCursor.x),
                    static_cast<float>(m_state->currentCursor.y),
                    cfgMaxRadius * zoom,
                    m_state->cornerDragIndex,
                    selCornerDragScale);
                float newR = std::clamp(newScreenR / zoom, 0.0f, cfgMaxRadius);

                const bool isZh = tools3000::core::isUiLanguageChinese();
                if (m_state->beautyShell.enabled) {
                    m_state->beautyShell.cornerRadius = std::round(newR);
                    m_state->loupeToastMessage = CornerRadiusHelper::getToastMessage(
                        CornerRadiusTarget::BeautifyShell, m_state->beautyShell.cornerRadius, isZh);
                } else {
                    m_state->cornerRadius = std::round(newR);
                    m_state->loupeToastMessage = CornerRadiusHelper::getToastMessage(
                        CornerRadiusTarget::Selection, m_state->cornerRadius, isZh);
                }
                m_state->loupeToastUntil = GetTickCount() + 1200;
                m_renderer->invalidate();
                return 0;
            } else if (m_state->isAdjustingSelection) {
                const auto curDoc = m_state->screenToDoc(
                    static_cast<float>(m_state->currentCursor.x),
                    static_cast<float>(m_state->currentCursor.y));
                if (m_state->hasSelAdjustStart) {
                    const int totalDx = static_cast<int>(std::lround(curDoc.x - m_state->selAdjustStartDocPt.x));
                    const int totalDy = static_cast<int>(std::lround(curDoc.y - m_state->selAdjustStartDocPt.y));
                    adjustSelectionFromSnapshot(m_state->selAdjustStartRect, m_state->selAdjustHandle, totalDx, totalDy);
                    m_state->longCanvas.lastSelAdjustDocPt = curDoc;
                } else if (m_state->isLongImageMode()) {
                    const int dx = static_cast<int>(std::trunc(curDoc.x - m_state->longCanvas.lastSelAdjustDocPt.x));
                    const int dy = static_cast<int>(std::trunc(curDoc.y - m_state->longCanvas.lastSelAdjustDocPt.y));
                    if (dx != 0 || dy != 0) {
                        adjustSelection(m_state->selAdjustHandle, dx, dy);
                        m_state->longCanvas.lastSelAdjustDocPt.x += static_cast<float>(dx);
                        m_state->longCanvas.lastSelAdjustDocPt.y += static_cast<float>(dy);
                    }
                } else {
                    int dx = m_state->currentCursor.x - m_state->selAdjustLast.x;
                    int dy = m_state->currentCursor.y - m_state->selAdjustLast.y;
                    adjustSelection(m_state->selAdjustHandle, dx, dy);
                }
                if (m_state->isLongImageMode()) {
                    // 当推拉顶/底裁切横梁靠近舞台视口上下边缘时，启动 60fps 平滑自动滚屏推进
                    const float curScale = std::clamp(m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f, 1.0f, 5.0f);
                    const float edgeZone = 44.0f * curScale;
                    const auto& stg = m_state->longCanvas.stageRect;
                    if (m_state->currentCursor.y < stg.top + edgeZone ||
                        m_state->currentCursor.y > stg.bottom - edgeZone) {
                        SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                    }
                }
                m_state->selAdjustLast = m_state->currentCursor;
                m_renderer->invalidate();
            } else if (m_state->isManipulating && m_state->activeElement) {
                if (m_state->dragHandle == HitArea::Rotate && m_state->activeElement->supportsRotation()) {
                    const auto selRectF = currentSelectionRect();
                    const auto curDoc = m_state->screenToDoc(
                        static_cast<float>(m_state->currentCursor.x),
                        static_cast<float>(m_state->currentCursor.y));
                    const float curMx = curDoc.x - selRectF.left;
                    const float curMy = curDoc.y - selRectF.top;
                    const float curPointerDeg = transform2d::radToDeg(std::atan2(
                        curMy - m_state->rotateCenterMarkupPt.y,
                        curMx - m_state->rotateCenterMarkupPt.x));
                    const float deltaDeg = curPointerDeg - m_state->rotateStartPointerDeg;
                    const bool shiftDown = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
                    const bool altDown = (GetKeyState(VK_MENU) & 0x8000) != 0;
                    const auto snap = transform2d::resolveSnappedRotationAngle(
                        m_state->rotateStartElementDeg + deltaDeg,
                        shiftDown,
                        altDown,
                        m_state->rotateImageSnapAngles);
                    m_state->activeElement->rotationDeg = snap.angleDeg;

                    const bool isZh = tools3000::core::isUiLanguageChinese();
                    m_state->loupeToastMessage = transform2d::formatRotationToast(snap, isZh);
                    m_state->loupeToastUntil = GetTickCount() + 1200;
                    SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                    m_state->lastMousePos = m_state->currentCursor;
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                } else if (m_state->dragHandle == HitArea::CornerRadius &&
                           m_state->activeElement->supportsCornerRadiusHandles()) {
                    const float zoom = m_state->isLongImageMode() ? (std::max)(0.05f, m_state->longCanvas.zoom) : 1.0f;
                    auto r = currentSelectionRect();
                    int x1 = (std::min)(m_state->activeElement->startPt.x, m_state->activeElement->endPt.x);
                    int y1 = (std::min)(m_state->activeElement->startPt.y, m_state->activeElement->endPt.y);
                    int x2 = (std::max)(m_state->activeElement->startPt.x, m_state->activeElement->endPt.x);
                    int y2 = (std::max)(m_state->activeElement->startPt.y, m_state->activeElement->endPt.y);
                    const auto scrBox = m_state->docRectToScreen(D2D1::RectF(
                        r.left + static_cast<float>(x1),
                        r.top + static_cast<float>(y1),
                        r.left + static_cast<float>(x2),
                        r.top + static_cast<float>(y2)));
                    cv::Point2f startScr(static_cast<float>(m_state->cornerDragStartPos.x),
                                         static_cast<float>(m_state->cornerDragStartPos.y));
                    cv::Point2f curScr(static_cast<float>(m_state->currentCursor.x),
                                       static_cast<float>(m_state->currentCursor.y));
                    if (transform2d::isRotated(m_state->activeElement->rotationDeg)) {
                        const cv::Point2f scrCenter((scrBox.left + scrBox.right) * 0.5f,
                                                    (scrBox.top + scrBox.bottom) * 0.5f);
                        startScr = transform2d::worldToLocal(startScr, scrCenter, m_state->activeElement->rotationDeg);
                        curScr = transform2d::worldToLocal(curScr, scrCenter, m_state->activeElement->rotationDeg);
                    }
                    // 标注图元 cornerRadius 以文档物理像素存储（屏幕像素 = 文档像素 * zoom），拖拽按 1:1 屏幕像素映射
                    float newScreenR = CornerRadiusHelper::calculateDraggedRadius(
                        scrBox.left, scrBox.top, scrBox.right, scrBox.bottom,
                        startScr.x, startScr.y,
                        m_state->cornerDragStartRadius * zoom,
                        curScr.x, curScr.y,
                        0.0f,
                        m_state->cornerDragIndex,
                        1.0f);
                    float newR = (std::max)(0.0f, newScreenR / zoom);
                    m_state->activeElement->cornerRadius = std::round(newR);
                    m_state->currentElementCornerRadius = m_state->activeElement->cornerRadius;
                    m_state->toolbarLayoutValid = false;
                    const bool isZh = tools3000::core::isUiLanguageChinese();
                    m_state->loupeToastMessage = CornerRadiusHelper::getToastMessage(
                        CornerRadiusTarget::RectangleMarkup, m_state->activeElement->cornerRadius, isZh);
                    m_state->loupeToastUntil = GetTickCount() + 1200;
                    m_state->lastMousePos = m_state->currentCursor;
                    m_renderer->markMarkupDirty();
                    m_renderer->invalidate();
                } else {
                    const auto curDoc = m_state->screenToDoc(
                        static_cast<float>(m_state->currentCursor.x),
                        static_cast<float>(m_state->currentCursor.y));
                    if (m_state->hasManipulateStartElement) {
                        // 快照原点驱动：每次从拖拽起点快照计算总位移，彻底消灭夹紧死区、圆整侵蚀与累积漂移
                        const int totalDx = static_cast<int>(std::lround(curDoc.x - m_state->manipulateStartDocPt.x));
                        const int totalDy = static_cast<int>(std::lround(curDoc.y - m_state->manipulateStartDocPt.y));
                        m_state->longCanvas.lastManipulateDocPt = curDoc;
                        LOG_TRACE("CaptureInput: manipulating element from snapshot dragHandle={}, totalDx={}, totalDy={}",
                                  static_cast<int>(m_state->dragHandle), totalDx, totalDy);
                        const bool isPureTranslate =
                            (m_state->dragHandle == HitArea::None || m_state->dragHandle == HitArea::TextMoveBorder);
                        if (isPureTranslate) {
                            const uint32_t savedId = m_state->activeElement->id;
                            const bool savedActive = m_state->activeElement->isActive;
                            const bool savedEditing = m_state->activeElement->isEditing;
                            const size_t savedCaret = m_state->activeElement->textCaret;
                            const size_t savedSelAnchor = m_state->activeElement->textSelAnchor;
                            const uint32_t savedLastTick = m_state->activeElement->textLastCaretTick;
                            *m_state->activeElement = m_state->manipulateStartElement;
                            m_state->activeElement->id = savedId;
                            m_state->activeElement->isActive = savedActive;
                            m_state->activeElement->isEditing = savedEditing;
                            m_state->activeElement->textCaret = savedCaret;
                            m_state->activeElement->textSelAnchor = savedSelAnchor;
                            m_state->activeElement->textLastCaretTick = savedLastTick;
                            // 平移文本框期间绝不调用 syncTextElementWrapWidth：彻底杜绝每帧清空 textRenderSize 击穿排字缓存与右移乱折行
                            m_state->activeElement->moveBy(totalDx, totalDy);
                        } else {
                            m_state->activeElement->resizeFromSnapshot(
                                m_state->manipulateStartElement, totalDx, totalDy, m_state->dragHandle);
                            if (m_state->activeElement->tool == MarkupTool::Text) {
                                syncTextElementWrapWidth(*m_state->activeElement);
                            }
                            if (m_state->activeElement->tool == MarkupTool::Number && m_state->dragHandle == HitArea::RT) {
                                m_state->currentStrokeWidth = static_cast<int>(std::round(m_state->activeElement->thickness));
                                m_state->toolbarLayoutValid = false;
                            } else if (m_state->activeElement->tool == MarkupTool::Magnifier &&
                                       (m_state->dragHandle == HitArea::LensOffset || m_state->dragHandle == HitArea::FocusSource)) {
                                const auto sel = currentSelectionRect();
                                const int selW = std::max(1, static_cast<int>(std::round(sel.right - sel.left)));
                                const int selH = std::max(1, static_cast<int>(std::round(sel.bottom - sel.top)));
                                if (m_state->dragHandle == HitArea::LensOffset) {
                                    const int rx = m_state->activeElement->effectiveMagnifierRx();
                                    const int ry = m_state->activeElement->effectiveMagnifierRy();
                                    const int loX = std::min(rx, selW / 2);
                                    const int hiX = std::max(loX, selW - rx);
                                    const int loY = std::min(ry, selH / 2);
                                    const int hiY = std::max(loY, selH - ry);
                                    m_state->activeElement->endPt.x = std::clamp(m_state->activeElement->endPt.x, loX, hiX);
                                    m_state->activeElement->endPt.y = std::clamp(m_state->activeElement->endPt.y, loY, hiY);
                                } else {
                                    m_state->activeElement->startPt.x = std::clamp(m_state->activeElement->startPt.x, 1, std::max(1, selW - 1));
                                    m_state->activeElement->startPt.y = std::clamp(m_state->activeElement->startPt.y, 1, std::max(1, selH - 1));
                                }
                                m_state->toolbarLayoutValid = false;
                            }
                        }
                        m_state->lastMousePos = m_state->currentCursor;
                        if (isPureTranslate && m_renderer->isElementDragSpriteActive(m_state->activeElement->id)) {
                            // GPU 硬件直通 120FPS 平移快路径：仅更新平移量与重绘，0 CPU 克隆、0 cvtColor、0 整图上传
                            m_renderer->updateElementDragSpriteOffset(
                                static_cast<float>(totalDx), static_cast<float>(totalDy));
                            m_renderer->invalidate();
                        } else {
                            m_renderer->markMarkupDirty();
                            m_renderer->invalidate();
                        }
                    } else {
                        int dx = m_state->currentCursor.x - m_state->lastMousePos.x;
                        int dy = m_state->currentCursor.y - m_state->lastMousePos.y;
                        if (m_state->isLongImageMode()) {
                            dx = static_cast<int>(std::trunc(curDoc.x - m_state->longCanvas.lastManipulateDocPt.x));
                            dy = static_cast<int>(std::trunc(curDoc.y - m_state->longCanvas.lastManipulateDocPt.y));
                            m_state->longCanvas.lastManipulateDocPt.x += static_cast<float>(dx);
                            m_state->longCanvas.lastManipulateDocPt.y += static_cast<float>(dy);
                        }
                        if (m_state->dragHandle == HitArea::None || m_state->dragHandle == HitArea::TextMoveBorder) {
                            m_state->activeElement->moveBy(dx, dy);
                        } else {
                            m_state->activeElement->resize(dx, dy, m_state->dragHandle);
                            if (m_state->activeElement->tool == MarkupTool::Text) {
                                syncTextElementWrapWidth(*m_state->activeElement);
                            }
                        }
                        m_state->lastMousePos = m_state->currentCursor;
                        m_renderer->markMarkupDirty();   // 元素几何变了，合成缓存失效
                        m_renderer->invalidate();        // 立即触发 Direct2D 实时重绘
                    }
                }
            } else if (m_state->isMarking) {
                updateMarkup(m_state->currentCursor);
                m_renderer->invalidate();        // 拖拽预览走 D2D，合成图不变
            } else if (m_state->dragging) {
                // 拖拽框选过程中立即隐藏快捷键提示层，把全屏视野还给用户
                ShortcutHintOverlay::instance().hide();
                float canvasMaxW = 0.0f, canvasMaxH = 0.0f;
                if (m_renderer && m_renderer->getRenderTarget()) {
                    const auto sz = m_renderer->getRenderTarget()->GetSize();
                    canvasMaxW = sz.width;
                    canvasMaxH = sz.height;
                } else if (!m_state->frozenScreen.empty()) {
                    canvasMaxW = static_cast<float>(m_state->frozenScreen.cols);
                    canvasMaxH = static_cast<float>(m_state->frozenScreen.rows);
                }

                const bool spaceDown = (GetKeyState(VK_SPACE) & 0x8000) != 0;
                if (spaceDown) {
                    // Space 键按住时：整体平移当前选区并严守画布边界（Snipaste 核心交互机制）
                    const int dx = m_state->currentCursor.x - m_state->lastMousePos.x;
                    const int dy = m_state->currentCursor.y - m_state->lastMousePos.y;
                    panSelectionEndpointsClamped(
                        m_state->dragStart, m_state->dragEnd, dx, dy, canvasMaxW, canvasMaxH);
                    m_state->dragSpacePanActive = true;
                } else {
                    m_state->dragSpacePanActive = false;
                    m_state->dragEnd = resolveConstrainedDragEnd(
                        m_state->dragStart, m_state->currentCursor, m_state->aspectRatio, canvasMaxW, canvasMaxH);
                }
                m_state->lastMousePos = m_state->currentCursor;
                m_renderer->invalidate();
            } else {
                if ((int)m_state->state.load() == (int)OverlayState::Selecting && !m_state->dragging) {
                    if (m_state->mode == OverlayMode::RecordRegion) {
                        const float cpx = static_cast<float>(m_state->currentCursor.x);
                        const float cpy = static_cast<float>(m_state->currentCursor.y);
                        auto inRectF = [&](const D2D1_RECT_F& r) -> bool {
                            return r.right > r.left && r.bottom > r.top &&
                                   cpx >= r.left && cpx <= r.right && cpy >= r.top && cpy <= r.bottom;
                        };
                        int nextHov = -1;
                        if (inRectF(m_state->recordModeDock.btnRegionRect)) nextHov = 0;
                        else if (inRectF(m_state->recordModeDock.btnWindowRect)) nextHov = 1;
                        else if (inRectF(m_state->recordModeDock.btnFullscreenRect)) nextHov = 2;
                        if (nextHov != m_state->recordModeDock.hoveredIndex) {
                            m_state->recordModeDock.hoveredIndex = nextHov;
                            m_renderer->invalidate();
                        }
                        const bool overRecordUi =
                            inRectF(m_state->recordModeDock.dockRect) ||
                            (m_state->dropdownMenu.type != DropdownType::None &&
                             (inRectF(m_state->dropdownMenu.menuRect) || inRectF(m_state->dropdownMenu.childMenuRect)));
                        if (overRecordUi) {
                            m_state->lastMousePos = m_state->currentCursor;
                            m_renderer->invalidate();
                            updateHoverCursor(m_state->currentCursor);
                            return 0;
                        }
                    }
                    if (m_state->options.autoDetectWindow) {
                        POINT screenPt = m_state->currentCursor;
                        int offX = GetSystemMetrics(SM_XVIRTUALSCREEN);
                        int offY = GetSystemMetrics(SM_YVIRTUALSCREEN);
                        screenPt.x += offX;
                        screenPt.y += offY;

                        // 光标防抖锁定：
                        // 1. 距离上次有效探测点微移 < 3px 时跳过重复探测，彻底消除 1~2px 手抖触发边缘高频跳变；
                        // 2. 已处于滚轮/Tab 手动锁定的高层级且仍在选区包围盒内（含 6px 容差），保留当前层级。
                        bool preserveHierarchy = false;
                        const bool withinMicroJitter =
                            !m_state->detectedWindowHierarchy.empty() &&
                            m_lastDetectScreenPt.x != INT_MIN &&
                            (std::abs(screenPt.x - m_lastDetectScreenPt.x) +
                             std::abs(screenPt.y - m_lastDetectScreenPt.y)) < 3;
                        if (withinMicroJitter ||
                            (m_state->currentCursor.x == m_state->lastMousePos.x &&
                             m_state->currentCursor.y == m_state->lastMousePos.y &&
                             !m_state->detectedWindowHierarchy.empty())) {
                            preserveHierarchy = true;
                        } else if (m_state->detectedWindowHierarchyIndex > 0 &&
                            m_state->detectedWindow.right > m_state->detectedWindow.left &&
                            m_state->detectedWindow.bottom > m_state->detectedWindow.top) {
                            RECT guardRect = m_state->detectedWindow;
                            guardRect.left -= 6;
                            guardRect.top -= 6;
                            guardRect.right += 6;
                            guardRect.bottom += 6;
                            POINT clientPt = m_state->currentCursor;
                            if (PtInRect(&guardRect, clientPt)) {
                                preserveHierarchy = true;
                            }
                        }

                        if (!preserveHierarchy) {
                            const double nowMs = steadyClockNowMs();
                            m_cursorVelocity.update(screenPt, nowMs);
                            const bool hasActiveVisualRect =
                                (m_state->detectedWindow.right > m_state->detectedWindow.left &&
                                 m_state->detectedWindow.bottom > m_state->detectedWindow.top);
                            if (m_cursorVelocity.fastSweeping && hasActiveVisualRect) {
                                // 第 2 层高速扫屏节流：大跨度甩鼠标横穿密集 DOM 时暂停沿途逐帧抢切，
                                // 仅保活 48ms 减速落地探针（不重置已有计时器防饥饿），停手即精准锁定。
                                const bool alreadyWaitingSettle = m_hasPendingFastSweepProbe;
                                m_pendingFastSweepScreenPt = screenPt;
                                m_hasPendingFastSweepProbe = true;
                                m_lastDetectScreenPt = screenPt;
                                if (!alreadyWaitingSettle && hwnd && IsWindow(hwnd)) {
                                    SetTimer(hwnd, DETECT_FAST_SWEEP_SETTLE_TIMER_ID, kFastSweepSettleMs, nullptr);
                                }
                            } else {
                                cancelPendingFastSweepProbe(hwnd);
                                updateWindowDetectionAtCursor(hwnd, screenPt, /*allowAsyncRefine=*/true);
                            }
                        }
                    } else {
                        cancelAllDetectionStabilizers(hwnd);
                        m_cursorVelocity.reset();
                        m_state->detectedWindow = {};
                        m_state->detectedWindowCornerRadius = 0.0f;
                        m_state->animDetectedWindowRect = {};
                        m_state->targetDetectedWindowRect = {};
                        m_state->isHierarchyAnimating = false;
                        m_state->hierarchyAnimFastExpansion = false;
                        m_lastHierarchyAnimQpc = 0;
                        m_state->detectedWindowHierarchy.clear();
                        m_state->detectedWindowHierarchyDescriptions.clear();
                        m_state->detectedWindowHierarchyRadii.clear();
                    }
                }

                // 多项二级菜单「鼠标移过即显、移出即隐」控制器（严格安全走廊防抖）
                updateHoverMenuStateOnMouseMove(hwnd, m_state->currentCursor, false);

                // 探测多码二维码结果浮窗悬停态
                if (m_state->qrResultPopup.visible &&
                    m_state->qrResultPopup.panelRect.right > m_state->qrResultPopup.panelRect.left) {
                    const auto overQrRect = [&](const D2D1_RECT_F& rc) {
                        return rc.right > rc.left && rc.bottom > rc.top &&
                               m_state->currentCursor.x >= rc.left && m_state->currentCursor.x <= rc.right &&
                               m_state->currentCursor.y >= rc.top && m_state->currentCursor.y <= rc.bottom;
                    };
                    const bool nextClose = overQrRect(m_state->qrResultPopup.closeRect);
                    int nextRow = -1;
                    int nextAction = 0;
                    if (!nextClose && overQrRect(m_state->qrResultPopup.panelRect)) {
                        for (int i = 0; i < static_cast<int>(m_state->qrResultPopup.rows.size()); ++i) {
                            const auto& row = m_state->qrResultPopup.rows[static_cast<size_t>(i)];
                            if (row.isUrl && overQrRect(row.openRect)) {
                                nextRow = i;
                                nextAction = 2;
                                break;
                            }
                            if (overQrRect(row.copyRect)) {
                                nextRow = i;
                                nextAction = 1;
                                break;
                            }
                            if (overQrRect(row.rowRect)) {
                                nextRow = i;
                                nextAction = 0;
                                break;
                            }
                        }
                    }
                    if (nextClose != m_state->qrResultPopup.hoveredClose ||
                        nextRow != m_state->qrResultPopup.hoveredRow ||
                        nextAction != m_state->qrResultPopup.hoveredAction) {
                        m_state->qrResultPopup.hoveredClose = nextClose;
                        m_state->qrResultPopup.hoveredRow = nextRow;
                        m_state->qrResultPopup.hoveredAction = nextAction;
                        m_renderer->invalidate();
                    }
                }

                // 探测二维码胶囊及多码切换/打开链接独立热区悬停态
                if (!m_state->detectedQrText.empty() && m_state->qrChipRect.right > m_state->qrChipRect.left) {
                    const auto overRect = [&](const D2D1_RECT_F& rc) {
                        return rc.right > rc.left && rc.bottom > rc.top &&
                               m_state->currentCursor.x >= rc.left && m_state->currentCursor.x <= rc.right &&
                               m_state->currentCursor.y >= rc.top && m_state->currentCursor.y <= rc.bottom;
                    };
                    const bool hoverChip = overRect(m_state->qrChipRect);
                    const bool hoverOpen = m_state->detectedQrIsUrl && overRect(m_state->qrChipOpenRect);
                    const bool hoverCycle = (m_state->detectedQrItems.size() > 1) && overRect(m_state->qrChipCycleRect);
                    if (hoverChip != m_state->isQrChipHovered ||
                        hoverOpen != m_state->isQrOpenHovered ||
                        hoverCycle != m_state->isQrCycleHovered) {
                        m_state->isQrChipHovered = hoverChip;
                        m_state->isQrOpenHovered = hoverOpen;
                        m_state->isQrCycleHovered = hoverCycle;
                        m_renderer->invalidate();
                    }
                }
                m_renderer->invalidate();        // 十字准星/动态放大镜跟随光标
            }

            m_state->lastMousePos = m_state->currentCursor;
            updateHoverCursor(m_state->currentCursor);
            return 0;
        }

        case WM_LBUTTONUP: {
            if (!this) break;

            if (m_state->pressedToolbarButton.active) {
                completeToolbarButtonPress(hwnd, {GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)});
                return 0;
            }

            if (m_state->isLongImageMode() &&
                m_state->longCanvas.dragMode != CaptureState::LongCanvasDragMode::None) {
                const auto prevDrag = m_state->longCanvas.dragMode;
                m_state->longCanvas.dragMode = CaptureState::LongCanvasDragMode::None;
                if (prevDrag == CaptureState::LongCanvasDragMode::MinimapCropTop ||
                    prevDrag == CaptureState::LongCanvasDragMode::MinimapCropBottom) {
                    prepareMarkupBase();
                }
                m_state->toolbarLayoutValid = false;
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->toolbarCustomizer.inlineDragActive) {
                bool cfgChanged = false;
                finishInlineToolbarDrag(*m_state, m_state->currentCursor, cfgChanged);
                if (cfgChanged) { m_state->toolbarLayoutValid = false; m_state->hasLockedToolbarAnchor = false; rebuildToolbarButtons(currentSelectionRect()); }
                m_renderer->invalidate(); updateHoverCursor(m_state->currentCursor); return 0;
            }
            if (m_state->toolbarCustomizer.visible && m_state->toolbarCustomizer.pointerDown &&
                handleToolbarPanelClick(m_state->currentCursor, true)) return 0;

            if (m_state->isDraggingToolbar) {
                m_state->isDraggingToolbar = false;
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->stylePopover.isDraggingSlider) {
                m_state->stylePopover.isDraggingSlider = false;
                saveUserMarkupPreferences(*m_state);
                updateHoverMenuStateOnMouseMove(hwnd, m_state->currentCursor, false);
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->isErasingStroke) {
                m_state->isErasingStroke = false;
                m_state->hasLastEraserPt = false;
                if (m_state->hasEraserSnapshot) {
                    m_state->hasEraserSnapshot = false;
                    if (m_state->eraserMutated) {
                        m_state->markup.commitUndoSnapshot(std::move(m_state->eraserStartSnapshot));
                        m_renderer->markMarkupDirty();
                    }
                }
                m_state->eraserMutated = false;
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->sliderPopup.isDragging) {
                m_state->sliderPopup.isDragging = false;
                saveUserMarkupPreferences(*m_state);
                updateHoverMenuStateOnMouseMove(hwnd, m_state->currentCursor, false);
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->isAdjustingCornerRadius) {
                m_state->isAdjustingCornerRadius = false;
                if (m_state->beautyShell.enabled) {
                    tools3000::core::ConfigManager::instance().set<int>(
                        "/capture/beautyShellRadius", static_cast<int>(std::round(m_state->beautyShell.cornerRadius)));
                } else {
                    tools3000::core::ConfigManager::instance().set<double>(
                        "/screenshot/cornerRadius", static_cast<double>(m_state->cornerRadius));
                }
                prepareMarkupBase();
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->isAdjustingSelection) {
                m_state->isAdjustingSelection = false;
                m_state->hasSelAdjustStart = false;
                m_state->selAdjustHandle = HitArea::None;
                RECT winRc{};
                int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                if (hwnd && IsWindow(hwnd) && GetWindowRect(hwnd, &winRc)) {
                    vx = winRc.left;
                    vy = winRc.top;
                }
                RECT selScreen{
                    std::min(m_state->dragStart.x, m_state->dragEnd.x) + vx,
                    std::min(m_state->dragStart.y, m_state->dragEnd.y) + vy,
                    std::max(m_state->dragStart.x, m_state->dragEnd.x) + vx,
                    std::max(m_state->dragStart.y, m_state->dragEnd.y) + vy
                };
                if (selScreen.right <= selScreen.left) selScreen.right = selScreen.left + 1;
                if (selScreen.bottom <= selScreen.top) selScreen.bottom = selScreen.top + 1;
                if (HMONITOR selMon = MonitorFromRect(&selScreen, MONITOR_DEFAULTTONEAREST)) {
                    m_lastDpiMonitor = selMon;
                    const UINT dpiX = tools3000::core::dpi::effectiveDpiForMonitor(selMon);
                    const float newScale = tools3000::core::dpi::scaleForDpi(dpiX);
                    if (std::abs(newScale - m_state->dpiScale) >= 0.01f) {
                        m_state->dpiScale = newScale;
                        (void)m_renderer->updateDpiScale(newScale);
                    }
                }
                prepareMarkupBase();
                m_state->hasLockedToolbarAnchor = false;
                m_state->toolbarLayoutValid = false;
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->isSelectingText) {
                m_state->isSelectingText = false;
                m_renderer->markMarkupDirty();
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->isManipulating) {
                const bool hadDragSprite = m_renderer->isElementDragSpriteActive();
                if (hadDragSprite) {
                    m_renderer->endElementDragSprite();
                    m_renderer->markMarkupDirty();
                }
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text) {
                    const float dpiScale = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
                    float unscaled = m_state->activeElement->fontSize / dpiScale;
                    tools3000::core::ConfigManager::instance().set<double>(
                        "/capture/markup/text/fontSize", static_cast<double>(unscaled));
                    const POINT releasePt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                    const double moveDist = std::hypot(
                        static_cast<double>(releasePt.x - m_state->textManipulateStart.x),
                        static_cast<double>(releasePt.y - m_state->textManipulateStart.y));
                    if (!m_state->activeElement->isEditing && m_state->dragHandle == HitArea::None && moveDist <= 4.0) {
                        // 原地点击非编辑态文本框：进入编辑态并将光标精准定位到点击字缝（补全完整排版参数 typo）
                        m_state->activeElement->isEditing = true;
                        m_state->textEditEnteredTick = GetTickCount();
                        const cv::Point local = toMarkupPoint(releasePt);
                        const std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(m_state->activeElement->text);
                        const float maxContentW = syncTextElementWrapWidth(*m_state->activeElement);
                        const auto typo = CaptureTextEditor::makeTypographySpec(
                            m_state->activeElement->fontFamily,
                            m_state->activeElement->fontBold,
                            m_state->activeElement->fontItalic,
                            m_state->activeElement->fontUnderline,
                            static_cast<int>(m_state->activeElement->textAlign),
                            m_state->activeElement->textMaxWidth,
                            m_state->activeElement->hasCustomTextWidth,
                            m_state->activeElement->fontSize);
                        const auto layout = CaptureTextEditor::buildLayout(
                            wstr, m_state->activeElement->fontSize, maxContentW, typo);
                        const cv::Point2f relPt = computeTextLocalRel(*m_state->activeElement, local);
                        const size_t hitIdx = CaptureTextEditor::hitTestCaretIndex(layout, wstr, relPt.x, relPt.y);
                        m_state->activeElement->textCaret = hitIdx;
                        m_state->activeElement->textSelAnchor = hitIdx;
                        m_state->activeElement->textLastCaretTick = GetTickCount();
                        m_state->textPreferredCaretX = -1.0f;
                        SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                        syncImeCompositionWindow(hwnd);
                        m_renderer->markMarkupDirty();
                    } else if (m_state->activeElement->isEditing) {
                        // 编辑态平移或缩放文本框后同步 IME 候选窗到最新位置
                        syncImeCompositionWindow(hwnd);
                    }
                }
                if (m_state->hasManipulateSnapshot) {
                    m_state->hasManipulateSnapshot = false;
                    if (!MarkupEngine::elementsEquivalent(
                            m_state->manipulateStartSnapshot.elements,
                            m_state->markup.exportElements())) {
                        m_state->markup.commitUndoSnapshot(std::move(m_state->manipulateStartSnapshot));
                        m_renderer->markMarkupDirty();
                    }
                }
                m_state->isManipulating = false;
                if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Inpaint) {
                    // 结束拖拽/缩放/旋转后立刻将智能消除从极速预览 LOD 升级为精修质量（并触发后台 AI 无痕精修）
                    m_renderer->markMarkupDirty();
                }
                m_state->hasManipulateStartElement = false;
                m_state->dragHandle = HitArea::None;
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (m_state->isMarking) {
                if (m_state->isDrawingMultiPointLine) {
                    // 多点连线已在 WM_LBUTTONDOWN 记录锚点，抬起左键保持橡皮筋继续延伸至下一点
                    m_renderer->invalidate();
                    updateHoverCursor(m_state->currentCursor);
                    return 0;
                }
                finishMarkup({GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)});
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            if (!m_state->dragging) break;
            const POINT releasePt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            float canvasMaxW = 0.0f, canvasMaxH = 0.0f;
            if (m_renderer && m_renderer->getRenderTarget()) {
                const auto sz = m_renderer->getRenderTarget()->GetSize();
                canvasMaxW = sz.width;
                canvasMaxH = sz.height;
            } else if (!m_state->frozenScreen.empty()) {
                canvasMaxW = static_cast<float>(m_state->frozenScreen.cols);
                canvasMaxH = static_cast<float>(m_state->frozenScreen.rows);
            }
            const bool spaceDownOnRelease = (GetKeyState(VK_SPACE) & 0x8000) != 0;
            const bool preserveSpacePannedRect =
                m_state->dragSpacePanActive &&
                std::abs(releasePt.x - m_state->lastMousePos.x) <= 2 &&
                std::abs(releasePt.y - m_state->lastMousePos.y) <= 2;
            if (spaceDownOnRelease) {
                const int dx = releasePt.x - m_state->lastMousePos.x;
                const int dy = releasePt.y - m_state->lastMousePos.y;
                panSelectionEndpointsClamped(
                    m_state->dragStart, m_state->dragEnd, dx, dy, canvasMaxW, canvasMaxH);
            } else if (!preserveSpacePannedRect) {
                // 与 WM_MOUSEMOVE 100% 共享唯一比例解算器，根治锁定比例拉框松手瞬间缩水回弹
                m_state->dragEnd = resolveConstrainedDragEnd(
                    m_state->dragStart, releasePt, m_state->aspectRatio, canvasMaxW, canvasMaxH);
            }
            m_state->dragging = false;
            m_state->dragSpacePanActive = false;

            int w = std::abs(m_state->dragEnd.x - m_state->dragStart.x);
            int h = std::abs(m_state->dragEnd.y - m_state->dragStart.y);

            auto showSelectedShortcutHints = [&]() {
                if (!m_state->options.showShortcutHints || m_state->state.load() == OverlayState::Idle) return;
                const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                RECT sel = {
                    std::min(m_state->dragStart.x, m_state->dragEnd.x) + vx,
                    std::min(m_state->dragStart.y, m_state->dragEnd.y) + vy,
                    std::max(m_state->dragStart.x, m_state->dragEnd.x) + vx,
                    std::max(m_state->dragStart.y, m_state->dragEnd.y) + vy
                };
                MONITORINFO mi{sizeof(mi)};
                const HMONITOR hMon = MonitorFromRect(&sel, MONITOR_DEFAULTTONEAREST);
                RECT workArea{
                    vx, vy,
                    vx + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    vy + GetSystemMetrics(SM_CYVIRTUALSCREEN)
                };
                if (hMon && GetMonitorInfoW(hMon, &mi)) {
                    workArea = mi.rcWork;
                }
                const LONG monW = std::max<LONG>(1, workArea.right - workArea.left);
                const LONG monH = std::max<LONG>(1, workArea.bottom - workArea.top);
                const bool isLargeWindowOrScreenSelection =
                    (sel.right - sel.left) >= (monW * 55) / 100 ||
                    (sel.bottom - sel.top) >= (monH * 60) / 100;
                std::vector<RECT> initialAvoid;
                if (!isLargeWindowOrScreenSelection) {
                    initialAvoid.push_back(sel);
                }
                ShortcutHintOverlay::instance().show(
                    m_state->mode == OverlayMode::RecordRegion
                        ? ShortcutHintContext::RecordSelecting
                        : ShortcutHintContext::CaptureSelected,
                    {LONG_MIN, LONG_MIN},
                    initialAvoid);
            };

            auto syncDpiToLockedSelectionMonitor = [&]() {
                RECT winRc{};
                int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                if (hwnd && IsWindow(hwnd) && GetWindowRect(hwnd, &winRc)) {
                    vx = winRc.left;
                    vy = winRc.top;
                }
                RECT selScreen{
                    std::min(m_state->dragStart.x, m_state->dragEnd.x) + vx,
                    std::min(m_state->dragStart.y, m_state->dragEnd.y) + vy,
                    std::max(m_state->dragStart.x, m_state->dragEnd.x) + vx,
                    std::max(m_state->dragStart.y, m_state->dragEnd.y) + vy
                };
                if (selScreen.right <= selScreen.left) selScreen.right = selScreen.left + 1;
                if (selScreen.bottom <= selScreen.top) selScreen.bottom = selScreen.top + 1;
                HMONITOR selMon = MonitorFromRect(&selScreen, MONITOR_DEFAULTTONEAREST);
                if (selMon) {
                    m_lastDpiMonitor = selMon;
                    const UINT dpiX = tools3000::core::dpi::effectiveDpiForMonitor(selMon);
                    const float newScale = tools3000::core::dpi::scaleForDpi(dpiX);
                    if (std::abs(newScale - m_state->dpiScale) >= 0.01f) {
                        m_state->dpiScale = newScale;
                        if (!m_renderer->updateDpiScale(newScale)) {
                            LOG_WARN("截图覆盖层 DPI 文本资源更新失败: dpi={}", dpiX);
                        }
                    }
                }
                m_state->hasLockedToolbarAnchor = false;
                m_state->toolbarLayoutValid = false;
            };

            if (w > 3 && h > 3) {
                m_state->recordSetup.scopeMode = RecordScopeMode::Region;
                m_state->recordSetup.lockTargetWindow = false;
                m_state->recordSetup.targetWindowHwnd = nullptr;
                m_state->recordSetup.targetWindowTitle.clear();
                m_state->state = OverlayState::Selected;
                m_state->isMarkupToolActive = false;
                syncDpiToLockedSelectionMonitor();
                prepareMarkupBase();
                showSelectedShortcutHints();
                m_renderer->invalidate();
            } else {
                // 拖拽太小，视为点击——吸附到检测的窗口
                if (m_state->detectedWindow.right > m_state->detectedWindow.left &&
                    m_state->detectedWindow.bottom > m_state->detectedWindow.top) {
                    cancelAllDetectionStabilizers(hwnd);
                    m_state->isHierarchyAnimating = false;
                    m_state->hierarchyAnimFastExpansion = false;
                    m_lastHierarchyAnimQpc = 0;
                    m_state->animDetectedWindowRect = {};
                    m_state->targetDetectedWindowRect = {};
                    KillTimer(hwnd, RENDER_TIMER_ID);
                    m_state->dragStart = {static_cast<LONG>(m_state->detectedWindow.left),
                                         static_cast<LONG>(m_state->detectedWindow.top)};
                    m_state->dragEnd = {static_cast<LONG>(m_state->detectedWindow.right),
                                       static_cast<LONG>(m_state->detectedWindow.bottom)};
                    // 单击吸附探测元素时按其真实几何比例呈现，清除残留固定比例锁以防 HUD 表里不一
                    m_state->aspectRatio = AspectRatioPreset::Free;
                    m_state->cornerRadius = m_state->detectedWindowCornerRadius; // 自动继承现代 Win11 窗口圆角
                    // 录屏模式下单击命中可捕获顶层窗口时自动挂载 WGC 防遮挡窗口录制（支持一键切换回区域录）
                    m_state->recordSetup.targetWindowHwnd = nullptr;
                    m_state->recordSetup.targetWindowTitle.clear();
                    m_state->recordSetup.lockTargetWindow = false;
                    if (m_state->mode == OverlayMode::RecordRegion &&
                        m_lastDetectedTopHwnd &&
                        isWgcWindowCaptureSupported() &&
                        isCapturableTopLevelWindow(m_lastDetectedTopHwnd)) {
                        m_state->recordSetup.scopeMode = RecordScopeMode::Window;
                        m_state->recordSetup.targetWindowHwnd = m_lastDetectedTopHwnd;
                        m_state->recordSetup.lockTargetWindow = true;
                        wchar_t tbuf[128]{};
                        const int tlen = GetWindowTextW(m_lastDetectedTopHwnd, tbuf, static_cast<int>(std::size(tbuf)));
                        if (tlen > 0) {
                            m_state->recordSetup.targetWindowTitle.assign(tbuf, static_cast<size_t>(tlen));
                        }
                    } else if (m_state->mode == OverlayMode::RecordRegion) {
                        m_state->recordSetup.scopeMode = RecordScopeMode::Region;
                    }
                    m_state->state = OverlayState::Selected;
                    m_state->isMarkupToolActive = false;
                    syncDpiToLockedSelectionMonitor();
                    prepareMarkupBase();
                    showSelectedShortcutHints();
                    m_renderer->invalidate();
                } else {
                    if (m_cancelCb) m_cancelCb();
                }
            }
            updateHoverCursor(m_state->currentCursor);
            return 0;
        }

        case WM_LBUTTONDBLCLK: {
            if (this && ((int)m_state->state.load() == (int)OverlayState::Selected ||
                         (int)m_state->state.load() == (int)OverlayState::Marking)) {
                m_renderer->markMarkupDirty();
                POINT pt = {GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                if (m_state->isLongImageMode()) {
                    const auto inPanel = [&](const D2D1_RECT_F& rc) {
                        return rc.right > rc.left && pt.x >= rc.left && pt.x <= rc.right &&
                               pt.y >= rc.top && pt.y <= rc.bottom;
                    };
                    if (inPanel(m_state->longCanvas.topHeaderRect) ||
                        inPanel(m_state->longCanvas.minimapPanelRect)) {
                        return handleMessage(hwnd, WM_LBUTTONDOWN, wParam, lParam);
                    }
                }
                rebuildToolbarButtons(currentSelectionRect());
                // 双击顶部尺寸胶囊：原地激活精确像素尺寸 (W × H) 行内输入，绝不误触发双击确认截图
                if (m_state->sizeHudRect.right > m_state->sizeHudRect.left &&
                    pt.x >= m_state->sizeHudRect.left && pt.x <= m_state->sizeHudRect.right &&
                    pt.y >= m_state->sizeHudRect.top && pt.y <= m_state->sizeHudRect.bottom) {
                    beginSizeInlineEdit(hwnd);
                    updateHoverCursor(pt);
                    return 0;
                }
                if (m_state->toolbarGripRect.right > m_state->toolbarGripRect.left &&
                    pt.x >= m_state->toolbarGripRect.left && pt.x <= m_state->toolbarGripRect.right &&
                    pt.y >= m_state->toolbarGripRect.top && pt.y <= m_state->toolbarGripRect.bottom) {
                    m_state->hasCustomToolbarPos = false;
                    m_state->hasLockedToolbarAnchor = false;
                    m_state->isDraggingToolbar = false;
                    m_state->toolbarLayoutValid = false;
                    const bool zh = tools3000::core::isUiLanguageChinese();
                    m_state->loupeToastUntil = GetTickCount() + 1400;
                    m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已恢复工具栏自动跟随", L"Toolbar auto-follow restored");
                    m_renderer->invalidate();
                    updateHoverCursor(pt);
                    return 0;
                }
                auto* hitBtn = hitTestToolbar(pt);
                if (m_state->isDrawingMultiPointLine && hitBtn == nullptr &&
                    !isPointInsideRectF(pt, m_state->primaryToolbarRect) &&
                    !isPointInsideRectF(pt, m_state->secondaryToolbarRect)) {
                    finalizeMultiPointLine(m_state->multiPointDocVertices.size() >= 2);
                    updateHoverCursor(pt);
                    return 0;
                }
                const bool inSel = isPointInSelection(pt);
                const float markupHandleScale = m_state->resolveMarkupHandleScale();
                HitArea selBoxHit = hitTestSelectionBox(pt);
                const auto selRectF = currentSelectionRect();
                const auto rawDocPt = m_state->screenToDoc(static_cast<float>(pt.x), static_cast<float>(pt.y));
                const cv::Point rawLocal(
                    static_cast<int>(std::lround(rawDocPt.x - selRectF.left)),
                    static_cast<int>(std::lround(rawDocPt.y - selRectF.top)));
                const cv::Point local = inSel ? toMarkupPoint(pt) : rawLocal;
                const HitArea activeElemDblHit =
                    (m_state->activeElement && m_state->activeElement->isActive)
                        ? m_state->activeElement->hitTestEx(local, 5, markupHandleScale)
                        : HitArea::None;
                if (selBoxHit == HitArea::CornerRadius &&
                    activeElemDblHit == HitArea::CornerRadius &&
                    m_state->activeElement && m_state->activeElement->supportsCornerRadiusHandles()) {
                    selBoxHit = HitArea::None;
                }

                // 双击棒棒糖旋转柄（即使伸出选区边界）：一键无损归零 0°
                if (m_state->activeElement && m_state->activeElement->isActive && m_state->activeElement->supportsRotation()) {
                    if (activeElemDblHit == HitArea::Rotate) {
                        if (transform2d::isRotated(m_state->activeElement->rotationDeg)) {
                            auto snapBefore = m_state->markup.captureSnapshot();
                            m_state->activeElement->rotationDeg = 0.0f;
                            m_state->markup.commitUndoSnapshot(std::move(snapBefore));
                            const bool isZh = tools3000::core::isUiLanguageChinese();
                            transform2d::RotationSnapResult zeroSnap{0.0f, true, false};
                            m_state->loupeToastMessage = transform2d::formatRotationToast(zeroSnap, isZh);
                            m_state->loupeToastUntil = GetTickCount() + 1200;
                            SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                            m_renderer->markMarkupDirty();
                            m_renderer->invalidate();
                        }
                        updateHoverCursor(pt);
                        return 0;
                    }
                }

                const bool activeElemHit = inSel && (activeElemDblHit != HitArea::None);
                HitResult hit = (inSel && !activeElemHit)
                    ? m_state->markup.getElementAtEx(local, 5, markupHandleScale)
                    : HitResult{};

                const DoubleClickIntent intent = resolveDoubleClickIntent(
                    *m_state, pt, inSel, selBoxHit, activeElemHit || (hit.element != nullptr), hitBtn);

                switch (intent) {
                    case DoubleClickIntent::ForwardPointerDown:
                        return handleMessage(hwnd, WM_LBUTTONDOWN, wParam, lParam);

                    case DoubleClickIntent::RepeatToolbarAction:
                        return handleMessage(hwnd, WM_LBUTTONDOWN, wParam, lParam);

                    case DoubleClickIntent::ConsumeNoOp:
                        if (hitBtn && isTerminalToolbarCommand(hitBtn->command) &&
                            !(m_state->lastTerminalToolbarCommand == hitBtn->command &&
                              m_state->lastTerminalToolbarTriggerTick != 0 &&
                              (GetTickCount() - m_state->lastTerminalToolbarTriggerTick) <= GetDoubleClickTime())) {
                            return handleMessage(hwnd, WM_LBUTTONDOWN, wParam, lParam);
                        }
                        return 0;

                    case DoubleClickIntent::ToggleSelectionCornerRadius:
                        if (m_state->beautyShell.enabled) {
                            m_state->beautyShell.cornerRadius = (m_state->beautyShell.cornerRadius > 0.0f) ? 0.0f : 16.0f;
                            tools3000::core::ConfigManager::instance().set<int>(
                                "/capture/beautyShellRadius", static_cast<int>(std::round(m_state->beautyShell.cornerRadius)));
                        } else {
                            m_state->cornerRadius = (m_state->cornerRadius > 0.0f) ? 0.0f : 12.0f;
                            tools3000::core::ConfigManager::instance().set<double>(
                                "/screenshot/cornerRadius", static_cast<double>(m_state->cornerRadius));
                        }
                        prepareMarkupBase();
                        m_renderer->invalidate();
                        return 0;

                    case DoubleClickIntent::EditOrSelectMarkupElement: {
                        auto enterTextWordSelection = [&](MarkupElement& elem) {
                            const bool wasAlreadyEditing = elem.isEditing;
                            const DWORD nowTick = GetTickCount();
                            const bool justEnteredFromFirstClick =
                                wasAlreadyEditing &&
                                m_state->textEditEnteredTick != 0 &&
                                (nowTick - m_state->textEditEnteredTick) <= GetDoubleClickTime();
                            elem.isEditing = true;
                            m_state->textEditEnteredTick = 0;
                            m_state->isSelectingText = false;
                            m_state->isManipulating = false;
                            m_state->hasManipulateStartElement = false;
                            const std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(elem.text);
                            const float maxContentW = syncTextElementWrapWidth(elem);
                            const auto typo = CaptureTextEditor::makeTypographySpec(
                                elem.fontFamily, elem.fontBold, elem.fontItalic, elem.fontUnderline,
                                static_cast<int>(elem.textAlign), elem.textMaxWidth, elem.hasCustomTextWidth, elem.fontSize);
                            const auto layout = CaptureTextEditor::buildLayout(
                                wstr, elem.fontSize, maxContentW, typo);
                            const cv::Point2f relPt = computeTextLocalRel(elem, local);
                            const size_t hitIdx = CaptureTextEditor::hitTestCaretIndex(layout, wstr, relPt.x, relPt.y);
                            if (!wasAlreadyEditing || justEnteredFromFirstClick) {
                                // 首次双击非编辑态文本框进入编辑：按鼠标点击落点精准定位插入光标，不整词选中、不跳末尾
                                elem.textCaret = hitIdx;
                                elem.textSelAnchor = hitIdx;
                            } else {
                                const auto [curS, curE] = CaptureTextEditor::normalizedRange(wstr, elem.textCaret, elem.textSelAnchor);
                                if (curE > curS && !(curS == 0 && curE == wstr.size())) {
                                    // 已选中单个词块时再次双击：平滑升级为全选当前文本框全文
                                    CaptureTextEditor::selectAll(wstr, elem.textCaret, elem.textSelAnchor);
                                } else {
                                    CaptureTextEditor::selectWordAt(wstr, hitIdx, elem.textCaret, elem.textSelAnchor);
                                }
                            }
                            elem.textLastCaretTick = nowTick;
                            m_state->textPreferredCaretX = -1.0f;
                            SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
                            syncShortcutHintContext();
                        };

                        if (activeElemHit) {
                            if (activeElemDblHit == HitArea::CornerRadius &&
                                m_state->activeElement->supportsCornerRadiusHandles()) {
                                const cv::Rect bbox = m_state->activeElement->getBoundingBox();
                                const float maxR = (std::min)(static_cast<float>(bbox.width), static_cast<float>(bbox.height)) * 0.5f;
                                const float targetR = (m_state->activeElement->cornerRadius > 0.5f)
                                    ? 0.0f
                                    : (std::min)(12.0f, maxR);
                                auto snapBefore = m_state->markup.captureSnapshot();
                                m_state->activeElement->cornerRadius = std::round(targetR);
                                m_state->currentElementCornerRadius = m_state->activeElement->cornerRadius;
                                m_state->markup.commitUndoSnapshot(std::move(snapBefore));
                                const bool isZh = tools3000::core::isUiLanguageChinese();
                                m_state->loupeToastMessage = CornerRadiusHelper::getToastMessage(
                                    CornerRadiusTarget::RectangleMarkup, m_state->activeElement->cornerRadius, isZh);
                                m_state->loupeToastUntil = GetTickCount() + 1200;
                                m_state->toolbarLayoutValid = false;
                                m_renderer->markMarkupDirty();
                                m_renderer->invalidate();
                                updateHoverCursor(pt);
                                return 0;
                            }
                            if (m_state->activeElement->tool == MarkupTool::Text) {
                                const HitArea dblHit = activeElemDblHit;
                                // 双击四边中点胶囊手柄：一键恢复自动贴合文字内容（Figma / Keynote 级微交互）
                                if (dblHit == HitArea::L || dblHit == HitArea::R ||
                                    dblHit == HitArea::T || dblHit == HitArea::B) {
                                    auto snapBefore = m_state->markup.captureSnapshot();
                                    bool changed = false;
                                    if ((dblHit == HitArea::L || dblHit == HitArea::R) &&
                                        m_state->activeElement->hasCustomTextWidth) {
                                        m_state->activeElement->hasCustomTextWidth = false;
                                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                                        syncTextElementWrapWidth(*m_state->activeElement);
                                        changed = true;
                                    } else if ((dblHit == HitArea::T || dblHit == HitArea::B) &&
                                               m_state->activeElement->customTextBoxHeight > 0.0f) {
                                        m_state->activeElement->customTextBoxHeight = 0.0f;
                                        m_state->activeElement->textRenderSize = cv::Size(0, 0);
                                        changed = true;
                                    }
                                    if (changed) {
                                        m_state->markup.commitUndoSnapshot(std::move(snapBefore));
                                        m_renderer->markMarkupDirty();
                                        m_renderer->invalidate();
                                    }
                                    return 0;
                                }
                                enterTextWordSelection(*m_state->activeElement);
                                m_state->currentTool = MarkupTool::Text;
                                m_state->currentColor = m_state->activeElement->color;
                                m_state->currentTextOutline = m_state->activeElement->textOutline;
                                m_state->currentTextOutlineColor = m_state->activeElement->textOutlineColor;
                                m_state->toolbarLayoutValid = false;
                                m_renderer->markMarkupDirty();
                                m_renderer->invalidate();
                            }
                            return 0;
                        }
                        if (hit.element) {
                            if (m_state->activeElement && m_state->activeElement != hit.element) {
                                m_state->activeElement->isActive = false;
                                m_state->activeElement->isEditing = false;
                            }
                            m_state->activeElement = hit.element;
                            m_state->activeElement->isActive = true;
                            m_state->isMarkupToolActive = true;
                            m_state->currentTool = hit.element->tool;
                            m_state->currentStrokeWidth = static_cast<int>(std::round(hit.element->thickness));
                            m_state->currentLineStyle = hit.element->lineStyle;
                            m_state->currentArrowStyle = hit.element->arrowStyle;
                            m_state->currentSmoothCurve = hit.element->smoothCurve;
                            if (hit.element->tool == MarkupTool::Line) {
                                m_state->currentLineArrowEnabled = hit.element->hasCustomCaps;
                            }
                            if (hit.element->hasCustomCaps) {
                                m_state->currentStartCap = hit.element->startCap;
                                m_state->currentEndCap = hit.element->endCap;
                            } else if (hit.element->tool == MarkupTool::Arrow) {
                                switch (hit.element->arrowStyle) {
                                    case ArrowStyle::Thin:
                                        m_state->currentStartCap = LineCapStyle::None;
                                        m_state->currentEndCap = LineCapStyle::OpenArrow;
                                        break;
                                    case ArrowStyle::Tech:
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
                            }
                            m_state->currentElementCornerRadius = hit.element->cornerRadius;
                            if (hit.element->tool == MarkupTool::Magnifier) {
                                m_state->currentMagnifierColor = hit.element->color;
                                m_state->magnifierShowBadge = hit.element->fill;
                                m_state->currentMagnifierShape = hit.element->numberShape;
                                m_state->dynamicMagnifierScale = hit.element->magnifierScale;
                                const bool unsetEnd = !hit.element->hasLeaderArrow &&
                                                      hit.element->endPt.x == 0 && hit.element->endPt.y == 0 &&
                                                      (hit.element->startPt.x != 0 || hit.element->startPt.y != 0);
                                const cv::Point lc = unsetEnd ? hit.element->startPt : hit.element->endPt;
                                m_state->magnifierCalloutMode =
                                    std::hypot(static_cast<double>(lc.x - hit.element->startPt.x),
                                               static_cast<double>(lc.y - hit.element->startPt.y)) > 8.0;
                            } else if (hit.element->tool == MarkupTool::Spotlight) {
                                m_state->currentColor = hit.element->color;
                                m_state->currentSpotlightEllipse = hit.element->spotlightEllipse;
                                m_state->currentSpotlightDimAlpha = hit.element->spotlightDimAlpha;
                                m_state->currentSpotlightBorder = hit.element->spotlightShowBorder;
                            } else {
                                m_state->currentColor = hit.element->color;
                                m_state->currentFillMode = hit.element->fill;
                                m_state->currentNumberShape = hit.element->numberShape;
                                if (hit.element->tool == MarkupTool::Number) {
                                    m_state->currentNumberFormat = hit.element->numberFormat;
                                    m_state->currentNumberHideLabel = hit.element->hideNumberLabel;
                                }
                            }
                            if (hit.element->tool == MarkupTool::Blur) {
                                m_state->currentMosaicType = 1;
                            } else if (hit.element->tool == MarkupTool::Mosaic) {
                                m_state->currentMosaicType = 0;
                            }
                            if (hit.element->tool == MarkupTool::Text) {
                                m_state->currentTextOutline = hit.element->textOutline;
                                m_state->currentTextOutlineColor = hit.element->textOutlineColor;
                                enterTextWordSelection(*m_state->activeElement);
                            } else {
                                if (hit.element->tool == MarkupTool::Arrow) {
                                    m_state->currentArrowShadow = hit.element->textShadow;
                                    m_state->currentArrowOutlineWidth = hit.element->hasCustomOutline
                                        ? std::clamp(static_cast<int>(std::round(hit.element->outlineThickness)), 0, 12)
                                        : 0;
                                    if (hit.element->hasCustomOutline && !hit.element->textOutlineColor.isAuto()) {
                                        m_state->currentArrowOutlineColor = hit.element->textOutlineColor;
                                    }
                                } else if ((hit.element->tool == MarkupTool::Rectangle || hit.element->tool == MarkupTool::Ellipse) &&
                                           hit.element->hasCustomOutline) {
                                    m_state->currentShapeBorderWidth = std::clamp(static_cast<int>(std::round(hit.element->outlineThickness)), 0, 12);
                                    m_state->currentShapeBorderColor = hit.element->textOutlineColor;
                                } else if (hit.element->hasCustomOutline) {
                                    m_state->currentOutlineWidth = static_cast<int>(std::round(hit.element->outlineThickness));
                                    m_state->currentTextOutlineColor = hit.element->textOutlineColor;
                                }
                                m_state->activeElement->isEditing = false;
                            }
                            m_state->toolbarLayoutValid = false;
                            m_renderer->markMarkupDirty();
                            m_renderer->invalidate();
                        }
                        return 0;
                    }

                    case DoubleClickIntent::BeginAnnotationAtPoint:
                        beginMarkup(pt);
                        m_renderer->invalidate();
                        updateHoverCursor(pt);
                        return 0;

                    case DoubleClickIntent::ConfirmSelectionAndCopy:
                        if (m_confirmCb) m_confirmCb({CaptureCompletionAction::Default});
                        return 0;
                }
            }
            return 0;
        }

        case WM_RBUTTONUP: {
            if (!this) break;
            m_state->pressedToolbarButton.cancel();
            CaptureShortcutPolicy::cancelShiftTapCandidate(m_state->shiftTapCandidate);

            if (m_state->toolbarCustomizer.visible) {
                closeToolbarCustomizerPopover(*m_state);
                updateHoverCursor(m_state->currentCursor);
                m_renderer->invalidate();
                return 0;
            }

            if (m_state->mode == OverlayMode::Screenshot &&
                ((int)m_state->state.load() == (int)OverlayState::Selected ||
                 (int)m_state->state.load() == (int)OverlayState::Marking)) {
                POINT rpt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                rebuildToolbarButtons(currentSelectionRect());
                const bool onAnyToolbar =
                    isPointInsideRectF(rpt, m_state->primaryToolbarRect) ||
                    isPointInsideRectF(rpt, m_state->toolbarGripRect) ||
                    isPointInsideRectF(rpt, m_state->secondaryToolbarRect);
                if (!m_state->isPointBlockedByCapturePopup(rpt) && onAnyToolbar) {
                    handleToolbarRightClick(hwnd, rpt);
                    return 0;
                }
            } else if (m_state->mode == OverlayMode::RecordRegion &&
                       m_state->recordSetup.format != RecordFormat::GIF &&
                       ((int)m_state->state.load() == (int)OverlayState::Selected ||
                        (int)m_state->state.load() == (int)OverlayState::Marking)) {
                // 录屏选区态下右键点击麦克风分体胶囊：直接原位弹出「麦克风输入源」设备选择菜单
                POINT rpt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                rebuildToolbarButtons(currentSelectionRect());
                D2D1_RECT_F micUnion{};
                bool hasMicUnion = false;
                for (const auto& btn : m_state->toolbarButtons) {
                    if (btn.command == ToolbarCommand::RecordToggleMicrophone ||
                        btn.command == ToolbarCommand::RecordSelectMicSource) {
                        if (!hasMicUnion) {
                            micUnion = btn.rect;
                            hasMicUnion = true;
                        } else {
                            micUnion.left = (std::min)(micUnion.left, btn.rect.left);
                            micUnion.right = (std::max)(micUnion.right, btn.rect.right);
                        }
                    }
                }
                if (hasMicUnion &&
                    rpt.x >= micUnion.left && rpt.x <= micUnion.right &&
                    rpt.y >= micUnion.top && rpt.y <= micUnion.bottom) {
                    openDropdownMenu(DropdownType::RecordMicSource, micUnion);
                    m_renderer->invalidate();
                    return 0;
                }
            }
            
            // 0.5 若有任何悬浮弹出菜单处于展开态（下拉菜单 / 滑块 / 子菜单 / 尺寸菜单），右键优先收起菜单，绝不误退标注或清空选区
            if (hasAnyCapturePopupOpen(*m_state)) {
                closeAllCapturePopups(*m_state, true);
                m_renderer->invalidate();
                return 0;
            }

            // 0.8 多点连线创作态下：右键一键完成已点击的多点折线/曲线（若仅 1 个点则干净取消草稿）
            if (m_state->isDrawingMultiPointLine) {
                finalizeMultiPointLine(m_state->multiPointDocVertices.size() >= 2);
                updateHoverCursor(m_state->currentCursor);
                return 0;
            }

            // 1. 正在拖拽选区中：右键取消本次拖拽
            if (m_state->dragging) {
                m_state->dragging = false;
                m_state->state = OverlayState::Selecting;
                m_renderer->invalidate();
                syncShortcutHintContext();
                return 0;
            }

            // 2. 正在编辑文字：右键退出文字编辑
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->isEditing) {
                m_state->activeElement->isEditing = false;
                m_state->isSelectingText = false;
                if (m_state->activeElement->text.empty()) {
                    m_state->markup.removeElement(m_state->activeElement->id);
                    m_state->activeElement = nullptr;
                }
                m_renderer->markMarkupDirty();
                m_renderer->invalidate();
                syncShortcutHintContext();
                return 0;
            }

            // 3. 有激活选中的标注元素：取消选中
            if (m_state->activeElement) {
                m_state->activeElement->isActive = false;
                m_state->activeElement = nullptr;
                m_renderer->markMarkupDirty();
                m_renderer->invalidate();
                syncShortcutHintContext();
                return 0;
            }

            // 3.5 若激活了标注工具：右键取消当前工具，返回选区调整模式
            if (m_state->isMarkupToolActive) {
                m_state->isMarkupToolActive = false;
                m_state->openSubmenu = SubmenuType::None;
                m_state->sliderPopup.type = SliderPopupType::None;
                m_state->toolbarLayoutValid = false;
                m_renderer->invalidate();
                updateHoverCursor(m_state->currentCursor);
                syncShortcutHintContext();
                return 0;
            }

            // 4. 处于选区态（Selected/Marking）：长图模式下右键保持在浏览裁切态（绝不清空长图或标注），普通截图下重置选区
            if ((int)m_state->state.load() == (int)OverlayState::Selected || (int)m_state->state.load() == (int)OverlayState::Marking) {
                if (m_state->isLongImageMode()) {
                    return 0;
                }
                cancelPendingCoarseDetection(hwnd);
                m_state->state = OverlayState::Selecting;
                m_state->dragStart = {0, 0};
                m_state->dragEnd = {0, 0};
                m_state->isHierarchyAnimating = false;
                m_lastHierarchyAnimQpc = 0;
                m_state->animDetectedWindowRect = {};
                m_state->targetDetectedWindowRect = {};
                m_state->primaryToolbarRect = {};
                m_state->secondaryToolbarRect = {};
                m_state->selectionSideRect = {};
                m_state->toolbarLayoutValid = false;
                m_state->markup.clearAll();
                m_renderer->markMarkupDirty();
                m_renderer->invalidate();
                syncShortcutHintContext();
                return 0;
            }

            // 5. 无选区状态下：鼠标右键直接退出截图
            ShortcutHintOverlay::instance().hide();
            if (m_cancelCb) {
                m_cancelCb();
            }
            return 0;
        }

        default:
            return DefWindowProcW(hwnd, msg, wParam, lParam);
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

void CaptureInput::handleToolbarRightClick(HWND hwnd, POINT rpt) {
    D2D1_RECT_F anchorRc = m_state->primaryToolbarRect;
    for (const auto& btn : m_state->toolbarButtons) {
        if (!isPointInsideRectF(rpt, btn.rect)) continue;
        const auto rightAction = resolveToolbarCompletionAction(btn.command, /*isRightClick=*/true);
        if (rightAction == CaptureCompletionAction::QuickSave) { triggerQuickSave(); return; }
        anchorRc = btn.rect; break;
    }
    if (m_state->mode != OverlayMode::Screenshot) return;
    {
        closeAllCapturePopups(*m_state, false);
        const D2D1_SIZE_F surf = (m_renderer && m_renderer->getRenderTarget()) ? m_renderer->getRenderTarget()->GetSize() : D2D1::SizeF(1920.0f, 1080.0f);
        const D2D1_RECT_F vp = resolveCaptureViewportBounds(*m_state, anchorRc, surf);
        openToolbarCustomizerPopover(*m_state, anchorRc, surf, &vp);
        updateHoverCursor(rpt);
    }
    if (m_renderer) m_renderer->invalidate();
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
            if (c.hit(pt) == 2) triggerQuickSave();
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
            else if (ctrl && key == 'S') {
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
