#pragma once
#include <windows.h>
#include <string>
#include <vector>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

namespace tools3000::ocr {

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

    bool initialize();
    void cleanup();

    void showResult(const std::string& text, const RECT* anchorRect = nullptr,
                    const std::wstring& statusBadge = {},
                    const std::wstring& statusDetail = {});
    /// 仅当结果窗当前可见且处于等待识别状态时，更新慢路径进度提示（如进入低置信度精修），绝不覆盖已出结果
    void updateLoadingStatus(const std::string& statusText, const std::wstring& statusBadge = {});
    void reloadTheme();

    const std::wstring& statusBadge() const noexcept { return m_statusBadge; }
    const std::wstring& statusDetail() const noexcept { return m_statusDetail; }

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
    float scrollY() const noexcept { return m_scrollY; }
    float maxScroll() const noexcept { return m_maxScroll; }
    size_t lineCount() const noexcept { return m_lines.size(); }
    bool hasSelection() const noexcept;
    std::string selectedTextUtf8() const;
    void setSelectionRange(TextPosition anchor, TextPosition caret);
    void selectAll();
    void clearSelection();
    void copySelectionOrAll();
    bool isFooterHintSingleLine(float clientWidth) const;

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
    void updatePlacement();
    void rebuildTextLayout();
    void syncFullTextFromLines();
    void pushEditUndo();
    bool undoEdit();
    bool deleteSelectionInternal();
    void updateHover(POINT point);
    void copyAll();
    void copyLine(int lineIndex);
    void hide();
    void render(int retryDepth = 0);

    bool computeScrollbarMetrics(int clientWidth, int clientHeight,
                                 D2D1_RECT_F& outTrackRect,
                                 D2D1_RECT_F& outThumbRect) const;
    D2D1_RECT_F computeLineCopyButtonRect(int lineIndex, int clientWidth) const;
    TextPosition hitTestTextPosition(POINT clientPt) const;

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
    bool m_mergeParagraphs = false;
    bool m_editedSinceModeSwitch = false;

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
    bool m_pressedCopyBtn = false;
    bool m_pressedCloseBtn = false;

    bool m_hoverTopClose = false;
    bool m_hoverMerge = false;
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
