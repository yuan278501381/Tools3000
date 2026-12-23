#pragma once

#include "core/utils/Export.h"
#include "core/utils/ReapableThreadSlot.h"

#include <windows.h>

#include <atomic>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>

namespace tools3000::core {

/// 原生屏幕准星抓窗结果
struct ScreenWindowPickResult {
    std::string title;
    std::string processName;
    std::string windowClass;
    DWORD pid = 0;
};

/// 原生屏幕准星吸管抓窗器（独立工作线程 + 全局低级键鼠钩子 + 局部高亮外框与跟随信息胶囊）
///
/// 设计准则：
/// - 严格仅在目标窗口包围盒与微型信息浮标上创建局部 WS_EX_LAYERED | WS_EX_TRANSPARENT 窗口，
///   绝不创建全屏窗口，杜绝触发 Windows 专注助手（Focus Assist）；
/// - 进程名解析统一经由 WinUtils::processNameFromPid（最小受限权限查询，不读取目标进程内存）；
/// - 自动过滤 Tools3000 自身套件进程，并对 ApplicationFrameHost.exe 自动下钻还原真实 UWP 应用进程名；
/// - 非模板成员与静态单例全部实现于 .cpp，严格遵守 TOOLS3000CORE_API DLL 导出边界规范。
class TOOLS3000CORE_API ScreenWindowPicker {
public:
    using PickedCallback = std::function<void(const ScreenWindowPickResult&)>;
    using CancelledCallback = std::function<void(const std::string& reason)>;

    static ScreenWindowPicker& instance();

    /// 启动屏幕准星抓窗会话（若已有会话在运行会先平滑取消旧会话）
    /// @param onPicked    左键锁定目标窗口后的回调（工作线程外触发，已恢复宿主窗口）
    /// @param onCancelled 右键 / Esc / 超时 / 外部取消时的回调
    /// @param timeoutMs   自动超时毫秒数（默认 60000ms，范围 5000..180000ms）
    bool start(PickedCallback onPicked,
               CancelledCallback onCancelled,
               uint32_t timeoutMs = 60000);

    /// 主动取消当前抓窗会话
    bool cancel(const std::string& reason = "cancelled");

    /// 当前是否正在执行屏幕抓窗
    bool isActive() const noexcept;

    /// 判断给定可执行文件名是否属于 Tools3000 自身套件进程（大小写不敏感，SSOT）
    static bool isTools3000SuiteProcess(std::wstring_view processName) noexcept;

    /// 判断给定窗口类名与标题组合是否属于应跳过的纯桌面/任务栏壳窗口（不拦截资源管理器 CabinetWClass）
    static bool isIgnoredShellWindow(std::wstring_view windowClass,
                                     std::wstring_view windowTitle) noexcept;

    /// 判断顶层窗口是否处于 DWM 隐形/非当前虚拟桌面挂起态
    static bool isWindowCloaked(HWND hwnd) noexcept;

    /// 解析顶层窗口的真实应用进程名与 PID（自动对 UWP ApplicationFrameHost.exe 向下穿透子 CoreWindow）
    static bool resolveRealWindowProcess(HWND topHwnd,
                                         std::wstring& outProcessName,
                                         DWORD& outPid) noexcept;

private:
    ScreenWindowPicker();
    ~ScreenWindowPicker();

    ScreenWindowPicker(const ScreenWindowPicker&) = delete;
    ScreenWindowPicker& operator=(const ScreenWindowPicker&) = delete;

    struct Session;

    void workerMain(uint64_t sessionId,
                    HWND originHostHwnd,
                    bool hidOriginHost,
                    uint32_t timeoutMs);

    void finishSession(uint64_t sessionId,
                       bool picked,
                       ScreenWindowPickResult result,
                       std::string cancelReason);

    mutable std::mutex m_mutex;
    std::atomic<bool> m_active{false};
    std::atomic<bool> m_cancelRequested{false};
    uint64_t m_sessionSeq = 0;
    DWORD m_workerThreadId = 0;
    ReapableThreadSlot m_workerThread;
    PickedCallback m_onPicked;
    CancelledCallback m_onCancelled;
};

}  // namespace tools3000::core
