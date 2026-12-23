// ─────────────────────────────────────────────────────────────────────────────
// InPlaceTextReplacer.cpp — 5 道护栏无弹窗静默原位翻译/文本替换引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/InPlaceTextReplacer.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "clipboard/ClipboardManager.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/text/ChineseScriptConverter.h"
#include "core/translate/TranslateDictionaryAndTts.h"
#include "core/translate/TranslationService.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <UIAutomation.h>
#include <wrl/client.h>

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstring>
#include <thread>

namespace tools3000::ui {

namespace {

constexpr const wchar_t* kSpinnerClassName = L"Tools3000_InPlaceSpinner";
constexpr UINT_PTR kSpinnerTimerId = 0x51A1;
constexpr int kSpinnerSizeDip = 22;

struct SpinnerState {
    HWND hwnd = nullptr;
    float angleDeg = 0.0f;
    bool registered = false;
};

SpinnerState g_spinner;

void paintSpinnerLayered(HWND hwnd, float angleDeg) {
    if (!hwnd || !IsWindow(hwnd)) return;
    const float scale = tools3000::core::WinUtils::getUiScaleForMonitor(
        MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
    const int sizePx = (std::max)(20, tools3000::core::dpi::scaleMetric(kSpinnerSizeDip, scale));

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = sizePx;
    bmi.bmiHeader.biHeight = -sizePx;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HDC screenDc = GetDC(nullptr);
    HDC memDc = CreateCompatibleDC(screenDc);
    HBITMAP dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!dib || !bits) {
        if (dib) DeleteObject(dib);
        if (memDc) DeleteDC(memDc);
        if (screenDc) ReleaseDC(nullptr, screenDc);
        return;
    }

    std::memset(bits, 0, static_cast<size_t>(sizePx) * static_cast<size_t>(sizePx) * 4u);
    const auto accent = tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();
    const bool dark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();

    const float cx = (sizePx - 1) * 0.5f;
    const float cy = (sizePx - 1) * 0.5f;
    const float outerR = sizePx * 0.45f;
    const float ringR = sizePx * 0.30f;
    const float ringHalfW = (std::max)(1.35f, sizePx * 0.075f);
    const float startRad = angleDeg * 3.14159265f / 180.0f;

    auto* px = static_cast<uint8_t*>(bits);
    for (int y = 0; y < sizePx; ++y) {
        for (int x = 0; x < sizePx; ++x) {
            const float dx = static_cast<float>(x) - cx;
            const float dy = static_cast<float>(y) - cy;
            const float dist = std::sqrt(dx * dx + dy * dy);
            if (dist > outerR + 1.0f) continue;

            // 微晶圆形底托
            float bgAlpha = std::clamp(outerR + 0.6f - dist, 0.0f, 1.0f) * (dark ? 0.88f : 0.92f);
            float r = dark ? 24.0f / 255.0f : 252.0f / 255.0f;
            float g = dark ? 28.0f / 255.0f : 253.0f / 255.0f;
            float b = dark ? 38.0f / 255.0f : 255.0f / 255.0f;
            float a = bgAlpha;

            // 旋转 240 度强调色弧线
            const float ringDist = std::abs(dist - ringR);
            if (ringDist < ringHalfW + 0.8f) {
                float ang = std::atan2(dy, dx) - startRad;
                while (ang < 0.0f) ang += 6.2831853f;
                while (ang >= 6.2831853f) ang -= 6.2831853f;
                const float arcCov = std::clamp(ringHalfW + 0.5f - ringDist, 0.0f, 1.0f);
                if (ang <= 4.18879f) { // 240 deg
                    const float tailFade = 0.25f + 0.75f * (ang / 4.18879f);
                    const float fgA = arcCov * tailFade;
                    r = accent.r * fgA + r * (1.0f - fgA);
                    g = accent.g * fgA + g * (1.0f - fgA);
                    b = accent.b * fgA + b * (1.0f - fgA);
                    a = (std::max)(a, fgA);
                } else {
                    // 极淡轨道环
                    const float trA = arcCov * 0.14f;
                    const float trC = dark ? 1.0f : 0.06f;
                    r = trC * trA + r * (1.0f - trA);
                    g = trC * trA + g * (1.0f - trA);
                    b = trC * trA + b * (1.0f - trA);
                }
            }

            const size_t idx = (static_cast<size_t>(y) * static_cast<size_t>(sizePx) + static_cast<size_t>(x)) * 4u;
            const uint8_t outA = static_cast<uint8_t>(std::clamp(a * 255.0f, 0.0f, 255.0f));
            px[idx + 0] = static_cast<uint8_t>(std::clamp(b * outA, 0.0f, 255.0f));
            px[idx + 1] = static_cast<uint8_t>(std::clamp(g * outA, 0.0f, 255.0f));
            px[idx + 2] = static_cast<uint8_t>(std::clamp(r * outA, 0.0f, 255.0f));
            px[idx + 3] = outA;
        }
    }

    HGDIOBJ oldBmp = SelectObject(memDc, dib);
    SIZE wndSize{sizePx, sizePx};
    POINT srcPt{0, 0};
    BLENDFUNCTION bf{};
    bf.BlendOp = AC_SRC_OVER;
    bf.SourceConstantAlpha = 255;
    bf.AlphaFormat = AC_SRC_ALPHA;
    UpdateLayeredWindow(hwnd, screenDc, nullptr, &wndSize, memDc, &srcPt, 0, &bf, ULW_ALPHA);

    SelectObject(memDc, oldBmp);
    DeleteObject(dib);
    DeleteDC(memDc);
    ReleaseDC(nullptr, screenDc);
}

LRESULT CALLBACK spinnerWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_TIMER && wParam == kSpinnerTimerId) {
        g_spinner.angleDeg += 24.0f;
        if (g_spinner.angleDeg >= 360.0f) g_spinner.angleDeg -= 360.0f;
        paintSpinnerLayered(hwnd, g_spinner.angleDeg);
        return 0;
    }
    if (msg == WM_MOUSEACTIVATE) {
        return MA_NOACTIVATE;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

UINT cfExcludeMonitorProcessing() noexcept {
    static const UINT fmt = RegisterClipboardFormatW(L"ExcludeClipboardContentFromMonitorProcessing");
    return fmt;
}

UINT cfClipboardViewerIgnore() noexcept {
    static const UINT fmt = RegisterClipboardFormatW(L"Clipboard Viewer Ignore");
    return fmt;
}

UINT cfCanIncludeInClipboardHistory() noexcept {
    static const UINT fmt = RegisterClipboardFormatW(L"CanIncludeInClipboardHistory");
    return fmt;
}

void attachSilentClipboardMarkers() noexcept {
    if (const UINT f1 = cfExcludeMonitorProcessing()) {
        if (HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, sizeof(DWORD))) {
            if (auto* p = static_cast<DWORD*>(GlobalLock(h))) {
                *p = 1;
                GlobalUnlock(h);
                SetClipboardData(f1, h);
            } else {
                GlobalFree(h);
            }
        }
    }
    if (const UINT f2 = cfCanIncludeInClipboardHistory()) {
        if (HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, sizeof(DWORD))) {
            if (auto* p = static_cast<DWORD*>(GlobalLock(h))) {
                *p = 0;
                GlobalUnlock(h);
                SetClipboardData(f2, h);
            } else {
                GlobalFree(h);
            }
        }
    }
    if (const UINT f3 = cfClipboardViewerIgnore()) {
        if (HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, 2)) {
            if (auto* p = static_cast<char*>(GlobalLock(h))) {
                p[0] = 0;
                p[1] = 0;
                GlobalUnlock(h);
                SetClipboardData(f3, h);
            } else {
                GlobalFree(h);
            }
        }
    }
}

bool isSafeSnapshotFormat(UINT fmt) noexcept {
    // 跳过系统 GDI 句柄型与隐私标记型格式，仅备份内存块格式避免句柄悬空泄漏
    if (fmt == CF_BITMAP || fmt == CF_ENHMETAFILE || fmt == CF_METAFILEPICT ||
        fmt == CF_PALETTE || fmt == CF_OWNERDISPLAY) {
        return false;
    }
    if (fmt == cfExcludeMonitorProcessing() ||
        fmt == cfClipboardViewerIgnore() ||
        fmt == cfCanIncludeInClipboardHistory()) {
        return false;
    }
    return true;
}

bool openClipboardWithRetry(int attempts = 10) noexcept {
    for (int i = 0; i < attempts; ++i) {
        if (OpenClipboard(nullptr)) return true;
        Sleep(10);
    }
    return false;
}

std::wstring readClipboardUnicodeTextNow() noexcept {
    if (!openClipboardWithRetry(8)) return {};
    std::wstring result;
    HANDLE h = GetClipboardData(CF_UNICODETEXT);
    if (h) {
        if (const auto* ptr = static_cast<const wchar_t*>(GlobalLock(h))) {
            result.assign(ptr);
            GlobalUnlock(h);
        }
    }
    CloseClipboard();
    return result;
}

}  // namespace

InPlaceTextReplacer& InPlaceTextReplacer::instance() {
    static InPlaceTextReplacer inst;
    return inst;
}

InPlaceTextReplacer::~InPlaceTextReplacer() {
    shutdown();
}

void InPlaceTextReplacer::shutdown() {
    m_requestSeq.fetch_add(1, std::memory_order_acq_rel);
    hideProgressSpinner();
}

void InPlaceTextReplacer::showProgressSpinner(POINT anchorPt) {
    tools3000::core::MainThreadDispatcher::instance().post([anchorPt]() {
        HINSTANCE hInst = GetModuleHandleW(nullptr);
        if (!g_spinner.registered) {
            WNDCLASSEXW wc{};
            wc.cbSize = sizeof(wc);
            wc.lpfnWndProc = spinnerWndProc;
            wc.hInstance = hInst;
            wc.lpszClassName = kSpinnerClassName;
            RegisterClassExW(&wc);
            g_spinner.registered = true;
        }
        if (!g_spinner.hwnd || !IsWindow(g_spinner.hwnd)) {
            g_spinner.hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                kSpinnerClassName,
                L"",
                WS_POPUP,
                anchorPt.x + 14,
                anchorPt.y + 14,
                24,
                24,
                nullptr,
                nullptr,
                hInst,
                nullptr);
        }
        if (!g_spinner.hwnd) return;
        g_spinner.angleDeg = 0.0f;
        SetWindowPos(
            g_spinner.hwnd,
            HWND_TOPMOST,
            anchorPt.x + 14,
            anchorPt.y + 14,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        paintSpinnerLayered(g_spinner.hwnd, g_spinner.angleDeg);
        SetTimer(g_spinner.hwnd, kSpinnerTimerId, 16, nullptr);
    });
}

void InPlaceTextReplacer::hideProgressSpinner() {
    tools3000::core::MainThreadDispatcher::instance().post([]() {
        if (g_spinner.hwnd && IsWindow(g_spinner.hwnd)) {
            KillTimer(g_spinner.hwnd, kSpinnerTimerId);
            DestroyWindow(g_spinner.hwnd);
        }
        g_spinner.hwnd = nullptr;
    });
}

FocusFingerprint InPlaceTextReplacer::captureFocusFingerprint(HWND preferredHwnd) noexcept {
    FocusFingerprint fp{};
    HWND fg = (preferredHwnd && IsWindow(preferredHwnd)) ? preferredHwnd : GetForegroundWindow();
    if (!fg || !IsWindow(fg)) return fp;
    fp.foregroundHwnd = fg;
    DWORD pid = 0;
    fp.guiThreadId = GetWindowThreadProcessId(fg, &pid);
    GUITHREADINFO gti{};
    gti.cbSize = sizeof(gti);
    if (fp.guiThreadId != 0 && GetGUIThreadInfo(fp.guiThreadId, &gti)) {
        fp.focusControlHwnd = gti.hwndFocus ? gti.hwndFocus : gti.hwndActive;
    }
    return fp;
}

bool InPlaceTextReplacer::isLikelyReadOnlyControlType(long controlTypeId) noexcept {
    switch (controlTypeId) {
        case UIA_TextControlTypeId:
        case UIA_HyperlinkControlTypeId:
        case UIA_ImageControlTypeId:
        case UIA_ButtonControlTypeId:
        case UIA_ListItemControlTypeId:
        case UIA_TreeItemControlTypeId:
        case UIA_MenuItemControlTypeId:
        case UIA_TabItemControlTypeId:
        case UIA_HeaderItemControlTypeId:
        case UIA_StatusBarControlTypeId:
            return true;
        default:
            return false;
    }
}

bool InPlaceTextReplacer::probeFocusedControlEditable(
    FocusFingerprint* outFp,
    bool* outConfirmedReadOnly) noexcept {
    if (outConfirmedReadOnly) *outConfirmedReadOnly = false;
    const FocusFingerprint fp = captureFocusFingerprint();
    if (outFp) *outFp = fp;

    // 1. 经典 Win32 Edit / RichEdit 快速无 COM 探测
    if (fp.focusControlHwnd && IsWindow(fp.focusControlHwnd)) {
        wchar_t cls[64] = {};
        if (GetClassNameW(fp.focusControlHwnd, cls, 64) > 0) {
            if (_wcsicmp(cls, L"Edit") == 0 ||
                wcsstr(cls, L"RichEdit") != nullptr ||
                wcsstr(cls, L"RICHEDIT") != nullptr) {
                const LONG_PTR style = GetWindowLongPtrW(fp.focusControlHwnd, GWL_STYLE);
                const bool ro = (style & ES_READONLY) != 0;
                if (outConfirmedReadOnly) *outConfirmedReadOnly = ro;
                return !ro;
            }
        }
    }

    // 2. UI Automation 通用探测（支持 Electron/Chromium/WPF/WinUI/Office）
    const HRESULT coHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needUninit = (coHr == S_OK || coHr == S_FALSE);
    bool editable = true;
    bool confirmedReadOnly = false;
    try {
        Microsoft::WRL::ComPtr<IUIAutomation> uia;
        if (SUCCEEDED(CoCreateInstance(CLSID_CUIAutomation, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&uia))) && uia) {
            Microsoft::WRL::ComPtr<IUIAutomationElement> focused;
            if (SUCCEEDED(uia->GetFocusedElement(&focused)) && focused) {
                CONTROLTYPEID ctrlType = 0;
                focused->get_CurrentControlType(&ctrlType);

                VARIANT vHasVal{};
                VariantInit(&vHasVal);
                bool hasValuePattern = false;
                if (SUCCEEDED(focused->GetCurrentPropertyValue(UIA_IsValuePatternAvailablePropertyId, &vHasVal))) {
                    hasValuePattern = (vHasVal.vt == VT_BOOL && vHasVal.boolVal == VARIANT_TRUE);
                }
                VariantClear(&vHasVal);

                if (hasValuePattern) {
                    VARIANT vRo{};
                    VariantInit(&vRo);
                    if (SUCCEEDED(focused->GetCurrentPropertyValue(UIA_ValueIsReadOnlyPropertyId, &vRo))) {
                        if (vRo.vt == VT_BOOL && vRo.boolVal == VARIANT_TRUE) {
                            confirmedReadOnly = true;
                            editable = false;
                        }
                    }
                    VariantClear(&vRo);
                } else {
                    BOOL isEnabled = TRUE;
                    (void)focused->get_CurrentIsEnabled(&isEnabled);
                    BOOL isFocusable = TRUE;
                    (void)focused->get_CurrentIsKeyboardFocusable(&isFocusable);

                    if (!isEnabled || !isFocusable || isLikelyReadOnlyControlType(ctrlType)) {
                        confirmedReadOnly = true;
                        editable = false;
                    } else if (ctrlType == UIA_DocumentControlTypeId) {
                        // 浏览器网页正文 / PDF 视图常暴露为无 ValuePattern 的 UIA_DocumentControlTypeId：
                        // 仅当 TextPattern 明确声明 IsReadOnly == FALSE（如富文本编辑器/Word/contenteditable）才允许原位替换，
                        // 其余一律判定只读并无缝降级弹出划词翻译浮窗，彻底消灭“浏览器里按了毫无反应”。
                        bool documentConfirmedEditable = false;
                        Microsoft::WRL::ComPtr<IUIAutomationTextPattern> textPat;
                        if (SUCCEEDED(focused->GetCurrentPatternAs(UIA_TextPatternId, IID_PPV_ARGS(&textPat))) && textPat) {
                            Microsoft::WRL::ComPtr<IUIAutomationTextRange> probeRange;
                            Microsoft::WRL::ComPtr<IUIAutomationTextRangeArray> selArr;
                            if (SUCCEEDED(textPat->GetSelection(&selArr)) && selArr) {
                                int selLen = 0;
                                if (SUCCEEDED(selArr->get_Length(&selLen)) && selLen > 0) {
                                    (void)selArr->GetElement(0, &probeRange);
                                }
                            }
                            if (!probeRange) {
                                (void)textPat->get_DocumentRange(&probeRange);
                            }
                            if (probeRange) {
                                VARIANT vTextRo{};
                                VariantInit(&vTextRo);
                                if (SUCCEEDED(probeRange->GetAttributeValue(UIA_IsReadOnlyAttributeId, &vTextRo))) {
                                    if (vTextRo.vt == VT_BOOL && vTextRo.boolVal == VARIANT_FALSE) {
                                        documentConfirmedEditable = true;
                                    }
                                }
                                VariantClear(&vTextRo);
                            }
                        }
                        if (!documentConfirmedEditable) {
                            confirmedReadOnly = true;
                            editable = false;
                        }
                    }
                }
            }
        }
    } catch (...) {
    }
    if (needUninit) CoUninitialize();
    if (outConfirmedReadOnly) *outConfirmedReadOnly = confirmedReadOnly;
    return editable;
}

bool InPlaceTextReplacer::verifyFocusFingerprint(
    const FocusFingerprint& before,
    const FocusFingerprint& after) noexcept {
    if (!before.foregroundHwnd || !after.foregroundHwnd) return false;
    if (before.foregroundHwnd != after.foregroundHwnd) return false;
    if (before.guiThreadId != 0 && after.guiThreadId != 0 && before.guiThreadId != after.guiThreadId) {
        return false;
    }
    if (before.focusControlHwnd != nullptr && after.focusControlHwnd != nullptr &&
        before.focusControlHwnd != after.focusControlHwnd) {
        return false;
    }
    return true;
}

InPlaceReplaceOutcome InPlaceTextReplacer::decideReplaceOutcome(
    bool hasTransformedText,
    bool confirmedReadOnly,
    bool focusStillMatches,
    bool fallbackPopupOnReadOnly) noexcept {
    if (!hasTransformedText) {
        return InPlaceReplaceOutcome::AbortEmpty;
    }
    if (confirmedReadOnly) {
        return fallbackPopupOnReadOnly
            ? InPlaceReplaceOutcome::FallbackPopup
            : InPlaceReplaceOutcome::FallbackClipboardToast;
    }
    if (!focusStillMatches) {
        return InPlaceReplaceOutcome::FallbackClipboardToast;
    }
    return InPlaceReplaceOutcome::PasteInPlace;
}

std::vector<ClipboardFormatBlob> InPlaceTextReplacer::snapshotClipboardLocked() noexcept {
    std::vector<ClipboardFormatBlob> blobs;
    if (!openClipboardWithRetry(8)) return blobs;

    constexpr size_t kMaxSingleFormatBytes = 8u * 1024u * 1024u;
    UINT fmt = 0;
    while ((fmt = EnumClipboardFormats(fmt)) != 0) {
        if (!isSafeSnapshotFormat(fmt)) continue;
        HANDLE h = GetClipboardData(fmt);
        if (!h) continue;
        const SIZE_T sz = GlobalSize(h);
        if (sz == 0 || sz > kMaxSingleFormatBytes) continue;
        const void* ptr = GlobalLock(h);
        if (!ptr) continue;
        ClipboardFormatBlob blob;
        blob.format = fmt;
        blob.bytes.resize(sz);
        std::memcpy(blob.bytes.data(), ptr, sz);
        GlobalUnlock(h);
        blobs.push_back(std::move(blob));
    }
    CloseClipboard();
    return blobs;
}

void InPlaceTextReplacer::restoreClipboardSnapshot(const std::vector<ClipboardFormatBlob>& snapshot) noexcept {
    if (!openClipboardWithRetry(10)) return;
    EmptyClipboard();
    for (const auto& blob : snapshot) {
        if (blob.bytes.empty()) continue;
        HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, blob.bytes.size());
        if (!h) continue;
        if (void* ptr = GlobalLock(h)) {
            std::memcpy(ptr, blob.bytes.data(), blob.bytes.size());
            GlobalUnlock(h);
            if (!SetClipboardData(blob.format, h)) {
                GlobalFree(h);
            }
        } else {
            GlobalFree(h);
        }
    }
    CloseClipboard();
}

bool InPlaceTextReplacer::writeTextToClipboardSilently(const std::wstring& wideText) noexcept {
    if (!openClipboardWithRetry(10)) return false;
    EmptyClipboard();
    const size_t bytes = (wideText.size() + 1) * sizeof(wchar_t);
    HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (!h) {
        CloseClipboard();
        return false;
    }
    if (void* ptr = GlobalLock(h)) {
        std::memcpy(ptr, wideText.c_str(), bytes);
        GlobalUnlock(h);
        if (!SetClipboardData(CF_UNICODETEXT, h)) {
            GlobalFree(h);
            CloseClipboard();
            return false;
        }
    } else {
        GlobalFree(h);
        CloseClipboard();
        return false;
    }
    attachSilentClipboardMarkers();
    CloseClipboard();
    return true;
}

void InPlaceTextReplacer::waitForTriggerModifiersReleased(uint32_t maxWaitMs) noexcept {
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(maxWaitMs);
    const WORD mods[] = {VK_LMENU, VK_RMENU, VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN, VK_LCONTROL, VK_RCONTROL};
    while (std::chrono::steady_clock::now() < deadline) {
        bool anyDown = false;
        for (WORD vk : mods) {
            if ((GetAsyncKeyState(vk) & 0x8000) != 0) {
                anyDown = true;
                break;
            }
        }
        if (!anyDown) return;
        Sleep(12);
    }
    // 超时仍有触发修饰键按住（用户长按热键），执行精准软释放（Alt 加 VK_F24 掩护键并间隔 25ms）防止触发浏览器菜单栏吞掉 Ctrl+C
    std::vector<INPUT> releases;
    const bool altHeld = ((GetAsyncKeyState(VK_LMENU) & 0x8000) != 0) ||
                         ((GetAsyncKeyState(VK_RMENU) & 0x8000) != 0) ||
                         ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0);
    if (altHeld) {
        constexpr ULONG_PTR kInternalKbTag = 0x54334B42u;
        INPUT f24Down{};
        f24Down.type = INPUT_KEYBOARD;
        f24Down.ki.wVk = VK_F24;
        f24Down.ki.dwExtraInfo = kInternalKbTag;
        INPUT f24Up = f24Down;
        f24Up.ki.dwFlags = KEYEVENTF_KEYUP;
        releases.push_back(f24Down);
        releases.push_back(f24Up);
    }
    for (WORD vk : mods) {
        if ((GetAsyncKeyState(vk) & 0x8000) != 0) {
            INPUT in{};
            in.type = INPUT_KEYBOARD;
            in.ki.wVk = vk;
            in.ki.dwFlags = KEYEVENTF_KEYUP;
            releases.push_back(in);
        }
    }
    if (!releases.empty()) {
        SendInput(static_cast<UINT>(releases.size()), releases.data(), sizeof(INPUT));
        Sleep(25);
    }
}

void InPlaceTextReplacer::sendCtrlKeyCombo(WORD vk) noexcept {
    INPUT inputs[4]{};
    inputs[0].type = INPUT_KEYBOARD;
    inputs[0].ki.wVk = VK_CONTROL;
    inputs[1].type = INPUT_KEYBOARD;
    inputs[1].ki.wVk = vk;
    inputs[2].type = INPUT_KEYBOARD;
    inputs[2].ki.wVk = vk;
    inputs[2].ki.dwFlags = KEYEVENTF_KEYUP;
    inputs[3].type = INPUT_KEYBOARD;
    inputs[3].ki.wVk = VK_CONTROL;
    inputs[3].ki.dwFlags = KEYEVENTF_KEYUP;
    SendInput(4, inputs, sizeof(INPUT));
}

uint32_t InPlaceTextReplacer::pasteHoldMsForProcess(std::wstring_view exeFileName) noexcept {
    return tools3000::core::WinUtils::isLateClipboardProcessName(exeFileName) ? 1000u : 200u;
}

bool InPlaceTextReplacer::selectionStillMatches(
    std::string_view expectedUtf8,
    std::string_view recapturedUtf8) noexcept {
    auto normalize = [](std::string_view s) -> std::string {
        std::string out;
        out.reserve(s.size());
        for (size_t i = 0; i < s.size(); ++i) {
            if (s[i] == '\r') {
                if (i + 1 < s.size() && s[i + 1] == '\n') {
                    ++i;
                }
                out.push_back('\n');
            } else {
                out.push_back(s[i]);
            }
        }
        size_t start = 0;
        while (start < out.size() && (out[start] == ' ' || out[start] == '\t' || out[start] == '\n')) {
            ++start;
        }
        size_t end = out.size();
        while (end > start && (out[end - 1] == ' ' || out[end - 1] == '\t' || out[end - 1] == '\n')) {
            --end;
        }
        return out.substr(start, end - start);
    };
    const std::string a = normalize(expectedUtf8);
    const std::string b = normalize(recapturedUtf8);
    return !a.empty() && a == b;
}

std::string InPlaceTextReplacer::captureSelectedTextWithSnapshot(
    HWND targetHwnd,
    std::vector<ClipboardFormatBlob>& outSavedSnapshot) noexcept {
    const std::wstring targetExe = targetHwnd
        ? tools3000::core::WinUtils::utf8ToWstring(
              tools3000::core::WinUtils::getProcessNameFromWindow(targetHwnd))
        : std::wstring{};
    const bool isLateIm = tools3000::core::WinUtils::isLateClipboardProcessName(targetExe);

    auto& clipMgr = tools3000::clipboard::ClipboardManager::instance();
    clipMgr.beginInternalClipboardBypass();
    outSavedSnapshot = snapshotClipboardLocked();

    const DWORD seqBefore = GetClipboardSequenceNumber();
    waitForTriggerModifiersReleased(160);
    sendCtrlKeyCombo('C');

    std::wstring captured;
    const int maxSeqSteps = isLateIm ? 60 : 28;
    for (int i = 0; i < maxSeqSteps; ++i) {
        Sleep(10);
        if (GetClipboardSequenceNumber() != seqBefore) {
            captured = readClipboardUnicodeTextNow();
            if (captured.empty() && isLateIm) {
                // 兼容微信/企微先清空或先写私有格式再补写 CF_UNICODETEXT 的分步写入
                for (int retry = 0; retry < 30; ++retry) {
                    Sleep(10);
                    captured = readClipboardUnicodeTextNow();
                    if (!captured.empty()) {
                        break;
                    }
                }
            }
            break;
        }
    }
    // 立刻还原原剪贴板（翻译耗时期间不污染用户剪贴板），并在粘贴阶段再执行二次保护写入
    restoreClipboardSnapshot(outSavedSnapshot);
    clipMgr.endInternalClipboardBypass(GetClipboardSequenceNumber());

    return tools3000::core::WinUtils::wstringToUtf8(captured);
}

void InPlaceTextReplacer::triggerSilentTranslateReplace(POINT cursorPt, HWND preferredHwnd) {
    runTransformAndReplaceAsync(
        [](const std::string& selectedUtf8) -> tools3000::core::TextTransformResult {
            tools3000::core::WorkflowDefinition wf;
            wf.id = "preset.translate_replace";
            wf.steps = {"trim_text", "translate"};
            wf.targetLang = "auto";
            return tools3000::core::ActionPipelineEngine::instance().runTextSteps(wf, selectedUtf8);
        },
        cursorPt,
        preferredHwnd,
        /*fallbackPopupOnReadOnly=*/true,
        /*isPureTranslate=*/true);
}

void InPlaceTextReplacer::triggerSilentChineseConvertReplace(POINT cursorPt, HWND preferredHwnd) {
    const uint64_t reqId = m_requestSeq.fetch_add(1, std::memory_order_acq_rel) + 1;

    std::thread([this, reqId, cursorPt, preferredHwnd]() {
        try {
            FocusFingerprint beforeFp = captureFocusFingerprint(preferredHwnd);
            bool confirmedReadOnly = false;
            (void)probeFocusedControlEditable(&beforeFp, &confirmedReadOnly);

            std::vector<ClipboardFormatBlob> savedSnapshot;
            const std::string selectedUtf8 = captureSelectedTextWithSnapshot(beforeFp.foregroundHwnd, savedSnapshot);
            const std::string sanitized = QuickTranslatePopupWindow::sanitizeAndTrimInput(selectedUtf8, 8000);
            if (sanitized.empty()) {
                const std::wstring msg = tools3000::core::UiI18n::trW(
                    L"未检测到选中文本，请先选中需要转换的中文",
                    L"No selected text detected to convert");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            if (m_requestSeq.load(std::memory_order_acquire) != reqId) {
                return;
            }

            const auto profileStr = tools3000::core::ConfigManager::instance().get<std::string>(
                "/translate/zhConvertProfile", "standard");
            const auto profile = tools3000::core::text::ChineseScriptConverter::parseProfile(profileStr);
            const std::wstring wideInput = tools3000::core::WinUtils::utf8ToWstring(sanitized);
            const auto conv = tools3000::core::text::ChineseScriptConverter::convert(
                wideInput,
                tools3000::core::text::ChineseConvertDirection::Auto,
                profile);

            if (!conv.changed || conv.text.empty()) {
                const std::wstring msg = tools3000::core::UiI18n::trW(
                    L"选中文本无需简繁转换",
                    L"Selected text does not need Simplified/Traditional conversion");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            const FocusFingerprint afterFp = captureFocusFingerprint();
            const bool focusMatches = verifyFocusFingerprint(beforeFp, afterFp);
            const auto outcome = decideReplaceOutcome(true, confirmedReadOnly, focusMatches, true);

            if (outcome == InPlaceReplaceOutcome::FallbackPopup) {
                const HWND srcHwnd = beforeFp.foregroundHwnd;
                tools3000::core::MainThreadDispatcher::instance().post([sanitized, cursorPt, srcHwnd]() {
                    QuickTranslatePopupWindow::instance().convertChineseTextAsync(sanitized, cursorPt, srcHwnd);
                });
                return;
            }

            if (outcome == InPlaceReplaceOutcome::FallbackClipboardToast) {
                writeTextToClipboardSilently(conv.text);
                const std::wstring msg = tools3000::core::UiI18n::trW(
                    L"焦点已切换，已取消自动粘贴并将简繁转换结果写入剪贴板",
                    L"Focus changed; skipped auto-paste and copied conversion result to clipboard");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            if (outcome == InPlaceReplaceOutcome::PasteInPlace) {
                const std::wstring targetExe = tools3000::core::WinUtils::utf8ToWstring(
                    tools3000::core::WinUtils::getProcessNameFromWindow(beforeFp.foregroundHwnd));
                const uint32_t holdMs = pasteHoldMsForProcess(targetExe);

                auto& clipMgr = tools3000::clipboard::ClipboardManager::instance();
                clipMgr.beginInternalClipboardBypass();
                const auto prePasteSnapshot = snapshotClipboardLocked();
                bool pasted = false;
                if (writeTextToClipboardSilently(conv.text)) {
                    waitForTriggerModifiersReleased(100);
                    sendCtrlKeyCombo('V');
                    Sleep(holdMs);
                    pasted = true;
                }
                restoreClipboardSnapshot(prePasteSnapshot);
                clipMgr.endInternalClipboardBypass(GetClipboardSequenceNumber());

                if (pasted) {
                    const std::wstring toast = (conv.targetScript == tools3000::core::text::ChineseScriptKind::Traditional)
                        ? tools3000::core::UiI18n::trW(L"已转换为繁体中文", L"Converted to Traditional Chinese")
                        : tools3000::core::UiI18n::trW(L"已转换为简体中文", L"Converted to Simplified Chinese");
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toast});
                }
            }
        } catch (const std::exception& ex) {
            LOG_ERROR("InPlaceTextReplacer: exception during silent Chinese conversion: {}", ex.what());
        } catch (...) {
            LOG_ERROR("InPlaceTextReplacer: unknown exception during silent Chinese conversion");
        }
    }).detach();
}

void InPlaceTextReplacer::replaceSelectionInWindowAsync(
    HWND targetHwnd,
    const std::string& replacementUtf8,
    const std::string& expectedSelectionUtf8) {
    if (replacementUtf8.empty()) {
        return;
    }
    const std::wstring wideOut = tools3000::core::WinUtils::utf8ToWstring(replacementUtf8);
    std::thread([targetHwnd, wideOut, expectedSelectionUtf8]() {
        try {
            if (!targetHwnd || !IsWindow(targetHwnd)) {
                writeTextToClipboardSilently(wideOut);
                const std::wstring msg = tools3000::core::UiI18n::trW(
                    L"原窗口已关闭，结果已复制到剪贴板",
                    L"Source window closed; result copied to clipboard");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            tools3000::core::WinUtils::activateWindowForeground(targetHwnd);
            bool focused = false;
            for (int i = 0; i < 20; ++i) {
                Sleep(15);
                if (GetForegroundWindow() == targetHwnd) {
                    focused = true;
                    break;
                }
            }
            if (!focused) {
                writeTextToClipboardSilently(wideOut);
                const std::wstring msg = tools3000::core::UiI18n::trW(
                    L"焦点已切换，已取消自动粘贴并将简繁转换结果写入剪贴板",
                    L"Focus changed; skipped auto-paste and copied conversion result to clipboard");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            Sleep(40);
            if (!expectedSelectionUtf8.empty()) {
                std::vector<ClipboardFormatBlob> verifySnap;
                const std::string recaptured = captureSelectedTextWithSnapshot(targetHwnd, verifySnap);
                if (!selectionStillMatches(expectedSelectionUtf8, recaptured)) {
                    writeTextToClipboardSilently(wideOut);
                    const std::wstring msg = tools3000::core::UiI18n::trW(
                        L"目标选区已取消，结果已复制到剪贴板，请直接粘贴",
                        L"Target selection cleared; result copied to clipboard");
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                    return;
                }
            }

            const std::wstring targetExe = tools3000::core::WinUtils::utf8ToWstring(
                tools3000::core::WinUtils::getProcessNameFromWindow(targetHwnd));
            const uint32_t holdMs = pasteHoldMsForProcess(targetExe);

            auto& clipMgr = tools3000::clipboard::ClipboardManager::instance();
            clipMgr.beginInternalClipboardBypass();
            const auto prePasteSnapshot = snapshotClipboardLocked();
            if (writeTextToClipboardSilently(wideOut)) {
                waitForTriggerModifiersReleased(100);
                sendCtrlKeyCombo('V');
                Sleep(holdMs);
            }
            restoreClipboardSnapshot(prePasteSnapshot);
            clipMgr.endInternalClipboardBypass(GetClipboardSequenceNumber());
        } catch (const std::exception& ex) {
            LOG_ERROR("InPlaceTextReplacer: exception during replaceSelectionInWindowAsync: {}", ex.what());
        } catch (...) {
            LOG_ERROR("InPlaceTextReplacer: unknown exception during replaceSelectionInWindowAsync");
        }
    }).detach();
}

void InPlaceTextReplacer::triggerTripleSpaceLineTranslate(POINT cursorPt, HWND preferredHwnd) {
    const uint64_t reqId = m_requestSeq.fetch_add(1, std::memory_order_acq_rel) + 1;

    std::thread([this, reqId, cursorPt, preferredHwnd]() {
        try {
            // 护栏 2 + 3（前置强校验）：确认当前前景与焦点控件确实可编辑且绝非只读，否则直接静默中止，绝不发 Backspace
            FocusFingerprint beforeFp = captureFocusFingerprint(preferredHwnd);
            if (!beforeFp.foregroundHwnd || !IsWindow(beforeFp.foregroundHwnd)) {
                return;
            }
            if (tools3000::core::WinUtils::isDesktopWindow(beforeFp.foregroundHwnd) ||
                tools3000::core::WinUtils::isTaskbarWindow(beforeFp.foregroundHwnd)) {
                return;
            }
            if (preferredHwnd && IsWindow(preferredHwnd)) {
                const FocusFingerprint liveFp = captureFocusFingerprint();
                if (liveFp.foregroundHwnd != preferredHwnd) {
                    return;
                }
            }

            FocusFingerprint probedFp{};
            bool confirmedReadOnly = false;
            const bool editable = probeFocusedControlEditable(&probedFp, &confirmedReadOnly);
            if (!editable || confirmedReadOnly) {
                LOG_DEBUG("InPlaceTextReplacer: triple-space aborted because focused control is read-only or non-editable");
                return;
            }
            if (probedFp.foregroundHwnd) {
                beforeFp = probedFp;
            }

            // 护栏 4：释放残余修饰键
            waitForTriggerModifiersReleased(120);
            if (!verifyFocusFingerprint(beforeFp, captureFocusFingerprint())) {
                return;
            }

            // 清除刚敲入的 3 个触发空格
            for (int i = 0; i < 3; ++i) {
                INPUT bk[2]{};
                bk[0].type = INPUT_KEYBOARD;
                bk[0].ki.wVk = VK_BACK;
                bk[1].type = INPUT_KEYBOARD;
                bk[1].ki.wVk = VK_BACK;
                bk[1].ki.dwFlags = KEYEVENTF_KEYUP;
                SendInput(2, bk, sizeof(INPUT));
                Sleep(8);
            }
            Sleep(20);

            if (!verifyFocusFingerprint(beforeFp, captureFocusFingerprint())) {
                return;
            }

            // 护栏 1：剪贴板全格式快照保护 + Shift+Home 选中当前行 + Ctrl+C 捕获并立刻还原剪贴板
            auto& clipMgr = tools3000::clipboard::ClipboardManager::instance();
            clipMgr.beginInternalClipboardBypass();
            const auto savedSnapshot = snapshotClipboardLocked();
            const DWORD seqBefore = GetClipboardSequenceNumber();

            INPUT selHome[4]{};
            selHome[0].type = INPUT_KEYBOARD;
            selHome[0].ki.wVk = VK_LSHIFT;
            selHome[1].type = INPUT_KEYBOARD;
            selHome[1].ki.wVk = VK_HOME;
            selHome[1].ki.dwFlags = KEYEVENTF_EXTENDEDKEY;
            selHome[2].type = INPUT_KEYBOARD;
            selHome[2].ki.wVk = VK_HOME;
            selHome[2].ki.dwFlags = KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP;
            selHome[3].type = INPUT_KEYBOARD;
            selHome[3].ki.wVk = VK_LSHIFT;
            selHome[3].ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(4, selHome, sizeof(INPUT));
            Sleep(25);

            sendCtrlKeyCombo('C');

            std::wstring capturedLine;
            for (int i = 0; i < 28; ++i) {
                Sleep(10);
                if (GetClipboardSequenceNumber() != seqBefore) {
                    capturedLine = readClipboardUnicodeTextNow();
                    break;
                }
            }
            restoreClipboardSnapshot(savedSnapshot);
            clipMgr.endInternalClipboardBypass(GetClipboardSequenceNumber());

            const std::string sanitized = QuickTranslatePopupWindow::sanitizeAndTrimInput(
                tools3000::core::WinUtils::wstringToUtf8(capturedLine), 4000);
            if (sanitized.empty()) {
                return;
            }

            // 护栏 5：在光标旁展示 20px 鼠标穿透旋转微环（0 焦点抢夺）
            showProgressSpinner(cursorPt);

            tools3000::core::WorkflowDefinition wf;
            wf.id = "preset.translate_replace";
            wf.steps = {"trim_text", "translate"};
            wf.targetLang = "auto";
            const auto res = tools3000::core::ActionPipelineEngine::instance().runTextSteps(wf, sanitized);
            hideProgressSpinner();

            if (m_requestSeq.load(std::memory_order_acquire) != reqId) {
                return;
            }
            if (!res.success || res.output.empty()) {
                const std::wstring msg = formatTransformFailureToastW(
                    res, /*isPureTranslate=*/true, tools3000::core::isUiLanguageChinese());
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            // 沉淀历史记录
            tools3000::core::translate::TranslateVault::instance().addHistory(
                sanitized, res.output, "auto", "auto", res.providerUsed);

            // 护栏 2 终检：对比翻译前后前景窗口 & 焦点控件指纹完全未变才执行粘贴
            const FocusFingerprint afterFp = captureFocusFingerprint();
            const bool focusMatches = verifyFocusFingerprint(beforeFp, afterFp);
            const std::wstring wideOut = tools3000::core::WinUtils::utf8ToWstring(res.output);
            if (!focusMatches) {
                writeTextToClipboardSilently(wideOut);
                const std::wstring msg = tools3000::core::UiI18n::trW(
                    L"焦点已切换，已取消自动粘贴并将译文写入剪贴板",
                    L"Focus changed; skipped auto-paste and copied translation to clipboard");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            const std::wstring targetExe = tools3000::core::WinUtils::utf8ToWstring(
                tools3000::core::WinUtils::getProcessNameFromWindow(beforeFp.foregroundHwnd));
            const uint32_t holdMs = pasteHoldMsForProcess(targetExe);

            clipMgr.beginInternalClipboardBypass();
            const auto prePasteSnapshot = snapshotClipboardLocked();
            if (writeTextToClipboardSilently(wideOut)) {
                waitForTriggerModifiersReleased(100);
                sendCtrlKeyCombo('V');
                Sleep(holdMs);
            }
            restoreClipboardSnapshot(prePasteSnapshot);
            clipMgr.endInternalClipboardBypass(GetClipboardSequenceNumber());
            LOG_INFO("InPlaceTextReplacer: triple-space line translate replaced successfully (inChars={}, outChars={})",
                     sanitized.size(), res.output.size());
        } catch (const std::exception& ex) {
            hideProgressSpinner();
            LOG_ERROR("InPlaceTextReplacer: exception during triple-space translate: {}", ex.what());
        } catch (...) {
            hideProgressSpinner();
            LOG_ERROR("InPlaceTextReplacer: unknown exception during triple-space translate");
        }
    }).detach();
}

std::wstring InPlaceTextReplacer::formatTransformFailureToastW(
    const tools3000::core::TextTransformResult& res,
    bool isPureTranslate,
    bool isChineseUi) {
    auto compactUtf8 = [](std::string_view raw, size_t maxBytes) -> std::string {
        const std::string clean = tools3000::core::WinUtils::sanitizeUtf8(raw);
        std::string flat;
        flat.reserve(clean.size());
        bool prevSp = false;
        for (unsigned char ch : clean) {
            if (ch == '\r' || ch == '\n' || ch == '\t' || ch == ' ') {
                if (!flat.empty() && !prevSp) {
                    flat.push_back(' ');
                    prevSp = true;
                }
            } else if (ch >= 0x20u && ch != 0x7Fu) {
                flat.push_back(static_cast<char>(ch));
                prevSp = false;
            }
        }
        while (!flat.empty() && flat.back() == ' ') flat.pop_back();
        if (flat.size() <= maxBytes) return flat;
        return tools3000::core::WinUtils::truncateUtf8Head(flat, maxBytes) + "...";
    };

    const std::string err = compactUtf8(res.error, 180);
    const std::string stderrBrief = compactUtf8(res.stderrOutput, 160);
    const std::string failedStep = compactUtf8(res.failedStep, 48);

    if (err.empty() && stderrBrief.empty() && res.exitCode == 0) {
        if (isPureTranslate) {
            return tools3000::core::UiI18n::trW(
                L"静默翻译失败，请检查翻译设置或网络状态",
                L"Silent translation failed. Check translation settings or network.");
        }
        return tools3000::core::UiI18n::trW(
            L"动作流执行未产生有效输出",
            L"Action workflow produced no output");
    }

    auto toWide = [](const std::string& s) {
        return tools3000::core::WinUtils::utf8ToWstring(s);
    };

    // 1. 外部脚本精准错误分类与 stderr/退出码摘要
    const bool isExternalScriptErr =
        failedStep == "external_script" ||
        err.rfind("external_script_", 0) == 0 ||
        err.rfind("interpreter_not_found:", 0) == 0 ||
        err == "invalid_interpreter_path" ||
        err == "script_file_not_found" ||
        err == "pipe_create_failed" ||
        err == "temp_script_write_failed" ||
        err.rfind("create_process_failed:", 0) == 0;
    if (isExternalScriptErr) {
        if (err == "external_script_empty") {
            return isChineseUi
                ? L"外部脚本执行失败: 未配置脚本路径或内联代码"
                : L"External script failed: script path or inline code is empty";
        }
        if (err == "external_script_timeout") {
            return isChineseUi
                ? L"外部脚本执行超时，已强制终止子进程树"
                : L"External script timed out and process tree was terminated";
        }
        if (err == "script_file_not_found") {
            return isChineseUi
                ? L"外部脚本执行失败: 找不到指定的脚本文件"
                : L"External script failed: script file not found";
        }
        if (err == "invalid_interpreter_path") {
            return isChineseUi
                ? L"外部脚本执行失败: 自定义解释器路径无效或包含非法字符"
                : L"External script failed: custom interpreter path is invalid or unsafe";
        }
        if (err.rfind("interpreter_not_found:", 0) == 0) {
            const std::string interp = err.substr(std::strlen("interpreter_not_found:"));
            return (isChineseUi ? L"外部脚本执行失败: 未找到解释器 " : L"External script failed: interpreter not found: ") +
                   toWide(interp.empty() ? "auto" : interp);
        }
        std::string detail = stderrBrief;
        if (detail.empty()) {
            constexpr std::string_view kPrefix = "external_script_failed:";
            if (err.rfind(kPrefix, 0) == 0) {
                detail = compactUtf8(std::string_view(err).substr(kPrefix.size()), 160);
            } else {
                detail = err;
            }
        }
        if (res.exitCode != 0) {
            const std::string codeTag = "exit " + std::to_string(res.exitCode);
            if (detail.empty()) {
                detail = codeTag;
            } else if (detail.find(std::to_string(res.exitCode)) == std::string::npos) {
                detail += " (" + codeTag + ")";
            }
        }
        return (isChineseUi ? L"外部脚本执行失败: " : L"External script failed: ") + toWide(detail);
    }

    // 2. Lua 脚本精准报错
    const bool isLuaErr =
        failedStep == "lua_inline" ||
        failedStep.rfind("lua:", 0) == 0 ||
        err.rfind("lua_", 0) == 0;
    if (isLuaErr) {
        if (err == "lua_script_empty") {
            return isChineseUi
                ? L"Lua 脚本执行失败: 未填写脚本代码"
                : L"Lua script failed: script code is empty";
        }
        if (err == "lua_inline_timeout") {
            return isChineseUi
                ? L"Lua 脚本执行超时（已触发 5 秒沙箱中断）"
                : L"Lua script timed out (5s sandbox limit reached)";
        }
        return (isChineseUi ? L"Lua 脚本执行失败: " : L"Lua script failed: ") + toWide(err);
    }

    // 3. 翻译步骤错误（仅纯翻译且无详细错误码时回退通用提示）
    if (failedStep == "translate" || isPureTranslate) {
        if (err == "missing_api_key") {
            return isChineseUi
                ? L"翻译失败: 请先在翻译设置中配置 API Key"
                : L"Translation failed: configure an API key in Translation Settings";
        }
        if (err == "translate_failed" && stderrBrief.empty()) {
            return tools3000::core::UiI18n::trW(
                L"静默翻译失败，请检查翻译设置或网络状态",
                L"Silent translation failed. Check translation settings or network.");
        }
        return (isChineseUi ? L"翻译失败: " : L"Translation failed: ") + toWide(err.empty() ? stderrBrief : err);
    }

    // 4. 其余动作流步骤精准透传错误与失败步骤名
    std::string detail = !err.empty() ? err : stderrBrief;
    if (res.exitCode != 0 && detail.find(std::to_string(res.exitCode)) == std::string::npos) {
        detail += (detail.empty() ? "" : " ") + std::string("(exit ") + std::to_string(res.exitCode) + ")";
    }
    if (!failedStep.empty()) {
        return (isChineseUi ? L"动作流执行失败 [" : L"Workflow failed [") +
               toWide(failedStep) + L"]: " + toWide(detail);
    }
    return (isChineseUi ? L"动作流执行失败: " : L"Workflow failed: ") + toWide(detail);
}

void InPlaceTextReplacer::runTransformAndReplaceAsync(
    TransformFn transformFn,
    POINT cursorPt,
    HWND preferredHwnd,
    bool fallbackPopupOnReadOnly,
    bool isPureTranslate) {
    if (!transformFn) return;
    const uint64_t reqId = m_requestSeq.fetch_add(1, std::memory_order_acq_rel) + 1;

    std::thread([this, reqId, fn = std::move(transformFn), cursorPt, preferredHwnd, fallbackPopupOnReadOnly, isPureTranslate]() {
        try {
            // 护栏 2 + 3：记录焦点指纹并探测是否只读
            FocusFingerprint beforeFp = captureFocusFingerprint(preferredHwnd);
            bool confirmedReadOnly = false;
            (void)probeFocusedControlEditable(&beforeFp, &confirmedReadOnly);

            // 护栏 1 + 4：静默旁路 + 修饰键同步释放 + 抓取选区并即刻还原用户剪贴板
            std::vector<ClipboardFormatBlob> savedSnapshot;
            const std::string selectedUtf8 = captureSelectedTextWithSnapshot(beforeFp.foregroundHwnd, savedSnapshot);
            const std::string sanitized = QuickTranslatePopupWindow::sanitizeAndTrimInput(selectedUtf8, 4000);
            if (sanitized.empty()) {
                const std::wstring msg = tools3000::core::UiI18n::trW(
                    L"未检测到选中文本，请先选中需要替换的文字",
                    L"No selected text detected to translate or replace");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            // 护栏 3 早退：若 UIA 明确确认当前控件为只读且允许浮窗降级，直接无缝交由轻量翻译浮窗，免去空等
            if (confirmedReadOnly && fallbackPopupOnReadOnly) {
                tools3000::core::MainThreadDispatcher::instance().post([sanitized, cursorPt]() {
                    QuickTranslatePopupWindow::instance().translateTextAsync(sanitized, false, cursorPt);
                });
                return;
            }

            // 护栏 5：在鼠标/插入点旁展示 20px 鼠标穿透旋转进度微环（0 焦点抢夺）
            showProgressSpinner(cursorPt);

            const auto res = fn(sanitized);
            hideProgressSpinner();

            if (m_requestSeq.load(std::memory_order_acquire) != reqId) {
                return;
            }
            if (!res.success || res.output.empty()) {
                const std::wstring msg = formatTransformFailureToastW(
                    res, isPureTranslate, tools3000::core::isUiLanguageChinese());
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            // 护栏 2 终检：对比翻译前后的前景窗口 & 焦点控件指纹
            const FocusFingerprint afterFp = captureFocusFingerprint();
            const bool focusMatches = verifyFocusFingerprint(beforeFp, afterFp);
            const auto outcome = decideReplaceOutcome(
                !res.output.empty(),
                confirmedReadOnly,
                focusMatches,
                fallbackPopupOnReadOnly);

            if (outcome == InPlaceReplaceOutcome::FallbackPopup) {
                tools3000::core::MainThreadDispatcher::instance().post([sanitized, cursorPt]() {
                    QuickTranslatePopupWindow::instance().translateTextAsync(sanitized, false, cursorPt);
                });
                return;
            }

            const std::wstring wideOut = tools3000::core::WinUtils::utf8ToWstring(res.output);
            if (outcome == InPlaceReplaceOutcome::FallbackClipboardToast) {
                // 焦点已切走：绝不误贴，改为写入剪贴板并温柔提示用户
                writeTextToClipboardSilently(wideOut);
                const std::wstring msg = tools3000::core::UiI18n::trW(
                    L"焦点已切换，已取消自动粘贴并将译文写入剪贴板",
                    L"Focus changed; skipped auto-paste and copied translation to clipboard");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
                return;
            }

            if (outcome == InPlaceReplaceOutcome::PasteInPlace) {
                const std::wstring targetExe = tools3000::core::WinUtils::utf8ToWstring(
                    tools3000::core::WinUtils::getProcessNameFromWindow(beforeFp.foregroundHwnd));
                const uint32_t holdMs = pasteHoldMsForProcess(targetExe);

                auto& clipMgr = tools3000::clipboard::ClipboardManager::instance();
                clipMgr.beginInternalClipboardBypass();
                const auto prePasteSnapshot = snapshotClipboardLocked();
                if (writeTextToClipboardSilently(wideOut)) {
                    waitForTriggerModifiersReleased(100);
                    sendCtrlKeyCombo('V');
                    Sleep(holdMs);
                }
                restoreClipboardSnapshot(prePasteSnapshot);
                clipMgr.endInternalClipboardBypass(GetClipboardSequenceNumber());
            }
        } catch (const std::exception& ex) {
            hideProgressSpinner();
            LOG_ERROR("InPlaceTextReplacer: exception during silent replace: {}", ex.what());
        } catch (...) {
            hideProgressSpinner();
            LOG_ERROR("InPlaceTextReplacer: unknown exception during silent replace");
        }
    }).detach();
}

}  // namespace tools3000::ui
