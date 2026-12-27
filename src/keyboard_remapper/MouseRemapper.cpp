// ─────────────────────────────────────────────────────────────────────────────
// MouseRemapper.cpp — 统一鼠标按键映射引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "keyboard_remapper/MouseRemapper.h"
#include "core/ipc/MessageBridge.h"
#include "keyboard_remapper/KeyboardRemapper.h"

#include "core/commands/ActionPipelineEngine.h"
#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cctype>
#include <chrono>
#include <cstring>
#include <string_view>

namespace tools3000::keyboard_remapper {

namespace {

constexpr size_t kMaxMouseTaskQueueSize = 64;
constexpr DWORD kRawInputReadyTimeoutMs = 2000;
constexpr wchar_t kRawInputWindowClassName[] = L"Tools3000_MouseRemapRawInputSink";

std::string trimAsciiLocal(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() && std::isspace(static_cast<unsigned char>(sv[start]))) {
        ++start;
    }
    size_t end = sv.size();
    while (end > start && std::isspace(static_cast<unsigned char>(sv[end - 1]))) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

std::string toLowerAsciiLocal(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (unsigned char ch : sv) {
        out.push_back(static_cast<char>(std::tolower(ch)));
    }
    return out;
}

std::string toUpperAsciiLocal(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (unsigned char ch : sv) {
        out.push_back(static_cast<char>(std::toupper(ch)));
    }
    return out;
}

std::string stripUnderscoreAndLower(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (unsigned char ch : sv) {
        if (ch == '_' || ch == '-' || ch == ' ') {
            continue;
        }
        out.push_back(static_cast<char>(std::tolower(ch)));
    }
    return out;
}

std::vector<std::string> normalizeAppList(const nlohmann::json& rawArr) {
    std::vector<std::string> out;
    if (!rawArr.is_array()) {
        return out;
    }
    for (const auto& item : rawArr) {
        if (!item.is_string()) continue;
        const std::string norm = MouseRemapMatcher::normalizeProcessName(item.get<std::string>());
        if (norm.empty()) continue;
        if (std::find(out.begin(), out.end(), norm) == out.end()) {
            out.push_back(norm);
        }
    }
    return out;
}

std::string lookupVendorNameByVid(std::string_view vidUpper) {
    if (vidUpper == "046D") return "Logitech";
    if (vidUpper == "1532") return "Razer";
    if (vidUpper == "045E") return "Microsoft";
    if (vidUpper == "1B1C") return "Corsair";
    if (vidUpper == "1038") return "SteelSeries";
    if (vidUpper == "05AC") return "Apple";
    if (vidUpper == "413C") return "Dell";
    if (vidUpper == "03F0") return "HP";
    if (vidUpper == "0B05") return "ASUS";
    if (vidUpper == "17EF") return "Lenovo";
    if (vidUpper == "258A") return "SINO WEALTH";
    if (vidUpper == "24AE") return "Rapoo";
    if (vidUpper == "3434") return "Keychron";
    if (vidUpper == "0951") return "HyperX";
    if (vidUpper == "1E7D") return "ROCCAT";
    if (vidUpper == "046A") return "Cherry";
    if (vidUpper == "093A") return "PixArt";
    if (vidUpper == "25A7") return "Areson";
    if (vidUpper == "3554") return "VGN / ATK";
    if (vidUpper == "3710") return "Pulsar";
    if (vidUpper == "260D") return "Dareu";
    return {};
}

std::string extractHexTokenAfterPrefix(std::string_view upperPath, std::string_view prefix) {
    const size_t pos = upperPath.find(prefix);
    if (pos == std::string_view::npos) {
        return {};
    }
    const size_t start = pos + prefix.size();
    size_t len = 0;
    while (start + len < upperPath.size() && len < 8) {
        const char ch = upperPath[start + len];
        const bool isHex = (ch >= '0' && ch <= '9') || (ch >= 'A' && ch <= 'F');
        if (!isHex) break;
        ++len;
    }
    if (len < 4) {
        return {};
    }
    return std::string(upperPath.substr(start, len));
}

bool isExtendedVkForMouseSend(uint32_t vk) noexcept {
    switch (vk) {
        case VK_UP:
        case VK_DOWN:
        case VK_LEFT:
        case VK_RIGHT:
        case VK_HOME:
        case VK_END:
        case VK_PRIOR:
        case VK_NEXT:
        case VK_INSERT:
        case VK_DELETE:
        case VK_DIVIDE:
        case VK_NUMLOCK:
        case VK_RCONTROL:
        case VK_RMENU:
        case VK_LWIN:
        case VK_RWIN:
        case VK_APPS:
        case VK_SNAPSHOT:
            return true;
        default:
            return false;
    }
}

INPUT makeTaggedKeyInput(uint32_t vk, bool keyUp, ULONG_PTR extraInfo) noexcept {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = static_cast<WORD>(vk);
    in.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
    in.ki.dwFlags = (keyUp ? KEYEVENTF_KEYUP : 0u) |
                    (isExtendedVkForMouseSend(vk) ? KEYEVENTF_EXTENDEDKEY : 0u);
    in.ki.dwExtraInfo = extraInfo;
    return in;
}

INPUT makeRemappedOutputKeyInput(uint32_t vk, bool keyUp) noexcept {
    return makeTaggedKeyInput(vk, keyUp, kRemapperOutputTag);
}

INPUT makeInternalControlKeyInput(uint32_t vk, bool keyUp) noexcept {
    return makeTaggedKeyInput(vk, keyUp, kRemapperInjectedTag);
}

int computeRuleSpecificityScore(const MouseRemapRule& rule) noexcept {
    int score = 0;
    if (!rule.deviceFilter.empty()) {
        score += 4;
    }
    if (rule.appScopeMode == MouseAppScopeMode::Whitelist) {
        score += 2;
    } else if (rule.appScopeMode == MouseAppScopeMode::Blacklist) {
        score += 1;
    }
    return score;
}

std::string queryRawDevicePathUtf8(HANDLE hDevice) {
    if (!hDevice) return {};
    UINT charCount = 0;
    if (GetRawInputDeviceInfoW(hDevice, RIDI_DEVICENAME, nullptr, &charCount) != 0 || charCount == 0) {
        return {};
    }
    if (charCount > 4096) {
        return {};
    }
    std::wstring buf(charCount, L'\0');
    const UINT copied = GetRawInputDeviceInfoW(hDevice, RIDI_DEVICENAME, buf.data(), &charCount);
    if (copied == static_cast<UINT>(-1) || copied == 0) {
        return {};
    }
    while (!buf.empty() && buf.back() == L'\0') {
        buf.pop_back();
    }
    return tools3000::core::WinUtils::wstringToUtf8(buf);
}

uint64_t steadyNowMs() noexcept {
    return static_cast<uint64_t>(std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count());
}

size_t slotIndexForMouseButton(MouseRemapButton btn) noexcept {
    switch (btn) {
        case MouseRemapButton::Middle: return 0;
        case MouseRemapButton::X1: return 1;
        case MouseRemapButton::X2: return 2;
        default: return 3;
    }
}

MouseRemapButton buttonFromHookMessage(WPARAM wParam, DWORD mouseData) noexcept {
    if (wParam == WM_MBUTTONDOWN || wParam == WM_MBUTTONUP) {
        return MouseRemapButton::Middle;
    }
    if (wParam == WM_XBUTTONDOWN || wParam == WM_XBUTTONUP) {
        const WORD xBtn = HIWORD(mouseData);
        if (xBtn == XBUTTON1) return MouseRemapButton::X1;
        if (xBtn == XBUTTON2) return MouseRemapButton::X2;
    }
    return MouseRemapButton::None;
}

/// WH_MOUSE_LL 离散按键专用极速单 PID 进程名解析（0 Toolhelp32 全表遍历，兼容受保护进程免句柄回退）
std::string queryFastProcessNameByPid(DWORD pid) noexcept {
    if (pid == 0) {
        return {};
    }
    try {
        std::wstring fullPath;
        if (HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid)) {
            wchar_t stackBuf[512]{};
            DWORD size = static_cast<DWORD>(std::size(stackBuf));
            if (QueryFullProcessImageNameW(hProc, 0, stackBuf, &size) && size > 0) {
                fullPath.assign(stackBuf, size);
            }
            CloseHandle(hProc);
        }
        if (fullPath.empty()) {
            fullPath = tools3000::core::WinUtils::queryProcessImagePathNoHandle(pid);
        }
        if (fullPath.empty()) {
            return {};
        }
        const std::wstring fileName =
            tools3000::core::WinUtils::extractProcessFileNameFromPath(fullPath);
        if (fileName.empty()) {
            return {};
        }
        return MouseRemapMatcher::normalizeProcessName(
            tools3000::core::WinUtils::wstringToUtf8(fileName));
    } catch (...) {
        return {};
    }
}

}  // namespace

// ─────────────────────────────────────────────────────────────────────────────
// MouseRemapMatcher — 纯函数解析与匹配实现
// ─────────────────────────────────────────────────────────────────────────────

MouseRemapButton MouseRemapMatcher::parseButton(std::string_view raw) noexcept {
    const std::string s = toLowerAsciiLocal(trimAsciiLocal(raw));
    if (s == "middle" || s == "mbutton" || s == "mouse3") return MouseRemapButton::Middle;
    if (s == "x1" || s == "xbutton1" || s == "mouse4" || s == "back") return MouseRemapButton::X1;
    if (s == "x2" || s == "xbutton2" || s == "mouse5" || s == "forward") return MouseRemapButton::X2;
    if (s == "tilt_left" || s == "tiltleft" || s == "hwheel_left" || s == "wheel_left") {
        return MouseRemapButton::TiltLeft;
    }
    if (s == "tilt_right" || s == "tiltright" || s == "hwheel_right" || s == "wheel_right") {
        return MouseRemapButton::TiltRight;
    }
    return MouseRemapButton::None;
}

const char* MouseRemapMatcher::buttonToString(MouseRemapButton btn) noexcept {
    switch (btn) {
        case MouseRemapButton::Middle: return "middle";
        case MouseRemapButton::X1: return "x1";
        case MouseRemapButton::X2: return "x2";
        case MouseRemapButton::TiltLeft: return "tilt_left";
        case MouseRemapButton::TiltRight: return "tilt_right";
        case MouseRemapButton::None:
        default: return "";
    }
}

MouseTriggerMode MouseRemapMatcher::parseTriggerMode(std::string_view raw) noexcept {
    const std::string s = toLowerAsciiLocal(trimAsciiLocal(raw));
    if (s == "double_click" || s == "doubleclick" || s == "double") {
        return MouseTriggerMode::DoubleClick;
    }
    if (s == "long_press" || s == "longpress" || s == "hold") {
        return MouseTriggerMode::LongPress;
    }
    return MouseTriggerMode::Click;
}

const char* MouseRemapMatcher::triggerModeToString(MouseTriggerMode mode) noexcept {
    switch (mode) {
        case MouseTriggerMode::DoubleClick: return "double_click";
        case MouseTriggerMode::LongPress: return "long_press";
        case MouseTriggerMode::Click:
        default: return "click";
    }
}

MouseAppScopeMode MouseRemapMatcher::parseAppScopeMode(std::string_view raw) noexcept {
    const std::string s = toLowerAsciiLocal(trimAsciiLocal(raw));
    if (s == "whitelist" || s == "include" || s == "only") {
        return MouseAppScopeMode::Whitelist;
    }
    if (s == "blacklist" || s == "exclude") {
        return MouseAppScopeMode::Blacklist;
    }
    return MouseAppScopeMode::All;
}

const char* MouseRemapMatcher::appScopeModeToString(MouseAppScopeMode mode) noexcept {
    switch (mode) {
        case MouseAppScopeMode::Whitelist: return "whitelist";
        case MouseAppScopeMode::Blacklist: return "blacklist";
        case MouseAppScopeMode::All:
        default: return "all";
    }
}

MouseTargetType MouseRemapMatcher::parseTargetType(std::string_view raw) noexcept {
    const std::string s = toLowerAsciiLocal(trimAsciiLocal(raw));
    if (s == "combo" || s == "shortcut" || s == "hotkey") return MouseTargetType::Combo;
    if (s == "key") return MouseTargetType::Key;
    if (s == "builtin" || s == "command") return MouseTargetType::Builtin;
    if (s == "workflow") return MouseTargetType::Workflow;
    if (s == "program" || s == "app") return MouseTargetType::Program;
    if (s == "text") return MouseTargetType::Text;
    return MouseTargetType::Disabled;
}

const char* MouseRemapMatcher::targetTypeToString(MouseTargetType type) noexcept {
    switch (type) {
        case MouseTargetType::Combo: return "combo";
        case MouseTargetType::Key: return "key";
        case MouseTargetType::Builtin: return "builtin";
        case MouseTargetType::Workflow: return "workflow";
        case MouseTargetType::Program: return "program";
        case MouseTargetType::Text: return "text";
        case MouseTargetType::Disabled:
        default: return "disabled";
    }
}

uint8_t MouseRemapMatcher::parseModifiersJson(const nlohmann::json& arr) noexcept {
    uint8_t mask = 0;
    if (!arr.is_array()) {
        return mask;
    }
    for (const auto& item : arr) {
        if (!item.is_string()) continue;
        const std::string s = toLowerAsciiLocal(trimAsciiLocal(item.get<std::string>()));
        if (s == "ctrl" || s == "control") mask |= MOUSE_MOD_CTRL;
        else if (s == "alt" || s == "menu") mask |= MOUSE_MOD_ALT;
        else if (s == "shift") mask |= MOUSE_MOD_SHIFT;
    }
    return mask;
}

nlohmann::json MouseRemapMatcher::modifiersToJson(uint8_t mods) {
    nlohmann::json arr = nlohmann::json::array();
    if ((mods & MOUSE_MOD_CTRL) != 0) arr.push_back("ctrl");
    if ((mods & MOUSE_MOD_ALT) != 0) arr.push_back("alt");
    if ((mods & MOUSE_MOD_SHIFT) != 0) arr.push_back("shift");
    return arr;
}

int MouseRemapMatcher::clampLongPressMs(int raw) noexcept {
    return (std::clamp)(raw, kMinMouseLongPressMs, kMaxMouseLongPressMs);
}

int MouseRemapMatcher::clampDoubleClickMs(int raw) noexcept {
    return (std::clamp)(raw, kMinMouseDoubleClickMs, kMaxMouseDoubleClickMs);
}

std::string MouseRemapMatcher::normalizeProcessName(std::string_view raw) {
    std::string s = trimAsciiLocal(raw);
    if (s.size() >= 2 && s.front() == '"' && s.back() == '"') {
        s = s.substr(1, s.size() - 2);
    }
    const size_t slash = s.find_last_of("\\/");
    if (slash != std::string::npos) {
        s = s.substr(slash + 1);
    }
    return toLowerAsciiLocal(s);
}

MouseDeviceInfo MouseRemapMatcher::parseDeviceInfoFromPath(std::string_view rawPath, HANDLE handle) {
    MouseDeviceInfo info{};
    info.handle = handle;
    info.rawPath = tools3000::core::WinUtils::sanitizeUtf8(rawPath);

    const std::string upper = toUpperAsciiLocal(info.rawPath);
    const std::string vid = extractHexTokenAfterPrefix(upper, "VID_");
    const std::string pid = extractHexTokenAfterPrefix(upper, "PID_");

    if (!vid.empty() && !pid.empty()) {
        info.deviceId = "VID_" + vid + "&PID_" + pid;
        info.vendorName = lookupVendorNameByVid(vid);
        if (!info.vendorName.empty()) {
            info.displayName = info.vendorName + " Mouse (" + info.deviceId + ")";
        } else {
            info.displayName = "HID Mouse (" + info.deviceId + ")";
        }
        return info;
    }

    // 蓝牙或虚拟/PS2 鼠标回退解析（如 BTHENUM / ACPI / RDP_MOU）
    if (upper.find("RDP_MOU") != std::string::npos) {
        info.deviceId = "RDP_MOU";
        info.vendorName = "Microsoft";
        info.displayName = "Remote Desktop Mouse (RDP_MOU)";
        return info;
    }
    if (upper.find("SYN") != std::string::npos || upper.find("ELAN") != std::string::npos) {
        const bool isElan = upper.find("ELAN") != std::string::npos;
        info.vendorName = isElan ? "ELAN" : "Synaptics";
        info.deviceId = isElan ? "TOUCHPAD_ELAN" : "TOUCHPAD_SYN";
        info.displayName = info.vendorName + " Touchpad";
        return info;
    }

    // 兜底：截取第一段稳定的设备实例标识（去掉 GUID）
    std::string fallback = upper;
    if (fallback.rfind("\\\\?\\", 0) == 0) {
        fallback = fallback.substr(4);
    }
    const size_t bracePos = fallback.find("#{");
    if (bracePos != std::string::npos) {
        fallback.resize(bracePos);
    }
    if (fallback.size() > 48) {
        fallback.resize(48);
    }
    info.deviceId = fallback.empty() ? "GENERIC_MOUSE" : fallback;
    info.vendorName = "Generic";
    info.displayName = "Mouse (" + info.deviceId + ")";
    return info;
}

std::optional<tools3000::core::BuiltinCommand> MouseRemapMatcher::parseBuiltinCommandName(
    std::string_view raw) noexcept {
    using tools3000::core::BuiltinCommand;
    const std::string trimmed = trimAsciiLocal(raw);
    if (trimmed.empty()) {
        return std::nullopt;
    }
    if (auto numOrAlias = KeyboardRemapper::parseBuiltinCommandValue(trimmed)) {
        return numOrAlias;
    }
    const std::string key = stripUnderscoreAndLower(trimmed);
    if (key == "closewindow") return BuiltinCommand::CloseWindow;
    if (key == "closetab") return BuiltinCommand::CloseTab;
    if (key == "maximizewindow") return BuiltinCommand::MaximizeWindow;
    if (key == "minimizewindow") return BuiltinCommand::MinimizeWindow;
    if (key == "restorewindow") return BuiltinCommand::RestoreWindow;
    if (key == "showdesktop") return BuiltinCommand::ShowDesktop;
    if (key == "switchdesktop") return BuiltinCommand::SwitchDesktop;
    if (key == "taskview") return BuiltinCommand::TaskView;
    if (key == "lockscreen") return BuiltinCommand::LockScreen;
    if (key == "pausegestures") return BuiltinCommand::PauseGestures;
    if (key == "takescreenshot" || key == "screenshot") return BuiltinCommand::TakeScreenshot;
    if (key == "startrecording") return BuiltinCommand::StartRecording;
    if (key == "restoreclosedtab") return BuiltinCommand::RestoreClosedTab;
    if (key == "toggletopmost") return BuiltinCommand::ToggleTopmost;
    if (key == "togglewindowtransparency") return BuiltinCommand::ToggleWindowTransparency;
    if (key == "websearch") return BuiltinCommand::WebSearch;
    if (key == "togglesearch" || key == "search") return BuiltinCommand::ToggleSearch;
    if (key == "pasteaspin") return BuiltinCommand::PasteAsPin;
    if (key == "medianext") return BuiltinCommand::MediaNext;
    if (key == "mediaprev") return BuiltinCommand::MediaPrev;
    if (key == "mediaplaypause") return BuiltinCommand::MediaPlayPause;
    if (key == "volumeup") return BuiltinCommand::VolumeUp;
    if (key == "volumedown") return BuiltinCommand::VolumeDown;
    if (key == "volumemute") return BuiltinCommand::VolumeMute;
    if (key == "prevvirtualdesktop" || key == "prevdesktop") return BuiltinCommand::PrevVirtualDesktop;
    if (key == "nextvirtualdesktop" || key == "nextdesktop") return BuiltinCommand::NextVirtualDesktop;
    if (key == "deletekey") return BuiltinCommand::DeleteKey;
    if (key == "backspacekey") return BuiltinCommand::BackspaceKey;
    if (key == "brightnessup") return BuiltinCommand::BrightnessUp;
    if (key == "brightnessdown") return BuiltinCommand::BrightnessDown;
    if (key == "quicktranslate") return BuiltinCommand::QuickTranslate;
    if (key == "windowkitnextzone") return BuiltinCommand::WindowKitNextZone;
    if (key == "windowkitprevzone") return BuiltinCommand::WindowKitPrevZone;
    if (key == "windowkitrestorezone") return BuiltinCommand::WindowKitRestoreZone;
    if (key == "windowkitmovenextmonitor") return BuiltinCommand::WindowKitMoveNextMonitor;
    if (key == "windowkitminimizetotray") return BuiltinCommand::WindowKitMinimizeToTray;
    if (key == "windowkitquickswitch") return BuiltinCommand::WindowKitQuickSwitch;
    if (key == "windowkitopenlayouteditor") return BuiltinCommand::WindowKitOpenLayoutEditor;
    if (key == "windowkitrestorealltray") return BuiltinCommand::WindowKitRestoreAllTray;
    if (key == "windowkitrescueoffscreen") return BuiltinCommand::WindowKitRescueOffscreen;
    if (key == "appvolumeup") return BuiltinCommand::AppVolumeUp;
    if (key == "appvolumedown") return BuiltinCommand::AppVolumeDown;
    if (key == "appvolumemute") return BuiltinCommand::AppVolumeMute;
    if (key == "showstartmenu") return BuiltinCommand::ShowStartMenu;
    if (key == "scrolltotop") return BuiltinCommand::ScrollToTop;
    if (key == "scrolltobottom") return BuiltinCommand::ScrollToBottom;
    if (key == "disablegesturesforcurrentapp") return BuiltinCommand::DisableGesturesForCurrentApp;
    if (key == "translateinplacereplace") return BuiltinCommand::TranslateInPlaceReplace;
    if (key == "opensuperpanel" || key == "superpanel") return BuiltinCommand::OpenSuperPanel;
    if (key == "captureregionocr") return BuiltinCommand::CaptureRegionOcr;
    if (key == "captureregiontranslate") return BuiltinCommand::CaptureRegionTranslate;
    if (key == "executeworkflow") return BuiltinCommand::ExecuteWorkflow;
    if (key == "opentodo") return BuiltinCommand::OpenTodo;
    if (key == "togglescreenannotator") return BuiltinCommand::ToggleScreenAnnotator;
    if (key == "convertchinesescript") return BuiltinCommand::ConvertChineseScript;
    if (key == "captureregionocrsilentcopy") return BuiltinCommand::CaptureRegionOcrSilentCopy;
    if (key == "toggledesktopicons") return BuiltinCommand::ToggleDesktopIcons;
    return std::nullopt;
}

bool MouseRemapMatcher::isOwnProcessName(std::string_view processName) noexcept {
    try {
        const std::string norm = normalizeProcessName(processName);
        return norm == "tools3000.exe" || norm == "tools3000_gpuihost.exe";
    } catch (...) {
        return false;
    }
}

bool MouseRemapMatcher::shouldExemptTarget(
    bool isCurrentProcessWindow,
    std::string_view targetProcess) noexcept {
    return isCurrentProcessWindow || isOwnProcessName(targetProcess);
}

MouseTargetWindowInfo MouseRemapMatcher::resolveTargetWindowPolicy(
    HWND cursorRootHwnd,
    DWORD cursorPid,
    HWND foregroundHwnd,
    DWORD foregroundPid,
    DWORD currentPid,
    std::string_view cachedForegroundProcess,
    const std::function<std::string(DWORD)>& pidProcessLookup) {
    MouseTargetWindowInfo info{};
    const bool hasCursorWindow = (cursorRootHwnd != nullptr);
    info.rootHwnd = hasCursorWindow ? cursorRootHwnd : foregroundHwnd;
    info.pid = hasCursorWindow ? cursorPid : foregroundPid;

    const bool isSelfPid = (info.pid != 0 && currentPid != 0 && info.pid == currentPid);
    if (isSelfPid) {
        info.isOwnProcess = true;
        return info;
    }

    const bool sameAsForeground =
        !hasCursorWindow ||
        (foregroundHwnd != nullptr && cursorRootHwnd == foregroundHwnd) ||
        (info.pid != 0 && foregroundPid != 0 && info.pid == foregroundPid);

    if (sameAsForeground && !cachedForegroundProcess.empty()) {
        info.processName = normalizeProcessName(cachedForegroundProcess);
    } else if (info.pid != 0 && pidProcessLookup) {
        info.processName = normalizeProcessName(pidProcessLookup(info.pid));
    }

    if (info.processName.empty() && sameAsForeground && !cachedForegroundProcess.empty()) {
        info.processName = normalizeProcessName(cachedForegroundProcess);
    }

    info.isOwnProcess = shouldExemptTarget(false, info.processName);
    return info;
}

bool MouseRemapMatcher::matchesAppScope(
    MouseAppScopeMode mode,
    const std::vector<std::string>& apps,
    std::string_view foregroundProcess) noexcept {
    if (mode == MouseAppScopeMode::All) {
        return true;
    }
    const std::string fg = normalizeProcessName(foregroundProcess);
    if (mode == MouseAppScopeMode::Whitelist) {
        if (apps.empty() || fg.empty()) {
            return false;
        }
        for (const auto& app : apps) {
            if (normalizeProcessName(app) == fg) {
                return true;
            }
        }
        return false;
    }
    // Blacklist
    if (fg.empty()) {
        return true;
    }
    for (const auto& app : apps) {
        if (normalizeProcessName(app) == fg) {
            return false;
        }
    }
    return true;
}

bool MouseRemapMatcher::matchesDeviceFilter(
    std::string_view filter,
    std::string_view deviceId,
    std::string_view deviceName) noexcept {
    const std::string f = toLowerAsciiLocal(trimAsciiLocal(filter));
    if (f.empty()) {
        return true;
    }
    const std::string idLow = toLowerAsciiLocal(trimAsciiLocal(deviceId));
    const std::string nameLow = toLowerAsciiLocal(trimAsciiLocal(deviceName));
    if (idLow.empty() && nameLow.empty()) {
        return false;
    }
    if (!idLow.empty() && (idLow == f || idLow.find(f) != std::string::npos)) {
        return true;
    }
    if (!nameLow.empty() && nameLow.find(f) != std::string::npos) {
        return true;
    }
    return false;
}

bool MouseRemapMatcher::shouldSuppressMiddleAutoScroll(
    const MouseRemapperSettings& settings,
    std::string_view foregroundProcess) noexcept {
    if (!settings.suppressMiddleAutoScroll) {
        return false;
    }
    if (isOwnProcessName(foregroundProcess)) {
        return false;
    }
    if (settings.suppressMiddleAutoScrollApps.empty()) {
        return true;
    }
    const std::string fg = normalizeProcessName(foregroundProcess);
    if (fg.empty()) {
        return false;
    }
    for (const auto& app : settings.suppressMiddleAutoScrollApps) {
        if (normalizeProcessName(app) == fg) {
            return true;
        }
    }
    return false;
}

MouseRemapMatcher::MatchedButtonRules MouseRemapMatcher::matchRulesForButton(
    const MouseRemapperSettings& settings,
    MouseRemapButton button,
    uint8_t modifiers,
    std::string_view foregroundProcess,
    std::string_view activeDeviceId,
    std::string_view activeDeviceName) noexcept {
    MatchedButtonRules matched{};
    if (button == MouseRemapButton::None) {
        return matched;
    }
    if (isOwnProcessName(foregroundProcess)) {
        return matched;
    }

    int clickScore = -1;
    int doubleScore = -1;
    int longScore = -1;
    const uint8_t normMods = static_cast<uint8_t>(modifiers & (MOUSE_MOD_CTRL | MOUSE_MOD_ALT | MOUSE_MOD_SHIFT));

    for (const auto& rule : settings.rules) {
        if (!rule.enabled || rule.button != button) continue;
        if (rule.modifiers != normMods) continue;
        if (!matchesAppScope(rule.appScopeMode, rule.apps, foregroundProcess)) continue;
        if (!matchesDeviceFilter(rule.deviceFilter, activeDeviceId, activeDeviceName)) continue;

        const int score = computeRuleSpecificityScore(rule);
        const MouseTriggerMode effectiveMode =
            (button == MouseRemapButton::TiltLeft || button == MouseRemapButton::TiltRight)
                ? MouseTriggerMode::Click
                : rule.triggerMode;

        if (effectiveMode == MouseTriggerMode::Click) {
            if (score > clickScore) {
                matched.clickRule = &rule;
                clickScore = score;
            }
        } else if (effectiveMode == MouseTriggerMode::DoubleClick) {
            if (score > doubleScore) {
                matched.doubleClickRule = &rule;
                doubleScore = score;
            }
        } else if (effectiveMode == MouseTriggerMode::LongPress) {
            if (score > longScore) {
                matched.longPressRule = &rule;
                longScore = score;
            }
        }
    }
    return matched;
}

MouseRemapperSettings MouseRemapMatcher::settingsFromJson(const nlohmann::json& raw) {
    MouseRemapperSettings out{};
    if (!raw.is_object()) {
        return out;
    }
    out.enabled = raw.value("enabled", false);
    out.suppressMiddleAutoScroll = raw.value("suppressMiddleAutoScroll", false);
    if (raw.contains("suppressMiddleAutoScrollApps")) {
        out.suppressMiddleAutoScrollApps = normalizeAppList(raw["suppressMiddleAutoScrollApps"]);
    }
    if (!raw.contains("rules") || !raw["rules"].is_array()) {
        return out;
    }

    size_t autoIdx = 0;
    for (const auto& item : raw["rules"]) {
        if (!item.is_object()) continue;
        const MouseRemapButton btn = parseButton(item.value("button", std::string{}));
        if (btn == MouseRemapButton::None) continue;

        MouseRemapRule rule{};
        rule.id = trimAsciiLocal(item.value("id", std::string{}));
        if (rule.id.empty()) {
            rule.id = "mouse-rule-" + std::to_string(autoIdx);
        }
        rule.name = trimAsciiLocal(item.value("name", std::string{}));
        rule.enabled = item.value("enabled", true);
        rule.button = btn;
        if (item.contains("modifiers")) {
            rule.modifiers = parseModifiersJson(item["modifiers"]);
        }
        rule.triggerMode = parseTriggerMode(item.value("triggerMode", std::string("click")));
        if (btn == MouseRemapButton::TiltLeft || btn == MouseRemapButton::TiltRight) {
            rule.triggerMode = MouseTriggerMode::Click;
        }
        rule.longPressMs = clampLongPressMs(item.value("longPressMs", kDefaultMouseLongPressMs));
        rule.doubleClickMs = clampDoubleClickMs(item.value("doubleClickMs", kDefaultMouseDoubleClickMs));
        rule.appScopeMode = parseAppScopeMode(item.value("appScopeMode", std::string("all")));
        if (item.contains("apps")) {
            rule.apps = normalizeAppList(item["apps"]);
        }
        rule.deviceFilter = trimAsciiLocal(item.value("deviceFilter", std::string{}));
        rule.targetType = parseTargetType(item.value("targetType", std::string("disabled")));
        if (item.contains("targetValue")) {
            if (item["targetValue"].is_string()) {
                rule.targetValue = item["targetValue"].get<std::string>();
            } else if (item["targetValue"].is_number_integer()) {
                rule.targetValue = std::to_string(item["targetValue"].get<int>());
            } else if (item["targetValue"].is_object()) {
                rule.targetValue = item["targetValue"].dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
            }
        }
        if (rule.targetType == MouseTargetType::Disabled) {
            rule.targetValue.clear();
        }
        if (rule.name.empty()) {
            rule.name = std::string(buttonToString(rule.button)) + " -> " + targetTypeToString(rule.targetType);
        }
        out.rules.push_back(std::move(rule));
        ++autoIdx;
    }
    return out;
}

nlohmann::json MouseRemapMatcher::settingsToJson(const MouseRemapperSettings& settings) {
    nlohmann::json rulesJson = nlohmann::json::array();
    for (const auto& r : settings.rules) {
        rulesJson.push_back({
            {"id", r.id},
            {"name", r.name},
            {"enabled", r.enabled},
            {"button", buttonToString(r.button)},
            {"modifiers", modifiersToJson(r.modifiers)},
            {"triggerMode", triggerModeToString(r.triggerMode)},
            {"longPressMs", clampLongPressMs(r.longPressMs)},
            {"doubleClickMs", clampDoubleClickMs(r.doubleClickMs)},
            {"appScopeMode", appScopeModeToString(r.appScopeMode)},
            {"apps", r.apps},
            {"deviceFilter", r.deviceFilter},
            {"targetType", targetTypeToString(r.targetType)},
            {"targetValue", r.targetValue},
        });
    }
    return {
        {"enabled", settings.enabled},
        {"suppressMiddleAutoScroll", settings.suppressMiddleAutoScroll},
        {"suppressMiddleAutoScrollApps", settings.suppressMiddleAutoScrollApps},
        {"rules", std::move(rulesJson)},
    };
}

nlohmann::json MouseRemapMatcher::buildDefaultSettingsJson() {
    return settingsToJson(MouseRemapperSettings{});
}

// ─────────────────────────────────────────────────────────────────────────────
// MouseRemapStateMachine — 纯内存时间驱动状态机
// ─────────────────────────────────────────────────────────────────────────────

void MouseRemapStateMachine::setSettings(const MouseRemapperSettings& settings) {
    m_settings = settings;
    reset();
}

void MouseRemapStateMachine::reset() noexcept {
    for (auto& slot : m_slots) {
        slot.clear();
    }
}

size_t MouseRemapStateMachine::slotIndexForButton(MouseRemapButton btn) noexcept {
    switch (btn) {
        case MouseRemapButton::Middle: return 0;
        case MouseRemapButton::X1: return 1;
        case MouseRemapButton::X2: return 2;
        default: return 3;
    }
}

MouseRemapDecision MouseRemapStateMachine::makeDispatchDecision(
    const MouseRemapRule& rule,
    uint8_t modifiers,
    bool consumeEvent) {
    MouseRemapDecision dec{};
    dec.consumeEvent = consumeEvent;
    dec.triggerModifiers = modifiers;
    if (rule.targetType == MouseTargetType::Disabled) {
        dec.action = MouseRemapActionKind::SuppressOnly;
    } else {
        dec.action = MouseRemapActionKind::DispatchRule;
        dec.matchedRule = rule;
    }
    return dec;
}

MouseRemapDecision MouseRemapStateMachine::makeFallbackOrSuppressDecision(
    MouseRemapButton btn,
    bool suppressMiddleFallback,
    uint8_t modifiers,
    bool consumeEvent) noexcept {
    MouseRemapDecision dec{};
    dec.consumeEvent = consumeEvent;
    dec.triggerModifiers = modifiers;
    if (btn == MouseRemapButton::Middle && suppressMiddleFallback) {
        dec.action = MouseRemapActionKind::SuppressOnly;
    } else {
        dec.action = MouseRemapActionKind::ReplayNativeClick;
        dec.replayButton = btn;
    }
    return dec;
}

MouseRemapDecision MouseRemapStateMachine::handleTilt(
    MouseRemapButton btn,
    const MouseRemapContext& ctx) {
    if (MouseRemapMatcher::shouldExemptTarget(ctx.targetIsOwnProcess, ctx.foregroundProcess)) {
        return {};
    }
    const auto matched = MouseRemapMatcher::matchRulesForButton(
        m_settings, btn, ctx.modifiers, ctx.foregroundProcess, ctx.activeDeviceId, ctx.activeDeviceName);
    if (!matched.clickRule) {
        return {};
    }
    return makeDispatchDecision(*matched.clickRule, ctx.modifiers, /*consumeEvent=*/true);
}

MouseRemapDecision MouseRemapStateMachine::handleButtonDown(
    MouseRemapButton btn,
    const MouseRemapContext& ctx) {
    const size_t idx = slotIndexForButton(btn);
    if (idx >= m_slots.size()) {
        return {};
    }
    auto& slot = m_slots[idx];

    // Tools3000 自身交互浮层/界面（如 PinWindow / 截图 / 录屏 / 托盘菜单）绝对豁免拦截与中键屏蔽：
    // 若先前在外部应用留下挂起双击槽位，干净复位后立即放行原事件给自身窗口。
    if (MouseRemapMatcher::shouldExemptTarget(ctx.targetIsOwnProcess, ctx.foregroundProcess)) {
        if (slot.phase != SlotPhase::Idle) {
            slot.clear();
        }
        return {};
    }

    const uint8_t normMods = static_cast<uint8_t>(ctx.modifiers & (MOUSE_MOD_CTRL | MOUSE_MOD_ALT | MOUSE_MOD_SHIFT));

    // 双击窗口内迎来第二次按下（同按键且修饰键一致）-> 0 延迟立刻派发双击规则！
    if (slot.phase == SlotPhase::WaitingSecondClick &&
        slot.hasDoubleClickRule &&
        slot.armedModifiers == normMods &&
        ctx.nowMs <= slot.deadlineMs) {
        const MouseRemapRule dblRule = slot.doubleClickRule;
        slot.phase = SlotPhase::SecondClickDown;
        slot.deadlineMs = 0;
        return makeDispatchDecision(dblRule, normMods, /*consumeEvent=*/true);
    }

    // 若上一次按压状态因丢 Up 或修饰键变化而残留，干净复位后再按新按压裁决
    if (slot.phase != SlotPhase::Idle) {
        slot.clear();
    }

    const bool suppressMiddle =
        (btn == MouseRemapButton::Middle) &&
        MouseRemapMatcher::shouldSuppressMiddleAutoScroll(m_settings, ctx.foregroundProcess);
    const auto matched = MouseRemapMatcher::matchRulesForButton(
        m_settings, btn, normMods, ctx.foregroundProcess, ctx.activeDeviceId, ctx.activeDeviceName);

    if (!matched.hasAny()) {
        if (suppressMiddle) {
            slot.phase = SlotPhase::ConsumedClickDown;
            slot.button = btn;
            slot.armedModifiers = normMods;
            slot.suppressMiddleFallback = true;
            MouseRemapDecision dec{};
            dec.consumeEvent = true;
            dec.action = MouseRemapActionKind::SuppressOnly;
            dec.triggerModifiers = normMods;
            return dec;
        }
        return {};
    }

    // 纯单击规则（无双击与长按共存）：按下即 0 延迟触发，彻底杜绝中键弹出滚动指示器
    if (matched.clickRule != nullptr &&
        matched.doubleClickRule == nullptr &&
        matched.longPressRule == nullptr) {
        slot.phase = SlotPhase::ConsumedClickDown;
        slot.button = btn;
        slot.armedModifiers = normMods;
        slot.hasClickRule = true;
        slot.clickRule = *matched.clickRule;
        return makeDispatchDecision(*matched.clickRule, normMods, /*consumeEvent=*/true);
    }

    // 存在长按和/或双击规则：先吞掉 Down 并缓存当前上下文规则快照
    slot.button = btn;
    slot.armedModifiers = normMods;
    slot.suppressMiddleFallback = suppressMiddle;
    if (matched.clickRule != nullptr) {
        slot.hasClickRule = true;
        slot.clickRule = *matched.clickRule;
    }
    if (matched.doubleClickRule != nullptr) {
        slot.hasDoubleClickRule = true;
        slot.doubleClickRule = *matched.doubleClickRule;
    }
    if (matched.longPressRule != nullptr) {
        slot.hasLongPressRule = true;
        slot.longPressRule = *matched.longPressRule;
        slot.phase = SlotPhase::HoldingForLongPress;
        slot.deadlineMs = ctx.nowMs + static_cast<uint64_t>(
            MouseRemapMatcher::clampLongPressMs(matched.longPressRule->longPressMs));

        MouseRemapDecision dec{};
        dec.consumeEvent = true;
        dec.action = MouseRemapActionKind::SuppressOnly;
        dec.triggerModifiers = normMods;
        dec.scheduleTimer = true;
        dec.nextTimerDeadlineMs = slot.deadlineMs;
        return dec;
    }

    // 仅有双击（可选叠加单击），无长按
    slot.phase = SlotPhase::FirstClickDown;
    MouseRemapDecision dec{};
    dec.consumeEvent = true;
    dec.action = MouseRemapActionKind::SuppressOnly;
    dec.triggerModifiers = normMods;
    return dec;
}

MouseRemapDecision MouseRemapStateMachine::handleButtonUp(
    MouseRemapButton btn,
    const MouseRemapContext& ctx) {
    const size_t idx = slotIndexForButton(btn);
    if (idx >= m_slots.size()) {
        return {};
    }
    auto& slot = m_slots[idx];

    switch (slot.phase) {
        case SlotPhase::Idle:
        case SlotPhase::WaitingSecondClick:
            return {};

        case SlotPhase::ConsumedClickDown:
        case SlotPhase::LongPressFired:
        case SlotPhase::SecondClickDown: {
            const uint8_t mods = slot.armedModifiers;
            slot.clear();
            MouseRemapDecision dec{};
            dec.consumeEvent = true;
            dec.action = MouseRemapActionKind::SuppressOnly;
            dec.triggerModifiers = mods;
            return dec;
        }

        case SlotPhase::HoldingForLongPress: {
            // 在长按阈值到达之前松手
            const uint8_t mods = slot.armedModifiers;
            const bool releasedOnOwnTarget =
                MouseRemapMatcher::shouldExemptTarget(ctx.targetIsOwnProcess, ctx.foregroundProcess);
            if (slot.hasDoubleClickRule) {
                if (releasedOnOwnTarget) {
                    slot.clear();
                    MouseRemapDecision dec{};
                    dec.consumeEvent = true;
                    dec.action = MouseRemapActionKind::SuppressOnly;
                    dec.triggerModifiers = mods;
                    return dec;
                }
                slot.phase = SlotPhase::WaitingSecondClick;
                slot.deadlineMs = ctx.nowMs + static_cast<uint64_t>(
                    MouseRemapMatcher::clampDoubleClickMs(slot.doubleClickRule.doubleClickMs));
                MouseRemapDecision dec{};
                dec.consumeEvent = true;
                dec.action = MouseRemapActionKind::SuppressOnly;
                dec.triggerModifiers = mods;
                dec.scheduleTimer = true;
                dec.nextTimerDeadlineMs = slot.deadlineMs;
                return dec;
            }
            if (slot.hasClickRule) {
                const MouseRemapRule clickRule = slot.clickRule;
                slot.clear();
                return makeDispatchDecision(clickRule, mods, /*consumeEvent=*/true);
            }
            // 在外部窗口按下并被长按规则拦截后滑至 Tools3000 自身窗口松手：
            // 仅吞掉配对 Up 避免自身窗口误收孤立抬起或被重放原生点击，绝不卡死槽位。
            if (releasedOnOwnTarget) {
                slot.clear();
                MouseRemapDecision dec{};
                dec.consumeEvent = true;
                dec.action = MouseRemapActionKind::SuppressOnly;
                dec.triggerModifiers = mods;
                return dec;
            }
            const bool suppressMid = slot.suppressMiddleFallback;
            slot.clear();
            return makeFallbackOrSuppressDecision(btn, suppressMid, mods, /*consumeEvent=*/true);
        }

        case SlotPhase::FirstClickDown: {
            const uint8_t mods = slot.armedModifiers;
            const bool releasedOnOwnTarget =
                MouseRemapMatcher::shouldExemptTarget(ctx.targetIsOwnProcess, ctx.foregroundProcess);
            if (slot.hasDoubleClickRule && !releasedOnOwnTarget) {
                slot.phase = SlotPhase::WaitingSecondClick;
                slot.deadlineMs = ctx.nowMs + static_cast<uint64_t>(
                    MouseRemapMatcher::clampDoubleClickMs(slot.doubleClickRule.doubleClickMs));
                MouseRemapDecision dec{};
                dec.consumeEvent = true;
                dec.action = MouseRemapActionKind::SuppressOnly;
                dec.triggerModifiers = mods;
                dec.scheduleTimer = true;
                dec.nextTimerDeadlineMs = slot.deadlineMs;
                return dec;
            }
            slot.clear();
            MouseRemapDecision dec{};
            dec.consumeEvent = true;
            dec.action = MouseRemapActionKind::SuppressOnly;
            dec.triggerModifiers = mods;
            return dec;
        }
    }
    return {};
}

MouseRemapDecision MouseRemapStateMachine::onMouseMessage(
    WPARAM wParam,
    DWORD mouseData,
    const MouseRemapContext& ctx) {
    if (!m_settings.enabled) {
        return {};
    }
    switch (wParam) {
        case WM_MBUTTONDOWN:
            return handleButtonDown(MouseRemapButton::Middle, ctx);
        case WM_MBUTTONUP:
            return handleButtonUp(MouseRemapButton::Middle, ctx);
        case WM_XBUTTONDOWN: {
            const WORD xBtn = HIWORD(mouseData);
            if (xBtn == XBUTTON1) return handleButtonDown(MouseRemapButton::X1, ctx);
            if (xBtn == XBUTTON2) return handleButtonDown(MouseRemapButton::X2, ctx);
            return {};
        }
        case WM_XBUTTONUP: {
            const WORD xBtn = HIWORD(mouseData);
            if (xBtn == XBUTTON1) return handleButtonUp(MouseRemapButton::X1, ctx);
            if (xBtn == XBUTTON2) return handleButtonUp(MouseRemapButton::X2, ctx);
            return {};
        }
        case WM_MOUSEHWHEEL: {
            const short delta = static_cast<short>(HIWORD(mouseData));
            if (delta < 0) return handleTilt(MouseRemapButton::TiltLeft, ctx);
            if (delta > 0) return handleTilt(MouseRemapButton::TiltRight, ctx);
            return {};
        }
        default:
            return {};
    }
}

std::vector<MouseRemapDecision> MouseRemapStateMachine::onTick(uint64_t nowMs) {
    std::vector<MouseRemapDecision> out;
    if (!m_settings.enabled) {
        return out;
    }
    for (auto& slot : m_slots) {
        if (slot.phase == SlotPhase::HoldingForLongPress &&
            slot.deadlineMs != 0 && nowMs >= slot.deadlineMs) {
            const MouseRemapRule rule = slot.longPressRule;
            const uint8_t mods = slot.armedModifiers;
            slot.phase = SlotPhase::LongPressFired;
            slot.deadlineMs = 0;
            out.push_back(makeDispatchDecision(rule, mods, /*consumeEvent=*/false));
        } else if (slot.phase == SlotPhase::WaitingSecondClick &&
                   slot.deadlineMs != 0 && nowMs >= slot.deadlineMs) {
            const MouseRemapButton btn = slot.button;
            const uint8_t mods = slot.armedModifiers;
            const bool suppressMid = slot.suppressMiddleFallback;
            if (slot.hasClickRule) {
                const MouseRemapRule clickRule = slot.clickRule;
                slot.clear();
                out.push_back(makeDispatchDecision(clickRule, mods, /*consumeEvent=*/false));
            } else {
                slot.clear();
                out.push_back(makeFallbackOrSuppressDecision(btn, suppressMid, mods, /*consumeEvent=*/false));
            }
        }
    }
    return out;
}

uint64_t MouseRemapStateMachine::nextDeadlineMs() const noexcept {
    uint64_t earliest = 0;
    for (const auto& slot : m_slots) {
        if ((slot.phase == SlotPhase::HoldingForLongPress ||
             slot.phase == SlotPhase::WaitingSecondClick) &&
            slot.deadlineMs != 0) {
            if (earliest == 0 || slot.deadlineMs < earliest) {
                earliest = slot.deadlineMs;
            }
        }
    }
    return earliest;
}

bool MouseRemapStateMachine::hasPendingState() const noexcept {
    for (const auto& slot : m_slots) {
        if (slot.phase != SlotPhase::Idle) {
            return true;
        }
    }
    return false;
}

// ─────────────────────────────────────────────────────────────────────────────
// MouseRemapper — 运行时宿主与被动 Raw Input / 异步派发引擎
// ─────────────────────────────────────────────────────────────────────────────

MouseRemapper& MouseRemapper::instance() {
    static MouseRemapper inst;
    return inst;
}

MouseRemapper::~MouseRemapper() {
    shutdown();
}

void MouseRemapper::loadFromConfigLocked() {
    const auto saved = tools3000::core::ConfigManager::instance().get<nlohmann::json>(
        kMouseRemapperConfigPath, MouseRemapMatcher::buildDefaultSettingsJson());
    m_settings = MouseRemapMatcher::settingsFromJson(saved);
}

void MouseRemapper::saveToConfigLocked() const {
    const nlohmann::json jsonVal = MouseRemapMatcher::settingsToJson(m_settings);
    (void)tools3000::core::ConfigManager::instance().set(kMouseRemapperConfigPath, jsonVal);
}

void MouseRemapper::initialize() {
    bool wantEnabled = false;
    bool hasDeviceFilters = false;
    {
        std::lock_guard lock(m_configMutex);
        if (m_initialized) return;
        loadFromConfigLocked();
        wantEnabled = m_settings.enabled;
        for (const auto& r : m_settings.rules) {
            if (r.enabled && !r.deviceFilter.empty()) {
                hasDeviceFilters = true;
                break;
            }
        }
        {
            std::lock_guard mLock(m_machineMutex);
            m_machine.setSettings(m_settings);
            m_slotTargetWindows.fill(nullptr);
        }
        m_initialized = true;
    }

    applyRuntimeAttachment(wantEnabled, hasDeviceFilters);
    if (wantEnabled) {
        LOG_INFO("[MouseRemapper] Initialized in enabled mode (rules={}, deviceFilters={})",
                 m_settings.rules.size(), hasDeviceFilters);
    } else {
        LOG_DEBUG("[MouseRemapper] Initialized in default-off zero-footprint mode");
    }
}

void MouseRemapper::shutdown() {
    m_enabled.store(false, std::memory_order_release);
    detachMouseHook();
    stopRawInputListener();
    stopWorker();
    {
        std::lock_guard mLock(m_machineMutex);
        m_machine.reset();
        m_slotTargetWindows.fill(nullptr);
    }
    {
        std::lock_guard fgLock(m_fgMutex);
        m_cachedHoverPid = 0;
        m_cachedHoverExeLower.clear();
    }
    {
        std::lock_guard lock(m_configMutex);
        m_initialized = false;
    }
}

void MouseRemapper::applyRuntimeAttachment(bool wantEnabled, bool hasDeviceFilteredRules) {
    if (!wantEnabled) {
        m_enabled.store(false, std::memory_order_release);
        detachMouseHook();
        stopRawInputListener();
        stopWorker();
        return;
    }
    startWorker();
    if (hasDeviceFilteredRules) {
        startRawInputListener();
    } else {
        stopRawInputListener();
    }
    m_enabled.store(true, std::memory_order_release);
    attachMouseHook();
}

void MouseRemapper::attachMouseHook() {
    if (m_hookAttached.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    tools3000::core::InputArbitrator::instance().setMouseSlot(
        tools3000::core::MouseSlotId::MouseRemap,
        [this](int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
            return handleRawMouseEvent(nCode, wParam, data);
        });
    LOG_INFO("[MouseRemapper] Attached mouse remap interceptor to unified MouseHook");
}

void MouseRemapper::detachMouseHook() {
    if (!m_hookAttached.exchange(false, std::memory_order_acq_rel)) {
        return;
    }
    tools3000::core::InputArbitrator::instance().clearMouseSlot(
        tools3000::core::MouseSlotId::MouseRemap);
    LOG_INFO("[MouseRemapper] Detached mouse remap interceptor from MouseHook");
}

bool MouseRemapper::setEnabled(bool enabled) {
    bool hasDeviceFilters = false;
    nlohmann::json snapshot;
    {
        std::lock_guard lock(m_configMutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        m_settings.enabled = enabled;
        for (const auto& r : m_settings.rules) {
            if (r.enabled && !r.deviceFilter.empty()) {
                hasDeviceFilters = true;
                break;
            }
        }
        saveToConfigLocked();
        {
            std::lock_guard mLock(m_machineMutex);
            m_machine.setSettings(m_settings);
            m_slotTargetWindows.fill(nullptr);
        }
        snapshot = MouseRemapMatcher::settingsToJson(m_settings);
    }
    m_resetGeneration.fetch_add(1, std::memory_order_acq_rel);
    applyRuntimeAttachment(enabled, hasDeviceFilters);
    tools3000::core::MessageBridge::instance().pushEvent("mouseRemapper:stateChanged", snapshot);
    return true;
}

void MouseRemapper::updateForegroundProcess(const std::string& processName) {
    const std::string norm = MouseRemapMatcher::normalizeProcessName(processName);
    std::lock_guard lock(m_fgMutex);
    m_cachedFgExeLower = norm;
}

void MouseRemapper::resetRuntimeState() {
    m_resetGeneration.fetch_add(1, std::memory_order_acq_rel);
    {
        std::lock_guard mLock(m_machineMutex);
        m_machine.reset();
        m_slotTargetWindows.fill(nullptr);
    }
    {
        std::lock_guard tLock(m_taskMutex);
        m_taskQueue.clear();
        m_timerWakePending = true;
    }
    m_taskCv.notify_all();
}

nlohmann::json MouseRemapper::resetRuntimeStateJson() {
    resetRuntimeState();
    return {{"success", true}};
}

nlohmann::json MouseRemapper::getSettingsJson() const {
    std::lock_guard lock(m_configMutex);
    nlohmann::json out = MouseRemapMatcher::settingsToJson(m_settings);
    nlohmann::json wfList = nlohmann::json::array();
    for (const auto& wf : tools3000::core::ActionPipelineEngine::instance().listAllWorkflows()) {
        wfList.push_back({
            {"id", wf.id},
            {"name", wf.name},
            {"enabled", wf.enabled},
            {"builtinPreset", wf.builtinPreset},
        });
    }
    out["availableWorkflows"] = std::move(wfList);
    return out;
}

nlohmann::json MouseRemapper::updateSettings(const nlohmann::json& params) {
    if (!params.is_object()) {
        return {{"success", false}, {"error", "invalid_params"}};
    }

    bool wantEnabled = false;
    bool hasDeviceFilters = false;
    nlohmann::json snapshot;
    {
        std::lock_guard lock(m_configMutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        nlohmann::json merged = MouseRemapMatcher::settingsToJson(m_settings);
        if (params.contains("enabled") && params["enabled"].is_boolean()) {
            merged["enabled"] = params["enabled"];
        }
        if (params.contains("suppressMiddleAutoScroll") && params["suppressMiddleAutoScroll"].is_boolean()) {
            merged["suppressMiddleAutoScroll"] = params["suppressMiddleAutoScroll"];
        }
        if (params.contains("suppressMiddleAutoScrollApps") && params["suppressMiddleAutoScrollApps"].is_array()) {
            merged["suppressMiddleAutoScrollApps"] = params["suppressMiddleAutoScrollApps"];
        }
        if (params.contains("rules") && params["rules"].is_array()) {
            merged["rules"] = params["rules"];
        }

        m_settings = MouseRemapMatcher::settingsFromJson(merged);
        wantEnabled = m_settings.enabled;
        for (const auto& r : m_settings.rules) {
            if (r.enabled && !r.deviceFilter.empty()) {
                hasDeviceFilters = true;
                break;
            }
        }
        saveToConfigLocked();
        {
            std::lock_guard mLock(m_machineMutex);
            m_machine.setSettings(m_settings);
            m_slotTargetWindows.fill(nullptr);
        }
        snapshot = MouseRemapMatcher::settingsToJson(m_settings);
    }

    m_resetGeneration.fetch_add(1, std::memory_order_acq_rel);
    applyRuntimeAttachment(wantEnabled, hasDeviceFilters);
    tools3000::core::MessageBridge::instance().pushEvent("mouseRemapper:stateChanged", snapshot);
    snapshot["success"] = true;
    return snapshot;
}

std::vector<MouseDeviceInfo> MouseRemapper::enumerateMouseDevices() const {
    std::vector<MouseDeviceInfo> devices;
    UINT numDevices = 0;
    if (GetRawInputDeviceList(nullptr, &numDevices, sizeof(RAWINPUTDEVICELIST)) != 0 || numDevices == 0) {
        return devices;
    }
    if (numDevices > 256) {
        numDevices = 256;
    }
    std::vector<RAWINPUTDEVICELIST> rawList(numDevices);
    const UINT count = GetRawInputDeviceList(rawList.data(), &numDevices, sizeof(RAWINPUTDEVICELIST));
    if (count == static_cast<UINT>(-1)) {
        return devices;
    }

    const HANDLE activeHandle = tools3000::core::MouseHook::instance().lastRawMouseDevice();
    for (UINT i = 0; i < count; ++i) {
        if (rawList[i].dwType != RIM_TYPEMOUSE) continue;
        const HANDLE hDev = rawList[i].hDevice;
        const std::string rawPath = queryRawDevicePathUtf8(hDev);
        if (rawPath.empty()) continue;

        MouseDeviceInfo info = MouseRemapMatcher::parseDeviceInfoFromPath(rawPath, hDev);
        info.isActive = (activeHandle != nullptr && activeHandle == hDev);

        // 同 deviceId 去重合并（保留激活标记）
        bool mergedExisting = false;
        for (auto& existing : devices) {
            if (existing.deviceId == info.deviceId) {
                if (info.isActive) {
                    existing.isActive = true;
                    existing.handle = info.handle;
                }
                mergedExisting = true;
                break;
            }
        }
        if (!mergedExisting) {
            devices.push_back(std::move(info));
        }
    }
    return devices;
}

nlohmann::json MouseRemapper::listMouseDevicesJson() const {
    const auto devices = enumerateMouseDevices();
    nlohmann::json arr = nlohmann::json::array();
    std::string activeId;
    for (const auto& d : devices) {
        if (d.isActive && activeId.empty()) {
            activeId = d.deviceId;
        }
        arr.push_back({
            {"deviceId", d.deviceId},
            {"vendorName", d.vendorName},
            {"displayName", d.displayName},
            {"rawPath", d.rawPath},
            {"isActive", d.isActive},
        });
    }
    return {
        {"success", true},
        {"activeDeviceId", activeId},
        {"devices", std::move(arr)},
    };
}

// ─────────────────────────────────────────────────────────────────────────────
// 后台动作派发 + 有界定时裁决工作线程（0 .detach()）
// ─────────────────────────────────────────────────────────────────────────────

void MouseRemapper::startWorker() {
    std::lock_guard wLock(m_workerLifecycleMutex);
    if (m_workerRunning.load(std::memory_order_acquire)) {
        return;
    }
    m_workerRunning.store(true, std::memory_order_release);
    m_workerThread = std::thread(&MouseRemapper::workerLoop, this);
}

void MouseRemapper::stopWorker() {
    std::thread toJoin;
    {
        std::lock_guard wLock(m_workerLifecycleMutex);
        m_resetGeneration.fetch_add(1, std::memory_order_acq_rel);
        if (!m_workerRunning.exchange(false, std::memory_order_acq_rel)) {
            return;
        }
        {
            std::lock_guard tLock(m_taskMutex);
            m_taskQueue.clear();
        }
        m_taskCv.notify_all();
        toJoin = std::move(m_workerThread);
    }
    if (toJoin.joinable() && toJoin.get_id() != std::this_thread::get_id()) {
        toJoin.join();
    }
}

void MouseRemapper::enqueueTask(AsyncActionTask task) {
    {
        std::lock_guard lock(m_taskMutex);
        if (m_taskQueue.size() >= kMaxMouseTaskQueueSize) {
            m_taskQueue.pop_front();
        }
        m_taskQueue.push_back(std::move(task));
    }
    m_taskCv.notify_one();
}

void MouseRemapper::workerLoop() {
    while (m_workerRunning.load(std::memory_order_acquire)) {
        // 先在锁内清零定时器唤醒标志，再执行 onTick 与查询下一次 deadline，彻底杜绝丢唤醒竞态
        {
            std::lock_guard tLock(m_taskMutex);
            m_timerWakePending = false;
        }

        // 1. 检查状态机定时器到期裁决（长按触发 / 双击超时回退或补发）
        uint64_t nextDeadline = 0;
        std::vector<MouseRemapDecision> timerDecisions;
        std::array<HWND, 3> slotTargetsSnapshot{};
        {
            std::lock_guard mLock(m_machineMutex);
            const uint64_t nowMs = steadyNowMs();
            timerDecisions = m_machine.onTick(nowMs);
            nextDeadline = m_machine.nextDeadlineMs();
            slotTargetsSnapshot = m_slotTargetWindows;
        }
        const uint64_t curGen = m_resetGeneration.load(std::memory_order_acquire);
        for (const auto& dec : timerDecisions) {
            if (dec.action == MouseRemapActionKind::DispatchRule ||
                dec.action == MouseRemapActionKind::ReplayNativeClick) {
                const MouseRemapButton btn =
                    (dec.action == MouseRemapActionKind::DispatchRule) ? dec.matchedRule.button : dec.replayButton;
                const size_t slotIdx = slotIndexForMouseButton(btn);
                HWND slotHwnd = (slotIdx < slotTargetsSnapshot.size()) ? slotTargetsSnapshot[slotIdx] : nullptr;
                if (slotHwnd && !IsWindow(slotHwnd)) {
                    slotHwnd = nullptr;
                }
                AsyncActionTask task{};
                task.kind = dec.action;
                task.replayButton = dec.replayButton;
                task.triggerModifiers = dec.triggerModifiers;
                task.generation = curGen;
                task.rule = dec.matchedRule;
                task.targetWindow = slotHwnd ? slotHwnd : GetForegroundWindow();
                executeActionTask(task);
            }
        }

        // 2. 消费挂起动作队列，或按最早定时器精准睡眠（无事件时 0% CPU）
        AsyncActionTask task{};
        bool hasTask = false;
        {
            std::unique_lock lock(m_taskMutex);
            if (m_taskQueue.empty() && !m_timerWakePending) {
                auto wakePred = [this]() {
                    return !m_workerRunning.load(std::memory_order_acquire) ||
                           !m_taskQueue.empty() ||
                           m_timerWakePending;
                };
                if (nextDeadline != 0) {
                    const uint64_t nowMs = steadyNowMs();
                    const uint64_t waitMs = (nextDeadline > nowMs) ? (nextDeadline - nowMs) : 1u;
                    (void)m_taskCv.wait_for(lock, std::chrono::milliseconds(waitMs), wakePred);
                } else {
                    m_taskCv.wait(lock, wakePred);
                }
            }
            if (!m_workerRunning.load(std::memory_order_acquire)) {
                break;
            }
            if (!m_taskQueue.empty()) {
                task = std::move(m_taskQueue.front());
                m_taskQueue.pop_front();
                hasTask = true;
            }
        }

        if (hasTask && task.generation == m_resetGeneration.load(std::memory_order_acquire)) {
            executeActionTask(task);
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 轻量被动 Raw Input (RIDEV_INPUTSINK) 隐藏消息窗（0 拦截、0 延迟）
// ─────────────────────────────────────────────────────────────────────────────

void MouseRemapper::startRawInputListener() {
    std::lock_guard rLock(m_rawInputLifecycleMutex);
    if (m_rawInputRunning.load(std::memory_order_acquire)) {
        return;
    }
    HANDLE readyEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!readyEvent) {
        LOG_WARN("[MouseRemapper] Failed to create Raw Input ready event, error={}", GetLastError());
        return;
    }
    m_rawInputRunning.store(true, std::memory_order_release);
    m_rawInputThread = std::thread(&MouseRemapper::rawInputThreadMain, this, readyEvent);
    (void)WaitForSingleObject(readyEvent, kRawInputReadyTimeoutMs);
    CloseHandle(readyEvent);
}

void MouseRemapper::stopRawInputListener() {
    std::thread toJoin;
    {
        std::lock_guard rLock(m_rawInputLifecycleMutex);
        if (!m_rawInputRunning.exchange(false, std::memory_order_acq_rel)) {
            return;
        }
        HWND hwnd = m_rawInputHwnd.exchange(nullptr, std::memory_order_acq_rel);
        if (hwnd && IsWindow(hwnd)) {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        toJoin = std::move(m_rawInputThread);
    }
    if (toJoin.joinable() && toJoin.get_id() != std::this_thread::get_id()) {
        toJoin.join();
    }
}

LRESULT CALLBACK MouseRemapper::rawInputWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_NCCREATE) {
        const auto* cs = reinterpret_cast<const CREATESTRUCTW*>(lParam);
        if (cs && cs->lpCreateParams) {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
        }
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    auto* self = reinterpret_cast<MouseRemapper*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_INPUT && self != nullptr) {
        alignas(RAWINPUT) uint8_t stackBuf[64]{};
        UINT size = sizeof(stackBuf);
        const UINT bytes = GetRawInputData(
            reinterpret_cast<HRAWINPUT>(lParam),
            RID_INPUT,
            stackBuf,
            &size,
            sizeof(RAWINPUTHEADER));
        if (bytes != static_cast<UINT>(-1) && bytes >= sizeof(RAWINPUTHEADER)) {
            const auto* raw = reinterpret_cast<const RAWINPUT*>(stackBuf);
            if (raw->header.dwType == RIM_TYPEMOUSE && raw->header.hDevice != nullptr) {
                self->onRawMouseDeviceActivity(raw->header.hDevice);
            }
        }
        return 0;
    }

    if (msg == WM_CLOSE) {
        RAWINPUTDEVICE rid{};
        rid.usUsagePage = 0x01;  // HID_USAGE_PAGE_GENERIC
        rid.usUsage = 0x02;      // HID_USAGE_GENERIC_MOUSE
        rid.dwFlags = RIDEV_REMOVE;
        rid.hwndTarget = nullptr;
        (void)RegisterRawInputDevices(&rid, 1, sizeof(rid));
        DestroyWindow(hwnd);
        return 0;
    }

    if (msg == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }

    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

void MouseRemapper::rawInputThreadMain(HANDLE readyEvent) {
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    if (!GetClassInfoExW(hInst, kRawInputWindowClassName, &wc)) {
        wc.lpfnWndProc = rawInputWndProc;
        wc.hInstance = hInst;
        wc.lpszClassName = kRawInputWindowClassName;
        (void)RegisterClassExW(&wc);
    }

    HWND hwnd = CreateWindowExW(
        0,
        kRawInputWindowClassName,
        L"",
        0,
        0, 0, 0, 0,
        HWND_MESSAGE,
        nullptr,
        hInst,
        this);
    if (!hwnd) {
        LOG_WARN("[MouseRemapper] Failed to create HWND_MESSAGE Raw Input sink, error={}", GetLastError());
        m_rawInputRunning.store(false, std::memory_order_release);
        SetEvent(readyEvent);
        return;
    }

    RAWINPUTDEVICE rid{};
    rid.usUsagePage = 0x01;  // HID_USAGE_PAGE_GENERIC
    rid.usUsage = 0x02;      // HID_USAGE_GENERIC_MOUSE
    rid.dwFlags = RIDEV_INPUTSINK;
    rid.hwndTarget = hwnd;
    if (!RegisterRawInputDevices(&rid, 1, sizeof(rid))) {
        LOG_WARN("[MouseRemapper] RegisterRawInputDevices(RIDEV_INPUTSINK) failed, error={}", GetLastError());
        DestroyWindow(hwnd);
        m_rawInputRunning.store(false, std::memory_order_release);
        SetEvent(readyEvent);
        return;
    }

    m_rawInputHwnd.store(hwnd, std::memory_order_release);
    SetEvent(readyEvent);

    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    m_rawInputHwnd.store(nullptr, std::memory_order_release);
}

void MouseRemapper::onRawMouseDeviceActivity(HANDLE hDevice) noexcept {
    tools3000::core::MouseHook::instance().setLastRawMouseDevice(hDevice);
    if (hDevice == m_lastResolvedRawHandle) {
        return;
    }
    m_lastResolvedRawHandle = hDevice;
    try {
        MouseDeviceInfo resolved{};
        bool foundInCache = false;
        {
            std::lock_guard lock(m_deviceMutex);
            const auto it = m_deviceCache.find(hDevice);
            if (it != m_deviceCache.end()) {
                resolved = it->second;
                foundInCache = true;
            }
        }
        if (!foundInCache) {
            const std::string rawPath = queryRawDevicePathUtf8(hDevice);
            if (!rawPath.empty()) {
                resolved = MouseRemapMatcher::parseDeviceInfoFromPath(rawPath, hDevice);
            }
        }
        {
            std::lock_guard lock(m_deviceMutex);
            if (!foundInCache && !resolved.deviceId.empty()) {
                m_deviceCache[hDevice] = resolved;
            }
            m_activeDeviceId = resolved.deviceId;
            m_activeDeviceName = resolved.displayName;
        }
    } catch (...) {
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// WH_MOUSE_LL 热路径入口（0 阻塞、0 SendInput、0 锁内外部回调）
// ─────────────────────────────────────────────────────────────────────────────

uint8_t MouseRemapper::queryLiveMouseModifiers() noexcept {
    uint8_t mods = 0;
    if ((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) mods |= MOUSE_MOD_CTRL;
    if ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) mods |= MOUSE_MOD_ALT;
    if ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) mods |= MOUSE_MOD_SHIFT;
    return mods;
}

std::string MouseRemapper::lookupProcessNameForPidCached(DWORD pid) noexcept {
    if (pid == 0) {
        return {};
    }
    try {
        {
            std::unique_lock fgLock(m_fgMutex, std::try_to_lock);
            if (fgLock.owns_lock() && m_cachedHoverPid == pid && !m_cachedHoverExeLower.empty()) {
                return m_cachedHoverExeLower;
            }
        }
        std::string resolved = queryFastProcessNameByPid(pid);
        if (!resolved.empty()) {
            std::unique_lock fgLock(m_fgMutex, std::try_to_lock);
            if (fgLock.owns_lock()) {
                m_cachedHoverPid = pid;
                m_cachedHoverExeLower = resolved;
            }
        }
        return resolved;
    } catch (...) {
        return {};
    }
}

MouseTargetWindowInfo MouseRemapper::resolveTargetWindowAtPoint(POINT pt) noexcept {
    try {
        HWND ptHwnd = WindowFromPoint(pt);
        HWND cursorRoot = ptHwnd ? GetAncestor(ptHwnd, GA_ROOT) : nullptr;
        if (!cursorRoot) {
            cursorRoot = ptHwnd;
        }
        DWORD cursorPid = 0;
        if (cursorRoot) {
            GetWindowThreadProcessId(cursorRoot, &cursorPid);
        }

        HWND fgHwnd = GetForegroundWindow();
        DWORD fgPid = 0;
        if (fgHwnd) {
            GetWindowThreadProcessId(fgHwnd, &fgPid);
        }

        std::string cachedFg;
        {
            std::unique_lock fgLock(m_fgMutex, std::try_to_lock);
            if (fgLock.owns_lock()) {
                cachedFg = m_cachedFgExeLower;
            }
        }

        return MouseRemapMatcher::resolveTargetWindowPolicy(
            cursorRoot,
            cursorPid,
            fgHwnd,
            fgPid,
            GetCurrentProcessId(),
            cachedFg,
            [this](DWORD pid) -> std::string {
                return lookupProcessNameForPidCached(pid);
            });
    } catch (...) {
        return {};
    }
}

bool MouseRemapper::handleRawMouseEvent(
    int /*nCode*/,
    WPARAM wParam,
    const MSLLHOOKSTRUCT& data) noexcept {
    if (!isEnabled()) {
        return false;
    }
    if (wParam != WM_MBUTTONDOWN && wParam != WM_MBUTTONUP &&
        wParam != WM_XBUTTONDOWN && wParam != WM_XBUTTONUP &&
        wParam != WM_MOUSEHWHEEL) {
        return false;
    }
    if (tools3000::core::MouseHook::isInternalSyntheticMouseExtraInfo(data.dwExtraInfo)) {
        return false;
    }

    try {
        const MouseTargetWindowInfo targetInfo = resolveTargetWindowAtPoint(data.pt);

        MouseRemapContext ctx{};
        ctx.modifiers = queryLiveMouseModifiers();
        ctx.nowMs = steadyNowMs();
        ctx.foregroundProcess = targetInfo.processName;
        ctx.targetIsOwnProcess = targetInfo.isOwnProcess;
        {
            std::unique_lock devLock(m_deviceMutex, std::try_to_lock);
            if (devLock.owns_lock()) {
                ctx.activeDeviceId = m_activeDeviceId;
                ctx.activeDeviceName = m_activeDeviceName;
            }
        }

        MouseRemapDecision dec{};
        {
            std::unique_lock mLock(m_machineMutex, std::try_to_lock);
            if (!mLock.owns_lock()) {
                return false;
            }
            dec = m_machine.onMouseMessage(wParam, data.mouseData, ctx);
            if ((wParam == WM_MBUTTONDOWN || wParam == WM_XBUTTONDOWN) && dec.consumeEvent) {
                const size_t slotIdx = slotIndexForMouseButton(buttonFromHookMessage(wParam, data.mouseData));
                if (slotIdx < m_slotTargetWindows.size()) {
                    m_slotTargetWindows[slotIdx] = targetInfo.rootHwnd;
                }
            }
        }

        if (dec.action == MouseRemapActionKind::DispatchRule ||
            dec.action == MouseRemapActionKind::ReplayNativeClick) {
            AsyncActionTask task{};
            task.kind = dec.action;
            task.replayButton = dec.replayButton;
            task.triggerModifiers = dec.triggerModifiers;
            task.generation = m_resetGeneration.load(std::memory_order_acquire);
            task.rule = std::move(dec.matchedRule);
            task.targetWindow = targetInfo.rootHwnd ? targetInfo.rootHwnd : GetForegroundWindow();
            enqueueTask(std::move(task));
        } else if (dec.scheduleTimer) {
            {
                std::lock_guard tLock(m_taskMutex);
                m_timerWakePending = true;
            }
            m_taskCv.notify_one();
        }
        return dec.consumeEvent;
    } catch (...) {
        return false;
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 异步动作执行器（工作线程运行，0 裸 ShellExecute，全量防自回环标记）
// ─────────────────────────────────────────────────────────────────────────────

void MouseRemapper::replayNativeMouseClick(MouseRemapButton btn) noexcept {
    INPUT inputs[2]{};
    inputs[0].type = INPUT_MOUSE;
    inputs[1].type = INPUT_MOUSE;
    inputs[0].mi.dwExtraInfo = tools3000::core::MouseHook::kInternalMouseExtraInfoTag;
    inputs[1].mi.dwExtraInfo = tools3000::core::MouseHook::kInternalMouseExtraInfoTag;

    switch (btn) {
        case MouseRemapButton::Middle:
            inputs[0].mi.dwFlags = MOUSEEVENTF_MIDDLEDOWN;
            inputs[1].mi.dwFlags = MOUSEEVENTF_MIDDLEUP;
            break;
        case MouseRemapButton::X1:
            inputs[0].mi.dwFlags = MOUSEEVENTF_XDOWN;
            inputs[0].mi.mouseData = XBUTTON1;
            inputs[1].mi.dwFlags = MOUSEEVENTF_XUP;
            inputs[1].mi.mouseData = XBUTTON1;
            break;
        case MouseRemapButton::X2:
            inputs[0].mi.dwFlags = MOUSEEVENTF_XDOWN;
            inputs[0].mi.mouseData = XBUTTON2;
            inputs[1].mi.dwFlags = MOUSEEVENTF_XUP;
            inputs[1].mi.mouseData = XBUTTON2;
            break;
        default:
            return;
    }
    SendInput(2, inputs, sizeof(INPUT));
}

void MouseRemapper::sendKeyOrCombo(
    uint8_t targetMods,
    uint32_t targetVk,
    uint8_t triggerMods) noexcept {
    if (targetVk == 0 || KeyboardRemapper::isOsProtectedCombo(targetMods, targetVk)) {
        return;
    }
    if ((triggerMods & MOUSE_MOD_ALT) != 0) {
        tools3000::core::KeyboardHook::suppressAltMenuActivation();
    }

    // 若用户按住触发修饰键（如 Alt+中键），但目标组合不需要该修饰键，则临时软释放再恢复
    std::vector<uint32_t> releaseVks;
    if ((triggerMods & MOUSE_MOD_CTRL) != 0 && (targetMods & REMAP_MOD_CTRL) == 0) {
        if ((GetAsyncKeyState(VK_LCONTROL) & 0x8000) != 0) releaseVks.push_back(VK_LCONTROL);
        if ((GetAsyncKeyState(VK_RCONTROL) & 0x8000) != 0) releaseVks.push_back(VK_RCONTROL);
    }
    if ((triggerMods & MOUSE_MOD_ALT) != 0 && (targetMods & REMAP_MOD_ALT) == 0) {
        if ((GetAsyncKeyState(VK_LMENU) & 0x8000) != 0) releaseVks.push_back(VK_LMENU);
        if ((GetAsyncKeyState(VK_RMENU) & 0x8000) != 0) releaseVks.push_back(VK_RMENU);
    }
    if ((triggerMods & MOUSE_MOD_SHIFT) != 0 && (targetMods & REMAP_MOD_SHIFT) == 0) {
        if ((GetAsyncKeyState(VK_LSHIFT) & 0x8000) != 0) releaseVks.push_back(VK_LSHIFT);
        if ((GetAsyncKeyState(VK_RSHIFT) & 0x8000) != 0) releaseVks.push_back(VK_RSHIFT);
    }

    std::vector<uint32_t> pressVks;
    if ((targetMods & REMAP_MOD_CTRL) != 0 && (triggerMods & MOUSE_MOD_CTRL) == 0) {
        pressVks.push_back(VK_LCONTROL);
    }
    if ((targetMods & REMAP_MOD_ALT) != 0 && (triggerMods & MOUSE_MOD_ALT) == 0) {
        pressVks.push_back(VK_LMENU);
    }
    if ((targetMods & REMAP_MOD_SHIFT) != 0 && (triggerMods & MOUSE_MOD_SHIFT) == 0) {
        pressVks.push_back(VK_LSHIFT);
    }
    if ((targetMods & REMAP_MOD_WIN) != 0) {
        pressVks.push_back(VK_LWIN);
    }

    std::vector<INPUT> seq;
    seq.reserve(releaseVks.size() * 2 + pressVks.size() * 2 + 5);
    for (uint32_t vk : releaseVks) seq.push_back(makeInternalControlKeyInput(vk, true));
    for (uint32_t vk : pressVks) seq.push_back(makeRemappedOutputKeyInput(vk, false));
    seq.push_back(makeRemappedOutputKeyInput(targetVk, false));
    seq.push_back(makeRemappedOutputKeyInput(targetVk, true));
    // 批量 SendInput 中若含 Win/Alt 修饰键抬起，在抬起前原子插入无害掩码脉冲（带 T3KR），
    // 确保目标组合被 Tools3000 钩子消费时松开 Win/Alt 绝不误弹开始菜单或菜单栏。
    for (uint32_t vk : pressVks) {
        if (vk == VK_LWIN || vk == VK_RWIN) {
            INPUT winMask{};
            winMask.type = INPUT_KEYBOARD;
            winMask.ki.wVk = 0xE8;
            winMask.ki.dwFlags = KEYEVENTF_KEYUP;
            winMask.ki.dwExtraInfo = kRemapperInjectedTag;
            seq.push_back(winMask);
        } else if (vk == VK_LMENU || vk == VK_RMENU) {
            constexpr WORD kVkNoName = 0xFC;
            INPUT altDown{};
            altDown.type = INPUT_KEYBOARD;
            altDown.ki.wVk = kVkNoName;
            altDown.ki.dwFlags = 0;
            altDown.ki.dwExtraInfo = kRemapperInjectedTag;
            INPUT altUp = altDown;
            altUp.ki.dwFlags = KEYEVENTF_KEYUP;
            seq.push_back(altDown);
            seq.push_back(altUp);
        }
    }
    for (auto it = pressVks.rbegin(); it != pressVks.rend(); ++it) {
        seq.push_back(makeRemappedOutputKeyInput(*it, true));
    }
    for (uint32_t vk : releaseVks) {
        if ((GetAsyncKeyState(static_cast<int>(vk)) & 0x8000) != 0) {
            seq.push_back(makeInternalControlKeyInput(vk, false));
        }
    }
    if (!seq.empty()) {
        SendInput(static_cast<UINT>(seq.size()), seq.data(), sizeof(INPUT));
    }
}

void MouseRemapper::executeActionTask(const AsyncActionTask& task) noexcept {
    try {
        if (task.kind == MouseRemapActionKind::ReplayNativeClick) {
            replayNativeMouseClick(task.replayButton);
            return;
        }
        if (task.kind != MouseRemapActionKind::DispatchRule) {
            return;
        }

        const auto& rule = task.rule;
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_cl");

        switch (rule.targetType) {
            case MouseTargetType::Combo: {
                uint8_t mods = 0;
                uint32_t vk = 0;
                if (KeyboardRemapper::parseComboString(rule.targetValue, mods, vk)) {
                    sendKeyOrCombo(mods, vk, task.triggerModifiers);
                }
                break;
            }
            case MouseTargetType::Key: {
                const uint32_t vk = KeyboardRemapper::parseKeyNameToVk(rule.targetValue);
                if (vk != 0) {
                    sendKeyOrCombo(0, vk, task.triggerModifiers);
                }
                break;
            }
            case MouseTargetType::Builtin: {
                if ((task.triggerModifiers & MOUSE_MOD_ALT) != 0) {
                    tools3000::core::KeyboardHook::suppressAltMenuActivation();
                }
                const auto cmdOpt = MouseRemapMatcher::parseBuiltinCommandName(rule.targetValue);
                if (!cmdOpt) {
                    LOG_WARN("[MouseRemapper] Unknown builtin command value: {}", rule.targetValue);
                    return;
                }
                tools3000::core::CommandExecutionContext ctx{};
                ctx.targetWindow = task.targetWindow;
                ctx.preferForegroundWindow = true;
                const auto cmd = *cmdOpt;
                auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
                if (cmd == tools3000::core::BuiltinCommand::OpenSuperPanel && dispatcher.isInitialized()) {
                    dispatcher.post([cmd, ctx]() {
                        tools3000::core::BuiltinCommandBus::instance().execute(cmd, ctx);
                    });
                } else {
                    tools3000::core::BuiltinCommandBus::instance().execute(cmd, ctx);
                }
                break;
            }
            case MouseTargetType::Workflow: {
                if ((task.triggerModifiers & MOUSE_MOD_ALT) != 0) {
                    tools3000::core::KeyboardHook::suppressAltMenuActivation();
                }
                const std::string wfId = trimAsciiLocal(rule.targetValue);
                if (wfId.empty()) return;
                tools3000::core::CommandExecutionContext ctx{};
                ctx.targetWindow = task.targetWindow;
                ctx.param = wfId;
                ctx.preferForegroundWindow = true;
                tools3000::core::BuiltinCommandBus::instance().execute(
                    tools3000::core::BuiltinCommand::ExecuteWorkflow, ctx);
                break;
            }
            case MouseTargetType::Program: {
                if ((task.triggerModifiers & MOUSE_MOD_ALT) != 0) {
                    tools3000::core::KeyboardHook::suppressAltMenuActivation();
                }
                const std::string trimmed = trimAsciiLocal(rule.targetValue);
                if (trimmed.empty()) return;
                if (trimmed.front() == '{') {
                    try {
                        const auto progJson = nlohmann::json::parse(trimmed);
                        const auto spec = KeyboardRemapper::parseProgramSpecJson(progJson);
                        if (!spec.path.empty()) {
                            (void)KeyboardRemapper::launchProgramSpec(spec);
                        }
                    } catch (const std::exception& e) {
                        LOG_WARN("[MouseRemapper] Failed to parse program spec JSON: {}", e.what());
                    }
                } else {
                    (void)tools3000::core::WinUtils::openProgram(
                        tools3000::core::WinUtils::utf8ToWstring(trimmed));
                }
                break;
            }
            case MouseTargetType::Text: {
                if ((task.triggerModifiers & MOUSE_MOD_ALT) != 0) {
                    tools3000::core::KeyboardHook::suppressAltMenuActivation();
                }
                if (rule.targetValue.empty()) return;
                const std::string expanded = KeyboardRemapper::expandTextTemplateVariables(rule.targetValue);
                (void)tools3000::core::WinUtils::typeUnicodeText(expanded);
                break;
            }
            case MouseTargetType::Disabled:
            default:
                break;
        }
    } catch (const std::exception& e) {
        LOG_ERROR("[MouseRemapper] Action execution exception: {}", e.what());
    } catch (...) {
        LOG_ERROR("[MouseRemapper] Action execution unknown exception");
    }
}

void MouseRemapper::initializeAndRegisterIpc() {
    initialize();
    auto& mb = tools3000::core::MessageBridge::instance();
    mb.registerHostHandler("mouseRemapper.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        return MouseRemapper::instance().getSettingsJson();
    });
    mb.registerHostHandler("mouseRemapper.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        return MouseRemapper::instance().updateSettings(params);
    });
    mb.registerHostHandler("mouseRemapper.listDevices", [](const nlohmann::json&) -> nlohmann::json {
        return MouseRemapper::instance().listMouseDevicesJson();
    });
    mb.registerHostHandler("mouseRemapper.resetState", [](const nlohmann::json&) -> nlohmann::json {
        return MouseRemapper::instance().resetRuntimeStateJson();
    });
}

}  // namespace tools3000::keyboard_remapper
