// ─────────────────────────────────────────────────────────────────────────────
// PinInputController.cpp — 贴图窗口键盘快捷键策略分发与几何变换中枢实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinInputController.h"
#include <opencv2/core.hpp>
#include <algorithm>
#include <cmath>
#include <utility>

namespace tools3000::capture {

using namespace PinInteractionConstants;

D2D1_POINT_2F PinResizeDrag::anchorFraction() const noexcept {
    return {(1 - direction.x) * 0.5f, (1 - direction.y) * 0.5f};
}

LPCWSTR PinResizeDrag::cursorId() const noexcept {
    if (direction.y == 0) return IDC_SIZEWE;
    if (direction.x == 0) return IDC_SIZENS;
    return direction.x == direction.y ? IDC_SIZENWSE : IDC_SIZENESW;
}

float PinResizeDrag::scaleAt(POINT screenPoint, SIZE imageSize) const noexcept {
    if (!active() || imageSize.cx <= 0 || imageSize.cy <= 0) return startScale;
    const double axisX = static_cast<double>(imageSize.cx) * direction.x;
    const double axisY = static_cast<double>(imageSize.cy) * direction.y;
    const double dx = static_cast<double>(screenPoint.x) - pressScreen.x;
    const double dy = static_cast<double>(screenPoint.y) - pressScreen.y;
    // Project corner motion onto the image diagonal. A side uses just its own axis.
    const double scale = startScale + (dx * axisX + dy * axisY) / (axisX * axisX + axisY * axisY);
    const double maxScale = (std::min)(static_cast<double>(kMaxPinScale),
        static_cast<double>(kMaxPinWindowDimension) / (std::max)(imageSize.cx, imageSize.cy));
    return static_cast<float>(std::clamp(scale, (std::min)(static_cast<double>(kMinPinScale), maxScale), maxScale));
}

PinResizeDrag PinInputController::hitTestResize(const RECT& windowRect, POINT screenPoint,
                                                float dpiScale, float currentScale) noexcept {
    if (!PtInRect(&windowRect, screenPoint)) return {};
    const LONG width = windowRect.right - windowRect.left;
    const LONG height = windowRect.bottom - windowRect.top;
    PinResizeDrag drag;
    const float safeDpi = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    // 收紧边缘缩放热区至最大 5.0 DIP 且不超过对应边长的 1/5，
    // 防止单行文字等矮窄贴图上下大半区域被缩放热区吞噬导致选字误缩贴图。
    constexpr float gripWidthDip = 5.0f;
    const LONG grip = (std::max)(1L, std::lround(gripWidthDip * safeDpi));
    const auto edge = [grip](LONG offset, LONG extent) -> LONG {
        // Keep the center movable where space permits, and keep a grip even at one pixel.
        const LONG band = std::clamp(extent / 5, 1L, grip);
        if (offset < band) return -1;
        if (offset >= extent - band) return 1;
        return 0;
    };

    drag.direction = {edge(screenPoint.x - windowRect.left, width), edge(screenPoint.y - windowRect.top, height)};
    if (!drag.active()) return {};
    const auto anchor = drag.anchorFraction();
    drag.anchorScreen = {windowRect.left + std::lround(width * anchor.x),
                         windowRect.top + std::lround(height * anchor.y)};
    drag.pressScreen = screenPoint;
    drag.startScale = currentScale;
    return drag;
}

namespace {

struct SimpleKeyRule {
    WPARAM key;
    bool requireCtrl;
    bool forbidCtrl;
    bool requireShift;
    bool forbidShift;
    PinShortcutAction action;
};

constexpr SimpleKeyRule kActionTable[] = {
    {VK_ESCAPE, false, false, false, false, PinShortcutAction::EscapeOrClose},
    {'W',       true,  false, false, false, PinShortcutAction::ClosePin},
    {VK_DELETE, false, true,  false, true,  PinShortcutAction::ClosePin},
    {'E',       false, true,  false, false, PinShortcutAction::EditMarkup},
    {'I',       false, true,  false, false, PinShortcutAction::InvertColors},
    {'G',       false, true,  false, false, PinShortcutAction::ToggleGrayscale},
    {'M',       false, true,  false, false, PinShortcutAction::ToggleFold},
    {'T',       false, true,  false, true,  PinShortcutAction::ToggleClickThrough},
    {VK_F4,     false, true,  false, true,  PinShortcutAction::ToggleClickThrough},
    {'P',       false, true,  false, true,  PinShortcutAction::ToggleAlwaysOnTop},
    {'P',       true,  false, false, true,  PinShortcutAction::ToggleAlwaysOnTop},
    {'B',       false, true,  false, true,  PinShortcutAction::ToggleBorderlessPure},
    {'L',       false, true,  false, false, PinShortcutAction::RotateCounterClockwise90},
    {'1',       false, true,  false, true,  PinShortcutAction::RotateCounterClockwise90},
    {VK_NUMPAD1,false, true,  false, true,  PinShortcutAction::RotateCounterClockwise90},
    {'2',       false, true,  false, true,  PinShortcutAction::RotateClockwise90},
    {VK_NUMPAD2,false, true,  false, true,  PinShortcutAction::RotateClockwise90},
    {'3',       false, true,  false, true,  PinShortcutAction::FlipHorizontal},
    {VK_NUMPAD3,false, true,  false, true,  PinShortcutAction::FlipHorizontal},
    {'H',       false, true,  false, false, PinShortcutAction::FlipHorizontal},
    {'4',       false, true,  false, true,  PinShortcutAction::FlipVertical},
    {VK_NUMPAD4,false, true,  false, true,  PinShortcutAction::FlipVertical},
    {'V',       false, true,  false, false, PinShortcutAction::FlipVertical},
    {'V',       true,  false, false, true,  PinShortcutAction::PasteHistoryOrClipboard},
    {'A',       true,  false, false, true,  PinShortcutAction::SelectAllText},
    {'C',       true,  false, true,  false, PinShortcutAction::CopyAllText},
    {'C',       true,  false, false, true,  PinShortcutAction::CopySelectedOrImage},
    {'T',       true,  false, true,  false, PinShortcutAction::TranslateInPlace},
    {'T',       true,  false, false, true,  PinShortcutAction::ExtractText},
    {VK_TAB,    false, true,  false, true,  PinShortcutAction::ToggleTranslationOverlay},
    {'S',       true,  false, false, false, PinShortcutAction::SaveImage},
    {VK_OEM_PLUS,   false, false, false, false, PinShortcutAction::ZoomIn},
    {VK_ADD,        false, false, false, false, PinShortcutAction::ZoomIn},
    {'=',           false, false, false, false, PinShortcutAction::ZoomIn},
    {VK_OEM_MINUS,  false, false, false, false, PinShortcutAction::ZoomOut},
    {VK_SUBTRACT,   false, false, false, false, PinShortcutAction::ZoomOut},
    {'-',           false, false, false, false, PinShortcutAction::ZoomOut},
    {VK_OEM_4,      false, false, false, false, PinShortcutAction::AdjustOpacity},
    {VK_OEM_6,      false, false, false, false, PinShortcutAction::AdjustOpacity},
    {'0',           false, true,  false, false, PinShortcutAction::ResetScaleAndOpacity},
    {VK_NUMPAD0,    false, true,  false, false, PinShortcutAction::ResetScaleAndOpacity},
    {VK_OEM_COMMA,  false, true,  false, false, PinShortcutAction::HistoryPrev},
    {VK_OEM_PERIOD, false, true,  false, false, PinShortcutAction::HistoryNext},
};

} // namespace

PinShortcutDecision PinInputController::resolveKeyDown(WPARAM wParam,
                                                       bool ctrl,
                                                       bool shift,
                                                       bool alt,
                                                       bool hasActiveTextContext) noexcept {
    PinShortcutDecision decision;

    // 1. Ctrl/Alt + 左右方向键: 逆时针 / 顺时针旋转 90 度
    if ((ctrl || alt) && wParam == VK_LEFT) {
        decision.action = PinShortcutAction::RotateCounterClockwise90;
        decision.rotateDegrees = kRotateCounterClockwiseDeg;
        return decision;
    }
    if ((ctrl || alt) && wParam == VK_RIGHT) {
        decision.action = PinShortcutAction::RotateClockwise90;
        decision.rotateDegrees = kRotateClockwiseDeg;
        return decision;
    }
    if (alt && wParam == VK_F4) {
        decision.action = PinShortcutAction::ClosePin;
        return decision;
    }
    if (alt) {
        if (!ctrl) {
            if (wParam == VK_OEM_PLUS || wParam == VK_ADD || wParam == '=') {
                decision.action = PinShortcutAction::ZoomIn;
                decision.scaleFactor = 1.01f;
                decision.fineZoom = true;
                return decision;
            }
            if (wParam == VK_OEM_MINUS || wParam == VK_SUBTRACT || wParam == '-') {
                decision.action = PinShortcutAction::ZoomOut;
                decision.scaleFactor = 0.99f;
                decision.fineZoom = true;
                return decision;
            }
        }
        if (!ctrl && !shift) {
            if (wParam == '0' || wParam == VK_NUMPAD0) {
                decision.action = PinShortcutAction::ShowAllGroups;
                decision.groupIndex = -1;
                return decision;
            }
            if ((wParam >= '1' && wParam <= '9') || (wParam >= VK_NUMPAD1 && wParam <= VK_NUMPAD9)) {
                decision.action = PinShortcutAction::FilterByGroup;
                decision.groupIndex = (wParam >= VK_NUMPAD1 && wParam <= VK_NUMPAD9)
                    ? static_cast<int>(wParam - VK_NUMPAD0)
                    : static_cast<int>(wParam - '0');
                return decision;
            }
        }
        return decision;
    }

    // 1.2 贴图分组快捷键: Ctrl+1..9 归组/切换, Ctrl+0 移出分组, Ctrl+Shift+G 一键编组; Ctrl+Z/Y 撤销重做批注
    if (ctrl && !alt) {
        if (!shift && wParam == 'Z') {
            decision.action = PinShortcutAction::UndoPinMarkup;
            return decision;
        }
        if ((shift && wParam == 'Z') || (!shift && wParam == 'Y')) {
            decision.action = PinShortcutAction::RedoPinMarkup;
            return decision;
        }
        if (shift && wParam == 'G') {
            decision.action = PinShortcutAction::AutoGroupUngrouped;
            return decision;
        }
        if (!shift && (wParam == '0' || wParam == VK_NUMPAD0)) {
            decision.action = PinShortcutAction::RemoveFromGroup;
            decision.groupIndex = 0;
            return decision;
        }
        if (!shift && ((wParam >= '1' && wParam <= '9') || (wParam >= VK_NUMPAD1 && wParam <= VK_NUMPAD9))) {
            decision.action = PinShortcutAction::AssignOrToggleGroup;
            decision.groupIndex = (wParam >= VK_NUMPAD1 && wParam <= VK_NUMPAD9)
                ? static_cast<int>(wParam - VK_NUMPAD0)
                : static_cast<int>(wParam - '0');
            return decision;
        }
    }

    // 1.5 文字划选模式或已有选中文字块时：单键 H / W / U 直接对选中文字施加荧光笔 / 波浪线 / 直线，并保护选区免受 R / L 误触旋转破坏
    if (hasActiveTextContext) {
        if (!ctrl && !shift && !alt) {
            if (wParam == 'H') {
                decision.action = PinShortcutAction::AnnotateSelectedHighlight;
                return decision;
            }
            if (wParam == 'W') {
                decision.action = PinShortcutAction::AnnotateSelectedWavy;
                return decision;
            }
            if (wParam == 'U') {
                decision.action = PinShortcutAction::AnnotateSelectedUnderline;
                return decision;
            }
            if (wParam == 'B') {
                return decision;
            }
        }
        if (wParam == 'R' || (!ctrl && wParam == 'L')) {
            return decision;
        }
    }

    // 2. R / Shift+R / Ctrl+R / Ctrl+Shift+R: 顺时针 / 逆时针旋转 90 度
    if (wParam == 'R') {
        decision.action = shift ? PinShortcutAction::RotateCounterClockwise90
                                : PinShortcutAction::RotateClockwise90;
        decision.rotateDegrees = shift ? kRotateCounterClockwiseDeg : kRotateClockwiseDeg;
        return decision;
    }

    // 3. 5~9 / 小键盘 5~9: 快速设置不透明度 50%~90%
    if (!ctrl && !shift &&
        ((wParam >= '5' && wParam <= '9') || (wParam >= VK_NUMPAD5 && wParam <= VK_NUMPAD9))) {
        const int digit = (wParam >= VK_NUMPAD5 && wParam <= VK_NUMPAD9)
            ? static_cast<int>(wParam - VK_NUMPAD0)
            : static_cast<int>(wParam - '0');
        decision.action = PinShortcutAction::SetOpacity;
        decision.opacityValue = static_cast<float>(digit) / 10.0f;
        return decision;
    }

    // 4. 方向键 / WASD: 像素级精准微调位置 (Shift 加速 10px)
    if (!ctrl && (wParam == VK_LEFT || wParam == VK_RIGHT || wParam == VK_UP || wParam == VK_DOWN ||
                  wParam == 'W' || wParam == 'A' || wParam == 'S' || wParam == 'D')) {
        const int step = shift ? kNudgeStepFastPx : kNudgeStepNormalPx;
        decision.action = PinShortcutAction::Nudge;
        if (wParam == VK_LEFT || wParam == 'A') decision.nudgeDx = -step;
        else if (wParam == VK_RIGHT || wParam == 'D') decision.nudgeDx = step;
        else if (wParam == VK_UP || wParam == 'W') decision.nudgeDy = -step;
        else if (wParam == VK_DOWN || wParam == 'S') decision.nudgeDy = step;
        return decision;
    }

    // 5. 表驱动匹配通用规则
    for (const auto& rule : kActionTable) {
        if (rule.key != wParam) continue;
        if (rule.requireCtrl && !ctrl) continue;
        if (rule.forbidCtrl && ctrl) continue;
        if (rule.requireShift && !shift) continue;
        if (rule.forbidShift && shift) continue;

        decision.action = rule.action;
        if (rule.action == PinShortcutAction::RotateClockwise90) {
            decision.rotateDegrees = kRotateClockwiseDeg;
        } else if (rule.action == PinShortcutAction::RotateCounterClockwise90) {
            decision.rotateDegrees = kRotateCounterClockwiseDeg;
        } else if (rule.action == PinShortcutAction::ZoomIn) {
            decision.scaleFactor = kZoomInFactor;
        } else if (rule.action == PinShortcutAction::ZoomOut) {
            decision.scaleFactor = kZoomOutFactor;
        } else if (rule.action == PinShortcutAction::AdjustOpacity) {
            decision.opacityDelta = (wParam == VK_OEM_4) ? -kOpacityStep : kOpacityStep;
        }
        return decision;
    }

    return decision;
}

int PinInputController::normalizeRightAngleDegrees(int angleDeg) noexcept {
    const int norm = ((angleDeg % kFullCircleDeg) + kFullCircleDeg) % kFullCircleDeg;
    if (norm == kRotateClockwiseDeg || norm == kRotateHalfTurnDeg || norm == kRotateCounterClockwiseDeg) {
        return norm;
    }
    return 0;
}

bool PinInputController::applyRotation(cv::Mat& sourceImage,
                                       cv::Mat& colorBackup,
                                       int& origWidth,
                                       int& origHeight,
                                       int angleDeg) {
    if (sourceImage.empty()) return false;
    const int norm = normalizeRightAngleDegrees(angleDeg);
    if (norm == 0) return false;

    if (norm == kRotateClockwiseDeg) {
        cv::rotate(sourceImage, sourceImage, cv::ROTATE_90_CLOCKWISE);
        if (!colorBackup.empty()) {
            cv::rotate(colorBackup, colorBackup, cv::ROTATE_90_CLOCKWISE);
        }
        std::swap(origWidth, origHeight);
    } else if (norm == kRotateHalfTurnDeg) {
        cv::rotate(sourceImage, sourceImage, cv::ROTATE_180);
        if (!colorBackup.empty()) {
            cv::rotate(colorBackup, colorBackup, cv::ROTATE_180);
        }
    } else if (norm == kRotateCounterClockwiseDeg) {
        cv::rotate(sourceImage, sourceImage, cv::ROTATE_90_COUNTERCLOCKWISE);
        if (!colorBackup.empty()) {
            cv::rotate(colorBackup, colorBackup, cv::ROTATE_90_COUNTERCLOCKWISE);
        }
        std::swap(origWidth, origHeight);
    }
    return true;
}

bool PinInputController::applyFlip(cv::Mat& sourceImage,
                                   cv::Mat& colorBackup,
                                   bool horizontal) {
    if (sourceImage.empty()) return false;
    const int flipCode = horizontal ? 1 : 0;
    cv::flip(sourceImage, sourceImage, flipCode);
    if (!colorBackup.empty()) {
        cv::flip(colorBackup, colorBackup, flipCode);
    }
    return true;
}

RECT PinInputController::calculateRotatedWindowRect(const RECT& currentRect,
                                                    int newWidth,
                                                    int newHeight,
                                                    const RECT& workArea) noexcept {
    const int safeW = (std::max)(1, newWidth);
    const int safeH = (std::max)(1, newHeight);
    const int oldW = currentRect.right - currentRect.left;
    const int oldH = currentRect.bottom - currentRect.top;

    // 以当前贴图几何中心为锚点原地正交旋转
    int left = currentRect.left + (oldW - safeW) / 2;
    int top = currentRect.top + (oldH - safeH) / 2;

    if (workArea.right > workArea.left && workArea.bottom > workArea.top) {
        const int maxLeft = (std::max)(static_cast<int>(workArea.left), static_cast<int>(workArea.right) - safeW);
        const int maxTop = (std::max)(static_cast<int>(workArea.top), static_cast<int>(workArea.bottom) - safeH);
        left = std::clamp(left, static_cast<int>(workArea.left), maxLeft);
        top = std::clamp(top, static_cast<int>(workArea.top), maxTop);
    }

    return RECT{left, top, left + safeW, top + safeH};
}

PinHoverToolbarLayout PinInputController::computeHoverToolbarLayout(float windowWidth,
                                                                    float windowHeight,
                                                                    float dpiScale) noexcept {
    return computeHoverToolbarLayout(windowWidth, windowHeight, dpiScale, PinHoverToolbarOptions{});
}

PinHoverToolbarLayout PinInputController::computeHoverToolbarLayout(float windowWidth,
                                                                    float windowHeight,
                                                                    float dpiScale,
                                                                    const PinHoverToolbarOptions& options) noexcept {
    PinHoverToolbarLayout out{};
    const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    const float safeWinW = (std::max)(16.0f, windowWidth);
    const float safeWinH = (std::max)(16.0f, windowHeight);

    int visibleIndices[kHoverToolbarButtonCount]{};
    int visibleCount = 0;
    for (int i = 0; i < kHoverToolbarButtonCount; ++i) {
        if (i == 3 && !options.showAnnotate) continue;
        if (i == 4 && !options.showOcr) continue;
        if (i == 5 && !options.showTranslate) continue;
        visibleIndices[visibleCount++] = i;
    }
    if (visibleCount <= 0) {
        return out;
    }

    float btnW = 26.0f * safeScale;
    float btnH = 24.0f * safeScale;
    float btnPad = 4.0f * safeScale;
    float tbPadding = 8.0f * safeScale;
    if (safeWinW < 64.0f * safeScale || safeWinH < 48.0f * safeScale) {
        tbPadding = 2.0f * safeScale;
    }

    const float availW = (std::max)(12.0f, safeWinW - 2.0f * tbPadding);
    const float availH = (std::max)(12.0f, safeWinH - 2.0f * tbPadding);

    // 候选网格布局 (cols x rows): 优先单行 -> 双行 -> 三列 -> 单列
    const int halfCols = (visibleCount + 1) / 2;
    const int candidateCols[4] = {visibleCount, (std::max)(1, halfCols), (std::min)(3, visibleCount), 1};
    int chosenCols = visibleCount;
    int chosenRows = 1;

    for (int cols : candidateCols) {
        const int rows = (visibleCount + cols - 1) / cols;
        const float reqW = cols * btnW + (cols + 1) * btnPad;
        const float reqH = rows * btnH + (rows + 1) * btnPad;
        if (reqW <= availW && reqH <= availH) {
            chosenCols = cols;
            chosenRows = rows;
            break;
        }
        // 若宽度不够但高度充足（例如窄竖条贴图 40x400），继续尝试更少列数
        if (reqH <= availH) {
            chosenCols = cols;
            chosenRows = rows;
        }
    }

    const float rawW = chosenCols * btnW + (chosenCols + 1) * btnPad;
    const float rawH = chosenRows * btnH + (chosenRows + 1) * btnPad;

    // 若所选网格仍超出窄小窗口尺寸，则等比紧凑缩放按钮与间距，确保全部可见按钮 100% 落在贴图内部
    const float fitScaleW = (rawW > availW && rawW > 0.0f) ? (availW / rawW) : 1.0f;
    const float fitScaleH = (rawH > availH && rawH > 0.0f) ? (availH / rawH) : 1.0f;
    const float fitScale = (std::min)(fitScaleW, fitScaleH);
    if (fitScale < 1.0f) {
        btnW *= fitScale;
        btnH *= fitScale;
        btnPad *= fitScale;
    }

    const float tbWidth = chosenCols * btnW + (chosenCols + 1) * btnPad;
    const float tbHeight = (chosenRows == 1 && fitScale >= 1.0f)
        ? (32.0f * safeScale)
        : (chosenRows * btnH + (chosenRows + 1) * btnPad);

    float tx = safeWinW - tbWidth - tbPadding;
    if (tx < tbPadding) {
        tx = (std::max)(0.0f, (safeWinW - tbWidth) * 0.5f);
    }
    float ty = (std::min)(tbPadding, (std::max)(0.0f, (safeWinH - tbHeight) * 0.5f));

    out.toolbarRect = D2D1::RectF(tx, ty, tx + tbWidth, ty + tbHeight);
    out.columns = chosenCols;
    out.rows = chosenRows;

    const float rowPitch = (chosenRows == 1)
        ? 0.0f
        : (btnH + btnPad);
    const float firstRowY = (chosenRows == 1)
        ? (ty + (tbHeight - btnH) * 0.5f)
        : (ty + btnPad);

    for (int slot = 0; slot < visibleCount; ++slot) {
        const int btnIdx = visibleIndices[slot];
        const int r = slot / chosenCols;
        const int c = slot % chosenCols;
        const float bx = tx + btnPad + c * (btnW + btnPad);
        const float by = firstRowY + r * rowPitch;
        out.buttons[btnIdx] = D2D1::RectF(bx, by, bx + btnW, by + btnH);
    }

    return out;
}

D2D1_RECT_F PinInputController::computeTooltipRect(const D2D1_RECT_F& toolbarRect,
                                                   float anchorX,
                                                   float windowWidth,
                                                   float windowHeight,
                                                   float dpiScale) noexcept {
    const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    const float margin = 4.0f * safeScale;
    const float tipH = 22.0f * safeScale;
    const float tipY = toolbarRect.bottom + margin;

    if (windowWidth < 48.0f * safeScale || tipY + tipH + margin > windowHeight) {
        return D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);
    }

    const float tipW = (std::min)(220.0f * safeScale, (std::max)(40.0f * safeScale, windowWidth - 2.0f * margin));
    const float maxTipX = (std::max)(margin, windowWidth - tipW - margin);
    const float tipX = std::clamp(anchorX - tipW * 0.5f, margin, maxTipX);
    return D2D1::RectF(tipX, tipY, tipX + tipW, tipY + tipH);
}

bool PinInputController::shouldShowHoverToolbar(float windowWidth,
                                                float windowHeight,
                                                float dpiScale,
                                                bool isTextCard) noexcept {
    const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    if (windowWidth < kMinToolbarPinWidthDip * safeScale ||
        windowHeight < kMinToolbarPinHeightDip * safeScale) {
        return false;
    }
    if (isTextCard && windowHeight < kMinToolbarTextCardHeightDip * safeScale) {
        return false;
    }
    return true;
}

bool PinInputController::shouldAutoFocusOnHover(bool isWindowFocused,
                                                bool isClickThrough,
                                                bool isOverlayVisible,
                                                bool isTransientPopupOpen,
                                                bool isForegroundSameThread) noexcept {
    return !isWindowFocused && !isClickThrough && !isOverlayVisible && !isTransientPopupOpen &&
           isForegroundSameThread;
}

PinCursorKind PinInputController::resolveCursorKind(const PinLiveTextState& state) noexcept {
    if (state.isFolded || state.isDragging) {
        return PinCursorKind::MoveWindow;
    }
    if (state.hoverInteractiveButton) {
        return PinCursorKind::HandButton;
    }
    if (state.spaceHeld && !state.isSelectingText) {
        return PinCursorKind::MoveWindow;
    }
    if (state.altHeld || state.isSelectingText || (state.textSelectionMode && !state.ocrReady)) {
        return PinCursorKind::TextBeam;
    }
    if (state.isTextCard || state.dragFirstMode) {
        // 拖拽优先模式（F3 文本卡片或用户显式开启 /capture/pinInteractionMode="drag_first"）：
        // 常态全区随手即拖（零拖动死区）；仅按住 Alt 或显式切入选字态并悬停真实文字盒时显示 I-Beam 精准划词
        if (state.textSelectionMode && state.ocrReady && state.hitTextBlock) {
            return PinCursorKind::TextBeam;
        }
        return PinCursorKind::MoveWindow;
    }
    if ((state.liveTextEnabled || state.textSelectionMode) && state.ocrReady && state.hitTextBlock) {
        return PinCursorKind::TextBeam;
    }
    return PinCursorKind::MoveWindow;
}

PinLeftPressMode PinInputController::resolveLeftPressMode(const PinLiveTextState& state,
                                                          bool hitInteractiveButton) noexcept {
    if (!state.isFolded && hitInteractiveButton) {
        return PinLeftPressMode::PressInteractiveButton;
    }
    if (!state.isFolded) {
        if (state.spaceHeld) {
            return PinLeftPressMode::StartWindowDrag;
        }
        if (state.altHeld) {
            return PinLeftPressMode::StartLiveTextSelection;
        }
        if (state.isTextCard || state.dragFirstMode) {
            if (state.textSelectionMode && state.ocrReady && state.hitTextBlock) {
                return PinLeftPressMode::StartLiveTextSelection;
            }
            return PinLeftPressMode::StartWindowDrag;
        }
        if ((state.liveTextEnabled || state.textSelectionMode) && state.ocrReady && state.hitTextBlock) {
            return PinLeftPressMode::StartLiveTextSelection;
        }
    }
    return PinLeftPressMode::StartWindowDrag;
}

namespace {

bool rectsOverlapExpanded(const D2D1_RECT_F& a, const D2D1_RECT_F& b, float pad) noexcept {
    if (a.right <= a.left || a.bottom <= a.top || b.right <= b.left || b.bottom <= b.top) {
        return false;
    }
    const float safePad = (pad > 0.0f) ? pad : 0.0f;
    return (a.left - safePad) < b.right &&
           (a.right + safePad) > b.left &&
           (a.top - safePad) < b.bottom &&
           (a.bottom + safePad) > b.top;
}

} // namespace

bool PinInputController::doesRectOverlapAnyObstacle(const D2D1_RECT_F& candidate,
                                                    const std::vector<D2D1_RECT_F>& obstacles,
                                                    float paddingPx) noexcept {
    if (candidate.right <= candidate.left || candidate.bottom <= candidate.top) {
        return false;
    }
    for (const auto& obs : obstacles) {
        if (rectsOverlapExpanded(candidate, obs, paddingPx)) {
            return true;
        }
    }
    return false;
}

PinTranslatePillLayout PinInputController::computeTranslateStatusPillPlacement(
    float windowWidth,
    float windowHeight,
    float pillWidth,
    float pillHeight,
    float dpiScale,
    bool isHoveringOrTransient,
    const std::vector<D2D1_RECT_F>& translatedTextRects,
    const D2D1_RECT_F& toolbarRect,
    const D2D1_RECT_F& groupBadgeRect) noexcept {
    PinTranslatePillLayout result{};
    if (!isHoveringOrTransient) {
        return result;
    }

    const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    if (windowWidth < 110.0f * safeScale || windowHeight < 64.0f * safeScale ||
        pillWidth <= 0.0f || pillHeight <= 0.0f) {
        return result;
    }

    const float sideMargin = 8.0f * safeScale;
    const float bottomMargin = 6.0f * safeScale;
    const float topMargin = 8.0f * safeScale;
    const float textPad = PinInteractionConstants::kTranslatePillTextPaddingDip * safeScale;
    const float chromePad = 4.0f * safeScale;

    if (pillWidth + 2.0f * sideMargin > windowWidth || pillHeight + topMargin + bottomMargin > windowHeight) {
        return result;
    }

    struct CandidateSlot {
        PinTranslatePillSlot slot;
        D2D1_RECT_F rect;
    };

    const float bottomTop = windowHeight - pillHeight - bottomMargin;
    const float centerLeft = (windowWidth - pillWidth) * 0.5f;
    const float rightLeft = windowWidth - pillWidth - sideMargin;

    const CandidateSlot candidates[] = {
        {PinTranslatePillSlot::BottomCenter,
         D2D1::RectF(centerLeft, bottomTop, centerLeft + pillWidth, bottomTop + pillHeight)},
        {PinTranslatePillSlot::BottomRight,
         D2D1::RectF(rightLeft, bottomTop, rightLeft + pillWidth, bottomTop + pillHeight)},
        {PinTranslatePillSlot::BottomLeft,
         D2D1::RectF(sideMargin, bottomTop, sideMargin + pillWidth, bottomTop + pillHeight)},
        {PinTranslatePillSlot::TopLeft,
         D2D1::RectF(sideMargin, topMargin, sideMargin + pillWidth, topMargin + pillHeight)},
    };

    bool sawTextOverlap = false;
    for (const auto& c : candidates) {
        if (c.rect.left < 2.0f || c.rect.top < 2.0f ||
            c.rect.right > windowWidth - 2.0f || c.rect.bottom > windowHeight - 2.0f) {
            continue;
        }
        if (rectsOverlapExpanded(c.rect, toolbarRect, chromePad) ||
            rectsOverlapExpanded(c.rect, groupBadgeRect, chromePad)) {
            continue;
        }
        if (doesRectOverlapAnyObstacle(c.rect, translatedTextRects, textPad)) {
            sawTextOverlap = true;
            continue;
        }
        result.slot = c.slot;
        result.rect = c.rect;
        result.overlapsText = false;
        return result;
    }

    result.slot = PinTranslatePillSlot::Hidden;
    result.rect = D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);
    result.overlapsText = sawTextOverlap;
    return result;
}

} // namespace tools3000::capture
