// ─────────────────────────────────────────────────────────────────────────────
// SharedGpuContext.cpp — 进程级 Direct2D / D3D11 / DXGI 共享上下文实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/SharedGpuContext.h"
#include "core/utils/DxgiMemoryTrim.h"

#include <d3d10.h>
#include <dxgi1_3.h>
#include <mutex>

namespace tools3000::core::gpu {
namespace {

using Microsoft::WRL::ComPtr;

struct SharedGpuState {
    std::mutex mutex;
    bool shuttingDown = false;
    ComPtr<ID2D1Factory1> d2dFactory;
    ComPtr<ID3D11Device> d3dDevice;
    ComPtr<ID3D11DeviceContext> d3dContext;
    ComPtr<ID2D1Device> d2dDevice;
    ComPtr<IDXGIFactory2> dxgiFactory;
    ComPtr<IDCompositionDevice> dcompDevice;
    std::string adapterDescription = "uninitialized";
    HMODULE dcompDll = nullptr;
    bool ownsDcompDll = false;
};

using FnDCompositionCreateDevice = HRESULT(WINAPI*)(IDXGIDevice*, REFIID, void**);

SharedGpuState& state() noexcept {
    static SharedGpuState* s_state = new SharedGpuState();
    return *s_state;
}

HRESULT ensureD2DFactoryLocked(SharedGpuState& st) noexcept {
    if (st.shuttingDown) {
        return E_ABORT;
    }
    if (st.d2dFactory) {
        return S_OK;
    }
    D2D1_FACTORY_OPTIONS opts{};
    opts.debugLevel = D2D1_DEBUG_LEVEL_NONE;
    return D2D1CreateFactory(
        D2D1_FACTORY_TYPE_MULTI_THREADED,
        __uuidof(ID2D1Factory1),
        &opts,
        reinterpret_cast<void**>(st.d2dFactory.ReleaseAndGetAddressOf()));
}

void resetD2DDeviceLocked(SharedGpuState& st) noexcept {
    if (st.dcompDevice) {
        (void)st.dcompDevice->Commit();
    }
    st.dcompDevice.Reset();
    if (st.d2dDevice) {
        st.d2dDevice->ClearResources(0);
    }
    if (st.d3dContext) {
        st.d3dContext->ClearState();
        st.d3dContext->Flush();
    }
    if (st.d3dDevice) {
        ComPtr<IDXGIDevice3> dxgi3;
        if (SUCCEEDED(st.d3dDevice.As(&dxgi3)) && dxgi3) {
            dxgi3->Trim();
        }
    }
    st.dxgiFactory.Reset();
    st.d2dDevice.Reset();
    st.d3dContext.Reset();
    st.d3dDevice.Reset();
    st.adapterDescription = "uninitialized";
}

HRESULT ensureD2DDeviceLocked(SharedGpuState& st) noexcept {
    const HRESULT hrFac = ensureD2DFactoryLocked(st);
    if (FAILED(hrFac) || !st.d2dFactory) {
        return FAILED(hrFac) ? hrFac : E_FAIL;
    }

    // 双重健康守卫：设备未移除 且 DXGI Factory 仍为当前显示拓扑（HDR 开关、分辨率/热插拔后 IsCurrent() 会变 FALSE）
    if (st.d3dDevice && st.d3dContext && st.d2dDevice && st.dxgiFactory) {
        if (st.d3dDevice->GetDeviceRemovedReason() == S_OK &&
            st.dxgiFactory->IsCurrent() != FALSE) {
            return S_OK;
        }
        resetD2DDeviceLocked(st);
    }

    constexpr D3D_FEATURE_LEVEL kFeatureLevels[] = {
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
        D3D_FEATURE_LEVEL_9_3,
        D3D_FEATURE_LEVEL_9_2,
        D3D_FEATURE_LEVEL_9_1,
    };

    ComPtr<ID3D11Device> d3d;
    ComPtr<ID3D11DeviceContext> d3dc;
    D3D_FEATURE_LEVEL fl{};
    bool usedWarp = false;
    HRESULT hr = createLowPowerD3D11Device(
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        kFeatureLevels,
        static_cast<UINT>(sizeof(kFeatureLevels) / sizeof(kFeatureLevels[0])),
        d3d.GetAddressOf(),
        &fl,
        d3dc.GetAddressOf(),
        &usedWarp);
    if (FAILED(hr) || !d3d || !d3dc) {
        return FAILED(hr) ? hr : E_FAIL;
    }

    // 启用 D3D11 设备多线程临界区保护，保障跨组件与延迟 Trim 绝对安全
    ComPtr<ID3D10Multithread> mt;
    if (SUCCEEDED(d3d.As(&mt)) && mt) {
        mt->SetMultithreadProtected(TRUE);
    }

    ComPtr<IDXGIDevice> dxgiDevice;
    hr = d3d.As(&dxgiDevice);
    if (FAILED(hr) || !dxgiDevice) {
        return FAILED(hr) ? hr : E_FAIL;
    }

    ComPtr<ID2D1Device> d2dDev;
    hr = st.d2dFactory->CreateDevice(dxgiDevice.Get(), d2dDev.GetAddressOf());
    if (FAILED(hr) || !d2dDev) {
        return FAILED(hr) ? hr : E_FAIL;
    }

    ComPtr<IDXGIAdapter> adapter;
    hr = dxgiDevice->GetAdapter(adapter.GetAddressOf());
    if (FAILED(hr) || !adapter) {
        return FAILED(hr) ? hr : E_FAIL;
    }

    ComPtr<IDXGIFactory2> dxgiFac;
    hr = adapter->GetParent(IID_PPV_ARGS(dxgiFac.GetAddressOf()));
    if (FAILED(hr) || !dxgiFac) {
        return FAILED(hr) ? hr : E_FAIL;
    }

    st.adapterDescription = describeDxgiAdapter(adapter.Get());
    if (usedWarp) {
        st.adapterDescription += " [WARP]";
    }
    st.d3dDevice = std::move(d3d);
    st.d3dContext = std::move(d3dc);
    st.d2dDevice = std::move(d2dDev);
    st.dxgiFactory = std::move(dxgiFac);
    return S_OK;
}

HRESULT ensureDCompositionDeviceLocked(SharedGpuState& st) noexcept {
    const HRESULT hrDev = ensureD2DDeviceLocked(st);
    if (FAILED(hrDev) || !st.d3dDevice) {
        return FAILED(hrDev) ? hrDev : E_FAIL;
    }
    if (st.dcompDevice) {
        return S_OK;
    }
    if (!st.dcompDll) {
        st.dcompDll = GetModuleHandleW(L"dcomp.dll");
        if (!st.dcompDll) {
            st.dcompDll = LoadLibraryW(L"dcomp.dll");
            st.ownsDcompDll = (st.dcompDll != nullptr);
        }
    }
    if (!st.dcompDll) {
        return HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND);
    }
    auto fnCreate = reinterpret_cast<FnDCompositionCreateDevice>(
        GetProcAddress(st.dcompDll, "DCompositionCreateDevice"));
    if (!fnCreate) {
        return HRESULT_FROM_WIN32(ERROR_PROC_NOT_FOUND);
    }
    ComPtr<IDXGIDevice> dxgiDevice;
    HRESULT hr = st.d3dDevice.As(&dxgiDevice);
    if (FAILED(hr) || !dxgiDevice) {
        return FAILED(hr) ? hr : E_FAIL;
    }
    ComPtr<IDCompositionDevice> dcomp;
    hr = fnCreate(dxgiDevice.Get(), __uuidof(IDCompositionDevice),
                  reinterpret_cast<void**>(dcomp.GetAddressOf()));
    if (FAILED(hr) || !dcomp) {
        return FAILED(hr) ? hr : E_FAIL;
    }
    st.dcompDevice = std::move(dcomp);
    return S_OK;
}

}  // namespace

HRESULT acquireSharedD2DFactory(ID2D1Factory1** outFactory) noexcept {
    if (!outFactory) return E_INVALIDARG;
    *outFactory = nullptr;
    try {
        auto& st = state();
        std::lock_guard<std::mutex> lock(st.mutex);
        const HRESULT hr = ensureD2DFactoryLocked(st);
        if (FAILED(hr) || !st.d2dFactory) {
            return FAILED(hr) ? hr : E_FAIL;
        }
        *outFactory = st.d2dFactory.Get();
        (*outFactory)->AddRef();
        return S_OK;
    } catch (...) {
        return E_FAIL;
    }
}

HRESULT acquireSharedD2DFactory(ID2D1Factory** outFactory) noexcept {
    if (!outFactory) return E_INVALIDARG;
    *outFactory = nullptr;
    ComPtr<ID2D1Factory1> fac1;
    const HRESULT hr = acquireSharedD2DFactory(fac1.GetAddressOf());
    if (FAILED(hr) || !fac1) {
        return FAILED(hr) ? hr : E_FAIL;
    }
    *outFactory = fac1.Detach();
    return S_OK;
}

HRESULT acquireSharedD2DDevice(
    ID3D11Device** outD3dDevice,
    ID3D11DeviceContext** outD3dContext,
    ID2D1Device** outD2dDevice,
    IDXGIFactory2** outDxgiFactory) noexcept {
    if (outD3dDevice) *outD3dDevice = nullptr;
    if (outD3dContext) *outD3dContext = nullptr;
    if (outD2dDevice) *outD2dDevice = nullptr;
    if (outDxgiFactory) *outDxgiFactory = nullptr;

    try {
        auto& st = state();
        std::lock_guard<std::mutex> lock(st.mutex);
        const HRESULT hr = ensureD2DDeviceLocked(st);
        if (FAILED(hr)) {
            return hr;
        }
        if (outD3dDevice) {
            *outD3dDevice = st.d3dDevice.Get();
            (*outD3dDevice)->AddRef();
        }
        if (outD3dContext) {
            *outD3dContext = st.d3dContext.Get();
            (*outD3dContext)->AddRef();
        }
        if (outD2dDevice) {
            *outD2dDevice = st.d2dDevice.Get();
            (*outD2dDevice)->AddRef();
        }
        if (outDxgiFactory) {
            *outDxgiFactory = st.dxgiFactory.Get();
            (*outDxgiFactory)->AddRef();
        }
        return S_OK;
    } catch (...) {
        return E_FAIL;
    }
}

HRESULT acquireSharedDCompositionDevice(IDCompositionDevice** outDcompDevice) noexcept {
    if (!outDcompDevice) return E_INVALIDARG;
    *outDcompDevice = nullptr;
    try {
        auto& st = state();
        std::lock_guard<std::mutex> lock(st.mutex);
        const HRESULT hr = ensureDCompositionDeviceLocked(st);
        if (FAILED(hr) || !st.dcompDevice) {
            return FAILED(hr) ? hr : E_FAIL;
        }
        *outDcompDevice = st.dcompDevice.Get();
        (*outDcompDevice)->AddRef();
        return S_OK;
    } catch (...) {
        return E_FAIL;
    }
}

std::string describeSharedGpuAdapter() noexcept {
    try {
        auto& st = state();
        std::lock_guard<std::mutex> lock(st.mutex);
        return st.adapterDescription;
    } catch (...) {
        return "unknown";
    }
}

void trimSharedGpuDevice() noexcept {
    try {
        ComPtr<ID2D1Device> d2dDev;
        ComPtr<ID3D11Device> d3dDev;
        ComPtr<ID3D11DeviceContext> d3dCtx;
        {
            auto& st = state();
            std::lock_guard<std::mutex> lock(st.mutex);
            if (st.shuttingDown) return;
            d2dDev = st.d2dDevice;
            d3dDev = st.d3dDevice;
            d3dCtx = st.d3dContext;
        }
        if (d2dDev) {
            d2dDev->ClearResources(0);
        }
        if (d3dCtx) {
            d3dCtx->ClearState();
            d3dCtx->Flush();
        }
        if (d3dDev) {
            ComPtr<IDXGIDevice3> dxgi3;
            if (SUCCEEDED(d3dDev.As(&dxgi3)) && dxgi3) {
                dxgi3->Trim();
            }
        }
    } catch (...) {
        // 防御异常驱动，确保冷路径清退绝不中断
    }
}

void invalidateSharedD2DDevice() noexcept {
    try {
        auto& st = state();
        std::lock_guard<std::mutex> lock(st.mutex);
        resetD2DDeviceLocked(st);
    } catch (...) {
    }
}

void releaseSharedGpuContext() noexcept {
    try {
        auto& st = state();
        std::lock_guard<std::mutex> lock(st.mutex);
        st.shuttingDown = true;
        resetD2DDeviceLocked(st);
        st.d2dFactory.Reset();
        if (st.ownsDcompDll && st.dcompDll) {
            FreeLibrary(st.dcompDll);
        }
        st.dcompDll = nullptr;
        st.ownsDcompDll = false;
    } catch (...) {
    }
}

}  // namespace tools3000::core::gpu
