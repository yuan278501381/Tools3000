// ─────────────────────────────────────────────────────────────────────────────
// CaptureInputBeautyAndPopovers.cpp — 美化外壳滑块、悬停下拉菜单、滑块浮窗与工具栏按压定制交互
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureInputInternal.h"
#include "capture/CaptureBindings.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureHoverMenuPolicy.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureMarkupPreferences.h"
#include "capture/CaptureSelectionGeometry.h"
#include "capture/CaptureStylePopover.h"
#include "capture/CaptureToolbarConfig.h"
#include "capture/CaptureToolbarCustomizer.h"
#include "capture/CaptureToolbarLayout.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include <algorithm>
#include <cmath>
#include <string_view>

namespace tools3000::capture {

using namespace input_detail;

namespace input_detail {

bool applyDropdownEmbeddedPaddingSlider(CaptureState& state, float px) noexcept {
    auto& dm = state.dropdownMenu;
    if (!dm.hasEmbeddedSlider || dm.type != DropdownType::BeautyShellPadding) {
        return false;
    }
    const auto& tr = dm.sliderTrackRect;
    const float trackW = tr.right - tr.left;
    if (trackW <= 1.0f) {
        return false;
    }
    const float pct = std::clamp((px - tr.left) / trackW, 0.0f, 1.0f);
    const int minV = dm.sliderMin;
    const int maxV = (std::max)(minV + 1, dm.sliderMax);
    const int val = std::clamp(
        minV + static_cast<int>(std::lround(pct * static_cast<float>(maxV - minV))),
        minV, maxV);
    const bool changed = (state.beautyShell.padding != val) || !state.beautyShell.enabled || (dm.sliderValue != val);
    state.beautyShell.padding = val;
    state.beautyShell.enabled = true;
    dm.originalPadding = val;
    dm.sliderValue = val;
    dm.hoveredIndex = -1;
    for (auto& it : dm.items) {
        if (!it.isSeparator) {
            it.isSelected = (it.id == val);
        }
    }
    state.toolbarLayoutValid = false;
    return changed;
}

bool handleDropdownMenuMouseMove(CaptureState& state, CaptureRenderer* renderer, WPARAM wParam) {
    if (state.dropdownMenu.isDraggingSlider) {
        const float mx = static_cast<float>(state.currentCursor.x);
        if ((wParam & MK_LBUTTON) == 0) {
            state.dropdownMenu.isDraggingSlider = false;
            saveBeautyShellPreferences(state.beautyShell);
            if (renderer) renderer->invalidate();
            return true;
        }
        applyDropdownEmbeddedPaddingSlider(state, mx);
        if (renderer) renderer->invalidate();
        return true;
    }

    if (state.dropdownMenu.type != DropdownType::None) {
        const float mx = static_cast<float>(state.currentCursor.x);
        const float my = static_cast<float>(state.currentCursor.y);
        const auto& sr = state.dropdownMenu.sliderSectionRect;
        const bool inEmbeddedSlider = state.dropdownMenu.hasEmbeddedSlider &&
            sr.right > sr.left && mx >= sr.left && mx <= sr.right && my >= sr.top && my <= sr.bottom;
        const auto cmRect = state.dropdownMenu.childMenuRect;
        const bool inChildMenu =
            cmRect.right > cmRect.left &&
            mx >= cmRect.left && mx <= cmRect.right &&
            my >= cmRect.top && my <= cmRect.bottom;
        if (inEmbeddedSlider) {
            state.dropdownMenu.hoveredChildIndex = -1;
            tools3000::capture::updateDropdownHover(state, -1);
        } else if (inChildMenu &&
            state.dropdownMenu.activeParentIndex >= 0 &&
            state.dropdownMenu.activeParentIndex < static_cast<int>(state.dropdownMenu.items.size())) {
            int hoverChild = -1;
            const auto& cItems = state.dropdownMenu.items[state.dropdownMenu.activeParentIndex].childItems;
            for (int c = 0; c < static_cast<int>(cItems.size()); ++c) {
                const auto& ci = cItems[c];
                if (mx >= ci.rect.left && mx <= ci.rect.right &&
                    my >= ci.rect.top && my <= ci.rect.bottom) {
                    hoverChild = c;
                    break;
                }
            }
            state.dropdownMenu.hoveredChildIndex = hoverChild;
            tools3000::capture::updateDropdownHover(state, state.dropdownMenu.activeParentIndex);
        } else {
            int hoverItem = -1;
            for (int i = 0; i < static_cast<int>(state.dropdownMenu.items.size()); ++i) {
                const auto& item = state.dropdownMenu.items[i];
                if (item.isSeparator || item.rect.right <= item.rect.left) continue;
                if (mx >= item.rect.left && mx <= item.rect.right &&
                    my >= item.rect.top && my <= item.rect.bottom) {
                    hoverItem = i;
                    break;
                }
            }
            if (hoverItem >= 0) {
                state.dropdownMenu.hoveredChildIndex = -1;
                state.dropdownMenu.activeParentIndex =
                    state.dropdownMenu.items[hoverItem].hasChildMenu ? hoverItem : -1;
                tools3000::capture::updateDropdownHover(state, hoverItem);
            } else {
                // 主菜单与子菜单之间的横向跨越桥接防抖走廊，避免移向子菜单途中闪断收起
                bool inBridgeGap = false;
                if (cmRect.right > cmRect.left && state.dropdownMenu.activeParentIndex >= 0) {
                    const auto dmRect = state.dropdownMenu.menuRect;
                    const float gapLeft = (std::min)(dmRect.left, cmRect.left) - 4.0f;
                    const float gapRight = (std::max)(dmRect.right, cmRect.right) + 4.0f;
                    const float gapTop = (std::min)(dmRect.top, cmRect.top) - 4.0f;
                    const float gapBottom = (std::max)(dmRect.bottom, cmRect.bottom) + 4.0f;
                    if (mx >= gapLeft && mx <= gapRight && my >= gapTop && my <= gapBottom) {
                        inBridgeGap = true;
                    }
                }
                if (!inBridgeGap) {
                    state.dropdownMenu.hoveredChildIndex = -1;
                    tools3000::capture::updateDropdownHover(state, -1);
                }
            }
        }
        if (renderer) renderer->invalidate();
    }
    return false;
}

void applySliderPopupPointerDownValue(CaptureState& state,
                                      CaptureRenderer* renderer,
                                      float px,
                                      const std::function<void()>& onPrepareMarkupBase,
                                      const std::function<void(MarkupElement&)>& onEnsureTextBounds) {
    const auto tr = state.sliderPopup.trackRect;
    if (tr.right <= tr.left + 0.001f) return;
    float pct = std::clamp((px - tr.left) / (tr.right - tr.left), 0.0f, 1.0f);
    int val = state.sliderPopup.minValue + static_cast<int>(std::round(pct * (state.sliderPopup.maxValue - state.sliderPopup.minValue)));
    if (state.sliderPopup.type == SliderPopupType::SelectionCornerRadius) {
        if (state.beautyShell.enabled) {
            state.beautyShell.cornerRadius = static_cast<float>(val);
            tools3000::core::ConfigManager::instance().set<int>("/capture/beautyShellRadius", val);
        } else {
            state.cornerRadius = static_cast<float>(val);
            tools3000::core::ConfigManager::instance().set<double>("/screenshot/cornerRadius", static_cast<double>(val));
        }
        if (onPrepareMarkupBase) onPrepareMarkupBase();
    } else if (state.sliderPopup.type == SliderPopupType::CornerRadius) {
        state.currentElementCornerRadius = static_cast<float>(val);
    } else if (state.sliderPopup.type == SliderPopupType::SpotlightDim) {
        state.currentSpotlightDimAlpha = static_cast<float>(std::clamp(val, 15, 85)) / 100.0f;
        tools3000::core::ConfigManager::instance().set<int>("/capture/markup/spotlightDim", std::clamp(val, 15, 85));
    } else if (state.sliderPopup.type == SliderPopupType::TextFontSize) {
        if (state.activeElement && state.activeElement->tool == MarkupTool::Text) {
            state.activeElement->fontSize = static_cast<float>(val);
            if (onEnsureTextBounds) onEnsureTextBounds(*state.activeElement);
        }
        const float curDpi = state.dpiScale > 0.0f ? state.dpiScale : 1.0f;
        tools3000::core::ConfigManager::instance().set<double>("/capture/markup/text/fontSize", static_cast<double>(val) / curDpi);
    } else if (state.sliderPopup.type == SliderPopupType::OutlineWidth) {
        const int clampedW = std::clamp(val, 0, 12);
        if (state.currentTool == MarkupTool::Arrow) {
            state.currentArrowOutlineWidth = clampedW;
        } else if (state.currentTool == MarkupTool::Rectangle || state.currentTool == MarkupTool::Ellipse) {
            state.currentShapeBorderWidth = clampedW;
        } else {
            state.currentOutlineWidth = clampedW;
            if (state.currentTool == MarkupTool::Text) {
                state.currentTextOutline = (clampedW > 0);
            }
        }
    } else {
        state.currentStrokeWidth = val;
    }
    if (state.activeElement) {
        if (state.sliderPopup.type == SliderPopupType::CornerRadius) {
            state.activeElement->cornerRadius = static_cast<float>(val);
        } else if (state.sliderPopup.type == SliderPopupType::SpotlightDim) {
            if (state.activeElement->tool == MarkupTool::Spotlight) {
                state.activeElement->spotlightDimAlpha = state.currentSpotlightDimAlpha;
            }
        } else if (state.sliderPopup.type == SliderPopupType::TextFontSize) {
            state.activeElement->fontSize = static_cast<float>(val);
            state.activeElement->textRenderSize = cv::Size(0, 0);
        } else if (state.sliderPopup.type == SliderPopupType::OutlineWidth) {
            const int clampedW = std::clamp(val, 0, 12);
            state.activeElement->outlineThickness = static_cast<float>(clampedW);
            if (state.activeElement->tool == MarkupTool::Arrow) {
                state.activeElement->hasCustomOutline = (clampedW > 0);
                if (clampedW > 0 && state.activeElement->textOutlineColor.isAuto()) {
                    state.activeElement->textOutlineColor = state.currentArrowOutlineColor;
                }
            } else {
                state.activeElement->hasCustomOutline = true;
                if (state.activeElement->tool == MarkupTool::Text) {
                    state.activeElement->textOutline = (clampedW > 0);
                    state.activeElement->textRenderSize = cv::Size(0, 0);
                }
            }
        } else if (state.sliderPopup.type != SliderPopupType::SelectionCornerRadius) {
            state.activeElement->thickness = static_cast<float>(val);
            if ((state.activeElement->tool == MarkupTool::Rectangle ||
                 state.activeElement->tool == MarkupTool::Ellipse) &&
                state.activeElement->fill && state.currentShapeBorderEnabled) {
                state.activeElement->hasCustomOutline = true;
                state.activeElement->outlineThickness = static_cast<float>(val);
            } else if (state.activeElement->tool == MarkupTool::Mosaic) {
                state.activeElement->mosaicBlockSize = (std::max)(4, val * 2);
            } else if (state.activeElement->tool == MarkupTool::Blur) {
                state.activeElement->mosaicBlockSize = (std::max)(5, val * 3);
            } else if (state.activeElement->tool == MarkupTool::Inpaint) {
                state.activeElement->inpaintRadius = std::clamp(val, 2, 16);
            } else if (state.activeElement->tool == MarkupTool::Watermark) {
                const float curDpi = state.dpiScale > 0.0f ? state.dpiScale : 1.0f;
                state.activeElement->fontSize = std::clamp(12.0f + static_cast<float>(val) * 1.5f, 12.0f, 64.0f) * curDpi;
            }
        }
        state.saveCurrentToToolFamily(state.currentTool);
        if (renderer) renderer->markMarkupDirty();
    }
    state.toolbarLayoutValid = false;
    if (renderer) renderer->invalidate();
}

void applySliderPopupPointerDragValue(CaptureState& state,
                                      CaptureRenderer* renderer,
                                      float px,
                                      const std::function<void()>& onPrepareMarkupBase,
                                      const std::function<void(MarkupElement&)>& onEnsureTextBounds) {
    auto tr = state.sliderPopup.trackRect;
    float pct = std::clamp((px - tr.left) / (tr.right - tr.left), 0.0f, 1.0f);
    int val = state.sliderPopup.minValue + static_cast<int>(std::round(pct * (state.sliderPopup.maxValue - state.sliderPopup.minValue)));
    if (state.sliderPopup.type == SliderPopupType::SelectionCornerRadius) {
        if (state.beautyShell.enabled) {
            state.beautyShell.cornerRadius = static_cast<float>(val);
            tools3000::core::ConfigManager::instance().set<int>("/capture/beautyShellRadius", val);
        } else {
            state.cornerRadius = static_cast<float>(val);
            tools3000::core::ConfigManager::instance().set<double>("/screenshot/cornerRadius", static_cast<double>(val));
        }
        if (onPrepareMarkupBase) onPrepareMarkupBase();
    } else if (state.sliderPopup.type == SliderPopupType::CornerRadius) {
        state.currentElementCornerRadius = static_cast<float>(val);
    } else if (state.sliderPopup.type == SliderPopupType::SpotlightDim) {
        state.currentSpotlightDimAlpha = static_cast<float>(std::clamp(val, 15, 85)) / 100.0f;
        tools3000::core::ConfigManager::instance().set<int>("/capture/markup/spotlightDim", std::clamp(val, 15, 85));
    } else if (state.sliderPopup.type == SliderPopupType::TextFontSize) {
        // 滑块值 val 始终是 DPI 无关的逻辑 DIP：元素物理字号 = val * elemDpi，配置持久化直接保存逻辑 DIP（杜绝二次除以 DPI 缩水）
        const int clampedLogical = std::clamp(val, 10, 144);
        state.currentStrokeWidth = clampedLogical;
        state.familyText.strokeWidth = clampedLogical;
        if (state.activeElement && state.activeElement->tool == MarkupTool::Text) {
            const float elemDpi = resolveElementDpiScale(
                state.activeElement->dpiScale > 0.0f ? state.activeElement->dpiScale : state.dpiScale);
            state.activeElement->fontSize = resolvePhysicalFontSizeFromLogical(
                static_cast<float>(clampedLogical), elemDpi);
            state.activeElement->textRenderSize = cv::Size(0, 0);
            if (onEnsureTextBounds) onEnsureTextBounds(*state.activeElement);
        }
        tools3000::core::ConfigManager::instance().set<double>(
            "/capture/markup/text/fontSize", static_cast<double>(clampedLogical));
    } else if (state.sliderPopup.type == SliderPopupType::OutlineWidth) {
        const int clampedW = std::clamp(val, 0, 12);
        if (state.currentTool == MarkupTool::Arrow) {
            state.currentArrowOutlineWidth = clampedW;
        } else if (state.currentTool == MarkupTool::Rectangle || state.currentTool == MarkupTool::Ellipse) {
            state.currentShapeBorderWidth = clampedW;
        } else {
            state.currentOutlineWidth = clampedW;
            if (state.currentTool == MarkupTool::Text) {
                state.currentTextOutline = (clampedW > 0);
            }
        }
    } else {
        state.currentStrokeWidth = val;
        state.saveCurrentToToolFamily(state.currentTool);
    }
    if (state.activeElement) {
        if (state.sliderPopup.type == SliderPopupType::CornerRadius) {
            state.activeElement->cornerRadius = static_cast<float>(val);
        } else if (state.sliderPopup.type == SliderPopupType::SpotlightDim) {
            if (state.activeElement->tool == MarkupTool::Spotlight) {
                state.activeElement->spotlightDimAlpha = state.currentSpotlightDimAlpha;
            }
        } else if (state.sliderPopup.type == SliderPopupType::TextFontSize) {
            // 已在上方按 DPI 单一事实源对称更新，避免覆盖为未缩放的逻辑像素
        } else if (state.sliderPopup.type == SliderPopupType::OutlineWidth) {
            const int clampedW = std::clamp(val, 0, 12);
            state.activeElement->outlineThickness = static_cast<float>(clampedW);
            if (state.activeElement->tool == MarkupTool::Arrow) {
                state.activeElement->hasCustomOutline = (clampedW > 0);
                if (clampedW > 0 && state.activeElement->textOutlineColor.isAuto()) {
                    state.activeElement->textOutlineColor = state.currentArrowOutlineColor;
                }
            } else {
                state.activeElement->hasCustomOutline = true;
                if (state.activeElement->tool == MarkupTool::Text) {
                    state.activeElement->textOutline = (clampedW > 0);
                    state.activeElement->textRenderSize = cv::Size(0, 0);
                }
            }
        } else if (state.sliderPopup.type != SliderPopupType::SelectionCornerRadius) {
            state.activeElement->thickness = static_cast<float>(val);
            if ((state.activeElement->tool == MarkupTool::Rectangle ||
                 state.activeElement->tool == MarkupTool::Ellipse) &&
                state.activeElement->fill && state.currentShapeBorderEnabled) {
                state.activeElement->hasCustomOutline = true;
                state.activeElement->outlineThickness = static_cast<float>(val);
            } else if (state.activeElement->tool == MarkupTool::Mosaic) {
                state.activeElement->mosaicBlockSize = (std::max)(4, val * 2);
            } else if (state.activeElement->tool == MarkupTool::Blur) {
                state.activeElement->mosaicBlockSize = (std::max)(5, val * 3);
            } else if (state.activeElement->tool == MarkupTool::Inpaint) {
                state.activeElement->inpaintRadius = std::clamp(val, 2, 16);
            } else if (state.activeElement->tool == MarkupTool::Watermark) {
                const float curDpi = state.dpiScale > 0.0f ? state.dpiScale : 1.0f;
                state.activeElement->fontSize = std::clamp(12.0f + static_cast<float>(val) * 1.5f, 12.0f, 64.0f) * curDpi;
            }
        }
        if (renderer) renderer->markMarkupDirty();
    }
    state.toolbarLayoutValid = false;
    if (renderer) renderer->invalidate();
}

} // namespace input_detail

void CaptureInput::rebuildToolbarButtons(const D2D1_RECT_F& selectionRect) {
    if (!m_renderer->getRenderTarget()) return;
    rebuildCaptureToolbar(*m_state, m_state->toolbarAnchorRect(selectionRect),
                          m_renderer->getRenderTarget()->GetSize());
}

void CaptureInput::beginToolbarButtonPress(HWND hwnd, const ToolbarButton& button, int buttonIndex,
                                           bool isSubmenu, bool openShapeModeDropdown) {
    if (!m_state) return;
    const bool alreadyCaptured = (hwnd && GetCapture() == hwnd);
    m_state->pressedToolbarButton.beginPress(button, buttonIndex, isSubmenu, openShapeModeDropdown, !alreadyCaptured);
    if (!alreadyCaptured && hwnd && IsWindow(hwnd)) SetCapture(hwnd);
    if (m_renderer) m_renderer->invalidate();
}

void CaptureInput::completeToolbarButtonPress(HWND hwnd, POINT releasePt) {
    if (!m_state) return;
    // 必须先快照并复位按压态，且仅释放本次临时申请的捕获，严禁破坏 CaptureOverlay 常驻窗口级鼠标捕获
    const auto snap = m_state->pressedToolbarButton.takeAndReset();
    if (snap.acquiredCapture && hwnd && GetCapture() == hwnd) ReleaseCapture();
    if (!snap.active) return;

    const ToolbarButton* strictHit = nullptr;
    if (snap.isSubmenu) {
        if (m_state->openSubmenu == SubmenuType::None) {
            if (m_renderer) m_renderer->invalidate();
            return;
        }
        for (const auto& sbtn : m_state->submenuButtons) {
            if (isPointInsideRectF(releasePt, sbtn.rect)) { strictHit = &sbtn; break; }
        }
    } else {
        strictHit = hitTestToolbar(releasePt);
    }

    const float hitScale = (m_state->toolbarLayoutScale > 0.1f) ? m_state->toolbarLayoutScale : m_state->dpiScale;
    if (CaptureToolbarPressState::shouldTriggerOnRelease(snap, releasePt, hitScale, strictHit)) {
        if (snap.openShapeModeDropdown) {
            openDropdownMenu(DropdownType::ShapeMode, snap.button.rect);
            if (m_renderer) m_renderer->invalidate();
        } else {
            if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text &&
                m_state->activeElement->isEditing &&
                CaptureToolbarPressState::requiresTextEditExit(snap.button.command)) {
                m_state->activeElement->isEditing = false;
                m_state->isSelectingText = false;
                if (m_state->activeElement->text.empty()) {
                    m_state->markup.removeElement(m_state->activeElement->id);
                    m_state->activeElement = nullptr;
                }
                if (m_renderer) m_renderer->markMarkupDirty();
                syncShortcutHintContext();
            }
            if (isTerminalToolbarCommand(snap.button.command)) {
                m_state->lastTerminalToolbarTriggerTick = GetTickCount();
                m_state->lastTerminalToolbarCommand = snap.button.command;
            }
            executeToolbarCommand(snap.button, true);
            if (snap.isSubmenu && m_renderer) m_renderer->invalidate();
        }
    } else if (m_renderer) {
        m_renderer->invalidate();
    }
    if (m_state->state.load() != OverlayState::Idle) {
        m_state->currentCursor = releasePt;
        updateHoverCursor(releasePt);
    }
}

void CaptureInput::cancelToolbarButtonPress() {
    if (m_state && m_state->pressedToolbarButton.cancel() && m_renderer) {
        m_renderer->invalidate();
    }
}

bool CaptureInput::applyToolbarInPlaceToggle(bool restoreAll, std::string_view hideCustomId) {
    nlohmann::json nextHidden = nlohmann::json::array();
    if (restoreAll) {
        if (loadCaptureToolbarHiddenFromConfig().empty()) return false;
    } else {
        if (!isCustomizableCaptureToolbarToolId(hideCustomId)) return false;
        auto hidden = loadCaptureToolbarHiddenFromConfig();
        if (std::find(hidden.begin(), hidden.end(), hideCustomId) != hidden.end()) return false;
        hidden.emplace_back(hideCustomId);
        nextHidden = nlohmann::json(normalizeCaptureToolbarHidden(hidden));
    }
    if (!tools3000::core::ConfigManager::instance().set(kCaptureToolbarHiddenConfigKey, nextHidden)) return false;
    tools3000::core::MessageBridge::instance().pushEvent("capture:toolbarConfigChanged", {
        {"toolbarOrder", loadCaptureToolbarOrderFromConfig()},
        {"toolbarHidden", nextHidden}
    });
    closeAllCapturePopups(*m_state, false);
    m_state->toolbarLayoutValid = false;
    m_state->hasLockedToolbarAnchor = false;
    rebuildToolbarButtons(currentSelectionRect());
    if (m_renderer) m_renderer->invalidate();
    const bool isZh = tools3000::core::isUiLanguageChinese();
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
        restoreAll
            ? tools3000::core::trWCstrFor(isZh, L"已恢复全部截图工具栏按钮", L"All screenshot toolbar buttons restored")
            : tools3000::core::trWCstrFor(isZh,
                L"已隐藏该工具栏按钮（中键点击拖拽柄可恢复，右键工具栏打开定制）",
                L"Toolbar button hidden (middle-click grip to restore, right-click toolbar to customize)")});
    return true;
}

void CaptureInput::handleToolbarMiddleClick(POINT mpt) {
    rebuildToolbarButtons(currentSelectionRect());
    for (const auto& btn : m_state->toolbarButtons) {
        if (!isPointInsideRectF(mpt, btn.rect)) continue;
        const std::string_view customId = resolveCaptureToolbarCustomId(btn);
        if (!customId.empty() && applyToolbarInPlaceToggle(false, customId)) return;
        break;
    }
    (void)applyToolbarInPlaceToggle(true);
}

bool CaptureInput::invokeToolbarButton(std::size_t index) {
    if (!m_state || !m_renderer ||
        (m_state->state != OverlayState::Selected && m_state->state != OverlayState::Marking)) {
        return false;
    }
    rebuildToolbarButtons(currentSelectionRect());
    if (index >= m_state->toolbarButtons.size()) return false;

    // Copy before execution: confirm/cancel callbacks may synchronously change
    // the overlay state and invalidate the backing vector.
    const ToolbarButton button = m_state->toolbarButtons[index];
    executeToolbarCommand(button);
    if (m_renderer) m_renderer->invalidate();
    return true;
}

void CaptureInput::handleToolbarRightClick(HWND hwnd, POINT rpt) {
    (void)hwnd;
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
    const bool expandable = m_state && isHoverExpandableToolbarButton(btn, *m_state);
    if (!expandable) return;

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
            case ToolbarCommand::CycleBeautyTornEdges:
                openDropdownMenu(DropdownType::BeautyShellTornEdges, btn.rect);
                break;
            case ToolbarCommand::CycleBeautyMinimalStyle:
                openDropdownMenu(DropdownType::BeautyShellMinimalStyle, btn.rect);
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
        m_state->dropdownMenu.isDraggingSlider ||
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
        const bool alreadyOpenForHovered = isHoverMenuCurrentlyOpenForButton(*m_state, *hoveredBtn);
        if (alreadyOpenForHovered) {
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

        // 当前无弹窗（尺寸菜单或选区比例弹窗正在打开时不打扰）
        if (!m_state->isSizeMenuOpen && !m_state->aspectRatioPopup.visible) {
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
        if (m_state->sliderPopup.isDragging || m_state->dropdownMenu.isDraggingSlider ||
            (GetKeyState(VK_LBUTTON) & 0x8000) != 0) {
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

void CaptureInput::openDropdownMenu(DropdownType type, const D2D1_RECT_F& anchorRect) {
    if (!m_state) return;
    tools3000::capture::openDropdownMenu(*m_state, type, anchorRect);
    if (m_renderer) m_renderer->invalidate();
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

void CaptureInput::applyAspectRatioPreset(HWND hwnd, AspectRatioPreset preset, bool showToast) {
    (void)hwnd;
    if (!m_state) return;
    m_state->aspectRatio = preset;
    if (preset != AspectRatioPreset::Free) {
        enforceAspectRatioOnCurrentSelection();
    }
    m_state->aspectRatioPopup.reset();
    m_state->hasLockedToolbarAnchor = false;
    m_state->toolbarLayoutValid = false;
    if (showToast) {
        const bool zh = tools3000::core::isUiLanguageChinese();
        m_state->loupeToastUntil = GetTickCount() + 1500;
        if (preset == AspectRatioPreset::Free) {
            m_state->loupeToastMessage = tools3000::core::trWCstrFor(
                zh, L"已解除比例锁定（自由模式）", L"Aspect ratio unlocked (Free)");
        } else {
            m_state->loupeToastMessage =
                std::wstring(tools3000::core::trWCstrFor(zh, L"选区比例: ", L"Aspect Ratio: ")) +
                aspectRatioShortLabel(preset, zh);
        }
    }
    if (m_renderer) {
        m_renderer->invalidate();
    }
}

void CaptureInput::swapSelectionOrientation(HWND hwnd) {
    (void)hwnd;
    if (!m_state) return;
    float maxW = 1.0e6f, maxH = 1.0e6f;
    if (m_state->isLongImageMode()) {
        maxW = static_cast<float>(m_state->longCanvas.docWidth);
        maxH = static_cast<float>(m_state->longCanvas.docHeight);
    } else if (m_state->modelessPinEdit && !m_state->pinEditBaseImage.empty()) {
        maxW = static_cast<float>(m_state->pinEditBaseImage.cols);
        maxH = static_cast<float>(m_state->pinEditBaseImage.rows);
    } else if (m_renderer && m_renderer->getRenderTarget()) {
        const auto s = m_renderer->getRenderTarget()->GetSize();
        maxW = s.width;
        maxH = s.height;
    }

    const RECT curSel{
        (std::min)(m_state->dragStart.x, m_state->dragEnd.x),
        (std::min)(m_state->dragStart.y, m_state->dragEnd.y),
        (std::max)(m_state->dragStart.x, m_state->dragEnd.x),
        (std::max)(m_state->dragStart.y, m_state->dragEnd.y)
    };
    const AspectRatioPreset swappedPreset = swapAspectRatioPreset(m_state->aspectRatio);
    m_state->aspectRatio = swappedPreset;
    const RECT nextSel = (swappedPreset != AspectRatioPreset::Free)
        ? computeSelectionRectForAspectRatio(curSel, swappedPreset, maxW, maxH, 8.0f)
        : computeSwappedOrientationSelectionRect(curSel, maxW, maxH, 8.0f);
    m_state->dragStart = {nextSel.left, nextSel.top};
    m_state->dragEnd = {nextSel.right, nextSel.bottom};
    prepareMarkupBase();
    m_state->hasLockedToolbarAnchor = false;
    m_state->toolbarLayoutValid = false;

    const bool zh = tools3000::core::isUiLanguageChinese();
    m_state->loupeToastUntil = GetTickCount() + 1500;
    if (swappedPreset != AspectRatioPreset::Free) {
        m_state->loupeToastMessage =
            std::wstring(tools3000::core::trWCstrFor(zh, L"选区比例: ", L"Aspect Ratio: ")) +
            aspectRatioShortLabel(swappedPreset, zh);
    } else {
        m_state->loupeToastMessage = tools3000::core::trWCstrFor(
            zh, L"已互换选区横竖方向", L"Swapped selection orientation");
    }
    if (m_renderer) {
        m_renderer->invalidate();
    }
}

void CaptureInput::openOrToggleAspectRatioPopup(const D2D1_RECT_F& anchorRect) {
    if (!m_state) return;
    const bool sameAnchor =
        m_state->aspectRatioPopup.visible &&
        std::abs(m_state->aspectRatioPopup.anchorRect.left - anchorRect.left) <= 2.0f &&
        std::abs(m_state->aspectRatioPopup.anchorRect.top - anchorRect.top) <= 2.0f;
    if (sameAnchor) {
        m_state->aspectRatioPopup.reset();
        if (m_renderer) m_renderer->invalidate();
        return;
    }

    closeAllCapturePopups(*m_state, true);
    m_state->aspectRatioPopup.visible = true;
    m_state->aspectRatioPopup.anchorRect = anchorRect;

    const D2D1_SIZE_F surfaceSize = (m_renderer && m_renderer->getRenderTarget())
        ? m_renderer->getRenderTarget()->GetSize()
        : D2D1::SizeF(1920.0f, 1080.0f);
    const D2D1_RECT_F vp = resolveCaptureViewportBounds(*m_state, anchorRect, surfaceSize);
    const float scale = resolveCaptureToolbarUiScale(*m_state, vp);
    const D2D1_RECT_F* avoidBar = (m_state->secondaryToolbarRect.right > m_state->secondaryToolbarRect.left)
        ? &m_state->secondaryToolbarRect
        : nullptr;
    const auto lay = computeAspectRatioPopupLayout(anchorRect, surfaceSize, scale, &vp, avoidBar);
    m_state->aspectRatioPopup.panelRect = lay.panelRect;
    m_state->aspectRatioPopup.swapButtonRect = lay.swapButtonRect;
    m_state->aspectRatioPopup.itemRects = lay.itemRects;
    m_state->aspectRatioPopup.scale = lay.scale;
    if (m_renderer) m_renderer->invalidate();
}

bool CaptureInput::handleAspectRatioPopupClick(HWND hwnd, POINT point) {
    if (!m_state || !m_state->aspectRatioPopup.visible) return false;
    const float px = static_cast<float>(point.x);
    const float py = static_cast<float>(point.y);
    const auto inR = [&](const D2D1_RECT_F& r) noexcept {
        return r.right > r.left && r.bottom > r.top &&
               px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
    };

    const auto& pop = m_state->aspectRatioPopup;
    if (inR(pop.swapButtonRect)) {
        swapSelectionOrientation(hwnd);
        return true;
    }
    for (std::size_t i = 0; i < pop.itemRects.size(); ++i) {
        if (inR(pop.itemRects[i])) {
            applyAspectRatioPreset(hwnd, static_cast<AspectRatioPreset>(i), true);
            return true;
        }
    }
    if (inR(pop.panelRect)) {
        return true;
    }
    const D2D1_RECT_F prevAnchor = pop.anchorRect;
    m_state->aspectRatioPopup.reset();
    if (m_renderer) m_renderer->invalidate();
    return inR(prevAnchor);
}

bool CaptureInput::updateAspectRatioPopupHover(POINT point) {
    if (!m_state || !m_state->aspectRatioPopup.visible) return false;
    const float px = static_cast<float>(point.x);
    const float py = static_cast<float>(point.y);
    const auto inR = [&](const D2D1_RECT_F& r) noexcept {
        return r.right > r.left && r.bottom > r.top &&
               px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
    };
    auto& pop = m_state->aspectRatioPopup;
    const bool nextSwap = inR(pop.swapButtonRect);
    int nextPreset = -1;
    if (!nextSwap) {
        for (std::size_t i = 0; i < pop.itemRects.size(); ++i) {
            if (inR(pop.itemRects[i])) {
                nextPreset = static_cast<int>(i);
                break;
            }
        }
    }
    if (nextSwap != pop.hoveredSwap || nextPreset != pop.hoveredPreset) {
        pop.hoveredSwap = nextSwap;
        pop.hoveredPreset = nextPreset;
        if (m_renderer) m_renderer->invalidate();
        return true;
    }
    return false;
}

} // namespace tools3000::capture
