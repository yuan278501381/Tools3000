#include "core/diagnostics/FeedbackHistoryStore.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <winhttp.h>

#include <algorithm>
#include <chrono>
#include <cstdio>
#include <ctime>
#include <fstream>
#include <mutex>
#include <regex>
#include <sstream>

using json = nlohmann::json;

namespace tools3000::core {

namespace {

constexpr const char* kGitHubOwner = "yuan278501381";
constexpr const char* kGitHubRepo = "Tools3000";
constexpr const char* kTrustedGitHubIssuePrefix = "https://github.com/yuan278501381/tools3000/issues/";
constexpr size_t kMaxHttpResponseBytes = 512u * 1024u;
constexpr int kMaxIssueNumber = 9'999'999;

struct StoredHistoryState {
    std::vector<TrackedFeedbackItem> items;
    std::string lastCheckedAt;
    int64_t lastCheckedEpochSec = 0;
};

struct HistoryStoreGlobals {
    std::mutex mutex;
    std::filesystem::path storagePathOverride;
    FeedbackHistoryStore::RemoteFetcherFn remoteFetcherOverride;
};

HistoryStoreGlobals& storeGlobals() {
    static HistoryStoreGlobals g;
    return g;
}

std::string trimAscii(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() &&
           (sv[start] == ' ' || sv[start] == '\t' || sv[start] == '\r' || sv[start] == '\n')) {
        ++start;
    }
    size_t end = sv.size();
    while (end > start &&
           (sv[end - 1] == ' ' || sv[end - 1] == '\t' || sv[end - 1] == '\r' || sv[end - 1] == '\n')) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

int64_t currentEpochSeconds() {
    return static_cast<int64_t>(std::time(nullptr));
}

std::string formatUtcIso8601(int64_t epochSec) {
    const time_t t = static_cast<time_t>(epochSec > 0 ? epochSec : currentEpochSeconds());
    tm utcTm{};
    gmtime_s(&utcTm, &t);
    char buf[32]{};
    std::snprintf(buf, sizeof(buf), "%04d-%02d-%02dT%02d:%02d:%02dZ",
                  utcTm.tm_year + 1900, utcTm.tm_mon + 1, utcTm.tm_mday,
                  utcTm.tm_hour, utcTm.tm_min, utcTm.tm_sec);
    return std::string(buf);
}

std::string normalizeFeedbackType(const std::string& raw) {
    const std::string lower = WinUtils::toLower(trimAscii(raw));
    if (lower == "bug" || lower == "feature" || lower == "performance" || lower == "other") {
        return lower;
    }
    return "bug";
}

std::string normalizeIssueState(const std::string& raw) {
    const std::string lower = WinUtils::toLower(trimAscii(raw));
    return (lower == "closed") ? "closed" : "open";
}

std::string buildCanonicalIssueUrl(int issueNumber, const std::string& candidate) {
    const std::string trimmed = trimAscii(candidate);
    if (!trimmed.empty()) {
        const std::string lower = WinUtils::toLower(trimmed);
        if (lower.rfind(kTrustedGitHubIssuePrefix, 0) == 0) {
            return trimmed;
        }
    }
    return std::string("https://github.com/") + kGitHubOwner + "/" + kGitHubRepo +
           "/issues/" + std::to_string(issueNumber);
}

bool computeItemHasUnread(const TrackedFeedbackItem& item) {
    const bool hasNewReply =
        !item.latestReplyBody.empty() &&
        !item.latestReplyAt.empty() &&
        item.latestReplyAt != item.lastSeenReplyAt;
    const bool stateChanged =
        !item.state.empty() &&
        !item.lastSeenState.empty() &&
        item.state != item.lastSeenState;
    return hasNewReply || stateChanged;
}

int countUnreadItems(const std::vector<TrackedFeedbackItem>& items) {
    int count = 0;
    for (const auto& item : items) {
        if (item.hasUnread) {
            ++count;
        }
    }
    return count;
}

std::filesystem::path resolveStoragePathLocked(const HistoryStoreGlobals& g) {
    if (!g.storagePathOverride.empty()) {
        return g.storagePathOverride;
    }
    return WinUtils::getAppDataDirectory() / L"feedback_history.json";
}

StoredHistoryState loadStateFromDisk(const std::filesystem::path& filePath) {
    StoredHistoryState state;
    std::error_code ec;
    if (filePath.empty() || !std::filesystem::is_regular_file(filePath, ec) || ec) {
        return state;
    }

    std::ifstream ifs(filePath, std::ios::binary);
    if (!ifs) {
        return state;
    }
    std::string raw((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
    if (raw.empty()) {
        return state;
    }

    const json parsed = json::parse(raw, nullptr, false);
    if (!parsed.is_object()) {
        return state;
    }

    state.lastCheckedAt = parsed.value("lastCheckedAt", std::string{});
    if (parsed.contains("lastCheckedEpochSec") && parsed["lastCheckedEpochSec"].is_number_integer()) {
        state.lastCheckedEpochSec = (std::max<int64_t>)(0, parsed["lastCheckedEpochSec"].get<int64_t>());
    }

    if (parsed.contains("items") && parsed["items"].is_array()) {
        for (const auto& entry : parsed["items"]) {
            if (!entry.is_object()) continue;
            const int issueNum = entry.value("issueNumber", 0);
            if (issueNum <= 0 || issueNum > kMaxIssueNumber) continue;

            TrackedFeedbackItem item;
            item.issueNumber = issueNum;
            item.trackingId = entry.value("trackingId", "#" + std::to_string(issueNum));
            item.issueUrl = buildCanonicalIssueUrl(issueNum, entry.value("issueUrl", std::string{}));
            item.title = WinUtils::sanitizeUtf8(entry.value("title", std::string{}));
            item.feedbackType = normalizeFeedbackType(entry.value("feedbackType", "bug"));
            item.submittedAt = entry.value("submittedAt", std::string{});

            item.state = normalizeIssueState(entry.value("state", "open"));
            item.stateReason = entry.value("stateReason", std::string{});
            item.commentsCount = (std::max)(0, entry.value("commentsCount", 0));
            item.updatedAt = entry.value("updatedAt", std::string{});

            item.latestReplyAuthor = WinUtils::sanitizeUtf8(entry.value("latestReplyAuthor", std::string{}));
            item.latestReplyIsMaintainer = entry.value("latestReplyIsMaintainer", false);
            item.latestReplyBody = WinUtils::sanitizeUtf8(entry.value("latestReplyBody", std::string{}));
            item.latestReplyAt = entry.value("latestReplyAt", std::string{});

            item.lastSeenCommentsCount = (std::max)(0, entry.value("lastSeenCommentsCount", 0));
            item.lastSeenState = normalizeIssueState(entry.value("lastSeenState", "open"));
            item.lastSeenReplyAt = entry.value("lastSeenReplyAt", std::string{});
            item.hasUnread = computeItemHasUnread(item);

            state.items.push_back(std::move(item));
            if (state.items.size() >= FeedbackHistoryStore::kMaxStoredItems) {
                break;
            }
        }
    }
    return state;
}

bool saveStateToDisk(const std::filesystem::path& filePath, const StoredHistoryState& state) {
    if (filePath.empty()) {
        return false;
    }
    std::error_code ec;
    if (filePath.has_parent_path()) {
        std::filesystem::create_directories(filePath.parent_path(), ec);
    }

    json arr = json::array();
    for (const auto& item : state.items) {
        arr.push_back(FeedbackHistoryStore::itemToJson(item));
    }
    const json root = {
        {"version", 1},
        {"lastCheckedAt", state.lastCheckedAt},
        {"lastCheckedEpochSec", state.lastCheckedEpochSec},
        {"items", std::move(arr)}
    };
    const std::string serialized = root.dump(2, ' ', false, json::error_handler_t::replace);
    return WinUtils::atomicWriteFileWithFlush(filePath.wstring(), serialized);
}

struct ScopedWinHttpHandle {
    HINTERNET handle = nullptr;
    explicit ScopedWinHttpHandle(HINTERNET h = nullptr) noexcept : handle(h) {}
    ~ScopedWinHttpHandle() {
        if (handle) {
            WinHttpCloseHandle(handle);
        }
    }
    ScopedWinHttpHandle(const ScopedWinHttpHandle&) = delete;
    ScopedWinHttpHandle& operator=(const ScopedWinHttpHandle&) = delete;
};

bool httpGetUtf8(const std::string& urlUtf8,
                 const std::wstring& extraHeaders,
                 std::string& outBody,
                 DWORD& outStatusCode) {
    outBody.clear();
    outStatusCode = 0;

    const std::wstring wUrl = WinUtils::utf8ToWstring(urlUtf8);
    if (wUrl.rfind(L"https://", 0) != 0) {
        return false;
    }

    URL_COMPONENTSW uc{};
    uc.dwStructSize = sizeof(uc);
    wchar_t host[256]{};
    wchar_t path[2048]{};
    uc.lpszHostName = host;
    uc.dwHostNameLength = static_cast<DWORD>(std::size(host));
    uc.lpszUrlPath = path;
    uc.dwUrlPathLength = static_cast<DWORD>(std::size(path));
    if (!WinHttpCrackUrl(wUrl.c_str(), 0, 0, &uc)) {
        return false;
    }

    ScopedWinHttpHandle session(WinHttpOpen(L"Tools3000-FeedbackStatus/1.0",
                                            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                                            WINHTTP_NO_PROXY_NAME,
                                            WINHTTP_NO_PROXY_BYPASS,
                                            0));
    if (!session.handle) {
        return false;
    }
    WinHttpSetTimeouts(session.handle, 4000, 5000, 6000, 8000);

    ScopedWinHttpHandle connect(WinHttpConnect(session.handle, host, uc.nPort, 0));
    if (!connect.handle) {
        return false;
    }

    const wchar_t* targetPath = path[0] ? path : L"/";
    ScopedWinHttpHandle request(WinHttpOpenRequest(connect.handle,
                                                   L"GET",
                                                   targetPath,
                                                   nullptr,
                                                   WINHTTP_NO_REFERER,
                                                   WINHTTP_DEFAULT_ACCEPT_TYPES,
                                                   WINHTTP_FLAG_SECURE));
    if (!request.handle) {
        return false;
    }

    const LPCWSTR hdrPtr = extraHeaders.empty() ? WINHTTP_NO_ADDITIONAL_HEADERS : extraHeaders.c_str();
    const DWORD hdrLen = extraHeaders.empty() ? 0u : static_cast<DWORD>(extraHeaders.size());
    if (!WinHttpSendRequest(request.handle, hdrPtr, hdrLen, WINHTTP_NO_REQUEST_DATA, 0, 0, 0) ||
        !WinHttpReceiveResponse(request.handle, nullptr)) {
        return false;
    }

    DWORD statusSize = sizeof(outStatusCode);
    WinHttpQueryHeaders(request.handle,
                        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                        WINHTTP_HEADER_NAME_BY_INDEX,
                        &outStatusCode,
                        &statusSize,
                        WINHTTP_NO_HEADER_INDEX);

    DWORD avail = 0;
    while (WinHttpQueryDataAvailable(request.handle, &avail) && avail > 0) {
        const size_t remaining = (outBody.size() < kMaxHttpResponseBytes)
            ? (kMaxHttpResponseBytes - outBody.size())
            : 0u;
        if (remaining == 0u) {
            break;
        }
        const DWORD toRead = static_cast<DWORD>((std::min)(static_cast<size_t>(avail), remaining));
        std::string chunk(toRead, '\0');
        DWORD actuallyRead = 0;
        if (WinHttpReadData(request.handle, chunk.data(), toRead, &actuallyRead) && actuallyRead > 0) {
            chunk.resize(actuallyRead);
            outBody += chunk;
        } else {
            break;
        }
    }

    return outStatusCode >= 200 && outStatusCode < 300;
}

std::string resolveStatusEndpointUrl() {
    const std::string rawRelay = trimAscii(
        ConfigManager::instance().get<std::string>("/feedback/relayEndpoint", ""));
    const std::string lower = WinUtils::toLower(rawRelay);
    if (lower == "disabled" || lower == "none") {
        return {};
    }
    if (rawRelay.empty()) {
        return FeedbackHistoryStore::kDefaultStatusEndpoint;
    }
    if (rawRelay.rfind("https://", 0) != 0) {
        return {};
    }
    constexpr std::string_view kRelaySuffix = "/v1/feedback";
    if (rawRelay.size() >= kRelaySuffix.size() &&
        rawRelay.compare(rawRelay.size() - kRelaySuffix.size(), kRelaySuffix.size(), kRelaySuffix) == 0) {
        return rawRelay + "/status";
    }
    return FeedbackHistoryStore::kDefaultStatusEndpoint;
}

bool isGitHubBotComment(const json& comment) {
    if (!comment.is_object() || !comment.contains("user") || !comment["user"].is_object()) {
        return true;
    }
    const auto& user = comment["user"];
    const std::string typeLower = WinUtils::toLower(user.value("type", std::string{}));
    if (typeLower == "bot") {
        return true;
    }
    const std::string loginLower = WinUtils::toLower(trimAscii(user.value("login", std::string{})));
    if (loginLower == "github-actions") {
        return true;
    }
    constexpr std::string_view kBotSuffix = "[bot]";
    return loginLower.size() >= kBotSuffix.size() &&
           loginLower.compare(loginLower.size() - kBotSuffix.size(), kBotSuffix.size(), kBotSuffix) == 0;
}

bool isMaintainerAssociation(const std::string& assoc, const std::string& author) {
    const std::string upper = [&]() {
        std::string s = trimAscii(assoc);
        std::transform(s.begin(), s.end(), s.begin(), [](unsigned char c) {
            return static_cast<char>(std::toupper(c));
        });
        return s;
    }();
    if (upper == "OWNER" || upper == "MEMBER" || upper == "COLLABORATOR") {
        return true;
    }
    return WinUtils::toLower(trimAscii(author)) == WinUtils::toLower(kGitHubOwner);
}

FeedbackHistoryStore::RemoteFetchResult fetchViaGateway(const std::string& statusEndpoint,
                                                        const std::vector<int>& issueNumbers,
                                                        bool force) {
    FeedbackHistoryStore::RemoteFetchResult res;
    res.source = "gateway";
    const std::string url = FeedbackHistoryStore::buildGatewayStatusUrl(statusEndpoint, issueNumbers, force);
    if (url.empty()) {
        res.errorMessage = "gateway_not_configured";
        return res;
    }

    std::wstring headers = L"Accept: application/json\r\n";
    if (force) {
        headers += L"Cache-Control: no-cache\r\n";
    }

    std::string body;
    DWORD statusCode = 0;
    const bool ok = httpGetUtf8(url, headers, body, statusCode);
    if (!ok) {
        res.errorMessage = (statusCode == 0)
            ? "gateway_unreachable"
            : ("gateway_http_" + std::to_string(statusCode));
        return res;
    }

    return FeedbackHistoryStore::parseGatewayResponsePayload(body, force, currentEpochSeconds());
}

FeedbackHistoryStore::RemoteFetchResult fetchViaDirectGitHub(const std::vector<int>& issueNumbers,
                                                             bool force = false) {
    FeedbackHistoryStore::RemoteFetchResult res;
    res.source = "github";
    if (issueNumbers.empty()) {
        res.ok = true;
        return res;
    }

    std::wstring ghHeaders =
        L"Accept: application/vnd.github+json\r\n"
        L"X-GitHub-Api-Version: 2022-11-28\r\n";
    if (force) {
        ghHeaders += L"Cache-Control: no-cache\r\n";
    }

    const size_t limit = (std::min)(issueNumbers.size(), FeedbackHistoryStore::kMaxDirectGitHubFallbackIds);
    size_t succeeded = 0;
    size_t rateLimited = 0;

    for (size_t i = 0; i < limit; ++i) {
        const int issueNum = issueNumbers[i];
        const std::string issueApiUrl =
            std::string("https://api.github.com/repos/") + kGitHubOwner + "/" + kGitHubRepo +
            "/issues/" + std::to_string(issueNum);
        std::string issueBody;
        DWORD statusCode = 0;
        if (!httpGetUtf8(issueApiUrl, ghHeaders, issueBody, statusCode)) {
            if (statusCode == 403 || statusCode == 429) {
                ++rateLimited;
                break;
            }
            if (statusCode == 404 || statusCode == 410) {
                ++succeeded;
            }
            continue;
        }

        const json issue = json::parse(issueBody, nullptr, false);
        if (!issue.is_object() || issue.contains("pull_request")) {
            ++succeeded;
            continue;
        }

        RemoteFeedbackStatusUpdate upd;
        upd.issueNumber = issueNum;
        upd.state = normalizeIssueState(issue.value("state", "open"));
        upd.stateReason = issue.contains("state_reason") && issue["state_reason"].is_string()
            ? issue["state_reason"].get<std::string>()
            : std::string{};
        upd.title = WinUtils::sanitizeUtf8(issue.value("title", std::string{}));
        upd.issueUrl = buildCanonicalIssueUrl(issueNum, issue.value("html_url", std::string{}));
        upd.commentsCount = (std::max)(0, issue.value("comments", 0));
        upd.updatedAt = issue.value("updated_at", std::string{});

        if (upd.commentsCount > 0) {
            constexpr int kPerPage = 30;
            const int lastPage = (std::max)(1, (upd.commentsCount + kPerPage - 1) / kPerPage);
            const std::string commentsApiUrl =
                issueApiUrl + "/comments?per_page=30&page=" + std::to_string(lastPage);
            std::string commentsBody;
            DWORD commentsStatus = 0;
            if (httpGetUtf8(commentsApiUrl, ghHeaders, commentsBody, commentsStatus)) {
                const json comments = json::parse(commentsBody, nullptr, false);
                if (comments.is_array()) {
                    bool foundHuman = false;
                    std::string humanAuthor;
                    std::string humanBody;
                    std::string humanAt;

                    for (auto it = comments.rbegin(); it != comments.rend(); ++it) {
                        if (isGitHubBotComment(*it)) continue;
                        const std::string summary =
                            FeedbackHistoryStore::summarizeReplyBody(it->value("body", std::string{}));
                        if (summary.empty()) continue;

                        const std::string author = WinUtils::sanitizeUtf8(
                            (*it)["user"].value("login", std::string{}));
                        const std::string assoc = it->value("author_association", std::string{});
                        const bool isMaintainer = isMaintainerAssociation(assoc, author);
                        std::string createdAt = it->value("updated_at", std::string{});
                        if (createdAt.empty()) {
                            createdAt = it->value("created_at", std::string{});
                        }

                        if (!foundHuman) {
                            foundHuman = true;
                            humanAuthor = author;
                            humanBody = summary;
                            humanAt = createdAt;
                        }
                        if (isMaintainer) {
                            upd.latestReplyAuthor = author;
                            upd.latestReplyIsMaintainer = true;
                            upd.latestReplyBody = summary;
                            upd.latestReplyAt = createdAt;
                            break;
                        }
                    }

                    if (upd.latestReplyBody.empty() && foundHuman) {
                        upd.latestReplyAuthor = std::move(humanAuthor);
                        upd.latestReplyIsMaintainer = false;
                        upd.latestReplyBody = std::move(humanBody);
                        upd.latestReplyAt = std::move(humanAt);
                    }
                }
            }
        }

        res.updates[issueNum] = std::move(upd);
        ++succeeded;
    }

    if (succeeded > 0) {
        res.ok = true;
    } else {
        res.errorMessage = (rateLimited > 0) ? "github_rate_limited" : "network_unavailable";
    }
    return res;
}

FeedbackHistoryStore::RemoteFetchResult fetchStatusesDualInsurance(const std::vector<int>& issueNumbers,
                                                                   bool force) {
    const std::string statusEndpoint = resolveStatusEndpointUrl();
    if (!statusEndpoint.empty()) {
        auto gw = fetchViaGateway(statusEndpoint, issueNumbers, force);
        if (gw.ok) {
            return gw;
        }
        LOG_DEBUG("FeedbackHistoryStore: gateway fetch fallback triggered (force={}, reason={}), falling back to GitHub public API",
                  force ? "true" : "false", gw.errorMessage);
    }
    return fetchViaDirectGitHub(issueNumbers, force);
}

}  // namespace

int FeedbackHistoryStore::extractIssueNumber(int explicitIssueNumber,
                                             const std::string& trackingId,
                                             const std::string& issueUrl) {
    if (explicitIssueNumber > 0 && explicitIssueNumber <= kMaxIssueNumber) {
        return explicitIssueNumber;
    }
    const std::string trimmedId = trimAscii(trackingId);
    if (!trimmedId.empty()) {
        size_t pos = (trimmedId[0] == '#') ? 1u : 0u;
        if (pos < trimmedId.size()) {
            bool allDigits = true;
            for (size_t i = pos; i < trimmedId.size(); ++i) {
                if (trimmedId[i] < '0' || trimmedId[i] > '9') {
                    allDigits = false;
                    break;
                }
            }
            if (allDigits && trimmedId.size() - pos <= 7u) {
                const int parsed = std::atoi(trimmedId.c_str() + pos);
                if (parsed > 0 && parsed <= kMaxIssueNumber) {
                    return parsed;
                }
            }
        }
    }
    const std::string trimmedUrl = trimAscii(issueUrl);
    const size_t marker = trimmedUrl.rfind("/issues/");
    if (marker != std::string::npos) {
        size_t pos = marker + 8u;
        size_t end = pos;
        while (end < trimmedUrl.size() && trimmedUrl[end] >= '0' && trimmedUrl[end] <= '9') {
            ++end;
        }
        if (end > pos && end - pos <= 7u) {
            const int parsed = std::atoi(trimmedUrl.substr(pos, end - pos).c_str());
            if (parsed > 0 && parsed <= kMaxIssueNumber) {
                return parsed;
            }
        }
    }
    return 0;
}

std::string FeedbackHistoryStore::summarizeReplyBody(const std::string& rawBody, size_t maxChars) {
    if (rawBody.empty()) {
        return {};
    }
    std::string text = WinUtils::sanitizeUtf8(rawBody);

    // 1. 剥离 HTML 注释 <!-- ... --> 与三反引号代码块（线性扫描，杜绝正则回溯风险）
    auto stripDelimited = [](std::string& s, std::string_view openTok, std::string_view closeTok, std::string_view repl) {
        size_t pos = 0;
        while ((pos = s.find(openTok, pos)) != std::string::npos) {
            const size_t end = s.find(closeTok, pos + openTok.size());
            if (end == std::string::npos) {
                s.replace(pos, s.size() - pos, repl);
                break;
            }
            s.replace(pos, (end + closeTok.size()) - pos, repl);
            pos += repl.size();
        }
    };
    stripDelimited(text, "<!--", "-->", " ");
    stripDelimited(text, "```", "```", " [code] ");

    try {
        static const std::regex kMdImageRe("!\\[[^\\]]*\\]\\([^)]*\\)");
        static const std::regex kMdLinkRe("\\[([^\\]]+)\\]\\([^)]*\\)");
        static const std::regex kHtmlTagRe("<[^>]+>");
        static const std::regex kHeadingQuoteRe("(^|\\n)[ \\t]*(?:>+|#{1,6})[ \\t]*");

        text = std::regex_replace(text, kMdImageRe, " ");
        text = std::regex_replace(text, kMdLinkRe, "$1");
        text = std::regex_replace(text, kHtmlTagRe, " ");
        text = std::regex_replace(text, kHeadingQuoteRe, " ");
    } catch (...) {
        // 正则异常时安全退化为原文本空白压缩
    }

    // 去除 Markdown 修饰符并将多行空白压缩为单空格
    std::string compact;
    compact.reserve(text.size());
    bool prevSpace = true;
    for (unsigned char ch : text) {
        if (ch == '\r' || ch == '\n' || ch == '\t' || ch == ' ') {
            if (!prevSpace) {
                compact.push_back(' ');
                prevSpace = true;
            }
        } else if (ch == '*' || ch == '`' || ch == '~') {
            continue;
        } else if (ch >= 0x20u) {
            compact.push_back(static_cast<char>(ch));
            prevSpace = false;
        }
    }
    while (!compact.empty() && compact.back() == ' ') {
        compact.pop_back();
    }

    const size_t limit = (std::max<size_t>)(32u, maxChars);
    if (compact.size() > limit) {
        return WinUtils::truncateUtf8Head(compact, limit - 3u) + "...";
    }
    return compact;
}

std::string FeedbackHistoryStore::buildGatewayStatusUrl(const std::string& statusEndpoint,
                                                        const std::vector<int>& issueNumbers,
                                                        bool force) {
    const std::string base = trimAscii(statusEndpoint);
    if (base.empty() || issueNumbers.empty()) {
        return {};
    }

    std::vector<int> batch;
    batch.reserve((std::min)(issueNumbers.size(), kMaxGatewayBatchIds));
    for (int id : issueNumbers) {
        if (id > 0 && id <= kMaxIssueNumber) {
            batch.push_back(id);
            if (batch.size() >= kMaxGatewayBatchIds) {
                break;
            }
        }
    }
    if (batch.empty()) {
        return {};
    }

    std::ostringstream url;
    url << base << ((base.find('?') == std::string::npos) ? "?ids=" : "&ids=");
    for (size_t i = 0; i < batch.size(); ++i) {
        if (i > 0) url << ',';
        url << batch[i];
    }
    if (force) {
        url << "&fresh=1";
    }
    return url.str();
}

bool FeedbackHistoryStore::parseUtcIso8601EpochSeconds(const std::string& isoUtc, int64_t& outEpochSec) {
    outEpochSec = 0;
    const std::string s = trimAscii(isoUtc);
    if (s.size() < 20u) {
        return false;
    }

    auto parseDigits = [&](size_t pos, size_t len, int& outVal) -> bool {
        if (pos + len > s.size()) return false;
        int val = 0;
        for (size_t i = 0; i < len; ++i) {
            const char ch = s[pos + i];
            if (ch < '0' || ch > '9') return false;
            val = val * 10 + (ch - '0');
        }
        outVal = val;
        return true;
    };

    int year = 0, month = 0, day = 0, hour = 0, minute = 0, second = 0;
    if (s[4] != '-' || s[7] != '-' || (s[10] != 'T' && s[10] != 't') || s[13] != ':' || s[16] != ':') {
        return false;
    }
    if (!parseDigits(0, 4, year) || !parseDigits(5, 2, month) || !parseDigits(8, 2, day) ||
        !parseDigits(11, 2, hour) || !parseDigits(14, 2, minute) || !parseDigits(17, 2, second)) {
        return false;
    }
    if (year < 1970 || month < 1 || month > 12 || day < 1 || day > 31 ||
        hour < 0 || hour > 23 || minute < 0 || minute > 59 || second < 0 || second > 60) {
        return false;
    }

    size_t pos = 19u;
    if (pos < s.size() && s[pos] == '.') {
        ++pos;
        const size_t fracStart = pos;
        while (pos < s.size() && s[pos] >= '0' && s[pos] <= '9') {
            ++pos;
        }
        if (pos == fracStart) {
            return false;
        }
    }

    int64_t tzOffsetSec = 0;
    if (pos == s.size() - 1u && (s[pos] == 'Z' || s[pos] == 'z')) {
        tzOffsetSec = 0;
    } else if (pos + 6u == s.size() && (s[pos] == '+' || s[pos] == '-') && s[pos + 3u] == ':') {
        int tzHour = 0, tzMin = 0;
        if (!parseDigits(pos + 1u, 2, tzHour) || !parseDigits(pos + 4u, 2, tzMin) ||
            tzHour < 0 || tzHour > 23 || tzMin < 0 || tzMin > 59) {
            return false;
        }
        const int64_t absOffset = static_cast<int64_t>(tzHour) * 3600 + static_cast<int64_t>(tzMin) * 60;
        tzOffsetSec = (s[pos] == '+') ? absOffset : -absOffset;
    } else {
        return false;
    }

    tm utcTm{};
    utcTm.tm_year = year - 1900;
    utcTm.tm_mon = month - 1;
    utcTm.tm_mday = day;
    utcTm.tm_hour = hour;
    utcTm.tm_min = minute;
    utcTm.tm_sec = (second == 60) ? 59 : second;
    utcTm.tm_isdst = 0;

    tm normalizedTm = utcTm;
    const __time64_t epoch = _mkgmtime64(&normalizedTm);
    if (epoch < 0 ||
        normalizedTm.tm_year != utcTm.tm_year ||
        normalizedTm.tm_mon != utcTm.tm_mon ||
        normalizedTm.tm_mday != utcTm.tm_mday) {
        return false;
    }

    outEpochSec = static_cast<int64_t>(epoch) - tzOffsetSec;
    return outEpochSec >= 0;
}

bool FeedbackHistoryStore::isGatewaySnapshotStaleForForcedRefresh(const std::string& checkedAtIso,
                                                                  int64_t nowEpochSec,
                                                                  int64_t maxAgeSeconds) {
    int64_t checkedEpochSec = 0;
    if (!parseUtcIso8601EpochSeconds(checkedAtIso, checkedEpochSec)) {
        return true;
    }
    const int64_t effectiveNow = (nowEpochSec > 0) ? nowEpochSec : currentEpochSeconds();
    const int64_t effectiveMaxAge = (std::max<int64_t>)(0, maxAgeSeconds);
    return (effectiveNow - checkedEpochSec) > effectiveMaxAge;
}

FeedbackHistoryStore::RemoteFetchResult FeedbackHistoryStore::parseGatewayResponsePayload(
    const std::string& body,
    bool force,
    int64_t nowEpochSec) {
    RemoteFetchResult res;
    res.source = "gateway";

    const json parsed = json::parse(body, nullptr, false);
    if (!parsed.is_object() || !parsed.value("ok", false) ||
        !parsed.contains("items") || !parsed["items"].is_object()) {
        res.errorMessage = "gateway_invalid_payload";
        return res;
    }

    if (force) {
        const std::string checkedAt =
            (parsed.contains("checkedAt") && parsed["checkedAt"].is_string())
                ? parsed["checkedAt"].get<std::string>()
                : std::string{};
        if (isGatewaySnapshotStaleForForcedRefresh(checkedAt, nowEpochSec)) {
            res.errorMessage = "gateway_stale_cache";
            return res;
        }
    }

    for (const auto& [key, val] : parsed["items"].items()) {
        if (!val.is_object()) continue;
        const int num = val.value("issueNumber", 0);
        if (num <= 0 || num > kMaxIssueNumber) continue;

        RemoteFeedbackStatusUpdate upd;
        upd.issueNumber = num;
        upd.state = normalizeIssueState(val.value("state", "open"));
        upd.stateReason = val.value("stateReason", std::string{});
        upd.title = WinUtils::sanitizeUtf8(val.value("title", std::string{}));
        upd.issueUrl = buildCanonicalIssueUrl(num, val.value("issueUrl", std::string{}));
        upd.commentsCount = (std::max)(0, val.value("commentsCount", 0));
        upd.updatedAt = val.value("updatedAt", std::string{});
        upd.latestReplyAuthor = WinUtils::sanitizeUtf8(val.value("latestReplyAuthor", std::string{}));
        upd.latestReplyIsMaintainer = val.value("latestReplyIsMaintainer", false);
        upd.latestReplyBody = summarizeReplyBody(val.value("latestReplyBody", std::string{}));
        upd.latestReplyAt = val.value("latestReplyAt", std::string{});
        res.updates[num] = std::move(upd);
    }
    res.ok = true;
    return res;
}

bool FeedbackHistoryStore::recordSubmitted(int issueNumber,
                                           const std::string& trackingId,
                                           const std::string& issueUrl,
                                           const std::string& title,
                                           const std::string& feedbackType,
                                           const std::string& submittedAtIso) {
    const int resolvedNum = extractIssueNumber(issueNumber, trackingId, issueUrl);
    if (resolvedNum <= 0) {
        return false;
    }

    auto& g = storeGlobals();
    std::lock_guard<std::mutex> lock(g.mutex);
    const std::filesystem::path filePath = resolveStoragePathLocked(g);
    StoredHistoryState state = loadStateFromDisk(filePath);

    TrackedFeedbackItem item;
    item.issueNumber = resolvedNum;
    item.trackingId = trimAscii(trackingId).empty() ? ("#" + std::to_string(resolvedNum)) : trimAscii(trackingId);
    item.issueUrl = buildCanonicalIssueUrl(resolvedNum, issueUrl);
    item.title = WinUtils::truncateUtf8Head(WinUtils::sanitizeUtf8(trimAscii(title)), 240u);
    if (item.title.empty()) {
        item.title = item.trackingId;
    }
    item.feedbackType = normalizeFeedbackType(feedbackType);
    item.submittedAt = trimAscii(submittedAtIso).empty() ? formatUtcIso8601(currentEpochSeconds()) : trimAscii(submittedAtIso);
    item.state = "open";
    item.lastSeenState = "open";
    item.hasUnread = false;

    // 按单号去重并置于列表最前
    state.items.erase(
        std::remove_if(state.items.begin(), state.items.end(),
                       [resolvedNum](const TrackedFeedbackItem& existing) {
                           return existing.issueNumber == resolvedNum;
                       }),
        state.items.end());
    state.items.insert(state.items.begin(), std::move(item));
    if (state.items.size() > kMaxStoredItems) {
        state.items.resize(kMaxStoredItems);
    }

    const bool saved = saveStateToDisk(filePath, state);
    if (saved) {
        LOG_INFO("FeedbackHistoryStore: recorded submitted issue #{}", resolvedNum);
    } else {
        LOG_WARN("FeedbackHistoryStore: failed to persist feedback history for issue #{}", resolvedNum);
    }
    return saved;
}

FeedbackHistorySnapshot FeedbackHistoryStore::getHistory() {
    auto& g = storeGlobals();
    std::lock_guard<std::mutex> lock(g.mutex);
    const std::filesystem::path filePath = resolveStoragePathLocked(g);
    StoredHistoryState state = loadStateFromDisk(filePath);

    FeedbackHistorySnapshot snap;
    snap.items = std::move(state.items);
    snap.unreadCount = countUnreadItems(snap.items);
    snap.lastCheckedAt = std::move(state.lastCheckedAt);
    snap.refreshed = false;
    snap.throttled = false;
    snap.source = snap.items.empty() ? "empty" : "cache";
    return snap;
}

FeedbackHistorySnapshot FeedbackHistoryStore::refreshStatuses(bool force) {
    std::vector<int> idsToFetch;
    RemoteFetcherFn customFetcher;
    FeedbackHistorySnapshot earlySnap;
    bool needNetwork = false;

    {
        auto& g = storeGlobals();
        std::lock_guard<std::mutex> lock(g.mutex);
        const std::filesystem::path filePath = resolveStoragePathLocked(g);
        StoredHistoryState state = loadStateFromDisk(filePath);

        if (state.items.empty()) {
            earlySnap.source = "empty";
            earlySnap.lastCheckedAt = state.lastCheckedAt;
            return earlySnap;
        }

        const int64_t nowSec = currentEpochSeconds();
        if (!force && state.lastCheckedEpochSec > 0 &&
            (nowSec - state.lastCheckedEpochSec) < kRefreshCooldownSeconds) {
            earlySnap.items = std::move(state.items);
            earlySnap.unreadCount = countUnreadItems(earlySnap.items);
            earlySnap.lastCheckedAt = std::move(state.lastCheckedAt);
            earlySnap.refreshed = false;
            earlySnap.throttled = true;
            earlySnap.source = "cache";
            return earlySnap;
        }

        idsToFetch.reserve((std::min)(state.items.size(), kMaxGatewayBatchIds));
        for (const auto& item : state.items) {
            if (item.issueNumber > 0) {
                idsToFetch.push_back(item.issueNumber);
                if (idsToFetch.size() >= kMaxGatewayBatchIds) {
                    break;
                }
            }
        }
        customFetcher = g.remoteFetcherOverride;
        needNetwork = !idsToFetch.empty();
    }

    if (!needNetwork) {
        return getHistory();
    }

    const RemoteFetchResult fetched = customFetcher
        ? customFetcher(idsToFetch)
        : fetchStatusesDualInsurance(idsToFetch, force);

    auto& g = storeGlobals();
    std::lock_guard<std::mutex> lock(g.mutex);
    const std::filesystem::path filePath = resolveStoragePathLocked(g);
    StoredHistoryState state = loadStateFromDisk(filePath);

    FeedbackHistorySnapshot snap;
    if (!fetched.ok) {
        snap.items = std::move(state.items);
        snap.unreadCount = countUnreadItems(snap.items);
        snap.lastCheckedAt = std::move(state.lastCheckedAt);
        snap.refreshed = false;
        snap.throttled = false;
        snap.source = "error";
        snap.errorMessage = fetched.errorMessage;
        return snap;
    }

    for (auto& item : state.items) {
        const auto it = fetched.updates.find(item.issueNumber);
        if (it == fetched.updates.end()) {
            continue;
        }
        const auto& upd = it->second;
        item.state = normalizeIssueState(upd.state);
        item.stateReason = upd.stateReason;
        if (!upd.title.empty()) {
            item.title = WinUtils::truncateUtf8Head(upd.title, 240u);
        }
        if (!upd.issueUrl.empty()) {
            item.issueUrl = buildCanonicalIssueUrl(item.issueNumber, upd.issueUrl);
        }
        item.commentsCount = (std::max)(0, upd.commentsCount);
        if (!upd.updatedAt.empty()) {
            item.updatedAt = upd.updatedAt;
        }
        if (!upd.latestReplyBody.empty()) {
            item.latestReplyAuthor = upd.latestReplyAuthor;
            item.latestReplyIsMaintainer = upd.latestReplyIsMaintainer;
            item.latestReplyBody = upd.latestReplyBody;
            item.latestReplyAt = upd.latestReplyAt;
        }
        item.hasUnread = computeItemHasUnread(item);
    }

    const int64_t nowSec = currentEpochSeconds();
    state.lastCheckedEpochSec = nowSec;
    state.lastCheckedAt = formatUtcIso8601(nowSec);
    (void)saveStateToDisk(filePath, state);

    snap.items = std::move(state.items);
    snap.unreadCount = countUnreadItems(snap.items);
    snap.lastCheckedAt = std::move(state.lastCheckedAt);
    snap.refreshed = true;
    snap.throttled = false;
    snap.source = fetched.source.empty() ? "gateway" : fetched.source;
    return snap;
}

FeedbackHistorySnapshot FeedbackHistoryStore::markRead(int issueNumber) {
    auto& g = storeGlobals();
    std::lock_guard<std::mutex> lock(g.mutex);
    const std::filesystem::path filePath = resolveStoragePathLocked(g);
    StoredHistoryState state = loadStateFromDisk(filePath);

    bool changed = false;
    for (auto& item : state.items) {
        if (issueNumber > 0 && item.issueNumber != issueNumber) {
            continue;
        }
        if (item.hasUnread ||
            item.lastSeenCommentsCount != item.commentsCount ||
            item.lastSeenState != item.state ||
            item.lastSeenReplyAt != item.latestReplyAt) {
            item.lastSeenCommentsCount = item.commentsCount;
            item.lastSeenState = item.state;
            item.lastSeenReplyAt = item.latestReplyAt;
            item.hasUnread = false;
            changed = true;
        }
    }
    if (changed) {
        (void)saveStateToDisk(filePath, state);
    }

    FeedbackHistorySnapshot snap;
    snap.items = std::move(state.items);
    snap.unreadCount = countUnreadItems(snap.items);
    snap.lastCheckedAt = std::move(state.lastCheckedAt);
    snap.source = snap.items.empty() ? "empty" : "cache";
    return snap;
}

FeedbackHistorySnapshot FeedbackHistoryStore::clearHistory(int issueNumber) {
    auto& g = storeGlobals();
    std::lock_guard<std::mutex> lock(g.mutex);
    const std::filesystem::path filePath = resolveStoragePathLocked(g);
    StoredHistoryState state = loadStateFromDisk(filePath);

    if (issueNumber > 0) {
        state.items.erase(
            std::remove_if(state.items.begin(), state.items.end(),
                           [issueNumber](const TrackedFeedbackItem& item) {
                               return item.issueNumber == issueNumber;
                           }),
            state.items.end());
    } else {
        state.items.clear();
        state.lastCheckedAt.clear();
        state.lastCheckedEpochSec = 0;
    }

    (void)saveStateToDisk(filePath, state);

    FeedbackHistorySnapshot snap;
    snap.items = std::move(state.items);
    snap.unreadCount = countUnreadItems(snap.items);
    snap.lastCheckedAt = std::move(state.lastCheckedAt);
    snap.source = snap.items.empty() ? "empty" : "cache";
    return snap;
}

json FeedbackHistoryStore::itemToJson(const TrackedFeedbackItem& item) {
    return {
        {"issueNumber", item.issueNumber},
        {"trackingId", item.trackingId},
        {"issueUrl", item.issueUrl},
        {"title", item.title},
        {"feedbackType", item.feedbackType},
        {"submittedAt", item.submittedAt},
        {"state", item.state},
        {"stateReason", item.stateReason},
        {"commentsCount", item.commentsCount},
        {"updatedAt", item.updatedAt},
        {"latestReplyAuthor", item.latestReplyAuthor},
        {"latestReplyIsMaintainer", item.latestReplyIsMaintainer},
        {"latestReplyBody", item.latestReplyBody},
        {"latestReplyAt", item.latestReplyAt},
        {"lastSeenCommentsCount", item.lastSeenCommentsCount},
        {"lastSeenState", item.lastSeenState},
        {"lastSeenReplyAt", item.lastSeenReplyAt},
        {"hasUnread", item.hasUnread}
    };
}

json FeedbackHistoryStore::toJson(const FeedbackHistorySnapshot& snapshot) {
    json arr = json::array();
    for (const auto& item : snapshot.items) {
        arr.push_back(itemToJson(item));
    }
    return {
        {"ok", snapshot.source != "error"},
        {"items", std::move(arr)},
        {"unreadCount", snapshot.unreadCount},
        {"lastCheckedAt", snapshot.lastCheckedAt},
        {"refreshed", snapshot.refreshed},
        {"throttled", snapshot.throttled},
        {"source", snapshot.source},
        {"errorMessage", snapshot.errorMessage}
    };
}

void FeedbackHistoryStore::setStoragePathForTesting(const std::filesystem::path& pathOverride) {
    auto& g = storeGlobals();
    std::lock_guard<std::mutex> lock(g.mutex);
    g.storagePathOverride = pathOverride;
}

void FeedbackHistoryStore::setRemoteFetcherForTesting(RemoteFetcherFn fetcher) {
    auto& g = storeGlobals();
    std::lock_guard<std::mutex> lock(g.mutex);
    g.remoteFetcherOverride = std::move(fetcher);
}

}  // namespace tools3000::core
