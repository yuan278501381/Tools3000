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
#include <wrl/client.h>

namespace tools3000::core::gpu {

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
