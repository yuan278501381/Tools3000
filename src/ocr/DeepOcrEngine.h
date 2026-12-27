#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DeepOcrEngine — 基于 OpenCV 4.12 cv::dnn::Net 的 PP-OCRv4 标准 ONNX 离线推理引擎
//
// 核心能力:
//   1. 零外部推理框架 DLL 膨胀，100% 复用项目已链接的 opencv_dnn 模块
//   2. 自动探测 <DataDir>/models/ocr/ 与 <ExeDir>/models/ocr/ 下的 PP-OCRv4 模型包
//   3. 完整实现 DBNet 检测后处理 (阈值分割、多边形打分、Unclip 法向外扩、透视变换倾斜矫正)
//   4. 实现 180° 方向分类器与 SVTR/CRNN CTC Greedy 解码 + 单字符级时间步精确 X 坐标切分
//   5. 内置安全 WinHTTP HTTPS 多镜像流式下载器 (实时进度、ONNX 头部/体积校验、原子替换、随时取消)
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_DEEPOCRENGINE_H
#define TOOLS3000_OCR_DEEPOCRENGINE_H

#include "ocr/OcrEngine.h"
#include "core/network/ResilientModelDownloader.h"
#include "core/utils/ReapableThreadSlot.h"

#include <array>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <memory>
#include <mutex>
#include <nlohmann/json.hpp>
#include <opencv2/core.hpp>
#include <opencv2/dnn.hpp>
#include <string>
#include <thread>
#include <vector>

namespace tools3000::ocr {

namespace DeepOcrConstants {
    // 新一代 PP-OCRv6 Small 主引擎 + PP-OCRv6 Medium Rec 混搭高精度档（原生 50 语种，全内嵌字典，零外部 txt）
    inline constexpr const wchar_t* kV6DetModelFileName = L"PP-OCRv6_det_small.onnx";
    inline constexpr const wchar_t* kV6RecModelFileName = L"PP-OCRv6_rec_small.onnx";
    inline constexpr const wchar_t* kV6RecMediumModelFileName = L"PP-OCRv6_rec_medium.onnx";

    // 旧代 PP-OCRv4 兼容文件名（保留向后兼容老用户本地缓存与离线单测，升级至 v6 后自动清理）
    inline constexpr const wchar_t* kDetModelFileName = L"ch_PP-OCRv4_det.onnx";
    inline constexpr const wchar_t* kClsModelFileName = L"ch_ppocr_mobile_v2.0_cls.onnx";
    inline constexpr const wchar_t* kRecModelFileName = L"ch_PP-OCRv4_rec.onnx";
    inline constexpr const wchar_t* kRecServerModelFileName = L"ch_PP-OCRv4_rec_server.onnx";
    inline constexpr const wchar_t* kKeysDictFileName = L"ppocr_keys_v1.txt";

    // 多语种按需扩展识别模型包（复用同一套 det + cls，内置 character 字典 0 外部文件）
    // v6 活跃 4 大按需包：korean / cyrillic / arabic / thai；japan / latin 仅作旧 v4 兼容保留
    inline constexpr const wchar_t* kScriptJapanRecFileName    = L"japan_PP-OCRv4_rec_mobile.onnx";
    inline constexpr const wchar_t* kScriptKoreanRecFileName   = L"korean_PP-OCRv5_rec_mobile.onnx";
    inline constexpr const wchar_t* kScriptCyrillicRecFileName = L"cyrillic_PP-OCRv5_rec_mobile.onnx";
    inline constexpr const wchar_t* kScriptLatinRecFileName    = L"latin_PP-OCRv5_rec_mobile.onnx";
    inline constexpr const wchar_t* kScriptArabicRecFileName   = L"arabic_PP-OCRv5_rec_mobile.onnx";
    inline constexpr const wchar_t* kScriptThaiRecFileName     = L"th_PP-OCRv5_rec_mobile.onnx";

    inline constexpr uint64_t kEstimatedScriptJapanBytes    = 9753344ULL;  // ~9.30 MiB (v4 legacy)
    inline constexpr uint64_t kEstimatedScriptKoreanBytes   = 13484032ULL; // ~12.86 MiB
    inline constexpr uint64_t kEstimatedScriptCyrillicBytes = 8074035ULL;  // ~7.70 MiB
    inline constexpr uint64_t kEstimatedScriptLatinBytes    = 7906263ULL;  // ~7.54 MiB (v4 legacy)
    inline constexpr uint64_t kEstimatedScriptArabicBytes   = 8021606ULL;  // ~7.65 MiB
    inline constexpr uint64_t kEstimatedScriptThaiBytes     = 7916748ULL;  // ~7.55 MiB

    inline constexpr int kDetMaxSideLen = 1280;
    inline constexpr int kDetStrideAlign = 32;
    inline constexpr int kDetBucketAlign = 64;
    inline constexpr float kDetBinaryThresh = 0.28f;
    inline constexpr float kDetBoxScoreThresh = 0.50f;
    inline constexpr float kDetUnclipRatio = 1.65f;
    inline constexpr float kDetMinBoxSidePx = 3.0f;
    inline constexpr int kDetMaxCandidates = 1000;

    inline constexpr int kClsImgHeight = 48;
    inline constexpr int kClsImgWidth = 192;
    inline constexpr float kClsRotate180Thresh = 0.90f;

    inline constexpr int kRecImgHeight = 48;
    inline constexpr int kRecTinyBucketWidth = 160;
    inline constexpr int kRecShortBucketWidth = 320;
    inline constexpr int kRecMediumBucketWidth = 640;
    inline constexpr int kRecLongBucketWidth = 960;
    inline constexpr int kRecFixedStripWidth = 960;
    inline constexpr int kRecMaxBatchSize = 16;
    inline constexpr int kRecMinWidth = 32;
    inline constexpr int kRecMaxWidth = 3200;
    inline constexpr float kRecMinLineConfidence = 0.42f;

    // 双阶混合精度级联（极速 Mobile 主力 + 按需单一甜点 Server 会话疑难行精准复核）阈值与闲置内存回收常量
    inline constexpr float kServerRefineAvgConfThresh = 0.85f;
    inline constexpr float kServerRefineMinCharConfThresh = 0.68f;
    // 通用信噪比门控（非样本特化）：当整行均值已达高清置信区间 (>= 0.94) 且无极低字符 (< 0.45) 时，
    // 属于常规清晰文本行，避免单个轻微波动标点拉起整行重型精修并打扰正常极速体验。
    inline constexpr float kServerRefineHighAvgSkipLowCharThresh = 0.94f;
    inline constexpr float kServerRefineExtremeMinCharConfThresh = 0.45f;
    inline constexpr float kServerRefineShortLineConfThresh = 0.88f;
    inline constexpr size_t kServerRefineMaxPiecesPerImage = 12;
    inline constexpr size_t kServerRefineMaxPiecesCpuFallback = 6;
    inline constexpr int kServerRefineGpuBatchSize = 2;
    inline constexpr int kServerRefineGpuBucketWidth = 640;
    inline constexpr int kIdleUnloadTimeoutSeconds = 120;

    inline constexpr float kAxisAlignedMaxSkewPx = 1.8f;
    inline constexpr size_t kWatermarkFilterMinOrthoQuads = 4;
    inline constexpr float kWatermarkMinTiltDeg = 14.0f;
    inline constexpr float kWatermarkMaxTiltDeg = 68.0f;
    inline constexpr int kWatermarkFaintMaxContrast = 48;
    inline constexpr int kWarmupInitialDelayMs = 900;

    inline constexpr size_t kMinDetModelBytes = 512 * 1024;      // >= 512 KiB
    inline constexpr size_t kMinClsModelBytes = 64 * 1024;       // >= 64 KiB
    inline constexpr size_t kMinRecModelBytes = 1024 * 1024;     // >= 1 MiB
    inline constexpr size_t kMinRecServerModelBytes = 20ULL * 1024ULL * 1024ULL; // >= 20 MiB
    inline constexpr size_t kMinDictKeyLines  = 1000;
    inline constexpr uint64_t kEstimatedBundleBytes = 31750000ULL;       // ~30.3 MiB (PP-OCRv6 Small + cls)
    inline constexpr uint64_t kEstimatedServerAddOnBytes = 76630000ULL;  // ~73.1 MiB (PP-OCRv6 Medium Rec)
    inline constexpr uint64_t kMaxServerModelBytes = 120ULL * 1024ULL * 1024ULL; // 允许兼容 86MB v4 server 与 73MB v6 medium
} // namespace DeepOcrConstants

struct DeepOcrScriptPackStatus {
    std::string id;            // "korean" | "cyrillic" | "arabic" | "thai"
    bool installed = false;
    bool downloading = false;
    uint64_t fileBytes = 0;
    uint64_t estimatedBytes = 0;
};

struct DeepOcrModelStatus {
    bool installed = false;
    bool serverInstalled = false;
    bool downloading = false;
    bool downloadingServer = false;
    std::string downloadingScriptPack; // "" | "korean" | "cyrillic" | "arabic" | "thai" | "all"
    int progressPercent = 0;
    uint64_t downloadedBytes = 0;
    uint64_t totalBytes = DeepOcrConstants::kEstimatedBundleBytes;
    uint64_t serverTotalBytes = DeepOcrConstants::kEstimatedServerAddOnBytes;
    double speedBytesPerSec = 0.0;
    std::string activeMirrorHost;
    int mirrorIndex = 0;
    int mirrorTotal = 0;
    std::string phase; // "probing" | "downloading" | "switching" | "verifying" | ""
    std::string engineGeneration;           // "v6" | "v4" | ""
    bool upgradeAvailable = false;          // true when legacy v4 is installed but v6 is not yet installed
    std::string modelTier = "mobile";       // "mobile" | "server" (configured preference)
    std::string activeModelTier = "mobile"; // "mobile" | "server" (actually effective tier)
    std::string scriptMode = "auto";        // "auto" | "cjk" | "korean" | "cyrillic" | "arabic" | "thai" (+ legacy "japan"|"latin")
    std::vector<DeepOcrScriptPackStatus> scriptPacks;
    std::string state; // "installed" | "downloading" | "not_installed" | "error"
    std::string currentFile;
    std::string modelDir;
    std::string error;
};

struct DeepOcrRunStats {
    long long totalMs = 0;
    long long loadMs = 0;
    long long detMs = 0;
    long long packMs = 0;
    long long recMs = 0;
    long long refineMs = 0;
    size_t detectedQuads = 0;
    size_t stripCount = 0;
    size_t serverRefineCandidateCount = 0;
    size_t serverRefinedCount = 0;
    size_t activeSessions = 0;
    bool autoScriptSwitched = false;
    std::string bucketProfile;
    std::string detectedScript = "cjk"; // "cjk" | "japan" | "korean" | "cyrillic" | "latin" | "arabic" | "thai"
    std::string engineGeneration;       // "v6" | "v4" | ""
    std::string activeTier;             // "mobile" | "server" | ""
    std::string activeBackend;          // "winml_dml_gpu" | "winml_cpu" | "opencv_dnn_cpu" | "none"
};

/// 仅在进入长耗时/深度识别链路时触发的阶段回调类型；常规热态毫秒级快路径保持静默零打扰
enum class OcrRecognitionStage : uint32_t {
    Heartbeat                = 0u, // 内部续期心跳帧（不弹出 UI 提示，仅用于慢编着色器/长推理期间保活续期）
    LowConfidenceRefining    = 1u, // 疑难低置信度行触发高精度模型精修
    AutoScriptSwitching      = 2u, // 自动检测到韩/俄/阿/泰语切换扩展模型复核
    DeepModelLoading         = 3u, // 离线深度识别引擎/Worker 首次冷启动加载模型
    DeepCpuInference         = 4u, // 进入 CPU 兼容深度识别模式 (Win10/Server OpenCV DNN 或 WinML CPU)
    DeepMultiLineRecognizing = 5u, // 高精度档位或复杂多行截图进入深度模型识别
};

using OcrStageCallback = std::function<void(OcrRecognitionStage stage, uint32_t count, const std::string& detail)>;

/// 将 OCR 实时阶段事件格式化为用户友好的中/英文提示与顶栏短徽章（全仓 UI 单一事实源）
void formatOcrStageFeedback(
    OcrRecognitionStage stage,
    uint32_t count,
    const std::string& detail,
    bool isZh,
    std::wstring& outMessage,
    std::wstring& outBadge);

struct DbDetectedQuad {
    std::array<cv::Point2f, 4> corners{}; // [TL, TR, BR, BL]
    float score = 0.0f;
};

struct CtcDecodedChar {
    std::string utf8Char;
    float confidence = 0.0f;
    int startStep = 0;
    int peakStep = 0;
    int endStep = 0;
    float normLeft = 0.0f;
    float normRight = 1.0f;
};

struct CtcDecodeOutput {
    std::string text;
    float confidence = 0.0f;
    std::vector<CtcDecodedChar> chars;
};

struct DetProbMapDiagnostics {
    bool isEmpty = true;
    bool hasNonFinite = false;
    float minVal = 0.0f;
    float maxVal = 0.0f;
    float meanVal = 0.0f;
    size_t totalPixels = 0;
    size_t aboveBinaryThreshPixels = 0;

    [[nodiscard]] constexpr float dynamicRange() const noexcept {
        return maxVal - minVal;
    }
};

class DeepOcrEngine {
public:
    static DeepOcrEngine& instance();

    /// 检查本地是否已完整安装 PP-OCR 基础模型包（优先 PP-OCRv6，向后兼容旧版 PP-OCRv4）
    bool isModelInstalled() const;

    /// 返回当前生效本地模型的引擎代数 ("v6" | "v4" | "")
    std::string installedEngineGeneration() const;

    /// 检查本地是否已安装高精度增强识别模型（v6 为 PP-OCRv6_rec_medium，v4 为 ch_PP-OCRv4_rec_server）
    bool isServerModelInstalled() const;

    /// 读取当前配置的模型精度档位偏好 ("mobile" | "server")
    std::string configuredModelTier() const;

    /// 计算当前实际生效的模型精度档位（未装 server 增强模型时自动优雅回退 "mobile"）
    std::string effectiveModelTier() const;

    /// 返回当前生效的模型目录（若未安装则返回默认目标安装目录 <DataDir>/models/ocr）
    std::filesystem::path resolveModelDirectory(bool* outInstalled = nullptr) const;

    /// 获取默认下载安装目标目录 (<DataDir>/models/ocr)
    std::filesystem::path defaultInstallDirectory() const;

    /// 供离线单元测试注入临时模型目录（传空恢复默认探测）
    void setCustomModelDirectoryForTest(const std::filesystem::path& customDir);

    /// 供独立短命 Worker 进程或测试在纯内存中覆盖模型档位（零触碰磁盘 config.json）
    void setModelTierOverrideForWorker(const std::string& tier);

    /// 读取当前配置的识别语种路由模式 ("auto" | "cjk" | "japan" | "korean" | "cyrillic" | "latin")
    std::string configuredScriptMode() const;

    /// 供独立短命 Worker 进程或贴图临时覆写识别语种模式（传空恢复读取配置）
    void setScriptModeOverrideForWorker(const std::string& scriptMode);

    /// 读取当前配置的离线 OCR 计算后端偏好 ("auto" | "gpu" | "cpu")
    std::string configuredComputeBackend() const;

    /// 供独立短命 Worker 进程在纯内存中覆写计算后端偏好（传空恢复读取配置）
    void setComputeBackendOverrideForWorker(const std::string& backend);

    /// 检查某个多语种扩展识别包是否已在本地就绪
    bool isScriptPackInstalled(const std::string& packId) const;

    /// 获取已安装的多语种扩展识别包紧凑指纹（用于 OCR 缓存键防陈旧命中）
    std::string installedScriptPacksSignature() const;

    /// 启动单个或全部多语种扩展识别包后台下载（packId: "japan" | "korean" | "cyrillic" | "latin" | "all"）
    bool startScriptPackDownload(const std::string& packId);

    /// 安全删除指定多语种扩展识别包释放磁盘空间
    bool deleteScriptPack(const std::string& packId);

    /// 兼容 Win10/11 原生 WinML：opset<=12 的模型原位无损钳位至 IR 7（兼容 Win11 21H2 Build 22000+），更高 opset 钳位至 IR 8
    static bool clampOnnxIrVersionForWinMl(std::vector<uint8_t>& onnxBytes) noexcept;

    /// 使用 PP-OCRv4/v6 执行端到端离线高精度文字检测 + 方向矫正 + CTC 字符级识别（支持显式指定单次识字语种覆写）
    std::vector<OcrResult> extractText(const cv::Mat& image, const std::string& scriptModeOverride = {});

    /// 查询最近一次 extractText 是否因模型加载失败、运行时异常或 Worker 失败而异常中止（区别于“图像确实无文字”）
    bool lastExtractFailed() const noexcept { return m_lastExtractFailed.load(std::memory_order_acquire); }

    /// 供自动化测试强制跳过 WinML 直走 OpenCV DNN 回退管线（精准复现 Win10 / Server 2016-2022 无新版 WinML 环境）
    void setForceOpenCvDnnForTest(bool force) noexcept { m_forceOpenCvDnnForTest.store(force, std::memory_order_release); }
    bool isForceOpenCvDnnEnabled() const noexcept;

    /// 供自动化测试注入 WinML 自检探针失败（验证 GPU -> WinML CPU -> OpenCV DNN CPU 自动熔断降级闭环）
    enum class SelfTestFailInjectionForTest : int {
        None = 0,
        FailGpuOnly = 1,
        FailAllWinMl = 2
    };
    void setSelfTestFailInjectionForTest(SelfTestFailInjectionForTest mode) noexcept;

    /// 查询当前实际激活的深度推理后端 ("winml_dml_gpu" | "winml_cpu" | "opencv_dnn_cpu" | "none")
    std::string lastActiveBackendName() const;

    /// 提取 DBNet 概率图健康诊断快照（空/非有限/最小最大均值/前景像素统计，纯算法，可离线单测）
    static DetProbMapDiagnostics analyzeDetProbabilityMap(
        const cv::Mat& probMap,
        float binaryThresh = DeepOcrConstants::kDetBinaryThresh) noexcept;

    /// 构建含高对比度文字笔画特征的轻量合成 Canary 自检图（96x320，宽高均为 32 的倍数，与 CPU 动态 32 对齐完全一致）
    static cv::Mat buildSyntheticOcrCanaryImage();

    /// 检测输入图像是否显著包含高对比度文字笔画边缘特征（用于区分空白/渐变图与真文字图，实现运行时 Canary 复检零误杀）
    static bool hasStrongTextLikeEdgeContrast(const cv::Mat& bgr);

    /// 校验自检探针 DBNet 概率图是否有限、非恒定且存在有效文字响应峰值（纯算法，可离线单测）
    static bool validateDetProbeProbabilityMap(
        const cv::Mat& probMap,
        float* outMaxProb,
        std::string& outReason);

    /// 校验自检探针 CTC 识别输出是否成功解码出有效非空白字符（纯算法，可离线单测）
    static bool validateRecProbeDecodedOutput(
        const CtcDecodeOutput& decoded,
        std::string& outReason);

    /// 查询模型安装与后台下载实时状态
    DeepOcrModelStatus getModelStatus() const;

    /// 构建全量模型离线下载直链清单 JSON（SSOT 直接复用源码中真实生效镜像 URL，覆盖 mobile_base/server_enhance/4 大语种包）
    nlohmann::json buildOfflineDownloadManifestJson() const;

    /// 从本地 .onnx 文件、目录（递归 2 层）或 .zip 压缩包离线导入官方 OCR 模型（强校验完整性、词典与 IR 钳位并原子落盘热重载）
    bool importOfflineFiles(
        const std::vector<std::wstring>& sourcePaths,
        std::string& outSummary,
        std::string& outError,
        std::vector<std::string>* outImportedFiles = nullptr);

    /// 重新扫描模型目录、清理旧下载错误并释放缓存热刷新状态
    void rescanModels();

    /// 启动后台安全 HTTPS 模型包流式下载（tier: "mobile" 极速轻量版 | "server" 高精度增强版）
    bool startModelDownload(const std::string& tier = "mobile");

    /// 取消正在进行的后台模型下载
    void cancelModelDownload();

    /// 安全卸载并删除高精度 Server 识别增强模型以释放磁盘空间（保留基础轻量包完整可用）
    bool deleteServerModel();

    /// 释放内存中的 cv::dnn::Net 权重缓存（冷路径回收物理内存）
    void releaseLoadedModels();

    /// 阶段 1 闲置软修剪：绝不销毁已编译 DirectML Session（维持 0ms 热启），仅触发 DXGI Trim 归还 GPU 暂存显存并收缩物理工作集
    void trimIdleMemory();

    /// 后台空闲低优先级异步加载模型并预编译固定形状 DirectML 算子管线（消灭首次识字冷启动延迟）
    void warmupAsync(int delayMs = DeepOcrConstants::kWarmupInitialDelayMs);

    /// 当前模型与 GPU 固定桶管线是否已完成内存加载
    bool isWarmAndLoaded() const noexcept;

    /// 查询当前驻留的 WinML 推理会话总数（用于内存瘦身可观测性与防回退测试）
    size_t activeSessionCount() const noexcept;

    /// 查询最近一次端到端 OCR 识别的分阶段耗时与复核统计
    DeepOcrRunStats lastRunStats() const noexcept;
    /// 每次真实执行 DeepOCR 识别并写入 lastRunStats 时单调递增，用于调用方区分本次是否真实走了 DeepOCR
    uint64_t runSequence() const noexcept { return m_runSequence.load(std::memory_order_acquire); }

    /// 每次新编译 WinML/DirectML Session 时单调递增，供独立 Worker 触发首推编译后即时软修剪
    uint64_t sessionCompileEpoch() const noexcept {
        return m_sessionCompileEpoch.load(std::memory_order_acquire);
    }

    /// 注册/清除慢路径阶段回调（仅进入低置信度精修或扩展语种切换时回调，常规快识静默零打扰）
    void setStageCallback(OcrStageCallback cb);
    OcrStageCallback currentStageCallback() const;
    void notifyStage(OcrRecognitionStage stage, uint32_t count, const std::string& detail) const;
    void notifyHeartbeat(const std::string& detail) const;

    /// 独立 OCR Worker 进程安全模式：强制跳过 DirectML GPU，使用纯 CPU SIMD / OpenCV DNN 稳定推理
    void setForceCpuOnlyModeForWorker(bool forceCpu) noexcept;

    /// 查询当前是否处于纯 CPU 安全模式（含 Worker --safe-cpu=1、环境变量 TOOLS3000_OCR_FORCE_CPU=1 或 GPU 运行期故障自愈闩锁）
    bool isForceCpuOnlyMode() const noexcept;

    /// 查询是否因检测到 WinML DirectML 运行期异常而触发了 GPU 熔断降级
    bool isGpuRuntimeBlacklisted() const noexcept;

    /// 重置运行期 GPU 熔断黑名单（供设置页手动恢复 GPU 加速与安全模式冷却恢复）
    void resetGpuRuntimeBlacklist() noexcept;

    /// 供自动化测试复位纯 CPU / GPU 熔断状态
    void resetCpuSafeModeForTest() noexcept;

    /// 供自动化测试调整闲置自动卸载超时秒数（<=0 表示立即禁用自动定时，默认 60s）
    void setIdleUnloadTimeoutForTest(int seconds) noexcept;

    /// 停机并安全等待后台下载/预热线程退出
    void shutdown();

    // ── 纯算法核心原语（供生产推理与高覆盖率离线单元测试直接调用） ───────────

    /// 检测图像是否属于低反差/深灰底/摩尔纹屏摄或实拍照片（原生清晰桌面截图快速返回 false，零开销直通）
    static bool isLowContrastScreenPhoto(const cv::Mat& bgr);

    /// 面向 DBNet 检测分支的轻量 LAB 色度去彩纹 + 局部 CLAHE 自适应增强（原生清晰截图零改动直通）
    static cv::Mat enhanceLowContrastForDetection(const cv::Mat& bgr);

    /// 合同/发票/发货单红章压字穿透滤除：仅在浅色纸面上定位与黑色文字墨水产生真实交叉压覆的高饱和红色印章连通域，
    /// 将红章柔和中和至周边纸面底色同时 100% 保护黑字核心笔画与独立红色警示文字（零误伤）
    static cv::Mat suppressRedStampForOcr(const cv::Mat& bgr, bool* outSuppressed = nullptr);

    /// 检测存在明显手影/台灯光照不均的纸质单据/手写笔记本/白板实拍照片（原生数字截图与含大块暗前景场景直接返回 false）
    static bool isShadowedDocumentPhoto(const cv::Mat& bgr);

    /// 纸面/手写拍照光照归一化去阴影漂白：大核背景估计除法抹平手影暗角并凸显淡笔迹反差，数字截图原样透传
    static cv::Mat enhanceDocumentPhoto(const cv::Mat& bgr);

    /// 统一 OCR 检测前自适应视觉增强管线（红章穿透 + 手写纸面去阴影 / 拍屏摩尔纹抑制）
    static cv::Mat preprocessImageForDetection(const cv::Mat& bgr,
                                               bool* outApplyToRecognition = nullptr,
                                               bool* outIsScreenPhoto = nullptr);

    /// 屏摄/低对比度场景下暗色状态条/报错横幅共线断片桥接与边缘延伸（仅在 isLowContrastScreenPhoto 为真时启用，清晰截图零开销）
    static void rescueDarkBannerQuadsOnScreenPhoto(
        std::vector<DbDetectedQuad>& quads,
        const cv::Mat& bgr);

    /// 屏摄暗底浅字细条带极性提纯（提取抗偏色最大通道动态拉伸 + 轻锐化 + 反色为高清白底黑字，清晰截图与浅底行零改动）
    static bool normalizeDarkScreenPhotoStrip(
        cv::Mat& bgr48,
        int origCropH,
        cv::Vec3b& inOutBgColor);

    /// DBNet 概率图后处理：二值化、轮廓过滤、多边形均分校验、Unclip 外扩与四点正交排序
    static std::vector<DbDetectedQuad> postprocessDbMap(
        const cv::Mat& probMap,
        int origWidth,
        int origHeight,
        float ratioW,
        float ratioH,
        float binaryThresh = DeepOcrConstants::kDetBinaryThresh,
        float boxScoreThresh = DeepOcrConstants::kDetBoxScoreThresh,
        float unclipRatio = DeepOcrConstants::kDetUnclipRatio);

    /// 对四点倾斜文本框执行透视变换矫正拉平，并输出逆变换矩阵用于反算单字符原图坐标
    static cv::Mat warpPerspectiveQuad(
        const cv::Mat& image,
        const std::array<cv::Point2f, 4>& quad,
        cv::Mat* outInverseTransform = nullptr,
        bool* outRotatedVertical = nullptr);

    /// SVTR / CRNN CTC Greedy 解码 + 单字符级时间步精确水平区间切分
    static CtcDecodeOutput decodeCtcGreedy(
        const cv::Mat& timeByClassMat,
        const std::vector<std::string>& dictKeys,
        float validWidthRatio = 1.0f);

    /// 将裁剪图上的归一化字符区间经逆透视矩阵映射回原图物理像素包围盒
    static std::vector<cv::Rect> projectCharSpansToImage(
        const std::string& lineText,
        const std::vector<CtcDecodedChar>& decodedChars,
        int cropWidth,
        int cropHeight,
        bool rotated180,
        bool rotatedVertical,
        const cv::Mat& inversePerspective,
        const cv::Rect& fallbackLineBox,
        int maxImageWidth,
        int maxImageHeight);

    /// 合并同一水平基线上被 DBNet 切碎的极小标点/短值碎片（如 `:`、`"-"`），同时跳过像素级下拉箭头图标
    static void coalesceSameLineTinyFragments(
        std::vector<DbDetectedQuad>& quads,
        const cv::Mat& bgr);

    /// 对轴对齐水平文本框执行防碰撞墨水感知边界校准：挽救贴边标点（如尾随 `,` 与首部 `{`）并估算局部干净背景色
    static cv::Rect refineAxisAlignedLineBox(
        const cv::Mat& bgr,
        const cv::Rect& box,
        const std::vector<cv::Rect>& allBoxes,
        size_t selfIdx,
        cv::Vec3b* outBgColor = nullptr,
        bool* outUniformBg = nullptr);

    /// 像素级验证候选区域是否为 UI 下拉框 V/^ 形对称箭头图标（零误伤真实字母 v/V 与勾选符）
    static bool isUiDropdownChevronPatch(
        const cv::Mat& bgr,
        const cv::Rect& candidateRect,
        const cv::Rect* prevTextInkRect = nullptr);

    /// 从识别结果中剥离经像素几何验证的按钮尾部/独立 UI 下拉箭头图标，并严格保持 text 与 charBoxes 1:1 同步
    static void stripUiDropdownChevrons(
        const cv::Mat& bgr,
        std::vector<OcrResult>& blocks);

    /// 像素级漏识下划线还原：对洁净背景行中 ASCII 字母/数字间的空格校验底部独立下划线笔画，精准还原 `_` 且免疫超链接通长下划线
    static void rescueMissedUnderscores(
        const cv::Mat& bgr,
        OcrResult& item);

    /// 针对明确 JSON 键值语法行将结构位上的中文全角引号/冒号/逗号及失真括号规整为标准 ASCII（保留中文值内部标点及 charBoxes 1:1 对齐）
    static void normalizeStructuredJsonPunctuation(OcrResult& item);

    /// 校验 ONNX 模型二进制头部合法性 (Protobuf ModelProto 魔数与体积阈值)
    static bool isValidOnnxBuffer(const uint8_t* data, size_t byteSize, size_t minBytes = 256) noexcept;

    /// 校验完整 ONNX ModelProto 二进制无截断、无尾随垃圾，且包含合法 ir_version 与非空 graph 字段
    static bool isCompleteOnnxModelProto(const uint8_t* data, size_t byteSize, size_t minBytes = 256) noexcept;

    /// 从 PP-OCRv4 识别模型 (ch_PP-OCRv4_rec.onnx) 内嵌的 ModelProto.metadata_props ("character") 提取完整字典行
    static bool extractEmbeddedCharacterDictFromOnnx(
        const uint8_t* data,
        size_t byteSize,
        std::vector<std::string>& outKeys);

    /// 在内存中将 ONNX ModelProto 首个 Graph Input 张量形状固化为 [N, C, H, W]，消除 OpenCV DNN 对符号动态维度的 Reshape 折叠失配
    static bool patchOnnxGraphInputShape(
        const uint8_t* data,
        size_t byteSize,
        const std::array<int64_t, 4>& fixedDims,
        std::vector<uint8_t>& outPatchedBytes);

private:
    struct WinMlContext;

    DeepOcrEngine();
    ~DeepOcrEngine();
    DeepOcrEngine(const DeepOcrEngine&) = delete;
    DeepOcrEngine& operator=(const DeepOcrEngine&) = delete;

    bool ensureModelsLoadedLocked(const std::filesystem::path& modelDir);
    bool ensureOpenCvClsNetLoadedLocked();
    bool ensureOpenCvRecLongNetLoadedLocked();
    void resetLoadedModelStateLocked();
    static bool runWinMlBackendSelfTestProbe(
        WinMlContext& ctx,
        bool forGpu,
        const std::vector<std::string>& dictKeys,
        std::string& outReason,
        DetProbMapDiagnostics* outDetDiag = nullptr);
    void precompileFixedBucketsLocked();
    void touchActivityAndScheduleIdleUnload();
    void idleUnloadWorkerLoop(std::stop_token stopToken);
    void downloadWorkerLoop(std::stop_token stopToken,
                            std::filesystem::path targetDir,
                            bool includeServerRec,
                            std::string scriptPackTarget);

    mutable std::mutex m_inferMutex;
    std::atomic<bool> m_modelsLoadedAtomic{false};
    std::atomic<size_t> m_activeSessionCountAtomic{0};
    std::atomic<uint64_t> m_sessionCompileEpoch{0};
    bool m_modelsLoaded = false;
    bool m_bucketsPrecompiled = false;
    bool m_useWinMl = false;
    std::filesystem::path m_loadedModelDir;
    std::filesystem::path m_loadedClsModelPath;
    std::filesystem::path m_loadedRecModelPath;
    std::string m_loadedModelTier;
    std::string m_loadedEngineGen;
    std::string m_loadedComputeBackend;
    std::string m_loadedGpuProbeSignature;
    std::unique_ptr<WinMlContext> m_winMl;
    cv::dnn::Net m_detNet;
    cv::dnn::Net m_clsNet;
    cv::dnn::Net m_recNetShort;
    cv::dnn::Net m_recNetLong;
    std::vector<std::string> m_dictKeys;

    mutable std::mutex m_warmupMutex;
    tools3000::core::ReapableThreadSlot m_warmupThread;
    mutable std::mutex m_idleMutex;
    std::condition_variable m_idleCv;
    tools3000::core::ReapableThreadSlot m_idleUnloadThread;
    std::chrono::steady_clock::time_point m_lastActivityTime{};
    std::atomic<int> m_idleUnloadTimeoutSec{DeepOcrConstants::kIdleUnloadTimeoutSeconds};
    std::atomic<bool> m_shuttingDown{false};
    std::atomic<bool> m_forceCpuOnlyForWorker{false};
    std::atomic<bool> m_gpuRuntimeBlacklisted{false};
    std::atomic<bool> m_winMlRuntimeBlacklisted{false};
    std::atomic<bool> m_forceOpenCvDnnForTest{false};
    std::atomic<int> m_selfTestFailInjectionForTest{0};
    std::atomic<int> m_activeBackendKind{0}; // 0=none, 1=winml_dml_gpu, 2=winml_cpu, 3=opencv_dnn_cpu
    std::atomic<bool> m_lastExtractFailed{false};

    mutable std::mutex m_pathMutex;
    std::filesystem::path m_customTestModelDir;
    std::string m_workerModelTierOverride;
    std::string m_workerScriptModeOverride;
    std::string m_workerComputeBackendOverride;

    mutable std::mutex m_statsMutex;
    DeepOcrRunStats m_lastRunStats{};
    std::atomic<uint64_t> m_runSequence{0};
    mutable std::mutex m_stageCbMutex;
    OcrStageCallback m_stageCallback;

    mutable std::mutex m_downloadMutex;
    tools3000::core::ReapableThreadSlot m_downloadThread;
    std::shared_ptr<tools3000::core::net::DownloadCancelToken> m_downloadCancelToken;
    std::atomic<bool> m_downloading{false};
    std::atomic<bool> m_downloadingServer{false};
    std::atomic<bool> m_cancelRequested{false};
    std::atomic<int> m_progressPercent{0};
    std::atomic<uint64_t> m_downloadedBytes{0};
    std::atomic<uint64_t> m_totalBytes{DeepOcrConstants::kEstimatedBundleBytes};
    std::atomic<double> m_speedBytesPerSec{0.0};
    std::atomic<int> m_mirrorIndex{0};
    std::atomic<int> m_mirrorTotal{0};
    std::string m_downloadingScriptPack;
    std::string m_currentDownloadFile;
    std::string m_activeMirrorHost;
    std::string m_downloadPhase;
    std::string m_lastDownloadError;
};

} // namespace tools3000::ocr

#endif // TOOLS3000_OCR_DEEPOCRENGINE_H
