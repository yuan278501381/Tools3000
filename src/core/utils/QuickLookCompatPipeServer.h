#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickLookCompatPipeServer.h — 标准 QuickLook 命名管道协议兼容服务端
//
// 协议契约:
//   - 管道名: \\.\pipe\QuickLook.App.Pipe.<UserSID>
//   - 安全描述符: 当前登录用户读写 + Medium 完整性标签 S:(ML;;NW;;;ME)，
//     确保高完整性(管理员) Tools3000 可无障碍接收中完整性 explorer.exe / 酷呆桌面推送；
//   - 礼貌不抢占: 检测到原版 QuickLook.exe 运行或首实例 FILE_FLAG_FIRST_PIPE_INSTANCE
//     已被占用时静默退让，与原版 QuickLook 100% 和平共存；
//   - 支持指令: QuickLook.App.PipeMessages.{Toggle, Switch, Invoke, Close, Forget, RunAndClose, Quit}。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_QUICKLOOKCOMPATPIPESERVER_H
#define TOOLS3000_CORE_UTILS_QUICKLOOKCOMPATPIPESERVER_H

#include "core/utils/Export.h"

#include <windows.h>

#include <atomic>
#include <cstdint>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>

namespace tools3000::core {

enum class QuickLookPipeCommand : uint8_t {
    Unknown = 0,
    Toggle = 1,
    Switch = 2,
    Invoke = 3,
    Close = 4,
    Forget = 5,
    RunAndClose = 6,
    Quit = 7,
};

struct QuickLookPipeMessage {
    QuickLookPipeCommand command = QuickLookPipeCommand::Unknown;
    std::wstring path;
    std::wstring rawCommand;
};

/// 驻留 Tools3000Core.dll 的 QuickLook 兼容管道监听服务端单例
class TOOLS3000CORE_API QuickLookCompatPipeServer final {
public:
    using MessageCallback = std::function<void(const QuickLookPipeMessage&)>;

    static QuickLookCompatPipeServer& instance();

    /// 注册消息派发回调（在后台管道线程触发，宿主应投递至主线程执行 UI 操作）
    void setMessageCallback(MessageCallback callback);

    /// 尝试以 FILE_FLAG_FIRST_PIPE_INSTANCE 启动后台监听线程：
    /// - 若检测到原版 QuickLook.exe 进程存在，礼貌静默退让返回 false；
    /// - 若 onlyWhenCoodeskerDetected=true 且未检测到酷呆桌面进程，返回 false；
    /// - 若命名管道已被占用 (ERROR_ACCESS_DENIED / ERROR_PIPE_BUSY)，礼貌退让返回 false。
    bool start(bool onlyWhenCoodeskerDetected = false);

    /// 毫秒级优雅停止后台监听线程并释放命名管道句柄
    void stop();

    bool isRunning() const noexcept;
    std::wstring pipeName() const;

    // ── 纯静态协议解析与环境探测辅助（100% 离线可测） ──────────────────────

    static std::wstring queryCurrentUserSidString();
    static std::wstring buildPipeNameForSid(std::wstring_view userSid);
    static std::wstring buildPipeSddlForSid(std::wstring_view userSid);
    static bool parseMessageUtf8(std::string_view rawUtf8, QuickLookPipeMessage& outMessage);
    static bool isOriginalQuickLookProcessRunning() noexcept;
    static bool isCoodeskerProcessRunning() noexcept;

private:
    QuickLookCompatPipeServer();
    ~QuickLookCompatPipeServer();
    QuickLookCompatPipeServer(const QuickLookCompatPipeServer&) = delete;
    QuickLookCompatPipeServer& operator=(const QuickLookCompatPipeServer&) = delete;

    void serverLoop(HANDLE hPipe, HANDLE stopEvent);
    void dispatchRawPayload(std::string_view payloadUtf8);

    mutable std::mutex m_lifecycleMutex;
    mutable std::mutex m_callbackMutex;
    MessageCallback m_callback;
    std::thread m_worker;
    HANDLE m_stopEvent = nullptr;
    std::wstring m_pipeName;
    std::atomic<bool> m_running{false};
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_QUICKLOOKCOMPATPIPESERVER_H
