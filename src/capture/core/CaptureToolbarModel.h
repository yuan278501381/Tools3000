#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureToolbarModel.h — 截图覆盖层纯枚举与独立工具栏/弹层模型数据结构
//
// 职责:
//   1. 定义截图覆盖层模式/状态、工具栏命令、选区比例预设、子菜单/滑块/下拉/微面板枚举；
//   2. 定义独立工具栏与弹出层模型结构体（SliderPopupState、DropdownMenuState、
//      StylePopoverState、HoverMenuControllerState、ToolbarButton、CaptureToolbarPressState、
//      AspectRatioPopupState、SizeInlineEditState、QrResultPopupRow、QrResultPopupState）；
//   3. 定义 8 种互斥弹出浮层的唯一强互斥载体 ActiveCapturePopup（std::variant）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_MODEL_H
#define TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_MODEL_H

#include "capture/core/BeautyShell.h"
#include "capture/core/MarkupEngine.h"

#include <d2d1.h>
#include <windows.h>

#include <algorithm>
#include <array>
#include <string>
#include <string_view>
#include <utility>
#include <variant>
#include <vector>

namespace tools3000::capture {

enum class OverlayMode { Screenshot, RecordRegion };
enum class OverlayState { Idle, Selecting, Selected, Marking };

enum class ToolbarCommand {
    SelectTool,
    SelectColor,
    ChooseCustomColor,
    ToggleCornerRadius,
    Undo,
    Redo,
    Clear,
    ExtractText,
    Translate,
    PinWindow,
    ScrollCapture,
    StartRecord,
    ToggleBeautyShell,       // 一键切换美化外壳导出模式 (CleanShot X / PixPin 风格)
    Copy,                    // 复制到剪贴板 (Ctrl+C)
    QuickSave,               // 保留原命令 ID，左键另存为，右键快速保存
    Confirm,
    Cancel,
    // 二级属性栏专属命令
    ToggleFill,              // 切换填充模式
    CycleStrokeWidth,        // 循环切换线宽 (2, 4, 6, 8, 12, 16)
    CycleElementCornerRadius,// 循环切换标注圆角 (0, 8, 14, 20)
    ToggleLineStyleDropdown,  // 展开/收起线条样式下拉菜单
    SelectLineStyle,         // 选择线条样式 (实线/虚线/点线/点划线)
    ToggleArrowStyleDropdown,// 展开/收起箭头样式下拉菜单
    SelectArrowStyle,        // 选择箭头样式 (标准/细线/双向)
    ToggleShapeDropdown,     // 展开/收起形状下拉菜单
    TogglePenDropdown,       // 展开/收起画笔下拉菜单
    ToggleArrowDropdown,     // 展开/收起箭头主下拉菜单
    ToggleMosaicDropdown,    // 展开/收起马赛克下拉菜单
    SelectMosaicType,        // 选择马赛克类型 (像素/高斯模糊)
    SelectTextMarkupMode,    // 选择智能文字批注子模式 (荧光笔 / 波浪线 / 直线 / 矩形区域高亮)
    CycleBeautyStyle,        // 切换美化外壳形态 (画布衬底 / macOS 窗口 / 极简边影 / 撕裂边缘)
    CycleBeautyMacTheme,     // 切换 macOS 窗口顶栏外观 (自动 / 浅色 / 深色)
    CycleBeautyBg,           // 循环切换美化外壳背景预设 (仅画布衬底模式)
    CycleBeautyPadding,      // 循环切换美化外壳留白档位与连续滑块 (仅画布衬底模式: 智能 / 4 / 6 / 12 / 24 / 48 / 64 + 0~96px)
    CycleBeautyRadius,       // 循环切换美化外壳圆角 (0, 8, 10, 12, 16, 24, 32)
    CycleBeautyTornEdges,    // 切换撕裂边缘方向 (底边 / 上下 / 左右 / 四边 / 四边独立组合)
    CycleBeautyMinimalStyle, // 切换极简边影样式 (边框+柔影 / 仅边框 / 仅柔影)
    ToggleNumberShape,       // 切换序号形状 (圆形/圆角微晶胶囊)
    ToggleNumberFormatDropdown, // 展开/收起序号编号制式下拉菜单 (1,2,3 / ABC / abc / I,II,III / 一,二,三)
    ResetNumberCounter,      // 重置序号计数器为 1 (Snipaste / PixPin 标杆)
    ToggleSpotlightShape,    // 切换聚光灯形状 (矩形/圆角矩形 vs 椭圆)
    CycleSpotlightDim,       // 调节聚光灯背景弱化暗度 (15% ~ 85%)
    CycleMagnifierScale,     // 循环切换局部放大镜倍率 (1.5x / 2.0x / 3.0x / 4.0x)
    ToggleMagnifierCallout,  // 切换局部放大镜引出详图模式 (零遮挡旁路引出 / 原位同心透镜)
    ToggleMagnifierCalloutStyleDropdown, // 展开/收起放大镜引出线样式下拉菜单 (学术双切线 / 工程折线 / ISO虚线 / 单轴指中心)
    ToggleTextOutline,       // 切换文字描边开关 (开启/关闭)
    SelectTextOutlineColor,  // 选择文字描边颜色 (自适应/曜石黑/纯白)
    ToggleCurvedTextMode,    // 切换普通文本框 (0) / 曲线文字 (1)
    ToggleTextFontDropdown,  // 展开/收起文字字体下拉菜单（精选 + 懒加载系统字体）
    ToggleTextStyleDropdown, // 展开/收起文字样式与 4 套一键预设弹层
    SelectTextColorTarget,   // 切换文字四通道配色目标 (0=字色A, 1=描边, 2=外框/曲线底线, 3=填充)
    SelectColorChannel,      // 几何图形平等双通道切换 (0=边框色, 1=填充色) / 箭头主色与描边
    ClearColorChannel,       // 调色板最左侧「无色/关闭」(∅) 一键关闭当前边框/填充/描边/外框通道
    ToggleArrowShadow,       // 箭头柔和投影开关 (初始默认关闭)
    ToggleArrowAppearanceDropdown, // 展开/收起箭头外观面板 (柔和投影 + 箭头外描边开关/粗细/颜色)
    ToggleCurveMode,         // 切换折线 / 平滑曲线
    ToggleLineArrow,         // 切换直线箭头开关 (复选框)
    ToggleStartCapDropdown,  // 展开/收起起点端点样式下拉菜单
    SelectStartCap,          // 选择起点端点样式
    ToggleEndCapDropdown,    // 展开/收起终点端点样式下拉菜单
    SelectEndCap,            // 选择终点端点样式
    // 录屏准备栏专属命令 (世界级 Pre-Recording Setup Bar)
    RecordToggleWindowLock,  // 切换独立窗口 WGC 录制 (遮挡不穿帮) / 区域录制
    RecordToggleFormat,      // 切换录制格式 (MP4 / GIF)
    RecordCycleFps,          // 循环切换帧率 (15 / 30 / 60 fps)
    RecordCycleQuality,      // 循环切换画质 (标准 / 高清 / 原画)
    RecordToggleStudio,      // 单次会话切换：本次录完是否进入演播室（绝不修改全局默认配置）
    RecordCycleClickEffect,  // 循环切换鼠标点击特效 (无 / 水波纹 / macOS缩放 / 水波+缩放)
    RecordToggleKeycast,     // 开关按键回显 (Keycast)
    RecordToggleSystemAudio, // 开关录制系统声音
    RecordToggleMicrophone,  // 开关录制麦克风（分体胶囊左舱）
    RecordSelectMicSource,   // 选择麦克风输入来源（分体胶囊右舱下拉箭头）
    RecordToggleSettingsMenu,// 展开录屏前快捷高级设置级联菜单 (自动运镜 / 倒计时 / 隐藏桌面图标 / 任务栏 / 打字运镜 / 人声降噪 / 更多设置)
    RecordStartConfirm,      // 正式确认开始录制 (开始录制)
    // 选区侧边浮动菜单专属命令 (PixPin 标杆交互)
    SideToggleCornerRadius,  // 侧边展开/收起选区圆角滑块面板
    SideInvertSelection,     // 侧边反选/选区翻转
    SideResetSelection,      // 侧边重置选区直角
    SideCycleAspectRatio,    // 侧边快速锁定/切换选区固定比例 (自由/16:9/4:3/1:1/黄金比例)
    ScanQrCode,              // 主动识别选区内二维码（Ctrl+Q 可自定义，弹出多码微晶结果浮窗）
    ToggleEffectBrushMode,   // 切换马赛克/模糊/智能消除绘制形态（0=矩形框, 1=自由涂抹画笔）
    ToggleToolbarCustomizer, // 打开/关闭截图工具栏现场就地自定义浮卡（永久锁定不可隐藏）
    ToggleCaptureWatermark,  // 截屏现场一键开关全局截图水印 (#377-6)
    ToggleAspectRatioPopup,  // 截屏主工具栏快速选区比例预设弹窗 (#478)
    StartCollage,
};

enum class AspectRatioPreset {
    Free = 0,     // 自由比例
    Ratio_16_9,   // 16:9
    Ratio_4_3,    // 4:3
    Ratio_1_1,    // 1:1
    Ratio_Golden, // 黄金比例 (1.618:1)
    Ratio_3_2,    // 3:2
    Ratio_16_10,  // 16:10
    Ratio_21_9,   // 21:9
    Ratio_9_16,   // 9:16
    Ratio_3_4,    // 3:4
    Ratio_2_3,    // 2:3
    COUNT
};

enum class SubmenuType {
    None = 0,
    LineStyle,
    ArrowStyle,
    ShapeType,
    PenType,
    ArrowType,
    MosaicType,
    StartCapStyle,
    EndCapStyle,
};

enum class SliderPopupType {
    None = 0,
    StrokeWidth,            // 线宽无级滑块 (1~30px)
    CornerRadius,           // 标注圆角无级滑块 (0~60px)
    SelectionCornerRadius,  // 选区圆角无级滑块 (0~120px) (PixPin 标杆)
    TextFontSize,           // 字号无级滑块 (12~72px)
    MosaicBlockSize,        // 马赛克颗粒度无级滑块 (2~40px)
    SpotlightDim,           // 聚光灯暗化浓度无级滑块 (15~85%)
    OutlineWidth,           // 边框/描边粗细无级滑块 (0~12px)
};

struct SliderPopupState {
    SliderPopupType type = SliderPopupType::None;
    D2D1_RECT_F popupRect{};
    D2D1_RECT_F trackRect{};
    D2D1_RECT_F thumbRect{};
    std::vector<std::pair<int, D2D1_RECT_F>> presetButtons;
    int minValue = 1;
    int maxValue = 30;
    int currentValue = 4;
    bool isDragging = false;
    float dragAnchorX = 0.0f;
};

enum class DropdownType {
    None = 0,
    RecordFormat,        // MP4 / GIF
    RecordFps,           // 15 / 30 / 60 fps
    RecordQuality,       // 标准 / 高清 / 原画
    RecordClickEffect,   // 无特效 / 柔光水波 / macOS缩放 / 水波+缩放
    RecordMoreSettings,  // 录屏前级联设置菜单 (FocuSee 风格)
    RecordMicSource,     // 录屏麦克风输入源选择菜单 (系统默认 / 笔记本内置麦 / 耳机麦等)
    RecordScopePicker,   // 录屏范围切换菜单 (选区域 / 选窗口 / 选全屏 + 窗口/显示器二级列表)
    RecordWindowPicker,  // 录屏独立窗口选择器 (按 Z-Order 列出全部可捕获窗口，含后台/被遮挡窗口)
    RecordMonitorPicker, // 多显示器全屏录制选择器 (按显示器一键全屏或全虚拟屏)
    BeautyShellStyle,        // 外壳形态四选一: 画布衬底 / macOS 窗口 / 极简边影 / 撕裂边缘
    BeautyShellMacTheme,     // macOS 窗口顶栏外观: 自动 / 浅色 / 深色
    BeautyShellBg,           // 8 套画布渐变预设 (带渐变色块实时预览)
    BeautyShellPadding,      // 智能 / 4px / 6px / 12px / 24px / 48px / 64px + 0~96px 连续微调滑块
    BeautyShellRadius,       // R0 / R8 / R10 / R12 / R16 / R24 / R32
    BeautyShellTornEdges,    // 撕裂边缘方向选择 (底边 / 上下 / 左右 / 四边 + 四边独立开关)
    BeautyShellMinimalStyle, // 极简白底防粘连样式 (边框+柔影 / 仅边框 / 仅柔影)
    ShapeMode,           // 几何图形 (Shift+1) / 聚光灯 (Shift+0)
    NumberFormat,        // 1,2,3 / A,B,C / a,b,c / I,II,III / 一,二,三
    MagnifierCalloutStyle, // 放大镜引出线样式 (学术双切线 / 工程折线 / ISO虚线 / 单轴指中心)
    TextFontFamily,      // 截图标注文字字体选择（精选置顶 + 底部懒加载更多系统字体）
    TextStylePanel,      // 截图标注文字样式与 6 套一键预设面板（粗斜下划线/对齐/描边粗细/圆角/线型/投影/曲线底线）
    ArrowAppearancePanel,// 箭头外观微面板（柔和投影 / 箭头外描边开关 + 描边粗细与颜色，默认全关）
    ScrollCaptureMode,   // 长截图按钮悬停方向直选子菜单（纵向自动 / 纵向手动 / 横向 / 全向）(#377-2a)
};

/// 截图标注工具参数隔离族（彻底杜绝跨工具线宽与颜色串台污染）
enum class MarkupToolFamily {
    ShapeLine = 0, // 矩形/椭圆/直线/箭头/画笔/序号/聚光灯/水印
    Highlight,     // 智能划词荧光笔/波浪线/下划线/矩形高亮
    PrivacyBrush,  // 马赛克/高斯模糊/智能消除笔刷
    Text,          // 文字标注（独立字色 + 独立字号）
    Magnifier,     // 局部放大镜（独立镜框色 + 独立框粗）
};

inline MarkupToolFamily resolveMarkupToolFamily(MarkupTool tool) noexcept {
    switch (tool) {
        case MarkupTool::Highlight:
            return MarkupToolFamily::Highlight;
        case MarkupTool::Mosaic:
        case MarkupTool::Blur:
        case MarkupTool::Inpaint:
        case MarkupTool::Eraser:
            return MarkupToolFamily::PrivacyBrush;
        case MarkupTool::Text:
            return MarkupToolFamily::Text;
        case MarkupTool::Magnifier:
            return MarkupToolFamily::Magnifier;
        default:
            return MarkupToolFamily::ShapeLine;
    }
}

struct DropdownItem {
    int id = 0;
    std::wstring label;
    std::wstring hint;
    bool isSelected = false;
    bool isHovered = false;
    D2D1_RECT_F rect{};
    bool hasSwatch = false;
    D2D1_COLOR_F swatchColor1{};
    D2D1_COLOR_F swatchColor2{};
    bool isSeparator = false;
    bool hasChildMenu = false;
    std::vector<DropdownItem> childItems;
    std::wstring previewFontFamily; // 非空时以该字体自身预览渲染标题（所见即所得字体下拉）
};

struct DropdownMenuState {
    DropdownType type = DropdownType::None;
    D2D1_RECT_F anchorButtonRect{};
    D2D1_RECT_F menuRect{};
    D2D1_RECT_F childMenuRect{};
    std::vector<DropdownItem> items;
    int hoveredIndex = -1;
    int activeParentIndex = -1;
    int hoveredChildIndex = -1;
    int scrollOffset = 0;          // 超长列表（如系统字体展开态）滚轮滚动起始索引
    int visibleItemCount = 0;      // 当前可见项窗口大小（0 表示全量显示不滚动）
    int previewOriginalValue = -1; // 实时预览回退备份
    BeautyBackgroundType originalBgType = BeautyBackgroundType::StudioSlate;
    BeautyShellStyle originalShellStyle = BeautyShellStyle::Canvas;
    BeautyMacTheme originalMacTheme = BeautyMacTheme::Auto;
    int originalPadding = kBeautyPaddingAuto;
    uint8_t originalTornEdgesMask = kBeautyTornBottom;
    bool originalMinimalShadow = true;
    bool originalMinimalBorder = true;
    // 内嵌连续微调滑块区域（供 BeautyShellPadding 0~96px 像素级精调）
    bool hasEmbeddedSlider = false;
    D2D1_RECT_F sliderSectionRect{};
    D2D1_RECT_F sliderTrackRect{};
    int sliderMin = kBeautyPaddingSliderMin;
    int sliderMax = kBeautyPaddingSliderMax;
    int sliderValue = 0;
    bool isDraggingSlider = false;
};

/// 方案二：文本与几何图形独立属性专属微面板类型（开关 + 选色 + 专属精调就地一站式闭环）
enum class StylePopoverType {
    None = 0,
    ShapeBorder,   // 矩形/椭圆 边框微面板（开关 + 颜色 + 线型 + 粗细）
    ShapeFill,     // 矩形/椭圆 填充微面板（开关 + 颜色 + 不透明度）
    TextColor,     // 文字 字色微面板（常开 + 颜色 + 不透明度）
    TextOutline,   // 文字 描边微面板（开关 + Auto/颜色 + 粗细）
    TextBoxBorder, // 文字 外框/曲线底线微面板（开关 + 颜色 + 线型 + 粗细/圆角 或 端点圆点）
    TextBoxFill,   // 文字 背景填充微面板（开关 + 颜色 + 不透明度）
    EffectBrushStyle,// 马赛克 / 模糊 / 智能消除专属样式微面板（矩形框 | 自由涂抹 + 笔刷粗细滑块 8..64px）
    EraserStyle,     // 画笔局部橡皮擦半径微面板（半径滑块 8..60px）
};

enum class StylePopoverHitKind {
    None = 0,
    EnableSwitch,
    AutoColor,
    ColorSwatch,
    CustomColor,
    LineStyleOption,
    WidthOption,
    OpacityOption,
    RadiusOption,
    CurvedDotsToggle,
    EffectModeOption, // 矩形框 (0) / 自由涂抹 (1) 分段芯片
    SliderTrack,      // 微面板内置连续可拖拽滑轨（笔刷粗细 8..64px / 橡皮擦半径 8..60px）
};

struct StylePopoverHitItem {
    StylePopoverHitKind kind = StylePopoverHitKind::None;
    int intParam = 0;
    MarkupColor color{};
    std::wstring label;
    bool isSelected = false;
    D2D1_RECT_F rect{};
};

struct StylePopoverState {
    StylePopoverType type = StylePopoverType::None;
    D2D1_RECT_F anchorButtonRect{};
    D2D1_RECT_F popupRect{};
    D2D1_RECT_F headerRect{};
    D2D1_RECT_F titleRect{};
    D2D1_RECT_F switchTrackRect{};
    float colorDividerY = 0.0f;
    float section1LabelY = 0.0f;
    float section2LabelY = 0.0f;
    float section3LabelY = 0.0f;
    std::vector<StylePopoverHitItem> hitItems;
    int hoveredHitIndex = -1;
    bool openedByHover = false;
    DWORD openedTick = 0;
    D2D1_RECT_F sliderTrackRect{};
    int sliderMin = 8;
    int sliderMax = 64;
    int sliderValue = 18;
    bool isDraggingSlider = false;
};

/// 多项二级菜单「悬停即显 / 移出即隐 + 安全走廊」统一控制状态
struct HoverMenuControllerState {
    bool active = false;
    bool openedByHover = false;
    DWORD openedTick = 0;
    ToolbarCommand triggerCommand = ToolbarCommand::SelectTool;
    int triggerIntParam = 0;
    MarkupTool triggerTool = MarkupTool::Rectangle;
    D2D1_RECT_F triggerRect{};

    bool pendingOpen = false;
    ToolbarCommand pendingOpenCmd = ToolbarCommand::SelectTool;
    int pendingOpenIntParam = 0;
    MarkupTool pendingOpenTool = MarkupTool::Rectangle;
    D2D1_RECT_F pendingOpenRect{};

    bool pendingClose = false;
    bool modalDialogActive = false;
};

enum class ColorFormatType {
    HEX = 0,     // #3A86FF
    RGB,         // rgb(58, 134, 255)
    RGBA,        // rgba(58, 134, 255, 1.0)
    HEX_0x,      // 0x3A86FF
    HSL,         // hsl(217, 100%, 61%)
    HSV,         // hsv(217, 77%, 100%)
    CMYK,        // cmyk(77%, 47%, 0%, 0%)
    DEC,         // 3835647
    COUNT
};

struct ToolbarButton {
    D2D1_RECT_F rect{};
    ToolbarCommand command = ToolbarCommand::SelectTool;
    MarkupTool tool = MarkupTool::Rectangle;
    MarkupColor color = MarkupColor::Red();
    std::wstring label;
    int intParam = 0;
    LineStyle lineStyleParam = LineStyle::Solid;
    ArrowStyle arrowStyleParam = ArrowStyle::Standard;
    bool boolParam = false;
    bool hasDropdown = false;
    bool isSecondary = false;
    bool isSeparatorBefore = false;
    std::wstring tooltipHint;
};

/// 通用按钮 Press-then-Release 命中容差判定（纯逻辑，供全仓窗口与防回退单测共用）
[[nodiscard]] inline bool isPointInRectWithSlop(
    float x, float y, const D2D1_RECT_F& rect, float slopPx) noexcept {
    if (rect.right <= rect.left || rect.bottom <= rect.top) {
        return false;
    }
    const float slop = (std::max)(0.0f, slopPx);
    return x >= rect.left - slop && x <= rect.right + slop &&
           y >= rect.top - slop && y <= rect.bottom + slop;
}

/// 截图工具栏 / 子菜单按钮 Press-then-Release 状态机（SSOT，零 Win32 副作用，支持离线单测）
struct CaptureToolbarPressState {
    static constexpr float kDefaultReleaseSlopLogicalPx = 4.0f;

    struct Snapshot {
        bool active = false;
        bool isSubmenu = false;
        bool openShapeModeDropdown = false;
        bool acquiredCapture = false;
        int buttonIndex = -1;
        ToolbarButton button{};
    };

    bool active = false;
    bool isSubmenu = false;
    bool openShapeModeDropdown = false;
    bool acquiredCapture = false;
    int buttonIndex = -1;
    ToolbarButton button{};

    void beginPress(const ToolbarButton& btn,
                    int idx = -1,
                    bool submenu = false,
                    bool shapeDropdown = false,
                    bool acquiredCap = false) noexcept {
        active = true;
        isSubmenu = submenu;
        openShapeModeDropdown = shapeDropdown;
        acquiredCapture = acquiredCap;
        buttonIndex = idx;
        button = btn;
    }

    /// 先原子快照再立即复位（必须严格先于 ReleaseCapture() 调用，防止同步 WM_CAPTURECHANGED 误清状态）
    [[nodiscard]] Snapshot takeAndReset() noexcept {
        Snapshot snap{active, isSubmenu, openShapeModeDropdown, acquiredCapture, buttonIndex, button};
        reset();
        return snap;
    }

    bool cancel() noexcept {
        const bool wasActive = active;
        reset();
        return wasActive;
    }

    void reset() noexcept {
        active = false;
        isSubmenu = false;
        openShapeModeDropdown = false;
        acquiredCapture = false;
        buttonIndex = -1;
        button = {};
    }

    /// 高回报率鼠标 WM_MOUSEMOVE 队列合并守卫：涂鸦笔迹与工具栏按压态均禁合并，确保事件严格保序。
    [[nodiscard]] static bool canCoalesceMouseMove(bool isFreehandPenMarking, bool hasPressedToolbarBtn) noexcept {
        return !isFreehandPenMarking && !hasPressedToolbarBtn;
    }

    /// 仅当下一条同窗鼠标消息为 WM_MOUSEMOVE 时才允许吸收，严禁越过 WM_LBUTTONUP 等按键消息偷读后续坐标/按键态。
    [[nodiscard]] static bool shouldAbsorbNextMouseMessage(UINT nextMouseMsg) noexcept {
        return nextMouseMsg == WM_MOUSEMOVE;
    }

    /// WM_MOUSEMOVE 观察到左键位为 0 时，若队列中已有待派发的 WM_LBUTTONUP，绝不提前取消按压态。
    [[nodiscard]] static bool shouldCancelPressOnMoveWithoutLeftButton(
        bool pressActive,
        bool leftButtonDownFlag,
        bool hasQueuedLeftButtonUp) noexcept {
        return pressActive && !leftButtonDownFlag && !hasQueuedLeftButtonUp;
    }

    [[nodiscard]] static bool isSameButton(const ToolbarButton& a, const ToolbarButton& b) noexcept {
        return a.command == b.command &&
               a.tool == b.tool &&
               a.isSecondary == b.isSecondary &&
               a.intParam == b.intParam &&
               a.lineStyleParam == b.lineStyleParam &&
               a.arrowStyleParam == b.arrowStyleParam &&
               a.boolParam == b.boolParam &&
               a.hasDropdown == b.hasDropdown &&
               a.color.r == b.color.r &&
               a.color.g == b.color.g &&
               a.color.b == b.color.b &&
               a.color.a == b.color.a;
    }

    /// 判断编辑文字态下点击某工具栏命令前是否需要先退出文字编辑
    [[nodiscard]] static bool requiresTextEditExit(ToolbarCommand cmd) noexcept {
        return cmd != ToolbarCommand::SelectColor &&
               cmd != ToolbarCommand::ChooseCustomColor &&
               cmd != ToolbarCommand::ToggleFill &&
               cmd != ToolbarCommand::CycleStrokeWidth &&
               cmd != ToolbarCommand::ToggleTextOutline &&
               cmd != ToolbarCommand::SelectTextOutlineColor &&
               cmd != ToolbarCommand::ToggleCurvedTextMode &&
               cmd != ToolbarCommand::ToggleTextFontDropdown &&
               cmd != ToolbarCommand::ToggleTextStyleDropdown &&
               cmd != ToolbarCommand::SelectTextColorTarget;
    }

    [[nodiscard]] static bool shouldTriggerOnRelease(
        const Snapshot& snap,
        POINT releasePt,
        float dpiScale,
        const ToolbarButton* strictHitBtn = nullptr) noexcept {
        if (!snap.active) {
            return false;
        }
        if (strictHitBtn != nullptr) {
            return isSameButton(snap.button, *strictHitBtn);
        }
        const float scale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
        return isPointInRectWithSlop(
            static_cast<float>(releasePt.x),
            static_cast<float>(releasePt.y),
            snap.button.rect,
            kDefaultReleaseSlopLogicalPx * scale);
    }
};

/// 将主工具栏按钮映射回 CaptureToolbarConfig.h 中的 23 项可定制工具 ID（customize/cancel/confirm 及二级按钮返回空串）
inline std::string_view resolveCaptureToolbarCustomId(const ToolbarButton& btn) noexcept {
    if (btn.isSecondary) {
        return {};
    }
    switch (btn.command) {
        case ToolbarCommand::SelectTool:
            switch (btn.tool) {
                case MarkupTool::Rectangle:
                    return "rect";
                case MarkupTool::Ellipse:
                    return "ellipse";
                case MarkupTool::Line:
                    return "line";
                case MarkupTool::Spotlight:
                    return "spotlight";
                case MarkupTool::Pen:
                case MarkupTool::Highlight:
                    return "pen";
                case MarkupTool::Arrow:
                    return "arrow";
                case MarkupTool::Text:
                    return "text";
                case MarkupTool::Number:
                    return "number";
                case MarkupTool::Magnifier:
                    return "magnifier";
                case MarkupTool::Mosaic:
                case MarkupTool::Blur:
                    return "mosaic";
                case MarkupTool::Inpaint:
                    return "inpaint";
                case MarkupTool::Eraser:
                    return "eraser";
                default:
                    return {};
            }
        case ToolbarCommand::Undo:
            return "undo";
        case ToolbarCommand::Redo:
            return "redo";
        case ToolbarCommand::ExtractText:
            return "ocr";
        case ToolbarCommand::Translate:
            return "translate";
        case ToolbarCommand::ScanQrCode:
            return "qrcode";
        case ToolbarCommand::PinWindow:
            return "pin";
        case ToolbarCommand::ScrollCapture:
            return "scroll";
        case ToolbarCommand::StartRecord:
            return "record";
        case ToolbarCommand::ToggleBeautyShell:
            return "beauty";
        case ToolbarCommand::ToggleCaptureWatermark:
            return "watermark";
        case ToolbarCommand::ToggleAspectRatioPopup:
            return "aspect_ratio";
        case ToolbarCommand::Copy:
            return "copy";
        case ToolbarCommand::QuickSave:
            return "save";
        default:
            return {};
    }
}

/// 选区比例预设气泡弹窗状态（由尺寸胶囊比例徽章、主工具栏与侧边栏共享）(#478)
struct AspectRatioPopupState {
    D2D1_RECT_F anchorRect{};
    D2D1_RECT_F panelRect{};
    D2D1_RECT_F swapButtonRect{};
    std::array<D2D1_RECT_F, static_cast<size_t>(AspectRatioPreset::COUNT)> itemRects{};
    int hoveredPreset = -1;
    bool hoveredSwap = false;
    float scale = 1.0f;
};

/// 顶部尺寸胶囊原地行内精确尺寸输入状态 (支持 1200x800 / 1200*800 / 1200 800 或 Tab 切换宽/高)
struct SizeInlineEditState {
    bool active = false;
    bool editingHeight = false;
    std::wstring widthBuf;
    std::wstring heightBuf;
    bool replaceOnFirstDigit = true;
    DWORD lastInputTick = 0;
    D2D1_RECT_F widthBoxRect{};
    D2D1_RECT_F heightBoxRect{};

    void reset() noexcept {
        active = false;
        editingHeight = false;
        widthBuf.clear();
        heightBuf.clear();
        replaceOnFirstDigit = true;
        lastInputTick = 0;
        widthBoxRect = {};
        heightBoxRect = {};
    }
};

/// 主动识别二维码多码微晶结果浮窗条目（工具栏二维码按钮 / Ctrl+Q 触发，Issue #135）
struct QrResultPopupRow {
    std::string text;
    bool isUrl = false;
    D2D1_RECT_F rowRect{};
    D2D1_RECT_F copyRect{};
    D2D1_RECT_F openRect{};
};

/// 主动识别二维码多码微晶结果浮窗状态
struct QrResultPopupState {
    D2D1_RECT_F panelRect{};
    D2D1_RECT_F closeRect{};
    std::vector<QrResultPopupRow> rows;
    bool hoveredClose = false;
    int hoveredRow = -1;
    int hoveredAction = 0; // 0 = 无, 1 = 复制, 2 = 打开链接
};

struct ToolbarCustomizerItemRow {
    std::string id;
    D2D1_RECT_F rowRect{};
    D2D1_RECT_F toggleRect{};
    bool hidden = false;
    bool enabled = true;
};

struct ToolbarCustomizerPopoverState {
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
};

/// 主工具栏内按住 Alt 直接拖拽换序 / 拖出隐藏的非弹窗正交状态
struct ToolbarInlineDragState {
    bool active = false;
    bool moved = false;
    std::string toolId;
    int sourceBtnIdx = -1;
    int dropTargetOrderIdx = -1;
    float dropIndicatorX = 0.0f;
    bool willHide = false;
    D2D1_POINT_2F startPt{};
    D2D1_POINT_2F currentPt{};

    void reset() noexcept {
        *this = ToolbarInlineDragState{};
    }
};

/// 线型 / 箭头 / 端帽样式子菜单弹窗状态
struct SubmenuPopupState {
    SubmenuType type = SubmenuType::None;
    D2D1_RECT_F rect{};
    std::vector<ToolbarButton> buttons;
};

/// 尺寸 px/dp 与分辨率预设下拉面板状态
struct SizeMenuPopupState {
    D2D1_RECT_F rect{};
};

/// 8 种互斥截图弹出浮层强互斥唯一载体（禁止同屏多浮层叠压或留置空壳假活跃态）
using ActiveCapturePopup = std::variant<
    std::monostate,
    ToolbarCustomizerPopoverState, // 1. 现场自定义 / 更多工具浮卡
    StylePopoverState,             // 2. 文本/形状独立属性微面板
    DropdownMenuState,             // 3. 多态微晶下拉菜单 (含子菜单与内嵌滑块)
    SliderPopupState,              // 4. 无级滑块弹窗
    SubmenuPopupState,             // 5. 线型/箭头/端帽样式子菜单
    SizeMenuPopupState,            // 6. 尺寸 px/dp 与分辨率预设下拉面板
    AspectRatioPopupState,         // 7. 选区固定比例预设弹窗 (#478)
    QrResultPopupState             // 8. 多码二维码识别结果浮窗 (#135)
>;

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_MODEL_H
