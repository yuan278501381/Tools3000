#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// RecordingIndicator — 录制状态指示器（悬浮工具条）
//
// 职责:
//   1. 录制中在屏幕顶部显示悬浮状态条
//   2. 动态测量并显示录制时间、超宽分辨率 (4K/8K)、多语言帧计数、暂停/停止按钮
//   3. 红色圆点闪烁动画提示录制中
//   4. 可拖拽移动
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_RECORDINGINDICATOR_H
#define TOOLS3000_CAPTURE_RECORDINGINDICATOR_H

#include "capture/core/FloatingGlassBar.h"
#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>
#include <atomic>
#include <cstdint>
#include <string>
#include <vector>
#include <atomic>
#include <functional>

namespace tools3000::capture {

/// 指示器按钮事件
using IndicatorAction = std::function<void()>;

/// 录制指示器自适应水平布局快照（逻辑像素，96 DPI 基准）
struct RecordingIndicatorLayout {
    D2D1_RECT_F statusRect{};
    D2D1_RECT_F timeRect{};
    D2D1_RECT_F resolutionRect{};
    D2D1_RECT_F frameRect{};
    RECT systemAudioBtn{};
    RECT microphoneBtn{};
    float separatorX = 0.0f;
    RECT sendToBackBtn{};
    RECT snapshotBtn{};
    RECT shortcutsBtn{};
    RECT pauseBtn{};
    RECT stopBtn{};
    int totalLogicalWidth = 380;
    int totalLogicalHeight = 40;
};

class RecordingIndicator {
public:
    static RecordingIndicator& instance();

    /// 初始化
    bool initialize(HINSTANCE hInstance);

    /// 关闭
    void shutdown();

    /// 显示指示器
    void show();

    /// 隐藏指示器
    void hide();

    /// 更新录制时间和帧数
    void update(double durationSec, int frameCount);

    /// 设置暂停状态
    void setPaused(bool paused);
    bool isPaused() const { return m_paused; }

    /// 设置录制选区几何信息（用于控制条智能吸附与常驻镂空发光呼吸线框）
    void setRecordingRegion(int x, int y, int width, int height, float cornerRadius = 0.0f);

    /// 清除录制选区
    void clearRecordingRegion();

    /// 获取录制状态条与录制选区避让矩形集合（供 ShortcutHintOverlay 碰撞避让）
    std::vector<RECT> avoidanceRects() const;

    /// 显示后台异步保存/封装状态（SAVING... / 保存中...），屏蔽录制控制按钮防重入
    void showSaving();
    bool isSaving() const noexcept { return m_saving; }

    /// 显示录制完成快捷响应浮岛卡片（支持一键打开文件夹、一键复制文件）
    void showCompleted(const std::string& filePath, double durationSec);
    bool isCompleted() const { return m_completed; }

    /// 响应全局明暗主题与强调色变更即时重绘
    void reloadTheme();

    /// 实时同步录制状态栏与呼吸边框的屏幕捕获排除属性 (hideIndicatorInCapture)
    void refreshCaptureAffinity();

    /// 判定当前是否应使用中文指示器文案（遵循 /general/language 配置与系统语言回退）
    static bool isChineseLanguagePreferred();

    /// 按语言格式化累计帧计数文案（中文: "{}帧", 英文: "1 frame" / "{} frames"，严格区别于实时帧率 fps）
    static std::wstring formatFrameCounterText(int frames, bool isChinese);

    /// 基于 DirectWrite GetMetrics 动态测算录制条各字段与按钮布局（未启用音频时自动紧凑收缩，4K/8K 超宽零截断）
    RecordingIndicatorLayout computeRecordingBarLayout(const std::wstring& statusStr,
                                                       const std::wstring& timeStr,
                                                       const std::wstring& resStr,
                                                       const std::wstring& frameStr,
                                                       bool showSystemAudio = false,
                                                       bool showMicrophone = false,
                                                       bool countingDown = false,
                                                       bool showSendToBack = false) const;

    /// 设置回调
    void onPause(IndicatorAction action) { m_onPause = std::move(action); }
    void onStop(IndicatorAction action) { m_onStop = std::move(action); }
    void onSnapshot(IndicatorAction action) { m_onSnapshot = std::move(action); }
    void onSendToBack(IndicatorAction action) { m_onSendToBack = std::move(action); }
    void onSystemAudioMute(IndicatorAction action) { m_onSystemAudioMute = std::move(action); }
    void onMicrophoneMute(IndicatorAction action) { m_onMicrophoneMute = std::move(action); }

    /// 倒计时圆盘分层窗口诊断与防退化测试探针
    HWND countdownHwnd() const noexcept { return m_countdownHwnd; }
    std::uint32_t lastCountdownCenterAlpha() const noexcept { return m_lastCountdownCenterAlpha.load(); }
    std::uint32_t countdownPresentedFrames() const noexcept { return m_countdownPresentedFrames.load(); }

private:
    enum class IndicatorButton : std::uint8_t {
        None = 0,
        PinGif,
        OpenFolder,
        CopyFile,
        Close,
        Shortcuts,
        Pause,
        Stop,
        SendToBack,
        Snapshot,
        SystemAudio,
        Microphone
    };

    static constexpr int kShadowPadXLogical = 18;
    static constexpr int kShadowPadTopLogical = 10;
    static constexpr int kShadowPadBottomLogical = 24;

    RecordingIndicator() = default;

    IndicatorButton hitTestButton(POINT logicalPt) const noexcept;
    RECT buttonRect(IndicatorButton btn) const noexcept;
    bool isButtonHitWithSlop(IndicatorButton btn, POINT logicalPt, int slopLogical = 4) const noexcept;
    void executeButtonAction(IndicatorButton btn);

    bool createWindow(HINSTANCE hInstance);
    bool createRenderResources();
    bool ensureLayeredSurface(int physW, int physH) noexcept;
    void releaseLayeredSurface() noexcept;
    RECT currentPanelScreenRect() const noexcept;
    POINT clientPhysicalToLogicalPanel(POINT physPt) const noexcept;
    void positionPanelWindow(int panelScreenX, int panelScreenY, int logicalW, bool showWindow, bool updateTopmost = false);
    bool ensureDWriteReady() const;
    float measureLogicalTextWidth(const std::wstring& text) const;
    void ensureWindowLogicalWidth(int desiredLogicalWidth);
    void releaseRenderResources();
    void render();

    /// 格式化时间为 HH:MM:SS
    std::wstring formatDuration(double seconds) const;

    static LRESULT CALLBACK indicatorWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    HWND m_hwnd = nullptr;
    HINSTANCE m_hInstance = nullptr;
    int m_logicalWidth = 380;
    bool m_paused = false;
    bool m_saving = false;
    bool m_completed = false;
    bool m_completedIsGif = false;
    std::string m_completedFilePath;
    DWORD m_completedShowTick = 0;
    double m_duration = 0.0;
    int m_frames = 0;
    float m_systemAudioPeak = 0.0f;
    float m_microphonePeak = 0.0f;
    bool m_systemAudioActive = false;
    bool m_microphoneActive = false;
    bool m_systemAudioMuted = false;
    bool m_microphoneMuted = false;
    bool m_countingDown = false;
    int m_countdownRemaining = 0;
    bool m_storageWarning = false;
    std::int64_t m_estimatedRemainingSec = -1;
    bool m_performanceLimited = false;
    double m_effectiveFps = 0.0;
    bool m_windowCaptureMode = false;
    bool m_targetWindowMinimized = false;
    bool m_windowInBackground = false;
    bool m_isDragging = false;
    POINT m_dragOffset{};
    IndicatorButton m_pressedButton = IndicatorButton::None;
    DWORD m_blinkTick = 0;    // 红点闪烁计时
    float m_dpiScale = 1.0f;

    // 录制态按键区域
    RECT m_shortcutsBtn{};
    RECT m_pauseBtn{};
    RECT m_stopBtn{};
    RECT m_snapshotBtn{};
    RECT m_sendToBackBtn{};
    RECT m_systemAudioBtn{};
    RECT m_microphoneBtn{};

    // 完成态按键区域
    RECT m_pinGifBtn{};
    RECT m_openFolderBtn{};
    RECT m_copyFileBtn{};
    RECT m_closeBtn{};

    // Hover 交互态
    bool m_hoverShortcuts = false;
    bool m_hoverPause = false;
    bool m_hoverStop = false;
    bool m_hoverSnapshot = false;
    bool m_hoverSendToBack = false;
    bool m_hoverSysAudio = false;
    bool m_hoverMic = false;
    bool m_hoverPinGif = false;
    bool m_hoverOpenFolder = false;
    bool m_hoverCopyFile = false;
    bool m_hoverClose = false;

    IndicatorAction m_onPause;
    IndicatorAction m_onStop;
    IndicatorAction m_onSnapshot;
    IndicatorAction m_onSendToBack;
    IndicatorAction m_onSystemAudioMute;
    IndicatorAction m_onMicrophoneMute;

    // D2D (预乘透明柔和阴影分层窗管线：UpdateLayeredWindow + ID2D1DCRenderTarget + 复用 DIB)
    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_renderTarget;
    FloatingGlassBar::BackdropCache m_backdropCache;
    HDC m_layeredDc = nullptr;
    HBITMAP m_layeredDib = nullptr;
    HGDIOBJ m_layeredOldBmp = nullptr;
    void* m_layeredBits = nullptr;
    int m_layeredW = 0;
    int m_layeredH = 0;
    RECT m_panelScreenRect{};
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_bgBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_textBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_subTextBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_redDotBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_recordingAuraBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_pausedAuraBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_pausedDotBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_btnBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_btnHoverBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_audioBrush;
    mutable Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    mutable Microsoft::WRL::ComPtr<IDWriteTextFormat> m_textFormat;
    mutable Microsoft::WRL::ComPtr<IDWriteTextFormat> m_subTextFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_btnTextFormat;

    // 常驻镂空发光呼吸线框
    bool createBorderWindow(HINSTANCE hInstance);
    void destroyBorderWindow();
    void updateBorderPulse();
    static LRESULT CALLBACK borderWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    HWND m_borderHwnd = nullptr;
    RECT m_recordingRegion{};
    float m_recordingCornerRadius = 0.0f;
    bool m_hasRecordingRegion = false;
    float m_borderPulse = 0.0f;

    // 视口居中 60FPS 极简磨砂数字脉冲倒计时窗口 (UpdateLayeredWindow + Direct2D 预乘抗锯齿)
    RECT computeTargetCountdownRect(float& outDpiScale) const;
    bool createCountdownWindow(HINSTANCE hInstance);
    void destroyCountdownWindow();
    void updateCountdownWindow();
    void renderCountdownLayered();
    static LRESULT CALLBACK countdownWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    HWND m_countdownHwnd = nullptr;
    ULONGLONG m_countdownStartTick = 0;
    ULONGLONG m_countdownDigitTick = 0;
    int m_countdownInitialTotal = 3;
    int m_countdownLastDigit = 0;
    bool m_highFreqCountdownTimer = false;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_countdownDCRT;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_countdownDigitFormat;
    Microsoft::WRL::ComPtr<IDWriteTypography> m_countdownDigitTypography;
    std::atomic<std::uint32_t> m_lastCountdownCenterAlpha{0};
    std::atomic<std::uint32_t> m_countdownPresentedFrames{0};
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_RECORDINGINDICATOR_H
