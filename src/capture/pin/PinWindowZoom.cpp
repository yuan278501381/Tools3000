// ─────────────────────────────────────────────────────────────────────────────
// PinWindowZoom.cpp — 桌面贴图双轨缩放、零抢焦异步修饰键与硬件舞台协同实现
//
// 职责 (#393):
//   1. 悬停滚轮零抢焦：滚轮缩放与透明度调节严禁抢夺前台窗口焦点，统一采用
//      GetAsyncKeyState(VK_MENU / VK_LMENU / VK_RMENU / VK_CONTROL / VK_SHIFT)
//      识别非焦点态下的 Alt/Ctrl/Shift 修饰键，并注入无害 0xE8 菜单抑制掩码；
//   2. 零闪烁双轨渲染：
//      - 精细微调轨（Alt + 滚轮 ±1%）：直通原地 1 帧落位，不启停全屏舞台、
//        不隐匿边框/阴影/备注条、无 100ms 阻尼延迟，并由 400ms 浮点锚点会话消除漂移；
//      - 普通大幅滚轮轨（±10%）：保留 120Hz DirectComposition 硬件缩放舞台。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinWindowInternal.h"
#include "capture/pin/PinFloatingBarWindow.h"
#include "capture/pin/PinNoteCaptionWindow.h"
#include "capture/pin/PinZoomStage.h"
#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DpiUtils.h"

namespace tools3000::capture {

PinZoomAnchorMode PinWindow::configuredZoomAnchorMode() noexcept {
    return PinZoomPolicy::parsePinZoomAnchorMode(
        tools3000::core::ConfigManager::instance().get<std::string>(
            "/capture/pinZoomAnchorMode", "cursor"));
}

void PinWindow::releaseZoomStage() noexcept {
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdZoomStageIdleRelease);
    }
    const bool wasStageActive = m_zoomStageActive;
    m_zoomStageActive = false;
    if (m_zoomStage) {
        m_zoomStage->destroy();
        m_zoomStage.reset();
    }
    if (wasStageActive && m_hwnd && IsWindow(m_hwnd)) {
        applyLayeredOpacity();
    }
}

void PinWindow::invalidateZoomStageTexture() noexcept {
    ++m_displayImageGeneration;
    m_directZoomAnchor.reset();
    if (m_zoomStageActive || m_zoomAnimating) {
        stopZoomAnimation(false);
    }
    if (m_zoomStage) {
        m_zoomStage->invalidateUploadedImage();
    }
}

void PinWindow::renderCurrentZoomStageFrame() {
    if (!m_zoomStageActive || !m_zoomStage || !m_zoomStage->isActive() || !m_hwnd) {
        return;
    }
    constexpr double kMaxSafeWindowDim = 32000.0;
    const double curW = std::clamp(static_cast<double>(m_origWidth) * m_zoomCurScale, 1.0, kMaxSafeWindowDim);
    const double curH = std::clamp(static_cast<double>(m_origHeight) * m_zoomCurScale, 1.0, kMaxSafeWindowDim);

    PinZoomStageFrameParams frame{};
    frame.drawLeft = m_zoomCurLeft;
    frame.drawTop = m_zoomCurTop;
    frame.drawWidth = curW;
    frame.drawHeight = curH;
    frame.scale = static_cast<float>(m_zoomCurScale);
    frame.opacity = m_opacity;
    frame.cardCornerRadius = m_cardCornerRadius;
    frame.dpiScale = tools3000::core::WinUtils::getUiScale(m_hwnd);
    m_dpiScale = frame.dpiScale;
    frame.focused = m_focused;
    frame.clickThrough = m_clickThrough;
    const PinBorderStyle effBorderStyle = effectiveBorderStyle();
    frame.showBorder = m_showBorder &&
        effBorderStyle != PinBorderStyle::None &&
        effBorderStyle != PinBorderStyle::ShadowOnly;
    frame.showShadow = m_showShadow;
    frame.groupId = m_groupId;
    frame.ownerHwnd = m_hwnd;
    frame.badgeText = activeHudBadgeText();
    if (frame.badgeText.empty()) {
        const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
        frame.badgeText = PinZoomPolicy::formatPinZoomHudText(
            m_zoomCurScale, m_origWidth, m_origHeight, m_zoomFineMode, static_cast<float>(curW), m_dpiScale, finePrefix);
    }

    if (!m_zoomStage->renderFrame(frame)) {
        // GPU 提交异常或设备丢失：无缝降级至优化传统路径，绝不黑屏或卡死
        m_zoomStageActive = false;
        releaseZoomStage();
        applyLayeredOpacity();
        if (m_zoomAnimating && m_hwnd && IsWindow(m_hwnd)) {
            SetTimer(m_hwnd, kTimerIdZoomAnim, 4, nullptr);
            applyScaleAtAnchor(
                m_scale,
                POINT{static_cast<LONG>(std::llround(m_zoomAnchorX)),
                      static_cast<LONG>(std::llround(m_zoomAnchorY))},
                static_cast<float>(m_zoomAnchorRelX),
                static_cast<float>(m_zoomAnchorRelY),
                /*finalFrame=*/false);
        }
    }
}

bool PinWindow::startOrUpdateZoomStage(const RECT& currentPinRect, double initialDt) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_folded) return false;
    const cv::Mat& displayImg = activeDisplayImage();
    if (displayImg.empty()) return false;

    constexpr double kZoomDamping = 16.5;
    constexpr double kLogConvergeEps = 0.0018;
    constexpr double kMinScale = 0.1;
    constexpr double kMaxScale = 5.0;
    constexpr double kMaxSafeWindowDim = 32000.0;

    // 预估目标尺寸包围盒，用于多屏跨屏缩放时分配安全舞台区域
    const double targetW = std::clamp(static_cast<double>(m_origWidth) * m_zoomTargetScale, 1.0, kMaxSafeWindowDim);
    const double targetH = std::clamp(static_cast<double>(m_origHeight) * m_zoomTargetScale, 1.0, kMaxSafeWindowDim);
    const int projLeft = static_cast<int>(std::llround(m_zoomAnchorX - targetW * m_zoomAnchorRelX));
    const int projTop = static_cast<int>(std::llround(m_zoomAnchorY - targetH * m_zoomAnchorRelY));
    const RECT projectedTargetRect{
        projLeft, projTop,
        projLeft + static_cast<int>(std::llround(targetW)),
        projTop + static_cast<int>(std::llround(targetH))
    };

    if (!m_zoomStage) {
        m_zoomStage = std::make_unique<PinZoomStage>();
        std::weak_ptr<PinWindow> weakSelf;
        try {
            weakSelf = shared_from_this();
        } catch (const std::bad_weak_ptr&) {
            // 理论上总由 shared_ptr 持有
        }
        PinZoomStageCallbacks cbs{};
        cbs.onVSyncTick = [weakSelf]() {
            if (auto locked = weakSelf.lock(); locked && locked->isAlive()) {
                locked->stepZoomAnimation();
            }
        };
        cbs.onMouseWheel = [weakSelf](WPARAM wParam, LPARAM lParam) {
            if (auto locked = weakSelf.lock(); locked && locked->isAlive()) {
                locked->handleMouseWheel(wParam, lParam);
            }
        };
        cbs.onInterruptMouse = [weakSelf](UINT msg, WPARAM wParam, POINT screenPt) {
            if (auto locked = weakSelf.lock(); locked && locked->isAlive()) {
                locked->handleZoomStageMouseInterrupt(msg, wParam, screenPt);
            }
        };
        cbs.onDisplayChanged = [weakSelf]() {
            if (auto locked = weakSelf.lock(); locked && locked->isAlive()) {
                locked->stopZoomAnimation(true);
                locked->releaseZoomStage();
            }
        };
        m_zoomStage->setCallbacks(std::move(cbs));
    }

    HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
    if (!m_zoomStage->prepare(displayImg, m_displayImageGeneration, currentPinRect, projectedTargetRect, mon)) {
        releaseZoomStage();
        return false;
    }

    // 零起手延迟：直接以首帧周期推进第一步对数阻尼并作为舞台首帧提交
    const double refreshHz = static_cast<double>((std::max)(60u, m_zoomStage->refreshHz()));
    const double firstDt = std::clamp(initialDt > 0.0 ? initialDt : (1.0 / refreshHz), 0.004, 0.016);
    const double logCur = std::log((std::max)(0.05, m_zoomCurScale));
    const double logDst = std::log((std::max)(0.05, m_zoomTargetScale));
    const double logDiff = logDst - logCur;

    if (std::abs(logDiff) <= kLogConvergeEps) {
        finishZoomAnimationAtScale(m_zoomTargetScale, /*updateHudBadge=*/true);
        return true;
    }

    const double alpha = 1.0 - std::exp(-firstDt * kZoomDamping);
    const double nextScale = std::clamp(std::exp(logCur + logDiff * alpha), kMinScale, kMaxScale);
    const double nextW = std::clamp(static_cast<double>(m_origWidth) * nextScale, 1.0, kMaxSafeWindowDim);
    const double nextH = std::clamp(static_cast<double>(m_origHeight) * nextScale, 1.0, kMaxSafeWindowDim);
    const double nextLeft = m_zoomAnchorX - nextW * m_zoomAnchorRelX;
    const double nextTop = m_zoomAnchorY - nextH * m_zoomAnchorRelY;

    m_zoomCurScale = nextScale;
    m_zoomCurLeft = nextLeft;
    m_zoomCurTop = nextTop;
    m_scale = static_cast<float>(nextScale);

    const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
    const float hudDpi = tools3000::core::WinUtils::getUiScale(m_hwnd);
    m_dpiScale = hudDpi;
    const std::wstring pctText = PinZoomPolicy::formatPinZoomHudText(
        m_zoomCurScale, m_origWidth, m_origHeight, m_zoomFineMode, static_cast<float>(nextW), hudDpi, finePrefix);
    m_hudBadgeText = pctText;
    m_hudBadgeUntilTick = GetTickCount64() + (m_zoomFineMode ? 1000ULL : 800ULL);

    PinZoomStageFrameParams firstFrame{};
    firstFrame.drawLeft = nextLeft;
    firstFrame.drawTop = nextTop;
    firstFrame.drawWidth = nextW;
    firstFrame.drawHeight = nextH;
    firstFrame.scale = m_scale;
    firstFrame.opacity = m_opacity;
    firstFrame.cardCornerRadius = m_cardCornerRadius;
    firstFrame.dpiScale = hudDpi;
    firstFrame.focused = m_focused;
    firstFrame.clickThrough = m_clickThrough;
    const PinBorderStyle effBorderStyle = effectiveBorderStyle();
    firstFrame.showBorder = m_showBorder &&
        effBorderStyle != PinBorderStyle::None &&
        effBorderStyle != PinBorderStyle::ShadowOnly;
    firstFrame.showShadow = m_showShadow;
    firstFrame.groupId = m_groupId;
    firstFrame.ownerHwnd = m_hwnd;
    firstFrame.badgeText = pctText;

    if (!m_zoomStage->beginSession(firstFrame)) {
        releaseZoomStage();
        return false;
    }

    // 舞台首帧已提交并置顶显现：立即将原 PinWindow 视觉隐身但完整保留焦点与可见标志，同时隐藏外置装饰防缩放期间静止残留
    m_zoomStageActive = true;
    PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
    PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
    PinBorderChromeWindow::instance().hideIfOwnedBy(m_hwnd);
    applyLayeredOpacity();
    return true;
}

void PinWindow::handleMouseWheel(WPARAM wParam, LPARAM lParam) {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    // 悬停滚轮绝不调用 focusWindowPreserveZOrder() 抢夺前台窗口焦点，并优先查询异步物理键态 (#393)
    const int delta = GET_WHEEL_DELTA_WPARAM(wParam);
    const auto mods = PinZoomPolicy::queryAsyncPinWheelModifiers(wParam);
    if (mods.alt) {
        PinZoomPolicy::emitAltMenuNeutralizePulse();
    }

    if (mods.ctrl || mods.shift) {
        // Ctrl/Shift + 滚轮：5% 调节透明度；叠加 Alt 自动进入 1% 精细微调 (#393)
        setOpacity(PinZoomPolicy::computePinWheelOpacityTarget(m_opacity, delta, mods.alt), mods.alt);
        return;
    }

    POINT candidatePt{};
    bool hasCandidate = false;
    if (lParam != 0) {
        candidatePt.x = static_cast<int>(static_cast<short>(LOWORD(lParam)));
        candidatePt.y = static_cast<int>(static_cast<short>(HIWORD(lParam)));
        hasCandidate = true;
    } else if (GetCursorPos(&candidatePt)) {
        hasCandidate = true;
    }
    handleZoomWheel(delta, candidatePt, hasCandidate, mods.alt);
}

void PinWindow::handleZoomWheel(int delta, POINT cursorScreenPt, bool hasCursorPt, bool fineMode) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_folded || delta == 0 || m_origWidth <= 0 || m_origHeight <= 0) {
        return;
    }

    const uint64_t nowTick = GetTickCount64();
    const int effectiveDelta = m_wheelAccumulator.consume(delta, nowTick, fineMode);
    if (effectiveDelta == 0) {
        return;
    }

    const PinZoomAnchorMode anchorMode = configuredZoomAnchorMode();

    // 精细微调轨（Alt + 滚轮 ±1%）：零舞台原地直通落位，不隐藏边框/阴影/备注条，无阻尼发肉与黑白闪切 (#393)
    if (PinZoomPolicy::shouldUseDirectFineZoomPath(fineMode)) {
        if (m_zoomAnimating || m_zoomStageActive) {
            stopZoomAnimation(/*renderFinalSharpness=*/false, /*snapToTarget=*/false);
        }
        const double baseScale = static_cast<double>(m_scale);
        const auto zoomRes = PinZoomPolicy::computePinWheelZoomTarget(
            baseScale, effectiveDelta, /*fineAltMode=*/true, m_origWidth, m_origHeight);
        if (std::abs(zoomRes.targetScale - baseScale) <= 0.0004) {
            return;
        }

        RECT curRc{};
        if (!GetWindowRect(m_hwnd, &curRc)) {
            return;
        }
        const auto anchor = m_directZoomAnchor.resolve(
            PinZoomPolicy::PinDirectZoomRect{
                curRc.left, curRc.top, curRc.right - curRc.left, curRc.bottom - curRc.top},
            static_cast<double>(cursorScreenPt.x),
            static_cast<double>(cursorScreenPt.y),
            hasCursorPt,
            nowTick,
            anchorMode);

        m_dpiScale = tools3000::core::WinUtils::getUiScale(m_hwnd);
        m_zoomFineMode = true;
        m_zoomCurScale = zoomRes.targetScale;
        m_zoomTargetScale = zoomRes.targetScale;
        applyScaleAtAnchor(
            static_cast<float>(zoomRes.targetScale),
            POINT{static_cast<LONG>(std::llround(anchor.anchorX)),
                  static_cast<LONG>(std::llround(anchor.anchorY))},
            static_cast<float>(anchor.relX),
            static_cast<float>(anchor.relY),
            /*finalFrame=*/true);

        RECT afterRc{};
        if (GetWindowRect(m_hwnd, &afterRc)) {
            m_directZoomAnchor.recordAppliedRect(
                afterRc.left, afterRc.top, afterRc.right - afterRc.left, afterRc.bottom - afterRc.top);
        }
        PinSessionStore::instance().scheduleSave();
        LOG_DEBUG(
            "[PinZoom] wheel delta={} eff={} fine=true path=direct scale={:.3f}->{:.3f} size={}x{} fgPreserved={}",
            delta, effectiveDelta, baseScale, zoomRes.targetScale,
            afterRc.right - afterRc.left, afterRc.bottom - afterRc.top,
            GetForegroundWindow() != m_hwnd);
        return;
    }

    m_directZoomAnchor.reset();
    constexpr double kMaxSafeWindowDim = 32000.0;

    // 保证全桌面同一时刻至多 1 张贴图占用硬件缩放舞台，避免多舞台互挡或显存倍增
    for (const auto& other : s_instances) {
        if (other && other.get() != this && (other->m_zoomAnimating || other->m_zoomStageActive)) {
            other->stopZoomAnimation(true);
        }
    }

    const double baseScale = m_zoomAnimating ? m_zoomTargetScale : static_cast<double>(m_scale);
    const auto zoomRes = PinZoomPolicy::computePinWheelZoomTarget(baseScale, effectiveDelta, false, m_origWidth, m_origHeight);
    const double newTarget = zoomRes.targetScale;
    m_zoomFineMode = zoomRes.fineMode;

    const double activeScale = m_zoomAnimating ? m_zoomCurScale : static_cast<double>(m_scale);
    if (std::abs(newTarget - activeScale) <= 0.0004 && std::abs(newTarget - baseScale) <= 0.0004) {
        return;
    }

    RECT curPinWinRc{};
    GetWindowRect(m_hwnd, &curPinWinRc);
    double curLeft = 0.0;
    double curTop = 0.0;
    double curW = 1.0;
    double curH = 1.0;

    if (!m_zoomAnimating) {
        m_zoomCurScale = static_cast<double>(m_scale);
        curLeft = static_cast<double>(curPinWinRc.left);
        curTop = static_cast<double>(curPinWinRc.top);
        curW = (std::max)(1.0, static_cast<double>(curPinWinRc.right - curPinWinRc.left));
        curH = (std::max)(1.0, static_cast<double>(curPinWinRc.bottom - curPinWinRc.top));
        m_zoomCurLeft = curLeft;
        m_zoomCurTop = curTop;
    } else {
        // 动画进行中严格使用高精度浮点矩形，杜绝整数四舍五入引发连滚漂移
        curLeft = m_zoomCurLeft;
        curTop = m_zoomCurTop;
        curW = std::clamp(static_cast<double>(m_origWidth) * m_zoomCurScale, 1.0, kMaxSafeWindowDim);
        curH = std::clamp(static_cast<double>(m_origHeight) * m_zoomCurScale, 1.0, kMaxSafeWindowDim);
    }

    // 锚点零漂移与零跳变规则（统一受 /capture/pinZoomAnchorMode 驱动）：
    // - 同模式下原地连滚（Cursor 模式光标位移 <= 1px；Center/TopLeft 模式全程锁定同一浮点锚点）：0.000px 零漂移；
    // - 光标移至新点或运行期切换锚点模式：由当前高精度浮点矩形反算新 (relX, relY)，确保画面 0.000px 零跳变。
    const bool sameAnchorMode = (m_zoomAnchorMode == anchorMode);
    const bool keepExistingAnchor =
        m_zoomAnimating && sameAnchorMode &&
        (anchorMode != PinZoomAnchorMode::Cursor ||
         (hasCursorPt &&
          std::abs(static_cast<double>(cursorScreenPt.x) - m_zoomAnchorX) <= 1.0 &&
          std::abs(static_cast<double>(cursorScreenPt.y) - m_zoomAnchorY) <= 1.0));

    if (!keepExistingAnchor) {
        const auto resolved = PinZoomPolicy::computeZoomAnchorForMode(
            anchorMode,
            curLeft,
            curTop,
            curW,
            curH,
            static_cast<double>(cursorScreenPt.x),
            static_cast<double>(cursorScreenPt.y),
            hasCursorPt);
        m_zoomAnchorX = resolved.anchorX;
        m_zoomAnchorY = resolved.anchorY;
        m_zoomAnchorRelX = resolved.relX;
        m_zoomAnchorRelY = resolved.relY;
        m_zoomAnchorMode = anchorMode;
    }

    m_zoomTargetScale = newTarget;
    KillTimer(m_hwnd, kTimerIdZoomStageIdleRelease);

    LOG_DEBUG(
        "[PinZoom] wheel delta={} eff={} fine=false path=stage scale={:.3f}->{:.3f} fgPreserved={}",
        delta, effectiveDelta, baseScale, newTarget, GetForegroundWindow() != m_hwnd);

    if (!m_zoomTimerPeriod) {
        m_zoomTimerPeriod = std::make_unique<ScopedHighResTimerPeriod>();
    }
    m_zoomTimerPeriod->acquire();

    const bool startingAnim = !m_zoomAnimating;
    m_zoomAnimating = true;

    if (startingAnim) {
        if (startOrUpdateZoomStage(curPinWinRc, 0.008)) {
            // 在舞台设备初始化与首帧提交完成后再记录 QPC，防止冷启动建设备耗时混入第 2 帧 dt
            LARGE_INTEGER postInitQpc{};
            QueryPerformanceCounter(&postInitQpc);
            m_zoomLastQpc = postInitQpc.QuadPart;
            return;
        }

        // 健壮降级兜底路径（无 DComp/D3D11 时）
        m_zoomLastQpc = 0;
        SetTimer(m_hwnd, kTimerIdZoomAnim, 4, nullptr);
        stepZoomAnimation();
    } else if (m_zoomStageActive && m_zoomStage && m_zoomStage->isActive()) {
        // 连续滚轮中：距上一帧已超半帧周期时立即补推一帧，手感跟手度拉满
        LARGE_INTEGER nowQpc{}, freqQpc{};
        QueryPerformanceCounter(&nowQpc);
        QueryPerformanceFrequency(&freqQpc);
        if (m_zoomLastQpc > 0 && freqQpc.QuadPart > 0) {
            const double sinceLast = static_cast<double>(nowQpc.QuadPart - m_zoomLastQpc) /
                                     static_cast<double>(freqQpc.QuadPart);
            const double halfFrame = 0.5 / static_cast<double>((std::max)(60u, m_zoomStage->refreshHz()));
            if (sinceLast >= halfFrame) {
                stepZoomAnimation();
            }
        }
    }
}

void PinWindow::handleZoomStageMouseInterrupt(UINT msg, WPARAM wParam, POINT screenPt) {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (m_zoomAnimating || m_zoomStageActive) {
        stopZoomAnimation(/*renderFinalSharpness=*/true, /*snapToTarget=*/false);
    }
    if (msg == WM_LBUTTONDOWN || msg == WM_LBUTTONDBLCLK || msg == WM_MBUTTONUP) {
        POINT clientPt = screenPt;
        ScreenToClient(m_hwnd, &clientPt);
        SendMessageW(m_hwnd, msg, wParam, MAKELPARAM(clientPt.x, clientPt.y));
    }
}

void PinWindow::finishZoomAnimationAtScale(double finalScale, bool updateHudBadge) {
    const bool wasStageActive = m_zoomStageActive;
    m_zoomAnimating = false;
    m_zoomStageActive = false;
    m_zoomLastQpc = 0;

    if (m_zoomTimerPeriod) {
        m_zoomTimerPeriod->release();
    }
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdZoomAnim);
    }

    if (!m_hwnd || !IsWindow(m_hwnd) || m_folded) {
        if (m_zoomStage) {
            m_zoomStage->hideKeepWarm();
        }
        return;
    }

    constexpr int64_t kMaxSafeWindowDim = 32000;
    const double clamped = std::clamp(finalScale, 0.1, 5.0);
    const int64_t scaledW64 = std::clamp(
        static_cast<int64_t>(std::llround(static_cast<double>(m_origWidth) * clamped)),
        int64_t{1}, kMaxSafeWindowDim);
    const int64_t scaledH64 = std::clamp(
        static_cast<int64_t>(std::llround(static_cast<double>(m_origHeight) * clamped)),
        int64_t{1}, kMaxSafeWindowDim);
    const int finalW = static_cast<int>(scaledW64);
    const int finalH = static_cast<int>(scaledH64);
    const int finalLeft = static_cast<int>(std::llround(m_zoomAnchorX - static_cast<double>(finalW) * m_zoomAnchorRelX));
    const int finalTop = static_cast<int>(std::llround(m_zoomAnchorY - static_cast<double>(finalH) * m_zoomAnchorRelY));

    m_zoomCurScale = clamped;
    m_zoomTargetScale = clamped;
    m_zoomCurLeft = static_cast<double>(finalLeft);
    m_zoomCurTop = static_cast<double>(finalTop);
    m_scale = static_cast<float>(clamped);

    // 1. 原 PinWindow 此时仍为视觉隐身（若由舞台接管）：一次性落位（不带 SWP_NOREDRAW 以同步刷新 CS_DROPSHADOW）+ 圆角 + Resize + HIGH_QUALITY_CUBIC 终帧绘制
    SetWindowPos(
        m_hwnd, nullptr, finalLeft, finalTop, finalW, finalH,
        SWP_NOZORDER | SWP_NOACTIVATE);
    updateWindowCornerRegion();
    if (m_renderTarget) {
        m_renderTarget->SetDpi(96.0f, 96.0f);
        const UINT32 maxRt = (std::max)(256u, m_renderTarget->GetMaximumBitmapSize());
        const UINT32 rtW = (std::min)(static_cast<UINT32>((std::max)(1, finalW)), maxRt);
        const UINT32 rtH = (std::min)(static_cast<UINT32>((std::max)(1, finalH)), maxRt);
        const D2D1_SIZE_U curPx = m_renderTarget->GetPixelSize();
        if (curPx.width != rtW || curPx.height != rtH) {
            resizeRenderTarget(rtW, rtH);
        }
    }
    // 滚轮缩放动画收敛交回原窗口前，按终态分辨率同步升级/调整 D2D 纹理，杜绝放大后仍拉伸旧 LOD 模糊纹理
    syncUploadedTextureResolutionIfNeeded(finalW, finalH);
    if (updateHudBadge) {
        const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
        showTransientHudBadge(
            PinZoomPolicy::formatPinZoomHudText(clamped, m_origWidth, m_origHeight, m_zoomFineMode, static_cast<float>(finalW), m_dpiScale, finePrefix),
            m_zoomFineMode ? 1000u : 800u,
            /*triggerInvalidate=*/false);
    }
    render();

    // 2. 零闪烁原子交接：原 PinWindow 瞬时恢复真实不透明度，紧接着隐藏舞台并启动 2.5s 闲置自动回收
    if (wasStageActive) {
        applyLayeredOpacity();
        if (m_zoomStage) {
            m_zoomStage->hideKeepWarm();
        }
        SetTimer(m_hwnd, kTimerIdZoomStageIdleRelease, 2500, nullptr);
    }
    PinSessionStore::instance().scheduleSave();
}

void PinWindow::stopZoomAnimation(bool renderFinalSharpness, bool snapToTarget) {
    const bool wasAnimating = m_zoomAnimating;
    const bool wasStageActive = m_zoomStageActive;
    if (!wasAnimating && !wasStageActive) {
        if (m_zoomTimerPeriod) {
            m_zoomTimerPeriod->release();
        }
        return;
    }

    if (renderFinalSharpness && m_hwnd && IsWindow(m_hwnd) && !m_folded) {
        finishZoomAnimationAtScale(
            snapToTarget ? m_zoomTargetScale : m_zoomCurScale,
            /*updateHudBadge=*/true);
        return;
    }

    m_zoomAnimating = false;
    m_zoomStageActive = false;
    m_zoomLastQpc = 0;

    if (m_zoomTimerPeriod) {
        m_zoomTimerPeriod->release();
    }
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdZoomAnim);
    }

    if (wasStageActive) {
        if (m_hwnd && IsWindow(m_hwnd) && !m_folded && m_origWidth > 0 && m_origHeight > 0) {
            // 先把原窗口同步至舞台当前实时位置与尺寸，确保紧随其后的 rotate/toggleFold 等能读到精准坐标
            constexpr int64_t kMaxSafeWindowDim = 32000;
            const double clamped = std::clamp(m_zoomCurScale, 0.1, 5.0);
            const int curW = static_cast<int>(std::clamp(
                static_cast<int64_t>(std::llround(static_cast<double>(m_origWidth) * clamped)),
                int64_t{1}, kMaxSafeWindowDim));
            const int curH = static_cast<int>(std::clamp(
                static_cast<int64_t>(std::llround(static_cast<double>(m_origHeight) * clamped)),
                int64_t{1}, kMaxSafeWindowDim));
            const int curLeft = static_cast<int>(std::llround(m_zoomCurLeft));
            const int curTop = static_cast<int>(std::llround(m_zoomCurTop));
            m_scale = static_cast<float>(clamped);
            SetWindowPos(
                m_hwnd, nullptr, curLeft, curTop, curW, curH,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW);
            applyLayeredOpacity();
        }
        if (m_zoomStage) {
            m_zoomStage->hideKeepWarm();
        }
        if (m_hwnd && IsWindow(m_hwnd)) {
            SetTimer(m_hwnd, kTimerIdZoomStageIdleRelease, 2500, nullptr);
        }
    }
}

void PinWindow::syncUploadedTextureResolutionIfNeeded(int targetW, int targetH) {
    if (m_folded || m_uploadedBitmapWidth <= 0 || m_uploadedBitmapHeight <= 0 ||
        m_origWidth <= 0 || m_origHeight <= 0) {
        return;
    }
    const bool needsHigherRes = shouldUpgradePinUploadedTexture(
        m_origWidth, m_origHeight,
        m_uploadedBitmapWidth, m_uploadedBitmapHeight,
        targetW, targetH, m_scale);
    const bool canShrinkToLod = shouldDownscalePinToLod(
        m_origWidth, m_origHeight,
        m_uploadedBitmapWidth, m_uploadedBitmapHeight,
        m_scale);
    if (needsHigherRes || canShrinkToLod) {
        createRenderResources(activeDisplayImage());
    }
}

void PinWindow::applyScaleAtAnchor(
    float newScale,
    POINT anchorScreenPt,
    float relX,
    float relY,
    bool finalFrame) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_folded) return;
    constexpr int64_t kMaxSafeWindowDim = PinInteractionConstants::kMaxPinWindowDimension;
    const float minScale = (std::min)(PinInteractionConstants::kMinPinScale,
        static_cast<float>(kMaxSafeWindowDim) / (std::max)({1, m_origWidth, m_origHeight}));
    const float clamped = std::clamp(newScale, minScale, PinInteractionConstants::kMaxPinScale);
    const int64_t scaledW64 = std::clamp(
        static_cast<int64_t>(std::llround(static_cast<double>(m_origWidth) * clamped)),
        int64_t{1}, kMaxSafeWindowDim);
    const int64_t scaledH64 = std::clamp(
        static_cast<int64_t>(std::llround(static_cast<double>(m_origHeight) * clamped)),
        int64_t{1}, kMaxSafeWindowDim);
    const int newW = static_cast<int>(scaledW64);
    const int newH = static_cast<int>(scaledH64);

    const int newLeft = anchorScreenPt.x - static_cast<int>(std::llround(static_cast<double>(newW) * relX));
    const int newTop = anchorScreenPt.y - static_cast<int>(std::llround(static_cast<double>(newH) * relY));

    m_scale = clamped;
    SetWindowPos(
        m_hwnd, nullptr, newLeft, newTop, newW, newH,
        SWP_NOZORDER | SWP_NOACTIVATE | (finalFrame || m_resizeDrag.active() ? 0u : SWP_NOREDRAW));

    // A rounded card's window region clips any newly exposed pixels during a live drag.
    if (finalFrame || (m_resizeDrag.active() && m_cardCornerRadius > 0.5f)) {
        updateWindowCornerRegion();
    }
    if (m_renderTarget) {
        m_renderTarget->SetDpi(96.0f, 96.0f);
        const UINT32 maxRt = (std::max)(256u, m_renderTarget->GetMaximumBitmapSize());
        const UINT32 rtW = (std::min)(static_cast<UINT32>((std::max)(1, newW)), maxRt);
        const UINT32 rtH = (std::min)(static_cast<UINT32>((std::max)(1, newH)), maxRt);
        const D2D1_SIZE_U curPx = m_renderTarget->GetPixelSize();
        if (curPx.width != rtW || curPx.height != rtH) {
            resizeRenderTarget(rtW, rtH);
        }
    }
    if (finalFrame) {
        syncUploadedTextureResolutionIfNeeded(newW, newH);
    }
    // 消除双重重绘：triggerInvalidate=false，仅由下方单次 render() 呈现
    const bool fineHud = !m_resizeDrag.active() && m_zoomFineMode;
    const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
    showTransientHudBadge(
        PinZoomPolicy::formatPinZoomHudText(m_scale, m_origWidth, m_origHeight, fineHud, static_cast<float>(newW), m_dpiScale, finePrefix),
        fineHud ? 1000u : 800u,
        /*triggerInvalidate=*/false);
    render();
}

void PinWindow::stepZoomAnimation() {
    if (!m_zoomAnimating || !m_hwnd || !IsWindow(m_hwnd) || m_folded) {
        stopZoomAnimation(false);
        return;
    }

    constexpr double kZoomDamping = 16.5;
    constexpr double kLogConvergeEps = 0.0018;
    constexpr double kMinScale = 0.1;
    constexpr double kMaxScale = 5.0;
    constexpr double kMaxSafeWindowDim = 32000.0;

    LARGE_INTEGER nowQpc{}, freqQpc{};
    QueryPerformanceCounter(&nowQpc);
    QueryPerformanceFrequency(&freqQpc);
    double dt = 0.008;
    if (m_zoomLastQpc > 0 && freqQpc.QuadPart > 0) {
        const double rawDt = static_cast<double>(nowQpc.QuadPart - m_zoomLastQpc) /
                             static_cast<double>(freqQpc.QuadPart);
        dt = std::clamp(rawDt, 0.0005, 0.045);
    }
    m_zoomLastQpc = nowQpc.QuadPart;

    // 对数空间指数阻尼平滑：放大到 500% 与缩小到 10% 视觉变焦速率绝对恒定匀称
    const double logCur = std::log((std::max)(0.05, m_zoomCurScale));
    const double logDst = std::log((std::max)(0.05, m_zoomTargetScale));
    const double logDiff = logDst - logCur;
    if (std::abs(logDiff) <= kLogConvergeEps) {
        finishZoomAnimationAtScale(m_zoomTargetScale, /*updateHudBadge=*/true);
        return;
    }

    const double alpha = 1.0 - std::exp(-dt * kZoomDamping);
    const double nextScale = std::clamp(std::exp(logCur + logDiff * alpha), kMinScale, kMaxScale);
    const double nextW = std::clamp(static_cast<double>(m_origWidth) * nextScale, 1.0, kMaxSafeWindowDim);
    const double nextH = std::clamp(static_cast<double>(m_origHeight) * nextScale, 1.0, kMaxSafeWindowDim);
    const double nextLeft = m_zoomAnchorX - nextW * m_zoomAnchorRelX;
    const double nextTop = m_zoomAnchorY - nextH * m_zoomAnchorRelY;

    m_zoomCurScale = nextScale;
    m_zoomCurLeft = nextLeft;
    m_zoomCurTop = nextTop;
    m_scale = static_cast<float>(nextScale);

    if (m_zoomStageActive && m_zoomStage && m_zoomStage->isActive()) {
        const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
        m_hudBadgeText = PinZoomPolicy::formatPinZoomHudText(
            nextScale, m_origWidth, m_origHeight, m_zoomFineMode, static_cast<float>(nextW), m_dpiScale, finePrefix);
        m_hudBadgeUntilTick = GetTickCount64() + (m_zoomFineMode ? 1000ULL : 800ULL);
        renderCurrentZoomStageFrame();
        return;
    }

    applyScaleAtAnchor(
        m_scale,
        POINT{static_cast<LONG>(std::llround(m_zoomAnchorX)),
              static_cast<LONG>(std::llround(m_zoomAnchorY))},
        static_cast<float>(m_zoomAnchorRelX),
        static_cast<float>(m_zoomAnchorRelY),
        /*finalFrame=*/false);
}

void PinWindow::setScale(float scale, bool fineMode, bool preserveOrigin) {
    stopZoomAnimation(false);
    m_directZoomAnchor.reset();
    const float clamped = std::clamp(scale, static_cast<float>(PinZoomPolicy::kMinScale), static_cast<float>(PinZoomPolicy::kMaxScale));
    const bool changed = std::abs(clamped - m_scale) > 0.0005f;
    m_scale = clamped;
    m_zoomCurScale = static_cast<double>(clamped);
    m_zoomTargetScale = static_cast<double>(clamped);
    m_zoomFineMode = fineMode;
    if (m_hwnd) {
        if (m_folded) {
            return;
        }
        const int w = (std::max)(1, static_cast<int>(std::llround(static_cast<double>(m_origWidth) * m_scale)));
        const int h = (std::max)(1, static_cast<int>(std::llround(static_cast<double>(m_origHeight) * m_scale)));
        const bool isVisible = IsWindowVisible(m_hwnd) != FALSE;

        RECT curRc{};
        const bool haveRect = GetWindowRect(m_hwnd, &curRc) != FALSE;
        UINT swpFlags = SWP_NOZORDER | SWP_NOACTIVATE;
        int targetLeft = 0;
        int targetTop = 0;

        if (!isVisible || preserveOrigin || !haveRect) {
            swpFlags |= SWP_NOMOVE;
        } else {
            const PinZoomAnchorMode anchorMode = configuredZoomAnchorMode();
            POINT cursorPt{};
            const bool hasCursorPt =
                (anchorMode == PinZoomAnchorMode::Cursor) &&
                (GetCursorPos(&cursorPt) != FALSE);
            HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
            const RECT workRc = tools3000::core::dpi::workArea(mon);
            const PinZoomPolicy::PinDirectZoomRect workRect{
                workRc.left, workRc.top, workRc.right - workRc.left, workRc.bottom - workRc.top};
            const PinZoomPolicy::PinDirectZoomRect curWinRect{
                curRc.left, curRc.top, curRc.right - curRc.left, curRc.bottom - curRc.top};
            const PinZoomPolicy::PinScaledOrigin origin = PinZoomPolicy::computeScaledWindowOriginForMode(
                anchorMode,
                curWinRect,
                w,
                h,
                static_cast<double>(cursorPt.x),
                static_cast<double>(cursorPt.y),
                hasCursorPt,
                &workRect);
            targetLeft = origin.left;
            targetTop = origin.top;
            if (targetLeft == curRc.left && targetTop == curRc.top) {
                swpFlags |= SWP_NOMOVE;
            }
        }

        SetWindowPos(m_hwnd, nullptr, targetLeft, targetTop, w, h, swpFlags);
        if ((swpFlags & SWP_NOMOVE) == 0) {
            m_zoomCurLeft = static_cast<double>(targetLeft);
            m_zoomCurTop = static_cast<double>(targetTop);
        } else if (haveRect) {
            m_zoomCurLeft = static_cast<double>(curRc.left);
            m_zoomCurTop = static_cast<double>(curRc.top);
        }
        updateWindowCornerRegion();

        resizeRenderTarget(w, h);
        syncUploadedTextureResolutionIfNeeded(w, h);
        if (changed && isVisible) {
            const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
            showTransientHudBadge(
                PinZoomPolicy::formatPinZoomHudText(m_scale, m_origWidth, m_origHeight, fineMode, static_cast<float>(w), m_dpiScale, finePrefix),
                fineMode ? 1000u : 800u,
                /*triggerInvalidate=*/false);
        }
        render();
    }
    if (changed) PinSessionStore::instance().scheduleSave();
}

} // namespace tools3000::capture
