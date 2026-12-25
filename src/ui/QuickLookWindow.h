#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickLookWindow.h — 纯原生无头 QuickLook 宿主路由与 21 类文件深度解析服务
//
// 架构职责:
//   1. 纯原生架构：窗口渲染由 Tools3000_GpuiHost.exe 独立进程承担；
//   2. 提供 21 类文件深度解析 (buildInspectPayloadJson)、FFmpeg 隔离视频探针
//      (probeVideoMediaJson)、Explorer 真实排序同步 (resolveSiblingPathSync)、
//      图片写剪贴板、系统「打开方式」、压缩包解压及独立 STA COM Office 预览宿主；
//   3. 维护 GPUI QuickLook 与 GPUI 搜索窗状态镜像，驱动全局空格/方向键/ESC 联动。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_QUICKLOOKWINDOW_H
#define TOOLS3000_UI_QUICKLOOKWINDOW_H

#include <windows.h>
#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>
#include <vector>
#include "ui/QuickLookPreviewHost.h"
#include "ui/QuickLookVideoHost.h"

namespace tools3000::ui {

class QuickLookWindow {
public:
    static QuickLookWindow& instance();

    void show(const std::wstring& filePath, HINSTANCE hInstance = nullptr);
    void previewFile(const std::wstring& filePath);
    void stepSiblingAsync(int delta);
    void hide();
    bool isVisible() const;
    bool isForegroundActive() const noexcept;
    void destroy();

    // ── GPUI 原生 QuickLook 路由与状态同步接口 ───────────────────────────────
    static constexpr bool shouldUseGpuiQuickLook() noexcept { return true; }
    void syncGpuiWindowState(bool visible, bool pinned, uintptr_t hwnd, const std::wstring& path, bool mediaPlaying);
    void syncGpuiSearchState(bool visible, uintptr_t hwnd);
    bool isGpuiSearchVisible() const noexcept;
    bool isGpuiSearchForeground() const noexcept;
    HWND gpuiSearchHwnd() const noexcept;
    bool isGpuiMediaPlaying() const noexcept { return m_gpuiMediaPlaying.load(std::memory_order_acquire); }

    /// 后台线程池安全的完整 21 类文件深度解析 JSON（专供 GPUI 原生 QuickLook 渲染）
    static std::string buildInspectPayloadJson(const std::wstring& filePath, size_t maxTextBytes = 256 * 1024);
    /// 后台调用短命 FFmpeg 探针提取视频元数据与 5 帧关键帧 JSON
    static std::string probeVideoMediaJson(const std::wstring& filePath);
    /// 复用 Explorer 真实排序与自然序步进相邻文件，并静默双向同步 Explorer 选中高亮
    std::wstring resolveSiblingPathSync(const std::wstring& basePath, int delta);
    /// 将本地图片文件或 dataUri 解码为 CF_DIB 写入系统剪贴板
    static bool copyImageToClipboard(const std::wstring& filePath, const std::string& dataUri = {});
    /// 呼出 Windows 原生「打开方式」系统对话框
    static bool openWithDialog(const std::wstring& filePath);
    /// 解压压缩包至同名目录，或提取单条目至临时目录供二级预览（返回 JSON 结果）
    static std::string extractArchiveToTempOrFolder(const std::wstring& archivePath, const std::string& entryPathUtf8 = {});
    /// 供 GPUI QuickLook 窗口复用独立隔离 STA Office/WPS COM 原生预览宿主
    void setOfficeNativeViewModeForHwnd(HWND hostHwnd, bool enabled, const std::wstring& filePath);
    /// 同步 GPUI QuickLook 内容舞台物理屏幕矩形到当前活跃的原生 Office 或视频播放宿主
    void syncNativeHostViewportScreenRect(HWND ownerHwnd, int left, int top, int right, int bottom, bool visible);
    /// 后台隔离进程静默将 Office/PPT 转为磁盘 LRU 缓存 PDF 并预渲染首页（返回 JSON）
    static std::string convertOfficeToPdfJson(const std::wstring& filePath);

    /// 供 GPUI QuickLook 启动/控制/查询隔离进程 MFPlay 原生硬解视频播放
    void startVideoPlaybackForHwnd(
        HWND ownerHwnd,
        const std::wstring& filePath,
        const RECT& screenRect,
        bool autoPlay,
        uint32_t volumePct,
        bool muted);
    void stopVideoPlayback();
    void controlVideoPlayback(const std::string& action, uint64_t seekMs, uint32_t volumePct, bool muted);
    std::string getVideoPlaybackStateJson() const;
    bool isOwnedByActiveNativeHost(HWND hwnd) const noexcept;

    std::wstring currentFilePath() const;
    HWND getHwnd() const;
    bool isPinned() const noexcept;

private:
    QuickLookWindow() = default;
    ~QuickLookWindow();
    QuickLookWindow(const QuickLookWindow&) = delete;
    QuickLookWindow& operator=(const QuickLookWindow&) = delete;

    void stopNativePreviewHost();
    HWND ensureHostRelayWindow();
    void destroyHostRelayWindow();
    void updateHostWatchdogTimer();
    void syncVideoStateMirror();
    static LRESULT CALLBACK hostRelayWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    std::atomic<bool> m_gpuiVisible{false};
    std::atomic<bool> m_gpuiPinned{false};
    std::atomic<bool> m_gpuiMediaPlaying{false};
    std::atomic<uintptr_t> m_gpuiHwnd{0};
    std::atomic<bool> m_gpuiSearchVisible{false};
    std::atomic<uintptr_t> m_gpuiSearchHwnd{0};
    mutable std::mutex m_gpuiPathMutex;
    std::wstring m_gpuiCurrentFilePath;

    HWND m_hostRelayHwnd = nullptr;
    bool m_hostWatchdogTimerActive = false;
    HWND m_gpuiNativeHostHwnd = nullptr;
    bool m_nativeOfficeModeEnabled = false;
    bool m_nativeOfficeAvailableForCurrent = false;
    std::wstring m_currentNativePreviewClsid;
    RECT m_nativeViewportClientRect{0, 60, 860, 580};
    bool m_hasNativeViewportRect = false;
    QuickLookPreviewHostClient m_nativePreviewHost;
    QuickLookVideoHostClient m_videoHost;
    mutable std::mutex m_videoStateMutex;
    QuickLookVideoHostState m_videoStateMirror{};
    uint64_t m_showTimeTick{0};

    std::mutex m_explorerOrderMutex;
    HWND m_sourceExplorerHwnd = nullptr;
    HWND m_cachedExplorerHwnd = nullptr;
    uint64_t m_cachedExplorerTick = 0;
    std::vector<std::wstring> m_cachedExplorerOrderedPaths;
};

} // namespace tools3000::ui

#endif // TOOLS3000_UI_QUICKLOOKWINDOW_H
