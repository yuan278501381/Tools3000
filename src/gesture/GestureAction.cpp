// ─────────────────────────────────────────────────────────────────────────────
// GestureAction.cpp — 手势动作执行与序列化
// ─────────────────────────────────────────────────────────────────────────────

#include "gesture/GestureAction.h"
#include "gesture/BuiltinCommands.h"
#include "gesture/GestureInputPolicy.h"
#include "gesture/ShellCommandBuilder.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"
#include "core/utils/WindowContextResolver.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/lua/LuaEngine.h"

#include <windows.h>
#include <dwmapi.h>
#include <shellapi.h>
#include <algorithm>
#include <array>
#include <cctype>
#include <chrono>
#include <format>
#include <mutex>
#include <string>
#include <thread>

namespace tools3000::gesture {

// ── KeyStroke ────────────────────────────────────────────────────────────────

KeyStroke KeyStroke::fromString(const std::string& str) {
    KeyStroke ks;
    std::string remaining = str;
    while (!remaining.empty() && remaining.front() == ' ') remaining.erase(remaining.begin());
    while (!remaining.empty() && remaining.back() == ' ') remaining.pop_back();

    auto startsWithIgnoreCase = [](std::string_view text, std::string_view prefix) noexcept {
        if (text.size() < prefix.size()) return false;
        for (size_t i = 0; i < prefix.size(); ++i) {
            const unsigned char a = static_cast<unsigned char>(text[i]);
            const unsigned char b = static_cast<unsigned char>(prefix[i]);
            if (std::tolower(a) != std::tolower(b)) return false;
        }
        return true;
    };

    // 按前缀循环剥离任意顺序修饰键，保留末尾主键（包括 "+" 本身，如 "Ctrl++"）
    bool stripped = true;
    while (stripped && !remaining.empty()) {
        stripped = false;
        auto tryPrefix = [&](std::string_view prefix, uint8_t mod) {
            if (startsWithIgnoreCase(remaining, prefix)) {
                remaining.erase(0, prefix.size());
                ks.modifiers |= mod;
                stripped = true;
                return true;
            }
            return false;
        };
        if (tryPrefix("Ctrl+", MOD_CONTROL)) continue;
        if (tryPrefix("Control+", MOD_CONTROL)) continue;
        if (tryPrefix("Alt+", MOD_ALT)) continue;
        if (tryPrefix("Shift+", MOD_SHIFT)) continue;
        if (tryPrefix("Win+", MOD_WIN)) continue;
        if (tryPrefix("Meta+", MOD_WIN)) continue;
    }

    // 特殊键、标点 OEM 键、功能键、小键盘与多媒体键映射表（全部按小写匹配，消除大小写断层）
    static const std::unordered_map<std::string, uint16_t> keyMap = {
        {"f1", VK_F1}, {"f2", VK_F2}, {"f3", VK_F3}, {"f4", VK_F4}, {"f5", VK_F5},
        {"f6", VK_F6}, {"f7", VK_F7}, {"f8", VK_F8}, {"f9", VK_F9}, {"f10", VK_F10},
        {"f11", VK_F11}, {"f12", VK_F12}, {"f13", VK_F13}, {"f14", VK_F14}, {"f15", VK_F15},
        {"f16", VK_F16}, {"f17", VK_F17}, {"f18", VK_F18}, {"f19", VK_F19}, {"f20", VK_F20},
        {"f21", VK_F21}, {"f22", VK_F22}, {"f23", VK_F23}, {"f24", VK_F24},
        {"win", VK_LWIN}, {"lwin", VK_LWIN}, {"meta", VK_LWIN}, {"rwin", VK_RWIN},
        {"tab", VK_TAB}, {"enter", VK_RETURN}, {"return", VK_RETURN}, {"space", VK_SPACE},
        {"escape", VK_ESCAPE}, {"esc", VK_ESCAPE},
        {"backspace", VK_BACK}, {"back", VK_BACK},
        {"delete", VK_DELETE}, {"del", VK_DELETE},
        {"insert", VK_INSERT}, {"ins", VK_INSERT},
        {"home", VK_HOME}, {"end", VK_END},
        {"pageup", VK_PRIOR}, {"pgup", VK_PRIOR},
        {"pagedown", VK_NEXT}, {"pgdn", VK_NEXT},
        {"left", VK_LEFT}, {"right", VK_RIGHT}, {"up", VK_UP}, {"down", VK_DOWN},
        {"printscreen", VK_SNAPSHOT}, {"prtsc", VK_SNAPSHOT}, {"snapshot", VK_SNAPSHOT},
        {"scrolllock", VK_SCROLL}, {"pause", VK_PAUSE}, {"capslock", VK_CAPITAL},
        {"numlock", VK_NUMLOCK}, {"apps", VK_APPS}, {"menu", VK_APPS},
        {"num0", VK_NUMPAD0}, {"num1", VK_NUMPAD1}, {"num2", VK_NUMPAD2}, {"num3", VK_NUMPAD3},
        {"num4", VK_NUMPAD4}, {"num5", VK_NUMPAD5}, {"num6", VK_NUMPAD6}, {"num7", VK_NUMPAD7},
        {"num8", VK_NUMPAD8}, {"num9", VK_NUMPAD9},
        {"num+", VK_ADD}, {"num-", VK_SUBTRACT}, {"num*", VK_MULTIPLY},
        {"num/", VK_DIVIDE}, {"num.", VK_DECIMAL}, {"numenter", VK_RETURN},
        {"medianext", VK_MEDIA_NEXT_TRACK}, {"medianexttrack", VK_MEDIA_NEXT_TRACK},
        {"mediaprev", VK_MEDIA_PREV_TRACK}, {"mediaprevtrack", VK_MEDIA_PREV_TRACK},
        {"mediastop", VK_MEDIA_STOP},
        {"mediaplay", VK_MEDIA_PLAY_PAUSE}, {"mediaplaypause", VK_MEDIA_PLAY_PAUSE},
        {"volumemute", VK_VOLUME_MUTE}, {"volumeup", VK_VOLUME_UP}, {"volumedown", VK_VOLUME_DOWN},
        {"browserback", VK_BROWSER_BACK}, {"browserforward", VK_BROWSER_FORWARD},
        {"browserrefresh", VK_BROWSER_REFRESH}, {"browserhome", VK_BROWSER_HOME},
        {"clear", VK_CLEAR},
        // OEM 标点符号与标准键名别名 (杜绝 ASCII 码被误强转为 VK_DELETE 等功能键)
        {".", VK_OEM_PERIOD}, {"period", VK_OEM_PERIOD},
        {",", VK_OEM_COMMA}, {"comma", VK_OEM_COMMA},
        {"-", VK_OEM_MINUS}, {"minus", VK_OEM_MINUS},
        {"=", VK_OEM_PLUS}, {"plus", VK_OEM_PLUS}, {"equal", VK_OEM_PLUS}, {"+", VK_OEM_PLUS},
        {";", VK_OEM_1}, {"semicolon", VK_OEM_1},
        {"/", VK_OEM_2}, {"slash", VK_OEM_2},
        {"`", VK_OEM_3}, {"backquote", VK_OEM_3}, {"grave", VK_OEM_3},
        {"[", VK_OEM_4}, {"bracketleft", VK_OEM_4},
        {"\\", VK_OEM_5}, {"backslash", VK_OEM_5},
        {"]", VK_OEM_6}, {"bracketright", VK_OEM_6},
        {"'", VK_OEM_7}, {"quote", VK_OEM_7}, {"apostrophe", VK_OEM_7},
    };

    // 兼容历史配置中因 Shift 组合产生的 US 键盘上档字符（如 Ctrl+Shift+! -> Ctrl+Shift+1）
    static const std::unordered_map<char, uint16_t> shiftedSymbolMap = {
        {'!', '1'}, {'@', '2'}, {'#', '3'}, {'$', '4'}, {'%', '5'},
        {'^', '6'}, {'&', '7'}, {'*', '8'}, {'(', '9'}, {')', '0'},
        {'~', VK_OEM_3}, {'_', VK_OEM_MINUS}, {'{', VK_OEM_4}, {'}', VK_OEM_6},
        {'|', VK_OEM_5}, {':', VK_OEM_1}, {'"', VK_OEM_7},
        {'<', VK_OEM_COMMA}, {'>', VK_OEM_PERIOD}, {'?', VK_OEM_2},
    };

    std::string lowerKey = remaining;
    std::transform(lowerKey.begin(), lowerKey.end(), lowerKey.begin(),
                   [](unsigned char ch) { return static_cast<char>(std::tolower(ch)); });

    auto it = keyMap.find(lowerKey);
    if (it != keyMap.end()) {
        // 单按 Win 键时清除冗余 MOD_WIN 修饰位，避免双重按下 VK_LWIN
        if ((it->second == VK_LWIN || it->second == VK_RWIN) && (ks.modifiers & MOD_WIN)) {
            ks.modifiers &= static_cast<uint8_t>(~MOD_WIN);
        }
        ks.virtualKey = it->second;
    } else if (remaining.size() >= 3 && (remaining.starts_with("0x") || remaining.starts_with("0X"))) {
        try {
            const unsigned long parsed = std::stoul(remaining.substr(2), nullptr, 16);
            ks.virtualKey = (parsed > 0 && parsed <= 0xFF) ? static_cast<uint16_t>(parsed) : 0;
        } catch (...) {
            ks.virtualKey = 0;
        }
    } else if (remaining.size() == 1) {
        const unsigned char ch = static_cast<unsigned char>(remaining[0]);
        if ((ch >= 'A' && ch <= 'Z') || (ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9')) {
            ks.virtualKey = static_cast<uint16_t>(std::toupper(ch));
        } else if ((ks.modifiers & MOD_SHIFT) != 0) {
            if (auto sit = shiftedSymbolMap.find(static_cast<char>(ch)); sit != shiftedSymbolMap.end()) {
                ks.virtualKey = sit->second;
            } else {
                ks.virtualKey = 0;
            }
        } else {
            ks.virtualKey = 0;
        }
    }

    return ks;
}

std::string KeyStroke::toString() const {
    if (virtualKey == 0) {
        return {};
    }
    std::string result;
    if (modifiers & MOD_CONTROL) result += "Ctrl+";
    if (modifiers & MOD_ALT)     result += "Alt+";
    if (modifiers & MOD_SHIFT)   result += "Shift+";
    if ((modifiers & MOD_WIN) && virtualKey != VK_LWIN && virtualKey != VK_RWIN) {
        result += "Win+";
    }

    // 虚拟键码 → 名称
    if (virtualKey >= 'A' && virtualKey <= 'Z') {
        result += static_cast<char>(virtualKey);
    } else if (virtualKey >= '0' && virtualKey <= '9') {
        result += static_cast<char>(virtualKey);
    } else if (virtualKey >= VK_F1 && virtualKey <= VK_F24) {
        result += "F" + std::to_string(virtualKey - VK_F1 + 1);
    } else if (virtualKey >= VK_NUMPAD0 && virtualKey <= VK_NUMPAD9) {
        result += "Num" + std::to_string(virtualKey - VK_NUMPAD0);
    } else {
        static const std::unordered_map<uint16_t, std::string> revMap = {
            {VK_LWIN, "Win"}, {VK_RWIN, "RWin"},
            {VK_TAB, "Tab"}, {VK_RETURN, "Enter"}, {VK_SPACE, "Space"},
            {VK_ESCAPE, "Escape"}, {VK_BACK, "Backspace"}, {VK_DELETE, "Delete"},
            {VK_INSERT, "Insert"}, {VK_HOME, "Home"}, {VK_END, "End"},
            {VK_PRIOR, "PageUp"}, {VK_NEXT, "PageDown"},
            {VK_LEFT, "Left"}, {VK_RIGHT, "Right"}, {VK_UP, "Up"}, {VK_DOWN, "Down"},
            {VK_SNAPSHOT, "PrintScreen"}, {VK_SCROLL, "ScrollLock"}, {VK_PAUSE, "Pause"},
            {VK_CAPITAL, "CapsLock"}, {VK_NUMLOCK, "NumLock"}, {VK_APPS, "Apps"},
            {VK_ADD, "Num+"}, {VK_SUBTRACT, "Num-"}, {VK_MULTIPLY, "Num*"},
            {VK_DIVIDE, "Num/"}, {VK_DECIMAL, "Num."},
            {VK_MEDIA_NEXT_TRACK, "MediaNext"}, {VK_MEDIA_PREV_TRACK, "MediaPrev"},
            {VK_MEDIA_STOP, "MediaStop"},
            {VK_MEDIA_PLAY_PAUSE, "MediaPlayPause"}, {VK_VOLUME_MUTE, "VolumeMute"},
            {VK_VOLUME_UP, "VolumeUp"}, {VK_VOLUME_DOWN, "VolumeDown"},
            {VK_BROWSER_BACK, "BrowserBack"}, {VK_BROWSER_FORWARD, "BrowserForward"},
            {VK_BROWSER_REFRESH, "BrowserRefresh"}, {VK_BROWSER_HOME, "BrowserHome"},
            {VK_CLEAR, "Clear"},
            {VK_OEM_PERIOD, "."}, {VK_OEM_COMMA, ","}, {VK_OEM_MINUS, "-"},
            {VK_OEM_PLUS, "="}, {VK_OEM_1, ";"}, {VK_OEM_2, "/"},
            {VK_OEM_3, "`"}, {VK_OEM_4, "["}, {VK_OEM_5, "\\"},
            {VK_OEM_6, "]"}, {VK_OEM_7, "'"},
        };
        if (auto it = revMap.find(virtualKey); it != revMap.end()) {
            result += it->second;
        } else {
            result += "0x" + std::format("{:02X}", virtualKey);
        }
    }
    return result;
}

namespace {

bool isGlobalKey(WORD vk) noexcept {
    return (vk >= VK_VOLUME_MUTE && vk <= VK_MEDIA_PLAY_PAUSE) ||
           (vk >= 0xB4 && vk <= 0xB7) ||
           (vk == VK_SNAPSHOT) ||
           (vk == VK_LWIN) ||
           (vk == VK_RWIN);
}

inline bool isGlobalKeyStrokeAction(uint8_t modifiers, WORD vk) noexcept {
    if (isGlobalKey(vk)) return true;
    if (modifiers & MOD_WIN) return true;
    // 系统级全局快捷键：任务管理器 (Ctrl+Shift+Esc)、开始菜单 (Ctrl+Esc)、系统切窗 (Alt+Tab / Alt+Esc)
    if (vk == VK_ESCAPE && (modifiers & MOD_CONTROL)) return true;
    if ((vk == VK_TAB || vk == VK_ESCAPE) && (modifiers & MOD_ALT) && !(modifiers & MOD_CONTROL)) return true;
    return false;
}

std::wstring windowClassName(HWND hwnd) noexcept {
    wchar_t cls[256] = {};
    if (hwnd) GetClassNameW(hwnd, cls, 256);
    return cls;
}

std::string describeWindow(HWND hwnd) {
    if (!hwnd) return "null";
    if (!IsWindow(hwnd)) {
        return std::format("0x{:X}(stale)", reinterpret_cast<uintptr_t>(hwnd));
    }
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root) root = hwnd;
    DWORD pid = 0;
    GetWindowThreadProcessId(root, &pid);
    return std::format("0x{:X} class={} exe={} pid={}",
                       reinterpret_cast<uintptr_t>(root),
                       tools3000::core::WinUtils::wstringToUtf8(windowClassName(root)),
                       tools3000::core::WinUtils::getProcessNameFromWindow(root),
                       pid);
}

bool isTools3000UiWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root) root = hwnd;
    return isTools3000UiClassName(windowClassName(root));
}

bool isGesturePassThroughWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root) root = hwnd;
    if (isGestureOverlayClassName(windowClassName(root))) return true;
    const LONG_PTR ex = GetWindowLongPtrW(root, GWL_EXSTYLE);
    if ((ex & WS_EX_LAYERED) && (ex & WS_EX_TRANSPARENT) && (ex & WS_EX_TOPMOST) &&
        (ex & WS_EX_NOACTIVATE) && isTools3000UiWindow(root)) {
        return true;
    }
    return false;
}

HWND asLiveWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return nullptr;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    return root ? root : hwnd;
}

void postCloseWindow(HWND hwnd) noexcept {
    HWND closeTarget = resolveCloseableWindow(hwnd);
    if (!closeTarget) return;
    PostMessageW(closeTarget, WM_SYSCOMMAND, SC_CLOSE, 0);
    PostMessageW(closeTarget, WM_CLOSE, 0, 0);
    LOG_DEBUG("关闭窗口已投递: {}", describeWindow(closeTarget));
}

/// 冷路径：投递后观察窗口是否已经消失。同线程窗靠 PeekMessage 收 WM_CLOSE，
/// 跨进程窗靠短睡眠等对方消息循环。仍在则返回 true（需要补按键）。
bool postedCloseStillPending(HWND hwnd, DWORD timeoutMs) noexcept {
    if (!hwnd) return false;
    const auto deadline = std::chrono::steady_clock::now() +
                          std::chrono::milliseconds(timeoutMs);
    while (windowStillAcceptsClose(IsWindow(hwnd) != FALSE, IsWindowVisible(hwnd) != FALSE)) {
        MSG msg{};
        while (PeekMessageW(&msg, hwnd, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if (!windowStillAcceptsClose(IsWindow(hwnd) != FALSE, IsWindowVisible(hwnd) != FALSE)) {
            return false;
        }
        if (std::chrono::steady_clock::now() >= deadline) return true;
        std::this_thread::sleep_for(std::chrono::milliseconds(5));
    }
    return false;
}

bool isWindowCloaked(HWND hwnd) noexcept {
    BOOL cloaked = FALSE;
    if (!hwnd) return false;
    if (FAILED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked)))) {
        return false;
    }
    return cloaked != FALSE;
}

bool windowContainsPoint(HWND hwnd, POINT pt) noexcept {
    RECT rc{};
    return hwnd && GetWindowRect(hwnd, &rc) && PtInRect(&rc, pt) != FALSE;
}

bool isAcceptedGestureHitWindow(HWND hwnd, POINT pt) noexcept {
    HWND root = asLiveWindow(hwnd);
    if (!root) return false;
    return gestureHitTestAcceptsWindow(
        IsWindowVisible(root) != FALSE,
        isGesturePassThroughWindow(root),
        isWindowCloaked(root),
        windowContainsPoint(root, pt));
}

struct EnumGestureHitCtx {
    POINT pt{};
    HWND result = nullptr;
};

BOOL CALLBACK enumGestureHitProc(HWND hwnd, LPARAM lp) {
    auto* ctx = reinterpret_cast<EnumGestureHitCtx*>(lp);
    if (!ctx) return FALSE;
    if (!isAcceptedGestureHitWindow(hwnd, ctx->pt)) return TRUE;
    ctx->result = asLiveWindow(hwnd);
    return FALSE;
}

HWND firstUsableGestureTarget(HWND a, HWND b, HWND c) noexcept {
    for (HWND h : {asLiveWindow(a), asLiveWindow(b), asLiveWindow(c)}) {
        if (h && !isGesturePassThroughWindow(h)) return h;
    }
    return nullptr;
}

struct ThreadInputAttach {
    DWORD self = 0;
    DWORD other = 0;
    bool attached = false;

    ThreadInputAttach(DWORD selfTid, DWORD otherTid) : self(selfTid), other(otherTid) {
        if (other && other != self) {
            attached = AttachThreadInput(self, other, TRUE) != FALSE;
        }
    }
    ~ThreadInputAttach() {
        if (attached) AttachThreadInput(self, other, FALSE);
    }
    ThreadInputAttach(const ThreadInputAttach&) = delete;
    ThreadInputAttach& operator=(const ThreadInputAttach&) = delete;
};

void pulseForegroundUnlock() noexcept {
    // 严禁发送裸 VK_MENU (Alt) KeyUp！发送裸 Alt KeyUp 会导致前台资源管理器 (CabinetWClass/Progman)
    // 立即激活系统菜单栏 SC_KEYMENU 模态循环，彻底锁死桌面文件拖拽 (DoDragDrop) 与正常点击。
    // 使用中立且无绑定的 VK_F24 Down + Up 脉冲满足 Windows 输入事件判定，既能解锁前台激活权限，
    // 又绝不会触发菜单模态或污染任何应用程序状态。
    constexpr ULONG_PTR kInternalKbTag = 0x54334B42u;
    INPUT inps[2]{};
    inps[0].type = INPUT_KEYBOARD;
    inps[0].ki.wVk = VK_F24;
    inps[0].ki.dwFlags = 0;
    inps[0].ki.dwExtraInfo = kInternalKbTag;
    inps[1].type = INPUT_KEYBOARD;
    inps[1].ki.wVk = VK_F24;
    inps[1].ki.dwFlags = KEYEVENTF_KEYUP;
    inps[1].ki.dwExtraInfo = kInternalKbTag;
    SendInput(2, inps, sizeof(INPUT));
}

bool activateTargetWindow(HWND targetHwnd, bool allowWait) noexcept {
    targetHwnd = asLiveWindow(targetHwnd);
    if (!targetHwnd || isGesturePassThroughWindow(targetHwnd)) {
        LOG_WARN("手势目标窗口不可用或属于覆盖层: {}", describeWindow(targetHwnd));
        return false;
    }

    AllowSetForegroundWindow(ASFW_ANY);
    LockSetForegroundWindow(LSFW_UNLOCK);

    HWND curFg = GetForegroundWindow();
    if (curFg == targetHwnd) return true;

    const DWORD selfTid = GetCurrentThreadId();
    const DWORD fgTid = curFg ? GetWindowThreadProcessId(curFg, nullptr) : 0;
    const DWORD targetTid = GetWindowThreadProcessId(targetHwnd, nullptr);
    ThreadInputAttach attachFg(selfTid, fgTid);
    ThreadInputAttach attachTarget(selfTid, targetTid);

    if (IsIconic(targetHwnd)) ShowWindow(targetHwnd, SW_RESTORE);
    BringWindowToTop(targetHwnd);
    SetForegroundWindow(targetHwnd);

    if (GetForegroundWindow() != targetHwnd) {
        pulseForegroundUnlock();
        SetForegroundWindow(targetHwnd);
        BringWindowToTop(targetHwnd);
    }

    if (allowWait && GetForegroundWindow() != targetHwnd) {
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(80);
        while (std::chrono::steady_clock::now() < deadline) {
            SetForegroundWindow(targetHwnd);
            if (GetForegroundWindow() == targetHwnd) break;
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
    }

    const HWND nowFg = GetForegroundWindow();
    const bool ok = (nowFg == targetHwnd);
    if (!ok) {
        wchar_t cls[256] = {};
        GetClassNameW(targetHwnd, cls, 256);
        LOG_WARN("手势目标窗口未能取得前台: hwnd=0x{:X}, class={}, fg=0x{:X}",
                 reinterpret_cast<uintptr_t>(targetHwnd),
                 tools3000::core::WinUtils::wstringToUtf8(cls),
                 reinterpret_cast<uintptr_t>(nowFg));
    }
    return ok;
}

} // namespace

void* resolveGestureKeyTarget(void* candidate, void* gestureStart, void* previousForeground) noexcept {
    HWND resolved = firstUsableGestureTarget(
        static_cast<HWND>(candidate),
        static_cast<HWND>(gestureStart),
        static_cast<HWND>(previousForeground));
    return resolved;
}

void* windowFromPointSkippingGestureOverlay(int x, int y) noexcept {
    POINT pt = {x, y};
    HWND quick = asLiveWindow(WindowFromPoint(pt));
    if (isAcceptedGestureHitWindow(quick, pt)) {
        return quick;
    }

    EnumGestureHitCtx ctx{};
    ctx.pt = pt;
    EnumWindows(enumGestureHitProc, reinterpret_cast<LPARAM>(&ctx));
    return ctx.result;
}

bool gestureActionNeedsInputThread(ActionType type) noexcept {
    return type == ActionType::SendKeys ||
           type == ActionType::SendText ||
           type == ActionType::BuiltinCommand;
}

static std::atomic<uint8_t> s_lastInjectedModifiers{0};
static std::atomic<DWORD> s_lastInjectedTick{0};

uint8_t getLastInjectedModifiers() noexcept {
    return s_lastInjectedModifiers.load(std::memory_order_relaxed);
}

DWORD getLastInjectedTick() noexcept {
    return s_lastInjectedTick.load(std::memory_order_relaxed);
}

void clearLastInjectedModifiers() noexcept {
    s_lastInjectedModifiers.store(0, std::memory_order_release);
    s_lastInjectedTick.store(0, std::memory_order_release);
}

void ensureModifierReleased(WORD vk) noexcept {
    if (!(GetAsyncKeyState(vk) & 0x8000)) {
        return;
    }

    // 若释放 Alt 键，必须先行注入中立的 VK_F24 脉冲，彻底阻断 Windows 激活 SC_KEYMENU 菜单模态并死锁拖拽
    if (vk == VK_MENU || vk == VK_LMENU || vk == VK_RMENU) {
        constexpr ULONG_PTR kInternalKbTag = 0x54334B42u;
        INPUT neutral[2]{};
        neutral[0].type = INPUT_KEYBOARD;
        neutral[0].ki.wVk = VK_F24;
        neutral[0].ki.dwExtraInfo = kInternalKbTag;
        neutral[1].type = INPUT_KEYBOARD;
        neutral[1].ki.wVk = VK_F24;
        neutral[1].ki.dwFlags = KEYEVENTF_KEYUP;
        neutral[1].ki.dwExtraInfo = kInternalKbTag;
        SendInput(2, neutral, sizeof(INPUT));
    }

    INPUT inps[2]{};
    inps[0].type = INPUT_KEYBOARD;
    inps[0].ki.wVk = vk;
    inps[0].ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
    inps[0].ki.dwFlags = KEYEVENTF_KEYUP;

    inps[1] = inps[0];
    inps[1].ki.dwFlags = KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY;

    if (vk == VK_LWIN || vk == VK_RWIN) {
        SendInput(2, inps, sizeof(INPUT));
    } else if (vk == VK_RMENU || vk == VK_RCONTROL) {
        SendInput(1, &inps[1], sizeof(INPUT));
    } else {
        SendInput(1, &inps[0], sizeof(INPUT));
    }
}

void ensureAllModifiersReleased(bool /*forceAll*/) noexcept {
    // 世界级安全规范：
    // 严禁向 Windows 系统队列盲目喷发裸 KEYUP（特别是 VK_MENU/Alt，会导致前台窗口立即激活系统菜单栏模态 SC_KEYMENU，锁死后续鼠标点击）。
    // 仅针对当前确实处于逻辑按下态 (GetAsyncKeyState & 0x8000) 的修饰键执行精准定向释放。
    std::vector<INPUT> inputs;
    inputs.reserve(8);

    auto addKeyUp = [&](WORD vk, bool extended = false) {
        INPUT inp{};
        inp.type = INPUT_KEYBOARD;
        inp.ki.wVk = vk;
        inp.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
        inp.ki.dwFlags = KEYEVENTF_KEYUP | (extended ? KEYEVENTF_EXTENDEDKEY : 0);
        inputs.push_back(inp);
    };

    // 1. Win 键 (左 Win / 右 Win)
    if (GetAsyncKeyState(VK_LWIN) & 0x8000) {
        addKeyUp(VK_LWIN, true);
    }
    if (GetAsyncKeyState(VK_RWIN) & 0x8000) {
        addKeyUp(VK_RWIN, true);
    }

    // 2. Ctrl 键
    if (GetAsyncKeyState(VK_CONTROL) & 0x8000) {
        addKeyUp(VK_CONTROL, false);
    }

    // 3. Shift 键
    if (GetAsyncKeyState(VK_SHIFT) & 0x8000) {
        addKeyUp(VK_SHIFT, false);
    }

    // 4. Alt 键：仅在确认物理/逻辑按下时才补发。
    // 先行注入 VK_F24 脉冲中和系统菜单拦截，杜绝裸 Alt KeyUp 唤起 Windows Explorer 菜单栏或锁死拖拽
    if (GetAsyncKeyState(VK_MENU) & 0x8000) {
        constexpr ULONG_PTR kInternalKbTag = 0x54334B42u;
        INPUT neutralDown{};
        neutralDown.type = INPUT_KEYBOARD;
        neutralDown.ki.wVk = VK_F24;
        neutralDown.ki.dwExtraInfo = kInternalKbTag;
        inputs.push_back(neutralDown);

        INPUT neutralUp{};
        neutralUp.type = INPUT_KEYBOARD;
        neutralUp.ki.wVk = VK_F24;
        neutralUp.ki.dwFlags = KEYEVENTF_KEYUP;
        neutralUp.ki.dwExtraInfo = kInternalKbTag;
        inputs.push_back(neutralUp);

        addKeyUp(VK_MENU, false);
    }

    if (!inputs.empty()) {
        SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
    }
    clearLastInjectedModifiers();
}

void executeStagedDesktopSwitch(bool next) noexcept {
    // 统一路由至核心层多代 Windows 虚拟桌面原生 COM 直切引擎（支持首尾循环与防 VM 吞键兜底）
    tools3000::core::executeCoreStagedDesktopSwitch(next);
}

// ── KeyStroke::send ──────────────────────────────────────────────────────────

namespace {

bool hasConflictingPhysicalModifiers(uint8_t targetMods) noexcept {
    if (!(targetMods & MOD_CONTROL) && (GetAsyncKeyState(VK_CONTROL) & 0x8000)) {
        return true;
    }
    if (!(targetMods & MOD_ALT) && (GetAsyncKeyState(VK_MENU) & 0x8000)) {
        return true;
    }
    if (!(targetMods & MOD_SHIFT) && (GetAsyncKeyState(VK_SHIFT) & 0x8000)) {
        return true;
    }
    if (!(targetMods & MOD_WIN) &&
        ((GetAsyncKeyState(VK_LWIN) & 0x8000) || (GetAsyncKeyState(VK_RWIN) & 0x8000))) {
        return true;
    }
    return false;
}

void waitForPhysicalModifiersReleaseBounded(uint8_t targetMods, DWORD maxWaitMs = 120) noexcept {
    if (!hasConflictingPhysicalModifiers(targetMods)) {
        return;
    }
    constexpr DWORD kPollSliceMs = 4;
    const DWORD startTick = GetTickCount();
    while (hasConflictingPhysicalModifiers(targetMods) &&
           (GetTickCount() - startTick) < maxWaitMs) {
        std::this_thread::sleep_for(std::chrono::milliseconds(kPollSliceMs));
    }
}

void sendKeyStrokeWorkerImpl(const KeyStroke& ks, void* targetWindowPtr) {
    if (ks.virtualKey == 0) {
        LOG_WARN("KeyStroke::send 被调用但 virtualKey 为空, 跳过");
        return;
    }

    HWND targetHwnd = asLiveWindow(static_cast<HWND>(targetWindowPtr));
    if (isGesturePassThroughWindow(targetHwnd)) {
        LOG_WARN("拒绝向手势覆盖层注入按键: keys={}, target={}",
                 ks.toString(), describeWindow(targetHwnd));
        targetHwnd = nullptr;
    }

    HWND fgBefore = GetForegroundWindow();
    if (!isGlobalKeyStrokeAction(ks.modifiers, ks.virtualKey) && !targetHwnd) {
        POINT pt{};
        GetCursorPos(&pt);
        targetHwnd = static_cast<HWND>(resolveGestureKeyTarget(
            fgBefore, windowFromPointSkippingGestureOverlay(pt.x, pt.y), nullptr));
    }

    LOG_DEBUG("手势按键注入: keys={}, target={}, fg={}",
              ks.toString(), describeWindow(targetHwnd), describeWindow(fgBefore));

    if (!isGlobalKeyStrokeAction(ks.modifiers, ks.virtualKey) && !targetHwnd) {
        LOG_WARN("无外部目标窗口，放弃按键注入: keys={}, fg={}",
                 ks.toString(), describeWindow(fgBefore));
        return;
    }

    uint8_t sendMods = ks.modifiers;
    uint16_t sendVk = ks.virtualKey;
    const std::wstring targetCls = windowClassName(targetHwnd);
    const bool isShellTarget = isSystemDesktopOrShellWindow(targetCls) ||
                               (targetHwnd && resolveCloseableWindow(targetHwnd) == nullptr);

    // 严禁向 Windows 桌面、任务栏或系统外壳注入关闭按键 (Alt+F4 / Ctrl+W)
    if (!isGlobalKeyStrokeAction(ks.modifiers, ks.virtualKey) && targetHwnd && isShellTarget) {
        if (keyStrokeShouldPostClose(ks.modifiers, ks.virtualKey) ||
            keyStrokeIsCtrlW(ks.modifiers, ks.virtualKey)) {
            LOG_WARN("目标为 Windows 桌面或系统外壳，拦截关窗动作，放弃按键注入: keys={}, target={}",
                     ks.toString(), describeWindow(targetHwnd));
            return;
        }
    }

    const CloseTabFallbackPolicy closeTabPolicy =
        tools3000::core::BuiltinCommandBus::instance().closeTabFallbackPolicy();
    std::string targetExeLower;
    if (!isGlobalKeyStrokeAction(ks.modifiers, ks.virtualKey) && targetHwnd &&
        closeTabPolicy == CloseTabFallbackPolicy::SmartClose &&
        keyStrokeIsCtrlW(ks.modifiers, ks.virtualKey)) {
        targetExeLower = tools3000::core::WinUtils::toLower(
            tools3000::core::WinUtils::getProcessNameFromWindow(targetHwnd));
    }
    bool closing = !isGlobalKeyStrokeAction(ks.modifiers, ks.virtualKey) && targetHwnd &&
        keyStrokeShouldCloseWindow(ks.modifiers, ks.virtualKey, targetCls, closeTabPolicy, targetExeLower);
    if (closing) {
        HWND closeTarget = resolveCloseableWindow(targetHwnd);
        if (closeTarget) {
            std::string exe = tools3000::core::WinUtils::toLower(
                tools3000::core::WinUtils::getProcessNameFromWindow(closeTarget));
            if (exe == "explorer.exe") {
                std::wstring cls = tools3000::core::WinUtils::getWindowClassName(closeTarget);
                if (cls != L"CabinetWClass") {
                    LOG_WARN("拦截对 Windows Shell / 桌面窗口的关闭请求: hwnd=0x{:X} class={} exe={}",
                             reinterpret_cast<uintptr_t>(closeTarget),
                             tools3000::core::WinUtils::wstringToUtf8(cls), exe);
                    closeTarget = nullptr;
                }
            }
        }
        if (closeTarget) {
            targetHwnd = closeTarget;
            if (tools3000::core::WinUtils::isWindowHigherIntegrity(targetHwnd)) {
                LOG_WARN("目标窗口完整性更高，关闭可能被 UIPI 拦截: {}", describeWindow(targetHwnd));
            }
            postCloseWindow(targetHwnd);
            const bool stillPending = postedCloseStillPending(targetHwnd, kCloseObserveTimeoutMs);
            if (!closeShouldSendKeyFallback(true, stillPending)) {
                LOG_DEBUG("关闭已生效，不再补发 Alt+F4: {}", describeWindow(targetHwnd));
                return;
            }
            sendMods = MOD_ALT;
            sendVk = VK_F4;
            LOG_INFO("关闭投递后窗口仍在，补发 Alt+F4: {}", describeWindow(targetHwnd));
        } else {
            closing = false;
        }
    } else if (!isGlobalKeyStrokeAction(ks.modifiers, ks.virtualKey) && targetHwnd &&
               tools3000::core::WinUtils::isWindowHigherIntegrity(targetHwnd)) {
        LOG_WARN("目标窗口完整性更高，按键注入可能被 UIPI 拦截: keys={}, target={}",
                 ks.toString(), describeWindow(targetHwnd));
    }

    // 非全局键先把输入焦点切到目标窗口，再原子发送。切不过则放弃，避免 Ctrl+W 打进前台的设置页。
    if (!isGlobalKeyStrokeAction(sendMods, sendVk) && targetHwnd) {
        if (!activateTargetWindow(targetHwnd, /*allowWait=*/true)) {
            if (closing) {
                LOG_WARN("未能激活目标窗口，仅保留已投递的关闭消息: target={}",
                         describeWindow(targetHwnd));
                return;
            }
            LOG_WARN("未能激活目标窗口，放弃注入: keys={}, target={}, fg={}",
                     ks.toString(), describeWindow(targetHwnd), describeWindow(GetForegroundWindow()));
            return;
        }
    }

    // 在后台线程有界轮询等待冲突物理修饰键自然释放，严禁在 UI 主线程 sleep 阻塞消息泵
    waitForPhysicalModifiersReleaseBounded(sendMods, 120);

    // 注入前先确保无残留的粘滞修饰键干扰
    ensureAllModifiersReleased(false);

    // RAII 保护：确保无论以任何路径离开作用域，送出的修饰键得到兜底释放与核查
    struct ModifierReleaseGuard {
        uint8_t mods;
        ~ModifierReleaseGuard() {
            ensureAllModifiersReleased(false);
        }
    } guard{sendMods};

    // 2. 构造原子性 INPUT 数组: 按下修饰键 → 主键按下 → 主键释放 → 逆序释放修饰键
    // 必须在单次 SendInput 调用中原子性提交全部 Down 与 Up，绝不在中间插入 Sleep，彻底杜绝修饰键粘滞与幽灵按键问题
    std::vector<INPUT> inputs;
    inputs.reserve(10);

    auto addKey = [&](WORD vk, bool up) {
        INPUT inp{};
        inp.type = INPUT_KEYBOARD;
        inp.ki.wVk = vk;
        inp.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
        inp.ki.dwFlags = (up ? KEYEVENTF_KEYUP : 0);
        if (vk == VK_LWIN || vk == VK_RWIN || vk == VK_LEFT || vk == VK_RIGHT ||
            vk == VK_UP || vk == VK_DOWN || vk == VK_DELETE || vk == VK_INSERT ||
            vk == VK_HOME || vk == VK_END || vk == VK_PRIOR || vk == VK_NEXT ||
            vk == VK_APPS || vk == VK_SNAPSHOT || vk == VK_DIVIDE ||
            vk == VK_NUMLOCK || vk == VK_RCONTROL || vk == VK_RMENU) {
            inp.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
        }
        inputs.push_back(inp);
    };

    // 修饰键按下顺序
    static constexpr std::array<std::pair<uint8_t, WORD>, 4> kMods = {{
        {MOD_CONTROL, VK_CONTROL}, {MOD_ALT, VK_MENU},
        {MOD_SHIFT, VK_SHIFT},     {MOD_WIN, VK_LWIN},
    }};

    // 按下修饰键
    for (auto [mod, vk] : kMods) {
        if (sendMods & mod) addKey(vk, /*up=*/false);
    }
    // 按下主键
    addKey(sendVk, /*up=*/false);

    // 释放主键
    addKey(sendVk, /*up=*/true);
    // 逆序释放修饰键
    for (auto it = kMods.rbegin(); it != kMods.rend(); ++it) {
        if (sendMods & it->first) addKey(it->second, /*up=*/true);
    }

    // 原子性提交整组按键
    UINT sent = SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
    if (sent != inputs.size()) {
        LOG_WARN("SendInput 未完全发送: expected={}, sent={}, lastError={}",
                 inputs.size(), sent, GetLastError());
        ensureAllModifiersReleased(false);
    }
}

bool sendUnicodeTextWorkerImpl(const std::string& textUtf8, bool shiftEnter, void* targetWindowPtr) {
    if (textUtf8.empty()) {
        return false;
    }

    HWND targetHwnd = asLiveWindow(static_cast<HWND>(targetWindowPtr));
    if (isGesturePassThroughWindow(targetHwnd)) {
        targetHwnd = nullptr;
    }
    HWND fgBefore = GetForegroundWindow();
    if (!targetHwnd) {
        POINT pt{};
        GetCursorPos(&pt);
        targetHwnd = static_cast<HWND>(resolveGestureKeyTarget(
            fgBefore, windowFromPointSkippingGestureOverlay(pt.x, pt.y), nullptr));
    }
    if (targetHwnd && targetHwnd != fgBefore) {
        if (!activateTargetWindow(targetHwnd, /*allowWait=*/true)) {
            LOG_WARN("SendText failed to activate target window: target={}", describeWindow(targetHwnd));
            return false;
        }
    }

    waitForPhysicalModifiersReleaseBounded(0, 120);
    ensureAllModifiersReleased(false);
    return tools3000::core::WinUtils::typeUnicodeText(textUtf8, shiftEnter);
}

}  // namespace

bool KeyStroke::isGlobalAction() const noexcept {
    return isGlobalKeyStrokeAction(modifiers, static_cast<WORD>(virtualKey));
}

void KeyStroke::send(void* targetWindowPtr) const {
    if (virtualKey == 0) {
        LOG_WARN("KeyStroke::send 被调用但 virtualKey 为空, 跳过");
        return;
    }

    // 防阻塞守护：若调用方意外处于 UI 主线程，异步移交后台线程完成修饰键释放轮询与 SendInput，
    // 100% 杜绝在 UI 主线程执行 sleep_for 阻塞消息泵。
    const auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (dispatcher.isInitialized() && dispatcher.isOwnerThread()) {
        const KeyStroke copy = *this;
        const std::string traceId = tools3000::core::TraceId::current();
        std::thread([copy, targetWindowPtr, traceId]() {
            if (!traceId.empty()) {
                tools3000::core::TraceId::setCurrent(traceId);
            }
            try {
                sendKeyStrokeWorkerImpl(copy, targetWindowPtr);
            } catch (const std::exception& e) {
                LOG_ERROR("Background KeyStroke::send failed: keys={}, error={}",
                          copy.toString(), e.what());
            } catch (...) {
                LOG_ERROR("Background KeyStroke::send unknown exception: keys={}",
                          copy.toString());
            }
        }).detach();
        return;
    }

    sendKeyStrokeWorkerImpl(*this, targetWindowPtr);
}

namespace {

std::string normalizeRunProgramMode(std::string_view mode) {
    if (mode == "activate_or_run" || mode == "toggle_or_run" || mode == "always_new") {
        return std::string(mode);
    }
    return "always_new";
}

bool hasNonWhitespaceText(std::string_view text) noexcept {
    for (unsigned char ch : text) {
        if (!std::isspace(ch)) {
            return true;
        }
    }
    return false;
}

std::string trimAndLowerAscii(std::string_view text) {
    size_t start = 0;
    size_t end = text.size();
    while (start < end && std::isspace(static_cast<unsigned char>(text[start]))) {
        ++start;
    }
    while (end > start && std::isspace(static_cast<unsigned char>(text[end - 1]))) {
        --end;
    }
    std::string out;
    out.reserve(end - start);
    for (size_t i = start; i < end; ++i) {
        out.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(text[i]))));
    }
    return out;
}

std::string localizeGestureActionText(std::string_view zhCn, std::string_view zhTw, std::string_view en) {
    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
    if (lang == tools3000::core::UiLanguage::ZhCN) {
        return std::string(zhCn);
    }
    if (lang == tools3000::core::UiLanguage::ZhTW) {
        std::string translated = tools3000::core::UiI18n::trUtf8(zhCn, en);
        return (translated == en) ? std::string(zhTw) : translated;
    }
    return tools3000::core::UiI18n::trUtf8(zhCn, en);
}

bool tryParseActionTypeString(std::string_view raw, ActionType& outType) {
    const std::string token = trimAndLowerAscii(raw);
    if (token == "none" || token == "disabled" || token == "noop" || token == "no_action") {
        outType = ActionType::None;
        return true;
    }
    if (token == "sendkeys" || token == "send_keys" || token == "keys") {
        outType = ActionType::SendKeys;
        return true;
    }
    if (token == "luascript" || token == "lua_script" || token == "lua") {
        outType = ActionType::LuaScript;
        return true;
    }
    if (token == "builtincommand" || token == "builtin_command" || token == "builtin") {
        outType = ActionType::BuiltinCommand;
        return true;
    }
    if (token == "runprogram" || token == "run_program" || token == "program") {
        outType = ActionType::RunProgram;
        return true;
    }
    if (token == "shellcommand" || token == "shell_command" || token == "shell") {
        outType = ActionType::ShellCommand;
        return true;
    }
    if (token == "sendtext" || token == "send_text" || token == "typetext" || token == "type_text" || token == "text") {
        outType = ActionType::SendText;
        return true;
    }
    return false;
}

}  // namespace

// ── 动作校验与默认本地化名称辅助 ────────────────────────────────────────────

bool gestureActionIsValid(const GestureAction& action) noexcept {
    switch (action.type) {
        case ActionType::None:
            // 无动作 / 禁用此手势：无需快捷键、脚本或程序路径
            return true;
        case ActionType::SendKeys:
            return action.keyStroke.virtualKey != 0;
        case ActionType::LuaScript:
            return hasNonWhitespaceText(action.luaScript);
        case ActionType::BuiltinCommand:
            return isValidBuiltinCommandValue(static_cast<int>(action.builtinCmd));
        case ActionType::RunProgram:
            return hasNonWhitespaceText(action.programPath);
        case ActionType::ShellCommand:
            // shellCommand 留空时允许直接打开目标终端
            return true;
        case ActionType::SendText:
            return !action.text.empty();
        default:
            return false;
    }
}

bool GestureAction::isValid() const noexcept {
    return gestureActionIsValid(*this);
}

std::string gestureActionDefaultName(ActionType type) {
    switch (type) {
        case ActionType::None:
            return localizeGestureActionText("禁用此手势", "停用此手勢", "Disable Gesture");
        case ActionType::SendKeys:
            return localizeGestureActionText("发送快捷键", "傳送快捷鍵", "Send Shortcut");
        case ActionType::LuaScript:
            return localizeGestureActionText("运行 Lua 脚本", "執行 Lua 腳本", "Run Lua Script");
        case ActionType::BuiltinCommand:
            return localizeGestureActionText("内置命令", "內建命令", "Builtin Command");
        case ActionType::RunProgram:
            return localizeGestureActionText("运行程序", "執行程式", "Run Program");
        case ActionType::ShellCommand:
            return localizeGestureActionText("运行命令", "執行命令", "Run Command");
        case ActionType::SendText:
            return localizeGestureActionText("键入文本", "輸入文字", "Type Text");
        default:
            return {};
    }
}

std::string gestureActionDefaultDescription(ActionType type) {
    if (type == ActionType::None) {
        return localizeGestureActionText(
            "禁用此手势，在当前范围划出时静默取消且不弹出原生右键菜单",
            "停用此手勢，在目前範圍繪製時靜默取消且不彈出原生右鍵選單",
            "Disable this gesture silently in the current scope without triggering the native context menu");
    }
    return {};
}

namespace {

/// 内置预置手势名称双语映射表（用于跨语种实时本地化存储在 config.json 中的预设名称，绝不改写用户自定义名）
std::string localizeKnownPresetGestureName(const std::string& rawName) {
    struct PresetNamePair {
        const char* zh;
        const char* en;
    };
    static constexpr std::array<PresetNamePair, 35> kPresetNames = {{
        {"后退", "Back"},
        {"前进", "Forward"},
        {"上一个虚拟桌面", "Previous Virtual Desktop"},
        {"下一个虚拟桌面", "Next Virtual Desktop"},
        {"调高系统音量", "Volume Up"},
        {"调低系统音量", "Volume Down"},
        {"复制", "Copy"},
        {"粘贴", "Paste"},
        {"关闭标签页", "Close Tab"},
        {"关闭当前标签页", "Close Tab"},
        {"恢复关闭的标签页", "Restore Closed Tab"},
        {"上一个标签页", "Previous Tab"},
        {"下一个标签页", "Next Tab"},
        {"上一曲", "Previous Track"},
        {"下一曲", "Next Track"},
        {"播放/暂停", "Play / Pause"},
        {"系统静音切换", "Toggle System Mute"},
        {"回到顶部", "Scroll to Top"},
        {"滚动到底部", "Scroll to Bottom"},
        {"最大化/还原", "Maximize / Restore"},
        {"最小化", "Minimize"},
        {"关闭窗口", "Close Window"},
        {"刷新", "Refresh"},
        {"新建标签页", "New Tab"},
        {"显示桌面", "Show Desktop"},
        {"任务视图", "Task View"},
        {"屏幕截图", "Take Screenshot"},
        {"划词翻译", "Quick Translate"},
        {"剪切", "Cut"},
        {"全选", "Select All"},
        {"撤销", "Undo"},
        {"强制刷新", "Hard Refresh"},
        {"任务管理器", "Task Manager"},
        {"调高屏幕亮度", "Brightness Up"},
        {"调低屏幕亮度", "Brightness Down"},
    }};
    static constexpr std::array<PresetNamePair, 12> kPresetNamesExtra = {{
        {"调高当前应用音量", "Active App Volume Up"},
        {"调低当前应用音量", "Active App Volume Down"},
        {"静音当前应用", "Mute Active App"},
        {"刷新桌面", "Refresh Desktop"},
        {"打开此电脑", "Open File Explorer"},
        {"全局秒搜", "Instant Search"},
        {"一步框选 OCR 识字", "One-Step Region OCR"},
        {"一步框选 OCR 并复制", "One-Step Region OCR & Copy"},
        {"画框即截图（按手势轨迹预选）", "Draw-to-Select Screenshot"},
        {"画框无感 OCR 并复制（按手势轨迹）", "Draw-to-OCR Silent Copy"},
        {"切换桌面图标", "Toggle Desktop Icons"},
        {"双击空白处显示桌面", "Show Desktop (Double-Click)"},
    }};
    for (const auto& item : kPresetNames) {
        if (rawName == item.zh || rawName == item.en) {
            return tools3000::core::UiI18n::trUtf8(item.zh, item.en);
        }
    }
    for (const auto& item : kPresetNamesExtra) {
        if (rawName == item.zh || rawName == item.en) {
            return tools3000::core::UiI18n::trUtf8(item.zh, item.en);
        }
    }
    return rawName;
}

}  // namespace

std::string gestureActionDisplayName(const GestureAction& action) {
    if (hasNonWhitespaceText(action.name)) {
        return localizeKnownPresetGestureName(action.name);
    }
    return gestureActionDefaultName(action.type);
}

std::string gestureActionHudPreviewLabel(const GestureAction& action) {
    if (hasNonWhitespaceText(action.name)) {
        return localizeKnownPresetGestureName(action.name);
    }
    if (action.type == ActionType::None) {
        return localizeGestureActionText("已禁用", "已停用", "Disabled");
    }
    return action.name;
}

namespace {

struct BuiltinCommandStringEntry {
    BuiltinCommand cmd;
    std::string_view canonical;
    std::string_view snakeAlias;
};

constexpr std::array<BuiltinCommandStringEntry, 63> kBuiltinCommandStringTable = {{
    {BuiltinCommand::CloseWindow, "CloseWindow", "close_window"},
    {BuiltinCommand::CloseTab, "CloseTab", "close_tab"},
    {BuiltinCommand::MaximizeWindow, "MaximizeWindow", "maximize_window"},
    {BuiltinCommand::MinimizeWindow, "MinimizeWindow", "minimize_window"},
    {BuiltinCommand::RestoreWindow, "RestoreWindow", "restore_window"},
    {BuiltinCommand::ShowDesktop, "ShowDesktop", "show_desktop"},
    {BuiltinCommand::SwitchDesktop, "SwitchDesktop", "switch_desktop"},
    {BuiltinCommand::TaskView, "TaskView", "task_view"},
    {BuiltinCommand::LockScreen, "LockScreen", "lock_screen"},
    {BuiltinCommand::PauseGestures, "PauseGestures", "pause_gestures"},
    {BuiltinCommand::TakeScreenshot, "TakeScreenshot", "take_screenshot"},
    {BuiltinCommand::StartRecording, "StartRecording", "start_recording"},
    {BuiltinCommand::RestoreClosedTab, "RestoreClosedTab", "restore_closed_tab"},
    {BuiltinCommand::ToggleTopmost, "ToggleTopmost", "toggle_topmost"},
    {BuiltinCommand::ToggleWindowTransparency, "ToggleWindowTransparency", "toggle_window_transparency"},
    {BuiltinCommand::WebSearch, "WebSearch", "web_search"},
    {BuiltinCommand::ToggleSearch, "ToggleSearch", "toggle_search"},
    {BuiltinCommand::ShowRadialMenu, "ShowRadialMenu", "show_radial_menu"},
    {BuiltinCommand::PasteAsPin, "PasteAsPin", "paste_as_pin"},
    {BuiltinCommand::MediaNext, "MediaNext", "media_next"},
    {BuiltinCommand::MediaPrev, "MediaPrev", "media_prev"},
    {BuiltinCommand::MediaPlayPause, "MediaPlayPause", "media_play_pause"},
    {BuiltinCommand::VolumeUp, "VolumeUp", "volume_up"},
    {BuiltinCommand::VolumeDown, "VolumeDown", "volume_down"},
    {BuiltinCommand::VolumeMute, "VolumeMute", "volume_mute"},
    {BuiltinCommand::PrevVirtualDesktop, "PrevVirtualDesktop", "prev_virtual_desktop"},
    {BuiltinCommand::NextVirtualDesktop, "NextVirtualDesktop", "next_virtual_desktop"},
    {BuiltinCommand::DeleteKey, "DeleteKey", "delete_key"},
    {BuiltinCommand::BackspaceKey, "BackspaceKey", "backspace_key"},
    {BuiltinCommand::BrightnessUp, "BrightnessUp", "brightness_up"},
    {BuiltinCommand::BrightnessDown, "BrightnessDown", "brightness_down"},
    {BuiltinCommand::QuickTranslate, "QuickTranslate", "quick_translate"},
    {BuiltinCommand::WindowKitNextZone, "WindowKitNextZone", "windowkit_next_zone"},
    {BuiltinCommand::WindowKitPrevZone, "WindowKitPrevZone", "windowkit_prev_zone"},
    {BuiltinCommand::WindowKitRestoreZone, "WindowKitRestoreZone", "windowkit_restore_zone"},
    {BuiltinCommand::WindowKitMoveNextMonitor, "WindowKitMoveNextMonitor", "windowkit_move_next_monitor"},
    {BuiltinCommand::WindowKitMinimizeToTray, "WindowKitMinimizeToTray", "windowkit_minimize_to_tray"},
    {BuiltinCommand::WindowKitQuickSwitch, "WindowKitQuickSwitch", "windowkit_quick_switch"},
    {BuiltinCommand::WindowKitOpenLayoutEditor, "WindowKitOpenLayoutEditor", "windowkit_open_layout_editor"},
    {BuiltinCommand::WindowKitApplyLayout, "WindowKitApplyLayout", "windowkit_apply_layout"},
    {BuiltinCommand::WindowKitLaunchWorkspace, "WindowKitLaunchWorkspace", "windowkit_launch_workspace"},
    {BuiltinCommand::WindowKitStartWorkspaceCapture, "WindowKitStartWorkspaceCapture", "windowkit_start_workspace_capture"},
    {BuiltinCommand::WindowKitRestoreAllTray, "WindowKitRestoreAllTray", "windowkit_restore_all_tray"},
    {BuiltinCommand::WindowKitRescueOffscreen, "WindowKitRescueOffscreen", "windowkit_rescue_offscreen"},
    {BuiltinCommand::AppVolumeUp, "AppVolumeUp", "app_volume_up"},
    {BuiltinCommand::AppVolumeDown, "AppVolumeDown", "app_volume_down"},
    {BuiltinCommand::AppVolumeMute, "AppVolumeMute", "app_volume_mute"},
    {BuiltinCommand::ShowStartMenu, "ShowStartMenu", "show_start_menu"},
    {BuiltinCommand::ScrollToTop, "ScrollToTop", "scroll_to_top"},
    {BuiltinCommand::ScrollToBottom, "ScrollToBottom", "scroll_to_bottom"},
    {BuiltinCommand::DisableGesturesForCurrentApp, "DisableGesturesForCurrentApp", "disable_gestures_for_current_app"},
    {BuiltinCommand::TranslateInPlaceReplace, "TranslateInPlaceReplace", "translate_in_place_replace"},
    {BuiltinCommand::OpenSuperPanel, "OpenSuperPanel", "open_super_panel"},
    {BuiltinCommand::CaptureRegionOcr, "CaptureRegionOcr", "capture_region_ocr"},
    {BuiltinCommand::CaptureRegionTranslate, "CaptureRegionTranslate", "capture_region_translate"},
    {BuiltinCommand::ExecuteWorkflow, "ExecuteWorkflow", "execute_workflow"},
    {BuiltinCommand::OpenTodo, "OpenTodo", "open_todo"},
    {BuiltinCommand::ToggleScreenAnnotator, "ToggleScreenAnnotator", "toggle_screen_annotator"},
    {BuiltinCommand::ConvertChineseScript, "ConvertChineseScript", "convert_chinese_script"},
    {BuiltinCommand::CaptureRegionOcrSilentCopy, "CaptureRegionOcrSilentCopy", "capture_region_ocr_silent_copy"},
    {BuiltinCommand::TakeScreenshotFromGestureBounds, "TakeScreenshotFromGestureBounds", "take_screenshot_from_gesture_bounds"},
    {BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds, "CaptureRegionOcrSilentCopyFromGestureBounds", "capture_region_ocr_silent_copy_from_gesture_bounds"},
    {BuiltinCommand::ToggleDesktopIcons, "ToggleDesktopIcons", "toggle_desktop_icons"},
}};

bool equalsIgnoreCaseAscii(std::string_view a, std::string_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::tolower(static_cast<unsigned char>(a[i])) !=
            std::tolower(static_cast<unsigned char>(b[i]))) {
            return false;
        }
    }
    return true;
}

}  // namespace

std::string builtinCommandToString(BuiltinCommand cmd) {
    for (const auto& entry : kBuiltinCommandStringTable) {
        if (entry.cmd == cmd) {
            return std::string(entry.canonical);
        }
    }
    return std::to_string(static_cast<int>(cmd));
}

bool tryParseBuiltinCommandString(std::string_view raw, BuiltinCommand& outCmd) noexcept {
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.front()))) {
        raw.remove_prefix(1);
    }
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.back()))) {
        raw.remove_suffix(1);
    }
    if (raw.empty()) {
        return false;
    }

    // 兼容纯数字编码字符串（如 "59" / "53"）
    bool allDigits = true;
    int numericVal = 0;
    for (unsigned char ch : raw) {
        if (!std::isdigit(ch)) {
            allDigits = false;
            break;
        }
        if (numericVal <= 10000) {
            numericVal = numericVal * 10 + (ch - '0');
        }
    }
    if (allDigits) {
        if (isValidBuiltinCommandIndex(numericVal)) {
            outCmd = static_cast<BuiltinCommand>(numericVal);
            return true;
        }
        return false;
    }

    for (const auto& entry : kBuiltinCommandStringTable) {
        if (equalsIgnoreCaseAscii(raw, entry.canonical) ||
            equalsIgnoreCaseAscii(raw, entry.snakeAlias)) {
            outCmd = entry.cmd;
            return true;
        }
    }
    return false;
}

std::string builtinCommandDisplayName(BuiltinCommand cmd) {
    switch (cmd) {
        case BuiltinCommand::CaptureRegionOcr:
            return localizeGestureActionText("一步框选 OCR 识字", "一步框選 OCR 識字", "One-Step Region OCR");
        case BuiltinCommand::CaptureRegionOcrSilentCopy:
            return localizeGestureActionText("一步框选 OCR 并复制", "一步框選 OCR 並複製", "One-Step Region OCR & Copy");
        case BuiltinCommand::TakeScreenshotFromGestureBounds:
            return localizeGestureActionText(
                "画框即截图（按手势轨迹预选）",
                "畫框即截圖（依手勢軌跡預選）",
                "Draw-to-Select Screenshot");
        case BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds:
            return localizeGestureActionText(
                "画框无感 OCR 并复制（按手势轨迹）",
                "畫框無感 OCR 並複製（依手勢軌跡）",
                "Draw-to-OCR Silent Copy");
        case BuiltinCommand::CaptureRegionTranslate:
            return localizeGestureActionText("框选区域一步原位译图", "框選區域一步原位譯圖", "Region OCR & Translate");
        case BuiltinCommand::TakeScreenshot:
            return localizeGestureActionText("区域截图", "區域截圖", "Take Screenshot");
        case BuiltinCommand::StartRecording:
            return localizeGestureActionText("屏幕录制", "螢幕錄製", "Screen Record");
        case BuiltinCommand::ToggleDesktopIcons:
            return localizeGestureActionText("切换桌面图标", "切換桌面圖示", "Toggle Desktop Icons");
        default:
            return builtinCommandToString(cmd);
    }
}

// ── GestureAction::execute ───────────────────────────────────────────────────

bool GestureAction::execute(
    void* targetWindowPtr,
    const std::optional<GestureSpatialContext>& spatialContext) const {
    if (type == ActionType::None) {
        return true;
    }

    // 继承调用方（如 GestureEngine）已透传的父 TraceId，避免同一次手势链路在执行阶段被撕裂成两条 TraceId
    tools3000::core::TraceId::Scope scope(tools3000::core::TraceId::current());

    switch (type) {
        case ActionType::None:
            return true;

        case ActionType::SendKeys: {
            LOG_DEBUG("执行手势动作: SendKeys, keys={}", keyStroke.toString());
            if (keyStroke.virtualKey == 0) {
                keyStroke.send(targetWindowPtr);
                return false;
            }
            // 若为虚拟桌面切换组合键 (Win+Ctrl+Left 或 Win+Ctrl+Right)，自动路由至确定性分步时序管线
            if (keyStroke.modifiers == (MOD_WIN | MOD_CONTROL) &&
                (keyStroke.virtualKey == VK_LEFT || keyStroke.virtualKey == VK_RIGHT)) {
                executeStagedDesktopSwitch(keyStroke.virtualKey == VK_RIGHT);
            } else {
                keyStroke.send(targetWindowPtr);
            }
            return true;
        }

        case ActionType::LuaScript: {
            LOG_DEBUG("执行手势动作: LuaScript, name={}, script={}", name, luaScript.substr(0, std::min(luaScript.size(), (size_t)100)));
            auto& luaEngine = tools3000::core::LuaEngine::instance();
            if (!luaEngine.ensureInitialized()) {
                LOG_ERROR("Failed to initialize LuaEngine for gesture script: name={}", name);
                return false;
            }
            // 本地手势 Lua 脚本属于宿主授予的可信本地自动化扩展通道：
            // 未显式限制 permissions 时授予本地自动化所需完整权限，直接非阻塞执行，
            // 避免因缺少 permissions 被静默拦截或弹模态 MessageBox 阻塞动作工作线程。
            const tools3000::core::LuaPermission defaultLocalAutoPerms =
                tools3000::core::LuaPermission::Standard |
                tools3000::core::LuaPermission::Shell |
                tools3000::core::LuaPermission::Fs |
                tools3000::core::LuaPermission::Http;
            const tools3000::core::LuaPermission effectivePerms = requestedPermissions.empty()
                ? defaultLocalAutoPerms
                : tools3000::core::parseLuaPermissions(requestedPermissions);
            return luaEngine.executeScript(luaScript, effectivePerms);
        }

        case ActionType::BuiltinCommand: {
            LOG_DEBUG("执行手势动作: BuiltinCommand, cmd={}", static_cast<int>(builtinCmd));
            if (spatialContext && spatialContext->hasValidScreenBounds()) {
                tools3000::core::CommandExecutionContext ctx{};
                ctx.targetWindow = targetWindowPtr;
                ctx.param = builtinParam;
                ctx.preferForegroundWindow = false;
                ctx.spatialBounds = spatialContext->screenBounds;
                ctx.spatialDpiScale = spatialContext->dpiScale;
                tools3000::core::BuiltinCommandBus::instance().execute(builtinCmd, ctx);
            } else {
                BuiltinCommandDispatcher::instance().execute(builtinCmd, targetWindowPtr, builtinParam);
            }
            return true;
        }

        case ActionType::RunProgram: {
            LOG_DEBUG("执行手势动作: RunProgram, path={}", programPath);
            const std::wstring wPath = tools3000::core::WinUtils::utf8ToWstring(programPath);
            const std::wstring wArgs = tools3000::core::WinUtils::utf8ToWstring(programArgs);
            const std::string effectiveMode = normalizeRunProgramMode(runMode);

            if (effectiveMode == "activate_or_run" || effectiveMode == "toggle_or_run") {
                std::wstring effectiveCmdFilter =
                    tools3000::core::WinUtils::utf8ToWstring(matchCmdLine);
                if (effectiveCmdFilter.empty() && !wArgs.empty()) {
                    effectiveCmdFilter =
                        tools3000::core::WinUtils::extractProfileMatchHintFromArgs(wArgs);
                }
                const std::wstring wMatchTitle =
                    tools3000::core::WinUtils::utf8ToWstring(matchTitle);
                const auto outcome = tools3000::core::WinUtils::activateOrToggleWindowByExe(
                    wPath,
                    effectiveMode == "toggle_or_run",
                    effectiveCmdFilter,
                    wMatchTitle);
                if (outcome == tools3000::core::WinUtils::WindowActivateOutcome::Activated) {
                    LOG_INFO("RunProgram activated existing window: path={}, mode={}",
                             programPath, effectiveMode);
                    return true;
                }
                if (outcome == tools3000::core::WinUtils::WindowActivateOutcome::Minimized) {
                    LOG_INFO("RunProgram minimized foreground window: path={}, mode={}",
                             programPath, effectiveMode);
                    return true;
                }
            }

            tools3000::core::WinUtils::openProgram(wPath, wArgs);
            return true;
        }

        case ActionType::ShellCommand: {
            ShellCommandConfig cfg{};
            cfg.shellType = normalizeShellType(shellType);
            cfg.command = shellCommand;
            cfg.workingDirMode = normalizeShellWorkingDirMode(shellWorkingDirMode);
            cfg.workingDir = shellWorkingDir;
            cfg.windowStyle = normalizeShellWindowStyle(shellWindowStyle);
            cfg.runAsAdmin = shellRunAsAdmin;
            cfg.useWindowsTerminal = shellUseWindowsTerminal;

            HWND targetHwnd = static_cast<HWND>(targetWindowPtr);
            const std::string traceId = tools3000::core::TraceId::current();
            LOG_DEBUG("Executing gesture ShellCommand: shell={}, cwdMode={}, style={}, admin={}, wt={}",
                      cfg.shellType, cfg.workingDirMode, cfg.windowStyle,
                      cfg.runAsAdmin, cfg.useWindowsTerminal);

            std::thread([cfg = std::move(cfg), targetHwnd, traceId]() {
                if (!traceId.empty()) {
                    tools3000::core::TraceId::setCurrent(traceId);
                }
                try {
                    const auto winCtx = tools3000::core::resolveWindowContext(targetHwnd);
                    std::string resolvedDirUtf8;
                    if (cfg.workingDirMode == "custom") {
                        const std::wstring customW = tools3000::core::extractExistingDirectoryFromText(
                            tools3000::core::WinUtils::utf8ToWstring(cfg.workingDir));
                        if (!customW.empty()) {
                            resolvedDirUtf8 = tools3000::core::WinUtils::wstringToUtf8(customW);
                        } else {
                            resolvedDirUtf8 = tools3000::core::getUserHomeDirectoryUtf8();
                        }
                    } else if (cfg.workingDirMode == "user_home") {
                        resolvedDirUtf8 = tools3000::core::getUserHomeDirectoryUtf8();
                    } else {
                        // context_window: 优先目标窗口解析出的工作目录，解析失败再回退自定义目录或用户主目录
                        resolvedDirUtf8 = winCtx.workingDir;
                        if (resolvedDirUtf8.empty() && !cfg.workingDir.empty()) {
                            const std::wstring fallbackW = tools3000::core::extractExistingDirectoryFromText(
                                tools3000::core::WinUtils::utf8ToWstring(cfg.workingDir));
                            if (!fallbackW.empty()) {
                                resolvedDirUtf8 = tools3000::core::WinUtils::wstringToUtf8(fallbackW);
                            }
                        }
                        if (resolvedDirUtf8.empty()) {
                            resolvedDirUtf8 = tools3000::core::getUserHomeDirectoryUtf8();
                        }
                    }

                    ShellTemplateVars vars{};
                    vars.dir = resolvedDirUtf8;
                    vars.file = winCtx.selectedFile;
                    vars.title = winCtx.windowTitle;
                    vars.exe = winCtx.processName;
                    if (cfg.command.find("{{clipboard}}") != std::string::npos) {
                        vars.clipboard = tools3000::core::readClipboardPlainTextSnapshot(4096);
                    }

                    const std::string expandedUtf8 = expandShellCommandTemplate(cfg.command, vars);
                    const std::wstring expandedW = tools3000::core::WinUtils::utf8ToWstring(expandedUtf8);
                    const std::wstring dirW = tools3000::core::WinUtils::utf8ToWstring(resolvedDirUtf8);
                    const std::wstring pwshPath = (cfg.shellType == "pwsh")
                        ? tools3000::core::findCommandExecutableOnSystem(L"pwsh.exe")
                        : std::wstring{};
                    const std::wstring wtPath = (cfg.useWindowsTerminal && cfg.windowStyle != "hidden")
                        ? tools3000::core::findCommandExecutableOnSystem(L"wt.exe")
                        : std::wstring{};

                    const ShellLaunchPlan plan = buildShellLaunchPlan(cfg, expandedW, dirW, pwshPath, wtPath);
                    const bool ok = tools3000::core::launchShellCommand(
                        plan.exePath, plan.arguments, plan.workingDir, plan.hiddenWindow, plan.runAsAdmin);
                    if (!ok) {
                        LOG_WARN("Gesture ShellCommand launch failed: shell={}, dir={}",
                                 cfg.shellType, resolvedDirUtf8);
                        tools3000::core::BuiltinCommandBus::instance().emitFeedbackToast(
                            tools3000::core::trUtf8("命令行执行失败，请检查命令或路径配置",
                                                    "Shell command failed to launch; check command or working directory"),
                            2200);
                    }
                } catch (const std::exception& ex) {
                    LOG_ERROR("Gesture ShellCommand worker exception: {}", ex.what());
                } catch (...) {
                    LOG_ERROR("Gesture ShellCommand worker unknown exception");
                }
            }).detach();
            return true;
        }

        case ActionType::SendText: {
            if (text.empty()) {
                LOG_WARN("GestureAction::execute SendText skipped: text is empty");
                return false;
            }
            const auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized() && dispatcher.isOwnerThread()) {
                const std::string textCopy = text;
                const bool shiftEnterCopy = sendTextShiftEnter;
                const std::string traceId = tools3000::core::TraceId::current();
                std::thread([textCopy, shiftEnterCopy, targetWindowPtr, traceId]() {
                    if (!traceId.empty()) {
                        tools3000::core::TraceId::setCurrent(traceId);
                    }
                    try {
                        (void)sendUnicodeTextWorkerImpl(textCopy, shiftEnterCopy, targetWindowPtr);
                    } catch (const std::exception& e) {
                        LOG_ERROR("Background SendText failed: error={}", e.what());
                    } catch (...) {
                        LOG_ERROR("Background SendText unknown exception");
                    }
                }).detach();
                return true;
            }
            return sendUnicodeTextWorkerImpl(text, sendTextShiftEnter, targetWindowPtr);
        }
    }
    return false;
}

// ── JSON 序列化 ──────────────────────────────────────────────────────────────

nlohmann::json GestureAction::toJson() const {
    nlohmann::json j;
    j["type"] = static_cast<int>(type);
    j["name"] = name;
    j["description"] = description;

    switch (type) {
        case ActionType::SendKeys:
            j["keyStroke"] = keyStroke.toString();
            break;
        case ActionType::LuaScript:
            j["luaScript"] = luaScript;
            if (!requestedPermissions.empty()) {
                j["permissions"] = requestedPermissions;
            }
            break;
        case ActionType::BuiltinCommand:
            j["builtinCmd"] = static_cast<int>(builtinCmd);
            if (!builtinParam.empty()) {
                j["builtinParam"] = builtinParam;
            }
            break;
        case ActionType::RunProgram:
            j["programPath"] = programPath;
            j["programArgs"] = programArgs;
            j["runMode"] = normalizeRunProgramMode(runMode);
            if (!matchCmdLine.empty()) {
                j["matchCmdLine"] = matchCmdLine;
            }
            if (!matchTitle.empty()) {
                j["matchTitle"] = matchTitle;
            }
            break;
        case ActionType::ShellCommand:
            j["shellType"] = normalizeShellType(shellType);
            j["shellCommand"] = shellCommand;
            j["shellWorkingDirMode"] = normalizeShellWorkingDirMode(shellWorkingDirMode);
            if (!shellWorkingDir.empty()) {
                j["shellWorkingDir"] = shellWorkingDir;
            }
            j["shellWindowStyle"] = normalizeShellWindowStyle(shellWindowStyle);
            j["shellRunAsAdmin"] = shellRunAsAdmin;
            j["shellUseWindowsTerminal"] = shellUseWindowsTerminal;
            break;
        case ActionType::None:
            // 无动作类型无需附加负载字段
            break;
        case ActionType::SendText:
            j["text"] = text;
            if (sendTextShiftEnter) {
                j["shiftEnter"] = true;
            }
            break;
    }
    return j;
}

GestureAction GestureAction::fromJson(const nlohmann::json& j) {
    GestureAction action;
    action.type = ActionType::SendKeys;
    action.builtinCmd = BuiltinCommand::CloseWindow;
    if (!j.is_object()) {
        return action;
    }

    if (j.contains("type")) {
        const auto& typeField = j["type"];
        if (typeField.is_number_integer()) {
            const int rawType = std::clamp(
                typeField.get<int>(),
                static_cast<int>(ActionType::SendKeys),
                static_cast<int>(kMaxActionType));
            action.type = static_cast<ActionType>(rawType);
        } else if (typeField.is_string()) {
            ActionType parsedType = ActionType::SendKeys;
            if (tryParseActionTypeString(typeField.get<std::string>(), parsedType)) {
                action.type = parsedType;
            }
        }
    }

    if (j.contains("name") && j["name"].is_string()) {
        action.name = j["name"].get<std::string>();
    }
    if (j.contains("description") && j["description"].is_string()) {
        action.description = j["description"].get<std::string>();
    }

    switch (action.type) {
        case ActionType::SendKeys:
            if (j.contains("keyStroke") && j["keyStroke"].is_string()) {
                action.keyStroke = KeyStroke::fromString(j["keyStroke"].get<std::string>());
            }
            break;
        case ActionType::LuaScript:
            if (j.contains("luaScript") && j["luaScript"].is_string()) {
                action.luaScript = j["luaScript"].get<std::string>();
            }
            if (j.contains("permissions") && j["permissions"].is_array()) {
                action.requestedPermissions.clear();
                for (const auto& perm : j["permissions"]) {
                    if (perm.is_string()) {
                        action.requestedPermissions.push_back(perm.get<std::string>());
                    }
                }
            }
            break;
        case ActionType::BuiltinCommand: {
            int rawCmd = 0;
            if (j.contains("builtinCmd")) {
                const auto& cmdField = j["builtinCmd"];
                if (cmdField.is_number_integer()) {
                    rawCmd = cmdField.get<int>();
                } else if (cmdField.is_string()) {
                    BuiltinCommand parsedCmd = BuiltinCommand::CloseWindow;
                    if (tryParseBuiltinCommandString(cmdField.get<std::string>(), parsedCmd)) {
                        rawCmd = static_cast<int>(parsedCmd);
                    }
                }
            }
            rawCmd = std::clamp(
                rawCmd,
                static_cast<int>(BuiltinCommand::CloseWindow),
                static_cast<int>(kMaxBuiltinCommand));
            action.builtinCmd = static_cast<BuiltinCommand>(rawCmd);
            if (j.contains("builtinParam") && j["builtinParam"].is_string()) {
                action.builtinParam = j["builtinParam"].get<std::string>();
            }
            break;
        }
        case ActionType::RunProgram:
            if (j.contains("programPath") && j["programPath"].is_string()) {
                action.programPath = j["programPath"].get<std::string>();
            }
            if (j.contains("programArgs") && j["programArgs"].is_string()) {
                action.programArgs = j["programArgs"].get<std::string>();
            }
            if (j.contains("runMode") && j["runMode"].is_string()) {
                action.runMode = normalizeRunProgramMode(j["runMode"].get<std::string>());
            } else {
                action.runMode = "always_new";
            }
            if (j.contains("matchCmdLine") && j["matchCmdLine"].is_string()) {
                action.matchCmdLine = j["matchCmdLine"].get<std::string>();
            }
            if (j.contains("matchTitle") && j["matchTitle"].is_string()) {
                action.matchTitle = j["matchTitle"].get<std::string>();
            }
            break;
        case ActionType::ShellCommand:
            if (j.contains("shellType") && j["shellType"].is_string()) {
                action.shellType = normalizeShellType(j["shellType"].get<std::string>());
            }
            if (j.contains("shellCommand") && j["shellCommand"].is_string()) {
                action.shellCommand = j["shellCommand"].get<std::string>();
            }
            if (j.contains("shellWorkingDirMode") && j["shellWorkingDirMode"].is_string()) {
                action.shellWorkingDirMode = normalizeShellWorkingDirMode(j["shellWorkingDirMode"].get<std::string>());
            }
            if (j.contains("shellWorkingDir") && j["shellWorkingDir"].is_string()) {
                action.shellWorkingDir = j["shellWorkingDir"].get<std::string>();
            }
            if (j.contains("shellWindowStyle") && j["shellWindowStyle"].is_string()) {
                action.shellWindowStyle = normalizeShellWindowStyle(j["shellWindowStyle"].get<std::string>());
            }
            if (j.contains("shellRunAsAdmin") && j["shellRunAsAdmin"].is_boolean()) {
                action.shellRunAsAdmin = j["shellRunAsAdmin"].get<bool>();
            }
            if (j.contains("shellUseWindowsTerminal") && j["shellUseWindowsTerminal"].is_boolean()) {
                action.shellUseWindowsTerminal = j["shellUseWindowsTerminal"].get<bool>();
            }
            break;
        case ActionType::None:
            break;
        case ActionType::SendText:
            if (j.contains("text") && j["text"].is_string()) {
                action.text = j["text"].get<std::string>();
            }
            if (action.text.empty() && j.contains("params") && j["params"].is_string()) {
                action.text = j["params"].get<std::string>();
            }
            if (j.contains("shiftEnter") && j["shiftEnter"].is_boolean()) {
                action.sendTextShiftEnter = j["shiftEnter"].get<bool>();
            }
            break;
    }
    return action;
}

nlohmann::json GestureMapping::toJson() const {
    nlohmann::json j;
    if (!id.empty()) j["id"] = id;
    j["enabled"] = enabled;
    j["instantExecute"] = instantExecute;
    j["silentToast"] = silentToast;
    j["gestureCode"] = gestureCode;
    j["action"] = action.toJson();
    return j;
}

GestureMapping GestureMapping::fromJson(const nlohmann::json& j) {
    GestureMapping mapping;
    if (!j.is_object()) {
        return mapping;
    }
    if (j.contains("id") && j["id"].is_string()) {
        mapping.id = j["id"].get<std::string>();
    }
    if (j.contains("enabled") && j["enabled"].is_boolean()) {
        mapping.enabled = j["enabled"].get<bool>();
    }
    if (j.contains("instantExecute") && j["instantExecute"].is_boolean()) {
        mapping.instantExecute = j["instantExecute"].get<bool>();
    }
    if (j.contains("silentToast") && j["silentToast"].is_boolean()) {
        mapping.silentToast = j["silentToast"].get<bool>();
    }
    if (j.contains("gestureCode") && j["gestureCode"].is_string()) {
        mapping.gestureCode = j["gestureCode"].get<std::string>();
    }
    if (j.contains("action") && j["action"].is_object()) {
        mapping.action = GestureAction::fromJson(j["action"]);
    }
    return mapping;
}

}  // namespace tools3000::gesture
