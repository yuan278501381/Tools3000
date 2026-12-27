#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureRecordTypes.h — 录屏格式枚举与音频采集默认开关 (SSOT)
//
// 职责:
//   1. 承载无重型依赖的 RecordFormat 枚举与默认音频采集开关常量；
//   2. 供 capture/core（CaptureRecordSetupModel）与 capture/recorder（ScreenRecorder）共用，
//      彻底消除 core -> recorder 逆向依赖。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURERECORDTYPES_H
#define TOOLS3000_CAPTURE_CAPTURERECORDTYPES_H

namespace tools3000::capture {

/// 录制格式
enum class RecordFormat {
    MP4_H264,   // MP4 + H.264 编码
    MP4_H265,   // MP4 + H.265/HEVC 编码
    WebM_VP9,   // WebM + VP9 编码
    GIF,        // GIF 动图
};

/// 录屏音频采集初始默认开关（单一事实源：默认开启系统声音，默认关闭麦克风以保护用户隐私）
inline constexpr bool kDefaultCaptureSystemAudio = true;
inline constexpr bool kDefaultCaptureMicrophone = false;

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTURERECORDTYPES_H
