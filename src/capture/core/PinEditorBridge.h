#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinEditorBridge.h — 贴图子域与截屏/拼图编辑器子域跨层依赖倒置桥接 (pin -> core <- editor)
//
// 职责:
//   1. 为 PinWindow / PinWindowInlineAnnotate / PinWindowInput 提供原子槽转发；
//   2. 由插件组合根 (PluginEntry / CaptureEditorRegistrar) 注册 CaptureOverlay 与
//      CollageEditorWindow 实现并在插件卸载阶段清零，彻底消除 pin -> editor 逆向耦合。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINEDITORBRIDGE_H
#define TOOLS3000_CAPTURE_PINEDITORBRIDGE_H

#include "capture/core/MarkupEngine.h"
#include "capture/core/ScreenCapture.h"

#include <opencv2/core.hpp>

#include <atomic>
#include <functional>
#include <utility>
#include <vector>

namespace tools3000::capture {

class PinEditorBridge {
public:
    using EditPinnedMarkupCallback = std::function<void(
        bool accepted,
        const cv::Mat& newCleanBaseImage,
        const cv::Mat& compositedImage,
        std::vector<MarkupElement> updatedElements)>;

    using IsOverlayVisibleFn = bool (*)();
    using OpenCollageFn = void (*)(std::vector<cv::Mat> images, int collageLayoutModeInt);
    using StartEditPinnedMarkupFn = void (*)(
        const cv::Mat& cleanBaseImage,
        const std::vector<MarkupElement>& existingElements,
        const CaptureRegion& pinScreenRect,
        EditPinnedMarkupCallback onFinished);
    using LastEditPinnedRectFn = CaptureRegion (*)();

    static void registerHandlers(
        IsOverlayVisibleFn isOverlayVisibleFn,
        OpenCollageFn openCollageFn,
        StartEditPinnedMarkupFn startEditFn,
        LastEditPinnedRectFn lastEditRectFn) noexcept {
        isOverlayVisibleSlot().store(isOverlayVisibleFn, std::memory_order_release);
        openCollageSlot().store(openCollageFn, std::memory_order_release);
        startEditSlot().store(startEditFn, std::memory_order_release);
        lastEditRectSlot().store(lastEditRectFn, std::memory_order_release);
    }

    static void clear() noexcept {
        isOverlayVisibleSlot().store(nullptr, std::memory_order_release);
        openCollageSlot().store(nullptr, std::memory_order_release);
        startEditSlot().store(nullptr, std::memory_order_release);
        lastEditRectSlot().store(nullptr, std::memory_order_release);
    }

    [[nodiscard]] static bool isCaptureOverlayVisible() noexcept {
        const IsOverlayVisibleFn fn = isOverlayVisibleSlot().load(std::memory_order_acquire);
        return fn ? fn() : false;
    }

    static void openCollageWithImages(std::vector<cv::Mat> images, int collageLayoutModeInt) {
        const OpenCollageFn fn = openCollageSlot().load(std::memory_order_acquire);
        if (fn) {
            fn(std::move(images), collageLayoutModeInt);
        }
    }

    static void startEditPinnedMarkup(
        const cv::Mat& cleanBaseImage,
        const std::vector<MarkupElement>& existingElements,
        const CaptureRegion& pinScreenRect,
        EditPinnedMarkupCallback onFinished) {
        const StartEditPinnedMarkupFn fn = startEditSlot().load(std::memory_order_acquire);
        if (fn) {
            fn(cleanBaseImage, existingElements, pinScreenRect, std::move(onFinished));
        } else if (onFinished) {
            onFinished(false, cv::Mat{}, cv::Mat{}, {});
        }
    }

    [[nodiscard]] static CaptureRegion lastEditPinnedScreenRect() noexcept {
        const LastEditPinnedRectFn fn = lastEditRectSlot().load(std::memory_order_acquire);
        return fn ? fn() : CaptureRegion{};
    }

private:
    static std::atomic<IsOverlayVisibleFn>& isOverlayVisibleSlot() noexcept {
        static std::atomic<IsOverlayVisibleFn> s_fn{nullptr};
        return s_fn;
    }

    static std::atomic<OpenCollageFn>& openCollageSlot() noexcept {
        static std::atomic<OpenCollageFn> s_fn{nullptr};
        return s_fn;
    }

    static std::atomic<StartEditPinnedMarkupFn>& startEditSlot() noexcept {
        static std::atomic<StartEditPinnedMarkupFn> s_fn{nullptr};
        return s_fn;
    }

    static std::atomic<LastEditPinnedRectFn>& lastEditRectSlot() noexcept {
        static std::atomic<LastEditPinnedRectFn> s_fn{nullptr};
        return s_fn;
    }
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINEDITORBRIDGE_H
