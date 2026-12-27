#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureAudioBridge.h — 音频设备枚举跨子域依赖倒置桥接 (editor -> core <- recorder)
//
// 职责:
//   1. 为 CaptureDropdownMenu / CaptureOverlay 提供轻量音频设备摘要与无锁原子槽；
//   2. 由插件组合根 (PluginEntry / CaptureRecorderRegistrar) 注入 AudioCapture::devices() 实现，
//      彻底消除 editor -> recorder 直接头文件耦合。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREAUDIOBRIDGE_H
#define TOOLS3000_CAPTURE_CAPTUREAUDIOBRIDGE_H

#include <atomic>
#include <string>
#include <vector>

namespace tools3000::capture {

struct AudioDeviceSummary {
    std::string id;
    std::string name;
    bool systemAudio = false;
    bool defaultDevice = false;
};

class CaptureAudioBridge {
public:
    using EnumerateDevicesFn = std::vector<AudioDeviceSummary>(*)();

    static void registerEnumerateDevices(EnumerateDevicesFn fn) noexcept {
        enumerateSlot().store(fn, std::memory_order_release);
    }

    static void clear() noexcept {
        enumerateSlot().store(nullptr, std::memory_order_release);
    }

    [[nodiscard]] static bool isRegistered() noexcept {
        return enumerateSlot().load(std::memory_order_acquire) != nullptr;
    }

    [[nodiscard]] static std::vector<AudioDeviceSummary> enumerateDevices() {
        const EnumerateDevicesFn fn = enumerateSlot().load(std::memory_order_acquire);
        if (!fn) {
            return {};
        }
        return fn();
    }

private:
    static std::atomic<EnumerateDevicesFn>& enumerateSlot() noexcept {
        static std::atomic<EnumerateDevicesFn> s_fn{nullptr};
        return s_fn;
    }
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTUREAUDIOBRIDGE_H
