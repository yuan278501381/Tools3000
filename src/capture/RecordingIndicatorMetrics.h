#pragma once
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"
#include <dwrite.h>
#include <wrl/client.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>

namespace tools3000::capture {

/// 录屏倒计时视觉与动效单一事实源（逻辑像素 DIP，96 DPI 基准）
/// 方案 B：电影片头级极简曜石磨砂微晶数字脉冲（无进度环、无表盘刻度）
struct CountdownVisualMetrics {
    static constexpr int kWindowWidthCompact = 220;        // 仅微提示胶囊时的逻辑宽度
    static constexpr int kWindowWidthWithTip = 360;        // 含演播室动效微提示时的逻辑宽度
    static constexpr int kWindowHeight = 204;              // 整体逻辑高度（含外扩涟漪、柔影与微提示）
    static constexpr float kCardSize = 120.0f;             // 居中曜石圆角方徽章边长 (116~124 DIP)
    static constexpr float kCardCornerRadius = 28.0f;      // Squircle 视觉圆角半径 (28~30 DIP)
    static constexpr float kCardCenterY = 86.0f;           // 徽章中心纵坐标（顶留白 26 DIP）
    static constexpr float kDigitFontSize = 58.0f;         // 中心等宽无衬线数字字号 (56~60 DIP)
    static constexpr float kHintFontSize = 12.5f;          // 底部状态微提示字号（>= 12px）
    static constexpr float kHintKeyFontSize = 12.0f;       // 底部键帽字号（>= 12px）
    static constexpr float kHintPillHeight = 26.0f;        // 底部微提示胶囊高度
    static constexpr float kHintTopGap = 16.0f;            // 徽章底边到微提示胶囊顶边间距
    static constexpr float kPulseDurationMs = 520.0f;      // 切拍单圈微光涟漪扩散时长
    static constexpr float kPulseFadeInMs = 35.0f;         // 涟漪起笔防硬闪微淡入时长
    static constexpr float kPulseMaxExpand = 18.0f;        // 涟漪最大同心外扩距离 (DIP)
    static constexpr float kPulsePeakAlpha = 0.34f;        // 涟漪峰值透明度（极度克制）
    static constexpr float kPulseStrokeStart = 1.25f;      // 涟漪初始细线宽 (DIP)
    static constexpr float kPulseStrokeEnd = 0.90f;        // 涟漪末段细线宽 (DIP)
    static constexpr float kCardPulseDurationMs = 260.0f;  // 徽章切拍极微脉冲周期
    static constexpr float kDigitEnterMs = 220.0f;         // 数字弹性微缩定焦入场时长
    static constexpr float kDigitAlphaEnterMs = 130.0f;    // 数字透明度平滑显现时长
    static constexpr float kDigitExitStartMs = 780.0f;     // 数字末尾平滑微缩淡出起点
    static constexpr float kDigitExitDurationMs = 210.0f;  // 数字末尾淡出时长
    static constexpr float kRecDotBreathPeriodMs = 1400.0f; // 底部珊瑚红待命指示点呼吸周期
};

/// 单帧倒计时物理动效采样快照（纯数据，便于渲染与单测共享验证）
struct CountdownFrameMotion {
    float cardScale = 1.0f;     // 徽章切拍轻盈微脉冲缩放
    float pulseExpand = 0.0f;   // 单圈微光涟漪外扩距离 (DIP)
    float pulseAlpha = 0.0f;    // 单圈微光涟漪透明度 (0 = 静默不绘)
    float pulseStroke = 1.25f;  // 单圈微光涟漪线宽 (DIP)
    float digitScale = 1.0f;    // 中心数字电影焦段缩放
    float digitAlpha = 1.0f;    // 中心数字透明度
    float digitOffsetY = 0.0f;  // 中心数字微距垂直位移 (DIP)
    float recDotAlpha = 0.85f;  // 底部珊瑚红微呼吸圆点透明度
};

inline CountdownFrameMotion evaluateCountdownMotion(float subSecMs, float totalElapsedMs) noexcept {
    CountdownFrameMotion m{};
    const float clampedSubMs = (std::max)(0.0f, subSecMs);
    const float clampedTotalMs = (std::max)(0.0f, totalElapsedMs);
    constexpr float kPi = 3.14159265f;
    constexpr float kTwoPi = 6.28318530f;

    // 1. 徽章本体极克制切拍微脉冲 (1.00 -> ~1.017 -> 1.00)
    const float cardT = std::clamp(clampedSubMs / CountdownVisualMetrics::kCardPulseDurationMs, 0.0f, 1.0f);
    m.cardScale = 1.0f + 0.022f * std::sin(cardT * kPi) * (1.0f - 0.45f * cardT);

    // 2. 切拍单圈极克制微光涟漪（仅前 520ms 轻柔舒展消散，后半拍绝对静谧）
    if (clampedSubMs < CountdownVisualMetrics::kPulseDurationMs) {
        const float pt = std::clamp(clampedSubMs / CountdownVisualMetrics::kPulseDurationMs, 0.0f, 1.0f);
        const float inv = 1.0f - pt;
        const float easeOut = 1.0f - inv * inv * inv;
        const float fadeIn = std::clamp(clampedSubMs / CountdownVisualMetrics::kPulseFadeInMs, 0.0f, 1.0f);
        const float fadeOut = (1.0f - easeOut) * (1.0f - 0.55f * easeOut);
        m.pulseExpand = 1.0f + (CountdownVisualMetrics::kPulseMaxExpand - 1.0f) * easeOut;
        m.pulseAlpha = CountdownVisualMetrics::kPulsePeakAlpha * fadeIn * fadeOut;
        m.pulseStroke = CountdownVisualMetrics::kPulseStrokeStart -
            (CountdownVisualMetrics::kPulseStrokeStart - CountdownVisualMetrics::kPulseStrokeEnd) * easeOut;
    } else {
        m.pulseExpand = CountdownVisualMetrics::kPulseMaxExpand;
        m.pulseAlpha = 0.0f;
        m.pulseStroke = CountdownVisualMetrics::kPulseStrokeEnd;
    }

    // 3. 中心数字三段式电影焦段曲线：弹性微缩入场 -> 稳态停留 -> 末尾平滑微缩淡出
    if (clampedSubMs < CountdownVisualMetrics::kDigitEnterMs) {
        const float u = std::clamp(clampedSubMs / CountdownVisualMetrics::kDigitEnterMs, 0.0f, 1.0f);
        const float damped = std::exp(-5.5f * u) * std::cos(u * 4.2f) * (1.0f - u);
        m.digitScale = 1.0f + 0.13f * damped;

        const float aU = std::clamp(clampedSubMs / CountdownVisualMetrics::kDigitAlphaEnterMs, 0.0f, 1.0f);
        const float alphaEase = 1.0f - (1.0f - aU) * (1.0f - aU);
        m.digitAlpha = 0.35f + 0.65f * alphaEase;

        const float invU = 1.0f - u;
        m.digitOffsetY = 3.5f * invU * invU * invU;
    } else if (clampedSubMs <= CountdownVisualMetrics::kDigitExitStartMs) {
        m.digitScale = 1.0f;
        m.digitAlpha = 1.0f;
        m.digitOffsetY = 0.0f;
    } else {
        const float v = std::clamp(
            (clampedSubMs - CountdownVisualMetrics::kDigitExitStartMs) /
                CountdownVisualMetrics::kDigitExitDurationMs,
            0.0f,
            1.0f);
        const float easeIn = v * v;
        m.digitScale = 1.0f - 0.12f * easeIn;
        m.digitAlpha = 1.0f - 0.78f * easeIn;
        m.digitOffsetY = -2.5f * easeIn;
    }

    // 4. 底部珊瑚红待命指示点连续柔和呼吸（跨拍连续不跳变）
    const float phase = std::fmod(clampedTotalMs, CountdownVisualMetrics::kRecDotBreathPeriodMs) /
        CountdownVisualMetrics::kRecDotBreathPeriodMs;
    m.recDotAlpha = 0.58f + 0.42f * (0.5f + 0.5f * std::sin(phase * kTwoPi));
    return m;
}

inline const wchar_t* resolveCountdownDigitFontFamily(IDWriteFactory* dwriteFactory) {
    if (dwriteFactory) {
        Microsoft::WRL::ComPtr<IDWriteFontCollection> fontCollection;
        if (SUCCEEDED(dwriteFactory->GetSystemFontCollection(fontCollection.GetAddressOf(), FALSE)) && fontCollection) {
            static constexpr const wchar_t* kDigitCandidates[] = {
                L"Segoe UI Variable Display",
                L"Segoe UI"
            };
            for (const wchar_t* candidate : kDigitCandidates) {
                UINT32 index = 0;
                BOOL exists = FALSE;
                if (SUCCEEDED(fontCollection->FindFamilyName(candidate, &index, &exists)) && exists) {
                    return candidate;
                }
            }
        }
    }
    return L"Segoe UI";
}

inline const wchar_t* resolveIndicatorFontFamily(IDWriteFactory* dwriteFactory) {
    if (dwriteFactory) {
        Microsoft::WRL::ComPtr<IDWriteFontCollection> fontCollection;
        if (SUCCEEDED(dwriteFactory->GetSystemFontCollection(fontCollection.GetAddressOf(), FALSE)) && fontCollection) {
            static constexpr const wchar_t* kCandidates[] = {
                L"Noto Sans SC",
                L"Source Han Sans SC",
                L"Microsoft YaHei UI",
                L"Segoe UI"
            };
            for (const wchar_t* candidate : kCandidates) {
                UINT32 index = 0;
                BOOL exists = FALSE;
                if (SUCCEEDED(fontCollection->FindFamilyName(candidate, &index, &exists)) && exists) {
                    return candidate;
                }
            }
        }
    }
    return L"Microsoft YaHei UI";
}

inline float indicatorDpiScale(HMONITOR monitor) {
    return tools3000::core::WinUtils::getUiScaleForMonitor(monitor);
}

inline int scaledIndicatorMetric(int value, float scale) {
    const float clamped = std::clamp(
        scale,
        tools3000::core::dpi::MinUserUiScale,
        tools3000::core::dpi::MaxEffectiveUiScale);
    return (std::max)(1, static_cast<int>(std::lround(static_cast<float>(value) * clamped)));
}

/// 判定录制指示器是否允许调整窗口宽度（#509）：
/// - 拖拽中一律禁止调整；
/// - 收缩时：若鼠标正悬停于指示器、正在按压按钮，或收缩幅度不足 24 DIP，一律拒绝收缩防抽搐/点偏；
/// - 扩容时：允许平滑扩容以防止最右侧停止按钮被裁切（悬停态配合 shouldRecenterRecordingBarOnResize 锁定左沿不平移）。
[[nodiscard]] constexpr bool shouldAllowRecordingBarResize(
    bool isDragging,
    bool isPointerHovering,
    bool hasPressedButton,
    int currentLogicalWidth,
    int desiredLogicalWidth) noexcept {
    if (isDragging || desiredLogicalWidth == currentLogicalWidth) {
        return false;
    }
    if (desiredLogicalWidth < currentLogicalWidth) {
        if (isPointerHovering || hasPressedButton) {
            return false;
        }
        if ((currentLogicalWidth - desiredLogicalWidth) < 24) {
            return false;
        }
    }
    return true;
}

/// 判定录制指示器改宽时是否允许重算水平居中平移：
/// 鼠标悬停或按压按钮期间绝对禁止水平平移窗口，确保按钮不漂移逃离光标。
[[nodiscard]] constexpr bool shouldRecenterRecordingBarOnResize(
    bool isDragging,
    bool isPointerHovering,
    bool hasPressedButton) noexcept {
    return !isDragging && !isPointerHovering && !hasPressedButton;
}

/// 判定录制完成态快捷浮岛是否已超时自动隐藏（悬停或按压按钮时暂缓关闭，防临门一脚消失）
[[nodiscard]] constexpr bool shouldAutoDismissCompletedIndicator(
    uint32_t elapsedMs,
    uint32_t autoDismissMs,
    bool isPointerHovering,
    bool hasPressedButton) noexcept {
    if (isPointerHovering || hasPressedButton) {
        return false;
    }
    return elapsedMs > autoDismissMs;
}

/// 录制指示器 32bpp 预乘透明 DIB 表面生命周期管理（供 UpdateLayeredWindow 与 ID2D1DCRenderTarget 复用）
inline void releaseLayeredDibHandles(
    HDC& dc,
    HBITMAP& dib,
    HGDIOBJ& oldBmp,
    void*& bits,
    int& w,
    int& h) noexcept {
    if (dc && oldBmp) {
        SelectObject(dc, oldBmp);
        oldBmp = nullptr;
    }
    if (dib) {
        DeleteObject(dib);
        dib = nullptr;
    }
    if (dc) {
        DeleteDC(dc);
        dc = nullptr;
    }
    bits = nullptr;
    w = 0;
    h = 0;
}

inline bool ensureLayeredDibHandles(
    int physW,
    int physH,
    HDC& dc,
    HBITMAP& dib,
    HGDIOBJ& oldBmp,
    void*& bits,
    int& w,
    int& h) noexcept {
    if (physW <= 0 || physH <= 0 || physW > 16384 || physH > 16384) return false;
    const size_t totalBytes = static_cast<size_t>(physW) * static_cast<size_t>(physH) * 4u;
    if (dc && dib && bits && w == physW && h == physH) {
        std::memset(bits, 0, totalBytes);
        return true;
    }
    releaseLayeredDibHandles(dc, dib, oldBmp, bits, w, h);
    HDC screenDc = GetDC(nullptr);
    if (!screenDc) return false;
    HDC memDc = CreateCompatibleDC(screenDc);
    if (!memDc) {
        ReleaseDC(nullptr, screenDc);
        return false;
    }
    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = physW;
    bmi.bmiHeader.biHeight = -physH;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    void* newBits = nullptr;
    HBITMAP newDib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &newBits, nullptr, 0);
    ReleaseDC(nullptr, screenDc);
    if (!newDib || !newBits) {
        if (newDib) DeleteObject(newDib);
        DeleteDC(memDc);
        return false;
    }
    oldBmp = SelectObject(memDc, newDib);
    std::memset(newBits, 0, totalBytes);
    dc = memDc;
    dib = newDib;
    bits = newBits;
    w = physW;
    h = physH;
    return true;
}

} // namespace tools3000::capture
