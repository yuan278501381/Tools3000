#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScreenRecorder — 屏幕录制引擎
//
// 职责:
//   1. 通过 FFmpeg 编码录制屏幕
//   2. 支持 H.264 / H.265 / VP9 / GIF 编码
//   3. 区域录制 / 全屏录制
//   4. 录制状态管理（开始/暂停/恢复/停止）
//   5. 帧率控制
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SCREENRECORDER_H
#define TOOLS3000_CAPTURE_SCREENRECORDER_H

#include "capture/CaptureBackend.h"
#include "capture/CursorOverlay.h"
#include "capture/AudioCapture.h"
#include "capture/MfD3d11Encoder.h"
#include "capture/RecordingGpuProbe.h"
#include "capture/ScreenRecorderAsyncQueue.h"
#include "capture/StudioTimeline.h"
#include "core/utils/ReapableThreadSlot.h"

#include <opencv2/core.hpp>
#include <windows.h>
#include <filesystem>
#include <string>
#include <atomic>
#include <thread>
#include <functional>
#include <cstdint>
#include <mutex>
#include <vector>

namespace tools3000::capture {

class RecordEncodeWorkerClient;

/// 录制格式
enum class RecordFormat {
    MP4_H264,   // MP4 + H.264 编码
    MP4_H265,   // MP4 + H.265/HEVC 编码
    WebM_VP9,   // WebM + VP9 编码
    GIF,        // GIF 动图
};

/// 录制状态
enum class RecordState {
    Idle,       // 空闲
    Recording,  // 录制中
    Paused,     // 暂停
    Countdown,  // 开始前倒计时
};

/// 录屏音频采集初始默认开关（单一事实源：默认开启系统声音，默认关闭麦克风以保护用户隐私）
inline constexpr bool kDefaultCaptureSystemAudio = true;
inline constexpr bool kDefaultCaptureMicrophone = false;

/// 录制选项
struct RecordOptions {
    RecordFormat format = RecordFormat::MP4_H264;
    int fps = 30;                       // 帧率
    int width = 0;                      // 0 = 自动检测
    int height = 0;
    int regionX = 0;                    // 录制区域
    int regionY = 0;
    bool fullScreen = true;             // 全屏录制
    std::string outputPath;             // 输出文件路径
    int bitrateMbps = 8;               // 视频码率 (Mbps)
    bool includeCursor = true;          // 合成系统鼠标指针
    bool showClickEffects = false;      // 左键点击扩散动画
    bool showClickZoom = true;          // macOS 级点击微缩放与柔光水波纹
    bool includeKeycast = true;         // 录屏选区联动 Keycast 快捷键回显
    bool captureSystemAudio = kDefaultCaptureSystemAudio;    // WASAPI 扬声器回环（默认开启）
    bool captureMicrophone = kDefaultCaptureMicrophone;      // 默认通信麦克风（隐私优先默认关闭）
    std::string systemAudioDeviceId;    // 空值 = 当前默认输出设备
    std::string microphoneDeviceId;     // 空值 = 当前默认通信设备
    float systemAudioVolume = 1.0f;
    float microphoneVolume = 1.0f;
    int countdownSeconds = 3;          // 0 = 立即开始
    float cornerRadius = 0.0f;         // 录制区域圆角半径 (px)
    // Opt-in diagnostics only. No current release session switches away from
    // the proven CPU frame/encoder path when this is true.
    bool experimentalGpuEncoding = false;
    // Screen Studio 级自动运镜演播室双轨录制模式（纯净底片 + 高频光标/点击/焦点/语音时间轴）
    bool studioMode = false;
    bool voiceEnhance = true;       // 仅针对麦克风输入的人声降噪、均衡与防爆音（电脑系统声音原样保留）
    bool hideDesktopIcons = false;  // 录制期间自动隐藏桌面图标（停止后自动恢复）
    bool hideTaskbar = false;       // 录制期间自动隐藏任务栏（停止后自动恢复）
    HWND targetWindowHwnd = nullptr;          // 非空时启用 WGC 独立窗口硬件录制（窗口被遮挡/置底后台时仍 60FPS 纯净录制）
    bool captureTargetAppAudioOnly = true;    // 独立窗口录制且开启系统声音时，通过 WASAPI Process Loopback 仅录制目标窗口应用声音
    bool gifShowProgressBar = false;          // 直出 GIF 录制结束后在底部烧录平滑进度条
    int gifLoopCount = 0;                     // 直出 GIF 循环方式：0=无限循环，-1=播放一次（不循环）
    StudioRenderConfig studioConfig{};
};

/// 录制统计
struct RecordStats {
    int frameCount = 0;
    int droppedFrameCount = 0;            // 编码/捕获过载时主动跳过的时间槽
    double durationSec = 0.0;
    int64_t fileSizeBytes = 0;
    std::string captureBackend;
    std::string encoderName;
    std::string audioEncoderName;
    std::string audioError;
    bool hardwareEncoder = false;
    bool systemAudioActive = false;
    bool microphoneActive = false;
    std::uint64_t droppedAudioFrames = 0;
    std::uint64_t audioDiscontinuities = 0;
    std::uint64_t audioReconnectAttempts = 0;
    std::uint64_t audioReconnectSuccesses = 0;
    float systemAudioPeak = 0.0f;
    float microphonePeak = 0.0f;
    float mixedAudioPeak = 0.0f;
    bool systemAudioMuted = false;
    bool microphoneMuted = false;
    int countdownRemaining = 0;
    std::uint64_t diskFreeBytes = 0;
    std::int64_t estimatedRemainingSec = -1;
    bool storageWarning = false;
    double captureLatencyMs = 0.0;
    double conversionLatencyMs = 0.0;
    double encodeLatencyMs = 0.0;
    double pipelineLatencyMs = 0.0;
    double effectiveFps = 0.0;
    int adaptiveFrameStep = 1;
    bool performanceLimited = false;
    bool gpuExperimentRequested = false;
    bool gpuExperimentAvailable = false;
    std::string gpuExperimentStatus;
    bool windowCaptureMode = false;
    bool targetWindowMinimized = false;
    bool processLoopbackActive = false;
    std::string stopReason;
};

struct EncoderCapability {
    std::string format;
    std::string name;
    bool hardware = false;
};

struct RecordingCapabilities {
    std::vector<CaptureBackendInfo> captureBackends;
    std::vector<EncoderCapability> encoders;
    std::vector<AudioDeviceInfo> audioDevices;
    RecordingGpuProbe gpuEncoding;
    RecordingEncoderCapabilityReport encoderCapabilities;
};

/// GIF 调色板优化器 (Median-Cut 自适应调色板 + Sierra-2-4A 轻量误差扩散抖动 + 帧间透明差分包围盒)
struct GifPaletteOptimizer {
    uint32_t palette[256]{};
    uint8_t paletteR[256]{};
    uint8_t paletteG[256]{};
    uint8_t paletteB[256]{};
    uint8_t colorMap[32768]{};
    bool initialized = false;
    int frameCounter = 0;
    int validColorCount = 256;
    bool reserveTransparent = false;
    bool enableDithering = true;
    bool enableFrameDiff = false;
    bool lockPalette = false;
    float cornerRadius = 0.0f;

    std::vector<uint64_t> accumHist;
    std::vector<uint64_t> accumSumR;
    std::vector<uint64_t> accumSumG;
    std::vector<uint64_t> accumSumB;

    std::vector<uint8_t> prevFrameBgr;
    int prevWidth = 0;
    int prevHeight = 0;
    int lastDirtyLeft = 0;
    int lastDirtyTop = 0;
    int lastDirtyRight = 0;
    int lastDirtyBottom = 0;

    void resetFrameHistory() noexcept {
        prevFrameBgr.clear();
        prevWidth = 0;
        prevHeight = 0;
        lastDirtyLeft = 0;
        lastDirtyTop = 0;
        lastDirtyRight = 0;
        lastDirtyBottom = 0;
    }

    void resetHistogram();
    void accumulateHistogram(const uint8_t* srcData, int width, int height, int stride, int bpp);
    void finalizePaletteFromHistogram();
    void updatePalette(const uint8_t* srcData, int width, int height, int stride, int bpp);
    void quantizeFrame(const uint8_t* srcData, int width, int height, int stride, int bpp,
                       uint8_t* dstData, int dstLinesize, uint32_t* dstPalette);
};

/// 状态变化回调
using RecordStateCallback = std::function<void(RecordState state, const RecordStats& stats)>;

class ScreenRecorder {
public:
    static ScreenRecorder& instance();

    /// 初始化
    bool initialize();

    /// 关闭
    void shutdown();

    /// 开始录制
    bool startRecording(const RecordOptions& options);

    /// 暂停录制
    void pauseRecording();

    /// 恢复录制
    void resumeRecording();

    /// 跳过倒计时立即开录
    void skipCountdown();

    /// Applies immediately without restarting WASAPI or the encoder.
    void setAudioVolumes(float systemVolume, float microphoneVolume);
    bool toggleSystemAudioMuted();
    bool toggleMicrophoneMuted();

    /// 请求在录制/暂停中无损捕获当前高清快照 (Snapshot)
    void requestSnapshot();
    bool isSnapshotRequested() const { return m_snapshotRequested.load(); }

    using AsyncStopCallback = std::function<void(const std::string& savedPath, const RecordStats& finalStats)>;

    /// 停止录制（同步等待线程汇合与编码落盘，供后台收尾线程/插件停机/单测使用）
    std::string stopRecording();

    /// 微秒级原子冻结桌面帧与音频采集，并等待在途单帧采样临界区退出（确保点击结束后的任何 UI 变化 0% 混入视频）
    void freezeCaptureImmediately() noexcept;

    /// 异步停止录制：立即发出停止信号并在后台收尾线程执行 join + finalizeEncoder + 原子落盘，零阻塞 UI 主线程
    bool stopRecordingAsync(AsyncStopCallback onComplete = nullptr);
    bool isStopping() const noexcept { return m_stopping.load(std::memory_order_acquire); }
    void waitForAsyncStop();

    /// 当前状态
    RecordState state() const { return m_state.load(); }
    bool needsFinalization() const { return m_finalizePending.load(); }
    HWND activeTargetWindow() const noexcept { return m_activeTargetWindow.load(std::memory_order_acquire); }

    /// 录制统计
    RecordStats stats() const;

    /// Lightweight capability discovery for diagnostics and settings UI.
    static RecordingCapabilities capabilities();

    /// 轻量探测当前本机真实可用的录屏硬件/软件视频编码器能力（零伪报硬编）
    static RecordingEncoderCapabilityReport encoderCapabilities();

    /// 按录制格式返回候选编码器名称列表；softwareFallbackOnly=true 时跳过全部硬件/MFT 候选直奔稳定软编
    static std::vector<std::string> selectEncoderCandidateNames(
        RecordFormat format,
        bool softwareFallbackOnly = false);

    /// 设置状态回调
    void setStateCallback(RecordStateCallback callback);

    /// 测试专用：覆盖 WeChat GIF 20MB 触发阈值（0 表示采用系统默认 20MB - 512KB）
    static void setMaxGifBytesForTesting(std::uint64_t bytes);
    static std::uint64_t maxGifBytesForTesting();

    /// 测试专用：显式注入 Tools3000.exe 路径以验证独立短命录屏编码子进程 (--worker=record-encode)
    static void setOutOfProcessWorkerOverrideForTest(const std::filesystem::path& exePath);

    /// 查询并提取最近一次 Studio 演播室录制会话的时间轴、配置与内存实时预览牌组快照
    bool wasLastSessionStudioMode() const noexcept { return m_lastSessionWasStudioMode.load(std::memory_order_acquire); }
    int lastSessionBitrateMbps() const noexcept { return m_lastSessionBitrateMbps.load(std::memory_order_acquire); }
    StudioRenderConfig lastStudioConfig() const;
    StudioTimelineData takeLastStudioTimeline();
    std::vector<cv::Mat> takeLastStudioPreviewDeck();
    void clearStudioTransientData();

private:
    struct FrameTimings {
        double captureMs = 0.0;
        double conversionMs = 0.0;
        double encodeMs = 0.0;
        double totalMs = 0.0;
    };

    ScreenRecorder() = default;
    ~ScreenRecorder();
    ScreenRecorder(const ScreenRecorder&) = delete;
    ScreenRecorder& operator=(const ScreenRecorder&) = delete;

    /// 录制线程主循环
    void recordingLoop();

    /// 初始化音频与 FFmpeg 编码器（倒计时期间可在后台与倒计时圆盘并行预热，消除 UI 阻塞）
    bool prepareAudioAndEncoderForSession();

    /// 初始化 FFmpeg 编码器（softwareFallbackOnly=true 时跳过硬件/MFT 候选防止二次撞墙死锁）
    bool initializeEncoder(const RecordOptions& options, bool softwareFallbackOnly = false);

    /// 清理 FFmpeg 资源
    void cleanupEncoder();

    /// 捕获一帧并异步投递至有界编码帧槽池；m_frameIndex 是当前帧在恒定帧率时间线上的 PTS。
    bool captureAndEnqueueFrame(bool& outDroppedByQueue);
    /// 异步编码消费线程执行的真实编码函数（唯一操作远端/进程内编码器的单写者）
    bool encodeQueuedVideoFrame(const AsyncVideoEncodeQueue::FrameSlot& slot, double& outEncodeMs);
    bool ensureScaler(CapturePixelFormat format);
    bool initializeCaptureResources();
    void cleanupCaptureResources();
    bool writeAvailablePackets();
    bool initializeAudioEncoder(const RecordOptions& options);
    bool encodeAvailableAudio();
    bool writeAvailableAudioPackets();
    void dispatchSnapshotSave(const uint8_t* data, int width, int height, int stride, CapturePixelFormat format);
    void reapFinishedSnapshots(bool waitAll);

    void cleanupEncoder(bool& closeOk);
    bool finalizeEncoder();
    bool commitOutputFile(bool keepRecording);
    bool preflightOutputStorage();
    bool updateOutputStorageStatus();
    std::uint64_t estimatedBytesPerSecond() const;
    void notifyState(RecordState state);

    /// 生成输出文件路径
    std::string generateOutputPath(RecordFormat format) const;

    /// 格式对应的文件扩展名
    static std::string formatExtension(RecordFormat format);

    std::atomic<RecordState> m_state{RecordState::Idle};
    std::atomic<bool> m_captureFrozen{false};
    std::atomic<bool> m_stopping{false};
    std::atomic<bool> m_finalizePending{false};
    std::atomic<bool> m_skipCountdown{false};
    std::atomic<bool> m_snapshotRequested{false};
    std::mutex m_inFlightCaptureMutex;
    std::thread m_recordThread;
    std::mutex m_stopThreadMutex;
    tools3000::core::ReapableThreadSlot m_stopThread;
    std::string m_lastAsyncCompletedPath;
    RecordOptions m_options;
    RecordStats m_stats;
    RecordStateCallback m_stateCallback;
    std::string m_outputPath;
    std::string m_workingOutputPath;

    // FFmpeg 上下文（使用 void* 避免头文件污染）
    void* m_fmtCtx = nullptr;      // AVFormatContext*
    void* m_codecCtx = nullptr;    // AVCodecContext*
    void* m_stream = nullptr;      // AVStream*
    void* m_frame = nullptr;       // AVFrame*
    void* m_swsCtx = nullptr;      // SwsContext*
    void* m_packet = nullptr;      // AVPacket*
    void* m_audioCodecCtx = nullptr; // AVCodecContext*
    void* m_audioStream = nullptr;   // AVStream*
    void* m_audioFrame = nullptr;    // AVFrame*
    void* m_audioSwrCtx = nullptr;   // SwrContext*
    void* m_audioPacket = nullptr;   // AVPacket*
    std::unique_ptr<RecordEncodeWorkerClient> m_remoteEncoder;
    bool m_headerWritten = false;
    bool m_enqueuedFirstVideoFrame = false;
    bool m_hasEncodedVideoFrame = false;
    bool m_audioEncodingFailed = false;
    int64_t m_frameIndex = 0;
    int64_t m_audioFrameIndex = 0;
    std::uint64_t m_accountedDroppedAudioFrames = 0;
    FrameTimings m_lastFrameTimings;
    AsyncVideoEncodeQueue m_asyncEncodeQueue;
    int m_adaptiveFrameStep = 1;
    int m_overloadScore = 0;
    int m_recoveryScore = 0;
    std::vector<float> m_audioInput;

    std::unique_ptr<ICaptureBackend> m_captureBackend;
    CursorOverlay m_cursorOverlay;
    AudioCapture m_audioCapture;
    CapturePixelFormat m_scalerInputFormat = CapturePixelFormat::Bgr24;
    std::string m_activeCaptureBackendId;
    mutable std::mutex m_statsMutex;
    mutable std::mutex m_callbackMutex;
    std::mutex m_controlMutex;
    struct SnapshotTask {
        std::thread worker;
        std::shared_ptr<std::atomic<bool>> done;
    };
    std::mutex m_snapshotMutex;
    std::vector<SnapshotTask> m_snapshotTasks;
    std::unique_ptr<struct GifPaletteOptimizer> m_gifOptimizer;
    StudioTimelineRecorder m_studioRecorder;
    mutable std::mutex m_studioDataMutex;
    StudioTimelineData m_lastStudioTimeline;
    StudioRenderConfig m_lastStudioConfig{};
    WatermarkConfig m_directSessionWatermark{};
    std::vector<cv::Mat> m_livePreviewDeck;
    std::vector<float> m_liveAudioWaveformPeaks;
    size_t m_audioPeakDownsampleFactor = 1;
    size_t m_audioPeakSubCounter = 0;
    float m_audioPeakPendingMax = 0.0f;
    int64_t m_liveDeckStepFrames = 3;
    int64_t m_nextLiveDeckFrameIdx = 0;
    std::atomic<bool> m_lastSessionWasStudioMode{false};
    std::atomic<int> m_lastSessionBitrateMbps{8};
    std::atomic<HWND> m_activeTargetWindow{nullptr};
    std::chrono::steady_clock::time_point m_sessionEpoch{};
    std::chrono::steady_clock::time_point m_pauseStartedAt{};
    std::atomic<int64_t> m_pausedAccumulatedNs{0};
};

/// 对捕获的视频帧应用平滑圆角遮罩 (Alpha 镂空或平滑融合遮罩)
void applyVideoFrameCornerMask(uint8_t* data, int width, int height, int stride, CapturePixelFormat format, float cornerRadius);

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_SCREENRECORDER_H
