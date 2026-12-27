// ─────────────────────────────────────────────────────────────────────────────
// TransientResultOverlay.cpp — 独立原地无痕结果浮层与统一原位翻译管线
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/editor/TransientResultOverlay.h"
#include "capture/editor/TransientResultOverlayPolicy.h"
#include "capture/core/CaptureBindings.h"
#include "core/utils/SharedGpuContext.h"
#include "capture/core/CaptureFilenameTemplate.h"
#include "capture/core/ClipboardUtils.h"
#include "capture/core/OcrPresentationPolicy.h"
#include "capture/core/TextReplaceEngine.h"
#include "capture/pin/PinContextMenuModel.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/translate/TranslationService.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrModelGuidePolicy.h"

#include <imm.h>
#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>
#include <windowsx.h>

#pragma comment(lib, "imm32.lib")

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstring>
#include <ctime>
#include <filesystem>
#include <iomanip>
#include <sstream>
#include <thread>
#include <utility>

namespace tools3000::capture {
namespace {

constexpr wchar_t kOverlayWindowClass[] = L"Tools3000_TransientResultOverlay";
constexpr UINT kTimerIdSpin = 1;
constexpr UINT kTimerIdNotice = 2;
constexpr UINT kTimerIdDeepOcrPoll = 3;
constexpr UINT kSpinIntervalMs = 33;
constexpr float kBaseShadowPad = 10.0f;
constexpr float kBaseBarHeight = 34.0f;
constexpr float kBaseBarGap = 8.0f;

std::mutex g_instancesMutex;
std::vector<std::shared_ptr<TransientResultOverlay>> g_instances;
std::atomic<bool> g_shuttingDown{false};
std::atomic<uint32_t> g_activeWorkers{0};

bool isZhUi() noexcept {
    return tools3000::core::isUiLanguageChinese();
}

/// 从贴图配置单一事实源读取当前关闭方式偏好（零 PinWindow 符号依赖）
TransientCloseConfig loadTransientCloseConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    TransientCloseConfig out{};
    out.doubleClickAction = TransientClosePolicy::parsePinDoubleClickAction(
        cfg.get<std::string>(TransientCloseConfigKeys::kPinDoubleClickAction, "edit"));
    const bool legacyMidClose =
        cfg.get<bool>(TransientCloseConfigKeys::kPinMiddleClickClose, false);
    out.middleClickAction = TransientClosePolicy::parsePinMiddleClickAction(
        cfg.get<std::string>(TransientCloseConfigKeys::kPinMiddleClickAction, "reset_scale"),
        legacyMidClose);
    return out;
}

/// 从截图快捷键单一事实源读取当前生效的「转为贴图」快捷键 (/capture/shortcutPin)
TransientShortcutBinding loadTransientPinShortcutBinding(bool zh) {
    const CaptureActionShortcut& key = bindings::get("pin");
    TransientShortcutBinding out{};
    out.ctrl = key.ctrl;
    out.alt = key.alt;
    out.shift = key.shift;
    out.win = key.win;
    out.vk = key.vk;
    out.displayLabel = key.toDisplayWString(zh);
    return out;
}

std::wstring buildTimestampedTranslatedFileName(int width = 0, int height = 0) {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string nameUtf8 = formatSaveAsCaptureFilenameNow(
        loadConfiguredSaveAsFilenameTemplate(cfg),
        cfg.get<std::string>(kCaptureFilenameTemplateConfigKey, kDefaultCaptureFilenameTemplate),
        "Tools3000_Translated", "png", {}, {}, width, height);
    return tools3000::core::WinUtils::utf8ToWstring(nameUtf8);
}

std::filesystem::path resolveOverlaySaveDirectory() {
    const std::string configured =
        tools3000::core::ConfigManager::instance().get<std::string>("/capture/savePath", "");
    if (!configured.empty()) {
        std::filesystem::path p = tools3000::core::WinUtils::utf8ToPath(configured);
        std::error_code ec;
        if (std::filesystem::exists(p, ec) && std::filesystem::is_directory(p, ec)) {
            return p;
        }
    }
    return {};
}

cv::Mat toPremultipliedBgra(const cv::Mat& src) {
    if (src.empty()) return {};
    cv::Mat bgra;
    if (src.type() == CV_8UC4) {
        bgra = src.clone();
    } else if (src.type() == CV_8UC3) {
        cv::cvtColor(src, bgra, cv::COLOR_BGR2BGRA);
    } else if (src.type() == CV_8UC1) {
        cv::cvtColor(src, bgra, cv::COLOR_GRAY2BGRA);
    } else {
        cv::Mat conv;
        src.convertTo(conv, CV_8U);
        if (conv.channels() == 3) cv::cvtColor(conv, bgra, cv::COLOR_BGR2BGRA);
        else if (conv.channels() == 4) bgra = std::move(conv);
        else cv::cvtColor(conv, bgra, cv::COLOR_GRAY2BGRA);
    }
    for (int y = 0; y < bgra.rows; ++y) {
        auto* row = bgra.ptr<cv::Vec4b>(y);
        for (int x = 0; x < bgra.cols; ++x) {
            const uint8_t a = row[x][3];
            if (a < 255) {
                row[x][0] = static_cast<uint8_t>((static_cast<uint32_t>(row[x][0]) * a + 127u) / 255u);
                row[x][1] = static_cast<uint8_t>((static_cast<uint32_t>(row[x][1]) * a + 127u) / 255u);
                row[x][2] = static_cast<uint8_t>((static_cast<uint32_t>(row[x][2]) * a + 127u) / 255u);
            }
        }
    }
    return bgra;
}

bool ptInRectF(const D2D1_RECT_F& r, POINT pt) noexcept {
    return r.right > r.left && r.bottom > r.top &&
           pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom;
}

bool rectIntersectsF(const D2D1_RECT_F& a, const D2D1_RECT_F& b) noexcept {
    return a.left <= b.right && a.right >= b.left && a.top <= b.bottom && a.bottom >= b.top;
}

std::wstring buildFriendlyError(const tools3000::core::translate::TranslationBatchResult& res, bool zh) {
    if (res.errorCode == "missing_api_key") {
        return tools3000::core::trWCstrFor(
            zh,
            L"翻译未配置 API 密钥：请前往「设置 -> 文字识别」填写或切回免 Key 翻译引擎",
            L"Translation API key missing: configure it in Settings > OCR or switch to Free Engine");
    }
    if (res.errorCode == "network") {
        return tools3000::core::trWCstrFor(
            zh,
            L"翻译网络请求失败，请检查网络连接或在设置中切换翻译引擎",
            L"Translation network request failed — check connectivity or switch provider in Settings");
    }
    if (res.errorCode == "rate_limited") {
        return tools3000::core::trWCstrFor(
            zh,
            L"翻译服务触发频率限制，请稍后重试或切换其他翻译引擎",
            L"Translation service rate-limited — please retry later or switch provider");
    }
    return tools3000::core::trWCstrFor(
        zh,
        L"原位翻译失败，请稍后重试或在设置中测试翻译连通性",
        L"In-place translation failed — please retry or test connection in Settings");
}

struct OverlayPalette {
    bool isDark = true;
    D2D1_COLOR_F bg{};
    D2D1_COLOR_F border{};
    D2D1_COLOR_F text{};
    D2D1_COLOR_F muted{};
    D2D1_COLOR_F btn{};
    D2D1_COLOR_F btnHover{};
    D2D1_COLOR_F accent{};
    D2D1_COLOR_F accentSubtle{};
    D2D1_COLOR_F selection{};
};

OverlayPalette resolveOverlayPalette() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string themePref = cfg.get<std::string>("/general/theme", "system");
    const bool isDark = (themePref == "light")
        ? false
        : (themePref == "dark" ? true : tools3000::core::WinUtils::isSystemDarkMode());
    const std::string accentStr = cfg.get<std::string>("/general/accentColor", "blue");
    const auto rgb = (!accentStr.empty() && accentStr.front() == '#')
        ? tools3000::core::parseHexColor(accentStr)
        : tools3000::core::getAccentColorRGB(accentStr == "emerald" ? "mint" : accentStr);

    OverlayPalette p{};
    p.isDark = isDark;
    p.accent = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 1.0f);
    if (isDark) {
        p.bg = D2D1::ColorF(15.0f / 255.0f, 18.0f / 255.0f, 25.0f / 255.0f, 0.96f);
        p.border = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.54f);
        p.text = D2D1::ColorF(248.0f / 255.0f, 250.0f / 255.0f, 252.0f / 255.0f, 1.0f);
        p.muted = D2D1::ColorF(148.0f / 255.0f, 163.0f / 255.0f, 184.0f / 255.0f, 0.94f);
        p.btn = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f);
        p.btnHover = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f);
        p.accentSubtle = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.24f);
        p.selection = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.36f);
    } else {
        p.bg = D2D1::ColorF(250.0f / 255.0f, 251.0f / 255.0f, 253.0f / 255.0f, 0.97f);
        p.border = D2D1::ColorF(rgb.r * 0.65f + 0.06f, rgb.g * 0.65f + 0.09f, rgb.b * 0.65f + 0.16f, 0.34f);
        p.text = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 1.0f);
        p.muted = D2D1::ColorF(100.0f / 255.0f, 116.0f / 255.0f, 139.0f / 255.0f, 0.96f);
        p.btn = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.06f);
        p.btnHover = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.12f);
        p.accentSubtle = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.16f);
        p.selection = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.25f);
    }
    return p;
}

} // namespace

InPlaceTranslationOutput executeInPlaceTranslationPipeline(
    const cv::Mat& sourceImage,
    const std::vector<tools3000::ocr::OcrResult>& ocrLines,
    const std::vector<tools3000::ocr::OcrQrResult>& qrCodes,
    const std::string& targetLangOverride,
    const std::atomic<bool>* cancelFlag,
    std::function<void(std::wstring)> onStageText) {
    InPlaceTranslationOutput out{};
    const bool zh = isZhUi();
    if (sourceImage.empty()) {
        out.friendlyError = tools3000::core::trWCstrFor(
            zh, L"未识别到可翻译文字", L"No translatable text recognized");
        return out;
    }

    // 转换 OCR 行到 PinOcrBlock 并避让二维码区域
    std::vector<cv::Rect> qrBoxes;
    std::vector<cv::Rect> extraObstacles;
    extraObstacles.reserve(ocrLines.size() + qrCodes.size());
    for (const auto& q : qrCodes) {
        if (q.boundingBox.width > 0 && q.boundingBox.height > 0) {
            qrBoxes.push_back(q.boundingBox);
            extraObstacles.push_back(q.boundingBox);
        }
    }
    auto overlapsQr = [&](const cv::Rect& rc) noexcept -> bool {
        if (rc.area() <= 0) return false;
        const cv::Point center(rc.x + rc.width / 2, rc.y + rc.height / 2);
        for (const auto& q : qrBoxes) {
            const cv::Rect pad(q.x - 4, q.y - 4, q.width + 8, q.height + 8);
            if (pad.contains(center)) return true;
            const cv::Rect inter = rc & pad;
            if (inter.area() * 10 >= rc.area() * 4) return true;
        }
        return false;
    };

    std::vector<PinOcrBlock> inputBlocks;
    inputBlocks.reserve(ocrLines.size());
    for (const auto& line : ocrLines) {
        if (line.box.width > 0 && line.box.height > 0) {
            extraObstacles.push_back(line.box);
        }
        if (overlapsQr(line.box)) continue;
        inputBlocks.push_back(PinOcrBlock{
            line.text, line.box, line.charBoxes, line.layoutRegionId, line.alignedRowId
        });
    }

    auto paragraphs = InPlaceTranslateEngine::buildTranslationParagraphs(
        inputBlocks, cv::Size(sourceImage.cols, sourceImage.rows), {}, sourceImage);
    if (paragraphs.empty()) {
        out.friendlyError = tools3000::core::trWCstrFor(
            zh, L"未识别到可翻译文字", L"No translatable text recognized");
        return out;
    }

    const auto settings = tools3000::core::translate::TranslationService::instance().loadSettings();
    const std::string effectivePref = !targetLangOverride.empty()
        ? PinTranslateTargetParam::normalizeCode(targetLangOverride)
        : PinTranslateTargetParam::loadPersistedTargetLang();

    tools3000::core::translate::TranslationBatchRequest req;
    req.uiLanguageCode = tools3000::core::UiI18n::getEffectiveLanguageTag();
    if (!effectivePref.empty() && effectivePref != "auto") {
        req.targetLangOverride = effectivePref;
        req.lockTargetLanguage = true;
    }
    req.texts.reserve(paragraphs.size());
    for (const auto& p : paragraphs) {
        req.texts.push_back(p.originalText);
    }

    if (onStageText) {
        onStageText(zh
            ? (L"正在翻译 " + std::to_wstring(paragraphs.size()) + L" 段文字...")
            : (L"Translating " + std::to_wstring(paragraphs.size()) + L" blocks..."));
    }

    auto batchRes = tools3000::core::translate::TranslationService::instance()
                        .translateBatchWithSettings(req, settings, cancelFlag);
    if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
        return out;
    }
    if (!batchRes.success || batchRes.translations.size() != paragraphs.size()) {
        out.friendlyError = buildFriendlyError(batchRes, zh);
        return out;
    }

    if (onStageText) {
        const bool hasAiInpaint = AiInpaintEngine::instance().isModelInstalled();
        onStageText(hasAiInpaint
            ? (zh ? L"正在排版与 AI 无痕纹理修复..." : L"Typesetting & AI texture inpainting...")
            : (zh ? L"正在无痕原位渲染译图..." : L"Rendering in-place translation..."));
    }
    for (size_t i = 0; i < paragraphs.size(); ++i) {
        paragraphs[i].translatedText = batchRes.translations[i];
    }

    auto renderRes = InPlaceTranslateEngine::renderTranslatedCanvas(
        sourceImage, std::move(paragraphs), batchRes.effectiveTargetLang, extraObstacles);
    if (!renderRes.success || renderRes.renderedCount == 0 || renderRes.translatedCanvas.empty()) {
        out.friendlyError = tools3000::core::trWCstrFor(
            zh,
            L"未发现可翻译正文（代码标识、文件名或路径保持原样）",
            L"No translatable prose found (code identifiers, filenames or paths kept as-is)");
        return out;
    }

    out.success = true;
    out.translatedImage = std::move(renderRes.translatedCanvas);
    out.paragraphs = std::move(renderRes.paragraphs);
    out.translatedText = InPlaceTranslateEngine::joinTranslatedTexts(out.paragraphs);
    out.effectiveTargetLang = batchRes.effectiveTargetLang;
    out.providerUsed = batchRes.providerUsed;
    {
        std::string shortUtf8;
        std::string detailUtf8;
        tools3000::core::translate::TranslationService::formatProviderSummary(
            settings, batchRes, zh, shortUtf8, detailUtf8);
        out.providerShort = tools3000::core::WinUtils::utf8ToWstring(shortUtf8);
        out.providerDetail = tools3000::core::WinUtils::utf8ToWstring(detailUtf8);
    }
    return out;
}

TransientResultOverlay::TransientResultOverlay(const cv::Mat& sourceImage,
                                               const RECT& captureScreenRect,
                                               Mode mode,
                                               Callbacks callbacks)
    : m_mode(mode),
      m_callbacks(std::move(callbacks)),
      m_captureRect(captureScreenRect),
      m_sourceImageRaw(sourceImage.clone()),
      m_sourceImageBgra(toPremultipliedBgra(sourceImage)) {}

TransientResultOverlay::~TransientResultOverlay() {
    m_closed.store(true, std::memory_order_release);
    if (m_cancelFlag) m_cancelFlag->store(true, std::memory_order_release);
    discardResources();
    if (m_hwnd && IsWindow(m_hwnd)) {
        DestroyWindow(m_hwnd);
    }
    m_hwnd = nullptr;
}

void TransientResultOverlay::registerInstance(const std::shared_ptr<TransientResultOverlay>& inst) {
    std::lock_guard<std::mutex> lock(g_instancesMutex);
    g_instances.push_back(inst);
}

void TransientResultOverlay::unregisterInstance(TransientResultOverlay* inst) {
    std::lock_guard<std::mutex> lock(g_instancesMutex);
    g_instances.erase(
        std::remove_if(g_instances.begin(), g_instances.end(),
                       [inst](const std::shared_ptr<TransientResultOverlay>& p) {
                           return !p || p.get() == inst;
                       }),
        g_instances.end());
}

size_t TransientResultOverlay::activeCount() noexcept {
    std::lock_guard<std::mutex> lock(g_instancesMutex);
    return g_instances.size();
}

void TransientResultOverlay::closeAll() {
    std::vector<std::shared_ptr<TransientResultOverlay>> snapshot;
    {
        std::lock_guard<std::mutex> lock(g_instancesMutex);
        snapshot = g_instances;
    }
    for (auto& inst : snapshot) {
        if (inst) inst->close();
    }
}

void TransientResultOverlay::shutdownAll() {
    g_shuttingDown.store(true, std::memory_order_release);
    closeAll();
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(3);
    while (g_activeWorkers.load(std::memory_order_acquire) > 0 &&
           std::chrono::steady_clock::now() < deadline) {
        std::this_thread::sleep_for(std::chrono::milliseconds(15));
    }
}

std::shared_ptr<TransientResultOverlay> TransientResultOverlay::create(
    const cv::Mat& sourceImage,
    const RECT& captureScreenRect,
    Mode mode,
    Callbacks callbacks,
    bool startAsyncWork) {
    if (sourceImage.empty() || g_shuttingDown.load(std::memory_order_acquire)) return nullptr;
    g_shuttingDown.store(false, std::memory_order_release);
    std::shared_ptr<TransientResultOverlay> inst(
        new TransientResultOverlay(sourceImage, captureScreenRect, mode, std::move(callbacks)));
    if (!inst->initWindow()) return nullptr;
    registerInstance(inst);
    if (startAsyncWork) {
        inst->startOcrAndOptionalTranslate(mode == Mode::Translate);
    } else {
        inst->render();
    }
    return inst;
}

std::shared_ptr<TransientResultOverlay> TransientResultOverlay::createWithRecognizedPage(
    const cv::Mat& sourceImage,
    const RECT& captureScreenRect,
    Mode mode,
    tools3000::ocr::OcrPageExtraction recognizedPage,
    Callbacks callbacks,
    bool autoTranslateIfTranslateMode) {
    if (sourceImage.empty() || g_shuttingDown.load(std::memory_order_acquire)) return nullptr;
    g_shuttingDown.store(false, std::memory_order_release);
    std::shared_ptr<TransientResultOverlay> inst(
        new TransientResultOverlay(sourceImage, captureScreenRect, mode, std::move(callbacks)));
    inst->m_ocrLines = std::move(recognizedPage.lines);
    inst->m_ocrQrCodes = std::move(recognizedPage.qrCodes);
    inst->m_ocrEngineSources = std::move(recognizedPage.engineSources);
    inst->m_ocrElapsedMs = recognizedPage.elapsedMs;
    inst->m_ocrDone = true;
    if (!inst->initWindow()) return nullptr;
    registerInstance(inst);
    if (mode == Mode::Translate && autoTranslateIfTranslateMode) {
        inst->startTranslateTask({});
    } else {
        inst->render();
    }
    return inst;
}

bool TransientResultOverlay::initWindow() {
    HMODULE hMod = nullptr;
    if (!GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            reinterpret_cast<LPCWSTR>(&TransientResultOverlay::wndProc), &hMod) || !hMod) {
        hMod = GetModuleHandleW(nullptr);
    }
    m_instance = hMod;

    WNDCLASSEXW wc{sizeof(wc)};
    wc.style = CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS;
    wc.lpfnWndProc = wndProc;
    wc.hInstance = m_instance;
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.lpszClassName = kOverlayWindowClass;
    if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
        LOG_ERROR("TransientResultOverlay class registration failed, error={}", GetLastError());
        return false;
    }

    m_hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        kOverlayWindowClass, L"Transient Result", WS_POPUP,
        0, 0, 1, 1, nullptr, nullptr, m_instance, this);
    if (!m_hwnd) {
        LOG_ERROR("TransientResultOverlay window creation failed, error={}", GetLastError());
        return false;
    }
    m_imeGuard.sync(m_hwnd, /*allowTextInput=*/false, /*force=*/true);
    SetWindowDisplayAffinity(m_hwnd, WDA_NONE);
    if (!createResources()) {
        DestroyWindow(m_hwnd);
        m_hwnd = nullptr;
        return false;
    }

    layoutWindowForScale();
    ShowWindow(m_hwnd, SW_SHOW);
    SetForegroundWindow(m_hwnd);
    SetFocus(m_hwnd);
    return true;
}

bool TransientResultOverlay::createResources() {
    if (!m_d2dFactory && FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf()))) {
        return false;
    }
    if (!m_dwriteFactory && FAILED(DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory), &m_dwriteFactory))) {
        return false;
    }
    if (!m_renderTarget) {
        const auto props = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f, D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE, D2D1_FEATURE_LEVEL_DEFAULT);
        if (FAILED(m_d2dFactory->CreateDCRenderTarget(&props, &m_renderTarget))) {
            return false;
        }
    }

    HMONITOR mon = MonitorFromRect(&m_captureRect, MONITOR_DEFAULTTONEAREST);
    if (!mon) mon = tools3000::core::dpi::activeMonitor();
    m_dpiScale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);

    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeW = tools3000::core::resolveInstalledUiLocaleNameW();
    m_btnFormat.Reset();
    m_hintFormat.Reset();
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            12.0f * m_dpiScale, localeW, &m_btnFormat)) ||
        FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            11.8f * m_dpiScale, localeW, &m_hintFormat))) {
        return false;
    }
    m_btnFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_btnFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_btnFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    m_hintFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_hintFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

    uploadBitmaps();
    return true;
}

void TransientResultOverlay::discardResources() {
    m_sourceBitmap.Reset();
    m_translatedBitmap.Reset();
    m_btnFormat.Reset();
    m_hintFormat.Reset();
    m_renderTarget.Reset();
    releaseSurface();
}

void TransientResultOverlay::releaseSurface() {
    if (m_renderTarget) {
        RECT empty{0, 0, 0, 0};
        m_renderTarget->BindDC(nullptr, &empty);
    }
    if (m_memoryDc && m_previousBitmap) SelectObject(m_memoryDc, m_previousBitmap);
    m_previousBitmap = nullptr;
    if (m_bitmap) DeleteObject(m_bitmap);
    if (m_memoryDc) DeleteDC(m_memoryDc);
    if (m_screenDc) ReleaseDC(nullptr, m_screenDc);
    m_bitmap = nullptr;
    m_memoryDc = nullptr;
    m_screenDc = nullptr;
    m_pixels = nullptr;
    m_surfaceWidth = 0;
    m_surfaceHeight = 0;
}

bool TransientResultOverlay::ensureSurface(int width, int height) {
    if (width <= 0 || height <= 0) return false;
    if (m_bitmap && m_surfaceWidth == width && m_surfaceHeight == height) return true;
    releaseSurface();
    m_screenDc = GetDC(nullptr);
    m_memoryDc = m_screenDc ? CreateCompatibleDC(m_screenDc) : nullptr;
    if (!m_screenDc || !m_memoryDc) {
        releaseSurface();
        return false;
    }
    BITMAPINFO bi{};
    bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bi.bmiHeader.biWidth = width;
    bi.bmiHeader.biHeight = -height;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    m_bitmap = CreateDIBSection(m_screenDc, &bi, DIB_RGB_COLORS, &m_pixels, nullptr, 0);
    if (!m_bitmap || !m_pixels) {
        releaseSurface();
        return false;
    }
    m_previousBitmap = SelectObject(m_memoryDc, m_bitmap);
    if (!m_previousBitmap || m_previousBitmap == HGDI_ERROR) {
        m_previousBitmap = nullptr;
        releaseSurface();
        return false;
    }
    m_surfaceWidth = width;
    m_surfaceHeight = height;
    return true;
}

void TransientResultOverlay::uploadBitmaps() {
    m_sourceBitmap.Reset();
    m_translatedBitmap.Reset();
    if (!m_renderTarget) return;
    const auto props = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f);
    if (!m_sourceImageBgra.empty()) {
        m_renderTarget->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(m_sourceImageBgra.cols),
                        static_cast<UINT32>(m_sourceImageBgra.rows)),
            m_sourceImageBgra.data, static_cast<UINT32>(m_sourceImageBgra.step),
            props, &m_sourceBitmap);
    }
    if (!m_translatedImageBgra.empty()) {
        m_renderTarget->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(m_translatedImageBgra.cols),
                        static_cast<UINT32>(m_translatedImageBgra.rows)),
            m_translatedImageBgra.data, static_cast<UINT32>(m_translatedImageBgra.step),
            props, &m_translatedBitmap);
    }
}

void TransientResultOverlay::layoutWindowForScale() {
    if (!m_hwnd || m_sourceImageBgra.empty()) return;
    HMONITOR mon = MonitorFromRect(&m_captureRect, MONITOR_DEFAULTTONEAREST);
    if (!mon) mon = tools3000::core::dpi::activeMonitor();
    const RECT work = tools3000::core::dpi::workArea(mon);
    m_dpiScale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);

    const float pad = kBaseShadowPad * m_dpiScale;
    const float barH = kBaseBarHeight * m_dpiScale;
    const float barGap = kBaseBarGap * m_dpiScale;
    const float minBarW = (hasTranslation() ? 550.0f : (m_mode == Mode::Translate ? 380.0f : 310.0f)) * m_dpiScale;

    const int maxImgW = (std::max)(120, static_cast<int>(work.right - work.left) - static_cast<int>(pad * 2 + 24));
    const int maxImgH = (std::max)(80, static_cast<int>(work.bottom - work.top) - static_cast<int>(pad * 2 + barH + barGap + 24));
    const float fit = (std::min)(
        1.0f,
        (std::min)(static_cast<float>(maxImgW) / static_cast<float>(m_sourceImageBgra.cols),
                   static_cast<float>(maxImgH) / static_cast<float>(m_sourceImageBgra.rows)));
    const float drawW = std::clamp(static_cast<float>(m_sourceImageBgra.cols) * fit * m_zoom,
                                   48.0f * m_dpiScale, static_cast<float>(maxImgW));
    const float drawH = std::clamp(static_cast<float>(m_sourceImageBgra.rows) * fit * m_zoom,
                                   32.0f * m_dpiScale, static_cast<float>(maxImgH));

    const int winW = static_cast<int>(std::ceil((std::max)(drawW, minBarW) + pad * 2.0f));
    const int winH = static_cast<int>(std::ceil(drawH + barH + barGap + pad * 2.0f));

    // 原地无缝锚定在截图原始像素位置，必要时自动翻转操作条到顶部防越界
    int imgScreenX = m_captureRect.left;
    int imgScreenY = m_captureRect.top;
    if (m_captureRect.right <= m_captureRect.left || m_captureRect.bottom <= m_captureRect.top) {
        imgScreenX = work.left + (work.right - work.left - static_cast<int>(drawW)) / 2;
        imgScreenY = work.top + (work.bottom - work.top - static_cast<int>(drawH)) / 2;
    }

    const int bottomOverflow = (imgScreenY + static_cast<int>(drawH + barGap + barH + pad)) - work.bottom;
    const int topRoom = imgScreenY - work.top;
    m_barOnTop = (bottomOverflow > 0 && topRoom >= static_cast<int>(barH + barGap + pad));

    const float imgOffsetX = (static_cast<float>(winW) - drawW) * 0.5f;
    int winX = imgScreenX - static_cast<int>(std::lround(imgOffsetX));
    int winY = m_barOnTop
        ? (imgScreenY - static_cast<int>(std::lround(pad + barH + barGap)))
        : (imgScreenY - static_cast<int>(std::lround(pad)));

    winX = std::clamp(winX, static_cast<int>(work.left), (std::max)(static_cast<int>(work.left), static_cast<int>(work.right) - winW));
    winY = std::clamp(winY, static_cast<int>(work.top), (std::max)(static_cast<int>(work.top), static_cast<int>(work.bottom) - winH));

    SetWindowPos(m_hwnd, HWND_TOPMOST, winX, winY, winW, winH, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
}

void TransientResultOverlay::releaseOverlayResources() {
    discardResources();
    m_sourceImageRaw.release();
    m_sourceImageBgra.release();
    m_translatedImageRaw.release();
    m_translatedImageBgra.release();
    m_ocrLines.clear();
    m_ocrQrCodes.clear();
    m_translatedParagraphs.clear();
    tools3000::core::WinUtils::trimWorkingSet();
}

void TransientResultOverlay::close() {
    if (m_closed.exchange(true, std::memory_order_acq_rel)) return;
    if (m_cancelFlag) m_cancelFlag->store(true, std::memory_order_release);
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdSpin);
        KillTimer(m_hwnd, kTimerIdNotice);
        KillTimer(m_hwnd, kTimerIdDeepOcrPoll);
        if (GetCapture() == m_hwnd) ReleaseCapture();
        ShowWindow(m_hwnd, SW_HIDE);
        DestroyWindow(m_hwnd);
    }
    m_imeGuard.reset();
    m_hwnd = nullptr;
    releaseOverlayResources();
    unregisterInstance(this);
}

void TransientResultOverlay::startOcrAndOptionalTranslate(bool runTranslateAfterOcr) {
    if (!isAlive() || m_sourceImageRaw.empty()) return;
    const uint64_t gen = m_taskGen.fetch_add(1, std::memory_order_acq_rel) + 1;
    auto cancelFlag = std::make_shared<std::atomic<bool>>(false);
    if (m_cancelFlag) m_cancelFlag->store(true, std::memory_order_release);
    m_cancelFlag = cancelFlag;
    m_busy.store(true, std::memory_order_release);
    const bool zh = isZhUi();
    m_stageText = runTranslateAfterOcr
        ? (zh ? L"正在识别并准备原位翻译..." : L"Recognizing text for translation...")
        : (zh ? L"正在识别文字..." : L"Recognizing text...");
    if (m_hwnd) {
        SetTimer(m_hwnd, kTimerIdSpin, kSpinIntervalMs, nullptr);
        render();
    }

    std::weak_ptr<TransientResultOverlay> weakSelf = shared_from_this();
    cv::Mat imgCopy = m_sourceImageRaw.clone();
    std::string traceId = tools3000::core::TraceId::current();
    g_activeWorkers.fetch_add(1, std::memory_order_acq_rel);

    std::thread([weakSelf, imgCopy = std::move(imgCopy), runTranslateAfterOcr, gen, cancelFlag, traceId]() mutable {
        struct WorkerGuard {
            ~WorkerGuard() { g_activeWorkers.fetch_sub(1, std::memory_order_acq_rel); }
        } guard;
        tools3000::core::TraceId::setCurrent(traceId);
        if (g_shuttingDown.load(std::memory_order_acquire) || cancelFlag->load(std::memory_order_acquire)) return;

        tools3000::ocr::OcrPageExtraction page;
        try {
            page = tools3000::ocr::OcrEngine::instance().extractPage(imgCopy);
        } catch (const std::exception& e) {
            LOG_ERROR("TransientResultOverlay OCR failed: {}", e.what());
        } catch (...) {
            LOG_ERROR("TransientResultOverlay OCR unknown exception");
        }

        if (g_shuttingDown.load(std::memory_order_acquire) || cancelFlag->load(std::memory_order_acquire)) return;

        InPlaceTranslationOutput transOut{};
        if (runTranslateAfterOcr && !page.lines.empty()) {
            transOut = executeInPlaceTranslationPipeline(
                imgCopy, page.lines, page.qrCodes, {}, cancelFlag.get(),
                [weakSelf, gen](std::wstring stage) {
                    tools3000::core::MainThreadDispatcher::instance().post([weakSelf, gen, stage = std::move(stage)]() mutable {
                        auto self = weakSelf.lock();
                        if (!self || !self->isAlive() || self->m_taskGen.load() != gen) return;
                        self->m_stageText = std::move(stage);
                        self->render();
                    });
                });
        }

        if (g_shuttingDown.load(std::memory_order_acquire) || cancelFlag->load(std::memory_order_acquire)) return;

        tools3000::core::MainThreadDispatcher::instance().post(
            [weakSelf, gen, runTranslateAfterOcr, page = std::move(page), transOut = std::move(transOut)]() mutable {
                auto self = weakSelf.lock();
                if (!self || !self->isAlive() || self->m_taskGen.load() != gen) return;
                self->m_busy.store(false, std::memory_order_release);
                self->m_stageText.clear();
                if (self->m_hwnd) KillTimer(self->m_hwnd, kTimerIdSpin);

                self->m_ocrLines = std::move(page.lines);
                self->m_ocrQrCodes = std::move(page.qrCodes);
                self->m_ocrEngineSources = std::move(page.engineSources);
                self->m_ocrElapsedMs = page.elapsedMs;
                self->m_ocrDone = true;

                const bool zhNow = isZhUi();
                if (runTranslateAfterOcr) {
                    if (transOut.success && !transOut.translatedImage.empty()) {
                        self->m_translatedImageRaw = std::move(transOut.translatedImage);
                        self->m_translatedImageBgra = toPremultipliedBgra(self->m_translatedImageRaw);
                        self->m_translatedParagraphs = std::move(transOut.paragraphs);
                        self->m_translatedText = std::move(transOut.translatedText);
                        self->m_targetLang = std::move(transOut.effectiveTargetLang);
                        self->m_providerUsed = std::move(transOut.providerUsed);
                        self->m_providerShort = std::move(transOut.providerShort);
                        self->m_providerDetail = std::move(transOut.providerDetail);
                        self->m_showingTranslation = true;
                        self->m_peekingOriginal = false;
                        self->uploadBitmaps();
                        self->layoutWindowForScale();
                    } else {
                        const std::wstring err = !transOut.friendlyError.empty()
                            ? transOut.friendlyError
                            : (self->m_ocrLines.empty()
                                ? tools3000::core::trWCstrFor(zhNow, L"未识别到可翻译文字", L"No translatable text recognized")
                                : tools3000::core::trWCstrFor(
                                      zhNow,
                                      L"原位翻译失败，请稍后重试或在设置中测试翻译连通性",
                                      L"In-place translation failed — please retry or test connection in Settings"));
                        self->m_noticeText = err;
                        self->m_noticeUntilTick = GetTickCount64() + 3000ULL;
                        if (self->m_hwnd) SetTimer(self->m_hwnd, kTimerIdNotice, 3050, nullptr);
                    }
                } else {
                    if (self->m_ocrLines.empty() && self->m_ocrQrCodes.empty()) {
                        self->m_noticeText = zhNow ? L"未识别到文字" : L"No text recognized";
                        self->m_noticeUntilTick = GetTickCount64() + 2200ULL;
                        if (self->m_hwnd) SetTimer(self->m_hwnd, kTimerIdNotice, 2250, nullptr);
                    } else if (tools3000::core::ConfigManager::instance().get<bool>("/ocr/copyResult", true)) {
                        const auto result = tools3000::ocr::collectOcrPageText(
                            self->m_ocrLines, self->m_ocrQrCodes);
                        tools3000::ocr::copyOcrTextToClipboard(
                            result.text, result.source, &self->m_ocrLines);
                    }
                }
                self->render();
            });
    }).detach();
}

void TransientResultOverlay::startTranslateTask(const std::string& targetLangOverride) {
    if (!isAlive() || m_sourceImageRaw.empty()) return;
    if (!m_ocrDone) {
        startOcrAndOptionalTranslate(true);
        return;
    }
    const uint64_t gen = m_taskGen.fetch_add(1, std::memory_order_acq_rel) + 1;
    auto cancelFlag = std::make_shared<std::atomic<bool>>(false);
    if (m_cancelFlag) m_cancelFlag->store(true, std::memory_order_release);
    m_cancelFlag = cancelFlag;
    m_busy.store(true, std::memory_order_release);
    m_stageText = isZhUi() ? L"正在原位翻译..." : L"Translating...";
    if (m_hwnd) {
        SetTimer(m_hwnd, kTimerIdSpin, kSpinIntervalMs, nullptr);
        render();
    }

    std::weak_ptr<TransientResultOverlay> weakSelf = shared_from_this();
    cv::Mat imgCopy = m_sourceImageRaw.clone();
    auto linesCopy = m_ocrLines;
    auto qrCopy = m_ocrQrCodes;
    std::string traceId = tools3000::core::TraceId::current();
    g_activeWorkers.fetch_add(1, std::memory_order_acq_rel);

    std::thread([weakSelf, imgCopy = std::move(imgCopy), linesCopy = std::move(linesCopy),
                 qrCopy = std::move(qrCopy), targetLangOverride, gen, cancelFlag, traceId]() mutable {
        struct WorkerGuard {
            ~WorkerGuard() { g_activeWorkers.fetch_sub(1, std::memory_order_acq_rel); }
        } guard;
        tools3000::core::TraceId::setCurrent(traceId);
        if (g_shuttingDown.load(std::memory_order_acquire) || cancelFlag->load(std::memory_order_acquire)) return;

        auto transOut = executeInPlaceTranslationPipeline(
            imgCopy, linesCopy, qrCopy, targetLangOverride, cancelFlag.get(),
            [weakSelf, gen](std::wstring stage) {
                tools3000::core::MainThreadDispatcher::instance().post([weakSelf, gen, stage = std::move(stage)]() mutable {
                    auto self = weakSelf.lock();
                    if (!self || !self->isAlive() || self->m_taskGen.load() != gen) return;
                    self->m_stageText = std::move(stage);
                    self->render();
                });
            });

        if (g_shuttingDown.load(std::memory_order_acquire) || cancelFlag->load(std::memory_order_acquire)) return;

        tools3000::core::MainThreadDispatcher::instance().post(
            [weakSelf, gen, transOut = std::move(transOut)]() mutable {
                auto self = weakSelf.lock();
                if (!self || !self->isAlive() || self->m_taskGen.load() != gen) return;
                self->m_busy.store(false, std::memory_order_release);
                self->m_stageText.clear();
                if (self->m_hwnd) KillTimer(self->m_hwnd, kTimerIdSpin);
                if (transOut.success && !transOut.translatedImage.empty()) {
                    self->m_translatedImageRaw = std::move(transOut.translatedImage);
                    self->m_translatedImageBgra = toPremultipliedBgra(self->m_translatedImageRaw);
                    self->m_translatedParagraphs = std::move(transOut.paragraphs);
                    self->m_translatedText = std::move(transOut.translatedText);
                    self->m_targetLang = std::move(transOut.effectiveTargetLang);
                    self->m_providerUsed = std::move(transOut.providerUsed);
                    self->m_providerShort = std::move(transOut.providerShort);
                    self->m_providerDetail = std::move(transOut.providerDetail);
                    self->m_showingTranslation = true;
                    self->m_peekingOriginal = false;
                    self->m_mode = Mode::Translate;
                    self->uploadBitmaps();
                    self->layoutWindowForScale();
                } else {
                    self->m_noticeText = !transOut.friendlyError.empty()
                        ? transOut.friendlyError
                        : (isZhUi() ? L"原位翻译失败" : L"Translation failed");
                    self->m_noticeUntilTick = GetTickCount64() + 3000ULL;
                    if (self->m_hwnd) SetTimer(self->m_hwnd, kTimerIdNotice, 3050, nullptr);
                }
                self->render();
            });
    }).detach();
}

void TransientResultOverlay::toggleTranslationView() {
    if (!hasTranslation()) {
        triggerTranslate();
        return;
    }
    m_peekingOriginal = false;
    m_holdingPeekBtn = false;
    m_holdingSpacePeek = false;
    m_showingTranslation = !m_showingTranslation;
    render();
}

void TransientResultOverlay::setPeekOriginal(bool peeking) {
    if (!hasTranslation() || !m_showingTranslation) {
        if (m_peekingOriginal) {
            m_peekingOriginal = false;
            if (m_hwnd && IsWindowVisible(m_hwnd)) render();
        }
        return;
    }
    if (m_peekingOriginal == peeking) return;
    m_peekingOriginal = peeking;
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
}

void TransientResultOverlay::triggerTranslate(const std::string& targetLangOverride) {
    startTranslateTask(targetLangOverride);
}

void TransientResultOverlay::injectTranslationForTest(cv::Mat translatedImage, std::string translatedText) {
    m_translatedImageRaw = translatedImage.clone();
    m_translatedImageBgra = toPremultipliedBgra(m_translatedImageRaw);
    m_translatedText = std::move(translatedText);
    m_showingTranslation = !m_translatedImageBgra.empty();
    m_peekingOriginal = false;
    m_busy.store(false, std::memory_order_release);
    uploadBitmaps();
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        layoutWindowForScale();
        render();
    }
}

std::string TransientResultOverlay::selectedLinesTextUtf8() const {
    std::string out;
    for (int idx : m_selectedLines) {
        if (idx < 0 || idx >= static_cast<int>(m_ocrLines.size())) continue;
        if (!out.empty()) out += "\r\n";
        out += m_ocrLines[idx].text;
    }
    return out;
}

bool TransientResultOverlay::copyActiveText() {
    const bool zh = isZhUi();
    tools3000::ocr::OcrPageText payload;
    const bool copyingTranslation = isShowingTranslation() && !m_translatedText.empty();
    if (copyingTranslation) {
        payload.text = m_translatedText;
        payload.source = tools3000::ocr::OcrTextSource::Translation;
    } else if (!m_selectedLines.empty()) {
        payload.text = selectedLinesTextUtf8();
        payload.source = tools3000::ocr::OcrTextSource::Selection;
    } else {
        payload = tools3000::ocr::collectOcrPageText(m_ocrLines, m_ocrQrCodes);
    }
    if (payload.text.empty()) return false;
    const bool ok = tools3000::ocr::copyOcrTextToClipboard(
        payload.text,
        payload.source,
        payload.source == tools3000::ocr::OcrTextSource::Body ? &m_ocrLines : nullptr);
    m_noticeText = ok
        ? (isShowingTranslation()
            ? (zh ? L"已复制译文" : L"Translated text copied")
            : (!m_selectedLines.empty()
                ? (zh ? L"已复制选中文字" : L"Selection copied")
                : (zh ? L"已复制全部文字" : L"All text copied")))
        : (zh ? L"复制失败" : L"Copy failed");
    m_noticeUntilTick = GetTickCount64() + 1800ULL;
    if (m_hwnd) {
        SetTimer(m_hwnd, kTimerIdNotice, 1850, nullptr);
        render();
    }
    return ok;
}

bool TransientResultOverlay::copyTranslatedImage() {
    if (m_translatedImageRaw.empty()) return false;
    const bool zh = isZhUi();
    const bool ok = ClipboardUtils::copyImageToClipboard(m_translatedImageRaw, L"", m_hwnd);
    m_noticeText = ok
        ? tools3000::core::trWCstrFor(zh, L"已复制译图", L"Translated image copied")
        : tools3000::core::trWCstrFor(zh, L"复制失败", L"Copy failed");
    m_noticeUntilTick = GetTickCount64() + 1800ULL;
    if (m_hwnd) {
        SetTimer(m_hwnd, kTimerIdNotice, 1850, nullptr);
        render();
    }
    return ok;
}

bool TransientResultOverlay::saveTranslatedImageToPath(const std::wstring& filePath) {
    if (m_translatedImageRaw.empty() || filePath.empty()) return false;

    std::filesystem::path outPath(filePath);
    std::wstring ext = tools3000::core::WinUtils::toLower(outPath.extension().wstring());
    if (ext.empty()) {
        ext = L".png";
        outPath += ext;
    }
    if (ext == L".jpeg") ext = L".jpg";
    std::string encodeExt = tools3000::core::WinUtils::wstringToUtf8(ext);
    if (encodeExt != ".png" && encodeExt != ".jpg" && encodeExt != ".webp" && encodeExt != ".bmp") {
        encodeExt = ".png";
    }

    std::vector<uchar> encoded;
    std::vector<int> params;
    if (encodeExt == ".jpg") {
        params = {cv::IMWRITE_JPEG_QUALITY, 95};
    } else if (encodeExt == ".webp") {
        params = {cv::IMWRITE_WEBP_QUALITY, 95};
    }

    bool ok = false;
    try {
        if (cv::imencode(encodeExt, m_translatedImageRaw, encoded, params) && !encoded.empty()) {
            const std::string bytes(reinterpret_cast<const char*>(encoded.data()), encoded.size());
            ok = tools3000::core::WinUtils::atomicWriteFileWithFlush(outPath.wstring(), bytes);
        }
    } catch (const std::exception& e) {
        LOG_WARN("TransientResultOverlay: failed to encode translated image: {}", e.what());
        ok = false;
    }

    if (ok) {
        LOG_INFO("TransientResultOverlay: saved translated image to {}",
                 tools3000::core::WinUtils::pathToUtf8(outPath));
    }
    return ok;
}

bool TransientResultOverlay::saveTranslatedImage() {
    if (m_translatedImageRaw.empty()) return false;
    const bool zh = isZhUi();

    tools3000::core::FileDialogRequest req;
    req.mode = tools3000::core::FileDialogMode::SaveFile;
    req.ownerHwnd = m_hwnd;
    req.defaultExtension = L"png";
    req.defaultFileName = buildTimestampedTranslatedFileName(m_translatedImageRaw.cols, m_translatedImageRaw.rows);
    req.initialDirectory = resolveOverlaySaveDirectory();
    req.filters = {
        {tools3000::core::trWCstrFor(zh, L"PNG 图片 (*.png)", L"PNG Image (*.png)"), L"*.png"},
        {tools3000::core::trWCstrFor(zh, L"JPEG 图片 (*.jpg;*.jpeg)", L"JPEG Image (*.jpg;*.jpeg)"), L"*.jpg;*.jpeg"},
        {tools3000::core::trWCstrFor(zh, L"WebP 图片 (*.webp)", L"WebP Image (*.webp)"), L"*.webp"},
        {tools3000::core::trWCstrFor(zh, L"BMP 图片 (*.bmp)", L"BMP Image (*.bmp)"), L"*.bmp"},
    };
    const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
    if (dlgRes.cancelled) return false;
    if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
        m_noticeText = tools3000::core::trWCstrFor(zh, L"无法打开保存对话框", L"Unable to open save dialog");
        m_noticeUntilTick = GetTickCount64() + 2200ULL;
        if (m_hwnd) {
            SetTimer(m_hwnd, kTimerIdNotice, 2250, nullptr);
            render();
        }
        return false;
    }

    std::filesystem::path targetPath = dlgRes.selectedPath;
    if (targetPath.extension().empty()) {
        const wchar_t* chosenExt = (dlgRes.selectedFilterIndex == 2) ? L".jpg"
                                 : (dlgRes.selectedFilterIndex == 3) ? L".webp"
                                 : (dlgRes.selectedFilterIndex == 4) ? L".bmp" : L".png";
        targetPath += chosenExt;
    }

    const bool ok = saveTranslatedImageToPath(targetPath.wstring());
    m_noticeText = ok
        ? tools3000::core::trWCstrFor(zh, L"译图已保存", L"Translated image saved")
        : tools3000::core::trWCstrFor(zh, L"保存失败", L"Save failed");
    m_noticeUntilTick = GetTickCount64() + 2000ULL;
    if (m_hwnd) {
        SetTimer(m_hwnd, kTimerIdNotice, 2050, nullptr);
        render();
    }
    return ok;
}

TransientResultOverlay::PromotionSnapshot TransientResultOverlay::buildPromotionSnapshot() const {
    PromotionSnapshot snap{};
    snap.sourceImage = m_sourceImageRaw.clone();
    if (m_hwnd && IsWindow(m_hwnd)) {
        RECT wr{};
        GetWindowRect(m_hwnd, &wr);
        snap.screenPos = {
            wr.left + static_cast<LONG>(std::lround(m_imageRect.left)),
            wr.top + static_cast<LONG>(std::lround(m_imageRect.top))
        };
    } else {
        snap.screenPos = {m_captureRect.left, m_captureRect.top};
    }
    snap.ocrLines = m_ocrLines;
    snap.qrCodes = m_ocrQrCodes;
    snap.engineSources = m_ocrEngineSources;
    snap.ocrElapsedMs = m_ocrElapsedMs;
    if (!m_translatedImageRaw.empty()) {
        snap.translatedImage = m_translatedImageRaw.clone();
    }
    snap.translatedParagraphs = m_translatedParagraphs;
    snap.targetLang = m_targetLang;
    snap.providerUsed = m_providerUsed;
    snap.providerShort = m_providerShort;
    snap.providerDetail = m_providerDetail;
    snap.showingTranslation = isShowingTranslation();
    return snap;
}

bool TransientResultOverlay::promoteToPin() {
    if (!m_callbacks.onPinToDesktop || !isAlive()) return false;
    PromotionSnapshot snap = buildPromotionSnapshot();
    auto cb = m_callbacks.onPinToDesktop;
    if (cb(snap)) {
        close();
        return true;
    }
    return false;
}

bool TransientResultOverlay::openInWorkbench() {
    if (!m_callbacks.onOpenInWorkbench || !isAlive()) return false;
    PromotionSnapshot snap = buildPromotionSnapshot();
    auto cb = m_callbacks.onOpenInWorkbench;
    if (cb(snap)) {
        close();
        return true;
    }
    return false;
}

void TransientResultOverlay::showLanguageMenu(POINT screenPt) {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    HMENU hMenu = CreatePopupMenu();
    if (!hMenu) return;
    const bool zh = isZhUi();
    const std::string curCode = PinTranslateTargetParam::loadPersistedTargetLang();
    const auto& opts = PinTranslateTargetParam::kExplicitLanguages;
    constexpr UINT kAutoCmd = 5099;
    constexpr UINT kBaseCmd = 5100;
    AppendMenuW(hMenu, MF_STRING | (curCode == "auto" ? MF_CHECKED : 0u), kAutoCmd,
                zh ? L"智能自动（双向互译）" : L"Smart Auto (Bidirectional)");
    AppendMenuW(hMenu, MF_SEPARATOR, 0, nullptr);
    for (size_t i = 0; i < opts.size(); ++i) {
        UINT flags = MF_STRING;
        if (curCode == opts[i].code) flags |= MF_CHECKED;
        AppendMenuW(hMenu, flags, kBaseCmd + static_cast<UINT>(i), zh ? opts[i].zhMenu : opts[i].enMenu);
    }
    const UINT cmd = TrackPopupMenu(
        hMenu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTBUTTON,
        screenPt.x, screenPt.y, 0, m_hwnd, nullptr);
    DestroyMenu(hMenu);
    if (cmd == kAutoCmd) {
        tools3000::core::ConfigManager::instance().set(PinTranslateTargetParam::kConfigKey, std::string("auto"));
        triggerTranslate("auto");
    } else if (cmd >= kBaseCmd && cmd < kBaseCmd + static_cast<UINT>(opts.size())) {
        const std::string chosen = opts[cmd - kBaseCmd].code;
        tools3000::core::ConfigManager::instance().set(PinTranslateTargetParam::kConfigKey, chosen);
        triggerTranslate(chosen);
    }
}

int TransientResultOverlay::hitTestOcrLine(POINT clientPt) const noexcept {
    if (isShowingTranslation() || m_ocrLines.empty() || m_sourceImageBgra.empty()) return -1;
    if (!ptInRectF(m_imageRect, clientPt)) return -1;
    const float sx = (m_imageRect.right - m_imageRect.left) / static_cast<float>(m_sourceImageBgra.cols);
    const float sy = (m_imageRect.bottom - m_imageRect.top) / static_cast<float>(m_sourceImageBgra.rows);
    const float pad = 3.0f * m_dpiScale;
    for (int i = 0; i < static_cast<int>(m_ocrLines.size()); ++i) {
        const auto& b = m_ocrLines[i].box;
        if (b.width <= 0 || b.height <= 0) continue;
        const D2D1_RECT_F rc = D2D1::RectF(
            m_imageRect.left + b.x * sx, m_imageRect.top + b.y * sy,
            m_imageRect.left + (b.x + b.width) * sx, m_imageRect.top + (b.y + b.height) * sy);
        if (clientPt.x >= rc.left - pad && clientPt.x <= rc.right + pad &&
            clientPt.y >= rc.top - pad && clientPt.y <= rc.bottom + pad) {
            return i;
        }
    }
    return -1;
}

int TransientResultOverlay::hitTestQrCode(POINT clientPt) const noexcept {
    if (isShowingTranslation() || m_ocrQrCodes.empty() || m_sourceImageBgra.empty()) return -1;
    if (!ptInRectF(m_imageRect, clientPt)) return -1;
    const float sx = (m_imageRect.right - m_imageRect.left) / static_cast<float>(m_sourceImageBgra.cols);
    const float sy = (m_imageRect.bottom - m_imageRect.top) / static_cast<float>(m_sourceImageBgra.rows);
    for (int i = 0; i < static_cast<int>(m_ocrQrCodes.size()); ++i) {
        const auto& b = m_ocrQrCodes[i].boundingBox;
        if (b.width <= 0 || b.height <= 0) continue;
        const D2D1_RECT_F rc = D2D1::RectF(
            m_imageRect.left + b.x * sx, m_imageRect.top + b.y * sy,
            m_imageRect.left + (b.x + b.width) * sx, m_imageRect.top + (b.y + b.height) * sy);
        if (ptInRectF(rc, clientPt)) return i;
    }
    return -1;
}

void TransientResultOverlay::updateMarqueeSelection() {
    m_selectedLines.clear();
    if (m_ocrLines.empty() || m_sourceImageBgra.empty()) return;
    const float sx = (m_imageRect.right - m_imageRect.left) / static_cast<float>(m_sourceImageBgra.cols);
    const float sy = (m_imageRect.bottom - m_imageRect.top) / static_cast<float>(m_sourceImageBgra.rows);
    const D2D1_RECT_F marq = D2D1::RectF(
        static_cast<float>((std::min)(m_marqueeStart.x, m_marqueeCur.x)),
        static_cast<float>((std::min)(m_marqueeStart.y, m_marqueeCur.y)),
        static_cast<float>((std::max)(m_marqueeStart.x, m_marqueeCur.x)),
        static_cast<float>((std::max)(m_marqueeStart.y, m_marqueeCur.y)));
    for (int i = 0; i < static_cast<int>(m_ocrLines.size()); ++i) {
        const auto& b = m_ocrLines[i].box;
        if (b.width <= 0 || b.height <= 0) continue;
        const D2D1_RECT_F rc = D2D1::RectF(
            m_imageRect.left + b.x * sx, m_imageRect.top + b.y * sy,
            m_imageRect.left + (b.x + b.width) * sx, m_imageRect.top + (b.y + b.height) * sy);
        if (rectIntersectsF(marq, rc)) m_selectedLines.push_back(i);
    }
}

int TransientResultOverlay::hitTestBarButton(POINT clientPt) const noexcept {
    for (int i = 0; i < static_cast<int>(m_barButtons.size()); ++i) {
        if (ptInRectF(m_barButtons[i].rect, clientPt)) {
            return i;
        }
    }
    return -1;
}

bool TransientResultOverlay::shouldStartWindowDragAt(
    POINT clientPt,
    const D2D1_RECT_F& barRect,
    bool hitAnyBarButton,
    bool hitAnyTextBox,
    SIZE clientSize,
    float edgeBandPx,
    const D2D1_RECT_F* imageRect) noexcept {
    // 1. 胶囊按钮永远最高优先级：原样执行按钮点击，绝不误拖
    if (hitAnyBarButton) {
        return false;
    }
    // 2. 落在悬浮胶囊 barRect 内但未命中任何按钮（边距/按钮间空白/分隔线）-> 直接拖动整浮窗
    if (ptInRectF(barRect, clientPt)) {
        return true;
    }
    // 3. 落在窗口四周或图像卡片四周窄边框带 -> 即使紧挨文字框也可直接拖动整浮窗
    const float band = (std::max)(0.0f, edgeBandPx);
    if (band > 0.0f) {
        const float px = static_cast<float>(clientPt.x);
        const float py = static_cast<float>(clientPt.y);
        if (clientSize.cx > 0 && clientSize.cy > 0) {
            const float cw = static_cast<float>(clientSize.cx);
            const float ch = static_cast<float>(clientSize.cy);
            if (px >= 0.0f && px <= cw && py >= 0.0f && py <= ch) {
                const float effClientBand = (std::min)(band, (std::min)(cw, ch) * 0.25f);
                if (px <= effClientBand || px >= cw - effClientBand ||
                    py <= effClientBand || py >= ch - effClientBand) {
                    return true;
                }
            }
        }
        if (imageRect != nullptr &&
            imageRect->right > imageRect->left &&
            imageRect->bottom > imageRect->top &&
            ptInRectF(*imageRect, clientPt)) {
            const float imgW = imageRect->right - imageRect->left;
            const float imgH = imageRect->bottom - imageRect->top;
            const float effImgBand = (std::min)(band, (std::min)(imgW, imgH) * 0.22f);
            if (px <= imageRect->left + effImgBand || px >= imageRect->right - effImgBand ||
                py <= imageRect->top + effImgBand || py >= imageRect->bottom - effImgBand) {
                return true;
            }
        }
    }
    // 4. 正文文字框内（非胶囊空白且非边缘带）-> 保持原位实景划选，绝不破坏选字
    if (hitAnyTextBox) {
        return false;
    }
    // 5. 其余空白/译图区域 -> 直接流畅拖动整浮窗
    return true;
}

LPCWSTR TransientResultOverlay::resolveCursorAt(POINT clientPt) const noexcept {
    if (m_draggingWindow) {
        return IDC_SIZEALL;
    }
    if (hitTestBarButton(clientPt) >= 0) {
        return IDC_HAND;
    }
    RECT clientRc{};
    SIZE clientSz{0, 0};
    if (m_hwnd && GetClientRect(m_hwnd, &clientRc)) {
        clientSz = SIZE{clientRc.right - clientRc.left, clientRc.bottom - clientRc.top};
    }
    const float edgeBandPx = kWindowEdgeDragBandDip * ((m_dpiScale > 0.0f) ? m_dpiScale : 1.0f);
    if (shouldStartWindowDragAt(
            clientPt, m_barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
            clientSz, edgeBandPx, &m_imageRect)) {
        return IDC_SIZEALL;
    }
    const int hovQr = hitTestQrCode(clientPt);
    if (hovQr >= 0) {
        return IDC_HAND;
    }
    const int hovLine = (!isShowingTranslation() && !m_busy.load(std::memory_order_acquire))
        ? hitTestOcrLine(clientPt)
        : -1;
    if (hovLine >= 0) {
        return IDC_IBEAM;
    }
    if (ptInRectF(m_imageRect, clientPt)) {
        return IDC_SIZEALL;
    }
    return IDC_ARROW;
}

void TransientResultOverlay::updateHover(POINT clientPt) {
    const int hovBtn = hitTestBarButton(clientPt);
    RECT clientRc{};
    SIZE clientSz{0, 0};
    if (m_hwnd && GetClientRect(m_hwnd, &clientRc)) {
        clientSz = SIZE{clientRc.right - clientRc.left, clientRc.bottom - clientRc.top};
    }
    const float edgeBandPx = kWindowEdgeDragBandDip * ((m_dpiScale > 0.0f) ? m_dpiScale : 1.0f);
    const bool inDragZone = (hovBtn < 0) && shouldStartWindowDragAt(
        clientPt, m_barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        clientSz, edgeBandPx, &m_imageRect);

    const int hovQr = (hovBtn < 0 && !inDragZone) ? hitTestQrCode(clientPt) : -1;
    const int hovLine = (hovBtn < 0 && !inDragZone && hovQr < 0 &&
                         !isShowingTranslation() && !m_busy.load(std::memory_order_acquire))
        ? hitTestOcrLine(clientPt)
        : -1;

    SetCursor(LoadCursorW(nullptr, resolveCursorAt(clientPt)));

    if (hovBtn != m_hoverBarIndex || hovLine != m_hoverLine || hovQr != m_hoverQr) {
        m_hoverBarIndex = hovBtn;
        m_hoverLine = hovLine;
        m_hoverQr = hovQr;
        render();
    }
}

void TransientResultOverlay::render(int retryDepth) {
    if (!m_hwnd || !IsWindow(m_hwnd) || !IsWindowVisible(m_hwnd)) return;
    if (!m_renderTarget && !createResources()) return;
    RECT client{};
    GetClientRect(m_hwnd, &client);
    const int w = client.right - client.left;
    const int h = client.bottom - client.top;
    if (!ensureSurface(w, h)) return;
    std::memset(m_pixels, 0, static_cast<size_t>(w) * h * 4);
    RECT bindRc{0, 0, w, h};
    if (FAILED(m_renderTarget->BindDC(m_memoryDc, &bindRc))) return;

    renderToBoundTarget(w, h);

    const HRESULT hr = m_renderTarget->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET) {
        discardResources();
        if (retryDepth < 1 && createResources()) render(retryDepth + 1);
        return;
    }
    if (FAILED(hr)) return;

    POINT src{0, 0};
    SIZE sz{w, h};
    BLENDFUNCTION bf{AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
    UpdateLayeredWindow(m_hwnd, m_screenDc, nullptr, &sz, m_memoryDc, &src, 0, &bf, ULW_ALPHA);
}

void TransientResultOverlay::renderToBoundTarget(int width, int height) {
    const auto pal = resolveOverlayPalette();
    const float s = m_dpiScale;
    const float pad = kBaseShadowPad * s;
    const float barH = kBaseBarHeight * s;
    const float barGap = kBaseBarGap * s;
    const bool zh = isZhUi();

    const float availH = (std::max)(16.0f, static_cast<float>(height) - pad * 2.0f - barH - barGap);
    const float availW = (std::max)(16.0f, static_cast<float>(width) - pad * 2.0f);
    float imgW = availW;
    float imgH = availH;
    if (!m_sourceImageBgra.empty()) {
        const float ratio = (std::min)(
            availW / static_cast<float>(m_sourceImageBgra.cols),
            availH / static_cast<float>(m_sourceImageBgra.rows));
        imgW = static_cast<float>(m_sourceImageBgra.cols) * ratio;
        imgH = static_cast<float>(m_sourceImageBgra.rows) * ratio;
    }
    const float imgX = (static_cast<float>(width) - imgW) * 0.5f;
    const float imgY = m_barOnTop ? (pad + barH + barGap) : pad;
    m_imageRect = D2D1::RectF(imgX, imgY, imgX + imgW, imgY + imgH);

    // 构建极简微晶操作胶囊条按钮列表
    m_barButtons.clear();
    struct Spec { ActionId id; std::wstring label; std::wstring tooltip; float baseW; bool active; };
    std::vector<Spec> specs;
    if (m_mode == Mode::Translate || hasTranslation()) {
        specs.push_back({ActionId::ToggleOrigTrans,
                         isShowingTranslation() ? (zh ? L"译文·Tab" : L"Trans·Tab") : (zh ? L"原文·Tab" : L"Orig·Tab"),
                         {},
                         zh ? 64.0f : 68.0f, isShowingTranslation()});
        if (hasTranslation() && m_showingTranslation) {
            specs.push_back({ActionId::PeekOriginal,
                             tools3000::core::trWCstrFor(zh, L"按住看原图", L"Hold Orig"),
                             {},
                             zh ? 72.0f : 66.0f, m_peekingOriginal});
        }
        specs.push_back({ActionId::TargetLang, zh ? L"语种" : L"Lang", {}, zh ? 40.0f : 44.0f, false});
        specs.push_back({ActionId::Copy, zh ? L"复制译文" : L"Copy", {}, zh ? 60.0f : 48.0f, false});
        if (hasTranslation()) {
            specs.push_back({ActionId::CopyTranslatedImg,
                             tools3000::core::trWCstrFor(zh, L"复制译图", L"Copy Image"),
                             {},
                             zh ? 60.0f : 72.0f, false});
            specs.push_back({ActionId::SaveTranslatedImg,
                             tools3000::core::trWCstrFor(zh, L"保存译图", L"Save Image"),
                             {},
                             zh ? 60.0f : 70.0f, false});
        }
    } else {
        specs.push_back({ActionId::Copy,
                         !m_selectedLines.empty() ? (zh ? L"复制选区" : L"Copy Sel") : (zh ? L"复制" : L"Copy"),
                         {},
                         zh ? 58.0f : 56.0f, false});
        specs.push_back({ActionId::TranslateNow, zh ? L"翻译" : L"Trans", {}, zh ? 46.0f : 52.0f, false});
        if (m_ocrDone && !m_busy.load(std::memory_order_acquire)) {
            const auto st = tools3000::ocr::DeepOcrEngine::instance().getModelStatus();
            const bool dismissed = tools3000::core::ConfigManager::instance().get<bool>(
                tools3000::ocr::OcrModelGuidePolicy::kDismissConfigKey, false);
            if (tools3000::ocr::OcrModelGuidePolicy::shouldOfferDeepOcrUpgrade(
                    st.installed, st.downloading, dismissed, m_ocrEngineSources)) {
                std::wstring upLabel;
                float upW = zh ? 92.0f : 96.0f;
                if (st.downloading) {
                    const int pct = tools3000::ocr::OcrModelGuidePolicy::clampDownloadProgressPercent(st.progressPercent);
                    upLabel = tools3000::core::trW(L"下载中", L"Downloading") + L" " + std::to_wstring(pct) + L"%";
                    upW = zh ? 78.0f : 108.0f;
                } else {
                    upLabel = tools3000::core::trW(L"高精度 OCR (~30MB)", L"HD OCR (~30MB)");
                    upW = zh ? 116.0f : 108.0f;
                }
                specs.push_back({ActionId::UpgradeDeepOcr, std::move(upLabel), {}, upW, st.downloading});
            }
        }
    }
    if (m_callbacks.onOpenInWorkbench) {
        specs.push_back({
            ActionId::OpenWorkbench,
            tools3000::core::trWCstrFor(zh, L"工作台", L"Workbench"),
            tools3000::core::trWCstrFor(zh, L"打开多引擎对照工作台", L"Open multi-engine comparison workbench"),
            zh ? 54.0f : 74.0f,
            false
        });
    }
    if (m_callbacks.onPinToDesktop) {
        const auto pinBinding = loadTransientPinShortcutBinding(zh);
        const std::wstring pinBase = zh ? L"转为贴图" : L"Pin";
        const std::wstring pinLabel =
            TransientClosePolicy::formatPinButtonLabel(pinBase, pinBinding.displayLabel);
        const std::wstring pinTip =
            TransientClosePolicy::formatButtonTooltipWithShortcut(pinBase, pinBinding.displayLabel);
        const float extraW = (pinLabel.size() > pinBase.size())
            ? (static_cast<float>(pinLabel.size() - pinBase.size()) * 7.0f + 4.0f)
            : 0.0f;
        specs.push_back({ActionId::PinToDesktop, pinLabel, pinTip, (zh ? 64.0f : 44.0f) + extraW, false});
    }
    specs.push_back({ActionId::Close,
                     L"",
                     TransientClosePolicy::formatButtonTooltipWithShortcut(
                         tools3000::core::trWCstrFor(zh, L"关闭", L"Close"), L"Esc"),
                     26.0f,
                     false});

    const float btnGap = 5.0f * s;
    const float barPadX = 6.0f * s;
    float rawBtnsW = 0.0f;
    for (size_t i = 0; i < specs.size(); ++i) {
        rawBtnsW += specs[i].baseW * s;
    }
    const float gapsW = specs.size() > 1 ? static_cast<float>(specs.size() - 1) * btnGap : 0.0f;
    const float maxAllowedBarW = (std::max)(120.0f * s, static_cast<float>(width) - pad);
    const float fitRatio = (barPadX * 2.0f + gapsW + rawBtnsW > maxAllowedBarW && rawBtnsW > 1.0f)
        ? (std::max)(0.62f, (maxAllowedBarW - barPadX * 2.0f - gapsW) / rawBtnsW)
        : 1.0f;
    const float totalBarW = barPadX * 2.0f + gapsW + rawBtnsW * fitRatio;
    const float barX = std::clamp((static_cast<float>(width) - totalBarW) * 0.5f,
                                  pad * 0.5f, (std::max)(pad * 0.5f, static_cast<float>(width) - totalBarW - pad * 0.5f));
    const float barY = m_barOnTop ? pad : (m_imageRect.bottom + barGap);
    m_barRect = D2D1::RectF(barX, barY, barX + totalBarW, barY + barH);

    float cx = barX + barPadX;
    const float btnTop = barY + 4.0f * s;
    const float btnBot = barY + barH - 4.0f * s;
    for (const auto& sp : specs) {
        const float bw = sp.baseW * s * fitRatio;
        m_barButtons.push_back({sp.id, D2D1::RectF(cx, btnTop, cx + bw, btnBot), sp.label, sp.tooltip, sp.active});
        cx += bw + btnGap;
    }

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> brBg, brBorder, brText, brMuted, brBtn, brBtnHover, brAccent, brAccentSub, brSel, brShadow;
    m_renderTarget->CreateSolidColorBrush(pal.bg, &brBg);
    m_renderTarget->CreateSolidColorBrush(pal.border, &brBorder);
    m_renderTarget->CreateSolidColorBrush(pal.text, &brText);
    m_renderTarget->CreateSolidColorBrush(pal.muted, &brMuted);
    m_renderTarget->CreateSolidColorBrush(pal.btn, &brBtn);
    m_renderTarget->CreateSolidColorBrush(pal.btnHover, &brBtnHover);
    m_renderTarget->CreateSolidColorBrush(pal.accent, &brAccent);
    m_renderTarget->CreateSolidColorBrush(pal.accentSubtle, &brAccentSub);
    m_renderTarget->CreateSolidColorBrush(pal.selection, &brSel);
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, pal.isDark ? 0.22f : 0.12f), &brShadow);

    m_renderTarget->BeginDraw();
    m_renderTarget->Clear(D2D1::ColorF(0, 0.0f));

    // 1. 图像卡片柔和投影 + 精准 1:1 底图 / 译图
    const float imgR = 6.0f * s;
    if (brShadow) {
        const D2D1_RECT_F sh = D2D1::RectF(m_imageRect.left - 2.0f * s, m_imageRect.top,
                                           m_imageRect.right + 2.0f * s, m_imageRect.bottom + 4.0f * s);
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(sh, imgR + 2.0f * s, imgR + 2.0f * s), brShadow.Get());
    }
    ID2D1Bitmap* activeBmp = (isShowingTranslation() && m_translatedBitmap)
        ? m_translatedBitmap.Get()
        : m_sourceBitmap.Get();
    if (!activeBmp) {
        uploadBitmaps();
        activeBmp = (isShowingTranslation() && m_translatedBitmap)
            ? m_translatedBitmap.Get()
            : m_sourceBitmap.Get();
    }
    if (activeBmp) {
        m_renderTarget->DrawBitmap(activeBmp, m_imageRect, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
    }

    // 2. 原图模式下的实景选字热区框（按住 Space/徽章透视原图时不叠干扰框）
    if (!isShowingTranslation() && !m_peekingOriginal && !m_busy.load(std::memory_order_acquire) && !m_sourceImageBgra.empty()) {
        const float sx = (m_imageRect.right - m_imageRect.left) / static_cast<float>(m_sourceImageBgra.cols);
        const float sy = (m_imageRect.bottom - m_imageRect.top) / static_cast<float>(m_sourceImageBgra.rows);
        for (int i = 0; i < static_cast<int>(m_ocrLines.size()); ++i) {
            const auto& b = m_ocrLines[i].box;
            if (b.width <= 0 || b.height <= 0) continue;
            const bool selected = std::find(m_selectedLines.begin(), m_selectedLines.end(), i) != m_selectedLines.end();
            const bool hovered = (m_hoverLine == i);
            if (!selected && !hovered) continue;
            const D2D1_RECT_F rc = D2D1::RectF(
                m_imageRect.left + b.x * sx - 1.5f * s, m_imageRect.top + b.y * sy - 1.0f * s,
                m_imageRect.left + (b.x + b.width) * sx + 1.5f * s, m_imageRect.top + (b.y + b.height) * sy + 1.0f * s);
            const auto rr = D2D1::RoundedRect(rc, 3.0f * s, 3.0f * s);
            if (selected && brSel) m_renderTarget->FillRoundedRectangle(&rr, brSel.Get());
            else if (hovered && brAccentSub) m_renderTarget->FillRoundedRectangle(&rr, brAccentSub.Get());
            if (brAccent) m_renderTarget->DrawRoundedRectangle(&rr, brAccent.Get(), 1.2f * s);
        }
        if (m_isMarqueeSelecting && brAccent && brAccentSub) {
            const D2D1_RECT_F marq = D2D1::RectF(
                static_cast<float>((std::min)(m_marqueeStart.x, m_marqueeCur.x)),
                static_cast<float>((std::min)(m_marqueeStart.y, m_marqueeCur.y)),
                static_cast<float>((std::max)(m_marqueeStart.x, m_marqueeCur.x)),
                static_cast<float>((std::max)(m_marqueeStart.y, m_marqueeCur.y)));
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(marq, 3.0f * s, 3.0f * s), brAccentSub.Get());
            m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(marq, 3.0f * s, 3.0f * s), brAccent.Get(), 1.2f * s);
        }
    }

    // 图像微晶细边（明确无痕浮层身份，清爽不抢眼）
    if (brBorder) {
        m_renderTarget->DrawRectangle(m_imageRect, brBorder.Get(), 1.25f * s);
    }

    // 2.5 按住透视原图微晶角标提示
    if (m_peekingOriginal && brBg && brText && m_hintFormat) {
        const std::wstring peekLabel = tools3000::core::trWCstrFor(
            zh, L"透视原图 · 松开回译图", L"Original (Release to return)");
        const float badgeH = 24.0f * s;
        const float badgeW = (std::min)(
            (std::max)(60.0f * s, imgW - 16.0f * s),
            static_cast<float>(peekLabel.size()) * (zh ? 12.0f : 7.5f) * s + 22.0f * s);
        const D2D1_RECT_F brc = D2D1::RectF(
            m_imageRect.left + 8.0f * s,
            m_imageRect.top + 8.0f * s,
            m_imageRect.left + 8.0f * s + badgeW,
            m_imageRect.top + 8.0f * s + badgeH);
        const auto brr = D2D1::RoundedRect(brc, badgeH * 0.5f, badgeH * 0.5f);
        m_renderTarget->FillRoundedRectangle(&brr, brBg.Get());
        if (brAccent) m_renderTarget->DrawRoundedRectangle(&brr, brAccent.Get(), 1.0f * s);
        m_renderTarget->DrawTextW(
            peekLabel.c_str(), static_cast<UINT32>(peekLabel.size()), m_hintFormat.Get(),
            D2D1::RectF(brc.left + 9.0f * s, brc.top, brc.right - 9.0f * s, brc.bottom),
            brText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    // 3. 忙碌/反馈居中轻量微胶囊
    const uint64_t now = GetTickCount64();
    const bool showNotice = !m_noticeText.empty() && now <= m_noticeUntilTick;
    if ((m_busy.load(std::memory_order_acquire) || showNotice) && brBg && brText) {
        const std::wstring msg = m_busy.load(std::memory_order_acquire)
            ? (m_stageText.empty() ? (zh ? L"处理中..." : L"Working...") : m_stageText)
            : m_noticeText;
        const float pillW = (std::min)(imgW - 12.0f * s, (std::max)(140.0f * s, static_cast<float>(msg.size()) * 11.0f * s + 44.0f * s));
        const float pillH = 32.0f * s;
        const float pcx = (m_imageRect.left + m_imageRect.right) * 0.5f;
        const float pcy = (m_imageRect.top + m_imageRect.bottom) * 0.5f;
        const D2D1_RECT_F prc = D2D1::RectF(pcx - pillW * 0.5f, pcy - pillH * 0.5f, pcx + pillW * 0.5f, pcy + pillH * 0.5f);
        const auto prr = D2D1::RoundedRect(prc, pillH * 0.5f, pillH * 0.5f);
        m_renderTarget->FillRoundedRectangle(&prr, brBg.Get());
        if (brBorder) m_renderTarget->DrawRoundedRectangle(&prr, brBorder.Get(), 1.0f * s);
        float textLeft = prc.left + 12.0f * s;
        if (m_busy.load(std::memory_order_acquire) && m_d2dFactory && brAccent) {
            const float sx0 = prc.left + 18.0f * s;
            const float sr = 6.5f * s;
            if (brBtn) m_renderTarget->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(sx0, pcy), sr, sr), brBtn.Get(), 1.8f * s);
            const float a0 = m_spinAngle;
            const float a1 = a0 + 4.3f;
            Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
            if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(&geo)) && geo) {
                Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(geo->Open(&sink)) && sink) {
                    sink->BeginFigure(D2D1::Point2F(sx0 + sr * std::cos(a0), pcy + sr * std::sin(a0)), D2D1_FIGURE_BEGIN_HOLLOW);
                    sink->AddArc(D2D1::ArcSegment(D2D1::Point2F(sx0 + sr * std::cos(a1), pcy + sr * std::sin(a1)),
                                                  D2D1::SizeF(sr, sr), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_LARGE));
                    sink->EndFigure(D2D1_FIGURE_END_OPEN);
                    if (SUCCEEDED(sink->Close())) m_renderTarget->DrawGeometry(geo.Get(), brAccent.Get(), 1.8f * s);
                }
            }
            textLeft = sx0 + 13.0f * s;
        }
        if (m_hintFormat) {
            m_renderTarget->DrawTextW(msg.c_str(), static_cast<UINT32>(msg.size()), m_hintFormat.Get(),
                                      D2D1::RectF(textLeft, prc.top, prc.right - 10.0f * s, prc.bottom),
                                      brText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    // 4. 极简悬浮微晶操作条
    const auto barRr = D2D1::RoundedRect(m_barRect, barH * 0.5f, barH * 0.5f);
    if (brShadow) {
        const D2D1_RECT_F bsh = D2D1::RectF(m_barRect.left - 1.5f * s, m_barRect.top + 1.5f * s,
                                            m_barRect.right + 1.5f * s, m_barRect.bottom + 4.0f * s);
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(bsh, barH * 0.5f, barH * 0.5f), brShadow.Get());
    }
    if (brBg) m_renderTarget->FillRoundedRectangle(&barRr, brBg.Get());
    if (brBorder) m_renderTarget->DrawRoundedRectangle(&barRr, brBorder.Get(), 1.0f * s);

    for (int i = 0; i < static_cast<int>(m_barButtons.size()); ++i) {
        const auto& btn = m_barButtons[i];
        const bool hov = (m_hoverBarIndex == i);
        const float r = (btn.rect.bottom - btn.rect.top) * 0.5f;
        const auto brr = D2D1::RoundedRect(btn.rect, r, r);
        if (btn.active && brAccentSub) {
            m_renderTarget->FillRoundedRectangle(&brr, brAccentSub.Get());
            if (brAccent) m_renderTarget->DrawRoundedRectangle(&brr, brAccent.Get(), 1.0f * s);
        } else if (hov && brBtnHover) {
            m_renderTarget->FillRoundedRectangle(&brr, brBtnHover.Get());
        } else if (brBtn) {
            m_renderTarget->FillRoundedRectangle(&brr, brBtn.Get());
        }

        if (btn.id == ActionId::Close) {
            const float xcx = (btn.rect.left + btn.rect.right) * 0.5f;
            const float xcy = (btn.rect.top + btn.rect.bottom) * 0.5f;
            const float half = 4.2f * s;
            ID2D1SolidColorBrush* xBr = hov ? brText.Get() : brMuted.Get();
            if (xBr) {
                m_renderTarget->DrawLine(D2D1::Point2F(xcx - half, xcy - half), D2D1::Point2F(xcx + half, xcy + half), xBr, 1.5f * s);
                m_renderTarget->DrawLine(D2D1::Point2F(xcx + half, xcy - half), D2D1::Point2F(xcx - half, xcy + half), xBr, 1.5f * s);
            }
        } else if (m_btnFormat) {
            ID2D1SolidColorBrush* fg = btn.active
                ? (pal.isDark ? brText.Get() : brAccent.Get())
                : (hov ? brText.Get() : brMuted.Get());
            if (fg) {
                m_renderTarget->DrawTextW(btn.label.c_str(), static_cast<UINT32>(btn.label.size()),
                                          m_btnFormat.Get(), btn.rect, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    // 5. 操作条按钮悬停微晶 Tooltip 胶囊（实时展示「转为贴图 (快捷键)」/「关闭 (Esc)」）
    if (m_hoverBarIndex >= 0 && m_hoverBarIndex < static_cast<int>(m_barButtons.size()) &&
        m_dwriteFactory && m_hintFormat && brBg && brText) {
        const auto& hovBtn = m_barButtons[m_hoverBarIndex];
        if (!hovBtn.tooltip.empty()) {
            const float maxTipW = (std::max)(80.0f * s, static_cast<float>(width) - pad);
            float measuredW = static_cast<float>(hovBtn.tooltip.size()) * 9.0f * s;
            Microsoft::WRL::ComPtr<IDWriteTextLayout> tipLayout;
            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                    hovBtn.tooltip.c_str(), static_cast<UINT32>(hovBtn.tooltip.size()),
                    m_hintFormat.Get(), maxTipW, 24.0f * s, &tipLayout)) && tipLayout) {
                DWRITE_TEXT_METRICS tm{};
                if (SUCCEEDED(tipLayout->GetMetrics(&tm))) {
                    measuredW = tm.widthIncludingTrailingWhitespace;
                }
            }
            const float tipPadX = 9.0f * s;
            const float tipH = 24.0f * s;
            const float tipW = (std::min)(maxTipW, measuredW + tipPadX * 2.0f);
            const float btnCenterX = (hovBtn.rect.left + hovBtn.rect.right) * 0.5f;
            const float tipLeft = std::clamp(
                btnCenterX - tipW * 0.5f,
                pad * 0.5f,
                (std::max)(pad * 0.5f, static_cast<float>(width) - tipW - pad * 0.5f));
            const float tipTop = m_barOnTop
                ? (m_barRect.bottom + 5.0f * s)
                : (m_barRect.top - tipH - 5.0f * s);
            const D2D1_RECT_F tipRc = D2D1::RectF(tipLeft, tipTop, tipLeft + tipW, tipTop + tipH);
            const auto tipRr = D2D1::RoundedRect(tipRc, 6.0f * s, 6.0f * s);
            if (brShadow) {
                const D2D1_RECT_F tsh = D2D1::RectF(tipRc.left - 1.0f * s, tipRc.top + 1.0f * s,
                                                    tipRc.right + 1.0f * s, tipRc.bottom + 3.0f * s);
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(tsh, 7.0f * s, 7.0f * s), brShadow.Get());
            }
            m_renderTarget->FillRoundedRectangle(&tipRr, brBg.Get());
            if (brBorder) m_renderTarget->DrawRoundedRectangle(&tipRr, brBorder.Get(), 1.0f * s);
            m_renderTarget->DrawTextW(
                hovBtn.tooltip.c_str(), static_cast<UINT32>(hovBtn.tooltip.size()), m_hintFormat.Get(),
                D2D1::RectF(tipRc.left + tipPadX, tipRc.top, tipRc.right - tipPadX, tipRc.bottom),
                brText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
}

cv::Mat TransientResultOverlay::renderToBgraForTest(int width, int height) {
    if (width <= 0 || height <= 0) return {};
    if (!m_renderTarget && !createResources()) return {};
    if (!ensureSurface(width, height)) return {};
    std::memset(m_pixels, 0, static_cast<size_t>(width) * height * 4);
    RECT bindRc{0, 0, width, height};
    if (FAILED(m_renderTarget->BindDC(m_memoryDc, &bindRc))) return {};
    renderToBoundTarget(width, height);
    if (FAILED(m_renderTarget->EndDraw())) return {};
    cv::Mat out(height, width, CV_8UC4);
    std::memcpy(out.data, m_pixels, static_cast<size_t>(width) * height * 4);
    return out;
}

LRESULT CALLBACK TransientResultOverlay::wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<TransientResultOverlay*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        const auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
        self = static_cast<TransientResultOverlay*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    }
    if (!self) return DefWindowProcW(hwnd, msg, wParam, lParam);

    // 非文本输入画布三层 IME 护栏：屏蔽候选浮窗与残留组合消息，防中文输入法吃键
    {
        LRESULT imeResult = 0;
        if (tools3000::core::WindowImeGuard::filterNonTextImeMessage(
                hwnd, msg, wParam, lParam, /*allowTextInput=*/false, imeResult)) {
            return imeResult;
        }
    }

    if (msg == WM_SYSCOMMAND) {
        const WPARAM cmd = wParam & 0xFFF0;
        if (cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP) return 0;
    }

    switch (msg) {
        case WM_SETFOCUS:
            self->m_imeGuard.sync(hwnd, /*allowTextInput=*/false, /*force=*/true);
            return 0;
        case WM_ACTIVATE:
            if (LOWORD(wParam) != WA_INACTIVE) {
                self->m_imeGuard.sync(hwnd, /*allowTextInput=*/false, /*force=*/true);
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        case WM_SETCURSOR:
            if (LOWORD(lParam) == HTCLIENT) {
                POINT pt{};
                if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                    SetCursor(LoadCursorW(nullptr, self->resolveCursorAt(pt)));
                }
                return TRUE;
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        case WM_LBUTTONDBLCLK: {
            auto keepAlive = self->weak_from_this().lock();
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const bool hitBar = ptInRectF(self->m_barRect, pt);
            const bool hitImg = ptInRectF(self->m_imageRect, pt);
            const int hitLine = self->hitTestOcrLine(pt);
            const auto outcome = TransientClosePolicy::resolveDoubleClickOutcome(
                loadTransientCloseConfig(), hitBar, hitImg, self->isShowingTranslation(), hitLine >= 0);
            if (outcome == TransientDoubleClickOutcome::CloseOverlay) {
                self->close();
                return 0;
            }
            if (outcome == TransientDoubleClickOutcome::CopyOcrLine &&
                hitLine >= 0 && hitLine < static_cast<int>(self->m_ocrLines.size())) {
                self->m_selectedLines = {hitLine};
                self->copyActiveText();
                return 0;
            }
            return 0;
        }
        case WM_MBUTTONDOWN:
            return 0;
        case WM_MBUTTONUP: {
            auto keepAlive = self->weak_from_this().lock();
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const bool hitBar = ptInRectF(self->m_barRect, pt);
            const auto mods = CaptureShortcutPolicy::queryAndHealLiveModifiers(msg, lParam);
            const auto pinBinding = loadTransientPinShortcutBinding(isZhUi());
            if (!hitBar && TransientClosePolicy::matchesPromoteToPinMouse(
                    pinBinding, VK_MBUTTON, mods.ctrl, mods.shift, mods.alt, mods.win,
                    static_cast<bool>(self->m_callbacks.onPinToDesktop))) {
                self->promoteToPin();
                return 0;
            }
            const auto outcome = TransientClosePolicy::resolveMiddleClickOutcome(
                loadTransientCloseConfig(), hitBar);
            if (outcome == TransientMiddleClickOutcome::CloseOverlay) {
                self->close();
                return 0;
            }
            if (outcome == TransientMiddleClickOutcome::ResetZoom) {
                self->m_zoom = 1.0f;
                self->layoutWindowForScale();
                self->render();
            }
            return 0;
        }
        case WM_XBUTTONUP: {
            auto keepAlive = self->weak_from_this().lock();
            const WORD xBtn = GET_XBUTTON_WPARAM(wParam);
            const WPARAM btnVk = (xBtn == XBUTTON1) ? VK_XBUTTON1
                               : (xBtn == XBUTTON2) ? VK_XBUTTON2 : 0;
            if (btnVk != 0) {
                const auto mods = CaptureShortcutPolicy::queryAndHealLiveModifiers(msg, lParam);
                const auto pinBinding = loadTransientPinShortcutBinding(isZhUi());
                if (TransientClosePolicy::matchesPromoteToPinMouse(
                        pinBinding, btnVk, mods.ctrl, mods.shift, mods.alt, mods.win,
                        static_cast<bool>(self->m_callbacks.onPinToDesktop))) {
                    self->promoteToPin();
                    return TRUE;
                }
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        }
        case WM_LBUTTONDOWN: {
            SetFocus(hwnd);
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const int hitBtn = self->hitTestBarButton(pt);
            if (hitBtn >= 0) {
                self->m_pressedBarIndex = hitBtn;
                SetCapture(hwnd);
                if (self->m_barButtons[hitBtn].id == ActionId::PeekOriginal) {
                    self->m_holdingPeekBtn = true;
                    self->setPeekOriginal(true);
                }
                return 0;
            }
            RECT clientRc{};
            GetClientRect(hwnd, &clientRc);
            const SIZE clientSz{clientRc.right - clientRc.left, clientRc.bottom - clientRc.top};
            const float edgeBandPx = kWindowEdgeDragBandDip * ((self->m_dpiScale > 0.0f) ? self->m_dpiScale : 1.0f);
            const bool inPriorityDragZone = shouldStartWindowDragAt(
                pt, self->m_barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
                clientSz, edgeBandPx, &self->m_imageRect);

            if (!inPriorityDragZone) {
                const int qr = self->hitTestQrCode(pt);
                if (qr >= 0 && qr < static_cast<int>(self->m_ocrQrCodes.size())) {
                    tools3000::core::WinUtils::copyToClipboard(self->m_ocrQrCodes[qr].text);
                    self->m_noticeText = isZhUi() ? L"已复制二维码内容" : L"QR content copied";
                    self->m_noticeUntilTick = GetTickCount64() + 1800ULL;
                    SetTimer(hwnd, kTimerIdNotice, 1850, nullptr);
                    self->render();
                    return 0;
                }
                if (!self->isShowingTranslation() && !self->m_busy.load(std::memory_order_acquire)) {
                    const int hitLine = self->hitTestOcrLine(pt);
                    if (!shouldStartWindowDragAt(
                            pt, self->m_barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/(hitLine >= 0),
                            clientSz, edgeBandPx, &self->m_imageRect) && hitLine >= 0) {
                        if ((wParam & MK_CONTROL) != 0) {
                            if (std::find(self->m_selectedLines.begin(), self->m_selectedLines.end(), hitLine) == self->m_selectedLines.end()) {
                                self->m_selectedLines.push_back(hitLine);
                            }
                        } else {
                            self->m_selectedLines = {hitLine};
                        }
                        self->m_isMarqueeSelecting = true;
                        self->m_marqueeStart = pt;
                        self->m_marqueeCur = pt;
                        SetCapture(hwnd);
                        self->render();
                        return 0;
                    }
                }
            }
            // 点击悬浮胶囊空白区、外沿可拖边框带或空白/译图区域：直接流畅拖拽整个无痕浮层
            self->m_draggingWindow = true;
            GetCursorPos(&self->m_dragStartScreen);
            RECT wr{};
            GetWindowRect(hwnd, &wr);
            self->m_windowStartPos = {wr.left, wr.top};
            SetCapture(hwnd);
            SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
            return 0;
        }
        case WM_MOUSEMOVE: {
            if (!self->m_trackingMouse) {
                TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
                self->m_trackingMouse = TrackMouseEvent(&tme) != FALSE;
            }
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            if (self->m_draggingWindow) {
                POINT cur{};
                GetCursorPos(&cur);
                SetWindowPos(hwnd, nullptr,
                             self->m_windowStartPos.x + (cur.x - self->m_dragStartScreen.x),
                             self->m_windowStartPos.y + (cur.y - self->m_dragStartScreen.y),
                             0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                return 0;
            }
            if (self->m_isMarqueeSelecting) {
                self->m_marqueeCur = pt;
                if (std::abs(pt.x - self->m_marqueeStart.x) >= 4 || std::abs(pt.y - self->m_marqueeStart.y) >= 4) {
                    self->updateMarqueeSelection();
                }
                self->render();
                return 0;
            }
            self->updateHover(pt);
            return 0;
        }
        case WM_MOUSELEAVE:
            self->m_trackingMouse = false;
            self->m_hoverBarIndex = -1;
            self->m_hoverLine = -1;
            self->m_hoverQr = -1;
            self->render();
            return 0;
        case WM_LBUTTONUP: {
            const int pressedBtn = self->m_pressedBarIndex;
            const bool wasDragging = self->m_draggingWindow;
            const bool wasMarquee = self->m_isMarqueeSelecting;
            const bool wasHoldingPeek = self->m_holdingPeekBtn;
            self->m_pressedBarIndex = -1;
            self->m_draggingWindow = false;
            self->m_isMarqueeSelecting = false;
            self->m_holdingPeekBtn = false;
            if (GetCapture() == hwnd) ReleaseCapture();
            if (wasHoldingPeek) {
                if (!self->m_holdingSpacePeek) {
                    self->setPeekOriginal(false);
                }
                return 0;
            }
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            if (wasDragging || wasMarquee) {
                self->updateHover(pt);
                self->render();
                return 0;
            }
            if (pressedBtn >= 0 && pressedBtn < static_cast<int>(self->m_barButtons.size())) {
                const auto btn = self->m_barButtons[pressedBtn];
                if (ptInRectF(btn.rect, pt)) {
                    switch (btn.id) {
                        case ActionId::ToggleOrigTrans:
                            self->toggleTranslationView();
                            break;
                        case ActionId::PeekOriginal:
                            break;
                        case ActionId::TargetLang: {
                            POINT sp{static_cast<LONG>(btn.rect.left), static_cast<LONG>(btn.rect.bottom)};
                            ClientToScreen(hwnd, &sp);
                            self->showLanguageMenu(sp);
                            break;
                        }
                        case ActionId::Copy:
                            self->copyActiveText();
                            break;
                        case ActionId::CopyTranslatedImg:
                            self->copyTranslatedImage();
                            break;
                        case ActionId::SaveTranslatedImg:
                            self->saveTranslatedImage();
                            break;
                        case ActionId::TranslateNow:
                            self->triggerTranslate();
                            break;
                        case ActionId::OpenWorkbench:
                            self->openInWorkbench();
                            break;
                        case ActionId::PinToDesktop:
                            self->promoteToPin();
                            break;
                        case ActionId::UpgradeDeepOcr:
                            self->triggerDeepOcrUpgrade();
                            break;
                        case ActionId::Close:
                            self->close();
                            break;
                    }
                }
            }
            return 0;
        }
        case WM_RBUTTONUP: {
            auto keepAlive = self->weak_from_this().lock();
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const bool hitBar = ptInRectF(self->m_barRect, pt);
            if (TransientClosePolicy::shouldCloseOnRightClick(loadTransientCloseConfig(), hitBar)) {
                self->close();
            }
            return 0;
        }
        case WM_MOUSEWHEEL: {
            const int delta = GET_WHEEL_DELTA_WPARAM(wParam);
            const float factor = (delta > 0) ? 1.1f : (1.0f / 1.1f);
            self->m_zoom = std::clamp(self->m_zoom * factor, 0.5f, 3.0f);
            self->layoutWindowForScale();
            self->render();
            return 0;
        }
        case WM_KEYDOWN:
        case WM_SYSKEYDOWN: {
            auto keepAlive = self->weak_from_this().lock();
            const WPARAM resolvedVk = tools3000::core::WindowImeGuard::resolveShortcutVirtualKey(
                hwnd, wParam, lParam, /*allowTextInput=*/false);
            const auto mods = CaptureShortcutPolicy::queryAndHealLiveModifiers(msg, lParam);
            const bool isAutoRepeat = (lParam & 0x40000000) != 0;

            if (resolvedVk == VK_ESCAPE) {
                if (!self->m_selectedLines.empty()) {
                    self->m_selectedLines.clear();
                    self->render();
                } else {
                    self->close();
                }
                return 0;
            }

            // 统一继承截图「转为贴图」快捷键 (/capture/shortcutPin，默认 Ctrl+T，兼容任意自定义单键/组合键)
            const auto pinBinding = loadTransientPinShortcutBinding(isZhUi());
            if (TransientClosePolicy::matchesPromoteToPinKey(
                    pinBinding, resolvedVk, mods.ctrl, mods.shift, mods.alt, mods.win,
                    isAutoRepeat, static_cast<bool>(self->m_callbacks.onPinToDesktop))) {
                self->promoteToPin();
                return 0;
            }

            if (msg == WM_SYSKEYDOWN) {
                return DefWindowProcW(hwnd, msg, wParam, lParam);
            }

            if (resolvedVk == VK_TAB) {
                self->toggleTranslationView();
            } else if (resolvedVk == VK_SPACE) {
                if (!isAutoRepeat && self->hasTranslation() && self->m_showingTranslation) {
                    self->m_holdingSpacePeek = true;
                    self->setPeekOriginal(true);
                }
            } else if (mods.ctrl && !mods.alt && !mods.shift && !mods.win && resolvedVk == 'C') {
                self->copyActiveText();
            } else if (mods.ctrl && !mods.alt && !mods.shift && !mods.win && resolvedVk == 'A' &&
                       !self->isShowingTranslation()) {
                self->m_selectedLines.clear();
                for (int i = 0; i < static_cast<int>(self->m_ocrLines.size()); ++i) {
                    self->m_selectedLines.push_back(i);
                }
                self->render();
            }
            return 0;
        }
        case WM_KEYUP:
            if (wParam == VK_SPACE && self->m_holdingSpacePeek) {
                self->m_holdingSpacePeek = false;
                if (!self->m_holdingPeekBtn) {
                    self->setPeekOriginal(false);
                }
            }
            return 0;
        case WM_KILLFOCUS:
            if (self->m_holdingSpacePeek || self->m_holdingPeekBtn || self->m_peekingOriginal) {
                self->m_holdingSpacePeek = false;
                self->m_holdingPeekBtn = false;
                self->setPeekOriginal(false);
            }
            return 0;
        case WM_TIMER:
            if (wParam == kTimerIdSpin) {
                if (self->m_busy.load(std::memory_order_acquire) && IsWindowVisible(hwnd)) {
                    self->m_spinAngle += 0.24f;
                    if (self->m_spinAngle > 6.2831853f) self->m_spinAngle -= 6.2831853f;
                    self->render();
                } else {
                    KillTimer(hwnd, kTimerIdSpin);
                }
            } else if (wParam == kTimerIdNotice) {
                KillTimer(hwnd, kTimerIdNotice);
                self->m_noticeText.clear();
                self->render();
            } else if (wParam == kTimerIdDeepOcrPoll) {
                self->pollDeepOcrDownload();
            }
            return 0;
        case WM_CLOSE:
            self->close();
            return 0;
        case WM_CAPTURECHANGED:
            self->m_pressedBarIndex = -1;
            self->m_draggingWindow = false;
            self->m_isMarqueeSelecting = false;
            if (self->m_holdingPeekBtn) {
                self->m_holdingPeekBtn = false;
                if (!self->m_holdingSpacePeek) {
                    self->setPeekOriginal(false);
                }
            }
            return 0;
        default:
            return DefWindowProcW(hwnd, msg, wParam, lParam);
    }
}

void TransientResultOverlay::triggerDeepOcrUpgrade() {
    auto& engine = tools3000::ocr::DeepOcrEngine::instance();
    const auto st = engine.getModelStatus();
    if (st.installed) {
        m_waitingDeepOcrUpgrade = false;
        m_ocrDone = false;
        startOcrAndOptionalTranslate(false);
        return;
    }
    if (!st.downloading) {
        if (!engine.startModelDownload(tools3000::ocr::OcrModelGuidePolicy::kDefaultDownloadTier)) {
            LOG_WARN("TransientResultOverlay: failed to start DeepOCR model download");
            return;
        }
        LOG_INFO("TransientResultOverlay: started one-click DeepOCR model download");
    }
    m_waitingDeepOcrUpgrade = true;
    m_noticeText = tools3000::core::trW(L"已启动高精度离线 OCR 下载", L"Started Offline HD OCR download");
    m_noticeUntilTick = GetTickCount64() + 2000;
    if (m_hwnd) {
        SetTimer(m_hwnd, kTimerIdNotice, 2050, nullptr);
        SetTimer(m_hwnd, kTimerIdDeepOcrPoll, tools3000::ocr::OcrModelGuidePolicy::kProgressPollIntervalMs, nullptr);
        render();
    }
}

void TransientResultOverlay::pollDeepOcrDownload() {
    if (!m_hwnd || m_closed.load(std::memory_order_acquire)) {
        if (m_hwnd) KillTimer(m_hwnd, kTimerIdDeepOcrPoll);
        return;
    }
    const auto st = tools3000::ocr::DeepOcrEngine::instance().getModelStatus();
    if (tools3000::ocr::OcrModelGuidePolicy::shouldAutoRerunAfterDeepOcrReady(
            m_waitingDeepOcrUpgrade, st.installed, !m_sourceImageRaw.empty())) {
        KillTimer(m_hwnd, kTimerIdDeepOcrPoll);
        m_waitingDeepOcrUpgrade = false;
        m_ocrDone = false;
        m_noticeText = tools3000::core::trW(L"高精度离线引擎已就绪并已重新识别", L"Offline HD OCR ready & re-recognized");
        m_noticeUntilTick = GetTickCount64() + 2800;
        SetTimer(m_hwnd, kTimerIdNotice, 2850, nullptr);
        startOcrAndOptionalTranslate(false);
        return;
    }
    if (!st.downloading) {
        KillTimer(m_hwnd, kTimerIdDeepOcrPoll);
        if (st.installed) m_waitingDeepOcrUpgrade = false;
    }
    render();
}

} // namespace tools3000::capture
