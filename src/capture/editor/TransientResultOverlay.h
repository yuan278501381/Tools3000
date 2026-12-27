#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TransientResultOverlay — 独立原地无痕结果浮层（彻底解耦 PinWindow 贴图池）
//
// 职责:
//   1. 为「截图翻译（默认）」与「可选 OCR 原地无痕模式」提供完全游离于贴图池之外的
//      临时原地覆盖窗口（绝不进入 PinWindow::s_instances，不触发贴图隐藏/分组/全部关闭）；
//   2. 支持 0ms 原图↔译图瞬切 (Tab)、切换翻译语种、复制译文/选区、原位实景划字、
//      滚轮缩放、拖拽移动、Esc 秒散释放物理内存；
//   3. 通过严格 DIP 回调支持 0ms 无缝升格为常驻贴图 (onPinToDesktop) 或转入独立工作台
//      (onOpenInWorkbench)，全程零二次识别、零二次翻译；
//   4. 复用统一翻译执行管线 executeInPlaceTranslationPipeline，消除跨模块重复编排。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_TRANSIENTRESULTOVERLAY_H
#define TOOLS3000_CAPTURE_TRANSIENTRESULTOVERLAY_H

#include "capture/core/InPlaceTranslateEngine.h"
#include "capture/core/PinOcrTypes.h"
#include "core/utils/WindowImeGuard.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrResultWindow.h"

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>
#include <opencv2/core.hpp>

#include <atomic>
#include <cstdint>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

namespace tools3000::capture {

/// 单一事实源原位翻译管线输出（供 TransientResultOverlay 与 OcrResultWindow 共享）
struct InPlaceTranslationOutput {
    bool success = false;
    cv::Mat translatedImage;
    std::vector<TranslationParagraph> paragraphs;
    std::string translatedText;
    std::string effectiveTargetLang;
    std::string providerUsed;
    std::wstring providerShort;
    std::wstring providerDetail;
    std::wstring friendlyError;
};

/// 同步执行「OCR 块 -> 段落聚类 -> TranslationService -> 无痕原位渲染」完整管线（应在工作线程调用）
InPlaceTranslationOutput executeInPlaceTranslationPipeline(
    const cv::Mat& sourceImage,
    const std::vector<tools3000::ocr::OcrResult>& ocrLines,
    const std::vector<tools3000::ocr::OcrQrResult>& qrCodes,
    const std::string& targetLangOverride = {},
    const std::atomic<bool>* cancelFlag = nullptr,
    std::function<void(std::wstring)> onStageText = {});

class TransientResultOverlay : public std::enable_shared_from_this<TransientResultOverlay> {
public:
    enum class Mode : uint8_t {
        Translate = 0,  // 截图翻译默认：原地无痕原位译图浮层
        Ocr       = 1,  // 可选 OCR 原地无痕划字浮层
    };

    /// 升格为常驻贴图时交付给调用方的完整零重算快照
    struct PromotionSnapshot {
        cv::Mat sourceImage;
        POINT screenPos{0, 0};
        std::vector<tools3000::ocr::OcrResult> ocrLines;
        std::vector<tools3000::ocr::OcrQrResult> qrCodes;
        std::vector<tools3000::ocr::OcrEngineSource> engineSources;
        long long ocrElapsedMs = 0;
        cv::Mat translatedImage;
        std::vector<TranslationParagraph> translatedParagraphs;
        std::string targetLang;
        std::string providerUsed;
        std::wstring providerShort;
        std::wstring providerDetail;
        bool showingTranslation = false;
    };

    struct Callbacks {
        /// 0ms 无缝升格为常驻贴图（返回 true 后本无痕浮层自动销毁）
        std::function<bool(const PromotionSnapshot& snapshot)> onPinToDesktop;
        /// 0ms 转入独立原位工作台（返回 true 后本无痕浮层自动销毁）
        std::function<bool(const PromotionSnapshot& snapshot)> onOpenInWorkbench;
    };

    /// 创建并展示原地无痕浮层（自动执行 OCR/翻译；绝不写入 PinWindow 贴图池）
    static std::shared_ptr<TransientResultOverlay> create(
        const cv::Mat& sourceImage,
        const RECT& captureScreenRect,
        Mode mode,
        Callbacks callbacks = {},
        bool startAsyncWork = true);

    /// 已有识别结果时直接原地展示（避免二次 OCR）
    static std::shared_ptr<TransientResultOverlay> createWithRecognizedPage(
        const cv::Mat& sourceImage,
        const RECT& captureScreenRect,
        Mode mode,
        tools3000::ocr::OcrPageExtraction recognizedPage,
        Callbacks callbacks = {},
        bool autoTranslateIfTranslateMode = true);

    /// 当前活跃无痕浮层数量（独立于 PinWindow::count()）
    static size_t activeCount() noexcept;

    /// 关闭全部活跃无痕浮层
    static void closeAll();

    /// 插件卸载前排空全部后台工作线程并销毁浮层
    static void shutdownAll();

    void close();
    bool isAlive() const noexcept { return !m_closed.load(std::memory_order_acquire); }
    HWND hwnd() const noexcept { return m_hwnd; }
    Mode mode() const noexcept { return m_mode; }
    bool isShowingTranslation() const noexcept {
        return m_showingTranslation && !m_peekingOriginal && !m_translatedImageBgra.empty();
    }
    bool isPeekingOriginal() const noexcept { return m_peekingOriginal; }
    bool hasTranslation() const noexcept { return !m_translatedImageBgra.empty(); }
    bool isBusy() const noexcept { return m_busy.load(std::memory_order_acquire); }
    size_t ocrLineCount() const noexcept { return m_ocrLines.size(); }

    void toggleTranslationView();
    void setPeekOriginal(bool peeking);
    void triggerTranslate(const std::string& targetLangOverride = {});
    bool copyActiveText();
    bool copyTranslatedImage();
    bool saveTranslatedImage();
    bool saveTranslatedImageToPath(const std::wstring& filePath);
    bool promoteToPin();
    bool openInWorkbench();

    /// 无痕浮窗四周可抓拖外沿边框带基准宽度（DIP，SSOT）
    static constexpr float kWindowEdgeDragBandDip = 6.0f;

    /// 纯几何判定：判断客户区坐标是否应触发整浮窗拖动（0 Win32 副作用，供输入/光标与单测共用 SSOT）
    static bool shouldStartWindowDragAt(
        POINT clientPt,
        const D2D1_RECT_F& barRect,
        bool hitAnyBarButton,
        bool hitAnyTextBox,
        SIZE clientSize,
        float edgeBandPx,
        const D2D1_RECT_F* imageRect = nullptr) noexcept;

    /// 供测试注入预计算译图验证 0ms 切换与升格
    void injectTranslationForTest(cv::Mat translatedImage, std::string translatedText);

    /// 离屏真实 Direct2D 渲染导出（供单测与视觉验图）
    cv::Mat renderToBgraForTest(int width, int height);

    ~TransientResultOverlay();

private:
    TransientResultOverlay(const cv::Mat& sourceImage, const RECT& captureScreenRect,
                           Mode mode, Callbacks callbacks);

    bool initWindow();
    bool createResources();
    void discardResources();
    void releaseOverlayResources();
    bool ensureSurface(int width, int height);
    void releaseSurface();
    void uploadBitmaps();
    void layoutWindowForScale();
    void startOcrAndOptionalTranslate(bool runTranslateAfterOcr);
    void startTranslateTask(const std::string& targetLangOverride);
    PromotionSnapshot buildPromotionSnapshot() const;
    void showLanguageMenu(POINT screenPt);
    void updateHover(POINT clientPt);
    void triggerDeepOcrUpgrade();
    void pollDeepOcrDownload();
    void render(int retryDepth = 0);
    void renderToBoundTarget(int width, int height);
    int hitTestBarButton(POINT clientPt) const noexcept;
    LPCWSTR resolveCursorAt(POINT clientPt) const noexcept;
    int hitTestOcrLine(POINT clientPt) const noexcept;
    int hitTestQrCode(POINT clientPt) const noexcept;
    void updateMarqueeSelection();
    std::string selectedLinesTextUtf8() const;

    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static void registerInstance(const std::shared_ptr<TransientResultOverlay>& inst);
    static void unregisterInstance(TransientResultOverlay* inst);

    enum class ActionId : uint8_t {
        ToggleOrigTrans   = 0,
        TargetLang        = 1,
        Copy              = 2,
        TranslateNow      = 3,
        OpenWorkbench     = 4,
        PinToDesktop      = 5,
        Close             = 6,
        UpgradeDeepOcr    = 7,
        PeekOriginal      = 8,
        CopyTranslatedImg = 9,
        SaveTranslatedImg = 10,
    };

    struct BarButton {
        ActionId id;
        D2D1_RECT_F rect{};
        std::wstring label;
        std::wstring tooltip;
        bool active = false;
    };

    HWND m_hwnd = nullptr;
    HINSTANCE m_instance = nullptr;
    tools3000::core::WindowImeGuard m_imeGuard;
    Mode m_mode = Mode::Translate;
    Callbacks m_callbacks;
    RECT m_captureRect{};
    std::atomic<bool> m_closed{false};
    std::atomic<bool> m_busy{false};
    std::atomic<uint64_t> m_taskGen{0};
    std::shared_ptr<std::atomic<bool>> m_cancelFlag;

    cv::Mat m_sourceImageRaw;
    cv::Mat m_sourceImageBgra;
    cv::Mat m_translatedImageRaw;
    cv::Mat m_translatedImageBgra;
    std::vector<tools3000::ocr::OcrResult> m_ocrLines;
    std::vector<tools3000::ocr::OcrQrResult> m_ocrQrCodes;
    std::vector<tools3000::ocr::OcrEngineSource> m_ocrEngineSources;
    long long m_ocrElapsedMs = 0;
    std::vector<TranslationParagraph> m_translatedParagraphs;
    std::string m_translatedText;
    std::string m_targetLang;
    std::string m_providerUsed;
    std::wstring m_providerShort;
    std::wstring m_providerDetail;
    bool m_ocrDone = false;
    bool m_showingTranslation = false;
    bool m_peekingOriginal = false;
    bool m_holdingPeekBtn = false;
    bool m_holdingSpacePeek = false;
    bool m_waitingDeepOcrUpgrade = false;

    float m_dpiScale = 1.0f;
    float m_zoom = 1.0f;
    bool m_barOnTop = false;
    float m_spinAngle = 0.0f;
    std::wstring m_stageText;
    std::wstring m_noticeText;
    uint64_t m_noticeUntilTick = 0;

    D2D1_RECT_F m_imageRect{};
    D2D1_RECT_F m_barRect{};
    std::vector<BarButton> m_barButtons;
    int m_hoverBarIndex = -1;
    int m_pressedBarIndex = -1;
    int m_hoverLine = -1;
    int m_hoverQr = -1;
    std::vector<int> m_selectedLines;
    bool m_isMarqueeSelecting = false;
    POINT m_marqueeStart{};
    POINT m_marqueeCur{};
    bool m_draggingWindow = false;
    POINT m_dragStartScreen{};
    POINT m_windowStartPos{};
    bool m_trackingMouse = false;

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_btnFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_hintFormat;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_sourceBitmap;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_translatedBitmap;

    HDC m_screenDc = nullptr;
    HDC m_memoryDc = nullptr;
    HBITMAP m_bitmap = nullptr;
    HGDIOBJ m_previousBitmap = nullptr;
    void* m_pixels = nullptr;
    int m_surfaceWidth = 0;
    int m_surfaceHeight = 0;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_TRANSIENTRESULTOVERLAY_H
