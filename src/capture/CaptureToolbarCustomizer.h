#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureToolbarCustomizer.h — 截图工具栏「现场就地自定义」浮卡与栏内直拖引擎
//
// 职责:
//   1. 原地微晶浮卡：支持三列紧凑显隐切换、拖拽条目实时重排、三档预设（全显/标准/精简）与重置；
//   2. 工具栏内直拖：支持按住 Alt 拖动主工具栏任意图标左右换序，拖出工具栏外松手即隐藏；
//   3. 在截图现场更新布局，将配置写入 ConfigManager 并广播 capture:toolbarConfigChanged。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_CUSTOMIZER_H
#define TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_CUSTOMIZER_H

#include <d2d1.h>
#include <dwrite.h>
#include <windows.h>

#include <array>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::capture {

class CaptureState;

struct ToolbarCustomizerItemRow {
    std::string id;
    D2D1_RECT_F rowRect{};
    D2D1_RECT_F toggleRect{};
    bool hidden = false;
    bool enabled = true;
};

struct ToolbarCustomizerState {
    bool visible = false;
    bool more = false;
    float scale = 1.0f;
    D2D1_RECT_F editRect{};
    D2D1_RECT_F anchorRect{};
    D2D1_RECT_F panelRect{};
    D2D1_RECT_F headerRect{};
    D2D1_RECT_F closeBtnRect{};
    D2D1_RECT_F resetBtnRect{};
    std::array<D2D1_RECT_F, 3> presetRects{};
    std::vector<ToolbarCustomizerItemRow> rows;

    int hoveredRow = -1;
    int hoveredPreset = -1;
    bool hoveredReset = false;
    bool hoveredClose = false;
    bool hoveredEdit = false;
    bool pressedToggle = false;
    int selectedPreset = -1;

    // 浮卡内拖拽排序状态（位移 > 5px 进入拖拽排序；短按松手切换显隐）
    bool pointerDown = false;
    bool dragging = false;
    int dragSourceIndex = -1;
    int dropTargetIndex = -1;
    std::string dragToolId;
    D2D1_POINT_2F dragStartPt{};
    D2D1_POINT_2F dragCurrentPt{};

    // 主工具栏内按住 Alt 直接拖拽换序 / 拖出隐藏状态
    bool inlineDragActive = false;
    bool inlineDragMoved = false;
    std::string inlineDragToolId;
    int inlineDragSourceBtnIdx = -1;
    int inlineDropTargetOrderIdx = -1;
    float inlineDropIndicatorX = 0.0f;
    bool inlineDragWillHide = false;
    D2D1_POINT_2F inlineDragStartPt{};
    D2D1_POINT_2F inlineDragCurrentPt{};

    void resetPopover() noexcept {
        visible = false;
        more = false;
        editRect = {};
        anchorRect = {};
        panelRect = {};
        headerRect = {};
        closeBtnRect = {};
        resetBtnRect = {};
        presetRects = {};
        rows.clear();
        hoveredRow = -1;
        hoveredPreset = -1;
        hoveredReset = false;
        hoveredClose = false;
        hoveredEdit = pressedToggle = false;
        selectedPreset = -1;
        pointerDown = false;
        dragging = false;
        dragSourceIndex = -1;
        dropTargetIndex = -1;
        dragToolId.clear();
        dragStartPt = {};
        dragCurrentPt = {};
    }

    void resetInlineDrag() noexcept {
        inlineDragActive = false;
        inlineDragMoved = false;
        inlineDragToolId.clear();
        inlineDragSourceBtnIdx = -1;
        inlineDropTargetOrderIdx = -1;
        inlineDropIndicatorX = 0.0f;
        inlineDragWillHide = false;
        inlineDragStartPt = {};
        inlineDragCurrentPt = {};
    }

    void resetAll() noexcept {
        resetPopover();
        resetInlineDrag();
    }
};

/// 保存工具栏顺序与隐藏列表，成功后广播变更
bool persistAndBroadcastToolbarConfig(
    const std::vector<std::string>& order,
    const std::vector<std::string>& hidden);

/// 查询指定工具 ID 的本地化名称（供就地自定义浮卡与无障碍/提示复用）
std::wstring captureToolbarToolDisplayName(std::string_view id, bool chinese);

/// 打开或切换「现场就地自定义」浮卡
void openToolbarCustomizerPopover(
    CaptureState& state,
    const D2D1_RECT_F& anchorRect,
    const D2D1_SIZE_F& surfaceSize,
    const D2D1_RECT_F* viewportBounds = nullptr, bool more = false);

/// 保持浮卡锚点稳定，依据最新配置刷新所有行矩形与显隐态
void refreshToolbarCustomizerLayout(
    CaptureState& state,
    const D2D1_SIZE_F& surfaceSize,
    const D2D1_RECT_F* viewportBounds = nullptr);

/// 关闭「现场就地自定义」浮卡
void closeToolbarCustomizerPopover(CaptureState& state) noexcept;

// The popover is modal. Never leak the selection or resize cursor through it.
LPCWSTR toolbarPanelCursor(const ToolbarCustomizerState& panel, POINT pt) noexcept;


void renderToolbarCustomizerPopover(
    ID2D1RenderTarget* rt,
    ID2D1Factory* d2dFactory,
    IDWriteTextFormat* textFormat,
    const CaptureState& state,
    IDWriteTextFormat* titleFormat);

/// 统一绘制主题色微晶首次发现圆点（柔光外晕 + 底色抠边环 + 主题色实心核，全处视觉同源）
void drawToolbarDiscoveryDot(
    ID2D1RenderTarget* rt,
    D2D1_POINT_2F center,
    float scale,
    D2D1_COLOR_F accent,
    D2D1_COLOR_F cutoutBg) noexcept;

/// 渲染主工具栏「...（更多工具）」按钮右上角的首次发现圆点（已进入过自定义面板后零绘制）
void renderMoreToolsButtonDiscoveryDot(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& buttonRect,
    float scale,
    bool isDark,
    bool isActive,
    bool isHovered) noexcept;

/// 渲染主工具栏内 Alt+拖拽 实时插入线与「松手隐藏」微胶囊反馈
void renderInlineToolbarDragFeedback(
    ID2D1RenderTarget* rt,
    IDWriteTextFormat* textFormat,
    const CaptureState& state,
    float scale);

/// 浮卡内指针交互处理：返回 true 表示事件已被消费（outConfigChanged 为 true 时需立即重算主工具栏）
bool handleToolbarCustomizerMouseDown(
    CaptureState& state,
    POINT pt,
    bool& outConfigChanged,
    bool& outNeedsRedraw);

bool handleToolbarCustomizerMouseMove(
    CaptureState& state,
    POINT pt,
    bool& outNeedsRedraw);

bool handleToolbarCustomizerMouseUp(
    CaptureState& state,
    POINT pt,
    bool& outConfigChanged,
    bool& outNeedsRedraw);

/// 主工具栏内按住 Alt 直接拖拽排序 / 拖出隐藏交互处理
bool tryBeginInlineToolbarDrag(CaptureState& state, POINT pt);
bool updateInlineToolbarDrag(CaptureState& state, POINT pt, float scale);
bool finishInlineToolbarDrag(CaptureState& state, POINT pt, bool& outConfigChanged);

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_CUSTOMIZER_H
