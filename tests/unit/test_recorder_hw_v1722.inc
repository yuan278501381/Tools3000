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

#include "capture/MfD3d11Encoder.h"
#include "capture/RecordEncodeWorker.h"
#include "capture/RecordEncoderPolicy.h"
#include "capture/ScreenRecorder.h"

extern "C" {
#include <libavformat/avformat.h>
}

#include <algorithm>
#include <cmath>
#include <filesystem>
#include <string>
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
