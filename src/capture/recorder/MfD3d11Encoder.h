#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MfD3d11Encoder.h — Windows 原生 D3D11 + Media Foundation 真实 GPU 硬件编码后端
//
// 职责：
//   1. 轨道 2 纯 Windows 原生硬件编码通道（零外部编解码库依赖，x64 & ARM64 通用）；
//   2. 通过 MFT_ENUM_FLAG_HARDWARE 显式枚举真实硬件 H.264/HEVC MFT，并配合
//      IMFDXGIDeviceManager + ID3D11VideoProcessor (BGRA32 -> NV12 GPU 转换)
//      零拷贝写入 IMFSinkWriter，同时支持 AAC 48kHz 立体声音轨同步封装 MP4；
//   3. 双重防伪硬编核验（前置硬件 MFT 枚举 + 后置 IMFSinkWriterEx 实例审计）：
//      严禁静默回退微软软件 MFT 伪报硬编；硬件 MFT 不可用或被降级时立即返回失败；
//   4. 提供全仓统一的真实硬件/软件编码器能力探测函数 probeRecordingEncoderCapabilities()。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_MFD3D11ENCODER_H
#define TOOLS3000_CAPTURE_MFD3D11ENCODER_H

#include "capture/core/CaptureBackend.h"

#include <cstdint>
#include <memory>
#include <string>
#include <vector>

namespace tools3000::capture {

/// 原生 Media Foundation D3D11 硬件编码器统一编码器标识符（以 _mf 结尾天然兼容策略缓存与熔断）
inline constexpr const char* kMfD3d11H264EncoderId = "h264_d3d11_mf";
inline constexpr const char* kMfD3d11HevcEncoderId = "hevc_d3d11_mf";

/// 原生 D3D11 + Media Foundation 目标视频编解码格式
enum class MfVideoCodec : int {
    H264 = 0,
    Hevc = 1,
};

/// 原生 D3D11 + Media Foundation 硬件 MFT 探测结果（只读诊断）
struct MfHardwareEncoderProbeResult {
    bool mfRuntimeAvailable = false;
    bool d3d11Available = false;
    bool h264HardwareMftAvailable = false;
    bool hevcHardwareMftAvailable = false;
    uint32_t adapterVendorId = 0;
    uint32_t adapterDeviceId = 0;
    std::string adapterName;
    std::vector<std::string> h264MftNames;
    std::vector<std::string> hevcMftNames;
    std::string detailError;
};

/// 面向设置页与诊断接口的全量真实录屏编码器能力报告（严禁伪报硬编）
struct RecordingEncoderCapabilityReport {
    bool hardwareAvailable = false;
    std::string preferredBackend;          // 例如 h264_nvenc / h264_d3d11_mf / libx264
    std::string preferredLabel;            // 例如 NVENC / D3D11 MF / libx264
    std::string adapterName;               // 主硬件显卡真实名称
    std::string adapterVendor = "unknown"; // nvidia / amd / intel / unknown
    bool nativeD3d11H264 = false;
    bool nativeD3d11Hevc = false;
    std::vector<std::string> nativeMftNames;
    std::vector<std::string> ffmpegHardwareCodecs; // 仅包含当前 FFmpeg DLL 真实编入且匹配当前显卡厂商的独立硬编
    std::vector<std::string> softwareCodecs;       // libx264 / libopenh264 / libx265 / libvpx-vp9
    std::vector<std::string> blockedCodecs;        // 当前环境中处于熔断期的编码器
    std::string diagnosticDetail;
};

/// 探测本机真实可用的 D3D11 设备与 MFT_ENUM_FLAG_HARDWARE 硬件视频编码器（动态加载 MF DLL，零崩溃）
MfHardwareEncoderProbeResult probeMfD3d11HardwareEncoders() noexcept;

/// 探测本机全量录屏编码能力（原生 D3D11 硬件 MFT + FFmpeg 编译期独立硬编 + 软编兜底）
RecordingEncoderCapabilityReport probeRecordingEncoderCapabilities() noexcept;

/// 判定 MFT 友好名称是否属于微软软件编码器（防御误判软编为硬编）
bool isMicrosoftSoftwareVideoMftName(const std::string& friendlyName) noexcept;

/// 纯 Windows 原生 D3D11 + Media Foundation 硬件编码器（仅在真实硬件 MFT 核验通过后启用）
class MfD3d11Encoder {
public:
    struct Config {
        MfVideoCodec codec = MfVideoCodec::H264;
        int width = 0;
        int height = 0;
        int fps = 30;
        int64_t bitrateBps = 8'000'000;
        bool enableAudio = false;
        int audioSampleRate = 48000;
        int audioChannels = 2;
        std::string outputPathUtf8;
    };

    struct InitInfo {
        bool ok = false;
        bool hardwareVerified = false;
        bool videoProcessorGpuCsc = false;
        bool audioEnabled = false;
        int audioFrameSamples = 1024;
        std::string encoderId;
        std::string mftFriendlyName;
        std::string adapterName;
        std::string audioEncoderName;
        std::string error;
    };

    MfD3d11Encoder();
    ~MfD3d11Encoder();

    MfD3d11Encoder(const MfD3d11Encoder&) = delete;
    MfD3d11Encoder& operator=(const MfD3d11Encoder&) = delete;

    /// 编码参数合法性边界校验（纯函数，便于单测直接覆盖）
    static bool validateConfig(const Config& cfg, std::string& outError) noexcept;

    /// 初始化 D3D11 设备、硬件 MFT 与 MP4 SinkWriter；若无法核实真实硬件 MFT 则返回 false
    bool initialize(const Config& cfg, InitInfo& outInfo);

    /// 写入一帧 BGRA32 或 BGR24 视频帧（优先经 D3D11 VideoProcessor 零拷贝转 NV12）
    bool writeVideoFrame(
        const uint8_t* data,
        int width,
        int height,
        int stride,
        CapturePixelFormat format,
        int64_t pts,
        bool isKeyFrame);

    /// 写入一块交错 float32 PCM 立体声音频帧并编码为 AAC
    bool writeAudioSamples(
        const float* interleavedFloatPcm,
        int nbSamples,
        int channels,
        int64_t pts);

    /// 冲刷编码缓冲、写入 MP4 封装尾并安全关闭字节流
    bool finalize(bool& outCloseOk);

    /// 中止编码并立即释放全部 D3D11 / Media Foundation / 文件句柄资源
    void abortAndClose();

    bool isActive() const noexcept;
    bool isAudioEnabled() const noexcept;
    bool isHardwareVerified() const noexcept;

private:
    struct Impl;
    std::unique_ptr<Impl> m_impl;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_MFD3D11ENCODER_H
