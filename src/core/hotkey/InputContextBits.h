#pragma once
#ifndef TOOLS3000_CORE_HOTKEY_INPUTCONTEXTBITS_H
#define TOOLS3000_CORE_HOTKEY_INPUTCONTEXTBITS_H

// ─────────────────────────────────────────────────────────────────────────────
// InputContextBits.h — 64-bit 全局输入仲裁上下文原子位图 (SSOT)
//
// 职责:
//   1. 统一承载暂停、全屏静默、远控让位、全局排除、截屏冻屏/遮罩、画图、
//      录屏回显、吸窗模态、系统锁屏与休眠等全部全局输入上下文状态；
//   2. 与 SharedInputCoherenceBlock::hostFlags 及 InputArbitrator 固定槽位
//      bypassContextMask 保持 1:1 单一事实源对齐。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors
// ─────────────────────────────────────────────────────────────────────────────

#include <cstdint>

namespace tools3000::core::InputContextBits {

// ── 单个上下文原子位定义（Bit 0 .. Bit 16，Bit 17..63 预留扩展）──────────────
inline constexpr uint64_t kNone                       = 0ULL;
inline constexpr uint64_t kKeyboardPaused             = 1ULL << 0;  // 键盘热键与非录键拦截暂停（hotkey.setPaused / 录制）
inline constexpr uint64_t kMousePaused                = 1ULL << 1;  // 鼠标常规手势/拖拽/映射暂停（独立于 Bit 0）
inline constexpr uint64_t kNativeCaptureActive        = 1ULL << 2;  // 原生录键高优先通道激活
inline constexpr uint64_t kFullscreenKeyboard         = 1ULL << 3;  // 全屏游戏/独立播放器键盘热键静默
inline constexpr uint64_t kFullscreenGestures         = 1ULL << 4;  // 全屏游戏/播放器手势与鼠标拦截静默
inline constexpr uint64_t kRemoteSuspended            = 1ULL << 5;  // 聚焦远控客户端，让位本地热键并启用穿透
inline constexpr uint64_t kForegroundExcluded         = 1ULL << 6;  // 当前前台进程命中全局免打扰排除应用名单
inline constexpr uint64_t kCaptureFreezeWindow        = 1ULL << 7;  // 截屏/贴图再标注冻屏准备窗口期（#580）
inline constexpr uint64_t kCaptureOverlayVisible      = 1ULL << 8;  // 常规截屏覆盖层活跃可见
inline constexpr uint64_t kScrollCaptureOverlayVisible= 1ULL << 9;  // 长截图覆盖层活跃可见
inline constexpr uint64_t kCaptureModalSuspended      = 1ULL << 10; // 截屏覆盖层模态挂起非录屏热键
inline constexpr uint64_t kCaptureTextEditing         = 1ULL << 11; // 截屏内文字工具编辑子模态
inline constexpr uint64_t kScreenAnnotatorDrawing     = 1ULL << 12; // 屏幕实时画图绘画态
inline constexpr uint64_t kRecordingMode              = 1ULL << 13; // 录屏按键回显全放行模式
inline constexpr uint64_t kWindowPickerModal          = 1ULL << 14; // ScreenWindowPicker 模态抓窗会话活跃
inline constexpr uint64_t kSystemSessionLocked        = 1ULL << 15; // Windows 锁屏/注销/断连中断态
inline constexpr uint64_t kSystemPowerSuspended       = 1ULL << 16; // 系统休眠/睡眠挂起态

// ── SSOT 组合掩码常量 ────────────────────────────────────────────────────────
inline constexpr uint64_t kAnyCaptureOverlayMask =
    kCaptureOverlayVisible | kScrollCaptureOverlayVisible;

inline constexpr uint64_t kAnyCaptureSharedCoherenceMask =
    kCaptureFreezeWindow | kCaptureOverlayVisible | kScrollCaptureOverlayVisible;

inline constexpr uint64_t kLocalHotkeysSuspendedMask =
    kFullscreenKeyboard | kRemoteSuspended;

inline constexpr uint64_t kSystemInterruptionMask =
    kSystemSessionLocked | kSystemPowerSuspended;

// 0 -> 1 上升沿触发键盘瞬态按键状态对称复位的上下文掩码
inline constexpr uint64_t kKeyboardTransientResetRisingMask =
    kKeyboardPaused | kFullscreenKeyboard | kRemoteSuspended |
    kWindowPickerModal | kSystemInterruptionMask;

} // namespace tools3000::core::InputContextBits

#endif // TOOLS3000_CORE_HOTKEY_INPUTCONTEXTBITS_H
