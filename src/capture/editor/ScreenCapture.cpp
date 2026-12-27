// ─────────────────────────────────────────────────────────────────────────────
// ScreenCapture.cpp — 屏幕截图核心引擎实现
//
// 截图方案:
//   - 主方案: BitBlt GDI 截图（兼容性最好）
//   - 使用 OpenCV 编码/解码图像
//   - 剪贴板: CF_DIB + CF_BITMAP 双格式写入
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/ScreenCapture.h"
#include "capture/core/CaptureFilenameTemplate.h"
#include "capture/core/MarkupEngine.h"
#include "capture/core/MarkupSidecarStore.h"
#include "core/i18n/UiI18n.h"
#include "capture/core/ClipboardUtils.h"
#include "capture/core/WatermarkRenderer.h"
#include "capture/core/CaptureBackend.h"
#include "capture/core/CursorOverlay.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "capture/editor/CaptureOverlay.h"
#include "capture/core/CaptureInteractionPolicy.h"
#include "core/logger/Logger.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/stats/StatsManager.h"
#include "core/utils/TraceId.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/WinUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/DpiUtils.h"
#include "core/config/ConfigManager.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrResultWindow.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/editor/ScrollCaptureOverlay.h"
#include "capture/editor/ScrollCaptureEditorOverlay.h"
#include "capture/pin/PinWindow.h"
#include "capture/pin/PinBorderChromeWindow.h"
#include "capture/core/CaptureHistory.h"
#include "capture/editor/OcrPresentationCoordinator.h"
#include "capture/core/CaptureFeedbackSound.h"
#include <commdlg.h>
#include <dwmapi.h>
#include <objidl.h>
#include <gdiplus.h>
#pragma comment(lib, "gdiplus.lib")
#include <array>
#include <algorithm>
#include <cmath>
#include <cwctype>
#include "capture/core/ShortcutHintOverlay.h"
#include "common/AtomicFile.h"

#include <opencv2/opencv.hpp>
#include <chrono>
#include <iomanip>
#include <sstream>
#include <filesystem>
#include <fstream>
#include <thread>

namespace tools3000::capture {

namespace {
void releaseScrollCaptureWorkingSet() {
    tools3000::core::WinUtils::trimWorkingSet();
}

bool useChineseCaptureToast() {
    return tools3000::core::isUiLanguageChinese();
}

thread_local const ForegroundWindowMeta* t_overrideCaptureSourceMeta = nullptr;

struct ScopedCaptureSourceMeta {
    const ForegroundWindowMeta* prev = nullptr;
    explicit ScopedCaptureSourceMeta(const ForegroundWindowMeta* current) noexcept
        : prev(t_overrideCaptureSourceMeta) {
        t_overrideCaptureSourceMeta = current;
    }
    ~ScopedCaptureSourceMeta() noexcept {
        t_overrideCaptureSourceMeta = prev;
    }
};

CaptureOptions loadDefaultCaptureOptionsFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    CaptureOptions opts;
    const std::string fmt = cfg.get<std::string>("/capture/format", "png");
    if (fmt == "jpg" || fmt == "jpeg") opts.format = ImageFormat::JPEG;
    else if (fmt == "webp") opts.format = ImageFormat::WebP;
    else if (fmt == "bmp") opts.format = ImageFormat::BMP;
    else opts.format = ImageFormat::PNG;
    opts.quality = std::clamp(cfg.get<int>("/capture/quality", 90), 1, 100);
    opts.copyToClipboard = cfg.get<bool>("/capture/copyToClipboard", true);
    opts.saveToFile = cfg.get<bool>("/capture/saveToFile", true);
    opts.savePath.clear(); // 留空以触发文件名模板引擎按实际来源窗口实时求值
    opts.showCrosshair = cfg.get<bool>("/capture/showCrosshair", false);
    opts.autoDetectWindow = cfg.get<bool>("/capture/autoDetectWindow", true);
    opts.showShortcutHints = cfg.get<bool>("/capture/showShortcutHints", true);
    opts.autoBypassFullscreen = cfg.get<bool>("/capture/autoBypassFullscreen", true);
    opts.includeCursor = cfg.get<bool>("/capture/includeCursor", false);
    opts.recordHistory = true;
    opts.filenameTemplate = cfg.get<std::string>("/capture/filenameTemplate", "Tools3000_{datetime}");
    const int configuredDelay = cfg.get<int>(
        "/capture/captureDelaySeconds", cfg.get<int>("/capture/delaySeconds", 3));
    opts.captureDelaySeconds = std::clamp(configuredDelay, 1, 10);
    return opts;
}

void addRoundedRectPath(Gdiplus::GraphicsPath& path, float x, float y, float w, float h, float r) {
    const float d = (std::min)(r * 2.0f, (std::min)(w, h));
    if (d <= 0.5f) {
        path.AddRectangle(Gdiplus::RectF(x, y, w, h));
        return;
    }
    path.AddArc(x, y, d, d, 180.0f, 90.0f);
    path.AddArc(x + w - d, y, d, d, 270.0f, 90.0f);
    path.AddArc(x + w - d, y + h - d, d, d, 0.0f, 90.0f);
    path.AddArc(x, y + h - d, d, d, 90.0f, 90.0f);
    path.CloseFigure();
}

} // namespace

// ─────────────────────────────────────────────────────────────────────────────
// 延时静态截图轻量无边框不抢焦圆形倒计时控制器
// ─────────────────────────────────────────────────────────────────────────────

struct ScreenCapture::DelayedCaptureController {
    static constexpr wchar_t kClassName[] = L"Tools3000_DelayedCaptureCountdown";
    static constexpr UINT_PTR kTimerTickId = 0x5D10;
    static constexpr UINT_PTR kTimerTriggerId = 0x5D11;
    static constexpr UINT kTickIntervalMs = 33;
    static constexpr UINT kDwmFlushDelayMs = 20;

    ScreenCapture* owner = nullptr;
    HWND hwnd = nullptr;
    uint64_t generation = 0;
    int totalSeconds = 3;
    std::chrono::steady_clock::time_point startTime{};
    CaptureOptions pendingOptions{};
    float dpiScale = 1.0f;
    int winWidth = 228;
    int winHeight = 68;
    bool awaitingCaptureTrigger = false;

    explicit DelayedCaptureController(ScreenCapture* sc) : owner(sc) {}
    ~DelayedCaptureController() { destroyWindow(); }

    static void registerWindowClass(HINSTANCE hInst) {
        static std::atomic<bool> registered{false};
        if (registered.load(std::memory_order_acquire)) return;
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = &DelayedCaptureController::wndProc;
        wc.hInstance = hInst;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kClassName;
        RegisterClassExW(&wc);
        registered.store(true, std::memory_order_release);
    }

    void destroyWindow() {
        if (hwnd) {
            HWND target = hwnd;
            hwnd = nullptr;
            KillTimer(target, kTimerTickId);
            KillTimer(target, kTimerTriggerId);
            ShowWindow(target, SW_HIDE);
            SetWindowLongPtrW(target, GWLP_USERDATA, 0);
            DestroyWindow(target);
        }
        awaitingCaptureTrigger = false;
    }

    bool start(HINSTANCE hInst, const CaptureOptions& opts, int delaySeconds, uint64_t gen) {
        destroyWindow();
        initializeMarkupTextRenderer();

        HINSTANCE inst = hInst ? hInst : GetModuleHandleW(nullptr);
        registerWindowClass(inst);

        generation = gen;
        totalSeconds = std::clamp(delaySeconds, 1, 30);
        pendingOptions = opts;
        awaitingCaptureTrigger = false;
        startTime = std::chrono::steady_clock::now();

        POINT cursor{};
        GetCursorPos(&cursor);
        HMONITOR hMon = tools3000::core::dpi::monitorAtPoint(cursor);
        dpiScale = tools3000::core::WinUtils::getUiScaleForMonitor(hMon);
        const RECT work = tools3000::core::dpi::workArea(hMon);

        winWidth = tools3000::core::dpi::scaleMetric(232, dpiScale);
        winHeight = tools3000::core::dpi::scaleMetric(68, dpiScale);
        const int topMargin = tools3000::core::dpi::scaleMetric(26, dpiScale);
        const int x = work.left + ((work.right - work.left) - winWidth) / 2;
        const int y = work.top + topMargin;

        hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            kClassName,
            nullptr,
            WS_POPUP,
            x, y, winWidth, winHeight,
            nullptr, nullptr, inst, this);
        if (!hwnd) {
            LOG_ERROR("Failed to create delayed capture countdown window, error={}", GetLastError());
            return false;
        }

        // 双保险：Win10 2004+ 底层将倒计时窗彻底从屏幕捕获合成中剔除，绝不入画
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);

        renderFrame(static_cast<double>(totalSeconds) * 1000.0);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, winWidth, winHeight,
                     SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER);
        SetTimer(hwnd, kTimerTickId, kTickIntervalMs, nullptr);
        return true;
    }

    void renderFrame(double remainingMs) {
        if (!hwnd || !IsWindow(hwnd)) return;

        const double totalMs = (std::max)(1000.0, static_cast<double>(totalSeconds) * 1000.0);
        const float progress = std::clamp(static_cast<float>(remainingMs / totalMs), 0.0f, 1.0f);
        const int displaySec = (std::max)(1, static_cast<int>(std::ceil(remainingMs / 1000.0)));

        HDC screenDc = GetDC(nullptr);
        if (!screenDc) return;
        HDC memDc = CreateCompatibleDC(screenDc);
        if (!memDc) {
            ReleaseDC(nullptr, screenDc);
            return;
        }

        BITMAPINFO bmi{};
        bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi.bmiHeader.biWidth = winWidth;
        bmi.bmiHeader.biHeight = -winHeight;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        void* bits = nullptr;
        HBITMAP bmp = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
        if (!bmp || !bits) {
            if (bmp) DeleteObject(bmp);
            DeleteDC(memDc);
            ReleaseDC(nullptr, screenDc);
            return;
        }
        std::memset(bits, 0, static_cast<size_t>(winWidth) * static_cast<size_t>(winHeight) * 4u);
        HGDIOBJ prevBmp = SelectObject(memDc, bmp);

        {
            // 使用 PixelFormat32bppPARGB 直接绑定至 32-bit DIBSection 内存，
            // 输出原生预乘 Alpha 的 BGRA 像素，完美匹配 UpdateLayeredWindow (AC_SRC_ALPHA) 且零暗边
            Gdiplus::Bitmap targetBmp(
                winWidth, winHeight, winWidth * 4, PixelFormat32bppPARGB, static_cast<BYTE*>(bits));
            Gdiplus::Graphics g(&targetBmp);
            g.SetSmoothingMode(Gdiplus::SmoothingModeHighQuality);
            g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHighQuality);
            g.SetTextRenderingHint(Gdiplus::TextRenderingHintAntiAliasGridFit);

            const bool dark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
            const auto accent = tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();
            const BYTE ar = static_cast<BYTE>(std::clamp(std::lround(accent.r * 255.0f), 0L, 255L));
            const BYTE ag = static_cast<BYTE>(std::clamp(std::lround(accent.g * 255.0f), 0L, 255L));
            const BYTE ab = static_cast<BYTE>(std::clamp(std::lround(accent.b * 255.0f), 0L, 255L));

            const float s = dpiScale;
            const float pad = 4.0f * s;
            const float cardX = pad;
            const float cardY = pad;
            const float cardW = static_cast<float>(winWidth) - pad * 2.0f;
            const float cardH = static_cast<float>(winHeight) - pad * 2.0f;
            const float radius = cardH * 0.5f;

            // 柔和底部投影
            Gdiplus::GraphicsPath shadowPath;
            addRoundedRectPath(shadowPath, cardX, cardY + 2.0f * s, cardW, cardH, radius);
            Gdiplus::SolidBrush shadowBrush(Gdiplus::Color(dark ? 90 : 48, 0, 0, 0));
            g.FillPath(&shadowBrush, &shadowPath);

            // 微晶玻璃胶囊主体
            Gdiplus::GraphicsPath cardPath;
            addRoundedRectPath(cardPath, cardX, cardY, cardW, cardH, radius);
            Gdiplus::SolidBrush bgBrush(dark
                ? Gdiplus::Color(236, 20, 24, 34)
                : Gdiplus::Color(242, 250, 252, 255));
            g.FillPath(&bgBrush, &cardPath);

            Gdiplus::Pen borderPen(dark
                ? Gdiplus::Color(68, 255, 255, 255)
                : Gdiplus::Color(46, 15, 23, 42), 1.0f * s);
            g.DrawPath(&borderPen, &cardPath);

            // 左侧圆形倒计时进度环
            const float ringRadius = 18.0f * s;
            const float ringCx = cardX + 12.0f * s + ringRadius;
            const float ringCy = cardY + cardH * 0.5f;
            const Gdiplus::RectF ringRect(
                ringCx - ringRadius, ringCy - ringRadius,
                ringRadius * 2.0f, ringRadius * 2.0f);

            Gdiplus::Pen trackPen(dark
                ? Gdiplus::Color(56, 255, 255, 255)
                : Gdiplus::Color(36, 15, 23, 42), 3.2f * s);
            g.DrawEllipse(&trackPen, ringRect);

            Gdiplus::Pen arcPen(Gdiplus::Color(255, ar, ag, ab), 3.4f * s);
            arcPen.SetStartCap(Gdiplus::LineCapRound);
            arcPen.SetEndCap(Gdiplus::LineCapRound);
            const float sweep = (std::max)(4.0f, 360.0f * progress);
            g.DrawArc(&arcPen, ringRect, -90.0f, sweep);

            // 圆环中央清晰剩余秒数
            const std::wstring secStr = std::to_wstring(displaySec);
            Gdiplus::FontFamily sansFamily(L"Segoe UI");
            Gdiplus::Font secFont(&sansFamily, 15.0f * s, Gdiplus::FontStyleBold, Gdiplus::UnitPixel);
            Gdiplus::SolidBrush primaryTextBrush(dark
                ? Gdiplus::Color(255, 248, 250, 252)
                : Gdiplus::Color(255, 15, 23, 42));
            Gdiplus::StringFormat centerFmt;
            centerFmt.SetAlignment(Gdiplus::StringAlignmentCenter);
            centerFmt.SetLineAlignment(Gdiplus::StringAlignmentCenter);
            g.DrawString(secStr.c_str(), -1, &secFont, ringRect, &centerFmt, &primaryTextBrush);

            // 右侧主标题与取消提示
            const float textLeft = ringCx + ringRadius + 12.0f * s;
            const float textWidth = (std::max)(20.0f, cardX + cardW - 14.0f * s - textLeft);
            const std::wstring titleText = tools3000::core::trW(L"延时截图", L"Delayed Capture");
            const std::wstring hintText = tools3000::core::trW(L"按 Esc 取消", L"Press Esc to cancel");

            Gdiplus::FontFamily uiFamily(L"Microsoft YaHei UI");
            const Gdiplus::FontFamily* activeFamily = uiFamily.IsAvailable() ? &uiFamily : &sansFamily;
            Gdiplus::Font titleFont(activeFamily, 13.5f * s, Gdiplus::FontStyleBold, Gdiplus::UnitPixel);
            Gdiplus::Font hintFont(activeFamily, 11.5f * s, Gdiplus::FontStyleRegular, Gdiplus::UnitPixel);
            Gdiplus::SolidBrush secondaryTextBrush(dark
                ? Gdiplus::Color(196, 203, 213, 225)
                : Gdiplus::Color(186, 71, 85, 105));

            Gdiplus::StringFormat leftFmt;
            leftFmt.SetAlignment(Gdiplus::StringAlignmentNear);
            leftFmt.SetLineAlignment(Gdiplus::StringAlignmentCenter);
            leftFmt.SetTrimming(Gdiplus::StringTrimmingEllipsisCharacter);
            leftFmt.SetFormatFlags(Gdiplus::StringFormatFlagsNoWrap);

            const Gdiplus::RectF titleRect(textLeft, cardY + 10.0f * s, textWidth, 20.0f * s);
            const Gdiplus::RectF hintRect(textLeft, cardY + 32.0f * s, textWidth, 18.0f * s);
            g.DrawString(titleText.c_str(), -1, &titleFont, titleRect, &leftFmt, &primaryTextBrush);
            g.DrawString(hintText.c_str(), -1, &hintFont, hintRect, &leftFmt, &secondaryTextBrush);
        }

        SIZE wndSize{winWidth, winHeight};
        POINT srcPt{0, 0};
        BLENDFUNCTION blend{};
        blend.BlendOp = AC_SRC_OVER;
        blend.SourceConstantAlpha = 255;
        blend.AlphaFormat = AC_SRC_ALPHA;
        UpdateLayeredWindow(hwnd, screenDc, nullptr, &wndSize, memDc, &srcPt, 0, &blend, ULW_ALPHA);

        SelectObject(memDc, prevBmp);
        DeleteObject(bmp);
        DeleteDC(memDc);
        ReleaseDC(nullptr, screenDc);
    }

    void handleTick() {
        if (!owner || owner->m_delayedCaptureGen.load(std::memory_order_acquire) != generation) {
            destroyWindow();
            return;
        }
        if ((GetAsyncKeyState(VK_ESCAPE) & 0x8000) != 0) {
            LOG_INFO("Delayed capture cancelled via Esc");
            owner->cancelDelayedCapture();
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstr(L"已取消延时截图", L"Delayed capture cancelled")});
            return;
        }

        const double elapsedMs = std::chrono::duration<double, std::milli>(
            std::chrono::steady_clock::now() - startTime).count();
        const double totalMs = static_cast<double>(totalSeconds) * 1000.0;
        const double remainingMs = totalMs - elapsedMs;
        if (remainingMs > 16.0) {
            renderFrame(remainingMs);
            return;
        }

        // 归零瞬间立刻隐藏倒计时窗并预留约 1 帧 DWM 合成时间，再精准冻屏拉起截图选区
        if (hwnd) {
            KillTimer(hwnd, kTimerTickId);
            ShowWindow(hwnd, SW_HIDE);
            awaitingCaptureTrigger = true;
            SetTimer(hwnd, kTimerTriggerId, kDwmFlushDelayMs, nullptr);
        }
    }

    void handleTriggerCapture() {
        if (!owner) {
            destroyWindow();
            return;
        }
        const bool stillCurrent =
            (owner->m_delayedCaptureGen.load(std::memory_order_acquire) == generation);
        CaptureOptions opts = pendingOptions;
        destroyWindow();
        if (!stillCurrent) {
            return;
        }
        owner->m_delayedCaptureActive.store(false, std::memory_order_release);
        LOG_INFO("Delayed capture countdown finished, launching capture overlay");
        owner->startCapture(opts);
    }

    static LRESULT CALLBACK wndProc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
        DelayedCaptureController* self = nullptr;
        if (msg == WM_NCCREATE) {
            auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
            self = reinterpret_cast<DelayedCaptureController*>(cs->lpCreateParams);
            SetWindowLongPtrW(h, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        } else {
            self = reinterpret_cast<DelayedCaptureController*>(GetWindowLongPtrW(h, GWLP_USERDATA));
        }

        switch (msg) {
            case WM_MOUSEACTIVATE:
                return MA_NOACTIVATEANDEAT;
            case WM_NCHITTEST:
                return HTTRANSPARENT;
            case WM_ERASEBKGND:
                return 1;
            case WM_TIMER:
                if (self) {
                    if (wp == kTimerTickId) {
                        self->handleTick();
                        return 0;
                    }
                    if (wp == kTimerTriggerId) {
                        self->handleTriggerCapture();
                        return 0;
                    }
                }
                break;
            case WM_NCDESTROY:
                if (self && self->hwnd == h) {
                    self->hwnd = nullptr;
                }
                break;
            default:
                break;
        }
        return DefWindowProcW(h, msg, wp, lp);
    }
};

ScreenCapture::ScreenCapture() = default;
ScreenCapture::~ScreenCapture() {
    cancelDelayedCapture();
    m_delayedController.reset();
}

ScreenCapture& ScreenCapture::instance() {
    static ScreenCapture inst;
    return inst;
}

bool ScreenCapture::initialize(HINSTANCE hInstance) {
    m_hInstance = hInstance;

    // 初始化截图覆盖层
    auto& overlay = CaptureOverlay::instance();
    overlay.initialize(hInstance);
    overlay.setClosedCallback([this]() { m_capturing.store(false); });
    overlay.setCallback([this](const CaptureRegion& region, const cv::Mat& markedImage,
                               const CaptureCompletion& completion) {
        tools3000::core::TraceId::Scope scope;
        CaptureResult result;
        result.region = region;
        result.imageWidth = markedImage.cols;
        result.imageHeight = markedImage.rows;

        const CaptureOptions activeOpts = m_capturing.load(std::memory_order_acquire)
            ? m_activeOptions
            : loadDefaultCaptureOptionsFromConfig();
        const auto decision = resolveCaptureDeliveryDecision(activeOpts, completion);
        const bool isZh = useChineseCaptureToast();

        // 底片纯净、出口压印：内存直达回调（如 OCR）使用无水印原图 markedImage，保存文件与复制剪贴板自动压印企业/品牌水印
        const bool needsExportWatermark = !markedImage.empty() &&
            (decision.shouldSaveExplicitly || decision.shouldSaveAutomatically ||
             decision.shouldCopyToClipboard || decision.shouldPromptSaveAsFallback);
        const cv::Mat deliverableImage = needsExportWatermark
            ? WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(markedImage)
            : markedImage;
        const bool deliverableMatchesMarked =
            (!deliverableImage.empty() && deliverableImage.data == markedImage.data);

        const bool wantsSave = (decision.shouldSaveExplicitly || decision.shouldSaveAutomatically) && !deliverableImage.empty();
        const auto saveFormat = decision.shouldSaveExplicitly ? completion.format : activeOpts.format;
        const bool isQuickSave = (completion.action == CaptureCompletionAction::QuickSave);

        // 单次极速 PNG 编码复用管线 + 剪贴板优先交付时序：
        // - 默认 copyAsDropFile == false 时，剪贴板写入完全不依赖磁盘文件：
        //   先写入剪贴板 -> 立即调用 onReadyToHideOverlay() 隐藏遮罩并归还前台焦点 -> 再执行自动落盘与历史入库，
        //   确保用户看到遮罩消失瞬间按下 Ctrl+V 时新截图 100% 已就绪，彻底消灭手速快于写盘/写剪贴板的粘贴失败竞态；
        // - 仅当显式另存为、关闭了剪贴板复制、或显式开启 CF_HDROP 且保存 PNG 时，才在写剪贴板前先落盘。
        std::vector<uint8_t> sharedPngBytes;
        const bool needsSharedPng =
            !deliverableImage.empty() &&
            (decision.shouldCopyToClipboard || (wantsSave && saveFormat == ImageFormat::PNG));
        if (needsSharedPng) {
            sharedPngBytes = encodeImage(deliverableImage, ImageFormat::PNG, activeOpts.quality);
        }

        const bool wantDropFile = tools3000::core::ConfigManager::instance().get<bool>(
            kCaptureCopyAsDropFileConfigKey, false);
        const bool saveBeforeClipboard =
            wantsSave &&
            (decision.shouldSaveExplicitly ||
             !decision.shouldCopyToClipboard ||
             (wantDropFile && saveFormat == ImageFormat::PNG));
        bool deliverySoundPlayed = false;
        auto performDiskSave = [&]() {
            std::vector<uint8_t> nonPngEncoded;
            const std::vector<uint8_t>* encodedPtr = &sharedPngBytes;
            if (saveFormat != ImageFormat::PNG) {
                nonPngEncoded = encodeImage(deliverableImage, saveFormat, activeOpts.quality);
                encodedPtr = &nonPngEncoded;
            }
            if (encodedPtr && !encodedPtr->empty()) {
                const std::string path = decision.shouldSaveExplicitly
                    ? completion.filePath
                    : activeOpts.savePath.empty()
                        ? generateSavePath(saveFormat, completion.sourceApp, completion.windowTitle,
                                           deliverableImage.cols, deliverableImage.rows)
                        : activeOpts.savePath;
                const bool flushToDisk = decision.shouldSaveExplicitly;
                result.filePath = saveToFile(*encodedPtr, path, saveFormat, flushToDisk);
                if (!result.filePath.empty() && !deliverySoundPlayed) {
                    deliverySoundPlayed = playCaptureFeedbackSound(isQuickSave
                        ? CaptureFeedbackCue::QuickSave
                        : CaptureFeedbackCue::Save);
                }
                if (decision.shouldSaveExplicitly) {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        result.filePath.empty()
                            ? (tools3000::core::trWCstrFor(isZh, L"截图保存失败", L"Failed to save screenshot"))
                            : (tools3000::core::trWCstrFor(isZh, L"截图已保存", L"Screenshot saved"))});
                }
            }
        };

        if (!decision.shouldCopyToClipboard && completion.onReadyToHideOverlay) {
            completion.onReadyToHideOverlay();
        }

        if (saveBeforeClipboard) {
            performDiskSave();
        }

        // 复制到剪贴板：仅在显式复制 (Copy) 或用户开启了 copyToClipboard 时写入，绝不在关闭开关或快捷键 OCR 时污染剪贴板
        const bool replaceSameBase =
            !completion.baseGroupKey.empty() && MarkupSidecarStore::isReplaceBaseClipboardPolicy();
        bool copiedOk = false;
        bool scheduledRetry = false;
        if (decision.shouldCopyToClipboard && !deliverableImage.empty()) {
            const std::wstring widePath = tools3000::core::WinUtils::utf8ToWstring(result.filePath);
            int padX = (deliverableImage.cols > region.width && region.width > 0) ? (deliverableImage.cols - region.width) / 2 : 0;
            int padY = (deliverableImage.rows > region.height && region.height > 0) ? (deliverableImage.rows - region.height) / 2 : 0;
            const std::vector<uint8_t>* preEncoded = sharedPngBytes.empty() ? nullptr : &sharedPngBytes;
            copiedOk = copyToClipboard(
                deliverableImage, widePath, &region, padX, padY, preEncoded,
                completion.baseGroupKey, replaceSameBase);
            // 剪贴板写入完成（无论成功或准备重试）后立即隐藏遮罩并归还焦点，绝不让自动落盘拖慢用户 Ctrl+V！
            if (completion.onReadyToHideOverlay) {
                completion.onReadyToHideOverlay();
            }
            if (copiedOk && !deliverySoundPlayed) {
                deliverySoundPlayed = playCaptureFeedbackSound(isQuickSave
                    ? CaptureFeedbackCue::QuickSave
                    : CaptureFeedbackCue::Copy);
            }
            if (!isQuickSave) {
                if (copiedOk) {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        tools3000::core::trWCstrFor(isZh, L"截图已复制到剪贴板", L"Screenshot copied to clipboard")});
                } else {
                    LOG_WARN("ScreenCapture: failed to copy captured image to clipboard (recordedHistory={}); scheduling retry",
                             decision.shouldRecordHistory);
                    scheduledRetry = true;
                    scheduleClipboardCopyRetry(
                        deliverableImage, widePath, &region, padX, padY, sharedPngBytes,
                        decision.shouldRecordHistory, /*emitSuccessToast=*/true,
                        completion.baseGroupKey, replaceSameBase);
                }
            } else if (!copiedOk) {
                scheduledRetry = true;
                scheduleClipboardCopyRetry(
                    deliverableImage, widePath, &region, padX, padY, sharedPngBytes,
                    decision.shouldRecordHistory, /*emitSuccessToast=*/false,
                    completion.baseGroupKey, replaceSameBase);
            }
        }
        (void)scheduledRetry;

        if (completion.onReadyToHideOverlay) {
            completion.onReadyToHideOverlay();
        }

        if (wantsSave && !saveBeforeClipboard) {
            performDiskSave();
        }

        // 单一水印导出事实源：使用与剪贴板/磁盘完全一致的同一份 deliverableImage 作为 Sidecar Hash Key
        if (needsExportWatermark &&
            !deliverableImage.empty() &&
            !completion.sidecarCleanBase.empty() &&
            (!completion.sidecarElements.empty() || replaceSameBase)) {
            (void)MarkupSidecarStore::saveSidecarAndPruneIfReplaceBase(
                deliverableImage,
                completion.sidecarCleanBase,
                completion.sidecarElements,
                replaceSameBase);
        }
        if (isQuickSave) {
            if (result.filePath.empty()) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"截图保存失败", L"Failed to save screenshot")});
            } else if (copiedOk) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"截图已保存并复制到剪贴板", L"Screenshot saved and copied to clipboard")});
            } else {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"截图已保存", L"Screenshot saved")});
            }
        } else if (!decision.shouldCopyToClipboard &&
                   !decision.shouldSaveExplicitly &&
                   decision.shouldSaveAutomatically &&
                   !decision.shouldInvokeMemoryCallback) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                result.filePath.empty()
                    ? (tools3000::core::trWCstrFor(isZh, L"截图保存失败", L"Failed to save screenshot"))
                    : (tools3000::core::trWCstrFor(isZh, L"截图已保存", L"Screenshot saved"))});
        } else if (!decision.shouldCopyToClipboard &&
                   !decision.shouldSaveExplicitly &&
                   !decision.shouldSaveAutomatically &&
                   !decision.shouldInvokeMemoryCallback) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                decision.shouldRecordHistory
                    ? (tools3000::core::trWCstrFor(isZh, L"截图已完成（已存入历史）", L"Screenshot completed (saved to history)"))
                    : (tools3000::core::trWCstrFor(isZh, L"截图已完成", L"Screenshot completed"))});
        }

        if (decision.shouldRecordHistory) {
            const std::vector<uint8_t>* historyPreEncoded =
                (deliverableMatchesMarked && !sharedPngBytes.empty()) ? &sharedPngBytes : nullptr;
            CaptureHistory::instance().push(
                markedImage, region, result.filePath, historyPreEncoded,
                completion.sourceApp, completion.windowTitle);
        }

        result.success = true;
        LOG_INFO("截图完成: {}x{}", result.imageWidth, result.imageHeight);

        if (decision.shouldInvokeMemoryCallback && !markedImage.empty()) {
            activeOpts.onImageCaptured(markedImage, region);
        }

        if (m_callback) m_callback(result);
    });

    overlay.setOcrCallback([this](const CaptureRegion& region, const cv::Mat& cropped) {
        runOcrOnCapturedImage(region, cropped);
    });

    overlay.setTranslateCallback([](const CaptureRegion& region, const cv::Mat& cropped) {
        dispatchTranslatedCapture(region, cropped);
    });

    ScrollCapture::instance().setProgressCallback([](const cv::Mat& preview, int frameCount) {
        ScrollCaptureOverlay::instance().updatePreview(preview, frameCount);
    });
    ScrollCapture::instance().setCompletionCallback([this](const ScrollCaptureResult& result) {
        tools3000::core::TraceId::Scope scope;
        tools3000::core::MainThreadDispatcher::instance().post([] {
            ShortcutHintOverlay::instance().hide();
            ScrollCaptureOverlay::instance().hide();
        });
        if (result.cancelled || result.action == ScrollFinishAction::Cancelled) {
            releaseScrollCaptureWorkingSet();
            return;
        }
        if (!result.success || result.stitchedImage.empty()) {
            LOG_ERROR("长截图失败: {}", result.errorMessage);
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                useChineseCaptureToast()
                    ? L"长截图失败，请重试"
                    : L"Scrolling capture failed, please retry"});
            releaseScrollCaptureWorkingSet();
            return;
        }

        // Smartisan 零切屏流：默认 Confirm / Copy / Pin / SaveAs / QuickSave 均按实时胶片舱原位裁切结果直接秒交付；
        // 点击「标注」携带完整原图与当前四边裁切坐标打开全功能精修工作台；点击「OCR」直接将裁切后长图送入 OCR 识别窗口。
        if (result.action == ScrollFinishAction::Ocr) {
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_scroll");
            cv::Mat ocrImg = result.stitchedImage.clone();
            tools3000::core::MainThreadDispatcher::instance().post([this, ocrImg = std::move(ocrImg)]() mutable {
                POINT cur{};
                GetCursorPos(&cur);
                const HMONITOR mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
                const RECT work = tools3000::core::dpi::workArea(mon);
                const int workW = (std::max)(1, static_cast<int>(work.right - work.left));
                const int workH = (std::max)(1, static_cast<int>(work.bottom - work.top));
                const int anchorW = (std::min)(ocrImg.cols, (std::max)(320, workW / 2));
                const int anchorH = (std::min)(ocrImg.rows, (std::max)(240, workH / 2));
                CaptureRegion reg{};
                reg.x = static_cast<int>(work.left) + (workW - anchorW) / 2;
                reg.y = static_cast<int>(work.top) + (workH - anchorH) / 2;
                reg.width = anchorW;
                reg.height = anchorH;
                runOcrOnCapturedImage(reg, ocrImg);
            });
            return;
        }

        if (result.action == ScrollFinishAction::Annotate) {
            cv::Mat stitchedCopy = result.stitchedImage.clone();
            const int frames = result.frameCount;
            const ScrollCropRange initialCrop{
                result.cropTopRow,
                result.cropBottomRow > 0 ? result.cropBottomRow : result.stitchedImage.rows,
                result.cropLeftCol,
                result.cropRightCol > 0 ? result.cropRightCol : result.stitchedImage.cols
            };
            tools3000::core::MainThreadDispatcher::instance().post([this, stitchedCopy, frames, initialCrop]() {
                if (initialCrop.isModified(stitchedCopy.cols, stitchedCopy.rows)) {
                    ScrollCaptureEditorOverlay::instance().setPendingInitialCropRange(initialCrop);
                }
                const bool opened = ScrollCaptureEditorOverlay::instance().show(
                    stitchedCopy, frames,
                    [this](const cv::Mat& editedImg, ScrollFinishAction finalAction, int outFrames) {
                        if (finalAction == ScrollFinishAction::Cancelled || editedImg.empty()) {
                            releaseScrollCaptureWorkingSet();
                            return;
                        }
                        finishScrollCaptureDelivery(editedImg, static_cast<int>(finalAction), outFrames);
                    });
                if (!opened) {
                    finishScrollCaptureDelivery(stitchedCopy, static_cast<int>(ScrollFinishAction::Confirm), frames);
                }
            });
            return;
        }

        finishScrollCaptureDelivery(result.stitchedImage, static_cast<int>(result.action), result.frameCount);
    });

    LOG_INFO("截图引擎已初始化");
    return true;
}

void ScreenCapture::runOcrOnCapturedImage(const CaptureRegion& region, const cv::Mat& cropped) {
    if (cropped.empty()) return;
    const bool isZh = useChineseCaptureToast();
    const uint64_t myGen = m_ocrGeneration.fetch_add(1, std::memory_order_acq_rel) + 1;
    m_ocrRunning.store(true, std::memory_order_release);

    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool shiftHeld = (GetKeyState(VK_SHIFT) < 0);
    const OcrCapturePresentation presentation = shiftHeld
        ? OcrCapturePresentation::SilentCopy
        : loadOcrCapturePresentation(cfg);

    cv::Mat img = cropped.clone();
    CaptureRegion capturedReg = region;
    RECT anchorRc{
        capturedReg.x,
        capturedReg.y,
        capturedReg.x + (std::max)(1, capturedReg.width),
        capturedReg.y + (std::max)(1, capturedReg.height)
    };

    if (presentation == OcrCapturePresentation::Ephemeral) {
        m_ocrRunning.store(false, std::memory_order_release);
        TransientResultOverlay::create(
            img, anchorRc, TransientResultOverlay::Mode::Ocr,
            buildTransientOverlayCallbacks(), /*startAsyncWork=*/true);
        return;
    }

    const bool usePin = (presentation == OcrCapturePresentation::Pin);
    const bool useWorkbench = (presentation == OcrCapturePresentation::Workbench);
    const bool showResultWindow = useWorkbench ||
        (usePin && cfg.get<bool>("/ocr/showResultWindow", true));

    std::weak_ptr<PinWindow> weakLivePin;
    if (usePin) {
        auto livePin = PinWindow::create(
            img, capturedReg.x, capturedReg.y, 0.0f, {}, {}, {}, /*autoStartLiveOcr=*/false);
        if (livePin) {
            livePin->setOcrInFlightForTest(true);
            if (livePin->hwnd() && IsWindow(livePin->hwnd())) {
                GetWindowRect(livePin->hwnd(), &anchorRc);
                InvalidateRect(livePin->hwnd(), nullptr, FALSE);
            }
            weakLivePin = livePin;
        }
    }

    const uint64_t loadingSessionToken = (useWorkbench || showResultWindow)
        ? tools3000::ocr::OcrResultWindow::instance().beginLoadingSession()
        : 0;
    if (useWorkbench) {
        tools3000::ocr::OcrResultWindow::instance().showWorkbenchLoading(img, &anchorRc);
    } else if (showResultWindow) {
        tools3000::ocr::OcrResultWindow::instance().showResult(
            tools3000::core::trUtf8CstrFor(isZh, "正在识别...", "Recognizing..."),
            &anchorRc, {}, {}, tools3000::ocr::OcrTextSource::Loading);
    } else if (!usePin) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"正在识别...", L"Recognizing...")});
    }

    const DWORD startClipSeq = GetClipboardSequenceNumber();
    std::string traceId = tools3000::core::TraceId::current();
    m_ocrWorker.startChained([this, img = std::move(img),
                              weakLivePin, anchorRc, presentation, usePin, useWorkbench,
                              showResultWindow, loadingSessionToken,
                              myGen, startClipSeq, traceId]() mutable {
        if (m_ocrGeneration.load(std::memory_order_acquire) != myGen) {
            if (weakLivePin.lock()) {
                tools3000::core::MainThreadDispatcher::instance().post([weakLivePin]() {
                    if (auto stalePin = weakLivePin.lock()) {
                        stalePin->setOcrInFlightForTest(false);
                    }
                });
            }
            return;
        }

        tools3000::core::TraceId::setCurrent(traceId);
        const bool zh = useChineseCaptureToast();
        std::string displayText;
        auto source = tools3000::ocr::OcrTextSource::Notice;
        bool recognizedNonEmpty = false;
        bool copiedToClipboard = false;
        bool recognitionFailed = false;
        tools3000::ocr::OcrPageExtraction page;
        try {
            page = tools3000::ocr::OcrEngine::instance().extractPage(img);
            auto result = tools3000::ocr::collectOcrPageText(
                page.lines, page.qrCodes, /*trailingCrlf=*/true);
            if (!result.text.empty()) {
                recognizedNonEmpty = true;
                const auto& ocrCfg = tools3000::core::ConfigManager::instance();
                const bool shouldCopy = shouldCopyOcrResultToClipboard(
                    presentation,
                    ocrCfg.get<bool>("/ocr/copyResult", true));
                if (m_ocrGeneration.load(std::memory_order_acquire) == myGen && shouldCopy) {
                    const DWORD nowClipSeq = GetClipboardSequenceNumber();
                    if (startClipSeq == 0 || nowClipSeq == startClipSeq) {
                        copiedToClipboard = tools3000::ocr::copyOcrTextToClipboard(
                            result.text, result.source, &page.lines);
                    } else {
                        LOG_INFO("ScreenCapture: skipped late OCR clipboard overwrite because clipboard changed (startSeq={}, nowSeq={})",
                                 startClipSeq, nowClipSeq);
                    }
                }
                LOG_INFO("OCR 提取完成, 行数={}", page.lines.size());
                displayText = std::move(result.text);
                source = result.source;
            } else {
                LOG_WARN("OCR 未提取到文字");
                displayText = tools3000::core::trUtf8CstrFor(zh, "未识别到文字", "No text recognized");
            }
        } catch (const std::exception& e) {
            LOG_ERROR("OCR(覆盖层) 异常: {}", e.what());
            recognitionFailed = true;
            displayText = tools3000::core::trUtf8CstrFor(zh, "识别失败", "Recognition failed");
        } catch (...) {
            LOG_ERROR("OCR(覆盖层) 未知异常");
            recognitionFailed = true;
            displayText = tools3000::core::trUtf8CstrFor(zh, "识别失败", "Recognition failed");
        }

        if (m_ocrGeneration.load(std::memory_order_acquire) != myGen) {
            if (weakLivePin.lock()) {
                tools3000::core::MainThreadDispatcher::instance().post([weakLivePin]() {
                    if (auto stalePin = weakLivePin.lock()) {
                        stalePin->setOcrInFlightForTest(false);
                    }
                });
            }
            return;
        }
        m_ocrRunning.store(false, std::memory_order_release);

        const bool hasLiveContent = !page.lines.empty() || !page.qrCodes.empty();
        std::wstring ocrBadge;
        std::wstring ocrDetail;
        tools3000::ocr::OcrEngine::formatEngineProvenance(
            page.engineSources, page.elapsedMs, zh, ocrBadge, ocrDetail);
        if (useWorkbench) {
            tools3000::core::MainThreadDispatcher::instance().post(
                [img = std::move(img), page = std::move(page),
                 text = std::move(displayText), source, anchorRc, loadingSessionToken,
                 ocrBadge = std::move(ocrBadge), ocrDetail = std::move(ocrDetail)]() mutable {
                    if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                        LOG_INFO("ScreenCapture: skipped late OCR workbench popup because loading window was dismissed (token={})",
                                 loadingSessionToken);
                        return;
                    }
                    auto payload = buildOcrWorkbenchPayload(
                        img, std::move(page), {std::move(text), source},
                        std::move(ocrBadge), std::move(ocrDetail));
                    tools3000::ocr::OcrResultWindow::instance().showWorkbenchResult(payload, &anchorRc);
                });
        } else if (usePin) {
            const bool shouldShowPanel = tools3000::core::ConfigManager::instance().get<bool>("/ocr/showResultWindow", true);
            tools3000::core::MainThreadDispatcher::instance().post(
                [weakLivePin, hasLiveContent, anchorRc,
                 lines = std::move(page.lines), qrs = std::move(page.qrCodes),
                 sources = std::move(page.engineSources), elapsedMs = page.elapsedMs,
                 ocrBadge = std::move(ocrBadge), ocrDetail = std::move(ocrDetail),
                 shouldShowPanel, showResultWindow, loadingSessionToken, text = displayText, source]() mutable {
                    RECT currentAnchor = anchorRc;
                    if (auto pin = weakLivePin.lock()) {
                        if (hasLiveContent) {
                            pin->injectRecognizedPage(std::move(lines), std::move(qrs), std::move(sources), elapsedMs);
                            if (pin->hwnd() && IsWindow(pin->hwnd())) {
                                GetWindowRect(pin->hwnd(), &currentAnchor);
                            }
                        } else {
                            pin->setOcrInFlightForTest(false);
                            pin->close();
                        }
                    }
                    if (shouldShowPanel) {
                        if (showResultWindow &&
                            !tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                            LOG_INFO("ScreenCapture: skipped late OCR panel popup because loading window was dismissed (token={})",
                                     loadingSessionToken);
                            return;
                        }
                        tools3000::ocr::OcrResultWindow::instance().showResult(
                            text, hasLiveContent ? &currentAnchor : nullptr, ocrBadge, ocrDetail, source);
                    }
                });
        } else {
            std::wstring toastMsg;
            if (recognitionFailed) {
                toastMsg = tools3000::core::trWCstrFor(zh, L"识别失败", L"Recognition failed");
            } else if (!recognizedNonEmpty) {
                toastMsg = tools3000::core::trWCstrFor(zh, L"未识别到文字", L"No text recognized");
            } else if (copiedToClipboard) {
                toastMsg = tools3000::core::trWCstrFor(zh, L"OCR 识别完成并已复制", L"OCR completed and copied");
            } else {
                toastMsg = tools3000::core::trWCstrFor(zh, L"OCR 识别完成", L"OCR completed");
            }
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{std::move(toastMsg)});
            tools3000::core::WinUtils::trimWorkingSet();
        }
        (void)presentation;
    });
}

void ScreenCapture::finishScrollCaptureDelivery(const cv::Mat& finalImage, int finishActionCode, int frameCount) {
    if (finalImage.empty()) {
        releaseScrollCaptureWorkingSet();
        return;
    }
    tools3000::core::StatsManager::instance().recordFeatureUsage("use_scroll");
    const bool isZh = useChineseCaptureToast();
    const auto action = static_cast<ScrollFinishAction>(finishActionCode);
    // Issue #377-6: 长截图直出出口统一套用全局截图水印（贴图模式保留无水印底图，导出时由 PinWindow 统一套用防双水印）
    const cv::Mat watermarkedImage = WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(finalImage);
    const cv::Mat& deliveredImage = watermarkedImage.empty() ? finalImage : watermarkedImage;
    const ScrollDeliveryIntent deliveryIntent =
        (action == ScrollFinishAction::Copy)      ? ScrollDeliveryIntent::Copy :
        (action == ScrollFinishAction::QuickSave) ? ScrollDeliveryIntent::QuickSave :
        (action == ScrollFinishAction::Pin)       ? ScrollDeliveryIntent::Pin :
        (action == ScrollFinishAction::SaveAs)    ? ScrollDeliveryIntent::SaveAs :
                                                    ScrollDeliveryIntent::Confirm;
    const auto delivery = resolveScrollCaptureDeliveryDecision(m_activeOptions, deliveryIntent);
    const bool forceSave = (action == ScrollFinishAction::QuickSave);
    const bool shouldCopy = delivery.shouldCopyToClipboard;
    const bool shouldSave = delivery.shouldSaveAutomatically;
    std::vector<uint8_t> sharedPngBytes;
    if (shouldCopy || (shouldSave && m_activeOptions.format == ImageFormat::PNG)) {
        sharedPngBytes = encodeImage(deliveredImage, ImageFormat::PNG, m_activeOptions.quality);
    }

    std::string savedPath;
    if (shouldSave && m_activeOptions.format == ImageFormat::PNG && !sharedPngBytes.empty()) {
        std::string path = m_activeOptions.savePath.empty()
            ? generateSavePath(m_activeOptions.format, "", "", deliveredImage.cols, deliveredImage.rows)
            : m_activeOptions.savePath;
        savedPath = saveToFile(sharedPngBytes, path, m_activeOptions.format, forceSave);
    }

    bool copied = false;
    if (shouldCopy) {
        const std::wstring wideSavedPath = tools3000::core::WinUtils::utf8ToWstring(savedPath);
        const std::vector<uint8_t>* preEncoded = sharedPngBytes.empty() ? nullptr : &sharedPngBytes;
        copied = copyToClipboard(deliveredImage, wideSavedPath, nullptr, 0, 0, preEncoded);
    }

    if (shouldSave && m_activeOptions.format != ImageFormat::PNG) {
        auto encoded = encodeImage(deliveredImage, m_activeOptions.format, m_activeOptions.quality);
        if (!encoded.empty()) {
            std::string path = m_activeOptions.savePath.empty()
                ? generateSavePath(m_activeOptions.format, "", "", deliveredImage.cols, deliveredImage.rows)
                : m_activeOptions.savePath;
            savedPath = saveToFile(encoded, path, m_activeOptions.format, forceSave);
        }
    }
    CaptureRegion historyRegion{};
    historyRegion.width = deliveredImage.cols;
    historyRegion.height = deliveredImage.rows;
    if (delivery.shouldRecordHistory) {
        CaptureHistory::instance().push(
            deliveredImage,
            historyRegion,
            savedPath,
            sharedPngBytes.empty() ? nullptr : &sharedPngBytes);
    }

    if (action == ScrollFinishAction::Pin) {
        cv::Mat pinnedImg = finalImage;
        tools3000::core::MainThreadDispatcher::instance().post([pinnedImg]() {
            POINT cur{};
            GetCursorPos(&cur);
            const HMONITOR mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
            MONITORINFO mi{sizeof(mi)};
            float initialScale = 1.0f;
            int workW = 1920;
            int workH = 1080;
            RECT workRect{0, 0, 1920, 1080};
            if (GetMonitorInfoW(mon, &mi)) {
                workRect = mi.rcWork;
                workW = std::max(1L, workRect.right - workRect.left);
                workH = std::max(1L, workRect.bottom - workRect.top);
            }
            const float maxFitH = static_cast<float>(workH) * 0.84f;
            const float maxFitW = static_cast<float>(workW) * 0.80f;
            if (pinnedImg.rows > maxFitH || pinnedImg.cols > maxFitW) {
                initialScale = std::clamp(
                    std::min(maxFitW / pinnedImg.cols, maxFitH / pinnedImg.rows),
                    0.18f, 1.0f);
            }
            const int dispW = static_cast<int>(std::lround(pinnedImg.cols * initialScale));
            const int dispH = static_cast<int>(std::lround(pinnedImg.rows * initialScale));
            const int spawnX = workRect.left + (workW - dispW) / 2;
            const int spawnY = workRect.top + (workH - dispH) / 2;
            (void)PinWindow::create(
                pinnedImg, spawnX, spawnY,
                0.0f, {}, {}, {}, true, {}, initialScale);
            releaseScrollCaptureWorkingSet();
        });
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            copied
                ? (tools3000::core::trWCstrFor(isZh, L"长截图已贴图并复制", L"Long screenshot pinned and copied"))
                : (tools3000::core::trWCstrFor(isZh, L"长截图已贴图", L"Long screenshot pinned"))});
        LOG_INFO("长截图已保存，共 {} 帧", frameCount);
        return;
    }

    // 仅在显式另存为时弹出文件目录对话框；关闭自动保存后确认长截图不再擅自弹窗
    const bool promptSaveAs = (action == ScrollFinishAction::SaveAs);
    if (promptSaveAs) {
        cv::Mat imgToSave = deliveredImage;
        const ImageFormat defFmt = m_activeOptions.format;
        const int quality = m_activeOptions.quality;
        const bool recordHistoryOnExplicitSave = m_activeOptions.recordHistory && !delivery.shouldRecordHistory;
        tools3000::core::MainThreadDispatcher::instance().post([this, imgToSave, defFmt, quality, historyRegion, recordHistoryOnExplicitSave]() {
            const wchar_t* defExt = (defFmt == ImageFormat::JPEG) ? L"jpg"
                                  : (defFmt == ImageFormat::BMP)  ? L"bmp"
                                  : (defFmt == ImageFormat::WebP) ? L"webp" : L"png";
            const char* defExtUtf8 = (defFmt == ImageFormat::JPEG) ? "jpg"
                                   : (defFmt == ImageFormat::BMP)  ? "bmp"
                                   : (defFmt == ImageFormat::WebP) ? "webp" : "png";
            auto& cfg = tools3000::core::ConfigManager::instance();
            const std::string defNameUtf8 = formatSaveAsCaptureFilenameNow(
                loadConfiguredSaveAsFilenameTemplate(cfg),
                cfg.get<std::string>(kCaptureFilenameTemplateConfigKey, kDefaultCaptureFilenameTemplate),
                "Tools3000_LongCapture", defExtUtf8, {}, {}, imgToSave.cols, imgToSave.rows);
            tools3000::core::FileDialogRequest req;
            req.mode = tools3000::core::FileDialogMode::SaveFile;
            req.defaultExtension = defExt;
            req.defaultFileName = tools3000::core::WinUtils::utf8ToWstring(defNameUtf8);
            req.initialDirectory = resolveConfiguredCaptureSaveDirectory();
            req.initialFilterIndex = (defFmt == ImageFormat::JPEG) ? 2u
                                   : (defFmt == ImageFormat::BMP)  ? 3u
                                   : (defFmt == ImageFormat::WebP) ? 4u : 1u;
            req.filters = {
                {L"PNG Image (*.png)", L"*.png"},
                {L"JPEG Image (*.jpg;*.jpeg)", L"*.jpg;*.jpeg"},
                {L"Bitmap (*.bmp)", L"*.bmp"},
                {L"WebP Image (*.webp)", L"*.webp"},
            };
            const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
            if (dlgRes.accepted && !dlgRes.selectedPath.empty()) {
                std::filesystem::path selected = dlgRes.selectedPath;
                ImageFormat chosenFmt = ImageFormat::PNG;
                if (dlgRes.selectedFilterIndex == 2) chosenFmt = ImageFormat::JPEG;
                else if (dlgRes.selectedFilterIndex == 3) chosenFmt = ImageFormat::BMP;
                else if (dlgRes.selectedFilterIndex == 4) chosenFmt = ImageFormat::WebP;
                if (!selected.has_extension()) {
                    selected += (chosenFmt == ImageFormat::JPEG) ? L".jpg"
                              : (chosenFmt == ImageFormat::BMP)  ? L".bmp"
                              : (chosenFmt == ImageFormat::WebP) ? L".webp" : L".png";
                }
                auto encoded = encodeImage(imgToSave, chosenFmt, quality);
                if (!encoded.empty()) {
                    const std::string savedFilePath =
                        saveToFile(encoded, tools3000::core::WinUtils::wstringToUtf8(selected.wstring()), chosenFmt);
                    if (recordHistoryOnExplicitSave && !savedFilePath.empty()) {
                        CaptureHistory::instance().push(imgToSave, historyRegion, savedFilePath);
                    }
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        savedFilePath.empty()
                            ? (useChineseCaptureToast() ? L"截图保存失败" : L"Failed to save screenshot")
                            : (useChineseCaptureToast() ? L"长截图已保存" : L"Long screenshot saved")});
                }
            }
            releaseScrollCaptureWorkingSet();
        });
        LOG_INFO("长截图已保存，共 {} 帧", frameCount);
        return;
    }

    if (forceSave) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            savedPath.empty()
                ? (tools3000::core::trWCstrFor(isZh, L"截图保存失败", L"Failed to save screenshot"))
                : (tools3000::core::trWCstrFor(isZh, L"长截图已保存", L"Long screenshot saved"))});
    } else if (!savedPath.empty()) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"长截图已保存", L"Long screenshot saved")});
    } else if (copied) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"长截图已复制到剪贴板", L"Long screenshot copied to clipboard")});
    } else if (shouldCopy) {
        LOG_WARN("ScreenCapture: failed to copy scroll capture image to clipboard (recordedHistory={})",
                 delivery.shouldRecordHistory);
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            delivery.shouldRecordHistory
                ? tools3000::core::trWCstrFor(
                      isZh,
                      L"剪贴板被占用，复制失败（已存入截图历史，可重试）",
                      L"Clipboard is busy; copy failed (saved to history, please retry)")
                : tools3000::core::trWCstrFor(
                      isZh,
                      L"剪贴板被占用，复制失败，请重试",
                      L"Clipboard is busy; copy failed, please retry")});
    } else {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"长截图已完成", L"Long screenshot completed")});
    }
    LOG_INFO("长截图已保存，共 {} 帧", frameCount);
    releaseScrollCaptureWorkingSet();
}

void ScreenCapture::shutdown() {
    m_clipboardRetryGen.fetch_add(1, std::memory_order_acq_rel);
    m_clipboardRetryWorker.requestStop();
    m_clipboardRetryWorker.join();
    cancelDelayedCapture();
    m_delayedController.reset();
    ScrollCapture::instance().shutdown();
    ScrollCaptureOverlay::instance().hide();
    ScrollCaptureEditorOverlay::instance().hide();
    m_ocrWorker.join();
    m_ocrRunning.store(false);
    CaptureOverlay::instance().shutdown();
    m_capturing.store(false);
    LOG_INFO("截图引擎已关闭");
}

// ─────────────────────────────────────────────────────────────────────────────
// 截图入口
// ─────────────────────────────────────────────────────────────────────────────

void ScreenCapture::startCapture(const CaptureOptions& options) {
    if (isDelayedCaptureActive()) {
        cancelDelayedCapture();
    }
    // 长截图进行中禁止叠加拉起普通截图覆盖层，防止双会话并发导致长截图底层钩子劫持 Ctrl+C 并覆盖剪贴板
    if (ScrollCapture::instance().isRunning()) {
        LOG_WARN("Scroll capture active; skipping overlapping screenshot trigger");
        auto showGuardBanner = []() {
            if (!ScrollCapture::instance().isRunning()) return;
            const bool isZh = tools3000::core::isUiLanguageChinese();
            ScrollCaptureOverlay::instance().showBriefFeedbackBanner(
                tools3000::core::trWCstrFor(
                    isZh,
                    L"长截图进行中，请先完成或按 Esc 取消",
                    L"Scrolling capture in progress; finish or press Esc first"),
                1, 1800);
        };
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
            dispatcher.post(std::move(showGuardBanner));
        } else {
            showGuardBanner();
        }
        return;
    }
    if (options.autoBypassFullscreen) {
        HWND fg = GetForegroundWindow();
        if (fg && tools3000::core::WinUtils::shouldBypassCaptureForWindow(fg)) {
            LOG_INFO("前台处于全屏独占应用，自动免打扰跳过截图: hwnd=0x{:X}", reinterpret_cast<uintptr_t>(fg));
            return;
        }
    }

    // 防御性状态自愈：如果底层覆盖层已闲置，强制重置 m_capturing 标志
    if (CaptureOverlay::instance().state() == OverlayState::Idle) {
        m_capturing.store(false);
    }

    bool expected = false;
    if (!m_capturing.compare_exchange_strong(expected, true)) {
        LOG_WARN("截图已在进行中");
        return;
    }

    tools3000::core::TraceId::Scope scope;
    m_activeOptions = options;

    // 启动区域选择覆盖层
    CaptureOverlay::instance().startSelection(options);

}

void ScreenCapture::startDelayedCapture(int delaySeconds) {
    CaptureOptions opts = loadDefaultCaptureOptionsFromConfig();
    const int effectiveDelay = (delaySeconds > 0) ? delaySeconds : opts.captureDelaySeconds;
    opts.captureDelaySeconds = std::clamp(effectiveDelay, 1, 30);
    startDelayedCapture(opts, opts.captureDelaySeconds);
}

void ScreenCapture::startDelayedCapture(const CaptureOptions& options, int delaySeconds) {
    const int clampedSec = std::clamp(
        delaySeconds > 0 ? delaySeconds : (options.captureDelaySeconds > 0 ? options.captureDelaySeconds : 3),
        1, 30);
    const uint64_t gen = m_delayedCaptureGen.fetch_add(1, std::memory_order_acq_rel) + 1;
    m_delayedCaptureActive.store(true, std::memory_order_release);

    auto launchOnUiThread = [this, opts = options, clampedSec, gen]() {
        if (m_delayedCaptureGen.load(std::memory_order_acquire) != gen) {
            return;
        }
        if (ScrollCapture::instance().isRunning()) {
            m_delayedCaptureActive.store(false, std::memory_order_release);
            LOG_WARN("Scroll capture active; skipping delayed screenshot trigger");
            return;
        }
        // 若已有活跃截图覆盖层，先安全取消避免窗口叠层冲突
        if (CaptureOverlay::instance().state() != OverlayState::Idle) {
            CaptureOverlay::instance().cancel();
        }
        if (!m_delayedController) {
            m_delayedController = std::make_unique<DelayedCaptureController>(this);
        }
        if (!m_delayedController->start(m_hInstance, opts, clampedSec, gen)) {
            m_delayedCaptureActive.store(false, std::memory_order_release);
            return;
        }
        LOG_INFO("Delayed capture countdown started: seconds={}", clampedSec);
    };

    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
        dispatcher.post(std::move(launchOnUiThread));
    } else {
        launchOnUiThread();
    }
}

void ScreenCapture::cancelDelayedCapture() {
    m_delayedCaptureGen.fetch_add(1, std::memory_order_acq_rel);
    m_delayedCaptureActive.store(false, std::memory_order_release);

    auto destroyOnUiThread = [this]() {
        if (m_delayedController) {
            m_delayedController->destroyWindow();
        }
    };

    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
        dispatcher.post(std::move(destroyOnUiThread));
    } else {
        destroyOnUiThread();
    }
}

bool ScreenCapture::isDelayedCaptureActive() const noexcept {
    return m_delayedCaptureActive.load(std::memory_order_acquire);
}

CaptureResult ScreenCapture::captureFullScreen(const CaptureOptions& options) {
    tools3000::core::TraceId::Scope scope;
    LOG_INFO("执行全屏截图");

    // 获取虚拟屏幕区域（多显示器）
    CaptureRegion fullRegion;
    fullRegion.x = GetSystemMetrics(SM_XVIRTUALSCREEN);
    fullRegion.y = GetSystemMetrics(SM_YVIRTUALSCREEN);
    fullRegion.width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    fullRegion.height = GetSystemMetrics(SM_CYVIRTUALSCREEN);

    return captureRegion(fullRegion, options);
}

CaptureResult ScreenCapture::captureWindow(HWND hwnd, const CaptureOptions& options) {
    tools3000::core::TraceId::Scope scope;

    if (!hwnd) {
        hwnd = GetForegroundWindow();
    }
    if (!hwnd || !IsWindow(hwnd)) {
        return { false, "", {}, 0, 0, useChineseCaptureToast() ? "无效的窗口句柄" : "Invalid window handle" };
    }

    RECT rc{};
    if (FAILED(DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &rc, sizeof(rc))) ||
        rc.right <= rc.left || rc.bottom <= rc.top) {
        if (!GetWindowRect(hwnd, &rc)) {
            return { false, "", {}, 0, 0, useChineseCaptureToast() ? "获取窗口区域失败" : "Failed to query window bounds" };
        }
    }

    // 与虚拟桌面边界求交集，避免最大化/多屏溢出隐形边框导致截取越界
    const int vLeft = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vTop = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vRight = vLeft + GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int vBottom = vTop + GetSystemMetrics(SM_CYVIRTUALSCREEN);
    if (vRight > vLeft && vBottom > vTop) {
        rc.left = (std::max)(rc.left, static_cast<LONG>(vLeft));
        rc.top = (std::max)(rc.top, static_cast<LONG>(vTop));
        rc.right = (std::min)(rc.right, static_cast<LONG>(vRight));
        rc.bottom = (std::min)(rc.bottom, static_cast<LONG>(vBottom));
    }

    CaptureRegion region;
    region.x = rc.left;
    region.y = rc.top;
    region.width = rc.right - rc.left;
    region.height = rc.bottom - rc.top;

    LOG_INFO("截取窗口: hwnd={}, region=({},{})x{}x{}",
             reinterpret_cast<uintptr_t>(hwnd), region.x, region.y, region.width, region.height);

    const ForegroundWindowMeta sourceMeta = queryCaptureSourceWindowMeta(hwnd);
    ScopedCaptureSourceMeta scopedMeta(&sourceMeta);
    return captureRegion(region, options);
}

CaptureResult ScreenCapture::captureRegion(const CaptureRegion& region, const CaptureOptions& options) {
    tools3000::core::TraceId::Scope scope;
    CaptureResult result;

    if (!region.isValid() || region.width > 32768 || region.height > 32768) {
        result.errorMessage = useChineseCaptureToast() ? "无效的截图区域" : "Invalid capture region";
        LOG_ERROR("截图失败: {}", result.errorMessage);
        return result;
    }

    m_activeOptions = options;
    const bool isZh = useChineseCaptureToast();
    const ForegroundWindowMeta sourceMeta = t_overrideCaptureSourceMeta
        ? *t_overrideCaptureSourceMeta
        : queryCaptureSourceWindowMeta(nullptr);

    // 截取屏幕
    tools3000::core::PerfTimer captureTimer("screenshot");
    auto image = captureScreen(region);
    captureTimer.stop();
    if (!image || image->empty()) {
        result.errorMessage = isZh ? "屏幕截图失败" : "Screen capture failed";
        LOG_ERROR("截图失败: {}", result.errorMessage);
        return result;
    }

    result.region = region;
    result.imageWidth = image->cols;
    result.imageHeight = image->rows;

    // 遵循全局导出水印策略（与区域截图交付链一致）
    const bool needsExportWatermark = (options.copyToClipboard || options.saveToFile);
    const cv::Mat deliverableImage = needsExportWatermark
        ? WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(*image)
        : *image;
    const bool deliverableMatchesRaw =
        (!deliverableImage.empty() && deliverableImage.data == image->data);

    std::vector<uint8_t> sharedPngBytes;
    if (options.copyToClipboard || (options.saveToFile && options.format == ImageFormat::PNG)) {
        sharedPngBytes = encodeImage(deliverableImage, ImageFormat::PNG, options.quality);
    }

    bool deliverySoundPlayed = false;

    // 保存到文件（PNG 格式先写盘到 OS 页缓存再供剪贴板 CF_HDROP 复用，0 重复编码）
    if (options.saveToFile && options.format == ImageFormat::PNG && !sharedPngBytes.empty()) {
        std::string path = options.savePath.empty()
            ? generateSavePath(options.format, sourceMeta.appName, sourceMeta.windowTitle,
                               deliverableImage.cols, deliverableImage.rows)
            : options.savePath;
        result.filePath = saveToFile(sharedPngBytes, path, options.format, /*flushToDisk=*/false);
        if (!result.filePath.empty()) {
            LOG_INFO("截图已保存: path={}, size={}KB", result.filePath, sharedPngBytes.size() / 1024);
            deliverySoundPlayed = playCaptureFeedbackSound(CaptureFeedbackCue::QuickSave);
        }
    }

    // 复制到剪贴板
    bool copiedOk = false;
    if (options.copyToClipboard) {
        const std::wstring widePath = tools3000::core::WinUtils::utf8ToWstring(result.filePath);
        const std::vector<uint8_t>* preEncoded = sharedPngBytes.empty() ? nullptr : &sharedPngBytes;
        copiedOk = copyToClipboard(deliverableImage, widePath, &region, 0, 0, preEncoded);
        if (copiedOk) {
            LOG_DEBUG("截图已复制到剪贴板");
            if (!deliverySoundPlayed) {
                deliverySoundPlayed = playCaptureFeedbackSound(CaptureFeedbackCue::Copy);
            }
        } else {
            LOG_WARN("复制到剪贴板失败");
        }
    }

    // 非 PNG 格式在复制到剪贴板后再编码落盘
    if (options.saveToFile && options.format != ImageFormat::PNG) {
        auto encoded = encodeImage(deliverableImage, options.format, options.quality);
        if (!encoded.empty()) {
            std::string path = options.savePath.empty()
                ? generateSavePath(options.format, sourceMeta.appName, sourceMeta.windowTitle,
                                   deliverableImage.cols, deliverableImage.rows)
                : options.savePath;
            result.filePath = saveToFile(encoded, path, options.format, /*flushToDisk=*/false);
            if (!result.filePath.empty()) {
                LOG_INFO("截图已保存: path={}, size={}KB", result.filePath, encoded.size() / 1024);
                if (!deliverySoundPlayed) {
                    deliverySoundPlayed = playCaptureFeedbackSound(CaptureFeedbackCue::QuickSave);
                }
            }
        }
    }

    // 写入截图历史记录
    if (options.recordHistory) {
        const std::vector<uint8_t>* historyPreEncoded =
            (deliverableMatchesRaw && !sharedPngBytes.empty()) ? &sharedPngBytes : nullptr;
        CaptureHistory::instance().push(
            *image, region, result.filePath, historyPreEncoded,
            sourceMeta.appName, sourceMeta.windowTitle);
    }

    result.success = true;
    LOG_INFO("截图完成: {}x{}, format={}", result.imageWidth, result.imageHeight,
             formatExtension(options.format));

    // 静默直抓完成轻盈反馈提示（内存回调模式如 OCR 不打扰用户）
    if (!options.onImageCaptured) {
        std::wstring toastMsg;
        if (!result.filePath.empty() && copiedOk) {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已保存并复制到剪贴板", L"Screenshot saved and copied to clipboard");
        } else if (!result.filePath.empty()) {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已保存", L"Screenshot saved");
        } else if (copiedOk) {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已复制到剪贴板", L"Screenshot copied to clipboard");
        } else if (options.copyToClipboard) {
            toastMsg = options.recordHistory
                ? tools3000::core::trWCstrFor(
                      isZh,
                      L"剪贴板被占用，复制失败（已存入截图历史，可重试）",
                      L"Clipboard is busy; copy failed (saved to history, please retry)")
                : tools3000::core::trWCstrFor(
                      isZh,
                      L"剪贴板被占用，复制失败，请重试",
                      L"Clipboard is busy; copy failed, please retry");
        } else if (options.recordHistory) {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已完成（已存入历史）", L"Screenshot completed (saved to history)");
        } else {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"截图已完成", L"Screenshot completed");
        }
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{std::move(toastMsg)});
    } else {
        options.onImageCaptured(*image, region);
    }

    if (m_callback) {
        m_callback(result);
    }

    return result;
}

// ─────────────────────────────────────────────────────────────────────────────
// 统一屏幕截取策略（加速后端 + 降级方案）
// ─────────────────────────────────────────────────────────────────────────────

std::unique_ptr<cv::Mat> ScreenCapture::captureScreen(const CaptureRegion& region) {
    struct ScopedBorderSuspend {
        ScopedBorderSuspend() noexcept { PinBorderChromeWindow::instance().suspendForCapture(); }
        ~ScopedBorderSuspend() noexcept { PinBorderChromeWindow::instance().resumeAfterCapture(); }
    } borderGuard;
    auto backend = createCaptureBackend();
    std::string backendError;
    if (backend && backend->initialize(region, backendError)) {
        CaptureFrameView frame;
        if (backend->capture(frame, backendError) && frame.data && frame.width > 0 && frame.height > 0) {
            if (m_activeOptions.includeCursor) {
                CursorOverlay cursorOverlay;
                cursorOverlay.applyPermanent(frame, region, true);
            }
            auto mat = std::make_unique<cv::Mat>();
            if (frame.format == CapturePixelFormat::Bgr24) {
                *mat = cv::Mat(frame.height, frame.width, CV_8UC3, frame.data, frame.stride).clone();
            } else {
                cv::Mat bgra(frame.height, frame.width, CV_8UC4, frame.data, frame.stride);
                cv::cvtColor(bgra, *mat, cv::COLOR_BGRA2BGR);
            }
            backend->releaseFrame();
            backend->shutdown();
            return mat;
        }
        backend->releaseFrame();
        backend->shutdown();
    }
    return captureScreenBitBlt(region);
}

// ─────────────────────────────────────────────────────────────────────────────
// BitBlt 屏幕截取
// ─────────────────────────────────────────────────────────────────────────────

std::unique_ptr<cv::Mat> ScreenCapture::captureScreenBitBlt(const CaptureRegion& region) {
    struct GdiCaptureGuard {
        HDC screen = nullptr;
        HDC memory = nullptr;
        HBITMAP bitmap = nullptr;
        HGDIOBJ previous = nullptr;
        ~GdiCaptureGuard() {
            if (memory && previous && previous != HGDI_ERROR) SelectObject(memory, previous);
            if (bitmap) DeleteObject(bitmap);
            if (memory) DeleteDC(memory);
            if (screen) ReleaseDC(nullptr, screen);
        }
    } resources;

    resources.screen = GetDC(nullptr);
    if (!resources.screen) {
        LOG_ERROR("获取屏幕 DC 失败, error={}", GetLastError());
        return nullptr;
    }
    resources.memory = CreateCompatibleDC(resources.screen);
    if (!resources.memory) {
        LOG_ERROR("创建截图内存 DC 失败, error={}", GetLastError());
        return nullptr;
    }

    const bool hasHdrDisplays = !enumerateHdrDisplays().empty();

    BITMAPINFO bitmapInfo{};
    bitmapInfo.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bitmapInfo.bmiHeader.biWidth = region.width;
    bitmapInfo.bmiHeader.biHeight = -region.height; // top-down，避免后续翻转
    bitmapInfo.bmiHeader.biBitCount = hasHdrDisplays ? 32 : 24; // 非 HDR 屏直接 24 位 BGR 零转换；HDR 屏 32 位 BGRA 按屏色调映射
    bitmapInfo.bmiHeader.biPlanes = 1;
    bitmapInfo.bmiHeader.biCompression = BI_RGB;
    void* pixels = nullptr;
    resources.bitmap = CreateDIBSection(
        resources.screen, &bitmapInfo, DIB_RGB_COLORS, &pixels, nullptr, 0);
    if (!resources.bitmap || !pixels) {
        LOG_ERROR("创建截图 DIBSection 失败, error={}", GetLastError());
        return nullptr;
    }
    resources.previous = SelectObject(resources.memory, resources.bitmap);
    if (!resources.previous || resources.previous == HGDI_ERROR) {
        LOG_ERROR("选择截图位图失败, error={}", GetLastError());
        return nullptr;
    }

    // BitBlt 截取屏幕区域
    BOOL ok = BitBlt(resources.memory, 0, 0, region.width, region.height,
                     resources.screen, region.x, region.y, SRCCOPY | CAPTUREBLT);

    if (!ok) {
        LOG_ERROR("BitBlt 失败, error={}", GetLastError());
        return nullptr;
    }

    // 微软 CreateDIBSection 规范：CPU 读取或覆写 pixels 前必须调用 GdiFlush() 同步 GDI 写入
    GdiFlush();

    std::unique_ptr<cv::Mat> image;
    if (hasHdrDisplays) {
        (void)captureHdrDisplaysIntoVirtualBgra(
            static_cast<std::uint8_t*>(pixels),
            region.width,
            region.height,
            region.width * 4,
            region.x,
            region.y,
            220u);
        const cv::Mat bgraView(
            region.height, region.width, CV_8UC4, pixels, static_cast<size_t>(region.width) * 4U);
        image = std::make_unique<cv::Mat>();
        cv::cvtColor(bgraView, *image, cv::COLOR_BGRA2BGR);
    } else {
        // DIBSection 已经是顶向 BGR。由于位图内存随 HBITMAP 销毁，返回前仅需
        // 一次紧凑 clone；相比旧路径省去 32 位临时图和 BGRA→BGR 颜色转换。
        const size_t stride = (static_cast<size_t>(region.width) * 3U + 3U) & ~size_t{3U};
        const cv::Mat dibView(region.height, region.width, CV_8UC3, pixels, stride);
        image = std::make_unique<cv::Mat>(dibView.clone());
    }

    if (m_activeOptions.includeCursor && image && !image->empty()) {
        CaptureFrameView frameView;
        frameView.data = image->data;
        frameView.width = image->cols;
        frameView.height = image->rows;
        frameView.stride = static_cast<int>(image->step[0]);
        frameView.format = CapturePixelFormat::Bgr24;
        CursorOverlay cursorOverlay;
        cursorOverlay.applyPermanent(frameView, region, true);
    }

    return image;
}

// ─────────────────────────────────────────────────────────────────────────────
// 图像编码
// ─────────────────────────────────────────────────────────────────────────────

std::vector<uint8_t> ScreenCapture::encodeImage(const cv::Mat& image, ImageFormat format, int quality) {
    std::vector<uint8_t> buffer;
    std::vector<int> params;

    switch (format) {
        case ImageFormat::PNG:
            // 无损极速压缩级别 1：比默认 level 6 快 3~5 倍，大幅压缩首次截图完成到剪贴板/落盘的同步延迟
            params = { cv::IMWRITE_PNG_COMPRESSION, 1 };
            cv::imencode(".png", image, buffer, params);
            break;

        case ImageFormat::JPEG:
            params = { cv::IMWRITE_JPEG_QUALITY, quality };
            cv::imencode(".jpg", image, buffer, params);
            break;

        case ImageFormat::WebP:
            params = { cv::IMWRITE_WEBP_QUALITY, quality };
            cv::imencode(".webp", image, buffer, params);
            break;

        case ImageFormat::BMP:
            cv::imencode(".bmp", image, buffer);
            break;
    }

    return buffer;
}

// ─────────────────────────────────────────────────────────────────────────────
// 剪贴板
// ─────────────────────────────────────────────────────────────────────────────

bool ScreenCapture::copyToClipboard(const cv::Mat& image,
                                    const std::wstring& filePath,
                                    const CaptureRegion* sourceRegion,
                                    int padX,
                                    int padY,
                                    const std::vector<uint8_t>* preEncodedPng,
                                    const std::string& replaceBaseGroupKey,
                                    bool replaceSameGroup) {
    return ClipboardUtils::copyImageToClipboard(
        image, filePath, nullptr, sourceRegion, padX, padY, preEncodedPng,
        std::nullopt, replaceBaseGroupKey, replaceSameGroup);
}

void ScreenCapture::scheduleClipboardCopyRetry(const cv::Mat& image,
                                               const std::wstring& filePath,
                                               const CaptureRegion* sourceRegion,
                                               int padX,
                                               int padY,
                                               std::vector<uint8_t> preEncodedPng,
                                               bool recordedHistory,
                                               bool emitSuccessToast,
                                               const std::string& replaceBaseGroupKey,
                                               bool replaceSameGroup) {
    if (image.empty()) return;
    const uint64_t retryGen = m_clipboardRetryGen.fetch_add(1, std::memory_order_acq_rel) + 1;
    const DWORD baselineSeq = GetClipboardSequenceNumber();
    cv::Mat imgCopy = image.clone();
    std::optional<CaptureRegion> regionCopy;
    if (sourceRegion) {
        regionCopy = *sourceRegion;
    }

    m_clipboardRetryWorker.startChained(
        [this, retryGen, baselineSeq,
         imgCopy = std::move(imgCopy), filePath, regionCopy, padX, padY,
         preEncodedPng = std::move(preEncodedPng), recordedHistory, emitSuccessToast,
         replaceBaseGroupKey, replaceSameGroup](std::stop_token st) mutable {
            static constexpr int kRetryDelaysMs[3] = {120, 300, 600};
            bool copied = false;
            bool superseded = false;
            for (int delayMs : kRetryDelaysMs) {
                for (int elapsed = 0; elapsed < delayMs; elapsed += 20) {
                    if (st.stop_requested() ||
                        m_clipboardRetryGen.load(std::memory_order_acquire) != retryGen) {
                        return;
                    }
                    Sleep(20);
                }
                if (st.stop_requested() ||
                    m_clipboardRetryGen.load(std::memory_order_acquire) != retryGen) {
                    return;
                }
                const DWORD nowSeq = GetClipboardSequenceNumber();
                if (baselineSeq != 0 && nowSeq != baselineSeq) {
                    superseded = true;
                    LOG_INFO("ScreenCapture: aborted clipboard retry because clipboard sequence advanced (baseline={}, now={})",
                             baselineSeq, nowSeq);
                    break;
                }
                const CaptureRegion* pReg = regionCopy.has_value() ? &(*regionCopy) : nullptr;
                const std::vector<uint8_t>* pPng = preEncodedPng.empty() ? nullptr : &preEncodedPng;
                if (ClipboardUtils::copyImageToClipboard(
                        imgCopy, filePath, nullptr, pReg, padX, padY, pPng,
                        std::nullopt, replaceBaseGroupKey, replaceSameGroup)) {
                    copied = true;
                    break;
                }
            }
            if (st.stop_requested() ||
                m_clipboardRetryGen.load(std::memory_order_acquire) != retryGen) {
                return;
            }
            const bool zh = useChineseCaptureToast();
            if (copied) {
                LOG_INFO("ScreenCapture: deferred clipboard retry succeeded");
                if (emitSuccessToast) {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        tools3000::core::trWCstrFor(zh, L"截图已复制到剪贴板", L"Screenshot copied to clipboard")});
                }
            } else if (!superseded) {
                LOG_WARN("ScreenCapture: deferred clipboard retry exhausted (recordedHistory={})", recordedHistory);
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    recordedHistory
                        ? tools3000::core::trWCstrFor(
                              zh,
                              L"剪贴板被占用，复制失败（已存入截图历史，可重试）",
                              L"Clipboard is busy; copy failed (saved to history, please retry)")
                        : tools3000::core::trWCstrFor(
                              zh,
                              L"剪贴板被占用，复制失败，请重试",
                              L"Clipboard is busy; copy failed, please retry")});
            }
        },
        /*requestStopPrevious=*/true);
}

// ─────────────────────────────────────────────────────────────────────────────
// 文件操作
// ─────────────────────────────────────────────────────────────────────────────

std::string ScreenCapture::saveToFile(const std::vector<uint8_t>& data, 
                                       const std::string& path,
                                       [[maybe_unused]] ImageFormat format,
                                       bool flushToDisk) {
    try {
        if (data.empty() || path.empty()) {
            LOG_ERROR("保存截图失败: 数据或路径为空");
            return "";
        }
        // 确保目录存在
        const auto widePath = tools3000::core::WinUtils::utf8ToWstring(path);
        auto dir = std::filesystem::path(widePath).parent_path();
        if (!dir.empty()) {
            std::error_code ec;
            std::filesystem::create_directories(dir, ec);
            if (ec) {
                LOG_ERROR("无法创建截图保存目录: path={}, error={}", path, ec.message());
                return "";
            }
        }

        if (!tools3000::common::atomicWriteBinaryFileWithFlush(widePath, data.data(), data.size(), flushToDisk)) {
            LOG_ERROR("原子写入或刷新截图文件失败: {}", path);
            return "";
        }

        return path;
    } catch (const std::exception& e) {
        LOG_ERROR("保存截图失败: {}", e.what());
        return "";
    }
}

std::string ScreenCapture::saveCapturedImage(const cv::Mat& image,
                                             ImageFormat format,
                                             int quality,
                                             const std::string& explicitPath,
                                             bool applyGlobalWatermark) {
    if (image.empty()) {
        return "";
    }
    const cv::Mat deliverable = applyGlobalWatermark
        ? WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(image)
        : image;
    const auto encoded = encodeImage(deliverable, format, std::clamp(quality, 1, 100));
    if (encoded.empty()) {
        return "";
    }
    const std::string targetPath = explicitPath.empty()
        ? generateSavePath(format)
        : explicitPath;
    return saveToFile(encoded, targetPath, format);
}

std::string ScreenCapture::generateSavePath(ImageFormat format,
                                            const std::string& sourceApp,
                                            const std::string& windowTitle,
                                            int width,
                                            int height) const {
    const auto now = std::chrono::system_clock::now();
    const auto time_t = std::chrono::system_clock::to_time_t(now);
    const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(
        now.time_since_epoch()) % 1000;

    std::tm localTime{};
    localtime_s(&localTime, &time_t);

    auto& config = tools3000::core::ConfigManager::instance();
    std::string tmpl = m_activeOptions.filenameTemplate;
    if (tmpl.empty() || tmpl == "Tools3000_{datetime}") {
        const std::string cfgTmpl = config.get<std::string>("/capture/filenameTemplate", "");
        if (!cfgTmpl.empty()) {
            tmpl = cfgTmpl;
        }
    }
    if (tmpl.empty()) {
        tmpl = "Tools3000_{datetime}";
    }

    FilenameTemplateContext ctx;
    ctx.localTime = localTime;
    ctx.milliseconds = static_cast<int>(ms.count());
    ctx.appName = sourceApp;
    ctx.windowTitle = windowTitle;
    ctx.sequenceNumber = nextDailySequenceNumber(&localTime);
    ctx.defaultPrefix = "Tools3000";
    ctx.width = width;
    ctx.height = height;

    const std::string fileName = formatCaptureFilename(tmpl, ctx, formatExtension(format));

    // 优先使用用户在设置中配置的截图保存目录；为空时自动回退至默认 Screenshots 目录
    const std::string configuredDir = config.get<std::string>("/capture/saveDirectory", "");
    const std::string legacyDir = config.get<std::string>("/capture/savePath", "");
    const std::filesystem::path saveDir = resolveCaptureSaveDirectoryPath(
        configuredDir, legacyDir, tools3000::core::WinUtils::getAppDataDirectory());
    const std::filesystem::path uniquePath = resolveUniqueCaptureFilePath(
        saveDir, tools3000::core::WinUtils::utf8ToWstring(fileName));
    return tools3000::core::WinUtils::wstringToUtf8(uniquePath.wstring());
}

std::filesystem::path resolveConfiguredCaptureSaveDirectory() {
    auto& config = tools3000::core::ConfigManager::instance();
    const std::string configuredDir = config.get<std::string>("/capture/saveDirectory", "");
    const std::string legacyDir = config.get<std::string>("/capture/savePath", "");
    const std::filesystem::path saveDir = resolveCaptureSaveDirectoryPath(
        configuredDir, legacyDir, tools3000::core::WinUtils::getAppDataDirectory());
    std::error_code ec;
    if (!saveDir.empty() && std::filesystem::exists(saveDir, ec) && std::filesystem::is_directory(saveDir, ec)) {
        return saveDir;
    }
    return {};
}

std::string ScreenCapture::formatExtension(ImageFormat format) {
    switch (format) {
        case ImageFormat::PNG:  return "png";
        case ImageFormat::JPEG: return "jpg";
        case ImageFormat::WebP: return "webp";
        case ImageFormat::BMP:  return "bmp";
        default: return "png";
    }
}

}  // namespace tools3000::capture
