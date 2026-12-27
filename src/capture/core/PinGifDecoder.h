#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinGifDecoder — 基于 Windows WIC 的多帧 GIF 动图解码与画布合成引擎
//
// 职责:
//   1. 原生调用 IWICImagingFactory + IWICBitmapDecoder + IWICMetadataQueryReader
//      解析多帧 GIF 的帧矩形 (/imgdesc/Left|Top|Width|Height)、帧间隔
//      (/grctlext/Delay，单位 10ms，<20ms 按浏览器惯例兜底 100ms) 与帧处置方式
//      (/grctlext/Disposal: 0/1 保留、2 恢复背景、3 恢复上一帧)
//   2. 在完整画布上逐帧合成高保真 CV_8UC4 (BGRA) 图像序列
//   3. 硬保护：上限 300 帧、单边尺寸封顶、总像素内存上限 64 MiB（超限温和等比降采样）
//   4. 提供零链接耦合的 PinGifLauncher 依赖倒置分发器（供 capture_objects 内组件安全呼出动图贴图）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINGIFDECODER_H
#define TOOLS3000_CAPTURE_PINGIFDECODER_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>
#include <wincodec.h>
#include <wrl/client.h>

#include <opencv2/core.hpp>
#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <cwctype>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::capture {

/// 解码完成的多帧 GIF 动图数据（所有帧均为完整画布尺寸 CV_8UC4 BGRA）
struct DecodedGifAnimation {
    std::vector<cv::Mat> frames;
    std::vector<int> delaysMs;
    int canvasWidth = 0;
    int canvasHeight = 0;
    int loopCount = 0; // 0 = 无限循环

    bool isValid() const noexcept {
        return !frames.empty() &&
               frames.size() == delaysMs.size() &&
               canvasWidth > 0 &&
               canvasHeight > 0;
    }
};

namespace detail {

class ScopedWicComInit {
public:
    ScopedWicComInit() noexcept {
        const HRESULT hr = ::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
        if (hr == S_OK || hr == S_FALSE) {
            m_shouldUninit = true;
            m_ready = true;
        } else if (hr == RPC_E_CHANGED_MODE) {
            // 当前线程已在 MTA 下完成 COM 初始化，WIC 工厂仍可正常创建
            m_shouldUninit = false;
            m_ready = true;
        } else {
            m_shouldUninit = false;
            m_ready = false;
        }
    }

    ~ScopedWicComInit() noexcept {
        if (m_shouldUninit) {
            ::CoUninitialize();
        }
    }

    ScopedWicComInit(const ScopedWicComInit&) = delete;
    ScopedWicComInit& operator=(const ScopedWicComInit&) = delete;

    bool ready() const noexcept { return m_ready; }

private:
    bool m_shouldUninit = false;
    bool m_ready = false;
};

class ScopedPropVariant {
public:
    ScopedPropVariant() noexcept { ::PropVariantInit(&m_var); }
    ~ScopedPropVariant() noexcept { ::PropVariantClear(&m_var); }

    ScopedPropVariant(const ScopedPropVariant&) = delete;
    ScopedPropVariant& operator=(const ScopedPropVariant&) = delete;

    PROPVARIANT* put() noexcept {
        ::PropVariantClear(&m_var);
        return &m_var;
    }

    const PROPVARIANT& get() const noexcept { return m_var; }

private:
    PROPVARIANT m_var{};
};

inline bool readMetadataUint(IWICMetadataQueryReader* reader,
                             const wchar_t* query,
                             uint32_t& outValue) noexcept {
    if (!reader || !query) return false;
    ScopedPropVariant pv;
    if (FAILED(reader->GetMetadataByName(query, pv.put()))) {
        return false;
    }
    switch (pv.get().vt) {
        case VT_UI1: outValue = pv.get().bVal; return true;
        case VT_UI2: outValue = pv.get().uiVal; return true;
        case VT_UI4: outValue = pv.get().ulVal; return true;
        case VT_I2:  outValue = (pv.get().iVal >= 0) ? static_cast<uint32_t>(pv.get().iVal) : 0u; return true;
        case VT_I4:  outValue = (pv.get().lVal >= 0) ? static_cast<uint32_t>(pv.get().lVal) : 0u; return true;
        default: return false;
    }
}

inline bool readMetadataBool(IWICMetadataQueryReader* reader,
                             const wchar_t* query,
                             bool& outValue) noexcept {
    if (!reader || !query) return false;
    ScopedPropVariant pv;
    if (FAILED(reader->GetMetadataByName(query, pv.put()))) {
        return false;
    }
    if (pv.get().vt == VT_BOOL) {
        outValue = (pv.get().boolVal != VARIANT_FALSE);
        return true;
    }
    if (pv.get().vt == VT_UI1) {
        outValue = (pv.get().bVal != 0);
        return true;
    }
    return false;
}

inline Microsoft::WRL::ComPtr<IWICImagingFactory> createWicFactory() noexcept {
    Microsoft::WRL::ComPtr<IWICImagingFactory> factory;
    HRESULT hr = ::CoCreateInstance(
        CLSID_WICImagingFactory,
        nullptr,
        CLSCTX_INPROC_SERVER,
        IID_PPV_ARGS(&factory));
    if (FAILED(hr)) {
        return nullptr;
    }
    return factory;
}

/// 将源补丁帧按标准 Alpha 混合/覆盖合成到画布的 (dstLeft, dstTop) 处
inline void compositeGifPatchOntoCanvas(cv::Mat& canvasBgra,
                                        const cv::Mat& patchBgra,
                                        int dstLeft,
                                        int dstTop) noexcept {
    if (canvasBgra.empty() || patchBgra.empty()) return;
    if (canvasBgra.type() != CV_8UC4 || patchBgra.type() != CV_8UC4) return;

    const int x0 = (std::max)(0, dstLeft);
    const int y0 = (std::max)(0, dstTop);
    const int x1 = (std::min)(canvasBgra.cols, dstLeft + patchBgra.cols);
    const int y1 = (std::min)(canvasBgra.rows, dstTop + patchBgra.rows);
    if (x0 >= x1 || y0 >= y1) return;

    for (int y = y0; y < y1; ++y) {
        uint8_t* dstRow = canvasBgra.ptr<uint8_t>(y);
        const uint8_t* srcRow = patchBgra.ptr<uint8_t>(y - dstTop);
        for (int x = x0; x < x1; ++x) {
            const uint8_t* sp = srcRow + static_cast<size_t>(x - dstLeft) * 4u;
            const uint8_t sa = sp[3];
            if (sa == 0) {
                continue;
            }
            uint8_t* dp = dstRow + static_cast<size_t>(x) * 4u;
            if (sa == 255) {
                dp[0] = sp[0];
                dp[1] = sp[1];
                dp[2] = sp[2];
                dp[3] = 255;
            } else {
                const uint32_t invA = 255u - sa;
                const uint32_t da = dp[3];
                const uint32_t outA = sa + (da * invA + 127u) / 255u;
                if (outA == 0) {
                    dp[0] = dp[1] = dp[2] = dp[3] = 0;
                } else {
                    const uint32_t daScaled = (da * invA) / 255u;
                    dp[0] = static_cast<uint8_t>((sp[0] * sa + dp[0] * daScaled) / outA);
                    dp[1] = static_cast<uint8_t>((sp[1] * sa + dp[1] * daScaled) / outA);
                    dp[2] = static_cast<uint8_t>((sp[2] * sa + dp[2] * daScaled) / outA);
                    dp[3] = static_cast<uint8_t>((std::min)(255u, outA));
                }
            }
        }
    }
}

} // namespace detail

/// WIC 多帧 GIF 解码工具类
class PinGifDecoder {
public:
    static constexpr uint32_t kMaxFrames = 300;
    static constexpr int kMaxSingleDimension = 2048;
    static constexpr uint64_t kMaxTotalPixelBytes = 64ULL * 1024ULL * 1024ULL; // 64 MiB
    static constexpr int kMinDelayThresholdMs = 20;
    static constexpr int kFallbackDelayMs = 100;
    static constexpr int kMaxDelayMs = 10000;

    /// 大小写无关判断路径是否具有 .gif 扩展名
    static bool hasGifExtension(std::wstring_view path) noexcept {
        const size_t dot = path.find_last_of(L'.');
        if (dot == std::wstring_view::npos || dot + 4 != path.size()) {
            return false;
        }
        return std::towlower(path[dot + 1]) == L'g' &&
               std::towlower(path[dot + 2]) == L'i' &&
               std::towlower(path[dot + 3]) == L'f';
    }

    /// 检测目标文件是否为有效的多帧动画 GIF（帧数 > 1）
    static bool isAnimatedGifFile(const std::wstring& path) {
        if (path.empty() || !hasGifExtension(path)) {
            return false;
        }
        std::error_code ec;
        if (!std::filesystem::exists(path, ec) || !std::filesystem::is_regular_file(path, ec)) {
            return false;
        }

        detail::ScopedWicComInit com;
        if (!com.ready()) {
            return false;
        }

        auto factory = detail::createWicFactory();
        if (!factory) {
            return false;
        }

        Microsoft::WRL::ComPtr<IWICBitmapDecoder> decoder;
        if (FAILED(factory->CreateDecoderFromFilename(
                path.c_str(),
                nullptr,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
                &decoder)) || !decoder) {
            return false;
        }

        GUID containerFormat{};
        if (FAILED(decoder->GetContainerFormat(&containerFormat)) ||
            containerFormat != GUID_ContainerFormatGif) {
            return false;
        }

        UINT frameCount = 0;
        if (FAILED(decoder->GetFrameCount(&frameCount))) {
            return false;
        }
        return frameCount > 1;
    }

    /// 轻量探测多帧 GIF 逻辑尺寸并解码首帧（供剪贴板候选预览与弹出位置计算使用，零全帧解码开销）
    static cv::Mat decodeGifFirstFrame(const std::wstring& path) {
        if (path.empty() || !hasGifExtension(path)) {
            return {};
        }
        std::error_code ec;
        if (!std::filesystem::exists(path, ec) || !std::filesystem::is_regular_file(path, ec)) {
            return {};
        }
        detail::ScopedWicComInit com;
        if (!com.ready()) return {};
        auto factory = detail::createWicFactory();
        if (!factory) return {};

        Microsoft::WRL::ComPtr<IWICBitmapDecoder> decoder;
        if (FAILED(factory->CreateDecoderFromFilename(
                path.c_str(), nullptr, GENERIC_READ,
                WICDecodeMetadataCacheOnDemand, &decoder)) || !decoder) {
            return {};
        }
        GUID containerFormat{};
        if (FAILED(decoder->GetContainerFormat(&containerFormat)) ||
            containerFormat != GUID_ContainerFormatGif) {
            return {};
        }
        UINT frameCount = 0;
        if (FAILED(decoder->GetFrameCount(&frameCount)) || frameCount == 0) {
            return {};
        }

        Microsoft::WRL::ComPtr<IWICBitmapFrameDecode> frame;
        if (FAILED(decoder->GetFrame(0, &frame)) || !frame) {
            return {};
        }
        UINT rawW = 0, rawH = 0;
        if (FAILED(frame->GetSize(&rawW, &rawH)) || rawW == 0 || rawH == 0) {
            return {};
        }

        int logicalW = static_cast<int>(rawW);
        int logicalH = static_cast<int>(rawH);
        Microsoft::WRL::ComPtr<IWICMetadataQueryReader> globalMeta;
        if (SUCCEEDED(decoder->GetMetadataQueryReader(&globalMeta)) && globalMeta) {
            uint32_t lw = 0, lh = 0;
            if (detail::readMetadataUint(globalMeta.Get(), L"/logscrdesc/Width", lw) && lw > 0) {
                logicalW = static_cast<int>(lw);
            }
            if (detail::readMetadataUint(globalMeta.Get(), L"/logscrdesc/Height", lh) && lh > 0) {
                logicalH = static_cast<int>(lh);
            }
        }
        if (logicalW > 4096 || logicalH > 4096) {
            return {};
        }

        int left = 0, top = 0;
        Microsoft::WRL::ComPtr<IWICMetadataQueryReader> frameMeta;
        if (SUCCEEDED(frame->GetMetadataQueryReader(&frameMeta)) && frameMeta) {
            uint32_t v = 0;
            if (detail::readMetadataUint(frameMeta.Get(), L"/imgdesc/Left", v)) left = static_cast<int>(v);
            if (detail::readMetadataUint(frameMeta.Get(), L"/imgdesc/Top", v)) top = static_cast<int>(v);
        }

        Microsoft::WRL::ComPtr<IWICFormatConverter> converter;
        if (FAILED(factory->CreateFormatConverter(&converter)) || !converter) {
            return {};
        }
        if (FAILED(converter->Initialize(
                frame.Get(), GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone, nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
            return {};
        }

        cv::Mat patch(static_cast<int>(rawH), static_cast<int>(rawW), CV_8UC4);
        if (FAILED(converter->CopyPixels(nullptr, static_cast<UINT>(patch.step),
                                         static_cast<UINT>(patch.step * patch.rows), patch.data))) {
            return {};
        }

        cv::Mat canvas(logicalH, logicalW, CV_8UC4, cv::Scalar(0, 0, 0, 0));
        detail::compositeGifPatchOntoCanvas(canvas, patch, left, top);
        return canvas;
    }

    /// 完整解码并合成多帧 GIF（带 Disposal 0/1/2/3 状态机与 300 帧 / 64 MiB 内存硬保护）
    static std::optional<DecodedGifAnimation> decodeGifFile(const std::wstring& path) {
        if (path.empty()) {
            return std::nullopt;
        }
        std::error_code ec;
        if (!std::filesystem::exists(path, ec) || !std::filesystem::is_regular_file(path, ec)) {
            return std::nullopt;
        }

        detail::ScopedWicComInit com;
        if (!com.ready()) {
            return std::nullopt;
        }

        auto factory = detail::createWicFactory();
        if (!factory) {
            return std::nullopt;
        }

        Microsoft::WRL::ComPtr<IWICBitmapDecoder> decoder;
        if (FAILED(factory->CreateDecoderFromFilename(
                path.c_str(),
                nullptr,
                GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
                &decoder)) || !decoder) {
            return std::nullopt;
        }

        GUID containerFormat{};
        if (FAILED(decoder->GetContainerFormat(&containerFormat)) ||
            containerFormat != GUID_ContainerFormatGif) {
            return std::nullopt;
        }

        UINT rawFrameCount = 0;
        if (FAILED(decoder->GetFrameCount(&rawFrameCount)) || rawFrameCount == 0) {
            return std::nullopt;
        }
        const uint32_t targetFrameCount = (std::min)(static_cast<uint32_t>(rawFrameCount), kMaxFrames);

        // 读取逻辑画布尺寸、全局背景色与循环次数
        int logicalWidth = 0;
        int logicalHeight = 0;
        int loopCount = 0;
        cv::Scalar bgColor(0, 0, 0, 0); // 默认透明

        Microsoft::WRL::ComPtr<IWICMetadataQueryReader> globalMeta;
        if (SUCCEEDED(decoder->GetMetadataQueryReader(&globalMeta)) && globalMeta) {
            uint32_t lw = 0, lh = 0;
            if (detail::readMetadataUint(globalMeta.Get(), L"/logscrdesc/Width", lw)) {
                logicalWidth = static_cast<int>(lw);
            }
            if (detail::readMetadataUint(globalMeta.Get(), L"/logscrdesc/Height", lh)) {
                logicalHeight = static_cast<int>(lh);
            }

            // 读取 NETSCAPE2.0 循环次数（如存在）
            uint32_t loopVal = 0;
            if (detail::readMetadataUint(globalMeta.Get(), L"/appext/Data", loopVal)) {
                loopCount = static_cast<int>(loopVal);
            }

            // 解析全局调色板背景色（若存在全局调色板且无强制透明）
            bool hasGlobalPalette = false;
            uint32_t bgIndex = 0;
            if (detail::readMetadataBool(globalMeta.Get(), L"/logscrdesc/GlobalColorTableFlag", hasGlobalPalette) &&
                hasGlobalPalette &&
                detail::readMetadataUint(globalMeta.Get(), L"/logscrdesc/BackgroundColorIndex", bgIndex)) {
                Microsoft::WRL::ComPtr<IWICPalette> palette;
                if (SUCCEEDED(factory->CreatePalette(&palette)) && palette &&
                    SUCCEEDED(decoder->CopyPalette(palette.Get()))) {
                    UINT colorCount = 0;
                    if (SUCCEEDED(palette->GetColorCount(&colorCount)) && bgIndex < colorCount && colorCount <= 256) {
                        std::vector<WICColor> colors(colorCount);
                        UINT actual = 0;
                        if (SUCCEEDED(palette->GetColors(colorCount, colors.data(), &actual)) && bgIndex < actual) {
                            const WICColor argb = colors[bgIndex];
                            const uint8_t a = static_cast<uint8_t>((argb >> 24) & 0xFFu);
                            const uint8_t r = static_cast<uint8_t>((argb >> 16) & 0xFFu);
                            const uint8_t g = static_cast<uint8_t>((argb >> 8) & 0xFFu);
                            const uint8_t b = static_cast<uint8_t>(argb & 0xFFu);
                            bgColor = cv::Scalar(b, g, r, a);
                        }
                    }
                }
            }
        }

        // 若逻辑画布元数据缺失，回退为首帧尺寸
        if (logicalWidth <= 0 || logicalHeight <= 0) {
            Microsoft::WRL::ComPtr<IWICBitmapFrameDecode> firstFrame;
            if (FAILED(decoder->GetFrame(0, &firstFrame)) || !firstFrame) {
                return std::nullopt;
            }
            UINT fw = 0, fh = 0;
            if (FAILED(firstFrame->GetSize(&fw, &fh)) || fw == 0 || fh == 0) {
                return std::nullopt;
            }
            logicalWidth = static_cast<int>(fw);
            logicalHeight = static_cast<int>(fh);
        }

        // 防御异常超大画布导致 OOM（工作画布先限制到安全上限）
        constexpr int kMaxWorkingDim = 4096;
        if (logicalWidth <= 0 || logicalHeight <= 0 ||
            logicalWidth > kMaxWorkingDim || logicalHeight > kMaxWorkingDim) {
            return std::nullopt;
        }

        // 根据单边上限与 64 MiB 总像素内存上限计算最终输出尺寸（保持画布合成 1:1 精度后再降采样）
        int outWidth = logicalWidth;
        int outHeight = logicalHeight;
        if (outWidth > kMaxSingleDimension || outHeight > kMaxSingleDimension) {
            const double scaleDim = static_cast<double>(kMaxSingleDimension) /
                                    static_cast<double>((std::max)(outWidth, outHeight));
            outWidth = (std::max)(1, static_cast<int>(std::lround(outWidth * scaleDim)));
            outHeight = (std::max)(1, static_cast<int>(std::lround(outHeight * scaleDim)));
        }

        const uint64_t estBytes = static_cast<uint64_t>(targetFrameCount) *
                                  static_cast<uint64_t>(outWidth) *
                                  static_cast<uint64_t>(outHeight) * 4ULL;
        if (estBytes > kMaxTotalPixelBytes && estBytes > 0) {
            const double scaleMem = std::sqrt(static_cast<double>(kMaxTotalPixelBytes) /
                                              static_cast<double>(estBytes));
            outWidth = (std::max)(32, static_cast<int>(std::floor(outWidth * scaleMem)));
            outHeight = (std::max)(32, static_cast<int>(std::floor(outHeight * scaleMem)));
            // 二次防御确保严守 64 MiB 硬红线
            while (outWidth > 32 && outHeight > 32 &&
                   static_cast<uint64_t>(targetFrameCount) *
                       static_cast<uint64_t>(outWidth) *
                       static_cast<uint64_t>(outHeight) * 4ULL > kMaxTotalPixelBytes) {
                outWidth = (std::max)(32, outWidth - 1);
                outHeight = (std::max)(32, outHeight - 1);
            }
        }
        const bool needDownsample = (outWidth != logicalWidth || outHeight != logicalHeight);

        // 初始化合成画布（透明起点，确保带透明通道的 GIF 与常规不透明 GIF 均正确渲染）
        cv::Mat canvas(logicalHeight, logicalWidth, CV_8UC4, cv::Scalar(0, 0, 0, 0));

        DecodedGifAnimation result;
        result.canvasWidth = outWidth;
        result.canvasHeight = outHeight;
        result.loopCount = loopCount;
        result.frames.reserve(targetFrameCount);
        result.delaysMs.reserve(targetFrameCount);

        uint64_t accumulatedBytes = 0;

        for (uint32_t i = 0; i < targetFrameCount; ++i) {
            Microsoft::WRL::ComPtr<IWICBitmapFrameDecode> frame;
            if (FAILED(decoder->GetFrame(i, &frame)) || !frame) {
                continue;
            }

            UINT rawW = 0, rawH = 0;
            if (FAILED(frame->GetSize(&rawW, &rawH)) || rawW == 0 || rawH == 0) {
                continue;
            }

            int frameLeft = 0;
            int frameTop = 0;
            int frameW = static_cast<int>(rawW);
            int frameH = static_cast<int>(rawH);
            int delayMs = kFallbackDelayMs;
            uint32_t disposal = 0;
            bool hasTransparency = false;

            Microsoft::WRL::ComPtr<IWICMetadataQueryReader> frameMeta;
            if (SUCCEEDED(frame->GetMetadataQueryReader(&frameMeta)) && frameMeta) {
                uint32_t v = 0;
                if (detail::readMetadataUint(frameMeta.Get(), L"/imgdesc/Left", v)) {
                    frameLeft = static_cast<int>(v);
                }
                if (detail::readMetadataUint(frameMeta.Get(), L"/imgdesc/Top", v)) {
                    frameTop = static_cast<int>(v);
                }
                if (detail::readMetadataUint(frameMeta.Get(), L"/imgdesc/Width", v) && v > 0) {
                    frameW = static_cast<int>(v);
                }
                if (detail::readMetadataUint(frameMeta.Get(), L"/imgdesc/Height", v) && v > 0) {
                    frameH = static_cast<int>(v);
                }
                if (detail::readMetadataUint(frameMeta.Get(), L"/grctlext/Delay", v)) {
                    const int rawDelayMs = static_cast<int>(v) * 10;
                    delayMs = (rawDelayMs < kMinDelayThresholdMs)
                                  ? kFallbackDelayMs
                                  : (std::min)(rawDelayMs, kMaxDelayMs);
                }
                if (detail::readMetadataUint(frameMeta.Get(), L"/grctlext/Disposal", v)) {
                    disposal = v;
                }
                detail::readMetadataBool(frameMeta.Get(), L"/grctlext/TransparencyFlag", hasTransparency);
            }

            // 转换为 32bpp BGRA
            Microsoft::WRL::ComPtr<IWICFormatConverter> converter;
            if (FAILED(factory->CreateFormatConverter(&converter)) || !converter) {
                continue;
            }
            if (FAILED(converter->Initialize(
                    frame.Get(),
                    GUID_WICPixelFormat32bppBGRA,
                    WICBitmapDitherTypeNone,
                    nullptr,
                    0.0,
                    WICBitmapPaletteTypeCustom))) {
                continue;
            }

            cv::Mat patch(static_cast<int>(rawH), static_cast<int>(rawW), CV_8UC4);
            const UINT stride = static_cast<UINT>(patch.step);
            const UINT bufSize = static_cast<UINT>(patch.step * patch.rows);
            if (FAILED(converter->CopyPixels(nullptr, stride, bufSize, patch.data))) {
                continue;
            }

            // Disposal == 3（恢复至渲染本帧之前的状态）：保存合成前画布副本
            cv::Mat previousCanvas;
            if (disposal == 3) {
                previousCanvas = canvas.clone();
            }

            // 将本帧合并到完整画布
            detail::compositeGifPatchOntoCanvas(canvas, patch, frameLeft, frameTop);

            // 提取输出帧（必要时温和降采样）
            cv::Mat outFrame;
            if (needDownsample) {
                cv::resize(canvas, outFrame, cv::Size(outWidth, outHeight), 0.0, 0.0, cv::INTER_AREA);
            } else {
                outFrame = canvas.clone();
            }

            const uint64_t frameBytes = static_cast<uint64_t>(outFrame.total()) *
                                        static_cast<uint64_t>(outFrame.elemSize());
            if (!result.frames.empty() && accumulatedBytes + frameBytes > kMaxTotalPixelBytes) {
                break;
            }
            accumulatedBytes += frameBytes;
            result.frames.push_back(std::move(outFrame));
            result.delaysMs.push_back(delayMs);

            // 执行帧后处置状态机（为下一帧做准备）
            if (disposal == 2) {
                // 恢复至背景（有透明色标志时清为透明，否则清为全局背景色）
                const cv::Rect rawRect(frameLeft, frameTop, (std::max)(frameW, static_cast<int>(rawW)),
                                       (std::max)(frameH, static_cast<int>(rawH)));
                const cv::Rect clipped = rawRect & cv::Rect(0, 0, logicalWidth, logicalHeight);
                if (clipped.width > 0 && clipped.height > 0) {
                    const cv::Scalar clearColor = hasTransparency ? cv::Scalar(0, 0, 0, 0) : bgColor;
                    canvas(clipped).setTo(clearColor);
                }
            } else if (disposal == 3) {
                if (!previousCanvas.empty()) {
                    canvas = std::move(previousCanvas);
                } else {
                    canvas.setTo(cv::Scalar(0, 0, 0, 0));
                }
            }
            // disposal == 0 或 1：保留当前合成画布供下一帧叠加
        }

        if (!result.isValid()) {
            return std::nullopt;
        }
        return result;
    }
};

/// 命名空间级便捷自由函数转发
inline bool isAnimatedGifFile(const std::wstring& path) {
    return PinGifDecoder::isAnimatedGifFile(path);
}

inline std::optional<DecodedGifAnimation> decodeGifFile(const std::wstring& path) {
    return PinGifDecoder::decodeGifFile(path);
}

/// 依赖倒置动图贴图呼出分发器
/// 目的：RecordingIndicator / StudioPreviewWindowExport 位于 capture_objects 静态库中，
///       不直接依赖 PinWindow.cpp，通过此处原子函数指针在运行期零开销回调 PinWindow::createFromGifFile。
class PinGifLauncher {
public:
    using LaunchFn = bool (*)(const std::wstring& gifPath);

    static void registerHandler(LaunchFn fn) noexcept {
        handlerSlot().store(fn, std::memory_order_release);
    }

    static bool isRegistered() noexcept {
        return handlerSlot().load(std::memory_order_acquire) != nullptr;
    }

    static bool launch(const std::wstring& gifPath) {
        if (gifPath.empty()) return false;
        const LaunchFn fn = handlerSlot().load(std::memory_order_acquire);
        if (!fn) return false;
        return fn(gifPath);
    }

private:
    static std::atomic<LaunchFn>& handlerSlot() noexcept {
        static std::atomic<LaunchFn> s_handler{nullptr};
        return s_handler;
    }
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINGIFDECODER_H
