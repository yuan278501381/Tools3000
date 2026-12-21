#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// EverythingIpcBridge.h — Everything 1.4 兼容 IPC 协议桥接器
//
// 职责:
//   1. 为 Directory Opus、Total Commander、Listary 等第三方文件管理器/启动器提供
//      标准 Everything 1.4 IPC 兼容窗口 (EVERYTHING_TASKBAR_NOTIFICATION)；
//   2. 严格遵守两项硬性约束:
//      - 默认关闭，开启前与运行时自动检测非本进程的原生 Everything 窗口，存在即礼貌避让；
//      - 100% 遵守 Tools3000 搜索服务 DEMAND_START 生命周期契约：仅在收到外部真实
//        WM_COPYDATA 查询时才按需触发 QueryHandler，开启桥接或回应版本/存活探测绝不唤醒服务；
//   3. 原生支持 x64 与 ARM64 架构，二进制编解码纯函数与消息窗口解耦便于高覆盖单元测试。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SEARCH_EVERYTHINGIPCBRIDGE_H
#define TOOLS3000_SEARCH_EVERYTHINGIPCBRIDGE_H

#include <windows.h>
#include <atomic>
#include <cstdint>
#include <functional>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace tools3000::search {

namespace EverythingIpcConstants {
    inline constexpr wchar_t kWindowClassName[] = L"EVERYTHING_TASKBAR_NOTIFICATION";
    inline constexpr wchar_t kWindowTitle[] = L"Everything";

    // Everything 1.4 WM_USER (EVERYTHING_WM_IPC) 命令号
    inline constexpr WPARAM kCmdGetMajorVersion = 0;
    inline constexpr WPARAM kCmdGetMinorVersion = 1;
    inline constexpr WPARAM kCmdGetRevision = 2;
    inline constexpr WPARAM kCmdGetBuildNumber = 3;
    inline constexpr WPARAM kCmdGetTargetMachine = 5;
    inline constexpr WPARAM kCmdIsDbLoaded = 401;
    inline constexpr WPARAM kCmdIsDbBusy = 402;
    inline constexpr WPARAM kCmdIsAdmin = 403;
    inline constexpr WPARAM kCmdIsAppData = 404;
    inline constexpr WPARAM kCmdIsFastSort = 409;
    inline constexpr WPARAM kCmdIsFastPathSort = 410;
    inline constexpr WPARAM kCmdIsFastSizeSort = 411;
    inline constexpr WPARAM kCmdIsFastExtensionSort = 412;
    inline constexpr WPARAM kCmdIsFastDateCreatedSort = 413;
    inline constexpr WPARAM kCmdIsFastDateModifiedSort = 414;
    inline constexpr WPARAM kCmdIsFastDateAccessedSort = 415;
    inline constexpr WPARAM kCmdIsFileInfoIndexed = 419;

    // EVERYTHING_IPC_FILE_INFO_* (配合 kCmdIsFileInfoIndexed 的 lParam)
    inline constexpr LPARAM kFileInfoFileSize = 1;
    inline constexpr LPARAM kFileInfoFolderSize = 2;
    inline constexpr LPARAM kFileInfoDateCreated = 3;
    inline constexpr LPARAM kFileInfoDateModified = 4;
    inline constexpr LPARAM kFileInfoDateAccessed = 5;
    inline constexpr LPARAM kFileInfoAttributes = 6;

    // 兼容声明的 Everything 1.4 协议版本号
    inline constexpr LRESULT kCompatMajorVersion = 1;
    inline constexpr LRESULT kCompatMinorVersion = 4;
    inline constexpr LRESULT kCompatRevision = 1;
    inline constexpr LRESULT kCompatBuildNumber = 1026;

    // WM_COPYDATA dwData 协议类型
    inline constexpr ULONG_PTR kCopyDataQueryA = 1;
    inline constexpr ULONG_PTR kCopyDataQueryW = 2;
    inline constexpr ULONG_PTR kCopyDataQuery2A = 17;
    inline constexpr ULONG_PTR kCopyDataQuery2W = 18;

    // 搜索标志位 (search_flags)
    inline constexpr uint32_t kFlagMatchCase = 0x00000001u;
    inline constexpr uint32_t kFlagMatchWholeWord = 0x00000002u;
    inline constexpr uint32_t kFlagMatchPath = 0x00000004u;
    inline constexpr uint32_t kFlagRegex = 0x00000008u;

    // 条目类型标志位 (item.flags)
    inline constexpr uint32_t kItemFlagFolder = 0x00000001u;
    inline constexpr uint32_t kItemFlagDrive = 0x00000002u;

    // QUERY2 request_flags 掩码（顺序即 LIST2 字段序列化顺序）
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

    // 排序模式常量 (sort_type)
    inline constexpr uint32_t kSortNameAsc = 1;
    inline constexpr uint32_t kSortNameDesc = 2;
    inline constexpr uint32_t kSortPathAsc = 3;
    inline constexpr uint32_t kSortPathDesc = 4;
    inline constexpr uint32_t kSortSizeAsc = 5;
    inline constexpr uint32_t kSortSizeDesc = 6;
    inline constexpr uint32_t kSortExtensionAsc = 7;
    inline constexpr uint32_t kSortExtensionDesc = 8;
    inline constexpr uint32_t kSortDateCreatedAsc = 11;
    inline constexpr uint32_t kSortDateCreatedDesc = 12;
    inline constexpr uint32_t kSortDateModifiedAsc = 13;
    inline constexpr uint32_t kSortDateModifiedDesc = 14;
    inline constexpr uint32_t kSortDateAccessedAsc = 15;
    inline constexpr uint32_t kSortDateAccessedDesc = 16;

    inline constexpr uint32_t kMaxSafeResultsPerQuery = 10000u;
    inline constexpr UINT kReplyTimeoutMs = 10000u;
} // namespace EverythingIpcConstants

struct EverythingIpcQuery {
    bool isVersion2 = false;
    bool isUnicode = true;
    uint32_t replyHwndRaw = 0;
    uint32_t replyCopyDataMessage = 0;
    uint32_t searchFlags = 0;
    uint32_t offset = 0;
    uint32_t maxResults = 100;
    uint32_t requestFlags = EverythingIpcConstants::kReqFileName | EverythingIpcConstants::kReqPath;
    uint32_t sortType = EverythingIpcConstants::kSortNameAsc;
    std::wstring searchString;
};

struct EverythingIpcResultItem {
    std::wstring fileName;
    std::wstring path;      // 父目录路径（不带尾随反斜杠，根目录如 "C:\\" 保留）
    std::wstring fullPath;
    bool isDirectory = false;
    uint64_t fileSize = 0;
    uint64_t dateCreated = 0;   // Windows FILETIME (100ns ticks since 1601)
    uint64_t dateModified = 0;  // Windows FILETIME
    uint64_t dateAccessed = 0;  // Windows FILETIME
    uint32_t fileAttributes = 0;
};

struct EverythingIpcQueryReply {
    uint32_t totalFolders = 0;
    uint32_t totalFiles = 0;
    uint32_t totalItems = 0;
    std::vector<EverythingIpcResultItem> items;
};

struct EverythingIpcStatus {
    bool enabled = false;
    bool active = false;
    bool conflictWithNativeEverything = false;
    uint64_t handledQueries = 0;
};

class EverythingIpcBridge {
public:
    using QueryHandler = std::function<EverythingIpcQueryReply(const EverythingIpcQuery&)>;
    using AdminProbeHandler = std::function<bool()>;

    static EverythingIpcBridge& instance();

    EverythingIpcBridge();
    ~EverythingIpcBridge();

    EverythingIpcBridge(const EverythingIpcBridge&) = delete;
    EverythingIpcBridge& operator=(const EverythingIpcBridge&) = delete;

    /// 启动兼容桥接消息线程（严格遵循 DEMAND_START：仅建隐藏窗，绝不提前唤醒搜索服务；
    /// 若检测到外部原生 Everything.exe 正在运行则自动避让并返回 false）
    bool start(QueryHandler queryHandler,
               AdminProbeHandler adminProbe = {},
               const wchar_t* customWindowClassForTest = nullptr);

    /// 停止兼容桥接并销毁隐藏窗口
    void stop();

    /// 检查系统中是否存在非本进程的原生 Everything 窗口
    static bool isExternalEverythingRunning(const wchar_t* windowClass = EverythingIpcConstants::kWindowClassName);

    EverythingIpcStatus status() const noexcept;
    HWND hwnd() const noexcept { return m_hwnd.load(std::memory_order_acquire); }

    // ── 纯二进制协议编解码器（零 Win32 窗口依赖，便于 100% 单元回归测试） ────
    static bool parseCopyDataQuery(const COPYDATASTRUCT& cds, EverythingIpcQuery& outQuery);
    static std::vector<uint8_t> serializeList1Response(const EverythingIpcQuery& query,
                                                       const EverythingIpcQueryReply& reply);
    static std::vector<uint8_t> serializeList2Response(const EverythingIpcQuery& query,
                                                       const EverythingIpcQueryReply& reply);
    static void sortResultItems(std::vector<EverythingIpcResultItem>& items, uint32_t sortType);
    static void splitFullPath(const std::wstring& fullPath, std::wstring& outPath, std::wstring& outFileName);

    /// 将外部 Everything 1.4 IPC 查询（含 Directory Opus / Total Commander / Listary 等
    /// 客户端发送的 `<...>` 分组、多修饰符堆叠与 searchFlags）归一化为 Tools3000 查询表达式
    static void translateExternalQuery(const EverythingIpcQuery& query,
                                       std::string& outQuery,
                                       bool& outMatchPath,
                                       bool& outCaseSensitive);

private:
    void messageLoopThread(std::wstring windowClassName);
    LRESULT handleMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    LRESULT handleCopyData(HWND hwnd, const COPYDATASTRUCT* cds);
    static LRESULT CALLBACK staticWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    mutable std::mutex m_ctrlMutex;
    std::mutex m_handlerMutex;
    QueryHandler m_queryHandler;
    AdminProbeHandler m_adminProbe;

    std::thread m_thread;
    std::atomic<HWND> m_hwnd{nullptr};
    std::atomic<DWORD> m_threadId{0};
    std::atomic<bool> m_enabled{false};
    std::atomic<bool> m_active{false};
    std::atomic<bool> m_conflictWithNative{false};
    std::atomic<uint64_t> m_handledQueries{0};

    HANDLE m_readyEvent = nullptr;
    bool m_initSucceeded = false;
};

} // namespace tools3000::search

#endif // TOOLS3000_SEARCH_EVERYTHINGIPCBRIDGE_H
