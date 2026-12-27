#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureDeliveryPolicy.h — 纯截图与滚动长截图交付决策策略 (SSOT)
//
// 职责:
//   1. 定义截图完成动作枚举 (CaptureCompletionAction)、完成上下文 (CaptureCompletion)
//      与滚动长截图交付意图 (ScrollDeliveryIntent)；
//   2. 提供纯无副作用交付决策函数 resolveCaptureDeliveryDecision 与
//      resolveScrollCaptureDeliveryDecision，供 ScreenCapture 与回归单测共用；
//   3. 严格保持轻量独立：严禁引入 ScreenRecorder.h 或 CaptureState.h。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURE_DELIVERY_POLICY_H
#define TOOLS3000_CAPTURE_CAPTURE_DELIVERY_POLICY_H

#include "capture/core/MarkupEngine.h"
#include "capture/core/ScreenCapture.h"

#include <functional>
#include <opencv2/core.hpp>
#include <string>
#include <vector>

namespace tools3000::capture {

enum class CaptureCompletionAction { Default, Copy, SaveAs, QuickSave, Pin };

struct CaptureCompletion {
    CaptureCompletionAction action = CaptureCompletionAction::Default;
    std::string filePath;
    ImageFormat format = ImageFormat::PNG;
    std::string sourceApp;
    std::string windowTitle;
    /// 可选的幂等收尾回调：供交付管线在写入剪贴板之后、执行慢速磁盘落盘之前，即时隐藏覆盖层并归还前台焦点
    std::function<void()> onReadyToHideOverlay;
    /// 可选的导出期 Sidecar 与底图分组键上下文（由 CaptureOverlay 填入，供 ScreenCapture 用同一份水印成品图原子落盘 Sidecar 并透传剪贴板策略）
    cv::Mat sidecarCleanBase;
    std::vector<MarkupElement> sidecarElements;
    std::string baseGroupKey;
};

/// 截图完成交付决策单一事实源（供 ScreenCapture 与防回退单测复用）
struct CaptureDeliveryDecision {
    bool shouldSaveAutomatically = false;
    bool shouldSaveExplicitly = false;
    bool shouldCopyToClipboard = false;
    bool shouldPromptSaveAsFallback = false;
    bool shouldRecordHistory = true;
    bool shouldInvokeMemoryCallback = false;
};

inline CaptureDeliveryDecision resolveCaptureDeliveryDecision(
    const CaptureOptions& options,
    const CaptureCompletion& completion) noexcept {
    CaptureDeliveryDecision d;
    d.shouldSaveExplicitly =
        (completion.action == CaptureCompletionAction::SaveAs && !completion.filePath.empty());
    d.shouldSaveAutomatically =
        (!d.shouldSaveExplicitly &&
         (options.saveToFile || completion.action == CaptureCompletionAction::QuickSave));
    d.shouldInvokeMemoryCallback = static_cast<bool>(options.onImageCaptured);

    if (completion.action == CaptureCompletionAction::Copy) {
        // 用户显式按 Ctrl+C 或点击「复制」按钮：强制写入剪贴板
        d.shouldCopyToClipboard = true;
    } else if (completion.action == CaptureCompletionAction::QuickSave) {
        // 用户显式按 Ctrl+Shift+S 或点击「快速保存」按钮：强制免弹窗直存默认目录，不触发另存为兜底
        d.shouldCopyToClipboard = options.copyToClipboard;
        d.shouldPromptSaveAsFallback = false;
    } else if (completion.action == CaptureCompletionAction::Default) {
        // 默认完成动作（Enter、双击选区、点击「完成」勾号）：
        // 100% 严格尊重用户开关：关闭「自动复制到剪贴板」时绝不擅自覆写剪贴板（哪怕同时关闭了「自动保存到文件」），
        // 避免仅做截图翻译/核对/贴图的用户原有剪贴板内容被意外破坏；如需复制可显式按 Ctrl+C 或点「复制」按钮。
        d.shouldCopyToClipboard = options.copyToClipboard;
        d.shouldPromptSaveAsFallback = false;
    } else {
        // 显式另存为动作：尊重用户是否开启同时复制到剪贴板
        d.shouldCopyToClipboard = options.copyToClipboard;
    }

    // 规则 A（方案 B2）：若用户同时关闭「自动复制」与「自动保存」且未做任何显式复制/保存动作，
    // 常规确认仅静默关闭，绝不偷偷记入历史或落盘内部缓存；显式复制/保存或开启任一输出开关时正常记录历史。
    const bool hasOutputDelivery =
        d.shouldCopyToClipboard ||
        d.shouldSaveExplicitly ||
        d.shouldSaveAutomatically;
    d.shouldRecordHistory = options.recordHistory && hasOutputDelivery;
    return d;
}

/// 滚动长截图完成交付意图（纯策略枚举，避免 CaptureState.h 与 ScrollCapture.h 产生反向循环依赖）
enum class ScrollDeliveryIntent {
    Confirm,    // 默认确认完成（严格遵循 copyToClipboard / saveToFile，双关不记历史）
    Copy,       // 显式强制复制（Ctrl+C）
    QuickSave,  // 显式一键直存默认目录（Ctrl+Shift+S）
    Pin,        // 贴图到屏幕（对齐常规贴图：按 copyToClipboard 决定是否复制、不自动另存、双关不记历史）
    SaveAs,     // 显式另存为对话框（先按 copyToClipboard 决定是否复制；待用户确认落盘成功后再记入历史）
};

/// 滚动长截图完成交付决策单一事实源（与常规截图 100% 同构对齐，供 ScreenCapture 与回归单测复用）
inline CaptureDeliveryDecision resolveScrollCaptureDeliveryDecision(
    const CaptureOptions& options,
    ScrollDeliveryIntent intent) noexcept {
    CaptureDeliveryDecision d;
    switch (intent) {
        case ScrollDeliveryIntent::Copy:
            d.shouldCopyToClipboard = true;
            d.shouldSaveAutomatically = options.saveToFile;
            d.shouldRecordHistory = options.recordHistory;
            break;
        case ScrollDeliveryIntent::QuickSave:
            d.shouldCopyToClipboard = options.copyToClipboard;
            d.shouldSaveAutomatically = true;
            d.shouldRecordHistory = options.recordHistory;
            break;
        case ScrollDeliveryIntent::Pin:
            d.shouldCopyToClipboard = options.copyToClipboard;
            d.shouldSaveAutomatically = false;
            d.shouldRecordHistory =
                options.recordHistory && (options.copyToClipboard || options.saveToFile);
            break;
        case ScrollDeliveryIntent::SaveAs:
            d.shouldCopyToClipboard = options.copyToClipboard;
            d.shouldSaveAutomatically = false;
            d.shouldSaveExplicitly = true;
            // 若已同步复制则当即记入历史；否则待 SaveAs 对话框确认落盘成功后再记入，取消对话框零残留
            d.shouldRecordHistory = options.recordHistory && d.shouldCopyToClipboard;
            break;
        case ScrollDeliveryIntent::Confirm:
        default:
            d.shouldCopyToClipboard = options.copyToClipboard;
            d.shouldSaveAutomatically = options.saveToFile;
            d.shouldRecordHistory =
                options.recordHistory && (d.shouldCopyToClipboard || d.shouldSaveAutomatically);
            break;
    }
    return d;
}

using SelectionCallback = std::function<void(
    const CaptureRegion& region, const cv::Mat& markedImage, const CaptureCompletion& completion)>;

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTURE_DELIVERY_POLICY_H
