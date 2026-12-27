#include "capture/core/CaptureDisplayPalette.h"
#include <chrono>
#include <cwchar>

extern "C" void tools3000_map_ui_palette(const wchar_t* device, size_t length,
                                        float (*colors)[3], size_t count);

namespace tools3000::capture {
namespace {
using Palette = FloatingGlassBar::ThemePalette;

Palette convertUiPalette(HMONITOR monitor, Palette palette) noexcept {
    MONITORINFOEXW info{};
    info.cbSize = sizeof(info);
    if (!GetMonitorInfoW(monitor, &info)) return palette;
    // Only UI roles cross the shared GPUI/native boundary. Alpha, annotation
    // swatches and captured content are never submitted to the transform.
    D2D1_COLOR_F* fields[] = {
        &palette.accent, &palette.accentText, &palette.accentSoftBg, &palette.accentHoverBg,
        &palette.accentBorder, &palette.onAccent, &palette.primaryText, &palette.secondaryText,
        &palette.mutedText, &palette.iconDefault, &palette.iconHover,
        &palette.panelBg, &palette.panelHoverBg, &palette.toggleOnBg,
        &palette.toggleOffBg, &palette.chipText, &palette.dangerText, &palette.dangerSoftBg,
        &palette.panelBorder, &palette.panelHoverBorder, &palette.panelInnerHighlight,
        &palette.divider, &palette.hoverBg, &palette.pressBg, &palette.chipBg, &palette.chipHoverBg,
        &palette.chipBorder, &palette.chipHoverBorder, &palette.gripDotIdle, &palette.gripDotHover
    };
    float colors[std::size(fields)][3]{};
    for (size_t i = 0; i < std::size(fields); ++i) {
        colors[i][0] = fields[i]->r;
        colors[i][1] = fields[i]->g;
        colors[i][2] = fields[i]->b;
    }
    tools3000_map_ui_palette(info.szDevice, wcsnlen(info.szDevice, CCHDEVICENAME),
                             colors, std::size(fields));
    for (size_t i = 0; i < std::size(fields); ++i) {
        fields[i]->r = colors[i][0];
        fields[i]->g = colors[i][1];
        fields[i]->b = colors[i][2];
    }
    palette.panelOuterBorder = palette.panelBorder;
    palette.accentSubtle = palette.accentSoftBg;
    palette.textPrimary = palette.primaryText;
    palette.textSecondary = palette.secondaryText;
    palette.textMuted = palette.mutedText;
    return palette;
}
} // namespace

const FloatingGlassBar::ThemePalette* CaptureDisplayPalette::forRect(
        HWND hwnd, const D2D1_RECT_F& rect) noexcept {
    POINT origin{};
    if (!hwnd || !ClientToScreen(hwnd, &origin)) return nullptr;
    RECT screen{origin.x + static_cast<LONG>(rect.left), origin.y + static_cast<LONG>(rect.top),
                origin.x + static_cast<LONG>(rect.right), origin.y + static_cast<LONG>(rect.bottom)};
    const Key desired{MonitorFromRect(&screen, MONITOR_DEFAULTTONEAREST),
                      core::ConfigManager::instance().version(), FloatingGlassBar::isEffectiveDarkMode()};
    if (!desired.monitor) return nullptr;
    for (const auto& entry : cache)
        if (entry.key == desired) return &entry.colors;
    auto remember = [&](Key key, const Palette& colors) {
        auto& entry = cache[next++ % cache.size()];
        entry = {key, colors};
        return &entry.colors;
    };
    try {
        if (job.valid()) {
            if (job.wait_for(std::chrono::seconds(0)) != std::future_status::ready) return nullptr;
            auto result = job.get();
            if (pendingGeneration == generation) {
                auto* completed = remember(pending, result);
                if (pending == desired) return completed;
            }
        }
        pending = desired;
        pendingGeneration = generation;
        auto source = FloatingGlassBar::resolveThemePalette(desired.dark);
        std::promise<Palette> ready;
        auto result = ready.get_future();
        worker = std::async(std::launch::async, [source, desired, hwnd, ready = std::move(ready)]() mutable {
            // Publish before notifying. No wait for a posted UI message during shutdown.
            ready.set_value(convertUiPalette(desired.monitor, source));
            PostMessageW(hwnd, kCapturePaletteReady, 0, 0);
        });
        job = std::move(result);
    } catch (...) {
        return remember(desired, FloatingGlassBar::resolveThemePalette(desired.dark));
    }
    return nullptr;
}
} // namespace tools3000::capture
