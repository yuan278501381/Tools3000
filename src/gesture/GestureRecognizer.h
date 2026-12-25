#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// GestureRecognizer — 手势识别算法
//
// 核心算法: 方向编码法
//   1. 将鼠标轨迹实时分解为方向段 (U/D/L/R/UL/UR/DL/DR)
//   2. 每个方向段必须满足最小移动距离（防抖）
//   3. 角度容差 ±22.5° 范围内归类为同一方向
//   4. 最终生成方向编码字符串 (如 "L-U-R") 进行匹配
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_GESTURERECOGNIZER_H
#define TOOLS3000_GESTURE_GESTURERECOGNIZER_H

#include "core/commands/BuiltinCommandBus.h"
#include "gesture/GestureScaleInvariantGeometry.h"

#include <array>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>
#include <cmath>
#include <optional>

namespace tools3000::gesture {

/// 八方向枚举
enum class Direction : uint8_t {
    None = 0,
    Up,         // ↑
    Down,       // ↓
    Left,       // ←
    Right,      // →
    UpLeft,     // ↖
    UpRight,    // ↗
    DownLeft,   // ↙
    DownRight   // ↘
};

using DirectionCodeBits = uint64_t;

/// 将最多 15 段方向序列高效打包为单个 64 位无符号整数
/// [bit 0..3]: 段数 count (0~15)
/// [bit 4..7]: 段 0 方向 (Direction 0~8)
/// [bit 8..11]: 段 1 方向
/// ...
inline DirectionCodeBits packDirections(const std::vector<Direction>& dirs) noexcept {
    if (dirs.empty()) return 0;
    const size_t count = (std::min)(dirs.size(), size_t(15));
    DirectionCodeBits bits = static_cast<DirectionCodeBits>(count & 0x0F);
    for (size_t i = 0; i < count; ++i) {
        bits |= (static_cast<DirectionCodeBits>(dirs[i]) & 0x0F) << (4 * (i + 1));
    }
    return bits;
}

inline std::vector<Direction> unpackDirections(DirectionCodeBits bits) {
    std::vector<Direction> dirs;
    const size_t count = bits & 0x0F;
    dirs.reserve(count);
    for (size_t i = 0; i < count; ++i) {
        dirs.push_back(static_cast<Direction>((bits >> (4 * (i + 1))) & 0x0F));
    }
    return dirs;
}

/// 方向 → 字符串编码
inline std::string directionToCode(Direction dir) {
    switch (dir) {
        case Direction::Up:        return "U";
        case Direction::Down:      return "D";
        case Direction::Left:      return "L";
        case Direction::Right:     return "R";
        case Direction::UpLeft:    return "UL";
        case Direction::UpRight:   return "UR";
        case Direction::DownLeft:  return "DL";
        case Direction::DownRight: return "DR";
        default:                   return "";
    }
}

/// 方向 → 显示用箭头符号
inline std::string directionToArrow(Direction dir) {
    switch (dir) {
        case Direction::Up:        return "↑";
        case Direction::Down:      return "↓";
        case Direction::Left:      return "←";
        case Direction::Right:     return "→";
        case Direction::UpLeft:    return "↖";
        case Direction::UpRight:   return "↗";
        case Direction::DownLeft:  return "↙";
        case Direction::DownRight: return "↘";
        default:                   return "";
    }
}

/// 方向序列 → 字符串编码 (如 "L-D")
inline std::string directionsToCode(const std::vector<Direction>& dirs) {
    std::string code;
    for (size_t i = 0; i < dirs.size(); ++i) {
        if (i > 0) code += "-";
        code += directionToCode(dirs[i]);
    }
    return code;
}

inline Direction tokenToDirection(std::string_view tok) noexcept {
    if (tok == "U") return Direction::Up;
    if (tok == "D") return Direction::Down;
    if (tok == "L") return Direction::Left;
    if (tok == "R") return Direction::Right;
    if (tok == "UL") return Direction::UpLeft;
    if (tok == "UR") return Direction::UpRight;
    if (tok == "DL") return Direction::DownLeft;
    if (tok == "DR") return Direction::DownRight;
    return Direction::None;
}

inline std::vector<Direction> codeToDirections(const std::string& code) {
    std::vector<Direction> out;
    size_t start = 0;
    while (start < code.size()) {
        const size_t dash = code.find('-', start);
        const std::string tok = code.substr(start, dash == std::string::npos ? std::string::npos : dash - start);
        const Direction dir = tokenToDirection(tok);
        if (dir != Direction::None) out.push_back(dir);
        if (dash == std::string::npos) break;
        start = dash + 1;
    }
    return out;
}

/// 方向序列 → 显示用箭头组合 (如 "←↓")
inline std::string directionsToArrowString(const std::vector<Direction>& dirs) {
    std::string result;
    for (const auto& dir : dirs) {
        result += directionToArrow(dir);
    }
    return result;
}

/// 单段对角编码在未单独映射时，等价于对应的直角两段（↘ ≈ ↓→）。
inline std::optional<std::string> expandSingleDiagonalCode(const std::string& code) {
    if (code == "DR") return std::string{"D-R"};
    if (code == "DL") return std::string{"D-L"};
    if (code == "UR") return std::string{"U-R"};
    if (code == "UL") return std::string{"U-L"};
    return std::nullopt;
}

/// 手势空间几何上下文（一等公民：正交携带轨迹的物理屏幕坐标包围盒与触发显示器 DPI 缩放因子）
struct GestureSpatialContext {
    RECT screenBounds{0, 0, 0, 0};
    double dpiScale = 1.0;

    constexpr bool hasValidScreenBounds() const noexcept {
        return screenBounds.right > screenBounds.left &&
               screenBounds.bottom > screenBounds.top;
    }
};

/// 从任意原始轨迹点零额外分配计算物理屏幕坐标包围盒 RECT（少于 2 点或退化无面积时返回空 RECT）
inline RECT computeTrackPointsScreenBounds(const std::vector<TrackPoint>& pts) noexcept {
    if (pts.size() < 2) {
        return RECT{0, 0, 0, 0};
    }
    int minX = pts[0].x;
    int maxX = pts[0].x;
    int minY = pts[0].y;
    int maxY = pts[0].y;
    for (size_t i = 1; i < pts.size(); ++i) {
        if (pts[i].x < minX) minX = pts[i].x;
        if (pts[i].x > maxX) maxX = pts[i].x;
        if (pts[i].y < minY) minY = pts[i].y;
        if (pts[i].y > maxY) maxY = pts[i].y;
    }
    return RECT{minX, minY, maxX, maxY};
}

/// 纯逻辑手势空间选区规范化策略（100% 离线可单测）：
/// - 若轨迹包围盒逻辑宽高任意一边小于 minEdgeDp（默认 44dp），返回 std::nullopt 以便下游优雅回退普通自由框选；
/// - 有效时四周施加温和安全外扩（默认 6dp）防止切边，并严格钳位至 virtualScreenBounds（兼容多屏负坐标）。
inline std::optional<RECT> normalizeGestureSpatialCaptureRect(
    RECT rawBounds,
    RECT virtualScreenBounds,
    double dpiScale,
    int minEdgeDp = tools3000::core::kDefaultGestureSpatialMinEdgeDp,
    int paddingDp = tools3000::core::kDefaultGestureSpatialScreenshotPaddingDp) noexcept {
    return tools3000::core::normalizeSpatialCaptureRect(
        rawBounds, virtualScreenBounds, dpiScale, minEdgeDp, paddingDp);
}

/// 活跃 Profile 识别上下文提示（零配置自适应 4 方向 / 8 方向边界）
struct ProfileRecognitionHints {
    uint8_t activeDiagonalMask = 0;  // bit0=UR, bit1=UL, bit2=DL, bit3=DR

    static constexpr uint8_t kBitUR = 1u << 0;
    static constexpr uint8_t kBitUL = 1u << 1;
    static constexpr uint8_t kBitDL = 1u << 2;
    static constexpr uint8_t kBitDR = 1u << 3;

    static constexpr uint8_t bitForDiagonal(Direction d) noexcept {
        switch (d) {
            case Direction::UpRight:   return kBitUR;
            case Direction::UpLeft:    return kBitUL;
            case Direction::DownLeft:  return kBitDL;
            case Direction::DownRight: return kBitDR;
            default:                   return 0;
        }
    }

    constexpr bool hasDiagonal(Direction d) const noexcept {
        return (activeDiagonalMask & bitForDiagonal(d)) != 0;
    }

    constexpr bool hasAnyDiagonal() const noexcept {
        return activeDiagonalMask != 0;
    }

    constexpr bool operator==(const ProfileRecognitionHints& other) const noexcept = default;
};

/// 单段直角结果若轨迹存在明显转角第二段，则升级为两段编码（安全网，不把斜线误升成 L）。
std::string refineCodeWithPath(const std::string& code,
                               const std::vector<TrackPoint>& pts,
                               int minSegmentDistance,
                               double dpiScale = 1.0,
                               ProfileRecognitionHints hints = {}) noexcept;

/// 判定 4 段方向序列是否为合法的正交闭合矩形循环（顺/逆时针 x 4 起笔角 = 8 种）
inline constexpr bool isClosedOrthoBoxDirections(
    Direction d0, Direction d1, Direction d2, Direction d3) noexcept {
    // 顺时针 4 种起笔角: R-D-L-U, D-L-U-R, L-U-R-D, U-R-D-L
    if ((d0 == Direction::Right && d1 == Direction::Down  && d2 == Direction::Left  && d3 == Direction::Up) ||
        (d0 == Direction::Down  && d1 == Direction::Left  && d2 == Direction::Up    && d3 == Direction::Right) ||
        (d0 == Direction::Left  && d1 == Direction::Up    && d2 == Direction::Right && d3 == Direction::Down) ||
        (d0 == Direction::Up    && d1 == Direction::Right && d2 == Direction::Down  && d3 == Direction::Left)) {
        return true;
    }
    // 逆时针 4 种起笔角: D-R-U-L, R-U-L-D, U-L-D-R, L-D-R-U
    if ((d0 == Direction::Down  && d1 == Direction::Right && d2 == Direction::Up    && d3 == Direction::Left) ||
        (d0 == Direction::Right && d1 == Direction::Up    && d2 == Direction::Left  && d3 == Direction::Down) ||
        (d0 == Direction::Up    && d1 == Direction::Left  && d2 == Direction::Down  && d3 == Direction::Right) ||
        (d0 == Direction::Left  && d1 == Direction::Down  && d2 == Direction::Right && d3 == Direction::Up)) {
        return true;
    }
    return false;
}

/// 单个预编译形状原型（折线 + 可选平滑圆弧）
struct CompiledShapePrototype {
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> normPoly{};
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> normArc{};
    double templateStraightness = 1.0;
    bool hasPoly = false;
    bool hasArc = false;
};

/// 预编译候选手势形状模板（Profile 变更时一次性构建，热路径零堆分配打分）
struct CompiledShapeTemplate {
    std::string code;
    std::string bareDirection;
    size_t segmentCount = 0;
    double templateAbsTurnDeg = 0.0;
    bool isClosedOrthoBox = false;
    std::array<CompiledShapePrototype, 4> prototypes{};
    size_t prototypeCount = 0;
};

/// 几何形状相似度匹配候选项
struct ShapeMatchCandidate {
    std::string code;          // 完整映射编码（如 "R-D-L"、"Middle+DR-UR"）
    std::string bareDirection; // 纯方向编码（如 "R-D-L"、"DR-UR"）
};

/// 预编译候选集为热路径零堆分配形状模板表
std::vector<CompiledShapeTemplate> compileGestureShapeTemplates(
    const std::vector<ShapeMatchCandidate>& candidates);

/// 几何形状相似度匹配结果
struct ShapeMatchResult {
    std::string code;
    int similarityPercent = 0; // 0..100
    std::string runnerUpCode;
    int runnerUpSimilarityPercent = 0;
};

/// 形状相似度匹配诊断信息（即使未达到阈值也会记录前两名得分，便于日志复盘）
struct ShapeMatchDiagnostics {
    std::string top1Code;
    int top1Percent = 0;
    std::string top2Code;
    int top2Percent = 0;
    bool rejectedByAmbiguity = false;
    bool skippedSingleSegmentCandidates = true;
};

/// 单个识别方向段的诊断元数据（仅在 finalize / 实时评估时构建）
struct RecognizedSegmentInfo {
    Direction dir = Direction::None;
    double length = 0.0;
    double angleDeg = 0.0;
};

/// 实时预览与松手共用评估快照（保障实时悬浮提示与最终执行 100% 同源）
struct LiveGestureEvaluation {
    std::string code;
    std::vector<Direction> directions;
    std::vector<RecognizedSegmentInfo> simplifiedSegments;
    bool refinedByPath = false;
};

/// 计算原始轨迹与规范方向编码（同时评估折线、平滑圆弧与非等长 L 原型）的方向敏感几何相似度 (0..100)
int computeGestureShapeSimilarity(const std::vector<TrackPoint>& rawPoints,
                                  const std::string& bareDirectionCode) noexcept;

/// 在预编译候选模板集中执行零堆分配几何形状匹配（热路径专用）
std::optional<ShapeMatchResult> matchBestCompiledGestureShape(
    const std::vector<TrackPoint>& rawPoints,
    const std::vector<CompiledShapeTemplate>& compiledTemplates,
    int thresholdPercent,
    int minSegmentDistance = 24,
    ShapeMatchDiagnostics* outDiagnostics = nullptr,
    double dpiScale = 1.0) noexcept;

/// 在多段候选集中寻找几何相似度最高且达到 thresholdPercent (50..100) 的手势；
/// 严格禁止多段轨迹通过形状兜底降维匹配单段直线手势 (U/D/L/R)；
/// thresholdPercent >= 100 时关闭形状兜底，返回 nullopt。
std::optional<ShapeMatchResult> matchBestGestureShape(
    const std::vector<TrackPoint>& rawPoints,
    const std::vector<ShapeMatchCandidate>& candidates,
    int thresholdPercent,
    int minSegmentDistance = 24,
    ShapeMatchDiagnostics* outDiagnostics = nullptr,
    double dpiScale = 1.0) noexcept;

/// 手势识别结果
struct GestureResult {
    std::string code;                                // 方向编码 (如 "L-U-R")
    std::vector<Direction> directions;               // 方向序列
    std::vector<TrackPoint> rawPoints;               // 原始轨迹点
    double totalDistance = 0.0;                      // 轨迹总长度（像素）
    std::vector<RecognizedSegmentInfo> rawSegments;        // 化简前原始段诊断
    std::vector<RecognizedSegmentInfo> simplifiedSegments; // 化简后段诊断
    bool refinedByPath = false;                      // 是否由单段路径转角补救升级
    RECT screenBounds{0, 0, 0, 0};                   // 轨迹精确物理屏幕坐标包围盒 (minX, minY, maxX, maxY)
    double dpiScale = 1.0;                           // 触发显示器 DPI 缩放因子
    int bboxWidth = 0;                               // 轨迹包围盒宽度（像素）
    int bboxHeight = 0;                              // 轨迹包围盒高度（像素）

    bool isValid() const { return !directions.empty(); }

    /// 判断轨迹是否围成有效二维物理屏幕包围盒
    constexpr bool hasValidScreenBounds() const noexcept {
        return screenBounds.right > screenBounds.left &&
               screenBounds.bottom > screenBounds.top;
    }

    /// 构造一等公民手势空间几何上下文
    constexpr GestureSpatialContext spatialContext() const noexcept {
        return GestureSpatialContext{screenBounds, dpiScale};
    }

    /// 人类可读的箭头表示
    std::string toArrowString() const {
        std::string result;
        for (const auto& dir : directions) {
            result += directionToArrow(dir);
        }
        return result;
    }

    /// 紧凑结构化诊断摘要（仅用于日志输出）
    std::string formatDiagnosticSummary() const;
};

/// 识别参数配置
struct RecognizerConfig {
    int minSegmentDistance   = 14;      // 最小方向段移动距离（96DPI 逻辑像素 dp，按 dpiScale 自动归一化）
    int samplingInterval     = 2;       // 采样间隔（96DPI 逻辑像素 dp）
    double angleToleranceDeg = 22.5;    // 基础角度容差；启用斜向映射时自动均衡 8 方向扇区
    int maxDirections        = 10;      // 最大方向段数量（超过视为无效手势）
    bool enableScribbleCancel = true;   // 是否开启快速乱晃/打圈反悔取消手势
    double dpiScale          = 1.0;     // 触发显示器 DPI 缩放因子 (dpi / 96.0，范围 1.0..4.0)
    ProfileRecognitionHints profileHints{}; // 当前活跃 Profile 斜向绑定上下文
};

class GestureRecognizer {
public:
    explicit GestureRecognizer(const RecognizerConfig& config = {});

    /// 重置识别器（新手势开始时调用）
    void reset();

    /// 添加轨迹点（鼠标移动时调用）
    void addPoint(int x, int y);

    /// 完成识别（鼠标释放时调用）
    /// @return 识别结果，如果轨迹太短或无效返回 nullopt
    std::optional<GestureResult> finalize();

    /// 获取当前实时评估结果（与 finalize() 共用同一套识别与精炼管线）
    const LiveGestureEvaluation& currentEvaluation() const;

    /// 获取当前已识别的方向序列（常引用返回，彻底消除 vector 堆分配拷贝）
    const std::vector<Direction>& currentDirections() const;

    /// 获取 64 位紧凑定长数值方向编码
    DirectionCodeBits currentPackedDirections() const noexcept;

    /// 检测当前轨迹是否属于乱晃/原地打圈反悔取消行为（超 maxDirections 永远强制作废）
    bool isScribbleCanceled() const;

    /// 获取当前轨迹点数量
    size_t pointCount() const { return m_points.size(); }

    /// 更新配置（变更影响分类的参数时自动失效缓存）
    void setConfig(const RecognizerConfig& config) {
        m_config = config;
        m_dirsDirty = true;
        m_hasCachedEval = false;
    }

    /// 异步 Profile 上下文到达时同步斜向感知提示；若提示变更且已采集轨迹点则轻量重放以保证全程同源
    void updateProfileHints(ProfileRecognitionHints hints);

    /// 有效 DPI 缩放系数（钳制至 [1.0, 4.0]）
    double effectiveDpiScale() const noexcept;

    /// 经 DPI 归一化后的物理最小段距离（兼顾 4K 缩放与历史大值平滑上限）
    double scaledMinSegmentDistancePx() const noexcept;

    /// 高阶手势方向段平滑与转弯圆弧折叠算法 (纯离散兼容入口)
    static std::vector<Direction> simplifyDirections(const std::vector<Direction>& raw);

    const std::vector<TrackPoint>& points() const { return m_points; }
    const RecognizerConfig& config() const { return m_config; }

    /// 返回贯穿全轨迹所有输入点（含高频采样在线降采样前后）的精确物理屏幕包围盒
    RECT rawScreenBounds() const noexcept {
        if (!m_hasBounds) {
            return RECT{0, 0, 0, 0};
        }
        return RECT{m_boundsMinX, m_boundsMinY, m_boundsMaxX, m_boundsMaxY};
    }

private:
    /// 计算两点之间的角度（弧度，0 = 正右，逆时针为正）
    static double calculateAngle(int x1, int y1, int x2, int y2);

    /// 角度 → 方向
    Direction angleToDirection(double angleRad) const;

    /// 计算两点之间的距离
    static double calculateDistance(int x1, int y1, int x2, int y2);

    /// 检查从拐点到当前点是否仍落在当前方向的扇区内。
    bool isAdvancing(Direction dir, const TrackPoint& peak, const TrackPoint& current) const noexcept;

    /// 当超长高采样率轨迹触及 kMaxPoints 上限时，原地执行保极值 2x 降采样并同步放大动态采样步长（零堆分配、不丢失尾段与包围盒）
    void compactPointsInPlace() noexcept;

    /// 处理累积的点，提取方向段
    void processPoints();

    static constexpr size_t kMaxPoints = 4096;

    RecognizerConfig m_config;
    std::vector<TrackPoint> m_points;              // 所有轨迹点 (预分配 4096 点 0 堆扩容)
    std::vector<Direction> m_directions;           // 已识别的方向段序列
    std::vector<double> m_segmentLengths;          // 与 m_directions 对齐的段长
    std::vector<TrackPoint> m_segmentDeltas;       // 与 m_directions 对齐的段起止净位移 (dx, dy)

    // 当前方向段的累积状态 (基于拐点检测模型)
    TrackPoint m_segmentStart{0, 0};               // 当前段起点
    TrackPoint m_peakPoint{0, 0};                  // 当前段沿前进方向的最远极值点 (拐点)
    Direction m_currentDirection = Direction::None; // 当前段方向
    bool m_hasSegmentStart = false;
    bool m_exceededMaxComplexity = false;          // 原始段数超极端保护上限时置真，视为无效/反悔手势
    double m_dynamicSampleScale = 1.0;             // 超长轨迹在线降采样倍率（1.0..16.0）
    bool m_hasBounds = false;
    int m_boundsMinX = 0;
    int m_boundsMaxX = 0;
    int m_boundsMinY = 0;
    int m_boundsMaxY = 0;

    // 增量式方向计算缓存（显式 bool 取代 -1 哨兵，彻底支持多屏负坐标）
    mutable bool m_dirsDirty = true;
    mutable bool m_hasCachedEval = false;
    mutable LiveGestureEvaluation m_cachedEval;
    mutable DirectionCodeBits m_cachedPackedDirections{0};
    mutable TrackPoint m_lastPeakPoint{0, 0};
    mutable TrackPoint m_lastEndPoint{0, 0};
};

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_GESTURERECOGNIZER_H
