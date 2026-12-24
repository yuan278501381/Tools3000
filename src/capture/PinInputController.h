#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinInputController.h — 贴图窗口键盘快捷键策略分发与几何变换中枢 (SSOT)
//
// 职责:
//   1. 表驱动/策略分发解析贴图窗口按键 (WM_KEYDOWN / WM_SYSKEYDOWN)，消灭冗长 if-else；
//   2. 统一承载旋转 (R / Shift+R / Ctrl+R / L / 1 / 2 / Ctrl+Left/Right / Alt+Left/Right)、
//      镜像翻转 (H / V / 3 / 4)、透明度调节 (5~9 / [ / ] / 0)、缩放 (+ / - / 0)、
//      OCR 文字全选 (Ctrl+A) 与方向键/WASD 像素级微调移动等全部贴图快捷键规则；
//   3. 在 OCR 文字划选模式或持有文字选区时自动屏蔽单字母/Ctrl+R 误触旋转，保护文字选区；
//   4. 统一封装贴图原图与灰度备份矩阵的 90°/180°/270° 无损旋转与水平/垂直翻转算法；
//   5. 统一定义贴图悬停自动获焦与点击激活判定契约，保障截图钉住后或鼠标指向时按键即刻生效。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PININPUTCONTROLLER_H
#define TOOLS3000_CAPTURE_PININPUTCONTROLLER_H

#include <windows.h>
#include <d2d1.h>
#include <opencv2/core.hpp>
#include <cstdint>
#include <string_view>
#include <vector>

namespace tools3000::capture {

/// 贴图窗口交互常量定义 (杜绝魔术字面量)
namespace PinInteractionConstants {
    inline constexpr int kRotateClockwiseDeg = 90;
    inline constexpr int kRotateHalfTurnDeg = 180;
    inline constexpr int kRotateCounterClockwiseDeg = 270;
    inline constexpr int kFullCircleDeg = 360;

    inline constexpr float kMinPinScale = 0.1f;
    inline constexpr float kMaxPinScale = 5.0f;
    inline constexpr int kMaxPinWindowDimension = 32000;
    inline constexpr float kDefaultPinScale = 1.0f;
    inline constexpr float kZoomInFactor = 1.1f;
    inline constexpr float kZoomOutFactor = 0.9f;

    inline constexpr float kMinPinOpacity = 0.1f;
    inline constexpr float kMaxPinOpacity = 1.0f;
    inline constexpr float kOpacityStep = 0.1f;

    inline constexpr int kNudgeStepNormalPx = 1;
    inline constexpr int kNudgeStepFastPx = 10;

    inline constexpr int kHoverToolbarButtonCount = 9;
    inline constexpr float kMinToolbarPinWidthDip = 260.0f;
    inline constexpr float kMinToolbarPinHeightDip = 108.0f;
    inline constexpr float kMinToolbarTextCardHeightDip = 140.0f;
    inline constexpr float kDragStartThresholdDip = 4.0f;
    inline constexpr uint32_t kTranslatePillTransientMs = 2000u;
    inline constexpr float kTranslatePillTextPaddingDip = 3.0f;
} // namespace PinInteractionConstants

/// 译图状态胶囊的内容感知避让停靠槽位枚举 (Issue #64)
enum class PinTranslatePillSlot {
    Hidden = 0,       // 静态阅读态隐藏，或小图/满文图所有槽位均会遮挡译文 -> 零遮挡优雅退让
    BottomCenter = 1, // 底部居中
    BottomRight = 2,  // 底部右下
    BottomLeft = 3,   // 底部左下
    TopLeft = 4,      // 顶部左上（仅在无组徽章且不碰工具栏、不碰译文时）
};

/// 译图状态胶囊内容感知避让布局结果
struct PinTranslatePillLayout {
    PinTranslatePillSlot slot = PinTranslatePillSlot::Hidden;
    D2D1_RECT_F rect{};
    bool overlapsText = false;
};

/// 贴图快捷键标准动作枚举
enum class PinShortcutAction {
    None = 0,
    RotateClockwise90,
    RotateCounterClockwise90,
    FlipHorizontal,
    FlipVertical,
    SetOpacity,
    AdjustOpacity,
    ResetScaleAndOpacity,
    ZoomIn,
    ZoomOut,
    Nudge,
    EditMarkup,
    InvertColors,
    ToggleGrayscale,
    ToggleFold,
    ToggleClickThrough,
    ToggleAlwaysOnTop,
    ToggleBorderlessPure,
    PasteHistoryOrClipboard,
    SelectAllText,
    CopyAllText,
    CopySelectedOrImage,
    ExtractText,
    TranslateInPlace,
    ToggleTranslationOverlay,
    SaveImage,
    HistoryPrev,
    HistoryNext,
    AssignOrToggleGroup,
    RemoveFromGroup,
    AutoGroupUngrouped,
    FilterByGroup,
    ShowAllGroups,
    AnnotateSelectedHighlight,
    AnnotateSelectedWavy,
    AnnotateSelectedUnderline,
    UndoPinMarkup,
    RedoPinMarkup,
    EscapeOrClose,
    ClosePin,
};

/// 贴图按键解析决策结果
struct PinShortcutDecision {
    PinShortcutAction action = PinShortcutAction::None;
    int rotateDegrees = 0;
    int groupIndex = 0;
    float opacityValue = PinInteractionConstants::kMaxPinOpacity;
    float opacityDelta = 0.0f;
    float scaleFactor = PinInteractionConstants::kDefaultPinScale;
    bool fineZoom = false;
    int nudgeDx = 0;
    int nudgeDy = 0;
};

/// 贴图悬停工具栏扩展功能按钮可见性配置（SSOT）
struct PinHoverToolbarOptions {
    bool showAnnotate = true;  // 索引 3: 二次标注 (Pen)
    bool showOcr = true;       // 索引 4: 识别文字 / 选字 (OCR)
    bool showTranslate = true; // 索引 5: 原位翻译 (Translate)
};

/// 贴图外置常规工具栏触发模式（配置路径：/capture/pinToolbarTriggerMode）
enum class PinToolbarTriggerMode : uint8_t {
    Hover = 0, // 默认：鼠标移入显示、移出安全梯形走廊 220ms 自动隐藏
    Click = 1, // 左键纯短单击画布切换粘滞显示，悬停零遮挡
    Never = 2, // 始终隐藏常规外置工具栏（选字工坊/原位改字/译文条等上下文操作栏照常工作）
};

inline constexpr PinToolbarTriggerMode parsePinToolbarTriggerMode(std::string_view value) noexcept {
    if (value == "click") return PinToolbarTriggerMode::Click;
    if (value == "never") return PinToolbarTriggerMode::Never;
    return PinToolbarTriggerMode::Hover;
}

inline constexpr const char* pinToolbarTriggerModeToString(PinToolbarTriggerMode mode) noexcept {
    switch (mode) {
        case PinToolbarTriggerMode::Click: return "click";
        case PinToolbarTriggerMode::Never: return "never";
        case PinToolbarTriggerMode::Hover:
        default: return "hover";
    }
}

/// 贴图常规外置工具栏显隐与粘滞性决策输入
struct PinToolbarVisibilityInput {
    PinToolbarTriggerMode triggerMode = PinToolbarTriggerMode::Hover;
    bool isHovering = false;
    float hoverAlpha = 0.0f;
    bool clickToolbarPinned = false;
    bool isFolded = false;
    bool isDragging = false;
    bool isResizing = false;
    bool isSelectingText = false;
    bool isCropMode = false;
    bool isEditingTextReplace = false;
};

/// 贴图常规外置工具栏显隐与粘滞性决策结果
struct PinToolbarVisibilityDecision {
    bool shouldShow = false;
    bool sticky = false;
};

/// 纯函数：根据触发模式与当前交互状态裁决常规外置工具栏是否展示及是否粘滞（SSOT）
inline constexpr PinToolbarVisibilityDecision resolvePinToolbarVisibility(
    const PinToolbarVisibilityInput& in) noexcept {
    if (in.isFolded || in.isDragging || in.isResizing ||
        in.isSelectingText || in.isCropMode || in.isEditingTextReplace) {
        return {false, false};
    }
    switch (in.triggerMode) {
        case PinToolbarTriggerMode::Never:
            return {false, false};
        case PinToolbarTriggerMode::Click:
            return {in.clickToolbarPinned, in.clickToolbarPinned};
        case PinToolbarTriggerMode::Hover:
        default:
            return {in.isHovering && in.hoverAlpha > 0.05f, false};
    }
}

/// Click 触发模式下左键纯短单击画布松手决策
enum class PinCanvasClickReleaseAction : uint8_t {
    None = 0,
    ClearTextSelectionOnly = 1, // 本次点击前存在 OCR 文字选区：仅清选区，不误弹工具栏
    ToggleClickToolbar = 2,     // 无选区纯短单击画布：零延迟切换外置工具栏显隐
};

struct PinCanvasClickReleaseInput {
    PinToolbarTriggerMode triggerMode = PinToolbarTriggerMode::Hover;
    bool isFolded = false;
    bool isCropMode = false;
    bool isEditingTextReplace = false;
    bool wasDragging = false;             // 移动距离已达到 kDragStartThresholdDip 阈值
    bool wasResizing = false;
    bool hitInteractiveButton = false;    // 点中内嵌按钮/译文条/手柄
    bool hadTextSelectionOnPress = false; // 左键按下时原本持有 OCR 文字选区
    bool hasTextSelectionNow = false;     // 松手时仍有选区（如刚完成划选文字）
};

/// 纯函数：判定 Click 模式下画布左键松手是否切换外置工具栏或仅清空选区（SSOT）
inline constexpr PinCanvasClickReleaseAction resolvePinCanvasClickRelease(
    const PinCanvasClickReleaseInput& in) noexcept {
    if (in.triggerMode != PinToolbarTriggerMode::Click) {
        return PinCanvasClickReleaseAction::None;
    }
    if (in.isFolded || in.isCropMode || in.isEditingTextReplace ||
        in.wasDragging || in.wasResizing || in.hitInteractiveButton ||
        in.hasTextSelectionNow) {
        return PinCanvasClickReleaseAction::None;
    }
    if (in.hadTextSelectionOnPress) {
        return PinCanvasClickReleaseAction::ClearTextSelectionOnly;
    }
    return PinCanvasClickReleaseAction::ToggleClickToolbar;
}

/// 纯函数：判断当前指针位置相对按下点是否已达到贴图窗口拖拽起始阈值（4.0 DIP * safeDpiScale）(SSOT)
inline constexpr bool hasExceededPinDragStartThreshold(
    POINT pressClientPt,
    POINT currentClientPt,
    float dpiScale) noexcept {
    const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    const float dx = static_cast<float>(currentClientPt.x - pressClientPt.x);
    const float dy = static_cast<float>(currentClientPt.y - pressClientPt.y);
    const float thresholdPx = PinInteractionConstants::kDragStartThresholdDip * safeScale;
    return (dx * dx + dy * dy) >= (thresholdPx * thresholdPx);
}

/// 贴图窗口拖拽移窗放行策略输入（统一覆盖折叠态与展开态，彻底解耦 m_leftPressStartedOnCanvas）
struct PinWindowDragMoveInput {
    PinToolbarTriggerMode triggerMode = PinToolbarTriggerMode::Hover;
    bool isFolded = false;
    bool isDragging = false;
    bool movedBeyondThreshold = false;
};

/// 纯函数：判定当前窗口拖拽是否必须先越过 kDragStartThresholdDip (4 DIP) 阈值再开始移窗（SSOT）
/// - 折叠态（Hover / Click / Never 全模式）：始终启用 4 DIP 阈值缓冲，避免双击展开时手微抖 1~2px 造成误位移；
/// - 展开态 Click 模式：启用 4 DIP 阈值缓冲，保护左键纯短单击画布切换外置工具栏不偏位；
/// - 展开态 Hover / Never 模式：保持零门槛即时跟手拖动。
inline constexpr bool requiresPinDragStartThreshold(
    PinToolbarTriggerMode triggerMode,
    bool isFolded) noexcept {
    return isFolded || (triggerMode == PinToolbarTriggerMode::Click);
}

/// 纯函数：判定当前 WM_MOUSEMOVE 是否应执行窗口平移与磁吸（SSOT）
/// 无论 Hover / Click / Never 任何工具栏模式，折叠态达到 4 DIP 阈值后无条件允许自由拖动。
inline constexpr bool shouldApplyPinWindowDragMove(
    const PinWindowDragMoveInput& in) noexcept {
    if (!in.isDragging) {
        return false;
    }
    if (requiresPinDragStartThreshold(in.triggerMode, in.isFolded) &&
        !in.movedBeyondThreshold) {
        return false;
    }
    return true;
}

/// 贴图左键窗口拖拽结束 (WM_LBUTTONUP) 后的后处理策略决策（SSOT）
struct PinDragReleaseDecision {
    bool shouldScheduleSessionSave = false; // 是否调度会话持久化
    bool shouldRestoreHoverToolbar = false; // Hover 模式展开态松手后立即唤醒外置工具栏并启动淡入定时器
    bool shouldRenderCanvas = false;        // 是否需要安全重绘画布
};

/// 纯函数：判定窗口拖拽松手后的持久化与工具栏恢复策略（SSOT）
/// - 折叠态：绝不错误刷出外置工具栏或重启 hover 淡入定时器；仅在实际产生移窗位移后持久化会话；
/// - 展开态：Hover 模式且光标仍在窗内时恢复工具栏，Click / Never 模式保持静默重绘并持久化。
inline constexpr PinDragReleaseDecision resolvePinDragReleaseDecision(
    PinToolbarTriggerMode triggerMode,
    bool isFolded,
    bool didMoveWindow,
    bool cursorStillInsideWindow) noexcept {
    PinDragReleaseDecision out{};
    if (isFolded) {
        out.shouldScheduleSessionSave = didMoveWindow;
        out.shouldRestoreHoverToolbar = false;
        out.shouldRenderCanvas = false;
        return out;
    }
    out.shouldScheduleSessionSave = true;
    if (triggerMode == PinToolbarTriggerMode::Hover && cursorStillInsideWindow) {
        out.shouldRestoreHoverToolbar = true;
        out.shouldRenderCanvas = true;
    } else {
        out.shouldRestoreHoverToolbar = false;
        out.shouldRenderCanvas = (triggerMode != PinToolbarTriggerMode::Hover);
    }
    return out;
}

/// 贴图 Esc 分层退出决策：
///   - 只有真正的模态子状态（文字选区高亮、选字模式）才消耗第 1 下 Esc；
///   - Click 模式下单击弹出的常规浮动工具栏属于「非模态伴生操作条」（与 Hover 模式下工具栏显示时按 Esc 直接关闭一致），
///     绝不劫持全局关闭键 Esc，避免「点击选中贴图 -> 按 Esc 关闭」被迫连按两次 Esc；
///     用户收起工具栏仍可通过再点一次贴图画布或点击外部失焦完成。
enum class PinEscapeAction : uint8_t {
    ClearTextSelection = 0,
    ExitTextSelectionMode = 1,
    DismissClickToolbar = 2,
    ClosePin = 3,
};

inline constexpr PinEscapeAction resolvePinEscapeAction(
    bool hasSelectedText,
    bool isTextSelectionMode,
    bool /*isClickToolbarPinned*/) noexcept {
    if (hasSelectedText) return PinEscapeAction::ClearTextSelection;
    if (isTextSelectionMode) return PinEscapeAction::ExitTextSelectionMode;
    return PinEscapeAction::ClosePin;
}

/// Click 模式下点击外置工具栏按钮后是否自动收起工具栏（一次性离开类动作收起，可连点类动作保持展开）
inline constexpr bool shouldCollapseClickToolbarAfterPinButton(int btnId) noexcept {
    switch (btnId) {
        case 0:  // kPinBtnFold
        case 3:  // kPinBtnEdit
        case 8:  // kPinBtnClose
        case 40: // kPinBtnCrop
        case 42: // kPinBtnNote
            return true;
        default:
            return false;
    }
}

/// 贴图悬浮工具栏自适应布局结果 (支持窄窗口自动多行网格与缩放避让)
struct PinHoverToolbarLayout {
    D2D1_RECT_F toolbarRect{};
    D2D1_RECT_F buttons[PinInteractionConstants::kHoverToolbarButtonCount]{};
    int columns = PinInteractionConstants::kHoverToolbarButtonCount;
    int rows = 1;
};

struct PinResizeDrag {
    // Each axis is -1 for the leading edge, +1 for the trailing edge, or 0.
    POINT direction{};
    POINT pressScreen{};
    POINT anchorScreen{};
    float startScale = PinInteractionConstants::kDefaultPinScale;
    bool hasResized = false;

    bool active() const noexcept { return direction.x != 0 || direction.y != 0; }
    D2D1_POINT_2F anchorFraction() const noexcept;
    LPCWSTR cursorId() const noexcept;
    float scaleAt(POINT screenPoint, SIZE imageSize) const noexcept;
};

/// 贴图窗口鼠标指针形态枚举 (映射至 Win32 IDC_SIZEALL / IDC_HAND / IDC_IBEAM)
enum class PinCursorKind {
    MoveWindow = 0, // IDC_SIZEALL: 空白处平移拖拽贴图窗口
    HandButton = 1, // IDC_HAND:    悬浮工具栏、微晶操作胶囊或二维码角标
    TextBeam   = 2, // IDC_IBEAM:   原图实景智能 I 型文本选字指针
};

/// 贴图窗口鼠标左键按下动作决策枚举
enum class PinLeftPressMode {
    PressInteractiveButton = 0, // 命中按钮：进入 Drag-First 按钮候选
    StartLiveTextSelection = 1, // 命中已识别文字热区（或按住 Alt）：原图直接划字选词
    StartWindowDrag        = 2, // 命中无字空白处：清除已有选区并直接拖动贴图窗口
};

/// 贴图原图实景选字 (Live Text) 输入命中快照
struct PinLiveTextState {
    bool isFolded = false;
    bool isDragging = false;
    bool isSelectingText = false;
    bool hoverInteractiveButton = false;
    bool altHeld = false;
    bool textSelectionMode = false;
    bool liveTextEnabled = true;
    bool ocrReady = false;
    bool hitTextBlock = false;
    bool isTextCard = false;  // F3 生成式文本/色卡贴图：Drag-First 默认随手即拖，Alt 或显式选字态才进入划词
    bool spaceHeld = false;   // 按住 Space 键万能拖动兜底（供全屏密集文字截图随时移窗）
    bool dragFirstMode = false; // 用户配置 /capture/pinInteractionMode="drag_first" 时常规贴图亦启用拖拽优先
};

class PinInputController {
public:
    static PinResizeDrag hitTestResize(const RECT& windowRect, POINT screenPoint,
                                       float dpiScale, float currentScale) noexcept;

    /// 解析贴图窗口 WM_KEYDOWN / WM_SYSKEYDOWN 消息，返回强类型动作决策
    /// 当 hasActiveTextContext 为 true（处于 OCR 文字选择态或已有选中文字块）时，
    /// 自动屏蔽 'R' / 'L' 系的快捷旋转以防止误触清空文字选区。
    static PinShortcutDecision resolveKeyDown(WPARAM wParam,
                                              bool ctrl,
                                              bool shift,
                                              bool alt,
                                              bool hasActiveTextContext = false) noexcept;

    /// 原图实景选字 (Live Text) 光标状态机决策：
    /// 无需按住 Alt 或手动切模式，悬停文字框自动返回 TextBeam (IDC_IBEAM)，空白处返回 MoveWindow (IDC_SIZEALL)
    static PinCursorKind resolveCursorKind(const PinLiveTextState& state) noexcept;

    /// 原图实景选字 (Live Text) 鼠标左键按下决策：
    /// 命中文字框时直接启动流式选字，命中空白处时直接拖动贴图窗口，命中工具按钮时走 Drag-First 候选
    static PinLeftPressMode resolveLeftPressMode(const PinLiveTextState& state,
                                                 bool hitInteractiveButton) noexcept;

    /// 将任意角度归一化为 [0, 360) 范围内的正交角度 (90 / 180 / 270)，非法角度返回 0
    static int normalizeRightAngleDegrees(int angleDeg) noexcept;

    /// 对贴图源矩阵及色彩备份矩阵执行正交旋转，并同步更新宽高
    static bool applyRotation(cv::Mat& sourceImage,
                              cv::Mat& colorBackup,
                              int& origWidth,
                              int& origHeight,
                              int angleDeg);

    /// 对贴图源矩阵及色彩备份矩阵执行水平或垂直镜像翻转
    static bool applyFlip(cv::Mat& sourceImage,
                          cv::Mat& colorBackup,
                          bool horizontal);

    /// 计算正交旋转后的窗口目标矩形：以当前贴图中心为锚点原地旋转，并钳制在显示器工作区内防止越界
    static RECT calculateRotatedWindowRect(const RECT& currentRect,
                                           int newWidth,
                                           int newHeight,
                                           const RECT& workArea) noexcept;

    /// 计算悬浮工具栏及其按钮的自适应几何布局（窄贴图自动折行/紧凑缩放，支持扩展按钮按配置显隐）
    static PinHoverToolbarLayout computeHoverToolbarLayout(float windowWidth,
                                                           float windowHeight,
                                                           float dpiScale) noexcept;
    static PinHoverToolbarLayout computeHoverToolbarLayout(float windowWidth,
                                                           float windowHeight,
                                                           float dpiScale,
                                                           const PinHoverToolbarOptions& options) noexcept;

    /// 计算悬浮工具栏下方微晶快捷键提示胶囊矩形（自动根据窗口宽高钳制与避让）
    static D2D1_RECT_F computeTooltipRect(const D2D1_RECT_F& toolbarRect,
                                          float anchorX,
                                          float windowWidth,
                                          float windowHeight,
                                          float dpiScale) noexcept;

    /// 判定当前贴图尺寸及卡片类型在常规鼠标悬停时是否应浮现 8 按钮工具栏：
    /// 小尺寸贴图 (width < 260*scale 或 height < 108*scale) 及紧凑微晶字签 (isTextCard && height < 140*scale)
    /// 默认不弹出遮挡正文的顶部工具栏（全部功能由右键菜单与快捷键承载），保障视线零遮挡与随手即拖。
    static bool shouldShowHoverToolbar(float windowWidth,
                                       float windowHeight,
                                       float dpiScale,
                                       bool isTextCard = false) noexcept;

    /// 判定鼠标在贴图窗口内移动时是否应自动赋予键盘焦点
    /// 当贴图右键菜单、分组菜单、分组内联重命名或系统原生菜单处于打开态时（isTransientPopupOpen=true），
    /// 或当前前景焦点属于外部跨进程窗口（isForegroundSameThread=false，如用户在 IDE/浏览器工作期间仅悬停滚轮缩放贴图 #393）时，
    /// 严禁贴图悬停抢焦，避免向瞬态弹出菜单投递 WM_KILLFOCUS 闪退或打断外部前台应用输入焦点。
    static bool shouldAutoFocusOnHover(bool isWindowFocused,
                                       bool isClickThrough,
                                       bool isOverlayVisible,
                                       bool isTransientPopupOpen = false,
                                       bool isForegroundSameThread = true) noexcept;

    /// 判断候选矩形（附带外扩安全呼吸间距）是否与任意内容矩形发生重叠
    static bool doesRectOverlapAnyObstacle(const D2D1_RECT_F& candidate,
                                           const std::vector<D2D1_RECT_F>& obstacles,
                                           float paddingPx = 0.0f) noexcept;

    /// 内容感知译图状态胶囊布局计算（Issue #64）：
    /// 严格按「零遮挡优先」依次评估 BottomCenter -> BottomRight -> BottomLeft -> TopLeft；
    /// 非悬停且非刚翻译完的瞬态确认期直接隐藏；在满文小图中若任意候选位都会压住译文文字或工具栏，
    /// 直接返回 PinTranslatePillSlot::Hidden，绝不遮挡用户的任何译文内容。
    static PinTranslatePillLayout computeTranslateStatusPillPlacement(
        float windowWidth,
        float windowHeight,
        float pillWidth,
        float pillHeight,
        float dpiScale,
        bool isHoveringOrTransient,
        const std::vector<D2D1_RECT_F>& translatedTextRects,
        const D2D1_RECT_F& toolbarRect = {},
        const D2D1_RECT_F& groupBadgeRect = {}) noexcept;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PININPUTCONTROLLER_H
