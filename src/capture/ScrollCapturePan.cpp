// ─────────────────────────────────────────────────────────────────────────────
// ScrollCapturePan.cpp — 统一工作调度、会话内热切方向、双通道横向自动滚动、
//                        全向/横向撤销接入与 4 边 1:1 高清裁切源带提取
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/ScrollCapture.h"
#include "capture/ScrollCaptureStorage.h"
#include "capture/ScrollPanCanvas.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"

#include <dwmapi.h>
#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <chrono>
#include <cmath>
#include <fstream>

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
            auto result = canvas.add(frame, horizontal, m_options.maxOutputBytes, &m_captureMutex);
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
            } else if (result == ScrollPanCanvas::Result::Updated) {
                m_overlapLost.store(false, std::memory_order_release);
                m_lastTooFastTickMs.store(0, std::memory_order_release);
                const int count = m_frameCount.fetch_add(1, std::memory_order_acq_rel) + 1;
                publishCanvasImage(canvas.image(), count, canvas.canUndo());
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
        (m_segments.empty() && m_spilledSegments.empty())) {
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

    if (!m_spilledSegments.empty()) {
        if (m_spillPath.empty()) return false;
        std::ifstream input(m_spillPath, std::ios::binary);
        if (!input) return false;
        const std::size_t rowBytes = static_cast<std::size_t>(fullW) * raw.elemSize();
        int segStart = 0;
        for (const auto& seg : m_spilledSegments) {
            if (seg.rows <= 0) continue;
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
            if (segStart >= r1) break;
        }
    } else {
        int segStart = 0;
        for (const auto& seg : m_segments) {
            if (seg.rows <= 0) continue;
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
            if (segStart >= r1) break;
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
        (m_segments.empty() && m_spilledSegments.empty())) {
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

    if (!m_spilledSegments.empty()) {
        if (m_spillPath.empty()) return false;
        std::ifstream input(m_spillPath, std::ios::binary);
        if (!input) return false;
        const std::size_t elemSize = raw.elemSize();
        const std::size_t fullRowBytes = static_cast<std::size_t>(fullW) * elemSize;
        const std::size_t subRowBytes = static_cast<std::size_t>(sliceCols) * elemSize;
        const std::uint64_t colByteOff = static_cast<std::uint64_t>(c0) * elemSize;
        int segStart = 0;
        for (const auto& seg : m_spilledSegments) {
            if (seg.rows <= 0) continue;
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
            if (segStart >= r1) break;
        }
    } else {
        int segStart = 0;
        for (const auto& seg : m_segments) {
            if (seg.rows <= 0) continue;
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
            if (segStart >= r1) break;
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

}  // namespace tools3000::capture
