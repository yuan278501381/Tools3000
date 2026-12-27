#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTURERENDERER_H
#define TOOLS3000_CAPTURE_CAPTURERENDERER_H

#include "capture/CaptureState.h"
#include "capture/CaptureDisplayPalette.h"
#include "capture/CaptureMultiMonitorPolicy.h"
#include "capture/FloatingGlassBar.h"
#include <windows.h>
#include <d2d1.h>
#include <d2d1_1.h>
#include <d3d11.h>
#include <dcomp.h>
#include <dxgi1_2.h>
#include <dxgi1_3.h>
#include <dwrite.h>
#include <wrl/client.h>
#include <unordered_map>
#include <string>
#include <utility>
#include <vector>

namespace tools3000::capture {

class CaptureRenderer {
public:
    static constexpr UINT kLayeredPresentMsg = WM_APP + 0x35;
    static constexpr UINT_PTR kFramePacingTimerId = 0x5CE9;

    bool initialize(
        HWND hwnd,
        CaptureState& state,
        bool useLayeredPerPixelAlpha = false,
        bool useTransparentComposition = false);
    bool initializeViewports(
        HWND primaryHwnd,
        const std::vector<std::pair<HWND, CaptureMonitorViewportSpec>>& viewports,
        const CaptureMultiMonitorPlan& plan,
        CaptureState& state,
        bool useLayeredPerPixelAlpha = false,
        bool useTransparentComposition = false);
    void shutdown();
    /// Release HWND/render-target resources while retaining thread-safe,
    /// device-independent factories for the next capture.
    void releaseWindowResources();
    bool updateDpiScale(float scale);
    void applyThemeColors();
    void invalidateDisplayPalette() {
        m_displayPalette.invalidate();
        m_themeColorsInitialized = false;
        invalidateToolbarDragSceneCache();
        markAllViewportsDirty();
        invalidate(true);
    }
    bool isLayeredPerPixelAlpha() const noexcept { return m_useLayeredDcTarget; }
    bool isTransparentComposition() const noexcept { return m_transparentComposition; }
    bool isTransparentOverlay() const noexcept { return m_useLayeredDcTarget || m_transparentComposition; }
    bool isSoftwareAdapter() const noexcept { return m_isSoftwareAdapter; }
    void invalidateToolbarDragSceneCache() noexcept;
    void clearLayeredPresentPosted() noexcept { m_layeredPresentPosted = false; }
    bool isMultiViewportActive() const noexcept { return m_viewports.size() > 1; }
    bool isUsingDirectComposition() const noexcept { return m_dcompDevice != nullptr && (!m_viewports.empty() || m_singleDcompTarget != nullptr); }
    void setRendererPreference(CaptureOverlayRendererPreference pref) noexcept { m_rendererPreference = pref; }
    CaptureOverlayRendererPreference rendererPreference() const noexcept { return m_rendererPreference; }
    const std::string& activeBackendName() const noexcept { return m_activeBackendName; }
    D2D1_SIZE_F logicalCanvasSize() const noexcept;
    void setDisplayRefreshHz(uint32_t hz) noexcept;
    void markAllViewportsDirty() noexcept;
    void flushPendingPacedRender(CaptureState& state);

    /// 纯静态几何算法：计算非模态贴图编辑分层透明窗本帧可见内容包围盒与需要提交的脏矩形（可供单元测试直接验证）
    static RECT computeLayeredDirtyRect(
        const CaptureState& state,
        int surfaceW,
        int surfaceH,
        const RECT& prevDirtyRect,
        bool hasPrevDirty,
        const D2D1_RECT_F* toastRect = nullptr,
        RECT* outCurrentBounds = nullptr) noexcept;
    
    void render(CaptureState& state, HWND onlyViewportHwnd = nullptr);
    void invalidate(bool urgent = true);
    bool needsRender() const { return m_needsRender; }
    void clearNeedsRender() { m_needsRender = false; }
    bool updateScreenBitmap(const cv::Mat& image);
    /// 供非模态透明编辑浮层在窗口显现前抓取指定物理屏幕区域的轻磨砂毛玻璃背板（不触碰 m_screenBitmap）
    void updateBlurredBackdropForScreenRect(const RECT& screenRect);
    
    void markMarkupDirty() {
        endElementDragSprite();
        ++m_markupRevision;
        invalidateToolbarDragSceneCache();
        m_markupCacheDirty = true;
        m_needsRender = true;
    }
    void updateHistoryBitmap(CaptureState& state);

    /// 启动前景图元 GPU 硬件直通拖拽精灵（120FPS 零重绘平移快路径）
    bool beginElementDragSprite(CaptureState& state, uint32_t elementId);
    void updateElementDragSpriteOffset(float dxDoc, float dyDoc) noexcept;
    void endElementDragSprite() noexcept;
    bool isElementDragSpriteActive(uint32_t elementId = 0) const noexcept;

public:
    ID2D1RenderTarget* getRenderTarget() const { return m_renderTarget.Get(); }
private:
    bool createRenderResources(CaptureState& state);
    bool ensureLayeredSurface(int width, int height) noexcept;
    void releaseLayeredSurface() noexcept;
    bool beginLayeredFrame(CaptureState& state) noexcept;
    HRESULT commitLayeredFrame(const CaptureState& state) noexcept;
    void syncTransparentHitRegion(const CaptureState& state) noexcept;
    HRESULT endAndPresentFrame(const CaptureState& state) noexcept;
    ID2D1BitmapBrush* ensureCheckerboardBrush(bool darkTheme);
    void drawModelessPinBackdrop(const D2D1_RECT_F& selRect, CaptureState& state);
    bool createTextFormatsForScale(float scale);

    void drawCollage(CaptureState& state);
    void drawDimOverlay(const D2D1_RECT_F& selectionRect, CaptureState& state);
    ID2D1SolidColorBrush* selectionBorderBrush(const CaptureState& state, float opacity);
    void drawSelection(const D2D1_RECT_F& rect, CaptureState& state);
    void drawSizeInfo(const D2D1_RECT_F& rect, CaptureState& state);
    void drawSizeMenu(const D2D1_RECT_F& hudRect, CaptureState& state);
    void drawAspectRatioPopup(CaptureState& state);
    void drawToolbar(const D2D1_RECT_F& selectionRect, CaptureState& state);
    void drawSubmenu(CaptureState& state);
    void drawSliderPopup(CaptureState& state);
    void drawDropdownMenu(CaptureState& state);
    void drawStylePopover(CaptureState& state);
    void drawBeautyShellPreview(const D2D1_RECT_F& rect, CaptureState& state);
    void drawGlassPanel(const D2D1_RECT_F& rect, float radius, bool seeThrough);
    void drawMarkupPreview(const D2D1_RECT_F& selectionRect, CaptureState& state);
    void drawActiveMarkupPreview(const D2D1_RECT_F& selectionRect, CaptureState& state);
    void drawDynamicMagnifier(CaptureState& state);
    void drawSelectionLoupe(float cx, float cy, CaptureState& state);
    void drawRecordModeDock(CaptureState& state);
    void drawFirstRunGuide(CaptureState& state);
    void drawSmartAlignmentGuides(const D2D1_RECT_F& selRect, CaptureState& state);
    void drawQrChip(const D2D1_RECT_F& selRect, CaptureState& state);
    void drawQrResultPopup(const D2D1_RECT_F& selRect, CaptureState& state);
    void drawCrosshair(float x, float y, CaptureState* pState = nullptr);
    void drawVectorButtonIcon(const ToolbarButton& button, const D2D1_RECT_F& rect, ID2D1Brush* brush, float scale);
    void drawFloatingToast(const CaptureState& state);
    void updateShortcutHintAvoidance(const CaptureState& state);
    void drawCornerRadiusHandleVisual(const D2D1_RECT_F& boxRect, float actualRadiusPx, float displayRadiusValue, float uiScale, bool isDragging, POINT dragStartPos, POINT currentCursor, float minDimension, int cornerIndex = -1);

    struct BitmapTile {
        int xOffset = 0;
        int yOffset = 0;
        int width = 0;
        int height = 0;
        Microsoft::WRL::ComPtr<ID2D1Bitmap> bitmap;
    };

    struct MonitorViewportSurface {
        HWND hwnd = nullptr;
        CaptureMonitorViewportSpec spec{};
        Microsoft::WRL::ComPtr<IDXGISwapChain1> swapChain;
        Microsoft::WRL::ComPtr<IDCompositionTarget> dcompTarget;
        Microsoft::WRL::ComPtr<IDCompositionVisual> dcompVisual;
        DXGI_SWAP_EFFECT swapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
        DXGI_ALPHA_MODE alphaMode = DXGI_ALPHA_MODE_IGNORE;
        bool dcompVisualAttached = false;
        HANDLE frameLatencyWaitableObject = nullptr;
        Microsoft::WRL::ComPtr<ID2D1Bitmap1> targetBitmap;
        Microsoft::WRL::ComPtr<ID2D1Bitmap> screenBitmap;
        Microsoft::WRL::ComPtr<ID2D1Bitmap1> dimmedScreenBitmap;
        Microsoft::WRL::ComPtr<ID2D1Bitmap1> toolbarDragSceneCache;
        multi_monitor_policy::ToolbarDragSceneCacheKey toolbarDragSceneCacheKey{};
        std::vector<BitmapTile> screenTiles;
        int screenTilesW = 0;
        int screenTilesH = 0;
        bool hasPresentedOnce = false;
        bool dirty = true;
    };

    bool hasScreenContent() const noexcept {
        if (m_screenBitmap != nullptr || !m_screenTiles.empty()) return true;
        for (const auto& vp : m_viewports) {
            if (vp.screenBitmap != nullptr || !vp.screenTiles.empty()) return true;
        }
        return false;
    }
    bool hasHistoryContent() const noexcept { return m_historyBitmap != nullptr || !m_historyTiles.empty(); }
    void createSharedHotBrushes();
    void releaseViewportSurfaces() noexcept;
    bool createMultiViewportTargets(
        const std::vector<std::pair<HWND, CaptureMonitorViewportSpec>>& viewports,
        CaptureState& state);
    bool uploadMultiViewportBitmaps(const cv::Mat& bgra, D2D1_ALPHA_MODE alphaMode);
    bool bakeViewportDimmedBitmap(MonitorViewportSurface& vp);
    void ensureLoupeGridBitmap(float scale);
    void renderSelectedStaticSceneLayer(
        const D2D1_RECT_F& selRect,
        CaptureState& state,
        const MonitorViewportSurface* activeVp);
    bool ensureViewportToolbarDragSceneCache(CaptureState& state, MonitorViewportSurface& vp);
    bool ensureSingleTargetToolbarDragSceneCache(CaptureState& state);
    void renderLogicalScene(CaptureState& state, const MonitorViewportSurface* activeVp);
    void renderAllDirtyViewports(CaptureState& state, HWND onlyViewportHwnd);
    void drawViewportScreenBase(const MonitorViewportSurface* vp, bool dimmed);
    void drawScreenSubRegion(
        const D2D1_RECT_F& dstLogical,
        const D2D1_RECT_F& srcLogical,
        D2D1_BITMAP_INTERPOLATION_MODE interp,
        bool highQualityCubic = false);
    CaptureFrameVisualBounds collectFrameVisualBounds(const CaptureState& state) const;
    HRESULT presentViewportSwapChain(
        MonitorViewportSurface& vp,
        const CaptureViewportDirtyPlan& dirtyPlan) noexcept;
    void drawDebugDirtyRectsOverlay(
        const CaptureViewportDirtyPlan& dirtyPlan,
        int viewportW,
        int viewportH) noexcept;
    void resolveMonitorBoundsInCanvas(float canvasX, float canvasY, D2D1_SIZE_F surfaceSize,
                                      D2D1_RECT_F& outMonitorRect, D2D1_RECT_F& outWorkRect) const;
    bool rebuildBitmapTiles(const cv::Mat& bgra, D2D1_ALPHA_MODE alphaMode,
                            std::vector<BitmapTile>& tiles, int& outW, int& outH);
    void rebuildBlurredBackdropBitmap(const cv::Mat& bgra);
    void drawTiledRegion(const std::vector<BitmapTile>& tiles, int totalW, int totalH,
                         const D2D1_RECT_F& dstRect, const D2D1_RECT_F& srcRect,
                         D2D1_BITMAP_INTERPOLATION_MODE interp, bool highQualityCubic = false);
    void updateLongCanvasLayout(CaptureState& state);
    void renderLongImageStudio(CaptureState& state);
    void drawLongCanvasTopHeader(const D2D1_RECT_F& docSelRect, CaptureState& state);
    void drawHistoryRecallBar(CaptureState& state);
    void drawLongCanvasMinimap(const D2D1_RECT_F& docSelRect, CaptureState& state);

    public:
    /// 计算像素取色放大镜（Selection Loupe）在当前画布上的精确外接矩形（供 HUD 联动避让与单元测试复用）
    static D2D1_RECT_F computeSelectionLoupeRect(float cx, float cy, D2D1_SIZE_F surfaceSize, float scale);
    /// 高精度 DirectWrite 文本度量助手 (基于 IDWriteTextLayout 严格度量，消除排版跑动与重叠)
    D2D1_SIZE_F measureText(const std::wstring& text, IDWriteTextFormat* format = nullptr, float maxWidth = 2048.0f, float maxHeight = 256.0f) const;
    bool sampleScreenColor(int x, int y, int& r, int& g, int& b, CaptureState& state) const;
    /// 高精度 Direct2D 文字描边渲染助手 (先绘制外扩描边轮廓，再绘制内芯文字，确保极端背景下字字清晰分明)
    static void drawOutlinedText(ID2D1RenderTarget* rt,
                                 const std::wstring& text,
                                 IDWriteTextFormat* format,
                                 const D2D1_RECT_F& layoutRect,
                                 ID2D1Brush* textBrush,
                                 ID2D1Brush* outlineBrush = nullptr,
                                 float strokeWidth = 1.0f);
    /// 极简贝塞尔画家调色盘（Palette）自定义取色入口绘制（可选右下角当前自定义色微珠）
    static void drawCustomColorIndicator(ID2D1RenderTarget* rt,
                                         const D2D1_RECT_F& rect,
                                         const MarkupColor& refColor,
                                         float scale,
                                         bool isDark = false,
                                         bool showActiveColorDot = false);
    /// PixPin 标杆预设色块 Squircle 绘制 (17.5x17.5 圆角正方形 r=4.8，无选中同心圆环，仅悬停微扩与柔光)
    static void drawPresetColorSwatch(ID2D1RenderTarget* rt,
                                      const D2D1_RECT_F& rect,
                                      const MarkupColor& color,
                                      float scale,
                                      bool isHovered,
                                      ID2D1Brush* hoverBrush = nullptr);

    CaptureDisplayPalette m_displayPalette;
    HWND m_hwnd = nullptr;
    bool m_needsRender = true;
    bool m_markupCacheDirty = true;

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1RenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<IDXGISwapChain1> m_swapChain;
    Microsoft::WRL::ComPtr<ID2D1DeviceContext> m_d2dDeviceContext;
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> m_swapChainTarget;
    Microsoft::WRL::ComPtr<IDCompositionDevice> m_dcompDevice;
    Microsoft::WRL::ComPtr<IDCompositionTarget> m_singleDcompTarget;
    Microsoft::WRL::ComPtr<IDCompositionVisual> m_singleDcompVisual;
    DXGI_SWAP_EFFECT m_singleSwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    CaptureOverlayRendererPreference m_rendererPreference = CaptureOverlayRendererPreference::Auto;
    std::string m_activeBackendName;
    bool m_firstPresentLogged = false;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_hwndRenderTarget;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_dcRenderTarget;
    bool m_useLayeredDcTarget = false;
    bool m_transparentComposition = false;
    bool m_transparentHitRegionApplied = false;
    std::vector<RECT> m_lastTransparentHitRects;
    bool m_layeredPresentPosted = false;
    bool m_layeredHasPresentedOnce = false;
    HDC m_layeredDc = nullptr;
    HBITMAP m_layeredDib = nullptr;
    HGDIOBJ m_layeredOldBmp = nullptr;
    uint8_t* m_layeredBits = nullptr;
    int m_layeredW = 0;
    int m_layeredH = 0;
    RECT m_lastLayeredDirtyRect{};
    bool m_hasLastLayeredDirty = false;
    D2D1_RECT_F m_lastFloatingToastRect{};
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_screenBitmap;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_blurredBackdropBitmap;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_checkerTileBitmap;
    Microsoft::WRL::ComPtr<ID2D1BitmapBrush> m_checkerTileBrush;
    bool m_checkerTileDark = false;
    bool m_checkerTileValid = false;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_markupCacheBitmap;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_historyBitmap;
    std::vector<BitmapTile> m_historyTiles;
    int m_historyTilesW = 0;
    int m_historyTilesH = 0;
    Microsoft::WRL::ComPtr<ID2D1Layer> m_markupClipLayer;
    Microsoft::WRL::ComPtr<ID2D1Layer> m_loupeClipLayer;
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> m_loupeGridBitmap;
    float m_loupeGridScale = 0.0f;
    std::vector<MonitorViewportSurface> m_viewports;
    std::vector<CaptureMonitorViewportSpec> m_viewportSpecsCache;
    POINT m_logicalOrigin{0, 0};
    float m_logicalCanvasW = 0.0f;
    float m_logicalCanvasH = 0.0f;
    CaptureFrameVisualBounds m_prevFrameVisualBounds;
    bool m_hasPrevFrameVisualBounds = false;
    bool m_allViewportsDirty = true;
    uint32_t m_displayRefreshHz = 60u;
    int64_t m_lastPresentQpc = 0;
    bool m_framePacingTimerPending = false;
    std::vector<RECT> m_lastShortcutAvoidRects;
    bool m_hasLastShortcutAvoidRects = false;
    int64_t m_lastShortcutAvoidQpc = 0;
    FloatingGlassBar::ThemePalette m_cachedThemePalette{};
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_whiteBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_blackBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_selSoftHaloBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_selOuterEdgeBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_selInnerCrystalBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_selHandleShadowBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_selHandleFillBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_selHandleRingBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_selHandleRingHoverBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeInfoBgBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupePrimaryTextBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeSecondaryTextBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeCrosshairBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeSeamBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeKeycapBgBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeKeycapTextBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeShadowOuterBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeShadowInnerBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_crossShadowBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_winOutlineShadowBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeTagBgBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeTagBorderBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeSwatchBorderBrush;
    std::vector<BitmapTile> m_screenTiles;
    int m_screenTilesW = 0;
    int m_screenTilesH = 0;
    std::vector<BitmapTile> m_markupCacheTiles;
    int m_markupTilesW = 0;
    int m_markupTilesH = 0;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_minimapBitmap;
    int m_minimapSrcW = 0;
    int m_minimapSrcH = 0;

    bool m_dragSpriteActive = false;
    uint32_t m_dragSpriteElementId = 0;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_dragSpriteBitmap;
    cv::Rect m_dragSpriteBaseBounds{};
    float m_dragSpriteOffsetX = 0.0f;
    float m_dragSpriteOffsetY = 0.0f;
    
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dimBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_borderBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_infoBgBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_infoTextBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_crosshairBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_windowHighlightBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_debugDirtyStrokeBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_debugDirtyFillBrush;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_infoTextFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_hudPrimaryFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_hudBadgeFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_textInputFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_numberBadgeLargeFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_numberBadgeMediumFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_numberBadgeSmallFormat;
    std::unordered_map<std::wstring, Microsoft::WRL::ComPtr<IDWriteTextFormat>> m_fontPreviewFormatCache;
    float m_textScale = 0.0f;
    bool m_themeColorsInitialized = false;
    bool m_cachedHudDark = false;
    bool m_isSoftwareAdapter = false;
    uint64_t m_markupRevision = 0;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_singleToolbarDragSceneCache;
    multi_monitor_policy::ToolbarDragSceneCacheKey m_singleToolbarDragSceneCacheKey{};
};

} // namespace tools3000::capture
#endif // TOOLS3000_CAPTURE_CAPTURERENDERER_H
