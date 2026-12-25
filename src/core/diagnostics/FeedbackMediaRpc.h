#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FeedbackMediaRpc.h — 问题反馈多模态诊断、媒体选取与剪贴板贴入 RPC 集中注册
// 独立于 main.cpp 保持宿主注册层高内聚、零录屏插件耦合与单文件行数棘轮健康。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKMEDIARPC_H
#define TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKMEDIARPC_H

#include "core/diagnostics/FeedbackDiagnosticService.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <nlohmann/json.hpp>

#include <algorithm>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <string>
#include <vector>

namespace tools3000::core {

struct FeedbackMediaPickResult {
    bool accepted = false;
    bool cancelled = false;
    std::vector<std::filesystem::path> paths;
};

using FeedbackPickMediaFilesFn = std::function<FeedbackMediaPickResult(size_t maxCount)>;

namespace detail {

inline std::string feedbackJsonStringOr(const nlohmann::json& obj,
                                        const char* key,
                                        const std::string& fallback = {}) {
    if (!obj.is_object() || !obj.contains(key)) return fallback;
    const auto& v = obj[key];
    if (v.is_string()) return v.get<std::string>();
    return fallback;
}

inline void populateFeedbackMediaAttachments(const nlohmann::json& params,
                                             FeedbackSubmissionInput& in) {
    if (!params.is_object()) return;
    const nlohmann::json* arrPtr = nullptr;
    if (params.contains("attachments") && params["attachments"].is_array() && !params["attachments"].empty()) {
        arrPtr = &params["attachments"];
    } else if (params.contains("screenshots") && params["screenshots"].is_array()) {
        arrPtr = &params["screenshots"];
    }
    if (!arrPtr) return;

    for (const auto& item : *arrPtr) {
        if (in.screenshots.size() >= FeedbackDiagnosticService::kMaxMediaAttachments) {
            break;
        }
        if (!item.is_object()) continue;
        FeedbackScreenshotAttachment att{};
        att.name = feedbackJsonStringOr(item, "name");
        if (att.name.empty()) att.name = feedbackJsonStringOr(item, "fileName");
        att.dataUri = feedbackJsonStringOr(item, "dataUri");
        att.kind = feedbackJsonStringOr(item, "kind");
        if (item.contains("size") && item["size"].is_number_unsigned()) {
            att.byteSize = item["size"].get<size_t>();
        } else if (item.contains("byteSize") && item["byteSize"].is_number_unsigned()) {
            att.byteSize = item["byteSize"].get<size_t>();
        }
        if (item.contains("durationSec") && item["durationSec"].is_number()) {
            att.durationSec = item["durationSec"].get<double>();
        }
        if (!att.dataUri.empty()) {
            in.screenshots.push_back(std::move(att));
        }
    }
}

}  // namespace detail

inline void registerFeedbackMediaRpcHandlers(FeedbackPickMediaFilesFn pickMediaFn) {
    auto& bridge = MessageBridge::instance();

    bridge.markMethodAsync("feedback.preview");
    bridge.registerHostHandler("feedback.preview", [](const nlohmann::json& params) -> nlohmann::json {
        FeedbackSubmissionInput in;
        in.feedbackType = detail::feedbackJsonStringOr(params, "feedbackType", "bug");
        in.title = detail::feedbackJsonStringOr(params, "title");
        in.description = detail::feedbackJsonStringOr(params, "description");
        in.stepsToReproduce = detail::feedbackJsonStringOr(params, "stepsToReproduce");
        in.contact = detail::feedbackJsonStringOr(params, "contact");
        in.includeLogs = params.value("includeLogs", true);
        in.submitChannel = detail::feedbackJsonStringOr(params, "submitChannel", "relay");
        in.screenshotPath = detail::feedbackJsonStringOr(params, "screenshotPath");
        in.screenshotDataUri = detail::feedbackJsonStringOr(params, "screenshotDataUri");
        detail::populateFeedbackMediaAttachments(params, in);
        const auto preview = FeedbackDiagnosticService::buildDiagnosticPreview(
            in, FeedbackDiagnosticService::kDefaultLogLines);
        return {
            {"ok", true},
            {"environment", preview.environment},
            {"redactedMainLog", preview.redactedMainLog},
            {"redactedServiceLog", preview.redactedServiceLog},
            {"redactedWindowKitLog", preview.redactedWindowKitLog},
            {"redactedLatestCrash", preview.redactedLatestCrash},
            {"markdownReport", preview.markdownReport},
            {"githubIssueUrl", preview.githubIssueUrl},
            {"totalRedactions", preview.totalRedactions},
            {"relayConfigured", preview.relayConfigured},
            {"relayEndpoint", preview.relayEndpoint},
            {"bundleRequired", preview.bundleRequired}
        };
    });

    bridge.markMethodAsync("feedback.readClipboardImage");
    bridge.registerHostHandler("feedback.readClipboardImage", [](const nlohmann::json&) -> nlohmann::json {
        const auto att = FeedbackDiagnosticService::readClipboardImageAsDataUri();
        return {
            {"ok", att.ok},
            {"tooLarge", att.tooLarge},
            {"dataUri", att.dataUri},
            {"fileName", att.fileName},
            {"byteSize", att.byteSize},
            {"kind", att.kind.empty() ? "image" : att.kind},
            {"mimeType", att.mimeType}
        };
    });

    auto handlePickMedia = [pickMediaFn = std::move(pickMediaFn)](const nlohmann::json& params) -> nlohmann::json {
        const size_t maxCount = std::clamp<size_t>(
            params.is_object() ? params.value("maxCount", FeedbackDiagnosticService::kMaxMediaAttachments)
                               : FeedbackDiagnosticService::kMaxMediaAttachments,
            1u,
            FeedbackDiagnosticService::kMaxMediaAttachments);
        const size_t maxBytes = std::clamp<size_t>(
            params.is_object() ? params.value("maxBytes", FeedbackDiagnosticService::kMaxScreenshotAttachmentBytes)
                               : FeedbackDiagnosticService::kMaxScreenshotAttachmentBytes,
            64u * 1024u,
            FeedbackDiagnosticService::kMaxScreenshotAttachmentBytes);
        const auto pickRes = pickMediaFn ? pickMediaFn(maxCount) : FeedbackMediaPickResult{};
        if (!pickRes.accepted || pickRes.paths.empty()) {
            return {
                {"ok", true},
                {"cancelled", true},
                {"files", nlohmann::json::array()},
                {"skippedOversized", 0},
                {"skippedUnsupported", 0}
            };
        }
        size_t skippedOversized = 0;
        size_t skippedUnsupported = 0;
        const auto attachments = FeedbackDiagnosticService::loadImageFilesAsAttachments(
            pickRes.paths,
            maxCount,
            maxBytes,
            &skippedOversized,
            &skippedUnsupported);
        nlohmann::json filesArr = nlohmann::json::array();
        for (const auto& att : attachments) {
            filesArr.push_back({
                {"name", att.name},
                {"size", att.byteSize},
                {"kind", att.kind.empty() ? "image" : att.kind},
                {"dataUri", att.dataUri}
            });
        }
        return {
            {"ok", true},
            {"cancelled", false},
            {"files", std::move(filesArr)},
            {"skippedOversized", skippedOversized},
            {"skippedUnsupported", skippedUnsupported}
        };
    };

    bridge.markMethodAsync("feedback.pickImageFiles");
    bridge.registerHostHandler("feedback.pickImageFiles", handlePickMedia);
    bridge.markMethodAsync("feedback.pickMediaFiles");
    bridge.registerHostHandler("feedback.pickMediaFiles", handlePickMedia);

    bridge.markMethodAsync("feedback.submit");
    bridge.registerHostHandler("feedback.submit", [](const nlohmann::json& params) -> nlohmann::json {
        if (Logger::instance()) {
            Logger::instance()->flush();
        }
        FeedbackSubmissionInput in;
        in.feedbackType = detail::feedbackJsonStringOr(params, "feedbackType", "bug");
        in.title = detail::feedbackJsonStringOr(params, "title");
        in.description = detail::feedbackJsonStringOr(params, "description");
        in.stepsToReproduce = detail::feedbackJsonStringOr(params, "stepsToReproduce");
        in.contact = detail::feedbackJsonStringOr(params, "contact");
        in.includeLogs = params.value("includeLogs", true);
        in.submitChannel = detail::feedbackJsonStringOr(params, "submitChannel", "relay");
        in.screenshotPath = detail::feedbackJsonStringOr(params, "screenshotPath");
        in.screenshotDataUri = detail::feedbackJsonStringOr(params, "screenshotDataUri");
        detail::populateFeedbackMediaAttachments(params, in);
        const auto res = FeedbackDiagnosticService::submitFeedback(in);
        if (res.ok && WinUtils::toLower(in.feedbackType) == "bug") {
            const auto nowUnix = static_cast<int64_t>(
                std::chrono::system_clock::to_time_t(std::chrono::system_clock::now()));
            ConfigManager::instance().set("/feedback/lastBugSubmitUnix", nowUnix);
        }
        return {
            {"ok", res.ok},
            {"mode", res.mode},
            {"requestedChannel", res.requestedChannel},
            {"relayFallbackReason", res.relayFallbackReason},
            {"bundleRequired", res.bundleRequired},
            {"trackingId", res.trackingId},
            {"issueNumber", res.issueNumber},
            {"issueUrl", res.issueUrl},
            {"exportedBundlePath", res.exportedBundlePath},
            {"exportedScreenshotPath", res.exportedScreenshotPath},
            {"exportedScreenshotPaths", res.exportedScreenshotPaths},
            {"copiedToClipboard", res.copiedToClipboard},
            {"markdownReport", res.markdownReport},
            {"errorMessage", res.errorMessage},
            {"totalRedactions", res.totalRedactions}
        };
    });

    bridge.registerHostHandler("feedback.revealBundle", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = detail::feedbackJsonStringOr(params, "path");
        if (pathUtf8.empty()) return {{"success", false}};
        const bool ok = WinUtils::openFolderAndSelectItem(WinUtils::utf8ToWstring(pathUtf8));
        return {{"success", ok}};
    });

    bridge.registerHostHandler("feedback.copyBundleFiles", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string bundleUtf8 = detail::feedbackJsonStringOr(params, "bundlePath");
        const std::string shotUtf8 = detail::feedbackJsonStringOr(params, "screenshotPath");
        if (bundleUtf8.empty() && shotUtf8.empty()) return {{"success", false}};
        const bool ok = FeedbackDiagnosticService::copyDiagnosticFilesToClipboard(
            bundleUtf8.empty() ? std::filesystem::path{} : WinUtils::utf8ToPath(bundleUtf8),
            shotUtf8.empty() ? std::filesystem::path{} : WinUtils::utf8ToPath(shotUtf8));
        return {{"success", ok}};
    });

    bridge.registerHostHandler("feedback.openExternalUrl", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string url = detail::feedbackJsonStringOr(params, "url");
        const std::string urlLower = WinUtils::toLower(url);
        if (urlLower.rfind("https://github.com/yuan278501381/tools3000/", 0) != 0 &&
            urlLower.rfind("https://api.tools3000.org/v1/feedback/", 0) != 0) {
            return {{"success", false}, {"error", "untrusted_url"}};
        }
        const std::string bundleUtf8 = detail::feedbackJsonStringOr(params, "bundlePath");
        if (!bundleUtf8.empty()) {
            (void)FeedbackDiagnosticService::copyDiagnosticFilesToClipboard(
                WinUtils::utf8ToPath(bundleUtf8), {});
        }
        WinUtils::openUrl(WinUtils::utf8ToWstring(url));
        return {{"success", true}};
    });
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKMEDIARPC_H
