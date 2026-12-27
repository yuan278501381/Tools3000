#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureMultiMonitorPolicy.h — 多屏独立覆盖层分窗拓扑、坐标映射、按屏脏区调度与帧步调 SSOT
//
// 职责:
//   1. 将虚拟桌面外接矩形与真实物理显示器枚举结果规约为独立视口拓扑 (Per-Monitor Viewports)，
//      彻底剔除异构拼接屏（如横+竖三联 5280x2560）中的 40%+ 空气死区；
//   2. 选择光标所在显示器作为主宿主窗口 (Primary Host) 承载键盘焦点、IME 与无障碍 UIA，
//      其余物理屏使用轻量副视口窗口，所有输入在入口处无损归一化到统一逻辑画布坐标系；
//   3. 计算按屏脏区掩码 (Per-Monitor Dirty Planner) 与 DWM Present1 局部脏矩形：
//      鼠标在某屏移动时仅标记与「上一帧 ∪ 本帧」动态视觉包络相交的显示器为脏，
//      其余无交集物理显示器 0 绘制、0 BeginDraw、0 Present；
//   4. 提供高回报率鼠标帧步调决策，杜绝 500~4000Hz 鼠标灌爆 GPU/DWM 呈现队列。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREMULTIMONITORPOLICY_H
#define TOOLS3000_CAPTURE_CAPTUREMULTIMONITORPOLICY_H

#include <windows.h>
#include <d2d1.h>
#include <dxgi1_2.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <string_view>
#include <vector>

#ifndef WS_EX_NOREDIRECTIONBITMAP
#define WS_EX_NOREDIRECTIONBITMAP 0x00200000L
#endif

namespace tools3000::capture {

/// 截图覆盖层呈现引擎偏好（单一事实源配置键：/capture/overlayRenderer）
enum class CaptureOverlayRendererPreference {
    Auto,               // 默认：优先 DirectComposition 硬件合成，失败自动安全降级 Software D2D
    DirectComposition,  // 强制优先 DirectComposition（异常不可用时仍保底降级 Software D2D）
    Software,           // 纯软件兼容模式（D2D1_RENDER_TARGET_TYPE_SOFTWARE，免疫异常显卡驱动）
};

inline constexpr const char* kCaptureOverlayRendererConfigKey = "/capture/overlayRenderer";

/// 单块物理显示器覆盖层视口的不可变几何规格
struct CaptureMonitorViewportSpec {
    RECT screenRect{};      // 物理显示器在系统虚拟桌面中的绝对屏幕坐标
    int logicalOffsetX = 0; // 相对逻辑画布原点的 X 偏移 (= screenRect.left - virtualOriginX)
    int logicalOffsetY = 0; // 相对逻辑画布原点的 Y 偏移 (= screenRect.top - virtualOriginY)
    int width = 0;          // 物理像素宽
    int height = 0;         // 物理像素高
    float uiScale = 1.0f;   // 该物理显示器的 UI 缩放倍率
    bool isPrimaryHost = false;
};

/// 完整多屏覆盖层拓扑规划结果
struct CaptureMultiMonitorPlan {
    POINT virtualOrigin{0, 0};
    SIZE logicalCanvasSize{0, 0};
    std::vector<CaptureMonitorViewportSpec> viewports;
    size_t primaryHostIndex = 0;
    bool usePerMonitorWindows = false;

    bool valid() const noexcept {
        return !viewports.empty() && logicalCanvasSize.cx > 0 && logicalCanvasSize.cy > 0;
    }

    const CaptureMonitorViewportSpec* primaryViewport() const noexcept {
        if (viewports.empty()) return nullptr;
        return &viewports[(std::min)(primaryHostIndex, viewports.size() - 1)];
    }
};

/// 单帧动态视觉影响区域快照（位于统一逻辑画布坐标系 [0..vw, 0..vh]）
struct CaptureFrameVisualBounds {
    bool fullRedrawAllMonitors = false;
    std::vector<D2D1_RECT_F> activeRects;
};

/// 单个视口的增量渲染与 Present1 脏矩形计划
struct CaptureViewportDirtyPlan {
    bool dirty = false;
    bool fullViewport = false;
    std::vector<RECT> presentDirtyRects; // 位于该视口局部像素坐标系 [0..width, 0..height]
};

namespace multi_monitor_policy {

inline constexpr double kMaxDirtyRectMergeCount = 8.0;
inline constexpr float kDirtyRectInflatePx = 6.0f;
inline constexpr float kGlassShadowPadSideDip = 24.0f;
inline constexpr float kGlassShadowPadTopDip = 24.0f;
inline constexpr float kGlassShadowPadBottomDip = 38.0f; // 完整覆盖 FloatingGlassBar 最外层底影 (expand=20 + dy=15 + AA)
inline constexpr uint32_t kMinPresentIntervalMsFallback = 4u; // 无 WaitableObject 时最高 250Hz 上限，防 1000Hz 鼠标灌爆队列
inline constexpr uint32_t kWarpAdapterVendorId = 0x1414u;
inline constexpr uint32_t kWarpAdapterDeviceId = 0x008Cu;

/// 按 FloatingGlassBar 真实光学投影扩散范围外扩矩形，确保 FLIP_SEQUENTIAL Present1 与分层窗脏区绝不截断底部投影或残留残影
inline D2D1_RECT_F expandRectForGlassShadow(const D2D1_RECT_F& r, float scale) noexcept {
    if (r.right <= r.left || r.bottom <= r.top) return D2D1::RectF(0, 0, 0, 0);
    const float s = (std::max)(1.0f, scale);
    return D2D1::RectF(
        r.left - kGlassShadowPadSideDip * s,
        r.top - kGlassShadowPadTopDip * s,
        r.right + kGlassShadowPadSideDip * s,
        r.bottom + kGlassShadowPadBottomDip * s);
}

/// 纯策略：判定 DXGI 适配器是否为软件光栅化适配器（Microsoft Basic Render Driver / WARP）
inline constexpr bool isSoftwareDxgiAdapter(
    uint32_t vendorId,
    uint32_t deviceId,
    uint32_t dxgiAdapterFlags) noexcept {
    if ((dxgiAdapterFlags & static_cast<uint32_t>(DXGI_ADAPTER_FLAG_SOFTWARE)) != 0u) {
        return true;
    }
    return vendorId == kWarpAdapterVendorId && deviceId == kWarpAdapterDeviceId;
}

/// 纯策略：基于适配器可读描述字符串判定是否为 WARP/软件渲染后端（辅助诊断与离线单测）
inline bool isSoftwareAdapterDescription(std::string_view description) noexcept {
    auto containsAsciiInsensitive = [](std::string_view hay, std::string_view needle) noexcept {
        if (needle.empty() || hay.size() < needle.size()) return false;
        auto toLower = [](char ch) noexcept -> char {
            return (ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch - 'A' + 'a') : ch;
        };
        for (size_t i = 0; i + needle.size() <= hay.size(); ++i) {
            bool match = true;
            for (size_t j = 0; j < needle.size(); ++j) {
                if (toLower(hay[i + j]) != toLower(needle[j])) {
                    match = false;
                    break;
                }
            }
            if (match) return true;
        }
        return false;
    };
    return containsAsciiInsensitive(description, "[warp]") ||
           containsAsciiInsensitive(description, "0x1414:0x008c") ||
           containsAsciiInsensitive(description, "microsoft basic render driver") ||
           containsAsciiInsensitive(description, "software");
}

/// 纯策略：是否启用 FloatingGlassBar 轻量投影路径（仅纯 CPU WARP/软件光栅化后端收敛投影层数）。
/// 由于毛玻璃折射层已升级为 0 离屏 PushLayer 的 ID2D1BitmapBrush 单 Pass 圆角直绘，
/// 硬件 GPU 拖动工具栏期间不再降级，彻底消除鼠标按下瞬间毛玻璃熄灭闪烁与全屏浮岛连带变白板。
inline constexpr bool shouldUseFastGlassMode(
    [[maybe_unused]] bool isDraggingToolbar,
    bool isSoftwareAdapter) noexcept {
    return isSoftwareAdapter;
}

/// 拖拽工具栏静态场景缓存指纹键（SSOT）：任意一项变动即自动失效重烘焙，杜绝画面过期
struct ToolbarDragSceneCacheKey {
    int viewportW = 0;
    int viewportH = 0;
    int logicalOffsetX = 0;
    int logicalOffsetY = 0;
    LONG selLeft = 0;
    LONG selTop = 0;
    LONG selRight = 0;
    LONG selBottom = 0;
    int cornerRadiusDeciPx = 0;
    int dpiScaleMilli = 1000;
    bool beautyEnabled = false;
    int beautyStyle = 0;
    int beautyMacTheme = 0;
    int beautyBg = 0;
    int beautyPadding = 0;
    int beautyRadiusDeciPx = 0;
    uint8_t beautyTornMask = 0;
    bool beautyMinBorder = false;
    bool beautyMinShadow = false;
    size_t markupElementCount = 0;
    uint64_t markupRevision = 0;
    uint32_t activeElementId = 0;
    bool historyMode = false;
    int historyIndex = 0;
    int overlayMode = 0;

    bool operator==(const ToolbarDragSceneCacheKey&) const noexcept = default;
};

/// 纯策略：当前截图会话状态是否允许启用拖拽工具栏静态场景缓存快路径
inline constexpr bool canUseToolbarDragSceneCache(
    bool isDraggingToolbar,
    bool isSelectedOrMarkingState,
    bool isLongImageMode,
    bool collageActive,
    bool modelessPinEdit,
    bool hasInteractiveCanvasMutation,
    bool isEditingText) noexcept {
    return isDraggingToolbar &&
           isSelectedOrMarkingState &&
           !isLongImageMode &&
           !collageActive &&
           !modelessPinEdit &&
           !hasInteractiveCanvasMutation &&
           !isEditingText;
}

/// 纯策略：判定当前已烘焙静态场景缓存位图是否可直接复用
inline bool isToolbarDragSceneCacheValid(
    bool hasCachedBitmap,
    const ToolbarDragSceneCacheKey& cachedKey,
    const ToolbarDragSceneCacheKey& currentKey,
    bool markupCacheDirty) noexcept {
    return hasCachedBitmap && !markupCacheDirty && (cachedKey == currentKey);
}

inline bool rectContainsPoint(const RECT& r, POINT pt) noexcept {
    return pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom;
}

inline bool rectsIntersectF(const D2D1_RECT_F& a, const D2D1_RECT_F& b) noexcept {
    if (a.right <= a.left || a.bottom <= a.top || b.right <= b.left || b.bottom <= b.top) {
        return false;
    }
    return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
}

inline D2D1_RECT_F expandRectF(const D2D1_RECT_F& r, float pad) noexcept {
    if (r.right <= r.left || r.bottom <= r.top) return D2D1::RectF(0, 0, 0, 0);
    return D2D1::RectF(r.left - pad, r.top - pad, r.right + pad, r.bottom + pad);
}

inline bool isValidRectF(const D2D1_RECT_F& r) noexcept {
    return r.right > r.left + 0.01f && r.bottom > r.top + 0.01f;
}

/// 根据虚拟桌面边界与枚举到的物理显示器列表，构建 Per-Monitor 覆盖层拓扑计划（SSOT）
/// - 当 allowPerMonitor == true 且存在 >= 2 块互不重复的有效物理屏时，启用 Per-Monitor 独立窗口模式；
/// - 否则自动生成精确匹配 virtualBounds 的单视口计划，保持行为 100% 一致。
inline CaptureMultiMonitorPlan buildCaptureMonitorViewports(
    const RECT& virtualBounds,
    const std::vector<RECT>& rawMonitors,
    POINT cursorScreen,
    const std::vector<float>& monitorScales = {},
    bool allowPerMonitor = true) {
    CaptureMultiMonitorPlan plan{};
    const int vw = (std::max)(1, static_cast<int>(virtualBounds.right - virtualBounds.left));
    const int vh = (std::max)(1, static_cast<int>(virtualBounds.bottom - virtualBounds.top));
    plan.virtualOrigin = {virtualBounds.left, virtualBounds.top};
    plan.logicalCanvasSize = {vw, vh};

    std::vector<CaptureMonitorViewportSpec> sanitized;
    sanitized.reserve(rawMonitors.size());

    if (allowPerMonitor) {
        for (size_t i = 0; i < rawMonitors.size(); ++i) {
            const RECT& raw = rawMonitors[i];
            RECT clipped{
                (std::max)(virtualBounds.left, raw.left),
                (std::max)(virtualBounds.top, raw.top),
                (std::min)(virtualBounds.right, raw.right),
                (std::min)(virtualBounds.bottom, raw.bottom)
            };
            const int mw = static_cast<int>(clipped.right - clipped.left);
            const int mh = static_cast<int>(clipped.bottom - clipped.top);
            if (mw < 64 || mh < 64) continue;

            bool duplicate = false;
            for (const auto& existing : sanitized) {
                if (existing.screenRect.left == clipped.left &&
                    existing.screenRect.top == clipped.top &&
                    existing.screenRect.right == clipped.right &&
                    existing.screenRect.bottom == clipped.bottom) {
                    duplicate = true;
                    break;
                }
            }
            if (duplicate) continue;

            CaptureMonitorViewportSpec spec{};
            spec.screenRect = clipped;
            spec.logicalOffsetX = static_cast<int>(clipped.left - virtualBounds.left);
            spec.logicalOffsetY = static_cast<int>(clipped.top - virtualBounds.top);
            spec.width = mw;
            spec.height = mh;
            spec.uiScale = (i < monitorScales.size() && monitorScales[i] > 0.1f)
                ? std::clamp(monitorScales[i], 1.0f, 5.0f)
                : 1.0f;
            sanitized.push_back(spec);
        }
    }

    if (sanitized.size() >= 2) {
        size_t primaryIdx = 0;
        bool foundCursorMonitor = false;
        for (size_t i = 0; i < sanitized.size(); ++i) {
            if (rectContainsPoint(sanitized[i].screenRect, cursorScreen)) {
                primaryIdx = i;
                foundCursorMonitor = true;
                break;
            }
        }
        if (!foundCursorMonitor) {
            // 次优先：包含系统主屏原点 (0,0) 的物理显示器
            for (size_t i = 0; i < sanitized.size(); ++i) {
                if (rectContainsPoint(sanitized[i].screenRect, POINT{0, 0})) {
                    primaryIdx = i;
                    break;
                }
            }
        }
        sanitized[primaryIdx].isPrimaryHost = true;
        plan.viewports = std::move(sanitized);
        plan.primaryHostIndex = primaryIdx;
        plan.usePerMonitorWindows = true;
        return plan;
    }

    // 单屏或自定义范围模式：退化为单个恰好覆盖 virtualBounds 的主视口
    CaptureMonitorViewportSpec single{};
    single.screenRect = virtualBounds;
    single.logicalOffsetX = 0;
    single.logicalOffsetY = 0;
    single.width = vw;
    single.height = vh;
    single.uiScale = (!monitorScales.empty() && monitorScales.front() > 0.1f)
        ? std::clamp(monitorScales.front(), 1.0f, 5.0f)
        : 1.0f;
    single.isPrimaryHost = true;
    plan.viewports.push_back(single);
    plan.primaryHostIndex = 0;
    plan.usePerMonitorWindows = false;
    return plan;
}

/// 将任意视口窗口客户端坐标无损换算到统一逻辑画布坐标（支持负坐标及跨屏 SetCapture 拖拽）
inline POINT translateViewportClientToLogical(
    POINT viewportClientPt,
    const CaptureMonitorViewportSpec& vp) noexcept {
    return POINT{
        viewportClientPt.x + vp.logicalOffsetX,
        viewportClientPt.y + vp.logicalOffsetY
    };
}

/// 将统一逻辑画布坐标换算回屏幕绝对坐标
inline POINT translateLogicalToScreen(POINT logicalPt, POINT virtualOrigin) noexcept {
    return POINT{
        logicalPt.x + virtualOrigin.x,
        logicalPt.y + virtualOrigin.y
    };
}

/// 将屏幕绝对坐标换算到统一逻辑画布坐标
inline POINT translateScreenToLogical(POINT screenPt, POINT virtualOrigin) noexcept {
    return POINT{
        screenPt.x - virtualOrigin.x,
        screenPt.y - virtualOrigin.y
    };
}

/// 计算物理显示器抓屏区域列表（用于 freezeScreen 跳过异构多屏拼接中的空气死区）
/// 返回每个需要抓取的物理屏在虚拟桌面画布中的局部矩形 (x, y, w, h) 与对应的屏幕绝对起点 (screenX, screenY)。
struct CaptureFreezeMonitorSlice {
    int screenX = 0;
    int screenY = 0;
    int dstX = 0;
    int dstY = 0;
    int width = 0;
    int height = 0;
};

inline std::vector<CaptureFreezeMonitorSlice> buildFreezeCaptureSlices(
    const RECT& virtualBounds,
    const std::vector<RECT>& rawMonitors) {
    std::vector<CaptureFreezeMonitorSlice> slices;
    const int vw = static_cast<int>(virtualBounds.right - virtualBounds.left);
    const int vh = static_cast<int>(virtualBounds.bottom - virtualBounds.top);
    if (vw <= 0 || vh <= 0) return slices;

    slices.reserve(rawMonitors.size());
    for (const RECT& raw : rawMonitors) {
        const LONG l = (std::max)(virtualBounds.left, raw.left);
        const LONG t = (std::max)(virtualBounds.top, raw.top);
        const LONG r = (std::min)(virtualBounds.right, raw.right);
        const LONG b = (std::min)(virtualBounds.bottom, raw.bottom);
        if (r <= l || b <= t) continue;
        CaptureFreezeMonitorSlice s{};
        s.screenX = static_cast<int>(l);
        s.screenY = static_cast<int>(t);
        s.dstX = static_cast<int>(l - virtualBounds.left);
        s.dstY = static_cast<int>(t - virtualBounds.top);
        s.width = static_cast<int>(r - l);
        s.height = static_cast<int>(b - t);
        slices.push_back(s);
    }

    if (slices.empty()) {
        CaptureFreezeMonitorSlice fallback{};
        fallback.screenX = static_cast<int>(virtualBounds.left);
        fallback.screenY = static_cast<int>(virtualBounds.top);
        fallback.dstX = 0;
        fallback.dstY = 0;
        fallback.width = vw;
        fallback.height = vh;
        slices.push_back(fallback);
    }
    return slices;
}

/// 统计物理屏有效像素面积与虚拟桌面外接大矩形面积之比（测试与诊断用）
inline double computeDeadVoidRatio(
    const RECT& virtualBounds,
    const std::vector<CaptureMonitorViewportSpec>& viewports) noexcept {
    const double totalArea =
        static_cast<double>((std::max)(0L, virtualBounds.right - virtualBounds.left)) *
        static_cast<double>((std::max)(0L, virtualBounds.bottom - virtualBounds.top));
    if (totalArea <= 1.0) return 0.0;
    double activeArea = 0.0;
    for (const auto& vp : viewports) {
        activeArea += static_cast<double>((std::max)(0, vp.width)) *
                      static_cast<double>((std::max)(0, vp.height));
    }
    return std::clamp(1.0 - (activeArea / totalArea), 0.0, 1.0);
}

/// 按物理显示器计算本帧需要重绘的脏视口及局部 Present1 脏矩形集合：
/// - 只有与「prevFrame.activeRects ∪ currFrame.activeRects」相交的物理显示器才会被标记为 dirty；
/// - 其余与变动区域无交集的副屏 dirty == false，渲染器完全跳过 BeginDraw/EndDraw/Present！
inline std::vector<CaptureViewportDirtyPlan> computePerMonitorDirtyPlans(
    const std::vector<CaptureMonitorViewportSpec>& viewports,
    const CaptureFrameVisualBounds& prevFrame,
    const CaptureFrameVisualBounds& currFrame,
    bool forceAllDirty) {
    std::vector<CaptureViewportDirtyPlan> plans(viewports.size());
    if (viewports.empty()) return plans;

    const bool allFull = forceAllDirty || prevFrame.fullRedrawAllMonitors || currFrame.fullRedrawAllMonitors;
    if (allFull) {
        for (size_t i = 0; i < viewports.size(); ++i) {
            plans[i].dirty = true;
            plans[i].fullViewport = true;
        }
        return plans;
    }

    auto accumulateRects = [&](const std::vector<D2D1_RECT_F>& rects) {
        for (const auto& raw : rects) {
            if (!isValidRectF(raw)) continue;
            const D2D1_RECT_F padded = expandRectF(raw, kDirtyRectInflatePx);
            for (size_t i = 0; i < viewports.size(); ++i) {
                const auto& vp = viewports[i];
                const D2D1_RECT_F vpLogical = D2D1::RectF(
                    static_cast<float>(vp.logicalOffsetX),
                    static_cast<float>(vp.logicalOffsetY),
                    static_cast<float>(vp.logicalOffsetX + vp.width),
                    static_cast<float>(vp.logicalOffsetY + vp.height));
                if (!rectsIntersectF(padded, vpLogical)) continue;

                const LONG lx0 = std::clamp<LONG>(
                    static_cast<LONG>(std::floor((std::max)(padded.left, vpLogical.left) - vpLogical.left)),
                    0L, static_cast<LONG>(vp.width));
                const LONG ly0 = std::clamp<LONG>(
                    static_cast<LONG>(std::floor((std::max)(padded.top, vpLogical.top) - vpLogical.top)),
                    0L, static_cast<LONG>(vp.height));
                const LONG lx1 = std::clamp<LONG>(
                    static_cast<LONG>(std::ceil((std::min)(padded.right, vpLogical.right) - vpLogical.left)),
                    lx0, static_cast<LONG>(vp.width));
                const LONG ly1 = std::clamp<LONG>(
                    static_cast<LONG>(std::ceil((std::min)(padded.bottom, vpLogical.bottom) - vpLogical.top)),
                    ly0, static_cast<LONG>(vp.height));
                if (lx1 <= lx0 || ly1 <= ly0) continue;

                plans[i].dirty = true;
                plans[i].presentDirtyRects.push_back(RECT{lx0, ly0, lx1, ly1});
            }
        }
    };

    accumulateRects(prevFrame.activeRects);
    accumulateRects(currFrame.activeRects);

    // 合并过碎的局部脏矩形，并在单屏脏区覆盖面积超过 75% 时收拢为全视口提交，避免 DWM 脏区拆解过碎
    for (size_t i = 0; i < viewports.size(); ++i) {
        auto& plan = plans[i];
        if (!plan.dirty) continue;
        const auto& vp = viewports[i];
        if (plan.presentDirtyRects.empty()) {
            plan.fullViewport = true;
            continue;
        }
        RECT unionRc = plan.presentDirtyRects.front();
        for (size_t k = 1; k < plan.presentDirtyRects.size(); ++k) {
            const RECT& r = plan.presentDirtyRects[k];
            unionRc.left = (std::min)(unionRc.left, r.left);
            unionRc.top = (std::min)(unionRc.top, r.top);
            unionRc.right = (std::max)(unionRc.right, r.right);
            unionRc.bottom = (std::max)(unionRc.bottom, r.bottom);
        }
        const double vpArea = static_cast<double>(vp.width) * static_cast<double>(vp.height);
        const double unionArea =
            static_cast<double>(unionRc.right - unionRc.left) *
            static_cast<double>(unionRc.bottom - unionRc.top);
        if (vpArea > 0.0 && (unionArea / vpArea) >= 0.75) {
            plan.fullViewport = true;
            plan.presentDirtyRects.clear();
        } else if (plan.presentDirtyRects.size() > static_cast<size_t>(kMaxDirtyRectMergeCount)) {
            plan.presentDirtyRects.clear();
            plan.presentDirtyRects.push_back(unionRc);
        }
    }

    return plans;
}

/// 刷新率自适应帧步调：根据物理显示器刷新率（默认 60Hz，高刷屏 120/144/240Hz）计算理想最小帧间隔
inline double resolveFramePacingIntervalMs(uint32_t displayRefreshHz) noexcept {
    const uint32_t clampedHz = std::clamp(displayRefreshHz == 0u ? 60u : displayRefreshHz, 30u, 360u);
    // 取单帧刷新周期的 55% 作为合并窗口，既确保永不错过下一个 VSync，又彻底挡住 1000Hz 鼠标连环灌队列
    return std::clamp((1000.0 / static_cast<double>(clampedHz)) * 0.55, 1.5, 12.0);
}

/// 判定在给定的时间间隔与 GPU WaitableObject 就绪状态下，本次输入是否应立刻呈现还是合并到步调定时帧
/// （历史契约保留供既有策略单测使用；运行时 invalidate() 严禁在非呈现路径消费 WaitableObject 信号量）
inline bool shouldDeferPresentForPacing(
    bool hasWaitableLatencyObject,
    bool waitableObjectSignaled,
    double elapsedSinceLastPresentMs,
    double pacingIntervalMs,
    bool urgentFullSync) noexcept {
    if (urgentFullSync) return false;
    if (hasWaitableLatencyObject && !waitableObjectSignaled) {
        return true;
    }
    return elapsedSinceLastPresentMs >= 0.0 && elapsedSinceLastPresentMs < pacingIntervalMs;
}

/// 纯 QPC 帧步调决策（用于 CaptureRenderer::invalidate）：
/// 严禁在 invalidate() 中调用 WaitForSingleObject(frameLatencyWaitableObject, 0)！
/// DXGI FrameLatencyWaitableObject 是信号量（每次 WAIT_OBJECT_0 减 1，仅对应 SwapChain Present 完成后加 1），
/// 在高频 WM_MOUSEMOVE 中轮询会永久耗尽未呈现副屏信号量并提前耗尽当前屏令牌，把拖框锁死在粗粒度 SetTimer (15.6~31.2ms)。
/// 改为纯 QPC 步调：越过 pacingIntervalMs 立即 InvalidateRect 零延迟直通，窗口内仅合并并挂接精确剩余时长尾帧定时器。
inline bool shouldDeferInvalidateForPacing(
    double elapsedSinceLastPresentMs,
    double pacingIntervalMs,
    bool urgentFullSync) noexcept {
    if (urgentFullSync || pacingIntervalMs <= 0.0) return false;
    return elapsedSinceLastPresentMs >= 0.0 && elapsedSinceLastPresentMs < pacingIntervalMs;
}

/// 计算步调合并窗口内的精确剩余尾帧定时器毫秒数（保证在鼠标停止后及时补绘最终位置）
inline UINT resolveRemainingPacingDelayMs(
    double elapsedSinceLastPresentMs,
    double pacingIntervalMs) noexcept {
    if (pacingIntervalMs <= 0.0) return 1u;
    const double clampedElapsed = (std::max)(0.0, elapsedSinceLastPresentMs);
    const double remaining = (std::max)(1.0, pacingIntervalMs - clampedElapsed);
    const double bounded = (std::min)(remaining, (std::max)(1.0, pacingIntervalMs));
    return (std::max)(1u, static_cast<UINT>(std::ceil(bounded)));
}

/// DXGI WaitableObject 1:1 配对守卫：仅允许对本帧真正标脏且即将 Present 的视口执行有界等待，
/// 彻底杜绝闲置副屏信号量被耗尽归零（#506 / #513 / #514）。
inline constexpr bool shouldWaitForFrameLatencyBeforePresent(
    bool hasWaitableLatencyObject,
    bool viewportDirty,
    bool swapChainReady) noexcept {
    return hasWaitableLatencyObject && viewportDirty && swapChainReady;
}

/// 与 WindowElementDetector.h::WM_CAPTURE_ELEMENT_REFINED 对齐（CaptureOverlay.cpp 含编译期 static_assert 守卫）
inline constexpr UINT kCaptureElementRefinedMsg = WM_APP + 76;

/// 判定消息是否携带触发视口局部客户端鼠标坐标（需平移为统一逻辑画布坐标）
inline constexpr bool isViewportClientMouseMessage(UINT msg) noexcept {
    return msg == WM_MOUSEMOVE || msg == WM_LBUTTONDOWN || msg == WM_LBUTTONUP ||
           msg == WM_LBUTTONDBLCLK || msg == WM_RBUTTONDOWN || msg == WM_RBUTTONUP ||
           msg == WM_MBUTTONDOWN || msg == WM_MBUTTONUP || msg == WM_XBUTTONDOWN ||
           msg == WM_XBUTTONUP;
}

/// Per-Monitor 多窗口消息路由白名单（根治 #502 副屏 WM_NCHITTEST 转发给主屏返回 HTNOWHERE 导致跨屏无法截图）：
/// - 只有真正的交互输入、滚轮、光标、键盘、IME 与捕获中断消息才归一路由至主宿主 m_input；
/// - 窗口生命周期与非客户区几何消息（WM_NCHITTEST / WM_NCCREATE / WM_CREATE / WM_NCCALCSIZE /
///   WM_WINDOWPOSCHANGING / WM_WINDOWPOSCHANGED / WM_SHOWWINDOW / WM_MOVE / WM_SIZE / WM_NCACTIVATE / WM_NCPAINT 等）
///   必须由各自真实的 hwnd 直走 DefWindowProcW(hwnd, ...)，严禁替副屏视口去调用 DefWindowProcW(primaryHwnd, ...)！
inline constexpr bool shouldRouteMessageToPrimaryInput(UINT msg, bool isPrimaryHost) noexcept {
    if (isViewportClientMouseMessage(msg)) {
        return true;
    }
    switch (msg) {
        case WM_SETCURSOR:
        case WM_MOUSEWHEEL:
        case WM_MOUSEHWHEEL:
        case WM_KEYDOWN:
        case WM_KEYUP:
        case WM_SYSKEYDOWN:
        case WM_SYSKEYUP:
        case WM_CHAR:
        case WM_IME_STARTCOMPOSITION:
        case WM_IME_COMPOSITION:
        case WM_IME_ENDCOMPOSITION:
        case WM_IME_CHAR:
        case WM_IME_SETCONTEXT:
        case WM_IME_NOTIFY:
        case WM_IME_REQUEST:
        case WM_INPUTLANGCHANGE:
        case WM_CAPTURECHANGED:
        case WM_CANCELMODE:
            return true;
        case WM_TIMER:
        case WM_SETFOCUS:
        case WM_ACTIVATE:
        case kCaptureElementRefinedMsg:
            return isPrimaryHost;
        default:
            return false;
    }
}

/// 判定上传底图是否属于「超视口文档图像」（例如长截图精修工作台，1919x1710 或 1920x24000）：
/// 若图像任一维度超出当前视口拓扑的逻辑覆盖范围，严禁进入 uploadMultiViewportBitmaps 按显示器视口矩形裁切，
/// 必须上传完整文档至 m_screenBitmap / m_screenTiles 供可滚动缩放画布无损渲染（根治 #512 下半屏黑屏）。
inline bool shouldUploadFullDocumentBitmap(
    int imageWidth,
    int imageHeight,
    const std::vector<CaptureMonitorViewportSpec>& viewports) noexcept {
    if (imageWidth <= 0 || imageHeight <= 0 || viewports.empty()) {
        return false;
    }
    if (viewports.size() == 1) {
        const auto& vp = viewports.front();
        return imageWidth > vp.width || imageHeight > vp.height;
    }
    int maxRight = 0;
    int maxBottom = 0;
    for (const auto& vp : viewports) {
        maxRight = (std::max)(maxRight, vp.logicalOffsetX + vp.width);
        maxBottom = (std::max)(maxBottom, vp.logicalOffsetY + vp.height);
    }
    return imageWidth > maxRight || imageHeight > maxBottom;
}

/// 判定两个快捷键避让障碍物列表是否发生实质变化（过滤 < 2px 微抖动，避免每帧无意义驱动第二分层窗）
inline bool hasMaterialAvoidanceChange(
    const std::vector<RECT>& prevObstacles,
    const std::vector<RECT>& nextObstacles,
    int tolerancePx = 2) noexcept {
    if (prevObstacles.size() != nextObstacles.size()) return true;
    for (size_t i = 0; i < prevObstacles.size(); ++i) {
        const RECT& a = prevObstacles[i];
        const RECT& b = nextObstacles[i];
        if (std::abs(a.left - b.left) > tolerancePx ||
            std::abs(a.top - b.top) > tolerancePx ||
            std::abs(a.right - b.right) > tolerancePx ||
            std::abs(a.bottom - b.bottom) > tolerancePx) {
            return true;
        }
    }
    return false;
}

/// 解析 /capture/overlayRenderer 配置值为强类型偏好枚举（非法或未知值回落 Auto）
inline constexpr CaptureOverlayRendererPreference parseOverlayRendererPreference(
    std::string_view raw) noexcept {
    if (raw == "dcomp" || raw == "directcomp" || raw == "directcomposition") {
        return CaptureOverlayRendererPreference::DirectComposition;
    }
    if (raw == "software" || raw == "software_d2d" || raw == "sw") {
        return CaptureOverlayRendererPreference::Software;
    }
    return CaptureOverlayRendererPreference::Auto;
}

/// 将渲染偏好枚举序列化为规范配置字符串（1:1 对齐 schema.rs 与 config.json）
inline constexpr const char* overlayRendererPreferenceToString(
    CaptureOverlayRendererPreference pref) noexcept {
    switch (pref) {
        case CaptureOverlayRendererPreference::DirectComposition: return "dcomp";
        case CaptureOverlayRendererPreference::Software:          return "software";
        case CaptureOverlayRendererPreference::Auto:
        default:                                                  return "auto";
    }
}

/// 纯策略：决定截图覆盖层 HWND 扩展样式
/// - layeredPerPixelAlpha == true（非模态贴图二次标注）：启用 WS_EX_LAYERED 逐像素透明；
/// - useDirectComposition == true（默认不透明全屏/多屏）：启用 WS_EX_NOREDIRECTIONBITMAP，
///   走 DWM DirectComposition 合成树（与 Win11 Snipping Tool 同源），彻底绕开裸全屏 HWND
///   DirectFlip / NVIDIA MPO 扫描输出黑屏缺陷并净省每屏 GDI 重定向显存；
/// - useDirectComposition == false（Software D2D 兼容模式）：不带 WS_EX_NOREDIRECTIONBITMAP，
///   保障 ID2D1HwndRenderTarget 100% 正常可见。
inline constexpr DWORD resolveCaptureOverlayExStyle(
    bool layeredPerPixelAlpha,
    bool useDirectComposition = true) noexcept {
    if (layeredPerPixelAlpha) {
        return WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
    }
    return useDirectComposition
        ? (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP)
        : (WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
}

/// 纯策略：决定非模态逐像素透明覆盖层（贴图二次标注 / 历史剪贴板重新标注）的 HWND 扩展样式
/// - useDirectComposition == true：启用 WS_EX_NOREDIRECTIONBITMAP + GPU DirectComposition PREMULTIPLIED 硬件合成
///   （彻底告别 4K 纯 CPU ID2D1DCRenderTarget + UpdateLayeredWindowIndirect 40-90ms 卡顿，实现 120-240FPS 丝滑扩画布）；
/// - useDirectComposition == false：无损降级为 WS_EX_LAYERED 软件分层兜底通道。
inline constexpr DWORD resolveTransparentOverlayExStyle(
    bool useDirectComposition) noexcept {
    return useDirectComposition
        ? (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP)
        : (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED);
}

/// DXGI 规范硬门禁：判定当前视口能否合法调用携带非空 pDirtyRects 的 Present1
/// - 按微软 DXGI 契约：FLIP_DISCARD 呈现后不保留后缓冲内容，绝不允许传 pDirtyRects；
/// - 仅当 SwapEffect == DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL、首帧已完成全量提交、
///   非全视口重绘且存在非空脏矩形时返回 true，其余一律强制走全帧 Present(0, 0)。
inline bool canUsePartialPresent1(
    DXGI_SWAP_EFFECT swapEffect,
    bool hasPresentedOnce,
    const CaptureViewportDirtyPlan& dirtyPlan) noexcept {
    return swapEffect == DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL &&
           hasPresentedOnce &&
           !dirtyPlan.fullViewport &&
           !dirtyPlan.presentDirtyRects.empty();
}

/// 将 DXGI SwapChain AlphaMode 1:1 映射为 Direct2D Target Bitmap 兼容 AlphaMode
inline constexpr D2D1_ALPHA_MODE resolveD2DAlphaModeForSwapChain(
    DXGI_ALPHA_MODE dxgiAlphaMode) noexcept {
    return (dxgiAlphaMode == DXGI_ALPHA_MODE_IGNORE)
        ? D2D1_ALPHA_MODE_IGNORE
        : D2D1_ALPHA_MODE_PREMULTIPLIED;
}

/// 将 DXGI_SWAP_EFFECT 转为可读纯 ASCII 标签（供首帧诊断日志输出）
inline constexpr const char* swapEffectToString(DXGI_SWAP_EFFECT effect) noexcept {
    switch (effect) {
        case DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL: return "flip_sequential";
        case DXGI_SWAP_EFFECT_FLIP_DISCARD:    return "flip_discard";
        case DXGI_SWAP_EFFECT_SEQUENTIAL:      return "sequential";
        case DXGI_SWAP_EFFECT_DISCARD:         return "discard";
        default:                               return "unknown";
    }
}

} // namespace multi_monitor_policy

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTUREMULTIMONITORPOLICY_H
