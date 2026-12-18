#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// EverythingIpcProtocol.h — Everything 1.4 IPC 客户端协议常量与二进制布局（SSOT）
//
// 职责：
//   为 Tools3000 搜索服务「作为客户端」查询本机 Everything 索引提供权威常量与
//   原始结构体布局。服务侧直连查询使用同一份定义，保证
//   LIST2 解析只有一份实现（见 EverythingIpcClient.cpp 的 ipc::parseList2）。
//
// 约束：
//   1. 本头只描述「读 Everything」的协议，不得与 src/search/EverythingIpcBridge.h
//      （Tools3000 作为 Everything 兼容服务端）混用；后者禁止修改。
//   2. 所有结构体均为 1 字节对齐的磁盘/消息布局，禁止直接对未校验的偏移取成员，
//      解析方必须做边界检查（恶意或损坏负载不能越界读）。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SERVICE_EVERYTHING_EVERYTHINGIPCPROTOCOL_H
#define TOOLS3000_SERVICE_EVERYTHING_EVERYTHINGIPCPROTOCOL_H

#include <windows.h>

#include <cstdint>

namespace tools3000::service::everything {

// ── IPC 窗口与进程归属 ───────────────────────────────────────────────────────
// Everything GUI 进程创建的 IPC 窗口类名；Everything 服务进程（-svc）不提供 IPC。
inline constexpr wchar_t kEverythingWindowClassName[] = L"EVERYTHING_TASKBAR_NOTIFICATION";
// 窗口归属校验用：只有进程映像名匹配（大小写不敏感）才允许发请求，
// 否则会把查询发回 Tools3000 自己的兼容桥窗口，形成自问自答的假结果。
inline constexpr wchar_t kEverythingProcessImageName[] = L"Everything.exe";

// ── WM_COPYDATA 协议号 ───────────────────────────────────────────────────────
// 请求 dwData = EVERYTHING_IPC_QUERY2W（真机验证）。
inline constexpr ULONG_PTR kCopyDataQuery2W = 18;
// 回复 dwData 必须等于请求头里填的 replyCopyDataMessage，实测回填 74（WM_COPYDATA）。
inline constexpr uint32_t kReplyCopyDataMessage = WM_COPYDATA;

// ── WM_USER (EVERYTHING_WM_IPC) 状态探测命令 ────────────────────────────────
inline constexpr WPARAM kProbeMajorVersion = 0;
inline constexpr WPARAM kProbeMinorVersion = 1;
inline constexpr WPARAM kProbeRevision = 2;
inline constexpr WPARAM kProbeBuildNumber = 3;
inline constexpr WPARAM kProbeTargetMachine = 5;
inline constexpr WPARAM kProbeIsDbLoaded = 401;
inline constexpr WPARAM kProbeIsDbBusy = 402;
inline constexpr WPARAM kProbeIsAdmin = 403;
inline constexpr WPARAM kProbeIsAppData = 404;

inline constexpr uint32_t kDefaultTimeoutMs = 5000;

// ── 搜索标志位（searchFlags）─────────────────────────────────────────────────
inline constexpr uint32_t kSearchFlagMatchCase = 0x00000001u;       // 实测可用
inline constexpr uint32_t kSearchFlagMatchWholeWord = 0x00000002u;  // 实测可用
inline constexpr uint32_t kSearchFlagMatchPath = 0x00000004u;       // 实测可用
inline constexpr uint32_t kSearchFlagRegex = 0x00000008u;           // 实测可用
// 以下为 Everything SDK 文档值，本机未逐项验证，调用方自行确认后再依赖。
inline constexpr uint32_t kSearchFlagMatchDiacritics = 0x00000010u;
inline constexpr uint32_t kSearchFlagMatchPrefix = 0x00000020u;
inline constexpr uint32_t kSearchFlagMatchSuffix = 0x00000040u;
inline constexpr uint32_t kSearchFlagIgnorePunctuation = 0x00000080u;
inline constexpr uint32_t kSearchFlagIgnoreSpace = 0x00000100u;
inline constexpr uint32_t kSearchFlagIgnoreAccents = 0x00000200u;

// ── 条目标志位（RawItem2::flags）─────────────────────────────────────────────
inline constexpr uint32_t kItemFlagFolder = 0x00000001u;
inline constexpr uint32_t kItemFlagDrive = 0x00000002u;

// ── requestFlags（位序升序即 LIST2 字段序列化顺序）───────────────────────────
inline constexpr uint32_t kReqFileName = 0x00000001u;
inline constexpr uint32_t kReqPath = 0x00000002u;
inline constexpr uint32_t kReqFullPathAndFileName = 0x00000004u;
inline constexpr uint32_t kReqExtension = 0x00000008u;
inline constexpr uint32_t kReqSize = 0x00000010u;
inline constexpr uint32_t kReqDateCreated = 0x00000020u;
inline constexpr uint32_t kReqDateModified = 0x00000040u;
inline constexpr uint32_t kReqDateAccessed = 0x00000080u;
inline constexpr uint32_t kReqAttributes = 0x00000100u;
inline constexpr uint32_t kReqFileListFileName = 0x00000200u;
inline constexpr uint32_t kReqRunCount = 0x00000400u;
inline constexpr uint32_t kReqDateRun = 0x00000800u;
inline constexpr uint32_t kReqDateRecentlyChanged = 0x00001000u;
inline constexpr uint32_t kReqHighlightedFileName = 0x00002000u;
inline constexpr uint32_t kReqHighlightedPath = 0x00004000u;
inline constexpr uint32_t kReqHighlightedFullPath = 0x00008000u;

// 字符串型字段掩码：uint32 字符数 + UTF-16 字符 + 结尾 NUL（2 字节）。
inline constexpr uint32_t kReqStringFieldMask =
    kReqFileName | kReqPath | kReqFullPathAndFileName | kReqExtension |
    kReqFileListFileName | kReqHighlightedFileName | kReqHighlightedPath |
    kReqHighlightedFullPath;

// ── 排序模式（sortType）──────────────────────────────────────────────────────
// 真机探针（Everything 1.4.1.1032，search=ext:cpp 共 2.3 万条）实测：1..24 全部能返回
// 结果，但耗时差异极大——1..10、13、14、17..22 在 30~110 ms 内返回；11/12（创建时间）、
// 15/16（访问时间）、23/24（SDK 未收录的扩展值）需要约 4 秒（Everything 未索引这些字段，
// 排序退化为全量比较）。默认 timeoutMs=5000 在负载高时会超时，调用方若要用这些排序，
// 必须自行调大 IpcQueryRequest::timeoutMs（建议 ≥ 15000）。
inline constexpr uint32_t kSortNameAsc = 1;
inline constexpr uint32_t kSortNameDesc = 2;
inline constexpr uint32_t kSortPathAsc = 3;
inline constexpr uint32_t kSortPathDesc = 4;
inline constexpr uint32_t kSortSizeAsc = 5;
inline constexpr uint32_t kSortSizeDesc = 6;
inline constexpr uint32_t kSortExtensionAsc = 7;
inline constexpr uint32_t kSortExtensionDesc = 8;
inline constexpr uint32_t kSortTypeAsc = 9;
inline constexpr uint32_t kSortTypeDesc = 10;
inline constexpr uint32_t kSortDateCreatedAsc = 11;    // 慢（~4s），需调大 timeoutMs
inline constexpr uint32_t kSortDateCreatedDesc = 12;   // 慢（~4s），需调大 timeoutMs
inline constexpr uint32_t kSortDateModifiedAsc = 13;
inline constexpr uint32_t kSortDateModifiedDesc = 14;
inline constexpr uint32_t kSortDateAccessedAsc = 15;   // 慢（~4s），需调大 timeoutMs
inline constexpr uint32_t kSortDateAccessedDesc = 16;  // 慢（~4s），需调大 timeoutMs
inline constexpr uint32_t kSortRunCountAsc = 17;
inline constexpr uint32_t kSortRunCountDesc = 18;
inline constexpr uint32_t kSortDateRecentlyChangedAsc = 19;
inline constexpr uint32_t kSortDateRecentlyChangedDesc = 20;
inline constexpr uint32_t kSortDateRunAsc = 21;
inline constexpr uint32_t kSortDateRunDesc = 22;

// ── 原始二进制布局 ───────────────────────────────────────────────────────────
#pragma pack(push, 1)
// EVERYTHING_IPC_QUERY2W 请求头（28 字节），其后紧跟含结尾 NUL 的 UTF-16 搜索串。
struct RawQuery2Header {
    uint32_t replyHwnd;             // 我们的隐藏回复窗口
    uint32_t replyCopyDataMessage;  // 填 WM_COPYDATA (0x4A)
    uint32_t searchFlags;
    uint32_t offset;
    uint32_t maxResults;
    uint32_t requestFlags;
    uint32_t sortType;
};

// EVERYTHING_IPC_LIST2 响应头（20 字节）。
struct RawList2Header {
    uint32_t totitems;
    uint32_t numitems;
    uint32_t offset;
    uint32_t requestFlags;
    uint32_t sortType;
};

// LIST2 条目表项（8 字节），dataOffset 为相对 LIST2 起始处的绝对偏移。
struct RawItem2 {
    uint32_t flags;
    uint32_t dataOffset;
};
#pragma pack(pop)

static_assert(sizeof(RawQuery2Header) == 28, "EVERYTHING_IPC_QUERY2W header must be 28 bytes");
static_assert(sizeof(RawList2Header) == 20, "EVERYTHING_IPC_LIST2 header must be 20 bytes");
static_assert(sizeof(RawItem2) == 8, "EVERYTHING_IPC_ITEM2 must be 8 bytes");

// ── 边界与归一化常量 ─────────────────────────────────────────────────────────
// 单次回复负载上限：防止伪造的 cbData 触发巨量分配。
inline constexpr uint32_t kMaxRawReplyBytes = 64u * 1024u * 1024u;
// Everything 用 ~0 表示「未知日期」，对外统一归一为 0。
inline constexpr uint64_t kUnknownFileTime = 0xFFFFFFFFFFFFFFFFull;

}  // namespace tools3000::service::everything

#endif  // TOOLS3000_SERVICE_EVERYTHING_EVERYTHINGIPCPROTOCOL_H
