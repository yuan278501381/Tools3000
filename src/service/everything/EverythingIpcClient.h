#pragma once
// EverythingIpcClient.h — Everything 1.4 IPC 客户端（公共 API）
//
// 职责：
//   1. ipc::* 低层函数：枚举并校验 Everything 窗口、发送 QUERY2W 取回原始 LIST2
//      字节、WM_USER 状态探测、LIST2 解析；
//   2. EverythingGateway：对外门面（纯直连）。
//
// 只支持**同会话直连**：Everything 的 IPC 窗口只存在于用户会话的 GUI 进程里，
// 跨会话 WM_COPYDATA 不通。因此 Everything 模式要求搜索服务与 Everything 同处一个会话
// （由主程序在检测到 Everything 后拉起便携进程保证）；会话 0 的 SCM 服务探测不到窗口，
// 会如实回退到自研 MFT/USN 索引。
//
// 依赖：仅 user32/kernel32 + STL；可选 spdlog（见 .cpp 的 __has_include 守卫）。

#ifndef TOOLS3000_SERVICE_EVERYTHING_EVERYTHINGIPCCLIENT_H
#define TOOLS3000_SERVICE_EVERYTHING_EVERYTHINGIPCCLIENT_H

#include <windows.h>

#include <cstdint>
#include <string>
#include <vector>

#include "../../common/search_protocol/EverythingIpcProtocol.h"

namespace tools3000::service::everything {

/// 查询结果条目（字段语义与 Tools3000 搜索条目保持一致）。
struct IpcItem {
    std::wstring fileName;
    std::wstring path;       // 父目录，不带结尾反斜杠；盘根目录保留形如 "X:\\" 的形式
    std::wstring fullPath;
    std::wstring extension;  // 不含点号；文件夹为空
    bool isDirectory = false;
    uint64_t fileSize = 0;
    uint64_t dateCreated = 0;   // FILETIME；Everything 返回 ~0 时归一为 0
    uint64_t dateModified = 0;
    uint64_t dateAccessed = 0;
    uint32_t attributes = 0;
};

/// 一次 QUERY2W 请求。
struct IpcQueryRequest {
    std::wstring search;
    uint32_t searchFlags = 0;
    uint32_t offset = 0;
    uint32_t maxResults = 100;
    uint32_t requestFlags = kReqFullPathAndFileName | kReqSize | kReqDateCreated |
                            kReqDateModified | kReqDateAccessed | kReqAttributes;
    uint32_t sortType = kSortNameAsc;
    uint32_t timeoutMs = kDefaultTimeoutMs;
};

/// 查询结果。ok=false 时 win32Error 给出原因（ERROR_FILE_NOT_FOUND=找不到 Everything 窗口）。
struct IpcQueryResult {
    bool ok = false;
    DWORD win32Error = 0;
    uint32_t totalItems = 0;
    uint32_t numItems = 0;
    uint32_t offset = 0;
    std::vector<IpcItem> items;
};

/// 状态探测结果。
struct IpcStatus {
    bool reachable = false;
    bool dbLoaded = false;
    bool dbBusy = false;
    uint32_t majorVersion = 0, minorVersion = 0, revision = 0, buildNumber = 0;
    bool isAdmin = false;
    std::wstring error;
};

/// 低层 IPC 原语。
namespace ipc {

/// 命中的 Everything IPC 窗口及其归属进程信息（用于日志与自测打印）。
struct EverythingWindowInfo {
    HWND hwnd = nullptr;
    DWORD pid = 0;
    std::wstring processImage;   // QueryFullProcessImageNameW 的完整路径
};

/// 枚举 EVERYTHING_TASKBAR_NOTIFICATION 窗口并校验归属进程映像名为 Everything.exe。
/// 归属不可判定（跨会话/权限不足拿不到映像名）时一律跳过，绝不误发给 Tools3000 兼容桥。
bool findEverythingWindow(EverythingWindowInfo& out);

/// 发送 QUERY2W，返回原始 LIST2 字节（未解析）。
bool sendQueryRaw(const IpcQueryRequest& req, std::vector<uint8_t>& rawOut,
                  DWORD& win32Error, EverythingWindowInfo* infoOut = nullptr);

/// WM_USER 状态探测。out.reachable=false 时 out.error 给出原因。
bool probeRaw(IpcStatus& out, uint32_t timeoutMs = kDefaultTimeoutMs,
              EverythingWindowInfo* infoOut = nullptr);

/// LIST2 解析。严格边界检查：任何越界立即返回 false 且不产出半截数据。
bool parseList2(const uint8_t* data, size_t size, IpcQueryResult& out);

}  // namespace ipc

/// 门面：同会话直连（唯一路径）。
class EverythingGateway {
public:
    static EverythingGateway& instance();

    EverythingGateway(const EverythingGateway&) = delete;
    EverythingGateway& operator=(const EverythingGateway&) = delete;

    IpcStatus probe();
    IpcQueryResult query(const IpcQueryRequest& req);

    /// 当前进程会话 ID（0 表示查询失败）。
    static DWORD currentSessionId();

private:
    EverythingGateway() = default;
    ~EverythingGateway() = default;
};

}  // namespace tools3000::service::everything

#endif  // TOOLS3000_SERVICE_EVERYTHING_EVERYTHINGIPCCLIENT_H
