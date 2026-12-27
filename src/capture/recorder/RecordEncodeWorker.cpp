// ─────────────────────────────────────────────────────────────────────────────
// RecordEncodeWorker.cpp — 录屏音视频编码复用短命子进程隔离实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/recorder/RecordEncodeWorker.h"
#include "capture/recorder/MfD3d11Encoder.h"
#include "capture/recorder/SafeSwsScale.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/WinUtils.h"

extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/channel_layout.h>
#include <libavutil/imgutils.h>
#include <libavutil/opt.h>
#include <libavutil/samplefmt.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>
}

#define TOOLS3000_SCREENRECORDER_ENABLE_CODEC_HELPERS
#include "capture/recorder/ScreenRecorderAsyncQueue.h"

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstring>
#include <objbase.h>
#include <opencv2/core/utility.hpp>
#include <optional>
#include <vector>

namespace tools3000::capture {

namespace {

constexpr uint32_t kRecProtoMagic   = 0x54335245u; // "T3RE"
constexpr uint32_t kRecProtoVersion = 1u;
constexpr DWORD kRecInitTimeoutMs   = 6000;
constexpr DWORD kRecFrameTimeoutMs  = 30000;
constexpr DWORD kRecFinalTimeoutMs  = 30000;
constexpr int64_t kMfProbeTimeoutMs = 2500;
constexpr int64_t kTotalHwProbeBudgetMs = 4500;
constexpr int kMfProbeMaxFrames = 4;

/// 短命录屏编码子进程 RAII COM (MTA) + Media Foundation 初始化守卫
/// 防止 Win11 硬件/软件 MFT 线程在未初始化 COM/MF 时挂起死锁；所有失败均为非致命降级
class ScopedWorkerComAndMf {
public:
    ScopedWorkerComAndMf() noexcept {
        const HRESULT hrCom = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        if (hrCom == S_OK || hrCom == S_FALSE) {
            m_comOwned = true;
        }
        m_mfplatMod = LoadLibraryExW(L"mfplat.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!m_mfplatMod) {
            m_mfplatMod = LoadLibraryW(L"mfplat.dll");
        }
        if (m_mfplatMod) {
            using PfnMfStartup = HRESULT(WINAPI*)(ULONG, DWORD);
            using PfnMfShutdown = HRESULT(WINAPI*)();
            const auto pStartup = reinterpret_cast<PfnMfStartup>(GetProcAddress(m_mfplatMod, "MFStartup"));
            m_pShutdown = reinterpret_cast<PfnMfShutdown>(GetProcAddress(m_mfplatMod, "MFShutdown"));
            if (pStartup && m_pShutdown) {
                constexpr ULONG kMfVersionWin7Plus = 0x00020070u; // MF_VERSION
                constexpr DWORD kMfStartupFull = 0u;
                constexpr DWORD kMfStartupLite = 1u;
                HRESULT hrMf = pStartup(kMfVersionWin7Plus, kMfStartupFull);
                if (FAILED(hrMf)) {
                    hrMf = pStartup(kMfVersionWin7Plus, kMfStartupLite);
                }
                if (SUCCEEDED(hrMf)) {
                    m_mfOwned = true;
                }
            }
        }
    }

    ~ScopedWorkerComAndMf() noexcept {
        if (m_mfOwned && m_pShutdown) {
            (void)m_pShutdown();
        }
        if (m_mfplatMod) {
            FreeLibrary(m_mfplatMod);
        }
        if (m_comOwned) {
            CoUninitialize();
        }
    }

    ScopedWorkerComAndMf(const ScopedWorkerComAndMf&) = delete;
    ScopedWorkerComAndMf& operator=(const ScopedWorkerComAndMf&) = delete;

private:
    using PfnMfShutdown = HRESULT(WINAPI*)();
    bool m_comOwned = false;
    bool m_mfOwned = false;
    HMODULE m_mfplatMod = nullptr;
    PfnMfShutdown m_pShutdown = nullptr;
};

enum class RecCommand : uint32_t {
    Init       = 1u,
    VideoFrame = 2u,
    AudioChunk = 3u,
    Finalize   = 4u,
    Abort      = 5u,
};

struct RecCmdHeader {
    uint32_t magic = kRecProtoMagic;
    uint32_t version = kRecProtoVersion;
    uint32_t command = 0;
    uint32_t reserved = 0;
};

struct RecInitWire {
    int32_t format = 0;
    int32_t width = 0;
    int32_t height = 0;
    int32_t fps = 30;
    int32_t bitrateMbps = 8;
    int32_t enableAudio = 0;
    int32_t audioSampleRate = 48000;
    int32_t audioChannels = 2;
    uint64_t frameSlotBytes = 0;
    int32_t encoderMode = 0;
    int32_t reserved = 0;
};

struct RecProbeStatusSlot {
    char activeCodec[48]{};
};

inline void writeActiveProbeCodec(RecProbeStatusSlot* slot, const char* codecName) noexcept {
    if (!slot) return;
    std::memset(slot->activeCodec, 0, sizeof(slot->activeCodec));
    if (codecName && codecName[0] != '\0') {
        const size_t n = (std::min)(std::strlen(codecName), sizeof(slot->activeCodec) - 1);
        std::memcpy(slot->activeCodec, codecName, n);
    }
    MemoryBarrier();
}

inline std::string readActiveProbeCodec(const RecProbeStatusSlot* slot) {
    if (!slot) return {};
    MemoryBarrier();
    char buf[48]{};
    std::memcpy(buf, slot->activeCodec, sizeof(buf) - 1);
    return std::string(buf);
}

struct RecInitReplyWire {
    int32_t ok = 0;
    int32_t hardwareEncoder = 0;
    int32_t audioEnabled = 0;
    int32_t audioFrameSamples = 1024;
};

struct RecVideoFrameWire {
    int64_t pts = 0;
    int32_t width = 0;
    int32_t height = 0;
    int32_t stride = 0;
    int32_t pixelFormat = 0; // 0 = Bgra32, 1 = Bgr24
    int32_t isKeyFrame = 0;
    int32_t reserved = 0;
};

struct RecAudioChunkWire {
    int64_t pts = 0;
    int32_t nbSamples = 0;
    int32_t channels = 2;
    uint32_t byteCount = 0;
    uint32_t reserved = 0;
};

struct RecAckWire {
    int32_t ok = 0;
    int32_t extra = 0; // Finalize 时代表 closeOk
};

bool isHwEncoderName(const char* name) {
    return name && isHardwareEncoderCodecName(name);
}

bool isNativeD3d11MfCodec(std::string_view name) noexcept {
    return name == kMfD3d11H264EncoderId || name == kMfD3d11HevcEncoderId;
}

void applyDiscreteHwCodecOptions(AVCodecContext* ctx, const char* name) {
    if (!ctx || !ctx->priv_data || !name) return;
    if (std::strstr(name, "_nvenc") != nullptr) {
        av_opt_set(ctx->priv_data, "preset", "p4", 0);
        av_opt_set(ctx->priv_data, "tune", "ll", 0);
        av_opt_set(ctx->priv_data, "rc", "vbr", 0);
        av_opt_set_int(ctx->priv_data, "zerolatency", 1, 0);
        av_opt_set_int(ctx->priv_data, "delay", 0, 0);
        av_opt_set_int(ctx->priv_data, "rc-lookahead", 0, 0);
    } else if (std::strstr(name, "_amf") != nullptr) {
        av_opt_set(ctx->priv_data, "usage", "lowlatency", 0);
        av_opt_set(ctx->priv_data, "quality", "balanced", 0);
    } else if (std::strstr(name, "_qsv") != nullptr) {
        av_opt_set(ctx->priv_data, "preset", "veryfast", 0);
    }
}

AVPixelFormat pickVideoPixFmt(const AVCodec* codec) {
    const bool mediaFoundation = codec && std::strstr(codec->name, "_mf") != nullptr;
    const bool hardwareNv12Preferred = codec && (
        mediaFoundation ||
        std::strstr(codec->name, "_nvenc") != nullptr ||
        std::strstr(codec->name, "_amf") != nullptr ||
        std::strstr(codec->name, "_qsv") != nullptr);
    const void* configs = nullptr;
    int count = 0;
    const int result = avcodec_get_supported_config(
        nullptr, codec, AV_CODEC_CONFIG_PIX_FORMAT, 0, &configs, &count);
    if (result < 0 || !configs || count <= 0) {
        return hardwareNv12Preferred ? AV_PIX_FMT_NV12 : AV_PIX_FMT_YUV420P;
    }
    const auto* formats = static_cast<const AVPixelFormat*>(configs);
    const std::array<AVPixelFormat, 7> preferred = hardwareNv12Preferred
        ? std::array<AVPixelFormat, 7>{AV_PIX_FMT_NV12, AV_PIX_FMT_YUV420P, AV_PIX_FMT_YUVJ420P,
                                       AV_PIX_FMT_BGRA, AV_PIX_FMT_BGR0, AV_PIX_FMT_YUV444P, AV_PIX_FMT_P010}
        : std::array<AVPixelFormat, 7>{AV_PIX_FMT_YUV420P, AV_PIX_FMT_NV12, AV_PIX_FMT_YUVJ420P,
                                       AV_PIX_FMT_BGRA, AV_PIX_FMT_BGR0, AV_PIX_FMT_YUV444P, AV_PIX_FMT_P010};
    for (const auto cand : preferred) {
        for (int i = 0; i < count; ++i) {
            if (formats[i] == cand) return cand;
        }
    }
    return formats[0];
}

AVSampleFormat pickAudioSampleFmt(const AVCodec* codec) {
    const void* configs = nullptr;
    int count = 0;
    if (avcodec_get_supported_config(nullptr, codec, AV_CODEC_CONFIG_SAMPLE_FORMAT,
                                     0, &configs, &count) >= 0 && configs && count > 0) {
        const auto* formats = static_cast<const AVSampleFormat*>(configs);
        for (const auto pref : {AV_SAMPLE_FMT_FLTP, AV_SAMPLE_FMT_FLT}) {
            for (int i = 0; i < count; ++i) {
                if (formats[i] == pref) return pref;
            }
        }
        return formats[0];
    }
    return AV_SAMPLE_FMT_FLTP;
}

class WorkerEncoderSession {
public:
    ~WorkerEncoderSession() {
        bool ignored = true;
        cleanup(ignored);
    }

    bool init(
        const RecInitWire& cfg,
        const std::string& outputPathUtf8,
        const std::string& blockedCodecsCsv,
        RecProbeStatusSlot* probeSlot,
        RecInitReplyWire& reply,
        std::string& encName,
        std::string& audioEncName) {
        const auto fmt = static_cast<RecordFormat>(cfg.format);
        const char* fmtName = (fmt == RecordFormat::WebM_VP9) ? "webm" : "mp4";
        const auto mode = static_cast<RecordEncoderMode>(cfg.encoderMode);
        const auto gpu = detectPrimaryGpuIdentity();
        const auto blocked = splitCsvTokens(blockedCodecsCsv);
        const auto plan = buildDualTrackEncoderCandidatePlan(fmt, cfg.width, cfg.height, mode, gpu.vendor, blocked);
        if (plan.empty()) return false;

        m_audioChannels = cfg.audioChannels > 0 ? cfg.audioChannels : 2;

        const int64_t totalAreaPx = static_cast<int64_t>(cfg.width) * static_cast<int64_t>(cfg.height);
        const double areaScale = std::clamp(static_cast<double>(totalAreaPx) / (1920.0 * 1080.0), 0.5, 6.0);
        const int64_t minAreaBitrate = static_cast<int64_t>(std::llround(areaScale * 8'500'000.0));
        const int64_t targetBitrate = (std::max)(static_cast<int64_t>(cfg.bitrateMbps) * 1'000'000LL, minAreaBitrate);

        // 仅在需要探测硬件/MF 通道时执行一次轻量硬件 MFT 枚举，避免无硬件 MFT 时误判或空转
        const MfHardwareEncoderProbeResult mfHwProbe =
            (mode != RecordEncoderMode::SoftwareOnly &&
             (fmt == RecordFormat::MP4_H264 || fmt == RecordFormat::MP4_H265))
                ? probeMfD3d11HardwareEncoders()
                : MfHardwareEncoderProbeResult{};

        const AVCodec* chosen = nullptr;
        AVCodecContext* ctx = nullptr;
        int chosenMfPass = 0;
        bool chosenMfHwVerified = false;
        const auto initStart = std::chrono::steady_clock::now();

        for (const auto& candName : plan) {
            const auto totalElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - initStart).count();

            // 轨道 2：纯 Windows 原生 D3D11 + Media Foundation 真实硬件 MFT 通道（零软件回退伪报）
            if (isNativeD3d11MfCodec(candName)) {
                if (totalElapsedMs >= kTotalHwProbeBudgetMs) {
                    LOG_WARN("RecordEncodeWorker: hardware probe budget exceeded ({}ms), skipping native D3D11 MF {}",
                             totalElapsedMs, candName);
                    continue;
                }
                const bool isHevc = (candName == kMfD3d11HevcEncoderId);
                const bool hasHwMft = isHevc ? mfHwProbe.hevcHardwareMftAvailable : mfHwProbe.h264HardwareMftAvailable;
                if (!hasHwMft) {
                    LOG_INFO("RecordEncodeWorker: skipping {} because no hardware MFT was detected (gpu={}, err={})",
                             candName,
                             mfHwProbe.adapterName.empty() ? "none" : mfHwProbe.adapterName,
                             mfHwProbe.detailError.empty() ? "none" : mfHwProbe.detailError);
                    continue;
                }

                writeActiveProbeCodec(probeSlot, candName.c_str());
                MfD3d11Encoder::Config mfCfg{};
                mfCfg.codec = isHevc ? MfVideoCodec::Hevc : MfVideoCodec::H264;
                mfCfg.width = cfg.width;
                mfCfg.height = cfg.height;
                mfCfg.fps = cfg.fps;
                mfCfg.bitrateBps = targetBitrate;
                mfCfg.enableAudio = (cfg.enableAudio != 0);
                mfCfg.audioSampleRate = cfg.audioSampleRate > 0 ? cfg.audioSampleRate : 48000;
                mfCfg.audioChannels = m_audioChannels;
                mfCfg.outputPathUtf8 = outputPathUtf8;

                auto mfEnc = std::make_unique<MfD3d11Encoder>();
                MfD3d11Encoder::InitInfo mfInfo{};
                if (mfEnc->initialize(mfCfg, mfInfo) && mfInfo.ok && mfInfo.hardwareVerified) {
                    writeActiveProbeCodec(probeSlot, "");
                    m_mfD3d11 = std::move(mfEnc);
                    m_width = cfg.width;
                    m_height = cfg.height;
                    encName = mfInfo.encoderId;
                    audioEncName = mfInfo.audioEncoderName;
                    reply.ok = 1;
                    reply.hardwareEncoder =
                        resolveActualHardwareEncoderFlag(encName, 0, mfInfo.hardwareVerified) ? 1 : 0;
                    reply.audioEnabled = mfInfo.audioEnabled ? 1 : 0;
                    reply.audioFrameSamples = mfInfo.audioFrameSamples > 0 ? mfInfo.audioFrameSamples : 1024;
                    LOG_INFO("RecordEncodeWorker: selected native track-2 hardware encoder={} (mft={}, gpu={}, gpuCsc={})",
                             encName, mfInfo.mftFriendlyName, mfInfo.adapterName, mfInfo.videoProcessorGpuCsc);
                    return true;
                }
                LOG_WARN("RecordEncodeWorker: native D3D11 MF candidate {} failed ({}), continuing fallback",
                         candName, mfInfo.error.empty() ? "unknown" : mfInfo.error);
                continue;
            }

            // 轨道 1（FFmpeg 独立硬编）与 FFmpeg 兼容/软编通道
            const AVCodec* candidate = avcodec_find_encoder_by_name(candName.c_str());
            if (!candidate && fmt == RecordFormat::WebM_VP9 && candName == "libvpx-vp9") {
                candidate = avcodec_find_encoder(AV_CODEC_ID_VP9);
            }
            if (!candidate) {
                continue;
            }

            const bool hwCandidate = isHwEncoderName(candidate->name);
            if (hwCandidate && totalElapsedMs >= kTotalHwProbeBudgetMs) {
                LOG_WARN("RecordEncodeWorker: hardware probe budget exceeded ({}ms), skipping {} and falling back to software",
                         totalElapsedMs, candidate->name);
                continue;
            }

            const bool mediaFoundation = std::strstr(candidate->name, "_mf") != nullptr;
            const bool codecHasHwMft = mediaFoundation
                ? ((std::strstr(candidate->name, "hevc") != nullptr)
                       ? mfHwProbe.hevcHardwareMftAvailable
                       : mfHwProbe.h264HardwareMftAvailable)
                : false;
            if (mediaFoundation && mode == RecordEncoderMode::HardwareOnly && !codecHasHwMft) {
                LOG_INFO("RecordEncodeWorker: skipping {} in HardwareOnly mode (no verified hardware MFT)",
                         candidate->name);
                continue;
            }

            if (!m_fmtCtx) {
                if (avformat_alloc_output_context2(&m_fmtCtx, nullptr, fmtName, outputPathUtf8.c_str()) < 0 || !m_fmtCtx) {
                    writeActiveProbeCodec(probeSlot, "");
                    return false;
                }
            }

            // HardwareOnly 模式严禁尝试 mfPass==1 软件 MFT 回退；Auto 模式即便走 mfPass==1 也严禁伪报硬编
            const int mfPasses = mediaFoundation
                ? ((mode == RecordEncoderMode::HardwareOnly) ? 1 : 2)
                : 1;
            const auto candidateStart = std::chrono::steady_clock::now();
            bool mfTimedOut = false;
            for (int mfPass = 0; mfPass < mfPasses; ++mfPass) {
                if (mediaFoundation) {
                    if (mfPass == 0 && !codecHasHwMft) {
                        continue;
                    }
                    const auto mfElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                        std::chrono::steady_clock::now() - candidateStart).count();
                    if (mfElapsedMs >= kMfProbeTimeoutMs) {
                        LOG_WARN("RecordEncodeWorker: MFT candidate {} exceeded {}ms budget before pass {}, skipping",
                                 candidate->name, kMfProbeTimeoutMs, mfPass);
                        break;
                    }
                }
                AVCodecContext* attempt = avcodec_alloc_context3(candidate);
                if (!attempt) continue;
                attempt->width = cfg.width;
                attempt->height = cfg.height;
                attempt->time_base = {1, cfg.fps};
                attempt->framerate = {cfg.fps, 1};
                attempt->gop_size = mediaFoundation ? 0 : cfg.fps * 2;
                attempt->max_b_frames = 0;
                attempt->bit_rate = targetBitrate;
                attempt->pix_fmt = pickVideoPixFmt(candidate);
                applyBt709MetadataIfYuv420(attempt);
                if (m_fmtCtx->oformat->flags & AVFMT_GLOBALHEADER) {
                    attempt->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
                }
                if (mediaFoundation) {
                    if (mfPass == 0 && attempt->priv_data) {
                        av_opt_set_int(attempt->priv_data, "hw_encoding", 1, 0);
                    }
                } else {
                    attempt->thread_count = 0;
                    applyDiscreteHwCodecOptions(attempt, candidate->name);
                }
                if (std::strcmp(candidate->name, "libx264") == 0 && attempt->priv_data) {
                    av_opt_set(attempt->priv_data, "preset", totalAreaPx >= (2560LL * 1440LL) ? "ultrafast" : "veryfast", 0);
                    av_opt_set(attempt->priv_data, "tune", "zerolatency", 0);
                } else if (std::strcmp(candidate->name, "libx265") == 0 && attempt->priv_data) {
                    av_opt_set(attempt->priv_data, "preset", "ultrafast", 0);
                } else if (std::strcmp(candidate->name, "libopenh264") == 0 && attempt->priv_data) {
                    av_opt_set_int(attempt->priv_data, "allow_skip_frames", 0, 0);
                    av_opt_set(attempt->priv_data, "slice_mode", "auto", 0);
                    attempt->rc_max_rate = targetBitrate * 2;
                    attempt->rc_buffer_size = static_cast<int>((std::min<int64_t>)(targetBitrate * 2, 120'000'000LL));
                }

                writeActiveProbeCodec(probeSlot, candidate->name);
                const auto openStart = std::chrono::steady_clock::now();
                LOG_INFO("RecordEncodeWorker: probing codec={} (pass={}, {}x{}@{})",
                         candidate->name, mfPass, cfg.width, cfg.height, cfg.fps);
                int ret = avcodec_open2(attempt, candidate, nullptr);
                const auto openElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - openStart).count();
                LOG_INFO("RecordEncodeWorker: codec={} open ret={} elapsedMs={}",
                         candidate->name, ret, openElapsedMs);
                if (ret >= 0 && mediaFoundation &&
                    (attempt->flags & AV_CODEC_FLAG_GLOBAL_HEADER) &&
                    attempt->extradata_size <= 0) {
                    if (AVCodecContext* probeCtx = avcodec_alloc_context3(candidate)) {
                        probeCtx->width = attempt->width;
                        probeCtx->height = attempt->height;
                        probeCtx->time_base = attempt->time_base;
                        probeCtx->framerate = attempt->framerate;
                        probeCtx->gop_size = attempt->gop_size;
                        probeCtx->max_b_frames = attempt->max_b_frames;
                        probeCtx->bit_rate = attempt->bit_rate;
                        probeCtx->pix_fmt = attempt->pix_fmt;
                        probeCtx->flags = attempt->flags;
                        if (mfPass == 0 && probeCtx->priv_data) {
                            av_opt_set_int(probeCtx->priv_data, "hw_encoding", 1, 0);
                        }
                        if (avcodec_open2(probeCtx, candidate, nullptr) >= 0) {
                            AVFrame* pf = av_frame_alloc();
                            AVPacket* pp = av_packet_alloc();
                            if (pf && pp) {
                                pf->format = probeCtx->pix_fmt;
                                pf->width = probeCtx->width;
                                pf->height = probeCtx->height;
                                if (av_frame_get_buffer(pf, 0) >= 0) {
                                    if (pf->data[0]) std::memset(pf->data[0], 16, static_cast<size_t>(pf->linesize[0]) * pf->height);
                                    if (pf->data[1]) std::memset(pf->data[1], 128, static_cast<size_t>(pf->linesize[1]) * (pf->height / 2));
                                    if (pf->data[2]) std::memset(pf->data[2], 128, static_cast<size_t>(pf->linesize[2]) * (pf->height / 2));
                                    for (int k = 0; k < kMfProbeMaxFrames && attempt->extradata_size <= 0; ++k) {
                                        const auto probeElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                                            std::chrono::steady_clock::now() - candidateStart).count();
                                        if (probeElapsedMs > kMfProbeTimeoutMs) {
                                            mfTimedOut = true;
                                            LOG_WARN("RecordEncodeWorker: MFT extradata probe timed out ({}ms > {}ms) for {}, abandoning candidate",
                                                     probeElapsedMs, kMfProbeTimeoutMs, candidate->name);
                                            break;
                                        }
                                        pf->pts = k;
                                        pf->pict_type = (k == 0) ? AV_PICTURE_TYPE_I : AV_PICTURE_TYPE_NONE;
                                        const int sendRet = avcodec_send_frame(probeCtx, pf);
                                        if (sendRet < 0 && sendRet != AVERROR(EAGAIN)) {
                                            break;
                                        }
                                        while (avcodec_receive_packet(probeCtx, pp) >= 0) {
                                            size_t sdBytes = 0;
                                            const uint8_t* sd = av_packet_get_side_data(pp, AV_PKT_DATA_NEW_EXTRADATA, &sdBytes);
                                            if (probeCtx->extradata && probeCtx->extradata_size > 0) {
                                                const int sz = probeCtx->extradata_size;
                                                attempt->extradata = static_cast<uint8_t*>(av_mallocz(static_cast<size_t>(sz) + AV_INPUT_BUFFER_PADDING_SIZE));
                                                if (attempt->extradata) {
                                                    std::memcpy(attempt->extradata, probeCtx->extradata, static_cast<size_t>(sz));
                                                    attempt->extradata_size = sz;
                                                }
                                            } else if (sd && sdBytes > 0) {
                                                attempt->extradata = static_cast<uint8_t*>(av_mallocz(sdBytes + AV_INPUT_BUFFER_PADDING_SIZE));
                                                if (attempt->extradata) {
                                                    std::memcpy(attempt->extradata, sd, sdBytes);
                                                    attempt->extradata_size = static_cast<int>(sdBytes);
                                                }
                                            }
                                            av_packet_unref(pp);
                                            if (attempt->extradata_size > 0) break;
                                            const auto rxElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                                                std::chrono::steady_clock::now() - candidateStart).count();
                                            if (rxElapsedMs > kMfProbeTimeoutMs) {
                                                mfTimedOut = true;
                                                break;
                                            }
                                        }
                                        if (mfTimedOut) break;
                                    }
                                }
                            }
                            if (pp) av_packet_free(&pp);
                            if (pf) av_frame_free(&pf);
                        }
                        avcodec_free_context(&probeCtx);
                    }
                    if (attempt->extradata_size <= 0) {
                        ret = AVERROR_EXTERNAL;
                    }
                }

                if (ret >= 0) {
                    chosen = candidate;
                    ctx = attempt;
                    chosenMfPass = mfPass;
                    chosenMfHwVerified = mediaFoundation && (mfPass == 0) && codecHasHwMft;
                    break;
                }
                avcodec_free_context(&attempt);
                if (mfTimedOut) {
                    break;
                }
            }
            if (chosen && ctx) break;
        }
        writeActiveProbeCodec(probeSlot, "");
        if (!chosen || !ctx || !m_fmtCtx) return false;
        m_videoCtx = ctx;

        m_videoStream = avformat_new_stream(m_fmtCtx, chosen);
        if (!m_videoStream) return false;
        if (avcodec_parameters_from_context(m_videoStream->codecpar, m_videoCtx) < 0) return false;
        m_videoStream->time_base = m_videoCtx->time_base;

        bool audioReady = false;
        if (cfg.enableAudio != 0) {
            audioReady = initAudio(fmt, cfg.audioSampleRate, audioEncName);
        }

        if (!(m_fmtCtx->oformat->flags & AVFMT_NOFILE)) {
            const std::filesystem::path outFsPath(tools3000::core::WinUtils::utf8ToWstring(outputPathUtf8));
            const bool onHdd = tools3000::core::WinUtils::isPathOnRotationalDisk(outFsPath);
            const auto memTier = tools3000::core::currentAdaptiveResourceBudgets().memoryTier;
            const int avioBufBytes = tools3000::core::resolveRecordingAvioBufferBytes(onHdd, memTier);
            AVDictionary* ioOpts = nullptr;
            av_dict_set_int(&ioOpts, "blocksize", avioBufBytes, 0);
            const int openRet = avio_open2(&m_fmtCtx->pb, outputPathUtf8.c_str(), AVIO_FLAG_WRITE, nullptr, &ioOpts);
            av_dict_free(&ioOpts);
            if (openRet < 0) {
                return false;
            }
        }
        AVDictionary* muxOpts = nullptr;
        if (fmt == RecordFormat::MP4_H264 || fmt == RecordFormat::MP4_H265) {
            av_dict_set(&muxOpts, "movflags", "+frag_keyframe+empty_moov+default_base_moof", 0);
        }
        const int hdrRet = avformat_write_header(m_fmtCtx, &muxOpts);
        av_dict_free(&muxOpts);
        if (hdrRet < 0) return false;
        m_headerWritten = true;

        m_videoFrame = av_frame_alloc();
        m_videoPkt = av_packet_alloc();
        if (!m_videoFrame || !m_videoPkt) return false;
        m_videoFrame->format = m_videoCtx->pix_fmt;
        m_videoFrame->width = cfg.width;
        m_videoFrame->height = cfg.height;
        if (m_videoCtx->pix_fmt == AV_PIX_FMT_NV12 || m_videoCtx->pix_fmt == AV_PIX_FMT_YUV420P) {
            m_videoFrame->colorspace = AVCOL_SPC_BT709;
            m_videoFrame->color_primaries = AVCOL_PRI_BT709;
            m_videoFrame->color_trc = AVCOL_TRC_BT709;
            m_videoFrame->color_range = AVCOL_RANGE_MPEG;
        }
        if (av_frame_get_buffer(m_videoFrame, 0) < 0) return false;

        m_width = cfg.width;
        m_height = cfg.height;
        encName = chosen->name;
        const bool actualHardware = resolveActualHardwareEncoderFlag(chosen->name, chosenMfPass, chosenMfHwVerified);
        reply.ok = 1;
        reply.hardwareEncoder = actualHardware ? 1 : 0;
        reply.audioEnabled = audioReady ? 1 : 0;
        reply.audioFrameSamples = (m_audioFrame != nullptr) ? m_audioFrame->nb_samples : 1024;
        LOG_INFO("RecordEncodeWorker: selected FFmpeg encoder={} (mfPass={}, actualHw={})",
                 encName, chosenMfPass, actualHardware);
        return true;
    }

    bool encodeVideo(const uint8_t* srcData, const RecVideoFrameWire& wf) {
        if (m_mfD3d11 && m_mfD3d11->isActive()) {
            const CapturePixelFormat pixFmt =
                (wf.pixelFormat == 0) ? CapturePixelFormat::Bgra32 : CapturePixelFormat::Bgr24;
            return m_mfD3d11->writeVideoFrame(
                srcData, wf.width, wf.height, wf.stride, pixFmt, wf.pts, wf.isKeyFrame != 0);
        }
        if (!m_videoCtx || !m_videoFrame || !m_videoPkt || !srcData) return false;
        if (av_frame_make_writable(m_videoFrame) < 0) return false;
        const int bpp = (wf.pixelFormat == 0) ? 4 : 3;
        if (!tryFastParallelBgrToYuv420AvFrame(
                srcData, wf.stride, m_width, m_height, bpp, m_videoFrame)) {
            const AVPixelFormat srcFmt = (wf.pixelFormat == 0) ? AV_PIX_FMT_BGRA : AV_PIX_FMT_BGR24;
            if (!m_swsCtx || m_swsSrcFmt != srcFmt) {
                if (m_swsCtx) {
                    sws_freeContext(m_swsCtx);
                    m_swsCtx = nullptr;
                }
                m_swsCtx = sws_getContext(
                    m_width, m_height, srcFmt,
                    m_width, m_height, m_videoCtx->pix_fmt,
                    SWS_FAST_BILINEAR, nullptr, nullptr, nullptr);
                if (!m_swsCtx) return false;
                m_swsSrcFmt = srcFmt;
            }
            if (!safeSwsScalePackedToAvFrame(
                    m_swsCtx, srcData, wf.stride, m_width, m_height, bpp, m_videoFrame, &m_swsScratch)) {
                return false;
            }
        }
        m_videoFrame->pts = wf.pts;
        m_videoFrame->pict_type = (wf.isKeyFrame != 0) ? AV_PICTURE_TYPE_I : AV_PICTURE_TYPE_NONE;
        if (avcodec_send_frame(m_videoCtx, m_videoFrame) < 0) return false;
        return drainVideoPackets();
    }

    bool encodeAudio(const uint8_t* pcmBytes, int nbSamples, int64_t pts) {
        if (m_mfD3d11 && m_mfD3d11->isActive()) {
            return m_mfD3d11->writeAudioSamples(
                reinterpret_cast<const float*>(pcmBytes), nbSamples, m_audioChannels, pts);
        }
        if (!m_audioCtx || !m_audioFrame || !m_audioSwr || !m_audioPkt || !pcmBytes) return false;
        if (nbSamples != m_audioFrame->nb_samples) return false;
        if (av_frame_make_writable(m_audioFrame) < 0) return false;
        const uint8_t* inPtr[] = {pcmBytes};
        const int converted = swr_convert(m_audioSwr, m_audioFrame->data, m_audioFrame->nb_samples, inPtr, nbSamples);
        if (converted != nbSamples) return false;
        m_audioFrame->pts = pts;
        m_audioFrame->duration = converted;
        if (avcodec_send_frame(m_audioCtx, m_audioFrame) < 0) return false;
        return drainAudioPackets();
    }

    bool finalize(bool& outCloseOk) {
        outCloseOk = true;
        if (m_mfD3d11 && m_mfD3d11->isActive()) {
            const bool mfOk = m_mfD3d11->finalize(outCloseOk);
            m_mfD3d11.reset();
            return mfOk && outCloseOk;
        }
        bool ok = true;
        if (m_headerWritten && m_fmtCtx) {
            if (m_videoCtx) {
                if (avcodec_send_frame(m_videoCtx, nullptr) >= 0) {
                    if (!drainVideoPackets()) ok = false;
                } else {
                    ok = false;
                }
            }
            if (m_audioCtx) {
                if (avcodec_send_frame(m_audioCtx, nullptr) >= 0) {
                    if (!drainAudioPackets()) ok = false;
                }
            }
            if (av_write_trailer(m_fmtCtx) < 0) {
                ok = false;
            }
        }
        cleanup(outCloseOk);
        return ok && outCloseOk;
    }

private:
    bool initAudio(RecordFormat fmt, int sampleRate, std::string& audioEncName) {
        const AVCodecID codecId = (fmt == RecordFormat::WebM_VP9) ? AV_CODEC_ID_OPUS : AV_CODEC_ID_AAC;
        const AVCodec* codec = avcodec_find_encoder(codecId);
        if (!codec) return false;

        AVCodecContext* ctx = avcodec_alloc_context3(codec);
        if (!ctx) return false;
        ctx->sample_rate = sampleRate;
        ctx->time_base = {1, sampleRate};
        ctx->bit_rate = 192'000;
        ctx->sample_fmt = pickAudioSampleFmt(codec);
        AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO;
        if (av_channel_layout_copy(&ctx->ch_layout, &stereo) < 0) {
            avcodec_free_context(&ctx);
            return false;
        }
        if (m_fmtCtx->oformat->flags & AVFMT_GLOBALHEADER) {
            ctx->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
        }
        if (avcodec_open2(ctx, codec, nullptr) < 0) {
            avcodec_free_context(&ctx);
            return false;
        }

        AVFrame* frame = av_frame_alloc();
        AVPacket* pkt = av_packet_alloc();
        SwrContext* swr = nullptr;
        auto rollback = [&]() {
            if (pkt) av_packet_free(&pkt);
            if (frame) av_frame_free(&frame);
            if (swr) swr_free(&swr);
            if (ctx) avcodec_free_context(&ctx);
        };
        if (!frame || !pkt) { rollback(); return false; }
        frame->format = ctx->sample_fmt;
        frame->sample_rate = ctx->sample_rate;
        frame->nb_samples = ctx->frame_size > 0 ? ctx->frame_size : 1024;
        if (av_channel_layout_copy(&frame->ch_layout, &ctx->ch_layout) < 0 ||
            av_frame_get_buffer(frame, 0) < 0) {
            rollback();
            return false;
        }
        AVChannelLayout inLayout = AV_CHANNEL_LAYOUT_STEREO;
        if (swr_alloc_set_opts2(&swr, &ctx->ch_layout, ctx->sample_fmt, ctx->sample_rate,
                                &inLayout, AV_SAMPLE_FMT_FLT, sampleRate, 0, nullptr) < 0 ||
            !swr || swr_init(swr) < 0) {
            rollback();
            return false;
        }
        AVStream* stream = avformat_new_stream(m_fmtCtx, codec);
        if (!stream || avcodec_parameters_from_context(stream->codecpar, ctx) < 0) {
            rollback();
            return false;
        }
        stream->time_base = ctx->time_base;

        m_audioCtx = ctx;
        m_audioStream = stream;
        m_audioFrame = frame;
        m_audioPkt = pkt;
        m_audioSwr = swr;
        audioEncName = codec->name;
        return true;
    }

    bool drainVideoPackets() {
        while (true) {
            const int r = avcodec_receive_packet(m_videoCtx, m_videoPkt);
            if (r == AVERROR(EAGAIN) || r == AVERROR_EOF) return true;
            if (r < 0) return false;
            av_packet_rescale_ts(m_videoPkt, m_videoCtx->time_base, m_videoStream->time_base);
            m_videoPkt->stream_index = m_videoStream->index;
            const int w = av_interleaved_write_frame(m_fmtCtx, m_videoPkt);
            av_packet_unref(m_videoPkt);
            if (w < 0) return false;
        }
    }

    bool drainAudioPackets() {
        while (true) {
            const int r = avcodec_receive_packet(m_audioCtx, m_audioPkt);
            if (r == AVERROR(EAGAIN) || r == AVERROR_EOF) return true;
            if (r < 0) return false;
            av_packet_rescale_ts(m_audioPkt, m_audioCtx->time_base, m_audioStream->time_base);
            m_audioPkt->stream_index = m_audioStream->index;
            const int w = av_interleaved_write_frame(m_fmtCtx, m_audioPkt);
            av_packet_unref(m_audioPkt);
            if (w < 0) return false;
        }
    }

    void cleanup(bool& outCloseOk) {
        if (m_mfD3d11) {
            m_mfD3d11->abortAndClose();
            m_mfD3d11.reset();
        }
        if (m_audioPkt) { av_packet_free(&m_audioPkt); m_audioPkt = nullptr; }
        if (m_audioSwr) { swr_free(&m_audioSwr); m_audioSwr = nullptr; }
        if (m_audioFrame) { av_frame_free(&m_audioFrame); m_audioFrame = nullptr; }
        if (m_audioCtx) { avcodec_free_context(&m_audioCtx); m_audioCtx = nullptr; }
        if (m_videoPkt) { av_packet_free(&m_videoPkt); m_videoPkt = nullptr; }
        if (m_swsCtx) { sws_freeContext(m_swsCtx); m_swsCtx = nullptr; }
        m_swsScratch.release();
        if (m_videoFrame) { av_frame_free(&m_videoFrame); m_videoFrame = nullptr; }
        if (m_videoCtx) { avcodec_free_context(&m_videoCtx); m_videoCtx = nullptr; }
        if (m_fmtCtx) {
            if (m_fmtCtx->pb && avio_closep(&m_fmtCtx->pb) < 0) {
                outCloseOk = false;
            }
            avformat_free_context(m_fmtCtx);
            m_fmtCtx = nullptr;
        }
        m_videoStream = nullptr;
        m_audioStream = nullptr;
        m_headerWritten = false;
    }

    std::unique_ptr<MfD3d11Encoder> m_mfD3d11;
    AVFormatContext* m_fmtCtx = nullptr;
    AVCodecContext* m_videoCtx = nullptr;
    AVStream* m_videoStream = nullptr;
    AVFrame* m_videoFrame = nullptr;
    AVPacket* m_videoPkt = nullptr;
    SwsContext* m_swsCtx = nullptr;
    SafeSwsScratchBuffer m_swsScratch;
    AVPixelFormat m_swsSrcFmt = AV_PIX_FMT_NONE;
    AVCodecContext* m_audioCtx = nullptr;
    AVStream* m_audioStream = nullptr;
    AVFrame* m_audioFrame = nullptr;
    AVPacket* m_audioPkt = nullptr;
    SwrContext* m_audioSwr = nullptr;
    int m_width = 0;
    int m_height = 0;
    int m_audioChannels = 2;
    bool m_headerWritten = false;
};

} // namespace

// ─────────────────────────────────────────────────────────────────────────────
// 双轨硬件编码真实性判定与候选规划（公开给 ScreenRecorder 与单测复用）
// ─────────────────────────────────────────────────────────────────────────────

bool resolveActualHardwareEncoderFlag(
    std::string_view codecName,
    int mfPass,
    bool mfHardwareVerified) noexcept {
    if (codecName.empty()) return false;
    if (codecName == kMfD3d11H264EncoderId || codecName == kMfD3d11HevcEncoderId) {
        return mfHardwareVerified;
    }
    if (codecName.find("_nvenc") != std::string_view::npos ||
        codecName.find("_amf") != std::string_view::npos ||
        codecName.find("_qsv") != std::string_view::npos) {
        return true;
    }
    if (codecName.find("_mf") != std::string_view::npos) {
        // mfPass >= 1 为微软软件 MFT 回退通道，绝对禁止伪报为 GPU 硬编
        return (mfPass == 0) && mfHardwareVerified;
    }
    return false;
}

std::vector<std::string> buildDualTrackEncoderCandidatePlan(
    RecordFormat format,
    int width,
    int height,
    RecordEncoderMode mode,
    GpuVendor vendor,
    const std::vector<std::string>& blockedCodecs) {
    std::vector<std::string> out;
    auto isBlocked = [&](std::string_view name) {
        return std::find(blockedCodecs.begin(), blockedCodecs.end(), name) != blockedCodecs.end();
    };
    auto pushIfAllowed = [&](std::string_view name) {
        if (name.empty()) return;
        const bool isHw = isHardwareEncoderCodecName(name);
        if (mode == RecordEncoderMode::SoftwareOnly && isHw) return;
        if (mode == RecordEncoderMode::HardwareOnly && !isHw) return;
        if (isHw && isVendorSpecificMismatch(name, vendor)) return;
        if (isHw && isBlocked(name)) return;
        if (std::find(out.begin(), out.end(), name) == out.end()) {
            out.emplace_back(name);
        }
    };

    const int64_t area = static_cast<int64_t>((std::max)(0, width)) * static_cast<int64_t>((std::max)(0, height));
    if (format == RecordFormat::MP4_H264) {
        // 轨道 1：FFmpeg 独立 GPU 硬编（按厂商精准剪枝）
        for (const char* name : {"h264_nvenc", "h264_amf", "h264_qsv"}) {
            pushIfAllowed(name);
        }
        // 轨道 2：纯 Windows 原生 D3D11 + Media Foundation 硬件 MFT（零外部依赖，x64/ARM64 通用）
        pushIfAllowed(kMfD3d11H264EncoderId);
        // 兼容层：FFmpeg Media Foundation wrapper（严禁伪报硬编）
        pushIfAllowed("h264_mf");
        if (area > (1920LL * 1200LL)) {
            pushIfAllowed(kMfD3d11HevcEncoderId);
            pushIfAllowed("hevc_mf");
        }
        // 兜底层：高稳软编
        for (const char* name : {"libx264", "libopenh264", "mpeg4"}) {
            pushIfAllowed(name);
        }
    } else if (format == RecordFormat::MP4_H265) {
        for (const char* name : {"hevc_nvenc", "hevc_amf", "hevc_qsv"}) {
            pushIfAllowed(name);
        }
        pushIfAllowed(kMfD3d11HevcEncoderId);
        pushIfAllowed("hevc_mf");
        for (const char* name : {"libx265", "libx264", "mpeg4"}) {
            pushIfAllowed(name);
        }
    } else if (format == RecordFormat::WebM_VP9) {
        pushIfAllowed("libvpx-vp9");
    } else if (format == RecordFormat::GIF) {
        pushIfAllowed("gif");
    }
    return out;
}

std::vector<std::string> selectAvailableDualTrackEncoderNames(
    RecordFormat format,
    bool softwareFallbackOnly) {
    const auto mode = softwareFallbackOnly ? RecordEncoderMode::SoftwareOnly : RecordEncoderMode::Auto;
    const auto plan = buildDualTrackEncoderCandidatePlan(
        format, 0, 0, mode, detectPrimaryGpuIdentity().vendor, {});
    std::vector<std::string> names;
    for (const auto& name : plan) {
        if (isNativeD3d11MfCodec(name) || avcodec_find_encoder_by_name(name.c_str()) != nullptr) {
            names.push_back(name);
        }
    }
    if (format == RecordFormat::GIF || (format == RecordFormat::WebM_VP9 && names.empty())) {
        const AVCodecID cid = (format == RecordFormat::GIF) ? AV_CODEC_ID_GIF : AV_CODEC_ID_VP9;
        if (const AVCodec* fb = avcodec_find_encoder(cid); fb && fb->name &&
            std::find(names.begin(), names.end(), fb->name) == names.end()) {
            names.emplace_back(fb->name);
        }
    }
    return names;
}

// ─────────────────────────────────────────────────────────────────────────────
// 宿主侧 RecordEncodeWorkerClient 实现
// ─────────────────────────────────────────────────────────────────────────────

RecordEncodeWorkerClient::~RecordEncodeWorkerClient() {
    abortAndClose();
}

bool RecordEncodeWorkerClient::isAvailableForFormat(
    RecordFormat format,
    const std::filesystem::path& workerExeOverride) {
    if (format == RecordFormat::GIF) {
        return false;
    }
    if (worker::isRunningInsideWorkerProcess() || worker::envFlagEnabled(L"TOOLS3000_RECORD_ENCODE_INPROC")) {
        return false;
    }
    return !worker::resolveHostWorkerExecutablePath(workerExeOverride).empty();
}

bool RecordEncodeWorkerClient::start(
    const RecordEncodeInitConfig& cfg,
    RecordEncodeInitResult& outResult,
    const std::filesystem::path& workerExeOverride) {
    abortAndClose();
    outResult = {};
    if (!isAvailableForFormat(cfg.format, workerExeOverride)) {
        return false;
    }
    if (cfg.width <= 0 || cfg.height <= 0 || cfg.fps <= 0 || cfg.workingOutputPathUtf8.empty()) {
        return false;
    }

    const std::filesystem::path exePath = worker::resolveHostWorkerExecutablePath(workerExeOverride);
    if (exePath.empty()) return false;

    const size_t slotBytes = (std::max<size_t>)(65536ULL, static_cast<size_t>(cfg.width) * static_cast<size_t>(cfg.height) * 4ULL);
    const std::wstring shmName = worker::makeLocalObjectName(L"RecFrame");
    const DWORD sizeHigh = static_cast<DWORD>(static_cast<uint64_t>(slotBytes) >> 32);
    const DWORD sizeLow = static_cast<DWORD>(static_cast<uint64_t>(slotBytes) & 0xFFFFFFFFULL);
    worker::ScopedHandle shm(CreateFileMappingW(INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE, sizeHigh, sizeLow, shmName.c_str()));
    if (!shm) {
        outResult.error = "create_shm_failed(err=" + std::to_string(GetLastError()) + ")";
        return false;
    }
    worker::ScopedMapView view(MapViewOfFile(shm.get(), FILE_MAP_WRITE, 0, 0, slotBytes));
    if (!view) {
        outResult.error = "map_shm_failed(err=" + std::to_string(GetLastError()) + ")";
        return false;
    }

    const std::wstring pipeName = worker::makeLocalPipeName(L"RecEncode");
    worker::ScopedHandle pipeServer(CreateNamedPipeW(
        pipeName.c_str(),
        PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1,
        worker::Constants::kPipeBufferBytes,
        worker::Constants::kPipeBufferBytes,
        0,
        nullptr));
    if (!pipeServer) {
        outResult.error = "create_pipe_failed(err=" + std::to_string(GetLastError()) + ")";
        return false;
    }

    const std::vector<std::wstring> args = {
        std::wstring(worker::Constants::kFlagWorkerMode) + worker::Constants::kModeRecordEncode,
        std::wstring(worker::Constants::kFlagPipeName) + pipeName,
        std::wstring(worker::Constants::kFlagParentPid) + std::to_wstring(GetCurrentProcessId()),
    };
    worker::ScopedHandle childProc;
    DWORD childPid = 0;
    if (!worker::launchHiddenWorkerProcess(exePath, args, childProc, &childPid)) {
        outResult.error = "launch_process_failed(err=" + std::to_string(GetLastError()) + ")";
        return false;
    }
    if (!worker::waitForPipeClientWithTimeout(pipeServer.get(), childProc.get(), worker::Constants::kPipeConnectTimeoutMs)) {
        DWORD childExit = STILL_ACTIVE;
        GetExitCodeProcess(childProc.get(), &childExit);
        outResult.error = "pipe_connect_failed(childExit=" + std::to_string(childExit) + ")";
        TerminateProcess(childProc.get(), 1);
        return false;
    }

    const std::wstring probeShmName = worker::makeLocalObjectName(L"RecProbe");
    worker::ScopedHandle probeShm(CreateFileMappingW(
        INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE, 0, sizeof(RecProbeStatusSlot), probeShmName.c_str()));
    worker::ScopedMapView probeView(probeShm
        ? MapViewOfFile(probeShm.get(), FILE_MAP_ALL_ACCESS, 0, 0, sizeof(RecProbeStatusSlot))
        : nullptr);
    auto* probeSlot = probeView ? reinterpret_cast<RecProbeStatusSlot*>(probeView.bytes()) : nullptr;
    if (probeSlot) std::memset(probeSlot, 0, sizeof(RecProbeStatusSlot));

    RecCmdHeader cmd{};
    cmd.command = static_cast<uint32_t>(RecCommand::Init);
    RecInitWire initWire{};
    initWire.format = static_cast<int32_t>(cfg.format);
    initWire.width = cfg.width;
    initWire.height = cfg.height;
    initWire.fps = cfg.fps;
    initWire.bitrateMbps = cfg.bitrateMbps;
    initWire.enableAudio = cfg.enableAudio ? 1 : 0;
    initWire.audioSampleRate = cfg.audioSampleRate;
    initWire.audioChannels = cfg.audioChannels;
    initWire.frameSlotBytes = static_cast<uint64_t>(slotBytes);
    initWire.encoderMode = static_cast<int32_t>(cfg.encoderMode);

    const std::string shmNameUtf8 = tools3000::core::WinUtils::wstringToUtf8(shmName);
    const std::string probeShmNameUtf8 = tools3000::core::WinUtils::wstringToUtf8(probeShmName);
    if (!worker::writePod(pipeServer.get(), cmd, /*overlapped=*/true) ||
        !worker::writePod(pipeServer.get(), initWire, /*overlapped=*/true) ||
        !worker::writeString(pipeServer.get(), shmNameUtf8, /*overlapped=*/true) ||
        !worker::writeString(pipeServer.get(), cfg.workingOutputPathUtf8, /*overlapped=*/true) ||
        !worker::writeString(pipeServer.get(), cfg.traceId, /*overlapped=*/true) ||
        !worker::writeString(pipeServer.get(), probeShmNameUtf8, /*overlapped=*/true) ||
        !worker::writeString(pipeServer.get(), cfg.blockedCodecsCsv, /*overlapped=*/true)) {
        outResult.error = "init_write_failed(err=" + std::to_string(GetLastError()) + ")";
        TerminateProcess(childProc.get(), 1);
        return false;
    }

    RecInitReplyWire reply{};
    std::string encName;
    std::string audioEncName;
    const auto initDeadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(kRecInitTimeoutMs);
    const bool readOk =
        worker::readPod(pipeServer.get(), reply, /*overlapped=*/true, remainingDeadlineMs(initDeadline)) &&
        worker::readString(pipeServer.get(), encName, /*overlapped=*/true, remainingDeadlineMs(initDeadline)) &&
        worker::readString(pipeServer.get(), audioEncName, /*overlapped=*/true, remainingDeadlineMs(initDeadline));
    if (!readOk || reply.ok == 0) {
        const DWORD readErr = GetLastError();
        DWORD childExit = STILL_ACTIVE;
        GetExitCodeProcess(childProc.get(), &childExit);
        if (!readOk) {
            outResult.timedOutOrCrashed = true;
            outResult.hungCodecName = readActiveProbeCodec(probeSlot);
            const bool timedOut =
                (readErr == ERROR_TIMEOUT || readErr == WAIT_TIMEOUT || childExit == STILL_ACTIVE);
            outResult.error = (timedOut ? "init_timeout(childExit=" : "init_eof(childExit=")
                + std::to_string(childExit) + ",err=" + std::to_string(readErr)
                + (outResult.hungCodecName.empty() ? "" : ",codec=" + outResult.hungCodecName) + ")";
        } else {
            outResult.error = "worker_init_rejected(childExit=" + std::to_string(childExit) + ")";
        }
        TerminateProcess(childProc.get(), 1);
        return false;
    }

    m_pipe = std::move(pipeServer);
    m_childProcess = std::move(childProc);
    m_frameShm = std::move(shm);
    m_frameView = std::move(view);
    m_frameSlotBytes = slotBytes;
    m_childPid = childPid;
    m_audioEnabled = (reply.audioEnabled != 0);
    m_audioFrameSamples = (reply.audioFrameSamples > 0) ? reply.audioFrameSamples : 1024;
    m_finalized = false;

    outResult.ok = true;
    outResult.encoderName = std::move(encName);
    outResult.hardwareEncoder = (reply.hardwareEncoder != 0);
    outResult.audioEnabled = m_audioEnabled;
    outResult.audioEncoderName = std::move(audioEncName);
    outResult.audioFrameSamples = m_audioFrameSamples;

    LOG_INFO("RecordEncodeWorker: isolated encoder started (pid={}, video={}, hw={}, audio={})",
             m_childPid, outResult.encoderName, outResult.hardwareEncoder,
             outResult.audioEnabled ? outResult.audioEncoderName : "none");
    return true;
}

bool RecordEncodeWorkerClient::stageVideoFrame(
    const uint8_t* data,
    int width,
    int height,
    int stride,
    CapturePixelFormat format) {
    if (!m_pipe || !m_frameView || !data || width <= 0 || height <= 0 || stride <= 0) {
        return false;
    }
    const int bpp = (format == CapturePixelFormat::Bgra32) ? 4 : 3;
    const int packedStride = width * bpp;
    const size_t totalBytes = static_cast<size_t>(packedStride) * static_cast<size_t>(height);
    if (totalBytes > m_frameSlotBytes) {
        return false;
    }

    uint8_t* dst = m_frameView.bytes();
    if (stride == packedStride) {
        std::memcpy(dst, data, totalBytes);
    } else {
        for (int y = 0; y < height; ++y) {
            std::memcpy(dst + static_cast<size_t>(y) * packedStride,
                        data + static_cast<size_t>(y) * stride,
                        static_cast<size_t>(packedStride));
        }
    }
    m_stagedWidth = width;
    m_stagedHeight = height;
    m_stagedStride = packedStride;
    m_stagedPixelFormat = (format == CapturePixelFormat::Bgra32) ? 0 : 1;
    m_hasStagedFrame = true;
    return true;
}

bool RecordEncodeWorkerClient::commitStagedVideoFrame(int64_t pts, bool isKeyFrame) {
    if (!m_pipe || !m_hasStagedFrame) {
        return false;
    }
    RecCmdHeader cmd{};
    cmd.command = static_cast<uint32_t>(RecCommand::VideoFrame);
    RecVideoFrameWire wf{};
    wf.pts = pts;
    wf.width = m_stagedWidth;
    wf.height = m_stagedHeight;
    wf.stride = m_stagedStride;
    wf.pixelFormat = m_stagedPixelFormat;
    wf.isKeyFrame = isKeyFrame ? 1 : 0;

    RecAckWire ack{};
    if (!worker::writePod(m_pipe.get(), cmd, /*overlapped=*/true) ||
        !worker::writePod(m_pipe.get(), wf, /*overlapped=*/true) ||
        !worker::readPod(m_pipe.get(), ack, /*overlapped=*/true, kRecFrameTimeoutMs)) {
        return false;
    }
    return ack.ok != 0;
}

bool RecordEncodeWorkerClient::sendVideoFrame(
    const uint8_t* data,
    int width,
    int height,
    int stride,
    CapturePixelFormat format,
    int64_t pts,
    bool isKeyFrame) {
    if (!stageVideoFrame(data, width, height, stride, format)) {
        return false;
    }
    return commitStagedVideoFrame(pts, isKeyFrame);
}

bool RecordEncodeWorkerClient::sendAudioSamples(
    const float* interleavedSamples,
    int nbSamples,
    int channels,
    int64_t pts) {
    if (!m_pipe || !m_audioEnabled || !interleavedSamples || nbSamples <= 0 || channels <= 0) {
        return false;
    }
    const uint32_t byteCount = static_cast<uint32_t>(nbSamples) * static_cast<uint32_t>(channels) * sizeof(float);
    RecCmdHeader cmd{};
    cmd.command = static_cast<uint32_t>(RecCommand::AudioChunk);
    RecAudioChunkWire ac{};
    ac.pts = pts;
    ac.nbSamples = nbSamples;
    ac.channels = channels;
    ac.byteCount = byteCount;

    RecAckWire ack{};
    if (!worker::writePod(m_pipe.get(), cmd, /*overlapped=*/true) ||
        !worker::writePod(m_pipe.get(), ac, /*overlapped=*/true) ||
        !worker::writeExact(m_pipe.get(), interleavedSamples, byteCount, /*overlapped=*/true) ||
        !worker::readPod(m_pipe.get(), ack, /*overlapped=*/true, kRecFrameTimeoutMs)) {
        return false;
    }
    return ack.ok != 0;
}

bool RecordEncodeWorkerClient::finalize(bool& outCloseOk) {
    outCloseOk = true;
    if (!m_pipe) return false;
    m_finalized = true;

    RecCmdHeader cmd{};
    cmd.command = static_cast<uint32_t>(RecCommand::Finalize);
    RecAckWire ack{};
    const bool ioOk =
        worker::writePod(m_pipe.get(), cmd, /*overlapped=*/true) &&
        worker::readPod(m_pipe.get(), ack, /*overlapped=*/true, kRecFinalTimeoutMs);

    outCloseOk = ioOk && (ack.extra != 0);
    const bool ok = ioOk && (ack.ok != 0);
    abortAndClose();
    return ok;
}

void RecordEncodeWorkerClient::abortAndClose() {
    if (m_pipe) {
        if (!m_finalized) {
            RecCmdHeader cmd{};
            cmd.command = static_cast<uint32_t>(RecCommand::Abort);
            worker::writePod(m_pipe.get(), cmd, /*overlapped=*/true);
            FlushFileBuffers(m_pipe.get());
        }
        DisconnectNamedPipe(m_pipe.get());
        m_pipe.reset();
    }
    m_frameView.reset();
    m_frameShm.reset();
    m_frameSlotBytes = 0;
    m_stagedWidth = 0;
    m_stagedHeight = 0;
    m_stagedStride = 0;
    m_stagedPixelFormat = 0;
    m_hasStagedFrame = false;
    if (m_childProcess) {
        if (WaitForSingleObject(m_childProcess.get(), worker::Constants::kWorkerGracefulExitWaitMs) == WAIT_TIMEOUT) {
            TerminateProcess(m_childProcess.get(), 0);
            WaitForSingleObject(m_childProcess.get(), 1000);
        }
        m_childProcess.reset();
    }
    m_childPid = 0;
    m_audioEnabled = false;
    m_finalized = false;
}

// ─────────────────────────────────────────────────────────────────────────────
// 子进程侧 runRecordEncodeWorkerProcess 实现
// ─────────────────────────────────────────────────────────────────────────────

int runRecordEncodeWorkerProcess(int argc, const wchar_t* const* argv) {
    // 子进程入口初始化多线程 COM 与 Media Foundation，防止 Win11 MFT 在未初始化线程挂起
    ScopedWorkerComAndMf comMfGuard;

    const std::wstring pipeName = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagPipeName);
    const std::wstring parentPidStr = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagParentPid);
    const DWORD parentPid = parentPidStr.empty() ? 0u : static_cast<DWORD>(std::wcstoul(parentPidStr.c_str(), nullptr, 10));
    if (pipeName.empty()) {
        return 2;
    }

    worker::ParentProcessWatchdog watchdog(parentPid);
    worker::ScopedHandle pipe = worker::connectPipeClientWithRetry(pipeName, worker::Constants::kPipeConnectTimeoutMs);
    if (!pipe) {
        return 3;
    }

    WorkerEncoderSession session;
    worker::ScopedHandle shm;
    worker::ScopedMapView shmView;
    uint64_t slotBytes = 0;
    std::vector<uint8_t> audioScratch;
    std::optional<tools3000::core::TraceId::Scope> traceScope;

    while (true) {
        RecCmdHeader hdr{};
        if (!worker::readPod(pipe.get(), hdr, /*overlapped=*/false)) {
            break;
        }
        if (hdr.magic != kRecProtoMagic || hdr.version != kRecProtoVersion) {
            break;
        }
        const auto cmd = static_cast<RecCommand>(hdr.command);
        if (cmd == RecCommand::Init) {
            RecInitWire initWire{};
            std::string shmNameUtf8;
            std::string outPathUtf8;
            std::string traceId;
            std::string probeShmNameUtf8;
            std::string blockedCodecsCsv;
            if (!worker::readPod(pipe.get(), initWire, /*overlapped=*/false) ||
                !worker::readString(pipe.get(), shmNameUtf8, /*overlapped=*/false) ||
                !worker::readString(pipe.get(), outPathUtf8, /*overlapped=*/false) ||
                !worker::readString(pipe.get(), traceId, /*overlapped=*/false) ||
                !worker::readString(pipe.get(), probeShmNameUtf8, /*overlapped=*/false) ||
                !worker::readString(pipe.get(), blockedCodecsCsv, /*overlapped=*/false)) {
                break;
            }
            if (!traceId.empty()) {
                traceScope.emplace(traceId);
            }
            const std::wstring shmNameW = tools3000::core::WinUtils::utf8ToWstring(shmNameUtf8);
            shm.reset(OpenFileMappingW(FILE_MAP_READ, FALSE, shmNameW.c_str()));
            slotBytes = initWire.frameSlotBytes;
            if (shm && slotBytes > 0) {
                shmView.reset(MapViewOfFile(shm.get(), FILE_MAP_READ, 0, 0, static_cast<SIZE_T>(slotBytes)));
            }
            const std::wstring probeNameW = tools3000::core::WinUtils::utf8ToWstring(probeShmNameUtf8);
            worker::ScopedHandle probeShm(probeNameW.empty() ? nullptr : OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, probeNameW.c_str()));
            worker::ScopedMapView probeView(probeShm
                ? MapViewOfFile(probeShm.get(), FILE_MAP_ALL_ACCESS, 0, 0, sizeof(RecProbeStatusSlot))
                : nullptr);
            auto* probeSlot = probeView ? reinterpret_cast<RecProbeStatusSlot*>(probeView.bytes()) : nullptr;

            RecInitReplyWire reply{};
            std::string encName;
            std::string audioEncName;
            if (shmView) {
                session.init(initWire, outPathUtf8, blockedCodecsCsv, probeSlot, reply, encName, audioEncName);
            }
            if (!worker::writePod(pipe.get(), reply, /*overlapped=*/false) ||
                !worker::writeString(pipe.get(), encName, /*overlapped=*/false) ||
                !worker::writeString(pipe.get(), audioEncName, /*overlapped=*/false)) {
                break;
            }
            if (reply.ok == 0) {
                break;
            }
        } else if (cmd == RecCommand::VideoFrame) {
            RecVideoFrameWire wf{};
            if (!worker::readPod(pipe.get(), wf, /*overlapped=*/false)) {
                break;
            }
            const bool boundsOk = shmView && wf.stride > 0 && wf.height > 0 &&
                static_cast<uint64_t>(wf.stride) * static_cast<uint64_t>(wf.height) <= slotBytes;
            const bool encOk = boundsOk && session.encodeVideo(shmView.bytes(), wf);
            RecAckWire ack{encOk ? 1 : 0, 0};
            if (!worker::writePod(pipe.get(), ack, /*overlapped=*/false) || !encOk) {
                break;
            }
        } else if (cmd == RecCommand::AudioChunk) {
            RecAudioChunkWire ac{};
            if (!worker::readPod(pipe.get(), ac, /*overlapped=*/false)) {
                break;
            }
            if (ac.byteCount == 0 || ac.byteCount > 8u * 1024u * 1024u) {
                break;
            }
            audioScratch.resize(ac.byteCount);
            if (!worker::readExact(pipe.get(), audioScratch.data(), ac.byteCount, /*overlapped=*/false)) {
                break;
            }
            const bool encOk = session.encodeAudio(audioScratch.data(), ac.nbSamples, ac.pts);
            RecAckWire ack{encOk ? 1 : 0, 0};
            if (!worker::writePod(pipe.get(), ack, /*overlapped=*/false)) {
                break;
            }
        } else if (cmd == RecCommand::Finalize) {
            bool closeOk = true;
            const bool finOk = session.finalize(closeOk);
            RecAckWire ack{finOk ? 1 : 0, closeOk ? 1 : 0};
            worker::writePod(pipe.get(), ack, /*overlapped=*/false);
            FlushFileBuffers(pipe.get());
            break;
        } else {
            break;
        }
    }

    shmView.reset();
    shm.reset();
    pipe.reset();
    watchdog.stop();
    return 0;
}

} // namespace tools3000::capture
