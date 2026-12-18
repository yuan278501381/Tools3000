// ─────────────────────────────────────────────────────────────────────────────
// CaptureToolbarCustomizer.cpp — 截图工具栏「现场就地自定义」浮卡与栏内直拖实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureToolbarCustomizer.h"
#include "capture/CaptureState.h"
#include "core/utils/DpiUtils.h"
#include "capture/CaptureToolbarConfig.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/FloatingGlassBar.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/utils/DWriteLayoutUtils.h"

#include <algorithm>
#include <cmath>
#include <unordered_set>

namespace tools3000::capture {
namespace {

using Microsoft::WRL::ComPtr;

constexpr int kGridColumns = 3;

bool ptInRectF(POINT pt, const D2D1_RECT_F& rc) noexcept {
    return rc.right > rc.left && rc.bottom > rc.top &&
           static_cast<float>(pt.x) >= rc.left && static_cast<float>(pt.x) <= rc.right &&
           static_cast<float>(pt.y) >= rc.top && static_cast<float>(pt.y) <= rc.bottom;
}

CaptureIconId iconIdForToolbarToolId(std::string_view id) noexcept {
    if (id == "rect") return CaptureIconId::ToolRectangle;
    if (id == "ellipse") return CaptureIconId::ToolEllipse;
    if (id == "line") return CaptureIconId::ToolLine;
    if (id == "pen") return CaptureIconId::ToolPen;
    if (id == "arrow") return CaptureIconId::ToolArrow;
    if (id == "text") return CaptureIconId::ToolText;
    if (id == "number") return CaptureIconId::ToolNumber;
    if (id == "magnifier") return CaptureIconId::ToolMagnifier;
    if (id == "mosaic") return CaptureIconId::ToolMosaic;
    if (id == "spotlight") return CaptureIconId::ToolSpotlight;
    if (id == "inpaint") return CaptureIconId::ToolInpaint;
    if (id == "eraser") return CaptureIconId::ToolEraser;
    if (id == "undo") return CaptureIconId::ActionUndo;
    if (id == "redo") return CaptureIconId::ActionRedo;
    if (id == "ocr") return CaptureIconId::ActionExtractText;
    if (id == "translate") return CaptureIconId::ActionTranslate;
    if (id == "qrcode") return CaptureIconId::PropQrCode;
    if (id == "pin") return CaptureIconId::ActionPinWindow;
    if (id == "scroll") return CaptureIconId::ActionScrollCapture;
    if (id == "record") return CaptureIconId::ActionRecordVideo;
    if (id == "beauty") return CaptureIconId::ToolBeautyShell;
    if (id == "copy") return CaptureIconId::ActionCopy;
    if (id == "save") return CaptureIconId::ActionQuickSave;
    return CaptureIconId::None;
}

float effectiveCustomizerScale(const CaptureState& state) noexcept {
    if (state.toolbarLayoutScale > 0.1f) {
        return std::clamp(state.toolbarLayoutScale, core::dpi::MinUserUiScale, core::dpi::MaxEffectiveUiScale);
    }
    return std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, core::dpi::MinUserUiScale, core::dpi::MaxEffectiveUiScale);
}

void computeCustomizerGridGeometry(
    CaptureState& state,
    const D2D1_SIZE_F& surfaceSize,
    const D2D1_RECT_F* viewportBounds,
    bool preserveCurrentOrigin) {
    auto& cz = state.toolbarCustomizer;
    auto order = loadCaptureToolbarOrderFromConfig();
    if (cz.more) {
        auto extra = order;
        std::erase_if(extra, [&](const auto& id) {
            return (state.isLongImageMode() && (id == "scroll" || id == "record")) ||
                std::any_of(state.toolbarButtons.begin(), state.toolbarButtons.end(),
                    [&](const auto& btn) { return resolveCaptureToolbarCustomId(btn) == id; });
        });
        if (extra.empty()) cz.more = false;
        else order = std::move(extra);
    }
    const float width = viewportBounds ? viewportBounds->right - viewportBounds->left : surfaceSize.width;
    const float height = viewportBounds ? viewportBounds->bottom - viewportBounds->top : surfaceSize.height;
    const float rows = std::ceil(static_cast<float>(order.size()) / kGridColumns);
    const float s = cz.scale = (std::max)(0.1f, (std::min)({effectiveCustomizerScale(state),
        width / 508.0f, height / (90.0f + 30.0f * rows)}));
    const auto hiddenList = loadCaptureToolbarHiddenFromConfig();
    std::unordered_set<std::string> hiddenSet(hiddenList.begin(), hiddenList.end());

    const int itemCount = static_cast<int>(order.size());
    const int rowCount = (std::max)(1, (itemCount + kGridColumns - 1) / kGridColumns);

    const float padX = 12.0f * s;
    const float padY = 10.0f * s;
    const float headerH = 28.0f * s;
    const float hintH = cz.more ? 0.0f : 18.0f * s;
    const float gapAfterHeader = 4.0f * s;
    const float gapAfterHint = 6.0f * s;
    const float colW = 152.0f * s;
    const float colGap = 6.0f * s;
    const float rowH = 27.0f * s;
    const float rowGap = 3.0f * s;

    const float panelW = padX * 2.0f + colW * static_cast<float>(kGridColumns) +
                         colGap * static_cast<float>(kGridColumns - 1);
    const float panelH = padY * 2.0f + headerH + gapAfterHeader + hintH + gapAfterHint +
                         rowH * static_cast<float>(rowCount) +
                         rowGap * static_cast<float>((std::max)(0, rowCount - 1));

    const float vpL = viewportBounds ? viewportBounds->left : 0.0f;
    const float vpT = viewportBounds ? viewportBounds->top : 0.0f;
    const float vpR = viewportBounds ? viewportBounds->right : surfaceSize.width;
    const float vpB = viewportBounds ? viewportBounds->bottom : surfaceSize.height;
    const float margin = 8.0f * s;

    float px = cz.panelRect.left;
    float py = cz.panelRect.top;
    if (!preserveCurrentOrigin || cz.panelRect.right <= cz.panelRect.left) {
        const D2D1_RECT_F& bar = (state.primaryToolbarRect.right > state.primaryToolbarRect.left)
            ? state.primaryToolbarRect
            : cz.anchorRect;
        const float anchorRight = (cz.anchorRect.right > cz.anchorRect.left) ? cz.anchorRect.right : bar.right;
        px = anchorRight - panelW;
        const float gapToBar = 8.0f * s;
        const float belowY = bar.bottom + gapToBar;
        const float aboveY = bar.top - gapToBar - panelH;
        if (belowY + panelH <= vpB - margin) {
            py = belowY;
        } else if (aboveY >= vpT + margin) {
            py = aboveY;
        } else {
            const float availBelow = (vpB - margin) - belowY;
            const float availAbove = (bar.top - gapToBar) - (vpT + margin);
            py = (availAbove > availBelow) ? aboveY : belowY;
        }
    }

    const float minX = vpL + margin;
    const float maxX = (std::max)(minX, vpR - margin - panelW);
    const float minY = vpT + margin;
    const float maxY = (std::max)(minY, vpB - margin - panelH);
    px = std::clamp(px, minX, maxX);
    py = std::clamp(py, minY, maxY);

    cz.panelRect = D2D1::RectF(px, py, px + panelW, py + panelH);
    cz.headerRect = D2D1::RectF(px + padX, py + padY, px + panelW - padX, py + padY + headerH);

    // 顶栏右侧操作胶囊：[全显] [标准] [精简] | [重置] [×]
    const float closeW = 24.0f * s;
    const float ctrlH = 22.0f * s;
    const float ctrlY = cz.headerRect.top + (headerH - ctrlH) * 0.5f;
    float rightX = cz.headerRect.right;

    cz.closeBtnRect = D2D1::RectF(rightX - closeW, ctrlY, rightX, ctrlY + ctrlH);
    rightX = cz.closeBtnRect.left - 5.0f * s;

    const float resetW = 46.0f * s;
    cz.resetBtnRect = D2D1::RectF(rightX - resetW, ctrlY, rightX, ctrlY + ctrlH);
    rightX = cz.resetBtnRect.left - 8.0f * s;

    const float presetW = 42.0f * s;
    const float presetGap = 4.0f * s;
    for (int i = 2; i >= 0; --i) {
        cz.presetRects[static_cast<size_t>(i)] = D2D1::RectF(rightX - presetW, ctrlY, rightX, ctrlY + ctrlH);
        rightX = cz.presetRects[static_cast<size_t>(i)].left - presetGap;
    }

    if (cz.more) {
        cz.presetRects = {};
        cz.resetBtnRect = {};
        cz.editRect = D2D1::RectF(rightX, ctrlY, cz.closeBtnRect.left - 6.0f * s, ctrlY + ctrlH);
    }
    // 3 列紧凑网格行矩形
    const float gridTop = cz.headerRect.bottom + gapAfterHeader + hintH + gapAfterHint;
    const float toggleW = 24.0f * s;
    const float toggleH = 14.0f * s;

    cz.rows.clear();
    cz.rows.reserve(order.size());
    for (int idx = 0; idx < itemCount; ++idx) {
        const int col = idx % kGridColumns;
        const int row = idx / kGridColumns;
        const float rx = px + padX + static_cast<float>(col) * (colW + colGap);
        const float ry = gridTop + static_cast<float>(row) * (rowH + rowGap);
        ToolbarCustomizerItemRow item{};
        item.id = order[static_cast<size_t>(idx)];
        item.rowRect = D2D1::RectF(rx, ry, rx + colW, ry + rowH);
        const float tx = item.rowRect.right - 6.0f * s - toggleW;
        const float ty = ry + (rowH - toggleH) * 0.5f;
        item.toggleRect = D2D1::RectF(tx, ty, tx + toggleW, ty + toggleH);
        item.hidden = !cz.more && hiddenSet.contains(item.id);
        cz.rows.push_back(std::move(item));
    }
}

int findClosestCustomizerDropIndex(const ToolbarCustomizerState& cz, POINT pt) noexcept {
    if (cz.rows.empty()) return -1;
    int bestIdx = -1;
    float bestDist2 = 1e18f;
    const float fx = static_cast<float>(pt.x);
    const float fy = static_cast<float>(pt.y);
    for (size_t i = 0; i < cz.rows.size(); ++i) {
        const auto& rc = cz.rows[i].rowRect;
        const float cx = (rc.left + rc.right) * 0.5f;
        const float cy = (rc.top + rc.bottom) * 0.5f;
        const float dx = fx - cx;
        const float dy = fy - cy;
        const float d2 = dx * dx + dy * dy;
        if (d2 < bestDist2) {
            bestDist2 = d2;
            bestIdx = static_cast<int>(i);
        }
    }
    return bestIdx;
}

}  // namespace

bool persistAndBroadcastToolbarConfig(
    const std::vector<std::string>& order,
    const std::vector<std::string>& hidden) {
    const auto normOrder = normalizeCaptureToolbarOrder(order);
    const auto normHidden = normalizeCaptureToolbarHidden(hidden);
    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool okOrder = cfg.set(kCaptureToolbarOrderConfigKey, nlohmann::json(normOrder));
    const bool okHidden = cfg.set(kCaptureToolbarHiddenConfigKey, nlohmann::json(normHidden));
    if (!okOrder || !okHidden) {
        return false;
    }
    tools3000::core::MessageBridge::instance().pushEvent("capture:toolbarConfigChanged", {
        {"toolbarOrder", normOrder},
        {"toolbarHidden", normHidden}
    });
    return true;
}

std::wstring captureToolbarToolDisplayName(std::string_view id, bool chinese) {
    if (id == "rect") return tools3000::core::trWCstrFor(chinese, L"矩形", L"Rectangle");
    if (id == "ellipse") return tools3000::core::trWCstrFor(chinese, L"椭圆", L"Ellipse");
    if (id == "line") return tools3000::core::trWCstrFor(chinese, L"直线", L"Line");
    if (id == "pen") return tools3000::core::trWCstrFor(chinese, L"画笔", L"Pen");
    if (id == "arrow") return tools3000::core::trWCstrFor(chinese, L"箭头", L"Arrow");
    if (id == "text") return tools3000::core::trWCstrFor(chinese, L"文字", L"Text");
    if (id == "number") return tools3000::core::trWCstrFor(chinese, L"序号", L"Number");
    if (id == "magnifier") return tools3000::core::trWCstrFor(chinese, L"放大镜", L"Magnifier");
    if (id == "mosaic") return tools3000::core::trWCstrFor(chinese, L"马赛克", L"Mosaic");
    if (id == "spotlight") return tools3000::core::trWCstrFor(chinese, L"聚光灯", L"Spotlight");
    if (id == "inpaint") return tools3000::core::trWCstrFor(chinese, L"智能消除", L"Inpaint");
    if (id == "eraser") return tools3000::core::trWCstrFor(chinese, L"橡皮擦", L"Eraser");
    if (id == "undo") return tools3000::core::trWCstrFor(chinese, L"撤销", L"Undo");
    if (id == "redo") return tools3000::core::trWCstrFor(chinese, L"重做", L"Redo");
    if (id == "ocr") return tools3000::core::trWCstrFor(chinese, L"提取文字", L"OCR");
    if (id == "translate") return tools3000::core::trWCstrFor(chinese, L"原位翻译", L"Translate");
    if (id == "qrcode") return tools3000::core::trWCstrFor(chinese, L"二维码", L"QR Code");
    if (id == "pin") return tools3000::core::trWCstrFor(chinese, L"贴图置顶", L"Pin");
    if (id == "scroll") return tools3000::core::trWCstrFor(chinese, L"长截图", L"Scroll");
    if (id == "record") return tools3000::core::trWCstrFor(chinese, L"区域录屏", L"Record");
    if (id == "beauty") return tools3000::core::trWCstrFor(chinese, L"美化外壳", L"Beautify");
    if (id == "copy") return tools3000::core::trWCstrFor(chinese, L"复制", L"Copy");
    if (id == "save") return tools3000::core::trWCstrFor(chinese, L"快速保存", L"Save");
    return L"";
}

void openToolbarCustomizerPopover(
    CaptureState& state,
    const D2D1_RECT_F& anchorRect,
    const D2D1_SIZE_F& surfaceSize,
    const D2D1_RECT_F* viewportBounds, bool more) {
    state.toolbarCustomizer.resetPopover();
    state.toolbarCustomizer.more = more;
    state.toolbarCustomizer.visible = true;
    state.toolbarCustomizer.anchorRect = anchorRect;
    computeCustomizerGridGeometry(state, surfaceSize, viewportBounds, false);
}

void refreshToolbarCustomizerLayout(
    CaptureState& state,
    const D2D1_SIZE_F& surfaceSize,
    const D2D1_RECT_F* viewportBounds) {
    if (!state.toolbarCustomizer.visible) return;
    computeCustomizerGridGeometry(state, surfaceSize, viewportBounds, true);
}

void closeToolbarCustomizerPopover(CaptureState& state) noexcept {
    state.toolbarCustomizer.resetPopover();
}

void renderToolbarCustomizerPopover(
    ID2D1RenderTarget* rt,
    ID2D1Factory* d2dFactory,
    IDWriteTextFormat* textFormat,
    const CaptureState& state,
    float scale) {
    const auto& cz = state.toolbarCustomizer;
    if (!rt || !cz.visible || cz.panelRect.right <= cz.panelRect.left) return;

    scale = cz.scale;
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;
    const bool isZh = tools3000::core::isUiLanguageChinese();

    // 1. 瑞士雪瓷 / 黑曜石微晶玻璃外浮卡
    FloatingGlassBar::drawGlassPanel(rt, cz.panelRect, 14.0f * scale, isDark, scale);

    ComPtr<ID2D1SolidColorBrush> textPrimary, textMuted, accentBrush, accentSoft, rowHoverBg, chipBg, toggleOff, knobBrush, gripBrush;
    rt->CreateSolidColorBrush(pal.textPrimary, &textPrimary);
    rt->CreateSolidColorBrush(pal.textMuted, &textMuted);
    rt->CreateSolidColorBrush(pal.accent, &accentBrush);
    rt->CreateSolidColorBrush(pal.accentSoftBg, &accentSoft);
    rt->CreateSolidColorBrush(pal.hoverBg, &rowHoverBg);
    rt->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.075f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.055f),
        &chipBg);
    rt->CreateSolidColorBrush(pal.toggleOffBg, &toggleOff);
    rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f), &knobBrush);
    rt->CreateSolidColorBrush(pal.gripDotIdle, &gripBrush);

    // 2. 顶栏标题 + 三档预设胶囊 + 重置 + 关闭
    if (cz.more && textFormat && textPrimary) {
        core::DWriteTextFormatScope scope(textFormat, DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const std::wstring edit = core::trWCstrFor(isZh, L"自定义工具栏", L"Customize Toolbar");
        if (accentSoft) rt->FillRoundedRectangle(D2D1::RoundedRect(cz.editRect, 6*scale, 6*scale), accentSoft.Get());
        rt->DrawTextW(edit.c_str(), static_cast<UINT32>(edit.size()), textFormat, cz.editRect, textPrimary.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
    if (textFormat && textPrimary) {
        tools3000::core::DWriteTextFormatScope titleScope(
            textFormat, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const std::wstring title = cz.more ? core::trWCstrFor(isZh, L"更多工具", L"More tools")
                                           : core::trWCstrFor(isZh, L"自定义工具栏", L"Customize Toolbar");
        const float titleRight = cz.more ? cz.editRect.left - 8.0f * scale
            : (cz.presetRects[0].left > cz.headerRect.left)
            ? (cz.presetRects[0].left - 8.0f * scale)
            : cz.headerRect.right;
        rt->DrawTextW(
            title.c_str(), static_cast<UINT32>(title.size()), textFormat,
            D2D1::RectF(cz.headerRect.left, cz.headerRect.top, titleRight, cz.headerRect.bottom),
            textPrimary.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    const std::array<std::wstring, 3> presetLabels = {
        tools3000::core::trWCstrFor(isZh, L"全显", L"All"),
        tools3000::core::trWCstrFor(isZh, L"标准", L"Std"),
        tools3000::core::trWCstrFor(isZh, L"精简", L"Lite")
    };
    const auto curHidden = loadCaptureToolbarHiddenFromConfig();
    auto matchesPreset = [&](CaptureToolbarPreset p) -> bool {
        const auto target = captureToolbarHiddenForPreset(p);
        if (target.size() != curHidden.size()) return false;
        std::unordered_set<std::string> setA(curHidden.begin(), curHidden.end());
        for (const auto& id : target) {
            if (!setA.contains(id)) return false;
        }
        return true;
    };

    if (!cz.more && textFormat) {
        tools3000::core::DWriteTextFormatScope centerScope(
            textFormat, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        for (int i = 0; i < 3; ++i) {
            const auto& pr = cz.presetRects[static_cast<size_t>(i)];
            const bool active = matchesPreset(static_cast<CaptureToolbarPreset>(i));
            const bool hov = (cz.hoveredPreset == i);
            FloatingGlassBar::drawButtonPill(rt, pr, 6.5f * scale, hov, active, false, false, 1.0f, isDark);
            if (!active && !hov && chipBg) {
                rt->FillRoundedRectangle(D2D1::RoundedRect(pr, 6.5f * scale, 6.5f * scale), chipBg.Get());
            }
            ID2D1Brush* fg = active ? static_cast<ID2D1Brush*>(accentBrush.Get())
                                    : static_cast<ID2D1Brush*>(textPrimary.Get());
            if (fg) {
                rt->DrawTextW(presetLabels[static_cast<size_t>(i)].c_str(),
                              static_cast<UINT32>(presetLabels[static_cast<size_t>(i)].size()),
                              textFormat, pr, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }

        // 重置按钮
        FloatingGlassBar::drawButtonPill(rt, cz.resetBtnRect, 6.5f * scale, cz.hoveredReset, false, false, false, 1.0f, isDark);
        if (!cz.hoveredReset && chipBg) {
            rt->FillRoundedRectangle(D2D1::RoundedRect(cz.resetBtnRect, 6.5f * scale, 6.5f * scale), chipBg.Get());
        }
        const std::wstring resetLbl = tools3000::core::trWCstrFor(isZh, L"重置", L"Reset");
        if (textPrimary) {
            rt->DrawTextW(resetLbl.c_str(), static_cast<UINT32>(resetLbl.size()),
                          textFormat, cz.resetBtnRect, textPrimary.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    // 关闭 × 按钮
    FloatingGlassBar::drawButtonPill(rt, cz.closeBtnRect, 6.5f * scale, cz.hoveredClose, false, true, false, 1.0f, isDark);
    if (d2dFactory && textPrimary) {
        const float pad = 5.0f * scale;
        const D2D1_RECT_F iconRc = D2D1::RectF(
            cz.closeBtnRect.left + pad, cz.closeBtnRect.top + pad,
            cz.closeBtnRect.right - pad, cz.closeBtnRect.bottom - pad);
        CaptureVectorIcons::renderIcon(rt, d2dFactory, CaptureIconId::ActionCancel, iconRc, textPrimary.Get(), scale);
    }

    // 3. 操作提示微行
    if (!cz.more && textFormat && textMuted) {
        const D2D1_RECT_F hintRc = D2D1::RectF(
            cz.headerRect.left, cz.headerRect.bottom + 3.0f * scale,
            cz.headerRect.right, cz.headerRect.bottom + 21.0f * scale);
        tools3000::core::DWriteTextFormatScope hintScope(
            textFormat, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const std::wstring hint = tools3000::core::trWCstrFor(
            isZh,
            L"点击切换显隐 · 拖拽排序（也可按住 Alt 直接在工具栏拖拽）",
            L"Click to toggle · Drag to reorder (or Alt+Drag on toolbar)");
        rt->DrawTextW(hint.c_str(), static_cast<UINT32>(hint.size()), textFormat, hintRc, textMuted.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    // 4. 3 列工具网格项
    for (size_t i = 0; i < cz.rows.size(); ++i) {
        const auto& row = cz.rows[i];
        const bool isDragSrc = cz.dragging && (static_cast<int>(i) == cz.dragSourceIndex);
        const bool isHovered = !cz.dragging && (static_cast<int>(i) == cz.hoveredRow);
        const auto rr = D2D1::RoundedRect(row.rowRect, 7.5f * scale, 7.5f * scale);

        if (isHovered && rowHoverBg) {
            rt->FillRoundedRectangle(rr, rowHoverBg.Get());
        } else if (!cz.more && !row.hidden && chipBg) {
            rt->FillRoundedRectangle(rr, chipBg.Get());
        }

        // 拖拽目标插入竖线
        if (cz.dragging && static_cast<int>(i) == cz.dropTargetIndex && accentBrush) {
            const float lx = row.rowRect.left - 2.5f * scale;
            rt->FillRoundedRectangle(
                D2D1::RoundedRect(
                    D2D1::RectF(lx, row.rowRect.top + 3.0f * scale, lx + 2.5f * scale, row.rowRect.bottom - 3.0f * scale),
                    1.25f * scale, 1.25f * scale),
                accentBrush.Get());
        }

        const float itemAlpha = isDragSrc ? 0.35f : (row.hidden ? 0.52f : 1.0f);

        // 左侧 2x3 迷你握点
        if (!cz.more && gripBrush) {
            const float gx = row.rowRect.left + 7.0f * scale;
            const float gy = (row.rowRect.top + row.rowRect.bottom) * 0.5f;
            const float dr = 1.0f * scale;
            for (int r = -1; r <= 1; ++r) {
                const float dy = gy + static_cast<float>(r) * 3.4f * scale;
                rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(gx - 1.5f * scale, dy), dr, dr), gripBrush.Get());
                rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(gx + 1.5f * scale, dy), dr, dr), gripBrush.Get());
            }
        }

        // 工具真实矢量图标
        const float iconSz = 14.5f * scale;
        const float iconX = row.rowRect.left + 15.0f * scale;
        const float iconY = (row.rowRect.top + row.rowRect.bottom - iconSz) * 0.5f;
        const D2D1_RECT_F iconRc = D2D1::RectF(iconX, iconY, iconX + iconSz, iconY + iconSz);
        ComPtr<ID2D1SolidColorBrush> itemFg;
        D2D1_COLOR_F fgCol = row.hidden ? pal.textMuted : pal.textPrimary;
        fgCol.a *= itemAlpha;
        rt->CreateSolidColorBrush(fgCol, &itemFg);
        if (d2dFactory && itemFg) {
            CaptureVectorIcons::renderIcon(rt, d2dFactory, iconIdForToolbarToolId(row.id), iconRc, itemFg.Get(), scale * 0.88f);
        }

        // 工具本地化名称
        if (textFormat && itemFg) {
            tools3000::core::DWriteTextFormatScope lblScope(
                textFormat, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            const std::wstring name = captureToolbarToolDisplayName(row.id, isZh);
            const D2D1_RECT_F lblRc = D2D1::RectF(
                iconRc.right + 6.0f * scale, row.rowRect.top,
                (std::max)(iconRc.right + 8.0f * scale, (cz.more ? row.rowRect.right : row.toggleRect.left) - 4.0f * scale), row.rowRect.bottom);
            rt->DrawTextW(name.c_str(), static_cast<UINT32>(name.size()), textFormat, lblRc, itemFg.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        if (cz.more) continue;
        // 右侧精致微开关胶囊
        const float tr = (row.toggleRect.bottom - row.toggleRect.top) * 0.5f;
        ID2D1SolidColorBrush* trackBr = (!row.hidden && accentBrush) ? accentBrush.Get() : toggleOff.Get();
        if (trackBr) {
            const float prevOp = trackBr->GetOpacity();
            trackBr->SetOpacity(itemAlpha);
            rt->FillRoundedRectangle(D2D1::RoundedRect(row.toggleRect, tr, tr), trackBr);
            trackBr->SetOpacity(prevOp);
        }
        if (knobBrush) {
            const float kr = (std::max)(2.0f, tr - 2.0f * scale);
            const float kx = row.hidden ? (row.toggleRect.left + tr) : (row.toggleRect.right - tr);
            const float ky = (row.toggleRect.top + row.toggleRect.bottom) * 0.5f;
            rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(kx, ky), kr, kr), knobBrush.Get());
        }
    }

    // 5. 浮卡内拖拽跟随浮影卡
    if (cz.dragging && !cz.dragToolId.empty() && textFormat) {
        const float ghostW = 136.0f * scale;
        const float ghostH = 26.0f * scale;
        const D2D1_RECT_F ghostRc = D2D1::RectF(
            cz.dragCurrentPt.x - ghostW * 0.5f, cz.dragCurrentPt.y - ghostH * 0.5f,
            cz.dragCurrentPt.x + ghostW * 0.5f, cz.dragCurrentPt.y + ghostH * 0.5f);
        FloatingGlassBar::drawGlassPanel(rt, ghostRc, 8.0f * scale, isDark, scale);
        if (accentBrush) {
            rt->DrawRoundedRectangle(D2D1::RoundedRect(ghostRc, 8.0f * scale, 8.0f * scale), accentBrush.Get(), 1.2f * scale);
        }
        if (d2dFactory && textPrimary) {
            const float iconSz = 14.0f * scale;
            const D2D1_RECT_F iconRc = D2D1::RectF(
                ghostRc.left + 8.0f * scale, ghostRc.top + (ghostH - iconSz) * 0.5f,
                ghostRc.left + 8.0f * scale + iconSz, ghostRc.top + (ghostH + iconSz) * 0.5f);
            CaptureVectorIcons::renderIcon(rt, d2dFactory, iconIdForToolbarToolId(cz.dragToolId), iconRc, textPrimary.Get(), scale * 0.86f);
            tools3000::core::DWriteTextFormatScope ghostScope(
                textFormat, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            const std::wstring name = captureToolbarToolDisplayName(cz.dragToolId, isZh);
            rt->DrawTextW(
                name.c_str(), static_cast<UINT32>(name.size()), textFormat,
                D2D1::RectF(iconRc.right + 6.0f * scale, ghostRc.top, ghostRc.right - 6.0f * scale, ghostRc.bottom),
                textPrimary.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
}

void renderInlineToolbarDragFeedback(
    ID2D1RenderTarget* rt,
    IDWriteTextFormat* textFormat,
    const CaptureState& state,
    float scale) {
    const auto& cz = state.toolbarCustomizer;
    if (!rt || !cz.inlineDragActive || !cz.inlineDragMoved) return;

    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isZh = tools3000::core::isUiLanguageChinese();

    if (cz.inlineDragWillHide) {
        // 拖出主工具栏外：呈现清晰红色「松手隐藏」微浮卡
        const float badgeW = 92.0f * scale;
        const float badgeH = 26.0f * scale;
        const D2D1_RECT_F rc = D2D1::RectF(
            cz.inlineDragCurrentPt.x - badgeW * 0.5f, cz.inlineDragCurrentPt.y - badgeH - 10.0f * scale,
            cz.inlineDragCurrentPt.x + badgeW * 0.5f, cz.inlineDragCurrentPt.y - 10.0f * scale);
        FloatingGlassBar::drawGlassPanel(rt, rc, 8.0f * scale, pal.isDark, scale);
        ComPtr<ID2D1SolidColorBrush> dangerBg, dangerFg;
        rt->CreateSolidColorBrush(pal.dangerSoftBg, &dangerBg);
        rt->CreateSolidColorBrush(pal.dangerText, &dangerFg);
        if (dangerBg) rt->FillRoundedRectangle(D2D1::RoundedRect(rc, 8.0f * scale, 8.0f * scale), dangerBg.Get());
        if (textFormat && dangerFg) {
            tools3000::core::DWriteTextFormatScope sc(
                textFormat, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            const std::wstring msg = tools3000::core::trWCstrFor(isZh, L"松手隐藏", L"Drop to hide");
            rt->DrawTextW(msg.c_str(), static_cast<UINT32>(msg.size()), textFormat, rc, dangerFg.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    } else if (cz.inlineDropIndicatorX > 0.0f) {
        ComPtr<ID2D1SolidColorBrush> accentBr;
        rt->CreateSolidColorBrush(pal.accent, &accentBr);
        if (accentBr) {
            const float x = cz.inlineDropIndicatorX;
            rt->FillRoundedRectangle(
                D2D1::RoundedRect(
                    D2D1::RectF(x - 1.5f * scale, state.primaryToolbarRect.top + 5.0f * scale,
                                x + 1.5f * scale, state.primaryToolbarRect.bottom - 5.0f * scale),
                    1.5f * scale, 1.5f * scale),
                accentBr.Get());
        }
    }
}

bool handleToolbarCustomizerMouseDown(
    CaptureState& state,
    POINT pt,
    bool& outConfigChanged,
    bool& outNeedsRedraw) {
    outConfigChanged = false;
    outNeedsRedraw = false;
    auto& cz = state.toolbarCustomizer;
    if (!cz.visible) return false;

    if (!ptInRectF(pt, cz.panelRect)) {
        closeToolbarCustomizerPopover(state);
        outNeedsRedraw = true;
        return true;
    }

    // 1. 关闭按钮
    if (ptInRectF(pt, cz.closeBtnRect)) {
        closeToolbarCustomizerPopover(state);
        outNeedsRedraw = true;
        return true;
    }

    // 2. 重置默认
    if (ptInRectF(pt, cz.resetBtnRect)) {
        if (persistAndBroadcastToolbarConfig(defaultCaptureToolbarOrder(), captureToolbarHiddenForPreset(CaptureToolbarPreset::Standard))) {
            outConfigChanged = true;
            outNeedsRedraw = true;
        }
        return true;
    }

    // 3. 三档预设
    for (int i = 0; i < 3; ++i) {
        if (ptInRectF(pt, cz.presetRects[static_cast<size_t>(i)])) {
            const auto order = loadCaptureToolbarOrderFromConfig();
            const auto hidden = captureToolbarHiddenForPreset(static_cast<CaptureToolbarPreset>(i));
            if (persistAndBroadcastToolbarConfig(order, hidden)) {
                outConfigChanged = true;
                outNeedsRedraw = true;
            }
            return true;
        }
    }

    // 4. 命中工具网格行 -> 记录按压态（拖拽超阈值进入排序，短按松手切换显隐）
    for (size_t i = 0; i < cz.rows.size(); ++i) {
        if (ptInRectF(pt, cz.rows[i].rowRect)) {
            cz.pointerDown = true;
            cz.dragging = false;
            cz.dragSourceIndex = static_cast<int>(i);
            cz.dropTargetIndex = static_cast<int>(i);
            cz.dragToolId = cz.rows[i].id;
            cz.dragStartPt = D2D1::Point2F(static_cast<float>(pt.x), static_cast<float>(pt.y));
            cz.dragCurrentPt = cz.dragStartPt;
            outNeedsRedraw = true;
            return true;
        }
    }
    return true;
}

bool handleToolbarCustomizerMouseMove(
    CaptureState& state,
    POINT pt,
    bool& outNeedsRedraw) {
    outNeedsRedraw = false;
    auto& cz = state.toolbarCustomizer;
    if (!cz.visible) return false;

    const float s = cz.scale;
    if (cz.more && cz.pointerDown) return true;
    if (cz.pointerDown && cz.dragSourceIndex >= 0) {
        cz.dragCurrentPt = D2D1::Point2F(static_cast<float>(pt.x), static_cast<float>(pt.y));
        const float dx = cz.dragCurrentPt.x - cz.dragStartPt.x;
        const float dy = cz.dragCurrentPt.y - cz.dragStartPt.y;
        if (!cz.more && !cz.dragging && (dx * dx + dy * dy) >= (5.0f * s) * (5.0f * s)) {
            cz.dragging = true;
        }
        if (cz.dragging) {
            cz.dropTargetIndex = findClosestCustomizerDropIndex(cz, pt);
            outNeedsRedraw = true;
        }
        return true;
    }

    const int prevRow = cz.hoveredRow;
    const int prevPreset = cz.hoveredPreset;
    const bool prevReset = cz.hoveredReset;
    const bool prevClose = cz.hoveredClose;

    cz.hoveredRow = -1;
    cz.hoveredPreset = -1;
    cz.hoveredReset = ptInRectF(pt, cz.resetBtnRect);
    cz.hoveredClose = ptInRectF(pt, cz.closeBtnRect);
    for (int i = 0; i < 3; ++i) {
        if (ptInRectF(pt, cz.presetRects[static_cast<size_t>(i)])) {
            cz.hoveredPreset = i;
            break;
        }
    }
    if (cz.hoveredPreset < 0 && !cz.hoveredReset && !cz.hoveredClose) {
        for (size_t i = 0; i < cz.rows.size(); ++i) {
            if (ptInRectF(pt, cz.rows[i].rowRect)) {
                cz.hoveredRow = static_cast<int>(i);
                break;
            }
        }
    }

    if (prevRow != cz.hoveredRow || prevPreset != cz.hoveredPreset ||
        prevReset != cz.hoveredReset || prevClose != cz.hoveredClose) {
        outNeedsRedraw = true;
    }
    return ptInRectF(pt, cz.panelRect);
}

bool handleToolbarCustomizerMouseUp(
    CaptureState& state,
    POINT pt,
    bool& outConfigChanged,
    bool& outNeedsRedraw) {
    outConfigChanged = false;
    outNeedsRedraw = false;
    auto& cz = state.toolbarCustomizer;
    if (!cz.visible || !cz.pointerDown) return false;

    const bool wasDragging = cz.dragging;
    const int srcIdx = cz.dragSourceIndex;
    const int dstIdx = cz.dropTargetIndex;
    const std::string toolId = cz.dragToolId;

    cz.pointerDown = false;
    cz.dragging = false;
    cz.dragSourceIndex = -1;
    cz.dropTargetIndex = -1;
    cz.dragToolId.clear();
    outNeedsRedraw = true;

    if (toolId.empty() || cz.more) return true;

    if (wasDragging) {
        if (dstIdx >= 0 && dstIdx != srcIdx) {
            const auto nextOrder = reorderCaptureToolbarOrder(loadCaptureToolbarOrderFromConfig(), toolId, dstIdx);
            const auto curHidden = loadCaptureToolbarHiddenFromConfig();
            if (persistAndBroadcastToolbarConfig(nextOrder, curHidden)) {
                outConfigChanged = true;
            }
        }
    } else if (srcIdx >= 0 && srcIdx < static_cast<int>(cz.rows.size()) &&
               ptInRectF(pt, cz.rows[static_cast<size_t>(srcIdx)].rowRect)) {
        const auto curOrder = loadCaptureToolbarOrderFromConfig();
        const auto nextHidden = toggleCaptureToolbarHidden(loadCaptureToolbarHiddenFromConfig(), toolId);
        if (persistAndBroadcastToolbarConfig(curOrder, nextHidden)) {
            outConfigChanged = true;
        }
    }
    return true;
}

bool tryBeginInlineToolbarDrag(CaptureState& state, POINT pt) {
    if (state.mode != OverlayMode::Screenshot) return false;
    if ((GetKeyState(VK_MENU) & 0x8000) == 0) return false;

    for (size_t i = 0; i < state.toolbarButtons.size(); ++i) {
        const auto& btn = state.toolbarButtons[i];
        if (!ptInRectF(pt, btn.rect)) continue;
        const std::string_view customId = resolveCaptureToolbarCustomId(btn);
        if (customId.empty()) return false;
        auto& cz = state.toolbarCustomizer;
        cz.resetInlineDrag();
        cz.inlineDragActive = true;
        cz.inlineDragToolId.assign(customId.data(), customId.size());
        cz.inlineDragSourceBtnIdx = static_cast<int>(i);
        cz.inlineDragStartPt = D2D1::Point2F(static_cast<float>(pt.x), static_cast<float>(pt.y));
        cz.inlineDragCurrentPt = cz.inlineDragStartPt;
        return true;
    }
    return false;
}

bool updateInlineToolbarDrag(CaptureState& state, POINT pt, float scale) {
    auto& cz = state.toolbarCustomizer;
    if (!cz.inlineDragActive) return false;

    cz.inlineDragCurrentPt = D2D1::Point2F(static_cast<float>(pt.x), static_cast<float>(pt.y));
    const float dx = cz.inlineDragCurrentPt.x - cz.inlineDragStartPt.x;
    const float dy = cz.inlineDragCurrentPt.y - cz.inlineDragStartPt.y;
    if (!cz.inlineDragMoved && (dx * dx + dy * dy) >= (6.0f * scale) * (6.0f * scale)) {
        cz.inlineDragMoved = true;
    }
    if (!cz.inlineDragMoved) return true;

    const float pullOutDist = 32.0f * scale;
    const bool pulledOutY = (cz.inlineDragCurrentPt.y < state.primaryToolbarRect.top - pullOutDist) ||
                            (cz.inlineDragCurrentPt.y > state.primaryToolbarRect.bottom + pullOutDist);
    cz.inlineDragWillHide = pulledOutY;
    cz.inlineDropIndicatorX = 0.0f;
    cz.inlineDropTargetOrderIdx = -1;

    if (!pulledOutY) {
        const auto fullOrder = loadCaptureToolbarOrderFromConfig();
        std::string bestAnchorId;
        bool insertAfter = false;
        float bestDist = 1e9f;
        float indicatorX = 0.0f;

        for (const auto& btn : state.toolbarButtons) {
            const std::string_view cid = resolveCaptureToolbarCustomId(btn);
            if (cid.empty()) continue;
            const float cx = (btn.rect.left + btn.rect.right) * 0.5f;
            const float d = std::fabs(cz.inlineDragCurrentPt.x - cx);
            if (d < bestDist) {
                bestDist = d;
                bestAnchorId.assign(cid.data(), cid.size());
                insertAfter = (cz.inlineDragCurrentPt.x > cx);
                indicatorX = insertAfter ? btn.rect.right : btn.rect.left;
            }
        }
        if (!bestAnchorId.empty()) {
            auto it = std::find(fullOrder.begin(), fullOrder.end(), bestAnchorId);
            if (it != fullOrder.end()) {
                int targetIdx = static_cast<int>(it - fullOrder.begin()) + (insertAfter ? 1 : 0);
                auto srcIt = std::find(fullOrder.begin(), fullOrder.end(), cz.inlineDragToolId);
                if (srcIt != fullOrder.end() && static_cast<int>(srcIt - fullOrder.begin()) < targetIdx) {
                    --targetIdx;
                }
                cz.inlineDropTargetOrderIdx = targetIdx;
                cz.inlineDropIndicatorX = indicatorX;
            }
        }
    }
    return true;
}

bool finishInlineToolbarDrag(CaptureState& state, POINT pt, bool& outConfigChanged) {
    outConfigChanged = false;
    auto& cz = state.toolbarCustomizer;
    if (!cz.inlineDragActive) return false;

    const bool moved = cz.inlineDragMoved;
    const bool willHide = cz.inlineDragWillHide;
    const int targetIdx = cz.inlineDropTargetOrderIdx;
    const std::string toolId = cz.inlineDragToolId;
    (void)pt;
    cz.resetInlineDrag();

    if (!moved || toolId.empty()) return true;

    const auto curOrder = loadCaptureToolbarOrderFromConfig();
    const auto curHidden = loadCaptureToolbarHiddenFromConfig();
    if (willHide) {
        bool nowHidden = false;
        const auto nextHidden = toggleCaptureToolbarHidden(curHidden, toolId, &nowHidden);
        if (nowHidden && persistAndBroadcastToolbarConfig(curOrder, nextHidden)) {
            outConfigChanged = true;
            const bool isZh = tools3000::core::isUiLanguageChinese();
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(
                    isZh,
                    L"已隐藏该按钮（点击工具栏右侧定制按钮或右键工具栏可随时恢复）",
                    L"Button hidden (click Customize on toolbar or right-click toolbar to restore)")});
        }
    } else if (targetIdx >= 0) {
        const auto nextOrder = reorderCaptureToolbarOrder(curOrder, toolId, targetIdx);
        if (nextOrder != curOrder && persistAndBroadcastToolbarConfig(nextOrder, curHidden)) {
            outConfigChanged = true;
        }
    }
    return true;
}

}  // namespace tools3000::capture
