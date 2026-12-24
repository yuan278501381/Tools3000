#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FeedbackDiagnosticService.h — 方案 C 双轨应用内问题反馈与 10 维本地脱敏引擎
//
// 核心能力:
//   1. 10 维确定性本地隐私正则脱敏 (Windows 用户名路径 / JWT & Bearer / API Keys /
//      密码与密钥字段 / 邮箱 / 非回环 IPv4 / URL 凭据 / 手机号 / 身份证号 / Windows SID)；
//   2. 脱敏环境快照采集 (版本 / 架构 / 便携或安装模式 / Windows Build / 多屏 DPI /
//      已启插件 / 语言主题 / 进程工作集与私有内存) + 最近 200 行主/服务日志采集；
//   3. 零外部依赖生成标准 .zip 诊断包 (CRC32 + STORE，支持内嵌截图)；
//   4. 双轨提交协议:
//      - 轨 1 (已配置 relayEndpoint 且联网): 附带轻量 SHA-256 PoW 直传 Cloudflare Worker，回显追踪单号；
//      - 轨 2 (离线 / 未配置中继 / 超时降级): 一键预填 GitHub Issue URL + 本地导出脱敏 .zip + 复制 Markdown。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKDIAGNOSTICSERVICE_H
#define TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKDIAGNOSTICSERVICE_H

#include "core/utils/Export.h"

#include <nlohmann/json.hpp>
#include <cstdint>
#include <filesystem>
#include <string>
#include <utility>
#include <vector>

namespace tools3000::core {

struct RedactionReport {
    std::string redactedText;
    uint32_t totalReplacements = 0;
};

struct FeedbackScreenshotAttachment {
    std::string name;               ///< 原始文件名（如 "crash.png" 或 "repro.gif"，脱敏后写入诊断报告）
    std::string dataUri;            ///< "data:image/...;base64,..." 或 "data:video/...;base64,..."
    size_t byteSize = 0;            ///< 附件原始字节体积（可选）
    std::string kind;               ///< "image" | "clip"（留空时按 MIME 自动推断）
    double durationSec = 0.0;       ///< 短录屏时长（秒，可选）
};

struct FeedbackSubmissionInput {
    std::string feedbackType;       ///< "bug" | "feature" | "performance" | "other"
    std::string title;
    std::string description;
    std::string stepsToReproduce;
    std::string contact;
    bool includeLogs = true;
    std::string submitChannel = "github"; ///< "github"（默认）| "relay"（免登录一键直提）；未知值回退 "github"
    std::string screenshotPath;     ///< 可选本地图片路径（向后兼容旧单图字段）
    std::string screenshotDataUri;  ///< 可选剪贴板粘贴 PNG/JPEG Data URI（向后兼容旧单图字段）
    std::vector<FeedbackScreenshotAttachment> screenshots; ///< 多图附件列表（最多 5 张，优先级高于旧单图字段）
};

struct FeedbackBundlePreview {
    nlohmann::json environment;
    std::string redactedMainLog;
    std::string redactedServiceLog;
    std::string redactedWindowKitLog;
    std::string redactedLatestCrash;
    std::string redactedLastUncleanTail;
    std::string redactedWerCrashEvents;
    std::string markdownReport;
    std::string githubIssueUrl;
    uint32_t totalRedactions = 0;
    bool relayConfigured = false;
    std::string relayEndpoint;
    bool bundleRequired = true;
};

struct ClipboardImageAttachment {
    bool ok = false;
    bool tooLarge = false;
    std::string dataUri;
    std::string fileName;
    size_t byteSize = 0;
    std::string kind;               ///< "image" | "clip"
    std::string mimeType;           ///< e.g. "image/png", "image/gif", "video/mp4", "video/webm"
};

struct FeedbackSubmitOutcome {
    bool ok = false;
    std::string mode;               ///< "relay_submitted" | "github_direct" | "fallback_local"
    std::string requestedChannel = "github"; ///< 请求的提交通道: "github" | "relay"
    std::string relayFallbackReason;         ///< 仅当 requestedChannel == "relay" 失败降级时填充可读错误码
    bool bundleRequired = true;              ///< 是否落盘 .zip 诊断包并写入剪贴板
    std::string trackingId;
    int issueNumber = 0;
    std::string issueUrl;
    std::string exportedBundlePath;
    std::string exportedScreenshotPath;
    std::vector<std::string> exportedScreenshotPaths;
    bool copiedToClipboard = false;
    std::string markdownReport;
    std::string errorMessage;
    uint32_t totalRedactions = 0;
};

class TOOLS3000CORE_API FeedbackDiagnosticService {
public:
    static constexpr const char* kDefaultFeedbackRelayEndpoint = "https://api.tools3000.org/v1/feedback";
    static constexpr size_t kDefaultLogLines = 1000;
    static constexpr size_t kMaxScreenshotAttachmentBytes = 5u * 1024u * 1024u;
    static constexpr size_t kMaxClipAttachmentBytes = 5u * 1024u * 1024u;
    static constexpr size_t kMaxScreenshotAttachments = 5u;
    static constexpr size_t kMaxClipAttachments = 1u;
    static constexpr size_t kMaxMediaAttachments = kMaxScreenshotAttachments + kMaxClipAttachments;
    static constexpr size_t kMaxTotalScreenshotBytes = 8u * 1024u * 1024u;
    static constexpr size_t kMaxTotalMediaBytes = 8u * 1024u * 1024u;

    /// 从磁盘媒体文件列表安全读取并编码为附件（支持 .png/.jpg/.jpeg/.webp/.gif/.mp4/.webm，单文件 <= 5MB，最多 5 图 + 1 短录屏）
    static std::vector<FeedbackScreenshotAttachment> loadImageFilesAsAttachments(
        const std::vector<std::filesystem::path>& filePaths,
        size_t maxCount = kMaxMediaAttachments,
        size_t maxPerFileBytes = kMaxScreenshotAttachmentBytes,
        size_t* outSkippedOversized = nullptr,
        size_t* outSkippedUnsupported = nullptr);

    /// 对任意文本执行 10 维本地隐私正则脱敏（纯函数，可用于离线单测验证）
    static RedactionReport redactSensitiveText(const std::string& input);

    /// 采集脱敏运行环境快照与最近 N 行主程序/搜索服务日志及近期崩溃摘要（绝不唤醒已停服的搜索服务）
    static FeedbackBundlePreview buildDiagnosticPreview(const FeedbackSubmissionInput& input,
                                                        size_t maxLogLines = kDefaultLogLines);

    /// 从 Windows 原生剪贴板读取截图位图 (CF_BITMAP/CF_DIB) 或复制的图像文件 (CF_HDROP) 并编码为 Data URI
    static ClipboardImageAttachment readClipboardImageAsDataUri(
        size_t maxImageBytes = kMaxScreenshotAttachmentBytes);

    /// 将脱敏环境快照、日志、Markdown 报告及可选截图打包为本地 .zip 诊断包
    static bool exportDiagnosticZipBundle(const FeedbackSubmissionInput& input,
                                          const std::filesystem::path& outputZipPath,
                                          std::string& outError,
                                          uint32_t* outTotalRedactions = nullptr);

    /// 计算轻量 SHA-256 PoW 凭证（用于中继 Worker 反垃圾防刷）
    static std::string computeLightweightPowNonce(const std::string& challengePrefix,
                                                  uint32_t leadingZeroHexDigits = 4);

    /// 执行方案 C 双轨提交：已配置中继优先直交，离线/未配置无缝降级为本地脱敏包 + 预填 GitHub Issue URL
    static FeedbackSubmitOutcome submitFeedback(const FeedbackSubmissionInput& input);

    /// 将导出的脱敏 .zip 诊断包（及可选独立截图文件）以 CF_HDROP 写入系统剪贴板，支持在 GitHub Issue 编辑器直接按 Ctrl+V 一键上传附件
    static bool copyDiagnosticFilesToClipboard(
        const std::filesystem::path& bundleZipPath,
        const std::filesystem::path& optionalScreenshotPath = {});

    /// 获取仓库官方 GitHub Issues 基础地址
    static std::string getGitHubNewIssueBaseUrl();
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKDIAGNOSTICSERVICE_H
