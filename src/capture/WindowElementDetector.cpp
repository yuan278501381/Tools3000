// ─────────────────────────────────────────────────────────────────────────────
// WindowElementDetector.cpp — 世界级截图自动捕捉窗口与控件引擎实现 (MECE 四维架构)
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/WindowElementDetector.h"
#include "capture/ElementHierarchyPolicy.h"
#include "capture/FrozenFrameEdgeSnap.h"

#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <ole2.h>
#include <oleacc.h>
#include <UIAutomation.h>
#include <dwmapi.h>
#include <oleauto.h>
#include <wrl/client.h>

#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cwctype>
#include <limits>
#include <unordered_set>

#ifndef DWMWA_WINDOW_CORNER_PREFERENCE
#define DWMWA_WINDOW_CORNER_PREFERENCE 33
#endif
#ifndef DWMWA_CLOAKED
#define DWMWA_CLOAKED 14
#endif

namespace tools3000::capture {

using Microsoft::WRL::ComPtr;

namespace {

constexpr int kMinCandidateEdgePx = kHierarchyMinCandidateEdgePx;
constexpr int kMaxUiaDepth = 28;
constexpr int kMaxParentWalkDepth = 36;
constexpr int kMaxAccHitTestSteps = 32;
constexpr int kMaxAccSameSizeStreak = 4;
constexpr int kMaxUiaChildrenPerNode = 160;
constexpr int kMaxUiaSiblingsInspected = 256;
constexpr int kUiaTimeBudgetMs = 55;
constexpr int kDirectProbeBudgetMs = 30;
constexpr UINT kWindowPingTimeoutMs = 30u;
constexpr int kMaxEmptyContainerRetries = 2;
constexpr int kMaxConsecutiveUiaSehExceptions = 3;
constexpr int kVisionTriggerMinW = 280;
constexpr int kVisionTriggerMinH = 200;

using AccessibleObjectFromWindowFn = HRESULT(WINAPI*)(HWND, DWORD, REFIID, void**);

// 静态 IAccessible IID 常量（零 oleacc.lib 静态链接依赖，原生兼容 x64/ARM64）
constexpr GUID kIidIAccessible = {
    0x618736e0, 0x3c3d, 0x11cf, {0x81, 0x0c, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71}
};

AccessibleObjectFromWindowFn resolveAccessibleObjectFromWindowFn() noexcept {
    static const AccessibleObjectFromWindowFn s_fn = []() noexcept -> AccessibleObjectFromWindowFn {
        HMODULE mod = GetModuleHandleW(L"oleacc.dll");
        if (!mod) {
            mod = LoadLibraryW(L"oleacc.dll");
        }
        if (!mod) return nullptr;
        return reinterpret_cast<AccessibleObjectFromWindowFn>(
            GetProcAddress(mod, "AccessibleObjectFromWindow"));
    }();
    return s_fn;
}

/// 绑定 FrozenSurfaceLease 的自定义 OpenCV MatAllocator（零像素拷贝 + 线程安全引用计数）
class FrozenLeaseMatAllocator final : public cv::MatAllocator {
public:
    static const FrozenLeaseMatAllocator* instance() noexcept {
        static const FrozenLeaseMatAllocator s_alloc;
        return &s_alloc;
    }

    cv::UMatData* allocate(
        int dims, const int* sizes, int type,
        void* data, size_t* step,
        cv::AccessFlag flags, cv::UMatUsageFlags usageFlags) const override {
        return cv::Mat::getStdAllocator()->allocate(dims, sizes, type, data, step, flags, usageFlags);
    }

    bool allocate(cv::UMatData* u, cv::AccessFlag accessFlags, cv::UMatUsageFlags usageFlags) const override {
        return cv::Mat::getStdAllocator()->allocate(u, accessFlags, usageFlags);
    }

    void deallocate(cv::UMatData* u) const override {
        if (!u) return;
        CV_Assert(u->urefcount == 0);
        CV_Assert(u->refcount == 0);
        // u->allocatorContext 持有 std::shared_ptr<FrozenSurfaceLease>；
        // delete u 时自动释放最后一份租约并安全 DeleteObject(HBITMAP)。
        delete u;
    }
};

// ─────────────────────────────────────────────────────────────────────────────
// 纯 C 风格 SEH 保护封装（不含任何需要 C++ 栈展开的局部对象，彻底杜绝 C2712）
// ─────────────────────────────────────────────────────────────────────────────

bool sehReleaseUnknown(IUnknown* ptr, DWORD* outCode = nullptr) noexcept {
    if (outCode) *outCode = 0;
    if (!ptr) return true;
    __try {
        ptr->Release();
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        return false;
    }
}

bool sehCoCreateUia(IUIAutomation** outUia, HRESULT* outHr, DWORD* outCode) noexcept {
    if (outUia) *outUia = nullptr;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!outUia) return true;
    __try {
        HRESULT hr = CoCreateInstance(
            __uuidof(CUIAutomation8), nullptr, CLSCTX_INPROC_SERVER,
            __uuidof(IUIAutomation), reinterpret_cast<void**>(outUia));
        if (FAILED(hr) || !*outUia) {
            hr = CoCreateInstance(
                __uuidof(CUIAutomation), nullptr, CLSCTX_INPROC_SERVER,
                __uuidof(IUIAutomation), reinterpret_cast<void**>(outUia));
        }
        if (outHr) *outHr = hr;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        *outUia = nullptr;
        return false;
    }
}

bool sehConfigureUia(
    IUIAutomation* uia,
    IUIAutomationTreeWalker** outWalker,
    IUIAutomationCacheRequest** outCacheReq,
    DWORD* outCode) noexcept {
    if (outWalker) *outWalker = nullptr;
    if (outCacheReq) *outCacheReq = nullptr;
    if (outCode) *outCode = 0;
    if (!uia || !outWalker || !outCacheReq) return true;
    IUIAutomation2* uia2 = nullptr;
    __try {
        if (SUCCEEDED(uia->QueryInterface(__uuidof(IUIAutomation2), reinterpret_cast<void**>(&uia2))) && uia2) {
            uia2->put_ConnectionTimeout(50);
            uia2->put_TransactionTimeout(80);
            uia2->Release();
            uia2 = nullptr;
        }
        uia->get_ControlViewWalker(outWalker);
        if (SUCCEEDED(uia->CreateCacheRequest(outCacheReq)) && *outCacheReq) {
            (*outCacheReq)->AddProperty(UIA_BoundingRectanglePropertyId);
            (*outCacheReq)->AddProperty(UIA_ControlTypePropertyId);
            (*outCacheReq)->AddProperty(UIA_NamePropertyId);
            (*outCacheReq)->AddProperty(UIA_IsOffscreenPropertyId);
            (*outCacheReq)->AddProperty(UIA_NativeWindowHandlePropertyId);
            (*outCacheReq)->AddProperty(UIA_ProcessIdPropertyId);
            (*outCacheReq)->put_TreeScope(TreeScope_Element);
        }
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (uia2) {
            sehReleaseUnknown(uia2);
        }
        return false;
    }
}

bool sehElementFromHandleBuildCache(
    IUIAutomation* uia, HWND hwnd, IUIAutomationCacheRequest* cacheReq,
    IUIAutomationElement** outEl, HRESULT* outHr, DWORD* outCode) noexcept {
    if (outEl) *outEl = nullptr;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!uia || !hwnd || !cacheReq || !outEl) return true;
    __try {
        const HRESULT hr = uia->ElementFromHandleBuildCache(reinterpret_cast<UIA_HWND>(hwnd), cacheReq, outEl);
        if (outHr) *outHr = hr;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        *outEl = nullptr;
        return false;
    }
}

bool sehElementFromPointBuildCache(
    IUIAutomation* uia, POINT pt, IUIAutomationCacheRequest* cacheReq,
    IUIAutomationElement** outEl, HRESULT* outHr, DWORD* outCode) noexcept {
    if (outEl) *outEl = nullptr;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!uia || !cacheReq || !outEl) return true;
    __try {
        const HRESULT hr = uia->ElementFromPointBuildCache(pt, cacheReq, outEl);
        if (outHr) *outHr = hr;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        *outEl = nullptr;
        return false;
    }
}

bool sehElementFromIAccessibleBuildCache(
    IUIAutomation* uia, IAccessible* acc, int childId, IUIAutomationCacheRequest* cacheReq,
    IUIAutomationElement** outEl, HRESULT* outHr, DWORD* outCode) noexcept {
    if (outEl) *outEl = nullptr;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!uia || !acc || !cacheReq || !outEl) return true;
    __try {
        const HRESULT hr = uia->ElementFromIAccessibleBuildCache(acc, childId, cacheReq, outEl);
        if (outHr) *outHr = hr;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        *outEl = nullptr;
        return false;
    }
}

bool sehGetParentBuildCache(
    IUIAutomationTreeWalker* walker, IUIAutomationElement* el, IUIAutomationCacheRequest* cacheReq,
    IUIAutomationElement** outParent, HRESULT* outHr, DWORD* outCode) noexcept {
    if (outParent) *outParent = nullptr;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!walker || !el || !cacheReq || !outParent) return true;
    __try {
        const HRESULT hr = walker->GetParentElementBuildCache(el, cacheReq, outParent);
        if (outHr) *outHr = hr;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        *outParent = nullptr;
        return false;
    }
}

bool sehGetFirstChildBuildCache(
    IUIAutomationTreeWalker* walker, IUIAutomationElement* parent, IUIAutomationCacheRequest* cacheReq,
    IUIAutomationElement** outChild, HRESULT* outHr, DWORD* outCode) noexcept {
    if (outChild) *outChild = nullptr;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!walker || !parent || !cacheReq || !outChild) return true;
    __try {
        const HRESULT hr = walker->GetFirstChildElementBuildCache(parent, cacheReq, outChild);
        if (outHr) *outHr = hr;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        *outChild = nullptr;
        return false;
    }
}

bool sehGetNextSiblingBuildCache(
    IUIAutomationTreeWalker* walker, IUIAutomationElement* current, IUIAutomationCacheRequest* cacheReq,
    IUIAutomationElement** outNext, HRESULT* outHr, DWORD* outCode) noexcept {
    if (outNext) *outNext = nullptr;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!walker || !current || !cacheReq || !outNext) return true;
    __try {
        const HRESULT hr = walker->GetNextSiblingElementBuildCache(current, cacheReq, outNext);
        if (outHr) *outHr = hr;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        *outNext = nullptr;
        return false;
    }
}

bool sehReadCachedElementProps(
    IUIAutomationElement* el, BOOL* outOffscreen, RECT* outRect, CONTROLTYPEID* outCtrlType,
    BSTR* outName, HRESULT* outRectHr, DWORD* outCode,
    UIA_HWND* outNativeHwnd = nullptr, int* outProcessId = nullptr) noexcept {
    if (outOffscreen) *outOffscreen = FALSE;
    if (outRect) *outRect = RECT{};
    if (outCtrlType) *outCtrlType = 0;
    if (outName) *outName = nullptr;
    if (outRectHr) *outRectHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (outNativeHwnd) *outNativeHwnd = nullptr;
    if (outProcessId) *outProcessId = 0;
    if (!el) return true;
    __try {
        if (outNativeHwnd) el->get_CachedNativeWindowHandle(outNativeHwnd);
        if (outProcessId) el->get_CachedProcessId(outProcessId);
        if (outOffscreen) el->get_CachedIsOffscreen(outOffscreen);
        if (outOffscreen && *outOffscreen) return true;
        if (outRect) {
            const HRESULT rhr = el->get_CachedBoundingRectangle(outRect);
            if (outRectHr) *outRectHr = rhr;
            if (FAILED(rhr)) return true;
        }
        if (outCtrlType) el->get_CachedControlType(outCtrlType);
        if (outName) el->get_CachedName(outName);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outRectHr) *outRectHr = E_FAIL;
        if (outName) *outName = nullptr;
        return false;
    }
}

bool sehAccessibleObjectFromWindow(
    AccessibleObjectFromWindowFn fn, HWND hwnd,
    IAccessible** outAcc, HRESULT* outHr, DWORD* outCode) noexcept {
    if (outAcc) *outAcc = nullptr;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!fn || !hwnd || !outAcc) return true;
    __try {
        void* raw = nullptr;
        const HRESULT hr = fn(hwnd, static_cast<DWORD>(OBJID_CLIENT), kIidIAccessible, &raw);
        if (outHr) *outHr = hr;
        if (SUCCEEDED(hr) && raw) *outAcc = static_cast<IAccessible*>(raw);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        *outAcc = nullptr;
        return false;
    }
}

bool sehAccHitTestStep(
    IAccessible* acc, LONG x, LONG y,
    IAccessible** outChildAcc, long* outChildId, bool* outIsDispatch,
    HRESULT* outHr, DWORD* outCode) noexcept {
    if (outChildAcc) *outChildAcc = nullptr;
    if (outChildId) *outChildId = CHILDID_SELF;
    if (outIsDispatch) *outIsDispatch = false;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!acc || !outChildAcc || !outChildId || !outIsDispatch) return true;
    VARIANT varChild;
    VariantInit(&varChild);
    __try {
        const HRESULT hr = acc->accHitTest(x, y, &varChild);
        if (outHr) *outHr = hr;
        if (SUCCEEDED(hr)) {
            if (varChild.vt == VT_DISPATCH && varChild.pdispVal) {
                void* rawAcc = nullptr;
                if (SUCCEEDED(varChild.pdispVal->QueryInterface(kIidIAccessible, &rawAcc)) && rawAcc) {
                    *outChildAcc = static_cast<IAccessible*>(rawAcc);
                    *outIsDispatch = true;
                }
            } else if (varChild.vt == VT_I4) {
                *outChildId = varChild.lVal;
            }
        }
        VariantClear(&varChild);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        *outChildAcc = nullptr;
        *outIsDispatch = false;
        return false;
    }
}

bool sehAccReadNodeInfo(
    IAccessible* acc, long childId, RECT* outRect, long* outRole,
    BSTR* outName, HRESULT* outLocHr, DWORD* outCode) noexcept {
    if (outRect) *outRect = RECT{};
    if (outRole) *outRole = 0;
    if (outName) *outName = nullptr;
    if (outLocHr) *outLocHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!acc) return true;
    VARIANT varSelf;
    VariantInit(&varSelf);
    varSelf.vt = VT_I4;
    varSelf.lVal = childId;
    VARIANT varRole;
    VariantInit(&varRole);
    __try {
        long lx = 0, ly = 0, lw = 0, lh = 0;
        const HRESULT lhr = acc->accLocation(&lx, &ly, &lw, &lh, varSelf);
        if (outLocHr) *outLocHr = lhr;
        if (SUCCEEDED(lhr) && outRect) {
            *outRect = RECT{lx, ly, lx + lw, ly + lh};
        }
        if (outRole && SUCCEEDED(acc->get_accRole(varSelf, &varRole))) {
            if (varRole.vt == VT_I4) *outRole = varRole.lVal;
            VariantClear(&varRole);
        }
        if (outName) acc->get_accName(varSelf, outName);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outLocHr) *outLocHr = E_FAIL;
        if (outName) *outName = nullptr;
        return false;
    }
}

bool sehAccGetParent(
    IAccessible* acc, IAccessible** outParentAcc, HRESULT* outHr, DWORD* outCode) noexcept {
    if (outParentAcc) *outParentAcc = nullptr;
    if (outHr) *outHr = E_FAIL;
    if (outCode) *outCode = 0;
    if (!acc || !outParentAcc) return true;
    IDispatch* disp = nullptr;
    __try {
        const HRESULT hr = acc->get_accParent(&disp);
        if (outHr) *outHr = hr;
        if (SUCCEEDED(hr) && disp) {
            void* rawAcc = nullptr;
            if (SUCCEEDED(disp->QueryInterface(kIidIAccessible, &rawAcc)) && rawAcc) {
                *outParentAcc = static_cast<IAccessible*>(rawAcc);
            }
            disp->Release();
            disp = nullptr;
        }
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (outCode) *outCode = GetExceptionCode();
        if (outHr) *outHr = E_FAIL;
        if (disp) sehReleaseUnknown(disp);
        *outParentAcc = nullptr;
        return false;
    }
}

/// 带 SEH 保护释毁的轻量 COM 托管指针（杜绝损坏代理对象在 Release 时触发 AV）
template <typename T>
class SehComPtr {
public:
    SehComPtr() noexcept = default;
    explicit SehComPtr(T* ptr) noexcept : m_ptr(ptr) {}
    ~SehComPtr() noexcept { reset(); }

    SehComPtr(const SehComPtr&) = delete;
    SehComPtr& operator=(const SehComPtr&) = delete;

    SehComPtr(SehComPtr&& other) noexcept : m_ptr(other.m_ptr) { other.m_ptr = nullptr; }
    SehComPtr& operator=(SehComPtr&& other) noexcept {
        if (this != &other) {
            reset();
            m_ptr = other.m_ptr;
            other.m_ptr = nullptr;
        }
        return *this;
    }

    void reset(T* ptr = nullptr) noexcept {
        if (m_ptr) {
            sehReleaseUnknown(m_ptr);
        }
        m_ptr = ptr;
    }

    T* get() const noexcept { return m_ptr; }
    explicit operator bool() const noexcept { return m_ptr != nullptr; }

private:
    T* m_ptr = nullptr;
};

// isGiantVirtualGridClassName / isGiantVirtualGridProcessName / isUnsafeDeepProbeCadOr3dProcessName
// 统一收敛于 ElementHierarchyPolicy.h 单一事实源 (SSOT)。

inline bool isUiLangZh() {
    return tools3000::core::UiI18n::getEffectiveLanguage() == tools3000::core::UiLanguage::ZhCN;
}

inline int rectWidth(const RECT& r) noexcept { return hierarchyRectWidth(r); }
inline int rectHeight(const RECT& r) noexcept { return hierarchyRectHeight(r); }
inline int64_t rectArea(const RECT& r) noexcept { return hierarchyRectArea(r); }
inline RECT clampRectToBounds(const RECT& rc, int maxW, int maxH) noexcept { return hierarchyClampRect(rc, maxW, maxH); }
inline bool isNearlySameRect(const RECT& a, const RECT& b, int tolPx = 3) noexcept {
    return hierarchyMaxEdgeDelta(a, b) <= tolPx;
}

bool isWindows11OrNewer() noexcept {
    static const bool cached = []() {
        using RtlGetVersionFn = LONG(WINAPI*)(PRTL_OSVERSIONINFOW);
        if (HMODULE ntdll = GetModuleHandleW(L"ntdll.dll")) {
            auto fn = reinterpret_cast<RtlGetVersionFn>(GetProcAddress(ntdll, "RtlGetVersion"));
            if (fn) {
                RTL_OSVERSIONINFOW info{};
                info.dwOSVersionInfoSize = sizeof(info);
                if (fn(&info) == 0) {
                    return info.dwMajorVersion > 10 ||
                           (info.dwMajorVersion == 10 && info.dwBuildNumber >= 22000);
                }
            }
        }
        return false;
    }();
    return cached;
}

std::wstring sanitizeLabelText(std::wstring text, std::size_t maxChars = 14) {
    std::wstring clean;
    clean.reserve(text.size());
    bool lastSpace = false;
    for (wchar_t ch : text) {
        if (ch < 0x20 || ch == 0x7F) {
            if (!lastSpace && !clean.empty()) {
                clean.push_back(L' ');
                lastSpace = true;
            }
            continue;
        }
        if (std::iswspace(ch)) {
            if (!lastSpace && !clean.empty()) {
                clean.push_back(L' ');
                lastSpace = true;
            }
        } else {
            clean.push_back(ch);
            lastSpace = false;
        }
    }
    while (!clean.empty() && clean.back() == L' ') clean.pop_back();
    if (clean.size() > maxChars) {
        clean = clean.substr(0, maxChars - 2) + L"...";
    }
    return clean;
}

bool isIgnoredTopLevelClass(const std::wstring& cls, HWND hwnd, const RECT& screenRect) {
    // 屏蔽常见无边框阴影宿主 / 透明气泡提示 / 输入法幽灵窗口，防止鼠标靠近窗口外缘误捕窗外空白
    if (cls.find(L"Shadow") != std::wstring::npos ||
        cls.find(L"DropShadow") != std::wstring::npos ||
        cls.find(L"tooltips_class") != std::wstring::npos) {
        return true;
    }
    if (cls == L"Chrome_WidgetWin_0") {
        // Chromium 无标题零交互隐藏辅助宿主常驻于后台或窗外
        wchar_t titleBuf[16] = {};
        if (GetWindowTextW(hwnd, titleBuf, 16) == 0) {
            const LONG_PTR style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            if ((style & WS_CAPTION) == 0 && (style & WS_THICKFRAME) == 0) {
                return true;
            }
        }
    }
    if (cls == L"Tools3000_CaptureOverlay" ||
        cls == L"Tools3000_ShortcutHintOverlay" ||
        cls == L"Progman" ||
        cls == L"WorkerW" ||
        cls == L"EdgeUiInputTopWndClass" ||
        cls == L"EdgeUiInputWndClass" ||
        cls == L"DummyDwmListenerWindow" ||
        cls == L"Shell_InputSwitchTopLevelWindow" ||
        cls == L"Internet Explorer_Hidden" ||
        cls == L"Shell_Dim" ||
        cls == L"Windows.UI.Core.CoreWindow") {
        // 仅放行真正可见且有标题或当前获焦的 CoreWindow（如开始菜单/搜索浮窗），跳过全屏无标题幽灵宿主
        if (cls == L"Windows.UI.Core.CoreWindow") {
            const int sw = GetSystemMetrics(SM_CXSCREEN);
            const int sh = GetSystemMetrics(SM_CYSCREEN);
            wchar_t titleBuf[32] = {};
            const bool hasTitle = GetWindowTextW(hwnd, titleBuf, 32) > 0;
            const bool fullCover = rectWidth(screenRect) >= sw && rectHeight(screenRect) >= sh;
            if (!hasTitle && fullCover && GetForegroundWindow() != hwnd) {
                return true;
            }
            return false;
        }
        return true;
    }
    return false;
}

int defaultPriorityForKind(DetectedCandidateKind kind) noexcept {
    return defaultPriorityForCandidateKind(kind);
}

std::wstring uiaControlTypeLabel(CONTROLTYPEID ctrlType, bool isZh) {
    switch (ctrlType) {
        case UIA_ButtonControlTypeId:
        case UIA_SplitButtonControlTypeId:
        case UIA_HyperlinkControlTypeId:
        case UIA_CheckBoxControlTypeId:
        case UIA_RadioButtonControlTypeId:
            return tools3000::core::trWCstrFor(isZh, L"按钮", L"Button");
        case UIA_EditControlTypeId:
            return tools3000::core::trWCstrFor(isZh, L"输入框", L"Input");
        case UIA_TextControlTypeId:
            return tools3000::core::trWCstrFor(isZh, L"文本", L"Label");
        case UIA_ComboBoxControlTypeId:
            return tools3000::core::trWCstrFor(isZh, L"下拉框", L"ComboBox");
        case UIA_ListControlTypeId:
        case UIA_ListItemControlTypeId:
        case UIA_DataGridControlTypeId:
        case UIA_DataItemControlTypeId:
        case UIA_TableControlTypeId:
            return tools3000::core::trWCstrFor(isZh, L"列表", L"List");
        case UIA_TreeControlTypeId:
        case UIA_TreeItemControlTypeId:
            return tools3000::core::trWCstrFor(isZh, L"树形控件", L"TreeView");
        case UIA_TabControlTypeId:
        case UIA_TabItemControlTypeId:
            return tools3000::core::trWCstrFor(isZh, L"选项卡", L"Tab");
        case UIA_ToolBarControlTypeId:
        case UIA_MenuBarControlTypeId:
        case UIA_StatusBarControlTypeId:
        case UIA_TitleBarControlTypeId:
        case UIA_HeaderControlTypeId:
            return tools3000::core::trWCstrFor(isZh, L"工具栏", L"Toolbar");
        case UIA_WindowControlTypeId:
            return tools3000::core::trWCstrFor(isZh, L"窗口", L"Window");
        case UIA_DocumentControlTypeId:
        case UIA_ImageControlTypeId:
        case UIA_PaneControlTypeId:
        case UIA_GroupControlTypeId:
        case UIA_MenuControlTypeId:
        case UIA_MenuItemControlTypeId:
        case UIA_CustomControlTypeId:
        default:
            return tools3000::core::trWCstrFor(isZh, L"控件", L"Control");
    }
}

CONTROLTYPEID mapMsaaRoleToUiaControlType(long role) noexcept {
    return static_cast<CONTROLTYPEID>(mapMsaaRoleIdToUiaControlType(role));
}

bool isSingleOverlayCoveringPoint(HWND overlayHwnd, POINT screenPt) noexcept {
    if (!overlayHwnd || !IsWindow(overlayHwnd) || !IsWindowVisible(overlayHwnd)) return false;
    const LONG_PTR exStyle = GetWindowLongPtrW(overlayHwnd, GWL_EXSTYLE);
    if ((exStyle & (WS_EX_LAYERED | WS_EX_TRANSPARENT)) == (WS_EX_LAYERED | WS_EX_TRANSPARENT)) return false;
    if ((exStyle & WS_EX_LAYERED) != 0) {
        BYTE alpha = 255;
        DWORD flags = 0;
        if (GetLayeredWindowAttributes(overlayHwnd, nullptr, &alpha, &flags) &&
            (flags & LWA_ALPHA) != 0 && alpha == 0) {
            return false;
        }
    }
    RECT rc{};
    return GetWindowRect(overlayHwnd, &rc) && (PtInRect(&rc, screenPt) != FALSE);
}

bool isBrowserOrElectronTopLevelClass(const std::wstring& cls) noexcept {
    return cls == L"Chrome_WidgetWin_1" || cls == L"MozillaWindowClass";
}

bool isWindowResponsiveFast(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd) || IsHungAppWindow(hwnd)) return false;
    DWORD_PTR result = 0;
    return SendMessageTimeoutW(
        hwnd, WM_NULL, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, kWindowPingTimeoutMs, &result) != 0;
}

inline bool isPointNearRect(const RECT& rc, POINT pt, LONG tolPx) noexcept {
    return isPointNearHierarchyRect(rc, pt, tolPx);
}

inline float cornerRadiusForUiaControl(const RECT& rc, CONTROLTYPEID ctrlType) noexcept {
    return resolveUiaControlCornerRadius(rc, static_cast<long>(ctrlType));
}

struct ProbedUiaNode {
    RECT screenRect{};
    CONTROLTYPEID controlType = 0;
    std::wstring name;
};

struct UiaCachedNode {
    SehComPtr<IUIAutomationElement> element;
    RECT screenRect{};
    CONTROLTYPEID controlType = 0;
    std::wstring name;
    bool childrenLoaded = false;
    int emptyRetryCount = 0;
    std::vector<std::unique_ptr<UiaCachedNode>> children;
};

} // namespace

bool isAnyCaptureOverlayCoveringPoint(const std::vector<HWND>& overlayHwnds, POINT screenPt) noexcept {
    for (HWND h : overlayHwnds) {
        if (isSingleOverlayCoveringPoint(h, screenPt)) {
            return true;
        }
    }
    if (HWND ptHwnd = WindowFromPoint(screenPt)) {
        HWND root = GetAncestor(ptHwnd, GA_ROOT);
        HWND target = (root && IsWindow(root)) ? root : ptHwnd;
        wchar_t clsBuf[64] = {};
        if (GetClassNameW(target, clsBuf, static_cast<int>(std::size(clsBuf))) > 0 &&
            wcscmp(clsBuf, L"Tools3000_CaptureOverlay") == 0 &&
            isSingleOverlayCoveringPoint(target, screenPt)) {
            return true;
        }
    }
    return false;
}

cv::Mat FrozenSurfaceLease::wrapAsManagedMat(std::shared_ptr<FrozenSurfaceLease> lease) {
    if (!lease || !lease->pixels || lease->width <= 0 || lease->height <= 0 || lease->stride <= 0) {
        return {};
    }
    cv::Mat mat(lease->height, lease->width, CV_8UC4, lease->pixels, static_cast<size_t>(lease->stride));
    auto* u = new cv::UMatData(FrozenLeaseMatAllocator::instance());
    u->data = u->origdata = static_cast<uchar*>(lease->pixels);
    u->size = static_cast<size_t>(lease->stride) * static_cast<size_t>(lease->height);
    u->flags = cv::UMatData::USER_ALLOCATED;
    u->refcount = 1;
    u->urefcount = 0;
    u->allocatorContext = std::move(lease);
    mat.u = u;
    return mat;
}

bool isGiantVirtualGridWindow(HWND hwnd, const std::wstring& className) {
    if (!className.empty() && isGiantVirtualGridClassName(className)) {
        return true;
    }
    if (!hwnd || !IsWindow(hwnd)) {
        return false;
    }
    if (className.empty()) {
        wchar_t clsBuf[96] = {};
        if (GetClassNameW(hwnd, clsBuf, static_cast<int>(std::size(clsBuf))) > 0 &&
            isGiantVirtualGridClassName(clsBuf)) {
            return true;
        }
    }
    const std::string procName = tools3000::core::WinUtils::getProcessNameFromWindow(hwnd);
    return isGiantVirtualGridProcessName(procName);
}

bool shouldSkipDeepAccessibilityProbeForWindow(HWND hwnd, const std::wstring& className) {
    if (!className.empty() && isGiantVirtualGridClassName(className)) {
        return true;
    }
    if (!hwnd || !IsWindow(hwnd)) {
        return false;
    }
    std::wstring resolvedClass = className;
    if (resolvedClass.empty()) {
        wchar_t clsBuf[96] = {};
        if (GetClassNameW(hwnd, clsBuf, static_cast<int>(std::size(clsBuf))) > 0) {
            resolvedClass = clsBuf;
            if (isGiantVirtualGridClassName(resolvedClass)) {
                return true;
            }
        }
    }
    const std::string procName = tools3000::core::WinUtils::getProcessNameFromWindow(hwnd);
    std::string fullPathUtf8;
    // 仅当进程名为 CAXA 历史短名 eb.exe 时按需补查完整路径确认 CAXA 目录，其余窗口 0 额外开销
    if (detail::equalsAsciiIgnoreCase(detail::extractExecutableLeafAscii(procName), "eb.exe")) {
        const std::wstring fullPathW = tools3000::core::WinUtils::getProcessPathFromWindow(hwnd);
        if (!fullPathW.empty()) {
            fullPathUtf8 = tools3000::core::WinUtils::wstringToUtf8(fullPathW);
        }
    }
    return shouldSkipDeepAccessibilityProbe(procName, resolvedClass, fullPathUtf8);
}

// ─────────────────────────────────────────────────────────────────────────────
// 纯函数实现（可独立进行 GoogleTest 高覆盖单测）
// ─────────────────────────────────────────────────────────────────────────────

double computeRectIoU(const RECT& a, const RECT& b) noexcept {
    return hierarchyComputeIoU(a, b);
}

std::vector<DetectedElementCandidate> normalizeDetectedHierarchy(
    std::vector<DetectedElementCandidate> rawCandidates,
    int screenWidth,
    int screenHeight,
    std::size_t maxLayers) {
    return normalizeElementHierarchyWithPolicy(
        std::move(rawCandidates), screenWidth, screenHeight, maxLayers);
}

bool detectVisualCardRegionAtPoint(
    const cv::Mat& frozenScreen,
    POINT localCursor,
    RECT boundingLimit,
    RECT& outCardRect) {
    if (frozenScreen.empty() || frozenScreen.cols < 40 || frozenScreen.rows < 40) return false;

    const RECT limit = clampRectToBounds(boundingLimit, frozenScreen.cols, frozenScreen.rows);
    const int limitW = rectWidth(limit);
    const int limitH = rectHeight(limit);
    if (limitW < kVisionTriggerMinW || limitH < kVisionTriggerMinH) return false;
    if (!PtInRect(&limit, localCursor)) return false;

    // 围绕光标截取最大 920x720 局部 ROI（严格限制在目标边界内，控制耗时 < 4ms）
    constexpr int kHalfRoiW = 460;
    constexpr int kHalfRoiH = 360;
    const int roiX0 = std::max<int>(limit.left, localCursor.x - kHalfRoiW);
    const int roiY0 = std::max<int>(limit.top, localCursor.y - kHalfRoiH);
    const int roiX1 = std::min<int>(limit.right, localCursor.x + kHalfRoiW);
    const int roiY1 = std::min<int>(limit.bottom, localCursor.y + kHalfRoiH);
    const int roiW = roiX1 - roiX0;
    const int roiH = roiY1 - roiY0;
    if (roiW < 64 || roiH < 64) return false;

    const cv::Mat roi = frozenScreen(cv::Rect(roiX0, roiY0, roiW, roiH));
    cv::Mat gray;
    if (roi.channels() == 4) {
        cv::cvtColor(roi, gray, cv::COLOR_BGRA2GRAY);
    } else if (roi.channels() == 3) {
        cv::cvtColor(roi, gray, cv::COLOR_BGR2GRAY);
    } else {
        gray = roi;
    }

    // 超大 ROI 降采样至 <= 480px，提速 4x 且抑制像素噪声
    double scale = 1.0;
    const int maxDim = std::max(roiW, roiH);
    cv::Mat workGray = gray;
    if (maxDim > 480) {
        scale = 480.0 / static_cast<double>(maxDim);
        cv::resize(gray, workGray, cv::Size(), scale, scale, cv::INTER_AREA);
    }

    cv::Mat blurred;
    cv::GaussianBlur(workGray, blurred, cv::Size(3, 3), 0.8);

    // 双通道边缘融合：标准低阈值 Canny + 闭合形态学连接 1~2px 圆角/抗锯齿断口
    cv::Mat edges;
    cv::Canny(blurred, edges, 28.0, 88.0, 3, true);
    const cv::Mat kernel = cv::getStructuringElement(cv::MORPH_RECT, cv::Size(3, 3));
    cv::morphologyEx(edges, edges, cv::MORPH_CLOSE, kernel);

    std::vector<std::vector<cv::Point>> contours;
    cv::findContours(edges, contours, cv::RETR_LIST, cv::CHAIN_APPROX_SIMPLE);
    if (contours.empty()) return false;

    const double curX = (localCursor.x - roiX0) * scale;
    const double curY = (localCursor.y - roiY0) * scale;
    const double limitAreaScaled = static_cast<double>(limitW) * static_cast<double>(limitH) * scale * scale;
    const double minSideScaled = std::max(14.0, 24.0 * scale);

    bool found = false;
    double bestArea = 1e18;
    cv::Rect bestBox{};

    // 边缘校验掩码：仅轻微 1px 膨胀用于四边连续性抽检（绝不用粗重 MORPH_CLOSE 把两个交叉控件硬粘成一个假矩形）
    cv::Mat edgeSupport;
    cv::dilate(edges, edgeSupport, kernel);

    auto verifyFourEdgesContinuous = [&](const cv::Rect& box) noexcept -> bool {
        if (box.width < 12 || box.height < 12) return false;
        const int x0 = std::clamp(box.x, 0, edgeSupport.cols - 1);
        const int y0 = std::clamp(box.y, 0, edgeSupport.rows - 1);
        const int x1 = std::clamp(box.x + box.width - 1, 0, edgeSupport.cols - 1);
        const int y1 = std::clamp(box.y + box.height - 1, 0, edgeSupport.rows - 1);
        const int insetX = (std::min)(3, box.width / 8);
        const int insetY = (std::min)(3, box.height / 8);

        int topHit = 0, botHit = 0, hSamples = 0;
        const int stepX = (std::max)(1, (x1 - x0) / 28);
        for (int x = x0 + insetX; x <= x1 - insetX; x += stepX) {
            ++hSamples;
            if (edgeSupport.at<uint8_t>(y0, x) > 0) ++topHit;
            if (edgeSupport.at<uint8_t>(y1, x) > 0) ++botHit;
        }

        int leftHit = 0, rightHit = 0, vSamples = 0;
        const int stepY = (std::max)(1, (y1 - y0) / 28);
        for (int y = y0 + insetY; y <= y1 - insetY; y += stepY) {
            ++vSamples;
            if (edgeSupport.at<uint8_t>(y, x0) > 0) ++leftHit;
            if (edgeSupport.at<uint8_t>(y, x1) > 0) ++rightHit;
        }
        if (hSamples < 4 || vSamples < 4) return false;

        // 上下左右四条边各自必须至少 68% 落在真实视觉边缘上，彻底杜绝两个交叉控件拼出虚构外接矩形
        return (topHit * 100 >= hSamples * 68) &&
               (botHit * 100 >= hSamples * 68) &&
               (leftHit * 100 >= vSamples * 68) &&
               (rightHit * 100 >= vSamples * 68);
    };

    for (const auto& contour : contours) {
        if (contour.size() < 4) continue;
        const cv::Rect box = cv::boundingRect(contour);
        if (box.width < minSideScaled || box.height < minSideScaled) continue;
        if (curX < box.x || curX > box.x + box.width || curY < box.y || curY > box.y + box.height) {
            continue;
        }

        const double boxArea = static_cast<double>(box.width) * static_cast<double>(box.height);
        if (boxArea >= limitAreaScaled * 0.82) continue; // 过接近整个容器无增量价值

        // 严苛矩形度与周长紧凑度校验（排除交叉 L 形/T 形组合轮廓与杂乱图标文字块）
        const double contourArea = std::abs(cv::contourArea(contour));
        if (contourArea <= 0.0) continue;
        const double rectangularity = contourArea / boxArea;
        if (rectangularity < 0.90) continue;

        const double perimeter = cv::arcLength(contour, true);
        const double expectedPerimeter = 2.0 * (box.width + box.height);
        if (perimeter <= 0.0 || perimeter > expectedPerimeter * 1.14) continue;

        if (!verifyFourEdgesContinuous(box)) continue;

        if (boxArea < bestArea) {
            bestArea = boxArea;
            bestBox = box;
            found = true;
        }
    }

    if (!found) return false;

    const double invScale = 1.0 / scale;
    RECT mapped{};
    mapped.left = roiX0 + static_cast<LONG>(std::lround(bestBox.x * invScale));
    mapped.top = roiY0 + static_cast<LONG>(std::lround(bestBox.y * invScale));
    mapped.right = roiX0 + static_cast<LONG>(std::lround((bestBox.x + bestBox.width) * invScale));
    mapped.bottom = roiY0 + static_cast<LONG>(std::lround((bestBox.y + bestBox.height) * invScale));
    mapped = clampRectToBounds(mapped, frozenScreen.cols, frozenScreen.rows);

    if (rectWidth(mapped) < 24 || rectHeight(mapped) < 24) return false;
    if (!PtInRect(&mapped, localCursor)) return false;

    outCardRect = mapped;
    return true;
}

// ─────────────────────────────────────────────────────────────────────────────
// WindowElementDetector 生命周期与会话管理
// ─────────────────────────────────────────────────────────────────────────────

WindowElementDetector::WindowElementDetector() = default;

WindowElementDetector::~WindowElementDetector() {
    {
        std::lock_guard<std::mutex> lock(m_workerMutex);
        m_shutdown = true;
        m_hasPendingRequest = false;
        m_clearCacheRequested = true;
    }
    m_workerCv.notify_all();
    if (m_workerThread.joinable()) {
        m_workerThread.join();
    }
}

void WindowElementDetector::ensureWorkerStarted() {
    std::lock_guard<std::mutex> lock(m_workerMutex);
    if (m_workerRunning) return;
    m_shutdown = false;
    m_workerRunning = true;
    m_workerThread = std::thread(&WindowElementDetector::workerLoop, this);
}

void WindowElementDetector::beginSession(
    HWND excludeOverlayHwnd,
    int virtualOriginX,
    int virtualOriginY,
    int screenWidth,
    int screenHeight,
    const cv::Mat* frozenScreen,
    std::shared_ptr<const FrozenSurfaceLease> frozenLease,
    const std::vector<HWND>& extraExcludeOverlayHwnds) {
    m_generation.fetch_add(1, std::memory_order_acq_rel);
    m_sessionId.fetch_add(1, std::memory_order_acq_rel);
    {
        std::lock_guard<std::mutex> lock(m_pointCacheMutex);
        m_pointCache.clear();
    }

    m_excludeHwnd = excludeOverlayHwnd;
    m_excludeOverlayHwnds.clear();
    if (excludeOverlayHwnd) m_excludeOverlayHwnds.push_back(excludeOverlayHwnd);
    for (HWND extra : extraExcludeOverlayHwnds) {
        if (extra && std::find(m_excludeOverlayHwnds.begin(), m_excludeOverlayHwnds.end(), extra) == m_excludeOverlayHwnds.end()) {
            m_excludeOverlayHwnds.push_back(extra);
        }
    }
    m_originX = virtualOriginX;
    m_originY = virtualOriginY;
    m_screenW = screenWidth;
    m_screenH = screenHeight;
    m_windows.clear();

    {
        std::lock_guard<std::mutex> lock(m_frozenMutex);
        m_frozenLease = std::move(frozenLease);
        if (frozenScreen && !frozenScreen->empty()) {
            // 仅当输入矩阵本身带有引用计数 UMatData 或显式 FrozenSurfaceLease 租约时执行零拷贝共享；
            // 外部裸指针包装的 cv::Mat 自动降级为深拷贝，彻底杜绝并发 UAF。
            if (frozenScreen->u != nullptr || m_frozenLease != nullptr) {
                m_frozenCopy = *frozenScreen;
            } else {
                m_frozenCopy = frozenScreen->clone();
            }
        } else {
            m_frozenCopy.release();
        }
    }
    {
        std::lock_guard<std::mutex> lock(m_resultMutex);
        m_hasReadyResult = false;
        m_readyResult = {};
    }
    {
        std::lock_guard<std::mutex> lock(m_workerMutex);
        m_hasPendingRequest = false;
        m_clearCacheRequested = true;
    }
    m_workerCv.notify_one();

    // 维度 1：单次预采集全桌面可见顶层窗口 Z-Order 拓扑快照（冻屏时刻窗口完全静止）
    const bool isZh = isUiLangZh();
    struct EnumCtx {
        const std::vector<HWND>* excludeHwnds;
        int originX;
        int originY;
        int screenW;
        int screenH;
        bool isZh;
        std::vector<WindowSnapshot>* out;
    } ctx{&m_excludeOverlayHwnds, virtualOriginX, virtualOriginY, screenWidth, screenHeight, isZh, &m_windows};

    EnumWindows([](HWND hwnd, LPARAM lParam) -> BOOL {
        auto* c = reinterpret_cast<EnumCtx*>(lParam);
        if (c->excludeHwnds &&
            std::find(c->excludeHwnds->begin(), c->excludeHwnds->end(), hwnd) != c->excludeHwnds->end()) {
            return TRUE;
        }
        if (IsIconic(hwnd) ||
            !tools3000::core::WinUtils::isWindowVisibleOnCurrentDesktop(hwnd)) {
            return TRUE;
        }

        // 跳过 DWM Cloaked（挂起 UWP / 非当前虚拟桌面窗）
        DWORD cloaked = 0;
        if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) && cloaked != 0) {
            return TRUE;
        }

        // 跳过全透明鼠标穿透层及 alpha == 0 的隐形幽灵窗
        const LONG_PTR exStyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ((exStyle & (WS_EX_LAYERED | WS_EX_TRANSPARENT)) == (WS_EX_LAYERED | WS_EX_TRANSPARENT)) {
            return TRUE;
        }
        if ((exStyle & WS_EX_LAYERED) != 0) {
            BYTE alpha = 255;
            DWORD flags = 0;
            if (GetLayeredWindowAttributes(hwnd, nullptr, &alpha, &flags) &&
                (flags & LWA_ALPHA) != 0 && alpha == 0) {
                return TRUE;
            }
        }

        RECT frameScreen{};
        if (FAILED(DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &frameScreen, sizeof(frameScreen)))) {
            if (!GetWindowRect(hwnd, &frameScreen)) return TRUE;
        }
        if (rectWidth(frameScreen) <= kMinCandidateEdgePx || rectHeight(frameScreen) <= kMinCandidateEdgePx) {
            return TRUE;
        }

        wchar_t clsBuf[96] = {};
        GetClassNameW(hwnd, clsBuf, 96);
        std::wstring cls(clsBuf);
        if (isIgnoredTopLevelClass(cls, hwnd, frameScreen)) {
            return TRUE;
        }

        WindowSnapshot snap;
        snap.hwnd = hwnd;
        snap.screenFrameRect = frameScreen;
        snap.className = std::move(cls);
        snap.isTaskbar = (snap.className == L"Shell_TrayWnd" || snap.className == L"Shell_SecondaryTrayWnd");
        snap.isBrowserOrElectron = isBrowserOrElectronTopLevelClass(snap.className);
        snap.skipDeepUia = shouldSkipDeepAccessibilityProbeForWindow(hwnd, snap.className);
        if (snap.skipDeepUia) {
            LOG_DEBUG("WindowElementDetector: safe-downgrade deep UIA/MSAA/child-HWND probe for window class='{}'",
                      tools3000::core::WinUtils::wstringToUtf8(snap.className));
        }

        RECT localFrame{
            frameScreen.left - c->originX,
            frameScreen.top - c->originY,
            frameScreen.right - c->originX,
            frameScreen.bottom - c->originY
        };
        if (c->screenW > 0 && c->screenH > 0) {
            localFrame = clampRectToBounds(localFrame, c->screenW, c->screenH);
        }
        if (rectWidth(localFrame) <= kMinCandidateEdgePx || rectHeight(localFrame) <= kMinCandidateEdgePx) {
            return TRUE;
        }
        snap.localFrameRect = localFrame;

        wchar_t titleBuf[128] = {};
        GetWindowTextW(hwnd, titleBuf, 128);
        snap.title = sanitizeLabelText(titleBuf, 14);
        snap.frameCornerRadius = detectWindowCornerRadius(hwnd, frameScreen, snap.isTaskbar);

        const std::wstring frameType = snap.isTaskbar
            ? tools3000::core::trWCstrFor(c->isZh, L"工具栏", L"Toolbar")
            : tools3000::core::trWCstrFor(c->isZh, L"窗口", L"Window");
        snap.frameDescription = formatCandidateDesc(frameType, snap.title, snap.localFrameRect);

        // 采集精确内容客户区（剔除标题栏与外框，差值 > 6px 才作为独立层级）
        RECT clientRc{};
        if (!snap.isTaskbar && GetClientRect(hwnd, &clientRc) &&
            rectWidth(clientRc) > kMinCandidateEdgePx && rectHeight(clientRc) > kMinCandidateEdgePx) {
            POINT tl{clientRc.left, clientRc.top};
            POINT br{clientRc.right, clientRc.bottom};
            if (ClientToScreen(hwnd, &tl) && ClientToScreen(hwnd, &br)) {
                RECT localClient{
                    std::max(localFrame.left, tl.x - c->originX),
                    std::max(localFrame.top, tl.y - c->originY),
                    std::min(localFrame.right, br.x - c->originX),
                    std::min(localFrame.bottom, br.y - c->originY)
                };
                if (rectWidth(localClient) > kMinCandidateEdgePx &&
                    rectHeight(localClient) > kMinCandidateEdgePx &&
                    !isNearlySameRect(localClient, localFrame, 6)) {
                    snap.hasDistinctClient = true;
                    snap.localClientRect = localClient;
                    snap.clientDescription = formatCandidateDesc(
                        tools3000::core::trWCstrFor(c->isZh, L"控件", L"Control"),
                        snap.title,
                        localClient);
                }
            }
        }

        c->out->push_back(std::move(snap));
        return TRUE;
    }, reinterpret_cast<LPARAM>(&ctx));
}

void WindowElementDetector::endSession() {
    m_generation.fetch_add(1, std::memory_order_acq_rel);
    m_sessionId.fetch_add(1, std::memory_order_acq_rel);
    m_excludeHwnd = nullptr;
    m_excludeOverlayHwnds.clear();
    m_windows.clear();
    {
        std::lock_guard<std::mutex> lock(m_pointCacheMutex);
        m_pointCache.clear();
    }
    {
        std::lock_guard<std::mutex> lock(m_frozenMutex);
        m_frozenCopy.release();
        m_frozenLease.reset();
    }
    {
        std::lock_guard<std::mutex> lock(m_resultMutex);
        m_hasReadyResult = false;
        m_readyResult = {};
    }
    {
        std::lock_guard<std::mutex> lock(m_workerMutex);
        m_hasPendingRequest = false;
        m_clearCacheRequested = true;
    }
    m_workerCv.notify_one();
}

// ─────────────────────────────────────────────────────────────────────────────
// 维度 1：零卡顿同步命中查询（含懒扫描深层子 HWND）
// ─────────────────────────────────────────────────────────────────────────────

void WindowElementDetector::scanChildHwndsForWindow(WindowSnapshot& win) {
    if (win.childrenScanned || !win.hwnd || !IsWindow(win.hwnd)) return;
    win.childrenScanned = true;
    if (win.skipDeepUia) {
        return;
    }

    const bool isZh = isUiLangZh();
    struct ChildCtx {
        int originX;
        int originY;
        RECT parentLocal;
        bool isZh;
        std::vector<CachedChildHwnd>* out;
        std::vector<BrowserContentChild>* browserOut;
    } ctx{m_originX, m_originY, win.localFrameRect, isZh, &win.children, &win.browserContentChildren};

    EnumChildWindows(win.hwnd, [](HWND child, LPARAM lParam) -> BOOL {
        auto* c = reinterpret_cast<ChildCtx*>(lParam);
        if (c->out->size() >= 180) return FALSE; // 熔断保护，防止老式 MDI 子窗数量爆炸
        if (!IsWindowVisible(child)) return TRUE;

        RECT rc{};
        if (!GetWindowRect(child, &rc)) return TRUE;
        RECT local{
            std::max(c->parentLocal.left, rc.left - c->originX),
            std::max(c->parentLocal.top, rc.top - c->originY),
            std::min(c->parentLocal.right, rc.right - c->originX),
            std::min(c->parentLocal.bottom, rc.bottom - c->originY)
        };
        if (rectWidth(local) <= kMinCandidateEdgePx || rectHeight(local) <= kMinCandidateEdgePx) {
            return TRUE;
        }

        wchar_t clsBuf[64] = {};
        GetClassNameW(child, clsBuf, 64);
        if (isPreferredBrowserContentChildClass(clsBuf) && c->browserOut->size() < 16) {
            c->browserOut->push_back(BrowserContentChild{child, local});
        }

        const LONG_PTR exStyle = GetWindowLongPtrW(child, GWL_EXSTYLE);
        if ((exStyle & WS_EX_TRANSPARENT) != 0) return TRUE;

        wchar_t titleBuf[64] = {};
        GetWindowTextW(child, titleBuf, 64);

        CachedChildHwnd entry;
        entry.hwnd = child;
        entry.localRect = local;
        entry.className = clsBuf;
        const std::wstring typeLabel = classifyWin32ClassName(clsBuf, false, c->isZh);
        entry.description = formatCandidateDesc(typeLabel, sanitizeLabelText(titleBuf, 12), local);
        entry.cornerRadius = (std::min(rectWidth(local), rectHeight(local)) <= 64) ? 4.0f : 5.0f;
        c->out->push_back(std::move(entry));
        return TRUE;
    }, reinterpret_cast<LPARAM>(&ctx));
}

std::vector<DetectedElementCandidate> WindowElementDetector::querySync(POINT screenPt, HWND* outTopHwnd) {
    if (outTopHwnd) *outTopHwnd = nullptr;
    const POINT localPt{screenPt.x - m_originX, screenPt.y - m_originY};
    std::vector<DetectedElementCandidate> raw;
    raw.reserve(12);

    // 1. 按预采集 Z-Order 顺序 O(N) 命中光标下的最顶层真实可见窗口
    WindowSnapshot* hitWin = nullptr;
    for (auto& win : m_windows) {
        if (PtInRect(&win.localFrameRect, localPt)) {
            hitWin = &win;
            break;
        }
    }

    if (hitWin) {
        if (outTopHwnd) *outTopHwnd = hitWin->hwnd;

        // 懒扫描该窗口下的深层可见子 HWND（每窗口整个会话只扫 1 次）
        scanChildHwndsForWindow(*hitWin);
        for (const auto& child : hitWin->children) {
            if (PtInRect(&child.localRect, localPt)) {
                // #488 跳过与顶层窗口外框像素级重合的 XAML/D3D 宿主桥接子窗（如 DesktopWindowContentBridge），
                // 避免其覆盖真正的 WindowFrame 身份、DWM 精确外框圆角与整窗外缘磁性吸附锚点。
                if (isNearlySameRect(child.localRect, hitWin->localFrameRect, kHierarchyNearSameEdgeTolPx)) {
                    continue;
                }
                DetectedElementCandidate cand;
                cand.rect = child.localRect;
                cand.description = child.description;
                cand.cornerRadius = child.cornerRadius;
                cand.kind = DetectedCandidateKind::Win32Child;
                cand.zPriority = defaultPriorityForKind(cand.kind);
                raw.push_back(std::move(cand));
            }
        }

        // 窗口内容客户区
        if (hitWin->hasDistinctClient && PtInRect(&hitWin->localClientRect, localPt)) {
            DetectedElementCandidate cand;
            cand.rect = hitWin->localClientRect;
            cand.description = hitWin->clientDescription;
            cand.cornerRadius = 0.0f;
            cand.kind = DetectedCandidateKind::WindowClient;
            cand.zPriority = defaultPriorityForKind(cand.kind);
            cand.isContainerFallback = true;
            raw.push_back(std::move(cand));
        }

        // 顶层窗口外框
        {
            DetectedElementCandidate cand;
            cand.rect = hitWin->localFrameRect;
            cand.description = hitWin->frameDescription;
            cand.cornerRadius = hitWin->frameCornerRadius;
            cand.kind = DetectedCandidateKind::WindowFrame;
            cand.zPriority = defaultPriorityForKind(cand.kind);
            cand.isContainerFallback = true;
            raw.push_back(std::move(cand));
        }
    } else {
        // #488 机制 B：Win11 极薄边框 4 DIP 外扩阴影宽容吸附（排除桌面与任务栏）
        // 当光标未落入任何顶层窗口精确矩形内（原本会掉回整个显示器）时，顺次检查是否落在某顶层可见窗口
        // 外扩 kWindowFrameOuterSlopDip（按光标所在显示器物理 DPI 缩放）的细窄阴影带内；
        // 若命中则直接附加该窗口的 WindowFrame 作为优先候选，防止鼠标贴边偏出 1~3px 瞬间丢失整窗框选。
        const float monitorDpiScale = tools3000::core::dpi::scaleAtPoint(screenPt);
        WindowSnapshot* outerSlopWin = nullptr;
        int bestOuterDist = (std::numeric_limits<int>::max)();
        for (auto& win : m_windows) {
            if (!isEligibleForWindowFrameOuterSlop(win.isTaskbar, win.className)) {
                continue;
            }
            if (!isPointInWindowFrameOuterSlop(win.localFrameRect, localPt, monitorDpiScale)) {
                continue;
            }
            const int dist = distanceOutsideHierarchyRectPx(win.localFrameRect, localPt);
            if (dist < bestOuterDist) {
                bestOuterDist = dist;
                outerSlopWin = &win;
            }
        }
        if (outerSlopWin) {
            if (outTopHwnd) *outTopHwnd = outerSlopWin->hwnd;
            DetectedElementCandidate cand;
            cand.rect = outerSlopWin->localFrameRect;
            cand.description = outerSlopWin->frameDescription;
            cand.cornerRadius = outerSlopWin->frameCornerRadius;
            cand.kind = DetectedCandidateKind::WindowFrame;
            cand.zPriority = defaultPriorityForKind(cand.kind);
            cand.isContainerFallback = true;
            raw.push_back(std::move(cand));
            LOG_DEBUG("WindowElementDetector: outer-slop snap matched WindowFrame class='{}' distPx={} dpiScale={:.2f}",
                      tools3000::core::WinUtils::wstringToUtf8(outerSlopWin->className),
                      bestOuterDist,
                      monitorDpiScale);
        }
    }

    // 2. 追加光标所在的单块显示器
    const bool isZh = isUiLangZh();
    if (HMONITOR hMon = MonitorFromPoint(screenPt, MONITOR_DEFAULTTONEAREST)) {
        MONITORINFO mi{sizeof(mi)};
        if (GetMonitorInfoW(hMon, &mi)) {
            RECT monRc{
                mi.rcMonitor.left - m_originX,
                mi.rcMonitor.top - m_originY,
                mi.rcMonitor.right - m_originX,
                mi.rcMonitor.bottom - m_originY
            };
            DetectedElementCandidate cand;
            cand.rect = monRc;
            cand.description =
                std::wstring(tools3000::core::trWCstrFor(isZh, L"屏幕 (", L"Display (")) +
                std::to_wstring(rectWidth(monRc)) + L"x" + std::to_wstring(rectHeight(monRc)) + L")";
            cand.cornerRadius = 0.0f;
            cand.kind = DetectedCandidateKind::MonitorDisplay;
            cand.zPriority = defaultPriorityForKind(cand.kind);
            cand.isContainerFallback = true;
            raw.push_back(std::move(cand));
        }
    }

    // 3. 兜底虚拟全屏
    if (raw.empty() && m_screenW > 0 && m_screenH > 0) {
        DetectedElementCandidate cand;
        cand.rect = RECT{0, 0, m_screenW, m_screenH};
        cand.description =
            std::wstring(tools3000::core::trWCstrFor(isZh, L"全屏 (", L"Full Screen (")) +
            std::to_wstring(m_screenW) + L"x" + std::to_wstring(m_screenH) + L")";
        cand.cornerRadius = 0.0f;
        cand.kind = DetectedCandidateKind::VirtualDesktop;
        cand.zPriority = defaultPriorityForKind(cand.kind);
        cand.isContainerFallback = true;
        raw.push_back(std::move(cand));
    }

    return normalizeDetectedHierarchy(std::move(raw), m_screenW, m_screenH);
}

// ─────────────────────────────────────────────────────────────────────────────
// 维度 2 + 维度 3：后台异步懒缓存空间剪枝 UIA + 视觉卡片补全
// ─────────────────────────────────────────────────────────────────────────────

uint64_t WindowElementDetector::requestAsyncRefine(
    HWND notifyHwnd,
    POINT screenPt,
    HWND topHwnd,
    const std::vector<DetectedElementCandidate>& baseSyncCandidates) {
    ensureWorkerStarted();
    const uint64_t gen = m_generation.fetch_add(1, std::memory_order_acq_rel) + 1;

    RECT topLocalBounds{0, 0, m_screenW, m_screenH};
    HWND preferredEntryHwnd = nullptr;
    bool skipDeepUia = false;
    bool isBrowserOrElectron = false;
    bool foundSnapshot = false;
    const POINT localPt{screenPt.x - m_originX, screenPt.y - m_originY};
    for (const auto& win : m_windows) {
        if (win.hwnd == topHwnd) {
            topLocalBounds = win.localFrameRect;
            skipDeepUia = win.skipDeepUia || (PtInRect(&win.localFrameRect, localPt) == FALSE);
            isBrowserOrElectron = win.isBrowserOrElectron;
            foundSnapshot = true;
            int64_t bestEntryArea = INT64_MAX;
            for (const auto& contentChild : win.browserContentChildren) {
                if (!contentChild.hwnd || !PtInRect(&contentChild.localRect, localPt)) continue;
                const int64_t area = rectArea(contentChild.localRect);
                if (area > 0 && area < bestEntryArea) {
                    bestEntryArea = area;
                    preferredEntryHwnd = contentChild.hwnd;
                }
            }
            break;
        }
    }
    if (!foundSnapshot && topHwnd) {
        skipDeepUia = shouldSkipDeepAccessibilityProbeForWindow(topHwnd);
        wchar_t clsBuf[64] = {};
        if (GetClassNameW(topHwnd, clsBuf, static_cast<int>(std::size(clsBuf))) > 0) {
            isBrowserOrElectron = isBrowserOrElectronTopLevelClass(clsBuf);
        }
    }

    {
        std::lock_guard<std::mutex> lock(m_workerMutex);
        m_pendingRequest.generation = gen;
        m_pendingRequest.sessionId = m_sessionId.load(std::memory_order_acquire);
        m_pendingRequest.notifyHwnd = notifyHwnd;
        m_pendingRequest.excludeOverlayHwnd = m_excludeHwnd;
        m_pendingRequest.excludeOverlayHwnds = m_excludeOverlayHwnds;
        m_pendingRequest.topHwnd = topHwnd;
        m_pendingRequest.preferredEntryHwnd = preferredEntryHwnd;
        m_pendingRequest.screenPt = screenPt;
        m_pendingRequest.originX = m_originX;
        m_pendingRequest.originY = m_originY;
        m_pendingRequest.screenW = m_screenW;
        m_pendingRequest.screenH = m_screenH;
        m_pendingRequest.topLocalBounds = topLocalBounds;
        m_pendingRequest.skipDeepUia = skipDeepUia;
        m_pendingRequest.enableFrozenEdgeSnap = (preferredEntryHwnd != nullptr) || isBrowserOrElectron;
        m_pendingRequest.baseSyncCandidates = baseSyncCandidates;
        m_hasPendingRequest = true;
    }
    m_workerCv.notify_one();
    return gen;
}

bool WindowElementDetector::consumeRefinedResult(AsyncRefinedHierarchyResult& outResult) {
    std::lock_guard<std::mutex> lock(m_resultMutex);
    if (!m_hasReadyResult) return false;
    m_hasReadyResult = false;
    if (m_readyResult.generation != m_generation.load(std::memory_order_acquire)) {
        return false;
    }
    outResult = std::move(m_readyResult);
    return !outResult.candidates.empty();
}

bool WindowElementDetector::lookupFrozenPointCache(
    HWND topHwnd,
    POINT screenPt,
    std::vector<DetectedElementCandidate>& outCandidates) {
    std::lock_guard<std::mutex> lock(m_pointCacheMutex);
    return m_pointCache.lookup(reinterpret_cast<std::uintptr_t>(topHwnd), screenPt, outCandidates);
}

void WindowElementDetector::workerLoop() {
    HRESULT hrCom = E_FAIL;
    try {
        hrCom = CoInitializeEx(nullptr, COINIT_MULTITHREADED);

        SehComPtr<IUIAutomation> uia;
        SehComPtr<IUIAutomationTreeWalker> controlWalker;
        SehComPtr<IUIAutomationCacheRequest> childCacheReq;

        int consecutiveUiaSehExceptions = 0;
        bool uiaCircuitBroken = false;
        std::unordered_set<HWND> faultedHwnds;

        auto recordUiaSehFault = [&](const char* opName, DWORD excCode, HWND faultHwnd) {
            ++consecutiveUiaSehExceptions;
            if (faultHwnd) {
                faultedHwnds.insert(faultHwnd);
            }
            LOG_WARN("WindowElementDetector: UIA SEH exception in {} (code=0x{:08X}, consecutive={})",
                     opName, static_cast<unsigned>(excCode), consecutiveUiaSehExceptions);
            if (consecutiveUiaSehExceptions >= kMaxConsecutiveUiaSehExceptions && !uiaCircuitBroken) {
                uiaCircuitBroken = true;
                LOG_ERROR("WindowElementDetector: UIA circuit breaker tripped after {} consecutive SEH exceptions",
                          consecutiveUiaSehExceptions);
            }
        };

        if (SUCCEEDED(hrCom) || hrCom == RPC_E_CHANGED_MODE) {
            IUIAutomation* rawUia = nullptr;
            HRESULT hrUia = E_FAIL;
            DWORD excCode = 0;
            if (!sehCoCreateUia(&rawUia, &hrUia, &excCode)) {
                recordUiaSehFault("CoCreateUia", excCode, nullptr);
            } else if (SUCCEEDED(hrUia) && rawUia) {
                uia.reset(rawUia);
                IUIAutomationTreeWalker* rawWalker = nullptr;
                IUIAutomationCacheRequest* rawCacheReq = nullptr;
                if (!sehConfigureUia(uia.get(), &rawWalker, &rawCacheReq, &excCode)) {
                    recordUiaSehFault("ConfigureUia", excCode, nullptr);
                    if (rawWalker) sehReleaseUnknown(rawWalker);
                    if (rawCacheReq) sehReleaseUnknown(rawCacheReq);
                } else {
                    controlWalker.reset(rawWalker);
                    childCacheReq.reset(rawCacheReq);
                }
            }
        }

        // 会话级懒缓存 UIA 树与 MSAA 不可用窗口缓存（完全属于本后台线程，零跨线程 COM 调用）
        std::unordered_map<HWND, std::unique_ptr<UiaCachedNode>> uiaTreeCache;
        std::unordered_set<HWND> msaaUnsupportedHwnds;
        const AccessibleObjectFromWindowFn accFromWindowFn = resolveAccessibleObjectFromWindowFn();
        const DWORD currentPid = GetCurrentProcessId();
        const HWND desktopHwnd = GetDesktopWindow();

        auto elapsedSince = [](std::chrono::steady_clock::time_point startClock) noexcept -> int64_t {
            return std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - startClock).count();
        };

        auto collectParentChainFromUiaLeaf = [&](SehComPtr<IUIAutomationElement> cur,
                                                 const AsyncRequest& req,
                                                 const RECT& topScreenBounds,
                                                 std::chrono::steady_clock::time_point startClock,
                                                 int budgetMs,
                                                 bool& outFaulted,
                                                 std::vector<ProbedUiaNode>& outChain) -> bool {
            if (!cur || !controlWalker || !childCacheReq || uiaCircuitBroken) return false;
            outChain.clear();

            for (int step = 0; cur && step < kMaxParentWalkDepth; ++step) {
                if (req.generation != m_generation.load(std::memory_order_acquire)) break;
                if (elapsedSince(startClock) >= budgetMs) break;

                BOOL isOffscreen = FALSE;
                RECT brc{};
                CONTROLTYPEID ctrlType = 0;
                BSTR bstrName = nullptr;
                HRESULT rectHr = E_FAIL;
                DWORD excCode = 0;
                UIA_HWND nativeHwndRaw = nullptr;
                int elemPid = 0;
                if (!sehReadCachedElementProps(
                        cur.get(), &isOffscreen, &brc, &ctrlType, &bstrName, &rectHr, &excCode,
                        &nativeHwndRaw, &elemPid)) {
                    recordUiaSehFault("ReadCachedElementProps(ParentWalk)", excCode, req.topHwnd);
                    outFaulted = true;
                    break;
                }

                std::wstring cleanName;
                if (bstrName) {
                    cleanName = sanitizeLabelText(std::wstring(bstrName, SysStringLen(bstrName)), 14);
                    SysFreeString(bstrName);
                    bstrName = nullptr;
                }

                const HWND nativeHwnd = reinterpret_cast<HWND>(nativeHwndRaw);
                const bool isExcludedOverlay =
                    nativeHwnd &&
                    (nativeHwnd == req.excludeOverlayHwnd ||
                     std::find(req.excludeOverlayHwnds.begin(), req.excludeOverlayHwnds.end(), nativeHwnd) != req.excludeOverlayHwnds.end());
                if ((elemPid != 0 && static_cast<DWORD>(elemPid) == currentPid) ||
                    isExcludedOverlay ||
                    (desktopHwnd && nativeHwnd == desktopHwnd)) {
                    if (step == 0) {
                        outChain.clear();
                        return false;
                    }
                    break;
                }

                if (!isOffscreen && SUCCEEDED(rectHr) &&
                    rectWidth(brc) > 4 && rectHeight(brc) > 4) {
                    if (step == 0 && !isPointNearRect(brc, req.screenPt, 6)) {
                        return false;
                    }
                    const RECT inter = hierarchyIntersectRect(brc, topScreenBounds);
                    if (rectWidth(inter) > 4 && rectHeight(inter) > 4) {
                        ProbedUiaNode node{};
                        node.screenRect = brc;
                        node.controlType = ctrlType;
                        node.name = std::move(cleanName);
                        outChain.push_back(std::move(node));
                    }
                }

                if (nativeHwnd && nativeHwnd == req.topHwnd) {
                    break;
                }

                IUIAutomationElement* rawParent = nullptr;
                HRESULT hrParent = E_FAIL;
                if (!sehGetParentBuildCache(
                        controlWalker.get(), cur.get(), childCacheReq.get(),
                        &rawParent, &hrParent, &excCode)) {
                    recordUiaSehFault("GetParentElementBuildCache", excCode, req.topHwnd);
                    outFaulted = true;
                    break;
                }
                if (FAILED(hrParent) || !rawParent) {
                    break;
                }
                cur.reset(rawParent);
            }
            return !outChain.empty();
        };

        auto probeViaAccHitTest = [&](HWND targetHwnd,
                                      bool isBrowserContentChild,
                                      const AsyncRequest& req,
                                      const RECT& topScreenBounds,
                                      std::chrono::steady_clock::time_point startClock,
                                      bool& outFaulted,
                                      std::vector<ProbedUiaNode>& outChain) -> bool {
            if (!accFromWindowFn || !targetHwnd || !IsWindow(targetHwnd) ||
                msaaUnsupportedHwnds.count(targetHwnd) > 0 ||
                faultedHwnds.count(targetHwnd) > 0 ||
                uiaCircuitBroken) {
                return false;
            }
            if (!isWindowResponsiveFast(targetHwnd)) {
                return false;
            }

            IAccessible* rawRootAcc = nullptr;
            HRESULT hrAcc = E_FAIL;
            DWORD excCode = 0;
            if (!sehAccessibleObjectFromWindow(accFromWindowFn, targetHwnd, &rawRootAcc, &hrAcc, &excCode)) {
                recordUiaSehFault("AccessibleObjectFromWindow", excCode, targetHwnd);
                outFaulted = true;
                return false;
            }
            if (FAILED(hrAcc) || !rawRootAcc) {
                if (!isBrowserContentChild) {
                    msaaUnsupportedHwnds.insert(targetHwnd);
                }
                return false;
            }

            SehComPtr<IAccessible> curAcc(rawRootAcc);
            long curChildId = CHILDID_SELF;
            RECT curRect{};
            HRESULT locHr = E_FAIL;
            if (!sehAccReadNodeInfo(curAcc.get(), CHILDID_SELF, &curRect, nullptr, nullptr, &locHr, &excCode)) {
                recordUiaSehFault("AccReadNodeInfo(Root)", excCode, targetHwnd);
                outFaulted = true;
                return false;
            }
            int64_t curArea = SUCCEEDED(locHr) ? rectArea(curRect) : 0;
            int sameSizeStreak = 0;

            for (int step = 0; step < kMaxAccHitTestSteps; ++step) {
                if (req.generation != m_generation.load(std::memory_order_acquire)) break;
                if (elapsedSince(startClock) >= kDirectProbeBudgetMs) break;

                IAccessible* rawChildAcc = nullptr;
                long hitChildId = CHILDID_SELF;
                bool isDispatch = false;
                HRESULT hrHit = E_FAIL;
                if (!sehAccHitTestStep(
                        curAcc.get(), req.screenPt.x, req.screenPt.y,
                        &rawChildAcc, &hitChildId, &isDispatch, &hrHit, &excCode)) {
                    recordUiaSehFault("AccHitTest", excCode, targetHwnd);
                    outFaulted = true;
                    return false;
                }
                if (FAILED(hrHit)) break;

                if (isDispatch && rawChildAcc) {
                    SehComPtr<IAccessible> childAcc(rawChildAcc);
                    if (childAcc.get() == curAcc.get()) break;

                    RECT childRect{};
                    HRESULT childLocHr = E_FAIL;
                    if (!sehAccReadNodeInfo(
                            childAcc.get(), CHILDID_SELF, &childRect, nullptr, nullptr, &childLocHr, &excCode)) {
                        recordUiaSehFault("AccReadNodeInfo(Child)", excCode, targetHwnd);
                        outFaulted = true;
                        return false;
                    }
                    if (FAILED(childLocHr) || rectWidth(childRect) <= 0 || rectHeight(childRect) <= 0 ||
                        !isPointNearRect(childRect, req.screenPt, 6)) {
                        break;
                    }
                    const int64_t childArea = rectArea(childRect);
                    if (curArea > 0 && childArea >= curArea) {
                        ++sameSizeStreak;
                        if (sameSizeStreak >= kMaxAccSameSizeStreak) break;
                    } else {
                        sameSizeStreak = 0;
                    }
                    curAcc = std::move(childAcc);
                    curChildId = CHILDID_SELF;
                    curRect = childRect;
                    curArea = childArea;
                } else {
                    if (hitChildId != CHILDID_SELF && hitChildId > 0) {
                        curChildId = hitChildId;
                    }
                    break;
                }
            }

            if (req.generation != m_generation.load(std::memory_order_acquire)) return false;

            // 首选桥接至 UIA ControlViewWalker，一次性收集高精度类型/名称与完整父链
            IUIAutomationElement* rawLeafUia = nullptr;
            HRESULT hrBridge = E_FAIL;
            if (!sehElementFromIAccessibleBuildCache(
                    uia.get(), curAcc.get(), static_cast<int>(curChildId),
                    childCacheReq.get(), &rawLeafUia, &hrBridge, &excCode)) {
                recordUiaSehFault("ElementFromIAccessibleBuildCache", excCode, targetHwnd);
                outFaulted = true;
                return false;
            }
            if (SUCCEEDED(hrBridge) && rawLeafUia) {
                if (collectParentChainFromUiaLeaf(
                        SehComPtr<IUIAutomationElement>(rawLeafUia),
                        req, topScreenBounds, startClock, kUiaTimeBudgetMs, outFaulted, outChain)) {
                    return true;
                }
            }
            if (outFaulted || uiaCircuitBroken) return false;

            // 兜底：若目标仅暴露纯 MSAA 而 UIA 桥接失败，则直接沿 IAccessible::get_accParent 回溯父链
            outChain.clear();
            long walkChildId = curChildId;
            for (int step = 0; curAcc && step < kMaxParentWalkDepth; ++step) {
                if (req.generation != m_generation.load(std::memory_order_acquire)) break;
                if (elapsedSince(startClock) >= kUiaTimeBudgetMs) break;

                RECT nodeRect{};
                long nodeRole = 0;
                BSTR bstrName = nullptr;
                HRESULT nodeLocHr = E_FAIL;
                if (!sehAccReadNodeInfo(
                        curAcc.get(), walkChildId, &nodeRect, &nodeRole, &bstrName, &nodeLocHr, &excCode)) {
                    recordUiaSehFault("AccReadNodeInfo(Walk)", excCode, targetHwnd);
                    outFaulted = true;
                    break;
                }
                std::wstring cleanName;
                if (bstrName) {
                    cleanName = sanitizeLabelText(std::wstring(bstrName, SysStringLen(bstrName)), 14);
                    SysFreeString(bstrName);
                    bstrName = nullptr;
                }
                if (SUCCEEDED(nodeLocHr) && rectWidth(nodeRect) > 4 && rectHeight(nodeRect) > 4) {
                    const RECT inter = hierarchyIntersectRect(nodeRect, topScreenBounds);
                    if (rectWidth(inter) > 4 && rectHeight(inter) > 4) {
                        ProbedUiaNode item{};
                        item.screenRect = nodeRect;
                        item.controlType = mapMsaaRoleToUiaControlType(nodeRole);
                        item.name = std::move(cleanName);
                        outChain.push_back(std::move(item));
                    }
                }
                if (walkChildId != CHILDID_SELF) {
                    walkChildId = CHILDID_SELF;
                    continue;
                }
                IAccessible* rawParentAcc = nullptr;
                HRESULT hrParent = E_FAIL;
                if (!sehAccGetParent(curAcc.get(), &rawParentAcc, &hrParent, &excCode)) {
                    recordUiaSehFault("AccGetParent", excCode, targetHwnd);
                    outFaulted = true;
                    break;
                }
                SehComPtr<IAccessible> parentAcc(rawParentAcc);
                if (FAILED(hrParent) || !parentAcc || parentAcc.get() == curAcc.get()) {
                    break;
                }
                curAcc = std::move(parentAcc);
            }
            return !outChain.empty();
        };

        auto loadChildrenIfNeeded = [&](UiaCachedNode& node,
                                        uint64_t activeGen,
                                        HWND activeHwnd,
                                        std::chrono::steady_clock::time_point startClock,
                                        bool& outFaulted,
                                        bool& outTimedOut) {
            if (node.childrenLoaded || !node.element || !uia || !controlWalker || !childCacheReq || uiaCircuitBroken) {
                return;
            }

            IUIAutomationElement* rawFirst = nullptr;
            HRESULT hrFirst = E_FAIL;
            DWORD excCode = 0;
            if (!sehGetFirstChildBuildCache(
                    controlWalker.get(), node.element.get(), childCacheReq.get(),
                    &rawFirst, &hrFirst, &excCode)) {
                recordUiaSehFault("GetFirstChildElementBuildCache", excCode, activeHwnd);
                outFaulted = true;
                return;
            }
            if (FAILED(hrFirst) || !rawFirst) {
                // Chromium 无障碍树首次冷启动时 Document/Pane/Window 可能短暂返回 0 子节点；
                // 允许有限次重试，避免将整个网页永久缓存毒化为空叶子。
                const bool retryableEmptyContainer =
                    (isGenericContainerUiaControlType(node.controlType) ||
                     node.controlType == UIA_WindowControlTypeId) &&
                    node.emptyRetryCount < kMaxEmptyContainerRetries;
                if (retryableEmptyContainer) {
                    ++node.emptyRetryCount;
                } else {
                    node.childrenLoaded = true;
                }
                return;
            }

            std::vector<std::unique_ptr<UiaCachedNode>> loadedChildren;
            SehComPtr<IUIAutomationElement> current(rawFirst);
            int inspected = 0;
            bool abortedEarly = false;
            while (current &&
                   static_cast<int>(loadedChildren.size()) < kMaxUiaChildrenPerNode &&
                   inspected < kMaxUiaSiblingsInspected) {
                ++inspected;
                if (activeGen != m_generation.load(std::memory_order_acquire)) {
                    abortedEarly = true;
                    break;
                }
                if (elapsedSince(startClock) >= kUiaTimeBudgetMs) {
                    outTimedOut = true;
                    abortedEarly = true;
                    break;
                }

                BOOL isOffscreen = FALSE;
                RECT brc{};
                CONTROLTYPEID ctrlType = 0;
                BSTR bstrName = nullptr;
                HRESULT rectHr = E_FAIL;
                if (!sehReadCachedElementProps(
                        current.get(), &isOffscreen, &brc, &ctrlType, &bstrName, &rectHr, &excCode)) {
                    recordUiaSehFault("ReadCachedElementProps", excCode, activeHwnd);
                    outFaulted = true;
                    abortedEarly = true;
                    break;
                }

                // 在移交 current 前先推进至下一个兄弟节点，确保任何过滤/异常都能安全继续遍历
                IUIAutomationElement* rawNext = nullptr;
                HRESULT hrNext = E_FAIL;
                const bool needMore =
                    (static_cast<int>(loadedChildren.size()) + 1 < kMaxUiaChildrenPerNode) &&
                    (inspected < kMaxUiaSiblingsInspected);
                if (needMore) {
                    if (!sehGetNextSiblingBuildCache(
                            controlWalker.get(), current.get(), childCacheReq.get(),
                            &rawNext, &hrNext, &excCode)) {
                        if (bstrName) SysFreeString(bstrName);
                        recordUiaSehFault("GetNextSiblingElementBuildCache", excCode, activeHwnd);
                        outFaulted = true;
                        abortedEarly = true;
                        break;
                    }
                    if (FAILED(hrNext)) {
                        if (rawNext) sehReleaseUnknown(rawNext);
                        rawNext = nullptr;
                    }
                }
                SehComPtr<IUIAutomationElement> nextEl(rawNext);

                if (!isOffscreen && SUCCEEDED(rectHr) &&
                    rectWidth(brc) > 4 && rectHeight(brc) > 4) {
                    auto childNode = std::make_unique<UiaCachedNode>();
                    childNode->element = std::move(current);
                    childNode->screenRect = brc;
                    childNode->controlType = ctrlType;
                    if (bstrName) {
                        childNode->name = sanitizeLabelText(std::wstring(bstrName, SysStringLen(bstrName)), 14);
                        SysFreeString(bstrName);
                        bstrName = nullptr;
                    }
                    loadedChildren.push_back(std::move(childNode));
                } else if (bstrName) {
                    SysFreeString(bstrName);
                    bstrName = nullptr;
                }

                current = std::move(nextEl);
            }

            if (!abortedEarly) {
                node.children = std::move(loadedChildren);
                node.childrenLoaded = true;
            } else if (loadedChildren.size() > node.children.size()) {
                // 超时或取消时保留本次已探测到的前缀子节点供本轮即时使用，但保持 childrenLoaded=false 防缓存毒化
                node.children = std::move(loadedChildren);
            }
        };

        auto runCachedDfsFromHwnd = [&](HWND entryHwnd,
                                        const AsyncRequest& req,
                                        std::chrono::steady_clock::time_point startClock,
                                        bool& outFaulted,
                                        bool& outTimedOut,
                                        std::vector<ProbedUiaNode>& outPath) -> bool {
            if (!entryHwnd || !IsWindow(entryHwnd) || faultedHwnds.count(entryHwnd) > 0 || uiaCircuitBroken) {
                return false;
            }
            auto itRoot = uiaTreeCache.find(entryHwnd);
            if (itRoot == uiaTreeCache.end()) {
                IUIAutomationElement* rawRoot = nullptr;
                HRESULT hrRoot = E_FAIL;
                DWORD excCode = 0;
                if (!sehElementFromHandleBuildCache(
                        uia.get(), entryHwnd, childCacheReq.get(), &rawRoot, &hrRoot, &excCode)) {
                    recordUiaSehFault("ElementFromHandleBuildCache", excCode, entryHwnd);
                    outFaulted = true;
                    return false;
                }
                SehComPtr<IUIAutomationElement> rootEl(rawRoot);
                if (SUCCEEDED(hrRoot) && rootEl) {
                    BOOL offscreen = FALSE;
                    RECT rootRect{};
                    CONTROLTYPEID rootCtrlType = 0;
                    BSTR rootNameBstr = nullptr;
                    HRESULT rectHr = E_FAIL;
                    if (!sehReadCachedElementProps(
                            rootEl.get(), &offscreen, &rootRect, &rootCtrlType, &rootNameBstr, &rectHr, &excCode)) {
                        if (rootNameBstr) SysFreeString(rootNameBstr);
                        recordUiaSehFault("ReadCachedElementProps(Root)", excCode, entryHwnd);
                        outFaulted = true;
                        return false;
                    }
                    auto rootNode = std::make_unique<UiaCachedNode>();
                    rootNode->element = std::move(rootEl);
                    rootNode->screenRect = SUCCEEDED(rectHr) ? rootRect : RECT{};
                    rootNode->controlType = rootCtrlType;
                    if (rootNameBstr) {
                        rootNode->name = sanitizeLabelText(std::wstring(rootNameBstr, SysStringLen(rootNameBstr)), 14);
                        SysFreeString(rootNameBstr);
                    }
                    itRoot = uiaTreeCache.emplace(entryHwnd, std::move(rootNode)).first;
                }
            }
            if (uiaCircuitBroken || outFaulted || itRoot == uiaTreeCache.end() || !itRoot->second) {
                return false;
            }

            // 受限多分支穿透（Hit-Test Overlapping Siblings）：
            // 当页面存在交叉/重叠兄弟控件时最多展开 3 条重叠分支，并在超时或达到最大深度时
            // 仍提交已探明的最深路径 curPath，彻底杜绝深层 DOM 半路超时丢失全部层级。
            std::vector<const UiaCachedNode*> bestPath;
            bool bestPathHasLeaf = false;
            int64_t bestPathMinArea = INT64_MAX;
            int branchBudget = 24;

            auto commitBestPath = [&](const std::vector<const UiaCachedNode*>& candidatePath) {
                if (candidatePath.empty()) return;
                const UiaCachedNode* leaf = candidatePath.back();
                const bool hasLeaf = isConcreteLeafUiaControlType(leaf->controlType);
                const int64_t leafArea = rectArea(leaf->screenRect);
                const bool better = bestPath.empty() ||
                    (hasLeaf && !bestPathHasLeaf) ||
                    (hasLeaf == bestPathHasLeaf && leafArea < bestPathMinArea) ||
                    (hasLeaf == bestPathHasLeaf && leafArea == bestPathMinArea && candidatePath.size() > bestPath.size());
                if (better) {
                    bestPath = candidatePath;
                    bestPathHasLeaf = hasLeaf;
                    bestPathMinArea = leafArea;
                }
            };

            auto dfsHit = [&](auto&& self, UiaCachedNode* node, int depth,
                              std::vector<const UiaCachedNode*>& curPath) -> void {
                if (outFaulted || uiaCircuitBroken) return;
                if (req.generation != m_generation.load(std::memory_order_acquire)) return;
                if (elapsedSince(startClock) >= kUiaTimeBudgetMs) {
                    outTimedOut = true;
                    commitBestPath(curPath);
                    return;
                }
                if (depth >= kMaxUiaDepth || branchBudget <= 0) {
                    commitBestPath(curPath);
                    return;
                }

                loadChildrenIfNeeded(*node, req.generation, entryHwnd, startClock, outFaulted, outTimedOut);
                if (outFaulted || uiaCircuitBroken) return;

                std::vector<UiaCachedNode*> hits;
                for (const auto& childPtr : node->children) {
                    if (!childPtr) continue;
                    if (!PtInRect(&childPtr->screenRect, req.screenPt)) continue;
                    if (rectArea(childPtr->screenRect) <= 0) continue;
                    hits.push_back(childPtr.get());
                }

                // 2px 抗锯齿微缝兜底（纯内存 O(N) 零 COM 开销）
                if (hits.empty() && !node->children.empty()) {
                    constexpr LONG kLeafBorderSlopPx = 2;
                    UiaCachedNode* nearestSlopLeaf = nullptr;
                    LONG bestDist = kLeafBorderSlopPx + 1;
                    int64_t bestArea = INT64_MAX;
                    for (const auto& childPtr : node->children) {
                        if (!childPtr || !isConcreteLeafUiaControlType(childPtr->controlType)) continue;
                        const RECT& rc = childPtr->screenRect;
                        const int64_t area = rectArea(rc);
                        if (area <= 0) continue;
                        const LONG dx = (req.screenPt.x < rc.left) ? (rc.left - req.screenPt.x)
                                      : (req.screenPt.x >= rc.right ? (req.screenPt.x - rc.right + 1) : 0);
                        const LONG dy = (req.screenPt.y < rc.top) ? (rc.top - req.screenPt.y)
                                      : (req.screenPt.y >= rc.bottom ? (req.screenPt.y - rc.bottom + 1) : 0);
                        const LONG chebyshev = (std::max)(dx, dy);
                        if (chebyshev <= kLeafBorderSlopPx &&
                            (chebyshev < bestDist || (chebyshev == bestDist && area < bestArea))) {
                            bestDist = chebyshev;
                            bestArea = area;
                            nearestSlopLeaf = childPtr.get();
                        }
                    }
                    if (nearestSlopLeaf) {
                        hits.push_back(nearestSlopLeaf);
                    }
                }

                if (hits.empty()) {
                    commitBestPath(curPath);
                    return;
                }

                std::stable_sort(hits.begin(), hits.end(), [&](const UiaCachedNode* a, const UiaCachedNode* b) {
                    const bool la = isInteractiveLeafUiaControlType(a->controlType);
                    const bool lb = isInteractiveLeafUiaControlType(b->controlType);
                    if (la != lb) return la > lb;
                    return rectArea(a->screenRect) < rectArea(b->screenRect);
                });
                const size_t maxBranches = (std::min<size_t>)(hits.size(), 3u);
                for (size_t b = 0; b < maxBranches && branchBudget > 0; ++b) {
                    --branchBudget;
                    curPath.push_back(hits[b]);
                    self(self, hits[b], depth + 1, curPath);
                    curPath.pop_back();
                }
            };

            std::vector<const UiaCachedNode*> scratchPath;
            scratchPath.reserve(kMaxUiaDepth);
            dfsHit(dfsHit, itRoot->second.get(), 0, scratchPath);

            outPath.clear();
            outPath.reserve(bestPath.size() + 1);
            if (rectWidth(itRoot->second->screenRect) > 4 && rectHeight(itRoot->second->screenRect) > 4) {
                outPath.push_back(ProbedUiaNode{
                    itRoot->second->screenRect,
                    itRoot->second->controlType,
                    itRoot->second->name
                });
            }
            for (const UiaCachedNode* n : bestPath) {
                outPath.push_back(ProbedUiaNode{n->screenRect, n->controlType, n->name});
            }
            return !bestPath.empty();
        };

        auto summarizeProbedPath = [&](const std::vector<ProbedUiaNode>& path,
                                       int originX,
                                       int originY,
                                       const RECT& topLocalBounds) noexcept -> DirectProbeSummary {
            DirectProbeSummary summary{};
            int64_t minArea = INT64_MAX;
            for (const auto& n : path) {
                const auto decision = evaluateUiaPathNodePolicy(
                    UiaPathNodePolicyInput{n.screenRect, n.controlType, !n.name.empty(), false},
                    originX, originY, topLocalBounds);
                if (!decision.keep) continue;
                ++summary.validNodeCount;
                const int64_t area = rectArea(decision.localRect);
                if (area > 0 && area < minArea) {
                    minArea = area;
                }
                if (isConcreteLeafUiaControlType(n.controlType)) {
                    summary.hasLeafControl = true;
                }
            }
            if (minArea != INT64_MAX) {
                summary.smallestArea = minArea;
            }
            return summary;
        };

        while (true) {
            AsyncRequest req{};
            bool clearCache = false;
            bool hasReq = false;

            {
                std::unique_lock<std::mutex> lock(m_workerMutex);
                m_workerCv.wait(lock, [&]() {
                    return m_shutdown || m_clearCacheRequested || m_hasPendingRequest;
                });
                if (m_shutdown) break;
                if (m_clearCacheRequested) {
                    clearCache = true;
                    m_clearCacheRequested = false;
                }
                if (m_hasPendingRequest) {
                    req = std::move(m_pendingRequest);
                    m_hasPendingRequest = false;
                    hasReq = true;
                }
            }

            if (clearCache) {
                uiaTreeCache.clear();
                faultedHwnds.clear();
                msaaUnsupportedHwnds.clear();
            }
            if (!hasReq) continue;
            if (req.generation != m_generation.load(std::memory_order_acquire)) continue;

            std::vector<DetectedElementCandidate> merged = req.baseSyncCandidates;
            const bool isZh = isUiLangZh();
            const int originX = req.originX;
            const int originY = req.originY;
            const int screenW = req.screenW;
            const int screenH = req.screenH;

            // 维度 2：四级协同精准探测（跳过巨型虚拟网格电子表格、工业 CAD/3D DCC 与已熔断目标）
            const bool skipUia =
                uiaCircuitBroken ||
                req.skipDeepUia ||
                !uia || !controlWalker || !childCacheReq ||
                !req.topHwnd || !IsWindow(req.topHwnd) ||
                faultedHwnds.count(req.topHwnd) > 0 ||
                shouldSkipDeepAccessibilityProbeForWindow(req.topHwnd);

            bool uiaFaultedThisReq = false;
            bool isPartialTimeout = false;
            if (!skipUia) {
                const auto startClock = std::chrono::steady_clock::now();
                const RECT topScreenBounds{
                    req.topLocalBounds.left + originX,
                    req.topLocalBounds.top + originY,
                    req.topLocalBounds.right + originX,
                    req.topLocalBounds.bottom + originY
                };
                const int64_t topWindowArea = rectArea(req.topLocalBounds);

                std::vector<ProbedUiaNode> probedNodes;
                bool directSufficient = false;
                bool dfsTimedOut = false;

                // 通道 1：当主/副屏截图遮罩尚未覆盖光标（例如首帧冻屏瞬间）时，
                // 直接走全局 ElementFromPointBuildCache + 反向父链回溯，O(depth) 命中深层元素。
                if (!isAnyCaptureOverlayCoveringPoint(req.excludeOverlayHwnds, req.screenPt)) {
                    IUIAutomationElement* rawPointEl = nullptr;
                    HRESULT hrPt = E_FAIL;
                    DWORD excCode = 0;
                    if (!sehElementFromPointBuildCache(
                            uia.get(), req.screenPt, childCacheReq.get(), &rawPointEl, &hrPt, &excCode)) {
                        recordUiaSehFault("ElementFromPointBuildCache", excCode, req.topHwnd);
                        uiaFaultedThisReq = true;
                    } else {
                        SehComPtr<IUIAutomationElement> pointEl(rawPointEl);
                        if (SUCCEEDED(hrPt) && pointEl) {
                            std::vector<ProbedUiaNode> ptChain;
                            if (collectParentChainFromUiaLeaf(
                                    std::move(pointEl),
                                    req, topScreenBounds, startClock, kDirectProbeBudgetMs,
                                    uiaFaultedThisReq, ptChain)) {
                                const auto summary = summarizeProbedPath(ptChain, originX, originY, req.topLocalBounds);
                                probedNodes = std::move(ptChain);
                                directSufficient = isDirectProbeResultSufficient(summary, topWindowArea);
                            }
                        }
                    }
                }

                // 通道 2：全屏遮罩可见态 100% 免疫遮挡直达通道
                // 通过维度 1 锁定的底层真实 HWND（优先浏览器内容子窗 Chrome_RenderWidgetHostHWND），
                // 执行目标句柄 MSAA accHitTest 点命中下钻 -> ElementFromIAccessibleBuildCache -> UIA 向上父链回溯。
                if (!directSufficient && !uiaFaultedThisReq && !uiaCircuitBroken &&
                    req.generation == m_generation.load(std::memory_order_acquire)) {
                    auto tryAccTarget = [&](HWND targetHwnd, bool isBrowserChild) {
                        if (!targetHwnd || directSufficient || uiaFaultedThisReq || uiaCircuitBroken) return;
                        std::vector<ProbedUiaNode> accChain;
                        if (probeViaAccHitTest(
                                targetHwnd, isBrowserChild, req, topScreenBounds,
                                startClock, uiaFaultedThisReq, accChain)) {
                            const auto summary = summarizeProbedPath(accChain, originX, originY, req.topLocalBounds);
                            if (isDirectProbeResultSufficient(summary, topWindowArea)) {
                                probedNodes = std::move(accChain);
                                directSufficient = true;
                            } else if (accChain.size() > probedNodes.size()) {
                                probedNodes = std::move(accChain);
                            }
                        }
                    };
                    if (req.preferredEntryHwnd && req.preferredEntryHwnd != req.topHwnd) {
                        tryAccTarget(req.preferredEntryHwnd, true);
                    }
                    tryAccTarget(req.topHwnd, false);
                }

                // 通道 3：强化版懒缓存空间剪枝 UIA DFS（纯 UIA 现代应用 / 冷启动兜底；
                // 优先从浏览器内容子窗切入跳过 6~8 层外框，不足再回退顶层窗口）。
                if (!directSufficient && !uiaFaultedThisReq && !uiaCircuitBroken &&
                    req.generation == m_generation.load(std::memory_order_acquire)) {
                    if (elapsedSince(startClock) >= kUiaTimeBudgetMs) {
                        dfsTimedOut = true;
                    } else {
                        std::vector<ProbedUiaNode> dfsNodes;
                        bool dfsGood = false;
                        if (req.preferredEntryHwnd && req.preferredEntryHwnd != req.topHwnd) {
                            if (runCachedDfsFromHwnd(req.preferredEntryHwnd, req, startClock, uiaFaultedThisReq, dfsTimedOut, dfsNodes)) {
                                const auto summary = summarizeProbedPath(dfsNodes, originX, originY, req.topLocalBounds);
                                dfsGood = isDirectProbeResultSufficient(summary, topWindowArea);
                            }
                        }
                        if (!dfsGood && !uiaFaultedThisReq && !uiaCircuitBroken &&
                            req.generation == m_generation.load(std::memory_order_acquire)) {
                            if (elapsedSince(startClock) >= kUiaTimeBudgetMs) {
                                dfsTimedOut = true;
                            } else {
                                std::vector<ProbedUiaNode> topDfsNodes;
                                if (runCachedDfsFromHwnd(req.topHwnd, req, startClock, uiaFaultedThisReq, dfsTimedOut, topDfsNodes)) {
                                    if (topDfsNodes.size() >= dfsNodes.size()) {
                                        dfsNodes = std::move(topDfsNodes);
                                    }
                                    const auto summary = summarizeProbedPath(dfsNodes, originX, originY, req.topLocalBounds);
                                    dfsGood = isDirectProbeResultSufficient(summary, topWindowArea);
                                }
                            }
                        }
                        if (dfsGood) directSufficient = true;
                        for (auto& dn : dfsNodes) {
                            probedNodes.push_back(std::move(dn));
                        }
                    }
                }
                isPartialTimeout = dfsTimedOut && !directSufficient;

                if (!uiaFaultedThisReq) {
                    consecutiveUiaSehExceptions = 0;
                } else if (uiaCircuitBroken) {
                    uiaTreeCache.clear();
                }

                if (!probedNodes.empty()) {
                    cv::Mat frozenForBorderCheck;
                    std::shared_ptr<const FrozenSurfaceLease> borderLeaseGuard;
                    {
                        std::lock_guard<std::mutex> lock(m_frozenMutex);
                        frozenForBorderCheck = m_frozenCopy;
                        borderLeaseGuard = m_frozenLease;
                    }
                    auto hasMinimalVisualBorder = [&](const RECT& rc) noexcept -> bool {
                        if (frozenForBorderCheck.empty() || frozenForBorderCheck.channels() < 3) return false;
                        const RECT cl = clampRectToBounds(rc, frozenForBorderCheck.cols, frozenForBorderCheck.rows);
                        const int w = rectWidth(cl);
                        const int h = rectHeight(cl);
                        if (w < 16 || h < 16) return false;
                        // 0.02ms 跨边梯度抽检：仅作为重合套娃容器语义加分，绝不再用于删除合法无边框中层容器
                        auto lumaAt = [&](int x, int y) noexcept -> int {
                            x = std::clamp(x, 0, frozenForBorderCheck.cols - 1);
                            y = std::clamp(y, 0, frozenForBorderCheck.rows - 1);
                            const uint8_t* p = frozenForBorderCheck.ptr<uint8_t>(y) + x * frozenForBorderCheck.channels();
                            return (static_cast<int>(p[0]) + static_cast<int>(p[1]) * 2 + static_cast<int>(p[2])) >> 2;
                        };
                        int edgeSamples = 0, edgeHits = 0;
                        const int stepX = (std::max)(1, w / 16);
                        for (int x = cl.left + 2; x < cl.right - 2; x += stepX) {
                            edgeSamples += 2;
                            if (std::abs(lumaAt(x, cl.top - 1) - lumaAt(x, cl.top + 1)) >= 14) ++edgeHits;
                            if (std::abs(lumaAt(x, cl.bottom - 2) - lumaAt(x, cl.bottom)) >= 14) ++edgeHits;
                        }
                        const int stepY = (std::max)(1, h / 16);
                        for (int y = cl.top + 2; y < cl.bottom - 2; y += stepY) {
                            edgeSamples += 2;
                            if (std::abs(lumaAt(cl.left - 1, y) - lumaAt(cl.left + 1, y)) >= 14) ++edgeHits;
                            if (std::abs(lumaAt(cl.right - 2, y) - lumaAt(cl.right, y)) >= 14) ++edgeHits;
                        }
                        return edgeSamples > 0 && (edgeHits * 100 >= edgeSamples * 18);
                    };

                    for (const ProbedUiaNode& node : probedNodes) {
                        const RECT approxLocal = hierarchyIntersectRect(
                            RECT{
                                node.screenRect.left - originX,
                                node.screenRect.top - originY,
                                node.screenRect.right - originX,
                                node.screenRect.bottom - originY
                            },
                            req.topLocalBounds);
                        const bool hasBorder =
                            isGenericContainerUiaControlType(node.controlType) &&
                            rectWidth(approxLocal) > kMinCandidateEdgePx &&
                            rectHeight(approxLocal) > kMinCandidateEdgePx &&
                            hasMinimalVisualBorder(approxLocal);

                        const auto decision = evaluateUiaPathNodePolicy(
                            UiaPathNodePolicyInput{node.screenRect, node.controlType, !node.name.empty(), hasBorder},
                            originX, originY, req.topLocalBounds);
                        if (!decision.keep) continue;

                        RECT finalLocalRect = decision.localRect;
                        if (req.enableFrozenEdgeSnap && !frozenForBorderCheck.empty()) {
                            const POINT localCursorPt{req.screenPt.x - originX, req.screenPt.y - originY};
                            RECT snappedRect{};
                            if (snapBrowserUiaRectToFrozenEdges(
                                    frozenForBorderCheck, decision.localRect, req.topLocalBounds, localCursorPt, snappedRect)) {
                                finalLocalRect = snappedRect;
                            }
                        }

                        DetectedElementCandidate cand;
                        cand.rect = finalLocalRect;
                        cand.kind = DetectedCandidateKind::UiaElement;
                        cand.zPriority = decision.zPriority;
                        cand.isContainerFallback = decision.isContainerFallback;
                        cand.uiaControlType = static_cast<long>(node.controlType);
                        cand.cornerRadius = cornerRadiusForUiaControl(finalLocalRect, node.controlType);
                        cand.description = formatCandidateDesc(
                            uiaControlTypeLabel(node.controlType, isZh),
                            node.name,
                            finalLocalRect);
                        merged.push_back(std::move(cand));
                    }
                }
            }

            if (req.generation != m_generation.load(std::memory_order_acquire)) continue;

            auto normalized = normalizeDetectedHierarchy(std::move(merged), screenW, screenH);

            // 维度 3：无障碍盲区视觉卡片补全（仅当最内层候选仍面积巨大且非纯小控件时运行）
            if (!normalized.empty()) {
                const auto& innermost = normalized.front();
                const bool isLargeBlankArea =
                    rectWidth(innermost.rect) >= kVisionTriggerMinW &&
                    rectHeight(innermost.rect) >= kVisionTriggerMinH &&
                    innermost.kind != DetectedCandidateKind::MonitorDisplay &&
                    innermost.kind != DetectedCandidateKind::VirtualDesktop;
                if (isLargeBlankArea) {
                    cv::Mat frozenRef;
                    std::shared_ptr<const FrozenSurfaceLease> visionLeaseGuard;
                    {
                        std::lock_guard<std::mutex> lock(m_frozenMutex);
                        frozenRef = m_frozenCopy;
                        visionLeaseGuard = m_frozenLease;
                    }
                    if (!frozenRef.empty()) {
                        const POINT localPt{req.screenPt.x - originX, req.screenPt.y - originY};
                        RECT cardRect{};
                        if (detectVisualCardRegionAtPoint(frozenRef, localPt, innermost.rect, cardRect)) {
                            DetectedElementCandidate visCand;
                            visCand.rect = cardRect;
                            visCand.kind = DetectedCandidateKind::VisionRegion;
                            visCand.zPriority = defaultPriorityForKind(visCand.kind);
                            visCand.cornerRadius = 4.0f;
                            visCand.description = formatCandidateDesc(
                                tools3000::core::trWCstrFor(isZh, L"控件", L"Control"),
                                L"",
                                cardRect);
                            normalized.push_back(std::move(visCand));
                            normalized = normalizeDetectedHierarchy(std::move(normalized), screenW, screenH);
                        }
                    }
                }
            }

            if (req.generation != m_generation.load(std::memory_order_acquire)) continue;

            if (!uiaFaultedThisReq && !uiaCircuitBroken && !isPartialTimeout && !normalized.empty() &&
                req.sessionId == m_sessionId.load(std::memory_order_acquire)) {
                std::lock_guard<std::mutex> lock(m_pointCacheMutex);
                if (req.sessionId == m_sessionId.load(std::memory_order_acquire)) {
                    m_pointCache.put(reinterpret_cast<std::uintptr_t>(req.topHwnd), req.screenPt, normalized);
                }
            }

            {
                std::lock_guard<std::mutex> lock(m_resultMutex);
                m_readyResult.generation = req.generation;
                m_readyResult.queryScreenPt = req.screenPt;
                m_readyResult.candidates = std::move(normalized);
                m_readyResult.isPartialTimeout = isPartialTimeout;
                m_hasReadyResult = true;
            }

            if (req.notifyHwnd && IsWindow(req.notifyHwnd)) {
                PostMessageW(req.notifyHwnd, WM_CAPTURE_ELEMENT_REFINED, 0, static_cast<LPARAM>(req.generation));
            }
        }

        uiaTreeCache.clear();
        childCacheReq.reset();
        controlWalker.reset();
        uia.reset();
    } catch (const std::exception& ex) {
        LOG_ERROR("WindowElementDetector::workerLoop caught exception: {}", ex.what());
    } catch (...) {
        LOG_ERROR("WindowElementDetector::workerLoop caught unknown exception");
    }
    if (SUCCEEDED(hrCom)) {
        CoUninitialize();
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 辅助函数：动态圆角探测与分类描述
// ─────────────────────────────────────────────────────────────────────────────

float WindowElementDetector::detectWindowCornerRadius(HWND hwnd, const RECT& screenFrame, bool isTaskbar) {
    if (isTaskbar || !hwnd || IsZoomed(hwnd)) return 0.0f;

    // 贴满当前显示器或工作区边缘时不套假圆角
    if (HMONITOR hMon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) {
        MONITORINFO mi{sizeof(mi)};
        if (GetMonitorInfoW(hMon, &mi)) {
            const bool fillsMonitor =
                screenFrame.left <= mi.rcMonitor.left + 2 &&
                screenFrame.top <= mi.rcMonitor.top + 2 &&
                screenFrame.right >= mi.rcMonitor.right - 2 &&
                screenFrame.bottom >= mi.rcMonitor.bottom - 2;
            const bool fillsWork =
                screenFrame.left <= mi.rcWork.left + 2 &&
                screenFrame.top <= mi.rcWork.top + 2 &&
                screenFrame.right >= mi.rcWork.right - 2 &&
                screenFrame.bottom >= mi.rcWork.bottom - 2;
            if (fillsMonitor || fillsWork) return 0.0f;
        }
    }

    DWORD cornerPref = 0;
    if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &cornerPref, sizeof(cornerPref)))) {
        if (cornerPref == 1 /* DWMWCP_DONOTROUND */) return 0.0f;
        if (cornerPref == 3 /* DWMWCP_ROUNDSMALL */) return 4.0f;
        if (cornerPref == 2 /* DWMWCP_ROUND */) return 8.0f;
    }

    if (!isWindows11OrNewer()) return 0.0f;

    const LONG_PTR style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    if ((style & WS_CAPTION) != 0 || (style & WS_THICKFRAME) != 0) {
        return 8.0f;
    }
    return 6.0f;
}

std::wstring WindowElementDetector::classifyWin32ClassName(
    const std::wstring& className,
    bool isTopLevel,
    bool isZh) {
    if (isTopLevel) {
        return tools3000::core::trWCstrFor(isZh, L"窗口", L"Window");
    }
    std::wstring cls = className;
    for (auto& ch : cls) ch = static_cast<wchar_t>(std::towlower(ch));

    if (cls.find(L"button") != std::wstring::npos) return tools3000::core::trWCstrFor(isZh, L"按钮", L"Button");
    if (cls.find(L"edit") != std::wstring::npos) return tools3000::core::trWCstrFor(isZh, L"输入框", L"Input");
    if (cls.find(L"static") != std::wstring::npos) return tools3000::core::trWCstrFor(isZh, L"文本", L"Label");
    if (cls.find(L"combo") != std::wstring::npos) return tools3000::core::trWCstrFor(isZh, L"下拉框", L"ComboBox");
    if (cls.find(L"list") != std::wstring::npos) return tools3000::core::trWCstrFor(isZh, L"列表", L"List");
    if (cls.find(L"tree") != std::wstring::npos) return tools3000::core::trWCstrFor(isZh, L"树形控件", L"TreeView");
    if (cls.find(L"tab") != std::wstring::npos) return tools3000::core::trWCstrFor(isZh, L"选项卡", L"Tab");
    if (cls.find(L"toolbar") != std::wstring::npos) return tools3000::core::trWCstrFor(isZh, L"工具栏", L"Toolbar");
    return tools3000::core::trWCstrFor(isZh, L"控件", L"Control");
}

std::wstring WindowElementDetector::formatCandidateDesc(
    const std::wstring& typeLabel,
    const std::wstring& title,
    const RECT& rc) {
    std::wstring desc = typeLabel;
    if (!title.empty()) {
        desc += L": " + title;
    }
    desc += L" (" + std::to_wstring(rectWidth(rc)) + L"x" + std::to_wstring(rectHeight(rc)) + L")";
    return desc;
}

} // namespace tools3000::capture
