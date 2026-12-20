// ─────────────────────────────────────────────────────────────────────────────
// ScrollCapturePan.cpp — 横向与全向手动平移长截图工作循环
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/ScrollCapture.h"
#include "capture/ScrollPanCanvas.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"

#include <dwmapi.h>
#include <opencv2/imgproc.hpp>

namespace tools3000::capture {

void ScrollCapture::panCaptureLoop() {
    tools3000::core::TraceId::Scope scope;
    std::string error;
    try {
        ScrollPanCanvas canvas;
        if (!isSyntheticMemoryBackendId(m_captureBackend->info().id)) {
            DwmFlush();
            std::this_thread::sleep_for(std::chrono::milliseconds(55));
        }
        const bool horizontal = mode() == ScrollMode::Horizontal;
        const auto limit = std::max(1, m_options.maxFrames);
        int failures = 0;
        while (isRunning()) {
            if (isPaused()) {
                std::this_thread::sleep_for(std::chrono::milliseconds(30));
                continue;
            }
            const auto started = std::chrono::steady_clock::now();
            auto frame = captureRegion(m_options.captureRect);
            if (frame.empty()) {
                if (++failures >= 5) {
                    error = tools3000::core::trUtf8Cstr("屏幕捕获失败", "Screen capture failed");
                    break;
                }
            } else {
                failures = 0;
                auto result = canvas.add(frame, horizontal, m_options.maxOutputBytes, &m_captureMutex);
                m_overlapLost.store(result == ScrollPanCanvas::Result::Lost);
                if (result == ScrollPanCanvas::Result::Limit) {
                    if (canvas.image().empty() || !m_options.interactiveHoldAtBottom) {
                        error = tools3000::core::trUtf8Cstr("已达到图像大小上限", "Image size limit reached");
                        break;
                    }
                    m_runtimeState.store(ScrollRuntimeState::HoldAtBottom);
                    m_autoScrolling.store(false);
                } else if (result == ScrollPanCanvas::Result::Updated) {
                    const auto& image = canvas.image();
                    // Pan frames may expand on any edge. Rebuild a bounded snapshot
                    // outside the lock so the dock never waits for a full image resize.
                    const double ratio = std::min({1., double(kFilmstripMaxWidthPx) / image.cols,
                                                   double(kFilmstripMaxHeightPx) / image.rows});
                    cv::Mat preview, strip;
                    cv::resize(image, preview, {std::max(1, cvRound(image.cols * ratio)),
                                               std::max(1, cvRound(image.rows * ratio))},
                               0, 0, cv::INTER_LINEAR);
                    cv::cvtColor(preview, strip, cv::COLOR_BGR2BGRA);
                    ScrollProgressCallback progress;
                    const int count = m_frameCount.fetch_add(1) + 1;
                    {
                        std::lock_guard<std::recursive_mutex> lock(m_captureMutex);
                        m_segments.assign(1, image);
                        m_segmentWidth.store(image.cols);
                        m_totalRows.store(image.rows);
                        m_segmentType = image.type();
                        m_segmentBytes = m_residentSegmentBytes = image.total() * image.elemSize();
                        m_filmstripBgra = std::move(strip);
                        m_filmstripSegEndRows.assign(1, m_filmstripBgra.rows);
                        ++m_filmstripRevision;
                        progress = m_progressCb;
                    }
                    if (progress) progress(preview, count);
                    if (count >= limit) {
                        if (!m_options.interactiveHoldAtBottom) break;
                        m_autoScrolling.store(false);
                        m_runtimeState.store(ScrollRuntimeState::HoldAtBottom);
                    }
                }
            }
            // No synthetic wheel, focus changes or cursor moves in either pan mode.
            const auto speed = scrollSpeedPreset();
            const int interval = speed == ScrollSpeedPreset::Fast ? 55 :
                                 speed == ScrollSpeedPreset::Slow ? 150 : 90;
            std::this_thread::sleep_until(started + std::chrono::milliseconds(interval));
        }
    } catch (const std::exception& e) {
        error = e.what();
    } catch (...) {
        error = tools3000::core::trUtf8Cstr("未知错误", "Unknown error");
    }
    m_autoScrolling.store(false);
    m_running.store(false);
    m_runtimeState.store(ScrollRuntimeState::Idle);
    deliverCompletion(error);
    m_workerInLoop.store(false);
}

} // namespace tools3000::capture
