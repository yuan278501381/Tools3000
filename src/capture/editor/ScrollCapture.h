#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScrollCapture — 长截图（智能滚动截图 + 上下固定栏剥离 + 多频带共识拼接）
//
// 职责:
//   1. 自动闭环滚动并连续捕获，自适应调整滚轮步长保持黄金重叠率
//   2. 自动识别并剥离顶部固定栏 (Sticky Header) 与底部固定栏 (Sticky Footer)
//   3. 多频带模板共识匹配 (Multi-Band Consensus Matching)，抵抗重复卡片干扰
//   4. 支持暂停/继续、触底驻留确认与手动滚轮无缝补截 (Hybrid Auto + Manual)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SCROLLCAPTURE_H
#define TOOLS3000_CAPTURE_SCROLLCAPTURE_H

#include <windows.h>
#include <opencv2/core.hpp>
#include <vector>
#include <string>
#include <functional>
#include <atomic>
#include <cstddef>
#include <thread>
#include <memory>
#include <mutex>
#include <condition_variable>
#include <optional>
#include <filesystem>

#include "capture/core/CaptureBackend.h"
#include "core/utils/ReapableThreadSlot.h"

namespace tools3000::capture {

/// 自动滚动自发 SendInput 滚轮事件专属标识（"T3SC"），
/// 供瞬态低级鼠标钩子 100% 区分引擎自动滚动与用户真实物理滚轮介入。
inline constexpr ULONG_PTR kScrollCaptureWheelExtraTag = 0x54335343u;

/// 长截图触发模式
enum class ScrollMode {
    Auto,       // 自动滚动 + 手动滚轮混合接管
    Manual,     // 纯手动逐帧触发
    Horizontal, // 用户水平滚动，锁定垂直坐标
    FreePan,    // 用户在二维画布上平移
};

/// 自动滚动速度三档预设（FastStone / PixPin 标配，支持采集期线程安全实时热切换）
enum class ScrollSpeedPreset : std::uint8_t {
    Slow = 0,   // 慢速（懒加载友好，适配公众号/小红书/Notion 等延迟出图网页）
    Normal = 1, // 标准（默认黄金平衡）
    Fast = 2,   // 快速（纯文档/代码/聊天极速扫屏）
};

/// 滚动速度档位对应的运行参数快照（纯策略值，支持离线单测）
struct ScrollSpeedProfile {
    int delayMs = 260;              // 每次滚轮后的基础等待毫秒数
    int settleStepMs = 38;          // 运动沉降门禁探测间隔
    int maxSettleSteps = 4;         // 运动沉降最大步数
    double targetDeltaFrac = 0.38;  // 每步目标位移占动态可视高度比例
    int maxWheelNotches = 5;        // 单步最大滚轮格数上限
};

/// 长截图运行期实时状态（供悬浮控制台 HUD 展示）
enum class ScrollRuntimeState {
    Idle,
    AutoScrolling,  // 正在自动向下滚动采集中
    PausedManual,   // 用户主动暂停自动滚动，支持手动滚轮自由补截
    HoldAtBottom,   // 自动滚动已停滞/触底并驻留，等待用户确认完成或手动滚轮补截
};

/// 长截图结束动作意图
enum class ScrollFinishAction {
    Confirm,    // 完成并按默认设置复制/自动保存（零切屏直出）
    Copy,       // 显式完成并强制复制到剪贴板 (Ctrl+C)
    Pin,        // 完成并立即置顶贴图 (Ctrl+T)
    SaveAs,     // 完成并弹出另存为对话框 (Ctrl+S)
    QuickSave,  // 一键快速保存到默认目录 (Ctrl+Shift+S)
    Cancelled,  // 用户主动取消并丢弃本次采集 (Esc)
    Annotate,   // 按需打开全功能长图精修与标注工作台（保留完整原图与当前四边裁切点）
    Ocr,        // 完成裁切后直接送入 OCR 文字识别窗口
};

/// 四边无损裁切区间（原图像素坐标，0 表示该边未修改）
struct ScrollCropRect {
    int topRow = 0;
    int bottomRow = 0;
    int leftCol = 0;
    int rightCol = 0;
};

/// 长截图选项
struct ScrollCaptureOptions {
    ScrollMode mode = ScrollMode::Auto;
    int scrollDelayMs = 260;        // 每次滚动后基础等待（毫秒）
    int scrollAmount = 3;           // 初始滚动格数（WM_MOUSEWHEEL delta 倍数）
    int maxFrames = 250;            // 最大帧数上限（防止无限滚动，同时支持超长对话/网页）
    bool interactiveHoldAtBottom = false; // 交互式桌面长截图：触底/停滞时驻留待确认而非瞬间闪退
    std::size_t maxOutputBytes = 256ull * 1024ull * 1024ull; // 最终图像字节预算
    // 采集分段在内存中的上限。超过后以原始像素分段写入当前用户的临时目录，
    // 完成时顺序回读，避免同时持有整套分段和最终拼接图。
    std::size_t maxInMemoryStagingBytes = 32ull * 1024ull * 1024ull;
    // Empty selects the current user's Windows temp directory. Tests and
    // managed hosts may supply an existing private directory to make disk-full
    // and permission failures deterministic; it is never created implicitly.
    std::filesystem::path stagingDirectory;
    int overlapPercent = 20;        // 兜底默认重叠区域百分比
    bool manualBackgroundPolling = true; // 纵向手动模式下自动起 30Hz 后台抓帧线程紧跟用户滚轮/方向键（仅纯同步单步 memory 单测跳过）
    bool forceManualPollForMemoryTest = false; // 仅供单元测试在 memory 后端上验证 Manual 后台抓帧线程
    // 显式指定进入会话时是否立即开启自动滚动；未指定时保持兼容（Auto=true，Manual/Horizontal/FreePan=false）
    std::optional<bool> startAutoScroll;
    RECT captureRect{};             // 截图区域（屏幕物理坐标）
    // 判断指定屏幕坐标是否位于悬浮控制台热区（解耦 UI 层，避免反向依赖与光标抢夺）
    std::function<bool(POINT)> isUiHotZone;
};

/// 长截图结果
struct ScrollCaptureResult {
    bool success = false;
    bool cancelled = false;
    ScrollFinishAction action = ScrollFinishAction::Confirm;
    cv::Mat stitchedImage;          // 拼接后的最终图像（Annotate 模式保留完整未裁切原图）
    int frameCount = 0;             // 实际捕获帧数
    int cropTopRow = 0;             // 实时胶片舱原位顶部裁切起始行（0 表示未修改顶部）
    int cropBottomRow = 0;          // 实时胶片舱原位底部裁切结束行（0 表示完整到底部）
    int cropLeftCol = 0;            // 实时胶片舱原位左侧裁切起始列（0 表示未修改左侧）
    int cropRightCol = 0;           // 实时胶片舱原位右侧裁切结束列（0 表示完整到右侧）
    std::string errorMessage;
};

/// 实时全景缩略胶片快照（恒定窄宽 + 有界高度，不破坏 32 MiB 分段暂存与有界尾部预览契约）
struct ScrollFilmstripSnapshot {
    cv::Mat bgra;                   // BGRA 全景缩略带（从第 1 行到当前最后 1 行）
    int fullWidth = 0;              // 对应原图总宽度
    int fullHeight = 0;             // 对应原图总高度
    std::uint64_t revision = 0;     // 增量变更代际号
};

/// 纵向滚动中检测到的左右静态侧栏几何信息（支持离线单测）
struct ScrollStaticHorizontalMargins {
    int leftCols = 0;               // 左侧静态侧栏宽度（含紧贴正文边界的分隔线）
    int rightCols = 0;              // 右侧静态侧栏宽度（含紧贴正文边界的分隔线）
    int leftDividerCols = 0;        // 左侧栏紧贴正文边界需保留的分隔线列数 (0..2)
    int rightDividerCols = 0;       // 右侧栏紧贴正文边界需保留的分隔线列数 (0..2)
    bool leftHasStrongEvidence = false;  // 左侧具备独立底色或明确竖分隔线等强证据
    bool rightHasStrongEvidence = false; // 右侧具备独立底色或明确竖分隔线等强证据
    double dynamicMeanDiff = 0.0;   // 剔除静态侧栏后的动态主内容区前后帧差异均值
};

/// 迷你地图 / 胶片舱实时视口雷达快照（只读线程安全）
struct ScrollViewportRadar {
    int canvasWidth = 0;
    int canvasHeight = 0;
    int viewX = 0;                  // 当前视口在拼接画布中的归一化像素坐标 (0 <= viewX <= canvasWidth - viewWidth)
    int viewY = 0;
    int viewWidth = 0;
    int viewHeight = 0;
    bool valid = false;
    bool extendedEdgeFlash = false; // 最近刚发生向上/向左等反向扩展
};

/// 相邻两帧滚动过渡分析结果
struct ScrollFrameTransition {
    bool isUnchanged = false;       // 动态内容核心区静止（未滚动或已到底部）
    bool isBackwardScroll = false;  // 检测到反向向上回滚（手动回滚或触底弹性回弹）
    bool matched = false;           // 多频带共识正向匹配成功
    int scrollDelta = 0;            // 内容向上滚动的像素位移 (> 0)
    int signedScrollDelta = 0;      // 有符号像素位移（正=内容上移/视口向下，负=内容下移/视口向上）
    int topRevealRows = 0;          // 向上回滚揭示的新增顶部行数（单帧视角 >= 0）
    int stickyTopRows = 0;          // 顶部固定栏像素高度
    int stickyBottomRows = 0;       // 底部固定栏像素高度
    int stickyLeftCols = 0;         // 左侧静态侧栏像素宽度
    int stickyRightCols = 0;        // 右侧静态侧栏像素宽度
    int trimPrevBottomRows = 0;     // 拼接前需从上一分段尾部裁除的固定底栏行数
    int lowerStartRow = 0;          // 新帧参与拼接的起始行号 (offset)
    double confidence = 0.0;        // 共识置信度
};

/// 进度回调仅传递最近的有界预览，避免每帧重建整张长图。
using ScrollProgressCallback = std::function<void(const cv::Mat& recentPreview, int currentFrame)>;

class ScrollCapture {
public:
    static ScrollCapture& instance();

    /// 开始长截图
    void start(const ScrollCaptureOptions& options);

    /// 同步停止并交付结果（默认 Confirm）
    void stop(ScrollFinishAction action = ScrollFinishAction::Confirm);

    /// 异步请求结束长截图并指定后续动作（不阻塞 UI 线程）
    void requestFinish(ScrollFinishAction action = ScrollFinishAction::Confirm);

    /// 同步取消并丢弃当前长截图
    void cancel();

    /// 异步请求取消长截图（不阻塞 UI 线程）
    void requestCancel();

    /// 暂停/继续自动滚动（暂停期间自动开启手动滚轮检测补截；横向模式支持双通道自动右滚，全向模式保持纯手动）
    void pause();
    void resume();
    void togglePause();
    bool isPaused() const;
    bool setAutoScrollEnabled(bool enabled) noexcept;
    bool toggleAutoScroll() noexcept;

    /// 会话内无感热切换拼接方向（纵向 Auto / 横向 Horizontal / 全向 FreePan）：
    /// 保持选区 captureRect 与覆盖层零闪烁；若之前已采 >1 帧则重置画布至当前画面并经 outCanvasWasReset 告知 UI。
    bool switchDirection(ScrollMode targetMode, bool* outCanvasWasReset = nullptr);

    /// 通知引擎检测到用户真实物理滚轮输入（无锁原子，安全可从低级鼠标钩子或测试直接调用）：
    /// 若当前处于自动滚动态，立即无感交棒至手动补截态，彻底杜绝人机双滚叠撞与反向回滚拔河。
    void notifyUserManualWheelInput() noexcept;

    /// 应用退出时取消并回收，不触发完成回调。
    void shutdown();

    /// 手动模式下，显式触发截取当前帧
    void captureCurrentFrame();

    /// 离线多帧拼接辅助接口（供算法测试与批处理复用，具备固定栏剥离与共识匹配能力）
    cv::Mat stitchFrames(const std::vector<cv::Mat>& frames, int overlapPercent = 20) const;

    /// 分析相邻两帧的滚动位移与上下左右固定栏尺寸（正向与反向均精确测距）
    ScrollFrameTransition analyzeFrameTransition(const cv::Mat& upper, const cv::Mat& lower) const;

    /// 纯函数：检测纵向滚动场景下的左右静态侧栏（IDE/微信/飞书固定列表与固定滚动条），支持离线单测
    static ScrollStaticHorizontalMargins detectStaticHorizontalMargins(
        const cv::Mat& upper, const cv::Mat& lower,
        int stickyTop = 0, int stickyBottom = 0);

    /// 获取当前实时视口在整张拼接画布中的只读雷达快照（线程安全，供迷你地图/胶片舱渲染）
    ScrollViewportRadar viewportRadar() const noexcept;

    /// 设置进度回调
    void setProgressCallback(ScrollProgressCallback cb) { m_progressCb = std::move(cb); }

    /// 设置完成回调
    void setCompletionCallback(std::function<void(const ScrollCaptureResult&)> cb) { m_completionCb = std::move(cb); }

    /// 查询运行状态与实时尺寸统计
    bool isRunning() const { return m_running.load(std::memory_order_acquire); }
    bool isAutoScrolling() const { return m_autoScrolling.load(std::memory_order_acquire); }
    ScrollMode mode() const { return m_mode.load(std::memory_order_acquire); }
    bool isPanCapture() const {
        const auto current = mode();
        return current == ScrollMode::Horizontal || current == ScrollMode::FreePan;
    }
    ScrollRuntimeState runtimeState() const { return m_runtimeState.load(std::memory_order_acquire); }
    int currentFrameCount() const { return m_frameCount.load(std::memory_order_acquire); }
    std::uint64_t lastScrollTooFastTickMs() const noexcept { return m_lastTooFastTickMs.load(std::memory_order_acquire); }
    bool isOverlapLost() const noexcept { return m_overlapLost.load(std::memory_order_acquire); }
    bool wasPausedByUserWheel() const noexcept { return m_pausedByUserWheel.load(std::memory_order_acquire); }
    SIZE stitchedDimensions() const;

    /// 自动滚动速度三档策略查询与运行期热切换（线程安全）
    static ScrollSpeedProfile speedProfileFor(ScrollSpeedPreset preset, int baseDelayMs = 260) noexcept;
    ScrollSpeedPreset scrollSpeedPreset() const noexcept { return m_speedPreset.load(std::memory_order_acquire); }
    void setScrollSpeedPreset(ScrollSpeedPreset preset) noexcept { m_speedPreset.store(preset, std::memory_order_release); }
    ScrollSpeedPreset cycleScrollSpeed() noexcept;

    /// 一键撤回最后一段拼接内容（仅当分段数 >= 2 时生效，同步回退缩略胶片与裁切边界，支持继续手滚补截）
    bool canUndoLastSegment() const noexcept;
    bool undoLastSegment();

    /// 获取当前实时全景缩略胶片快照（若 revision 未变化则直接返回 false，零拷贝）
    bool copyFilmstripSnapshot(ScrollFilmstripSnapshot& outSnapshot, std::uint64_t knownRevision = 0) const;

    /// 零整图克隆：按需提取当前拼接原图以 centerRow 为中心上下各 halfBandRows 行的 1:1 原始像素条带 (BGRA)，
    /// 兼容内存分段 (m_segments) 与磁盘溢出分段 (m_spilledSegments)，供高清裁切放大带实时绘制。
    bool copySourceBandAroundRow(int centerRow,
                                 int halfBandRows,
                                 cv::Mat& outBgra,
                                 int& outStartRow,
                                 int* outFullWidth = nullptr,
                                 int* outFullHeight = nullptr) const;

    /// 零整图克隆：按需提取当前拼接原图以 cutCol 为中心左右各 halfBandCols 列的 1:1 原始像素条带 (BGRA)，
    /// 支持横向/全向左右裁切放大带实时绘制；可选传入 centerRow/halfBandRows 限定垂直窗口避免超长图全高读盘。
    bool copySourceBandAroundCol(int cutCol,
                                 int halfBandCols,
                                 cv::Mat& outBgra,
                                 int& outStartCol,
                                 int* outFullWidth = nullptr,
                                 int* outFullHeight = nullptr,
                                 int centerRow = -1,
                                 int halfBandRows = 0,
                                 int* outStartRow = nullptr) const;

    /// 同步侧边胶片舱原位顶/底或四边裁切区间（原图像素坐标，0 表示未修改）
    void setPendingCropRows(int topRow, int bottomRow) noexcept;
    std::pair<int, int> pendingCropRows() const noexcept;
    void setPendingCropRect(int topRow, int bottomRow, int leftCol, int rightCol) noexcept;
    ScrollCropRect pendingCropRect() const noexcept;

private:
    ScrollCapture() = default;
    ~ScrollCapture() {
        m_autoScrolling = false;
        m_running = false;
        if (m_scrollThread.joinable()) m_scrollThread.join();
    }

    /// 统一工作线程调度（支持会话内热切换纵向 / 横向 / 全向而不退出线程）
    void workerLoop();
    /// 自动滚动 + 手动补截混合工作循环
    void autoScrollLoop(std::uint64_t directionGen, std::string& outError);
    void panCaptureLoop(std::uint64_t directionGen, std::string& outError);

    /// 截取当前区域
    cv::Mat captureRegion(const RECT& rect);

    /// 检测是否到达底部（排除固定顶栏/底栏后的核心区静止）
    bool isAtBottom(const cv::Mat& current, const cv::Mat& previous) const;

    /// 找两帧之间的最佳拼接线（兼容旧接口）
    int findStitchOffset(const cv::Mat& upper, const cv::Mat& lower) const;

    void appendFrame(const cv::Mat& frame,
                     const ScrollFrameTransition* precomputed = nullptr,
                     int forceResyncStartRow = -1);
    void handleBackwardVerticalFrame(const cv::Mat& frame, const ScrollFrameTransition& tr);
    void prependFrame(const cv::Mat& frame, const ScrollFrameTransition& tr, int prependRows);
    int firstSegmentRows() const;
    int lastSegmentRows() const;
    void trimFirstSegmentTopRows(int trimRows, std::size_t rowBytes);
    void trimLastSegmentBottomRows(int trimRows, std::size_t rowBytes);
    void featherSpilledBoundary(const cv::Mat& fullCurrFrame, int currOffset, std::size_t rowBytes);
    void featherSpilledTopBoundary(cv::Mat& newHeadSegment, const cv::Mat& fullCurrFrame,
                                   int seamRowInFrame, std::size_t rowBytes);
    bool isDuplicateOfStitchedTail(const cv::Mat& newDynamic, int trimPrevRows) const;
    cv::Mat buildStitchedImage() const;
    cv::Mat buildRecentPreview(int maxRows) const;
    void deliverCompletion(const std::string& error = {});
    bool spillResidentSegments();
    bool appendSpilledSegment(const cv::Mat& segment);
    bool prependSpilledSegment(const cv::Mat& segment);
    void appendFilmstripSegmentLocked(const cv::Mat& segment, int trimPrevRows, int totalRowsAfter);
    void prependFilmstripSegmentLocked(const cv::Mat& segment, int trimTopRows, int totalRowsAfter);
    void updateStaticSidebarsLocked(const cv::Mat& prevFrame, const cv::Mat& currFrame,
                                    const ScrollFrameTransition& tr);
    void applySidebarSuppressionToSegmentLocked(cv::Mat& segment, bool isPrepend, bool firstTransitionBlend);
    void updateVerticalRadarLocked(bool extendedEdgeFlash);
    void updatePanRadar(int canvasW, int canvasH, int viewX, int viewY, int viewW, int viewH,
                        bool extendedEdgeFlash);
    void resetViewportRadar();
    void clearStorage();

    static constexpr int kFilmstripMaxWidthPx = 420;
    static constexpr int kFilmstripMaxHeightPx = 6144;
    static constexpr std::uint64_t kRadarEdgeFlashDurationMs = 650ULL;

    struct SpilledSegment {
        std::uint64_t offset = 0;
        int rows = 0;
    };

    mutable std::recursive_mutex m_captureMutex;
    std::atomic<bool> m_running{false};
    std::atomic<bool> m_autoScrolling{false};
    std::atomic<bool> m_workerInLoop{false};
    std::atomic<ScrollRuntimeState> m_runtimeState{ScrollRuntimeState::Idle};
    std::atomic<ScrollFinishAction> m_finishAction{ScrollFinishAction::Confirm};
    std::atomic<bool> m_resumeNudgeCursor{false};
    tools3000::core::ReapableThreadSlot m_scrollThread;
    ScrollCaptureOptions m_options;
    std::vector<cv::Mat> m_headSegments;         // 向上越顶前插分段（倒序存储：back() 为逻辑最顶段）
    std::vector<cv::Mat> m_segments;             // 首帧及向下追加分段（正序存储：back() 为逻辑最底段）
    std::size_t m_segmentBytes = 0;
    std::size_t m_residentSegmentBytes = 0;
    std::vector<SpilledSegment> m_spilledHeadSegments; // 磁盘溢出态顶部前插分段（倒序存储）
    std::vector<SpilledSegment> m_spilledSegments;
    std::vector<bool> m_segmentWasPrepended;     // 每次新增段的方向记录（true=头插，false=尾追），供精准撤回
    std::filesystem::path m_spillPath;
    std::uint64_t m_spillWriteOffset = 0;
    std::atomic<int> m_segmentWidth{0};
    std::atomic<int> m_totalRows{0};
    int m_segmentType = -1;
    int m_knownStickyTop = 0;
    int m_knownStickyTopHits = 0;
    int m_knownStickyBottom = 0;
    int m_knownStickyBottomHits = 0;
    // 纵向双向世界坐标追踪状态（以首帧顶边为 y = 0）
    bool m_worldInitialized = false;
    int m_worldMinY = 0;
    int m_worldMaxY = 0;
    int m_currentViewTopY = 0;
    int m_currentViewHeight = 0;
    // 纵向静态左右侧栏无痕抑制状态
    int m_knownStickyLeftCols = 0;
    int m_knownStickyLeftDivider = 0;
    int m_knownStickyLeftHits = 0;
    cv::Vec3b m_knownStickyLeftBg{0, 0, 0};
    bool m_hasStickyLeftBg = false;
    int m_knownStickyRightCols = 0;
    int m_knownStickyRightDivider = 0;
    int m_knownStickyRightHits = 0;
    cv::Vec3b m_knownStickyRightBg{0, 0, 0};
    bool m_hasStickyRightBg = false;
    cv::Mat m_firstFrameTopRow;
    cv::Mat m_firstFrameBottomRow;
    bool m_firstDownwardSidebarBlended = false;
    bool m_firstUpwardSidebarBlended = false;
    // 实时迷你地图视口雷达状态（独立轻量互斥锁，UI 高频只读零阻塞）
    mutable std::mutex m_radarMutex;
    ScrollViewportRadar m_viewportRadar{};
    std::uint64_t m_radarEdgeFlashUntilMs = 0;
    std::string m_terminalError;
    cv::Mat m_lastFrame;
    std::unique_ptr<ICaptureBackend> m_captureBackend;
    std::atomic<int> m_frameCount{0};
    std::atomic<std::uint64_t> m_lastTooFastTickMs{0};
    std::atomic<bool> m_overlapLost{false};
    std::atomic<bool> m_pausedByUserWheel{false};
    std::atomic<bool> m_completionDelivered{false};
    std::atomic<bool> m_suppressCompletion{false};
    cv::Mat m_filmstripBgra;
    std::vector<int> m_filmstripSegEndRows;
    std::uint64_t m_filmstripRevision = 0;
    std::atomic<ScrollSpeedPreset> m_speedPreset{ScrollSpeedPreset::Normal};
    std::atomic<int> m_pendingCropTopRow{0};
    std::atomic<int> m_pendingCropBottomRow{0};
    std::atomic<int> m_pendingCropLeftCol{0};
    std::atomic<int> m_pendingCropRightCol{0};
    std::atomic<std::uint64_t> m_directionGen{0};
    std::atomic<int> m_panStickyLeftCols{0};
    std::atomic<int> m_panStickyTopRows{0};
    std::atomic<bool> m_panCanUndo{false};
    std::atomic<int> m_panUndoRequested{0};
    std::mutex m_panUndoMutex;
    std::condition_variable m_panUndoCv;
    std::uint64_t m_panUndoSeq = 0;
    bool m_panUndoLastResult = false;
    ScrollProgressCallback m_progressCb;
    std::function<void(const ScrollCaptureResult&)> m_completionCb;
    std::atomic<ScrollMode> m_mode{ScrollMode::Auto};
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_SCROLLCAPTURE_H
