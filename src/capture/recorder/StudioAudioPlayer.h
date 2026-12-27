#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// StudioAudioPlayer — 演播室原生 WASAPI 音轨同步播放器
//
// 特性:
//   1. 仅当母带包含有效音轨时按需启动轻量流式解码线程（~96KB 紧凑 PCM 缓冲），无音轨 0 线程 0 句柄；
//   2. 纯 COM (ole32) WASAPI 共享模式渲染，支持设备热插拔自愈与无头/无声卡环境安全降级；
//   3. 完整同步演播室磁性时间轴剪辑（播放/暂停/拖动 Seek/回绕/跨剪辑切片跳变/1.5x~2.0x 倍速重采样）；
//   4. close() 确定性 join 并立即释放 FFmpeg 文件句柄，严禁锁死母带影响原子重命名与清理。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_STUDIOAUDIOPLAYER_H
#define TOOLS3000_CAPTURE_STUDIOAUDIOPLAYER_H

#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <mutex>
#include <string>
#include <thread>

namespace tools3000::capture {

class StudioAudioPlayer {
public:
    StudioAudioPlayer() = default;
    ~StudioAudioPlayer();

    StudioAudioPlayer(const StudioAudioPlayer&) = delete;
    StudioAudioPlayer& operator=(const StudioAudioPlayer&) = delete;

    /// 打开指定媒体文件并探测音频流；若含有效音轨则启动后台流式播放线程（初始为暂停态）
    bool open(const std::string& mediaPathUtf8);

    /// 停止播放线程并立即释放全部 FFmpeg 与 WASAPI 句柄（确保零文件占用）
    void close();

    /// 当前打开的母带是否包含有效音轨
    bool hasAudio() const noexcept { return m_hasAudio.load(std::memory_order_acquire); }

    /// 同步播放状态、源视频秒数与当前切片倍速；当 forceSeek=true 或音画漂移超过阈值时精准 Seek
    void syncPlayback(bool playing, double sourceSec, float speed, bool forceSeek = false);

    /// 设置静音状态（原子实时生效）
    void setMuted(bool muted) noexcept;
    bool isMuted() const noexcept { return m_muted.load(std::memory_order_acquire); }

    /// 设置预览音量 [0.0f .. 1.0f]（原子实时生效）
    void setVolume(float volume01) noexcept;
    float volume() const noexcept { return m_volume.load(std::memory_order_acquire); }

    /// 返回当前音频输出大致所处的源媒体秒数（用于漂移监测与单测断言）
    double playbackSourceSec() const noexcept { return m_audioClockSec.load(std::memory_order_acquire); }

private:
    void playbackLoop(std::stop_token stopToken, std::string mediaPathUtf8);

    std::atomic<bool> m_hasAudio{false};
    std::atomic<bool> m_muted{false};
    std::atomic<float> m_volume{0.90f};
    std::atomic<double> m_audioClockSec{0.0};

    std::mutex m_ctrlMutex;
    std::condition_variable m_ctrlCv;
    bool m_playing = false;
    bool m_seekPending = false;
    double m_seekTargetSec = 0.0;
    float m_targetSpeed = 1.0f;
    uint64_t m_seekGeneration = 0;

    std::jthread m_worker;
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_STUDIOAUDIOPLAYER_H
