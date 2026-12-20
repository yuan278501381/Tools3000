#include "capture/PinNotePopup.h"
#include "capture/PinFileNamingPolicy.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <dwmapi.h>
#include <algorithm>
#include <cmath>

namespace tools3000::capture {

namespace {
constexpr const wchar_t* kPinNotePopupClass = L"Tools3000_PinNotePopup";
constexpr int kEditCtrlId = 4101;
constexpr int kPopupLogicalW = 352;
constexpr int kPopupLogicalH = 78;
constexpr int kPopupGapDip = 10;
constexpr int kPopupPadDip = 12;
constexpr int kTitleHeightDip = 20;
constexpr int kEditHeightDip = 28;
} // namespace

RECT PinNotePopup::computeSmartPlacement(const RECT& anchorRect,
                                         const RECT& workArea,
                                         const RECT* avoidRect,
                                         int popW,
                                         int popH,
                                         int gap) noexcept {
    const int safeW = (std::max)(120, popW);
    const int safeH = (std::max)(48, popH);
    const int safeGap = (std::max)(4, gap);
    const int edgePad = 8;

    const int waL = workArea.left + edgePad;
    const int waT = workArea.top + edgePad;
    const int waR = (std::max)(waL + safeW, static_cast<int>(workArea.right) - edgePad);
    const int waB = (std::max)(waT + safeH, static_cast<int>(workArea.bottom) - edgePad);

    auto clampX = [&](int rawX) noexcept {
        return std::clamp(rawX, waL, (std::max)(waL, waR - safeW));
    };
    auto clampY = [&](int rawY) noexcept {
        return std::clamp(rawY, waT, (std::max)(waT, waB - safeH));
    };
    auto makeRect = [&](int x, int y) noexcept -> RECT {
        return RECT{x, y, x + safeW, y + safeH};
    };
    auto fitsInWorkArea = [&](const RECT& r) noexcept {
        return r.left >= waL && r.top >= waT && r.right <= waR && r.bottom <= waB;
    };
    auto overlaps = [](const RECT& a, const RECT& b) noexcept {
        return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
    };
    const bool hasAvoid = (avoidRect != nullptr && avoidRect->right > avoidRect->left &&
                           avoidRect->bottom > avoidRect->top);

    const int anchorCx = (anchorRect.left + anchorRect.right) / 2;
    const int centeredX = clampX(anchorCx - safeW / 2);

    // 5 级智能避让候选：正上方 -> 正下方 -> 右外侧 -> 左外侧 -> 满屏贴图才贴顶内嵌
    const RECT candidates[5] = {
        makeRect(centeredX, anchorRect.top - safeH - safeGap),
        makeRect(centeredX, anchorRect.bottom + safeGap),
        makeRect(anchorRect.right + safeGap, clampY(anchorRect.top)),
        makeRect(anchorRect.left - safeW - safeGap, clampY(anchorRect.top)),
        makeRect(centeredX, clampY(anchorRect.top + safeGap)),
    };

    // 第 1 轮：同时满足落在工作区内 + 0 像素遮挡贴图 + 0 像素碰撞障碍物（如浮条/顶栏）
    for (int i = 0; i < 4; ++i) {
        const RECT& c = candidates[i];
        if (!fitsInWorkArea(c)) continue;
        if (overlaps(c, anchorRect)) continue;
        if (hasAvoid && overlaps(c, *avoidRect)) continue;
        return c;
    }

    // 第 2 轮：若存在障碍物但能无遮挡地放在任意一侧（避开贴图本体）
    for (int i = 0; i < 4; ++i) {
        const RECT& c = candidates[i];
        if (!fitsInWorkArea(c)) continue;
        if (overlaps(c, anchorRect)) continue;
        return c;
    }

    // 第 3 轮：贴图几乎铺满整个屏幕时的兜底（尽量避开障碍矩形）
    RECT fallback = candidates[4];
    if (hasAvoid && overlaps(fallback, *avoidRect)) {
        const RECT belowAvoid = makeRect(centeredX, clampY(avoidRect->bottom + safeGap));
        if (!overlaps(belowAvoid, *avoidRect)) {
            return belowAvoid;
        }
        const RECT aboveAvoid = makeRect(centeredX, clampY(avoidRect->top - safeH - safeGap));
        if (!overlaps(aboveAvoid, *avoidRect)) {
            return aboveAvoid;
        }
    }
    return fallback;
}

bool PinNotePopup::s_classRegistered = false;

PinNotePopup& PinNotePopup::instance() {
    static PinNotePopup s_inst;
    return s_inst;
}

PinNotePopup::~PinNotePopup() {
    shutdown();
}

bool PinNotePopup::isOpen() const noexcept {
    return m_hwnd != nullptr && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd);
}

bool PinNotePopup::isOwnedBy(HWND ownerPinHwnd) const noexcept {
    return isOpen() && ownerPinHwnd != nullptr && m_ownerPinHwnd == ownerPinHwnd;
}

void PinNotePopup::applyThemeResources(float dpiScale) {
    if (m_font) { DeleteObject(m_font); m_font = nullptr; }
    if (m_titleFont) { DeleteObject(m_titleFont); m_titleFont = nullptr; }
    if (m_bgBrush) { DeleteObject(m_bgBrush); m_bgBrush = nullptr; }
    if (m_editBgBrush) { DeleteObject(m_editBgBrush); m_editBgBrush = nullptr; }

    m_isDark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
    const COLORREF bgColor = m_isDark ? RGB(28, 30, 38) : RGB(250, 250, 252);
    const COLORREF editColor = m_isDark ? RGB(20, 22, 29) : RGB(255, 255, 255);
    m_bgBrush = CreateSolidBrush(bgColor);
    m_editBgBrush = CreateSolidBrush(editColor);

    const int bodyH = -(std::max)(12, static_cast<int>(std::lround(13.5f * dpiScale)));
    const int titleH = -(std::max)(12, static_cast<int>(std::lround(12.0f * dpiScale)));
    m_font = CreateFontW(bodyH, 0, 0, 0, FW_MEDIUM, FALSE, FALSE, FALSE,
                         DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                         CLEARTYPE_QUALITY, DEFAULT_PITCH | FF_SWISS, L"Microsoft YaHei UI");
    m_titleFont = CreateFontW(titleH, 0, 0, 0, FW_SEMIBOLD, FALSE, FALSE, FALSE,
                              DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                              CLEARTYPE_QUALITY, DEFAULT_PITCH | FF_SWISS, L"Microsoft YaHei UI");
}

void PinNotePopup::show(HWND ownerPinHwnd,
                        const RECT& anchorRect,
                        const std::string& initialNoteUtf8,
                        std::function<void(const std::string&)> onCommit) {
    if (m_hwnd && IsWindow(m_hwnd)) {
        close(false);
    }

    HINSTANCE hInst = GetModuleHandleW(nullptr);
    if (!s_classRegistered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = hostWndProc;
        wc.hInstance = hInst;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kPinNotePopupClass;
        if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
            return;
        }
        s_classRegistered = true;
    }

    m_ownerPinHwnd = ownerPinHwnd;
    m_onCommit = std::move(onCommit);
    m_closing = false;
    m_isChinese = tools3000::core::isUiLanguageChinese();
    m_dpiScale = ownerPinHwnd ? tools3000::core::WinUtils::getUiScale(ownerPinHwnd) : 1.0f;
    if (m_dpiScale < 0.75f) m_dpiScale = 1.0f;
    applyThemeResources(m_dpiScale);

    const int popW = static_cast<int>(std::lround(kPopupLogicalW * m_dpiScale));
    const int popH = static_cast<int>(std::lround(kPopupLogicalH * m_dpiScale));
    const int gap = static_cast<int>(std::lround(kPopupGapDip * m_dpiScale));

    RECT workArea{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    HMONITOR hMon = MonitorFromRect(&anchorRect, MONITOR_DEFAULTTONEAREST);
    if (hMon) {
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        if (GetMonitorInfoW(hMon, &mi)) {
            workArea = mi.rcWork;
        }
    }

    RECT avoidRc{};
    bool hasAvoid = false;
    if (HWND barHwnd = FindWindowW(L"Tools3000_PinFloatingBarWindow", nullptr);
        barHwnd && IsWindowVisible(barHwnd) && GetWindowRect(barHwnd, &avoidRc)) {
        hasAvoid = true;
    } else if (HWND grpHwnd = FindWindowW(L"Tools3000_PinGroupBarOverlay", nullptr);
               grpHwnd && IsWindowVisible(grpHwnd) && GetWindowRect(grpHwnd, &avoidRc)) {
        hasAvoid = true;
    }

    const RECT placed = computeSmartPlacement(
        anchorRect, workArea, hasAvoid ? &avoidRc : nullptr, popW, popH, gap);
    const int posX = placed.left;
    const int posY = placed.top;

    m_hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        kPinNotePopupClass,
        L"",
        WS_POPUP | WS_CLIPCHILDREN,
        posX, posY, popW, popH,
        ownerPinHwnd, nullptr, hInst, this);
    if (!m_hwnd) {
        m_ownerPinHwnd = nullptr;
        m_onCommit = nullptr;
        return;
    }

    const int radiusPx = (std::max)(6, static_cast<int>(std::lround(10.0f * m_dpiScale)));
    tools3000::core::WinUtils::applyUniversalRoundedCorners(m_hwnd, popW, popH, radiusPx);

    const int pad = static_cast<int>(std::lround(kPopupPadDip * m_dpiScale));
    const int titleH = static_cast<int>(std::lround(kTitleHeightDip * m_dpiScale));
    const int editH = static_cast<int>(std::lround(kEditHeightDip * m_dpiScale));
    const int editY = pad + titleH + static_cast<int>(std::lround(4.0f * m_dpiScale));

    const std::wstring initialW = tools3000::core::WinUtils::utf8ToWstring(initialNoteUtf8);
    m_editHwnd = CreateWindowExW(
        0,
        L"EDIT",
        initialW.c_str(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL | ES_LEFT,
        pad, editY, (std::max)(80, popW - pad * 2), editH,
        m_hwnd, reinterpret_cast<HMENU>(static_cast<INT_PTR>(kEditCtrlId)), hInst, nullptr);
    if (m_editHwnd) {
        SendMessageW(m_editHwnd, WM_SETFONT, reinterpret_cast<WPARAM>(m_font), TRUE);
        SendMessageW(m_editHwnd, EM_SETLIMITTEXT, static_cast<WPARAM>(PinFileNamingPolicy::kMaxNoteCodepoints), 0);
        const wchar_t* cue = tools3000::core::trWCstrFor(
            m_isChinese,
            L"输入备注，回车保存（留空清除）",
            L"Enter note, press Enter to save (empty to clear)");
        SendMessageW(m_editHwnd, 0x1501 /*EM_SETCUEBANNER*/, TRUE, reinterpret_cast<LPARAM>(cue));
        SetWindowLongPtrW(m_editHwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
        m_origEditProc = reinterpret_cast<WNDPROC>(
            SetWindowLongPtrW(m_editHwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(editSubclassProc)));
    }

    m_openedTickMs = GetTickCount64();
    SetWindowPos(m_hwnd, HWND_TOPMOST, posX, posY, popW, popH, SWP_SHOWWINDOW);
    forceActivateAndFocusEdit();
}

void PinNotePopup::forceActivateAndFocusEdit() noexcept {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    // 贴图窗本身为 WS_EX_NOACTIVATE，呼出备注框时前景线程可能属于外部应用；
    // 通过短瞬 AttachThreadInput 突破 Windows 前台锁，确保 100% 拿到键盘与中文 IME 输入焦点。
    HWND fgWnd = GetForegroundWindow();
    const DWORD curTid = GetCurrentThreadId();
    const DWORD fgTid = fgWnd ? GetWindowThreadProcessId(fgWnd, nullptr) : 0;
    bool attached = false;
    if (fgTid != 0 && fgTid != curTid) {
        attached = (AttachThreadInput(fgTid, curTid, TRUE) != FALSE);
    }
    BringWindowToTop(m_hwnd);
    SetForegroundWindow(m_hwnd);
    SetActiveWindow(m_hwnd);
    if (m_editHwnd && IsWindow(m_editHwnd)) {
        SetFocus(m_editHwnd);
        SendMessageW(m_editHwnd, EM_SETSEL, 0, -1);
    } else {
        SetFocus(m_hwnd);
    }
    if (attached) {
        AttachThreadInput(fgTid, curTid, FALSE);
    }
}

void PinNotePopup::close(bool commitChanges) {
    if (m_closing) return;
    m_closing = true;

    std::string committedUtf8;
    if (commitChanges && m_editHwnd && IsWindow(m_editHwnd)) {
        const int len = GetWindowTextLengthW(m_editHwnd);
        std::wstring text(static_cast<size_t>((std::max)(0, len)) + 1u, L'\0');
        const int copied = GetWindowTextW(m_editHwnd, text.data(), static_cast<int>(text.size()));
        text.resize(static_cast<size_t>((std::max)(0, copied)));
        committedUtf8 = PinFileNamingPolicy::normalizePinNote(
            tools3000::core::WinUtils::wstringToUtf8(text));
    }

    auto cb = std::move(m_onCommit);
    m_onCommit = nullptr;
    HWND owner = m_ownerPinHwnd;
    m_ownerPinHwnd = nullptr;
    destroyWindowOnly();
    m_closing = false;

    if (commitChanges && cb) {
        cb(committedUtf8);
    }
    if (owner && IsWindow(owner)) {
        InvalidateRect(owner, nullptr, FALSE);
    }
}

void PinNotePopup::destroyWindowOnly() noexcept {
    if (m_editHwnd && IsWindow(m_editHwnd) && m_origEditProc) {
        SetWindowLongPtrW(m_editHwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(m_origEditProc));
        SetWindowLongPtrW(m_editHwnd, GWLP_USERDATA, 0);
    }
    m_origEditProc = nullptr;
    m_editHwnd = nullptr;
    if (m_hwnd && IsWindow(m_hwnd)) {
        DestroyWindow(m_hwnd);
    }
    m_hwnd = nullptr;
}

void PinNotePopup::shutdown() noexcept {
    m_onCommit = nullptr;
    m_ownerPinHwnd = nullptr;
    destroyWindowOnly();
    if (m_font) { DeleteObject(m_font); m_font = nullptr; }
    if (m_titleFont) { DeleteObject(m_titleFont); m_titleFont = nullptr; }
    if (m_bgBrush) { DeleteObject(m_bgBrush); m_bgBrush = nullptr; }
    if (m_editBgBrush) { DeleteObject(m_editBgBrush); m_editBgBrush = nullptr; }
}

LRESULT CALLBACK PinNotePopup::hostWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    PinNotePopup* self = reinterpret_cast<PinNotePopup*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
        self = static_cast<PinNotePopup*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        return TRUE;
    }
    if (!self) {
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    switch (msg) {
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            HDC hdc = BeginPaint(hwnd, &ps);
            RECT rc{};
            GetClientRect(hwnd, &rc);
            if (self->m_bgBrush) {
                FillRect(hdc, &rc, self->m_bgBrush);
            }
            const COLORREF borderCol = self->m_isDark ? RGB(74, 80, 98) : RGB(205, 210, 222);
            HBRUSH borderBrush = CreateSolidBrush(borderCol);
            FrameRect(hdc, &rc, borderBrush);
            DeleteObject(borderBrush);

            const int pad = static_cast<int>(std::lround(kPopupPadDip * self->m_dpiScale));
            const int titleH = static_cast<int>(std::lround(kTitleHeightDip * self->m_dpiScale));
            RECT titleRc{pad, pad - 1, rc.right - pad, pad + titleH};
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, self->m_isDark ? RGB(196, 204, 220) : RGB(62, 68, 82));
            HGDIOBJ oldFont = self->m_titleFont ? SelectObject(hdc, self->m_titleFont) : nullptr;
            const wchar_t* title = tools3000::core::trWCstrFor(
                self->m_isChinese,
                L"贴图备注 (F2)",
                L"Pin Note (F2)");
            DrawTextW(hdc, title, -1, &titleRc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
            SetTextColor(hdc, self->m_isDark ? RGB(130, 140, 160) : RGB(122, 130, 146));
            const wchar_t* hint = tools3000::core::trWCstrFor(
                self->m_isChinese,
                L"Enter 保存 · Esc 取消",
                L"Enter Save · Esc Cancel");
            DrawTextW(hdc, hint, -1, &titleRc, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
            if (oldFont) SelectObject(hdc, oldFont);

            // 输入框柔和边框
            if (self->m_editHwnd) {
                RECT editRc{};
                GetWindowRect(self->m_editHwnd, &editRc);
                MapWindowPoints(HWND_DESKTOP, hwnd, reinterpret_cast<LPPOINT>(&editRc), 2);
                InflateRect(&editRc, 1, 1);
                const auto acc = tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();
                HBRUSH eb = CreateSolidBrush(RGB(
                    static_cast<BYTE>(std::clamp(acc.r * 255.0f, 0.0f, 255.0f)),
                    static_cast<BYTE>(std::clamp(acc.g * 255.0f, 0.0f, 255.0f)),
                    static_cast<BYTE>(std::clamp(acc.b * 255.0f, 0.0f, 255.0f))));
                FrameRect(hdc, &editRc, eb);
                DeleteObject(eb);
            }
            EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_CTLCOLOREDIT: {
            HDC hdc = reinterpret_cast<HDC>(wParam);
            SetTextColor(hdc, self->m_isDark ? RGB(244, 246, 250) : RGB(24, 24, 27));
            SetBkColor(hdc, self->m_isDark ? RGB(20, 22, 29) : RGB(255, 255, 255));
            return reinterpret_cast<LRESULT>(self->m_editBgBrush);
        }
        case WM_SETFOCUS: {
            if (self->m_editHwnd && IsWindow(self->m_editHwnd)) {
                SetFocus(self->m_editHwnd);
            }
            return 0;
        }
        case WM_LBUTTONDOWN: {
            self->forceActivateAndFocusEdit();
            return 0;
        }
        case WM_ACTIVATE: {
            if (LOWORD(wParam) == WA_INACTIVE && !self->m_closing) {
                HWND nextActive = reinterpret_cast<HWND>(lParam);
                if (nextActive == self->m_editHwnd) {
                    return 0;
                }
                // 刚弹出 140ms 宽限内抵御右键菜单/浮条收起导致的残余失焦消息，自动重新夺回输入框焦点
                const ULONGLONG elapsed = GetTickCount64() - self->m_openedTickMs;
                if (elapsed < 140) {
                    self->forceActivateAndFocusEdit();
                    return 0;
                }
                self->close(true);
            } else if (LOWORD(wParam) != WA_INACTIVE && self->m_editHwnd && IsWindow(self->m_editHwnd)) {
                SetFocus(self->m_editHwnd);
            }
            return 0;
        }
        case WM_KEYDOWN: {
            if (wParam == VK_ESCAPE) {
                self->close(false);
                return 0;
            }
            if (wParam == VK_RETURN) {
                self->close(true);
                return 0;
            }
            break;
        }
        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

LRESULT CALLBACK PinNotePopup::editSubclassProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<PinNotePopup*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    WNDPROC origProc = self ? self->m_origEditProc : nullptr;
    if (self && msg == WM_KEYDOWN) {
        if (wParam == VK_RETURN) {
            self->close(true);
            return 0;
        }
        if (wParam == VK_ESCAPE) {
            self->close(false);
            return 0;
        }
        if (wParam == 'A' && (GetKeyState(VK_CONTROL) & 0x8000) != 0) {
            SendMessageW(hwnd, EM_SETSEL, 0, -1);
            return 0;
        }
    }
    if (self && msg == WM_CHAR) {
        if (wParam == VK_RETURN || wParam == VK_ESCAPE || wParam == 1 /* Ctrl+A */) {
            return 0; // 吞掉单行 EDIT 默认的叮咚提示音
        }
    }
    return origProc ? CallWindowProcW(origProc, hwnd, msg, wParam, lParam)
                    : DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace tools3000::capture
