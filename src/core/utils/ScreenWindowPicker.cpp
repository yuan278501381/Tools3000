#include "core/utils/ScreenWindowPicker.h"

#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"

#include <dwmapi.h>
#include <gdiplus.h>
#include <shellscalingapi.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cwctype>
#include <memory>
#include <mutex>

namespace tools3000::core {

namespace {

constexpr UINT WM_PICKER_CANCEL = WM_APP + 201;
constexpr UINT WM_PICKER_FINISH_WAIT = WM_APP + 202;
constexpr UINT_PTR kTimerPollCursor = 1;
constexpr UINT_PTR kTimerFinishFallback = 2;
constexpr UINT_PTR kTimerSessionTimeout = 3;

constexpr wchar_t kFrameWindowClass[] = L"Tools3000ScreenPickerFrame";
constexpr wchar_t kHudWindowClass[] = L"Tools3000ScreenPickerHud";

bool ensurePickerGdiplusStarted() noexcept {
    struct Guard {
        ULONG_PTR token = 0;
        bool ok = false;
        Guard() noexcept {
            Gdiplus::GdiplusStartupInput input;
            if (Gdiplus::GdiplusStartup(&token, &input, nullptr) == Gdiplus::Ok) {
                ok = true;
            }
        }
        ~Guard() noexcept {
            if (ok && token != 0) {
                Gdiplus::GdiplusShutdown(token);
            }
        }
    };
    static const Guard s_guard;
    return s_guard.ok;
}

std::wstring toLowerCopy(std::wstring_view input) {
    std::wstring out;
    out.reserve(input.size());
    for (wchar_t ch : input) {
        out.push_back(static_cast<wchar_t>(std::towlower(ch)));
    }
    return out;
}

std::wstring trimCopy(std::wstring_view input) {
    size_t start = 0;
    while (start < input.size() && std::iswspace(input[start])) {
        ++start;
    }
    size_t end = input.size();
    while (end > start && std::iswspace(input[end - 1])) {
        --end;
    }
    return std::wstring(input.substr(start, end - start));
}

float getMonitorScaleAtPoint(POINT pt) noexcept {
    HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    if (mon) {
        UINT dpiX = 96;
        UINT dpiY = 96;
        if (SUCCEEDED(GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &dpiX, &dpiY)) && dpiX > 0) {
            return std::clamp(static_cast<float>(dpiX) / 96.0f, 1.0f, 3.0f);
        }
    }
    return 1.0f;
}

RECT getMonitorRectAtPoint(POINT pt, bool workArea) noexcept {
    HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (mon && GetMonitorInfoW(mon, &mi)) {
        return workArea ? mi.rcWork : mi.rcMonitor;
    }
    RECT fallback{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    return fallback;
}

bool getWindowVisualBounds(HWND hwnd, RECT& outRect) noexcept {
    if (!hwnd || !IsWindow(hwnd)) {
        return false;
    }
    RECT rc{};
    if (FAILED(DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &rc, sizeof(rc)))) {
        if (!GetWindowRect(hwnd, &rc)) {
            return false;
        }
    }
    if ((rc.right - rc.left) < 12 || (rc.bottom - rc.top) < 12) {
        return false;
    }

    // 最大化窗口或越界窗口裁剪到所在显示器边界并避让全屏匹配（防止触发 Focus Assist）
    POINT center{(rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2};
    const RECT monRc = getMonitorRectAtPoint(center, false);
    if (IsZoomed(hwnd)) {
        const RECT workRc = getMonitorRectAtPoint(center, true);
        rc.left = std::max(rc.left, workRc.left);
        rc.top = std::max(rc.top, workRc.top);
        rc.right = std::min(rc.right, workRc.right);
        rc.bottom = std::min(rc.bottom, workRc.bottom);
    } else {
        rc.left = std::max(rc.left, monRc.left);
        rc.top = std::max(rc.top, monRc.top);
        rc.right = std::min(rc.right, monRc.right);
        rc.bottom = std::min(rc.bottom, monRc.bottom);
    }

    const int monW = monRc.right - monRc.left;
    const int monH = monRc.bottom - monRc.top;
    if ((rc.right - rc.left) >= monW && monW > 4) {
        rc.left += 1;
        rc.right -= 1;
    }
    if ((rc.bottom - rc.top) >= monH && monH > 4) {
        rc.top += 1;
        rc.bottom -= 1;
    }
    if ((rc.right - rc.left) < 12 || (rc.bottom - rc.top) < 12) {
        return false;
    }
    outRect = rc;
    return true;
}

void addRoundedRectPath(Gdiplus::GraphicsPath& path,
                        float x,
                        float y,
                        float w,
                        float h,
                        float radius) {
    const float r = std::clamp(radius, 0.0f, std::min(w, h) * 0.5f);
    if (r < 0.5f) {
        path.AddRectangle(Gdiplus::RectF(x, y, w, h));
        return;
    }
    const float d = r * 2.0f;
    path.AddArc(x, y, d, d, 180.0f, 90.0f);
    path.AddArc(x + w - d, y, d, d, 270.0f, 90.0f);
    path.AddArc(x + w - d, y + h - d, d, d, 0.0f, 90.0f);
    path.AddArc(x, y + h - d, d, d, 90.0f, 90.0f);
    path.CloseFigure();
}

void updateLayeredSurface(HWND hwnd,
                          int screenX,
                          int screenY,
                          int width,
                          int height,
                          const std::function<void(Gdiplus::Graphics&, int, int)>& drawFn) noexcept {
    if (!hwnd || width <= 0 || height <= 0 || !ensurePickerGdiplusStarted()) {
        return;
    }

    HDC screenDc = GetDC(nullptr);
    if (!screenDc) {
        return;
    }
    HDC memDc = CreateCompatibleDC(screenDc);
    if (!memDc) {
        ReleaseDC(nullptr, screenDc);
        return;
    }

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;  // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HBITMAP dib = CreateDIBSection(memDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (dib && bits) {
        std::memset(bits, 0, static_cast<size_t>(width) * static_cast<size_t>(height) * 4u);
        HGDIOBJ oldBmp = SelectObject(memDc, dib);

        {
            Gdiplus::Graphics g(memDc);
            g.SetSmoothingMode(Gdiplus::SmoothingModeAntiAlias);
            g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHighQuality);
            g.SetTextRenderingHint(Gdiplus::TextRenderingHintAntiAliasGridFit);
            drawFn(g, width, height);
        }

        POINT ptDst{screenX, screenY};
        SIZE sz{width, height};
        POINT ptSrc{0, 0};
        BLENDFUNCTION blend{};
        blend.BlendOp = AC_SRC_OVER;
        blend.BlendFlags = 0;
        blend.SourceConstantAlpha = 255;
        blend.AlphaFormat = AC_SRC_ALPHA;

        SetWindowPos(hwnd, HWND_TOPMOST, screenX, screenY, width, height,
                     SWP_NOACTIVATE | SWP_SHOWWINDOW);
        UpdateLayeredWindow(hwnd, screenDc, &ptDst, &sz, memDc, &ptSrc, 0, &blend, ULW_ALPHA);

        SelectObject(memDc, oldBmp);
        DeleteObject(dib);
    }

    DeleteDC(memDc);
    ReleaseDC(nullptr, screenDc);
}

struct ActiveHookState {
    std::atomic<DWORD> workerThreadId{0};
    std::atomic<LONG> cursorX{0};
    std::atomic<LONG> cursorY{0};
    std::atomic<bool> cursorDirty{false};
    std::atomic<bool> deciding{false};
    std::atomic<bool> pickedCommitted{false};
    std::atomic<bool> cancelCommitted{false};
    std::atomic<bool> suppressLeftUp{false};
    std::atomic<bool> suppressRightUp{false};
    std::atomic<int> cancelReasonCode{0};  // 0=cancelled, 1=escape, 2=right_click, 3=timeout
};

ActiveHookState g_hookState;

LRESULT CALLBACK pickerMouseHookProc(int nCode, WPARAM wParam, LPARAM lParam) {
    return invokeWinCallbackNoThrow<LRESULT>(
        "ScreenWindowPicker::MouseHook",
        0,
        [&]() -> LRESULT {
            if (nCode == HC_ACTION && lParam != 0) {
                const auto* ms = reinterpret_cast<const MSLLHOOKSTRUCT*>(lParam);
                if (wParam == WM_MOUSEMOVE) {
                    g_hookState.cursorX.store(ms->pt.x, std::memory_order_relaxed);
                    g_hookState.cursorY.store(ms->pt.y, std::memory_order_relaxed);
                    g_hookState.cursorDirty.store(true, std::memory_order_release);
                } else if (wParam == WM_LBUTTONDOWN) {
                    if (!g_hookState.deciding.exchange(true, std::memory_order_acq_rel)) {
                        g_hookState.cursorX.store(ms->pt.x, std::memory_order_relaxed);
                        g_hookState.cursorY.store(ms->pt.y, std::memory_order_relaxed);
                        g_hookState.pickedCommitted.store(true, std::memory_order_release);
                        g_hookState.suppressLeftUp.store(true, std::memory_order_release);
                        const DWORD tid = g_hookState.workerThreadId.load(std::memory_order_acquire);
                        if (tid != 0) {
                            PostThreadMessageW(tid, WM_PICKER_FINISH_WAIT, 1, 0);
                        }
                    }
                    return 1;
                } else if (wParam == WM_LBUTTONUP) {
                    if (g_hookState.suppressLeftUp.exchange(false, std::memory_order_acq_rel)) {
                        const DWORD tid = g_hookState.workerThreadId.load(std::memory_order_acquire);
                        if (tid != 0) {
                            PostThreadMessageW(tid, WM_QUIT, 0, 0);
                        }
                        return 1;
                    }
                } else if (wParam == WM_RBUTTONDOWN) {
                    if (!g_hookState.deciding.exchange(true, std::memory_order_acq_rel)) {
                        g_hookState.cancelReasonCode.store(2, std::memory_order_release);
                        g_hookState.cancelCommitted.store(true, std::memory_order_release);
                        g_hookState.suppressRightUp.store(true, std::memory_order_release);
                        const DWORD tid = g_hookState.workerThreadId.load(std::memory_order_acquire);
                        if (tid != 0) {
                            PostThreadMessageW(tid, WM_PICKER_FINISH_WAIT, 0, 0);
                        }
                    }
                    return 1;
                } else if (wParam == WM_RBUTTONUP) {
                    if (g_hookState.suppressRightUp.exchange(false, std::memory_order_acq_rel)) {
                        const DWORD tid = g_hookState.workerThreadId.load(std::memory_order_acquire);
                        if (tid != 0) {
                            PostThreadMessageW(tid, WM_QUIT, 0, 0);
                        }
                        return 1;
                    }
                }
            }
            return CallNextHookEx(nullptr, nCode, wParam, lParam);
        });
}

LRESULT CALLBACK pickerKeyboardHookProc(int nCode, WPARAM wParam, LPARAM lParam) {
    return invokeWinCallbackNoThrow<LRESULT>(
        "ScreenWindowPicker::KeyboardHook",
        0,
        [&]() -> LRESULT {
            if (nCode == HC_ACTION && lParam != 0) {
                const auto* kb = reinterpret_cast<const KBDLLHOOKSTRUCT*>(lParam);
                if (kb->vkCode == VK_ESCAPE &&
                    (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN)) {
                    if (!g_hookState.deciding.exchange(true, std::memory_order_acq_rel)) {
                        g_hookState.cancelReasonCode.store(1, std::memory_order_release);
                        g_hookState.cancelCommitted.store(true, std::memory_order_release);
                        const DWORD tid = g_hookState.workerThreadId.load(std::memory_order_acquire);
                        if (tid != 0) {
                            PostThreadMessageW(tid, WM_QUIT, 0, 0);
                        }
                    }
                    return 1;
                }
            }
            return CallNextHookEx(nullptr, nCode, wParam, lParam);
        });
}

LRESULT CALLBACK pickerOverlayWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    return invokeWndProcNoThrow(
        "ScreenWindowPicker::OverlayWndProc",
        hwnd,
        msg,
        wParam,
        lParam,
        [&]() -> LRESULT {
            if (msg == WM_NCHITTEST) {
                return HTTRANSPARENT;
            }
            if (msg == WM_MOUSEACTIVATE) {
                return MA_NOACTIVATE;
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        });
}

void ensureOverlayClassesRegistered() noexcept {
    static std::once_flag s_once;
    std::call_once(s_once, []() {
        HINSTANCE hInst = GetModuleHandleW(nullptr);
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = pickerOverlayWndProc;
        wc.hInstance = hInst;
        wc.hCursor = LoadCursorW(nullptr, IDC_CROSS);

        wc.lpszClassName = kFrameWindowClass;
        RegisterClassExW(&wc);

        wc.lpszClassName = kHudWindowClass;
        RegisterClassExW(&wc);
    });
}

struct HitWindowCandidate {
    HWND hwnd = nullptr;
    RECT bounds{};
    std::wstring title;
    std::wstring processName;
    std::wstring windowClass;
    DWORD pid = 0;
};

bool inspectTopWindowCandidate(HWND topHwnd,
                               HWND skipFrameHwnd,
                               HWND skipHudHwnd,
                               HitWindowCandidate& out) noexcept {
    if (!topHwnd || topHwnd == skipFrameHwnd || topHwnd == skipHudHwnd) {
        return false;
    }
    if (!IsWindowVisible(topHwnd) || IsIconic(topHwnd) || ScreenWindowPicker::isWindowCloaked(topHwnd)) {
        return false;
    }

    const LONG exStyle = GetWindowLongW(topHwnd, GWL_EXSTYLE);
    if ((exStyle & WS_EX_TOOLWINDOW) && !(exStyle & WS_EX_APPWINDOW)) {
        return false;
    }

    RECT bounds{};
    if (!getWindowVisualBounds(topHwnd, bounds)) {
        return false;
    }

    const std::wstring cls = WinUtils::getWindowClassName(topHwnd);
    const std::wstring title = trimCopy(WinUtils::getWindowTitle(topHwnd));
    if (ScreenWindowPicker::isIgnoredShellWindow(cls, title)) {
        return false;
    }

    std::wstring procName;
    DWORD realPid = 0;
    if (!ScreenWindowPicker::resolveRealWindowProcess(topHwnd, procName, realPid)) {
        return false;
    }
    if (realPid == GetCurrentProcessId() || ScreenWindowPicker::isTools3000SuiteProcess(procName)) {
        return false;
    }

    out.hwnd = topHwnd;
    out.bounds = bounds;
    out.title = title;
    out.processName = std::move(procName);
    out.windowClass = cls;
    out.pid = realPid;
    return true;
}

bool resolveTargetWindowAtPoint(POINT pt,
                                HWND skipFrameHwnd,
                                HWND skipHudHwnd,
                                HitWindowCandidate& out) noexcept {
    struct SearchCtx {
        POINT pt;
        HWND skipFrame;
        HWND skipHud;
        HitWindowCandidate* result;
        bool found = false;
    };

    // 通过 Z 序从前到后枚举顶层窗口，精确穿透透明浮层及 Tools3000 自身窗口
    SearchCtx ctx{pt, skipFrameHwnd, skipHudHwnd, &out, false};
    EnumWindows(
        [](HWND hwnd, LPARAM lParam) -> BOOL {
            auto* c = reinterpret_cast<SearchCtx*>(lParam);
            if (!hwnd || hwnd == c->skipFrame || hwnd == c->skipHud) {
                return TRUE;
            }
            if (!IsWindowVisible(hwnd) || IsIconic(hwnd) || ScreenWindowPicker::isWindowCloaked(hwnd)) {
                return TRUE;
            }
            RECT rc{};
            if (!getWindowVisualBounds(hwnd, rc)) {
                return TRUE;
            }
            if (!PtInRect(&rc, c->pt)) {
                return TRUE;
            }
            HitWindowCandidate cand;
            if (inspectTopWindowCandidate(hwnd, c->skipFrame, c->skipHud, cand)) {
                *c->result = std::move(cand);
                c->found = true;
                return FALSE;
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));

    return ctx.found;
}

void renderFrameOverlay(HWND frameHwnd,
                        const RECT& targetBounds,
                        const AccentColorRGB& accent,
                        float scale) noexcept {
    const int pad = std::max(3, static_cast<int>(std::lround(4.0f * scale)));
    RECT monRc = getMonitorRectAtPoint(
        POINT{(targetBounds.left + targetBounds.right) / 2,
              (targetBounds.top + targetBounds.bottom) / 2},
        false);

    int x = std::max(monRc.left, targetBounds.left - pad);
    int y = std::max(monRc.top, targetBounds.top - pad);
    int r = std::min(monRc.right, targetBounds.right + pad);
    int b = std::min(monRc.bottom, targetBounds.bottom + pad);
    int w = r - x;
    int h = b - y;
    const int monW = monRc.right - monRc.left;
    const int monH = monRc.bottom - monRc.top;
    if (w >= monW && monW > 4) {
        x += 1;
        w -= 2;
    }
    if (h >= monH && monH > 4) {
        y += 1;
        h -= 2;
    }
    if (w < 16 || h < 16) {
        return;
    }

    const BYTE ar = static_cast<BYTE>(std::clamp(std::lround(accent.r * 255.0f), 0l, 255l));
    const BYTE ag = static_cast<BYTE>(std::clamp(std::lround(accent.g * 255.0f), 0l, 255l));
    const BYTE ab = static_cast<BYTE>(std::clamp(std::lround(accent.b * 255.0f), 0l, 255l));

    const float inset = std::max(2.0f, 3.0f * scale);
    const float radius = 10.0f * scale;
    const float outerStroke = std::max(4.5f, 5.5f * scale);
    const float innerStroke = std::max(2.2f, 2.5f * scale);

    updateLayeredSurface(frameHwnd, x, y, w, h, [&](Gdiplus::Graphics& g, int cw, int ch) {
        const float fw = static_cast<float>(cw) - inset * 2.0f;
        const float fh = static_cast<float>(ch) - inset * 2.0f;
        if (fw <= 4.0f || fh <= 4.0f) {
            return;
        }

        Gdiplus::GraphicsPath path;
        addRoundedRectPath(path, inset, inset, fw, fh, radius);

        // 轻盈主题色半透明蒙层（6% 不透明度），一眼识别目标区域且不遮字
        Gdiplus::SolidBrush fillBrush(Gdiplus::Color(16, ar, ag, ab));
        g.FillPath(&fillBrush, &path);

        // 外层柔和主题光晕
        Gdiplus::Pen glowPen(Gdiplus::Color(92, ar, ag, ab), outerStroke);
        glowPen.SetLineJoin(Gdiplus::LineJoinRound);
        g.DrawPath(&glowPen, &path);

        // 内层清晰锐利主题色描边
        Gdiplus::Pen crispPen(Gdiplus::Color(242, ar, ag, ab), innerStroke);
        crispPen.SetLineJoin(Gdiplus::LineJoinRound);
        g.DrawPath(&crispPen, &path);
    });
}

void renderHudOverlay(HWND hudHwnd,
                      POINT cursorPt,
                      const HitWindowCandidate* cand,
                      bool hasCandidate,
                      const AccentColorRGB& accent,
                      bool darkMode,
                      bool isZh) noexcept {
    const float scale = getMonitorScaleAtPoint(cursorPt);
    const int hudW = static_cast<int>(std::lround(332.0f * scale));
    const int hudH = static_cast<int>(std::lround((hasCandidate ? 82.0f : 62.0f) * scale));
    const int gap = static_cast<int>(std::lround(18.0f * scale));

    const RECT workRc = getMonitorRectAtPoint(cursorPt, true);
    int x = cursorPt.x + gap;
    int y = cursorPt.y + gap;
    if (x + hudW > workRc.right - 8) {
        x = cursorPt.x - hudW - gap;
    }
    if (y + hudH > workRc.bottom - 8) {
        y = cursorPt.y - hudH - gap;
    }
    x = std::clamp(x, static_cast<int>(workRc.left + 8), std::max<int>(workRc.left + 8, workRc.right - hudW - 8));
    y = std::clamp(y, static_cast<int>(workRc.top + 8), std::max<int>(workRc.top + 8, workRc.bottom - hudH - 8));

    const BYTE ar = static_cast<BYTE>(std::clamp(std::lround(accent.r * 255.0f), 0l, 255l));
    const BYTE ag = static_cast<BYTE>(std::clamp(std::lround(accent.g * 255.0f), 0l, 255l));
    const BYTE ab = static_cast<BYTE>(std::clamp(std::lround(accent.b * 255.0f), 0l, 255l));

    std::wstring line1;
    std::wstring line2;
    if (hasCandidate && cand) {
        line1 = cand->title.empty() ? cand->processName : cand->title;
        line2 = cand->processName;
        if (!cand->windowClass.empty()) {
            line2 += L"  ·  ";
            line2 += cand->windowClass;
        }
    } else {
        line1 = isZh ? L"移动光标至任意目标软件窗口" : L"Move cursor over any target window";
    }
    const std::wstring hint = isZh
        ? L"左键点击选中此窗口  ·  右键或 Esc 取消"
        : L"Left-click to select  ·  Right-click or Esc to cancel";

    updateLayeredSurface(hudHwnd, x, y, hudW, hudH, [&](Gdiplus::Graphics& g, int cw, int ch) {
        const float pad = 4.0f * scale;
        const float cardX = pad;
        const float cardY = pad;
        const float cardW = static_cast<float>(cw) - pad * 2.0f;
        const float cardH = static_cast<float>(ch) - pad * 2.0f;
        const float radius = 11.0f * scale;

        // 轻微投影层
        {
            Gdiplus::GraphicsPath shadowPath;
            addRoundedRectPath(shadowPath, cardX, cardY + 2.0f * scale, cardW, cardH, radius);
            Gdiplus::SolidBrush shadowBrush(Gdiplus::Color(darkMode ? 110 : 48, 0, 0, 0));
            g.FillPath(&shadowBrush, &shadowPath);
        }

        // 主卡片背景与细描边
        Gdiplus::GraphicsPath cardPath;
        addRoundedRectPath(cardPath, cardX, cardY, cardW, cardH, radius);
        Gdiplus::SolidBrush bgBrush(
            darkMode ? Gdiplus::Color(242, 24, 26, 32) : Gdiplus::Color(248, 252, 253, 255));
        g.FillPath(&bgBrush, &cardPath);

        Gdiplus::Pen borderPen(
            hasCandidate
                ? Gdiplus::Color(200, ar, ag, ab)
                : (darkMode ? Gdiplus::Color(110, 120, 130, 150) : Gdiplus::Color(130, 180, 190, 206)),
            std::max(1.2f, 1.3f * scale));
        g.DrawPath(&borderPen, &cardPath);

        // 左侧迷你准星圆环徽章
        const float badgeSize = 22.0f * scale;
        const float bx = cardX + 11.0f * scale;
        const float by = cardY + 11.0f * scale;
        {
            Gdiplus::GraphicsPath bPath;
            addRoundedRectPath(bPath, bx, by, badgeSize, badgeSize, 6.0f * scale);
            Gdiplus::SolidBrush bFill(Gdiplus::Color(hasCandidate ? 42 : 24, ar, ag, ab));
            g.FillPath(&bFill, &bPath);

            const float cx = bx + badgeSize * 0.5f;
            const float cy = by + badgeSize * 0.5f;
            const float r = 5.2f * scale;
            const float tick = 2.4f * scale;
            Gdiplus::Pen crossPen(Gdiplus::Color(255, ar, ag, ab), std::max(1.4f, 1.5f * scale));
            g.DrawEllipse(&crossPen, cx - r, cy - r, r * 2.0f, r * 2.0f);
            g.DrawLine(&crossPen, cx, cy - r - tick, cx, cy - r + 1.2f * scale);
            g.DrawLine(&crossPen, cx, cy + r - 1.2f * scale, cx, cy + r + tick);
            g.DrawLine(&crossPen, cx - r - tick, cy, cx - r + 1.2f * scale, cy);
            g.DrawLine(&crossPen, cx + r - 1.2f * scale, cy, cx + r + tick, cy);
        }

        const float textX = bx + badgeSize + 9.0f * scale;
        const float textW = std::max(40.0f, cardX + cardW - textX - 11.0f * scale);

        Gdiplus::FontFamily uiFamily(L"Microsoft YaHei UI");
        Gdiplus::FontFamily fallbackFamily(L"Segoe UI");
        const Gdiplus::FontFamily& fam = uiFamily.IsAvailable() ? uiFamily : fallbackFamily;

        Gdiplus::Font titleFont(&fam, 12.6f * scale, Gdiplus::FontStyleBold, Gdiplus::UnitPixel);
        Gdiplus::Font metaFont(&fam, 11.6f * scale, Gdiplus::FontStyleRegular, Gdiplus::UnitPixel);
        Gdiplus::Font hintFont(&fam, 11.4f * scale, Gdiplus::FontStyleRegular, Gdiplus::UnitPixel);

        Gdiplus::StringFormat sf;
        sf.SetTrimming(Gdiplus::StringTrimmingEllipsisCharacter);
        sf.SetFormatFlags(Gdiplus::StringFormatFlagsNoWrap);

        Gdiplus::SolidBrush primaryText(
            darkMode ? Gdiplus::Color(255, 244, 247, 252) : Gdiplus::Color(255, 20, 26, 36));
        Gdiplus::SolidBrush accentText(Gdiplus::Color(255, ar, ag, ab));
        Gdiplus::SolidBrush mutedText(
            darkMode ? Gdiplus::Color(220, 164, 174, 192) : Gdiplus::Color(220, 96, 108, 126));

        const float row1Y = cardY + 10.0f * scale;
        g.DrawString(line1.c_str(), -1, &titleFont,
                     Gdiplus::RectF(textX, row1Y, textW, 19.0f * scale), &sf, &primaryText);

        if (hasCandidate) {
            const float row2Y = row1Y + 20.0f * scale;
            g.DrawString(line2.c_str(), -1, &metaFont,
                         Gdiplus::RectF(textX, row2Y, textW, 18.0f * scale), &sf, &accentText);
            const float row3Y = row2Y + 20.0f * scale;
            g.DrawString(hint.c_str(), -1, &hintFont,
                         Gdiplus::RectF(cardX + 11.0f * scale, row3Y, cardW - 22.0f * scale, 18.0f * scale),
                         &sf, &mutedText);
        } else {
            const float row2Y = row1Y + 23.0f * scale;
            g.DrawString(hint.c_str(), -1, &hintFont,
                         Gdiplus::RectF(cardX + 11.0f * scale, row2Y, cardW - 22.0f * scale, 18.0f * scale),
                         &sf, &mutedText);
        }
    });
}

}  // namespace

ScreenWindowPicker& ScreenWindowPicker::instance() {
    static ScreenWindowPicker s_instance;
    return s_instance;
}

ScreenWindowPicker::ScreenWindowPicker() = default;

ScreenWindowPicker::~ScreenWindowPicker() {
    cancel("shutdown");
    std::thread toJoin;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        toJoin = std::move(m_workerThread);
    }
    if (toJoin.joinable()) {
        toJoin.join();
    }
}

bool ScreenWindowPicker::isActive() const noexcept {
    return m_active.load(std::memory_order_acquire);
}

bool ScreenWindowPicker::isTools3000SuiteProcess(std::wstring_view processName) noexcept {
    if (processName.empty()) {
        return false;
    }
    const std::wstring lower = toLowerCopy(processName);
    static constexpr std::array<std::wstring_view, 7> kSelfSuite = {
        L"tools3000.exe",
        L"tools3000_gpuihost.exe",
        L"tools3000_windowkit.exe",
        L"tools3000_todo.exe",
        L"tools3000_viewer.exe",
        L"tools3000_service.exe",
        L"tools3000_searchservice.exe",
    };
    for (const auto& name : kSelfSuite) {
        if (lower == name) {
            return true;
        }
    }
    return false;
}

bool ScreenWindowPicker::isIgnoredShellWindow(std::wstring_view windowClass,
                                              std::wstring_view windowTitle) noexcept {
    if (windowClass == L"Progman" ||
        windowClass == L"Shell_TrayWnd" ||
        windowClass == L"Shell_SecondaryTrayWnd" ||
        windowClass == L"Windows.UI.Core.CoreWindow" ||
        windowClass == L"Xaml_WindowedPopupClass" ||
        windowClass == L"NotifyIconOverflowWindow" ||
        windowClass == kFrameWindowClass ||
        windowClass == kHudWindowClass) {
        return true;
    }
    if (windowClass == L"WorkerW") {
        // 仅忽略空标题或 Program Manager 桌面壁纸层，不影响极少数第三方正常窗口
        return windowTitle.empty() || windowTitle == L"Program Manager";
    }
    return false;
}

bool ScreenWindowPicker::isWindowCloaked(HWND hwnd) noexcept {
    if (!hwnd) {
        return false;
    }
    DWORD cloaked = 0;
    if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked)))) {
        return cloaked != 0;
    }
    return false;
}

bool ScreenWindowPicker::resolveRealWindowProcess(HWND topHwnd,
                                                  std::wstring& outProcessName,
                                                  DWORD& outPid) noexcept {
    outProcessName.clear();
    outPid = 0;
    if (!topHwnd || !IsWindow(topHwnd)) {
        return false;
    }
    DWORD pid = 0;
    GetWindowThreadProcessId(topHwnd, &pid);
    if (pid == 0) {
        return false;
    }
    std::wstring procName = WinUtils::processNameFromPid(pid);
    if (procName.empty()) {
        return false;
    }

    // 对 UWP / WinUI 宿主壳 ApplicationFrameHost.exe 自动穿透查找真实内容子进程
    if (toLowerCopy(procName) == L"applicationframehost.exe") {
        struct UwpResolveCtx {
            DWORD framePid = 0;
            DWORD foundPid = 0;
            std::wstring foundName;
        };
        UwpResolveCtx ctx{pid, 0, {}};
        EnumChildWindows(
            topHwnd,
            [](HWND child, LPARAM lParam) -> BOOL {
                auto* c = reinterpret_cast<UwpResolveCtx*>(lParam);
                DWORD childPid = 0;
                GetWindowThreadProcessId(child, &childPid);
                if (childPid != 0 && childPid != c->framePid) {
                    std::wstring childProc = WinUtils::processNameFromPid(childPid);
                    if (!childProc.empty() &&
                        toLowerCopy(childProc) != L"applicationframehost.exe") {
                        c->foundPid = childPid;
                        c->foundName = std::move(childProc);
                        return FALSE;
                    }
                }
                return TRUE;
            },
            reinterpret_cast<LPARAM>(&ctx));
        if (!ctx.foundName.empty() && ctx.foundPid != 0) {
            outProcessName = std::move(ctx.foundName);
            outPid = ctx.foundPid;
            return true;
        }
    }

    outProcessName = std::move(procName);
    outPid = pid;
    return true;
}

bool ScreenWindowPicker::start(PickedCallback onPicked,
                               CancelledCallback onCancelled,
                               uint32_t timeoutMs) {
    // 若已有活跃会话，先安全终止并等待其退出，避免两个低级钩子互相打架
    cancel("restarted");

    std::thread prevThread;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        prevThread = std::move(m_workerThread);
    }
    if (prevThread.joinable()) {
        prevThread.join();
    }

    const uint32_t clampedTimeout = std::clamp<uint32_t>(timeoutMs, 5000u, 180000u);

    // 探测当前前台是否为 Tools3000 自身设置窗口，若是则平滑暂隐并在抓窗完成后原位恢复
    HWND originHostHwnd = GetForegroundWindow();
    bool hidOriginHost = false;
    if (originHostHwnd && IsWindow(originHostHwnd) && IsWindowVisible(originHostHwnd)) {
        DWORD fgPid = 0;
        GetWindowThreadProcessId(originHostHwnd, &fgPid);
        const std::wstring fgProc = (fgPid != 0) ? WinUtils::processNameFromPid(fgPid) : std::wstring();
        if (fgPid == GetCurrentProcessId() || isTools3000SuiteProcess(fgProc)) {
            ShowWindow(originHostHwnd, SW_HIDE);
            hidOriginHost = true;
        } else {
            originHostHwnd = nullptr;
        }
    } else {
        originHostHwnd = nullptr;
    }

    uint64_t sessionId = 0;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        sessionId = ++m_sessionSeq;
        m_onPicked = std::move(onPicked);
        m_onCancelled = std::move(onCancelled);
        m_cancelRequested.store(false, std::memory_order_release);
        m_active.store(true, std::memory_order_release);
        m_workerThread = std::thread(
            &ScreenWindowPicker::workerMain,
            this,
            sessionId,
            originHostHwnd,
            hidOriginHost,
            clampedTimeout);
    }

    LOG_INFO("ScreenWindowPicker started (session={}, hidHost={}, timeoutMs={})",
             sessionId, hidOriginHost, clampedTimeout);
    return true;
}

bool ScreenWindowPicker::cancel(const std::string& reason) {
    DWORD tid = 0;
    bool wasActive = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        wasActive = m_active.load(std::memory_order_acquire);
        tid = m_workerThreadId;
    }
    if (!wasActive) {
        return false;
    }
    if (reason == "escape") {
        g_hookState.cancelReasonCode.store(1, std::memory_order_release);
    } else if (reason == "timeout") {
        g_hookState.cancelReasonCode.store(3, std::memory_order_release);
    } else {
        g_hookState.cancelReasonCode.store(0, std::memory_order_release);
    }
    m_cancelRequested.store(true, std::memory_order_release);
    g_hookState.cancelCommitted.store(true, std::memory_order_release);
    if (tid != 0) {
        PostThreadMessageW(tid, WM_PICKER_CANCEL, 0, 0);
    }
    return true;
}

void ScreenWindowPicker::workerMain(uint64_t sessionId,
                                    HWND originHostHwnd,
                                    bool hidOriginHost,
                                    uint32_t timeoutMs) {
    // 强制创建线程消息队列，确保外部 cancel() 的 PostThreadMessageW 不会丢失
    MSG dummyMsg{};
    PeekMessageW(&dummyMsg, nullptr, WM_USER, WM_USER, PM_NOREMOVE);

    const DWORD tid = GetCurrentThreadId();
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_workerThreadId = tid;
    }

    if (m_cancelRequested.load(std::memory_order_acquire)) {
        if (hidOriginHost && originHostHwnd && IsWindow(originHostHwnd)) {
            ShowWindow(originHostHwnd, SW_SHOW);
            WinUtils::activateWindowForeground(originHostHwnd);
        }
        finishSession(sessionId, false, {}, "cancelled");
        return;
    }

    // 重置全局钩子共享态
    g_hookState.workerThreadId.store(tid, std::memory_order_release);
    g_hookState.deciding.store(false, std::memory_order_release);
    g_hookState.pickedCommitted.store(false, std::memory_order_release);
    g_hookState.cancelCommitted.store(false, std::memory_order_release);
    g_hookState.suppressLeftUp.store(false, std::memory_order_release);
    g_hookState.suppressRightUp.store(false, std::memory_order_release);
    g_hookState.cancelReasonCode.store(0, std::memory_order_release);

    POINT initPt{};
    GetCursorPos(&initPt);
    g_hookState.cursorX.store(initPt.x, std::memory_order_relaxed);
    g_hookState.cursorY.store(initPt.y, std::memory_order_relaxed);
    g_hookState.cursorDirty.store(true, std::memory_order_release);

    ensureOverlayClassesRegistered();

    HINSTANCE hInst = GetModuleHandleW(nullptr);
    const DWORD exStyle = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    HWND frameHwnd = CreateWindowExW(
        exStyle, kFrameWindowClass, L"", WS_POPUP,
        0, 0, 1, 1, nullptr, nullptr, hInst, nullptr);
    HWND hudHwnd = CreateWindowExW(
        exStyle, kHudWindowClass, L"", WS_POPUP,
        0, 0, 1, 1, nullptr, nullptr, hInst, nullptr);

    HHOOK mouseHook = SetWindowsHookExW(WH_MOUSE_LL, pickerMouseHookProc, hInst, 0);
    HHOOK keyHook = SetWindowsHookExW(WH_KEYBOARD_LL, pickerKeyboardHookProc, hInst, 0);

    // 无论如何退出本函数，保证钩子卸载、浮层销毁、以及原先被暂隐的宿主窗口 100% 恢复显示
    struct CleanupGuard {
        HWND& frame;
        HWND& hud;
        HHOOK& mHook;
        HHOOK& kHook;
        HWND originHost;
        bool hidHost;
        ~CleanupGuard() noexcept {
            g_hookState.workerThreadId.store(0, std::memory_order_release);
            if (mHook) {
                UnhookWindowsHookEx(mHook);
                mHook = nullptr;
            }
            if (kHook) {
                UnhookWindowsHookEx(kHook);
                kHook = nullptr;
            }
            if (frame && IsWindow(frame)) {
                DestroyWindow(frame);
                frame = nullptr;
            }
            if (hud && IsWindow(hud)) {
                DestroyWindow(hud);
                hud = nullptr;
            }
            if (hidHost && originHost && IsWindow(originHost)) {
                ShowWindow(originHost, SW_SHOW);
                WinUtils::activateWindowForeground(originHost);
            }
        }
    } cleanup{frameHwnd, hudHwnd, mouseHook, keyHook, originHostHwnd, hidOriginHost};

    if (!mouseHook || !keyHook || !frameHwnd || !hudHwnd) {
        LOG_ERROR("ScreenWindowPicker failed to initialize hooks/overlays (mouseHook={}, keyHook={})",
                  mouseHook != nullptr, keyHook != nullptr);
        finishSession(sessionId, false, {}, "hook_failed");
        return;
    }

    const AccentColorRGB accent = NativeThemePalette::getEffectiveAccentColorRGB();
    const bool darkMode = NativeThemePalette::isEffectiveDarkMode();
    const bool isZh = NativeThemePalette::isUiLanguageChinese();

    HitWindowCandidate lastCandidate{};
    bool hasLastCandidate = false;
    HWND lastFrameTarget = nullptr;
    RECT lastFrameRect{};
    bool overlayHidden = false;

    const auto refreshAtPoint = [&](POINT pt, bool forceHud) {
        if (overlayHidden) {
            return;
        }
        HitWindowCandidate cand;
        const bool found = resolveTargetWindowAtPoint(pt, frameHwnd, hudHwnd, cand);
        if (found) {
            const bool rectChanged =
                !hasLastCandidate ||
                cand.hwnd != lastFrameTarget ||
                cand.bounds.left != lastFrameRect.left ||
                cand.bounds.top != lastFrameRect.top ||
                cand.bounds.right != lastFrameRect.right ||
                cand.bounds.bottom != lastFrameRect.bottom;
            if (rectChanged) {
                renderFrameOverlay(frameHwnd, cand.bounds, accent, getMonitorScaleAtPoint(pt));
                lastFrameTarget = cand.hwnd;
                lastFrameRect = cand.bounds;
            }
            lastCandidate = std::move(cand);
            hasLastCandidate = true;
            renderHudOverlay(hudHwnd, pt, &lastCandidate, true, accent, darkMode, isZh);
        } else {
            if (hasLastCandidate || lastFrameTarget != nullptr) {
                ShowWindow(frameHwnd, SW_HIDE);
                lastFrameTarget = nullptr;
                hasLastCandidate = false;
            }
            if (forceHud || true) {
                renderHudOverlay(hudHwnd, pt, nullptr, false, accent, darkMode, isZh);
            }
        }
    };

    refreshAtPoint(initPt, true);

    UINT_PTR pollTimer = SetTimer(nullptr, kTimerPollCursor, 16, nullptr);
    UINT_PTR timeoutTimer = SetTimer(nullptr, kTimerSessionTimeout, timeoutMs, nullptr);
    UINT_PTR finishFallbackTimer = 0;

    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        if (msg.message == WM_PICKER_CANCEL) {
            break;
        }
        if (msg.message == WM_PICKER_FINISH_WAIT) {
            // 点击瞬间立即隐藏两个浮层，随后短等配对的 ButtonUp 消费完毕再退出
            overlayHidden = true;
            if (frameHwnd && IsWindow(frameHwnd)) {
                ShowWindow(frameHwnd, SW_HIDE);
            }
            if (hudHwnd && IsWindow(hudHwnd)) {
                ShowWindow(hudHwnd, SW_HIDE);
            }
            if (msg.wParam == 1) {
                POINT clickPt{
                    g_hookState.cursorX.load(std::memory_order_relaxed),
                    g_hookState.cursorY.load(std::memory_order_relaxed)};
                HitWindowCandidate exactCand;
                if (resolveTargetWindowAtPoint(clickPt, frameHwnd, hudHwnd, exactCand)) {
                    lastCandidate = std::move(exactCand);
                    hasLastCandidate = true;
                }
            }
            if (finishFallbackTimer == 0) {
                finishFallbackTimer = SetTimer(nullptr, kTimerFinishFallback, 240, nullptr);
            }
            continue;
        }
        if (msg.message == WM_TIMER) {
            if (msg.wParam == pollTimer) {
                if (g_hookState.cursorDirty.exchange(false, std::memory_order_acq_rel)) {
                    POINT curPt{
                        g_hookState.cursorX.load(std::memory_order_relaxed),
                        g_hookState.cursorY.load(std::memory_order_relaxed)};
                    refreshAtPoint(curPt, false);
                }
            } else if (msg.wParam == finishFallbackTimer) {
                break;
            } else if (msg.wParam == timeoutTimer) {
                g_hookState.cancelReasonCode.store(3, std::memory_order_release);
                g_hookState.cancelCommitted.store(true, std::memory_order_release);
                break;
            }
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if (pollTimer != 0) KillTimer(nullptr, pollTimer);
    if (timeoutTimer != 0) KillTimer(nullptr, timeoutTimer);
    if (finishFallbackTimer != 0) KillTimer(nullptr, finishFallbackTimer);

    const bool picked = g_hookState.pickedCommitted.load(std::memory_order_acquire) && hasLastCandidate;
    ScreenWindowPickResult result{};
    std::string cancelReason = "cancelled";
    if (picked) {
        result.title = WinUtils::wstringToUtf8(lastCandidate.title);
        result.processName = WinUtils::wstringToUtf8(lastCandidate.processName);
        result.windowClass = WinUtils::wstringToUtf8(lastCandidate.windowClass);
        result.pid = lastCandidate.pid;
    } else {
        const int code = g_hookState.cancelReasonCode.load(std::memory_order_acquire);
        if (code == 1) {
            cancelReason = "escape";
        } else if (code == 2) {
            cancelReason = "right_click";
        } else if (code == 3) {
            cancelReason = "timeout";
        } else if (g_hookState.pickedCommitted.load(std::memory_order_acquire) && !hasLastCandidate) {
            cancelReason = "no_target";
        }
    }

    // 先手动让 cleanup 析构（先卸钩、销毁浮层、恢复原设置窗口），再触发回调通知 GPUI！
    // 这样当 GPUI 收到事件并刷新界面时，宿主设置窗已经在前台就绪。
    {
        g_hookState.workerThreadId.store(0, std::memory_order_release);
        if (mouseHook) {
            UnhookWindowsHookEx(mouseHook);
            mouseHook = nullptr;
        }
        if (keyHook) {
            UnhookWindowsHookEx(keyHook);
            keyHook = nullptr;
        }
        if (frameHwnd && IsWindow(frameHwnd)) {
            DestroyWindow(frameHwnd);
            frameHwnd = nullptr;
        }
        if (hudHwnd && IsWindow(hudHwnd)) {
            DestroyWindow(hudHwnd);
            hudHwnd = nullptr;
        }
        if (hidOriginHost && originHostHwnd && IsWindow(originHostHwnd)) {
            ShowWindow(originHostHwnd, SW_SHOW);
            WinUtils::activateWindowForeground(originHostHwnd);
        }
        cleanup.hidHost = false;
    }

    finishSession(sessionId, picked, std::move(result), std::move(cancelReason));
}

void ScreenWindowPicker::finishSession(uint64_t sessionId,
                                       bool picked,
                                       ScreenWindowPickResult result,
                                       std::string cancelReason) {
    PickedCallback pickedCb;
    CancelledCallback cancelCb;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (sessionId != m_sessionSeq) {
            return;
        }
        m_workerThreadId = 0;
        m_active.store(false, std::memory_order_release);
        pickedCb = std::move(m_onPicked);
        cancelCb = std::move(m_onCancelled);
        m_onPicked = nullptr;
        m_onCancelled = nullptr;
    }

    if (picked) {
        LOG_INFO("ScreenWindowPicker picked target: process={}, class={}, pid={}",
                 result.processName, result.windowClass, result.pid);
        if (pickedCb) {
            pickedCb(result);
        }
    } else {
        LOG_INFO("ScreenWindowPicker cancelled: reason={}", cancelReason);
        if (cancelCb) {
            cancelCb(cancelReason);
        }
    }
}

}  // namespace tools3000::core
