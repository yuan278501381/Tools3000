#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// KeyboardRemapperHelpers.h — 键盘映射无状态剪贴板快照、键名解析、宏与模板辅助 SSOT
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_KEYBOARD_REMAPPER_HELPERS_H
#define TOOLS3000_KEYBOARD_REMAPPER_HELPERS_H

#include "keyboard_remapper/KeyboardRemapper.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cctype>
#include <cstdio>
#include <cstring>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::keyboard_remapper::detail {

inline constexpr size_t kMaxClipboardSnapshotBytes = 8u * 1024u * 1024u;

struct RemapperClipboardSlot {
    UINT format = 0;
    std::vector<uint8_t> bytes;
};

inline std::string trimAsciiHelper(std::string_view sv) {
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

inline std::string toLowerAsciiHelper(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (unsigned char c : sv) {
        out.push_back(static_cast<char>(std::tolower(c)));
    }
    return out;
}

constexpr int kRemapperClipboardReadRetries = 12;
constexpr int kRemapperClipboardWriteRetries = 16;
constexpr DWORD kRemapperClipboardRetryDelayMs = 10;

/// 捕获常见剪贴板数据格式快照（仅保存可通过 GlobalLock 复制的全局内存格式，用于多行文本无损粘贴）
inline bool captureClipboardSnapshot(std::vector<RemapperClipboardSlot>& outSlots) noexcept {
    outSlots.clear();
    bool opened = false;
    for (int attempt = 0; attempt < kRemapperClipboardReadRetries; ++attempt) {
        if (OpenClipboard(nullptr)) {
            opened = true;
            break;
        }
        Sleep(kRemapperClipboardRetryDelayMs);
    }
    if (!opened) {
        return false;
    }
    size_t totalBytes = 0;
    UINT fmt = 0;
    while ((fmt = EnumClipboardFormats(fmt)) != 0) {
        if (fmt == CF_BITMAP || fmt == CF_PALETTE || fmt == CF_METAFILEPICT ||
            fmt == CF_ENHMETAFILE || fmt == CF_OWNERDISPLAY || fmt == CF_DSPBITMAP ||
            fmt == CF_DSPMETAFILEPICT || fmt == CF_DSPENHMETAFILE) {
            continue;
        }
        HANDLE hData = GetClipboardData(fmt);
        if (!hData) continue;
        const SIZE_T sz = GlobalSize(hData);
        if (sz == 0 || sz > kMaxClipboardSnapshotBytes || totalBytes + sz > kMaxClipboardSnapshotBytes) {
            continue;
        }
        if (const void* ptr = GlobalLock(hData)) {
            RemapperClipboardSlot slot;
            slot.format = fmt;
            slot.bytes.resize(sz);
            std::memcpy(slot.bytes.data(), ptr, sz);
            GlobalUnlock(hData);
            totalBytes += sz;
            outSlots.push_back(std::move(slot));
        }
    }
    CloseClipboard();
    return true;
}

inline bool writeUtf16ToClipboardWithRetry(const std::wstring& wtext) noexcept {
    HWND owner = CreateWindowExW(
        0, L"STATIC", L"Tools3000 Remapper Clipboard Owner", 0,
        0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    struct OwnerGuard {
        HWND hwnd;
        ~OwnerGuard() { if (hwnd) DestroyWindow(hwnd); }
    } ownerGuard{owner};

    for (int attempt = 0; attempt < kRemapperClipboardWriteRetries; ++attempt) {
        if (OpenClipboard(owner)) {
            bool ok = false;
            if (EmptyClipboard()) {
                const SIZE_T bytes = (wtext.size() + 1) * sizeof(wchar_t);
                HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, bytes);
                if (hMem) {
                    if (void* dst = GlobalLock(hMem)) {
                        std::memcpy(dst, wtext.c_str(), bytes);
                        GlobalUnlock(hMem);
                        if (SetClipboardData(CF_UNICODETEXT, hMem)) {
                            ok = true;
                        } else {
                            GlobalFree(hMem);
                        }
                    } else {
                        GlobalFree(hMem);
                    }
                }
            }
            CloseClipboard();
            if (ok) return true;
        }
        Sleep(kRemapperClipboardRetryDelayMs);
    }
    return false;
}

inline void restoreClipboardSnapshot(const std::vector<RemapperClipboardSlot>& slots) noexcept {
    HWND owner = CreateWindowExW(
        0, L"STATIC", L"Tools3000 Remapper Clipboard Owner", 0,
        0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    struct OwnerGuard {
        HWND hwnd;
        ~OwnerGuard() { if (hwnd) DestroyWindow(hwnd); }
    } ownerGuard{owner};

    for (int attempt = 0; attempt < kRemapperClipboardWriteRetries; ++attempt) {
        if (OpenClipboard(owner)) {
            if (EmptyClipboard()) {
                for (const auto& slot : slots) {
                    if (slot.bytes.empty()) continue;
                    HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, slot.bytes.size());
                    if (!hMem) continue;
                    if (void* dst = GlobalLock(hMem)) {
                        std::memcpy(dst, slot.bytes.data(), slot.bytes.size());
                        GlobalUnlock(hMem);
                        if (!SetClipboardData(slot.format, hMem)) {
                            GlobalFree(hMem);
                        }
                    } else {
                        GlobalFree(hMem);
                    }
                }
            }
            CloseClipboard();
            return;
        }
        Sleep(kRemapperClipboardRetryDelayMs);
    }
}

inline std::wstring normalizeNewlinesToLfW(const std::wstring& raw) {
    std::wstring out;
    out.reserve(raw.size());
    for (size_t i = 0; i < raw.size(); ++i) {
        if (raw[i] == L'\r') {
            if (i + 1 < raw.size() && raw[i + 1] == L'\n') ++i;
            out.push_back(L'\n');
        } else {
            out.push_back(raw[i]);
        }
    }
    return out;
}

inline std::wstring normalizeNewlinesToCrLfW(const std::wstring& lfText) {
    std::wstring out;
    out.reserve(lfText.size() + 16);
    for (wchar_t wc : lfText) {
        if (wc == L'\n') {
            out.push_back(L'\r');
            out.push_back(L'\n');
        } else {
            out.push_back(wc);
        }
    }
    return out;
}

inline uint32_t parseKeyNameToVkImpl(const std::string& keyName) {
    const std::string s = toLowerAsciiHelper(trimAsciiHelper(keyName));
    if (s.empty()) return 0;

    if (s.size() == 1) {
        const unsigned char ch = static_cast<unsigned char>(s[0]);
        if (ch >= 'a' && ch <= 'z') return static_cast<uint32_t>('A' + (ch - 'a'));
        if (ch >= '0' && ch <= '9') return static_cast<uint32_t>(ch);
        switch (ch) {
            case ';': return VK_OEM_1;
            case '=': return VK_OEM_PLUS;
            case ',': return VK_OEM_COMMA;
            case '-': return VK_OEM_MINUS;
            case '.': return VK_OEM_PERIOD;
            case '/': return VK_OEM_2;
            case '`': return VK_OEM_3;
            case '[': return VK_OEM_4;
            case '\\': return VK_OEM_5;
            case ']': return VK_OEM_6;
            case '\'': return VK_OEM_7;
            default: return 0;
        }
    }

    if (s == "up" || s == "arrowup") return VK_UP;
    if (s == "down" || s == "arrowdown") return VK_DOWN;
    if (s == "left" || s == "arrowleft") return VK_LEFT;
    if (s == "right" || s == "arrowright") return VK_RIGHT;
    if (s == "home") return VK_HOME;
    if (s == "end") return VK_END;
    if (s == "pageup" || s == "pgup" || s == "prior") return VK_PRIOR;
    if (s == "pagedown" || s == "pgdn" || s == "next") return VK_NEXT;
    if (s == "backspace" || s == "back" || s == "bs") return VK_BACK;
    if (s == "delete" || s == "del") return VK_DELETE;
    if (s == "insert" || s == "ins") return VK_INSERT;
    if (s == "enter" || s == "return") return VK_RETURN;
    if (s == "escape" || s == "esc") return VK_ESCAPE;
    if (s == "tab") return VK_TAB;
    if (s == "space" || s == "spacebar") return VK_SPACE;
    if (s == "capslock" || s == "caps") return VK_CAPITAL;
    if (s == "printscreen" || s == "prtsc" || s == "snapshot") return VK_SNAPSHOT;
    if (s == "scrolllock" || s == "scroll") return VK_SCROLL;
    if (s == "numlock") return VK_NUMLOCK;
    if (s == "pause") return VK_PAUSE;
    if (s == "apps" || s == "menu") return VK_APPS;
    if (s == "lctrl" || s == "leftctrl" || s == "lcontrol") return VK_LCONTROL;
    if (s == "rctrl" || s == "rightctrl" || s == "rcontrol") return VK_RCONTROL;
    if (s == "ctrl" || s == "control") return VK_LCONTROL;
    if (s == "lalt" || s == "leftalt" || s == "lmenu") return VK_LMENU;
    if (s == "ralt" || s == "rightalt" || s == "rmenu") return VK_RMENU;
    if (s == "alt") return VK_LMENU;
    if (s == "lshift" || s == "leftshift") return VK_LSHIFT;
    if (s == "rshift" || s == "rightshift") return VK_RSHIFT;
    if (s == "shift") return VK_LSHIFT;
    if (s == "lwin" || s == "leftwin" || s == "win") return VK_LWIN;
    if (s == "rwin" || s == "rightwin") return VK_RWIN;
    if (s == "semicolon") return VK_OEM_1;
    if (s == "equal" || s == "plus") return VK_OEM_PLUS;
    if (s == "comma") return VK_OEM_COMMA;
    if (s == "minus") return VK_OEM_MINUS;
    if (s == "period" || s == "dot") return VK_OEM_PERIOD;
    if (s == "slash") return VK_OEM_2;
    if (s == "backquote" || s == "grave" || s == "tilde") return VK_OEM_3;
    if (s == "bracketleft") return VK_OEM_4;
    if (s == "backslash") return VK_OEM_5;
    if (s == "bracketright") return VK_OEM_6;
    if (s == "quote" || s == "apostrophe") return VK_OEM_7;
    if (s == "volumeup") return VK_VOLUME_UP;
    if (s == "volumedown") return VK_VOLUME_DOWN;
    if (s == "volumemute") return VK_VOLUME_MUTE;
    if (s == "mediaplaypause") return VK_MEDIA_PLAY_PAUSE;
    if (s == "medianext") return VK_MEDIA_NEXT_TRACK;
    if (s == "mediaprev") return VK_MEDIA_PREV_TRACK;
    if (s == "browserback") return VK_BROWSER_BACK;
    if (s == "browserforward") return VK_BROWSER_FORWARD;
    if (s == "numadd" || s == "numpadadd") return VK_ADD;
    if (s == "numsub" || s == "numpadsubtract") return VK_SUBTRACT;
    if (s == "nummul" || s == "numpadmultiply") return VK_MULTIPLY;
    if (s == "numdiv" || s == "numpaddivide") return VK_DIVIDE;
    if (s == "numdec" || s == "numpaddecimal") return VK_DECIMAL;

    if (s.rfind("numpad", 0) == 0 && s.size() == 7 && s[6] >= '0' && s[6] <= '9') {
        return static_cast<uint32_t>(VK_NUMPAD0 + (s[6] - '0'));
    }
    if (s.rfind("num", 0) == 0 && s.size() == 4 && s[3] >= '0' && s[3] <= '9') {
        return static_cast<uint32_t>(VK_NUMPAD0 + (s[3] - '0'));
    }

    if (s.size() >= 2 && s.size() <= 3 && s[0] == 'f') {
        const std::string_view digits = std::string_view(s).substr(1);
        bool allDigits = !digits.empty() && digits[0] != '0';
        for (char c : digits) {
            if (c < '0' || c > '9') {
                allDigits = false;
                break;
            }
        }
        if (allDigits) {
            int fn = 0;
            for (char c : digits) {
                fn = fn * 10 + (c - '0');
            }
            if (fn >= 1 && fn <= 24) {
                return static_cast<uint32_t>(VK_F1 + (fn - 1));
            }
        }
    }

    if (s.rfind("vk_f", 0) == 0 && s.size() >= 5 && s.size() <= 6) {
        const std::string_view digits = std::string_view(s).substr(4);
        bool allDigits = !digits.empty() && digits[0] != '0';
        for (char c : digits) {
            if (c < '0' || c > '9') {
                allDigits = false;
                break;
            }
        }
        if (allDigits) {
            int fn = 0;
            for (char c : digits) {
                fn = fn * 10 + (c - '0');
            }
            if (fn >= 1 && fn <= 24) {
                return static_cast<uint32_t>(VK_F1 + (fn - 1));
            }
        }
    }

    if (s.rfind("0x", 0) == 0) {
        try {
            const unsigned long v = std::stoul(s.substr(2), nullptr, 16);
            if (v > 0 && v < 256) return static_cast<uint32_t>(v);
        } catch (...) {
        }
    }

    return 0;
}

inline constexpr bool isExtendedFunctionKeyVkImpl(uint32_t vk) noexcept {
    return vk >= VK_F13 && vk <= VK_F24;
}

inline std::string formatVkToKeyNameImpl(uint32_t vk) {
    if (vk >= static_cast<uint32_t>('A') && vk <= static_cast<uint32_t>('Z')) {
        return std::string(1, static_cast<char>(vk));
    }
    if (vk >= static_cast<uint32_t>('0') && vk <= static_cast<uint32_t>('9')) {
        return std::string(1, static_cast<char>(vk));
    }
    if (vk >= VK_F1 && vk <= VK_F24) {
        return "F" + std::to_string(vk - VK_F1 + 1);
    }
    if (vk >= VK_NUMPAD0 && vk <= VK_NUMPAD9) {
        return "Num" + std::to_string(vk - VK_NUMPAD0);
    }
    switch (vk) {
        case VK_UP: return "Up";
        case VK_DOWN: return "Down";
        case VK_LEFT: return "Left";
        case VK_RIGHT: return "Right";
        case VK_HOME: return "Home";
        case VK_END: return "End";
        case VK_PRIOR: return "PgUp";
        case VK_NEXT: return "PgDn";
        case VK_BACK: return "Backspace";
        case VK_DELETE: return "Delete";
        case VK_INSERT: return "Insert";
        case VK_RETURN: return "Enter";
        case VK_ESCAPE: return "Esc";
        case VK_TAB: return "Tab";
        case VK_SPACE: return "Space";
        case VK_CAPITAL: return "CapsLock";
        case VK_SNAPSHOT: return "PrintScreen";
        case VK_SCROLL: return "ScrollLock";
        case VK_NUMLOCK: return "NumLock";
        case VK_PAUSE: return "Pause";
        case VK_APPS: return "Apps";
        case VK_LCONTROL: return "LCtrl";
        case VK_RCONTROL: return "RCtrl";
        case VK_LMENU: return "LAlt";
        case VK_RMENU: return "RAlt";
        case VK_LSHIFT: return "LShift";
        case VK_RSHIFT: return "RShift";
        case VK_LWIN: return "LWin";
        case VK_RWIN: return "RWin";
        case VK_OEM_1: return ";";
        case VK_OEM_PLUS: return "=";
        case VK_OEM_COMMA: return ",";
        case VK_OEM_MINUS: return "-";
        case VK_OEM_PERIOD: return ".";
        case VK_OEM_2: return "/";
        case VK_OEM_3: return "`";
        case VK_OEM_4: return "[";
        case VK_OEM_5: return "\\";
        case VK_OEM_6: return "]";
        case VK_OEM_7: return "'";
        case VK_VOLUME_UP: return "VolumeUp";
        case VK_VOLUME_DOWN: return "VolumeDown";
        case VK_VOLUME_MUTE: return "VolumeMute";
        case VK_MEDIA_PLAY_PAUSE: return "MediaPlayPause";
        case VK_MEDIA_NEXT_TRACK: return "MediaNext";
        case VK_MEDIA_PREV_TRACK: return "MediaPrev";
        case VK_BROWSER_BACK: return "BrowserBack";
        case VK_BROWSER_FORWARD: return "BrowserForward";
        case VK_ADD: return "NumAdd";
        case VK_SUBTRACT: return "NumSub";
        case VK_MULTIPLY: return "NumMul";
        case VK_DIVIDE: return "NumDiv";
        case VK_DECIMAL: return "NumDec";
        default: return {};
    }
}

/// 统一判定底层键盘事件是否可进入 KeyboardRemapper 状态机：
///   1. Tools3000 自身内部注入标签 (T3KR / T3KB / T3PQ / T3KT) 永远拒绝，彻底杜绝自循环递归与 Alt/F24 消歧误触；
///   2. 扩展功能键 F13-F24 (0x7C..0x87)：显式放行来自罗技 Logi Options+ / G HUB / 雷蛇 Synapse 驱动的
///      LLKHF_INJECTED 注入事件（这些外设驱动通常以软件注入方式发出第 6~11 颗扩展键）；
///   3. 其余普通按键：非注入物理键直接放行，测试注入标签 (0x54455354 "TEST") 或显式环境开关允许放行，
///      其它第三方软件模拟注入按键保守拒绝。
inline bool shouldAcceptLowLevelKeyEventImpl(
    const KBDLLHOOKSTRUCT& data,
    bool isInternalTag,
    bool allowInjectedEnvForTest) noexcept {
    if (isInternalTag) {
        return false;
    }
    const bool isInjected = (data.flags & LLKHF_INJECTED) != 0;
    if (!isInjected) {
        return true;
    }
    if (isExtendedFunctionKeyVkImpl(data.vkCode)) {
        return true;
    }
    constexpr ULONG_PTR kUnitTestExtraInfoTag = 0x54455354u;  // "TEST"
    return allowInjectedEnvForTest || data.dwExtraInfo == kUnitTestExtraInfoTag;
}

inline bool parseComboStringImpl(const std::string& comboStr, uint8_t& outMods, uint32_t& outVk) {
    outMods = 0;
    outVk = 0;
    if (comboStr.empty()) return false;

    size_t pos = 0;
    while (pos <= comboStr.size()) {
        const size_t plus = comboStr.find('+', pos);
        std::string token;
        if (plus == std::string::npos) {
            token = trimAsciiHelper(std::string_view(comboStr).substr(pos));
            pos = comboStr.size() + 1;
        } else {
            token = trimAsciiHelper(std::string_view(comboStr).substr(pos, plus - pos));
            pos = plus + 1;
        }
        if (token.empty()) continue;
        const std::string lower = toLowerAsciiHelper(token);
        if (lower == "ctrl" || lower == "control") {
            outMods |= REMAP_MOD_CTRL;
        } else if (lower == "alt" || lower == "menu") {
            outMods |= REMAP_MOD_ALT;
        } else if (lower == "shift") {
            outMods |= REMAP_MOD_SHIFT;
        } else if (lower == "win" || lower == "meta" || lower == "super") {
            outMods |= REMAP_MOD_WIN;
        } else {
            outVk = parseKeyNameToVkImpl(token);
        }
    }
    return outVk != 0;
}

inline std::vector<MacroStepSpec> parseMacroStepsJsonImpl(const nlohmann::json& rawSteps) {
    std::vector<MacroStepSpec> out;
    if (!rawSteps.is_array()) return out;

    uint32_t totalDelayBudget = 0;
    for (const auto& item : rawSteps) {
        if (out.size() >= kMaxMacroSteps) break;
        if (!item.is_object()) continue;

        const std::string kind = toLowerAsciiHelper(trimAsciiHelper(item.value("kind", std::string{})));
        if (kind == "delay") {
            int rawMs = item.value("delayMs", 0);
            if (rawMs <= 0 && item.contains("value") && item["value"].is_string()) {
                try {
                    rawMs = std::stoi(trimAsciiHelper(item["value"].get<std::string>()));
                } catch (...) {
                    rawMs = 0;
                }
            }
            if (rawMs < static_cast<int>(kMinMacroDelayMs)) rawMs = static_cast<int>(kMinMacroDelayMs);
            if (rawMs > static_cast<int>(kMaxMacroStepDelayMs)) rawMs = static_cast<int>(kMaxMacroStepDelayMs);
            if (totalDelayBudget >= kMaxMacroTotalDelayMs) continue;
            const uint32_t remain = kMaxMacroTotalDelayMs - totalDelayBudget;
            const uint32_t clamped = (std::min)(static_cast<uint32_t>(rawMs), remain);
            if (clamped < kMinMacroDelayMs) continue;
            totalDelayBudget += clamped;
            MacroStepSpec step;
            step.kind = "delay";
            step.value = std::to_string(clamped);
            step.delayMs = clamped;
            out.push_back(std::move(step));
        } else if (kind == "combo") {
            const std::string val = trimAsciiHelper(item.value("value", std::string{}));
            uint8_t mods = 0;
            uint32_t vk = 0;
            if (!parseComboStringImpl(val, mods, vk) || KeyboardRemapper::isOsProtectedCombo(mods, vk)) {
                continue;
            }
            MacroStepSpec step;
            step.kind = "combo";
            step.value = val;
            step.delayMs = 0;
            out.push_back(std::move(step));
        } else if (kind == "key") {
            const std::string val = trimAsciiHelper(item.value("value", std::string{}));
            if (parseKeyNameToVkImpl(val) == 0) continue;
            MacroStepSpec step;
            step.kind = "key";
            step.value = val;
            step.delayMs = 0;
            out.push_back(std::move(step));
        } else if (kind == "text") {
            const std::string val = item.value("value", std::string{});
            if (val.empty()) continue;
            MacroStepSpec step;
            step.kind = "text";
            step.value = val;
            step.delayMs = 0;
            out.push_back(std::move(step));
        }
    }
    return out;
}

inline nlohmann::json serializeMacroStepsJsonImpl(const std::vector<MacroStepSpec>& steps) {
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& s : steps) {
        arr.push_back({{"kind", s.kind}, {"value", s.value}, {"delayMs", s.delayMs}});
    }
    return arr;
}

inline std::string formatMacroStepsSummaryImpl(const std::vector<MacroStepSpec>& steps) {
    if (steps.empty()) return {};
    std::string out;
    const size_t shown = (std::min)(steps.size(), size_t{4});
    for (size_t i = 0; i < shown; ++i) {
        if (i > 0) out += " -> ";
        const auto& st = steps[i];
        if (st.kind == "delay") {
            out += std::to_string(st.delayMs) + "ms";
        } else if (st.kind == "text") {
            std::string preview = st.value;
            for (char& ch : preview) {
                if (ch == '\r' || ch == '\n') ch = ' ';
            }
            if (preview.size() > 16) {
                preview = tools3000::core::WinUtils::truncateUtf8Head(preview, 16) + "...";
            }
            out += "\"" + preview + "\"";
        } else {
            out += st.value;
        }
    }
    if (steps.size() > shown) {
        out += " +" + std::to_string(steps.size() - shown);
    }
    return out;
}

inline std::string expandTextTemplateVariablesImpl(
    std::string_view rawTemplate,
    std::optional<SYSTEMTIME> overrideLocalTime) {
    if (rawTemplate.find("{{") == std::string_view::npos) {
        return std::string(rawTemplate);
    }
    SYSTEMTIME st{};
    if (overrideLocalTime.has_value()) {
        st = *overrideLocalTime;
    } else {
        GetLocalTime(&st);
    }
    char dateBuf[16]{};
    char timeBuf[16]{};
    char dtBuf[32]{};
    std::snprintf(dateBuf, sizeof(dateBuf), "%04u-%02u-%02u",
                  static_cast<unsigned>(st.wYear),
                  static_cast<unsigned>(st.wMonth),
                  static_cast<unsigned>(st.wDay));
    std::snprintf(timeBuf, sizeof(timeBuf), "%02u:%02u:%02u",
                  static_cast<unsigned>(st.wHour),
                  static_cast<unsigned>(st.wMinute),
                  static_cast<unsigned>(st.wSecond));
    std::snprintf(dtBuf, sizeof(dtBuf), "%s %s", dateBuf, timeBuf);

    std::string out;
    out.reserve(rawTemplate.size() + 32);
    size_t pos = 0;
    while (pos < rawTemplate.size()) {
        const size_t open = rawTemplate.find("{{", pos);
        if (open == std::string_view::npos) {
            out.append(rawTemplate.data() + pos, rawTemplate.size() - pos);
            break;
        }
        out.append(rawTemplate.data() + pos, open - pos);
        const size_t close = rawTemplate.find("}}", open + 2);
        if (close == std::string_view::npos) {
            out.append(rawTemplate.data() + open, rawTemplate.size() - open);
            break;
        }
        const std::string key = toLowerAsciiHelper(trimAsciiHelper(rawTemplate.substr(open + 2, close - open - 2)));
        if (key == "date") {
            out += dateBuf;
        } else if (key == "time") {
            out += timeBuf;
        } else if (key == "datetime") {
            out += dtBuf;
        } else {
            out.append(rawTemplate.data() + open, (close + 2) - open);
        }
        pos = close + 2;
    }
    return out;
}

inline std::string normalizeExeBaseLowerImpl(std::string_view raw) {
    std::string s = trimAsciiHelper(raw);
    if (!s.empty() && s.front() == '"' && s.back() == '"' && s.size() >= 2) {
        s = s.substr(1, s.size() - 2);
    }
    const size_t pos = s.find_last_of("\\/");
    if (pos != std::string::npos) {
        s = s.substr(pos + 1);
    }
    return toLowerAsciiHelper(s);
}

inline std::string normalizeRunModeImpl(const std::string& raw) {
    const std::string lower = toLowerAsciiHelper(trimAsciiHelper(raw));
    if (lower == "toggle_or_run") return "toggle_or_run";
    if (lower == "always_new") return "always_new";
    return "activate_or_run";
}

inline nlohmann::json normalizeProgramJsonImpl(
    const nlohmann::json& rawProg,
    const std::string& fallbackPath) {
    std::string path = fallbackPath;
    std::string args;
    std::string workingDir;
    bool hideWindow = true;
    bool runAsAdmin = false;
    std::string runMode = "activate_or_run";

    if (rawProg.is_object()) {
        if (rawProg.contains("path") && rawProg["path"].is_string()) {
            path = trimAsciiHelper(rawProg["path"].get<std::string>());
        }
        if (rawProg.contains("args") && rawProg["args"].is_string()) {
            args = rawProg["args"].get<std::string>();
        }
        if (rawProg.contains("workingDir") && rawProg["workingDir"].is_string()) {
            workingDir = trimAsciiHelper(rawProg["workingDir"].get<std::string>());
        }
        if (rawProg.contains("hideWindow") && rawProg["hideWindow"].is_boolean()) {
            hideWindow = rawProg["hideWindow"].get<bool>();
        }
        if (rawProg.contains("runAsAdmin") && rawProg["runAsAdmin"].is_boolean()) {
            runAsAdmin = rawProg["runAsAdmin"].get<bool>();
        }
        if (rawProg.contains("runMode") && rawProg["runMode"].is_string()) {
            runMode = normalizeRunModeImpl(rawProg["runMode"].get<std::string>());
        }
    }

    return {
        {"path", path},
        {"args", args},
        {"workingDir", workingDir},
        {"hideWindow", hideWindow},
        {"runAsAdmin", runAsAdmin},
        {"runMode", runMode}
    };
}

inline ProgramLaunchSpec parseProgramSpecImpl(
    const nlohmann::json& rawProg,
    const std::string& fallbackPath) {
    ProgramLaunchSpec spec;
    const nlohmann::json norm = normalizeProgramJsonImpl(rawProg, fallbackPath);
    spec.path = norm.value("path", std::string{});
    spec.args = norm.value("args", std::string{});
    spec.workingDir = norm.value("workingDir", std::string{});
    spec.hideWindow = norm.value("hideWindow", true);
    spec.runAsAdmin = norm.value("runAsAdmin", false);
    spec.runMode = norm.value("runMode", std::string("activate_or_run"));
    return spec;
}

inline nlohmann::json normalizeRuleArrayImpl(const nlohmann::json& rawArr, const char* idPrefix) {
    nlohmann::json out = nlohmann::json::array();
    if (!rawArr.is_array()) return out;
    size_t idx = 0;
    for (const auto& item : rawArr) {
        if (!item.is_object()) continue;
        const std::string trigger = trimAsciiHelper(
            item.value("trigger", item.value("key", std::string{})));
        if (trigger.empty()) continue;

        std::string targetType = toLowerAsciiHelper(item.value("targetType", std::string("key")));
        if (targetType == "command") {
            targetType = "builtin";
        }
        if (targetType != "key" &&
            targetType != "combo" &&
            targetType != "text" &&
            targetType != "program" &&
            targetType != "disabled" &&
            targetType != "builtin" &&
            targetType != "macro" &&
            targetType != "workflow") {
            targetType = "key";
        }

        std::string targetValue;
        if (item.contains("targetValue")) {
            if (item["targetValue"].is_string()) {
                targetValue = item["targetValue"].get<std::string>();
            } else if (item["targetValue"].is_number_integer()) {
                targetValue = std::to_string(item["targetValue"].get<int>());
            }
        } else if (item.contains("target")) {
            if (item["target"].is_string()) {
                targetValue = item["target"].get<std::string>();
            } else if (item["target"].is_number_integer()) {
                targetValue = std::to_string(item["target"].get<int>());
            }
        }
        std::string commandParam;
        if (item.contains("commandParam") && item["commandParam"].is_string()) {
            commandParam = trimAsciiHelper(item["commandParam"].get<std::string>());
        } else if (item.contains("builtinParam") && item["builtinParam"].is_string()) {
            commandParam = trimAsciiHelper(item["builtinParam"].get<std::string>());
        }

        nlohmann::json programObj;
        nlohmann::json macroStepsJson;
        std::string workflowId;
        if (targetType == "program") {
            programObj = normalizeProgramJsonImpl(
                item.contains("program") ? item["program"] : nlohmann::json::object(),
                targetValue);
            const std::string p = programObj.value("path", std::string{});
            if (p.empty()) continue;
            if (targetValue.empty()) {
                targetValue = p;
            }
        } else if (targetType == "disabled") {
            targetValue.clear();
        } else if (targetType == "builtin") {
            const auto cmdOpt = KeyboardRemapper::parseBuiltinCommandValue(targetValue);
            if (!cmdOpt) continue;
            targetValue = std::to_string(static_cast<int>(*cmdOpt));
        } else if (targetType == "macro") {
            nlohmann::json rawSteps = item.contains("macroSteps") ? item["macroSteps"] : nlohmann::json::array();
            if ((!rawSteps.is_array() || rawSteps.empty()) && !targetValue.empty() && targetValue.front() == '[') {
                try {
                    rawSteps = nlohmann::json::parse(targetValue);
                } catch (...) {
                    rawSteps = nlohmann::json::array();
                }
            }
            const auto steps = parseMacroStepsJsonImpl(rawSteps);
            if (steps.empty()) continue;
            macroStepsJson = serializeMacroStepsJsonImpl(steps);
            targetValue = formatMacroStepsSummaryImpl(steps);
        } else if (targetType == "workflow") {
            if (item.contains("workflowId") && item["workflowId"].is_string()) {
                workflowId = trimAsciiHelper(item["workflowId"].get<std::string>());
            }
            if (workflowId.empty()) {
                workflowId = trimAsciiHelper(targetValue);
            }
            if (workflowId.empty()) continue;
            targetValue = workflowId;
        } else {
            if (targetValue.empty()) continue;
        }

        std::string id = item.value("id", std::string{});
        if (id.empty()) {
            id = std::string(idPrefix) + "-" + std::to_string(idx);
        }

        nlohmann::json normalized = {
            {"id", id},
            {"trigger", trigger},
            {"targetType", targetType},
            {"targetValue", targetValue},
            {"label", item.value("label", targetValue)},
            {"enabled", item.value("enabled", true)}
        };
        if (targetType == "program") {
            normalized["program"] = std::move(programObj);
        } else if (targetType == "builtin" && !commandParam.empty()) {
            normalized["commandParam"] = commandParam;
        } else if (targetType == "macro") {
            normalized["macroSteps"] = std::move(macroStepsJson);
        } else if (targetType == "workflow") {
            normalized["workflowId"] = workflowId;
        }
        if (item.contains("onlyWithoutModifiers") &&
            item["onlyWithoutModifiers"].is_boolean() &&
            item["onlyWithoutModifiers"].get<bool>()) {
            normalized["onlyWithoutModifiers"] = true;
        }
        out.push_back(std::move(normalized));
        ++idx;
    }
    return out;
}

inline nlohmann::json normalizeExcludedAppsImpl(const nlohmann::json& rawArr) {
    nlohmann::json cleaned = nlohmann::json::array();
    if (!rawArr.is_array()) return cleaned;
    for (const auto& item : rawArr) {
        if (!item.is_string()) continue;
        const std::string exe = normalizeExeBaseLowerImpl(item.get<std::string>());
        if (!exe.empty()) {
            bool exists = false;
            for (const auto& existing : cleaned) {
                if (existing.get<std::string>() == exe) {
                    exists = true;
                    break;
                }
            }
            if (!exists) cleaned.push_back(exe);
        }
    }
    return cleaned;
}

inline nlohmann::json normalizePassthroughShortcutsImpl(const nlohmann::json& rawArr) {
    nlohmann::json cleaned = nlohmann::json::array();
    if (!rawArr.is_array()) return cleaned;
    std::vector<std::pair<uint8_t, uint32_t>> seenKeys;
    for (const auto& item : rawArr) {
        if (!item.is_string()) continue;
        const std::string text = trimAsciiHelper(item.get<std::string>());
        if (text.empty()) continue;
        uint8_t mods = 0;
        uint32_t vk = 0;
        if (!parseComboStringImpl(text, mods, vk)) {
            continue;
        }
        const std::pair<uint8_t, uint32_t> sig{static_cast<uint8_t>(mods & 0x0Fu), vk};
        if (std::find(seenKeys.begin(), seenKeys.end(), sig) == seenKeys.end()) {
            seenKeys.push_back(sig);
            cleaned.push_back(text);
        }
    }
    return cleaned;
}

inline std::vector<std::string> normalizeProfileProcessNamesImpl(const nlohmann::json& profileJson) {
    std::vector<std::string> result;
    if (!profileJson.is_object()) {
        return result;
    }
    auto pushUnique = [&](std::string_view raw) {
        const std::string norm = normalizeExeBaseLowerImpl(raw);
        if (norm.empty()) return;
        if (std::find(result.begin(), result.end(), norm) == result.end()) {
            result.push_back(norm);
        }
    };
    if (profileJson.contains("processNames") && profileJson["processNames"].is_array()) {
        for (const auto& item : profileJson["processNames"]) {
            if (item.is_string()) {
                pushUnique(item.get<std::string>());
            }
        }
    }
    if (result.empty() && profileJson.contains("processName") && profileJson["processName"].is_string()) {
        pushUnique(profileJson["processName"].get<std::string>());
    }
    return result;
}

inline nlohmann::json normalizeAppProfilesArrayImpl(const nlohmann::json& rawProfiles, bool isLegacyCapsLayer) {
    nlohmann::json profiles = nlohmann::json::array();
    if (!rawProfiles.is_array()) return profiles;
    for (const auto& p : rawProfiles) {
        if (!p.is_object()) continue;
        const auto procs = normalizeProfileProcessNamesImpl(p);
        const std::string primaryProc = procs.empty() ? std::string{} : procs.front();
        nlohmann::json procArr = nlohmann::json::array();
        for (const auto& proc : procs) {
            procArr.push_back(proc);
        }

        std::string dispName;
        if (p.contains("name") && p["name"].is_string()) {
            dispName = trimAsciiHelper(p["name"].get<std::string>());
        }
        if (dispName.empty()) {
            dispName = primaryProc.empty() ? std::string("App") : primaryProc;
        }

        nlohmann::json keyRules = isLegacyCapsLayer
            ? nlohmann::json::array()
            : normalizeRuleArrayImpl(p.value("keyRules", nlohmann::json::array()), "key");
        nlohmann::json shortcutRules = isLegacyCapsLayer
            ? nlohmann::json::array()
            : normalizeRuleArrayImpl(p.value("shortcutRules", nlohmann::json::array()), "sc");
        nlohmann::json capsRules = isLegacyCapsLayer
            ? normalizeRuleArrayImpl(p.value("mappings", nlohmann::json::array()), "caps")
            : normalizeRuleArrayImpl(p.value("capsRules", nlohmann::json::array()), "caps");

        profiles.push_back({
            {"id", p.value("id", std::string("app"))},
            {"name", std::move(dispName)},
            {"processName", primaryProc},
            {"processNames", std::move(procArr)},
            {"enabled", p.value("enabled", true)},
            {"keyRules", std::move(keyRules)},
            {"shortcutRules", std::move(shortcutRules)},
            {"capsRules", std::move(capsRules)}
        });
    }
    return profiles;
}

}  // namespace tools3000::keyboard_remapper::detail

#endif  // TOOLS3000_KEYBOARD_REMAPPER_HELPERS_H
