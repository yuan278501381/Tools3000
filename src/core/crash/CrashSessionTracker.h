#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CrashSessionTracker.h — 上一会话临终日志面包屑哨兵 + 纯只读 WER 事件日志回捞器
//
// 职责 (高内聚、Header-Only、零外部依赖、原生兼容 Win10/Win11 x64 & ARM64):
//   1. 维护 crashes/running.lock 进程级运行哨兵（仅在主实例拿稳单实例互斥锁之后启用）：
//      - 启动早期（Logger::initialize 冲刷 tools3000.log 之前）若检测到旧 running.lock 残留，
//        判定上一会话为非正常退出（含绕过 UEF 的 __fastfail / 0xC0000409 / 驱动闪退 / 强杀），
//        立即截取现有 logs/tools3000.log 最后 ~32 KB（最多 200 行，按 UTF-8 完整行边界截断）
//        原子落盘至 crashes/last_unclean_tail.log；
//      - 优雅退出路径（释放单实例互斥锁前）校验 PID 归属后安全删除 running.lock，
//        彻底杜绝二次唤起实例或并发交接误删运行中主实例的锁文件。
//   2. 提供 crashes/last_unclean_tail.log 的 7 天有效期 / 16 KB 上限回捞读取与 UTF-16LE/UTF-8
//      崩溃报告统一解码器。
//   3. 提供受时间窗（24h）、扫描条数上限（200 条）、命中上限（3 条）与耗时预算（250ms）四重
//      保护的纯只读 Windows Application Event Log 查询（EventID 1000 Application Error /
//      EventID 1001 Windows Error Reporting），严格仅提取 Tools3000 套件进程的白名单脱敏摘要
//      （绝不泄露用户目录路径、Attached files 或任何无关软件事件）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_CRASH_CRASHSESSIONTRACKER_H
#define TOOLS3000_CORE_CRASH_CRASHSESSIONTRACKER_H

#include "core/utils/WinUtils.h"

#include <windows.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <deque>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <optional>
#include <sstream>
#include <string>
#include <string_view>
#include <system_error>
#include <vector>

#ifndef EVENTLOG_SEQUENTIAL_READ
#define EVENTLOG_SEQUENTIAL_READ 0x0001
#endif
#ifndef EVENTLOG_BACKWARDS_READ
#define EVENTLOG_BACKWARDS_READ 0x0008
#endif

namespace tools3000::core {

struct SessionStartupReport {
    bool detectedUncleanShutdown = false;
    bool snapshotWritten = false;
    uint32_t previousPid = 0;
    std::string previousVersion;
    std::string previousStartedAtUtc;
    size_t snapshotBytes = 0;
    size_t snapshotLines = 0;
};

struct WerCrashEventSummary {
    uint32_t eventId = 0;
    std::string source;
    std::string timestampUtc;
    std::string eventName;
    std::string processName;
    std::string processVersion;
    std::string faultModule;
    std::string faultModuleVersion;
    std::string exceptionCode;
    std::string faultOffset;
    std::string bucketId;
};

class CrashSessionTracker {
public:
    static constexpr const wchar_t* kRunningLockFileName = L"running.lock";
    static constexpr const wchar_t* kLastUncleanTailFileName = L"last_unclean_tail.log";
    static constexpr const char* kBreadcrumbHeaderLine =
        "=== Tools3000 Previous Unclean Session Breadcrumb ===";
    static constexpr const char* kBreadcrumbLogMarker =
        "--- Last Log Tail (up to 32 KB / 200 lines) ---";

    static constexpr size_t kDefaultSnapshotMaxBytes = 32u * 1024u;
    static constexpr size_t kDefaultSnapshotMaxLines = 200u;
    static constexpr size_t kDefaultFeedbackTailMaxBytes = 16u * 1024u;
    static constexpr int kDefaultBreadcrumbMaxAgeHours = 24 * 7;

    /// 将 UTC Epoch 秒格式化为 ISO-8601 字符串 (YYYY-MM-DDTHH:MM:SSZ)
    static std::string formatEpochSecUtc(uint64_t epochSec) {
        const time_t t = static_cast<time_t>(epochSec);
        tm utcTm{};
        if (gmtime_s(&utcTm, &t) != 0) {
            return "unknown";
        }
        char buf[32]{};
        std::snprintf(
            buf, sizeof(buf), "%04d-%02d-%02dT%02d:%02d:%02dZ",
            utcTm.tm_year + 1900, utcTm.tm_mon + 1, utcTm.tm_mday,
            utcTm.tm_hour, utcTm.tm_min, utcTm.tm_sec);
        return std::string(buf);
    }

    static std::string formatCurrentUtc() {
        const auto now = std::time(nullptr);
        return formatEpochSecUtc(now > 0 ? static_cast<uint64_t>(now) : 0ull);
    }

    /// 统一解码崩溃报告文本文件（兼容 CrashHandler.h 写入的无 BOM/带 BOM UTF-16LE 与 UTF-8）
    static std::string decodeCrashReportBytesToUtf8(std::string_view rawBytes) {
        if (rawBytes.empty()) {
            return {};
        }

        // 1. UTF-8 BOM
        if (rawBytes.size() >= 3 &&
            static_cast<unsigned char>(rawBytes[0]) == 0xEFu &&
            static_cast<unsigned char>(rawBytes[1]) == 0xBBu &&
            static_cast<unsigned char>(rawBytes[2]) == 0xBFu) {
            return WinUtils::sanitizeUtf8(rawBytes.substr(3));
        }

        // 2. UTF-16LE（带 BOM 或无 BOM 启发式判定：偶数长度且奇数高字节 NUL 占比显著）
        bool isUtf16Le = false;
        size_t offset = 0;
        if (rawBytes.size() >= 2 &&
            static_cast<unsigned char>(rawBytes[0]) == 0xFFu &&
            static_cast<unsigned char>(rawBytes[1]) == 0xFEu) {
            isUtf16Le = true;
            offset = 2;
        } else if (rawBytes.size() >= 4 && (rawBytes.size() % 2u) == 0u) {
            const size_t sampleBytes = (std::min<size_t>)(rawBytes.size(), 512u);
            size_t oddNuls = 0;
            size_t pairs = 0;
            for (size_t i = 0; i + 1 < sampleBytes; i += 2) {
                ++pairs;
                if (rawBytes[i + 1] == '\0') {
                    ++oddNuls;
                }
            }
            if (pairs >= 2 && (oddNuls * 4u) >= pairs) {
                isUtf16Le = true;
            }
        }

        if (isUtf16Le) {
            const size_t wlen = (rawBytes.size() - offset) / sizeof(wchar_t);
            if (wlen == 0) {
                return {};
            }
            std::wstring wide(wlen, L'\0');
            std::memcpy(wide.data(), rawBytes.data() + offset, wlen * sizeof(wchar_t));
            while (!wide.empty() && wide.back() == L'\0') {
                wide.pop_back();
            }
            return WinUtils::sanitizeUtf8(WinUtils::wstringToUtf8(wide));
        }

        return WinUtils::sanitizeUtf8(rawBytes);
    }

    /// 从日志文件尾部只读提取最多 maxBytes 字节且不超过 maxLines 行的完整 UTF-8 行集合
    static std::string extractTailLinesUtf8Bounded(
        const std::filesystem::path& logFilePath,
        size_t maxBytes = kDefaultSnapshotMaxBytes,
        size_t maxLines = kDefaultSnapshotMaxLines,
        size_t* outLineCount = nullptr) {
        if (outLineCount) *outLineCount = 0;
        if (logFilePath.empty() || maxBytes == 0 || maxLines == 0) {
            return {};
        }

        WIN32_FILE_ATTRIBUTE_DATA fad{};
        if (!GetFileAttributesExW(logFilePath.c_str(), GetFileExInfoStandard, &fad) ||
            (fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
            (fad.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
            return {};
        }

        HANDLE h = CreateFileW(
            logFilePath.c_str(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            nullptr);
        if (h == INVALID_HANDLE_VALUE) {
            return {};
        }

        LARGE_INTEGER fileSize{};
        std::string raw;
        bool truncatedFromHead = false;
        if (GetFileSizeEx(h, &fileSize) && fileSize.QuadPart > 0) {
            const uint64_t total = static_cast<uint64_t>(fileSize.QuadPart);
            // 预留额外窗口余量，确保丢弃截断首行后仍可装满 maxBytes
            const uint64_t readWindow = (std::min<uint64_t>)(
                total,
                static_cast<uint64_t>(maxBytes) + 8192ull);
            truncatedFromHead = (total > readWindow);
            LARGE_INTEGER pos{};
            pos.QuadPart = static_cast<LONGLONG>(total - readWindow);
            if (SetFilePointerEx(h, pos, nullptr, FILE_BEGIN)) {
                raw.resize(static_cast<size_t>(readWindow));
                DWORD got = 0;
                if (ReadFile(h, raw.data(), static_cast<DWORD>(readWindow), &got, nullptr)) {
                    raw.resize(got);
                } else {
                    raw.clear();
                }
            }
        }
        CloseHandle(h);
        if (raw.empty()) {
            return {};
        }

        size_t start = 0;
        if (truncatedFromHead) {
            const size_t firstNl = raw.find('\n');
            if (firstNl != std::string::npos && firstNl + 1 < raw.size()) {
                start = firstNl + 1;
            }
        }

        std::deque<std::string> lines;
        while (start < raw.size()) {
            size_t nl = raw.find('\n', start);
            if (nl == std::string::npos) nl = raw.size();
            std::string line = raw.substr(start, nl - start);
            if (!line.empty() && line.back() == '\r') {
                line.pop_back();
            }
            lines.push_back(WinUtils::sanitizeUtf8(line));
            if (lines.size() > maxLines) {
                lines.pop_front();
            }
            start = nl + 1;
        }

        // 从尾向前按字节上限严格收敛，确保按完整 UTF-8 行边界截断
        std::deque<std::string> kept;
        size_t totalBytes = 0;
        for (auto it = lines.rbegin(); it != lines.rend(); ++it) {
            const std::string& line = *it;
            const size_t sepCost = kept.empty() ? 0u : 1u;
            if (totalBytes + sepCost + line.size() <= maxBytes) {
                kept.push_front(line);
                totalBytes += sepCost + line.size();
            } else {
                if (kept.empty() && maxBytes > 0) {
                    // 单行本身即超过 maxBytes 时保留其合法 UTF-8 尾部
                    kept.push_front(WinUtils::truncateUtf8Tail(line, maxBytes, false));
                }
                break;
            }
        }

        if (outLineCount) *outLineCount = kept.size();

        std::string out;
        out.reserve(totalBytes + 1u);
        for (size_t i = 0; i < kept.size(); ++i) {
            if (i > 0) out.push_back('\n');
            out.append(kept[i]);
        }
        return out;
    }

    /// 进程启动早期挂接（必须在拿到单实例互斥锁之后、Logger::initialize 写入新日志之前调用）
    static SessionStartupReport onProcessStartup(
        const std::filesystem::path& crashesDir,
        const std::filesystem::path& mainLogPath,
        uint32_t currentPid,
        std::string_view currentVersion,
        bool armProcessShutdownGuard = true,
        size_t maxSnapshotBytes = kDefaultSnapshotMaxBytes,
        size_t maxSnapshotLines = kDefaultSnapshotMaxLines) {
        SessionStartupReport report{};
        if (crashesDir.empty()) {
            return report;
        }

        std::error_code ec;
        std::filesystem::create_directories(crashesDir, ec);
        const std::filesystem::path lockPath = crashesDir / kRunningLockFileName;
        const std::filesystem::path tailPath = crashesDir / kLastUncleanTailFileName;

        // 1. 检测上一会话是否遗留 running.lock（判定非正常退出）
        WIN32_FILE_ATTRIBUTE_DATA lockFad{};
        const bool lockExists =
            GetFileAttributesExW(lockPath.c_str(), GetFileExInfoStandard, &lockFad) != FALSE &&
            (lockFad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0 &&
            (lockFad.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0;

        if (lockExists) {
            report.detectedUncleanShutdown = true;
            parseLockMetadata(lockPath, report.previousPid, report.previousVersion, report.previousStartedAtUtc);

            size_t tailLines = 0;
            const std::string tailContent = extractTailLinesUtf8Bounded(
                mainLogPath, maxSnapshotBytes, maxSnapshotLines, &tailLines);

            std::ostringstream oss;
            oss << kBreadcrumbHeaderLine << '\n'
                << "CapturedAtUtc: " << formatCurrentUtc() << '\n'
                << "PreviousPid: " << report.previousPid << '\n'
                << "PreviousVersion: " << (report.previousVersion.empty() ? "unknown" : report.previousVersion) << '\n'
                << "PreviousStartedAtUtc: " << (report.previousStartedAtUtc.empty() ? "unknown" : report.previousStartedAtUtc) << '\n'
                << "CurrentPid: " << currentPid << '\n'
                << "CurrentVersion: " << (currentVersion.empty() ? "unknown" : std::string(currentVersion)) << '\n'
                << kBreadcrumbLogMarker << '\n';
            if (!tailContent.empty()) {
                oss << tailContent << '\n';
            } else {
                oss << "(previous tools3000.log was empty or unavailable)\n";
            }

            const std::string snapshot = WinUtils::sanitizeUtf8(oss.str());
            if (WinUtils::atomicWriteFileWithFlush(tailPath.wstring(), snapshot)) {
                report.snapshotWritten = true;
                report.snapshotBytes = snapshot.size();
                report.snapshotLines = tailLines;
            }
        }

        // 2. 写入当前会话 running.lock 哨兵（若上次是正常退出，严禁删除已有 last_unclean_tail.log，保留 7 天取证窗口）
        const nlohmann::json lockDoc = {
            {"pid", currentPid},
            {"version", std::string(currentVersion)},
            {"startedAtUtc", formatCurrentUtc()}
        };
        (void)WinUtils::atomicWriteFileWithFlush(
            lockPath.wstring(),
            lockDoc.dump(2, ' ', false, nlohmann::json::error_handler_t::replace) + "\n");

        if (armProcessShutdownGuard) {
            std::lock_guard<std::mutex> lock(guardMutex());
            s_armed = true;
            s_armedCrashesDir = crashesDir;
            s_armedPid = currentPid;
        }
        return report;
    }

    /// 优雅退出清理 running.lock（严格校验 PID 归属，绝不误删其他存活主实例的锁文件）
    static bool markCleanShutdown(const std::filesystem::path& crashesDir, uint32_t expectedPid) {
        if (crashesDir.empty()) {
            return false;
        }
        const std::filesystem::path lockPath = crashesDir / kRunningLockFileName;
        WIN32_FILE_ATTRIBUTE_DATA fad{};
        if (!GetFileAttributesExW(lockPath.c_str(), GetFileExInfoStandard, &fad) ||
            (fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
            (fad.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
            return true;
        }

        uint32_t ownerPid = 0;
        std::string ignoredVer;
        std::string ignoredStart;
        if (parseLockMetadata(lockPath, ownerPid, ignoredVer, ignoredStart) &&
            ownerPid != 0 && expectedPid != 0 && ownerPid != expectedPid) {
            return false;
        }

        std::error_code ec;
        std::filesystem::remove(lockPath, ec);
        return !ec;
    }

    /// 仅在当前进程已通过 onProcessStartup 武装时清理本进程 running.lock（未抢到单实例锁的实例为纯 No-Op）
    static void markCleanShutdownIfArmed() {
        std::filesystem::path dir;
        uint32_t pid = 0;
        {
            std::lock_guard<std::mutex> lock(guardMutex());
            if (!s_armed) {
                return;
            }
            s_armed = false;
            dir = s_armedCrashesDir;
            pid = s_armedPid;
            s_armedCrashesDir.clear();
            s_armedPid = 0;
        }
        (void)markCleanShutdown(dir, pid);
    }

    /// 读取 7 天内有效的上一会话临终日志面包屑（严格 <= maxBytes，优先保留头部元数据 + 尾部最新日志行）
    static std::string readRecentUncleanSessionTailUtf8(
        const std::filesystem::path& crashesDir,
        size_t maxBytes = kDefaultFeedbackTailMaxBytes,
        std::chrono::hours maxAge = std::chrono::hours(kDefaultBreadcrumbMaxAgeHours)) {
        if (crashesDir.empty() || maxBytes == 0) {
            return {};
        }
        const std::filesystem::path tailPath = crashesDir / kLastUncleanTailFileName;
        WIN32_FILE_ATTRIBUTE_DATA fad{};
        if (!GetFileAttributesExW(tailPath.c_str(), GetFileExInfoStandard, &fad) ||
            (fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
            (fad.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
            return {};
        }

        std::error_code ec;
        const auto mtime = std::filesystem::last_write_time(tailPath, ec);
        if (ec) {
            return {};
        }
        const auto now = std::filesystem::file_time_type::clock::now();
        if (now > mtime && (now - mtime) > maxAge) {
            return {};
        }

        std::ifstream ifs(tailPath, std::ios::binary);
        if (!ifs) {
            return {};
        }
        constexpr size_t kMaxReadBytes = 64u * 1024u;
        std::string raw(kMaxReadBytes, '\0');
        ifs.read(raw.data(), static_cast<std::streamsize>(raw.size()));
        raw.resize(static_cast<size_t>(ifs.gcount()));
        if (raw.empty()) {
            return {};
        }

        std::string cleaned = WinUtils::sanitizeUtf8(raw);
        if (cleaned.size() <= maxBytes) {
            return cleaned;
        }

        // 超出 maxBytes（例如 32 KB 快照被回捞至 16 KB 上限）时：保留结构化元数据头 + 临终尾部最新完整行
        const size_t markerPos = cleaned.find(kBreadcrumbLogMarker);
        if (markerPos != std::string::npos) {
            size_t headerEnd = cleaned.find('\n', markerPos);
            if (headerEnd != std::string::npos && headerEnd + 1 < cleaned.size()) {
                ++headerEnd;
                const std::string header = cleaned.substr(0, headerEnd);
                const std::string body = cleaned.substr(headerEnd);
                const std::string elided = "...(earlier lines truncated to fit 16 KB diagnostic budget)...\n";
                if (header.size() + elided.size() + 64u < maxBytes) {
                    const size_t tailBudget = maxBytes - header.size() - elided.size();
                    const std::string tail = WinUtils::truncateUtf8Tail(body, tailBudget, /*alignToLineStart=*/true);
                    return header + elided + tail;
                }
            }
        }
        return WinUtils::truncateUtf8Tail(cleaned, maxBytes, /*alignToLineStart=*/true);
    }

private:
    static bool parseLockMetadata(
        const std::filesystem::path& lockPath,
        uint32_t& outPid,
        std::string& outVersion,
        std::string& outStartedAtUtc) {
        outPid = 0;
        outVersion.clear();
        outStartedAtUtc.clear();

        std::ifstream ifs(lockPath, std::ios::binary);
        if (!ifs) return false;
        std::string raw(4096u, '\0');
        ifs.read(raw.data(), static_cast<std::streamsize>(raw.size()));
        raw.resize(static_cast<size_t>(ifs.gcount()));
        if (raw.empty()) return false;

        const nlohmann::json doc = nlohmann::json::parse(raw, nullptr, false);
        if (!doc.is_object()) return false;
        if (doc.contains("pid") && doc["pid"].is_number_unsigned()) {
            outPid = doc["pid"].get<uint32_t>();
        } else if (doc.contains("pid") && doc["pid"].is_number_integer()) {
            const int64_t v = doc["pid"].get<int64_t>();
            if (v > 0) outPid = static_cast<uint32_t>(v);
        }
        if (doc.contains("version") && doc["version"].is_string()) {
            outVersion = WinUtils::sanitizeUtf8(doc["version"].get<std::string>());
        }
        if (doc.contains("startedAtUtc") && doc["startedAtUtc"].is_string()) {
            outStartedAtUtc = WinUtils::sanitizeUtf8(doc["startedAtUtc"].get<std::string>());
        }
        return true;
    }

    static std::mutex& guardMutex() {
        static std::mutex s_mtx;
        return s_mtx;
    }

    static inline bool s_armed = false;
    static inline std::filesystem::path s_armedCrashesDir{};
    static inline uint32_t s_armedPid = 0;
};

// ─────────────────────────────────────────────────────────────────────────────
// WerEventLogCollector — 纯只读本机 Windows Application Event Log 摘要采集器
//
// 安全与性能不变量:
//   - 仅读 Application 日志，标准用户零提权要求；
//   - 动态加载 advapi32.dll，原生兼容 Win10/Win11 x64 & ARM64；
//   - 仅筛选 Source=Application Error (EventID 1000) 与 Windows Error Reporting (EventID 1001)；
//   - 严格仅匹配 Tools3000 套件进程，绝不收集第三方应用事件；
//   - 仅提取白名单结构化字段并对进程/模块名剥离全部目录路径，彻底忽略 Attached files 等路径字段；
//   - 倒序扫描 + 四重硬熔断：24 小时窗口 / 最多扫 200 条 / 最多保留 3 条 / 250ms 超时预算。
// ─────────────────────────────────────────────────────────────────────────────
class WerEventLogCollector {
public:
    static constexpr uint32_t kDefaultMaxAgeSeconds = 24u * 3600u;
    static constexpr size_t kDefaultMaxRecordsToScan = 200u;
    static constexpr size_t kDefaultMaxMatches = 3u;
    static constexpr uint32_t kDefaultTimeBudgetMs = 250u;

    /// 从任意可能包含目录的路径或字符串中提取安全文件名令牌（剥离全部目录段，过滤控制字符）
    static std::string extractSafeFileNameToken(std::string_view raw) {
        size_t start = 0;
        while (start < raw.size() && (raw[start] == ' ' || raw[start] == '\t' || raw[start] == '"')) {
            ++start;
        }
        size_t end = raw.size();
        while (end > start && (raw[end - 1] == ' ' || raw[end - 1] == '\t' || raw[end - 1] == '"' ||
                               raw[end - 1] == '\r' || raw[end - 1] == '\n')) {
            --end;
        }
        std::string_view trimmed = raw.substr(start, end - start);
        const size_t slash = trimmed.find_last_of("\\/");
        if (slash != std::string_view::npos) {
            trimmed.remove_prefix(slash + 1);
        }
        std::string out;
        out.reserve((std::min<size_t>)(trimmed.size(), 96u));
        for (unsigned char c : trimmed) {
            if (c < 0x20u || c == 0x7Fu || c == '|' || c == '\r' || c == '\n') continue;
            out.push_back(static_cast<char>(c));
            if (out.size() >= 96u) break;
        }
        return WinUtils::sanitizeUtf8(out);
    }

    /// 清洗版本/事件名/Bucket 等短标识符（杜绝注入路径或换行）
    static std::string sanitizeShortField(std::string_view raw, size_t maxLen = 48u) {
        std::string out;
        out.reserve((std::min<size_t>)(raw.size(), maxLen));
        for (unsigned char c : raw) {
            if (c == '\\' || c == '/' || c == ':' || c == '@') continue;
            if ((c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') ||
                c == '.' || c == '_' || c == '-' || c == '+') {
                out.push_back(static_cast<char>(c));
                if (out.size() >= maxLen) break;
            }
        }
        return out;
    }

    /// 归一化十六进制异常码或偏移地址（仅保留合法十六进制字符，可选补齐 0x 前缀）
    static std::string normalizeHexToken(std::string_view raw, bool add0xPrefix) {
        size_t start = 0;
        while (start < raw.size() && (raw[start] == ' ' || raw[start] == '\t')) ++start;
        std::string_view sv = raw.substr(start);
        if (sv.size() >= 2 && sv[0] == '0' && (sv[1] == 'x' || sv[1] == 'X')) {
            sv.remove_prefix(2);
        }
        std::string digits;
        digits.reserve((std::min<size_t>)(sv.size(), 20u));
        for (unsigned char c : sv) {
            if ((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) {
                digits.push_back(static_cast<char>(c));
            } else if (c >= 'A' && c <= 'F') {
                digits.push_back(static_cast<char>(c - 'A' + 'a'));
            } else {
                break;
            }
            if (digits.size() >= 16u) break;
        }
        if (digits.empty()) return {};
        return add0xPrefix ? ("0x" + digits) : digits;
    }

    /// 严格判定进程名是否属于 Tools3000 套件进程（绝不匹配其他无关软件）
    static bool isTools3000EventProcessName(std::string_view rawNameOrPath) noexcept {
        const std::string leaf = WinUtils::toLower(extractSafeFileNameToken(rawNameOrPath));
        if (leaf.empty()) return false;
        if (leaf == "tools3000" || leaf == "tools3000.exe") {
            return true;
        }
        constexpr std::string_view kPrefix = "tools3000_";
        constexpr std::string_view kSuffix = ".exe";
        if (leaf.size() > kPrefix.size() + kSuffix.size() &&
            leaf.rfind(kPrefix, 0) == 0 &&
            leaf.compare(leaf.size() - kSuffix.size(), kSuffix.size(), kSuffix) == 0) {
            return true;
        }
        return false;
    }

    /// 纯函数：解析 Windows Application Error (EventID 1000) 插入字符串数组
    /// 标准索引: [0]=AppName [1]=AppVer [3]=ModName [4]=ModVer [6]=ExceptionCode [7]=FaultOffset
    /// 刻意跳过 [10]=AppPath / [11]=ModPath，彻底阻断用户目录路径泄漏
    static std::optional<WerCrashEventSummary> parseApplicationErrorEvent1000(
        uint64_t timeGeneratedSec,
        const std::vector<std::string>& strings) {
        if (strings.size() < 7u) {
            return std::nullopt;
        }
        if (!isTools3000EventProcessName(strings[0])) {
            return std::nullopt;
        }

        WerCrashEventSummary item{};
        item.eventId = 1000u;
        item.source = "Application Error";
        item.timestampUtc = CrashSessionTracker::formatEpochSecUtc(timeGeneratedSec);
        item.processName = extractSafeFileNameToken(strings[0]);
        item.processVersion = sanitizeShortField(strings[1], 32u);
        item.faultModule = extractSafeFileNameToken(strings[3]);
        item.faultModuleVersion = sanitizeShortField(strings[4], 32u);
        item.exceptionCode = normalizeHexToken(strings[6], true);
        if (strings.size() >= 8u) {
            item.faultOffset = normalizeHexToken(strings[7], true);
        }
        return item;
    }

    /// 纯函数：解析 Windows Error Reporting (EventID 1001) 插入字符串数组
    /// 标准索引: [0]=BucketId [2]=EventName [5]=P1(AppName) [6]=P2(AppVer) [8]=P4(ModName)
    ///          [9]=P5(ModVer) [11]=P7(ExceptionCode) [12]=P8(FaultOffset)
    /// 刻意忽略 [13+]（包含 Attached files / Analysis symbol 等用户隐私路径）
    static std::optional<WerCrashEventSummary> parseWerReportEvent1001(
        uint64_t timeGeneratedSec,
        const std::vector<std::string>& strings) {
        if (strings.size() < 6u) {
            return std::nullopt;
        }
        if (!isTools3000EventProcessName(strings[5])) {
            return std::nullopt;
        }

        WerCrashEventSummary item{};
        item.eventId = 1001u;
        item.source = "Windows Error Reporting";
        item.timestampUtc = CrashSessionTracker::formatEpochSecUtc(timeGeneratedSec);
        item.bucketId = sanitizeShortField(strings[0], 32u);
        item.eventName = sanitizeShortField(strings[2], 32u);
        item.processName = extractSafeFileNameToken(strings[5]);
        if (strings.size() >= 7u) item.processVersion = sanitizeShortField(strings[6], 32u);
        if (strings.size() >= 9u) item.faultModule = extractSafeFileNameToken(strings[8]);
        if (strings.size() >= 10u) item.faultModuleVersion = sanitizeShortField(strings[9], 32u);
        if (strings.size() >= 12u) item.exceptionCode = normalizeHexToken(strings[11], true);
        if (strings.size() >= 13u) item.faultOffset = normalizeHexToken(strings[12], true);
        return item;
    }

    /// 将提取的 WER 崩溃事件格式化为高信息密度无隐私文本摘要
    static std::string formatCrashSummaries(const std::vector<WerCrashEventSummary>& events) {
        if (events.empty()) {
            return {};
        }
        std::ostringstream oss;
        oss << "[Windows Event Log - Recent Tools3000 Crash Events (24h)]";
        for (const auto& ev : events) {
            oss << "\n- " << ev.timestampUtc
                << " | EventID=" << ev.eventId << " (" << ev.source << ")";
            if (!ev.eventName.empty()) {
                oss << " | Type=" << ev.eventName;
            }
            oss << " | Process=" << ev.processName;
            if (!ev.processVersion.empty()) {
                oss << " (" << ev.processVersion << ")";
            }
            if (!ev.faultModule.empty()) {
                oss << " | FaultModule=" << ev.faultModule;
                if (!ev.faultModuleVersion.empty()) {
                    oss << " (" << ev.faultModuleVersion << ")";
                }
            }
            if (!ev.exceptionCode.empty()) {
                oss << " | Exception=" << ev.exceptionCode;
            }
            if (!ev.faultOffset.empty()) {
                oss << " | Offset=" << ev.faultOffset;
            }
            if (!ev.bucketId.empty() && ev.bucketId != "0") {
                oss << " | Bucket=" << ev.bucketId;
            }
        }
        return oss.str();
    }

    /// 纯只读查询本机 Windows Application Event Log（四重硬边界防阻塞、标准用户 0 权限要求）
    static std::vector<WerCrashEventSummary> queryRecentTools3000Events(
        uint32_t maxAgeSeconds = kDefaultMaxAgeSeconds,
        size_t maxRecordsToScan = kDefaultMaxRecordsToScan,
        size_t maxMatches = kDefaultMaxMatches,
        uint32_t timeBudgetMs = kDefaultTimeBudgetMs) {
        std::vector<WerCrashEventSummary> matches;
        if (maxRecordsToScan == 0 || maxMatches == 0) {
            return matches;
        }

        using OpenEventLogWFn = HANDLE(WINAPI*)(LPCWSTR, LPCWSTR);
        using ReadEventLogWFn = BOOL(WINAPI*)(HANDLE, DWORD, DWORD, LPVOID, DWORD, DWORD*, DWORD*);
        using CloseEventLogFn = BOOL(WINAPI*)(HANDLE);

        HMODULE hAdvapi = GetModuleHandleW(L"advapi32.dll");
        bool loadedLocally = false;
        if (!hAdvapi) {
            hAdvapi = LoadLibraryW(L"advapi32.dll");
            loadedLocally = (hAdvapi != nullptr);
        }
        if (!hAdvapi) {
            return matches;
        }

        struct ModGuard {
            HMODULE mod;
            bool own;
            ~ModGuard() {
                if (own && mod) FreeLibrary(mod);
            }
        } modGuard{hAdvapi, loadedLocally};

        const auto fnOpen = reinterpret_cast<OpenEventLogWFn>(GetProcAddress(hAdvapi, "OpenEventLogW"));
        const auto fnRead = reinterpret_cast<ReadEventLogWFn>(GetProcAddress(hAdvapi, "ReadEventLogW"));
        const auto fnClose = reinterpret_cast<CloseEventLogFn>(GetProcAddress(hAdvapi, "CloseEventLog"));
        if (!fnOpen || !fnRead || !fnClose) {
            return matches;
        }

        HANDLE hLog = fnOpen(nullptr, L"Application");
        if (!hLog) {
            return matches;
        }
        struct LogGuard {
            HANDLE h;
            CloseEventLogFn closeFn;
            ~LogGuard() {
                if (h && closeFn) closeFn(h);
            }
        } logGuard{hLog, fnClose};

        const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(timeBudgetMs);
        const time_t nowT = std::time(nullptr);
        const uint64_t nowSec = nowT > 0 ? static_cast<uint64_t>(nowT) : 0ull;
        const uint64_t cutoffSec = (nowSec > maxAgeSeconds) ? (nowSec - maxAgeSeconds) : 0ull;

        std::vector<uint8_t> buf(64u * 1024u);
        size_t scanned = 0;
        bool stopScan = false;

        while (!stopScan && scanned < maxRecordsToScan && matches.size() < maxMatches) {
            if (std::chrono::steady_clock::now() >= deadline) {
                break;
            }
            DWORD bytesRead = 0;
            DWORD minNeeded = 0;
            if (!fnRead(hLog,
                        EVENTLOG_BACKWARDS_READ | EVENTLOG_SEQUENTIAL_READ,
                        0,
                        buf.data(),
                        static_cast<DWORD>(buf.size()),
                        &bytesRead,
                        &minNeeded)) {
                const DWORD err = GetLastError();
                if (err == ERROR_INSUFFICIENT_BUFFER && minNeeded > buf.size() && minNeeded <= 256u * 1024u) {
                    buf.resize(minNeeded);
                    continue;
                }
                break;
            }
            if (bytesRead < sizeof(EVENTLOGRECORD)) {
                break;
            }

            DWORD offset = 0;
            while (offset + sizeof(EVENTLOGRECORD) <= bytesRead &&
                   scanned < maxRecordsToScan &&
                   matches.size() < maxMatches) {
                if (std::chrono::steady_clock::now() >= deadline) {
                    stopScan = true;
                    break;
                }
                const auto* rec = reinterpret_cast<const EVENTLOGRECORD*>(buf.data() + offset);
                if (rec->Length < sizeof(EVENTLOGRECORD) || offset + rec->Length > bytesRead) {
                    stopScan = true;
                    break;
                }

                ++scanned;

                // 倒序读取：一旦进入 24 小时窗口之外，后续记录均更早，立即提前终止扫描
                if (cutoffSec > 0 && static_cast<uint64_t>(rec->TimeGenerated) < cutoffSec) {
                    stopScan = true;
                    break;
                }

                const uint32_t eventId = static_cast<uint32_t>(rec->EventID & 0xFFFFu);
                if (eventId == 1000u || eventId == 1001u) {
                    const size_t sourceOff = sizeof(EVENTLOGRECORD);
                    const size_t sourceMaxWchars = (rec->Length - sourceOff) / sizeof(wchar_t);
                    const auto* sourcePtr = reinterpret_cast<const wchar_t*>(buf.data() + offset + sourceOff);
                    size_t sourceLen = 0;
                    while (sourceLen < sourceMaxWchars && sourcePtr[sourceLen] != L'\0') {
                        ++sourceLen;
                    }
                    const std::wstring_view sourceName(sourcePtr, sourceLen);

                    const bool isAppError = (eventId == 1000u && sourceName == L"Application Error");
                    const bool isWerReport = (eventId == 1001u && sourceName == L"Windows Error Reporting");
                    if (isAppError || isWerReport) {
                        std::vector<std::string> strings;
                        if (rec->NumStrings > 0 &&
                            rec->StringOffset >= sizeof(EVENTLOGRECORD) &&
                            rec->StringOffset < rec->Length) {
                            const size_t strMaxWchars = (rec->Length - rec->StringOffset) / sizeof(wchar_t);
                            const auto* strCursor = reinterpret_cast<const wchar_t*>(
                                buf.data() + offset + rec->StringOffset);
                            size_t pos = 0;
                            // 仅解析前 14 个结构化槽位，跳过 Event 1001 后续 Attached files 等隐私字段
                            const size_t capStrings = (std::min<size_t>)(rec->NumStrings, 14u);
                            strings.reserve(capStrings);
                            for (size_t s = 0; s < capStrings && pos < strMaxWchars; ++s) {
                                size_t len = 0;
                                while (pos + len < strMaxWchars && strCursor[pos + len] != L'\0') {
                                    ++len;
                                }
                                strings.push_back(WinUtils::wstringToUtf8(std::wstring(strCursor + pos, len)));
                                pos += len + 1;
                            }
                        }

                        std::optional<WerCrashEventSummary> parsed = isAppError
                            ? parseApplicationErrorEvent1000(rec->TimeGenerated, strings)
                            : parseWerReportEvent1001(rec->TimeGenerated, strings);
                        if (parsed.has_value()) {
                            matches.push_back(std::move(*parsed));
                        }
                    }
                }

                offset += rec->Length;
            }
        }

        return matches;
    }
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_CRASH_CRASHSESSIONTRACKER_H
