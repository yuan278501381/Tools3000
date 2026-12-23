#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrEngine — 双引擎高精度离线文字识别与二维码检测中枢
//
// 职责:
//   1. 统一调度 PP-OCRv4 (OpenCV DNN ONNX) 与增强版 Windows.Media.Ocr 双离线引擎
//   2. 输出带 UTF-32 字符级精确子包围盒 (charBoxes) 的有序识别结果
//   3. 集成深底浅字/低对比毛玻璃 CLAHE + 反相自适应增强与 OpenCV quirc 二维码识别
//   4. 提供递归 XY-Cut 分栏阅读序聚类与段落智能合并能力
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRENGINE_H
#define TOOLS3000_OCR_OCRENGINE_H

#include "ocr/OcrParagraphMergePolicy.h"

#include "core/translate/VlmVisionOcr.h"

#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <mutex>
#include <opencv2/core.hpp>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::ocr {

struct OcrResult {
    std::string text;
    float confidence = 0.0f;
    cv::Rect box;
    /// 与 text 解码出的 UTF-32 Unicode 码点序列 1:1 对应的原图物理像素子包围盒
    std::vector<cv::Rect> charBoxes;
    /// 所属版面分栏/局部 UI 区块 ID（同区域内流式阅读，跨区域隔离防串行）
    int layoutRegionId = 0;
    /// 严格水平对齐的逻辑行 ID（同区域且基线严格对齐时共享同一 ID，用于整行悬停高亮）
    int alignedRowId = -1;
};

struct OcrQrResult {
    std::string text;
    cv::Rect boundingBox;
    std::array<cv::Point2f, 4> corners{};
    /// 条码/二维码制式标识（如 "QR_CODE"、"EAN_13"、"EAN_8"、"UPC_A"、"UPC_E"）
    std::string format = "QR_CODE";
};

struct OcrEngineSource {
    /// 规范引擎标识："windows_ocr" | "ppocr_v6_small" | "ppocr_v6_medium" | "ppocr_v4_mobile" | "ppocr_v4_server" |
    /// "script_korean" | "script_cyrillic" | "script_arabic" | "script_thai" | "script_japan" | "script_latin"
    std::string id;
    /// 推理后端："winml_dml_gpu" | "winml_cpu" | "opencv_dnn_cpu" | "system" | ""
    std::string backend;
    /// 高精度精修或自动扩展复核覆盖的行数（非精修源为 0）
    uint32_t refinedCount = 0;
    /// 是否为辅助精修/扩展语种/补充降级源
    bool isAuxiliary = false;
};

struct OcrPageExtraction {
    std::vector<OcrResult> lines;
    std::vector<OcrQrResult> qrCodes;
    std::string activeEngine; // "custom_vlm" | "ppocr_v4" | "windows"（向后兼容契约）
    std::vector<OcrEngineSource> engineSources; // 精确引擎来源谱系（支持单源/双阶精修/扩展包/自定义 VLM）
    long long elapsedMs = 0;
    bool usedCustomVlm = false;      ///< 本次是否实际由自定义多模态 VLM 产出识别结果
    bool customVlmAttempted = false; ///< 本次是否尝试了自定义多模态 VLM 通道
    bool customVlmHasBboxes = false; ///< 自定义多模态 VLM 是否返回了有效区域坐标
    std::string fallbackReason;      ///< 自定义多模态 VLM 失败并回退本地 OCR 时的明确原因
};

struct OcrWordToken {
    std::wstring text;
    float x = 0.0f;
    float y = 0.0f;
    float w = 0.0f;
    float h = 0.0f;
    /// 来自 WinRT Windows.Media.Ocr OcrLine 的全局唯一行号（-1 表示无原生行信息）
    int nativeLineId = -1;
    /// 所属原生 OcrLine 在预处理图像坐标系下的纵向包络 [top, bottom]
    float nativeLineTop = 0.0f;
    float nativeLineBottom = 0.0f;
    float cy() const noexcept { return y + h * 0.5f; }
    float right() const noexcept { return x + w; }
    float bottom() const noexcept { return y + h; }
};

struct WindowsOcrScalePlan {
    int borderPad = 0;
    int targetWidth = 0;
    int targetHeight = 0;
    float scaleFactor = 1.0f;
    bool applyUnsharpMask = false;
    double unsharpSigma = 0.85;
    double unsharpAmount = 0.24;
};

class OcrEngine {
public:
    static OcrEngine& instance();

    /// 根据原图物理分辨率与 Windows.Media.Ocr 引擎最大边上限规划预处理尺寸与锐化方案
    static WindowsOcrScalePlan planWindowsOcrScaling(int srcWidth, int srcHeight, int engineMaxDim) noexcept;

    /// 初始化引擎 (探测可用的 Windows OCR 语言包与本地 PP-OCRv4 模型包)。
    bool initialize();

    /// 关闭引擎并释放缓存资源
    void shutdown();

    /// 系统是否存在可用的离线 OCR 引擎 (Windows 语言包或已安装 PP-OCRv4 模型包)。
    bool isAvailable() const;

    /// Windows.Media.Ocr 语言包是否就绪（首次查询时按需惰性探测，避免开机空载拉起 WinRT MTA 与 OCR 运行时）
    bool isWindowsOcrAvailable() const noexcept;

    /// Windows.Media.Ocr 是否已安装简体/通用中文识别语言包（zh-Hans / zh-CN / zh-SG）
    bool hasWindowsOcrChineseLanguagePack() const noexcept;

    /// 提取文字 (逐行结果 + 行包围盒 + 字符级精确 charBoxes；支持单次识字语种路由覆写)。
    std::vector<OcrResult> extractText(const cv::Mat& image, const std::string& scriptModeOverride = {});

    /// 完整提取页面实景信息 (逐行文字 + charBoxes + 图中二维码 + 实际生效引擎标识；支持单次识字语种路由覆写)。
    OcrPageExtraction extractPage(const cv::Mat& image, const std::string& scriptModeOverride = {});

    /// 毫秒级顺手检测并解码图像中的全部二维码 (基于 OpenCV 内置 QRCodeDetector / quirc)。
    static std::vector<OcrQrResult> detectQrCodes(const cv::Mat& image);

    /// 支持中途协作式取消的二维码/条码多层级联检测（L1/L2/L3 各阶段入口检查 shouldCancel）
    static std::vector<OcrQrResult> detectQrCodes(
        const cv::Mat& image,
        const std::function<bool()>& shouldCancel);

    /// 提取文字并按行拼接为单个字符串。
    std::string recognizeToText(const cv::Mat& image);

    /// 从磁盘图片文件识别文字 (UTF-8 路径)。失败返回空串。
    std::string recognizeImageFile(const std::string& utf8Path);

    /// 从磁盘图片文件完整提取页面文字、二维码及精确引擎来源谱系
    OcrPageExtraction recognizeImageFilePage(const std::string& utf8Path);

    /// 查询最近一次 extractText / extractPage / recognizeImageFile 识别的精确引擎来源与耗时快照（线程安全）
    std::vector<OcrEngineSource> lastEngineSources(long long* outElapsedMs = nullptr) const;

    /// 将多批/多分片 OCR 来源去重合并至目标集合（保留主序、累加精修计数、补全后端）
    static void mergeEngineSources(
        std::vector<OcrEngineSource>& target,
        const std::vector<OcrEngineSource>& incoming);

    /// 将 OCR 引擎来源谱系按 1 / 2 / N+ 规则格式化为低噪微署名短标与完整悬停明细
    static void formatEngineProvenance(
        const std::vector<OcrEngineSource>& sources,
        long long elapsedMs,
        bool isChineseUi,
        std::wstring& outShortLabel,
        std::wstring& outDetailTooltip);

    /// 判定图像是否属于深色模式 UI / 黑底浅字截图特征
    static bool isDarkBackgroundImage(const cv::Mat& image) noexcept;

    /// 针对黑底白字代码、暗色毛玻璃或低对比度截图执行 CLAHE 局部增强与智能反相预处理
    static cv::Mat enhanceImageForRecognition(const cv::Mat& image, bool* outInverted = nullptr);

    /// UTF-8 码点拆分与比例字符级子包围盒计算 (SSOT)
    static std::vector<std::string> splitUtf8Codepoints(std::string_view utf8);
    static size_t countUtf8Codepoints(std::string_view utf8) noexcept;
    static std::string sliceUtf8Codepoints(std::string_view utf8, size_t startIndex, size_t endExclusive);
    static std::vector<cv::Rect> buildProportionalCharBoxes(std::string_view utf8, const cv::Rect& bounds);

    /// 评估 Windows OCR 原始词块集合质量（对孤立纯标点碎片占比过高施加扣分，防暗底反相噪点反胜清晰原图）
    static size_t scoreRecognizedTokensQuality(const std::vector<OcrWordToken>& tokens) noexcept;

    /// 基于递归 XY-Cut (垂直空白投影分栏 + 水平跨栏切分) 将原始词块聚类为有序行结果，栏内大间距使用 \t 拼接，并同步生成字符级 charBoxes
    static std::vector<OcrResult> assembleLinesWithXYCut(
        std::vector<OcrWordToken> tokens,
        float scaleFactor = 1.0f,
        int borderPad = 0,
        int maxImageWidth = 0,
        int maxImageHeight = 0,
        const cv::Mat& sourceImage = {});

    /// 对已识别细粒度文本块（含精确 charBoxes）执行 UI 分栏感知切分与严苛水平基线对齐行聚类（双引擎共享 SSOT）
    static std::vector<OcrResult> assembleRecognizedBlocksWithLayout(
        std::vector<OcrResult> rawBlocks,
        const cv::Mat& sourceImage = {});

    /// 将含制表符的同行结果无损拆解为保留 layoutRegionId / alignedRowId 的紧凑原子块（供原图实景选字消除空白幽灵框）
    static std::vector<OcrResult> splitIntoAtomicBlocks(const std::vector<OcrResult>& lines);

    /// 对已识别文本块集合执行 XY-Cut 分栏阅读序重排与同行拼接（供贴图选词复制与全选复制复用）
    static std::string orderTextBlocksWithXYCut(
        const std::vector<OcrResult>& blocks,
        const char* lineEnding = "\r\n");

    /// 判定累计文本与下一行是否属于「未闭合 JSON 字符串软折行续行」，
    /// 若是则应无缝直连（禁止插入换行符破坏 RFC 8259 字符串语法，且防漏引号跨键误粘与跨分栏误粘）
    static bool shouldSeamlessJoinSoftWrappedJsonLine(
        std::string_view accumulatedText,
        std::string_view nextLineText,
        const cv::Rect* prevBox = nullptr,
        const cv::Rect* nextBox = nullptr) noexcept;

    /// 清空近期 OCR 识别结果内存缓存（切换引擎或更新自定义 VLM 配置后调用）
    void clearCache();

    /// 加载 OCR 自定义 OpenAI 兼容多模态识图配置（自动 DPAPI 解密并在启用复用时自动补全 AI 翻译凭据）
    static tools3000::core::translate::CustomVlmConfig loadCustomVlmConfig(bool resolveSharedCreds = true);

    /// 持久化保存 OCR 自定义多模态识图配置（API Key 经 DPAPI 加密存 /ocr/customVlmApiKeyEnc，绝不明文落盘）
    static bool saveCustomVlmConfig(const tools3000::core::translate::CustomVlmConfig& cfg,
                                    bool updateApiKey,
                                    bool clearApiKey = false);

    /// 校验自定义多模态配置是否具备发起真实识别请求所需的必要字段
    static bool isCustomVlmConfigReady(const tools3000::core::translate::CustomVlmConfig& cfg,
                                       std::string* outReasonCode = nullptr);

    /// 使用自定义多模态配置对 cv::Mat 发起结构化带坐标识别（自动编码 PNG + 0..1000 归一化坐标还原）
    static tools3000::core::translate::VlmStructuredOcrResult recognizeWithCustomVlm(
        const cv::Mat& image,
        const tools3000::core::translate::CustomVlmConfig& cfg,
        const std::atomic<bool>* cancelFlag = nullptr);

    /// 将自定义多模态结构化识别结果转换为标准 OcrResult 列表（含精确原图 box 与 charBoxes；无坐标纯文本自动优雅布局降级）
    static std::vector<OcrResult> buildOcrResultsFromVlmRegions(
        const tools3000::core::translate::VlmStructuredOcrResult& vlmRes,
        int imageWidth,
        int imageHeight);

    /// 单元测试专用：注入可替换的自定义多模态调用器（传空恢复真实网络通道）
    using CustomVlmInvoker = std::function<tools3000::core::translate::VlmStructuredOcrResult(
        const cv::Mat& image,
        const tools3000::core::translate::CustomVlmConfig& cfg)>;
    void setCustomVlmInvokerForTesting(CustomVlmInvoker invoker);

    /// OCR 文本换行处理策略单一事实源配置键与合法值（默认 "preserve" 100% 向下兼容）
    static constexpr const char* kLineBreakModeConfigKey = "/ocr/lineBreakMode";
    static constexpr const char* kLineBreakModePreserve = "preserve";
    static constexpr const char* kLineBreakModeSmartMerge = "smart_merge";
    static constexpr const char* kLineBreakModeSingleLine = "single_line";

    /// 校验换行模式标识是否为受支持的精确枚举值（"preserve" | "smart_merge" | "single_line"）
    static bool isValidLineBreakMode(std::string_view raw) noexcept;

    /// 将任意输入规范化为合法的 OCR 换行模式标识（未知/空值安全回退 "preserve"）
    static std::string normalizeLineBreakMode(std::string_view raw);

    /// 从配置中枢读取当前生效的 OCR 换行处理模式（单一事实源，自动规范化）
    static std::string loadConfiguredLineBreakMode();

    /// 智能合并段落内因版面宽度产生的硬换行，保留真实段落/列表/标题/缩进/表格换行
    /// 可选映射按输入物理行记录非空显示段落序号，空行对应 -1
    static std::wstring smartMergeParagraphs(const std::wstring& rawMultiLineText,
                                             std::vector<int>* lineToParagraph = nullptr);
    static std::string smartMergeParagraphsUtf8(const std::string& rawMultiLineUtf8);

    /// 按指定换行处理模式格式化 OCR 多行文本（preserve 原样保留 / smart_merge 智能合并段落 / single_line 全部折叠为单行）
    static std::wstring formatTextForLineBreakMode(const std::wstring& rawMultiLineText,
                                                   std::string_view mode,
                                                   std::vector<int>* lineToParagraph = nullptr);
    static std::string formatTextForLineBreakModeUtf8(const std::string& rawMultiLineUtf8, std::string_view mode);

private:
    OcrEngine() = default;
    ~OcrEngine() = default;
    OcrEngine(const OcrEngine&) = delete;
    OcrEngine& operator=(const OcrEngine&) = delete;

    bool ensureWindowsOcrProbed() const noexcept;
    std::vector<OcrResult> extractWithWindowsOcr(const cv::Mat& image);
    void recordLastProvenance(const std::vector<OcrEngineSource>& sources, long long elapsedMs);
    tools3000::core::translate::VlmStructuredOcrResult invokeCustomVlm(
        const cv::Mat& image,
        const tools3000::core::translate::CustomVlmConfig& cfg) const;

    mutable std::mutex m_probeMutex;
    mutable std::atomic<int> m_windowsOcrState{0}; // 0=未探测, 1=不可用, 2=可用
    mutable std::atomic<int> m_windowsOcrZhState{0}; // 0=未探测, 1=无中文包, 2=含中文包
    mutable std::mutex m_lastProvenanceMutex;
    std::vector<OcrEngineSource> m_lastProvenanceSources;
    long long m_lastProvenanceElapsedMs = 0;
    mutable std::mutex m_customVlmInvokerMutex;
    CustomVlmInvoker m_customVlmInvokerForTesting;
};

} // namespace tools3000::ocr

#endif // TOOLS3000_OCR_OCRENGINE_H
