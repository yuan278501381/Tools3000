#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTURE_STATE_H
#define TOOLS3000_CAPTURE_CAPTURE_STATE_H

#include "capture/ScreenCapture.h"
#include "capture/CaptureCollage.h"
#include "capture/MarkupEngine.h"
#include "capture/BeautyShell.h"
#include "capture/CaptureToolbarCustomizer.h"
#include "capture/ScreenRecorder.h"
#include "capture/WindowElementDetector.h"
#include "capture/CaptureFirstRunGuide.h"
#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <shlobj.h>
#include <d2d1.h>
#include <algorithm>
#include <array>
#include <cstring>
#include <filesystem>
#include <string>
#include <string_view>
#include <vector>
#include <atomic>
#include <functional>
#include <opencv2/core.hpp>

namespace tools3000::capture {

enum class OverlayMode { Screenshot, RecordRegion };
enum class OverlayState { Idle, Selecting, Selected, Marking };
enum class CaptureCompletionAction { Default, Copy, SaveAs, QuickSave, Pin };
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
    TextBoxBorder,   // 文字 外框/曲线底线微面板（开关 + 颜色 + 线型 + 粗细/圆角 或 端点圆点）
    TextBoxFill,     // 文字 背景填充微面板（开关 + 颜色 + 不透明度）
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

inline int recordBitrateToQualityLevel(int bitrateMbps) noexcept {
    if (bitrateMbps <= 4) return 0;
    if (bitrateMbps <= 8) return 1;
    if (bitrateMbps <= 16) return 2;
    return 3;
}

inline int recordQualityLevelToBitrateMbps(int qualityLevel) noexcept {
    switch (qualityLevel) {
        case 0: return 4;
        case 1: return 8;
        case 2: return 16;
        default: return 32;
    }
}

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

/// 录屏录制范围模式单一事实源（选区域 / 选独立窗口 / 选全屏）
enum class RecordScopeMode {
    Region = 0,     // 自由选区录制
    Window = 1,     // WGC 独立窗口防遮挡录制
    Fullscreen = 2, // 整屏 / 指定显示器全屏录制
};

struct RecordWindowCandidate {
    HWND hwnd = nullptr;
    uint32_t processId = 0;
    std::wstring processName;
    std::wstring title;
    RECT screenBounds{}; // 屏幕绝对物理坐标
};

struct RecordMonitorCandidate {
    HMONITOR hmon = nullptr;
    std::wstring label;
    RECT screenBounds{}; // 屏幕绝对物理坐标
    bool isPrimary = false;
};

struct RecordModeDockState {
    D2D1_RECT_F dockRect{};
    D2D1_RECT_F btnRegionRect{};
    D2D1_RECT_F btnWindowRect{};
    D2D1_RECT_F btnFullscreenRect{};
    int hoveredIndex = -1; // 0=Region, 1=Window, 2=Fullscreen
};

struct RecordSetupOptions {
    RecordScopeMode scopeMode = RecordScopeMode::Region;
    RecordFormat format = RecordFormat::MP4_H264;
    RecordFormat preferredVideoFormat = RecordFormat::MP4_H264; // 记忆原视频编码器（切 GIF 后再切回视频不丢失 H.265/WebM）
    int fps = 30;         // 15, 30, 60
    int qualityLevel = 1; // 0: 流畅 (4Mbps), 1: 高清 (8Mbps), 2: 超清 (16Mbps), 3: 原画 (32Mbps)
    int bitrateMbps = 8;  // 真实目标码率 (Mbps)，单一事实源直通编码器，绝不被三档硬编码覆盖
    bool showClickEffects = false;
    bool showClickZoom = true;
    bool includeKeycast = true;
    bool captureSystemAudio = kDefaultCaptureSystemAudio;
    bool captureMicrophone = kDefaultCaptureMicrophone;
    std::string microphoneDeviceId; // 空串 = 跟随 Windows 系统默认麦克风
    std::vector<std::pair<std::string, std::wstring>> cachedMicDevices; // 展开菜单时按需枚举的麦克风列表缓存 (id, friendlyName)
    std::wstring cachedDefaultMicName;
    std::vector<RecordWindowCandidate> cachedWindows;   // 进入录屏取景前预采集的可录制窗口快照
    std::vector<RecordMonitorCandidate> cachedMonitors; // 进入录屏取景前预采集的显示器列表快照
    int zoomEffectMode = 1;        // 0: 无缩放, 1: 2D 缩放, 2: 3D 运镜
    int countdownSeconds = 3;      // 0, 3, 5
    bool hideDesktopIcons = false; // 录制期间自动隐藏桌面图标
    bool hideTaskbar = false;      // 录制期间自动隐藏任务栏
    bool typingAutoZoom = false;   // 打字自动缩放（默认关闭）
    bool voiceEnhance = true;      // 麦克风人声降噪增强（默认开启）
    bool studioMode = true;        // true = 录后进入演播室精修；false = 极简原样直出（跳过演播室与运镜）
    int savedZoomEffectMode = 1;   // 单次会话切关再切开演播室时无损恢复自动运镜档位（绝不写回全局配置）
    bool requestOpenMoreSettings = false;
    bool requestReselectRegion = false;
    HWND targetWindowHwnd = nullptr;        // 检测/锁定的顶层窗口 HWND（非空时可一键开启 WGC 独立窗口防遮挡录制）
    std::wstring targetWindowTitle;         // 锁定窗口标题摘要
    bool lockTargetWindow = false;          // true = WGC 独立窗口硬件录制；false = 普通区域录制
    bool captureTargetAppAudioOnly = true;  // 窗口录制且开启系统声音时，通过 WASAPI Process Loopback 仅录制目标窗口声音

    /// 按全局默认设置初始化本次会话的演播室开关与运镜档位（只读配置，绝不写回全局默认配置）
    void initStudioSessionFromDefaults(bool defaultStudioMode, bool defaultAutoZoom, int defaultZoomMode) noexcept {
        const int clampedZoom = std::clamp(defaultZoomMode, 0, 2);
        savedZoomEffectMode = defaultAutoZoom ? (clampedZoom == 0 ? 1 : clampedZoom) : 0;
        studioMode = defaultStudioMode;
        zoomEffectMode = studioMode ? savedZoomEffectMode : 0;
    }

    /// 切换本次录制会话的「进入演播室」覆盖开关（仅修改本结构体，绝不污染全局默认配置）
    bool toggleSessionStudioMode() noexcept {
        if (format == RecordFormat::GIF) {
            return studioMode;
        }
        if (studioMode) {
            if (zoomEffectMode != 0) {
                savedZoomEffectMode = zoomEffectMode;
            }
            studioMode = false;
            zoomEffectMode = 0;
        } else {
            studioMode = true;
            zoomEffectMode = savedZoomEffectMode;
        }
        return studioMode;
    }
};

/// 校验待复制到剪贴板的录屏文件：必须存在、为常规文件且大小 > 0 字节
[[nodiscard]] inline bool isValidNonEmptyRecordingFile(const std::wstring& filePath) noexcept {
    if (filePath.empty()) return false;
    std::error_code ec;
    const std::filesystem::path fsPath(filePath);
    if (!std::filesystem::exists(fsPath, ec) || ec) return false;
    if (!std::filesystem::is_regular_file(fsPath, ec) || ec) return false;
    const auto sz = std::filesystem::file_size(fsPath, ec);
    return !ec && sz > 0;
}

/// 构造标准 Windows CF_HDROP (DROPFILES, fWide=TRUE, 双 NULL 终止 UTF-16) 字节载荷
[[nodiscard]] inline std::vector<std::uint8_t> buildDropFilesClipboardPayload(const std::wstring& filePath) {
    if (filePath.empty()) return {};
    const std::size_t charCount = filePath.size() + 2; // path + '\0' + '\0'
    const std::size_t totalBytes = sizeof(DROPFILES) + charCount * sizeof(wchar_t);
    std::vector<std::uint8_t> payload(totalBytes, 0);
    DROPFILES drop{};
    drop.pFiles = static_cast<DWORD>(sizeof(DROPFILES));
    drop.fWide = TRUE;
    std::memcpy(payload.data(), &drop, sizeof(DROPFILES));
    std::memcpy(payload.data() + sizeof(DROPFILES), filePath.c_str(), filePath.size() * sizeof(wchar_t));
    return payload;
}

/// 将已落盘且非空的录屏视频/动图文件以标准 CF_HDROP 安全写入剪贴板（严格经 ScopedClipboardSession 加锁）
[[nodiscard]] inline bool copyRecordingFileToClipboard(const std::wstring& filePath, HWND owner = nullptr) {
    if (!isValidNonEmptyRecordingFile(filePath)) return false;

    const std::filesystem::path fsPath(filePath);
    if (_wcsicmp(fsPath.extension().c_str(), L".gif") == 0) {
        if (tools3000::core::WinUtils::copyGifToClipboard(filePath, owner)) {
            return true;
        }
    }

    const auto payload = buildDropFilesClipboardPayload(filePath);
    if (payload.empty()) return false;

    HGLOBAL hGlobal = GlobalAlloc(GHND | GMEM_SHARE, payload.size());
    if (!hGlobal) return false;
    void* locked = GlobalLock(hGlobal);
    if (!locked) {
        GlobalFree(hGlobal);
        return false;
    }
    std::memcpy(locked, payload.data(), payload.size());
    GlobalUnlock(hGlobal);

    HWND temporaryOwner = nullptr;
    if (!owner || !IsWindow(owner)) {
        temporaryOwner = CreateWindowExW(
            0, L"STATIC", L"Tools3000 Recording Clipboard Owner", 0,
            0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
        owner = temporaryOwner;
    }
    if (!owner) {
        GlobalFree(hGlobal);
        return false;
    }
    struct TempOwnerGuard {
        HWND hwnd = nullptr;
        ~TempOwnerGuard() { if (hwnd) DestroyWindow(hwnd); }
    } tempOwnerGuard{temporaryOwner};

    tools3000::core::ScopedClipboardSession clipSession;
    if (!clipSession.open(owner, 10, 15)) {
        GlobalFree(hGlobal);
        return false;
    }
    if (!EmptyClipboard() || !SetClipboardData(CF_HDROP, hGlobal)) {
        GlobalFree(hGlobal);
        return false;
    }
    return true;
}

/// 按 /recording/copyToClipboard 设置决定是否自动复制最终录屏视频文件到剪贴板
[[nodiscard]] inline bool maybeAutoCopyRecordingFileToClipboard(
    const std::string& filePathUtf8, HWND owner = nullptr) {
    if (filePathUtf8.empty()) return false;
    if (!tools3000::core::ConfigManager::instance().get<bool>("/recording/copyToClipboard", false)) {
        return false;
    }
    const std::wstring widePath = tools3000::core::WinUtils::utf8ToWstring(filePathUtf8);
    const bool copied = copyRecordingFileToClipboard(widePath, owner);
    if (copied) {
        LOG_INFO("Recording file auto-copied to clipboard (CF_HDROP): {}", filePathUtf8);
    } else {
        LOG_WARN("Failed to auto-copy recording file to clipboard: {}", filePathUtf8);
    }
    return copied;
}

/// 统一生成录屏完成 Toast 文案（区分直接保存 / 演播室导出 / 异常保护停录与自动复制剪贴板状态）
[[nodiscard]] inline std::wstring formatRecordingSavedToast(
    bool isZh, bool studioExported, bool copiedToClipboard, std::string_view stopReason = {}) {
    if (stopReason == "gif_wechat_limit") {
        return copiedToClipboard
            ? tools3000::core::trWCstrFor(isZh, L"GIF 已达 20MB 上限并已复制到剪贴板", L"GIF reached 20 MB limit, saved and copied to clipboard")
            : tools3000::core::trWCstrFor(isZh, L"GIF 已达 20MB 上限并自动保存", L"GIF reached 20 MB limit and saved");
    }
    if (stopReason == "low_disk_space" || stopReason == "disk_space_query_failed") {
        return copiedToClipboard
            ? tools3000::core::trWCstrFor(isZh, L"磁盘空间不足，已保存并复制到剪贴板", L"Low disk space; recording saved and copied to clipboard")
            : tools3000::core::trWCstrFor(isZh, L"磁盘空间不足，已保存当前录屏", L"Low disk space, recording saved");
    }
    if (!stopReason.empty()) {
        return copiedToClipboard
            ? tools3000::core::trWCstrFor(isZh, L"录屏已停止保存并复制到剪贴板", L"Recording stopped, saved and copied to clipboard")
            : tools3000::core::trWCstrFor(isZh, L"录屏已停止并保存", L"Recording stopped and saved");
    }
    if (studioExported) {
        return copiedToClipboard
            ? tools3000::core::trWCstrFor(isZh, L"演播室成片已导出并复制到剪贴板", L"Studio export saved and copied to clipboard")
            : tools3000::core::trWCstrFor(isZh, L"演播室成片已导出并保存", L"Studio export completed and saved");
    }
    return copiedToClipboard
        ? tools3000::core::trWCstrFor(isZh, L"录屏已保存并复制到剪贴板", L"Recording saved and copied to clipboard")
        : tools3000::core::trWCstrFor(isZh, L"录屏已保存", L"Recording saved");
}

using SelectionCallback = std::function<void(
    const CaptureRegion& region, const cv::Mat& markedImage, const CaptureCompletion& completion)>;
using RecordSelectionCallback = std::function<void(const CaptureRegion& region, const RecordSetupOptions& options)>;

class CaptureState {
public:
    std::atomic<OverlayState> state{OverlayState::Idle};
    OverlayMode mode = OverlayMode::Screenshot;
    CaptureOptions options;
    MarkupColor selectionBorderColor = MarkupColor::White();
    D2D1_COLOR_F selectionColorWithOpacity(float opacity) const noexcept {
        const auto& color = selectionBorderColor;
        return {color.r / 255.0f, color.g / 255.0f, color.b / 255.0f, opacity};
    }
    D2D1_COLOR_F selectionHandleRingColor(D2D1_COLOR_F fallback) const noexcept {
        return selectionBorderColor == MarkupColor::White() ? fallback : selectionColorWithOpacity(fallback.a);
    }
    CaptureCollage collage;

    POINT dragStart{};
    POINT dragEnd{};
    POINT currentCursor{};
    bool dragging = false;
    bool dragSpacePanActive = false;
    bool altHeldAtDragStart = false;
    RECT detectedWindow{};
    std::vector<RECT> detectedWindowHierarchy;
    std::vector<std::wstring> detectedWindowHierarchyDescriptions;
    std::vector<float> detectedWindowHierarchyRadii;
    std::vector<DetectedElementCandidate> detectedWindowCandidates;
    int detectedWindowHierarchyIndex = 0;
    bool detectedWindowHierarchyUserLocked = false;
    POINT detectedWindowHierarchyLockAnchorScreenPt{INT_MIN, INT_MIN};
    CaptureFirstRunGuideState firstRunGuide{};
    POINT lastMousePos{};

    // 智能选区物理阻尼弹簧微动效 (Spring Damping Lerp) 与微晶提示
    D2D1_RECT_F animDetectedWindowRect{};
    D2D1_RECT_F targetDetectedWindowRect{};
    D2D1_RECT_F animVelocity{};
    bool isHierarchyAnimating = false;
    bool hierarchyAnimFastExpansion = false;
    DWORD hierarchyBadgeFadeOutUntil = 0;
    std::wstring hierarchyBadgeText;

    cv::Mat frozenScreen;

    // 贴图非模态二次标注态（透明分层窗，0 暗幕、不冻结桌面、透明区穿透交互，100% 复用 F1 工具栏与样式引擎）
    bool modelessPinEdit = false;
    POINT pinEditOrigin{0, 0};
    cv::Mat pinEditBaseImage;
    bool pinEditBaseHasAlpha = false;
    bool pinEditBaseAlphaValid = false;
    const uint8_t* pinEditBaseAlphaDataPtr = nullptr;
    int pinEditBaseAlphaRows = 0;
    int pinEditBaseAlphaCols = 0;
    int pinEditBaseAlphaChannels = 0;
    bool isDraggingModelessPin = false;
    POINT modelessPinDragLast{0, 0};

    void invalidatePinEditBaseAlphaCache() noexcept {
        pinEditBaseHasAlpha = false;
        pinEditBaseAlphaValid = false;
        pinEditBaseAlphaDataPtr = nullptr;
        pinEditBaseAlphaRows = 0;
        pinEditBaseAlphaCols = 0;
        pinEditBaseAlphaChannels = 0;
    }

    void refreshPinEditBaseAlphaCache() noexcept {
        if (pinEditBaseImage.empty()) {
            invalidatePinEditBaseAlphaCache();
            return;
        }
        bool hasAlpha = false;
        if (pinEditBaseImage.channels() == 4) {
            for (int y = 0; y < pinEditBaseImage.rows && !hasAlpha; ++y) {
                const auto* row = pinEditBaseImage.ptr<cv::Vec4b>(y);
                for (int x = 0; x < pinEditBaseImage.cols; ++x) {
                    if (row[x][3] < 255) {
                        hasAlpha = true;
                        break;
                    }
                }
            }
        }
        pinEditBaseHasAlpha = hasAlpha;
        pinEditBaseAlphaValid = true;
        pinEditBaseAlphaDataPtr = pinEditBaseImage.data;
        pinEditBaseAlphaRows = pinEditBaseImage.rows;
        pinEditBaseAlphaCols = pinEditBaseImage.cols;
        pinEditBaseAlphaChannels = pinEditBaseImage.channels();
    }

    void setPinEditBaseImage(const cv::Mat& img) {
        pinEditBaseImage = img.empty() ? cv::Mat{} : img.clone();
        refreshPinEditBaseAlphaCache();
    }

    void clearPinEditBaseImage() noexcept {
        pinEditBaseImage.release();
        invalidatePinEditBaseAlphaCache();
    }

    bool isModelessPinEditMode() const noexcept { return modelessPinEdit; }
    const cv::Mat& activeBaseImage() const noexcept {
        return (modelessPinEdit && !pinEditBaseImage.empty()) ? pinEditBaseImage : frozenScreen;
    }
    POINT activeBaseOrigin() const noexcept {
        return modelessPinEdit ? pinEditOrigin : POINT{0, 0};
    }
    bool hasActiveBaseImage() const noexcept {
        return !activeBaseImage().empty();
    }

    MarkupEngine markup;
    MarkupTool currentTool = MarkupTool::Rectangle;
    MarkupTool lastPenSlotTool = MarkupTool::Pen; // 画笔/荧光笔复合槽上次激活子工具 (Pen | Highlight)
    bool isMarkupToolActive = false;
    MarkupColor currentColor = MarkupColor::Red();
    MarkupColor customColor{139, 92, 246, 255}; // 默认典雅紫罗兰 #8B5CF6
    bool hasCustomColor = false;
    LineStyle currentLineStyle = LineStyle::Solid;
    int currentStrokeWidth = 4;
    bool currentFillMode = false;
    float currentElementCornerRadius = 0.0f;
    ArrowStyle currentArrowStyle = ArrowStyle::Tech; // 默认燕尾箭头 (Stealth Arrow)
    int currentMosaicType = 0; // 0: 像素马赛克, 1: 高斯模糊
    bool effectFreehandMode = false; // 马赛克 / 高斯模糊 / 智能消除共用自由涂抹形态开关
    int effectBrushWidth = 24;       // 自由涂抹态笔刷粗细 (8..64px)
    int eraserRadius = 18;           // 画笔局部橡皮擦半径 (8..60px)
    bool isErasingStroke = false;    // 是否正按住左键执行橡皮擦局部擦除
    MarkupEngine::MarkupSnapshot eraserStartSnapshot{};
    bool hasEraserSnapshot = false;
    bool eraserMutated = false;
    cv::Point2f lastEraserMarkupPt{0.0f, 0.0f};
    bool hasLastEraserPt = false;
    TextMarkupMode currentTextMarkupMode = TextMarkupMode::Highlight; // 默认智能文字荧光笔

    // 截图来源前台窗口元数据（冻屏前自动采集，供模板命名与历史记录使用）
    std::string sourceApp;
    std::string sourceWindowTitle;

    // 选区内智能文字批注 OCR 异步缓存与流式划选预览状态
    struct SelectionOcrBlock {
        std::string text;
        cv::Rect origBox;
        std::vector<cv::Rect> charBoxes;
        int layoutRegionId = 0;
        int alignedRowId = -1;
    };
    std::vector<SelectionOcrBlock> selectionOcrBlocks;
    cv::Rect selectionOcrCachedRect{0, 0, 0, 0};
    uint64_t selectionOcrRequestSeq = 0;
    bool selectionOcrReady = false;
    bool selectionOcrInFlight = false;
    bool isTextMarkupStreaming = false;
    int textMarkupAnchorBlock = -1;
    size_t textMarkupAnchorChar = 0;
    std::vector<cv::Rect> liveTextMarkupPreviewSpans;
    bool currentTextOutline = true; // 文字是否描边 (初始默认高反差预设：白字黑描边 + 柔和投影，用户可随时修改)
    MarkupColor currentTextOutlineColor{15, 23, 42, 255}; // 文字描边颜色: 默认深邃曜石黑 #0F172A，支持 Auto / 自定义
    int currentOutlineWidth = 2; // 文字描边线粗细 (0~12px，默认 2px)
    bool isEditingOutlineColor = false; // true: 调色板靶向修改几何边框色/箭头描边色; false: 修改主色/填充色
    // 几何图形平等双通道（边框 + 填充独立共存，唯一 currentStrokeWidth 管边框粗细，绝无双线宽打架与色槽劫持）
    bool currentShapeBorderEnabled = true;                                    // 矩形/椭圆边框开关（默认开）
    MarkupColor currentShapeFillColor = MarkupColor{254, 243, 199, 255};      // 矩形/椭圆独立填充底色（默认暖米黄，开填充立刻与边框分层）
    int currentShapeColorChannel = 0;                                         // 0=编辑边框色, 1=编辑填充色
    int currentShapeBorderWidth = 4;                                          // 兼容镜像：始终与边框唯一线宽同步
    MarkupColor currentShapeBorderColor = MarkupColor::Auto();                // 兼容镜像：Auto 表示使用当前线条形状族主色
    // 箭头独立投影与描边配置（默认双关闭，收进「外观 ▾」微面板，零意外黑边与阴影）
    bool currentArrowShadow = false; // 箭头柔和投影开关 (初始默认关闭)
    int currentArrowOutlineWidth = 0; // 箭头外描边粗细 (0~12px, 初始默认 0=关闭)
    MarkupColor currentArrowOutlineColor = MarkupColor::White(); // 箭头独立描边色
    // 5 大工具族参数隔离槽（线条形状 / 荧光笔 / 隐私消除笔刷 / 文字 / 放大镜 互不串台）
    struct ToolFamilyProfile {
        MarkupColor color = MarkupColor::Red();
        int strokeWidth = 4;
    };
    ToolFamilyProfile familyShapeLine{MarkupColor::Red(), 4};
    ToolFamilyProfile familyHighlight{MarkupColor{250, 204, 21, 255}, 3};
    ToolFamilyProfile familyPrivacyBrush{MarkupColor::Red(), 16};
    ToolFamilyProfile familyText{MarkupColor::White(), static_cast<int>(kDefaultTextLogicalFontSize)};
    ToolFamilyProfile familyMagnifier{MarkupColor::White(), 3};
    // 图形工具独立填充风格记忆槽（矩形 / 椭圆 / 序号各自独立，不跨工具继承串台 #551）
    struct ToolFillStyleProfile {
        bool fillMode = false;
        bool shapeBorderEnabled = true;
        MarkupColor shapeFillColor{254, 243, 199, 255};
    };
    ToolFillStyleProfile rectangleFillStyle{false, true, MarkupColor{254, 243, 199, 255}};
    ToolFillStyleProfile ellipseFillStyle{false, true, MarkupColor{254, 243, 199, 255}};
    ToolFillStyleProfile numberFillStyle{true, true, MarkupColor{254, 243, 199, 255}};
    // 文字四通道高定样式与曲线文字状态（完全独立，不与矩形/椭圆边框串味）
    std::string currentTextFontFamily;                             // UTF-8 字体名，空串为默认思源/微软雅黑回退栈
    bool currentTextBold = true;                                   // 粗体
    bool currentTextItalic = false;                                // 斜体
    bool currentTextUnderline = false;                             // 下划线
    TextAlign currentTextAlign = TextAlign::Left;                  // 多行水平对齐
    bool currentTextBoxBorder = false;                             // 文字外框开关
    MarkupColor currentTextBoxBorderColor = MarkupColor::Red();    // 文字外框颜色
    float currentTextBoxBorderWidth = 2.0f;                        // 文字外框线宽 (1.0f ~ 8.0f)
    LineStyle currentTextBoxBorderStyle = LineStyle::Solid;        // 文字外框线型
    float currentTextBoxCornerRadius = 6.0f;                       // 文字外框圆角半径 (0/4/8/12)
    bool currentTextBoxFill = false;                               // 文字自定义背景底色开关
    MarkupColor currentTextBoxFillColor = MarkupColor::White();    // 文字背景填充底色
    bool currentTextShadow = true;                                 // 文字柔和微投影开关（随高反差初始预设开启）
    TextColorTarget currentTextColorTarget = TextColorTarget::Text;// 当前右侧调色板作用的文字通道
    bool currentCurvedTextMode = false;                            // false=普通文本框, true=曲线文字
    bool currentCurvedTextShowPath = true;                         // 曲线文字显示/隐藏底线
    bool currentCurvedTextShowEndDots = true;                      // 曲线文字两端圆点开关
    LineStyle currentCurvedTextPathStyle = LineStyle::DashDot;     // 曲线文字底线线型
    bool textFontMenuExpanded = false;                             // 字体下拉是否已展开「更多系统字体」
    int dropdownScrollOffset = 0;                                  // 长下拉列表（如系统字体表）滚轮滚动偏移项数
    bool currentSmoothCurve = false; // 折线/平滑样条曲线开关
    bool currentLineArrowEnabled = false; // 二级栏「箭头」复选框开关
    LineCapStyle currentStartCap = LineCapStyle::None; // 起点端点样式
    LineCapStyle currentEndCap = LineCapStyle::StealthArrow; // 终点端点默认燕尾箭头

    bool markupBaseReady = false;
    cv::Rect markupBaseRect{0, 0, 0, 0};
    bool isMarking = false;
    bool isDrawingMultiPointLine = false;
    std::vector<POINT> multiPointDocVertices;
    POINT markupStart{};
    POINT markupEnd{};
    std::vector<cv::Point> penPoints;

    /// 双击第一击防幽灵微点守卫状态（识别并原子清零被 WM_LBUTTONDBLCLK 接管的零/微位移落笔副作用）
    struct FirstClickMarkupArtifact {
        bool active = false;
        bool createdMultiPointDraft = false; // 第一击触发了直线工具单点多点草稿（1 个顶点）
        bool erasedContent = false;          // 第一击橡皮擦确实擦除了图元（连点擦除不误退）
        uint32_t committedElementId = 0;     // 第一击在零/微位移下意外提交的幽灵微图元 ID
        POINT screenPt{0, 0};                // 第一击释放点屏幕坐标
        DWORD timestampMs = 0;               // 第一击释放时间戳 (GetTickCount)
        MarkupTool tool = MarkupTool::Rectangle;

        void reset() noexcept {
            active = false;
            createdMultiPointDraft = false;
            erasedContent = false;
            committedElementId = 0;
            screenPt = {0, 0};
            timestampMs = 0;
        }
    };
    FirstClickMarkupArtifact firstClickMarkupArtifact{};
    size_t toolbarOverflowCount = 0;
    uint64_t toolbarConfigVersion = 0;
    std::vector<ToolbarButton> toolbarButtons;
    std::vector<ToolbarButton> secondaryToolbarButtons;
    std::vector<ToolbarButton> selectionSideButtons;
    SubmenuType openSubmenu = SubmenuType::None;
    D2D1_RECT_F openSubmenuRect{};
    std::vector<ToolbarButton> submenuButtons;
    CaptureToolbarPressState pressedToolbarButton{};
    DWORD lastTerminalToolbarTriggerTick = 0;
    ToolbarCommand lastTerminalToolbarCommand = ToolbarCommand::Confirm;
    SliderPopupState sliderPopup{};
    D2D1_RECT_F primaryToolbarRect{};
    D2D1_RECT_F secondaryToolbarRect{};
    D2D1_RECT_F selectionSideRect{};
    RecordModeDockState recordModeDock{};
    bool selectionSideIsHorizontal = false;
    D2D1_RECT_F toolbarLayoutSelection{};
    D2D1_SIZE_F toolbarLayoutSurface{};
    D2D1_RECT_F toolbarLayoutViewport{};
    float toolbarLayoutScale = 0.0f;
    OverlayMode toolbarLayoutMode = OverlayMode::Screenshot;
    bool toolbarLayoutChinese = true;
    bool toolbarLayoutLongImage = false;
    bool toolbarLayoutValid = false;
    // 多屏物理显示器在当前覆盖层画布坐标系 ([0..vw, 0..vh]) 下的可见矩形拓扑快照（空表示单屏/全画布）
    std::vector<D2D1_RECT_F> monitorCanvasRects;
    // Effective DPI plus global automatic/manual scale, sampled alongside the canvas bounds.
    std::vector<float> monitorUiScales;
    // 覆盖层逻辑画布在系统虚拟桌面上的原点与总尺寸（Per-Monitor 多窗口模式单一事实源）
    POINT logicalCanvasOrigin{0, 0};
    SIZE logicalCanvasSize{0, 0};
    bool hasLogicalCanvasBounds = false;

    POINT resolveLogicalOrigin(HWND fallbackHwnd = nullptr) const noexcept {
        if (hasLogicalCanvasBounds) {
            return logicalCanvasOrigin;
        }
        RECT winRc{};
        if (fallbackHwnd && IsWindow(fallbackHwnd) && GetWindowRect(fallbackHwnd, &winRc)) {
            return POINT{winRc.left, winRc.top};
        }
        return POINT{GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN)};
    }

    POINT logicalToScreenPoint(POINT logicalPt, HWND fallbackHwnd = nullptr) const noexcept {
        const POINT org = resolveLogicalOrigin(fallbackHwnd);
        return POINT{logicalPt.x + org.x, logicalPt.y + org.y};
    }

    POINT screenToLogicalPoint(POINT screenPt, HWND fallbackHwnd = nullptr) const noexcept {
        const POINT org = resolveLogicalOrigin(fallbackHwnd);
        return POINT{screenPt.x - org.x, screenPt.y - org.y};
    }
    // 仅供无头自动化回归测试注入快捷键提示卡在画布坐标系中的位置（生产态恒为 false）
    bool hasOverrideShortcutHintBounds = false;
    D2D1_RECT_F overrideShortcutHintBounds{};
    MarkupElement* activeElement = nullptr;
    HitArea dragHandle = HitArea::None;
    bool isManipulating = false;
    MarkupEngine::MarkupSnapshot manipulateStartSnapshot{};
    bool hasManipulateSnapshot = false;
    MarkupElement manipulateStartElement{};
    D2D1_POINT_2F manipulateStartDocPt{0.0f, 0.0f};
    bool hasManipulateStartElement = false;
    // 标注元素交互旋转状态（支持主轴/15°步进/图面主导斜线自动对齐磁吸）
    cv::Point2f rotateCenterMarkupPt{0.0f, 0.0f};
    float rotateStartPointerDeg = 0.0f;
    float rotateStartElementDeg = 0.0f;
    std::vector<float> rotateImageSnapAngles;
    MarkupEngine::MarkupSnapshot sliderStartSnapshot{};
    bool hasSliderSnapshot = false;
    uint32_t lastCoalescedUndoElemId = 0;
    DWORD lastCoalescedUndoTick = 0;
    bool isSelectingText = false;      // 正在编辑态文本框内按住左键拖拽划词选中文字
    float textPreferredCaretX = -1.0f; // 多行文本上下移动光标时保持的期望水平像素 X 坐标
    POINT textManipulateStart{};       // 文本标注按下起点（用于区分拖拽平移文本框 vs 单击进入字符级编辑）
    DWORD textEditEnteredTick = 0;     // 单击进入文本编辑态的时间戳（用于合并紧随其后的双击第二击，保持光标停在点击字缝）

    bool isAdjustingSelection = false;
    HitArea selAdjustHandle = HitArea::None;
    POINT selAdjustLast{};
    RECT selAdjustStartRect{0, 0, 0, 0};
    D2D1_POINT_2F selAdjustStartDocPt{0.0f, 0.0f};
    bool hasSelAdjustStart = false;

    bool isAdjustingCornerRadius = false;
    float cornerDragStartRadius = 0.0f;
    POINT cornerDragStartPos{};
    int cornerDragIndex = 0; // 0=LT, 1=RT, 2=RB, 3=LB

    int dynamicMagnifierRadius = 64;
    float dynamicMagnifierScale = 2.0f;
    bool magnifierCalloutMode = true; // 默认启用引出式旁路详图放大，避免遮挡原位周围上下文
    MagnifierCalloutStyle currentMagnifierCalloutStyle = MagnifierCalloutStyle::DashedDirect;
    bool magnifierShowBadge = true;
    NumberBadgeShape currentMagnifierShape = NumberBadgeShape::Circle;
    MarkupColor currentMagnifierColor = MarkupColor::White();

    DWORD loupeToastUntil = 0;
    std::wstring loupeToastMessage;
    bool isFadingOut = false;
    float dpiScale = 1.0f;
    ColorFormatType colorFormat = ColorFormatType::HEX;
    bool colorFormatHex = true;
    bool shiftTapCandidate = false; // 纯单按释放 Shift (Tap-Only) 切换颜色格式状态位
    bool showTimestamp = false;
    DWORD overlayShowTick = 0;      // 覆盖层激活起始毫秒计时戳（与 showTimestamp 布尔开关物理分离）
    float cornerRadius = 0.0f; // 选区圆角半径 (0, 8, 12, 16, 24)
    float detectedWindowCornerRadius = 10.0f; // 现代 Windows 11 窗口圆角高亮半径
    DWORD fadeOutStart = 0;

    // 截图美化外壳导出配置 (CleanShot X / PixPin 风格)
    BeautyShellOptions beautyShell;

    // 选区固定比例预设 (自由/16:9/4:3/1:1/黄金比例)
    AspectRatioPreset aspectRatio = AspectRatioPreset::Free;
    RECT savedSelectionBeforeInvert{0, 0, 0, 0};
    bool hasSavedSelectionBeforeInvert = false;

    // 序号标号形状、编号制式、隐藏编号（仅显示纯色圆点）开关与精细缩放系数
    NumberBadgeShape currentNumberShape = NumberBadgeShape::Circle;
    NumberFormat currentNumberFormat = NumberFormat::Arabic;
    bool currentNumberHideLabel = false;
    float currentNumberSizeScale = 0.0f;

    // 聚光灯 (Spotlight) 多区域联合弱化属性
    bool currentSpotlightEllipse = false;
    float currentSpotlightDimAlpha = 0.55f;
    bool currentSpotlightBorder = false;

    // 主工具栏左侧 2x3 灰色 6 点自由拖拽手柄状态
    D2D1_RECT_F toolbarGripRect{};
    bool isToolbarGripHovered = false;
    bool hasCustomToolbarPos = false;
    D2D1_POINT_2F customToolbarOrigin{};
    bool isDraggingToolbar = false;
    D2D1_POINT_2F toolbarDragOffset{};
    bool toolbarLayoutCustomPos = false;
    D2D1_POINT_2F toolbarLayoutCustomOrigin{};
    // 同选区主工具栏稳态锚定缓存（防止开关/切换二级工具栏、复选框或外部浮窗微移时主栏上下/左右乱跳）
    bool hasLockedToolbarAnchor = false;
    D2D1_RECT_F lockedToolbarSelection{};
    D2D1_SIZE_F lockedToolbarSurface{};
    D2D1_RECT_F lockedToolbarViewport{};
    float lockedToolbarScale = 0.0f;
    OverlayMode lockedToolbarMode = OverlayMode::Screenshot;
    bool lockedToolbarLongImage = false;
    bool lockedToolbarShowHints = false;
    D2D1_POINT_2F lockedPrimaryOrigin{};
    bool lockedSecondaryGrowUp = false;

    enum class SizeUnit { Pixel = 0, DeviceIndependentPixel = 1 };
    SizeUnit sizeUnit = SizeUnit::Pixel;
    bool showPositionInHud = true;
    bool showUnitInHud = true;
    bool doubleClickCopyWhileMarking = true; // 标注拖拽型工具激活态下双击空白区直接复制截图（默认开启）
    bool isSizeHudHovered = false;
    bool isSizeHudAspectHovered = false;
    bool isSizeMenuOpen = false;
    D2D1_RECT_F sizeHudRect{};
    D2D1_RECT_F sizeHudAspectBadgeRect{};
    D2D1_RECT_F sizeMenuRect{};

    /// 选区比例预设气泡弹窗状态（由尺寸胶囊比例徽章、主工具栏与侧边栏共享）(#478)
    struct AspectRatioPopupState {
        bool visible = false;
        D2D1_RECT_F anchorRect{};
        D2D1_RECT_F panelRect{};
        D2D1_RECT_F swapButtonRect{};
        std::array<D2D1_RECT_F, static_cast<size_t>(AspectRatioPreset::COUNT)> itemRects{};
        int hoveredPreset = -1;
        bool hoveredSwap = false;
        float scale = 1.0f;

        void reset() noexcept {
            visible = false;
            anchorRect = {};
            panelRect = {};
            swapButtonRect = {};
            itemRects = {};
            hoveredPreset = -1;
            hoveredSwap = false;
        }
    };
    AspectRatioPopupState aspectRatioPopup{};
    D2D1_RECT_F loupeHudRect{};
    D2D1_RECT_F hierarchyBadgeRect{};
    D2D1_RECT_F lastTooltipRect{};
    int lastSizeHudEdge = -1; ///< 用于 HUD 自动躲避防抖动迟滞跟踪的上一次布局边缘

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
    SizeInlineEditState sizeInlineEdit{};

    // 多态微晶下拉菜单状态
    DropdownMenuState dropdownMenu{};

    // 方案二：独立属性色卡微面板状态（边框 / 填充 / 字色 / 描边 / 外框 / 背景）
    StylePopoverState stylePopover{};

    /// 多项二级菜单悬停自动展开与安全走廊自动收起控制器状态
    HoverMenuControllerState hoverMenu{};

    /// 截图工具栏「现场就地自定义」浮卡与栏内 Alt+拖拽排序状态
    ToolbarCustomizerState toolbarCustomizer{};

    /// 统一遍历当前所有已展开且矩形有效的交互阻挡型悬浮弹出层（Single Source of Truth）：
    /// 供 isPointBlockedByCapturePopup、DXGI Present1 局部脏区与分层透明窗脏区共同消费，
    /// 从架构上彻底杜绝以后新增弹层遗漏进脏区或点击穿透拦截。
    template <typename Fn>
    void forEachActivePopupRect(Fn&& fn) const {
        auto emit = [&](const D2D1_RECT_F& rc) {
            if (rc.right > rc.left + 0.1f && rc.bottom > rc.top + 0.1f) {
                fn(rc);
            }
        };
        if (toolbarCustomizer.visible) {
            emit(toolbarCustomizer.panelRect);
        }
        if (stylePopover.type != StylePopoverType::None) {
            emit(stylePopover.popupRect);
        }
        if (dropdownMenu.type != DropdownType::None) {
            emit(dropdownMenu.menuRect);
            emit(dropdownMenu.childMenuRect);
        }
        if (sliderPopup.type != SliderPopupType::None) {
            emit(sliderPopup.popupRect);
        }
        if (openSubmenu != SubmenuType::None) {
            emit(openSubmenuRect);
        }
        if (isSizeMenuOpen) {
            emit(sizeMenuRect);
        }
        if (aspectRatioPopup.visible) {
            emit(aspectRatioPopup.panelRect);
        }
        if (qrResultPopup.visible) {
            emit(qrResultPopup.panelRect);
        }
    }

    /// 统一遍历当前所有已展开或可见的悬浮弹出层与辅助浮动浮层（含拖拽浮影卡、引导胶囊、
    /// 历史回溯控制条、录屏底座、二维码胶囊、层级提示与悬停 Tooltip 气泡）
    template <typename Fn>
    void forEachActiveOverlayRect(Fn&& fn) const {
        forEachActivePopupRect(fn);
        auto emit = [&](const D2D1_RECT_F& rc) {
            if (rc.right > rc.left + 0.1f && rc.bottom > rc.top + 0.1f) {
                fn(rc);
            }
        };
        const float czScale = (toolbarCustomizer.scale > 0.1f)
            ? toolbarCustomizer.scale
            : ((dpiScale > 0.0f) ? dpiScale : 1.0f);
        if (toolbarCustomizer.visible &&
            toolbarCustomizer.dragging &&
            !toolbarCustomizer.dragToolId.empty()) {
            const float halfW = 68.0f * czScale;
            const float halfH = 13.0f * czScale;
            emit(D2D1::RectF(
                toolbarCustomizer.dragCurrentPt.x - halfW,
                toolbarCustomizer.dragCurrentPt.y - halfH,
                toolbarCustomizer.dragCurrentPt.x + halfW,
                toolbarCustomizer.dragCurrentPt.y + halfH));
        }
        if (toolbarCustomizer.inlineDragActive &&
            toolbarCustomizer.inlineDragMoved &&
            toolbarCustomizer.inlineDragWillHide) {
            const float s = (toolbarLayoutScale > 0.1f)
                ? toolbarLayoutScale
                : ((dpiScale > 0.0f) ? dpiScale : 1.0f);
            const float halfW = 46.0f * s;
            const float badgeH = 26.0f * s;
            emit(D2D1::RectF(
                toolbarCustomizer.inlineDragCurrentPt.x - halfW,
                toolbarCustomizer.inlineDragCurrentPt.y - badgeH - 10.0f * s,
                toolbarCustomizer.inlineDragCurrentPt.x + halfW,
                toolbarCustomizer.inlineDragCurrentPt.y - 10.0f * s));
        }
        emit(firstRunGuide.panelRect);
        if (historyMode) {
            emit(historyRecall.panelRect);
        }
        emit(recordModeDock.dockRect);
        if (!detectedQrText.empty() && !qrResultPopup.visible) {
            emit(qrChipRect);
        }
        emit(hierarchyBadgeRect);
        emit(lastTooltipRect);
    }

    /// 判断点是否被任意展开的悬浮弹出层遮挡（避免底层工具栏误收穿透点击）
    [[nodiscard]] bool isPointBlockedByCapturePopup(POINT pt) const noexcept {
        bool blocked = false;
        const float px = static_cast<float>(pt.x);
        const float py = static_cast<float>(pt.y);
        forEachActivePopupRect([&](const D2D1_RECT_F& rc) noexcept {
            if (!blocked && px >= rc.left && px <= rc.right && py >= rc.top && py <= rc.bottom) {
                blocked = true;
            }
        });
        return blocked;
    }

    /// 获取当前生效的有效圆角半径（美化外壳模式下返回外壳圆角，否则返回选区圆角）
    float effectiveCornerRadius() const {
        return beautyShell.enabled ? beautyShell.cornerRadius : cornerRadius;
    }

    /// 解析当前画布坐标系下标注图元内角圆角手柄的 UI 缩放倍率（渲染与命中唯一事实源）
    float resolveMarkupHandleScale() const noexcept {
        const float uiScale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
        return isLongImageMode() ? (uiScale / (std::max)(0.15f, longCanvas.zoom)) : uiScale;
    }

    // 智能二维码探测与快速动作胶囊（支持多码切换 + 一键复制 + 安全直达 URL）
    std::string detectedQrText;
    std::vector<std::string> detectedQrItems;
    size_t activeQrIndex = 0;
    bool detectedQrIsUrl = false;
    D2D1_RECT_F qrChipRect{};
    D2D1_RECT_F qrChipCopyRect{};
    D2D1_RECT_F qrChipOpenRect{};
    D2D1_RECT_F qrChipCycleRect{};
    bool isQrChipHovered = false;
    bool isQrOpenHovered = false;
    bool isQrCycleHovered = false;
    cv::Rect selectionQrCachedRect{};
    uint64_t selectionQrRequestSeq = 0;

    // 主动识别二维码多码微晶结果浮窗状态（工具栏二维码按钮 / Ctrl+Q 触发，Issue #135）
    struct QrResultPopupRow {
        std::string text;
        bool isUrl = false;
        D2D1_RECT_F rowRect{};
        D2D1_RECT_F copyRect{};
        D2D1_RECT_F openRect{};
    };
    struct QrResultPopupState {
        bool visible = false;
        D2D1_RECT_F panelRect{};
        D2D1_RECT_F closeRect{};
        std::vector<QrResultPopupRow> rows;
        bool hoveredClose = false;
        int hoveredRow = -1;
        int hoveredAction = 0; // 0 = 无, 1 = 复制, 2 = 打开链接

        void reset() noexcept {
            visible = false;
            panelRect = {};
            closeRect = {};
            rows.clear();
            hoveredClose = false;
            hoveredRow = -1;
            hoveredAction = 0;
        }
    };
    QrResultPopupState qrResultPopup;

    SelectionCallback callback;
    RecordSelectionCallback recordCallback;
    RecordSetupOptions recordSetup;
    std::function<void(const CaptureRegion& region, const cv::Mat& cropped)> ocrCallback;
    std::function<void(const CaptureRegion& region, const cv::Mat& cropped)> translateCallback;

    bool historyMode = false;
    int historyIndex = 0;

    struct HistoryRecallState {
        cv::Mat savedFrozenScreen;
        OverlayState savedOverlayState = OverlayState::Selecting;
        POINT savedDragStart{0, 0};
        POINT savedDragEnd{0, 0};
        std::string savedSourceApp;
        std::string savedSourceWindowTitle;
        RECT imageBounds{0, 0, 0, 0};
        cv::Mat originalImage;
        bool isDownscaled = false;
        int totalCount = 0;

        D2D1_RECT_F panelRect{};
        D2D1_RECT_F prevBtnRect{};
        D2D1_RECT_F nextBtnRect{};
        D2D1_RECT_F exitBtnRect{};
        int hoveredBtn = -1; // -1=无, 0=上一张, 1=下一张, 2=返回实时截屏

        void reset() noexcept {
            savedFrozenScreen.release();
            savedOverlayState = OverlayState::Selecting;
            savedDragStart = {0, 0};
            savedDragEnd = {0, 0};
            savedSourceApp.clear();
            savedSourceWindowTitle.clear();
            imageBounds = {0, 0, 0, 0};
            originalImage.release();
            isDownscaled = false;
            totalCount = 0;
            panelRect = {};
            prevBtnRect = {};
            nextBtnRect = {};
            exitBtnRect = {};
            hoveredBtn = -1;
        }
    };
    HistoryRecallState historyRecall{};

    // ── 长截图全功能画布视口与 Smartisan 无损裁切控制器 (SSOT Long-Image Studio) ──
    enum class LongCanvasDragMode {
        None = 0,
        PanCanvas,
        MinimapViewport,
        MinimapCropTop,
        MinimapCropBottom,
    };

    struct LongCanvasViewState {
        bool active = false;
        int frameCount = 0;
        int docWidth = 0;
        int docHeight = 0;
        float zoom = 1.0f;
        float fitZoom = 1.0f;
        float scrollX = 0.0f; // 屏幕缩放像素偏移 (0 .. maxScrollX)
        float scrollY = 0.0f; // 屏幕缩放像素偏移 (0 .. maxScrollY)

        D2D1_RECT_F stageRect{};
        D2D1_RECT_F topHeaderRect{};
        D2D1_RECT_F minimapPanelRect{};
        D2D1_RECT_F minimapImageRect{};

        // 顶部快捷导航胶囊热区
        D2D1_RECT_F btnJumpTopRect{};
        D2D1_RECT_F btnJumpBottomRect{};
        D2D1_RECT_F btnResetCropRect{};
        D2D1_RECT_F btnZoomToggleRect{};
        int hoveredHeaderBtn = -1; // -1=无, 0=头部, 1=尾部, 2=重置裁切, 3=缩放切换

        // 右侧 Minimap 与画布拖拽状态
        LongCanvasDragMode dragMode = LongCanvasDragMode::None;
        POINT panLastCursor{0, 0};
        float panStartScrollX = 0.0f;
        float panStartScrollY = 0.0f;
        bool middleButtonPanning = false;

        // 亚像素精准图元操控锚点（避免非 100% 缩放下图元平移/拉伸取整漂移）
        D2D1_POINT_2F lastManipulateDocPt{0.0f, 0.0f};
        D2D1_POINT_2F lastSelAdjustDocPt{0.0f, 0.0f};

        void reset() noexcept {
            *this = LongCanvasViewState{};
        }
    };

    LongCanvasViewState longCanvas{};

    bool canStartCollage() const noexcept {
        const auto current = state.load();
        return collage.enabled && !collage.active() && mode == OverlayMode::Screenshot &&
               !historyMode && !isLongImageMode() && !isMarking && !isDrawingMultiPointLine &&
               (current == OverlayState::Selected || current == OverlayState::Marking) &&
               markup.elementCount() == 0 && !activeElement;
    }

    bool isLongImageMode() const noexcept {
        return longCanvas.active && longCanvas.docWidth > 0 && longCanvas.docHeight > 0;
    }

    D2D1_POINT_2F longCanvasOrigin() const noexcept {
        if (!isLongImageMode()) {
            return D2D1::Point2F(0.0f, 0.0f);
        }
        const float z = (std::max)(0.05f, longCanvas.zoom);
        const float stageW = (std::max)(1.0f, longCanvas.stageRect.right - longCanvas.stageRect.left);
        const float stageH = (std::max)(1.0f, longCanvas.stageRect.bottom - longCanvas.stageRect.top);
        const float scaledW = static_cast<float>(longCanvas.docWidth) * z;
        const float scaledH = static_cast<float>(longCanvas.docHeight) * z;
        const float pad = 20.0f * (dpiScale > 0.0f ? dpiScale : 1.0f);

        float ox = 0.0f;
        if (scaledW + pad * 2.0f <= stageW) {
            ox = longCanvas.stageRect.left + (stageW - scaledW) * 0.5f;
        } else {
            ox = longCanvas.stageRect.left + pad - longCanvas.scrollX;
        }

        float oy = 0.0f;
        if (scaledH + pad * 2.0f <= stageH) {
            oy = longCanvas.stageRect.top + (stageH - scaledH) * 0.5f;
        } else {
            oy = longCanvas.stageRect.top + pad - longCanvas.scrollY;
        }
        return D2D1::Point2F(ox, oy);
    }

    void clampLongCanvasScroll() noexcept {
        if (!isLongImageMode()) return;
        const float z = (std::max)(0.05f, longCanvas.zoom);
        const float stageW = (std::max)(1.0f, longCanvas.stageRect.right - longCanvas.stageRect.left);
        const float stageH = (std::max)(1.0f, longCanvas.stageRect.bottom - longCanvas.stageRect.top);
        const float pad = 20.0f * (dpiScale > 0.0f ? dpiScale : 1.0f);
        const float maxScrollX = (std::max)(0.0f, static_cast<float>(longCanvas.docWidth) * z + pad * 2.0f - stageW);
        const float maxScrollY = (std::max)(0.0f, static_cast<float>(longCanvas.docHeight) * z + pad * 2.0f - stageH);
        longCanvas.scrollX = std::clamp(longCanvas.scrollX, 0.0f, maxScrollX);
        longCanvas.scrollY = std::clamp(longCanvas.scrollY, 0.0f, maxScrollY);
    }

    void scrollLongCanvasToDocRow(float docRow, float viewportAnchorRatio = 0.25f) noexcept {
        if (!isLongImageMode()) return;
        const float z = (std::max)(0.05f, longCanvas.zoom);
        const float stageH = (std::max)(1.0f, longCanvas.stageRect.bottom - longCanvas.stageRect.top);
        const float pad = 20.0f * (dpiScale > 0.0f ? dpiScale : 1.0f);
        longCanvas.scrollY = pad + docRow * z - stageH * std::clamp(viewportAnchorRatio, 0.05f, 0.95f);
        clampLongCanvasScroll();
    }

    D2D1_POINT_2F docToScreen(float docX, float docY) const noexcept {
        if (!isLongImageMode()) {
            return D2D1::Point2F(docX, docY);
        }
        const auto orig = longCanvasOrigin();
        const float z = (std::max)(0.05f, longCanvas.zoom);
        return D2D1::Point2F(orig.x + docX * z, orig.y + docY * z);
    }

    D2D1_POINT_2F screenToDoc(float screenX, float screenY) const noexcept {
        if (!isLongImageMode()) {
            return D2D1::Point2F(screenX, screenY);
        }
        const auto orig = longCanvasOrigin();
        const float z = (std::max)(0.05f, longCanvas.zoom);
        return D2D1::Point2F((screenX - orig.x) / z, (screenY - orig.y) / z);
    }

    POINT screenToDocPoint(POINT screenPt) const noexcept {
        if (!isLongImageMode()) {
            return screenPt;
        }
        const auto d = screenToDoc(static_cast<float>(screenPt.x), static_cast<float>(screenPt.y));
        return POINT{
            static_cast<LONG>(std::lround(d.x)),
            static_cast<LONG>(std::lround(d.y))
        };
    }

    D2D1_RECT_F docRectToScreen(const D2D1_RECT_F& docRect) const noexcept {
        if (!isLongImageMode()) {
            return docRect;
        }
        const auto lt = docToScreen(docRect.left, docRect.top);
        const auto rb = docToScreen(docRect.right, docRect.bottom);
        return D2D1::RectF(lt.x, lt.y, rb.x, rb.y);
    }

    /// 计算主/副工具栏与侧边栏在屏幕空间的统一停靠锚点矩形：
    /// 普通截图直接返回选区屏幕矩形；长图模式下返回主画布视口内可见框，使全套工具栏稳固停靠于底部中央且不遮挡右侧 Minimap
    D2D1_RECT_F toolbarAnchorRect() const noexcept {
        const float x1 = static_cast<float>((std::min)(dragStart.x, dragEnd.x));
        const float y1 = static_cast<float>((std::min)(dragStart.y, dragEnd.y));
        const float x2 = static_cast<float>((std::max)(dragStart.x, dragEnd.x));
        const float y2 = static_cast<float>((std::max)(dragStart.y, dragEnd.y));
        return toolbarAnchorRect(D2D1::RectF(x1, y1, x2, y2));
    }

    D2D1_RECT_F toolbarAnchorRect(const D2D1_RECT_F& docSelectionRect) const noexcept {
        if (!isLongImageMode()) {
            return docSelectionRect;
        }
        const auto sr = docRectToScreen(docSelectionRect);
        const auto& st = longCanvas.stageRect;
        if (st.right <= st.left || st.bottom <= st.top) {
            return sr;
        }
        const float left = std::clamp(sr.left, st.left + 8.0f, (std::max)(st.left + 8.0f, st.right - 24.0f));
        const float right = std::clamp(sr.right, left + 16.0f, st.right - 8.0f);
        const float top = std::clamp(sr.top, st.top, (std::max)(st.top, st.bottom - 16.0f));
        const float bottom = std::clamp(sr.bottom, top + 16.0f, st.bottom);
        return D2D1::RectF(left, top, right, bottom);
    }

    // ── 工具族隔离、平等双通道与能力裁剪单一事实源 (SSOT) ──────────────────────
    static bool isArtRibbonArrow(ArrowStyle style) noexcept {
        return style == ArrowStyle::SweepFade || style == ArrowStyle::CubicRibbon;
    }

    static constexpr bool isPenSlotTool(MarkupTool tool) noexcept {
        return tool == MarkupTool::Pen || tool == MarkupTool::Highlight;
    }

    static constexpr bool isPrivacySlotTool(MarkupTool tool) noexcept {
        return tool == MarkupTool::Mosaic || tool == MarkupTool::Blur;
    }

    /// 画笔/荧光笔复合槽当前记忆子工具 (Pen | Highlight)
    MarkupTool resolvePenSlotTool() const noexcept {
        return (lastPenSlotTool == MarkupTool::Highlight) ? MarkupTool::Highlight : MarkupTool::Pen;
    }

    /// 马赛克/高斯模糊复合槽当前记忆子工具 (Mosaic | Blur)
    MarkupTool resolvePrivacySlotTool() const noexcept {
        return (currentMosaicType == 1) ? MarkupTool::Blur : MarkupTool::Mosaic;
    }

    /// 点击主工具栏复合槽位或按槽位快捷键时，自动恢复对应复合槽上次选中的子工具
    MarkupTool resolveCompositeSlotTool(MarkupTool requested) const noexcept {
        if (requested == MarkupTool::Pen) {
            return resolvePenSlotTool();
        }
        if (requested == MarkupTool::Mosaic) {
            return resolvePrivacySlotTool();
        }
        return requested;
    }

    /// 判断槽位触发动作在当前激活工具下是否应视为「再次点击同一复合槽位并收起工具」
    bool shouldToggleOffCompositeSlot(MarkupTool requested) const noexcept {
        if (!isMarkupToolActive) {
            return false;
        }
        if (currentTool == requested) {
            return true;
        }
        if (requested == MarkupTool::Pen && currentTool == MarkupTool::Highlight) {
            return true;
        }
        if (requested == MarkupTool::Mosaic && currentTool == MarkupTool::Blur) {
            return true;
        }
        return false;
    }

    /// 切换工具时同步更新复合槽记忆（Pen/Highlight、Mosaic/Blur），返回槽位记忆是否发生变化
    bool recordCompositeSlotSelection(MarkupTool tool) noexcept {
        if (isPenSlotTool(tool)) {
            const MarkupTool canonical = (tool == MarkupTool::Highlight) ? MarkupTool::Highlight : MarkupTool::Pen;
            if (lastPenSlotTool != canonical) {
                lastPenSlotTool = canonical;
                return true;
            }
            return false;
        }
        if (isPrivacySlotTool(tool)) {
            const int targetType = (tool == MarkupTool::Blur) ? 1 : 0;
            if (currentMosaicType != targetType) {
                currentMosaicType = targetType;
                return true;
            }
            return false;
        }
        return false;
    }

    /// 切换隐私特效绘制形态（矩形框 vs 自由涂抹画笔）并保持笔刷粗细与粒子强度完全隔离不串值
    void applyEffectFreehandMode(bool freehand) noexcept {
        if (effectFreehandMode == freehand) {
            return;
        }
        const bool isPrivacyEffectTool =
            currentTool == MarkupTool::Mosaic ||
            currentTool == MarkupTool::Blur ||
            currentTool == MarkupTool::Inpaint;
        if (isPrivacyEffectTool) {
            if (effectFreehandMode) {
                effectBrushWidth = std::clamp(effectBrushWidth, 8, 64);
            } else {
                familyPrivacyBrush.strokeWidth = std::clamp(currentStrokeWidth, 2, 40);
            }
        }
        effectFreehandMode = freehand;
        if (isPrivacyEffectTool) {
            currentStrokeWidth = effectFreehandMode
                ? std::clamp(effectBrushWidth, 8, 64)
                : std::clamp(familyPrivacyBrush.strokeWidth, 2, 40);
        }
    }

    ToolFamilyProfile& toolFamilyProfile(MarkupToolFamily fam) noexcept {
        switch (fam) {
            case MarkupToolFamily::Highlight:    return familyHighlight;
            case MarkupToolFamily::PrivacyBrush: return familyPrivacyBrush;
            case MarkupToolFamily::Text:         return familyText;
            case MarkupToolFamily::Magnifier:    return familyMagnifier;
            default:                             return familyShapeLine;
        }
    }

    const ToolFamilyProfile& toolFamilyProfile(MarkupToolFamily fam) const noexcept {
        switch (fam) {
            case MarkupToolFamily::Highlight:    return familyHighlight;
            case MarkupToolFamily::PrivacyBrush: return familyPrivacyBrush;
            case MarkupToolFamily::Text:         return familyText;
            case MarkupToolFamily::Magnifier:    return familyMagnifier;
            default:                             return familyShapeLine;
        }
    }

    static constexpr bool hasIndependentFillStyle(MarkupTool tool) noexcept {
        return tool == MarkupTool::Rectangle ||
               tool == MarkupTool::Ellipse ||
               tool == MarkupTool::Number;
    }

    ToolFillStyleProfile* findFillStyleSlot(MarkupTool tool) noexcept {
        switch (tool) {
            case MarkupTool::Rectangle: return &rectangleFillStyle;
            case MarkupTool::Ellipse:   return &ellipseFillStyle;
            case MarkupTool::Number:    return &numberFillStyle;
            default:                    return nullptr;
        }
    }

    const ToolFillStyleProfile* findFillStyleSlot(MarkupTool tool) const noexcept {
        switch (tool) {
            case MarkupTool::Rectangle: return &rectangleFillStyle;
            case MarkupTool::Ellipse:   return &ellipseFillStyle;
            case MarkupTool::Number:    return &numberFillStyle;
            default:                    return nullptr;
        }
    }

    static constexpr void sanitizeFillStyleSlot(MarkupTool tool, ToolFillStyleProfile& slot) noexcept {
        if ((tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse) &&
            !slot.shapeBorderEnabled && !slot.fillMode) {
            slot.shapeBorderEnabled = true;
        }
    }

    bool fillModeForTool(MarkupTool tool) const noexcept {
        if (const auto* slot = findFillStyleSlot(tool)) {
            return slot->fillMode;
        }
        return false;
    }

    bool shapeBorderEnabledForTool(MarkupTool tool) const noexcept {
        if (const auto* slot = findFillStyleSlot(tool)) {
            return slot->shapeBorderEnabled || !slot->fillMode;
        }
        return currentShapeBorderEnabled || !currentFillMode;
    }

    MarkupColor shapeFillColorForTool(MarkupTool tool) const noexcept {
        if (const auto* slot = findFillStyleSlot(tool)) {
            return slot->shapeFillColor;
        }
        return currentShapeFillColor;
    }

    void saveFillStyleForTool(MarkupTool tool) noexcept {
        if (auto* slot = findFillStyleSlot(tool)) {
            slot->fillMode = currentFillMode;
            if (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse) {
                slot->shapeBorderEnabled = currentShapeBorderEnabled;
                slot->shapeFillColor = currentShapeFillColor;
                sanitizeFillStyleSlot(tool, *slot);
                currentShapeBorderEnabled = slot->shapeBorderEnabled;
            }
        }
    }

    void loadFillStyleForTool(MarkupTool tool) noexcept {
        if (const auto* slot = findFillStyleSlot(tool)) {
            currentFillMode = slot->fillMode;
            if (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse) {
                currentShapeBorderEnabled = slot->shapeBorderEnabled || !slot->fillMode;
                currentShapeFillColor = slot->shapeFillColor;
            }
        } else {
            currentFillMode = false;
        }
    }

    /// 按工具独立槽位切换填充状态（SSOT：供 ToolbarCommand::ToggleFill 与离线单测共用，严禁跨工具污染 #551）
    MarkupTool resolveToggleFillTargetTool(MarkupTool buttonTool) const noexcept {
        if (activeElement && hasIndependentFillStyle(activeElement->tool)) {
            return activeElement->tool;
        }
        return hasIndependentFillStyle(buttonTool) ? buttonTool : currentTool;
    }

    bool toggleFillModeForTool(MarkupTool buttonTool, MarkupTool* outTargetTool = nullptr) noexcept {
        const MarkupTool targetTool = resolveToggleFillTargetTool(buttonTool);
        if (outTargetTool) {
            *outTargetTool = targetTool;
        }
        const bool curFill =
            (activeElement && activeElement->tool == targetTool)
                ? activeElement->fill
                : ((targetTool == currentTool) ? currentFillMode : fillModeForTool(targetTool));
        const bool nextFill = !curFill;
        if (auto* slot = findFillStyleSlot(targetTool)) {
            slot->fillMode = nextFill;
            sanitizeFillStyleSlot(targetTool, *slot);
            if (targetTool == currentTool) {
                currentFillMode = slot->fillMode;
                if (targetTool == MarkupTool::Rectangle || targetTool == MarkupTool::Ellipse) {
                    currentShapeBorderEnabled = slot->shapeBorderEnabled;
                }
            }
        } else {
            currentFillMode = nextFill;
        }
        return nextFill;
    }

    void saveCurrentToToolFamily(MarkupTool tool) noexcept {
        if (tool == MarkupTool::Eraser) {
            eraserRadius = std::clamp(eraserRadius, 8, 60);
            return;
        }
        const auto fam = resolveMarkupToolFamily(tool);
        auto& prof = toolFamilyProfile(fam);
        if (fam == MarkupToolFamily::Magnifier) {
            prof.color = currentMagnifierColor;
            prof.strokeWidth = std::clamp(currentStrokeWidth, 1, 12);
        } else if (fam == MarkupToolFamily::PrivacyBrush) {
            if (effectFreehandMode) {
                effectBrushWidth = std::clamp(currentStrokeWidth, 8, 64);
            } else {
                prof.strokeWidth = std::clamp(currentStrokeWidth, 2, 40);
            }
        } else if (fam == MarkupToolFamily::Text) {
            prof.color = currentColor;
            if (currentStrokeWidth >= 10 && currentStrokeWidth <= 144) {
                prof.strokeWidth = currentStrokeWidth;
            }
        } else {
            prof.color = currentColor;
            prof.strokeWidth = std::clamp(currentStrokeWidth, 1, 32);
        }
        saveFillStyleForTool(tool);
    }

    void loadFromToolFamily(MarkupTool tool) noexcept {
        if (tool == MarkupTool::Eraser) {
            eraserRadius = std::clamp(eraserRadius, 8, 60);
            loadFillStyleForTool(tool);
            return;
        }
        const auto fam = resolveMarkupToolFamily(tool);
        const auto& prof = toolFamilyProfile(fam);
        if (fam == MarkupToolFamily::Magnifier) {
            currentMagnifierColor = prof.color;
            currentStrokeWidth = std::clamp(prof.strokeWidth, 1, 12);
        } else if (fam == MarkupToolFamily::PrivacyBrush) {
            if (effectFreehandMode) {
                currentStrokeWidth = std::clamp(effectBrushWidth, 8, 64);
            } else {
                currentStrokeWidth = std::clamp(prof.strokeWidth, 2, 40);
            }
        } else if (fam == MarkupToolFamily::Text) {
            currentColor = prof.color;
            currentStrokeWidth = std::clamp(prof.strokeWidth, 10, 144);
        } else {
            currentColor = prof.color;
            currentStrokeWidth = std::clamp(prof.strokeWidth, 1, 32);
        }
        loadFillStyleForTool(tool);
    }

    void switchToolFamily(MarkupTool fromTool, MarkupTool toTool) noexcept {
        if (fromTool == toTool) {
            return;
        }
        if (fromTool == MarkupTool::Eraser || toTool == MarkupTool::Eraser) {
            saveCurrentToToolFamily(fromTool);
            loadFromToolFamily(toTool);
            return;
        }
        if (resolveMarkupToolFamily(fromTool) == resolveMarkupToolFamily(toTool)) {
            saveFillStyleForTool(fromTool);
            loadFillStyleForTool(toTool);
            return;
        }
        saveCurrentToToolFamily(fromTool);
        loadFromToolFamily(toTool);
    }

    bool effectiveShapeFillEnabled(MarkupTool tool) const noexcept {
        if (activeElement && activeElement->tool == tool &&
            (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse)) {
            return activeElement->fill;
        }
        if (tool == currentTool) {
            return currentFillMode;
        }
        return fillModeForTool(tool);
    }

    bool effectiveShapeBorderEnabled(MarkupTool tool) const noexcept {
        if (activeElement && activeElement->tool == tool &&
            (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse)) {
            if (!activeElement->fill) return true;
            if (activeElement->hasCustomOutline && activeElement->outlineThickness <= 0.05f) {
                return false;
            }
            return true;
        }
        if (tool == currentTool) {
            return currentShapeBorderEnabled || !currentFillMode;
        }
        return shapeBorderEnabledForTool(tool);
    }

    MarkupColor effectiveShapeBorderColor(MarkupTool tool) const noexcept {
        if (activeElement && activeElement->tool == tool &&
            (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse)) {
            if (!activeElement->fill) {
                return activeElement->color.isAuto() ? currentColor : activeElement->color;
            }
            if (!activeElement->textOutlineColor.isAuto()) {
                return activeElement->textOutlineColor;
            }
            return activeElement->color.isAuto() ? currentColor : activeElement->color;
        }
        return currentColor;
    }

    MarkupColor effectiveShapeFillColor(MarkupTool tool) const noexcept {
        if (activeElement && activeElement->tool == tool &&
            (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse) &&
            activeElement->fill && !activeElement->color.isAuto()) {
            return activeElement->color;
        }
        if (tool == currentTool) {
            return currentShapeFillColor;
        }
        return shapeFillColorForTool(tool);
    }

    int effectiveShapeBorderWidth(MarkupTool tool) const noexcept {
        if (activeElement && activeElement->tool == tool &&
            (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse)) {
            if (activeElement->fill && activeElement->hasCustomOutline) {
                const int ow = static_cast<int>(std::lround(activeElement->outlineThickness));
                if (ow > 0) return std::clamp(ow, 1, 30);
            }
            return std::clamp(static_cast<int>(std::lround(activeElement->thickness)), 1, 30);
        }
        return std::clamp(currentStrokeWidth, 1, 30);
    }

    /// 单一事实源：解析右侧调色板当前所作用的通道生效色（供调色板高亮/彩虹框/取色弹窗/无障碍/滚轮共用）
    MarkupColor resolveActivePaletteColor(MarkupTool tool) const noexcept {
        if (tool == MarkupTool::Magnifier) {
            return (activeElement && activeElement->tool == MarkupTool::Magnifier)
                       ? activeElement->color
                       : currentMagnifierColor;
        }
        if (tool == MarkupTool::Text) {
            switch (currentTextColorTarget) {
                case TextColorTarget::Outline: {
                    const MarkupColor& oc = (activeElement && activeElement->tool == MarkupTool::Text)
                        ? activeElement->textOutlineColor
                        : currentTextOutlineColor;
                    return oc.isAuto() ? MarkupColor::White() : oc;
                }
                case TextColorTarget::BoxBorder:
                    return (activeElement && activeElement->tool == MarkupTool::Text)
                        ? activeElement->textBoxBorderColor
                        : currentTextBoxBorderColor;
                case TextColorTarget::BoxFill:
                    return (activeElement && activeElement->tool == MarkupTool::Text)
                        ? activeElement->textBoxFillColor
                        : currentTextBoxFillColor;
                default:
                    return (activeElement && activeElement->tool == MarkupTool::Text && !activeElement->color.isAuto())
                        ? activeElement->color
                        : currentColor;
            }
        }
        if (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse) {
            return (currentShapeColorChannel == 1)
                       ? effectiveShapeFillColor(tool)
                       : effectiveShapeBorderColor(tool);
        }
        if (tool == MarkupTool::Arrow && isEditingOutlineColor) {
            return (activeElement && activeElement->tool == MarkupTool::Arrow &&
                    activeElement->hasCustomOutline && !activeElement->textOutlineColor.isAuto())
                       ? activeElement->textOutlineColor
                       : currentArrowOutlineColor;
        }
        return (activeElement && activeElement->tool == tool && !activeElement->color.isAuto())
                   ? activeElement->color
                   : currentColor;
    }

    /// 单一事实源：当前工具+激活通道是否允许在调色板最左侧呈现「∅ 无色 / 关闭」快捷块
    bool canClearActiveColorChannel(MarkupTool tool) const noexcept {
        if (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse) {
            return true;
        }
        if (tool == MarkupTool::Text) {
            return currentTextColorTarget != TextColorTarget::Text;
        }
        return false;
    }
};

/// 截图选区精确尺寸校验与固定像素预设单一事实源 (纯头文件函数，可直接单测)
namespace CaptureSelectionGeometry {

struct SizePreset {
    int width = 0;
    int height = 0;
    const wchar_t* label = L"";
};

inline constexpr std::array<SizePreset, 5> kCommonSizePresets = {{
    {1920, 1080, L"1920\u00D71080"},
    {1280,  720, L"1280\u00D7720"},
    {1080, 1080, L"1080\u00D71080"},
    { 800,  600, L"800\u00D7600"},
    { 640,  480, L"640\u00D7480"},
}};

/// 以当前选区左上角（无效时以画布中心）为锚点精确调整选区像素尺寸，并自动夹紧在 canvasBounds 内。
/// 若目标尺寸超出画布可用范围则缩减至画布最大宽高；若从左上角溢出右/底边则自动回移保住精确宽高。
[[nodiscard]] inline RECT applyExactSelectionSize(
    RECT currentSel,
    int targetW,
    int targetH,
    RECT canvasBounds) noexcept {
    const LONG boundL = (std::min)(canvasBounds.left, canvasBounds.right);
    const LONG boundT = (std::min)(canvasBounds.top, canvasBounds.bottom);
    const LONG boundR = (std::max)(canvasBounds.left, canvasBounds.right);
    const LONG boundB = (std::max)(canvasBounds.top, canvasBounds.bottom);
    const LONG maxW = (std::max)(1L, boundR - boundL);
    const LONG maxH = (std::max)(1L, boundB - boundT);

    const LONG clampedW = std::clamp<LONG>(static_cast<LONG>(targetW), 1L, maxW);
    const LONG clampedH = std::clamp<LONG>(static_cast<LONG>(targetH), 1L, maxH);

    const LONG curL = (std::min)(currentSel.left, currentSel.right);
    const LONG curT = (std::min)(currentSel.top, currentSel.bottom);
    const LONG curR = (std::max)(currentSel.left, currentSel.right);
    const LONG curB = (std::max)(currentSel.top, currentSel.bottom);
    const bool hasValidCurrent = (curR > curL && curB > curT);

    LONG left = hasValidCurrent ? curL : (boundL + (maxW - clampedW) / 2);
    LONG top  = hasValidCurrent ? curT : (boundT + (maxH - clampedH) / 2);

    if (left + clampedW > boundR) {
        left = boundR - clampedW;
    }
    if (top + clampedH > boundB) {
        top = boundB - clampedH;
    }
    if (left < boundL) left = boundL;
    if (top < boundT)  top = boundT;

    return RECT{left, top, left + clampedW, top + clampedH};
}

/// 解析精确尺寸输入表达式（支持 "1200x800" / "1200X800" / "1200*800" / "1200×800" / "1200 800" / "1200,800"）
[[nodiscard]] inline bool parseExactSizeExpression(std::wstring_view raw, int& outW, int& outH) noexcept {
    auto isDigit = [](wchar_t ch) noexcept { return ch >= L'0' && ch <= L'9'; };
    auto isSep = [](wchar_t ch) noexcept {
        return ch == L'x' || ch == L'X' || ch == L'*' || ch == L'\u00D7' ||
               ch == L' ' || ch == L',' || ch == L'\t';
    };

    size_t i = 0;
    const size_t n = raw.size();
    while (i < n && (raw[i] == L' ' || raw[i] == L'\t')) ++i;
    if (i >= n || !isDigit(raw[i])) return false;

    int64_t wVal = 0;
    while (i < n && isDigit(raw[i])) {
        wVal = wVal * 10 + (raw[i] - L'0');
        if (wVal > 65536) wVal = 65536;
        ++i;
    }

    size_t sepCount = 0;
    while (i < n && isSep(raw[i])) {
        ++sepCount;
        ++i;
    }
    if (sepCount == 0 || i >= n || !isDigit(raw[i])) return false;

    int64_t hVal = 0;
    while (i < n && isDigit(raw[i])) {
        hVal = hVal * 10 + (raw[i] - L'0');
        if (hVal > 65536) hVal = 65536;
        ++i;
    }

    while (i < n && (raw[i] == L' ' || raw[i] == L'\t')) ++i;
    if (i != n || wVal <= 0 || hVal <= 0) return false;

    outW = static_cast<int>(wVal);
    outH = static_cast<int>(hVal);
    return true;
}

}  // namespace CaptureSelectionGeometry

} // namespace tools3000::capture
#endif // TOOLS3000_CAPTURE_CAPTURE_STATE_H
