#pragma once
#include "ocr/OcrEngine.h"
#include "ocr/OcrResultStyle.h"
#include "ocr/OcrResultViewMath.h"
#include "ocr/OcrTableReconstructor.h"
#include "ocr/OcrWorkbenchDocument.h"
#include "core/utils/WindowImeGuard.h"
#include <windows.h>
#include <opencv2/core.hpp>
#include <atomic>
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
    /// 每个译文块在原图坐标系中的位置 (box) 与译文文本 (text)，供双击命中内联编辑
    std::vector<OcrResult> translatedBlocks;
    /// 可选目标语种代码（如 "zh-CN" / "en"），供单块重渲染复用
    std::string targetLangCode;
    bool valid() const noexcept {
        return !translatedImage.empty() || !translatedText.empty();
    }
};

/// OCR 工作台右侧文本区「译文 / 原文」切换与缓存失效纯状态机（Issue #463，零 Win32 依赖）
struct OcrTextPaneTranslationState {
    bool showingTranslated = false;
    bool inFlight = false;
    uint64_t requestId = 0;
    std::string originalSnapshot;
    std::string translatedText;
    std::wstring targetLangLabel;

    void reset() noexcept {
        showingTranslated = false;
        inFlight = false;
        ++requestId;
        originalSnapshot.clear();
        translatedText.clear();
        targetLangLabel.clear();
    }

    bool hasFreshCacheFor(std::string_view currentOriginalUtf8) const noexcept {
        return !translatedText.empty() &&
               !originalSnapshot.empty() &&
               originalSnapshot == currentOriginalUtf8;
    }

    static bool canReuseWorkbenchTranslation(std::string_view currentOriginalUtf8,
                                             std::string_view immutableOriginalRawUtf8,
                                             bool documentModifiedFromOriginal,
                                             std::string_view workbenchTranslatedText) noexcept {
        if (workbenchTranslatedText.empty()) return false;
        if (!documentModifiedFromOriginal) return true;
        return !immutableOriginalRawUtf8.empty() && currentOriginalUtf8 == immutableOriginalRawUtf8;
    }

    uint64_t beginRequest(std::string sourceSnapshotUtf8) {
        inFlight = true;
        originalSnapshot = std::move(sourceSnapshotUtf8);
        return ++requestId;
    }

    bool isCurrentRequest(uint64_t id) const noexcept {
        return inFlight && id == requestId;
    }

    bool completeRequest(uint64_t id,
                         std::string newTranslatedText,
                         std::wstring newTargetLangLabel) {
        if (!isCurrentRequest(id)) return false;
        inFlight = false;
        if (newTranslatedText.empty()) return false;
        translatedText = std::move(newTranslatedText);
        targetLangLabel = std::move(newTargetLangLabel);
        showingTranslated = true;
        return true;
    }

    bool failRequest(uint64_t id) noexcept {
        if (!isCurrentRequest(id)) return false;
        inFlight = false;
        return true;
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

    /// 「文本」模式下将当前文本面板有效文本贴为桌面文字卡片贴图回调（严格 DIP 解耦，零依赖 PinWindow）
    std::function<bool(const std::wstring& text, const RECT& windowRect)> onPinTextToDesktop;

    /// 窗内一键原位翻译异步请求回调（调用方完成后务必调用 deliver）
    using TranslateDeliverFn = std::function<void(bool ok, OcrWorkbenchTranslation result, std::wstring errorMsg)>;
    std::function<void(uint64_t requestId, const std::string& targetLangCode, TranslateDeliverFn deliver)> onRequestTranslate;

    /// 文本区就地纯文本翻译异步请求回调（不重绘底图，支持手动编辑/合并段落/纯文本模式）
    using TextTranslateDeliverFn = std::function<void(
        bool ok, std::string translatedText, std::wstring targetLangLabel, std::wstring errorMsg)>;
    std::function<void(
        uint64_t requestId,
        const std::string& sourceTextUtf8,
        const std::string& targetLangCode,
        TextTranslateDeliverFn deliver)> onRequestTranslateText;

    /// 高精度离线模型就绪后的原图重新识别回调（调用方在后台线程识别完成后于 UI 线程调用 deliver 交付新载荷）
    using ReRecognizeDeliverFn = std::function<void(OcrWorkbenchPayload refreshed)>;
    std::function<void(ReRecognizeDeliverFn deliver)> onRequestReRecognize;

    /// 朗读当前选中文本或全文回调
    std::function<void(const std::string& textUtf8)> onRequestSpeakTts;

    /// 选中词直达独立翻译窗查词或默认搜索引擎搜索回调
    std::function<void(const std::string& textUtf8)> onRequestLookupOrSearch;

    /// 窗内二次框选局部 ROI 重识回调
    using RoiReRecognizeDeliverFn = std::function<void(bool ok, std::vector<OcrResult> roiLines, std::string roiText)>;
    std::function<void(const cv::Mat& roiImage, RoiReRecognizeDeliverFn deliver)> onRequestRoiReRecognize;

    /// 一键多模态 VLM 识图回调（公式 / 复杂表 / 手写 / 竖排）
    using VlmOcrDeliverFn = std::function<void(bool ok, std::string markdownText, std::string provider, std::string error)>;
    std::function<void(const cv::Mat& image, int vlmMode, VlmOcrDeliverFn deliver)> onRequestVlmOcr;

    /// WM_DROPFILES 文件拖放进工作台直接识字回调
    std::function<void(const std::wstring& imageFilePath)> onDroppedImageFile;

    /// 点击译图译文块修改译文并 0ms 局部重渲染回调
    std::function<cv::Mat(const cv::Mat& currentTranslatedImg, const cv::Mat& sourceImg,
                          size_t blockIndex, const std::string& newTranslatedText)> onEditTranslatedBlock;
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

    /// 原位画布字符级划选坐标（UTF-32 码点索引）
    struct CanvasCharPos {
        int line = -1;
        size_t charIdx = 0;

        bool isValid() const noexcept { return line >= 0; }
        bool operator==(const CanvasCharPos& other) const noexcept {
            return line == other.line && charIdx == other.charIdx;
        }
        bool operator!=(const CanvasCharPos& other) const noexcept {
            return !(*this == other);
        }
        bool operator<(const CanvasCharPos& other) const noexcept {
            return line != other.line ? line < other.line : charIdx < other.charIdx;
        }
    };

    /// 工作台最近 20 条历史识别快照
    struct OcrHistorySnapshot {
        cv::Mat sourceImageRaw;
        std::vector<OcrResult> lines;
        std::vector<OcrQrResult> qrCodes;
        std::vector<OcrEngineSource> engineSources;
        std::string fullText;
        std::wstring statusBadge;
        std::wstring statusDetail;
        std::wstring timestampLabel;
        OcrWorkbenchTranslation translation;
    };

    static constexpr size_t kMaxHistorySnapshots = 20;

    /// 纯函数：OCR 文本净化（去除空行 / 折叠行内多余空白）
    static std::string cleanOcrText(std::string_view input, bool stripBlankLines, bool collapseSpaces);

    /// 纯函数：OCR 文本正则查找替换（ECMAScript 正则，非法表达式安全返回原文并置 outOk=false）
    static std::string regexReplaceOcrText(std::string_view input,
                                           std::string_view pattern,
                                           std::string_view replacement,
                                           bool& outOk);

    /// 纯函数：判断拖入文件路径是否为受支持的图片格式 (.png/.jpg/.jpeg/.bmp/.webp/.tif/.tiff)
    static bool isSupportedDroppedImagePath(const std::wstring& path) noexcept;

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

    /// 开启一次异步加载展示会话并返回单调递增令牌；用户关闭加载窗 (hide/cleanup) 或新任务覆写后旧令牌立即失效
    uint64_t beginLoadingSession() noexcept;

    /// 查询指定加载会话令牌是否仍然有效（防止用户已取消/关闭加载窗后异步 OCR 完成强行重弹窗口与滞留 GDI DIB）
    bool isLoadingSessionActive(uint64_t token) const noexcept;

    void reloadTheme();

    const std::wstring& statusBadge() const noexcept { return m_statusBadge; }
    const std::wstring& statusDetail() const noexcept { return m_statusDetail; }

    // 视图模式与原位工作台控制
    void setViewMode(OcrViewMode mode, bool persist = true);
    OcrViewMode viewMode() const noexcept { return m_viewMode; }
    void setInPlaceStyle(OcrInPlaceStyle style, bool persist = true);
    OcrInPlaceStyle inPlaceStyle() const noexcept { return m_inPlaceStyle; }
    bool hasWorkbenchImage() const noexcept { return !m_sourceImageBgra.empty(); }
    bool hasDetectedTable() const noexcept { return m_document.hasTable(); }
    OcrTableGrid effectiveTableSnapshot() const { return m_document.buildEffectiveTable(); }
    bool hasTranslation() const noexcept { return m_translation.valid(); }
    bool isShowingTranslated() const noexcept { return m_showingTranslated && m_translation.valid(); }
    bool isTranslating() const noexcept { return m_translatingInFlight; }
    const std::vector<OcrResult>& translatedBlocksSnapshot() const noexcept { return m_translation.translatedBlocks; }
    const std::string& translationTargetLangCode() const noexcept { return m_translation.targetLangCode; }
    bool triggerInWindowTranslate(const std::string& targetLangCode = {});
    bool toggleShowTranslated();
    bool canUseTextPaneTranslate() const noexcept {
        return static_cast<bool>(m_onRequestTranslateText) ||
               static_cast<bool>(m_onRequestTranslate) ||
               !m_translation.translatedText.empty() ||
               !m_textPaneTrans.translatedText.empty() ||
               m_textPaneTrans.inFlight;
    }
    /// 次级文本工具栏是否应展示独立「译文」胶囊：仅「对照 (Split)」页保留，「文本 (Text)」页由顶栏主按钮承接以消除冗余
    bool hasTextSubBarTranslatePill() const noexcept {
        return effectiveViewMode() == OcrViewMode::Split && canUseTextPaneTranslate();
    }
    bool isTextPaneShowingTranslated() const noexcept { return m_textPaneTrans.showingTranslated; }
    bool isTextPaneTranslating() const noexcept { return m_textPaneTrans.inFlight; }
    const OcrTextPaneTranslationState& textPaneTranslationState() const noexcept { return m_textPaneTrans; }
    bool toggleTextPaneTranslation(const std::string& targetLangCode = {});
    bool exitTextPaneTranslationToOriginal(bool showNotice = true);
    std::string effectiveCopyTextUtf8() const;
    bool triggerPinToDesktop();
    bool triggerPinTextToDesktop();
    /// 顶栏上下文感知主操作：原位/对照走图像翻译与图像贴图；文本页走纯文本原地翻译与贴为文本卡片
    bool triggerTopBarTranslate(const std::string& targetLangCode = {});
    bool triggerTopBarPin();
    std::wstring resolveTopBarTranslateLabel(bool chinese) const;
    std::wstring resolveTopBarPinLabel(bool chinese) const;
    bool hasRenderedTextTranslatePillForTest() const noexcept;
    bool copyTableIfAvailable();
    bool copyTableMarkdownIfAvailable();
    bool exportTableCsvWithDialog();
    bool exportTableCsvToPath(const std::wstring& filePath);
    bool copyTranslatedText();
    bool copyTranslatedImage();
    bool saveTranslatedImage();
    bool saveTranslatedImageToPath(const std::wstring& filePath);
    bool isPeekingOriginal() const noexcept { return m_peekingOriginal; }
    void setPeekOriginal(bool peeking);

    // 原位画布字符级划选、ROI 局部重识、VLM / TTS / 查词 / 拖放 / 历史 / 译文块内联编辑
    bool hasCanvasCharSelection() const noexcept {
        return m_canvasSelAnchor.isValid() && m_canvasSelCaret.isValid() &&
               m_canvasSelAnchor != m_canvasSelCaret && !m_ocrLines.empty();
    }
    void setCanvasCharSelection(CanvasCharPos anchor, CanvasCharPos caret);
    void clearCanvasCharSelection() noexcept;
    CanvasCharPos canvasSelAnchor() const noexcept { return m_canvasSelAnchor; }
    CanvasCharPos canvasSelCaret() const noexcept { return m_canvasSelCaret; }
    std::string selectAndCopyCanvasWordAt(POINT clientPt);

    void setRoiSelectMode(bool enabled);
    bool isRoiSelectMode() const noexcept { return m_roiSelectMode; }
    bool triggerRoiReRecognize(const cv::Rect& imageRoi);

    bool triggerVlmOcr(int vlmMode = 0);
    bool isVlmInFlight() const noexcept { return m_vlmInFlight; }
    bool triggerSpeakTts();
    bool triggerLookupOrSearch();
    bool handleDroppedImageFile(const std::wstring& imageFilePath);

    size_t historyCount() const noexcept { return m_history.size(); }
    int currentHistoryIndex() const noexcept { return m_currentHistoryIndex; }
    bool switchToHistory(size_t index);
    void clearHistory();

    bool beginEditTranslatedBlock(size_t blockIndex);
    bool commitEditTranslatedBlock(const std::string& newTranslatedText);
    bool commitEditTranslatedBlock();
    void cancelEditTranslatedBlock();
    int editingTranslatedBlockIndex() const noexcept { return m_editingTranslatedBlockIdx; }
    const OcrWorkbenchTranslation& currentTranslation() const noexcept { return m_translation; }

    // 文本净化与轻量查找替换
    bool applyTextCleanup(bool stripBlankLines, bool collapseSpaces);
    bool applyChineseScriptConvert();
    bool copyCleanText();
    bool applyRegexReplace(const std::string& pattern, const std::string& replacement);
    void toggleFindReplaceBar(bool visible);
    bool isFindReplaceBarVisible() const noexcept { return m_findReplaceVisible; }
    bool isTextInputActive() const noexcept {
        return m_hasCaret || (m_findReplaceVisible && !hasRowSelection()) || m_editingTranslatedBlockIdx >= 0;
    }
    void syncImeState(bool force = false) noexcept;

    // 高精度离线 OCR 一键引导（非打断式底栏胶囊 + 原位进度 + 下载完成自动重新识别）
    bool isDeepOcrGuideVisible() const;
    bool triggerDeepOcrUpgrade();
    void dismissDeepOcrGuide();
    D2D1_RECT_F deepOcrGuideRect() const noexcept { return m_btnDeepGuideRect; }
    void selectInPlaceLine(int index, bool append = false);
    const std::vector<int>& selectedInPlaceLines() const noexcept { return m_selectedCanvasLines; }
    std::string selectedInPlaceTextUtf8() const;
    int textRowForInPlaceLine(int index) const noexcept;
    std::vector<int> textRowsForInPlaceLine(int index) const;
    std::vector<int> inPlaceLinesForTextRow(int textRow) const;

    // 段落智能合并、事务级撤销/重做/还原原文、双击选词与微调编辑接口
    void setMergeParagraphs(bool enabled);
    bool isMergeParagraphsEnabled() const noexcept { return m_document.isMergeParagraphsEnabled(); }
    const std::string& defaultLineBreakMode() const noexcept { return m_document.defaultLineBreakMode(); }
    bool undoEdit();
    bool redoEdit();
    bool restoreOriginalText();
    bool canUndoEdit() const noexcept { return m_document.canUndo(); }
    bool canRedoEdit() const noexcept { return m_document.canRedo(); }
    bool canRestoreOriginalText() const noexcept { return m_document.canRestoreOriginal(); }
    std::string selectAndCopyWordAt(TextPosition pos);
    void insertTextAtCaret(const std::wstring& text);
    void deleteBackwardAtCaret();
    void deleteForwardAtCaret();
    const std::string& currentTextUtf8() const noexcept { return m_document.textUtf8(); }
    const OcrWorkbenchDocument& document() const noexcept { return m_document; }

    // 窗口控制（最小化 / 最大化-还原 / 恢复自适应居中）与左侧原图缩放平移接口
    bool isMaximized() const noexcept { return m_isMaximized; }
    void setMaximized(bool maximized);
    void toggleMaximizeRestore() { setMaximized(!m_isMaximized); }
    void minimizeWindow();
    void resetSavedWindowSizeToAdaptive();

    float canvasZoom() const noexcept { return m_canvasZoom; }
    float canvasPanX() const noexcept { return m_canvasPanX; }
    float canvasPanY() const noexcept { return m_canvasPanY; }
    void setCanvasZoomAndPan(float newZoom, const POINT* anchorClientPt = nullptr);
    void zoomCanvasByFactor(float factor, const POINT* anchorClientPt = nullptr) {
        setCanvasZoomAndPan(OcrResultViewMath::stepZoom(m_canvasZoom, factor), anchorClientPt);
    }
    void resetCanvasView();
    OcrCanvasZoomBarLayout canvasZoomBarLayout() const noexcept { return m_canvasZoomBar; }

    // 文本选区与测试内省接口
    HWND hwnd() const noexcept { return m_hwnd; }
    float currentScale() const noexcept { return m_scale; }
    float currentAlpha() const noexcept { return m_currentAlpha; }
    D2D1_RECT_F topMinimizeButtonRect() const noexcept { return m_btnTopMinRect; }
    D2D1_RECT_F topMaximizeButtonRect() const noexcept { return m_btnTopMaxRect; }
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

    // 行号列整行选中、行级键盘微调与一键整行删除（对标 VS Code / Sublime 行编辑体验）
    bool hasRowSelection() const noexcept {
        return m_selectedRowAnchor >= 0 && m_selectedRowEnd >= 0 && !m_lines.empty();
    }
    int selectedRowStart() const noexcept;
    int selectedRowEnd() const noexcept;
    int selectedRowAnchor() const noexcept { return hasRowSelection() ? m_selectedRowAnchor : -1; }
    int selectedRowFocus() const noexcept { return hasRowSelection() ? m_selectedRowEnd : -1; }
    std::string selectedRowsTextUtf8() const;
    void selectRow(int rowIndex, bool extendRange = false);
    void moveRowSelection(int delta, bool extendRange = false);
    void clearRowSelection() noexcept;
    bool deleteSelectedRows();
    bool deleteCurrentOrSelectedLines();

    bool isFooterHintSingleLine(float clientWidth) const;

    /// 离屏真实 Direct2D 渲染导出为 BGRA 图像（供单测与视觉验图门禁使用）
    cv::Mat renderToBgraForTest(int width, int height);
    bool hasAllocatedSurfaceForTest() const noexcept {
        return m_bitmap != nullptr || m_memoryDc != nullptr || m_screenDc != nullptr;
    }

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
    static constexpr float kBaseShadowInset = 6.0f;
    void updatePlacement(bool isModeSwitch = false);
    void persistWindowGeometryDelta(int startX, int startY, int startW, int startH);
    float effectiveShadowInset() const noexcept {
        return OcrResultViewMath::effectiveShadowInset(kBaseShadowInset, m_scale, m_isMaximized);
    }
    float effectiveCornerRadius() const noexcept {
        return OcrResultViewMath::effectiveCornerRadius(OcrResultStyle::BaseCornerRadius, m_scale, m_isMaximized);
    }
    float effectivePadding() const noexcept {
        return OcrResultViewMath::effectiveWindowPadding(OcrResultStyle::BasePadding, kBaseShadowInset, m_scale, m_isMaximized);
    }
    float effectiveHeaderHeight() const noexcept {
        return OcrResultViewMath::effectiveHeaderHeight(OcrResultStyle::BaseHeaderHeight, kBaseShadowInset, m_scale, m_isMaximized);
    }
    float effectiveFooterHeight() const noexcept {
        return OcrResultViewMath::effectiveFooterHeight(OcrResultStyle::BaseFooterHeight, kBaseShadowInset, m_scale, m_isMaximized);
    }
    bool shouldShowCanvasZoomBar() const noexcept {
        return hasWorkbenchImage() && effectiveViewMode() != OcrViewMode::Text && !m_isLoadingState;
    }
    float canvasBottomPanClearance() const noexcept {
        return shouldShowCanvasZoomBar() ? (OcrResultViewMath::kZoomBarBottomPanClearanceBase * m_scale) : 0.0f;
    }
    void clampCurrentCanvasPan() noexcept;
    void executeCanvasZoomBarButton(OcrZoomBarButton btn);
    enum class WorkbenchActionId : uint8_t {
        HistoryMenu = 0,
        RoiReOcr = 1,
        VlmOcr = 2,
        SpeakTts = 3,
        LookupSearch = 4,
        CopyTranslatedImg = 5,
        SaveTranslatedImg = 6,
        CopyTableMd = 7,
        ExportTableCsv = 8,
        StripBlankLines = 9,
        CollapseSpaces = 10,
        CleanCopy = 11,
        ToggleFindReplace = 12,
        ExecuteReplace = 13,
        CloseFindReplace = 14,
        ConvertChineseScript = 15,
        UndoEdit = 16,
        RedoEdit = 17,
        RestoreOriginal = 18,
        ToggleTextTranslation = 19,
    };

    struct ActionPill {
        WorkbenchActionId id;
        D2D1_RECT_F rect{};
        std::wstring label;
        bool active = false;
        bool enabled = true;
        std::wstring tooltip;
    };

    void computePaneRects(int clientW, int clientH,
                          D2D1_RECT_F& outCanvasPane,
                          D2D1_RECT_F& outTextPane) const noexcept;
    bool hasContextToolbar() const noexcept;
    float contextToolbarHeight() const noexcept;
    float textSubBarHeight(float paneWidth = 0.0f) const noexcept;
    bool computeImageDestRect(const D2D1_RECT_F& canvasPane,
                              D2D1_RECT_F& outImageRect,
                              float& outImgScale) const noexcept;
    D2D1_RECT_F mapImageRectToCanvas(const cv::Rect& box,
                                     const D2D1_RECT_F& imgDestRect,
                                     float imgScale) const noexcept;
    cv::Rect mapCanvasRectToImage(const D2D1_RECT_F& canvasRect,
                                  const D2D1_RECT_F& imgDestRect,
                                  float imgScale) const noexcept;
    int hitTestCanvasOcrLine(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept;
    CanvasCharPos hitTestCanvasCharPosition(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept;
    int hitTestTranslatedBlock(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept;
    int hitTestCanvasQrCode(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept;
    int hitTestActionPill(POINT clientPt) const noexcept;
    void executeActionPill(WorkbenchActionId id, const D2D1_RECT_F& pillRect);
    void showHistoryPopupMenu(POINT screenPt);
    void pushCurrentSnapshotToHistory();
    void updateMarqueeCanvasSelection(const D2D1_RECT_F& canvasPane);
    void scrollTextLineIntoView(int lineIdx);
    void renderContextToolbar(int width, float topY, bool chinese);
    void renderTextSubToolbar(const D2D1_RECT_F& textPaneArea, bool chinese);
    void renderCanvasPane(const D2D1_RECT_F& canvasPane, bool chinese);
    void renderInlineBlockEditor(const D2D1_RECT_F& canvasPane, bool chinese);
    bool handleInlineOrFindKeyDown(WPARAM wParam, bool control);
    bool handleInlineOrFindChar(wchar_t ch, bool control);
    std::string resolveActiveFocusTextUtf8() const;
    void resetWorkbenchRuntimeState(bool clearCallbacks);
    void resetTextPaneTranslationState() noexcept;
    void clearPressedInteractionState() noexcept;
    void refreshTextPaneAfterSwap();
    void enterTextPaneTranslatedDocument(bool reuseCachedDoc);
    void applyTextPaneTranslateResult(uint64_t reqId,
                                      bool ok,
                                      std::string translatedText,
                                      std::wstring targetLangLabel,
                                      std::wstring errorMsg);
    void setTransientNotice(std::wstring notice, uint64_t durationMs = 2200ULL);
    void rebuildTextLayout();
    void resetResultText(const std::string& text, OcrTextSource source);
    std::string formatActiveMergedModeForSelection(const std::string& rawUtf8) const;
    void moveCaretVertical(int lineDelta, bool extendSelection);
    void moveCaretLineEdge(bool toEnd, bool extendSelection);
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
    OcrWorkbenchDocument m_document;
    std::vector<LineItem> m_lines;

    // 独立原位工作台状态
    OcrViewMode m_viewMode = OcrViewMode::InPlace;
    OcrInPlaceStyle m_inPlaceStyle = OcrInPlaceStyle::Overlay;
    cv::Mat m_sourceImageRaw;
    cv::Mat m_translatedImageRaw;
    cv::Mat m_sourceImageBgra;
    cv::Mat m_translatedImageBgra;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_sourceBitmap;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_translatedBitmap;
    std::vector<OcrResult> m_ocrLines;
    std::vector<OcrQrResult> m_ocrQrCodes;
    OcrWorkbenchTranslation m_translation;
    bool m_showingTranslated = false;
    bool m_peekingOriginal = false;
    bool m_translatingInFlight = false;
    uint64_t m_translateRequestId = 0;
    OcrTextPaneTranslationState m_textPaneTrans;
    OcrWorkbenchDocument m_textPaneOriginalDocument;
    OcrWorkbenchDocument m_textPaneTranslatedDocument;
    std::wstring m_transientNotice;
    uint64_t m_transientNoticeUntil = 0;
    float m_canvasZoom = 1.0f;
    float m_canvasPanX = 0.0f;
    float m_canvasPanY = 0.0f;
    int m_hoverCanvasLine = -1;
    int m_hoverTranslatedBlock = -1;
    int m_hoverCanvasQr = -1;
    std::vector<int> m_selectedCanvasLines;
    CanvasCharPos m_canvasSelAnchor{};
    CanvasCharPos m_canvasSelCaret{};
    bool m_isCanvasCharSelecting = false;
    bool m_canvasDragMoved = false;
    int m_canvasMouseDownLine = -1;
    bool m_canvasMouseDownCtrl = false;
    bool m_isMarqueeSelecting = false;
    POINT m_marqueeStartPt{};
    POINT m_marqueeCurPt{};

    // 局部 ROI 二次框选重识
    bool m_roiSelectMode = false;
    bool m_isDrawingRoi = false;
    bool m_roiRecognizeInFlight = false;
    uint64_t m_roiRequestId = 0;
    POINT m_roiStartPt{};
    POINT m_roiCurPt{};

    // VLM 多模态识图
    bool m_vlmInFlight = false;
    uint64_t m_vlmRequestId = 0;

    // 译图译文块双击内联编辑
    int m_editingTranslatedBlockIdx = -1;
    std::wstring m_inlineEditText;
    size_t m_inlineEditCaret = 0;
    bool m_inlineEditSelectAll = false;
    D2D1_RECT_F m_inlineEditBoxRect{};

    // 轻量查找/正则替换浮层输入条
    bool m_findReplaceVisible = false;
    int m_findFocusField = 0; // 0=findPattern, 1=replaceText
    std::wstring m_findPatternWide;
    std::wstring m_replaceTextWide;
    D2D1_RECT_F m_findInputRect{};
    D2D1_RECT_F m_replaceInputRect{};

    // 工作台最近 20 条识别历史快照
    std::vector<OcrHistorySnapshot> m_history;
    int m_currentHistoryIndex = -1;
    bool m_restoringFromHistory = false;

    // 统一上下文动作胶囊（历史 / 局部重识 / AI 识图 / 朗读 / 查词 / 复制保存译图 / MD & CSV / 文本净化）
    std::vector<ActionPill> m_actionPills;
    int m_hoverActionPill = -1;
    int m_pressedActionPill = -1;

    // DIP 外部注入回调
    std::function<bool(const RECT&, const OcrWorkbenchTranslation*)> m_onPinToDesktop;
    std::function<bool(const std::wstring&, const RECT&)> m_onPinTextToDesktop;
    std::function<void(uint64_t, const std::string&, OcrWorkbenchPayload::TranslateDeliverFn)> m_onRequestTranslate;
    std::function<void(uint64_t, const std::string&, const std::string&, OcrWorkbenchPayload::TextTranslateDeliverFn)>
        m_onRequestTranslateText;
    std::function<void(OcrWorkbenchPayload::ReRecognizeDeliverFn)> m_onRequestReRecognize;
    std::function<void(const std::string&)> m_onRequestSpeakTts;
    std::function<void(const std::string&)> m_onRequestLookupOrSearch;
    std::function<void(const cv::Mat&, OcrWorkbenchPayload::RoiReRecognizeDeliverFn)> m_onRequestRoiReRecognize;
    std::function<void(const cv::Mat&, int, OcrWorkbenchPayload::VlmOcrDeliverFn)> m_onRequestVlmOcr;
    std::function<void(const std::wstring&)> m_onDroppedImageFile;
    std::function<cv::Mat(const cv::Mat&, const cv::Mat&, size_t, const std::string&)> m_onEditTranslatedBlock;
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
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_monoFormat;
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
    D2D1_RECT_F m_btnTopMinRect{};
    D2D1_RECT_F m_btnTopMaxRect{};
    D2D1_RECT_F m_btnTopCloseRect{};
    OcrCanvasZoomBarLayout m_canvasZoomBar{};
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

    // 左侧行号列整行选中态（与字符级选区互斥，支持 Shift 连选、拖拽行号扫选、↑/↓ 移动与 Backspace/Delete 顺延删行）
    int m_selectedRowAnchor = -1;
    int m_selectedRowEnd = -1;
    bool m_isSelectingRows = false;
    bool m_hoverLineIndexCol = false;

    bool m_draggingScrollbar = false;
    float m_scrollbarDragOffset = 0.0f;
    bool m_hoverScrollbar = false;
    bool m_draggingWindow = false;
    bool m_dragPendingUnmaximize = false;
    RECT m_dragMaximizedRect{};
    POINT m_dragStartScreenPt{};
    POINT m_windowStartPos{};
    bool m_isMaximized = false;
    bool m_hasRestoreRect = false;
    RECT m_restoreRect{};

    bool m_isPanningCanvas = false;
    bool m_panningWithMiddleBtn = false;
    bool m_panDragMoved = false;
    bool m_spacePanKeyHeld = false;
    POINT m_panStartPt{};
    float m_panStartX = 0.0f;
    float m_panStartY = 0.0f;

    int m_hoverLineCopyBtn = -1;
    int m_pressedLineCopyBtn = -1;
    bool m_pressedTopMinBtn = false;
    bool m_pressedTopMaxBtn = false;
    bool m_pressedTopCloseBtn = false;
    OcrZoomBarButton m_pressedZoomBarBtn = OcrZoomBarButton::None;
    bool m_pressedMergeBtn = false;
    bool m_pressedPinBtn = false;
    bool m_pressedTranslateBtn = false;
    bool m_pressedCanvasStyleBtn = false;
    int m_pressedViewTab = -1;
    bool m_pressedCopyTableBtn = false;
    bool m_pressedCopyBtn = false;
    bool m_pressedCloseBtn = false;

    bool m_hoverTopMin = false;
    bool m_hoverTopMax = false;
    bool m_hoverTopClose = false;
    OcrZoomBarButton m_hoverZoomBarBtn = OcrZoomBarButton::None;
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
    int m_moveStartX = 0;
    int m_moveStartY = 0;
    int m_resizeStartW = 0;
    int m_resizeStartH = 0;
    bool m_hasAnchorRect = false;
    RECT m_anchorRect{};
    float m_currentAlpha = 0.0f;
    uint64_t m_showTime = 0;

    uint64_t m_copiedTime = 0;
    bool m_copySucceeded = false;
    bool m_isLoadingState = false;
    std::atomic<uint64_t> m_loadingSessionGeneration{0};
    float m_loadingSpinAngle = 0.0f;
    uint64_t m_loadingStartTick = 0;
    std::wstring m_statusBadge;
    std::wstring m_statusDetail;
    D2D1_RECT_F m_statusBadgeRect{};
    bool m_hoverStatusBadge = false;
    tools3000::core::WindowImeGuard m_imeGuard;
};

} // namespace tools3000::ocr
