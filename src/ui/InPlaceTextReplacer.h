#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// InPlaceTextReplacer.h — 5 道护栏无弹窗静默原位翻译/文本替换引擎
//
// 5 道安全护栏:
//   1. 剪贴板全格式快照保护 + 历史录制静默旁路令牌 + Windows Win+V 隐私排除标记
//   2. 前景窗口 + 焦点控件句柄指纹校验（等待期间切换焦点立即中止误贴，降级复制/浮窗）
//   3. UI Automation 只读控件探测（只读区域自动降级轻量浮窗展示，绝不乱发 Ctrl+V）
//   4. 物理触发修饰键释放同步（防 Alt/Shift/Win 残留导致 Ctrl+C / Ctrl+V 串键）
//   5. 光标/插入点旁 20px 鼠标穿透旋转进度微环（0 焦点抢夺、完成后原子销毁）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_INPLACETEXTREPLACER_H
#define TOOLS3000_UI_INPLACETEXTREPLACER_H

#include "core/commands/ActionPipelineEngine.h"

#include <windows.h>
#include <atomic>
#include <cstdint>
#include <functional>
#include <mutex>
#include <string>
#include <vector>

namespace tools3000::ui {

struct FocusFingerprint {
    HWND foregroundHwnd = nullptr;
    HWND focusControlHwnd = nullptr;
    DWORD guiThreadId = 0;
};

enum class InPlaceReplaceOutcome : uint8_t {
    PasteInPlace = 0,
    FallbackPopup = 1,
    FallbackClipboardToast = 2,
    AbortEmpty = 3,
};

struct ClipboardFormatBlob {
    UINT format = 0;
    std::vector<uint8_t> bytes;
};

class InPlaceTextReplacer final {
public:
    using TransformFn = std::function<tools3000::core::TextTransformResult(const std::string& selectedUtf8)>;

    static InPlaceTextReplacer& instance();

    /// 触发一次无弹窗静默原位翻译替换（默认 5 道护栏全开）
    void triggerSilentTranslateReplace(POINT cursorPt, HWND preferredHwnd = nullptr);

    /// 三连空格触发当前行静默翻译替换（严守 5 重安全护栏：先探 UIA 确认可编辑且非只读，绝不向只读控件发 Backspace）
    void triggerTripleSpaceLineTranslate(POINT cursorPt, HWND preferredHwnd = nullptr);

    /// 对当前选中文本执行自定义文本变换流并静默原位替换（供 ActionPipelineEngine 复用）
    void runTransformAndReplaceAsync(
        TransformFn transformFn,
        POINT cursorPt,
        HWND preferredHwnd = nullptr,
        bool fallbackPopupOnReadOnly = true);

    /// 采集当前前景窗口与焦点控件指纹（供超级面板上下文探测共用）
    static FocusFingerprint captureFocusFingerprint(HWND preferredHwnd = nullptr) noexcept;

    /// 通过 UI Automation 探测当前焦点控件是否可编辑（true = 可编辑，false = 只读/不确定时按策略处理）
    static bool probeFocusedControlEditable(FocusFingerprint* outFp = nullptr, bool* outConfirmedReadOnly = nullptr) noexcept;

    /// 护栏 2 纯策略：校验翻译前后前景窗口与焦点控件指纹是否严格一致（100% 离线可单测）
    static bool verifyFocusFingerprint(
        const FocusFingerprint& before,
        const FocusFingerprint& after) noexcept;

    /// 护栏 2+3 联合决策纯策略：根据只读标记、焦点漂移与文本变化决定最终输出路径（100% 离线可单测）
    static InPlaceReplaceOutcome decideReplaceOutcome(
        bool hasTransformedText,
        bool confirmedReadOnly,
        bool focusStillMatches,
        bool fallbackPopupOnReadOnly) noexcept;

    /// 护栏 3 纯策略：判断 UIA ControlTypeId 是否属于明确只读文本/文档展示类
    static bool isLikelyReadOnlyControlType(long controlTypeId) noexcept;

    /// 停止运行中的微环并释放资源
    void shutdown();

private:
    InPlaceTextReplacer() = default;
    ~InPlaceTextReplacer();
    InPlaceTextReplacer(const InPlaceTextReplacer&) = delete;
    InPlaceTextReplacer& operator=(const InPlaceTextReplacer&) = delete;

    static void showProgressSpinner(POINT anchorPt);
    static void hideProgressSpinner();
    static std::vector<ClipboardFormatBlob> snapshotClipboardLocked() noexcept;
    static void restoreClipboardSnapshot(const std::vector<ClipboardFormatBlob>& snapshot) noexcept;
    static bool writeTextToClipboardSilently(const std::wstring& wideText) noexcept;
    static void waitForTriggerModifiersReleased(uint32_t maxWaitMs = 180) noexcept;
    static void sendCtrlKeyCombo(WORD vk) noexcept;
    static std::string captureSelectedTextWithSnapshot(
        HWND targetHwnd,
        std::vector<ClipboardFormatBlob>& outSavedSnapshot) noexcept;

    std::atomic<uint64_t> m_requestSeq{0};
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_INPLACETEXTREPLACER_H
