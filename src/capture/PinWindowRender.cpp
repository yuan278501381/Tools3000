// ─────────────────────────────────────────────────────────────────────────────
// PinWindowRender.cpp — 贴图窗口 Direct2D / DirectWrite 渲染管线子模块
//
// 职责:
//   - Direct2D 渲染目标、二维超长瓦片位图与 DirectWrite 字体资源管理
//   - 悬停淡入动画状态与外置伴随工具栏 / 单例外扩幽灵边框同步
//   - 全场景贴图纯净画布合成渲染（主图/像素网格/OCR 选字/悬浮工坊/原位改字焦框/二维码徽章）
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/PinWindowInternal.h"
#include "capture/PinFoldThumbnailPolicy.h"
#include "core/i18n/UiI18n.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/FloatingGlassBar.h"
#include "capture/PinContextMenu.h"
#include "capture/PinGroupBarOverlay.h"
#include "capture/PinGroupManager.h"
#include "capture/PinInputController.h"
#include "capture/PinFloatingBarWindow.h"
#include "capture/PinNotePopup.h"
#include "capture/PinNoteCaptionWindow.h"
#include "capture/PinBorderChromeWindow.h"
#include "capture/TextAnnotationHelper.h"
#include "capture/TextReplaceEngine.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "ocr/DeepOcrEngine.h"

#include <opencv2/imgproc.hpp>
#include <d2d1_1.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <format>
#include <string>
#include <utility>
#include <vector>

namespace tools3000::capture {

using namespace Microsoft::WRL;
using namespace pin_detail;

bool PinWindow::ensureTextResources(float dpiScale) {
    const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    const bool isZh = tools3000::core::isUiLanguageChinese();

    if (!m_dwriteFactory) {
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf())))) {
            return false;
        }
    }

    const int currentLangId = static_cast<int>(tools3000::core::UiI18n::getEffectiveLanguage());
    if (m_uiLeadTextFormat && m_uiCenterTextFormat &&
        std::abs(m_cachedTextScale - safeScale) <= 0.005f &&
        m_cachedTextChinese == isZh &&
        m_cachedTextLangId == currentLangId) {
        return true;
    }

    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();
    const float fontPx = (std::max)(12.0f, 12.0f * safeScale);

    ComPtr<IDWriteTextFormat> leadFmt;
    ComPtr<IDWriteTextFormat> centerFmt;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            fontPx, localeName, leadFmt.GetAddressOf())) ||
        FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            fontPx, localeName, centerFmt.GetAddressOf()))) {
        return false;
    }

    leadFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    leadFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    leadFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(leadFmt.Get());

    centerFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    centerFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    centerFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(centerFmt.Get());

    ComPtr<IDWriteInlineObject> leadEllipsis;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(leadFmt.Get(), &leadEllipsis))) {
        DWRITE_TRIMMING trimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        leadFmt->SetTrimming(&trimming, leadEllipsis.Get());
    }
    ComPtr<IDWriteInlineObject> centerEllipsis;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(centerFmt.Get(), &centerEllipsis))) {
        DWRITE_TRIMMING trimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        centerFmt->SetTrimming(&trimming, centerEllipsis.Get());
    }

    m_uiLeadTextFormat = std::move(leadFmt);
    m_uiCenterTextFormat = std::move(centerFmt);
    m_cachedTextScale = safeScale;
    m_cachedTextChinese = isZh;
    m_cachedTextLangId = currentLangId;
    return true;
}

float PinWindow::measureUiTextWidth(const std::wstring& text, float dpiScale) {
    if (text.empty()) return 0.0f;
    const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    if (ensureTextResources(safeScale) && m_dwriteFactory && m_uiLeadTextFormat) {
        ComPtr<IDWriteTextLayout> layout;
        if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                text.c_str(), static_cast<UINT32>(text.size()),
                m_uiLeadTextFormat.Get(),
                4096.0f * (std::max)(1.0f, safeScale),
                128.0f * (std::max)(1.0f, safeScale),
                layout.GetAddressOf())) && layout) {
            DWRITE_TEXT_METRICS metrics{};
            if (SUCCEEDED(layout->GetMetrics(&metrics))) {
                return std::ceil(metrics.widthIncludingTrailingWhitespace);
            }
        }
    }
    return std::ceil(static_cast<float>(text.size()) * 12.0f * safeScale);
}

void PinWindow::updateHoverAnimation() {
    bool needsRender = false;
    float dt = (GetTickCount64() - m_hoverTime) / 150.0f;
    if (dt > 1.0f) dt = 1.0f;
    
    float targetAlpha = m_isHovering ? 1.0f : 0.0f;
    // 淡入自 0.25 起步，与 WM_MOUSEMOVE 首帧立显保持单调递增，杜绝第 1 帧回跌 <= 0.05 误隐外置浮条
    float startAlpha = m_isHovering ? 0.25f : 1.0f;
    
    float newAlpha = m_isHovering ? 
        startAlpha + (targetAlpha - startAlpha) * (1.0f - pow(1.0f - dt, 3.0f)) : 
        startAlpha + (targetAlpha - startAlpha) * dt; // linear fade out
        
    if (abs(m_hoverAlpha - newAlpha) > 0.01f) {
        m_hoverAlpha = newAlpha;
        needsRender = true;
    }
    
    if (dt >= 1.0f) {
        m_hoverAlpha = targetAlpha;
        KillTimer(m_hwnd, 1);
        needsRender = true;
    }
    
    if (needsRender) {
        render();
    }
}

bool PinWindow::createRenderResources(const cv::Mat& image) {
    invalidateZoomStageTexture();
    HRESULT hr;

    RECT rc{};
    GetClientRect(m_hwnd, &rc);
    const UINT targetW = static_cast<UINT>((std::max)(1L, rc.right - rc.left));
    const UINT targetH = static_cast<UINT>((std::max)(1L, rc.bottom - rc.top));

    if (!ensurePrimaryRenderTarget(targetW, targetH)) {
        return false;
    }

    // 针对被大幅缩小的巨幅参考贴图（如 4K 大图缩至 <=65% 挂在角落），自动上传匹配窗口物理分辨率的高质量抗锯齿 LOD 纹理，
    // 削减 80%+ D2D/GPU 共享显存且消除大幅缩小采样摩尔纹；放大时由 setScale / applyScaleAtAnchor 自动重建全清纹理
    cv::Mat uploadSource = image;
    const uint64_t origPixels = static_cast<uint64_t>(image.cols) * static_cast<uint64_t>(image.rows);
    if (!m_folded &&
        origPixels >= PinMemoryConstants::kLodTextureMinOrigPixels &&
        m_scale > 0.05f &&
        m_scale <= PinMemoryConstants::kLodTextureScaleThreshold) {
        const float lodFactor = std::clamp(
            m_scale * PinMemoryConstants::kLodTextureSupersampleFactor, 0.12f, 1.0f);
        const int lodW = std::clamp(
            static_cast<int>(std::lround(static_cast<float>(image.cols) * lodFactor)), 128, image.cols);
        const int lodH = std::clamp(
            static_cast<int>(std::lround(static_cast<float>(image.rows) * lodFactor)), 128, image.rows);
        if (lodW < image.cols && lodH < image.rows) {
            cv::resize(image, uploadSource, cv::Size(lodW, lodH), 0.0, 0.0, cv::INTER_AREA);
        }
    }

    // 转为 BGRA 并构建单块或二维分块 D2D Bitmap 列表（支持 >16384px 超长截图贴图）
    cv::Mat bgra;
    if (uploadSource.channels() == 3) {
        cv::cvtColor(uploadSource, bgra, cv::COLOR_BGR2BGRA);
    } else if (uploadSource.channels() == 1) {
        cv::cvtColor(uploadSource, bgra, cv::COLOR_GRAY2BGRA);
    } else if (uploadSource.channels() == 4) {
        bgra = uploadSource.clone();
        for (int r = 0; r < bgra.rows; ++r) {
            auto* p = reinterpret_cast<cv::Vec4b*>(bgra.data + static_cast<size_t>(r) * bgra.step[0]);
            for (int c = 0; c < bgra.cols; ++c) {
                const uchar a = p[c][3];
                if (a == 0) {
                    p[c][0] = 0; p[c][1] = 0; p[c][2] = 0;
                } else if (a < 255) {
                    p[c][0] = static_cast<uchar>((p[c][0] * a) / 255);
                    p[c][1] = static_cast<uchar>((p[c][1] * a) / 255);
                    p[c][2] = static_cast<uchar>((p[c][2] * a) / 255);
                }
            }
        }
    } else {
        return false;
    }

    if (!bgra.isContinuous()) {
        bgra = bgra.clone();
    }

    D2D1_BITMAP_PROPERTIES bitmapProps = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED)
    );

    m_bitmap.Reset();
    m_bitmapTiles.clear();
    m_uploadedBitmapWidth = 0;
    m_uploadedBitmapHeight = 0;

    const UINT32 maxBmp = (std::max)(256u, m_renderTarget->GetMaximumBitmapSize());
    if (static_cast<UINT32>(bgra.cols) <= maxBmp && static_cast<UINT32>(bgra.rows) <= maxBmp) {
        hr = m_renderTarget->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(bgra.cols), static_cast<UINT32>(bgra.rows)),
            bgra.data,
            static_cast<UINT32>(bgra.step[0]),
            bitmapProps,
            m_bitmap.GetAddressOf()
        );
        if (SUCCEEDED(hr) && m_bitmap) {
            m_uploadedBitmapWidth = bgra.cols;
            m_uploadedBitmapHeight = bgra.rows;
            return true;
        }
        m_bitmap.Reset();
    }

    // 超出硬件最大单张纹理尺寸（如 >16384px 长截图或 8192px 显卡），自动切分为二维 ID2D1Bitmap 瓦片网格
    const int tileStep = static_cast<int>((std::min)(maxBmp, 4096u));
    for (int ty = 0; ty < bgra.rows; ty += tileStep) {
        const int th = (std::min)(tileStep, bgra.rows - ty);
        for (int tx = 0; tx < bgra.cols; tx += tileStep) {
            const int tw = (std::min)(tileStep, bgra.cols - tx);
            cv::Mat sub = bgra(cv::Rect(tx, ty, tw, th));
            if (!sub.isContinuous()) {
                sub = sub.clone();
            }
            PinBitmapTile tile;
            tile.x = tx;
            tile.y = ty;
            tile.width = tw;
            tile.height = th;
            hr = m_renderTarget->CreateBitmap(
                D2D1::SizeU(static_cast<UINT32>(tw), static_cast<UINT32>(th)),
                sub.data,
                static_cast<UINT32>(sub.step[0]),
                bitmapProps,
                tile.bitmap.GetAddressOf()
            );
            if (FAILED(hr) || !tile.bitmap) {
                m_bitmapTiles.clear();
                return false;
            }
            m_bitmapTiles.push_back(std::move(tile));
        }
    }

    if (!m_bitmapTiles.empty()) {
        m_uploadedBitmapWidth = bgra.cols;
        m_uploadedBitmapHeight = bgra.rows;
        return true;
    }
    return false;
}

void PinWindow::render() {
    if (m_folded) {
        if (!m_renderTarget && m_hwnd && IsWindow(m_hwnd)) {
            RECT rc{};
            GetClientRect(m_hwnd, &rc);
            const UINT targetW = static_cast<UINT>((std::max)(1L, rc.right - rc.left));
            const UINT targetH = static_cast<UINT>((std::max)(1L, rc.bottom - rc.top));
            (void)ensurePrimaryRenderTarget(targetW, targetH);
        }
        if (!m_renderTarget) return;
    } else {
        if ((!m_renderTarget || (!m_bitmap && m_bitmapTiles.empty())) &&
            !activeDisplayImage().empty() && m_hwnd && IsWindow(m_hwnd)) {
            createRenderResources(activeDisplayImage());
        }
        if (!m_renderTarget || (!m_bitmap && m_bitmapTiles.empty())) return;
    }

    if (m_usePerPixelAlpha) {
        if (!m_dcRenderTarget || !m_hwnd || !IsWindow(m_hwnd)) return;
        RECT rc{};
        GetClientRect(m_hwnd, &rc);
        const UINT bindW = static_cast<UINT>((std::max)(1L, rc.right - rc.left));
        const UINT bindH = static_cast<UINT>((std::max)(1L, rc.bottom - rc.top));
        if (!ensureLayeredSurface(bindW, bindH)) return;
        std::memset(m_layeredBits, 0, static_cast<size_t>(bindW) * static_cast<size_t>(bindH) * 4u);
        RECT bindRc{0, 0, static_cast<LONG>(bindW), static_cast<LONG>(bindH)};
        if (FAILED(m_dcRenderTarget->BindDC(m_layeredMemDc, &bindRc))) return;
    }

    PinFloatingBarShowRequest externalBarReq{};
    PinBorderChromeRequest borderChromeReq{};
    bool wantBorderChrome = false;
    m_renderTarget->BeginDraw();
    m_renderTarget->Clear(D2D1::ColorF(0, 0, 0, 0));

    const auto pal = FloatingGlassBar::resolveThemePalette();
    m_lastChromeIsDark = pal.isDark;
    auto size = m_renderTarget->GetSize();
    if (m_folded) {
        m_clickToolbarPinned = false;
        renderFoldedThumbnail(size, pal.isDark, pal.textPrimary);
        if (configuredToolbarTriggerMode() == PinToolbarTriggerMode::Hover &&
            m_isHovering && !m_noteUtf8.empty() && !m_isDragging) {
            const bool isZh = tools3000::core::isUiLanguageChinese();
            std::wstring noteW = tools3000::core::WinUtils::utf8ToWstring(m_noteUtf8);
            if (noteW.size() > 22) noteW = noteW.substr(0, 22) + L"…";
            externalBarReq.kind = PinFloatingBarKind::HoverToolbar;
            externalBarReq.sticky = false;
            externalBarReq.preferAbove = true;
            PinFloatingBarItem noteChip{};
            noteChip.commandId = kPinBtnNote;
            noteChip.icon = CaptureIconId::ToolPen;
            noteChip.hasIcon = true;
            noteChip.label = std::move(noteW);
            noteChip.tooltip = tools3000::core::trWCstrFor(isZh, L"点击编辑贴图备注 (F2)", L"Click to edit pin note (F2)");
            externalBarReq.items.push_back(std::move(noteChip));
        }
    } else {
        // 利用 Direct2D SetTransform 硬件矩阵直接缩放绘制源纹理（或二维瓦片），
        // 避免高倍放大 (5.0x) 时分配超限重采样位图，并按视口可见范围裁剪绘制超长截图瓦片
        const float sx = (m_origWidth > 0) ? (size.width / static_cast<float>(m_origWidth)) : 1.0f;
        const float sy = (m_origHeight > 0) ? (size.height / static_cast<float>(m_origHeight)) : 1.0f;
        D2D1_MATRIX_3X2_F prevTransform = D2D1::Matrix3x2F::Identity();
        m_renderTarget->GetTransform(&prevTransform);
        m_renderTarget->SetTransform(D2D1::Matrix3x2F::Scale(sx, sy) * prevTransform);

        ComPtr<ID2D1DeviceContext> dc;
        m_renderTarget.As(&dc);
        const bool pixelGridZoom = (m_scale >= 2.995f || (sx >= 2.995f && sy >= 2.995f));
        // 缩放动画进行中切换至极速硬件双线性采样跑满 120FPS 奶油丝滑，停止收敛终帧无缝切回 16-tap 高清双三次锐化
        const bool highQualityZoom = !pixelGridZoom && !m_zoomAnimating && !m_resizeDrag.active() &&
            (std::abs(sx - 1.0f) > 0.01f || std::abs(sy - 1.0f) > 0.01f);
        const D2D1_INTERPOLATION_MODE dcInterp = pixelGridZoom
            ? D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
            : (highQualityZoom ? D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC : D2D1_INTERPOLATION_MODE_LINEAR);
        const D2D1_BITMAP_INTERPOLATION_MODE rtInterp = pixelGridZoom
            ? D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR
            : D2D1_BITMAP_INTERPOLATION_MODE_LINEAR;

        float visLeft = 0.0f;
        float visTop = 0.0f;
        float visRight = static_cast<float>((std::max)(1, m_origWidth));
        float visBottom = static_cast<float>((std::max)(1, m_origHeight));
        if (m_hwnd && sx > 0.0001f && sy > 0.0001f) {
            RECT winRc{};
            if (GetWindowRect(m_hwnd, &winRc)) {
                const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                const int vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
                const int vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
                if (vw > 0 && vh > 0) {
                    visLeft = (std::max)(0.0f, static_cast<float>(vx - winRc.left) / sx - 64.0f);
                    visTop = (std::max)(0.0f, static_cast<float>(vy - winRc.top) / sy - 64.0f);
                    visRight = (std::min)(visRight, static_cast<float>(vx + vw - winRc.left) / sx + 64.0f);
                    visBottom = (std::min)(visBottom, static_cast<float>(vy + vh - winRc.top) / sy + 64.0f);
                }
            }
        }

        if (m_bitmap) {
            const D2D1_RECT_F srcSpaceRect = D2D1::RectF(
                0.0f, 0.0f,
                static_cast<float>((std::max)(1, m_origWidth)),
                static_cast<float>((std::max)(1, m_origHeight)));
            if (dc) {
                dc->DrawBitmap(m_bitmap.Get(), &srcSpaceRect, 1.0f, dcInterp, nullptr, nullptr);
            } else {
                m_renderTarget->DrawBitmap(m_bitmap.Get(), srcSpaceRect, 1.0f, rtInterp);
            }
        } else {
            // 若超大巨图处于超采样 LOD 瓦片态，将瓦片局部坐标等比映射回原图坐标系，杜绝坐标错位裁切
            const float tileScaleX = (m_uploadedBitmapWidth > 0 && m_origWidth > 0)
                ? (static_cast<float>(m_origWidth) / static_cast<float>(m_uploadedBitmapWidth))
                : 1.0f;
            const float tileScaleY = (m_uploadedBitmapHeight > 0 && m_origHeight > 0)
                ? (static_cast<float>(m_origHeight) / static_cast<float>(m_uploadedBitmapHeight))
                : 1.0f;
            for (const auto& tile : m_bitmapTiles) {
                if (!tile.bitmap || tile.width <= 0 || tile.height <= 0) continue;
                const float tx0 = static_cast<float>(tile.x) * tileScaleX;
                const float ty0 = static_cast<float>(tile.y) * tileScaleY;
                const float tx1 = static_cast<float>(tile.x + tile.width) * tileScaleX;
                const float ty1 = static_cast<float>(tile.y + tile.height) * tileScaleY;
                if (tx1 <= visLeft || ty1 <= visTop || tx0 >= visRight || ty0 >= visBottom) {
                    continue;
                }
                const D2D1_RECT_F tileDst = D2D1::RectF(tx0, ty0, tx1, ty1);
                if (dc) {
                    dc->DrawBitmap(tile.bitmap.Get(), &tileDst, 1.0f, dcInterp, nullptr, nullptr);
                } else {
                    m_renderTarget->DrawBitmap(tile.bitmap.Get(), tileDst, 1.0f, rtInterp);
                }
            }
        }
        m_renderTarget->SetTransform(prevTransform);

        m_lastRenderedPixelGrid = false;
        if (pixelGridZoom && sx >= 2.995f && sy >= 2.995f) {
            ComPtr<ID2D1SolidColorBrush> gridBrush;
            const float gridAlpha = std::clamp(0.14f + (sx - 3.0f) * 0.06f, 0.14f, 0.26f);
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.50f, 0.54f, 0.60f, gridAlpha), gridBrush.GetAddressOf());
            if (gridBrush) {
                const int startCol = (std::max)(1, static_cast<int>(std::floor(visLeft)));
                const int endCol = (std::min)(m_origWidth - 1, static_cast<int>(std::ceil(visRight)));
                const int startRow = (std::max)(1, static_cast<int>(std::floor(visTop)));
                const int endRow = (std::min)(m_origHeight - 1, static_cast<int>(std::ceil(visBottom)));
                const float clipTop = (std::max)(0.0f, visTop * sy);
                const float clipBottom = (std::min)(size.height, visBottom * sy);
                const float clipLeft = (std::max)(0.0f, visLeft * sx);
                const float clipRight = (std::min)(size.width, visRight * sx);
                for (int col = startCol; col <= endCol; ++col) {
                    const float xPx = std::floor(static_cast<float>(col) * sx) + 0.5f;
                    m_renderTarget->DrawLine(D2D1::Point2F(xPx, clipTop), D2D1::Point2F(xPx, clipBottom), gridBrush.Get(), 1.0f);
                }
                for (int row = startRow; row <= endRow; ++row) {
                    const float yPx = std::floor(static_cast<float>(row) * sy) + 0.5f;
                    m_renderTarget->DrawLine(D2D1::Point2F(clipLeft, yPx), D2D1::Point2F(clipRight, yPx), gridBrush.Get(), 1.0f);
                }
                m_lastRenderedPixelGrid = true;
            }
        }

        // 渲染划选与悬停的文字高亮块、微晶操作胶囊组与二维码角标 (Live Text Selection Overlay)
        m_btnCopyFloatingRect = D2D1::RectF(0, 0, 0, 0);
        m_btnCopyTableFloatingRect = D2D1::RectF(0, 0, 0, 0);
        m_btnOpenPanelFloatingRect = D2D1::RectF(0, 0, 0, 0);
        m_btnHighlightFloatingRect = D2D1::RectF(0, 0, 0, 0);
        m_btnWavyFloatingRect = D2D1::RectF(0, 0, 0, 0);
        m_btnUnderlineFloatingRect = D2D1::RectF(0, 0, 0, 0);
        m_btnTextReplaceFloatingRect = D2D1::RectF(0, 0, 0, 0);
        m_btnTranslateFloatingRect = D2D1::RectF(0, 0, 0, 0);
        m_btnTranslateStatusRect = D2D1::RectF(0, 0, 0, 0);
        m_translateBarLayout = {};
        m_btnUndoFloatingRect = D2D1::RectF(0, 0, 0, 0);
        m_btnColorDotFloatingRects.fill(D2D1::RectF(0, 0, 0, 0));
        clearTextReplaceToolbarRects();
        if (m_ocrReady) {
            std::lock_guard<std::mutex> lock(m_ocrMutex);
            m_dpiScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd) : m_dpiScale;
            const float dpiScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd) : m_dpiScale;
            const tools3000::core::AccentColorRGB themeRgb = FloatingGlassBar::effectiveAccentRGB();

            ComPtr<ID2D1SolidColorBrush> hoverFillBrush, hoverStrokeBrush, subtleHoverBrush;
            ComPtr<ID2D1SolidColorBrush> selFillBrush, selStrokeBrush;
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.16f), hoverFillBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.50f), hoverStrokeBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.08f), subtleHoverBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.32f), selFillBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.88f), selStrokeBrush.GetAddressOf());

            // 0. 显式文字划选模式下：为全部未被选中的文字块绘制半透明引导虚光胶囊
            if (m_textSelectionMode) {
                ComPtr<ID2D1SolidColorBrush> guideFillBrush, guideStrokeBrush;
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.04f), guideFillBrush.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.22f), guideStrokeBrush.GetAddressOf());
                for (size_t i = 0; i < m_ocrBlocks.size(); ++i) {
                    bool alreadySelected = std::find(m_selectedBlockIndices.begin(), m_selectedBlockIndices.end(), i) != m_selectedBlockIndices.end();
                    if (!alreadySelected && static_cast<int>(i) != m_hoveredBlockIndex) {
                        const auto& b = m_ocrBlocks[i].origBox;
                        D2D1_RECT_F r = D2D1::RectF(b.x * m_scale, b.y * m_scale, (b.x + b.width) * m_scale, (b.y + b.height) * m_scale);
                        D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(r, 3.0f * dpiScale, 3.0f * dpiScale);
                        if (guideFillBrush) m_renderTarget->FillRoundedRectangle(&rr, guideFillBrush.Get());
                        if (guideStrokeBrush) m_renderTarget->DrawRoundedRectangle(&rr, guideStrokeBrush.Get(), 0.8f * dpiScale);
                    }
                }
            }

            // 1. 悬停高亮：真正水平对齐且同区域的同行展示贯穿柔光行高亮条带，未对齐/独立块仅紧凑高亮自身
            if (m_hoveredBlockIndex >= 0 && static_cast<size_t>(m_hoveredBlockIndex) < m_ocrBlocks.size()) {
                bool alreadySelected = std::find(m_selectedBlockIndices.begin(), m_selectedBlockIndices.end(),
                                                 static_cast<size_t>(m_hoveredBlockIndex)) != m_selectedBlockIndices.end();
                if (!alreadySelected) {
                    const auto& hovBlk = m_ocrBlocks[static_cast<size_t>(m_hoveredBlockIndex)];
                    const auto& b = hovBlk.origBox;
                    // 单纯按住 Alt 悬停贴图用于 Alt+滚轮精细缩放，仅在显式选字模式或已拖拽选字中才增强行高亮 (#393)
                    const bool explicitMode =
                        m_textSelectionMode || (m_isSelectingText && ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0));

                    if (hovBlk.alignedRowId >= 0) {
                        int rowMinX = b.x;
                        int rowMinY = b.y;
                        int rowMaxX = b.x + b.width;
                        int rowMaxY = b.y + b.height;
                        size_t peerCount = 0;
                        for (size_t i = 0; i < m_ocrBlocks.size(); ++i) {
                            const auto& peer = m_ocrBlocks[i];
                            if (peer.alignedRowId == hovBlk.alignedRowId &&
                                peer.layoutRegionId == hovBlk.layoutRegionId) {
                                rowMinX = (std::min)(rowMinX, peer.origBox.x);
                                rowMinY = (std::min)(rowMinY, peer.origBox.y);
                                rowMaxX = (std::max)(rowMaxX, peer.origBox.x + peer.origBox.width);
                                rowMaxY = (std::max)(rowMaxY, peer.origBox.y + peer.origBox.height);
                                ++peerCount;
                            }
                        }
                        if (peerCount >= 2) {
                            ComPtr<ID2D1SolidColorBrush> rowBandBrush;
                            m_renderTarget->CreateSolidColorBrush(
                                D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, explicitMode ? 0.11f : 0.068f),
                                rowBandBrush.GetAddressOf());
                            const D2D1_RECT_F bandRc = D2D1::RectF(
                                rowMinX * m_scale, rowMinY * m_scale,
                                rowMaxX * m_scale, rowMaxY * m_scale);
                            const D2D1_ROUNDED_RECT bandRr = D2D1::RoundedRect(bandRc, 3.0f * dpiScale, 3.0f * dpiScale);
                            if (rowBandBrush) {
                                m_renderTarget->FillRoundedRectangle(&bandRr, rowBandBrush.Get());
                            }
                        }
                    }

                    D2D1_RECT_F r = D2D1::RectF(b.x * m_scale, b.y * m_scale, (b.x + b.width) * m_scale, (b.y + b.height) * m_scale);
                    D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(r, 3.0f * dpiScale, 3.0f * dpiScale);
                    if (explicitMode) {
                        if (hoverFillBrush) m_renderTarget->FillRoundedRectangle(&rr, hoverFillBrush.Get());
                        if (hoverStrokeBrush) m_renderTarget->DrawRoundedRectangle(&rr, hoverStrokeBrush.Get(), 1.0f * dpiScale);
                    } else if (subtleHoverBrush) {
                        m_renderTarget->FillRoundedRectangle(&rr, subtleHoverBrush.Get());
                    }
                }
            }

            // 2. 选中文字高亮（优先绘制字符级紧贴选区 m_selectedCharSpans）
            float minSelY = size.height;
            float maxSelY = 0.0f;
            float sumSelCenterX = 0.0f;
            size_t selRectCount = 0;

            auto recordAndDrawSelRect = [&](const D2D1_RECT_F& r) {
                if (!m_ocrMarkupPreviewClean || m_isSelectingText) {
                    D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(r, 2.5f * dpiScale, 2.5f * dpiScale);
                    if (selFillBrush) m_renderTarget->FillRoundedRectangle(&rr, selFillBrush.Get());
                    if (selStrokeBrush) m_renderTarget->DrawRoundedRectangle(&rr, selStrokeBrush.Get(), 1.2f * dpiScale);
                }
                if (r.top < minSelY) minSelY = r.top;
                if (r.bottom > maxSelY) maxSelY = r.bottom;
                sumSelCenterX += (r.left + r.right) * 0.5f;
                ++selRectCount;
            };

            if (!m_selectedCharSpans.empty()) {
                for (const auto& sp : m_selectedCharSpans) {
                    if (sp.blockIndex >= m_ocrBlocks.size() || sp.startChar >= sp.endExclusive) continue;
                    const auto& blk = m_ocrBlocks[sp.blockIndex];
                    if (blk.charBoxes.empty() || sp.startChar >= blk.charBoxes.size()) {
                        const auto& b = blk.origBox;
                        recordAndDrawSelRect(D2D1::RectF(
                            b.x * m_scale, b.y * m_scale, (b.x + b.width) * m_scale, (b.y + b.height) * m_scale));
                        continue;
                    }
                    const size_t endIdx = (std::min)(sp.endExclusive, blk.charBoxes.size()) - 1;
                    int x1 = blk.charBoxes[sp.startChar].x;
                    int y1 = blk.charBoxes[sp.startChar].y;
                    int x2 = blk.charBoxes[sp.startChar].x + blk.charBoxes[sp.startChar].width;
                    int y2 = blk.charBoxes[sp.startChar].y + blk.charBoxes[sp.startChar].height;
                    for (size_t k = sp.startChar; k <= endIdx; ++k) {
                        const auto& cb = blk.charBoxes[k];
                        x1 = (std::min)(x1, cb.x);
                        y1 = (std::min)(y1, cb.y);
                        x2 = (std::max)(x2, cb.x + cb.width);
                        y2 = (std::max)(y2, cb.y + cb.height);
                    }
                    recordAndDrawSelRect(D2D1::RectF(
                        x1 * m_scale, y1 * m_scale, x2 * m_scale, y2 * m_scale));
                }
            } else {
                for (size_t idx : m_selectedBlockIndices) {
                    if (idx < m_ocrBlocks.size()) {
                        const auto& b = m_ocrBlocks[idx].origBox;
                        recordAndDrawSelRect(D2D1::RectF(
                            b.x * m_scale, b.y * m_scale, (b.x + b.width) * m_scale, (b.y + b.height) * m_scale));
                    }
                }
            }
            const float centerSelX = (selRectCount > 0)
                ? (sumSelCenterX / static_cast<float>(selRectCount))
                : (size.width * 0.5f);

            // 3. Alt 矩形框选模式或真正跨左右双栏围选时绘制橡皮筋引导框，确保所见即所得（杜绝无视觉提示的“隐形竖刀”截断）
            if (m_isSelectingText && (!m_isCharStreamSelecting || m_showCrossRegionRectGuide)) {
                float sx1 = static_cast<float>((std::min)(m_selectStart.x, m_selectEnd.x));
                float sy1 = static_cast<float>((std::min)(m_selectStart.y, m_selectEnd.y));
                float sx2 = static_cast<float>((std::max)(m_selectStart.x, m_selectEnd.x));
                float sy2 = static_cast<float>((std::max)(m_selectStart.y, m_selectEnd.y));
                D2D1_RECT_F selBox = D2D1::RectF(sx1, sy1, sx2, sy2);
                if (hoverFillBrush) m_renderTarget->FillRectangle(&selBox, hoverFillBrush.Get());
                if (selStrokeBrush) m_renderTarget->DrawRectangle(&selBox, selStrokeBrush.Get(), 1.0f * dpiScale);
            }

            // 4. 选区旁世界级微晶悬浮工坊（Apple / Figma 级材质与分段层级，恒定单行避让架构）：
            //    [复制] (表格) [对照] | 〔荧光笔 · 波浪线 · 直线 · 改字〕 | 5 枚高定珠宝色珠 | (撤销)
            if (!m_selectedBlockIndices.empty() && !m_isSelectingText && m_editingTextReplaceIdx < 0) {
                const bool isZh = tools3000::core::isUiLanguageChinese();
                const bool floatingCopyAsImage = (m_ocrMarkupPreviewClean && m_pinnedSourceText.empty());
                const wchar_t* lblCopy = floatingCopyAsImage
                    ? (tools3000::core::trWCstrFor(isZh, L"复制图", L"Copy Img"))
                    : (tools3000::core::trWCstrFor(isZh, L"复制", L"Copy"));
                const wchar_t* lblTable = tools3000::core::trWCstrFor(isZh, L"复制表格", L"Table");
                const wchar_t* lblPanel = tools3000::core::trWCstrFor(isZh, L"对照", L"Panel");
                const wchar_t* lblTranslate = tools3000::core::trWCstrFor(isZh, L"翻译", L"Trans");
                const wchar_t* lblHl = tools3000::core::trWCstrFor(isZh, L"荧光笔", L"Highlight");
                const wchar_t* lblWavy = tools3000::core::trWCstrFor(isZh, L"波浪线", L"Wavy");
                const wchar_t* lblLine = tools3000::core::trWCstrFor(isZh, L"直线", L"Line");
                const wchar_t* lblReplace = tools3000::core::trWCstrFor(isZh, L"改字", L"Edit");

                auto calcBtnW = [&](const wchar_t* txt, float minDip = 54.0f) -> float {
                    const float tw = measureUiTextWidth(txt, dpiScale);
                    return std::ceil((std::max)(minDip * dpiScale, 24.5f * dpiScale + tw + 9.5f * dpiScale));
                };

                const float wCopyFull = calcBtnW(lblCopy, 54.0f);
                const float wTableFull = m_hasTableStructure ? calcBtnW(lblTable, 68.0f) : 0.0f;
                const float wPanelFull = calcBtnW(lblPanel, 54.0f);
                const float wTranslateFull = calcBtnW(lblTranslate, 54.0f);
                const float wHlFull = calcBtnW(lblHl, 64.0f);
                const float wWavyFull = calcBtnW(lblWavy, 64.0f);
                const float wLineFull = calcBtnW(lblLine, 56.0f);
                const float wReplaceFull = calcBtnW(lblReplace, 56.0f);
                const float iconBtnW = std::ceil(24.0f * dpiScale);
                const float dotCellFullW = std::ceil(18.0f * dpiScale);
                const float dotCellCompactW = std::ceil(13.5f * dpiScale);
                const float segTrackPadX = 2.0f * dpiScale;
                const float sepSpace = 6.5f * dpiScale;
                const float btnGap = 2.0f * dpiScale;
                const float outerPad = 4.0f * dpiScale;
                const float rowH = 30.5f * dpiScale;
                const float availBarW = (std::max)(36.0f * dpiScale, size.width - 12.0f * dpiScale);
                const bool imageSupportsAnnotate = m_pinnedSourceText.empty() && !m_cleanBaseImage.empty();
                const bool canAnnotateImage = imageSupportsAnnotate &&
                                              size.width >= 180.0f * dpiScale && size.height >= 44.0f * dpiScale;
                const bool showUndoBtn = imageSupportsAnnotate && !m_pinUndoStack.empty();

                // 检查当前选区已挂载的文字批注激活态
                bool activeHl = false;
                bool activeWavy = false;
                bool activeStraight = false;
                if (imageSupportsAnnotate && !m_markupElements.empty()) {
                    const auto curSpans = collectCoalescedSelectedTextRectsLocked();
                    if (!curSpans.empty()) {
                        for (const auto& el : m_markupElements) {
                            if (el.textSpans.empty() ||
                                !TextAnnotationHelper::spansGeometryEqual(el.textSpans, curSpans)) {
                                continue;
                            }
                            if (el.tool == MarkupTool::Highlight) activeHl = true;
                            else if (el.tool == MarkupTool::Line && el.lineStyle == LineStyle::Wavy) activeWavy = true;
                            else if (el.tool == MarkupTool::Line) activeStraight = true;
                        }
                    }
                }

                bool showTableBtn = false;
                bool showPanelBtn = false;
                bool showTranslateBtn = false;
                if (m_hasTableStructure && (outerPad * 2.0f + wCopyFull + btnGap + wTableFull + btnGap + wPanelFull) <= availBarW) {
                    showTableBtn = true;
                    showPanelBtn = true;
                } else if (m_hasTableStructure && (outerPad * 2.0f + wCopyFull + btnGap + wTableFull) <= availBarW) {
                    showTableBtn = true;
                } else if ((outerPad * 2.0f + wCopyFull + btnGap + wPanelFull) <= availBarW) {
                    showPanelBtn = true;
                }
                const float curCopyBaseW = wCopyFull +
                    (showTableBtn ? (btnGap + wTableFull) : 0.0f) +
                    (showPanelBtn ? (btnGap + wPanelFull) : 0.0f);
                if (outerPad * 2.0f + curCopyBaseW + btnGap + wTranslateFull <= availBarW) {
                    showTranslateBtn = true;
                }

                const float copyGroupFullW = curCopyBaseW +
                    (showTranslateBtn ? (btnGap + wTranslateFull) : 0.0f);
                const int copyBtnCount = 1 + (showTableBtn ? 1 : 0) + (showPanelBtn ? 1 : 0) + (showTranslateBtn ? 1 : 0);
                const float copyGroupIconW = iconBtnW * static_cast<float>(copyBtnCount) +
                    btnGap * static_cast<float>(copyBtnCount - 1);

                const float undoExtraW = showUndoBtn ? (btnGap + iconBtnW) : 0.0f;
                const float markupFullW = segTrackPadX * 2.0f + wHlFull + btnGap + wWavyFull + btnGap + wLineFull +
                    btnGap + wReplaceFull + sepSpace + (dotCellFullW * 5.0f) + undoExtraW;
                const float markupIcon5DotsW = segTrackPadX * 2.0f + iconBtnW * 4.0f + btnGap * 3.0f +
                    sepSpace + (dotCellCompactW * 5.0f) + undoExtraW;
                const float markupIcon1DotW = segTrackPadX * 2.0f + iconBtnW * 4.0f + btnGap * 3.0f +
                    sepSpace + dotCellFullW + undoExtraW;

                bool showMarkupTools = false;
                bool copyWithLabels = true;
                bool markupWithLabels = false;
                bool singleColorDot = false;
                float activeDotCellW = dotCellFullW;
                float totalBarW = wCopyFull;
                const float totalBarH = rowH;

                if (canAnnotateImage) {
                    const float tier1FullW = outerPad * 2.0f + copyGroupFullW + sepSpace + markupFullW;
                    const float tier2CopyLblMarkupIconW = outerPad * 2.0f + copyGroupFullW + sepSpace + markupIcon5DotsW;
                    const float tier3AllIcon5DotsW = outerPad * 2.0f + copyGroupIconW + sepSpace + markupIcon5DotsW;
                    const float tier4AllIcon1DotW = outerPad * 2.0f + copyGroupIconW + sepSpace + markupIcon1DotW;
                    if (tier1FullW <= availBarW) {
                        showMarkupTools = true;
                        copyWithLabels = true;
                        markupWithLabels = true;
                        singleColorDot = false;
                        activeDotCellW = dotCellFullW;
                        totalBarW = tier1FullW;
                    } else if (tier2CopyLblMarkupIconW <= availBarW) {
                        showMarkupTools = true;
                        copyWithLabels = true;
                        markupWithLabels = false;
                        singleColorDot = false;
                        activeDotCellW = dotCellCompactW;
                        totalBarW = tier2CopyLblMarkupIconW;
                    } else if (tier3AllIcon5DotsW <= availBarW) {
                        showMarkupTools = true;
                        copyWithLabels = false;
                        markupWithLabels = false;
                        singleColorDot = false;
                        activeDotCellW = dotCellCompactW;
                        totalBarW = tier3AllIcon5DotsW;
                    } else if (tier4AllIcon1DotW <= availBarW) {
                        showMarkupTools = true;
                        copyWithLabels = false;
                        markupWithLabels = false;
                        singleColorDot = true;
                        activeDotCellW = dotCellFullW;
                        totalBarW = tier4AllIcon1DotW;
                    }
                }

                if (!showMarkupTools) {
                    if (showTableBtn || showPanelBtn || showTranslateBtn) {
                        totalBarW = outerPad * 2.0f + copyGroupFullW;
                    } else if (size.width >= 36.0f * dpiScale) {
                        totalBarW = (std::min)(wCopyFull, availBarW);
                    }
                }

                const float maxBarX = (std::max)(6.0f * dpiScale, size.width - totalBarW - 6.0f * dpiScale);
                const float barX = std::clamp(centerSelX - totalBarW * 0.5f, 6.0f * dpiScale, maxBarX);
                float barY = minSelY - totalBarH - 7.0f * dpiScale;
                if (barY < 6.0f * dpiScale) {
                    barY = maxSelY + 7.0f * dpiScale;
                }
                if (m_hoverAlpha > 0.01f &&
                    PinInputController::shouldShowHoverToolbar(
                        size.width, size.height, dpiScale, !m_pinnedSourceText.empty())) {
                    const auto tbLayout = PinInputController::computeHoverToolbarLayout(
                        size.width, size.height, dpiScale, configuredHoverToolbarOptions());
                    const D2D1_RECT_F tb = tbLayout.toolbarRect;
                    const bool overlapsTb =
                        (barX < tb.right && barX + totalBarW > tb.left &&
                         barY < tb.bottom && barY + totalBarH > tb.top);
                    if (overlapsTb) {
                        barY = (std::max)(maxSelY + 7.0f * dpiScale, tb.bottom + 6.0f * dpiScale);
                    }
                }
                const float maxBarY = (std::max)(6.0f * dpiScale, size.height - totalBarH - 6.0f * dpiScale);
                barY = std::clamp(barY, 6.0f * dpiScale, maxBarY);

                // 小尺寸/扁平贴图或工坊会遮盖选中文字时，将完整工坊迁出至贴图外沿的独立无焦点浮窗（零裁切、零遮字）
                const bool overlapsSelectedText =
                    (selRectCount > 0 && barY < maxSelY + 2.0f && (barY + totalBarH) > minSelY - 2.0f);
                const bool needExternalSelWorkshop =
                    (size.height < 96.0f * dpiScale) ||
                    overlapsSelectedText ||
                    (imageSupportsAnnotate && !showMarkupTools) ||
                    (availBarW < 230.0f * dpiScale);

                if (needExternalSelWorkshop) {
                    m_btnCopyFloatingRect = {};
                    m_btnCopyTableFloatingRect = {};
                    m_btnOpenPanelFloatingRect = {};
                    m_btnTranslateFloatingRect = {};
                    m_btnHighlightFloatingRect = {};
                    m_btnWavyFloatingRect = {};
                    m_btnUnderlineFloatingRect = {};
                    m_btnTextReplaceFloatingRect = {};
                    m_btnUndoFloatingRect = {};
                    for (auto& rc : m_btnColorDotFloatingRects) rc = {};

                    externalBarReq.kind = PinFloatingBarKind::SelectedTextWorkshop;
                    externalBarReq.sticky = true;
                    externalBarReq.preferAbove = true;
                    externalBarReq.items.clear();

                    auto pushAction = [&](int cmdId, CaptureIconId iconId, const wchar_t* label,
                                          bool active = false, bool hasCustomAcc = false,
                                          D2D1_COLOR_F customAcc = D2D1::ColorF(0, 0, 0, 0)) {
                        PinFloatingBarItem it{};
                        it.commandId = cmdId;
                        it.icon = iconId;
                        it.label = label ? label : L"";
                        it.hasIcon = (iconId != CaptureIconId::None);
                        it.isActive = active;
                        it.hasCustomAccent = hasCustomAcc;
                        it.customAccent = customAcc;
                        externalBarReq.items.push_back(std::move(it));
                    };
                    auto pushDivider = [&]() {
                        PinFloatingBarItem div{};
                        div.isDivider = true;
                        div.hasIcon = false;
                        externalBarReq.items.push_back(std::move(div));
                    };

                    pushAction(kPinBtnCopyFloating, CaptureIconId::ActionCopy, lblCopy);
                    if (m_hasTableStructure) {
                        pushAction(kPinBtnCopyTableFloating, CaptureIconId::ActionArrangeGrid, lblTable);
                    }
                    pushAction(kPinBtnOpenPanelFloating, CaptureIconId::ActionExtractText, lblPanel);
                    pushAction(kPinBtnTranslateFloating, CaptureIconId::ActionTranslate, lblTranslate);

                    if (imageSupportsAnnotate) {
                        pushDivider();
                        const MarkupColor activeColor = currentTextMarkupColor();
                        const D2D1_COLOR_F activeAcc = D2D1::ColorF(
                            activeColor.r / 255.0f, activeColor.g / 255.0f, activeColor.b / 255.0f, 1.0f);
                        const D2D1_COLOR_F replaceAcc = D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.96f);
                        pushAction(kPinBtnHighlightFloating, CaptureIconId::TextMarkupHighlight, L"", activeHl, true, activeAcc);
                        pushAction(kPinBtnWavyFloating, CaptureIconId::TextMarkupWavy, L"", activeWavy, true, activeAcc);
                        pushAction(kPinBtnUnderlineFloating, CaptureIconId::TextMarkupUnderline, L"", activeStraight, true, activeAcc);
                        pushAction(kPinBtnTextReplaceFloating, CaptureIconId::TextReplaceEdit, lblReplace, false, true, replaceAcc);
                        pushDivider();
                        const size_t curColorIdx = static_cast<size_t>(std::clamp(
                            m_textMarkupColorIndex, 0, static_cast<int>(TextAnnotationConstants::kPresetColorCount) - 1));
                        for (size_t ci = 0; ci < TextAnnotationConstants::kPresetColorCount; ++ci) {
                            const auto& pc = TextAnnotationConstants::kPresetColors[ci];
                            PinFloatingBarItem dot{};
                            dot.commandId = kPinBtnColorDotBase + static_cast<int>(ci);
                            dot.hasIcon = false;
                            dot.isColorDot = true;
                            dot.isActive = (ci == curColorIdx);
                            dot.dotColor = D2D1::ColorF(pc.r / 255.0f, pc.g / 255.0f, pc.b / 255.0f, 1.0f);
                            externalBarReq.items.push_back(std::move(dot));
                        }
                        if (showUndoBtn) {
                            pushAction(kPinBtnUndoFloating, CaptureIconId::ActionUndo, L"");
                        }
                    }
                } else {
                const D2D1_RECT_F barRect = D2D1::RectF(barX, barY, barX + totalBarW, barY + totalBarH);
                FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), barRect, 11.5f * dpiScale, pal.isDark);

                ComPtr<ID2D1SolidColorBrush> pillTextBrush, pillIconDefBrush, pillIconHovBrush, pillAccentTextBrush, activeAccentBrush;
                m_renderTarget->CreateSolidColorBrush(pal.textPrimary, pillTextBrush.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(pal.iconDefault, pillIconDefBrush.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(pal.iconHover, pillIconHovBrush.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(pal.accentText, pillAccentTextBrush.GetAddressOf());
                const MarkupColor activeColor = currentTextMarkupColor();
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(activeColor.r / 255.0f, activeColor.g / 255.0f, activeColor.b / 255.0f, 1.0f),
                    activeAccentBrush.GetAddressOf());

                auto drawDivider = [&](float xPos, float topY, float botY) {
                    const float sxPos = std::floor(xPos) + 0.5f;
                    FloatingGlassBar::drawSeparator(
                        m_renderTarget.Get(), sxPos, topY + 2.5f * dpiScale, botY - 2.5f * dpiScale, 1.0f, pal.isDark);
                };

                auto drawCapsuleAction = [&](const D2D1_RECT_F& rc, CaptureIconId iconId, const wchar_t* txt,
                                             bool hovered, bool toggled = false, ID2D1Brush* customAccent = nullptr,
                                             bool segmentedElevated = false) {
                    const float pillR = 7.0f * dpiScale;
                    if (segmentedElevated && toggled) {
                        // 高定立体浮起微晶滑块卡片（告别生硬警示红框）
                        ComPtr<ID2D1SolidColorBrush> shBrush, bodyBrush, rimBrush;
                        m_renderTarget->CreateSolidColorBrush(
                            pal.isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.36f)
                                       : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.11f),
                            shBrush.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(
                            pal.isDark ? D2D1::ColorF(46.0f / 255.0f, 54.0f / 255.0f, 71.0f / 255.0f, 0.98f)
                                       : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.99f),
                            bodyBrush.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(
                            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.20f)
                                       : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.13f),
                            rimBrush.GetAddressOf());
                        if (shBrush) {
                            const D2D1_RECT_F shRc = D2D1::RectF(rc.left, rc.top + 0.9f * dpiScale,
                                                                 rc.right, rc.bottom + 1.1f * dpiScale);
                            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(shRc, pillR, pillR), shBrush.Get());
                        }
                        if (bodyBrush) {
                            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(rc, pillR, pillR), bodyBrush.Get());
                        }
                        if (rimBrush) {
                            m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(rc, pillR, pillR), rimBrush.Get(), 0.9f * dpiScale);
                        }
                        if (customAccent) {
                            const float cxBtn = (rc.left + rc.right) * 0.5f;
                            const float barHalfW = (std::min)(7.0f * dpiScale, (rc.right - rc.left) * 0.24f);
                            const D2D1_RECT_F glowBar = D2D1::RectF(
                                cxBtn - barHalfW, rc.bottom - 2.3f * dpiScale,
                                cxBtn + barHalfW, rc.bottom - 0.5f * dpiScale);
                            m_renderTarget->FillRoundedRectangle(
                                D2D1::RoundedRect(glowBar, 0.9f * dpiScale, 0.9f * dpiScale), customAccent);
                        }
                    } else {
                        // 正确路由 toggled -> isActive (第 5 参)，绝不误传至 isDanger
                        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), rc, pillR,
                                                         hovered, toggled, false, false, 0.96f, pal.isDark);
                    }
                    const bool iconOnly = (!txt || txt[0] == L'\0' || (rc.right - rc.left) <= 32.0f * dpiScale);
                    const D2D1_RECT_F icRc = iconOnly
                        ? D2D1::RectF(rc.left + 2.8f * dpiScale, rc.top + 2.2f * dpiScale,
                                      rc.right - 2.8f * dpiScale, rc.bottom - 2.2f * dpiScale)
                        : D2D1::RectF(rc.left + 4.5f * dpiScale, rc.top + 2.4f * dpiScale,
                                      rc.left + 22.0f * dpiScale, rc.bottom - 2.4f * dpiScale);
                    ID2D1Brush* glyphBrush = (toggled && !segmentedElevated && pillAccentTextBrush)
                        ? pillAccentTextBrush.Get()
                        : (hovered && pillIconHovBrush ? pillIconHovBrush.Get()
                            : (pillIconDefBrush ? pillIconDefBrush.Get() : pillTextBrush.Get()));
                    CaptureVectorIcons::renderIconWithAccent(
                        m_renderTarget.Get(), m_d2dFactory.Get(), iconId, icRc,
                        glyphBrush, customAccent ? customAccent : glyphBrush, dpiScale);
                    if (!iconOnly && ensureTextResources(dpiScale) && m_uiLeadTextFormat && pillTextBrush) {
                        const D2D1_RECT_F lblRc = D2D1::RectF(
                            rc.left + 23.0f * dpiScale, rc.top,
                            (std::max)(rc.left + 23.0f * dpiScale, rc.right - 4.2f * dpiScale),
                            rc.bottom);
                        m_renderTarget->DrawTextW(
                            txt, static_cast<UINT32>(wcslen(txt)),
                            m_uiLeadTextFormat.Get(), lblRc, pillTextBrush.Get(),
                            D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                };

                auto drawColorSwatches = [&](float& mx, float topY, float botY) {
                    const float midY = (topY + botY) * 0.5f;
                    ComPtr<ID2D1SolidColorBrush> ringWhiteBrush, dotShadowBrush, specGlintBrush, rimEdgeBrush;
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.95f), ringWhiteBrush.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, pal.isDark ? 0.36f : 0.14f), dotShadowBrush.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.34f), specGlintBrush.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(
                        pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.18f)
                                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.14f),
                        rimEdgeBrush.GetAddressOf());
                    const size_t curIdx = static_cast<size_t>(std::clamp(
                        m_textMarkupColorIndex, 0, static_cast<int>(TextAnnotationConstants::kPresetColorCount) - 1));
                    for (size_t ci = 0; ci < TextAnnotationConstants::kPresetColorCount; ++ci) {
                        if (singleColorDot && ci != curIdx) continue;
                        const auto& pc = TextAnnotationConstants::kPresetColors[ci];
                        const D2D1_RECT_F cellRc = D2D1::RectF(mx, topY, mx + activeDotCellW, botY);
                        m_btnColorDotFloatingRects[ci] = cellRc;
                        const float dotCx = (cellRc.left + cellRc.right) * 0.5f;
                        const bool isSel = (ci == curIdx);
                        const bool isHov = (static_cast<int>(ci) == m_hoveredColorDotIndex);
                        const float rDot = (isSel ? 6.2f : (isHov ? 5.8f : 5.1f)) * dpiScale;

                        ComPtr<ID2D1SolidColorBrush> dotBrush, glowBrush;
                        m_renderTarget->CreateSolidColorBrush(
                            D2D1::ColorF(pc.r / 255.0f, pc.g / 255.0f, pc.b / 255.0f, 1.0f), dotBrush.GetAddressOf());
                        if (isSel || isHov) {
                            m_renderTarget->CreateSolidColorBrush(
                                D2D1::ColorF(pc.r / 255.0f, pc.g / 255.0f, pc.b / 255.0f, isSel ? 0.32f : 0.18f),
                                glowBrush.GetAddressOf());
                            if (glowBrush) {
                                m_renderTarget->FillEllipse(
                                    D2D1::Ellipse(D2D1::Point2F(dotCx, midY), rDot + 2.4f * dpiScale, rDot + 2.4f * dpiScale),
                                    glowBrush.Get());
                            }
                        }
                        if (dotShadowBrush) {
                            m_renderTarget->FillEllipse(
                                D2D1::Ellipse(D2D1::Point2F(dotCx, midY + 0.85f * dpiScale), rDot, rDot),
                                dotShadowBrush.Get());
                        }
                        if (dotBrush) {
                            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dotCx, midY), rDot, rDot), dotBrush.Get());
                        }
                        // 高定珠宝顶部镜面高光微点
                        if (specGlintBrush) {
                            m_renderTarget->FillEllipse(
                                D2D1::Ellipse(D2D1::Point2F(dotCx - rDot * 0.24f, midY - rDot * 0.32f),
                                              rDot * 0.42f, rDot * 0.24f),
                                specGlintBrush.Get());
                        }
                        if (isSel && ringWhiteBrush) {
                            m_renderTarget->DrawEllipse(
                                D2D1::Ellipse(D2D1::Point2F(dotCx, midY), rDot - 1.15f * dpiScale, rDot - 1.15f * dpiScale),
                                ringWhiteBrush.Get(), 1.35f * dpiScale);
                        } else if (rimEdgeBrush) {
                            m_renderTarget->DrawEllipse(
                                D2D1::Ellipse(D2D1::Point2F(dotCx, midY), rDot, rDot),
                                rimEdgeBrush.Get(), 0.85f * dpiScale);
                        }
                        mx += activeDotCellW;
                    }
                };

                if (showMarkupTools || showTableBtn || showPanelBtn || showTranslateBtn) {
                    float curX = barX + outerPad;
                    const float innerTop = barY + 3.2f * dpiScale;
                    const float innerBot = barY + rowH - 3.2f * dpiScale;
                    const float wCopyCur = copyWithLabels ? wCopyFull : iconBtnW;
                    const float wTableCur = copyWithLabels ? wTableFull : iconBtnW;
                    const float wPanelCur = copyWithLabels ? wPanelFull : iconBtnW;
                    const float wTranslateCur = copyWithLabels ? wTranslateFull : iconBtnW;

                    m_btnCopyFloatingRect = D2D1::RectF(curX, innerTop, curX + wCopyCur, innerBot);
                    drawCapsuleAction(m_btnCopyFloatingRect, CaptureIconId::ActionCopy,
                                      copyWithLabels ? lblCopy : L"", m_hoverCopyFloating);
                    curX += wCopyCur;

                    if (showTableBtn) {
                        curX += btnGap;
                        m_btnCopyTableFloatingRect = D2D1::RectF(curX, innerTop, curX + wTableCur, innerBot);
                        drawCapsuleAction(m_btnCopyTableFloatingRect, CaptureIconId::ActionArrangeGrid,
                                          copyWithLabels ? lblTable : L"", m_hoverCopyTableFloating);
                        curX += wTableCur;
                    }
                    if (showPanelBtn) {
                        curX += btnGap;
                        m_btnOpenPanelFloatingRect = D2D1::RectF(curX, innerTop, curX + wPanelCur, innerBot);
                        drawCapsuleAction(m_btnOpenPanelFloatingRect, CaptureIconId::ActionExtractText,
                                          copyWithLabels ? lblPanel : L"", m_hoverOpenPanelFloating);
                        curX += wPanelCur;
                    }
                    if (showTranslateBtn) {
                        curX += btnGap;
                        m_btnTranslateFloatingRect = D2D1::RectF(curX, innerTop, curX + wTranslateCur, innerBot);
                        drawCapsuleAction(m_btnTranslateFloatingRect, CaptureIconId::ActionTranslate,
                                          copyWithLabels ? lblTranslate : L"", m_hoverTranslateFloating);
                        curX += wTranslateCur;
                    }
                    if (showMarkupTools) {
                        drawDivider(curX + sepSpace * 0.5f, innerTop, innerBot);
                        curX += sepSpace;

                        const float wH = markupWithLabels ? wHlFull : iconBtnW;
                        const float wW = markupWithLabels ? wWavyFull : iconBtnW;
                        const float wU = markupWithLabels ? wLineFull : iconBtnW;
                        const float wR = markupWithLabels ? wReplaceFull : iconBtnW;
                        const float segTotalW = segTrackPadX * 2.0f + wH + btnGap + wW + btnGap + wU + btnGap + wR;

                        // 内凹微晶分段轨道槽（Recessed Segmented Control Track）
                        const D2D1_RECT_F trackRc = D2D1::RectF(
                            curX, innerTop - 1.2f * dpiScale, curX + segTotalW, innerBot + 1.2f * dpiScale);
                        const float trackR = 7.4f * dpiScale;
                        ComPtr<ID2D1SolidColorBrush> trackBg, trackRim;
                        m_renderTarget->CreateSolidColorBrush(
                            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.052f)
                                       : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.048f),
                            trackBg.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(
                            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.080f)
                                       : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.070f),
                            trackRim.GetAddressOf());
                        if (trackBg) {
                            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(trackRc, trackR, trackR), trackBg.Get());
                        }
                        if (trackRim) {
                            m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(trackRc, trackR, trackR), trackRim.Get(), 0.85f * dpiScale);
                        }

                        curX += segTrackPadX;
                        m_btnHighlightFloatingRect = D2D1::RectF(curX, innerTop, curX + wH, innerBot);
                        drawCapsuleAction(m_btnHighlightFloatingRect, CaptureIconId::TextMarkupHighlight,
                                          markupWithLabels ? lblHl : L"", m_hoverHighlightFloating, activeHl,
                                          activeAccentBrush.Get(), true);
                        curX += wH + btnGap;

                        m_btnWavyFloatingRect = D2D1::RectF(curX, innerTop, curX + wW, innerBot);
                        drawCapsuleAction(m_btnWavyFloatingRect, CaptureIconId::TextMarkupWavy,
                                          markupWithLabels ? lblWavy : L"", m_hoverWavyFloating, activeWavy,
                                          activeAccentBrush.Get(), true);
                        curX += wW + btnGap;

                        m_btnUnderlineFloatingRect = D2D1::RectF(curX, innerTop, curX + wU, innerBot);
                        drawCapsuleAction(m_btnUnderlineFloatingRect, CaptureIconId::TextMarkupUnderline,
                                          markupWithLabels ? lblLine : L"", m_hoverUnderlineFloating, activeStraight,
                                          activeAccentBrush.Get(), true);
                        curX += wU + btnGap;

                        ComPtr<ID2D1SolidColorBrush> replaceAccentBrush;
                        m_renderTarget->CreateSolidColorBrush(
                            D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.96f), replaceAccentBrush.GetAddressOf());
                        m_btnTextReplaceFloatingRect = D2D1::RectF(curX, innerTop, curX + wR, innerBot);
                        drawCapsuleAction(m_btnTextReplaceFloatingRect, CaptureIconId::TextReplaceEdit,
                                          markupWithLabels ? lblReplace : L"", m_hoverTextReplaceFloating, false,
                                          replaceAccentBrush.Get(), true);
                        curX += wR + segTrackPadX;

                        drawDivider(curX + sepSpace * 0.5f, innerTop, innerBot);
                        curX += sepSpace;
                        drawColorSwatches(curX, innerTop, innerBot);

                        if (showUndoBtn) {
                            curX += btnGap;
                            m_btnUndoFloatingRect = D2D1::RectF(curX, innerTop, curX + iconBtnW, innerBot);
                            drawCapsuleAction(m_btnUndoFloatingRect, CaptureIconId::ActionUndo, L"", m_hoverUndoFloating);
                        }
                    }
                } else {
                    m_btnCopyFloatingRect = barRect;
                    drawCapsuleAction(m_btnCopyFloatingRect, CaptureIconId::ActionCopy, lblCopy, m_hoverCopyFloating);
                }
                }
            }

            // 4B. 原位无痕改字实时编辑态：Direct2D GPU 顶层焦框 + 选中高亮 + 60FPS 呼吸插入光标 + 精调浮岛
            if (m_editingTextReplaceIdx >= 0 &&
                m_editingTextReplaceIdx < static_cast<int>(m_markupElements.size()) &&
                ensureTextResources(dpiScale) && m_uiCenterTextFormat) {
                const auto& ed = m_markupElements[static_cast<size_t>(m_editingTextReplaceIdx)];
                const bool isZh = tools3000::core::isUiLanguageChinese();

                // 1) GPU 顶层高定编辑焦框 + 文字选区高亮 + 清晰锐利呼吸光标（0 CPU 合成，100% 永不污染图片）
                const auto ov = TextReplaceEngine::computeEditOverlayMetrics(
                    m_cleanBaseImage, buildTextReplaceSpecForOverlay(ed));
                float anchorCx = (static_cast<float>(ed.replaceSourceRect.x) +
                                  static_cast<float>(ed.replaceSourceRect.width) * 0.5f) * sx;
                float anchorTop = static_cast<float>(ed.replaceSourceRect.y) * sy;
                float anchorBot = static_cast<float>(ed.replaceSourceRect.y + ed.replaceSourceRect.height) * sy;

                const float pad = 4.5f * dpiScale;
                const float gap = 3.0f * dpiScale;
                const float barH = 30.0f * dpiScale;
                const bool barBelow = (anchorTop - barH - 9.0f * dpiScale < 6.0f * dpiScale);

                if (ov.valid) {
                    const D2D1_RECT_F focusRc = D2D1::RectF(
                        std::clamp(ov.boxLeft * sx, 1.5f, (std::max)(2.0f, size.width - 1.5f)),
                        std::clamp(ov.boxTop * sy, 1.5f, (std::max)(2.0f, size.height - 1.5f)),
                        std::clamp(ov.boxRight * sx, 2.5f, (std::max)(3.0f, size.width - 1.5f)),
                        std::clamp(ov.boxBottom * sy, 2.5f, (std::max)(3.0f, size.height - 1.5f)));
                    m_trEditBoxClientRect = focusRc;
                    anchorCx = (focusRc.left + focusRc.right) * 0.5f;
                    anchorTop = focusRc.top;
                    anchorBot = focusRc.bottom;

                    const bool effBarBelow = (anchorTop - barH - 9.0f * dpiScale < 6.0f * dpiScale);
                    const float focusR = 4.2f * dpiScale;
                    const D2D1_RECT_F haloRc = D2D1::RectF(
                        (std::max)(0.5f, focusRc.left - 2.2f * dpiScale),
                        (std::max)(0.5f, focusRc.top - 2.2f * dpiScale),
                        (std::min)(size.width - 0.5f, focusRc.right + 2.2f * dpiScale),
                        (std::min)(size.height - 0.5f, focusRc.bottom + 2.2f * dpiScale));

                    ComPtr<ID2D1SolidColorBrush> haloBr, tintBr, borderBr, selBr, caretBr, caretGlowBr;
                    const float accR = ov.darkBackground ? (std::min)(1.0f, themeRgb.r * 0.65f + 0.35f) : themeRgb.r;
                    const float accG = ov.darkBackground ? (std::min)(1.0f, themeRgb.g * 0.65f + 0.35f) : themeRgb.g;
                    const float accB = ov.darkBackground ? (std::min)(1.0f, themeRgb.b * 0.65f + 0.35f) : themeRgb.b;

                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(accR, accG, accB, 0.22f), haloBr.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(accR, accG, accB, ov.darkBackground ? 0.08f : 0.055f), tintBr.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(accR, accG, accB, 0.94f), borderBr.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(accR, accG, accB, ov.darkBackground ? 0.36f : 0.26f), selBr.GetAddressOf());
                    // 深底光标用极高对比度纯白核心 + 主题蓝微光，浅底用饱满主题蓝核心
                    m_renderTarget->CreateSolidColorBrush(
                        ov.darkBackground ? D2D1::ColorF(0.96f, 0.98f, 1.0f, 0.98f)
                                          : D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.98f),
                        caretBr.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(accR, accG, accB, 0.38f), caretGlowBr.GetAddressOf());

                    // 拖拽偏移离开原擦除区时，在旧字源区绘制极淡虚线参考幽灵框，直观提示擦除源位置（提交后自动消失）
                    if ((m_isDraggingReplacePos ||
                         std::abs(ed.replaceOffsetX) > 2.0f || std::abs(ed.replaceOffsetY) > 2.0f) &&
                        ed.replaceSourceRect.width > 0 && ed.replaceSourceRect.height > 0 && m_d2dFactory) {
                        const D2D1_RECT_F ghostRc = D2D1::RectF(
                            std::clamp(static_cast<float>(ed.replaceSourceRect.x) * sx, 1.5f, (std::max)(2.0f, size.width - 1.5f)),
                            std::clamp(static_cast<float>(ed.replaceSourceRect.y) * sy, 1.5f, (std::max)(2.0f, size.height - 1.5f)),
                            std::clamp(static_cast<float>(ed.replaceSourceRect.x + ed.replaceSourceRect.width) * sx, 2.5f, (std::max)(3.0f, size.width - 1.5f)),
                            std::clamp(static_cast<float>(ed.replaceSourceRect.y + ed.replaceSourceRect.height) * sy, 2.5f, (std::max)(3.0f, size.height - 1.5f)));
                        ComPtr<ID2D1SolidColorBrush> ghostBr;
                        ComPtr<ID2D1StrokeStyle> dashStyle;
                        const float dashes[] = {2.5f, 2.5f};
                        D2D1_STROKE_STYLE_PROPERTIES props = D2D1::StrokeStyleProperties(
                            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
                            D2D1_LINE_JOIN_ROUND, 10.0f, D2D1_DASH_STYLE_CUSTOM, 0.0f);
                        m_d2dFactory->CreateStrokeStyle(props, dashes, 2, dashStyle.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(
                            ov.darkBackground ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f)
                                              : D2D1::ColorF(0.15f, 0.23f, 0.35f, 0.26f),
                            ghostBr.GetAddressOf());
                        if (ghostBr && dashStyle) {
                            m_renderTarget->DrawRoundedRectangle(
                                D2D1::RoundedRect(ghostRc, 3.0f * dpiScale, 3.0f * dpiScale),
                                ghostBr.Get(), 1.05f * dpiScale, dashStyle.Get());
                        }
                    }

                    // 拖拽且与原行水平基线齐平时，左右侧外延极淡智能对齐参考丝线（0 遮挡文字，松手即隐）
                    if (m_isDraggingReplacePos && std::abs(ed.replaceOffsetY) <= 0.25f && m_d2dFactory) {
                        const float guideY = std::floor((focusRc.top + focusRc.bottom) * 0.5f) + 0.5f;
                        const float guideSpan = 28.0f * dpiScale;
                        ComPtr<ID2D1SolidColorBrush> guideBr;
                        ComPtr<ID2D1StrokeStyle> guideDash;
                        const float gDashes[] = {3.0f, 2.5f};
                        m_d2dFactory->CreateStrokeStyle(
                            D2D1::StrokeStyleProperties(D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
                                                        D2D1_LINE_JOIN_ROUND, 10.0f, D2D1_DASH_STYLE_CUSTOM, 0.0f),
                            gDashes, 2, guideDash.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(
                            ov.darkBackground ? D2D1::ColorF(0.20f, 0.86f, 0.68f, 0.72f)
                                              : D2D1::ColorF(0.06f, 0.65f, 0.50f, 0.72f),
                            guideBr.GetAddressOf());
                        if (guideBr && guideDash) {
                            const float l0 = (std::max)(2.0f, focusRc.left - guideSpan);
                            const float l1 = (std::max)(l0, focusRc.left - 3.0f * dpiScale);
                            const float r0 = (std::min)(size.width - 2.0f, focusRc.right + 3.0f * dpiScale);
                            const float r1 = (std::min)(size.width - 2.0f, focusRc.right + guideSpan);
                            if (l1 > l0 + 2.0f) {
                                m_renderTarget->DrawLine({l0, guideY}, {l1, guideY}, guideBr.Get(), 1.1f * dpiScale, guideDash.Get());
                            }
                            if (r1 > r0 + 2.0f) {
                                m_renderTarget->DrawLine({r0, guideY}, {r1, guideY}, guideBr.Get(), 1.1f * dpiScale, guideDash.Get());
                            }
                        }
                    }

                    // 柔光聚焦外环 + 微弱可编辑底色 + 清晰圆角编辑框
                    if (haloBr) {
                        m_renderTarget->DrawRoundedRectangle(
                            D2D1::RoundedRect(haloRc, focusR + 1.5f * dpiScale, focusR + 1.5f * dpiScale),
                            haloBr.Get(), 2.4f * dpiScale);
                    }
                    if (tintBr) {
                        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(focusRc, focusR, focusR), tintBr.Get());
                    }
                    if (selBr) {
                        for (const auto& sr : ov.selectionRects) {
                            const D2D1_RECT_F sRc = D2D1::RectF(
                                sr.x * sx, sr.y * sy, (sr.x + sr.width) * sx, (sr.y + sr.height) * sy);
                            m_renderTarget->FillRoundedRectangle(
                                D2D1::RoundedRect(sRc, 2.5f * dpiScale, 2.5f * dpiScale), selBr.Get());
                        }
                    }
                    if (borderBr) {
                        m_renderTarget->DrawRoundedRectangle(
                            D2D1::RoundedRect(focusRc, focusR, focusR), borderBr.Get(), 1.45f * dpiScale);
                    }

                    // 底部居中横向 6 点微晶药丸拖柄（彻底释放左右同行视野便于像素级对齐；
                    // 若上方工具浮岛被迫翻转到下方或贴近底边，则自动切到编辑框正上方居中，永不挡左右文字）
                    const float gripW = std::clamp((focusRc.right - focusRc.left) * 0.55f, 26.0f * dpiScale, 36.0f * dpiScale);
                    const float gripH = 11.5f * dpiScale;
                    const float gripGap = 4.0f * dpiScale;
                    const bool placeBelow = !effBarBelow && (focusRc.bottom + gripGap + gripH <= size.height - 2.0f);
                    const float gx0 = std::clamp(anchorCx - gripW * 0.5f, 2.0f, (std::max)(2.0f, size.width - gripW - 2.0f));
                    const float gy0 = placeBelow
                        ? (focusRc.bottom + gripGap)
                        : (std::max)(2.0f, focusRc.top - gripGap - gripH);
                    m_trDragHandleRect = D2D1::RectF(gx0, gy0, gx0 + gripW, gy0 + gripH);

                    const bool gripActive = m_isDraggingReplacePos || m_hoverReplaceDragHandle;
                    ComPtr<ID2D1SolidColorBrush> gripBgBr, gripDotBr;
                    m_renderTarget->CreateSolidColorBrush(
                        gripActive
                            ? D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.96f)
                            : (ov.darkBackground
                                ? D2D1::ColorF(36.0f / 255.0f, 44.0f / 255.0f, 58.0f / 255.0f, 0.92f)
                                : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.94f)),
                        gripBgBr.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(
                        gripActive
                            ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f)
                            : D2D1::ColorF(accR, accG, accB, 0.92f),
                        gripDotBr.GetAddressOf());
                    const float gripR = gripH * 0.5f;
                    if (gripBgBr) {
                        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(m_trDragHandleRect, gripR, gripR), gripBgBr.Get());
                    }
                    if (borderBr) {
                        m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(m_trDragHandleRect, gripR, gripR), borderBr.Get(), 1.0f * dpiScale);
                    }
                    if (gripDotBr) {
                        const float gCx = (m_trDragHandleRect.left + m_trDragHandleRect.right) * 0.5f;
                        const float gCy = (m_trDragHandleRect.top + m_trDragHandleRect.bottom) * 0.5f;
                        const float dotR = 1.05f * dpiScale;
                        const float dxDot = 3.8f * dpiScale;
                        const float dyDot = 1.95f * dpiScale;
                        for (int col = -1; col <= 1; ++col) {
                            m_renderTarget->FillEllipse(D2D1::Ellipse({gCx + col * dxDot, gCy - dyDot}, dotR, dotR), gripDotBr.Get());
                            m_renderTarget->FillEllipse(D2D1::Ellipse({gCx + col * dxDot, gCy + dyDot}, dotR, dotR), gripDotBr.Get());
                        }
                    }

                    // 拖拽移动位置时，顺滑衔接在拖柄外侧展示 0.5px 偏移微胶囊（零遮挡左右同行文字）
                    if (m_isDraggingReplacePos && m_uiCenterTextFormat) {
                        const std::wstring posLabel = std::format(L"X {:+.1f}  Y {:+.1f}", ed.replaceOffsetX, ed.replaceOffsetY);
                        const float badgeW = (std::max)(88.0f * dpiScale, measureUiTextWidth(posLabel, dpiScale) + 14.0f * dpiScale);
                        const float badgeH = 20.0f * dpiScale;
                        const float badgeX = std::clamp(anchorCx - badgeW * 0.5f, 4.0f * dpiScale,
                                                        (std::max)(4.0f * dpiScale, size.width - badgeW - 4.0f * dpiScale));
                        float badgeY = placeBelow
                            ? (m_trDragHandleRect.bottom + 5.0f * dpiScale)
                            : (m_trDragHandleRect.top - badgeH - 5.0f * dpiScale);
                        if (badgeY + badgeH > size.height - 4.0f * dpiScale) {
                            badgeY = (std::max)(4.0f * dpiScale, focusRc.top - badgeH - 6.0f * dpiScale);
                        } else if (badgeY < 4.0f * dpiScale) {
                            badgeY = (std::min)(size.height - badgeH - 4.0f * dpiScale, focusRc.bottom + 6.0f * dpiScale);
                        }
                        const D2D1_RECT_F badgeRc = D2D1::RectF(badgeX, badgeY, badgeX + badgeW, badgeY + badgeH);
                        ComPtr<ID2D1SolidColorBrush> badgeBg, badgeTxt;
                        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.88f), badgeBg.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.96f, 0.98f, 1.0f, 0.98f), badgeTxt.GetAddressOf());
                        if (badgeBg) {
                            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(badgeRc, 5.0f * dpiScale, 5.0f * dpiScale), badgeBg.Get());
                        }
                        if (badgeTxt) {
                            m_renderTarget->DrawTextW(posLabel.c_str(), static_cast<UINT32>(posLabel.size()),
                                                      m_uiCenterTextFormat.Get(), badgeRc, badgeTxt.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                        }
                    }

                    // 清晰锐利 530ms 呼吸插入光标（打字/移动后 520ms 内瞬间常亮；拖拽位置期间暂隐免干扰对齐）
                    const uint32_t nowTick = GetTickCount();
                    const bool caretVisible = !m_isDraggingReplacePos && (
                        (nowTick - ed.textLastCaretTick < 520u) ||
                        (((nowTick - ed.textLastCaretTick) / 530u) % 2u == 0u));
                    if (caretVisible && caretBr) {
                        const float cxPx = std::floor(ov.caretX * sx) + 0.5f;
                        const float cTopPx = ov.caretTop * sy;
                        const float cBotPx = ov.caretBottom * sy;
                        if (caretGlowBr) {
                            m_renderTarget->DrawLine({cxPx, cTopPx}, {cxPx, cBotPx}, caretGlowBr.Get(), 4.0f * dpiScale);
                        }
                        m_renderTarget->DrawLine({cxPx, cTopPx}, {cxPx, cBotPx}, caretBr.Get(), 1.75f * dpiScale);
                    }
                } else {
                    m_trDragHandleRect = {};
                    m_trEditBoxClientRect = {};
                }
                (void)barBelow;

                const std::wstring sizeStr = std::format(L"{:.1f}", ed.fontSize);
                const wchar_t* weightLbl = (ed.replaceFontWeight >= 650) ? (tools3000::core::trWCstrFor(isZh, L"粗体", L"Bold"))
                    : ((ed.replaceFontWeight >= 550) ? (tools3000::core::trWCstrFor(isZh, L"半粗", L"Semi"))
                    : ((ed.replaceFontWeight >= 460) ? (tools3000::core::trWCstrFor(isZh, L"中等", L"Med"))
                    : (tools3000::core::trWCstrFor(isZh, L"常规", L"Reg"))));
                const wchar_t* famLbl = (ed.replaceFontClass == 1) ? (tools3000::core::trWCstrFor(isZh, L"等宽", L"Mono"))
                    : ((ed.replaceFontClass == 2) ? (tools3000::core::trWCstrFor(isZh, L"宋体", L"Serif"))
                    : (tools3000::core::trWCstrFor(isZh, L"无衬线", L"Sans")));
                const wchar_t* bgLbl = (ed.replaceBgMode == 1) ? (tools3000::core::trWCstrFor(isZh, L"平面底", L"Plane"))
                    : ((ed.replaceBgMode == 2) ? (tools3000::core::trWCstrFor(isZh, L"AI修复", L"AI Fill"))
                    : (tools3000::core::trWCstrFor(isZh, L"智能底", L"Auto")));
                const bool showReflowBtn = (ed.replaceRightTailRect.width > 0 && ed.replaceRightTailRect.height > 0);
                const wchar_t* reflowLbl = ed.replaceReflowRight
                    ? (tools3000::core::trWCstrFor(isZh, L"顺延", L"Reflow"))
                    : (tools3000::core::trWCstrFor(isZh, L"原位", L"Fixed"));
                const wchar_t* doneLbl = tools3000::core::trWCstrFor(isZh, L"完成", L"Done");

                const float wDec = 24.0f * dpiScale;
                const float wSize = 36.0f * dpiScale;
                const float wInc = 24.0f * dpiScale;
                const float wWgt = 44.0f * dpiScale;
                const float wFam = 52.0f * dpiScale;
                const float wBg  = 54.0f * dpiScale;
                const float wReflow = showReflowBtn ? (46.0f * dpiScale) : 0.0f;
                const float wDone = 48.0f * dpiScale;
                const float totalW = pad * 2.0f + wDec + wSize + wInc + wWgt + wFam + wBg +
                                     (showReflowBtn ? (wReflow + gap) : 0.0f) + wDone + gap * 6.0f;

                const float bx = std::clamp(anchorCx - totalW * 0.5f, 6.0f * dpiScale,
                                            (std::max)(6.0f * dpiScale, size.width - totalW - 6.0f * dpiScale));
                float by = anchorTop - barH - 9.0f * dpiScale;
                if (by < 6.0f * dpiScale) {
                    by = anchorBot + 9.0f * dpiScale;
                }
                by = std::clamp(by, 6.0f * dpiScale, (std::max)(6.0f * dpiScale, size.height - barH - 6.0f * dpiScale));

                const bool trBarOverlapsEditBox =
                    (m_trEditBoxClientRect.bottom > m_trEditBoxClientRect.top &&
                     by < m_trEditBoxClientRect.bottom + 2.0f &&
                     (by + barH) > m_trEditBoxClientRect.top - 2.0f);
                const bool needExternalTrBar =
                    (totalW + 12.0f * dpiScale > size.width) ||
                    (size.height < 96.0f * dpiScale) ||
                    trBarOverlapsEditBox;

                if (needExternalTrBar) {
                    clearTextReplaceToolbarRects();
                    externalBarReq.kind = PinFloatingBarKind::TextReplaceControls;
                    externalBarReq.sticky = true;
                    externalBarReq.preferAbove = true;
                    externalBarReq.items.clear();
                    auto pushTr = [&](int cmdId, const std::wstring& lbl, float wDip,
                                      bool primary = false, bool active = false, bool staticLbl = false) {
                        PinFloatingBarItem it{};
                        it.commandId = cmdId;
                        it.hasIcon = false;
                        it.label = lbl;
                        it.fixedWidthDip = wDip;
                        it.isPrimary = primary;
                        it.isActive = active;
                        it.isStaticLabel = staticLbl;
                        externalBarReq.items.push_back(std::move(it));
                    };
                    pushTr(kPinBtnTrFontDec, L"A-", 26.0f);
                    pushTr(-1, sizeStr, 36.0f, false, false, true);
                    pushTr(kPinBtnTrFontInc, L"A+", 26.0f);
                    pushTr(kPinBtnTrWeight, weightLbl, 44.0f);
                    pushTr(kPinBtnTrFamily, famLbl, 52.0f);
                    pushTr(kPinBtnTrBgMode, bgLbl, 54.0f);
                    if (showReflowBtn) {
                        pushTr(kPinBtnTrReflow, reflowLbl, 46.0f, false, ed.replaceReflowRight);
                    }
                    pushTr(kPinBtnTrDone, doneLbl, 48.0f, true);
                } else {
                const D2D1_RECT_F trBarRc = D2D1::RectF(bx, by, bx + totalW, by + barH);
                FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), trBarRc, 11.5f * dpiScale, pal.isDark);

                ComPtr<ID2D1SolidColorBrush> txtBr, subBr, accentBr, accentTextBr, onAccentBr;
                m_renderTarget->CreateSolidColorBrush(pal.textPrimary, txtBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(pal.textSecondary, subBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.96f), accentBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(pal.accentText, accentTextBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(pal.onAccent, onAccentBr.GetAddressOf());

                const float iTop = by + 3.5f * dpiScale;
                const float iBot = by + barH - 3.5f * dpiScale;
                float cx = bx + pad;

                auto drawTrBtn = [&](D2D1_RECT_F& outRc, float w, const wchar_t* label, int btnId,
                                     bool isPrimary = false, bool isActive = false) {
                    outRc = D2D1::RectF(cx, iTop, cx + w, iBot);
                    const bool hov = (m_hoveredTrBtnId == btnId);
                    if (isPrimary) {
                        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), outRc, 7.0f * dpiScale,
                                                         hov, false, false, true, 1.0f, pal.isDark);
                        if (onAccentBr) {
                            m_renderTarget->DrawTextW(label, static_cast<UINT32>(wcslen(label)),
                                                      m_uiCenterTextFormat.Get(), outRc, onAccentBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                        }
                    } else {
                        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), outRc, 7.0f * dpiScale,
                                                         hov, isActive, false, false, 1.0f, pal.isDark);
                        ID2D1SolidColorBrush* useTxt = (isActive && accentTextBr) ? accentTextBr.Get() : txtBr.Get();
                        if (useTxt) {
                            m_renderTarget->DrawTextW(label, static_cast<UINT32>(wcslen(label)),
                                                      m_uiCenterTextFormat.Get(), outRc, useTxt, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                        }
                    }
                    cx += w + gap;
                };

                drawTrBtn(m_btnTrFontDecRect, wDec, L"A-", kPinBtnTrFontDec);
                {
                    const D2D1_RECT_F szRc = D2D1::RectF(cx, iTop, cx + wSize, iBot);
                    if (subBr) {
                        m_renderTarget->DrawTextW(sizeStr.c_str(), static_cast<UINT32>(sizeStr.size()),
                                                  m_uiCenterTextFormat.Get(), szRc, subBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                    cx += wSize + gap;
                }
                drawTrBtn(m_btnTrFontIncRect, wInc, L"A+", kPinBtnTrFontInc);
                drawTrBtn(m_btnTrWeightRect, wWgt, weightLbl, kPinBtnTrWeight);
                drawTrBtn(m_btnTrFamilyRect, wFam, famLbl, kPinBtnTrFamily);
                drawTrBtn(m_btnTrBgModeRect, wBg, bgLbl, kPinBtnTrBgMode);
                if (showReflowBtn) {
                    drawTrBtn(m_btnTrReflowRect, wReflow, reflowLbl, kPinBtnTrReflow, false, ed.replaceReflowRight);
                } else {
                    m_btnTrReflowRect = {};
                }
                drawTrBtn(m_btnTrDoneRect, wDone, doneLbl, kPinBtnTrDone, true);
                }
            }

            // 5. 图中二维码热区四角取景框与清透一键复制角标
            for (size_t q = 0; q < m_qrCodes.size(); ++q) {
                m_qrCodes[q].badgeRect = D2D1::RectF(0, 0, 0, 0);
                if (m_isSelectingText || size.width < 76.0f * dpiScale || size.height < 42.0f * dpiScale) {
                    continue;
                }
                const auto& qb = m_qrCodes[q].origBox;
                const D2D1_RECT_F qrc = D2D1::RectF(
                    qb.x * m_scale, qb.y * m_scale,
                    (qb.x + qb.width) * m_scale, (qb.y + qb.height) * m_scale);

                if (selStrokeBrush && (qrc.right - qrc.left) >= 16.0f && (qrc.bottom - qrc.top) >= 16.0f) {
                    const float arm = (std::min)(10.0f * dpiScale, (std::min)(qrc.right - qrc.left, qrc.bottom - qrc.top) * 0.25f);
                    const float sw = 1.6f * dpiScale;
                    // 左上、右上、右下、左下 L 型取景线
                    m_renderTarget->DrawLine({qrc.left, qrc.top}, {qrc.left + arm, qrc.top}, selStrokeBrush.Get(), sw);
                    m_renderTarget->DrawLine({qrc.left, qrc.top}, {qrc.left, qrc.top + arm}, selStrokeBrush.Get(), sw);
                    m_renderTarget->DrawLine({qrc.right - arm, qrc.top}, {qrc.right, qrc.top}, selStrokeBrush.Get(), sw);
                    m_renderTarget->DrawLine({qrc.right, qrc.top}, {qrc.right, qrc.top + arm}, selStrokeBrush.Get(), sw);
                    m_renderTarget->DrawLine({qrc.right - arm, qrc.bottom}, {qrc.right, qrc.bottom}, selStrokeBrush.Get(), sw);
                    m_renderTarget->DrawLine({qrc.right, qrc.bottom - arm}, {qrc.right, qrc.bottom}, selStrokeBrush.Get(), sw);
                    m_renderTarget->DrawLine({qrc.left, qrc.bottom}, {qrc.left + arm, qrc.bottom}, selStrokeBrush.Get(), sw);
                    m_renderTarget->DrawLine({qrc.left, qrc.bottom - arm}, {qrc.left, qrc.bottom}, selStrokeBrush.Get(), sw);
                }

                const bool isZh = tools3000::core::isUiLanguageChinese();
                const wchar_t* qrLabel = tools3000::core::trWCstrFor(isZh, L"复制二维码", L"Copy QR");
                const float qrTw = measureUiTextWidth(qrLabel, dpiScale);
                const float qrW = (std::min)(
                    std::ceil((std::max)(72.0f * dpiScale, 24.0f * dpiScale + qrTw + 10.0f * dpiScale)),
                    (std::max)(48.0f * dpiScale, size.width - 12.0f * dpiScale));
                const float qrH = 24.0f * dpiScale;
                const float qrCenterX = (qrc.left + qrc.right) * 0.5f;
                const float qrX = std::clamp(qrCenterX - qrW * 0.5f, 6.0f * dpiScale,
                                             (std::max)(6.0f * dpiScale, size.width - qrW - 6.0f * dpiScale));
                float qrY = qrc.bottom + 5.0f * dpiScale;
                if (qrY + qrH + 4.0f * dpiScale > size.height) {
                    qrY = (std::max)(6.0f * dpiScale, qrc.top - qrH - 5.0f * dpiScale);
                }
                qrY = std::clamp(qrY, 6.0f * dpiScale, (std::max)(6.0f * dpiScale, size.height - qrH - 6.0f * dpiScale));

                const D2D1_RECT_F badgeRc = D2D1::RectF(qrX, qrY, qrX + qrW, qrY + qrH);
                m_qrCodes[q].badgeRect = badgeRc;

                const bool qrHovered = (m_hoveredQrBadgeIndex == static_cast<int>(q));
                FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), badgeRc, 5.0f * dpiScale, pal.isDark);
                FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), badgeRc, 4.0f * dpiScale,
                                                qrHovered, false, false, false, 0.94f, pal.isDark);

                ComPtr<ID2D1SolidColorBrush> qrTxtBr;
                m_renderTarget->CreateSolidColorBrush(pal.textPrimary, qrTxtBr.GetAddressOf());
                const D2D1_RECT_F qrIcRc = D2D1::RectF(
                    qrX + 4.0f * dpiScale, qrY + 3.0f * dpiScale,
                    qrX + 21.0f * dpiScale, qrY + qrH - 3.0f * dpiScale);
                CaptureVectorIcons::renderIcon(
                    m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::PropQrCode, qrIcRc, qrTxtBr.Get(), dpiScale);
                if (ensureTextResources(dpiScale) && m_uiLeadTextFormat && qrTxtBr && qrW > 34.0f * dpiScale) {
                    const D2D1_RECT_F lblRc = D2D1::RectF(
                        qrX + 22.5f * dpiScale, qrY,
                        (std::max)(qrX + 22.5f * dpiScale, qrX + qrW - 4.0f * dpiScale), qrY + qrH);
                    m_renderTarget->DrawTextW(
                        qrLabel, static_cast<UINT32>(wcslen(qrLabel)),
                        m_uiLeadTextFormat.Get(), lblRc, qrTxtBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
        }

        const float curDpiScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd) : m_dpiScale;
        // 统一净空策略：无论大/小贴图，顶部工具栏与分组快捷入口均物理剥离至外置无焦点微晶浮条
        // (PinFloatingBarWindow)，彻底杜绝压住图片首行文字与日常截屏污染；
        // 且外置浮条故意不加 WDA_EXCLUDEFROMCAPTURE，需要演示/反馈截图时拉大框选即可完整截下。
        clearHoverToolbarRects();
        m_btnGroupBadgeRect = {};
        m_btnCardQuickCopyRect = {};
        m_btnCardSelectTextRect = {};

        const PinToolbarVisibilityInput tbVisIn{
            configuredToolbarTriggerMode(),
            m_isHovering,
            m_hoverAlpha,
            m_clickToolbarPinned,
            m_folded,
            m_isDragging,
            m_resizeDrag.active(),
            m_isSelectingText,
            m_cropMode,
            m_editingTextReplaceIdx >= 0
        };
        const PinToolbarVisibilityDecision tbVis = resolvePinToolbarVisibility(tbVisIn);
        if (externalBarReq.kind == PinFloatingBarKind::Hidden && tbVis.shouldShow) {
            const PinHoverToolbarOptions tbOpts = configuredHoverToolbarOptions();
            const bool translateActive = isShowingTranslation() || isTranslationInFlight();
            const bool isZh = tools3000::core::isUiLanguageChinese();
            const bool hasGroup = (m_groupId >= PinGroupConstants::kMinGroupId);
            m_lastToolbarIsDark = pal.isDark;

            externalBarReq.kind = PinFloatingBarKind::HoverToolbar;
            externalBarReq.sticky = tbVis.sticky;
            externalBarReq.preferAbove = true;
            externalBarReq.items.clear();

            // 0. 分组入口（合入外置工具栏最左侧，彻底消灭压住贴图左上角文字的孤立悬浮圆钮）
            {
                PinFloatingBarItem grp{};
                grp.commandId = kPinBtnGroupBadge;
                if (hasGroup) {
                    std::wstring badgeLabel = PinGroupPalette::shortLabel(m_groupId, isZh);
                    const std::wstring customLabel = PinGroupPalette::customName(m_groupId);
                    if (!customLabel.empty()) {
                        badgeLabel = (customLabel.size() > 8) ? (customLabel.substr(0, 8) + L"…") : customLabel;
                    }
                    grp.hasIcon = false;
                    grp.hasLeadingDot = true;
                    grp.leadingDotColor = PinGroupPalette::accentColor(m_groupId, 0.96f);
                    grp.label = std::move(badgeLabel);
                    grp.tooltip = tools3000::core::trWCstrFor(isZh, L"切换或管理贴图分组", L"Manage Pin Group");
                } else {
                    grp.icon = CaptureIconId::ActionPinGroup;
                    grp.hasIcon = true;
                    grp.tooltip = tools3000::core::trWCstrFor(isZh, L"加入贴图分组", L"Assign to Group");
                }
                externalBarReq.items.push_back(std::move(grp));

                PinFloatingBarItem div{};
                div.isDivider = true;
                externalBarReq.items.push_back(std::move(div));
            }

            // 0.5 自定义备注快捷按钮（永远保持纯图标紧凑对称，绝不把长备注文字塞进顶部工具条；备注内容独立展示于贴图正下方）
            {
                PinFloatingBarItem noteItem{};
                noteItem.commandId = kPinBtnNote;
                noteItem.icon = CaptureIconId::ToolPen;
                noteItem.hasIcon = true;
                if (!m_noteUtf8.empty()) {
                    std::wstring notePreview = tools3000::core::WinUtils::utf8ToWstring(m_noteUtf8);
                    if (notePreview.size() > 36) notePreview = notePreview.substr(0, 36) + L"…";
                    noteItem.isActive = true;
                    noteItem.tooltip = std::wstring(tools3000::core::trWCstrFor(isZh, L"编辑备注 (F2)", L"Edit Note (F2)")) +
                                       L" · " + notePreview;
                } else {
                    noteItem.tooltip = tools3000::core::trWCstrFor(isZh, L"添加备注 (F2)", L"Add Note (F2)");
                }
                externalBarReq.items.push_back(std::move(noteItem));
            }

            auto pushTb = [&](int cmdId, CaptureIconId iconId, std::wstring tip,
                              bool active = false, bool danger = false, bool dragTrigger = false) {
                PinFloatingBarItem it{};
                it.commandId = cmdId;
                it.icon = iconId;
                it.tooltip = std::move(tip);
                it.hasIcon = true;
                it.isActive = active;
                it.isDanger = danger;
                it.isDragTrigger = dragTrigger;
                externalBarReq.items.push_back(std::move(it));
            };

            if (isAnimatedGif()) {
                pushTb(kPinBtnGifPlayPause,
                       m_gifPlaying ? CaptureIconId::ActionRecordPause : CaptureIconId::ActionRecordStart,
                       m_gifPlaying
                           ? tools3000::core::trWCstrFor(isZh, L"暂停动图 (Space)", L"Pause Animation (Space)")
                           : tools3000::core::trWCstrFor(isZh, L"继续播放 (Space)", L"Resume Animation (Space)"),
                       !m_gifPlaying);
            }
            pushTb(kPinBtnFold, CaptureIconId::ActionFold,
                   tools3000::core::trWCstrFor(isZh, L"折叠胶囊 (M)", L"Fold Capsule (M)"));
            pushTb(kPinBtnRotate, CaptureIconId::ActionRotate,
                   tools3000::core::trWCstrFor(isZh, L"旋转 90° (R / 1·2)", L"Rotate 90° (R / 1·2)"));
            pushTb(kPinBtnInvert, CaptureIconId::ActionInvert,
                   tools3000::core::trWCstrFor(isZh, L"色彩反转 (I)", L"Invert Colors (I)"));
            if (tbOpts.showAnnotate) {
                pushTb(kPinBtnEdit, CaptureIconId::ToolPen,
                       tools3000::core::trWCstrFor(isZh, L"二次标注 (E)", L"Annotate (E)"));
            }
            pushTb(kPinBtnCrop, CaptureIconId::PropAspectRatio,
                   tools3000::core::trWCstrFor(isZh, L"局部裁剪 (K)", L"Crop Pin (K)"),
                   m_cropMode);
            if (tbOpts.showOcr) {
                std::wstring ocrTip;
                if (!m_pinnedSourceText.empty()) {
                    ocrTip = tools3000::core::trWCstrFor(isZh, L"复制原文 (Ctrl+C)", L"Copy Text (Ctrl+C)");
                } else {
                    ocrTip = tools3000::core::trWCstrFor(isZh, L"识别文字 / 划词 (Alt)", L"Recognize Text (Alt)");
                    const std::wstring ocrEng = ocrEngineShort();
                    if (!ocrEng.empty()) {
                        ocrTip += L" · " + ocrEng;
                    }
                }
                pushTb(kPinBtnText,
                       m_pinnedSourceText.empty() ? CaptureIconId::ActionExtractText : CaptureIconId::ToolText,
                       std::move(ocrTip),
                       m_textSelectionMode);
            }
            if (tbOpts.showTranslate) {
                std::wstring trTip;
                if (isTranslationInFlight()) {
                    trTip = tools3000::core::trWCstrFor(isZh, L"正在翻译...", L"Translating...");
                } else if (isShowingTranslation()) {
                    trTip = tools3000::core::trWCstrFor(isZh, L"切回原图 (Tab · Shift 重译)", L"Original (Tab · Shift Retranslate)");
                    if (!m_translatedProviderShort.empty()) {
                        trTip += L" · " + m_translatedProviderShort;
                    }
                } else if (hasTranslationResult()) {
                    trTip = tools3000::core::trWCstrFor(isZh, L"切回译图 (Tab · Shift 重译)", L"Translated (Tab · Shift Retranslate)");
                    if (!m_translatedProviderShort.empty()) {
                        trTip += L" · " + m_translatedProviderShort;
                    }
                } else {
                    trTip = tools3000::core::trWCstrFor(isZh, L"原位翻译 (Ctrl+Shift+T)", L"Translate In-Place (Ctrl+Shift+T)");
                }
                pushTb(kPinBtnTranslate, CaptureIconId::ActionTranslate, std::move(trTip), translateActive);
            }
            pushTb(kPinBtnCopy, CaptureIconId::ActionCopy,
                   tools3000::core::trWCstrFor(isZh, L"复制贴图 (Ctrl+C)", L"Copy Pin (Ctrl+C)"));
            pushTb(kPinBtnSave, CaptureIconId::ActionSave,
                   tools3000::core::trWCstrFor(isZh, L"保存图片 (Ctrl+S)", L"Save Image (Ctrl+S)"));
            pushTb(kPinBtnDragOut, CaptureIconId::ActionOpenLink,
                   tools3000::core::trWCstrFor(isZh, L"拖出图片文件（拖到微信/文件夹）", L"Drag Out Image File (to Apps/Folders)"),
                   false, false, /*dragTrigger=*/true);
            pushTb(kPinBtnClose, CaptureIconId::ActionCancel,
                   tools3000::core::trWCstrFor(isZh, L"关闭贴图 (Esc)", L"Close Pin (Esc)"),
                   false, true);
        }

        const std::vector<D2D1_RECT_F> translatedTextRects = isShowingTranslation()
            ? collectTranslatedTextWindowRects(sx, sy)
            : std::vector<D2D1_RECT_F>{};

        // 边框与边界区分（世界级纯净画布 + Per-Pin 双态外扩幽灵光环）：
        // - PinWindow 主画布 100% 纯净原图，严禁往图像像素内缩绘制蓝色/彩色/深色边框；
        // - 每张贴图通过 PinBorderChromeWindow 挂载独立外扩幽灵光环（WDA_EXCLUDEFROMCAPTURE 截屏自动隐身，
        //   且 Z-Order 严格锚定在 ownerHwnd 紧下方，数学保证永不盖住右键菜单与外置工具栏）：
        //     * SoftGlow（默认方案 A）：静止态 360° 悬浮柔影 + 1px 淡主题/分组微光细边，聚焦/悬停点亮主题外发光；
        //     * VividGlow：静止态即带清晰柔和主题/分组外发光环，聚焦时进一步提亮加宽；
        //     * ShadowOnly：全态严格 0px 描边与 0px 外发光，仅呈现干净 360° 物理悬浮柔影；
        //     * None（或单张关闭 m_showBorder）：0px 描边与 0px 外发光，若同时关闭阴影则隐藏外置光环实现 1:1 纯像素无缝拼贴 (#417)。
        const PinBorderStyle borderStyle = effectiveBorderStyle();
        const bool showPinBorder = m_showBorder && (borderStyle != PinBorderStyle::None);
        const bool showPinShadow = m_showShadow;
        const bool hasBorderStrokeEffect = showPinBorder && (borderStyle != PinBorderStyle::ShadowOnly);
        const float scaledCardR = (m_cardCornerRadius > 0.5f)
            ? std::clamp(m_cardCornerRadius * m_scale, 3.0f, (std::max)(3.0f, (std::min)(size.width, size.height) * 0.5f))
            : 0.0f;
        const bool isSourceTextCard = !m_pinnedSourceText.empty();
        const bool hasGroup = (m_groupId >= PinGroupConstants::kMinGroupId);
        const bool isActiveHighlight = (m_focused || m_isHovering);
        const bool allowBorderChrome = !m_usePerPixelAlpha || isActiveHighlight || m_clickThrough;
        if (allowBorderChrome && !m_zoomStageActive && !m_folded &&
            (m_clickThrough || hasBorderStrokeEffect || showPinShadow)) {
            wantBorderChrome = true;
            borderChromeReq.dpiScale = curDpiScale;
            borderChromeReq.cornerRadiusPx = scaledCardR;
            borderChromeReq.opacityScale = m_opacity;
            borderChromeReq.isDarkTheme = pal.isDark;

            const tools3000::core::AccentColorRGB themeRgb = FloatingGlassBar::effectiveAccentRGB();
            const D2D1_COLOR_F baseAccent = hasGroup
                ? PinGroupPalette::accentColor(m_groupId, 1.0f)
                : D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 1.0f);

            if (m_clickThrough && (!hasBorderStrokeEffect || !m_focused)) {
                borderChromeReq.color = D2D1::ColorF(0.0f, 0.85f, 1.0f, 0.84f);
                borderChromeReq.strokeWidthPx = 1.8f * curDpiScale;
                borderChromeReq.glowPx = 6.0f * curDpiScale;
                borderChromeReq.glowIntensity = 0.42f;
                borderChromeReq.shadowRadiusPx = 8.0f * curDpiScale;
                borderChromeReq.shadowIntensity = pal.isDark ? 0.34f : 0.22f;
            } else if (!showPinBorder && showPinShadow) {
                // #247 / #417: 边框关闭（或风格为 None）但独立阴影开启 -> 彻底 0px 描边与 0px 外发光，仅呈现纯净外扩投影
                borderChromeReq.color = D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f);
                borderChromeReq.strokeWidthPx = 0.0f;
                borderChromeReq.glowPx = 0.0f;
                borderChromeReq.glowIntensity = 0.0f;
                borderChromeReq.shadowRadiusPx = (isActiveHighlight ? 10.5f : 9.0f) * curDpiScale;
                borderChromeReq.shadowIntensity = pal.isDark
                    ? (isActiveHighlight ? 0.48f : 0.42f)
                    : (isActiveHighlight ? 0.32f : 0.27f);
            } else if (borderStyle == PinBorderStyle::ShadowOnly) {
                // #417: ShadowOnly 严格 0px 描边、0px 外发光，仅呈现 360° 悬浮光学柔影
                borderChromeReq.color = D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f);
                borderChromeReq.strokeWidthPx = 0.0f;
                borderChromeReq.glowPx = 0.0f;
                borderChromeReq.glowIntensity = 0.0f;
                borderChromeReq.shadowRadiusPx = (isActiveHighlight ? 11.0f : 9.5f) * curDpiScale;
                borderChromeReq.shadowIntensity = pal.isDark
                    ? (isActiveHighlight ? 0.54f : 0.44f)
                    : (isActiveHighlight ? 0.36f : 0.28f);
            } else if (borderStyle == PinBorderStyle::VividGlow) {
                const float strokeA = m_focused ? 0.98f : (m_isHovering ? 0.86f : (hasGroup ? 0.78f : 0.72f));
                borderChromeReq.color = D2D1::ColorF(baseAccent.r, baseAccent.g, baseAccent.b, strokeA);
                borderChromeReq.strokeWidthPx = (m_focused ? 2.2f : (m_isHovering ? 2.0f : 1.6f)) * curDpiScale;
                borderChromeReq.glowPx = (m_focused ? 8.5f : (m_isHovering ? 7.5f : 6.5f)) * curDpiScale;
                borderChromeReq.glowIntensity = m_focused ? 0.52f : (m_isHovering ? 0.42f : 0.34f);
                borderChromeReq.shadowRadiusPx = 9.0f * curDpiScale;
                borderChromeReq.shadowIntensity = pal.isDark ? 0.38f : 0.24f;
            } else {
                // SoftGlow（方案 A 默认）：静止态 360° 悬浮柔影 + 1px 淡主题/分组微光细边，聚焦/悬停点亮主题外发光
                if (isActiveHighlight) {
                    if (isSourceTextCard && !hasGroup && !m_textSelectionMode && !m_focused) {
                        borderChromeReq.color = D2D1::ColorF(0.28f, 0.36f, 0.48f, 0.68f);
                        borderChromeReq.strokeWidthPx = 1.5f * curDpiScale;
                        borderChromeReq.glowPx = 4.5f * curDpiScale;
                        borderChromeReq.glowIntensity = 0.22f;
                    } else {
                        const float strokeA = m_focused
                            ? (isSourceTextCard && !hasGroup ? 0.86f : 0.96f)
                            : (hasGroup ? 0.82f : 0.74f);
                        borderChromeReq.color = D2D1::ColorF(baseAccent.r, baseAccent.g, baseAccent.b, strokeA);
                        borderChromeReq.strokeWidthPx = (m_focused ? (isSourceTextCard ? 1.8f : 2.0f) : 1.7f) * curDpiScale;
                        borderChromeReq.glowPx = (m_focused ? 7.0f : 5.5f) * curDpiScale;
                        borderChromeReq.glowIntensity = m_focused ? 0.42f : 0.28f;
                    }
                    borderChromeReq.shadowRadiusPx = 10.0f * curDpiScale;
                    borderChromeReq.shadowIntensity = pal.isDark ? 0.46f : 0.30f;
                } else {
                    // 静止态：360° 悬浮柔影 + 1px 克制微光细边（白底贴白底 / 黑底贴黑底一眼区分，久看不吵眼）
                    const float idleAlpha = hasGroup
                        ? 0.58f
                        : (pal.isDark ? 0.44f : 0.38f);
                    borderChromeReq.color = D2D1::ColorF(baseAccent.r, baseAccent.g, baseAccent.b, idleAlpha);
                    borderChromeReq.strokeWidthPx = (hasGroup ? 1.25f : 1.05f) * curDpiScale;
                    borderChromeReq.glowPx = (hasGroup ? 4.5f : 3.5f) * curDpiScale;
                    borderChromeReq.glowIntensity = hasGroup ? 0.22f : 0.14f;
                    borderChromeReq.shadowRadiusPx = 9.0f * curDpiScale;
                    borderChromeReq.shadowIntensity = pal.isDark ? 0.42f : 0.27f;
                }
            }

            // #247: 阴影开关与边框样式完全解耦；关闭阴影时全样式（含穿透态）阴影强度归 0
            if (!showPinShadow) {
                borderChromeReq.shadowIntensity = 0.0f;
                borderChromeReq.shadowRadiusPx = 0.0f;
            }
        }

        // 后台首次显式异步 OCR / 原位翻译等待期微胶囊、底部悬停微晶对照条与静置瞬态确认胶囊
        m_lastRenderedOcrBadge = false;
        const bool translateWaiting = m_translationInFlight.load(std::memory_order_acquire);
        const bool ocrWaiting = ((!m_silentOcrPreload.load(std::memory_order_acquire) &&
                                  m_ocrInFlightVersion.load(std::memory_order_acquire) != 0 &&
                                  !m_ocrReady.load(std::memory_order_acquire)) ||
                                 m_extractTextInFlight.load(std::memory_order_acquire));
        const uint64_t nowHudTick = GetTickCount64();
        const bool showPctBadge = (!m_hudBadgeText.empty() && nowHudTick < m_hudBadgeUntilTick);
        // 方案 B：鼠标悬停在已翻译贴图（译图态与原图对照态均可见）时显示底部微晶对照与快速切语条；
        // Issue #64：静置无悬停时仅在刚译完 2s 瞬态确认期内经译文包围盒避让显示单行微标，2s 后 0 遮挡纯净画布
        const bool showHoverTranslateBar = (hasTranslationResult() && !translateWaiting &&
                                            !m_isSelectingText && m_editingTextReplaceIdx < 0 &&
                                            !showPctBadge && m_hoverAlpha > 0.05f);
        const bool showTransientTranslatedPill =
            (!showHoverTranslateBar &&
             isShowingTranslation() && !translateWaiting &&
             !m_isSelectingText && m_editingTextReplaceIdx < 0 &&
             !showPctBadge && m_hoverAlpha <= 0.05f && nowHudTick < m_translatePillUntilTick &&
             size.width >= 110.0f * curDpiScale && size.height >= 64.0f * curDpiScale);
        if ((ocrWaiting || translateWaiting || showPctBadge || showHoverTranslateBar || showTransientTranslatedPill) &&
            size.width >= 44.0f && size.height >= 24.0f) {
            const float hudScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd) : (m_dpiScale > 0.0f ? m_dpiScale : 1.0f);
            if (ensureTextResources(hudScale) && m_uiCenterTextFormat) {
                const auto hudPal = FloatingGlassBar::resolveHudPalette();
                ComPtr<ID2D1SolidColorBrush> hudTxtBr;
                m_renderTarget->CreateSolidColorBrush(hudPal.textPrimary, hudTxtBr.GetAddressOf());

                auto drawCapsuleAtRect = [&](const std::wstring& pillText, const D2D1_RECT_F& pillRect, bool hoveredPill = false, bool withSpinner = false) -> D2D1_RECT_F {
                    const float spinReserve = withSpinner ? (18.0f * hudScale) : 0.0f;
                    const float pillW = pillRect.right - pillRect.left;
                    const float pillH = pillRect.bottom - pillRect.top;
                    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), pillRect, pillH * 0.5f, hudPal.isDark);
                    if (hoveredPill) {
                        FloatingGlassBar::drawButtonPill(
                            m_renderTarget.Get(), pillRect, pillH * 0.5f, true, false, false, false, 0.96f, hudPal.isDark);
                    }
                    if (withSpinner && m_d2dFactory && pillW >= 48.0f * hudScale) {
                        const float sr = 5.5f * hudScale;
                        const float scx = pillRect.left + 13.0f * hudScale;
                        const float scy = (pillRect.top + pillRect.bottom) * 0.5f;
                        const float sw = 1.65f * hudScale;
                        ComPtr<ID2D1SolidColorBrush> trackBr, arcBr;
                        m_renderTarget->CreateSolidColorBrush(
                            hudPal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.22f) : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.14f),
                            trackBr.GetAddressOf());
                        const auto accent = tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();
                        m_renderTarget->CreateSolidColorBrush(
                            D2D1::ColorF(accent.r, accent.g, accent.b, 0.98f), arcBr.GetAddressOf());
                        if (trackBr) {
                            m_renderTarget->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(scx, scy), sr, sr), trackBr.Get(), sw);
                        }
                        if (arcBr) {
                            constexpr float kPi = 3.14159265f;
                            const float a0 = m_busySpinAngle;
                            const float a1 = a0 + 1.45f * kPi;
                            ComPtr<ID2D1PathGeometry> arcGeo;
                            if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(arcGeo.GetAddressOf())) && arcGeo) {
                                ComPtr<ID2D1GeometrySink> sink;
                                if (SUCCEEDED(arcGeo->Open(sink.GetAddressOf())) && sink) {
                                    sink->BeginFigure(D2D1::Point2F(scx + sr * std::cos(a0), scy + sr * std::sin(a0)),
                                                      D2D1_FIGURE_BEGIN_HOLLOW);
                                    sink->AddArc(D2D1::ArcSegment(
                                        D2D1::Point2F(scx + sr * std::cos(a1), scy + sr * std::sin(a1)),
                                        D2D1::SizeF(sr, sr), 0.0f,
                                        D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_LARGE));
                                    sink->EndFigure(D2D1_FIGURE_END_OPEN);
                                    if (SUCCEEDED(sink->Close())) {
                                        m_renderTarget->DrawGeometry(arcGeo.Get(), arcBr.Get(), sw);
                                    }
                                }
                            }
                        }
                    }
                    if (hudTxtBr) {
                        const D2D1_RECT_F textRect = withSpinner
                            ? D2D1::RectF(pillRect.left + spinReserve + 4.0f * hudScale, pillRect.top, pillRect.right - 6.0f * hudScale, pillRect.bottom)
                            : pillRect;
                        m_renderTarget->DrawTextW(
                            pillText.c_str(), static_cast<UINT32>(pillText.size()),
                            m_uiCenterTextFormat.Get(), textRect, hudTxtBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                    return pillRect;
                };

                auto measureCapsuleSize = [&](const std::wstring& pillText, bool withSpinner = false) -> D2D1_SIZE_F {
                    const float textW = measureUiTextWidth(pillText, hudScale);
                    const float spinReserve = withSpinner ? (18.0f * hudScale) : 0.0f;
                    const float pillH = (std::min)(size.height - 4.0f, 26.0f * hudScale);
                    const float pillW = std::clamp(textW + 22.0f * hudScale + spinReserve, 44.0f * hudScale, (std::max)(44.0f * hudScale, size.width - 8.0f));
                    return D2D1::SizeF(pillW, pillH);
                };

                auto drawCapsulePill = [&](const std::wstring& pillText, float preferCenterY, bool hoveredPill = false, bool withSpinner = false) -> D2D1_RECT_F {
                    const D2D1_SIZE_F sz = measureCapsuleSize(pillText, withSpinner);
                    const float left = (size.width - sz.width) * 0.5f;
                    const float top = std::clamp(preferCenterY - sz.height * 0.5f, 4.0f, (std::max)(4.0f, size.height - sz.height - 4.0f));
                    return drawCapsuleAtRect(pillText, D2D1::RectF(left, top, left + sz.width, top + sz.height), hoveredPill, withSpinner);
                };

                if (ocrWaiting || translateWaiting) {
                    const bool isZh = tools3000::core::isUiLanguageChinese();
                    std::wstring stageOverride;
                    {
                        std::lock_guard<std::mutex> stLock(m_stageTextMutex);
                        stageOverride = translateWaiting ? m_translateStageText : m_ocrStageText;
                    }
                    const std::wstring waitText = !stageOverride.empty()
                        ? stageOverride
                        : (translateWaiting
                               ? std::wstring(tools3000::core::trWCstrFor(isZh, L"正在翻译...", L"Translating..."))
                               : std::wstring(tools3000::core::trWCstrFor(isZh, L"正在识别...", L"Recognizing...")));
                    const float topAnchor = (m_hoverAlpha > 0.05f && m_toolbarRect.bottom > m_toolbarRect.top)
                        ? (m_toolbarRect.bottom + 16.0f * hudScale)
                        : (size.height * 0.5f);
                    drawCapsulePill(waitText, topAnchor, false, /*withSpinner=*/true);
                    m_lastRenderedOcrBadge = true;
                }
                if (showPctBadge) {
                    const float bottomAnchor = size.height - 20.0f * hudScale;
                    drawCapsulePill(m_hudBadgeText, bottomAnchor);
                } else if (showHoverTranslateBar) {
                    const bool isZh = tools3000::core::isUiLanguageChinese();
                    const bool isRtl = tools3000::core::UiI18n::isEffectiveLanguageRtl();
                    const bool showingTrans = isShowingTranslation();
                    if (!m_ocrEngineGenQueried) {
                        m_cachedOcrEngineIsV6 =
                            (tools3000::ocr::DeepOcrEngine::instance().installedEngineGeneration() == "v6");
                        m_ocrEngineGenQueried = true;
                    }

                    PinContextMenuSnapshot langSnap{};
                    langSnap.isChinese = isZh;
                    langSnap.engineIsV6 = m_cachedOcrEngineIsV6;
                    langSnap.activeOcrScriptMode = effectiveOcrScriptMode();
                    langSnap.activeTranslateTargetLang = configuredTranslateTargetLang();

                    PinTranslateBarLayoutInput barIn{};
                    barIn.windowWidth = size.width;
                    barIn.windowHeight = size.height;
                    barIn.dpiScale = hudScale;
                    barIn.isRtl = isRtl;
                    barIn.isShowingTranslation = showingTrans;
                    barIn.sourceLangLabel = PinContextMenuBuilder::resolveOcrScriptShortLabel(langSnap) + L" \u25BE";
                    barIn.targetLangLabel = PinContextMenuBuilder::resolveTranslateTargetShortLabel(langSnap) + L" \u25BE";
                    barIn.toggleLabel = showingTrans
                        ? tools3000::core::trWCstrFor(isZh, L"原图", L"Original")
                        : tools3000::core::trWCstrFor(isZh, L"译图", L"Translated");
                    barIn.copyLabel = tools3000::core::trWCstrFor(isZh, L"复制", L"Copy");
                    barIn.retranslateLabel = tools3000::core::trWCstrFor(isZh, L"重译", L"Retry");
                    barIn.topToolbarRect = m_toolbarRect;

                    const PinTranslateBarLayout barLay = PinContextMenuLayoutEngine::computeTranslateBarLayout(
                        barIn,
                        [this, hudScale](const std::wstring& txt, float /*fontPx*/) {
                            return measureUiTextWidth(txt, hudScale);
                        });
                    m_translateBarLayout = barLay;

                    if (barLay.visible) {
                        const float barAlpha = std::clamp(m_hoverAlpha, 0.0f, 1.0f);
                        const float panelR = PinContextMenuMetrics::kTranslateBarCornerRadiusDip * hudScale;
                        const float btnR = PinContextMenuMetrics::kTranslateBarBtnRadiusDip * hudScale;
                        FloatingGlassBar::drawGlassPanel(
                            m_renderTarget.Get(), barLay.barRect, panelR, pal.isDark);

                        ComPtr<ID2D1SolidColorBrush> barTextBr, barMutedBr, barAccentTxtBr;
                        D2D1_COLOR_F priCol = pal.textPrimary;
                        priCol.a *= barAlpha;
                        D2D1_COLOR_F mutCol = pal.textMuted;
                        mutCol.a *= barAlpha;
                        D2D1_COLOR_F accCol = pal.accentText;
                        accCol.a *= barAlpha;
                        m_renderTarget->CreateSolidColorBrush(priCol, barTextBr.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(mutCol, barMutedBr.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(accCol, barAccentTxtBr.GetAddressOf());

                        auto drawSegBtn = [&](const D2D1_RECT_F& rc,
                                              const std::wstring& lbl,
                                              PinTranslateBarButton btnKind,
                                              bool activeAccent) {
                            if (rc.right <= rc.left || rc.bottom <= rc.top || lbl.empty()) return;
                            const bool hovered = (m_hoverTranslateBarBtn == btnKind);
                            if (hovered || activeAccent) {
                                FloatingGlassBar::drawButtonPill(
                                    m_renderTarget.Get(), rc, btnR,
                                    hovered, activeAccent, false, false, barAlpha, pal.isDark);
                            }
                            ID2D1Brush* txtBr = (activeAccent && barAccentTxtBr)
                                ? static_cast<ID2D1Brush*>(barAccentTxtBr.Get())
                                : static_cast<ID2D1Brush*>(barTextBr.Get());
                            if (txtBr) {
                                m_renderTarget->DrawTextW(
                                    lbl.c_str(), static_cast<UINT32>(lbl.size()),
                                    m_uiCenterTextFormat.Get(), rc, txtBr, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                            }
                        };

                        if (barLay.hasSourceBtn()) {
                            drawSegBtn(barLay.sourceBtnRect, barIn.sourceLangLabel, PinTranslateBarButton::SourceLang, false);
                        }
                        if (barLay.arrowRect.right > barLay.arrowRect.left && barMutedBr) {
                            const wchar_t* arrowGlyph = isRtl ? L"\u2190" : L"\u2192";
                            m_renderTarget->DrawTextW(
                                arrowGlyph, 1u,
                                m_uiCenterTextFormat.Get(), barLay.arrowRect, barMutedBr.Get(),
                                D2D1_DRAW_TEXT_OPTIONS_CLIP);
                        }
                        if (barLay.hasTargetBtn()) {
                            drawSegBtn(barLay.targetBtnRect, barIn.targetLangLabel, PinTranslateBarButton::TargetLang, false);
                        }
                        if (barLay.dividerX > 0.5f) {
                            FloatingGlassBar::drawSeparator(
                                m_renderTarget.Get(), barLay.dividerX,
                                barLay.barRect.top + 6.0f * hudScale,
                                barLay.barRect.bottom - 6.0f * hudScale,
                                barAlpha, pal.isDark);
                        }
                        if (barLay.hasToggleBtn()) {
                            drawSegBtn(barLay.toggleBtnRect, barIn.toggleLabel, PinTranslateBarButton::ToggleOriginal, !showingTrans);
                        }
                        if (barLay.hasCopyBtn()) {
                            drawSegBtn(barLay.copyBtnRect, barIn.copyLabel, PinTranslateBarButton::CopyTranslated, false);
                        }
                        if (barLay.hasRetranslateBtn()) {
                            drawSegBtn(barLay.retranslateBtnRect, barIn.retranslateLabel, PinTranslateBarButton::Retranslate, false);
                        }
                    } else {
                        m_hoverTranslateBarBtn = PinTranslateBarButton::None;
                    }
                    m_hoverTranslateStatus = false;
                } else if (showTransientTranslatedPill) {
                    const bool isZh = tools3000::core::isUiLanguageChinese();
                    std::wstring statusText;
                    if (m_hoverTranslateStatus) {
                        statusText = (size.width >= 200.0f * hudScale)
                            ? tools3000::core::trWCstrFor(isZh, L"译图 · 点击/Tab 切原图", L"Translated · Tab: Original")
                            : tools3000::core::trWCstrFor(isZh, L"译图 · 原图", L"Translated");
                    } else if (!m_translatedProviderShort.empty() && size.width >= 180.0f * hudScale) {
                        statusText = std::wstring(tools3000::core::trWCstrFor(isZh, L"译图", L"Translated")) +
                                     L" · " + m_translatedProviderShort;
                    } else {
                        statusText = (size.width >= 200.0f * hudScale)
                            ? tools3000::core::trWCstrFor(isZh, L"译图 · 点击/Tab 切原图", L"Translated · Tab: Original")
                            : tools3000::core::trWCstrFor(isZh, L"译图 · 原图", L"Translated");
                    }
                    const D2D1_SIZE_F pillSz = measureCapsuleSize(statusText, false);
                    const D2D1_RECT_F activeToolbar = (m_hoverAlpha > 0.05f) ? m_toolbarRect : D2D1::RectF(0, 0, 0, 0);
                    const auto placement = PinInputController::computeTranslateStatusPillPlacement(
                        size.width, size.height, pillSz.width, pillSz.height, hudScale,
                        /*isHoveringOrTransient=*/true, translatedTextRects, activeToolbar, m_btnGroupBadgeRect);

                    if (placement.slot != PinTranslatePillSlot::Hidden) {
                        m_btnTranslateStatusRect = drawCapsuleAtRect(statusText, placement.rect, m_hoverTranslateStatus, false);

                        // 悬停译图胶囊时，按安全空位轻浮展示完整多源翻译明细（绝不压文字或越界）
                        if (m_hoverTranslateStatus && !m_translatedProviderDetail.empty()) {
                            const D2D1_SIZE_F detailSz = measureCapsuleSize(m_translatedProviderDetail, false);
                            const float gap = 4.0f * hudScale;
                            const float dCenterX = (m_btnTranslateStatusRect.left + m_btnTranslateStatusRect.right) * 0.5f;
                            const float dLeft = std::clamp(
                                dCenterX - detailSz.width * 0.5f,
                                4.0f * hudScale,
                                (std::max)(4.0f * hudScale, size.width - detailSz.width - 4.0f * hudScale));
                            const float dTop = (placement.slot == PinTranslatePillSlot::TopLeft)
                                ? (m_btnTranslateStatusRect.bottom + gap)
                                : (m_btnTranslateStatusRect.top - gap - detailSz.height);
                            const D2D1_RECT_F detailRect = D2D1::RectF(dLeft, dTop, dLeft + detailSz.width, dTop + detailSz.height);
                            const bool inBounds = detailRect.top >= 4.0f && detailRect.bottom <= size.height - 4.0f;
                            if (inBounds &&
                                !PinInputController::doesRectOverlapAnyObstacle(detailRect, translatedTextRects, 2.0f * hudScale)) {
                                drawCapsuleAtRect(m_translatedProviderDetail, detailRect, false, false);
                            }
                        }
                    } else {
                        m_hoverTranslateStatus = false;
                    }
                }
            }
        }

        // ── 局部二次裁剪交互遮罩层（未选区半透明暗化 + 亮白 1.5px 边框 + 实时像素尺寸胶囊） ──
        if (m_cropMode && size.width >= 20.0f && size.height >= 20.0f) {
            const float cropScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd)
                                           : (m_dpiScale > 0.0f ? m_dpiScale : 1.0f);
            const bool isZh = tools3000::core::isUiLanguageChinese();
            const float cL = std::clamp(static_cast<float>((std::min)(m_cropClientRect.left, m_cropClientRect.right)), 0.0f, size.width);
            const float cR = std::clamp(static_cast<float>((std::max)(m_cropClientRect.left, m_cropClientRect.right)), 0.0f, size.width);
            const float cT = std::clamp(static_cast<float>((std::min)(m_cropClientRect.top, m_cropClientRect.bottom)), 0.0f, size.height);
            const float cB = std::clamp(static_cast<float>((std::max)(m_cropClientRect.top, m_cropClientRect.bottom)), 0.0f, size.height);
            const bool hasValidSel = (cR - cL >= 4.0f && cB - cT >= 4.0f);

            ComPtr<ID2D1SolidColorBrush> maskBr, whiteBr, cornerBr, dimBorderBr;
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(0.04f, 0.06f, 0.10f, hasValidSel ? 0.56f : 0.30f), maskBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f), whiteBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.23f, 0.51f, 0.96f, 0.96f), cornerBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.45f), dimBorderBr.GetAddressOf());

            if (hasValidSel && maskBr) {
                // 4 条未选区遮罩带，选区内部 100% 透亮原图
                if (cT > 0.0f) m_renderTarget->FillRectangle(D2D1::RectF(0.0f, 0.0f, size.width, cT), maskBr.Get());
                if (cB < size.height) m_renderTarget->FillRectangle(D2D1::RectF(0.0f, cB, size.width, size.height), maskBr.Get());
                if (cL > 0.0f) m_renderTarget->FillRectangle(D2D1::RectF(0.0f, cT, cL, cB), maskBr.Get());
                if (cR < size.width) m_renderTarget->FillRectangle(D2D1::RectF(cR, cT, size.width, cB), maskBr.Get());

                const D2D1_RECT_F selRc = D2D1::RectF(cL, cT, cR, cB);
                if (dimBorderBr) {
                    m_renderTarget->DrawRectangle(
                        D2D1::RectF(cL - 1.0f, cT - 1.0f, cR + 1.0f, cB + 1.0f),
                        dimBorderBr.Get(), 1.0f * cropScale);
                }
                if (whiteBr) {
                    m_renderTarget->DrawRectangle(selRc, whiteBr.Get(), 1.5f * cropScale);
                    // 4 角精密 L 形角标
                    const float tick = (std::min)({10.0f * cropScale, (cR - cL) * 0.35f, (cB - cT) * 0.35f});
                    const float tw = 2.6f * cropScale;
                    ID2D1Brush* tkBr = cornerBr ? static_cast<ID2D1Brush*>(cornerBr.Get())
                                                : static_cast<ID2D1Brush*>(whiteBr.Get());
                    m_renderTarget->DrawLine(D2D1::Point2F(cL, cT), D2D1::Point2F(cL + tick, cT), tkBr, tw);
                    m_renderTarget->DrawLine(D2D1::Point2F(cL, cT), D2D1::Point2F(cL, cT + tick), tkBr, tw);
                    m_renderTarget->DrawLine(D2D1::Point2F(cR, cT), D2D1::Point2F(cR - tick, cT), tkBr, tw);
                    m_renderTarget->DrawLine(D2D1::Point2F(cR, cT), D2D1::Point2F(cR, cT + tick), tkBr, tw);
                    m_renderTarget->DrawLine(D2D1::Point2F(cL, cB), D2D1::Point2F(cL + tick, cB), tkBr, tw);
                    m_renderTarget->DrawLine(D2D1::Point2F(cL, cB), D2D1::Point2F(cL, cB - tick), tkBr, tw);
                    m_renderTarget->DrawLine(D2D1::Point2F(cR, cB), D2D1::Point2F(cR - tick, cB), tkBr, tw);
                    m_renderTarget->DrawLine(D2D1::Point2F(cR, cB), D2D1::Point2F(cR, cB - tick), tkBr, tw);
                }

                // 实时像素尺寸胶囊 (W x H)
                const cv::Rect imgCrop = clientCropRectToImageRect();
                if (imgCrop.width > 0 && imgCrop.height > 0 && ensureTextResources(cropScale) && m_uiCenterTextFormat) {
                    const std::wstring dimTxt = std::format(L"{} \x00D7 {}", imgCrop.width, imgCrop.height);
                    const float txtW = measureUiTextWidth(dimTxt, cropScale);
                    const float pillW = std::clamp(txtW + 18.0f * cropScale, 56.0f * cropScale, (std::max)(56.0f * cropScale, size.width - 8.0f));
                    const float pillH = 22.0f * cropScale;
                    const float pillX = std::clamp(cL, 4.0f, (std::max)(4.0f, size.width - pillW - 4.0f));
                    const float preferAboveY = cT - pillH - 6.0f * cropScale;
                    const float pillY = (preferAboveY >= 4.0f)
                        ? preferAboveY
                        : std::clamp(cT + 6.0f * cropScale, 4.0f, (std::max)(4.0f, size.height - pillH - 4.0f));
                    const D2D1_RECT_F pillRc = D2D1::RectF(pillX, pillY, pillX + pillW, pillY + pillH);
                    const auto hudPal = FloatingGlassBar::resolveHudPalette();
                    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), pillRc, pillH * 0.5f, hudPal.isDark);
                    ComPtr<ID2D1SolidColorBrush> txtBr;
                    m_renderTarget->CreateSolidColorBrush(hudPal.textPrimary, txtBr.GetAddressOf());
                    if (txtBr) {
                        m_renderTarget->DrawTextW(
                            dimTxt.c_str(), static_cast<UINT32>(dimTxt.size()),
                            m_uiCenterTextFormat.Get(), pillRc, txtBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }
            } else if (maskBr) {
                m_renderTarget->FillRectangle(D2D1::RectF(0.0f, 0.0f, size.width, size.height), maskBr.Get());
                if (ensureTextResources(cropScale) && m_uiCenterTextFormat && size.width >= 100.0f) {
                    const std::wstring hint = tools3000::core::trWCstrFor(
                        isZh,
                        L"拖拽框选裁剪区 · Enter 确认 · Esc 取消",
                        L"Drag to crop · Enter confirm · Esc cancel");
                    const float txtW = measureUiTextWidth(hint, cropScale);
                    const float pillW = std::clamp(txtW + 22.0f * cropScale, 80.0f * cropScale, (std::max)(80.0f * cropScale, size.width - 12.0f));
                    const float pillH = (std::min)(size.height - 8.0f, 26.0f * cropScale);
                    const float pillX = (size.width - pillW) * 0.5f;
                    const float pillY = (std::min)(10.0f * cropScale, (std::max)(4.0f, (size.height - pillH) * 0.5f));
                    const D2D1_RECT_F pillRc = D2D1::RectF(pillX, pillY, pillX + pillW, pillY + pillH);
                    const auto hudPal = FloatingGlassBar::resolveHudPalette();
                    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), pillRc, pillH * 0.5f, hudPal.isDark);
                    ComPtr<ID2D1SolidColorBrush> txtBr;
                    m_renderTarget->CreateSolidColorBrush(hudPal.textPrimary, txtBr.GetAddressOf());
                    if (txtBr) {
                        m_renderTarget->DrawTextW(
                            hint.c_str(), static_cast<UINT32>(hint.size()),
                            m_uiCenterTextFormat.Get(), pillRc, txtBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }
            }
        }

        // ── 动图 GIF 播放/暂停左上角 0.8s 微晶状态徽标 ────────────────────────────────
        if (!m_gifPauseBadgeText.empty() && nowHudTick < m_gifPauseBadgeUntilTick &&
            size.width >= 60.0f && size.height >= 30.0f) {
            const float bScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd)
                                        : (m_dpiScale > 0.0f ? m_dpiScale : 1.0f);
            if (ensureTextResources(bScale) && m_uiLeadTextFormat) {
                const auto hudPal = FloatingGlassBar::resolveHudPalette();
                const float txtW = measureUiTextWidth(m_gifPauseBadgeText, bScale);
                const float iconSz = 14.0f * bScale;
                const float pillH = (std::min)(size.height - 8.0f, 26.0f * bScale);
                const float pillW = std::clamp(
                    10.0f * bScale + iconSz + 6.0f * bScale + txtW + 10.0f * bScale,
                    56.0f * bScale, (std::max)(56.0f * bScale, size.width - 12.0f));
                const D2D1_RECT_F pillRc = D2D1::RectF(
                    8.0f * bScale, 8.0f * bScale, 8.0f * bScale + pillW, 8.0f * bScale + pillH);
                FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), pillRc, pillH * 0.5f, hudPal.isDark);
                ComPtr<ID2D1SolidColorBrush> txtBr;
                m_renderTarget->CreateSolidColorBrush(hudPal.textPrimary, txtBr.GetAddressOf());
                if (txtBr) {
                    const float icTop = (pillRc.top + pillRc.bottom - iconSz) * 0.5f;
                    const D2D1_RECT_F icRc = D2D1::RectF(
                        pillRc.left + 8.0f * bScale, icTop,
                        pillRc.left + 8.0f * bScale + iconSz, icTop + iconSz);
                    CaptureVectorIcons::renderIcon(
                        m_renderTarget.Get(), m_d2dFactory.Get(),
                        m_gifPlaying ? CaptureIconId::ActionRecordStart : CaptureIconId::ActionRecordPause,
                        icRc, txtBr.Get(), bScale * 0.85f);
                    const D2D1_RECT_F txtRc = D2D1::RectF(
                        icRc.right + 5.0f * bScale, pillRc.top, pillRc.right - 6.0f * bScale, pillRc.bottom);
                    m_renderTarget->DrawTextW(
                        m_gifPauseBadgeText.c_str(), static_cast<UINT32>(m_gifPauseBadgeText.size()),
                        m_uiLeadTextFormat.Get(), txtRc, txtBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
        }

        // ── 贴图内直接取色 1.6s 淡出微晶色块 Toast（顶部居中：14px 实心圆角色块 + 等宽色值 + 已复制徽标） ──
        if (!m_colorToastText.empty() && nowHudTick < m_colorToastUntilTick &&
            size.width >= 80.0f && size.height >= 36.0f) {
            const float tScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd)
                                        : (m_dpiScale > 0.0f ? m_dpiScale : 1.0f);
            const uint64_t remainingMs = m_colorToastUntilTick - nowHudTick;
            const float rawFade = (remainingMs >= 400ULL) ? 1.0f : (static_cast<float>(remainingMs) / 400.0f);
            const float toastAlpha = std::clamp(rawFade * rawFade * (3.0f - 2.0f * rawFade), 0.0f, 1.0f);
            if (toastAlpha > 0.02f && ensureTextResources(tScale) && m_dwriteFactory) {
                const bool isZh = tools3000::core::isUiLanguageChinese();
                const std::wstring copiedBadge = tools3000::core::trWCstrFor(isZh, L"已复制", L"Color Copied");
                const wchar_t* monoFont = tools3000::core::resolveInstalledMonoFontFamily(m_dwriteFactory.Get());
                ComPtr<IDWriteTextFormat> monoFmt;
                const float monoPx = (std::max)(12.0f, 12.2f * tScale);
                if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
                        monoFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                        monoPx, L"en-US", monoFmt.GetAddressOf())) && monoFmt) {
                    monoFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                    monoFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    monoFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                }

                float codeW = measureUiTextWidth(m_colorToastText, tScale);
                if (monoFmt) {
                    ComPtr<IDWriteTextLayout> codeLayout;
                    if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                            m_colorToastText.c_str(), static_cast<UINT32>(m_colorToastText.size()),
                            monoFmt.Get(), 2000.0f, 64.0f, codeLayout.GetAddressOf())) && codeLayout) {
                        DWRITE_TEXT_METRICS tm{};
                        if (SUCCEEDED(codeLayout->GetMetrics(&tm))) {
                            codeW = std::ceil(tm.widthIncludingTrailingWhitespace);
                        }
                    }
                }
                const float badgeTxtW = measureUiTextWidth(copiedBadge, tScale);
                const float swatchSz = 14.0f * tScale;
                const float padX = 10.0f * tScale;
                const float gap = 7.0f * tScale;
                const float badgePadX = 6.0f * tScale;
                const float badgeW = badgeTxtW + badgePadX * 2.0f;
                const bool showBadge = (size.width >= padX * 2.0f + swatchSz + gap + codeW + gap + badgeW + 16.0f * tScale);

                const float totalW = padX * 2.0f + swatchSz + gap + codeW + (showBadge ? (gap + badgeW) : 0.0f);
                const float pillW = (std::min)(totalW, (std::max)(68.0f * tScale, size.width - 12.0f));
                const float pillH = (std::min)(size.height - 8.0f, 30.0f * tScale);
                const float pillX = (size.width - pillW) * 0.5f;
                const float pillY = std::clamp(10.0f * tScale, 4.0f, (std::max)(4.0f, size.height - pillH - 4.0f));
                const D2D1_RECT_F pillRc = D2D1::RectF(pillX, pillY, pillX + pillW, pillY + pillH);

                // 深色微晶底舱（带平滑淡出透明度）
                ComPtr<ID2D1SolidColorBrush> bgBr, borderBr, swatchBr, swatchRingBr, codeBr, badgeBgBr, badgeTxtBr;
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(0.07f, 0.09f, 0.14f, 0.90f * toastAlpha), bgBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.18f * toastAlpha), borderBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(m_colorToastSwatch.r, m_colorToastSwatch.g, m_colorToastSwatch.b, toastAlpha),
                    swatchBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.55f * toastAlpha), swatchRingBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(0.97f, 0.98f, 1.0f, 0.98f * toastAlpha), codeBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(0.06f, 0.73f, 0.51f, 0.24f * toastAlpha), badgeBgBr.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(0.43f, 0.91f, 0.72f, 0.98f * toastAlpha), badgeTxtBr.GetAddressOf());

                const D2D1_ROUNDED_RECT pillRr = D2D1::RoundedRect(pillRc, pillH * 0.5f, pillH * 0.5f);
                if (bgBr) m_renderTarget->FillRoundedRectangle(pillRr, bgBr.Get());
                if (borderBr) m_renderTarget->DrawRoundedRectangle(pillRr, borderBr.Get(), 1.0f * tScale);

                const float swLeft = pillRc.left + padX;
                const float swTop = (pillRc.top + pillRc.bottom - swatchSz) * 0.5f;
                const D2D1_ROUNDED_RECT swRr = D2D1::RoundedRect(
                    D2D1::RectF(swLeft, swTop, swLeft + swatchSz, swTop + swatchSz),
                    3.5f * tScale, 3.5f * tScale);
                if (swatchBr) m_renderTarget->FillRoundedRectangle(swRr, swatchBr.Get());
                if (swatchRingBr) m_renderTarget->DrawRoundedRectangle(swRr, swatchRingBr.Get(), 1.0f * tScale);

                const float codeLeft = swLeft + swatchSz + gap;
                const float codeRight = showBadge ? (pillRc.right - padX - badgeW - gap) : (pillRc.right - padX);
                if (codeBr && codeRight > codeLeft + 4.0f) {
                    IDWriteTextFormat* useFmt = monoFmt ? monoFmt.Get() : m_uiLeadTextFormat.Get();
                    if (useFmt) {
                        m_renderTarget->DrawTextW(
                            m_colorToastText.c_str(), static_cast<UINT32>(m_colorToastText.size()),
                            useFmt, D2D1::RectF(codeLeft, pillRc.top, codeRight, pillRc.bottom),
                            codeBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }

                if (showBadge && m_uiCenterTextFormat) {
                    const float bH = (std::min)(pillH - 8.0f * tScale, 19.0f * tScale);
                    const float bTop = (pillRc.top + pillRc.bottom - bH) * 0.5f;
                    const D2D1_RECT_F badgeRc = D2D1::RectF(
                        pillRc.right - padX - badgeW, bTop, pillRc.right - padX, bTop + bH);
                    if (badgeBgBr) {
                        m_renderTarget->FillRoundedRectangle(
                            D2D1::RoundedRect(badgeRc, bH * 0.5f, bH * 0.5f), badgeBgBr.Get());
                    }
                    if (badgeTxtBr) {
                        m_renderTarget->DrawTextW(
                            copiedBadge.c_str(), static_cast<UINT32>(copiedBadge.size()),
                            m_uiCenterTextFormat.Get(), badgeRc, badgeTxtBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }
            }
        }
    }

    const HRESULT hrEnd = m_renderTarget->EndDraw();
    if (hrEnd == D2DERR_RECREATE_TARGET ||
        hrEnd == DXGI_ERROR_DEVICE_REMOVED ||
        hrEnd == DXGI_ERROR_DEVICE_RESET) {
        resetRenderTargets();
        m_bitmap.Reset();
        m_foldPreviewBitmap.Reset();
        m_bitmapTiles.clear();
        if (m_hwnd && IsWindow(m_hwnd)) {
            InvalidateRect(m_hwnd, nullptr, FALSE);
        }
    } else if (SUCCEEDED(hrEnd) && m_usePerPixelAlpha && m_layeredBits) {
        if (!m_folded && !m_clickThrough) {
            applyTransparentHitTestAlphaFloor(
                static_cast<uint32_t*>(m_layeredBits),
                static_cast<size_t>(m_layeredWidth) * static_cast<size_t>(m_layeredHeight));
        }
        m_layeredSurfaceReady = true;
        presentLayeredSurface();
    }

    RECT currentWinRc{};
    const bool hasVisibleWinRc = (m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd) && GetWindowRect(m_hwnd, &currentWinRc));

    if (wantBorderChrome && hasVisibleWinRc) {
        if (m_usePerPixelAlpha) {
            // 透明 PNG 贴图绝不在透明像素背后投影实心矩形灰底，悬停/聚焦仅保留轻盈边界线
            borderChromeReq.shadowIntensity = 0.0f;
            borderChromeReq.shadowRadiusPx = 0.0f;
        }
        borderChromeReq.ownerHwnd = m_hwnd;
        borderChromeReq.pinScreenRect = currentWinRc;
        PinBorderChromeWindow::instance().setLowestPinAnchor(PinWindow::findLowestVisiblePinHwnd());
        PinBorderChromeWindow::instance().showOrUpdate(borderChromeReq);
    } else if (m_hwnd) {
        PinBorderChromeWindow::instance().hideIfOwnedBy(m_hwnd);
    }

    const bool notePopupOwned = (m_hwnd && PinNotePopup::instance().isOwnedBy(m_hwnd));
    if (externalBarReq.kind != PinFloatingBarKind::Hidden && hasVisibleWinRc && !notePopupOwned) {
        externalBarReq.ownerHwnd = m_hwnd;
        externalBarReq.pinScreenRect = currentWinRc;
        externalBarReq.dpiScale = tools3000::core::WinUtils::getUiScale(m_hwnd);
        std::weak_ptr<PinWindow> weakSelf;
        try {
            weakSelf = weak_from_this();
        } catch (const std::bad_weak_ptr&) {
        }
        externalBarReq.onCommand = [weakSelf](int cmdId, bool shiftHeld, POINT anchorScreenPt) {
            if (auto p = weakSelf.lock(); p && p->isAlive()) {
                const bool collapseAfter = p->m_clickToolbarPinned &&
                                           PinWindow::shouldCollapseClickToolbarAfterButton(cmdId);
                if (collapseAfter) {
                    p->dismissClickToolbar(/*triggerRender=*/false);
                }
                if (cmdId == kPinBtnGroupBadge) {
                    p->showGroupPopupMenu(anchorScreenPt);
                } else {
                    p->executeInteractiveButton(cmdId, 0, 0, shiftHeld);
                }
            }
        };
        externalBarReq.onDragStart = [weakSelf](int cmdId) {
            if (auto p = weakSelf.lock(); p && p->isAlive()) {
                if (cmdId == kPinBtnDragOut) {
                    p->startDragOutFile();
                }
            }
        };
        externalBarReq.onHoverEnter = [weakSelf]() {
            if (auto p = weakSelf.lock(); p && p->isAlive()) {
                p->onExternalFloatingBarHoverEnter();
            }
        };
        externalBarReq.onHoverLeave = [weakSelf]() {
            if (auto p = weakSelf.lock(); p && p->isAlive()) {
                p->onExternalFloatingBarHoverLeave();
            }
        };
        externalBarReq.onOwnershipLost = [weakSelf]() {
            if (auto p = weakSelf.lock(); p && p->isAlive()) {
                p->onExternalFloatingBarOwnershipLost();
            }
        };
        externalBarReq.shouldPauseAutoHide = []() noexcept {
            return PinContextMenu::instance().isOpen() ||
                   PinGroupBarOverlay::instance().isTransientInteractionActive();
        };
        PinFloatingBarWindow::instance().showOrUpdate(externalBarReq);
    } else if (m_hwnd) {
        PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
    }

    // 贴图正下方独立微晶备注字幕胶囊（零遮挡图像、不撑胖顶部工具栏、点击原地编辑、截屏自动隐身）
    if (m_hwnd && hasVisibleWinRc && !m_folded && !m_noteUtf8.empty() && !notePopupOwned && !m_cropMode) {
        PinNoteCaptionRequest capReq{};
        capReq.ownerHwnd = m_hwnd;
        capReq.pinScreenRect = currentWinRc;
        capReq.noteUtf8 = m_noteUtf8;
        capReq.dpiScale = tools3000::core::WinUtils::getUiScale(m_hwnd);
        capReq.isDarkTheme = pal.isDark;
        if (PinFloatingBarWindow::instance().isVisibleFor(m_hwnd)) {
            capReq.hasFloatingBarAvoid = true;
            capReq.floatingBarScreenRect = PinFloatingBarWindow::instance().panelScreenRect();
        }
        std::weak_ptr<PinWindow> capWeakSelf;
        try {
            capWeakSelf = weak_from_this();
        } catch (const std::bad_weak_ptr&) {
        }
        capReq.onClickEdit = [capWeakSelf]() {
            if (auto p = capWeakSelf.lock(); p && p->isAlive()) {
                p->openNoteEditor();
            }
        };
        PinNoteCaptionWindow::instance().showOrUpdate(capReq);
    } else if (m_hwnd) {
        PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
    }
}

std::vector<D2D1_RECT_F> PinWindow::collectTranslatedTextWindowRects(float scaleX, float scaleY) const {
    std::vector<D2D1_RECT_F> out;
    if (m_translatedParagraphs.empty() || scaleX <= 0.0f || scaleY <= 0.0f) {
        return out;
    }
    out.reserve(m_translatedParagraphs.size() * 2);
    auto pushScaled = [&](const cv::Rect& rc) {
        if (rc.width <= 0 || rc.height <= 0) return;
        out.push_back(D2D1::RectF(
            static_cast<float>(rc.x) * scaleX,
            static_cast<float>(rc.y) * scaleY,
            static_cast<float>(rc.x + rc.width) * scaleX,
            static_cast<float>(rc.y + rc.height) * scaleY));
    };
    for (const auto& para : m_translatedParagraphs) {
        if (para.renderedRect.width > 0 && para.renderedRect.height > 0) {
            pushScaled(para.renderedRect);
        } else if (para.unionRect.width > 0 && para.unionRect.height > 0) {
            pushScaled(para.unionRect);
        }
    }
    return out;
}

} // namespace tools3000::capture
