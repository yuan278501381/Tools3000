#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureWorkflowBridge.h — 录屏与截屏覆盖层跨子域协调双向原子槽 (recorder <-> core <-> editor)
//
// 职责:
//   1. 定义 startRecordSelection / setRecordSelectionCallback / isCaptureOverlayVisible /
//      cancelCaptureOverlay 原子槽；
//   2. 由组合根 (PluginEntry / CaptureEditorRegistrar) 注册实现并在卸载时清零，
//      供 CaptureRecorderRegistrar 与录屏工作流解耦消费。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREWORKFLOWBRIDGE_H
#define TOOLS3000_CAPTURE_CAPTUREWORKFLOWBRIDGE_H

#include "capture/core/CaptureRecordSetupModel.h"
#include "capture/core/ScreenCapture.h"

#include <atomic>
#include <utility>

namespace tools3000::capture {

class CaptureWorkflowBridge {
public:
    using StartRecordSelectionFn = void (*)(
        const CaptureOptions& options,
        RecordScopeMode scope,
        RecordSelectionCallback callback);
    using SetRecordSelectionCallbackFn = void (*)(RecordSelectionCallback callback);
    using IsCaptureOverlayVisibleFn = bool (*)();
    using CancelCaptureOverlayFn = void (*)();

    static void registerHandlers(
        StartRecordSelectionFn startRecordSelectionFn,
        SetRecordSelectionCallbackFn setRecordSelectionCallbackFn,
        IsCaptureOverlayVisibleFn isCaptureOverlayVisibleFn,
        CancelCaptureOverlayFn cancelCaptureOverlayFn) noexcept {
        startRecordSelectionSlot().store(startRecordSelectionFn, std::memory_order_release);
        setRecordCallbackSlot().store(setRecordSelectionCallbackFn, std::memory_order_release);
        isOverlayVisibleSlot().store(isCaptureOverlayVisibleFn, std::memory_order_release);
        cancelOverlaySlot().store(cancelCaptureOverlayFn, std::memory_order_release);
    }

    static void clear() noexcept {
        startRecordSelectionSlot().store(nullptr, std::memory_order_release);
        setRecordCallbackSlot().store(nullptr, std::memory_order_release);
        isOverlayVisibleSlot().store(nullptr, std::memory_order_release);
        cancelOverlaySlot().store(nullptr, std::memory_order_release);
    }

    static void startRecordSelection(
        const CaptureOptions& options,
        RecordScopeMode scope,
        RecordSelectionCallback callback) {
        const StartRecordSelectionFn fn = startRecordSelectionSlot().load(std::memory_order_acquire);
        if (fn) {
            fn(options, scope, std::move(callback));
        }
    }

    static void setRecordSelectionCallback(RecordSelectionCallback callback) {
        const SetRecordSelectionCallbackFn fn = setRecordCallbackSlot().load(std::memory_order_acquire);
        if (fn) {
            fn(std::move(callback));
        }
    }

    [[nodiscard]] static bool isCaptureOverlayVisible() noexcept {
        const IsCaptureOverlayVisibleFn fn = isOverlayVisibleSlot().load(std::memory_order_acquire);
        return fn ? fn() : false;
    }

    static void cancelCaptureOverlay() {
        const CancelCaptureOverlayFn fn = cancelOverlaySlot().load(std::memory_order_acquire);
        if (fn) {
            fn();
        }
    }

private:
    static std::atomic<StartRecordSelectionFn>& startRecordSelectionSlot() noexcept {
        static std::atomic<StartRecordSelectionFn> s_fn{nullptr};
        return s_fn;
    }

    static std::atomic<SetRecordSelectionCallbackFn>& setRecordCallbackSlot() noexcept {
        static std::atomic<SetRecordSelectionCallbackFn> s_fn{nullptr};
        return s_fn;
    }

    static std::atomic<IsCaptureOverlayVisibleFn>& isOverlayVisibleSlot() noexcept {
        static std::atomic<IsCaptureOverlayVisibleFn> s_fn{nullptr};
        return s_fn;
    }

    static std::atomic<CancelCaptureOverlayFn>& cancelOverlaySlot() noexcept {
        static std::atomic<CancelCaptureOverlayFn> s_fn{nullptr};
        return s_fn;
    }
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTUREWORKFLOWBRIDGE_H
