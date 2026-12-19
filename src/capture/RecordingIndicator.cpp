// ─────────────────────────────────────────────────────────────────────────────
// RecordingIndicator.cpp — 录制状态指示器实现
//
// 外观:
//   +--------------------------------------------------+
//   | [REC]  00:03:45  3840x2160  1800 fps   [||] [#]  |
//   +--------------------------------------------------+
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureBindings.h"
#include "capture/RecordingIndicator.h"
#include "capture/PinGifDecoder.h"
#include "capture/RecordingEnvironmentGuard.h"
#include "core/i18n/UiI18n.h"
#include "capture/CaptureHudPalette.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/FloatingGlassBar.h"
#include "capture/ScreenRecorder.h"
#include "capture/ShortcutHintOverlay.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/logger/Logger.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"

#include <format>
#include <algorithm>
#include <cmath>
#include <filesystem>
#include <windowsx.h>

namespace tools3000::capture {

using namespace Microsoft::WRL;

static constexpr const wchar_t* INDICATOR_CLASS = L"Tools3000_RecordingIndicator";
static constexpr const wchar_t* BORDER_CLASS = L"Tools3000_RecordingBorder";
static constexpr const wchar_t* COUNTDOWN_CLASS = L"Tools3000_RecordingCountdown";
static bool s_borderClassRegistered = false;
static bool s_countdownClassRegistered = false;
static constexpr UINT_PTR RENDER_TIMER_ID = 3001;
static constexpr int INDICATOR_MIN_WIDTH = 220;
static constexpr int INDICATOR_COMPLETED_WIDTH = 448;
static constexpr int INDICATOR_HEIGHT = 40;
static constexpr int BTN_SIZE = 28;
static constexpr int INDICATOR_CORNER_RADIUS = 12;
static constexpr float INDICATOR_BTN_RADIUS = 6.5f;

static const wchar_t* resolveIndicatorFontFamily(IDWriteFactory* dwriteFactory) {
    if (dwriteFactory) {
        ComPtr<IDWriteFontCollection> fontCollection;
        if (SUCCEEDED(dwriteFactory->GetSystemFontCollection(fontCollection.GetAddressOf(), FALSE)) && fontCollection) {
            static constexpr const wchar_t* kCandidates[] = {
                L"Noto Sans SC",
                L"Source Han Sans SC",
                L"Microsoft YaHei UI",
                L"Segoe UI"
            };
            for (const wchar_t* candidate : kCandidates) {
                UINT32 index = 0;
                BOOL exists = FALSE;
                if (SUCCEEDED(fontCollection->FindFamilyName(candidate, &index, &exists)) && exists) {
                    return candidate;
                }
            }
        }
    }
    return L"Microsoft YaHei UI";
}

static float indicatorDpiScale(HMONITOR monitor) {
    return tools3000::core::WinUtils::getUiScaleForMonitor(monitor);
}

static int scaledIndicatorMetric(int value, float scale) {
    const float clamped = std::clamp(
        scale,
        tools3000::core::dpi::MinUserUiScale,
        tools3000::core::dpi::MaxEffectiveUiScale);
    return (std::max)(1, static_cast<int>(std::lround(static_cast<float>(value) * clamped)));
}

RecordingIndicator& RecordingIndicator::instance() {
    static RecordingIndicator inst;
    return inst;
}

bool RecordingIndicator::isChineseLanguagePreferred() {
    return tools3000::core::isUiLanguageChinese();
}

std::wstring RecordingIndicator::formatFrameCounterText(int frames, bool isChinese) {
    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
    if (lang == tools3000::core::UiLanguage::ZhCN || lang == tools3000::core::UiLanguage::EnUS) {
        if (isChinese) {
            return std::format(L"{}帧", frames);
        }
        return (frames == 1) ? L"1 frame" : std::format(L"{} frames", frames);
    }
    const std::wstring fStr = std::to_wstring(frames);
    return (frames == 1)
        ? tools3000::core::trFmtW(L"{0}帧", L"{0} frame", {fStr})
        : tools3000::core::trFmtW(L"{0}帧", L"{0} frames", {fStr});
}

bool RecordingIndicator::ensureDWriteReady() const {
    if (!m_dwriteFactory) {
        if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                                       reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf())))) {
            return false;
        }
    }
    const wchar_t* fontFamily = resolveIndicatorFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();
    if (!m_textFormat) {
        if (FAILED(m_dwriteFactory->CreateTextFormat(fontFamily, nullptr,
                                                     DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
                                                     DWRITE_FONT_STRETCH_NORMAL, 13.0f, localeName,
                                                     m_textFormat.GetAddressOf()))) {
            return false;
        }
        m_textFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        m_textFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        m_textFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        tools3000::core::applyUiReadingDirection(m_textFormat.Get());
    }
    if (!m_subTextFormat) {
        if (FAILED(m_dwriteFactory->CreateTextFormat(fontFamily, nullptr,
                                                     DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_STYLE_NORMAL,
                                                     DWRITE_FONT_STRETCH_NORMAL, 12.5f, localeName,
                                                     m_subTextFormat.GetAddressOf()))) {
            return false;
        }
        m_subTextFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        m_subTextFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        m_subTextFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        tools3000::core::applyUiReadingDirection(m_subTextFormat.Get());
        ComPtr<IDWriteInlineObject> ellipsisSign;
        if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(
                m_subTextFormat.Get(), ellipsisSign.GetAddressOf())) && ellipsisSign) {
            DWRITE_TRIMMING trimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
            m_subTextFormat->SetTrimming(&trimming, ellipsisSign.Get());
        }
    }
    return true;
}

float RecordingIndicator::measureLogicalTextWidth(const std::wstring& text) const {
    if (text.empty()) return 0.0f;
    if (!ensureDWriteReady()) {
        return static_cast<float>(text.size()) * 8.5f;
    }
    ComPtr<IDWriteTextLayout> layout;
    if (FAILED(m_dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()), m_textFormat.Get(),
            2048.0f, static_cast<float>(INDICATOR_HEIGHT), layout.GetAddressOf())) || !layout) {
        return static_cast<float>(text.size()) * 8.5f;
    }
    DWRITE_TEXT_METRICS metrics{};
    if (FAILED(layout->GetMetrics(&metrics))) {
        return static_cast<float>(text.size()) * 8.5f;
    }
    return std::ceil(metrics.widthIncludingTrailingWhitespace);
}

RecordingIndicatorLayout RecordingIndicator::computeRecordingBarLayout(
    const std::wstring& statusStr,
    const std::wstring& timeStr,
    const std::wstring& resStr,
    const std::wstring& frameStr,
    bool showSystemAudio,
    bool showMicrophone,
    bool countingDown,
    bool showSendToBack) const {
    RecordingIndicatorLayout out{};
    const float h = static_cast<float>(INDICATOR_HEIGHT);
    const int btnY = (INDICATOR_HEIGHT - BTN_SIZE) / 2;

    // Pause replaces the live dot, keeping the time and actions stationary.
    const bool live = statusStr==L"REC" || statusStr==L"PAUSED";
    const float statusLeft = statusStr==L"PAUSED" ? 12.f : 32.f;
    const float statusRight = live
        ? std::max(65.f, 17.f + measureLogicalTextWidth(L"PAUSED"))
        : statusLeft + measureLogicalTextWidth(statusStr) + 6.f;
    out.statusRect = D2D1::RectF(statusLeft,0.f,statusRight,h);

    const float timeLeft = out.statusRect.right + 6.0f;
    const float timeW = std::max(64.0f, measureLogicalTextWidth(timeStr) + 6.0f);
    out.timeRect = D2D1::RectF(timeLeft, 0.0f, timeLeft + timeW, h);

    // 主计时右侧预留 12px 呼吸走廊（中间 +5.5px 处绘制短刻痕分隔线，区分主计时与次级参数）
    const float resLeft = out.timeRect.right + 12.0f;
    const float minResW = countingDown ? 104.0f : 68.0f;
    const float resW = std::max(minResW, measureLogicalTextWidth(resStr) + 6.0f);
    out.resolutionRect = D2D1::RectF(resLeft, 0.0f, resLeft + resW, h);

    if (countingDown || frameStr.empty()) {
        out.frameRect = D2D1::RectF(out.resolutionRect.right, 0.0f, out.resolutionRect.right, h);
    } else {
        const float frameLeft = out.resolutionRect.right + 8.0f;
        const float frameW = std::max(46.0f, measureLogicalTextWidth(frameStr) + 6.0f);
        out.frameRect = D2D1::RectF(frameLeft, 0.0f, frameLeft + frameW, h);
    }

    // 动态音频槽位：未开启系统声/麦克风时零占位收缩，彻底消除中间大段空白死区
    int cursorX = static_cast<int>(std::ceil(out.frameRect.right + 8.0f));
    if (!countingDown && showSystemAudio) {
        out.systemAudioBtn = {cursorX, btnY, cursorX + BTN_SIZE, btnY + BTN_SIZE};
        cursorX = out.systemAudioBtn.right + 5;
    } else {
        out.systemAudioBtn = {0, 0, 0, 0};
    }

    if (!countingDown && showMicrophone) {
        out.microphoneBtn = {cursorX, btnY, cursorX + BTN_SIZE, btnY + BTN_SIZE};
        cursorX = out.microphoneBtn.right + 5;
    } else {
        out.microphoneBtn = {0, 0, 0, 0};
    }

    out.separatorX = static_cast<float>(cursorX) + 2.0f;

    const int actionLeft = static_cast<int>(std::ceil(out.separatorX + 6.0f));
    if (countingDown) {
        out.sendToBackBtn = {0, 0, 0, 0};
        out.snapshotBtn = {0, 0, 0, 0};
        out.pauseBtn = {0, 0, 0, 0};
        out.stopBtn = {actionLeft, btnY, actionLeft + BTN_SIZE, btnY + BTN_SIZE};
    } else {
        int nextBtnX = actionLeft;
        if (showSendToBack) {
            constexpr int BG_BTN_W = 40;
            out.sendToBackBtn = {nextBtnX, btnY, nextBtnX + BG_BTN_W, btnY + BTN_SIZE};
            nextBtnX = out.sendToBackBtn.right + 5;
        } else {
            out.sendToBackBtn = {0, 0, 0, 0};
        }
        out.shortcutsBtn = {nextBtnX, btnY, nextBtnX + BTN_SIZE, btnY + BTN_SIZE};
        nextBtnX = out.shortcutsBtn.right + 3;
        out.snapshotBtn = {nextBtnX, btnY, nextBtnX + BTN_SIZE, btnY + BTN_SIZE};
        out.pauseBtn = {out.snapshotBtn.right + 5, btnY, out.snapshotBtn.right + 5 + BTN_SIZE, btnY + BTN_SIZE};
        out.stopBtn = {out.pauseBtn.right + 5, btnY, out.pauseBtn.right + 5 + BTN_SIZE, btnY + BTN_SIZE};
    }

    out.totalLogicalWidth = std::max(INDICATOR_MIN_WIDTH, static_cast<int>(out.stopBtn.right + 6));
    out.totalLogicalHeight = INDICATOR_HEIGHT;
    return out;
}

void RecordingIndicator::ensureWindowLogicalWidth(int desiredLogicalWidth) {
    const int clampedLogicalW = std::max(INDICATOR_MIN_WIDTH, desiredLogicalWidth);
    if (clampedLogicalW == m_logicalWidth) return;
    m_logicalWidth = clampedLogicalW;
    if (!m_hwnd || !IsWindow(m_hwnd)) return;

    const int physW = scaledIndicatorMetric(m_logicalWidth, m_dpiScale);
    const int physH = scaledIndicatorMetric(INDICATOR_HEIGHT, m_dpiScale);
    RECT curWin{};
    if (!m_isDragging && GetWindowRect(m_hwnd, &curWin) && curWin.right > curWin.left) {
        const int centerX = (curWin.left + curWin.right) / 2;
        int newX = centerX - physW / 2;
        HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{sizeof(mi)};
        if (GetMonitorInfoW(mon, &mi)) {
            newX = std::clamp(newX, static_cast<int>(mi.rcWork.left),
                              static_cast<int>(std::max<LONG>(mi.rcWork.left, mi.rcWork.right - physW)));
        }
        SetWindowPos(m_hwnd, nullptr, newX, curWin.top, physW, physH,
                     SWP_NOZORDER | SWP_NOACTIVATE);
    } else {
        SetWindowPos(m_hwnd, nullptr, 0, 0, physW, physH,
                     SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    tools3000::core::WinUtils::applyUniversalRoundedCorners(
        m_hwnd, physW, physH, scaledIndicatorMetric(INDICATOR_CORNER_RADIUS, m_dpiScale));
    if (m_renderTarget) {
        m_renderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(physW), static_cast<UINT32>(physH)));
    }
    ShortcutHintOverlay::instance().updateAvoidance(avoidanceRects());
}

bool RecordingIndicator::initialize(HINSTANCE hInstance) {
    // 与截图覆盖层一样按需创建，避免隐藏的 layered D2D 窗口参与桌面合成。
    m_hInstance = hInstance;
    return m_hInstance != nullptr;
}

void RecordingIndicator::setPaused(bool paused) {
    m_paused = paused;
    if (m_borderHwnd) InvalidateRect(m_borderHwnd, nullptr, FALSE);
    if (m_hwnd) InvalidateRect(m_hwnd, nullptr, FALSE);
}

void RecordingIndicator::setRecordingRegion(int x, int y, int width, int height, float cornerRadius) {
    if (width > 1) width &= ~1;
    if (height > 1) height &= ~1;
    m_recordingRegion = { x, y, x + width, y + height };
    m_recordingCornerRadius = (std::max)(0.0f, cornerRadius);
    m_hasRecordingRegion = (width > 0 && height > 0);
}

void RecordingIndicator::clearRecordingRegion() {
    m_hasRecordingRegion = false;
    m_recordingRegion = {};
    destroyBorderWindow();
    destroyCountdownWindow();
}

std::vector<RECT> RecordingIndicator::avoidanceRects() const {
    std::vector<RECT> rects;
    if (m_countdownHwnd && IsWindow(m_countdownHwnd) && IsWindowVisible(m_countdownHwnd)) {
        RECT cdRect{};
        if (GetWindowRect(m_countdownHwnd, &cdRect) && cdRect.right > cdRect.left && cdRect.bottom > cdRect.top) {
            rects.push_back(cdRect);
        }
    }
    if (m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd)) {
        RECT barRect{};
        if (GetWindowRect(m_hwnd, &barRect) && barRect.right > barRect.left && barRect.bottom > barRect.top) {
            rects.push_back(barRect);
        }
    }
    if (!m_countingDown && m_hasRecordingRegion &&
        m_recordingRegion.right > m_recordingRegion.left &&
        m_recordingRegion.bottom > m_recordingRegion.top) {
        rects.push_back(m_recordingRegion);
    }
    return rects;
}

void RecordingIndicator::shutdown() {
    if (m_hwnd) KillTimer(m_hwnd, RENDER_TIMER_ID);
    destroyBorderWindow();
    destroyCountdownWindow();
    m_hasRecordingRegion = false;
    releaseRenderResources();
    if (m_hwnd) {
        DestroyWindow(m_hwnd);
        m_hwnd = nullptr;
    }
}

void RecordingIndicator::show() {
    m_saving = false;
    m_completed = false;
    m_completedIsGif = false;
    m_completedFilePath.clear();
    m_pinGifBtn = {0, 0, 0, 0};
    m_hoverPinGif = false;
    m_pressedButton = IndicatorButton::None;
    m_isDragging = false;
    m_completedShowTick = 0;

    POINT cursor{};
    GetCursorPos(&cursor);
    if (m_hasRecordingRegion) {
        cursor.x = (m_recordingRegion.left + m_recordingRegion.right) / 2;
        cursor.y = (m_recordingRegion.top + m_recordingRegion.bottom) / 2;
    }
    const HMONITOR monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    m_dpiScale = indicatorDpiScale(monitor);

    std::wstring initResStr;
    if (m_hasRecordingRegion) {
        initResStr = std::format(L"{}×{}",
                                 m_recordingRegion.right - m_recordingRegion.left,
                                 m_recordingRegion.bottom - m_recordingRegion.top);
    } else {
        initResStr = std::format(L"{}×{}", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    }
    const auto initStats = ScreenRecorder::instance().stats();
    m_systemAudioActive = initStats.systemAudioActive;
    m_microphoneActive = initStats.microphoneActive;
    m_windowCaptureMode = initStats.windowCaptureMode || (ScreenRecorder::instance().activeTargetWindow() != nullptr);
    m_targetWindowMinimized = initStats.targetWindowMinimized;
    m_windowInBackground = RecordingEnvironmentGuard::instance().isWindowInBackground();
    m_countingDown = (ScreenRecorder::instance().state() == RecordState::Countdown);
    m_countdownRemaining = initStats.countdownRemaining;

    const bool isZh = isChineseLanguagePreferred();
    const std::wstring initStatus = m_countingDown ? L"READY" : L"REC";
    const std::wstring initTime = m_countingDown
        ? std::to_wstring(std::max(1, m_countdownRemaining))
        : L"00:00:00";
    const std::wstring initFrame = m_countingDown ? std::wstring{} : formatFrameCounterText(0, isZh);
    const auto initLayout = computeRecordingBarLayout(
        initStatus, initTime, initResStr, initFrame,
        m_systemAudioActive, m_microphoneActive, m_countingDown, m_windowCaptureMode);
    m_logicalWidth = initLayout.totalLogicalWidth;

    if (!m_hwnd) {
        if (!m_hInstance || !createWindow(m_hInstance) || !createRenderResources()) {
            LOG_ERROR("录制指示器按需初始化失败");
            releaseRenderResources();
            if (m_hwnd) {
                DestroyWindow(m_hwnd);
                m_hwnd = nullptr;
            }
            return;
        }
        LOG_DEBUG("录制指示器按需初始化成功");
    }

    // Follow the monitor where region selection finished, including its work
    // area and effective DPI. This also avoids forcing the bar onto display 1.
    MONITORINFO monitorInfo{sizeof(monitorInfo)};
    GetMonitorInfoW(monitor, &monitorInfo);
    const int width = scaledIndicatorMetric(m_logicalWidth, m_dpiScale);
    const int height = scaledIndicatorMetric(INDICATOR_HEIGHT, m_dpiScale);

    int x = 0;
    int y = 0;
    if (m_hasRecordingRegion) {
        // 智能吸附至录制区域边沿：水平居中，优先吸附在录制区域下方
        int regW = m_recordingRegion.right - m_recordingRegion.left;
        x = m_recordingRegion.left + (regW - width) / 2;
        y = m_recordingRegion.bottom + scaledIndicatorMetric(8, m_dpiScale);
        if (y + height > monitorInfo.rcWork.bottom) {
            // 下方放不下，智能吸附在录制区域上方
            y = m_recordingRegion.top - height - scaledIndicatorMetric(8, m_dpiScale);
        }
        if (y < monitorInfo.rcWork.top) {
            // 上方也放不下，贴合在录制区域内部顶部
            y = m_recordingRegion.top + scaledIndicatorMetric(8, m_dpiScale);
        }
        x = std::clamp(x, static_cast<int>(monitorInfo.rcWork.left),
                          static_cast<int>(std::max<LONG>(monitorInfo.rcWork.left, monitorInfo.rcWork.right - width)));
    } else {
        x = monitorInfo.rcWork.left +
            ((monitorInfo.rcWork.right - monitorInfo.rcWork.left) - width) / 2;
        y = monitorInfo.rcWork.top + scaledIndicatorMetric(8, m_dpiScale);
    }

    SetWindowPos(m_hwnd, HWND_TOPMOST, x, y, width, height,
                 SWP_SHOWWINDOW | SWP_NOACTIVATE);
    const bool hideFromRec = tools3000::core::ConfigManager::instance().get<bool>(
        "/recording/hideIndicatorInCapture", true);
    tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_hwnd, hideFromRec);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(
        m_hwnd, width, height, scaledIndicatorMetric(INDICATOR_CORNER_RADIUS, m_dpiScale));
    if (m_renderTarget) {
        m_renderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(width), static_cast<UINT32>(height)));
    }

    // 创建常驻镂空发光呼吸线框
    if (m_hasRecordingRegion && m_hInstance) {
        createBorderWindow(m_hInstance);
    }

    m_lastCountdownCenterAlpha.store(0);
    m_countdownPresentedFrames.store(0);
    if (m_countingDown) {
        const ULONGLONG now64 = GetTickCount64();
        m_countdownStartTick = now64;
        m_countdownDigitTick = now64;
        m_countdownInitialTotal = (std::max)(1, m_countdownRemaining);
        m_countdownLastDigit = m_countdownRemaining;
        m_countdownPrevDigit = 0;
        updateCountdownWindow();
    } else {
        destroyCountdownWindow();
    }

    ShortcutHintOverlay::instance().updateAvoidance(avoidanceRects());

    m_blinkTick = GetTickCount();
    m_highFreqCountdownTimer = m_countingDown;
    SetTimer(m_hwnd, RENDER_TIMER_ID, m_countingDown ? 16 : 100, nullptr);
    render();
    LOG_INFO("录制指示器已显示");
}

void RecordingIndicator::hide() {
    m_pressedButton = IndicatorButton::None;
    m_isDragging = false;
    if (m_hwnd && GetCapture() == m_hwnd) {
        ReleaseCapture();
    }
    destroyBorderWindow();
    destroyCountdownWindow();
    m_hasRecordingRegion = false;
    m_saving = false;
    m_completed = false;
    m_completedIsGif = false;
    m_completedFilePath.clear();
    m_pinGifBtn = {0, 0, 0, 0};
    m_hoverPinGif = false;
    m_completedShowTick = 0;
    if (m_hwnd) {
        KillTimer(m_hwnd, RENDER_TIMER_ID);
        ShowWindow(m_hwnd, SW_HIDE);
        releaseRenderResources();
        DestroyWindow(m_hwnd);
        m_hwnd = nullptr;
    }
    m_logicalWidth = 380;
    m_paused = false;
    m_countingDown = false;
    m_countdownRemaining = 0;
    m_systemAudioPeak = 0.0f;
    m_microphonePeak = 0.0f;
    m_storageWarning = false;
    m_estimatedRemainingSec = -1;
    m_performanceLimited = false;
    m_effectiveFps = 0.0;
    m_windowCaptureMode = false;
    m_targetWindowMinimized = false;
    m_windowInBackground = false;
    m_hoverSendToBack = false;
    m_sendToBackBtn = {0, 0, 0, 0};
    LOG_DEBUG("录制指示器已隐藏");
}

void RecordingIndicator::showSaving() {
    m_pressedButton = IndicatorButton::None;
    m_isDragging = false;
    if (m_hwnd && GetCapture() == m_hwnd) {
        ReleaseCapture();
    }
    destroyBorderWindow();
    destroyCountdownWindow();
    m_hasRecordingRegion = false;
    m_saving = true;
    m_completed = false;
    m_countingDown = false;
    m_hoverStop = false;
    m_hoverShortcuts = false;
    m_hoverPause = false;
    m_hoverSnapshot = false;
    m_hoverSysAudio = false;
    m_hoverMic = false;

    const bool isZh = isChineseLanguagePreferred();
    const std::wstring statusStr = tools3000::core::trWCstrFor(isZh, L"保存中...", L"SAVING...");
    const std::wstring timeStr = formatDuration(m_duration);
    const std::wstring detailStr = tools3000::core::trWCstrFor(isZh, L"正在写入文件", L"Finalizing file");
    const int desiredW = std::max(
        268,
        static_cast<int>(std::ceil(31.0f + measureLogicalTextWidth(statusStr) + 12.0f +
                                   measureLogicalTextWidth(timeStr) + 20.0f +
                                   measureLogicalTextWidth(detailStr) + 20.0f)));

    POINT cursor{};
    GetCursorPos(&cursor);
    const HMONITOR monitor = m_hwnd && IsWindow(m_hwnd)
        ? MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST)
        : MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    m_dpiScale = indicatorDpiScale(monitor);
    m_logicalWidth = desiredW;

    if (!m_hwnd) {
        if (!m_hInstance || !createWindow(m_hInstance) || !createRenderResources()) {
            return;
        }
    }

    MONITORINFO monitorInfo{sizeof(monitorInfo)};
    GetMonitorInfoW(monitor, &monitorInfo);
    const int width = scaledIndicatorMetric(m_logicalWidth, m_dpiScale);
    const int height = scaledIndicatorMetric(INDICATOR_HEIGHT, m_dpiScale);

    RECT curRect{};
    int x = 0;
    int y = 0;
    if (IsWindowVisible(m_hwnd) && GetWindowRect(m_hwnd, &curRect) && curRect.right > curRect.left) {
        const int centerX = (curRect.left + curRect.right) / 2;
        x = std::clamp(centerX - width / 2,
                       static_cast<int>(monitorInfo.rcWork.left),
                       static_cast<int>(std::max<LONG>(monitorInfo.rcWork.left, monitorInfo.rcWork.right - width)));
        y = curRect.top;
    } else {
        x = monitorInfo.rcWork.left + ((monitorInfo.rcWork.right - monitorInfo.rcWork.left) - width) / 2;
        y = monitorInfo.rcWork.top + scaledIndicatorMetric(16, m_dpiScale);
    }

    SetWindowPos(m_hwnd, HWND_TOPMOST, x, y, width, height, SWP_SHOWWINDOW | SWP_NOACTIVATE);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(
        m_hwnd, width, height, scaledIndicatorMetric(INDICATOR_CORNER_RADIUS, m_dpiScale));
    if (m_renderTarget) {
        m_renderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(width), static_cast<UINT32>(height)));
    }
    m_blinkTick = GetTickCount();
    SetTimer(m_hwnd, RENDER_TIMER_ID, 80, nullptr);
    render();
}

void RecordingIndicator::reloadTheme() {
    if (m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd)) {
        InvalidateRect(m_hwnd, nullptr, FALSE);
    }
    if (m_countdownHwnd && IsWindow(m_countdownHwnd) && IsWindowVisible(m_countdownHwnd)) {
        renderCountdownLayered();
    }
}

void RecordingIndicator::showCompleted(const std::string& filePath, double durationSec) {
    m_pressedButton = IndicatorButton::None;
    m_isDragging = false;
    if (m_hwnd && GetCapture() == m_hwnd) {
        ReleaseCapture();
    }
    destroyBorderWindow();
    destroyCountdownWindow();
    if (m_hwnd && IsWindow(m_hwnd)) {
        SetWindowDisplayAffinity(m_hwnd, WDA_NONE);
    }
    m_hasRecordingRegion = false;
    m_saving = false;
    m_completed = true;
    m_completedFilePath = filePath;
    m_completedIsGif = PinGifDecoder::hasGifExtension(tools3000::core::WinUtils::utf8ToWstring(filePath));
    m_hoverPinGif = false;
    m_duration = durationSec;
    m_completedShowTick = GetTickCount();
    const int completedW = m_completedIsGif ? (INDICATOR_COMPLETED_WIDTH + BTN_SIZE + 5) : INDICATOR_COMPLETED_WIDTH;
    m_logicalWidth = completedW;

    POINT cursor{};
    GetCursorPos(&cursor);
    const HMONITOR monitor = m_hwnd && IsWindowVisible(m_hwnd)
        ? MonitorFromWindow(m_hwnd,MONITOR_DEFAULTTONEAREST)
        : MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    m_dpiScale = indicatorDpiScale(monitor);

    if (!m_hwnd) {
        if (!m_hInstance || !createWindow(m_hInstance) || !createRenderResources()) {
            LOG_ERROR("录制指示器按需初始化失败");
            return;
        }
    }

    MONITORINFO monitorInfo{sizeof(monitorInfo)};
    GetMonitorInfoW(monitor, &monitorInfo);
    const int width = scaledIndicatorMetric(completedW, m_dpiScale);
    const int height = scaledIndicatorMetric(INDICATOR_HEIGHT, m_dpiScale);

    const int btnY = (INDICATOR_HEIGHT - BTN_SIZE) / 2;
    m_closeBtn = {completedW - BTN_SIZE - 6, btnY, completedW - 6, btnY + BTN_SIZE};
    m_copyFileBtn = {m_closeBtn.left - BTN_SIZE - 5, btnY, m_closeBtn.left - 5, btnY + BTN_SIZE};
    m_openFolderBtn = {m_copyFileBtn.left - BTN_SIZE - 5, btnY, m_copyFileBtn.left - 5, btnY + BTN_SIZE};
    if (m_completedIsGif) {
        m_pinGifBtn = {m_openFolderBtn.left - BTN_SIZE - 5, btnY, m_openFolderBtn.left - 5, btnY + BTN_SIZE};
    } else {
        m_pinGifBtn = {0, 0, 0, 0};
    }

    RECT curRect{};
    int x = 0;
    int y = 0;
    if (IsWindowVisible(m_hwnd) && GetWindowRect(m_hwnd, &curRect)) {
        x = std::clamp<LONG>((curRect.left+curRect.right-width)/2,monitorInfo.rcWork.left,
            (std::max)(monitorInfo.rcWork.left,monitorInfo.rcWork.right-width));
        y = std::clamp<LONG>(curRect.top,monitorInfo.rcWork.top,
            (std::max)(monitorInfo.rcWork.top,monitorInfo.rcWork.bottom-height));
    } else {
        x = monitorInfo.rcWork.left +
            ((monitorInfo.rcWork.right - monitorInfo.rcWork.left) - width) / 2;
        y = monitorInfo.rcWork.top + scaledIndicatorMetric(16, m_dpiScale);
    }

    SetWindowPos(m_hwnd, HWND_TOPMOST, x, y, width, height,
                 SWP_SHOWWINDOW | SWP_NOACTIVATE);
    tools3000::core::WinUtils::allowWindowCapture(m_hwnd);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(
        m_hwnd, width, height, scaledIndicatorMetric(INDICATOR_CORNER_RADIUS, m_dpiScale));

    if (m_renderTarget) {
        m_renderTarget->Resize(D2D1::SizeU(width, height));
    }

    SetTimer(m_hwnd, RENDER_TIMER_ID, 100, nullptr);
    render();
    LOG_INFO("录制指示器已显示");
}

void RecordingIndicator::refreshCaptureAffinity() {
    const bool hideFromRec = !m_completed && tools3000::core::ConfigManager::instance().get<bool>(
        "/recording/hideIndicatorInCapture", true);
    if (m_hwnd && IsWindow(m_hwnd)) {
        tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_hwnd, hideFromRec);
    }
    if (m_borderHwnd && IsWindow(m_borderHwnd)) {
        tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_borderHwnd, hideFromRec);
    }
}

void RecordingIndicator::update(double durationSec, int frameCount) {
    m_duration = durationSec;
    m_frames = frameCount;
    m_countingDown = (ScreenRecorder::instance().state() == RecordState::Countdown);
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        updateCountdownWindow();
        render();
    } else if (!m_countingDown && m_countdownHwnd) {
        destroyCountdownWindow();
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 窗口
// ─────────────────────────────────────────────────────────────────────────────

bool RecordingIndicator::createWindow(HINSTANCE hInstance) {
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = indicatorWndProc;
    wc.hInstance = hInstance;
    wc.hCursor = LoadCursor(nullptr, IDC_HAND);
    wc.lpszClassName = INDICATOR_CLASS;
    RegisterClassExW(&wc);

    const int initPhysW = scaledIndicatorMetric(m_logicalWidth, m_dpiScale);
    const int initPhysH = scaledIndicatorMetric(INDICATOR_HEIGHT, m_dpiScale);
    m_hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        INDICATOR_CLASS, L"",
        WS_POPUP,
        0, 0, initPhysW, initPhysH,
        nullptr, nullptr, hInstance, this
    );

    if (!m_hwnd) return false;

    SetWindowLongPtrW(m_hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    SetLayeredWindowAttributes(m_hwnd, 0, 252, LWA_ALPHA);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(
        m_hwnd, initPhysW, initPhysH, scaledIndicatorMetric(INDICATOR_CORNER_RADIUS, m_dpiScale));
    const bool hideFromRec = tools3000::core::ConfigManager::instance().get<bool>(
        "/recording/hideIndicatorInCapture", true);
    tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_hwnd, hideFromRec);

    // 动态订阅当前会话切换通知 (WM_WTSSESSION_CHANGE)，保障物理控制台与 RDP 远程桌面热切换时实时刷新可见性
    if (HMODULE wtsMod = LoadLibraryW(L"wtsapi32.dll")) {
        using WtsRegFn = BOOL(WINAPI*)(HWND, DWORD);
        if (const auto regFn = reinterpret_cast<WtsRegFn>(GetProcAddress(wtsMod, "WTSRegisterSessionNotification"))) {
            regFn(m_hwnd, 0 /* NOTIFY_FOR_THIS_SESSION */);
        }
    }

    const int btnY = (INDICATOR_HEIGHT - BTN_SIZE) / 2;
    // 默认录制态按键区域（渲染时将按动态测量宽度实时刷新）
    m_stopBtn = {m_logicalWidth - BTN_SIZE - 6, btnY, m_logicalWidth - 6, btnY + BTN_SIZE};
    m_pauseBtn = {m_stopBtn.left - BTN_SIZE - 5, btnY, m_stopBtn.left - 5, btnY + BTN_SIZE};
    m_snapshotBtn = {m_pauseBtn.left - BTN_SIZE - 5, btnY, m_pauseBtn.left - 5, btnY + BTN_SIZE};
    m_microphoneBtn = {0, 0, 0, 0};
    m_systemAudioBtn = {0, 0, 0, 0};

    // 完成态按键区域
    m_closeBtn = {INDICATOR_COMPLETED_WIDTH - BTN_SIZE - 6, btnY, INDICATOR_COMPLETED_WIDTH - 6, btnY + BTN_SIZE};
    m_copyFileBtn = {m_closeBtn.left - BTN_SIZE - 5, btnY, m_closeBtn.left - 5, btnY + BTN_SIZE};
    m_openFolderBtn = {m_copyFileBtn.left - BTN_SIZE - 5, btnY, m_copyFileBtn.left - 5, btnY + BTN_SIZE};

    return true;
}

bool RecordingIndicator::createRenderResources() {
    HRESULT hr = S_OK;

    if (!m_d2dFactory) {
        hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, m_d2dFactory.ReleaseAndGetAddressOf());
        if (FAILED(hr)) return false;
    }

    if (!ensureDWriteReady()) return false;

    m_dwriteFactory->CreateTextFormat(L"Segoe UI Symbol", nullptr,
                                       DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL,
                                       DWRITE_FONT_STRETCH_NORMAL, 16.0f,
                                       tools3000::core::resolveInstalledUiLocaleNameW(),
                                       m_btnTextFormat.GetAddressOf());

    RECT rc;
    GetClientRect(m_hwnd, &rc);

    auto rtProps = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED)
    );
    auto hwndProps = D2D1::HwndRenderTargetProperties(
        m_hwnd, D2D1::SizeU(std::max<LONG>(1, rc.right), std::max<LONG>(1, rc.bottom)),
        D2D1_PRESENT_OPTIONS_IMMEDIATELY
    );

    hr = m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, m_renderTarget.GetAddressOf());
    if (FAILED(hr)) return false;

    // 禁用 D2D 的自动 DPI 缩放
    m_renderTarget->SetDpi(96.0f, 96.0f);

    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.12f, 0.12f, 0.15f, 1.0f), m_bgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 0.96f), m_textBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.84f, 0.87f, 0.92f, 0.74f), m_subTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.95f, 0.2f, 0.2f, 1.0f), m_redDotBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.95f, 0.2f, 0.2f, 0.28f), m_recordingAuraBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.96f, 0.62f, 0.04f, 0.28f), m_pausedAuraBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.96f, 0.62f, 0.04f, 1.0f), m_pausedDotBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 0.15f), m_btnBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 0.3f), m_btnHoverBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.2f, 0.85f, 0.55f, 1.0f), m_audioBrush.GetAddressOf());

    return true;
}

void RecordingIndicator::releaseRenderResources() {
    m_audioBrush.Reset();
    m_btnHoverBrush.Reset();
    m_btnBrush.Reset();
    m_pausedDotBrush.Reset();
    m_pausedAuraBrush.Reset();
    m_recordingAuraBrush.Reset();
    m_redDotBrush.Reset();
    m_subTextBrush.Reset();
    m_textBrush.Reset();
    m_bgBrush.Reset();
    m_btnTextFormat.Reset();
    m_subTextFormat.Reset();
    m_textFormat.Reset();
    m_countdownDCRT.Reset();
    m_renderTarget.Reset();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
}

// ─────────────────────────────────────────────────────────────────────────────
// 渲染
// ─────────────────────────────────────────────────────────────────────────────

void RecordingIndicator::render() {
    if (!m_renderTarget) return;

    const bool isZh = isChineseLanguagePreferred();
    std::wstring recText;
    std::wstring timeStr;
    std::wstring resStr;
    std::wstring frameStr;
    RecordingIndicatorLayout barLayout{};

    if (!m_completed && !m_saving) {
        recText = m_countingDown ? L"READY" : (m_paused ? L"PAUSED" : L"REC");
        timeStr = m_countingDown
            ? std::to_wstring(std::max(1, m_countdownRemaining))
            : formatDuration(m_duration);

        if (m_hasRecordingRegion) {
            const int rw = m_recordingRegion.right - m_recordingRegion.left;
            const int rh = m_recordingRegion.bottom - m_recordingRegion.top;
            resStr = std::format(L"{}×{}", rw, rh);
        } else {
            resStr = std::format(L"{}×{}", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        }

        frameStr = m_countingDown ? std::wstring{}
            : (m_windowCaptureMode && m_targetWindowMinimized
                ? std::wstring(tools3000::core::trWCstrFor(isZh, L"已最小化", L"Minimized"))
                : (m_storageWarning && m_estimatedRemainingSec >= 0
                    ? std::format(L"~{}m", std::max<std::int64_t>(1, m_estimatedRemainingSec / 60))
                    : m_performanceLimited
                        ? std::format(L"{:.0f} fps", m_effectiveFps)
                        : formatFrameCounterText(m_frames, isZh)));

        barLayout = computeRecordingBarLayout(
            recText, timeStr, resStr, frameStr,
            m_systemAudioActive, m_microphoneActive, m_countingDown, m_windowCaptureMode);
        ensureWindowLogicalWidth(barLayout.totalLogicalWidth);

        m_systemAudioBtn = barLayout.systemAudioBtn;
        m_microphoneBtn = barLayout.microphoneBtn;
        m_sendToBackBtn = barLayout.sendToBackBtn;
        m_shortcutsBtn = barLayout.shortcutsBtn;
        m_snapshotBtn = barLayout.snapshotBtn;
        m_pauseBtn = barLayout.pauseBtn;
        m_stopBtn = barLayout.stopBtn;
    }

    m_renderTarget->BeginDraw();
    m_renderTarget->SetTransform(D2D1::Matrix3x2F::Scale(m_dpiScale, m_dpiScale));

    // 录屏控制灵动岛跟随全局明暗主题（雪瓷高定 / 黑曜石暗房）与用户自定义强调色
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;
    if (m_textBrush) {
        m_textBrush->SetColor(pal.textPrimary);
    }
    if (m_subTextBrush) {
        m_subTextBrush->SetColor(pal.textSecondary);
    }
    IDWriteTextFormat* secondaryFormat = m_subTextFormat ? m_subTextFormat.Get() : m_textFormat.Get();
    ID2D1SolidColorBrush* secondaryBrush = m_subTextBrush ? m_subTextBrush.Get() : m_textBrush.Get();

    auto physicalSize = m_renderTarget->GetSize();
    auto size = D2D1::SizeF(physicalSize.width / m_dpiScale,
                            physicalSize.height / m_dpiScale);

    // This layered HWND uses constant alpha. The window region owns the
    // silhouette. Transparent D2D corners would otherwise composite as black.
    auto base = pal.panelBg;
    base.a = 1.f;
    m_renderTarget->Clear(base);

    if (m_saving) {
        const float phase = static_cast<float>((GetTickCount() - m_blinkTick) % 900) / 900.0f;
        const float pulse = 0.55f + 0.45f * std::sin(phase * 6.2831853f);
        ComPtr<ID2D1SolidColorBrush> saveAuraBrush, saveDotBrush;
        D2D1_COLOR_F auraCol = pal.accent;
        auraCol.a = 0.16f + 0.18f * pulse;
        D2D1_COLOR_F dotCol = pal.accent;
        dotCol.a = 0.85f + 0.15f * pulse;
        m_renderTarget->CreateSolidColorBrush(auraCol, saveAuraBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(dotCol, saveDotBrush.GetAddressOf());
        if (saveAuraBrush) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(18.0f, size.height * 0.5f), 8.5f, 8.5f), saveAuraBrush.Get());
        }
        if (saveDotBrush) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(18.0f, size.height * 0.5f), 4.5f, 4.5f), saveDotBrush.Get());
        }

        const std::wstring savingLabel = tools3000::core::trWCstrFor(isZh, L"保存中...", L"SAVING...");
        const float labelW = measureLogicalTextWidth(savingLabel) + 6.0f;
        m_renderTarget->DrawText(
            savingLabel.c_str(), static_cast<UINT32>(savingLabel.size()),
            m_textFormat.Get(),
            D2D1::RectF(31.0f, 0.0f, 31.0f + labelW, size.height),
            m_textBrush.Get());

        const std::wstring savingTime = formatDuration(m_duration);
        const float timeLeft = 31.0f + labelW + 6.0f;
        const float timeW = measureLogicalTextWidth(savingTime) + 6.0f;
        m_renderTarget->DrawText(
            savingTime.c_str(), static_cast<UINT32>(savingTime.size()),
            m_textFormat.Get(),
            D2D1::RectF(timeLeft, 0.0f, timeLeft + timeW, size.height),
            m_textBrush.Get());

        const float sepX = timeLeft + timeW + 6.0f;
        FloatingGlassBar::drawSeparator(m_renderTarget.Get(), sepX, 11.0f, size.height - 11.0f, 1.0f, isDark);

        const std::wstring detailLabel = tools3000::core::trWCstrFor(isZh, L"正在写入文件", L"Finalizing file");
        m_renderTarget->DrawText(
            detailLabel.c_str(), static_cast<UINT32>(detailLabel.size()),
            secondaryFormat,
            D2D1::RectF(sepX + 8.0f, 0.0f, (std::max)(sepX + 16.0f, size.width - 10.0f), size.height),
            secondaryBrush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP);
    } else if (m_completed) {
        // 完成态：翡翠绿指示圆点 + 柔光辐射
        ComPtr<ID2D1SolidColorBrush> doneAuraBrush, doneDotBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.06f, 0.72f, 0.44f, 0.24f), doneAuraBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.06f, 0.72f, 0.44f, 1.0f), doneDotBrush.GetAddressOf());
        if (doneAuraBrush) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(16, size.height / 2), 8.5f, 8.5f), doneAuraBrush.Get());
        }
        if (doneDotBrush) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(16, size.height / 2), 4.5f, 4.5f), doneDotBrush.Get());
        }

        std::wstring statusText = tools3000::core::trWCstrFor(isZh, L"已保存", L"SAVED");
        m_renderTarget->DrawText(statusText.c_str(), static_cast<UINT32>(statusText.size()),
                                 m_textFormat.Get(),
                                 D2D1::RectF(31, 0, 88, size.height),
                                 m_textBrush.Get());

        auto doneTimeStr = formatDuration(m_duration);
        m_renderTarget->DrawText(doneTimeStr.c_str(), static_cast<UINT32>(doneTimeStr.size()),
                                 m_textFormat.Get(),
                                 D2D1::RectF(92, 0, 162, size.height),
                                 m_textBrush.Get());

        FloatingGlassBar::drawSeparator(m_renderTarget.Get(), 167.0f, 11.0f, size.height - 11.0f, 1.0f, isDark);

        // 文件名或悬停动作提示（次级字阶，悬停右侧图标时即时解释按钮功能，零弹窗零遮挡）
        std::wstring doneSecondaryText;
        bool hasDoneHoverHint = true;
        if (m_completedIsGif && m_hoverPinGif) {
            doneSecondaryText = tools3000::core::trWCstrFor(isZh, L"贴图播放 GIF", L"Pin GIF");
        } else if (m_hoverOpenFolder) {
            doneSecondaryText = tools3000::core::trWCstrFor(isZh, L"打开所在文件夹", L"Show in Folder");
        } else if (m_hoverCopyFile) {
            doneSecondaryText = tools3000::core::trWCstrFor(isZh, L"复制录屏文件", L"Copy Video File");
        } else if (m_hoverClose) {
            doneSecondaryText = tools3000::core::trWCstrFor(isZh, L"关闭提示条", L"Dismiss");
        } else {
            hasDoneHoverHint = false;
            if (!m_completedFilePath.empty()) {
                std::filesystem::path p(tools3000::core::WinUtils::utf8ToWstring(m_completedFilePath));
                doneSecondaryText = p.filename().wstring();
            }
            if (doneSecondaryText.empty()) {
                doneSecondaryText = tools3000::core::trWCstrFor(isZh, L"录屏文件就绪", L"Video Ready");
            }
        }
        const float doneSepX = static_cast<float>(m_completedIsGif ? m_pinGifBtn.left : m_openFolderBtn.left) - 6.0f;
        m_renderTarget->DrawText(doneSecondaryText.c_str(), static_cast<UINT32>(doneSecondaryText.size()),
                                 secondaryFormat,
                                 D2D1::RectF(174, 0, (std::max)(180.0f, doneSepX - 6.0f), size.height),
                                 hasDoneHoverHint && m_textBrush ? m_textBrush.Get() : secondaryBrush,
                                 D2D1_DRAW_TEXT_OPTIONS_CLIP);

        // 分隔线
        FloatingGlassBar::drawSeparator(m_renderTarget.Get(), doneSepX, 9.0f, size.height - 9.0f, 1.0f, isDark);

        // 按钮0 (GIF 专属): 一键贴图循环播放 GIF
        if (m_completedIsGif && m_pinGifBtn.right > m_pinGifBtn.left) {
            D2D1_RECT_F pgRc = D2D1::RectF(static_cast<float>(m_pinGifBtn.left), static_cast<float>(m_pinGifBtn.top),
                                           static_cast<float>(m_pinGifBtn.right), static_cast<float>(m_pinGifBtn.bottom));
            FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), pgRc, INDICATOR_BTN_RADIUS,
                m_hoverPinGif || m_pressedButton == IndicatorButton::PinGif, true, false, false, 1.0f, isDark);
            D2D1_RECT_F pgIconRc = D2D1::RectF(pgRc.left + 4, pgRc.top + 4, pgRc.right - 4, pgRc.bottom - 4);
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionPinWindow, pgIconRc, m_textBrush.Get(), 1.0f);
        }

        // 按钮1: 打开所在文件夹
        D2D1_RECT_F ofRc = D2D1::RectF(static_cast<float>(m_openFolderBtn.left), static_cast<float>(m_openFolderBtn.top),
                                       static_cast<float>(m_openFolderBtn.right), static_cast<float>(m_openFolderBtn.bottom));
        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), ofRc, INDICATOR_BTN_RADIUS,
            m_hoverOpenFolder || m_pressedButton == IndicatorButton::OpenFolder,
            m_pressedButton == IndicatorButton::OpenFolder, false, false, 1.0f, isDark);
        D2D1_RECT_F ofIconRc = D2D1::RectF(ofRc.left + 4, ofRc.top + 4, ofRc.right - 4, ofRc.bottom - 4);
        CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionOpenFolder, ofIconRc, m_textBrush.Get(), 1.0f);

        // 按钮2: 复制文件到剪贴板
        D2D1_RECT_F cfRc = D2D1::RectF(static_cast<float>(m_copyFileBtn.left), static_cast<float>(m_copyFileBtn.top),
                                       static_cast<float>(m_copyFileBtn.right), static_cast<float>(m_copyFileBtn.bottom));
        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), cfRc, INDICATOR_BTN_RADIUS,
            m_hoverCopyFile || m_pressedButton == IndicatorButton::CopyFile,
            m_pressedButton == IndicatorButton::CopyFile, false, false, 1.0f, isDark);
        D2D1_RECT_F cfIconRc = D2D1::RectF(cfRc.left + 4, cfRc.top + 4, cfRc.right - 4, cfRc.bottom - 4);
        CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionCopy, cfIconRc, m_textBrush.Get(), 1.0f);

        // 按钮3: 关闭浮岛卡片
        D2D1_RECT_F clRc = D2D1::RectF(static_cast<float>(m_closeBtn.left), static_cast<float>(m_closeBtn.top),
                                       static_cast<float>(m_closeBtn.right), static_cast<float>(m_closeBtn.bottom));
        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), clRc, INDICATOR_BTN_RADIUS,
            m_hoverClose || m_pressedButton == IndicatorButton::Close,
            m_pressedButton == IndicatorButton::Close, false, false, 1.0f, isDark);
        D2D1_RECT_F clIconRc = D2D1::RectF(clRc.left + 5, clRc.top + 5, clRc.right - 5, clRc.bottom - 5);
        CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionCancel, clIconRc, m_textBrush.Get(), 1.0f);
    } else {
        if (!m_paused) {
            auto* auraBrush = m_recordingAuraBrush.Get();
            auto* dotBrush = m_redDotBrush.Get();
            if (auraBrush) {
                m_renderTarget->FillEllipse(
                    D2D1::Ellipse(D2D1::Point2F(16, size.height / 2), 9.0f, 9.0f),
                    auraBrush
                );
            }
            if (dotBrush) {
                m_renderTarget->FillEllipse(
                    D2D1::Ellipse(D2D1::Point2F(16, size.height / 2), 4.2f, 4.2f),
                    dotBrush
                );
                ComPtr<ID2D1SolidColorBrush> dotCoreSpec;
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.42f), dotCoreSpec.GetAddressOf());
                if (dotCoreSpec) {
                    m_renderTarget->FillEllipse(
                        D2D1::Ellipse(D2D1::Point2F(15.1f, size.height / 2 - 1.1f), 1.25f, 1.25f),
                        dotCoreSpec.Get());
                }
            }
        }

        // REC / 暂停 状态徽章胶囊（无边框柔和微光胶囊，清晰拉开状态与计时器视觉层级）
        {
            const float chipPadY = (size.height - 20.0f) * 0.5f;
            const D2D1_RECT_F statusChipRc = D2D1::RectF(
                barLayout.statusRect.left - 4.0f, chipPadY,
                barLayout.statusRect.right - 2.0f, chipPadY + 20.0f);
            ComPtr<ID2D1SolidColorBrush> statusBg, statusTxt;
            const D2D1_COLOR_F stBgCol = m_paused
                ? D2D1::ColorF(245.0f / 255.0f, 158.0f / 255.0f, 11.0f / 255.0f, isDark ? 0.18f : 0.12f)
                : (m_countingDown
                    ? D2D1::ColorF(pal.accent.r, pal.accent.g, pal.accent.b, isDark ? 0.20f : 0.12f)
                    : D2D1::ColorF(244.0f / 255.0f, 63.0f / 255.0f, 94.0f / 255.0f, isDark ? 0.18f : 0.10f));
            const D2D1_COLOR_F stTxtCol = m_paused
                ? (isDark ? D2D1::ColorF(253.0f / 255.0f, 224.0f / 255.0f, 130.0f / 255.0f, 0.98f)
                          : D2D1::ColorF(180.0f / 255.0f, 83.0f / 255.0f, 9.0f / 255.0f, 0.98f))
                : (m_countingDown ? pal.accentText
                                  : (isDark ? D2D1::ColorF(254.0f / 255.0f, 195.0f / 255.0f, 205.0f / 255.0f, 0.98f)
                                            : D2D1::ColorF(190.0f / 255.0f, 18.0f / 255.0f, 60.0f / 255.0f, 0.98f)));
            m_renderTarget->CreateSolidColorBrush(stBgCol, statusBg.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(stTxtCol, statusTxt.GetAddressOf());
            if (statusBg && statusChipRc.right > statusChipRc.left + 8.0f) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(statusChipRc, 10.0f, 10.0f), statusBg.Get());
            }
            m_renderTarget->DrawText(recText.c_str(), static_cast<UINT32>(recText.size()),
                                     m_textFormat.Get(),
                                     barLayout.statusRect,
                                     statusTxt ? statusTxt.Get() : m_textBrush.Get());
        }

        // 时间 (HH:MM:SS)（主计时字阶）
        m_renderTarget->DrawText(timeStr.c_str(), static_cast<UINT32>(timeStr.size()),
                                 m_textFormat.Get(),
                                 barLayout.timeRect,
                                 m_textBrush.Get());

        // 主计时与次级技术参数之间的短刻痕视觉分隔
        FloatingGlassBar::drawSeparator(m_renderTarget.Get(), barLayout.timeRect.right + 5.5f, 12.0f, size.height - 12.0f, 1.0f, isDark);

        // 悬停右侧控制按钮时，在次级参数槽位内零位移展示操作提示，常态展示实时分辨率与帧数
        std::wstring liveHoverHint;
        if (m_hoverSysAudio && m_systemAudioActive) {
            liveHoverHint = m_systemAudioMuted
                ? (tools3000::core::trWCstrFor(isZh, L"取消系统静音", L"Unmute Audio"))
                : (tools3000::core::trWCstrFor(isZh, L"静音系统声音", L"Mute Audio"));
        } else if (m_hoverMic && m_microphoneActive) {
            liveHoverHint = m_microphoneMuted
                ? (tools3000::core::trWCstrFor(isZh, L"取消麦克风静音", L"Unmute Mic"))
                : (tools3000::core::trWCstrFor(isZh, L"静音麦克风", L"Mute Mic"));
        } else if (m_hoverShortcuts && !m_countingDown) {
            liveHoverHint = isZh ? L"编辑快捷键" : L"Edit shortcuts";
        } else if (m_hoverSnapshot && !m_countingDown) {
            liveHoverHint = tools3000::core::trWCstrFor(isZh, L"抓拍高清截图", L"Take Snapshot");
        } else if (m_hoverPause && !m_countingDown) {
            liveHoverHint = m_paused
                ? (tools3000::core::trWCstrFor(isZh, L"继续录制", L"Resume"))
                : (tools3000::core::trWCstrFor(isZh, L"暂停录制", L"Pause"));
        } else if (m_hoverStop) {
            liveHoverHint = m_countingDown
                ? (tools3000::core::trWCstrFor(isZh, L"取消倒计时", L"Cancel Countdown"))
                : (tools3000::core::trWCstrFor(isZh, L"结束并保存", L"Stop & Save"));
        }

        if (!liveHoverHint.empty()) {
            const bool hasAudioButtons = !m_countingDown && (m_systemAudioActive || m_microphoneActive);
            const float hintRight = hasAudioButtons
                ? (std::max)(barLayout.resolutionRect.right, barLayout.frameRect.right)
                : (std::max)(barLayout.resolutionRect.right, barLayout.separatorX - 6.0f);
            m_renderTarget->DrawText(
                liveHoverHint.c_str(), static_cast<UINT32>(liveHoverHint.size()),
                secondaryFormat,
                D2D1::RectF(barLayout.resolutionRect.left, 0.0f, hintRight, size.height),
                m_textBrush ? m_textBrush.Get() : secondaryBrush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP);
        } else {
            // 实时分辨率 (次级元数据字阶，支持 1920x1080 / 3840x2160 / 7680x4320 零截断)
            m_renderTarget->DrawText(resStr.c_str(), static_cast<UINT32>(resStr.size()),
                                     secondaryFormat,
                                     barLayout.resolutionRect,
                                     secondaryBrush);

            // 帧数 / 性能状态 (次级元数据字阶，按语言显示 帧 / frames 或受限 fps)
            if (!frameStr.empty()) {
                m_renderTarget->DrawText(frameStr.c_str(), static_cast<UINT32>(frameStr.size()),
                                         secondaryFormat,
                                         barLayout.frameRect,
                                         secondaryBrush);
            }
        }

        // 系统声/麦克风双通道实时电平（静音时无右侧电平柱，图标自动切换斜杠/叉号并严格水平居中）
        const auto drawMeter = [&](const RECT& rect, CaptureIconId activeIconId, CaptureIconId mutedIconId,
                                   float peak, bool active, bool muted, bool hovered) {
            if (!active) return;
            D2D1_RECT_F bounds = D2D1::RectF(static_cast<float>(rect.left), static_cast<float>(rect.top),
                                             static_cast<float>(rect.right), static_cast<float>(rect.bottom));
            FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), bounds, INDICATOR_BTN_RADIUS, hovered, muted, muted, false, 1.0f, isDark);

            const D2D1_RECT_F iconRect = muted
                ? D2D1::RectF(static_cast<float>(rect.left + 4), static_cast<float>(rect.top + 4),
                              static_cast<float>(rect.right - 4), static_cast<float>(rect.bottom - 4))
                : D2D1::RectF(static_cast<float>(rect.left + 2), static_cast<float>(rect.top + 3),
                              static_cast<float>(rect.right - 7), static_cast<float>(rect.bottom - 3));
            CaptureVectorIcons::renderIcon(
                m_renderTarget.Get(), m_d2dFactory.Get(),
                muted ? mutedIconId : activeIconId,
                iconRect, m_textBrush.Get(), 1.0f);

            const float normalized = std::clamp(peak, 0.0f, 1.0f);
            if (!muted) {
                const float meterLeft = static_cast<float>(rect.right - 5);
                const float meterRight = static_cast<float>(rect.right - 2);
                const float meterTop = static_cast<float>(rect.bottom - 25);
                const float meterBot = static_cast<float>(rect.bottom - 3);
                ComPtr<ID2D1SolidColorBrush> meterTrack;
                m_renderTarget->CreateSolidColorBrush(
                    isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.12f)
                           : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.10f),
                    meterTrack.GetAddressOf());
                if (meterTrack) {
                    m_renderTarget->FillRoundedRectangle(
                        D2D1::RoundedRect(D2D1::RectF(meterLeft, meterTop, meterRight, meterBot), 1.5f, 1.5f),
                        meterTrack.Get());
                }
                if (normalized > 0.005f) {
                    const float fillTop = meterBot - normalized * (meterBot - meterTop);
                    const auto fill = D2D1::RoundedRect(
                        D2D1::RectF(meterLeft, fillTop, meterRight, meterBot), 1.5f, 1.5f);
                    // 广播级三段渐变电平表：底绿 -> 中琥珀 -> 顶珊瑚红
                    D2D1_GRADIENT_STOP vuStops[3] = {
                        { 0.0f, D2D1::ColorF(244.0f / 255.0f, 63.0f / 255.0f, 94.0f / 255.0f, 1.0f) },
                        { 0.45f, D2D1::ColorF(251.0f / 255.0f, 191.0f / 255.0f, 36.0f / 255.0f, 1.0f) },
                        { 1.0f, D2D1::ColorF(16.0f / 255.0f, 185.0f / 255.0f, 129.0f / 255.0f, 1.0f) }
                    };
                    ComPtr<ID2D1GradientStopCollection> vuCol;
                    ComPtr<ID2D1LinearGradientBrush> vuGrad;
                    if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(vuStops, 3, vuCol.GetAddressOf())) &&
                        SUCCEEDED(m_renderTarget->CreateLinearGradientBrush(
                            D2D1::LinearGradientBrushProperties(D2D1::Point2F(meterLeft, meterTop), D2D1::Point2F(meterLeft, meterBot)),
                            vuCol.Get(), vuGrad.GetAddressOf())) && vuGrad) {
                        m_renderTarget->FillRoundedRectangle(fill, vuGrad.Get());
                    } else if (m_audioBrush) {
                        m_renderTarget->FillRoundedRectangle(fill, m_audioBrush.Get());
                    }
                }
            }
        };
        if (!m_countingDown) {
            drawMeter(m_systemAudioBtn, CaptureIconId::ActionToggleSpeaker, CaptureIconId::ActionToggleSpeakerMuted,
                      m_systemAudioPeak, m_systemAudioActive, m_systemAudioMuted,
                      m_hoverSysAudio || m_pressedButton == IndicatorButton::SystemAudio);
            drawMeter(m_microphoneBtn, CaptureIconId::ActionToggleMic, CaptureIconId::ActionToggleMicMuted,
                      m_microphonePeak, m_microphoneActive, m_microphoneMuted,
                      m_hoverMic || m_pressedButton == IndicatorButton::Microphone);
        }

        // 分隔线（对齐截图工具栏刻痕高度）
        FloatingGlassBar::drawSeparator(m_renderTarget.Get(), barLayout.separatorX, 9.0f, size.height - 9.0f, 1.0f, isDark);

        // 独立窗口录制：静默后台置底按钮（置底替代最小化，确保 DWM 60FPS 持续绘制不中断）
        if (!m_countingDown && m_windowCaptureMode && m_sendToBackBtn.right > m_sendToBackBtn.left) {
            D2D1_RECT_F bgRc = D2D1::RectF(
                static_cast<float>(m_sendToBackBtn.left), static_cast<float>(m_sendToBackBtn.top),
                static_cast<float>(m_sendToBackBtn.right), static_cast<float>(m_sendToBackBtn.bottom));
            FloatingGlassBar::drawButtonPill(
                m_renderTarget.Get(), bgRc, INDICATOR_BTN_RADIUS,
                m_hoverSendToBack || m_pressedButton == IndicatorButton::SendToBack,
                m_windowInBackground || m_pressedButton == IndicatorButton::SendToBack, false, false, 1.0f, isDark);
            const std::wstring bgLabel = tools3000::core::trWCstrFor(isZh, L"后台", L"Bg");
            if (secondaryFormat) {
                secondaryFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                m_renderTarget->DrawText(
                    bgLabel.c_str(), static_cast<UINT32>(bgLabel.size()),
                    secondaryFormat, bgRc,
                    m_windowInBackground ? m_textBrush.Get() : secondaryBrush);
                secondaryFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            }
        }

        // 快照按钮 (ActionSnapshot 相机图标)
        if (!m_countingDown) {
            D2D1_RECT_F snapRc = D2D1::RectF(static_cast<float>(m_snapshotBtn.left), static_cast<float>(m_snapshotBtn.top),
                                             static_cast<float>(m_snapshotBtn.right), static_cast<float>(m_snapshotBtn.bottom));
            FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), snapRc, INDICATOR_BTN_RADIUS,
                m_hoverSnapshot || m_pressedButton == IndicatorButton::Snapshot,
                m_pressedButton == IndicatorButton::Snapshot, false, false, 1.0f, isDark);
            D2D1_RECT_F snapIconRc = D2D1::RectF(snapRc.left + 4, snapRc.top + 4, snapRc.right - 4, snapRc.bottom - 4);
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionSnapshot, snapIconRc, m_textBrush.Get(), 1.0f);
        }

        // 倒计时只能取消，开始写帧后才显示暂停按钮。
        if (!m_countingDown) {
            auto keyRc = D2D1::RectF(float(m_shortcutsBtn.left),float(m_shortcutsBtn.top),
                float(m_shortcutsBtn.right),float(m_shortcutsBtn.bottom));
            FloatingGlassBar::drawButtonPill(m_renderTarget.Get(),keyRc,INDICATOR_BTN_RADIUS,
                m_hoverShortcuts,m_pressedButton==IndicatorButton::Shortcuts,false,false,1.f,isDark);
            for (int i=-1;i<=1;++i)
                m_renderTarget->FillEllipse(D2D1::Ellipse({keyRc.left+14.f+i*5.f,keyRc.top+14.f},1.4f,1.4f),m_textBrush.Get());
            D2D1_RECT_F pauseRc = D2D1::RectF(static_cast<float>(m_pauseBtn.left), static_cast<float>(m_pauseBtn.top),
                                              static_cast<float>(m_pauseBtn.right), static_cast<float>(m_pauseBtn.bottom));
            FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), pauseRc, INDICATOR_BTN_RADIUS,
                m_hoverPause || m_pressedButton == IndicatorButton::Pause,
                m_paused || m_pressedButton == IndicatorButton::Pause, false, false, 1.0f, isDark);
            D2D1_RECT_F pIconRc = D2D1::RectF(
                static_cast<float>(m_pauseBtn.left + 4), static_cast<float>(m_pauseBtn.top + 4),
                static_cast<float>(m_pauseBtn.right - 4), static_cast<float>(m_pauseBtn.bottom - 4));
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
                m_paused ? CaptureIconId::ActionRecordStart : CaptureIconId::ActionRecordPause,
                pIconRc, m_textBrush.Get(), 1.0f);
        }

        // 停止按钮（与截图完成钮同级的立体珊瑚绯红实心微晶胶囊 + 纯白停止方块芯）
        D2D1_RECT_F stopRc = D2D1::RectF(static_cast<float>(m_stopBtn.left), static_cast<float>(m_stopBtn.top),
                                         static_cast<float>(m_stopBtn.right), static_cast<float>(m_stopBtn.bottom));
        FloatingGlassBar::drawStopActionPill(m_renderTarget.Get(), stopRc, INDICATOR_BTN_RADIUS,
            m_hoverStop || m_pressedButton == IndicatorButton::Stop, 1.0f);
        ComPtr<ID2D1SolidColorBrush> stopIconBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f), stopIconBrush.GetAddressOf());
        D2D1_RECT_F sIconRc = D2D1::RectF(
            static_cast<float>(m_stopBtn.left + 4), static_cast<float>(m_stopBtn.top + 4),
            static_cast<float>(m_stopBtn.right - 4), static_cast<float>(m_stopBtn.bottom - 4));
        CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(),
            CaptureIconId::ActionRecordStop, sIconRc,
            stopIconBrush ? stopIconBrush.Get() : m_textBrush.Get(), 1.0f);
    }

    const HRESULT hrEnd = m_renderTarget->EndDraw();
    if (hrEnd == D2DERR_RECREATE_TARGET) {
        releaseRenderResources();
        createRenderResources();
    }
}

std::wstring RecordingIndicator::formatDuration(double seconds) const {
    int totalSec = static_cast<int>(seconds);
    int hour = totalSec / 3600;
    int min = (totalSec % 3600) / 60;
    int sec = totalSec % 60;
    return std::format(L"{:02d}:{:02d}:{:02d}", hour, min, sec);
}

RecordingIndicator::IndicatorButton RecordingIndicator::hitTestButton(POINT logicalPt) const noexcept {
    if (m_saving) return IndicatorButton::None;
    if (m_completed) {
        if (m_completedIsGif && PtInRect(&m_pinGifBtn, logicalPt)) return IndicatorButton::PinGif;
        if (PtInRect(&m_openFolderBtn, logicalPt)) return IndicatorButton::OpenFolder;
        if (PtInRect(&m_copyFileBtn, logicalPt)) return IndicatorButton::CopyFile;
        if (PtInRect(&m_closeBtn, logicalPt)) return IndicatorButton::Close;
        return IndicatorButton::None;
    }
    if (!m_countingDown && PtInRect(&m_shortcutsBtn, logicalPt)) return IndicatorButton::Shortcuts;
    if (!m_countingDown && PtInRect(&m_pauseBtn, logicalPt)) return IndicatorButton::Pause;
    if (PtInRect(&m_stopBtn, logicalPt)) return IndicatorButton::Stop;
    if (!m_countingDown && m_windowCaptureMode && PtInRect(&m_sendToBackBtn, logicalPt)) return IndicatorButton::SendToBack;
    if (!m_countingDown && PtInRect(&m_snapshotBtn, logicalPt)) return IndicatorButton::Snapshot;
    if (!m_countingDown && m_systemAudioActive && PtInRect(&m_systemAudioBtn, logicalPt)) return IndicatorButton::SystemAudio;
    if (!m_countingDown && m_microphoneActive && PtInRect(&m_microphoneBtn, logicalPt)) return IndicatorButton::Microphone;
    return IndicatorButton::None;
}

RECT RecordingIndicator::buttonRect(IndicatorButton btn) const noexcept {
    if (m_saving) return {};
    if (m_completed) {
        switch (btn) {
            case IndicatorButton::PinGif: return m_completedIsGif ? m_pinGifBtn : RECT{};
            case IndicatorButton::OpenFolder: return m_openFolderBtn;
            case IndicatorButton::CopyFile: return m_copyFileBtn;
            case IndicatorButton::Close: return m_closeBtn;
            default: return {};
        }
    }
    switch (btn) {
        case IndicatorButton::Shortcuts: return !m_countingDown ? m_shortcutsBtn : RECT{};
        case IndicatorButton::Pause: return !m_countingDown ? m_pauseBtn : RECT{};
        case IndicatorButton::Stop: return m_stopBtn;
        case IndicatorButton::SendToBack: return (!m_countingDown && m_windowCaptureMode) ? m_sendToBackBtn : RECT{};
        case IndicatorButton::Snapshot: return !m_countingDown ? m_snapshotBtn : RECT{};
        case IndicatorButton::SystemAudio: return (!m_countingDown && m_systemAudioActive) ? m_systemAudioBtn : RECT{};
        case IndicatorButton::Microphone: return (!m_countingDown && m_microphoneActive) ? m_microphoneBtn : RECT{};
        default: return {};
    }
}

bool RecordingIndicator::isButtonHitWithSlop(IndicatorButton btn, POINT logicalPt, int slopLogical) const noexcept {
    if (btn == IndicatorButton::None) return false;
    const IndicatorButton strict = hitTestButton(logicalPt);
    if (strict == btn) return true;
    if (strict != IndicatorButton::None) return false;
    const RECT rc = buttonRect(btn);
    if (rc.right <= rc.left || rc.bottom <= rc.top) return false;
    const int pad = (std::max)(0, slopLogical);
    return logicalPt.x >= rc.left - pad && logicalPt.x <= rc.right + pad &&
           logicalPt.y >= rc.top - pad && logicalPt.y <= rc.bottom + pad;
}

void RecordingIndicator::executeButtonAction(IndicatorButton btn) {
    switch (btn) {
        case IndicatorButton::PinGif: {
            const std::wstring widePath = tools3000::core::WinUtils::utf8ToWstring(m_completedFilePath);
            if (PinGifLauncher::launch(widePath)) {
                const bool isZh = isChineseLanguagePreferred();
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"已将 GIF 贴图循环播放", L"Pinned GIF animation to desktop")});
                LOG_INFO("RecordingIndicator: launched animated GIF pin from completed card");
            }
            break;
        }
        case IndicatorButton::OpenFolder:
            tools3000::core::WinUtils::showInExplorer(tools3000::core::WinUtils::utf8ToWstring(m_completedFilePath));
            break;
        case IndicatorButton::CopyFile: {
            bool isGif = false;
            if (!m_completedFilePath.empty()) {
                std::filesystem::path p(tools3000::core::WinUtils::utf8ToWstring(m_completedFilePath));
                isGif = (_wcsicmp(p.extension().c_str(), L".gif") == 0);
            }
            const bool isZh = isChineseLanguagePreferred();
            if (isGif) {
                tools3000::core::WinUtils::copyGifToClipboard(tools3000::core::WinUtils::utf8ToWstring(m_completedFilePath));
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"GIF 已复制，可直接粘贴发送", L"GIF copied to clipboard")});
            } else {
                tools3000::core::WinUtils::copyFileToClipboard(tools3000::core::WinUtils::utf8ToWstring(m_completedFilePath));
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(isZh, L"录屏已复制到剪贴板", L"Recording copied to clipboard")});
            }
            break;
        }
        case IndicatorButton::Close: hide(); return;
        case IndicatorButton::Shortcuts: {
            RECT anchor{};
            GetWindowRect(m_hwnd,&anchor);
            bindings::open(m_hwnd,bindings::Scope::Record,anchor);
            break;
        }
        case IndicatorButton::Pause: if (m_onPause) m_onPause(); break;
        case IndicatorButton::Stop: if (m_onStop) m_onStop(); break;
        case IndicatorButton::SendToBack:
            if (m_onSendToBack) m_onSendToBack();
            m_windowInBackground = RecordingEnvironmentGuard::instance().isWindowInBackground();
            break;
        case IndicatorButton::Snapshot: if (m_onSnapshot) m_onSnapshot(); break;
        case IndicatorButton::SystemAudio: if (m_onSystemAudioMute) m_onSystemAudioMute(); break;
        case IndicatorButton::Microphone: if (m_onMicrophoneMute) m_onMicrophoneMute(); break;
        case IndicatorButton::None: break;
    }
    if (m_hwnd && IsWindow(m_hwnd)) render();
}

// ─────────────────────────────────────────────────────────────────────────────
// 窗口过程
// ─────────────────────────────────────────────────────────────────────────────

LRESULT CALLBACK RecordingIndicator::indicatorWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow(
        "RecordingIndicator::indicatorWndProc", hwnd, msg, wParam, lParam,
        [&]() -> LRESULT {
            auto* self = reinterpret_cast<RecordingIndicator*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));

    switch (msg) {
        case WM_LBUTTONDOWN: {
            if (!self) break;
            const POINT pt = {GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const float safeScale = (self->m_dpiScale > 0.0f) ? self->m_dpiScale : 1.0f;
            const POINT hitPt = {static_cast<LONG>(pt.x / safeScale), static_cast<LONG>(pt.y / safeScale)};
            const IndicatorButton hitBtn = self->hitTestButton(hitPt);
            if (hitBtn != IndicatorButton::None) {
                self->m_pressedButton = hitBtn;
                self->m_isDragging = false;
                SetCapture(hwnd);
                self->render();
                return 0;
            }
            // 空白区域或保存中状态：按住拖拽移动
            self->m_pressedButton = IndicatorButton::None;
            self->m_isDragging = true;
            self->m_dragOffset = pt;
            SetCapture(hwnd);
            return 0;
        }

        case WM_MOUSEMOVE: {
            if (!self) break;
            POINT pt = {GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            if (self->m_isDragging) {
                POINT cursor;
                GetCursorPos(&cursor);
                SetWindowPos(hwnd, nullptr,
                             cursor.x - self->m_dragOffset.x,
                             cursor.y - self->m_dragOffset.y,
                             0, 0, SWP_NOSIZE | SWP_NOZORDER);
                ShortcutHintOverlay::instance().updateAvoidance(self->avoidanceRects());
                return 0;
            }

            TRACKMOUSEEVENT tme{sizeof(tme)};
            tme.dwFlags = TME_LEAVE;
            tme.hwndTrack = hwnd;
            TrackMouseEvent(&tme);

            const float safeScale = (self->m_dpiScale > 0.0f) ? self->m_dpiScale : 1.0f;
            const POINT hitPt = {static_cast<LONG>(pt.x / safeScale), static_cast<LONG>(pt.y / safeScale)};

            bool changed = false;
            if (self->m_pressedButton != IndicatorButton::None && (wParam & MK_LBUTTON) == 0) {
                MSG pendingUp{};
                if (!PeekMessageW(&pendingUp, hwnd, WM_LBUTTONUP, WM_LBUTTONUP, PM_NOREMOVE)) {
                    self->m_pressedButton = IndicatorButton::None;
                    changed = true;
                }
            }
            if (self->m_saving) {
                if (changed) self->render();
                return 0;
            }
            const IndicatorButton hovered = self->hitTestButton(hitPt);
            auto setHover = [&](bool& field, IndicatorButton target) {
                const bool next = (hovered == target);
                if (field != next) { field = next; changed = true; }
            };
            if (self->m_completed) {
                setHover(self->m_hoverPinGif, IndicatorButton::PinGif);
                setHover(self->m_hoverOpenFolder, IndicatorButton::OpenFolder);
                setHover(self->m_hoverCopyFile, IndicatorButton::CopyFile);
                setHover(self->m_hoverClose, IndicatorButton::Close);
            } else {
                setHover(self->m_hoverStop, IndicatorButton::Stop);
                setHover(self->m_hoverShortcuts, IndicatorButton::Shortcuts);
                setHover(self->m_hoverPause, IndicatorButton::Pause);
                setHover(self->m_hoverSnapshot, IndicatorButton::Snapshot);
                setHover(self->m_hoverSendToBack, IndicatorButton::SendToBack);
                setHover(self->m_hoverSysAudio, IndicatorButton::SystemAudio);
                setHover(self->m_hoverMic, IndicatorButton::Microphone);
            }
            if (changed) self->render();
            return 0;
        }

        case WM_MOUSELEAVE: {
            if (!self) break;
            bool changed = self->m_hoverShortcuts || self->m_hoverStop || self->m_hoverPause || self->m_hoverSnapshot ||
                           self->m_hoverSendToBack || self->m_hoverSysAudio || self->m_hoverMic ||
                           self->m_hoverPinGif || self->m_hoverOpenFolder || self->m_hoverCopyFile || self->m_hoverClose;
            self->m_hoverShortcuts = self->m_hoverStop = self->m_hoverPause = self->m_hoverSnapshot = self->m_hoverSendToBack = false;
            self->m_hoverSysAudio = self->m_hoverMic = self->m_hoverPinGif = false;
            self->m_hoverOpenFolder = self->m_hoverCopyFile = self->m_hoverClose = false;
            if (changed) self->render();
            return 0;
        }

        case WM_SETCURSOR: {
            if (self && LOWORD(lParam) == HTCLIENT) {
                POINT pt;
                GetCursorPos(&pt);
                ScreenToClient(hwnd, &pt);
                const float safeScale = (self->m_dpiScale > 0.0f) ? self->m_dpiScale : 1.0f;
                const POINT hitPt = {static_cast<LONG>(pt.x / safeScale), static_cast<LONG>(pt.y / safeScale)};
                const bool overBtn = (self->hitTestButton(hitPt) != IndicatorButton::None);
                SetCursor(LoadCursor(nullptr, overBtn ? IDC_HAND : IDC_SIZEALL));
                return TRUE;
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        }

        case WM_LBUTTONUP: {
            if (!self) return 0;
            // 必须先快照并复位按压与拖拽态，再调用 ReleaseCapture()，防止同步 WM_CAPTURECHANGED 清空状态
            const IndicatorButton pressedBtn = self->m_pressedButton;
            self->m_pressedButton = IndicatorButton::None;
            const bool wasDragging = self->m_isDragging;
            self->m_isDragging = false;
            if (GetCapture() == hwnd) {
                ReleaseCapture();
            }
            if (pressedBtn != IndicatorButton::None) {
                const float safeScale = (self->m_dpiScale > 0.0f) ? self->m_dpiScale : 1.0f;
                const POINT hitPt = {
                    static_cast<LONG>(GET_X_LPARAM(lParam) / safeScale),
                    static_cast<LONG>(GET_Y_LPARAM(lParam) / safeScale)};
                if (self->isButtonHitWithSlop(pressedBtn, hitPt, 4)) {
                    self->executeButtonAction(pressedBtn);
                } else {
                    self->render();
                }
            } else if (wasDragging) {
                self->render();
            }
            return 0;
        }

        case WM_CANCELMODE:
        case WM_CAPTURECHANGED: {
            if (self) {
                const bool hadPressed = (self->m_pressedButton != IndicatorButton::None);
                self->m_pressedButton = IndicatorButton::None;
                self->m_isDragging = false;
                if (msg == WM_CANCELMODE && GetCapture() == hwnd) {
                    ReleaseCapture();
                }
                if (hadPressed) self->render();
            }
            return 0;
        }

        case WM_TIMER: {
            if (self && wParam == RENDER_TIMER_ID) {
                if (self->m_saving) {
                    self->render();
                    return 0;
                }
                if (self->m_completed) {
                    if (GetTickCount() - self->m_completedShowTick > 8000) {
                        self->hide();
                        return 0;
                    }
                    self->render();
                    return 0;
                }
                const auto stats = ScreenRecorder::instance().stats();
                self->m_duration = stats.durationSec;
                self->m_frames = stats.frameCount;
                self->m_systemAudioPeak = stats.systemAudioPeak;
                self->m_microphonePeak = stats.microphonePeak;
                self->m_systemAudioActive = stats.systemAudioActive;
                self->m_microphoneActive = stats.microphoneActive;
                self->m_systemAudioMuted = stats.systemAudioMuted;
                self->m_microphoneMuted = stats.microphoneMuted;
                self->m_countingDown = ScreenRecorder::instance().state() == RecordState::Countdown;
                self->m_countdownRemaining = stats.countdownRemaining;
                if (self->m_countingDown != self->m_highFreqCountdownTimer) {
                    self->m_highFreqCountdownTimer = self->m_countingDown;
                    SetTimer(hwnd, RENDER_TIMER_ID, self->m_countingDown ? 16 : 100, nullptr);
                }
                self->m_storageWarning = stats.storageWarning;
                self->m_estimatedRemainingSec = stats.estimatedRemainingSec;
                self->m_performanceLimited = stats.performanceLimited;
                self->m_effectiveFps = stats.effectiveFps;
                self->m_windowCaptureMode = stats.windowCaptureMode || (ScreenRecorder::instance().activeTargetWindow() != nullptr);
                self->m_targetWindowMinimized = stats.targetWindowMinimized;
                self->m_windowInBackground = RecordingEnvironmentGuard::instance().isWindowInBackground();
                self->updateCountdownWindow();
                self->updateBorderPulse();
                self->render();  // 刷新闪烁
            }
            return 0;
        }

        case WM_DPICHANGED: {
            if (!self) break;
            self->m_dpiScale = tools3000::core::WinUtils::getUiScale(hwnd);
            const auto* suggested = reinterpret_cast<const RECT*>(lParam);
            const int logicalW = self->m_logicalWidth;
            const int width = scaledIndicatorMetric(logicalW, self->m_dpiScale);
            const int height = scaledIndicatorMetric(INDICATOR_HEIGHT, self->m_dpiScale);
            SetWindowPos(hwnd, nullptr, suggested->left, suggested->top, width, height,
                         SWP_NOZORDER | SWP_NOACTIVATE);
            tools3000::core::WinUtils::applyUniversalRoundedCorners(
                hwnd, width, height, scaledIndicatorMetric(INDICATOR_CORNER_RADIUS, self->m_dpiScale));
            if (self->m_renderTarget) {
                self->m_renderTarget->Resize(D2D1::SizeU(width, height));
                self->render();
            }
            return 0;
        }

        case 0x02B1 /* WM_WTSSESSION_CHANGE */: {
            if (self) {
                self->refreshCaptureAffinity();
            }
            return 0;
        }

        default:
            return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    return DefWindowProcW(hwnd, msg, wParam, lParam);
        });
}

// ─────────────────────────────────────────────────────────────────────────────
// 常驻镂空发光呼吸线框实现
// ─────────────────────────────────────────────────────────────────────────────

LRESULT CALLBACK RecordingIndicator::borderWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_NCHITTEST) return HTTRANSPARENT;
    if (msg == WM_ERASEBKGND) return 1;
    if (msg == WM_PAINT) {
        PAINTSTRUCT ps;
        HDC hdc = BeginPaint(hwnd, &ps);
        RECT rc;
        GetClientRect(hwnd, &rc);
        bool paused = RecordingIndicator::instance().isPaused();
        // 暂停时黄光呼吸 (RGB(245, 158, 11))、录制中红光提示 (RGB(239, 68, 68))
        COLORREF color = paused ? RGB(245, 158, 11) : RGB(239, 68, 68);
        HBRUSH brush = CreateSolidBrush(color);
        FillRect(hdc, &rc, brush);
        DeleteObject(brush);
        EndPaint(hwnd, &ps);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

bool RecordingIndicator::createBorderWindow(HINSTANCE hInstance) {
    if (m_borderHwnd) destroyBorderWindow();
    if (!m_hasRecordingRegion) return false;

    if (!s_borderClassRegistered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = borderWndProc;
        wc.hInstance = hInstance;
        wc.lpszClassName = BORDER_CLASS;
        RegisterClassExW(&wc);
        s_borderClassRegistered = true;
    }

    int bw = 3; // 3px 纯正发光边框
    int x = m_recordingRegion.left - bw;
    int y = m_recordingRegion.top - bw;
    int w = (m_recordingRegion.right - m_recordingRegion.left) + bw * 2;
    int h = (m_recordingRegion.bottom - m_recordingRegion.top) + bw * 2;

    m_borderHwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        BORDER_CLASS, L"",
        WS_POPUP,
        x, y, w, h,
        nullptr, nullptr, hInstance, nullptr
    );

    if (!m_borderHwnd) return false;
    SetPropW(m_borderHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));

    // 镂空内部区域，仅保留四周边缘，杜绝遮挡中间内容与光标操作
    HRGN outerRgn = nullptr;
    HRGN innerRgn = nullptr;
    if (m_recordingCornerRadius > 0.5f) {
        int outerR = static_cast<int>(std::round(m_recordingCornerRadius + bw));
        int innerR = static_cast<int>(std::round(m_recordingCornerRadius));
        outerRgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, outerR * 2, outerR * 2);
        innerRgn = CreateRoundRectRgn(bw, bw, w - bw + 1, h - bw + 1, innerR * 2, innerR * 2);
    } else {
        outerRgn = CreateRectRgn(0, 0, w, h);
        innerRgn = CreateRectRgn(bw, bw, w - bw, h - bw);
    }
    CombineRgn(outerRgn, outerRgn, innerRgn, RGN_DIFF);
    SetWindowRgn(m_borderHwnd, outerRgn, TRUE);
    DeleteObject(innerRgn);

    SetLayeredWindowAttributes(m_borderHwnd, 0, 220, LWA_ALPHA);

    // 在本地支持环境下从录屏捕获中剔除此发光线框；若处于 RDP 远程桌面或旧版 Server 则自动回退 WDA_NONE 确保用户肉眼可见
    const bool hideFromRec = tools3000::core::ConfigManager::instance().get<bool>(
        "/recording/hideIndicatorInCapture", true);
    tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_borderHwnd, hideFromRec);

    ShowWindow(m_borderHwnd, SW_SHOWNOACTIVATE);
    UpdateWindow(m_borderHwnd);
    return true;
}

void RecordingIndicator::destroyBorderWindow() {
    if (m_borderHwnd) {
        ShowWindow(m_borderHwnd, SW_HIDE);
        DestroyWindow(m_borderHwnd);
        m_borderHwnd = nullptr;
    }
}

void RecordingIndicator::updateBorderPulse() {
    if (!m_borderHwnd || !IsWindow(m_borderHwnd)) return;
    DWORD now = GetTickCount();
    // 1.2 秒一个呼吸周期 (150 ~ 240 alpha)
    float phase = static_cast<float>((now % 1200)) / 1200.0f;
    float pulse = 0.5f + 0.5f * std::sin(phase * 6.2831853f);
    BYTE alpha = static_cast<BYTE>(150.0f + pulse * 90.0f);
    SetLayeredWindowAttributes(m_borderHwnd, 0, alpha, LWA_ALPHA);
}

// ─────────────────────────────────────────────────────────────────────────────
// 视口居中 60FPS 纯圆形光学倒计时圆盘 + 独立悬浮微晶提示胶囊 (UpdateLayeredWindow + Direct2D)
// ─────────────────────────────────────────────────────────────────────────────

static std::wstring resolveCountdownEffectTip(bool isZh) {
    const auto& rec = ScreenRecorder::instance();
    if (rec.wasLastSessionStudioMode()) {
        const auto studioCfg = rec.lastStudioConfig();
        const bool zoomOn = studioCfg.autoZoomEnabled && studioCfg.zoomMode != StudioZoomMode::None;
        if (zoomOn) {
            if (studioCfg.zoomMode == StudioZoomMode::Motion3D) {
                return tools3000::core::trWCstrFor(isZh, L"点击鼠标 3D 立体缩放 · 录后可调", L"Click for 3D zoom · Editable");
            }
            return tools3000::core::trWCstrFor(isZh, L"点击鼠标自动平滑缩放 · 录后可调", L"Click to auto-zoom · Editable");
        }
        return tools3000::core::trWCstrFor(isZh, L"鼠标平滑轨迹 · 录后可加缩放", L"Smooth cursor · Zoom editable");
    }

    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool clickZoom = cfg.get<bool>("/recording/showClickZoom", true);
    const bool clickRipple = cfg.get<bool>("/recording/showClickEffects", false);
    if (clickZoom || clickRipple) {
        return tools3000::core::trWCstrFor(isZh, L"鼠标点击动效已开启", L"Click effects active");
    }
    return {};
}

LRESULT CALLBACK RecordingIndicator::countdownWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_NCHITTEST) return HTTRANSPARENT;
    if (msg == WM_ERASEBKGND) return 1;
    if (msg == WM_KEYDOWN && wParam == VK_SPACE) {
        ScreenRecorder::instance().skipCountdown();
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

void RecordingIndicator::renderCountdownLayered() {
    if (!m_countdownHwnd || !IsWindow(m_countdownHwnd)) return;
    if (!m_d2dFactory) {
        if (FAILED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, m_d2dFactory.ReleaseAndGetAddressOf()))) {
            return;
        }
    }
    if (!ensureDWriteReady()) return;

    if (!m_countdownDCRT) {
        D2D1_RENDER_TARGET_PROPERTIES props = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f,
            96.0f,
            D2D1_RENDER_TARGET_USAGE_NONE,
            D2D1_FEATURE_LEVEL_DEFAULT);
        if (FAILED(m_d2dFactory->CreateDCRenderTarget(&props, m_countdownDCRT.ReleaseAndGetAddressOf()))) {
            return;
        }
        m_countdownDCRT->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        m_countdownDCRT->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    }

    RECT winRc{};
    if (!GetWindowRect(m_countdownHwnd, &winRc)) return;
    const int physW = winRc.right - winRc.left;
    const int physH = winRc.bottom - winRc.top;
    if (physW <= 0 || physH <= 0) return;

    const HMONITOR mon = MonitorFromWindow(m_countdownHwnd, MONITOR_DEFAULTTONEAREST);
    const float scale = (std::max)(1.0f, indicatorDpiScale(mon));

    const ULONGLONG nowTick = GetTickCount64();
    int count = ScreenRecorder::instance().stats().countdownRemaining;
    if (count <= 0) count = 1;
    if (count != m_countdownLastDigit) {
        if (m_countdownLastDigit > 0) {
            m_countdownPrevDigit = m_countdownLastDigit;
        }
        m_countdownLastDigit = count;
        m_countdownDigitTick = nowTick;
    }
    if (count > m_countdownInitialTotal) {
        m_countdownInitialTotal = count;
    }

    const float subSecMs = static_cast<float>(nowTick >= m_countdownDigitTick ? (nowTick - m_countdownDigitTick) : 0ULL);
    const float subSecFrac = std::clamp(subSecMs / 1000.0f, 0.0f, 0.996f);

    // 1) 球体阻尼弹簧心跳呼吸（切拍瞬间微微充盈膨胀并弹性落稳，赋予真实物理体量感）
    const float beatT = std::clamp(subSecMs / 380.0f, 0.0f, 1.0f);
    const float orbSpring = 1.0f + 0.036f * std::exp(-5.4f * beatT) * std::sin(beatT * 6.2831853f * 0.95f);

    // 2) 中心数字电影焦段弹性入场（0.70 -> 1.07 -> 1.00 欠阻尼回弹，饱满有力）
    const float digitT = std::clamp(subSecMs / 320.0f, 0.0f, 1.0f);
    const float digitSpring = (digitT < 1.0f)
        ? (1.0f - 0.30f * std::exp(-6.8f * digitT) * std::cos(digitT * 5.2f))
        : 1.0f;
    const float digitAlpha = std::clamp(0.20f + 0.80f * (1.0f - (1.0f - std::min(1.0f, subSecMs / 150.0f)) *
                                                              (1.0f - std::min(1.0f, subSecMs / 150.0f))),
                                        0.0f, 1.0f);

    // 3) 呼吸光核强度（切拍时明亮绽放后柔和回落）
    const float coreBeatGlow = 0.22f + 0.16f * std::exp(-3.4f * subSecFrac);

    HDC screenDC = GetDC(nullptr);
    if (!screenDC) return;
    HDC memDC = CreateCompatibleDC(screenDC);
    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = physW;
    bmi.bmiHeader.biHeight = -physH; // top-down 32-bit pre-multiplied BGRA
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* pvBits = nullptr;
    HBITMAP dib = CreateDIBSection(screenDC, &bmi, DIB_RGB_COLORS, &pvBits, nullptr, 0);
    if (!dib || !pvBits) {
        if (dib) DeleteObject(dib);
        DeleteDC(memDC);
        ReleaseDC(nullptr, screenDC);
        return;
    }
    std::fill_n(static_cast<std::uint32_t*>(pvBits),
                static_cast<std::size_t>(physW) * static_cast<std::size_t>(physH),
                0u);
    HGDIOBJ oldBmp = SelectObject(memDC, dib);

    const RECT bindRc{0, 0, physW, physH};
    if (SUCCEEDED(m_countdownDCRT->BindDC(memDC, &bindRc))) {
        m_countdownDCRT->BeginDraw();
        m_countdownDCRT->SetTransform(D2D1::Matrix3x2F::Scale(scale, scale));
        m_countdownDCRT->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));

        const bool isZh = isChineseLanguagePreferred();
        const std::wstring effectTip = resolveCountdownEffectTip(isZh);
        const bool hasEffectTip = !effectTip.empty();

        const float logicalW = static_cast<float>(physW) / scale;
        const float cx = logicalW * 0.5f;
        const float cy = hasEffectTip ? 108.0f : 112.0f;
        const float discR = 82.0f;
        const float ringR = 67.5f;

        // 逐拍能量色谱：常规拍遵循全局主题色，最后一秒（count == 1）柔和融进暖琥珀金流光，蓄势开录
        const auto accent = FloatingGlassBar::effectiveAccentRGB();
        const bool isFinalBeat = (count == 1);
        const auto lerpChan = [](float a, float b, float t) noexcept {
            return std::clamp(a + (b - a) * t, 0.0f, 1.0f);
        };
        const D2D1_COLOR_F energyStart = isFinalBeat
            ? D2D1::ColorF(1.00f, 0.87f, 0.45f, 1.0f)  // 晨露暖金高光
            : D2D1::ColorF(lerpChan(accent.r, 0.72f, 0.48f),
                           lerpChan(accent.g, 0.90f, 0.48f),
                           lerpChan(accent.b, 1.00f, 0.48f),
                           1.0f);
        const D2D1_COLOR_F energyMain = isFinalBeat
            ? D2D1::ColorF(lerpChan(accent.r, 0.98f, 0.64f),
                           lerpChan(accent.g, 0.68f, 0.64f),
                           lerpChan(accent.b, 0.24f, 0.64f),
                           1.0f)
            : D2D1::ColorF(accent.r, accent.g, accent.b, 1.0f);
        const D2D1_COLOR_F energyDeep = isFinalBeat
            ? D2D1::ColorF(0.95f, 0.44f, 0.34f, 1.0f)  // 暖珊瑚尾韵
            : D2D1::ColorF(lerpChan(accent.r, 0.48f, 0.30f),
                           lerpChan(accent.g, 0.36f, 0.30f),
                           lerpChan(accent.b, 0.96f, 0.30f),
                           1.0f);

        const D2D1::Matrix3x2F baseScaleXf = D2D1::Matrix3x2F::Scale(scale, scale);
        const D2D1::Matrix3x2F orbXf =
            D2D1::Matrix3x2F::Scale(orbSpring, orbSpring, D2D1::Point2F(cx, cy)) * baseScaleXf;

        // 1. 双层空气悬浮立体投影（深空柔影 + 底部主题色柔和环境漫反射底光）
        {
            for (int s = 6; s >= 1; --s) {
                const float expand = static_cast<float>(s) * 3.6f;
                const float yOff = static_cast<float>(s) * 1.9f;
                const float a = 0.022f + 0.016f * static_cast<float>(7 - s);
                ComPtr<ID2D1SolidColorBrush> shBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(D2D1::ColorF(0.01f, 0.02f, 0.05f, a), &shBrush))) {
                    m_countdownDCRT->FillEllipse(
                        D2D1::Ellipse(D2D1::Point2F(cx, cy + yOff), discR + expand, discR + expand),
                        shBrush.Get());
                }
            }

            // 底部微光漫反射投影（让深色光学球具有真实的彩色体量浮空感）
            D2D1_GRADIENT_STOP ambStops[2] = {
                {0.0f, D2D1::ColorF(energyMain.r, energyMain.g, energyMain.b, 0.22f)},
                {1.0f, D2D1::ColorF(energyMain.r, energyMain.g, energyMain.b, 0.0f)}
            };
            ComPtr<ID2D1GradientStopCollection> ambCol;
            ComPtr<ID2D1RadialGradientBrush> ambBrush;
            if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(ambStops, 2, &ambCol)) &&
                SUCCEEDED(m_countdownDCRT->CreateRadialGradientBrush(
                    D2D1::RadialGradientBrushProperties(
                        D2D1::Point2F(cx, cy + 14.0f),
                        D2D1::Point2F(0.0f, 0.0f),
                        discR + 24.0f,
                        discR + 18.0f),
                    ambCol.Get(),
                    &ambBrush))) {
                m_countdownDCRT->FillEllipse(
                    D2D1::Ellipse(D2D1::Point2F(cx, cy + 14.0f), discR + 24.0f, discR + 18.0f),
                    ambBrush.Get());
            }
        }

        // 2. 双波错相声呐呼吸光环（主波 + 180ms 滞后次波，带柔焦羽化晕边 + 清晰光丝）
        {
            const auto drawSonarWave = [&](float frac, float maxExpand, float alphaScale) {
                if (frac <= 0.0f || frac >= 1.0f) return;
                const float ease = 1.0f - (1.0f - frac) * (1.0f - frac) * (1.0f - frac);
                const float fade = (1.0f - ease) * (1.0f - ease * 0.25f) * alphaScale;
                if (fade <= 0.008f) return;
                const float r = discR + 1.5f + ease * maxExpand;

                ComPtr<ID2D1SolidColorBrush> haloBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(energyMain.r, energyMain.g, energyMain.b, fade * 0.38f), &haloBrush))) {
                    m_countdownDCRT->DrawEllipse(
                        D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r),
                        haloBrush.Get(),
                        6.5f * (1.0f - 0.35f * ease));
                }
                ComPtr<ID2D1SolidColorBrush> coreBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(energyStart.r, energyStart.g, energyStart.b, fade * 0.85f), &coreBrush))) {
                    m_countdownDCRT->DrawEllipse(
                        D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r),
                        coreBrush.Get(),
                        1.9f * (1.0f - 0.45f * ease));
                }
            };
            drawSonarWave(subSecFrac, 22.0f, 0.48f);
            const float secondWaveFrac = std::clamp((subSecMs - 175.0f) / 825.0f, 0.0f, 1.0f);
            drawSonarWave(secondWaveFrac, 17.5f, 0.30f);
        }

        // 应用球体心跳弹性矩阵绘制完整光学晶球本体
        m_countdownDCRT->SetTransform(orbXf);

        // 3. 饱满立体微晶光学晶球本体 (Multi-Layer Volumetric Glass Orb)
        {
            // 3.1 偏心球面径向体量主底（中心偏上温润透亮，边缘沉稳聚敛，彻底告别扁平贴纸感）
            D2D1_GRADIENT_STOP bodyStops[3] = {
                {0.00f, D2D1::ColorF(0.16f, 0.20f, 0.31f, 0.96f)},
                {0.58f, D2D1::ColorF(0.08f, 0.11f, 0.19f, 0.98f)},
                {1.00f, D2D1::ColorF(0.04f, 0.06f, 0.11f, 0.99f)}
            };
            ComPtr<ID2D1GradientStopCollection> bodyCol;
            ComPtr<ID2D1RadialGradientBrush> bodyGrad;
            if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(bodyStops, 3, &bodyCol)) &&
                SUCCEEDED(m_countdownDCRT->CreateRadialGradientBrush(
                    D2D1::RadialGradientBrushProperties(
                        D2D1::Point2F(cx, cy),
                        D2D1::Point2F(-10.0f, -24.0f),
                        discR,
                        discR),
                    bodyCol.Get(),
                    &bodyGrad))) {
                m_countdownDCRT->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), discR, discR), bodyGrad.Get());
            }

            // 3.2 内腔核心聚光氛围球（随节拍呼吸律动，从内部照亮整颗晶球，赋予温润饱足感）
            D2D1_GRADIENT_STOP innerGlowStops[3] = {
                {0.00f, D2D1::ColorF(energyMain.r, energyMain.g, energyMain.b, coreBeatGlow)},
                {0.52f, D2D1::ColorF(energyDeep.r, energyDeep.g, energyDeep.b, coreBeatGlow * 0.42f)},
                {1.00f, D2D1::ColorF(energyDeep.r, energyDeep.g, energyDeep.b, 0.0f)}
            };
            ComPtr<ID2D1GradientStopCollection> innerCol;
            ComPtr<ID2D1RadialGradientBrush> innerGlow;
            if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(innerGlowStops, 3, &innerCol)) &&
                SUCCEEDED(m_countdownDCRT->CreateRadialGradientBrush(
                    D2D1::RadialGradientBrushProperties(
                        D2D1::Point2F(cx, cy + 6.0f),
                        D2D1::Point2F(0.0f, 0.0f),
                        discR * 0.88f,
                        discR * 0.88f),
                    innerCol.Get(),
                    &innerGlow))) {
                m_countdownDCRT->FillEllipse(
                    D2D1::Ellipse(D2D1::Point2F(cx, cy), discR - 2.0f, discR - 2.0f),
                    innerGlow.Get());
            }

            // 3.3 顶部光学凸面穹顶镜面弧光 (Specular Glass Dome Highlight)
            ComPtr<ID2D1EllipseGeometry> clipOrb;
            ComPtr<ID2D1Layer> domeLayer;
            if (SUCCEEDED(m_d2dFactory->CreateEllipseGeometry(
                    D2D1::Ellipse(D2D1::Point2F(cx, cy), discR - 1.4f, discR - 1.4f), &clipOrb)) &&
                SUCCEEDED(m_countdownDCRT->CreateLayer(&domeLayer))) {
                D2D1_LAYER_PARAMETERS lp = D2D1::LayerParameters(
                    D2D1::InfiniteRect(),
                    clipOrb.Get(),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    D2D1::IdentityMatrix(),
                    1.0f,
                    nullptr,
                    D2D1_LAYER_OPTIONS_NONE);
                m_countdownDCRT->PushLayer(&lp, domeLayer.Get());

                D2D1_GRADIENT_STOP domeStops[3] = {
                    {0.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.17f)},
                    {0.48f, D2D1::ColorF(0.92f, 0.96f, 1.0f, 0.055f)},
                    {1.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.0f)}
                };
                ComPtr<ID2D1GradientStopCollection> domeCol;
                ComPtr<ID2D1LinearGradientBrush> domeBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(domeStops, 3, &domeCol)) &&
                    SUCCEEDED(m_countdownDCRT->CreateLinearGradientBrush(
                        D2D1::LinearGradientBrushProperties(
                            D2D1::Point2F(cx, cy - discR),
                            D2D1::Point2F(cx, cy + 4.0f)),
                        domeCol.Get(),
                        &domeBrush))) {
                    m_countdownDCRT->FillEllipse(
                        D2D1::Ellipse(D2D1::Point2F(cx, cy - discR * 0.46f), discR * 0.92f, discR * 0.64f),
                        domeBrush.Get());
                }

                // 底部反光弧月（微弱能量色彩从球底折射回弹）
                D2D1_GRADIENT_STOP bottomBounceStops[2] = {
                    {0.0f, D2D1::ColorF(energyStart.r, energyStart.g, energyStart.b, 0.14f)},
                    {1.0f, D2D1::ColorF(energyStart.r, energyStart.g, energyStart.b, 0.0f)}
                };
                ComPtr<ID2D1GradientStopCollection> bbCol;
                ComPtr<ID2D1RadialGradientBrush> bbBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(bottomBounceStops, 2, &bbCol)) &&
                    SUCCEEDED(m_countdownDCRT->CreateRadialGradientBrush(
                        D2D1::RadialGradientBrushProperties(
                            D2D1::Point2F(cx, cy + discR * 0.85f),
                            D2D1::Point2F(0.0f, 0.0f),
                            discR * 0.65f,
                            discR * 0.36f),
                        bbCol.Get(),
                        &bbBrush))) {
                    m_countdownDCRT->FillEllipse(
                        D2D1::Ellipse(D2D1::Point2F(cx, cy + discR * 0.72f), discR * 0.72f, discR * 0.40f),
                        bbBrush.Get());
                }

                m_countdownDCRT->PopLayer();
            }

            // 3.4 双层精密微晶倒角外框（顶部亮银 -> 中部过渡 -> 底部能量色柔和反光 + 内缩玻璃厚壁暗线）
            D2D1_GRADIENT_STOP bezelStops[3] = {
                {0.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.42f)},
                {0.52f, D2D1::ColorF(0.86f, 0.91f, 1.0f, 0.12f)},
                {1.00f, D2D1::ColorF(energyStart.r, energyStart.g, energyStart.b, 0.28f)}
            };
            ComPtr<ID2D1GradientStopCollection> bezelCol;
            ComPtr<ID2D1LinearGradientBrush> bezelBrush;
            if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(bezelStops, 3, &bezelCol)) &&
                SUCCEEDED(m_countdownDCRT->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(
                        D2D1::Point2F(cx, cy - discR),
                        D2D1::Point2F(cx, cy + discR)),
                    bezelCol.Get(),
                    &bezelBrush))) {
                m_countdownDCRT->DrawEllipse(
                    D2D1::Ellipse(D2D1::Point2F(cx, cy), discR - 0.8f, discR - 0.8f),
                    bezelBrush.Get(),
                    1.6f);
            }
            ComPtr<ID2D1SolidColorBrush> innerRimShadow;
            if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.34f), &innerRimShadow))) {
                m_countdownDCRT->DrawEllipse(
                    D2D1::Ellipse(D2D1::Point2F(cx, cy), discR - 2.6f, discR - 2.6f),
                    innerRimShadow.Get(),
                    1.0f);
            }
        }

        // 4. 精密仪器 36 枚表盘微刻度 + 饱满 3D 霓虹玻璃光管扫秒进度环
        {
            const float remainRatio = std::clamp(1.0f - subSecFrac, 0.012f, 0.999f);
            const float startRad = -1.5707963f; // 12 点钟方向
            const float sweepRad = remainRatio * 6.2831853f;
            const float endRad = startRad + sweepRad;

            // 4.1 精密微刻度环（位于能量环内侧，已点亮区间微亮，带来精密光学仪表饱足感）
            ComPtr<ID2D1SolidColorBrush> tickDimBrush, tickLitBrush;
            m_countdownDCRT->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.13f), &tickDimBrush);
            m_countdownDCRT->CreateSolidColorBrush(
                D2D1::ColorF(energyStart.r, energyStart.g, energyStart.b, 0.42f), &tickLitBrush);
            if (tickDimBrush && tickLitBrush) {
                constexpr int kTickCount = 36;
                for (int i = 0; i < kTickCount; ++i) {
                    const float frac = static_cast<float>(i) / static_cast<float>(kTickCount);
                    const float ang = startRad + frac * 6.2831853f;
                    const bool isMajor = (i % 9 == 0);
                    const bool isLit = (frac <= remainRatio);
                    const float rOut = ringR - 8.2f;
                    const float rIn = rOut - (isMajor ? 4.8f : 2.6f);
                    const float ca = std::cos(ang);
                    const float sa = std::sin(ang);
                    m_countdownDCRT->DrawLine(
                        D2D1::Point2F(cx + rIn * ca, cy + rIn * sa),
                        D2D1::Point2F(cx + rOut * ca, cy + rOut * sa),
                        isLit ? tickLitBrush.Get() : tickDimBrush.Get(),
                        isMajor ? 1.5f : 0.95f);
                }
            }

            // 4.2 嵌入式深沉轨道凹槽（立体凹槽暗底 + 柔和微光边）
            ComPtr<ID2D1SolidColorBrush> grooveDark, grooveRim;
            if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(D2D1::ColorF(0.01f, 0.02f, 0.05f, 0.46f), &grooveDark))) {
                m_countdownDCRT->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), ringR, ringR), grooveDark.Get(), 8.8f);
            }
            if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.085f), &grooveRim))) {
                m_countdownDCRT->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), ringR + 4.3f, ringR + 4.3f), grooveRim.Get(), 0.7f);
                m_countdownDCRT->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), ringR - 4.3f, ringR - 4.3f), grooveRim.Get(), 0.7f);
            }

            // 4.3 饱满三层渐层流光宽能量弧 (15.5px 柔焦辉光 + 7.6px 线性渐层主光管 + 2.2px 亮白高光芯)
            const D2D1_POINT_2F startPt = D2D1::Point2F(cx + ringR * std::cos(startRad), cy + ringR * std::sin(startRad));
            const D2D1_POINT_2F endPt = D2D1::Point2F(cx + ringR * std::cos(endRad), cy + ringR * std::sin(endRad));

            ComPtr<ID2D1Factory> rtFactory;
            m_countdownDCRT->GetFactory(&rtFactory);
            if (!rtFactory) rtFactory = m_d2dFactory;

            D2D1_STROKE_STYLE_PROPERTIES strokeProps = D2D1::StrokeStyleProperties(
                D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_LINE_JOIN_ROUND);
            ComPtr<ID2D1StrokeStyle> roundStroke;
            if (rtFactory) {
                rtFactory->CreateStrokeStyle(strokeProps, nullptr, 0, &roundStroke);
            }

            ComPtr<ID2D1PathGeometry> arcPath;
            if (rtFactory && SUCCEEDED(rtFactory->CreatePathGeometry(&arcPath))) {
                ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(arcPath->Open(&sink))) {
                    sink->BeginFigure(startPt, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink->AddArc(D2D1::ArcSegment(
                        endPt,
                        D2D1::SizeF(ringR, ringR),
                        0.0f,
                        D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        remainRatio > 0.5f ? D2D1_ARC_SIZE_LARGE : D2D1_ARC_SIZE_SMALL));
                    sink->EndFigure(D2D1_FIGURE_END_OPEN);
                    sink->Close();
                }

                // 宽柔焦能量氛围辉光
                ComPtr<ID2D1SolidColorBrush> outerGlowArc;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(energyMain.r, energyMain.g, energyMain.b, 0.24f), &outerGlowArc))) {
                    m_countdownDCRT->DrawGeometry(arcPath.Get(), outerGlowArc.Get(), 15.5f, roundStroke.Get());
                }

                // 饱满双色线性渐变主能量光管 (7.6px)
                D2D1_GRADIENT_STOP arcStops[3] = {
                    {0.00f, energyStart},
                    {0.52f, energyMain},
                    {1.00f, energyDeep}
                };
                ComPtr<ID2D1GradientStopCollection> arcCol;
                ComPtr<ID2D1LinearGradientBrush> arcGrad;
                if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(arcStops, 3, &arcCol)) &&
                    SUCCEEDED(m_countdownDCRT->CreateLinearGradientBrush(
                        D2D1::LinearGradientBrushProperties(
                            D2D1::Point2F(cx - ringR, cy - ringR),
                            D2D1::Point2F(cx + ringR, cy + ringR)),
                        arcCol.Get(),
                        &arcGrad))) {
                    m_countdownDCRT->DrawGeometry(arcPath.Get(), arcGrad.Get(), 7.6f, roundStroke.Get());
                }

                // 3D 玻璃管内芯镜面高光丝线 (2.1px)
                ComPtr<ID2D1SolidColorBrush> specCoreBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.42f), &specCoreBrush))) {
                    m_countdownDCRT->DrawGeometry(arcPath.Get(), specCoreBrush.Get(), 2.1f, roundStroke.Get());
                }
            }

            // 4.4 前锋三层星芒宝石光核（径向柔焦辉光 + 亮彩球 + 纯白焦点芯）
            D2D1_GRADIENT_STOP gemStops[3] = {
                {0.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.95f)},
                {0.42f, D2D1::ColorF(energyStart.r, energyStart.g, energyStart.b, 0.68f)},
                {1.00f, D2D1::ColorF(energyMain.r, energyMain.g, energyMain.b, 0.0f)}
            };
            ComPtr<ID2D1GradientStopCollection> gemCol;
            ComPtr<ID2D1RadialGradientBrush> gemAura;
            if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(gemStops, 3, &gemCol)) &&
                SUCCEEDED(m_countdownDCRT->CreateRadialGradientBrush(
                    D2D1::RadialGradientBrushProperties(endPt, D2D1::Point2F(0.0f, 0.0f), 11.5f, 11.5f),
                    gemCol.Get(),
                    &gemAura))) {
                m_countdownDCRT->FillEllipse(D2D1::Ellipse(endPt, 11.5f, 11.5f), gemAura.Get());
            }
            ComPtr<ID2D1SolidColorBrush> gemCore;
            if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.99f), &gemCore))) {
                m_countdownDCRT->FillEllipse(D2D1::Ellipse(endPt, 3.1f, 3.1f), gemCore.Get());
            }
        }

        // 5. 电影级焦段切换中心超大饱满数字 + 底部精密节拍进度珠
        {
            const wchar_t* numFontName = L"Segoe UI";
            {
                ComPtr<IDWriteFontCollection> sysFonts;
                UINT32 famIdx = 0;
                BOOL hasVarDisplay = FALSE;
                if (SUCCEEDED(m_dwriteFactory->GetSystemFontCollection(&sysFonts, FALSE)) && sysFonts &&
                    SUCCEEDED(sysFonts->FindFamilyName(L"Segoe UI Variable Display", &famIdx, &hasVarDisplay)) &&
                    hasVarDisplay) {
                    numFontName = L"Segoe UI Variable Display";
                }
            }
            ComPtr<IDWriteTextFormat> numFmt;
            if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
                    numFontName,
                    nullptr,
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    74.0f,
                    L"en-US",
                    &numFmt))) {
                numFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                numFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                numFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

                const D2D1_POINT_2F numCenter = D2D1::Point2F(cx, cy - 4.0f);
                const D2D1_RECT_F numRect = D2D1::RectF(cx - 58.0f, cy - 52.0f, cx + 58.0f, cy + 42.0f);

                // 5.1 上一秒数字轻盈退场残影（切拍前 180ms 轻微上浮收缩消隐）
                if (m_countdownPrevDigit > 0 && m_countdownPrevDigit != count && subSecMs < 185.0f) {
                    const float outT = std::clamp(subSecMs / 185.0f, 0.0f, 1.0f);
                    const float outEase = 1.0f - (1.0f - outT) * (1.0f - outT);
                    const float outScale = 1.0f - 0.28f * outEase;
                    const float outAlpha = 0.36f * (1.0f - outEase);
                    const std::wstring prevStr = std::to_wstring(m_countdownPrevDigit);
                    m_countdownDCRT->SetTransform(
                        D2D1::Matrix3x2F::Scale(outScale, outScale, numCenter) *
                        D2D1::Matrix3x2F::Translation(0.0f, -10.0f * outEase) *
                        orbXf);
                    ComPtr<ID2D1SolidColorBrush> prevBrush;
                    if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                            D2D1::ColorF(0.86f, 0.92f, 1.0f, outAlpha), &prevBrush))) {
                        m_countdownDCRT->DrawText(
                            prevStr.c_str(), static_cast<UINT32>(prevStr.size()),
                            numFmt.Get(), numRect, prevBrush.Get());
                    }
                }

                // 5.2 当前数字欠阻尼弹簧饱满绽放（柔和下沉微影 + 上白下微银立体渐变字身）
                const std::wstring numStr = std::to_wstring(count);
                m_countdownDCRT->SetTransform(
                    D2D1::Matrix3x2F::Scale(digitSpring, digitSpring, numCenter) * orbXf);

                ComPtr<ID2D1SolidColorBrush> numShadow;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(0.0f, 0.01f, 0.04f, 0.44f * digitAlpha), &numShadow))) {
                    const D2D1_RECT_F shRect = D2D1::RectF(
                        numRect.left, numRect.top + 3.0f, numRect.right, numRect.bottom + 3.0f);
                    m_countdownDCRT->DrawText(
                        numStr.c_str(), static_cast<UINT32>(numStr.size()),
                        numFmt.Get(), shRect, numShadow.Get());
                }

                D2D1_GRADIENT_STOP numStops[2] = {
                    {0.0f, D2D1::ColorF(1.00f, 1.00f, 1.00f, digitAlpha)},
                    {1.0f, isFinalBeat
                        ? D2D1::ColorF(1.00f, 0.93f, 0.78f, digitAlpha)
                        : D2D1::ColorF(0.84f, 0.90f, 0.99f, digitAlpha)}
                };
                ComPtr<ID2D1GradientStopCollection> numCol;
                ComPtr<ID2D1LinearGradientBrush> numGrad;
                if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(numStops, 2, &numCol)) &&
                    SUCCEEDED(m_countdownDCRT->CreateLinearGradientBrush(
                        D2D1::LinearGradientBrushProperties(
                            D2D1::Point2F(cx, cy - 38.0f),
                            D2D1::Point2F(cx, cy + 32.0f)),
                        numCol.Get(),
                        &numGrad))) {
                    m_countdownDCRT->DrawText(
                        numStr.c_str(), static_cast<UINT32>(numStr.size()),
                        numFmt.Get(), numRect, numGrad.Get());
                }

                m_countdownDCRT->SetTransform(orbXf);
            }

            // 5.3 底部弧内精密节拍能量珠（3 -> 2 -> 1 剩余拍可视化点亮，一眼感知倒计时总节奏）
            const int totalBeats = std::clamp(m_countdownInitialTotal, 1, 5);
            const int activeBeats = std::clamp(count, 1, totalBeats);
            const float dotGap = 10.5f;
            const float startDotX = cx - static_cast<float>(totalBeats - 1) * dotGap * 0.5f;
            const float dotY = cy + 42.0f;
            for (int i = 0; i < totalBeats; ++i) {
                const bool lit = (i < activeBeats);
                const bool isLead = (i == activeBeats - 1);
                const D2D1_POINT_2F pt = D2D1::Point2F(startDotX + static_cast<float>(i) * dotGap, dotY);
                if (lit) {
                    ComPtr<ID2D1SolidColorBrush> dotGlow, dotFill;
                    if (isLead && SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                            D2D1::ColorF(energyMain.r, energyMain.g, energyMain.b, 0.42f), &dotGlow))) {
                        m_countdownDCRT->FillEllipse(D2D1::Ellipse(pt, 5.4f, 5.4f), dotGlow.Get());
                    }
                    if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                            isLead ? energyStart : D2D1::ColorF(energyMain.r, energyMain.g, energyMain.b, 0.78f),
                            &dotFill))) {
                        m_countdownDCRT->FillEllipse(
                            D2D1::Ellipse(pt, isLead ? 2.8f : 2.3f, isLead ? 2.8f : 2.3f),
                            dotFill.Get());
                    }
                } else {
                    ComPtr<ID2D1SolidColorBrush> dotDim;
                    if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                            D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f), &dotDim))) {
                        m_countdownDCRT->FillEllipse(D2D1::Ellipse(pt, 2.0f, 2.0f), dotDim.Get());
                    }
                }
            }
        }

        // 恢复标准 DPI 坐标系绘制圆盘下方精致悬浮微晶胶囊（不侵占圆盘一丝视觉空间）
        m_countdownDCRT->SetTransform(baseScaleXf);

        // 6. 圆盘正下方一体化微晶玻璃提示胶囊 ([Space] 跳过  |  演播室特效提示)
        {
            const wchar_t* fontFamily = resolveIndicatorFontFamily(m_dwriteFactory.Get());
            ComPtr<IDWriteTextFormat> pillFmt;
            if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
                    fontFamily,
                    nullptr,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    11.8f,
                    tools3000::core::resolveInstalledUiLocaleNameW(),
                    &pillFmt))) {
                pillFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                pillFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                pillFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                tools3000::core::applyUiReadingDirection(pillFmt.Get());

                const auto measureStr = [&](const std::wstring& s) -> float {
                    if (s.empty()) return 0.0f;
                    ComPtr<IDWriteTextLayout> lo;
                    if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                            s.c_str(), static_cast<UINT32>(s.size()), pillFmt.Get(), 560.0f, 26.0f, &lo)) && lo) {
                        DWRITE_TEXT_METRICS tm{};
                        if (SUCCEEDED(lo->GetMetrics(&tm))) {
                            return std::ceil(tm.widthIncludingTrailingWhitespace);
                        }
                    }
                    return static_cast<float>(s.size()) * 9.5f;
                };

                const std::wstring keyLabel = L"Space";
                const std::wstring skipWord = tools3000::core::trWCstrFor(isZh, L"跳过", L"Skip");
                const float keyW = std::max(44.0f, measureStr(keyLabel) + 12.0f);
                const float skipW = measureStr(skipWord);
                const float tipW = hasEffectTip ? measureStr(effectTip) : 0.0f;
                const float dividerExtra = hasEffectTip ? (16.0f + tipW) : 0.0f;

                const float pillH = 28.0f;
                const float pillR = pillH * 0.5f;
                const float rawPillW = 10.0f + keyW + 6.0f + skipW + dividerExtra + 12.0f;
                const float pillW = std::clamp(rawPillW, 108.0f, (std::max)(108.0f, logicalW - 14.0f));
                const float pillLeft = cx - pillW * 0.5f;
                const float pillRight = cx + pillW * 0.5f;
                const float pillTop = cy + discR + 13.0f;
                const float pillBottom = pillTop + pillH;

                const auto pillTheme = FloatingGlassBar::resolveThemePalette();
                const bool pillDark = pillTheme.isDark;

                // 轻柔悬浮投影
                ComPtr<ID2D1SolidColorBrush> shBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(0.0f, 0.0f, 0.0f, pillDark ? 0.24f : 0.12f), &shBrush))) {
                    m_countdownDCRT->FillRoundedRectangle(
                        D2D1::RoundedRect(
                            D2D1::RectF(pillLeft - 1.0f, pillTop + 2.0f, pillRight + 1.0f, pillBottom + 4.0f),
                            pillR + 1.0f, pillR + 1.0f),
                        shBrush.Get());
                }

                // 明暗自适应微晶玻璃胶囊底（跟随系统雪瓷磨砂 / 黑曜石）
                D2D1_GRADIENT_STOP capStops[2] = {
                    {0.0f, pillDark ? D2D1::ColorF(0.12f, 0.14f, 0.20f, 0.92f)
                                    : D2D1::ColorF(1.00f, 1.00f, 1.00f, 0.96f)},
                    {1.0f, pillDark ? D2D1::ColorF(0.07f, 0.09f, 0.14f, 0.95f)
                                    : D2D1::ColorF(0.96f, 0.97f, 0.99f, 0.95f)}
                };
                ComPtr<ID2D1GradientStopCollection> capCol;
                ComPtr<ID2D1LinearGradientBrush> capBg;
                const D2D1_ROUNDED_RECT capRc = D2D1::RoundedRect(
                    D2D1::RectF(pillLeft, pillTop, pillRight, pillBottom), pillR, pillR);
                if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(capStops, 2, &capCol)) &&
                    SUCCEEDED(m_countdownDCRT->CreateLinearGradientBrush(
                        D2D1::LinearGradientBrushProperties(
                            D2D1::Point2F(cx, pillTop), D2D1::Point2F(cx, pillBottom)),
                        capCol.Get(), &capBg))) {
                    m_countdownDCRT->FillRoundedRectangle(capRc, capBg.Get());
                }

                // 顶亮底柔微晶边框
                ComPtr<ID2D1SolidColorBrush> capRim;
                const D2D1_COLOR_F rimCol = pillDark
                    ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)
                    : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.12f);
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(rimCol, &capRim))) {
                    m_countdownDCRT->DrawRoundedRectangle(
                        D2D1::RoundedRect(D2D1::RectF(pillLeft + 0.5f, pillTop + 0.5f, pillRight - 0.5f, pillBottom - 0.5f), pillR - 0.5f, pillR - 0.5f),
                        capRim.Get(), 0.9f);
                }

                // 左侧立体按键微帽 [Space]
                const float keyX = pillLeft + 8.0f, keyTop = pillTop + 4.5f, keyBot = pillBottom - 4.5f;
                const D2D1_ROUNDED_RECT keyCapRc = D2D1::RoundedRect(D2D1::RectF(keyX, keyTop, keyX + keyW, keyBot), 5.5f, 5.5f);
                ComPtr<ID2D1SolidColorBrush> keyCapBg, keyCapBorder, keyCapTxt;
                const D2D1_COLOR_F kcBg = pillDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.12f) : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.06f);
                const D2D1_COLOR_F kcBr = pillDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.20f) : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.12f);
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(kcBg, &keyCapBg))) m_countdownDCRT->FillRoundedRectangle(keyCapRc, keyCapBg.Get());
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(kcBr, &keyCapBorder))) m_countdownDCRT->DrawRoundedRectangle(keyCapRc, keyCapBorder.Get(), 0.8f);
                pillFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(pillTheme.textPrimary, &keyCapTxt))) {
                    m_countdownDCRT->DrawText(
                        keyLabel.c_str(), static_cast<UINT32>(keyLabel.size()),
                        pillFmt.Get(), keyCapRc.rect, keyCapTxt.Get());
                }

                // 紧随键帽的「跳过 / Skip」动作标签
                pillFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                const float skipX = keyX + keyW + 6.0f;
                ComPtr<ID2D1SolidColorBrush> skipTxtBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(pillTheme.textSecondary, &skipTxtBrush))) {
                    m_countdownDCRT->DrawText(
                        skipWord.c_str(), static_cast<UINT32>(skipWord.size()),
                        pillFmt.Get(),
                        D2D1::RectF(skipX, pillTop, skipX + skipW + 4.0f, pillBottom),
                        skipTxtBrush.Get());
                }

                // 若有演播室自动运镜提示，柔和竖线分隔并优雅承接
                if (hasEffectTip) {
                    const float sepX = skipX + skipW + 8.0f;
                    ComPtr<ID2D1SolidColorBrush> sepBrush, tipTxtBrush;
                    if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(pillTheme.divider, &sepBrush))) {
                        m_countdownDCRT->DrawLine(
                            D2D1::Point2F(sepX, pillTop + 7.0f),
                            D2D1::Point2F(sepX, pillBottom - 7.0f),
                            sepBrush.Get(), 1.0f);
                    }
                    if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(pillTheme.textMuted, &tipTxtBrush))) {
                        m_countdownDCRT->DrawText(
                            effectTip.c_str(), static_cast<UINT32>(effectTip.size()),
                            pillFmt.Get(),
                            D2D1::RectF(sepX + 8.0f, pillTop, pillRight - 10.0f, pillBottom),
                            tipTxtBrush.Get(),
                            D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }
            }
        }

        const HRESULT endHr = m_countdownDCRT->EndDraw();
        if (FAILED(endHr)) {
            m_countdownDCRT.Reset();
        } else {
            const auto* pixels = static_cast<const std::uint8_t*>(pvBits);
            const int midX = std::clamp(static_cast<int>(std::lround(cx * scale)), 0, physW - 1);
            const int midY = std::clamp(static_cast<int>(std::lround(cy * scale)), 0, physH - 1);
            const std::size_t midOffset =
                (static_cast<std::size_t>(midY) * static_cast<std::size_t>(physW) +
                 static_cast<std::size_t>(midX)) * 4u;
            m_lastCountdownCenterAlpha.store(pixels[midOffset + 3u]);

            POINT ptDst{winRc.left, winRc.top};
            SIZE sizeWnd{physW, physH};
            POINT ptSrc{0, 0};
            BLENDFUNCTION blend{};
            blend.BlendOp = AC_SRC_OVER;
            blend.BlendFlags = 0;
            blend.SourceConstantAlpha = 255;
            blend.AlphaFormat = AC_SRC_ALPHA;
            if (UpdateLayeredWindow(m_countdownHwnd, screenDC, &ptDst, &sizeWnd, memDC, &ptSrc, 0, &blend, ULW_ALPHA)) {
                m_countdownPresentedFrames.fetch_add(1);
            }
        }
    }

    SelectObject(memDC, oldBmp);
    DeleteObject(dib);
    DeleteDC(memDC);
    ReleaseDC(nullptr, screenDC);
}

RECT RecordingIndicator::computeTargetCountdownRect(float& outDpiScale) const {
    POINT anchor{};
    if (m_hasRecordingRegion &&
        m_recordingRegion.right > m_recordingRegion.left &&
        m_recordingRegion.bottom > m_recordingRegion.top) {
        anchor.x = (m_recordingRegion.left + m_recordingRegion.right) / 2;
        anchor.y = (m_recordingRegion.top + m_recordingRegion.bottom) / 2;
    } else {
        GetCursorPos(&anchor);
    }

    const HMONITOR mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    outDpiScale = (std::max)(1.0f, indicatorDpiScale(mon));

    MONITORINFO mi{sizeof(mi)};
    if (!GetMonitorInfoW(mon, &mi)) {
        mi.rcMonitor = {0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
        mi.rcWork = mi.rcMonitor;
    }

    if (!m_hasRecordingRegion ||
        m_recordingRegion.right <= m_recordingRegion.left ||
        m_recordingRegion.bottom <= m_recordingRegion.top) {
        anchor.x = (mi.rcMonitor.left + mi.rcMonitor.right) / 2;
        anchor.y = (mi.rcMonitor.top + mi.rcMonitor.bottom) / 2;
    }

    const bool hasEffectTip = !resolveCountdownEffectTip(isChineseLanguagePreferred()).empty();
    const int winW = scaledIndicatorMetric(hasEffectTip ? 360 : 264, outDpiScale);
    const int winH = scaledIndicatorMetric(hasEffectTip ? 260 : 264, outDpiScale);
    int x = anchor.x - winW / 2;
    int y = anchor.y - winH / 2;

    const int maxX = (std::max)(static_cast<int>(mi.rcMonitor.left), static_cast<int>(mi.rcMonitor.right) - winW);
    const int maxY = (std::max)(static_cast<int>(mi.rcMonitor.top), static_cast<int>(mi.rcMonitor.bottom) - winH);
    x = std::clamp(x, static_cast<int>(mi.rcMonitor.left), maxX);
    y = std::clamp(y, static_cast<int>(mi.rcMonitor.top), maxY);

    return RECT{x, y, x + winW, y + winH};
}

bool RecordingIndicator::createCountdownWindow(HINSTANCE hInstance) {
    if (m_countdownHwnd) return true;

    if (!s_countdownClassRegistered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = countdownWndProc;
        wc.hInstance = hInstance;
        wc.lpszClassName = COUNTDOWN_CLASS;
        RegisterClassExW(&wc);
        s_countdownClassRegistered = true;
    }

    float cdScale = m_dpiScale;
    const RECT targetRc = computeTargetCountdownRect(cdScale);
    const int winW = targetRc.right - targetRc.left;
    const int winH = targetRc.bottom - targetRc.top;

    m_countdownHwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        COUNTDOWN_CLASS, L"",
        WS_POPUP,
        targetRc.left, targetRc.top, winW, winH,
        nullptr, nullptr, hInstance, nullptr
    );

    if (!m_countdownHwnd) return false;
    SetPropW(m_countdownHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    tools3000::core::WinUtils::applyTaskbarSafeOverlayStyle(m_countdownHwnd);
    // 注意：UpdateLayeredWindow (ULW_ALPHA) 每像素分层窗口严禁设置 WDA_EXCLUDEFROMCAPTURE，
    // 否则 Windows 11 DWM 会直接丢弃分层位图导致中央倒计时圆盘完全隐身。
    // 倒计时期间 ScreenRecorder 尚未开启抓屏（归零销毁并等待 65ms DWM 消隐后才抓第 0 帧），天然不会被录进视频。
    tools3000::core::WinUtils::allowWindowCapture(m_countdownHwnd);

    const ULONGLONG now64 = GetTickCount64();
    m_countdownStartTick = now64;
    m_countdownDigitTick = now64;
    m_countdownLastDigit = (std::max)(1, ScreenRecorder::instance().stats().countdownRemaining);
    m_countdownPrevDigit = 0;

    // 先通过 UpdateLayeredWindow 提交首帧非透明预乘位图，再置顶显示，杜绝空帧与首帧隐身
    renderCountdownLayered();
    SetWindowPos(m_countdownHwnd, HWND_TOPMOST, targetRc.left, targetRc.top, winW, winH,
                 SWP_SHOWWINDOW | SWP_NOACTIVATE);
    return true;
}

void RecordingIndicator::destroyCountdownWindow() {
    if (m_countdownHwnd) {
        ShowWindow(m_countdownHwnd, SW_HIDE);
        DestroyWindow(m_countdownHwnd);
        m_countdownHwnd = nullptr;
    }
    m_countdownDCRT.Reset();
    m_countdownLastDigit = 0;
    m_countdownPrevDigit = 0;
}

void RecordingIndicator::updateCountdownWindow() {
    if (m_countingDown) {
        if (!m_countdownHwnd && m_hInstance) {
            createCountdownWindow(m_hInstance);
            return;
        }
        if (m_countdownHwnd) {
            float cdScale = m_dpiScale;
            const RECT targetRc = computeTargetCountdownRect(cdScale);
            RECT curRc{};
            const bool needMoveResize = !GetWindowRect(m_countdownHwnd, &curRc) ||
                std::abs(curRc.left - targetRc.left) > 1 ||
                std::abs(curRc.top - targetRc.top) > 1 ||
                std::abs((curRc.right - curRc.left) - (targetRc.right - targetRc.left)) > 1 ||
                std::abs((curRc.bottom - curRc.top) - (targetRc.bottom - targetRc.top)) > 1;
            if (needMoveResize) {
                SetWindowPos(m_countdownHwnd, HWND_TOPMOST,
                             targetRc.left, targetRc.top,
                             targetRc.right - targetRc.left,
                             targetRc.bottom - targetRc.top,
                             SWP_SHOWWINDOW | SWP_NOACTIVATE);
            } else {
                SetWindowPos(m_countdownHwnd, HWND_TOPMOST, 0, 0, 0, 0,
                             SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE);
            }
            renderCountdownLayered();
        }
    } else {
        if (m_countdownHwnd) {
            destroyCountdownWindow();
        }
    }
}

}  // namespace tools3000::capture
