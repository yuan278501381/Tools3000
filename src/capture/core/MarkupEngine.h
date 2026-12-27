#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MarkupEngine — 截图标注引擎
//
// 职责:
//   1. 管理所有标注工具 (矩形/箭头/椭圆/画笔/高亮/马赛克/文本/放大镜/序号/聚光灯/水印/智能消除)
//   2. 维护标注元素列表（支持撤销/重做）
//   3. 使用 OpenCV 将标注渲染到截图上
//   4. 自动序号递增管理
// ─────────────────────────────────────────────────────────────────────────────

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <algorithm>
#include <cmath>
#include <opencv2/opencv.hpp>
#include "capture/core/NumberBadgeFormatter.h"
#include <string>
#include <vector>
#include <memory>
#include <cstdint>
#include <deque>
#include <functional>
#include <unordered_map>
#include <array>

namespace tools3000::capture {

/// GDI+ must be started and stopped explicitly while the capture DLL is fully
/// loaded. Starting it from a DLL global constructor makes GdiplusShutdown run
/// under the Windows loader lock and can deadlock on its background thread.
bool initializeMarkupTextRenderer();
void shutdownMarkupTextRenderer();

/// 图像圆角裁切处理 (保留平滑抗锯齿 Alpha 透明通道)
cv::Mat applyRoundedCorners(const cv::Mat& src, float radius);

/// 标注工具类型
enum class MarkupTool {
    Rectangle,   // 矩形
    Line,        // 直线 (Snipaste / PixPin 核心基础工具)
    Arrow,       // 箭头
    Ellipse,     // 椭圆
    Pen,         // 画笔
    Highlight,   // 高亮
    Mosaic,      // 马赛克
    Text,        // 文本
    Magnifier,   // 放大镜
    Number,      // 序列号标记
    Spotlight,   // 聚光灯（暗化选区外区域）
    Watermark,   // 水印叠加
    Inpaint,     // 智能消除（背景重建）
    Blur,        // 平滑高斯模糊
    TextReplace, // 原位无痕改字（背景擦除 + 6 维视觉 DNA 克隆 + DirectWrite 渲染）
    Eraser,      // 全标注智能橡皮擦（自由路径像素级局部劈断 + 几何/对象标注命中整元移除，完全支持 Ctrl+Z 撤销）
};

/// 文字多行水平对齐方式
enum class TextAlign {
    Left = 0,
    Center = 1,
    Right = 2
};

/// 文字工具四通道独立着色目标（共用右侧单一调色板，彻底解耦字色/描边/外框/填充）
enum class TextColorTarget {
    Text = 0,      // 字色
    Outline = 1,   // 文字描边色（支持 Auto 自适应反色 + 任意自选色）
    BoxBorder = 2, // 文字矩形外框色
    BoxFill = 3    // 文字背景填充底色
};

/// 线条样式
enum class LineStyle {
    Solid = 0,   // 实线 ──────
    Dashed = 1,  // 长虚线 ------
    Dotted = 2,  // 点虚线 ......
    DashDot = 3, // 点划线 -.-.-.-
    Wavy = 4,    // 波浪线 ~~~~~~
};

/// 智能文字批注子模式（荧光笔 / 波浪下划线 / 直线下划线 / 传统矩形区域高亮）
enum class TextMarkupMode {
    Highlight = 0,         // 选中文字荧光笔（正片叠底保字锐度）
    WavyUnderline = 1,     // 选中文字波浪下划线
    StraightUnderline = 2, // 选中文字直线下划线
    RectRegion = 3,        // 自由矩形区域荧光高亮
};

/// 箭头样式
enum class ArrowStyle {
    Standard = 0,         // 经典几何实心尖角单向箭头 (Classic Solid Filled Triangle)
    Thin = 1,             // 优雅细线开放折角单向箭头 (Elegant Open Chevron)
    Tech = 2,             // 圆润科技/流线机翼型箭头 (Modern Swept Aerodynamic Wing)
    DoubleEnded = 3,      // 双向对称箭头 (Double-ended Arrow)
    SweepFade = 4,        // 弧形渐隐扫掠箭头 (Quadratic Bezier Sweep-Fade Arrow，宽尾渐窄渐隐 + 单柄弧度)
    CubicRibbon = 5,      // S 形双柄丝带燕尾箭头 (Cubic Bezier Ribbon Swallowtail Arrow，双绿柄防自交丝带)
    HollowTapered = 6,    // PixPin 同款空心渐变锥形尖尾箭头 (6 顶点尖尾渐宽倒钩闭合描边，内部 100% 镂空透明)
    SolidTapered = 7      // 实心渐变锥形尖尾箭头 (6 顶点尖尾渐宽倒钩轮廓，100% 实心填充 + 可选柔和投影与外描边)
};

/// 是否为锥形尖尾闭合轮廓箭头（空心锥形 / 实心锥形）
inline constexpr bool isTaperedArrowStyle(ArrowStyle style) noexcept {
    return style == ArrowStyle::HollowTapered || style == ArrowStyle::SolidTapered;
}

/// 截图标注逻辑/物理 DPI 换算单一事实源 (SSOT)：
///   - UI 工具栏、滑块与 config.json 始终保存 DPI 无关的逻辑 DIP 值；
///   - 画布渲染与命中测试按元素捕获时的 dpiScale 等比映射为物理像素，100% 屏为 1:1，150%/200% 屏等比饱满清晰。
inline constexpr float kDefaultTextLogicalFontSize = 22.0f;

inline float resolveElementDpiScale(float dpiScale) noexcept {
    return std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
}

inline float resolvePhysicalStrokeWidth(float logicalThickness, float dpiScale, float minPx = 1.0f) noexcept {
    return (std::max)(minPx, logicalThickness * resolveElementDpiScale(dpiScale));
}

inline float resolveLogicalFontSizeFromPhysical(float physicalFontSize, float dpiScale) noexcept {
    const float eff = resolveElementDpiScale(dpiScale);
    return std::clamp(physicalFontSize / eff, 10.0f, 144.0f);
}

inline float resolvePhysicalFontSizeFromLogical(float logicalFontSize, float dpiScale) noexcept {
    const float eff = resolveElementDpiScale(dpiScale);
    return std::clamp(logicalFontSize, 10.0f, 144.0f) * eff;
}

/// 局部放大镜引出线样式（对标 Nature / CVPR / ISO 工程图谱四大经典范式）
enum class MagnifierCalloutStyle {
    TangentFrustum = 0, // 学术双外切线 (CVPR / Nature: 源取景细框 + 中心微十字 + 两条外切展开细线，中间 100% 透明)
    ElbowLeader = 1,    // 工程 135° 折线 (Nature / Cell 图谱: 源取景细框 + 中心微十字 + 45°斜线转水平折线)
    DashedDirect = 2,   // ISO 精密虚线 (默认方案: 精密虚线取景框 + 中心微十字 + 细虚线直连)
    CenterPointer = 3,  // 单轴直指中心 (极简指针: 无源外框，单根细线 + 微箭头直指被放大中心靶点)
    COUNT = 4
};

/// 线条起点/终点独立端点样式 (对标 PixPin 10 种端点系统)
enum class LineCapStyle {
    None = 0,           // 1. 无端点
    OpenArrow = 1,      // 2. 细线开角箭头
    SolidTriangle = 2,  // 3. 实心平底三角箭头
    HollowTriangle = 3, // 4. 空心三角箭头 (内部镂空，主线在底边截断)
    StealthArrow = 4,   // 5. 燕尾内凹实心箭头
    SolidCircle = 5,    // 6. 实心圆点
    HollowCircle = 6,   // 7. 空心圆环 (内部镂空，主线在外缘截断)
    SolidDiamond = 7,   // 8. 实心菱形
    HollowDiamond = 8,  // 9. 空心菱形 (内部镂空，主线在顶点截断)
    BarStop = 9         // 10. T型垂直截止线
};

/// 序号标号形状
enum class NumberBadgeShape {
    Circle = 0,       // 经典圆圈标号
    RoundedSquare = 1 // 现代方角微晶胶囊
};

/// 颜色预设
struct MarkupColor {
    uint8_t r, g, b, a;

    cv::Scalar toCvScalar() const { return cv::Scalar(b, g, r, a); }

    static MarkupColor Red()    { return {244, 63, 94, 255}; }   // #F43F5E 珊瑚红
    static MarkupColor Orange() { return {245, 158, 11, 255}; }  // #F59E0B 曜石橙
    static MarkupColor Yellow() { return {234, 179, 8, 255}; }   // #EAB308 明快黄
    static MarkupColor Green()  { return {16, 185, 129, 255}; }  // #10B981 薄荷绿
    static MarkupColor Blue()   { return {59, 130, 246, 255}; }  // #3B82F6 科技蓝
    static MarkupColor Black()  { return {30, 41, 59, 255}; }    // #1E293B 极客黑
    static MarkupColor White()  { return {255, 255, 255, 255}; } // #FFFFFF 纯白
    static MarkupColor Purple() { return {139, 92, 246, 255}; }
    static MarkupColor Auto()   { return {0, 0, 0, 0}; }          // 0 Alpha 代表自适应反色/高对比

    bool operator==(const MarkupColor& other) const {
        return r == other.r && g == other.g && b == other.b && a == other.a;
    }
    bool operator!=(const MarkupColor& other) const {
        return !(*this == other);
    }
    bool isAuto() const { return a == 0; }
};

/// 采样画布指定矩形区域的平均感知亮度 (0.0f ~ 1.0f，支持 BGR/BGRA，自动裁剪越界区域)
float sampleCanvasRegionLuminance(const cv::Mat& canvas, const cv::Rect& roiRect);

/// 根据文字颜色与背景亮度计算高反差自适应文字描边颜色 (Auto 模式)
MarkupColor computeAdaptiveTextOutlineColor(const MarkupColor& textColor, float bgLuminance);

/// 解析最终应用的文字描边颜色（支持显式指定描边色、自定义填充底色反色或 Auto 背景感知自适应反色）
MarkupColor resolveTextOutlineColor(const MarkupColor& textColor,
                                    const MarkupColor& outlineColor,
                                    const cv::Mat& canvas,
                                    const cv::Rect& textRect,
                                    bool withBackdrop = false,
                                    bool hasCustomFill = false,
                                    const MarkupColor& customFillColor = MarkupColor::Auto());


enum class HitArea {
    None = -1,
    Body = 0,
    LT = 1, T = 2, RT = 3, R = 4, RB = 5, B = 6, LB = 7, L = 8,
    CornerRadius = 9,
    FocusSource = 10,
    LensOffset = 11,
    TextMoveBorder = 12,
    Rotate = 13,
    VertexBase = 100
};

constexpr bool isVertexHitArea(HitArea area) noexcept {
    return static_cast<int>(area) >= static_cast<int>(HitArea::VertexBase);
}

constexpr size_t vertexIndexFromHitArea(HitArea area) noexcept {
    return isVertexHitArea(area)
        ? static_cast<size_t>(static_cast<int>(area) - static_cast<int>(HitArea::VertexBase))
        : 0u;
}

constexpr HitArea makeVertexHitArea(size_t index) noexcept {
    return static_cast<HitArea>(static_cast<int>(HitArea::VertexBase) + static_cast<int>(index));
}

struct MarkupElement;

struct HitResult {
    MarkupElement* element = nullptr;
    HitArea area = HitArea::None;
};

/// 标注元素基类
struct MarkupElement {
    MarkupTool tool;
    MarkupColor color = MarkupColor::Red();
    float thickness = 2.0f;
    LineStyle lineStyle = LineStyle::Solid;
    bool fill = false;
    float cornerRadius = 0.0f;
    ArrowStyle arrowStyle = ArrowStyle::Tech;
    bool smoothCurve = false;
    bool isMultiPoint = false;
    bool hasCustomCaps = false;
    LineCapStyle startCap = LineCapStyle::None;
    LineCapStyle endCap = LineCapStyle::StealthArrow;

    // 起点/终点（矩形/箭头/椭圆用）
    cv::Point startPt{0, 0};
    cv::Point endPt{0, 0};

    // 绕局部包围盒几何中心顺时针旋转角度（度，范围 (-180, 180]，0.0f 走零开销快路径）
    float rotationDeg = 0.0f;

    // 画笔轨迹点
    std::vector<cv::Point> penPoints;

    // 多行流式文字批注跨度集合（非空时表示紧贴每行文字边界的原子荧光笔/波浪线/直线图元）
    std::vector<cv::Rect> textSpans;

    // 文本内容与四通道高定样式体系（字色 / 描边 / 矩形外框 / 背景填充 + 字体 / 粗斜下划线 / 对齐 / 阴影 / 曲线文字）
    std::string text;
    float fontSize = 16.0f;
    std::string fontFamily;           // UTF-8 字体家族名（空串使用全局默认无衬线回退栈）
    bool fontBold = true;             // 粗体（默认开启，保证标注文字饱满清晰）
    bool fontItalic = false;          // 斜体
    bool fontUnderline = false;       // 下划线
    TextAlign textAlign = TextAlign::Left; // 多行水平对齐方式
    float textMaxWidth = 0.0f;        // 文本框最大可用外框像素宽度（<= 0.0f 不限宽；> 0.0f 自动软换行）
    bool hasCustomTextWidth = false;  // true=用户手动拖左右边手柄设定了独立宽度（移动/渲染不再强行重置）
    float customTextBoxHeight = 0.0f; // > 0.0f=用户手动拖上下边手柄设定的独立外框高度
    cv::Size textRenderSize{0, 0};    // 记录最后一次渲染的文本尺寸，用于包围盒
    bool textOutline = false;      // 文字/图形是否描边 (初始默认不开启，保持清爽通透)
    MarkupColor textOutlineColor{0, 0, 0, 0}; // 描边/边框颜色: a == 0 为自适应高对比描边，其他为固定颜色
    float outlineThickness = 2.0f; // 边框/描边粗细 (0.0f ~ 12.0f; <= 0.05f 表示无边框)
    bool hasCustomOutline = false; // 是否显式设置过独立边框粗细或边框颜色
    bool textBoxBorder = false;    // 文字矩形外框开关（完全独立于矩形工具边框，支持红框+白底+黑字等任意组合）
    MarkupColor textBoxBorderColor = MarkupColor::Red(); // 文字外框颜色
    float textBoxBorderWidth = 2.0f;                     // 文字外框线宽 (1.0f ~ 8.0f)
    LineStyle textBoxBorderStyle = LineStyle::Solid;     // 文字外框线型（Solid / Dashed / Dotted / DashDot）
    float textBoxCornerRadius = 6.0f;                    // 文字外框圆角半径 (0 / 4 / 8 / 12 px)
    bool textBoxFill = false;                            // 文字自定义背景底色开关
    MarkupColor textBoxFillColor = MarkupColor::White(); // 文字背景底色（纯白/淡黄便签/任意自定义色）
    bool textShadow = false;                             // 柔和微投影开关
    bool isCurvedText = false;                           // 曲线文字模式（4点三次贝塞尔 [P0,C1,C2,P3] 复用 penPoints）
    bool curvedTextShowPath = true;                      // 曲线文字是否绘制底线（false=拱形艺术字，true=曲线标注字）
    bool curvedTextShowEndDots = true;                   // 曲线底线两端是否绘制精美实心圆点
    LineStyle curvedTextPathStyle = LineStyle::DashDot;  // 曲线底线线型（Solid / Dashed / Dotted / DashDot）
    size_t textCaret = 0;          // 原地编辑光标位置 (UTF-16 码元索引)
    size_t textSelAnchor = 0;      // 原地编辑选区锚点 (UTF-16 码元索引)
    uint32_t textLastCaretTick = 0;// 最近一次移动光标/输入时间戳 (用于移动期间常亮不闪烁)

    // 序列号值与缩放
    int numberValue = 0;
    float dpiScale = 1.0f;
    float numberSizeScale = 0.0f; // >0 时覆盖旧整数 thickness 映射，支持 0.20x~3.00x 精细小点
    NumberBadgeShape numberShape = NumberBadgeShape::Circle;
    NumberFormat numberFormat = NumberFormat::Arabic;
    bool hideNumberLabel = false; // 是否隐藏编号文字（仅显示徽章圆点/圆角方点）
    bool hasLeaderArrow = false; // 是否带有引出指向箭头 (Numbered Step Callout)

    // 马赛克块大小
    int mosaicBlockSize = 12;

    // 放大镜倍率与半轴尺寸（默认正圆 rx == ry；支持独立拉宽/拉高为椭圆或宽幅圆角胶囊）
    float magnifierScale = 2.0f;
    int magnifierRadius = 60;
    int magnifierRadiusY = 0; // <= 0 时自动跟随 magnifierRadius 保持正圆
    MagnifierCalloutStyle magnifierCalloutStyle = MagnifierCalloutStyle::DashedDirect;

    int effectiveMagnifierRx() const noexcept {
        return (std::max)(20, magnifierRadius);
    }
    int effectiveMagnifierRy() const noexcept {
        return (magnifierRadiusY > 0) ? (std::max)(20, magnifierRadiusY) : effectiveMagnifierRx();
    }

    // 聚光灯参数
    float spotlightDimAlpha = 0.55f; // 暗化区域的不透明度 (默认 55%，弱化页面同时保留背景可读性)
    bool spotlightEllipse = true;    // true=椭圆区域, false=矩形/圆角矩形区域
    bool spotlightShowBorder = false;// 是否绘制聚光灯边缘高亮描边

    // 水印参数
    std::string watermarkText;        // 水印文字
    float watermarkOpacity = 0.15f;   // 水印透明度
    float watermarkAngle = -30.0f;    // 旋转角度（度）
    int watermarkSpacing = 120;       // 水印间距

    // 智能消除（Inpaint）参数
    int inpaintRadius = 5;            // 修复半径

    // 自由画笔涂抹掩码模式（适用于 Mosaic / Blur / Inpaint；false=传统矩形框，true=沿 penPoints + thickness 生成笔刷掩码）
    bool isFreehandMask = false;

    // 原位无痕改字（TextReplace）无损图元参数
    std::string replaceOriginalText;
    cv::Rect replaceSourceRect{0, 0, 0, 0};
    std::vector<cv::Rect> replaceCharBoxes;
    int replaceFontClass = 0;         // 0=UiSans, 1=Monospace, 2=Serif
    int replaceFontWeight = 400;      // 400 / 500 / 600 / 700
    float replaceOffsetX = 0.0f;
    float replaceOffsetY = 0.0f;
    int replaceBgMode = 0;            // 0=Auto, 1=CleanPlane, 2=AiInpaint
    bool replaceStyleInitialized = false;
    bool replaceReflowRight = false;  // 改长时自动将同行右侧原图文字无损顺延让位
    cv::Rect replaceRightTailRect{0, 0, 0, 0};
    mutable cv::Rect replaceLastRenderRect{0, 0, 0, 0};

    uint32_t id = 0; // 唯一标识

    // 交互状态
    bool isActive = false;
    bool isEditing = false;

    virtual ~MarkupElement() = default;

    /// 判断当前标注图元是否支持任意角度无损旋转（方框/椭圆/文本/自由高亮/马赛克/模糊/聚光灯/消除）
    bool supportsRotation() const noexcept {
        switch (tool) {
            case MarkupTool::Rectangle:
            case MarkupTool::Ellipse:
            case MarkupTool::Spotlight:
                return true;
            case MarkupTool::Mosaic:
            case MarkupTool::Blur:
            case MarkupTool::Inpaint:
                return !isFreehandMask;
            case MarkupTool::Text:
                return !isCurvedText;
            case MarkupTool::Highlight:
                return textSpans.empty() && !isFreehandMask;
            default:
                return false;
        }
    }

    /// 判断当前标注图元是否支持内角圆角调节手柄（矩形框 / 非椭圆矩形聚光灯）
    bool supportsCornerRadiusHandles() const noexcept {
        return tool == MarkupTool::Rectangle ||
               (tool == MarkupTool::Spotlight && !spotlightEllipse);
    }

    /// 判断当前标注图元是否为无实心背景填充的空心几何形状（矩形/椭圆且未开启实心填充或填充 Alpha 为 0）
    [[nodiscard]] bool isHollowShape() const noexcept {
        return (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse) &&
               (!fill || color.a == 0);
    }

    cv::Rect getBoundingBox() const;
    HitArea hitTestEx(cv::Point pt, int padding = 5, float handleScale = 0.0f) const;
    bool hitTest(cv::Point pt, int padding = 5, float handleScale = 0.0f) const {
        return hitTestEx(pt, padding, handleScale) != HitArea::None;
    }
    void moveBy(int dx, int dy);
    void resize(int dx, int dy, HitArea handle);
    void resizeFromSnapshot(const MarkupElement& origin, int totalDx, int totalDy, HitArea handle);
};

/// 多态标注工具策略接口 (Polymorphic Tool Handler Interface)
class IMarkupToolHandler {
public:
    virtual ~IMarkupToolHandler() = default;
    virtual void render(cv::Mat& canvas, const MarkupElement& element) const = 0;
    virtual cv::Rect getBoundingBox(const MarkupElement& element) const = 0;
    virtual HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding) const = 0;
    /// 支持显式 UI 手柄缩放倍率的高分屏/长图缩放命中测试（默认委托给三参 hitTest）
    virtual HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding, float handleScale) const {
        (void)handleScale;
        return hitTest(element, pt, padding);
    }
    virtual void resize(MarkupElement& element, int dx, int dy, HitArea handle) const = 0;
    /// 基于拖拽起点快照与累计位移执行无累积漂移/无圆整侵蚀的缩放操作
    virtual void resizeFromSnapshot(const MarkupElement& origin, MarkupElement& element,
                                    int totalDx, int totalDy, HitArea handle) const;
    virtual void renderActiveHandles(cv::Mat& canvas, const MarkupElement& element) const = 0;
};

/// 8 方向控制手柄几何与命中管理引擎 (Single-Responsibility Handle Geometry Engine)
class HandleGeometry {
public:
    static constexpr int kDefaultHandleHalfSize = 7;
    static constexpr int kDefaultMinBoxSize = 4;

    struct HandlePoint {
        cv::Point point;
        HitArea area;
    };

    /// 按元素 DPI 缩放倍率计算 8 方向控制柄命中半宽（保障高分屏下易抓握不费眼）
    static int scaledHandleHitHalfSize(float dpiScale, int padding = 0) noexcept;

    /// 按元素 DPI 缩放倍率计算控制柄视觉半宽（平方根温和放大，兼顾精致感与高分屏可辨识度）
    static int scaledHandleVisualHalfSize(float dpiScale, int baseHalfSize = 5) noexcept;

    /// 计算给定包围盒的 8 个手柄位置与对应 HitArea (LT, T, RT, R, RB, B, LB, L)
    static std::array<HandlePoint, 8> getBoxHandles(const cv::Rect& bbox);

    /// 对给定包围盒的 8 方向手柄进行命中测试 (优先角手柄，后边手柄)
    static HitArea hitTestHandles(const cv::Rect& bbox, cv::Point pt, int handleHalfSize = kDefaultHandleHalfSize);

    /// 支持任意角度旋转 OBB 的控制柄命中测试（优先级：顶/底棒棒糖旋转柄 -> 8 方向缩放柄 -> Figma 隐形外角旋转环带）
    static HitArea hitTestRotatedHandles(const cv::Rect& localBox, float rotationDeg, cv::Point pt,
                                         int handleHalfSize, float dpiScale, int canvasHeight = 0,
                                         bool enableRotateHandle = true);

    /// 在画布上统一渲染 8 方向激活手柄 (外圈纯白高反差 + 细边框 + 微晶阴影，与桌面质感完全对齐)
    static void renderBoxHandles(cv::Mat& canvas, const cv::Rect& bbox,
                                 const cv::Scalar& activeColor = cv::Scalar(255, 140, 0),
                                 int handleHalfSize = 5);

    /// 渲染支持旋转的 OBB 外框、8 方向手柄（或文本框圆点+胶囊双语义手柄）与顶部棒棒糖旋转柄
    static void renderRotatedBoxHandles(cv::Mat& canvas, const cv::Rect& localBox, float rotationDeg,
                                        const cv::Scalar& activeColor = cv::Scalar(255, 140, 0),
                                        int handleHalfSize = 5, float dpiScale = 1.0f,
                                        bool enableRotateHandle = true,
                                        bool textStyleHandles = false,
                                        bool isTextEditing = false);

    /// 圆形/椭圆类图元专属激活态轮廓：贴合椭圆微晶虚线环 + 4 象限圆柄（+ 可选旋转棒棒糖），告别外切蓝方框
    static void renderEllipseHandles(cv::Mat& canvas, const cv::Rect& localBox, float rotationDeg,
                                     const cv::Scalar& activeColor = cv::Scalar(246, 130, 59),
                                     int handleHalfSize = 5, float dpiScale = 1.0f,
                                     bool enableRotateHandle = true);

    /// 自由路径类图元（画笔/荧光笔/自由马赛克·模糊·消除）专属激活态轮廓：贴合路径微光虚线 + 两端圆锚点，0 矩形框
    static void renderFreehandPathHandles(cv::Mat& canvas, const std::vector<cv::Point>& pts,
                                          const cv::Scalar& activeColor = cv::Scalar(246, 130, 59),
                                          int handleHalfSize = 5, float dpiScale = 1.0f);

    /// 计算 8 方向手柄拖拽后的包围盒几何，保证尺寸不低于 minW / minH
    static cv::Rect computeResizedRect(const cv::Rect& originalRect, int dx, int dy, HitArea handle,
                                       int minW = kDefaultMinBoxSize, int minH = kDefaultMinBoxSize);

    /// 计算 8 方向手柄在鼠标微移 (dx, dy) 下的标量伸缩分量 (统一用于文字、放大镜等等比缩放图元)
    static int computeScalarDelta(int dx, int dy, HitArea handle);

    /// 计算在尺寸增量 (dW, dH) 下，根据被拖拽手柄保持对应锚点边/中心不动的新左上角坐标 (多态等比图元通用)
    static cv::Point computeAnchoredOrigin(const cv::Point& currentOrigin, int dW, int dH, HitArea handle);
};

/// 通用包围盒标注工具基类 (Default Bounding Box Tool Handler Base)
class DefaultBoxHandler : public IMarkupToolHandler {
public:
    using IMarkupToolHandler::hitTest;
    cv::Rect getBoundingBox(const MarkupElement& element) const override;
    HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding) const override;
    void resize(MarkupElement& element, int dx, int dy, HitArea handle) const override;
    void renderActiveHandles(cv::Mat& canvas, const MarkupElement& element) const override;

protected:
    /// 辅助方法：统一对手柄进行命中测试
    HitArea hitTestHandles(const MarkupElement& element, cv::Point pt, int padding) const;
};

/// 标注工具单例注册表 (Open-Closed Extensible Tool Registry)
class MarkupToolRegistry {
public:
    static MarkupToolRegistry& instance();
    void registerHandler(MarkupTool tool, std::shared_ptr<IMarkupToolHandler> handler);
    const IMarkupToolHandler* getHandler(MarkupTool tool) const;

private:
    MarkupToolRegistry();
    std::unordered_map<MarkupTool, std::shared_ptr<IMarkupToolHandler>> m_handlers;
};

/// 标注引擎
class MarkupEngine {
public:
    static constexpr size_t kMaxUndoSteps = 50;

    /// 轻量级全矢量状态快照（仅含图元几何/样式元数据与序号进度，零整图拷贝）
    struct MarkupSnapshot {
        std::vector<MarkupElement> elements;
        std::array<int, static_cast<size_t>(NumberFormat::COUNT)> nextNumbers = {1, 1, 1, 1, 1};
    };

    MarkupEngine() = default;

    /// 设置底图（截图原图）。会清空所有标注与撤销栈（用于全新选区）。
    void setBaseImage(const cv::Mat& image);

    /// 仅替换底图，保留现有标注与撤销栈（用于选区二次调整后重裁底图）。
    void updateBaseImage(const cv::Mat& image);

    /// 平移所有标注（含撤销/重做栈）。用于选区移动/缩放时让标注跟随屏幕内容。
    void translateAll(int dx, int dy);

    /// 获取当前合成图（底图 + 所有标注）
    /// @param includeActiveHandles 是否绘制激活手柄 (预览传 true，复制/保存传 false 避免污染图片)
    /// @param interactivePreview 是否处于高频交互拖拽/缩放预览期（智能消除自动切换 1~4ms 极速 LOD）
    cv::Mat getCompositeImage(bool includeActiveHandles = false, bool interactivePreview = false) const;

    /// 判断指定标注元素是否支持 GPU 硬件直通拖拽精灵快路径（零整图重绘 120FPS 丝滑平移）
    static bool isElementSpriteDraggable(const MarkupElement& elem) noexcept;

    /// 获取排除指定元素后的静态合成底图（供 GPU 拖拽精灵底图纹理缓存复用）
    cv::Mat getCompositeImageExcluding(uint32_t excludeId,
                                       bool includeActiveHandles = false,
                                       bool interactivePreview = false) const;

    /// 将单个前景元素（及可选激活手柄）烘焙为紧凑透明预乘 BGRA 局部纹理（供 D2D GPU 硬件平移直通绘制）
    cv::Mat renderElementToTransparentPatch(const MarkupElement& elem,
                                            bool includeActiveHandles,
                                            cv::Rect& outDocBounds) const;

    /// 注册后台异步精修就绪唤醒回调（例如 MI-GAN AI 精修完成通知覆盖层重绘）
    void setAsyncRefineCallback(std::function<void()> cb) { m_asyncRefineCallback = std::move(cb); }

    /// 清空滤镜 ROI 缓存与底图前缀缓存（后台异步精修就绪后触发无闪烁升级替换）
    void invalidateFilterAndUnderlayCache() const;

    /// 查询当前是否包含智能消除元素（用于确认导出前按需短等待后台 AI 精修落袋）
    bool hasInpaintElements() const noexcept;

    /// 查询与获取底图信息
    bool hasBaseImage() const noexcept { return !m_baseImage.empty(); }
    const cv::Mat& getBaseImage() const noexcept { return m_baseImage; }
    int baseWidth() const noexcept { return m_baseImage.cols; }
    int baseHeight() const noexcept { return m_baseImage.rows; }

    // ── 事务快照与无损序列化 ─────────────────────────────────────────────

    /// 捕获当前完整矢量快照（不修改撤销栈）
    MarkupSnapshot captureSnapshot() const;

    /// 在修改已有图元样式/几何前压入当前状态快照（支持最多 kMaxUndoSteps 步撤销）
    void pushUndoSnapshot();

    /// 提交外部预先捕获的事前快照（如拖拽平移/缩放结束后确认发生了实质位移再提交）
    void commitUndoSnapshot(MarkupSnapshot&& beforeState);

    /// 判断两组矢量图元状态在几何与样式上是否完全等价
    static bool elementsEquivalent(const std::vector<MarkupElement>& a,
                                   const std::vector<MarkupElement>& b) noexcept;
    static bool elementEquivalent(const MarkupElement& a, const MarkupElement& b) noexcept;

    /// 导出干净的矢量图元副本列表（剥离临时选中/编辑态，用于贴图二次无损标注）
    std::vector<MarkupElement> exportElements() const;

    /// 导入既有矢量图元列表并重建序号状态（清空历史撤销栈，作为新的二次编辑起点）
    void importElements(const std::vector<MarkupElement>& elems);

    // ── 元素操作 ─────────────────────────────────────────────────────────

    /// 添加标注元素
    MarkupElement* addElement(std::unique_ptr<MarkupElement> element);

    /// 撤销上一步标注事务（增/删/改/移/清全支持）
    bool undo();

    /// 重做下一步标注事务
    bool redo();

    /// UI affordances must be able to report these without attempting a
    /// mutation. This keeps disabled toolbar and UIA state truthful.
    bool canUndo() const noexcept { return !m_undoHistory.empty(); }
    bool canRedo() const noexcept { return !m_redoHistory.empty(); }

    /// 硬重置清除所有标注与撤销/重做栈（用于新选区会话初始化或取消选区）
    void clearAll();

    /// 退出截图会话时彻底释放底图矩阵、底层合成缓存与滤镜 ROI 缓存（冷路径内存回收）
    void resetSession();

    /// 可撤销地清空当前所有标注（用于工具栏 Clear 按钮与清空快捷键，支持 Ctrl+Z 一键恢复）
    bool clearElementsUndoable();

    /// 获取当前标注数量
    size_t elementCount() const { return m_elements.size(); }

    /// 获取所有图元元素列表
    const std::vector<std::unique_ptr<MarkupElement>>& elements() const noexcept { return m_elements; }

    /// 是否存在任何标注（含撤销/重做栈中可恢复的标注状态）
    bool hasAnyMarkup() const {
        return !m_elements.empty() || !m_undoHistory.empty() || !m_redoHistory.empty();
    }

    /// 删除指定元素
    void removeElement(uint32_t id);

    /// 获取位于某点的元素及其命中区域（倒序查找，即最顶层的元素）
    HitResult getElementAtEx(cv::Point pt, int padding = 5, float handleScale = 0.0f) const;

    /// 获取位于某点的元素
    MarkupElement* getElementAt(cv::Point pt, int padding = 5, float handleScale = 0.0f) const {
        return getElementAtEx(pt, padding, handleScale).element;
    }

    /// 判断点是否落在无填充空心矩形/椭圆的边框轮廓带上（排除透明内部，供双击穿透复用）
    [[nodiscard]] static bool isPointOnHollowShapeBorder(
        const MarkupElement& elem, cv::Point pt, int padding = 5) noexcept {
        if (!elem.isHollowShape()) {
            return false;
        }
        const cv::Rect bbox = elem.getBoundingBox();
        if (bbox.width <= 0 || bbox.height <= 0) {
            return false;
        }
        const float cx = static_cast<float>(bbox.x) + static_cast<float>(bbox.width) * 0.5f;
        const float cy = static_cast<float>(bbox.y) + static_cast<float>(bbox.height) * 0.5f;
        float lx = static_cast<float>(pt.x);
        float ly = static_cast<float>(pt.y);
        if (std::abs(elem.rotationDeg) > 0.05f) {
            const float rad = -elem.rotationDeg * (3.14159265358979323846f / 180.0f);
            const float c = std::cos(rad);
            const float s = std::sin(rad);
            const float dx = lx - cx;
            const float dy = ly - cy;
            lx = cx + dx * c - dy * s;
            ly = cy + dx * s + dy * c;
        }
        const float physThick = resolvePhysicalStrokeWidth(elem.thickness, elem.dpiScale, 1.0f);
        const int p = (std::max)(padding, (std::max)(6, static_cast<int>(std::ceil(physThick * 0.5f)) + 4));

        if (elem.tool == MarkupTool::Rectangle) {
            const cv::Point localPt(static_cast<int>(std::lround(lx)), static_cast<int>(std::lround(ly)));
            const cv::Rect outer(bbox.x - p, bbox.y - p, bbox.width + p * 2, bbox.height + p * 2);
            const cv::Rect inner(bbox.x + p, bbox.y + p,
                                 (std::max)(0, bbox.width - p * 2),
                                 (std::max)(0, bbox.height - p * 2));
            return outer.contains(localPt) && !inner.contains(localPt);
        }

        const double rx = static_cast<double>(bbox.width) * 0.5;
        const double ry = static_cast<double>(bbox.height) * 0.5;
        if (rx < 1e-4 || ry < 1e-4) {
            return false;
        }
        const double nx = (static_cast<double>(lx) - static_cast<double>(cx)) / rx;
        const double ny = (static_cast<double>(ly) - static_cast<double>(cy)) / ry;
        const double distNorm = std::sqrt(nx * nx + ny * ny);
        const double minR = (std::min)(rx, ry);
        const double tol = static_cast<double>(p) / minR;
        return std::abs(distNorm - 1.0) <= tol;
    }

    /// 面向双击语义的单个图元命中测试：
    /// - 空心矩形/椭圆命中控制手柄（8 向缩放/圆角/旋转）或边框轮廓带 -> 返回对应 HitArea；
    /// - 落在空心矩形/椭圆透明内部 -> 返回 HitArea::None，使其穿透到底层元素或选区空白区；
    /// - 实心填充形状、文本框及其他所有图元 -> 与标准 hitTestEx 100% 一致（不改变普通左键拖拽行为）。
    [[nodiscard]] static HitArea hitTestElementForDoubleClick(
        const MarkupElement& elem, cv::Point pt, int padding = 5, float handleScale = 0.0f) {
        const HitArea area = elem.hitTestEx(pt, padding, handleScale);
        if (area == HitArea::None) {
            return HitArea::None;
        }
        if (area == HitArea::Body && elem.isHollowShape()) {
            return isPointOnHollowShapeBorder(elem, pt, padding) ? HitArea::Body : HitArea::None;
        }
        return area;
    }

    /// 面向双击语义的画布倒序命中测试（空心形状透明内部自动穿透至下层元素，并支持跳过第一击待回滚的幽灵微点图元）
    [[nodiscard]] HitResult getElementAtForDoubleClick(
        cv::Point pt, int padding = 5, float handleScale = 0.0f, uint32_t ignoreElementId = 0) const {
        for (auto it = m_elements.rbegin(); it != m_elements.rend(); ++it) {
            if (!*it) continue;
            if (ignoreElementId != 0 && (*it)->id == ignoreElementId) continue;
            const HitArea area = hitTestElementForDoubleClick(**it, pt, padding, handleScale);
            if (area != HitArea::None) {
                return { it->get(), area };
            }
        }
        return { nullptr, HitArea::None };
    }

    /// 获取指定 ID 的元素
    MarkupElement* getElementById(uint32_t id) const;

    // ── 工具快捷方法 ─────────────────────────────────────────────────────

    /// 画矩形
    MarkupElement* drawRectangle(cv::Point p1, cv::Point p2, MarkupColor color, float thickness = 2.0f);

    /// 画直线 (Snipaste / PixPin 核心标注)
    MarkupElement* drawLine(cv::Point p1, cv::Point p2, MarkupColor color, float thickness = 2.0f, LineStyle style = LineStyle::Solid);

    /// 画多点折线或美感向心平滑曲线 (支持任意 >= 2 个锚点及折线/曲线无损互切)
    MarkupElement* drawPolyline(const std::vector<cv::Point>& points, MarkupColor color, float thickness = 2.0f,
                                LineStyle style = LineStyle::Solid, bool smoothCurve = false);

    /// 画箭头
    MarkupElement* drawArrow(cv::Point from, cv::Point to, MarkupColor color, float thickness = 2.0f);

    /// 画椭圆
    MarkupElement* drawEllipse(cv::Point p1, cv::Point p2, MarkupColor color, float thickness = 2.0f);

    /// 画笔自由绘制
    MarkupElement* drawPenStroke(const std::vector<cv::Point>& points, MarkupColor color, float thickness = 2.0f);

    /// 高亮（半透明矩形）
    MarkupElement* drawHighlight(cv::Point p1, cv::Point p2, MarkupColor color);

    /// 自由手绘荧光笔（平滑正片叠底色带，告别生硬矩形块）
    MarkupElement* drawFreehandHighlight(const std::vector<cv::Point>& points, MarkupColor color, float thickness = 16.0f);

    /// 选中文字多行跨度荧光笔（原子图元，单次 Ctrl+Z 整段撤销）
    MarkupElement* drawTextHighlightSpans(const std::vector<cv::Rect>& spans, MarkupColor color);

    /// 选中文字多行跨度下划线（支持 LineStyle::Wavy 波浪线与 LineStyle::Solid 直线）
    MarkupElement* drawTextUnderlineSpans(const std::vector<cv::Rect>& spans, MarkupColor color,
                                          LineStyle style = LineStyle::Solid, float thickness = 0.0f);

    /// 静态实时渲染辅助（供划选文字拖拽流式预览与正式图元渲染共享单一事实源）
    static void renderTextHighlightPreview(cv::Mat& canvas, const std::vector<cv::Rect>& spans, MarkupColor color);
    static void renderTextUnderlinePreview(cv::Mat& canvas, const std::vector<cv::Rect>& spans, MarkupColor color,
                                           LineStyle style, float thickness = 0.0f);

    /// 马赛克区域
    MarkupElement* applyMosaic(cv::Point p1, cv::Point p2, int blockSize = 12);

    /// 自由画笔涂抹马赛克（沿路径笔刷掩码复合）
    MarkupElement* applyFreehandMosaic(const std::vector<cv::Point>& points, float brushWidth, int blockSize = 12);

    /// 平滑高斯模糊区域
    MarkupElement* applyBlur(cv::Point p1, cv::Point p2, int kernelSize = 15);

    /// 自由画笔涂抹高斯模糊（沿路径笔刷掩码复合）
    MarkupElement* applyFreehandBlur(const std::vector<cv::Point>& points, float brushWidth, int kernelSize = 15);

    /// 添加文本
    MarkupElement* addText(cv::Point position, const std::string& text, MarkupColor color, float fontSize = 16.0f,
                           bool textOutline = false, MarkupColor outlineColor = MarkupColor::Auto());

    /// 添加序列号标记 (返回元素指针)
    MarkupElement* drawNumberMark(cv::Point position, MarkupColor color, float dpiScale = 1.0f,
                                  NumberBadgeShape shape = NumberBadgeShape::Circle,
                                  NumberFormat format = NumberFormat::Arabic,
                                  bool hideLabel = false);

    /// 添加序列号标记 (返回序号数值，保持向后兼容)
    int addNumberMark(cv::Point position, MarkupColor color, float dpiScale = 1.0f,
                      NumberBadgeShape shape = NumberBadgeShape::Circle,
                      NumberFormat format = NumberFormat::Arabic,
                      bool hideLabel = false);

    /// 添加放大镜
    MarkupElement* addMagnifier(cv::Point center, float scale = 2.0f, int radius = 60);

    /// 添加聚光灯（暗化选区外区域，突出选区内容）
    MarkupElement* addSpotlight(cv::Point p1, cv::Point p2, MarkupColor color, float dimAlpha = 0.55f, bool ellipse = true);

    /// 添加水印叠加（在选区内重复绘制旋转水印文字）
    MarkupElement* addWatermark(cv::Point p1, cv::Point p2, const std::string& text, float opacity = 0.15f, float angle = -30.0f);

    /// 智能消除（利用 cv::inpaint 重建选区背景）
    MarkupElement* applyInpaint(cv::Point p1, cv::Point p2, int radius = 5);

    /// 自由画笔涂抹智能消除（直接将笔刷掩码送入 MarkupInpaintPipeline）
    MarkupElement* applyFreehandInpaint(const std::vector<cv::Point>& points, float brushWidth, int radius = 5);

    /// 全标注智能橡皮擦：
    ///   - 自由路径（画笔 / 自由高亮 / 自由涂抹马赛克·模糊·智能消除）：像素级局部无损劈断为独立子路径；
    ///   - 几何与对象标注（矩形 / 椭圆 / 直线 / 箭头 / 文字 / 序号 / 放大镜 / 聚光灯 / 水印 / 矩形滤镜 / 原位改字）：命中即整元移除（空心框仅命中边框，中心不误删）。
    /// @param recordUndo true=自动压入单次撤销快照；false=由外部拖动结束后合并单次 commitUndoSnapshot
    /// @return 是否产生了路径拆分或图元移除
    bool eraseAtPoint(cv::Point2f pt, float radius, bool recordUndo = true);

    /// 获取指定制式的当前待标序列号（5 种制式各自维护完全独立的递增序列）
    int currentNumber(NumberFormat format = NumberFormat::Arabic) const noexcept;

    /// 重置指定制式的序列号起始值 (默认为 1)
    void resetNumber(int start = 1, NumberFormat format = NumberFormat::Arabic) noexcept;

    /// 重置全部 5 种制式的序列号回初始值 1
    void resetAllNumbers() noexcept;

    /// 渲染单个元素到图像上
    void renderElement(cv::Mat& canvas, const MarkupElement& element, bool includeActiveHandles = false) const;

    /// 渲染所有元素
    void renderAll(cv::Mat& canvas, bool includeActiveHandles = false) const;

private:
    struct FilterRoiCacheEntry {
        MarkupTool tool = MarkupTool::Mosaic;
        cv::Rect dstRoi;
        cv::Rect localBox;
        float rotationDeg = 0.0f;
        int paramValue = 0;
        int channels = 0;
        uint64_t inputChecksum = 0;
        uint8_t qualityTier = 1;
        bool isFreehandMask = false;
        size_t pointCount = 0;
        uint64_t pointsHash = 0;
        float brushThickness = 0.0f;
        cv::Mat resultPatch;
    };

    static constexpr size_t numberFormatSlot(NumberFormat format) noexcept {
        const int idx = static_cast<int>(format);
        return (idx >= 0 && idx < static_cast<int>(NumberFormat::COUNT))
            ? static_cast<size_t>(idx)
            : 0u;
    }
    void recalculateNextNumbers() noexcept;
    void restoreSnapshot(const MarkupSnapshot& snapshot);
    void renderFilterElementCached(cv::Mat& canvas, const MarkupElement& elem) const;
    void renderSubset(cv::Mat& canvas, size_t count, bool includeActiveHandles, uint32_t excludeId = 0) const;

    cv::Mat m_baseImage;                                    // 底图
    std::vector<std::unique_ptr<MarkupElement>> m_elements; // 当前标注元素
    std::deque<MarkupSnapshot> m_undoHistory;               // 撤销快照栈 (上限 kMaxUndoSteps)
    std::deque<MarkupSnapshot> m_redoHistory;               // 重做快照栈 (上限 kMaxUndoSteps)
    std::array<int, static_cast<size_t>(NumberFormat::COUNT)> m_nextNumbers = {1, 1, 1, 1, 1}; // 各制式独立序列号

    uint64_t m_baseRevision = 1;
    mutable std::unordered_map<uint32_t, FilterRoiCacheEntry> m_filterRoiCache;
    mutable cv::Mat m_underlayCache;
    mutable uint64_t m_underlayBaseRev = 0;
    mutable std::vector<MarkupElement> m_underlayElements;
    mutable bool m_interactivePreview = false;
    std::function<void()> m_asyncRefineCallback;
};

}  // namespace tools3000::capture
