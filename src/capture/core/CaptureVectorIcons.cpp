#include "capture/core/CaptureVectorIcons.h"
#include "capture/core/BeautyShell.h"
#include "capture/core/CaptureState.h"
#include "capture/core/MarkupEngine.h"
#include <algorithm>
#include <array>
#include <cmath>
#include <vector>

namespace tools3000::capture {

void CaptureVectorIcons::renderIcon(ID2D1RenderTarget* rt, ID2D1Factory* factory,
                                    CaptureIconId iconId, const D2D1_RECT_F& rect,
                                    ID2D1Brush* brush, float scale) {
    renderIconWithAccent(rt, factory, iconId, rect, brush, brush, scale);
}

void CaptureVectorIcons::renderIconWithAccent(ID2D1RenderTarget* rt, ID2D1Factory* factory,
                                              CaptureIconId iconId, const D2D1_RECT_F& rect,
                                              ID2D1Brush* primaryBrush, ID2D1Brush* accentBrush,
                                              float scale) {
    ID2D1Brush* brush = primaryBrush;
    ID2D1Brush* decBrush = accentBrush ? accentBrush : primaryBrush;
    if (!rt || !brush) return;

    const float cx = (rect.left + rect.right) * 0.5f;
    const float cy = (rect.top + rect.bottom) * 0.5f;
    const float btnW = rect.right - rect.left;
    const float btnH = rect.bottom - rect.top;
    if (btnW <= 1.0f || btnH <= 1.0f) return;

    // 黄金光学留白视口：收敛至 0.63 占比，在 32px 按钮中留出约 6~7px 通透负空间呼吸感
    const float s = (std::min)(btnW, btnH) / 24.0f * 0.63f;
    const float stroke = std::clamp(s * 2.02f, 1.38f * scale, 1.82f * scale);

    auto p = [&](float x, float y) -> D2D1_POINT_2F {
        return D2D1::Point2F(cx + (x - 12.0f) * s, cy + (y - 12.0f) * s);
    };

    auto makeSubBrush = [&](float alphaFactor) -> Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> {
        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> srcSolid;
        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> outBrush;
        if (SUCCEEDED(brush->QueryInterface(IID_PPV_ARGS(&srcSolid))) && srcSolid) {
            D2D1_COLOR_F c = srcSolid->GetColor();
            c.a *= alphaFactor;
            rt->CreateSolidColorBrush(c, outBrush.GetAddressOf());
        }
        return outBrush;
    };

    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> roundStroke;
    if (factory) {
        D2D1_STROKE_STYLE_PROPERTIES props = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND,
            D2D1_CAP_STYLE_ROUND,
            D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND,
            10.0f
        );
        factory->CreateStrokeStyle(&props, nullptr, 0, roundStroke.GetAddressOf());
    }

    auto createPath = [&](const std::vector<D2D1_POINT_2F>& pts, bool closed) -> Microsoft::WRL::ComPtr<ID2D1PathGeometry> {
        if (!factory || pts.size() < 2) return nullptr;
        Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
        if (FAILED(factory->CreatePathGeometry(geo.GetAddressOf()))) return nullptr;
        Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
        if (FAILED(geo->Open(sink.GetAddressOf()))) return nullptr;
        sink->BeginFigure(pts[0], closed ? D2D1_FIGURE_BEGIN_FILLED : D2D1_FIGURE_BEGIN_HOLLOW);
        for (size_t i = 1; i < pts.size(); ++i) {
            sink->AddLine(pts[i]);
        }
        sink->EndFigure(closed ? D2D1_FIGURE_END_CLOSED : D2D1_FIGURE_END_OPEN);
        sink->Close();
        return geo;
    };

    auto drawPolyline = [&](const std::vector<D2D1_POINT_2F>& pts, bool closed, float w = -1.0f, ID2D1Brush* overrideBrush = nullptr) {
        const float sw = (w > 0.0f) ? w : stroke;
        ID2D1Brush* targetBrush = overrideBrush ? overrideBrush : brush;
        auto geo = createPath(pts, closed);
        if (geo) {
            rt->DrawGeometry(geo.Get(), targetBrush, sw, roundStroke.Get());
        } else {
            for (size_t i = 1; i < pts.size(); ++i) {
                rt->DrawLine(pts[i - 1], pts[i], targetBrush, sw, roundStroke.Get());
            }
            if (closed && pts.size() > 2) {
                rt->DrawLine(pts.back(), pts.front(), targetBrush, sw, roundStroke.Get());
            }
        }
    };

    auto drawCircularArc = [&](D2D1_POINT_2F centerPt, float radius, float startDeg, float sweepDeg, float w = -1.0f, ID2D1Brush* overrideBrush = nullptr) {
        const float sw = (w > 0.0f) ? w : stroke;
        ID2D1Brush* targetBrush = overrideBrush ? overrideBrush : brush;
        const float deg2rad = 3.1415926535f / 180.0f;
        const float a0 = startDeg * deg2rad;
        const float a1 = (startDeg + sweepDeg) * deg2rad;
        const D2D1_POINT_2F startPt = D2D1::Point2F(centerPt.x + radius * std::cos(a0), centerPt.y + radius * std::sin(a0));
        const D2D1_POINT_2F endPt = D2D1::Point2F(centerPt.x + radius * std::cos(a1), centerPt.y + radius * std::sin(a1));

        if (factory) {
            Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
            if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                    sink->BeginFigure(startPt, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink->AddArc(D2D1::ArcSegment(
                        endPt,
                        D2D1::SizeF(radius, radius),
                        0.0f,
                        sweepDeg >= 0.0f ? D2D1_SWEEP_DIRECTION_CLOCKWISE : D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        std::fabs(sweepDeg) > 180.0f ? D2D1_ARC_SIZE_LARGE : D2D1_ARC_SIZE_SMALL
                    ));
                    sink->EndFigure(D2D1_FIGURE_END_OPEN);
                    sink->Close();
                    rt->DrawGeometry(geo.Get(), targetBrush, sw, roundStroke.Get());
                    return;
                }
            }
        }
        const int steps = 16;
        D2D1_POINT_2F prev = startPt;
        for (int i = 1; i <= steps; ++i) {
            const float a = (startDeg + sweepDeg * (static_cast<float>(i) / steps)) * deg2rad;
            const D2D1_POINT_2F cur = D2D1::Point2F(centerPt.x + radius * std::cos(a), centerPt.y + radius * std::sin(a));
            rt->DrawLine(prev, cur, targetBrush, sw, roundStroke.Get());
            prev = cur;
        }
    };

    switch (iconId) {
        // ── 1. 矩形工具 (光学视觉均衡圆角方形) ─────────────────────────────────────
        case CaptureIconId::ToolRectangle: {
            auto box = D2D1::RectF(cx - 7.8f * s, cy - 7.8f * s, cx + 7.8f * s, cy + 7.8f * s);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(box, 2.6f * s, 2.6f * s), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 1.1 直线工具 (带精致锚点的 45° 矢量线段) ───────────────────────────────
        case CaptureIconId::ToolLine: {
            rt->DrawLine(p(6.2f, 17.8f), p(17.8f, 6.2f), brush, stroke, roundStroke.Get());
            rt->FillEllipse(D2D1::Ellipse(p(5.2f, 18.8f), 1.8f * s, 1.8f * s), brush);
            rt->FillEllipse(D2D1::Ellipse(p(18.8f, 5.2f), 1.8f * s, 1.8f * s), brush);
            break;
        }

        // ── 2. 椭圆工具 (光学等重半径 8.4s) ────────────────────────────────────────
        case CaptureIconId::ToolEllipse: {
            auto ellipse = D2D1::Ellipse(D2D1::Point2F(cx, cy), 8.4f * s, 8.4f * s);
            rt->DrawEllipse(ellipse, brush, stroke, roundStroke.Get());
            break;
        }

        // ── 3. 45° 标注箭头 (流线型现代锐利指向箭头) ───────────────────────────────
        case CaptureIconId::ToolArrow: {
            rt->DrawLine(p(5.5f, 18.5f), p(17.8f, 6.2f), brush, stroke * 1.04f, roundStroke.Get());
            drawPolyline({ p(9.2f, 5.8f), p(18.2f, 5.8f), p(18.2f, 14.8f) }, false, stroke * 1.04f);
            break;
        }

        // ── 3.1 水平标准实心几何单向箭头 ───────────────────────────────────────────
        case CaptureIconId::ToolArrowStandard: {
            rt->DrawLine(p(3.2f, 12.0f), p(13.2f, 12.0f), brush, stroke * 1.04f, roundStroke.Get());
            auto head = createPath({ p(21.0f, 12.0f), p(12.6f, 6.4f), p(12.6f, 17.6f) }, true);
            if (head) {
                rt->FillGeometry(head.Get(), brush);
                rt->DrawGeometry(head.Get(), brush, 0.9f * scale, roundStroke.Get());
            } else {
                drawPolyline({ p(21.0f, 12.0f), p(12.6f, 6.4f), p(12.6f, 17.6f) }, true, stroke);
            }
            break;
        }

        // ── 4. 水平细线开放箭头 ────────────────────────────────────────────────────
        case CaptureIconId::ToolArrowThin: {
            rt->DrawLine(p(3.2f, 12.0f), p(19.8f, 12.0f), brush, stroke * 1.02f, roundStroke.Get());
            drawPolyline({ p(13.2f, 6.0f), p(20.2f, 12.0f), p(13.2f, 18.0f) }, false, stroke * 1.02f);
            break;
        }

        // ── 4.1 水平圆润科技机翼箭头 ────────────────────────────────────────────────
        case CaptureIconId::ToolArrowWing: {
            rt->DrawLine(p(3.2f, 12.0f), p(15.2f, 12.0f), brush, stroke * 1.04f, roundStroke.Get());
            auto wing = createPath({ p(21.0f, 12.0f), p(12.2f, 6.0f), p(15.4f, 12.0f), p(12.2f, 18.0f) }, true);
            if (wing) {
                rt->FillGeometry(wing.Get(), brush);
                rt->DrawGeometry(wing.Get(), brush, 0.9f * scale, roundStroke.Get());
            } else {
                drawPolyline({ p(21.0f, 12.0f), p(12.2f, 6.0f), p(15.4f, 12.0f), p(12.2f, 18.0f) }, true, stroke);
            }
            break;
        }

        // ── 5. 水平双向箭头 ────────────────────────────────────────────────────────
        case CaptureIconId::ToolArrowDouble: {
            rt->DrawLine(p(4.0f, 12.0f), p(20.0f, 12.0f), brush, stroke * 1.02f, roundStroke.Get());
            drawPolyline({ p(9.0f, 6.8f), p(3.6f, 12.0f), p(9.0f, 17.2f) }, false, stroke * 1.02f);
            drawPolyline({ p(15.0f, 6.8f), p(20.4f, 12.0f), p(15.0f, 17.2f) }, false, stroke * 1.02f);
            break;
        }

        // ── 5.1 弧形渐隐扫掠箭头 (SweepFade：宽尾弧扫收窄至流线箭头 + 轴向渐隐透明层次) ─
        case CaptureIconId::ToolArrowSweepFade: {
            // 底部柔和半透宽尾弧段 + 上半部饱满收束箭头
            auto tailRibbon = createPath({
                p(4.0f, 19.6f),
                p(8.4f, 19.8f),
                p(10.6f, 12.6f),
                p(7.6f, 12.2f)
            }, true);
            auto upperSweep = createPath({
                p(7.6f, 12.2f),
                p(10.6f, 12.6f),
                p(14.8f, 8.2f),
                p(15.6f, 10.6f),
                p(20.6f, 5.2f),
                p(13.6f, 5.0f),
                p(14.6f, 7.0f),
                p(10.0f, 9.6f)
            }, true);
            if (tailRibbon) {
                if (auto fadeBr = makeSubBrush(0.32f)) {
                    rt->FillGeometry(tailRibbon.Get(), fadeBr.Get());
                }
            }
            if (upperSweep) {
                rt->FillGeometry(upperSweep.Get(), brush);
            } else {
                drawPolyline({ p(5.0f, 19.0f), p(9.5f, 11.5f), p(15.5f, 7.2f), p(20.0f, 5.5f) }, false, stroke * 1.15f);
            }
            break;
        }

        // ── 5.2 S 形双柄丝带燕尾箭头 (CubicRibbon：S 弯丝带 + 深 V 燕尾 + 两颗控制柄点) ─
        case CaptureIconId::ToolArrowCubicRibbon: {
            auto sRibbon = createPath({
                p(5.2f, 19.4f),
                p(7.6f, 15.2f),
                p(12.2f, 12.2f),
                p(13.2f, 8.6f),
                p(10.8f, 7.6f),
                p(16.6f, 3.6f),
                p(18.0f, 10.2f),
                p(15.6f, 9.0f),
                p(15.2f, 13.6f),
                p(10.8f, 17.2f),
                p(9.6f, 20.6f),
                p(7.8f, 18.4f)
            }, true);
            if (sRibbon) {
                rt->FillGeometry(sRibbon.Get(), brush);
            }
            // 两侧微控制柄虚线暗示（严格按栅格 s 缩放，杜绝小尺寸下圆点爆大遮挡丝带）
            if (auto subBr = makeSubBrush(0.52f)) {
                rt->DrawLine(p(16.6f, 3.6f), p(6.8f, 9.4f), subBr.Get(), stroke * 0.55f, roundStroke.Get());
                rt->DrawLine(p(7.8f, 18.4f), p(18.6f, 13.2f), subBr.Get(), stroke * 0.55f, roundStroke.Get());
            }
            rt->FillEllipse(D2D1::Ellipse(p(6.4f, 9.6f), 1.75f * s, 1.75f * s), brush);
            rt->FillEllipse(D2D1::Ellipse(p(18.6f, 13.2f), 1.75f * s, 1.75f * s), brush);
            break;
        }

        // ── 5.3 空心渐变锥形尖尾箭头 (HollowTapered：尖尾渐宽倒钩闭合描边，内部完全镂空) ─
        case CaptureIconId::ToolArrowHollowTapered: {
            auto hollowGeo = createPath({
                p(2.6f, 12.0f),   // tail
                p(14.2f, 9.6f),   // leftNeck
                p(12.2f, 5.4f),   // leftWing (后掠倒钩)
                p(21.4f, 12.0f),  // tip
                p(12.2f, 18.6f),  // rightWing
                p(14.2f, 14.4f)   // rightNeck
            }, true);
            if (hollowGeo) {
                rt->DrawGeometry(hollowGeo.Get(), brush, stroke * 0.96f, roundStroke.Get());
            } else {
                drawPolyline({
                    p(2.6f, 12.0f), p(14.2f, 9.6f), p(12.2f, 5.4f),
                    p(21.4f, 12.0f), p(12.2f, 18.6f), p(14.2f, 14.4f)
                }, true, stroke * 0.96f);
            }
            break;
        }

        // ── 5.4 实心渐变锥形尖尾箭头 (SolidTapered：与空心锥形共享 6 顶点尖尾渐宽倒钩轮廓，100% 实心饱满填充) ─
        case CaptureIconId::ToolArrowSolidTapered: {
            auto solidGeo = createPath({
                p(2.6f, 12.0f),   // tail
                p(14.2f, 9.6f),   // leftNeck
                p(12.2f, 5.4f),   // leftWing (后掠倒钩)
                p(21.4f, 12.0f),  // tip
                p(12.2f, 18.6f),  // rightWing
                p(14.2f, 14.4f)   // rightNeck
            }, true);
            if (solidGeo) {
                rt->FillGeometry(solidGeo.Get(), brush);
                rt->DrawGeometry(solidGeo.Get(), brush, stroke * 0.35f, roundStroke.Get());
            } else {
                drawPolyline({
                    p(2.6f, 12.0f), p(14.2f, 9.6f), p(12.2f, 5.4f),
                    p(21.4f, 12.0f), p(12.2f, 18.6f), p(14.2f, 14.4f)
                }, true, stroke * 0.96f);
            }
            break;
        }

        // ── 6. 现代绘图画笔 (流线型笔身 + 平滑 S 型贝塞尔墨迹) ─────────────────────
        case CaptureIconId::ToolPen: {
            drawPolyline({
                p(16.2f, 3.2f),
                p(19.8f, 6.8f),
                p(8.6f, 18.0f),
                p(4.0f, 19.2f),
                p(5.2f, 14.6f)
            }, true, stroke);
            rt->DrawLine(p(13.6f, 5.8f), p(17.2f, 9.4f), brush, stroke * 0.88f, roundStroke.Get());
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> wave;
                if (SUCCEEDED(factory->CreatePathGeometry(wave.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(wave->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(11.6f, 19.6f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddBezier(D2D1::BezierSegment(p(14.2f, 17.8f), p(17.2f, 21.2f), p(20.2f, 19.2f)));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(wave.Get(), brush, stroke * 0.92f, roundStroke.Get());
                        break;
                    }
                }
            }
            rt->DrawLine(p(12.0f, 19.6f), p(20.0f, 19.6f), brush, stroke * 0.92f, roundStroke.Get());
            break;
        }

        // ── 7. 荧光笔 (对称楔形马克笔 + 柔和荧光色带) ───────────────────────────────
        case CaptureIconId::ToolHighlight: {
            drawPolyline({
                p(14.8f, 3.2f),
                p(19.8f, 8.2f),
                p(12.6f, 15.4f),
                p(7.6f, 10.4f)
            }, true, stroke);
            drawPolyline({
                p(7.6f, 10.4f),
                p(5.2f, 14.8f),
                p(8.2f, 16.8f),
                p(12.6f, 15.4f)
            }, false, stroke * 0.92f);
            if (auto bandBrush = makeSubBrush(0.35f)) {
                auto swath = D2D1::RectF(p(3.6f, 18.4f).x, p(3.6f, 18.4f).y, p(20.4f, 21.2f).x, p(20.4f, 21.2f).y);
                rt->FillRoundedRectangle(D2D1::RoundedRect(swath, 1.4f * s, 1.4f * s), bandBrush.Get());
            }
            rt->DrawLine(p(4.0f, 20.2f), p(20.0f, 20.2f), brush, stroke * 1.05f, roundStroke.Get());
            break;
        }

        // ── 8. 马赛克 (双透明度立体棋盘晶格：立刻呈现真实像素化质感) ───────────────
        case CaptureIconId::ToolMosaic: {
            auto box = D2D1::RectF(cx - 8.2f * s, cy - 8.2f * s, cx + 8.2f * s, cy + 8.2f * s);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(box, 2.5f * s, 2.5f * s), brush, stroke * 0.94f, roundStroke.Get());
            auto subBrush = makeSubBrush(0.32f);
            const float cell = 4.1f * s;
            const float startX = cx - 6.15f * s;
            const float startY = cy - 6.15f * s;
            for (int rIdx = 0; rIdx < 3; ++rIdx) {
                for (int cIdx = 0; cIdx < 3; ++cIdx) {
                    const float lx = startX + cIdx * cell;
                    const float ty = startY + rIdx * cell;
                    auto tile = D2D1::RectF(lx + 0.25f * s, ty + 0.25f * s, lx + cell - 0.25f * s, ty + cell - 0.25f * s);
                    if ((rIdx + cIdx) % 2 == 0) {
                        rt->FillRoundedRectangle(D2D1::RoundedRect(tile, 0.7f * s, 0.7f * s), brush);
                    } else if (subBrush) {
                        rt->FillRoundedRectangle(D2D1::RoundedRect(tile, 0.7f * s, 0.7f * s), subBrush.Get());
                    }
                }
            }
            break;
        }

        // ── 8.5. 模糊滤镜 (真贝塞尔水滴 + 内侧折射弧) ──────────────────────────────
        case CaptureIconId::ToolBlur: {
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(12.0f, 3.0f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddBezier(D2D1::BezierSegment(p(15.5f, 7.2f), p(18.5f, 10.8f), p(18.5f, 14.2f)));
                        sink->AddArc(D2D1::ArcSegment(
                            p(5.5f, 14.2f),
                            D2D1::SizeF(6.5f * s, 6.5f * s),
                            0.0f,
                            D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            D2D1_ARC_SIZE_SMALL
                        ));
                        sink->AddBezier(D2D1::BezierSegment(p(5.5f, 10.8f), p(8.5f, 7.2f), p(12.0f, 3.0f)));
                        sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                        sink->Close();
                        rt->DrawGeometry(geo.Get(), brush, stroke, roundStroke.Get());
                        drawCircularArc(p(12.0f, 14.2f), 3.6f * s, 105.0f, 65.0f, stroke * 0.8f);
                        break;
                    }
                }
            }
            drawPolyline({ p(12.0f, 3.2f), p(18.0f, 13.5f), p(15.5f, 19.2f), p(12.0f, 20.5f), p(8.5f, 19.2f), p(6.0f, 13.5f) }, true, stroke);
            break;
        }

        // ── 9. 文字 T (高辨识度现代几何双翼衬线 T) ─────────────────────────────────
        case CaptureIconId::ToolText: {
            drawPolyline({ p(4.8f, 7.2f), p(4.8f, 4.6f), p(19.2f, 4.6f), p(19.2f, 7.2f) }, false, stroke);
            rt->DrawLine(p(12.0f, 4.6f), p(12.0f, 19.4f), brush, stroke * 1.05f, roundStroke.Get());
            rt->DrawLine(p(8.8f, 19.4f), p(15.2f, 19.4f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 10. 序号标记 (饱满圆环 + 光学居中数字 1) ───────────────────────────────
        case CaptureIconId::ToolNumber: {
            auto ellipse = D2D1::Ellipse(D2D1::Point2F(cx, cy), 8.4f * s, 8.4f * s);
            rt->DrawEllipse(ellipse, brush, stroke, roundStroke.Get());
            drawPolyline({ p(10.0f, 9.4f), p(12.2f, 7.6f), p(12.2f, 16.2f) }, false, stroke);
            rt->DrawLine(p(9.8f, 16.2f), p(14.6f, 16.2f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 10.5. 局部放大镜 (光学透镜圆环 + 镜内精致十字 + 45° 圆润握柄) ─────────
        case CaptureIconId::ToolMagnifier: {
            const D2D1_POINT_2F lensPt = p(10.5f, 10.5f);
            rt->DrawEllipse(D2D1::Ellipse(lensPt, 6.7f * s, 6.7f * s), brush, stroke, roundStroke.Get());
            rt->DrawLine(p(15.4f, 15.4f), p(20.2f, 20.2f), brush, stroke * 1.18f, roundStroke.Get());
            rt->DrawLine(p(8.0f, 10.5f), p(13.0f, 10.5f), brush, stroke * 0.86f, roundStroke.Get());
            rt->DrawLine(p(10.5f, 8.0f), p(10.5f, 13.0f), brush, stroke * 0.86f, roundStroke.Get());
            break;
        }

        // ── 11. AI 智能消除 (国际通用 AI 魔术棒 + 三星闪耀：斜 45° 纤细魔术棒 + 左上大四角星芒 + 右侧两颗层次小星芒) ──
        case CaptureIconId::ToolInpaint: {
            auto drawFourPointSparkle = [&](float sx, float sy, float outerR, float ctrlInset) {
                const D2D1_POINT_2F topPt = p(sx, sy - outerR);
                const D2D1_POINT_2F rightPt = p(sx + outerR, sy);
                const D2D1_POINT_2F botPt = p(sx, sy + outerR);
                const D2D1_POINT_2F leftPt = p(sx - outerR, sy);
                if (factory) {
                    Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                    if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf())) && geo) {
                        Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                            sink->BeginFigure(topPt, D2D1_FIGURE_BEGIN_FILLED);
                            sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(p(sx + ctrlInset, sy - ctrlInset), rightPt));
                            sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(p(sx + ctrlInset, sy + ctrlInset), botPt));
                            sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(p(sx - ctrlInset, sy + ctrlInset), leftPt));
                            sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(p(sx - ctrlInset, sy - ctrlInset), topPt));
                            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                            sink->Close();
                            rt->FillGeometry(geo.Get(), brush);
                            return;
                        }
                    }
                }
                const float mid = outerR * 0.32f;
                if (auto star = createPath({
                        topPt, p(sx + mid, sy - mid), rightPt, p(sx + mid, sy + mid),
                        botPt, p(sx - mid, sy + mid), leftPt, p(sx - mid, sy - mid)
                    }, true)) {
                    rt->FillGeometry(star.Get(), brush);
                }
            };

            // 1. 魔术棒发光棒尖柔和半透底衬（赋予魔术棒顶端明确光学焦点）
            if (auto tipFill = makeSubBrush(0.28f)) {
                if (auto tipGeo = createPath({ p(11.2f, 10.6f), p(14.2f, 7.6f), p(16.2f, 9.6f), p(13.2f, 12.6f) }, true)) {
                    rt->FillGeometry(tipGeo.Get(), tipFill.Get());
                }
            }
            // 2. 斜 45° 纤细魔术棒主体轮廓（修长克制，居中饱满）
            drawPolyline({ p(3.2f, 18.6f), p(14.2f, 7.6f), p(16.2f, 9.6f), p(5.2f, 20.6f) }, true, stroke * 0.96f);
            // 3. 魔术棒发光尖端斜分界线
            rt->DrawLine(p(11.2f, 10.6f), p(13.2f, 12.6f), brush, stroke * 0.88f, roundStroke.Get());
            // 4. 三颗层次分明的四角星芒（左上大星 + 右上中星 + 右下小星，18px 清晰辨识）
            drawFourPointSparkle(7.4f, 6.4f, 3.8f, 0.72f);
            drawFourPointSparkle(18.8f, 5.4f, 2.6f, 0.55f);
            drawFourPointSparkle(19.2f, 14.0f, 2.2f, 0.48f);
            break;
        }

        // ── 11b. 标注橡皮擦 (纯净经典 45° 斜切双段立体橡皮擦 + 简洁底部擦除线) ──
        case CaptureIconId::ToolEraser: {
            if (auto sleeveFill = makeSubBrush(0.24f)) {
                if (auto sleeveGeo = createPath({ p(7.6f, 9.0f), p(12.6f, 4.0f), p(19.6f, 11.0f), p(14.6f, 16.0f) }, true)) {
                    rt->FillGeometry(sleeveGeo.Get(), sleeveFill.Get());
                }
            }
            drawPolyline({ p(3.0f, 13.6f), p(12.6f, 4.0f), p(19.6f, 11.0f), p(11.0f, 19.6f), p(6.8f, 19.6f) }, true, stroke * 1.02f);
            rt->DrawLine(p(7.6f, 9.0f), p(14.6f, 16.0f), brush, stroke * 0.96f, roundStroke.Get());
            rt->DrawLine(p(6.8f, 19.6f), p(20.6f, 19.6f), brush, stroke * 1.02f, roundStroke.Get());
            break;
        }

        // ── 11c. 自由涂抹画笔形态图标 (宽圆头软刷 + S 形柔和涂抹笔触，与矩形框选一眼区分) ──
        case CaptureIconId::PropEffectBrush: {
            if (auto trailBrush = makeSubBrush(0.32f)) {
                rt->DrawLine(p(4.4f, 18.6f), p(13.6f, 18.6f), trailBrush.Get(), stroke * 2.4f, roundStroke.Get());
            }
            drawPolyline({ p(18.6f, 4.4f), p(20.6f, 6.4f), p(11.6f, 15.4f), p(8.2f, 16.4f), p(9.2f, 13.0f) }, true, stroke * 0.96f);
            rt->DrawLine(p(15.6f, 7.4f), p(17.6f, 9.4f), brush, stroke * 0.90f, roundStroke.Get());
            rt->FillEllipse(D2D1::Ellipse(p(6.0f, 18.4f), 1.7f * s, 1.7f * s), brush);
            break;
        }

        // ── 12. 撤销 (真圆弧回折路径) ──────────────────────────────────────────────
        case CaptureIconId::ActionUndo: {
            drawPolyline({ p(8.8f, 5.0f), p(4.2f, 9.6f), p(8.8f, 14.2f) }, false, stroke);
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(4.4f, 9.6f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddLine(p(14.2f, 9.6f));
                        sink->AddArc(D2D1::ArcSegment(
                            p(14.2f, 19.2f),
                            D2D1::SizeF(4.8f * s, 4.8f * s),
                            0.0f,
                            D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            D2D1_ARC_SIZE_SMALL
                        ));
                        sink->AddLine(p(9.2f, 19.2f));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(geo.Get(), brush, stroke, roundStroke.Get());
                        break;
                    }
                }
            }
            rt->DrawLine(p(4.4f, 9.6f), p(14.2f, 9.6f), brush, stroke, roundStroke.Get());
            drawCircularArc(p(14.2f, 14.4f), 4.8f * s, -90.0f, 180.0f, stroke);
            rt->DrawLine(p(14.2f, 19.2f), p(9.2f, 19.2f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 13. 重做 (真圆弧回折路径) ──────────────────────────────────────────────
        case CaptureIconId::ActionRedo: {
            drawPolyline({ p(15.2f, 5.0f), p(19.8f, 9.6f), p(15.2f, 14.2f) }, false, stroke);
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(19.6f, 9.6f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddLine(p(9.8f, 9.6f));
                        sink->AddArc(D2D1::ArcSegment(
                            p(9.8f, 19.2f),
                            D2D1::SizeF(4.8f * s, 4.8f * s),
                            0.0f,
                            D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                            D2D1_ARC_SIZE_SMALL
                        ));
                        sink->AddLine(p(14.8f, 19.2f));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(geo.Get(), brush, stroke, roundStroke.Get());
                        break;
                    }
                }
            }
            rt->DrawLine(p(19.6f, 9.6f), p(9.8f, 9.6f), brush, stroke, roundStroke.Get());
            drawCircularArc(p(9.8f, 14.4f), 4.8f * s, -90.0f, -180.0f, stroke);
            rt->DrawLine(p(9.8f, 19.2f), p(14.8f, 19.2f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 14. 清空 / 垃圾桶 ──────────────────────────────────────────────────────
        case CaptureIconId::ActionClear: {
            rt->DrawLine(p(3.5f, 6.2f), p(20.5f, 6.2f), brush, stroke, roundStroke.Get());
            drawPolyline({ p(8.5f, 6.2f), p(8.5f, 3.8f), p(15.5f, 3.8f), p(15.5f, 6.2f) }, false, stroke);
            auto bin = D2D1::RectF(cx - 6.2f * s, cy - 5.8f * s, cx + 6.2f * s, cy + 8.5f * s);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(bin, 2.0f * s, 2.0f * s), brush, stroke, roundStroke.Get());
            rt->DrawLine(p(10.0f, 10.2f), p(10.0f, 16.2f), brush, stroke * 0.9f, roundStroke.Get());
            rt->DrawLine(p(14.0f, 10.2f), p(14.0f, 16.2f), brush, stroke * 0.9f, roundStroke.Get());
            break;
        }

        // ── 15. OCR 文本提取 (四角取景框 + 错落文本行) ─────────────────────────────
        case CaptureIconId::ActionExtractText: {
            drawPolyline({ p(4.0f, 8.0f), p(4.0f, 4.2f), p(7.8f, 4.2f) }, false, stroke);
            drawPolyline({ p(16.2f, 4.2f), p(20.0f, 4.2f), p(20.0f, 8.0f) }, false, stroke);
            drawPolyline({ p(4.0f, 16.0f), p(4.0f, 19.8f), p(7.8f, 19.8f) }, false, stroke);
            drawPolyline({ p(16.2f, 19.8f), p(20.0f, 19.8f), p(20.0f, 16.0f) }, false, stroke);
            rt->DrawLine(p(7.6f, 9.0f), p(16.4f, 9.0f), brush, stroke * 0.92f, roundStroke.Get());
            rt->DrawLine(p(7.6f, 12.2f), p(16.4f, 12.2f), brush, stroke * 0.92f, roundStroke.Get());
            rt->DrawLine(p(7.6f, 15.4f), p(13.2f, 15.4f), brush, stroke * 0.92f, roundStroke.Get());
            break;
        }

        // ── 15.5. 原位翻译 (高辨识度「文 / A」双语互译矢量图标) ─────────────────────
        case CaptureIconId::ActionTranslate: {
            // 左上精致「文」字形：顶短点 + 横梁 + 交叉撇捺
            rt->DrawLine(p(7.8f, 3.6f), p(7.8f, 5.4f), brush, stroke * 0.96f, roundStroke.Get());
            rt->DrawLine(p(3.4f, 5.8f), p(12.2f, 5.8f), brush, stroke * 0.94f, roundStroke.Get());
            rt->DrawLine(p(10.6f, 6.2f), p(4.2f, 13.0f), brush, stroke * 0.92f, roundStroke.Get());
            rt->DrawLine(p(5.4f, 6.6f), p(11.0f, 12.2f), brush, stroke * 0.92f, roundStroke.Get());
            // 右下现代几何「A」字形：两斜笔 + 居中横杠
            drawPolyline({ p(12.6f, 20.2f), p(16.5f, 10.6f), p(20.4f, 20.2f) }, false, stroke * 0.98f);
            rt->DrawLine(p(14.1f, 17.0f), p(18.9f, 17.0f), brush, stroke * 0.92f, roundStroke.Get());
            break;
        }

        // ── 16. 钉在桌面 (优雅现代斜置/垂直图钉) ───────────────────────────────────
        case CaptureIconId::ActionPinWindow: {
            drawPolyline({
                p(8.6f, 4.0f),
                p(15.4f, 4.0f),
                p(15.4f, 9.4f),
                p(18.0f, 13.6f),
                p(6.0f, 13.6f),
                p(8.6f, 9.4f)
            }, true, stroke);
            rt->DrawLine(p(7.4f, 4.0f), p(16.6f, 4.0f), brush, stroke, roundStroke.Get());
            rt->DrawLine(p(12.0f, 13.6f), p(12.0f, 20.4f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 17. 滚动长截图 (长视口双护翼 + 居中向下滚动箭头 + 底部扩展叠页线) ──────
        case CaptureIconId::ActionScrollCapture: {
            drawPolyline({ p(4.4f, 9.5f), p(4.4f, 4.2f), p(8.2f, 4.2f) }, false, stroke * 0.90f);
            drawPolyline({ p(19.6f, 9.5f), p(19.6f, 4.2f), p(15.8f, 4.2f) }, false, stroke * 0.90f);
            drawPolyline({ p(4.4f, 14.5f), p(4.4f, 19.8f), p(8.2f, 19.8f) }, false, stroke * 0.90f);
            drawPolyline({ p(19.6f, 14.5f), p(19.6f, 19.8f), p(15.8f, 19.8f) }, false, stroke * 0.90f);
            rt->DrawLine(p(12.0f, 6.2f), p(12.0f, 17.2f), brush, stroke, roundStroke.Get());
            drawPolyline({ p(8.2f, 13.6f), p(12.0f, 17.4f), p(15.8f, 13.6f) }, false, stroke);
            break;
        }

        // ── 18. 取消 (克制圆润叉号) ────────────────────────────────────────────────
        case CaptureIconId::ActionCancel: {
            rt->DrawLine(p(17.0f, 7.0f), p(7.0f, 17.0f), brush, stroke * 1.05f, roundStroke.Get());
            rt->DrawLine(p(7.0f, 7.0f), p(17.0f, 17.0f), brush, stroke * 1.05f, roundStroke.Get());
            break;
        }

        // ── 19. 确认 (饱满果断高辨识度对勾) ────────────────────────────────────────
        case CaptureIconId::ActionConfirm: {
            drawPolyline({ p(4.8f, 12.2f), p(9.6f, 17.0f), p(19.4f, 7.0f) }, false, stroke * 1.28f);
            break;
        }

        // ── 19.0b 自定义工具栏 (精密三联横向微调滑块 / Sliders-Horizontal) ────────
        case CaptureIconId::ActionCustomizeToolbar: {
            for (float x : {5.0f, 12.0f, 19.0f})
                rt->FillEllipse(D2D1::Ellipse(p(x, 12.0f), 1.65f * s, 1.65f * s), brush);
            break;
        }

        // ── 19.0 录屏摄影机 ────────────────────────────────────────────────────────
        case CaptureIconId::ActionRecordVideo: {
            auto body = D2D1::RectF(p(3.0f, 6.6f).x, p(3.0f, 6.6f).y, p(14.8f, 17.4f).x, p(14.8f, 17.4f).y);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(body, 2.5f * s, 2.5f * s), brush, stroke, roundStroke.Get());
            drawPolyline({ p(14.8f, 10.2f), p(20.8f, 7.4f), p(20.8f, 16.6f), p(14.8f, 13.8f) }, true, stroke);
            break;
        }

        // ── 19.1 录屏继续 / 播放 (圆润向右播放三角形，告别易混淆的实心圆球) ──────────
        case CaptureIconId::ActionRecordStart: {
            const std::vector<D2D1_POINT_2F> tri = { p(8.2f, 6.2f), p(18.2f, 12.0f), p(8.2f, 17.8f) };
            if (auto geo = createPath(tri, true)) {
                rt->FillGeometry(geo.Get(), brush);
                rt->DrawGeometry(geo.Get(), brush, stroke * 0.88f, roundStroke.Get());
            } else {
                drawPolyline(tri, true, stroke * 1.08f);
            }
            break;
        }

        // ── 19.2 录屏暂停 ──────────────────────────────────────────────────────────
        case CaptureIconId::ActionRecordPause: {
            rt->DrawLine(p(9.0f, 6.2f), p(9.0f, 17.8f), brush, stroke * 1.45f, roundStroke.Get());
            rt->DrawLine(p(15.0f, 6.2f), p(15.0f, 17.8f), brush, stroke * 1.45f, roundStroke.Get());
            break;
        }

        // ── 19.3 录屏停止 ──────────────────────────────────────────────────────────
        case CaptureIconId::ActionRecordStop: {
            auto box = D2D1::RectF(cx - 5.5f * s, cy - 5.5f * s, cx + 5.5f * s, cy + 5.5f * s);
            rt->FillRoundedRectangle(D2D1::RoundedRect(box, 2.0f * s, 2.0f * s), brush);
            break;
        }

        // ── 19.4 麦克风 ────────────────────────────────────────────────────────────
        case CaptureIconId::ActionToggleMic: {
            auto micCap = D2D1::RectF(cx - 3.2f * s, cy - 8.5f * s, cx + 3.2f * s, cy + 1.5f * s);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(micCap, 3.2f * s, 3.2f * s), brush, stroke, roundStroke.Get());
            drawCircularArc(p(12.0f, 11.0f), 6.0f * s, 0.0f, 180.0f, stroke);
            rt->DrawLine(p(12.0f, 17.0f), p(12.0f, 20.8f), brush, stroke, roundStroke.Get());
            rt->DrawLine(p(8.2f, 20.8f), p(15.8f, 20.8f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 19.4b 麦克风已静音 (弱化拾音头 + 醒目对角静音斜杠) ─────────────────────
        case CaptureIconId::ActionToggleMicMuted: {
            auto subBrush = makeSubBrush(0.56f);
            ID2D1Brush* bodyBrush = subBrush ? static_cast<ID2D1Brush*>(subBrush.Get()) : brush;
            auto micCap = D2D1::RectF(cx - 3.2f * s, cy - 8.5f * s, cx + 3.2f * s, cy + 1.5f * s);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(micCap, 3.2f * s, 3.2f * s), bodyBrush, stroke * 0.92f, roundStroke.Get());
            drawCircularArc(p(12.0f, 11.0f), 6.0f * s, 15.0f, 150.0f, stroke * 0.92f, bodyBrush);
            rt->DrawLine(p(12.0f, 17.0f), p(12.0f, 20.8f), bodyBrush, stroke * 0.92f, roundStroke.Get());
            rt->DrawLine(p(8.4f, 20.8f), p(15.6f, 20.8f), bodyBrush, stroke * 0.92f, roundStroke.Get());
            rt->DrawLine(p(4.2f, 4.2f), p(19.8f, 19.8f), brush, stroke * 1.12f, roundStroke.Get());
            break;
        }

        // ── 19.5 扬声器 ────────────────────────────────────────────────────────────
        case CaptureIconId::ActionToggleSpeaker: {
            drawPolyline({ p(3.8f, 9.2f), p(7.8f, 9.2f), p(12.8f, 5.0f), p(12.8f, 19.0f), p(7.8f, 14.8f), p(3.8f, 14.8f) }, true, stroke);
            drawCircularArc(p(13.2f, 12.0f), 3.8f * s, -45.0f, 90.0f, stroke);
            drawCircularArc(p(13.2f, 12.0f), 7.0f * s, -48.0f, 96.0f, stroke);
            break;
        }

        // ── 19.5b 扬声器已静音 (标准喇叭锥体 + 右侧清晰静音交叉符 VolumeX) ───────────
        case CaptureIconId::ActionToggleSpeakerMuted: {
            drawPolyline({ p(3.6f, 9.2f), p(7.4f, 9.2f), p(12.2f, 5.2f), p(12.2f, 18.8f), p(7.4f, 14.8f), p(3.6f, 14.8f) }, true, stroke);
            rt->DrawLine(p(15.4f, 9.4f), p(20.4f, 14.6f), brush, stroke * 1.02f, roundStroke.Get());
            rt->DrawLine(p(20.4f, 9.4f), p(15.4f, 14.6f), brush, stroke * 1.02f, roundStroke.Get());
            break;
        }

        // ── 19.6 复制 (双层圆角卡片) ───────────────────────────────────────────────
        case CaptureIconId::ActionCopy: {
            auto frontBox = D2D1::RectF(p(4.2f, 8.4f).x, p(4.2f, 8.4f).y, p(15.8f, 20.0f).x, p(15.8f, 20.0f).y);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(frontBox, 2.3f * s, 2.3f * s), brush, stroke, roundStroke.Get());
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(8.2f, 5.6f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddLine(p(8.2f, 5.2f));
                        sink->AddArc(D2D1::ArcSegment(p(10.2f, 3.8f), D2D1::SizeF(2.0f * s, 2.0f * s), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
                        sink->AddLine(p(17.8f, 3.8f));
                        sink->AddArc(D2D1::ArcSegment(p(20.0f, 6.0f), D2D1::SizeF(2.2f * s, 2.2f * s), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
                        sink->AddLine(p(20.0f, 13.8f));
                        sink->AddArc(D2D1::ArcSegment(p(18.5f, 15.8f), D2D1::SizeF(2.0f * s, 2.0f * s), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(geo.Get(), brush, stroke, roundStroke.Get());
                        break;
                    }
                }
            }
            drawPolyline({ p(8.5f, 5.5f), p(8.5f, 4.0f), p(20.0f, 4.0f), p(20.0f, 15.5f), p(18.5f, 15.5f) }, false, stroke);
            break;
        }

        // ── 19.7 保存 / 下载 ───────────────────────────────────────────────────────
        case CaptureIconId::ActionSave: {
            rt->DrawLine(p(12.0f, 4.0f), p(12.0f, 14.8f), brush, stroke, roundStroke.Get());
            drawPolyline({ p(7.5f, 10.2f), p(12.0f, 14.8f), p(16.5f, 10.2f) }, false, stroke);
            drawPolyline({ p(4.5f, 15.8f), p(4.5f, 19.8f), p(19.5f, 19.8f), p(19.5f, 15.8f) }, false, stroke);
            break;
        }

        // ── 19.7b 快速保存 (Lucide 现代矢量软盘：斜切右上角 + 顶部滑片 + 底部标签卡槽) ──
        case CaptureIconId::ActionQuickSave: {
            // 底部微晶半透明标签卡槽填充层次，提升明暗双主题辨识度
            if (auto labelSub = makeSubBrush(0.18f)) {
                auto labelFill = D2D1::RectF(p(7.6f, 13.6f).x, p(7.6f, 13.6f).y, p(16.4f, 19.4f).x, p(16.4f, 19.4f).y);
                rt->FillRoundedRectangle(D2D1::RoundedRect(labelFill, 1.0f * s, 1.0f * s), labelSub.Get());
            }
            // 外壳主体：三边圆角 + 右上 45° 斜切
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> bodyGeo;
                if (SUCCEEDED(factory->CreatePathGeometry(bodyGeo.GetAddressOf())) && bodyGeo) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(bodyGeo->Open(sink.GetAddressOf())) && sink) {
                        const float r = 2.0f * s;
                        sink->BeginFigure(p(6.2f, 4.2f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddLine(p(15.8f, 4.2f));
                        sink->AddLine(p(19.8f, 8.2f));
                        sink->AddLine(p(19.8f, 17.8f));
                        sink->AddArc(D2D1::ArcSegment(p(17.8f, 19.8f), D2D1::SizeF(r, r), 0.0f,
                                                      D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
                        sink->AddLine(p(6.2f, 19.8f));
                        sink->AddArc(D2D1::ArcSegment(p(4.2f, 17.8f), D2D1::SizeF(r, r), 0.0f,
                                                      D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
                        sink->AddLine(p(4.2f, 6.2f));
                        sink->AddArc(D2D1::ArcSegment(p(6.2f, 4.2f), D2D1::SizeF(r, r), 0.0f,
                                                      D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
                        sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                        sink->Close();
                        rt->DrawGeometry(bodyGeo.Get(), brush, stroke, roundStroke.Get());
                    }
                }
            } else {
                drawPolyline({ p(4.2f, 4.2f), p(15.8f, 4.2f), p(19.8f, 8.2f), p(19.8f, 19.8f), p(4.2f, 19.8f) }, true, stroke);
            }
            // 顶部金属保护滑片槽
            drawPolyline({ p(8.0f, 4.2f), p(8.0f, 8.8f), p(14.8f, 8.8f), p(14.8f, 4.2f) }, false, stroke * 0.90f);
            // 底部纸质标签卡槽
            drawPolyline({ p(7.6f, 19.8f), p(7.6f, 13.6f), p(16.4f, 13.6f), p(16.4f, 19.8f) }, false, stroke * 0.92f);
            break;
        }

        // ── 19.8 反色 / 负片 ───────────────────────────────────────────────────────
        case CaptureIconId::ActionInvert: {
            auto circle = D2D1::Ellipse(D2D1::Point2F(cx, cy), 8.6f * s, 8.6f * s);
            rt->DrawEllipse(circle, brush, stroke, roundStroke.Get());
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> semi;
                if (SUCCEEDED(factory->CreatePathGeometry(semi.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(semi->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(D2D1::Point2F(cx, cy - 8.4f * s), D2D1_FIGURE_BEGIN_FILLED);
                        sink->AddArc(D2D1::ArcSegment(
                            D2D1::Point2F(cx, cy + 8.4f * s),
                            D2D1::SizeF(8.4f * s, 8.4f * s),
                            0.0f,
                            D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            D2D1_ARC_SIZE_SMALL
                        ));
                        sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                        sink->Close();
                        rt->FillGeometry(semi.Get(), brush);
                        break;
                    }
                }
            }
            rt->DrawLine(D2D1::Point2F(cx, cy - 8.4f * s), D2D1::Point2F(cx, cy + 8.4f * s), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 19.9 灰度黑白 ──────────────────────────────────────────────────────────
        case CaptureIconId::ActionGrayscale: {
            auto box = D2D1::RectF(cx - 8.2f * s, cy - 8.2f * s, cx + 8.2f * s, cy + 8.2f * s);
            if (auto halfBrush = makeSubBrush(0.36f)) {
                auto rightHalf = D2D1::RectF(cx, cy - 7.8f * s, cx + 7.8f * s, cy + 7.8f * s);
                rt->FillRoundedRectangle(D2D1::RoundedRect(rightHalf, 1.8f * s, 1.8f * s), halfBrush.Get());
            }
            rt->DrawRoundedRectangle(D2D1::RoundedRect(box, 2.4f * s, 2.4f * s), brush, stroke, roundStroke.Get());
            rt->DrawLine(D2D1::Point2F(cx, cy - 8.2f * s), D2D1::Point2F(cx, cy + 8.2f * s), brush, stroke * 0.92f, roundStroke.Get());
            break;
        }

        // ── 19.10 1:1 原始尺寸 ─────────────────────────────────────────────────────
        case CaptureIconId::ActionResetScale: {
            drawPolyline({ p(4.0f, 8.0f), p(4.0f, 4.0f), p(8.0f, 4.0f) }, false, stroke);
            drawPolyline({ p(16.0f, 4.0f), p(20.0f, 4.0f), p(20.0f, 8.0f) }, false, stroke);
            drawPolyline({ p(4.0f, 16.0f), p(4.0f, 20.0f), p(8.0f, 20.0f) }, false, stroke);
            drawPolyline({ p(16.0f, 20.0f), p(20.0f, 20.0f), p(20.0f, 16.0f) }, false, stroke);
            drawPolyline({ p(10.5f, 10.0f), p(12.0f, 8.5f), p(12.0f, 15.5f) }, false, stroke);
            rt->DrawLine(p(10.0f, 15.5f), p(14.0f, 15.5f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 19.11 折叠贴图 ─────────────────────────────────────────────────────────
        case CaptureIconId::ActionFold: {
            drawPolyline({ p(4.0f, 14.0f), p(10.0f, 14.0f), p(10.0f, 20.0f) }, false, stroke);
            rt->DrawLine(p(10.0f, 14.0f), p(3.5f, 20.5f), brush, stroke, roundStroke.Get());
            drawPolyline({ p(20.0f, 10.0f), p(14.0f, 10.0f), p(14.0f, 4.0f) }, false, stroke);
            rt->DrawLine(p(14.0f, 10.0f), p(20.5f, 3.5f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 19.11b 旋转贴图 ────────────────────────────────────────────────────────
        case CaptureIconId::ActionRotate: {
            drawCircularArc(D2D1::Point2F(cx, cy), 8.0f * s, 35.0f, 285.0f, stroke);
            drawPolyline({ p(19.5f, 3.8f), p(19.5f, 9.0f), p(14.3f, 9.0f) }, false, stroke);
            break;
        }

        // ── 19.12 重置序号 ─────────────────────────────────────────────────────────
        case CaptureIconId::ActionResetNumber: {
            drawCircularArc(D2D1::Point2F(cx, cy), 8.4f * s, 30.0f, 290.0f, stroke * 0.9f);
            drawPolyline({ p(19.5f, 4.0f), p(19.5f, 8.6f), p(14.9f, 8.6f) }, false, stroke * 0.9f);
            drawPolyline({ p(10.4f, 9.8f), p(12.2f, 8.2f), p(12.2f, 15.8f) }, false, stroke * 0.95f);
            rt->DrawLine(p(10.0f, 15.8f), p(14.4f, 15.8f), brush, stroke * 0.95f, roundStroke.Get());
            break;
        }

        // ── 19.13 录屏高清快照 ─────────────────────────────────────────────────────
        case CaptureIconId::ActionSnapshot: {
            auto body = D2D1::RectF(cx - 8.5f * s, cy - 4.5f * s, cx + 8.5f * s, cy + 7.5f * s);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(body, 2.2f * s, 2.2f * s), brush, stroke, roundStroke.Get());
            rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy + 1.5f * s), 3.6f * s, 3.6f * s), brush, stroke, roundStroke.Get());
            drawPolyline({ p(8.5f, 7.5f), p(10.0f, 4.8f), p(14.0f, 4.8f), p(15.5f, 7.5f) }, false, stroke);
            break;
        }

        // ── 19.14 打开所在文件夹 ───────────────────────────────────────────────────
        case CaptureIconId::ActionOpenFolder: {
            drawPolyline({ p(3.5f, 6.5f), p(9.0f, 6.5f), p(11.0f, 9.0f), p(20.5f, 9.0f), p(20.5f, 18.5f), p(3.5f, 18.5f) }, true, stroke);
            break;
        }

        // ── 20. 实线样式（严格几何居中、细腻匀称） ────────────────────────────────
        case CaptureIconId::PropSolidLine: {
            const float availW = (std::max)(8.0f * scale, (rect.right - rect.left) - 10.0f * scale);
            const float lineW = (std::min)(availW, 20.0f * scale);
            const float lx1 = cx - lineW * 0.5f;
            const float lx2 = cx + lineW * 0.5f;
            rt->DrawLine(D2D1::Point2F(lx1, cy), D2D1::Point2F(lx2, cy), brush, (std::max)(1.45f * scale, stroke * 0.92f), roundStroke.Get());
            break;
        }

        // ── 21. 长虚线样式（三段黄金对称居中） ───────────────────────────────────
        case CaptureIconId::PropDashedLine: {
            const float availW = (std::max)(10.0f * scale, (rect.right - rect.left) - 10.0f * scale);
            const float lineW = (std::min)(availW, 20.0f * scale);
            const float gap = lineW * 0.16f;
            const float seg = (lineW - gap * 2.0f) / 3.0f;
            const float x0 = cx - lineW * 0.5f;
            const float lw = (std::max)(1.45f * scale, stroke * 0.92f);
            for (int i = 0; i < 3; ++i) {
                const float sx = x0 + static_cast<float>(i) * (seg + gap);
                rt->DrawLine(D2D1::Point2F(sx, cy), D2D1::Point2F(sx + seg, cy), brush, lw, roundStroke.Get());
            }
            break;
        }

        // ── 22. 点虚线样式（五枚晶润圆点等距对称居中） ───────────────────────────
        case CaptureIconId::PropDottedLine: {
            const float availW = (std::max)(10.0f * scale, (rect.right - rect.left) - 10.0f * scale);
            const float span = (std::min)(availW, 18.0f * scale);
            constexpr int kDots = 5;
            const float step = span / static_cast<float>(kDots - 1);
            const float x0 = cx - span * 0.5f;
            const float dotR = (std::max)(1.05f * scale, stroke * 0.56f);
            for (int i = 0; i < kDots; ++i) {
                rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(x0 + static_cast<float>(i) * step, cy), dotR, dotR), brush);
            }
            break;
        }

        // ── 23. 点划线样式（短划-圆点-短划严格镜像对称） ─────────────────────────
        case CaptureIconId::PropDashDotLine: {
            const float availW = (std::max)(10.0f * scale, (rect.right - rect.left) - 10.0f * scale);
            const float lineW = (std::min)(availW, 20.0f * scale);
            const float xL = cx - lineW * 0.5f;
            const float xR = cx + lineW * 0.5f;
            const float dashLen = lineW * 0.30f;
            const float lw = (std::max)(1.45f * scale, stroke * 0.92f);
            const float dotR = (std::max)(1.05f * scale, stroke * 0.56f);
            rt->DrawLine(D2D1::Point2F(xL, cy), D2D1::Point2F(xL + dashLen, cy), brush, lw, roundStroke.Get());
            rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), dotR, dotR), brush);
            rt->DrawLine(D2D1::Point2F(xR - dashLen, cy), D2D1::Point2F(xR, cy), brush, lw, roundStroke.Get());
            break;
        }

        // ── 24. 线宽步进器图标 ─────────────────────────────────────────────────────
        case CaptureIconId::PropStrokeWidth: {
            const float w1 = (std::max)(1.0f * scale, stroke * 0.62f);
            const float w2 = (std::max)(1.4f * scale, stroke * 1.00f);
            const float w3 = (std::max)(1.9f * scale, stroke * 1.42f);
            rt->DrawLine(p(4.0f, 6.0f), p(20.0f, 6.0f), brush, w1, roundStroke.Get());
            rt->DrawLine(p(4.0f, 12.0f), p(20.0f, 12.0f), brush, w2, roundStroke.Get());
            rt->DrawLine(p(4.0f, 18.0f), p(20.0f, 18.0f), brush, w3, roundStroke.Get());
            break;
        }

        // ── 25. 圆角步进器图标（双对比度无缝闭合圆角框：淡色 L 直角基准边 + 主高亮饱满大圆角弧边） ──
        case CaptureIconId::PropCornerRadius: {
            // 1. 次级直角基准 L 基座（交代完整正方形轮廓与左下 90° 标准直角参照，两端留出 0.8*s 防圆帽叠涂重影）
            if (auto baseBrush = makeSubBrush(0.38f)) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> baseGeo;
                if (factory && SUCCEEDED(factory->CreatePathGeometry(baseGeo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(baseGeo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(4.2f, 5.0f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddLine(p(4.2f, 19.8f));
                        sink->AddLine(p(19.0f, 19.8f));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(baseGeo.Get(), baseBrush.Get(), stroke * 0.86f, roundStroke.Get());
                    }
                } else {
                    rt->DrawLine(p(4.2f, 5.0f), p(4.2f, 19.8f), baseBrush.Get(), stroke * 0.86f, roundStroke.Get());
                    rt->DrawLine(p(4.2f, 19.8f), p(19.0f, 19.8f), baseBrush.Get(), stroke * 0.86f, roundStroke.Get());
                }
            }
            // 2. 主高亮饱满大圆角边（左上顶点 -> 上横边 -> R=8.6 大曲率正圆弧 -> 右竖边 -> 右下顶点，无缝闭合）
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(4.2f, 4.2f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddLine(p(11.2f, 4.2f));
                        sink->AddArc(D2D1::ArcSegment(
                            p(19.8f, 12.8f),
                            D2D1::SizeF(8.6f * s, 8.6f * s),
                            0.0f,
                            D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            D2D1_ARC_SIZE_SMALL
                        ));
                        sink->AddLine(p(19.8f, 19.8f));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(geo.Get(), brush, stroke * 1.06f, roundStroke.Get());
                        break;
                    }
                }
            }
            drawPolyline({ p(4.2f, 4.2f), p(11.2f, 4.2f), p(17.3f, 6.7f), p(19.8f, 12.8f), p(19.8f, 19.8f) }, false, stroke * 1.06f);
            break;
        }

        // ── 25b. 选区状态重置图标（双弧循环同步箭头，对标 PixPin 右侧第 4 枚重置圆钮） ─────────
        case CaptureIconId::ActionResetSelection: {
            const float r = 6.8f * s;
            if (factory) {
                auto drawHalfLoop = [&](D2D1_POINT_2F a0, D2D1_POINT_2F a1, D2D1_POINT_2F tip1, D2D1_POINT_2F tip2) {
                    Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                    if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                        Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                            sink->BeginFigure(a0, D2D1_FIGURE_BEGIN_HOLLOW);
                            sink->AddArc(D2D1::ArcSegment(
                                a1, D2D1::SizeF(r, r), 0.0f,
                                D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
                            sink->EndFigure(D2D1_FIGURE_END_OPEN);
                            sink->Close();
                            rt->DrawGeometry(geo.Get(), brush, stroke * 0.96f, roundStroke.Get());
                        }
                    }
                    drawPolyline({ tip1, a1, tip2 }, false, stroke * 0.94f);
                };
                drawHalfLoop(p(6.0f, 9.2f), p(18.0f, 9.2f), p(15.2f, 6.6f), p(15.4f, 11.8f));
                drawHalfLoop(p(18.0f, 14.8f), p(6.0f, 14.8f), p(8.8f, 12.2f), p(8.6f, 17.4f));
                break;
            }
            rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), brush, stroke * 0.95f);
            break;
        }

        // ── 26. 描边模式 ───────────────────────────────────────────────────────────
        case CaptureIconId::PropFillOutline: {
            auto box = D2D1::RectF(cx - 7.5f * s, cy - 7.5f * s, cx + 7.5f * s, cy + 7.5f * s);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(box, 2.2f * s, 2.2f * s), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 26b. 内边距步进器图标 (外层相框 + 内缩卡片 + 四周留白刻度短线) ─────────
        case CaptureIconId::PropPadding: {
            auto outerBox = D2D1::RectF(p(3.4f, 4.2f).x, p(3.4f, 4.2f).y, p(20.6f, 19.8f).x, p(20.6f, 19.8f).y);
            if (auto frameBrush = makeSubBrush(0.46f)) {
                rt->DrawRoundedRectangle(D2D1::RoundedRect(outerBox, 2.8f * s, 2.8f * s), frameBrush.Get(), stroke * 0.86f, roundStroke.Get());
            } else {
                rt->DrawRoundedRectangle(D2D1::RoundedRect(outerBox, 2.8f * s, 2.8f * s), brush, stroke * 0.78f, roundStroke.Get());
            }
            auto innerCard = D2D1::RectF(p(7.8f, 8.2f).x, p(7.8f, 8.2f).y, p(16.2f, 15.8f).x, p(16.2f, 15.8f).y);
            if (auto fillBrush = makeSubBrush(0.22f)) {
                rt->FillRoundedRectangle(D2D1::RoundedRect(innerCard, 1.6f * s, 1.6f * s), fillBrush.Get());
            }
            rt->DrawRoundedRectangle(D2D1::RoundedRect(innerCard, 1.6f * s, 1.6f * s), brush, stroke * 0.96f, roundStroke.Get());
            rt->DrawLine(p(12.0f, 4.6f), p(12.0f, 6.6f), brush, stroke * 0.85f, roundStroke.Get());
            rt->DrawLine(p(12.0f, 17.4f), p(12.0f, 19.4f), brush, stroke * 0.85f, roundStroke.Get());
            rt->DrawLine(p(3.8f, 12.0f), p(5.8f, 12.0f), brush, stroke * 0.85f, roundStroke.Get());
            rt->DrawLine(p(18.2f, 12.0f), p(20.2f, 12.0f), brush, stroke * 0.85f, roundStroke.Get());
            break;
        }

        // ── 27. 实心填充模式 ───────────────────────────────────────────────────────
        case CaptureIconId::PropFillSolid: {
            auto box = D2D1::RectF(cx - 7.5f * s, cy - 7.5f * s, cx + 7.5f * s, cy + 7.5f * s);
            rt->FillRoundedRectangle(D2D1::RoundedRect(box, 2.4f * s, 2.4f * s), brush);
            break;
        }

        // ── 27b. 聚光灯高亮描边显隐图标 (柔光中心核 + 四角外取景标 + 高亮描边环) ───
        case CaptureIconId::PropSpotlightBorder: {
            auto cornerBrush = makeSubBrush(0.42f);
            ID2D1Brush* guideBrush = cornerBrush ? static_cast<ID2D1Brush*>(cornerBrush.Get()) : brush;
            drawPolyline({ p(4.0f, 7.6f), p(4.0f, 4.0f), p(7.6f, 4.0f) }, false, stroke * 0.85f, guideBrush);
            drawPolyline({ p(16.4f, 4.0f), p(20.0f, 4.0f), p(20.0f, 7.6f) }, false, stroke * 0.85f, guideBrush);
            drawPolyline({ p(4.0f, 16.4f), p(4.0f, 20.0f), p(7.6f, 20.0f) }, false, stroke * 0.85f, guideBrush);
            drawPolyline({ p(16.4f, 20.0f), p(20.0f, 20.0f), p(20.0f, 16.4f) }, false, stroke * 0.85f, guideBrush);
            if (auto coreBrush = makeSubBrush(0.20f)) {
                rt->FillEllipse(D2D1::Ellipse(p(12.0f, 12.0f), 4.8f * s, 4.8f * s), coreBrush.Get());
            }
            rt->DrawEllipse(D2D1::Ellipse(p(12.0f, 12.0f), 5.2f * s, 5.2f * s), brush, stroke * 1.08f, roundStroke.Get());
            break;
        }

        // ── 28. 取色吸管 ───────────────────────────────────────────────────────────
        case CaptureIconId::PropPipette: {
            drawPolyline({ p(18.5f, 3.5f), p(20.5f, 5.5f), p(12.0f, 14.0f), p(8.0f, 18.0f), p(3.5f, 20.5f), p(6.0f, 16.0f), p(10.0f, 12.0f) }, true, stroke);
            rt->DrawLine(p(13.5f, 6.5f), p(17.5f, 10.5f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 29. 画家调色盘 (Lucide 贝塞尔优雅轮廓 + 4 颗宝石颜料微点) ────────────────
        case CaptureIconId::PropPalette: {
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf())) && geo &&
                    SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
                    sink->BeginFigure(p(12.0f, 2.5f), D2D1_FIGURE_BEGIN_FILLED);
                    sink->AddBezier(D2D1::BezierSegment(p(6.75f, 2.5f), p(2.5f, 6.75f), p(2.5f, 12.0f)));
                    sink->AddBezier(D2D1::BezierSegment(p(2.5f, 17.25f), p(6.75f, 21.5f), p(12.0f, 21.5f)));
                    sink->AddBezier(D2D1::BezierSegment(p(12.88f, 21.5f), p(13.57f, 20.79f), p(13.57f, 19.91f)));
                    sink->AddBezier(D2D1::BezierSegment(p(13.57f, 19.51f), p(13.42f, 19.15f), p(13.18f, 18.88f)));
                    sink->AddBezier(D2D1::BezierSegment(p(12.94f, 18.62f), p(12.80f, 18.27f), p(12.80f, 17.89f)));
                    sink->AddBezier(D2D1::BezierSegment(p(12.80f, 17.07f), p(13.46f, 16.41f), p(14.28f, 16.41f)));
                    sink->AddLine(p(16.28f, 16.41f));
                    sink->AddBezier(D2D1::BezierSegment(p(19.16f, 16.41f), p(21.50f, 14.07f), p(21.50f, 11.19f)));
                    sink->AddBezier(D2D1::BezierSegment(p(21.50f, 6.39f), p(17.25f, 2.5f), p(12.0f, 2.5f)));
                    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                    if (SUCCEEDED(sink->Close())) {
                        if (auto fillBr = makeSubBrush(0.08f)) {
                            rt->FillGeometry(geo.Get(), fillBr.Get());
                        }
                        rt->DrawGeometry(geo.Get(), brush, stroke, roundStroke.Get());
                    }
                }
            }
            static const D2D1_COLOR_F palPigments[4] = {
                D2D1::ColorF(239 / 255.0f,  68 / 255.0f,  68 / 255.0f, 1.0f), // 珊瑚红
                D2D1::ColorF(245 / 255.0f, 158 / 255.0f,  11 / 255.0f, 1.0f), // 琥珀金
                D2D1::ColorF( 16 / 255.0f, 185 / 255.0f, 129 / 255.0f, 1.0f), // 翡翠绿
                D2D1::ColorF( 59 / 255.0f, 130 / 255.0f, 246 / 255.0f, 1.0f), // 科技蓝
            };
            const D2D1_POINT_2F dotPts[4] = {
                p(6.7f, 12.6f), p(8.6f, 7.8f), p(13.4f, 6.8f), p(17.3f, 10.6f)
            };
            for (int i = 0; i < 4; ++i) {
                Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> pigmentBrush;
                rt->CreateSolidColorBrush(palPigments[i], pigmentBrush.GetAddressOf());
                if (pigmentBrush) {
                    rt->FillEllipse(D2D1::Ellipse(dotPts[i], 1.55f * s, 1.55f * s), pigmentBrush.Get());
                }
            }
            break;
        }

        // ── 29.1 全色域彩虹拾色环 ──────────────────────────────────────────────────
        case CaptureIconId::PropRainbowWheel: {
            static const D2D1_COLOR_F spectrumColors[8] = {
                D2D1::ColorF(0.96f, 0.25f, 0.37f, 1.0f),
                D2D1::ColorF(0.96f, 0.62f, 0.04f, 1.0f),
                D2D1::ColorF(0.92f, 0.70f, 0.03f, 1.0f),
                D2D1::ColorF(0.06f, 0.73f, 0.51f, 1.0f),
                D2D1::ColorF(0.02f, 0.71f, 0.83f, 1.0f),
                D2D1::ColorF(0.23f, 0.51f, 0.96f, 1.0f),
                D2D1::ColorF(0.66f, 0.33f, 0.97f, 1.0f),
                D2D1::ColorF(0.93f, 0.28f, 0.60f, 1.0f)
            };

            const float ringR = 6.8f * s;
            const float dotR = 2.0f * s;
            for (int i = 0; i < 8; ++i) {
                float angle = i * (3.14159265f / 4.0f) - 3.14159265f * 0.5f;
                float dotX = cx + ringR * std::cos(angle);
                float dotY = cy + ringR * std::sin(angle);
                Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> dotBrush;
                rt->CreateSolidColorBrush(spectrumColors[i], dotBrush.GetAddressOf());
                if (dotBrush) {
                    rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dotX, dotY), dotR, dotR), dotBrush.Get());
                }
            }
            const float crossLen = 2.2f * s;
            const float crossStroke = (std::max)(1.1f * scale, stroke * 0.75f);
            rt->DrawLine(D2D1::Point2F(cx - crossLen, cy), D2D1::Point2F(cx + crossLen, cy), brush, crossStroke, roundStroke.Get());
            rt->DrawLine(D2D1::Point2F(cx, cy - crossLen), D2D1::Point2F(cx, cy + crossLen), brush, crossStroke, roundStroke.Get());
            break;
        }

        // ── 30. 二维码 (方案 A2 · Apple SF Symbols 级高定现代 QR：3 枚等高通透回字定位框 + 右下 5 点 X 棋盘点阵) ──
        case CaptureIconId::PropQrCode: {
            const float finderStroke = stroke * 0.84f;
            const float finderRadius = 1.35f * s;
            const float coreHalf = 0.95f;
            const float coreRadius = 0.35f * s;
            constexpr float kFinders[3][4] = {
                { 2.8f,  2.8f, 10.0f, 10.0f },
                { 14.0f, 2.8f, 21.2f, 10.0f },
                { 2.8f, 14.0f, 10.0f, 21.2f },
            };
            for (const auto& f : kFinders) {
                const auto outer = D2D1::RectF(p(f[0], f[1]).x, p(f[0], f[1]).y, p(f[2], f[3]).x, p(f[2], f[3]).y);
                rt->DrawRoundedRectangle(D2D1::RoundedRect(outer, finderRadius, finderRadius), brush, finderStroke, roundStroke.Get());
                const float midX = (f[0] + f[2]) * 0.5f;
                const float midY = (f[1] + f[3]) * 0.5f;
                const auto core = D2D1::RectF(
                    p(midX - coreHalf, midY - coreHalf).x, p(midX - coreHalf, midY - coreHalf).y,
                    p(midX + coreHalf, midY + coreHalf).x, p(midX + coreHalf, midY + coreHalf).y);
                rt->FillRoundedRectangle(D2D1::RoundedRect(core, coreRadius, coreRadius), brush);
            }

            // 右下象限 5 颗清晰分离的 X 形棋盘编码模块（绝不首尾闭合为第 4 个方框，100%~200%+ 全 DPI 锐利可辨）
            const float modRadius = 0.55f * s;
            constexpr float kModules[5][4] = {
                { 13.6f, 13.6f, 16.0f, 16.0f },
                { 19.0f, 13.6f, 21.4f, 16.0f },
                { 16.3f, 16.3f, 18.7f, 18.7f },
                { 13.6f, 19.0f, 16.0f, 21.4f },
                { 19.0f, 19.0f, 21.4f, 21.4f },
            };
            for (const auto& m : kModules) {
                const auto modRect = D2D1::RectF(p(m[0], m[1]).x, p(m[0], m[1]).y, p(m[2], m[3]).x, p(m[2], m[3]).y);
                rt->FillRoundedRectangle(D2D1::RoundedRect(modRect, modRadius, modRadius), brush);
            }
            break;
        }

        // ── 31. 美化外壳 (外层画廊装裱圆角框 + 内层悬浮截图卡片 + 右上精致星芒) ────
        case CaptureIconId::ToolBeautyShell: {
            auto outerBox = D2D1::RectF(p(3.0f, 4.2f).x, p(3.0f, 4.2f).y, p(21.0f, 19.8f).x, p(21.0f, 19.8f).y);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(outerBox, 3.0f * s, 3.0f * s), brush, stroke * 0.92f, roundStroke.Get());
            if (auto subFill = makeSubBrush(0.22f)) {
                auto innerCard = D2D1::RectF(p(6.4f, 7.6f).x, p(6.4f, 7.6f).y, p(17.6f, 16.4f).x, p(17.6f, 16.4f).y);
                rt->FillRoundedRectangle(D2D1::RoundedRect(innerCard, 1.6f * s, 1.6f * s), subFill.Get());
            }
            auto innerCard = D2D1::RectF(p(6.4f, 7.6f).x, p(6.4f, 7.6f).y, p(17.6f, 16.4f).x, p(17.6f, 16.4f).y);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(innerCard, 1.6f * s, 1.6f * s), brush, stroke * 0.85f, roundStroke.Get());
            auto star = createPath({
                p(17.6f, 4.2f), p(18.2f, 6.0f), p(20.0f, 6.6f), p(18.2f, 7.2f),
                p(17.6f, 9.0f), p(17.0f, 7.2f), p(15.2f, 6.6f), p(17.0f, 6.0f)
            }, true);
            if (star) {
                rt->FillGeometry(star.Get(), brush);
            }
            break;
        }

        // ── 31b. 截图水印开关 (水滴印记 + 对角双微斜线，清晰直观零 Emoji) ────
        case CaptureIconId::ToolWatermark: {
            auto drop = createPath({
                p(12.0f, 3.2f),
                p(17.6f, 11.2f),
                p(18.2f, 14.2f),
                p(17.2f, 17.4f),
                p(14.8f, 19.6f),
                p(12.0f, 20.4f),
                p(9.2f, 19.6f),
                p(6.8f, 17.4f),
                p(5.8f, 14.2f),
                p(6.4f, 11.2f)
            }, true);
            if (drop) {
                if (auto subFill = makeSubBrush(0.18f)) {
                    rt->FillGeometry(drop.Get(), subFill.Get());
                }
                rt->DrawGeometry(drop.Get(), brush, stroke * 0.92f, roundStroke.Get());
            }
            rt->DrawLine(p(9.3f, 15.6f), p(14.7f, 11.8f), brush, stroke * 0.85f, roundStroke.Get());
            rt->DrawLine(p(11.4f, 17.4f), p(15.2f, 14.8f), brush, stroke * 0.80f, roundStroke.Get());
            break;
        }

        // ── 32. 锁定选区比例 ───────────────────────────────────────────────────────
        case CaptureIconId::PropAspectRatio: {
            auto frameBox = D2D1::RectF(p(3.0f, 5.5f).x, p(3.0f, 5.5f).y, p(21.0f, 18.5f).x, p(21.0f, 18.5f).y);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(frameBox, 2.2f * s, 2.2f * s), brush, stroke, roundStroke.Get());
            drawPolyline({ p(6.5f, 11.5f), p(6.5f, 8.5f), p(9.5f, 8.5f) }, false, stroke * 0.9f);
            drawPolyline({ p(17.5f, 12.5f), p(17.5f, 15.5f), p(14.5f, 15.5f) }, false, stroke * 0.9f);
            break;
        }

        // ── 33. 方角序号微晶胶囊 ───────────────────────────────────────────────────
        case CaptureIconId::PropNumberSquare: {
            auto sqBox = D2D1::RectF(p(3.8f, 3.8f).x, p(3.8f, 3.8f).y, p(20.2f, 20.2f).x, p(20.2f, 20.2f).y);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(sqBox, 4.0f * s, 4.0f * s), brush, stroke, roundStroke.Get());
            drawPolyline({ p(9.8f, 9.2f), p(12.2f, 7.4f), p(12.2f, 16.4f) }, false, stroke);
            rt->DrawLine(p(9.6f, 16.4f), p(14.8f, 16.4f), brush, stroke, roundStroke.Get());
            break;
        }

        // ── 33.1 圆角光学方镜 (局部放大镜方形透镜切换图标) ─────────────────────────
        case CaptureIconId::PropMagnifierSquare: {
            auto sqLens = D2D1::RectF(p(3.8f, 3.8f).x, p(3.8f, 3.8f).y, p(16.8f, 16.8f).x, p(16.8f, 16.8f).y);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(sqLens, 3.4f * s, 3.4f * s), brush, stroke, roundStroke.Get());
            rt->DrawLine(p(16.2f, 16.2f), p(20.4f, 20.4f), brush, stroke * 1.15f, roundStroke.Get());
            rt->DrawLine(p(7.8f, 10.3f), p(12.8f, 10.3f), brush, stroke * 0.85f, roundStroke.Get());
            rt->DrawLine(p(10.3f, 7.8f), p(10.3f, 12.8f), brush, stroke * 0.85f, roundStroke.Get());
            break;
        }

        // ── 33.2 局部放大倍率微标显隐图标 (透镜 + 底部实心胶囊微标) ────────────────
        case CaptureIconId::PropMagnifierBadge: {
            rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy - 0.8f * s), 7.6f * s, 7.6f * s), brush, stroke * 0.92f, roundStroke.Get());
            auto badge = D2D1::RectF(cx - 5.2f * s, cy + 2.8f * s, cx + 5.2f * s, cy + 7.2f * s);
            rt->FillRoundedRectangle(D2D1::RoundedRect(badge, 2.2f * s, 2.2f * s), brush);
            break;
        }

        // ── 33.3 引出式详图放大模式图标 (左下取景小环 + 单轴精密宝石引线 + 右上大透镜) ─
        case CaptureIconId::PropMagnifierCallout: {
            const auto srcPt = p(5.4f, 18.6f);
            const auto dstPt = p(15.0f, 8.8f);
            const float srcR = 2.9f * s;
            const float dstR = 6.1f * s;
            if (auto bridgeBrush = makeSubBrush(0.75f)) {
                rt->DrawLine(p(7.5f, 16.5f), p(10.8f, 13.2f), bridgeBrush.Get(), stroke * 0.96f, roundStroke.Get());
            }
            rt->FillEllipse(D2D1::Ellipse(p(10.8f, 13.2f), 1.15f * s, 1.15f * s), brush);
            rt->DrawEllipse(D2D1::Ellipse(srcPt, srcR, srcR), brush, stroke * 0.92f, roundStroke.Get());
            rt->DrawEllipse(D2D1::Ellipse(dstPt, dstR, dstR), brush, stroke * 1.06f, roundStroke.Get());
            rt->DrawLine(p(13.1f, 8.8f), p(16.9f, 8.8f), brush, stroke * 0.84f, roundStroke.Get());
            rt->DrawLine(p(15.0f, 6.9f), p(15.0f, 10.7f), brush, stroke * 0.84f, roundStroke.Get());
            break;
        }

        // ── 34. 文字描边 / 字廓 (世界级双层对比轮廓 A：柔淡实心字芯 + 锐利几何外廓边，彻底告别瘦弱空心 T) ─
        case CaptureIconId::PropTextOutline: {
            // 1. 内部柔和半透字芯（明确传达“字本体 + 外部包了一圈描边”的层次感）
            if (auto coreBr = makeSubBrush(0.24f)) {
                drawPolyline({ p(6.0f, 18.8f), p(12.0f, 5.2f), p(18.0f, 18.8f) }, false, stroke * 1.42f, coreBr.Get());
                rt->DrawLine(p(8.2f, 14.3f), p(15.8f, 14.3f), coreBr.Get(), stroke * 1.15f, roundStroke.Get());
            }
            // 2. 醒目清晰双层轮廓 A 外边（外轮廓描边 + 内部清晰空腔三角）
            drawPolyline({
                p(4.0f, 19.8f), p(10.2f, 4.2f), p(13.8f, 4.2f), p(20.0f, 19.8f),
                p(16.6f, 19.8f), p(15.2f, 16.0f), p(8.8f, 16.0f), p(7.4f, 19.8f)
            }, true, stroke * 0.88f);
            drawPolyline({ p(12.0f, 8.2f), p(14.1f, 13.4f), p(9.9f, 13.4f) }, true, stroke * 0.82f);
            break;
        }

        // ── 34b. 文字主色通道图标 (全球通用挺拔几何实线大写 A，与双层轮廓 A 形成清晰对照) ─
        case CaptureIconId::PropTextColorA: {
            drawPolyline({ p(5.2f, 19.4f), p(12.0f, 4.2f), p(18.8f, 19.4f) }, false, stroke * 1.12f);
            rt->DrawLine(p(7.6f, 14.4f), p(16.4f, 14.4f), brush, stroke * 1.02f, roundStroke.Get());
            break;
        }

        // ── 34c. 通用图形边框 / 描边图标 (Adobe 经典「回字双层空心画框」，绝不与单线矩形或空心开关撞图) ─
        case CaptureIconId::PropBorderFrame: {
            const auto outerBox = D2D1::RectF(p(3.2f, 3.2f).x, p(3.2f, 3.2f).y, p(20.8f, 20.8f).x, p(20.8f, 20.8f).y);
            const auto innerBox = D2D1::RectF(p(7.6f, 7.6f).x, p(7.6f, 7.6f).y, p(16.4f, 16.4f).x, p(16.4f, 16.4f).y);
            // 在内外双框环带之间渲染 26% 半透微光带（强化“边框厚度感”），中央保持完全镂空
            if (auto bandBr = makeSubBrush(0.24f)) {
                const auto midBox = D2D1::RectF(p(5.4f, 5.4f).x, p(5.4f, 5.4f).y, p(18.6f, 18.6f).x, p(18.6f, 18.6f).y);
                rt->DrawRoundedRectangle(D2D1::RoundedRect(midBox, 2.2f * s, 2.2f * s), bandBr.Get(), 4.2f * s);
            }
            rt->DrawRoundedRectangle(D2D1::RoundedRect(outerBox, 3.2f * s, 3.2f * s), brush, stroke * 1.04f, roundStroke.Get());
            rt->DrawRoundedRectangle(D2D1::RoundedRect(innerBox, 1.4f * s, 1.4f * s), brush, stroke * 0.86f, roundStroke.Get());
            break;
        }

        // ── 34d. 无色 / 关闭通道图标 (Figma/Keynote 通用圆角白底框 + 45° 珊瑚红斜线) ────
        case CaptureIconId::PropNoColor: {
            const auto box = D2D1::RectF(p(3.6f, 3.6f).x, p(3.6f, 3.6f).y, p(20.4f, 20.4f).x, p(20.4f, 20.4f).y);
            if (auto bgBr = makeSubBrush(0.10f)) {
                rt->FillRoundedRectangle(D2D1::RoundedRect(box, 3.4f * s, 3.4f * s), bgBr.Get());
            }
            if (auto rimBr = makeSubBrush(0.62f)) {
                rt->DrawRoundedRectangle(D2D1::RoundedRect(box, 3.4f * s, 3.4f * s), rimBr.Get(), stroke * 0.88f, roundStroke.Get());
            } else {
                rt->DrawRoundedRectangle(D2D1::RoundedRect(box, 3.4f * s, 3.4f * s), brush, stroke * 0.88f, roundStroke.Get());
            }
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> slashBr;
            rt->CreateSolidColorBrush(D2D1::ColorF(0.94f, 0.27f, 0.27f, 0.96f), slashBr.GetAddressOf());
            rt->DrawLine(p(5.6f, 18.4f), p(18.4f, 5.6f), slashBr ? static_cast<ID2D1Brush*>(slashBr.Get()) : brush,
                         stroke * 1.15f, roundStroke.Get());
            break;
        }

        // ── 35. 字号大小 (对标 PixPin 图 9 的 A + 垂直双向高度调节箭头，告别 Tt 与生硬 Aa) ─
        case CaptureIconId::PropFontSize: {
            // 左侧挺拔利落的大写 A
            drawPolyline({ p(3.0f, 18.4f), p(7.2f, 5.6f), p(11.4f, 18.4f) }, false, stroke * 0.94f);
            rt->DrawLine(p(4.5f, 14.2f), p(9.9f, 14.2f), brush, stroke * 0.90f, roundStroke.Get());
            // 右侧垂直双向高度调节箭头
            rt->DrawLine(p(17.6f, 6.2f), p(17.6f, 17.8f), brush, stroke * 0.98f, roundStroke.Get());
            drawPolyline({ p(15.2f, 8.8f), p(17.6f, 6.0f), p(20.0f, 8.8f) }, false, stroke * 0.96f);
            drawPolyline({ p(15.2f, 15.2f), p(17.6f, 18.0f), p(20.0f, 15.2f) }, false, stroke * 0.96f);
            break;
        }

        // ── 36. 文字背景填充 (光学放大撑满 24x24 栅格的 45° 倾倒油漆桶 + 饱满颜料滴) ─
        case CaptureIconId::PropTextBackground: {
            // 1. 顶部提手微弧（紧贴上缘 2.0，视觉更舒展大气）
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> handleGeo;
                if (SUCCEEDED(factory->CreatePathGeometry(handleGeo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(handleGeo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(6.4f, 7.6f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddBezier(D2D1::BezierSegment(p(5.2f, 2.8f), p(9.6f, 1.4f), p(12.2f, 4.0f)));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(handleGeo.Get(), brush, stroke * 0.96f, roundStroke.Get());
                    }
                }
            } else {
                drawPolyline({ p(6.4f, 7.6f), p(7.6f, 3.0f), p(12.2f, 4.0f) }, false, stroke * 0.96f);
            }

            // 2. 桶内下半截颜料液面柔和半透填充
            if (auto liquidFill = makeSubBrush(0.28f)) {
                if (auto liqGeo = createPath({ p(2.4f, 12.2f), p(17.4f, 12.2f), p(10.0f, 19.6f) }, true)) {
                    rt->FillGeometry(liqGeo.Get(), liquidFill.Get());
                }
            }

            // 3. 饱满 45° 倾斜桶身轮廓（跨度撑满 2.2..17.6，有效视觉面积翻倍）
            drawPolyline({ p(2.2f, 12.0f), p(10.2f, 4.0f), p(17.8f, 11.6f), p(9.8f, 19.6f) }, true, stroke * 1.08f);
            rt->DrawLine(p(3.2f, 12.2f), p(17.2f, 12.2f), brush, stroke * 0.94f, roundStroke.Get());

            // 4. 右侧饱满颜料水滴
            bool drewDrop = false;
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> dropGeo;
                if (SUCCEEDED(factory->CreatePathGeometry(dropGeo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(dropGeo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(19.6f, 12.8f), D2D1_FIGURE_BEGIN_FILLED);
                        sink->AddBezier(D2D1::BezierSegment(p(22.4f, 16.0f), p(22.6f, 20.6f), p(19.6f, 20.8f)));
                        sink->AddBezier(D2D1::BezierSegment(p(16.6f, 20.6f), p(16.8f, 16.0f), p(19.6f, 12.8f)));
                        sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                        sink->Close();
                        rt->FillGeometry(dropGeo.Get(), decBrush);
                        if (decBrush != brush) {
                            rt->DrawGeometry(dropGeo.Get(), brush, stroke * 0.58f, roundStroke.Get());
                        }
                        drewDrop = true;
                    }
                }
            }
            if (!drewDrop) {
                rt->FillEllipse(D2D1::Ellipse(p(19.6f, 17.6f), 2.7f * s, 3.0f * s), decBrush);
            }
            break;
        }

        // ── 36b. 文字矩形外框 (清晰实线圆角框 + 居中两条淡化文本横线，与左侧两个 A 及油漆桶 0 撞图) ─
        case CaptureIconId::PropTextBoxBorder: {
            auto box = D2D1::RectF(p(3.2f, 4.2f).x, p(3.2f, 4.2f).y, p(20.8f, 19.8f).x, p(20.8f, 19.8f).y);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(box, 3.4f * s, 3.4f * s), brush, stroke * 1.08f, roundStroke.Get());
            if (auto txtBr = makeSubBrush(0.54f)) {
                rt->DrawLine(p(7.2f, 10.2f), p(16.8f, 10.2f), txtBr.Get(), stroke * 0.92f, roundStroke.Get());
                rt->DrawLine(p(7.2f, 14.0f), p(14.0f, 14.0f), txtBr.Get(), stroke * 0.92f, roundStroke.Get());
            } else {
                rt->DrawLine(p(7.2f, 10.2f), p(16.8f, 10.2f), brush, stroke * 0.86f, roundStroke.Get());
                rt->DrawLine(p(7.2f, 14.0f), p(14.0f, 14.0f), brush, stroke * 0.86f, roundStroke.Get());
            }
            break;
        }

        // ── 36c. 文字样式与预设设置图标 (Figma/macOS 满格三轨镂空调校滑块 SlidersHorizontal) ──
        case CaptureIconId::PropTextStyleMenu: {
            // 满格 24x24 光学栅格：三条清晰轨道在空心圆环旋钮处精准打断，彻底告别压扁蚂蚁点
            const float knobR = 2.65f * s;
            const float trackW = stroke * 0.96f;
            const float ringW = stroke * 1.02f;

            // 第 1 轨 (y = 5.4, 旋钮在右 x = 15.2)
            rt->DrawLine(p(3.0f, 5.4f), p(12.4f, 5.4f), brush, trackW, roundStroke.Get());
            rt->DrawLine(p(18.0f, 5.4f), p(21.0f, 5.4f), brush, trackW, roundStroke.Get());
            rt->DrawEllipse(D2D1::Ellipse(p(15.2f, 5.4f), knobR, knobR), brush, ringW);

            // 第 2 轨 (y = 12.0, 旋钮在左 x = 8.8)
            rt->DrawLine(p(3.0f, 12.0f), p(6.0f, 12.0f), brush, trackW, roundStroke.Get());
            rt->DrawLine(p(11.6f, 12.0f), p(21.0f, 12.0f), brush, trackW, roundStroke.Get());
            rt->DrawEllipse(D2D1::Ellipse(p(8.8f, 12.0f), knobR, knobR), brush, ringW);

            // 第 3 轨 (y = 18.6, 旋钮在右 x = 16.0)
            rt->DrawLine(p(3.0f, 18.6f), p(13.2f, 18.6f), brush, trackW, roundStroke.Get());
            rt->DrawLine(p(18.8f, 18.6f), p(21.0f, 18.6f), brush, trackW, roundStroke.Get());
            rt->DrawEllipse(D2D1::Ellipse(p(16.0f, 18.6f), knobR, knobR), brush, ringW);
            break;
        }

        // ── 36d. 曲线文字图标 (饱满挺拔 A + 高张力拱形轨迹 + 两端圆点，清晰区分普通 T) ───
        case CaptureIconId::PropCurvedText: {
            // 顶部居中挺拔字母 A（放大高度至 8.2 格，清晰饱满）
            drawPolyline({ p(8.5f, 11.8f), p(12.0f, 3.6f), p(15.5f, 11.8f) }, false, stroke * 0.98f);
            rt->DrawLine(p(9.7f, 9.3f), p(14.3f, 9.3f), brush, stroke * 0.90f, roundStroke.Get());
            // 下方高张力拱形曲线轨迹
            bool drewCurve = false;
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(3.4f, 19.4f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddBezier(D2D1::BezierSegment(p(8.0f, 12.6f), p(16.0f, 12.6f), p(20.6f, 19.4f)));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(geo.Get(), brush, stroke * 1.00f, roundStroke.Get());
                        drewCurve = true;
                    }
                }
            }
            if (!drewCurve) {
                drawPolyline({ p(3.4f, 19.4f), p(8.4f, 14.8f), p(15.6f, 14.8f), p(20.6f, 19.4f) }, false, stroke * 1.00f);
            }
            // 两端清脆圆点呼应曲线文字特性
            rt->FillEllipse(D2D1::Ellipse(p(3.4f, 19.4f), 1.85f * s, 1.85f * s), brush);
            rt->FillEllipse(D2D1::Ellipse(p(20.6f, 19.4f), 1.85f * s, 1.85f * s), brush);
            break;
        }

        // ── 36e. 曲线底线通道图标 (舒展居中拱形弧线 + 两端圆点，专供曲线文字底线色通道) ─
        case CaptureIconId::PropCurvePathLine: {
            bool drewCurve = false;
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(3.6f, 16.0f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddBezier(D2D1::BezierSegment(p(8.2f, 7.2f), p(15.8f, 7.2f), p(20.4f, 16.0f)));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(geo.Get(), brush, stroke * 1.08f, roundStroke.Get());
                        drewCurve = true;
                    }
                }
            }
            if (!drewCurve) {
                drawPolyline({ p(3.6f, 16.0f), p(8.6f, 10.0f), p(15.4f, 10.0f), p(20.4f, 16.0f) }, false, stroke * 1.08f);
            }
            rt->FillEllipse(D2D1::Ellipse(p(3.6f, 16.0f), 1.85f * s, 1.85f * s), brush);
            rt->FillEllipse(D2D1::Ellipse(p(20.4f, 16.0f), 1.85f * s, 1.85f * s), brush);
            break;
        }

        // ── 36f. 柔和投影开关图标 (前层清晰圆角方卡 + 右下偏移半透柔和投影层) ─────────
        case CaptureIconId::PropDropShadow: {
            // 右下柔和偏移投影层（42% 半透实心圆角块，层次一眼清晰）
            if (auto shBrush = makeSubBrush(0.36f)) {
                const auto shBox = D2D1::RectF(p(8.4f, 8.4f).x, p(8.4f, 8.4f).y, p(20.6f, 20.6f).x, p(20.6f, 20.6f).y);
                rt->FillRoundedRectangle(D2D1::RoundedRect(shBox, 2.8f * s, 2.8f * s), shBrush.Get());
            }
            // 前层清晰悬浮实线圆角卡片（左上偏移，与下方阴影形成直观立体浮空感）
            const auto fgBox = D2D1::RectF(p(3.6f, 3.6f).x, p(3.6f, 3.6f).y, p(15.8f, 15.8f).x, p(15.8f, 15.8f).y);
            if (auto fgFill = makeSubBrush(0.12f)) {
                rt->FillRoundedRectangle(D2D1::RoundedRect(fgBox, 2.8f * s, 2.8f * s), fgFill.Get());
            }
            rt->DrawRoundedRectangle(D2D1::RoundedRect(fgBox, 2.8f * s, 2.8f * s), brush, stroke * 1.04f, roundStroke.Get());
            break;
        }

        // ── 37. 反选区域 ───────────────────────────────────────────────────────────
        case CaptureIconId::ActionInvertSelection: {
            drawPolyline({ p(3.8f, 8.0f), p(3.8f, 3.8f), p(8.0f, 3.8f) }, false, stroke);
            drawPolyline({ p(16.0f, 3.8f), p(20.2f, 3.8f), p(20.2f, 8.0f) }, false, stroke);
            drawPolyline({ p(3.8f, 16.0f), p(3.8f, 20.2f), p(8.0f, 20.2f) }, false, stroke);
            drawPolyline({ p(16.0f, 20.2f), p(20.2f, 20.2f), p(20.2f, 16.0f) }, false, stroke);
            auto inner = D2D1::RectF(p(8.2f, 8.2f).x, p(8.2f, 8.2f).y, p(15.8f, 15.8f).x, p(15.8f, 15.8f).y);
            rt->FillRoundedRectangle(D2D1::RoundedRect(inner, 1.5f * s, 1.5f * s), brush);
            break;
        }

        // ── 38. 聚光灯工具（满格弱化暗场视窗 + 饱满居中高亮聚光亮环，0.1 秒直觉辨识） ───
        case CaptureIconId::ToolSpotlight: {
            if (auto dimBrush = makeSubBrush(0.42f)) {
                auto outerFrame = D2D1::RectF(p(2.6f, 3.6f).x, p(2.6f, 3.6f).y, p(21.4f, 20.4f).x, p(21.4f, 20.4f).y);
                rt->DrawRoundedRectangle(D2D1::RoundedRect(outerFrame, 3.0f * s, 3.0f * s), dimBrush.Get(), stroke * 0.90f, roundStroke.Get());
            }
            if (auto coreBrush = makeSubBrush(0.24f)) {
                rt->FillEllipse(D2D1::Ellipse(p(12.0f, 12.0f), 4.8f * s, 4.8f * s), coreBrush.Get());
            }
            rt->DrawEllipse(D2D1::Ellipse(p(12.0f, 12.0f), 5.2f * s, 5.2f * s), brush, stroke * 1.08f, roundStroke.Get());
            break;
        }

        // ── 39. 贴图编组与按组查看（双层叠放卡片 + 分组徽章圆点） ────────────────────
        case CaptureIconId::ActionPinGroup: {
            auto backBrush = makeSubBrush(0.58f);
            drawPolyline({ p(8.5f, 4.5f), p(19.8f, 4.5f), p(19.8f, 15.2f) },
                         false, stroke * 0.92f, backBrush ? backBrush.Get() : brush);
            auto frontCard = D2D1::RectF(p(4.0f, 7.8f).x, p(4.0f, 7.8f).y, p(16.8f, 19.8f).x, p(16.8f, 19.8f).y);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(frontCard, 2.2f * s, 2.2f * s), brush, stroke, roundStroke.Get());
            rt->FillEllipse(D2D1::Ellipse(p(8.2f, 12.0f), 1.65f * s, 1.65f * s), brush);
            rt->DrawLine(p(11.4f, 12.0f), p(14.4f, 12.0f), brush, stroke * 0.88f, roundStroke.Get());
            rt->DrawLine(p(6.8f, 16.0f), p(14.0f, 16.0f), brush, stroke * 0.85f, roundStroke.Get());
            break;
        }

        // ── 39b. 多点折线连接图标 (三段折线 + 4 枚顶点锚点) ────────────────────────────
        case CaptureIconId::PropPolyline: {
            const D2D1_POINT_2F v0 = p(4.2f, 17.6f);
            const D2D1_POINT_2F v1 = p(9.6f, 8.2f);
            const D2D1_POINT_2F v2 = p(14.8f, 15.0f);
            const D2D1_POINT_2F v3 = p(19.8f, 6.2f);
            drawPolyline({v0, v1, v2, v3}, false, stroke * 0.94f);
            const float dotR = 1.45f * s;
            rt->FillEllipse(D2D1::Ellipse(v0, dotR, dotR), brush);
            rt->FillEllipse(D2D1::Ellipse(v1, dotR, dotR), brush);
            rt->FillEllipse(D2D1::Ellipse(v2, dotR, dotR), brush);
            rt->FillEllipse(D2D1::Ellipse(v3, dotR, dotR), brush);
            break;
        }

        // ── 40. 折线 / 平滑样条曲线切换图标 (S 型贝塞尔曲线 + 端点圆环) ────────────────
        case CaptureIconId::PropSmoothCurve: {
            if (factory) {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf()))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(sink.GetAddressOf()))) {
                        sink->BeginFigure(p(4.4f, 18.0f), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddBezier(D2D1::BezierSegment(
                            p(4.4f, 8.0f),
                            p(19.6f, 16.0f),
                            p(19.6f, 6.0f)
                        ));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        sink->Close();
                        rt->DrawGeometry(geo.Get(), brush, stroke * 0.96f, roundStroke.Get());
                        rt->FillEllipse(D2D1::Ellipse(p(4.4f, 18.0f), 1.5f * s, 1.5f * s), brush);
                        rt->FillEllipse(D2D1::Ellipse(p(19.6f, 6.0f), 1.5f * s, 1.5f * s), brush);
                        break;
                    }
                }
            }
            drawPolyline({
                p(4.4f, 18.0f), p(6.2f, 12.0f), p(12.0f, 12.0f), p(17.8f, 12.0f), p(19.6f, 6.0f)
            }, false, stroke * 0.96f);
            rt->FillEllipse(D2D1::Ellipse(p(4.4f, 18.0f), 1.5f * s, 1.5f * s), brush);
            rt->FillEllipse(D2D1::Ellipse(p(19.6f, 6.0f), 1.5f * s, 1.5f * s), brush);
            break;
        }

        // ── 41. 鼠标穿透 / 幽灵模式（半透虚边视窗 + 穿透光标箭头） ───────────────────
        case CaptureIconId::ActionClickThrough: {
            if (auto subBr = makeSubBrush(0.45f)) {
                drawPolyline({ p(4.0f, 8.2f), p(4.0f, 4.2f), p(8.2f, 4.2f) }, false, stroke * 0.88f, subBr.Get());
                drawPolyline({ p(13.8f, 4.2f), p(18.2f, 4.2f), p(18.2f, 8.2f) }, false, stroke * 0.88f, subBr.Get());
                drawPolyline({ p(4.0f, 13.8f), p(4.0f, 18.2f), p(8.2f, 18.2f) }, false, stroke * 0.88f, subBr.Get());
            }
            auto ptrGeo = createPath({
                p(10.6f, 9.8f),
                p(10.6f, 19.6f),
                p(13.4f, 16.9f),
                p(15.6f, 20.6f),
                p(17.5f, 19.6f),
                p(15.3f, 15.9f),
                p(19.2f, 15.6f)
            }, true);
            if (ptrGeo) {
                if (auto fillBr = makeSubBrush(0.20f)) {
                    rt->FillGeometry(ptrGeo.Get(), fillBr.Get());
                }
                rt->DrawGeometry(ptrGeo.Get(), brush, stroke * 0.90f, roundStroke.Get());
            } else {
                drawPolyline({ p(10.8f, 10.0f), p(10.8f, 19.2f), p(14.0f, 16.2f), p(19.0f, 15.8f) }, true, stroke * 0.90f);
            }
            break;
        }

        // ── 42. 逆时针旋转 90°（与 ActionRotate 严格镜像对称） ──────────────────────
        case CaptureIconId::ActionRotateLeft: {
            drawCircularArc(D2D1::Point2F(cx, cy), 8.0f * s, 220.0f, 285.0f, stroke);
            drawPolyline({ p(4.5f, 3.8f), p(4.5f, 9.0f), p(9.7f, 9.0f) }, false, stroke);
            break;
        }

        // ── 43. 水平镜像翻转（垂直对称虚轴 + 左右镜像双翼） ─────────────────────────
        case CaptureIconId::ActionFlipHorizontal: {
            if (auto axisBr = makeSubBrush(0.55f)) {
                rt->DrawLine(p(12.0f, 3.8f), p(12.0f, 7.2f), axisBr.Get(), stroke * 0.85f, roundStroke.Get());
                rt->DrawLine(p(12.0f, 10.3f), p(12.0f, 13.7f), axisBr.Get(), stroke * 0.85f, roundStroke.Get());
                rt->DrawLine(p(12.0f, 16.8f), p(12.0f, 20.2f), axisBr.Get(), stroke * 0.85f, roundStroke.Get());
            }
            drawPolyline({ p(9.2f, 6.4f), p(3.8f, 12.0f), p(9.2f, 17.6f) }, true, stroke * 0.92f);
            if (auto rightFill = makeSubBrush(0.24f)) {
                if (auto rightGeo = createPath({ p(14.8f, 6.4f), p(20.2f, 12.0f), p(14.8f, 17.6f) }, true)) {
                    rt->FillGeometry(rightGeo.Get(), rightFill.Get());
                }
            }
            drawPolyline({ p(14.8f, 6.4f), p(20.2f, 12.0f), p(14.8f, 17.6f) }, true, stroke * 0.92f);
            break;
        }

        // ── 44. 垂直镜像翻转（水平对称虚轴 + 上下镜像双翼） ─────────────────────────
        case CaptureIconId::ActionFlipVertical: {
            if (auto axisBr = makeSubBrush(0.55f)) {
                rt->DrawLine(p(3.8f, 12.0f), p(7.2f, 12.0f), axisBr.Get(), stroke * 0.85f, roundStroke.Get());
                rt->DrawLine(p(10.3f, 12.0f), p(13.7f, 12.0f), axisBr.Get(), stroke * 0.85f, roundStroke.Get());
                rt->DrawLine(p(16.8f, 12.0f), p(20.2f, 12.0f), axisBr.Get(), stroke * 0.85f, roundStroke.Get());
            }
            drawPolyline({ p(6.4f, 9.2f), p(12.0f, 3.8f), p(17.6f, 9.2f) }, true, stroke * 0.92f);
            if (auto botFill = makeSubBrush(0.24f)) {
                if (auto botGeo = createPath({ p(6.4f, 14.8f), p(12.0f, 20.2f), p(17.6f, 14.8f) }, true)) {
                    rt->FillGeometry(botGeo.Get(), botFill.Get());
                }
            }
            drawPolyline({ p(6.4f, 14.8f), p(12.0f, 20.2f), p(17.6f, 14.8f) }, true, stroke * 0.92f);
            break;
        }

        // ── 45. 多贴图网格整理（2x2 圆角微晶卡片阵列） ─────────────────────────────
        case CaptureIconId::ActionArrangeGrid: {
            const auto b1 = D2D1::RectF(p(4.0f, 4.0f).x, p(4.0f, 4.0f).y, p(10.6f, 10.6f).x, p(10.6f, 10.6f).y);
            const auto b2 = D2D1::RectF(p(13.4f, 4.0f).x, p(13.4f, 4.0f).y, p(20.0f, 10.6f).x, p(20.0f, 10.6f).y);
            const auto b3 = D2D1::RectF(p(4.0f, 13.4f).x, p(4.0f, 13.4f).y, p(10.6f, 20.0f).x, p(10.6f, 20.0f).y);
            const auto b4 = D2D1::RectF(p(13.4f, 13.4f).x, p(13.4f, 13.4f).y, p(20.0f, 20.0f).x, p(20.0f, 20.0f).y);
            const float r = 1.6f * s;
            rt->DrawRoundedRectangle(D2D1::RoundedRect(b1, r, r), brush, stroke * 0.88f, roundStroke.Get());
            rt->DrawRoundedRectangle(D2D1::RoundedRect(b2, r, r), brush, stroke * 0.88f, roundStroke.Get());
            rt->DrawRoundedRectangle(D2D1::RoundedRect(b3, r, r), brush, stroke * 0.88f, roundStroke.Get());
            rt->DrawRoundedRectangle(D2D1::RoundedRect(b4, r, r), brush, stroke * 0.88f, roundStroke.Get());
            break;
        }

        // ── 45b. 外部打开链接 (标准开放方框 + 右上斜箭头) ────────────────────────────
        case CaptureIconId::ActionOpenLink: {
            // 左下开放圆角外框（避让右上角箭头出口）
            drawPolyline({ p(14.5f, 5.5f), p(6.0f, 5.5f), p(6.0f, 18.0f), p(18.5f, 18.0f), p(18.5f, 9.5f) }, false, stroke * 0.92f);
            // 右上斜出箭头杆与箭翼
            rt->DrawLine(p(11.2f, 12.8f), p(19.0f, 5.0f), brush, stroke * 0.96f, roundStroke.Get());
            drawPolyline({ p(14.2f, 5.0f), p(19.0f, 5.0f), p(19.0f, 9.8f) }, false, stroke * 0.96f);
            break;
        }

        // ── 46. 子菜单右向展开折角 (Chevron Right) ─────────────────────────────────
        case CaptureIconId::UiChevronRight: {
            drawPolyline({ p(9.2f, 6.2f), p(15.0f, 12.0f), p(9.2f, 17.8f) }, false, stroke * 0.96f);
            break;
        }

        // ── 47. 平滑零锯齿双周期正弦波浪线型图标（严格居中对称，告别锯齿毛刺） ──────
        case CaptureIconId::PropWavyLine: {
            const float availW = (std::max)(10.0f * scale, (rect.right - rect.left) - 10.0f * scale);
            const float lineW = (std::min)(availW, 20.0f * scale);
            const float x0 = cx - lineW * 0.5f;
            const float amp = (std::min)(2.6f * scale, (rect.bottom - rect.top) * 0.16f);
            constexpr int kSamples = 36;
            std::vector<D2D1_POINT_2F> wavePts;
            wavePts.reserve(kSamples + 1);
            for (int i = 0; i <= kSamples; ++i) {
                const float t = static_cast<float>(i) / static_cast<float>(kSamples);
                const float x = x0 + t * lineW;
                const float y = cy + std::sin(t * 2.0f * 6.2831853f) * amp;
                wavePts.push_back(D2D1::Point2F(x, y));
            }
            drawPolyline(wavePts, false, (std::max)(1.45f * scale, stroke * 0.94f), decBrush);
            break;
        }

        // ── 48. 选中文字荧光笔图标 (去 A 纯图形：斜切高定荧光马克笔 + 宽幅通透荧光涂抹带) ──
        case CaptureIconId::TextMarkupHighlight: {
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> bandSoft, bandCore;
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> srcAccent;
            if (SUCCEEDED(decBrush->QueryInterface(IID_PPV_ARGS(&srcAccent))) && srcAccent) {
                D2D1_COLOR_F cSoft = srcAccent->GetColor();
                cSoft.a = (decBrush == brush) ? (cSoft.a * 0.30f) : 0.40f;
                rt->CreateSolidColorBrush(cSoft, bandSoft.GetAddressOf());
                D2D1_COLOR_F cCore = srcAccent->GetColor();
                cCore.a = (decBrush == brush) ? (cCore.a * 0.78f) : 0.96f;
                rt->CreateSolidColorBrush(cCore, bandCore.GetAddressOf());
            }
            // 底部宽幅斜切荧光涂抹色带（大视窗、极具荧光笔质感）
            const std::vector<D2D1_POINT_2F> bandQuad = {
                p(3.2f, 15.2f), p(21.4f, 15.2f), p(20.0f, 20.6f), p(2.0f, 20.6f)
            };
            if (auto geo = createPath(bandQuad, true)) {
                rt->FillGeometry(geo.Get(), bandSoft ? static_cast<ID2D1Brush*>(bandSoft.Get()) : decBrush);
            }
            rt->DrawLine(p(2.6f, 20.0f), p(20.2f, 20.0f),
                         bandCore ? static_cast<ID2D1Brush*>(bandCore.Get()) : decBrush,
                         stroke * 1.24f, roundStroke.Get());
            // 45° 斜切马克笔身 + 笔尖高亮色块
            drawPolyline({ p(7.6f, 12.2f), p(15.6f, 4.2f), p(19.8f, 8.4f), p(11.8f, 16.4f) },
                         true, stroke * 1.02f, brush);
            const std::vector<D2D1_POINT_2F> nibQuad = {
                p(7.6f, 12.2f), p(11.8f, 16.4f), p(8.4f, 18.0f), p(5.8f, 15.4f)
            };
            if (auto nibGeo = createPath(nibQuad, true)) {
                rt->FillGeometry(nibGeo.Get(), bandCore ? static_cast<ID2D1Brush*>(bandCore.Get()) : decBrush);
            }
            break;
        }

        // ── 49. 选中文字手绘波浪线图标 (去 A 纯图形：居中大气宽舒手绘波浪丝带) ───────
        case CaptureIconId::TextMarkupWavy: {
            std::vector<D2D1_POINT_2F> wavePts;
            wavePts.reserve(29);
            for (int i = 0; i <= 28; ++i) {
                const float t = static_cast<float>(i) / 28.0f;
                const float x = 2.4f + t * 19.2f;
                const float arch = -std::sin(t * 3.14159265f) * 0.50f;
                const float y = 12.2f + arch + std::sin(t * 1.55f * 6.2831853f) * 3.55f;
                wavePts.push_back(p(x, y));
            }
            // 柔雾下影丝带，增强立体墨水高级感
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> srcAccent, shadowBrush;
            if (SUCCEEDED(decBrush->QueryInterface(IID_PPV_ARGS(&srcAccent))) && srcAccent) {
                D2D1_COLOR_F sc = srcAccent->GetColor();
                sc.a *= 0.24f;
                rt->CreateSolidColorBrush(sc, shadowBrush.GetAddressOf());
            }
            if (shadowBrush) {
                std::vector<D2D1_POINT_2F> shadowPts;
                shadowPts.reserve(wavePts.size());
                for (const auto& pt : wavePts) {
                    shadowPts.push_back(D2D1::Point2F(pt.x, pt.y + 1.4f * s));
                }
                drawPolyline(shadowPts, false, stroke * 1.68f, shadowBrush.Get());
            }
            drawPolyline(wavePts, false, stroke * 1.56f, decBrush);
            break;
        }

        // ── 50. 选中文字手绘醒目直线图标 (去 A 纯图形：居中大气微弧马克笔重点直线) ───
        case CaptureIconId::TextMarkupUnderline: {
            std::vector<D2D1_POINT_2F> strokePts;
            strokePts.reserve(17);
            for (int i = 0; i <= 16; ++i) {
                const float t = static_cast<float>(i) / 16.0f;
                const float x = 2.4f + t * 19.2f;
                const float y = 12.6f - std::sin(t * 3.14159265f) * 1.35f - t * 0.45f;
                strokePts.push_back(p(x, y));
            }
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> srcAccent, shadowBrush;
            if (SUCCEEDED(decBrush->QueryInterface(IID_PPV_ARGS(&srcAccent))) && srcAccent) {
                D2D1_COLOR_F sc = srcAccent->GetColor();
                sc.a *= 0.24f;
                rt->CreateSolidColorBrush(sc, shadowBrush.GetAddressOf());
            }
            if (shadowBrush) {
                std::vector<D2D1_POINT_2F> shadowPts;
                shadowPts.reserve(strokePts.size());
                for (const auto& pt : strokePts) {
                    shadowPts.push_back(D2D1::Point2F(pt.x, pt.y + 1.5f * s));
                }
                drawPolyline(shadowPts, false, stroke * 1.78f, shadowBrush.Get());
            }
            drawPolyline(strokePts, false, stroke * 1.64f, decBrush);
            break;
        }

        // ── 51. 选中文字原位无痕改字图标 (去 A 纯图形：高定斜角编辑钢笔 + 底部编辑基线) ──
        case CaptureIconId::TextReplaceEdit: {
            // 主体居中斜角编辑笔
            drawPolyline({ p(4.8f, 16.8f), p(6.0f, 12.6f), p(14.6f, 4.0f), p(18.8f, 8.2f), p(10.2f, 16.8f) },
                         true, stroke * 1.06f, brush);
            rt->DrawLine(p(12.6f, 6.0f), p(16.8f, 10.2f), decBrush, stroke * 1.06f, roundStroke.Get());
            // 底部精致编辑基线（主题高亮色点睛）
            rt->DrawLine(p(4.0f, 20.2f), p(20.0f, 20.2f), decBrush, stroke * 1.24f, roundStroke.Get());
            break;
        }

        default:
            break;
    }
}

void CaptureVectorIcons::drawCustomColorIndicator(ID2D1RenderTarget* rt,
                                                  const D2D1_RECT_F& rect,
                                                  const MarkupColor& refColor,
                                                  float scale,
                                                  bool isDark,
                                                  bool showActiveColorDot) {
    if (!rt) return;
    const float cx = (rect.left + rect.right) * 0.5f;
    const float cy = (rect.top + rect.bottom) * 0.5f;
    const float maxDim = (std::min)(rect.right - rect.left, rect.bottom - rect.top);
    const float iconSize = (maxDim > 6.0f) ? (std::min)(19.5f * scale, maxDim * 0.86f) : (19.5f * scale);
    const float unit = iconSize / 24.0f;
    if (unit <= 0.08f) return;

    auto pt = [&](float x, float y) noexcept -> D2D1_POINT_2F {
        return D2D1::Point2F(cx + (x - 12.0f) * unit, cy + (y - 12.0f) * unit);
    };

    Microsoft::WRL::ComPtr<ID2D1Factory> factory;
    rt->GetFactory(&factory);
    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> roundCapStyle;
    if (factory) {
        const D2D1_STROKE_STYLE_PROPERTIES props = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_LINE_JOIN_ROUND);
        factory->CreateStrokeStyle(props, nullptr, 0, &roundCapStyle);
    }

    // 1. 极简 Lucide 画家调色盘贝塞尔轮廓（右下角优雅拇指内凹弧湾，彻底零丑十字与套娃环）
    if (factory) {
        Microsoft::WRL::ComPtr<ID2D1PathGeometry> palGeo;
        Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
        if (SUCCEEDED(factory->CreatePathGeometry(palGeo.GetAddressOf())) && palGeo &&
            SUCCEEDED(palGeo->Open(sink.GetAddressOf())) && sink) {
            sink->BeginFigure(pt(12.0f, 2.5f), D2D1_FIGURE_BEGIN_FILLED);
            sink->AddBezier(D2D1::BezierSegment(pt(6.75f, 2.5f), pt(2.5f, 6.75f), pt(2.5f, 12.0f)));
            sink->AddBezier(D2D1::BezierSegment(pt(2.5f, 17.25f), pt(6.75f, 21.5f), pt(12.0f, 21.5f)));
            sink->AddBezier(D2D1::BezierSegment(pt(12.88f, 21.5f), pt(13.57f, 20.79f), pt(13.57f, 19.91f)));
            sink->AddBezier(D2D1::BezierSegment(pt(13.57f, 19.51f), pt(13.42f, 19.15f), pt(13.18f, 18.88f)));
            sink->AddBezier(D2D1::BezierSegment(pt(12.94f, 18.62f), pt(12.80f, 18.27f), pt(12.80f, 17.89f)));
            sink->AddBezier(D2D1::BezierSegment(pt(12.80f, 17.07f), pt(13.46f, 16.41f), pt(14.28f, 16.41f)));
            sink->AddLine(pt(16.28f, 16.41f));
            sink->AddBezier(D2D1::BezierSegment(pt(19.16f, 16.41f), pt(21.50f, 14.07f), pt(21.50f, 11.19f)));
            sink->AddBezier(D2D1::BezierSegment(pt(21.50f, 6.39f), pt(17.25f, 2.5f), pt(12.0f, 2.5f)));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);

            if (SUCCEEDED(sink->Close())) {
                // 柔和半透明微晶盘面底衬，赋予深浅主题下的温润层次感
                Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> bodyFillBrush;
                rt->CreateSolidColorBrush(
                    isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.09f)
                           : D2D1::ColorF(15 / 255.0f, 23 / 255.0f, 42 / 255.0f, 0.055f),
                    bodyFillBrush.GetAddressOf());
                if (bodyFillBrush) {
                    rt->FillGeometry(palGeo.Get(), bodyFillBrush.Get());
                }

                // 与工具栏图标完全同源的高对比纤细圆角描边
                Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> outlineBrush;
                rt->CreateSolidColorBrush(
                    isDark ? D2D1::ColorF(241 / 255.0f, 245 / 255.0f, 249 / 255.0f, 0.94f)
                           : D2D1::ColorF( 30 / 255.0f,  41 / 255.0f,  59 / 255.0f, 0.90f),
                    outlineBrush.GetAddressOf());
                if (outlineBrush) {
                    const float strokeW = (std::max)(1.35f * scale, 1.78f * unit);
                    rt->DrawGeometry(palGeo.Get(), outlineBrush.Get(), strokeW, roundCapStyle.Get());
                }
            }
        }
    }

    // 2. 沿调色盘左→上→右平滑内弧排布的 4 颗精致宝石颜料微点（中心区域保持绝对纯净留白）
    static const D2D1_COLOR_F kPigmentColors[4] = {
        D2D1::ColorF(239 / 255.0f,  68 / 255.0f,  68 / 255.0f, 1.0f), // 珊瑚红 #EF4444
        D2D1::ColorF(245 / 255.0f, 158 / 255.0f,  11 / 255.0f, 1.0f), // 琥珀金 #F59E0B
        D2D1::ColorF( 16 / 255.0f, 185 / 255.0f, 129 / 255.0f, 1.0f), // 翡翠绿 #10B981
        D2D1::ColorF( 59 / 255.0f, 130 / 255.0f, 246 / 255.0f, 1.0f), // 科技蓝 #3B82F6
    };
    const D2D1_POINT_2F pigmentPts[4] = {
        pt(6.7f, 12.6f),
        pt(8.6f, 7.8f),
        pt(13.4f, 6.8f),
        pt(17.3f, 10.6f),
    };
    const float dotR = 1.62f * unit;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> dotBrush;
    rt->CreateSolidColorBrush(kPigmentColors[0], dotBrush.GetAddressOf());
    if (dotBrush) {
        for (int i = 0; i < 4; ++i) {
            dotBrush->SetColor(kPigmentColors[i]);
            rt->FillEllipse(D2D1::Ellipse(pigmentPts[i], dotR, dotR), dotBrush.Get());
        }
    }

    // 3. 当且仅当显式激活非预设自定义色时，在右下角拇指弧湾天然留白处优雅点亮当前真色微珠
    if (showActiveColorDot && !refColor.isAuto()) {
        const D2D1_POINT_2F badgeCenter = pt(18.6f, 18.8f);
        const float badgeR = 2.65f * unit;
        const float alpha = (refColor.a > 0) ? (refColor.a / 255.0f) : 1.0f;

        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> haloBrush;
        rt->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(30 / 255.0f, 41 / 255.0f, 59 / 255.0f, 0.96f)
                   : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f),
            haloBrush.GetAddressOf());
        if (haloBrush) {
            rt->FillEllipse(D2D1::Ellipse(badgeCenter, badgeR + 0.95f * unit, badgeR + 0.95f * unit), haloBrush.Get());
        }

        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> activeDotBrush;
        rt->CreateSolidColorBrush(
            D2D1::ColorF(refColor.r / 255.0f, refColor.g / 255.0f, refColor.b / 255.0f, alpha),
            activeDotBrush.GetAddressOf());
        if (activeDotBrush) {
            rt->FillEllipse(D2D1::Ellipse(badgeCenter, badgeR, badgeR), activeDotBrush.Get());
        }

        const float lum = (0.299f * refColor.r + 0.587f * refColor.g + 0.114f * refColor.b) / 255.0f;
        if (lum > 0.80f || lum < 0.18f) {
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> rimBrush;
            rt->CreateSolidColorBrush(
                lum > 0.80f ? D2D1::ColorF(15 / 255.0f, 23 / 255.0f, 42 / 255.0f, 0.30f)
                            : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.30f),
                rimBrush.GetAddressOf());
            if (rimBrush) {
                rt->DrawEllipse(D2D1::Ellipse(badgeCenter, badgeR, badgeR), rimBrush.Get(), 0.75f * unit);
            }
        }
    }
}

void CaptureVectorIcons::drawPresetColorSwatch(ID2D1RenderTarget* rt,
                                               const D2D1_RECT_F& rect,
                                               const MarkupColor& color,
                                               float scale,
                                               bool isHovered,
                                               ID2D1Brush* hoverBrush) {
    if (!rt) return;
    const float cx = (rect.left + rect.right) * 0.5f;
    const float cy = (rect.top + rect.bottom) * 0.5f;
    const float halfSide = (isHovered ? (17.5f * 0.5f + 0.9f) : (17.5f * 0.5f)) * scale;
    const float cornerR = 5.2f * scale;
    const D2D1_RECT_F box = D2D1::RectF(cx - halfSide, cy - halfSide, cx + halfSide, cy + halfSide);
    const D2D1_ROUNDED_RECT swatchRect = D2D1::RoundedRect(box, cornerR, cornerR);

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> colorBrush, rimBrush, sheenBrush;
    rt->CreateSolidColorBrush(
        D2D1::ColorF(color.r / 255.0f, color.g / 255.0f, color.b / 255.0f, 1.0f),
        &colorBrush);
    if (colorBrush) {
        rt->FillRoundedRectangle(swatchRect, colorBrush.Get());
    }

    // 暗房微晶宝石高光内边：深色/纯黑色块在黑曜石面板上带柔和冷银轮廓，亮色块带温和内折射光
    const float luma = 0.2126f * (color.r / 255.0f) + 0.7152f * (color.g / 255.0f) + 0.0722f * (color.b / 255.0f);
    rt->CreateSolidColorBrush(
        luma < 0.22f
            ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f)
            : (luma > 0.85f ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.20f)
                            : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)),
        &rimBrush);
    if (rimBrush) {
        rt->DrawRoundedRectangle(swatchRect, rimBrush.Get(), 1.0f * scale);
    }

    // 顶部 1px 微弧折射高光（赋予高定珠宝按键质感）
    rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, luma > 0.85f ? 0.40f : 0.26f), &sheenBrush);
    if (sheenBrush) {
        const float inset = 1.6f * scale;
        rt->DrawLine(
            D2D1::Point2F(box.left + cornerR * 0.7f, box.top + inset),
            D2D1::Point2F(box.right - cornerR * 0.7f, box.top + inset),
            sheenBrush.Get(), 0.9f * scale);
    }

    // 悬停态优雅纯白纤细呼吸外环
    if (isHovered) {
        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> hoverRing;
        rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.72f), &hoverRing);
        const float hoverHalf = halfSide + 1.8f * scale;
        const float hoverR = cornerR + 1.5f * scale;
        rt->DrawRoundedRectangle(
            D2D1::RoundedRect(
                D2D1::RectF(cx - hoverHalf, cy - hoverHalf, cx + hoverHalf, cy + hoverHalf),
                hoverR, hoverR),
            hoverRing ? hoverRing.Get() : hoverBrush, 1.25f * scale);
    }
}

bool CaptureVectorIcons::drawBeautyShellButtonContent(ID2D1RenderTarget* rt,
                                                      ID2D1Factory* factory,
                                                      IDWriteTextFormat* textFormat,
                                                      const ToolbarButton& button,
                                                      const D2D1_RECT_F& rect,
                                                      ID2D1Brush* brush,
                                                      float scale) {
    if (!rt || !brush) return false;

    struct DWriteAlignScope {
        IDWriteTextFormat* fmt = nullptr;
        DWRITE_TEXT_ALIGNMENT oldTextAlign = DWRITE_TEXT_ALIGNMENT_LEADING;
        DWRITE_PARAGRAPH_ALIGNMENT oldParaAlign = DWRITE_PARAGRAPH_ALIGNMENT_NEAR;
        DWRITE_WORD_WRAPPING oldWrap = DWRITE_WORD_WRAPPING_WRAP;
        explicit DWriteAlignScope(IDWriteTextFormat* f) : fmt(f) {
            if (fmt) {
                oldTextAlign = fmt->GetTextAlignment();
                oldParaAlign = fmt->GetParagraphAlignment();
                oldWrap = fmt->GetWordWrapping();
                fmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
        }
        ~DWriteAlignScope() {
            if (fmt) {
                fmt->SetTextAlignment(oldTextAlign);
                fmt->SetParagraphAlignment(oldParaAlign);
                fmt->SetWordWrapping(oldWrap);
            }
        }
    };

    const float cy = (rect.top + rect.bottom) * 0.5f;
    const float rightInset = button.hasDropdown ? 10.5f * scale : 4.0f * scale;

    auto drawIconStepper = [&](CaptureIconId iconId) {
        if (button.label.empty()) {
            renderIcon(rt, factory, iconId, rect, brush, scale);
            return;
        }
        const float btnH = rect.bottom - rect.top;
        const float iconBoxSz = (std::min)(btnH * 0.84f, 26.8f * scale);
        const float iconCx = rect.left + 13.0f * scale;
        const D2D1_RECT_F iconBox = D2D1::RectF(
            iconCx - iconBoxSz * 0.5f, cy - iconBoxSz * 0.5f,
            iconCx + iconBoxSz * 0.5f, cy + iconBoxSz * 0.5f);
        renderIcon(rt, factory, iconId, iconBox, brush, scale);
        if (textFormat) {
            const float textLeft = rect.left + 21.5f * scale;
            const D2D1_RECT_F textRect = D2D1::RectF(
                textLeft, rect.top, (std::max)(textLeft, rect.right - rightInset), rect.bottom);
            DWriteAlignScope scope(textFormat);
            rt->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                         textFormat, textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    };

    switch (button.command) {
        case ToolbarCommand::CycleBeautyStyle: {
            const bool isMacWindow = (button.intParam == static_cast<int>(BeautyShellStyle::MacOsWindow));
            const float iconW = 13.0f * scale;
            const float iconH = 10.0f * scale;
            const float iconL = rect.left + 6.5f * scale;
            const float iconT = cy - iconH * 0.5f;
            const D2D1_RECT_F frameRc = D2D1::RectF(iconL, iconT, iconL + iconW, iconT + iconH);
            const float strokeW = (std::max)(1.1f, 1.25f * scale);

            if (isMacWindow) {
                // 迷你 macOS 窗口轮廓：圆角窗框 + 顶栏分隔线 + 红/黄/绿三颗交通灯微点
                rt->DrawRoundedRectangle(D2D1::RoundedRect(frameRc, 2.2f * scale, 2.2f * scale), brush, strokeW);
                const float barY = iconT + 3.8f * scale;
                rt->DrawLine(D2D1::Point2F(iconL + 0.6f * scale, barY),
                             D2D1::Point2F(iconL + iconW - 0.6f * scale, barY),
                             brush, 0.85f * scale);
                const float dotY = iconT + 2.0f * scale;
                const float dotR = 0.85f * scale;
                const std::array<D2D1_COLOR_F, 3> trafficColors = {{
                    D2D1::ColorF(255.0f / 255.0f, 95.0f / 255.0f, 86.0f / 255.0f, 1.0f),
                    D2D1::ColorF(255.0f / 255.0f, 189.0f / 255.0f, 46.0f / 255.0f, 1.0f),
                    D2D1::ColorF(39.0f / 255.0f, 201.0f / 255.0f, 63.0f / 255.0f, 1.0f),
                }};
                for (size_t di = 0; di < trafficColors.size(); ++di) {
                    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> dotBrush;
                    if (SUCCEEDED(rt->CreateSolidColorBrush(trafficColors[di], dotBrush.GetAddressOf())) && dotBrush) {
                        const float dotX = iconL + (2.6f + static_cast<float>(di) * 2.3f) * scale;
                        rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dotX, dotY), dotR, dotR), dotBrush.Get());
                    }
                }
            } else {
                // 迷你画布衬底轮廓：圆角外画框 + 居中悬浮微卡片
                rt->DrawRoundedRectangle(D2D1::RoundedRect(frameRc, 2.2f * scale, 2.2f * scale), brush, strokeW);
                const float insetX = 2.8f * scale;
                const float insetY = 2.4f * scale;
                const D2D1_RECT_F innerRc = D2D1::RectF(
                    frameRc.left + insetX, frameRc.top + insetY,
                    frameRc.right - insetX, frameRc.bottom - insetY);
                rt->FillRoundedRectangle(D2D1::RoundedRect(innerRc, 1.1f * scale, 1.1f * scale), brush);
            }

            if (!button.label.empty() && textFormat) {
                const float textLeft = iconL + iconW + 3.5f * scale;
                const D2D1_RECT_F textRect = D2D1::RectF(
                    textLeft, rect.top, (std::max)(textLeft, rect.right - rightInset), rect.bottom);
                DWriteAlignScope scope(textFormat);
                rt->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                             textFormat, textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            return true;
        }

        case ToolbarCommand::CycleBeautyMacTheme: {
            const auto macTheme = static_cast<BeautyMacTheme>(
                std::clamp(button.intParam, 0, static_cast<int>(BeautyMacTheme::COUNT) - 1));
            const float dotR = 4.2f * scale;
            const float dotX = rect.left + 10.0f * scale;
            const float dotY = cy;
            const auto ell = D2D1::Ellipse(D2D1::Point2F(dotX, dotY), dotR, dotR);

            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> lightBr, darkBr;
            rt->CreateSolidColorBrush(D2D1::ColorF(243.0f / 255.0f, 245.0f / 255.0f, 249.0f / 255.0f, 1.0f), lightBr.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(36.0f / 255.0f, 41.0f / 255.0f, 52.0f / 255.0f, 1.0f), darkBr.GetAddressOf());

            if (macTheme == BeautyMacTheme::Light) {
                if (lightBr) rt->FillEllipse(ell, lightBr.Get());
            } else if (macTheme == BeautyMacTheme::Dark) {
                if (darkBr) rt->FillEllipse(ell, darkBr.Get());
            } else {
                // 自动外观：左亮右暗双半圆对比微章，直觉呈现亮暗自适应
                if (lightBr) rt->FillEllipse(ell, lightBr.Get());
                if (darkBr) {
                    rt->PushAxisAlignedClip(
                        D2D1::RectF(dotX, dotY - dotR - 1.0f * scale, dotX + dotR + 1.0f * scale, dotY + dotR + 1.0f * scale),
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    rt->FillEllipse(ell, darkBr.Get());
                    rt->PopAxisAlignedClip();
                }
            }
            rt->DrawEllipse(ell, brush, (std::max)(1.0f, 1.1f * scale));

            if (!button.label.empty() && textFormat) {
                const float textLeft = dotX + dotR + 4.0f * scale;
                const D2D1_RECT_F textRect = D2D1::RectF(
                    textLeft, rect.top, (std::max)(textLeft, rect.right - rightInset), rect.bottom);
                DWriteAlignScope scope(textFormat);
                rt->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                             textFormat, textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            return true;
        }

        case ToolbarCommand::CycleBeautyBg: {
            const auto pal = resolveBeautyPaletteRgb(static_cast<BeautyBackgroundType>(
                std::clamp(button.intParam, 0, static_cast<int>(BeautyBackgroundType::COUNT) - 1)));
            const D2D1_COLOR_F c1 = D2D1::ColorF(pal.c1.r / 255.0f, pal.c1.g / 255.0f, pal.c1.b / 255.0f, 1.0f);
            const D2D1_COLOR_F c3 = D2D1::ColorF(pal.c3.r / 255.0f, pal.c3.g / 255.0f, pal.c3.b / 255.0f, 1.0f);
            const float dotR = 3.8f * scale;
            const float dotX = rect.left + 8.5f * scale;
            const float dotY = cy;
            Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> dotGrad;
            Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> stops;
            D2D1_GRADIENT_STOP gs[2] = {{0.0f, c1}, {1.0f, c3}};
            if (SUCCEEDED(rt->CreateGradientStopCollection(gs, 2, stops.GetAddressOf())) &&
                SUCCEEDED(rt->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(
                        D2D1::Point2F(dotX - dotR, dotY - dotR),
                        D2D1::Point2F(dotX + dotR, dotY + dotR)),
                    stops.Get(), dotGrad.GetAddressOf()))) {
                rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dotX, dotY), dotR, dotR), dotGrad.Get());
            }
            if (!button.label.empty() && textFormat) {
                const float bgRightInset = button.hasDropdown ? 9.5f * scale : 3.0f * scale;
                const float textLeft = dotX + dotR + 3.5f * scale;
                const D2D1_RECT_F textRect = D2D1::RectF(
                    textLeft, rect.top, (std::max)(textLeft, rect.right - bgRightInset), rect.bottom);
                DWriteAlignScope scope(textFormat);
                rt->DrawText(button.label.c_str(), static_cast<UINT32>(button.label.size()),
                             textFormat, textRect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            return true;
        }

        case ToolbarCommand::CycleBeautyPadding: {
            drawIconStepper(CaptureIconId::PropPadding);
            return true;
        }

        case ToolbarCommand::CycleBeautyRadius: {
            drawIconStepper(CaptureIconId::PropCornerRadius);
            return true;
        }

        default:
            return false;
    }
}

} // namespace tools3000::capture

