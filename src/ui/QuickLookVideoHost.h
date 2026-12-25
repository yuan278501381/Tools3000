#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickLookVideoHost — 独立隔离进程的 Windows 原生 MFPlay 硬解视频播放宿主
//
// 架构特性:
//   1. 通过 Tools3000.exe --worker=video-player --job="<json>" 在独立 STA 进程内托管
//      Windows Media Foundation MFPlay (动态加载 mfplay.dll，零包体增量，支持 GPU 硬解)；
//   2. 纯净无边框 WS_POPUP 视频画布精准贴合 GPUI QuickLook 舞台中央，点击画面不抢焦点，
//      左键单击画布自动切换播放/暂停；
//   3. 双向 Win32 PostMessage 控制与进度回报，经主进程隐藏中继窗与 GPUI 播控栏实时联动；
//   4. 绑定 JobObject + 父进程句柄保活：关闭或切换文件瞬间 100% 释放文件句柄（零磁盘锁），
//      精简系统或生僻编码加载失败时自动上报退场，GPUI 无缝降级至 FFmpeg 5 帧胶片视图。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_QUICKLOOKVIDEOHOST_H
#define TOOLS3000_UI_QUICKLOOKVIDEOHOST_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#include <cstdint>
#include <filesystem>
#include <string>
#include <string_view>

namespace tools3000::ui {

// Worker -> 主进程隐藏中继窗 状态通知消息
constexpr UINT WM_QL_VIDEO_HOST_HWND       = WM_APP + 60; // wParam = sessionId, lParam = (LPARAM)workerHwnd
constexpr UINT WM_QL_VIDEO_HOST_STATUS     = WM_APP + 61; // wParam = sessionId, lParam = 1(ready)/0(failed)/2(ended)
constexpr UINT WM_QL_VIDEO_HOST_DURATION   = WM_APP + 62; // wParam = sessionId, lParam = durationMs
constexpr UINT WM_QL_VIDEO_HOST_PROGRESS   = WM_APP + 63; // wParam = pack(sessionId, playing, muted, vol), lParam = posMs
constexpr UINT WM_QL_VIDEO_HOST_DIMENSIONS = WM_APP + 64; // wParam = sessionId, lParam = MAKELPARAM(width, height)
constexpr UINT WM_QL_VIDEO_HOST_CLICK      = WM_APP + 65; // wParam = sessionId, lParam = 0 (用户单击视频画布)

// 主进程 -> Worker 控制消息
constexpr UINT WM_QL_VIDEO_CTRL_PLAY       = WM_APP + 70;
constexpr UINT WM_QL_VIDEO_CTRL_PAUSE      = WM_APP + 71;
constexpr UINT WM_QL_VIDEO_CTRL_TOGGLE     = WM_APP + 72;
constexpr UINT WM_QL_VIDEO_CTRL_SEEK       = WM_APP + 73; // wParam = targetMs
constexpr UINT WM_QL_VIDEO_CTRL_VOLUME     = WM_APP + 74; // wParam = volumePct (0..100)
constexpr UINT WM_QL_VIDEO_CTRL_MUTE       = WM_APP + 75; // wParam = 1(muted) / 0(unmuted)
constexpr UINT WM_QL_VIDEO_CTRL_HIDE       = WM_APP + 76;
constexpr UINT WM_QL_VIDEO_CTRL_SHOW       = WM_APP + 77;
constexpr UINT WM_QL_VIDEO_CTRL_CLOSE      = WM_APP + 78;
constexpr UINT WM_QL_VIDEO_CTRL_UPDATE     = WM_APP + 79; // 通知 MFPlay UpdateVideo

/// 编码/解码进度消息的 wParam 位布局（支持 64-bit 进程与 sessionId 低 16 位）
inline constexpr WPARAM packVideoProgressWParam(
    uint32_t sessionId, bool playing, bool muted, uint32_t volumePct) noexcept {
    const uint64_t sid = static_cast<uint64_t>(sessionId & 0xFFFFu);
    const uint64_t flags = (playing ? 1ULL : 0ULL) | (muted ? 2ULL : 0ULL);
    const uint64_t vol = static_cast<uint64_t>(volumePct > 100u ? 100u : volumePct) & 0xFFULL;
    return static_cast<WPARAM>((sid << 16) | (vol << 8) | flags);
}

inline constexpr void unpackVideoProgressWParam(
    WPARAM wParam, uint16_t& outSessionLow, bool& outPlaying, bool& outMuted, uint32_t& outVolumePct) noexcept {
    const uint64_t v = static_cast<uint64_t>(wParam);
    outSessionLow = static_cast<uint16_t>((v >> 16) & 0xFFFFULL);
    outVolumePct = static_cast<uint32_t>((v >> 8) & 0xFFULL);
    if (outVolumePct > 100u) outVolumePct = 100u;
    outPlaying = (v & 1ULL) != 0ULL;
    outMuted = (v & 2ULL) != 0ULL;
}

/// 判断扩展名（小写无点号）是否支持优先尝试 Windows 原生 MFPlay 硬件解码播放
bool isNativeVideoPlayableExtension(std::string_view lowerExtNoDot) noexcept;

/// 独立子进程入口：运行 `--worker=video-player --job=<path>`
int runQuickLookVideoPlayerWorker(const std::filesystem::path& jobJsonPath);

struct QuickLookVideoHostState {
    uint32_t sessionId = 0;
    bool active = false;
    bool ready = false;
    bool failed = false;
    bool ended = false;
    bool playing = false;
    bool muted = false;
    uint32_t volumePct = 80;
    uint64_t positionMs = 0;
    uint64_t durationMs = 0;
    uint32_t videoWidth = 0;
    uint32_t videoHeight = 0;
};

class QuickLookVideoHostClient {
public:
    QuickLookVideoHostClient() = default;
    ~QuickLookVideoHostClient();

    QuickLookVideoHostClient(const QuickLookVideoHostClient&) = delete;
    QuickLookVideoHostClient& operator=(const QuickLookVideoHostClient&) = delete;

    /// 启动隔离视频播放 Worker；notifyRelayHwnd 为主进程隐藏中继窗，ownerQuickLookHwnd 为 GPUI 窗（保活用）
    uint32_t startPlayback(
        HWND notifyRelayHwnd,
        HWND ownerQuickLookHwnd,
        const std::wstring& filePath,
        const RECT& screenRect,
        bool autoPlay,
        uint32_t volumePct,
        bool muted);

    void syncScreenRect(const RECT& screenRect, bool visible);
    void setVisible(bool visible);
    void play();
    void pause();
    void togglePlayPause();
    void seekMs(uint64_t targetMs);
    void setVolumePct(uint32_t volumePct);
    void setMuted(bool muted);

    /// 消息分发：由主进程隐藏中继窗收到 WM_QL_VIDEO_HOST_* 后转发
    void handleWorkerHwndMessage(uint32_t sessionId, HWND workerHwnd);
    bool handleWorkerStatusMessage(uint32_t sessionId, int statusCode, bool& outChanged);
    void handleWorkerDurationMessage(uint32_t sessionId, uint64_t durationMs);
    void handleWorkerProgressMessage(WPARAM packedWParam, uint64_t positionMs);
    void handleWorkerDimensionsMessage(uint32_t sessionId, uint32_t width, uint32_t height);
    bool handleWorkerClickMessage(uint32_t sessionId);

    /// 周期性看门狗检测（超时/崩溃退场时返回 true）
    bool pollHealthAndTimeout(uint64_t nowTickMs);

    bool isOwnedByActiveWorker(HWND hwnd) const noexcept;
    void stop();

    bool isActive() const noexcept { return m_process != nullptr; }
    bool isReady() const noexcept { return m_process != nullptr && m_state.ready; }
    QuickLookVideoHostState snapshotState() const noexcept { return m_state; }

private:
    void cleanupJobFile();

    HANDLE m_process = nullptr;
    DWORD m_workerPid = 0;
    HWND m_workerHwnd = nullptr;
    uint32_t m_nextSessionId = 1;
    uint64_t m_launchTickMs = 0;
    bool m_visible = false;
    RECT m_lastScreenRect{0, 0, 0, 0};
    std::filesystem::path m_jobFilePath;
    QuickLookVideoHostState m_state{};
};

} // namespace tools3000::ui

#endif // TOOLS3000_UI_QUICKLOOKVIDEOHOST_H
