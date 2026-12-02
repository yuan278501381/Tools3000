#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SearchHistoryProtocol.h — 搜索历史跨进程协议单一事实源 (SSOT)
//
// 职责:
//   统一约束 SearchPlugin (主进程桥接) 与 Tools3000_Service (后台索引服务)
//   对搜索历史记录/删除请求字段的解析与构造，同时前向/后向兼容 "query" 与
//   "search" 字段名，彻底杜绝前后端命名漂移导致的静默丢弃与历史误清空。
// ─────────────────────────────────────────────────────────────────────────────

#include "SearchRequestLimits.h"
#include <nlohmann/json.hpp>
#include <cstddef>
#include <optional>
#include <string>

namespace tools3000::service::search_history_protocol {

enum class SearchTermParseStatus {
    Ok,
    MissingOrEmpty,
    TooLong,
};

struct SearchTermParseResult {
    SearchTermParseStatus status = SearchTermParseStatus::MissingOrEmpty;
    std::string term;

    [[nodiscard]] bool ok() const noexcept {
        return status == SearchTermParseStatus::Ok;
    }
};

inline SearchTermParseResult extractTermByKeys(
    const nlohmann::json& payload,
    const char* primaryKey,
    const char* fallbackKey,
    std::size_t maxUtf8Bytes = tools3000::service::search_limits::MaxQueryUtf8Bytes) {
    auto tryKey = [&](const char* key) -> std::optional<SearchTermParseResult> {
        if (!key || !payload.is_object()) return std::nullopt;
        const auto it = payload.find(key);
        if (it == payload.end() || !it->is_string()) return std::nullopt;
        const auto& val = it->get_ref<const std::string&>();
        if (val.empty()) return std::nullopt;
        if (val.size() > maxUtf8Bytes) {
            return SearchTermParseResult{SearchTermParseStatus::TooLong, {}};
        }
        return SearchTermParseResult{SearchTermParseStatus::Ok, val};
    };

    if (auto primary = tryKey(primaryKey)) {
        return *primary;
    }
    if (auto fallback = tryKey(fallbackKey)) {
        return *fallback;
    }
    return {};
}

/// 解析 recordSearch 词条：优先读取 "query"，兼容读取 "search"
inline SearchTermParseResult extractRecordSearchTerm(
    const nlohmann::json& payload,
    std::size_t maxUtf8Bytes = tools3000::service::search_limits::MaxQueryUtf8Bytes) {
    return extractTermByKeys(payload, "query", "search", maxUtf8Bytes);
}

/// 解析 removeSearchHistory 词条：优先读取 "search"，兼容读取 "query"
inline SearchTermParseResult extractRemoveSearchTerm(
    const nlohmann::json& payload,
    std::size_t maxUtf8Bytes = tools3000::service::search_limits::MaxQueryUtf8Bytes) {
    return extractTermByKeys(payload, "search", "query", maxUtf8Bytes);
}

/// 构造后台服务 recordSearch 管道请求（同时写入 query 与 search 双键，保障跨版本兼容）
inline nlohmann::json buildServiceRecordSearchRequest(const std::string& term) {
    return nlohmann::json{
        {"action", "recordSearch"},
        {"query", term},
        {"search", term},
    };
}

/// 构造后台服务 removeSearchHistory 管道请求（同时写入 search 与 query 双键，保障跨版本兼容）
inline nlohmann::json buildServiceRemoveSearchRequest(const std::string& term) {
    return nlohmann::json{
        {"action", "removeSearchHistory"},
        {"search", term},
        {"query", term},
    };
}

}  // namespace tools3000::service::search_history_protocol
