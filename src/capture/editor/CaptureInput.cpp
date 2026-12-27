// ─────────────────────────────────────────────────────────────────────────────
// CaptureInput.cpp — 截图输入核心：光标/选区几何、标注起止、窗口探测与消息分发中枢
// ─────────────────────────────────────────────────────────────────────────────

#include <algorithm>
#include "core/i18n/UiI18n.h"
#include <windowsx.h>
#include "capture/editor/CaptureInputInternal.h"
#include "capture/editor/CaptureOverlay.h"
#include "capture/core/CaptureHistory.h"
#include "capture/editor/CaptureHistoryRecallHelper.h"
#include "capture/core/ClipboardUtils.h"
#include "capture/pin/PinWindow.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/editor/ScrollCaptureOverlay.h"
#include "capture/editor/ScrollCaptureEditorOverlay.h"
#include "capture/core/ShortcutHintOverlay.h"
#include "capture/core/CornerRadiusHelper.h"
#include "capture/editor/CaptureToolbarLayout.h"
#include "capture/editor/CaptureToolbarCustomizer.h"
#include "capture/core/CaptureToolbarConfig.h"
#include "capture/editor/CaptureToolbarAccessibility.h"
#include "capture/core/CaptureDetectionMotion.h"
#include "capture/core/ElementHierarchyPolicy.h"
#include "capture/core/CaptureSelectionGeometry.h"
#include "capture/core/CaptureInteractionPolicy.h"
#include "capture/core/CaptureColorFormatter.h"
#include "capture/core/MarkupPathGeometry.h"
#include "capture/core/CaptureShortcutPolicy.h"
#include "capture/core/CaptureTextEditor.h"
#include "capture/editor/CaptureDropdownMenu.h"
#include "capture/editor/CaptureStylePopover.h"
#include "capture/core/CaptureMarkupPreferences.h"
#include "capture/core/CaptureHudPalette.h"
#include "capture/core/MarkupBaseHelper.h"
#include "capture/editor/CaptureModelessPinHelper.h"
#include "capture/core/MarkupInpaintPipeline.h"
#include "capture/core/MarkupArrowGeometry.h"
#include "capture/core/MarkupCurvedText.h"
#include "capture/core/MarkupTransform2D.h"
#include "capture/core/WatermarkRenderer.h"
#include "capture/core/TextAnnotationHelper.h"
#include "ocr/OcrEngine.h"
#include <opencv2/imgproc.hpp>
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

namespace input_detail {

float getTargetAspectRatio(AspectRatioPreset preset) {
    return resolveAspectRatioValue(preset);
}

std::string formatColorText(ColorFormatType type, int r, int g, int b) {
    return formatCapturedColorText(type, r, g, b);
}


HCURSOR cursorForArea(HitArea area, int cornerIndex, float dpiScale, bool isDragging, float rotationDeg) {
    if (isVertexHitArea(area)) {
        return LoadCursor(nullptr, IDC_HAND);
    }
    if (area == HitArea::Rotate) {
        return CornerRadiusHelper::getRotateCursor(dpiScale, isDragging);
    }
    if (transform2d::isRotated(rotationDeg) &&
        (area == HitArea::LT || area == HitArea::T || area == HitArea::RT || area == HitArea::R ||
         area == HitArea::RB || area == HitArea::B || area == HitArea::LB || area == HitArea::L)) {
        const int axis = transform2d::rotatedResizeCursorAxis(static_cast<int>(area), rotationDeg);
        return CornerRadiusHelper::getResizeCursor(axis, dpiScale);
    }
    switch (area) {
        case HitArea::LT:
        case HitArea::RB:
            return CornerRadiusHelper::getResizeCursor(0, dpiScale);
        case HitArea::RT:
        case HitArea::LB:
            return CornerRadiusHelper::getResizeCursor(1, dpiScale);
        case HitArea::L:
        case HitArea::R:
            return CornerRadiusHelper::getResizeCursor(2, dpiScale);
        case HitArea::T:
        case HitArea::B:
            return CornerRadiusHelper::getResizeCursor(3, dpiScale);
        case HitArea::Body:
        case HitArea::LensOffset:
            return LoadCursor(nullptr, IDC_SIZEALL);
        case HitArea::FocusSource:
            return LoadCursor(nullptr, IDC_HAND);
        case HitArea::CornerRadius:
            return CaptureInput::getCornerRadiusLiveCursor(cornerIndex, dpiScale, isDragging);
        default:
            return LoadCursor(nullptr, IDC_ARROW);
    }
}

DWORD filterIndexForFormat(ImageFormat format) {
    switch (format) {
        case ImageFormat::JPEG: return 2;
        case ImageFormat::BMP: return 3;
        case ImageFormat::WebP: return 4;
        default: return 1;
    }
}

const wchar_t* extensionForFormat(ImageFormat format) {
    switch (format) {
        case ImageFormat::JPEG: return L"jpg";
        case ImageFormat::BMP: return L"bmp";
        case ImageFormat::WebP: return L"webp";
        default: return L"png";
    }
}

ImageFormat formatForSavePath(const std::filesystem::path& path, DWORD filterIndex) {
    auto extension = path.extension().wstring();
    std::transform(extension.begin(), extension.end(), extension.begin(), ::towlower);
    if (extension == L".jpg" || extension == L".jpeg") return ImageFormat::JPEG;
    if (extension == L".bmp") return ImageFormat::BMP;
    if (extension == L".webp") return ImageFormat::WebP;
    if (extension == L".png") return ImageFormat::PNG;
    switch (filterIndex) {
        case 2: return ImageFormat::JPEG;
        case 3: return ImageFormat::BMP;
        case 4: return ImageFormat::WebP;
        default: return ImageFormat::PNG;
    }
}


void pushCoalescedElementUndo(CaptureState& state, DWORD coalesceWindowMs) {
    if (!state.activeElement) return;
    const DWORD now = GetTickCount();
    const uint32_t id = state.activeElement->id;
    if (id != 0 &&
        state.lastCoalescedUndoElemId == id &&
        (now - state.lastCoalescedUndoTick) <= coalesceWindowMs) {
        state.lastCoalescedUndoTick = now;
        return;
    }
    state.markup.pushUndoSnapshot();
    state.lastCoalescedUndoElemId = id;
    state.lastCoalescedUndoTick = now;
}

void resetCoalescedUndo(CaptureState& state) noexcept {
    state.lastCoalescedUndoElemId = 0;
    state.lastCoalescedUndoTick = 0;
}


} // namespace input_detail

HCURSOR CaptureInput::getBeautifulCrosshairCursor(float dpiScale) {
    const float resolvedScale = CornerRadiusHelper::resolveEffectiveCursorScale(dpiScale);
    int scaleBucket = std::clamp(static_cast<int>(std::round(resolvedScale * 100.0f)), 100, 600);
    static std::unordered_map<int, HCURSOR> s_cursors;
    auto it = s_cursors.find(scaleBucket);
    if (it != s_cursors.end() && it->second) return it->second;

    const float effScale = scaleBucket / 100.0f;
    const int rawSz = std::clamp(static_cast<int>(std::round(48.0f * effScale)), 48, 160);
    const int sz = (rawSz / 2) * 2;
    const int mid = sz / 2;

    BITMAPINFO bmi = {};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = sz;
    bmi.bmiHeader.biHeight = -sz; // Top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    uint32_t* pixels = nullptr;
    HDC hdc = GetDC(nullptr);
    HBITMAP hbmColor = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, reinterpret_cast<void**>(&pixels), nullptr, 0);
    ReleaseDC(nullptr, hdc);

    if (!hbmColor || !pixels) {
        HCURSOR fallback = LoadCursor(nullptr, IDC_CROSS);
        s_cursors[scaleBucket] = fallback;
        return fallback;
    }

    // 初始化为完全透明 (0x00000000)
    std::fill_n(pixels, sz * sz, 0x00000000);

    auto setPixelARGB = [&](int x, int y, uint32_t argb) {
        if (x >= 0 && x < sz && y >= 0 && y < sz) {
            pixels[y * sz + x] = argb;
        }
    };

    const uint32_t COLOR_WHITE = 0xFFFFFFFF; // 100% 不透明纯白
    const uint32_t COLOR_BLACK = 0xFF000000; // 100% 不透明纯黑

    // 精致修长准星 (纤细美学)，随 DPI 缩放比例自适应臂长
    const int startDist = std::max(3, static_cast<int>(std::round(3.0f * effScale)));
    const int endDist = std::clamp(static_cast<int>(std::round(18.0f * effScale)), startDist + 6, mid - 3);

    // 水平臂 (左、右)
    for (int dist = startDist; dist <= endDist; ++dist) {
        int xs[2] = { mid - dist, mid + dist };
        for (int x : xs) {
            // 1px 纯白内芯
            setPixelARGB(x, mid, COLOR_WHITE);
            // 上下 1px 细黑描边
            setPixelARGB(x, mid - 1, COLOR_BLACK);
            setPixelARGB(x, mid + 1, COLOR_BLACK);
        }
    }

    // 垂直臂 (上、下)
    for (int dist = startDist; dist <= endDist; ++dist) {
        int ys[2] = { mid - dist, mid + dist };
        for (int y : ys) {
            // 1px 纯白内芯
            setPixelARGB(mid, y, COLOR_WHITE);
            // 左右 1px 细黑描边
            setPixelARGB(mid - 1, y, COLOR_BLACK);
            setPixelARGB(mid + 1, y, COLOR_BLACK);
        }
    }

    // 四个端点外侧封口黑边
    setPixelARGB(mid - (endDist + 1), mid, COLOR_BLACK);
    setPixelARGB(mid + (endDist + 1), mid, COLOR_BLACK);
    setPixelARGB(mid, mid - (endDist + 1), COLOR_BLACK);
    setPixelARGB(mid, mid + (endDist + 1), COLOR_BLACK);

    // 中心微孔 4 个内端封口黑边
    setPixelARGB(mid - (startDist - 1), mid, COLOR_BLACK);
    setPixelARGB(mid + (startDist - 1), mid, COLOR_BLACK);
    setPixelARGB(mid, mid - (startDist - 1), COLOR_BLACK);
    setPixelARGB(mid, mid + (startDist - 1), COLOR_BLACK);

    // 针对 32-bit ARGB 光标创建 1-bit 单色掩码
    // Windows GDI 对 32位 ARGB 图标的 AND 掩码要求：
    // 行步长按 2 字节（WORD, 16-bit）向上对齐，初始全部设为 0xFF（即透明）
    // 对于 alpha > 0 的不透明像素，对应位清零（0 表示采用彩色层 alpha 混合）
    const int maskStride = ((sz + 15) / 16) * 2;
    std::vector<uint8_t> maskBits(static_cast<size_t>(maskStride) * sz, 0xFF);
    for (int y = 0; y < sz; ++y) {
        for (int x = 0; x < sz; ++x) {
            if ((pixels[y * sz + x] & 0xFF000000u) != 0) {
                maskBits[static_cast<size_t>(y) * maskStride + (x / 8)] &= static_cast<uint8_t>(~(0x80 >> (x % 8)));
            }
        }
    }

    HBITMAP hbmMask = CreateBitmap(sz, sz, 1, 1, maskBits.data());

    ICONINFO ii = {};
    ii.fIcon = FALSE;
    ii.xHotspot = mid;
    ii.yHotspot = mid;
    ii.hbmMask = hbmMask;
    ii.hbmColor = hbmColor;

    HCURSOR cursor = CreateIconIndirect(&ii);

    if (hbmMask) DeleteObject(hbmMask);
    if (hbmColor) DeleteObject(hbmColor);

    if (!cursor) cursor = LoadCursor(nullptr, IDC_CROSS);
    s_cursors[scaleBucket] = cursor;
    return cursor;
}

HCURSOR CaptureInput::getCornerRadiusLiveCursor(int cornerIndex, float dpiScale, bool isDragging) {
    return CornerRadiusHelper::getLiveCursor(cornerIndex, dpiScale, isDragging);
}

void CaptureInput::initialize(HWND hwnd, CaptureState& state, CaptureRenderer& renderer,
                              std::function<void()> cancelCb,
                              std::function<void(CaptureCompletion)> confirmCb) {
    m_hwnd = hwnd;
    m_state = &state;
    m_renderer = &renderer;
    m_lastDpiMonitor = nullptr;
    m_state->pressedToolbarButton.reset();
    m_cancelCb = std::move(cancelCb);
    m_confirmCb = std::move(confirmCb);
}

void CaptureInput::ensureCursorVisible() {
    CURSORINFO ci{sizeof(CURSORINFO)};
    if (GetCursorInfo(&ci) && (ci.flags & CURSOR_SHOWING) == 0) {
        while (ShowCursor(TRUE) < 0) {}
    }
}

void CaptureInput::updateHoverCursor(POINT point) {
    if (updateCollageHoverCursor(point)) return;
    if (const auto* cz = m_state->activePopupAs<ToolbarCustomizerPopoverState>()) {
        ensureCursorVisible();
        SetCursor(LoadCursorW(nullptr, toolbarPanelCursor(*cz, point)));
        return;
    }
    if (m_state->isHistoryMode() && capture_history_recall::isPointInHistoryRecallBar(*m_state, point)) {
        ensureCursorVisible();
        SetCursor(LoadCursor(nullptr, capture_history_recall::hitTestHistoryRecallBarButton(*m_state, point) >= 0 ? IDC_HAND : IDC_ARROW));
        return;
    }
    HCURSOR cur = nullptr;
    const float curDpi = (m_state && m_state->dpiScale > 0.0f) ? m_state->dpiScale : 1.0f;
    auto st = m_state->state.load();
    if ((int)st == (int)OverlayState::Selected || (int)st == (int)OverlayState::Marking) {
        // ========== Level 1: 进行中的交互拖拽操作 (最高优先级) ==========
        if (m_state->isDraggingToolbar) {
            cur = LoadCursor(nullptr, IDC_SIZEALL);
        } else if (m_state->isSelectingText || m_state->isTextMarkupStreaming) {
            cur = LoadCursor(nullptr, IDC_IBEAM);
        } else if (m_state->isAdjustingCornerRadius) {
            cur = getCornerRadiusLiveCursor(m_state->cornerDragIndex, curDpi, true);
        } else if (m_state->isAdjustingSelection) {
            cur = cursorForArea(m_state->selAdjustHandle, 0, curDpi, true);
        } else if (m_state->isManipulating) {
            const float activeRot = m_state->activeElement ? m_state->activeElement->rotationDeg : 0.0f;
            if (m_state->dragHandle == HitArea::CornerRadius) {
                cur = getCornerRadiusLiveCursor(m_state->cornerDragIndex, curDpi, true);
            } else if (m_state->dragHandle == HitArea::TextMoveBorder) {
                cur = LoadCursor(nullptr, IDC_SIZEALL);
            } else if (m_state->dragHandle != HitArea::None) {
                cur = cursorForArea(m_state->dragHandle, m_state->cornerDragIndex, curDpi, true, activeRot);
            } else {
                cur = LoadCursor(nullptr, IDC_SIZEALL);
            }
        } else if (const auto* slDrag = m_state->activePopupAs<SliderPopupState>();
                   slDrag && slDrag->isDragging) {
            cur = LoadCursor(nullptr, IDC_ARROW);
        } else if (m_state->isLongImageMode() &&
                   (m_state->longCanvas.middleButtonPanning ||
                    m_state->longCanvas.dragMode != CaptureState::LongCanvasDragMode::None)) {
            if (m_state->longCanvas.dragMode == CaptureState::LongCanvasDragMode::MinimapCropTop ||
                m_state->longCanvas.dragMode == CaptureState::LongCanvasDragMode::MinimapCropBottom) {
                cur = CornerRadiusHelper::getResizeCursor(3, curDpi);
            } else {
                cur = LoadCursor(nullptr, IDC_SIZEALL);
            }
        }

        // ========== Level 2: UI 浮层与控制面板 (手柄/工具栏/滑块/下拉菜单/尺寸菜单/二维码) ==========
        if (!cur && m_state->isLongImageMode()) {
            const float fpx = static_cast<float>(point.x);
            const float fpy = static_cast<float>(point.y);
            const auto inRect = [&](const D2D1_RECT_F& rc) {
                return rc.right > rc.left && fpx >= rc.left && fpx <= rc.right && fpy >= rc.top && fpy <= rc.bottom;
            };
            if (inRect(m_state->longCanvas.topHeaderRect)) {
                if (inRect(m_state->longCanvas.btnJumpTopRect) ||
                    inRect(m_state->longCanvas.btnJumpBottomRect) ||
                    inRect(m_state->longCanvas.btnResetCropRect) ||
                    inRect(m_state->longCanvas.btnZoomToggleRect)) {
                    cur = LoadCursor(nullptr, IDC_HAND);
                } else {
                    cur = LoadCursor(nullptr, IDC_ARROW);
                }
            } else if (inRect(m_state->longCanvas.minimapPanelRect)) {
                const auto& mmImg = m_state->longCanvas.minimapImageRect;
                const int topRow = std::min(m_state->dragStart.y, m_state->dragEnd.y);
                const int botRow = std::max(m_state->dragStart.y, m_state->dragEnd.y);
                const float mmTopY = ScrollCaptureEditorOverlay::mapImageRowToMinimapY(
                    topRow, mmImg, m_state->longCanvas.docHeight);
                const float mmBotY = ScrollCaptureEditorOverlay::mapImageRowToMinimapY(
                    botRow, mmImg, m_state->longCanvas.docHeight);
                const float hitBand = 9.0f * curDpi;
                if (fpx >= mmImg.left - 8.0f * curDpi && fpx <= mmImg.right + 8.0f * curDpi &&
                    (std::abs(fpy - mmTopY) <= hitBand || std::abs(fpy - mmBotY) <= hitBand)) {
                    cur = CornerRadiusHelper::getResizeCursor(3, curDpi);
                } else if (inRect(mmImg)) {
                    cur = LoadCursor(nullptr, IDC_HAND);
                } else {
                    cur = LoadCursor(nullptr, IDC_ARROW);
                }
            }
        }
        if (!cur) {
            rebuildToolbarButtons(currentSelectionRect());
            const auto& gr = m_state->toolbarGripRect;
            if (gr.right > gr.left && point.x >= gr.left && point.x <= gr.right &&
                point.y >= gr.top && point.y <= gr.bottom) {
                cur = LoadCursor(nullptr, IDC_SIZEALL);
            } else if (hitTestToolbar(point)) {
                cur = LoadCursor(nullptr, IDC_ARROW);
            } else if (const auto* sl = m_state->activePopupAs<SliderPopupState>();
                       sl && sl->type != SliderPopupType::None) {
                auto pr = sl->popupRect;
                if (point.x >= pr.left && point.x <= pr.right && point.y >= pr.top && point.y <= pr.bottom) {
                    cur = LoadCursor(nullptr, IDC_ARROW);
                }
            } else if (const auto* sp = m_state->activePopupAs<StylePopoverState>();
                       sp && sp->type != StylePopoverType::None) {
                const auto popRect = sp->popupRect;
                if (point.x >= popRect.left && point.x <= popRect.right &&
                    point.y >= popRect.top && point.y <= popRect.bottom) {
                    const bool overItem = hitTestStylePopover(*m_state, static_cast<float>(point.x), static_cast<float>(point.y)) >= 0;
                    cur = LoadCursor(nullptr, overItem ? IDC_HAND : IDC_ARROW);
                }
            } else if (const auto* dm = m_state->activePopupAs<DropdownMenuState>();
                       dm && dm->type != DropdownType::None) {
                const auto dmRect = dm->menuRect;
                const auto cmRect = dm->childMenuRect;
                if ((point.x >= dmRect.left && point.x <= dmRect.right &&
                     point.y >= dmRect.top && point.y <= dmRect.bottom) ||
                    (cmRect.right > cmRect.left &&
                     point.x >= cmRect.left && point.x <= cmRect.right &&
                     point.y >= cmRect.top && point.y <= cmRect.bottom)) {
                    cur = LoadCursor(nullptr, IDC_ARROW);
                }
            } else if (const auto* sub = m_state->activePopupAs<SubmenuPopupState>();
                       sub && sub->type != SubmenuType::None) {
                const auto smRect = sub->rect;
                if (point.x >= smRect.left && point.x <= smRect.right &&
                    point.y >= smRect.top && point.y <= smRect.bottom) {
                    cur = LoadCursor(nullptr, IDC_ARROW);
                }
            } else if (const auto* ar = m_state->activePopupAs<AspectRatioPopupState>();
                       ar &&
                       ar->panelRect.right > ar->panelRect.left &&
                       point.x >= ar->panelRect.left && point.x <= ar->panelRect.right &&
                       point.y >= ar->panelRect.top && point.y <= ar->panelRect.bottom) {
                cur = LoadCursor(nullptr, (ar->hoveredSwap || ar->hoveredPreset >= 0) ? IDC_HAND : IDC_ARROW);
            } else if (const auto* sz = m_state->activePopupAs<SizeMenuPopupState>()) {
                auto mr = sz->rect;
                if (point.x >= mr.left && point.x <= mr.right && point.y >= mr.top && point.y <= mr.bottom) {
                    const float layScale = std::clamp(m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f, 1.0f, 5.0f);
                    const auto lay = computeSizeMenuLayoutFromRect(mr, layScale);
                    const float px = static_cast<float>(point.x);
                    const float py = static_cast<float>(point.y);
                    const auto inR = [&](const D2D1_RECT_F& r) {
                        return px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
                    };
                    bool overInteractive = inR(lay.segmentTrackRect) || inR(lay.positionRowRect) ||
                                           inR(lay.unitRowRect) || inR(lay.customSizeRowRect);
                    for (const auto& chipRc : lay.presetChipRects) {
                        if (inR(chipRc)) {
                            overInteractive = true;
                            break;
                        }
                    }
                    cur = LoadCursor(nullptr, overInteractive ? IDC_HAND : IDC_ARROW);
                }
            } else if (m_state->sizeInlineEdit.active) {
                const float px = static_cast<float>(point.x);
                const float py = static_cast<float>(point.y);
                const auto inR = [&](const D2D1_RECT_F& r) {
                    return r.right > r.left && px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
                };
                if (inR(m_state->sizeInlineEdit.widthBoxRect) || inR(m_state->sizeInlineEdit.heightBoxRect)) {
                    cur = LoadCursor(nullptr, IDC_IBEAM);
                } else if (inR(m_state->sizeHudRect)) {
                    cur = LoadCursor(nullptr, IDC_ARROW);
                }
            } else if (!m_state->sizeInlineEdit.active &&
                       m_state->sizeHudRect.right > m_state->sizeHudRect.left &&
                       point.x >= m_state->sizeHudRect.left && point.x <= m_state->sizeHudRect.right &&
                       point.y >= m_state->sizeHudRect.top && point.y <= m_state->sizeHudRect.bottom) {
                cur = LoadCursor(nullptr, IDC_HAND);
            } else if (const auto* qrPop = m_state->activePopupAs<QrResultPopupState>();
                       qrPop &&
                       qrPop->panelRect.right > qrPop->panelRect.left &&
                       point.x >= qrPop->panelRect.left &&
                       point.x <= qrPop->panelRect.right &&
                       point.y >= qrPop->panelRect.top &&
                       point.y <= qrPop->panelRect.bottom) {
                const bool overInteractive = qrPop->hoveredClose || (qrPop->hoveredRow >= 0);
                cur = LoadCursor(nullptr, overInteractive ? IDC_HAND : IDC_ARROW);
            } else if (!m_state->detectedQrText.empty() && m_state->qrChipRect.right > m_state->qrChipRect.left) {
                if (point.x >= m_state->qrChipRect.left && point.x <= m_state->qrChipRect.right &&
                    point.y >= m_state->qrChipRect.top && point.y <= m_state->qrChipRect.bottom) {
                    cur = LoadCursor(nullptr, IDC_HAND);
                }
            }
        }

        // ========== Level 3: 选区外框手柄 (四角圆角微晶手柄 + 8 方向拉伸控制点) ==========
        // 关键纠偏：无论当前是否处于 Text 文本标注工具模式，只要悬停在 8 处外框拉伸控制点上，
        // 必须优先显示拉伸光标；若光标正直接命中当前激活矩形标注的内角圆角手柄，则让位给激活图元圆角手柄。
        const float markupHandleScale = m_state->resolveMarkupHandleScale();
        const bool inSelection = isPointInSelection(point);
        if (!cur && !inSelection && m_state->collage.ctrlHeld && m_state->canStartCollage()) {
            cur = getBeautifulCrosshairCursor(curDpi);
        }
        const auto selRectF = currentSelectionRect();
        const auto rawDocPt = m_state->screenToDoc(static_cast<float>(point.x), static_cast<float>(point.y));
        const cv::Point rawLocal(
            static_cast<int>(std::lround(rawDocPt.x - selRectF.left)),
            static_cast<int>(std::lround(rawDocPt.y - selRectF.top)));
        const cv::Point local = inSelection ? toMarkupPoint(point) : rawLocal;
        const cv::Point activeTestLocal = inSelection ? local : rawLocal;

        if (!cur) {
            int cornerIdx = -1;
            HitArea sel = hitTestSelectionBox(point, &cornerIdx);
            if (sel == HitArea::CornerRadius) {
                const bool activeElemTakesCorner =
                    !m_state->isDrawingMultiPointLine &&
                    m_state->activeElement && m_state->activeElement->isActive &&
                    m_state->activeElement->supportsCornerRadiusHandles() &&
                    m_state->activeElement->hitTestEx(activeTestLocal, 5, markupHandleScale) == HitArea::CornerRadius;
                if (!activeElemTakesCorner) {
                    cur = getCornerRadiusLiveCursor(cornerIdx, curDpi, false);
                }
            } else if (sel != HitArea::None && sel != HitArea::Body) {
                cur = cursorForArea(sel, cornerIdx, curDpi, false);
            } else if (sel == HitArea::Body) {
                // 选区边框带 (6px)：在录屏选区模式下为整体移动；在绘制工具下选区内部优先绘制
                if (m_state->isRecordMode()) {
                    cur = LoadCursor(nullptr, IDC_SIZEALL);
                } else if (!isPointInSelection(point)) {
                    cur = cursorForArea(HitArea::Body, 0, curDpi, false);
                }
            }
        }

        // ========== Level 4: 画布上已选中的激活元素或悬停元素 ==========
        const bool eraserToolActive =
            m_state->isMarkupToolActive && m_state->currentTool == MarkupTool::Eraser;
        if (!cur && !m_state->isDrawingMultiPointLine && !eraserToolActive) {
            if (m_state->activeElement && m_state->activeElement->isActive) {
                HitArea elemHit = m_state->activeElement->hitTestEx(activeTestLocal, 5, markupHandleScale);
                // 选区外部仅放行激活元素伸出选区边缘的旋转柄与 8 方向缩放柄
                if (!inSelection && (elemHit == HitArea::Body || elemHit == HitArea::TextMoveBorder)) {
                    elemHit = HitArea::None;
                }
                if (elemHit != HitArea::None) {
                    const float activeRot = m_state->activeElement->rotationDeg;
                    int cornerIdx = 0;
                    if (elemHit == HitArea::CornerRadius && m_state->activeElement->supportsCornerRadiusHandles()) {
                        const cv::Rect rectBox = m_state->activeElement->getBoundingBox();
                        const cv::Point2f testLocal = transform2d::isRotated(activeRot)
                            ? transform2d::worldToLocal(
                                  cv::Point2f(static_cast<float>(activeTestLocal.x), static_cast<float>(activeTestLocal.y)),
                                  transform2d::rectCenter(rectBox), activeRot)
                            : cv::Point2f(static_cast<float>(activeTestLocal.x), static_cast<float>(activeTestLocal.y));
                        const int hitIdx = CornerRadiusHelper::hitTestHandlesForPixelRadius(
                            static_cast<float>(rectBox.x), static_cast<float>(rectBox.y),
                            static_cast<float>(rectBox.x + rectBox.width), static_cast<float>(rectBox.y + rectBox.height),
                            m_state->activeElement->cornerRadius,
                            testLocal.x, testLocal.y,
                            markupHandleScale,
                            CornerRadiusHelper::kDirectHoverRadiusLogical * markupHandleScale,
                            false);
                        if (hitIdx >= 0) cornerIdx = hitIdx;
                    }
                    if (elemHit == HitArea::CornerRadius) {
                        cur = getCornerRadiusLiveCursor(cornerIdx, curDpi, false);
                    } else if (elemHit == HitArea::TextMoveBorder) {
                        cur = LoadCursor(nullptr, IDC_SIZEALL);
                    } else if (elemHit == HitArea::Body) {
                        if (m_state->activeElement->tool == MarkupTool::Text) {
                            cur = m_state->activeElement->isEditing
                                ? LoadCursor(nullptr, IDC_IBEAM)
                                : LoadCursor(nullptr, IDC_SIZEALL);
                        } else {
                            cur = cursorForArea(HitArea::Body, 0, curDpi, false);
                        }
                    } else {
                        cur = cursorForArea(elemHit, cornerIdx, curDpi, false, activeRot);
                    }
                }
            }

            if (!cur && inSelection) {
                HitResult hit = m_state->markup.getElementAtEx(local, 5, markupHandleScale);
                if (hit.element) {
                    if (hit.element->tool == MarkupTool::Text && hit.area == HitArea::Body) {
                        cur = LoadCursor(nullptr, IDC_IBEAM);
                    } else {
                        cur = cursorForArea(hit.area, 0, curDpi, false, hit.element->rotationDeg);
                    }
                }
            }
        }

        // ========== Level 4.5: 长图工作台按住 Space 临时抓手浏览 ==========
        if (!cur && m_state->isLongImageMode() &&
            !tools3000::core::WinUtils::isAutomatedTestEnvironment() &&
            ((GetAsyncKeyState(VK_SPACE) & 0x8000) != 0)) {
            const auto& stg = m_state->longCanvas.stageRect;
            if (point.x >= stg.left && point.x <= stg.right && point.y >= stg.top && point.y <= stg.bottom) {
                cur = LoadCursor(nullptr, IDC_SIZEALL);
            }
        }

        // ========== Level 5: 选区内部画布 (当前标注工具分发) ==========
        if (!cur) {
            const float effDpi = (m_state && m_state->dpiScale > 0.0f) ? m_state->dpiScale : 1.0f;
            if (isPointInSelection(point)) {
                if (m_state->isRecordMode() || !m_state->isMarkupToolActive) {
                    cur = LoadCursor(nullptr, IDC_SIZEALL);
                } else if (m_state->currentTool == MarkupTool::Text) {
                    if (m_state->activeElement && m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->isEditing) {
                        cur = LoadCursor(nullptr, IDC_ARROW);
                    } else {
                        cur = LoadCursor(nullptr, IDC_IBEAM);
                    }
                } else if (m_state->currentTool == MarkupTool::Highlight &&
                           m_state->currentTextMarkupMode != TextMarkupMode::RectRegion &&
                           m_state->selectionOcrReady &&
                           !m_state->selectionOcrBlocks.empty()) {
                    const cv::Point localPt = toMarkupPoint(point);
                    size_t dummyChar = 0;
                    const int hitBlk = TextAnnotationHelper::hitTestBlockAndChar(
                        m_state->selectionOcrBlocks,
                        static_cast<float>(localPt.x),
                        static_cast<float>(localPt.y),
                        &dummyChar, 4.0f);
                    cur = (hitBlk >= 0) ? LoadCursor(nullptr, IDC_IBEAM) : getBeautifulCrosshairCursor(effDpi);
                } else {
                    cur = getBeautifulCrosshairCursor(effDpi);
                }
            } else {
                // ========== Level 6: 选区外部区域 (长图舞台空白支持抓手滚屏，其余杜绝十字准星泄漏) ==========
                if (m_state->isLongImageMode()) {
                    const auto& stg = m_state->longCanvas.stageRect;
                    if (point.x >= stg.left && point.x <= stg.right &&
                        point.y >= stg.top && point.y <= stg.bottom) {
                        cur = LoadCursor(nullptr, IDC_SIZEALL);
                    } else {
                        cur = LoadCursor(nullptr, IDC_ARROW);
                    }
                } else {
                    cur = LoadCursor(nullptr, IDC_ARROW);
                }
            }
        }
    }

    // ========== Level 7: 未建立选区初始态或兜底 ==========
    if (!cur) {
        const float effDpi = (m_state && m_state->dpiScale > 0.0f) ? m_state->dpiScale : 1.0f;
        if ((int)st == (int)OverlayState::Selecting && m_state->isRecordMode() && !m_state->dragging) {
            const float px = static_cast<float>(point.x);
            const float py = static_cast<float>(point.y);
            auto inRect = [&](const D2D1_RECT_F& r) {
                return r.right > r.left && r.bottom > r.top &&
                       px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
            };
            const auto* dm = m_state->activePopupAs<DropdownMenuState>();
            if (inRect(m_state->recordModeDock.dockRect) ||
                (dm && dm->type != DropdownType::None &&
                 (inRect(dm->menuRect) || inRect(dm->childMenuRect)))) {
                cur = LoadCursor(nullptr, IDC_HAND);
            }
        }
        if (!cur && (int)st == (int)OverlayState::Selecting && m_state->overlayMode() == OverlayMode::Screenshot && !m_state->dragging) {
            const auto guideHit = hitTestFirstRunGuide(m_state->firstRunGuide, static_cast<float>(point.x), static_cast<float>(point.y));
            if (guideHit != FirstRunGuideHit::None) {
                cur = LoadCursor(nullptr, guideHit == FirstRunGuideHit::PanelBody ? IDC_ARROW : IDC_HAND);
            }
        }
        if (!cur && (int)st == (int)OverlayState::Selecting) {
            cur = getBeautifulCrosshairCursor(effDpi);
        } else if (!cur && (int)st == (int)OverlayState::Idle) {
            cur = m_state->isRecordMode()
                ? LoadCursor(nullptr, IDC_ARROW)
                : getBeautifulCrosshairCursor(effDpi);
        } else if (!cur) {
            cur = LoadCursor(nullptr, IDC_ARROW);
        }
    }

    if (!cur) {
        cur = LoadCursor(nullptr, IDC_ARROW);
    }
    ensureCursorVisible();
    SetCursor(cur);
}

HitArea CaptureInput::hitTestSelectionBox(POINT point, int* outCornerIndex) const {
    if (outCornerIndex) *outCornerIndex = -1;
    auto docRect = currentSelectionRect();
    if (docRect.right - docRect.left < 1.0f || docRect.bottom - docRect.top < 1.0f) return HitArea::None;

    const float dpiScale = std::clamp(
        m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f, 1.0f, 5.0f);
    const float hw = 9.0f * dpiScale;   // 控制点命中半径
    float px = static_cast<float>(point.x);
    float py = static_cast<float>(point.y);

    if (m_state->isLongImageMode()) {
        const auto& stg = m_state->longCanvas.stageRect;
        if (stg.right <= stg.left ||
            px < stg.left - 14.0f * dpiScale || px > stg.right + 14.0f * dpiScale ||
            py < stg.top - 14.0f * dpiScale || py > stg.bottom + 14.0f * dpiScale) {
            return HitArea::None;
        }
        const auto r = m_state->docRectToScreen(docRect);
        const float selW = r.right - r.left;
        const float selH = r.bottom - r.top;
        const float zoom = (std::max)(0.05f, m_state->longCanvas.zoom);

        if (CornerRadiusHelper::canShowHandles(selW, selH, dpiScale, 64.0f)) {
            const float effectiveScreenRadius = m_state->effectiveCornerRadius() * zoom;
            const int hitIdx = CornerRadiusHelper::hitTestHandlesForPixelRadius(
                r.left, r.top, r.right, r.bottom,
                effectiveScreenRadius, px, py, dpiScale, 11.0f * dpiScale, false);
            if (hitIdx >= 0) {
                if (outCornerIndex) *outCornerIndex = hitIdx;
                return HitArea::CornerRadius;
            }
        }

        // 四角微调手柄优先于整根顶底推拉横梁
        struct CornerH { float x, y; HitArea area; };
        const CornerH corners[4] = {
            {r.left,  r.top,    HitArea::LT},
            {r.right, r.top,    HitArea::RT},
            {r.right, r.bottom, HitArea::RB},
            {r.left,  r.bottom, HitArea::LB},
        };
        for (const auto& c : corners) {
            if (std::abs(px - c.x) <= hw && std::abs(py - c.y) <= hw) return c.area;
        }

        // Smartisan 式全宽首尾无损裁切横梁热区（整条顶边/底边与中央胶囊均可直接上下推拉）
        const float beamBandY = 10.5f * dpiScale;
        if (px >= r.left - hw && px <= r.right + hw) {
            if (std::abs(py - r.top) <= beamBandY) return HitArea::T;
            if (std::abs(py - r.bottom) <= beamBandY) return HitArea::B;
        }

        // 左右两侧微调裁切边线热区
        const float sideBandX = 7.5f * dpiScale;
        if (py >= r.top - hw && py <= r.bottom + hw) {
            if (std::abs(px - r.left) <= sideBandX) return HitArea::L;
            if (std::abs(px - r.right) <= sideBandX) return HitArea::R;
        }
        return HitArea::None;
    }

    auto r = docRect;
    float cx = (r.left + r.right) * 0.5f;
    float cy = (r.top + r.bottom) * 0.5f;

    struct H { float x, y; HitArea area; };
    const H handles[8] = {
        {r.left,  r.top,    HitArea::LT}, {cx,      r.top,    HitArea::T},
        {r.right, r.top,    HitArea::RT}, {r.right, cy,       HitArea::R},
        {r.right, r.bottom, HitArea::RB}, {cx,      r.bottom, HitArea::B},
        {r.left,  r.bottom, HitArea::LB}, {r.left,  cy,       HitArea::L},
    };

    // 1. 优先检测 4 个内角圆角手柄 (只要满足展示手柄尺寸且非录屏模式，左上/右上/右下/左下均可命中)
    float selW = r.right - r.left;
    float selH = r.bottom - r.top;
    if (!m_state->isRecordMode() &&
        CornerRadiusHelper::canShowHandles(selW, selH, dpiScale, 64.0f)) {
        float effectiveRadius = m_state->effectiveCornerRadius();
        int hitIdx = CornerRadiusHelper::hitTestHandles(
            r.left, r.top, r.right, r.bottom,
            effectiveRadius, px, py, dpiScale, 11.0f * dpiScale, false);
        if (hitIdx >= 0) {
            if (outCornerIndex) *outCornerIndex = hitIdx;
            return HitArea::CornerRadius;
        }
    }

    // 2. 检测 8 个外框拉伸调整控制点
    for (const auto& h : handles) {
        if (std::abs(px - h.x) <= hw && std::abs(py - h.y) <= hw) return h.area;
    }

    // 边框带（用于整体移动）：靠近任意一条边即可拖动整块选区
    const float band = 6.0f * dpiScale;
    bool insideX = px >= r.left - band && px <= r.right + band;
    bool insideY = py >= r.top - band && py <= r.bottom + band;
    bool nearLeft   = std::abs(px - r.left)   <= band && insideY;
    bool nearRight  = std::abs(px - r.right)  <= band && insideY;
    bool nearTop    = std::abs(py - r.top)    <= band && insideX;
    bool nearBottom = std::abs(py - r.bottom) <= band && insideX;
    if (nearLeft || nearRight || nearTop || nearBottom) return HitArea::Body;
    return HitArea::None;
}

void CaptureInput::adjustSelection(HitArea handle, int dx, int dy) {
    const RECT startRect{
        std::min(m_state->dragStart.x, m_state->dragEnd.x),
        std::min(m_state->dragStart.y, m_state->dragEnd.y),
        std::max(m_state->dragStart.x, m_state->dragEnd.x),
        std::max(m_state->dragStart.y, m_state->dragEnd.y)
    };
    adjustSelectionFromSnapshot(startRect, handle, dx, dy);
}

void CaptureInput::adjustSelectionFromSnapshot(const RECT& startRect, HitArea handle, int totalDx, int totalDy) {
    if (m_state->isLongImageMode() && handle == HitArea::Body) {
        return;
    }

    if (const auto* pin = m_state->modelessPinState(); pin && !pin->baseImage.empty()) {
        const auto surfSz = m_renderer ? m_renderer->logicalCanvasSize() : D2D1::SizeF(1.0e6f, 1.0e6f);
        const float surfW = surfSz.width > 0.5f ? surfSz.width : 1.0e6f;
        const float surfH = surfSz.height > 0.5f ? surfSz.height : 1.0e6f;
        if (modeless_pin_helper::adjustModelessSelection(*m_state, startRect, handle, totalDx, totalDy, surfW, surfH)) {
            if (m_state->markup.hasAnyMarkup()) {
                rebuildMarkupBase();
                m_renderer->markMarkupDirty();
            } else {
                m_state->markupBaseReady = false;
                m_state->markupBaseRect = {0, 0, 0, 0};
            }
        }
        m_renderer->invalidate();
        return;
    }

    float maxW = 1.0e6f, maxH = 1.0e6f;
    if (m_state->isLongImageMode()) {
        maxW = static_cast<float>(m_state->longCanvas.docWidth);
        maxH = static_cast<float>(m_state->longCanvas.docHeight);
    } else if (m_renderer && m_renderer->getRenderTarget()) {
        auto s = m_renderer->logicalCanvasSize();
        maxW = s.width; maxH = s.height;
    }

    const float minSize = m_state->isLongImageMode()
        ? static_cast<float>(ScrollCaptureEditorOverlay::kMinCropDimensionPx)
        : 8.0f;
    const RECT adjusted = m_state->isHistoryMode()
        ? capture_history_recall::clampSelectionAdjustToHistoryBounds(*m_state, startRect, handle, totalDx, totalDy)
        : resolveAdjustedSelectionRect(startRect, handle, totalDx, totalDy, m_state->aspectRatio, maxW, maxH, minSize);

    m_state->dragStart = { adjusted.left, adjusted.top };
    m_state->dragEnd   = { adjusted.right, adjusted.bottom };
    m_state->toolbarLayoutValid = false;

    if (m_state->markup.hasAnyMarkup()) {
        // 已有标注（含撤销栈）：按新选区重裁底图，并由 prepareMarkupBase 统筹平移已有图元
        rebuildMarkupBase();
        m_renderer->markMarkupDirty();
    } else {
        // 无任何标注：底图在下次标注或选区确定时按新选区再裁（避免拖拽选区期间每帧重裁开销）
        m_state->markupBaseReady = false;
        m_state->markupBaseRect = {0, 0, 0, 0};
    }
    m_renderer->invalidate();
}

void CaptureInput::enforceAspectRatioOnCurrentSelection() {
    if (!m_state || m_state->aspectRatio == AspectRatioPreset::Free) return;
    float maxW = 1.0e6f, maxH = 1.0e6f;
    if (m_state->isLongImageMode()) {
        maxW = static_cast<float>(m_state->longCanvas.docWidth);
        maxH = static_cast<float>(m_state->longCanvas.docHeight);
    } else if (const auto* pin = m_state->modelessPinState(); pin && !pin->baseImage.empty()) {
        maxW = static_cast<float>(pin->baseImage.cols);
        maxH = static_cast<float>(pin->baseImage.rows);
    } else if (m_renderer && m_renderer->getRenderTarget()) {
        const auto s = m_renderer->logicalCanvasSize();
        maxW = s.width;
        maxH = s.height;
    }
    const RECT curSel{
        (std::min)(m_state->dragStart.x, m_state->dragEnd.x),
        (std::min)(m_state->dragStart.y, m_state->dragEnd.y),
        (std::max)(m_state->dragStart.x, m_state->dragEnd.x),
        (std::max)(m_state->dragStart.y, m_state->dragEnd.y)
    };
    const RECT fitted = computeSelectionRectForAspectRatio(curSel, m_state->aspectRatio, maxW, maxH, 8.0f);
    m_state->dragStart = {fitted.left, fitted.top};
    m_state->dragEnd = {fitted.right, fitted.bottom};
    prepareMarkupBase();
}

ToolbarButton* CaptureInput::hitTestToolbar(POINT point) {
    rebuildToolbarButtons(currentSelectionRect());
    // 1. 如果下拉菜单已打开，优先命中下拉菜单项
    if (auto* sub = m_state->activePopupMut<SubmenuPopupState>(); sub && sub->type != SubmenuType::None) {
        for (auto& button : sub->buttons) {
            if (point.x >= button.rect.left && point.x <= button.rect.right &&
                point.y >= button.rect.top && point.y <= button.rect.bottom) {
                return &button;
            }
        }
    }
    // 2. 命中二级属性栏按钮
    for (auto& button : m_state->secondaryToolbarButtons) {
        if (point.x >= button.rect.left && point.x <= button.rect.right &&
            point.y >= button.rect.top && point.y <= button.rect.bottom) {
            return &button;
        }
    }
    // 3. 命中选区侧边浮动菜单按钮 (PixPin 标杆)
    for (auto& button : m_state->selectionSideButtons) {
        if (point.x >= button.rect.left && point.x <= button.rect.right &&
            point.y >= button.rect.top && point.y <= button.rect.bottom) {
            return &button;
        }
    }
    // 4. 命中主工具栏按钮
    for (auto& button : m_state->toolbarButtons) {
        if (point.x >= button.rect.left && point.x <= button.rect.right &&
            point.y >= button.rect.top && point.y <= button.rect.bottom) {
            return &button;
        }
    }
    return nullptr;
}

void CaptureInput::setCurrentTool(MarkupTool tool) {
    if (m_state->isDrawingMultiPointLine) {
        finalizeMultiPointLine(true);
    }
    if (m_state->activeElement) {
        if (m_state->activeElement->tool == tool) {
            // 如果切回/选中的就是当前已激活元素对应的工具，保持激活状态；对于文本元素立即进入编辑
            m_state->activeElement->isActive = true;
            if (m_state->activeElement->tool == MarkupTool::Text) {
                m_state->activeElement->isEditing = true;
                if (m_hwnd) SetTimer(m_hwnd, RENDER_TIMER_ID, 16, nullptr);
            }
        } else {
            m_state->activeElement->isActive = false;
            m_state->activeElement->isEditing = false;
            if (m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->text.empty()) {
                m_state->markup.removeElement(m_state->activeElement->id);
            }
            m_state->activeElement = nullptr;
        }
    }
    const bool slotPrefChanged = m_state->recordCompositeSlotSelection(tool);
    if (tool != m_state->currentTool) {
        m_state->switchToolFamily(m_state->currentTool, tool);
        m_state->isEditingOutlineColor = false;
        m_state->currentShapeColorChannel = 0;
    }
    m_state->currentTool = tool;
    if (slotPrefChanged) {
        saveUserMarkupPreferences(*m_state);
    }
    m_state->isMarkupToolActive = true;
    m_state->isMarking = false;
    m_state->isTextMarkupStreaming = false;
    m_state->liveTextMarkupPreviewSpans.clear();
    if (tool == MarkupTool::Highlight && m_state->currentTextMarkupMode != TextMarkupMode::RectRegion) {
        ensureSelectionOcrForTextMarkup();
    } else if (tool == MarkupTool::Inpaint) {
        // 选中智能消除时若本地已安装 MI-GAN 512 GPU 模型则静默后台预热，消除首次框选松手冷启动延迟
        InpaintAsyncRefiner::instance().warmupModelAsync();
    }
    closeAllCapturePopups(*m_state, false);
    m_state->toolbarLayoutValid = false;
    if ((int)m_state->state.load() == (int)OverlayState::Marking) m_state->state = OverlayState::Selected;
    m_renderer->markMarkupDirty();
    m_renderer->invalidate();
    updateHoverCursor(m_state->currentCursor);
    syncShortcutHintContext();
}

void CaptureInput::toggleOrSetTool(MarkupTool tool) {
    if (m_state->shouldToggleOffCompositeSlot(tool)) {
        m_state->isMarkupToolActive = false;
        closeAllCapturePopups(*m_state, false);
        m_state->toolbarLayoutValid = false;
        m_renderer->invalidate();
        updateHoverCursor(m_state->currentCursor);
        syncShortcutHintContext();
    } else {
        m_state->isMarkupToolActive = true;
        setCurrentTool(m_state->resolveCompositeSlotTool(tool));
    }
}

void CaptureInput::syncShortcutHintContext() {
    if (!m_state) return;
    if (!m_state->options.showShortcutHints) {
        ShortcutHintOverlay::instance().hide();
        return;
    }
    const OverlayState ovState = m_state->state.load();
    if (ovState == OverlayState::Idle) return;

    if (m_state->dragging) {
        ShortcutHintOverlay::instance().hide();
        return;
    }

    ShortcutHintContext ctx = ShortcutHintContext::CaptureSelecting;
    if (m_state->isRecordMode()) {
        ctx = ShortcutHintContext::RecordSelecting;
    } else if (m_state->activeElement &&
               m_state->activeElement->tool == MarkupTool::Text &&
               m_state->activeElement->isEditing) {
        ctx = ShortcutHintContext::CaptureEditingText;
    } else if (ovState == OverlayState::Selected || ovState == OverlayState::Marking) {
        if (m_state->isMarkupToolActive && m_state->currentTool == MarkupTool::Number) {
            ctx = ShortcutHintContext::CaptureMarkingNumber;
        } else if (m_state->isMarkupToolActive) {
            ctx = ShortcutHintContext::CaptureMarking;
        } else {
            ctx = ShortcutHintContext::CaptureSelected;
        }
    }
    ShortcutHintOverlay::instance().show(ctx);
}

void CaptureInput::stepDetectedWindowHierarchy(HWND hwnd, int delta) {
    if (!m_state || m_state->detectedWindowHierarchy.empty() || delta == 0) return;
    cancelAllDetectionStabilizers(hwnd);
    const int count = static_cast<int>(m_state->detectedWindowHierarchy.size());
    const int prevIdx = m_state->detectedWindowHierarchyIndex;
    if (delta > 0) {
        m_state->detectedWindowHierarchyIndex = std::min(prevIdx + 1, count - 1);
    } else {
        m_state->detectedWindowHierarchyIndex = std::max(prevIdx - 1, 0);
    }
    if (m_state->detectedWindowHierarchyIndex != prevIdx) {
        m_state->detectedWindowHierarchyUserLocked = true;
        m_state->detectedWindowHierarchyLockAnchorScreenPt = {
            m_state->currentCursor.x + GetSystemMetrics(SM_XVIRTUALSCREEN),
            m_state->currentCursor.y + GetSystemMetrics(SM_YVIRTUALSCREEN)
        };
        const RECT targetRc = m_state->detectedWindowHierarchy[m_state->detectedWindowHierarchyIndex];
        m_state->detectedWindow = targetRc;
        m_oscillationFilter.recordCommit(
            reinterpret_cast<std::uintptr_t>(m_lastDetectedTopHwnd),
            targetRc, m_state->detectedWindowHierarchyLockAnchorScreenPt,
            steadyClockNowMs(), /*resetHistory=*/true);
        if (m_state->detectedWindowHierarchyIndex >= 0 &&
            m_state->detectedWindowHierarchyIndex < static_cast<int>(m_state->detectedWindowHierarchyRadii.size())) {
            m_state->detectedWindowCornerRadius = m_state->detectedWindowHierarchyRadii[m_state->detectedWindowHierarchyIndex];
        }

        if (m_state->animDetectedWindowRect.right <= m_state->animDetectedWindowRect.left) {
            const RECT prevRc = m_state->detectedWindowHierarchy[prevIdx];
            m_state->animDetectedWindowRect = D2D1::RectF(
                static_cast<float>(prevRc.left), static_cast<float>(prevRc.top),
                static_cast<float>(prevRc.right), static_cast<float>(prevRc.bottom));
        }
        m_state->targetDetectedWindowRect = D2D1::RectF(
            static_cast<float>(targetRc.left), static_cast<float>(targetRc.top),
            static_cast<float>(targetRc.right), static_cast<float>(targetRc.bottom));
        m_state->animVelocity = D2D1::RectF(0, 0, 0, 0);
        if (!m_state->isHierarchyAnimating) {
            LARGE_INTEGER nowQpc{};
            m_lastHierarchyAnimQpc = QueryPerformanceCounter(&nowQpc) ? nowQpc.QuadPart : 0;
        }
        m_state->isHierarchyAnimating = true;
        m_state->hierarchyAnimFastExpansion = false;
        m_state->hierarchyBadgeFadeOutUntil = GetTickCount() + 1800;

        const int idx = m_state->detectedWindowHierarchyIndex;
        const bool zh = tools3000::core::isUiLanguageChinese();
        const std::wstring desc = (idx >= 0 && idx < static_cast<int>(m_state->detectedWindowHierarchyDescriptions.size()))
            ? m_state->detectedWindowHierarchyDescriptions[idx]
            : (tools3000::core::trWCstrFor(zh, L"选区", L"Region"));
        m_state->hierarchyBadgeText = L"[" + std::to_wstring(idx + 1) + L"/" + std::to_wstring(count) + L"] " + desc;

        if (hwnd) SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
        if (m_renderer) m_renderer->invalidate();
    }
}

bool CaptureInput::isPointInSelection(POINT point) const {
    auto rect = currentSelectionRect();
    if (m_state->isLongImageMode()) {
        const auto& stg = m_state->longCanvas.stageRect;
        if (stg.right > stg.left &&
            (point.x < stg.left || point.x > stg.right || point.y < stg.top || point.y > stg.bottom)) {
            return false;
        }
        const auto doc = m_state->screenToDoc(static_cast<float>(point.x), static_cast<float>(point.y));
        return doc.x >= rect.left && doc.x <= rect.right &&
               doc.y >= rect.top && doc.y <= rect.bottom;
    }
    return point.x >= rect.left && point.x <= rect.right &&
           point.y >= rect.top && point.y <= rect.bottom;
}

cv::Point CaptureInput::toMarkupPointFromDoc(POINT docPoint) const {
    auto rect = currentSelectionRect();
    int x0 = static_cast<int>(std::round(rect.left));
    int y0 = static_cast<int>(std::round(rect.top));
    int width = std::max(1, static_cast<int>(std::round(rect.right - rect.left)));
    int height = std::max(1, static_cast<int>(std::round(rect.bottom - rect.top)));
    return calculateMarkupPoint(docPoint, cv::Rect(x0, y0, width, height));
}

cv::Point CaptureInput::toMarkupPoint(POINT point) const {
    return toMarkupPointFromDoc(m_state->screenToDocPoint(point));
}

float CaptureInput::syncTextElementWrapWidth(MarkupElement& elem) const {
    if (elem.tool != MarkupTool::Text || !m_state) return 0.0f;
    const float fontSizePx = (std::max)(12.0f, elem.fontSize);
    if (elem.hasCustomTextWidth && elem.textMaxWidth > 0.0f) {
        const int padW = CaptureTextEditor::computeBoxHorizontalPadding(fontSizePx);
        const float minW = (std::max)(44.0f, fontSizePx * 1.4f + static_cast<float>(padW));
        if (elem.textMaxWidth < minW) {
            elem.textMaxWidth = minW;
            elem.textRenderSize = cv::Size(0, 0);
        }
        return CaptureTextEditor::computeContentWidthFromBoxWidth(elem.textMaxWidth, fontSizePx);
    }
    int canvasW = m_state->markup.baseWidth();
    if (canvasW <= 0) {
        const auto selRect = currentSelectionRect();
        canvasW = std::max(0, static_cast<int>(std::round(selRect.right - selRect.left)));
    }
    const float maxBoxW = CaptureTextEditor::computeAvailableBoxWidth(canvasW, elem.startPt.x, fontSizePx);
    if (std::abs(elem.textMaxWidth - maxBoxW) > 0.5f) {
        elem.textMaxWidth = maxBoxW;
        elem.textRenderSize = cv::Size(0, 0);
    }
    return CaptureTextEditor::computeContentWidthFromBoxWidth(maxBoxW, fontSizePx);
}

void CaptureInput::ensureActiveTextBoundsAfterEdit(MarkupElement& elem) {
    if (elem.tool != MarkupTool::Text || !m_state) return;
    if (elem.isCurvedText) {
        elem.textRenderSize = cv::Size(0, 0);
        return;
    }
    const float maxContentW = syncTextElementWrapWidth(elem);
    int canvasH = m_state->markup.baseHeight();
    if (canvasH <= 0) {
        const auto selRect = currentSelectionRect();
        canvasH = std::max(0, static_cast<int>(std::round(selRect.bottom - selRect.top)));
    }
    if (canvasH > 0) {
        const std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(elem.text);
        const float fontSizePx = (std::max)(12.0f, elem.fontSize);
        const auto typo = CaptureTextEditor::makeTypographySpec(
            elem.fontFamily, elem.fontBold, elem.fontItalic, elem.fontUnderline,
            static_cast<int>(elem.textAlign), elem.textMaxWidth, elem.hasCustomTextWidth, fontSizePx);
        const auto layout = CaptureTextEditor::buildLayout(wstr, fontSizePx, maxContentW, typo);
        const auto [bw, bh] = CaptureTextEditor::computeBoxSize(
            layout, fontSizePx, elem.textMaxWidth, elem.hasCustomTextWidth, elem.customTextBoxHeight);
        (void)bw;
        const int safeY = CaptureTextEditor::computeBottomSafeStartY(elem.startPt.y, bh, canvasH);
        if (safeY < elem.startPt.y) {
            elem.moveBy(0, safeY - elem.startPt.y);
        }
    }
    elem.textRenderSize = cv::Size(0, 0);
}

bool CaptureInput::isTextInputActive() const noexcept {
    return m_state != nullptr &&
           m_state->state.load() != OverlayState::Idle &&
           m_state->activeElement != nullptr &&
           m_state->activeElement->tool == MarkupTool::Text &&
           m_state->activeElement->isEditing;
}

void CaptureInput::syncImeState(HWND hwnd, bool force) noexcept {
    HWND target = hwnd ? hwnd : m_hwnd;
    const bool active = isTextInputActive();
    m_imeGuard.sync(target, active, force);
    if (m_textEditingChangedCb && (force || active != m_lastNotifiedTextEditing)) {
        m_lastNotifiedTextEditing = active;
        m_textEditingChangedCb(active);
    }
}

void CaptureInput::resetImeState() noexcept {
    m_imeGuard.reset();
    if (m_textEditingChangedCb && m_lastNotifiedTextEditing) {
        m_lastNotifiedTextEditing = false;
        m_textEditingChangedCb(false);
    }
}

void CaptureInput::syncImeCompositionWindow(HWND hwnd) const {
    if (!hwnd || !m_state || !m_state->activeElement ||
        m_state->activeElement->tool != MarkupTool::Text ||
        !m_state->activeElement->isEditing) {
        return;
    }
    const_cast<CaptureInput*>(this)->m_imeGuard.sync(hwnd, true);
    HIMC hImc = ImmGetContext(hwnd);
    if (!hImc) return;
    auto& elem = *m_state->activeElement;
    COMPOSITIONFORM cf{};
    cf.dwStyle = CFS_POINT;
    const auto selRect = currentSelectionRect();
    cv::Point2f caretMarkupPt(static_cast<float>(elem.startPt.x), static_cast<float>(elem.startPt.y));

    if (elem.isCurvedText) {
        const cv::Rect bbox = elem.getBoundingBox();
        caretMarkupPt = cv::Point2f(
            static_cast<float>(bbox.x + bbox.width / 2),
            static_cast<float>(bbox.y + bbox.height));
    } else {
        const float maxContentW = syncTextElementWrapWidth(elem);
        const std::wstring wstr = tools3000::core::WinUtils::utf8ToWstring(elem.text);
        const auto typo = CaptureTextEditor::makeTypographySpec(
            elem.fontFamily, elem.fontBold, elem.fontItalic, elem.fontUnderline,
            static_cast<int>(elem.textAlign), elem.textMaxWidth, elem.hasCustomTextWidth, elem.fontSize);
        const auto layout = CaptureTextEditor::buildLayout(wstr, elem.fontSize, maxContentW, typo);
        const auto vis = CaptureTextEditor::computeCaretVisual(layout, wstr, elem.textCaret);
        caretMarkupPt = cv::Point2f(
            static_cast<float>(elem.startPt.x) + vis.x,
            static_cast<float>(elem.startPt.y) + vis.y + vis.height + 2.0f);
        if (transform2d::isRotated(elem.rotationDeg)) {
            const cv::Rect bbox = elem.getBoundingBox();
            caretMarkupPt = transform2d::localToWorld(
                caretMarkupPt, transform2d::rectCenter(bbox), elem.rotationDeg);
        }
    }
    const auto scrCaret = m_state->docToScreen(
        selRect.left + caretMarkupPt.x,
        selRect.top + caretMarkupPt.y);
    POINT imePt{
        static_cast<LONG>(std::round(scrCaret.x)),
        static_cast<LONG>(std::round(scrCaret.y))
    };
    if (m_state->hasLogicalCanvasBounds) {
        imePt = m_state->logicalToScreenPoint(imePt, hwnd);
        ScreenToClient(hwnd, &imePt);
    }
    cf.ptCurrentPos = imePt;
    ImmSetCompositionWindow(hImc, &cf);
    ImmReleaseContext(hwnd, hImc);
}

void CaptureInput::beginMarkup(POINT point) {
    if (!isPointInSelection(point)) return;
    prepareMarkupBase();
    if (!m_state->markupBaseReady) return;

    cv::Point local = toMarkupPoint(point);
    const float currentDpiScale = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
    if (m_state->currentTool == MarkupTool::Text) {
        if (m_state->activeElement) {
            m_state->activeElement->isActive = false;
            m_state->activeElement->isEditing = false;
            if (m_state->activeElement->tool == MarkupTool::Text && m_state->activeElement->text.empty()) {
                m_state->markup.removeElement(m_state->activeElement->id);
            }
            m_state->activeElement = nullptr;
        }
        if (m_state->currentCurvedTextMode) {
            // 曲线文字模式：走 120Hz 实时拖拽预览弧线轨迹（松手或轻点自动生成 4 点曲线文字并进入编辑态）
            const POINT docPt = m_state->screenToDocPoint(point);
            m_state->markupStart = docPt;
            m_state->markupEnd = docPt;
            m_state->penPoints.clear();
            m_state->isMarking = true;
            m_state->state = OverlayState::Marking;
            return;
        }
        float defaultFontSize = static_cast<float>(tools3000::core::ConfigManager::instance().get<double>(
            "/capture/markup/text/fontSize", static_cast<double>(kDefaultTextLogicalFontSize)));
        if (defaultFontSize < 10.0f || defaultFontSize > 144.0f) defaultFontSize = kDefaultTextLogicalFontSize;
        const float physFontSize = resolvePhysicalFontSizeFromLogical(defaultFontSize, currentDpiScale);
        m_state->currentStrokeWidth = static_cast<int>(std::lround(defaultFontSize));
        m_state->familyText.strokeWidth = m_state->currentStrokeWidth;
        // 贴近截图右/底边界点击创建文字框时温和礼让，避免首行被压成单字宽列或掉出底边
        const auto [smartX, smartY] = CaptureTextEditor::computeSmartTextStartPoint(
            local.x, local.y,
            m_state->markup.baseWidth(),
            m_state->markup.baseHeight(),
            physFontSize);
        auto* elem = m_state->markup.addText(cv::Point(smartX, smartY), "", m_state->currentColor, physFontSize,
                                             m_state->currentTextOutline, m_state->currentTextOutlineColor);
        m_state->activeElement = elem;
        if (m_state->activeElement) {
            auto& el = *m_state->activeElement;
            el.dpiScale = currentDpiScale;
            el.fill = false;
            el.outlineThickness = static_cast<float>(m_state->currentOutlineWidth);
            el.hasCustomOutline = (m_state->currentOutlineWidth != 2 || !m_state->currentTextOutlineColor.isAuto());
            el.fontFamily = m_state->currentTextFontFamily;
            el.fontBold = m_state->currentTextBold;
            el.fontItalic = m_state->currentTextItalic;
            el.fontUnderline = m_state->currentTextUnderline;
            el.textAlign = m_state->currentTextAlign;
            el.textBoxBorder = m_state->currentTextBoxBorder;
            el.textBoxBorderColor = m_state->currentTextBoxBorderColor;
            el.textBoxBorderWidth = m_state->currentTextBoxBorderWidth;
            el.textBoxBorderStyle = m_state->currentTextBoxBorderStyle;
            el.textBoxCornerRadius = m_state->currentTextBoxCornerRadius;
            el.textBoxFill = m_state->currentTextBoxFill;
            el.textBoxFillColor = m_state->currentTextBoxFillColor;
            el.textShadow = m_state->currentTextShadow;
            el.isCurvedText = false;
            el.isActive = true;
            el.isEditing = true;
            el.textCaret = 0;
            el.textSelAnchor = 0;
            el.textLastCaretTick = GetTickCount();
            syncTextElementWrapWidth(el);
            m_state->lastCoalescedUndoElemId = el.id;
            m_state->lastCoalescedUndoTick = el.textLastCaretTick;
            m_state->textPreferredCaretX = -1.0f;
            if (m_hwnd) {
                SetTimer(m_hwnd, RENDER_TIMER_ID, 16, nullptr);
                syncImeCompositionWindow(m_hwnd);
            }
        }
        m_state->state = OverlayState::Selected;
        m_renderer->markMarkupDirty();
        m_renderer->invalidate();
        updateHoverCursor(m_state->currentCursor);
        syncShortcutHintContext();
        return;
    }

    const POINT docPt = m_state->screenToDocPoint(point);
    m_state->markupStart = docPt;
    m_state->markupEnd = docPt;
    m_state->penPoints.clear();
    m_state->isTextMarkupStreaming = false;
    m_state->liveTextMarkupPreviewSpans.clear();
    const bool isFreehandEffect = m_state->effectFreehandMode &&
        (m_state->currentTool == MarkupTool::Mosaic ||
         m_state->currentTool == MarkupTool::Blur ||
         m_state->currentTool == MarkupTool::Inpaint);
    if (m_state->currentTool == MarkupTool::Pen || isFreehandEffect) {
        m_state->penPoints.push_back(local);
    } else if (m_state->currentTool == MarkupTool::Highlight &&
               m_state->currentTextMarkupMode != TextMarkupMode::RectRegion) {
        if (!m_state->selectionOcrReady) {
            ensureSelectionOcrForTextMarkup();
        }
        if (m_state->selectionOcrReady && !m_state->selectionOcrBlocks.empty()) {
            size_t anchorChar = 0;
            const int anchorBlk = TextAnnotationHelper::hitTestBlockAndChar(
                m_state->selectionOcrBlocks,
                static_cast<float>(local.x),
                static_cast<float>(local.y),
                &anchorChar, 5.0f);
            if (anchorBlk >= 0) {
                m_state->isTextMarkupStreaming = true;
                m_state->textMarkupAnchorBlock = anchorBlk;
                m_state->textMarkupAnchorChar = anchorChar;
                std::vector<size_t> initIndices;
                std::vector<SelectedBlockCharSpan> initSpans;
                TextAnnotationHelper::computeStreamSelection(
                    m_state->selectionOcrBlocks,
                    anchorBlk, anchorChar,
                    static_cast<float>(local.x),
                    static_cast<float>(local.x), static_cast<float>(local.y),
                    initIndices, initSpans);
                m_state->liveTextMarkupPreviewSpans = TextAnnotationHelper::coalesceSelectedTextSpans(
                    m_state->selectionOcrBlocks, initIndices, initSpans);
                updateHoverCursor(point);
            }
        }
        // 非 OCR 文字区域下，荧光笔模式自然进入自由笔触轨迹（类似真马克笔，杜绝硬塞大矩形框）
        if (!m_state->isTextMarkupStreaming &&
            m_state->currentTextMarkupMode == TextMarkupMode::Highlight) {
            m_state->penPoints.push_back(local);
        }
    }
    m_state->isMarking = true;
    m_state->state = OverlayState::Marking;
}

void CaptureInput::updateMarkup(POINT point) {
    if (!m_state->isMarking) return;

    m_state->markupEnd = m_state->screenToDocPoint(point);
    const bool isFreehandEffect = m_state->effectFreehandMode &&
        (m_state->currentTool == MarkupTool::Mosaic ||
         m_state->currentTool == MarkupTool::Blur ||
         m_state->currentTool == MarkupTool::Inpaint);
    const bool isFreehandHighlight =
        m_state->currentTool == MarkupTool::Highlight &&
        m_state->currentTextMarkupMode == TextMarkupMode::Highlight &&
        !m_state->isTextMarkupStreaming;
    if (m_state->currentTool == MarkupTool::Pen || isFreehandEffect || isFreehandHighlight) {
        const bool snapAxis = isFreehandHighlight && ((GetKeyState(VK_SHIFT) & 0x8000) != 0);
        path_geom::appendFreehandSamplePoint(
            m_state->penPoints, toMarkupPoint(point), snapAxis,
            (isFreehandEffect || isFreehandHighlight) ? 4 : 1);
    } else if (m_state->isTextMarkupStreaming &&
               m_state->currentTool == MarkupTool::Highlight &&
               m_state->selectionOcrReady &&
               !m_state->selectionOcrBlocks.empty()) {
        const cv::Point startLocal = toMarkupPointFromDoc(m_state->markupStart);
        const cv::Point curLocal = toMarkupPointFromDoc(m_state->markupEnd);
        std::vector<size_t> selIndices;
        std::vector<SelectedBlockCharSpan> selSpans;
        TextAnnotationHelper::computeStreamSelection(
            m_state->selectionOcrBlocks,
            m_state->textMarkupAnchorBlock,
            m_state->textMarkupAnchorChar,
            static_cast<float>(startLocal.x),
            static_cast<float>(curLocal.x), static_cast<float>(curLocal.y),
            selIndices, selSpans);
        m_state->liveTextMarkupPreviewSpans = TextAnnotationHelper::coalesceSelectedTextSpans(
            m_state->selectionOcrBlocks, selIndices, selSpans);
    }
}

void CaptureInput::finalizeMultiPointLine(bool commit) {
    if (!m_state || !m_state->isDrawingMultiPointLine) return;

    std::vector<cv::Point> localPts;
    localPts.reserve(m_state->multiPointDocVertices.size());
    for (size_t i = 0; i < m_state->multiPointDocVertices.size(); ++i) {
        const cv::Point lp = toMarkupPointFromDoc(m_state->multiPointDocVertices[i]);
        const bool isLastClosingFirst =
            (i + 1 == m_state->multiPointDocVertices.size() &&
             localPts.size() >= 3 &&
             std::hypot(lp.x - localPts.front().x, lp.y - localPts.front().y) <= 2.0);
        if (localPts.empty() ||
            isLastClosingFirst ||
            std::hypot(lp.x - localPts.back().x, lp.y - localPts.back().y) >= 2.0) {
            localPts.push_back(isLastClosingFirst ? localPts.front() : lp);
        }
    }

    m_state->isDrawingMultiPointLine = false;
    m_state->multiPointDocVertices.clear();
    m_state->isMarking = false;
    m_state->state = OverlayState::Selected;

    if (commit && localPts.size() >= 2) {
        prepareMarkupBase();
        const float currentDpiScale = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;
        auto* elem = m_state->markup.drawPolyline(
            localPts,
            m_state->currentColor,
            static_cast<float>(m_state->currentStrokeWidth),
            m_state->currentLineStyle,
            m_state->currentSmoothCurve);
        if (elem) {
            elem->hasCustomCaps = false;
            elem->startCap = LineCapStyle::None;
            elem->endCap = LineCapStyle::None;
            elem->dpiScale = currentDpiScale;
            m_state->activeElement = elem;
            elem->isActive = true;
        }
        if (m_renderer) {
            m_renderer->markMarkupDirty();
        }
    }

    m_state->toolbarLayoutValid = false;
    if (m_renderer) {
        m_renderer->invalidate();
    }
    syncShortcutHintContext();
}

void CaptureInput::applyEraserStrokeStep(POINT screenPt) {
    if (!m_state || !m_state->markupBaseReady) return;
    // 先释放 activeElement 指针，防止 eraseAtPoint 重建向量时产生悬空指针
    if (m_state->activeElement) {
        m_state->activeElement->isActive = false;
        m_state->activeElement->isEditing = false;
        m_state->activeElement = nullptr;
    }

    const cv::Point local = toMarkupPoint(screenPt);
    const cv::Point2f curPt(static_cast<float>(local.x), static_cast<float>(local.y));
    const float radius = static_cast<float>(std::clamp(m_state->eraserRadius, 8, 60));

    bool changed = false;
    if (!m_state->hasLastEraserPt) {
        changed = m_state->markup.eraseAtPoint(curPt, radius, /*recordUndo=*/false);
        m_state->hasLastEraserPt = true;
        m_state->lastEraserMarkupPt = curPt;
    } else {
        const float dx = curPt.x - m_state->lastEraserMarkupPt.x;
        const float dy = curPt.y - m_state->lastEraserMarkupPt.y;
        const float dist = std::hypot(dx, dy);
        const float step = (std::max)(2.0f, radius * 0.4f);
        const int steps = (std::max)(1, static_cast<int>(std::ceil(dist / step)));
        for (int i = 1; i <= steps; ++i) {
            const float t = static_cast<float>(i) / static_cast<float>(steps);
            const cv::Point2f interp(
                m_state->lastEraserMarkupPt.x + dx * t,
                m_state->lastEraserMarkupPt.y + dy * t);
            if (m_state->markup.eraseAtPoint(interp, radius, /*recordUndo=*/false)) {
                changed = true;
            }
        }
        m_state->lastEraserMarkupPt = curPt;
    }

    if (changed) {
        m_state->eraserMutated = true;
        if (m_renderer) {
            m_renderer->markMarkupDirty();
        }
    }
    if (m_renderer) {
        m_renderer->invalidate();
    }
}

void CaptureInput::applyExactSelectionDimensions(HWND hwnd, int targetW, int targetH) {
    if (!m_state || targetW <= 0 || targetH <= 0) return;
    if (m_state->state.load() != OverlayState::Selected &&
        m_state->state.load() != OverlayState::Marking) {
        return;
    }

    const RECT canvasBounds = modeless_pin_helper::resolveSelectionCanvasBounds(*m_state);
    if (canvasBounds.right <= canvasBounds.left || canvasBounds.bottom <= canvasBounds.top) {
        return;
    }

    const RECT curSel{
        (std::min)(m_state->dragStart.x, m_state->dragEnd.x),
        (std::min)(m_state->dragStart.y, m_state->dragEnd.y),
        (std::max)(m_state->dragStart.x, m_state->dragEnd.x),
        (std::max)(m_state->dragStart.y, m_state->dragEnd.y)
    };
    const RECT nextSel = CaptureSelectionGeometry::applyExactSelectionSize(
        curSel, targetW, targetH, canvasBounds);

    m_state->dragStart = {nextSel.left, nextSel.top};
    m_state->dragEnd = {nextSel.right, nextSel.bottom};
    m_state->aspectRatio = AspectRatioPreset::Free;
    m_state->hasLockedToolbarAnchor = false;
    m_state->toolbarLayoutValid = false;
    if (m_state->isPopupActive<SizeMenuPopupState>() ||
        m_state->isPopupActive<AspectRatioPopupState>()) {
        m_state->closeActivePopup();
    }
    m_state->sizeInlineEdit.reset();

    rebuildMarkupBase();
    scheduleSelectionQrScan();

    const int finalW = static_cast<int>(nextSel.right - nextSel.left);
    const int finalH = static_cast<int>(nextSel.bottom - nextSel.top);
    const std::wstring wStr = std::to_wstring(finalW);
    const std::wstring hStr = std::to_wstring(finalH);
    m_state->loupeToastUntil = GetTickCount() + 1500;
    m_state->loupeToastMessage = tools3000::core::trFmtW(
        L"选区尺寸: {0} \u00D7 {1} px",
        L"Selection size: {0} x {1} px",
        {wStr, hStr});
    if (hwnd) {
        SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
    }
    if (m_renderer) {
        m_renderer->markMarkupDirty();
        m_renderer->invalidate();
    }
}

void CaptureInput::beginSizeInlineEdit(HWND hwnd) {
    if (!m_state) return;
    if (m_state->state.load() != OverlayState::Selected &&
        m_state->state.load() != OverlayState::Marking) {
        return;
    }
    if (m_state->activeElement && m_state->activeElement->isEditing) {
        m_state->activeElement->isEditing = false;
    }
    closeAllCapturePopups(*m_state, false);

    const int curW = (std::max)(1, static_cast<int>(std::abs(m_state->dragEnd.x - m_state->dragStart.x)));
    const int curH = (std::max)(1, static_cast<int>(std::abs(m_state->dragEnd.y - m_state->dragStart.y)));
    auto& edit = m_state->sizeInlineEdit;
    edit.active = true;
    edit.editingHeight = false;
    edit.replaceOnFirstDigit = true;
    edit.widthBuf = std::to_wstring(curW);
    edit.heightBuf = std::to_wstring(curH);
    edit.lastInputTick = GetTickCount();

    if (hwnd) {
        syncImeState(hwnd, true);
        SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
    }
    if (m_renderer) {
        m_renderer->invalidate();
    }
}

void CaptureInput::commitSizeInlineEdit(HWND hwnd) {
    if (!m_state || !m_state->sizeInlineEdit.active) return;
    const std::wstring wStr = m_state->sizeInlineEdit.widthBuf;
    const std::wstring hStr = m_state->sizeInlineEdit.heightBuf;
    int parsedW = 0;
    int parsedH = 0;
    const std::wstring expr = wStr + L"x" + hStr;
    if (CaptureSelectionGeometry::parseExactSizeExpression(expr, parsedW, parsedH)) {
        applyExactSelectionDimensions(hwnd, parsedW, parsedH);
    } else {
        m_state->sizeInlineEdit.reset();
        const bool zh = tools3000::core::isUiLanguageChinese();
        m_state->loupeToastUntil = GetTickCount() + 1400;
        m_state->loupeToastMessage = tools3000::core::trWCstrFor(
            zh, L"请输入有效的宽与高像素值", L"Please enter valid width and height");
        if (m_renderer) {
            m_renderer->invalidate();
        }
    }
}

void CaptureInput::cancelSizeInlineEdit() {
    if (!m_state || !m_state->sizeInlineEdit.active) return;
    m_state->sizeInlineEdit.reset();
    if (m_renderer) {
        m_renderer->invalidate();
    }
}

void CaptureInput::finishMarkup(POINT point) {
    if (m_state->isDrawingMultiPointLine) {
        finalizeMultiPointLine(true);
        return;
    }
    if (!m_state->isMarking) return;

    m_state->markupEnd = m_state->screenToDocPoint(point);
    cv::Point start = toMarkupPointFromDoc(m_state->markupStart);
    cv::Point end = toMarkupPointFromDoc(m_state->markupEnd);

    // Shift 约束：矩形/椭圆保持 1:1 正方/正圆，箭头/直线吸附 45° 正交角度
    if ((GetKeyState(VK_SHIFT) & 0x8000) != 0) {
        if (m_state->currentTool == MarkupTool::Rectangle || m_state->currentTool == MarkupTool::Ellipse ||
            m_state->currentTool == MarkupTool::Mosaic || m_state->currentTool == MarkupTool::Blur ||
            m_state->currentTool == MarkupTool::Highlight || m_state->currentTool == MarkupTool::Inpaint ||
            m_state->currentTool == MarkupTool::Spotlight || m_state->currentTool == MarkupTool::Watermark) {
            int w = std::abs(end.x - start.x);
            int h = std::abs(end.y - start.y);
            int side = std::max(w, h);
            end.x = start.x + (end.x >= start.x ? side : -side);
            end.y = start.y + (end.y >= start.y ? side : -side);
        } else if (m_state->currentTool == MarkupTool::Arrow || m_state->currentTool == MarkupTool::Line) {
            double dx = end.x - start.x;
            double dy = end.y - start.y;
            double dist = std::hypot(dx, dy);
            if (dist >= 1.0) {
                double angle = std::atan2(dy, dx);
                constexpr double step = 3.14159265358979323846 / 4.0;
                double snappedAngle = std::round(angle / step) * step;
                end.x = static_cast<int>(std::round(start.x + dist * std::cos(snappedAngle)));
                end.y = static_cast<int>(std::round(start.y + dist * std::sin(snappedAngle)));
            }
        }
    }

    int dx = std::abs(end.x - start.x);
    int dy = std::abs(end.y - start.y);

    // 直线工具下轻点画布（非拖拽）：无缝进入多点连线模式（支持连续点击折线连接或美感平滑曲线连接）
    if (m_state->currentTool == MarkupTool::Line && dx < 5 && dy < 5) {
        MultiPointLinePolicy::startFromFirstClick(*m_state, m_state->markupStart);
        const bool zh = tools3000::core::isUiLanguageChinese();
        m_state->loupeToastUntil = GetTickCount() + 2400;
        m_state->loupeToastMessage = tools3000::core::trWCstrFor(zh, L"多点连线：继续点击添加节点 · 双击 / 右键 / Enter 完成", L"Multi-point: Click to add points · Double/Right-click or Enter to finish");
        if (m_hwnd) {
            SetTimer(m_hwnd, RENDER_TIMER_ID, 16, nullptr);
        }
        return;
    }

    const bool isFreehandEffect = m_state->effectFreehandMode &&
        (m_state->currentTool == MarkupTool::Mosaic ||
         m_state->currentTool == MarkupTool::Blur ||
         m_state->currentTool == MarkupTool::Inpaint);
    const bool isFreehandHighlight =
        m_state->currentTool == MarkupTool::Highlight &&
        m_state->currentTextMarkupMode == TextMarkupMode::Highlight &&
        !m_state->isTextMarkupStreaming &&
        !m_state->penPoints.empty();
    if (m_state->currentTool != MarkupTool::Pen &&
        !isFreehandEffect &&
        !isFreehandHighlight &&
        m_state->currentTool != MarkupTool::Number &&
        m_state->currentTool != MarkupTool::Magnifier &&
        m_state->currentTool != MarkupTool::Text &&
        !(m_state->isTextMarkupStreaming && !m_state->liveTextMarkupPreviewSpans.empty()) &&
        dx < 3 && dy < 3) {
        m_state->isMarking = false;
        m_state->isTextMarkupStreaming = false;
        m_state->liveTextMarkupPreviewSpans.clear();
        m_state->state = OverlayState::Selected;
        return;
    }

    const float currentDpiScale = m_state->dpiScale > 0.0f ? m_state->dpiScale : 1.0f;

    switch (m_state->currentTool) {
        case MarkupTool::Rectangle: {
            const bool fillOn = m_state->currentFillMode;
            const bool borderOn = m_state->currentShapeBorderEnabled || !fillOn;
            const MarkupColor mainCol = fillOn ? m_state->currentShapeFillColor : m_state->currentColor;
            auto* elem = m_state->markup.drawRectangle(start, end, mainCol, static_cast<float>(m_state->currentStrokeWidth));
            if (elem) {
                elem->lineStyle = m_state->currentLineStyle;
                elem->fill = fillOn;
                elem->cornerRadius = m_state->currentElementCornerRadius;
                if (fillOn) {
                    elem->hasCustomOutline = true;
                    elem->textOutlineColor = m_state->currentColor;
                    elem->outlineThickness = borderOn ? static_cast<float>(m_state->currentStrokeWidth) : 0.0f;
                } else {
                    elem->hasCustomOutline = false;
                    elem->outlineThickness = static_cast<float>(m_state->currentStrokeWidth);
                    elem->textOutlineColor = MarkupColor::Auto();
                }
                elem->dpiScale = currentDpiScale;
                m_state->activeElement = elem;
                elem->isActive = true;
            }
            break;
        }

        case MarkupTool::Line: {
            auto* elem = m_state->markup.drawLine(start, end, m_state->currentColor, static_cast<float>(m_state->currentStrokeWidth));
            if (elem) {
                elem->lineStyle = m_state->currentLineStyle;
                elem->smoothCurve = m_state->currentSmoothCurve;
                elem->hasCustomCaps = false;
                elem->startCap = LineCapStyle::None;
                elem->endCap = LineCapStyle::None;
                elem->dpiScale = currentDpiScale;
                m_state->activeElement = elem;
                elem->isActive = true;
            }
            break;
        }

        case MarkupTool::Arrow: {
            auto* elem = m_state->markup.drawArrow(start, end, m_state->currentColor, static_cast<float>(m_state->currentStrokeWidth));
            if (elem) {
                elem->lineStyle = m_state->currentLineStyle;
                elem->arrowStyle = m_state->currentArrowStyle;
                elem->smoothCurve = m_state->currentSmoothCurve;
                if (elem->arrowStyle == ArrowStyle::SweepFade) {
                    elem->smoothCurve = true;
                    const auto cpts = arrow_geom::buildDefaultSweepFadeControlPoints(
                        {static_cast<float>(start.x), static_cast<float>(start.y)},
                        {static_cast<float>(end.x), static_cast<float>(end.y)});
                    elem->penPoints = {
                        start,
                        cv::Point(static_cast<int>(std::lround(cpts[1].x)), static_cast<int>(std::lround(cpts[1].y))),
                        end
                    };
                } else if (elem->arrowStyle == ArrowStyle::CubicRibbon) {
                    elem->smoothCurve = true;
                    const auto cpts = arrow_geom::buildDefaultCubicRibbonControlPoints(
                        {static_cast<float>(start.x), static_cast<float>(start.y)},
                        {static_cast<float>(end.x), static_cast<float>(end.y)});
                    elem->penPoints = {
                        start,
                        cv::Point(static_cast<int>(std::lround(cpts[1].x)), static_cast<int>(std::lround(cpts[1].y))),
                        cv::Point(static_cast<int>(std::lround(cpts[2].x)), static_cast<int>(std::lround(cpts[2].y))),
                        end
                    };
                } else if (isTaperedArrowStyle(elem->arrowStyle)) {
                    elem->smoothCurve = false;
                    elem->penPoints.clear();
                }
                elem->hasCustomCaps = true;
                elem->startCap = m_state->currentStartCap;
                elem->endCap = m_state->currentEndCap;
                elem->textShadow = m_state->currentArrowShadow;
                elem->outlineThickness = static_cast<float>(m_state->currentArrowOutlineWidth);
                elem->textOutlineColor = m_state->currentArrowOutlineColor;
                elem->hasCustomOutline = (m_state->currentArrowOutlineWidth > 0);
                elem->dpiScale = currentDpiScale;
                m_state->activeElement = elem;
                elem->isActive = true;
            }
            break;
        }

        case MarkupTool::Ellipse: {
            const bool fillOn = m_state->currentFillMode;
            const bool borderOn = m_state->currentShapeBorderEnabled || !fillOn;
            const MarkupColor mainCol = fillOn ? m_state->currentShapeFillColor : m_state->currentColor;
            auto* elem = m_state->markup.drawEllipse(start, end, mainCol, static_cast<float>(m_state->currentStrokeWidth));
            if (elem) {
                elem->fill = fillOn;
                elem->lineStyle = m_state->currentLineStyle;
                if (fillOn) {
                    elem->hasCustomOutline = true;
                    elem->textOutlineColor = m_state->currentColor;
                    elem->outlineThickness = borderOn ? static_cast<float>(m_state->currentStrokeWidth) : 0.0f;
                } else {
                    elem->hasCustomOutline = false;
                    elem->outlineThickness = static_cast<float>(m_state->currentStrokeWidth);
                    elem->textOutlineColor = MarkupColor::Auto();
                }
                elem->dpiScale = currentDpiScale;
                m_state->activeElement = elem;
                elem->isActive = true;
            }
            break;
        }

        case MarkupTool::Number: {
            auto* elem = m_state->markup.drawNumberMark(
                start, m_state->currentColor, currentDpiScale, m_state->currentNumberShape,
                m_state->currentNumberFormat, m_state->currentNumberHideLabel);
            if (elem) {
                elem->fill = m_state->currentFillMode;
                elem->thickness = static_cast<float>(m_state->currentStrokeWidth);
                elem->numberSizeScale = m_state->currentNumberSizeScale; elem->lineStyle = m_state->currentLineStyle;
                float dist = static_cast<float>(std::hypot(end.x - start.x, end.y - start.y));
                if (dist >= 10.0f * currentDpiScale) {
                    elem->hasLeaderArrow = true;
                    elem->endPt = end;
                }
                m_state->activeElement = elem;
                elem->isActive = true;
            }
            break;
        }

        case MarkupTool::Magnifier: {
            const float dragDist = static_cast<float>(std::hypot(end.x - start.x, end.y - start.y));
            const bool shiftHeld = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
            // 默认直接拖拽即创建引出式旁路放大镜；按住 Shift 拖拽则支持原位同心自定义半径
            const bool isDraggedOffset = !shiftHeld && (dragDist >= 10.0f * currentDpiScale);
            const int defaultRadius = std::clamp(
                static_cast<int>(std::round(static_cast<float>(m_state->dynamicMagnifierRadius) * currentDpiScale)),
                28, 360);
            const int magRadius = (!isDraggedOffset && shiftHeld && dragDist > 6.0f * currentDpiScale)
                ? std::clamp(static_cast<int>(std::round(dragDist)),
                             static_cast<int>(std::round(24.0f * currentDpiScale)), 420)
                : defaultRadius;

            auto* elem = m_state->markup.addMagnifier(start, m_state->dynamicMagnifierScale, magRadius);
            if (elem) {
                elem->color = m_state->currentMagnifierColor;
                elem->fill = m_state->magnifierShowBadge;
                elem->numberShape = m_state->currentMagnifierShape;
                elem->magnifierCalloutStyle = m_state->currentMagnifierCalloutStyle;
                elem->thickness = static_cast<float>(std::max(2, m_state->currentStrokeWidth));
                elem->dpiScale = currentDpiScale;

                const auto sel = currentSelectionRect();
                const int selW = std::max(1, static_cast<int>(std::round(sel.right - sel.left)));
                const int selH = std::max(1, static_cast<int>(std::round(sel.bottom - sel.top)));
                const int margin = static_cast<int>(std::round(4.0f * currentDpiScale));
                auto clampLensToSel = [&](cv::Point p) {
                    const int loX = magRadius + margin;
                    const int hiX = selW - magRadius - margin;
                    const int loY = magRadius + margin;
                    const int hiY = selH - magRadius - margin;
                    return cv::Point(
                        (loX <= hiX) ? std::clamp(p.x, loX, hiX) : (selW / 2),
                        (loY <= hiY) ? std::clamp(p.y, loY, hiY) : (selH / 2));
                };

                if (isDraggedOffset) {
                    elem->endPt = clampLensToSel(end);
                    elem->hasLeaderArrow = std::hypot(static_cast<double>(elem->endPt.x - start.x),
                                                      static_cast<double>(elem->endPt.y - start.y)) > 8.0;
                } else if (!shiftHeld && m_state->magnifierCalloutMode) {
                    // 引出详图模式下原地单击：自动朝选区内最开阔空白方向智能引出，100% 不遮挡原位文字上下文
                    elem->endPt = computeSmartMagnifierCalloutCenter(
                        start, magRadius, m_state->dynamicMagnifierScale, selW, selH, currentDpiScale);
                    elem->hasLeaderArrow = std::hypot(static_cast<double>(elem->endPt.x - start.x),
                                                      static_cast<double>(elem->endPt.y - start.y)) > 8.0;
                } else {
                    elem->endPt = start;
                    elem->hasLeaderArrow = false;
                }
                m_state->activeElement = elem;
                elem->isActive = true;
            }
            break;
        }

        case MarkupTool::Pen: {
            auto* elem = m_state->markup.drawPenStroke(m_state->penPoints, m_state->currentColor, static_cast<float>(m_state->currentStrokeWidth));
            if (elem) {
                elem->lineStyle = m_state->currentLineStyle;
                elem->smoothCurve = m_state->currentSmoothCurve;
                elem->dpiScale = currentDpiScale;
                // 自由画笔松手后直接落笔不强制弹选框，方便顺滑连画；如需编辑随时点击轨迹即可选中
                if (m_state->activeElement) {
                    m_state->activeElement->isActive = false;
                    m_state->activeElement = nullptr;
                }
            }
            break;
        }

        case MarkupTool::Highlight: {
            MarkupElement* elem = nullptr;
            if (m_state->isTextMarkupStreaming && !m_state->liveTextMarkupPreviewSpans.empty()) {
                if (m_state->currentTextMarkupMode == TextMarkupMode::Highlight) {
                    elem = m_state->markup.drawTextHighlightSpans(
                        m_state->liveTextMarkupPreviewSpans, m_state->currentColor);
                } else if (m_state->currentTextMarkupMode == TextMarkupMode::WavyUnderline) {
                    elem = m_state->markup.drawTextUnderlineSpans(
                        m_state->liveTextMarkupPreviewSpans, m_state->currentColor, LineStyle::Wavy, 0.0f);
                } else {
                    elem = m_state->markup.drawTextUnderlineSpans(
                        m_state->liveTextMarkupPreviewSpans, m_state->currentColor, LineStyle::Solid, 0.0f);
                }
            } else if (m_state->currentTextMarkupMode == TextMarkupMode::WavyUnderline) {
                elem = m_state->markup.drawLine(
                    start, end, m_state->currentColor, static_cast<float>(m_state->currentStrokeWidth), LineStyle::Wavy);
            } else if (m_state->currentTextMarkupMode == TextMarkupMode::StraightUnderline) {
                elem = m_state->markup.drawLine(
                    start, end, m_state->currentColor, static_cast<float>(m_state->currentStrokeWidth), LineStyle::Solid);
            } else if (m_state->currentTextMarkupMode == TextMarkupMode::Highlight && !m_state->penPoints.empty()) {
                const float freeHighlightW = (std::max)(14.0f, static_cast<float>(m_state->currentStrokeWidth) * 3.5f);
                elem = m_state->markup.drawFreehandHighlight(
                    m_state->penPoints, m_state->currentColor, freeHighlightW);
            } else {
                elem = m_state->markup.drawHighlight(start, end, m_state->currentColor);
            }
            m_state->isTextMarkupStreaming = false;
            m_state->liveTextMarkupPreviewSpans.clear();
            if (elem) {
                elem->dpiScale = currentDpiScale;
                // 荧光笔 / 划线松手不套外围矩形选中框，彻底消除突兀视觉干扰；点击后仍可选中微调
                if (m_state->activeElement) {
                    m_state->activeElement->isActive = false;
                    m_state->activeElement = nullptr;
                }
            }
            break;
        }

        case MarkupTool::Mosaic: {
            MarkupElement* elem = nullptr;
            const float freeBrushW = static_cast<float>(std::clamp(m_state->effectBrushWidth, 8, 64));
            if (m_state->effectFreehandMode && !m_state->penPoints.empty()) {
                if (m_state->currentMosaicType == 1) {
                    int ksize = (std::max)(5, m_state->currentStrokeWidth * 3);
                    elem = m_state->markup.applyFreehandBlur(m_state->penPoints, freeBrushW, ksize);
                } else {
                    int bs = (std::max)(4, m_state->currentStrokeWidth * 2);
                    elem = m_state->markup.applyFreehandMosaic(m_state->penPoints, freeBrushW, bs);
                }
            } else if (m_state->currentMosaicType == 1) {
                int ksize = (std::max)(5, m_state->currentStrokeWidth * 3);
                elem = m_state->markup.applyBlur(start, end, ksize);
            } else {
                int bs = (std::max)(4, m_state->currentStrokeWidth * 2);
                elem = m_state->markup.applyMosaic(start, end, bs);
            }
            if (elem) {
                elem->dpiScale = currentDpiScale;
                if (!elem->isFreehandMask) {
                    elem->thickness = static_cast<float>(m_state->currentStrokeWidth);
                    m_state->activeElement = elem;
                    elem->isActive = true;
                } else if (m_state->activeElement) {
                    m_state->activeElement->isActive = false;
                    m_state->activeElement = nullptr;
                }
            }
            break;
        }

        case MarkupTool::Blur: {
            int ksize = (std::max)(5, m_state->currentStrokeWidth * 3);
            const float freeBrushW = static_cast<float>(std::clamp(m_state->effectBrushWidth, 8, 64));
            MarkupElement* elem = (m_state->effectFreehandMode && !m_state->penPoints.empty())
                ? m_state->markup.applyFreehandBlur(m_state->penPoints, freeBrushW, ksize)
                : m_state->markup.applyBlur(start, end, ksize);
            if (elem) {
                elem->dpiScale = currentDpiScale;
                if (!elem->isFreehandMask) {
                    elem->thickness = static_cast<float>(m_state->currentStrokeWidth);
                    m_state->activeElement = elem;
                    elem->isActive = true;
                } else if (m_state->activeElement) {
                    m_state->activeElement->isActive = false;
                    m_state->activeElement = nullptr;
                }
            }
            break;
        }

        case MarkupTool::Inpaint: {
            int radius = std::clamp(m_state->currentStrokeWidth, 2, 16);
            const float freeBrushW = static_cast<float>(std::clamp(m_state->effectBrushWidth, 8, 64));
            MarkupElement* elem = (m_state->effectFreehandMode && !m_state->penPoints.empty())
                ? m_state->markup.applyFreehandInpaint(m_state->penPoints, freeBrushW, radius)
                : m_state->markup.applyInpaint(start, end, radius);
            if (elem) {
                elem->dpiScale = currentDpiScale;
                if (!elem->isFreehandMask) {
                    elem->thickness = static_cast<float>(m_state->currentStrokeWidth);
                }
                if (m_state->activeElement) {
                    m_state->activeElement->isActive = false;
                    m_state->activeElement = nullptr;
                }
            }
            break;
        }

        case MarkupTool::Spotlight: {
            auto* elem = m_state->markup.addSpotlight(
                start, end, m_state->currentColor,
                m_state->currentSpotlightDimAlpha, m_state->currentSpotlightEllipse);
            if (elem) {
                elem->dpiScale = currentDpiScale;
                elem->thickness = static_cast<float>(m_state->currentStrokeWidth);
                elem->cornerRadius = m_state->currentElementCornerRadius;
                elem->spotlightShowBorder = m_state->currentSpotlightBorder;
                m_state->activeElement = elem;
                elem->isActive = true;
            }
            break;
        }

        case MarkupTool::Watermark: {
            std::string wmText = tools3000::core::ConfigManager::instance().get<std::string>(
                "/capture/markup/watermark/text", "CONFIDENTIAL");
            if (wmText.empty()) wmText = "CONFIDENTIAL";
            float wmFontSize = std::clamp(12.0f + static_cast<float>(m_state->currentStrokeWidth) * 1.5f, 12.0f, 64.0f) * currentDpiScale;
            auto* elem = m_state->markup.addWatermark(start, end, wmText, 0.22f, -30.0f);
            if (elem) {
                elem->color = m_state->currentColor;
                elem->fontSize = wmFontSize;
                elem->dpiScale = currentDpiScale;
                elem->thickness = static_cast<float>(m_state->currentStrokeWidth);
                m_state->activeElement = elem;
                elem->isActive = true;
            }
            break;
        }

        case MarkupTool::Text: {
            if (m_state->currentCurvedTextMode) {
                float defaultFontSize = static_cast<float>(tools3000::core::ConfigManager::instance().get<double>(
                    "/capture/markup/text/fontSize", static_cast<double>(kDefaultTextLogicalFontSize)));
                if (defaultFontSize < 10.0f || defaultFontSize > 144.0f) defaultFontSize = kDefaultTextLogicalFontSize;
                const float physFontSize = resolvePhysicalFontSizeFromLogical((std::max)(16.0f, defaultFontSize), currentDpiScale);
                m_state->currentStrokeWidth = static_cast<int>(std::lround(defaultFontSize));
                m_state->familyText.strokeWidth = m_state->currentStrokeWidth;
                const auto cp = curved_text::buildDefaultCurvedTextPoints(
                    {static_cast<float>(start.x), static_cast<float>(start.y)},
                    {static_cast<float>(end.x), static_cast<float>(end.y)},
                    260.0f * currentDpiScale);
                const cv::Point p0(static_cast<int>(std::lround(cp[0].x)), static_cast<int>(std::lround(cp[0].y)));
                auto* elem = m_state->markup.addText(
                    p0, "", m_state->currentColor, physFontSize,
                    m_state->currentTextOutline, m_state->currentTextOutlineColor);
                if (elem) {
                    elem->dpiScale = currentDpiScale;
                    elem->isCurvedText = true;
                    elem->penPoints = {
                        p0,
                        cv::Point(static_cast<int>(std::lround(cp[1].x)), static_cast<int>(std::lround(cp[1].y))),
                        cv::Point(static_cast<int>(std::lround(cp[2].x)), static_cast<int>(std::lround(cp[2].y))),
                        cv::Point(static_cast<int>(std::lround(cp[3].x)), static_cast<int>(std::lround(cp[3].y)))
                    };
                    elem->startPt = elem->penPoints[0];
                    elem->endPt = elem->penPoints[3];
                    elem->fontFamily = m_state->currentTextFontFamily;
                    elem->fontBold = m_state->currentTextBold;
                    elem->fontItalic = m_state->currentTextItalic;
                    elem->fontUnderline = m_state->currentTextUnderline;
                    elem->textAlign = TextAlign::Center;
                    elem->textOutline = m_state->currentTextOutline;
                    elem->textOutlineColor = m_state->currentTextOutlineColor;
                    elem->outlineThickness = static_cast<float>(m_state->currentOutlineWidth);
                    elem->hasCustomOutline = (m_state->currentOutlineWidth != 2 || !m_state->currentTextOutlineColor.isAuto());
                    elem->textBoxBorderColor = m_state->currentTextBoxBorderColor;
                    elem->textBoxBorderWidth = m_state->currentTextBoxBorderWidth;
                    elem->textShadow = m_state->currentTextShadow;
                    elem->curvedTextShowPath = m_state->currentCurvedTextShowPath;
                    elem->curvedTextShowEndDots = m_state->currentCurvedTextShowEndDots;
                    elem->curvedTextPathStyle = m_state->currentCurvedTextPathStyle;
                    elem->isActive = true;
                    elem->isEditing = true;
                    elem->textCaret = 0;
                    elem->textSelAnchor = 0;
                    elem->textLastCaretTick = GetTickCount();
                    m_state->activeElement = elem;
                    m_state->lastCoalescedUndoElemId = elem->id;
                    m_state->lastCoalescedUndoTick = elem->textLastCaretTick;
                    m_state->textPreferredCaretX = -1.0f;
                    if (m_hwnd) {
                        SetTimer(m_hwnd, RENDER_TIMER_ID, 16, nullptr);
                        syncImeCompositionWindow(m_hwnd);
                    }
                }
            }
            break;
        }

        default:
            break;
    }

    m_state->isMarking = false;
    m_state->state = OverlayState::Selected;
    m_renderer->markMarkupDirty();
    m_renderer->invalidate();
    m_state->toolbarLayoutValid = false;
}

void CaptureInput::prepareMarkupBase() {
    if (!m_state || !m_state->hasActiveBaseImage()) return;

    auto rect = currentSelectionRect();
    int x = static_cast<int>(std::round(rect.left));
    int y = static_cast<int>(std::round(rect.top));
    int w = static_cast<int>(std::round(rect.right - rect.left));
    int h = static_cast<int>(std::round(rect.bottom - rect.top));
    if (w <= 0 || h <= 0) return;

    cv::Rect targetRect(x, y, w, h);
    syncOffsetMarkupBase(
        m_state->activeBaseImage(),
        m_state->activeBaseOrigin(),
        targetRect,
        m_state->markupBaseReady,
        m_state->markupBaseRect,
        m_state->markup);
    if (m_renderer) {
        m_renderer->markMarkupDirty();
    }
    scheduleSelectionQrScan();
}

CaptureInput::~CaptureInput() {
    m_selectionSerialWorker.shutdown();
}

void CaptureInput::cancelPendingQrScan(HWND hwnd) noexcept {
    m_hasPendingQrScan = false;
    m_pendingQrScanRect = {};
    m_selectionSerialWorker.cancelQr();
    HWND targetHwnd = hwnd ? hwnd : m_hwnd;
    if (targetHwnd && IsWindow(targetHwnd)) {
        KillTimer(targetHwnd, SELECTION_QR_DEBOUNCE_TIMER_ID);
    }
}

void CaptureInput::clearSelectionQrState() noexcept {
    cancelPendingQrScan(m_hwnd);
    if (!m_state) return;
    m_state->detectedQrText.clear();
    m_state->detectedQrItems.clear();
    m_state->activeQrIndex = 0;
    m_state->detectedQrIsUrl = false;
    m_state->qrChipRect = {0, 0, 0, 0};
    m_state->qrChipCopyRect = {0, 0, 0, 0};
    m_state->qrChipOpenRect = {0, 0, 0, 0};
    m_state->qrChipCycleRect = {0, 0, 0, 0};
    m_state->isQrChipHovered = false;
    m_state->isQrOpenHovered = false;
    m_state->isQrCycleHovered = false;
    if (m_state->isPopupActive<QrResultPopupState>()) {
        m_state->closeActivePopup();
    }
    m_state->selectionQrCachedRect = {};
    ++m_state->selectionQrRequestSeq;
}

void CaptureInput::triggerExplicitQrScan() {
    if (!m_state || !m_renderer || !m_state->hasActiveBaseImage()) return;
    if (m_state->isRecordMode()) return;

    // 若多码浮窗已打开，再次点击工具栏按钮或快捷键优雅切换收起
    if (m_state->isPopupActive<QrResultPopupState>()) {
        m_state->closeActivePopup();
        m_state->toolbarLayoutValid = false;
        m_renderer->invalidate();
        return;
    }

    cv::Rect clipped{};
    cv::Mat cropImg;
    if (!modeless_pin_helper::extractActiveSelectionCrop(*m_state, currentSelectionRect(), 16, 16, clipped, cropImg)) return;

    std::vector<std::string> foundTexts;
    if (m_state->selectionQrCachedRect == clipped && !m_state->detectedQrItems.empty()) {
        foundTexts = m_state->detectedQrItems;
    } else {
        auto appendUnique = [&](const std::vector<tools3000::ocr::OcrQrResult>& items) {
            for (const auto& item : items) {
                if (item.text.empty()) continue;
                if (std::find(foundTexts.begin(), foundTexts.end(), item.text) == foundTexts.end()) {
                    foundTexts.push_back(item.text);
                }
            }
        };
        try {
            // 统一直喂原始全分辨率选区给 ZXing-C++ 三层级联引擎（内置静默边/圆点桥接/多尺度/CLAHE/反色/ROI 聚焦）
            appendUnique(tools3000::ocr::OcrEngine::detectQrCodes(cropImg));
        } catch (const std::exception& e) {
            LOG_WARN("CaptureInput: explicit QR scan failed: {}", e.what());
        } catch (...) {
            LOG_WARN("CaptureInput: explicit QR scan unknown exception");
        }
    }

    const bool zh = tools3000::core::isUiLanguageChinese();
    if (foundTexts.empty()) {
        const std::wstring msg = tools3000::core::trWCstrFor(
            zh, L"未在选区内识别到二维码", L"No QR code found in selection");
        m_state->loupeToastMessage = msg;
        m_state->loupeToastUntil = GetTickCount() + 2200;
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
        m_renderer->invalidate();
        return;
    }

    closeAllCapturePopups(*m_state, true);
    m_state->selectionQrCachedRect = clipped;
    m_state->detectedQrItems = foundTexts;
    m_state->activeQrIndex = 0;
    m_state->detectedQrText = foundTexts.front();
    m_state->detectedQrIsUrl = !extractSafeHttpUrl(m_state->detectedQrText).empty();

    auto& qrPop = m_state->openOrReplacePopupChecked<QrResultPopupState>();
    qrPop.rows.reserve(foundTexts.size());
    for (const auto& text : foundTexts) {
        QrResultPopupRow row{};
        row.text = text;
        row.isUrl = !extractSafeHttpUrl(text).empty();
        qrPop.rows.push_back(std::move(row));
    }
    m_state->toolbarLayoutValid = false;
    updateHoverCursor(m_state->currentCursor);
    m_renderer->invalidate();
}

void CaptureInput::scheduleSelectionQrScan() {
    if (!m_state || !m_state->hasActiveBaseImage()) {
        clearSelectionQrState();
        return;
    }
    if (m_state->isRecordMode()) {
        clearSelectionQrState();
        return;
    }
    if (m_state->dragging || m_state->isAdjustingSelection) {
        clearSelectionQrState();
        return;
    }

    const cv::Mat& baseImg = m_state->activeBaseImage();
    const POINT org = m_state->activeBaseOrigin();
    const D2D1_RECT_F sel = currentSelectionRect();
    const int rx = static_cast<int>(std::round(sel.left)) - org.x;
    const int ry = static_cast<int>(std::round(sel.top)) - org.y;
    const int rw = static_cast<int>(std::round(sel.right - sel.left));
    const int rh = static_cast<int>(std::round(sel.bottom - sel.top));
    if (rw < 24 || rh < 24) {
        clearSelectionQrState();
        return;
    }
    const cv::Rect clipped = cv::Rect(rx, ry, rw, rh) & cv::Rect(0, 0, baseImg.cols, baseImg.rows);
    if (clipped.width < 24 || clipped.height < 24) {
        clearSelectionQrState();
        return;
    }

    if (m_state->selectionQrCachedRect == clipped && !m_hasPendingQrScan) return;
    if (m_hasPendingQrScan && m_pendingQrScanRect == clipped) return;

    clearSelectionQrState();
    m_pendingQrScanRect = clipped;
    m_hasPendingQrScan = true;
    if (m_hwnd && IsWindow(m_hwnd)) {
        // 200ms 选区稳定防抖：选区未稳定即双击复制或按 Esc 取消时，0 次唤醒后台 QR 扫描与 OpenCV 管线
        SetTimer(m_hwnd, SELECTION_QR_DEBOUNCE_TIMER_ID, kSelectionQrDebounceMs, nullptr);
    }
}

void CaptureInput::handleSelectionQrDebounceTimer(HWND hwnd) {
    HWND targetHwnd = hwnd ? hwnd : m_hwnd;
    if (targetHwnd && IsWindow(targetHwnd)) {
        KillTimer(targetHwnd, SELECTION_QR_DEBOUNCE_TIMER_ID);
    }

    const bool overlayActive = m_state && m_state->hasActiveBaseImage() &&
        m_state->state.load() != OverlayState::Idle &&
        CaptureOverlay::instance().isOverlayVisible();
    if (!shouldDispatchSelectionQrAfterDebounce(
            m_hasPendingQrScan,
            overlayActive,
            m_state && m_state->isRecordMode(),
            m_state && m_state->dragging,
            m_state && m_state->isAdjustingSelection)) {
        m_hasPendingQrScan = false;
        m_pendingQrScanRect = {};
        return;
    }

    m_hasPendingQrScan = false;
    m_pendingQrScanRect = {};

    cv::Rect clipped{};
    cv::Mat cropImg;
    if (!modeless_pin_helper::extractActiveSelectionCrop(*m_state, currentSelectionRect(), 24, 24, clipped, cropImg)) {
        clearSelectionQrState();
        return;
    }
    if (m_state->selectionQrCachedRect == clipped) return;

    m_state->selectionQrCachedRect = clipped;
    const uint64_t reqSeq = m_state->selectionQrRequestSeq;
    CaptureState* statePtr = m_state;
    CaptureRenderer* rendererPtr = m_renderer;
    CaptureInput* selfPtr = this;

    // 投递至单一惰性复用串行工作线程（含协作式取消令牌），绝不并发派生新线程撞击 OpenCV
    m_selectionSerialWorker.submitQr(
        [cropImg = std::move(cropImg), reqSeq, statePtr, rendererPtr, selfPtr](
            const SelectionAsyncSerialWorker::CancelPredicate& shouldCancel) mutable {
            if (shouldCancel && shouldCancel()) return;
            std::vector<std::string> foundTexts;
            try {
                // 超大选区（如 4K 全屏截图）等比收敛至长边 <= 2400px，保留高清圆点小码细节同时保持毫秒级响应
                cv::Mat scanImg = cropImg;
                constexpr int kMaxScanEdge = 2400;
                const int maxDim = (std::max)(scanImg.cols, scanImg.rows);
                if (maxDim > kMaxScanEdge) {
                    const double scale = static_cast<double>(kMaxScanEdge) / static_cast<double>(maxDim);
                    cv::Mat resized;
                    cv::resize(scanImg, resized, cv::Size(), scale, scale, cv::INTER_AREA);
                    scanImg = std::move(resized);
                }
                if (shouldCancel && shouldCancel()) return;
                auto detected = tools3000::ocr::OcrEngine::detectQrCodes(scanImg, shouldCancel);
                if (shouldCancel && shouldCancel()) return;
                foundTexts.reserve(detected.size());
                for (auto& item : detected) {
                    if (item.text.empty()) continue;
                    if (std::find(foundTexts.begin(), foundTexts.end(), item.text) == foundTexts.end()) {
                        foundTexts.push_back(std::move(item.text));
                    }
                }
            } catch (const std::exception& e) {
                LOG_WARN("CaptureInput: background selection QR scan failed: {}", e.what());
                foundTexts.clear();
            } catch (...) {
                LOG_WARN("CaptureInput: background selection QR scan unknown exception");
                foundTexts.clear();
            }

            if (shouldCancel && shouldCancel()) return;

            tools3000::core::MainThreadDispatcher::instance().post(
                [reqSeq, statePtr, rendererPtr, selfPtr, items = std::move(foundTexts)]() mutable {
                    if (!CaptureOverlay::instance().isOverlayVisible() || !statePtr) return;
                    if (statePtr->selectionQrRequestSeq != reqSeq) return;
                    if (statePtr->state.load() == OverlayState::Idle) return;
                    statePtr->detectedQrItems = std::move(items);
                    statePtr->activeQrIndex = 0;
                    if (!statePtr->detectedQrItems.empty()) {
                        statePtr->detectedQrText = statePtr->detectedQrItems.front();
                        statePtr->detectedQrIsUrl = !extractSafeHttpUrl(statePtr->detectedQrText).empty();
                    } else {
                        statePtr->detectedQrText.clear();
                        statePtr->detectedQrIsUrl = false;
                    }
                    if (selfPtr) {
                        selfPtr->updateHoverCursor(statePtr->currentCursor);
                    }
                    if (rendererPtr) {
                        rendererPtr->invalidate();
                    }
                });
        });
}

void CaptureInput::rebuildMarkupBase() {
    prepareMarkupBase();
    if (m_state && m_state->isMarkupToolActive &&
        m_state->currentTool == MarkupTool::Highlight &&
        m_state->currentTextMarkupMode != TextMarkupMode::RectRegion) {
        ensureSelectionOcrForTextMarkup();
    }
}

void CaptureInput::ensureSelectionOcrForTextMarkup() {
    if (!m_state || !m_state->hasActiveBaseImage()) return;
    if (m_state->isRecordMode()) return;

    cv::Rect clipped{};
    cv::Mat cropImg;
    if (!modeless_pin_helper::extractActiveSelectionCrop(*m_state, currentSelectionRect(), 12, 10, clipped, cropImg)) return;

    if (m_state->selectionOcrCachedRect == clipped &&
        (m_state->selectionOcrReady || m_state->selectionOcrInFlight)) {
        return;
    }

    m_state->selectionOcrCachedRect = clipped;
    m_state->selectionOcrReady = false;
    m_state->selectionOcrInFlight = true;
    m_state->selectionOcrBlocks.clear();
    const uint64_t reqSeq = ++m_state->selectionOcrRequestSeq;
    CaptureState* statePtr = m_state;
    CaptureRenderer* rendererPtr = m_renderer;
    CaptureInput* selfPtr = this;

    // 复用同一惰性串行工作线程执行文字批注 OCR，杜绝 detach 多线程并发撞击 OpenCV
    m_selectionSerialWorker.submitOcr(
        [cropImg = std::move(cropImg), reqSeq, statePtr, rendererPtr, selfPtr](
            const SelectionAsyncSerialWorker::CancelPredicate& shouldCancel) mutable {
            if (shouldCancel && shouldCancel()) return;
            std::vector<CaptureState::SelectionOcrBlock> parsedBlocks;
            try {
                auto ocrLines = tools3000::ocr::OcrEngine::instance().extractText(cropImg);
                if (shouldCancel && shouldCancel()) return;
                parsedBlocks.reserve(ocrLines.size());
                for (auto& line : ocrLines) {
                    if (line.text.empty() || line.box.width <= 0 || line.box.height <= 0) continue;
                    CaptureState::SelectionOcrBlock blk;
                    blk.text = std::move(line.text);
                    blk.origBox = line.box;
                    blk.layoutRegionId = line.layoutRegionId;
                    blk.alignedRowId = line.alignedRowId;
                    blk.charBoxes = !line.charBoxes.empty()
                        ? std::move(line.charBoxes)
                        : tools3000::ocr::OcrEngine::buildProportionalCharBoxes(blk.text, blk.origBox);
                    parsedBlocks.push_back(std::move(blk));
                }
            } catch (const std::exception& e) {
                LOG_ERROR("CaptureInput: background selection OCR exception: {}", e.what());
                parsedBlocks.clear();
            } catch (...) {
                LOG_ERROR("CaptureInput: background selection OCR unknown exception");
                parsedBlocks.clear();
            }

            if (shouldCancel && shouldCancel()) return;

            tools3000::core::MainThreadDispatcher::instance().post(
                [reqSeq, statePtr, rendererPtr, selfPtr, blocks = std::move(parsedBlocks)]() mutable {
                    if (!CaptureOverlay::instance().isOverlayVisible() || !statePtr) return;
                    if (statePtr->selectionOcrRequestSeq != reqSeq) return;
                    statePtr->selectionOcrBlocks = std::move(blocks);
                    statePtr->selectionOcrInFlight = false;
                    statePtr->selectionOcrReady = true;
                    if (selfPtr) {
                        selfPtr->updateHoverCursor(statePtr->currentCursor);
                    }
                    if (rendererPtr) {
                        rendererPtr->invalidate();
                    }
                });
        });
}

double CaptureInput::steadyClockNowMs() noexcept {
    LARGE_INTEGER nowQpc{}, freqQpc{};
    if (QueryPerformanceCounter(&nowQpc) && QueryPerformanceFrequency(&freqQpc) && freqQpc.QuadPart > 0) {
        return static_cast<double>(nowQpc.QuadPart) * 1000.0 / static_cast<double>(freqQpc.QuadPart);
    }
    return static_cast<double>(GetTickCount64());
}

void CaptureInput::beginDetectionSession(
    int originX, int originY, int width, int height,
    const cv::Mat* frozenScreen, const std::vector<HWND>& extraExcludeOverlayHwnds) {
    cancelAllDetectionStabilizers(m_hwnd);
    m_cursorVelocity.reset(); m_oscillationFilter.reset();
    m_lastDetectedTopHwnd = nullptr; m_lastDetectScreenPt = {INT_MIN, INT_MIN};
    m_hasAsyncRefinedActive = false; m_awaitingCrossWindowFirstAsync = false; m_pendingAsyncRefineGen = 0;
    m_lastHierarchyAnimQpc = 0; m_lastHoverProbeMs = 0.0;
    m_elementDetector.beginSession(m_hwnd, originX, originY, width, height, frozenScreen, nullptr, extraExcludeOverlayHwnds);
}

void CaptureInput::endDetectionSession() {
    cancelPendingQrScan(m_hwnd); m_selectionSerialWorker.cancelOcr();
    cancelAllDetectionStabilizers(m_hwnd);
    m_cursorVelocity.reset(); m_oscillationFilter.reset();
    m_lastDetectedTopHwnd = nullptr; m_lastDetectScreenPt = {INT_MIN, INT_MIN};
    m_hasAsyncRefinedActive = false; m_awaitingCrossWindowFirstAsync = false; m_pendingAsyncRefineGen = 0;
    m_lastHierarchyAnimQpc = 0; m_lastHoverProbeMs = 0.0;
    m_elementDetector.endSession();
}

void CaptureInput::cancelPendingCoarseDetection(HWND hwnd) noexcept {
    if (m_hasPendingCoarseCandidates) { m_pendingCoarseCandidates.clear(); m_hasPendingCoarseCandidates = false; }
    HWND targetHwnd = hwnd ? hwnd : m_hwnd;
    if (targetHwnd && IsWindow(targetHwnd)) KillTimer(targetHwnd, COARSE_DETECT_DEFER_TIMER_ID);
}

void CaptureInput::cancelPendingExpansionDwell(HWND hwnd) noexcept {
    if (m_hasPendingExpansionCandidates) { m_pendingExpansionCandidates.clear(); m_hasPendingExpansionCandidates = false; }
    m_expansionDwellStartMs = 0.0; m_expansionDwellRequiredMs = kExpansionDwellMs;
    HWND targetHwnd = hwnd ? hwnd : m_hwnd;
    if (targetHwnd && IsWindow(targetHwnd)) KillTimer(targetHwnd, DETECT_EXPANSION_DWELL_TIMER_ID);
}

void CaptureInput::cancelPendingFastSweepProbe(HWND hwnd) noexcept {
    m_hasPendingFastSweepProbe = false;
    HWND targetHwnd = hwnd ? hwnd : m_hwnd;
    if (targetHwnd && IsWindow(targetHwnd)) KillTimer(targetHwnd, DETECT_FAST_SWEEP_SETTLE_TIMER_ID);
}

void CaptureInput::cancelAllDetectionStabilizers(HWND hwnd) noexcept {
    m_pendingAsyncRefineGen = 0;
    cancelPendingCoarseDetection(hwnd); cancelPendingExpansionDwell(hwnd);
    cancelPendingFastSweepProbe(hwnd); cancelPendingHoverDebounce(hwnd);
}

void CaptureInput::scheduleDeferredExpansion(
    HWND hwnd,
    const std::vector<DetectedElementCandidate>& candidates,
    UINT dwellDelayMs) {
    if (candidates.empty()) return;
    const bool needResetTimer = !m_hasPendingExpansionCandidates || (dwellDelayMs > m_expansionDwellRequiredMs);
    m_pendingExpansionCandidates = candidates;
    m_hasPendingExpansionCandidates = true;
    if (needResetTimer) {
        m_expansionDwellStartMs = steadyClockNowMs();
        m_expansionDwellRequiredMs = dwellDelayMs;
        HWND targetHwnd = hwnd ? hwnd : m_hwnd;
        if (targetHwnd && IsWindow(targetHwnd)) {
            SetTimer(targetHwnd, DETECT_EXPANSION_DWELL_TIMER_ID, dwellDelayMs, nullptr);
        }
    }
}

void CaptureInput::handleExpansionDwellTimer(HWND hwnd) {
    if (hwnd && IsWindow(hwnd)) KillTimer(hwnd, DETECT_EXPANSION_DWELL_TIMER_ID);
    if (!m_hasPendingExpansionCandidates || !m_state ||
        m_state->state.load() != OverlayState::Selecting ||
        m_state->dragging || !m_state->options.autoDetectWindow ||
        m_state->detectedWindowHierarchyUserLocked) {
        cancelPendingExpansionDwell(hwnd);
        return;
    }

    const double nowMs = steadyClockNowMs();
    if (shouldDeferCoarseFallbackWhileAsyncInFlight(
            m_pendingAsyncRefineGen, m_hasAsyncRefinedActive, m_pendingExpansionCandidates, nowMs, m_expansionDwellStartMs) ||
        !shouldCommitDeferredExpansion(nowMs, m_expansionDwellStartMs, m_cursorVelocity, m_expansionDwellRequiredMs)) {
        if (hwnd && IsWindow(hwnd)) SetTimer(hwnd, DETECT_EXPANSION_DWELL_TIMER_ID, kExpansionDwellRecheckMs, nullptr);
        return;
    }

    auto pending = std::move(m_pendingExpansionCandidates);
    m_pendingExpansionCandidates.clear();
    m_hasPendingExpansionCandidates = false;
    m_expansionDwellStartMs = 0.0; m_expansionDwellRequiredMs = kExpansionDwellMs;
    if (pending.empty()) return;

    m_hasAsyncRefinedActive =
        (pending.front().kind == DetectedCandidateKind::UiaElement ||
         pending.front().kind == DetectedCandidateKind::VisionRegion);
    applyDetectedCandidates(pending, /*animate=*/true, hwnd, /*fastExpansionAnim=*/true);
    if (m_renderer) m_renderer->invalidate();
}

void CaptureInput::handleFastSweepSettleTimer(HWND hwnd) {
    if (hwnd && IsWindow(hwnd)) {
        KillTimer(hwnd, DETECT_FAST_SWEEP_SETTLE_TIMER_ID);
    }
    if (!m_hasPendingFastSweepProbe || !m_state ||
        m_state->state.load() != OverlayState::Selecting ||
        m_state->dragging || !m_state->options.autoDetectWindow ||
        m_state->detectedWindowHierarchyUserLocked) {
        m_hasPendingFastSweepProbe = false;
        return;
    }

    const double nowMs = steadyClockNowMs();
    if (m_cursorVelocity.idleDurationMs(nowMs) < kFastSweepIdleSettleMs &&
        m_cursorVelocity.decayedSpeed(nowMs) > kFastSweepExitSpeedPxPerSec) {
        if (hwnd && IsWindow(hwnd)) {
            SetTimer(hwnd, DETECT_FAST_SWEEP_SETTLE_TIMER_ID, kFastSweepSettleMs, nullptr);
        }
        return;
    }

    m_cursorVelocity.fastSweeping = false;
    const POINT targetPt = m_pendingFastSweepScreenPt;
    m_hasPendingFastSweepProbe = false;
    updateWindowDetectionAtCursor(hwnd, targetPt, /*allowAsyncRefine=*/true);
    if (m_renderer) {
        m_renderer->invalidate();
    }
}

void CaptureInput::flushPendingCoarseDetection(HWND hwnd, bool requirePointMatch, POINT clientPt) {
    if (!m_hasPendingCoarseCandidates || !m_state) {
        cancelPendingCoarseDetection(hwnd);
        return;
    }
    auto pending = std::move(m_pendingCoarseCandidates);
    m_pendingCoarseCandidates.clear();
    m_hasPendingCoarseCandidates = false;
    HWND targetHwnd = hwnd ? hwnd : m_hwnd;
    if (targetHwnd && IsWindow(targetHwnd)) {
        KillTimer(targetHwnd, COARSE_DETECT_DEFER_TIMER_ID);
    }
    if (pending.empty()) {
        return;
    }
    if (requirePointMatch) {
        const RECT& curRect = m_state->detectedWindow;
        const bool insideCurrent =
            curRect.right > curRect.left && curRect.bottom > curRect.top &&
            PtInRect(&curRect, clientPt) != FALSE;
        const RECT& pendingRect = pending.front().rect;
        const bool insidePending =
            pendingRect.right > pendingRect.left && pendingRect.bottom > pendingRect.top &&
            PtInRect(&pendingRect, clientPt) != FALSE;
        if (insideCurrent || !insidePending) {
            return;
        }
    }
    m_hasAsyncRefinedActive = false;
    m_awaitingCrossWindowFirstAsync = false;
    cancelPendingExpansionDwell(hwnd);
    applyDetectedCandidates(pending, /*animate=*/false, hwnd);
    if (m_renderer) {
        m_renderer->invalidate();
    }
}

void CaptureInput::handleCoarseDetectDeferTimer(HWND hwnd) {
    if (hwnd && IsWindow(hwnd)) {
        KillTimer(hwnd, COARSE_DETECT_DEFER_TIMER_ID);
    }
    if (!m_hasPendingCoarseCandidates || !m_state ||
        m_state->state.load() != OverlayState::Selecting ||
        m_state->dragging || !m_state->options.autoDetectWindow ||
        m_state->detectedWindowHierarchyUserLocked) {
        m_pendingCoarseCandidates.clear();
        m_hasPendingCoarseCandidates = false;
        return;
    }
    flushPendingCoarseDetection(hwnd, /*requirePointMatch=*/false, POINT{0, 0});
}

namespace {
[[nodiscard]] ResolvedHierarchyTarget resolveCaptureHierarchyTarget(
    const CaptureState& state, HWND hwnd, POINT screenPt,
    const std::vector<DetectedElementCandidate>& candidates,
    bool wasWindowFrameEdgeSnapped = false,
    POINT* outLocalPt = nullptr, float* outDpi = nullptr) noexcept {
    const bool hasPt = (screenPt.x != INT_MIN && screenPt.y != INT_MIN);
    const POINT localPt = hasPt ? state.screenToLogicalPoint(screenPt, hwnd) : state.currentCursor;
    const float dpi = hasPt ? tools3000::core::dpi::scaleAtPoint(screenPt)
                            : std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    if (outLocalPt) *outLocalPt = localPt;
    if (outDpi) *outDpi = dpi;
    return resolveHierarchySelectionTarget(
        candidates, parseElementDetectGranularity(state.options.elementDetectGranularity),
        dpi, localPt, nullptr, wasWindowFrameEdgeSnapped);
}
} // namespace

bool CaptureInput::isWindowFrameEdgeSnapActiveFor(HWND topHwnd) const noexcept {
    return m_oscillationFilter.hasCurrent &&
           m_oscillationFilter.lastTopHwndKey == reinterpret_cast<std::uintptr_t>(topHwnd) &&
           m_oscillationFilter.lastCommitWasWindowFrameEdgeSnap;
}

void CaptureInput::applyDetectedCandidates(
    const std::vector<DetectedElementCandidate>& candidates,
    bool animate,
    HWND hwnd,
    bool fastExpansionAnim) {
    if (!m_state) return;

    const RECT prevRect = m_state->detectedWindow;
    const bool hadPrev = (prevRect.right > prevRect.left && prevRect.bottom > prevRect.top);

    m_state->detectedWindowHierarchy.clear(); m_state->detectedWindowHierarchyDescriptions.clear(); m_state->detectedWindowHierarchyRadii.clear();
    m_state->detectedWindowCandidates = candidates;
    m_state->detectedWindowHierarchy.reserve(candidates.size());
    m_state->detectedWindowHierarchyDescriptions.reserve(candidates.size());
    m_state->detectedWindowHierarchyRadii.reserve(candidates.size());
    for (const auto& cand : candidates) {
        m_state->detectedWindowHierarchy.push_back(cand.rect);
        m_state->detectedWindowHierarchyDescriptions.push_back(cand.description);
        m_state->detectedWindowHierarchyRadii.push_back(cand.cornerRadius);
    }
    const auto resolved = resolveCaptureHierarchyTarget(
        *m_state, hwnd, m_lastDetectScreenPt, candidates, isWindowFrameEdgeSnapActiveFor(m_lastDetectedTopHwnd));
    const int defaultIdx = resolved.index;
    m_state->detectedWindowHierarchyIndex = defaultIdx;
    m_state->detectedWindowHierarchyUserLocked = false;
    m_state->detectedWindowHierarchyLockAnchorScreenPt = {INT_MIN, INT_MIN};
    if (m_state->detectedWindowHierarchy.empty()) {
        m_state->detectedWindow = {}; m_state->detectedWindowCornerRadius = 0.0f;
        m_state->animDetectedWindowRect = {}; m_state->targetDetectedWindowRect = {};
        m_state->animVelocity = D2D1::RectF(0, 0, 0, 0); m_state->isHierarchyAnimating = false; m_lastHierarchyAnimQpc = 0;
        return;
    }

    const RECT nextRect = m_state->detectedWindowHierarchy[defaultIdx];
    m_state->detectedWindow = nextRect;
    m_state->detectedWindowCornerRadius = m_state->detectedWindowHierarchyRadii[defaultIdx];
    m_oscillationFilter.recordCommit(
        reinterpret_cast<std::uintptr_t>(m_lastDetectedTopHwnd),
        nextRect, m_lastDetectScreenPt, steadyClockNowMs(), false, resolved.preferWindowFrame);

    const D2D1_RECT_F targetF = D2D1::RectF(
        static_cast<float>(nextRect.left),
        static_cast<float>(nextRect.top),
        static_cast<float>(nextRect.right),
        static_cast<float>(nextRect.bottom));

    const bool rectChanged =
        !hadPrev ||
        std::abs(prevRect.left - nextRect.left) > 2 ||
        std::abs(prevRect.top - nextRect.top) > 2 ||
        std::abs(prevRect.right - nextRect.right) > 2 ||
        std::abs(prevRect.bottom - nextRect.bottom) > 2;

    if (animate && hadPrev && rectChanged) {
        if (m_state->animDetectedWindowRect.right <= m_state->animDetectedWindowRect.left) {
            m_state->animDetectedWindowRect = D2D1::RectF(
                static_cast<float>(prevRect.left),
                static_cast<float>(prevRect.top),
                static_cast<float>(prevRect.right),
                static_cast<float>(prevRect.bottom));
            m_state->animVelocity = D2D1::RectF(0, 0, 0, 0);
        } else {
            m_state->animVelocity.left *= 0.45f;
            m_state->animVelocity.top *= 0.45f;
            m_state->animVelocity.right *= 0.45f;
            m_state->animVelocity.bottom *= 0.45f;
        }
        m_state->targetDetectedWindowRect = targetF;
        if (!m_state->isHierarchyAnimating) {
            LARGE_INTEGER nowQpc{};
            m_lastHierarchyAnimQpc = QueryPerformanceCounter(&nowQpc) ? nowQpc.QuadPart : 0;
        }
        m_state->isHierarchyAnimating = true;
        m_state->hierarchyAnimFastExpansion = fastExpansionAnim;
        if (hwnd) SetTimer(hwnd, RENDER_TIMER_ID, 16, nullptr);
    } else {
        m_state->animDetectedWindowRect = targetF;
        m_state->targetDetectedWindowRect = targetF;
        m_state->animVelocity = D2D1::RectF(0, 0, 0, 0);
        m_state->isHierarchyAnimating = false;
        m_state->hierarchyAnimFastExpansion = false;
        m_lastHierarchyAnimQpc = 0;
    }
}

bool CaptureInput::shouldHoldForAntiOscillation(
    HWND topHwnd, POINT screenPt,
    const std::vector<DetectedElementCandidate>& candidates, double nowMs) const noexcept {
    if (!m_state || candidates.empty()) return false;
    POINT localCursorPt{}; float detectDpi = 1.0f;
    const auto resolved = resolveCaptureHierarchyTarget(
        *m_state, m_hwnd, screenPt, candidates, isWindowFrameEdgeSnapActiveFor(topHwnd), &localCursorPt, &detectDpi);
    OscillationFilterInput in{};
    in.topHwndKey = reinterpret_cast<std::uintptr_t>(topHwnd);
    in.candidateRect = candidates[static_cast<std::size_t>(resolved.index)].rect;
    in.cursorClientPt = localCursorPt;
    in.cursorScreenPt = screenPt;
    in.dpiScale = detectDpi;
    in.nowMs = nowMs;
    in.isWindowFrameEdgeSnap = resolved.preferWindowFrame;
    return m_oscillationFilter.evaluate(in) == OscillationFilterDecision::HoldCurrent;
}

void CaptureInput::updateWindowDetectionAtCursor(HWND hwnd, POINT screenPt, bool allowAsyncRefine) {
    if (!m_state) return;
    HWND topHwnd = nullptr;
    auto syncCandidates = m_elementDetector.querySync(screenPt, &topHwnd);
    const double nowMs = steadyClockNowMs();
    const bool sameTopWindow = (topHwnd != nullptr && topHwnd == m_lastDetectedTopHwnd);
    const bool wasEdgeSnapped = sameTopWindow && isWindowFrameEdgeSnapActiveFor(topHwnd);

    // 第 2 层 (#476)：冻屏会话量化点命中 LRU 缓存 — 命中即 0ms 复用，彻底消除后台 live DOM 反复查询闪烁
    std::vector<DetectedElementCandidate> cachedCandidates;
    if (allowAsyncRefine && m_elementDetector.lookupFrozenPointCache(topHwnd, screenPt, cachedCandidates)) {
        if (!sameTopWindow) cancelPendingExpansionDwell(hwnd);
        m_awaitingCrossWindowFirstAsync = false; m_pendingAsyncRefineGen = 0;
        cancelPendingCoarseDetection(hwnd);
        m_lastDetectedTopHwnd = topHwnd;
        m_lastDetectScreenPt = screenPt;
        const auto resolved = resolveCaptureHierarchyTarget(*m_state, hwnd, screenPt, cachedCandidates, wasEdgeSnapped);
        const std::size_t defIdx = static_cast<std::size_t>(resolved.index);
        if (shouldHoldForAntiOscillation(topHwnd, screenPt, cachedCandidates, nowMs)) return;
        if (decideRefinedCandidateCommit(sameTopWindow, m_state->detectedWindow, cachedCandidates, defIdx, resolved.preferWindowFrame) == RefinedCandidateDecision::DeferExpansionDwell) {
            scheduleDeferredExpansion(hwnd, cachedCandidates);
            return;
        }
        cancelPendingExpansionDwell(hwnd);
        m_hasAsyncRefinedActive = (cachedCandidates[defIdx].kind == DetectedCandidateKind::UiaElement || cachedCandidates[defIdx].kind == DetectedCandidateKind::VisionRegion);
        applyDetectedCandidates(cachedCandidates, /*animate=*/false, hwnd);
        return;
    }

    const bool hasActiveVisualRect =
        (m_state->detectedWindow.right > m_state->detectedWindow.left &&
         m_state->detectedWindow.bottom > m_state->detectedWindow.top);
    const bool syncOnlyCoarseWindow = isCoarseWindowOnlyCandidates(syncCandidates);
    const auto syncResolved = resolveCaptureHierarchyTarget(*m_state, hwnd, screenPt, syncCandidates, wasEdgeSnapped);
    const bool hitViaOuterSlop = (topHwnd != nullptr && syncResolved.hitViaOuterSlop);

    CursorDetectionContext ctx{};
    ctx.allowAsyncRefine = allowAsyncRefine;
    ctx.hasValidOverlayHwnd = (hwnd != nullptr);
    ctx.hasTopWindow = (topHwnd != nullptr);
    ctx.sameTopWindow = sameTopWindow;
    ctx.hasActiveVisualRect = hasActiveVisualRect;
    ctx.hasAsyncRefinedActive = m_hasAsyncRefinedActive;
    ctx.syncOnlyCoarseWindow = syncOnlyCoarseWindow;

    const CursorDetectionAction action = (syncResolved.preferWindowFrame || hitViaOuterSlop)
        ? CursorDetectionAction::ApplySyncImmediately
        : decideCursorDetectionTransition(ctx);

    if (!sameTopWindow) {
        cancelPendingExpansionDwell(hwnd); m_pendingAsyncRefineGen = 0;
        m_awaitingCrossWindowFirstAsync = (allowAsyncRefine && hwnd != nullptr && topHwnd != nullptr && !hitViaOuterSlop);
    }

    m_lastDetectedTopHwnd = topHwnd;
    m_lastDetectScreenPt = screenPt;

    if (action == CursorDetectionAction::ApplySyncImmediately) {
        cancelPendingCoarseDetection(hwnd);
        const std::size_t syncDefIdx = static_cast<std::size_t>(syncResolved.index);
        if (!shouldHoldForAntiOscillation(topHwnd, screenPt, syncCandidates, nowMs)) {
            if (decideRefinedCandidateCommit(sameTopWindow, m_state->detectedWindow, syncCandidates, syncDefIdx, syncResolved.preferWindowFrame || hitViaOuterSlop) == RefinedCandidateDecision::DeferExpansionDwell) {
                scheduleDeferredExpansion(hwnd, syncCandidates);
            } else {
                cancelPendingExpansionDwell(hwnd);
                m_hasAsyncRefinedActive = false;
                applyDetectedCandidates(syncCandidates, /*animate=*/false, hwnd);
            }
        }
    } else if (action == CursorDetectionAction::DeferCrossWindowCoarse) {
        const bool alreadyWaiting = m_hasPendingCoarseCandidates;
        m_pendingCoarseCandidates = syncCandidates;
        m_hasPendingCoarseCandidates = true;
        if (!alreadyWaiting && hwnd && IsWindow(hwnd)) {
            SetTimer(hwnd, COARSE_DETECT_DEFER_TIMER_ID, kCrossWindowCoarseDeferMs, nullptr);
        }
    } else {
        cancelPendingCoarseDetection(hwnd);
        scheduleDeferredExpansion(hwnd, syncCandidates, kAsyncRefineAwaitFallbackMs);
    }
    if (allowAsyncRefine && hwnd && topHwnd && !hitViaOuterSlop) {
        m_pendingAsyncRefineGen = m_elementDetector.requestAsyncRefine(hwnd, screenPt, topHwnd, syncCandidates);
    } else {
        m_pendingAsyncRefineGen = 0;
    }
}

void CaptureInput::handleAsyncElementRefined(HWND hwnd) {
    if (!m_state || m_state->state.load() != OverlayState::Selecting ||
        m_state->dragging || !m_state->options.autoDetectWindow || m_state->detectedWindowHierarchyUserLocked) {
        return;
    }
    AsyncRefinedHierarchyResult result{};
    if (!m_elementDetector.consumeRefinedResult(result)) return;
    if (result.generation >= m_pendingAsyncRefineGen) m_pendingAsyncRefineGen = 0;
    const bool isCrossWindowFirstAsync = m_awaitingCrossWindowFirstAsync;
    m_awaitingCrossWindowFirstAsync = false;
    cancelPendingCoarseDetection(hwnd);

    const double nowMs = steadyClockNowMs();
    const bool sameTopWindow = !isCrossWindowFirstAsync;
    const bool wasEdgeSnapped = sameTopWindow && isWindowFrameEdgeSnapActiveFor(m_lastDetectedTopHwnd);
    const auto resolved = resolveCaptureHierarchyTarget(*m_state, hwnd, result.queryScreenPt, result.candidates, wasEdgeSnapped);
    const std::size_t defIdx = static_cast<std::size_t>(resolved.index);
    if (shouldIgnorePartialTimeoutExpansion(
            result.isPartialTimeout, sameTopWindow, m_hasAsyncRefinedActive,
            resolved.preferWindowFrame, m_state->detectedWindow, result.candidates, defIdx)) {
        cancelPendingExpansionDwell(hwnd);
        return;
    }
    if (sameTopWindow && shouldHoldForAntiOscillation(m_lastDetectedTopHwnd, result.queryScreenPt, result.candidates, nowMs)) {
        return;
    }
    if (decideRefinedCandidateCommit(sameTopWindow, m_state->detectedWindow, result.candidates, defIdx, resolved.preferWindowFrame) == RefinedCandidateDecision::DeferExpansionDwell) {
        scheduleDeferredExpansion(hwnd, result.candidates);
        return;
    }

    cancelPendingExpansionDwell(hwnd);
    m_lastDetectScreenPt = result.queryScreenPt;
    m_hasAsyncRefinedActive = !result.candidates.empty() &&
        (result.candidates[defIdx].kind == DetectedCandidateKind::UiaElement ||
         result.candidates[defIdx].kind == DetectedCandidateKind::VisionRegion);
    applyDetectedCandidates(result.candidates, /*animate=*/false, hwnd);
    if (m_renderer) m_renderer->invalidate();
}

std::vector<RECT> CaptureInput::detectWindowHierarchy(POINT cursorPos) {
    auto candidates = m_elementDetector.querySync(cursorPos, nullptr);
    std::vector<RECT> rects;
    std::vector<std::wstring> descriptions;
    std::vector<float> radii;
    rects.reserve(candidates.size());
    descriptions.reserve(candidates.size());
    radii.reserve(candidates.size());
    for (const auto& cand : candidates) {
        rects.push_back(cand.rect);
        descriptions.push_back(cand.description);
        radii.push_back(cand.cornerRadius);
    }
    if (m_state) {
        m_state->detectedWindowHierarchyDescriptions = std::move(descriptions);
        m_state->detectedWindowHierarchyRadii = std::move(radii);
        if (!m_state->detectedWindowHierarchyRadii.empty()) {
            m_state->detectedWindowCornerRadius = m_state->detectedWindowHierarchyRadii.front();
        }
    }
    return rects;
}

RECT CaptureInput::detectWindowUnderCursor(POINT cursorPos) {
    auto list = detectWindowHierarchy(cursorPos);
    if (!list.empty()) return list.front();
    return {};
}

D2D1_RECT_F CaptureInput::currentSelectionRect() const {
    float x1 = static_cast<float>(std::min(m_state->dragStart.x, m_state->dragEnd.x));
    float y1 = static_cast<float>(std::min(m_state->dragStart.y, m_state->dragEnd.y));
    float x2 = static_cast<float>(std::max(m_state->dragStart.x, m_state->dragEnd.x));
    float y2 = static_cast<float>(std::max(m_state->dragStart.y, m_state->dragEnd.y));
    return D2D1::RectF(x1, y1, x2, y2);
}

LRESULT CaptureInput::handleMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (!this || !m_state || !m_renderer) {
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    // 当截图会话已结束处于 Idle 态时，严格拦截所有残留排队输入消息，
    // 防止窗口隐藏/销毁过渡期排队的鼠标移动或点击重新进入选区态并残留在屏幕上弹出快捷键 HUD。
    if (m_state->state.load() == OverlayState::Idle) {
        if (msg == WM_TIMER) {
            if (wParam == RENDER_TIMER_ID) {
                KillTimer(hwnd, RENDER_TIMER_ID);
                return 0;
            }
            if (wParam == COARSE_DETECT_DEFER_TIMER_ID) {
                cancelPendingCoarseDetection(hwnd);
                return 0;
            }
            if (wParam == DETECT_EXPANSION_DWELL_TIMER_ID) {
                cancelPendingExpansionDwell(hwnd);
                return 0;
            }
            if (wParam == DETECT_FAST_SWEEP_SETTLE_TIMER_ID) { cancelPendingFastSweepProbe(hwnd); return 0; }
            if (wParam == DETECT_HOVER_DEBOUNCE_TIMER_ID) { cancelPendingHoverDebounce(hwnd); return 0; }
        }
        switch (msg) {
            case WM_SETCURSOR:
            case WM_MOUSEMOVE:
            case WM_LBUTTONDOWN:
            case WM_LBUTTONUP:
            case WM_LBUTTONDBLCLK:
            case WM_MBUTTONDOWN:
            case WM_MBUTTONUP:
            case WM_XBUTTONDOWN:
            case WM_XBUTTONUP:
            case WM_RBUTTONDOWN:
            case WM_RBUTTONUP:
            case WM_MOUSEWHEEL:
            case WM_KEYDOWN:
            case WM_KEYUP:
            case WM_SYSKEYDOWN:
            case WM_SYSKEYUP:
            case WM_CHAR:
            case WM_IME_STARTCOMPOSITION:
            case WM_IME_COMPOSITION:
            case WM_IME_ENDCOMPOSITION:
            case WM_CAPTURE_ELEMENT_REFINED:
                return 0;
            default:
                break;
        }
    }

    // 窗口过程兜底：渲染/标注路径含 OpenCV 分配、std::format 等可抛操作，异常绝不能逃逸到
    // Win32 派发层（否则 std::terminate 崩溃）。
    try {
    // 非文字输入态下拦截孤立 IME 浮窗并剥离 WM_IME_SETCONTEXT 视觉标志；切焦时幂等重申窗口级 IME 绑定态
    if (msg == WM_SETFOCUS || msg == WM_ACTIVATE) {
        syncImeState(hwnd, true);
    }
    const bool allowTextInput = isTextInputActive();
    LRESULT imeResult = 0;
    if (tools3000::core::WindowImeGuard::filterNonTextImeMessage(
            hwnd, msg, wParam, lParam, allowTextInput, imeResult)) {
        return imeResult;
    }

    // 任一交互消息返回前自动按最新 isTextInputActive() 幂等同步 IME，杜绝状态漂移漏关
    struct ScopedImeSync {
        CaptureInput* input;
        HWND hwnd;
        ~ScopedImeSync() noexcept {
            if (input && hwnd) {
                input->syncImeState(hwnd, false);
            }
        }
    };
    const bool trackImeTransition =
        (msg == WM_LBUTTONDOWN || msg == WM_LBUTTONUP || msg == WM_LBUTTONDBLCLK ||
         msg == WM_RBUTTONUP || msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN ||
         msg == WM_CHAR || msg == WM_IME_COMPOSITION || msg == WM_IME_ENDCOMPOSITION);
    ScopedImeSync imeSyncGuard{trackImeTransition ? this : nullptr, hwnd};
    if (m_state->collage.active() && handleCollageMessage(hwnd, msg, wParam, lParam))
        return msg == WM_SETCURSOR ? TRUE : 0;
    handleCollageKeyTransition(msg, wParam);

    switch (msg) {
        case WM_CAPTURE_ELEMENT_REFINED:
            handleAsyncElementRefined(hwnd);
            return 0;
        case WM_CAPTURECHANGED:
        case WM_CANCELMODE: {
            if (msg == WM_CAPTURECHANGED && reinterpret_cast<HWND>(lParam) == hwnd) return 0;
            cancelToolbarButtonPress();
            const bool resetAnyDrag = resetCaptureTransientDragStatesOnCaptureLoss(*m_state);
            if (msg == WM_CANCELMODE && GetCapture() == hwnd) ReleaseCapture();
            if (resetAnyDrag && m_renderer) m_renderer->invalidate();
            return 0;
        }
        case WM_SETCURSOR:
        case WM_MBUTTONDOWN:
        case WM_MBUTTONUP:
        case WM_XBUTTONDOWN:
        case WM_XBUTTONUP:
        case WM_LBUTTONDOWN:
        case WM_LBUTTONUP:
        case WM_LBUTTONDBLCLK:
        case WM_RBUTTONUP:
            return handleMouseMessage(hwnd, msg, wParam, lParam);
        case WM_MOUSEMOVE: {
            const LRESULT moveRes = handleMouseMessage(hwnd, msg, wParam, lParam);
            const auto stNow = m_state->state.load();
            if (m_state->isMarkupToolActive &&
                m_state->currentTool == MarkupTool::Eraser &&
                (stNow == OverlayState::Selected || stNow == OverlayState::Marking)) {
                m_renderer->invalidate();
            }
            return moveRes;
        }
        case WM_RBUTTONDOWN: {
            const auto stNow = m_state->state.load();
            if (m_state->overlayMode() == OverlayMode::Screenshot &&
                (stNow == OverlayState::Selected || stNow == OverlayState::Marking)) {
                const POINT rpt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                if (isPointInsideRectF(rpt, m_state->primaryToolbarRect) ||
                    isPointInsideRectF(rpt, m_state->toolbarGripRect) ||
                    isPointInsideRectF(rpt, m_state->secondaryToolbarRect)) {
                    return 0;
                }
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        }
        case WM_IME_STARTCOMPOSITION:
        case WM_IME_COMPOSITION:
        case WM_IME_CHAR:
        case WM_CHAR:
        case WM_MOUSEWHEEL:
        case WM_SYSKEYUP:
        case WM_KEYUP:
        case WM_SYSKEYDOWN:
        case WM_KEYDOWN:
        case WM_TIMER:
            return handleKeyAndWheelMessage(hwnd, msg, wParam, lParam);
        default:
            return DefWindowProcW(hwnd, msg, wParam, lParam);
    }
    } catch (const std::exception& e) {
        LOG_ERROR("CaptureOverlay 窗口过程异常: {}", e.what());
    } catch (...) {
        LOG_ERROR("CaptureOverlay 窗口过程未知异常");
    }

    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

void CaptureInput::syncDpiToCurrentSelectionMonitor(HWND hwnd, bool resetToolbarAnchor) {
    const POINT org = m_state->resolveLogicalOrigin(hwnd);
    const int vx = org.x, vy = org.y;
    RECT selScreen{
        (std::min)(m_state->dragStart.x, m_state->dragEnd.x) + vx,
        (std::min)(m_state->dragStart.y, m_state->dragEnd.y) + vy,
        (std::max)(m_state->dragStart.x, m_state->dragEnd.x) + vx,
        (std::max)(m_state->dragStart.y, m_state->dragEnd.y) + vy
    };
    if (selScreen.right <= selScreen.left) selScreen.right = selScreen.left + 1;
    if (selScreen.bottom <= selScreen.top) selScreen.bottom = selScreen.top + 1;
    if (HMONITOR selMon = MonitorFromRect(&selScreen, MONITOR_DEFAULTTONEAREST)) {
        m_lastDpiMonitor = selMon;
        const float newScale = tools3000::core::WinUtils::getUiScaleForMonitor(selMon);
        if (std::abs(newScale - m_state->dpiScale) >= 0.01f) {
            m_state->dpiScale = newScale;
            if (!m_renderer->updateDpiScale(newScale)) {
                LOG_WARN("截图覆盖层 DPI 文本资源更新失败: dpi={}", static_cast<UINT>(std::lround(newScale * 96.0f)));
            }
        }
    }
    if (resetToolbarAnchor) { m_state->hasLockedToolbarAnchor = false; m_state->toolbarLayoutValid = false; }
}

} // namespace tools3000::capture
