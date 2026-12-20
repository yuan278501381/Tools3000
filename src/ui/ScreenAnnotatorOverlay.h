#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScreenAnnotatorOverlay.h — 世界级多显示器屏幕实时画图 / 标注子系统
//
// 核心架构特性:
//   1. 双窗物理分离设计：
//      - ScreenAnnotatorCanvas：覆盖多显示器虚拟桌面 (vw - 1, vh - 1 遵守 FocusAssistAvoidance)，
//        首选 Direct3D11 + Direct2D1 + DXGI Composition SwapChain + DirectComposition 硬件加速管线，
//        老显卡/虚拟环境自动降级 Layered DIB + ID2D1DCRenderTarget，严禁 WDA_EXCLUDEFROMCAPTURE，
//        确保 Tools3000 截图、Studio 录屏与会议共享 100% 捕获所有标注；
//      - ScreenAnnotatorToolbar：独立微晶磨砂黑圆角胶囊工具栏 (WS_EX_NOACTIVATE)，
//        纯 Direct2D 矢量图标（0 Unicode Emoji），支持任意拖动换位，画布穿透态下仍可随时点击操作。
//   2. 7 大矢量工具 + 6 款高对比演示色 + 数位板压感 (WM_POINTER* / GetPointerPenInfo) +
//      Shift 45°/等比约束 + 均匀单层荧光笔合成 + 对象级精准橡皮擦 + 100% 可逆撤销/重做栈。
//   3. 零空闲占用：冷启动零显存/零窗口；退出即销毁全部渲染表面并通过冷路径 trimWorkingSet 收缩内存。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_SCREENANNOTATOROVERLAY_H
#define TOOLS3000_UI_SCREENANNOTATOROVERLAY_H

#include "ui/ScreenAnnotatorTypes.h"
#include "ui/ScreenAnnotatorTextEditor.h"
#include "core/utils/WindowImeGuard.h"

#include <windows.h>
#include <d3d11.h>
#include <d2d1_1.h>
#include <dcomp.h>
#include <dwrite.h>
#include <dxgi1_3.h>
#include <wrl/client.h>

#include <atomic>
#include <cstdint>
#include <mutex>
#include <optional>
#include <string>

namespace tools3000::ui {

class ScreenAnnotatorOverlay final {
public:
    static ScreenAnnotatorOverlay& instance();

    /// 初始化配置与窗口类注册（零冷启动开销：不预创建 D3D/D2D/DComp 表面）
    bool initialize(HINSTANCE hInstance);

    /// 彻底销毁窗口、释放所有显存与系统资源并收缩内存
    void shutdown();

    /// 智能切换：Inactive -> Drawing；Drawing -> (keep 且有笔迹 ? Passthrough : 退出清空)；Passthrough -> Drawing
    void toggle();

    /// 显式进入绘画态（若已在穿透态则切回绘画态继续画图）
    void enterDrawing();

    /// 在绘画态与鼠标穿透态之间一键切换（Tab / 工具栏按钮）
    void togglePassthrough();

    /// 清空当前屏幕全部笔迹（可被 Ctrl+Z 撤销恢复；若画布未激活则无副作用）
    void clearAll();

    /// 强制清空并退出画板，立即销毁渲染表面并执行冷路径内存收缩
    void exitAndClear();

    /// 更新并持久化 /screenAnnotator/* 配置
    void updateSettings(const ScreenAnnotatorSettings& settings);

    /// 从 JSON 增量补丁更新并持久化配置（供 RPC screenAnnotator.updateSettings 调用）
    void updateSettingsFromJson(const nlohmann::json& patch);

    /// 获取当前持久化配置快照
    ScreenAnnotatorSettings getSettings() const;

    /// 恢复出厂默认配置
    void resetDefaults();

    /// 从当前 ConfigManager 热重载配置（供备份恢复/导入后置同步调用）
    void reloadFromConfig();

    /// 返回包含全部设置项与实时运行态的 JSON 快照（供 RPC screenAnnotator.getSettings / 状态推送）
    nlohmann::json getStateJson() const;

    /// 轻量原子态查询（任意线程无锁读取）
    AnnotatorMode mode() const noexcept {
        return static_cast<AnnotatorMode>(m_mode.load(std::memory_order_acquire));
    }
    bool isActive() const noexcept { return mode() != AnnotatorMode::Inactive; }
    bool isPassthrough() const noexcept { return mode() == AnnotatorMode::Passthrough; }
    size_t strokeCount() const noexcept;

    // ── 电影放大联动与 Alt+左键瞬态激光画圈 (Issue #164) ────────────────────────
    /// 鼠标钩子 1ns 热路径入口：放大活跃期按住 Alt+左键拖动瞬态画圈（正常左键 100% 穿透）
    bool handleZoomQuickDrawMouseEvent(WPARAM wParam, POINT screenPt) noexcept;
    /// 电影放大退出到 1.0x 时通知，自动清理临时激光画圈并按需回收画布
    void onCinemaZoomSessionEnded() noexcept;
    /// 纯策略：计算放大瞬态激光笔迹的透明度（驻留 holdMs 后在 fadeMs 内平滑淡出）
    static float computeZoomLaserStrokeOpacity(uint64_t ageMs, uint64_t holdMs = 2500, uint64_t fadeMs = 350) noexcept;
    /// 纯策略：根据当前放大倍率反向补偿线宽，避免 2x~4x 放大后线条显得笨重
    static float computeZoomCompensatedStrokeWidth(float baseWidth, float zoomLevel) noexcept;

    /// 供测试或宿主读取内部窗口句柄
    HWND canvasHwndForTesting() const noexcept { return m_canvasHwnd; }
    HWND toolbarHwndForTesting() const noexcept { return m_toolbarHwnd; }

private:
    ScreenAnnotatorOverlay() = default;
    ~ScreenAnnotatorOverlay();
    ScreenAnnotatorOverlay(const ScreenAnnotatorOverlay&) = delete;
    ScreenAnnotatorOverlay& operator=(const ScreenAnnotatorOverlay&) = delete;

    // ── 主线程安全派发与生命周期 ────────────────────────────────────────────────
    void dispatchToUiThread(std::function<void()> task);
    void loadSettingsFromConfig();
    void persistSettingsLocked(const ScreenAnnotatorSettings& s);
    void broadcastStateChanged() noexcept;

    void enterDrawingOnUiThread();
    void toggleOnUiThread();
    void togglePassthroughOnUiThread();
    void clearAllOnUiThread();
    void applyCanvasPassthroughStyle(bool passthrough);
    void deactivateAndReleaseResources(bool resetDocument);

    // ── 画布窗口与硬件渲染管线 (D3D11 + D2D1 + DXGI Composition / Layered 回退) ──
    HWND createPopupWindow(DWORD exStyle, const wchar_t* className, int x, int y, int w, int h, HWND ownerHwnd = nullptr);
    bool ensureWindowsCreated();
    bool ensureCanvasSurface();
    bool initHardwareCanvasPipeline(int width, int height);
    bool bindSwapChainBackBuffer(int width, int height);
    bool resizeHardwareSwapChain(int width, int height);
    bool initFallbackLayeredCanvas(int width, int height);
    void releaseCanvasGraphicsResources();
    void syncCanvasViewportToVirtualDesktop();
    void ensureToolbarOnTopOfCanvas() noexcept;
    void requestCanvasRender(bool immediate);
    void renderCanvas();
    void renderCanvasContent(ID2D1RenderTarget* rt, ID2D1Factory* factory, float width, float height);
    void renderSingleStroke(ID2D1RenderTarget* rt,
                            ID2D1Factory* factory,
                            ID2D1SolidColorBrush* brush,
                            const AnnotatorStroke& stroke,
                            bool highlightForErase);
    void renderDrawingCursor(ID2D1RenderTarget* rt, ID2D1SolidColorBrush* brush);
    bool ensureStrokeStyles(ID2D1Factory* factory);
    bool ensureDWriteFactory();
    float resolveCanvasDpiScaleAt(float canvasX, float canvasY) const noexcept;

    // ── 文本备注矢量描边渲染、内联编辑与动态 IME 跟随 (ScreenAnnotatorTextRenderer.cpp) ──
    Microsoft::WRL::ComPtr<IDWriteTextLayout> buildTextLayout(const std::wstring& text,
                                                              float scaledFontSize,
                                                              float maxWidth) const;
    AnnotatorRectF measureTextBounds(const std::wstring& text,
                                     float originX,
                                     float originY,
                                     float fontSize) const;
    void renderTextStroke(ID2D1RenderTarget* rt,
                          ID2D1Factory* factory,
                          ID2D1SolidColorBrush* brush,
                          const AnnotatorStroke& stroke,
                          bool highlightForErase,
                          bool highlightHover);
    void renderActiveTextEditor(ID2D1RenderTarget* rt,
                                ID2D1Factory* factory,
                                ID2D1SolidColorBrush* brush);
    AnnotatorRectF computeActiveTextEditorBoxRect() const;
    AnnotatorPoint computeActiveTextCaretCanvasPoint(float* outLineHeight = nullptr) const;
    size_t hitTestActiveTextCaret(float canvasX, float canvasY) const;
    void beginTextEditAt(float canvasX, float canvasY);
    void beginReEditTextStroke(uint64_t strokeId, float clickX, float clickY);
    void commitActiveTextEdit(bool commit);
    void syncTextImeState(bool force = false);
    void syncTextImeWindowPosition();
    bool handleTextEditorKeyDown(WPARAM vk);
    bool handleTextEditorChar(wchar_t ch);
    void setFontSize(float size);

    // ── 磨砂黑浮动工具栏窗口与纯矢量渲染 ────────────────────────────────────────
    bool ensureToolbarResources();
    bool ensureToolbarSurface(int width, int height);
    void releaseToolbarResources();
    void updateToolbarPlacement(bool resetToDefaultIfUnset);
    void renderToolbar();
    void redrawToolbarIfVisible();
    void renderToolbarGlyph(ID2D1RenderTarget* rt,
                            ID2D1Factory* factory,
                            ID2D1SolidColorBrush* brush,
                            ToolbarItemKind kind,
                            const AnnotatorRectF& rect,
                            float scale,
                            bool passthroughActive);
    void handleToolbarItemClick(ToolbarItemKind item);

    // ── 画布交互：鼠标 / 数位板压感 / 键盘快捷键 ────────────────────────────────
    static LRESULT CALLBACK canvasWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static LRESULT CALLBACK toolbarWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    LRESULT handleCanvasMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    LRESULT handleToolbarMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    void beginInputStroke(float canvasX, float canvasY, float normalizedPressure, bool hasPressure, bool forceEraser);
    void updateInputStroke(float canvasX, float canvasY, float normalizedPressure, bool hasPressure);
    void endInputStroke(bool commit);
    void eraseAtSegment(const AnnotatorPoint& fromPt, const AnnotatorPoint& toPt);
    void updateHoverCursor(float canvasX, float canvasY);
    void handleCanvasKeyDown(WPARAM vk);
    void handleCanvasWheel(int wheelDelta, bool ctrlHeld);
    void selectTool(AnnotatorTool tool);
    void selectColorHex(const std::string& hex);
    void setStrokeWidth(float width);
    void performHistoryStep(bool isUndo);
    void performUndo();
    void performRedo();

    // ── 放大态瞬态画圈内部实现 (ScreenAnnotatorZoomBridge.cpp) ─────────────────
    struct ZoomLaserStroke {
        AnnotatorStroke stroke{};
        uint64_t finishedTickMs = 0;
        bool drawing = false;
    };
    bool hasActiveZoomLaserStrokes() const noexcept;
    void beginZoomQuickDrawOnUiThread(POINT screenPt);
    void appendZoomQuickDrawPointOnUiThread(POINT screenPt);
    void endZoomQuickDrawOnUiThread(bool commit);
    void clearZoomLaserStrokesOnUiThread(bool releaseSurfaceIfInactive);
    void tickZoomLaserFade();
    void renderZoomLaserStrokes(ID2D1RenderTarget* rt, ID2D1Factory* factory, ID2D1SolidColorBrush* brush);

    // ── 静态窗口类名与常量 ──────────────────────────────────────────────────────
    static constexpr const wchar_t* kCanvasWindowClass = L"Tools3000_ScreenAnnotatorCanvas";
    static constexpr const wchar_t* kToolbarWindowClass = L"Tools3000_ScreenAnnotatorToolbar";
    static constexpr const wchar_t* kHelperOwnerClass = L"Tools3000_ScreenAnnotatorHelperOwner";
    static constexpr UINT_PTR kCanvasRenderTimerId = 0x5433;
    static constexpr UINT_PTR kTextCaretTimerId = 0x5434;
    static constexpr UINT_PTR kZoomLaserFadeTimerId = 0x5435;
    static constexpr UINT kZoomLaserFadeTickMs = 16;
    static constexpr uint64_t kZoomLaserHoldMs = 2500;
    static constexpr uint64_t kZoomLaserFadeMs = 350;
    static constexpr UINT kTextCaretBlinkIntervalMs = 530;
    static constexpr uint64_t kMinCanvasFrameIntervalMs = 8;  // ~120Hz 合帧上限，消除 1000Hz 鼠标在 4K 屏的重绘洪峰

    // ── 线程与窗口句柄状态 ──────────────────────────────────────────────────────
    HINSTANCE m_hInstance = nullptr;
    DWORD m_uiThreadId = 0;
    bool m_initialized = false;
    bool m_classesRegistered = false;
    uint64_t m_lastCanvasRenderTickMs = 0;
    bool m_canvasRenderPending = false;

    HWND m_helperOwnerHwnd = nullptr;
    HWND m_canvasHwnd = nullptr;
    HWND m_toolbarHwnd = nullptr;
    HWND m_prevForegroundHwnd = nullptr;

    std::atomic<uint8_t> m_mode{static_cast<uint8_t>(AnnotatorMode::Inactive)};
    mutable std::mutex m_stateMutex;
    ScreenAnnotatorSettings m_settings{};

    // ── 实时绘图会话状态 (UI 线程独占读写，状态快照在锁下同步给查询线程) ────────
    AnnotatorHistoryDocument m_document{};
    AnnotatorTool m_activeTool = AnnotatorTool::Pen;
    std::string m_activeColorHex = "#EF4444";
    float m_activeStrokeWidth = kAnnotatorDefaultStrokeWidth;
    float m_activeFontSize = kAnnotatorDefaultFontSize;
    bool m_usingHardwareCanvas = false;
    int m_maxTextureDim = 16384;
    AnnotatorIntRect m_canvasRect{};

    bool m_isDrawingStroke = false;
    bool m_isErasingDrag = false;
    bool m_tempPenTailEraser = false;
    uint32_t m_activePointerId = 0;
    float m_lastSmoothedPressure = 0.5f;
    AnnotatorStroke m_activeStroke{};
    AnnotatorPoint m_dragStartPt{};
    AnnotatorPoint m_lastErasePt{};
    bool m_hasCursorPos = false;
    AnnotatorPoint m_cursorCanvasPt{};
    std::optional<uint64_t> m_hoveredEraseStrokeId;
    std::optional<uint64_t> m_hoveredTextStrokeId;

    // ── 文本备注内联编辑、拖拽定位与动态 IME 门控状态 ────────────────────────────
    tools3000::core::WindowImeGuard m_imeGuard;
    bool m_isEditingText = false;
    std::optional<uint64_t> m_editingExistingTextId;
    AnnotatorStroke m_editingOriginalText{};
    AnnotatorPoint m_textOrigin{};
    std::wstring m_textBuffer;
    size_t m_textCaret = 0;
    size_t m_textSelAnchor = 0;
    std::wstring m_imeCompStr;
    uint64_t m_textCaretBlinkTickMs = 0;
    bool m_isSelectingTextDrag = false;
    bool m_isDraggingTextItem = false;
    uint64_t m_draggingTextId = 0;
    AnnotatorPoint m_dragTextStartCursor{};
    AnnotatorStroke m_dragTextBefore{};
    bool m_dragTextMoved = false;

    // ── 工具栏交互状态 ──────────────────────────────────────────────────────────
    float m_toolbarDpiScale = 1.0f;
    AnnotatorToolbarLayout m_toolbarLayout{};
    bool m_hasCustomToolbarPos = false;
    POINT m_customToolbarPos{0, 0};
    bool m_draggingToolbar = false;
    POINT m_toolbarDragStartCursor{0, 0};
    POINT m_toolbarDragStartWin{0, 0};
    bool m_toolbarTrackingMouse = false;
    ToolbarItemKind m_hoveredToolbarItem = ToolbarItemKind::None;
    ToolbarItemKind m_pressedToolbarItem = ToolbarItemKind::None;

    // ── 画布硬件渲染管线 (退出时全量释放) ────────────────────────────────────────
    Microsoft::WRL::ComPtr<ID3D11Device> m_d3dDevice;
    Microsoft::WRL::ComPtr<IDXGIFactory2> m_dxgiFactory2;
    Microsoft::WRL::ComPtr<IDXGISwapChain1> m_swapChain;
    Microsoft::WRL::ComPtr<IDCompositionDevice> m_dcompDevice;
    Microsoft::WRL::ComPtr<IDCompositionTarget> m_dcompTarget;
    Microsoft::WRL::ComPtr<IDCompositionVisual> m_dcompVisual;
    Microsoft::WRL::ComPtr<ID2D1Factory1> m_d2dFactory1;
    Microsoft::WRL::ComPtr<ID2D1Device> m_d2dDevice;
    Microsoft::WRL::ComPtr<ID2D1DeviceContext> m_d2dContext;
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> m_d2dTargetBitmap;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_canvasBrush;
    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> m_roundStrokeStyle;
    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> m_dashedStrokeStyle;
    int m_canvasSurfaceW = 0;
    int m_canvasSurfaceH = 0;

    // ── 画布 Layered DIB 回退表面 (仅硬件管线不可用时按需分配) ───────────────────
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_fallbackCanvasRt;
    HDC m_fallbackCanvasDc = nullptr;
    HBITMAP m_fallbackCanvasBmp = nullptr;
    HBITMAP m_fallbackCanvasOldBmp = nullptr;

    // ── 工具栏 Direct2D / DirectWrite 资源 (退出时全量释放) ──────────────────────
    Microsoft::WRL::ComPtr<ID2D1Factory> m_toolbarD2dFactory;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_toolbarRt;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_toolbarBrush;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_badgeTextFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_keycapTextFormat;
    HDC m_toolbarDc = nullptr;
    HBITMAP m_toolbarBmp = nullptr;
    HBITMAP m_toolbarOldBmp = nullptr;
    int m_toolbarSurfaceW = 0;
    int m_toolbarSurfaceH = 0;

    // ── 动态加载 Win32 Pointer Pen API (零导入表风险) ────────────────────────────
    using GetPointerTypeFn = BOOL(WINAPI*)(UINT32, POINTER_INPUT_TYPE*);
    using GetPointerPenInfoFn = BOOL(WINAPI*)(UINT32, POINTER_PEN_INFO*);
    GetPointerTypeFn m_getPointerType = nullptr;
    GetPointerPenInfoFn m_getPointerPenInfo = nullptr;
    bool m_pointerApiLoaded = false;

    // ── 电影放大联动与瞬态激光画圈状态 (Issue #164) ─────────────────────────────
    std::atomic<bool> m_zoomQuickDrawActive{false};
    std::atomic<bool> m_hasZoomLaserContent{false};
    bool m_zoomWasActiveBeforeAnnotator = false;
    mutable std::mutex m_zoomLaserMutex;
    std::vector<ZoomLaserStroke> m_zoomLaserStrokes;

    void ensurePointerApiLoaded() noexcept;
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_SCREENANNOTATOROVERLAY_H
