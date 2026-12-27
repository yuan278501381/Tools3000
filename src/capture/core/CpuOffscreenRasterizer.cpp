// ─────────────────────────────────────────────────────────────────────────────
// CpuOffscreenRasterizer.cpp — 纯 CPU DirectWrite 与解析 SDF 抗锯齿离屏合成引擎实现
//
// 严苛红线:
//   本编译单元严禁包含 <d2d1.h> / <d3d11.h> / <dxgi.h>，确保在任意线程套间 (STA/MTA)、
//   无头 Windows Server、RDP 会话与软件渲染环境下 100% 零 DXGI/D3D11 设备初始化。
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CpuOffscreenRasterizer.h"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <limits>

namespace tools3000::capture::cpu_raster {

namespace {

using Microsoft::WRL::ComPtr;

constexpr float kPi = 3.14159265358979323846f;
constexpr float kHalfPi = 1.57079632679489661923f;
constexpr int kMaxGlyphTextureDim = 16384;

struct ThreadLocalCpuRasterState {
    ComPtr<IDWriteFactory> dwFactory;
    std::vector<uint8_t> alphaScratch;
    std::vector<float> distFieldScratch;

    void reset() noexcept {
        dwFactory.Reset();
        alphaScratch.clear();
        alphaScratch.shrink_to_fit();
        distFieldScratch.clear();
        distFieldScratch.shrink_to_fit();
    }

    ~ThreadLocalCpuRasterState() {
        reset();
    }
};

thread_local ThreadLocalCpuRasterState t_cpuRasterState;

struct PackedColor8 {
    uint32_t b = 255u;
    uint32_t g = 255u;
    uint32_t r = 255u;
    uint32_t a = 255u;
};

inline PackedColor8 packColor8(const CpuColor& c) noexcept {
    auto toByte = [](float v) noexcept -> uint32_t {
        return static_cast<uint32_t>(std::lround(std::clamp(v, 0.0f, 1.0f) * 255.0f));
    };
    return {toByte(c.b), toByte(c.g), toByte(c.r), toByte(c.a)};
}

inline void blendPremulPixel(uint8_t* dstBgra, const PackedColor8& col, uint32_t coverage255) noexcept {
    if (coverage255 == 0u || col.a == 0u) return;
    const uint32_t effA = (col.a * coverage255 + 127u) / 255u;
    if (effA == 0u) return;

    const uint32_t sb = (col.b * effA + 127u) / 255u;
    const uint32_t sg = (col.g * effA + 127u) / 255u;
    const uint32_t sr = (col.r * effA + 127u) / 255u;
    if (effA >= 255u) {
        dstBgra[0] = static_cast<uint8_t>(sb);
        dstBgra[1] = static_cast<uint8_t>(sg);
        dstBgra[2] = static_cast<uint8_t>(sr);
        dstBgra[3] = 255u;
        return;
    }

    const uint32_t invA = 255u - effA;
    dstBgra[0] = static_cast<uint8_t>((std::min<uint32_t>)(255u, sb + (dstBgra[0] * invA + 127u) / 255u));
    dstBgra[1] = static_cast<uint8_t>((std::min<uint32_t>)(255u, sg + (dstBgra[1] * invA + 127u) / 255u));
    dstBgra[2] = static_cast<uint8_t>((std::min<uint32_t>)(255u, sr + (dstBgra[2] * invA + 127u) / 255u));
    dstBgra[3] = static_cast<uint8_t>((std::min<uint32_t>)(255u, effA + (dstBgra[3] * invA + 127u) / 255u));
}

inline uint32_t coverageFromSdf(float sdf) noexcept {
    const float cov = std::clamp(0.5f - sdf, 0.0f, 1.0f);
    return static_cast<uint32_t>(std::lround(cov * 255.0f));
}

inline float evalRoundRectSdf(
    float px,
    float py,
    float cx,
    float cy,
    float halfW,
    float halfH,
    float radius) noexcept {
    const float qx = std::abs(px - cx) - (halfW - radius);
    const float qy = std::abs(py - cy) - (halfH - radius);
    const float ox = (std::max)(qx, 0.0f);
    const float oy = (std::max)(qy, 0.0f);
    const float outsideDist = std::hypot(ox, oy);
    const float insideDist = (std::min)((std::max)(qx, qy), 0.0f);
    return outsideDist + insideDist - radius;
}

inline float evalEllipseSdf(float px, float py, float cx, float cy, float rx, float ry) noexcept {
    const float dx = px - cx;
    const float dy = py - cy;
    const float invRx = 1.0f / rx;
    const float invRy = 1.0f / ry;
    const float nx = dx * invRx;
    const float ny = dy * invRy;
    const float k0 = std::hypot(nx, ny);
    if (k0 < 1e-6f) {
        return -(std::min)(rx, ry);
    }
    const float k1 = std::hypot(nx * invRx, ny * invRy);
    if (k1 < 1e-6f) {
        return 0.0f;
    }
    return k0 * (k0 - 1.0f) / k1;
}

inline float pointToSegmentDistSq(float px, float py, float ax, float ay, float bx, float by) noexcept {
    const float abx = bx - ax;
    const float aby = by - ay;
    const float lenSq = abx * abx + aby * aby;
    if (lenSq <= 1e-8f) {
        const float dx = px - ax;
        const float dy = py - ay;
        return dx * dx + dy * dy;
    }
    const float t = std::clamp(((px - ax) * abx + (py - ay) * aby) / lenSq, 0.0f, 1.0f);
    const float projX = ax + abx * t;
    const float projY = ay + aby * t;
    const float dx = px - projX;
    const float dy = py - projY;
    return dx * dx + dy * dy;
}

/// 纯 CPU DirectWrite 同步字形渲染器（栈上轻量对象，100% 同步在 IDWriteTextLayout::Draw 内完成）
class CpuDirectWriteTextRenderer final : public IDWriteTextRenderer {
public:
    CpuDirectWriteTextRenderer(
        IDWriteFactory* dwFactory,
        cv::Mat& target,
        bool alphaMaskOnly,
        const PackedColor8& color,
        const DWRITE_MATRIX* transform,
        std::vector<uint8_t>& alphaScratch) noexcept
        : m_dwFactory(dwFactory)
        , m_target(target)
        , m_alphaMaskOnly(alphaMaskOnly)
        , m_color(color)
        , m_hasTransform(transform != nullptr)
        , m_alphaScratch(alphaScratch) {
        if (transform) {
            m_transform = *transform;
        } else {
            m_transform = {1.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f};
        }
    }

    bool renderedAnyGlyph() const noexcept { return m_renderedAny; }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppvObject) override {
        if (!ppvObject) return E_POINTER;
        if (riid == __uuidof(IUnknown) ||
            riid == __uuidof(IDWritePixelSnapping) ||
            riid == __uuidof(IDWriteTextRenderer)) {
            *ppvObject = static_cast<IDWriteTextRenderer*>(this);
            AddRef();
            return S_OK;
        }
        *ppvObject = nullptr;
        return E_NOINTERFACE;
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return ++m_refCount;
    }

    ULONG STDMETHODCALLTYPE Release() override {
        return (m_refCount > 1u) ? --m_refCount : 1u;
    }

    HRESULT STDMETHODCALLTYPE IsPixelSnappingDisabled(void*, BOOL* isDisabled) override {
        if (!isDisabled) return E_POINTER;
        // 旋转变换下禁用像素对齐可显著消除斜排文字阶梯抖动；正向水平排版开启像素对齐保持最高锐度
        const bool isRotated = m_hasTransform &&
            (std::abs(m_transform.m12) > 1e-4f || std::abs(m_transform.m21) > 1e-4f);
        *isDisabled = isRotated ? TRUE : FALSE;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetCurrentTransform(void*, DWRITE_MATRIX* transform) override {
        if (!transform) return E_POINTER;
        *transform = m_transform;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetPixelsPerDip(void*, FLOAT* pixelsPerDip) override {
        if (!pixelsPerDip) return E_POINTER;
        *pixelsPerDip = 1.0f;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DrawGlyphRun(
        void*,
        FLOAT baselineOriginX,
        FLOAT baselineOriginY,
        DWRITE_MEASURING_MODE measuringMode,
        DWRITE_GLYPH_RUN const* glyphRun,
        DWRITE_GLYPH_RUN_DESCRIPTION const*,
        IUnknown*) override {
        if (!m_dwFactory || !glyphRun || glyphRun->glyphCount == 0 || !glyphRun->fontFace) {
            return S_OK;
        }
        if (m_target.empty()) {
            return S_OK;
        }

        const DWRITE_MATRIX* xformPtr = m_hasTransform ? &m_transform : nullptr;
        ComPtr<IDWriteGlyphRunAnalysis> analysis;
        HRESULT hr = m_dwFactory->CreateGlyphRunAnalysis(
            glyphRun,
            1.0f,
            xformPtr,
            DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            measuringMode,
            baselineOriginX,
            baselineOriginY,
            analysis.GetAddressOf());
        if (FAILED(hr) || !analysis) {
            hr = m_dwFactory->CreateGlyphRunAnalysis(
                glyphRun,
                1.0f,
                xformPtr,
                DWRITE_RENDERING_MODE_NATURAL,
                measuringMode,
                baselineOriginX,
                baselineOriginY,
                analysis.GetAddressOf());
        }
        if (FAILED(hr) || !analysis) {
            hr = m_dwFactory->CreateGlyphRunAnalysis(
                glyphRun,
                1.0f,
                xformPtr,
                DWRITE_RENDERING_MODE_ALIASED,
                measuringMode,
                baselineOriginX,
                baselineOriginY,
                analysis.GetAddressOf());
        }
        if (FAILED(hr) || !analysis) {
            return S_OK;
        }

        RECT bounds{};
        DWRITE_TEXTURE_TYPE texType = DWRITE_TEXTURE_CLEARTYPE_3x1;
        hr = analysis->GetAlphaTextureBounds(texType, &bounds);
        if (FAILED(hr) || bounds.right <= bounds.left || bounds.bottom <= bounds.top) {
            texType = DWRITE_TEXTURE_ALIASED_1x1;
            hr = analysis->GetAlphaTextureBounds(texType, &bounds);
            if (FAILED(hr) || bounds.right <= bounds.left || bounds.bottom <= bounds.top) {
                return S_OK;
            }
        }

        const int texW = static_cast<int>(bounds.right - bounds.left);
        const int texH = static_cast<int>(bounds.bottom - bounds.top);
        if (texW <= 0 || texH <= 0 || texW > kMaxGlyphTextureDim || texH > kMaxGlyphTextureDim) {
            return S_OK;
        }

        const int x0 = (std::max)(0, static_cast<int>(bounds.left));
        const int y0 = (std::max)(0, static_cast<int>(bounds.top));
        const int x1 = (std::min)(m_target.cols, static_cast<int>(bounds.right));
        const int y1 = (std::min)(m_target.rows, static_cast<int>(bounds.bottom));
        if (x1 <= x0 || y1 <= y0) {
            return S_OK;
        }

        const size_t bytesPerPx = (texType == DWRITE_TEXTURE_CLEARTYPE_3x1) ? 3u : 1u;
        const size_t bufSize = static_cast<size_t>(texW) * static_cast<size_t>(texH) * bytesPerPx;
        if (bufSize > static_cast<size_t>((std::numeric_limits<UINT32>::max)())) {
            return S_OK;
        }
        if (m_alphaScratch.size() < bufSize) {
            m_alphaScratch.resize(bufSize);
        }

        hr = analysis->CreateAlphaTexture(texType, &bounds, m_alphaScratch.data(), static_cast<UINT32>(bufSize));
        if (FAILED(hr)) {
            return S_OK;
        }

        m_renderedAny = true;
        const int leftOff = static_cast<int>(bounds.left);
        const int topOff = static_cast<int>(bounds.top);

        if (m_alphaMaskOnly) {
            for (int y = y0; y < y1; ++y) {
                const uint8_t* srcRow = m_alphaScratch.data() +
                    static_cast<size_t>(y - topOff) * static_cast<size_t>(texW) * bytesPerPx;
                uint8_t* dstRow = m_target.ptr<uint8_t>(y);
                for (int x = x0; x < x1; ++x) {
                    const int sx = x - leftOff;
                    const uint32_t cov = (bytesPerPx == 3u)
                        ? ((static_cast<uint32_t>(srcRow[sx * 3 + 0]) +
                            static_cast<uint32_t>(srcRow[sx * 3 + 1]) +
                            static_cast<uint32_t>(srcRow[sx * 3 + 2]) + 1u) / 3u)
                        : static_cast<uint32_t>(srcRow[sx]);
                    if (cov == 0u) continue;
                    const uint32_t prev = dstRow[x];
                    const uint32_t blended = cov + ((prev * (255u - cov) + 127u) / 255u);
                    dstRow[x] = static_cast<uint8_t>((std::min<uint32_t>)(255u, blended));
                }
            }
        } else {
            for (int y = y0; y < y1; ++y) {
                const uint8_t* srcRow = m_alphaScratch.data() +
                    static_cast<size_t>(y - topOff) * static_cast<size_t>(texW) * bytesPerPx;
                uint8_t* dstRow = m_target.ptr<uint8_t>(y);
                for (int x = x0; x < x1; ++x) {
                    const int sx = x - leftOff;
                    const uint32_t cov = (bytesPerPx == 3u)
                        ? ((static_cast<uint32_t>(srcRow[sx * 3 + 0]) +
                            static_cast<uint32_t>(srcRow[sx * 3 + 1]) +
                            static_cast<uint32_t>(srcRow[sx * 3 + 2]) + 1u) / 3u)
                        : static_cast<uint32_t>(srcRow[sx]);
                    if (cov == 0u) continue;
                    blendPremulPixel(dstRow + x * 4, m_color, cov);
                }
            }
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DrawUnderline(
        void*,
        FLOAT baselineOriginX,
        FLOAT baselineOriginY,
        DWRITE_UNDERLINE const* underline,
        IUnknown*) override {
        if (!underline || m_hasTransform || m_alphaMaskOnly || m_target.empty()) {
            return S_OK;
        }
        const float x0 = baselineOriginX;
        const float y0 = baselineOriginY + underline->offset;
        const float x1 = x0 + underline->width;
        const float y1 = y0 + (std::max)(1.0f, underline->thickness);
        const CpuColor c{
            static_cast<float>(m_color.r) / 255.0f,
            static_cast<float>(m_color.g) / 255.0f,
            static_cast<float>(m_color.b) / 255.0f,
            static_cast<float>(m_color.a) / 255.0f
        };
        fillRoundedRectPremul(m_target, x0, y0, x1, y1, 0.0f, c);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DrawStrikethrough(
        void*,
        FLOAT baselineOriginX,
        FLOAT baselineOriginY,
        DWRITE_STRIKETHROUGH const* strikethrough,
        IUnknown*) override {
        if (!strikethrough || m_hasTransform || m_alphaMaskOnly || m_target.empty()) {
            return S_OK;
        }
        const float x0 = baselineOriginX;
        const float y0 = baselineOriginY + strikethrough->offset;
        const float x1 = x0 + strikethrough->width;
        const float y1 = y0 + (std::max)(1.0f, strikethrough->thickness);
        const CpuColor c{
            static_cast<float>(m_color.r) / 255.0f,
            static_cast<float>(m_color.g) / 255.0f,
            static_cast<float>(m_color.b) / 255.0f,
            static_cast<float>(m_color.a) / 255.0f
        };
        fillRoundedRectPremul(m_target, x0, y0, x1, y1, 0.0f, c);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DrawInlineObject(
        void*,
        FLOAT,
        FLOAT,
        IDWriteInlineObject*,
        BOOL,
        BOOL,
        IUnknown*) override {
        return S_OK;
    }

private:
    IDWriteFactory* m_dwFactory = nullptr;
    cv::Mat& m_target;
    bool m_alphaMaskOnly = false;
    PackedColor8 m_color{};
    bool m_hasTransform = false;
    DWRITE_MATRIX m_transform{};
    std::vector<uint8_t>& m_alphaScratch;
    ULONG m_refCount = 1u;
    bool m_renderedAny = false;
};

} // namespace

IDWriteFactory* threadLocalDWriteFactory() noexcept {
    auto& state = t_cpuRasterState;
    if (!state.dwFactory) {
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_ISOLATED,
                __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(state.dwFactory.GetAddressOf())))) {
            DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED,
                __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(state.dwFactory.GetAddressOf()));
        }
    }
    return state.dwFactory.Get();
}

void releaseThreadLocalCpuRasterizerResources() noexcept {
    t_cpuRasterState.reset();
}

void fillRoundedRectPremul(
    cv::Mat& dstBgra,
    float x0,
    float y0,
    float x1,
    float y1,
    float radius,
    const CpuColor& color) noexcept {
    if (dstBgra.empty() || dstBgra.type() != CV_8UC4 || x1 <= x0 || y1 <= y0 || color.a <= 0.001f) {
        return;
    }
    const float halfW = (x1 - x0) * 0.5f;
    const float halfH = (y1 - y0) * 0.5f;
    const float cx = (x0 + x1) * 0.5f;
    const float cy = (y0 + y1) * 0.5f;
    const float safeR = std::clamp(radius, 0.0f, (std::min)(halfW, halfH));
    const PackedColor8 col = packColor8(color);

    const int ix0 = std::clamp(static_cast<int>(std::floor(x0)) - 1, 0, dstBgra.cols);
    const int iy0 = std::clamp(static_cast<int>(std::floor(y0)) - 1, 0, dstBgra.rows);
    const int ix1 = std::clamp(static_cast<int>(std::ceil(x1)) + 1, 0, dstBgra.cols);
    const int iy1 = std::clamp(static_cast<int>(std::ceil(y1)) + 1, 0, dstBgra.rows);
    if (ix1 <= ix0 || iy1 <= iy0) return;

    const float coreY0 = y0 + safeR + 1.0f;
    const float coreY1 = y1 - safeR - 1.0f;
    const float coreX0 = x0 + 1.5f;
    const float coreX1 = x1 - 1.5f;

    for (int y = iy0; y < iy1; ++y) {
        const float py = static_cast<float>(y) + 0.5f;
        const bool inCoreY = (py >= coreY0 && py <= coreY1);
        uint8_t* row = dstBgra.ptr<uint8_t>(y);
        for (int x = ix0; x < ix1; ++x) {
            const float px = static_cast<float>(x) + 0.5f;
            if (inCoreY && px >= coreX0 && px <= coreX1) {
                blendPremulPixel(row + x * 4, col, 255u);
                continue;
            }
            const float sdf = evalRoundRectSdf(px, py, cx, cy, halfW, halfH, safeR);
            const uint32_t cov = coverageFromSdf(sdf);
            if (cov > 0u) {
                blendPremulPixel(row + x * 4, col, cov);
            }
        }
    }
}

void strokeRoundedRectPremul(
    cv::Mat& dstBgra,
    float x0,
    float y0,
    float x1,
    float y1,
    float radius,
    float strokeWidth,
    const CpuColor& color) noexcept {
    if (dstBgra.empty() || dstBgra.type() != CV_8UC4 ||
        x1 <= x0 || y1 <= y0 || strokeWidth <= 0.05f || color.a <= 0.001f) {
        return;
    }
    const float halfW = (x1 - x0) * 0.5f;
    const float halfH = (y1 - y0) * 0.5f;
    const float cx = (x0 + x1) * 0.5f;
    const float cy = (y0 + y1) * 0.5f;
    const float safeR = std::clamp(radius, 0.0f, (std::min)(halfW, halfH));
    const float halfStroke = strokeWidth * 0.5f;
    const float pad = halfStroke + 1.5f;
    const PackedColor8 col = packColor8(color);

    const int ix0 = std::clamp(static_cast<int>(std::floor(x0 - pad)), 0, dstBgra.cols);
    const int iy0 = std::clamp(static_cast<int>(std::floor(y0 - pad)), 0, dstBgra.rows);
    const int ix1 = std::clamp(static_cast<int>(std::ceil(x1 + pad)), 0, dstBgra.cols);
    const int iy1 = std::clamp(static_cast<int>(std::ceil(y1 + pad)), 0, dstBgra.rows);
    if (ix1 <= ix0 || iy1 <= iy0) return;

    const float skipY0 = y0 + (std::max)(safeR, halfStroke) + 2.0f;
    const float skipY1 = y1 - (std::max)(safeR, halfStroke) - 2.0f;
    const int skipX0 = static_cast<int>(std::ceil(x0 + halfStroke + 2.0f));
    const int skipX1 = static_cast<int>(std::floor(x1 - halfStroke - 2.0f));

    for (int y = iy0; y < iy1; ++y) {
        const float py = static_cast<float>(y) + 0.5f;
        const bool canSkipMiddle = (py > skipY0 && py < skipY1 && skipX1 > skipX0);
        uint8_t* row = dstBgra.ptr<uint8_t>(y);
        for (int x = ix0; x < ix1; ++x) {
            if (canSkipMiddle && x >= skipX0 && x < skipX1) {
                x = skipX1 - 1;
                continue;
            }
            const float px = static_cast<float>(x) + 0.5f;
            const float sdf = evalRoundRectSdf(px, py, cx, cy, halfW, halfH, safeR);
            const float bandSdf = std::abs(sdf) - halfStroke;
            const uint32_t cov = coverageFromSdf(bandSdf);
            if (cov > 0u) {
                blendPremulPixel(row + x * 4, col, cov);
            }
        }
    }
}

void strokeDashedRoundedRectPremul(
    cv::Mat& dstBgra,
    float x0,
    float y0,
    float x1,
    float y1,
    float radius,
    float strokeWidth,
    float dashLenPx,
    float gapLenPx,
    const CpuColor& color) noexcept {
    if (dstBgra.empty() || dstBgra.type() != CV_8UC4 ||
        x1 <= x0 || y1 <= y0 || strokeWidth <= 0.05f || color.a <= 0.001f) {
        return;
    }
    const float hw = (x1 - x0) * 0.5f;
    const float hh = (y1 - y0) * 0.5f;
    const float r = std::clamp(radius, 0.0f, (std::min)(hw, hh));
    const float topW = (std::max)(0.0f, (hw - r) * 2.0f);
    const float sideH = (std::max)(0.0f, (hh - r) * 2.0f);
    const float arcL = kHalfPi * r;
    const float totalP = (topW + sideH) * 2.0f + arcL * 4.0f;
    if (totalP < 2.0f) return;

    auto samplePerim = [&](float dist) -> cv::Point2f {
        float d = std::fmod(dist, totalP);
        if (d < 0.0f) d += totalP;
        if (d <= topW) return {x0 + r + d, y0};
        d -= topW;
        if (d <= arcL) {
            const float a = -kHalfPi + (d / (std::max)(0.01f, arcL)) * kHalfPi;
            return {x1 - r + std::cos(a) * r, y0 + r + std::sin(a) * r};
        }
        d -= arcL;
        if (d <= sideH) return {x1, y0 + r + d};
        d -= sideH;
        if (d <= arcL) {
            const float a = (d / (std::max)(0.01f, arcL)) * kHalfPi;
            return {x1 - r + std::cos(a) * r, y1 - r + std::sin(a) * r};
        }
        d -= arcL;
        if (d <= topW) return {x1 - r - d, y1};
        d -= topW;
        if (d <= arcL) {
            const float a = kHalfPi + (d / (std::max)(0.01f, arcL)) * kHalfPi;
            return {x0 + r + std::cos(a) * r, y1 - r + std::sin(a) * r};
        }
        d -= arcL;
        if (d <= sideH) return {x0, y1 - r - d};
        d -= sideH;
        const float a = kPi + (d / (std::max)(0.01f, arcL)) * kHalfPi;
        return {x0 + r + std::cos(a) * r, y0 + r + std::sin(a) * r};
    };

    const float safeDash = (std::max)(2.0f, dashLenPx);
    const float safeGap = (std::max)(2.0f, gapLenPx);
    const float period = safeDash + safeGap;
    std::vector<cv::Point2f> segPts;
    segPts.reserve(12);

    for (float start = 0.0f; start < totalP; start += period) {
        const float end = (std::min)(totalP, start + safeDash);
        const float span = end - start;
        if (span < 0.5f) continue;
        const int steps = (std::max)(2, static_cast<int>(std::ceil(span / 2.5f)));
        segPts.clear();
        for (int i = 0; i <= steps; ++i) {
            const float d = start + span * (static_cast<float>(i) / static_cast<float>(steps));
            segPts.push_back(samplePerim(d));
        }
        strokeRoundPolylinePremul(dstBgra, segPts, strokeWidth, color);
    }
}

void fillEllipsePremul(
    cv::Mat& dstBgra,
    float cx,
    float cy,
    float rx,
    float ry,
    const CpuColor& color) noexcept {
    if (dstBgra.empty() || dstBgra.type() != CV_8UC4 ||
        rx <= 0.1f || ry <= 0.1f || color.a <= 0.001f) {
        return;
    }
    const PackedColor8 col = packColor8(color);
    const int ix0 = std::clamp(static_cast<int>(std::floor(cx - rx - 1.5f)), 0, dstBgra.cols);
    const int iy0 = std::clamp(static_cast<int>(std::floor(cy - ry - 1.5f)), 0, dstBgra.rows);
    const int ix1 = std::clamp(static_cast<int>(std::ceil(cx + rx + 1.5f)), 0, dstBgra.cols);
    const int iy1 = std::clamp(static_cast<int>(std::ceil(cy + ry + 1.5f)), 0, dstBgra.rows);
    if (ix1 <= ix0 || iy1 <= iy0) return;

    for (int y = iy0; y < iy1; ++y) {
        const float py = static_cast<float>(y) + 0.5f;
        uint8_t* row = dstBgra.ptr<uint8_t>(y);
        for (int x = ix0; x < ix1; ++x) {
            const float px = static_cast<float>(x) + 0.5f;
            const float sdf = evalEllipseSdf(px, py, cx, cy, rx, ry);
            const uint32_t cov = coverageFromSdf(sdf);
            if (cov > 0u) {
                blendPremulPixel(row + x * 4, col, cov);
            }
        }
    }
}

void strokeEllipsePremul(
    cv::Mat& dstBgra,
    float cx,
    float cy,
    float rx,
    float ry,
    float strokeWidth,
    const CpuColor& color) noexcept {
    if (dstBgra.empty() || dstBgra.type() != CV_8UC4 ||
        rx <= 0.1f || ry <= 0.1f || strokeWidth <= 0.05f || color.a <= 0.001f) {
        return;
    }
    const float halfStroke = strokeWidth * 0.5f;
    const float pad = halfStroke + 1.5f;
    const PackedColor8 col = packColor8(color);

    const int ix0 = std::clamp(static_cast<int>(std::floor(cx - rx - pad)), 0, dstBgra.cols);
    const int iy0 = std::clamp(static_cast<int>(std::floor(cy - ry - pad)), 0, dstBgra.rows);
    const int ix1 = std::clamp(static_cast<int>(std::ceil(cx + rx + pad)), 0, dstBgra.cols);
    const int iy1 = std::clamp(static_cast<int>(std::ceil(cy + ry + pad)), 0, dstBgra.rows);
    if (ix1 <= ix0 || iy1 <= iy0) return;

    for (int y = iy0; y < iy1; ++y) {
        const float py = static_cast<float>(y) + 0.5f;
        uint8_t* row = dstBgra.ptr<uint8_t>(y);
        for (int x = ix0; x < ix1; ++x) {
            const float px = static_cast<float>(x) + 0.5f;
            const float sdf = evalEllipseSdf(px, py, cx, cy, rx, ry);
            const float bandSdf = std::abs(sdf) - halfStroke;
            const uint32_t cov = coverageFromSdf(bandSdf);
            if (cov > 0u) {
                blendPremulPixel(row + x * 4, col, cov);
            }
        }
    }
}

void fillTrianglePremul(
    cv::Mat& dstBgra,
    float x0,
    float y0,
    float x1,
    float y1,
    float x2,
    float y2,
    const CpuColor& color) noexcept {
    if (dstBgra.empty() || dstBgra.type() != CV_8UC4 || color.a <= 0.001f) {
        return;
    }
    const float area2 = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
    if (std::abs(area2) < 1e-4f) return;

    // 统一为正向绕序，确保三条边内部有向距离符号一致
    if (area2 < 0.0f) {
        std::swap(x1, x2);
        std::swap(y1, y2);
    }

    const float minX = (std::min)({x0, x1, x2});
    const float maxX = (std::max)({x0, x1, x2});
    const float minY = (std::min)({y0, y1, y2});
    const float maxY = (std::max)({y0, y1, y2});

    const int ix0 = std::clamp(static_cast<int>(std::floor(minX)) - 1, 0, dstBgra.cols);
    const int iy0 = std::clamp(static_cast<int>(std::floor(minY)) - 1, 0, dstBgra.rows);
    const int ix1 = std::clamp(static_cast<int>(std::ceil(maxX)) + 1, 0, dstBgra.cols);
    const int iy1 = std::clamp(static_cast<int>(std::ceil(maxY)) + 1, 0, dstBgra.rows);
    if (ix1 <= ix0 || iy1 <= iy0) return;

    const PackedColor8 col = packColor8(color);
    const float ex0 = x1 - x0, ey0 = y1 - y0;
    const float ex1 = x2 - x1, ey1 = y2 - y1;
    const float ex2 = x0 - x2, ey2 = y0 - y2;

    for (int y = iy0; y < iy1; ++y) {
        const float py = static_cast<float>(y) + 0.5f;
        uint8_t* row = dstBgra.ptr<uint8_t>(y);
        for (int x = ix0; x < ix1; ++x) {
            const float px = static_cast<float>(x) + 0.5f;
            const float c0 = ex0 * (py - y0) - ey0 * (px - x0);
            const float c1 = ex1 * (py - y1) - ey1 * (px - x1);
            const float c2 = ex2 * (py - y2) - ey2 * (px - x2);
            const bool inside = (c0 >= 0.0f && c1 >= 0.0f && c2 >= 0.0f);
            const float d0 = pointToSegmentDistSq(px, py, x0, y0, x1, y1);
            const float d1 = pointToSegmentDistSq(px, py, x1, y1, x2, y2);
            const float d2 = pointToSegmentDistSq(px, py, x2, y2, x0, y0);
            const float dist = std::sqrt((std::min)({d0, d1, d2}));
            const float sdf = inside ? -dist : dist;
            const uint32_t cov = coverageFromSdf(sdf);
            if (cov > 0u) {
                blendPremulPixel(row + x * 4, col, cov);
            }
        }
    }
}

void strokeRoundPolylinePremul(
    cv::Mat& dstBgra,
    const std::vector<cv::Point2f>& points,
    float strokeWidth,
    const CpuColor& color) noexcept {
    if (dstBgra.empty() || dstBgra.type() != CV_8UC4 ||
        points.size() < 2u || strokeWidth <= 0.05f || color.a <= 0.001f) {
        return;
    }

    const float halfStroke = strokeWidth * 0.5f;
    const float pad = halfStroke + 1.5f;

    float minX = points[0].x;
    float maxX = points[0].x;
    float minY = points[0].y;
    float maxY = points[0].y;
    for (const auto& pt : points) {
        minX = (std::min)(minX, pt.x);
        maxX = (std::max)(maxX, pt.x);
        minY = (std::min)(minY, pt.y);
        maxY = (std::max)(maxY, pt.y);
    }

    const int roiX0 = std::clamp(static_cast<int>(std::floor(minX - pad)), 0, dstBgra.cols);
    const int roiY0 = std::clamp(static_cast<int>(std::floor(minY - pad)), 0, dstBgra.rows);
    const int roiX1 = std::clamp(static_cast<int>(std::ceil(maxX + pad)), 0, dstBgra.cols);
    const int roiY1 = std::clamp(static_cast<int>(std::ceil(maxY + pad)), 0, dstBgra.rows);
    const int roiW = roiX1 - roiX0;
    const int roiH = roiY1 - roiY0;
    if (roiW <= 0 || roiH <= 0) return;

    const float maxCutoff = halfStroke + 1.25f;
    const float maxCutoffSq = maxCutoff * maxCutoff;

    auto& distSq = t_cpuRasterState.distFieldScratch;
    const size_t cellCount = static_cast<size_t>(roiW) * static_cast<size_t>(roiH);
    distSq.assign(cellCount, maxCutoffSq + 1.0f);

    // 对每条线段仅扫描其紧致局部包围盒，求全局最小平方距离场（天然圆头笔帽 + 圆角拐点 + 半透明叠尾零黑斑）
    for (size_t i = 0; i + 1 < points.size(); ++i) {
        const float ax = points[i].x;
        const float ay = points[i].y;
        const float bx = points[i + 1].x;
        const float by = points[i + 1].y;
        const int sx0 = std::clamp(static_cast<int>(std::floor((std::min)(ax, bx) - pad)), roiX0, roiX1);
        const int sy0 = std::clamp(static_cast<int>(std::floor((std::min)(ay, by) - pad)), roiY0, roiY1);
        const int sx1 = std::clamp(static_cast<int>(std::ceil((std::max)(ax, bx) + pad)), roiX0, roiX1);
        const int sy1 = std::clamp(static_cast<int>(std::ceil((std::max)(ay, by) + pad)), roiY0, roiY1);

        const float abx = bx - ax;
        const float aby = by - ay;
        const float lenSq = abx * abx + aby * aby;
        const float invLenSq = (lenSq > 1e-8f) ? (1.0f / lenSq) : 0.0f;

        for (int y = sy0; y < sy1; ++y) {
            const float py = static_cast<float>(y) + 0.5f;
            float* dRow = distSq.data() + static_cast<size_t>(y - roiY0) * static_cast<size_t>(roiW);
            for (int x = sx0; x < sx1; ++x) {
                const float px = static_cast<float>(x) + 0.5f;
                float d2 = 0.0f;
                if (invLenSq > 0.0f) {
                    const float t = std::clamp(((px - ax) * abx + (py - ay) * aby) * invLenSq, 0.0f, 1.0f);
                    const float dx = px - (ax + abx * t);
                    const float dy = py - (ay + aby * t);
                    d2 = dx * dx + dy * dy;
                } else {
                    const float dx = px - ax;
                    const float dy = py - ay;
                    d2 = dx * dx + dy * dy;
                }
                float& cur = dRow[x - roiX0];
                if (d2 < cur) cur = d2;
            }
        }
    }

    const PackedColor8 col = packColor8(color);
    for (int y = 0; y < roiH; ++y) {
        const float* dRow = distSq.data() + static_cast<size_t>(y) * static_cast<size_t>(roiW);
        uint8_t* dstRow = dstBgra.ptr<uint8_t>(roiY0 + y) + roiX0 * 4;
        for (int x = 0; x < roiW; ++x) {
            const float d2 = dRow[x];
            if (d2 > maxCutoffSq) continue;
            const float sdf = std::sqrt(d2) - halfStroke;
            const uint32_t cov = coverageFromSdf(sdf);
            if (cov > 0u) {
                blendPremulPixel(dstRow + x * 4, col, cov);
            }
        }
    }
}

bool drawTextLayoutPremul(
    IDWriteFactory* dwFactory,
    IDWriteTextLayout* layout,
    cv::Mat& dstBgra,
    float originX,
    float originY,
    const CpuColor& color,
    const DWRITE_MATRIX* transform) noexcept {
    if (!dwFactory || !layout || dstBgra.empty() || dstBgra.type() != CV_8UC4 || color.a <= 0.001f) {
        return false;
    }
    CpuDirectWriteTextRenderer renderer(
        dwFactory, dstBgra, false, packColor8(color), transform, t_cpuRasterState.alphaScratch);
    return SUCCEEDED(layout->Draw(nullptr, &renderer, originX, originY));
}

bool drawTextLayoutAlphaMask(
    IDWriteFactory* dwFactory,
    IDWriteTextLayout* layout,
    cv::Mat& dstAlphaU8,
    float originX,
    float originY,
    const DWRITE_MATRIX* transform) noexcept {
    if (!dwFactory || !layout || dstAlphaU8.empty() || dstAlphaU8.type() != CV_8UC1) {
        return false;
    }
    CpuDirectWriteTextRenderer renderer(
        dwFactory, dstAlphaU8, true, PackedColor8{}, transform, t_cpuRasterState.alphaScratch);
    return SUCCEEDED(layout->Draw(nullptr, &renderer, originX, originY));
}

bool rasterizeRotatedTextTileAlpha(
    IDWriteFactory* dwFactory,
    IDWriteTextLayout* layout,
    float textWidth,
    float textHeight,
    float angleDeg,
    cv::Mat& outTileAlphaU8,
    float& outAnchorX,
    float& outAnchorY) noexcept {
    outTileAlphaU8.release();
    outAnchorX = 0.0f;
    outAnchorY = 0.0f;
    if (!dwFactory || !layout || textWidth <= 1.0f || textHeight <= 1.0f) {
        return false;
    }

    const float rad = angleDeg * (kPi / 180.0f);
    const float cosA = std::cos(rad);
    const float sinA = std::sin(rad);

    // 计算文本外接盒 [0, textW] x [0, textH] 经旋转后的精确包围盒，额外预留 10px 防字形外溢裁切
    const float pad = 10.0f;
    const float cornersX[4] = {-pad, textWidth + pad, textWidth + pad, -pad};
    const float cornersY[4] = {-pad, -pad, textHeight + pad, textHeight + pad};
    float minX = (std::numeric_limits<float>::max)();
    float maxX = std::numeric_limits<float>::lowest();
    float minY = (std::numeric_limits<float>::max)();
    float maxY = std::numeric_limits<float>::lowest();
    for (int i = 0; i < 4; ++i) {
        const float rx = cornersX[i] * cosA - cornersY[i] * sinA;
        const float ry = cornersX[i] * sinA + cornersY[i] * cosA;
        minX = (std::min)(minX, rx);
        maxX = (std::max)(maxX, rx);
        minY = (std::min)(minY, ry);
        maxY = (std::max)(maxY, ry);
    }

    const int tileW = std::clamp(static_cast<int>(std::ceil(maxX - minX)) + 2, 8, 4096);
    const int tileH = std::clamp(static_cast<int>(std::ceil(maxY - minY)) + 2, 8, 4096);
    outAnchorX = -minX + 1.0f;
    outAnchorY = -minY + 1.0f;

    outTileAlphaU8 = cv::Mat::zeros(tileH, tileW, CV_8UC1);
    // DirectWrite 2D 仿射变换约定: x' = x*m11 + y*m21 + dx, y' = x*m12 + y*m22 + dy
    DWRITE_MATRIX mat{};
    mat.m11 = cosA;
    mat.m12 = sinA;
    mat.m21 = -sinA;
    mat.m22 = cosA;
    mat.dx = outAnchorX;
    mat.dy = outAnchorY;

    return drawTextLayoutAlphaMask(dwFactory, layout, outTileAlphaU8, 0.0f, 0.0f, &mat);
}

void compositeAlphaTile(
    const cv::Mat& tileAlphaU8,
    cv::Mat& dstAlphaU8,
    int dstX,
    int dstY) noexcept {
    if (tileAlphaU8.empty() || tileAlphaU8.type() != CV_8UC1 ||
        dstAlphaU8.empty() || dstAlphaU8.type() != CV_8UC1) {
        return;
    }

    const int x0 = (std::max)(0, dstX);
    const int y0 = (std::max)(0, dstY);
    const int x1 = (std::min)(dstAlphaU8.cols, dstX + tileAlphaU8.cols);
    const int y1 = (std::min)(dstAlphaU8.rows, dstY + tileAlphaU8.rows);
    if (x1 <= x0 || y1 <= y0) return;

    const int copyW = x1 - x0;
    const int srcOffX = x0 - dstX;
    for (int y = y0; y < y1; ++y) {
        const uint8_t* sRow = tileAlphaU8.ptr<uint8_t>(y - dstY) + srcOffX;
        uint8_t* dRow = dstAlphaU8.ptr<uint8_t>(y) + x0;
        for (int i = 0; i < copyW; ++i) {
            const uint32_t sa = sRow[i];
            if (sa == 0u) continue;
            const uint32_t da = dRow[i];
            if (da == 0u) {
                dRow[i] = static_cast<uint8_t>(sa);
            } else {
                const uint32_t blended = sa + ((da * (255u - sa) + 127u) / 255u);
                dRow[i] = static_cast<uint8_t>((std::min<uint32_t>)(255u, blended));
            }
        }
    }
}

} // namespace tools3000::capture::cpu_raster
