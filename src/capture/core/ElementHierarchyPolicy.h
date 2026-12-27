#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ElementHierarchyPolicy.h — 截图 UI 元素探测层级策略与显著几何跃迁去重引擎 (SSOT)
//
// 职责 (零 COM/Win32 运行时依赖，100% 确定性纯算法，可直接离线高覆盖单测):
//   1. 规范化 UIA 控件语义分级（交互叶控件 / 文本 / 结构语义容器 / 通用网页容器）；
//   2. 彻底根治无名无硬边框中层网页容器被误杀的问题：保留全部合法中层语义区块，
//      仅过滤双轴极端溢出虚拟画布，将边框与命名降级为重合仲裁加分而非一刀切删除；
//   3. 显著几何跃迁去重算法：合并面积增长 < 12% 且宽高扩展均 < 8px 的套娃包装 div，
//      同时保留 >= 20px 的真实条带差（浏览器顶栏、任务栏）与关键窗口结构锚点；
//   4. 对数面积空间最远点优选裁剪：在 6~10 级上限内形成均匀可读的滚轮缩放阶梯。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_ELEMENTHIERARCHYPOLICY_H
#define TOOLS3000_CAPTURE_ELEMENTHIERARCHYPOLICY_H

#include "capture/core/WindowElementDetector.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <limits>
#include <string_view>
#include <vector>

namespace tools3000::capture {

namespace uia_control_type {
inline constexpr long kButton = 50000;
inline constexpr long kCalendar = 50001;
inline constexpr long kCheckBox = 50002;
inline constexpr long kComboBox = 50003;
inline constexpr long kEdit = 50004;
inline constexpr long kHyperlink = 50005;
inline constexpr long kImage = 50006;
inline constexpr long kListItem = 50007;
inline constexpr long kList = 50008;
inline constexpr long kMenu = 50009;
inline constexpr long kMenuBar = 50010;
inline constexpr long kMenuItem = 50011;
inline constexpr long kProgressBar = 50012;
inline constexpr long kRadioButton = 50013;
inline constexpr long kScrollBar = 50014;
inline constexpr long kSlider = 50015;
inline constexpr long kSpinner = 50016;
inline constexpr long kStatusBar = 50017;
inline constexpr long kTab = 50018;
inline constexpr long kTabItem = 50019;
inline constexpr long kText = 50020;
inline constexpr long kToolBar = 50021;
inline constexpr long kToolTip = 50022;
inline constexpr long kTree = 50023;
inline constexpr long kTreeItem = 50024;
inline constexpr long kCustom = 50025;
inline constexpr long kGroup = 50026;
inline constexpr long kThumb = 50027;
inline constexpr long kDataGrid = 50028;
inline constexpr long kDataItem = 50029;
inline constexpr long kDocument = 50030;
inline constexpr long kSplitButton = 50031;
inline constexpr long kWindow = 50032;
inline constexpr long kPane = 50033;
inline constexpr long kHeader = 50034;
inline constexpr long kHeaderItem = 50035;
inline constexpr long kTable = 50036;
inline constexpr long kTitleBar = 50037;
inline constexpr long kSeparator = 50038;
inline constexpr long kSemanticZoom = 50039;
inline constexpr long kAppBar = 50040;
} // namespace uia_control_type

// 几何过滤与显著跃迁去重核心常量（单一事实源）
inline constexpr int kHierarchyMinCandidateEdgePx = 10;
inline constexpr int kHierarchyNearSameEdgeTolPx = 3;
inline constexpr double kHierarchySignificantAreaGrowthRatio = 1.12;
inline constexpr int kHierarchySignificantEdgeExpandPx = 8;
inline constexpr double kHierarchyRedundantContainerAreaGrowthRatio = 1.15;
inline constexpr int kHierarchyRedundantContainerMaxEdgeDeltaPx = 10;
inline constexpr double kHierarchyOverlapIouForStepDedup = 0.80;
inline constexpr double kHierarchyStrongMergeIou = 0.94;
inline constexpr int kHierarchyDistinctBarEdgeDeltaPx = 20;
inline constexpr int kHierarchyDualAxisClipMinVisiblePct = 35;
inline constexpr std::size_t kHierarchyDefaultMaxLayers = 10;

// #403 标准区块默认粒度阈值（逻辑 DIP，自动按 DPI 缩放，仅决定默认停靠层，完整栈仍保留供滚轮下钻）
inline constexpr float kStandardMinBlockWidthDip = 56.0f;
inline constexpr float kStandardMinBlockHeightDip = 32.0f;
inline constexpr float kStandardMinWideEditWidthDip = 96.0f;
inline constexpr float kStandardMinWideEditHeightDip = 24.0f;
inline constexpr float kStandardInlineTextMaxWidthDip = 140.0f;
inline constexpr float kStandardInlineTextMaxHeightDip = 40.0f;
inline constexpr float kStandardMicroIconMaxSideDip = 52.0f;
inline constexpr float kStandardMinLeafAreaDip2 = 2016.0f; // 56 x 36 DIP

// #488 窗口外缘磁性整窗带与 Win11 极薄边框外扩宽容吸附常量（逻辑 DIP，按显示器物理 DPI 缩放）
// 施密特触发器迟滞带：进入整窗磁吸使用 10 DIP，保持/退出整窗磁吸放宽至 16 DIP（6 DIP 迟滞防边界抖动）
inline constexpr float kWindowFrameEdgeMagnetDip = 10.0f;
inline constexpr float kWindowFrameEdgeMagnetExitDip = 16.0f;
inline constexpr float kWindowFrameOuterSlopDip = 4.0f;

[[nodiscard]] inline constexpr float resolveWindowFrameEdgeMagnetDip(
    bool wasWindowFrameEdgeSnapped) noexcept {
    return wasWindowFrameEdgeSnapped ? kWindowFrameEdgeMagnetExitDip : kWindowFrameEdgeMagnetDip;
}

enum class ElementDetectGranularity : uint8_t {
    Standard = 0, // 标准区块（默认）：跳过过小碎控件，优先停在语义卡片/图片/输入框/内容面板/列表项
    Fine = 1,     // 精细控件（前端/设计师）：默认直接停在最细有效控件层 index 0
};

[[nodiscard]] inline ElementDetectGranularity parseElementDetectGranularity(std::string_view raw) noexcept {
    return (raw == "fine") ? ElementDetectGranularity::Fine : ElementDetectGranularity::Standard;
}

[[nodiscard]] inline const char* elementDetectGranularityToString(ElementDetectGranularity g) noexcept {
    return (g == ElementDetectGranularity::Fine) ? "fine" : "standard";
}

[[nodiscard]] inline int hierarchyRectWidth(const RECT& r) noexcept {
    return (r.right > r.left) ? static_cast<int>(r.right - r.left) : 0;
}

[[nodiscard]] inline int hierarchyRectHeight(const RECT& r) noexcept {
    return (r.bottom > r.top) ? static_cast<int>(r.bottom - r.top) : 0;
}

[[nodiscard]] inline int64_t hierarchyRectArea(const RECT& r) noexcept {
    return static_cast<int64_t>(hierarchyRectWidth(r)) *
           static_cast<int64_t>(hierarchyRectHeight(r));
}

[[nodiscard]] inline RECT hierarchyClampRect(const RECT& rc, int maxW, int maxH) noexcept {
    RECT out{};
    out.left = std::clamp<LONG>(rc.left, 0, maxW);
    out.top = std::clamp<LONG>(rc.top, 0, maxH);
    out.right = std::clamp<LONG>(rc.right, 0, maxW);
    out.bottom = std::clamp<LONG>(rc.bottom, 0, maxH);
    return out;
}

[[nodiscard]] inline RECT hierarchyIntersectRect(const RECT& a, const RECT& b) noexcept {
    RECT out{};
    out.left = (std::max)(a.left, b.left);
    out.top = (std::max)(a.top, b.top);
    out.right = (std::min)(a.right, b.right);
    out.bottom = (std::min)(a.bottom, b.bottom);
    return out;
}

[[nodiscard]] inline int hierarchyMaxEdgeDelta(const RECT& a, const RECT& b) noexcept {
    const int dl = std::abs(static_cast<int>(a.left - b.left));
    const int dt = std::abs(static_cast<int>(a.top - b.top));
    const int dr = std::abs(static_cast<int>(a.right - b.right));
    const int db = std::abs(static_cast<int>(a.bottom - b.bottom));
    return (std::max)((std::max)(dl, dt), (std::max)(dr, db));
}

[[nodiscard]] inline double hierarchyComputeIoU(const RECT& a, const RECT& b) noexcept {
    const int64_t areaA = hierarchyRectArea(a);
    const int64_t areaB = hierarchyRectArea(b);
    if (areaA <= 0 || areaB <= 0) return 0.0;

    const RECT inter = hierarchyIntersectRect(a, b);
    const int64_t interArea = hierarchyRectArea(inter);
    if (interArea <= 0) return 0.0;

    const int64_t unionArea = areaA + areaB - interArea;
    if (unionArea <= 0) return 0.0;
    return static_cast<double>(interArea) / static_cast<double>(unionArea);
}

[[nodiscard]] inline int defaultPriorityForCandidateKind(DetectedCandidateKind kind) noexcept {
    switch (kind) {
        case DetectedCandidateKind::UiaElement:     return 60;
        case DetectedCandidateKind::Win32Child:     return 50;
        case DetectedCandidateKind::VisionRegion:   return 40;
        case DetectedCandidateKind::WindowClient:   return 30;
        case DetectedCandidateKind::WindowFrame:    return 20;
        case DetectedCandidateKind::MonitorDisplay: return 10;
        case DetectedCandidateKind::VirtualDesktop: return 5;
        default:                                    return 0;
    }
}

[[nodiscard]] inline bool isStructuralWindowAnchorKind(DetectedCandidateKind kind) noexcept {
    return kind == DetectedCandidateKind::WindowClient ||
           kind == DetectedCandidateKind::WindowFrame ||
           kind == DetectedCandidateKind::MonitorDisplay ||
           kind == DetectedCandidateKind::VirtualDesktop;
}

[[nodiscard]] inline bool isInteractiveLeafUiaControlType(long ctrlType) noexcept {
    return ctrlType == uia_control_type::kButton ||
           ctrlType == uia_control_type::kSplitButton ||
           ctrlType == uia_control_type::kHyperlink ||
           ctrlType == uia_control_type::kCheckBox ||
           ctrlType == uia_control_type::kRadioButton ||
           ctrlType == uia_control_type::kEdit ||
           ctrlType == uia_control_type::kComboBox ||
           ctrlType == uia_control_type::kTabItem ||
           ctrlType == uia_control_type::kListItem ||
           ctrlType == uia_control_type::kTreeItem ||
           ctrlType == uia_control_type::kMenuItem ||
           ctrlType == uia_control_type::kImage ||
           ctrlType == uia_control_type::kDataItem ||
           ctrlType == uia_control_type::kSlider ||
           ctrlType == uia_control_type::kHeaderItem;
}

[[nodiscard]] inline bool isConcreteLeafUiaControlType(long ctrlType) noexcept {
    return isInteractiveLeafUiaControlType(ctrlType) ||
           ctrlType == uia_control_type::kText;
}

[[nodiscard]] inline bool isSemanticStructuralContainerControlType(long ctrlType) noexcept {
    return ctrlType == uia_control_type::kList ||
           ctrlType == uia_control_type::kTable ||
           ctrlType == uia_control_type::kDataGrid ||
           ctrlType == uia_control_type::kTree ||
           ctrlType == uia_control_type::kTab ||
           ctrlType == uia_control_type::kToolBar ||
           ctrlType == uia_control_type::kMenuBar ||
           ctrlType == uia_control_type::kMenu ||
           ctrlType == uia_control_type::kHeader ||
           ctrlType == uia_control_type::kStatusBar ||
           ctrlType == uia_control_type::kTitleBar ||
           ctrlType == uia_control_type::kAppBar;
}

[[nodiscard]] inline bool isGenericContainerUiaControlType(long ctrlType) noexcept {
    return ctrlType == uia_control_type::kGroup ||
           ctrlType == uia_control_type::kPane ||
           ctrlType == uia_control_type::kCustom ||
           ctrlType == uia_control_type::kDocument;
}

/// 识别可直接切入网页/文档内容树的原生渲染子窗口类名（跳过 6~8 层浏览器外框）
[[nodiscard]] inline bool isPreferredBrowserContentChildClass(std::wstring_view className) noexcept {
    return className == L"Chrome_RenderWidgetHostHWND" ||
           className == L"Internet Explorer_Server" ||
           className == L"MozillaCompositorWindowClass";
}

/// 点是否在矩形及给定像素容差范围内
[[nodiscard]] inline bool isPointNearHierarchyRect(const RECT& rc, POINT pt, LONG tolPx) noexcept {
    return pt.x >= rc.left - tolPx && pt.x <= rc.right + tolPx &&
           pt.y >= rc.top - tolPx && pt.y <= rc.bottom + tolPx;
}

/// 按控件类型与最短边计算自适应逻辑圆角半径
[[nodiscard]] inline float resolveUiaControlCornerRadius(const RECT& rc, long ctrlType) noexcept {
    if (ctrlType == uia_control_type::kWindow) return 8.0f;
    const int minEdge = (std::min)(hierarchyRectWidth(rc), hierarchyRectHeight(rc));
    if (minEdge <= 48) return 4.0f;
    if (minEdge <= 160) return 5.0f;
    return 6.0f;
}

/// 将标准 Win32 MSAA ROLE_SYSTEM_* 角色数值映射为等价 UIA ControlType ID（纯算法无 oleacc 依赖）
[[nodiscard]] inline long mapMsaaRoleIdToUiaControlType(long role) noexcept {
    switch (role) {
        case 0x2B: // ROLE_SYSTEM_PUSHBUTTON
        case 0x38: // ROLE_SYSTEM_BUTTONDROPDOWN
        case 0x39: // ROLE_SYSTEM_BUTTONMENU
        case 0x3A: // ROLE_SYSTEM_BUTTONDROPDOWNGRID
        case 0x40: // ROLE_SYSTEM_OUTLINEBUTTON
            return uia_control_type::kButton;
        case 0x3E: return uia_control_type::kSplitButton; // ROLE_SYSTEM_SPLITBUTTON
        case 0x1E: return uia_control_type::kHyperlink;   // ROLE_SYSTEM_LINK
        case 0x2C: return uia_control_type::kCheckBox;    // ROLE_SYSTEM_CHECKBUTTON
        case 0x2D: return uia_control_type::kRadioButton; // ROLE_SYSTEM_RADIOBUTTON
        case 0x2A: return uia_control_type::kEdit;        // ROLE_SYSTEM_TEXT
        case 0x29: return uia_control_type::kText;        // ROLE_SYSTEM_STATICTEXT
        case 0x2E: // ROLE_SYSTEM_COMBOBOX
        case 0x2F: return uia_control_type::kComboBox;    // ROLE_SYSTEM_DROPLIST
        case 0x28: return uia_control_type::kImage;       // ROLE_SYSTEM_GRAPHIC
        case 0x21: return uia_control_type::kList;        // ROLE_SYSTEM_LIST
        case 0x22: return uia_control_type::kListItem;    // ROLE_SYSTEM_LISTITEM
        case 0x23: return uia_control_type::kTree;        // ROLE_SYSTEM_OUTLINE
        case 0x24: return uia_control_type::kTreeItem;    // ROLE_SYSTEM_OUTLINEITEM
        case 0x3C: return uia_control_type::kTab;         // ROLE_SYSTEM_PAGETABLIST
        case 0x25: return uia_control_type::kTabItem;     // ROLE_SYSTEM_PAGETAB
        case 0x0C: return uia_control_type::kMenuItem;    // ROLE_SYSTEM_MENUITEM
        case 0x0B: return uia_control_type::kMenu;        // ROLE_SYSTEM_MENUPOPUP
        case 0x02: return uia_control_type::kMenuBar;     // ROLE_SYSTEM_MENUBAR
        case 0x16: return uia_control_type::kToolBar;     // ROLE_SYSTEM_TOOLBAR
        case 0x17: return uia_control_type::kStatusBar;   // ROLE_SYSTEM_STATUSBAR
        case 0x01: return uia_control_type::kTitleBar;    // ROLE_SYSTEM_TITLEBAR
        case 0x18: return uia_control_type::kTable;       // ROLE_SYSTEM_TABLE
        case 0x1D: return uia_control_type::kDataItem;    // ROLE_SYSTEM_CELL
        case 0x33: return uia_control_type::kSlider;      // ROLE_SYSTEM_SLIDER
        case 0x0F: return uia_control_type::kDocument;    // ROLE_SYSTEM_DOCUMENT
        case 0x14: return uia_control_type::kGroup;       // ROLE_SYSTEM_GROUPING
        case 0x09: return uia_control_type::kWindow;      // ROLE_SYSTEM_WINDOW
        default:   return uia_control_type::kPane;
    }
}

/// 评估单条 UIA 父链节点的保留策略、局部裁剪矩形与语义权重。
/// 核心原则：不再因无 aria-label 且无硬边框而误杀网页中层语义容器（卡片/栏目/正文/侧栏），
/// 仅剔除无效极小碎片与双轴极端溢出无限画布容器，由后续显著几何跃迁去重合并重合包装 div。
struct UiaPathNodePolicyInput {
    RECT screenRect{};
    long controlType = 0;
    bool hasName = false;
    bool hasVisualBorder = false;
};

struct UiaPathNodePolicyDecision {
    bool keep = false;
    RECT localRect{};
    int zPriority = 0;
    bool isContainerFallback = false;
};

[[nodiscard]] inline UiaPathNodePolicyDecision evaluateUiaPathNodePolicy(
    const UiaPathNodePolicyInput& input,
    int virtualOriginX,
    int virtualOriginY,
    const RECT& topLocalBounds) noexcept {
    UiaPathNodePolicyDecision out{};
    const int rawW = hierarchyRectWidth(input.screenRect);
    const int rawH = hierarchyRectHeight(input.screenRect);
    if (rawW <= kHierarchyMinCandidateEdgePx || rawH <= kHierarchyMinCandidateEdgePx) {
        return out;
    }

    const RECT rawLocal{
        input.screenRect.left - virtualOriginX,
        input.screenRect.top - virtualOriginY,
        input.screenRect.right - virtualOriginX,
        input.screenRect.bottom - virtualOriginY
    };
    const RECT local = hierarchyIntersectRect(rawLocal, topLocalBounds);
    const int localW = hierarchyRectWidth(local);
    const int localH = hierarchyRectHeight(local);
    if (localW <= kHierarchyMinCandidateEdgePx || localH <= kHierarchyMinCandidateEdgePx) {
        return out;
    }

    const bool genericContainer = isGenericContainerUiaControlType(input.controlType);
    // 仅剔除双轴同时严重溢出的虚拟无限画布容器（如地图/巨型白板）；
    // 单轴垂直滚动的长网页正文栏/侧边栏/文章流在裁剪到视口后是高价值中层区域，必须完整保留。
    if (genericContainer) {
        const bool severeHorizontalClip =
            static_cast<int64_t>(localW) * 100 < static_cast<int64_t>(rawW) * kHierarchyDualAxisClipMinVisiblePct;
        const bool severeVerticalClip =
            static_cast<int64_t>(localH) * 100 < static_cast<int64_t>(rawH) * kHierarchyDualAxisClipMinVisiblePct;
        if (severeHorizontalClip && severeVerticalClip) {
            return out;
        }
    }

    const int basePriority = defaultPriorityForCandidateKind(DetectedCandidateKind::UiaElement);
    int bonus = 0;
    bool containerFallback = false;

    if (isInteractiveLeafUiaControlType(input.controlType)) {
        bonus = 14;
        containerFallback = false;
    } else if (input.controlType == uia_control_type::kText) {
        bonus = 9;
        containerFallback = false;
    } else if (isSemanticStructuralContainerControlType(input.controlType)) {
        bonus = 6 + (input.hasName ? 2 : 0);
        containerFallback = true;
    } else if (genericContainer) {
        // 无名无边框网页容器依然保留进入滚轮层级；若具名或有可见视觉边界，在重合去重时优胜。
        bonus = (input.hasVisualBorder ? 4 : 0) + (input.hasName ? 3 : 0);
        containerFallback = true;
    } else {
        bonus = input.hasName ? 3 : 0;
        containerFallback = (input.controlType == uia_control_type::kWindow);
    }

    out.keep = true;
    out.localRect = local;
    out.zPriority = basePriority + bonus;
    out.isContainerFallback = containerFallback;
    return out;
}

/// 判定两个按面积排序后的候选是否属于「无显著几何跃迁的冗余重合层」。
/// 规则：
///   1. 四边偏差均 <= 3px -> 合并；
///   2. 顶层结构锚点之间（如 WindowClient vs WindowFrame / WindowFrame vs MonitorDisplay）：
///      仅当 IoU >= 0.94 且最大单边差 < 20px 时合并（保留任务栏/浏览器顶栏差）；
///   3. 含控件/容器层级：
///      - IoU >= 0.80 且面积增长 < 12% 且宽高增幅均 < 8px -> 合并冗余套娃包装 div；
///      - 或 IoU >= 0.94 且最大单边差 < 20px -> 合并超高重合层（不误吞 48px 任务栏/56px 顶栏）。
[[nodiscard]] inline bool shouldMergeRedundantHierarchyLayer(
    const DetectedElementCandidate& a,
    const DetectedElementCandidate& b) noexcept {
    const int maxEdgeDelta = hierarchyMaxEdgeDelta(a.rect, b.rect);
    if (maxEdgeDelta <= kHierarchyNearSameEdgeTolPx) {
        return true;
    }

    const double iou = hierarchyComputeIoU(a.rect, b.rect);
    if (iou < kHierarchyOverlapIouForStepDedup) {
        return false;
    }

    const bool distinctStructuralAnchors =
        isStructuralWindowAnchorKind(a.kind) &&
        isStructuralWindowAnchorKind(b.kind) &&
        a.kind != b.kind;
    if (distinctStructuralAnchors) {
        return iou >= kHierarchyStrongMergeIou && maxEdgeDelta < kHierarchyDistinctBarEdgeDeltaPx;
    }

    if (iou >= kHierarchyStrongMergeIou && maxEdgeDelta < kHierarchyDistinctBarEdgeDeltaPx) {
        return true;
    }

    const int64_t areaA = hierarchyRectArea(a.rect);
    const int64_t areaB = hierarchyRectArea(b.rect);
    const int64_t minArea = (std::min)(areaA, areaB);
    const int64_t maxArea = (std::max)(areaA, areaB);
    if (minArea <= 0) return false;

    const double areaRatio = static_cast<double>(maxArea) / static_cast<double>(minArea);
    const int dw = std::abs(hierarchyRectWidth(b.rect) - hierarchyRectWidth(a.rect));
    const int dh = std::abs(hierarchyRectHeight(b.rect) - hierarchyRectHeight(a.rect));

    // #403 冗余套娃 div / Pane / Group 去重：若涉及通用布局容器包装且面积增幅 < 15% 且四边最大差 < 10px，
    // 直接合并为语义权重更高的一层，使滚轮每格切换都有清晰可辨的阶梯跃迁。
    const bool involvesWrapperContainer =
        (a.isContainerFallback && a.kind == DetectedCandidateKind::UiaElement) ||
        (b.isContainerFallback && b.kind == DetectedCandidateKind::UiaElement);
    if (involvesWrapperContainer &&
        areaRatio < kHierarchyRedundantContainerAreaGrowthRatio &&
        maxEdgeDelta < kHierarchyRedundantContainerMaxEdgeDeltaPx) {
        return true;
    }

    return areaRatio < kHierarchySignificantAreaGrowthRatio &&
           dw < kHierarchySignificantEdgeExpandPx &&
           dh < kHierarchySignificantEdgeExpandPx;
}

/// #488 判断候选是否属于与 WindowFrame 近似重合时应让位给 WindowFrame 的通用铺满容器包装层
/// （如 Win11 资源管理器 CabinetWClass 的 UIA Window/Pane 根容器、全铺宿主子窗或极薄边框 WindowClient）。
[[nodiscard]] inline bool isWindowFrameSubordinateContainer(const DetectedElementCandidate& c) noexcept {
    if (c.kind == DetectedCandidateKind::WindowClient) {
        return true;
    }
    if ((c.kind == DetectedCandidateKind::UiaElement ||
         c.kind == DetectedCandidateKind::Win32Child) &&
        c.isContainerFallback) {
        return true;
    }
    return false;
}

/// 判定在一次重合合并中，cand 是否应替换已保留项 kept
[[nodiscard]] inline bool shouldReplaceMergedCandidate(
    const DetectedElementCandidate& kept,
    const DetectedElementCandidate& cand) noexcept {
    // #488 保护顶层 WindowFrame 身份：铺满整窗的通用容器/客户区与 WindowFrame 近似重合合并时，
    // 必须保留 WindowFrame（保住 DWM 精确外框、Win11 圆角偏好与边缘磁性整窗吸附能力）；
    // 具体非容器交互叶控件（isContainerFallback == false，如按钮）仍按语义权重正常胜出。
    if (cand.kind == DetectedCandidateKind::WindowFrame && isWindowFrameSubordinateContainer(kept)) {
        return true;
    }
    if (kept.kind == DetectedCandidateKind::WindowFrame && isWindowFrameSubordinateContainer(cand)) {
        return false;
    }
    if (cand.zPriority != kept.zPriority) {
        return cand.zPriority > kept.zPriority;
    }
    if (cand.isContainerFallback != kept.isContainerFallback) {
        return !cand.isContainerFallback;
    }
    return false;
}

/// 纯函数：确定性层级归一化、裁剪、严格面积升序、显著几何跃迁去重与对数面积跨度优选
[[nodiscard]] inline std::vector<DetectedElementCandidate> normalizeElementHierarchyWithPolicy(
    std::vector<DetectedElementCandidate> rawCandidates,
    int screenWidth,
    int screenHeight,
    std::size_t maxLayers = kHierarchyDefaultMaxLayers) {
    std::vector<DetectedElementCandidate> cleaned;
    cleaned.reserve(rawCandidates.size());

    for (auto& item : rawCandidates) {
        if (screenWidth > 0 && screenHeight > 0) {
            item.rect = hierarchyClampRect(item.rect, screenWidth, screenHeight);
        }
        if (hierarchyRectWidth(item.rect) <= kHierarchyMinCandidateEdgePx ||
            hierarchyRectHeight(item.rect) <= kHierarchyMinCandidateEdgePx) {
            continue;
        }
        if (item.zPriority == 0) {
            item.zPriority = defaultPriorityForCandidateKind(item.kind);
        }
        cleaned.push_back(std::move(item));
    }

    if (cleaned.empty()) return {};

    // 按面积严格升序排列；面积相同按语义权重降序排列（确保交互叶控件/语义容器胜出）
    std::stable_sort(cleaned.begin(), cleaned.end(),
                     [](const DetectedElementCandidate& a, const DetectedElementCandidate& b) {
                         const int64_t aa = hierarchyRectArea(a.rect);
                         const int64_t ab = hierarchyRectArea(b.rect);
                         if (aa != ab) return aa < ab;
                         if (a.zPriority != b.zPriority) return a.zPriority > b.zPriority;
                         return !a.isContainerFallback && b.isContainerFallback;
                     });

    // 显著几何跃迁去重：合并近重合与无显著跃迁的套娃包装 div，保留语义权重更高者
    std::vector<DetectedElementCandidate> deduped;
    deduped.reserve(cleaned.size());
    for (auto& cand : cleaned) {
        bool merged = false;
        for (auto& kept : deduped) {
            if (shouldMergeRedundantHierarchyLayer(kept, cand)) {
                if (shouldReplaceMergedCandidate(kept, cand)) {
                    kept = std::move(cand);
                }
                merged = true;
                break;
            }
        }
        if (!merged) {
            deduped.push_back(std::move(cand));
        }
    }

    // 合并替换后再次确保严格按面积升序
    std::stable_sort(deduped.begin(), deduped.end(),
                     [](const DetectedElementCandidate& a, const DetectedElementCandidate& b) {
                         const int64_t aa = hierarchyRectArea(a.rect);
                         const int64_t ab = hierarchyRectArea(b.rect);
                         if (aa != ab) return aa < ab;
                         return a.zPriority > b.zPriority;
                     });

    // 超出 maxLayers 时：强制保留首/尾及窗口结构锚点，其余按对数面积最远点贪心采样，
    // 保障滚轮每一格都在面积量级上有清晰可读的阶梯变化。
    if (maxLayers >= 3 && deduped.size() > maxLayers) {
        const std::size_t n = deduped.size();
        std::vector<bool> keep(n, false);
        keep.front() = true;
        keep.back() = true;
        std::size_t keptCount = 2;

        for (std::size_t i = 1; i + 1 < n && keptCount < maxLayers; ++i) {
            const auto k = deduped[i].kind;
            if (k == DetectedCandidateKind::WindowClient ||
                k == DetectedCandidateKind::WindowFrame ||
                k == DetectedCandidateKind::MonitorDisplay) {
                keep[i] = true;
                ++keptCount;
            }
        }

        if (keptCount < maxLayers) {
            std::vector<double> logAreas(n, 0.0);
            for (std::size_t i = 0; i < n; ++i) {
                logAreas[i] = std::log(static_cast<double>((std::max<int64_t>)(1, hierarchyRectArea(deduped[i].rect))));
            }

            while (keptCount < maxLayers) {
                std::size_t bestIdx = n;
                double bestMinDist = -1.0;
                int bestPriority = -1;

                for (std::size_t i = 1; i + 1 < n; ++i) {
                    if (keep[i]) continue;
                    double minDist = 1e18;
                    for (std::size_t j = 0; j < n; ++j) {
                        if (!keep[j]) continue;
                        const double d = std::abs(logAreas[i] - logAreas[j]);
                        if (d < minDist) minDist = d;
                    }
                    const bool betterDist = (minDist > bestMinDist + 1e-6);
                    const bool tieBetterPrio =
                        (std::abs(minDist - bestMinDist) <= 1e-6) &&
                        (deduped[i].zPriority > bestPriority);
                    if (bestIdx == n || betterDist || tieBetterPrio) {
                        bestIdx = i;
                        bestMinDist = minDist;
                        bestPriority = deduped[i].zPriority;
                    }
                }
                if (bestIdx == n) break;
                keep[bestIdx] = true;
                ++keptCount;
            }
        }

        std::vector<DetectedElementCandidate> trimmed;
        trimmed.reserve(maxLayers);
        for (std::size_t i = 0; i < n; ++i) {
            if (keep[i]) {
                trimmed.push_back(std::move(deduped[i]));
            }
        }
        return trimmed;
    }

    return deduped;
}

/// 判定直达点命中 + 反向父链回溯产出的节点链是否已足够精细（无需再执行耗时较长的自顶向下 DFS）
struct DirectProbeSummary {
    bool hasLeafControl = false;
    int64_t smallestArea = 0;
    std::size_t validNodeCount = 0;
};

[[nodiscard]] inline bool isDirectProbeResultSufficient(
    const DirectProbeSummary& summary,
    int64_t topWindowArea) noexcept {
    if (summary.validNodeCount == 0 || summary.smallestArea <= 0 || topWindowArea <= 0) {
        return false;
    }
    const double areaFraction = static_cast<double>(summary.smallestArea) / static_cast<double>(topWindowArea);
    if (summary.hasLeafControl && areaFraction < 0.85) {
        return true;
    }
    return summary.validNodeCount >= 2 && areaFraction < 0.55;
}

/// #403 判断单个候选节点在「标准区块 (Standard)」模式下是否属于过小碎片叶节点：
///   - 仅跳过无完整截图意义的碎小图标、单行短链接/短文本、过窄过矮叶控件；
///   - 完整输入框、语义卡片、中等以上图片、列表项与内容面板返回 false（作为默认初始吸附层）；
///   - 候选本身保留在层级栈中，用户向下滚轮仍可平滑下钻至这些小控件。
[[nodiscard]] inline bool isFragmentCandidateForStandardMode(
    const DetectedElementCandidate& cand,
    float dpiScale = 1.0f) noexcept {
    if (cand.kind != DetectedCandidateKind::UiaElement &&
        cand.kind != DetectedCandidateKind::Win32Child) {
        return false;
    }
    const float scale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const float dipW = static_cast<float>(hierarchyRectWidth(cand.rect)) / scale;
    const float dipH = static_cast<float>(hierarchyRectHeight(cand.rect)) / scale;
    if (dipW <= 0.0f || dipH <= 0.0f) {
        return true;
    }

    const long ct = cand.uiaControlType;
    // 完整文本输入框（如搜索栏 180x28 DIP）具备清晰截图语义，默认保留
    if (ct == uia_control_type::kEdit &&
        dipW >= kStandardMinWideEditWidthDip &&
        dipH >= kStandardMinWideEditHeightDip) {
        return false;
    }

    // 任一边低于 56x32 DIP 的微碎片一律跳过
    if (dipW < kStandardMinBlockWidthDip || dipH < kStandardMinBlockHeightDip) {
        return true;
    }

    // 纯行内短文本 / 短链接（例如导航项文字、小徽章标签）在标准模式下上浮到其按钮或卡片容器
    if ((ct == uia_control_type::kText || ct == uia_control_type::kHyperlink) &&
        dipH < kStandardInlineTextMaxHeightDip &&
        dipW < kStandardInlineTextMaxWidthDip) {
        return true;
    }

    // 近似正方形的微图标（例如 40x40 / 48x48 工具栏图标或小头像）
    if (!cand.isContainerFallback &&
        dipW <= kStandardMicroIconMaxSideDip &&
        dipH <= kStandardMicroIconMaxSideDip) {
        return true;
    }

    // 极小面积的非容器叶节点
    if (!cand.isContainerFallback && (dipW * dipH) < kStandardMinLeafAreaDip2) {
        return true;
    }

    return false;
}

/// #403 按粒度策略计算层级栈的默认初始选中索引（不裁剪底层精细候选，保留向下滚轮下钻能力）：
///   - Fine 模式：恒停在 index 0（最细有效控件层）；
///   - Standard 模式：跳过过小碎片叶节点，优先停在语义卡片/图片/输入框/内容面板/列表项；
///     若跳过碎片后仅剩 Display/VirtualDesktop，则优先停在 WindowClient/WindowFrame 或回退 index 0。
[[nodiscard]] inline int resolveDefaultHierarchyIndex(
    const std::vector<DetectedElementCandidate>& candidates,
    ElementDetectGranularity granularity,
    float dpiScale = 1.0f) noexcept {
    if (candidates.empty() || granularity == ElementDetectGranularity::Fine) {
        return 0;
    }
    int fallbackStructuralIdx = -1;
    for (std::size_t i = 0; i < candidates.size(); ++i) {
        const auto& c = candidates[i];
        if (isFragmentCandidateForStandardMode(c, dpiScale)) {
            continue;
        }
        if (c.kind == DetectedCandidateKind::MonitorDisplay ||
            c.kind == DetectedCandidateKind::VirtualDesktop) {
            if (fallbackStructuralIdx >= 0) {
                return fallbackStructuralIdx;
            }
            return 0;
        }
        if (c.kind == DetectedCandidateKind::WindowClient ||
            c.kind == DetectedCandidateKind::WindowFrame) {
            if (fallbackStructuralIdx < 0) {
                fallbackStructuralIdx = static_cast<int>(i);
            }
            return fallbackStructuralIdx;
        }
        return static_cast<int>(i);
    }
    return (fallbackStructuralIdx >= 0) ? fallbackStructuralIdx : 0;
}

// ─────────────────────────────────────────────────────────────────────────────
// #488 窗口外缘磁性整窗带 (Edge Magnet Band) 与 Win11 极薄边框外扩宽容吸附 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

/// 按显示器物理 DPI 缩放逻辑 DIP 带宽为物理像素（dip <= 0 返回 0，否则 >= 1px）
[[nodiscard]] inline int scaleWindowFrameBandPx(float dip, float dpiScale = 1.0f) noexcept {
    if (dip <= 0.0f) {
        return 0;
    }
    const float scale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    return (std::max)(1, static_cast<int>(std::lround(dip * scale)));
}

/// 计算局部像素坐标 pt 到半开矩形 [left, right) x [top, bottom) 的切比雪夫外部距离
/// （点在矩形内返回 0；无效空矩形返回 INT_MAX）
[[nodiscard]] inline int distanceOutsideHierarchyRectPx(const RECT& rc, POINT pt) noexcept {
    if (hierarchyRectWidth(rc) <= 0 || hierarchyRectHeight(rc) <= 0) {
        return (std::numeric_limits<int>::max)();
    }
    const int dx = (pt.x < rc.left) ? static_cast<int>(rc.left - pt.x)
                 : (pt.x >= rc.right ? static_cast<int>(pt.x - (rc.right - 1)) : 0);
    const int dy = (pt.y < rc.top) ? static_cast<int>(rc.top - pt.y)
                 : (pt.y >= rc.bottom ? static_cast<int>(pt.y - (rc.bottom - 1)) : 0);
    return (std::max)(dx, dy);
}

/// #488 机制 A：判定局部像素坐标 cursorLocalPt 是否位于顶层窗口 WindowFrame
/// 四条外边内侧 <= edgeMagnetDip 的环形磁性整窗带内（半开区间 [left, right) x [top, bottom)，四边严格对称）。
[[nodiscard]] inline bool isPointInWindowFrameEdgeBand(
    const RECT& frameRect,
    POINT cursorLocalPt,
    float dpiScale = 1.0f,
    float edgeMagnetDip = kWindowFrameEdgeMagnetDip) noexcept {
    if (hierarchyRectWidth(frameRect) <= 0 || hierarchyRectHeight(frameRect) <= 0) {
        return false;
    }
    if (cursorLocalPt.x < frameRect.left || cursorLocalPt.x >= frameRect.right ||
        cursorLocalPt.y < frameRect.top || cursorLocalPt.y >= frameRect.bottom) {
        return false;
    }
    const int bandPx = scaleWindowFrameBandPx(edgeMagnetDip, dpiScale);
    if (bandPx <= 0) {
        return false;
    }
    const int distLeft = static_cast<int>(cursorLocalPt.x - frameRect.left);
    const int distRight = static_cast<int>((frameRect.right - 1) - cursorLocalPt.x);
    const int distTop = static_cast<int>(cursorLocalPt.y - frameRect.top);
    const int distBottom = static_cast<int>((frameRect.bottom - 1) - cursorLocalPt.y);
    const int minEdgeDist = (std::min)((std::min)(distLeft, distRight), (std::min)(distTop, distBottom));
    return minEdgeDist <= bandPx;
}

/// #488 机制 B：判定局部像素坐标 cursorLocalPt 是否位于 WindowFrame 精确外框外侧、
/// 且落于外扩 outerSlopDip（按显示器物理 DPI 缩放）的细窄阴影宽容吸附带内。
[[nodiscard]] inline bool isPointInWindowFrameOuterSlop(
    const RECT& frameRect,
    POINT cursorLocalPt,
    float dpiScale = 1.0f,
    float outerSlopDip = kWindowFrameOuterSlopDip) noexcept {
    const int slopPx = scaleWindowFrameBandPx(outerSlopDip, dpiScale);
    if (slopPx <= 0) {
        return false;
    }
    const int dist = distanceOutsideHierarchyRectPx(frameRect, cursorLocalPt);
    return dist > 0 && dist <= slopPx;
}

/// #488 机制 B 窗口资格判定：排除桌面与任务栏，仅普通顶层应用窗口参与 4 DIP 外扩阴影吸附。
[[nodiscard]] inline bool isEligibleForWindowFrameOuterSlop(
    bool isTaskbar,
    std::wstring_view className) noexcept {
    if (isTaskbar) {
        return false;
    }
    return className != L"Shell_TrayWnd" &&
           className != L"Shell_SecondaryTrayWnd" &&
           className != L"Progman" &&
           className != L"WorkerW";
}

/// 查找候选栈中首个 WindowFrame 索引（不存在返回 -1）
[[nodiscard]] inline int findWindowFrameCandidateIndex(
    const std::vector<DetectedElementCandidate>& candidates) noexcept {
    for (std::size_t i = 0; i < candidates.size(); ++i) {
        if (candidates[i].kind == DetectedCandidateKind::WindowFrame) {
            return static_cast<int>(i);
        }
    }
    return -1;
}

/// 查找候选栈中首个 WindowClient 索引（不存在返回 -1）
[[nodiscard]] inline int findWindowClientCandidateIndex(
    const std::vector<DetectedElementCandidate>& candidates) noexcept {
    for (std::size_t i = 0; i < candidates.size(); ++i) {
        if (candidates[i].kind == DetectedCandidateKind::WindowClient) {
            return static_cast<int>(i);
        }
    }
    return -1;
}

/// #488 判定局部像素坐标 cursorLocalPt 是否落在 WindowFrame 与 WindowClient 之间的标题栏/边框非客户区间隙
[[nodiscard]] inline bool isPointInWindowNonClientGap(
    const RECT& frameRect,
    const RECT& clientRect,
    POINT cursorLocalPt) noexcept {
    if (hierarchyRectWidth(frameRect) <= 0 || hierarchyRectHeight(frameRect) <= 0 ||
        hierarchyRectWidth(clientRect) <= 0 || hierarchyRectHeight(clientRect) <= 0) {
        return false;
    }
    const bool inFrame =
        cursorLocalPt.x >= frameRect.left && cursorLocalPt.x < frameRect.right &&
        cursorLocalPt.y >= frameRect.top && cursorLocalPt.y < frameRect.bottom;
    if (!inFrame) {
        return false;
    }
    const bool inClient =
        cursorLocalPt.x >= clientRect.left && cursorLocalPt.x < clientRect.right &&
        cursorLocalPt.y >= clientRect.top && cursorLocalPt.y < clientRect.bottom;
    return !inClient;
}

/// #488 判定在标准区块 (Standard) 模式下，默认初始吸附层是否应优先锁定顶层窗口外框 WindowFrame：
///   - Fine（精细控件）模式恒返回 false，完整保留最细叶控件优先直选；
///   - Standard 模式且候选栈包含 WindowFrame 时，满足以下任一即返回 true：
///     1. 光标位于 WindowFrame 四条外边内侧 <= 10 DIP 环形磁性整窗带内；
///     2. 光标位于 WindowFrame 外侧 1..4 DIP 阴影宽容吸附带内；
///     3. 光标位于 WindowFrame 与 WindowClient 之间的标题栏/边框非客户区间隙；
///     4. 光标位于 WindowFrame 内且常规标准模式首命中项仅为标题栏控件自身 (kTitleBar)。
[[nodiscard]] inline bool shouldPreferWindowFrameByDefault(
    const std::vector<DetectedElementCandidate>& candidates,
    ElementDetectGranularity granularity,
    POINT cursorLocalPt,
    float dpiScale = 1.0f,
    const RECT* optionalWindowClientRect = nullptr,
    bool wasWindowFrameEdgeSnapped = false) noexcept {
    if (candidates.empty() || granularity != ElementDetectGranularity::Standard) {
        return false;
    }
    const int frameIdx = findWindowFrameCandidateIndex(candidates);
    if (frameIdx < 0) {
        return false;
    }
    const RECT& frameRect = candidates[static_cast<std::size_t>(frameIdx)].rect;
    const float effectiveEdgeMagnetDip = resolveWindowFrameEdgeMagnetDip(wasWindowFrameEdgeSnapped);
    if (isPointInWindowFrameEdgeBand(frameRect, cursorLocalPt, dpiScale, effectiveEdgeMagnetDip)) {
        return true;
    }
    if (isPointInWindowFrameOuterSlop(frameRect, cursorLocalPt, dpiScale)) {
        return true;
    }
    if (optionalWindowClientRect != nullptr &&
        isPointInWindowNonClientGap(frameRect, *optionalWindowClientRect, cursorLocalPt)) {
        return true;
    }
    const int clientIdx = findWindowClientCandidateIndex(candidates);
    if (clientIdx >= 0 &&
        isPointInWindowNonClientGap(
            frameRect,
            candidates[static_cast<std::size_t>(clientIdx)].rect,
            cursorLocalPt)) {
        return true;
    }
    const bool inFrame =
        cursorLocalPt.x >= frameRect.left && cursorLocalPt.x < frameRect.right &&
        cursorLocalPt.y >= frameRect.top && cursorLocalPt.y < frameRect.bottom;
    if (inFrame) {
        // 仅当实际命中标题栏控件 (kTitleBar)（含因高度 < 32 DIP 被标准模式跳过而上浮至 WindowFrame 的
        // 细长标题栏）时才启用整窗优先；严禁把“同步粗框仅含 WindowFrame 导致 baseIdx == frameIdx”
        // 误判为窗口外缘磁吸，否则会在 Chrome / Electron 窗口内部击穿防抖与异步等待导致标准区块频闪。
        const int baseIdx = resolveDefaultHierarchyIndex(candidates, granularity, dpiScale);
        const int scanLimit = (baseIdx >= 0 && static_cast<std::size_t>(baseIdx) < candidates.size())
            ? baseIdx
            : -1;
        for (int i = 0; i <= scanLimit; ++i) {
            const auto& cand = candidates[static_cast<std::size_t>(i)];
            if (cand.kind == DetectedCandidateKind::UiaElement &&
                cand.uiaControlType == uia_control_type::kTitleBar) {
                return true;
            }
        }
    }
    return false;
}

/// #488 带光标局部坐标的默认初始层级索引解析（完整候选栈仍原样保留，滚轮向下/Shift+Tab 可逐层下钻）
[[nodiscard]] inline int resolveDefaultHierarchyIndex(
    const std::vector<DetectedElementCandidate>& candidates,
    ElementDetectGranularity granularity,
    float dpiScale,
    POINT cursorLocalPt,
    const RECT* optionalWindowClientRect = nullptr,
    bool wasWindowFrameEdgeSnapped = false) noexcept {
    if (candidates.empty() || granularity == ElementDetectGranularity::Fine) {
        return 0;
    }
    if (shouldPreferWindowFrameByDefault(
            candidates, granularity, cursorLocalPt, dpiScale,
            optionalWindowClientRect, wasWindowFrameEdgeSnapped)) {
        const int frameIdx = findWindowFrameCandidateIndex(candidates);
        if (frameIdx >= 0) {
            return frameIdx;
        }
    }
    return resolveDefaultHierarchyIndex(candidates, granularity, dpiScale);
}

/// #488 单次默认层级解析快照：统一产出最终默认索引、整窗外缘磁吸态与窗外阴影宽容命中态 (SSOT)
struct ResolvedHierarchyTarget {
    int index = 0;
    bool preferWindowFrame = false;
    bool hitViaOuterSlop = false;
};

[[nodiscard]] inline ResolvedHierarchyTarget resolveHierarchySelectionTarget(
    const std::vector<DetectedElementCandidate>& candidates,
    ElementDetectGranularity granularity,
    float dpiScale,
    POINT cursorLocalPt,
    const RECT* optionalWindowClientRect = nullptr,
    bool wasWindowFrameEdgeSnapped = false) noexcept {
    ResolvedHierarchyTarget out{};
    if (candidates.empty()) {
        return out;
    }
    const int frameIdx = findWindowFrameCandidateIndex(candidates);
    if (frameIdx >= 0) {
        out.hitViaOuterSlop = isPointInWindowFrameOuterSlop(
            candidates[static_cast<std::size_t>(frameIdx)].rect,
            cursorLocalPt,
            dpiScale);
    }
    if (granularity == ElementDetectGranularity::Fine) {
        out.index = 0;
        return out;
    }
    out.preferWindowFrame = shouldPreferWindowFrameByDefault(
        candidates, granularity, cursorLocalPt, dpiScale,
        optionalWindowClientRect, wasWindowFrameEdgeSnapped);
    if (out.preferWindowFrame && frameIdx >= 0) {
        out.index = frameIdx;
        return out;
    }
    out.index = resolveDefaultHierarchyIndex(candidates, granularity, dpiScale);
    return out;
}

// ─────────────────────────────────────────────────────────────────────────────
// #448 工业 CAD / 3D DCC 与巨型虚拟网格电子表格深层探测安全降级策略 (SSOT)
//
// 背景: 老旧 MFC + OpenGL 工业 CAD / 3D DCC 进程（如 CAXA 2021 电子图板/实体设计、
//       AutoCAD、SolidWorks、UG/NX、CATIA、中望/浩辰 CAD、ProE/Creo 等）在外部进程
//       发送 WM_GETOBJECT / AccessibleObjectFromWindow / IUIAutomation / EnumChildWindows
//       深度遍历时，极易引发目标 CAD 闪退或跨进程 COM/驱动异常。
// 策略: 命中安全降级策略时跳过子 HWND 深度遍历与 UIA/MSAA 跨进程探测，
//       100% 保留纯只读 Win32 顶层窗口外框 + 客户区几何吸附 + 冻屏像素视觉卡片检测。
// ─────────────────────────────────────────────────────────────────────────────

namespace detail {

[[nodiscard]] inline constexpr char toAsciiLowerChar(char ch) noexcept {
    return (ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch - 'A' + 'a') : ch;
}

[[nodiscard]] inline constexpr wchar_t toAsciiLowerWchar(wchar_t ch) noexcept {
    return (ch >= L'A' && ch <= L'Z') ? static_cast<wchar_t>(ch - L'A' + L'a') : ch;
}

[[nodiscard]] inline std::string_view trimAsciiView(std::string_view s) noexcept {
    while (!s.empty() && (s.front() == ' ' || s.front() == '\t' || s.front() == '\r' || s.front() == '\n')) {
        s.remove_prefix(1);
    }
    while (!s.empty() && (s.back() == ' ' || s.back() == '\t' || s.back() == '\r' || s.back() == '\n')) {
        s.remove_suffix(1);
    }
    return s;
}

[[nodiscard]] inline std::string_view extractExecutableLeafAscii(std::string_view processOrPath) noexcept {
    processOrPath = trimAsciiView(processOrPath);
    const std::size_t slash = processOrPath.find_last_of("\\/");
    if (slash != std::string_view::npos) {
        processOrPath.remove_prefix(slash + 1);
    }
    return trimAsciiView(processOrPath);
}

[[nodiscard]] inline bool equalsAsciiIgnoreCase(std::string_view a, std::string_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (std::size_t i = 0; i < a.size(); ++i) {
        if (toAsciiLowerChar(a[i]) != toAsciiLowerChar(b[i])) return false;
    }
    return true;
}

[[nodiscard]] inline bool equalsAsciiIgnoreCase(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (std::size_t i = 0; i < a.size(); ++i) {
        if (toAsciiLowerWchar(a[i]) != toAsciiLowerWchar(b[i])) return false;
    }
    return true;
}

[[nodiscard]] inline bool startsWithAsciiIgnoreCase(std::string_view s, std::string_view prefix) noexcept {
    if (s.size() < prefix.size()) return false;
    for (std::size_t i = 0; i < prefix.size(); ++i) {
        if (toAsciiLowerChar(s[i]) != toAsciiLowerChar(prefix[i])) return false;
    }
    return true;
}

[[nodiscard]] inline bool hasCaxaDirectorySegmentAscii(std::string_view fullPath) noexcept {
    // 严格检查目录段中是否包含 "caxa"（例如 C:\Program Files\CAXA\CAXA CAD 2021\eb.exe），
    // 仅用于在进程名为历史短名 eb.exe 时二次确认其确属 CAXA 套件，杜绝误伤无关短名进程。
    std::size_t pos = 0;
    while (pos < fullPath.size()) {
        std::size_t sep = fullPath.find_first_of("\\/", pos);
        if (sep == std::string_view::npos) {
            break; // 跳过末段文件名，仅检测目录段
        }
        const std::string_view seg = fullPath.substr(pos, sep - pos);
        if (seg.size() >= 4) {
            for (std::size_t i = 0; i + 4 <= seg.size(); ++i) {
                if (startsWithAsciiIgnoreCase(seg.substr(i), "caxa")) {
                    return true;
                }
            }
        }
        pos = sep + 1;
    }
    return false;
}

} // namespace detail

/// 判断窗口类名是否属于巨型虚拟网格电子表格（Excel 网格窗口类）
[[nodiscard]] inline bool isGiantVirtualGridClassName(std::wstring_view className) noexcept {
    if (className.empty()) return false;
    return detail::equalsAsciiIgnoreCase(className, L"XLMAIN") ||
           detail::equalsAsciiIgnoreCase(className, L"XLDESK") ||
           detail::equalsAsciiIgnoreCase(className, L"EXCEL7");
}

/// 判断进程名是否属于巨型虚拟网格电子表格（Excel / WPS 表格 / LibreOffice Calc）
[[nodiscard]] inline bool isGiantVirtualGridProcessName(std::string_view processName) noexcept {
    const std::string_view leaf = detail::extractExecutableLeafAscii(processName);
    if (leaf.empty()) return false;
    return detail::equalsAsciiIgnoreCase(leaf, "excel.exe") ||
           detail::equalsAsciiIgnoreCase(leaf, "et.exe") ||
           detail::equalsAsciiIgnoreCase(leaf, "soffice.bin");
}

/// #448 判断进程名（及可选完整路径）是否属于不耐受跨进程 UIA/MSAA/子窗深扫的工业 CAD / 3D DCC 软件：
///   - CAXA 全系前缀匹配（caxa*，涵盖 CAXADraft / CAXA3D / CAXACAD / CAXAEb / CAXACAPP 等全版本）；
///   - CAXA 历史短名 eb.exe 仅在路径确认含 CAXA 目录段时命中，杜绝误伤通用短名；
///   - 明确工业 CAD / 3D DCC 进程精确全名匹配（edge.exe 为 Solid Edge，绝不误伤 msedge.exe）。
[[nodiscard]] inline bool isUnsafeDeepProbeCadOr3dProcessName(
    std::string_view processName,
    std::string_view optionalFullPath = {}) noexcept {
    const std::string_view leaf = detail::extractExecutableLeafAscii(processName);
    if (leaf.empty()) return false;

    // 1. CAXA 全系前缀匹配（caxadraft.exe, caxa3d.exe, caxacad.exe, caxaeb.exe, caxacapp.exe 等）
    if (detail::startsWithAsciiIgnoreCase(leaf, "caxa")) {
        return true;
    }

    // 2. CAXA 历史电子图板短名 eb.exe：仅当完整路径明确包含 CAXA 目录时命中，避免误杀无关短名进程
    if (detail::equalsAsciiIgnoreCase(leaf, "eb.exe")) {
        return detail::hasCaxaDirectorySegmentAscii(processName) ||
               detail::hasCaxaDirectorySegmentAscii(optionalFullPath);
    }

    // 3. 明确工业 CAD / 3D DCC 进程精确全名表（严格全名比较，确保 msedge.exe 等普通应用 0 误伤）
    static constexpr std::string_view kUnsafeCadOr3dProcesses[] = {
        "acad.exe",
        "acadlt.exe",
        "sldworks.exe",
        "ugraf.exe",
        "cnext.exe",
        "catstart.exe",
        "zwcad.exe",
        "zw3d.exe",
        "gcad.exe",
        "gstarcad.exe",
        "inventor.exe",
        "revit.exe",
        "navisworks.exe",
        "3dsmax.exe",
        "maya.exe",
        "blender.exe",
        "rhino.exe",
        "xtop.exe",
        "parametric.exe",
        "creoparametric.exe",
        "solidedge.exe",
        "edge.exe",        // Siemens Solid Edge (strict exact match; never matches msedge.exe)
        "houdini.exe",
        "houdinifx.exe",
        "cinema 4d.exe",
        "zbrush.exe",
    };

    for (const std::string_view known : kUnsafeCadOr3dProcesses) {
        if (detail::equalsAsciiIgnoreCase(leaf, known)) {
            return true;
        }
    }
    return false;
}

/// 统一深层无障碍/子窗探测降级判定单一事实源（供 WindowElementDetector 与离线单测共用）
[[nodiscard]] inline bool shouldSkipDeepAccessibilityProbe(
    std::string_view processName,
    std::wstring_view className,
    std::string_view optionalFullPath = {}) noexcept {
    return isGiantVirtualGridClassName(className) ||
           isGiantVirtualGridProcessName(processName) ||
           isUnsafeDeepProbeCadOr3dProcessName(processName, optionalFullPath);
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_ELEMENTHIERARCHYPOLICY_H
