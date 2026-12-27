// ─────────────────────────────────────────────────────────────────────────────
// StudioAudioPlayer.cpp — 演播室原生 WASAPI 音轨同步播放器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/recorder/StudioAudioPlayer.h"
#include "core/logger/Logger.h"

#include <windows.h>
#include <audioclient.h>
#include <mmdeviceapi.h>
#include <ks.h>
#include <ksmedia.h>
#include <wrl/client.h>

extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/channel_layout.h>
#include <libavutil/opt.h>
#include <libswresample/swresample.h>
}

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstring>
#include <deque>
#include <vector>

namespace tools3000::capture {

namespace {

using Microsoft::WRL::ComPtr;

enum class WasapiSampleKind {
    Float32,
    Int16,
    Int32,
    Unsupported,
};

WasapiSampleKind classifyMixFormat(const WAVEFORMATEX* fmt) noexcept {
    if (!fmt || fmt->nChannels == 0 || fmt->nSamplesPerSec == 0) {
        return WasapiSampleKind::Unsupported;
    }
    if (fmt->wFormatTag == WAVE_FORMAT_IEEE_FLOAT && fmt->wBitsPerSample == 32) {
        return WasapiSampleKind::Float32;
    }
    if (fmt->wFormatTag == WAVE_FORMAT_PCM && fmt->wBitsPerSample == 16) {
        return WasapiSampleKind::Int16;
    }
    if (fmt->wFormatTag == WAVE_FORMAT_PCM && fmt->wBitsPerSample == 32) {
        return WasapiSampleKind::Int32;
    }
    if (fmt->wFormatTag == WAVE_FORMAT_EXTENSIBLE && fmt->cbSize >= 22) {
        const auto* ext = reinterpret_cast<const WAVEFORMATEXTENSIBLE*>(fmt);
        if (IsEqualGUID(ext->SubFormat, KSDATAFORMAT_SUBTYPE_IEEE_FLOAT) && fmt->wBitsPerSample == 32) {
            return WasapiSampleKind::Float32;
        }
        if (IsEqualGUID(ext->SubFormat, KSDATAFORMAT_SUBTYPE_PCM) && fmt->wBitsPerSample == 16) {
            return WasapiSampleKind::Int16;
        }
        if (IsEqualGUID(ext->SubFormat, KSDATAFORMAT_SUBTYPE_PCM) && fmt->wBitsPerSample == 32) {
            return WasapiSampleKind::Int32;
        }
    }
    return WasapiSampleKind::Unsupported;
}

bool probeHasPlayableAudioStream(const std::string& mediaPathUtf8) noexcept {
    if (mediaPathUtf8.empty()) return false;
    AVFormatContext* fmt = nullptr;
    if (avformat_open_input(&fmt, mediaPathUtf8.c_str(), nullptr, nullptr) < 0 || !fmt) {
        return false;
    }
    bool found = false;
    if (avformat_find_stream_info(fmt, nullptr) >= 0) {
        for (unsigned i = 0; i < fmt->nb_streams; ++i) {
            const auto* par = fmt->streams[i]->codecpar;
            if (par && par->codec_type == AVMEDIA_TYPE_AUDIO && par->sample_rate > 0) {
                if (avcodec_find_decoder(par->codec_id) != nullptr) {
                    found = true;
                    break;
                }
            }
        }
    }
    avformat_close_input(&fmt);
    return found;
}

struct WasapiRenderEndpoint {
    ComPtr<IMMDevice> device;
    ComPtr<IAudioClient> client;
    ComPtr<IAudioRenderClient> renderClient;
    WAVEFORMATEX* mixFormat = nullptr;
    WasapiSampleKind sampleKind = WasapiSampleKind::Unsupported;
    UINT32 bufferFrames = 0;
    int sampleRate = 48000;
    int channels = 2;
    bool started = false;

    void release() noexcept {
        if (client && started) {
            client->Stop();
        }
        started = false;
        renderClient.Reset();
        client.Reset();
        device.Reset();
        if (mixFormat) {
            CoTaskMemFree(mixFormat);
            mixFormat = nullptr;
        }
        bufferFrames = 0;
        sampleKind = WasapiSampleKind::Unsupported;
    }

    ~WasapiRenderEndpoint() {
        release();
    }

    bool init() noexcept {
        release();
        ComPtr<IMMDeviceEnumerator> enumerator;
        if (FAILED(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, IID_PPV_ARGS(&enumerator))) ||
            !enumerator) {
            return false;
        }
        if (FAILED(enumerator->GetDefaultAudioEndpoint(eRender, eConsole, &device)) || !device) {
            return false;
        }
        if (FAILED(device->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
                                    reinterpret_cast<void**>(client.GetAddressOf()))) || !client) {
            release();
            return false;
        }
        if (FAILED(client->GetMixFormat(&mixFormat)) || !mixFormat) {
            release();
            return false;
        }
        sampleKind = classifyMixFormat(mixFormat);
        if (sampleKind == WasapiSampleKind::Unsupported) {
            release();
            return false;
        }
        sampleRate = static_cast<int>(mixFormat->nSamplesPerSec);
        channels = static_cast<int>(mixFormat->nChannels);

        // 80ms 共享模式渲染缓冲：兼顾低延迟 Seek 响应与高负荷零爆音防欠载
        constexpr REFERENCE_TIME kBufferDuration100ns = 800000;
        if (FAILED(client->Initialize(AUDCLNT_SHAREMODE_SHARED, 0, kBufferDuration100ns, 0, mixFormat, nullptr))) {
            release();
            return false;
        }
        if (FAILED(client->GetBufferSize(&bufferFrames)) || bufferFrames == 0) {
            release();
            return false;
        }
        if (FAILED(client->GetService(__uuidof(IAudioRenderClient),
                                      reinterpret_cast<void**>(renderClient.GetAddressOf()))) || !renderClient) {
            release();
            return false;
        }
        return true;
    }

    void ensureStarted() noexcept {
        if (client && !started) {
            if (SUCCEEDED(client->Start())) {
                started = true;
            }
        }
    }

    void ensureStoppedAndReset() noexcept {
        if (client) {
            if (started) {
                client->Stop();
                started = false;
            }
            client->Reset();
        }
    }
};

void writeScaledFramesToWasapi(
    BYTE* dst,
    const float* srcInterleaved,
    size_t frames,
    int channels,
    WasapiSampleKind kind,
    float gain) noexcept {
    const size_t totalSamples = frames * static_cast<size_t>(channels);
    if (gain <= 0.0001f) {
        const size_t bytesPerSample = (kind == WasapiSampleKind::Int16) ? 2u : 4u;
        std::memset(dst, 0, totalSamples * bytesPerSample);
        return;
    }
    if (kind == WasapiSampleKind::Float32) {
        auto* out = reinterpret_cast<float*>(dst);
        for (size_t i = 0; i < totalSamples; ++i) {
            out[i] = std::clamp(srcInterleaved[i] * gain, -1.0f, 1.0f);
        }
    } else if (kind == WasapiSampleKind::Int16) {
        auto* out = reinterpret_cast<int16_t*>(dst);
        for (size_t i = 0; i < totalSamples; ++i) {
            const float s = std::clamp(srcInterleaved[i] * gain, -1.0f, 1.0f);
            out[i] = static_cast<int16_t>(std::lround(s * 32767.0f));
        }
    } else if (kind == WasapiSampleKind::Int32) {
        auto* out = reinterpret_cast<int32_t*>(dst);
        for (size_t i = 0; i < totalSamples; ++i) {
            const float s = std::clamp(srcInterleaved[i] * gain, -1.0f, 1.0f);
            out[i] = static_cast<int32_t>(std::llround(static_cast<double>(s) * 2147483647.0));
        }
    }
}

}  // namespace

StudioAudioPlayer::~StudioAudioPlayer() {
    close();
}

bool StudioAudioPlayer::open(const std::string& mediaPathUtf8) {
    close();
    if (!probeHasPlayableAudioStream(mediaPathUtf8)) {
        return false;
    }

    {
        std::lock_guard lock(m_ctrlMutex);
        m_playing = false;
        m_seekPending = true;
        m_seekTargetSec = 0.0;
        m_targetSpeed = 1.0f;
        ++m_seekGeneration;
    }
    m_audioClockSec.store(0.0, std::memory_order_release);
    m_hasAudio.store(true, std::memory_order_release);
    m_worker = std::jthread([this, path = mediaPathUtf8](std::stop_token st) {
        playbackLoop(st, path);
    });
    return true;
}

void StudioAudioPlayer::close() {
    if (m_worker.joinable()) {
        m_worker.request_stop();
        {
            std::lock_guard lock(m_ctrlMutex);
            m_playing = false;
        }
        m_ctrlCv.notify_all();
        m_worker.join();
    }
    m_hasAudio.store(false, std::memory_order_release);
    m_audioClockSec.store(0.0, std::memory_order_release);
}

void StudioAudioPlayer::syncPlayback(bool playing, double sourceSec, float speed, bool forceSeek) {
    if (!m_hasAudio.load(std::memory_order_acquire)) {
        return;
    }
    const float clampedSpeed = std::clamp(speed, 0.5f, 4.0f);
    const double clampedSec = (std::max)(0.0, sourceSec);
    const double curAudioSec = m_audioClockSec.load(std::memory_order_acquire);

    bool needWake = false;
    {
        std::lock_guard lock(m_ctrlMutex);
        const bool stateChanged = (m_playing != playing);
        const bool speedChanged = (std::fabs(m_targetSpeed - clampedSpeed) > 0.02f);
        const bool driftTooLarge = playing && (std::fabs(curAudioSec - clampedSec) > 0.16);
        const bool resumingFromPause = (!m_playing && playing);

        m_playing = playing;
        m_targetSpeed = clampedSpeed;
        if (forceSeek || resumingFromPause || speedChanged || driftTooLarge) {
            m_seekTargetSec = clampedSec;
            m_seekPending = true;
            ++m_seekGeneration;
            needWake = true;
        } else if (stateChanged) {
            needWake = true;
        }
    }
    if (needWake) {
        m_ctrlCv.notify_all();
    }
}

void StudioAudioPlayer::setMuted(bool muted) noexcept {
    m_muted.store(muted, std::memory_order_release);
}

void StudioAudioPlayer::setVolume(float volume01) noexcept {
    m_volume.store(std::clamp(volume01, 0.0f, 1.0f), std::memory_order_release);
}

void StudioAudioPlayer::playbackLoop(std::stop_token stopToken, std::string mediaPathUtf8) {
    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);

    AVFormatContext* fmtCtx = nullptr;
    AVCodecContext* decCtx = nullptr;
    SwrContext* swrCtx = nullptr;
    AVPacket* pkt = nullptr;
    AVFrame* frame = nullptr;
    int audioIdx = -1;
    AVRational streamTb{1, 1000};
    WasapiRenderEndpoint endpoint;

    auto cleanupAll = [&]() {
        endpoint.release();
        if (swrCtx) swr_free(&swrCtx);
        if (frame) av_frame_free(&frame);
        if (pkt) av_packet_free(&pkt);
        if (decCtx) avcodec_free_context(&decCtx);
        if (fmtCtx) avformat_close_input(&fmtCtx);
        if (SUCCEEDED(comHr)) {
            CoUninitialize();
        }
    };

    if (avformat_open_input(&fmtCtx, mediaPathUtf8.c_str(), nullptr, nullptr) < 0 || !fmtCtx ||
        avformat_find_stream_info(fmtCtx, nullptr) < 0) {
        cleanupAll();
        return;
    }

    for (unsigned i = 0; i < fmtCtx->nb_streams; ++i) {
        if (fmtCtx->streams[i]->codecpar->codec_type == AVMEDIA_TYPE_AUDIO) {
            audioIdx = static_cast<int>(i);
            streamTb = fmtCtx->streams[i]->time_base;
            break;
        }
    }
    if (audioIdx < 0) {
        cleanupAll();
        return;
    }

    const AVCodec* dec = avcodec_find_decoder(fmtCtx->streams[audioIdx]->codecpar->codec_id);
    if (!dec) {
        cleanupAll();
        return;
    }
    decCtx = avcodec_alloc_context3(dec);
    if (!decCtx ||
        avcodec_parameters_to_context(decCtx, fmtCtx->streams[audioIdx]->codecpar) < 0 ||
        avcodec_open2(decCtx, dec, nullptr) < 0) {
        cleanupAll();
        return;
    }

    pkt = av_packet_alloc();
    frame = av_frame_alloc();
    if (!pkt || !frame) {
        cleanupAll();
        return;
    }

    if (!endpoint.init()) {
        LOG_WARN("StudioAudioPlayer: default WASAPI render endpoint unavailable, preview audio muted");
        cleanupAll();
        return;
    }

    float activeSwrSpeed = -1.0f;
    int activeSwrOutRate = 0;
    int activeSwrOutCh = 0;

    auto ensureResampler = [&](float speed) -> bool {
        if (swrCtx &&
            std::fabs(activeSwrSpeed - speed) < 0.01f &&
            activeSwrOutRate == endpoint.sampleRate &&
            activeSwrOutCh == endpoint.channels) {
            return true;
        }
        if (swrCtx) {
            swr_free(&swrCtx);
        }
        AVChannelLayout inLayout{};
        if (decCtx->ch_layout.nb_channels > 0) {
            av_channel_layout_copy(&inLayout, &decCtx->ch_layout);
        } else {
            av_channel_layout_default(&inLayout, 2);
        }
        AVChannelLayout outLayout{};
        av_channel_layout_default(&outLayout, endpoint.channels);

        // 通过提升输入等效采样率实现轻量无依赖倍速音频同步（1.0x / 1.5x / 2.0x）
        const int scaledInRate = std::clamp(
            static_cast<int>(std::lround(static_cast<double>(decCtx->sample_rate) * static_cast<double>(speed))),
            8000, 384000);

        const int ret = swr_alloc_set_opts2(
            &swrCtx,
            &outLayout,
            AV_SAMPLE_FMT_FLT,
            endpoint.sampleRate,
            &inLayout,
            decCtx->sample_fmt,
            scaledInRate,
            0,
            nullptr);
        av_channel_layout_uninit(&inLayout);
        av_channel_layout_uninit(&outLayout);
        if (ret < 0 || !swrCtx || swr_init(swrCtx) < 0) {
            if (swrCtx) swr_free(&swrCtx);
            return false;
        }
        activeSwrSpeed = speed;
        activeSwrOutRate = endpoint.sampleRate;
        activeSwrOutCh = endpoint.channels;
        return true;
    };

    std::deque<float> pcmFifo; // interleaved float32 samples in endpoint.channels
    std::vector<float> tmpChunk;
    bool eofReached = false;
    double fifoHeadSourceSec = 0.0;
    float currentSpeed = 1.0f;

    auto performSeek = [&](double targetSec, float speed) {
        pcmFifo.clear();
        eofReached = false;
        currentSpeed = speed;
        fifoHeadSourceSec = targetSec;
        m_audioClockSec.store(targetSec, std::memory_order_release);

        endpoint.ensureStoppedAndReset();
        const int64_t ts = (streamTb.num > 0 && streamTb.den > 0)
            ? static_cast<int64_t>(std::llround(targetSec * static_cast<double>(streamTb.den) / static_cast<double>(streamTb.num)))
            : static_cast<int64_t>(std::llround(targetSec * static_cast<double>(AV_TIME_BASE)));
        av_seek_frame(fmtCtx, audioIdx, (std::max<int64_t>)(0, ts), AVSEEK_FLAG_BACKWARD);
        avcodec_flush_buffers(decCtx);
        ensureResampler(speed);

        // 快速丢弃回溯关键包中早于 targetSec 的音频帧，确保声画起点精准对齐
        int guard = 0;
        while (!stopToken.stop_requested() && guard < 120) {
            ++guard;
            if (av_read_frame(fmtCtx, pkt) < 0) {
                eofReached = true;
                break;
            }
            if (pkt->stream_index != audioIdx) {
                av_packet_unref(pkt);
                continue;
            }
            if (avcodec_send_packet(decCtx, pkt) >= 0) {
                while (avcodec_receive_frame(decCtx, frame) >= 0) {
                    const double ptsSec = (frame->best_effort_timestamp != AV_NOPTS_VALUE)
                        ? static_cast<double>(frame->best_effort_timestamp) * av_q2d(streamTb)
                        : targetSec;
                    const double frameDurSec = (decCtx->sample_rate > 0)
                        ? static_cast<double>(frame->nb_samples) / static_cast<double>(decCtx->sample_rate)
                        : 0.02;
                    if (ptsSec + frameDurSec >= targetSec - 0.015) {
                        if (swrCtx) {
                            const int outMax = static_cast<int>(av_rescale_rnd(
                                swr_get_delay(swrCtx, decCtx->sample_rate) + frame->nb_samples,
                                endpoint.sampleRate,
                                (std::max)(8000, static_cast<int>(std::lround(decCtx->sample_rate * speed))),
                                AV_ROUND_UP)) + 64;
                            tmpChunk.resize(static_cast<size_t>(outMax) * static_cast<size_t>(endpoint.channels));
                            uint8_t* outPlanes[1] = {reinterpret_cast<uint8_t*>(tmpChunk.data())};
                            const int converted = swr_convert(
                                swrCtx, outPlanes, outMax,
                                const_cast<const uint8_t**>(frame->extended_data), frame->nb_samples);
                            if (converted > 0) {
                                int skipOutFrames = 0;
                                if (ptsSec < targetSec && speed > 0.01f) {
                                    const double skipSourceSec = targetSec - ptsSec;
                                    skipOutFrames = static_cast<int>(std::llround(
                                        (skipSourceSec / static_cast<double>(speed)) * static_cast<double>(endpoint.sampleRate)));
                                    skipOutFrames = std::clamp(skipOutFrames, 0, converted);
                                }
                                const size_t startSample = static_cast<size_t>(skipOutFrames) * static_cast<size_t>(endpoint.channels);
                                const size_t totalSamples = static_cast<size_t>(converted) * static_cast<size_t>(endpoint.channels);
                                if (startSample < totalSamples) {
                                    pcmFifo.insert(pcmFifo.end(), tmpChunk.begin() + static_cast<ptrdiff_t>(startSample),
                                                   tmpChunk.begin() + static_cast<ptrdiff_t>(totalSamples));
                                }
                            }
                        }
                        av_frame_unref(frame);
                        av_packet_unref(pkt);
                        return;
                    }
                    av_frame_unref(frame);
                }
            }
            av_packet_unref(pkt);
        }
    };

    auto decodeUntilMinFrames = [&](size_t minFrames, float speed) {
        const size_t minSamples = minFrames * static_cast<size_t>(endpoint.channels);
        if (!ensureResampler(speed)) return;
        int guard = 0;
        while (!eofReached && pcmFifo.size() < minSamples && guard < 48 && !stopToken.stop_requested()) {
            ++guard;
            if (av_read_frame(fmtCtx, pkt) < 0) {
                eofReached = true;
                break;
            }
            if (pkt->stream_index != audioIdx) {
                av_packet_unref(pkt);
                continue;
            }
            if (avcodec_send_packet(decCtx, pkt) >= 0) {
                while (avcodec_receive_frame(decCtx, frame) >= 0) {
                    const int outMax = static_cast<int>(av_rescale_rnd(
                        swr_get_delay(swrCtx, decCtx->sample_rate) + frame->nb_samples,
                        endpoint.sampleRate,
                        (std::max)(8000, static_cast<int>(std::lround(decCtx->sample_rate * speed))),
                        AV_ROUND_UP)) + 64;
                    tmpChunk.resize(static_cast<size_t>(outMax) * static_cast<size_t>(endpoint.channels));
                    uint8_t* outPlanes[1] = {reinterpret_cast<uint8_t*>(tmpChunk.data())};
                    const int converted = swr_convert(
                        swrCtx, outPlanes, outMax,
                        const_cast<const uint8_t**>(frame->extended_data), frame->nb_samples);
                    if (converted > 0) {
                        const size_t totalSamples = static_cast<size_t>(converted) * static_cast<size_t>(endpoint.channels);
                        pcmFifo.insert(pcmFifo.end(), tmpChunk.begin(), tmpChunk.begin() + static_cast<ptrdiff_t>(totalSamples));
                    }
                    av_frame_unref(frame);
                }
            }
            av_packet_unref(pkt);
        }
    };

    while (!stopToken.stop_requested()) {
        bool playingNow = false;
        bool doSeek = false;
        double seekSec = 0.0;
        float speedNow = 1.0f;

        {
            std::unique_lock lock(m_ctrlMutex);
            if (!m_playing && !m_seekPending && !stopToken.stop_requested()) {
                lock.unlock();
                endpoint.ensureStoppedAndReset();
                lock.lock();
                m_ctrlCv.wait_for(lock, std::chrono::milliseconds(50), [&]() {
                    return stopToken.stop_requested() || m_playing || m_seekPending;
                });
            }
            if (stopToken.stop_requested()) break;
            playingNow = m_playing;
            speedNow = m_targetSpeed;
            if (m_seekPending) {
                doSeek = true;
                seekSec = m_seekTargetSec;
                m_seekPending = false;
            }
        }

        if (doSeek) {
            performSeek(seekSec, speedNow);
        }

        if (!playingNow) {
            endpoint.ensureStoppedAndReset();
            continue;
        }

        if (!endpoint.client || !endpoint.renderClient) {
            if (!endpoint.init()) {
                std::this_thread::sleep_for(std::chrono::milliseconds(60));
                continue;
            }
            activeSwrOutRate = 0;
        }

        UINT32 padding = 0;
        HRESULT hr = endpoint.client->GetCurrentPadding(&padding);
        if (hr == AUDCLNT_E_DEVICE_INVALIDATED || hr == AUDCLNT_E_RESOURCES_INVALIDATED) {
            endpoint.release();
            continue;
        }
        if (FAILED(hr)) {
            std::this_thread::sleep_for(std::chrono::milliseconds(15));
            continue;
        }

        const UINT32 availFrames = (endpoint.bufferFrames > padding) ? (endpoint.bufferFrames - padding) : 0;
        if (availFrames > 0) {
            decodeUntilMinFrames(availFrames, speedNow);
            BYTE* dstBuf = nullptr;
            hr = endpoint.renderClient->GetBuffer(availFrames, &dstBuf);
            if (hr == AUDCLNT_E_DEVICE_INVALIDATED || hr == AUDCLNT_E_RESOURCES_INVALIDATED) {
                endpoint.release();
                continue;
            }
            if (SUCCEEDED(hr) && dstBuf) {
                const size_t availFifoFrames = pcmFifo.size() / static_cast<size_t>(endpoint.channels);
                const size_t framesToCopy = (std::min)(static_cast<size_t>(availFrames), availFifoFrames);
                const float gain = m_muted.load(std::memory_order_acquire)
                    ? 0.0f
                    : m_volume.load(std::memory_order_acquire);

                if (framesToCopy > 0) {
                    const size_t samplesToCopy = framesToCopy * static_cast<size_t>(endpoint.channels);
                    tmpChunk.resize(samplesToCopy);
                    for (size_t i = 0; i < samplesToCopy; ++i) {
                        tmpChunk[i] = pcmFifo.front();
                        pcmFifo.pop_front();
                    }
                    writeScaledFramesToWasapi(dstBuf, tmpChunk.data(), framesToCopy, endpoint.channels, endpoint.sampleKind, gain);
                    fifoHeadSourceSec += (static_cast<double>(framesToCopy) / static_cast<double>(endpoint.sampleRate)) *
                                         static_cast<double>(speedNow);
                }

                if (framesToCopy < static_cast<size_t>(availFrames)) {
                    const size_t remFrames = static_cast<size_t>(availFrames) - framesToCopy;
                    const size_t bytesPerFrame = static_cast<size_t>(endpoint.channels) *
                        ((endpoint.sampleKind == WasapiSampleKind::Int16) ? 2u : 4u);
                    std::memset(dstBuf + framesToCopy * bytesPerFrame, 0, remFrames * bytesPerFrame);
                }

                endpoint.renderClient->ReleaseBuffer(availFrames, 0);
                endpoint.ensureStarted();

                // 扣除仍在声卡硬件缓冲区中排队尚未播出的时长，得出真实扬声器声画同步时钟
                const double queuedOutSec = static_cast<double>(padding + framesToCopy) /
                                            static_cast<double>(endpoint.sampleRate);
                const double audibleSourceSec = (std::max)(0.0, fifoHeadSourceSec - queuedOutSec * static_cast<double>(speedNow));
                m_audioClockSec.store(audibleSourceSec, std::memory_order_release);
            }
        }

        std::unique_lock lock(m_ctrlMutex);
        m_ctrlCv.wait_for(lock, std::chrono::milliseconds(10), [&]() {
            return stopToken.stop_requested() || !m_playing || m_seekPending;
        });
    }

    cleanupAll();
}

}  // namespace tools3000::capture
