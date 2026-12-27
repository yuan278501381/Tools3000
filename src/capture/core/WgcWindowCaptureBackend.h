#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// WgcWindowCaptureBackend — 基于 Windows.Graphics.Capture (Win10 1903+) 的
// 独立窗口硬件录制后端
//
// 核心特性:
//   1. 通过 IGraphicsCaptureItemInterop::CreateForWindow 直接捕获目标窗口 DWM 表面，
//      窗口被完全遮挡或置底后台运行时仍 60FPS 纯净录制，不穿帮其他应用；
//   2. Win11 / Win10 2004+ 自动调用 IGraphicsCaptureSession3::put_IsBorderRequired(false)
//      隐藏系统黄色录制边框；
//   3. 目标窗口动态缩放时自动等比 Letterbox 居中适配固定编码分辨率；
//   4. 目标窗口真正最小化 (IsIconic) 时保持最后一帧不断流，配合 WASAPI 音频全程不中断；
//   5. 目标窗口被关闭销毁 (!IsWindow) 时优雅返回终止信号，触发自动封尾保存。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_WGCWINDOWCAPTUREBACKEND_H
#define TOOLS3000_CAPTURE_WGCWINDOWCAPTUREBACKEND_H

#include "capture/core/CaptureBackend.h"

#include <windows.h>
#include <cstdint>
#include <memory>
#include <string>
#include <vector>

namespace tools3000::capture {

/// 纯函数：计算源窗口尺寸等比缩放居中嵌入固定目标画布的 Letterbox 矩形
struct LetterboxRect {
    int x = 0;
    int y = 0;
    int width = 0;
    int height = 0;
};

inline LetterboxRect computeWindowLetterboxRect(
    int srcWidth, int srcHeight, int dstWidth, int dstHeight) noexcept {
    if (srcWidth <= 0 || srcHeight <= 0 || dstWidth <= 0 || dstHeight <= 0) {
        return {};
    }
    if (srcWidth == dstWidth && srcHeight == dstHeight) {
        return {0, 0, dstWidth, dstHeight};
    }
    const double scaleX = static_cast<double>(dstWidth) / static_cast<double>(srcWidth);
    const double scaleY = static_cast<double>(dstHeight) / static_cast<double>(srcHeight);
    const double scale = (scaleX < scaleY) ? scaleX : scaleY;
    int fitW = static_cast<int>(srcWidth * scale + 0.5);
    int fitH = static_cast<int>(srcHeight * scale + 0.5);
    if (fitW < 1) fitW = 1;
    if (fitH < 1) fitH = 1;
    if (fitW > dstWidth) fitW = dstWidth;
    if (fitH > dstHeight) fitH = dstHeight;
    return {
        (dstWidth - fitW) / 2,
        (dstHeight - fitH) / 2,
        fitW,
        fitH
    };
}

/// 可用于独立窗口录制的顶层窗口信息
struct CapturableWindowInfo {
    HWND hwnd = nullptr;
    DWORD processId = 0;
    std::string processName;
    std::string title;
    int x = 0;
    int y = 0;
    int width = 0;
    int height = 0;
};

/// 检测当前 Windows 系统是否支持 Windows.Graphics.Capture 独立窗口捕获 (Win10 1903+)
bool isWgcWindowCaptureSupported() noexcept;

/// 判定单个 HWND 是否为可合法录制的普通顶层应用窗口（排除桌面/任务栏/工具浮层/自身遮罩）
bool isCapturableTopLevelWindow(HWND hwnd) noexcept;

/// 枚举当前桌面所有可录制的可见顶层窗口（按 Z-Order 从前到后排序）
std::vector<CapturableWindowInfo> enumerateCapturableWindows();

/// 创建针对指定窗口的 WGC 硬件捕获后端
std::unique_ptr<ICaptureBackend> createWgcWindowCaptureBackend(
    HWND targetWindow, bool includeCursor = true);

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_WGCWINDOWCAPTUREBACKEND_H
