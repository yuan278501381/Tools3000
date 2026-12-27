#pragma once

#include "capture/core/FloatingGlassBar.h"
#include <array>
#include <future>

namespace tools3000::capture {

inline constexpr UINT kCapturePaletteReady = WM_APP + 77;

// Per-renderer cache. A single in-flight job owns only its input values, no
// device resources, frame buffers or references to an overlay.
class CaptureDisplayPalette {
    using Palette = FloatingGlassBar::ThemePalette;
    struct Key {
        HMONITOR monitor{};
        uint64_t revision{};
        bool dark{};
        bool operator==(const Key&) const noexcept = default;
    };
    struct Entry { Key key{}; Palette colors{}; };
    std::array<Entry, 4> cache{};
    size_t next = 0;
    Key pending{};
    std::future<void> worker;
    std::future<Palette> job;
    uint64_t generation{};
    uint64_t pendingGeneration{};

public:
    void invalidate() noexcept { ++generation; cache = {}; }
    const Palette* forRect(HWND hwnd, const D2D1_RECT_F& rect) noexcept;
};

class CapturePaletteScope {
    const FloatingGlassBar::ThemePalette* previous;
public:
    explicit CapturePaletteScope(const FloatingGlassBar::ThemePalette* palette) noexcept
        : previous(FloatingGlassBar::exchangeDisplayPalette(palette)) {}
    ~CapturePaletteScope() { FloatingGlassBar::exchangeDisplayPalette(previous); }
    CapturePaletteScope(const CapturePaletteScope&) = delete;
    CapturePaletteScope& operator=(const CapturePaletteScope&) = delete;
};

} // namespace tools3000::capture
