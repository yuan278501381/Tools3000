#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureColorFormatter.h — 取色器多格式颜色空间纯数学格式化 (HEX/RGB/RGBA/HSL/HSV/CMYK/DEC)
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURECOLORFORMATTER_H
#define TOOLS3000_CAPTURE_CAPTURECOLORFORMATTER_H

#include "capture/core/CaptureState.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <format>
#include <string>

namespace tools3000::capture {

inline std::string formatCapturedColorText(ColorFormatType type, int r, int g, int b) {
    const float rf = r / 255.0f, gf = g / 255.0f, bf = b / 255.0f;
    const float maxVal = (std::max)({rf, gf, bf});
    const float minVal = (std::min)({rf, gf, bf});
    const float delta = maxVal - minVal;

    switch (type) {
        case ColorFormatType::HEX:
            return std::format("#{:02X}{:02X}{:02X}", r, g, b);
        case ColorFormatType::RGB:
            return std::format("rgb({}, {}, {})", r, g, b);
        case ColorFormatType::RGBA:
            return std::format("rgba({}, {}, {}, 1.0)", r, g, b);
        case ColorFormatType::HEX_0x:
            return std::format("0x{:02X}{:02X}{:02X}", r, g, b);
        case ColorFormatType::HSL: {
            const float lf = (maxVal + minVal) * 0.5f;
            float sf = 0.0f, hf = 0.0f;
            if (delta > 1e-5f) {
                sf = lf > 0.5f ? delta / (2.0f - maxVal - minVal) : delta / (maxVal + minVal);
                if (maxVal == rf) hf = (gf - bf) / delta + (gf < bf ? 6.0f : 0.0f);
                else if (maxVal == gf) hf = (bf - rf) / delta + 2.0f;
                else hf = (rf - gf) / delta + 4.0f;
                hf /= 6.0f;
            }
            return std::format("hsl({}, {}%, {}%)",
                               static_cast<int>(std::round(hf * 360.0f)) % 360,
                               static_cast<int>(std::round(sf * 100.0f)),
                               static_cast<int>(std::round(lf * 100.0f)));
        }
        case ColorFormatType::HSV: {
            const float vf = maxVal;
            const float sf = maxVal > 1e-5f ? delta / maxVal : 0.0f;
            float hf = 0.0f;
            if (delta > 1e-5f) {
                if (maxVal == rf) hf = (gf - bf) / delta + (gf < bf ? 6.0f : 0.0f);
                else if (maxVal == gf) hf = (bf - rf) / delta + 2.0f;
                else hf = (rf - gf) / delta + 4.0f;
                hf /= 6.0f;
            }
            return std::format("hsv({}, {}%, {}%)",
                               static_cast<int>(std::round(hf * 360.0f)) % 360,
                               static_cast<int>(std::round(sf * 100.0f)),
                               static_cast<int>(std::round(vf * 100.0f)));
        }
        case ColorFormatType::CMYK: {
            const float kf = 1.0f - maxVal;
            int c = 0, m = 0, y = 0;
            const int k = static_cast<int>(std::round(kf * 100.0f));
            if (kf < 1.0f - 1e-5f) {
                c = static_cast<int>(std::round((1.0f - rf - kf) / (1.0f - kf) * 100.0f));
                m = static_cast<int>(std::round((1.0f - gf - kf) / (1.0f - kf) * 100.0f));
                y = static_cast<int>(std::round((1.0f - bf - kf) / (1.0f - kf) * 100.0f));
            }
            return std::format("cmyk({}%, {}%, {}%, {}%)", c, m, y, k);
        }
        case ColorFormatType::DEC:
            return std::format("{}", static_cast<uint32_t>(((r & 0xFF) << 16) | ((g & 0xFF) << 8) | (b & 0xFF)));
        default:
            return std::format("#{:02X}{:02X}{:02X}", r, g, b);
    }
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTURECOLORFORMATTER_H
