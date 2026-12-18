#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// EverythingSearchBackend.h — 以 Everything 索引替代自研 MFT/USN 索引的服务端后端
//
// 目标（用户需求）：本机已运行 Everything 时，Tools3000 **不再自建 USN/MFT 索引**，
// 避免两套索引重复占用内存与磁盘；文件名检索、全盘浏览视口、全文检索候选集
// 全部改由 Everything 的 IPC 查询提供，本模块只负责：
//   1. 探测与生命周期（同会话直连；Everything 消失或探测不到时交还自研索引）；
//   2. 把 Tools3000 表达式翻译成 Everything 查询，并拉取候选窗口；
//   3. 用 `SearchExpression` 对候选做**本地精确复核与排名**（大小写、拼音、正则方言、
//      Everything 1.4 不支持的 dc:/da:/attrib: 子句、被丢弃的语法词）；
//   4. 视口会话（Everything 服务端分页排序 + 相关度等无法服务端排序时的本地窗口）。
//
// 严格边界：本模块**不写任何索引文件、不监听 USN、不扫描目录**，Everything 不可用时
// 由调用方回退到原生 MftParser 路径。
// ─────────────────────────────────────────────────────────────────────────────

#include "EverythingIpcClient.h"
#include "EverythingQueryTranslator.h"

#include "../MftParser.h"
#include "../PipeClientAuth.h"
#include "../SearchExpression.h"

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::service::everything {

struct BackendDiagnostics {
    bool active = false;
    bool reachable = false;
    bool dbLoaded = false;
    uint32_t majorVersion = 0;
    uint32_t minorVersion = 0;
    uint32_t revision = 0;
    uint32_t buildNumber = 0;
    uint64_t totalItems = 0;      // 最近一次探测到的 Everything 条目总数
    uint64_t generation = 0;      // 总数变化时自增，供前端判定是否需要重跑查询
    uint32_t consecutiveFailures = 0;
    std::string lastError;
};

struct ViewportOpenRequest {
    std::wstring query;
    SearchParseOptions parseOpts;
    SearchExcludeOptions excludeOpts;
    std::vector<char> drives;
    ViewportSortField sortField = ViewportSortField::Relevance;
    bool ascending = true;
    size_t pageSize = 128;
    std::wstring clientSid;
    bool clientIsAdmin = true;
    bool isExternalClient = false;
    const tools3000::service::pipe_auth::PipeClientAuthSession* auth = nullptr;
    MftParser::CancellationCheck isCancelled;
};

struct ViewportOpenOutcome {
    bool ok = false;
    bool cancelled = false;
    uint64_t sessionId = 0;
    std::string sessionMode;
    size_t totalMatched = 0;
    uint64_t totalIndexedFiles = 0;
    uint64_t generation = 0;
    std::vector<SearchResult> firstPage;
};

struct ViewportPageOutcome {
    bool found = false;
    bool stale = false;
    uint64_t sessionId = 0;
    size_t offset = 0;
    size_t totalMatched = 0;
    std::vector<SearchResult> items;
};

class EverythingSearchBackend {
public:
    static EverythingSearchBackend& instance();

    /// 启动期探测：同会话直连 Everything IPC。成功且 DB 已加载则进入 active。
    /// 会话 0 的 SCM 服务探测不到用户会话窗口，会如实返回 false（回退自研索引）。
    bool detect();
    bool isActive() const noexcept;
    /// 主动关闭 Everything 后端（后续查询走原生索引或返回不可用）。
    void deactivate(const char* reason);
    BackendDiagnostics diagnostics() const;

    /// 按间隔轮询 Everything 条目总数；总数变化即推进代次（零 USN 监听下的变更感知）。
    uint64_t refreshGeneration();
    uint64_t totalIndexedItems() const noexcept;

    /// 文件名检索：返回**已本地复核并带 matchRank** 的候选（排序与截断由调用方完成）。
    std::vector<SearchResult> searchNames(const std::wstring& query,
                                          const SearchParseOptions& parseOpts,
                                          const SearchExcludeOptions& excludeOpts,
                                          const std::vector<char>& drives,
                                          size_t limit,
                                          const MftParser::CancellationCheck& isCancelled);

    /// 全文检索候选集：Everything 提供文件清单，优先级评分在本模块内完成。
    std::vector<ContentCandidate> collectContentCandidates(const SearchExpression& fileFilterExpr,
                                                           const ContentCandidateOptions& options,
                                                           const MftParser::CancellationCheck& isCancelled);

    /// 补齐 Everything 未返回的慢字段（创建/访问时间、属性）。
    /// Everything 1.4 对 dc/da/attributes 是逐条查盘（实测 ~0.2ms/条），因此查询阶段一律不请求，
    /// 只对最终要交给前端的少量行做本地 stat（与原生索引的“按页水合”一致）。
    static void hydrateResults(std::vector<SearchResult>& rows);

    /// 视口会话（单活会话，与原生 ViewportSessionStore 语义一致）。
    ViewportOpenOutcome openViewport(const ViewportOpenRequest& request);
    ViewportPageOutcome fetchViewportPage(uint64_t sessionId,
                                          size_t offset,
                                          size_t limit,
                                          std::wstring_view clientSid,
                                          const tools3000::service::pipe_auth::PipeClientAuthSession* auth);
    bool closeViewport(uint64_t sessionId, std::wstring_view clientSid);
    void clearViewportSessions();

    /// 查询失败计数：连续失败达到阈值时调用方应回退原生索引。
    uint32_t consecutiveFailures() const noexcept;

private:
    EverythingSearchBackend() = default;
};

}  // namespace tools3000::service::everything
