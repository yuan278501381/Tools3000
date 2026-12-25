#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DxgiMemoryTrim.h — 冷路径 Direct2D / D3D11 / DXGI 驱动表面池修剪工具 (SSOT)
//
// 职责:
//   1. 彻底解决 ID2D1HwndRenderTarget / ID3D11Device 在释放 4K 全屏 SwapChain、
//      位图纹理与 staging 缓冲后，Intel/NVIDIA/AMD WDDM 显卡驱动仍将数百 MB
//      28.5MB 级 MEM_PRIVATE 表面池滞留在进程虚拟提交中的问题；
//   2. 严格仅允许在冷路径（窗口隐藏/销毁、截屏结束、录屏停止、模型闲置卸载）调用，
//      严禁在 60/120Hz 渲染热路径或拖拽交互循环中调用。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_DXGI_MEMORY_TRIM_H
#define TOOLS3000_CORE_UTILS_DXGI_MEMORY_TRIM_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <d2d1.h>
#include <d2d1_1.h>
#include <d2d1_3.h>
#include <d3d11.h>
#include <dxgi1_3.h>
#include <dxgi1_6.h>
#include <wrl/client.h>
#include <cstdio>
#include <string>

namespace tools3000::core::gpu {

/// 将 DXGI 物理适配器描述转为纯 ASCII 诊断字符串（例："NVIDIA GeForce RTX ... (0x10DE:0x2704)"）
inline std::string describeDxgiAdapter(IDXGIAdapter* adapter) noexcept {
    if (!adapter) return "unknown";
    try {
        DXGI_ADAPTER_DESC desc{};
        if (FAILED(adapter->GetDesc(&desc))) return "unknown";
        std::string name;
        name.reserve(96);
        for (wchar_t ch : desc.Description) {
            if (ch == L'\0') break;
            name.push_back((ch >= 0x20 && ch <= 0x7E) ? static_cast<char>(ch) : '?');
        }
        if (name.empty()) name = "adapter";
        char buf[64]{};
        std::snprintf(
            buf, sizeof(buf), " (0x%04X:0x%04X)",
            static_cast<unsigned>(desc.VendorId),
            static_cast<unsigned>(desc.DeviceId));
        name += buf;
        return name;
    } catch (...) {
        return "unknown";
    }
}

/// 轻量 2D 浮层专用：在混合双显（Intel UHD + NVIDIA/AMD 独显）主机上通过
/// IDXGIFactory6::EnumAdapterByGpuPreference(DXGI_GPU_PREFERENCE_MINIMUM_POWER) 优先绑定
/// 「实际挂载了活跃显示输出」的低功耗硬件适配器：
///   - Optimus 笔记本核显直连内屏时：命中核显，既零跨适配器拷贝又极致省电；
///   - 台式机/独显直连本（核显空载无显示器、独显接主屏）时：自动跳过无输出核显，
///     直接绑定驱动显示器的独显，彻底消灭跨 PCIe 拷贝与 Win11 + NVIDIA 黑屏雷区；
///   - 无头/远程桌面等全适配器无活跃输出环境：平滑回退任意低功耗硬件 -> 默认硬件 -> WARP。
inline HRESULT createLowPowerD3D11Device(
    UINT flags,
    const D3D_FEATURE_LEVEL* featureLevels,
    UINT numFeatureLevels,
    ID3D11Device** outDevice,
    D3D_FEATURE_LEVEL* outFeatureLevel,
    ID3D11DeviceContext** outContext,
    bool* outUsedWarp = nullptr) noexcept {
    if (outUsedWarp) *outUsedWarp = false;
    if (!outDevice) return E_INVALIDARG;
    *outDevice = nullptr;

    // 1. 通过 IDXGIFactory6 按低功耗优先遍历硬件适配器（两阶段：优先有活跃显示输出者，次选任意硬件）
    Microsoft::WRL::ComPtr<IDXGIFactory1> factory1;
    if (SUCCEEDED(CreateDXGIFactory1(IID_PPV_ARGS(factory1.GetAddressOf()))) && factory1) {
        Microsoft::WRL::ComPtr<IDXGIFactory6> factory6;
        if (SUCCEEDED(factory1.As(&factory6)) && factory6) {
            for (int pass = 0; pass < 2; ++pass) {
                const bool requireActiveOutput = (pass == 0);
                for (UINT i = 0;; ++i) {
                    Microsoft::WRL::ComPtr<IDXGIAdapter1> adapter;
                    if (FAILED(factory6->EnumAdapterByGpuPreference(
                            i, DXGI_GPU_PREFERENCE_MINIMUM_POWER, IID_PPV_ARGS(adapter.GetAddressOf()))) ||
                        !adapter) {
                        break;
                    }
                    DXGI_ADAPTER_DESC1 desc{};
                    if (FAILED(adapter->GetDesc1(&desc))) continue;
                    if ((desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0 || desc.VendorId == 0x1414u) {
                        continue;
                    }
                    if (requireActiveOutput) {
                        Microsoft::WRL::ComPtr<IDXGIOutput> output;
                        if (FAILED(adapter->EnumOutputs(0, output.GetAddressOf())) || !output) {
                            continue;
                        }
                    }
                    const HRESULT hr = D3D11CreateDevice(
                        adapter.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr, flags,
                        featureLevels, numFeatureLevels, D3D11_SDK_VERSION,
                        outDevice, outFeatureLevel, outContext);
                    if (SUCCEEDED(hr) && *outDevice) {
                        return hr;
                    }
                }
            }
        }
    }

    // 2. 回退默认硬件适配器
    HRESULT hr = D3D11CreateDevice(
        nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags,
        featureLevels, numFeatureLevels, D3D11_SDK_VERSION,
        outDevice, outFeatureLevel, outContext);
    if (SUCCEEDED(hr) && *outDevice) {
        return hr;
    }

    // 3. 虚拟机/无硬件 GPU 回退 WARP 软件光栅化
    hr = D3D11CreateDevice(
        nullptr, D3D_DRIVER_TYPE_WARP, nullptr, flags,
        featureLevels, numFeatureLevels, D3D11_SDK_VERSION,
        outDevice, outFeatureLevel, outContext);
    if (SUCCEEDED(hr) && *outDevice && outUsedWarp) {
        *outUsedWarp = true;
    }
    return hr;
}

/// 冷路径清理 Direct2D RenderTarget 背后的 D2D 缓存与底层 DXGI/WDDM 闲置表面池
/// (兼容 Windows 10 1507+ 与 Windows 11；低版本系统安全静默降级为 no-op)
inline void trimD2DRenderTargetResources(ID2D1RenderTarget* renderTarget) noexcept {
    if (!renderTarget) return;
    try {
        Microsoft::WRL::ComPtr<ID2D1DeviceContext> dc;
        if (SUCCEEDED(renderTarget->QueryInterface(IID_PPV_ARGS(dc.GetAddressOf()))) && dc) {
            Microsoft::WRL::ComPtr<ID2D1Device> d2dDevice;
            dc->GetDevice(d2dDevice.GetAddressOf());
            if (d2dDevice) {
                d2dDevice->ClearResources(0);
                Microsoft::WRL::ComPtr<ID2D1Device2> d2dDevice2;
                if (SUCCEEDED(d2dDevice.As(&d2dDevice2)) && d2dDevice2) {
                    Microsoft::WRL::ComPtr<IDXGIDevice> dxgiDevice;
                    if (SUCCEEDED(d2dDevice2->GetDxgiDevice(dxgiDevice.GetAddressOf())) && dxgiDevice) {
                        Microsoft::WRL::ComPtr<IDXGIDevice3> dxgiDevice3;
                        if (SUCCEEDED(dxgiDevice.As(&dxgiDevice3)) && dxgiDevice3) {
                            dxgiDevice3->Trim();
                        }
                    }
                }
            }
        }
    } catch (...) {
        // 防御极端第三方显卡驱动异常，绝不中断冷路径清理流程
    }
}

/// 冷路径清理 D3D11 设备上下文管线状态并调用 IDXGIDevice3::Trim() 归还驱动暂存页
inline void trimD3D11DeviceResources(ID3D11Device* device, ID3D11DeviceContext* context = nullptr) noexcept {
    if (!device) return;
    try {
        if (context) {
            context->ClearState();
            context->Flush();
        }
        Microsoft::WRL::ComPtr<IDXGIDevice3> dxgiDevice3;
        if (SUCCEEDED(device->QueryInterface(IID_PPV_ARGS(dxgiDevice3.GetAddressOf()))) && dxgiDevice3) {
            dxgiDevice3->Trim();
        }
    } catch (...) {
        // 吞掉异常，确保设备释放流程 100% 可靠收尾
    }
}

}  // namespace tools3000::core::gpu

#endif  // TOOLS3000_CORE_UTILS_DXGI_MEMORY_TRIM_H
