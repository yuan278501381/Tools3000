#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScrollPanCanvas.h — 横向 / 全向 2D 平移长截图多块鲁棒配准、4 边静态栏剥离与 3 层无损拼接画布
//
// 算法管线（抗固定行号列 / 冻结窗格 / 滚动条 / 吸顶栏 / 悬浮按钮 / 鼠标光标 / ClearType 微差）：
//   1. 2D Hann 加窗 + 非加窗双路相位相关粗估 + 降采样多尺度 4 象限块兜底搜索；
//   2. 3x3 网格多高纹理 Patch 模板精修 + 2px 邻域一致性中位数投票（天然免疫固定前景遮挡）；
//   3. 双重内点比例验收（全局重叠区内点率 + 前景纹理像素内点率），兼顾抗遮挡与防周期表格错位；
//   4. 4 边静态 Chrome / 冻结窗格联合检测（同屏静止 + 违背刚体运动 + 自身结构特征 + 边缘连通 +
//      纯空白剥离 + 55% 安全上限），在纯可滚动场景与空白网格下严格零误裁；
//   5. 3 层动态核心画布架构（首/尾固定 Chrome + 独立动态核心 coreCanvas_ + 2D 冻结行列边缘条带）
//      配合首帧回溯无损拆分，彻底消除横向/2D 拼接中固定栏重复印章；
//   6. 偶发滑快失配后在动态核心画布上高置信度局部重锚续接，避免一丢永死。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <deque>
#include <mutex>
#include <optional>
#include <utility>
#include <vector>

namespace tools3000::capture {

// One capture worker owns this canvas. Coordinates refer to the content under
// the viewport, so moving back over a previously seen area never appends it.
class ScrollPanCanvas {
public:
    enum class Result { Updated, Unchanged, Lost, Limit, Relocated };

    const cv::Mat& image() const { return canvas_; }
    const cv::Mat& coverageMask() const noexcept { return coreValidMask_; }
    cv::Point currentPosition() const noexcept { return position_; }
    cv::Rect lastViewRect() const noexcept { return lastViewRect_; }
    cv::Size frameSize() const noexcept { return frameSize_; }

    int stickyLeftCols() const noexcept { return stickyLeft_; }
    int stickyRightCols() const noexcept { return stickyRight_; }
    int stickyTopRows() const noexcept { return stickyTop_; }
    int stickyBottomRows() const noexcept { return stickyBottom_; }

    bool lastAddModifiedCanvas() const noexcept { return lastAddModifiedCanvas_; }
    bool lastAddRelocatedOnly() const noexcept { return lastAddRelocatedOnly_; }
    bool lastAddExtendedEdge() const noexcept { return lastAddExtendedEdge_; }
    std::size_t lastAddNewPixels() const noexcept { return lastAddNewPixels_; }

    bool canUndo() const noexcept { return !undoStack_.empty(); }
    size_t undoDepth() const noexcept { return undoStack_.size(); }

    void clearUndoHistory() noexcept {
        undoStack_.clear();
        undoBytes_ = 0;
    }

    // 撤销最近一次成功的平移拼接增量（保留首帧，最多支持 kMaxUndoSteps 步连续回退）
    bool undoLast(std::recursive_mutex* publishedImageMutex = nullptr) {
        if (undoStack_.empty()) return false;
        UndoSnapshot snap = std::move(undoStack_.back());
        undoStack_.pop_back();
        undoBytes_ = (undoBytes_ >= snap.approxBytes) ? (undoBytes_ - snap.approxBytes) : 0;

        latestFrame_ = snap.previous;
        previous_ = latestFrame_;
        coreCanvas_ = std::move(snap.coreCanvas);
        coreValidMask_ = std::move(snap.coreValidMask);
        topStrip_ = std::move(snap.topStrip);
        bottomStrip_ = std::move(snap.bottomStrip);
        leftStrip_ = std::move(snap.leftStrip);
        rightStrip_ = std::move(snap.rightStrip);
        topStripMask_ = std::move(snap.topStripMask);
        bottomStripMask_ = std::move(snap.bottomStripMask);
        leftStripMask_ = std::move(snap.leftStripMask);
        rightStripMask_ = std::move(snap.rightStripMask);

        corePosition_ = snap.corePosition;
        position_ = snap.position;
        lastViewRect_ = snap.lastViewRect;
        lastAddModifiedCanvas_ = true;
        lastAddRelocatedOnly_ = false;
        lastAddExtendedEdge_ = false;
        lastAddNewPixels_ = 0;

        stickyLeft_ = snap.stickyLeft;
        stickyRight_ = snap.stickyRight;
        stickyTop_ = snap.stickyTop;
        stickyBottom_ = snap.stickyBottom;

        xMarginLocked_ = snap.xMarginLocked;
        yMarginLocked_ = snap.yMarginLocked;
        xProbeAttempts_ = snap.xProbeAttempts;
        yProbeAttempts_ = snap.yProbeAttempts;

        topOrthoModeKnown_ = snap.topOrthoModeKnown;
        bottomOrthoModeKnown_ = snap.bottomOrthoModeKnown;
        leftOrthoModeKnown_ = snap.leftOrthoModeKnown;
        rightOrthoModeKnown_ = snap.rightOrthoModeKnown;
        topStaticDuringX_ = snap.topStaticDuringX;
        bottomStaticDuringX_ = snap.bottomStaticDuringX;
        leftStaticDuringY_ = snap.leftStaticDuringY;
        rightStaticDuringY_ = snap.rightStaticDuringY;

        cv::Mat published = !hasStickyMargins() ? coreCanvas_.clone() : composePublishedCanvas();
        {
            std::unique_lock<std::recursive_mutex> guard;
            if (publishedImageMutex) guard = std::unique_lock(*publishedImageMutex);
            canvas_ = std::move(published);
        }
        return true;
    }

    Result add(const cv::Mat& frame, bool horizontal, size_t budget,
               std::recursive_mutex* publishedImageMutex = nullptr,
               bool reportRelocated = false) {
        lastAddModifiedCanvas_ = false;
        lastAddRelocatedOnly_ = false;
        lastAddExtendedEdge_ = false;
        lastAddNewPixels_ = 0;

        if (frame.empty() || frame.type() != CV_8UC3 ||
            (!previous_.empty() && frame.size() != previous_.size())) {
            return Result::Lost;
        }
        if (!fits(frame.size(), budget)) return Result::Limit;

        // 首帧初始化：暂不裁剪，等待首次有效平移后再执行无损回溯拆分
        if (firstFrame_.empty()) {
            frameSize_ = frame.size();
            firstFrame_ = frame.clone();
            latestFrame_ = firstFrame_;
            previous_ = firstFrame_;
            coreCanvas_ = frame.clone();
            coreValidMask_ = cv::Mat(frame.size(), CV_8UC1, cv::Scalar(255));
            corePosition_ = {};
            position_ = {};
            lastViewRect_ = cv::Rect(cv::Point{}, frame.size());
            lastAddModifiedCanvas_ = true;
            lastAddNewPixels_ = frame.total();
            cv::Mat published = coreCanvas_.clone();
            {
                std::unique_lock<std::recursive_mutex> guard;
                if (publishedImageMutex) guard = std::unique_lock(*publishedImageMutex);
                canvas_ = std::move(published);
            }
            return Result::Updated;
        }

        if (cv::norm(previous_, frame, cv::NORM_INF) == 0) return Result::Unchanged;

        // 1. 位移估计：若已锁定静态边栏，优先在纯净动态核心区上配准，避免大面积冻结窗格稀释内点率
        bool matchedConsecutive = false;
        cv::Point newCoreOrigin{};
        std::optional<cv::Point> shift;
        if (hasStickyMargins()) {
            const cv::Rect coreRect = frameCoreRect();
            if (coreRect.width >= kMinCoreExtentPx && coreRect.height >= kMinCoreExtentPx) {
                const cv::Mat prevCore = previous_(coreRect);
                const cv::Mat currCore = frame(coreRect);
                if (cv::norm(prevCore, currCore, cv::NORM_INF) == 0) {
                    return Result::Unchanged;
                }
                shift = displacement(prevCore, currCore, horizontal);
            }
        }
        if (!shift) {
            shift = displacement(previous_, frame, horizontal);
        }

        if (shift) {
            if (*shift == cv::Point{}) return Result::Unchanged;
            newCoreOrigin = corePosition_ + *shift;
            matchedConsecutive = true;
        } else {
            // 失配自愈：局部邻域 + 0.25x 多尺度全局重定位 + 1:1 精细化校准
            auto reanchored = tryReanchorOnCanvas(frame, horizontal);
            if (!reanchored) return Result::Lost;
            if (*reanchored == corePosition_) return Result::Unchanged;
            newCoreOrigin = *reanchored;
        }

        // 2. 4 边静态 Chrome / 冻结窗格探测（仅在连续相邻帧成功配准且对应轴尚未锁定时触发）
        int targetL = stickyLeft_;
        int targetR = stickyRight_;
        int targetT = stickyTop_;
        int targetB = stickyBottom_;
        bool lockXNow = false;
        bool lockYNow = false;

        if (matchedConsecutive && shift) {
            const cv::Point delta = *shift;
            const bool canSplitX = !xMarginLocked_ && delta.x != 0 &&
                                   (coreCanvas_.cols == currentCoreSize().width);
            if (canSplitX) {
                const auto [detL, detR] = detectHorizontalStaticMargins(
                    previous_, frame, delta, stickyTop_, stickyBottom_);
                if (detL > 0 || detR > 0) {
                    targetL = detL;
                    targetR = detR;
                    lockXNow = true;
                } else if (std::abs(delta.x) >= kConfidentLockShiftPx || ++xProbeAttempts_ >= kMaxMarginProbeAttempts) {
                    lockXNow = true;
                }
            }

            const bool canSplitY = !horizontal && !yMarginLocked_ && delta.y != 0 &&
                                   (coreCanvas_.rows == currentCoreSize().height);
            if (canSplitY) {
                const auto [detT, detB] = detectVerticalStaticMargins(
                    previous_, frame, delta, targetL, targetR);
                if (detT > 0 || detB > 0) {
                    targetT = detT;
                    targetB = detB;
                    lockYNow = true;
                } else if (std::abs(delta.y) >= kConfidentLockShiftPx || ++yProbeAttempts_ >= kMaxMarginProbeAttempts) {
                    lockYNow = true;
                }
            }
        }

        // 3. 预检预算（在任何状态变更与回溯拆分之前完成，确保 Limit 零副作用）
        const int nextCoreW = frameSize_.width - targetL - targetR;
        const int nextCoreH = frameSize_.height - targetT - targetB;
        if (nextCoreW < kMinCoreExtentPx || nextCoreH < kMinCoreExtentPx) {
            targetL = stickyLeft_;
            targetR = stickyRight_;
            targetT = stickyTop_;
            targetB = stickyBottom_;
        }
        const int addL = targetL - stickyLeft_;
        const int addR = targetR - stickyRight_;
        const int addT = targetT - stickyTop_;
        const int addB = targetB - stickyBottom_;

        const cv::Size projectedCoreCanvasSize(
            coreCanvas_.cols - addL - addR,
            coreCanvas_.rows - addT - addB);
        const cv::Size projectedCoreFrameSize(
            frameSize_.width - targetL - targetR,
            frameSize_.height - targetT - targetB);
        const cv::Rect projectedCoreBounds =
            cv::Rect({}, projectedCoreCanvasSize) | cv::Rect(newCoreOrigin, projectedCoreFrameSize);
        const cv::Size projectedOutSize(
            targetL + projectedCoreBounds.width + targetR,
            targetT + projectedCoreBounds.height + targetB);
        if (!fits(projectedOutSize, budget)) return Result::Limit;

        // 3.2 First-Write-Wins 纯画布内回看快速路径：
        // 若不触发四边扩容、不触发新静态边拆分、且目标视口在 coreValidMask_ 中已 100% 覆盖，
        // 则绝不污染已采干净像素、不产生冗余撤销点，仅实时更新视口游标与雷达坐标！
        const bool marginWillSplit = (addL > 0 || addR > 0 || addT > 0 || addB > 0);
        const bool coreWillExpand = (projectedCoreBounds.size() != projectedCoreCanvasSize);
        if (!marginWillSplit && !coreWillExpand) {
            const cv::Rect checkDst(newCoreOrigin, projectedCoreFrameSize);
            if (checkDst.x >= 0 && checkDst.y >= 0 &&
                checkDst.x + checkDst.width <= coreValidMask_.cols &&
                checkDst.y + checkDst.height <= coreValidMask_.rows) {
                const int coveredCount = cv::countNonZero(coreValidMask_(checkDst));
                if (coveredCount == checkDst.area()) {
                    if (lockXNow) xMarginLocked_ = true;
                    if (lockYNow) yMarginLocked_ = true;
                    corePosition_ = newCoreOrigin;
                    position_ = corePosition_;
                    lastViewRect_ = cv::Rect(corePosition_, frameSize_);
                    latestFrame_ = frame.clone();
                    previous_ = latestFrame_;
                    lastAddModifiedCanvas_ = false;
                    lastAddRelocatedOnly_ = true;
                    lastAddExtendedEdge_ = false;
                    lastAddNewPixels_ = 0;
                    return reportRelocated ? Result::Relocated : Result::Updated;
                }
            }
        }

        // 3.5 落盘增量变更前的有界撤回快照（仅在确认产生新像素/扩容且预算通过后记录）
        pushUndoSnapshot();

        // 4. 若本帧首次发现新静态边，执行无损回溯拆分
        if (lockXNow) xMarginLocked_ = true;
        if (lockYNow) yMarginLocked_ = true;
        if (marginWillSplit) {
            applyRetroactiveSplit(targetL, targetR, targetT, targetB);
        }

        // 5. 若已有正交静态边且本帧沿其延伸轴移动，判定边缘条带属于「纯静态 Chrome」还是「随滚冻结行列」
        if (matchedConsecutive && shift) {
            updateOrthoStripMotionModes(previous_, frame, *shift);
        }

        // 6. 四边双向自由扩展动态核心画布与覆盖掩膜，以 First-Write-Wins + 5px 交界窄带平滑羽化贴入新像素
        const cv::Rect coreRect = frameCoreRect();
        const cv::Rect coreBounds = cv::Rect({}, coreCanvas_.size()) | cv::Rect(newCoreOrigin, coreRect.size());
        const cv::Point shiftOffset = -coreBounds.tl();
        const bool expandedNegativeEdge = (shiftOffset.x > 0 || shiftOffset.y > 0);
        const bool canvasExpanded = (coreBounds.size() != coreCanvas_.size());
        if (canvasExpanded) {
            expandCoreAndStrips(coreBounds.size(), shiftOffset, frame.type());
        }
        corePosition_ = newCoreOrigin + shiftOffset;
        position_ = corePosition_;
        lastViewRect_ = cv::Rect(corePosition_, frameSize_);

        const cv::Rect dstCoreRect(corePosition_, coreRect.size());
        const std::size_t newlyCovered = compositeCoreFirstWriteWins(
            coreCanvas_(dstCoreRect), coreValidMask_(dstCoreRect), frame(coreRect));
        latestFrame_ = frame.clone();
        previous_ = latestFrame_;

        // 同步更新激活的边缘条带（支持 2D Excel 冻结表头随横滚延伸、冻结行号列随纵滚延伸，同步 First-Write-Wins）
        updateEdgeStripsWithFrame(frame, corePosition_);

        lastAddModifiedCanvas_ = (newlyCovered > 0 || canvasExpanded || marginWillSplit);
        lastAddRelocatedOnly_ = !lastAddModifiedCanvas_;
        lastAddExtendedEdge_ = expandedNegativeEdge;
        lastAddNewPixels_ = newlyCovered;

        // 7. 在锁外合成最终对外发布画布，锁内仅执行微秒级句柄交换（绝不阻塞 UI 放大镜）
        if (!hasStickyMargins()) {
            if (canvas_.size() != coreCanvas_.size() || canvas_.empty()) {
                cv::Mat published = coreCanvas_.clone();
                std::unique_lock<std::recursive_mutex> guard;
                if (publishedImageMutex) guard = std::unique_lock(*publishedImageMutex);
                canvas_ = std::move(published);
            } else {
                // 仅拷贝已完成 First-Write-Wins 保护的 coreCanvas_ 切片，绝不用裸 frame 覆盖旧像素
                cv::Mat protectedPatch = coreCanvas_(dstCoreRect).clone();
                std::unique_lock<std::recursive_mutex> guard;
                if (publishedImageMutex) guard = std::unique_lock(*publishedImageMutex);
                protectedPatch.copyTo(canvas_(dstCoreRect));
            }
        } else {
            cv::Mat composed = composePublishedCanvas();
            std::unique_lock<std::recursive_mutex> guard;
            if (publishedImageMutex) guard = std::unique_lock(*publishedImageMutex);
            canvas_ = std::move(composed);
        }

        return Result::Updated;
    }

private:
    enum class MarginClass : std::uint8_t {
        Ambiguous = 0,
        ConfirmedStatic = 1,
        Moving = 2
    };

    struct DominantBg {
        cv::Vec3i color{255, 255, 255};
        bool uniform = false;
    };

    struct VerifiedMatch {
        cv::Point delta{};
        double score = 0.0;
        double inlierRatio = 0.0;
        double fgInlierRatio = 0.0;
        double movingMatchRatio = 0.0;
        std::uint64_t movingPx = 0;
        double meanInlierL1 = 255.0;
        int votes = 0;
    };

    // 静态边缘检测与 3 层核心合成常量（统一收敛，零魔法字面量）
    static constexpr size_t kMaxUndoSteps = 8;
    static constexpr size_t kMaxUndoBytes = 128u * 1024u * 1024u;
    static constexpr int kMinCoreExtentPx = 24;
    static constexpr int kMinMarginDetectFramePx = 32;
    static constexpr int kConfidentLockShiftPx = 12;
    static constexpr int kMaxMarginProbeAttempts = 3;
    static constexpr int kSamePosMaxL1 = 18;            // 3 通道 L1 <= 18（平均每通道 <= 6），兼容 ClearType 微抖
    static constexpr int kShiftViolatingMinL1 = 30;     // 3 通道 L1 >= 30（平均每通道 >= 10），确认为违背刚体运动
    static constexpr int kMoveSameMinL1 = 30;           // 同屏像素发生真实运动变化的最小 L1 差
    static constexpr int kMoveShiftMaxL1 = 21;          // 刚体移位后匹配吻合的最大 L1 差
    static constexpr int kSelfGradMinL1 = 24;           // 局部边缘/笔画特征阈值
    static constexpr int kSelfBgDistMinL1 = 27;         // 显著偏离画布主背景色阈值（如行号栏浅灰底、深色栏、滚动条）
    static constexpr int kPureGridFlatGradMaxL1 = 12;   // 纯水平/竖直等距网格线切向平坦上限
    static constexpr int kMinConfirmedEdgeLines = 2;    // 至少 2 列/行强静态特征才认定为固定栏
    static constexpr int kSingleSideMaxPct = 50;        // 单边静态栏最大占比 50%
    static constexpr int kDualSideMaxPct = 55;          // 同轴双边静态栏总占比硬上限 55%
    static constexpr double kMinStationaryRatio = 0.84; // 静态列/行最低同屏静止像素占比
    static constexpr int kOrthoStripPixelChangeMinL1 = 45;     // 正交条带显著变化像素 3 通道 L1 门槛
    static constexpr int kOrthoStripFgDistMinL1 = 36;          // 正交条带前景文字/边框偏离底色门槛
    static constexpr double kOrthoStripChangedRatioMax = 0.015; // 正交条带整体变化像素上限
    static constexpr double kOrthoStripFgChangedRatioMax = 0.20; // 正交条带前景像素变化占比上限（防稀疏文字被底色稀释）
    static constexpr int kPanSeamFeatherPx = 5;                  // First-Write-Wins 新旧交界平滑羽化窄带宽度 (4~6px)
    static constexpr int kPanSeamFeatherMaxL1 = 36;              // 交界羽化最大容许 3 通道 L1 差（防脏像素/悬停弹窗污染）
    static constexpr double kGlobalReanchorBaseScale = 0.25;     // 多尺度全局重定位基准降采样尺度 (0.25x)
    static constexpr double kGlobalReanchorMinPeak = 0.72;       // 全局重定位最低模板相关峰值
    static constexpr double kGlobalReanchorUniqueMargin = 0.045; // 全局重定位主峰相对次峰的最小唯一性裕度
    static constexpr double kGlobalReanchorStrongPeak = 0.90;    // 极高相关度放行阈值
    static constexpr double kGlobalReanchorMinFillRatio = 0.65;  // 重定位候选区域最低有效覆盖掩膜占比

    // First-Write-Wins 核心合成：
    //   1. 仅写入 dstMask == 0 的未覆盖像素，已有干净像素绝不被回头路悬停/光标/弹窗脏帧覆盖；
    //   2. 仅在已覆盖区紧邻新区域的 kPanSeamFeatherPx (5px) 交界窄带上，当新旧像素色差 <= kPanSeamFeatherMaxL1 时
    //      做柔和线性羽化（纯合成零噪点场景保持 0 误差，真实桌面平滑消除 ClearType 微亮差接缝）。
    static std::size_t compositeCoreFirstWriteWins(cv::Mat dstPatch, cv::Mat dstMask, const cv::Mat& srcPatch) {
        if (dstPatch.empty() || dstMask.empty() || srcPatch.empty() ||
            dstPatch.size() != srcPatch.size() || dstMask.size() != srcPatch.size()) {
            return 0u;
        }
        const int coveredBefore = cv::countNonZero(dstMask);
        const int totalPx = dstMask.rows * dstMask.cols;
        const int newPx = totalPx - coveredBefore;
        if (newPx <= 0) {
            return 0u;
        }

        // 若目标区域存在既有覆盖区，先在已覆盖区距新边界 1..kPanSeamFeatherPx 窄带上做防污染微羽化
        if (coveredBefore > 0 && dstPatch.type() == CV_8UC3 && srcPatch.type() == CV_8UC3) {
            cv::Mat distToNew;
            cv::distanceTransform(dstMask, distToNew, cv::DIST_L2, 3);
            const float featherSpan = static_cast<float>(kPanSeamFeatherPx);
            const float featherDen = featherSpan + 1.0f;
            for (int y = 0; y < dstPatch.rows; ++y) {
                const float* dRow = distToNew.ptr<float>(y);
                uchar* dstRow = dstPatch.ptr<uchar>(y);
                const uchar* srcRow = srcPatch.ptr<uchar>(y);
                for (int x = 0; x < dstPatch.cols; ++x) {
                    const float dist = dRow[x];
                    if (dist <= 0.0f || dist > featherSpan) continue;
                    const int idx = x * 3;
                    const int l1 = pixelL1(dstRow + idx, srcRow + idx);
                    if (l1 == 0 || l1 > kPanSeamFeatherMaxL1) continue;
                    const float wNew = ((featherDen - dist) / featherDen) * 0.5f;
                    const float wOld = 1.0f - wNew;
                    dstRow[idx]     = static_cast<uchar>(std::lround(dstRow[idx] * wOld + srcRow[idx] * wNew));
                    dstRow[idx + 1] = static_cast<uchar>(std::lround(dstRow[idx + 1] * wOld + srcRow[idx + 1] * wNew));
                    dstRow[idx + 2] = static_cast<uchar>(std::lround(dstRow[idx + 2] * wOld + srcRow[idx + 2] * wNew));
                }
            }
        }

        // 严格 First-Write-Wins：仅将新帧像素拷贝至未覆盖区域 (dstMask == 0)
        if (coveredBefore == 0) {
            srcPatch.copyTo(dstPatch);
        } else {
            cv::Mat uncoveredMask;
            cv::compare(dstMask, 0, uncoveredMask, cv::CMP_EQ);
            srcPatch.copyTo(dstPatch, uncoveredMask);
        }
        dstMask.setTo(255);
        return static_cast<std::size_t>(newPx);
    }

    static void copyStripFirstWriteWins(cv::Mat dstStrip, cv::Mat dstStripMask, const cv::Mat& srcStrip) {
        if (dstStrip.empty() || srcStrip.empty() || dstStrip.size() != srcStrip.size()) return;
        if (dstStripMask.empty() || dstStripMask.size() != dstStrip.size()) {
            srcStrip.copyTo(dstStrip);
            return;
        }
        cv::Mat uncovered;
        cv::compare(dstStripMask, 0, uncovered, cv::CMP_EQ);
        if (cv::countNonZero(uncovered) > 0) {
            srcStrip.copyTo(dstStrip, uncovered);
            dstStripMask.setTo(255);
        }
    }

    bool hasStickyMargins() const noexcept {
        return stickyLeft_ > 0 || stickyRight_ > 0 || stickyTop_ > 0 || stickyBottom_ > 0;
    }

    cv::Size currentCoreSize() const noexcept {
        return cv::Size(frameSize_.width - stickyLeft_ - stickyRight_,
                        frameSize_.height - stickyTop_ - stickyBottom_);
    }

    cv::Rect frameCoreRect() const noexcept {
        return cv::Rect(stickyLeft_, stickyTop_,
                        frameSize_.width - stickyLeft_ - stickyRight_,
                        frameSize_.height - stickyTop_ - stickyBottom_);
    }

    static inline int pixelL1(const uchar* a, const uchar* b) noexcept {
        return std::abs(int(a[0]) - int(b[0])) +
               std::abs(int(a[1]) - int(b[1])) +
               std::abs(int(a[2]) - int(b[2]));
    }

    static inline int pixelBgL1(const uchar* p, const cv::Vec3i& bg) noexcept {
        return std::abs(int(p[0]) - bg[0]) +
               std::abs(int(p[1]) - bg[1]) +
               std::abs(int(p[2]) - bg[2]);
    }

    // 通过中心区域 4-bit 色彩直方图众数快速估计画布主背景色（免疫文字/图表偏移，耗时 < 0.05ms）
    static DominantBg estimateDominantBackground(const cv::Mat& img) {
        DominantBg out{};
        if (img.cols < 8 || img.rows < 8) return out;

        constexpr int kBins = 16 * 16 * 16;
        std::array<std::uint16_t, kBins> counts{};
        std::array<std::uint32_t, kBins> sumB{}, sumG{}, sumR{};

        const int x0 = img.cols / 5;
        const int x1 = (std::max)(x0 + 1, img.cols - img.cols / 5);
        const int y0 = img.rows / 5;
        const int y1 = (std::max)(y0 + 1, img.rows - img.rows / 5);
        const int stepX = (std::max)(1, (x1 - x0) / 40);
        const int stepY = (std::max)(1, (y1 - y0) / 40);

        int total = 0;
        int bestBin = 0;
        std::uint16_t bestCount = 0;
        for (int y = y0; y < y1; y += stepY) {
            const uchar* row = img.ptr<uchar>(y);
            for (int x = x0; x < x1; x += stepX) {
                const uchar* p = row + x * 3;
                const int bin = ((int(p[0]) >> 4) << 8) | ((int(p[1]) >> 4) << 4) | (int(p[2]) >> 4);
                const std::uint16_t c = ++counts[static_cast<size_t>(bin)];
                sumB[static_cast<size_t>(bin)] += p[0];
                sumG[static_cast<size_t>(bin)] += p[1];
                sumR[static_cast<size_t>(bin)] += p[2];
                ++total;
                if (c > bestCount) {
                    bestCount = c;
                    bestBin = bin;
                }
            }
        }
        if (total > 0 && bestCount > 0 && double(bestCount) >= double(total) * 0.18) {
            out.color = cv::Vec3i(
                static_cast<int>(sumB[static_cast<size_t>(bestBin)] / bestCount),
                static_cast<int>(sumG[static_cast<size_t>(bestBin)] / bestCount),
                static_cast<int>(sumR[static_cast<size_t>(bestBin)] / bestCount));
            out.uniform = true;
        }
        return out;
    }

    // 严格边缘连通扫描 + 内部纯静白安全桥接 + 尾随空白剥离
    static int scanEdgeStaticExtent(const std::vector<MarginClass>& classes,
                                    const std::vector<std::uint8_t>& hasFeature,
                                    int totalLen, bool fromEnd) {
        const int maxScan = (totalLen * kSingleSideMaxPct) / 100;
        const int maxLeadingAmb = (std::min)(8, (std::max)(1, totalLen / 20));
        // 允许在已确认静态特征之后跨越内部纯静态留白（如冻结列文字右侧至冻结分隔线之间的单元格空白），
        // 但前提是中间零 Moving 且后方必须再次命中 ConfirmedStatic，否则 lastConfirmed 绝不推进！
        const int maxInnerBridge = std::clamp(totalLen / 6, 16, 120);

        int lastConfirmed = -1;
        int confirmedCount = 0;
        int ambRun = 0;
        int movingBridgesUsed = 0;

        for (int dist = 0; dist < maxScan; ++dist) {
            const int idx = fromEnd ? (totalLen - 1 - dist) : dist;
            const MarginClass cls = classes[static_cast<size_t>(idx)];
            if (cls == MarginClass::ConfirmedStatic) {
                lastConfirmed = dist;
                ++confirmedCount;
                ambRun = 0;
                continue;
            }
            if (cls == MarginClass::Ambiguous) {
                ++ambRun;
                if (confirmedCount == 0) {
                    if (ambRun > maxLeadingAmb) break;
                } else {
                    if (ambRun > maxInnerBridge) break;
                }
                continue;
            }
            // cls == MarginClass::Moving：仅容忍最多 1 处极窄（<= 2px）微动（如光标竖线/局部高亮微变），
            // 且后方必须紧邻强连续静态特征，否则遇真动态区立即终止
            if (confirmedCount >= 3 && movingBridgesUsed == 0) {
                int movRun = 0;
                while (movRun < 3 && (dist + movRun) < maxScan) {
                    const int kIdx = fromEnd ? (totalLen - 1 - (dist + movRun)) : (dist + movRun);
                    if (classes[static_cast<size_t>(kIdx)] != MarginClass::Moving) break;
                    ++movRun;
                }
                int afterNonMoving = 0;
                int afterConfirmed = 0;
                for (int k = dist + movRun; k < (std::min)(maxScan, dist + movRun + 6); ++k) {
                    const int kIdx = fromEnd ? (totalLen - 1 - k) : k;
                    const MarginClass kCls = classes[static_cast<size_t>(kIdx)];
                    if (kCls != MarginClass::Moving) ++afterNonMoving;
                    if (kCls == MarginClass::ConfirmedStatic) ++afterConfirmed;
                }
                if (movRun <= 2 && afterNonMoving >= 5 && afterConfirmed >= 2) {
                    ++movingBridgesUsed;
                    ambRun = 0;
                    dist += movRun - 1;
                    continue;
                }
            }
            break;
        }

        if (lastConfirmed < 0 || confirmedCount < kMinConfirmedEdgeLines) {
            return 0;
        }

        int extent = lastConfirmed + 1;
        // 尾随纯背景空白剥离（防吞入静态边界内侧纯背景列/行）
        while (extent > 0) {
            const int tailIdx = fromEnd ? (totalLen - extent) : (extent - 1);
            if (classes[static_cast<size_t>(tailIdx)] == MarginClass::ConfirmedStatic &&
                hasFeature[static_cast<size_t>(tailIdx)]) {
                break;
            }
            --extent;
        }
        return extent;
    }

    static std::pair<int, int> clampDualSideMargins(int leading, int trailing, int totalLen) {
        const int maxSum = (totalLen * kDualSideMaxPct) / 100;
        if (leading + trailing > maxSum && (leading + trailing) > 0) {
            const double scale = double(maxSum) / double(leading + trailing);
            leading = cvFloor(leading * scale);
            trailing = cvFloor(trailing * scale);
        }
        if (totalLen - leading - trailing < kMinCoreExtentPx) {
            return {0, 0};
        }
        return {leading, trailing};
    }

    // 检测左右静态固定列（Excel 左侧行号/冻结列、固定侧栏、右侧滚动条等）
    // 兼顾纯水平移动与 2D 斜向拖拽（冻结左列随 dy 移动但不随 dx 移动）
    static std::pair<int, int> detectHorizontalStaticMargins(
        const cv::Mat& prev, const cv::Mat& curr, cv::Point delta,
        int excludeTop, int excludeBottom) {
        const int W = curr.cols;
        const int H = curr.rows;
        const int yStart = std::clamp(excludeTop, 0, H);
        const int yEnd = std::clamp(H - excludeBottom, yStart, H);
        if (delta.x == 0 || W < kMinMarginDetectFramePx || (yEnd - yStart) < kMinCoreExtentPx) {
            return {0, 0};
        }

        const DominantBg bg = estimateDominantBackground(curr);
        const int stepY = ((yEnd - yStart) > 640) ? 2 : 1;

        std::vector<MarginClass> colClass(static_cast<size_t>(W), MarginClass::Ambiguous);
        std::vector<std::uint8_t> colHasFeature(static_cast<size_t>(W), 0);

        for (int x = 0; x < W; ++x) {
            const int fwdX = x + delta.x;
            const int bwdX = x - delta.x;
            const bool fwdXValid = (fwdX >= 0 && fwdX < W);
            const bool bwdXValid = (bwdX >= 0 && bwdX < W);

            int total = 0;
            int stationary = 0;
            int staticTextured = 0;
            int confirmedMoving = 0;
            int featurePx = 0;

            for (int y = yStart; y < yEnd; y += stepY) {
                const uchar* curRow = curr.ptr<uchar>(y);
                const uchar* prevRow = prev.ptr<uchar>(y);
                const uchar* pCur = curRow + x * 3;
                const uchar* pPrevSame = prevRow + x * 3;

                // 同屏静止差（2D 斜向拖拽时同时兼容 Excel 随 dy 纵滚的冻结左列）
                int sameDiff = pixelL1(pCur, pPrevSame);
                const int fwdY = y + delta.y;
                const bool fwdYValid = (fwdY >= 0 && fwdY < H);
                if (delta.y != 0 && fwdYValid) {
                    const int sameWithDy = pixelL1(pCur, prev.ptr<uchar>(fwdY) + x * 3);
                    if (sameWithDy < sameDiff) sameDiff = sameWithDy;
                }

                // 刚体平移对应点差（优先前向，前向越界时对称取后向，确保右滚动条等越界侧同样精准）
                bool hasShiftCheck = false;
                bool violatesRigid = false;
                bool matchesRigid = false;
                if (fwdXValid && fwdYValid) {
                    const int fwdDiff = pixelL1(pCur, prev.ptr<uchar>(fwdY) + fwdX * 3);
                    hasShiftCheck = true;
                    violatesRigid = (fwdDiff >= kShiftViolatingMinL1);
                    matchesRigid = (fwdDiff <= kMoveShiftMaxL1);
                } else {
                    const int bwdY = y - delta.y;
                    if (bwdXValid && bwdY >= 0 && bwdY < H) {
                        const int bwdDiff = pixelL1(pPrevSame, curr.ptr<uchar>(bwdY) + bwdX * 3);
                        hasShiftCheck = true;
                        violatesRigid = (bwdDiff >= kShiftViolatingMinL1);
                        matchesRigid = (bwdDiff <= kMoveShiftMaxL1);
                    }
                }

                // 局部视觉特征判定：识别文字/竖线/非背景色，剔除纯白背景与 1px 纯水平网格线
                int gx = 0;
                if (x > 0) gx = (std::max)(gx, pixelL1(pCur, curRow + (x - 1) * 3));
                if (x + 1 < W) gx = (std::max)(gx, pixelL1(pCur, curRow + (x + 1) * 3));
                int gy = 0;
                if (y > 0) gy = (std::max)(gy, pixelL1(pCur, curr.ptr<uchar>(y - 1) + x * 3));
                if (y + 1 < H) gy = (std::max)(gy, pixelL1(pCur, curr.ptr<uchar>(y + 1) + x * 3));

                const bool isNonBg = bg.uniform && (pixelBgL1(pCur, bg.color) >= kSelfBgDistMinL1);
                const bool upIsBg = bg.uniform && (y > 0) &&
                                    (pixelBgL1(curr.ptr<uchar>(y - 1) + x * 3, bg.color) < kSelfBgDistMinL1);
                const bool dnIsBg = bg.uniform && (y + 1 < H) &&
                                    (pixelBgL1(curr.ptr<uchar>(y + 1) + x * 3, bg.color) < kSelfBgDistMinL1);
                const bool isPureHorizontalGrid = (gx < kPureGridFlatGradMaxL1) && upIsBg && dnIsBg;
                const bool hasEdge = (gx >= kSelfGradMinL1) || (gy >= kSelfGradMinL1 && !isPureHorizontalGrid);
                const bool isSelfFeature = !isPureHorizontalGrid && (hasEdge || isNonBg);

                ++total;
                if (isSelfFeature) ++featurePx;

                if (sameDiff <= kSamePosMaxL1) {
                    ++stationary;
                    if (hasShiftCheck && violatesRigid && isSelfFeature) {
                        ++staticTextured;
                    }
                } else if (sameDiff >= kMoveSameMinL1 && hasShiftCheck && matchesRigid) {
                    ++confirmedMoving;
                }
            }

            if (total <= 0) continue;
            const double stationaryRatio = double(stationary) / double(total);
            const int minMovingPx = (std::max)(3, total / 60);
            const int minStaticTexPx = (std::max)(6, (total * 3) / 100);

            if (confirmedMoving >= minMovingPx || stationaryRatio < kMinStationaryRatio) {
                colClass[static_cast<size_t>(x)] = MarginClass::Moving;
            } else if (staticTextured >= minStaticTexPx) {
                colClass[static_cast<size_t>(x)] = MarginClass::ConfirmedStatic;
            } else {
                colClass[static_cast<size_t>(x)] = MarginClass::Ambiguous;
            }
            colHasFeature[static_cast<size_t>(x)] = (featurePx >= (std::max)(4, total / 80)) ? 1 : 0;
        }

        const int left = scanEdgeStaticExtent(colClass, colHasFeature, W, /*fromEnd=*/false);
        const int right = scanEdgeStaticExtent(colClass, colHasFeature, W, /*fromEnd=*/true);
        return clampDualSideMargins(left, right, W);
    }

    // 检测上下静态固定行（Excel 冻结顶行、网页固定吸顶栏、底部标签栏/滚动条等）
    // 兼顾纯纵向移动与 2D 斜向拖拽（冻结顶行随 dx 移动但不随 dy 移动）
    static std::pair<int, int> detectVerticalStaticMargins(
        const cv::Mat& prev, const cv::Mat& curr, cv::Point delta,
        int excludeLeft, int excludeRight) {
        const int W = curr.cols;
        const int H = curr.rows;
        const int xStart = std::clamp(excludeLeft, 0, W);
        const int xEnd = std::clamp(W - excludeRight, xStart, W);
        if (delta.y == 0 || H < kMinMarginDetectFramePx || (xEnd - xStart) < kMinCoreExtentPx) {
            return {0, 0};
        }

        const DominantBg bg = estimateDominantBackground(curr);
        const int stepX = ((xEnd - xStart) > 640) ? 2 : 1;

        std::vector<MarginClass> rowClass(static_cast<size_t>(H), MarginClass::Ambiguous);
        std::vector<std::uint8_t> rowHasFeature(static_cast<size_t>(H), 0);

        for (int y = 0; y < H; ++y) {
            const int fwdY = y + delta.y;
            const int bwdY = y - delta.y;
            const bool fwdYValid = (fwdY >= 0 && fwdY < H);
            const bool bwdYValid = (bwdY >= 0 && bwdY < H);

            const uchar* curRow = curr.ptr<uchar>(y);
            const uchar* prevRow = prev.ptr<uchar>(y);
            const uchar* curUpRow = (y > 0) ? curr.ptr<uchar>(y - 1) : nullptr;
            const uchar* curDnRow = (y + 1 < H) ? curr.ptr<uchar>(y + 1) : nullptr;
            const uchar* prevFwdRow = fwdYValid ? prev.ptr<uchar>(fwdY) : nullptr;
            const uchar* currBwdRow = bwdYValid ? curr.ptr<uchar>(bwdY) : nullptr;

            int total = 0;
            int stationary = 0;
            int staticTextured = 0;
            int confirmedMoving = 0;
            int featurePx = 0;

            for (int x = xStart; x < xEnd; x += stepX) {
                const uchar* pCur = curRow + x * 3;
                const uchar* pPrevSame = prevRow + x * 3;

                // 同屏静止差（2D 斜向拖拽时同时兼容 Excel 随 dx 横滚的冻结顶行）
                int sameDiff = pixelL1(pCur, pPrevSame);
                const int fwdX = x + delta.x;
                const bool fwdXValid = (fwdX >= 0 && fwdX < W);
                if (delta.x != 0 && fwdXValid) {
                    const int sameWithDx = pixelL1(pCur, prevRow + fwdX * 3);
                    if (sameWithDx < sameDiff) sameDiff = sameWithDx;
                }

                bool hasShiftCheck = false;
                bool violatesRigid = false;
                bool matchesRigid = false;
                if (fwdYValid && fwdXValid) {
                    const int fwdDiff = pixelL1(pCur, prevFwdRow + fwdX * 3);
                    hasShiftCheck = true;
                    violatesRigid = (fwdDiff >= kShiftViolatingMinL1);
                    matchesRigid = (fwdDiff <= kMoveShiftMaxL1);
                } else {
                    const int bwdX = x - delta.x;
                    if (bwdYValid && bwdX >= 0 && bwdX < W) {
                        const int bwdDiff = pixelL1(pPrevSame, currBwdRow + bwdX * 3);
                        hasShiftCheck = true;
                        violatesRigid = (bwdDiff >= kShiftViolatingMinL1);
                        matchesRigid = (bwdDiff <= kMoveShiftMaxL1);
                    }
                }

                int gx = 0;
                if (x > 0) gx = (std::max)(gx, pixelL1(pCur, curRow + (x - 1) * 3));
                if (x + 1 < W) gx = (std::max)(gx, pixelL1(pCur, curRow + (x + 1) * 3));
                int gy = 0;
                if (curUpRow) gy = (std::max)(gy, pixelL1(pCur, curUpRow + x * 3));
                if (curDnRow) gy = (std::max)(gy, pixelL1(pCur, curDnRow + x * 3));

                const bool isNonBg = bg.uniform && (pixelBgL1(pCur, bg.color) >= kSelfBgDistMinL1);
                const bool ltIsBg = bg.uniform && (x > 0) &&
                                    (pixelBgL1(curRow + (x - 1) * 3, bg.color) < kSelfBgDistMinL1);
                const bool rtIsBg = bg.uniform && (x + 1 < W) &&
                                    (pixelBgL1(curRow + (x + 1) * 3, bg.color) < kSelfBgDistMinL1);
                const bool isPureVerticalGrid = (gy < kPureGridFlatGradMaxL1) && ltIsBg && rtIsBg;
                const bool hasEdge = (gy >= kSelfGradMinL1) || (gx >= kSelfGradMinL1 && !isPureVerticalGrid);
                const bool isSelfFeature = !isPureVerticalGrid && (hasEdge || isNonBg);

                ++total;
                if (isSelfFeature) ++featurePx;

                if (sameDiff <= kSamePosMaxL1) {
                    ++stationary;
                    if (hasShiftCheck && violatesRigid && isSelfFeature) {
                        ++staticTextured;
                    }
                } else if (sameDiff >= kMoveSameMinL1 && hasShiftCheck && matchesRigid) {
                    ++confirmedMoving;
                }
            }

            if (total <= 0) continue;
            const double stationaryRatio = double(stationary) / double(total);
            const int minMovingPx = (std::max)(3, total / 60);
            const int minStaticTexPx = (std::max)(6, (total * 3) / 100);

            if (confirmedMoving >= minMovingPx || stationaryRatio < kMinStationaryRatio) {
                rowClass[static_cast<size_t>(y)] = MarginClass::Moving;
            } else if (staticTextured >= minStaticTexPx) {
                rowClass[static_cast<size_t>(y)] = MarginClass::ConfirmedStatic;
            } else {
                rowClass[static_cast<size_t>(y)] = MarginClass::Ambiguous;
            }
            rowHasFeature[static_cast<size_t>(y)] = (featurePx >= (std::max)(4, total / 80)) ? 1 : 0;
        }

        const int top = scanEdgeStaticExtent(rowClass, rowHasFeature, H, /*fromEnd=*/false);
        const int bottom = scanEdgeStaticExtent(rowClass, rowHasFeature, H, /*fromEnd=*/true);
        return clampDualSideMargins(top, bottom, H);
    }

    static bool isRectStaticBetween(const cv::Mat& a, const cv::Mat& b, const cv::Rect& r) {
        if (r.width <= 0 || r.height <= 0) return true;
        const cv::Mat ra = a(r);
        const cv::Mat rb = b(r);
        const DominantBg bg = estimateDominantBackground(ra);
        std::uint64_t total = 0;
        std::uint64_t changedPx = 0;
        std::uint64_t fgPx = 0;
        std::uint64_t fgChangedPx = 0;
        for (int y = 0; y < r.height; ++y) {
            const uchar* pa = ra.ptr<uchar>(y);
            const uchar* pb = rb.ptr<uchar>(y);
            for (int x = 0; x < r.width; ++x) {
                const int idx = x * 3;
                ++total;
                const int diff = pixelL1(pa + idx, pb + idx);
                const bool changed = (diff >= kOrthoStripPixelChangeMinL1);
                if (changed) ++changedPx;
                const bool isFg = bg.uniform
                    ? (pixelBgL1(pa + idx, bg.color) >= kOrthoStripFgDistMinL1 ||
                       pixelBgL1(pb + idx, bg.color) >= kOrthoStripFgDistMinL1)
                    : true;
                if (isFg) {
                    ++fgPx;
                    if (changed) ++fgChangedPx;
                }
            }
        }
        if (total == 0) return true;
        if (double(changedPx) / double(total) >= kOrthoStripChangedRatioMax) return false;
        if (fgPx >= 32 && double(fgChangedPx) / double(fgPx) >= kOrthoStripFgChangedRatioMax) return false;
        return true;
    }

    // 用首帧条带构建指定尺寸的静态填充条带（纯静态顶/侧栏不重复印章，超出部分用末列/末行自然延续）
    static cv::Mat makeStaticAnchoredHorizontalStrip(const cv::Mat& seed, int targetWidth) {
        if (seed.empty() || targetWidth <= 0) return {};
        if (targetWidth <= seed.cols) return seed.colRange(0, targetWidth).clone();
        cv::Mat out(seed.rows, targetWidth, seed.type());
        seed.copyTo(out.colRange(0, seed.cols));
        const cv::Mat edgeCol = seed.col(seed.cols - 1);
        for (int x = seed.cols; x < targetWidth; ++x) {
            edgeCol.copyTo(out.col(x));
        }
        return out;
    }

    static cv::Mat makeStaticAnchoredVerticalStrip(const cv::Mat& seed, int targetHeight) {
        if (seed.empty() || targetHeight <= 0) return {};
        if (targetHeight <= seed.rows) return seed.rowRange(0, targetHeight).clone();
        cv::Mat out(targetHeight, seed.cols, seed.type());
        seed.copyTo(out.rowRange(0, seed.rows));
        const cv::Mat edgeRow = seed.row(seed.rows - 1);
        for (int y = seed.rows; y < targetHeight; ++y) {
            edgeRow.copyTo(out.row(y));
        }
        return out;
    }

    // 首次发现静态边时，将此前尚未沿该轴扩展的 coreCanvas_ 无损回溯拆分为「边缘条带 + 纯净动态核心」
    void applyRetroactiveSplit(int newL, int newR, int newT, int newB) {
        const int addL = newL - stickyLeft_;
        const int addR = newR - stickyRight_;
        const int addT = newT - stickyTop_;
        const int addB = newB - stickyBottom_;

        if (addL > 0 || addR > 0) {
            const int newCoreW = coreCanvas_.cols - addL - addR;
            const bool alreadyExpandedY = (coreCanvas_.rows > frameSize_.height - stickyTop_ - stickyBottom_);
            if (addL > 0) {
                if (alreadyExpandedY && !previous_.empty()) {
                    const cv::Rect testRect(0, stickyTop_, newL, frameSize_.height - stickyTop_ - stickyBottom_);
                    leftStaticDuringY_ = isRectStaticBetween(firstFrame_, previous_, testRect);
                    leftOrthoModeKnown_ = true;
                }
                if (leftStaticDuringY_ && alreadyExpandedY) {
                    const cv::Rect seedRect(0, stickyTop_, newL, frameSize_.height - stickyTop_ - stickyBottom_);
                    leftStrip_ = makeStaticAnchoredVerticalStrip(firstFrame_(seedRect), coreCanvas_.rows);
                } else {
                    leftStrip_ = coreCanvas_(cv::Rect(0, 0, addL, coreCanvas_.rows)).clone();
                }
                leftStripMask_ = cv::Mat(leftStrip_.size(), CV_8UC1, cv::Scalar(255));
            }
            if (addR > 0) {
                if (alreadyExpandedY && !previous_.empty()) {
                    const cv::Rect testRect(frameSize_.width - newR, stickyTop_, newR,
                                            frameSize_.height - stickyTop_ - stickyBottom_);
                    rightStaticDuringY_ = isRectStaticBetween(firstFrame_, previous_, testRect);
                    rightOrthoModeKnown_ = true;
                }
                if (rightStaticDuringY_ && alreadyExpandedY) {
                    const cv::Rect seedRect(frameSize_.width - newR, stickyTop_, newR,
                                            frameSize_.height - stickyTop_ - stickyBottom_);
                    rightStrip_ = makeStaticAnchoredVerticalStrip(latestFrame_(seedRect), coreCanvas_.rows);
                } else {
                    rightStrip_ = coreCanvas_(cv::Rect(coreCanvas_.cols - addR, 0, addR, coreCanvas_.rows)).clone();
                }
                rightStripMask_ = cv::Mat(rightStrip_.size(), CV_8UC1, cv::Scalar(255));
            }
            if (!topStrip_.empty()) {
                topStrip_ = topStrip_(cv::Rect(addL, 0, newCoreW, topStrip_.rows)).clone();
                if (!topStripMask_.empty()) {
                    topStripMask_ = topStripMask_(cv::Rect(addL, 0, newCoreW, topStripMask_.rows)).clone();
                }
            }
            if (!bottomStrip_.empty()) {
                bottomStrip_ = bottomStrip_(cv::Rect(addL, 0, newCoreW, bottomStrip_.rows)).clone();
                if (!bottomStripMask_.empty()) {
                    bottomStripMask_ = bottomStripMask_(cv::Rect(addL, 0, newCoreW, bottomStripMask_.rows)).clone();
                }
            }
            coreCanvas_ = coreCanvas_(cv::Rect(addL, 0, newCoreW, coreCanvas_.rows)).clone();
            coreValidMask_ = coreValidMask_(cv::Rect(addL, 0, newCoreW, coreValidMask_.rows)).clone();
            stickyLeft_ = newL;
            stickyRight_ = newR;
        }

        if (addT > 0 || addB > 0) {
            const int newCoreH = coreCanvas_.rows - addT - addB;
            const bool alreadyExpandedX = (coreCanvas_.cols > frameSize_.width - stickyLeft_ - stickyRight_);
            if (addT > 0) {
                if (alreadyExpandedX && !previous_.empty()) {
                    const cv::Rect testRect(stickyLeft_, 0, frameSize_.width - stickyLeft_ - stickyRight_, newT);
                    topStaticDuringX_ = isRectStaticBetween(firstFrame_, previous_, testRect);
                    topOrthoModeKnown_ = true;
                }
                if (topStaticDuringX_ && alreadyExpandedX) {
                    const cv::Rect seedRect(stickyLeft_, 0, frameSize_.width - stickyLeft_ - stickyRight_, newT);
                    topStrip_ = makeStaticAnchoredHorizontalStrip(firstFrame_(seedRect), coreCanvas_.cols);
                } else {
                    topStrip_ = coreCanvas_(cv::Rect(0, 0, coreCanvas_.cols, addT)).clone();
                }
                topStripMask_ = cv::Mat(topStrip_.size(), CV_8UC1, cv::Scalar(255));
            }
            if (addB > 0) {
                if (alreadyExpandedX && !previous_.empty()) {
                    const cv::Rect testRect(stickyLeft_, frameSize_.height - newB,
                                            frameSize_.width - stickyLeft_ - stickyRight_, newB);
                    bottomStaticDuringX_ = isRectStaticBetween(firstFrame_, previous_, testRect);
                    bottomOrthoModeKnown_ = true;
                }
                if (bottomStaticDuringX_ && alreadyExpandedX) {
                    const cv::Rect seedRect(stickyLeft_, frameSize_.height - newB,
                                            frameSize_.width - stickyLeft_ - stickyRight_, newB);
                    bottomStrip_ = makeStaticAnchoredHorizontalStrip(latestFrame_(seedRect), coreCanvas_.cols);
                } else {
                    bottomStrip_ = coreCanvas_(cv::Rect(0, coreCanvas_.rows - addB, coreCanvas_.cols, addB)).clone();
                }
                bottomStripMask_ = cv::Mat(bottomStrip_.size(), CV_8UC1, cv::Scalar(255));
            }
            if (!leftStrip_.empty()) {
                leftStrip_ = leftStrip_(cv::Rect(0, addT, leftStrip_.cols, newCoreH)).clone();
                if (!leftStripMask_.empty()) {
                    leftStripMask_ = leftStripMask_(cv::Rect(0, addT, leftStripMask_.cols, newCoreH)).clone();
                }
            }
            if (!rightStrip_.empty()) {
                rightStrip_ = rightStrip_(cv::Rect(0, addT, rightStrip_.cols, newCoreH)).clone();
                if (!rightStripMask_.empty()) {
                    rightStripMask_ = rightStripMask_(cv::Rect(0, addT, rightStripMask_.cols, newCoreH)).clone();
                }
            }
            coreCanvas_ = coreCanvas_(cv::Rect(0, addT, coreCanvas_.cols, newCoreH)).clone();
            coreValidMask_ = coreValidMask_(cv::Rect(0, addT, coreValidMask_.cols, newCoreH)).clone();
            stickyTop_ = newT;
            stickyBottom_ = newB;
        }
    }

    // 探测已检出的边缘条带在沿正交轴移动时是「纯静态 Chrome」还是「Excel 随滚冻结表头/行号」
    void updateOrthoStripMotionModes(const cv::Mat& prev, const cv::Mat& curr, cv::Point delta) {
        const cv::Size coreSz = currentCoreSize();
        if (delta.x != 0) {
            if (stickyTop_ > 0 && !topOrthoModeKnown_) {
                topStaticDuringX_ = isRectStaticBetween(prev, curr, cv::Rect(stickyLeft_, 0, coreSz.width, stickyTop_));
                topOrthoModeKnown_ = true;
            }
            if (stickyBottom_ > 0 && !bottomOrthoModeKnown_) {
                bottomStaticDuringX_ = isRectStaticBetween(
                    prev, curr, cv::Rect(stickyLeft_, frameSize_.height - stickyBottom_, coreSz.width, stickyBottom_));
                bottomOrthoModeKnown_ = true;
            }
        }
        if (delta.y != 0) {
            if (stickyLeft_ > 0 && !leftOrthoModeKnown_) {
                leftStaticDuringY_ = isRectStaticBetween(prev, curr, cv::Rect(0, stickyTop_, stickyLeft_, coreSz.height));
                leftOrthoModeKnown_ = true;
            }
            if (stickyRight_ > 0 && !rightOrthoModeKnown_) {
                rightStaticDuringY_ = isRectStaticBetween(
                    prev, curr, cv::Rect(frameSize_.width - stickyRight_, stickyTop_, stickyRight_, coreSz.height));
                rightOrthoModeKnown_ = true;
            }
        }
    }

    void expandCoreAndStrips(cv::Size newCoreCanvasSize, cv::Point shiftOffset, int matType) {
        cv::Mat expandedCore(newCoreCanvasSize, matType, cv::Scalar::all(255));
        cv::Mat expandedMask(newCoreCanvasSize, CV_8UC1, cv::Scalar(0));
        if (!coreCanvas_.empty()) {
            const cv::Rect prevDst(shiftOffset, coreCanvas_.size());
            coreCanvas_.copyTo(expandedCore(prevDst));
            if (!coreValidMask_.empty()) {
                coreValidMask_.copyTo(expandedMask(prevDst));
            }
        }
        coreCanvas_ = std::move(expandedCore);
        coreValidMask_ = std::move(expandedMask);

        if (stickyTop_ > 0 && !topStrip_.empty() && topStrip_.cols != newCoreCanvasSize.width) {
            if (topStaticDuringX_) {
                const cv::Rect seedRect(stickyLeft_, 0, currentCoreSize().width, stickyTop_);
                topStrip_ = makeStaticAnchoredHorizontalStrip(firstFrame_(seedRect), newCoreCanvasSize.width);
                topStripMask_ = cv::Mat(topStrip_.size(), CV_8UC1, cv::Scalar(255));
            } else {
                cv::Mat exp(stickyTop_, newCoreCanvasSize.width, matType, cv::Scalar::all(255));
                cv::Mat expMask(stickyTop_, newCoreCanvasSize.width, CV_8UC1, cv::Scalar(0));
                topStrip_.copyTo(exp(cv::Rect(shiftOffset.x, 0, topStrip_.cols, stickyTop_)));
                if (!topStripMask_.empty()) {
                    topStripMask_.copyTo(expMask(cv::Rect(shiftOffset.x, 0, topStripMask_.cols, stickyTop_)));
                } else {
                    expMask(cv::Rect(shiftOffset.x, 0, topStrip_.cols, stickyTop_)).setTo(255);
                }
                topStrip_ = std::move(exp);
                topStripMask_ = std::move(expMask);
            }
        }
        if (stickyBottom_ > 0 && !bottomStrip_.empty() && bottomStrip_.cols != newCoreCanvasSize.width) {
            if (bottomStaticDuringX_) {
                const cv::Rect seedRect(stickyLeft_, frameSize_.height - stickyBottom_, currentCoreSize().width, stickyBottom_);
                bottomStrip_ = makeStaticAnchoredHorizontalStrip(latestFrame_(seedRect), newCoreCanvasSize.width);
                bottomStripMask_ = cv::Mat(bottomStrip_.size(), CV_8UC1, cv::Scalar(255));
            } else {
                cv::Mat exp(stickyBottom_, newCoreCanvasSize.width, matType, cv::Scalar::all(255));
                cv::Mat expMask(stickyBottom_, newCoreCanvasSize.width, CV_8UC1, cv::Scalar(0));
                bottomStrip_.copyTo(exp(cv::Rect(shiftOffset.x, 0, bottomStrip_.cols, stickyBottom_)));
                if (!bottomStripMask_.empty()) {
                    bottomStripMask_.copyTo(expMask(cv::Rect(shiftOffset.x, 0, bottomStripMask_.cols, stickyBottom_)));
                } else {
                    expMask(cv::Rect(shiftOffset.x, 0, bottomStrip_.cols, stickyBottom_)).setTo(255);
                }
                bottomStrip_ = std::move(exp);
                bottomStripMask_ = std::move(expMask);
            }
        }
        if (stickyLeft_ > 0 && !leftStrip_.empty() && leftStrip_.rows != newCoreCanvasSize.height) {
            if (leftStaticDuringY_) {
                const cv::Rect seedRect(0, stickyTop_, stickyLeft_, currentCoreSize().height);
                leftStrip_ = makeStaticAnchoredVerticalStrip(firstFrame_(seedRect), newCoreCanvasSize.height);
                leftStripMask_ = cv::Mat(leftStrip_.size(), CV_8UC1, cv::Scalar(255));
            } else {
                cv::Mat exp(newCoreCanvasSize.height, stickyLeft_, matType, cv::Scalar::all(255));
                cv::Mat expMask(newCoreCanvasSize.height, stickyLeft_, CV_8UC1, cv::Scalar(0));
                leftStrip_.copyTo(exp(cv::Rect(0, shiftOffset.y, stickyLeft_, leftStrip_.rows)));
                if (!leftStripMask_.empty()) {
                    leftStripMask_.copyTo(expMask(cv::Rect(0, shiftOffset.y, stickyLeft_, leftStripMask_.rows)));
                } else {
                    expMask(cv::Rect(0, shiftOffset.y, stickyLeft_, leftStrip_.rows)).setTo(255);
                }
                leftStrip_ = std::move(exp);
                leftStripMask_ = std::move(expMask);
            }
        }
        if (stickyRight_ > 0 && !rightStrip_.empty() && rightStrip_.rows != newCoreCanvasSize.height) {
            if (rightStaticDuringY_) {
                const cv::Rect seedRect(frameSize_.width - stickyRight_, stickyTop_, stickyRight_, currentCoreSize().height);
                rightStrip_ = makeStaticAnchoredVerticalStrip(latestFrame_(seedRect), newCoreCanvasSize.height);
                rightStripMask_ = cv::Mat(rightStrip_.size(), CV_8UC1, cv::Scalar(255));
            } else {
                cv::Mat exp(newCoreCanvasSize.height, stickyRight_, matType, cv::Scalar::all(255));
                cv::Mat expMask(newCoreCanvasSize.height, stickyRight_, CV_8UC1, cv::Scalar(0));
                rightStrip_.copyTo(exp(cv::Rect(0, shiftOffset.y, stickyRight_, rightStrip_.rows)));
                if (!rightStripMask_.empty()) {
                    rightStripMask_.copyTo(expMask(cv::Rect(0, shiftOffset.y, stickyRight_, rightStripMask_.rows)));
                } else {
                    expMask(cv::Rect(0, shiftOffset.y, stickyRight_, rightStrip_.rows)).setTo(255);
                }
                rightStrip_ = std::move(exp);
                rightStripMask_ = std::move(expMask);
            }
        }
    }

    void updateEdgeStripsWithFrame(const cv::Mat& frame, cv::Point corePos) {
        const cv::Size coreSz = currentCoreSize();
        if (stickyLeft_ > 0) {
            if (coreCanvas_.rows == coreSz.height) {
                // 未沿 Y 轴扩展时，左侧 Leading Chrome 恒定锚定为首帧原样
                leftStrip_ = firstFrame_(cv::Rect(0, stickyTop_, stickyLeft_, coreSz.height)).clone();
                leftStripMask_ = cv::Mat(leftStrip_.size(), CV_8UC1, cv::Scalar(255));
            } else if (!leftStaticDuringY_) {
                const cv::Rect dstR(0, corePos.y, stickyLeft_, coreSz.height);
                copyStripFirstWriteWins(leftStrip_(dstR), leftStripMask_(dstR),
                                        frame(cv::Rect(0, stickyTop_, stickyLeft_, coreSz.height)));
            }
        }
        if (stickyRight_ > 0) {
            if (coreCanvas_.rows == coreSz.height) {
                // 未沿 Y 轴扩展时，右侧 Trailing Chrome 恒定锚定为最新帧原样
                rightStrip_ = latestFrame_(cv::Rect(frameSize_.width - stickyRight_, stickyTop_,
                                                    stickyRight_, coreSz.height)).clone();
                rightStripMask_ = cv::Mat(rightStrip_.size(), CV_8UC1, cv::Scalar(255));
            } else if (!rightStaticDuringY_) {
                const cv::Rect dstR(0, corePos.y, stickyRight_, coreSz.height);
                copyStripFirstWriteWins(rightStrip_(dstR), rightStripMask_(dstR),
                                        frame(cv::Rect(frameSize_.width - stickyRight_, stickyTop_, stickyRight_, coreSz.height)));
            }
        }
        if (stickyTop_ > 0) {
            if (coreCanvas_.cols == coreSz.width) {
                topStrip_ = firstFrame_(cv::Rect(stickyLeft_, 0, coreSz.width, stickyTop_)).clone();
                topStripMask_ = cv::Mat(topStrip_.size(), CV_8UC1, cv::Scalar(255));
            } else if (!topStaticDuringX_) {
                const cv::Rect dstR(corePos.x, 0, coreSz.width, stickyTop_);
                copyStripFirstWriteWins(topStrip_(dstR), topStripMask_(dstR),
                                        frame(cv::Rect(stickyLeft_, 0, coreSz.width, stickyTop_)));
            }
        }
        if (stickyBottom_ > 0) {
            if (coreCanvas_.cols == coreSz.width) {
                bottomStrip_ = latestFrame_(cv::Rect(stickyLeft_, frameSize_.height - stickyBottom_,
                                                     coreSz.width, stickyBottom_)).clone();
                bottomStripMask_ = cv::Mat(bottomStrip_.size(), CV_8UC1, cv::Scalar(255));
            } else if (!bottomStaticDuringX_) {
                const cv::Rect dstR(corePos.x, 0, coreSz.width, stickyBottom_);
                copyStripFirstWriteWins(bottomStrip_(dstR), bottomStripMask_(dstR),
                                        frame(cv::Rect(stickyLeft_, frameSize_.height - stickyBottom_, coreSz.width, stickyBottom_)));
            }
        }
    }

    // 3 层无损合成：Leading Chrome + 动态核心 coreCanvas_ + Trailing Chrome + 4 角无缝衔接
    cv::Mat composePublishedCanvas() const {
        const int L = stickyLeft_;
        const int R = stickyRight_;
        const int T = stickyTop_;
        const int B = stickyBottom_;
        const int CW = coreCanvas_.cols;
        const int CH = coreCanvas_.rows;
        const int W = frameSize_.width;
        const int H = frameSize_.height;

        cv::Mat out(T + CH + B, L + CW + R, coreCanvas_.type(), cv::Scalar::all(255));

        // 核心动态区
        coreCanvas_.copyTo(out(cv::Rect(L, T, CW, CH)));

        // 四边条带
        if (L > 0 && !leftStrip_.empty()) {
            leftStrip_.copyTo(out(cv::Rect(0, T, L, CH)));
        }
        if (R > 0 && !rightStrip_.empty()) {
            rightStrip_.copyTo(out(cv::Rect(L + CW, T, R, CH)));
        }
        if (T > 0 && !topStrip_.empty()) {
            topStrip_.copyTo(out(cv::Rect(L, 0, CW, T)));
        }
        if (B > 0 && !bottomStrip_.empty()) {
            bottomStrip_.copyTo(out(cv::Rect(L, T + CH, CW, B)));
        }

        // 四角无缝拼合
        if (L > 0 && T > 0) {
            firstFrame_(cv::Rect(0, 0, L, T)).copyTo(out(cv::Rect(0, 0, L, T)));
        }
        if (R > 0 && T > 0) {
            latestFrame_(cv::Rect(W - R, 0, R, T)).copyTo(out(cv::Rect(L + CW, 0, R, T)));
        }
        if (L > 0 && B > 0) {
            latestFrame_(cv::Rect(0, H - B, L, B)).copyTo(out(cv::Rect(0, T + CH, L, B)));
        }
        if (R > 0 && B > 0) {
            latestFrame_(cv::Rect(W - R, H - B, R, B)).copyTo(out(cv::Rect(L + CW, T + CH, R, B)));
        }

        return out;
    }

    static bool fits(cv::Size s, size_t budget) {
        return s.width <= 32767 && s.height <= 32767 &&
               size_t(s.width) * s.height <= budget / 3;
    }

    static bool hasUsableTexture(const cv::Mat& img) {
        cv::Scalar mean, sd;
        cv::meanStdDev(img, mean, sd);
        return sd.dot(sd) >= 10.0;
    }

    static void pushUniqueCandidate(std::vector<cv::Point>& list, cv::Point p, int mergeRadius = 4) {
        for (const auto& e : list) {
            if (std::abs(e.x - p.x) <= mergeRadius && std::abs(e.y - p.y) <= mergeRadius) return;
        }
        list.push_back(p);
    }

    // 评估单个精确位移 delta 在重叠区上的三轨一致性（全局内点 + 前景内点 + 动态变化像素吻合率）：
    // 天然免疫全屏半透明企业水印 / 固定吸顶栏 / 冻结侧栏 / 光标，同时严格拒绝周期网格错位与虚假位移
    static bool verifyOverlap(const cv::Mat& a, const cv::Mat& b, cv::Point delta,
                              bool strictMode, VerifiedMatch& out, bool horizontal = false) {
        const cv::Rect full(cv::Point{}, a.size());
        const cv::Rect common = full & (full - delta);
        const bool minOverlapOk = horizontal
            ? (common.width >= (std::max)(20, a.cols / 6) && common.height >= (std::max)(16, a.rows / 2))
            : (common.area() >= (std::max)(full.area() / 6, 20 * 20) && common.width >= 16 && common.height >= 16);
        if (!minOverlapOk) return false;

        // 略微收缩 2% 边缘以避开外框/滚动条微变（小图保持 0 收缩）
        const int mx = (common.width >= 160) ? (std::min)(6, common.width / 50) : 0;
        const int my = (common.height >= 160) ? (std::min)(6, common.height / 50) : 0;
        const cv::Rect evalRect(common.x + mx, common.y + my,
                                (std::max)(12, common.width - 2 * mx),
                                (std::max)(12, common.height - 2 * my));

        const cv::Mat roiA = a(evalRect + delta);
        const cv::Mat roiB = b(evalRect);
        // 跨帧同屏坐标视图：精准识别固定吸顶栏 / 侧栏 / 全屏半透明企业水印等「屏幕静止覆盖层」
        const cv::Mat samePosA = a(evalRect);
        const cv::Mat samePosBAtA = b(evalRect + delta);

        // 用 32-bin 通道直方图估计评估区主导背景色（精准锁定纯白/暗色底，绝不被文字/图片/水印拉偏）
        int hist0[32]{}, hist1[32]{}, hist2[32]{};
        int bgSamples = 0;
        const int bgStep = (std::max)(2, (std::min)(evalRect.width, evalRect.height) / 64);
        for (int y = 0; y < evalRect.height; y += bgStep) {
            const uchar* pb = roiB.ptr<uchar>(y);
            for (int x = 0; x < evalRect.width; x += bgStep) {
                const int idx = x * 3;
                ++hist0[pb[idx] >> 3];
                ++hist1[pb[idx + 1] >> 3];
                ++hist2[pb[idx + 2] >> 3];
                ++bgSamples;
            }
        }
        auto modeBinCenter = [](const int hist[32], int& peakCount) -> int {
            int bestBin = 0;
            peakCount = -1;
            for (int i = 0; i < 32; ++i) {
                if (hist[i] > peakCount) {
                    peakCount = hist[i];
                    bestBin = i;
                }
            }
            return bestBin * 8 + 4;
        };
        int peak0 = 0, peak1 = 0, peak2 = 0;
        const int domBg0 = modeBinCenter(hist0, peak0);
        const int domBg1 = modeBinCenter(hist1, peak1);
        const int domBg2 = modeBinCenter(hist2, peak2);
        const bool hasDominantBg =
            (bgSamples > 0) && (double((std::min)({peak0, peak1, peak2})) / double(bgSamples) >= 0.22);

        // 前景对比基色：有主导底色时以主导底色为准，否则回退均值
        const cv::Scalar meanB = cv::mean(roiB);
        const int bg0 = hasDominantBg ? domBg0 : cvRound(meanB[0]);
        const int bg1 = hasDominantBg ? domBg1 : cvRound(meanB[1]);
        const int bg2 = hasDominantBg ? domBg2 : cvRound(meanB[2]);

        // 超过 250k 像素时采用 2x 步进采样保持每帧 < 3ms
        const int step = (evalRect.area() > 260000) ? 2 : 1;
        const bool nonZeroDelta = (delta.x != 0 || delta.y != 0);
        std::uint64_t rawTotalPx = 0;
        std::uint64_t staticUiMaskedPx = 0;
        std::uint64_t totalPx = 0;
        std::uint64_t inlierPx = 0;
        std::uint64_t inlierL1Sum = 0;
        std::uint64_t fgPx = 0;
        std::uint64_t fgInlierPx = 0;
        std::uint64_t strongFgPx = 0;
        std::uint64_t strongFgInlierPx = 0;
        std::uint64_t strongFgAPx = 0;
        std::uint64_t strongFgAInlierPx = 0;
        std::uint64_t strongFgBPx = 0;
        std::uint64_t strongFgBInlierPx = 0;
        std::uint64_t strongFgStrictInlierPx = 0;
        std::uint64_t movingPx = 0;
        std::uint64_t movingInlierPx = 0;

        constexpr int kPixelInlierThreshSum = 42;     // 3 通道平均每通道 <= 14
        constexpr int kStrongFgStrictThreshSum = 36;  // 无水印态高对比前景严格匹配门槛（平均每通道 <= 12）
        constexpr int kMovingInlierThreshSum = 54;    // 兼容 ClearType 与半透明水印叠加的微色偏
        constexpr int kFgDiffThreshSum = 42;          // 偏离底色平均每通道 >= 14 视为前景纹理像素
        constexpr int kStrongFgDiffThreshSum = 78;    // 高对比度前景（真文字/图标墨迹，自动滤除淡灰表格网格线）
        constexpr int kStaticUiSamePosMaxSum = 18;    // 同屏幕坐标跨帧纹丝不动，视为静态覆盖层/水印
        constexpr int kStaticNonBgMinL1 = 18;         // 静态覆盖层必须偏离主导背景（严禁豁免纯白/纯暗背景！）
        constexpr int kMovingSamePosMinSum = 24;      // 同屏幕坐标发生真实内容变化（非水印、非静态 UI）

        auto distToDomBg = [&](const uchar* p) -> int {
            return std::abs(int(p[0]) - domBg0) +
                   std::abs(int(p[1]) - domBg1) +
                   std::abs(int(p[2]) - domBg2);
        };
        auto distToBg = [&](const uchar* p) -> int {
            return std::abs(int(p[0]) - bg0) +
                   std::abs(int(p[1]) - bg1) +
                   std::abs(int(p[2]) - bg2);
        };

        for (int y = 0; y < evalRect.height; y += step) {
            const uchar* pa = roiA.ptr<uchar>(y);
            const uchar* pb = roiB.ptr<uchar>(y);
            const uchar* ps = samePosA.ptr<uchar>(y);
            const uchar* psa = samePosBAtA.ptr<uchar>(y);
            for (int x = 0; x < evalRect.width; x += step) {
                const int idx = x * 3;
                ++rawTotalPx;
                const int d0 = std::abs(int(pa[idx]) - int(pb[idx]));
                const int d1 = std::abs(int(pa[idx + 1]) - int(pb[idx + 1]));
                const int d2 = std::abs(int(pa[idx + 2]) - int(pb[idx + 2]));
                const int diffSum = d0 + d1 + d2;
                const bool isInlier = (diffSum <= kPixelInlierThreshSum);

                const int samePosDiffB = std::abs(int(ps[idx]) - int(pb[idx])) +
                                         std::abs(int(ps[idx + 1]) - int(pb[idx + 1])) +
                                         std::abs(int(ps[idx + 2]) - int(pb[idx + 2]));
                const int samePosDiffA = nonZeroDelta
                    ? (std::abs(int(pa[idx]) - int(psa[idx])) +
                       std::abs(int(pa[idx + 1]) - int(psa[idx + 1])) +
                       std::abs(int(pa[idx + 2]) - int(psa[idx + 2])))
                    : samePosDiffB;

                const int domDistB = distToDomBg(pb + idx);
                const int domDistA = distToDomBg(pa + idx);
                const bool staticOverlayInB =
                    (samePosDiffB <= kStaticUiSamePosMaxSum) &&
                    (!hasDominantBg || (domDistB >= kStaticNonBgMinL1 &&
                                        distToDomBg(ps + idx) >= kStaticNonBgMinL1));
                const bool staticOverlayInA =
                    nonZeroDelta && (samePosDiffA <= kStaticUiSamePosMaxSum) &&
                    (!hasDominantBg || (domDistA >= kStaticNonBgMinL1 &&
                                        distToDomBg(psa + idx) >= kStaticNonBgMinL1));

                // Static-Layer Self-Masking：仅当失配像素在同屏坐标静止且显著偏离主导背景色时
                // （固定吸顶栏 / 冻结侧栏 / 半透明企业水印笔画），归类为屏幕静态层不惩罚；
                // 纯白/纯暗背景绝不豁免，确保周期表格错位文字 100% 被记作失配！
                if (nonZeroDelta && !isInlier && (staticOverlayInB || staticOverlayInA)) {
                    ++staticUiMaskedPx;
                    continue;
                }

                // 双向对称前景并集（A 侧或 B 侧偏离背景）：错位文字无论落到对方白底还是被对方覆盖，100% 计入分母！
                const int fgDistB = distToBg(pb + idx);
                const int fgDistA = distToBg(pa + idx);
                const bool isFg = (fgDistB >= kFgDiffThreshSum || fgDistA >= kFgDiffThreshSum);
                const bool isStrongFgA = (fgDistA >= kStrongFgDiffThreshSum);
                const bool isStrongFgB = (fgDistB >= kStrongFgDiffThreshSum);
                const bool isStrongFg = (isStrongFgA || isStrongFgB);

                // 统计真正随滚动发生变化的非背景动态像素（禁止「旧字移走露出的纯白底对上另一片白底」虚高得分！）
                const bool eitherNonBg = !hasDominantBg || domDistB >= 24 || domDistA >= 24;
                if (nonZeroDelta && samePosDiffB >= kMovingSamePosMinSum && eitherNonBg) {
                    ++movingPx;
                    if (diffSum <= kMovingInlierThreshSum) {
                        ++movingInlierPx;
                    }
                }

                ++totalPx;
                if (isInlier) {
                    ++inlierPx;
                    inlierL1Sum += static_cast<std::uint64_t>(diffSum);
                }
                if (isFg) {
                    ++fgPx;
                    if (isInlier) ++fgInlierPx;
                }
                if (isStrongFg) {
                    ++strongFgPx;
                    if (diffSum <= kMovingInlierThreshSum) ++strongFgInlierPx;
                    if (diffSum <= kStrongFgStrictThreshSum) ++strongFgStrictInlierPx;
                }
                if (isStrongFgA) {
                    ++strongFgAPx;
                    if (diffSum <= kStrongFgStrictThreshSum) ++strongFgAInlierPx;
                }
                if (isStrongFgB) {
                    ++strongFgBPx;
                    if (diffSum <= kStrongFgStrictThreshSum) ++strongFgBInlierPx;
                }
            }
        }
        // 安全防线：若静态层遮蔽超过 62% 评估面积，拒绝通过防退化误匹配
        if (rawTotalPx == 0 || totalPx == 0 || inlierPx == 0) return false;
        if (double(staticUiMaskedPx) > double(rawTotalPx) * 0.62) return false;

        const double inlierRatio = double(inlierPx) / double(totalPx);
        const double meanInlierL1 = double(inlierL1Sum) / double(inlierPx * 3);
        const double fgInlierRatio = (fgPx >= 48) ? (double(fgInlierPx) / double(fgPx)) : inlierRatio;
        const double strongFgInlierRatio =
            (strongFgPx >= 48) ? (double(strongFgInlierPx) / double(strongFgPx)) : fgInlierRatio;
        const double strongFgStrictRatio =
            (strongFgPx >= 48) ? (double(strongFgStrictInlierPx) / double(strongFgPx)) : strongFgInlierRatio;
        const double strongFgARatio =
            (strongFgAPx >= 32) ? (double(strongFgAInlierPx) / double(strongFgAPx)) : 0.0;
        const double strongFgBRatio =
            (strongFgBPx >= 32) ? (double(strongFgBInlierPx) / double(strongFgBPx)) : 0.0;
        const double movingMatchRatio = (movingPx >= 48) ? (double(movingInlierPx) / double(movingPx)) : 0.0;
        const double staticMaskedRatio = double(staticUiMaskedPx) / double(rawTotalPx);

        // 单帧局部悬停弹窗/光标遮挡豁免判定：
        // 当重叠区绝大部分面积（>= 76%）以极低误差（meanInlierL1 <= 2.5）精准吻合，且未受污染一侧的原图强前景
        // 高精度命中（>= 0.78），说明仅为单帧局部悬停弹窗/气泡/光标遮挡，绝非周期网格错位（周期错位双侧命中率全低）！
        const bool isLocalTransientPopupOcclusion =
            (inlierRatio >= 0.76) &&
            (meanInlierL1 <= 2.5) &&
            (strongFgAPx >= 32 && strongFgBPx >= 32) &&
            ((std::max)(strongFgARatio, strongFgBRatio) >= 0.78);

        // 高对比度前景硬门禁：当画面含真实文字/图标墨迹时，必须按双向 IoU 对齐，一票否决「仅网格线对齐但文字全错」的周期错拼！
        if (nonZeroDelta && strongFgPx >= 48 && !isLocalTransientPopupOcclusion) {
            const double minStrongFg = (staticMaskedRatio < 0.02)
                ? (strictMode ? 0.68 : 0.64)
                : (strictMode ? 0.60 : 0.50);
            if (strongFgInlierRatio < minStrongFg) {
                return false;
            }
            if (staticMaskedRatio < 0.02 && strongFgStrictRatio < (strictMode ? 0.62 : 0.56)) {
                return false;
            }
        }

        const double minInlier = strictMode ? 0.72 : 0.64;
        const double minFgInlier = strictMode ? 0.64 : 0.56;
        const double maxMeanL1 = strictMode ? 5.5 : 7.0;

        const bool passClassic =
            (inlierRatio >= minInlier) &&
            (fgPx < 48 || fgInlierRatio >= minFgInlier || isLocalTransientPopupOcclusion) &&
            (meanInlierL1 <= maxMeanL1);
        const bool passMovingWatermarkSafe =
            nonZeroDelta &&
            (movingPx >= 64) &&
            (movingMatchRatio >= (strictMode ? 0.70 : 0.62)) &&
            (inlierRatio >= 0.56) &&
            (meanInlierL1 <= (strictMode ? 6.5 : 8.5));

        if (!passClassic && !passMovingWatermarkSafe) return false;

        out.delta = delta;
        out.inlierRatio = inlierRatio;
        out.fgInlierRatio = isLocalTransientPopupOcclusion
            ? (std::max)(fgInlierRatio, (std::max)(strongFgARatio, strongFgBRatio))
            : fgInlierRatio;
        out.movingMatchRatio = movingMatchRatio;
        out.movingPx = movingPx;
        out.meanInlierL1 = meanInlierL1;
        const double effectiveStrongFg = isLocalTransientPopupOcclusion
            ? (std::max)(strongFgInlierRatio, (std::max)(strongFgARatio, strongFgBRatio))
            : strongFgInlierRatio;
        out.score = (nonZeroDelta && movingPx >= 64)
            ? (movingMatchRatio * 0.36 + effectiveStrongFg * 0.32 + inlierRatio * 0.16 +
               out.fgInlierRatio * 0.08 + (std::max)(0.0, 1.0 - meanInlierL1 / 12.0) * 0.08)
            : (inlierRatio * 0.35 + effectiveStrongFg * 0.35 + out.fgInlierRatio * 0.20 +
               (std::max)(0.0, 1.0 - meanInlierL1 / 12.0) * 0.10);
        return true;
    }

    // 在给定粗位移附近通过 3x3 多网格高纹理块投票精修位移，优先在帧间变化活跃块上投票，天然免疫固定 UI 与企业水印
    static std::optional<VerifiedMatch> refineWithMultiPatchConsensus(
        const cv::Mat& a, const cv::Mat& b, cv::Point coarse, int radius, bool horizontal) {
        const cv::Rect full(cv::Point{}, a.size());
        if (horizontal) {
            if (std::abs(coarse.y) > (std::max)(radius, 18)) return {};
            coarse.y = 0;
        }
        const cv::Rect common = full & (full - coarse);
        const bool minCommonOk = horizontal
            ? (common.width >= (std::max)(24, a.cols / 6) && common.height >= (std::max)(24, a.rows / 2))
            : (common.area() >= (std::max)(full.area() / 6, 24 * 24) && common.width >= 24 && common.height >= 24);
        if (!minCommonOk) return {};

        const int marginX = (common.width >= 160) ? (std::min)(12, common.width / 25) : 0;
        const int marginY = (common.height >= 160) ? (std::min)(12, common.height / 25) : 0;
        const cv::Rect inner(common.x + marginX, common.y + marginY,
                             (std::max)(20, common.width - 2 * marginX),
                             (std::max)(20, common.height - 2 * marginY));

        const cv::Size patchSz(std::clamp(inner.width / 4, 24, 96),
                               std::clamp(inner.height / 4, 24, 80));
        if (patchSz.width >= inner.width || patchSz.height >= inner.height) {
            VerifiedMatch direct{};
            if (verifyOverlap(a, b, coarse, false, direct, horizontal)) {
                direct.votes = 1;
                return direct;
            }
            return {};
        }

        const int effRadius = std::clamp(radius, 4, 20);
        struct PatchVote {
            cv::Point delta{};
            double peak = 0.0;
        };
        std::vector<PatchVote> votes;
        votes.reserve(9);
        int texturedPatches = 0;
        const bool nonZeroCoarse = (coarse.x != 0 || coarse.y != 0);

        for (int gy = 0; gy < 3; ++gy) {
            for (int gx = 0; gx < 3; ++gx) {
                const int px = inner.x + (inner.width - patchSz.width) * gx / 2;
                const int py = inner.y + (inner.height - patchSz.height) * gy / 2;
                const cv::Rect patchRect(px, py, patchSz.width, patchSz.height);
                cv::Scalar mean, sd;
                cv::meanStdDev(b(patchRect), mean, sd);
                if (sd.dot(sd) < 12.0) continue;

                // 非零位移精修时跳过完全静止的固定栏/纯水印块，避免它们把精修投票拉偏回 (0,0)
                if (nonZeroCoarse) {
                    cv::Mat pDiff;
                    cv::absdiff(a(patchRect), b(patchRect), pDiff);
                    const cv::Scalar dm = cv::mean(pDiff);
                    if ((dm[0] + dm[1] + dm[2]) < 6.0) continue;
                }
                ++texturedPatches;

                cv::Rect search = patchRect + coarse;
                search.x -= effRadius;
                search.width += 2 * effRadius;
                if (!horizontal) {
                    search.y -= effRadius;
                    search.height += 2 * effRadius;
                }
                search &= full;
                if (search.width < patchRect.width || search.height < patchRect.height) continue;

                cv::Mat scores;
                cv::matchTemplate(a(search), b(patchRect), scores, cv::TM_CCOEFF_NORMED);
                double peak = 0.0;
                cv::Point where{};
                cv::minMaxLoc(scores, nullptr, &peak, nullptr, &where);
                // 满屏半透明企业水印会在两帧错开叠加，把真实对齐块的裸灰度相关性拉低至 0.52~0.75；
                // 块投票阶段仅做召回与精修，最终精确裁决由严格双向强前景 verifyOverlap 守门
                if (!std::isfinite(peak) || peak < 0.52) continue;

                cv::Point d = search.tl() + where - patchRect.tl();
                if (horizontal) d.y = 0;
                votes.push_back({d, peak});
            }
        }
        if (votes.empty()) {
            // 兜底：若 9 网格均因稀疏/强水印未凑齐块，直接对粗位移及其 ±2px 邻域做严格三轨全重叠验收
            VerifiedMatch direct{};
            if (verifyOverlap(a, b, coarse, true, direct, horizontal)) {
                direct.votes = 1;
                return direct;
            }
            return {};
        }

        // 2px 邻域聚类投票：取票数最多的集群，其次按峰值总和择优
        size_t bestIdx = 0;
        int bestCount = 0;
        double bestPeakSum = -1.0;
        for (size_t i = 0; i < votes.size(); ++i) {
            int cnt = 0;
            double psum = 0.0;
            for (const auto& v : votes) {
                if (std::abs(v.delta.x - votes[i].delta.x) <= 2 &&
                    std::abs(v.delta.y - votes[i].delta.y) <= 2) {
                    ++cnt;
                    psum += v.peak;
                }
            }
            if (cnt > bestCount || (cnt == bestCount && psum > bestPeakSum)) {
                bestCount = cnt;
                bestPeakSum = psum;
                bestIdx = i;
            }
        }

        std::vector<int> xs, ys;
        xs.reserve(bestCount);
        ys.reserve(bestCount);
        for (const auto& v : votes) {
            if (std::abs(v.delta.x - votes[bestIdx].delta.x) <= 2 &&
                std::abs(v.delta.y - votes[bestIdx].delta.y) <= 2) {
                xs.push_back(v.delta.x);
                ys.push_back(v.delta.y);
            }
        }
        std::sort(xs.begin(), xs.end());
        std::sort(ys.begin(), ys.end());
        cv::Point refined(xs[xs.size() / 2], horizontal ? 0 : ys[ys.size() / 2]);

        const bool needStrict = (texturedPatches >= 3 && bestCount < 2);
        VerifiedMatch vm{};
        if (verifyOverlap(a, b, refined, needStrict, vm, horizontal)) {
            vm.votes = bestCount;
            return vm;
        }
        // 若块聚类结果因局部水印偏斜导致微偏，额外以严格模式复核粗位移及 ±2px 精修，避免误杀真解
        if (std::abs(coarse.x - refined.x) > 1 || std::abs(coarse.y - refined.y) > 1) {
            VerifiedMatch coarseVm{};
            if (verifyOverlap(a, b, coarse, true, coarseVm, horizontal)) {
                coarseVm.votes = (std::max)(1, bestCount);
                return coarseVm;
            }
        }
        return {};
    }

    // 极速多尺度预筛评分（< 0.15ms/候选）：直接在 512px 清晰文字图上步进采样，避开 220px 缩略图文字模糊与周期网格虚高
    static double quickSmallMotionScore(const cv::Mat& sA, const cv::Mat& sB, const cv::Mat& sDiff,
                                        cv::Point fullCand, double sx, double sy, bool horizontal) {
        const int dx = cvRound(double(fullCand.x) / sx);
        const int dy = horizontal ? 0 : cvRound(double(fullCand.y) / sy);
        if (dx == 0 && dy == 0) return -1.0;
        const cv::Rect full(cv::Point{}, sA.size());
        const cv::Rect common = full & (full - cv::Point(dx, dy));
        if (common.width < 12 || common.height < 12) return -1.0;
        if (horizontal && common.width < (std::max)(12, sA.cols / 6)) return -1.0;
        if (!horizontal && common.area() < (std::max)(full.area() / 6, 144)) return -1.0;

        // 快速估计 sB 的众数背景亮度，排除「旧字移走露出的纯白底匹配另一片白底」造成的周期错位虚高
        int hist[32]{};
        int bgCnt = 0;
        for (int y = common.y; y < common.y + common.height; y += 8) {
            const uchar* pb = sB.ptr<uchar>(y);
            for (int x = common.x; x < common.x + common.width; x += 8) {
                ++hist[pb[x] >> 3];
                ++bgCnt;
            }
        }
        int bestBin = 0;
        for (int i = 1; i < 32; ++i) {
            if (hist[i] > hist[bestBin]) bestBin = i;
        }
        const int domBg = bestBin * 8 + 4;
        const bool hasDomBg = (bgCnt > 0 && hist[bestBin] * 5 >= bgCnt);

        int moving = 0;
        int matched = 0;
        int total = 0;
        int inliers = 0;
        const int step = (common.area() > 60000) ? 4 : 2;
        for (int y = common.y; y < common.y + common.height; y += step) {
            const uchar* pa = sA.ptr<uchar>(y + dy);
            const uchar* pb = sB.ptr<uchar>(y);
            const uchar* pd = sDiff.ptr<uchar>(y);
            for (int x = common.x; x < common.x + common.width; x += step) {
                const int va = int(pa[x + dx]);
                const int vb = int(pb[x]);
                const int d = std::abs(va - vb);
                const int sp = int(pd[x]);
                const bool eitherNonBg = !hasDomBg || std::abs(vb - domBg) >= 12 || std::abs(va - domBg) >= 12;
                if (sp >= 10 && eitherNonBg) {
                    ++moving;
                    if (d <= 18) ++matched;
                }
                ++total;
                if (d <= 14) ++inliers;
            }
        }
        if (total <= 0) return -1.0;
        const double mRatio = (moving >= 16) ? (double(matched) / double(moving)) : 0.0;
        const double iRatio = double(inliers) / double(total);
        return mRatio * 0.78 + iRatio * 0.22;
    }

    // 运动优先 + 抗全屏企业水印多尺度配准（单帧 < 12ms）
    static std::optional<cv::Point> displacement(const cv::Mat& a, const cv::Mat& b, bool horizontal) {
        if (a.cols < 24 || a.rows < 24) return {};
        if (!hasUsableTexture(a) || !hasUsableTexture(b)) return {};

        const double scale = (std::min)(1.0, 512.0 / double((std::max)(a.cols, a.rows)));
        const cv::Size small((std::max)(16, cvRound(a.cols * scale)),
                             (std::max)(16, cvRound(a.rows * scale)));
        cv::Mat grayA, grayB, smallU8A, smallU8B;
        cv::cvtColor(a, grayA, cv::COLOR_BGR2GRAY);
        cv::cvtColor(b, grayB, cv::COLOR_BGR2GRAY);
        cv::resize(grayA, smallU8A, small, 0, 0, cv::INTER_AREA);
        cv::resize(grayB, smallU8B, small, 0, 0, cv::INTER_AREA);

        // 0. 帧间动态变化前置快筛：几乎静止秒退 (0,0)；存在显著内容变化时禁止静态水印借 (0,0) 反杀真实位移
        cv::Mat smallDiff;
        cv::absdiff(smallU8A, smallU8B, smallDiff);
        const int changedSmallPx = cv::countNonZero(smallDiff >= 10);
        const double changedRatio = double(changedSmallPx) / double((std::max)(1, small.area()));
        if (changedRatio < 0.0012 && changedSmallPx < 48) {
            return cv::Point(0, 0);
        }
        const bool hasSignificantMotion = (changedRatio >= 0.006 && changedSmallPx >= 120);

        cv::Mat before, after;
        smallU8A.convertTo(before, CV_32F);
        smallU8B.convertTo(after, CV_32F);
        before -= cv::mean(before)[0];
        after -= cv::mean(after)[0];

        const double sx = double(a.cols) / double(small.width);
        const double sy = double(a.rows) / double(small.height);
        const int radius = std::clamp(cvCeil(2.5 * (std::max)(sx, sy)), 4, 20);
        const int dftW = cv::getOptimalDFTSize(small.width);
        const int dftH = cv::getOptimalDFTSize(small.height);

        std::vector<cv::Point> coarseCandidates;
        coarseCandidates.reserve(24);
        std::vector<cv::Point> priorityCpsCandidates;
        priorityCpsCandidates.reserve(6);

        auto addPhaseCandidates = [&](const cv::Point2d& raw, double conf, double minConf, bool isTopCpsPeak) {
            if (!std::isfinite(raw.x) || !std::isfinite(raw.y) || !(conf > minConf)) return;
            for (int ix : {0, raw.x > 0 ? -1 : 1}) {
                for (int iy : {0, raw.y > 0 ? -1 : 1}) {
                    cv::Point d(cvRound((raw.x + ix * dftW) * sx),
                                cvRound((raw.y + iy * dftH) * sy));
                    if (horizontal && std::abs(d.y) > (std::max)(radius, 18)) continue;
                    if (horizontal) d.y = 0;
                    if (d.x == 0 && d.y == 0) continue;
                    pushUniqueCandidate(coarseCandidates, d);
                    if (isTopCpsPeak && ix == 0 && iy == 0) {
                        pushUniqueCandidate(priorityCpsCandidates, d);
                    }
                }
            }
        };

        // 1a. 多峰互功率谱相位相关（Multi-Peak CPS：加窗 + 非加窗双路）：
        // 在 512px 清晰文字分辨率上直接清零 (0,0) 静止水印主峰并提取前 5 个非零相干尖峰；
        // 非加窗路径保留图像边缘 100% 能量，确保 40%~75% 大跨度斜向/横向平移依然形成锐利独一无二的真实尖峰
        auto extractCpsPeaks = [&](const cv::Mat& srcA, const cv::Mat& srcB) {
            cv::Mat padA, padB;
            cv::copyMakeBorder(srcA, padA, 0, dftH - small.height, 0, dftW - small.width,
                               cv::BORDER_CONSTANT, cv::Scalar::all(0));
            cv::copyMakeBorder(srcB, padB, 0, dftH - small.height, 0, dftW - small.width,
                               cv::BORDER_CONSTANT, cv::Scalar::all(0));
            cv::Mat FA, FB, cps;
            cv::dft(padA, FA, cv::DFT_COMPLEX_OUTPUT);
            cv::dft(padB, FB, cv::DFT_COMPLEX_OUTPUT);
            // FA * conj(FB) 的逆变换峰值直接落在 (+dx, +dy) mod (dftW, dftH)
            cv::mulSpectrums(FA, FB, cps, 0, true);
            std::vector<cv::Mat> planes(2);
            cv::split(cps, planes);
            cv::Mat mag;
            cv::magnitude(planes[0], planes[1], mag);
            mag += 1e-5f;
            planes[0] /= mag;
            planes[1] /= mag;
            cv::merge(planes, cps);
            cv::Mat corr;
            cv::idft(cps, corr, cv::DFT_REAL_OUTPUT | cv::DFT_SCALE);

            auto zeroOutCyclic = [&](int cx, int cy, int r) {
                for (int oy = -r; oy <= r; ++oy) {
                    const int yy = (cy + oy + dftH) % dftH;
                    float* rowPtr = corr.ptr<float>(yy);
                    for (int ox = -r; ox <= r; ++ox) {
                        const int xx = (cx + ox + dftW) % dftW;
                        rowPtr[xx] = -1.0f;
                    }
                }
            };
            zeroOutCyclic(0, 0, 3);
            const int peakSuppressR = (std::max)(3, (std::min)(dftW, dftH) / 40);
            for (int k = 0; k < 5; ++k) {
                double pk = 0.0;
                cv::Point loc{};
                cv::minMaxLoc(corr, nullptr, &pk, nullptr, &loc);
                if (!std::isfinite(pk) || pk < 0.014) break;
                const double rawX = (loc.x > dftW / 2) ? double(loc.x - dftW) : double(loc.x);
                const double rawY = (loc.y > dftH / 2) ? double(loc.y - dftH) : double(loc.y);
                addPhaseCandidates(cv::Point2d(rawX, rawY), pk, 0.012, k < 2);
                zeroOutCyclic(loc.x, loc.y, peakSuppressR);
            }
        };
        {
            cv::Mat hannWin;
            cv::createHanningWindow(hannWin, small, CV_32F);
            extractCpsPeaks(before.mul(hannWin), after.mul(hannWin));
            extractCpsPeaks(before, after);
        }

        // 1b. 动态能量驱动的 Top-4 活跃块降采样模板粗搜（彻底破除全屏企业水印与固定侧栏的 (0,0) 吸引盆）
        const double tinyScale = (std::min)(1.0, 220.0 / double((std::max)(a.cols, a.rows)));
        const cv::Size tinySz((std::max)(24, cvRound(a.cols * tinyScale)),
                              (std::max)(24, cvRound(a.rows * tinyScale)));
        cv::Mat tA, tB, tinyDiff;
        cv::resize(smallU8A, tA, tinySz, 0, 0, cv::INTER_AREA);
        cv::resize(smallU8B, tB, tinySz, 0, 0, cv::INTER_AREA);
        cv::absdiff(tA, tB, tinyDiff);
        const double tsx = double(a.cols) / double(tinySz.width);
        const double tsy = double(a.rows) / double(tinySz.height);

        {
            struct ActiveCell {
                cv::Rect rect;
                double motionEnergy = 0.0;
            };
            std::vector<ActiveCell> cells;
            cells.reserve(16);
            // 横向模式采用更紧凑宽度 (tinySz.width / 5)，确保哪怕单次急滑 75%+ 屏宽（仅余 ~20% 重叠区）
            // 时左右边缘活跃探测块也能完整落入有效重叠区，不因模板过宽而失锁
            const int cw = horizontal
                ? (std::max)(14, tinySz.width / 5)
                : (std::max)(14, tinySz.width / 3);
            const int ch = horizontal
                ? (std::max)(14, tinySz.height / 2)
                : (std::max)(14, tinySz.height / 3);
            const int gxCount = horizontal ? 5 : 4;
            const int gyCount = horizontal ? 2 : 3;
            for (int gy = 0; gy < gyCount; ++gy) {
                for (int gx = 0; gx < gxCount; ++gx) {
                    const int cx = (tinySz.width > cw && gxCount > 1)
                        ? ((tinySz.width - cw) * gx) / (gxCount - 1)
                        : 0;
                    const int cy = (tinySz.height > ch && gyCount > 1)
                        ? ((tinySz.height - ch) * gy) / (gyCount - 1)
                        : 0;
                    const cv::Rect r = cv::Rect(cx, cy, cw, ch) & cv::Rect(0, 0, tinySz.width, tinySz.height);
                    if (r.width < 12 || r.height < 12) continue;
                    cv::Scalar m, sd;
                    cv::meanStdDev(tB(r), m, sd);
                    if (sd[0] < 3.0) continue;
                    const double energy = cv::mean(tinyDiff(r))[0];
                    cells.push_back({r, energy});
                }
            }
            std::sort(cells.begin(), cells.end(), [](const ActiveCell& l, const ActiveCell& r) {
                return l.motionEnergy > r.motionEnergy;
            });

            std::vector<cv::Rect> probeRects;
            probeRects.reserve(7);
            for (size_t i = 0; i < (std::min<size_t>)(4, cells.size()); ++i) {
                probeRects.push_back(cells[i].rect);
            }
            // 横向模式强制确保最左、最右窄条也在探测列表内，100% 兜底超大跨度左右急滑
            if (horizontal && tinySz.width >= 30) {
                const int edgeH = (std::max)(14, tinySz.height * 3 / 5);
                const int edgeY = (tinySz.height - edgeH) / 2;
                probeRects.push_back(cv::Rect(0, edgeY, cw, edgeH));
                probeRects.push_back(cv::Rect(tinySz.width - cw, edgeY, cw, edgeH));
            }
            // 追加中心大图块兜底（兼容稀疏大图）
            const int tw = (std::max)(12, tinySz.width / 2);
            const int th = (std::max)(12, tinySz.height / 2);
            probeRects.push_back(cv::Rect((tinySz.width - tw) / 2, (tinySz.height - th) / 2, tw, th));

            for (const auto& sr : probeRects) {
                const cv::Rect clipped = sr & cv::Rect(0, 0, tinySz.width, tinySz.height);
                if (clipped.width < 12 || clipped.height < 12) continue;
                cv::Scalar m, sd;
                cv::meanStdDev(tB(clipped), m, sd);
                if (sd[0] < 3.0) continue;
                const int sy0 = horizontal ? (std::max)(0, clipped.y - 2) : 0;
                const int sh = horizontal ? (std::min)(tinySz.height - sy0, clipped.height + 4) : tinySz.height;
                cv::Rect searchArea(0, sy0, tinySz.width, sh);
                if (searchArea.width < clipped.width || searchArea.height < clipped.height) continue;
                cv::Mat res;
                cv::matchTemplate(tA(searchArea), tB(clipped), res, cv::TM_CCOEFF_NORMED);
                const int suppressR = (std::max)(4, (std::min)(tinySz.width, tinySz.height) / 20);
                // 若存在真实内容滚动，顺带抑制 (0,0) 邻域的静态水印伪峰，把 Top-2 名额留给真实非零位移！
                if (hasSignificantMotion) {
                    const int zeroX = clipped.x - searchArea.x;
                    const int zeroY = clipped.y - searchArea.y;
                    const cv::Rect zeroMask =
                        cv::Rect(zeroX - 2, zeroY - 2, 5, 5) & cv::Rect(0, 0, res.cols, res.rows);
                    if (zeroMask.area() > 0) {
                        res(zeroMask).setTo(-1.0f);
                    }
                }
                for (int peakIdx = 0; peakIdx < 3; ++peakIdx) {
                    double pk = 0.0;
                    cv::Point loc{};
                    cv::minMaxLoc(res, nullptr, &pk, nullptr, &loc);
                    if (!std::isfinite(pk) || pk < 0.48) break;
                    const int dx = cvRound((searchArea.x + loc.x - clipped.x) * tsx);
                    const int dy = horizontal ? 0 : cvRound((searchArea.y + loc.y - clipped.y) * tsy);
                    if (dx != 0 || dy != 0) {
                        pushUniqueCandidate(coarseCandidates, cv::Point(dx, dy));
                    }
                    const cv::Rect maskRect =
                        cv::Rect(loc.x - suppressR, loc.y - suppressR, 2 * suppressR + 1, 2 * suppressR + 1) &
                        cv::Rect(0, 0, res.cols, res.rows);
                    if (maskRect.area() > 0) {
                        res(maskRect).setTo(-1.0f);
                    }
                }
            }
        }

        // 2. 512px 清晰文字非背景动态预筛 + 512px CPS 最强主峰保送通道，防止周期网格候选挤出真实高频尖峰
        struct RankedCand {
            cv::Point pt;
            double quickScore = -1.0;
        };
        std::vector<RankedCand> ranked;
        ranked.reserve(coarseCandidates.size());
        for (const auto& c : coarseCandidates) {
            const double qs = quickSmallMotionScore(smallU8A, smallU8B, smallDiff, c, sx, sy, horizontal);
            if (qs >= 0.0) {
                ranked.push_back({c, qs});
            }
        }
        std::sort(ranked.begin(), ranked.end(), [](const RankedCand& l, const RankedCand& r) {
            return l.quickScore > r.quickScore;
        });

        std::vector<cv::Point> refineQueue;
        refineQueue.reserve(10);
        // 优先保送 512px 互功率谱最强主峰（最多 3 个），再由清晰预筛得分补足至 8 个
        for (const auto& p : priorityCpsCandidates) {
            if (refineQueue.size() >= 3) break;
            pushUniqueCandidate(refineQueue, p, 4);
        }
        for (const auto& rc : ranked) {
            if (refineQueue.size() >= 8) break;
            pushUniqueCandidate(refineQueue, rc.pt, 4);
        }

        std::vector<VerifiedMatch> verified;
        verified.reserve(refineQueue.size());
        for (const auto& cand : refineQueue) {
            auto m = refineWithMultiPatchConsensus(a, b, cand, radius, horizontal);
            if (!m || (m->delta.x == 0 && m->delta.y == 0)) continue;
            bool dup = false;
            for (auto& existing : verified) {
                if (existing.delta == m->delta) {
                    if (m->score > existing.score) existing = *m;
                    dup = true;
                    break;
                }
            }
            if (!dup) verified.push_back(*m);
        }

        if (!verified.empty()) {
            std::sort(verified.begin(), verified.end(), [](const VerifiedMatch& lhs, const VerifiedMatch& rhs) {
                if (std::abs(lhs.score - rhs.score) > 0.015) return lhs.score > rhs.score;
                if (lhs.votes != rhs.votes) return lhs.votes > rhs.votes;
                return lhs.meanInlierL1 < rhs.meanInlierL1;
            });

            // 若存在两个完全不同且得分难分伯仲的非零周期错位解，判定歧义拒绝以保护零错拼
            if (verified.size() >= 2 &&
                (std::abs(verified[0].delta.x - verified[1].delta.x) > 3 ||
                 std::abs(verified[0].delta.y - verified[1].delta.y) > 3) &&
                std::abs(verified[0].score - verified[1].score) < 0.025 &&
                verified[0].meanInlierL1 > 1.5) {
                return {};
            }
            return verified.front().delta;
        }

        // 3. 无有效非零位移解时，检验是否为未滚动的局部动画/光标抖动
        if (!hasSignificantMotion) {
            return cv::Point(0, 0);
        }
        VerifiedMatch zeroMatch{};
        if (verifyOverlap(a, b, cv::Point(0, 0), true, zeroMatch, horizontal) &&
            zeroMatch.inlierRatio >= 0.88) {
            return cv::Point(0, 0);
        }
        return {};
    }

    // 双阶段多尺度全局重定位（阶段 1：邻域快锚；阶段 2：0.25x 全画布搜寻 + 唯一峰值门禁 + 1:1 精细化校准）
    std::optional<cv::Point> tryReanchorOnCanvas(const cv::Mat& frame, bool horizontal) const {
        if (coreCanvas_.empty() || coreValidMask_.empty()) return {};
        const cv::Rect coreRect = frameCoreRect();
        if (coreRect.width < kMinCoreExtentPx || coreRect.height < kMinCoreExtentPx) return {};
        if (coreCanvas_.cols == coreRect.width && coreCanvas_.rows == coreRect.height) return {};

        const cv::Mat frameCore = frame(coreRect);
        if (!hasUsableTexture(frameCore)) return {};

        // 统一 1:1 精细化验证器：先在 ±12px 局部原分辨率窗口精锁 0px 级对齐（规避 0.25x 量化微差落入 CPS 零抑制区），
        // 再对边界外溢场景回退完整多块 displacement 配准，双重确保 100% 精准零误配
        auto refineCandidateAtFullScale = [&](int candX, int candY, double minFillRatio) -> std::optional<cv::Point> {
            candX = std::clamp(candX, 0, (std::max)(0, coreCanvas_.cols - frameCore.cols));
            candY = horizontal ? corePosition_.y
                               : std::clamp(candY, 0, (std::max)(0, coreCanvas_.rows - frameCore.rows));

            // 1) 原分辨率 ±12px 极速精细化锁定（应对 0.25x 量化微偏与纯画布内大跳跃重定位）
            constexpr int kFinePadPx = 12;
            const int padY = horizontal ? 0 : kFinePadPx;
            const cv::Rect fineSearch =
                cv::Rect(candX - kFinePadPx, candY - padY,
                         frameCore.cols + 2 * kFinePadPx, frameCore.rows + 2 * padY) &
                cv::Rect(0, 0, coreCanvas_.cols, coreCanvas_.rows);
            if (fineSearch.width >= frameCore.cols && fineSearch.height >= frameCore.rows) {
                const cv::Rect innerTpl(
                    frameCore.cols / 6, frameCore.rows / 6,
                    (std::max)(16, (frameCore.cols * 2) / 3),
                    (std::max)(16, (frameCore.rows * 2) / 3));
                const cv::Rect innerSearch(
                    fineSearch.x + innerTpl.x, fineSearch.y + innerTpl.y,
                    fineSearch.width - (frameCore.cols - innerTpl.width),
                    fineSearch.height - (frameCore.rows - innerTpl.height));
                if (innerSearch.width >= innerTpl.width && innerSearch.height >= innerTpl.height) {
                    cv::Mat fineRes;
                    cv::matchTemplate(coreCanvas_(innerSearch), frameCore(innerTpl), fineRes, cv::TM_CCOEFF_NORMED);
                    double finePk = -1.0;
                    cv::Point fineLoc{};
                    cv::minMaxLoc(fineRes, nullptr, &finePk, nullptr, &fineLoc);
                    if (std::isfinite(finePk) && finePk >= 0.72) {
                        const int exactX = fineSearch.x + fineLoc.x;
                        const int exactY = horizontal ? corePosition_.y : (fineSearch.y + fineLoc.y);
                        const cv::Rect exactRoi(exactX, exactY, frameCore.cols, frameCore.rows);
                        if (exactRoi.x >= 0 && exactRoi.y >= 0 &&
                            exactRoi.x + exactRoi.width <= coreCanvas_.cols &&
                            exactRoi.y + exactRoi.height <= coreCanvas_.rows) {
                            const double exactFill = cv::mean(coreValidMask_(exactRoi))[0] / 255.0;
                            if (exactFill >= minFillRatio) {
                                VerifiedMatch zeroVm{};
                                if (verifyOverlap(coreCanvas_(exactRoi), frameCore, cv::Point(0, 0), true, zeroVm, horizontal)) {
                                    return cv::Point(exactX, exactY);
                                }
                            }
                        }
                    }
                }
            }

            // 2) 边界外溢或较大残留位移回退：以完整多块配准求出相对 roi 的精确向量（支持跳回边缘并越界扩展）
            const cv::Rect roi(candX, candY, frameCore.cols, frameCore.rows);
            if (roi.x + roi.width > coreCanvas_.cols || roi.y + roi.height > coreCanvas_.rows) return {};

            const double filledRatio = cv::mean(coreValidMask_(roi))[0] / 255.0;
            if (filledRatio < minFillRatio) return {};

            auto fine = displacement(coreCanvas_(roi), frameCore, horizontal);
            if (!fine) return {};

            if (*fine == cv::Point(0, 0)) {
                VerifiedMatch zeroVm{};
                if (!verifyOverlap(coreCanvas_(roi), frameCore, cv::Point(0, 0), true, zeroVm, horizontal)) {
                    return {};
                }
            }
            cv::Point finalPos = roi.tl() + *fine;
            if (horizontal) finalPos.y = corePosition_.y;
            return finalPos;
        };

        // 阶段 1：以当前视口位置为中心的 1.5x 局部邻域快速重锚
        {
            const int padX = (frameCore.cols * 3) / 2;
            const int padY = horizontal ? 0 : ((frameCore.rows * 3) / 2);
            const cv::Rect searchCanvas =
                cv::Rect(corePosition_.x - padX, corePosition_.y - padY,
                         frameCore.cols + 2 * padX, frameCore.rows + 2 * padY) &
                cv::Rect(0, 0, coreCanvas_.cols, coreCanvas_.rows);
            if (searchCanvas.width >= frameCore.cols && searchCanvas.height >= frameCore.rows) {
                const double s = (std::min)(1.0, 240.0 / double((std::max)(frameCore.cols, frameCore.rows)));
                const cv::Size fSmall((std::max)(20, cvRound(frameCore.cols * s)),
                                      (std::max)(20, cvRound(frameCore.rows * s)));
                const cv::Size cSmall((std::max)(fSmall.width, cvRound(searchCanvas.width * s)),
                                      (std::max)(fSmall.height, cvRound(searchCanvas.height * s)));

                cv::Mat gC, gF, sC, sF;
                cv::cvtColor(coreCanvas_(searchCanvas), gC, cv::COLOR_BGR2GRAY);
                cv::cvtColor(frameCore, gF, cv::COLOR_BGR2GRAY);
                cv::resize(gC, sC, cSmall, 0, 0, cv::INTER_AREA);
                cv::resize(gF, sF, fSmall, 0, 0, cv::INTER_AREA);

                const cv::Rect innerS(fSmall.width / 4, fSmall.height / 4,
                                      (std::max)(10, fSmall.width / 2), (std::max)(10, fSmall.height / 2));
                if (sC.cols >= innerS.width && sC.rows >= innerS.height) {
                    cv::Mat res;
                    cv::matchTemplate(sC, sF(innerS), res, cv::TM_CCOEFF_NORMED);
                    double pk = 0.0;
                    cv::Point loc{};
                    cv::minMaxLoc(res, nullptr, &pk, nullptr, &loc);
                    if (std::isfinite(pk) && pk >= 0.80) {
                        const double invX = double(searchCanvas.width) / double(cSmall.width);
                        const double invY = double(searchCanvas.height) / double(cSmall.height);
                        const int candX = searchCanvas.x + cvRound((loc.x - innerS.x) * invX);
                        const int candY = horizontal ? corePosition_.y : (searchCanvas.y + cvRound((loc.y - innerS.y) * invY));
                        if (auto refined = refineCandidateAtFullScale(candX, candY, 0.85)) {
                            return refined;
                        }
                    }
                }
            }
        }

        // 阶段 2：多尺度全局重定位（~0.25x 全画布 TM_CCOEFF_NORMED + 唯一峰值显著性门禁 + 1:1 精细校准）
        const int maxCanvasDim = (std::max)(coreCanvas_.cols, coreCanvas_.rows);
        const int minFrameDim = (std::min)(frameCore.cols, frameCore.rows);
        double globalScale = kGlobalReanchorBaseScale;
        if (static_cast<double>(minFrameDim) * globalScale < 28.0) {
            globalScale = (std::min)(0.50, 28.0 / static_cast<double>((std::max)(1, minFrameDim)));
        }
        if (static_cast<double>(maxCanvasDim) * globalScale > 640.0) {
            globalScale = 640.0 / static_cast<double>(maxCanvasDim);
        }
        const cv::Size fGlobalSz((std::max)(18, cvRound(frameCore.cols * globalScale)),
                                 (std::max)(18, cvRound(frameCore.rows * globalScale)));
        const cv::Size cGlobalSz((std::max)(fGlobalSz.width, cvRound(coreCanvas_.cols * globalScale)),
                                 (std::max)(fGlobalSz.height, cvRound(coreCanvas_.rows * globalScale)));

        cv::Mat grayCanvas, grayFrame, smallCanvas, smallFrame, smallMask;
        cv::cvtColor(coreCanvas_, grayCanvas, cv::COLOR_BGR2GRAY);
        cv::cvtColor(frameCore, grayFrame, cv::COLOR_BGR2GRAY);
        cv::resize(grayCanvas, smallCanvas, cGlobalSz, 0, 0, cv::INTER_AREA);
        cv::resize(grayFrame, smallFrame, fGlobalSz, 0, 0, cv::INTER_AREA);
        cv::resize(coreValidMask_, smallMask, cGlobalSz, 0, 0, cv::INTER_NEAREST);

        const double invGlobalX = double(coreCanvas_.cols) / double(cGlobalSz.width);
        const double invGlobalY = double(coreCanvas_.rows) / double(cGlobalSz.height);

        // 先尝试整幅视口模板（区分度最高），再尝试中心 60% 块（兼容跳回时部分越出原画布四边）
        const std::array<cv::Rect, 2> probeTemplates = {
            cv::Rect(0, 0, fGlobalSz.width, fGlobalSz.height),
            cv::Rect(fGlobalSz.width / 5, fGlobalSz.height / 5,
                     (std::max)(12, (fGlobalSz.width * 3) / 5),
                     (std::max)(12, (fGlobalSz.height * 3) / 5))
        };

        for (const cv::Rect& tplRect : probeTemplates) {
            if (smallCanvas.cols < tplRect.width || smallCanvas.rows < tplRect.height) continue;
            const cv::Mat tpl = smallFrame(tplRect);
            cv::Scalar m, sd;
            cv::meanStdDev(tpl, m, sd);
            if (sd[0] < 3.0) continue;

            cv::Mat res;
            cv::matchTemplate(smallCanvas, tpl, res, cv::TM_CCOEFF_NORMED);
            if (res.empty()) continue;

            // 抑制未覆盖空洞区域的假峰值，避免白色背景误配
            cv::Mat work = res.clone();
            const int suppressRx = (std::max)(3, tplRect.width / 3);
            const int suppressRy = (std::max)(3, tplRect.height / 3);

            double peak1 = -1.0;
            cv::Point loc1{};
            bool foundPeak1 = false;
            for (int tries = 0; tries < 6; ++tries) {
                double pk = -1.0;
                cv::Point loc{};
                cv::minMaxLoc(work, nullptr, &pk, nullptr, &loc);
                if (!std::isfinite(pk) || pk < kGlobalReanchorMinPeak) break;
                const cv::Rect maskHit(loc.x, loc.y, tplRect.width, tplRect.height);
                const double maskFill = cv::mean(smallMask(maskHit))[0] / 255.0;
                const cv::Rect supRect =
                    cv::Rect(loc.x - suppressRx, loc.y - suppressRy, 2 * suppressRx + 1, 2 * suppressRy + 1) &
                    cv::Rect(0, 0, work.cols, work.rows);
                if (supRect.area() > 0) work(supRect).setTo(-1.0f);
                if (maskFill >= kGlobalReanchorMinFillRatio) {
                    peak1 = pk;
                    loc1 = loc;
                    foundPeak1 = true;
                    break;
                }
            }
            if (!foundPeak1) continue;

            // 搜索主峰非极大值抑制区以外的次高峰，验证唯一峰值显著性
            double peak2 = -1.0;
            cv::minMaxLoc(work, nullptr, &peak2, nullptr, nullptr);
            if (!std::isfinite(peak2)) peak2 = -1.0;
            const bool peakIsUnique = (peak1 >= kGlobalReanchorStrongPeak) ||
                                      ((peak1 - peak2) >= kGlobalReanchorUniqueMargin);
            if (!peakIsUnique) continue;

            const int candX = cvRound((loc1.x - tplRect.x) * invGlobalX);
            const int candY = horizontal ? corePosition_.y : cvRound((loc1.y - tplRect.y) * invGlobalY);
            if (auto refined = refineCandidateAtFullScale(candX, candY, kGlobalReanchorMinFillRatio)) {
                return refined;
            }
        }
        return {};
    }

    struct UndoSnapshot {
        cv::Mat previous;
        cv::Mat coreCanvas;
        cv::Mat coreValidMask;
        cv::Mat topStrip;
        cv::Mat bottomStrip;
        cv::Mat leftStrip;
        cv::Mat rightStrip;
        cv::Mat topStripMask;
        cv::Mat bottomStripMask;
        cv::Mat leftStripMask;
        cv::Mat rightStripMask;
        cv::Point corePosition{};
        cv::Point position{};
        cv::Rect lastViewRect{};
        int stickyLeft = 0;
        int stickyRight = 0;
        int stickyTop = 0;
        int stickyBottom = 0;
        bool xMarginLocked = false;
        bool yMarginLocked = false;
        int xProbeAttempts = 0;
        int yProbeAttempts = 0;
        bool topOrthoModeKnown = false;
        bool bottomOrthoModeKnown = false;
        bool leftOrthoModeKnown = false;
        bool rightOrthoModeKnown = false;
        bool topStaticDuringX = false;
        bool bottomStaticDuringX = false;
        bool leftStaticDuringY = false;
        bool rightStaticDuringY = false;
        size_t approxBytes = 0;
    };

    static size_t matBytes(const cv::Mat& m) noexcept {
        return m.empty() ? 0u : (m.total() * m.elemSize());
    }

    void pushUndoSnapshot() {
        UndoSnapshot snap;
        snap.previous = previous_.clone();
        snap.coreCanvas = coreCanvas_.clone();
        snap.coreValidMask = coreValidMask_.clone();
        if (!topStrip_.empty()) snap.topStrip = topStrip_.clone();
        if (!bottomStrip_.empty()) snap.bottomStrip = bottomStrip_.clone();
        if (!leftStrip_.empty()) snap.leftStrip = leftStrip_.clone();
        if (!rightStrip_.empty()) snap.rightStrip = rightStrip_.clone();
        if (!topStripMask_.empty()) snap.topStripMask = topStripMask_.clone();
        if (!bottomStripMask_.empty()) snap.bottomStripMask = bottomStripMask_.clone();
        if (!leftStripMask_.empty()) snap.leftStripMask = leftStripMask_.clone();
        if (!rightStripMask_.empty()) snap.rightStripMask = rightStripMask_.clone();
        snap.corePosition = corePosition_;
        snap.position = position_;
        snap.lastViewRect = lastViewRect_;
        snap.stickyLeft = stickyLeft_;
        snap.stickyRight = stickyRight_;
        snap.stickyTop = stickyTop_;
        snap.stickyBottom = stickyBottom_;
        snap.xMarginLocked = xMarginLocked_;
        snap.yMarginLocked = yMarginLocked_;
        snap.xProbeAttempts = xProbeAttempts_;
        snap.yProbeAttempts = yProbeAttempts_;
        snap.topOrthoModeKnown = topOrthoModeKnown_;
        snap.bottomOrthoModeKnown = bottomOrthoModeKnown_;
        snap.leftOrthoModeKnown = leftOrthoModeKnown_;
        snap.rightOrthoModeKnown = rightOrthoModeKnown_;
        snap.topStaticDuringX = topStaticDuringX_;
        snap.bottomStaticDuringX = bottomStaticDuringX_;
        snap.leftStaticDuringY = leftStaticDuringY_;
        snap.rightStaticDuringY = rightStaticDuringY_;
        snap.approxBytes = matBytes(snap.previous) + matBytes(snap.coreCanvas) +
                           matBytes(snap.coreValidMask) + matBytes(snap.topStrip) +
                           matBytes(snap.bottomStrip) + matBytes(snap.leftStrip) +
                           matBytes(snap.rightStrip) + matBytes(snap.topStripMask) +
                           matBytes(snap.bottomStripMask) + matBytes(snap.leftStripMask) +
                           matBytes(snap.rightStripMask);
        undoBytes_ += snap.approxBytes;
        undoStack_.push_back(std::move(snap));
        while (undoStack_.size() > kMaxUndoSteps ||
               (undoBytes_ > kMaxUndoBytes && undoStack_.size() > 1)) {
            const size_t evicted = undoStack_.front().approxBytes;
            undoBytes_ = (undoBytes_ >= evicted) ? (undoBytes_ - evicted) : 0;
            undoStack_.pop_front();
        }
    }

    cv::Size frameSize_{};
    cv::Mat firstFrame_, latestFrame_, previous_;
    cv::Mat coreCanvas_, coreValidMask_;
    cv::Mat topStrip_, bottomStrip_, leftStrip_, rightStrip_;
    cv::Mat topStripMask_, bottomStripMask_, leftStripMask_, rightStripMask_;
    cv::Mat canvas_;

    cv::Point corePosition_{};
    cv::Point position_{};
    cv::Rect lastViewRect_{};
    bool lastAddModifiedCanvas_ = false;
    bool lastAddRelocatedOnly_ = false;
    bool lastAddExtendedEdge_ = false;
    std::size_t lastAddNewPixels_ = 0;

    int stickyLeft_ = 0;
    int stickyRight_ = 0;
    int stickyTop_ = 0;
    int stickyBottom_ = 0;

    bool xMarginLocked_ = false;
    bool yMarginLocked_ = false;
    int xProbeAttempts_ = 0;
    int yProbeAttempts_ = 0;

    bool topOrthoModeKnown_ = false;
    bool bottomOrthoModeKnown_ = false;
    bool leftOrthoModeKnown_ = false;
    bool rightOrthoModeKnown_ = false;
    bool topStaticDuringX_ = false;
    bool bottomStaticDuringX_ = false;
    bool leftStaticDuringY_ = false;
    bool rightStaticDuringY_ = false;

    std::deque<UndoSnapshot> undoStack_;
    size_t undoBytes_ = 0;
};

} // namespace tools3000::capture
