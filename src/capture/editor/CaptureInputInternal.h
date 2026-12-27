#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureInputInternal.h — 截图输入处理器私有跨编译单元协作声明
//
// 职责:
//   仅供 CaptureInput*.cpp 内部拆分编译单元共享：
//   - 渲染定时器常量与比例/取色/光标/保存格式/合并撤销辅助函数声明（唯一定义位于 CaptureInput.cpp）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREINPUTINTERNAL_H
#define TOOLS3000_CAPTURE_CAPTUREINPUTINTERNAL_H

#include "capture/editor/CaptureInput.h"
#include <filesystem>
#include <string>

#ifndef RENDER_TIMER_ID
#define RENDER_TIMER_ID 1
#endif

#ifndef COARSE_DETECT_DEFER_TIMER_ID
#define COARSE_DETECT_DEFER_TIMER_ID 2
#endif

#ifndef HOVER_MENU_TIMER_ID
#define HOVER_MENU_TIMER_ID 3
#endif

#ifndef DETECT_EXPANSION_DWELL_TIMER_ID
#define DETECT_EXPANSION_DWELL_TIMER_ID 4
#endif

#ifndef DETECT_FAST_SWEEP_SETTLE_TIMER_ID
#define DETECT_FAST_SWEEP_SETTLE_TIMER_ID 5
#endif

#ifndef DETECT_HOVER_DEBOUNCE_TIMER_ID
#define DETECT_HOVER_DEBOUNCE_TIMER_ID 6
#endif

#ifndef SELECTION_QR_DEBOUNCE_TIMER_ID
#define SELECTION_QR_DEBOUNCE_TIMER_ID 7
#endif

namespace tools3000::capture::input_detail {

float getTargetAspectRatio(AspectRatioPreset preset);
std::string formatColorText(ColorFormatType type, int r, int g, int b);
HCURSOR cursorForArea(HitArea area, int cornerIndex = 0, float dpiScale = 1.0f, bool isDragging = false, float rotationDeg = 0.0f);
DWORD filterIndexForFormat(ImageFormat format);
const wchar_t* extensionForFormat(ImageFormat format);
ImageFormat formatForSavePath(const std::filesystem::path& path, DWORD filterIndex);
void pushCoalescedElementUndo(CaptureState& state, DWORD coalesceWindowMs = 450);
void resetCoalescedUndo(CaptureState& state) noexcept;

// 唯一定义位于 CaptureInputBeautyAndPopovers.cpp
bool applyDropdownEmbeddedPaddingSlider(CaptureState& state, float px) noexcept;
bool handleDropdownMenuMouseMove(CaptureState& state, CaptureRenderer* renderer, WPARAM wParam);
void applySliderPopupPointerDownValue(CaptureState& state,
                                      CaptureRenderer* renderer,
                                      float px,
                                      const std::function<void()>& onPrepareMarkupBase,
                                      const std::function<void(MarkupElement&)>& onEnsureTextBounds);
void applySliderPopupPointerDragValue(CaptureState& state,
                                      CaptureRenderer* renderer,
                                      float px,
                                      const std::function<void()>& onPrepareMarkupBase,
                                      const std::function<void(MarkupElement&)>& onEnsureTextBounds);

} // namespace tools3000::capture::input_detail

#endif // TOOLS3000_CAPTURE_CAPTUREINPUTINTERNAL_H
