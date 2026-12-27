#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HdrToneMapGpu.h — D3D11 GPU 原位 HDR (scRGB FP16 / HDR10 PQ10) -> sRGB BGRA8 色调映射
//
// 根治问题 (Issue #536):
//   Windows HDR 开启时，Desktop Duplication 输出 66MB/帧的 R16G16B16A16_FLOAT (4K)。
//   若先拷至 CPU Staging 再单线程标量循环 830 万像素写入另一张 WC Staging 纹理，
//   单帧抓屏高达 ~76ms (10~15 FPS)。
//
// 架构要点:
//   1. 零新增静态 DLL 依赖：严禁链接 d3dcompiler.lib；仅在首次 HDR 初始化时按需动态
//      LoadLibraryExW(L"d3dcompiler_47.dll") 编译一次全屏三角形 VS + scRGB/PQ10 PS，
//      将字节码静态缓存于进程内存后立即 FreeLibrary，冷启动 0 预载、后续重建 <0.1ms；
//   2. 零额外显存拷贝：优先直绑 DXGI desktopTexture 为 SRV，用 Texture2D::Load 按
//      (srcLeft, srcTop) 精准寻址渲染裁剪区到 BGRA8 RenderTarget，再单次 GPU->Staging
//      CopySubresourceRegion 写入目标 (dstX, dstY)，PCIe 带宽直接减半；
//   3. 数学与 CPU 内核 1:1 严格一致：纯 SDR (maxC <= 1.0) 线性直通无灰化，仅对
//      maxC > 1.0 执行保色相 MaxRGB + 平滑去饱和滚降 + sRGB 分段编码，无需全帧预扫描；
//   4. 任意失败优雅降级至调用方多核 CPU 并行路径；兼容多屏混合与 ACCESS_LOST 干净重建。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_HDRTONEMAPGPU_H
#define TOOLS3000_CAPTURE_HDRTONEMAPGPU_H

#include "capture/core/CaptureBackend.h"

#include <opencv2/core/utility.hpp>
#include <windows.h>
#include <d3d11.h>
#include <wrl/client.h>

#include <algorithm>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <string>
#include <vector>

namespace tools3000::capture {

class HdrToneMapGpu {
public:
    static constexpr float kDefaultSdrWhiteNits = 240.0f;
    static constexpr float kScRgbReferenceWhiteNits = 80.0f;

    HdrToneMapGpu() = default;
    ~HdrToneMapGpu() { reset(); }

    HdrToneMapGpu(const HdrToneMapGpu&) = delete;
    HdrToneMapGpu& operator=(const HdrToneMapGpu&) = delete;

    /// 在调用方已有的 D3D11 设备/上下文上初始化 GPU Tone Mapping 着色器与管线状态。
    /// 若 d3dcompiler_47.dll 不可用或设备不支持，返回 false 且填写 outReason，调用方应降级 CPU。
    bool initialize(ID3D11Device* device, ID3D11DeviceContext* context, std::string* outReason = nullptr) noexcept {
        reset();
        if (!device || !context) {
            if (outReason) *outReason = "null_d3d11_device_or_context";
            return false;
        }

        const ShaderBytecodeCache& cache = compiledShaderCache();
        if (!cache.ok) {
            if (outReason) *outReason = cache.error;
            return false;
        }

        Microsoft::WRL::ComPtr<ID3D11VertexShader> vs;
        HRESULT hr = device->CreateVertexShader(
            cache.vsBytes.data(), cache.vsBytes.size(), nullptr, vs.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !vs) {
            if (outReason) *outReason = "create_vertex_shader_failed";
            return false;
        }

        Microsoft::WRL::ComPtr<ID3D11PixelShader> psScRgb;
        hr = device->CreatePixelShader(
            cache.psScRgbBytes.data(), cache.psScRgbBytes.size(), nullptr, psScRgb.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !psScRgb) {
            if (outReason) *outReason = "create_ps_scrgb_failed";
            return false;
        }

        Microsoft::WRL::ComPtr<ID3D11PixelShader> psPq10;
        hr = device->CreatePixelShader(
            cache.psPq10Bytes.data(), cache.psPq10Bytes.size(), nullptr, psPq10.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !psPq10) {
            if (outReason) *outReason = "create_ps_pq10_failed";
            return false;
        }

        D3D11_BUFFER_DESC cbDesc{};
        cbDesc.ByteWidth = sizeof(ToneMapConstants);
        cbDesc.Usage = D3D11_USAGE_DYNAMIC;
        cbDesc.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
        cbDesc.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
        Microsoft::WRL::ComPtr<ID3D11Buffer> cbuffer;
        hr = device->CreateBuffer(&cbDesc, nullptr, cbuffer.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !cbuffer) {
            if (outReason) *outReason = "create_cbuffer_failed";
            return false;
        }

        D3D11_RASTERIZER_DESC rsDesc{};
        rsDesc.FillMode = D3D11_FILL_SOLID;
        rsDesc.CullMode = D3D11_CULL_NONE;
        rsDesc.DepthClipEnable = FALSE;
        Microsoft::WRL::ComPtr<ID3D11RasterizerState> rasterState;
        hr = device->CreateRasterizerState(&rsDesc, rasterState.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !rasterState) {
            if (outReason) *outReason = "create_raster_state_failed";
            return false;
        }

        D3D11_BLEND_DESC blendDesc{};
        blendDesc.RenderTarget[0].BlendEnable = FALSE;
        blendDesc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL;
        Microsoft::WRL::ComPtr<ID3D11BlendState> blendState;
        hr = device->CreateBlendState(&blendDesc, blendState.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !blendState) {
            if (outReason) *outReason = "create_blend_state_failed";
            return false;
        }

        D3D11_DEPTH_STENCIL_DESC dsDesc{};
        dsDesc.DepthEnable = FALSE;
        dsDesc.StencilEnable = FALSE;
        Microsoft::WRL::ComPtr<ID3D11DepthStencilState> depthStencilState;
        hr = device->CreateDepthStencilState(&dsDesc, depthStencilState.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !depthStencilState) {
            if (outReason) *outReason = "create_depth_stencil_state_failed";
            return false;
        }

        m_device = device;
        m_context = context;
        m_vs = std::move(vs);
        m_psScRgb = std::move(psScRgb);
        m_psPq10 = std::move(psPq10);
        m_cbuffer = std::move(cbuffer);
        m_rasterState = std::move(rasterState);
        m_blendState = std::move(blendState);
        m_depthStencilState = std::move(depthStencilState);
        return true;
    }

    bool isReady() const noexcept {
        return m_device && m_context && m_vs && m_psScRgb && m_psPq10 && m_cbuffer;
    }

    /// 彻底释放所有 D3D11 GPU 资源（用于 shutdown 或 DXGI_ERROR_ACCESS_LOST 重建）
    void reset() noexcept {
        m_fallbackSrv.Reset();
        m_fallbackSrvTex.Reset();
        m_fallbackFormat = DXGI_FORMAT_UNKNOWN;
        m_fallbackWidth = 0;
        m_fallbackHeight = 0;

        m_rtv.Reset();
        m_renderTarget.Reset();
        m_rtWidth = 0;
        m_rtHeight = 0;

        m_depthStencilState.Reset();
        m_blendState.Reset();
        m_rasterState.Reset();
        m_cbuffer.Reset();
        m_psPq10.Reset();
        m_psScRgb.Reset();
        m_vs.Reset();
        m_context.Reset();
        m_device.Reset();
    }

    /// 将源 HDR 纹理 [srcLeft..srcLeft+width, srcTop..srcTop+height] 在 GPU 原位 Tone Map
    /// 为 sRGB BGRA8，并单次 CopySubresourceRegion 写入 dstStagingTex 的 (dstX, dstY)。
    /// 支持 DXGI_FORMAT_R16G16B16A16_FLOAT (scRGB) 与 DXGI_FORMAT_R10G10B10A2_UNORM (HDR10 PQ10)。
    bool toneMapToStaging(
        ID3D11Texture2D* srcDesktopTex,
        UINT srcLeft,
        UINT srcTop,
        UINT width,
        UINT height,
        float sdrWhiteNits,
        ID3D11Texture2D* dstStagingTex,
        UINT dstX,
        UINT dstY) noexcept {
        if (!isReady() || !srcDesktopTex || !dstStagingTex || width == 0 || height == 0) {
            return false;
        }

        D3D11_TEXTURE2D_DESC srcDesc{};
        srcDesktopTex->GetDesc(&srcDesc);
        const bool isScRgb = (srcDesc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT);
        const bool isPq10 = (srcDesc.Format == DXGI_FORMAT_R10G10B10A2_UNORM);
        if (!isScRgb && !isPq10) {
            return false;
        }
        if (srcLeft > srcDesc.Width || width > srcDesc.Width - srcLeft ||
            srcTop > srcDesc.Height || height > srcDesc.Height - srcTop) {
            return false;
        }

        D3D11_TEXTURE2D_DESC dstDesc{};
        dstStagingTex->GetDesc(&dstDesc);
        if (dstDesc.Format != DXGI_FORMAT_B8G8R8A8_UNORM ||
            dstX > dstDesc.Width || width > dstDesc.Width - dstX ||
            dstY > dstDesc.Height || height > dstDesc.Height - dstY) {
            return false;
        }

        if (!ensureRenderTarget(width, height)) {
            return false;
        }

        // 优先零拷贝直接为 desktopTexture 建 SRV；极少数未带 SHADER_RESOURCE 标志时回退内部显存拷贝
        Microsoft::WRL::ComPtr<ID3D11ShaderResourceView> directSrv;
        ID3D11ShaderResourceView* boundSrv = nullptr;
        UINT effectiveSrcLeft = srcLeft;
        UINT effectiveSrcTop = srcTop;

        if ((srcDesc.BindFlags & D3D11_BIND_SHADER_RESOURCE) != 0) {
            D3D11_SHADER_RESOURCE_VIEW_DESC srvDesc{};
            srvDesc.Format = srcDesc.Format;
            srvDesc.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D;
            srvDesc.Texture2D.MostDetailedMip = 0;
            srvDesc.Texture2D.MipLevels = 1;
            if (SUCCEEDED(m_device->CreateShaderResourceView(
                    srcDesktopTex, &srvDesc, directSrv.ReleaseAndGetAddressOf())) && directSrv) {
                boundSrv = directSrv.Get();
            }
        }

        if (!boundSrv) {
            if (!ensureFallbackSrvTexture(srcDesc.Format, width, height)) {
                return false;
            }
            const D3D11_BOX srcBox{ srcLeft, srcTop, 0u, srcLeft + width, srcTop + height, 1u };
            m_context->CopySubresourceRegion(
                m_fallbackSrvTex.Get(), 0u, 0u, 0u, 0u,
                srcDesktopTex, 0u, &srcBox);
            boundSrv = m_fallbackSrv.Get();
            effectiveSrcLeft = 0u;
            effectiveSrcTop = 0u;
        }

        const float safeNits = (sdrWhiteNits >= 40.0f && sdrWhiteNits <= 2000.0f)
            ? sdrWhiteNits : kDefaultSdrWhiteNits;
        const float invScale = isScRgb
            ? (kScRgbReferenceWhiteNits / safeNits)
            : (1.0f / safeNits);

        D3D11_MAPPED_SUBRESOURCE mappedCb{};
        if (FAILED(m_context->Map(m_cbuffer.Get(), 0u, D3D11_MAP_WRITE_DISCARD, 0u, &mappedCb)) || !mappedCb.pData) {
            return false;
        }
        auto* params = static_cast<ToneMapConstants*>(mappedCb.pData);
        params->invSdrScale = invScale;
        params->srcLeft = effectiveSrcLeft;
        params->srcTop = effectiveSrcTop;
        params->reserved = 0u;
        m_context->Unmap(m_cbuffer.Get(), 0u);

        D3D11_VIEWPORT vp{};
        vp.TopLeftX = 0.0f;
        vp.TopLeftY = 0.0f;
        vp.Width = static_cast<FLOAT>(width);
        vp.Height = static_cast<FLOAT>(height);
        vp.MinDepth = 0.0f;
        vp.MaxDepth = 1.0f;

        ID3D11RenderTargetView* rtv = m_rtv.Get();
        ID3D11Buffer* cb = m_cbuffer.Get();
        ID3D11PixelShader* ps = isScRgb ? m_psScRgb.Get() : m_psPq10.Get();

        m_context->IASetInputLayout(nullptr);
        m_context->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        m_context->VSSetShader(m_vs.Get(), nullptr, 0u);
        m_context->PSSetShader(ps, nullptr, 0u);
        m_context->PSSetConstantBuffers(0u, 1u, &cb);
        m_context->PSSetShaderResources(0u, 1u, &boundSrv);
        m_context->RSSetState(m_rasterState.Get());
        m_context->RSSetViewports(1u, &vp);
        m_context->OMSetBlendState(m_blendState.Get(), nullptr, 0xFFFFFFFFu);
        m_context->OMSetDepthStencilState(m_depthStencilState.Get(), 0u);
        m_context->OMSetRenderTargets(1u, &rtv, nullptr);

        m_context->Draw(3u, 0u);

        // 立刻解绑 SRV 与 RTV，防止状态残留并确保 desktopTexture 引用即时归零
        ID3D11ShaderResourceView* nullSrv = nullptr;
        ID3D11RenderTargetView* nullRtv = nullptr;
        m_context->PSSetShaderResources(0u, 1u, &nullSrv);
        m_context->OMSetRenderTargets(1u, &nullRtv, nullptr);

        const D3D11_BOX rtBox{ 0u, 0u, 0u, width, height, 1u };
        m_context->CopySubresourceRegion(
            dstStagingTex, 0u, dstX, dstY, 0u,
            m_renderTarget.Get(), 0u, &rtBox);
        return true;
    }

private:
    struct alignas(16) ToneMapConstants {
        float invSdrScale = 80.0f / 240.0f;
        std::uint32_t srcLeft = 0u;
        std::uint32_t srcTop = 0u;
        std::uint32_t reserved = 0u;
    };
    static_assert(sizeof(ToneMapConstants) == 16, "D3D11 constant buffer must be 16-byte aligned");

    struct ShaderBytecodeCache {
        bool ok = false;
        std::vector<std::uint8_t> vsBytes;
        std::vector<std::uint8_t> psScRgbBytes;
        std::vector<std::uint8_t> psPq10Bytes;
        std::string error;
    };

    using PfnD3DCompile = HRESULT(WINAPI*)(
        LPCVOID pSrcData,
        SIZE_T SrcDataSize,
        LPCSTR pSourceName,
        const D3D_SHADER_MACRO* pDefines,
        ID3DInclude* pInclude,
        LPCSTR pEntrypoint,
        LPCSTR pTarget,
        UINT Flags1,
        UINT Flags2,
        ID3DBlob** ppCode,
        ID3DBlob** ppErrorMsgs);

    static constexpr const char* kHdrToneMapHlslSource = R"HLSL(
cbuffer ToneMapParams : register(b0) {
    float invSdrScale;
    uint  srcLeft;
    uint  srcTop;
    uint  reserved;
};

Texture2D<float4> gSrcTex : register(t0);

struct VSOut {
    float4 pos : SV_Position;
};

VSOut VSMain(uint vid : SV_VertexID) {
    float2 uv = float2((vid << 1) & 2, vid & 2);
    VSOut o;
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}

float sanitizeScRgbChannel(float v) {
    uint bits = asuint(v);
    if ((bits & 0x7F800000u) == 0x7F800000u) {
        if ((bits & 0x007FFFFFu) != 0u || (bits & 0x80000000u) != 0u) {
            return 0.0;
        }
        return 65504.0;
    }
    return v;
}

float encodeSrgbChannel(float lin) {
    float c = saturate(lin);
    float high = 1.055 * pow(max(c, 1e-7), 1.0 / 2.4) - 0.055;
    return (c <= 0.0031308) ? (c * 12.92) : high;
}

float4 toneMapLinearRec709(float3 rgb) {
    float minC = min(rgb.r, min(rgb.g, rgb.b));
    if (minC < 0.0) {
        float luma = max(0.0, dot(rgb, float3(0.2126, 0.7152, 0.0722)));
        if (luma <= 0.0) {
            rgb = float3(0.0, 0.0, 0.0);
        } else {
            float denom = luma - minC;
            float t = (denom > 1e-6) ? (luma / denom) : 0.0;
            rgb = luma + (rgb - luma) * t;
        }
    }

    float maxC = max(rgb.r, max(rgb.g, rgb.b));
    if (maxC > 1.0) {
        float3 baseRgb = rgb / maxC;
        float excess = maxC - 1.0;
        float desat = excess / (excess + 4.0);
        rgb = baseRgb + (1.0 - baseRgb) * desat;
    }

    float3 srgb = float3(
        encodeSrgbChannel(rgb.r),
        encodeSrgbChannel(rgb.g),
        encodeSrgbChannel(rgb.b));
    return float4(saturate(srgb), 1.0);
}

float4 PSMainScRgb(VSOut inp) : SV_Target {
    int2 pix = int2(inp.pos.xy);
    float3 raw = gSrcTex.Load(int3(int(srcLeft) + pix.x, int(srcTop) + pix.y, 0)).rgb;
    float3 rgb = float3(
        sanitizeScRgbChannel(raw.r),
        sanitizeScRgbChannel(raw.g),
        sanitizeScRgbChannel(raw.b)) * invSdrScale;
    return toneMapLinearRec709(rgb);
}

float pqToNitsChannel(float v) {
    static const float m1 = 2610.0 / 16384.0;
    static const float m2 = 2523.0 / 32.0;
    static const float c1 = 3424.0 / 4096.0;
    static const float c2 = 2413.0 / 128.0;
    static const float c3 = 2392.0 / 128.0;
    float clamped = saturate(v);
    if (clamped <= 0.0) {
        return 0.0;
    }
    float vp = pow(max(clamped, 1e-7), 1.0 / m2);
    float num = max(vp - c1, 0.0);
    if (num <= 0.0) {
        return 0.0;
    }
    float den = max(c2 - c3 * vp, 1e-6);
    return 10000.0 * pow(max(num / den, 1e-7), 1.0 / m1);
}

float4 PSMainPq10(VSOut inp) : SV_Target {
    int2 pix = int2(inp.pos.xy);
    float3 pq = gSrcTex.Load(int3(int(srcLeft) + pix.x, int(srcTop) + pix.y, 0)).rgb;
    float3 rgb2020 = float3(
        pqToNitsChannel(pq.r),
        pqToNitsChannel(pq.g),
        pqToNitsChannel(pq.b)) * invSdrScale;

    float r709 =  1.6604910 * rgb2020.r - 0.5876411 * rgb2020.g - 0.0728499 * rgb2020.b;
    float g709 = -0.1245505 * rgb2020.r + 1.1328999 * rgb2020.g - 0.0083494 * rgb2020.b;
    float b709 = -0.0181508 * rgb2020.r - 0.1005789 * rgb2020.g + 1.1187297 * rgb2020.b;
    return toneMapLinearRec709(float3(r709, g709, b709));
}
)HLSL";

    static const ShaderBytecodeCache& compiledShaderCache() noexcept {
        static ShaderBytecodeCache cache;
        static std::once_flag once;
        std::call_once(once, []() {
            // 严禁静态链接 d3dcompiler.lib；按需动态加载 d3dcompiler_47.dll，编译缓存后立即卸载
            HMODULE mod = LoadLibraryExW(L"d3dcompiler_47.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
            if (!mod) {
                mod = LoadLibraryW(L"d3dcompiler_47.dll");
            }
            if (!mod) {
                cache.error = "d3dcompiler_47_load_failed";
                return;
            }
            struct ScopedModule {
                HMODULE h;
                ~ScopedModule() {
                    if (h) FreeLibrary(h);
                }
            } modGuard{mod};

            const auto pD3DCompile = reinterpret_cast<PfnD3DCompile>(GetProcAddress(mod, "D3DCompile"));
            if (!pD3DCompile) {
                cache.error = "d3dcompile_symbol_missing";
                return;
            }

            const SIZE_T srcLen = std::strlen(kHdrToneMapHlslSource);

            auto compileStage = [&](const char* entry, const char* target, std::vector<std::uint8_t>& outBytes) -> bool {
                Microsoft::WRL::ComPtr<ID3DBlob> code;
                Microsoft::WRL::ComPtr<ID3DBlob> errs;
                constexpr UINT kOptimizeLevel3 = (1u << 15u); // D3DCOMPILE_OPTIMIZATION_LEVEL3
                const HRESULT hr = pD3DCompile(
                    kHdrToneMapHlslSource, srcLen, "HdrToneMapGpu.hlsl",
                    nullptr, nullptr, entry, target, kOptimizeLevel3, 0u,
                    code.ReleaseAndGetAddressOf(), errs.ReleaseAndGetAddressOf());
                if (FAILED(hr) || !code || code->GetBufferSize() == 0) {
                    cache.error = std::string("compile_failed:") + entry;
                    return false;
                }
                const auto* ptr = static_cast<const std::uint8_t*>(code->GetBufferPointer());
                outBytes.assign(ptr, ptr + code->GetBufferSize());
                return true;
            };

            if (!compileStage("VSMain", "vs_4_0", cache.vsBytes)) return;
            if (!compileStage("PSMainScRgb", "ps_4_0", cache.psScRgbBytes)) return;
            if (!compileStage("PSMainPq10", "ps_4_0", cache.psPq10Bytes)) return;
            cache.ok = true;
        });
        return cache;
    }

    bool ensureRenderTarget(UINT width, UINT height) noexcept {
        if (m_renderTarget && m_rtv && m_rtWidth >= width && m_rtHeight >= height) {
            return true;
        }
        const UINT allocW = (std::max)(width, m_rtWidth);
        const UINT allocH = (std::max)(height, m_rtHeight);

        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = allocW;
        desc.Height = allocH;
        desc.MipLevels = 1;
        desc.ArraySize = 1;
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.SampleDesc.Count = 1;
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.BindFlags = D3D11_BIND_RENDER_TARGET;

        Microsoft::WRL::ComPtr<ID3D11Texture2D> tex;
        Microsoft::WRL::ComPtr<ID3D11RenderTargetView> rtv;
        if (FAILED(m_device->CreateTexture2D(&desc, nullptr, tex.ReleaseAndGetAddressOf())) || !tex) {
            return false;
        }
        if (FAILED(m_device->CreateRenderTargetView(tex.Get(), nullptr, rtv.ReleaseAndGetAddressOf())) || !rtv) {
            return false;
        }
        m_renderTarget = std::move(tex);
        m_rtv = std::move(rtv);
        m_rtWidth = allocW;
        m_rtHeight = allocH;
        return true;
    }

    bool ensureFallbackSrvTexture(DXGI_FORMAT format, UINT width, UINT height) noexcept {
        if (m_fallbackSrvTex && m_fallbackSrv &&
            m_fallbackFormat == format && m_fallbackWidth >= width && m_fallbackHeight >= height) {
            return true;
        }
        const UINT allocW = (m_fallbackFormat == format) ? (std::max)(width, m_fallbackWidth) : width;
        const UINT allocH = (m_fallbackFormat == format) ? (std::max)(height, m_fallbackHeight) : height;

        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = allocW;
        desc.Height = allocH;
        desc.MipLevels = 1;
        desc.ArraySize = 1;
        desc.Format = format;
        desc.SampleDesc.Count = 1;
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;

        Microsoft::WRL::ComPtr<ID3D11Texture2D> tex;
        Microsoft::WRL::ComPtr<ID3D11ShaderResourceView> srv;
        if (FAILED(m_device->CreateTexture2D(&desc, nullptr, tex.ReleaseAndGetAddressOf())) || !tex) {
            return false;
        }
        D3D11_SHADER_RESOURCE_VIEW_DESC srvDesc{};
        srvDesc.Format = format;
        srvDesc.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D;
        srvDesc.Texture2D.MostDetailedMip = 0;
        srvDesc.Texture2D.MipLevels = 1;
        if (FAILED(m_device->CreateShaderResourceView(tex.Get(), &srvDesc, srv.ReleaseAndGetAddressOf())) || !srv) {
            return false;
        }
        m_fallbackSrvTex = std::move(tex);
        m_fallbackSrv = std::move(srv);
        m_fallbackFormat = format;
        m_fallbackWidth = allocW;
        m_fallbackHeight = allocH;
        return true;
    }

    Microsoft::WRL::ComPtr<ID3D11Device> m_device;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> m_context;
    Microsoft::WRL::ComPtr<ID3D11VertexShader> m_vs;
    Microsoft::WRL::ComPtr<ID3D11PixelShader> m_psScRgb;
    Microsoft::WRL::ComPtr<ID3D11PixelShader> m_psPq10;
    Microsoft::WRL::ComPtr<ID3D11Buffer> m_cbuffer;
    Microsoft::WRL::ComPtr<ID3D11RasterizerState> m_rasterState;
    Microsoft::WRL::ComPtr<ID3D11BlendState> m_blendState;
    Microsoft::WRL::ComPtr<ID3D11DepthStencilState> m_depthStencilState;

    Microsoft::WRL::ComPtr<ID3D11Texture2D> m_renderTarget;
    Microsoft::WRL::ComPtr<ID3D11RenderTargetView> m_rtv;
    UINT m_rtWidth = 0;
    UINT m_rtHeight = 0;

    Microsoft::WRL::ComPtr<ID3D11Texture2D> m_fallbackSrvTex;
    Microsoft::WRL::ComPtr<ID3D11ShaderResourceView> m_fallbackSrv;
    DXGI_FORMAT m_fallbackFormat = DXGI_FORMAT_UNKNOWN;
    UINT m_fallbackWidth = 0;
    UINT m_fallbackHeight = 0;
};

/// 多核 CPU 回退路径：使用 cv::parallel_for_ 并行将整块 scRGB FP16 表面 Tone Map 为 BGRA8
inline void toneMapScRgbFp16SurfaceCpuParallel(
    const std::uint8_t* srcBase,
    std::size_t srcRowPitchBytes,
    std::uint8_t* dstBase,
    std::size_t dstRowPitchBytes,
    int dstX,
    int dstY,
    int width,
    int height,
    float sdrWhiteNits) noexcept {
    if (!srcBase || !dstBase || width <= 0 || height <= 0 || dstX < 0 || dstY < 0) {
        return;
    }
    if (srcRowPitchBytes < static_cast<std::size_t>(width) * 8u ||
        dstRowPitchBytes < static_cast<std::size_t>(dstX + width) * 4u) {
        return;
    }
    // 预热函数内 static LUT 避免多线程首帧冷初始化竞争，并直接小图单线程免调度开销
    if (height < 32 || static_cast<std::size_t>(width) * static_cast<std::size_t>(height) < 16384u) {
        for (int rowIdx = 0; rowIdx < height; ++rowIdx) {
            const auto* srcRow = reinterpret_cast<const std::uint16_t*>(
                srcBase + static_cast<std::size_t>(rowIdx) * srcRowPitchBytes);
            auto* dstRow = dstBase +
                static_cast<std::size_t>(dstY + rowIdx) * dstRowPitchBytes +
                static_cast<std::size_t>(dstX) * 4u;
            toneMapScRgbFp16RowToBgra8(srcRow, dstRow, width, sdrWhiteNits, true);
        }
        return;
    }

    // 首行单次预热确保静态查找表初始化完成后再并行扇出
    toneMapScRgbFp16RowToBgra8(
        reinterpret_cast<const std::uint16_t*>(srcBase),
        dstBase + static_cast<std::size_t>(dstY) * dstRowPitchBytes + static_cast<std::size_t>(dstX) * 4u,
        width,
        sdrWhiteNits,
        true);

    cv::parallel_for_(cv::Range(1, height), [&](const cv::Range& range) {
        for (int rowIdx = range.start; rowIdx < range.end; ++rowIdx) {
            const auto* srcRow = reinterpret_cast<const std::uint16_t*>(
                srcBase + static_cast<std::size_t>(rowIdx) * srcRowPitchBytes);
            auto* dstRow = dstBase +
                static_cast<std::size_t>(dstY + rowIdx) * dstRowPitchBytes +
                static_cast<std::size_t>(dstX) * 4u;
            toneMapScRgbFp16RowToBgra8(srcRow, dstRow, width, sdrWhiteNits, true);
        }
    });
}

/// 多核 CPU 回退路径：使用 cv::parallel_for_ 并行将整块 HDR10 PQ10 表面 Tone Map 为 BGRA8
inline void toneMapHdr10Pq10SurfaceCpuParallel(
    const std::uint8_t* srcBase,
    std::size_t srcRowPitchBytes,
    std::uint8_t* dstBase,
    std::size_t dstRowPitchBytes,
    int dstX,
    int dstY,
    int width,
    int height,
    float sdrWhiteNits) noexcept {
    if (!srcBase || !dstBase || width <= 0 || height <= 0 || dstX < 0 || dstY < 0) {
        return;
    }
    if (srcRowPitchBytes < static_cast<std::size_t>(width) * 4u ||
        dstRowPitchBytes < static_cast<std::size_t>(dstX + width) * 4u) {
        return;
    }
    if (height < 32 || static_cast<std::size_t>(width) * static_cast<std::size_t>(height) < 16384u) {
        for (int rowIdx = 0; rowIdx < height; ++rowIdx) {
            const auto* srcRow = reinterpret_cast<const std::uint32_t*>(
                srcBase + static_cast<std::size_t>(rowIdx) * srcRowPitchBytes);
            auto* dstRow = dstBase +
                static_cast<std::size_t>(dstY + rowIdx) * dstRowPitchBytes +
                static_cast<std::size_t>(dstX) * 4u;
            toneMapHdr10Pq10RowToBgra8(srcRow, dstRow, width, sdrWhiteNits);
        }
        return;
    }

    toneMapHdr10Pq10RowToBgra8(
        reinterpret_cast<const std::uint32_t*>(srcBase),
        dstBase + static_cast<std::size_t>(dstY) * dstRowPitchBytes + static_cast<std::size_t>(dstX) * 4u,
        width,
        sdrWhiteNits);

    cv::parallel_for_(cv::Range(1, height), [&](const cv::Range& range) {
        for (int rowIdx = range.start; rowIdx < range.end; ++rowIdx) {
            const auto* srcRow = reinterpret_cast<const std::uint32_t*>(
                srcBase + static_cast<std::size_t>(rowIdx) * srcRowPitchBytes);
            auto* dstRow = dstBase +
                static_cast<std::size_t>(dstY + rowIdx) * dstRowPitchBytes +
                static_cast<std::size_t>(dstX) * 4u;
            toneMapHdr10Pq10RowToBgra8(srcRow, dstRow, width, sdrWhiteNits);
        }
    });
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_HDRTONEMAPGPU_H
