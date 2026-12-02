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

namespace tools3000::core::gpu {

/// 轻量 2D 浮层专用：在混合双显（Intel UHD + NVIDIA/AMD 独显）笔记本上优先通过
/// IDXGIFactory6::EnumAdapterByGpuPreference(DXGI_GPU_PREFERENCE_MINIMUM_POWER) 绑定低功耗核显，
/// 杜绝画手势、开聚光灯等轻量 2D 操作无谓唤醒独显消耗电量与显存；老系统/虚拟机平滑回退默认硬件或 WARP。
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

    // 1. 尝试通过 IDXGIFactory6 选择低功耗物理适配器（跳过 Microsoft Basic Render Driver WARP）
    Microsoft::WRL::ComPtr<IDXGIFactory1> factory1;
    if (SUCCEEDED(CreateDXGIFactory1(IID_PPV_ARGS(factory1.GetAddressOf()))) && factory1) {
        Microsoft::WRL::ComPtr<IDXGIFactory6> factory6;
        if (SUCCEEDED(factory1.As(&factory6)) && factory6) {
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
