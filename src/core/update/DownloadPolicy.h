#pragma once

#include <cstdint>

namespace tools3000::core::download {

inline constexpr uint64_t KiB = 1024;

// Count newly written bytes only. Two slow windows avoid switching on a single pause.
struct SpeedMonitor {
    int64_t windowStartMs = 0;
    uint64_t windowStartBytes = 0;
    unsigned slowWindows = 0;

    bool shouldSwitch(int64_t elapsedMs, uint64_t received, uint64_t remaining,
                      uint64_t alternateBytesPerSecond) noexcept {
        const auto interval = elapsedMs - windowStartMs;
        if (interval < 4000) return false;
        const auto rate = (received - windowStartBytes) * 1000 / interval;
        windowStartMs = elapsedMs;
        windowStartBytes = received;
        slowWindows = rate < 128 * KiB && alternateBytesPerSecond > rate * 2
            ? slowWindows + 1 : 0;
        return slowWindows >= 2 && remaining > 512 * KiB;
    }
};

inline bool canReusePartial(bool validPartial, bool hasOfficialHash, uint64_t expectedSize,
                            uint64_t alternateSize) noexcept {
    return validPartial && hasOfficialHash && expectedSize != 0 && expectedSize == alternateSize;
}

inline bool matchesResumeRange(uint64_t offset, uint64_t expectedSize, uint64_t start,
                               uint64_t end, uint64_t total) noexcept {
    return offset != 0 && offset == start && start <= end && end < total &&
           end == total - 1 && (!expectedSize || total == expectedSize);
}

} // namespace tools3000::core::download
