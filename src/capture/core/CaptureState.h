#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTURE_STATE_H
#define TOOLS3000_CAPTURE_CAPTURE_STATE_H

#include "capture/core/CaptureDeliveryPolicy.h"
#include "capture/core/CaptureRecordSetupModel.h"
#include "capture/core/CaptureSelectionGeometry.h"
#include "capture/core/CaptureToolbarModel.h"
#include "capture/core/ScreenCapture.h"
#include "capture/core/CaptureCollage.h"
#include "capture/core/MarkupEngine.h"
#include "capture/core/BeautyShell.h"
#include "capture/core/WindowElementDetector.h"
#include "capture/core/CaptureFirstRunGuide.h"
#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <shlobj.h>
#include <d2d1.h>
#include <algorithm>
#include <array>
#include <cassert>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <string>
#include <string_view>
#include <type_traits>
#include <variant>
#include <vector>
#include <atomic>
#include <functional>
#include <opencv2/core.hpp>

namespace tools3000::capture {

/// 普通冻屏截屏会话态（默认态；可正交叠加 longCanvas 长画布投影）
struct LiveScreenshotSessionState {};

/// 区域 / 窗口 / 全屏录屏取景会话态
struct RecordRegionSessionState {};

/// 贴图非模态二次标注会话态（透明分层窗，0 暗幕、不冻结桌面、透明区穿透交互）
struct ModelessPinEditSessionState {
    POINT origin{0, 0};
    cv::Mat baseImage;
    bool baseHasAlpha = false;
    bool baseAlphaValid = false;
    const uint8_t* baseAlphaDataPtr = nullptr;
    int baseAlphaRows = 0;
    int baseAlphaCols = 0;
    int baseAlphaChannels = 0;
    bool isDragging = false;
    POINT dragLast{0, 0};

    void invalidateAlphaCache() noexcept {
        baseHasAlpha = false;
        baseAlphaValid = false;
        baseAlphaDataPtr = nullptr;
        baseAlphaRows = 0;
        baseAlphaCols = 0;
        baseAlphaChannels = 0;
    }

    void refreshAlphaCache() noexcept {
        if (baseImage.empty()) {
            invalidateAlphaCache();
            return;
        }
        bool hasAlpha = false;
        if (baseImage.channels() == 4) {
            for (int y = 0; y < baseImage.rows && !hasAlpha; ++y) {
                const auto* row = baseImage.ptr<cv::Vec4b>(y);
                for (int x = 0; x < baseImage.cols; ++x) {
                    if (row[x][3] < 255) {
                        hasAlpha = true;
                        break;
                    }
                }
            }
        }
        baseHasAlpha = hasAlpha;
        baseAlphaValid = true;
        baseAlphaDataPtr = baseImage.data;
        baseAlphaRows = baseImage.rows;
        baseAlphaCols = baseImage.cols;
        baseAlphaChannels = baseImage.channels();
    }

    void setBaseImage(const cv::Mat& img) {
        baseImage = img.empty() ? cv::Mat{} : img.clone();
        refreshAlphaCache();
    }

    void clearBaseImage() noexcept {
        baseImage.release();
        invalidateAlphaCache();
    }
};

/// 历史回溯活画布顶部控制条与原始冻屏快照数据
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

/// 历史截图回溯活画布会话态 (Issue #437)
struct HistoryRecallSessionState {
    int historyIndex = 0;
    HistoryRecallState recall{};
};

/// 截图覆盖层顶层 4 态互斥会话载体（与正交 LongCanvasViewState 严格分离，守护 #464）
using CaptureSessionVariant = std::variant<
    LiveScreenshotSessionState,
    RecordRegionSessionState,
    ModelessPinEditSessionState,
    HistoryRecallSessionState
>;

class CaptureState {
public:
    std::atomic<OverlayState> state{OverlayState::Idle};
    CaptureSessionVariant session{LiveScreenshotSessionState{}};
    CaptureOptions options;
    CaptureCollage collage;

    POINT dragStart{};
    POINT dragEnd{};
    POINT currentCursor{};
    bool dragging = false;
    bool dragSpacePanActive = false;
    bool dragStartedWithPhysicalPrimaryButton = false;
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

    using HistoryRecallState = tools3000::capture::HistoryRecallState;

    [[nodiscard]] bool isLiveScreenshotMode() const noexcept {
        return std::holds_alternative<LiveScreenshotSessionState>(session);
    }
    [[nodiscard]] bool isRecordMode() const noexcept {
        return std::holds_alternative<RecordRegionSessionState>(session);
    }
    [[nodiscard]] OverlayMode overlayMode() const noexcept {
        return isRecordMode() ? OverlayMode::RecordRegion : OverlayMode::Screenshot;
    }
    [[nodiscard]] bool isModelessPinEditMode() const noexcept {
        return std::holds_alternative<ModelessPinEditSessionState>(session);
    }
    [[nodiscard]] bool isHistoryMode() const noexcept {
        return std::holds_alternative<HistoryRecallSessionState>(session);
    }
    [[nodiscard]] const ModelessPinEditSessionState* modelessPinState() const noexcept {
        return std::get_if<ModelessPinEditSessionState>(&session);
    }
    [[nodiscard]] ModelessPinEditSessionState* modelessPinState() noexcept {
        return std::get_if<ModelessPinEditSessionState>(&session);
    }
    [[nodiscard]] const HistoryRecallSessionState* historyRecallState() const noexcept {
        return std::get_if<HistoryRecallSessionState>(&session);
    }
    [[nodiscard]] HistoryRecallSessionState* historyRecallState() noexcept {
        return std::get_if<HistoryRecallSessionState>(&session);
    }
    [[nodiscard]] const cv::Mat& activeBaseImage() const noexcept {
        if (const auto* pin = modelessPinState(); pin != nullptr && !pin->baseImage.empty()) {
            return pin->baseImage;
        }
        return frozenScreen;
    }
    [[nodiscard]] POINT activeBaseOrigin() const noexcept {
        if (const auto* pin = modelessPinState()) {
            return pin->origin;
        }
        return POINT{0, 0};
    }
    [[nodiscard]] bool hasActiveBaseImage() const noexcept {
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
    CaptureToolbarPressState pressedToolbarButton{};
    DWORD lastTerminalToolbarTriggerTick = 0;
    ToolbarCommand lastTerminalToolbarCommand = ToolbarCommand::Confirm;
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
    D2D1_RECT_F sizeHudRect{};
    D2D1_RECT_F sizeHudAspectBadgeRect{};

    using AspectRatioPopupState = tools3000::capture::AspectRatioPopupState;
    D2D1_RECT_F loupeHudRect{};
    D2D1_RECT_F hierarchyBadgeRect{};
    D2D1_RECT_F lastTooltipRect{};
    int lastSizeHudEdge = -1; ///< 用于 HUD 自动躲避防抖动迟滞跟踪的上一次布局边缘

    using SizeInlineEditState = tools3000::capture::SizeInlineEditState;
    SizeInlineEditState sizeInlineEdit{};

    /// 8 种互斥弹出浮层的唯一强互斥载体（std::monostate 表示无弹窗，绝不留置空壳假活跃态）
    ActiveCapturePopup activePopup{};

    /// 主工具栏内按住 Alt 直接拖拽换序 / 拖出隐藏状态（与互斥弹出层正交）
    ToolbarInlineDragState toolbarInlineDrag{};

    /// 多项二级菜单悬停自动展开与安全走廊自动收起控制器状态
    HoverMenuControllerState hoverMenu{};

    [[nodiscard]] bool hasActivePopup() const noexcept {
        return !std::holds_alternative<std::monostate>(activePopup);
    }

    template <typename T>
    [[nodiscard]] bool isPopupActive() const noexcept {
        return std::holds_alternative<T>(activePopup);
    }

    template <typename T>
    [[nodiscard]] const T* activePopupAs() const noexcept {
        return std::get_if<T>(&activePopup);
    }

    template <typename T>
    [[nodiscard]] T* activePopupMut() noexcept {
        return std::get_if<T>(&activePopup);
    }

    template <typename T, typename... Args>
    T& openOrReplacePopupChecked(Args&&... args) {
        assert(!hasActivePopup() && "Caller must closeAllCapturePopups(state, true) before emplacing a new popup");
        if (hasActivePopup()) {
            closeActivePopup();
        }
        return activePopup.emplace<T>(std::forward<Args>(args)...);
    }

    void closeActivePopup() noexcept {
        activePopup.emplace<std::monostate>();
    }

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
        std::visit([&](const auto& popup) {
            using T = std::decay_t<decltype(popup)>;
            if constexpr (std::is_same_v<T, std::monostate>) {
                // 无活跃弹出层
            } else if constexpr (std::is_same_v<T, ToolbarCustomizerPopoverState>) {
                emit(popup.panelRect);
            } else if constexpr (std::is_same_v<T, StylePopoverState>) {
                if (popup.type != StylePopoverType::None) {
                    emit(popup.popupRect);
                }
            } else if constexpr (std::is_same_v<T, DropdownMenuState>) {
                if (popup.type != DropdownType::None) {
                    emit(popup.menuRect);
                    emit(popup.childMenuRect);
                }
            } else if constexpr (std::is_same_v<T, SliderPopupState>) {
                if (popup.type != SliderPopupType::None) {
                    emit(popup.popupRect);
                }
            } else if constexpr (std::is_same_v<T, SubmenuPopupState>) {
                if (popup.type != SubmenuType::None) {
                    emit(popup.rect);
                }
            } else if constexpr (std::is_same_v<T, SizeMenuPopupState>) {
                emit(popup.rect);
            } else if constexpr (std::is_same_v<T, AspectRatioPopupState>) {
                emit(popup.panelRect);
            } else if constexpr (std::is_same_v<T, QrResultPopupState>) {
                emit(popup.panelRect);
            }
        }, activePopup);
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
        if (const auto* cz = activePopupAs<ToolbarCustomizerPopoverState>();
            cz && cz->dragging && !cz->dragToolId.empty()) {
            const float czScale = (cz->scale > 0.1f)
                ? cz->scale
                : ((dpiScale > 0.0f) ? dpiScale : 1.0f);
            const float halfW = 68.0f * czScale;
            const float halfH = 13.0f * czScale;
            emit(D2D1::RectF(
                cz->dragCurrentPt.x - halfW,
                cz->dragCurrentPt.y - halfH,
                cz->dragCurrentPt.x + halfW,
                cz->dragCurrentPt.y + halfH));
        }
        if (toolbarInlineDrag.active &&
            toolbarInlineDrag.moved &&
            toolbarInlineDrag.willHide) {
            const float s = (toolbarLayoutScale > 0.1f)
                ? toolbarLayoutScale
                : ((dpiScale > 0.0f) ? dpiScale : 1.0f);
            const float halfW = 46.0f * s;
            const float badgeH = 26.0f * s;
            emit(D2D1::RectF(
                toolbarInlineDrag.currentPt.x - halfW,
                toolbarInlineDrag.currentPt.y - badgeH - 10.0f * s,
                toolbarInlineDrag.currentPt.x + halfW,
                toolbarInlineDrag.currentPt.y - 10.0f * s));
        }
        emit(firstRunGuide.panelRect);
        if (const auto* hr = historyRecallState()) {
            emit(hr->recall.panelRect);
        }
        emit(recordModeDock.dockRect);
        if (!detectedQrText.empty() && !isPopupActive<QrResultPopupState>()) {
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

    using QrResultPopupRow = tools3000::capture::QrResultPopupRow;
    using QrResultPopupState = tools3000::capture::QrResultPopupState;

    SelectionCallback callback;
    RecordSelectionCallback recordCallback;
    RecordSetupOptions recordSetup;
    std::function<void(const CaptureRegion& region, const cv::Mat& cropped)> ocrCallback;
    std::function<void(const CaptureRegion& region, const cv::Mat& cropped)> translateCallback;

    // ── 长截图全功能画布视口与 Smartisan 无损裁切控制器 (正交于 CaptureSessionVariant，守护 #464) ──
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

    /// 退出历史回溯并零重捕还原实时冻结桌面（恢复 Selecting 态）
    bool exitHistoryRecallToLiveSession() noexcept {
        auto* hr = historyRecallState();
        if (!hr) {
            return false;
        }
        if (!hr->recall.savedFrozenScreen.empty()) {
            frozenScreen = std::move(hr->recall.savedFrozenScreen);
        }
        sourceApp = std::move(hr->recall.savedSourceApp);
        sourceWindowTitle = std::move(hr->recall.savedSourceWindowTitle);

        if (activeElement) {
            activeElement->isActive = false;
            activeElement->isEditing = false;
            activeElement = nullptr;
        }
        markup.resetSession();
        markupBaseReady = false;
        markupBaseRect = {0, 0, 0, 0};
        dragging = false;
        dragSpacePanActive = false;
        dragStartedWithPhysicalPrimaryButton = false;
        isMarking = false;
        isDrawingMultiPointLine = false;
        multiPointDocVertices.clear();
        isManipulating = false;
        hasManipulateStartElement = false;
        isAdjustingSelection = false;
        hasSelAdjustStart = false;
        isAdjustingCornerRadius = false;
        isDraggingToolbar = false;
        isSelectingText = false;
        isMarkupToolActive = false;
        closeActivePopup();
        toolbarInlineDrag.reset();
        hoverMenu = {};
        sizeInlineEdit.reset();
        hasLockedToolbarAnchor = false;
        toolbarLayoutValid = false;
        primaryToolbarRect = {};
        secondaryToolbarRect = {};
        selectionSideRect = {};

        session.emplace<LiveScreenshotSessionState>();
        dragStart = {0, 0};
        dragEnd = {0, 0};
        state = OverlayState::Selecting;
        return true;
    }

    /// 跨模式切换至区域录屏会话（ModelessPinEdit 或外部编辑贴图态下拒绝；HistoryRecall 先还原底图再切换）
    bool enterRecordRegionSession(bool isEditingPinned = false) noexcept {
        if (isEditingPinned || isModelessPinEditMode()) {
            return false;
        }
        if (isRecordMode()) {
            return true;
        }
        if (isHistoryMode()) {
            (void)exitHistoryRecallToLiveSession();
        }
        if (activeElement) {
            activeElement->isActive = false;
            activeElement->isEditing = false;
            activeElement = nullptr;
        }
        closeActivePopup();
        toolbarInlineDrag.reset();
        hoverMenu = {};
        sizeInlineEdit.reset();
        collage = {};
        longCanvas.reset();
        markup.clearAll();
        markupBaseReady = false;
        markupBaseRect = {0, 0, 0, 0};
        isMarkupToolActive = false;
        isMarking = false;
        isDrawingMultiPointLine = false;
        multiPointDocVertices.clear();
        isManipulating = false;
        hasManipulateStartElement = false;
        isErasingStroke = false;
        hasEraserSnapshot = false;
        eraserMutated = false;
        hasLastEraserPt = false;
        isSelectingText = false;
        beautyShell.enabled = false;
        cornerRadius = 0.0f;
        aspectRatio = AspectRatioPreset::Free;
        hasCustomToolbarPos = false;
        hasLockedToolbarAnchor = false;
        toolbarLayoutValid = false;
        secondaryToolbarButtons.clear();
        secondaryToolbarRect = {};
        selectionSideButtons.clear();
        selectionSideRect = {};
        session.emplace<RecordRegionSessionState>();
        return true;
    }

    /// 进入或步进历史回溯会话（仅允许普通截屏/历史回溯且非长画布态）
    bool enterHistoryRecallSession(int clampedIdx = 0) {
        if (!(isLiveScreenshotMode() || isHistoryMode()) || isLongImageMode()) {
            return false;
        }
        if (auto* hr = historyRecallState()) {
            hr->historyIndex = clampedIdx;
            return true;
        }
        HistoryRecallSessionState next{};
        next.historyIndex = clampedIdx;
        next.recall.savedFrozenScreen = frozenScreen.empty() ? cv::Mat() : frozenScreen.clone();
        next.recall.savedOverlayState = state.load();
        next.recall.savedDragStart = dragStart;
        next.recall.savedDragEnd = dragEnd;
        next.recall.savedSourceApp = sourceApp;
        next.recall.savedSourceWindowTitle = sourceWindowTitle;
        session.emplace<HistoryRecallSessionState>(std::move(next));
        return true;
    }

    /// 进入非模态贴图二次标注会话（清弹窗/拼图/长画布，写入原图与屏幕原点）
    ModelessPinEditSessionState& enterModelessPinEditSession(
        const cv::Mat& cleanBase, POINT origin = {0, 0}) {
        closeActivePopup();
        toolbarInlineDrag.reset();
        hoverMenu = {};
        sizeInlineEdit.reset();
        collage = {};
        longCanvas.reset();
        auto& pin = session.emplace<ModelessPinEditSessionState>();
        pin.origin = origin;
        pin.setBaseImage(cleanBase);
        return pin;
    }

    /// 复位会话至普通实时截屏态
    void enterLiveScreenshotSession() noexcept {
        closeActivePopup();
        toolbarInlineDrag.reset();
        hoverMenu = {};
        sizeInlineEdit.reset();
        session.emplace<LiveScreenshotSessionState>();
    }

    bool canStartCollage() const noexcept {
        const auto current = state.load();
        return collage.enabled && !collage.active() && isLiveScreenshotMode() &&
               !isLongImageMode() && !isMarking && !isDrawingMultiPointLine &&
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

/// 框选拖拽步进与松手收敛单一事实源（WM_MOUSEMOVE 与 WM_LBUTTONUP 100% 共用，#580）。
inline void applySelectionDragCursorUpdate(
    CaptureState& state,
    POINT cursorPt,
    bool liveSpaceDown,
    float maxW,
    float maxH,
    bool isRelease) noexcept {
    const bool panNow = shouldPanSelectionDuringDrag(
        liveSpaceDown, state.dragStart, state.dragEnd, state.dragSpacePanActive);
    if (panNow) {
        panSelectionEndpointsClamped(
            state.dragStart, state.dragEnd,
            cursorPt.x - state.lastMousePos.x,
            cursorPt.y - state.lastMousePos.y,
            maxW, maxH);
        if (!isRelease) {
            state.dragSpacePanActive = true;
        }
        return;
    }
    const bool preserveSpacePannedRect =
        isRelease && state.dragSpacePanActive &&
        std::abs(cursorPt.x - state.lastMousePos.x) <= 2 &&
        std::abs(cursorPt.y - state.lastMousePos.y) <= 2;
    if (!isRelease) {
        state.dragSpacePanActive = false;
    }
    if (!preserveSpacePannedRect) {
        state.dragEnd = resolveConstrainedDragEnd(
            state.dragStart, cursorPt, state.aspectRatio, maxW, maxH);
    }
}

/// 意外丢失鼠标捕获 (WM_CAPTURECHANGED / WM_CANCELMODE) 时复位所有滞留拖拽态 (#580)。
/// 正常 WM_LBUTTONUP 须先置 state.dragging = false 再调用 ReleaseCapture()，防止误清已提交选区。
[[nodiscard]] inline bool resetCaptureTransientDragStatesOnCaptureLoss(CaptureState& state) noexcept {
    bool resetAny = false;
    if (state.dragging) {
        state.dragging = false;
        state.dragSpacePanActive = false;
        state.dragStartedWithPhysicalPrimaryButton = false;
        if (state.state.load() == OverlayState::Selecting) {
            state.dragStart = {0, 0};
            state.dragEnd = {0, 0};
        }
        resetAny = true;
    }
    if (state.isDraggingToolbar) {
        state.isDraggingToolbar = false;
        resetAny = true;
    }
    if (state.isAdjustingSelection) {
        state.isAdjustingSelection = false;
        state.hasSelAdjustStart = false;
        state.selAdjustHandle = HitArea::None;
        resetAny = true;
    }
    if (state.isAdjustingCornerRadius) {
        state.isAdjustingCornerRadius = false;
        resetAny = true;
    }
    if (auto* sl = state.activePopupMut<SliderPopupState>(); sl && sl->isDragging) {
        sl->isDragging = false;
        resetAny = true;
    }
    if (auto* sp = state.activePopupMut<StylePopoverState>(); sp && sp->isDraggingSlider) {
        sp->isDraggingSlider = false;
        resetAny = true;
    }
    if (auto* dm = state.activePopupMut<DropdownMenuState>(); dm && dm->isDraggingSlider) {
        dm->isDraggingSlider = false;
        resetAny = true;
    }
    return resetAny;
}

} // namespace tools3000::capture
#endif // TOOLS3000_CAPTURE_CAPTURE_STATE_H
