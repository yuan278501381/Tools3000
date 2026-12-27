#pragma once

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include "core/accessibility/OverlayUiaProvider.h"

#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>
#include <type_traits>
#include <vector>

namespace tools3000::capture {

enum class ShortcutHintContext {
    CaptureSelecting,    // 1. 未选区刚呼出阶段
    CaptureDragging,     // 2. 拖拽选区阶段
    CaptureSelected,     // 3. 选区已锁定/调整阶段
    CaptureMarking,      // 4. 正在进行几何/箭头标注阶段
    CaptureMarkingNumber,// 5. 正在进行序号标记 (可拖拽引出箭头)
    CaptureEditingText,  // 6. 正在编辑文字/输入阶段
    RecordSelecting,
    ScrollCapture,
    Recording,
    RecordingPaused,
};

struct ShortcutHintItem {
    std::wstring key;
    std::wstring label;
};

/// 快捷键 HUD 几何避让障碍物优先级分层（方案 H1）
enum class ShortcutAvoidPriority : std::uint8_t {
    Soft = 0, // 截图选区本体等软避让区（尽量不盖，但必要时可让步；支持全屏四角覆盖豁免）
    Hard = 1, // 活跃交互浮层（stylePopover / sliderPopup / dropdownMenu / openSubmenu / sizeMenu / toolbarCustomizer / historyRecall / firstRunGuide / qrResultPopup / 主副侧工具栏 / 录屏底座 / 取色放大镜 / 光标缓冲），绝对优先避让且永不全局豁免
};

struct ShortcutAvoidObstacle {
    RECT rect{};
    ShortcutAvoidPriority priority = ShortcutAvoidPriority::Hard;
};

/// Click-through contextual shortcut HUD anchored to the lower-left of the
/// active monitor. Defaults to a razor-thin Obsidian Ink single-row capsule
/// (compact mode) with on-demand '?' expansion to the full cheat-sheet matrix,
/// proximity/overlap ghost auto-fade, and zero idle window cost when hidden.
class ShortcutHintOverlay {
public:
    static constexpr BYTE kOpaqueLayeredAlpha = 255;
    static constexpr BYTE kGhostLayeredAlpha = 30;
    static constexpr BYTE kHiddenLayeredAlpha = 0;
    static constexpr float kCursorFadeBufferDip = 24.0f;

    static ShortcutHintOverlay& instance();

    void show(ShortcutHintContext context, POINT anchor = {LONG_MIN, LONG_MIN},
              const std::vector<RECT>& avoidRects = {});
    template <typename Obstacles = std::vector<ShortcutAvoidObstacle>,
              std::enable_if_t<std::is_same_v<Obstacles, std::vector<ShortcutAvoidObstacle>>, int> = 0>
    void show(ShortcutHintContext context, POINT anchor, const Obstacles& obstacles) {
        showObstacles(context, anchor, obstacles);
    }

    void updateAvoidance(const std::vector<RECT>& avoidRects);
    template <typename Obstacles = std::vector<ShortcutAvoidObstacle>,
              std::enable_if_t<std::is_same_v<Obstacles, std::vector<ShortcutAvoidObstacle>>, int> = 0>
    void updateAvoidance(const Obstacles& obstacles) {
        updateAvoidanceObstacles(obstacles);
    }
    void setExpanded(bool expanded);
    void refreshBindings();
    void toggleExpanded();
    bool isExpanded() const noexcept { return m_expanded.load(std::memory_order_acquire); }
    void hide();
    void reloadTheme();
    void shutdown() { hide(); }
    bool isVisible() const;
    RECT getBounds() const;
    RECT getAnimatedWindowBounds() const;
    bool isAnimating() const noexcept { return m_animating.load(std::memory_order_acquire); }
    BYTE currentLayeredAlpha() const noexcept { return m_currentLayeredAlpha.load(std::memory_order_acquire); }
    BYTE targetLayeredAlpha() const noexcept { return m_targetLayeredAlpha.load(std::memory_order_acquire); }
    void stepAnimationForTest(float dtSeconds);
    std::vector<ShortcutHintItem> getItemsForContext(ShortcutHintContext context) const { return itemsFor(context); }
    std::vector<ShortcutHintItem> getVisibleItemsForContext(ShortcutHintContext context) const {
        return getVisibleItemsForContext(context, isExpanded());
    }
    std::vector<ShortcutHintItem> getVisibleItemsForContext(ShortcutHintContext context, bool expanded) const;

    using OwnerActiveChecker = bool (*)(ShortcutHintContext context);
    void setOwnerActiveChecker(OwnerActiveChecker checker) { m_ownerActiveChecker = checker; }

    using RecordingActiveChecker = bool (*)();
    void setRecordingActiveChecker(RecordingActiveChecker checker) noexcept {
        m_recordingActiveChecker.store(checker, std::memory_order_release);
    }

    /// 计算微晶操作提示卡片的最佳布局点位与几何避让 (供渲染与自动化测试调用)
    static POINT computeOptimalPosition(int width, int height, const RECT& workArea, float scale,
                                        const std::vector<RECT>& avoidRects);

    /// 计算分级障碍物下的最佳布局点位（硬冲突绝对压倒软冲突，Hard 障碍物永不全局豁免）
    template <typename Obstacles = std::vector<ShortcutAvoidObstacle>,
              std::enable_if_t<std::is_same_v<Obstacles, std::vector<ShortcutAvoidObstacle>>, int> = 0>
    static POINT computeOptimalPosition(int width, int height, const RECT& workArea, float scale,
                                        const Obstacles& obstacles) {
        return computeOptimalPositionObstacles(width, height, workArea, scale, obstacles);
    }

    /// 判定障碍物是否为自由鼠标光标合成安全框（非真实工具栏/弹窗/放大镜/选区），
    /// 防止快捷键胶囊随自由移动的鼠标满屏瞬移，近场防遮挡统一交由平滑透视淡隐处理。
    static bool isSyntheticCursorAvoidObstacle(
        const ShortcutAvoidObstacle& obstacle,
        POINT cursorPos,
        bool hasCursor,
        float scale) noexcept;

    /// 过滤自由鼠标光标合成框，仅保留真正驱动几何避让的实体 UI 与选区障碍物
    static std::vector<ShortcutAvoidObstacle> filterPositionAvoidObstacles(
        const std::vector<ShortcutAvoidObstacle>& obstacles,
        POINT cursorPos,
        bool hasCursor,
        float scale);

    /// 判断避让矩形是否覆盖工作区全部 4 个角落（如全屏截图、最大化窗口选区或全屏录屏区，SSOT）
    static bool isGlobalCoverageObstacle(const RECT& avoid, const RECT& workArea,
                                         int width, int height, float scale) noexcept;

    /// 计算近场光标（含 24px 缓冲）或局部障碍物残余重叠下的目标分层窗口透明度
    /// （全屏/覆盖四角大选区与全屏录屏区恒定保持 255 满清晰，绝不误触发半隐身发灰）
    static BYTE computeTargetAlpha(const RECT& hudBounds,
                                   const RECT& workArea,
                                   const std::vector<RECT>& avoidRects,
                                   POINT cursorPos,
                                   bool hasCursor,
                                   float scale) noexcept;

    static BYTE computeTargetAlpha(const RECT& hudBounds,
                                   const std::vector<RECT>& avoidRects,
                                   POINT cursorPos,
                                   bool hasCursor,
                                   float scale) noexcept;

    /// 分级障碍物目标透明度计算：
    /// 1. 与任意 Hard 活跃交互浮层实际相交 -> 返回 0 (kHiddenLayeredAlpha) 彻底零灰雾淡出；
    /// 2. 无 Hard 撞车但鼠标进入 24px 近场缓冲带 -> 返回 kGhostLayeredAlpha (30)；
    /// 3. 无 Hard 撞车且光标远离，与非全局 Soft 局部选区相交 -> 返回 kGhostLayeredAlpha (30)；
    /// 4. 全屏/覆盖四角 Soft 选区或无重叠 -> 保持 kOpaqueLayeredAlpha (255)。
    template <typename Obstacles = std::vector<ShortcutAvoidObstacle>,
              std::enable_if_t<std::is_same_v<Obstacles, std::vector<ShortcutAvoidObstacle>>, int> = 0>
    static BYTE computeTargetAlpha(const RECT& hudBounds,
                                   const RECT& workArea,
                                   const Obstacles& obstacles,
                                   POINT cursorPos,
                                   bool hasCursor,
                                   float scale) noexcept {
        return computeTargetAlphaObstacles(hudBounds, workArea, obstacles, cursorPos, hasCursor, scale);
    }

    template <typename Obstacles = std::vector<ShortcutAvoidObstacle>,
              std::enable_if_t<std::is_same_v<Obstacles, std::vector<ShortcutAvoidObstacle>>, int> = 0>
    static BYTE computeTargetAlpha(const RECT& hudBounds,
                                   const Obstacles& obstacles,
                                   POINT cursorPos,
                                   bool hasCursor,
                                   float scale) noexcept {
        return computeTargetAlphaObstacles(hudBounds, RECT{0, 0, 0, 0}, obstacles, cursorPos, hasCursor, scale);
    }

private:
    struct PositionedItem {
        ShortcutHintItem item;
        float x = 0.0f;
        float y = 0.0f;
        float keyWidth = 0.0f;
        float labelWidth = 0.0f;
        float labelX = 0.0f;
    };

    ShortcutHintOverlay() = default;
    ~ShortcutHintOverlay() { hide(); }

    bool createWindow();
    bool createResources(float scale);
    bool hasExplicitCheckerFor(ShortcutHintContext context) const noexcept;
    bool checkOwnerActive(ShortcutHintContext context) const;
    std::vector<ShortcutHintItem> itemsFor(ShortcutHintContext context) const;
    std::vector<ShortcutHintItem> compactItemsFor(ShortcutHintContext context) const;
    bool contextSupportsExpand(ShortcutHintContext context) const;
    std::wstring headerTitleFor(ShortcutHintContext context) const;
    float measureText(const std::wstring& text, IDWriteTextFormat* format) const;
    bool layout(ShortcutHintContext context, const std::vector<ShortcutHintItem>& items,
                int workWidth, float scale, int& width, int& height);
    bool layoutCompact(ShortcutHintContext context, const std::vector<ShortcutHintItem>& items,
                       int workWidth, float scale, int& width, int& height);
    bool layoutExpanded(ShortcutHintContext context, const std::vector<ShortcutHintItem>& items,
                        int workWidth, float scale, int& width, int& height);
    void render(int retryDepth = 0);
    void discardResources();
    void showObstacles(ShortcutHintContext context, POINT anchor,
                       const std::vector<ShortcutAvoidObstacle>& obstacles);
    void updateAvoidanceObstacles(const std::vector<ShortcutAvoidObstacle>& obstacles);
    static POINT computeOptimalPositionObstacles(int width, int height, const RECT& workArea, float scale,
                                                 const std::vector<ShortcutAvoidObstacle>& obstacles);
    static BYTE computeTargetAlphaObstacles(const RECT& hudBounds,
                                            const RECT& workArea,
                                            const std::vector<ShortcutAvoidObstacle>& obstacles,
                                            POINT cursorPos,
                                            bool hasCursor,
                                            float scale) noexcept;
    std::vector<ShortcutAvoidObstacle> effectiveAvoidObstacles() const;
    std::vector<ShortcutAvoidObstacle> rawAvoidObstaclesSnapshot() const;
    void syncPosition();
    void updateProximityFadeTarget(bool allowAnimate);
    void applyLayeredPositionAndAlpha(int x, int y, BYTE alpha);
    void startOrSnapToTarget(POINT targetPos, bool allowAnimate);
    void advanceAnimation(float dtSeconds);
    std::vector<tools3000::core::accessibility::OverlayUiaAction> accessibilityActions() const;
    static LRESULT CALLBACK wndProc(HWND hwnd, UINT message, WPARAM wParam, LPARAM lParam);

    HWND m_hwnd = nullptr;
    HINSTANCE m_module = nullptr;
    ShortcutHintContext m_context = ShortcutHintContext::CaptureSelecting;
    std::atomic<bool> m_hasContext{false};
    std::atomic<bool> m_expanded{false};
    bool m_observedOwnerActive = false;
    OwnerActiveChecker m_ownerActiveChecker = nullptr;
    std::atomic<RecordingActiveChecker> m_recordingActiveChecker{nullptr};
    RECT m_workArea{};
    float m_scale = 1.0f;
    int m_width = 0;
    int m_height = 0;
    POINT m_targetPos{0, 0};
    float m_animX = 0.0f;
    float m_animY = 0.0f;
    float m_animAlpha = static_cast<float>(kOpaqueLayeredAlpha);
    std::atomic<BYTE> m_currentLayeredAlpha{kOpaqueLayeredAlpha};
    std::atomic<BYTE> m_targetLayeredAlpha{kOpaqueLayeredAlpha};
    std::atomic<bool> m_animating{false};
    ULONGLONG m_lastAnimTick = 0;
    mutable std::mutex m_avoidMutex;
    std::vector<ShortcutAvoidObstacle> m_avoidObstacles;
    POINT m_initialCursorPos{LONG_MIN, LONG_MIN};
    POINT m_trackedCursorPos{LONG_MIN, LONG_MIN};
    bool m_hasTrackedCursor = false;
    std::vector<PositionedItem> m_items;
    std::vector<float> m_compactDotXs;
    bool m_compactLayout = true;
    bool m_hasToggleBadge = false;
    PositionedItem m_toggleItem{};
    D2D1_RECT_F m_toggleChipRect = {};
    float m_toggleDividerX = 0.0f;
    float m_footerDividerY = 0.0f;
    std::wstring m_headerTitle;
    std::wstring m_headerBadge;
    bool m_twoColumnLayout = false;
    float m_columnDividerX = 0.0f;
    float m_headerDividerY = 0.0f;
    D2D1_RECT_F m_cardRect = {};

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_keyFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_labelFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_compactKeyFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_compactLabelFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_headerFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_badgeFormat;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_panelBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_outerBorderBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_borderBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_keyBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_keyBevelBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_keyBorderBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_keyTextBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_labelBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dividerBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_toggleChipBgBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_toggleChipBorderBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_toggleChipTextBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_headerBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_accentBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_sheenBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_scratchBrush;
};

}  // namespace tools3000::capture
