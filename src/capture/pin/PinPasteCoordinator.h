#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinPasteCoordinator.h — 世界级连续历史贴图会话调度中枢与微晶字签渲染引擎
//
// 架构职责与算法契约:
//   1. 连续历史倒序出图 (Reverse History Rollback):
//      在连续触发贴图快捷键（如按第 1 次、第 2 次、第 3 次...）的会话窗口内，
//      依次决策贴出倒数第 1 张、倒数第 2 张、倒数第 3 张... 直至第 N 张；
//   2. 剪贴板与历史变动自愈 (Mutation Invalidation):
//      若在会话期间产生新截图或外部剪贴板序列号递增，自动将回溯游标重置为 0；
//   3. 超时重置机制 (Session Expiry):
//      超过设定阈值（默认 3000ms）未按贴图快捷键，会话自动过期重置；
//   4. 外部剪贴板与截图历史融合 (Seamless Fusion):
//      若系统剪贴板包含外部复制图片/文本/颜色，将其作为倒数第 1 项，
//      历史截图顺延为倒数第 2、3... 项，两类操作浑然一体；
//   5. 级联瀑布流与微晶字签垂直便签栈 (Smart Waterfall & Note Stacking):
//      依托 PinSpawnCalculator，截图原位还原，微晶字签相交时左对齐顺延下排零遮挡；
//   6. 微晶字签与色卡签高清渲染 (Micro-Glass Reference Note & Swatch):
//      基于 Direct2D + DirectWrite 高清抗锯齿排版，摒弃假标题栏，配合真圆角与零损原文复制。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINPASTECOORDINATOR_H
#define TOOLS3000_CAPTURE_PINPASTECOORDINATOR_H

#include <windows.h>
#include <memory>
#include <chrono>
#include <mutex>
#include <vector>
#include <string>
#include <optional>
#include <unordered_set>
#include <cstdint>
#include <opencv2/core.hpp>
#include "capture/core/ScreenCapture.h"

namespace tools3000::capture {

/// F3 文本卡片 DirectWrite 逐行真实字符盒布局（供贴图选字模式亚像素精准命中，0 OCR 误差）
struct TextCardBlockLayout {
    std::string utf8Text;
    cv::Rect lineBox;
    std::vector<cv::Rect> charBoxes;
};

/// 贴图候选条目
struct PinPasteCandidate {
    cv::Mat image;
    CaptureRegion region{};
    int padX = 0;
    int padY = 0;
    bool isFromClipboard = false;
    bool isGeneratedCard = false;
    float cardCornerRadius = 0.0f;
    std::wstring sourceText;
    std::wstring gifFilePath;        // 若源自本地多帧动画 GIF 文件，记录原始路径以便按动图贴图循环播放
    std::vector<TextCardBlockLayout> precomputedTextBlocks;
    std::string timestamp;
    uint64_t contentFingerprint = 0; // 64-bit 像素+文本内容指纹，用于防误杀同尺寸新图及桌面防重复套娃
};

/// 贴图决策结果
struct PinPasteDecision {
    PinPasteCandidate candidate;
    POINT spawnPos{0, 0};
    int reverseIndex = 0;            // 本次会话触发的累计步数 (0, 1, 2...)
    int targetIndex = 0;             // 实际映射到的候选索引 (0..totalCount-1)
    int totalCount = 0;              // 可用总候选数
    bool isLooped = false;           // 是否发生了环回至最新
    bool alreadyVisibleOnDesktop = false; // 所有候选均已在当前虚拟桌面展示，禁止重复套娃
};

class PinPasteCoordinator {
public:
    static PinPasteCoordinator& instance();

    /// 计算贴图内容的 64-bit 轻量指纹（尺寸 + 通道 + 16x16 网格采样像素 + 来源文本）
    static uint64_t computeContentFingerprint(const cv::Mat& image, const std::wstring& sourceText = {}) noexcept;

    /// 步进并计算下一次贴图的完整决策信息（状态机步进、原位/避让坐标计算）
    /// @param activeDesktopFingerprints 可选：当前虚拟桌面已可见的贴图内容指纹集合；传入后将自动跳过重复项并在全部已显示时拒绝套娃
    std::optional<PinPasteDecision> stepNext(
        const POINT* fallbackCursor = nullptr,
        const std::unordered_set<uint64_t>* activeDesktopFingerprints = nullptr);

    /// 重置连续贴图会话
    void reset();

    /// 当前回溯索引（0 = 倒数第 1 张，1 = 倒数第 2 张...）
    int currentReverseIndex() const;

    /// 会话是否处于激活状态（最近一次按键在超时窗口内）
    bool isSessionActive() const;

    /// 设置会话超时时间（毫秒）
    void setSessionTimeoutMs(int timeoutMs);

    /// 解析当前所有候选贴图列表（供单元测试与算法校验）
    std::vector<PinPasteCandidate> resolveCandidates(DWORD currentSeq, int historyCount);

    /// 颜色与微晶字签生成单一事实源（供 PinWindow 及连续回溯会话调度器共享复用）
    static bool parseHexColor(const std::wstring& s, cv::Scalar& bgr, std::wstring& label);
    /// 通用 CSS/设计色值解析：支持 #RGB/#RRGGBB/#RRGGBBAA、rgb()/rgba()、hsl()/hsla()
    static bool parseColorString(const std::wstring& s, cv::Scalar& bgr, std::wstring& label);
    static cv::Mat renderColorSwatch(const cv::Scalar& bgr, const std::wstring& label, float dpiScaleOverride = 1.0f);
    static cv::Mat renderTextToImage(const std::wstring& text, float dpiScaleOverride = 0.0f);
    static cv::Mat renderTextCard(const std::wstring& text,
                                  std::vector<TextCardBlockLayout>* outBlocks,
                                  float dpiScaleOverride = 0.0f);

private:
    PinPasteCoordinator() = default;
    PinPasteCoordinator(const PinPasteCoordinator&) = delete;
    PinPasteCoordinator& operator=(const PinPasteCoordinator&) = delete;

    mutable std::mutex m_mutex;
    int m_reverseIndex = 0;
    std::chrono::steady_clock::time_point m_lastTriggerTime{};
    DWORD m_lastClipboardSeq = 0;
    int m_lastHistoryCount = 0;
    uint64_t m_lastHistoryHeadId = 0;
    int m_sessionTimeoutMs = 3000;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINPASTECOORDINATOR_H
