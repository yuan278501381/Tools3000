#pragma once

#include "core/utils/Export.h"

#include <atomic>
#include <condition_variable>
#include <mutex>
#include <queue>
#include <string>
#include <string_view>
#include <thread>

#include <windows.h>

namespace tools3000::core {

/// 宿主拥有的常驻 Shell STA 菜单守护工作器。
/// 采用单例常驻 STA 消息循环架构，杜绝线程频繁创建、孤儿线程死锁与 COM 套间并发冲突。
class TOOLS3000CORE_API ShellContextMenuService final {
public:
    static ShellContextMenuService& instance();

    bool showAsync(std::wstring path, int screenX = -1, int screenY = -1);
    bool showAsync(std::wstring path, int screenX, int screenY, bool extendedVerbs);
    bool showDirect(std::wstring path, int screenX = -1, int screenY = -1, bool extendedVerbs = false);
    void shutdown();

    /// 在短命隔离 Worker (`--worker=shell-menu`) 当前线程中运行完整原生右键菜单会话，
    /// 复用唯一 STA IContextMenu/2/3 与降级自愈菜单实现，用完即退 100% 释放外壳扩展 DLL。
    static bool runStandaloneMenuSessionInCurrentThread(const std::wstring& path,
                                                        int screenX = -1,
                                                        int screenY = -1,
                                                        bool extendedVerbs = false,
                                                        std::string_view themeMode = "");

private:
    ShellContextMenuService();
    ~ShellContextMenuService();
    ShellContextMenuService(const ShellContextMenuService&) = delete;
    ShellContextMenuService& operator=(const ShellContextMenuService&) = delete;

    struct MenuRequest {
        std::wstring path;
        int screenX{-1};
        int screenY{-1};
        bool extendedVerbs{false};
    };

    void ensureThreadStarted();
    void threadMain();
    void processRequest(const MenuRequest& req);

    std::mutex m_queueMutex;
    std::condition_variable m_queueCv;
    std::queue<MenuRequest> m_queue;

    std::thread m_thread;
    std::atomic<HWND> m_helperWindow{nullptr};
    std::atomic<bool> m_busy{false};
    std::atomic<bool> m_stopping{false};
};

}  // namespace tools3000::core
