// ─────────────────────────────────────────────────────────────────────────────
// RecordingIndicator.cpp — 录制状态指示器实现
//
// 外观:
//   +--------------------------------------------------+
//   | [REC]  00:03:45  3840x2160  1800 fps   [||] [#]  |
//   +--------------------------------------------------+
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureBindings.h"
#include "core/utils/SharedGpuContext.h"
#include "capture/recorder/RecordingIndicator.h"
#include "capture/recorder/RecordingIndicatorMetrics.h"
#include "capture/core/PinGifDecoder.h"
#include "capture/recorder/RecordingEnvironmentGuard.h"
#include "core/i18n/UiI18n.h"
#include "capture/core/CaptureHudPalette.h"
#include "capture/core/CaptureVectorIcons.h"
#include "capture/core/FloatingGlassBar.h"
#include "capture/recorder/ScreenRecorder.h"
#include "capture/core/ShortcutHintOverlay.h"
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
#include <cstring>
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
static constexpr float INDICATOR_BTN_RADIUS = 7.5f;

namespace {
bool isCursorInsideRect(HWND hwnd, const RECT& targetRc) noexcept {
    if (!hwnd || !IsWindow(hwnd) || !IsWindowVisible(hwnd)) {
        return false;
    }
    if (targetRc.right <= targetRc.left || targetRc.bottom <= targetRc.top) {
        return false;
    }
    POINT cursor{};
    return GetCursorPos(&cursor) && PtInRect(&targetRc, cursor) != FALSE;
}

std::vector<ShortcutAvoidObstacle> buildRecordingHintObstacles(
    HWND countdownHwnd,
    HWND indicatorHwnd,
    const RECT& panelScreenRect,
    bool countingDown,
    bool hasRecordingRegion,
    const RECT& recordingRegion) {
    std::vector<ShortcutAvoidObstacle> obstacles;
    if (countdownHwnd && IsWindow(countdownHwnd) && IsWindowVisible(countdownHwnd)) {
        RECT cdRect{};
        if (GetWindowRect(countdownHwnd, &cdRect) && cdRect.right > cdRect.left && cdRect.bottom > cdRect.top) {
            obstacles.push_back(ShortcutAvoidObstacle{cdRect, ShortcutAvoidPriority::Hard});
        }
    }
    if (indicatorHwnd && IsWindow(indicatorHwnd) && IsWindowVisible(indicatorHwnd)) {
        RECT barRect = panelScreenRect;
        if (barRect.right <= barRect.left || barRect.bottom <= barRect.top) {
            GetWindowRect(indicatorHwnd, &barRect);
        }
        if (barRect.right > barRect.left && barRect.bottom > barRect.top) {
            obstacles.push_back(ShortcutAvoidObstacle{barRect, ShortcutAvoidPriority::Hard});
        }
    }
    if (!countingDown && hasRecordingRegion &&
        recordingRegion.right > recordingRegion.left &&
        recordingRegion.bottom > recordingRegion.top) {
        obstacles.push_back(ShortcutAvoidObstacle{recordingRegion, ShortcutAvoidPriority::Soft});
    }
    return obstacles;
}
} // namespace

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

RECT RecordingIndicator::currentPanelScreenRect() const noexcept {
    if (m_panelScreenRect.right > m_panelScreenRect.left &&
        m_panelScreenRect.bottom > m_panelScreenRect.top) {
        return m_panelScreenRect;
    }
    if (!m_hwnd || !IsWindow(m_hwnd)) {
        return {};
    }
    RECT winRc{};
    if (!GetWindowRect(m_hwnd, &winRc)) {
        return {};
    }
    const int padX = scaledIndicatorMetric(kShadowPadXLogical, m_dpiScale);
    const int padTop = scaledIndicatorMetric(kShadowPadTopLogical, m_dpiScale);
    const int padBot = scaledIndicatorMetric(kShadowPadBottomLogical, m_dpiScale);
    RECT panel{
        winRc.left + padX,
        winRc.top + padTop,
        winRc.right - padX,
        winRc.bottom - padBot
    };
    if (panel.right <= panel.left || panel.bottom <= panel.top) {
        return winRc;
    }
    return panel;
}

POINT RecordingIndicator::clientPhysicalToLogicalPanel(POINT physPt) const noexcept {
    const float safeScale = (m_dpiScale > 0.0f) ? m_dpiScale : 1.0f;
    return POINT{
        static_cast<LONG>(std::floor(static_cast<float>(physPt.x) / safeScale - static_cast<float>(kShadowPadXLogical))),
        static_cast<LONG>(std::floor(static_cast<float>(physPt.y) / safeScale - static_cast<float>(kShadowPadTopLogical)))
    };
}

void RecordingIndicator::positionPanelWindow(
    int panelScreenX,
    int panelScreenY,
    int logicalW,
    bool showWindow,
    bool updateTopmost) {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    const int panelPhysW = scaledIndicatorMetric(logicalW, m_dpiScale);
    const int panelPhysH = scaledIndicatorMetric(INDICATOR_HEIGHT, m_dpiScale);
    const int padX = scaledIndicatorMetric(kShadowPadXLogical, m_dpiScale);
    const int padTop = scaledIndicatorMetric(kShadowPadTopLogical, m_dpiScale);
    const int padBot = scaledIndicatorMetric(kShadowPadBottomLogical, m_dpiScale);
    const int winX = panelScreenX - padX;
    const int winY = panelScreenY - padTop;
    const int winW = panelPhysW + padX * 2;
    const int winH = panelPhysH + padTop + padBot;
    m_panelScreenRect = RECT{panelScreenX, panelScreenY, panelScreenX + panelPhysW, panelScreenY + panelPhysH};
    UINT flags = SWP_NOACTIVATE;
    if (!updateTopmost) flags |= SWP_NOZORDER;
    if (showWindow) flags |= SWP_SHOWWINDOW;
    SetWindowPos(m_hwnd, updateTopmost ? HWND_TOPMOST : nullptr, winX, winY, winW, winH, flags);
}

void RecordingIndicator::ensureWindowLogicalWidth(int desiredLogicalWidth) {
    const int clampedLogicalW = std::max(INDICATOR_MIN_WIDTH, desiredLogicalWidth);
    const RECT curPanel = currentPanelScreenRect();
    const bool pointerHovering =
        m_hoverShortcuts || m_hoverPause || m_hoverStop || m_hoverSnapshot ||
        m_hoverSendToBack || m_hoverSysAudio || m_hoverMic ||
        m_hoverPinGif || m_hoverOpenFolder || m_hoverCopyFile || m_hoverClose ||
        isCursorInsideRect(m_hwnd, curPanel);
    const bool hasPressed = (m_pressedButton != IndicatorButton::None);
    if (!shouldAllowRecordingBarResize(
            m_isDragging,
            pointerHovering,
            hasPressed,
            m_logicalWidth,
            clampedLogicalW)) {
        return;
    }
    m_logicalWidth = clampedLogicalW;
    if (!m_hwnd || !IsWindow(m_hwnd)) return;

    const int panelPhysW = scaledIndicatorMetric(m_logicalWidth, m_dpiScale);
    int nextPanelX = curPanel.left;
    const int nextPanelY = curPanel.top;
    if (shouldRecenterRecordingBarOnResize(m_isDragging, pointerHovering, hasPressed) &&
        curPanel.right > curPanel.left) {
        const int centerX = (curPanel.left + curPanel.right) / 2;
        int newX = centerX - panelPhysW / 2;
        HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{sizeof(mi)};
        if (GetMonitorInfoW(mon, &mi)) {
            newX = std::clamp(newX, static_cast<int>(mi.rcWork.left),
                              static_cast<int>(std::max<LONG>(mi.rcWork.left, mi.rcWork.right - panelPhysW)));
        }
        nextPanelX = newX;
    }
    positionPanelWindow(nextPanelX, nextPanelY, m_logicalWidth, /*showWindow=*/false, /*updateTopmost=*/false);
    ShortcutHintOverlay::instance().updateAvoidance(buildRecordingHintObstacles(
        m_countdownHwnd, m_hwnd, currentPanelScreenRect(), m_countingDown, m_hasRecordingRegion, m_recordingRegion));
}

bool RecordingIndicator::initialize(HINSTANCE hInstance) {
    // 与截图覆盖层一样按需创建，避免隐藏的 layered D2D 窗口参与桌面合成。
    m_hInstance = hInstance;
    return m_hInstance != nullptr;
}

void RecordingIndicator::setPaused(bool paused) {
    m_paused = paused;
    if (m_borderHwnd) InvalidateRect(m_borderHwnd, nullptr, FALSE);
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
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
        const RECT barRect = currentPanelScreenRect();
        if (barRect.right > barRect.left && barRect.bottom > barRect.top) {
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

    positionPanelWindow(x, y, m_logicalWidth, /*showWindow=*/false, /*updateTopmost=*/true);
    const bool hideFromRec = tools3000::core::ConfigManager::instance().get<bool>(
        "/recording/hideIndicatorInCapture", true);
    tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_hwnd, hideFromRec);
    m_blinkTick = GetTickCount();
    render();
    ShowWindow(m_hwnd, SW_SHOWNOACTIVATE);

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
        updateCountdownWindow();
    } else {
        destroyCountdownWindow();
    }

    ShortcutHintOverlay::instance().updateAvoidance(buildRecordingHintObstacles(
        m_countdownHwnd, m_hwnd, currentPanelScreenRect(), m_countingDown, m_hasRecordingRegion, m_recordingRegion));

    m_highFreqCountdownTimer = m_countingDown;
    SetTimer(m_hwnd, RENDER_TIMER_ID, m_countingDown ? 16 : 100, nullptr);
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
    m_panelScreenRect = {};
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

    RECT curRect = currentPanelScreenRect();
    int x = 0;
    int y = 0;
    if (IsWindowVisible(m_hwnd) && curRect.right > curRect.left) {
        const int centerX = (curRect.left + curRect.right) / 2;
        x = std::clamp(centerX - width / 2,
                       static_cast<int>(monitorInfo.rcWork.left),
                       static_cast<int>(std::max<LONG>(monitorInfo.rcWork.left, monitorInfo.rcWork.right - width)));
        y = curRect.top;
    } else {
        x = monitorInfo.rcWork.left + ((monitorInfo.rcWork.right - monitorInfo.rcWork.left) - width) / 2;
        y = monitorInfo.rcWork.top + scaledIndicatorMetric(16, m_dpiScale);
    }

    const bool alreadyVis = (IsWindowVisible(m_hwnd) != FALSE);
    positionPanelWindow(x, y, m_logicalWidth, /*showWindow=*/alreadyVis, /*updateTopmost=*/true);
    m_blinkTick = GetTickCount();
    SetTimer(m_hwnd, RENDER_TIMER_ID, 80, nullptr);
    render();
    if (!alreadyVis) ShowWindow(m_hwnd, SW_SHOWNOACTIVATE);
}

void RecordingIndicator::reloadTheme() {
    if (m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd)) {
        render();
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

    RECT curRect = currentPanelScreenRect();
    int x = 0;
    int y = 0;
    if (IsWindowVisible(m_hwnd) && curRect.right > curRect.left) {
        x = std::clamp<LONG>((curRect.left+curRect.right-width)/2,monitorInfo.rcWork.left,
            (std::max)(monitorInfo.rcWork.left,monitorInfo.rcWork.right-width));
        y = std::clamp<LONG>(curRect.top,monitorInfo.rcWork.top,
            (std::max)(monitorInfo.rcWork.top,monitorInfo.rcWork.bottom-height));
    } else {
        x = monitorInfo.rcWork.left +
            ((monitorInfo.rcWork.right - monitorInfo.rcWork.left) - width) / 2;
        y = monitorInfo.rcWork.top + scaledIndicatorMetric(16, m_dpiScale);
    }

    const bool alreadyVis = (IsWindowVisible(m_hwnd) != FALSE);
    positionPanelWindow(x, y, completedW, /*showWindow=*/alreadyVis, /*updateTopmost=*/true);
    tools3000::core::WinUtils::allowWindowCapture(m_hwnd);

    SetTimer(m_hwnd, RENDER_TIMER_ID, 100, nullptr);
    render();
    if (!alreadyVis) ShowWindow(m_hwnd, SW_SHOWNOACTIVATE);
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

    const int initPhysW = scaledIndicatorMetric(m_logicalWidth + kShadowPadXLogical * 2, m_dpiScale);
    const int initPhysH = scaledIndicatorMetric(INDICATOR_HEIGHT + kShadowPadTopLogical + kShadowPadBottomLogical, m_dpiScale);
    m_hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        INDICATOR_CLASS, L"",
        WS_POPUP,
        0, 0, initPhysW, initPhysH,
        nullptr, nullptr, hInstance, this
    );

    if (!m_hwnd) return false;

    SetWindowLongPtrW(m_hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    SetPropW(m_hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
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

bool RecordingIndicator::ensureLayeredSurface(int physW, int physH) noexcept {
    return ensureLayeredDibHandles(
        physW, physH, m_layeredDc, m_layeredDib, m_layeredOldBmp, m_layeredBits, m_layeredW, m_layeredH);
}

void RecordingIndicator::releaseLayeredSurface() noexcept {
    releaseLayeredDibHandles(
        m_layeredDc, m_layeredDib, m_layeredOldBmp, m_layeredBits, m_layeredW, m_layeredH);
}

bool RecordingIndicator::createRenderResources() {
    HRESULT hr = S_OK;

    if (!m_d2dFactory) {
        hr = tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.ReleaseAndGetAddressOf());
        if (FAILED(hr)) return false;
    }

    if (!ensureDWriteReady()) return false;

    m_dwriteFactory->CreateTextFormat(L"Segoe UI Symbol", nullptr,
                                       DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL,
                                       DWRITE_FONT_STRETCH_NORMAL, 16.0f,
                                       tools3000::core::resolveInstalledUiLocaleNameW(),
                                       m_btnTextFormat.GetAddressOf());

    auto rtProps = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f,
        D2D1_RENDER_TARGET_USAGE_NONE,
        D2D1_FEATURE_LEVEL_DEFAULT
    );

    hr = m_d2dFactory->CreateDCRenderTarget(&rtProps, m_renderTarget.GetAddressOf());
    if (FAILED(hr)) return false;

    m_renderTarget->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    // 预乘透明表面强制使用灰度抗锯齿，杜绝 ClearType 写 0-alpha 破洞
    m_renderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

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
    m_backdropCache.reset();
    releaseLayeredSurface();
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
    m_countdownDigitTypography.Reset();
    m_countdownDigitFormat.Reset();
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

    if (!m_hwnd || !IsWindow(m_hwnd)) return;

    const int panelPhysW = scaledIndicatorMetric(m_logicalWidth, m_dpiScale);
    const int panelPhysH = scaledIndicatorMetric(INDICATOR_HEIGHT, m_dpiScale);
    const int padXPhys = scaledIndicatorMetric(kShadowPadXLogical, m_dpiScale);
    const int padTopPhys = scaledIndicatorMetric(kShadowPadTopLogical, m_dpiScale);
    const int padBotPhys = scaledIndicatorMetric(kShadowPadBottomLogical, m_dpiScale);
    const int physW = panelPhysW + padXPhys * 2;
    const int physH = panelPhysH + padTopPhys + padBotPhys;
    if (!ensureLayeredSurface(physW, physH)) return;

    const RECT bindRc{0, 0, physW, physH};
    if (FAILED(m_renderTarget->BindDC(m_layeredDc, &bindRc))) {
        releaseRenderResources();
        createRenderResources();
        return;
    }

    const RECT panelScr = currentPanelScreenRect();
    const bool winVis = (IsWindowVisible(m_hwnd) != FALSE);
    (void)m_backdropCache.ensureForScreenRect(m_renderTarget.Get(), panelScr, winVis, nullptr, m_isDragging);

    m_renderTarget->BeginDraw();
    m_renderTarget->SetTransform(D2D1::Matrix3x2F::Identity());
    m_renderTarget->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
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

    const float padX = static_cast<float>(kShadowPadXLogical);
    const float padTop = static_cast<float>(kShadowPadTopLogical);
    const auto size = D2D1::SizeF(static_cast<float>(m_logicalWidth),
                                  static_cast<float>(INDICATOR_HEIGHT));
    const D2D1_RECT_F panelRect = D2D1::RectF(padX, padTop, padX + size.width, padTop + size.height);

    // 与 F1 截图工具栏同源的预乘透明双层光学扩散柔和投影 + 真毛玻璃折射底板
    {
        const auto backdropCtx = m_backdropCache.makeContext(
            m_d2dFactory.Get(), D2D1::Point2F(padX, padTop), size);
        const FloatingGlassBar::ScopedGlassBackdrop backdropScope(
            backdropCtx.blurredBitmap ? &backdropCtx : nullptr);
        FloatingGlassBar::drawGlassPanel(
            m_renderTarget.Get(), panelRect,
            static_cast<float>(INDICATOR_CORNER_RADIUS), isDark, 1.0f);
    }

    // 将后续内部控件坐标原点平移至逻辑面板左上角，保持全部按钮与文字 1:1 零误差对齐
    m_renderTarget->SetTransform(
        D2D1::Matrix3x2F::Translation(padX, padTop) * D2D1::Matrix3x2F::Scale(m_dpiScale, m_dpiScale));
    ComPtr<ID2D1SolidColorBrush> iconDefBrush, iconHovBrush, iconActBrush;
    m_renderTarget->CreateSolidColorBrush(pal.iconDefault, iconDefBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.iconHover, iconHovBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, iconActBrush.GetAddressOf());
    auto pickIconBrush = [&](bool hov, bool act = false) -> ID2D1Brush* {
        if (act && iconActBrush) return iconActBrush.Get();
        if (hov && iconHovBrush) return iconHovBrush.Get();
        return iconDefBrush ? iconDefBrush.Get() : m_textBrush.Get();
    };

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
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionPinWindow, pgIconRc, pickIconBrush(m_hoverPinGif, true), 1.0f);
        }

        // 按钮1: 打开所在文件夹
        D2D1_RECT_F ofRc = D2D1::RectF(static_cast<float>(m_openFolderBtn.left), static_cast<float>(m_openFolderBtn.top),
                                       static_cast<float>(m_openFolderBtn.right), static_cast<float>(m_openFolderBtn.bottom));
        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), ofRc, INDICATOR_BTN_RADIUS,
            m_hoverOpenFolder || m_pressedButton == IndicatorButton::OpenFolder,
            m_pressedButton == IndicatorButton::OpenFolder, false, false, 1.0f, isDark);
        D2D1_RECT_F ofIconRc = D2D1::RectF(ofRc.left + 4, ofRc.top + 4, ofRc.right - 4, ofRc.bottom - 4);
        CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionOpenFolder, ofIconRc, pickIconBrush(m_hoverOpenFolder), 1.0f);

        // 按钮2: 复制文件到剪贴板
        D2D1_RECT_F cfRc = D2D1::RectF(static_cast<float>(m_copyFileBtn.left), static_cast<float>(m_copyFileBtn.top),
                                       static_cast<float>(m_copyFileBtn.right), static_cast<float>(m_copyFileBtn.bottom));
        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), cfRc, INDICATOR_BTN_RADIUS,
            m_hoverCopyFile || m_pressedButton == IndicatorButton::CopyFile,
            m_pressedButton == IndicatorButton::CopyFile, false, false, 1.0f, isDark);
        D2D1_RECT_F cfIconRc = D2D1::RectF(cfRc.left + 4, cfRc.top + 4, cfRc.right - 4, cfRc.bottom - 4);
        CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionCopy, cfIconRc, pickIconBrush(m_hoverCopyFile), 1.0f);

        // 按钮3: 关闭浮岛卡片
        D2D1_RECT_F clRc = D2D1::RectF(static_cast<float>(m_closeBtn.left), static_cast<float>(m_closeBtn.top),
                                       static_cast<float>(m_closeBtn.right), static_cast<float>(m_closeBtn.bottom));
        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), clRc, INDICATOR_BTN_RADIUS,
            m_hoverClose || m_pressedButton == IndicatorButton::Close,
            m_pressedButton == IndicatorButton::Close, false, false, 1.0f, isDark);
        D2D1_RECT_F clIconRc = D2D1::RectF(clRc.left + 5, clRc.top + 5, clRc.right - 5, clRc.bottom - 5);
        CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionCancel, clIconRc, pickIconBrush(m_hoverClose), 1.0f);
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
                iconRect, pickIconBrush(hovered), 1.0f);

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
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), CaptureIconId::ActionSnapshot, snapIconRc, pickIconBrush(m_hoverSnapshot), 1.0f);
        }

        // 倒计时只能取消，开始写帧后才显示暂停按钮。
        if (!m_countingDown) {
            auto keyRc = D2D1::RectF(float(m_shortcutsBtn.left),float(m_shortcutsBtn.top),
                float(m_shortcutsBtn.right),float(m_shortcutsBtn.bottom));
            FloatingGlassBar::drawButtonPill(m_renderTarget.Get(),keyRc,INDICATOR_BTN_RADIUS,
                m_hoverShortcuts,m_pressedButton==IndicatorButton::Shortcuts,false,false,1.f,isDark);
            for (int i=-1;i<=1;++i)
                m_renderTarget->FillEllipse(D2D1::Ellipse({keyRc.left+14.f+i*5.f,keyRc.top+14.f},1.4f,1.4f),pickIconBrush(m_hoverShortcuts));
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
                pIconRc, pickIconBrush(m_hoverPause, m_paused), 1.0f);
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

    m_renderTarget->SetTransform(D2D1::Matrix3x2F::Identity());
    const HRESULT hrEnd = m_renderTarget->EndDraw();
    if (hrEnd == D2DERR_RECREATE_TARGET) {
        releaseRenderResources();
        createRenderResources();
        return;
    }
    if (SUCCEEDED(hrEnd) && m_hwnd && IsWindow(m_hwnd) && m_layeredDc) {
        RECT winRc{};
        if (GetWindowRect(m_hwnd, &winRc)) {
            HDC screenDc = GetDC(nullptr);
            if (screenDc) {
                POINT ptDst{winRc.left, winRc.top};
                SIZE sizeWnd{physW, physH};
                POINT ptSrc{0, 0};
                BLENDFUNCTION blend{};
                blend.BlendOp = AC_SRC_OVER;
                blend.SourceConstantAlpha = 255;
                blend.AlphaFormat = AC_SRC_ALPHA;
                UpdateLayeredWindow(m_hwnd, screenDc, &ptDst, &sizeWnd, m_layeredDc, &ptSrc, 0, &blend, ULW_ALPHA);
                ReleaseDC(nullptr, screenDc);
            }
        }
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
            const RECT anchor = currentPanelScreenRect();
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
        case WM_ERASEBKGND:
            return 1;

        case WM_PAINT: {
            PAINTSTRUCT ps{};
            BeginPaint(hwnd, &ps);
            EndPaint(hwnd, &ps);
            if (self) self->render();
            return 0;
        }

        case WM_NCHITTEST: {
            if (!self) break;
            POINT screenPt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            POINT clientPt = screenPt;
            if (!ScreenToClient(hwnd, &clientPt)) break;
            const POINT lp = self->clientPhysicalToLogicalPanel(clientPt);
            if (lp.x >= -2 && lp.x <= self->m_logicalWidth + 2 &&
                lp.y >= -2 && lp.y <= INDICATOR_HEIGHT + 2) {
                return HTCLIENT;
            }
            return HTTRANSPARENT;
        }

        case WM_LBUTTONDOWN: {
            if (!self) break;
            const POINT pt = {GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const POINT hitPt = self->clientPhysicalToLogicalPanel(pt);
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
                const int winX = cursor.x - self->m_dragOffset.x;
                const int winY = cursor.y - self->m_dragOffset.y;
                SetWindowPos(hwnd, nullptr, winX, winY, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
                const int padX = scaledIndicatorMetric(kShadowPadXLogical, self->m_dpiScale);
                const int padTop = scaledIndicatorMetric(kShadowPadTopLogical, self->m_dpiScale);
                const int panelW = scaledIndicatorMetric(self->m_logicalWidth, self->m_dpiScale);
                const int panelH = scaledIndicatorMetric(INDICATOR_HEIGHT, self->m_dpiScale);
                self->m_panelScreenRect = RECT{winX + padX, winY + padTop, winX + padX + panelW, winY + padTop + panelH};
                ShortcutHintOverlay::instance().updateAvoidance(buildRecordingHintObstacles(
                    self->m_countdownHwnd, self->m_hwnd, self->currentPanelScreenRect(), self->m_countingDown,
                    self->m_hasRecordingRegion, self->m_recordingRegion));
                return 0;
            }

            TRACKMOUSEEVENT tme{sizeof(tme)};
            tme.dwFlags = TME_LEAVE;
            tme.hwndTrack = hwnd;
            TrackMouseEvent(&tme);

            const POINT hitPt = self->clientPhysicalToLogicalPanel(pt);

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
                const POINT hitPt = self->clientPhysicalToLogicalPanel(pt);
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
                const POINT rawPt = {GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                const POINT hitPt = self->clientPhysicalToLogicalPanel(rawPt);
                if (self->isButtonHitWithSlop(pressedBtn, hitPt, 4)) {
                    self->executeButtonAction(pressedBtn);
                } else {
                    self->render();
                }
            } else if (wasDragging) {
                self->m_backdropCache.reset();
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
                    const bool hoveringCompleted =
                        self->m_hoverPinGif || self->m_hoverOpenFolder ||
                        self->m_hoverCopyFile || self->m_hoverClose ||
                        isCursorInsideRect(hwnd, self->currentPanelScreenRect());
                    const bool pressingCompleted = (self->m_pressedButton != IndicatorButton::None);
                    if (hoveringCompleted || pressingCompleted) {
                        self->m_completedShowTick = GetTickCount();
                    }
                    if (shouldAutoDismissCompletedIndicator(
                            GetTickCount() - self->m_completedShowTick,
                            8000u,
                            hoveringCompleted,
                            pressingCompleted)) {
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
            const int padX = scaledIndicatorMetric(kShadowPadXLogical, self->m_dpiScale);
            const int padTop = scaledIndicatorMetric(kShadowPadTopLogical, self->m_dpiScale);
            self->positionPanelWindow(
                suggested->left + padX,
                suggested->top + padTop,
                self->m_logicalWidth,
                /*showWindow=*/false,
                /*updateTopmost=*/false);
            self->render();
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
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.ReleaseAndGetAddressOf()))) {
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
        m_countdownLastDigit = count;
        m_countdownDigitTick = nowTick;
    }
    if (count > m_countdownInitialTotal) {
        m_countdownInitialTotal = count;
    }

    const float subSecMs = static_cast<float>(nowTick >= m_countdownDigitTick ? (nowTick - m_countdownDigitTick) : 0ULL);
    const float totalElapsedMs = static_cast<float>(nowTick >= m_countdownStartTick ? (nowTick - m_countdownStartTick) : 0ULL);
    const CountdownFrameMotion motion = evaluateCountdownMotion(subSecMs, totalElapsedMs);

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
        const D2D1::Matrix3x2F baseScaleXf = D2D1::Matrix3x2F::Scale(scale, scale);
        m_countdownDCRT->SetTransform(baseScaleXf);
        m_countdownDCRT->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));

        const bool isZh = isChineseLanguagePreferred();
        const std::wstring effectTip = resolveCountdownEffectTip(isZh);
        const bool hasEffectTip = !effectTip.empty();

        const float logicalW = static_cast<float>(physW) / scale;
        const float cx = logicalW * 0.5f;
        const float cy = CountdownVisualMetrics::kCardCenterY;
        const float halfCard = CountdownVisualMetrics::kCardSize * 0.5f;
        const float cardR = CountdownVisualMetrics::kCardCornerRadius;
        const float cardLeft = cx - halfCard;
        const float cardTop = cy - halfCard;
        const float cardRight = cx + halfCard;
        const float cardBottom = cy + halfCard;
        const D2D1_RECT_F cardRect = D2D1::RectF(cardLeft, cardTop, cardRight, cardBottom);
        const D2D1_ROUNDED_RECT cardRounded = D2D1::RoundedRect(cardRect, cardR, cardR);
        const bool isFinalBeat = (count == 1);

        const D2D1::Matrix3x2F cardXf =
            D2D1::Matrix3x2F::Scale(motion.cardScale, motion.cardScale, D2D1::Point2F(cx, cy)) * baseScaleXf;

        // 1. 极克制自然贴地 3 层柔和投影（弥散外影 + 主落影 + 紧贴接触影）
        {
            struct ShadowLayer {
                float expand;
                float yOff;
                float alpha;
            };
            static constexpr ShadowLayer kShadowLayers[3] = {
                {9.0f, 12.0f, 0.055f},
                {4.5f, 6.5f, 0.115f},
                {1.0f, 2.0f, 0.220f},
            };
            m_countdownDCRT->SetTransform(cardXf);
            for (const auto& layer : kShadowLayers) {
                ComPtr<ID2D1SolidColorBrush> shBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(0.01f, 0.02f, 0.04f, layer.alpha), &shBrush))) {
                    const float r = cardR + layer.expand * 0.75f;
                    m_countdownDCRT->FillRoundedRectangle(
                        D2D1::RoundedRect(
                            D2D1::RectF(
                                cardLeft - layer.expand,
                                cardTop - layer.expand * 0.35f + layer.yOff,
                                cardRight + layer.expand,
                                cardBottom + layer.expand + layer.yOff),
                            r, r),
                        shBrush.Get());
                }
            }
            m_countdownDCRT->SetTransform(baseScaleXf);
        }

        // 2. 切拍单圈极克制同形微光涟漪（1.25 -> 0.9px 细线，快速柔和消散，后半拍绝对静谧）
        if (motion.pulseAlpha > 0.004f) {
            const float exp = motion.pulseExpand;
            const float r = cardR + exp;
            const D2D1_COLOR_F pulseColor = isFinalBeat
                ? D2D1::ColorF(1.00f, 0.86f, 0.86f, motion.pulseAlpha)
                : D2D1::ColorF(1.00f, 1.00f, 1.00f, motion.pulseAlpha);
            ComPtr<ID2D1SolidColorBrush> pulseBrush;
            if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(pulseColor, &pulseBrush))) {
                m_countdownDCRT->DrawRoundedRectangle(
                    D2D1::RoundedRect(
                        D2D1::RectF(cardLeft - exp, cardTop - exp, cardRight + exp, cardBottom + exp),
                        r, r),
                    pulseBrush.Get(),
                    motion.pulseStroke);
            }
        }

        // 应用徽章切拍微脉冲矩阵绘制主体微晶卡片与内部要素
        m_countdownDCRT->SetTransform(cardXf);

        // 3. 高定曜石微晶磨砂圆角方徽章主体（全背景高对比 #11151E 微晶玻璃体 + 1px 顶部折射高光边）
        {
            // 3.1 深邃曜石垂直微渐变底面（中心 alpha 0.935 保障纯白/纯黑双背景高清晰与预乘清洁）
            D2D1_GRADIENT_STOP bodyStops[3] = {
                {0.00f, D2D1::ColorF(0.090f, 0.110f, 0.157f, 0.925f)},
                {0.50f, D2D1::ColorF(0.067f, 0.082f, 0.118f, 0.935f)},
                {1.00f, D2D1::ColorF(0.043f, 0.055f, 0.082f, 0.945f)},
            };
            ComPtr<ID2D1GradientStopCollection> bodyCol;
            ComPtr<ID2D1LinearGradientBrush> bodyBrush;
            if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(bodyStops, 3, &bodyCol)) &&
                SUCCEEDED(m_countdownDCRT->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(
                        D2D1::Point2F(cx, cardTop),
                        D2D1::Point2F(cx, cardBottom)),
                    bodyCol.Get(),
                    &bodyBrush))) {
                m_countdownDCRT->FillRoundedRectangle(cardRounded, bodyBrush.Get());
            }

            // 3.2 极淡顶部哑光微晶柔光面（仅上方薄层漫反射，克制通透不油腻）
            D2D1_GRADIENT_STOP sheenStops[2] = {
                {0.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.055f)},
                {1.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.000f)},
            };
            ComPtr<ID2D1GradientStopCollection> sheenCol;
            ComPtr<ID2D1LinearGradientBrush> sheenBrush;
            if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(sheenStops, 2, &sheenCol)) &&
                SUCCEEDED(m_countdownDCRT->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(
                        D2D1::Point2F(cx, cardTop),
                        D2D1::Point2F(cx, cardTop + CountdownVisualMetrics::kCardSize * 0.44f)),
                    sheenCol.Get(),
                    &sheenBrush))) {
                m_countdownDCRT->FillRoundedRectangle(cardRounded, sheenBrush.Get());
            }

            // 3.3 极细暗色外嵌边（保障在纯白壁纸上边界依然利落清晰）
            ComPtr<ID2D1SolidColorBrush> outerAnchorBrush;
            if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                    D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.34f), &outerAnchorBrush))) {
                m_countdownDCRT->DrawRoundedRectangle(cardRounded, outerAnchorBrush.Get(), 0.8f);
            }

            // 3.4 内沿 1px 顶部微亮玻璃折射高光边（Top Specular Hairline）
            D2D1_GRADIENT_STOP rimStops[4] = {
                {0.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f)},
                {0.22f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f)},
                {0.60f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.05f)},
                {1.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.03f)},
            };
            ComPtr<ID2D1GradientStopCollection> rimCol;
            ComPtr<ID2D1LinearGradientBrush> rimBrush;
            if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(rimStops, 4, &rimCol)) &&
                SUCCEEDED(m_countdownDCRT->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(
                        D2D1::Point2F(cx, cardTop),
                        D2D1::Point2F(cx, cardBottom)),
                    rimCol.Get(),
                    &rimBrush))) {
                m_countdownDCRT->DrawRoundedRectangle(
                    D2D1::RoundedRect(
                        D2D1::RectF(cardLeft + 0.55f, cardTop + 0.55f, cardRight - 0.55f, cardBottom - 0.55f),
                        cardR - 0.55f, cardR - 0.55f),
                    rimBrush.Get(),
                    1.0f);
            }

            // 顶边中段一线光学折射丝光（两端渐隐贴合圆角，复刻 macOS / Screen Studio 玻璃顶边）
            D2D1_GRADIENT_STOP topHighlightStops[3] = {
                {0.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.00f)},
                {0.50f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.30f)},
                {1.00f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.00f)},
            };
            ComPtr<ID2D1GradientStopCollection> topHlCol;
            ComPtr<ID2D1LinearGradientBrush> topHlBrush;
            const float hlLeft = cardLeft + cardR * 0.85f;
            const float hlRight = cardRight - cardR * 0.85f;
            const float hlY = cardTop + 0.9f;
            if (SUCCEEDED(m_countdownDCRT->CreateGradientStopCollection(topHighlightStops, 3, &topHlCol)) &&
                SUCCEEDED(m_countdownDCRT->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(
                        D2D1::Point2F(hlLeft, hlY),
                        D2D1::Point2F(hlRight, hlY)),
                    topHlCol.Get(),
                    &topHlBrush))) {
                m_countdownDCRT->DrawLine(
                    D2D1::Point2F(hlLeft, hlY),
                    D2D1::Point2F(hlRight, hlY),
                    topHlBrush.Get(),
                    1.0f);
            }
        }

        // 4. 电影焦段级中心超大等宽无衬线数字 + 底部极简节拍指示珠
        {
            if (!m_countdownDigitFormat) {
                const wchar_t* numFontName = resolveCountdownDigitFontFamily(m_dwriteFactory.Get());
                if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
                        numFontName,
                        nullptr,
                        DWRITE_FONT_WEIGHT_BOLD,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        CountdownVisualMetrics::kDigitFontSize,
                        L"en-US",
                        m_countdownDigitFormat.ReleaseAndGetAddressOf()))) {
                    m_countdownDigitFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    m_countdownDigitFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    m_countdownDigitFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                }
            }
            if (!m_countdownDigitTypography) {
                if (SUCCEEDED(m_dwriteFactory->CreateTypography(m_countdownDigitTypography.ReleaseAndGetAddressOf())) &&
                    m_countdownDigitTypography) {
                    DWRITE_FONT_FEATURE tnumFeature{DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, 1};
                    m_countdownDigitTypography->AddFontFeature(tnumFeature);
                }
            }

            if (m_countdownDigitFormat) {
                const std::wstring numStr = std::to_wstring(count);
                constexpr float kNumBoxW = 104.0f;
                constexpr float kNumBoxH = 76.0f;
                const D2D1_POINT_2F numCenter = D2D1::Point2F(cx, cy - 7.0f);
                const D2D1_POINT_2F numOrigin = D2D1::Point2F(cx - kNumBoxW * 0.5f, numCenter.y - kNumBoxH * 0.5f);

                ComPtr<IDWriteTextLayout> numLayout;
                if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                        numStr.c_str(),
                        static_cast<UINT32>(numStr.size()),
                        m_countdownDigitFormat.Get(),
                        kNumBoxW,
                        kNumBoxH,
                        &numLayout)) && numLayout) {
                    if (m_countdownDigitTypography) {
                        const DWRITE_TEXT_RANGE fullRange{0u, static_cast<UINT32>(numStr.size())};
                        numLayout->SetTypography(m_countdownDigitTypography.Get(), fullRange);
                    }

                    m_countdownDCRT->SetTransform(
                        D2D1::Matrix3x2F::Scale(motion.digitScale, motion.digitScale, numCenter) *
                        D2D1::Matrix3x2F::Translation(0.0f, motion.digitOffsetY) *
                        cardXf);

                    // 极克制立体微影
                    ComPtr<ID2D1SolidColorBrush> numShadow;
                    if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                            D2D1::ColorF(0.0f, 0.01f, 0.03f, 0.34f * motion.digitAlpha), &numShadow))) {
                        m_countdownDCRT->DrawTextLayout(
                            D2D1::Point2F(numOrigin.x, numOrigin.y + 1.8f),
                            numLayout.Get(),
                            numShadow.Get());
                    }

                    // 纯白高定主字身
                    ComPtr<ID2D1SolidColorBrush> numFill;
                    if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                            D2D1::ColorF(0.985f, 0.990f, 1.000f, motion.digitAlpha), &numFill))) {
                        m_countdownDCRT->DrawTextLayout(numOrigin, numLayout.Get(), numFill.Get());
                    }

                    m_countdownDCRT->SetTransform(cardXf);
                }
            }

            // 4.2 数字正下方收纳极简多点节拍指示珠（3 -> 2 -> 1 柔和点亮）
            const int totalBeats = std::clamp(m_countdownInitialTotal, 1, 5);
            const int activeBeats = std::clamp(count, 1, totalBeats);
            constexpr float kDotGap = 9.5f;
            const float startDotX = cx - static_cast<float>(totalBeats - 1) * kDotGap * 0.5f;
            const float dotY = cardBottom - 17.0f;
            for (int i = 0; i < totalBeats; ++i) {
                const bool lit = (i < activeBeats);
                const bool isLead = (i == activeBeats - 1);
                const D2D1_POINT_2F pt = D2D1::Point2F(startDotX + static_cast<float>(i) * kDotGap, dotY);
                D2D1_COLOR_F dotColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f);
                float dotR = 1.8f;
                if (lit) {
                    if (isLead) {
                        dotColor = isFinalBeat
                            ? D2D1::ColorF(0.937f, 0.267f, 0.267f, 0.95f) // 最后一秒柔亮珊瑚红 #EF4444
                            : D2D1::ColorF(1.000f, 1.000f, 1.000f, 0.92f);
                        dotR = isFinalBeat ? 2.4f : 2.3f;
                    } else {
                        dotColor = D2D1::ColorF(1.000f, 1.000f, 1.000f, 0.56f);
                        dotR = 2.0f;
                    }
                }
                ComPtr<ID2D1SolidColorBrush> dotBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(dotColor, &dotBrush))) {
                    m_countdownDCRT->FillEllipse(D2D1::Ellipse(pt, dotR, dotR), dotBrush.Get());
                }
            }
        }

        // 恢复标准 DPI 坐标系绘制徽章下方极简状态微提示条
        m_countdownDCRT->SetTransform(baseScaleXf);

        // 5. 徽章下方一行极简状态微提示（柔和珊瑚红微呼吸圆点 + Space 跳过 [· 演播室提示]）
        {
            const wchar_t* fontFamily = resolveIndicatorFontFamily(m_dwriteFactory.Get());
            const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();
            ComPtr<IDWriteTextFormat> hintFmt;
            ComPtr<IDWriteTextFormat> keyFmt;
            if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
                    fontFamily,
                    nullptr,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    CountdownVisualMetrics::kHintFontSize,
                    localeName,
                    &hintFmt)) &&
                SUCCEEDED(m_dwriteFactory->CreateTextFormat(
                    fontFamily,
                    nullptr,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    CountdownVisualMetrics::kHintKeyFontSize,
                    L"en-US",
                    &keyFmt))) {
                hintFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                hintFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                hintFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                tools3000::core::applyUiReadingDirection(hintFmt.Get());

                keyFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                keyFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                keyFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

                const auto measureWithFmt = [&](IDWriteTextFormat* fmt, const std::wstring& s) -> float {
                    if (s.empty() || !fmt) return 0.0f;
                    ComPtr<IDWriteTextLayout> lo;
                    if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                            s.c_str(), static_cast<UINT32>(s.size()), fmt, 560.0f, 26.0f, &lo)) && lo) {
                        DWRITE_TEXT_METRICS tm{};
                        if (SUCCEEDED(lo->GetMetrics(&tm))) {
                            return std::ceil(tm.widthIncludingTrailingWhitespace);
                        }
                    }
                    return static_cast<float>(s.size()) * 9.0f;
                };

                const std::wstring keyLabel = L"Space";
                const std::wstring skipWord = tools3000::core::trWCstrFor(isZh, L"跳过", L"Skip");
                const float keyW = (std::max)(44.0f, measureWithFmt(keyFmt.Get(), keyLabel) + 12.0f);
                const float skipW = measureWithFmt(hintFmt.Get(), skipWord);
                const float tipW = hasEffectTip ? measureWithFmt(hintFmt.Get(), effectTip) : 0.0f;
                const float dividerExtra = hasEffectTip ? (15.0f + tipW) : 0.0f;

                constexpr float kPadLeft = 10.0f;
                constexpr float kPadRight = 12.0f;
                constexpr float kDotDia = 6.4f;
                constexpr float kDotGap = 7.0f;
                constexpr float kKeyGap = 6.0f;
                const float pillH = CountdownVisualMetrics::kHintPillHeight;
                const float pillR = pillH * 0.5f;
                const float rawPillW = kPadLeft + kDotDia + kDotGap + keyW + kKeyGap + skipW + dividerExtra + kPadRight;
                const float pillW = std::clamp(rawPillW, 118.0f, (std::max)(118.0f, logicalW - 12.0f));
                const float pillLeft = cx - pillW * 0.5f;
                const float pillRight = cx + pillW * 0.5f;
                const float pillTop = cardBottom + CountdownVisualMetrics::kHintTopGap;
                const float pillBottom = pillTop + pillH;
                const float pillMidY = (pillTop + pillBottom) * 0.5f;

                // 轻柔贴地微影
                ComPtr<ID2D1SolidColorBrush> shBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(0.01f, 0.02f, 0.04f, 0.20f), &shBrush))) {
                    m_countdownDCRT->FillRoundedRectangle(
                        D2D1::RoundedRect(
                            D2D1::RectF(pillLeft - 0.5f, pillTop + 2.0f, pillRight + 0.5f, pillBottom + 3.5f),
                            pillR + 0.5f, pillR + 0.5f),
                        shBrush.Get());
                }

                // 与主徽章一脉相承的克制曜石微晶胶囊
                const D2D1_ROUNDED_RECT capRc = D2D1::RoundedRect(
                    D2D1::RectF(pillLeft, pillTop, pillRight, pillBottom), pillR, pillR);
                ComPtr<ID2D1SolidColorBrush> capBg, capRim;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(0.067f, 0.082f, 0.118f, 0.86f), &capBg))) {
                    m_countdownDCRT->FillRoundedRectangle(capRc, capBg.Get());
                }
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.13f), &capRim))) {
                    m_countdownDCRT->DrawRoundedRectangle(
                        D2D1::RoundedRect(
                            D2D1::RectF(pillLeft + 0.5f, pillTop + 0.5f, pillRight - 0.5f, pillBottom - 0.5f),
                            pillR - 0.5f, pillR - 0.5f),
                        capRim.Get(),
                        0.85f);
                }

                // 左侧柔和珊瑚红微呼吸圆点 (#EF4444)
                const D2D1_POINT_2F dotPt = D2D1::Point2F(pillLeft + kPadLeft + kDotDia * 0.5f, pillMidY);
                ComPtr<ID2D1SolidColorBrush> recHalo, recCore;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(0.937f, 0.267f, 0.267f, 0.18f * motion.recDotAlpha), &recHalo))) {
                    m_countdownDCRT->FillEllipse(D2D1::Ellipse(dotPt, 5.0f, 5.0f), recHalo.Get());
                }
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(0.937f, 0.267f, 0.267f, motion.recDotAlpha), &recCore))) {
                    m_countdownDCRT->FillEllipse(D2D1::Ellipse(dotPt, 3.1f, 3.1f), recCore.Get());
                }

                // 极简按键微帽 [Space]
                const float keyX = pillLeft + kPadLeft + kDotDia + kDotGap;
                const float keyTop = pillTop + 4.0f;
                const float keyBot = pillBottom - 4.0f;
                const D2D1_ROUNDED_RECT keyCapRc = D2D1::RoundedRect(
                    D2D1::RectF(keyX, keyTop, keyX + keyW, keyBot), 4.5f, 4.5f);
                ComPtr<ID2D1SolidColorBrush> keyCapBg, keyCapBorder, keyCapTxt;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f), &keyCapBg))) {
                    m_countdownDCRT->FillRoundedRectangle(keyCapRc, keyCapBg.Get());
                }
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.17f), &keyCapBorder))) {
                    m_countdownDCRT->DrawRoundedRectangle(keyCapRc, keyCapBorder.Get(), 0.75f);
                }
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.92f), &keyCapTxt))) {
                    m_countdownDCRT->DrawText(
                        keyLabel.c_str(), static_cast<UINT32>(keyLabel.size()),
                        keyFmt.Get(), keyCapRc.rect, keyCapTxt.Get());
                }

                // 动作文案「跳过 / Skip」
                const float skipX = keyX + keyW + kKeyGap;
                ComPtr<ID2D1SolidColorBrush> skipTxtBrush;
                if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                        D2D1::ColorF(0.92f, 0.94f, 0.98f, 0.80f), &skipTxtBrush))) {
                    m_countdownDCRT->DrawText(
                        skipWord.c_str(), static_cast<UINT32>(skipWord.size()),
                        hintFmt.Get(),
                        D2D1::RectF(skipX, pillTop, skipX + skipW + 4.0f, pillBottom),
                        skipTxtBrush.Get());
                }

                // 演播室/动效提示（极淡细竖线分隔）
                if (hasEffectTip) {
                    const float sepX = skipX + skipW + 7.5f;
                    ComPtr<ID2D1SolidColorBrush> sepBrush, tipTxtBrush;
                    if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                            D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f), &sepBrush))) {
                        m_countdownDCRT->DrawLine(
                            D2D1::Point2F(sepX, pillTop + 7.0f),
                            D2D1::Point2F(sepX, pillBottom - 7.0f),
                            sepBrush.Get(),
                            0.9f);
                    }
                    if (SUCCEEDED(m_countdownDCRT->CreateSolidColorBrush(
                            D2D1::ColorF(0.84f, 0.88f, 0.95f, 0.66f), &tipTxtBrush))) {
                        m_countdownDCRT->DrawText(
                            effectTip.c_str(), static_cast<UINT32>(effectTip.size()),
                            hintFmt.Get(),
                            D2D1::RectF(sepX + 7.5f, pillTop, pillRight - 10.0f, pillBottom),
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
    const int winW = scaledIndicatorMetric(
        hasEffectTip ? CountdownVisualMetrics::kWindowWidthWithTip : CountdownVisualMetrics::kWindowWidthCompact,
        outDpiScale);
    const int winH = scaledIndicatorMetric(CountdownVisualMetrics::kWindowHeight, outDpiScale);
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
    m_countdownInitialTotal = (std::max)(1, m_countdownLastDigit);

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
    m_countdownDigitTypography.Reset();
    m_countdownDigitFormat.Reset();
    m_countdownDCRT.Reset();
    m_countdownLastDigit = 0;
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
