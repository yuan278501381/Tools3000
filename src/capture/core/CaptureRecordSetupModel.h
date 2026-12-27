#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureRecordSetupModel.h — 录屏准备模型、文件剪贴板与完成 Toast 工具
//
// 职责:
//   1. 定义录屏范围模式、窗口/显示器候选结构、录制准备底座与 RecordSetupOptions；
//   2. 提供画质档位与码率互转、录屏文件有效性校验、CF_HDROP 载荷构造与剪贴板写入；
//   3. 提供录屏完成 Toast 文案格式化与 RecordSelectionCallback 回调契约。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURE_RECORD_SETUP_MODEL_H
#define TOOLS3000_CAPTURE_CAPTURE_RECORD_SETUP_MODEL_H

#include "capture/core/CaptureRecordTypes.h"
#include "capture/core/ScreenCapture.h"
#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <shlobj.h>
#include <d2d1.h>

#include <algorithm>
#include <cstdint>
#include <cstring>
#include <filesystem>
#include <functional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::capture {

inline int recordBitrateToQualityLevel(int bitrateMbps) noexcept {
    if (bitrateMbps <= 4) return 0;
    if (bitrateMbps <= 8) return 1;
    if (bitrateMbps <= 16) return 2;
    return 3;
}

inline int recordQualityLevelToBitrateMbps(int qualityLevel) noexcept {
    switch (qualityLevel) {
        case 0: return 4;
        case 1: return 8;
        case 2: return 16;
        default: return 32;
    }
}

/// 录屏录制范围模式单一事实源（选区域 / 选独立窗口 / 选全屏）
enum class RecordScopeMode {
    Region = 0,     // 自由选区录制
    Window = 1,     // WGC 独立窗口防遮挡录制
    Fullscreen = 2, // 整屏 / 指定显示器全屏录制
};

struct RecordWindowCandidate {
    HWND hwnd = nullptr;
    uint32_t processId = 0;
    std::wstring processName;
    std::wstring title;
    RECT screenBounds{}; // 屏幕绝对物理坐标
};

struct RecordMonitorCandidate {
    HMONITOR hmon = nullptr;
    std::wstring label;
    RECT screenBounds{}; // 屏幕绝对物理坐标
    bool isPrimary = false;
};

struct RecordModeDockState {
    D2D1_RECT_F dockRect{};
    D2D1_RECT_F btnRegionRect{};
    D2D1_RECT_F btnWindowRect{};
    D2D1_RECT_F btnFullscreenRect{};
    int hoveredIndex = -1; // 0=Region, 1=Window, 2=Fullscreen
};

struct RecordSetupOptions {
    RecordScopeMode scopeMode = RecordScopeMode::Region;
    RecordFormat format = RecordFormat::MP4_H264;
    RecordFormat preferredVideoFormat = RecordFormat::MP4_H264; // 记忆原视频编码器（切 GIF 后再切回视频不丢失 H.265/WebM）
    int fps = 30;         // 15, 30, 60
    int qualityLevel = 1; // 0: 流畅 (4Mbps), 1: 高清 (8Mbps), 2: 超清 (16Mbps), 3: 原画 (32Mbps)
    int bitrateMbps = 8;  // 真实目标码率 (Mbps)，单一事实源直通编码器，绝不被三档硬编码覆盖
    bool showClickEffects = false;
    bool showClickZoom = true;
    bool includeKeycast = true;
    bool captureSystemAudio = kDefaultCaptureSystemAudio;
    bool captureMicrophone = kDefaultCaptureMicrophone;
    std::string microphoneDeviceId; // 空串 = 跟随 Windows 系统默认麦克风
    std::vector<std::pair<std::string, std::wstring>> cachedMicDevices; // 展开菜单时按需枚举的麦克风列表缓存 (id, friendlyName)
    std::wstring cachedDefaultMicName;
    std::vector<RecordWindowCandidate> cachedWindows;   // 进入录屏取景前预采集的可录制窗口快照
    std::vector<RecordMonitorCandidate> cachedMonitors; // 进入录屏取景前预采集的显示器列表快照
    int zoomEffectMode = 1;        // 0: 无缩放, 1: 2D 缩放, 2: 3D 运镜
    int countdownSeconds = 3;      // 0, 3, 5
    bool hideDesktopIcons = false; // 录制期间自动隐藏桌面图标
    bool hideTaskbar = false;      // 录制期间自动隐藏任务栏
    bool typingAutoZoom = false;   // 打字自动缩放（默认关闭）
    bool voiceEnhance = true;      // 麦克风人声降噪增强（默认开启）
    bool studioMode = true;        // true = 录后进入演播室精修；false = 极简原样直出（跳过演播室与运镜）
    int savedZoomEffectMode = 1;   // 单次会话切关再切开演播室时无损恢复自动运镜档位（绝不写回全局配置）
    bool requestOpenMoreSettings = false;
    bool requestReselectRegion = false;
    HWND targetWindowHwnd = nullptr;        // 检测/锁定的顶层窗口 HWND（非空时可一键开启 WGC 独立窗口防遮挡录制）
    std::wstring targetWindowTitle;         // 锁定窗口标题摘要
    bool lockTargetWindow = false;          // true = WGC 独立窗口硬件录制；false = 普通区域录制
    bool captureTargetAppAudioOnly = true;  // 窗口录制且开启系统声音时，通过 WASAPI Process Loopback 仅录制目标窗口声音

    /// 按全局默认设置初始化本次会话的演播室开关与运镜档位（只读配置，绝不写回全局默认配置）
    void initStudioSessionFromDefaults(bool defaultStudioMode, bool defaultAutoZoom, int defaultZoomMode) noexcept {
        const int clampedZoom = std::clamp(defaultZoomMode, 0, 2);
        savedZoomEffectMode = defaultAutoZoom ? (clampedZoom == 0 ? 1 : clampedZoom) : 0;
        studioMode = defaultStudioMode;
        zoomEffectMode = studioMode ? savedZoomEffectMode : 0;
    }

    /// 切换本次录制会话的「进入演播室」覆盖开关（仅修改本结构体，绝不污染全局默认配置）
    bool toggleSessionStudioMode() noexcept {
        if (format == RecordFormat::GIF) {
            return studioMode;
        }
        if (studioMode) {
            if (zoomEffectMode != 0) {
                savedZoomEffectMode = zoomEffectMode;
            }
            studioMode = false;
            zoomEffectMode = 0;
        } else {
            studioMode = true;
            zoomEffectMode = savedZoomEffectMode;
        }
        return studioMode;
    }
};

/// 校验待复制到剪贴板的录屏文件：必须存在、为常规文件且大小 > 0 字节
[[nodiscard]] inline bool isValidNonEmptyRecordingFile(const std::wstring& filePath) noexcept {
    if (filePath.empty()) return false;
    std::error_code ec;
    const std::filesystem::path fsPath(filePath);
    if (!std::filesystem::exists(fsPath, ec) || ec) return false;
    if (!std::filesystem::is_regular_file(fsPath, ec) || ec) return false;
    const auto sz = std::filesystem::file_size(fsPath, ec);
    return !ec && sz > 0;
}

/// 构造标准 Windows CF_HDROP (DROPFILES, fWide=TRUE, 双 NULL 终止 UTF-16) 字节载荷
[[nodiscard]] inline std::vector<std::uint8_t> buildDropFilesClipboardPayload(const std::wstring& filePath) {
    if (filePath.empty()) return {};
    const std::size_t charCount = filePath.size() + 2; // path + '\0' + '\0'
    const std::size_t totalBytes = sizeof(DROPFILES) + charCount * sizeof(wchar_t);
    std::vector<std::uint8_t> payload(totalBytes, 0);
    DROPFILES drop{};
    drop.pFiles = static_cast<DWORD>(sizeof(DROPFILES));
    drop.fWide = TRUE;
    std::memcpy(payload.data(), &drop, sizeof(DROPFILES));
    std::memcpy(payload.data() + sizeof(DROPFILES), filePath.c_str(), filePath.size() * sizeof(wchar_t));
    return payload;
}

/// 将已落盘且非空的录屏视频/动图文件以标准 CF_HDROP 安全写入剪贴板（严格经 ScopedClipboardSession 加锁）
[[nodiscard]] inline bool copyRecordingFileToClipboard(const std::wstring& filePath, HWND owner = nullptr) {
    if (!isValidNonEmptyRecordingFile(filePath)) return false;

    const std::filesystem::path fsPath(filePath);
    if (_wcsicmp(fsPath.extension().c_str(), L".gif") == 0) {
        if (tools3000::core::WinUtils::copyGifToClipboard(filePath, owner)) {
            return true;
        }
    }

    const auto payload = buildDropFilesClipboardPayload(filePath);
    if (payload.empty()) return false;

    HGLOBAL hGlobal = GlobalAlloc(GHND | GMEM_SHARE, payload.size());
    if (!hGlobal) return false;
    void* locked = GlobalLock(hGlobal);
    if (!locked) {
        GlobalFree(hGlobal);
        return false;
    }
    std::memcpy(locked, payload.data(), payload.size());
    GlobalUnlock(hGlobal);

    HWND temporaryOwner = nullptr;
    if (!owner || !IsWindow(owner)) {
        temporaryOwner = CreateWindowExW(
            0, L"STATIC", L"Tools3000 Recording Clipboard Owner", 0,
            0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
        owner = temporaryOwner;
    }
    if (!owner) {
        GlobalFree(hGlobal);
        return false;
    }
    struct TempOwnerGuard {
        HWND hwnd = nullptr;
        ~TempOwnerGuard() { if (hwnd) DestroyWindow(hwnd); }
    } tempOwnerGuard{temporaryOwner};

    tools3000::core::ScopedClipboardSession clipSession;
    if (!clipSession.open(owner, 10, 15)) {
        GlobalFree(hGlobal);
        return false;
    }
    if (!EmptyClipboard() || !SetClipboardData(CF_HDROP, hGlobal)) {
        GlobalFree(hGlobal);
        return false;
    }
    return true;
}

/// 按 /recording/copyToClipboard 设置决定是否自动复制最终录屏视频文件到剪贴板
[[nodiscard]] inline bool maybeAutoCopyRecordingFileToClipboard(
    const std::string& filePathUtf8, HWND owner = nullptr) {
    if (filePathUtf8.empty()) return false;
    if (!tools3000::core::ConfigManager::instance().get<bool>("/recording/copyToClipboard", false)) {
        return false;
    }
    const std::wstring widePath = tools3000::core::WinUtils::utf8ToWstring(filePathUtf8);
    const bool copied = copyRecordingFileToClipboard(widePath, owner);
    if (copied) {
        LOG_INFO("Recording file auto-copied to clipboard (CF_HDROP): {}", filePathUtf8);
    } else {
        LOG_WARN("Failed to auto-copy recording file to clipboard: {}", filePathUtf8);
    }
    return copied;
}

/// 统一生成录屏完成 Toast 文案（区分直接保存 / 演播室导出 / 异常保护停录与自动复制剪贴板状态）
[[nodiscard]] inline std::wstring formatRecordingSavedToast(
    bool isZh, bool studioExported, bool copiedToClipboard, std::string_view stopReason = {}) {
    if (stopReason == "gif_wechat_limit") {
        return copiedToClipboard
            ? tools3000::core::trWCstrFor(isZh, L"GIF 已达 20MB 上限并已复制到剪贴板", L"GIF reached 20 MB limit, saved and copied to clipboard")
            : tools3000::core::trWCstrFor(isZh, L"GIF 已达 20MB 上限并自动保存", L"GIF reached 20 MB limit and saved");
    }
    if (stopReason == "low_disk_space" || stopReason == "disk_space_query_failed") {
        return copiedToClipboard
            ? tools3000::core::trWCstrFor(isZh, L"磁盘空间不足，已保存并复制到剪贴板", L"Low disk space; recording saved and copied to clipboard")
            : tools3000::core::trWCstrFor(isZh, L"磁盘空间不足，已保存当前录屏", L"Low disk space, recording saved");
    }
    if (!stopReason.empty()) {
        return copiedToClipboard
            ? tools3000::core::trWCstrFor(isZh, L"录屏已停止保存并复制到剪贴板", L"Recording stopped, saved and copied to clipboard")
            : tools3000::core::trWCstrFor(isZh, L"录屏已停止并保存", L"Recording stopped and saved");
    }
    if (studioExported) {
        return copiedToClipboard
            ? tools3000::core::trWCstrFor(isZh, L"演播室成片已导出并复制到剪贴板", L"Studio export saved and copied to clipboard")
            : tools3000::core::trWCstrFor(isZh, L"演播室成片已导出并保存", L"Studio export completed and saved");
    }
    return copiedToClipboard
        ? tools3000::core::trWCstrFor(isZh, L"录屏已保存并复制到剪贴板", L"Recording saved and copied to clipboard")
        : tools3000::core::trWCstrFor(isZh, L"录屏已保存", L"Recording saved");
}

using RecordSelectionCallback = std::function<void(const CaptureRegion& region, const RecordSetupOptions& options)>;

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTURE_RECORD_SETUP_MODEL_H
