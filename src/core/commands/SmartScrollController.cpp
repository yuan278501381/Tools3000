// ─────────────────────────────────────────────────────────────────────────────
// SmartScrollController.cpp — 世界级跨应用智能滚顶 / 滚底策略引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/commands/SmartScrollController.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <ole2.h>
#include <uiautomation.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <string>

namespace tools3000::core {

namespace {

std::string toLowerAscii(std::string_view src) {
    std::string out;
    out.reserve(src.size());
    for (unsigned char ch : src) {
        out.push_back(static_cast<char>(std::tolower(ch)));
    }
    return out;
}

bool containsAny(std::string_view haystack, std::initializer_list<std::string_view> needles) noexcept {
    for (std::string_view n : needles) {
        if (!n.empty() && haystack.find(n) != std::string_view::npos) {
            return true;
        }
    }
    return false;
}

bool equalsAny(std::string_view value, std::initializer_list<std::string_view> candidates) noexcept {
    for (std::string_view c : candidates) {
        if (value == c) return true;
    }
    return false;
}

struct ScopedComInit {
    bool initialized = false;
    ScopedComInit() noexcept {
        HRESULT hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        if (hr == RPC_E_CHANGED_MODE) {
            hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        }
        initialized = SUCCEEDED(hr);
    }
    ~ScopedComInit() noexcept {
        if (initialized) {
            CoUninitialize();
        }
    }
};

Microsoft::WRL::ComPtr<IUIAutomation> createSafeUiAutomation() noexcept {
    Microsoft::WRL::ComPtr<IUIAutomation> uia;
    HRESULT hr = CoCreateInstance(__uuidof(CUIAutomation8), nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&uia));
    if (FAILED(hr) || !uia) {
        hr = CoCreateInstance(__uuidof(CUIAutomation), nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&uia));
    }
    if (FAILED(hr) || !uia) {
        return nullptr;
    }
    Microsoft::WRL::ComPtr<IUIAutomation2> uia2;
    if (SUCCEEDED(uia.As(&uia2)) && uia2) {
        uia2->put_ConnectionTimeout(40);
        uia2->put_TransactionTimeout(60);
    }
    return uia;
}

bool isElementOwnedByRoot(IUIAutomation* uia, IUIAutomationElement* el, HWND targetRoot) noexcept {
    if (!uia || !el || !targetRoot) return false;
    UIA_HWND rawHwnd = nullptr;
    if (SUCCEEDED(el->get_CurrentNativeWindowHandle(&rawHwnd)) && rawHwnd != nullptr) {
        HWND h = reinterpret_cast<HWND>(rawHwnd);
        HWND root = GetAncestor(h, GA_ROOT);
        if (!root) root = h;
        return root == targetRoot;
    }
    // 部分无句柄子控件（如浏览器 DOM/WPF/Electron 节点）通过进程 ID 验证归属
    int elPid = 0;
    DWORD targetPid = 0;
    GetWindowThreadProcessId(targetRoot, &targetPid);
    if (targetPid != 0 && SUCCEEDED(el->get_CurrentProcessId(&elPid)) && elPid > 0) {
        return static_cast<DWORD>(elPid) == targetPid;
    }
    return true;
}

struct UiaProbeResult {
    bool scrolled = false;
    bool focusIsEditableText = false;
    bool focusInBrowserChrome = false;
};

constexpr int kBrowserWheelPulseSteps = 24;
constexpr short kBrowserWheelPulseDetent = static_cast<short>(WHEEL_DELTA * 12);

bool isChromiumRenderChildWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    wchar_t cls[96]{};
    GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    const std::wstring_view view(cls);
    return view == L"Chrome_RenderWidgetHostHWND" ||
           view == L"Intermediate D3D Window" ||
           view == L"MozillaCompositorWindowClass";
}

HWND findCursorBrowserRenderTarget(HWND targetRoot, POINT* outScreenPt) noexcept {
    POINT pt{};
    if (!GetCursorPos(&pt)) return nullptr;
    HWND under = WindowFromPoint(pt);
    if (!under || !IsWindow(under)) return nullptr;
    HWND root = GetAncestor(under, GA_ROOT);
    if (!root) root = under;
    if (root != targetRoot) return nullptr;
    if (outScreenPt) *outScreenPt = pt;
    // 光标直接命中渲染子窗，或位于顶层 Chromium 壳窗客户区内（部分新版 Edge/DirectComposition 不暴露独立渲染子窗）
    if (isChromiumRenderChildWindow(under)) {
        return under;
    }
    RECT clientRc{};
    if (GetClientRect(targetRoot, &clientRc)) {
        POINT clientPt = pt;
        if (ScreenToClient(targetRoot, &clientPt) &&
            clientPt.x >= clientRc.left && clientPt.x < clientRc.right &&
            clientPt.y >= clientRc.top + 80 && clientPt.y < clientRc.bottom) {
            return under;
        }
    }
    return nullptr;
}

void sendBrowserWheelPulseToEdge(HWND wheelTarget, POINT screenPt, bool toTop) noexcept {
    if (!wheelTarget || !IsWindow(wheelTarget)) return;
    const short signedDelta = toTop ? kBrowserWheelPulseDetent : static_cast<short>(-kBrowserWheelPulseDetent);
    const WPARAM wp = static_cast<WPARAM>(static_cast<uint32_t>(static_cast<uint16_t>(signedDelta)) << 16);
    const uint32_t lo = static_cast<uint16_t>(static_cast<int16_t>(screenPt.x));
    const uint32_t hi = static_cast<uint16_t>(static_cast<int16_t>(screenPt.y));
    const LPARAM lp = static_cast<LPARAM>(lo | (hi << 16));
    for (int i = 0; i < kBrowserWheelPulseSteps; ++i) {
        PostMessageW(wheelTarget, WM_MOUSEWHEEL, wp, lp);
    }
}

UiaProbeResult tryUiaScrollToEdge(HWND targetRoot, bool toTop, bool preferForegroundWindow) noexcept {
    UiaProbeResult result{};
    if (!targetRoot || !IsWindow(targetRoot)) return result;

    ScopedComInit com;
    auto uia = createSafeUiAutomation();
    if (!uia) return result;

    // 探测当前焦点控件是否处于可编辑文本框或浏览器顶栏壳层（供浏览器回退策略精准区分 Home/Ctrl+Home/滚轮脉冲）
    Microsoft::WRL::ComPtr<IUIAutomationElement> focusedEl;
    if (SUCCEEDED(uia->GetFocusedElement(&focusedEl)) && focusedEl &&
        isElementOwnedByRoot(uia.Get(), focusedEl.Get(), targetRoot)) {
        CONTROLTYPEID ctrlType = 0;
        if (SUCCEEDED(focusedEl->get_CurrentControlType(&ctrlType))) {
            if (ctrlType == UIA_EditControlTypeId) {
                BOOL isReadOnly = FALSE;
                Microsoft::WRL::ComPtr<IUIAutomationValuePattern> valPat;
                if (SUCCEEDED(focusedEl->GetCurrentPatternAs(UIA_ValuePatternId, IID_PPV_ARGS(&valPat))) && valPat) {
                    valPat->get_CurrentIsReadOnly(&isReadOnly);
                }
                if (!isReadOnly) {
                    result.focusIsEditableText = true;
                }
            }
            // 判断焦点是否位于浏览器壳层（地址栏/标签栏/工具栏/按钮）：
            // Chromium 壳层控件的 NativeWindowHandle 指向顶层 Chrome_WidgetWin_1 或类名为 OmniboxViewViews/Tab/ToolbarButton
            if (ctrlType == UIA_EditControlTypeId || ctrlType == UIA_TabItemControlTypeId ||
                ctrlType == UIA_ToolBarControlTypeId || ctrlType == UIA_ButtonControlTypeId ||
                ctrlType == UIA_MenuItemControlTypeId) {
                UIA_HWND fHwnd = nullptr;
                BSTR fClass = nullptr;
                const bool sameAsRoot =
                    SUCCEEDED(focusedEl->get_CurrentNativeWindowHandle(&fHwnd)) &&
                    reinterpret_cast<HWND>(fHwnd) == targetRoot;
                bool isOmniboxOrChromeUi = false;
                if (SUCCEEDED(focusedEl->get_CurrentClassName(&fClass)) && fClass) {
                    const std::wstring_view clsW(fClass, SysStringLen(fClass));
                    if (clsW.find(L"Omnibox") != std::wstring_view::npos ||
                        clsW.find(L"LocationBar") != std::wstring_view::npos ||
                        clsW.find(L"Toolbar") != std::wstring_view::npos ||
                        clsW.find(L"Tab") != std::wstring_view::npos) {
                        isOmniboxOrChromeUi = true;
                    }
                    SysFreeString(fClass);
                }
                if (sameAsRoot || isOmniboxOrChromeUi) {
                    result.focusInBrowserChrome = true;
                }
            }
        }
    }

    Microsoft::WRL::ComPtr<IUIAutomationElement> startEl;
    if (!preferForegroundWindow) {
        POINT pt{};
        if (GetCursorPos(&pt)) {
            uia->ElementFromPoint(pt, &startEl);
        }
    }
    if (!startEl) {
        startEl = focusedEl;
    }
    if (!startEl) {
        uia->ElementFromHandle(targetRoot, &startEl);
    }
    if (!startEl) return result;

    Microsoft::WRL::ComPtr<IUIAutomationTreeWalker> walker;
    if (FAILED(uia->get_RawViewWalker(&walker)) || !walker) {
        return result;
    }

    Microsoft::WRL::ComPtr<IUIAutomationElement> cur = startEl;
    for (int depth = 0; depth < 24 && cur; ++depth) {
        if (!isElementOwnedByRoot(uia.Get(), cur.Get(), targetRoot)) {
            break;
        }
        CONTROLTYPEID ctrlType = 0;
        cur->get_CurrentControlType(&ctrlType);
        // 跳过单行输入框自身，继续向上找页面/列表滚动容器
        const bool skipEditableBox = (ctrlType == UIA_EditControlTypeId);
        if (!skipEditableBox) {
            Microsoft::WRL::ComPtr<IUIAutomationScrollPattern> scrollPat;
            if (SUCCEEDED(cur->GetCurrentPatternAs(UIA_ScrollPatternId, IID_PPV_ARGS(&scrollPat))) && scrollPat) {
                BOOL vScrollable = FALSE;
                if (SUCCEEDED(scrollPat->get_CurrentVerticallyScrollable(&vScrollable)) && vScrollable) {
                    double viewSize = 100.0;
                    scrollPat->get_CurrentVerticalViewSize(&viewSize);
                    double beforePct = -1.0;
                    scrollPat->get_CurrentVerticalScrollPercent(&beforePct);
                    if (viewSize < 99.5 && beforePct >= 0.0) {
                        const double targetPct = toTop ? 0.0 : 100.0;
                        const bool alreadyAtEdge = toTop ? (beforePct <= 1.0) : (beforePct >= 99.0);
                        if (alreadyAtEdge) {
                            // 当前面板已处于极限位置：尝试继续向父容器寻找外层滚动区，若没有再由键盘策略兜底
                        } else {
                            const HRESULT setHr = scrollPat->SetScrollPercent(UIA_ScrollPatternNoScroll, targetPct);
                            if (SUCCEEDED(setHr)) {
                                double afterPct = beforePct;
                                scrollPat->get_CurrentVerticalScrollPercent(&afterPct);
                                const bool reached = toTop ? (afterPct <= 3.0) : (afterPct >= 97.0);
                                const bool moved = std::fabs(afterPct - beforePct) >= 1.0;
                                if (reached && moved) {
                                    result.scrolled = true;
                                    return result;
                                }
                            }
                        }
                    }
                }
            }
        }

        Microsoft::WRL::ComPtr<IUIAutomationElement> parent;
        if (FAILED(walker->GetParentElement(cur.Get(), &parent)) || !parent) {
            break;
        }
        cur = std::move(parent);
    }

    return result;
}

bool tryWin32NativeVScroll(HWND targetRoot, bool toTop, bool preferForegroundWindow) noexcept {
    if (!targetRoot || !IsWindow(targetRoot)) return false;

    HWND candidate = nullptr;
    if (!preferForegroundWindow) {
        POINT pt{};
        if (GetCursorPos(&pt)) {
            HWND under = WindowFromPoint(pt);
            if (under && IsWindow(under)) {
                HWND root = GetAncestor(under, GA_ROOT);
                if (!root) root = under;
                if (root == targetRoot) {
                    candidate = under;
                }
            }
        }
    }
    if (!candidate) {
        candidate = targetRoot;
    }

    for (int depth = 0; depth < 8 && candidate && IsWindow(candidate); ++depth) {
        wchar_t cls[96]{};
        GetClassNameW(candidate, cls, static_cast<int>(std::size(cls)));
        const std::wstring_view clsView(cls);
        if (clsView == L"Chrome_RenderWidgetHostHWND" ||
            clsView == L"Intermediate D3D Window" ||
            clsView == L"MozillaCompositorWindowClass") {
            return false;
        }

        const LONG_PTR style = GetWindowLongPtrW(candidate, GWL_STYLE);
        if ((style & WS_VSCROLL) != 0) {
            SCROLLINFO si{};
            si.cbSize = sizeof(si);
            si.fMask = SIF_ALL;
            if (GetScrollInfo(candidate, SB_VERT, &si) && si.nMax > si.nMin) {
                const int maxEffectivePos = (std::max)(si.nMin, si.nMax - static_cast<int>((std::max)(si.nPage, 1u)) + 1);
                const bool alreadyAtEdge = toTop ? (si.nPos <= si.nMin) : (si.nPos >= maxEffectivePos);
                if (!alreadyAtEdge) {
                    DWORD_PTR res = 0;
                    if (SendMessageTimeoutW(candidate, WM_VSCROLL,
                                            static_cast<WPARAM>(toTop ? SB_TOP : SB_BOTTOM), 0,
                                            SMTO_ABORTIFHUNG | SMTO_NORMAL, 60, &res) != 0) {
                        SCROLLINFO after{};
                        after.cbSize = sizeof(after);
                        after.fMask = SIF_POS;
                        if (GetScrollInfo(candidate, SB_VERT, &after) && after.nPos != si.nPos) {
                            return true;
                        }
                    }
                }
            }
        }

        if (candidate == targetRoot) break;
        candidate = GetParent(candidate);
    }

    return false;
}

}  // namespace

ScrollTargetStrategy classifyScrollTargetStrategy(
    std::string_view exeLower,
    std::string_view classLower,
    std::string_view titleLower) noexcept {
    // 1. 演示文稿类：PowerPoint / WPS 演示在普通视图下 Home/End 精准跳转至第 1 张/末张幻灯片
    if (equalsAny(exeLower, {"powerpnt.exe", "wpp.exe"}) ||
        containsAny(classLower, {"pptframeclass"})) {
        return ScrollTargetStrategy::PresentationHome;
    }

    // 2. 浏览器类：若正查看 PDF 文档走 Ctrl+Home/End，否则优先 Home/End（避免误触文档级或无响应）
    if (equalsAny(exeLower, {
            "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe",
            "vivaldi.exe", "opera.exe", "arc.exe", "waterfox.exe",
            "floorp.exe", "centbrowser.exe", "360chrome.exe", "360chromex.exe",
            "qqbrowser.exe", "sogouexplorer.exe", "quark.exe", "zen.exe"})) {
        if (containsAny(titleLower, {".pdf", "pdf -", "pdf —"})) {
            return ScrollTargetStrategy::DocumentCtrlHome;
        }
        return ScrollTargetStrategy::BrowserSmart;
    }

    // 3. 文档 / 表格 / PDF 阅读器 / 代码与笔记编辑器类：单按 Home/End 仅移动至行首/行尾，必须 Ctrl+Home/End
    if (equalsAny(exeLower, {
            "winword.exe", "wps.exe", "excel.exe", "et.exe",
            "acrobat.exe", "acrord32.exe", "foxitpdfreader.exe", "foxitreader.exe",
            "foxitpdfeditor.exe", "sumatrapdf.exe", "pdfxcview.exe", "pdfxedit.exe",
            "cajvieweru.exe", "okular.exe",
            "code.exe", "code - insiders.exe", "cursor.exe", "windsurf.exe",
            "devenv.exe", "idea64.exe", "clion64.exe", "pycharm64.exe", "webstorm64.exe",
            "goland64.exe", "rider64.exe", "notepad.exe", "notepad++.exe", "sublime_text.exe",
            "obsidian.exe", "typora.exe", "onenote.exe", "wordpad.exe", "soffice.bin"}) ||
        containsAny(classLower, {"opusapp", "xlmain", "acrobat", "scintilla"})) {
        return ScrollTargetStrategy::DocumentCtrlHome;
    }

    // 4. 其余桌面应用（网易云音乐、QQ 音乐、资源管理器、聊天与通用列表）：Home / End
    return ScrollTargetStrategy::GeneralHome;
}

bool shouldUseBrowserWheelPulseFallback(
    ScrollTargetStrategy strategy,
    bool preferForegroundWindow,
    bool focusInBrowserChrome,
    bool cursorOverWebContent) noexcept {
    if (strategy != ScrollTargetStrategy::BrowserSmart) {
        return false;
    }
    if (preferForegroundWindow) {
        return false;
    }
    return focusInBrowserChrome && cursorOverWebContent;
}

void executeSmartScrollToEdge(HWND targetWindow, bool toTop, bool preferForegroundWindow) noexcept {
    try {
        HWND target = targetWindow;
        if (!target || !IsWindow(target)) {
            target = GetForegroundWindow();
        }
        if (target && IsWindow(target)) {
            HWND root = GetAncestor(target, GA_ROOT);
            if (root && IsWindow(root)) target = root;
        }
        if (!target || !IsWindow(target) || isProtectedSystemShellWindow(target)) {
            return;
        }

        // Layer 1: UIA ScrollPattern（零焦点破坏，精准滚动光标下的局部面板/歌单/文件列表）
        const UiaProbeResult uiaRes = tryUiaScrollToEdge(target, toTop, preferForegroundWindow);
        if (uiaRes.scrolled) {
            LOG_DEBUG("SmartScrollController: scrolled via UIA ScrollPattern (toTop={})", toTop);
            return;
        }

        // Layer 2: Win32 原生 WS_VSCROLL 滚动条控件直达
        if (tryWin32NativeVScroll(target, toTop, preferForegroundWindow)) {
            LOG_DEBUG("SmartScrollController: scrolled via Win32 WM_VSCROLL (toTop={})", toTop);
            return;
        }

        // Layer 3: 分应用智能键盘路由兜底（自动区分 Ctrl+Home/End 与 Home/End）
        const std::string exeLower = toLowerAscii(WinUtils::getProcessNameFromWindow(target));
        wchar_t clsBuf[128]{};
        GetClassNameW(target, clsBuf, static_cast<int>(std::size(clsBuf)));
        const std::string classLower = toLowerAscii(WinUtils::wstringToUtf8(clsBuf));
        wchar_t titleBuf[256]{};
        GetWindowTextW(target, titleBuf, static_cast<int>(std::size(titleBuf)));
        const std::string titleLower = toLowerAscii(WinUtils::wstringToUtf8(titleBuf));

        const ScrollTargetStrategy strategy =
            classifyScrollTargetStrategy(exeLower, classLower, titleLower);

        // Layer 3a (Browser 地址栏/标签栏焦点避让 #189)：
        // 焦点卡在地址栏/工具栏而光标正停在网页内容区画手势时，Home/Ctrl+Home 会被地址栏吞掉导致网页不动；
        // 直接向光标所指渲染子窗定向投递零焦点破坏的高跨度 WM_MOUSEWHEEL 脉冲直达页顶/页底，0 误点链接！
        POINT cursorPt{};
        HWND wheelTarget = (!preferForegroundWindow) ? findCursorBrowserRenderTarget(target, &cursorPt) : nullptr;
        if (shouldUseBrowserWheelPulseFallback(
                strategy, preferForegroundWindow, uiaRes.focusInBrowserChrome, wheelTarget != nullptr)) {
            sendBrowserWheelPulseToEdge(wheelTarget, cursorPt, toTop);
            LOG_DEBUG("SmartScrollController: scrolled browser via non-intrusive wheel pulse (toTop={}, exe={})",
                      toTop, exeLower);
            return;
        }

        const bool useCtrl =
            (strategy == ScrollTargetStrategy::DocumentCtrlHome) ||
            (strategy == ScrollTargetStrategy::BrowserSmart && uiaRes.focusIsEditableText);

        if (target != GetForegroundWindow()) {
            SetForegroundWindow(target);
            Sleep(12);
        }

        const uint8_t mods = useCtrl ? static_cast<uint8_t>(MOD_CONTROL) : static_cast<uint8_t>(0);
        const uint16_t vk = toTop ? static_cast<uint16_t>(VK_HOME) : static_cast<uint16_t>(VK_END);
        sendCoreCommandKeyCombo(mods, vk, target);
        LOG_DEBUG("SmartScrollController: scrolled via key fallback (toTop={}, exe={}, strategy={}, ctrl={})",
                  toTop, exeLower, static_cast<int>(strategy), useCtrl);
    } catch (const std::exception& ex) {
        LOG_WARN("SmartScrollController: executeSmartScrollToEdge failed: {}", ex.what());
    } catch (...) {
        LOG_WARN("SmartScrollController: executeSmartScrollToEdge unknown exception");
    }
}

}  // namespace tools3000::core
