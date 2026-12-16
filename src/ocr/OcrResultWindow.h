#pragma once
#include "ocr/OcrEngine.h"
#include "ocr/OcrTableReconstructor.h"
#include <windows.h>
#include <opencv2/core.hpp>
#include <cstdint>
#include <functional>
#include <string>
#include <vector>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

namespace tools3000::ocr {

/// 独立 OCR 原位工作台视图模式
enum class OcrViewMode : uint8_t {
    InPlace = 0,  // 原位识别（支持原图底图划选 / 纯净版面坐标还原切换）
    Split   = 1,  // 左右对照（左原位交互画布，右行号文本精修列表双向联动）
    Text    = 2,  // 纯文本精修列表（完整兼容既有行内编辑、合并段落、撤销与双击选词）
};

/// 原位画布展示风格
enum class OcrInPlaceStyle : uint8_t {
    Overlay     = 0,  // 原图底图 + 透明原位划字热区（类似 Apple Live Text）
    CleanLayout = 1,  // 纯净画布按原图真实坐标 1:1 还原版面文字（满足 #139 空间坐标原位排版）
};

/// 窗内原位翻译交付载体（由外部策略通过 DIP 回调计算并注入，保持 ocr_objects 零反向依赖）
struct OcrWorkbenchTranslation {
    cv::Mat translatedImage;
    std::string translatedText;
    std::wstring providerBadge;
    std::wstring targetLangLabel;
    bool valid() const noexcept {
        return !translatedImage.empty() || !translatedText.empty();
    }
};

/// 独立原位 OCR 工作台完整载荷（DIP 回调由调用方注入，ocr_objects 不依赖 PinWindow/TranslationService）
struct OcrWorkbenchPayload {
    cv::Mat sourceImage;
    std::vector<OcrResult> lines;
    std::vector<OcrQrResult> qrCodes;
    std::vector<OcrEngineSource> engineSources;
    long long elapsedMs = 0;
    std::string fullText;
    OcrTextSource textSource = OcrTextSource::Body;
    std::wstring statusBadge;
    std::wstring statusDetail;
    bool autoOpenTranslated = false;
    OcrWorkbenchTranslation initialTranslation;

    /// 0ms 升格为常驻贴图回调（传入当前窗口屏幕矩形及当前译图指针，返回是否升格成功）
    std::function<bool(const RECT& windowRect, const OcrWorkbenchTranslation* translation)> onPinToDesktop;

    /// 窗内一键原位翻译异步请求回调（调用方完成后务必调用 deliver）
    using TranslateDeliverFn = std::function<void(bool ok, OcrWorkbenchTranslation result, std::wstring errorMsg)>;
    std::function<void(uint64_t requestId, const std::string& targetLangCode, TranslateDeliverFn deliver)> onRequestTranslate;

    /// 高精度离线模型就绪后的原图重新识别回调（调用方在后台线程识别完成后于 UI 线程调用 deliver 交付新载荷）
    using ReRecognizeDeliverFn = std::function<void(OcrWorkbenchPayload refreshed)>;
    std::function<void(ReRecognizeDeliverFn deliver)> onRequestReRecognize;
};

class OcrResultWindow {
public:
    struct TextPosition {
        int line = -1;
        UINT32 offset = 0;

        bool isValid() const noexcept { return line >= 0; }
        bool operator==(const TextPosition& other) const noexcept {
            return line == other.line && offset == other.offset;
        }
        bool operator!=(const TextPosition& other) const noexcept {
            return !(*this == other);
        }
        bool operator<(const TextPosition& other) const noexcept {
            return line != other.line ? line < other.line : offset < other.offset;
        }
    };

    static OcrResultWindow& instance() {
        static OcrResultWindow inst;
        return inst;
    }

    static OcrViewMode parseViewMode(std::string_view value) noexcept {
        if (value == "split") return OcrViewMode::Split;
        if (value == "text") return OcrViewMode::Text;
        return OcrViewMode::InPlace;
    }

    static const char* viewModeToString(OcrViewMode mode) noexcept {
        switch (mode) {
            case OcrViewMode::Split: return "split";
            case OcrViewMode::Text: return "text";
            case OcrViewMode::InPlace:
            default: return "inplace";
        }
    }

    static OcrInPlaceStyle parseInPlaceStyle(std::string_view value) noexcept {
        if (value == "clean") return OcrInPlaceStyle::CleanLayout;
        return OcrInPlaceStyle::Overlay;
    }

    static const char* inPlaceStyleToString(OcrInPlaceStyle style) noexcept {
        return style == OcrInPlaceStyle::CleanLayout ? "clean" : "overlay";
    }

    bool initialize();
    void cleanup();

    /// 纯文本结果展示（向后兼容全部既有调用与单测，自动以 Text 视图呈现）
    void showResult(const std::string& text, const RECT* anchorRect = nullptr,
                    const std::wstring& statusBadge = {},
                    const std::wstring& statusDetail = {},
                    OcrTextSource source = OcrTextSource::Body);

    /// 原位工作台加载态：展示原图缩略预览与非侵入加载动画
    void showWorkbenchLoading(const cv::Mat& previewImage, const RECT* anchorRect = nullptr,
                              const std::wstring& statusBadge = {});

    /// 原位工作台结果展示：支持 原位识别(底图/纯净版面) / 左右对照 / 纯文本 三视图 + 窗内翻译 + 0ms 转贴图
    void showWorkbenchResult(const OcrWorkbenchPayload& payload, const RECT* anchorRect = nullptr);

    /// 仅当结果窗当前可见且处于等待识别状态时，更新慢路径进度提示（如进入低置信度精修），绝不覆盖已出结果
    void updateLoadingStatus(const std::string& statusText, const std::wstring& statusBadge = {});
    void reloadTheme();

    const std::wstring& statusBadge() const noexcept { return m_statusBadge; }
    const std::wstring& statusDetail() const noexcept { return m_statusDetail; }

    // 视图模式与原位工作台控制
    void setViewMode(OcrViewMode mode, bool persist = true);
    OcrViewMode viewMode() const noexcept { return m_viewMode; }
    void setInPlaceStyle(OcrInPlaceStyle style, bool persist = true);
    OcrInPlaceStyle inPlaceStyle() const noexcept { return m_inPlaceStyle; }
    bool hasWorkbenchImage() const noexcept { return !m_sourceImageBgra.empty(); }
    bool hasDetectedTable() const noexcept { return m_detectedTable.isTable; }
    bool hasTranslation() const noexcept { return m_translation.valid(); }
    bool isShowingTranslated() const noexcept { return m_showingTranslated && m_translation.valid(); }
    bool isTranslating() const noexcept { return m_translatingInFlight; }
    bool triggerInWindowTranslate(const std::string& targetLangCode = {});
    bool toggleShowTranslated();
    bool triggerPinToDesktop();
    bool copyTableIfAvailable();
    bool copyTranslatedText();

    // 高精度离线 OCR 一键引导（非打断式底栏胶囊 + 原位进度 + 下载完成自动重新识别）
    bool isDeepOcrGuideVisible() const;
    bool triggerDeepOcrUpgrade();
    void dismissDeepOcrGuide();
    D2D1_RECT_F deepOcrGuideRect() const noexcept { return m_btnDeepGuideRect; }
    void selectInPlaceLine(int index, bool append = false);
    const std::vector<int>& selectedInPlaceLines() const noexcept { return m_selectedCanvasLines; }
    std::string selectedInPlaceTextUtf8() const;
    int textRowForInPlaceLine(int index) const noexcept;

    // 段落智能合并、双击选词与微调编辑接口
    void setMergeParagraphs(bool enabled);
    bool isMergeParagraphsEnabled() const noexcept { return m_mergeParagraphs; }
    std::string selectAndCopyWordAt(TextPosition pos);
    void insertTextAtCaret(const std::wstring& text);
    void deleteBackwardAtCaret();
    void deleteForwardAtCaret();
    const std::string& currentTextUtf8() const noexcept { return m_text; }

    // 文本选区与测试内省接口
    HWND hwnd() const noexcept { return m_hwnd; }
    float currentScale() const noexcept { return m_scale; }
    float currentAlpha() const noexcept { return m_currentAlpha; }
    D2D1_RECT_F topCloseButtonRect() const noexcept { return m_btnTopCloseRect; }
    D2D1_RECT_F bottomCloseButtonRect() const noexcept { return m_btnCloseRect; }
    D2D1_RECT_F pinButtonRect() const noexcept { return m_btnPinRect; }
    D2D1_RECT_F translateButtonRect() const noexcept { return m_btnTranslateRect; }
    D2D1_RECT_F viewTabRect(OcrViewMode mode) const noexcept {
        return m_btnViewTabRects[static_cast<size_t>(mode)];
    }
    float scrollY() const noexcept { return m_scrollY; }
    float maxScroll() const noexcept { return m_maxScroll; }
    size_t lineCount() const noexcept { return m_lines.size(); }
    size_t workbenchLineCount() const noexcept { return m_ocrLines.size(); }
    bool hasSelection() const noexcept;
    std::string selectedTextUtf8() const;
    void setSelectionRange(TextPosition anchor, TextPosition caret);
    void selectAll();
    void clearSelection();
    void copySelectionOrAll();
    bool isFooterHintSingleLine(float clientWidth) const;

    /// 离屏真实 Direct2D 渲染导出为 BGRA 图像（供单测与视觉验图门禁使用）
    cv::Mat renderToBgraForTest(int width, int height);

private:
    OcrResultWindow() = default;
    ~OcrResultWindow() { cleanup(); }

    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    bool createResources();
    bool createTextResources(float scale);
    bool ensureSurface(int width, int height);
    void releaseSurface();
    void discardDeviceResources();
    void resetColorBrushes();
    void uploadWorkbenchBitmaps();
    void releaseWorkbenchBitmaps();
    void updatePlacement();
    void computePaneRects(int clientW, int clientH,
                          D2D1_RECT_F& outCanvasPane,
                          D2D1_RECT_F& outTextPane) const noexcept;
    bool computeImageDestRect(const D2D1_RECT_F& canvasPane,
                              D2D1_RECT_F& outImageRect,
                              float& outImgScale) const noexcept;
    D2D1_RECT_F mapImageRectToCanvas(const cv::Rect& box,
                                     const D2D1_RECT_F& imgDestRect,
                                     float imgScale) const noexcept;
    int hitTestCanvasOcrLine(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept;
    int hitTestCanvasQrCode(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept;
    void updateMarqueeCanvasSelection(const D2D1_RECT_F& canvasPane);
    void scrollTextLineIntoView(int lineIdx);
    void renderCanvasPane(const D2D1_RECT_F& canvasPane, bool chinese);
    void rebuildTextLayout();
    void resetResultText(const std::string& text, OcrTextSource source);
    void applyParagraphMode(bool enabled);
    void syncFullTextFromLines();
    void pushEditUndo();
    bool undoEdit();
    bool deleteSelectionInternal();
    void updateHover(POINT point);
    void copyAll();
    void copyLine(int lineIndex);
    void copyQrCode(int qrIndex);
    void hide();
    void render(int retryDepth = 0);
    void pollDeepOcrDownload();
    void renderDeepOcrGuide(float left, float top, float maxRight, float height, bool chinese);
    void renderToBoundTarget(int width, int height);

    bool computeScrollbarMetrics(int clientWidth, int clientHeight,
                                 D2D1_RECT_F& outTrackRect,
                                 D2D1_RECT_F& outThumbRect) const;
    D2D1_RECT_F computeLineCopyButtonRect(int lineIndex, int clientWidth) const;
    TextPosition hitTestTextPosition(POINT clientPt) const;
    OcrViewMode effectiveViewMode() const noexcept {
        return hasWorkbenchImage() ? m_viewMode : OcrViewMode::Text;
    }

    struct LineItem {
        std::wstring text;
        Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
        float topY = 0.0f;
        float height = 0.0f;
    };

    HWND m_hwnd = nullptr;
    HINSTANCE m_instance = nullptr;
    std::string m_rawUnmergedText;
    std::wstring m_rawUnmergedWide;
    std::string m_text;
    std::wstring m_wideText;
    std::vector<std::wstring> m_editUndoStack;
    std::vector<LineItem> m_lines;
    std::vector<int> m_canvasTextRows;
    bool m_mergeParagraphs = false;
    bool m_editedSinceModeSwitch = false;

    // 独立原位工作台状态
    OcrViewMode m_viewMode = OcrViewMode::InPlace;
    OcrInPlaceStyle m_inPlaceStyle = OcrInPlaceStyle::Overlay;
    cv::Mat m_sourceImageBgra;
    cv::Mat m_translatedImageBgra;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_sourceBitmap;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_translatedBitmap;
    std::vector<OcrResult> m_ocrLines;
    std::vector<OcrQrResult> m_ocrQrCodes;
    OcrTableGrid m_detectedTable;
    OcrWorkbenchTranslation m_translation;
    bool m_showingTranslated = false;
    bool m_translatingInFlight = false;
    uint64_t m_translateRequestId = 0;
    std::wstring m_transientNotice;
    uint64_t m_transientNoticeUntil = 0;
    float m_canvasZoom = 1.0f;
    float m_canvasPanX = 0.0f;
    float m_canvasPanY = 0.0f;
    int m_hoverCanvasLine = -1;
    int m_hoverCanvasQr = -1;
    std::vector<int> m_selectedCanvasLines;
    bool m_isMarqueeSelecting = false;
    POINT m_marqueeStartPt{};
    POINT m_marqueeCurPt{};
    std::function<bool(const RECT&, const OcrWorkbenchTranslation*)> m_onPinToDesktop;
    std::function<void(uint64_t, const std::string&, OcrWorkbenchPayload::TranslateDeliverFn)> m_onRequestTranslate;
    std::function<void(OcrWorkbenchPayload::ReRecognizeDeliverFn)> m_onRequestReRecognize;
    std::vector<OcrEngineSource> m_engineSources;
    D2D1_RECT_F m_btnDeepGuideRect{};
    D2D1_RECT_F m_btnDeepGuideDismissRect{};
    bool m_hoverDeepGuide = false;
    bool m_hoverDeepGuideDismiss = false;
    bool m_pressedDeepGuide = false;
    bool m_pressedDeepGuideDismiss = false;
    bool m_waitingDeepOcrUpgrade = false;
    bool m_deepOcrRerunInFlight = false;
    uint64_t m_deepOcrRerunGeneration = 0;

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_textFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_titleFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_buttonFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_hintFormat;
    Microsoft::WRL::ComPtr<IDWriteTextLayout> m_textLayout;

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushInnerHighlight;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushText;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushMuted;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushBorder;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushBtn;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushBtnHover;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushAccent;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushAccentSubtle;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushSuccess;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushError;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushSelection;
    bool m_isDarkTheme = true;

    HDC m_screenDc = nullptr;
    HDC m_memoryDc = nullptr;
    HBITMAP m_bitmap = nullptr;
    HGDIOBJ m_previousBitmap = nullptr;
    void* m_pixels = nullptr;
    int m_surfaceWidth = 0;
    int m_surfaceHeight = 0;

    float m_scrollY = 0.0f;
    float m_maxScroll = 0.0f;
    float m_totalContentHeight = 0.0f;
    float m_scale = 1.0f;

    // UI Layout
    D2D1_RECT_F m_btnTopCloseRect{};
    D2D1_RECT_F m_btnMergeRect{};
    D2D1_RECT_F m_btnPinRect{};
    D2D1_RECT_F m_btnTranslateRect{};
    D2D1_RECT_F m_btnCanvasStyleRect{};
    D2D1_RECT_F m_btnViewTabRects[3]{};
    D2D1_RECT_F m_btnCopyTableRect{};
    D2D1_RECT_F m_btnCopyRect{};
    D2D1_RECT_F m_btnCloseRect{};

    // Selection & Interaction State
    TextPosition m_selAnchor{};
    TextPosition m_selCaret{};
    bool m_hasCaret = false;
    bool m_isSelectingText = false;
    bool m_hadSelectionOnMouseDown = false;
    POINT m_mouseDownPt{};

    bool m_draggingScrollbar = false;
    float m_scrollbarDragOffset = 0.0f;
    bool m_hoverScrollbar = false;
    bool m_draggingWindow = false;
    POINT m_dragStartScreenPt{};
    POINT m_windowStartPos{};

    int m_hoverLineCopyBtn = -1;
    int m_pressedLineCopyBtn = -1;
    bool m_pressedTopCloseBtn = false;
    bool m_pressedMergeBtn = false;
    bool m_pressedPinBtn = false;
    bool m_pressedTranslateBtn = false;
    bool m_pressedCanvasStyleBtn = false;
    int m_pressedViewTab = -1;
    bool m_pressedCopyTableBtn = false;
    bool m_pressedCopyBtn = false;
    bool m_pressedCloseBtn = false;

    bool m_hoverTopClose = false;
    bool m_hoverMerge = false;
    bool m_hoverPin = false;
    bool m_hoverTranslate = false;
    bool m_hoverCanvasStyle = false;
    int m_hoverViewTab = -1;
    bool m_hoverCopyTable = false;
    bool m_hoverCopy = false;
    bool m_hoverClose = false;
    int m_hoverLineIndex = -1;
    int m_copiedLineIndex = -1;
    bool m_copiedSelection = false;
    bool m_copiedWord = false;
    bool m_trackingMouse = false;
    bool m_updatingPlacement = false;
    bool m_hasAnchorRect = false;
    RECT m_anchorRect{};
    float m_currentAlpha = 0.0f;
    uint64_t m_showTime = 0;

    uint64_t m_copiedTime = 0;
    bool m_copySucceeded = false;
    bool m_isLoadingState = false;
    float m_loadingSpinAngle = 0.0f;
    uint64_t m_loadingStartTick = 0;
    std::wstring m_statusBadge;
    std::wstring m_statusDetail;
    D2D1_RECT_F m_statusBadgeRect{};
    bool m_hoverStatusBadge = false;
};

} // namespace tools3000::ocr
