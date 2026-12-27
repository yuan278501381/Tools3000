#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickLookPreviewHost — 独立 STA 隔离进程的 Windows Shell IPreviewHandler 宿主
//
// 架构特性:
//   1. 通过 Tools3000.exe --worker=preview-host --job="<json>" 在独立 STA 进程内托管
//      Microsoft Office / WPS / AutoCAD 等第三方 COM IPreviewHandler；
//   2. 采用独立 WS_POPUP 屏幕坐标精准贴合 QuickLook 内容区，彻底避免跨进程 WS_CHILD
//      输入队列挂死连坐与 DirectComposition 合成层遮挡；
//   3. 优先通过内存 IStream (IInitializeWithStream) 喂入文件实现零磁盘文件锁；
//   4. 5500ms 启动看门狗 + 崩溃检测：第三方 COM 卡死或异常退场时立即强杀并 0ms 回退自研视图。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_QUICKLOOKPREVIEWHOST_H
#define TOOLS3000_UI_QUICKLOOKPREVIEWHOST_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#include <cstdint>
#include <filesystem>
#include <functional>
#include <string>
#include <string_view>

namespace tools3000::ui {

// Worker -> QuickLook 主窗口状态通知消息：
// wParam = sessionId (低32位), lParam = 1(就绪) / 0(失败/已退场)
constexpr UINT WM_QUICKLOOK_PREVIEW_HOST_STATUS = WM_APP + 26;
// Worker -> QuickLook 主窗口登记自身托管窗口句柄：wParam = sessionId, lParam = (LPARAM)workerHwnd
constexpr UINT WM_QUICKLOOK_PREVIEW_HOST_HWND = WM_APP + 27;

// 主窗口 -> Worker 控制消息
constexpr UINT WM_PREVIEW_HOST_CTRL_HIDE = WM_APP + 41;
constexpr UINT WM_PREVIEW_HOST_CTRL_SHOW = WM_APP + 42;
constexpr UINT WM_PREVIEW_HOST_CTRL_CLOSE = WM_APP + 43;

/// 判断扩展名（小写无点号）是否纳入 Office 原生外壳预览支持范围
bool isNativeOfficePreviewExtension(std::string_view lowerExtNoDot) noexcept;

/// 判断扩展名（小写无点号）是否纳入 CAD 原生外壳预览支持范围
bool isNativeCadPreviewExtension(std::string_view lowerExtNoDot) noexcept;

/// 判断扩展名（小写无点号）是否纳入 Windows Shell IPreviewHandler 隔离原生预览支持范围（Office + CAD）
bool isNativeShellPreviewExtension(std::string_view lowerExtNoDot) noexcept;

/// 探测本机是否为指定扩展名（如 L".docx"）注册了有效的 Shell IPreviewHandler CLSID
std::wstring queryShellPreviewHandlerClsid(const std::wstring& extWithDot);

/// 独立子进程入口：运行 `--worker=preview-host --job=<path>`
int runQuickLookPreviewHostWorker(const std::filesystem::path& jobJsonPath);

class QuickLookPreviewHostClient {
public:
    QuickLookPreviewHostClient() = default;
    ~QuickLookPreviewHostClient();

    QuickLookPreviewHostClient(const QuickLookPreviewHostClient&) = delete;
    QuickLookPreviewHostClient& operator=(const QuickLookPreviewHostClient&) = delete;

    /// 启动隔离 Worker 渲染指定文件到屏幕矩形 screenRect；返回本次会话 ID（0 表示启动失败）
    /// notifyRelayHwnd 为主进程隐藏中继窗（接收 WM_QUICKLOOK_PREVIEW_HOST_*），
    /// ownerQuickLookHwnd 为 GPUI QuickLook 窗口（供 Worker 保活检测，可为空）
    uint32_t startPreview(
        HWND notifyRelayHwnd,
        const std::wstring& filePath,
        const std::wstring& clsidStr,
        const RECT& screenRect,
        bool darkTheme,
        HWND ownerQuickLookHwnd = nullptr);

    /// 实时同步内容区屏幕矩形（窗口移动/缩放时调用）
    void syncScreenRect(const RECT& screenRect, bool visible);

    /// 隐藏或重新显示托管视图（不杀进程，切换视图模式时用）
    void setVisible(bool visible);

    /// 处理来自 Worker 的状态消息；若归属当前活跃会话返回 true，并通过 outReady 告知成败
    bool handleWorkerStatusMessage(uint32_t sessionId, bool ready, bool& outReady);

    /// 登记 Worker 的托管顶层窗口句柄
    void handleWorkerHwndMessage(uint32_t sessionId, HWND workerHwnd);

    /// 周期性/看门狗轮询：检查启动超时或子进程意外崩溃，返回 true 表示触发了失败退场
    bool pollHealthAndTimeout(uint64_t nowTickMs);

    /// 判断某前台窗口是否属于当前隔离预览子进程（供失焦自动关闭豁免）
    bool isOwnedByActiveWorker(HWND hwnd) const noexcept;

    /// 优雅停止并彻底回收当前 Worker 进程与临时 Job 文件
    void stop();

    bool isActive() const noexcept { return m_process != nullptr; }
    bool isReady() const noexcept { return m_process != nullptr && m_ready; }
    uint32_t activeSessionId() const noexcept { return m_sessionId; }

private:
    void cleanupJobFile();

    HANDLE m_process = nullptr;
    DWORD m_workerPid = 0;
    HWND m_workerHwnd = nullptr;
    uint32_t m_sessionId = 0;
    uint32_t m_nextSessionId = 1;
    uint64_t m_launchTickMs = 0;
    bool m_ready = false;
    bool m_visible = false;
    RECT m_lastScreenRect{0, 0, 0, 0};
    std::filesystem::path m_jobFilePath;
};

} // namespace tools3000::ui

#endif // TOOLS3000_UI_QUICKLOOKPREVIEWHOST_H
