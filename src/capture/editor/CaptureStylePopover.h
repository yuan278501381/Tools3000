#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTURE_STYLE_POPOVER_H
#define TOOLS3000_CAPTURE_CAPTURE_STYLE_POPOVER_H

#include "capture/core/CaptureState.h"

#include <array>
#include <string>

namespace tools3000::capture {

/// 根据工具栏按钮解析其对应的方案二专属属性微面板类型（非属性色卡返回 None）
StylePopoverType resolveStylePopoverForButton(const ToolbarButton& btn, const CaptureState& state) noexcept;

/// 打开指定类型的专属属性微面板（同时原子互斥收起其他弹出层）
void openStylePopover(CaptureState& state,
                      StylePopoverType type,
                      const D2D1_RECT_F& anchorRect,
                      bool openedByHover = false);

/// 关闭专属属性微面板
void closeStylePopover(CaptureState& state);

/// 当前属性微面板对应的开关是否处于开启状态（TextColor 恒定为 true）
bool isStylePopoverFeatureEnabled(const CaptureState& state, StylePopoverType type) noexcept;

/// 当前属性微面板对应的生效颜色（单一事实源）
MarkupColor resolveStylePopoverActiveColor(const CaptureState& state, StylePopoverType type) noexcept;

/// 获取微面板标题文本
std::wstring stylePopoverTitle(const CaptureState& state, StylePopoverType type, bool zh);

/// 方案二 9 枚高质感预设色块（配合彩虹自定义色凑满 2x5 严整网格）
const std::array<MarkupColor, 9>& stylePopoverPresetColors() noexcept;

/// 纯几何布局引擎：计算微面板外框 popupRect 与内部所有交互热区 hitItems（供绘制、命中测试与单测 100% 共享）
void layoutStylePopover(CaptureState& state, D2D1_SIZE_F surfaceSize, float scale);

/// 命中测试：返回 hitItems 索引，未命中返回 -1
int hitTestStylePopover(const CaptureState& state, float x, float y) noexcept;

enum class StylePopoverCommitResult {
    None = 0,
    Applied,
    RequestCustomColor,
};

/// 提交用户点击微面板内某一项的操作（保持微面板打开以便连续试色微调；支持防双关隐形保护与撤销快照）
StylePopoverCommitResult applyStylePopoverItem(CaptureState& state, int hitIndex, bool& outMarkupDirty);

/// 根据鼠标 X 坐标实时拖动/点击更新微面板连续滑块（如自由涂抹笔刷宽 8..64px、橡皮擦半径 8..60px）
bool applyStylePopoverSliderAtX(CaptureState& state, float x, bool& outMarkupDirty);

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTURE_STYLE_POPOVER_H
