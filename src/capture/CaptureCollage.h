#pragma once

#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <array>
#include <cstdint>
#include <vector>

namespace tools3000::capture {

// Regions always refer to the same frozen frame in physical pixel coordinates.
// Never read the enclosing rectangle: gaps may contain private information.
struct CaptureCollage {
    static constexpr size_t MaxRegions = 24;
    static constexpr int64_t MaxPixels = 32LL * 1024 * 1024;
    std::vector<cv::Rect> regions;
    bool enabled = false;
    bool ctrlHeld = false;
    bool horizontal = false;
    bool dragging = false;
    bool rejected = false;
    cv::Point start{}, end{};
    // 0: 方向 1: 撤销 2: 保存 3: Esc 取消 4: 确认复制 5: 更多快捷键 6: 拼图工作台(Space) 7: 直接贴图
    std::array<cv::Rect, 8> buttons{};
    int hover = -1;
    int pressed = -1;

    bool active() const { return !regions.empty(); }

    cv::Rect draft() const { return cv::Rect(start, end); }

    int hit(cv::Point point) const {
        // The collage toolbar is hidden while drawing a region.
        if (dragging) return -1;
        for (size_t i = 0; i < buttons.size(); ++i)
            if (buttons[i].contains(point)) return static_cast<int>(i);
        return -1;
    }

    cv::Size outputSize(cv::Size frame, bool across) const {
        if (regions.empty() || regions.size() > MaxRegions) return {};
        int64_t width = 0, height = 0;
        for (const auto& r : regions) {
            if (r.empty() || r.x < 0 || r.y < 0 || r.width > frame.width - r.x ||
                r.height > frame.height - r.y) return {};
            width = across ? width + r.width : (std::max<int64_t>)(width, r.width);
            height = across ? (std::max<int64_t>)(height, r.height) : height + r.height;
            if (width > 32767 || height > 32767 || width * height > MaxPixels) return {};
        }
        return {static_cast<int>(width), static_cast<int>(height)};
    }

    void finishDrag(cv::Size frame) {
        dragging = false;
        const auto rect = draft() & cv::Rect(cv::Point{}, frame);
        if (rect.width >= 2 && rect.height >= 2) {
            regions.push_back(rect);
            rejected = outputSize(frame, horizontal).empty();
            if (rejected) regions.pop_back();
        }
        // A Ctrl+click or tiny first drag arms the next selection. Do not
        // silently discard the first region or leave the user in normal mode.
    }

    void undo() {
        if (dragging) dragging = false;
        else if (active()) regions.pop_back();
        rejected = false;
        if (regions.size() < 2) regions.clear();
    }

    static bool shouldCancelOnCaptureChanged(uintptr_t newCaptureHwnd, uintptr_t selfHwnd) noexcept {
        return newCaptureHwnd != selfHwnd;
    }

    static cv::Rect clipFirstRegion(cv::Point a, cv::Point b, cv::Size frame) {
        cv::Rect first(a, b);
        if (frame.empty()) return {};
        return first & cv::Rect(cv::Point{}, frame);
    }

    bool isCtrlPressed(bool ctrlMsg, bool ctrlThread, bool ctrlAsync) const noexcept {
        return ctrlHeld || ctrlMsg || ctrlThread || ctrlAsync;
    }

    cv::Mat compose(const cv::Mat& frame) const {
        const auto size = outputSize(frame.size(), horizontal);
        if (size.empty() || regions.size() < 2 ||
            (frame.type() != CV_8UC3 && frame.type() != CV_8UC4)) return {};
        cv::Mat canvas(size, CV_8UC3, cv::Scalar::all(255));
        int offset = 0;
        for (const auto& r : regions) {
            cv::Point pos = horizontal ? cv::Point(offset, (size.height - r.height) / 2)
                                       : cv::Point((size.width - r.width) / 2, offset);
            auto dst = canvas(cv::Rect(pos, r.size()));
            if (frame.channels() == 4) cv::cvtColor(frame(r), dst, cv::COLOR_BGRA2BGR);
            else frame(r).copyTo(dst);
            offset += horizontal ? r.width : r.height;
        }
        return canvas;
    }
};

} // namespace tools3000::capture
