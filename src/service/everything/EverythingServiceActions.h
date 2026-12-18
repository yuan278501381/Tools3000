#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// EverythingServiceActions.h — 搜索服务接入 Everything 后端的门面（主程序唯一接触面）
//
// 目的：把“Everything 模式下的一切差异”收敛在本模块内，让 `src/service/main.cpp`
// 只保留极少量接线（受架构门禁的单文件行数棘轮约束），同时避免搜索插件横向依赖服务域头文件。
//
// 约定：
//   * `startupProbe()` 在服务启动期决定是否进入 Everything 模式；进入后自研 MFT/USN 索引完全不建；
//   * `tryHandleAction()` 接管索引相关管道动作（统计/重建/快照/视口等），其余动作返回空走原生分支；
//   * 连续查询失败达到阈值时自动停用后端并通过 `registerShutdownHandler()` 让服务退出，
//     下次启动若 Everything 仍不可用则回到自研索引。
// ─────────────────────────────────────────────────────────────────────────────

#include "../MftParser.h"
#include "../PipeClientAuth.h"

#include <nlohmann/json.hpp>

#include <functional>
#include <optional>
#include <string>
#include <unordered_set>
#include <vector>

namespace tools3000::service::everything {

/// 启动期探测：Everything 可用则进入 Everything 模式并回调 `onActive`（由调用方置就绪位）。
bool startupProbe(const std::function<void()>& onActive, const std::function<void()>& onShutdown);

/// 当前查询是否应走 Everything 后端（内含连续失败熔断与停用）。
bool isActive();

/// Everything 报告的条目总数（用于 `totalIndexedFiles`）。
uint64_t totalIndexedItems();

/// 补齐 Everything 未返回的慢字段（创建/访问时间、属性），仅对最终行执行。
void hydrateResults(std::vector<SearchResult>& rows);

/// 动作拦截：Everything 模式下接管索引相关动作；返回空表示继续走原生分支。
std::optional<nlohmann::json> tryHandleAction(
    const std::string& action,
    const nlohmann::json& reqJson,
    const tools3000::service::pipe_auth::PipeClientAuthSession& authSession,
    const std::wstring& effectiveClientSid,
    bool isExternalClient,
    HANDLE clientToken,
    bool isSameUserProcessSid);

/// 文件名检索候选（已本地精确复核与排名；鉴权过滤与排序截断仍由调用方完成）。
std::vector<SearchResult> searchNames(const std::wstring& query,
                                      const SearchParseOptions& parseOpts,
                                      const SearchExcludeOptions& excludeOpts,
                                      const std::vector<char>& drives,
                                      size_t limit,
                                      const MftParser::CancellationCheck& isCancelled);

/// 全文检索候选集（已按客户端目录鉴权与已扫描集合过滤）。
std::vector<ContentCandidate> collectContentCandidates(
    const SearchExpression& fileFilterExpr,
    const ContentCandidateOptions& options,
    const tools3000::service::pipe_auth::PipeClientAuthSession& authSession,
    const std::unordered_set<std::wstring>& inheritedScanned,
    const MftParser::CancellationCheck& isCancelled);

/// 全文扫描前的候选过滤（云占位 / 隐藏 / 系统 / 文件已消失）；非 Everything 模式恒为 false。
bool shouldSkipContentCandidate(const std::wstring& fullPath, const SearchExcludeOptions& excludeOpts);

}  // namespace tools3000::service::everything
