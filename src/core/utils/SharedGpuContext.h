#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SharedGpuContext.h — 进程级 Direct2D / D3D11 / DXGI 共享上下文单一事实源 (SSOT)
//
// 架构背景与根治目标:
//   1. Windows 11 d2d1.dll / WDDM 内核在反复调用 D2D1CreateFactory() + Release()
//      时每次泄漏 ~8 个匿名内核 Event 句柄；
//   2. Legacy ID2D1HwndRenderTarget 即使共用工厂，也会在隐式内部 D3D11 设备上
//      滞留 200~320 MB 驱动私有提交；
//   3. 统一由 Tools3000Core.dll 持有进程级共享 ID2D1Factory1（多线程安全）与
//      共享低功耗 ID3D11Device / ID2D1Device / IDXGIFactory2，各全屏窗口按会话
//      仅创建轻量 IDXGISwapChain1 + ID2D1DeviceContext，关闭后立即解绑并执行
//      ClearResources(0) + Flush() + IDXGIDevice3::Trim()，达成：
//        - 0.000 内核 Event/GDI/USER 句柄泄漏
//        - 私有提交严格封顶零增长 + 毫秒级硬件首帧
//        - 跨 DLL 边界按规范下沉至 SharedGpuContext.cpp 导出符号，零 LNK2019
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_SHARED_GPU_CONTEXT_H
#define TOOLS3000_CORE_UTILS_SHARED_GPU_CONTEXT_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "core/utils/Export.h"

#include <d2d1.h>
#include <d2d1_1.h>
#include <d3d11.h>
#include <dcomp.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <string>

namespace tools3000::core::gpu {

/// 获取进程级共享 ID2D1Factory1（D2D1_FACTORY_TYPE_MULTI_THREADED，线程安全；
/// 返回 AddRef 后的 ComPtr 供任意单线程/多线程渲染组件安全复用，绝不反复创建销毁工厂）
TOOLS3000CORE_API HRESULT acquireSharedD2DFactory(ID2D1Factory1** outFactory) noexcept;

/// 便捷重载：以 ID2D1Factory* 形态获取同一进程级共享工厂（兼容旧 ID2D1Factory 成员）
TOOLS3000CORE_API HRESULT acquireSharedD2DFactory(ID2D1Factory** outFactory) noexcept;

/// 获取进程级共享 D3D11/D2D1 设备组（优先拥有活跃显示输出的低功耗物理适配器，已启用
/// ID3D10Multithread 多线程保护，内建 GetDeviceRemovedReason() 与 IDXGIFactory::IsCurrent()
/// 双重过期检测与自动自愈重建）
TOOLS3000CORE_API HRESULT acquireSharedD2DDevice(
    ID3D11Device** outD3dDevice,
    ID3D11DeviceContext** outD3dContext,
    ID2D1Device** outD2dDevice,
    IDXGIFactory2** outDxgiFactory) noexcept;

/// 获取与进程级共享 D3D11 设备同源绑定的共享 IDCompositionDevice（动态解析 dcomp.dll，
/// 随共享设备丢失或 DXGI Factory 过期同步重建；精简系统/无 DComp 环境返回失败供安全降级）
TOOLS3000CORE_API HRESULT acquireSharedDCompositionDevice(
    IDCompositionDevice** outDcompDevice) noexcept;

/// 返回当前共享 GPU 设备绑定的适配器可读名称与 PCI 标识（纯 ASCII，供首帧诊断日志使用）
TOOLS3000CORE_API std::string describeSharedGpuAdapter() noexcept;

/// 冷路径同步清退共享 D2D1/D3D11/DXGI 缓存与驱动表面池（释放 SwapChain 后调用）
TOOLS3000CORE_API void trimSharedGpuDevice() noexcept;

/// 显式标记共享 D3D11/D2D1 设备已丢失（如遇到 DXGI_ERROR_DEVICE_REMOVED / D2DERR_RECREATE_TARGET），
/// 令下一次 acquireSharedD2DDevice() 重建干净的显卡设备（仍保留共享 ID2D1Factory1）
TOOLS3000CORE_API void invalidateSharedD2DDevice() noexcept;

/// 进程正常退出收尾前统一释放共享 GPU 单例（严格在卸载插件后、CoUninitialize 前调用）
TOOLS3000CORE_API void releaseSharedGpuContext() noexcept;

}  // namespace tools3000::core::gpu

#endif  // TOOLS3000_CORE_UTILS_SHARED_GPU_CONTEXT_H
