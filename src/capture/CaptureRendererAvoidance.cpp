// ─────────────────────────────────────────────────────────────────────────────
// CaptureRendererAvoidance.cpp — 快捷键 HUD 分级避让障碍采集、智能对齐参考线与引导底座渲染
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureRendererInternal.h"
#include "capture/CaptureFirstRunGuide.h"
#include "capture/CaptureHudPalette.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/FloatingGlassBar.h"
#include "capture/HudAvoidanceEngine.h"
#include "capture/ShortcutHintOverlay.h"
#include "core/i18n/UiI18n.h"
#include <d2d1_1.h>
#include <algorithm>
#include <cmath>
#include <vector>

using namespace Microsoft::WRL;

namespace tools3000::capture {

using namespace renderer_detail;

namespace {

constexpr float kShortcutCursorAvoidPadDip = 72.0f;
constexpr float kDynamicMagnifierAvoidPadDip = 14.0f;

/// 单一事实源：按 Hard（活跃交互浮层/光标安全区）与 Soft（选区本体）两级收集全部快捷键 HUD 避让障碍物
std::vector<ShortcutAvoidObstacle> collectShortcutHintAvoidObstacles(
    const CaptureState& state, int originX, int originY, float scale) {
    auto toScreenRect = [originX, originY](const D2D1_RECT_F& r) noexcept -> RECT {
        return RECT{
            static_cast<LONG>(std::lround(r.left)) + originX,
            static_cast<LONG>(std::lround(r.top)) + originY,
            static_cast<LONG>(std::lround(r.right)) + originX,
            static_cast<LONG>(std::lround(r.bottom)) + originY
        };
    };

    std::vector<ShortcutAvoidObstacle> obstacles;
    obstacles.reserve(20);

    auto pushObstacle = [&](const D2D1_RECT_F& r, ShortcutAvoidPriority priority) {
        if (r.right > r.left && r.bottom > r.top) {
            obstacles.push_back(ShortcutAvoidObstacle{toScreenRect(r), priority});
        }
    };

    // 1. 鼠标光标安全避让区（Hard：靠近左下角快捷键卡片时提前 72px*scale 主动预判避让）
    if (state.currentCursor.x >= 0 && state.currentCursor.y >= 0) {
        const LONG curScreenX = state.currentCursor.x + originX;
        const LONG curScreenY = state.currentCursor.y + originY;
        const LONG cursorPad = static_cast<LONG>(std::lround(kShortcutCursorAvoidPadDip * scale));
        obstacles.push_back(ShortcutAvoidObstacle{
            RECT{
                curScreenX - cursorPad,
                curScreenY - cursorPad,
                curScreenX + cursorPad,
                curScreenY + cursorPad
            },
            ShortcutAvoidPriority::Hard
        });
    }

    const auto overlayState = state.state.load();
    const bool hasLockedSelection =
        (overlayState == OverlayState::Selected || overlayState == OverlayState::Marking);
    const bool isSelectingIdle =
        (overlayState == OverlayState::Selecting && !state.dragging);

    // 2. 像素取色放大镜（Selection Loupe）与动态放大镜（Dynamic Magnifier）（Hard）
    pushObstacle(state.loupeHudRect, ShortcutAvoidPriority::Hard);
    if (hasLockedSelection && state.isMarkupToolActive &&
        state.currentTool == MarkupTool::Magnifier &&
        !state.isMarking && !state.isManipulating) {
        const float magR = (static_cast<float>(state.dynamicMagnifierRadius) + kDynamicMagnifierAvoidPadDip) * scale;
        const float curFx = static_cast<float>(state.currentCursor.x);
        const float curFy = static_cast<float>(state.currentCursor.y);
        pushObstacle(D2D1::RectF(curFx - magR, curFy - magR, curFx + magR, curFy + magR),
                     ShortcutAvoidPriority::Hard);
    }

    // 3. 尺寸胶囊、尺寸菜单、层级提示胶囊、二维码胶囊与二维码结果弹窗（Hard）
    pushObstacle(state.sizeHudRect, ShortcutAvoidPriority::Hard);
    if (hasLockedSelection && state.isSizeMenuOpen) {
        pushObstacle(state.sizeMenuRect, ShortcutAvoidPriority::Hard);
    }
    if (hasLockedSelection && state.aspectRatioPopup.visible) {
        pushObstacle(state.aspectRatioPopup.panelRect, ShortcutAvoidPriority::Hard);
    }
    pushObstacle(state.hierarchyBadgeRect, ShortcutAvoidPriority::Hard);
    if (!state.detectedQrText.empty() && !state.qrResultPopup.visible) {
        pushObstacle(state.qrChipRect, ShortcutAvoidPriority::Hard);
    }
    if (state.qrResultPopup.visible) {
        pushObstacle(state.qrResultPopup.panelRect, ShortcutAvoidPriority::Hard);
    }

    // 4. 预选悬停态顶部交互栏：录屏模式底座舱与首次截图引导胶囊（Hard）
    if (isSelectingIdle) {
        if (state.mode == OverlayMode::RecordRegion) {
            pushObstacle(state.recordModeDock.dockRect, ShortcutAvoidPriority::Hard);
        }
        if (state.mode == OverlayMode::Screenshot && state.firstRunGuide.activeInSession) {
            pushObstacle(state.firstRunGuide.panelRect, ShortcutAvoidPriority::Hard);
        }
    }

    // 5. 历史回溯顶部控制条（Hard）
    if (hasLockedSelection && state.historyMode) {
        pushObstacle(state.historyRecall.panelRect, ShortcutAvoidPriority::Hard);
    }

    // 6. 主/副/侧工具栏与全部展开交互弹窗（含样式微面板 stylePopover、自定义浮卡 toolbarCustomizer、
    //    滑块弹窗 sliderPopup、子菜单 openSubmenu）（Hard）
    if (hasLockedSelection) {
        pushObstacle(state.primaryToolbarRect, ShortcutAvoidPriority::Hard);
        if (state.toolbarCustomizer.visible) {
            pushObstacle(state.toolbarCustomizer.panelRect, ShortcutAvoidPriority::Hard);
        } else {
            if (!state.secondaryToolbarButtons.empty()) {
                pushObstacle(state.secondaryToolbarRect, ShortcutAvoidPriority::Hard);
            }
            if (!state.selectionSideButtons.empty()) {
                pushObstacle(state.selectionSideRect, ShortcutAvoidPriority::Hard);
            }
            if (state.openSubmenu != SubmenuType::None) {
                pushObstacle(state.openSubmenuRect, ShortcutAvoidPriority::Hard);
            }
            if (state.sliderPopup.type != SliderPopupType::None) {
                pushObstacle(state.sliderPopup.popupRect, ShortcutAvoidPriority::Hard);
            }
            if (state.stylePopover.type != StylePopoverType::None) {
                pushObstacle(state.stylePopover.popupRect, ShortcutAvoidPriority::Hard);
            }
        }
    }

    // 7. 多态微晶下拉菜单及其级联子菜单（覆盖工具栏下拉菜单与录屏预选态窗口/显示器选择器）（Hard）
    const bool allowDropdown =
        (hasLockedSelection && !state.toolbarCustomizer.visible) ||
        (isSelectingIdle && state.mode == OverlayMode::RecordRegion);
    if (allowDropdown && state.dropdownMenu.type != DropdownType::None) {
        if (state.dropdownMenu.menuRect.right > state.dropdownMenu.menuRect.left &&
            state.dropdownMenu.menuRect.bottom > state.dropdownMenu.menuRect.top) {
            pushObstacle(state.dropdownMenu.menuRect, ShortcutAvoidPriority::Hard);
        } else if (!state.dropdownMenu.items.empty()) {
            D2D1_RECT_F dmRect{};
            bool hasValidItem = false;
            for (const auto& item : state.dropdownMenu.items) {
                if (item.rect.right <= item.rect.left || item.rect.bottom <= item.rect.top) continue;
                if (!hasValidItem) {
                    dmRect = item.rect;
                    hasValidItem = true;
                } else {
                    dmRect.left = (std::min)(dmRect.left, item.rect.left);
                    dmRect.top = (std::min)(dmRect.top, item.rect.top);
                    dmRect.right = (std::max)(dmRect.right, item.rect.right);
                    dmRect.bottom = (std::max)(dmRect.bottom, item.rect.bottom);
                }
            }
            if (hasValidItem) {
                pushObstacle(dmRect, ShortcutAvoidPriority::Hard);
            }
        }
        pushObstacle(state.dropdownMenu.childMenuRect, ShortcutAvoidPriority::Hard);
    }

    // 8. 长图模式顶栏与右侧 Minimap 归属 Hard；普通模式选区本体归属 Soft（必要时让步给 Hard 交互弹窗）
    if (state.isLongImageMode()) {
        pushObstacle(state.longCanvas.topHeaderRect, ShortcutAvoidPriority::Hard);
        pushObstacle(state.longCanvas.minimapPanelRect, ShortcutAvoidPriority::Hard);
    } else if (hasLockedSelection || state.dragging) {
        const float x1 = static_cast<float>((std::min)(state.dragStart.x, state.dragEnd.x));
        const float y1 = static_cast<float>((std::min)(state.dragStart.y, state.dragEnd.y));
        const float x2 = static_cast<float>((std::max)(state.dragStart.x, state.dragEnd.x));
        const float y2 = static_cast<float>((std::max)(state.dragStart.y, state.dragEnd.y));
        pushObstacle(D2D1::RectF(x1, y1, x2, y2), ShortcutAvoidPriority::Soft);
    }

    return obstacles;
}

} // namespace

void CaptureRenderer::updateShortcutHintAvoidance(const CaptureState& state) {
    if (!ShortcutHintOverlay::instance().isVisible() || !m_renderTarget) return;
    // 自由拉框拖拽期间提示窗处于隐藏态，无需在热路径计算或跨窗同步避让
    if (state.dragging) return;

    // 连续拖拽标注框/选区/圆角/工具栏期间对第二分层窗避让同步做 60ms 节流，
    // 杜绝每帧鼠标微移触发 SetWindowPos / UpdateLayeredWindow 拖慢 60~240Hz 拖拽跟手度 (#506/#513/#514)
    const bool isContinuousDrag =
        state.isManipulating || state.isAdjustingSelection || state.isMarking ||
        state.isAdjustingCornerRadius || state.isDraggingToolbar;
    int64_t nowQpc = 0;
    if (isContinuousDrag) {
        LARGE_INTEGER li{};
        QueryPerformanceCounter(&li);
        nowQpc = li.QuadPart;
        if (m_lastShortcutAvoidQpc > 0 && nowQpc > m_lastShortcutAvoidQpc) {
            static const double kInvFreqMs = []() noexcept {
                LARGE_INTEGER freq{};
                QueryPerformanceFrequency(&freq);
                return (freq.QuadPart > 0) ? (1000.0 / static_cast<double>(freq.QuadPart)) : 0.0;
            }();
            const double elapsedMs = static_cast<double>(nowQpc - m_lastShortcutAvoidQpc) * kInvFreqMs;
            if (elapsedMs < 60.0) {
                return;
            }
        }
    }

    const POINT org = state.resolveLogicalOrigin(m_hwnd);
    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    const auto obstacles = collectShortcutHintAvoidObstacles(state, org.x, org.y, scale);
    std::vector<RECT> obstacleRects;
    obstacleRects.reserve(obstacles.size());
    for (const auto& obs : obstacles) {
        obstacleRects.push_back(obs.rect);
    }
    if (m_hasLastShortcutAvoidRects &&
        !multi_monitor_policy::hasMaterialAvoidanceChange(m_lastShortcutAvoidRects, obstacleRects, 2)) {
        return;
    }
    m_lastShortcutAvoidRects = std::move(obstacleRects);
    m_hasLastShortcutAvoidRects = true;
    if (nowQpc == 0) {
        LARGE_INTEGER li{};
        QueryPerformanceCounter(&li);
        nowQpc = li.QuadPart;
    }
    m_lastShortcutAvoidQpc = nowQpc;
    ShortcutHintOverlay::instance().updateAvoidance(obstacles);
}

void CaptureRenderer::drawSmartAlignmentGuides(const D2D1_RECT_F& selRect, CaptureState& state) {
    if (!m_renderTarget) return;
    auto size = logicalCanvasSize();
    float scale = (state.dpiScale > 0) ? state.dpiScale : 1.0f;

    ComPtr<ID2D1SolidColorBrush> guideBrush;
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSmartAlignmentGuide, guideBrush.GetAddressOf());
    if (!guideBrush) return;

    float cx = (selRect.left + selRect.right) * 0.5f;
    float cy = (selRect.top + selRect.bottom) * 0.5f;
    D2D1_RECT_F monRect{}, workRect{};
    resolveMonitorBoundsInCanvas(cx, cy, size, monRect, workRect);
    const D2D1_RECT_F guideBounds =
        (workRect.right > workRect.left && workRect.bottom > workRect.top) ? workRect : monRect;
    float midScreenX = (guideBounds.left + guideBounds.right) * 0.5f;
    float midScreenY = (guideBounds.top + guideBounds.bottom) * 0.5f;

    // 1. 水平中线对齐 (当前物理显示器工作区 50% Y)
    if (std::abs(cy - midScreenY) < 4.0f * scale) {
        float seg = 6.0f * scale, sp = 4.0f * scale;
        for (float x = guideBounds.left; x < guideBounds.right; x += seg + sp) {
            m_renderTarget->DrawLine(
                D2D1::Point2F(x, midScreenY),
                D2D1::Point2F((std::min)(guideBounds.right, x + seg), midScreenY),
                guideBrush.Get(), 1.0f * scale);
        }
    }

    // 2. 垂直中线对齐 (当前物理显示器工作区 50% X)
    if (std::abs(cx - midScreenX) < 4.0f * scale) {
        float seg = 6.0f * scale, sp = 4.0f * scale;
        for (float y = guideBounds.top; y < guideBounds.bottom; y += seg + sp) {
            m_renderTarget->DrawLine(
                D2D1::Point2F(midScreenX, y),
                D2D1::Point2F(midScreenX, (std::min)(guideBounds.bottom, y + seg)),
                guideBrush.Get(), 1.0f * scale);
        }
    }
}

void CaptureRenderer::drawRecordModeDock(CaptureState& state) {
    state.recordModeDock.dockRect = {};
    state.recordModeDock.btnRegionRect = {};
    state.recordModeDock.btnWindowRect = {};
    state.recordModeDock.btnFullscreenRect = {};

    if (!m_renderTarget || !m_infoTextFormat || state.mode != OverlayMode::RecordRegion || state.dragging) {
        return;
    }

    const auto size = logicalCanvasSize();
    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    D2D1_RECT_F monRect{}, workRect{};
    resolveMonitorBoundsInCanvas(
        static_cast<float>(state.currentCursor.x),
        static_cast<float>(state.currentCursor.y),
        size, monRect, workRect);
    const D2D1_RECT_F hostRect = (workRect.right - workRect.left > 240.0f * scale) ? workRect : monRect;

    const bool zh = tools3000::core::isUiLanguageChinese();
    const bool multiMon = state.recordSetup.cachedMonitors.size() > 1;
    const std::wstring lblRegion = tools3000::core::trWCstrFor(zh, L"选区域", L"Region");
    const std::wstring lblWindow = tools3000::core::trWCstrFor(zh, L"选窗口", L"Window");
    const std::wstring lblFull = tools3000::core::trWCstrFor(zh, L"选全屏", L"Fullscreen");

    const float padX = 12.0f * scale;
    const float iconSpan = 16.0f * scale;
    const float iconGap = 6.0f * scale;
    const float chevronSpan = 10.0f * scale;
    const float segGap = 4.0f * scale;
    const float dockPad = 5.0f * scale;
    const float segH = 32.0f * scale;
    const float dockH = segH + dockPad * 2.0f;

    auto calcBtnW = [&](const std::wstring& lbl, bool hasChev) -> float {
        const float tw = measureText(lbl, m_infoTextFormat.Get()).width;
        return std::ceil(padX * 2.0f + iconSpan + iconGap + tw + (hasChev ? chevronSpan : 0.0f));
    };
    const float wRegion = (std::max)(82.0f * scale, calcBtnW(lblRegion, false));
    const float wWindow = (std::max)(92.0f * scale, calcBtnW(lblWindow, true));
    const float wFull = (std::max)(86.0f * scale, calcBtnW(lblFull, multiMon));

    const float dockW = dockPad * 2.0f + wRegion + wWindow + wFull + segGap * 2.0f;
    const float dockLeft = std::clamp(
        hostRect.left + (hostRect.right - hostRect.left - dockW) * 0.5f,
        hostRect.left + 12.0f * scale,
        (std::max)(hostRect.left + 12.0f * scale, hostRect.right - dockW - 12.0f * scale));
    const float dockTop = hostRect.top + 18.0f * scale;

    const D2D1_RECT_F dockRect = D2D1::RectF(dockLeft, dockTop, dockLeft + dockW, dockTop + dockH);
    const float segTop = dockTop + dockPad;
    const float segBot = segTop + segH;
    const float x0 = dockLeft + dockPad;
    const float x1 = x0 + wRegion + segGap;
    const float x2 = x1 + wWindow + segGap;

    state.recordModeDock.dockRect = dockRect;
    state.recordModeDock.btnRegionRect = D2D1::RectF(x0, segTop, x0 + wRegion, segBot);
    state.recordModeDock.btnWindowRect = D2D1::RectF(x1, segTop, x1 + wWindow, segBot);
    state.recordModeDock.btnFullscreenRect = D2D1::RectF(x2, segTop, x2 + wFull, segBot);

    const float dockR = 12.0f * scale;
    const float segR = 8.5f * scale;

    // 柔和外阴影 + 微晶毛玻璃底座
    ComPtr<ID2D1SolidColorBrush> shadowBrush, bgBrush, borderBrush, activeBg, hoverBg, textNorm, textActive, iconMuted;
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.02f, 0.04f, 0.09f, 0.34f), shadowBrush.GetAddressOf());
    const bool isDark = m_cachedHudDark;
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(0.09f, 0.11f, 0.16f, 0.92f) : D2D1::ColorF(0.99f, 0.99f, 1.0f, 0.94f),
        bgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f) : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.14f),
        borderBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.23f, 0.51f, 0.96f, 0.96f), activeBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f) : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.07f),
        hoverBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(0.91f, 0.94f, 0.98f, 0.95f) : D2D1::ColorF(0.09f, 0.13f, 0.21f, 0.95f),
        textNorm.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f), textActive.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(0.75f, 0.81f, 0.90f, 0.90f) : D2D1::ColorF(0.28f, 0.34f, 0.44f, 0.90f),
        iconMuted.GetAddressOf());

    if (shadowBrush) {
        D2D1_RECT_F sh = dockRect;
        sh.left -= 2.0f * scale;
        sh.right += 2.0f * scale;
        sh.top += 3.0f * scale;
        sh.bottom += 6.0f * scale;
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(sh, dockR + 2.0f * scale, dockR + 2.0f * scale), shadowBrush.Get());
    }
    if (bgBrush) {
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(dockRect, dockR, dockR), bgBrush.Get());
    }
    if (borderBrush) {
        m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(dockRect, dockR, dockR), borderBrush.Get(), 1.0f * scale);
    }

    auto drawSeg = [&](int idx, const D2D1_RECT_F& r, const std::wstring& lbl, bool active, bool hasChev) {
        const bool hovered = (state.recordModeDock.hoveredIndex == idx);
        if (active && activeBg) {
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(r, segR, segR), activeBg.Get());
        } else if (hovered && hoverBg) {
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(r, segR, segR), hoverBg.Get());
        }

        ID2D1Brush* fg = active ? static_cast<ID2D1Brush*>(textActive.Get()) : static_cast<ID2D1Brush*>(textNorm.Get());
        ID2D1Brush* ic = active ? static_cast<ID2D1Brush*>(textActive.Get()) : static_cast<ID2D1Brush*>(iconMuted.Get());
        const float cy = (r.top + r.bottom) * 0.5f;
        const float ix = r.left + padX;
        const float isz = 13.0f * scale;
        const float itop = cy - isz * 0.5f;
        const float sw = 1.5f * scale;

        if (ic) {
            if (idx == 0) {
                // 选区域：四角取景虚框图标
                const float c = 3.5f * scale;
                const float xL = ix, xR = ix + isz, yT = itop, yB = itop + isz;
                m_renderTarget->DrawLine({xL, yT + c}, {xL, yT}, ic, sw);
                m_renderTarget->DrawLine({xL, yT}, {xL + c, yT}, ic, sw);
                m_renderTarget->DrawLine({xR - c, yT}, {xR, yT}, ic, sw);
                m_renderTarget->DrawLine({xR, yT}, {xR, yT + c}, ic, sw);
                m_renderTarget->DrawLine({xL, yB - c}, {xL, yB}, ic, sw);
                m_renderTarget->DrawLine({xL, yB}, {xL + c, yB}, ic, sw);
                m_renderTarget->DrawLine({xR - c, yB}, {xR, yB}, ic, sw);
                m_renderTarget->DrawLine({xR, yB}, {xR, yB - c}, ic, sw);
            } else if (idx == 1) {
                // 选窗口：带顶栏的应用窗口图标
                const D2D1_RECT_F wr = D2D1::RectF(ix, itop + 1.0f * scale, ix + isz, itop + isz - 1.0f * scale);
                m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(wr, 2.2f * scale, 2.2f * scale), ic, sw);
                const float barY = wr.top + 3.8f * scale;
                m_renderTarget->DrawLine({wr.left, barY}, {wr.right, barY}, ic, 1.2f * scale);
            } else {
                // 选全屏：完整显示器外框+底部支架图标
                const D2D1_RECT_F mr = D2D1::RectF(ix, itop + 0.5f * scale, ix + isz, itop + isz - 3.0f * scale);
                m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(mr, 1.8f * scale, 1.8f * scale), ic, sw);
                const float mx = (mr.left + mr.right) * 0.5f;
                m_renderTarget->DrawLine({mx, mr.bottom}, {mx, itop + isz}, ic, sw);
                m_renderTarget->DrawLine({mx - 3.5f * scale, itop + isz}, {mx + 3.5f * scale, itop + isz}, ic, sw);
            }
        }

        if (fg) {
            const float textLeft = ix + iconSpan + iconGap - 2.0f * scale;
            const float textRight = r.right - padX - (hasChev ? chevronSpan : 0.0f) + 2.0f * scale;
            TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(
                lbl.c_str(), static_cast<UINT32>(lbl.size()),
                m_infoTextFormat.Get(), D2D1::RectF(textLeft, r.top, (std::max)(textLeft, textRight), r.bottom),
                fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);

            if (hasChev) {
                const float cx = r.right - padX - 2.5f * scale;
                const float cw = 3.2f * scale;
                const float ch = 2.0f * scale;
                m_renderTarget->DrawLine({cx - cw, cy - ch * 0.5f}, {cx, cy + ch}, fg, 1.4f * scale);
                m_renderTarget->DrawLine({cx, cy + ch}, {cx + cw, cy - ch * 0.5f}, fg, 1.4f * scale);
            }
        }
    };

    const bool winActive = (state.recordSetup.scopeMode == RecordScopeMode::Window) ||
                           (state.dropdownMenu.type == DropdownType::RecordWindowPicker);
    const bool fullActive = (state.recordSetup.scopeMode == RecordScopeMode::Fullscreen) ||
                            (state.dropdownMenu.type == DropdownType::RecordMonitorPicker);
    const bool regActive = !winActive && !fullActive;

    drawSeg(0, state.recordModeDock.btnRegionRect, lblRegion, regActive, false);
    drawSeg(1, state.recordModeDock.btnWindowRect, lblWindow, winActive, true);
    drawSeg(2, state.recordModeDock.btnFullscreenRect, lblFull, fullActive, multiMon);
}

void CaptureRenderer::drawFirstRunGuide(CaptureState& state) {
    if (!m_renderTarget || !m_infoTextFormat || state.mode != OverlayMode::Screenshot ||
        state.dragging || !state.firstRunGuide.activeInSession) { state.firstRunGuide.clearLayout(); return; }
    const auto size = logicalCanvasSize();
    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    D2D1_RECT_F monRect{}, workRect{};
    resolveMonitorBoundsInCanvas(static_cast<float>(state.currentCursor.x), static_cast<float>(state.currentCursor.y), size, monRect, workRect);
    const D2D1_RECT_F hostRect = (workRect.right - workRect.left > 240.0f * scale) ? workRect : monRect;
    const D2D1_COLOR_F accent = (m_themeColorsInitialized && m_cachedThemePalette.accent.a > 0.05f)
        ? m_cachedThemePalette.accent
        : D2D1::ColorF(0.231f, 0.510f, 0.965f, 0.96f);
    drawCaptureFirstRunGuideD2D(
        m_renderTarget.Get(), m_infoTextFormat.Get(),
        [this](const std::wstring& txt) { return measureText(txt, m_infoTextFormat.Get()).width; },
        hostRect, scale, m_cachedHudDark, accent, state.options, state.firstRunGuide);
}

} // namespace tools3000::capture
