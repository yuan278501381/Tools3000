// ─────────────────────────────────────────────────────────────────────────────
// HotkeyManager.cpp — 全局快捷键管理器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/ContextualShortcutPolicy.h"
#include "core/hotkey/HotkeyPolicy.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"

#include <sstream>
#include <algorithm>
#include <cctype>
#include <chrono>
#include <future>
#include <memory>
#include <unordered_map>
#include <unordered_set>

namespace tools3000::core {

namespace {

constexpr auto HotkeyDispatchTimeout = std::chrono::seconds(10);

/// 判断是否为系统级硬禁止快捷键，并返回双语可读说明
std::string describeHardBlockedHotkey(const HotkeyDef& def) {
    const UINT mods = static_cast<UINT>(def.modifiers) & ~(static_cast<UINT>(MOD_NOREPEAT));
    if (mods == MOD_WIN && def.virtualKey == 'L') {
        return UiI18n::trUtf8("Win+L 为系统锁屏保留键，不可覆盖",
                              "Win+L is reserved for Windows Lock Screen and cannot be overridden");
    }
    if ((mods & MOD_CONTROL) && (mods & MOD_ALT) && !(mods & MOD_WIN) && def.virtualKey == VK_DELETE) {
        return UiI18n::trUtf8("Ctrl+Alt+Delete 为 Windows 安全保留键，不可覆盖",
                              "Ctrl+Alt+Delete is a Windows security shortcut and cannot be overridden");
    }
    if (mods == MOD_ALT && def.virtualKey == VK_TAB) {
        return UiI18n::trUtf8("Alt+Tab 为系统窗口切换保留键，不可覆盖",
                              "Alt+Tab is reserved for window switching and cannot be overridden");
    }
    if (mods == (MOD_CONTROL | MOD_SHIFT) && def.virtualKey == VK_ESCAPE) {
        return UiI18n::trUtf8("Ctrl+Shift+Esc 为系统任务管理器保留键，不可覆盖",
                              "Ctrl+Shift+Esc is reserved for Task Manager and cannot be overridden");
    }
    if (mods == MOD_ALT && def.virtualKey == VK_F4) {
        return UiI18n::trUtf8("Alt+F4 为系统关闭窗口保留键，不可覆盖",
                              "Alt+F4 is reserved for closing windows and cannot be overridden");
    }
    return UiI18n::trUtf8("该组合键为系统保留快捷键，不可覆盖",
                          "This shortcut is reserved by Windows and cannot be overridden");
}

bool isForeignHotkeyThread(DWORD ownerThreadId) noexcept {
    return ownerThreadId != 0 && ownerThreadId != GetCurrentThreadId();
}

/// 判定是否为需要强制由 WH_KEYBOARD_LL 原子接管的系统保留空格组合键：
/// - Alt+Space：Windows 窗口系统菜单保留键；
/// - Ctrl+Space（含 Ctrl+Shift+Space）：Windows IME/TSF 输入法切换保留键。
/// 均不走易被系统/输入法占用的 RegisterHotKey，由底层钩子原子吞噬 Down/Auto-Repeat/配对 Up。
bool isSystemReservedSpaceHotkey(const HotkeyDef& def) noexcept {
    if (def.isDoubleTap() || def.virtualKey != VK_SPACE) {
        return false;
    }
    const UINT mods = static_cast<UINT>(def.modifiers);
    const bool isAltSpace = (def.modifiers == ModKey::Alt);
    const bool isCtrlSpace = ((mods & MOD_CONTROL) != 0) && ((mods & (MOD_ALT | MOD_WIN)) == 0);
    return isAltSpace || isCtrlSpace;
}

template <typename Result, typename Operation>
Result dispatchToHotkeyThread(DWORD ownerThreadId,
                              const char* operationName,
                              Result failureResult,
                              Operation&& operation) {
    struct DispatchState {
        std::promise<Result> promise;
        std::atomic<bool> cancelled{false};
    };

    auto state = std::make_shared<DispatchState>();
    auto future = state->promise.get_future();
    const bool posted = MainThreadDispatcher::instance().post(
        [state, ownerThreadId, operationName,
         operation = std::forward<Operation>(operation), failureResult]() mutable {
            if (state->cancelled.load(std::memory_order_acquire)) return;
            if (GetCurrentThreadId() != ownerThreadId) {
                LOG_ERROR("快捷键操作派发到了错误线程: operation={}, expected={}, actual={}",
                          operationName, ownerThreadId, GetCurrentThreadId());
                state->promise.set_value(std::move(failureResult));
                return;
            }
            try {
                state->promise.set_value(operation());
            } catch (const std::exception& e) {
                LOG_ERROR("快捷键主线程操作异常: operation={}, error={}", operationName, e.what());
                state->promise.set_value(std::move(failureResult));
            } catch (...) {
                LOG_ERROR("快捷键主线程操作未知异常: operation={}", operationName);
                state->promise.set_value(std::move(failureResult));
            }
        });
    if (!posted) {
        LOG_ERROR("快捷键操作无法派发到窗口线程: operation={}", operationName);
        return failureResult;
    }
    if (future.wait_for(HotkeyDispatchTimeout) != std::future_status::ready) {
        state->cancelled.store(true, std::memory_order_release);
        LOG_ERROR("快捷键操作等待窗口线程超时: operation={}", operationName);
        return failureResult;
    }
    return future.get();
}

template <typename Operation>
void dispatchToHotkeyThread(DWORD ownerThreadId,
                            const char* operationName,
                            Operation&& operation) {
    (void)dispatchToHotkeyThread<bool>(
        ownerThreadId, operationName, false,
        [operation = std::forward<Operation>(operation)]() mutable {
            operation();
            return true;
        });
}

}  // namespace

// ── HotkeyDef 安全矩阵与序列化 ──────────────────────────────────────────────

bool HotkeyDef::isDoubleTap() const noexcept {
    return doubleTap && virtualKey == 0 &&
           (modifiers == ModKey::Ctrl || modifiers == ModKey::Alt || modifiers == ModKey::Shift);
}

bool HotkeyDef::isEmpty() const noexcept {
    return virtualKey == 0 && !isDoubleTap();
}

uint8_t HotkeyDef::normalizedModSideMask() const noexcept {
    return normalizeModSideMask(static_cast<UINT>(modifiers), modSideMask);
}

bool HotkeyDef::hasSideConstraint() const noexcept {
    return normalizedModSideMask() != 0;
}

bool HotkeyDef::matchesPhysicalModBits(uint8_t effectivePhysBits) const noexcept {
    if (isEmpty()) {
        return false;
    }
    return matchesPhysicalModSideBits(static_cast<UINT>(modifiers), modSideMask, effectivePhysBits);
}

bool HotkeyDef::operator==(const HotkeyDef& other) const noexcept {
    return modifiers == other.modifiers &&
           virtualKey == other.virtualKey &&
           doubleTap == other.doubleTap &&
           normalizedModSideMask() == other.normalizedModSideMask();
}

bool HotkeyDef::isSafe() const {
    if (doubleTap) {
        return isDoubleTap();
    }
    if (virtualKey == 0) return true;

    const auto mods = static_cast<UINT>(modifiers);
    const bool hasCtrl = (mods & MOD_CONTROL) != 0;
    const bool hasAlt  = (mods & MOD_ALT) != 0;
    const bool hasWin  = (mods & MOD_WIN) != 0;
    const bool hasCommandMod = hasCtrl || hasAlt || hasWin;

    // 凡带有 Ctrl、Alt 或 Win 的组合快捷键均绝对安全
    if (hasCommandMod) {
        return true;
    }

    // 无主要修饰键时：放行单键功能键 (F1~F24)
    if (virtualKey >= VK_F1 && virtualKey <= VK_F24) return true;

    // 放行独立控制键与小键盘独立算符
    if (virtualKey == VK_SNAPSHOT || virtualKey == VK_PAUSE || virtualKey == VK_SCROLL) return true;
    if (virtualKey == VK_MULTIPLY || virtualKey == VK_ADD || virtualKey == VK_SUBTRACT ||
        virtualKey == VK_DIVIDE || virtualKey == VK_DECIMAL) return true;

    // 放行媒体播放与音量按键
    if (virtualKey == VK_VOLUME_MUTE || virtualKey == VK_VOLUME_DOWN ||
        virtualKey == VK_VOLUME_UP || virtualKey == VK_MEDIA_NEXT_TRACK ||
        virtualKey == VK_MEDIA_PREV_TRACK || virtualKey == VK_MEDIA_STOP ||
        virtualKey == VK_MEDIA_PLAY_PAUSE) return true;

    // 严苛红线：严格禁止单字母 (A~Z)、单数字 (0~9)、单标点符号或单编辑键无修饰键注册为全局热键
    return false;
}

HotkeySafetyLevel HotkeyDef::safetyLevel() const noexcept {
    return classifyHotkeySafety(static_cast<UINT>(modifiers), virtualKey, isDoubleTap());
}

HotkeySafetyLevel HotkeyManager::classifySafety(const HotkeyDef& def) noexcept {
    return def.safetyLevel();
}

std::string HotkeyDef::toString() const {
    const uint8_t sideMask = normalizedModSideMask();
    auto formatGroupLabel = [sideMask](uint8_t lBit, uint8_t rBit, const char* anyLabel, const char* leftLabel, const char* rightLabel) -> const char* {
        if ((sideMask & lBit) != 0) return leftLabel;
        if ((sideMask & rBit) != 0) return rightLabel;
        return anyLabel;
    };
    if (isDoubleTap()) {
        if (modifiers == ModKey::Ctrl) {
            return std::string("Double+") + formatGroupLabel(kModSideBitLCtrl, kModSideBitRCtrl, "Ctrl", "LCtrl", "RCtrl");
        }
        if (modifiers == ModKey::Alt) {
            return std::string("Double+") + formatGroupLabel(kModSideBitLAlt, kModSideBitRAlt, "Alt", "LAlt", "RAlt");
        }
        if (modifiers == ModKey::Shift) {
            return std::string("Double+") + formatGroupLabel(kModSideBitLShift, kModSideBitRShift, "Shift", "LShift", "RShift");
        }
        return {};
    }
    if (virtualKey == 0) return {};
    std::string result;
    auto mods = static_cast<UINT>(modifiers);
    if (mods & MOD_CONTROL) {
        result += formatGroupLabel(kModSideBitLCtrl, kModSideBitRCtrl, "Ctrl", "LCtrl", "RCtrl");
        result += '+';
    }
    if (mods & MOD_ALT) {
        result += formatGroupLabel(kModSideBitLAlt, kModSideBitRAlt, "Alt", "LAlt", "RAlt");
        result += '+';
    }
    if (mods & MOD_SHIFT) {
        result += formatGroupLabel(kModSideBitLShift, kModSideBitRShift, "Shift", "LShift", "RShift");
        result += '+';
    }
    if (mods & MOD_WIN) {
        result += formatGroupLabel(kModSideBitLWin, kModSideBitRWin, "Win", "LWin", "RWin");
        result += '+';
    }

    if (virtualKey >= VK_F1 && virtualKey <= VK_F24) {
        result += "F" + std::to_string(virtualKey - VK_F1 + 1);
    } else if ((virtualKey >= 'A' && virtualKey <= 'Z') ||
               (virtualKey >= '0' && virtualKey <= '9')) {
        result += static_cast<char>(virtualKey);
    } else if (virtualKey >= VK_NUMPAD0 && virtualKey <= VK_NUMPAD9) {
        result += "Num" + std::to_string(virtualKey - VK_NUMPAD0);
    } else {
        switch (virtualKey) {
            case VK_OEM_3:      result += "`"; break;
            case VK_OEM_MINUS:  result += "-"; break;
            case VK_OEM_PLUS:   result += "="; break;
            case VK_OEM_4:      result += "["; break;
            case VK_OEM_6:      result += "]"; break;
            case VK_OEM_5:      result += "\\"; break;
            case VK_OEM_1:      result += ";"; break;
            case VK_OEM_7:      result += "'"; break;
            case VK_OEM_COMMA:  result += ","; break;
            case VK_OEM_PERIOD: result += "."; break;
            case VK_OEM_2:      result += "/"; break;

            case VK_MULTIPLY:   result += "Num*"; break;
            case VK_ADD:        result += "Num+"; break;
            case VK_SUBTRACT:   result += "Num-"; break;
            case VK_DECIMAL:    result += "Num."; break;
            case VK_DIVIDE:     result += "Num/"; break;

            case VK_SPACE:      result += "Space"; break;
            case VK_RETURN:     result += "Enter"; break;
            case VK_ESCAPE:     result += "Escape"; break;
            case VK_TAB:        result += "Tab"; break;
            case VK_DELETE:     result += "Delete"; break;
            case VK_INSERT:     result += "Insert"; break;
            case VK_HOME:       result += "Home"; break;
            case VK_END:        result += "End"; break;
            case VK_PRIOR:      result += "PageUp"; break;
            case VK_NEXT:       result += "PageDown"; break;
            case VK_UP:         result += "Up"; break;
            case VK_DOWN:       result += "Down"; break;
            case VK_LEFT:       result += "Left"; break;
            case VK_RIGHT:      result += "Right"; break;
            case VK_SNAPSHOT:   result += "PrintScreen"; break;
            case VK_BACK:       result += "Backspace"; break;
            case VK_CAPITAL:    result += "CapsLock"; break;
            case VK_SCROLL:     result += "ScrollLock"; break;
            case VK_NUMLOCK:    result += "NumLock"; break;
            case VK_PAUSE:      result += "Pause"; break;
            case VK_APPS:       result += "Apps"; break;

            case VK_VOLUME_MUTE:       result += "VolumeMute"; break;
            case VK_VOLUME_DOWN:       result += "VolumeDown"; break;
            case VK_VOLUME_UP:         result += "VolumeUp"; break;
            case VK_MEDIA_NEXT_TRACK:  result += "MediaNext"; break;
            case VK_MEDIA_PREV_TRACK:  result += "MediaPrev"; break;
            case VK_MEDIA_STOP:        result += "MediaStop"; break;
            case VK_MEDIA_PLAY_PAUSE:  result += "MediaPlayPause"; break;

            default:
                result += "0x" + std::format("{:02X}", virtualKey);
                break;
        }
    }

    return result;
}

std::optional<HotkeyDef> HotkeyDef::fromString(const std::string& str) {
    HotkeyDef def;
    if (str.empty()) return std::nullopt;

    auto trim = [](std::string& s) {
        while (!s.empty() && std::isspace(static_cast<unsigned char>(s.front()))) s.erase(s.begin());
        while (!s.empty() && std::isspace(static_cast<unsigned char>(s.back()))) s.pop_back();
    };

    std::string s = str;
    trim(s);
    if (s.empty()) return std::nullopt;

    // 优先识别修饰键双击语法："Double+Ctrl" / "Double+LAlt" / "Double+RShift"
    // 以及友好别名 "Ctrl+Ctrl" / "LAlt+LAlt" / "RAlt+RAlt"（忽略大小写与空白）
    {
        std::string compactLower;
        compactLower.reserve(s.size());
        for (unsigned char c : s) {
            if (!std::isspace(c)) {
                compactLower.push_back(static_cast<char>(std::tolower(c)));
            }
        }
        auto parseDoubleTapToken = [](std::string_view token) -> std::optional<HotkeyDef> {
            if (token == "ctrl" || token == "control") {
                return HotkeyDef{ModKey::Ctrl, 0, true, 0};
            }
            if (token == "lctrl" || token == "leftctrl" || token == "lcontrol") {
                return HotkeyDef{ModKey::Ctrl, 0, true, kModSideBitLCtrl};
            }
            if (token == "rctrl" || token == "rightctrl" || token == "rcontrol") {
                return HotkeyDef{ModKey::Ctrl, 0, true, kModSideBitRCtrl};
            }
            if (token == "alt") {
                return HotkeyDef{ModKey::Alt, 0, true, 0};
            }
            if (token == "lalt" || token == "leftalt" || token == "lmenu") {
                return HotkeyDef{ModKey::Alt, 0, true, kModSideBitLAlt};
            }
            if (token == "ralt" || token == "rightalt" || token == "rmenu") {
                return HotkeyDef{ModKey::Alt, 0, true, kModSideBitRAlt};
            }
            if (token == "shift") {
                return HotkeyDef{ModKey::Shift, 0, true, 0};
            }
            if (token == "lshift" || token == "leftshift") {
                return HotkeyDef{ModKey::Shift, 0, true, kModSideBitLShift};
            }
            if (token == "rshift" || token == "rightshift") {
                return HotkeyDef{ModKey::Shift, 0, true, kModSideBitRShift};
            }
            return std::nullopt;
        };
        if (compactLower.starts_with("double+")) {
            return parseDoubleTapToken(std::string_view(compactLower).substr(7));
        }
        const size_t plusPos = compactLower.find('+');
        if (plusPos != std::string::npos && compactLower.find('+', plusPos + 1) == std::string::npos) {
            const std::string_view lhs(compactLower.data(), plusPos);
            const std::string_view rhs(compactLower.data() + plusPos + 1, compactLower.size() - plusPos - 1);
            const auto lDef = parseDoubleTapToken(lhs);
            const auto rDef = parseDoubleTapToken(rhs);
            if (lDef && rDef && lDef->modifiers == rDef->modifiers &&
                lDef->modSideMask == rDef->modSideMask) {
                return *lDef;
            }
        }
    }

    // 解析前缀修饰键 (支持 Ctrl/Alt/Shift/Win 与 LCtrl/RCtrl/LAlt/RAlt/LShift/RShift/LWin/RWin 等别名)，
    // 彻底解决 Num+ 与 + 分词碎裂并兼容空白字符；按最长别名优先匹配。
    auto consumeModifier = [&](const std::string& name, ModKey mod, uint8_t sideBit) -> bool {
        std::string lower = s;
        std::transform(lower.begin(), lower.end(), lower.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (!lower.starts_with(name)) return false;
        size_t pos = name.size();
        while (pos < lower.size() && std::isspace(static_cast<unsigned char>(lower[pos]))) {
            pos++;
        }
        if (pos < lower.size() && lower[pos] == '+') {
            pos++; // 消费 '+'
            while (pos < lower.size() && std::isspace(static_cast<unsigned char>(lower[pos]))) {
                pos++;
            }
            def.modifiers = def.modifiers | mod;
            def.modSideMask = static_cast<uint8_t>(def.modSideMask | sideBit);
            s = s.substr(pos);
            return true;
        }
        return false;
    };

    while (true) {
        if (consumeModifier("lcontrol",  ModKey::Ctrl,  kModSideBitLCtrl) ||
            consumeModifier("leftctrl",  ModKey::Ctrl,  kModSideBitLCtrl) ||
            consumeModifier("lctrl",     ModKey::Ctrl,  kModSideBitLCtrl) ||
            consumeModifier("rcontrol",  ModKey::Ctrl,  kModSideBitRCtrl) ||
            consumeModifier("rightctrl", ModKey::Ctrl,  kModSideBitRCtrl) ||
            consumeModifier("rctrl",     ModKey::Ctrl,  kModSideBitRCtrl) ||
            consumeModifier("leftalt",   ModKey::Alt,   kModSideBitLAlt) ||
            consumeModifier("lmenu",     ModKey::Alt,   kModSideBitLAlt) ||
            consumeModifier("lalt",      ModKey::Alt,   kModSideBitLAlt) ||
            consumeModifier("rightalt",  ModKey::Alt,   kModSideBitRAlt) ||
            consumeModifier("rmenu",     ModKey::Alt,   kModSideBitRAlt) ||
            consumeModifier("ralt",      ModKey::Alt,   kModSideBitRAlt) ||
            consumeModifier("leftshift", ModKey::Shift, kModSideBitLShift) ||
            consumeModifier("lshift",    ModKey::Shift, kModSideBitLShift) ||
            consumeModifier("rightshift",ModKey::Shift, kModSideBitRShift) ||
            consumeModifier("rshift",    ModKey::Shift, kModSideBitRShift) ||
            consumeModifier("leftwin",   ModKey::Win,   kModSideBitLWin) ||
            consumeModifier("lwin",      ModKey::Win,   kModSideBitLWin) ||
            consumeModifier("rightwin",  ModKey::Win,   kModSideBitRWin) ||
            consumeModifier("rwin",      ModKey::Win,   kModSideBitRWin) ||
            consumeModifier("ctrl",      ModKey::Ctrl,  0) ||
            consumeModifier("control",   ModKey::Ctrl,  0) ||
            consumeModifier("alt",       ModKey::Alt,   0) ||
            consumeModifier("shift",     ModKey::Shift, 0) ||
            consumeModifier("win",       ModKey::Win,   0) ||
            consumeModifier("meta",      ModKey::Win,   0)) {
            continue;
        }
        break;
    }

    // 归一化侧别掩码（例如同时指定 LCtrl+RCtrl 归一为任意侧 0）
    def.modSideMask = def.normalizedModSideMask();

    trim(s);
    if (s.empty()) return std::nullopt;

    // 1. 特殊命名键表
    static const std::unordered_map<std::string, UINT> s_namedKeys = {
        {"F1", VK_F1}, {"F2", VK_F2}, {"F3", VK_F3}, {"F4", VK_F4},
        {"F5", VK_F5}, {"F6", VK_F6}, {"F7", VK_F7}, {"F8", VK_F8},
        {"F9", VK_F9}, {"F10", VK_F10}, {"F11", VK_F11}, {"F12", VK_F12},
        {"F13", VK_F13}, {"F14", VK_F14}, {"F15", VK_F15}, {"F16", VK_F16},
        {"F17", VK_F17}, {"F18", VK_F18}, {"F19", VK_F19}, {"F20", VK_F20},
        {"F21", VK_F21}, {"F22", VK_F22}, {"F23", VK_F23}, {"F24", VK_F24},

        {"Space", VK_SPACE}, {"Enter", VK_RETURN}, {"Return", VK_RETURN},
        {"Escape", VK_ESCAPE}, {"Esc", VK_ESCAPE},
        {"Tab", VK_TAB}, {"Delete", VK_DELETE}, {"Del", VK_DELETE},
        {"Insert", VK_INSERT}, {"Ins", VK_INSERT},
        {"Home", VK_HOME}, {"End", VK_END},
        {"PageUp", VK_PRIOR}, {"PageDown", VK_NEXT},
        {"PgUp", VK_PRIOR}, {"PgDn", VK_NEXT},
        {"Up", VK_UP}, {"Down", VK_DOWN}, {"Left", VK_LEFT}, {"Right", VK_RIGHT},
        {"PrintScreen", VK_SNAPSHOT}, {"PrtScn", VK_SNAPSHOT}, {"Snapshot", VK_SNAPSHOT},
        {"PrtSc", VK_SNAPSHOT}, {"PrtScr", VK_SNAPSHOT},
        {"Backspace", VK_BACK}, {"Back", VK_BACK},
        {"CapsLock", VK_CAPITAL}, {"ScrollLock", VK_SCROLL},
        {"NumLock", VK_NUMLOCK}, {"Pause", VK_PAUSE},
        {"Apps", VK_APPS}, {"ContextMenu", VK_APPS},

        // 小键盘
        {"Num0", VK_NUMPAD0}, {"Num1", VK_NUMPAD1}, {"Num2", VK_NUMPAD2},
        {"Num3", VK_NUMPAD3}, {"Num4", VK_NUMPAD4}, {"Num5", VK_NUMPAD5},
        {"Num6", VK_NUMPAD6}, {"Num7", VK_NUMPAD7}, {"Num8", VK_NUMPAD8},
        {"Num9", VK_NUMPAD9},
        {"Num+", VK_ADD}, {"Num-", VK_SUBTRACT}, {"Num*", VK_MULTIPLY},
        {"Num/", VK_DIVIDE}, {"Num.", VK_DECIMAL}, {"NumEnter", VK_RETURN},

        // 多媒体按键
        {"VolumeMute", VK_VOLUME_MUTE}, {"Mute", VK_VOLUME_MUTE},
        {"VolumeDown", VK_VOLUME_DOWN}, {"VolumeUp", VK_VOLUME_UP},
        {"MediaNext", VK_MEDIA_NEXT_TRACK}, {"MediaNextTrack", VK_MEDIA_NEXT_TRACK},
        {"MediaPrev", VK_MEDIA_PREV_TRACK}, {"MediaPrevTrack", VK_MEDIA_PREV_TRACK}, {"MediaPreviousTrack", VK_MEDIA_PREV_TRACK},
        {"MediaStop", VK_MEDIA_STOP}, {"MediaPlayPause", VK_MEDIA_PLAY_PAUSE},

        // OEM 符号键
        {"`", VK_OEM_3}, {"~", VK_OEM_3},
        {"-", VK_OEM_MINUS}, {"_", VK_OEM_MINUS},
        {"=", VK_OEM_PLUS}, {"+", VK_OEM_PLUS},
        {"[", VK_OEM_4}, {"{", VK_OEM_4},
        {"]", VK_OEM_6}, {"}", VK_OEM_6},
        {"\\", VK_OEM_5}, {"|", VK_OEM_5},
        {";", VK_OEM_1}, {":", VK_OEM_1},
        {"'", VK_OEM_7}, {"\"", VK_OEM_7},
        {",", VK_OEM_COMMA}, {"<", VK_OEM_COMMA},
        {".", VK_OEM_PERIOD}, {">", VK_OEM_PERIOD},
        {"/", VK_OEM_2}, {"?", VK_OEM_2}
    };

    auto it = s_namedKeys.find(s);
    if (it != s_namedKeys.end()) {
        def.virtualKey = it->second;
        return def;
    }

    // 2. 忽略大小写的命名匹配 (例如 "pagedown", "f1", "space")
    std::string sLower = s;
    std::transform(sLower.begin(), sLower.end(), sLower.begin(),
                   [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    for (const auto& [k, v] : s_namedKeys) {
        std::string kLower = k;
        std::transform(kLower.begin(), kLower.end(), kLower.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (sLower == kLower) {
            def.virtualKey = v;
            return def;
        }
    }

    // 3. 单字母 (A~Z) 与 单数字 (0~9)
    if (s.size() == 1 && std::isalnum(static_cast<unsigned char>(s[0]))) {
        def.virtualKey = static_cast<UINT>(std::toupper(static_cast<unsigned char>(s[0])));
        return def;
    }

    // 4. 十六进制 0xXX 形式
    if (s.starts_with("0x") || s.starts_with("0X")) {
        try {
            const auto value = std::stoul(s.substr(2), nullptr, 16);
            if (value == 0 || value > 0xFF) return std::nullopt;
            def.virtualKey = static_cast<UINT>(value);
            return def;
        } catch (...) {
            return std::nullopt;
        }
    }

    return std::nullopt;
}

// ── HotkeyManager ────────────────────────────────────────────────────────────

HotkeyManager& HotkeyManager::instance() {
    static HotkeyManager inst;
    return inst;
}

bool HotkeyManager::canFallbackToHook(const HotkeyDef& def) {
    if (!def.isSafe()) return false;
    // 0. 修饰键双击 (Double+Ctrl / Double+Alt / Double+Shift) 与左右侧别限定热键必须由底层键盘钩子驱动
    if (def.isDoubleTap() || def.hasSideConstraint()) return true;
    // 1. 单功能键 (F1~F24、PrintScreen、多媒体控制键等) 经常被 Explorer / 系统保留
    if (isSingleFunctionKey(def)) return true;
    // 2. Windows 窗口系统菜单保留键 Alt+Space 与输入法切换保留键 Ctrl+Space (均由底层钩子原子接管)
    if (isSystemReservedSpaceHotkey(def)) return true;
    // 3. Windows 内核调试器保留键 F12、易被系统截图工具占用的 PrintScreen 任意组合及带 Win 键的系统级保留快捷键
    if (def.virtualKey == VK_F12 || def.virtualKey == VK_SNAPSHOT) return true;
    if ((static_cast<UINT>(def.modifiers) & static_cast<UINT>(ModKey::Win)) != 0) return true;
    // 常规修饰键组合 (如 Ctrl+Shift+A 等) 在 RegisterHotKey 被外部程序占用时如实报告冲突，不静默劫持
    return false;
}

bool HotkeyManager::bindEntryOsHotkeyLocked(
    int id,
    const HotkeyDef& def,
    const std::string& name,
    const HotkeyCallback& callback,
    bool preferHook,
    bool& outUseHook) {
    outUseHook = false;
    if (def.isEmpty()) {
        return false;
    }
    // Alt+Space（系统窗口菜单保留键）与 Ctrl+Space（IME/TSF 输入法切换保留键）：
    // 若走 RegisterHotKey(MOD_NOREPEAT)，易被输入法占用或长按连击/切焦时漏出空格与切换输入法；
    // 强制走底层 WH_KEYBOARD_LL 钩子可原子吞噬首次按下、全部长按连击及配对抬起，且不触发输入法切换。
    const bool allowDuringFullscreen =
        (static_cast<FullscreenSuspendScope>(m_fullscreenSuspendScope.load(std::memory_order_relaxed)) !=
         FullscreenSuspendScope::None);
    const bool forceHookForSpace = isSystemReservedSpaceHotkey(def);
    const bool forceHookForSide = def.hasSideConstraint();
    const bool forceHookForWin = (static_cast<UINT>(def.modifiers) & static_cast<UINT>(ModKey::Win)) != 0;
    if ((preferHook || forceHookForSpace || forceHookForSide || forceHookForWin) && !def.isDoubleTap()) {
        KeyboardHook::instance().registerHookHotkey(id, def, name, callback, false, allowDuringFullscreen);
        KeyboardHook::instance().install();
        outUseHook = true;
        return true;
    }
    bool ok = false;
    if (!def.isDoubleTap() && m_hwnd && IsWindow(m_hwnd)) {
        const UINT mods = static_cast<UINT>(def.modifiers) | MOD_NOREPEAT;
        ok = (RegisterHotKey(m_hwnd, id, mods, def.virtualKey) != FALSE);
    }
    if (!ok && canFallbackToHook(def)) {
        KeyboardHook::instance().registerHookHotkey(id, def, name, callback, false, allowDuringFullscreen);
        KeyboardHook::instance().install();
        ok = true;
        outUseHook = true;
    }
    return ok;
}

bool HotkeyManager::isSingleFunctionKey(const HotkeyDef& def) {
    if (def.modifiers != ModKey::None) return false;
    const UINT vk = def.virtualKey;
    if (vk >= VK_F1 && vk <= VK_F24) return true;
    if (vk == VK_SNAPSHOT || vk == VK_PAUSE || vk == VK_SCROLL) return true;
    if (vk == VK_MULTIPLY || vk == VK_ADD || vk == VK_SUBTRACT ||
        vk == VK_DIVIDE || vk == VK_DECIMAL) return true;
    if (vk == VK_VOLUME_MUTE || vk == VK_VOLUME_DOWN || vk == VK_VOLUME_UP ||
        vk == VK_MEDIA_NEXT_TRACK || vk == VK_MEDIA_PREV_TRACK ||
        vk == VK_MEDIA_STOP || vk == VK_MEDIA_PLAY_PAUSE) return true;
    return false;
}

void HotkeyManager::setPaused(bool paused) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setPaused",
                               [this, paused]() { setPaused(paused); });
        return;
    }

    KeyboardHook::instance().setPaused(paused);

    std::lock_guard lock(m_mutex);
    const bool wasPaused = m_paused.exchange(paused, std::memory_order_acq_rel);
    if (wasPaused == paused) {
        return;
    }

    if (paused) {
        for (auto& [name, entry] : m_hotkeys) {
            if (entry.registered) {
                if (entry.useHook) {
                    KeyboardHook::instance().unregisterHookHotkey(entry.id);
                } else if (m_hwnd) {
                    UnregisterHotKey(m_hwnd, entry.id);
                }
                m_idToName.erase(entry.id);
                entry.registered = false;
                entry.useHook = false;
                entry.suspendedByPause = true;
            } else if (entry.suspendedByFullscreen || entry.suspendedByRemote || entry.suspendedByCaptureModal) {
                entry.suspendedByPause = true;
            }
        }
        LOG_INFO("Hotkey silent recording mode activated: OS hotkeys temporarily unregistered");
    } else {
        const bool remoteSuspended = m_remoteSuspended.load(std::memory_order_relaxed);
        for (auto& [name, entry] : m_hotkeys) {
            if (!entry.featureEnabled || !entry.armed || entry.def.isEmpty()) {
                entry.suspendedByPause = false;
                continue;
            }
            const bool fsSuspended = shouldSuspendForFullscreenLocked(name, entry.def);
            if (fsSuspended || remoteSuspended) {
                if (entry.suspendedByPause) {
                    entry.suspendedByPause = false;
                    if (fsSuspended) entry.suspendedByFullscreen = true;
                    if (remoteSuspended) entry.suspendedByRemote = true;
                }
                continue;
            }
            if (shouldSuspendForCaptureModalLocked(entry)) {
                if (entry.suspendedByPause) {
                    entry.suspendedByPause = false;
                    entry.suspendedByCaptureModal = true;
                }
                continue;
            }
            if (entry.registered) {
                entry.suspendedByPause = false;
                continue;
            }
            if (!entry.suspendedByPause) {
                continue;
            }
            entry.suspendedByPause = false;
            if (entry.suspendedByApp || entry.suspendedByCaptureModal) {
                continue;
            }
            bool useHook = false;
            const bool ok = bindEntryOsHotkeyLocked(entry.id, entry.def, name, entry.callback, entry.preferHook, useHook);
            entry.registered = ok;
            entry.useHook = useHook;
            if (ok) {
                m_idToName[entry.id] = name;
            }
        }
        LOG_INFO("Hotkey silent recording mode deactivated: OS hotkeys restored");
    }
}

bool HotkeyManager::isPaused() const {
    return m_paused.load(std::memory_order_acquire);
}

const std::vector<std::string>& HotkeyManager::captureFamilyHotkeyNames() {
    static const std::vector<std::string> kNames = {
        "Screenshot",
        "Repeat Last Capture",
        "Quick Fullscreen Capture",
        "Quick Window Capture",
        "Quick Pin Capture",
        "Quick Copy Capture",
        "Quick OCR Capture",
        "Quick Translate Capture",
        "Delayed Capture",
        "OCR",
        "Pin Paste",
        "Pin Toggle",
        "Pin Undo Close",
        "Pin Hide All",
        "Pin Arrange",
        "Record",
        "Quick Fullscreen Record",
    };
    return kNames;
}

bool HotkeyManager::isCaptureFamilyHotkeyName(std::string_view name) noexcept {
    for (const auto& candidate : captureFamilyHotkeyNames()) {
        if (candidate == name) {
            return true;
        }
    }
    return false;
}

bool HotkeyManager::shouldSuspendEntryForFullscreen(
    std::string_view name,
    const HotkeyDef& def,
    FullscreenSuspendScope scope,
    bool isExempt) noexcept {
    if (scope == FullscreenSuspendScope::None || def.isEmpty()) {
        return false;
    }
    // 显式豁免热键（如用户关闭 /capture/autoBypassFullscreen 时的截图/录屏/贴图热键）全场景 100% 放行
    if (isExempt) {
        return false;
    }
    if (scope == FullscreenSuspendScope::StrictAll) {
        return true;
    }
    const bool hasModifiers = (def.modifiers != ModKey::None) && !def.isDoubleTap();
    if (scope == FullscreenSuspendScope::BareSingleKeysOnly) {
        // Smart 模式带边框窗口化游戏：绝不卸载任何带修饰键组合快捷键，仅卸裸单键 (如 F1/F3) 与双击修饰键防冲突
        return !hasModifiers;
    }
    // FullscreenSuspendScope::SmartFullscreen（Smart 模式全屏独占/无边框全屏游戏）：
    // 对标 Snipaste/ShareX/Discord：保留带修饰键的截图/录屏/贴图族热键，仅卸载裸单键及其他非截图全局热键
    if (isCaptureFamilyHotkeyName(name) && hasModifiers) {
        return false;
    }
    return true;
}

bool HotkeyManager::shouldSuspendForFullscreenLocked(const std::string& name, const HotkeyDef& def) const noexcept {
    const auto scope = static_cast<FullscreenSuspendScope>(
        m_fullscreenSuspendScope.load(std::memory_order_relaxed));
    if (scope == FullscreenSuspendScope::None) {
        return false;
    }
    const bool isExempt =
        m_fullscreenExemptHotkeys.contains(name) ||
        m_userFullscreenExemptHotkeys.contains(name);
    return shouldSuspendEntryForFullscreen(name, def, scope, isExempt);
}

void HotkeyManager::syncFullscreenSuspensionLocked() {
    const auto scope = static_cast<FullscreenSuspendScope>(
        m_fullscreenSuspendScope.load(std::memory_order_relaxed));
    const bool anyFullscreenActive = (scope != FullscreenSuspendScope::None);
    const bool isPausedNow = m_paused.load(std::memory_order_relaxed);
    const bool remoteSuspendedNow = m_remoteSuspended.load(std::memory_order_relaxed);

    for (auto& [name, entry] : m_hotkeys) {
        if (!entry.featureEnabled || !entry.armed || entry.def.isEmpty()) {
            entry.suspendedByFullscreen = false;
            continue;
        }
        const bool wantSuspend = shouldSuspendForFullscreenLocked(name, entry.def);
        if (wantSuspend) {
            if (entry.registered) {
                if (entry.useHook) {
                    KeyboardHook::instance().unregisterHookHotkey(entry.id);
                } else if (m_hwnd) {
                    UnregisterHotKey(m_hwnd, entry.id);
                }
                m_idToName.erase(entry.id);
                entry.registered = false;
                entry.useHook = false;
                entry.suspendedByFullscreen = true;
            } else if (entry.suspendedByPause || entry.suspendedByRemote ||
                       entry.suspendedByCaptureModal || entry.suspendedByApp ||
                       entry.suspendedByFullscreen) {
                entry.suspendedByFullscreen = true;
            }
            continue;
        }

        const bool wasSuspendedByFs = entry.suspendedByFullscreen;
        entry.suspendedByFullscreen = false;

        if (entry.registered) {
            if (entry.useHook) {
                KeyboardHook::instance().setHookHotkeyAllowDuringFullscreen(entry.id, anyFullscreenActive);
            }
            continue;
        }
        if (!wasSuspendedByFs) {
            continue;
        }
        if (remoteSuspendedNow) {
            entry.suspendedByRemote = true;
            continue;
        }
        if (isPausedNow) {
            entry.suspendedByPause = true;
            continue;
        }
        if (shouldSuspendForCaptureModalLocked(entry)) {
            entry.suspendedByCaptureModal = true;
            continue;
        }
        if (entry.suspendedByApp || shouldSuspendForAppLocked(name)) {
            entry.suspendedByApp = true;
            continue;
        }
        bool useHook = false;
        const bool ok = bindEntryOsHotkeyLocked(entry.id, entry.def, name, entry.callback, entry.preferHook, useHook);
        entry.registered = ok;
        entry.useHook = useHook;
        if (ok) {
            m_idToName[entry.id] = name;
            if (useHook) {
                KeyboardHook::instance().setHookHotkeyAllowDuringFullscreen(entry.id, anyFullscreenActive);
            }
        }
    }

    KeyboardHook::instance().setFullscreenSuspended(anyFullscreenActive);
}

const char* HotkeyManager::fullscreenSuspendScopeToString(FullscreenSuspendScope scope) noexcept {
    switch (scope) {
        case FullscreenSuspendScope::BareSingleKeysOnly: return "BareSingleKeysOnly";
        case FullscreenSuspendScope::SmartFullscreen:    return "SmartFullscreen";
        case FullscreenSuspendScope::StrictAll:          return "StrictAll";
        case FullscreenSuspendScope::None:
        default:                                         return "None";
    }
}

void HotkeyManager::setFullscreenSuspendScope(FullscreenSuspendScope scope) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setFullscreenSuspendScope",
                               [this, scope]() { setFullscreenSuspendScope(scope); });
        return;
    }

    // 快速无锁路径：避免重复传入相同粒度时触发任何前景诊断查询
    if (m_fullscreenSuspendScope.load(std::memory_order_acquire) == static_cast<int>(scope)) {
        return;
    }

    // 在获取 m_mutex 前读取结构化场景诊断快照（零持锁跨进程 Win32 调用，且脱敏仅保留文件名与规则名）
    FullscreenSceneDiagnostics sceneDiag{};
    if (scope != FullscreenSuspendScope::None) {
        const HWND fg = GetForegroundWindow();
        sceneDiag = WinUtils::getLastWindowSceneDiagnostics(fg, 500);
        if (sceneDiag.scene == FullscreenScene::None && fg) {
            sceneDiag = WinUtils::diagnoseWindowScene(fg);
        }
    }

    std::lock_guard lock(m_mutex);
    const auto prevScope = static_cast<FullscreenSuspendScope>(
        m_fullscreenSuspendScope.exchange(static_cast<int>(scope), std::memory_order_acq_rel));
    m_fullscreenSuspended.store(scope != FullscreenSuspendScope::None, std::memory_order_release);
    if (prevScope == scope) {
        return;
    }

    syncFullscreenSuspensionLocked();
    if (scope != FullscreenSuspendScope::None) {
        size_t suspendedCount = 0;
        for (const auto& [name, entry] : m_hotkeys) {
            (void)name;
            if (entry.suspendedByFullscreen) {
                ++suspendedCount;
            }
        }
        size_t totalExemptCount = m_fullscreenExemptHotkeys.size();
        for (const auto& userExempt : m_userFullscreenExemptHotkeys) {
            if (!m_fullscreenExemptHotkeys.contains(userExempt)) {
                ++totalExemptCount;
            }
        }
        const char* reasonStr = (sceneDiag.reason && sceneDiag.reason[0] != '\0' &&
                                 sceneDiag.scene != FullscreenScene::None)
            ? sceneDiag.reason
            : "direct_api";
        const std::string procStr = !sceneDiag.processName.empty()
            ? sceneDiag.processName
            : (!m_activeForegroundProcessLower.empty() ? m_activeForegroundProcessLower : std::string("<none>"));
        const std::string classStr = !sceneDiag.className.empty()
            ? sceneDiag.className
            : std::string("<none>");
        LOG_INFO("[FullscreenHotkey] Updated fullscreen suspend: scope={} prev={} reason={} proc={} class={} suspended={} exempt={}",
                 fullscreenSuspendScopeToString(scope),
                 fullscreenSuspendScopeToString(prevScope),
                 reasonStr,
                 procStr,
                 classStr,
                 suspendedCount,
                 totalExemptCount);
    } else {
        const std::string procStr = !m_activeForegroundProcessLower.empty()
            ? m_activeForegroundProcessLower
            : std::string("<none>");
        LOG_INFO("[FullscreenHotkey] Cleared fullscreen suspend: prev={} proc={}",
                 fullscreenSuspendScopeToString(prevScope),
                 procStr);
    }
}

FullscreenSuspendScope HotkeyManager::fullscreenSuspendScope() const noexcept {
    return static_cast<FullscreenSuspendScope>(
        m_fullscreenSuspendScope.load(std::memory_order_acquire));
}

void HotkeyManager::setFullscreenSuspended(bool suspended) {
    if (!suspended) {
        setFullscreenSuspendScope(FullscreenSuspendScope::None);
        return;
    }
    const auto policyMode = WinUtils::getFullscreenPolicyMode();
    const FullscreenSuspendScope targetScope =
        (policyMode == FullscreenPolicyMode::StrictAll)
            ? FullscreenSuspendScope::StrictAll
            : FullscreenSuspendScope::SmartFullscreen;
    setFullscreenSuspendScope(targetScope);
}

bool HotkeyManager::isFullscreenSuspended() const {
    return m_fullscreenSuspended.load(std::memory_order_acquire);
}

void HotkeyManager::setFullscreenExemptHotkeys(std::unordered_set<std::string> names) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setFullscreenExemptHotkeys",
                               [this, names = std::move(names)]() mutable {
                                   setFullscreenExemptHotkeys(std::move(names));
                               });
        return;
    }

    std::lock_guard lock(m_mutex);
    if (m_fullscreenExemptHotkeys == names) {
        return;
    }
    m_fullscreenExemptHotkeys = std::move(names);
    syncFullscreenSuspensionLocked();
    LOG_INFO("[FullscreenHotkey] Updated fullscreen exempt hotkey list: count={}",
             m_fullscreenExemptHotkeys.size());
}

void HotkeyManager::setHotkeyFullscreenExempt(const std::string& name, bool exempt) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setHotkeyFullscreenExempt",
                               [this, name, exempt]() { setHotkeyFullscreenExempt(name, exempt); });
        return;
    }

    std::lock_guard lock(m_mutex);
    bool changed = false;
    if (exempt) {
        changed = m_fullscreenExemptHotkeys.insert(name).second;
    } else {
        changed = (m_fullscreenExemptHotkeys.erase(name) > 0);
    }
    if (!changed) {
        return;
    }
    syncFullscreenSuspensionLocked();
}

bool HotkeyManager::isHotkeyFullscreenExempt(const std::string& name) const {
    std::lock_guard lock(m_mutex);
    return m_fullscreenExemptHotkeys.contains(name) || m_userFullscreenExemptHotkeys.contains(name);
}

std::unordered_set<std::string> HotkeyManager::getFullscreenExemptHotkeys() const {
    std::lock_guard lock(m_mutex);
    std::unordered_set<std::string> merged = m_fullscreenExemptHotkeys;
    merged.insert(m_userFullscreenExemptHotkeys.begin(), m_userFullscreenExemptHotkeys.end());
    return merged;
}

void HotkeyManager::setUserFullscreenExemptHotkeys(std::unordered_set<std::string> names) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setUserFullscreenExemptHotkeys",
                               [this, names = std::move(names)]() mutable {
                                   setUserFullscreenExemptHotkeys(std::move(names));
                               });
        return;
    }

    std::lock_guard lock(m_mutex);
    if (m_userFullscreenExemptHotkeys == names) {
        return;
    }
    m_userFullscreenExemptHotkeys = std::move(names);
    syncFullscreenSuspensionLocked();
    LOG_INFO("[FullscreenHotkey] Updated user fullscreen exempt hotkey list: count={}",
             m_userFullscreenExemptHotkeys.size());
}

void HotkeyManager::setHotkeyUserFullscreenExempt(const std::string& name, bool exempt) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setHotkeyUserFullscreenExempt",
                               [this, name, exempt]() { setHotkeyUserFullscreenExempt(name, exempt); });
        return;
    }

    std::lock_guard lock(m_mutex);
    bool changed = false;
    if (exempt) {
        changed = m_userFullscreenExemptHotkeys.insert(name).second;
    } else {
        changed = (m_userFullscreenExemptHotkeys.erase(name) > 0);
    }
    if (!changed) {
        return;
    }
    syncFullscreenSuspensionLocked();
    LOG_INFO("[FullscreenHotkey] Updated user fullscreen exempt entry: name={}, exempt={}",
             name, exempt);
}

bool HotkeyManager::isHotkeyUserFullscreenExempt(const std::string& name) const {
    std::lock_guard lock(m_mutex);
    return m_userFullscreenExemptHotkeys.contains(name);
}

std::unordered_set<std::string> HotkeyManager::getUserFullscreenExemptHotkeys() const {
    std::lock_guard lock(m_mutex);
    return m_userFullscreenExemptHotkeys;
}

void HotkeyManager::syncUserFullscreenExemptFromConfig() {
    auto& cfg = ConfigManager::instance();
    std::unordered_set<std::string> exemptHotkeys;
    if (const auto rawExempt = cfg.get<nlohmann::json>("/hotkeys/fullscreenExempt", nlohmann::json::array());
        rawExempt.is_array()) {
        for (const auto& item : rawExempt) {
            if (item.is_string()) {
                const std::string val = item.get<std::string>();
                if (!val.empty()) {
                    exemptHotkeys.insert(val);
                }
            }
        }
    }
    setUserFullscreenExemptHotkeys(std::move(exemptHotkeys));
}

void HotkeyManager::setRemoteSuspended(bool suspended) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setRemoteSuspended",
                               [this, suspended]() { setRemoteSuspended(suspended); });
        return;
    }

    KeyboardHook::instance().setRemoteSuspended(suspended);

    std::lock_guard lock(m_mutex);
    const bool wasSuspended = m_remoteSuspended.exchange(suspended, std::memory_order_acq_rel);
    if (wasSuspended == suspended) {
        return;
    }

    if (suspended) {
        for (auto& [name, entry] : m_hotkeys) {
            if (entry.registered) {
                if (entry.useHook) {
                    KeyboardHook::instance().unregisterHookHotkey(entry.id);
                } else if (m_hwnd) {
                    UnregisterHotKey(m_hwnd, entry.id);
                }
                m_idToName.erase(entry.id);
                entry.registered = false;
                entry.useHook = false;
                entry.suspendedByRemote = true;
            } else if (entry.suspendedByPause || entry.suspendedByFullscreen || entry.suspendedByCaptureModal) {
                entry.suspendedByRemote = true;
            }
        }
        LOG_INFO("[RemoteMaster] Local global hotkeys temporarily suspended for remote client");
    } else {
        const bool isPausedNow = m_paused.load(std::memory_order_relaxed);
        for (auto& [name, entry] : m_hotkeys) {
            if (!entry.featureEnabled || !entry.armed || entry.def.isEmpty()) {
                entry.suspendedByRemote = false;
                continue;
            }
            if (shouldSuspendForFullscreenLocked(name, entry.def)) {
                if (entry.suspendedByRemote) {
                    entry.suspendedByRemote = false;
                    entry.suspendedByFullscreen = true;
                }
                continue;
            }
            if (isPausedNow) {
                if (entry.suspendedByRemote) {
                    entry.suspendedByRemote = false;
                    entry.suspendedByPause = true;
                }
                continue;
            }
            if (shouldSuspendForCaptureModalLocked(entry)) {
                if (entry.suspendedByRemote) {
                    entry.suspendedByRemote = false;
                    entry.suspendedByCaptureModal = true;
                }
                continue;
            }
            if (entry.registered) {
                entry.suspendedByRemote = false;
                continue;
            }
            if (!entry.suspendedByRemote) {
                continue;
            }
            entry.suspendedByRemote = false;
            if (entry.suspendedByApp || entry.suspendedByCaptureModal) {
                continue;
            }
            bool useHook = false;
            const bool ok = bindEntryOsHotkeyLocked(entry.id, entry.def, name, entry.callback, entry.preferHook, useHook);
            entry.registered = ok;
            entry.useHook = useHook;
            if (ok) {
                m_idToName[entry.id] = name;
            }
        }
        LOG_INFO("[RemoteMaster] Local global hotkeys restored after leaving remote client");
    }
}

bool HotkeyManager::isRemoteSuspended() const {
    return m_remoteSuspended.load(std::memory_order_acquire);
}

bool HotkeyManager::shouldSuspendForCaptureModalLocked(const HotkeyEntry& entry) const noexcept {
    return m_captureModalSuspended.load(std::memory_order_relaxed) &&
           shouldSuspendHotkeyDuringCaptureModal(
               entry.scope, entry.name, m_captureTextEditingActive.load(std::memory_order_relaxed));
}

void HotkeyManager::syncCaptureModalSuspensionLocked() {
    const bool isPausedNow = m_paused.load(std::memory_order_relaxed);
    const bool remoteNow = m_remoteSuspended.load(std::memory_order_relaxed);
    for (auto& [name, entry] : m_hotkeys) {
        if (!entry.featureEnabled || !entry.armed || entry.def.isEmpty()) {
            entry.suspendedByCaptureModal = false;
            continue;
        }
        const bool wantSuspend = shouldSuspendForCaptureModalLocked(entry);
        if (wantSuspend) {
            if (entry.registered) {
                if (entry.useHook) {
                    KeyboardHook::instance().unregisterHookHotkey(entry.id);
                } else if (m_hwnd) {
                    UnregisterHotKey(m_hwnd, entry.id);
                }
                m_idToName.erase(entry.id);
                entry.registered = false;
                entry.useHook = false;
            }
            entry.suspendedByCaptureModal = true;
        } else if (entry.suspendedByCaptureModal) {
            entry.suspendedByCaptureModal = false;
            if (shouldSuspendForFullscreenLocked(name, entry.def)) {
                entry.suspendedByFullscreen = true;
                continue;
            }
            if (remoteNow) {
                entry.suspendedByRemote = true;
                continue;
            }
            if (isPausedNow) {
                entry.suspendedByPause = true;
                continue;
            }
            if (entry.suspendedByApp || shouldSuspendForAppLocked(name)) {
                entry.suspendedByApp = true;
                continue;
            }
            if (entry.registered) continue;
            bool useHook = false;
            const bool ok = bindEntryOsHotkeyLocked(entry.id, entry.def, name, entry.callback, entry.preferHook, useHook);
            entry.registered = ok;
            entry.useHook = useHook;
            if (ok) m_idToName[entry.id] = name;
        }
    }
}

void HotkeyManager::setCaptureModalSuspended(bool suspended) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setCaptureModalSuspended",
                               [this, suspended]() { setCaptureModalSuspended(suspended); });
        return;
    }

    std::lock_guard lock(m_mutex);
    const bool wasSuspended = m_captureModalSuspended.exchange(suspended, std::memory_order_acq_rel);
    if (wasSuspended == suspended) return;
    syncCaptureModalSuspensionLocked();
    if (suspended) {
        LOG_DEBUG("[CaptureModal] Non-recording global hotkeys suspended during capture overlay");
    } else {
        LOG_DEBUG("[CaptureModal] Global hotkeys restored after closing capture overlay");
    }
}

bool HotkeyManager::isCaptureModalSuspended() const {
    return m_captureModalSuspended.load(std::memory_order_acquire);
}

void HotkeyManager::setCaptureTextEditingActive(bool active) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setCaptureTextEditingActive",
                               [this, active]() { setCaptureTextEditingActive(active); });
        return;
    }
    std::lock_guard lock(m_mutex);
    const bool wasActive = m_captureTextEditingActive.exchange(active, std::memory_order_acq_rel);
    if (wasActive == active) return;
    if (m_captureModalSuspended.load(std::memory_order_relaxed)) {
        syncCaptureModalSuspensionLocked();
    }
    LOG_DEBUG("[CaptureModal] Capture text editing sub-mode changed: active={}", active);
}

bool HotkeyManager::isCaptureTextEditingActive() const {
    return m_captureTextEditingActive.load(std::memory_order_acquire);
}

void HotkeyManager::setActiveCaptureTextTarget(CaptureTextInsertTarget target) {
    std::lock_guard lock(m_captureTextTargetMutex);
    m_activeCaptureTextTarget = std::move(target);
}

void HotkeyManager::clearActiveCaptureTextTarget(HWND overlayHwnd) {
    std::lock_guard lock(m_captureTextTargetMutex);
    if (overlayHwnd == nullptr || m_activeCaptureTextTarget.overlayHwnd == overlayHwnd) {
        m_activeCaptureTextTarget = {};
    }
}

bool HotkeyManager::hasActiveCaptureTextTarget() const {
    std::lock_guard lock(m_captureTextTargetMutex);
    return static_cast<bool>(m_activeCaptureTextTarget.insertText) &&
           (m_activeCaptureTextTarget.overlayHwnd == nullptr ||
            IsWindow(m_activeCaptureTextTarget.overlayHwnd) != FALSE);
}

HWND HotkeyManager::activeCaptureTextOverlayHwnd() const {
    std::lock_guard lock(m_captureTextTargetMutex);
    return m_activeCaptureTextTarget.overlayHwnd;
}

bool HotkeyManager::tryInsertIntoActiveCaptureTextTarget(const std::wstring& text) const {
    std::function<bool(const std::wstring&)> cb;
    {
        std::lock_guard lock(m_captureTextTargetMutex);
        if (!m_activeCaptureTextTarget.insertText) return false;
        if (m_activeCaptureTextTarget.overlayHwnd && !IsWindow(m_activeCaptureTextTarget.overlayHwnd)) return false;
        cb = m_activeCaptureTextTarget.insertText;
    }
    return cb ? cb(text) : false;
}

void HotkeyManager::restoreActiveCaptureTextTargetFocus() const {
    std::function<void()> cb;
    {
        std::lock_guard lock(m_captureTextTargetMutex);
        if (!m_activeCaptureTextTarget.restoreFocus) return;
        if (m_activeCaptureTextTarget.overlayHwnd && !IsWindow(m_activeCaptureTextTarget.overlayHwnd)) return;
        cb = m_activeCaptureTextTarget.restoreFocus;
    }
    if (cb) cb();
}

std::string HotkeyManager::normalizeProcessName(std::string_view raw) {
    size_t start = 0;
    size_t end = raw.size();
    while (start < end && std::isspace(static_cast<unsigned char>(raw[start]))) ++start;
    while (end > start && std::isspace(static_cast<unsigned char>(raw[end - 1]))) --end;
    std::string s(raw.substr(start, end - start));
    if (s.empty()) return {};

    const size_t slashPos = s.find_last_of("\\/");
    if (slashPos != std::string::npos) {
        s = s.substr(slashPos + 1);
    }
    std::transform(s.begin(), s.end(), s.begin(),
                   [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    if (s.empty()) return {};
    if (s.find('.') == std::string::npos) {
        s += ".exe";
    }
    return s;
}

bool HotkeyManager::isProcessExcluded(
    std::string_view activeProcessLower,
    const std::vector<std::string>& globalExclusions,
    const std::vector<std::string>& perHotkeyExclusions) {
    if (activeProcessLower.empty()) return false;
    const std::string normalizedActive = normalizeProcessName(activeProcessLower);
    if (normalizedActive.empty()) return false;

    for (const auto& item : globalExclusions) {
        if (item == normalizedActive) return true;
    }
    for (const auto& item : perHotkeyExclusions) {
        if (item == normalizedActive) return true;
    }
    return false;
}

namespace {
std::vector<std::string> normalizeAppList(const std::vector<std::string>& rawApps) {
    std::vector<std::string> normalized;
    std::unordered_set<std::string> seen;
    normalized.reserve(rawApps.size());
    for (const auto& app : rawApps) {
        std::string norm = HotkeyManager::normalizeProcessName(app);
        if (!norm.empty() && seen.insert(norm).second) {
            normalized.push_back(std::move(norm));
        }
    }
    return normalized;
}
}  // namespace

bool HotkeyManager::shouldSuspendForAppLocked(const std::string& name) const {
    if (m_activeForegroundProcessLower.empty()) return false;
    const auto it = m_perHotkeyExcludedApps.find(name);
    if (it != m_perHotkeyExcludedApps.end()) {
        return isProcessExcluded(m_activeForegroundProcessLower, m_globalExcludedApps, it->second);
    }
    static const std::vector<std::string> kEmpty;
    return isProcessExcluded(m_activeForegroundProcessLower, m_globalExcludedApps, kEmpty);
}

void HotkeyManager::syncAppExclusionsLocked() {
    const bool isPausedNow = m_paused.load(std::memory_order_relaxed);
    const bool remoteNow = m_remoteSuspended.load(std::memory_order_relaxed);

    for (auto& [name, entry] : m_hotkeys) {
        if (!entry.featureEnabled || !entry.armed || entry.def.isEmpty()) {
            entry.suspendedByApp = false;
            continue;
        }
        const bool shouldSuspend = shouldSuspendForAppLocked(name);
        if (shouldSuspend == entry.suspendedByApp) {
            continue;
        }
        entry.suspendedByApp = shouldSuspend;

        if (shouldSuspend) {
            if (entry.registered) {
                if (entry.useHook) {
                    KeyboardHook::instance().unregisterHookHotkey(entry.id);
                } else if (m_hwnd) {
                    UnregisterHotKey(m_hwnd, entry.id);
                }
                m_idToName.erase(entry.id);
                entry.registered = false;
                entry.useHook = false;
                LOG_INFO("[HotkeyExclusion] Yielded hotkey to foreground app: name={}, def={}, app={}",
                         name, entry.def.toString(), m_activeForegroundProcessLower);
            }
        } else {
            if (isPausedNow || shouldSuspendForFullscreenLocked(name, entry.def) || remoteNow ||
                entry.suspendedByCaptureModal || shouldSuspendForCaptureModalLocked(entry) ||
                entry.registered) {
                continue;
            }
            bool useHook = false;
            const bool ok = bindEntryOsHotkeyLocked(entry.id, entry.def, name, entry.callback, entry.preferHook, useHook);
            entry.registered = ok;
            entry.useHook = useHook;
            if (ok) {
                m_idToName[entry.id] = name;
                LOG_INFO("[HotkeyExclusion] Restored hotkey after leaving excluded app: name={}, def={}",
                         name, entry.def.toString());
            }
        }
    }
}

void HotkeyManager::setGlobalExcludedApps(const std::vector<std::string>& apps) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setGlobalExcludedApps",
                               [this, apps]() { setGlobalExcludedApps(apps); });
        return;
    }
    std::lock_guard lock(m_mutex);
    m_globalExcludedApps = normalizeAppList(apps);
    syncAppExclusionsLocked();
}

std::vector<std::string> HotkeyManager::getGlobalExcludedApps() const {
    std::lock_guard lock(m_mutex);
    return m_globalExcludedApps;
}

void HotkeyManager::syncGlobalExcludedAppsFromConfig() {
    auto& cfg = ConfigManager::instance();
    std::vector<std::string> apps;
    if (const auto rawGlobal = cfg.get<nlohmann::json>("/hotkeys/globalExcludedApps", nlohmann::json::array());
        rawGlobal.is_array()) {
        for (const auto& item : rawGlobal) {
            if (item.is_string()) {
                apps.push_back(item.get<std::string>());
            }
        }
    }
    setGlobalExcludedApps(apps);
}

void HotkeyManager::syncPerHotkeyExcludedAppsFromConfig() {
    auto& cfg = ConfigManager::instance();
    const auto rawPerHotkey = cfg.get<nlohmann::json>("/hotkeys/perHotkeyExcludedApps", nlohmann::json::object());
    if (!rawPerHotkey.is_object()) {
        return;
    }
    for (auto it = rawPerHotkey.begin(); it != rawPerHotkey.end(); ++it) {
        if (!it.value().is_array()) continue;
        std::vector<std::string> apps;
        for (const auto& item : it.value()) {
            if (item.is_string()) {
                apps.push_back(item.get<std::string>());
            }
        }
        setHotkeyExcludedApps(it.key(), apps);
    }
}

void HotkeyManager::setHotkeyExcludedApps(const std::string& name, const std::vector<std::string>& apps) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "setHotkeyExcludedApps",
                               [this, name, apps]() { setHotkeyExcludedApps(name, apps); });
        return;
    }
    std::lock_guard lock(m_mutex);
    auto normalized = normalizeAppList(apps);
    if (normalized.empty()) {
        m_perHotkeyExcludedApps.erase(name);
    } else {
        m_perHotkeyExcludedApps[name] = std::move(normalized);
    }
    syncAppExclusionsLocked();
}

std::vector<std::string> HotkeyManager::getHotkeyExcludedApps(const std::string& name) const {
    std::lock_guard lock(m_mutex);
    const auto it = m_perHotkeyExcludedApps.find(name);
    if (it != m_perHotkeyExcludedApps.end()) {
        return it->second;
    }
    return {};
}

std::unordered_map<std::string, std::vector<std::string>> HotkeyManager::getAllPerHotkeyExcludedApps() const {
    std::lock_guard lock(m_mutex);
    return m_perHotkeyExcludedApps;
}

void HotkeyManager::updateForegroundProcess(const std::string& processName) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "updateForegroundProcess",
                               [this, processName]() { updateForegroundProcess(processName); });
        return;
    }
    std::lock_guard lock(m_mutex);
    const std::string norm = normalizeProcessName(processName);
    if (norm == m_activeForegroundProcessLower) {
        return;
    }
    m_activeForegroundProcessLower = norm;
    syncAppExclusionsLocked();
}

void HotkeyManager::setExternalDoubleTapConflictChecker(std::function<std::string(ModKey)> checker) {
    std::lock_guard lock(m_mutex);
    m_externalDoubleTapConflictChecker = std::move(checker);
}

void HotkeyManager::setExternalDoubleTapYieldHandler(std::function<bool(ModKey)> handler) {
    std::lock_guard lock(m_mutex);
    m_externalDoubleTapYieldHandler = std::move(handler);
}

bool HotkeyManager::yieldExternalDoubleTapIfNeeded(ModKey mod) {
    std::function<bool(ModKey)> handler;
    {
        std::lock_guard lock(m_mutex);
        handler = m_externalDoubleTapYieldHandler;
    }
    return handler ? handler(mod) : false;
}

void HotkeyManager::setContextualPinPasteHandler(std::function<bool()> handler) {
    std::lock_guard lock(m_mutex);
    m_contextualPinPasteHandler = std::move(handler);
}

bool HotkeyManager::tryInvokeContextualPinPaste() const {
    std::function<bool()> handler;
    {
        std::lock_guard lock(m_mutex);
        handler = m_contextualPinPasteHandler;
    }
    if (!handler) {
        return false;
    }
    try {
        return handler();
    } catch (const std::exception& e) {
        LOG_ERROR("[ContextualPinPaste] Handler exception: {}", e.what());
        return false;
    } catch (...) {
        LOG_ERROR("[ContextualPinPaste] Unknown handler exception");
        return false;
    }
}

std::string HotkeyManager::checkExternalDoubleTapConflictLocked(const HotkeyDef& def) const {
    if (!def.isDoubleTap() || !m_externalDoubleTapConflictChecker) {
        return {};
    }
    return m_externalDoubleTapConflictChecker(def.modifiers);
}

void HotkeyManager::initialize(HWND messageWindow) {
    m_hwnd = messageWindow;
    DWORD ownerThreadId = 0;
    if (messageWindow) ownerThreadId = GetWindowThreadProcessId(messageWindow, nullptr);
    if (ownerThreadId == 0) ownerThreadId = GetCurrentThreadId();
    m_ownerThreadId.store(ownerThreadId, std::memory_order_release);
    LOG_INFO("快捷键管理器已初始化");
}

void HotkeyManager::shutdown() {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "shutdown", [this]() { shutdown(); });
        return;
    }
    std::lock_guard lock(m_mutex);
    m_paused.store(false, std::memory_order_release);
    m_fullscreenSuspended.store(false, std::memory_order_release);
    m_fullscreenSuspendScope.store(static_cast<int>(FullscreenSuspendScope::None), std::memory_order_release);
    m_remoteSuspended.store(false, std::memory_order_release);
    m_captureModalSuspended.store(false, std::memory_order_release);
    m_captureTextEditingActive.store(false, std::memory_order_release);
    m_contextualPinPasteHandler = nullptr;
    {
        std::lock_guard targetLock(m_captureTextTargetMutex);
        m_activeCaptureTextTarget = {};
    }
    KeyboardHook::instance().setPaused(false);
    KeyboardHook::instance().setFullscreenSuspended(false);
    KeyboardHook::instance().setRemoteSuspended(false);
    for (const auto& [name, entry] : m_hotkeys) {
        if (entry.registered) {
            if (entry.useHook) {
                KeyboardHook::instance().unregisterHookHotkey(entry.id);
            } else if (m_hwnd) {
                UnregisterHotKey(m_hwnd, entry.id);
            }
        }
        LOG_DEBUG("注销快捷键: name={}, def={}", name, entry.def.toString());
    }
    m_hotkeys.clear();
    m_idToName.clear();
    m_disabledFeatureHotkeys.clear();
    m_fullscreenExemptHotkeys.clear();
    m_userFullscreenExemptHotkeys.clear();
    m_activeForegroundProcessLower.clear();
    m_hwnd = nullptr;
    m_ownerThreadId.store(0, std::memory_order_release);
    LOG_INFO("快捷键管理器已关闭, 所有快捷键已注销");
}

bool HotkeyManager::registerHotkey(const std::string& name, const HotkeyDef& def, HotkeyCallback callback, bool preferHook) {
    TraceId::Scope scope;
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        return dispatchToHotkeyThread<bool>(
            ownerThreadId, "registerHotkey", false,
            [this, name, def, callback = std::move(callback), preferHook]() mutable {
                return registerHotkey(name, def, std::move(callback), preferHook);
            });
    }
    std::lock_guard lock(m_mutex);

    // 0. 安全矩阵校验：严禁无修饰键的单字母、单数字、单标点符号以及系统硬保留键注册为全局热键
    if (!def.isSafe()) {
        LOG_WARN("拒绝注册不安全的全局快捷键: name={}, def={}", name, def.toString());
        return false;
    }
    if (classifySafety(def) == HotkeySafetyLevel::HardBlocked) {
        LOG_WARN("[HotkeyGuard] Rejected hard-blocked system shortcut during register: name={}, def={}",
                 name, def.toString());
        return false;
    }

    // 检查名称冲突
    if (m_hotkeys.contains(name)) {
        LOG_WARN("快捷键名称已存在, 将先注销旧绑定: name={}", name);
        if (m_hotkeys[name].registered) {
            if (m_hotkeys[name].useHook) {
                KeyboardHook::instance().unregisterHookHotkey(m_hotkeys[name].id);
            } else if (m_hwnd) {
                UnregisterHotKey(m_hwnd, m_hotkeys[name].id);
            }
        }
        m_idToName.erase(m_hotkeys[name].id);
        m_hotkeys.erase(name);
    }

    const bool featureEnabled = !m_disabledFeatureHotkeys.contains(name);

    int id = generateId();
    if (def.isEmpty()) {
        HotkeyEntry emptyEntry{};
        emptyEntry.id = id;
        emptyEntry.def = def;
        emptyEntry.name = name;
        emptyEntry.callback = std::move(callback);
        emptyEntry.featureEnabled = featureEnabled;
        emptyEntry.preferHook = preferHook;
        m_hotkeys.emplace(name, std::move(emptyEntry));
        LOG_INFO("快捷键已禁用: name={}", name);
        return true;
    }

    if (!featureEnabled) {
        HotkeyEntry disabledEntry{};
        disabledEntry.id = id;
        disabledEntry.def = def;
        disabledEntry.name = name;
        disabledEntry.callback = std::move(callback);
        disabledEntry.registered = false;
        disabledEntry.armed = true;
        disabledEntry.featureEnabled = false;
        disabledEntry.preferHook = preferHook;
        m_hotkeys.emplace(name, std::move(disabledEntry));
        LOG_INFO("Hotkey registered in feature-disabled state (deferred OS bind): name={}, def={}",
                 name, def.toString());
        return true;
    }

    const bool fsSuspend = shouldSuspendForFullscreenLocked(name, def);
    const bool captureModalSuspend =
        m_captureModalSuspended.load(std::memory_order_relaxed) &&
        shouldSuspendHotkeyDuringCaptureModal(
            "global", name, m_captureTextEditingActive.load(std::memory_order_relaxed));
    if (fsSuspend ||
        m_remoteSuspended.load(std::memory_order_relaxed) ||
        captureModalSuspend ||
        shouldSuspendForAppLocked(name)) {
        HotkeyEntry suspendedEntry{};
        suspendedEntry.id = id;
        suspendedEntry.def = def;
        suspendedEntry.name = name;
        suspendedEntry.callback = std::move(callback);
        suspendedEntry.registered = false;
        suspendedEntry.armed = true;
        suspendedEntry.preferHook = preferHook;
        suspendedEntry.suspendedByFullscreen = fsSuspend;
        suspendedEntry.suspendedByRemote = m_remoteSuspended.load(std::memory_order_relaxed);
        suspendedEntry.suspendedByCaptureModal = captureModalSuspend;
        suspendedEntry.suspendedByApp = shouldSuspendForAppLocked(name);
        m_hotkeys.emplace(name, std::move(suspendedEntry));
        return true;
    }

    if (m_paused.load(std::memory_order_relaxed)) {
        const bool forceHookForWin = (static_cast<UINT>(def.modifiers) & static_cast<UINT>(ModKey::Win)) != 0;
        bool canReg = (preferHook || isSystemReservedSpaceHotkey(def) || def.hasSideConstraint() || forceHookForWin) && !def.isDoubleTap();
        if (!canReg && !def.isDoubleTap() && m_hwnd && IsWindow(m_hwnd)) {
            UINT mods = static_cast<UINT>(def.modifiers) | MOD_NOREPEAT;
            if (RegisterHotKey(m_hwnd, id, mods, def.virtualKey) != FALSE) {
                UnregisterHotKey(m_hwnd, id);
                canReg = true;
            }
        }
        if (!canReg && canFallbackToHook(def)) {
            canReg = true;
        }
        HotkeyEntry pausedEntry{};
        pausedEntry.id = id;
        pausedEntry.def = def;
        pausedEntry.name = name;
        pausedEntry.callback = std::move(callback);
        pausedEntry.preferHook = preferHook;
        pausedEntry.suspendedByPause = canReg;
        m_hotkeys.emplace(name, std::move(pausedEntry));
        return canReg;
    }

    bool useHook = false;
    const bool registered = bindEntryOsHotkeyLocked(id, def, name, callback, preferHook, useHook);
    if (registered && useHook) {
        LOG_INFO("快捷键由底层键盘钩子引擎接管注册成功: name={}, def={}", name, def.toString());
    }

    HotkeyEntry entry{};
    entry.id = id;
    entry.def = def;
    entry.name = name;
    entry.callback = std::move(callback);
    entry.registered = registered;
    entry.armed = true;
    entry.conflict = !registered;
    entry.conflictType = registered ? "none" : "external";
    entry.conflictWith = registered
        ? std::string{}
        : UiI18n::trUtf8("已被第三方软件或系统快捷键占用", "Occupied by a third-party app or system shortcut");
    entry.useHook = useHook;
    entry.preferHook = preferHook;
    m_hotkeys[name] = std::move(entry);

    if (!registered) {
        DWORD err = GetLastError();
        if (err == ERROR_HOTKEY_ALREADY_REGISTERED) {
            LOG_WARN("Hotkey conflict (already occupied by another app): name={}, def={}, error={}",
                     name, def.toString(), err);
        } else {
            LOG_ERROR("注册快捷键失败: name={}, def={}, error={}", name, def.toString(), err);
        }
        return false;
    }

    m_idToName[id] = name;
    if (!useHook) {
        LOG_INFO("注册快捷键成功: name={}, def={}, id={}", name, def.toString(), id);
    }
    return true;
}

void HotkeyManager::unregisterHotkey(const std::string& name) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(ownerThreadId, "unregisterHotkey",
                               [this, name]() { unregisterHotkey(name); });
        return;
    }
    std::lock_guard lock(m_mutex);
    auto it = m_hotkeys.find(name);
    if (it == m_hotkeys.end()) {
        LOG_DEBUG("尝试注销不存在的快捷键: name={}", name);
        return;
    }
    if (it->second.registered) {
        if (it->second.useHook) {
            KeyboardHook::instance().unregisterHookHotkey(it->second.id);
        } else if (m_hwnd) {
            UnregisterHotKey(m_hwnd, it->second.id);
        }
    }
    m_idToName.erase(it->second.id);
    m_hotkeys.erase(it);
    LOG_INFO("已注销快捷键: name={}", name);
}

bool HotkeyManager::rebindHotkey(const std::string& name, const HotkeyDef& newDef) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        return dispatchToHotkeyThread<bool>(
            ownerThreadId, "rebindHotkey", false,
            [this, name, newDef]() { return rebindHotkey(name, newDef); });
    }
    if (newDef.isEmpty()) return clearHotkey(name);
    if (!newDef.isSafe()) {
        LOG_WARN("重绑定拒绝不安全的快捷键: name={}, def={}", name, newDef.toString());
        return false;
    }
    // 系统级硬保留红线：严禁覆盖 Win+L / Ctrl+Alt+Delete / Alt+Tab / Ctrl+Shift+Esc / Alt+F4
    if (classifySafety(newDef) == HotkeySafetyLevel::HardBlocked) {
        LOG_WARN("[HotkeyGuard] Rejected hard-blocked system shortcut during rebind: name={}, def={}",
                 name, newDef.toString());
        return false;
    }

    std::lock_guard lock(m_mutex);
    auto it = m_hotkeys.find(name);
    if (it == m_hotkeys.end()) {
        LOG_WARN("尝试重绑定不存在的快捷键: name={}", name);
        return false;
    }

    // 统一前置拦截内部重复绑定（彻底堵住 m_paused / useHook / armed=false / suspended 路径的静默双绑漏洞）
    if (const auto internalConflict = checkInternalConflictLocked(newDef, name);
        internalConflict.hasConflict) {
        LOG_WARN("[HotkeyGuard] Rejected duplicate internal hotkey binding: name={}, def={}, conflictWith={}",
                 name, newDef.toString(), internalConflict.conflictWith);
        return false;
    }

    const auto oldDef = it->second.def;
    const bool oldRegistered = it->second.registered;
    const bool oldUseHook = it->second.useHook;
    const bool oldSuspendedByPause = it->second.suspendedByPause;
    const bool armed = it->second.armed;
    const bool featureEnabled = it->second.featureEnabled;

    if (oldRegistered) {
        if (oldUseHook) {
            KeyboardHook::instance().unregisterHookHotkey(it->second.id);
        } else if (m_hwnd) {
            UnregisterHotKey(m_hwnd, it->second.id);
        }
        m_idToName.erase(it->second.id);
        it->second.registered = false;
        it->second.useHook = false;
    }

    if (!featureEnabled || !armed) {
        it->second.def = newDef;
        it->second.registered = false;
        it->second.useHook = false;
        it->second.suspendedByFullscreen = false;
        it->second.suspendedByRemote = false;
        it->second.suspendedByPause = false;
        it->second.suspendedByApp = false;
        it->second.suspendedByCaptureModal = false;
        LOG_INFO("Hotkey rebound without OS bind (featureEnabled={}, armed={}): name={}, {} -> {}",
                 featureEnabled, armed, name, oldDef.toString(), newDef.toString());
        return true;
    }

    const bool fsSuspend = shouldSuspendForFullscreenLocked(name, newDef);
    if (fsSuspend ||
        m_remoteSuspended.load(std::memory_order_relaxed) ||
        shouldSuspendForCaptureModalLocked(it->second) ||
        shouldSuspendForAppLocked(name)) {
        it->second.def = newDef;
        it->second.registered = false;
        it->second.useHook = false;
        it->second.suspendedByFullscreen = fsSuspend;
        it->second.suspendedByRemote = m_remoteSuspended.load(std::memory_order_relaxed);
        it->second.suspendedByCaptureModal = shouldSuspendForCaptureModalLocked(it->second);
        it->second.suspendedByApp = shouldSuspendForAppLocked(name);
        it->second.suspendedByPause = false;
        LOG_INFO("快捷键重绑定成功: name={}, {} → {}", name, oldDef.toString(), newDef.toString());
        return true;
    }

    if (m_paused.load(std::memory_order_relaxed)) {
        const bool forceHookForWin = (static_cast<UINT>(newDef.modifiers) & static_cast<UINT>(ModKey::Win)) != 0;
        bool canReg = (it->second.preferHook || isSystemReservedSpaceHotkey(newDef) || newDef.hasSideConstraint() || forceHookForWin) && !newDef.isDoubleTap();
        if (!canReg && !newDef.isDoubleTap() && m_hwnd && IsWindow(m_hwnd)) {
            UINT mods = static_cast<UINT>(newDef.modifiers) | MOD_NOREPEAT;
            if (RegisterHotKey(m_hwnd, it->second.id, mods, newDef.virtualKey) != FALSE) {
                UnregisterHotKey(m_hwnd, it->second.id);
                canReg = true;
            }
        }
        if (!canReg && canFallbackToHook(newDef)) {
            canReg = true;
        }
        if (!canReg) {
            LOG_ERROR("重绑定快捷键失败: name={}, newDef={}", name, newDef.toString());
            it->second.suspendedByPause = (oldSuspendedByPause || oldRegistered) && !oldDef.isEmpty();
            return false;
        }
        LOG_INFO("快捷键重绑定成功: name={}, {} → {}", name, oldDef.toString(), newDef.toString());
        it->second.def = newDef;
        it->second.registered = false;
        it->second.useHook = false;
        it->second.suspendedByFullscreen = false;
        it->second.suspendedByPause = true;
        return true;
    }

    // 注册新的
    bool useHook = false;
    const bool registered = bindEntryOsHotkeyLocked(
        it->second.id, newDef, name, it->second.callback, it->second.preferHook, useHook);
    if (registered && useHook) {
        LOG_INFO("快捷键由底层键盘钩子引擎接管重绑定成功: name={}, def={}", name, newDef.toString());
    }

    if (!registered) {
        LOG_ERROR("重绑定快捷键失败: name={}, newDef={}", name, newDef.toString());
        it->second.registered = false;
        it->second.useHook = false;
        // 回滚旧绑定
        if (oldRegistered && !oldDef.isEmpty()) {
            if (oldUseHook) {
                const bool oldAllowFs = !shouldSuspendForFullscreenLocked(name, oldDef);
                KeyboardHook::instance().registerHookHotkey(
                    it->second.id, oldDef, name, it->second.callback, /*highPriority=*/false, oldAllowFs);
                KeyboardHook::instance().install();
                it->second.registered = true;
                it->second.useHook = true;
                m_idToName[it->second.id] = name;
            } else if (m_hwnd) {
                UINT oldMods = static_cast<UINT>(oldDef.modifiers) | MOD_NOREPEAT;
                if (RegisterHotKey(m_hwnd, it->second.id, oldMods, oldDef.virtualKey)) {
                    it->second.registered = true;
                    it->second.useHook = false;
                    m_idToName[it->second.id] = name;
                }
            }
        }
        return false;
    }

    LOG_INFO("快捷键重绑定成功: name={}, {} → {}", name, oldDef.toString(), newDef.toString());
    it->second.def = newDef;
    it->second.registered = true;
    it->second.useHook = useHook;
    it->second.suspendedByFullscreen = false;
    it->second.suspendedByRemote = false;
    it->second.suspendedByPause = false;
    it->second.suspendedByCaptureModal = false;
    m_idToName[it->second.id] = name;
    return true;
}

bool HotkeyManager::clearHotkey(const std::string& name) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        return dispatchToHotkeyThread<bool>(
            ownerThreadId, "clearHotkey", false,
            [this, name]() { return clearHotkey(name); });
    }
    std::lock_guard lock(m_mutex);
    auto it = m_hotkeys.find(name);
    if (it == m_hotkeys.end()) return false;
    if (it->second.registered) {
        if (it->second.useHook) {
            KeyboardHook::instance().unregisterHookHotkey(it->second.id);
        } else if (m_hwnd) {
            UnregisterHotKey(m_hwnd, it->second.id);
        }
    }
    m_idToName.erase(it->second.id);
    it->second.def = {};
    it->second.registered = false;
    it->second.useHook = false;
    it->second.suspendedByFullscreen = false;
    it->second.suspendedByRemote = false;
    it->second.suspendedByPause = false;
    it->second.suspendedByApp = false;
    it->second.suspendedByCaptureModal = false;
    LOG_INFO("快捷键已禁用: name={}", name);
    return true;
}

bool HotkeyManager::setHotkeyArmed(const std::string& name, bool armed) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        return dispatchToHotkeyThread<bool>(
            ownerThreadId, "setHotkeyArmed", false,
            [this, name, armed]() { return setHotkeyArmed(name, armed); });
    }
    std::lock_guard lock(m_mutex);
    auto it = m_hotkeys.find(name);
    if (it == m_hotkeys.end()) {
        LOG_WARN("尝试武装不存在的快捷键: name={}", name);
        return false;
    }

    it->second.armed = armed;
    if (it->second.def.isEmpty()) {
        it->second.registered = false;
        it->second.useHook = false;
        it->second.suspendedByFullscreen = false;
        it->second.suspendedByRemote = false;
        it->second.suspendedByPause = false;
        it->second.suspendedByCaptureModal = false;
        return true;
    }

    if (!armed || !it->second.featureEnabled) {
        it->second.suspendedByFullscreen = false;
        it->second.suspendedByRemote = false;
        it->second.suspendedByPause = false;
        it->second.suspendedByApp = false;
        it->second.suspendedByCaptureModal = false;
        if (it->second.registered) {
            if (it->second.useHook) {
                KeyboardHook::instance().unregisterHookHotkey(it->second.id);
            } else if (m_hwnd) {
                UnregisterHotKey(m_hwnd, it->second.id);
            }
            m_idToName.erase(it->second.id);
            it->second.registered = false;
            it->second.useHook = false;
            LOG_INFO("快捷键已卸下，交还给前台应用: name={}, def={}", name, it->second.def.toString());
        }
        return true;
    }

    const bool fsSuspend = shouldSuspendForFullscreenLocked(name, it->second.def);
    if (fsSuspend ||
        m_remoteSuspended.load(std::memory_order_relaxed) ||
        shouldSuspendForCaptureModalLocked(it->second) ||
        shouldSuspendForAppLocked(name)) {
        it->second.suspendedByFullscreen = fsSuspend;
        it->second.suspendedByRemote = m_remoteSuspended.load(std::memory_order_relaxed);
        it->second.suspendedByCaptureModal = shouldSuspendForCaptureModalLocked(it->second);
        it->second.suspendedByApp = shouldSuspendForAppLocked(name);
        it->second.suspendedByPause = false;
        return true;
    }

    if (m_paused.load(std::memory_order_relaxed)) {
        it->second.suspendedByPause = true;
        return true;
    }

    if (it->second.registered) return true;

    bool useHook = false;
    const bool ok = bindEntryOsHotkeyLocked(
        it->second.id, it->second.def, name, it->second.callback, it->second.preferHook, useHook);

    it->second.registered = ok;
    it->second.useHook = useHook;
    it->second.suspendedByFullscreen = false;
    it->second.suspendedByRemote = false;
    it->second.suspendedByPause = false;
    if (ok) {
        m_idToName[it->second.id] = name;
        LOG_INFO("快捷键已重新占用: name={}, def={}", name, it->second.def.toString());
    } else {
        LOG_ERROR("重新占用快捷键失败: name={}, def={}, error={}",
                  name, it->second.def.toString(), GetLastError());
    }
    return ok;
}

bool HotkeyManager::applyHotkeyFeatureEnabledLocked(const std::string& name, bool enabled) {
    if (enabled) {
        m_disabledFeatureHotkeys.erase(name);
    } else {
        m_disabledFeatureHotkeys.insert(name);
    }

    auto it = m_hotkeys.find(name);
    if (it == m_hotkeys.end()) {
        return false;
    }

    auto& entry = it->second;
    if (entry.featureEnabled == enabled) {
        return true;
    }
    entry.featureEnabled = enabled;

    if (!enabled) {
        entry.suspendedByFullscreen = false;
        entry.suspendedByRemote = false;
        entry.suspendedByPause = false;
        entry.suspendedByApp = false;
        entry.suspendedByCaptureModal = false;
        if (entry.registered) {
            if (entry.useHook) {
                KeyboardHook::instance().unregisterHookHotkey(entry.id);
            } else if (m_hwnd) {
                UnregisterHotKey(m_hwnd, entry.id);
            }
            m_idToName.erase(entry.id);
            entry.registered = false;
            entry.useHook = false;
            LOG_INFO("[HotkeyFeatureSync] Unbound OS hotkey while feature disabled: name={}, def={}",
                     name, entry.def.toString());
        }
        return true;
    }

    // 主功能恢复开启：若为空键或当前处于会话外未武装状态，仅恢复一览表可见性不强占 OS 热键
    if (!entry.armed || entry.def.isEmpty()) {
        entry.registered = false;
        entry.useHook = false;
        entry.suspendedByFullscreen = false;
        entry.suspendedByRemote = false;
        entry.suspendedByPause = false;
        entry.suspendedByApp = false;
        entry.suspendedByCaptureModal = false;
        return true;
    }

    const bool fsSuspend = shouldSuspendForFullscreenLocked(name, entry.def);
    if (fsSuspend ||
        m_remoteSuspended.load(std::memory_order_relaxed) ||
        shouldSuspendForCaptureModalLocked(entry) ||
        shouldSuspendForAppLocked(name)) {
        entry.suspendedByFullscreen = fsSuspend;
        entry.suspendedByRemote = m_remoteSuspended.load(std::memory_order_relaxed);
        entry.suspendedByCaptureModal = shouldSuspendForCaptureModalLocked(entry);
        entry.suspendedByApp = shouldSuspendForAppLocked(name);
        entry.suspendedByPause = false;
        return true;
    }

    if (m_paused.load(std::memory_order_relaxed)) {
        entry.suspendedByPause = true;
        return true;
    }

    if (entry.registered) {
        return true;
    }

    bool useHook = false;
    const bool ok = bindEntryOsHotkeyLocked(
        entry.id, entry.def, name, entry.callback, entry.preferHook, useHook);
    entry.registered = ok;
    entry.useHook = useHook;
    entry.suspendedByFullscreen = false;
    entry.suspendedByRemote = false;
    entry.suspendedByPause = false;
    entry.suspendedByApp = false;
    if (ok) {
        m_idToName[entry.id] = name;
        LOG_INFO("[HotkeyFeatureSync] Restored OS hotkey after feature re-enabled: name={}, def={}",
                 name, entry.def.toString());
    } else {
        LOG_WARN("[HotkeyFeatureSync] Failed to rebind OS hotkey after feature re-enabled: name={}, def={}, err={}",
                 name, entry.def.toString(), GetLastError());
    }
    return ok;
}

bool HotkeyManager::setHotkeyFeatureEnabled(const std::string& name, bool enabled) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        return dispatchToHotkeyThread<bool>(
            ownerThreadId, "setHotkeyFeatureEnabled", false,
            [this, name, enabled]() { return setHotkeyFeatureEnabled(name, enabled); });
    }
    std::lock_guard lock(m_mutex);
    return applyHotkeyFeatureEnabledLocked(name, enabled);
}

void HotkeyManager::setHotkeysFeatureEnabled(const std::vector<std::string>& names, bool enabled) {
    if (names.empty()) {
        return;
    }
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        dispatchToHotkeyThread(
            ownerThreadId, "setHotkeysFeatureEnabled",
            [this, names, enabled]() { setHotkeysFeatureEnabled(names, enabled); });
        return;
    }
    std::lock_guard lock(m_mutex);
    for (const auto& name : names) {
        (void)applyHotkeyFeatureEnabledLocked(name, enabled);
    }
}

bool HotkeyManager::isHotkeyFeatureEnabled(const std::string& name) const {
    std::lock_guard lock(m_mutex);
    if (const auto it = m_hotkeys.find(name); it != m_hotkeys.end()) {
        return it->second.featureEnabled;
    }
    return !m_disabledFeatureHotkeys.contains(name);
}

bool HotkeyManager::setHotkeyScope(const std::string& name, const std::string& scope) {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        return dispatchToHotkeyThread<bool>(
            ownerThreadId, "setHotkeyScope", false,
            [this, name, scope]() { return setHotkeyScope(name, scope); });
    }
    std::lock_guard lock(m_mutex);
    auto it = m_hotkeys.find(name);
    if (it == m_hotkeys.end()) {
        return false;
    }
    it->second.scope = scope.empty() ? std::string("global") : scope;
    // 若在截图模态期间动态调整作用域为 recording（不挂起）或 global（需挂起），立即同步绑定态
    if (m_captureModalSuspended.load(std::memory_order_relaxed) &&
        it->second.featureEnabled && it->second.armed && !it->second.def.isEmpty()) {
        const bool wantSuspend = shouldSuspendForCaptureModalLocked(it->second);
        if (wantSuspend && !it->second.suspendedByCaptureModal) {
            if (it->second.registered) {
                if (it->second.useHook) {
                    KeyboardHook::instance().unregisterHookHotkey(it->second.id);
                } else if (m_hwnd) {
                    UnregisterHotKey(m_hwnd, it->second.id);
                }
                m_idToName.erase(it->second.id);
                it->second.registered = false;
                it->second.useHook = false;
            }
            it->second.suspendedByCaptureModal = true;
        } else if (!wantSuspend && it->second.suspendedByCaptureModal) {
            it->second.suspendedByCaptureModal = false;
            if (!m_paused.load(std::memory_order_relaxed) &&
                !shouldSuspendForFullscreenLocked(name, it->second.def) &&
                !m_remoteSuspended.load(std::memory_order_relaxed) &&
                !it->second.suspendedByApp && !it->second.registered) {
                bool useHook = false;
                const bool ok = bindEntryOsHotkeyLocked(
                    it->second.id, it->second.def, name, it->second.callback, it->second.preferHook, useHook);
                it->second.registered = ok;
                it->second.useHook = useHook;
                if (ok) {
                    m_idToName[it->second.id] = name;
                }
            }
        }
    }
    return true;
}

bool HotkeyManager::isConflict(const HotkeyDef& def) const {
    std::lock_guard lock(m_mutex);
    for (const auto& [name, entry] : m_hotkeys) {
        if (!entry.featureEnabled) {
            continue;
        }
        if ((entry.registered || entry.suspendedByFullscreen || entry.suspendedByRemote ||
             entry.suspendedByPause || entry.suspendedByApp || entry.suspendedByCaptureModal) &&
            !def.isEmpty() && entry.def == def) {
            return true;
        }
    }
    return false;
}

HotkeyConflictInfo HotkeyManager::checkInternalConflictLocked(
    const HotkeyDef& def,
    const std::string& currentName) const {
    for (const auto& [name, entry] : m_hotkeys) {
        if (!entry.featureEnabled) {
            continue;
        }
        if (name != currentName && !entry.def.isEmpty() && entry.def == def) {
            return {true, "internal", UiI18n::trFmtUtf8("与 [{0}] 冲突", "Conflicts with [{0}]", {name})};
        }
    }
    if (const std::string extOwner = checkExternalDoubleTapConflictLocked(def); !extOwner.empty()) {
        return {true, "internal", UiI18n::trFmtUtf8("与 [{0}] 冲突", "Conflicts with [{0}]", {extOwner})};
    }
    return {false, "none", ""};
}

HotkeyConflictInfo HotkeyManager::checkConflict(const HotkeyDef& def, const std::string& currentName) const {
    const DWORD ownerThreadId = m_ownerThreadId.load(std::memory_order_acquire);
    if (isForeignHotkeyThread(ownerThreadId)) {
        return dispatchToHotkeyThread<HotkeyConflictInfo>(
            ownerThreadId, "checkConflict",
            HotkeyConflictInfo{true, "unavailable", UiI18n::trUtf8("无法在窗口线程检查快捷键冲突", "Unable to check shortcut conflict on the window thread")},
            [this, def, currentName]() { return checkConflict(def, currentName); });
    }
    if (def.isEmpty()) {
        return {false, "none", ""};
    }

    if (!def.isSafe()) {
        return {true, "unsafe", UiI18n::trUtf8("字母与符号键请搭配 Ctrl、Alt 或 Win 使用", "Letter and symbol keys must be combined with Ctrl, Alt, or Win")};
    }
    if (classifySafety(def) == HotkeySafetyLevel::HardBlocked) {
        return {true, "unsafe", describeHardBlockedHotkey(def)};
    }

    std::lock_guard lock(m_mutex);

    // 1. 优先检查内部插件与功能冲突（已关闭的主功能热键不参与内部冲突判定）
    bool currentIsScopedUnarmed = false;
    if (const auto selfIt = m_hotkeys.find(currentName); selfIt != m_hotkeys.end()) {
        currentIsScopedUnarmed = !selfIt->second.armed || !selfIt->second.featureEnabled;
    }
    if (const auto internalConflict = checkInternalConflictLocked(def, currentName);
        internalConflict.hasConflict) {
        return internalConflict;
    }

    // 场景按需热键（如文件对话框前台热键、录屏期间热键）平时不占用全局系统热键，无需用全局探针误报外部冲突
    if (currentIsScopedUnarmed) {
        return {false, "none", ""};
    }

    // 2. 针对系统保留特殊键（单功能键 F1~F24、Alt+Space、Win+* 等），底层键盘钩子合法兜底，不误报外部冲突
    if (canFallbackToHook(def)) {
        return {false, "none", ""};
    }

    // 3. 检查系统/第三方外部软件冲突 (通过试探性注册探针)
    if (m_hwnd && IsWindow(m_hwnd)) {
        UINT mods = static_cast<UINT>(def.modifiers) | MOD_NOREPEAT;
        constexpr int PROBE_HOTKEY_ID = 0xBEEF;
        if (!RegisterHotKey(m_hwnd, PROBE_HOTKEY_ID, mods, def.virtualKey)) {
            DWORD err = GetLastError();
            if (err == ERROR_HOTKEY_ALREADY_REGISTERED) {
                return {true, "external", UiI18n::trUtf8("已被第三方应用程序或系统快捷键占用", "Occupied by a third-party app or system shortcut")};
            }
        } else {
            UnregisterHotKey(m_hwnd, PROBE_HOTKEY_ID);
        }
    }

    return {false, "none", ""};
}

void HotkeyManager::handleHotkeyMessage(WPARAM wParam) {
    if (m_paused.load(std::memory_order_relaxed) ||
        m_remoteSuspended.load(std::memory_order_relaxed)) {
        LOG_DEBUG("快捷键已暂停触发 (录制模式中)");
        return;
    }
    int id = static_cast<int>(wParam);
    std::string name;
    HotkeyDef def;
    HotkeyCallback callback;

    {
        std::lock_guard lock(m_mutex);
        auto it = m_idToName.find(id);
        if (it == m_idToName.end()) return;

        name = it->second;
        auto entryIt = m_hotkeys.find(name);
        if (entryIt == m_hotkeys.end()) return;
        if (!entryIt->second.featureEnabled || entryIt->second.suspendedByFullscreen ||
            entryIt->second.suspendedByApp || entryIt->second.suspendedByCaptureModal) return;

        def = entryIt->second.def;
        callback = entryIt->second.callback;
    }

    // Issue #153 防线 1：RegisterHotKey(WM_HOTKEY) 触发含 Alt（非 Win）热键（如 Alt+V）后，
    // 当用户松开 Alt 时，Chrome/Edge/Electron/Office 会将未伴随其他窗内键的 Alt 抬起判定为
    // 激活顶部三点菜单栏并强行劫走 <textarea> 焦点；立即注入 0xFC (VK_NONAME) 中和脉冲彻底阻断。
    const UINT effectiveMods = static_cast<UINT>(def.modifiers) & ~(static_cast<UINT>(MOD_NOREPEAT));
    if ((effectiveMods & static_cast<UINT>(MOD_ALT)) != 0 &&
        (effectiveMods & static_cast<UINT>(MOD_WIN)) == 0) {
        KeyboardHook::suppressAltMenuActivation();
    }

    LOG_DEBUG("快捷键触发: name={}", name);

    if (callback) {
        TraceId::Scope scope;
        try {
            callback();
        } catch (const std::exception& e) {
            LOG_ERROR("快捷键回调异常: name={}, error={}", name, e.what());
        } catch (...) {
            LOG_ERROR("Hotkey callback threw unknown exception: name={}", name);
        }
    }
}

std::vector<HotkeyEntry> HotkeyManager::getAllHotkeys() const {
    std::lock_guard lock(m_mutex);
    std::vector<HotkeyEntry> result;
    result.reserve(m_hotkeys.size());

    // 统计各启用中功能快捷键出现的次数以判断内部冲突（已关闭的主功能热键不参与展示与冲突判定）
    std::unordered_map<std::string, std::vector<std::string>> keyUsage;
    for (const auto& [name, entry] : m_hotkeys) {
        if (entry.featureEnabled && !entry.def.isEmpty()) {
            keyUsage[entry.def.toString()].push_back(name);
        }
    }

    for (const auto& [name, entry] : m_hotkeys) {
        if (!entry.featureEnabled) {
            continue;
        }
        HotkeyEntry item = entry;
        item.userFullscreenExempt = m_userFullscreenExemptHotkeys.contains(name);
        item.fullscreenExempt = item.userFullscreenExempt || m_fullscreenExemptHotkeys.contains(name);
        if (const auto exIt = m_perHotkeyExcludedApps.find(name); exIt != m_perHotkeyExcludedApps.end()) {
            item.excludedApps = exIt->second;
        }
        if (item.suspendedByFullscreen || item.suspendedByRemote || item.suspendedByPause ||
            item.suspendedByApp || item.suspendedByCaptureModal) {
            item.registered = true;
        }
        if (item.def.isEmpty()) {
            item.conflict = false;
            item.conflictType = "none";
            item.conflictWith = "";
        } else {
            const auto& users = keyUsage[item.def.toString()];
            const std::string extDoubleTapOwner = checkExternalDoubleTapConflictLocked(item.def);
            if (users.size() > 1 || !extDoubleTapOwner.empty()) {
                // 内部冲突 (多个插件或内置双击触发绑定了同一热键)
                item.conflict = true;
                item.conflictType = "internal";
                std::string others;
                for (const auto& u : users) {
                    if (u != name) {
                        if (!others.empty()) others += ", ";
                        others += u;
                    }
                }
                if (!extDoubleTapOwner.empty()) {
                    if (!others.empty()) others += ", ";
                    others += extDoubleTapOwner;
                }
                item.conflictWith = UiI18n::trFmtUtf8("与插件/功能 [{0}] 冲突", "Conflicts with plugin/feature [{0}]", {others});
            } else if (!item.suspendedByFullscreen && !item.suspendedByRemote &&
                       !item.suspendedByPause && !item.suspendedByApp &&
                       !item.suspendedByCaptureModal &&
                       hotkeyLooksExternallyConflicted(
                           !item.def.isEmpty(), item.armed, item.registered)) {
                // 外部冲突 (被其它第三方软件占用)
                item.conflict = true;
                item.conflictType = "external";
                item.conflictWith = UiI18n::trUtf8("已被第三方软件或系统快捷键占用", "Occupied by a third-party app or system shortcut");
            } else {
                item.conflict = false;
                item.conflictType = "none";
                item.conflictWith = "";
            }
        }
        result.push_back(item);
    }
    return result;
}

std::optional<HotkeyDef> HotkeyManager::getHotkeyDef(const std::string& name) const {
    std::lock_guard lock(m_mutex);
    const auto it = m_hotkeys.find(name);
    if (it == m_hotkeys.end() || !it->second.featureEnabled) {
        return std::nullopt;
    }
    return it->second.def;
}

std::string HotkeyManager::resolveHotkeyDisplayString(const std::string& name,
                                                      const std::string& defaultFallback) const {
    {
        std::lock_guard lock(m_mutex);
        if (const auto it = m_hotkeys.find(name); it != m_hotkeys.end()) {
            if (!it->second.featureEnabled || it->second.def.isEmpty()) {
                return {};
            }
            return it->second.def.toString();
        }
    }
    const std::string configured = ConfigManager::instance().get<std::string>(
        "/hotkeys/" + name, defaultFallback);
    if (configured.empty()) {
        return {};
    }
    if (const auto parsed = HotkeyDef::fromString(configured); parsed.has_value()) {
        return parsed->toString();
    }
    return defaultFallback;
}

int HotkeyManager::generateId() {
    int id = m_nextId.fetch_add(1);
    if (id == 0xBEEF) {
        id = m_nextId.fetch_add(1);
    }
    return id;
}

}  // namespace tools3000::core
