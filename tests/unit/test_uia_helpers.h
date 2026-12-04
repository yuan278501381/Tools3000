#pragma once

// ─────────────────────────────────────────────────────────────────────────────
// test_uia_helpers.h — UI Automation 测试窗口与 COM STA 生命周期共享辅助夹具
// ─────────────────────────────────────────────────────────────────────────────

#include <windows.h>
#include <ole2.h>
#include <UIAutomation.h>

#include "core/accessibility/OverlayUiaProvider.h"

namespace tools3000::test_uia {

constexpr UINT WM_TOOLS3000_UIA_TEST_INVOKE = WM_APP + 0x4B1;

struct UiaTestSurface {
    HWND hwnd = nullptr;
    int invokeCount = 0;
};

inline LRESULT CALLBACK uiaTestSurfaceProc(HWND hwnd, UINT message, WPARAM wParam, LPARAM lParam) {
    auto* surface = reinterpret_cast<UiaTestSurface*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (message == WM_NCCREATE) {
        surface = static_cast<UiaTestSurface*>(reinterpret_cast<CREATESTRUCTW*>(lParam)->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(surface));
        if (surface) surface->hwnd = hwnd;
    }
    if (message == WM_GETOBJECT) {
        using namespace tools3000::core::accessibility;
        return respondToOverlayUiaGetObject(hwnd, wParam, lParam,
            {L"Tools3000.TestOverlay", L"Automated UI Automation test surface", OverlayUiaRole::Pane, true},
            {{L"Tools3000.TestOverlay.confirm", L"Confirm capture", L"Confirm the test capture",
              L"Enter", {40, 60, 220, 104}, true, true, OverlayUiaActionRole::Button,
              WM_TOOLS3000_UIA_TEST_INVOKE, 0}});
    }
    if (message == WM_TOOLS3000_UIA_TEST_INVOKE) {
        if (surface) ++surface->invokeCount;
        return 0;
    }
    if (message == WM_NCDESTROY) {
        tools3000::core::accessibility::disconnectOverlayUiaProvider(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    return DefWindowProcW(hwnd, message, wParam, lParam);
}

class UiaTestWindow final {
public:
    explicit UiaTestWindow(UiaTestSurface* surface) {
        static const ATOM atom = [] {
            WNDCLASSW windowClass{};
            windowClass.hInstance = GetModuleHandleW(nullptr);
            windowClass.lpszClassName = L"Tools3000.UiaProviderTestSurface";
            windowClass.lpfnWndProc = uiaTestSurfaceProc;
            return RegisterClassW(&windowClass);
        }();
        if (!atom && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return;
        hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, L"Tools3000.UiaProviderTestSurface",
            L"Tools3000 UIA test", WS_POPUP, 40, 60, 180, 44,
            nullptr, nullptr, GetModuleHandleW(nullptr), surface);
        if (hwnd) ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }

    ~UiaTestWindow() { if (hwnd && IsWindow(hwnd)) DestroyWindow(hwnd); }
    HWND hwnd = nullptr;
};

class CoApartment final {
public:
    CoApartment() : result(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED)) {}
    ~CoApartment() { if (SUCCEEDED(result)) CoUninitialize(); }
    HRESULT result;
};

} // namespace tools3000::test_uia

using tools3000::test_uia::WM_TOOLS3000_UIA_TEST_INVOKE;
using tools3000::test_uia::UiaTestSurface;
using tools3000::test_uia::UiaTestWindow;
using tools3000::test_uia::CoApartment;
