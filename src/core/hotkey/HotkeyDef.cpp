// ─────────────────────────────────────────────────────────────────────────────
// HotkeyDef.cpp — 热键定义解析、格式化与安全策略判定实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/HotkeyPolicy.h"

#include <algorithm>
#include <cctype>
#include <format>
#include <string>
#include <string_view>
#include <unordered_map>

namespace tools3000::core {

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

bool HotkeyDef::isSafe(bool allowDangerousCommon) const noexcept {
    if (doubleTap) {
        return isDoubleTap();
    }
    return isSafeHotkeyChord(static_cast<UINT>(modifiers), virtualKey, false, allowDangerousCommon);
}

bool HotkeyDef::isPermittedByPolicy(bool allowDangerousCommon) const noexcept {
    if (!isSafe(allowDangerousCommon)) {
        return false;
    }
    const HotkeySafetyLevel level = safetyLevel();
    if (level == HotkeySafetyLevel::HardBlocked) {
        return false;
    }
    if (level == HotkeySafetyLevel::DangerousCommon && !allowDangerousCommon) {
        return false;
    }
    return true;
}

HotkeySafetyLevel HotkeyDef::safetyLevel() const noexcept {
    return classifyHotkeySafety(static_cast<UINT>(modifiers), virtualKey, isDoubleTap());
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
    if (virtualKey == 0 || !isValidHotkeyMainVirtualKey(virtualKey)) return {};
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
            pos++;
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

    // 4. 十六进制 0xXX 形式（严格拒绝所有 Windows 保留/未分配虚键与非完整十六进制串，如 0xE8 / 0xFC / 0xFF）
    if (s.starts_with("0x") || s.starts_with("0X")) {
        try {
            const std::string hexPart = s.substr(2);
            if (hexPart.empty()) return std::nullopt;
            size_t parsedChars = 0;
            const auto value = std::stoul(hexPart, &parsedChars, 16);
            if (parsedChars != hexPart.size()) return std::nullopt;
            if (value == 0 || value > 0xFF || !isValidHotkeyMainVirtualKey(static_cast<UINT>(value))) {
                return std::nullopt;
            }
            def.virtualKey = static_cast<UINT>(value);
            return def;
        } catch (...) {
            return std::nullopt;
        }
    }

    return std::nullopt;
}

}  // namespace tools3000::core
