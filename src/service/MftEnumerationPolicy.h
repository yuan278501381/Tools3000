#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MftEnumerationPolicy.h — MFT 枚举终结校验、卷句柄错误自愈、快照防归零与孤儿临时文件清扫纯策略 (SSOT)
//
// 职责：
//   1. 严格区分正常 MFT 枚举结束 (ERROR_HANDLE_EOF) 与异常中断，杜绝吞错归零；
//   2. 识别可自愈的卷句柄/USN 错误码，指导重建扫描与 USN 监听线程自动重开句柄；
//   3. 守护已有健康索引与磁盘快照，拦截失败或空壳结果覆写已有健康 Tools3000.db；
//   4. 识别并清理历史残留的 <dbName>.*.tmp 孤儿临时文件，同时通过年龄门槛保护在途写入。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SERVICE_MFTENUMERATIONPOLICY_H
#define TOOLS3000_SERVICE_MFTENUMERATIONPOLICY_H

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <cstdint>
using DWORD = uint32_t;
#endif

#include <cstddef>
#include <cstdint>
#include <string_view>

namespace tools3000::service {

/// 已有磁盘快照被视为健康快照的最小字节阈值（超过该值时拒绝 0 记录空壳覆写）
inline constexpr uint64_t kHealthySnapshotMinBytes = 4096ULL;

/// 孤儿快照临时文件清理的默认最小存活时间（秒），避免误删并发写入中的新鲜 .tmp
inline constexpr uint64_t kDefaultOrphanSnapshotTempMinAgeSeconds = 300ULL;

/// USN 监听线程遇可恢复句柄错误时的最大连续重开尝试次数与有界退避间隔（毫秒）
inline constexpr uint32_t kUsnListenerMaxHandleRecoveries = 3u;
inline constexpr uint32_t kUsnListenerRecoveryBackoffMs[kUsnListenerMaxHandleRecoveries] = {
    1000u,
    3000u,
    5000u,
};

namespace detail {

[[nodiscard]] constexpr wchar_t toLowerAsciiWide(wchar_t ch) noexcept {
    return (ch >= L'A' && ch <= L'Z') ? static_cast<wchar_t>(ch - L'A' + L'a') : ch;
}

[[nodiscard]] constexpr bool equalsIgnoreAsciiCaseWide(
    std::wstring_view lhs,
    std::wstring_view rhs) noexcept {
    if (lhs.size() != rhs.size()) {
        return false;
    }
    for (size_t i = 0; i < lhs.size(); ++i) {
        if (toLowerAsciiWide(lhs[i]) != toLowerAsciiWide(rhs[i])) {
            return false;
        }
    }
    return true;
}

}  // namespace detail

/// 判定 FSCTL_ENUM_USN_DATA 是否以标准 EOF 正常结束（仅 ERROR_HANDLE_EOF 视为正常结束）
[[nodiscard]] constexpr bool isNormalMftEnumTermination(DWORD err) noexcept {
    return err == ERROR_HANDLE_EOF;
}

/// 判定卷设备 I/O 错误是否属于应尝试重开卷句柄并恢复的可恢复错误
[[nodiscard]] constexpr bool isRecoverableVolumeHandleError(DWORD err) noexcept {
    switch (err) {
        case ERROR_INVALID_HANDLE:
        case ERROR_OPERATION_ABORTED:
        case ERROR_ACCESS_DENIED:
        case ERROR_NOT_READY:
        case ERROR_GEN_FAILURE:
        case ERROR_IO_DEVICE:
        case ERROR_INVALID_FUNCTION:
        case ERROR_JOURNAL_NOT_ACTIVE:
        case ERROR_JOURNAL_DELETE_IN_PROGRESS:
        case ERROR_JOURNAL_ENTRY_DELETED:
        case ERROR_BAD_COMMAND:
            return true;
        default:
            return false;
    }
}

/// 裁决重建扫描结果是否允许被采纳：
/// - 若枚举未正常结束 (!enumFinishedNormally)，绝不接受；
/// - 若未降级目录遍历且原先有索引而新结果为 0，拒绝（非空 NTFS 卷不可能突然变成 0 个文件）。
[[nodiscard]] constexpr bool shouldAcceptRebuiltVolumeResult(
    bool enumFinishedNormally,
    size_t previousFileCount,
    size_t newFileCount,
    bool usedDirectoryWalkFallback) noexcept {
    if (!enumFinishedNormally) {
        return false;
    }
    if (!usedDirectoryWalkFallback && previousFileCount > 0 && newFileCount == 0) {
        return false;
    }
    return true;
}

/// 裁决是否阻止将本次快照覆写到已有磁盘快照：
/// - 任意卷重建失败 (anyVolumeFailedRebuild == true) 一律阻止；
/// - 待保存总记录数为 0 且磁盘上已有 > 4096 字节健康快照时一律阻止。
[[nodiscard]] constexpr bool shouldBlockEmptySnapshotOverwrite(
    size_t totalRecordsToSave,
    uint64_t existingDbSizeBytes,
    bool anyVolumeFailedRebuild) noexcept {
    if (anyVolumeFailedRebuild) {
        return true;
    }
    if (totalRecordsToSave == 0 && existingDbSizeBytes > kHealthySnapshotMinBytes) {
        return true;
    }
    return false;
}

/// 判定文件是否为应清扫的孤儿快照临时文件：
/// - 精确匹配 <dbFileName>.<non-empty-token>.tmp（ASCII 大小写不敏感，拒绝路径分隔符）；
/// - 存活时长达到安全阈值 (>= minAgeSeconds，默认 300s) 才允许删除，防止误删在途写入的临时文件。
[[nodiscard]] constexpr bool shouldPurgeOrphanSnapshotTempFile(
    std::wstring_view fileName,
    std::wstring_view dbFileName,
    uint64_t ageSeconds,
    uint64_t minAgeSeconds = kDefaultOrphanSnapshotTempMinAgeSeconds) noexcept {
    if (fileName.empty() || dbFileName.empty() || ageSeconds < minAgeSeconds) {
        return false;
    }
    for (const wchar_t ch : fileName) {
        if (ch == L'\\' || ch == L'/') {
            return false;
        }
    }

    constexpr std::wstring_view kTmpSuffix = L".tmp";
    // 最小合法形式：<dbFileName> + '.' + <至少1字符> + ".tmp"
    const size_t minLength = dbFileName.size() + 1u + 1u + kTmpSuffix.size();
    if (fileName.size() < minLength) {
        return false;
    }
    if (!detail::equalsIgnoreAsciiCaseWide(fileName.substr(0, dbFileName.size()), dbFileName)) {
        return false;
    }
    if (fileName[dbFileName.size()] != L'.') {
        return false;
    }
    if (!detail::equalsIgnoreAsciiCaseWide(
            fileName.substr(fileName.size() - kTmpSuffix.size()), kTmpSuffix)) {
        return false;
    }

    // 校验中段非空且不以裸点开头/结尾导致匹配如 "<db>..tmp"
    const std::wstring_view middle = fileName.substr(
        dbFileName.size() + 1u,
        fileName.size() - dbFileName.size() - 1u - kTmpSuffix.size());
    if (middle.empty() || middle.front() == L'.') {
        return false;
    }
    return true;
}

}  // namespace tools3000::service

#endif  // TOOLS3000_SERVICE_MFTENUMERATIONPOLICY_H
