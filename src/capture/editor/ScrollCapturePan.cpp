// ─────────────────────────────────────────────────────────────────────────────
// ScrollCapturePan.cpp — 统一工作调度、会话内热切方向、双通道横向自动滚动、
//                        全向/横向撤销接入与 4 边 1:1 高清裁切源带提取
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/editor/ScrollCapture.h"
#include "capture/editor/ScrollCaptureStorage.h"
#include "capture/editor/ScrollPanCanvas.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"

#include <dwmapi.h>
#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <chrono>
#include <cmath>
#include <fstream>
#include <limits>
#include <system_error>

namespace tools3000::capture {

namespace {

constexpr int kPanWideFilmstripMaxW = 1600;
constexpr int kPanWideFilmstripMaxH = 720;

ScrollMode normalizeDirectionMode(ScrollMode m) noexcept {
    return (m == ScrollMode::Manual) ? ScrollMode::Auto : m;
}

bool sendHorizontalWheelInput(int wheelUnits) noexcept {
    INPUT input{};
    input.type = INPUT_MOUSE;
    input.mi.dwFlags = MOUSEEVENTF_HWHEEL;
    input.mi.mouseData = static_cast<DWORD>(wheelUnits);
    input.mi.dwExtraInfo = kScrollCaptureWheelExtraTag;
    return SendInput(1, &input, sizeof(INPUT)) == 1;
}

bool sendShiftWheelHorizontalRightInput(int wheelUnits) noexcept {
    const bool shiftAlreadyDown = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
    struct ShiftReleaseGuard {
        bool needRelease = false;
        ~ShiftReleaseGuard() {
            if (!needRelease) return;
            INPUT up{};
            up.type = INPUT_KEYBOARD;
            up.ki.wVk = VK_SHIFT;
            up.ki.dwFlags = KEYEVENTF_KEYUP;
            up.ki.dwExtraInfo = kScrollCaptureWheelExtraTag;
            SendInput(1, &up, sizeof(INPUT));
        }
    } guard{!shiftAlreadyDown};

    if (!shiftAlreadyDown) {
        INPUT down{};
        down.type = INPUT_KEYBOARD;
        down.ki.wVk = VK_SHIFT;
        down.ki.dwExtraInfo = kScrollCaptureWheelExtraTag;
        if (SendInput(1, &down, sizeof(INPUT)) != 1) {
            guard.needRelease = false;
            return false;
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(12));
    }

    INPUT wheel{};
    wheel.type = INPUT_MOUSE;
    wheel.mi.dwFlags = MOUSEEVENTF_WHEEL;
    wheel.mi.mouseData = static_cast<DWORD>(-std::abs(wheelUnits));
    wheel.mi.dwExtraInfo = kScrollCaptureWheelExtraTag;
    const bool ok = (SendInput(1, &wheel, sizeof(INPUT)) == 1);
    if (!shiftAlreadyDown) {
        std::this_thread::sleep_for(std::chrono::milliseconds(12));
    }
    return ok;
}

cv::Mat buildPanFilmstripBgra(const cv::Mat& image, cv::Mat& outPreviewBgr) {
    if (image.empty() || image.cols <= 0 || image.rows <= 0) {
        return {};
    }
    const bool isWide = (image.cols > image.rows);
    const double maxW = isWide ? static_cast<double>(kPanWideFilmstripMaxW) : 420.0;
    const double maxH = isWide ? static_cast<double>(kPanWideFilmstripMaxH) : 6144.0;
    const double ratio = (std::min)({1.0, maxW / image.cols, maxH / image.rows});
    const int dstW = (std::max)(1, cvRound(image.cols * ratio));
    const int dstH = (std::max)(1, cvRound(image.rows * ratio));
    cv::resize(image, outPreviewBgr, {dstW, dstH}, 0, 0, cv::INTER_AREA);
    cv::Mat strip;
    if (outPreviewBgr.channels() == 4) {
        strip = outPreviewBgr.clone();
    } else if (outPreviewBgr.channels() == 3) {
        cv::cvtColor(outPreviewBgr, strip, cv::COLOR_BGR2BGRA);
    } else {
        cv::cvtColor(outPreviewBgr, strip, cv::COLOR_GRAY2BGRA);
    }
    return strip;
}

}  // namespace

void ScrollCapture::setPendingCropRows(int topRow, int bottomRow) noexcept {
    m_pendingCropTopRow.store((std::max)(0, topRow), std::memory_order_release);
    m_pendingCropBottomRow.store((std::max)(0, bottomRow), std::memory_order_release);
}

std::pair<int, int> ScrollCapture::pendingCropRows() const noexcept {
    return {
        m_pendingCropTopRow.load(std::memory_order_acquire),
        m_pendingCropBottomRow.load(std::memory_order_acquire)
    };
}

void ScrollCapture::setPendingCropRect(int topRow, int bottomRow, int leftCol, int rightCol) noexcept {
    m_pendingCropTopRow.store((std::max)(0, topRow), std::memory_order_release);
    m_pendingCropBottomRow.store((std::max)(0, bottomRow), std::memory_order_release);
    m_pendingCropLeftCol.store((std::max)(0, leftCol), std::memory_order_release);
    m_pendingCropRightCol.store((std::max)(0, rightCol), std::memory_order_release);
}

ScrollCropRect ScrollCapture::pendingCropRect() const noexcept {
    return ScrollCropRect{
        m_pendingCropTopRow.load(std::memory_order_acquire),
        m_pendingCropBottomRow.load(std::memory_order_acquire),
        m_pendingCropLeftCol.load(std::memory_order_acquire),
        m_pendingCropRightCol.load(std::memory_order_acquire)
    };
}

bool ScrollCapture::switchDirection(ScrollMode targetMode, bool* outCanvasWasReset) {
    if (outCanvasWasReset) *outCanvasWasReset = false;
    if (!m_running.load(std::memory_order_acquire)) {
        return false;
    }
    const ScrollMode normalizedTarget = normalizeDirectionMode(targetMode);
    const ScrollMode normalizedCurrent = normalizeDirectionMode(m_mode.load(std::memory_order_acquire));
    if (normalizedTarget == normalizedCurrent) {
        return false;
    }

    // 切换方向瞬间立即停止任何自动滚动并切回手动就绪态，保持零闪烁与零光标抢夺
    m_autoScrolling.store(false, std::memory_order_release);
    m_pausedByUserWheel.store(false, std::memory_order_release);
    m_runtimeState.store(ScrollRuntimeState::PausedManual, std::memory_order_release);
    m_overlapLost.store(false, std::memory_order_release);
    m_lastTooFastTickMs.store(0, std::memory_order_release);

    const bool hadMultiFrames = (m_frameCount.load(std::memory_order_acquire) > 1);
    if (outCanvasWasReset) *outCanvasWasReset = hadMultiFrames;

    {
        std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
        m_mode.store(normalizedTarget, std::memory_order_release);
        m_options.mode = normalizedTarget;
        clearStorage();
        m_lastFrame.release();
        m_terminalError.clear();
        m_frameCount.store(0, std::memory_order_release);
        m_panUndoRequested.store(0, std::memory_order_release);
        m_panCanUndo.store(false, std::memory_order_release);
        m_directionGen.fetch_add(1, std::memory_order_acq_rel);
    }
    m_panUndoCv.notify_all();

    LOG_INFO("长截图会话内热切换方向: mode={}, resetCanvas={}",
             normalizedTarget == ScrollMode::Horizontal ? "Horizontal" :
             normalizedTarget == ScrollMode::FreePan ? "FreePan" : "Vertical",
             hadMultiFrames ? 1 : 0);
    return true;
}

void ScrollCapture::workerLoop() {
    std::string error;
    while (m_running.load(std::memory_order_acquire)) {
        const std::uint64_t gen = m_directionGen.load(std::memory_order_acquire);
        const ScrollMode curMode = m_mode.load(std::memory_order_acquire);
        error.clear();
        if (curMode == ScrollMode::Horizontal || curMode == ScrollMode::FreePan) {
            panCaptureLoop(gen, error);
        } else {
            autoScrollLoop(gen, error);
        }
        // 若仅因实时切换方向而退出子循环，则零停顿进入新方向工作循环，不触发结束回调
        if (m_running.load(std::memory_order_acquire) &&
            m_directionGen.load(std::memory_order_acquire) != gen) {
            continue;
        }
        break;
    }

    m_autoScrolling.store(false, std::memory_order_release);
    m_running.store(false, std::memory_order_release);
    m_runtimeState.store(ScrollRuntimeState::Idle, std::memory_order_release);
    m_panCanUndo.store(false, std::memory_order_release);
    m_panUndoCv.notify_all();
    deliverCompletion(error);
    m_workerInLoop.store(false, std::memory_order_release);
}

void ScrollCapture::panCaptureLoop(std::uint64_t directionGen, std::string& outError) {
    tools3000::core::TraceId::Scope scope;
    const bool isMemoryBackend =
        (m_captureBackend && isSyntheticMemoryBackendId(m_captureBackend->info().id));

    auto stillInDirection = [&]() -> bool {
        return m_running.load(std::memory_order_acquire) &&
               m_directionGen.load(std::memory_order_acquire) == directionGen;
    };

    auto sleepInterruptible = [&](int totalMs, ScrollRuntimeState expectedState) {
        std::unique_lock<std::mutex> ul(m_panUndoMutex);
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds((std::max)(1, totalMs));
        m_panUndoCv.wait_until(ul, deadline, [&]() {
            return !stillInDirection() ||
                   m_panUndoRequested.load(std::memory_order_acquire) > 0 ||
                   m_runtimeState.load(std::memory_order_acquire) != expectedState;
        });
    };

    auto publishCanvasImage = [&](const cv::Mat& image, int newFrameCount, bool canUndoNow) {
        if (image.empty()) return;
        cv::Mat previewBgr;
        cv::Mat strip = buildPanFilmstripBgra(image, previewBgr);
        ScrollProgressCallback progress;
        {
            std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
            m_segments.assign(1, image);
            m_segmentWidth.store(image.cols, std::memory_order_release);
            m_totalRows.store(image.rows, std::memory_order_release);
            m_segmentType = image.type();
            m_segmentBytes = m_residentSegmentBytes = image.total() * image.elemSize();
            m_filmstripBgra = std::move(strip);
            m_filmstripSegEndRows.assign(1, m_filmstripBgra.rows);
            ++m_filmstripRevision;
            m_panCanUndo.store(canUndoNow, std::memory_order_release);
            // 夹紧已存在的四边裁切边界防止回退后越界
            const int curT = m_pendingCropTopRow.load(std::memory_order_acquire);
            const int curB = m_pendingCropBottomRow.load(std::memory_order_acquire);
            const int curL = m_pendingCropLeftCol.load(std::memory_order_acquire);
            const int curR = m_pendingCropRightCol.load(std::memory_order_acquire);
            if (curT > 0 || curB > 0 || curL > 0 || curR > 0) {
                const int minH = (std::min)(24, image.rows);
                const int minW = (std::min)(24, image.cols);
                int nB = (curB > 0) ? std::clamp(curB, minH, image.rows) : image.rows;
                int nT = std::clamp(curT, 0, (std::max)(0, nB - minH));
                int nR = (curR > 0) ? std::clamp(curR, minW, image.cols) : image.cols;
                int nL = std::clamp(curL, 0, (std::max)(0, nR - minW));
                if (nT == 0 && nB >= image.rows && nL == 0 && nR >= image.cols) {
                    setPendingCropRect(0, 0, 0, 0);
                } else {
                    setPendingCropRect(nT, nB, nL, nR);
                }
            }
            progress = m_progressCb;
        }
        if (progress && !previewBgr.empty()) {
            progress(previewBgr, newFrameCount);
        }
    };

    try {
        ScrollPanCanvas canvas;
        if (!isMemoryBackend) {
            DwmFlush();
            std::this_thread::sleep_for(std::chrono::milliseconds(55));
        }

        const bool horizontal = (m_mode.load(std::memory_order_acquire) == ScrollMode::Horizontal);
        const int limit = (std::max)(1, m_options.maxFrames);
        int failures = 0;

        // 双通道横向自动滚动状态：通道 1 (MOUSEEVENTF_HWHEEL) 优先；
        // 若前 2 步无位移则自动降级至通道 2 (Shift + MOUSEEVENTF_WHEEL)；连续 3 步无位移自动停靠 HoldAtBottom
        bool useShiftWheelFallback = false;
        bool channel1EverMoved = false;
        int autoUnchangedSteps = 0;
        int autoConsecutiveLost = 0;
        uint64_t lastLostLogTickMs = 0;

        auto syncPanRadar = [&](bool extendedEdgeFlash) {
            const cv::Mat& img = canvas.image();
            const cv::Size fsz = canvas.frameSize();
            if (img.empty() || fsz.width <= 0 || fsz.height <= 0) return;
            const cv::Point pos = canvas.currentPosition();
            updatePanRadar(img.cols, img.rows, pos.x, pos.y, fsz.width, fsz.height, extendedEdgeFlash);
        };

        auto processPendingUndo = [&]() -> bool {
            const int req = m_panUndoRequested.exchange(0, std::memory_order_acq_rel);
            if (req <= 0) return false;
            bool ok = false;
            for (int i = 0; i < req; ++i) {
                if (canvas.undoLast(&m_captureMutex)) {
                    ok = true;
                }
            }
            if (ok) {
                int prevCount = m_frameCount.load(std::memory_order_acquire);
                const int nextCount = (std::max)(1, prevCount - 1);
                m_frameCount.store(nextCount, std::memory_order_release);
                m_overlapLost.store(false, std::memory_order_release);
                m_lastTooFastTickMs.store(0, std::memory_order_release);
                publishCanvasImage(canvas.image(), nextCount, canvas.canUndo());
                syncPanRadar(false);
            } else {
                m_panCanUndo.store(canvas.canUndo(), std::memory_order_release);
            }
            {
                std::lock_guard<std::mutex> ul(m_panUndoMutex);
                m_panUndoLastResult = ok;
                ++m_panUndoSeq;
            }
            m_panUndoCv.notify_all();
            return true;
        };

        auto consumeFrame = [&](const cv::Mat& frame) -> ScrollPanCanvas::Result {
            auto result = canvas.add(frame, horizontal, m_options.maxOutputBytes,
                                     &m_captureMutex, /*reportRelocated=*/true);
            m_panStickyLeftCols.store(canvas.stickyLeftCols(), std::memory_order_release);
            m_panStickyTopRows.store(canvas.stickyTopRows(), std::memory_order_release);
            if (result == ScrollPanCanvas::Result::Lost) {
                m_overlapLost.store(true, std::memory_order_release);
                const uint64_t nowMs = GetTickCount64();
                m_lastTooFastTickMs.store(nowMs, std::memory_order_release);
                if (nowMs >= lastLostLogTickMs + 1200ULL) {
                    lastLostLogTickMs = nowMs;
                    LOG_DEBUG("ScrollPan overlap lost: mode={}, frames={}, canvas={}x{}",
                              horizontal ? "Horizontal" : "FreePan",
                              m_frameCount.load(std::memory_order_acquire),
                              canvas.image().cols, canvas.image().rows);
                }
            } else if (result == ScrollPanCanvas::Result::Relocated) {
                // 纯画布内回看重定位：First-Write-Wins 已保护像素、零冗余撤销点，仅实时更新视口雷达
                m_overlapLost.store(false, std::memory_order_release);
                m_lastTooFastTickMs.store(0, std::memory_order_release);
                syncPanRadar(false);
            } else if (result == ScrollPanCanvas::Result::Updated) {
                m_overlapLost.store(false, std::memory_order_release);
                m_lastTooFastTickMs.store(0, std::memory_order_release);
                const int count = m_frameCount.fetch_add(1, std::memory_order_acq_rel) + 1;
                publishCanvasImage(canvas.image(), count, canvas.canUndo());
                syncPanRadar(canvas.lastAddExtendedEdge());
                if (count > 1) {
                    LOG_DEBUG("ScrollPan stitched: mode={}, frames={}, canvas={}x{}, stickyL={}, stickyT={}",
                              horizontal ? "Horizontal" : "FreePan", count,
                              canvas.image().cols, canvas.image().rows,
                              canvas.stickyLeftCols(), canvas.stickyTopRows());
                }
                if (count >= limit) {
                    m_autoScrolling.store(false, std::memory_order_release);
                    if (m_options.interactiveHoldAtBottom) {
                        m_runtimeState.store(ScrollRuntimeState::HoldAtBottom, std::memory_order_release);
                    } else {
                        m_running.store(false, std::memory_order_release);
                    }
                }
            } else if (result == ScrollPanCanvas::Result::Limit) {
                if (canvas.image().empty() || !m_options.interactiveHoldAtBottom) {
                    outError = tools3000::core::trUtf8Cstr("已达到图像大小上限", "Image size limit reached");
                    m_running.store(false, std::memory_order_release);
                } else {
                    m_autoScrolling.store(false, std::memory_order_release);
                    m_runtimeState.store(ScrollRuntimeState::HoldAtBottom, std::memory_order_release);
                }
            } else if (result == ScrollPanCanvas::Result::Unchanged) {
                m_overlapLost.store(false, std::memory_order_release);
            }
            return result;
        };

        // 首帧立即点亮胶片预览舱与实时尺寸计数器
        if (stillInDirection()) {
            auto first = captureRegion(m_options.captureRect);
            if (!first.empty()) {
                (void)consumeFrame(first);
            }
        }

        while (stillInDirection()) {
            if (processPendingUndo()) {
                continue;
            }

            const ScrollRuntimeState state = m_runtimeState.load(std::memory_order_acquire);

            // 分支 1：横向双通道自动向右滚动模式
            if (horizontal && state == ScrollRuntimeState::AutoScrolling) {
                if (m_frameCount.load(std::memory_order_acquire) >= limit) {
                    m_autoScrolling.store(false, std::memory_order_release);
                    if (m_options.interactiveHoldAtBottom) {
                        ScrollRuntimeState expected = ScrollRuntimeState::AutoScrolling;
                        m_runtimeState.compare_exchange_strong(expected, ScrollRuntimeState::HoldAtBottom,
                                                               std::memory_order_acq_rel, std::memory_order_acquire);
                        continue;
                    }
                    m_running.store(false, std::memory_order_release);
                    break;
                }

                if (!isMemoryBackend) {
                    const RECT r = m_options.captureRect;
                    const int capW = (std::max)(1L, r.right - r.left);
                    const int capH = (std::max)(1L, r.bottom - r.top);
                    const int inset = (std::min)(12, (std::min)(capW, capH) / 6);
                    const int stickyL = std::clamp(canvas.stickyLeftCols(), 0, (capW * 55) / 100);
                    const int stickyT = std::clamp(canvas.stickyTopRows(), 0, (capH * 55) / 100);
                    const int safeX = r.left + std::clamp((std::max)(stickyL + 40, (capW * 60) / 100), inset, (std::max)(inset, capW - inset));
                    const int safeY = r.top + std::clamp((std::max)(stickyT + 30, capH / 2), inset, (std::max)(inset, capH - inset));

                    POINT cur{};
                    if (GetCursorPos(&cur)) {
                        const bool insideCapture = (cur.x >= r.left + inset && cur.x <= r.right - inset &&
                                                    cur.y >= r.top + inset && cur.y <= r.bottom - inset);
                        const bool inUiZone = (m_options.isUiHotZone && m_options.isUiHotZone(cur));
                        if (m_resumeNudgeCursor.exchange(false, std::memory_order_acq_rel) &&
                            (!insideCapture || inUiZone)) {
                            POINT targetPt{safeX, safeY};
                            if (m_options.isUiHotZone && m_options.isUiHotZone(targetPt)) {
                                POINT altPt{r.left + capW / 2, r.top + (capH * 35) / 100};
                                if (!m_options.isUiHotZone(altPt)) targetPt = altPt;
                            }
                            SetCursorPos(targetPt.x, targetPt.y);
                            std::this_thread::sleep_for(std::chrono::milliseconds(35));
                            cur = targetPt;
                        }
                        if (m_options.isUiHotZone && m_options.isUiHotZone(cur)) {
                            sleepInterruptible(80, ScrollRuntimeState::AutoScrolling);
                            continue;
                        }
                    }

                    const ScrollSpeedProfile sp = speedProfileFor(scrollSpeedPreset(), m_options.scrollDelayMs);
                    const int notches = (capW < 420 || autoConsecutiveLost > 0) ? 1 : (std::min)(2, sp.maxWheelNotches);
                    const int hUnits = notches * WHEEL_DELTA;
                    const bool sent = useShiftWheelFallback
                        ? sendShiftWheelHorizontalRightInput(hUnits)
                        : sendHorizontalWheelInput(+hUnits);
                    if (!sent) {
                        LOG_WARN("横向自动滚动输入失败: error={}", GetLastError());
                        m_autoScrolling.store(false, std::memory_order_release);
                        ScrollRuntimeState expected = ScrollRuntimeState::AutoScrolling;
                        m_runtimeState.compare_exchange_strong(expected, ScrollRuntimeState::HoldAtBottom,
                                                               std::memory_order_acq_rel, std::memory_order_acquire);
                        continue;
                    }

                    sleepInterruptible(sp.delayMs, ScrollRuntimeState::AutoScrolling);
                    if (!stillInDirection()) break;
                    if (m_runtimeState.load(std::memory_order_acquire) != ScrollRuntimeState::AutoScrolling) {
                        continue;
                    }
                }

                auto frame = captureRegion(m_options.captureRect);
                if (!stillInDirection()) break;
                if (m_runtimeState.load(std::memory_order_acquire) != ScrollRuntimeState::AutoScrolling) {
                    continue;
                }
                if (frame.empty()) {
                    if (++failures >= 5) {
                        outError = tools3000::core::trUtf8Cstr("屏幕捕获失败", "Screen capture failed");
                        m_running.store(false, std::memory_order_release);
                        break;
                    }
                    continue;
                }
                failures = 0;

                const auto res = consumeFrame(frame);
                if (res == ScrollPanCanvas::Result::Updated) {
                    autoUnchangedSteps = 0;
                    autoConsecutiveLost = 0;
                    if (!useShiftWheelFallback) {
                        channel1EverMoved = true;
                    }
                } else if (res == ScrollPanCanvas::Result::Lost) {
                    autoUnchangedSteps = 0;
                    if (++autoConsecutiveLost >= 6) {
                        LOG_WARN("Horizontal auto-scroll paused after consecutive overlap losses");
                        m_autoScrolling.store(false, std::memory_order_release);
                        autoConsecutiveLost = 0;
                        ScrollRuntimeState expected = ScrollRuntimeState::AutoScrolling;
                        m_runtimeState.compare_exchange_strong(expected, ScrollRuntimeState::PausedManual,
                                                               std::memory_order_acq_rel, std::memory_order_acquire);
                    }
                } else if (res == ScrollPanCanvas::Result::Unchanged) {
                    autoConsecutiveLost = 0;
                    ++autoUnchangedSteps;
                    if (!isMemoryBackend && !useShiftWheelFallback && !channel1EverMoved && autoUnchangedSteps >= 2) {
                        LOG_INFO("横向自动滚动主通道未响应，自动切换至 Shift+滚轮 兼容通道");
                        useShiftWheelFallback = true;
                        autoUnchangedSteps = 0;
                        continue;
                    }
                    const int stopThreshold = isMemoryBackend ? 2 : 3;
                    if (autoUnchangedSteps >= stopThreshold) {
                        LOG_INFO("横向自动滚动已到达右边界, frame={}", m_frameCount.load(std::memory_order_acquire));
                        m_autoScrolling.store(false, std::memory_order_release);
                        autoUnchangedSteps = 0;
                        if (m_options.interactiveHoldAtBottom) {
                            ScrollRuntimeState expected = ScrollRuntimeState::AutoScrolling;
                            m_runtimeState.compare_exchange_strong(expected, ScrollRuntimeState::HoldAtBottom,
                                                                   std::memory_order_acq_rel, std::memory_order_acquire);
                            continue;
                        }
                        m_running.store(false, std::memory_order_release);
                        break;
                    }
                }
                continue;
            }

            // 分支 2：手动平移 / 水平滚动实时抓帧轮询（PausedManual / HoldAtBottom / FreePan 全程保持就绪！）
            autoUnchangedSteps = 0;
            autoConsecutiveLost = 0;
            const auto started = std::chrono::steady_clock::now();
            auto frame = captureRegion(m_options.captureRect);
            if (!stillInDirection()) break;
            if (frame.empty()) {
                if (++failures >= 5) {
                    outError = tools3000::core::trUtf8Cstr("屏幕捕获失败", "Screen capture failed");
                    m_running.store(false, std::memory_order_release);
                    break;
                }
            } else {
                failures = 0;
                (void)consumeFrame(frame);
            }
            const auto speed = scrollSpeedPreset();
            const int interval = isMemoryBackend ? 10 :
                                 (speed == ScrollSpeedPreset::Fast ? 40 :
                                  speed == ScrollSpeedPreset::Slow ? 90 : 55);
            const auto elapsed = static_cast<int>(
                std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - started).count());
            if (interval > elapsed) {
                sleepInterruptible(interval - elapsed, state);
            }
        }
    } catch (const std::exception& e) {
        m_running.store(false, std::memory_order_release);
        outError = e.what();
    } catch (...) {
        m_running.store(false, std::memory_order_release);
        outError = tools3000::core::trUtf8Cstr("未知错误", "Unknown error");
    }
}

bool ScrollCapture::copySourceBandAroundRow(int centerRow,
                                            int halfBandRows,
                                            cv::Mat& outBgra,
                                            int& outStartRow,
                                            int* outFullWidth,
                                            int* outFullHeight) const {
    outBgra.release();
    outStartRow = 0;
    if (halfBandRows <= 0) {
        return false;
    }

    std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
    const int fullW = m_segmentWidth.load(std::memory_order_acquire);
    const int fullH = m_totalRows.load(std::memory_order_acquire);
    if (outFullWidth) *outFullWidth = fullW;
    if (outFullHeight) *outFullHeight = fullH;

    if (fullW <= 0 || fullH <= 0 || m_segmentType < 0 ||
        (m_segments.empty() && m_headSegments.empty() &&
         m_spilledSegments.empty() && m_spilledHeadSegments.empty())) {
        return false;
    }

    const int r0 = std::clamp(centerRow - halfBandRows, 0, fullH);
    const int r1 = std::clamp(centerRow + halfBandRows, r0, fullH);
    const int sliceRows = r1 - r0;
    if (sliceRows <= 0) {
        return false;
    }

    cv::Mat raw(sliceRows, fullW, m_segmentType);
    int writtenRows = 0;

    if (!m_spilledSegments.empty() || !m_spilledHeadSegments.empty()) {
        if (m_spillPath.empty()) return false;
        std::ifstream input(m_spillPath, std::ios::binary);
        if (!input) return false;
        const std::size_t rowBytes = static_cast<std::size_t>(fullW) * raw.elemSize();
        int segStart = 0;
        auto visitSpilled = [&](const SpilledSegment& seg) -> bool {
            if (seg.rows <= 0) return true;
            const int segEnd = segStart + seg.rows;
            if (segEnd > r0 && segStart < r1) {
                const int copyStart = (std::max)(segStart, r0);
                const int copyEnd = (std::min)(segEnd, r1);
                const int localStart = copyStart - segStart;
                const int count = copyEnd - copyStart;
                const std::uint64_t byteOff = seg.offset + static_cast<std::uint64_t>(localStart) * rowBytes;
                input.seekg(static_cast<std::streamoff>(byteOff), std::ios::beg);
                for (int i = 0; i < count; ++i) {
                    if (!scroll_storage::readExact(input, raw.ptr(writtenRows + i), rowBytes)) {
                        return false;
                    }
                }
                writtenRows += count;
            }
            segStart = segEnd;
            return true;
        };
        for (auto it = m_spilledHeadSegments.rbegin(); it != m_spilledHeadSegments.rend() && segStart < r1; ++it) {
            if (!visitSpilled(*it)) return false;
        }
        for (const auto& seg : m_spilledSegments) {
            if (segStart >= r1) break;
            if (!visitSpilled(seg)) return false;
        }
    } else {
        int segStart = 0;
        auto visitMem = [&](const cv::Mat& seg) {
            if (seg.rows <= 0) return;
            const int segEnd = segStart + seg.rows;
            if (segEnd > r0 && segStart < r1) {
                const int copyStart = (std::max)(segStart, r0);
                const int copyEnd = (std::min)(segEnd, r1);
                const int localStart = copyStart - segStart;
                const int count = copyEnd - copyStart;
                seg.rowRange(localStart, localStart + count).copyTo(raw.rowRange(writtenRows, writtenRows + count));
                writtenRows += count;
            }
            segStart = segEnd;
        };
        for (auto it = m_headSegments.rbegin(); it != m_headSegments.rend() && segStart < r1; ++it) {
            visitMem(*it);
        }
        for (const auto& seg : m_segments) {
            if (segStart >= r1) break;
            visitMem(seg);
        }
    }

    if (writtenRows <= 0) {
        return false;
    }
    if (writtenRows < sliceRows) {
        raw = raw.rowRange(0, writtenRows);
    }

    if (raw.channels() == 4) {
        outBgra = raw.isContinuous() ? raw : raw.clone();
    } else if (raw.channels() == 3) {
        cv::cvtColor(raw, outBgra, cv::COLOR_BGR2BGRA);
    } else if (raw.channels() == 1) {
        cv::cvtColor(raw, outBgra, cv::COLOR_GRAY2BGRA);
    } else {
        return false;
    }
    outStartRow = r0;
    return !outBgra.empty();
}

bool ScrollCapture::copySourceBandAroundCol(int cutCol,
                                            int halfBandCols,
                                            cv::Mat& outBgra,
                                            int& outStartCol,
                                            int* outFullWidth,
                                            int* outFullHeight,
                                            int centerRow,
                                            int halfBandRows,
                                            int* outStartRow) const {
    outBgra.release();
    outStartCol = 0;
    if (outStartRow) *outStartRow = 0;
    if (halfBandCols <= 0) {
        return false;
    }

    std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
    const int fullW = m_segmentWidth.load(std::memory_order_acquire);
    const int fullH = m_totalRows.load(std::memory_order_acquire);
    if (outFullWidth) *outFullWidth = fullW;
    if (outFullHeight) *outFullHeight = fullH;

    if (fullW <= 0 || fullH <= 0 || m_segmentType < 0 ||
        (m_segments.empty() && m_headSegments.empty() &&
         m_spilledSegments.empty() && m_spilledHeadSegments.empty())) {
        return false;
    }

    const int c0 = std::clamp(cutCol - halfBandCols, 0, fullW);
    const int c1 = std::clamp(cutCol + halfBandCols, c0, fullW);
    const int sliceCols = c1 - c0;
    if (sliceCols <= 0) {
        return false;
    }

    int r0 = 0;
    int r1 = fullH;
    if (halfBandRows > 0) {
        const int refCenterRow = (centerRow >= 0) ? std::clamp(centerRow, 0, fullH) : (fullH / 2);
        r0 = std::clamp(refCenterRow - halfBandRows, 0, fullH);
        r1 = std::clamp(refCenterRow + halfBandRows, r0, fullH);
    }
    const int sliceRows = r1 - r0;
    if (sliceRows <= 0) {
        return false;
    }

    cv::Mat raw(sliceRows, sliceCols, m_segmentType);
    int writtenRows = 0;

    if (!m_spilledSegments.empty() || !m_spilledHeadSegments.empty()) {
        if (m_spillPath.empty()) return false;
        std::ifstream input(m_spillPath, std::ios::binary);
        if (!input) return false;
        const std::size_t elemSize = raw.elemSize();
        const std::size_t fullRowBytes = static_cast<std::size_t>(fullW) * elemSize;
        const std::size_t subRowBytes = static_cast<std::size_t>(sliceCols) * elemSize;
        const std::uint64_t colByteOff = static_cast<std::uint64_t>(c0) * elemSize;
        int segStart = 0;
        auto visitSpilled = [&](const SpilledSegment& seg) -> bool {
            if (seg.rows <= 0) return true;
            const int segEnd = segStart + seg.rows;
            if (segEnd > r0 && segStart < r1) {
                const int copyStart = (std::max)(segStart, r0);
                const int copyEnd = (std::min)(segEnd, r1);
                const int localStart = copyStart - segStart;
                const int count = copyEnd - copyStart;
                for (int i = 0; i < count; ++i) {
                    const std::uint64_t byteOff = seg.offset +
                        static_cast<std::uint64_t>(localStart + i) * fullRowBytes + colByteOff;
                    input.seekg(static_cast<std::streamoff>(byteOff), std::ios::beg);
                    if (!scroll_storage::readExact(input, raw.ptr(writtenRows + i), subRowBytes)) {
                        return false;
                    }
                }
                writtenRows += count;
            }
            segStart = segEnd;
            return true;
        };
        for (auto it = m_spilledHeadSegments.rbegin(); it != m_spilledHeadSegments.rend() && segStart < r1; ++it) {
            if (!visitSpilled(*it)) return false;
        }
        for (const auto& seg : m_spilledSegments) {
            if (segStart >= r1) break;
            if (!visitSpilled(seg)) return false;
        }
    } else {
        int segStart = 0;
        auto visitMem = [&](const cv::Mat& seg) {
            if (seg.rows <= 0) return;
            const int segEnd = segStart + seg.rows;
            if (segEnd > r0 && segStart < r1) {
                const int copyStart = (std::max)(segStart, r0);
                const int copyEnd = (std::min)(segEnd, r1);
                const int localStart = copyStart - segStart;
                const int count = copyEnd - copyStart;
                seg(cv::Rect(c0, localStart, sliceCols, count))
                    .copyTo(raw.rowRange(writtenRows, writtenRows + count));
                writtenRows += count;
            }
            segStart = segEnd;
        };
        for (auto it = m_headSegments.rbegin(); it != m_headSegments.rend() && segStart < r1; ++it) {
            visitMem(*it);
        }
        for (const auto& seg : m_segments) {
            if (segStart >= r1) break;
            visitMem(seg);
        }
    }

    if (writtenRows <= 0) {
        return false;
    }
    if (writtenRows < sliceRows) {
        raw = raw.rowRange(0, writtenRows);
    }

    if (raw.channels() == 4) {
        outBgra = raw.isContinuous() ? raw : raw.clone();
    } else if (raw.channels() == 3) {
        cv::cvtColor(raw, outBgra, cv::COLOR_BGR2BGRA);
    } else if (raw.channels() == 1) {
        cv::cvtColor(raw, outBgra, cv::COLOR_GRAY2BGRA);
    } else {
        return false;
    }
    outStartCol = c0;
    if (outStartRow) *outStartRow = r0;
    return !outBgra.empty();
}

// ─────────────────────────────────────────────────────────────────────────────
// 滚动截图 2.0：静态左右侧栏检测、实时视口雷达、双向段管理、撤销与磁盘溢出存储
// ─────────────────────────────────────────────────────────────────────────────

ScrollStaticHorizontalMargins ScrollCapture::detectStaticHorizontalMargins(
    const cv::Mat& upper, const cv::Mat& lower,
    int stickyTop, int stickyBottom) {
    using namespace scroll_storage;
    ScrollStaticHorizontalMargins out{};
    if (upper.empty() || lower.empty() ||
        upper.cols != lower.cols || upper.type() != CV_8UC3 || lower.type() != CV_8UC3) {
        return out;
    }

    const int cols = upper.cols;
    const int refH = (std::min)(upper.rows, lower.rows);
    if (cols < kStaticSidebarMinFrameWidth || refH < kStaticSidebarMinRows) {
        return out;
    }

    const int dynTop = std::clamp(stickyTop, 0, refH);
    const int dynBottom = std::clamp(refH - stickyBottom, dynTop, refH);
    const int dynH = dynBottom - dynTop;
    if (dynH < kStaticSidebarMinRows) {
        return out;
    }

    const cv::Mat uSlice = upper.rowRange(upper.rows - refH, upper.rows);
    const cv::Mat lSlice = lower.rowRange(0, refH);
    const int rowStep = (std::max)(1, dynH / 200);

    std::vector<double> colMad(static_cast<std::size_t>(cols), 0.0);
    std::vector<double> colStaticFrac(static_cast<std::size_t>(cols), 0.0);
    std::vector<double> colVertGrad(static_cast<std::size_t>(cols), 0.0);
    std::vector<cv::Vec3b> colMeanColor(static_cast<std::size_t>(cols), cv::Vec3b{0, 0, 0});

    std::vector<double> sumMad(static_cast<std::size_t>(cols), 0.0);
    std::vector<int> staticCnt(static_cast<std::size_t>(cols), 0);
    std::vector<double> sumVGrad(static_cast<std::size_t>(cols), 0.0);
    std::vector<double> sumB(static_cast<std::size_t>(cols), 0.0);
    std::vector<double> sumG(static_cast<std::size_t>(cols), 0.0);
    std::vector<double> sumR(static_cast<std::size_t>(cols), 0.0);
    int sampleRows = 0;

    for (int y = dynTop; y < dynBottom; y += rowStep) {
        const auto* uRow = uSlice.ptr<cv::Vec3b>(y);
        const auto* lRow = lSlice.ptr<cv::Vec3b>(y);
        const auto* uPrev = uSlice.ptr<cv::Vec3b>((std::max)(dynTop, y - 1));
        for (int x = 0; x < cols; ++x) {
            const std::size_t xi = static_cast<std::size_t>(x);
            const int l1 = vec3L1(uRow[x], lRow[x]);
            sumMad[xi] += static_cast<double>(l1) / 3.0;
            if (l1 <= kStaticColPixelMaxL1) {
                ++staticCnt[xi];
            }
            sumVGrad[xi] += static_cast<double>(vec3L1(uRow[x], uPrev[x])) / 3.0;
            sumB[xi] += uRow[x][0];
            sumG[xi] += uRow[x][1];
            sumR[xi] += uRow[x][2];
        }
        ++sampleRows;
    }
    if (sampleRows <= 0) return out;

    for (int x = 0; x < cols; ++x) {
        const std::size_t xi = static_cast<std::size_t>(x);
        colMad[xi] = sumMad[xi] / sampleRows;
        colStaticFrac[xi] = static_cast<double>(staticCnt[xi]) / sampleRows;
        colVertGrad[xi] = sumVGrad[xi] / sampleRows;
        colMeanColor[xi] = cv::Vec3b(
            static_cast<uint8_t>(std::lround(sumB[xi] / sampleRows)),
            static_cast<uint8_t>(std::lround(sumG[xi] / sampleRows)),
            static_cast<uint8_t>(std::lround(sumR[xi] / sampleRows)));
    }

    // 评估主内容区滚动能量：取列 MAD 排序后最高 35% 列的均值，免疫稀疏排版与宽侧栏稀释
    std::vector<double> sortedMad = colMad;
    std::sort(sortedMad.begin(), sortedMad.end());
    const std::size_t topStart = (sortedMad.size() * 65) / 100;
    double topMotionSum = 0.0;
    for (std::size_t i = topStart; i < sortedMad.size(); ++i) {
        topMotionSum += sortedMad[i];
    }
    const double contentMotionMad =
        topMotionSum / static_cast<double>((std::max)(static_cast<std::size_t>(1), sortedMad.size() - topStart));
    out.dynamicMeanDiff = contentMotionMad;
    if (contentMotionMad < kStaticColMinMotionMad) {
        return out;
    }

    // 3 列盒式平滑消除单列偶发抗锯齿毛刺
    std::vector<double> smoothMad(static_cast<std::size_t>(cols), 0.0);
    for (int x = 0; x < cols; ++x) {
        const int x0 = (std::max)(0, x - 1);
        const int x1 = (std::min)(cols - 1, x + 1);
        double s = 0.0;
        for (int k = x0; k <= x1; ++k) s += colMad[static_cast<std::size_t>(k)];
        smoothMad[static_cast<std::size_t>(x)] = s / static_cast<double>(x1 - x0 + 1);
    }

    const double staticMadThresh = (std::min)(kStaticColMaxMad, contentMotionMad * 0.14);
    auto isStaticCol = [&](int x) -> bool {
        const std::size_t xi = static_cast<std::size_t>(x);
        return smoothMad[xi] <= staticMadThresh && colStaticFrac[xi] >= kStaticColMinStaticFrac;
    };

    // 估计动态正文核心主背景色（取静止检测前的最活跃列区或中部 50% 区域）
    cv::Vec3b bodyBg{255, 255, 255};
    const int bodyProbeX = cols / 3;
    const int bodyProbeW = (std::max)(16, (cols * 45) / 100);
    (void)sampleDominantRegionColor(
        uSlice, cv::Rect(bodyProbeX, dynTop, (std::min)(bodyProbeW, cols - bodyProbeX), dynH), bodyBg);

    auto scanSide = [&](bool isLeft, int maxCols, int minCols, int& outCols, int& outDiv, bool& outStrong) {
        outCols = 0;
        outDiv = 0;
        outStrong = false;
        int rawSpan = 0;
        int bridgesUsed = 0;
        for (int d = 0; d < maxCols; ++d) {
            const int x = isLeft ? d : (cols - 1 - d);
            if (isStaticCol(x)) {
                rawSpan = d + 1;
                continue;
            }
            if (bridgesUsed >= 1 || rawSpan < 4) break;
            int bridge = 0;
            while (bridge < 3 && (d + bridge) < maxCols) {
                const int bx = isLeft ? (d + bridge) : (cols - 1 - (d + bridge));
                if (isStaticCol(bx)) break;
                ++bridge;
            }
            int confirm = 0;
            for (int k = d + bridge; k < (std::min)(maxCols, d + bridge + 5); ++k) {
                const int kx = isLeft ? k : (cols - 1 - k);
                if (isStaticCol(kx)) ++confirm;
            }
            if (bridge <= 2 && confirm >= 4) {
                ++bridgesUsed;
                d += bridge - 1;
                continue;
            }
            break;
        }
        if (rawSpan < minCols) return;

        // 边界回缩：剥离紧邻正文区、与正文底色完全一致且无竖线/纹理的正文纯色内边距（确保 1px 竖分隔线精确落在边界）
        int trimmed = rawSpan;
        while (trimmed > 0) {
            const int x = isLeft ? (trimmed - 1) : (cols - trimmed);
            const std::size_t xi = static_cast<std::size_t>(x);
            const int bgDiff = vec3L1(colMeanColor[xi], bodyBg);
            const int neighborX = isLeft ? (std::min)(cols - 1, x + 1) : (std::max)(0, x - 1);
            const int edgeJump = vec3L1(colMeanColor[xi], colMeanColor[static_cast<std::size_t>(neighborX)]);
            if (bgDiff < 12 && colVertGrad[xi] < 1.5 && edgeJump < 10) {
                --trimmed;
            } else {
                break;
            }
        }
        if (trimmed < minCols) return;

        const cv::Rect sideRoi = isLeft
            ? cv::Rect(0, dynTop, trimmed, dynH)
            : cv::Rect(cols - trimmed, dynTop, trimmed, dynH);
        cv::Vec3b sideBg = bodyBg;
        if (!sampleDominantRegionColor(uSlice, sideRoi, sideBg)) return;

        const int dividerCols = detectVerticalDividerCols(uSlice, dynTop, dynBottom, trimmed, isLeft, sideBg);
        const int bgDistToBody = vec3L1(sideBg, bodyBg);

        const cv::Mat sidePatch = uSlice(sideRoi);
        cv::Scalar sMean, sStd;
        cv::meanStdDev(sidePatch, sMean, sStd);
        const double sideStdSum = sStd[0] + sStd[1] + sStd[2];

        // 严格防误伤门禁：真实静态侧栏/滚动条必须具备「独立于正文的侧栏背景色」或「纵向高度均一的实体竖分隔线」，
        // 彻底杜绝将同底色正文页边距、满屏半透明企业水印、或行距整数倍对齐的列表前缀 ("Item #") 误判为静态侧栏
        const bool hasIndependentBg = (bgDistToBody >= kStaticSidebarBgDiffL1);
        const bool hasClearDivider = (dividerCols > 0);
        if (!hasIndependentBg && !hasClearDivider) {
            return;
        }
        if (!hasClearDivider && sideStdSum < 3.0 && trimmed < 8) {
            return;
        }

        outCols = trimmed;
        outDiv = dividerCols;
        outStrong = hasIndependentBg || hasClearDivider;
    };

    const int maxLeft = (cols * kStaticLeftMaxPct) / 100;
    const int maxRight = (cols * kStaticRightMaxPct) / 100;
    scanSide(true, maxLeft, kStaticLeftMinCols, out.leftCols, out.leftDividerCols, out.leftHasStrongEvidence);
    scanSide(false, maxRight, kStaticRightMinCols, out.rightCols, out.rightDividerCols, out.rightHasStrongEvidence);

    // 安全宽度护盾：剥离左右静态栏后，主动态正文区宽度必须 >= max(120, 45% 屏宽)
    const int minDynamicWidth = (std::max)(120, (cols * 45) / 100);
    if (cols - out.leftCols - out.rightCols < minDynamicWidth) {
        if (out.leftCols > 0 && out.rightCols > 0) {
            if (out.leftHasStrongEvidence && !out.rightHasStrongEvidence) {
                out.rightCols = 0;
                out.rightDividerCols = 0;
            } else {
                out.leftCols = 0;
                out.leftDividerCols = 0;
            }
        }
        if (cols - out.leftCols - out.rightCols < minDynamicWidth) {
            out.leftCols = 0;
            out.leftDividerCols = 0;
            out.leftHasStrongEvidence = false;
            out.rightCols = 0;
            out.rightDividerCols = 0;
            out.rightHasStrongEvidence = false;
        }
    }

    return out;
}

ScrollViewportRadar ScrollCapture::viewportRadar() const noexcept {
    std::lock_guard<std::mutex> lock(m_radarMutex);
    ScrollViewportRadar snap = m_viewportRadar;
    if (snap.extendedEdgeFlash && m_radarEdgeFlashUntilMs > 0) {
        const std::uint64_t nowMs = GetTickCount64();
        if (nowMs >= m_radarEdgeFlashUntilMs) {
            snap.extendedEdgeFlash = false;
        }
    }
    return snap;
}

void ScrollCapture::updateVerticalRadarLocked(bool extendedEdgeFlash) {
    const int canvasW = m_segmentWidth.load(std::memory_order_acquire);
    const int canvasH = m_totalRows.load(std::memory_order_acquire);
    if (canvasW <= 0 || canvasH <= 0 || !m_worldInitialized) {
        return;
    }
    const int viewH = std::clamp(m_currentViewHeight > 0 ? m_currentViewHeight : canvasH, 1, canvasH);
    const int viewY = std::clamp(m_currentViewTopY - m_worldMinY, 0, (std::max)(0, canvasH - viewH));

    std::lock_guard<std::mutex> lock(m_radarMutex);
    m_viewportRadar.canvasWidth = canvasW;
    m_viewportRadar.canvasHeight = canvasH;
    m_viewportRadar.viewX = 0;
    m_viewportRadar.viewY = viewY;
    m_viewportRadar.viewWidth = canvasW;
    m_viewportRadar.viewHeight = viewH;
    m_viewportRadar.valid = true;
    if (extendedEdgeFlash) {
        m_viewportRadar.extendedEdgeFlash = true;
        m_radarEdgeFlashUntilMs = GetTickCount64() + kRadarEdgeFlashDurationMs;
    } else if (m_radarEdgeFlashUntilMs > 0 && GetTickCount64() >= m_radarEdgeFlashUntilMs) {
        m_viewportRadar.extendedEdgeFlash = false;
        m_radarEdgeFlashUntilMs = 0;
    }
}

void ScrollCapture::updatePanRadar(int canvasW, int canvasH, int viewX, int viewY, int viewW, int viewH,
                                   bool extendedEdgeFlash) {
    if (canvasW <= 0 || canvasH <= 0) return;
    const int clampedW = std::clamp(viewW, 1, canvasW);
    const int clampedH = std::clamp(viewH, 1, canvasH);
    const int clampedX = std::clamp(viewX, 0, (std::max)(0, canvasW - clampedW));
    const int clampedY = std::clamp(viewY, 0, (std::max)(0, canvasH - clampedH));

    std::lock_guard<std::mutex> lock(m_radarMutex);
    m_viewportRadar.canvasWidth = canvasW;
    m_viewportRadar.canvasHeight = canvasH;
    m_viewportRadar.viewX = clampedX;
    m_viewportRadar.viewY = clampedY;
    m_viewportRadar.viewWidth = clampedW;
    m_viewportRadar.viewHeight = clampedH;
    m_viewportRadar.valid = true;
    if (extendedEdgeFlash) {
        m_viewportRadar.extendedEdgeFlash = true;
        m_radarEdgeFlashUntilMs = GetTickCount64() + kRadarEdgeFlashDurationMs;
    } else if (m_radarEdgeFlashUntilMs > 0 && GetTickCount64() >= m_radarEdgeFlashUntilMs) {
        m_viewportRadar.extendedEdgeFlash = false;
        m_radarEdgeFlashUntilMs = 0;
    }
}

void ScrollCapture::resetViewportRadar() {
    std::lock_guard<std::mutex> lock(m_radarMutex);
    m_viewportRadar = ScrollViewportRadar{};
    m_radarEdgeFlashUntilMs = 0;
}

bool ScrollCapture::canUndoLastSegment() const noexcept {
    if (isPanCapture()) {
        return m_panCanUndo.load(std::memory_order_acquire);
    }
    std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
    const std::size_t segCount = (!m_spilledSegments.empty() || !m_spilledHeadSegments.empty())
        ? (m_spilledSegments.size() + m_spilledHeadSegments.size())
        : (m_segments.size() + m_headSegments.size());
    return segCount >= 2;
}

bool ScrollCapture::undoLastSegment() {
    if (isPanCapture()) {
        if (!m_running.load(std::memory_order_acquire) || !m_panCanUndo.load(std::memory_order_acquire)) {
            return false;
        }
        if (m_runtimeState.load(std::memory_order_acquire) == ScrollRuntimeState::AutoScrolling) {
            pause();
        }
        std::unique_lock<std::mutex> ul(m_panUndoMutex);
        const std::uint64_t beforeSeq = m_panUndoSeq;
        m_panUndoRequested.fetch_add(1, std::memory_order_acq_rel);
        m_panUndoCv.notify_all();
        const bool completed = m_panUndoCv.wait_for(
            ul, std::chrono::milliseconds(250),
            [&]() { return m_panUndoSeq != beforeSeq || !m_running.load(std::memory_order_acquire); });
        return completed && m_panUndoLastResult;
    }

    ScrollProgressCallback progressCb;
    cv::Mat recentPreview;
    int newFrameCount = 0;

    {
        std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
        const bool isSpilled = (!m_spilledSegments.empty() || !m_spilledHeadSegments.empty());
        const std::size_t segCount = isSpilled
            ? (m_spilledSegments.size() + m_spilledHeadSegments.size())
            : (m_segments.size() + m_headSegments.size());
        if (segCount < 2) {
            return false;
        }

        const bool undoPrepend = !m_segmentWasPrepended.empty() && m_segmentWasPrepended.back() &&
                                 (isSpilled ? !m_spilledHeadSegments.empty() : !m_headSegments.empty());
        if (!m_segmentWasPrepended.empty()) {
            m_segmentWasPrepended.pop_back();
        }

        const int oldTotalRows = (std::max)(1, m_totalRows.load(std::memory_order_acquire));
        const int segWidth = m_segmentWidth.load(std::memory_order_acquire);
        const std::size_t elemSize = (m_segmentType >= 0) ? CV_ELEM_SIZE(m_segmentType) : 3u;
        const std::size_t rowBytes = static_cast<std::size_t>((std::max)(0, segWidth)) * elemSize;

        int poppedRows = 0;
        if (undoPrepend) {
            if (isSpilled) {
                poppedRows = (std::max)(0, m_spilledHeadSegments.back().rows);
                m_spilledHeadSegments.pop_back();
                const std::size_t cutBytes = static_cast<std::size_t>(poppedRows) * rowBytes;
                m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
            } else {
                const cv::Mat& topSeg = m_headSegments.back();
                poppedRows = (std::max)(0, topSeg.rows);
                const std::size_t cutBytes = topSeg.total() * topSeg.elemSize();
                m_headSegments.pop_back();
                m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
                m_residentSegmentBytes = (m_residentSegmentBytes > cutBytes) ? (m_residentSegmentBytes - cutBytes) : 0;
            }
            if (m_worldInitialized) {
                m_worldMinY += poppedRows;
                if (m_currentViewTopY < m_worldMinY) {
                    m_currentViewTopY = m_worldMinY;
                }
            }
        } else {
            if (isSpilled) {
                poppedRows = (std::max)(0, m_spilledSegments.back().rows);
                m_spilledSegments.pop_back();
                const std::size_t cutBytes = static_cast<std::size_t>(poppedRows) * rowBytes;
                m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
            } else {
                const cv::Mat& back = m_segments.back();
                poppedRows = (std::max)(0, back.rows);
                const std::size_t cutBytes = back.total() * back.elemSize();
                m_segments.pop_back();
                m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
                m_residentSegmentBytes = (m_residentSegmentBytes > cutBytes) ? (m_residentSegmentBytes - cutBytes) : 0;
            }
            if (m_worldInitialized) {
                m_worldMaxY -= poppedRows;
                const int maxViewTop = m_worldMaxY - (std::max)(1, m_currentViewHeight);
                if (m_currentViewTopY > maxViewTop) {
                    m_currentViewTopY = (std::max)(m_worldMinY, maxViewTop);
                }
            }
        }

        const int newTotalRows = (std::max)(1, oldTotalRows - poppedRows);
        m_totalRows.store(newTotalRows, std::memory_order_release);

        int prevCount = m_frameCount.load(std::memory_order_acquire);
        newFrameCount = (std::max)(1, prevCount - 1);
        m_frameCount.store(newFrameCount, std::memory_order_release);

        if (!m_filmstripBgra.empty()) {
            const double ratio = static_cast<double>(poppedRows) / static_cast<double>(oldTotalRows);
            const int cutThumbRows = std::clamp(
                static_cast<int>(std::lround(static_cast<double>(m_filmstripBgra.rows) * ratio)),
                0, (std::max)(0, m_filmstripBgra.rows - 1));
            if (undoPrepend) {
                if (cutThumbRows > 0 && cutThumbRows < m_filmstripBgra.rows) {
                    m_filmstripBgra = m_filmstripBgra.rowRange(cutThumbRows, m_filmstripBgra.rows).clone();
                }
                if (m_filmstripSegEndRows.size() >= 2) {
                    m_filmstripSegEndRows.pop_back();
                }
            } else {
                int targetThumbRows = 0;
                if (m_filmstripSegEndRows.size() >= 2) {
                    m_filmstripSegEndRows.pop_back();
                    targetThumbRows = m_filmstripSegEndRows.back();
                } else {
                    targetThumbRows = m_filmstripBgra.rows - cutThumbRows;
                }
                targetThumbRows = std::clamp(targetThumbRows, 1, m_filmstripBgra.rows);
                if (targetThumbRows < m_filmstripBgra.rows) {
                    m_filmstripBgra = m_filmstripBgra.rowRange(0, targetThumbRows).clone();
                }
            }
            ++m_filmstripRevision;
        } else if (!m_filmstripSegEndRows.empty()) {
            m_filmstripSegEndRows.pop_back();
        }

        const int capH = static_cast<int>(m_options.captureRect.bottom - m_options.captureRect.top);
        const int refRows = (m_lastFrame.rows > 0) ? m_lastFrame.rows : ((capH > 0) ? capH : (std::min)(newTotalRows, 600));
        m_lastFrame = buildRecentPreview((std::min)(newTotalRows, (std::max)(1, refRows)));
        if (m_worldInitialized && !undoPrepend) {
            m_currentViewTopY = (std::max)(m_worldMinY, m_worldMaxY - m_lastFrame.rows);
        }

        const int curTop = m_pendingCropTopRow.load(std::memory_order_acquire);
        const int curBot = m_pendingCropBottomRow.load(std::memory_order_acquire);
        if (curTop > 0 || curBot > 0) {
            const int adjTop = undoPrepend ? (std::max)(0, curTop - poppedRows) : curTop;
            const int adjBot = (curBot > 0)
                ? (undoPrepend ? (std::max)(0, curBot - poppedRows) : curBot)
                : newTotalRows;
            const int minKeep = (std::min)(24, newTotalRows);
            int nextBot = std::clamp(adjBot, minKeep, newTotalRows);
            int nextTop = std::clamp(adjTop, 0, (std::max)(0, nextBot - minKeep));
            if (nextTop == 0 && nextBot >= newTotalRows) {
                m_pendingCropTopRow.store(0, std::memory_order_release);
                m_pendingCropBottomRow.store(0, std::memory_order_release);
            } else {
                m_pendingCropTopRow.store(nextTop, std::memory_order_release);
                m_pendingCropBottomRow.store(nextBot, std::memory_order_release);
            }
        }

        updateVerticalRadarLocked(false);

        if (m_running.load(std::memory_order_acquire) &&
            m_runtimeState.load(std::memory_order_acquire) == ScrollRuntimeState::AutoScrolling) {
            m_autoScrolling.store(false, std::memory_order_release);
            m_pausedByUserWheel.store(false, std::memory_order_release);
            m_runtimeState.store(ScrollRuntimeState::PausedManual, std::memory_order_release);
        }
        m_overlapLost.store(false, std::memory_order_release);
        m_lastTooFastTickMs.store(0, std::memory_order_release);

        progressCb = m_progressCb;
        if (progressCb) {
            recentPreview = buildRecentPreview((std::max)(refRows, refRows * 2));
        }
    }

    if (progressCb && !recentPreview.empty()) {
        progressCb(recentPreview, newFrameCount);
    }
    return true;
}

bool ScrollCapture::copyFilmstripSnapshot(ScrollFilmstripSnapshot& outSnapshot, std::uint64_t knownRevision) const {
    std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
    if (m_filmstripBgra.empty() || m_filmstripRevision == 0) {
        return false;
    }
    if (knownRevision != 0 && knownRevision == m_filmstripRevision) {
        return false;
    }
    outSnapshot.bgra = m_filmstripBgra.clone();
    outSnapshot.fullWidth = m_segmentWidth.load(std::memory_order_acquire);
    outSnapshot.fullHeight = m_totalRows.load(std::memory_order_acquire);
    outSnapshot.revision = m_filmstripRevision;
    return true;
}

void ScrollCapture::appendFilmstripSegmentLocked(const cv::Mat& segment, int trimPrevRows, int totalRowsAfter) {
    if (segment.empty() || segment.cols <= 0 || segment.rows <= 0 || totalRowsAfter <= 0) {
        return;
    }
    const int targetW = (std::min)(segment.cols, kFilmstripMaxWidthPx);
    const double baseScale = static_cast<double>(targetW) / static_cast<double>(segment.cols);

    if (trimPrevRows > 0 && !m_filmstripBgra.empty()) {
        const int prevFullRows = (std::max)(1, totalRowsAfter - segment.rows + trimPrevRows);
        const double curYScale = static_cast<double>(m_filmstripBgra.rows) / static_cast<double>(prevFullRows);
        const int trimThumbRows = static_cast<int>(std::lround(static_cast<double>(trimPrevRows) * curYScale));
        if (trimThumbRows > 0 && trimThumbRows < m_filmstripBgra.rows) {
            m_filmstripBgra = m_filmstripBgra(cv::Rect(0, 0, m_filmstripBgra.cols, m_filmstripBgra.rows - trimThumbRows)).clone();
            if (!m_filmstripSegEndRows.empty()) {
                m_filmstripSegEndRows.back() = m_filmstripBgra.rows;
            }
        }
    }

    double yScale = baseScale;
    const int prevRowsAfterTrim = (std::max)(0, totalRowsAfter - segment.rows);
    if (!m_filmstripBgra.empty() && prevRowsAfterTrim > 0) {
        yScale = (std::min)(baseScale, static_cast<double>(m_filmstripBgra.rows) / static_cast<double>(prevRowsAfterTrim));
    }
    const int thumbH = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(segment.rows) * yScale)));

    cv::Mat resized;
    cv::resize(segment, resized, cv::Size(targetW, thumbH), 0.0, 0.0, cv::INTER_AREA);
    cv::Mat stripBgra;
    if (resized.channels() == 4) {
        stripBgra = std::move(resized);
    } else if (resized.channels() == 3) {
        cv::cvtColor(resized, stripBgra, cv::COLOR_BGR2BGRA);
    } else if (resized.channels() == 1) {
        cv::cvtColor(resized, stripBgra, cv::COLOR_GRAY2BGRA);
    } else {
        return;
    }

    if (m_filmstripBgra.empty()) {
        m_filmstripBgra = std::move(stripBgra);
    } else if (m_filmstripBgra.cols == stripBgra.cols && m_filmstripBgra.type() == stripBgra.type()) {
        cv::Mat combined;
        cv::vconcat(m_filmstripBgra, stripBgra, combined);
        m_filmstripBgra = std::move(combined);
    }
    m_filmstripSegEndRows.push_back(m_filmstripBgra.rows);

    if (m_filmstripBgra.rows > kFilmstripMaxHeightPx) {
        const int oldRows = m_filmstripBgra.rows;
        cv::Mat compacted;
        const int halfH = (std::max)(1, oldRows / 2);
        cv::resize(m_filmstripBgra, compacted, cv::Size(m_filmstripBgra.cols, halfH), 0.0, 0.0, cv::INTER_AREA);
        m_filmstripBgra = std::move(compacted);
        const double scaleRatio = static_cast<double>(halfH) / static_cast<double>((std::max)(1, oldRows));
        int prevEnd = 1;
        for (int& endRow : m_filmstripSegEndRows) {
            endRow = std::clamp(static_cast<int>(std::lround(static_cast<double>(endRow) * scaleRatio)), prevEnd, halfH);
            prevEnd = endRow;
        }
        if (!m_filmstripSegEndRows.empty()) {
            m_filmstripSegEndRows.back() = halfH;
        }
    }
    ++m_filmstripRevision;
}

void ScrollCapture::prependFilmstripSegmentLocked(const cv::Mat& segment, int trimTopRows, int totalRowsAfter) {
    if (segment.empty() || segment.cols <= 0 || segment.rows <= 0 || totalRowsAfter <= 0) {
        return;
    }
    const int targetW = (std::min)(segment.cols, kFilmstripMaxWidthPx);
    const double baseScale = static_cast<double>(targetW) / static_cast<double>(segment.cols);

    if (trimTopRows > 0 && !m_filmstripBgra.empty()) {
        const int prevFullRows = (std::max)(1, totalRowsAfter - segment.rows + trimTopRows);
        const double curYScale = static_cast<double>(m_filmstripBgra.rows) / static_cast<double>(prevFullRows);
        const int trimThumbRows = static_cast<int>(std::lround(static_cast<double>(trimTopRows) * curYScale));
        if (trimThumbRows > 0 && trimThumbRows < m_filmstripBgra.rows) {
            m_filmstripBgra = m_filmstripBgra.rowRange(trimThumbRows, m_filmstripBgra.rows).clone();
            for (int& endRow : m_filmstripSegEndRows) {
                endRow = (std::max)(1, endRow - trimThumbRows);
            }
        }
    }

    double yScale = baseScale;
    const int prevRowsAfterTrim = (std::max)(0, totalRowsAfter - segment.rows);
    if (!m_filmstripBgra.empty() && prevRowsAfterTrim > 0) {
        yScale = (std::min)(baseScale, static_cast<double>(m_filmstripBgra.rows) / static_cast<double>(prevRowsAfterTrim));
    }
    const int thumbH = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(segment.rows) * yScale)));

    cv::Mat resized;
    cv::resize(segment, resized, cv::Size(targetW, thumbH), 0.0, 0.0, cv::INTER_AREA);
    cv::Mat stripBgra;
    if (resized.channels() == 4) {
        stripBgra = std::move(resized);
    } else if (resized.channels() == 3) {
        cv::cvtColor(resized, stripBgra, cv::COLOR_BGR2BGRA);
    } else if (resized.channels() == 1) {
        cv::cvtColor(resized, stripBgra, cv::COLOR_GRAY2BGRA);
    } else {
        return;
    }

    if (m_filmstripBgra.empty()) {
        m_filmstripBgra = std::move(stripBgra);
        m_filmstripSegEndRows.push_back(m_filmstripBgra.rows);
    } else if (m_filmstripBgra.cols == stripBgra.cols && m_filmstripBgra.type() == stripBgra.type()) {
        const int addedThumbRows = stripBgra.rows;
        cv::Mat combined;
        cv::vconcat(stripBgra, m_filmstripBgra, combined);
        m_filmstripBgra = std::move(combined);
        for (int& endRow : m_filmstripSegEndRows) {
            endRow += addedThumbRows;
        }
        m_filmstripSegEndRows.push_back(m_filmstripBgra.rows);
    }

    if (m_filmstripBgra.rows > kFilmstripMaxHeightPx) {
        const int oldRows = m_filmstripBgra.rows;
        cv::Mat compacted;
        const int halfH = (std::max)(1, oldRows / 2);
        cv::resize(m_filmstripBgra, compacted, cv::Size(m_filmstripBgra.cols, halfH), 0.0, 0.0, cv::INTER_AREA);
        m_filmstripBgra = std::move(compacted);
        const double scaleRatio = static_cast<double>(halfH) / static_cast<double>((std::max)(1, oldRows));
        int prevEnd = 1;
        for (int& endRow : m_filmstripSegEndRows) {
            endRow = std::clamp(static_cast<int>(std::lround(static_cast<double>(endRow) * scaleRatio)), prevEnd, halfH);
            prevEnd = endRow;
        }
        if (!m_filmstripSegEndRows.empty()) {
            m_filmstripSegEndRows.back() = halfH;
        }
    }
    ++m_filmstripRevision;
}

int ScrollCapture::firstSegmentRows() const {
    if (!m_spilledHeadSegments.empty()) {
        return m_spilledHeadSegments.back().rows;
    }
    if (!m_spilledSegments.empty()) {
        return m_spilledSegments.front().rows;
    }
    if (!m_headSegments.empty()) {
        return m_headSegments.back().rows;
    }
    if (!m_segments.empty()) {
        return m_segments.front().rows;
    }
    return 0;
}

int ScrollCapture::lastSegmentRows() const {
    if (!m_spilledSegments.empty()) {
        return m_spilledSegments.back().rows;
    }
    if (!m_segments.empty()) {
        return m_segments.back().rows;
    }
    return 0;
}

void ScrollCapture::trimFirstSegmentTopRows(int trimRows, std::size_t rowBytes) {
    if (trimRows <= 0) return;
    if (!m_spilledHeadSegments.empty()) {
        auto& topSeg = m_spilledHeadSegments.back();
        const int actual = (std::min)(trimRows, (std::max)(0, topSeg.rows - 1));
        if (actual <= 0) return;
        topSeg.offset += static_cast<std::uint64_t>(actual) * rowBytes;
        topSeg.rows -= actual;
        const std::size_t cutBytes = static_cast<std::size_t>(actual) * rowBytes;
        m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
        m_totalRows.fetch_sub(actual, std::memory_order_acq_rel);
        return;
    }
    if (!m_spilledSegments.empty()) {
        auto& topSeg = m_spilledSegments.front();
        const int actual = (std::min)(trimRows, (std::max)(0, topSeg.rows - 1));
        if (actual <= 0) return;
        topSeg.offset += static_cast<std::uint64_t>(actual) * rowBytes;
        topSeg.rows -= actual;
        const std::size_t cutBytes = static_cast<std::size_t>(actual) * rowBytes;
        m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
        m_totalRows.fetch_sub(actual, std::memory_order_acq_rel);
        return;
    }
    if (!m_headSegments.empty()) {
        cv::Mat& topSeg = m_headSegments.back();
        const int actual = (std::min)(trimRows, (std::max)(0, topSeg.rows - 1));
        if (actual <= 0) return;
        topSeg = topSeg.rowRange(actual, topSeg.rows).clone();
        const std::size_t cutBytes = static_cast<std::size_t>(actual) * rowBytes;
        m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
        m_residentSegmentBytes = (m_residentSegmentBytes > cutBytes) ? (m_residentSegmentBytes - cutBytes) : 0;
        m_totalRows.fetch_sub(actual, std::memory_order_acq_rel);
        return;
    }
    if (!m_segments.empty()) {
        cv::Mat& topSeg = m_segments.front();
        const int actual = (std::min)(trimRows, (std::max)(0, topSeg.rows - 1));
        if (actual <= 0) return;
        topSeg = topSeg.rowRange(actual, topSeg.rows).clone();
        const std::size_t cutBytes = static_cast<std::size_t>(actual) * rowBytes;
        m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
        m_residentSegmentBytes = (m_residentSegmentBytes > cutBytes) ? (m_residentSegmentBytes - cutBytes) : 0;
        m_totalRows.fetch_sub(actual, std::memory_order_acq_rel);
    }
}

void ScrollCapture::trimLastSegmentBottomRows(int trimRows, std::size_t rowBytes) {
    if (trimRows <= 0) return;
    if (!m_spilledSegments.empty()) {
        auto& back = m_spilledSegments.back();
        const int actual = (std::min)(trimRows, (std::max)(0, back.rows - 1));
        if (actual <= 0) return;
        back.rows -= actual;
        const std::size_t cutBytes = static_cast<std::size_t>(actual) * rowBytes;
        m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
        m_totalRows.fetch_sub(actual, std::memory_order_acq_rel);
        return;
    }
    if (!m_segments.empty()) {
        cv::Mat& back = m_segments.back();
        const int actual = (std::min)(trimRows, (std::max)(0, back.rows - 1));
        if (actual <= 0) return;
        back = back.rowRange(0, back.rows - actual).clone();
        const std::size_t cutBytes = static_cast<std::size_t>(actual) * rowBytes;
        m_segmentBytes = (m_segmentBytes > cutBytes) ? (m_segmentBytes - cutBytes) : 0;
        m_residentSegmentBytes = (m_residentSegmentBytes > cutBytes) ? (m_residentSegmentBytes - cutBytes) : 0;
        m_totalRows.fetch_sub(actual, std::memory_order_acq_rel);
    }
}

void ScrollCapture::featherSpilledBoundary(const cv::Mat& fullCurrFrame, int currOffset, std::size_t rowBytes) {
    constexpr int kFeatherRows = 3;
    if (m_spilledSegments.empty() || m_spillPath.empty() ||
        m_segmentType != CV_8UC3 || fullCurrFrame.empty() ||
        fullCurrFrame.type() != CV_8UC3 ||
        currOffset < kFeatherRows || currOffset > fullCurrFrame.rows ||
        rowBytes == 0) {
        return;
    }

    const auto& back = m_spilledSegments.back();
    if (back.rows < kFeatherRows) return;

    const std::uint64_t tailOffset =
        back.offset + static_cast<std::uint64_t>(back.rows - kFeatherRows) * rowBytes;

    std::fstream io(m_spillPath, std::ios::binary | std::ios::in | std::ios::out);
    if (!io) return;

    cv::Mat tail(kFeatherRows, fullCurrFrame.cols, CV_8UC3);
    io.seekg(static_cast<std::streamoff>(tailOffset), std::ios::beg);
    for (int row = 0; row < kFeatherRows; ++row) {
        if (!scroll_storage::readExact(io, tail.ptr(row), rowBytes)) {
            return;
        }
    }

    scroll_storage::featherSegmentBoundary(tail, fullCurrFrame, currOffset);

    io.clear();
    io.seekp(static_cast<std::streamoff>(tailOffset), std::ios::beg);
    if (!io) return;
    scroll_storage::writeMat(io, tail);
    io.flush();
}

void ScrollCapture::featherSpilledTopBoundary(cv::Mat& newHeadSegment, const cv::Mat& fullCurrFrame,
                                              int seamRowInFrame, std::size_t rowBytes) {
    constexpr int kFeatherRows = 3;
    if (m_spillPath.empty() || m_segmentType != CV_8UC3 ||
        fullCurrFrame.empty() || fullCurrFrame.type() != CV_8UC3 ||
        seamRowInFrame < 0 || seamRowInFrame + kFeatherRows > fullCurrFrame.rows ||
        rowBytes == 0) {
        return;
    }
    (void)newHeadSegment;

    const SpilledSegment* topSeg = !m_spilledHeadSegments.empty()
        ? &m_spilledHeadSegments.back()
        : (!m_spilledSegments.empty() ? &m_spilledSegments.front() : nullptr);
    if (!topSeg || topSeg->rows < kFeatherRows) return;

    std::fstream io(m_spillPath, std::ios::binary | std::ios::in | std::ios::out);
    if (!io) return;

    cv::Mat existingTop(kFeatherRows, fullCurrFrame.cols, CV_8UC3);
    io.seekg(static_cast<std::streamoff>(topSeg->offset), std::ios::beg);
    for (int row = 0; row < kFeatherRows; ++row) {
        if (!scroll_storage::readExact(io, existingTop.ptr(row), rowBytes)) {
            return;
        }
    }

    for (int i = 0; i < kFeatherRows; ++i) {
        auto* eRow = existingTop.ptr<cv::Vec3b>(i);
        const auto* cRow = fullCurrFrame.ptr<cv::Vec3b>(seamRowInFrame + i);
        const float wCurr = static_cast<float>(kFeatherRows - i) / static_cast<float>(kFeatherRows + 1);
        const float wOld = 1.0f - wCurr;
        for (int x = 0; x < existingTop.cols; ++x) {
            if (scroll_storage::vec3L1(eRow[x], cRow[x]) <= 36) {
                eRow[x][0] = static_cast<uint8_t>(std::lround(eRow[x][0] * wOld + cRow[x][0] * wCurr));
                eRow[x][1] = static_cast<uint8_t>(std::lround(eRow[x][1] * wOld + cRow[x][1] * wCurr));
                eRow[x][2] = static_cast<uint8_t>(std::lround(eRow[x][2] * wOld + cRow[x][2] * wCurr));
            }
        }
    }

    io.clear();
    io.seekp(static_cast<std::streamoff>(topSeg->offset), std::ios::beg);
    if (!io) return;
    scroll_storage::writeMat(io, existingTop);
    io.flush();
}

void ScrollCapture::updateStaticSidebarsLocked(const cv::Mat& prevFrame, const cv::Mat& currFrame,
                                               const ScrollFrameTransition& tr) {
    using namespace scroll_storage;
    if (prevFrame.empty() || currFrame.empty() ||
        prevFrame.type() != CV_8UC3 || currFrame.type() != CV_8UC3 ||
        prevFrame.cols != currFrame.cols) {
        return;
    }

    const ScrollStaticHorizontalMargins hm = detectStaticHorizontalMargins(
        prevFrame, currFrame, tr.stickyTopRows, tr.stickyBottomRows);
    const int refH = (std::min)(prevFrame.rows, currFrame.rows);
    const int dynTop = std::clamp(tr.stickyTopRows, 0, refH);
    const int dynBottom = std::clamp(refH - tr.stickyBottomRows, dynTop, refH);
    const int dynH = (std::max)(1, dynBottom - dynTop);

    if (hm.leftCols >= kStaticLeftMinCols) {
        if (m_knownStickyLeftCols == 0) {
            m_knownStickyLeftCols = hm.leftCols;
            m_knownStickyLeftDivider = hm.leftDividerCols;
            m_knownStickyLeftHits = hm.leftHasStrongEvidence ? 2 : 1;
        } else if (std::abs(hm.leftCols - m_knownStickyLeftCols) <= 4) {
            m_knownStickyLeftCols = (m_knownStickyLeftCols + hm.leftCols) / 2;
            m_knownStickyLeftDivider = (std::max)(m_knownStickyLeftDivider, hm.leftDividerCols);
            ++m_knownStickyLeftHits;
        }
        if (m_knownStickyLeftHits >= 2 && !m_hasStickyLeftBg) {
            const int fillW = (std::max)(1, m_knownStickyLeftCols - std::clamp(m_knownStickyLeftDivider, 0, 2));
            m_hasStickyLeftBg = sampleDominantRegionColor(
                prevFrame, cv::Rect(0, dynTop, fillW, dynH), m_knownStickyLeftBg);
        }
    }

    if (hm.rightCols >= kStaticRightMinCols) {
        if (m_knownStickyRightCols == 0) {
            m_knownStickyRightCols = hm.rightCols;
            m_knownStickyRightDivider = hm.rightDividerCols;
            m_knownStickyRightHits = hm.rightHasStrongEvidence ? 2 : 1;
        } else if (std::abs(hm.rightCols - m_knownStickyRightCols) <= 4) {
            m_knownStickyRightCols = (m_knownStickyRightCols + hm.rightCols) / 2;
            m_knownStickyRightDivider = (std::max)(m_knownStickyRightDivider, hm.rightDividerCols);
            ++m_knownStickyRightHits;
        }
        if (m_knownStickyRightHits >= 2 && !m_hasStickyRightBg) {
            const int keepDiv = std::clamp(m_knownStickyRightDivider, 0, 2);
            const int startX = std::clamp(prevFrame.cols - m_knownStickyRightCols + keepDiv, 0, prevFrame.cols - 1);
            const int fillW = (std::max)(1, prevFrame.cols - startX);
            m_hasStickyRightBg = sampleDominantRegionColor(
                prevFrame, cv::Rect(startX, dynTop, fillW, dynH), m_knownStickyRightBg);
        }
    }
}

void ScrollCapture::applySidebarSuppressionToSegmentLocked(cv::Mat& segment, bool isPrepend, bool firstTransitionBlend) {
    const int leftCols = (m_knownStickyLeftHits >= 2 && m_hasStickyLeftBg) ? m_knownStickyLeftCols : 0;
    const int rightCols = (m_knownStickyRightHits >= 2 && m_hasStickyRightBg) ? m_knownStickyRightCols : 0;
    if (leftCols <= 0 && rightCols <= 0) return;

    const cv::Mat* topBlendRow = (!isPrepend && firstTransitionBlend && !m_firstFrameBottomRow.empty())
        ? &m_firstFrameBottomRow : nullptr;
    const cv::Mat* botBlendRow = (isPrepend && firstTransitionBlend && !m_firstFrameTopRow.empty())
        ? &m_firstFrameTopRow : nullptr;

    scroll_storage::suppressSidebarsInPatch(
        segment,
        leftCols, m_knownStickyLeftDivider, m_knownStickyLeftBg, m_hasStickyLeftBg,
        rightCols, m_knownStickyRightDivider, m_knownStickyRightBg, m_hasStickyRightBg,
        topBlendRow, botBlendRow);

    if (!isPrepend && firstTransitionBlend) {
        m_firstDownwardSidebarBlended = true;
    }
    if (isPrepend && firstTransitionBlend) {
        m_firstUpwardSidebarBlended = true;
    }
}

void ScrollCapture::handleBackwardVerticalFrame(const cv::Mat& frame, const ScrollFrameTransition& tr) {
    if (frame.empty() || !tr.isBackwardScroll || tr.signedScrollDelta >= 0) return;

    std::unique_lock<std::recursive_mutex> lock(m_captureMutex);
    if (!m_worldInitialized || m_lastFrame.empty()) {
        return;
    }
    if (frame.cols != m_segmentWidth.load(std::memory_order_acquire) || frame.type() != m_segmentType) {
        return;
    }

    updateStaticSidebarsLocked(m_lastFrame, frame, tr);

    const int newViewTop = m_currentViewTopY + tr.signedScrollDelta;
    if (newViewTop >= m_worldMinY) {
        // 画布内回看（纯粹重定位）：仅更新当前世界视口游标与雷达位置，零重复拼接、零污染已采像素
        m_currentViewTopY = newViewTop;
        m_currentViewHeight = frame.rows;
        m_lastFrame = frame.clone();
        updateVerticalRadarLocked(false);
        return;
    }

    // 向上越顶补帧（Top Prepend）：仅前插真正超出 m_worldMinY 的全新顶部行数
    const int prependRows = m_worldMinY - newViewTop;
    lock.unlock();
    prependFrame(frame, tr, prependRows);
}

void ScrollCapture::prependFrame(const cv::Mat& frame, const ScrollFrameTransition& tr, int prependRows) {
    if (frame.empty() || prependRows <= 0) return;
    const std::size_t rowBytes = static_cast<std::size_t>(frame.cols) * frame.elemSize();
    if (rowBytes == 0) return;

    std::unique_lock<std::recursive_mutex> lock(m_captureMutex);
    if (!m_worldInitialized) return;

    const int expectedWidth = m_segmentWidth.load(std::memory_order_acquire);
    if (frame.cols != expectedWidth || frame.type() != m_segmentType) {
        return;
    }

    int effectiveStickyTop = tr.stickyTopRows;
    if (effectiveStickyTop >= 12) {
        if (m_knownStickyTop > 0 && std::abs(effectiveStickyTop - m_knownStickyTop) <= 10) {
            m_knownStickyTop = (m_knownStickyTop + effectiveStickyTop) / 2;
            ++m_knownStickyTopHits;
        } else if (m_knownStickyTopHits < 2) {
            m_knownStickyTop = effectiveStickyTop;
            m_knownStickyTopHits = 1;
        }
    } else if (m_knownStickyTopHits >= 2 && m_knownStickyTop >= 12) {
        effectiveStickyTop = m_knownStickyTop;
    }

    const int topSegRows = firstSegmentRows();
    const int maxPrepend = (std::max)(1, frame.rows - std::clamp(tr.stickyBottomRows, 0, frame.rows - 1));
    const int safePrependRows = std::clamp(prependRows, 1, maxPrepend);
    const int trimTopRows = std::clamp(
        (std::min)({effectiveStickyTop, (std::max)(0, topSegRows - 1),
                    (std::max)(0, frame.rows - tr.stickyBottomRows - safePrependRows)}),
        0, frame.rows - 1);
    const int headSegRows = std::clamp(trimTopRows + safePrependRows, 1, frame.rows);

    const std::size_t trimBytes = static_cast<std::size_t>(trimTopRows) * rowBytes;
    const std::size_t effectiveCurrentBytes = (m_segmentBytes > trimBytes) ? (m_segmentBytes - trimBytes) : 0;
    const std::size_t additionalBytes = static_cast<std::size_t>(headSegRows) * rowBytes;

    if (m_options.maxOutputBytes > 0 &&
        (additionalBytes > m_options.maxOutputBytes ||
         effectiveCurrentBytes > m_options.maxOutputBytes - additionalBytes)) {
        m_autoScrolling.store(false, std::memory_order_release);
        if (m_options.interactiveHoldAtBottom && m_frameCount.load(std::memory_order_acquire) > 0) {
            m_runtimeState.store(ScrollRuntimeState::HoldAtBottom, std::memory_order_release);
        } else {
            m_terminalError = tools3000::core::trUtf8Cstr("长截图已达到安全内存上限，已保留当前结果", "Reached safe memory limit; partial result kept");
            m_running.store(false, std::memory_order_release);
        }
        return;
    }

    if (!m_firstUpwardSidebarBlended && m_lastFrame.rows > trimTopRows) {
        m_firstFrameTopRow = m_lastFrame.row(trimTopRows).clone();
    }

    cv::Mat headSegment = frame.rowRange(0, headSegRows).clone();
    applySidebarSuppressionToSegmentLocked(headSegment, /*isPrepend=*/true, !m_firstUpwardSidebarBlended);

    const bool isSpilledNow = (!m_spilledSegments.empty() || !m_spilledHeadSegments.empty());
    const std::size_t effectiveResidentBytes =
        (!isSpilledNow && m_residentSegmentBytes > trimBytes)
            ? (m_residentSegmentBytes - trimBytes)
            : m_residentSegmentBytes;
    const bool mustSpill = isSpilledNow ||
        (m_options.maxInMemoryStagingBytes > 0 &&
         (additionalBytes > m_options.maxInMemoryStagingBytes ||
          effectiveResidentBytes > m_options.maxInMemoryStagingBytes - additionalBytes));

    if (mustSpill) {
        if (!spillResidentSegments()) {
            m_terminalError = tools3000::core::trUtf8Cstr("长截图临时存储不可用，已安全停止", "Temporary storage unavailable for scrolling capture");
            m_autoScrolling.store(false, std::memory_order_release);
            m_running.store(false, std::memory_order_release);
            return;
        }
        if (trimTopRows > 0) {
            trimFirstSegmentTopRows(trimTopRows, rowBytes);
        }
        featherSpilledTopBoundary(headSegment, frame, headSegRows, rowBytes);
        if (!prependSpilledSegment(headSegment)) {
            m_terminalError = tools3000::core::trUtf8Cstr("长截图临时存储不可用，已安全停止", "Temporary storage unavailable for scrolling capture");
            m_autoScrolling.store(false, std::memory_order_release);
            m_running.store(false, std::memory_order_release);
            return;
        }
    } else {
        if (trimTopRows > 0) {
            trimFirstSegmentTopRows(trimTopRows, rowBytes);
        }
        cv::Mat* existingTopSeg = !m_headSegments.empty()
            ? &m_headSegments.back()
            : (!m_segments.empty() ? &m_segments.front() : nullptr);
        constexpr int kFeatherRows = 3;
        if (existingTopSeg && existingTopSeg->type() == CV_8UC3 && frame.type() == CV_8UC3 &&
            existingTopSeg->rows >= kFeatherRows && headSegRows + kFeatherRows <= frame.rows) {
            for (int i = 0; i < kFeatherRows; ++i) {
                auto* eRow = existingTopSeg->ptr<cv::Vec3b>(i);
                const auto* cRow = frame.ptr<cv::Vec3b>(headSegRows + i);
                const float wCurr = static_cast<float>(kFeatherRows - i) / static_cast<float>(kFeatherRows + 1);
                const float wOld = 1.0f - wCurr;
                for (int x = 0; x < existingTopSeg->cols; ++x) {
                    if (scroll_storage::vec3L1(eRow[x], cRow[x]) <= 36) {
                        eRow[x][0] = static_cast<uint8_t>(std::lround(eRow[x][0] * wOld + cRow[x][0] * wCurr));
                        eRow[x][1] = static_cast<uint8_t>(std::lround(eRow[x][1] * wOld + cRow[x][1] * wCurr));
                        eRow[x][2] = static_cast<uint8_t>(std::lround(eRow[x][2] * wOld + cRow[x][2] * wCurr));
                    }
                }
            }
        }
        m_headSegments.push_back(headSegment);
        m_residentSegmentBytes += additionalBytes;
    }

    m_segmentWasPrepended.push_back(true);
    m_segmentBytes += additionalBytes;
    const int totalRowsAfter = m_totalRows.fetch_add(headSegRows, std::memory_order_acq_rel) + headSegRows;
    m_worldMinY -= safePrependRows;
    m_currentViewTopY = m_worldMinY;
    m_currentViewHeight = frame.rows;

    // 同步平移已有顶/底原位裁切点，确保裁切线稳固锚定在用户选定的原内容行
    const int curCropTop = m_pendingCropTopRow.load(std::memory_order_acquire);
    const int curCropBot = m_pendingCropBottomRow.load(std::memory_order_acquire);
    if (curCropTop > 0 || curCropBot > 0) {
        m_pendingCropTopRow.store(curCropTop + safePrependRows, std::memory_order_release);
        if (curCropBot > 0) {
            m_pendingCropBottomRow.store(curCropBot + safePrependRows, std::memory_order_release);
        }
    }

    prependFilmstripSegmentLocked(headSegment, trimTopRows, totalRowsAfter);
    updateVerticalRadarLocked(/*extendedEdgeFlash=*/true);
    m_lastFrame = frame.clone();
    const int newCount = m_frameCount.fetch_add(1, std::memory_order_acq_rel) + 1;

    LOG_DEBUG("ScrollCapture top-prepend stitched: prependRows={}, totalRows={}, frames={}",
              safePrependRows, totalRowsAfter, newCount);

    ScrollProgressCallback progressCb = m_progressCb;
    cv::Mat recentPreview;
    if (progressCb) {
        recentPreview = buildRecentPreview((std::max)(frame.rows, frame.rows * 2));
    }
    lock.unlock();

    if (progressCb) {
        progressCb(recentPreview, newCount);
    }
}

bool ScrollCapture::spillResidentSegments() {
    if (!m_spilledSegments.empty() || !m_spilledHeadSegments.empty()) return true;
    std::filesystem::path stagingDirectory = m_options.stagingDirectory;
    if (stagingDirectory.empty()) {
        wchar_t tempDirectory[MAX_PATH]{};
        const DWORD tempLength = GetTempPathW(MAX_PATH, tempDirectory);
        if (tempLength == 0 || tempLength >= MAX_PATH) return false;
        stagingDirectory = tempDirectory;
    }
    std::error_code directoryError;
    if (!std::filesystem::is_directory(stagingDirectory, directoryError) || directoryError) return false;
    wchar_t temporaryName[MAX_PATH]{};
    if (!GetTempFileNameW(stagingDirectory.c_str(), L"EZT", 0, temporaryName)) return false;
    const std::filesystem::path spillPath = temporaryName;
    std::uint64_t writeOffset = 0;
    std::vector<SpilledSegment> headRecords;
    std::vector<SpilledSegment> records;

    std::ofstream output(spillPath, std::ios::binary | std::ios::trunc);
    if (!output) {
        std::error_code error;
        std::filesystem::remove(spillPath, error);
        return false;
    }
    auto flushVec = [&](const std::vector<cv::Mat>& src, std::vector<SpilledSegment>& dst) -> bool {
        for (const cv::Mat& segment : src) {
            if (!segment.isContinuous()) return false;
            const std::size_t bytes = segment.total() * segment.elemSize();
            if (!scroll_storage::writeMat(output, segment)) return false;
            dst.push_back({writeOffset, segment.rows});
            writeOffset += bytes;
        }
        return true;
    };
    if (!flushVec(m_headSegments, headRecords) || !flushVec(m_segments, records)) {
        output.close();
        std::error_code error;
        std::filesystem::remove(spillPath, error);
        return false;
    }
    output.close();
    if (!output) {
        std::error_code error;
        std::filesystem::remove(spillPath, error);
        return false;
    }

    m_spillPath = spillPath;
    m_spilledHeadSegments = std::move(headRecords);
    m_spilledSegments = std::move(records);
    m_spillWriteOffset = writeOffset;
    m_headSegments.clear();
    m_segments.clear();
    m_residentSegmentBytes = 0;
    return true;
}

bool ScrollCapture::appendSpilledSegment(const cv::Mat& segment) {
    if (m_spillPath.empty() || !segment.isContinuous()) return false;
    const std::size_t bytes = segment.total() * segment.elemSize();
    std::ofstream output(m_spillPath, std::ios::binary | std::ios::app);
    if (!output) return false;
    output.seekp(0, std::ios::end);
    const std::streampos endPos = output.tellp();
    const std::uint64_t segOffset = (endPos >= 0) ? static_cast<std::uint64_t>(endPos) : m_spillWriteOffset;
    if (!scroll_storage::writeMat(output, segment)) return false;
    output.close();
    if (!output) return false;
    m_spilledSegments.push_back({segOffset, segment.rows});
    m_spillWriteOffset = segOffset + bytes;
    return true;
}

bool ScrollCapture::prependSpilledSegment(const cv::Mat& segment) {
    if (m_spillPath.empty() || !segment.isContinuous()) return false;
    const std::size_t bytes = segment.total() * segment.elemSize();
    std::ofstream output(m_spillPath, std::ios::binary | std::ios::app);
    if (!output) return false;
    output.seekp(0, std::ios::end);
    const std::streampos endPos = output.tellp();
    const std::uint64_t segOffset = (endPos >= 0) ? static_cast<std::uint64_t>(endPos) : m_spillWriteOffset;
    if (!scroll_storage::writeMat(output, segment)) return false;
    output.close();
    if (!output) return false;
    m_spilledHeadSegments.push_back({segOffset, segment.rows});
    m_spillWriteOffset = segOffset + bytes;
    return true;
}

void ScrollCapture::clearStorage() {
    std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
    m_headSegments.clear();
    m_headSegments.shrink_to_fit();
    m_segments.clear();
    m_segments.shrink_to_fit();
    m_segmentWasPrepended.clear();
    m_lastFrame.release();
    m_segmentBytes = 0;
    m_residentSegmentBytes = 0;
    m_spilledHeadSegments.clear();
    m_spilledHeadSegments.shrink_to_fit();
    m_spilledSegments.clear();
    m_spilledSegments.shrink_to_fit();
    m_spillWriteOffset = 0;
    m_segmentWidth.store(0, std::memory_order_release);
    m_totalRows.store(0, std::memory_order_release);
    m_segmentType = -1;
    m_knownStickyTop = 0;
    m_knownStickyTopHits = 0;
    m_knownStickyBottom = 0;
    m_knownStickyBottomHits = 0;
    m_worldInitialized = false;
    m_worldMinY = 0;
    m_worldMaxY = 0;
    m_currentViewTopY = 0;
    m_currentViewHeight = 0;
    m_knownStickyLeftCols = 0;
    m_knownStickyLeftDivider = 0;
    m_knownStickyLeftHits = 0;
    m_knownStickyLeftBg = cv::Vec3b{0, 0, 0};
    m_hasStickyLeftBg = false;
    m_knownStickyRightCols = 0;
    m_knownStickyRightDivider = 0;
    m_knownStickyRightHits = 0;
    m_knownStickyRightBg = cv::Vec3b{0, 0, 0};
    m_hasStickyRightBg = false;
    m_firstFrameTopRow.release();
    m_firstFrameBottomRow.release();
    m_firstDownwardSidebarBlended = false;
    m_firstUpwardSidebarBlended = false;
    resetViewportRadar();
    m_filmstripBgra.release();
    m_filmstripSegEndRows.clear();
    m_filmstripRevision = 0;
    m_pendingCropTopRow.store(0, std::memory_order_release);
    m_pendingCropBottomRow.store(0, std::memory_order_release);
    m_pendingCropLeftCol.store(0, std::memory_order_release);
    m_pendingCropRightCol.store(0, std::memory_order_release);
    m_panStickyLeftCols.store(0, std::memory_order_release);
    m_panStickyTopRows.store(0, std::memory_order_release);
    m_panCanUndo.store(false, std::memory_order_release);
    if (!m_spillPath.empty()) {
        std::error_code error;
        std::filesystem::remove(m_spillPath, error);
        if (error) LOG_WARN("无法删除长截图临时文件: {}", error.message());
        m_spillPath.clear();
    }
}

cv::Mat ScrollCapture::buildStitchedImage() const {
    std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
    if (m_segments.empty() && m_headSegments.empty() &&
        m_spilledSegments.empty() && m_spilledHeadSegments.empty()) {
        return {};
    }
    if (m_spilledSegments.empty() && m_spilledHeadSegments.empty()) {
        if (isPanCapture() && m_headSegments.empty() && m_segments.size() == 1) return m_segments.front();
        if (m_headSegments.empty()) {
            cv::Mat stitched;
            cv::vconcat(m_segments, stitched);
            return stitched;
        }
        std::vector<cv::Mat> ordered;
        ordered.reserve(m_headSegments.size() + m_segments.size());
        for (auto it = m_headSegments.rbegin(); it != m_headSegments.rend(); ++it) {
            if (!it->empty()) ordered.push_back(*it);
        }
        for (const auto& seg : m_segments) {
            if (!seg.empty()) ordered.push_back(seg);
        }
        if (ordered.empty()) return {};
        cv::Mat stitched;
        cv::vconcat(ordered, stitched);
        return stitched;
    }
    const int segWidth = m_segmentWidth.load(std::memory_order_acquire);
    if (segWidth <= 0 || m_segmentType < 0 || m_spillPath.empty()) return {};
    std::uint64_t totalRows = 0;
    for (auto it = m_spilledHeadSegments.rbegin(); it != m_spilledHeadSegments.rend(); ++it) {
        if (it->rows > 0) totalRows += static_cast<std::uint64_t>(it->rows);
    }
    for (const auto& segment : m_spilledSegments) {
        if (segment.rows > 0) totalRows += static_cast<std::uint64_t>(segment.rows);
    }
    if (totalRows == 0 || totalRows > static_cast<std::uint64_t>((std::numeric_limits<int>::max)())) return {};
    cv::Mat stitched(static_cast<int>(totalRows), segWidth, m_segmentType);
    std::ifstream input(m_spillPath, std::ios::binary);
    if (!input) return {};
    const std::size_t rowBytes = static_cast<std::size_t>(segWidth) * stitched.elemSize();
    int destinationRow = 0;
    auto readSpilledSegment = [&](const SpilledSegment& segment) -> bool {
        if (segment.rows <= 0) return true;
        input.seekg(static_cast<std::streamoff>(segment.offset), std::ios::beg);
        for (int row = 0; row < segment.rows; ++row) {
            if (!scroll_storage::readExact(input, stitched.ptr(destinationRow + row), rowBytes)) return false;
        }
        destinationRow += segment.rows;
        return true;
    };
    for (auto it = m_spilledHeadSegments.rbegin(); it != m_spilledHeadSegments.rend(); ++it) {
        if (!readSpilledSegment(*it)) return {};
    }
    for (const auto& segment : m_spilledSegments) {
        if (!readSpilledSegment(segment)) return {};
    }
    return stitched;
}

cv::Mat ScrollCapture::buildRecentPreview(int maxRows) const {
    std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
    if ((m_segments.empty() && m_headSegments.empty() &&
         m_spilledSegments.empty() && m_spilledHeadSegments.empty()) || maxRows <= 0) {
        return {};
    }
    if (!m_spilledSegments.empty() || !m_spilledHeadSegments.empty()) {
        const int segWidth = m_segmentWidth.load(std::memory_order_acquire);
        if (segWidth <= 0 || m_segmentType < 0 || m_spillPath.empty()) return {};
        std::vector<SpilledSegment> bottomToTop;
        bottomToTop.reserve(m_spilledSegments.size() + m_spilledHeadSegments.size());
        for (auto it = m_spilledSegments.rbegin(); it != m_spilledSegments.rend(); ++it) {
            if (it->rows > 0) bottomToTop.push_back(*it);
        }
        for (const auto& seg : m_spilledHeadSegments) {
            if (seg.rows > 0) bottomToTop.push_back(seg);
        }
        int rowsToRead = 0;
        for (const auto& seg : bottomToTop) {
            if (rowsToRead >= maxRows) break;
            rowsToRead += (std::min)(seg.rows, maxRows - rowsToRead);
        }
        if (rowsToRead <= 0) return {};
        cv::Mat preview(rowsToRead, segWidth, m_segmentType);
        std::ifstream input(m_spillPath, std::ios::binary);
        if (!input) return {};
        const std::size_t rowBytes = static_cast<std::size_t>(segWidth) * preview.elemSize();
        int destinationRow = rowsToRead;
        int remaining = rowsToRead;
        for (const auto& seg : bottomToTop) {
            if (remaining <= 0) break;
            const int take = (std::min)(seg.rows, remaining);
            destinationRow -= take;
            const std::uint64_t sourceOffset = seg.offset + static_cast<std::uint64_t>(seg.rows - take) * rowBytes;
            input.seekg(static_cast<std::streamoff>(sourceOffset), std::ios::beg);
            for (int row = 0; row < take; ++row) {
                if (!scroll_storage::readExact(input, preview.ptr(destinationRow + row), rowBytes)) return {};
            }
            remaining -= take;
        }
        return preview;
    }
    std::vector<cv::Mat> pieces;
    int remaining = maxRows;
    for (auto it = m_segments.rbegin(); it != m_segments.rend() && remaining > 0; ++it) {
        if (it->rows <= 0) continue;
        const int rows = (std::min)(it->rows, remaining);
        pieces.push_back((*it)(cv::Rect(0, it->rows - rows, it->cols, rows)));
        remaining -= rows;
    }
    for (auto it = m_headSegments.begin(); it != m_headSegments.end() && remaining > 0; ++it) {
        if (it->rows <= 0) continue;
        const int rows = (std::min)(it->rows, remaining);
        pieces.push_back((*it)(cv::Rect(0, it->rows - rows, it->cols, rows)));
        remaining -= rows;
    }
    if (pieces.empty()) return {};
    std::reverse(pieces.begin(), pieces.end());
    cv::Mat preview;
    cv::vconcat(pieces, preview);
    return preview;
}

}  // namespace tools3000::capture
