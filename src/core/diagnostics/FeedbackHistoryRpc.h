#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FeedbackHistoryRpc.h — 反馈进度追踪 RPC 处理器集中注册入口
// 独立于 main.cpp 保持宿主注册层高内聚与文件行数棘轮健康。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKHISTORYRPC_H
#define TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKHISTORYRPC_H

#include "core/ipc/MessageBridge.h"
#include "core/diagnostics/FeedbackHistoryStore.h"

#include <nlohmann/json.hpp>

namespace tools3000::core {

inline void registerFeedbackHistoryRpcHandlers() {
    auto& bridge = MessageBridge::instance();

    bridge.registerHostHandler("feedback.getHistory", [](const nlohmann::json&) -> nlohmann::json {
        return FeedbackHistoryStore::toJson(FeedbackHistoryStore::getHistory());
    });

    bridge.markMethodAsync("feedback.refreshHistory");
    bridge.registerHostHandler("feedback.refreshHistory", [](const nlohmann::json& params) -> nlohmann::json {
        const bool force = params.is_object() && params.value("force", false);
        return FeedbackHistoryStore::toJson(FeedbackHistoryStore::refreshStatuses(force));
    });

    bridge.registerHostHandler("feedback.markHistoryRead", [](const nlohmann::json& params) -> nlohmann::json {
        const int issueNumber = (params.is_object() && params.contains("issueNumber") &&
                                 params["issueNumber"].is_number_integer())
            ? params["issueNumber"].get<int>()
            : 0;
        return FeedbackHistoryStore::toJson(FeedbackHistoryStore::markRead(issueNumber));
    });

    bridge.registerHostHandler("feedback.clearHistory", [](const nlohmann::json& params) -> nlohmann::json {
        const int issueNumber = (params.is_object() && params.contains("issueNumber") &&
                                 params["issueNumber"].is_number_integer())
            ? params["issueNumber"].get<int>()
            : 0;
        return FeedbackHistoryStore::toJson(FeedbackHistoryStore::clearHistory(issueNumber));
    });
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_DIAGNOSTICS_FEEDBACKHISTORYRPC_H
