#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CollageEditorWindow.h — 世界级原生 Direct2D 拼图工作台窗口
//
// 核心能力：
//   1. 支持纵向（等宽对齐）/横向（等高对齐）/2·3·4 列宫格/自定义自由画布（自由拖拽+缩放）；
//   2. 支持间距、外边距、单卡圆角、柔和阴影、6 套背景（纯白/深邃黑/真透明/三款渐变）与单卡 90° 旋转；
//   3. 支持跨画面「+ 继续截屏加图」、Ctrl+V 粘贴剪贴板图片、WM_DROPFILES 拖入本地图片；
//   4. 四大交付出口：一键「进入标注编辑」（送入 CaptureOverlay 完整标注）、贴图置顶、另存为、复制完成。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_COLLAGEEDITORWINDOW_H
#define TOOLS3000_CAPTURE_COLLAGEEDITORWINDOW_H

#include "capture/core/CollageLayoutEngine.h"
#include "capture/core/FloatingGlassBar.h"

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <string>
#include <vector>

namespace tools3000::capture {

class CollageEditorWindow {
public:
    static CollageEditorWindow& instance();

    /// 以一组初始图片打开拼图工作台（若窗口已打开则替换或聚焦展示）
    void openWithImages(std::vector<cv::Mat> images,
                        CollageLayoutMode initialMode = CollageLayoutMode::Vertical);

    /// 向当前工作台追加新图片（如跨画面「+ 继续截屏加图」回调）
    void appendImages(std::vector<cv::Mat> images);

    /// 关闭工作台并释放全部 Direct2D / 图像资源（冷路径收缩工作集）
    void close();

    /// 插件卸载安全收尾
    void shutdown();

    bool isVisible() const noexcept {
        return m_hwnd != nullptr && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd);
    }

private:
    CollageEditorWindow() = default;
    ~CollageEditorWindow() { shutdown(); }
    CollageEditorWindow(const CollageEditorWindow&) = delete;
    CollageEditorWindow& operator=(const CollageEditorWindow&) = delete;

    struct HitButton {
        int id = 0;
        D2D1_RECT_F rect{};
        std::wstring label;
        bool active = false;
        bool primary = false;
        bool accentOutline = false;
        int colorSwatch = -1;
    };

    struct TileHoverAction {
        int tileIndex = -1;
        D2D1_RECT_F rotLeftRect{};
        D2D1_RECT_F rotRightRect{};
        D2D1_RECT_F removeRect{};
        D2D1_RECT_F freeResizeRect{};
    };

    struct TileGpuCache {
        const uchar* srcData = nullptr;
        int srcRows = 0;
        int srcCols = 0;
        int rotationQuarter = -1;
        Microsoft::WRL::ComPtr<ID2D1Bitmap> bitmap;
    };

    bool ensureWindowCreated();
    bool ensureRenderResources();
    void discardDeviceResources();
    void refreshLayoutOnly();
    ID2D1Bitmap* ensureTileGpuBitmap(size_t index);
    void syncTileGpuCacheSize();
    cv::Mat composeExportImage();
    void beginLockedFreeformInteraction(int tileIndex, POINT clientPt);
    void endLockedFreeformInteraction(bool refreshLayout);
    void invalidate();

    void handleButtonClick(int buttonId);
    void actionAddCapture();
    void actionPasteClipboard();
    void actionEnterMarkupEdit();
    void actionPinToDesktop();
    void actionSaveAs();
    void actionCopyAndClose();

    void computeCanvasTransform(const D2D1_RECT_F& stageRect,
                                float& outScale,
                                float& outOriginX,
                                float& outOriginY) const noexcept;
    int hitTestTile(POINT pt, const D2D1_RECT_F& stageRect) const noexcept;
    void render();

    static LRESULT CALLBACK staticWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    LRESULT handleMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    HWND m_hwnd = nullptr;
    HINSTANCE m_hInstance = nullptr;
    bool m_classRegistered = false;
    float m_scale = 1.0f;

    std::vector<CollageTileItem> m_tiles;
    std::vector<TileGpuCache> m_tileGpuCache;
    CollageStyleOptions m_opts{};
    CollageLayoutResult m_layout{};
    bool m_layoutDirty = true;

    // 自由模式拖拽/缩放期冻结画布坐标系（防止包围盒实时跳动与光标反向打架）
    bool m_freeDragLocked = false;
    float m_lockedScale = 1.0f;
    float m_lockedOriginX = 0.0f;
    float m_lockedOriginY = 0.0f;
    int m_lockedFreeShiftX = 0;
    int m_lockedFreeShiftY = 0;
    double m_lockedDownScale = 1.0;
    std::vector<FreeformSnapGuide> m_activeSnapGuides;

    // 预览视口交互状态
    float m_viewZoom = 1.0f;
    float m_viewPanX = 0.0f;
    float m_viewPanY = 0.0f;
    bool m_panning = false;
    POINT m_panStartCursor{};
    float m_panStartX = 0.0f;
    float m_panStartY = 0.0f;

    // 卡片交互状态（换序 / 自由拖拽 / 自由缩放）
    int m_selectedTile = -1;
    int m_hoverTile = -1;
    int m_hoverButtonId = -1;
    int m_hoverTileAction = 0;  // 0=none, 1=rotL, 2=rotR, 3=remove, 4=freeResize
    bool m_draggingTile = false;
    bool m_resizingFreeTile = false;
    int m_dragSrcTile = -1;
    int m_dragHoverTile = -1;
    POINT m_dragStartClient{};
    float m_dragOrigFreeX = 0.0f;
    float m_dragOrigFreeY = 0.0f;
    float m_dragOrigFreeScale = 1.0f;

    // 布局缓存
    D2D1_RECT_F m_headerRect{};
    D2D1_RECT_F m_subBarRect{};
    D2D1_RECT_F m_stageRect{};
    D2D1_RECT_F m_footerRect{};
    std::vector<HitButton> m_buttons;
    TileHoverAction m_tileHoverAction{};

    // Direct2D / DirectWrite 资源
    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwFactory;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_rt;
    FloatingGlassBar::BackdropCache m_backdropCache;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_titleFmt;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_bodyFmt;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_captionFmt;
    float m_textFormatScale = 0.0f;
    bool m_waitingCaptureReturn = false;
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_COLLAGEEDITORWINDOW_H
