// ─────────────────────────────────────────────────────────────────────────────
// CaptureToolbarCustomizer.cpp — 截图工具栏「现场就地自定义」浮卡与栏内直拖实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureToolbarCustomizer.h"
#include "capture/CaptureState.h"
#include "core/utils/DpiUtils.h"
#include "capture/CaptureToolbarConfig.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/CaptureToolbarAccessibility.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/FloatingGlassBar.h"
#include "capture/WatermarkRenderer.h"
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
    if (id == "collage") return CaptureIconId::ActionCopy;
    if (id == "record") return CaptureIconId::ActionRecordVideo;
    if (id == "beauty") return CaptureIconId::ToolBeautyShell;
    if (id == "watermark") return CaptureIconId::ToolWatermark;
    if (id == "aspect_ratio") return CaptureIconId::PropAspectRatio;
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
        if (state.collage.enabled && !state.isLongImageMode() && !state.historyMode)
            extra.insert(extra.begin(), "collage");
        if (extra.empty()) cz.more = false;
        else order = std::move(extra);
    }
    const float width = viewportBounds ? viewportBounds->right - viewportBounds->left : surfaceSize.width;
    const float height = viewportBounds ? viewportBounds->bottom - viewportBounds->top : surfaceSize.height;
    const auto hiddenList = loadCaptureToolbarHiddenFromConfig();
    std::unordered_set<std::string> hiddenSet(hiddenList.begin(), hiddenList.end());
    cz.selectedPreset = -1;
    if (!cz.more) {
        for (int i = 0; i < 3; ++i) {
            const auto preset = captureToolbarHiddenForPreset(static_cast<CaptureToolbarPreset>(i));
            if (preset.size() == hiddenSet.size() && std::all_of(preset.begin(), preset.end(),
                    [&](const auto& id) { return hiddenSet.contains(id); })) {
                cz.selectedPreset = i;
                break;
            }
        }
    }

    // Two columns keep the common overflow menu close to its trigger. Use a
    // third only for a large overflow, so the popup still fits short screens.
    const int itemCount = static_cast<int>(order.size());
    const int columns = cz.more && itemCount <= 12 ? 2 : kGridColumns;
    // Preserve the user's order within each column. The array indices remain
    // those of toolbarOrder, so drag targets still refer to the real toolbar.
    auto group = [](std::string_view id) {
        if (id=="rect" || id=="ellipse" || id=="line" || id=="arrow" ||
            id=="pen" || id=="text" || id=="number") return 0;
        if (id=="magnifier" || id=="spotlight" || id=="mosaic" || id=="inpaint" ||
            id=="eraser" || id=="undo" || id=="redo" || id=="beauty" || id=="watermark") return 1;
        return 2;
    };
    int counts[3]{};
    for (const auto& id : order) ++counts[group(id)];
    const int rowCount = cz.more ? (itemCount+columns-1)/columns :
        (std::max)({counts[0],counts[1],counts[2]});
    const float groupHeight = cz.more ? 0.f : 22.f;
    const bool compact = core::isUiLanguageChinese();
    const float cellWidth = cz.more ? (compact ? 122.f : 166.f) : (compact ? 138.f : 175.f);
    const float cellHeight = cz.more ? 34.f : 31.f;
    const float panelWidth = 20.f + columns * cellWidth + (columns - 1) * 6.f;
    const float panelHeight = 8.f + 30.f + 8.f + groupHeight + rowCount * cellHeight + 8.f + 32.f + 6.f;
    const float s = cz.scale = (std::max)(0.1f, (std::min)({effectiveCustomizerScale(state),
        width / (panelWidth + 16.f), height / (panelHeight + 16.f)}));
    const float padX = 10.f * s;
    const float padY = 8.f * s;
    const float headerH = 30.f * s;
    const float colW = cellWidth * s;
    const float colGap = 6.f * s;
    const float rowH = cellHeight * s;
    const float panelW = panelWidth * s;
    const float panelH = panelHeight * s;

    const float vpL = viewportBounds ? viewportBounds->left : 0.0f;
    const float vpT = viewportBounds ? viewportBounds->top : 0.0f;
    const float vpR = viewportBounds ? viewportBounds->right : surfaceSize.width;
    const float vpB = viewportBounds ? viewportBounds->bottom : surfaceSize.height;
    const float margin = 8.0f * s;

    float px = cz.panelRect.left;
    float py = cz.panelRect.top;
    const auto& main = state.primaryToolbarRect;
    const bool overlapsBar = py < main.bottom && py + panelH > main.top &&
                             px < main.right && px + panelW > main.left;
    if (!preserveCurrentOrigin || overlapsBar || cz.panelRect.right <= cz.panelRect.left) {
        const D2D1_RECT_F& bar = (state.primaryToolbarRect.right > state.primaryToolbarRect.left)
            ? state.primaryToolbarRect
            : cz.anchorRect;
        const float anchorRight = (cz.anchorRect.right > cz.anchorRect.left) ? cz.anchorRect.right : bar.right;
        px = cz.more ? anchorRight + 6.f * s - panelW : bar.right - panelW;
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

    const float ctrlY = cz.headerRect.top + 2.f * s;
    const float ctrlB = cz.headerRect.bottom - 2.f * s;
    const float footerY = cz.panelRect.bottom - 38.f * s;
    cz.closeBtnRect = D2D1::RectF(cz.headerRect.right - 26.f * s, ctrlY, cz.headerRect.right, ctrlB);
    cz.editRect = {};
    cz.resetBtnRect = {};
    cz.presetRects = {};
    if (cz.more) {
        cz.editRect = D2D1::RectF(cz.headerRect.left, footerY, cz.headerRect.right, footerY + 32.f * s);
    } else {
        cz.editRect = D2D1::RectF(cz.headerRect.left, footerY, cz.headerRect.left + (compact ? 118.f : 132.f) * s, footerY + 32.f * s);
        cz.resetBtnRect = D2D1::RectF(cz.headerRect.right - (compact ? 54.f : 104.f) * s,
            footerY, cz.headerRect.right, footerY + 32.f * s);
        float x = cz.closeBtnRect.left - 12.f * s;
        const float w = (compact ? 44.f : 60.f) * s;
        for (int i = 2; i >= 0; --i) {
            cz.presetRects[i] = D2D1::RectF(x - w, ctrlY + s, x, ctrlB - s);
            x -= w;
        }
    }
    const float gridTop = cz.headerRect.bottom + (8.f + groupHeight) * s;
    int nextRow[3]{};
    const float toggleW = 26.f * s;
    const float toggleH = rowH;

    cz.rows.clear();
    cz.rows.reserve(order.size());
    for (int idx = 0; idx < itemCount; ++idx) {
        const int col = cz.more ? idx % columns : group(order[idx]);
        const int row = cz.more ? idx / columns : nextRow[col]++;
        const float rx = px + padX + static_cast<float>(col) * (colW + colGap);
        const float ry = gridTop + static_cast<float>(row) * rowH;
        ToolbarCustomizerItemRow item{};
        item.id = order[static_cast<size_t>(idx)];
        item.rowRect = D2D1::RectF(rx, ry, rx + colW, ry + rowH);
        const float tx = item.rowRect.right - toggleW;
        const float ty = ry + (rowH - toggleH) * 0.5f;
        item.toggleRect = D2D1::RectF(tx, ty, tx + toggleW, ty + toggleH);
        item.hidden = !cz.more && hiddenSet.contains(item.id);
        if (cz.more) {
            ToolbarButton button{};
            item.enabled = captureToolForId(state, item.id, button) && isToolbarButtonEnabled(button, state);
        }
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
    if (id == "collage") return tools3000::core::trWCstrFor(chinese, L"多区拼图", L"Collage");
    if (id == "record") return tools3000::core::trWCstrFor(chinese, L"区域录屏", L"Record");
    if (id == "beauty") return tools3000::core::trWCstrFor(chinese, L"美化外壳", L"Beautify");
    if (id == "watermark") {
        const bool wmOn = WatermarkRenderer::isGlobalCaptureWatermarkEnabled();
        return wmOn
            ? tools3000::core::trWCstrFor(chinese, L"截图水印 · 开", L"Watermark · On")
            : tools3000::core::trWCstrFor(chinese, L"截图水印", L"Watermark");
    }
    if (id == "aspect_ratio") return tools3000::core::trWCstrFor(chinese, L"选区比例", L"Aspect Ratio");
    if (id == "copy") return tools3000::core::trWCstrFor(chinese, L"复制", L"Copy");
    if (id == "save") return tools3000::core::trWCstrFor(chinese, L"另存为", L"Save As");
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
    if (!state.toolbarCustomizer.more) {
        (void)markCaptureToolbarCustomizerHintSeen();
    }
}

void drawToolbarDiscoveryDot(
    ID2D1RenderTarget* rt,
    D2D1_POINT_2F center,
    float scale,
    D2D1_COLOR_F accent,
    D2D1_COLOR_F cutoutBg) noexcept {
    if (!rt) return;
    const float s = (std::max)(0.5f, scale);
    D2D1_COLOR_F haloColor = accent;
    haloColor.a = 0.24f;
    D2D1_COLOR_F ringColor = cutoutBg;
    ringColor.a = 1.0f;
    D2D1_COLOR_F coreColor = accent;
    coreColor.a = 1.0f;

    ComPtr<ID2D1SolidColorBrush> haloBrush, ringBrush, coreBrush;
    rt->CreateSolidColorBrush(haloColor, &haloBrush);
    rt->CreateSolidColorBrush(ringColor, &ringBrush);
    rt->CreateSolidColorBrush(coreColor, &coreBrush);
    if (haloBrush) {
        rt->FillEllipse(D2D1::Ellipse(center, 5.2f * s, 5.2f * s), haloBrush.Get());
    }
    if (ringBrush) {
        rt->FillEllipse(D2D1::Ellipse(center, 3.9f * s, 3.9f * s), ringBrush.Get());
    }
    if (coreBrush) {
        rt->FillEllipse(D2D1::Ellipse(center, 2.75f * s, 2.75f * s), coreBrush.Get());
    }
}

void renderMoreToolsButtonDiscoveryDot(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& buttonRect,
    float scale,
    bool isDark,
    bool isActive,
    bool isHovered) noexcept {
    if (!rt) return;
    const auto hintState = loadCaptureToolbarDiscoveryHintState();
    if (!CaptureToolbarDiscoveryHintPolicy::shouldShowMoreButtonDot(hintState)) {
        return;
    }
    const auto pal = FloatingGlassBar::resolveThemePalette();
    D2D1_COLOR_F cutout = pal.panelBg;
    if (isActive) {
        cutout = isDark ? D2D1::ColorF(0.20f, 0.24f, 0.34f, 1.0f)
                        : D2D1::ColorF(0.91f, 0.94f, 1.00f, 1.0f);
    } else if (isHovered) {
        cutout = isDark ? D2D1::ColorF(0.20f, 0.22f, 0.27f, 1.0f)
                        : D2D1::ColorF(0.93f, 0.94f, 0.96f, 1.0f);
    } else {
        cutout.a = 1.0f;
    }
    const D2D1_POINT_2F dotCenter = D2D1::Point2F(
        buttonRect.right - 5.2f * scale,
        buttonRect.top + 5.2f * scale);
    drawToolbarDiscoveryDot(rt, dotCenter, scale, pal.accent, cutout);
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
    IDWriteTextFormat* titleFormat) {
    const auto& cz = state.toolbarCustomizer;
    if (!rt || !cz.visible || !textFormat || cz.panelRect.right <= cz.panelRect.left) return;
    const float scale = cz.scale;
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;
    const bool isZh = core::isUiLanguageChinese();
    const auto& header = cz.headerRect;
    const auto& panel = cz.panelRect;
    const float inset = 7.f * scale;
    auto brush = [&](D2D1_COLOR_F color) {
        ComPtr<ID2D1SolidColorBrush> b;
        rt->CreateSolidColorBrush(color, &b);
        return b;
    };
    auto paper = pal.panelBg;
    paper.a = 1.f;
    auto textPrimary = brush(pal.primaryText);
    auto iconNormal = brush(pal.iconDefault);
    auto iconHot = brush(pal.iconHover);
    auto secondary = brush(pal.secondaryText);
    auto mutedBrush = brush(pal.mutedText);
    auto accentBrush = brush(pal.accentText);
    auto hover = brush(pal.hoverBg);
    auto divider = brush(pal.divider);
    auto grip = brush(pal.gripDotIdle);
    auto selected = brush(isDark ? D2D1::ColorF(54.f / 255.f, 59.f / 255.f, 72.f / 255.f, 0.96f)
                                 : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f));
    auto segTrackBg = brush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.065f)
                                   : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.052f));
    auto segTrackRim = brush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f)
                                    : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.075f));
    auto segActiveShadow = brush(isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.30f)
                                        : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.085f));
    // 正向提亮分组卡片层级（Apple / Linear 现代轻卡美学）：浅色模式下以通透雪白卡片浮于微冰瓷白底板上，彻底告别越叠越灰
    auto cardBg = brush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.052f)
                               : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.84f));
    auto cardRim = brush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.085f)
                                : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.068f));
    auto checkHoverBg = brush(isDark ? D2D1::ColorF(pal.accent.r, pal.accent.g, pal.accent.b, 0.22f)
                                     : D2D1::ColorF(pal.accent.r, pal.accent.g, pal.accent.b, 0.12f));
    auto hiddenRingBrush = brush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.22f)
                                        : D2D1::ColorF(100.f / 255.f, 116.f / 255.f, 139.f / 255.f, 0.30f));
    // 底栏「编辑快捷键」干净纯白微浮次级按钮（不再叠成发乌灰紫块）
    auto editPillBg = brush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.085f)
                                   : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.92f));
    auto editPillHoverBg = brush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.145f)
                                        : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
    auto editPillRim = brush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.15f)
                                    : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.11f));
    auto editPillHoverRim = brush(isDark ? D2D1::ColorF(pal.accentText.r, pal.accentText.g, pal.accentText.b, 0.42f)
                                         : D2D1::ColorF(pal.accent.r, pal.accent.g, pal.accent.b, 0.38f));
    if (!textPrimary || !iconNormal || !iconHot || !secondary || !mutedBrush || !accentBrush ||
        !hover || !divider || !grip || !selected) return;
    auto fill = [&](D2D1_RECT_F r, float radius, ID2D1Brush* b) {
        rt->FillRoundedRectangle(D2D1::RoundedRect(r, radius * scale, radius * scale), b);
    };
    auto stroke = [&](D2D1_RECT_F r, float radius, ID2D1Brush* b, float w = 0.9f) {
        rt->DrawRoundedRectangle(D2D1::RoundedRect(r, radius * scale, radius * scale), b, w * scale);
    };
    auto label = [&](const std::wstring& str, D2D1_RECT_F r, ID2D1SolidColorBrush* ink,
                     DWRITE_TEXT_ALIGNMENT align = DWRITE_TEXT_ALIGNMENT_LEADING,
                     IDWriteTextFormat* format = nullptr) {
        if (!format) format = textFormat;
        core::DWriteTextFormatScope scope(format, align, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        // Keep labels at the same relative size if a short display limits the panel.
        const float ratio = (std::min)(1.f, 13.f * scale / textFormat->GetFontSize());
        D2D1::Matrix3x2F before;
        if (ratio < 0.999f) {
            rt->GetTransform(&before);
            rt->SetTransform(D2D1::Matrix3x2F::Scale(ratio, ratio, D2D1::Point2F(r.left, r.top)) * before);
            r.right = r.left + (r.right - r.left) / ratio;
            r.bottom = r.top + (r.bottom - r.top) / ratio;
        }
        rt->DrawTextW(str.c_str(), static_cast<UINT32>(str.size()), format, r, ink, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        if (ratio < 0.999f) rt->SetTransform(before);
    };
    auto icon = [&](CaptureIconId id, float x, float y, float size, ID2D1SolidColorBrush* ink) {
        const float h = size * scale * .5f;
        if (d2dFactory) CaptureVectorIcons::renderIcon(rt, d2dFactory, id,
            D2D1::RectF(x - h, y - h, x + h, y + h), ink, scale);
    };
    auto rule = [&](float y) {
        const float snapped = std::floor(y) + .5f;
        rt->DrawLine({header.left + inset, snapped}, {header.right - inset, snapped}, divider.Get(), 1.f);
    };

    // 真正透光的现代毛玻璃底板（移除此前覆写毛玻璃的 100% 实心底涂）
    FloatingGlassBar::drawGlassPanel(rt, panel, 14.f * scale, isDark, scale);
    const std::wstring customize = core::trWCstrFor(
        isZh, L"自定义工具栏 & 快捷键", L"Customize Toolbar & Shortcuts");
    const auto hintState = loadCaptureToolbarDiscoveryHintState();
    const bool showCustomizeDot = CaptureToolbarDiscoveryHintPolicy::shouldShowCustomizeEntryDot(hintState);
    const bool showShortcutsDot = CaptureToolbarDiscoveryHintPolicy::shouldShowEditShortcutsDot(hintState);
    D2D1_COLOR_F softAccentBg = pal.accent;
    softAccentBg.a = isDark ? 0.15f : 0.09f;
    auto softAccentBrush = brush(softAccentBg);
    const auto titleRight = cz.more ? cz.closeBtnRect.left : cz.presetRects.front().left - 10.f * scale;
    const bool scrollHint = cz.more && cz.hoveredRow >= 0 &&
        static_cast<size_t>(cz.hoveredRow) < cz.rows.size() && cz.rows[cz.hoveredRow].id == "scroll";
    label(scrollHint ? scrollDirectionHint(isZh) :
          cz.more ? core::trWCstrFor(isZh, L"更多工具", L"More tools") : customize,
          {header.left + inset, header.top, titleRight, header.bottom},
          textPrimary.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, scrollHint ? textFormat : titleFormat);
    if (cz.hoveredClose) fill(cz.closeBtnRect, 7.f, hover.Get());
    icon(CaptureIconId::ActionCancel, (cz.closeBtnRect.left + cz.closeBtnRect.right) / 2,
         (header.top + header.bottom) / 2, 24.f, cz.hoveredClose ? iconHot.Get() : secondary.Get());

    const float footerY = panel.bottom - 38.f * scale;
    rule(footerY - 4.f * scale);
    if (cz.more) {
        const auto& edit = cz.editRect;
        if (cz.hoveredEdit) {
            fill(edit, 8.f, hover.Get());
        } else if (showCustomizeDot && softAccentBrush) {
            fill(edit, 8.f, softAccentBrush.Get());
        }
        const float cy = (edit.top + edit.bottom) / 2;
        icon(CaptureIconId::PropTextStyleMenu, edit.left + 16.f * scale, cy, 26.f,
             showCustomizeDot ? accentBrush.Get() : iconNormal.Get());
        const float labelRight = edit.right - (showCustomizeDot ? 35.f : 22.f) * scale;
        label(customize, {edit.left + 33.f * scale, edit.top, labelRight, edit.bottom},
              textPrimary.Get());
        if (showCustomizeDot) {
            drawToolbarDiscoveryDot(rt, {edit.right - 25.f * scale, cy}, scale, pal.accent, paper);
        }
        const float x = edit.right - 14.f * scale;
        rt->DrawLine({x - 2.f*scale, cy - 3.f*scale}, {x + scale, cy}, secondary.Get(), 1.25f * scale);
        rt->DrawLine({x + scale, cy}, {x - 2.f*scale, cy + 3.f*scale}, secondary.Get(), 1.25f * scale);
    } else {
        // 顶部 Apple/Linear 风格现代微凹分段预设条
        const auto& presets = cz.presetRects;
        const D2D1_RECT_F segTrackRc = {
            presets[0].left - 2.5f * scale, presets[0].top - 2.f * scale,
            presets[2].right + 2.5f * scale, presets[2].bottom + 2.f * scale
        };
        if (segTrackBg) fill(segTrackRc, 8.5f, segTrackBg.Get());
        if (segTrackRim) stroke(segTrackRc, 8.5f, segTrackRim.Get(), 0.85f);
        const wchar_t* names[] = {core::trWCstrFor(isZh, L"全显", L"All"),
            core::trWCstrFor(isZh, L"标准", L"Std"), core::trWCstrFor(isZh, L"精简", L"Lite")};
        for (int i = 0; i < 3; ++i) {
            const bool active = cz.selectedPreset == i;
            if (active) {
                if (segActiveShadow) {
                    fill({presets[i].left, presets[i].top + 0.9f * scale,
                          presets[i].right, presets[i].bottom + 1.1f * scale}, 6.5f, segActiveShadow.Get());
                }
                fill(presets[i], 6.5f, selected.Get());
                if (segTrackRim) stroke(presets[i], 6.5f, segTrackRim.Get(), 0.75f);
            } else if (cz.hoveredPreset == i) {
                fill(presets[i], 6.5f, hover.Get());
            }
            label(names[i], presets[i], active ? accentBrush.Get() : secondary.Get(), DWRITE_TEXT_ALIGNMENT_CENTER);
        }

        // 底部「编辑快捷键」精致微晶次级按钮胶囊 &「重置」轻按钮
        if (cz.hoveredReset) fill(cz.resetBtnRect, 7.5f, hover.Get());
        label(core::trWCstrFor(isZh, L"重置", L"Reset"), cz.resetBtnRect,
              cz.hoveredReset ? textPrimary.Get() : secondary.Get(), DWRITE_TEXT_ALIGNMENT_CENTER);

        const D2D1_RECT_F editPillRc = {
            cz.editRect.left, cz.editRect.top + 2.f * scale,
            cz.editRect.right, cz.editRect.bottom - 2.f * scale
        };
        if (segActiveShadow) {
            fill({editPillRc.left, editPillRc.top + 0.9f * scale,
                  editPillRc.right, editPillRc.bottom + 1.1f * scale}, 8.f, segActiveShadow.Get());
        }
        if (cz.hoveredEdit && editPillHoverBg) {
            fill(editPillRc, 8.f, editPillHoverBg.Get());
        } else if (editPillBg) {
            fill(editPillRc, 8.f, editPillBg.Get());
        }
        if (cz.hoveredEdit && editPillHoverRim) {
            stroke(editPillRc, 8.f, editPillHoverRim.Get(), 0.95f);
        } else if (editPillRim) {
            stroke(editPillRc, 8.f, editPillRim.Get(), 0.85f);
        }
        label(core::trWCstrFor(isZh, L"编辑快捷键", L"Edit shortcuts"), editPillRc,
              cz.hoveredEdit ? accentBrush.Get() : textPrimary.Get(), DWRITE_TEXT_ALIGNMENT_CENTER);
        if (showShortcutsDot) {
            drawToolbarDiscoveryDot(
                rt, {editPillRc.right - 5.5f * scale, editPillRc.top + 5.5f * scale}, scale, pal.accent, paper);
        }
        label(core::trWCstrFor(isZh, L"点击显隐 · 拖动排序", L"Click to toggle · Drag to reorder"),
            {cz.editRect.right, footerY, cz.resetBtnRect.left, cz.resetBtnRect.bottom},
            mutedBrush.Get(), DWRITE_TEXT_ALIGNMENT_CENTER);

        // 三列现代微圆角分组卡片底槽（消除老式白纸平铺感）
        const wchar_t* titles[] = {
            core::trWCstrFor(isZh, L"绘图标注", L"Annotate"),
            core::trWCstrFor(isZh, L"强调与编辑", L"Effects & edits"),
            core::trWCstrFor(isZh, L"识别与输出", L"Capture & share")
        };
        const float colGap = 6.f * scale;
        const float colW = ((header.right - header.left) - 2.f * colGap) / 3.f;
        const float cardTop = header.bottom + 4.f * scale;
        const float cardBottom = footerY - 8.f * scale;
        for (int i = 0; i < 3; ++i) {
            const float left = header.left + static_cast<float>(i) * (colW + colGap);
            const D2D1_RECT_F cardRc = { left, cardTop, left + colW, cardBottom };
            if (cardBg) fill(cardRc, 10.f, cardBg.Get());
            if (cardRim) stroke(cardRc, 10.f, cardRim.Get(), 0.85f);
            label(titles[i], { left + 10.f * scale, cardTop + 3.f * scale, left + colW - 6.f * scale, cardTop + 24.f * scale },
                  mutedBrush.Get());
        }
    }

    for (int i = 0; i < static_cast<int>(cz.rows.size()); ++i) {
        const auto& item = cz.rows[i];
        const auto& r = item.rowRect;
        const float cy = (r.top + r.bottom) / 2;
        const bool hot = item.enabled && !cz.dragging && i == cz.hoveredRow;
        const bool source = cz.dragging && i == cz.dragSourceIndex;
        const D2D1_RECT_F rowBgRc = { r.left + 3.f * scale, r.top + 1.f * scale, r.right - 3.f * scale, r.bottom - 1.f * scale };
        if (hot) fill(rowBgRc, 7.5f, hover.Get());
        if (cz.dragging && i == cz.dropTargetIndex) {
            const float x = i > cz.dragSourceIndex ? r.right + scale : r.left - 3.f * scale;
            fill({x, r.top + 4*scale, x + 2*scale, r.bottom - 4*scale}, 1.f, accentBrush.Get());
        }
        // Show the grip only while interacting. The check has a separate,
        // click-only hit target and never starts a reorder.
        if (!cz.more && hot) {
            for (int dy = -1; dy <= 1; ++dy)
                for (int dx : {-1, 1})
                    rt->FillEllipse(D2D1::Ellipse({r.left + (7.5f + 1.4f*dx)*scale, cy + 3.2f*dy*scale},
                                                  .82f*scale, .82f*scale), grip.Get());
        }
        const float iconX = r.left + (cz.more ? 16.f : 23.f) * scale;
        auto* iconInk = (item.hidden && !hot) ? mutedBrush.Get()
                      : hot ? iconHot.Get()
                      : iconNormal.Get();
        auto* textInk = (item.hidden && !hot) ? secondary.Get() : textPrimary.Get();
        const float rowOp = (source || !item.enabled) ? 0.45f : 1.0f;
        iconInk->SetOpacity(rowOp);
        textInk->SetOpacity(rowOp);
        icon(iconIdForToolbarToolId(item.id), iconX, cy, 27.f, iconInk);
        label(captureToolbarToolDisplayName(item.id, isZh),
            {iconX + 16.f*scale, r.top, cz.more ? r.right - 4*scale : item.toggleRect.left, r.bottom}, textInk);
        iconInk->SetOpacity(1.f);
        textInk->SetOpacity(1.f);
        if (!cz.more) {
            const float x = (item.toggleRect.left + item.toggleRect.right) / 2 - 2.f * scale;
            const float badgeR = 7.8f * scale;
            if (!item.hidden) {
                // 清爽无噪点设计：常态仅绘利落主题蓝对勾，悬停时才轻浮柔和蓝晕小圆，彻底消除 23 枚密集圆斑点
                if (hot && checkHoverBg) {
                    rt->FillEllipse(D2D1::Ellipse({x, cy}, badgeR, badgeR), checkHoverBg.Get());
                }
                rt->DrawLine({x - 3.6f * scale, cy + 0.2f * scale}, {x - 1.0f * scale, cy + 2.8f * scale},
                             accentBrush.Get(), 1.75f * scale);
                rt->DrawLine({x - 1.0f * scale, cy + 2.8f * scale}, {x + 3.9f * scale, cy - 2.6f * scale},
                             accentBrush.Get(), 1.75f * scale);
            } else if (hot) {
                if (hiddenRingBrush) {
                    rt->DrawEllipse(D2D1::Ellipse({x, cy}, badgeR, badgeR), hiddenRingBrush.Get(), 1.0f * scale);
                }
                rt->DrawLine({x - 3.4f * scale, cy}, {x + 3.4f * scale, cy}, secondary.Get(), 1.35f * scale);
                rt->DrawLine({x, cy - 3.4f * scale}, {x, cy + 3.4f * scale}, secondary.Get(), 1.35f * scale);
            } else if (hiddenRingBrush) {
                rt->DrawEllipse(D2D1::Ellipse({x, cy}, badgeR - 0.8f * scale, badgeR - 0.8f * scale),
                                hiddenRingBrush.Get(), 1.0f * scale);
            }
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
            const float iconSz = 25.f * scale;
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

LPCWSTR toolbarPanelCursor(const ToolbarCustomizerState& panel, POINT pt) noexcept {
    if (panel.dragging) return IDC_SIZEALL;
    if (ptInRectF(pt, panel.closeBtnRect) || ptInRectF(pt, panel.resetBtnRect) ||
        ptInRectF(pt, panel.editRect)) return IDC_HAND;
    for (const auto& preset : panel.presetRects)
        if (ptInRectF(pt, preset)) return IDC_HAND;
    for (const auto& row : panel.rows)
        if (row.enabled && ptInRectF(pt, row.rowRect)) return IDC_HAND;
    return IDC_ARROW;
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
            if (!cz.rows[i].enabled) return true;
            cz.pressedToggle = ptInRectF(pt, cz.rows[i].toggleRect);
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
    if ((cz.more || cz.pressedToggle) && cz.pointerDown) return true;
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
    const bool prevEdit = cz.hoveredEdit;
    cz.hoveredEdit = ptInRectF(pt, cz.editRect);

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
        prevReset != cz.hoveredReset || prevClose != cz.hoveredClose || prevEdit != cz.hoveredEdit) {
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
    cz.pressedToggle = false;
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
