// ─────────────────────────────────────────────────────────────────────────────
// CaptureRendererMarkup.cpp — 截图工具栏矢量图标、毛玻璃面板、浮动 Toast 与标注预览渲染子模块
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureRendererInternal.h"
#include "capture/NumberBadgeMetrics.h"
#include "core/i18n/UiI18n.h"
#include "capture/TextAnnotationHelper.h"
#include "capture/MarkupCurveGeometry.h"
#include "capture/MarkupCurvedText.h"
#include "capture/MarkupDashGeometry.h"
#include "capture/MarkupArrowGeometry.h"
#include "capture/CaptureHudRimStyle.h"
#include "capture/CaptureHudPalette.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/FloatingGlassBar.h"
#include "capture/CornerRadiusHelper.h"
#include "core/logger/Logger.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"
#include "core/config/ConfigManager.h"
#include "core/utils/ThemeUtils.h"
#include "capture/CaptureHistory.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/HudAvoidanceEngine.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/ScrollCaptureEditorOverlay.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/MarkupTransform2D.h"
#include "capture/NumberBadgeFormatter.h"
#include "ui/ToastStyle.h"
#include <d2d1_1.h>
#include <format>
#include <algorithm>
#include <cmath>
#include <utility>
#include <opencv2/imgproc.hpp>
#include <dxgi.h>

using namespace Microsoft::WRL;

namespace tools3000::capture {

using namespace renderer_detail;

void CaptureRenderer::drawVectorButtonIcon(const ToolbarButton& button, const D2D1_RECT_F& rect, ID2D1Brush* brush, float scale) {
    if (!m_renderTarget || !brush) return;

    float cx = (rect.left + rect.right) * 0.5f;
    float cy = (rect.top + rect.bottom) * 0.5f;

    // 二级属性栏「左矢量图标 + 右数值文本」步进胶囊黄金光学排版（避免 18px 窄槽位触发 0.63 二次微缩失真）
    auto drawStepperIconAndLabel = [&](CaptureIconId iconId) {
        if (button.label.empty()) {
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, rect, brush, scale);
            return;
        }
        const float btnH = rect.bottom - rect.top;
        const float iconBoxSz = (std::min)(btnH * 0.90f, 29.0f * scale);
        const float iconCx = rect.left + 13.5f * scale;
        const D2D1_RECT_F iconBox = D2D1::RectF(
            iconCx - iconBoxSz * 0.5f, cy - iconBoxSz * 0.5f,
            iconCx + iconBoxSz * 0.5f, cy + iconBoxSz * 0.5f);
        CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, iconBox, brush, scale);
        if (m_infoTextFormat) {
            const float rightInset = button.hasDropdown ? 10.5f * scale : 4.5f * scale;
            const float textLeft = rect.left + 21.5f * scale;
            const D2D1_RECT_F textRect = D2D1::RectF(
                textLeft, rect.top, (std::max)(textLeft, rect.right - rightInset), rect.bottom);
            TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                                  DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                m_infoTextFormat.Get(), textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    };

    switch (button.command) {
        case ToolbarCommand::Copy:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionCopy, rect, brush, scale);
            return;
        case ToolbarCommand::QuickSave:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionQuickSave, rect, brush, scale);
            return;
        case ToolbarCommand::Confirm:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionConfirm, rect, brush, scale);
            return;
        case ToolbarCommand::Cancel:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionCancel, rect, brush, scale);
            return;
        case ToolbarCommand::ToggleToolbarCustomizer:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionCustomizeToolbar, rect, brush, scale);
            return;
        case ToolbarCommand::Undo:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionUndo, rect, brush, scale);
            return;
        case ToolbarCommand::Redo:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionRedo, rect, brush, scale);
            return;
        case ToolbarCommand::Clear:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionClear, rect, brush, scale);
            return;
        case ToolbarCommand::SideToggleCornerRadius:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::PropCornerRadius, rect, brush, scale);
            return;
        case ToolbarCommand::SideInvertSelection:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionInvertSelection, rect, brush, scale);
            return;
        case ToolbarCommand::SideResetSelection:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionResetSelection, rect, brush, scale);
            return;
        case ToolbarCommand::ExtractText:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionExtractText, rect, brush, scale);
            return;
        case ToolbarCommand::Translate:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionTranslate, rect, brush, scale);
            return;
        case ToolbarCommand::ScanQrCode:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::PropQrCode, rect, brush, scale);
            return;
        case ToolbarCommand::PinWindow:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionPinWindow, rect, brush, scale);
            return;
        case ToolbarCommand::ScrollCapture:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionScrollCapture, rect, brush, scale);
            return;
        case ToolbarCommand::StartRecord:
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionRecordVideo, rect, brush, scale);
            return;
        case ToolbarCommand::SelectTool: {
            switch (button.tool) {
                case MarkupTool::Rectangle:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolRectangle, rect, brush, scale);
                    return;
                case MarkupTool::Line:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolLine, rect, brush, scale);
                    return;
                case MarkupTool::Ellipse:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolEllipse, rect, brush, scale);
                    return;
                case MarkupTool::Arrow:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolArrow, rect, brush, scale);
                    return;
                case MarkupTool::Pen:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolPen, rect, brush, scale);
                    return;
                case MarkupTool::Highlight:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolHighlight, rect, brush, scale);
                    return;
                case MarkupTool::Mosaic:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolMosaic, rect, brush, scale);
                    return;
                case MarkupTool::Blur:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolBlur, rect, brush, scale);
                    return;
                case MarkupTool::Text:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolText, rect, brush, scale);
                    return;
                case MarkupTool::Number:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolNumber, rect, brush, scale);
                    return;
                case MarkupTool::Magnifier:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolMagnifier, rect, brush, scale);
                    return;
                case MarkupTool::Spotlight:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolSpotlight, rect, brush, scale);
                    return;
                case MarkupTool::Inpaint:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolInpaint, rect, brush, scale);
                    return;
                case MarkupTool::Eraser:
                    CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolEraser, rect, brush, scale);
                    return;
                default: break;
            }
            break;
        }
        case ToolbarCommand::ToggleFill: {
            if (!button.label.empty()) {
                // PixPin 标杆：左侧 13x13 圆角复选框 (勾选时填充科技蓝 #3B82F6 + 纯白对勾，未勾选绘灰框) + 右侧文字
                const float boxSz = 13.0f * scale;
                const float bx = rect.left + 10.5f * scale;
                const D2D1_RECT_F chkBox = D2D1::RectF(bx - boxSz * 0.5f, cy - boxSz * 0.5f, bx + boxSz * 0.5f, cy + boxSz * 0.5f);
                const D2D1_ROUNDED_RECT chkRound = D2D1::RoundedRect(chkBox, 3.0f * scale, 3.0f * scale);
                if (button.boolParam) {
                    ComPtr<ID2D1SolidColorBrush> blueFill, whiteCheck;
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(59.0f / 255.0f, 130.0f / 255.0f, 246.0f / 255.0f, 1.0f), blueFill.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), whiteCheck.GetAddressOf());
                    if (blueFill) m_renderTarget->FillRoundedRectangle(chkRound, blueFill.Get());
                    if (whiteCheck) {
                        m_renderTarget->DrawLine(D2D1::Point2F(bx - 3.2f * scale, cy + 0.2f * scale),
                                                 D2D1::Point2F(bx - 0.8f * scale, cy + 2.6f * scale),
                                                 whiteCheck.Get(), 1.65f * scale);
                        m_renderTarget->DrawLine(D2D1::Point2F(bx - 0.8f * scale, cy + 2.6f * scale),
                                                 D2D1::Point2F(bx + 3.5f * scale, cy - 2.3f * scale),
                                                 whiteCheck.Get(), 1.65f * scale);
                    }
                } else {
                    ComPtr<ID2D1SolidColorBrush> grayBorder;
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(100.0f / 255.0f, 116.0f / 255.0f, 139.0f / 255.0f, 0.85f), grayBorder.GetAddressOf());
                    if (grayBorder) m_renderTarget->DrawRoundedRectangle(chkRound, grayBorder.Get(), 1.3f * scale);
                }
                if (m_infoTextFormat) {
                    const D2D1_RECT_F textRect = D2D1::RectF(rect.left + 19.5f * scale, rect.top, rect.right - 2.0f * scale, rect.bottom);
                    TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                                          DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                    m_renderTarget->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                        m_infoTextFormat.Get(), textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
                return;
            }
            // 文字工具下为背景胶囊开关；局部放大下为倍率角标开关；聚光灯下为专属描边外框开关；几何形状下为实心/空心切换
            const auto fillIcon = (button.tool == MarkupTool::Text)
                ? CaptureIconId::PropTextBackground
                : (button.tool == MarkupTool::Magnifier)
                    ? CaptureIconId::PropMagnifierBadge
                    : (button.tool == MarkupTool::Spotlight)
                        ? CaptureIconId::PropSpotlightBorder
                        : (button.boolParam ? CaptureIconId::PropFillSolid : CaptureIconId::PropFillOutline);
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), fillIcon, rect, brush, scale);
            return;
        }
        case ToolbarCommand::ToggleLineArrow: {
            const float boxSz = 13.0f * scale;
            const float bx = rect.left + 10.5f * scale;
            const D2D1_RECT_F chkBox = D2D1::RectF(bx - boxSz * 0.5f, cy - boxSz * 0.5f, bx + boxSz * 0.5f, cy + boxSz * 0.5f);
            const D2D1_ROUNDED_RECT chkRound = D2D1::RoundedRect(chkBox, 3.0f * scale, 3.0f * scale);
            if (button.boolParam) {
                ComPtr<ID2D1SolidColorBrush> blueFill, whiteCheck;
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(59.0f / 255.0f, 130.0f / 255.0f, 246.0f / 255.0f, 1.0f), blueFill.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), whiteCheck.GetAddressOf());
                if (blueFill) m_renderTarget->FillRoundedRectangle(chkRound, blueFill.Get());
                if (whiteCheck) {
                    m_renderTarget->DrawLine(D2D1::Point2F(bx - 3.2f * scale, cy + 0.2f * scale),
                                             D2D1::Point2F(bx - 0.8f * scale, cy + 2.6f * scale),
                                             whiteCheck.Get(), 1.65f * scale);
                    m_renderTarget->DrawLine(D2D1::Point2F(bx - 0.8f * scale, cy + 2.6f * scale),
                                             D2D1::Point2F(bx + 3.5f * scale, cy - 2.3f * scale),
                                             whiteCheck.Get(), 1.65f * scale);
                }
            } else {
                ComPtr<ID2D1SolidColorBrush> grayBorder;
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(100.0f / 255.0f, 116.0f / 255.0f, 139.0f / 255.0f, 0.85f), grayBorder.GetAddressOf());
                if (grayBorder) m_renderTarget->DrawRoundedRectangle(chkRound, grayBorder.Get(), 1.3f * scale);
            }
            if (!button.label.empty() && m_infoTextFormat) {
                const D2D1_RECT_F textRect = D2D1::RectF(rect.left + 19.5f * scale, rect.top, rect.right - 2.0f * scale, rect.bottom);
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                                      DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                    m_infoTextFormat.Get(), textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            return;
        }
        case ToolbarCommand::ToggleCurveMode: {
            const CaptureIconId iconId = (button.intParam == 1)
                ? CaptureIconId::PropPolyline
                : CaptureIconId::PropSmoothCurve;
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                iconId, rect, brush, scale);
            return;
        }
        case ToolbarCommand::ToggleStartCapDropdown:
        case ToolbarCommand::ToggleEndCapDropdown: {
            const bool isStart = (button.command == ToolbarCommand::ToggleStartCapDropdown);
            const auto capStyle = static_cast<LineCapStyle>(std::clamp(button.intParam, 0, 9));
            const float rightPad = button.hasDropdown ? 9.5f * scale : 3.0f * scale;
            const float xLeft = rect.left + 4.5f * scale;
            const float xRight = (std::max)(xLeft + 8.0f * scale, rect.right - rightPad);
            const float tipX = isStart ? xLeft : xRight;
            const float tailX = isStart ? xRight : xLeft;
            const float dir = isStart ? 1.0f : -1.0f; // 从 tip 指向 tail 的方向 (+1 向右, -1 向左)
            const float hLen = 6.8f * scale;
            const float lw = 1.65f * scale;
            float shaftStartX = tipX;

            switch (capStyle) {
                case LineCapStyle::None:
                    break;
                case LineCapStyle::OpenArrow: {
                    m_renderTarget->DrawLine(D2D1::Point2F(tipX, cy), D2D1::Point2F(tipX + dir * hLen, cy - 3.6f * scale), brush, lw);
                    m_renderTarget->DrawLine(D2D1::Point2F(tipX, cy), D2D1::Point2F(tipX + dir * hLen, cy + 3.6f * scale), brush, lw);
                    break;
                }
                case LineCapStyle::SolidTriangle:
                case LineCapStyle::HollowTriangle: {
                    const float baseX = tipX + dir * hLen;
                    const float halfH = 3.8f * scale;
                    ComPtr<ID2D1PathGeometry> geo;
                    if (m_d2dFactory && SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                        ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                            sink->BeginFigure(D2D1::Point2F(tipX, cy), D2D1_FIGURE_BEGIN_FILLED);
                            sink->AddLine(D2D1::Point2F(baseX, cy - halfH));
                            sink->AddLine(D2D1::Point2F(baseX, cy + halfH));
                            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                            sink->Close();
                            if (capStyle == LineCapStyle::SolidTriangle) {
                                m_renderTarget->FillGeometry(geo.Get(), brush);
                            } else {
                                m_renderTarget->DrawGeometry(geo.Get(), brush, 1.35f * scale);
                            }
                        }
                    }
                    shaftStartX = baseX;
                    break;
                }
                case LineCapStyle::StealthArrow: {
                    const float backX = tipX + dir * hLen;
                    const float notchX = tipX + dir * (hLen * 0.65f);
                    const float halfH = 4.0f * scale;
                    ComPtr<ID2D1PathGeometry> geo;
                    if (m_d2dFactory && SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                        ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                            sink->BeginFigure(D2D1::Point2F(tipX, cy), D2D1_FIGURE_BEGIN_FILLED);
                            sink->AddLine(D2D1::Point2F(backX, cy - halfH));
                            sink->AddLine(D2D1::Point2F(notchX, cy));
                            sink->AddLine(D2D1::Point2F(backX, cy + halfH));
                            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                            sink->Close();
                            m_renderTarget->FillGeometry(geo.Get(), brush);
                        }
                    }
                    shaftStartX = notchX;
                    break;
                }
                case LineCapStyle::SolidCircle:
                case LineCapStyle::HollowCircle: {
                    const float rad = 3.2f * scale;
                    const float ccx = tipX + dir * rad;
                    const auto ell = D2D1::Ellipse(D2D1::Point2F(ccx, cy), rad, rad);
                    if (capStyle == LineCapStyle::SolidCircle) {
                        m_renderTarget->FillEllipse(ell, brush);
                    } else {
                        m_renderTarget->DrawEllipse(ell, brush, 1.35f * scale);
                    }
                    shaftStartX = tipX + dir * (rad * 2.0f);
                    break;
                }
                case LineCapStyle::SolidDiamond:
                case LineCapStyle::HollowDiamond: {
                    const float dLen = 7.4f * scale;
                    const float midX = tipX + dir * (dLen * 0.5f);
                    const float backX = tipX + dir * dLen;
                    const float halfH = 3.6f * scale;
                    ComPtr<ID2D1PathGeometry> geo;
                    if (m_d2dFactory && SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                        ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                            sink->BeginFigure(D2D1::Point2F(tipX, cy), D2D1_FIGURE_BEGIN_FILLED);
                            sink->AddLine(D2D1::Point2F(midX, cy - halfH));
                            sink->AddLine(D2D1::Point2F(backX, cy));
                            sink->AddLine(D2D1::Point2F(midX, cy + halfH));
                            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                            sink->Close();
                            if (capStyle == LineCapStyle::SolidDiamond) {
                                m_renderTarget->FillGeometry(geo.Get(), brush);
                            } else {
                                m_renderTarget->DrawGeometry(geo.Get(), brush, 1.35f * scale);
                            }
                        }
                    }
                    shaftStartX = backX;
                    break;
                }
                case LineCapStyle::BarStop: {
                    m_renderTarget->DrawLine(D2D1::Point2F(tipX, cy - 4.2f * scale),
                                             D2D1::Point2F(tipX, cy + 4.2f * scale), brush, lw);
                    break;
                }
            }
            m_renderTarget->DrawLine(D2D1::Point2F(shaftStartX, cy), D2D1::Point2F(tailX, cy), brush, lw);
            return;
        }
        case ToolbarCommand::ToggleSpotlightShape: {
            CaptureVectorIcons::renderIcon(
                m_renderTarget.Get(), m_d2dFactory.Get(),
                (button.intParam == 1) ? CaptureIconId::ToolEllipse : CaptureIconId::ToolRectangle,
                rect, brush, scale);
            return;
        }
        case ToolbarCommand::CycleSpotlightDim: {
            drawStepperIconAndLabel(CaptureIconId::ToolSpotlight);
            return;
        }
        case ToolbarCommand::ToggleNumberFormatDropdown:
        case ToolbarCommand::ToggleMagnifierCalloutStyleDropdown: {
            if (!button.label.empty() && m_infoTextFormat) {
                const float textLeft = rect.left + 4.0f * scale;
                const float rightInset = button.hasDropdown ? 10.0f * scale : 3.0f * scale;
                const D2D1_RECT_F textRect = D2D1::RectF(
                    textLeft, rect.top, (std::max)(textLeft, rect.right - rightInset), rect.bottom);
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                    m_infoTextFormat.Get(), textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            return;
        }
        case ToolbarCommand::ToggleTextOutline: {
            const CaptureIconId outlineIcon = (button.tool == MarkupTool::Text)
                ? CaptureIconId::PropTextOutline
                : CaptureIconId::PropBorderFrame;
            if (!button.label.empty()) {
                drawStepperIconAndLabel(outlineIcon);
            } else {
                CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                    outlineIcon, rect, brush, scale);
            }
            return;
        }
        case ToolbarCommand::ToggleLineStyleDropdown: {
            auto iconId = (button.lineStyleParam == LineStyle::Dashed) ? CaptureIconId::PropDashedLine
                        : (button.lineStyleParam == LineStyle::Dotted) ? CaptureIconId::PropDottedLine
                        : (button.lineStyleParam == LineStyle::DashDot) ? CaptureIconId::PropDashDotLine
                        : (button.lineStyleParam == LineStyle::Wavy) ? CaptureIconId::PropWavyLine
                        : CaptureIconId::PropSolidLine;
            if (iconId == CaptureIconId::PropWavyLine) {
                const float btnH = rect.bottom - rect.top;
                const float iconBoxSz = (std::min)(btnH * 0.94f, 30.0f * scale);
                const float iconCx = rect.left + 14.5f * scale;
                const D2D1_RECT_F waveRect = D2D1::RectF(
                    iconCx - iconBoxSz * 0.5f, cy - iconBoxSz * 0.5f,
                    iconCx + iconBoxSz * 0.5f, cy + iconBoxSz * 0.5f);
                CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, waveRect, brush, scale);
            } else {
                auto lineRect = D2D1::RectF(rect.left + 2.5f * scale, rect.top, rect.right - 8.5f * scale, rect.bottom);
                CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, lineRect, brush, scale);
            }
            return;
        }
        case ToolbarCommand::SelectTextMarkupMode: {
            const auto mode = static_cast<TextMarkupMode>(button.intParam);
            if (mode == TextMarkupMode::RectRegion) {
                CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                    CaptureIconId::ToolHighlight, rect, brush, scale);
                return;
            }
            const CaptureIconId iconId = (mode == TextMarkupMode::WavyUnderline)
                ? CaptureIconId::TextMarkupWavy
                : (mode == TextMarkupMode::StraightUnderline ? CaptureIconId::TextMarkupUnderline : CaptureIconId::TextMarkupHighlight);
            ComPtr<ID2D1SolidColorBrush> decBrush;
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(button.color.r / 255.0f, button.color.g / 255.0f, button.color.b / 255.0f, 1.0f),
                decBrush.GetAddressOf());
            CaptureVectorIcons::renderIconWithAccent(
                m_renderTarget.Get(), m_d2dFactory.Get(), iconId, rect,
                brush, decBrush ? static_cast<ID2D1Brush*>(decBrush.Get()) : brush, scale);
            return;
        }
        case ToolbarCommand::ChooseCustomColor: {
            drawCustomColorIndicator(
                m_renderTarget.Get(), rect, button.color, scale, FloatingGlassBar::resolveThemePalette().isDark);
            return;
        }
        case ToolbarCommand::ToggleArrowStyleDropdown: {
            auto iconId = (button.arrowStyleParam == ArrowStyle::DoubleEnded) ? CaptureIconId::ToolArrowDouble
                        : (button.arrowStyleParam == ArrowStyle::Thin) ? CaptureIconId::ToolArrowThin
                        : (button.arrowStyleParam == ArrowStyle::Tech) ? CaptureIconId::ToolArrowWing
                        : (button.arrowStyleParam == ArrowStyle::SweepFade) ? CaptureIconId::ToolArrowSweepFade
                        : (button.arrowStyleParam == ArrowStyle::CubicRibbon) ? CaptureIconId::ToolArrowCubicRibbon
                        : (button.arrowStyleParam == ArrowStyle::HollowTapered) ? CaptureIconId::ToolArrowHollowTapered
                        : CaptureIconId::ToolArrowStandard;
            // 30px 正方形满尺寸光学视口，杜绝 26px 窄矩形触发 0.63 二次微缩
            const float btnH = rect.bottom - rect.top;
            const float iconBoxSz = (std::min)(btnH * 0.94f, 30.0f * scale);
            const float iconCx = rect.left + 14.5f * scale;
            const D2D1_RECT_F arrowRect = D2D1::RectF(
                iconCx - iconBoxSz * 0.5f, cy - iconBoxSz * 0.5f,
                iconCx + iconBoxSz * 0.5f, cy + iconBoxSz * 0.5f);
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, arrowRect, brush, scale);
            return;
        }
        case ToolbarCommand::CycleStrokeWidth: {
            const auto stepperIcon = (button.tool == MarkupTool::Text)
                ? CaptureIconId::PropFontSize
                : (button.tool == MarkupTool::Eraser)
                    ? CaptureIconId::ToolEraser
                    : CaptureIconId::PropStrokeWidth;
            drawStepperIconAndLabel(stepperIcon);
            return;
        }
        case ToolbarCommand::ToggleEffectBrushMode: {
            CaptureVectorIcons::renderIcon(
                m_renderTarget.Get(), m_d2dFactory.Get(),
                button.intParam == 1 ? CaptureIconId::PropEffectBrush : CaptureIconId::ToolRectangle,
                rect, brush, scale);
            return;
        }
        case ToolbarCommand::ToggleCornerRadius:
        case ToolbarCommand::CycleElementCornerRadius: {
            drawStepperIconAndLabel(CaptureIconId::PropCornerRadius);
            return;
        }
        case ToolbarCommand::CycleBeautyStyle:
        case ToolbarCommand::CycleBeautyMacTheme:
        case ToolbarCommand::CycleBeautyBg:
        case ToolbarCommand::CycleBeautyPadding:
        case ToolbarCommand::CycleBeautyRadius: {
            CaptureVectorIcons::drawBeautyShellButtonContent(
                m_renderTarget.Get(), m_d2dFactory.Get(), m_infoTextFormat.Get(),
                button, rect, brush, scale);
            return;
        }
        case ToolbarCommand::SelectMosaicType: {
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                button.intParam == 0 ? CaptureIconId::ToolMosaic : CaptureIconId::ToolBlur,
                rect, brush, scale);
            return;
        }
        case ToolbarCommand::ToggleBeautyShell: {
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolBeautyShell, rect, brush, scale);
            return;
        }
        case ToolbarCommand::ToggleCaptureWatermark: {
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ToolWatermark, rect, brush, scale);
            return;
        }
        case ToolbarCommand::SideCycleAspectRatio: {
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::PropAspectRatio, rect, brush, scale);
            return;
        }
        case ToolbarCommand::ToggleNumberShape: {
            CaptureIconId iconId;
            if (button.tool == MarkupTool::Magnifier) {
                iconId = (button.intParam == static_cast<int>(NumberBadgeShape::RoundedSquare))
                    ? CaptureIconId::PropMagnifierSquare
                    : CaptureIconId::ToolMagnifier;
            } else {
                iconId = (button.intParam == static_cast<int>(NumberBadgeShape::RoundedSquare))
                    ? CaptureIconId::PropNumberSquare
                    : CaptureIconId::ToolNumber;
            }
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, rect, brush, scale);
            return;
        }
        case ToolbarCommand::CycleMagnifierScale: {
            if (!button.label.empty() && m_infoTextFormat) {
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                    m_infoTextFormat.Get(), rect, brush);
            }
            return;
        }
        case ToolbarCommand::ToggleMagnifierCallout: {
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                (button.intParam == 1) ? CaptureIconId::PropMagnifierCallout : CaptureIconId::ToolMagnifier,
                rect, brush, scale);
            return;
        }
        case ToolbarCommand::ResetNumberCounter: {
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionResetNumber, rect, brush, scale);
            return;
        }
        case ToolbarCommand::RecordToggleWindowLock:
        case ToolbarCommand::RecordToggleFormat:
        case ToolbarCommand::RecordCycleFps:
        case ToolbarCommand::RecordCycleQuality:
        case ToolbarCommand::RecordCycleClickEffect: {
            if (!button.label.empty() && m_infoTextFormat) {
                const float textLeft = rect.left + 4.0f * scale;
                const D2D1_RECT_F textRect = button.hasDropdown
                    ? D2D1::RectF(textLeft, rect.top, (std::max)(textLeft, rect.right - 9.5f * scale), rect.bottom)
                    : rect;
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                    m_infoTextFormat.Get(),
                    textRect,
                    brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            return;
        }
        case ToolbarCommand::RecordStartConfirm: {
            if (!button.label.empty() && m_infoTextFormat) {
                const D2D1_SIZE_F tsz = measureText(button.label, m_infoTextFormat.Get());
                const float dotR = 3.3f * scale;
                const float haloR = 5.6f * scale;
                const float dotSpan = haloR * 2.0f;
                const float gap = 5.5f * scale;
                const float totalW = dotSpan + gap + tsz.width;
                const float startX = rect.left + ((rect.right - rect.left) - totalW) * 0.5f;
                const D2D1_POINT_2F dotPt = D2D1::Point2F(startX + haloR, cy);

                ComPtr<ID2D1SolidColorBrush> haloBrush;
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f), haloBrush.GetAddressOf());
                if (haloBrush) {
                    m_renderTarget->FillEllipse(D2D1::Ellipse(dotPt, haloR, haloR), haloBrush.Get());
                }
                if (brush) {
                    m_renderTarget->FillEllipse(D2D1::Ellipse(dotPt, dotR, dotR), brush);
                }

                const float textLeft = startX + dotSpan + gap;
                const D2D1_RECT_F textRect = D2D1::RectF(
                    textLeft, rect.top, (std::max)(textLeft, rect.right - 4.0f * scale), rect.bottom);
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                    m_infoTextFormat.Get(), textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            return;
        }
        case ToolbarCommand::RecordToggleKeycast: {
            const float s = (std::min)(rect.right - rect.left, rect.bottom - rect.top) / 24.0f * 0.68f;
            const float stroke = (std::max)(1.6f, 1.8f * scale);
            auto p = [&](float x, float y) -> D2D1_POINT_2F {
                return D2D1::Point2F(cx + (x - 12.0f) * s, cy + (y - 12.0f) * s);
            };
            auto kbBox = D2D1::RectF(p(3, 7).x, p(3, 7).y, p(21, 17).x, p(21, 17).y);
            m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(kbBox, 2.0f * s, 2.0f * s), brush, stroke);
            m_renderTarget->DrawLine(p(6, 11), p(8, 11), brush, stroke);
            m_renderTarget->DrawLine(p(11, 11), p(13, 11), brush, stroke);
            m_renderTarget->DrawLine(p(16, 11), p(18, 11), brush, stroke);
            m_renderTarget->DrawLine(p(8, 14), p(16, 14), brush, stroke);
            return;
        }
        case ToolbarCommand::RecordToggleSystemAudio: {
            CaptureVectorIcons::renderIcon(
                m_renderTarget.Get(), m_d2dFactory.Get(),
                button.boolParam ? CaptureIconId::ActionToggleSpeaker : CaptureIconId::ActionToggleSpeakerMuted,
                rect, brush, scale);
            return;
        }
        case ToolbarCommand::RecordToggleMicrophone: {
            CaptureVectorIcons::renderIcon(
                m_renderTarget.Get(), m_d2dFactory.Get(),
                button.boolParam ? CaptureIconId::ActionToggleMic : CaptureIconId::ActionToggleMicMuted,
                rect, brush, scale);
            // 当用户显式锁定了特定外接/耳机麦克风（非系统默认）时，在右上角点缀微晶指示圆点
            if (button.intParam == 1 && m_renderTarget) {
                ComPtr<ID2D1SolidColorBrush> pinDotBrush;
                const D2D1_COLOR_F dotCol = button.boolParam
                    ? D2D1::ColorF(0.06f, 0.72f, 0.50f, 0.96f)
                    : D2D1::ColorF(0.23f, 0.51f, 0.96f, 0.80f);
                if (SUCCEEDED(m_renderTarget->CreateSolidColorBrush(dotCol, pinDotBrush.GetAddressOf())) && pinDotBrush) {
                    const D2D1_POINT_2F dotPt = D2D1::Point2F(rect.right - 5.2f * scale, rect.top + 6.2f * scale);
                    m_renderTarget->FillEllipse(D2D1::Ellipse(dotPt, 2.0f * scale, 2.0f * scale), pinDotBrush.Get());
                }
            }
            return;
        }
        case ToolbarCommand::RecordSelectMicSource: {
            const float halfW = 3.1f * scale;
            const float halfH = 1.65f * scale;
            const bool expanded = button.boolParam;
            const D2D1_POINT_2F pLeft  = D2D1::Point2F(cx - halfW, expanded ? (cy + halfH) : (cy - halfH));
            const D2D1_POINT_2F pMid   = D2D1::Point2F(cx,         expanded ? (cy - halfH) : (cy + halfH));
            const D2D1_POINT_2F pRight = D2D1::Point2F(cx + halfW, expanded ? (cy + halfH) : (cy - halfH));
            ComPtr<ID2D1StrokeStyle> roundStroke;
            if (m_d2dFactory) {
                D2D1_STROKE_STYLE_PROPERTIES sp = D2D1::StrokeStyleProperties(
                    D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
                    D2D1_LINE_JOIN_ROUND, 4.0f);
                m_d2dFactory->CreateStrokeStyle(sp, nullptr, 0, roundStroke.GetAddressOf());
            }
            m_renderTarget->DrawLine(pLeft, pMid, brush, 1.55f * scale, roundStroke.Get());
            m_renderTarget->DrawLine(pMid, pRight, brush, 1.55f * scale, roundStroke.Get());
            return;
        }
        case ToolbarCommand::RecordToggleSettingsMenu: {
            const float outerR = 5.6f * scale;
            const float innerR = 2.45f * scale;
            const float strokeW = 1.65f * scale;
            m_renderTarget->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), outerR, outerR), brush, strokeW);
            m_renderTarget->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), innerR, innerR), brush, 1.35f * scale);
            for (int t = 0; t < 6; ++t) {
                const float ang = static_cast<float>(t) * (3.14159265f / 3.0f);
                const float cs = std::cos(ang);
                const float sn = std::sin(ang);
                m_renderTarget->DrawLine(
                    D2D1::Point2F(cx + cs * (outerR - 0.3f * scale), cy + sn * (outerR - 0.3f * scale)),
                    D2D1::Point2F(cx + cs * (outerR + 2.1f * scale), cy + sn * (outerR + 2.1f * scale)),
                    brush, 1.9f * scale);
            }
            return;
        }
        case ToolbarCommand::ToggleCurvedTextMode: {
            const CaptureIconId iconId = (button.intParam == 1)
                ? CaptureIconId::PropCurvedText
                : CaptureIconId::ToolText;
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, rect, brush, scale);
            return;
        }
        case ToolbarCommand::ToggleTextFontDropdown: {
            if (!button.label.empty() && m_infoTextFormat) {
                const float textLeft = rect.left + 5.0f * scale;
                const D2D1_RECT_F textRect = D2D1::RectF(
                    textLeft, rect.top, (std::max)(textLeft, rect.right - 10.5f * scale), rect.bottom);
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                                      DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                                         m_infoTextFormat.Get(), textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            return;
        }
        case ToolbarCommand::ToggleTextStyleDropdown:
        case ToolbarCommand::ToggleArrowAppearanceDropdown: {
            // 30px 满尺寸正方形光学视口，彻底消除窄矩形触发 0.63 二次微缩的问题
            const float btnH = rect.bottom - rect.top;
            const float iconBoxSz = (std::min)(btnH * 0.94f, 30.0f * scale);
            const float iconCx = rect.left + 14.5f * scale;
            const D2D1_RECT_F iconRect = D2D1::RectF(
                iconCx - iconBoxSz * 0.5f, cy - iconBoxSz * 0.5f,
                iconCx + iconBoxSz * 0.5f, cy + iconBoxSz * 0.5f);
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                CaptureIconId::PropTextStyleMenu, iconRect, brush, scale);
            return;
        }
        case ToolbarCommand::ClearColorChannel: {
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                CaptureIconId::PropNoColor, rect, brush, scale);
            return;
        }
        case ToolbarCommand::ToggleArrowShadow: {
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                CaptureIconId::PropDropShadow, rect, brush, scale);
            return;
        }
        case ToolbarCommand::SelectColorChannel:
        case ToolbarCommand::SelectTextColorTarget: {
            // 方案二：饱满大尺寸属性色卡芯片（左侧 18x18 光学满格视觉区，右侧清晰留给 ▾ 下拉箭头）
            const float chipCx = button.hasDropdown
                ? (rect.left + (rect.right - rect.left - 8.5f * scale) * 0.5f + 1.0f * scale)
                : cx;
            const bool enabled = button.boolParam;
            const MarkupColor col = button.color;
            const float colAlpha = (col.a > 0) ? (col.a / 255.0f) : 1.0f;
            const float colLum = (0.299f * col.r + 0.587f * col.g + 0.114f * col.b) / 255.0f;

            ComPtr<ID2D1SolidColorBrush> trueColorBr, slashRedBr, offGrayBr, contrastRimBr, checkerLightBr, checkerDarkBr;
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(col.r / 255.0f, col.g / 255.0f, col.b / 255.0f, colAlpha),
                trueColorBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(0.94f, 0.27f, 0.27f, 0.96f),
                slashRedBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(0.55f, 0.60f, 0.68f, 0.58f),
                offGrayBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                colLum > 0.78f ? D2D1::ColorF(0.12f, 0.16f, 0.24f, 0.42f) : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.32f),
                contrastRimBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.92f, 0.94f, 0.97f, 0.85f), checkerLightBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.72f, 0.76f, 0.82f, 0.85f), checkerDarkBr.GetAddressOf());

            auto drawCheckerboardInRect = [&](const D2D1_RECT_F& box, float cell) {
                if (!checkerLightBr || !checkerDarkBr) return;
                m_renderTarget->PushAxisAlignedClip(box, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                m_renderTarget->FillRectangle(box, checkerLightBr.Get());
                int row = 0;
                for (float y = box.top; y < box.bottom; y += cell, ++row) {
                    int colIdx = 0;
                    for (float x = box.left; x < box.right; x += cell, ++colIdx) {
                        if (((row + colIdx) & 1) == 1) {
                            m_renderTarget->FillRectangle(
                                D2D1::RectF(x, y, (std::min)(box.right, x + cell), (std::min)(box.bottom, y + cell)),
                                checkerDarkBr.Get());
                        }
                    }
                }
                m_renderTarget->PopAxisAlignedClip();
            };

            auto drawRedSlash = [&](const D2D1_RECT_F& box) {
                if (!slashRedBr) return;
                const float pad = 2.0f * scale;
                m_renderTarget->DrawLine(
                    D2D1::Point2F(box.left + pad, box.bottom - pad),
                    D2D1::Point2F(box.right - pad, box.top + pad),
                    slashRedBr.Get(), 2.0f * scale);
            };

            // 1. 矩形/椭圆双独立色卡：[边框粗空心框 ▾] 与 [填充实心大色卡 ▾]
            if (button.command == ToolbarCommand::SelectColorChannel && button.tool != MarkupTool::Arrow) {
                const float half = 8.4f * scale;
                const D2D1_RECT_F box = D2D1::RectF(chipCx - half, cy - half, chipCx + half, cy + half);
                const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(box, 3.8f * scale, 3.8f * scale);

                if (button.intParam == 0) {
                    // 边框色卡：饱满 3.2px 真色粗空心圆角框（关闭态为柔和灰框 + 醒目 45° 红斜杠）
                    if (enabled && trueColorBr) {
                        const float sw = 3.0f * scale;
                        const D2D1_RECT_F midBox = D2D1::RectF(box.left + sw * 0.45f, box.top + sw * 0.45f,
                                                               box.right - sw * 0.45f, box.bottom - sw * 0.45f);
                        const D2D1_ROUNDED_RECT midRR = D2D1::RoundedRect(midBox, 3.0f * scale, 3.0f * scale);
                        m_renderTarget->DrawRoundedRectangle(midRR, trueColorBr.Get(), sw);
                        if ((colLum > 0.78f || colLum < 0.16f) && contrastRimBr) {
                            m_renderTarget->DrawRoundedRectangle(rr, contrastRimBr.Get(), 0.85f * scale);
                        }
                    } else {
                        if (offGrayBr) m_renderTarget->DrawRoundedRectangle(rr, offGrayBr.Get(), 1.7f * scale);
                        drawRedSlash(box);
                    }
                } else {
                    // 填充色卡：饱满 16.8x16.8 透明棋盘格底衬 + 真色实心大色块（关闭态棋盘格框 + 红斜杠）
                    drawCheckerboardInRect(box, 4.2f * scale);
                    if (enabled && trueColorBr) {
                        m_renderTarget->FillRoundedRectangle(rr, trueColorBr.Get());
                        if (contrastRimBr) {
                            m_renderTarget->DrawRoundedRectangle(rr, contrastRimBr.Get(), 0.9f * scale);
                        }
                    } else {
                        if (offGrayBr) m_renderTarget->DrawRoundedRectangle(rr, offGrayBr.Get(), 1.3f * scale);
                        drawRedSlash(box);
                    }
                }
                return;
            }

            // 2. 文字四独立属性色卡：[字色A ▾] [描边A ▾] [外框/曲线底线 ▾] [填充 ▾]
            if (button.command == ToolbarCommand::SelectTextColorTarget) {
                const auto target = static_cast<TextColorTarget>(button.intParam);
                const float half = 8.4f * scale;
                const D2D1_RECT_F box = D2D1::RectF(chipCx - half, cy - half, chipCx + half, cy + half);
                const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(box, 3.8f * scale, 3.8f * scale);

                if (target == TextColorTarget::BoxFill) {
                    // 文字背景填充：饱满 16.8x16.8 真色实心大色卡（彻底消灭偏小油漆桶）
                    drawCheckerboardInRect(box, 4.2f * scale);
                    if (enabled && trueColorBr) {
                        m_renderTarget->FillRoundedRectangle(rr, trueColorBr.Get());
                        if (contrastRimBr) {
                            m_renderTarget->DrawRoundedRectangle(rr, contrastRimBr.Get(), 0.9f * scale);
                        }
                    } else {
                        if (offGrayBr) m_renderTarget->DrawRoundedRectangle(rr, offGrayBr.Get(), 1.3f * scale);
                        drawRedSlash(box);
                    }
                    return;
                }

                if (target == TextColorTarget::BoxBorder) {
                    if (button.tooltipHint == L"curved") {
                        // 曲线底线色卡：饱满弧线 + 两端圆点
                        const D2D1_RECT_F iconBox = D2D1::RectF(chipCx - 11.5f * scale, cy - 11.5f * scale,
                                                                chipCx + 11.5f * scale, cy + 11.5f * scale);
                        ID2D1Brush* lineBr = (enabled && trueColorBr)
                            ? static_cast<ID2D1Brush*>(trueColorBr.Get())
                            : static_cast<ID2D1Brush*>(offGrayBr ? offGrayBr.Get() : brush);
                        CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                            CaptureIconId::PropCurvePathLine, iconBox, lineBr, scale);
                        if (!enabled) drawRedSlash(box);
                    } else {
                        // 文字外框色卡：饱满 16.8x16.8 真色外框 + 内部两道清晰文本横线
                        if (enabled && trueColorBr) {
                            m_renderTarget->DrawRoundedRectangle(rr, trueColorBr.Get(), 2.3f * scale);
                            if ((colLum > 0.78f || colLum < 0.16f) && contrastRimBr) {
                                const D2D1_RECT_F outerB = D2D1::RectF(box.left - 0.8f * scale, box.top - 0.8f * scale,
                                                                       box.right + 0.8f * scale, box.bottom + 0.8f * scale);
                                m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(outerB, 4.4f * scale, 4.4f * scale),
                                                                     contrastRimBr.Get(), 0.75f * scale);
                            }
                            if (offGrayBr) {
                                m_renderTarget->DrawLine(D2D1::Point2F(chipCx - 4.4f * scale, cy - 1.8f * scale),
                                                         D2D1::Point2F(chipCx + 4.4f * scale, cy - 1.8f * scale),
                                                         offGrayBr.Get(), 1.4f * scale);
                                m_renderTarget->DrawLine(D2D1::Point2F(chipCx - 4.4f * scale, cy + 2.2f * scale),
                                                         D2D1::Point2F(chipCx + 2.4f * scale, cy + 2.2f * scale),
                                                         offGrayBr.Get(), 1.4f * scale);
                            }
                        } else {
                            if (offGrayBr) m_renderTarget->DrawRoundedRectangle(rr, offGrayBr.Get(), 1.6f * scale);
                            drawRedSlash(box);
                        }
                    }
                    return;
                }

                // TextColor (字色 A) 与 Outline (描边双层 A)
                const bool isOutline = (target == TextColorTarget::Outline);
                const D2D1_RECT_F glyphRect = D2D1::RectF(
                    chipCx - 11.2f * scale, rect.top - 0.8f * scale,
                    chipCx + 11.2f * scale, rect.bottom - 4.5f * scale);

                const float prevOp = brush->GetOpacity();
                if (!enabled) {
                    brush->SetOpacity(prevOp * 0.45f);
                }
                CaptureVectorIcons::renderIcon(
                    m_renderTarget.Get(), m_d2dFactory.Get(),
                    isOutline ? CaptureIconId::PropTextOutline : CaptureIconId::PropTextColorA,
                    glyphRect, brush, scale);
                brush->SetOpacity(prevOp);

                // 底部饱满 3.6px 真实色条（Auto 显示黑白双拼条，关闭态显示柔和红斜杠）
                const float barW = 16.0f * scale;
                const float barH = 3.5f * scale;
                const float barL = chipCx - barW * 0.5f;
                const float barT = rect.bottom - 5.0f * scale;
                const D2D1_RECT_F barRc = D2D1::RectF(barL, barT, barL + barW, barT + barH);
                const D2D1_ROUNDED_RECT barRr = D2D1::RoundedRect(barRc, 1.75f * scale, 1.75f * scale);

                if (!enabled) {
                    drawRedSlash(box);
                } else if (isOutline && col.isAuto()) {
                    ComPtr<ID2D1SolidColorBrush> darkHalf, lightHalf;
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.08f, 0.10f, 0.14f, 0.96f), darkHalf.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.98f, 0.98f, 1.0f, 0.96f), lightHalf.GetAddressOf());
                    if (darkHalf && lightHalf) {
                        m_renderTarget->FillRectangle(D2D1::RectF(barL, barT, chipCx, barT + barH), darkHalf.Get());
                        m_renderTarget->FillRectangle(D2D1::RectF(chipCx, barT, barL + barW, barT + barH), lightHalf.Get());
                        if (offGrayBr) m_renderTarget->DrawRoundedRectangle(barRr, offGrayBr.Get(), 0.75f * scale);
                    }
                } else if (trueColorBr) {
                    m_renderTarget->FillRoundedRectangle(barRr, trueColorBr.Get());
                    if ((colLum > 0.78f || colLum < 0.18f) && contrastRimBr) {
                        m_renderTarget->DrawRoundedRectangle(barRr, contrastRimBr.Get(), 0.75f * scale);
                    }
                }
                return;
            }

            // 3. 兼容箭头工具 SelectColorChannel
            const CaptureIconId arrowIcon = (button.intParam == 1)
                ? CaptureIconId::PropBorderFrame
                : CaptureIconId::ToolArrow;
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), arrowIcon, rect, brush, scale);
            return;
        }
        default: {
            // 防御性兜底：若未来新增带文字的按钮漏写渲染分支，至少清晰渲染文本而不沉默呈现空白框
            if (!button.label.empty() && m_infoTextFormat) {
                const float textLeft = rect.left + 4.0f * scale;
                const float rightInset = button.hasDropdown ? 10.0f * scale : 4.0f * scale;
                const D2D1_RECT_F textRect = D2D1::RectF(
                    textLeft, rect.top, (std::max)(textLeft, rect.right - rightInset), rect.bottom);
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                                      DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                                         m_infoTextFormat.Get(), textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            break;
        }
    }
}

void CaptureRenderer::drawGlassPanel(const D2D1_RECT_F& rect, float radius, bool seeThrough) {
    (void)seeThrough;
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), rect, radius, FloatingGlassBar::isEffectiveDarkMode());
}

void CaptureRenderer::drawFloatingToast(const CaptureState& state) {
    const DWORD now = GetTickCount();
    const bool adding = state.collage.ctrlHeld && state.canStartCollage() &&
        !state.toolbarCustomizer.visible && !state.isAdjustingSelection && !state.isDraggingToolbar;
    if (!m_renderTarget || (!adding && (state.loupeToastMessage.empty() ||
        state.loupeToastUntil == 0 || now >= state.loupeToastUntil))) return;

    const float scale = (state.dpiScale > 0.0f) ? state.dpiScale : 1.0f;
    const bool isDark = FloatingGlassBar::isEffectiveDarkMode();
    IDWriteTextFormat* toastFmt = m_hudPrimaryFormat ? m_hudPrimaryFormat.Get() : m_infoTextFormat.Get();
    const std::wstring cleanMsg = adding
        ? std::wstring(tools3000::core::trWCstr(L"多区拼图", L"Collage")) + L"  ·  " +
              tools3000::core::trWCstr(L"在选区外拖动", L"Drag outside the selection")
        : std::wstring(tools3000::ui::ToastStyle::stripMachineStatusPrefix(state.loupeToastMessage));
    if (cleanMsg.empty()) {
        return;
    }

    // 1. 测量文本尺寸
    float textW = 140.0f * scale;
    float textH = 22.0f * scale;
    if (m_dwriteFactory && toastFmt) {
        ComPtr<IDWriteTextLayout> layout;
        if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
            cleanMsg.c_str(),
            static_cast<UINT32>(cleanMsg.size()),
            toastFmt, 1400.0f * scale, 100.0f * scale, layout.GetAddressOf())) && layout) {
            DWRITE_TEXT_METRICS metrics{};
            if (SUCCEEDED(layout->GetMetrics(&metrics))) {
                textW = metrics.widthIncludingTrailingWhitespace > metrics.width
                    ? metrics.widthIncludingTrailingWhitespace : metrics.width;
                textH = metrics.height;
            }
        }
    }

    // 2. 居中大气微晶浮岛几何布局
    const float padH = 22.0f * scale;
    const float padV = 10.0f * scale;
    const float dotZone = 18.0f * scale;
    const float toastW = (std::max)(textW + dotZone + padH * 2.0f, 148.0f * scale);
    const float toastH = (std::max)(textH + padV * 2.0f, 40.0f * scale);

    const auto rtSize = m_renderTarget->GetSize();
    D2D1_RECT_F monRect{}, workRect{};
    resolveMonitorBoundsInCanvas(
        static_cast<float>(state.currentCursor.x),
        static_cast<float>(state.currentCursor.y),
        rtSize, monRect, workRect);
    const D2D1_RECT_F hostRect =
        (workRect.right - workRect.left >= toastW + 24.0f * scale &&
         workRect.bottom - workRect.top >= toastH + 24.0f * scale)
        ? workRect
        : monRect;
    const float margin = 12.0f * scale;
    const float left = std::clamp(
        hostRect.left + ((hostRect.right - hostRect.left) - toastW) * 0.5f,
        hostRect.left + margin,
        (std::max)(hostRect.left + margin, hostRect.right - toastW - margin));
    float top = hostRect.top + 34.0f * scale;

    // 智能避让顶部尺寸胶囊、展开菜单与上移后的主/副工具栏，杜绝浮层 Toast 遮挡活动控件
    const bool hasSelNow = (state.state.load() == OverlayState::Selected ||
                            state.state.load() == OverlayState::Marking);
    auto pushDownIfOverlaps = [&](const D2D1_RECT_F& obs) {
        if (obs.right <= obs.left || obs.bottom <= obs.top) return;
        const bool xHit = (left < obs.right + 8.0f * scale) && (left + toastW > obs.left - 8.0f * scale);
        const bool yHit = (top < obs.bottom + 8.0f * scale) && (top + toastH > obs.top - 8.0f * scale);
        if (xHit && yHit) {
            top = obs.bottom + 10.0f * scale;
        }
    };
    if (hasSelNow) {
        for (int pass = 0; pass < 3; ++pass) {
            if (state.isLongImageMode()) pushDownIfOverlaps(state.longCanvas.topHeaderRect);
            pushDownIfOverlaps(state.sizeHudRect);
            if (state.isSizeMenuOpen) pushDownIfOverlaps(state.sizeMenuRect);
            pushDownIfOverlaps(state.primaryToolbarRect);
            pushDownIfOverlaps(state.secondaryToolbarRect);
            if (state.dropdownMenu.type != DropdownType::None) {
                pushDownIfOverlaps(state.dropdownMenu.menuRect);
                pushDownIfOverlaps(state.dropdownMenu.childMenuRect);
            }
            if (state.stylePopover.type != StylePopoverType::None) {
                pushDownIfOverlaps(state.stylePopover.popupRect);
            }
            if (state.sliderPopup.type != SliderPopupType::None) pushDownIfOverlaps(state.sliderPopup.popupRect);
            if (state.openSubmenu != SubmenuType::None) pushDownIfOverlaps(state.openSubmenuRect);
        }
        const float hostH = hostRect.bottom - hostRect.top;
        if (top + toastH > hostRect.top + hostH * 0.68f) {
            top = (std::max)(hostRect.top + margin, hostRect.bottom - toastH - 42.0f * scale);
        }
    }
    m_lastFloatingToastRect = D2D1::RectF(left, top, left + toastW, top + toastH);
    top = std::clamp(
        top,
        hostRect.top + margin,
        (std::max)(hostRect.top + margin, hostRect.bottom - toastH - margin));
    const auto toastRect = D2D1::RectF(left, top, left + toastW, top + toastH);
    const float cornerRadius = 12.0f * scale;

    // 3. 淡出透明度计算 (最后 300ms 线性淡出)
    const DWORD remaining = state.loupeToastUntil - now;
    float alpha = 1.0f;
    if (!adding && remaining < 300) {
        alpha = static_cast<float>(remaining) / 300.0f;
    }

    // 4. 使用 Direct2D Layer 实现全局平滑透明度合成
    ComPtr<ID2D1Layer> layer;
    bool pushedLayer = false;
    if (alpha < 0.999f && m_d2dFactory) {
        if (SUCCEEDED(m_renderTarget->CreateLayer(layer.GetAddressOf())) && layer) {
            m_renderTarget->PushLayer(
                D2D1::LayerParameters(D2D1::InfiniteRect(), nullptr,
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1::IdentityMatrix(),
                    alpha, nullptr, D2D1_LAYER_OPTIONS_NONE),
                layer.Get());
            pushedLayer = true;
        }
    }

    // 5. 绘制微晶玻璃浮岛底板
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), toastRect, cornerRadius, isDark);

    // 6. 左侧翡翠绿发光状态灯 + 高对比加粗微晶文字
    const float midY = (toastRect.top + toastRect.bottom) * 0.5f;
    const float contentW = dotZone + textW;
    const float startX = toastRect.left + (toastW - contentW) * 0.5f;

    ComPtr<ID2D1SolidColorBrush> dotGlowBrush, dotBrush, textBrush;
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.06f, 0.73f, 0.51f, 0.26f), dotGlowBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.13f, 0.85f, 0.60f, 1.0f), dotBrush.GetAddressOf());
    const auto textColor = isDark ? D2D1::ColorF(0.98f, 0.99f, 1.0f, 0.98f)
                                  : D2D1::ColorF(0.10f, 0.12f, 0.16f, 0.98f);
    m_renderTarget->CreateSolidColorBrush(textColor, textBrush.GetAddressOf());

    const D2D1_POINT_2F dotCenter = D2D1::Point2F(startX + 5.0f * scale, midY);
    if (dotGlowBrush) {
        m_renderTarget->FillEllipse(D2D1::Ellipse(dotCenter, 7.5f * scale, 7.5f * scale), dotGlowBrush.Get());
    }
    if (dotBrush) {
        m_renderTarget->FillEllipse(D2D1::Ellipse(dotCenter, 4.0f * scale, 4.0f * scale), dotBrush.Get());
    }

    if (toastFmt && textBrush) {
        TextFormatScope scope(toastFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        m_renderTarget->DrawTextW(
            cleanMsg.c_str(),
            static_cast<UINT32>(cleanMsg.size()),
            toastFmt,
            D2D1::RectF(startX + dotZone, toastRect.top, toastRect.right - 8.0f * scale, toastRect.bottom),
            textBrush.Get()
        );
    }

    if (pushedLayer) {
        m_renderTarget->PopLayer();
    }

    if (!adding && m_hwnd && now < state.loupeToastUntil) {
        InvalidateRect(m_hwnd, nullptr, FALSE);
    }
}

void CaptureRenderer::drawMarkupPreview(const D2D1_RECT_F& selectionRect, CaptureState& state) {
    if (!state.markupBaseReady || state.markup.elementCount() == 0 || !m_renderTarget) return;

    // 仅在标注内容变化时才重新合成并更新 4096px 分片 D2D 位图缓存，突破 16384px 单纹理上限且保持 60fps 零拷贝原地刷新
    if (m_markupCacheDirty || m_markupCacheTiles.empty()) {
        cv::Mat composite = state.markup.getCompositeImage(true, state.isManipulating);
        if (composite.empty()) return;

        cv::Mat bgra;
        if (composite.channels() == 3) {
            cv::cvtColor(composite, bgra, cv::COLOR_BGR2BGRA);
        } else if (composite.channels() == 4) {
            bgra = composite;
        } else {
            return;
        }

        if (!m_markupCacheTiles.empty() &&
            m_markupTilesW == bgra.cols &&
            m_markupTilesH == bgra.rows) {
            bool updatedInPlace = true;
            for (auto& tile : m_markupCacheTiles) {
                if (!tile.bitmap ||
                    tile.xOffset < 0 || tile.yOffset < 0 ||
                    tile.xOffset + tile.width > bgra.cols ||
                    tile.yOffset + tile.height > bgra.rows) {
                    updatedInPlace = false;
                    break;
                }
                cv::Mat slice = bgra(cv::Rect(tile.xOffset, tile.yOffset, tile.width, tile.height));
                if (!slice.isContinuous()) slice = slice.clone();
                if (FAILED(tile.bitmap->CopyFromMemory(nullptr, slice.data, static_cast<UINT32>(slice.step[0])))) {
                    updatedInPlace = false;
                    break;
                }
            }
            if (updatedInPlace) {
                m_markupCacheDirty = false;
            } else {
                m_markupCacheTiles.clear();
            }
        } else {
            m_markupCacheTiles.clear();
        }

        if (m_markupCacheTiles.empty()) {
            if (!rebuildBitmapTiles(bgra, D2D1_ALPHA_MODE_PREMULTIPLIED,
                                    m_markupCacheTiles, m_markupTilesW, m_markupTilesH)) {
                return;
            }
            m_markupCacheDirty = false;
        }
    }

    if (!m_markupCacheTiles.empty() && m_markupTilesW > 0 && m_markupTilesH > 0) {
        D2D1_RECT_F destRect = calculateMarkupDestRect(
            selectionRect, static_cast<UINT32>(m_markupTilesW), static_cast<UINT32>(m_markupTilesH));
        D2D1_RECT_F srcRect = calculateMarkupSrcRect(
            static_cast<UINT32>(m_markupTilesW), static_cast<UINT32>(m_markupTilesH));

        const float scale = (state.dpiScale > 0.0f ? state.dpiScale : 1.0f);
        float effectiveRadius = state.effectiveCornerRadius();
        float radius = effectiveRadius * (state.isLongImageMode() ? 1.0f : scale);
        const auto interpMode = (state.isLongImageMode() && std::abs(state.longCanvas.zoom - 1.0f) > 0.01f)
            ? D2D1_BITMAP_INTERPOLATION_MODE_LINEAR
            : D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR;

        auto drawMarkupAndDragSprite = [&]() {
            drawTiledRegion(m_markupCacheTiles, m_markupTilesW, m_markupTilesH, destRect, srcRect, interpMode);
            if (m_dragSpriteActive && m_dragSpriteBitmap && m_markupTilesW > 0 && m_markupTilesH > 0) {
                const float scaleX = (destRect.right - destRect.left) / static_cast<float>(m_markupTilesW);
                const float scaleY = (destRect.bottom - destRect.top) / static_cast<float>(m_markupTilesH);
                const float sx = destRect.left + (static_cast<float>(m_dragSpriteBaseBounds.x) + m_dragSpriteOffsetX) * scaleX;
                const float sy = destRect.top + (static_cast<float>(m_dragSpriteBaseBounds.y) + m_dragSpriteOffsetY) * scaleY;
                const float sw = static_cast<float>(m_dragSpriteBaseBounds.width) * scaleX;
                const float sh = static_cast<float>(m_dragSpriteBaseBounds.height) * scaleY;
                const D2D1_RECT_F spriteDst = D2D1::RectF(sx, sy, sx + sw, sy + sh);
                m_renderTarget->DrawBitmap(m_dragSpriteBitmap.Get(), spriteDst, 1.0f, interpMode);
            }
        };

        if (radius > 0.5f && m_d2dFactory) {
            auto rounded = D2D1::RoundedRect(destRect, radius, radius);
            ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
            if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(rounded, clipGeo.GetAddressOf())) && clipGeo) {
                if (!m_markupClipLayer) {
                    m_renderTarget->CreateLayer(m_markupClipLayer.GetAddressOf());
                }
                if (m_markupClipLayer) {
                    m_renderTarget->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), clipGeo.Get()), m_markupClipLayer.Get());
                    drawMarkupAndDragSprite();
                    m_renderTarget->PopLayer();
                } else {
                    drawMarkupAndDragSprite();
                }
            } else {
                drawMarkupAndDragSprite();
            }
        } else {
            drawMarkupAndDragSprite();
        }
    }

    // Figma / CleanShot X 级交互：当处于激活态的元素为矩形或矩形聚光灯时，在 Direct2D 层叠加动态微晶圆角手柄与 [ ╭ R ] 胶囊反馈
    if (state.activeElement && state.activeElement->isActive &&
        state.activeElement->supportsCornerRadiusHandles()) {
        const float handleScale = state.resolveMarkupHandleScale();
        cv::Rect bbox = state.activeElement->getBoundingBox();
        float destLeft = std::round(selectionRect.left);
        float destTop  = std::round(selectionRect.top);
        D2D1_RECT_F elemRect = D2D1::RectF(
            destLeft + static_cast<float>(bbox.x),
            destTop  + static_cast<float>(bbox.y),
            destLeft + static_cast<float>(bbox.x + bbox.width),
            destTop  + static_cast<float>(bbox.y + bbox.height)
        );
        bool isDragging = (state.isManipulating && state.dragHandle == HitArea::CornerRadius);
        POINT dragStartPt = state.isLongImageMode()
            ? state.screenToDocPoint(state.cornerDragStartPos)
            : state.cornerDragStartPos;
        POINT cursorPt = state.isLongImageMode()
            ? state.screenToDocPoint(state.currentCursor)
            : state.currentCursor;
        const bool isElemRotated = transform2d::isRotated(state.activeElement->rotationDeg);
        D2D1_MATRIX_3X2_F savedTransform{};
        if (isElemRotated) {
            m_renderTarget->GetTransform(&savedTransform);
            const D2D1_POINT_2F elemCenter = D2D1::Point2F(
                (elemRect.left + elemRect.right) * 0.5f,
                (elemRect.top + elemRect.bottom) * 0.5f);
            const cv::Point2f cPt(elemCenter.x, elemCenter.y);
            const cv::Point2f rotDragStart = transform2d::worldToLocal(
                cv::Point2f(static_cast<float>(dragStartPt.x), static_cast<float>(dragStartPt.y)),
                cPt, state.activeElement->rotationDeg);
            const cv::Point2f rotCursor = transform2d::worldToLocal(
                cv::Point2f(static_cast<float>(cursorPt.x), static_cast<float>(cursorPt.y)),
                cPt, state.activeElement->rotationDeg);
            dragStartPt = {static_cast<LONG>(std::lround(rotDragStart.x)), static_cast<LONG>(std::lround(rotDragStart.y))};
            cursorPt = {static_cast<LONG>(std::lround(rotCursor.x)), static_cast<LONG>(std::lround(rotCursor.y))};
            m_renderTarget->SetTransform(
                D2D1::Matrix3x2F::Rotation(state.activeElement->rotationDeg, elemCenter) * savedTransform);
        }
        drawCornerRadiusHandleVisual(
            elemRect,
            state.activeElement->cornerRadius,
            state.activeElement->cornerRadius,
            handleScale,
            isDragging,
            dragStartPt,
            cursorPt,
            40.0f,
            state.cornerDragIndex
        );
        if (isElemRotated) {
            m_renderTarget->SetTransform(savedTransform);
        }
    }
}

void CaptureRenderer::drawActiveMarkupPreview(const D2D1_RECT_F& selectionRect, CaptureState& state) {
    if (!state.isMarking || !m_renderTarget) return;

    float x1 = static_cast<float>(state.markupStart.x);
    float y1 = static_cast<float>(state.markupStart.y);
    float x2 = static_cast<float>(state.markupEnd.x);
    float y2 = static_cast<float>(state.markupEnd.y);

    if ((GetKeyState(VK_SHIFT) & 0x8000) != 0) {
        if (state.currentTool == MarkupTool::Rectangle || state.currentTool == MarkupTool::Ellipse ||
            state.currentTool == MarkupTool::Mosaic || state.currentTool == MarkupTool::Blur ||
            state.currentTool == MarkupTool::Highlight || state.currentTool == MarkupTool::Inpaint ||
            state.currentTool == MarkupTool::Spotlight || state.currentTool == MarkupTool::Watermark) {
            float w = std::abs(x2 - x1);
            float h = std::abs(y2 - y1);
            float side = std::max(w, h);
            x2 = x1 + (x2 >= x1 ? side : -side);
            y2 = y1 + (y2 >= y1 ? side : -side);
        } else if (state.currentTool == MarkupTool::Arrow || state.currentTool == MarkupTool::Line) {
            const float refX = (state.isDrawingMultiPointLine && !state.multiPointDocVertices.empty())
                ? static_cast<float>(state.multiPointDocVertices.back().x)
                : x1;
            const float refY = (state.isDrawingMultiPointLine && !state.multiPointDocVertices.empty())
                ? static_cast<float>(state.multiPointDocVertices.back().y)
                : y1;
            double dx = x2 - refX;
            double dy = y2 - refY;
            double dist = std::hypot(dx, dy);
            if (dist >= 1.0) {
                double angle = std::atan2(dy, dx);
                constexpr double step = 3.14159265358979323846 / 4.0;
                double snappedAngle = std::round(angle / step) * step;
                x2 = static_cast<float>(refX + dist * std::cos(snappedAngle));
                y2 = static_cast<float>(refY + dist * std::sin(snappedAngle));
            }
        }
    }

    auto rect = D2D1::RectF(std::min(x1, x2), std::min(y1, y2), std::max(x1, x2), std::max(y1, y2));
    const float strokeW = std::max(1.0f, static_cast<float>(state.currentStrokeWidth));
    ComPtr<ID2D1SolidColorBrush> activeColorBrush;
    const float liveAlpha = (state.currentColor.a > 0) ? (state.currentColor.a / 255.0f) : 1.0f;
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(state.currentColor.r / 255.0f,
                     state.currentColor.g / 255.0f,
                     state.currentColor.b / 255.0f,
                     liveAlpha),
        activeColorBrush.GetAddressOf());
    ID2D1Brush* toolBrush = activeColorBrush ? activeColorBrush.Get() : m_borderBrush.Get();

    ComPtr<ID2D1StrokeStyle> solidRoundStyle;
    if (m_d2dFactory) {
        D2D1_STROKE_STYLE_PROPERTIES solidRoundProps = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND, 4.0f,
            D2D1_DASH_STYLE_SOLID,
            0.0f);
        m_d2dFactory->CreateStrokeStyle(solidRoundProps, nullptr, 0, solidRoundStyle.GetAddressOf());
    }

    auto drawAdaptiveDashD2D = [&](const dash_geom::AdaptiveDashResult& dashRes, ID2D1Brush* br, float w) {
        if (!br) return;
        const float effW = (std::max)(1.0f, w);
        for (const auto& seg : dashRes.segments) {
            if (seg.empty()) continue;
            if (seg.size() == 1) {
                const float r = (std::max)(0.65f, effW * 0.54f);
                m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(seg[0].x, seg[0].y), r, r), br);
            } else if (seg.size() == 2) {
                m_renderTarget->DrawLine(
                    D2D1::Point2F(seg[0].x, seg[0].y),
                    D2D1::Point2F(seg[1].x, seg[1].y),
                    br, effW, solidRoundStyle.Get());
            } else if (m_d2dFactory) {
                ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                    ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                        sink->BeginFigure(D2D1::Point2F(seg[0].x, seg[0].y), D2D1_FIGURE_BEGIN_HOLLOW);
                        for (size_t i = 1; i < seg.size(); ++i) {
                            sink->AddLine(D2D1::Point2F(seg[i].x, seg[i].y));
                        }
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        m_renderTarget->DrawGeometry(geo.Get(), br, effW, solidRoundStyle.Get());
                    }
                }
            }
        }
        if (!dashRes.dots.empty()) {
            const float r = (std::max)(0.65f, effW * 0.54f);
            for (const auto& dp : dashRes.dots) {
                m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dp.x, dp.y), r, r), br);
            }
        }
    };

    auto drawPhaseLockedWavyD2D = [&](const std::vector<FloatPoint2D>& fpts, bool closed, ID2D1Brush* br, float w) {
        if (!br || fpts.size() < 2 || !m_d2dFactory) return;
        const auto wavy = dash_geom::solvePhaseLockedWavyPolyline(fpts, closed, (std::max)(1.0f, w));
        if (wavy.size() < 2) return;
        ComPtr<ID2D1PathGeometry> geo;
        if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
            ComPtr<ID2D1GeometrySink> sink;
            if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                sink->BeginFigure(D2D1::Point2F(wavy[0].x, wavy[0].y), D2D1_FIGURE_BEGIN_HOLLOW);
                for (size_t i = 1; i < wavy.size(); ++i) {
                    sink->AddLine(D2D1::Point2F(wavy[i].x, wavy[i].y));
                }
                sink->EndFigure(closed ? D2D1_FIGURE_END_CLOSED : D2D1_FIGURE_END_OPEN);
                sink->Close();
                m_renderTarget->DrawGeometry(geo.Get(), br, (std::max)(2.0f, w * 1.04f), solidRoundStyle.Get());
            }
        }
    };

    switch (state.currentTool) {
        case MarkupTool::Rectangle: {
            const float elemRad = std::max(0.0f, state.currentElementCornerRadius);
            const bool fillOn = state.currentFillMode;
            const bool borderOn = state.currentShapeBorderEnabled || !fillOn;
            if (fillOn) {
                ComPtr<ID2D1SolidColorBrush> fillBrush;
                const auto& fc = state.currentShapeFillColor;
                const float fa = (fc.a > 0) ? (fc.a / 255.0f) : 1.0f;
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(fc.r / 255.0f, fc.g / 255.0f, fc.b / 255.0f, fa * liveAlpha),
                    fillBrush.GetAddressOf());
                ID2D1Brush* useFillBr = fillBrush ? static_cast<ID2D1Brush*>(fillBrush.Get()) : toolBrush;
                if (elemRad > 0.5f) {
                    m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(rect, elemRad, elemRad), useFillBr);
                } else {
                    m_renderTarget->FillRectangle(rect, useFillBr);
                }
            }
            if (borderOn) {
                const float effBW = (std::max)(1.0f, strokeW);
                const float rw = rect.right - rect.left;
                const float rh = rect.bottom - rect.top;
                if (state.currentLineStyle == LineStyle::Solid) {
                    if (elemRad > 0.5f) {
                        m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(rect, elemRad, elemRad), toolBrush, effBW, solidRoundStyle.Get());
                    } else {
                        m_renderTarget->DrawRectangle(rect, toolBrush, effBW, solidRoundStyle.Get());
                    }
                } else if (state.currentLineStyle == LineStyle::Wavy) {
                    drawPhaseLockedWavyD2D(
                        dash_geom::buildRoundedRectFloatContour(rect.left, rect.top, rw, rh, elemRad, 10),
                        true, toolBrush, effBW);
                } else {
                    drawAdaptiveDashD2D(
                        dash_geom::solveRectAdaptiveDash(rect.left, rect.top, rw, rh, elemRad, effBW, state.currentLineStyle, 0.0f),
                        toolBrush, effBW);
                }
            }
            break;
        }

        case MarkupTool::Mosaic:
        case MarkupTool::Blur:
        case MarkupTool::Inpaint:
        case MarkupTool::Watermark: {
            if (state.currentTool != MarkupTool::Watermark &&
                state.effectFreehandMode &&
                !state.penPoints.empty()) {
                const float brushW = std::clamp(static_cast<float>(state.effectBrushWidth), 8.0f, 64.0f);
                ComPtr<ID2D1SolidColorBrush> strokeFill, strokeOutline;
                m_renderTarget->CreateSolidColorBrush(
                    (state.currentTool == MarkupTool::Inpaint)
                        ? D2D1::ColorF(0.16f, 0.80f, 0.56f, 0.36f)
                        : D2D1::ColorF(0.24f, 0.54f, 0.98f, 0.34f),
                    strokeFill.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(
                    (state.currentTool == MarkupTool::Inpaint)
                        ? D2D1::ColorF(0.10f, 0.72f, 0.48f, 0.85f)
                        : D2D1::ColorF(0.23f, 0.51f, 0.96f, 0.85f),
                    strokeOutline.GetAddressOf());
                if (state.penPoints.size() == 1) {
                    const D2D1_POINT_2F c = D2D1::Point2F(
                        selectionRect.left + static_cast<float>(state.penPoints[0].x),
                        selectionRect.top + static_cast<float>(state.penPoints[0].y));
                    if (strokeFill) m_renderTarget->FillEllipse(D2D1::Ellipse(c, brushW * 0.5f, brushW * 0.5f), strokeFill.Get());
                    if (strokeOutline) m_renderTarget->DrawEllipse(D2D1::Ellipse(c, brushW * 0.5f, brushW * 0.5f), strokeOutline.Get(), 1.2f);
                } else if (m_d2dFactory && strokeFill) {
                    ComPtr<ID2D1PathGeometry> geo;
                    if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                        ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                            sink->BeginFigure(D2D1::Point2F(
                                selectionRect.left + static_cast<float>(state.penPoints[0].x),
                                selectionRect.top + static_cast<float>(state.penPoints[0].y)), D2D1_FIGURE_BEGIN_HOLLOW);
                            for (size_t i = 1; i < state.penPoints.size(); ++i) {
                                sink->AddLine(D2D1::Point2F(
                                    selectionRect.left + static_cast<float>(state.penPoints[i].x),
                                    selectionRect.top + static_cast<float>(state.penPoints[i].y)));
                            }
                            sink->EndFigure(D2D1_FIGURE_END_OPEN);
                            sink->Close();
                            m_renderTarget->DrawGeometry(geo.Get(), strokeFill.Get(), brushW, solidRoundStyle.Get());
                        }
                    }
                }
                break;
            }
            ComPtr<ID2D1SolidColorBrush> boxFill;
            m_renderTarget->CreateSolidColorBrush(
                (state.currentTool == MarkupTool::Inpaint)
                    ? D2D1::ColorF(0.16f, 0.78f, 0.56f, 0.16f)
                    : D2D1::ColorF(0.20f, 0.52f, 0.96f, 0.14f),
                boxFill.GetAddressOf());
            if (boxFill) m_renderTarget->FillRectangle(rect, boxFill.Get());
            m_renderTarget->DrawRectangle(rect, m_borderBrush.Get(), 1.5f);
            break;
        }

        case MarkupTool::Spotlight: {
            const bool isEllipseSpot = state.currentSpotlightEllipse;
            const float elemRad = (!isEllipseSpot) ? std::max(0.0f, state.currentElementCornerRadius) : 0.0f;
            const float dimAlpha = std::clamp(state.currentSpotlightDimAlpha, 0.15f, 0.85f);

            bool hasExistingSpotlight = false;
            for (const auto& elem : state.markup.elements()) {
                if (elem && elem->tool == MarkupTool::Spotlight) {
                    hasExistingSpotlight = true;
                    break;
                }
            }

            if (m_d2dFactory && rect.right - rect.left >= 2.0f && rect.bottom - rect.top >= 2.0f) {
                ComPtr<ID2D1Geometry> litGeo;
                if (isEllipseSpot) {
                    ComPtr<ID2D1EllipseGeometry> ellGeo;
                    m_d2dFactory->CreateEllipseGeometry(
                        D2D1::Ellipse(D2D1::Point2F((x1 + x2) * 0.5f, (y1 + y2) * 0.5f),
                                      std::abs(x2 - x1) * 0.5f,
                                      std::abs(y2 - y1) * 0.5f),
                        ellGeo.GetAddressOf());
                    litGeo = ellGeo;
                } else if (elemRad > 0.5f) {
                    ComPtr<ID2D1RoundedRectangleGeometry> rrGeo;
                    m_d2dFactory->CreateRoundedRectangleGeometry(
                        D2D1::RoundedRect(rect, elemRad, elemRad), rrGeo.GetAddressOf());
                    litGeo = rrGeo;
                } else {
                    ComPtr<ID2D1RectangleGeometry> rGeo;
                    m_d2dFactory->CreateRectangleGeometry(rect, rGeo.GetAddressOf());
                    litGeo = rGeo;
                }

                if (!hasExistingSpotlight && litGeo) {
                    ComPtr<ID2D1RectangleGeometry> selGeo;
                    ComPtr<ID2D1PathGeometry> maskGeo;
                    if (SUCCEEDED(m_d2dFactory->CreateRectangleGeometry(selectionRect, selGeo.GetAddressOf())) && selGeo &&
                        SUCCEEDED(m_d2dFactory->CreatePathGeometry(maskGeo.GetAddressOf())) && maskGeo) {
                        ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(maskGeo->Open(sink.GetAddressOf())) && sink) {
                            selGeo->CombineWithGeometry(litGeo.Get(), D2D1_COMBINE_MODE_EXCLUDE, nullptr, sink.Get());
                            sink->Close();
                            ComPtr<ID2D1SolidColorBrush> dimBrush;
                            m_renderTarget->CreateSolidColorBrush(
                                D2D1::ColorF(0.0f, 0.0f, 0.0f, dimAlpha), dimBrush.GetAddressOf());
                            if (dimBrush) {
                                m_renderTarget->FillGeometry(maskGeo.Get(), dimBrush.Get());
                            }
                        }
                    }
                } else if (hasExistingSpotlight && litGeo && (m_screenBitmap || !m_screenTiles.empty())) {
                    // 画布已有聚光灯时，在当前新亮区内实时回填原图，实现多聚光灯并集亮区预览（兼容超长图瓦片流）
                    ComPtr<ID2D1Layer> litLayer;
                    if (SUCCEEDED(m_renderTarget->CreateLayer(litLayer.GetAddressOf())) && litLayer) {
                        m_renderTarget->PushLayer(
                            D2D1::LayerParameters(rect, litGeo.Get(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE),
                            litLayer.Get());
                        const float spotOffX = state.modelessPinEdit ? static_cast<float>(state.pinEditOrigin.x) : 0.0f;
                        const float spotOffY = state.modelessPinEdit ? static_cast<float>(state.pinEditOrigin.y) : 0.0f;
                        if (!m_screenTiles.empty()) {
                            const D2D1_RECT_F spotSrc = D2D1::RectF(
                                rect.left - spotOffX, rect.top - spotOffY,
                                rect.right - spotOffX, rect.bottom - spotOffY);
                            drawTiledRegion(
                                m_screenTiles, m_screenTilesW, m_screenTilesH,
                                rect, spotSrc,
                                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                        } else if (m_screenBitmap) {
                            auto bmpSz = m_screenBitmap->GetPixelSize();
                            m_renderTarget->DrawBitmap(
                                m_screenBitmap.Get(),
                                D2D1::RectF(spotOffX, spotOffY,
                                            spotOffX + static_cast<float>(bmpSz.width),
                                            spotOffY + static_cast<float>(bmpSz.height)),
                                1.0f,
                                D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
                        }
                        m_renderTarget->PopLayer();
                    }
                }
            }

            ComPtr<ID2D1SolidColorBrush> guideBrush;
            if (!state.currentSpotlightBorder) {
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.85f), guideBrush.GetAddressOf());
            }
            ID2D1Brush* rimBrush = state.currentSpotlightBorder
                ? toolBrush
                : (guideBrush ? static_cast<ID2D1Brush*>(guideBrush.Get()) : static_cast<ID2D1Brush*>(m_borderBrush.Get()));
            const float rimW = state.currentSpotlightBorder ? strokeW : 1.5f;

            if (isEllipseSpot) {
                const float ecx = (x1 + x2) * 0.5f;
                const float ecy = (y1 + y2) * 0.5f;
                const float erx = std::abs(x2 - x1) * 0.5f;
                const float ery = std::abs(y2 - y1) * 0.5f;
                if (!state.currentSpotlightBorder || state.currentLineStyle == LineStyle::Solid) {
                    m_renderTarget->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(ecx, ecy), erx, ery), rimBrush, rimW, solidRoundStyle.Get());
                } else if (state.currentLineStyle == LineStyle::Wavy) {
                    drawPhaseLockedWavyD2D(dash_geom::buildEllipseFloatContour(ecx, ecy, erx, ery, 0.0f), true, rimBrush, rimW);
                } else {
                    drawAdaptiveDashD2D(
                        dash_geom::solveClosedSmoothAdaptiveDash(
                            dash_geom::buildEllipseFloatContour(ecx, ecy, erx, ery, 0.0f),
                            rimW, state.currentLineStyle, 0.0f, 4),
                        rimBrush, rimW);
                }
            } else {
                const float rw = rect.right - rect.left;
                const float rh = rect.bottom - rect.top;
                if (!state.currentSpotlightBorder || state.currentLineStyle == LineStyle::Solid) {
                    if (elemRad > 0.5f) {
                        m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(rect, elemRad, elemRad), rimBrush, rimW, solidRoundStyle.Get());
                    } else {
                        m_renderTarget->DrawRectangle(rect, rimBrush, rimW, solidRoundStyle.Get());
                    }
                } else if (state.currentLineStyle == LineStyle::Wavy) {
                    drawPhaseLockedWavyD2D(
                        dash_geom::buildRoundedRectFloatContour(rect.left, rect.top, rw, rh, elemRad, 10),
                        true, rimBrush, rimW);
                } else {
                    drawAdaptiveDashD2D(
                        dash_geom::solveRectAdaptiveDash(rect.left, rect.top, rw, rh, elemRad, rimW, state.currentLineStyle, 0.0f),
                        rimBrush, rimW);
                }
            }
            break;
        }

        case MarkupTool::Highlight: {
            auto drawD2dHandDrawnRibbon = [&](const HandDrawnRibbon& ribbon) {
                if (!m_d2dFactory || ribbon.outline.size() < 3) return;
                ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                    ComPtr<ID2D1GeometrySink> sk;
                    if (SUCCEEDED(geo->Open(sk.GetAddressOf())) && sk) {
                        sk->SetFillMode(D2D1_FILL_MODE_WINDING);
                        sk->BeginFigure(D2D1::Point2F(ribbon.outline[0].x, ribbon.outline[0].y), D2D1_FIGURE_BEGIN_FILLED);
                        for (size_t i = 1; i < ribbon.outline.size(); ++i) {
                            sk->AddLine(D2D1::Point2F(ribbon.outline[i].x, ribbon.outline[i].y));
                        }
                        sk->EndFigure(D2D1_FIGURE_END_CLOSED);
                        sk->Close();
                        m_renderTarget->FillGeometry(geo.Get(), toolBrush);
                    }
                }
            };

            if (state.isTextMarkupStreaming && !state.liveTextMarkupPreviewSpans.empty()) {
                ComPtr<ID2D1SolidColorBrush> highlightBrush;
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(state.currentColor.r / 255.0f,
                                 state.currentColor.g / 255.0f,
                                 state.currentColor.b / 255.0f,
                                 0.38f),
                    highlightBrush.GetAddressOf());
                for (const auto& sp : state.liveTextMarkupPreviewSpans) {
                    if (sp.width <= 0 || sp.height <= 0) continue;
                    const float sx0 = selectionRect.left + static_cast<float>(sp.x);
                    const float sy0 = selectionRect.top + static_cast<float>(sp.y);
                    const float sx1 = sx0 + static_cast<float>(sp.width);
                    const float sy1 = sy0 + static_cast<float>(sp.height);
                    if (state.currentTextMarkupMode == TextMarkupMode::Highlight) {
                        const D2D1_RECT_F band = D2D1::RectF(sx0 - 1.8f, sy0 - 1.2f, sx1 + 1.8f, sy1 + 1.8f);
                        const float r = std::clamp(static_cast<float>(sp.height) * 0.16f, 2.2f, 4.2f);
                        if (highlightBrush) {
                            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(band, r, r), highlightBrush.Get());
                        }
                    } else if (state.currentTextMarkupMode == TextMarkupMode::WavyUnderline) {
                        float peerGap = 18.0f;
                        const bool hasBelow = HandDrawnStrokeGenerator::findNearestBelowSpanGap(
                            sp, state.liveTextMarkupPreviewSpans, peerGap);
                        const auto pl = HandDrawnStrokeGenerator::resolveAdaptiveWavyPlacement(
                            sy1, static_cast<float>(sp.height), peerGap, hasBelow, 0.0f);
                        drawD2dHandDrawnRibbon(
                            HandDrawnStrokeGenerator::buildWavyStroke(sx0, pl.baselineY, sx1, pl.baselineY,
                                                                      pl.strokeWidth, pl.amplitude, pl.halfWavelength, true));
                    } else {
                        float peerGap = 18.0f;
                        const bool hasBelow = HandDrawnStrokeGenerator::findNearestBelowSpanGap(
                            sp, state.liveTextMarkupPreviewSpans, peerGap);
                        const auto pl = HandDrawnStrokeGenerator::resolveAdaptiveStraightPlacement(
                            sy1, static_cast<float>(sp.height), peerGap, hasBelow, 0.0f);
                        drawD2dHandDrawnRibbon(
                            HandDrawnStrokeGenerator::buildStraightStroke(sx0, pl.baselineY, sx1, pl.baselineY,
                                                                          pl.strokeWidth, true, pl.straightBowMax));
                    }
                }
                break;
            }

            if (state.currentTextMarkupMode == TextMarkupMode::WavyUnderline) {
                const float sw = (std::max)(2.6f, static_cast<float>(state.currentStrokeWidth) * 1.08f);
                drawD2dHandDrawnRibbon(HandDrawnStrokeGenerator::buildWavyStroke(
                    x1, y1, x2, y2, sw,
                    std::clamp(sw * 1.15f + 1.4f, 2.8f, 9.5f),
                    std::clamp(sw * 3.8f + 7.5f, 13.5f, 32.0f), false));
                break;
            }
            if (state.currentTextMarkupMode == TextMarkupMode::StraightUnderline) {
                const float sw = (std::max)(3.0f, static_cast<float>(state.currentStrokeWidth) * 1.12f);
                drawD2dHandDrawnRibbon(HandDrawnStrokeGenerator::buildStraightStroke(x1, y1, x2, y2, sw, false));
                break;
            }

            ComPtr<ID2D1SolidColorBrush> highlightBrush;
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(state.currentColor.r / 255.0f,
                             state.currentColor.g / 255.0f,
                             state.currentColor.b / 255.0f,
                             0.38f),
                highlightBrush.GetAddressOf());

            if (state.currentTextMarkupMode == TextMarkupMode::Highlight &&
                !state.penPoints.empty() &&
                highlightBrush) {
                const float bandW = (std::max)(14.0f, static_cast<float>(state.currentStrokeWidth) * 3.5f);
                if (state.penPoints.size() == 1) {
                    const D2D1_POINT_2F c = D2D1::Point2F(
                        selectionRect.left + static_cast<float>(state.penPoints[0].x),
                        selectionRect.top + static_cast<float>(state.penPoints[0].y));
                    m_renderTarget->FillEllipse(D2D1::Ellipse(c, bandW * 0.5f, bandW * 0.5f), highlightBrush.Get());
                } else if (m_d2dFactory) {
                    ComPtr<ID2D1PathGeometry> geo;
                    if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                        ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                            sink->BeginFigure(
                                D2D1::Point2F(
                                    selectionRect.left + static_cast<float>(state.penPoints[0].x),
                                    selectionRect.top + static_cast<float>(state.penPoints[0].y)),
                                D2D1_FIGURE_BEGIN_HOLLOW);
                            for (size_t i = 1; i < state.penPoints.size(); ++i) {
                                sink->AddLine(D2D1::Point2F(
                                    selectionRect.left + static_cast<float>(state.penPoints[i].x),
                                    selectionRect.top + static_cast<float>(state.penPoints[i].y)));
                            }
                            sink->EndFigure(D2D1_FIGURE_END_OPEN);
                            sink->Close();
                            m_renderTarget->DrawGeometry(geo.Get(), highlightBrush.Get(), bandW, solidRoundStyle.Get());
                        }
                    }
                }
                break;
            }

            if (highlightBrush) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(rect, 3.0f, 3.0f), highlightBrush.Get());
            }
            break;
        }

        case MarkupTool::Line:
        case MarkupTool::Arrow: {
            const bool isMultiLinePreview =
                (state.currentTool == MarkupTool::Line &&
                 state.isDrawingMultiPointLine &&
                 !state.multiPointDocVertices.empty());
            const float dpiSnapScale = (state.dpiScale > 0.0f) ? state.dpiScale : 1.0f;
            bool snappedCloseLoop = false;
            if (isMultiLinePreview && state.multiPointDocVertices.size() >= 3) {
                const float startX = static_cast<float>(state.multiPointDocVertices.front().x);
                const float startY = static_cast<float>(state.multiPointDocVertices.front().y);
                if (std::hypot(x2 - startX, y2 - startY) <= 10.0f * dpiSnapScale) {
                    x2 = startX;
                    y2 = startY;
                    snappedCloseLoop = true;
                }
            }

            float dist = isMultiLinePreview ? 10.0f : std::hypot(x2 - x1, y2 - y1);
            if (dist >= 2.0f) {
                auto evalCatmullRom = [](const std::vector<D2D1_POINT_2F>& ctrl, int steps) -> std::vector<D2D1_POINT_2F> {
                    if (ctrl.size() < 3) return ctrl;
                    std::vector<D2D1_POINT_2F> ext(ctrl.size() + 2);
                    ext[0] = D2D1::Point2F(2.0f * ctrl[0].x - ctrl[1].x, 2.0f * ctrl[0].y - ctrl[1].y);
                    for (size_t i = 0; i < ctrl.size(); ++i) ext[i + 1] = ctrl[i];
                    ext.back() = D2D1::Point2F(2.0f * ctrl.back().x - ctrl[ctrl.size() - 2].x,
                                               2.0f * ctrl.back().y - ctrl[ctrl.size() - 2].y);
                    std::vector<D2D1_POINT_2F> out;
                    out.reserve((ctrl.size() - 1) * steps + 1);
                    for (size_t i = 1; i < ext.size() - 2; ++i) {
                        const auto& p0 = ext[i - 1];
                        const auto& p1 = ext[i];
                        const auto& p2 = ext[i + 1];
                        const auto& p3 = ext[i + 2];
                        const int limit = (i == ext.size() - 3) ? (steps + 1) : steps;
                        for (int s = 0; s < limit; ++s) {
                            float t = static_cast<float>(s) / static_cast<float>(steps);
                            float t2 = t * t;
                            float t3 = t2 * t;
                            float px = 0.5f * ((2.0f * p1.x) + (-p0.x + p2.x) * t +
                                               (2.0f * p0.x - 5.0f * p1.x + 4.0f * p2.x - p3.x) * t2 +
                                               (-p0.x + 3.0f * p1.x - 3.0f * p2.x + p3.x) * t3);
                            float py = 0.5f * ((2.0f * p1.y) + (-p0.y + p2.y) * t +
                                               (2.0f * p0.y - 5.0f * p1.y + 4.0f * p2.y - p3.y) * t2 +
                                               (-p0.y + 3.0f * p1.y - 3.0f * p2.y + p3.y) * t3);
                            out.push_back(D2D1::Point2F(px, py));
                        }
                    }
                    return out;
                };

                std::vector<D2D1_POINT_2F> pathPts;
                if (isMultiLinePreview) {
                    std::vector<FloatPoint2D> rawAnchors;
                    rawAnchors.reserve(state.multiPointDocVertices.size() + 1);
                    for (const auto& v : state.multiPointDocVertices) {
                        rawAnchors.push_back({static_cast<float>(v.x), static_cast<float>(v.y)});
                    }
                    if (std::hypot(x2 - rawAnchors.back().x, y2 - rawAnchors.back().y) >= 1.0f) {
                        rawAnchors.push_back({x2, y2});
                    }
                    if (state.currentSmoothCurve && rawAnchors.size() >= 2) {
                        const auto sampled = sampleCentripetalCatmullRom(rawAnchors, 3.5f);
                        pathPts.reserve(sampled.size());
                        for (const auto& sp : sampled) {
                            pathPts.push_back(D2D1::Point2F(sp.x, sp.y));
                        }
                    } else {
                        pathPts.reserve(rawAnchors.size());
                        for (const auto& sp : rawAnchors) {
                            pathPts.push_back(D2D1::Point2F(sp.x, sp.y));
                        }
                    }
                } else if (state.currentSmoothCurve && dist >= 6.0f) {
                    const float dx = x2 - x1;
                    const float dy = y2 - y1;
                    if (state.currentTool == MarkupTool::Arrow) {
                        float nx = -dy / dist;
                        float ny = dx / dist;
                        if (ny > 0.0f) {
                            nx = -nx;
                            ny = -ny;
                        }
                        const float arch = std::clamp(dist * 0.18f, 8.0f, 48.0f);
                        const float midX = (x1 + x2) * 0.5f + nx * arch;
                        const float midY = (y1 + y2) * 0.5f + ny * arch;
                        const float ctrlX = 2.0f * midX - 0.5f * (x1 + x2);
                        const float ctrlY = 2.0f * midY - 0.5f * (y1 + y2);
                        const int bSteps = 28;
                        pathPts.reserve(bSteps + 1);
                        for (int i = 0; i <= bSteps; ++i) {
                            const float t = static_cast<float>(i) / static_cast<float>(bSteps);
                            const float u = 1.0f - t;
                            pathPts.push_back(D2D1::Point2F(
                                u * u * x1 + 2.0f * u * t * ctrlX + t * t * x2,
                                u * u * y1 + 2.0f * u * t * ctrlY + t * t * y2));
                        }
                    } else {
                        const float nx = -dy / dist;
                        const float ny = dx / dist;
                        const float arch = std::clamp(dist * 0.14f, 4.0f, 32.0f);
                        D2D1_POINT_2F c1 = D2D1::Point2F(x1 + dx * 0.33f + nx * arch, y1 + dy * 0.33f + ny * arch);
                        D2D1_POINT_2F c2 = D2D1::Point2F(x1 + dx * 0.67f - nx * arch, y1 + dy * 0.67f - ny * arch);
                        pathPts = evalCatmullRom({ D2D1::Point2F(x1, y1), c1, c2, D2D1::Point2F(x2, y2) }, 10);
                    }
                } else {
                    pathPts = { D2D1::Point2F(x1, y1), D2D1::Point2F(x2, y2) };
                }

                auto drawMultiPointAnchorDots = [&]() {
                    if (!isMultiLinePreview) return;
                    ComPtr<ID2D1SolidColorBrush> dotCoreBrush;
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f), dotCoreBrush.GetAddressOf());
                    const float dotR = 3.6f * dpiSnapScale;
                    for (size_t idx = 0; idx < state.multiPointDocVertices.size(); ++idx) {
                        const D2D1_POINT_2F vp = D2D1::Point2F(
                            static_cast<float>(state.multiPointDocVertices[idx].x),
                            static_cast<float>(state.multiPointDocVertices[idx].y));
                        const float curR = (idx == 0 && snappedCloseLoop) ? (dotR * 1.45f) : dotR;
                        if (dotCoreBrush) {
                            m_renderTarget->FillEllipse(D2D1::Ellipse(vp, curR, curR), dotCoreBrush.Get());
                        }
                        m_renderTarget->DrawEllipse(D2D1::Ellipse(vp, curR, curR), toolBrush, 1.5f * dpiSnapScale);
                    }
                };

                auto drawPolylineD2D = [&](const std::vector<D2D1_POINT_2F>& pts,
                                           float startInset = 0.0f, float endInset = 0.0f,
                                           bool startGap = false, bool endGap = false) {
                    if (pts.size() < 2) return;
                    if (state.currentLineStyle == LineStyle::Solid) {
                        if (pts.size() == 2) {
                            m_renderTarget->DrawLine(pts[0], pts[1], toolBrush, strokeW, solidRoundStyle.Get());
                            return;
                        }
                        if (!m_d2dFactory) return;
                        ComPtr<ID2D1PathGeometry> geo;
                        if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                            ComPtr<ID2D1GeometrySink> sink;
                            if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                                sink->BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
                                for (size_t i = 1; i < pts.size(); ++i) {
                                    sink->AddLine(pts[i]);
                                }
                                sink->EndFigure(D2D1_FIGURE_END_OPEN);
                                sink->Close();
                                m_renderTarget->DrawGeometry(geo.Get(), toolBrush, strokeW, solidRoundStyle.Get());
                            }
                        }
                        return;
                    }
                    std::vector<FloatPoint2D> fpts;
                    fpts.reserve(pts.size());
                    for (const auto& p : pts) fpts.push_back({p.x, p.y});
                    if (state.currentLineStyle == LineStyle::Wavy) {
                        drawPhaseLockedWavyD2D(fpts, false, toolBrush, strokeW);
                    } else {
                        drawAdaptiveDashD2D(
                            dash_geom::solveOpenAdaptiveDash(fpts, strokeW, state.currentLineStyle,
                                                             startInset, endInset, startGap, endGap),
                            toolBrush, strokeW);
                    }
                };

                const bool useCaps = (state.currentTool == MarkupTool::Arrow) || state.currentLineArrowEnabled;
                if (!useCaps) {
                    if (pathPts.size() >= 2) {
                        drawPolylineD2D(pathPts);
                    }
                    drawMultiPointAnchorDots();
                    break;
                }
                if (pathPts.size() < 2) {
                    drawMultiPointAnchorDots();
                    break;
                }

                // 三种自定义轮廓箭头 120Hz Direct2D 实时预览（与 GDI+ 落盘 100% 共享 MarkupArrowGeometry.h SSOT 轮廓，松手零跳变）：
                //   - ArrowStyle::SweepFade     : 弧形渐隐扫掠箭头（3点二次贝塞尔，宽尾平滑收窄至飞翼箭头，沿轴线性 Alpha 渐隐）
                //   - ArrowStyle::CubicRibbon   : S 形双柄丝带燕尾箭头（4点三次贝塞尔，深 V 燕尾 + 防自交丝带 + 柔和投影 + 可选白边 + 双绿柄预览）
                //   - ArrowStyle::HollowTapered : PixPin 同款空心渐变锥形尖尾箭头（6 顶点闭合圆角描边，内部 100% 镂空透明）
                if (state.currentTool == MarkupTool::Arrow &&
                    (state.currentArrowStyle == ArrowStyle::SweepFade ||
                     state.currentArrowStyle == ArrowStyle::CubicRibbon ||
                     state.currentArrowStyle == ArrowStyle::HollowTapered) &&
                    m_d2dFactory && dist >= 1.5f) {
                    if (state.currentArrowStyle == ArrowStyle::HollowTapered) {
                        const float effThick = std::clamp(strokeW, 1.0f, 32.0f);
                        const auto mesh = arrow_geom::buildHollowTaperedArrowGeometry({x1, y1}, {x2, y2}, effThick);
                        if (mesh.valid) {
                            ComPtr<ID2D1PathGeometry> geo;
                            if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                                ComPtr<ID2D1GeometrySink> sink;
                                if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                                    sink->BeginFigure(D2D1::Point2F(mesh.vertices[0].x, mesh.vertices[0].y), D2D1_FIGURE_BEGIN_HOLLOW);
                                    for (size_t i = 1; i < mesh.vertices.size(); ++i) {
                                        sink->AddLine(D2D1::Point2F(mesh.vertices[i].x, mesh.vertices[i].y));
                                    }
                                    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                                    sink->Close();
                                }
                            }
                            if (geo) {
                                ComPtr<ID2D1StrokeStyle> roundStyle;
                                m_d2dFactory->CreateStrokeStyle(
                                    D2D1::StrokeStyleProperties(
                                        D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
                                        D2D1_LINE_JOIN_ROUND, 4.0f, D2D1_DASH_STYLE_SOLID, 0.0f),
                                    nullptr, 0, roundStyle.GetAddressOf());

                                const float rf = state.currentColor.r / 255.0f;
                                const float gf = state.currentColor.g / 255.0f;
                                const float bf = state.currentColor.b / 255.0f;
                                const float lum = 0.299f * rf + 0.587f * gf + 0.114f * bf;
                                const float borderW = (state.currentArrowOutlineWidth > 0)
                                    ? std::clamp(static_cast<float>(state.currentArrowOutlineWidth), 0.0f, 12.0f)
                                    : 0.0f;
                                const float bAlpha = (state.currentArrowOutlineColor.a > 0)
                                    ? (state.currentArrowOutlineColor.a / 255.0f)
                                    : 1.0f;
                                const D2D1_COLOR_F borderRgb = !state.currentArrowOutlineColor.isAuto()
                                    ? D2D1::ColorF(state.currentArrowOutlineColor.r / 255.0f,
                                                   state.currentArrowOutlineColor.g / 255.0f,
                                                   state.currentArrowOutlineColor.b / 255.0f, bAlpha * liveAlpha)
                                    : (lum > 0.78f
                                           ? D2D1::ColorF(30.0f / 255.0f, 41.0f / 255.0f, 59.0f / 255.0f, liveAlpha)
                                           : D2D1::ColorF(1.0f, 1.0f, 1.0f, liveAlpha));

                                if (state.currentArrowShadow) {
                                    ComPtr<ID2D1SolidColorBrush> shBr;
                                    m_renderTarget->CreateSolidColorBrush(
                                        D2D1::ColorF(12.0f / 255.0f, 18.0f / 255.0f, 30.0f / 255.0f, 0.28f * liveAlpha),
                                        shBr.GetAddressOf());
                                    if (shBr) {
                                        D2D1_MATRIX_3X2_F oldTx{};
                                        m_renderTarget->GetTransform(&oldTx);
                                        m_renderTarget->SetTransform(D2D1::Matrix3x2F::Translation(2.0f, 3.0f) * oldTx);
                                        const float shW = effThick + (borderW > 0.05f ? borderW * 2.0f : 0.0f);
                                        m_renderTarget->DrawGeometry(geo.Get(), shBr.Get(), shW, roundStyle.Get());
                                        m_renderTarget->SetTransform(oldTx);
                                    }
                                }
                                if (borderW > 0.05f) {
                                    ComPtr<ID2D1SolidColorBrush> bBr;
                                    if (SUCCEEDED(m_renderTarget->CreateSolidColorBrush(borderRgb, bBr.GetAddressOf())) && bBr) {
                                        m_renderTarget->DrawGeometry(geo.Get(), bBr.Get(), effThick + borderW * 2.0f, roundStyle.Get());
                                    }
                                }
                                m_renderTarget->DrawGeometry(geo.Get(), toolBrush, effThick, roundStyle.Get());
                            }
                        }
                        break;
                    }
                    if (dist < 4.0f) {
                        break;
                    }
                    const float effThick = (std::max)(2.0f, strokeW);
                    const float rf = state.currentColor.r / 255.0f;
                    const float gf = state.currentColor.g / 255.0f;
                    const float bf = state.currentColor.b / 255.0f;
                    const float lum = 0.299f * rf + 0.587f * gf + 0.114f * bf;
                    const float borderW = (state.currentArrowOutlineWidth > 0)
                        ? std::clamp(static_cast<float>(state.currentArrowOutlineWidth), 0.0f, 12.0f)
                        : 0.0f;
                    const float bAlpha = (state.currentArrowOutlineColor.a > 0)
                        ? (state.currentArrowOutlineColor.a / 255.0f)
                        : 1.0f;
                    const D2D1_COLOR_F borderRgb = !state.currentArrowOutlineColor.isAuto()
                        ? D2D1::ColorF(state.currentArrowOutlineColor.r / 255.0f,
                                       state.currentArrowOutlineColor.g / 255.0f,
                                       state.currentArrowOutlineColor.b / 255.0f, bAlpha * liveAlpha)
                        : (lum > 0.78f
                               ? D2D1::ColorF(30.0f / 255.0f, 41.0f / 255.0f, 59.0f / 255.0f, liveAlpha)
                               : D2D1::ColorF(1.0f, 1.0f, 1.0f, liveAlpha));

                    auto buildPolyGeo = [&](const std::vector<FloatPoint2D>& poly) -> ComPtr<ID2D1PathGeometry> {
                        ComPtr<ID2D1PathGeometry> g;
                        if (poly.size() < 3) return g;
                        if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(g.GetAddressOf())) && g) {
                            ComPtr<ID2D1GeometrySink> s;
                            if (SUCCEEDED(g->Open(s.GetAddressOf())) && s) {
                                s->SetFillMode(D2D1_FILL_MODE_WINDING);
                                s->BeginFigure(D2D1::Point2F(poly[0].x, poly[0].y), D2D1_FIGURE_BEGIN_FILLED);
                                for (size_t i = 1; i < poly.size(); ++i) {
                                    s->AddLine(D2D1::Point2F(poly[i].x, poly[i].y));
                                }
                                s->EndFigure(D2D1_FIGURE_END_CLOSED);
                                s->Close();
                            }
                        }
                        return g;
                    };

                    ComPtr<ID2D1StrokeStyle> miterStyle;
                    m_d2dFactory->CreateStrokeStyle(
                        D2D1::StrokeStyleProperties(
                            D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_FLAT,
                            D2D1_LINE_JOIN_MITER, 3.0f, D2D1_DASH_STYLE_SOLID, 0.0f),
                        nullptr, 0, miterStyle.GetAddressOf());

                    if (state.currentArrowStyle == ArrowStyle::SweepFade) {
                        const auto cpts = arrow_geom::buildDefaultSweepFadeControlPoints({x1, y1}, {x2, y2});
                        const auto mesh = arrow_geom::buildSweepFadeArrowGeometry(cpts[0], cpts[1], cpts[2], effThick);
                        if (mesh.valid) {
                            auto geo = buildPolyGeo(mesh.outline);
                            if (geo) {
                                const D2D1_POINT_2F gStart = D2D1::Point2F(mesh.fadeStart.x, mesh.fadeStart.y);
                                const D2D1_POINT_2F gEnd = D2D1::Point2F(mesh.fadeEnd.x, mesh.fadeEnd.y);
                                auto makeFadeGrad = [&](float rC, float gC, float bC, float midA, float maxA) -> ComPtr<ID2D1LinearGradientBrush> {
                                    D2D1_GRADIENT_STOP stops[4] = {
                                        { 0.0f,               D2D1::ColorF(rC, gC, bC, 0.0f) },
                                        { 0.36f,              D2D1::ColorF(rC, gC, bC, midA) },
                                        { mesh.opaqueStopPos, D2D1::ColorF(rC, gC, bC, maxA) },
                                        { 1.0f,               D2D1::ColorF(rC, gC, bC, maxA) }
                                    };
                                    ComPtr<ID2D1GradientStopCollection> sc;
                                    ComPtr<ID2D1LinearGradientBrush> br;
                                    if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(stops, 4, sc.GetAddressOf())) && sc) {
                                        m_renderTarget->CreateLinearGradientBrush(
                                            D2D1::LinearGradientBrushProperties(gStart, gEnd), sc.Get(), br.GetAddressOf());
                                    }
                                    return br;
                                };
                                // 渐隐投影（默认关闭，仅用户开启箭头投影开关时绘制）
                                if (state.currentArrowShadow) {
                                    if (auto shGrad = makeFadeGrad(12.0f / 255.0f, 18.0f / 255.0f, 30.0f / 255.0f, 0.16f * liveAlpha, 0.28f * liveAlpha)) {
                                        D2D1_MATRIX_3X2_F oldTx{};
                                        m_renderTarget->GetTransform(&oldTx);
                                        m_renderTarget->SetTransform(D2D1::Matrix3x2F::Translation(2.0f, 2.8f) * oldTx);
                                        m_renderTarget->FillGeometry(geo.Get(), shGrad.Get());
                                        m_renderTarget->SetTransform(oldTx);
                                    }
                                }
                                // 渐隐可选白边
                                if (borderW > 0.05f) {
                                    if (auto bGrad = makeFadeGrad(borderRgb.r, borderRgb.g, borderRgb.b, 0.55f * borderRgb.a, borderRgb.a)) {
                                        m_renderTarget->DrawGeometry(geo.Get(), bGrad.Get(), borderW * 1.85f, miterStyle.Get());
                                    }
                                }
                                // 渐隐主体
                                if (auto fGrad = makeFadeGrad(rf, gf, bf, 0.56f * liveAlpha, liveAlpha)) {
                                    m_renderTarget->FillGeometry(geo.Get(), fGrad.Get());
                                }
                            }
                        }
                    } else {
                        const auto cpts = arrow_geom::buildDefaultCubicRibbonControlPoints({x1, y1}, {x2, y2});
                        const auto mesh = arrow_geom::buildCubicRibbonArrowGeometry(cpts[0], cpts[1], cpts[2], cpts[3], effThick);
                        if (mesh.valid) {
                            auto geo = buildPolyGeo(mesh.outline);
                            if (geo) {
                                ComPtr<ID2D1SolidColorBrush> bBr;
                                m_renderTarget->CreateSolidColorBrush(borderRgb, bBr.GetAddressOf());

                                if (state.currentArrowShadow) {
                                    ComPtr<ID2D1SolidColorBrush> shSoft, shCore;
                                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(10.0f / 255.0f, 15.0f / 255.0f, 28.0f / 255.0f, 0.14f * liveAlpha), shSoft.GetAddressOf());
                                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(10.0f / 255.0f, 15.0f / 255.0f, 28.0f / 255.0f, 0.24f * liveAlpha), shCore.GetAddressOf());
                                    D2D1_MATRIX_3X2_F oldTx{};
                                    m_renderTarget->GetTransform(&oldTx);
                                    if (shSoft) {
                                        m_renderTarget->SetTransform(D2D1::Matrix3x2F::Translation(3.2f, 4.4f) * oldTx);
                                        m_renderTarget->FillGeometry(geo.Get(), shSoft.Get());
                                    }
                                    if (shCore) {
                                        m_renderTarget->SetTransform(D2D1::Matrix3x2F::Translation(1.8f, 2.6f) * oldTx);
                                        m_renderTarget->FillGeometry(geo.Get(), shCore.Get());
                                    }
                                    m_renderTarget->SetTransform(oldTx);
                                }

                                if (borderW > 0.05f && bBr) {
                                    m_renderTarget->DrawGeometry(geo.Get(), bBr.Get(), borderW * 1.9f, miterStyle.Get());
                                }
                                m_renderTarget->FillGeometry(geo.Get(), toolBrush);

                                // 拖拽预览同步微现双绿柄切线暗示，松手即直接拖拽精调
                                ComPtr<ID2D1SolidColorBrush> guideBr, greenBr, whiteBr;
                                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.45f, 0.50f, 0.58f, 0.65f), guideBr.GetAddressOf());
                                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.45f, 0.88f, 0.28f, 0.96f), greenBr.GetAddressOf());
                                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f), whiteBr.GetAddressOf());
                                if (guideBr) {
                                    drawAdaptiveDashD2D(dash_geom::solveOpenAdaptiveDash({cpts[0], cpts[1]}, 1.0f, LineStyle::Dashed), guideBr.Get(), 1.0f);
                                    drawAdaptiveDashD2D(dash_geom::solveOpenAdaptiveDash({cpts[3], cpts[2]}, 1.0f, LineStyle::Dashed), guideBr.Get(), 1.0f);
                                }
                                const float hr = 4.2f * dpiSnapScale;
                                for (const auto& cp : {cpts[1], cpts[2]}) {
                                    const auto ell = D2D1::Ellipse(D2D1::Point2F(cp.x, cp.y), hr, hr);
                                    if (whiteBr) m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cp.x, cp.y), hr + 1.2f, hr + 1.2f), whiteBr.Get());
                                    if (greenBr) m_renderTarget->FillEllipse(ell, greenBr.Get());
                                }
                            }
                        }
                    }
                    break;
                }

                double totalLen = 0.0;
                for (size_t i = 1; i < pathPts.size(); ++i) {
                    totalLen += std::hypot(pathPts[i].x - pathPts[i - 1].x, pathPts[i].y - pathPts[i - 1].y);
                }
                const bool dualCaps = (state.currentStartCap != LineCapStyle::None && state.currentEndCap != LineCapStyle::None);
                const double maxHeadLen = dualCaps
                    ? (std::max)(4.0, (totalLen - static_cast<double>(strokeW) * 1.2) * 0.42)
                    : (totalLen * 0.45);
                double headLen = (std::max)(12.0, static_cast<double>(strokeW) * 3.5);
                if (maxHeadLen > 4.0 && headLen > maxHeadLen) headLen = maxHeadLen;
                const double lookbackDist = (std::min)(maxHeadLen, (std::max)(10.0, static_cast<double>(strokeW) * 3.0));
                ID2D1Brush* aBrush = toolBrush;

                auto drawCapPreview = [&](float tipX, float tipY, double a, LineCapStyle capStyle, float& outTrim) {
                    outTrim = 0.0f;
                    if (capStyle == LineCapStyle::None) return;
                    double cA = std::cos(a);
                    double sA = std::sin(a);
                    double nX = -sA;
                    double nY = cA;
                    D2D1_POINT_2F tip = D2D1::Point2F(tipX, tipY);
                    const float outlineW = (std::max)(1.0f, strokeW * 0.85f);

                    switch (capStyle) {
                        case LineCapStyle::None:
                            break;
                        case LineCapStyle::OpenArrow: {
                            double wingAngle = 3.14159265358979323846 / 6.0;
                            D2D1_POINT_2F w1 = D2D1::Point2F(static_cast<float>(tipX - headLen * std::cos(a - wingAngle)),
                                                             static_cast<float>(tipY - headLen * std::sin(a - wingAngle)));
                            D2D1_POINT_2F w2 = D2D1::Point2F(static_cast<float>(tipX - headLen * std::cos(a + wingAngle)),
                                                             static_cast<float>(tipY - headLen * std::sin(a + wingAngle)));
                            m_renderTarget->DrawLine(tip, w1, aBrush, strokeW);
                            m_renderTarget->DrawLine(tip, w2, aBrush, strokeW);
                            outTrim = 0.0f;
                            break;
                        }
                        case LineCapStyle::SolidTriangle:
                        case LineCapStyle::HollowTriangle: {
                            double triLen = (capStyle == LineCapStyle::HollowTriangle)
                                ? (std::max)(15.0, static_cast<double>(strokeW) * 3.8)
                                : headLen;
                            if (maxHeadLen > 4.0 && triLen > maxHeadLen) triLen = maxHeadLen;
                            double halfW = triLen * ((capStyle == LineCapStyle::HollowTriangle) ? 0.54 : 0.45);
                            D2D1_POINT_2F basePt = D2D1::Point2F(static_cast<float>(tipX - triLen * cA), static_cast<float>(tipY - triLen * sA));
                            D2D1_POINT_2F w1 = D2D1::Point2F(static_cast<float>(basePt.x + halfW * nX), static_cast<float>(basePt.y + halfW * nY));
                            D2D1_POINT_2F w2 = D2D1::Point2F(static_cast<float>(basePt.x - halfW * nX), static_cast<float>(basePt.y - halfW * nY));
                            ComPtr<ID2D1PathGeometry> headGeo;
                            if (m_d2dFactory && SUCCEEDED(m_d2dFactory->CreatePathGeometry(headGeo.GetAddressOf())) && headGeo) {
                                ComPtr<ID2D1GeometrySink> sink;
                                if (SUCCEEDED(headGeo->Open(sink.GetAddressOf())) && sink) {
                                    sink->BeginFigure(tip, capStyle == LineCapStyle::SolidTriangle ? D2D1_FIGURE_BEGIN_FILLED : D2D1_FIGURE_BEGIN_HOLLOW);
                                    sink->AddLine(w1);
                                    sink->AddLine(w2);
                                    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                                    sink->Close();
                                    if (capStyle == LineCapStyle::SolidTriangle) {
                                        m_renderTarget->FillGeometry(headGeo.Get(), aBrush);
                                    } else {
                                        m_renderTarget->DrawGeometry(headGeo.Get(), aBrush, outlineW);
                                    }
                                }
                            }
                            outTrim = (capStyle == LineCapStyle::HollowTriangle)
                                ? static_cast<float>(triLen + static_cast<double>(strokeW) * 0.45)
                                : static_cast<float>(triLen);
                            break;
                        }
                        case LineCapStyle::StealthArrow: {
                            double halfW = headLen * 0.55;
                            D2D1_POINT_2F w1 = D2D1::Point2F(static_cast<float>(tipX - headLen * cA + halfW * nX),
                                                             static_cast<float>(tipY - headLen * sA + halfW * nY));
                            D2D1_POINT_2F w2 = D2D1::Point2F(static_cast<float>(tipX - headLen * cA - halfW * nX),
                                                             static_cast<float>(tipY - headLen * sA - halfW * nY));
                            D2D1_POINT_2F notch = D2D1::Point2F(static_cast<float>(tipX - headLen * 0.65 * cA),
                                                                static_cast<float>(tipY - headLen * 0.65 * sA));
                            ComPtr<ID2D1PathGeometry> wingGeo;
                            if (m_d2dFactory && SUCCEEDED(m_d2dFactory->CreatePathGeometry(wingGeo.GetAddressOf())) && wingGeo) {
                                ComPtr<ID2D1GeometrySink> sink;
                                if (SUCCEEDED(wingGeo->Open(sink.GetAddressOf())) && sink) {
                                    sink->BeginFigure(tip, D2D1_FIGURE_BEGIN_FILLED);
                                    sink->AddLine(w1);
                                    sink->AddLine(notch);
                                    sink->AddLine(w2);
                                    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                                    sink->Close();
                                    m_renderTarget->FillGeometry(wingGeo.Get(), aBrush);
                                }
                            }
                            outTrim = static_cast<float>(headLen * 0.65);
                            break;
                        }
                        case LineCapStyle::SolidCircle: {
                            double rad = (std::max)(4.5, static_cast<double>(strokeW) * 1.45);
                            if (maxHeadLen > 4.0 && rad * 1.6 > maxHeadLen) rad = (std::max)(2.5, maxHeadLen / 1.6);
                            D2D1_POINT_2F center = D2D1::Point2F(static_cast<float>(tipX - rad * 0.6 * cA),
                                                                 static_cast<float>(tipY - rad * 0.6 * sA));
                            m_renderTarget->FillEllipse(D2D1::Ellipse(center, static_cast<float>(rad), static_cast<float>(rad)), aBrush);
                            outTrim = static_cast<float>(rad * 0.6);
                            break;
                        }
                        case LineCapStyle::HollowCircle: {
                            double rad = (std::max)(5.5, static_cast<double>(strokeW) * 1.65);
                            if (maxHeadLen > 4.0 && rad * 2.0 > maxHeadLen) rad = (std::max)(2.5, maxHeadLen * 0.5);
                            D2D1_POINT_2F center = D2D1::Point2F(static_cast<float>(tipX - rad * cA),
                                                                 static_cast<float>(tipY - rad * sA));
                            m_renderTarget->DrawEllipse(D2D1::Ellipse(center, static_cast<float>(rad), static_cast<float>(rad)), aBrush, outlineW);
                            outTrim = static_cast<float>(rad * 2.0 + static_cast<double>(strokeW) * 0.35);
                            break;
                        }
                        case LineCapStyle::SolidDiamond:
                        case LineCapStyle::HollowDiamond: {
                            double dLen = headLen * ((capStyle == LineCapStyle::HollowDiamond) ? 1.05 : 0.96);
                            if (maxHeadLen > 4.0 && dLen > maxHeadLen) dLen = maxHeadLen;
                            double halfW = dLen * ((capStyle == LineCapStyle::HollowDiamond) ? 0.50 : 0.48);
                            D2D1_POINT_2F midPt = D2D1::Point2F(static_cast<float>(tipX - dLen * 0.5 * cA), static_cast<float>(tipY - dLen * 0.5 * sA));
                            D2D1_POINT_2F backPt = D2D1::Point2F(static_cast<float>(tipX - dLen * cA), static_cast<float>(tipY - dLen * sA));
                            D2D1_POINT_2F s1 = D2D1::Point2F(static_cast<float>(midPt.x + halfW * nX), static_cast<float>(midPt.y + halfW * nY));
                            D2D1_POINT_2F s2 = D2D1::Point2F(static_cast<float>(midPt.x - halfW * nX), static_cast<float>(midPt.y - halfW * nY));
                            ComPtr<ID2D1PathGeometry> diaGeo;
                            if (m_d2dFactory && SUCCEEDED(m_d2dFactory->CreatePathGeometry(diaGeo.GetAddressOf())) && diaGeo) {
                                ComPtr<ID2D1GeometrySink> sink;
                                if (SUCCEEDED(diaGeo->Open(sink.GetAddressOf())) && sink) {
                                    sink->BeginFigure(tip, capStyle == LineCapStyle::SolidDiamond ? D2D1_FIGURE_BEGIN_FILLED : D2D1_FIGURE_BEGIN_HOLLOW);
                                    sink->AddLine(s1);
                                    sink->AddLine(backPt);
                                    sink->AddLine(s2);
                                    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                                    sink->Close();
                                    if (capStyle == LineCapStyle::SolidDiamond) {
                                        m_renderTarget->FillGeometry(diaGeo.Get(), aBrush);
                                    } else {
                                        m_renderTarget->DrawGeometry(diaGeo.Get(), aBrush, outlineW);
                                    }
                                }
                            }
                            outTrim = (capStyle == LineCapStyle::HollowDiamond)
                                ? static_cast<float>(dLen + static_cast<double>(strokeW) * 0.35)
                                : static_cast<float>(dLen * 0.85);
                            break;
                        }
                        case LineCapStyle::BarStop: {
                            double barHalf = (std::max)(6.0, static_cast<double>(strokeW) * 2.1);
                            D2D1_POINT_2F b1 = D2D1::Point2F(static_cast<float>(tipX + barHalf * nX), static_cast<float>(tipY + barHalf * nY));
                            D2D1_POINT_2F b2 = D2D1::Point2F(static_cast<float>(tipX - barHalf * nX), static_cast<float>(tipY - barHalf * nY));
                            m_renderTarget->DrawLine(b1, b2, aBrush, strokeW);
                            outTrim = 0.0f;
                            break;
                        }
                    }
                };

                D2D1_POINT_2F startRef = pathPts[1];
                double acc = 0.0;
                for (size_t i = 1; i < pathPts.size(); ++i) {
                    acc += std::hypot(pathPts[i].x - pathPts[i - 1].x, pathPts[i].y - pathPts[i - 1].y);
                    startRef = pathPts[i];
                    if (acc >= lookbackDist) break;
                }
                const double startAngle = std::atan2(static_cast<double>(pathPts.front().y - startRef.y),
                                                     static_cast<double>(pathPts.front().x - startRef.x));

                D2D1_POINT_2F endRef = pathPts[pathPts.size() - 2];
                acc = 0.0;
                for (size_t i = pathPts.size() - 1; i > 0; --i) {
                    acc += std::hypot(pathPts[i].x - pathPts[i - 1].x, pathPts[i].y - pathPts[i - 1].y);
                    endRef = pathPts[i - 1];
                    if (acc >= lookbackDist) break;
                }
                const double endAngle = std::atan2(static_cast<double>(pathPts.back().y - endRef.y),
                                                   static_cast<double>(pathPts.back().x - endRef.x));

                float startTrim = 0.0f;
                float endTrim = 0.0f;
                drawCapPreview(pathPts.front().x, pathPts.front().y, startAngle, state.currentStartCap, startTrim);
                drawCapPreview(pathPts.back().x, pathPts.back().y, endAngle, state.currentEndCap, endTrim);

                if (state.currentLineStyle == LineStyle::Dashed ||
                    state.currentLineStyle == LineStyle::Dotted ||
                    state.currentLineStyle == LineStyle::DashDot) {
                    const auto sMet = dash_geom::computeCapTrimMetrics(state.currentStartCap, strokeW, maxHeadLen);
                    const auto eMet = dash_geom::computeCapTrimMetrics(state.currentEndCap, strokeW, maxHeadLen);
                    drawPolylineD2D(pathPts, sMet.dashedVisualEdge, eMet.dashedVisualEdge, sMet.dashedCleanGap, eMet.dashedCleanGap);
                } else {
                    std::vector<float> cumLen(pathPts.size(), 0.0f);
                    for (size_t i = 1; i < pathPts.size(); ++i) {
                        cumLen[i] = cumLen[i - 1] + std::hypot(pathPts[i].x - pathPts[i - 1].x, pathPts[i].y - pathPts[i - 1].y);
                    }
                    const float totF = cumLen.back();
                    if (totF > 1.0f && startTrim + endTrim < totF - 1.0f) {
                        const float tStart = std::clamp(startTrim, 0.0f, totF);
                        const float tEnd = std::clamp(totF - endTrim, tStart, totF);
                        auto sampleAt = [&](float targetDist) -> D2D1_POINT_2F {
                            for (size_t i = 1; i < pathPts.size(); ++i) {
                                if (cumLen[i] >= targetDist || i == pathPts.size() - 1) {
                                    const float segLen = cumLen[i] - cumLen[i - 1];
                                    const float ratio = (segLen > 1e-4f) ? std::clamp((targetDist - cumLen[i - 1]) / segLen, 0.0f, 1.0f) : 0.0f;
                                    return D2D1::Point2F(pathPts[i - 1].x + (pathPts[i].x - pathPts[i - 1].x) * ratio,
                                                         pathPts[i - 1].y + (pathPts[i].y - pathPts[i - 1].y) * ratio);
                                }
                            }
                            return pathPts.back();
                        };
                        std::vector<D2D1_POINT_2F> shaftPts;
                        shaftPts.push_back(sampleAt(tStart));
                        for (size_t i = 1; i + 1 < pathPts.size(); ++i) {
                            if (cumLen[i] > tStart + 0.5f && cumLen[i] < tEnd - 0.5f) {
                                shaftPts.push_back(pathPts[i]);
                            }
                        }
                        shaftPts.push_back(sampleAt(tEnd));
                        drawPolylineD2D(shaftPts);
                    }
                }
                drawMultiPointAnchorDots();
            }
            break;
        }

        case MarkupTool::Ellipse: {
            const float ecx = (x1 + x2) * 0.5f;
            const float ecy = (y1 + y2) * 0.5f;
            const float erx = std::abs(x2 - x1) * 0.5f;
            const float ery = std::abs(y2 - y1) * 0.5f;
            auto ell = D2D1::Ellipse(D2D1::Point2F(ecx, ecy), erx, ery);
            const bool fillOn = state.currentFillMode;
            const bool borderOn = state.currentShapeBorderEnabled || !fillOn;
            if (fillOn) {
                ComPtr<ID2D1SolidColorBrush> fillBrush;
                const auto& fc = state.currentShapeFillColor;
                const float fa = (fc.a > 0) ? (fc.a / 255.0f) : 1.0f;
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(fc.r / 255.0f, fc.g / 255.0f, fc.b / 255.0f, fa * liveAlpha),
                    fillBrush.GetAddressOf());
                ID2D1Brush* useFillBr = fillBrush ? static_cast<ID2D1Brush*>(fillBrush.Get()) : toolBrush;
                m_renderTarget->FillEllipse(ell, useFillBr);
            }
            if (borderOn) {
                const float effBW = (std::max)(1.0f, strokeW);
                if (state.currentLineStyle == LineStyle::Solid) {
                    m_renderTarget->DrawEllipse(ell, toolBrush, effBW, solidRoundStyle.Get());
                } else if (state.currentLineStyle == LineStyle::Wavy) {
                    drawPhaseLockedWavyD2D(dash_geom::buildEllipseFloatContour(ecx, ecy, erx, ery, 0.0f), true, toolBrush, effBW);
                } else {
                    drawAdaptiveDashD2D(
                        dash_geom::solveClosedSmoothAdaptiveDash(
                            dash_geom::buildEllipseFloatContour(ecx, ecy, erx, ery, 0.0f),
                            effBW, state.currentLineStyle, 0.0f, 4),
                        toolBrush, effBW);
                }
            }
            break;
        }

        case MarkupTool::Pen:
            if (state.penPoints.size() >= 2 && m_d2dFactory) {
                std::vector<D2D1_POINT_2F> previewPts;
                previewPts.reserve(state.penPoints.size());
                for (const auto& pt : state.penPoints) {
                    const D2D1_POINT_2F p = D2D1::Point2F(
                        selectionRect.left + static_cast<float>(pt.x),
                        selectionRect.top + static_cast<float>(pt.y));
                    if (previewPts.empty() ||
                        std::hypot(previewPts.back().x - p.x, previewPts.back().y - p.y) > 0.5f) {
                        previewPts.push_back(p);
                    }
                }
                if (state.currentSmoothCurve && previewPts.size() >= 3) {
                    std::vector<D2D1_POINT_2F> ext(previewPts.size() + 2);
                    ext[0] = D2D1::Point2F(2.0f * previewPts[0].x - previewPts[1].x,
                                           2.0f * previewPts[0].y - previewPts[1].y);
                    for (size_t i = 0; i < previewPts.size(); ++i) ext[i + 1] = previewPts[i];
                    ext.back() = D2D1::Point2F(2.0f * previewPts.back().x - previewPts[previewPts.size() - 2].x,
                                               2.0f * previewPts.back().y - previewPts[previewPts.size() - 2].y);
                    std::vector<D2D1_POINT_2F> smoothPts;
                    const int steps = 6;
                    smoothPts.reserve((previewPts.size() - 1) * steps + 1);
                    for (size_t i = 1; i < ext.size() - 2; ++i) {
                        const auto& p0 = ext[i - 1];
                        const auto& p1 = ext[i];
                        const auto& p2 = ext[i + 1];
                        const auto& p3 = ext[i + 2];
                        const int limit = (i == ext.size() - 3) ? (steps + 1) : steps;
                        for (int s = 0; s < limit; ++s) {
                            float t = static_cast<float>(s) / static_cast<float>(steps);
                            float t2 = t * t;
                            float t3 = t2 * t;
                            float px = 0.5f * ((2.0f * p1.x) + (-p0.x + p2.x) * t +
                                               (2.0f * p0.x - 5.0f * p1.x + 4.0f * p2.x - p3.x) * t2 +
                                               (-p0.x + 3.0f * p1.x - 3.0f * p2.x + p3.x) * t3);
                            float py = 0.5f * ((2.0f * p1.y) + (-p0.y + p2.y) * t +
                                               (2.0f * p0.y - 5.0f * p1.y + 4.0f * p2.y - p3.y) * t2 +
                                               (-p0.y + 3.0f * p1.y - 3.0f * p2.y + p3.y) * t3);
                            smoothPts.push_back(D2D1::Point2F(px, py));
                        }
                    }
                    previewPts = std::move(smoothPts);
                }
                if (previewPts.size() >= 2) {
                    if (state.currentLineStyle == LineStyle::Solid) {
                        ComPtr<ID2D1PathGeometry> penGeo;
                        if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(penGeo.GetAddressOf())) && penGeo) {
                            ComPtr<ID2D1GeometrySink> sink;
                            if (SUCCEEDED(penGeo->Open(sink.GetAddressOf())) && sink) {
                                sink->BeginFigure(previewPts[0], D2D1_FIGURE_BEGIN_HOLLOW);
                                for (size_t i = 1; i < previewPts.size(); ++i) {
                                    sink->AddLine(previewPts[i]);
                                }
                                sink->EndFigure(D2D1_FIGURE_END_OPEN);
                                sink->Close();
                                m_renderTarget->DrawGeometry(penGeo.Get(), toolBrush, strokeW, solidRoundStyle.Get());
                            }
                        }
                    } else {
                        std::vector<FloatPoint2D> fpts;
                        fpts.reserve(previewPts.size());
                        for (const auto& p : previewPts) fpts.push_back({p.x, p.y});
                        if (state.currentLineStyle == LineStyle::Wavy) {
                            drawPhaseLockedWavyD2D(fpts, false, toolBrush, strokeW);
                        } else {
                            drawAdaptiveDashD2D(
                                dash_geom::solveOpenAdaptiveDash(fpts, strokeW, state.currentLineStyle, 0.0f, 0.0f, false, false),
                                toolBrush, strokeW);
                        }
                    }
                }
            }
            break;

        case MarkupTool::Number: {
            const float baseDpi = (state.dpiScale > 0.0f) ? state.dpiScale : 1.0f;
            const float sizeFactor = resolveNumberSizeScale(static_cast<float>(state.currentStrokeWidth), state.currentNumberSizeScale);
            float scale = baseDpi * sizeFactor;
            float radius = kNumberBadgeBaseRadiusPx * scale;
            float dist = std::hypot(x2 - x1, y2 - y1);

            const float luminance = (0.299f * state.currentColor.r +
                                     0.587f * state.currentColor.g +
                                     0.114f * state.currentColor.b) / 255.0f;
            const bool isBrightColor = luminance > 0.72f;
            const bool fillBadge = state.currentFillMode;

            // 绘制起点序号标号徽章画刷与文字画刷（与 MarkupEngine 落盘效果 1:1 对齐，实时响应不透明度）
            ComPtr<ID2D1SolidColorBrush> accentBrush, bgBrush, ringBrush, badgeTextBrush;
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(state.currentColor.r / 255.0f, state.currentColor.g / 255.0f, state.currentColor.b / 255.0f, liveAlpha),
                accentBrush.GetAddressOf());
            if (fillBadge) {
                m_renderTarget->CreateSolidColorBrush(
                    isBrightColor ? D2D1::ColorF(15 / 255.0f, 23 / 255.0f, 42 / 255.0f, 0.30f * liveAlpha)
                                  : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.86f * liveAlpha),
                    ringBrush.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(
                    isBrightColor ? D2D1::ColorF(15 / 255.0f, 23 / 255.0f, 42 / 255.0f, liveAlpha)
                                  : D2D1::ColorF(1.0f, 1.0f, 1.0f, liveAlpha),
                    badgeTextBrush.GetAddressOf());
            } else {
                m_renderTarget->CreateSolidColorBrush(
                    isBrightColor ? D2D1::ColorF(15 / 255.0f, 23 / 255.0f, 42 / 255.0f, 0.86f * liveAlpha)
                                  : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.90f * liveAlpha),
                    bgBrush.GetAddressOf());
                badgeTextBrush = accentBrush;
            }
            ID2D1Brush* arrowBrush = accentBrush ? static_cast<ID2D1Brush*>(accentBrush.Get()) : static_cast<ID2D1Brush*>(m_borderBrush.Get());

            const bool hideLabel = state.currentNumberHideLabel;
            const int curNum = state.markup.currentNumber(state.currentNumberFormat);
            const std::wstring numStr = hideLabel
                ? std::wstring()
                : formatNumberBadgeLabel(curNum, state.currentNumberFormat);
            float halfW = radius;
            if (!hideLabel && state.currentNumberShape == NumberBadgeShape::RoundedSquare && numStr.size() > 1) {
                halfW = radius + static_cast<float>(numStr.size() - 1) * 4.8f * scale;
            }

            // 如果拖拽距离大于阈值 (10px)，实时绘制指向目标点的引出箭头
            if (dist >= 10.0f * baseDpi) {
                double angle = std::atan2(y2 - y1, x2 - x1);
                float numStrokeW = std::max(2.0f, 2.2f * scale);
                double headLen = std::max(11.0 * static_cast<double>(scale), 4.2 * numStrokeW);
                if (headLen > dist * 0.45) headLen = dist * 0.45;
                double cA = std::cos(angle), sA = std::sin(angle);
                double nX = -sA, nY = cA;
                double arrowHalfW = headLen * 0.45;
                D2D1_POINT_2F tip = D2D1::Point2F(x2, y2);
                D2D1_POINT_2F basePt = D2D1::Point2F(static_cast<float>(x2 - headLen * cA), static_cast<float>(y2 - headLen * sA));
                D2D1_POINT_2F w1 = D2D1::Point2F(static_cast<float>(basePt.x + arrowHalfW * nX), static_cast<float>(basePt.y + arrowHalfW * nY));
                D2D1_POINT_2F w2 = D2D1::Point2F(static_cast<float>(basePt.x - arrowHalfW * nX), static_cast<float>(basePt.y - arrowHalfW * nY));

                const double startReach = (state.currentNumberShape == NumberBadgeShape::RoundedSquare)
                    ? std::hypot(halfW * cA, radius * sA)
                    : static_cast<double>(radius);
                D2D1_POINT_2F lineStart = D2D1::Point2F(static_cast<float>(x1 + startReach * cA), static_cast<float>(y1 + startReach * sA));

                m_renderTarget->DrawLine(
                    lineStart,
                    basePt,
                    arrowBrush,
                    numStrokeW
                );

                ComPtr<ID2D1PathGeometry> headGeo;
                if (m_d2dFactory && SUCCEEDED(m_d2dFactory->CreatePathGeometry(headGeo.GetAddressOf())) && headGeo) {
                    ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(headGeo->Open(sink.GetAddressOf())) && sink) {
                        sink->BeginFigure(tip, D2D1_FIGURE_BEGIN_FILLED);
                        sink->AddLine(w1);
                        sink->AddLine(w2);
                        sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                        sink->Close();
                        m_renderTarget->FillGeometry(headGeo.Get(), arrowBrush);
                    }
                }
            }

            if (accentBrush) {
                const bool drawChrome = shouldDrawNumberBadgeChrome(hideLabel);
                const float hollowStrokeW = resolveNumberHollowStrokeWidth(scale, hideLabel);
                if (state.currentNumberShape == NumberBadgeShape::RoundedSquare) {
                    const float boxRad = std::max(5.5f * scale, radius * 0.42f);
                    auto sqBox = D2D1::RectF(x1 - halfW, y1 - radius, x1 + halfW, y1 + radius);
                    if (fillBadge) {
                        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(sqBox, boxRad, boxRad), accentBrush.Get());
                        if (drawChrome && ringBrush) {
                            m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(sqBox, boxRad, boxRad), ringBrush.Get(), 1.2f * scale);
                        }
                    } else {
                        if (drawChrome && bgBrush) {
                            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(sqBox, boxRad, boxRad), bgBrush.Get());
                        }
                        m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(sqBox, boxRad, boxRad), accentBrush.Get(), hollowStrokeW);
                    }
                } else {
                    auto circle = D2D1::Ellipse(D2D1::Point2F(x1, y1), radius, radius);
                    if (fillBadge) {
                        m_renderTarget->FillEllipse(circle, accentBrush.Get());
                        if (drawChrome && ringBrush) {
                            auto innerCircle = D2D1::Ellipse(D2D1::Point2F(x1, y1), radius - 1.0f * scale, radius - 1.0f * scale);
                            m_renderTarget->DrawEllipse(innerCircle, ringBrush.Get(), 1.5f * scale);
                        }
                    } else {
                        if (drawChrome && bgBrush) {
                            m_renderTarget->FillEllipse(circle, bgBrush.Get());
                        }
                        const float inset = drawChrome ? 1.0f * scale : hollowStrokeW * 0.5f;
                        const float drawR = (std::max)(0.5f, radius - inset);
                        auto ringCircle = D2D1::Ellipse(D2D1::Point2F(x1, y1), drawR, drawR);
                        m_renderTarget->DrawEllipse(ringCircle, accentBrush.Get(), hollowStrokeW);
                    }
                }
            }

            if (!hideLabel && badgeTextBrush) {
                IDWriteTextFormat* badgeFmt = (numStr.size() >= 3)
                    ? m_numberBadgeSmallFormat.Get()
                    : (numStr.size() == 2 ? m_numberBadgeMediumFormat.Get() : m_numberBadgeLargeFormat.Get());
                if (!badgeFmt) badgeFmt = m_infoTextFormat.Get();
                if (badgeFmt) {
                    TextFormatScope badgeScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                    m_renderTarget->DrawTextW(
                        numStr.c_str(), static_cast<UINT32>(numStr.size()),
                        badgeFmt,
                        D2D1::RectF(x1 - halfW, y1 - radius - 0.5f * scale, x1 + halfW, y1 + radius - 0.5f * scale),
                        badgeTextBrush.Get());
                }
            }
            break;
        }

        case MarkupTool::Magnifier: {
            if (!hasScreenContent() || !m_d2dFactory) break;
            const float scale = (state.dpiScale > 0.0f) ? state.dpiScale : 1.0f;
            const float sqrtScale = std::sqrt(scale);
            const float magScale = std::clamp(state.dynamicMagnifierScale, 1.5f, 6.0f);
            const float dragDist = std::hypot(x2 - x1, y2 - y1);
            const bool shiftHeld = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
            // 默认直接拖拽即进入零遮挡引出式详图放大；按住 Shift 拖拽则为原位同心自定义半径
            const bool isOffsetMode = !shiftHeld && (dragDist >= 10.0f * scale);

            const float srcCx = x1;
            const float srcCy = y1;
            const float r = (!isOffsetMode && shiftHeld && dragDist > 6.0f * scale)
                ? std::clamp(dragDist, 24.0f * scale, 420.0f)
                : std::max(28.0f * scale, static_cast<float>(state.dynamicMagnifierRadius) * scale);

            float dstCx = isOffsetMode ? x2 : x1;
            float dstCy = isOffsetMode ? y2 : y1;
            if (isOffsetMode) {
                const float margin = 4.0f * scale;
                const float minLx = selectionRect.left + r + margin;
                const float maxLx = selectionRect.right - r - margin;
                const float minLy = selectionRect.top + r + margin;
                const float maxLy = selectionRect.bottom - r - margin;
                dstCx = (minLx <= maxLx) ? std::clamp(dstCx, minLx, maxLx) : (selectionRect.left + selectionRect.right) * 0.5f;
                dstCy = (minLy <= maxLy) ? std::clamp(dstCy, minLy, maxLy) : (selectionRect.top + selectionRect.bottom) * 0.5f;
            }

            const float srcR = r / magScale;
            const D2D1_RECT_F srcRect = D2D1::RectF(srcCx - srcR, srcCy - srcR, srcCx + srcR, srcCy + srcR);
            const D2D1_RECT_F dstRect = D2D1::RectF(dstCx - r, dstCy - r, dstCx + r, dstCy + r);
            const bool isSquare = (state.currentMagnifierShape == NumberBadgeShape::RoundedSquare);
            const float cornerR = std::clamp(r * 0.28f, 8.0f * scale, 32.0f * scale);
            const float rimLum = (0.299f * state.currentMagnifierColor.r +
                                  0.587f * state.currentMagnifierColor.g +
                                  0.114f * state.currentMagnifierColor.b) / 255.0f;

            ComPtr<ID2D1SolidColorBrush> rimBrush, darkHaloBrush, innerRimBrush, jewelCoreBrush, glareBrush;
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(state.currentMagnifierColor.r / 255.0f,
                             state.currentMagnifierColor.g / 255.0f,
                             state.currentMagnifierColor.b / 255.0f, 0.98f),
                rimBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.03f, 0.05f, 0.09f, 0.46f), darkHaloBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                rimLum > 0.72f ? D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.35f) : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.62f),
                innerRimBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                rimLum > 0.72f ? D2D1::ColorF(0.12f, 0.16f, 0.23f, 0.94f) : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f),
                jewelCoreBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.24f), glareBrush.GetAddressOf());

            auto drawD2DJewelAnchor = [&](D2D1_POINT_2F pt, float jr) {
                if (darkHaloBrush) {
                    m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(pt.x, pt.y + 0.5f * sqrtScale),
                                                              jr + 1.1f * sqrtScale, jr + 1.1f * sqrtScale),
                                                darkHaloBrush.Get());
                }
                if (rimBrush) {
                    m_renderTarget->FillEllipse(D2D1::Ellipse(pt, jr, jr), rimBrush.Get());
                }
                if (jewelCoreBrush) {
                    const float cr = std::max(1.0f, jr * 0.44f);
                    m_renderTarget->FillEllipse(D2D1::Ellipse(pt, cr, cr), jewelCoreBrush.Get());
                }
            };

            bool hasBridge = false;
            D2D1_POINT_2F pLensAnchor{};

            // 1. 学术期刊级 4 种引出样式实时预览（与 MarkupEngine 落盘效果 100% 视觉同构）
            if (isOffsetMode && rimBrush) {
                const float dx = dstCx - srcCx;
                const float dy = dstCy - srcCy;
                const float dist = std::hypot(dx, dy);
                if (dist > 1.0f) {
                    const float ux = dx / dist;
                    const float uy = dy / dist;
                    const float lensEdgeD = computeLoupeBoundaryDistance(-ux, -uy, r, r, cornerR, isSquare);
                    const float apertureR = std::clamp(srcR, 8.0f * sqrtScale, std::max(10.0f * sqrtScale, r * 0.66f));
                    const float srcCornerR = isSquare
                        ? std::clamp(apertureR * 0.28f, 3.5f * sqrtScale, 14.0f * sqrtScale)
                        : 0.0f;
                    const float srcEdgeD = computeLoupeBoundaryDistance(ux, uy, apertureR, apertureR, srcCornerR, isSquare);

                    auto drawD2DSourceAperture = [&](bool dashedBox) {
                        if (dashedBox) {
                            const float dashThick = (std::max)(1.35f, 1.35f * sqrtScale);
                            dash_geom::AdaptiveDashResult boxDash;
                            if (isSquare) {
                                boxDash = dash_geom::solveRectAdaptiveDash(
                                    srcCx - apertureR, srcCy - apertureR, apertureR * 2.0f, apertureR * 2.0f,
                                    srcCornerR, dashThick, LineStyle::Dashed, 0.0f);
                            } else {
                                boxDash = dash_geom::solveClosedSmoothAdaptiveDash(
                                    dash_geom::buildEllipseFloatContour(srcCx, srcCy, apertureR, apertureR, 0.0f),
                                    dashThick, LineStyle::Dashed, 0.0f, 4);
                            }
                            if (darkHaloBrush) drawAdaptiveDashD2D(boxDash, darkHaloBrush.Get(), 2.5f * sqrtScale);
                            drawAdaptiveDashD2D(boxDash, rimBrush.Get(), 1.35f * sqrtScale);
                        } else if (isSquare) {
                            auto sBox = D2D1::RoundedRect(
                                D2D1::RectF(srcCx - apertureR, srcCy - apertureR, srcCx + apertureR, srcCy + apertureR),
                                srcCornerR, srcCornerR);
                            if (darkHaloBrush) m_renderTarget->DrawRoundedRectangle(sBox, darkHaloBrush.Get(), 2.5f * sqrtScale);
                            m_renderTarget->DrawRoundedRectangle(sBox, rimBrush.Get(), 1.35f * sqrtScale);
                        } else {
                            auto sEll = D2D1::Ellipse(D2D1::Point2F(srcCx, srcCy), apertureR, apertureR);
                            if (darkHaloBrush) m_renderTarget->DrawEllipse(sEll, darkHaloBrush.Get(), 2.5f * sqrtScale);
                            m_renderTarget->DrawEllipse(sEll, rimBrush.Get(), 1.35f * sqrtScale);
                        }
                        const float crossArm = std::clamp(apertureR * 0.24f, 3.0f * sqrtScale, 5.2f * sqrtScale);
                        if (darkHaloBrush) {
                            m_renderTarget->DrawLine(D2D1::Point2F(srcCx - crossArm, srcCy), D2D1::Point2F(srcCx + crossArm, srcCy), darkHaloBrush.Get(), 2.1f * sqrtScale);
                            m_renderTarget->DrawLine(D2D1::Point2F(srcCx, srcCy - crossArm), D2D1::Point2F(srcCx, srcCy + crossArm), darkHaloBrush.Get(), 2.1f * sqrtScale);
                        }
                        m_renderTarget->DrawLine(D2D1::Point2F(srcCx - crossArm, srcCy), D2D1::Point2F(srcCx + crossArm, srcCy), rimBrush.Get(), 1.15f * sqrtScale);
                        m_renderTarget->DrawLine(D2D1::Point2F(srcCx, srcCy - crossArm), D2D1::Point2F(srcCx, srcCy + crossArm), rimBrush.Get(), 1.15f * sqrtScale);
                    };

                    const MagnifierCalloutStyle calloutStyle = state.currentMagnifierCalloutStyle;

                    if (calloutStyle == MagnifierCalloutStyle::CenterPointer) {
                        if (dist > lensEdgeD + 4.0f * sqrtScale) {
                            hasBridge = true;
                            const D2D1_POINT_2F pCenter = D2D1::Point2F(srcCx, srcCy);
                            pLensAnchor = D2D1::Point2F(dstCx - ux * lensEdgeD, dstCy - uy * lensEdgeD);
                            const float spanLen = dist - lensEdgeD;

                            const float dirX = -ux;
                            const float dirY = -uy;
                            const float normX = -dirY;
                            const float normY = dirX;
                            const float pinR = 2.6f * sqrtScale;
                            const float tipDist = pinR + 0.8f * sqrtScale;
                            const float headLen = std::clamp(spanLen * 0.32f, 7.5f * sqrtScale, 11.5f * sqrtScale);
                            const float headHalfW = headLen * 0.43f;
                            const bool showArrow = (spanLen > headLen + tipDist + 4.0f * sqrtScale);

                            const D2D1_POINT_2F pShaftEnd = showArrow
                                ? D2D1::Point2F(srcCx - dirX * (tipDist + headLen * 0.68f),
                                                srcCy - dirY * (tipDist + headLen * 0.68f))
                                : pCenter;

                            if (darkHaloBrush) {
                                m_renderTarget->DrawLine(pLensAnchor, pShaftEnd, darkHaloBrush.Get(), 3.1f * sqrtScale);
                            }
                            m_renderTarget->DrawLine(pLensAnchor, pShaftEnd, rimBrush.Get(), 1.85f * sqrtScale);

                            if (showArrow && m_d2dFactory) {
                                const D2D1_POINT_2F pTip = D2D1::Point2F(srcCx - dirX * tipDist, srcCy - dirY * tipDist);
                                const D2D1_POINT_2F pBase = D2D1::Point2F(pTip.x - dirX * headLen, pTip.y - dirY * headLen);
                                const D2D1_POINT_2F pNotch = D2D1::Point2F(pTip.x - dirX * (headLen * 0.74f), pTip.y - dirY * (headLen * 0.74f));
                                const D2D1_POINT_2F pW1 = D2D1::Point2F(pBase.x + normX * headHalfW, pBase.y + normY * headHalfW);
                                const D2D1_POINT_2F pW2 = D2D1::Point2F(pBase.x - normX * headHalfW, pBase.y - normY * headHalfW);
                                ComPtr<ID2D1PathGeometry> arrowGeo;
                                if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(arrowGeo.GetAddressOf())) && arrowGeo) {
                                    ComPtr<ID2D1GeometrySink> sink;
                                    if (SUCCEEDED(arrowGeo->Open(sink.GetAddressOf())) && sink) {
                                        sink->BeginFigure(pTip, D2D1_FIGURE_BEGIN_FILLED);
                                        sink->AddLine(pW1);
                                        sink->AddLine(pNotch);
                                        sink->AddLine(pW2);
                                        sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                                        sink->Close();
                                        if (darkHaloBrush) {
                                            m_renderTarget->DrawGeometry(arrowGeo.Get(), darkHaloBrush.Get(), 1.6f * sqrtScale);
                                        }
                                        m_renderTarget->FillGeometry(arrowGeo.Get(), rimBrush.Get());
                                    }
                                }
                            }
                            drawD2DJewelAnchor(pCenter, pinR);
                        }
                    } else if (calloutStyle == MagnifierCalloutStyle::ElbowLeader) {
                        drawD2DSourceAperture(false);
                        if (dist > lensEdgeD + srcEdgeD + 4.0f * sqrtScale) {
                            const float signX = (dx >= 0.0f) ? 1.0f : -1.0f;
                            const float signY = (dy >= 0.0f) ? 1.0f : -1.0f;
                            const float diagUx = signX * 0.70710678f;
                            const float diagUy = signY * 0.70710678f;
                            const float srcDiagD = computeLoupeBoundaryDistance(diagUx, diagUy, apertureR, apertureR, srcCornerR, isSquare);
                            const D2D1_POINT_2F pSrcEdge = D2D1::Point2F(srcCx + diagUx * srcDiagD, srcCy + diagUy * srcDiagD);
                            const D2D1_POINT_2F pLensEdge = D2D1::Point2F(dstCx - ux * lensEdgeD, dstCy - uy * lensEdgeD);
                            const float diagStep = std::min(std::abs(pLensEdge.x - pSrcEdge.x), std::abs(pLensEdge.y - pSrcEdge.y)) * 0.65f;
                            const D2D1_POINT_2F pElbow = D2D1::Point2F(pSrcEdge.x + signX * diagStep, pSrcEdge.y + signY * diagStep);
                            if (darkHaloBrush) {
                                m_renderTarget->DrawLine(pSrcEdge, pElbow, darkHaloBrush.Get(), 2.6f * sqrtScale);
                                m_renderTarget->DrawLine(pElbow, pLensEdge, darkHaloBrush.Get(), 2.6f * sqrtScale);
                            }
                            m_renderTarget->DrawLine(pSrcEdge, pElbow, rimBrush.Get(), 1.45f * sqrtScale);
                            m_renderTarget->DrawLine(pElbow, pLensEdge, rimBrush.Get(), 1.45f * sqrtScale);
                        }
                    } else if (calloutStyle == MagnifierCalloutStyle::DashedDirect) {
                        drawD2DSourceAperture(true);
                        if (dist > lensEdgeD + srcEdgeD + 3.0f * sqrtScale) {
                            const float sxE = srcCx + ux * srcEdgeD;
                            const float syE = srcCy + uy * srcEdgeD;
                            const float lxE = dstCx - ux * lensEdgeD;
                            const float lyE = dstCy - uy * lensEdgeD;
                            const auto lineDash = dash_geom::solveOpenAdaptiveDash(
                                {FloatPoint2D{sxE, syE}, FloatPoint2D{lxE, lyE}},
                                (std::max)(1.35f, 1.35f * sqrtScale),
                                LineStyle::Dashed,
                                0.0f, 0.0f, true, true);
                            if (darkHaloBrush) drawAdaptiveDashD2D(lineDash, darkHaloBrush.Get(), 2.5f * sqrtScale);
                            drawAdaptiveDashD2D(lineDash, rimBrush.Get(), 1.35f * sqrtScale);
                        }
                    } else {
                        // TangentFrustum: 学术双外切展开细线
                        drawD2DSourceAperture(false);
                        if (dist > lensEdgeD + 2.0f * sqrtScale) {
                            const float nx = -uy;
                            const float ny = ux;
                            const float sinT = std::clamp((r - apertureR) / std::max(dist, 1.0f), -0.82f, 0.82f);
                            const float cosT = std::sqrt(std::max(0.05f, 1.0f - sinT * sinT));
                            for (float side : {-1.0f, 1.0f}) {
                                const float vx = -sinT * ux + side * cosT * nx;
                                const float vy = -sinT * uy + side * cosT * ny;
                                const float sDist = computeLoupeBoundaryDistance(vx, vy, apertureR, apertureR, srcCornerR, isSquare);
                                const float lDist = computeLoupeBoundaryDistance(vx, vy, r, r, cornerR, isSquare);
                                const D2D1_POINT_2F pSrcSide = D2D1::Point2F(srcCx + vx * sDist, srcCy + vy * sDist);
                                const D2D1_POINT_2F pLensSide = D2D1::Point2F(dstCx + vx * lDist, dstCy + vy * lDist);
                                if (darkHaloBrush) {
                                    m_renderTarget->DrawLine(pSrcSide, pLensSide, darkHaloBrush.Get(), 2.5f * sqrtScale);
                                }
                                m_renderTarget->DrawLine(pSrcSide, pLensSide, rimBrush.Get(), 1.35f * sqrtScale);
                            }
                        }
                    }
                }
            }

            // 2. 多层漫射悬浮投影
            struct D2DShadowStep { float dy; float expand; float alpha; };
            static constexpr D2DShadowStep kD2DShadows[] = {
                {1.2f, 1.0f, 0.20f}, {3.0f, 3.2f, 0.14f}, {5.6f, 6.4f, 0.09f},
                {8.8f, 10.5f, 0.05f}, {12.0f, 15.0f, 0.025f}
            };
            for (const auto& sh : kD2DShadows) {
                ComPtr<ID2D1SolidColorBrush> shBr;
                if (SUCCEEDED(m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.02f, 0.04f, 0.08f, sh.alpha), shBr.GetAddressOf())) && shBr) {
                    const float ex = sh.expand * sqrtScale;
                    const float dy = sh.dy * sqrtScale;
                    if (isSquare) {
                        auto sRect = D2D1::RectF(dstCx - r - ex, dstCy - r - ex + dy, dstCx + r + ex, dstCy + r + ex + dy);
                        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(sRect, cornerR + ex, cornerR + ex), shBr.Get());
                    } else {
                        m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dstCx, dstCy + dy), r + ex, r + ex), shBr.Get());
                    }
                }
            }

            ComPtr<ID2D1Geometry> clipGeo;
            if (isSquare) {
                ComPtr<ID2D1RoundedRectangleGeometry> rrGeo;
                m_d2dFactory->CreateRoundedRectangleGeometry(D2D1::RoundedRect(dstRect, cornerR, cornerR), rrGeo.GetAddressOf());
                clipGeo = rrGeo;
            } else {
                ComPtr<ID2D1EllipseGeometry> elGeo;
                m_d2dFactory->CreateEllipseGeometry(D2D1::Ellipse(D2D1::Point2F(dstCx, dstCy), r, r), elGeo.GetAddressOf());
                clipGeo = elGeo;
            }

            if (clipGeo) {
                ComPtr<ID2D1Layer> layer;
                if (SUCCEEDED(m_renderTarget->CreateLayer(layer.GetAddressOf())) && layer) {
                    m_renderTarget->PushLayer(D2D1::LayerParameters(
                        D2D1::InfiniteRect(), clipGeo.Get(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        D2D1::IdentityMatrix(), 1.0f, nullptr, D2D1_LAYER_OPTIONS_NONE), layer.Get());
                    const D2D1_RECT_F effectiveSrc = state.modelessPinEdit
                        ? D2D1::RectF(
                              srcRect.left - static_cast<float>(state.pinEditOrigin.x),
                              srcRect.top - static_cast<float>(state.pinEditOrigin.y),
                              srcRect.right - static_cast<float>(state.pinEditOrigin.x),
                              srcRect.bottom - static_cast<float>(state.pinEditOrigin.y))
                        : srcRect;
                    if (!m_screenTiles.empty() && m_screenTilesW > 0 && m_screenTilesH > 0) {
                        drawTiledRegion(m_screenTiles, m_screenTilesW, m_screenTilesH,
                                        dstRect, effectiveSrc, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, true);
                    } else if (m_screenBitmap) {
                        ComPtr<ID2D1DeviceContext> dc;
                        if (SUCCEEDED(m_renderTarget.As(&dc)) && dc) {
                            dc->DrawBitmap(m_screenBitmap.Get(), &dstRect, 1.0f,
                                           D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, &effectiveSrc, nullptr);
                        } else {
                            m_renderTarget->DrawBitmap(m_screenBitmap.Get(), dstRect, 1.0f,
                                                       D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, effectiveSrc);
                        }
                    }
                    // 顶部微高光折射线
                    if (glareBrush && r >= 28.0f) {
                        m_renderTarget->DrawLine(
                            D2D1::Point2F(dstCx - r * 0.55f, dstCy - r + 3.5f * sqrtScale),
                            D2D1::Point2F(dstCx + r * 0.55f, dstCy - r + 3.5f * sqrtScale),
                            glareBrush.Get(), 1.4f * sqrtScale);
                    }
                    m_renderTarget->PopLayer();
                }

                const float rimW = std::clamp((1.55f + static_cast<float>(state.currentStrokeWidth) * 0.34f) * sqrtScale,
                                              2.2f, 4.8f * sqrtScale);
                const float inR = std::max(4.0f, r - rimW * 0.52f);
                if (isSquare) {
                    auto rr = D2D1::RoundedRect(dstRect, cornerR, cornerR);
                    auto rrIn = D2D1::RoundedRect(D2D1::RectF(dstCx - inR, dstCy - inR, dstCx + inR, dstCy + inR),
                                                  std::max(2.0f, cornerR - rimW * 0.5f), std::max(2.0f, cornerR - rimW * 0.5f));
                    if (darkHaloBrush) m_renderTarget->DrawRoundedRectangle(rr, darkHaloBrush.Get(), rimW + 1.8f * sqrtScale);
                    if (rimBrush) m_renderTarget->DrawRoundedRectangle(rr, rimBrush.Get(), rimW);
                    if (innerRimBrush) m_renderTarget->DrawRoundedRectangle(rrIn, innerRimBrush.Get(), 0.95f * sqrtScale);
                } else {
                    auto el = D2D1::Ellipse(D2D1::Point2F(dstCx, dstCy), r, r);
                    auto elIn = D2D1::Ellipse(D2D1::Point2F(dstCx, dstCy), inR, inR);
                    if (darkHaloBrush) m_renderTarget->DrawEllipse(el, darkHaloBrush.Get(), rimW + 1.8f * sqrtScale);
                    if (rimBrush) m_renderTarget->DrawEllipse(el, rimBrush.Get(), rimW);
                    if (innerRimBrush) m_renderTarget->DrawEllipse(elIn, innerRimBrush.Get(), 0.95f * sqrtScale);
                }

                if (hasBridge) {
                    drawD2DJewelAnchor(pLensAnchor, 2.9f * sqrtScale);
                }
            }
            break;
        }

        case MarkupTool::Text: {
            if (!state.currentCurvedTextMode) break;
            const auto cp = curved_text::buildDefaultCurvedTextPoints(
                {x1, y1}, {x2, y2}, 260.0f);
            const auto lut = curved_text::buildCurvedPathLUT(cp, 80);
            if (lut.empty()) break;

            const float pathW = std::clamp(state.currentTextBoxBorderWidth, 1.5f, 8.0f);
            const MarkupColor& pCol = state.currentTextBoxBorderColor;
            const float pAlpha = state.currentCurvedTextShowPath
                ? ((pCol.a > 0) ? (pCol.a / 255.0f) : 1.0f)
                : 0.55f;
            ComPtr<ID2D1SolidColorBrush> pathBrush;
            m_renderTarget->CreateSolidColorBrush(
                state.currentCurvedTextShowPath
                    ? D2D1::ColorF(pCol.r / 255.0f, pCol.g / 255.0f, pCol.b / 255.0f, pAlpha)
                    : D2D1::ColorF(59.0f / 255.0f, 130.0f / 255.0f, 246.0f / 255.0f, pAlpha),
                pathBrush.GetAddressOf());

            const LineStyle effStyle = state.currentCurvedTextShowPath
                ? state.currentCurvedTextPathStyle
                : LineStyle::Dashed;
            const bool showDots = state.currentCurvedTextShowPath && state.currentCurvedTextShowEndDots;
            const float dotR = (std::max)(3.8f, pathW * 1.45f);
            const auto capMetrics = dash_geom::computeCapTrimMetrics(
                showDots ? LineCapStyle::SolidCircle : LineCapStyle::None, pathW);
            const float trim = showDots ? (std::max)(dotR * 1.05f, capMetrics.dashedVisualEdge) : 0.0f;

            if (pathBrush) {
                if (effStyle == LineStyle::Solid && m_d2dFactory) {
                    ComPtr<ID2D1PathGeometry> geo;
                    if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                        ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                            sink->BeginFigure(D2D1::Point2F(cp[0].x, cp[0].y), D2D1_FIGURE_BEGIN_HOLLOW);
                            sink->AddBezier(D2D1::BezierSegment(
                                D2D1::Point2F(cp[1].x, cp[1].y),
                                D2D1::Point2F(cp[2].x, cp[2].y),
                                D2D1::Point2F(cp[3].x, cp[3].y)));
                            sink->EndFigure(D2D1_FIGURE_END_OPEN);
                            sink->Close();
                            m_renderTarget->DrawGeometry(geo.Get(), pathBrush.Get(), pathW, solidRoundStyle.Get());
                        }
                    }
                } else {
                    const auto dashRes = dash_geom::solveOpenAdaptiveDash(
                        lut.points, pathW, effStyle, trim, trim,
                        capMetrics.dashedCleanGap, capMetrics.dashedCleanGap);
                    drawAdaptiveDashD2D(dashRes, pathBrush.Get(), pathW);
                }
                if (showDots) {
                    m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cp[0].x, cp[0].y), dotR, dotR), pathBrush.Get());
                    m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cp[3].x, cp[3].y), dotR, dotR), pathBrush.Get());
                }
            }

            // 预览双翡翠绿控制柄与轻灰虚线拉杆（松手无缝衔接）
            ComPtr<ID2D1SolidColorBrush> tanBrush, greenBrush, whiteBrush;
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.60f, 0.64f, 0.69f, 0.72f), tanBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(16.0f / 255.0f, 185.0f / 255.0f, 129.0f / 255.0f, 0.96f), greenBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.95f), whiteBrush.GetAddressOf());
            if (tanBrush) {
                const auto t1 = dash_geom::solveOpenAdaptiveDash({cp[0], cp[1]}, 1.1f, LineStyle::Dashed, 0.0f, 0.0f, false, false);
                const auto t2 = dash_geom::solveOpenAdaptiveDash({cp[3], cp[2]}, 1.1f, LineStyle::Dashed, 0.0f, 0.0f, false, false);
                drawAdaptiveDashD2D(t1, tanBrush.Get(), 1.1f);
                drawAdaptiveDashD2D(t2, tanBrush.Get(), 1.1f);
            }
            if (greenBrush && whiteBrush) {
                const float gr = 4.2f * (state.dpiScale > 0.0f ? state.dpiScale : 1.0f);
                for (const auto& gPt : {cp[1], cp[2]}) {
                    m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(gPt.x, gPt.y), gr, gr), greenBrush.Get());
                    m_renderTarget->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(gPt.x, gPt.y), gr, gr), whiteBrush.Get(), 1.1f);
                }
            }
            break;
        }

        default:
            break;
    }
}

} // namespace tools3000::capture
