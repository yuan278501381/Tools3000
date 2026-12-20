#pragma once

#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <cmath>
#include <optional>
#include <mutex>

namespace tools3000::capture {

// One capture worker owns this canvas. Coordinates refer to the content under
// the viewport, so moving back over a previously seen area never appends it.
class ScrollPanCanvas {
public:
    enum class Result { Updated, Unchanged, Lost, Limit };

    const cv::Mat& image() const { return canvas_; }

    Result add(const cv::Mat& frame, bool horizontal, size_t budget,
               std::recursive_mutex* publishedImageMutex = nullptr) {
        if (frame.empty() || frame.type() != CV_8UC3 ||
            (!previous_.empty() && frame.size() != previous_.size())) return Result::Lost;
        if (!fits(frame.size(), budget)) return Result::Limit;
        cv::Point origin;
        if (!previous_.empty()) {
            if (cv::norm(previous_, frame, cv::NORM_INF) == 0) return Result::Unchanged;
            auto shift = displacement(previous_, frame, horizontal);
            if (!shift) return Result::Lost;
            if (*shift == cv::Point{}) return Result::Unchanged;
            origin = position_ + *shift;
        }
        const cv::Rect bounds = cv::Rect({}, canvas_.size()) | cv::Rect(origin, frame.size());
        if (!fits(bounds.size(), budget)) return Result::Limit;
        if (bounds.size() != canvas_.size()) {
            cv::Mat expanded(bounds.size(), frame.type(), cv::Scalar::all(255));
            if (!canvas_.empty()) canvas_.copyTo(expanded(cv::Rect(-bounds.tl(), canvas_.size())));
            canvas_ = std::move(expanded);
        }
        position_ = origin - bounds.tl();
        {
            // The filmstrip magnifier may read an already published canvas.
            std::unique_lock<std::recursive_mutex> guard;
            if (publishedImageMutex) guard = std::unique_lock(*publishedImageMutex);
            frame.copyTo(canvas_(cv::Rect(position_, frame.size())));
        }
        previous_ = frame.clone();
        return Result::Updated;
    }

private:
    static bool fits(cv::Size s, size_t budget) {
        return s.width <= 32767 && s.height <= 32767 &&
               size_t(s.width) * s.height <= budget / 3;
    }

    // Estimate translation on a bounded grayscale image. The FFT wraps large
    // displacements, so also verify the alternative on each axis at full scale.
    static std::optional<cv::Point> displacement(const cv::Mat& a, const cv::Mat& b, bool horizontal) {
        if (a.cols < 24 || a.rows < 24) return {};
        const double scale = std::min(1., 640. / std::max(a.cols, a.rows));
        const cv::Size small(std::max(16, cvRound(a.cols * scale)),
                             std::max(16, cvRound(a.rows * scale)));
        auto prepare = [&](const cv::Mat& src) {
            cv::Mat gray, reduced;
            cv::cvtColor(src, gray, cv::COLOR_BGR2GRAY);
            cv::resize(gray, reduced, small, 0, 0, cv::INTER_AREA);
            reduced.convertTo(reduced, CV_32F);
            reduced -= cv::mean(reduced)[0];
            return reduced;
        };
        auto before = prepare(a), after = prepare(b);
        double confidence = 0;
        const auto raw = cv::phaseCorrelate(after, before, cv::noArray(), &confidence);
        if (!std::isfinite(raw.x) || !std::isfinite(raw.y) || !(confidence > 0.055)) return {};
        const double sx = double(a.cols) / small.width, sy = double(a.rows) / small.height;
        const int radius = std::clamp(cvCeil(2.5 * std::max(sx, sy)), 3, 48);
        const cv::Rect full(cv::Point{}, a.size());
        std::optional<cv::Point> accepted;
        for (int ix : {0, raw.x > 0 ? -1 : 1}) {
            for (int iy : {0, raw.y > 0 ? -1 : 1}) {
                cv::Point delta(cvRound((raw.x + ix * cv::getOptimalDFTSize(small.width)) * sx),
                                cvRound((raw.y + iy * cv::getOptimalDFTSize(small.height)) * sy));
                if (horizontal && std::abs(delta.y) > radius) continue;
                if (horizontal) delta.y = 0;
                auto common = full & (full - delta);
                if (common.area() < full.area() / 4 || common.width < 12 || common.height < 12) continue;

                // Choose a textured patch, avoiding blank margins and solid backgrounds.
                const cv::Size patch(std::min(112, common.width / 2), std::min(96, common.height / 2));
                cv::Rect best;
                double energy = 0;
                for (int y : {1, 2, 3}) for (int x : {1, 2, 3}) {
                    cv::Rect r(common.x + (common.width - patch.width) * x / 4,
                               common.y + (common.height - patch.height) * y / 4, patch.width, patch.height);
                    cv::Scalar mean, sd;
                    cv::meanStdDev(b(r), mean, sd);
                    if (sd.dot(sd) > energy) {
                        energy = sd.dot(sd);
                        best = r;
                    }
                }
                if (energy < 12) continue;
                cv::Rect search = best + delta;
                search.x -= radius;
                search.width += 2 * radius;
                if (!horizontal) {
                    search.y -= radius;
                    search.height += 2 * radius;
                }
                search &= full;
                cv::Mat scores;
                cv::matchTemplate(a(search), b(best), scores, cv::TM_CCOEFF_NORMED);
                double peak;
                cv::Point where;
                cv::minMaxLoc(scores, nullptr, &peak, nullptr, &where);
                if (peak < .85) continue;
                delta = search.tl() + where - best.tl();
                common = full & (full - delta);
                if (common.area() < full.area() / 4) continue;
                const double error = cv::norm(a(common + delta), b(common), cv::NORM_L1);
                if (error > 4.0 * common.area() * 3) continue;
                if (accepted && *accepted != delta) return {};
                accepted = delta;
            }
        }
        return accepted;
    }

    cv::Mat canvas_, previous_;
    cv::Point position_{};
};

} // namespace tools3000::capture
