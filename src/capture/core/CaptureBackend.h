#pragma once

#ifndef TOOLS3000_CAPTURE_CAPTUREBACKEND_H
#define TOOLS3000_CAPTURE_CAPTUREBACKEND_H

#include "capture/core/ScreenCapture.h"

#include <cstdint>
#include <memory>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::capture {

enum class CapturePixelFormat {
    Bgr24,
    Bgra32,
};

struct CaptureFrameView {
    std::uint8_t* data = nullptr;
    int stride = 0;
    int width = 0;
    int height = 0;
    CapturePixelFormat format = CapturePixelFormat::Bgr24;
};

struct CaptureBackendInfo {
    std::string id;
    std::string name;
    bool available = false;
    bool accelerated = false;
    std::string unavailableReason;
};

class ICaptureBackend {
public:
    virtual ~ICaptureBackend() = default;
    virtual const CaptureBackendInfo& info() const noexcept = 0;
    virtual bool initialize(const CaptureRegion& region, std::string& error) = 0;
    virtual bool capture(CaptureFrameView& frame, std::string& error) = 0;
    /// Reads the last valid frame cached in GPU/CPU staging without waiting for a new desktop update.
    virtual bool readLastValidFrame(CaptureFrameView& frame) noexcept {
        (void)frame;
        return false;
    }
    /// Releases a mapped frame view. Must be called after every successful capture.
    virtual void releaseFrame() noexcept = 0;
    virtual void shutdown() noexcept = 0;
};

#include <functional>

/// Ordered by preference. A backend advertised as available must be creatable.
std::vector<CaptureBackendInfo> captureBackendCapabilities();

/// Creates the best available backend. The factory is the only policy point,
/// allowing WGC/Desktop Duplication to be added without changing the encoder.
std::unique_ptr<ICaptureBackend> createCaptureBackend();

/// Creates a synthetic memory capture backend for headless testing or validation.
std::unique_ptr<ICaptureBackend> createMemoryCaptureBackend(CapturePixelFormat format = CapturePixelFormat::Bgr24);

/// Returns true when the backend ID denotes a synthetic in-memory test backend
/// (covers both built-in "memory-synthetic" and custom test mocks using "memory" / "memory-*").
inline bool isSyntheticMemoryBackendId(std::string_view id) noexcept {
    return id == "memory" || id.starts_with("memory-");
}

/// Test hook to inject mock or memory backends into capture pipelines (ScrollCapture, ScreenRecorder).
using CaptureBackendFactory = std::function<std::unique_ptr<ICaptureBackend>()>;
void setCaptureBackendFactoryForTesting(CaptureBackendFactory factory);

/// Returns true when the interactive input desktop is temporarily inaccessible
/// (e.g. during a UAC elevation prompt or Win+L lock screen transition).
bool isDesktopTemporarilyInaccessible() noexcept;

/// Per-monitor HDR display descriptor discovered via DXGI 1.6 and DisplayConfig.
struct HdrDisplayInfo {
    std::wstring deviceName;
    RECT desktopRect{};
    float sdrWhiteNits = 240.0f;
    bool isHdr = false;
};

/// Enumerates active displays currently running in an HDR color space (PQ / scRGB)
/// together with each display's Windows SDR white level in nits.
/// Returns an empty vector with near-zero overhead when no display is in HDR mode.
std::vector<HdrDisplayInfo> enumerateHdrDisplays();

/// Portable IEEE-754 binary16 (FP16) to single-precision float conversion (x64 & ARM64).
float halfFloatToFloat(std::uint16_t bits) noexcept;

/// Tone maps a row of linear scRGB FP16 pixels (R16G16B16A16_FLOAT) into sRGB BGRA8,
/// preserving pure SDR content (<= 1.0 after normalizing by sdrWhiteNits / 80.0) 1:1 linearly
/// without graying, and applying hue-preserving MaxRGB highlight roll-off strictly above 1.0.
void toneMapScRgbFp16RowToBgra8(
    const std::uint16_t* srcRgba16f,
    std::uint8_t* dstBgra8,
    int pixelCount,
    float sdrWhiteNits,
    bool hasHdrHighlights = true) noexcept;

/// Tone maps a row of HDR10 PQ ST.2084 pixels (R10G10B10A2_UNORM, BT.2020 primaries) into
/// sRGB BGRA8 using the display's real SDR white level with 1:1 SDR mapping and hue-preserving
/// highlight roll-off above SDR white.
void toneMapHdr10Pq10RowToBgra8(
    const std::uint32_t* srcR10g10b10a2,
    std::uint8_t* dstBgra8,
    int pixelCount,
    float sdrWhiteNits) noexcept;

/// Captures active HDR monitors via IDXGIOutput5::DuplicateOutput1 (R16G16B16A16_FLOAT / R10G10B10A2_UNORM),
/// tone maps each HDR monitor using its real SDR white level, and writes the result into
/// the corresponding sub-rectangles of a virtual-desktop BGRA8 buffer.
/// Non-HDR monitors remain untouched (0 overhead on SDR-only systems).
bool captureHdrDisplaysIntoVirtualBgra(
    std::uint8_t* dstBgra,
    int dstWidth,
    int dstHeight,
    int dstStride,
    int virtualOriginX,
    int virtualOriginY,
    std::uint32_t acquireTimeoutMs = 220u);

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTUREBACKEND_H
