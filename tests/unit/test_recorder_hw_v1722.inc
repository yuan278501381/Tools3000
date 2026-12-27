// ─────────────────────────────────────────────────────────────────────────────
// test_recorder_hw_v1722.inc — Issue #536 录屏双轨 GPU 硬编与严禁伪报硬编回归单测
//
// 覆盖范围（全平台零品牌显卡强依赖，x64 / ARM64 / 无独显 CI 均 100% 稳定通过）：
//   1. resolveActualHardwareEncoderFlag: 严禁 h264_mf/hevc_mf mfPass==1 软件回退或未核验通道伪报硬编；
//   2. isMicrosoftSoftwareVideoMftName: 精准拦截微软软件编码器名称，放行 NVIDIA/AMD/Intel 硬件 MFT；
//   3. buildDualTrackEncoderCandidatePlan & selectEncoderCandidateNames: 验证双轨（轨道 1 独立硬编 ->
//      轨道 2 原生 D3D11 MF -> 兼容 MF -> 软编兜底）排序、显卡厂商剪枝、熔断与模式隔离；
//   4. MfD3d11Encoder::validateConfig 与未激活态调用边界防护（零崩溃）；
//   5. probeMfD3d11HardwareEncoders / probeRecordingEncoderCapabilities / ScreenRecorder::capabilities
//      实机调用不变量核验；本机存在真实硬件 H.264 MFT 时追加原生 D3D11 MP4+AAC 端到端冒烟验证。
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/HdrToneMapGpu.h"
#include "capture/recorder/MfD3d11Encoder.h"
#include "capture/recorder/RecordEncodeWorker.h"
#include "capture/recorder/RecordEncoderPolicy.h"
#include "capture/recorder/ScreenRecorder.h"

#include <d3d11.h>
#include <wrl/client.h>

extern "C" {
#include <libavformat/avformat.h>
}

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstring>
#include <filesystem>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

TEST(RecorderHardwareDualTrackV1722Test, NeverFalselyReportsHardwareOnMediaFoundationPass1OrUnverified) {
    using namespace tools3000::capture;

    // 1. 彻底根治 h264_mf / hevc_mf 在 mfPass == 1 软件回退时伪报 hardwareEncoder = true
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("h264_mf", 1, true));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("h264_mf", 1, false));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("hevc_mf", 1, true));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("hevc_mf", 1, false));

    // 2. mfPass == 0 若未通过真实硬件 MFT 核验，同样绝不伪报硬编
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("h264_mf", 0, false));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("hevc_mf", 0, false));
    EXPECT_TRUE(resolveActualHardwareEncoderFlag("h264_mf", 0, true));
    EXPECT_TRUE(resolveActualHardwareEncoderFlag("hevc_mf", 0, true));

    // 3. 轨道 2 原生 D3D11 MF 仅在经过 IMFSinkWriterEx 真实硬件核验后才标 true
    EXPECT_FALSE(resolveActualHardwareEncoderFlag(kMfD3d11H264EncoderId, 0, false));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag(kMfD3d11HevcEncoderId, 0, false));
    EXPECT_TRUE(resolveActualHardwareEncoderFlag(kMfD3d11H264EncoderId, 0, true));
    EXPECT_TRUE(resolveActualHardwareEncoderFlag(kMfD3d11HevcEncoderId, 0, true));

    // 4. 轨道 1 独立硬件编码器始终为硬编；纯软编与空名始终为 false
    EXPECT_TRUE(resolveActualHardwareEncoderFlag("h264_nvenc", 0, false));
    EXPECT_TRUE(resolveActualHardwareEncoderFlag("h264_amf", 0, false));
    EXPECT_TRUE(resolveActualHardwareEncoderFlag("h264_qsv", 0, false));
    EXPECT_TRUE(resolveActualHardwareEncoderFlag("hevc_nvenc", 0, false));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("libx264", 0, true));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("libopenh264", 0, true));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("libx265", 0, true));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("mpeg4", 0, true));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("libvpx-vp9", 0, true));
    EXPECT_FALSE(resolveActualHardwareEncoderFlag("", 0, true));

    // 5. 微软软件视频编码器名称黑名单精确拦截
    EXPECT_TRUE(isMicrosoftSoftwareVideoMftName("Microsoft H264 Video Encoder MFT"));
    EXPECT_TRUE(isMicrosoftSoftwareVideoMftName("Microsoft H.264 Video Encoder MFT"));
    EXPECT_TRUE(isMicrosoftSoftwareVideoMftName("Microsoft H265 Video Encoder MFT"));
    EXPECT_TRUE(isMicrosoftSoftwareVideoMftName("Microsoft HEVC Video Encoder MFT"));
    EXPECT_FALSE(isMicrosoftSoftwareVideoMftName("NVIDIA H.264 Encoder MFT"));
    EXPECT_FALSE(isMicrosoftSoftwareVideoMftName("AMD h264 Hardware MFT Encoder"));
    EXPECT_FALSE(isMicrosoftSoftwareVideoMftName("Intel Quick Sync Video H.264 Encoder MFT"));
    EXPECT_FALSE(isMicrosoftSoftwareVideoMftName(""));
}

TEST(RecorderHardwareDualTrackV1722Test, DualTrackCandidatePlanOrderingVendorPruningAndModes) {
    using namespace tools3000::capture;

    auto indexOf = [](const std::vector<std::string>& list, const std::string& name) -> ptrdiff_t {
        const auto it = std::find(list.begin(), list.end(), name);
        return (it == list.end()) ? -1 : std::distance(list.begin(), it);
    };

    // 1. 策略命名天然兼容 RecordEncoderPolicy 熔断与格式降级纯函数
    EXPECT_TRUE(isHardwareEncoderCodecName(kMfD3d11H264EncoderId));
    EXPECT_TRUE(isHardwareEncoderCodecName(kMfD3d11HevcEncoderId));
    EXPECT_FALSE(isCodecFormatDowngraded(RecordFormat::MP4_H264, kMfD3d11H264EncoderId));
    EXPECT_FALSE(isCodecFormatDowngraded(RecordFormat::MP4_H265, kMfD3d11HevcEncoderId));

    // 2. NVIDIA H.264 Auto: 轨道 1 (h264_nvenc) -> 轨道 2 (h264_d3d11_mf) -> 兼容 MF (h264_mf) -> 软编 (libx264)
    const auto nvH264 = buildDualTrackEncoderCandidatePlan(
        RecordFormat::MP4_H264, 1920, 1080, RecordEncoderMode::Auto, GpuVendor::Nvidia, {});
    EXPECT_GE(indexOf(nvH264, "h264_nvenc"), 0);
    EXPECT_EQ(indexOf(nvH264, "h264_amf"), -1);
    EXPECT_EQ(indexOf(nvH264, "h264_qsv"), -1);
    EXPECT_GT(indexOf(nvH264, kMfD3d11H264EncoderId), indexOf(nvH264, "h264_nvenc"));
    EXPECT_GT(indexOf(nvH264, "h264_mf"), indexOf(nvH264, kMfD3d11H264EncoderId));
    EXPECT_GT(indexOf(nvH264, "libx264"), indexOf(nvH264, "h264_mf"));

    // 3. AMD H.264 Auto: 剪枝 nvenc/qsv，保留 amf -> h264_d3d11_mf -> h264_mf -> libx264
    const auto amdH264 = buildDualTrackEncoderCandidatePlan(
        RecordFormat::MP4_H264, 1920, 1080, RecordEncoderMode::Auto, GpuVendor::Amd, {});
    EXPECT_GE(indexOf(amdH264, "h264_amf"), 0);
    EXPECT_EQ(indexOf(amdH264, "h264_nvenc"), -1);
    EXPECT_EQ(indexOf(amdH264, "h264_qsv"), -1);
    EXPECT_GT(indexOf(amdH264, kMfD3d11H264EncoderId), indexOf(amdH264, "h264_amf"));

    // 4. Intel H.265 Auto: hevc_qsv -> hevc_d3d11_mf -> hevc_mf -> libx265/libx264
    const auto intelHevc = buildDualTrackEncoderCandidatePlan(
        RecordFormat::MP4_H265, 2560, 1440, RecordEncoderMode::Auto, GpuVendor::Intel, {});
    EXPECT_GE(indexOf(intelHevc, "hevc_qsv"), 0);
    EXPECT_EQ(indexOf(intelHevc, "hevc_nvenc"), -1);
    EXPECT_EQ(indexOf(intelHevc, "hevc_amf"), -1);
    EXPECT_GT(indexOf(intelHevc, kMfD3d11HevcEncoderId), indexOf(intelHevc, "hevc_qsv"));
    EXPECT_GT(indexOf(intelHevc, "hevc_mf"), indexOf(intelHevc, kMfD3d11HevcEncoderId));

    // 5. SoftwareOnly 零硬编（含原生 D3D11 MF）；HardwareOnly 零软编
    const auto swOnly = buildDualTrackEncoderCandidatePlan(
        RecordFormat::MP4_H264, 3840, 2160, RecordEncoderMode::SoftwareOnly, GpuVendor::Nvidia, {});
    EXPECT_EQ(indexOf(swOnly, kMfD3d11H264EncoderId), -1);
    EXPECT_EQ(indexOf(swOnly, "h264_nvenc"), -1);
    EXPECT_EQ(indexOf(swOnly, "h264_mf"), -1);
    EXPECT_GE(indexOf(swOnly, "libx264"), 0);

    const auto hwOnly = buildDualTrackEncoderCandidatePlan(
        RecordFormat::MP4_H264, 1920, 1080, RecordEncoderMode::HardwareOnly, GpuVendor::Amd, {});
    EXPECT_GE(indexOf(hwOnly, kMfD3d11H264EncoderId), 0);
    EXPECT_EQ(indexOf(hwOnly, "libx264"), -1);
    EXPECT_EQ(indexOf(hwOnly, "libopenh264"), -1);
    EXPECT_EQ(indexOf(hwOnly, "mpeg4"), -1);

    // 6. 单候选熔断隔离：仅跳过被熔断的 h264_d3d11_mf，不误伤其他候选
    const auto blockedD3d11 = buildDualTrackEncoderCandidatePlan(
        RecordFormat::MP4_H264, 1920, 1080, RecordEncoderMode::Auto, GpuVendor::Nvidia, {kMfD3d11H264EncoderId});
    EXPECT_EQ(indexOf(blockedD3d11, kMfD3d11H264EncoderId), -1);
    EXPECT_GE(indexOf(blockedD3d11, "h264_nvenc"), 0);
    EXPECT_GE(indexOf(blockedD3d11, "libx264"), 0);

    // 7. ScreenRecorder::selectEncoderCandidateNames 暴露轨道 2 原生 D3D11 通道且软件回退完全纯净
    const auto normalNames = ScreenRecorder::selectEncoderCandidateNames(RecordFormat::MP4_H264, false);
    EXPECT_GE(indexOf(normalNames, kMfD3d11H264EncoderId), 0);
    EXPECT_GE(indexOf(normalNames, "libx264"), 0);
    const auto swNames = ScreenRecorder::selectEncoderCandidateNames(RecordFormat::MP4_H264, true);
    EXPECT_EQ(indexOf(swNames, kMfD3d11H264EncoderId), -1);
    EXPECT_EQ(indexOf(swNames, "h264_mf"), -1);
    EXPECT_GE(indexOf(swNames, "libx264"), 0);
}

TEST(RecorderHardwareDualTrackV1722Test, MfD3d11EncoderConfigValidationAndInactiveGuards) {
    using namespace tools3000::capture;

    MfD3d11Encoder::Config valid{};
    valid.codec = MfVideoCodec::H264;
    valid.width = 1920;
    valid.height = 1080;
    valid.fps = 60;
    valid.bitrateBps = 10'000'000;
    valid.enableAudio = true;
    valid.audioSampleRate = 48000;
    valid.audioChannels = 2;
    valid.outputPathUtf8 = "C:/temp/test_output.mp4.partial";

    std::string err;
    EXPECT_TRUE(MfD3d11Encoder::validateConfig(valid, err)) << err;
    EXPECT_TRUE(err.empty());

    // 奇数尺寸、过小/过大尺寸、非法帧率、过低码率、空路径、不支持的音频参数全部精准拦截
    auto badOdd = valid;
    badOdd.width = 1921;
    EXPECT_FALSE(MfD3d11Encoder::validateConfig(badOdd, err));
    EXPECT_FALSE(err.empty());

    auto badSmall = valid;
    badSmall.height = 12;
    EXPECT_FALSE(MfD3d11Encoder::validateConfig(badSmall, err));

    auto badHuge = valid;
    badHuge.width = 10000;
    EXPECT_FALSE(MfD3d11Encoder::validateConfig(badHuge, err));

    auto badFps = valid;
    badFps.fps = 0;
    EXPECT_FALSE(MfD3d11Encoder::validateConfig(badFps, err));

    auto badBitrate = valid;
    badBitrate.bitrateBps = 50'000;
    EXPECT_FALSE(MfD3d11Encoder::validateConfig(badBitrate, err));

    auto badPath = valid;
    badPath.outputPathUtf8.clear();
    EXPECT_FALSE(MfD3d11Encoder::validateConfig(badPath, err));

    auto badAudioRate = valid;
    badAudioRate.audioSampleRate = 22050;
    EXPECT_FALSE(MfD3d11Encoder::validateConfig(badAudioRate, err));

    auto badAudioCh = valid;
    badAudioCh.audioChannels = 6;
    EXPECT_FALSE(MfD3d11Encoder::validateConfig(badAudioCh, err));

    // 未激活实例与非法配置初始化均应安全失败、零崩溃、零误报硬编
    MfD3d11Encoder enc;
    EXPECT_FALSE(enc.isActive());
    EXPECT_FALSE(enc.isHardwareVerified());
    MfD3d11Encoder::InitInfo info{};
    EXPECT_FALSE(enc.initialize(badOdd, info));
    EXPECT_FALSE(info.ok);
    EXPECT_FALSE(info.hardwareVerified);
    EXPECT_FALSE(info.error.empty());

    std::vector<uint8_t> dummyFrame(320 * 180 * 4, 0x40);
    std::vector<float> dummyPcm(1024 * 2, 0.0f);
    EXPECT_FALSE(enc.writeVideoFrame(dummyFrame.data(), 320, 180, 320 * 4, CapturePixelFormat::Bgra32, 0, true));
    EXPECT_FALSE(enc.writeAudioSamples(dummyPcm.data(), 1024, 2, 0));
    bool closeOk = true;
    EXPECT_FALSE(enc.finalize(closeOk));
    enc.abortAndClose();
}

TEST(RecorderHardwareDualTrackV1722Test, LiveHardwareProbeCapabilitiesAndConditionalEndToEndSmoke) {
    using namespace tools3000::capture;

    // 1. 实时探测硬件 MFT 与全量能力报告（在任何有/无 GPU 环境中均必须零崩溃）
    const auto mfProbe = probeMfD3d11HardwareEncoders();
    if (mfProbe.h264HardwareMftAvailable) {
        EXPECT_TRUE(mfProbe.mfRuntimeAvailable);
        EXPECT_TRUE(mfProbe.d3d11Available);
        EXPECT_FALSE(mfProbe.h264MftNames.empty());
        for (const auto& name : mfProbe.h264MftNames) {
            EXPECT_FALSE(isMicrosoftSoftwareVideoMftName(name)) << name;
        }
    }
    if (mfProbe.hevcHardwareMftAvailable) {
        EXPECT_TRUE(mfProbe.mfRuntimeAvailable);
        EXPECT_TRUE(mfProbe.d3d11Available);
        EXPECT_FALSE(mfProbe.hevcMftNames.empty());
        for (const auto& name : mfProbe.hevcMftNames) {
            EXPECT_FALSE(isMicrosoftSoftwareVideoMftName(name)) << name;
        }
    }

    const auto report = ScreenRecorder::encoderCapabilities();
    EXPECT_FALSE(report.preferredBackend.empty());
    EXPECT_FALSE(report.preferredLabel.empty());
    EXPECT_FALSE(report.softwareCodecs.empty());
    if (!report.hardwareAvailable) {
        EXPECT_FALSE(isHardwareEncoderCodecName(report.preferredBackend)) << report.preferredBackend;
    }

    const auto fullCaps = ScreenRecorder::capabilities();
    if (!fullCaps.encoderCapabilities.nativeD3d11H264) {
        for (const auto& enc : fullCaps.encoders) {
            if (enc.name == "h264_mf" || enc.name == kMfD3d11H264EncoderId) {
                EXPECT_FALSE(enc.hardware) << "Must never claim hardware=true without verified H.264 HW MFT";
            }
        }
    }

    // 2. 若当前宿主机具备真实 H.264 硬件 MFT，执行一次短时原生 D3D11 + AAC MP4 (.partial) 端到端实测
    if (mfProbe.h264HardwareMftAvailable) {
        const auto tmpDir = std::filesystem::temp_directory_path() /
            (L"t3k_mf_d3d11_hw_smoke_" + std::to_wstring(GetCurrentProcessId()));
        std::error_code ec;
        std::filesystem::remove_all(tmpDir, ec);
        std::filesystem::create_directories(tmpDir, ec);
        struct DirGuard {
            std::filesystem::path dir;
            ~DirGuard() {
                std::error_code rmEc;
                std::filesystem::remove_all(dir, rmEc);
            }
        } cleanup{tmpDir};

        const auto outPath = tmpDir / L"hw_smoke.mp4.partial";
        MfD3d11Encoder::Config cfg{};
        cfg.codec = MfVideoCodec::H264;
        cfg.width = 320;
        cfg.height = 180;
        cfg.fps = 30;
        cfg.bitrateBps = 2'000'000;
        cfg.enableAudio = true;
        cfg.audioSampleRate = 48000;
        cfg.audioChannels = 2;
        cfg.outputPathUtf8 = tools3000::core::WinUtils::wstringToUtf8(outPath.wstring());

        MfD3d11Encoder encoder;
        MfD3d11Encoder::InitInfo initInfo{};
        if (encoder.initialize(cfg, initInfo)) {
            EXPECT_TRUE(initInfo.ok);
            EXPECT_TRUE(initInfo.hardwareVerified);
            EXPECT_EQ(initInfo.encoderId, kMfD3d11H264EncoderId);

            std::vector<uint8_t> bgra(static_cast<size_t>(cfg.width) * static_cast<size_t>(cfg.height) * 4u, 255);
            for (int f = 0; f < 6; ++f) {
                for (int y = 0; y < cfg.height; ++y) {
                    uint8_t* row = bgra.data() + static_cast<size_t>(y) * static_cast<size_t>(cfg.width) * 4u;
                    for (int x = 0; x < cfg.width; ++x) {
                        row[x * 4 + 0] = static_cast<uint8_t>((x + f * 17) & 0xFF);
                        row[x * 4 + 1] = static_cast<uint8_t>((y + f * 11) & 0xFF);
                        row[x * 4 + 2] = static_cast<uint8_t>((f * 40) & 0xFF);
                        row[x * 4 + 3] = 255;
                    }
                }
                ASSERT_TRUE(encoder.writeVideoFrame(
                    bgra.data(), cfg.width, cfg.height, cfg.width * 4,
                    CapturePixelFormat::Bgra32, f, f == 0));
            }
            if (initInfo.audioEnabled) {
                std::vector<float> pcm(1024 * 2, 0.0f);
                for (int b = 0; b < 4; ++b) {
                    for (int i = 0; i < 1024; ++i) {
                        const float s = 0.15f * std::sin(2.0f * 3.14159265f * 440.0f * static_cast<float>(b * 1024 + i) / 48000.0f);
                        pcm[static_cast<size_t>(i) * 2] = s;
                        pcm[static_cast<size_t>(i) * 2 + 1] = s;
                    }
                    EXPECT_TRUE(encoder.writeAudioSamples(pcm.data(), 1024, 2, static_cast<int64_t>(b) * 1024));
                }
            }
            bool closeOk = true;
            ASSERT_TRUE(encoder.finalize(closeOk));
            EXPECT_TRUE(closeOk);
            EXPECT_TRUE(std::filesystem::exists(outPath, ec));
            EXPECT_GT(std::filesystem::file_size(outPath, ec), 512u);

            // 使用 FFmpeg 解封装核实原生 D3D11 硬件编码产物为合法 MP4 且包含有效 H.264 视频轨
            AVFormatContext* probeFmt = nullptr;
            const std::string outUtf8 = tools3000::core::WinUtils::wstringToUtf8(outPath.wstring());
            ASSERT_GE(avformat_open_input(&probeFmt, outUtf8.c_str(), nullptr, nullptr), 0);
            ASSERT_NE(probeFmt, nullptr);
            ASSERT_GE(avformat_find_stream_info(probeFmt, nullptr), 0);
            bool foundH264 = false;
            bool foundAac = false;
            for (unsigned si = 0; si < probeFmt->nb_streams; ++si) {
                const auto* par = probeFmt->streams[si]->codecpar;
                if (par->codec_type == AVMEDIA_TYPE_VIDEO && par->codec_id == AV_CODEC_ID_H264) {
                    foundH264 = true;
                    EXPECT_EQ(par->width, cfg.width);
                    EXPECT_EQ(par->height, cfg.height);
                } else if (par->codec_type == AVMEDIA_TYPE_AUDIO && par->codec_id == AV_CODEC_ID_AAC) {
                    foundAac = true;
                }
            }
            avformat_close_input(&probeFmt);
            EXPECT_TRUE(foundH264);
            if (initInfo.audioEnabled) {
                EXPECT_TRUE(foundAac);
            }
        } else {
            // 若在受限会话中驱动拒绝硬件初始化或企图静默退化软件 MFT，必须诚实拒绝且 hardwareVerified == false
            EXPECT_FALSE(initInfo.hardwareVerified);
            EXPECT_FALSE(initInfo.error.empty());
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #536 (v1.7.24) 4K@60fps HDR 录屏性能根治回归单测：
//   1. D3D11 GPU Pixel Shader 原位 HDR Tone Mapping (scRGB FP16 / HDR10 PQ10) 精度、
//      多屏裁剪偏移、无 SRV 标志纹理兜底与 ACCESS_LOST 重建验证；
//   2. 多核并行 CPU 回退路径与逐行标量参考 0 误差一致性；
//   3. AsyncVideoEncodeQueue 有界环形帧槽背压丢帧、优雅排空、PTS 单调性与错误传播；
//   4. ScreenRecorder 异步抓帧/编码流水线端到端录制 + 暂停/恢复 + 封装单调 PTS 验证。
// ─────────────────────────────────────────────────────────────────────────────

TEST(HdrToneMapGpuAndAsyncPipelineV1724Test, HdrToneMapGpuScRgbAndPq10AccuracyAndCpuParity) {
    using namespace tools3000::capture;
    using Microsoft::WRL::ComPtr;

    // 优先硬件设备，无头/虚拟化环境自动回退 D3D11 WARP 确保全环境 100% 实测真实 HLSL Shader
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    constexpr std::array<D3D_FEATURE_LEVEL, 4> kLevels = {
        D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0
    };
    D3D_FEATURE_LEVEL selectedLevel{};
    HRESULT hr = D3D11CreateDevice(
        nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        kLevels.data(), static_cast<UINT>(kLevels.size()), D3D11_SDK_VERSION,
        device.ReleaseAndGetAddressOf(), &selectedLevel, context.ReleaseAndGetAddressOf());
    if (FAILED(hr) || !device || !context) {
        hr = D3D11CreateDevice(
            nullptr, D3D_DRIVER_TYPE_WARP, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            kLevels.data(), static_cast<UINT>(kLevels.size()), D3D11_SDK_VERSION,
            device.ReleaseAndGetAddressOf(), &selectedLevel, context.ReleaseAndGetAddressOf());
    }
    ASSERT_TRUE(SUCCEEDED(hr) && device && context) << "D3D11 hardware and WARP both unavailable";

    HdrToneMapGpu gpuToneMapper;
    std::string initReason;
    ASSERT_TRUE(gpuToneMapper.initialize(device.Get(), context.Get(), &initReason)) << initReason;
    EXPECT_TRUE(gpuToneMapper.isReady());

    // 1. scRGB FP16 全样本矩阵（含纯黑、Feishu SDR 调色板、SDR 白 1.0、多档 HDR 高光、负分量、NaN/+Inf/-Inf）
    auto floatToHalfBits = [](float f) -> std::uint16_t {
        std::uint32_t x = 0;
        std::memcpy(&x, &f, sizeof(x));
        const std::uint32_t sign = (x >> 16u) & 0x8000u;
        const std::int32_t exp = static_cast<std::int32_t>((x >> 23u) & 0xFFu) - 127 + 15;
        const std::uint32_t mant = x & 0x007FFFFFu;
        if (exp <= 0) return static_cast<std::uint16_t>(sign);
        if (exp >= 31) return static_cast<std::uint16_t>(sign | 0x7C00u);
        return static_cast<std::uint16_t>(sign | (static_cast<std::uint32_t>(exp) << 10u) | (mant >> 13u));
    };

    const std::array<std::array<std::uint16_t, 4>, 16> sampleFp16 = {{
        {0x0000, 0x0000, 0x0000, 0x3C00}, // [0] 纯黑
        {0x2943, 0x2A74, 0x2C42, 0x3C00}, // [1] Feishu #1f2329
        {0x361E, 0x36EB, 0x381D, 0x3C00}, // [2] Feishu #646a73
        {0x3A98, 0x3B37, 0x3C1A, 0x3C00}, // [3] Feishu #8f959e
        {0x412E, 0x413A, 0x4147, 0x3C00}, // [4] Feishu #eff0f1
        {0x255F, 0x3478, 0x413A, 0x3C00}, // [5] Feishu #1456f0
        {0x3E00, 0x3E00, 0x3E00, 0x3C00}, // [6] SDR 中灰 (1.5 scRGB = 0.5 @ 240 nits)
        {0x4200, 0x4200, 0x4200, 0x3C00}, // [7] SDR 纯白 (3.0 scRGB = 1.0 @ 240 nits -> 必须精确 255)
        {0x4200, 0x3E00, 0x0000, 0x3C00}, // [8] SDR 1x 橙色
        {0x4600, 0x4200, 0x0000, 0x3C00}, // [9] HDR 2x 橙色
        {0x4A00, 0x4600, 0x0000, 0x3C00}, // [10] HDR 4x 橙色
        {0x0000, 0x4880, 0x4C80, 0x3C00}, // [11] HDR 6x 青蓝
        {0x4B80, 0x0000, 0x4780, 0x3C00}, // [12] HDR 5x 洋红
        {floatToHalfBits(-0.6f), floatToHalfBits(2.1f), floatToHalfBits(0.4f), 0x3C00}, // [13] 广色域负分量
        {0x7E00, 0xFC00, 0x3E00, 0x3C00}, // [14] NaN / -Inf 清洗
        {0x7C00, 0x7C00, 0x7C00, 0x3C00}, // [15] +Inf -> 纯白 255
    }};

    constexpr UINT kSrcW = 24;
    constexpr UINT kSrcH = 12;
    constexpr UINT kSrcLeft = 5;
    constexpr UINT kSrcTop = 3;
    constexpr UINT kCropW = 16;
    constexpr UINT kCropH = 6;
    constexpr UINT kDstW = 30;
    constexpr UINT kDstH = 16;
    constexpr UINT kDstX = 7;
    constexpr UINT kDstY = 4;

    std::vector<std::uint16_t> fp16Image(static_cast<size_t>(kSrcW) * kSrcH * 4u, 0u);
    for (UINT y = 0; y < kCropH; ++y) {
        for (UINT x = 0; x < kCropW; ++x) {
            const auto& px = sampleFp16[(x + y) % sampleFp16.size()];
            std::uint16_t* dst = fp16Image.data() + ((static_cast<size_t>(kSrcTop + y) * kSrcW) + (kSrcLeft + x)) * 4u;
            std::memcpy(dst, px.data(), sizeof(px));
        }
    }

    auto runFp16Verification = [&](UINT bindFlags, float sdrWhiteNits) {
        D3D11_TEXTURE2D_DESC srcDesc{};
        srcDesc.Width = kSrcW;
        srcDesc.Height = kSrcH;
        srcDesc.MipLevels = 1;
        srcDesc.ArraySize = 1;
        srcDesc.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
        srcDesc.SampleDesc.Count = 1;
        srcDesc.Usage = D3D11_USAGE_DEFAULT;
        srcDesc.BindFlags = bindFlags;
        D3D11_SUBRESOURCE_DATA initData{};
        initData.pSysMem = fp16Image.data();
        initData.SysMemPitch = kSrcW * 8u;
        ComPtr<ID3D11Texture2D> srcTex;
        ASSERT_HRESULT_SUCCEEDED(device->CreateTexture2D(&srcDesc, &initData, srcTex.ReleaseAndGetAddressOf()));

        D3D11_TEXTURE2D_DESC stDesc{};
        stDesc.Width = kDstW;
        stDesc.Height = kDstH;
        stDesc.MipLevels = 1;
        stDesc.ArraySize = 1;
        stDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        stDesc.SampleDesc.Count = 1;
        stDesc.Usage = D3D11_USAGE_STAGING;
        stDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ | D3D11_CPU_ACCESS_WRITE;
        ComPtr<ID3D11Texture2D> stagingTex;
        ASSERT_HRESULT_SUCCEEDED(device->CreateTexture2D(&stDesc, nullptr, stagingTex.ReleaseAndGetAddressOf()));

        // 用 0x5A 预填目标缓冲作为边界哨兵，验证未覆盖区域 100% 零污染
        D3D11_MAPPED_SUBRESOURCE mapped{};
        ASSERT_HRESULT_SUCCEEDED(context->Map(stagingTex.Get(), 0u, D3D11_MAP_WRITE, 0u, &mapped));
        for (UINT y = 0; y < kDstH; ++y) {
            std::memset(static_cast<std::uint8_t*>(mapped.pData) + static_cast<size_t>(y) * mapped.RowPitch, 0x5A, kDstW * 4u);
        }
        context->Unmap(stagingTex.Get(), 0u);

        ASSERT_TRUE(gpuToneMapper.toneMapToStaging(
            srcTex.Get(), kSrcLeft, kSrcTop, kCropW, kCropH, sdrWhiteNits, stagingTex.Get(), kDstX, kDstY));

        ASSERT_HRESULT_SUCCEEDED(context->Map(stagingTex.Get(), 0u, D3D11_MAP_READ, 0u, &mapped));
        const auto* gpuBase = static_cast<const std::uint8_t*>(mapped.pData);

        std::vector<std::uint8_t> cpuRow(static_cast<size_t>(kCropW) * 4u);
        for (UINT y = 0; y < kDstH; ++y) {
            const std::uint8_t* gpuRow = gpuBase + static_cast<size_t>(y) * mapped.RowPitch;
            if (y >= kDstY && y < kDstY + kCropH) {
                const UINT cropY = y - kDstY;
                const std::uint16_t* srcRow = fp16Image.data() + ((static_cast<size_t>(kSrcTop + cropY) * kSrcW) + kSrcLeft) * 4u;
                toneMapScRgbFp16RowToBgra8(srcRow, cpuRow.data(), static_cast<int>(kCropW), sdrWhiteNits, true);

                for (UINT x = 0; x < kDstW; ++x) {
                    const std::uint8_t* gpx = gpuRow + static_cast<size_t>(x) * 4u;
                    if (x >= kDstX && x < kDstX + kCropW) {
                        const UINT cropX = x - kDstX;
                        const std::uint8_t* cpx = cpuRow.data() + static_cast<size_t>(cropX) * 4u;
                        for (int ch = 0; ch < 3; ++ch) {
                            EXPECT_NEAR(gpx[ch], cpx[ch], 1)
                                << "FP16 GPU/CPU mismatch at crop(" << cropX << "," << cropY << ") ch=" << ch
                                << " bindFlags=" << bindFlags << " nits=" << sdrWhiteNits;
                        }
                        EXPECT_EQ(gpx[3], 255u);
                    } else {
                        EXPECT_EQ(gpx[0], 0x5Au);
                        EXPECT_EQ(gpx[1], 0x5Au);
                        EXPECT_EQ(gpx[2], 0x5Au);
                        EXPECT_EQ(gpx[3], 0x5Au);
                    }
                }
            } else {
                for (UINT x = 0; x < kDstW * 4u; ++x) {
                    EXPECT_EQ(gpuRow[x], 0x5Au);
                }
            }
        }
        // 在 240 nits 下抽检第 0 行第 7 列（SDR 白 1.0）必须精确输出 255 不灰化
        if (sdrWhiteNits == 240.0f) {
            const std::uint8_t* whitePx = gpuBase + static_cast<size_t>(kDstY) * mapped.RowPitch + static_cast<size_t>(kDstX + 7u) * 4u;
            EXPECT_EQ(whitePx[0], 255u);
            EXPECT_EQ(whitePx[1], 255u);
            EXPECT_EQ(whitePx[2], 255u);
            EXPECT_EQ(whitePx[3], 255u);
        }
        context->Unmap(stagingTex.Get(), 0u);
    };

    // 同时验证直绑 SRV 路径（零拷贝）与非 SRV 纹理兜底显存拷贝路径，及多档白点亮度
    runFp16Verification(D3D11_BIND_SHADER_RESOURCE, 240.0f);
    runFp16Verification(D3D11_BIND_SHADER_RESOURCE, 160.0f);
    runFp16Verification(0u, 240.0f);

    // 2. HDR10 PQ10 (R10G10B10A2_UNORM) GPU Shader 与 CPU 参考一致性验证
    auto nitsToPq10Code = [](double nits) -> std::uint32_t {
        constexpr double m1 = 2610.0 / 16384.0;
        constexpr double m2 = 2523.0 / 32.0;
        constexpr double c1 = 3424.0 / 4096.0;
        constexpr double c2 = 2413.0 / 128.0;
        constexpr double c3 = 2392.0 / 128.0;
        const double y = std::clamp(nits / 10000.0, 0.0, 1.0);
        const double ym1 = std::pow(y, m1);
        const double v = std::pow((c1 + c2 * ym1) / (1.0 + c3 * ym1), m2);
        return static_cast<std::uint32_t>(std::clamp(static_cast<int>(std::lround(v * 1023.0)), 0, 1023));
    };
    auto packPq10 = [](std::uint32_t r, std::uint32_t g, std::uint32_t b) -> std::uint32_t {
        return (r & 0x3FFu) | ((g & 0x3FFu) << 10u) | ((b & 0x3FFu) << 20u) | (3u << 30u);
    };

    const std::array<std::uint32_t, 8> samplePq10 = {{
        packPq10(0u, 0u, 0u),
        packPq10(nitsToPq10Code(40.0), nitsToPq10Code(80.0), nitsToPq10Code(120.0)),
        packPq10(nitsToPq10Code(120.0), nitsToPq10Code(120.0), nitsToPq10Code(120.0)),
        packPq10(nitsToPq10Code(240.0), nitsToPq10Code(240.0), nitsToPq10Code(240.0)),
        packPq10(nitsToPq10Code(600.0), nitsToPq10Code(300.0), nitsToPq10Code(20.0)),
        packPq10(nitsToPq10Code(1500.0), nitsToPq10Code(750.0), nitsToPq10Code(0.0)),
        packPq10(nitsToPq10Code(0.0), nitsToPq10Code(500.0), nitsToPq10Code(1000.0)),
        packPq10(1023u, 1023u, 1023u),
    }};

    std::vector<std::uint32_t> pqImage(static_cast<size_t>(kSrcW) * kSrcH, 0u);
    for (UINT y = 0; y < kCropH; ++y) {
        for (UINT x = 0; x < kCropW; ++x) {
            pqImage[static_cast<size_t>(kSrcTop + y) * kSrcW + (kSrcLeft + x)] =
                samplePq10[(x + y) % samplePq10.size()];
        }
    }

    D3D11_TEXTURE2D_DESC pqSrcDesc{};
    pqSrcDesc.Width = kSrcW;
    pqSrcDesc.Height = kSrcH;
    pqSrcDesc.MipLevels = 1;
    pqSrcDesc.ArraySize = 1;
    pqSrcDesc.Format = DXGI_FORMAT_R10G10B10A2_UNORM;
    pqSrcDesc.SampleDesc.Count = 1;
    pqSrcDesc.Usage = D3D11_USAGE_DEFAULT;
    pqSrcDesc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    D3D11_SUBRESOURCE_DATA pqInit{};
    pqInit.pSysMem = pqImage.data();
    pqInit.SysMemPitch = kSrcW * 4u;
    ComPtr<ID3D11Texture2D> pqTex;
    ASSERT_HRESULT_SUCCEEDED(device->CreateTexture2D(&pqSrcDesc, &pqInit, pqTex.ReleaseAndGetAddressOf()));

    D3D11_TEXTURE2D_DESC pqStDesc{};
    pqStDesc.Width = kDstW;
    pqStDesc.Height = kDstH;
    pqStDesc.MipLevels = 1;
    pqStDesc.ArraySize = 1;
    pqStDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    pqStDesc.SampleDesc.Count = 1;
    pqStDesc.Usage = D3D11_USAGE_STAGING;
    pqStDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    ComPtr<ID3D11Texture2D> pqStaging;
    ASSERT_HRESULT_SUCCEEDED(device->CreateTexture2D(&pqStDesc, nullptr, pqStaging.ReleaseAndGetAddressOf()));

    ASSERT_TRUE(gpuToneMapper.toneMapToStaging(
        pqTex.Get(), kSrcLeft, kSrcTop, kCropW, kCropH, 240.0f, pqStaging.Get(), kDstX, kDstY));

    D3D11_MAPPED_SUBRESOURCE pqMapped{};
    ASSERT_HRESULT_SUCCEEDED(context->Map(pqStaging.Get(), 0u, D3D11_MAP_READ, 0u, &pqMapped));
    const auto* pqGpuBase = static_cast<const std::uint8_t*>(pqMapped.pData);
    std::vector<std::uint8_t> pqCpuRow(static_cast<size_t>(kCropW) * 4u);
    for (UINT cy = 0; cy < kCropH; ++cy) {
        const std::uint32_t* srcRow = pqImage.data() + static_cast<size_t>(kSrcTop + cy) * kSrcW + kSrcLeft;
        toneMapHdr10Pq10RowToBgra8(srcRow, pqCpuRow.data(), static_cast<int>(kCropW), 240.0f);
        const std::uint8_t* gpuRow = pqGpuBase + static_cast<size_t>(kDstY + cy) * pqMapped.RowPitch + static_cast<size_t>(kDstX) * 4u;
        for (UINT cx = 0; cx < kCropW; ++cx) {
            for (int ch = 0; ch < 3; ++ch) {
                EXPECT_NEAR(gpuRow[cx * 4u + ch], pqCpuRow[cx * 4u + ch], 1)
                    << "PQ10 GPU/CPU mismatch at (" << cx << "," << cy << ") ch=" << ch;
            }
            EXPECT_EQ(gpuRow[cx * 4u + 3u], 255u);
        }
    }
    context->Unmap(pqStaging.Get(), 0u);

    // 3. 模拟 DXGI_ERROR_ACCESS_LOST：干净 reset 后再次 initialize 仍可正常执行
    gpuToneMapper.reset();
    EXPECT_FALSE(gpuToneMapper.isReady());
    ASSERT_TRUE(gpuToneMapper.initialize(device.Get(), context.Get(), &initReason)) << initReason;
    EXPECT_TRUE(gpuToneMapper.isReady());
    EXPECT_TRUE(gpuToneMapper.toneMapToStaging(
        pqTex.Get(), kSrcLeft, kSrcTop, kCropW, kCropH, 240.0f, pqStaging.Get(), kDstX, kDstY));
}

TEST(HdrToneMapGpuAndAsyncPipelineV1724Test, CpuParallelFallbackMatchesScalarReferenceBitForBit) {
    using namespace tools3000::capture;

    // 尺寸大于并行阈值（256x96 = 24576 > 16384），强制触发 cv::parallel_for_ 多核分发
    constexpr int kW = 256;
    constexpr int kH = 96;
    constexpr int kDstW = 280;
    constexpr int kDstH = 112;
    constexpr int kDstX = 11;
    constexpr int kDstY = 7;
    constexpr std::size_t kFp16Pitch = static_cast<std::size_t>(kW) * 8u + 32u; // 非紧凑步长
    constexpr std::size_t kPqPitch = static_cast<std::size_t>(kW) * 4u + 24u;
    constexpr std::size_t kDstPitch = static_cast<std::size_t>(kDstW) * 4u + 16u;

    std::vector<std::uint8_t> fp16Src(kFp16Pitch * static_cast<std::size_t>(kH), 0u);
    std::vector<std::uint8_t> pqSrc(kPqPitch * static_cast<std::size_t>(kH), 0u);
    constexpr std::array<std::uint16_t, 6> kHalfVals = {0x0000, 0x361E, 0x3E00, 0x4200, 0x4600, 0x4A00};

    for (int y = 0; y < kH; ++y) {
        auto* fRow = reinterpret_cast<std::uint16_t*>(fp16Src.data() + static_cast<std::size_t>(y) * kFp16Pitch);
        auto* pRow = reinterpret_cast<std::uint32_t*>(pqSrc.data() + static_cast<std::size_t>(y) * kPqPitch);
        for (int x = 0; x < kW; ++x) {
            fRow[x * 4 + 0] = kHalfVals[(x + y) % kHalfVals.size()];
            fRow[x * 4 + 1] = kHalfVals[(x * 3 + y) % kHalfVals.size()];
            fRow[x * 4 + 2] = kHalfVals[(x + y * 5) % kHalfVals.size()];
            fRow[x * 4 + 3] = 0x3C00;

            const std::uint32_t r = static_cast<std::uint32_t>((x * 4 + y * 3) & 0x3FF);
            const std::uint32_t g = static_cast<std::uint32_t>((x * 2 + y * 7) & 0x3FF);
            const std::uint32_t b = static_cast<std::uint32_t>((x * 5 + y * 2) & 0x3FF);
            pRow[x] = r | (g << 10u) | (b << 20u) | (3u << 30u);
        }
    }

    // 1. FP16 多核并行 vs 逐行标量参考 100% 逐字节相等
    std::vector<std::uint8_t> parallelDst(kDstPitch * static_cast<std::size_t>(kDstH), 0xA5u);
    std::vector<std::uint8_t> scalarDst(kDstPitch * static_cast<std::size_t>(kDstH), 0xA5u);
    toneMapScRgbFp16SurfaceCpuParallel(
        fp16Src.data(), kFp16Pitch, parallelDst.data(), kDstPitch, kDstX, kDstY, kW, kH, 240.0f);
    for (int y = 0; y < kH; ++y) {
        toneMapScRgbFp16RowToBgra8(
            reinterpret_cast<const std::uint16_t*>(fp16Src.data() + static_cast<std::size_t>(y) * kFp16Pitch),
            scalarDst.data() + static_cast<std::size_t>(kDstY + y) * kDstPitch + static_cast<std::size_t>(kDstX) * 4u,
            kW, 240.0f, true);
    }
    EXPECT_EQ(parallelDst, scalarDst);

    // 2. PQ10 多核并行 vs 逐行标量参考 100% 逐字节相等
    std::fill(parallelDst.begin(), parallelDst.end(), 0x5Au);
    std::fill(scalarDst.begin(), scalarDst.end(), 0x5Au);
    toneMapHdr10Pq10SurfaceCpuParallel(
        pqSrc.data(), kPqPitch, parallelDst.data(), kDstPitch, kDstX, kDstY, kW, kH, 240.0f);
    for (int y = 0; y < kH; ++y) {
        toneMapHdr10Pq10RowToBgra8(
            reinterpret_cast<const std::uint32_t*>(pqSrc.data() + static_cast<std::size_t>(y) * kPqPitch),
            scalarDst.data() + static_cast<std::size_t>(kDstY + y) * kDstPitch + static_cast<std::size_t>(kDstX) * 4u,
            kW, 240.0f);
    }
    EXPECT_EQ(parallelDst, scalarDst);
}

TEST(HdrToneMapGpuAndAsyncPipelineV1724Test, AsyncVideoEncodeQueueBackpressureDrainAndMonotonicPts) {
    using namespace tools3000::capture;

    // 1. 有界 3 槽满载丢帧 + 严格单调 PTS 守卫 + 优雅排空全部在途帧
    {
        AsyncVideoEncodeQueue queue(3);
        std::mutex gateMtx;
        std::condition_variable gateCv;
        bool consumerStarted = false;
        bool releaseConsumer = false;
        std::vector<int64_t> receivedPts;
        std::vector<bool> receivedReuse;
        std::atomic<int> audioTicks{0};

        queue.start(
            [&](const AsyncVideoEncodeQueue::FrameSlot& slot, double& outEncodeMs) -> bool {
                {
                    std::unique_lock<std::mutex> lock(gateMtx);
                    consumerStarted = true;
                    gateCv.notify_all();
                    gateCv.wait(lock, [&]() { return releaseConsumer; });
                    receivedPts.push_back(slot.pts);
                    receivedReuse.push_back(slot.reuseLastEncoded);
                }
                outEncodeMs = 1.5;
                return true;
            },
            [&]() {
                audioTicks.fetch_add(1, std::memory_order_relaxed);
            });

        std::vector<uint8_t> frameData(16 * 16 * 4, 0xCC);
        // 首帧先入队并等待消费者持住该槽位（模拟耗时编码中）
        EXPECT_EQ(queue.enqueuePixelFrame(frameData.data(), 16, 16, 16 * 4, CapturePixelFormat::Bgra32, 10, true),
                  AsyncVideoEncodeQueue::EnqueueStatus::Enqueued);
        {
            std::unique_lock<std::mutex> lock(gateMtx);
            ASSERT_TRUE(gateCv.wait_for(lock, std::chrono::seconds(2), [&]() { return consumerStarted; }));
        }

        // 连续高速推入含重复/倒退 PTS 的 6 帧：前 2 帧填满剩余 2 个槽位，后续必须非阻塞返回 DroppedFull
        int enqueued = 1;
        int dropped = 0;
        const std::array<int64_t, 6> inputPts = {10, 8, 12, 13, 14, 15};
        for (int64_t pts : inputPts) {
            const auto st = queue.enqueuePixelFrame(
                frameData.data(), 16, 16, 16 * 4, CapturePixelFormat::Bgra32, pts, false);
            if (st == AsyncVideoEncodeQueue::EnqueueStatus::Enqueued) {
                ++enqueued;
            } else if (st == AsyncVideoEncodeQueue::EnqueueStatus::DroppedFull) {
                ++dropped;
            } else {
                FAIL() << "Unexpected RejectedClosed while queue is active";
            }
        }
        EXPECT_EQ(enqueued, 3);
        EXPECT_EQ(dropped, 4);
        EXPECT_EQ(queue.droppedCount(), 4);

        // 放行消费者，并追加一帧安全桌面复用帧，随后优雅排空 drainAndStop
        {
            std::lock_guard<std::mutex> lock(gateMtx);
            releaseConsumer = true;
        }
        gateCv.notify_all();

        // 等待至少释放一个空闲槽再投递复用帧
        for (int spin = 0; spin < 100 && queue.pendingDepth() >= 2; ++spin) {
            std::this_thread::sleep_for(std::chrono::milliseconds(5));
        }
        if (queue.enqueueReuseLastFrame(12) == AsyncVideoEncodeQueue::EnqueueStatus::Enqueued) {
            ++enqueued;
        }

        queue.drainAndStop();
        EXPECT_FALSE(queue.isRunning());
        EXPECT_FALSE(queue.hasEncodeError());
        EXPECT_EQ(queue.encodedCount(), enqueued);
        ASSERT_EQ(static_cast<int>(receivedPts.size()), enqueued);
        for (size_t i = 1; i < receivedPts.size(); ++i) {
            EXPECT_GT(receivedPts[i], receivedPts[i - 1])
                << "PTS must remain strictly monotonic at index " << i;
        }
        EXPECT_GT(audioTicks.load(), 0);
    }

    // 2. 编码器致命错误传播与零死锁退出
    {
        AsyncVideoEncodeQueue queue(2);
        queue.start([](const AsyncVideoEncodeQueue::FrameSlot&, double& outMs) -> bool {
            outMs = 0.5;
            return false;
        });

        std::vector<uint8_t> frameData(8 * 8 * 4, 0x33);
        EXPECT_EQ(queue.enqueuePixelFrame(frameData.data(), 8, 8, 8 * 4, CapturePixelFormat::Bgra32, 0, true),
                  AsyncVideoEncodeQueue::EnqueueStatus::Enqueued);
        for (int i = 0; i < 100 && !queue.hasEncodeError(); ++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(5));
        }
        EXPECT_TRUE(queue.hasEncodeError());
        EXPECT_EQ(queue.enqueuePixelFrame(frameData.data(), 8, 8, 8 * 4, CapturePixelFormat::Bgra32, 1, false),
                  AsyncVideoEncodeQueue::EnqueueStatus::RejectedClosed);
        queue.drainAndStop();
        EXPECT_FALSE(queue.isRunning());
    }
}

TEST(HdrToneMapGpuAndAsyncPipelineV1724Test, ScreenRecorderAsyncPipelinePauseResumeAndDrainSmoke) {
    using namespace tools3000::capture;

    const auto tmpDir = std::filesystem::temp_directory_path() /
        (L"t3k_async_recorder_smoke_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    std::filesystem::create_directories(tmpDir, ec);
    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            setCaptureBackendFactoryForTesting(nullptr);
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{tmpDir};

    setCaptureBackendFactoryForTesting([]() {
        return createMemoryCaptureBackend(CapturePixelFormat::Bgra32);
    });

    const auto outPath = tmpDir / L"async_pipeline_60fps.mp4";
    RecordOptions opts{};
    opts.format = RecordFormat::MP4_H264;
    opts.fps = 60;
    opts.width = 160;
    opts.height = 120;
    opts.fullScreen = false;
    opts.outputPath = tools3000::core::WinUtils::wstringToUtf8(outPath.wstring());
    opts.bitrateMbps = 2;
    opts.includeCursor = false;
    opts.showClickEffects = false;
    opts.showClickZoom = false;
    opts.captureSystemAudio = false;
    opts.captureMicrophone = false;
    opts.countdownSeconds = 0;

    auto& recorder = ScreenRecorder::instance();
    ASSERT_TRUE(recorder.startRecording(opts));
    std::this_thread::sleep_for(std::chrono::milliseconds(160));
    recorder.pauseRecording();
    EXPECT_EQ(recorder.state(), RecordState::Paused);
    std::this_thread::sleep_for(std::chrono::milliseconds(60));
    recorder.resumeRecording();
    EXPECT_EQ(recorder.state(), RecordState::Recording);
    std::this_thread::sleep_for(std::chrono::milliseconds(160));

    const std::string savedPath = recorder.stopRecording();
    const RecordStats finalStats = recorder.stats();
    ASSERT_FALSE(savedPath.empty());
    EXPECT_GE(finalStats.frameCount, 4);
    EXPECT_TRUE(std::filesystem::exists(outPath, ec));
    EXPECT_GT(std::filesystem::file_size(outPath, ec), 512u);

    // 核实产出 MP4 可被 FFmpeg 正常解封装且视频包 PTS 严格单调递增
    AVFormatContext* probeFmt = nullptr;
    ASSERT_GE(avformat_open_input(&probeFmt, savedPath.c_str(), nullptr, nullptr), 0);
    ASSERT_NE(probeFmt, nullptr);
    ASSERT_GE(avformat_find_stream_info(probeFmt, nullptr), 0);
    int videoIdx = -1;
    for (unsigned si = 0; si < probeFmt->nb_streams; ++si) {
        if (probeFmt->streams[si]->codecpar->codec_type == AVMEDIA_TYPE_VIDEO) {
            videoIdx = static_cast<int>(si);
            EXPECT_EQ(probeFmt->streams[si]->codecpar->width, opts.width);
            EXPECT_EQ(probeFmt->streams[si]->codecpar->height, opts.height);
            break;
        }
    }
    ASSERT_GE(videoIdx, 0);

    AVPacket* pkt = av_packet_alloc();
    ASSERT_NE(pkt, nullptr);
    int packetCount = 0;
    int64_t prevPts = AV_NOPTS_VALUE;
    while (av_read_frame(probeFmt, pkt) >= 0) {
        if (pkt->stream_index == videoIdx) {
            ++packetCount;
            if (pkt->pts != AV_NOPTS_VALUE) {
                if (prevPts != AV_NOPTS_VALUE) {
                    EXPECT_GT(pkt->pts, prevPts) << "Encoded MP4 video packet PTS must be strictly monotonic";
                }
                prevPts = pkt->pts;
            }
        }
        av_packet_unref(pkt);
    }
    av_packet_free(&pkt);
    avformat_close_input(&probeFmt);
    EXPECT_GE(packetCount, 4);
}
