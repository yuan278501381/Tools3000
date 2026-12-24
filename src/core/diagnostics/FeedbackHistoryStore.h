#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FeedbackHistoryStore.h — 本地反馈单号追踪仓与双保险进度同步引擎
//
// 核心设计原则:
//   1. 零账号绑定 & 零后台常驻轮询：仅在本机 AppData 保存用户本机提交的公开 Issue 编号，
//      仅在用户主动打开设置页/反馈页且历史非空时按需惰性拉取（5 分钟冷却节流）。
//   2. 边缘网关优先 + GitHub 公开 API 优雅回退双保险：
//      优先批量请求 GET https://api.tools3000.org/v1/feedback/status?ids=...（零 PII + 边缘缓存），
//      若网关尚未升级该路由 (404) 或临时不可达，自动回退直连 GitHub 公开 REST API。
//   3. 严格防误报未读机制：忽略自动分流 Bot 评论，仅在收到新的维护者/人类回复或 Issue
//      状态变更（关闭/重开）时标记未读；查看「我的反馈」后即原子推进本地已读游标。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKHISTORYSTORE_H
#define TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKHISTORYSTORE_H

#include "core/utils/Export.h"

#include <nlohmann/json.hpp>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <string>
#include <unordered_map>
#include <vector>

namespace tools3000::core {

struct TrackedFeedbackItem {
    int issueNumber = 0;
    std::string trackingId;           ///< 例如 "#377"
    std::string issueUrl;             ///< 例如 "https://github.com/yuan278501381/Tools3000/issues/377"
    std::string title;
    std::string feedbackType = "bug"; ///< "bug" | "feature" | "performance" | "other"
    std::string submittedAt;          ///< UTC ISO-8601

    std::string state = "open";       ///< "open" | "closed"
    std::string stateReason;          ///< "" | "completed" | "not_planned" | "reopened"
    int commentsCount = 0;
    std::string updatedAt;

    std::string latestReplyAuthor;
    bool latestReplyIsMaintainer = false;
    std::string latestReplyBody;
    std::string latestReplyAt;

    int lastSeenCommentsCount = 0;
    std::string lastSeenState = "open";
    std::string lastSeenReplyAt;
    bool hasUnread = false;
};

struct RemoteFeedbackStatusUpdate {
    int issueNumber = 0;
    std::string state = "open";
    std::string stateReason;
    std::string title;
    std::string issueUrl;
    int commentsCount = 0;
    std::string updatedAt;
    std::string latestReplyAuthor;
    bool latestReplyIsMaintainer = false;
    std::string latestReplyBody;
    std::string latestReplyAt;
};

struct FeedbackHistorySnapshot {
    std::vector<TrackedFeedbackItem> items;
    int unreadCount = 0;
    std::string lastCheckedAt;
    bool refreshed = false;
    bool throttled = false;
    std::string source;               ///< "cache" | "gateway" | "github" | "empty" | "error"
    std::string errorMessage;
};

class TOOLS3000CORE_API FeedbackHistoryStore {
public:
    static constexpr size_t kMaxStoredItems = 30u;
    static constexpr size_t kMaxGatewayBatchIds = 20u;
    static constexpr size_t kMaxDirectGitHubFallbackIds = 8u;
    static constexpr int64_t kRefreshCooldownSeconds = 300;
    static constexpr int64_t kForcedRefreshMaxGatewayAgeSeconds = 15;
    static constexpr const char* kDefaultStatusEndpoint = "https://api.tools3000.org/v1/feedback/status";

    /// 单测注入的远端状态拉取回调类型：返回 {ok, source, errorMessage, updatesMap}
    struct RemoteFetchResult {
        bool ok = false;
        std::string source;
        std::string errorMessage;
        std::unordered_map<int, RemoteFeedbackStatusUpdate> updates;
    };
    using RemoteFetcherFn = std::function<RemoteFetchResult(const std::vector<int>& issueNumbers)>;

    /// 从 trackingId ("#377") 或 issueUrl (".../issues/377") 安全提取正整数单号
    static int extractIssueNumber(int explicitIssueNumber,
                                  const std::string& trackingId,
                                  const std::string& issueUrl);

    /// 记录一条刚提交成功的免登录反馈（自动去重、置顶最新、上限 30 条、原子写盘）
    static bool recordSubmitted(int issueNumber,
                                const std::string& trackingId,
                                const std::string& issueUrl,
                                const std::string& title,
                                const std::string& feedbackType,
                                const std::string& submittedAtIso = {});

    /// 读取当前本机缓存的反馈历史快照（纯本地磁盘读取，0 网络请求）
    static FeedbackHistorySnapshot getHistory();

    /// 按需刷新已追踪单号的最新处理进度与维护者回复（0 条记录不发请求；非 force 遵守 5 分钟冷却）
    static FeedbackHistorySnapshot refreshStatuses(bool force = false);

    /// 将全部记录（或指定单号 > 0）标记为已读并推进已读游标
    static FeedbackHistorySnapshot markRead(int issueNumber = 0);

    /// 删除单条记录（issueNumber > 0）或清空全部本机记录（issueNumber <= 0）
    static FeedbackHistorySnapshot clearHistory(int issueNumber = 0);

    /// 将快照序列化为统一 JSON 契约供 RPC 与前端消费
    static nlohmann::json toJson(const FeedbackHistorySnapshot& snapshot);

    /// 将单条记录序列化为 JSON
    static nlohmann::json itemToJson(const TrackedFeedbackItem& item);

    /// 纯函数：将 Markdown 评论正文精简为简洁可读摘要
    static std::string summarizeReplyBody(const std::string& rawBody, size_t maxChars = 280u);

    /// 纯函数：构造边缘状态查询 URL（force=true 时追加 &fresh=1 绕过 300s 边缘缓存）
    static std::string buildGatewayStatusUrl(const std::string& statusEndpoint,
                                             const std::vector<int>& issueNumbers,
                                             bool force);

    /// 纯函数：解析 ISO-8601 UTC 时间字符串为 Unix epoch 秒（支持可选小数秒与 Z/±HH:MM 偏移）
    static bool parseUtcIso8601EpochSeconds(const std::string& isoUtc, int64_t& outEpochSec);

    /// 纯函数：判定强制刷新时边缘网关返回的 checkedAt 快照是否已过旧（默认 > 15s）
    static bool isGatewaySnapshotStaleForForcedRefresh(
        const std::string& checkedAtIso,
        int64_t nowEpochSec = 0,
        int64_t maxAgeSeconds = kForcedRefreshMaxGatewayAgeSeconds);

    /// 纯函数：解析边缘网关 JSON 响应并在 force=true 下执行 checkedAt 新鲜度校验
    static RemoteFetchResult parseGatewayResponsePayload(const std::string& body,
                                                         bool force,
                                                         int64_t nowEpochSec = 0);

    /// 测试专用：重定向本地存储路径（传空路径恢复默认 AppData 路径）
    static void setStoragePathForTesting(const std::filesystem::path& pathOverride);

    /// 测试专用：注入离线远端拉取桩（传空恢复真实双保险网络实现）
    static void setRemoteFetcherForTesting(RemoteFetcherFn fetcher);
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKHISTORYSTORE_H
