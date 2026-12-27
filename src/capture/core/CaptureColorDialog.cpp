#include "capture/core/CaptureColorDialog.h"

#include <commdlg.h>
#include <algorithm>
#include <array>

namespace tools3000::capture {

namespace {

constexpr UINT_PTR kColorDialogTestReadyTimerId = 0x7301;

struct ActiveColorDialogSession {
    const CaptureColorDialogRequest* request = nullptr;
    HWND dialogHwnd = nullptr;
    HHOOK msgFilterHook = nullptr;
    bool dismissedByEscape = false;
    bool positioned = false;
    bool activated = false;
    bool testReadyNotified = false;
};

thread_local ActiveColorDialogSession* g_activeColorDialogSession = nullptr;

void positionAndActivateColorDialog(HWND hdlg, const CaptureColorDialogRequest* req, bool forceFocus) noexcept {
    if (!hdlg || !IsWindow(hdlg)) return;
    int targetX = 0;
    int targetY = 0;
    bool hasCoords = false;
    if (req) {
        RECT dlgRc{};
        if (GetWindowRect(hdlg, &dlgRc)) {
            const int dlgW = dlgRc.right - dlgRc.left;
            const int dlgH = dlgRc.bottom - dlgRc.top;
            HMONITOR hMon = MonitorFromPoint(req->anchorCenterScreen, MONITOR_DEFAULTTONEAREST);
            MONITORINFO mi{};
            mi.cbSize = sizeof(mi);
            RECT workArea{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
            if (hMon && GetMonitorInfoW(hMon, &mi)) {
                workArea = mi.rcWork;
            }
            const int margin = 10;
            targetX = req->anchorCenterScreen.x - dlgW / 2;
            targetX = std::clamp(targetX, static_cast<int>(workArea.left) + margin,
                                 (std::max)(static_cast<int>(workArea.left) + margin,
                                            static_cast<int>(workArea.right) - dlgW - margin));

            // 优先紧贴工具栏下方弹出；下方空间不足则紧贴工具栏上方弹出
            targetY = req->toolbarBottomScreen + margin;
            if (targetY + dlgH > workArea.bottom - margin) {
                targetY = req->toolbarTopScreen - dlgH - margin;
            }
            targetY = std::clamp(targetY, static_cast<int>(workArea.top) + margin,
                                 (std::max)(static_cast<int>(workArea.top) + margin,
                                            static_cast<int>(workArea.bottom) - dlgH - margin));
            hasCoords = true;
        }
    }

    if (hasCoords) {
        // 关键：严禁携带 SWP_NOZORDER / SWP_NOACTIVATE，确保对话框真正浮于 TOPMOST 截图层上方并获焦
        SetWindowPos(hdlg, HWND_TOPMOST, targetX, targetY, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
    } else {
        SetWindowPos(hdlg, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
    }
    if (forceFocus) {
        BringWindowToTop(hdlg);
        SetForegroundWindow(hdlg);
        HWND curFocus = GetFocus();
        if (!curFocus || (curFocus != hdlg && !IsChild(hdlg, curFocus))) {
            SetFocus(hdlg);
        }
    }
}

LRESULT CALLBACK colorDialogMsgFilterProc(int code, WPARAM wParam, LPARAM lParam) {
    ActiveColorDialogSession* session = g_activeColorDialogSession;
    HHOOK nextHook = session ? session->msgFilterHook : nullptr;
    if (code == MSGF_DIALOGBOX && session && lParam != 0) {
        const auto* msg = reinterpret_cast<const MSG*>(lParam);
        if ((msg->message == WM_KEYDOWN || msg->message == WM_SYSKEYDOWN) &&
            msg->wParam == VK_ESCAPE) {
            HWND dlg = session->dialogHwnd;
            if (!dlg || !IsWindow(dlg)) {
                dlg = GetAncestor(msg->hwnd, GA_ROOT);
            }
            if (dlg && IsWindow(dlg)) {
                session->dismissedByEscape = true;
                // 统一派发标准 IDCANCEL 命令，绕过 comdlg32 自绘色盘/亮度条/输入控件偶发吞 Esc 暗坑
                PostMessageW(dlg, WM_COMMAND, MAKEWPARAM(IDCANCEL, BN_CLICKED), 0);
                return 1;
            }
        }
    }
    return CallNextHookEx(nextHook, code, wParam, lParam);
}

UINT_PTR CALLBACK captureColorDialogHookProc(HWND hdlg, UINT uiMsg, WPARAM wParam, LPARAM lParam) {
    ActiveColorDialogSession* session = g_activeColorDialogSession;
    if (uiMsg == WM_INITDIALOG) {
        if (session) {
            session->dialogHwnd = hdlg;
            const auto* pccData = reinterpret_cast<const CHOOSECOLORW*>(lParam);
            const auto* req = pccData
                ? reinterpret_cast<const CaptureColorDialogRequest*>(pccData->lCustData)
                : session->request;
            positionAndActivateColorDialog(hdlg, req, true);
            session->positioned = true;
            if (req && req->onDialogReadyForTest) {
                SetTimer(hdlg, kColorDialogTestReadyTimerId, 20, nullptr);
            }
        }
        return 0;
    }

    if (uiMsg == WM_SHOWWINDOW && wParam == TRUE && session && !session->activated) {
        session->activated = true;
        positionAndActivateColorDialog(hdlg, session->positioned ? nullptr : session->request, true);
        return 0;
    }

    if (uiMsg == WM_TIMER && wParam == kColorDialogTestReadyTimerId) {
        KillTimer(hdlg, kColorDialogTestReadyTimerId);
        if (session && !session->testReadyNotified &&
            session->request && session->request->onDialogReadyForTest) {
            session->testReadyNotified = true;
            session->request->onDialogReadyForTest(hdlg, session->request->testUserData);
        }
        return 1;
    }

    if ((uiMsg == WM_KEYDOWN || uiMsg == WM_SYSKEYDOWN) && wParam == VK_ESCAPE) {
        if (session) {
            session->dismissedByEscape = true;
        }
        EndDialog(hdlg, 0);
        return 1;
    }

    if (uiMsg == WM_NCDESTROY && session && session->dialogHwnd == hdlg) {
        session->dialogHwnd = nullptr;
    }
    return 0;
}

} // namespace

void drainPendingEscapeMessages(HWND hwnd) noexcept {
    MSG msg{};
    for (int guard = 0; guard < 32; ++guard) {
        if (!PeekMessageW(&msg, hwnd, WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE)) {
            break;
        }
        const bool isEsc =
            ((msg.message == WM_KEYDOWN || msg.message == WM_KEYUP ||
              msg.message == WM_SYSKEYDOWN || msg.message == WM_SYSKEYUP) &&
             msg.wParam == VK_ESCAPE) ||
            (msg.message == WM_CHAR && msg.wParam == VK_ESCAPE);
        if (!isEsc) {
            break;
        }
        PeekMessageW(&msg, hwnd, msg.message, msg.message, PM_REMOVE);
    }
}

CaptureColorDialogResult showCaptureColorDialog(const CaptureColorDialogRequest& req) {
    static std::array<COLORREF, 16> fallbackCustColors = {
        RGB(239, 68, 68),   RGB(249, 115, 22),  RGB(234, 179, 8),   RGB(34, 197, 94),
        RGB(59, 130, 246),  RGB(139, 92, 246),  RGB(236, 72, 153),  RGB(20, 184, 166),
        RGB(15, 23, 42),    RGB(51, 65, 85),    RGB(100, 116, 139), RGB(255, 255, 255),
        RGB(124, 58, 237),  RGB(225, 29, 72),   RGB(2, 132, 199),   RGB(16, 185, 129)
    };

    ActiveColorDialogSession session{};
    session.request = &req;
    ActiveColorDialogSession* prevSession = g_activeColorDialogSession;
    g_activeColorDialogSession = &session;
    session.msgFilterHook = SetWindowsHookExW(
        WH_MSGFILTER, &colorDialogMsgFilterProc, nullptr, GetCurrentThreadId());

    CHOOSECOLORW cc{};
    cc.lStructSize = sizeof(cc);
    cc.hwndOwner = req.ownerHwnd;
    cc.lpCustColors = req.customColors ? req.customColors : fallbackCustColors.data();
    cc.rgbResult = req.initialColor;
    cc.lCustData = reinterpret_cast<LPARAM>(&req);
    cc.lpfnHook = &captureColorDialogHookProc;
    cc.Flags = CC_FULLOPEN | CC_RGBINIT | CC_ANYCOLOR | CC_ENABLEHOOK;

    const BOOL chosen = ChooseColorW(&cc);

    if (session.msgFilterHook) {
        UnhookWindowsHookEx(session.msgFilterHook);
        session.msgFilterHook = nullptr;
    }
    g_activeColorDialogSession = prevSession;

    // 清理残留在当前线程/宿主窗口队列中的 Esc 按键，防止取消颜色框时穿透关闭整个截图覆盖层
    drainPendingEscapeMessages(req.ownerHwnd);
    drainPendingEscapeMessages(nullptr);

    CaptureColorDialogResult out{};
    out.accepted = (chosen != FALSE);
    out.chosenColor = cc.rgbResult;
    out.dismissedByEscape = session.dismissedByEscape;
    return out;
}

} // namespace tools3000::capture
