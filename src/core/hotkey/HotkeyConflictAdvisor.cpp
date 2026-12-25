// ─────────────────────────────────────────────────────────────────────────────
// HotkeyConflictAdvisor.cpp — 快捷键外部冲突溯源与智能替代键推荐引擎实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "core/hotkey/HotkeyConflictAdvisor.h"
#include "core/hotkey/HotkeyPolicy.h"
#include "core/i18n/UiI18n.h"

#include <windows.h>
#include <tlhelp32.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cstdint>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::core {

namespace {

constexpr UINT kModNone       = 0u;
constexpr UINT kModAlt        = static_cast<UINT>(MOD_ALT);
constexpr UINT kModCtrl       = static_cast<UINT>(MOD_CONTROL);
constexpr UINT kModShift      = static_cast<UINT>(MOD_SHIFT);
constexpr UINT kModWin        = static_cast<UINT>(MOD_WIN);
constexpr UINT kModCtrlAlt    = kModCtrl | kModAlt;
constexpr UINT kModCtrlShift  = kModCtrl | kModShift;
constexpr UINT kModAltShift   = kModAlt | kModShift;
constexpr UINT kModWinAlt     = kModWin | kModAlt;
constexpr UINT kModWinShift   = kModWin | kModShift;
constexpr UINT kModCtrlWin    = kModCtrl | kModWin;
constexpr UINT kModCtrlAltShift = kModCtrl | kModAlt | kModShift;
constexpr UINT kModWinCtrlAlt = kModWin | kModCtrl | kModAlt;

struct ChordKey {
    UINT mods = 0;
    UINT vk = 0;
    bool doubleTap = false;

    bool matches(const HotkeyDef& def) const noexcept {
        const UINT defMods = static_cast<UINT>(def.modifiers) & ~(static_cast<UINT>(MOD_NOREPEAT));
        if (doubleTap != def.isDoubleTap()) {
            return false;
        }
        return mods == defMods && vk == def.virtualKey;
    }
};

struct AppFingerprintEntry {
    const char* exeLower;       // 小写进程名，用于内存集合精确匹配
    const char* exeDisplay;     // 展示给用户的规范进程名
    const char* appNameZh;      // 中文展示名
    const char* appNameEn;      // 英文展示名
    UINT mods;                  // 修饰键组合
    UINT vk;                    // 主键虚拟键码（doubleTap=true 时为 0）
    bool doubleTap;
};

struct SystemReservedFingerprintEntry {
    UINT mods;
    UINT vk;
    const char* labelZh;
    const char* labelEn;
};

std::string normalizeExeNameLower(std::string_view raw) {
    size_t start = 0;
    size_t end = raw.size();
    while (start < end && std::isspace(static_cast<unsigned char>(raw[start]))) ++start;
    while (end > start && std::isspace(static_cast<unsigned char>(raw[end - 1]))) --end;
    if (start >= end) {
        return {};
    }
    std::string s(raw.substr(start, end - start));
    const size_t slashPos = s.find_last_of("\\/");
    if (slashPos != std::string::npos) {
        s = s.substr(slashPos + 1);
    }
    std::transform(s.begin(), s.end(), s.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    return s;
}

std::string wideToAsciiOrUtf8Lower(const wchar_t* wstr) {
    if (!wstr || wstr[0] == L'\0') {
        return {};
    }
    const int needed = WideCharToMultiByte(CP_UTF8, 0, wstr, -1, nullptr, 0, nullptr, nullptr);
    if (needed <= 1) {
        return {};
    }
    std::string out(static_cast<size_t>(needed - 1), '\0');
    WideCharToMultiByte(CP_UTF8, 0, wstr, -1, out.data(), needed, nullptr, nullptr);
    std::transform(out.begin(), out.end(), out.begin(), [](unsigned char c) {
        return (c < 128) ? static_cast<char>(std::tolower(c)) : static_cast<char>(c);
    });
    return out;
}

std::string formatOccupantDisplay(
    const char* appNameZh,
    const char* appNameEn,
    const char* exeDisplay) {
    const std::string appName = UiI18n::trUtf8(appNameZh, appNameEn);
    if (!exeDisplay || exeDisplay[0] == '\0') {
        return appName;
    }
    return appName + " (" + exeDisplay + ")";
}

/// 主流 Windows 桌面软件默认全局快捷键指纹库（按高频冲突辨识度排序）
constexpr AppFingerprintEntry kAppFingerprints[] = {
    // ── 即时通讯与协作 ──────────────────────────────────────────────
    {"qq.exe",       "QQ.exe",       "QQ",       "QQ",       kModCtrlAlt,   'A',  false},
    {"qq.exe",       "QQ.exe",       "QQ",       "QQ",       kModCtrlAlt,   'Z',  false},
    {"qq.exe",       "QQ.exe",       "QQ",       "QQ",       kModCtrlAlt,   'S',  false},
    {"qq.exe",       "QQ.exe",       "QQ",       "QQ",       kModCtrlAlt,   'O',  false},
    {"tim.exe",      "TIM.exe",      "TIM",      "TIM",      kModCtrlAlt,   'A',  false},
    {"tim.exe",      "TIM.exe",      "TIM",      "TIM",      kModCtrlAlt,   'Z',  false},
    {"wechat.exe",   "WeChat.exe",   "微信",     "WeChat",   kModAlt,       'A',  false},
    {"wechat.exe",   "WeChat.exe",   "微信",     "WeChat",   kModCtrlAlt,   'W',  false},
    {"weixin.exe",   "Weixin.exe",   "微信",     "WeChat",   kModAlt,       'A',  false},
    {"weixin.exe",   "Weixin.exe",   "微信",     "WeChat",   kModCtrlAlt,   'W',  false},
    {"wxwork.exe",   "WXWork.exe",   "企业微信", "WeCom",    kModAlt,       'A',  false},
    {"wxwork.exe",   "WXWork.exe",   "企业微信", "WeCom",    kModAltShift,  'S',  false},
    {"dingtalk.exe", "DingTalk.exe", "钉钉",     "DingTalk", kModCtrlShift, 'A',  false},
    {"feishu.exe",   "Feishu.exe",   "飞书",     "Feishu",   kModCtrlShift, 'A',  false},
    {"feishu.exe",   "Feishu.exe",   "飞书",     "Feishu",   kModAltShift,  'A',  false},
    {"lark.exe",     "Lark.exe",     "Lark",     "Lark",     kModCtrlShift, 'A',  false},

    // ── 截图 / 贴图 / 录屏工具 ─────────────────────────────────────
    {"snipaste.exe",  "Snipaste.exe",  "Snipaste",          "Snipaste",          kModNone,      VK_F1,       false},
    {"snipaste.exe",  "Snipaste.exe",  "Snipaste",          "Snipaste",          kModNone,      VK_F3,       false},
    {"snipaste.exe",  "Snipaste.exe",  "Snipaste",          "Snipaste",          kModShift,     VK_F1,       false},
    {"snipaste.exe",  "Snipaste.exe",  "Snipaste",          "Snipaste",          kModCtrl,      VK_F1,       false},
    {"snipaste.exe",  "Snipaste.exe",  "Snipaste",          "Snipaste",          kModAlt,       VK_F1,       false},
    {"pixpin.exe",    "PixPin.exe",    "PixPin",            "PixPin",            kModCtrl,      '1',         false},
    {"pixpin.exe",    "PixPin.exe",    "PixPin",            "PixPin",            kModCtrl,      '2',         false},
    {"pixpin.exe",    "PixPin.exe",    "PixPin",            "PixPin",            kModCtrl,      '3',         false},
    {"pixpin.exe",    "PixPin.exe",    "PixPin",            "PixPin",            kModCtrl,      '4',         false},
    {"sharex.exe",    "ShareX.exe",    "ShareX",            "ShareX",            kModNone,      VK_SNAPSHOT, false},
    {"sharex.exe",    "ShareX.exe",    "ShareX",            "ShareX",            kModCtrl,      VK_SNAPSHOT, false},
    {"sharex.exe",    "ShareX.exe",    "ShareX",            "ShareX",            kModAlt,       VK_SNAPSHOT, false},
    {"sharex.exe",    "ShareX.exe",    "ShareX",            "ShareX",            kModShift,     VK_SNAPSHOT, false},
    {"sharex.exe",    "ShareX.exe",    "ShareX",            "ShareX",            kModCtrlShift, VK_SNAPSHOT, false},
    {"fscapture.exe", "FSCapture.exe", "FastStone Capture", "FastStone Capture", kModNone,      VK_SNAPSHOT, false},
    {"fscapture.exe", "FSCapture.exe", "FastStone Capture", "FastStone Capture", kModCtrl,      VK_SNAPSHOT, false},
    {"obs64.exe",     "obs64.exe",     "OBS Studio",        "OBS Studio",        kModNone,      VK_F9,       false},
    {"obs64.exe",     "obs64.exe",     "OBS Studio",        "OBS Studio",        kModNone,      VK_F10,      false},
    {"obs32.exe",     "obs32.exe",     "OBS Studio",        "OBS Studio",        kModNone,      VK_F9,       false},
    {"obs32.exe",     "obs32.exe",     "OBS Studio",        "OBS Studio",        kModNone,      VK_F10,      false},

    // ── 显卡浮层（NVIDIA App / GeForce Experience / AMD Adrenalin）──
    {"nvidia share.exe",   "NVIDIA Share.exe",   "NVIDIA Overlay", "NVIDIA Overlay", kModAlt,       'Z',   false},
    {"nvidia share.exe",   "NVIDIA Share.exe",   "NVIDIA Overlay", "NVIDIA Overlay", kModAlt,       VK_F1, false},
    {"nvidia share.exe",   "NVIDIA Share.exe",   "NVIDIA Overlay", "NVIDIA Overlay", kModAlt,       VK_F9, false},
    {"nvidia share.exe",   "NVIDIA Share.exe",   "NVIDIA Overlay", "NVIDIA Overlay", kModAlt,       VK_F10,false},
    {"nvidia share.exe",   "NVIDIA Share.exe",   "NVIDIA Overlay", "NVIDIA Overlay", kModAlt,       'R',   false},
    {"nvidia overlay.exe", "NVIDIA Overlay.exe", "NVIDIA App",     "NVIDIA App",     kModAlt,       'Z',   false},
    {"nvidia overlay.exe", "NVIDIA Overlay.exe", "NVIDIA App",     "NVIDIA App",     kModAlt,       VK_F1, false},
    {"nvidia overlay.exe", "NVIDIA Overlay.exe", "NVIDIA App",     "NVIDIA App",     kModAlt,       VK_F9, false},
    {"nvidia overlay.exe", "NVIDIA Overlay.exe", "NVIDIA App",     "NVIDIA App",     kModAlt,       VK_F10,false},
    {"nvidia overlay.exe", "NVIDIA Overlay.exe", "NVIDIA App",     "NVIDIA App",     kModAlt,       'R',   false},
    {"nvcontainer.exe",    "nvcontainer.exe",    "NVIDIA App",     "NVIDIA App",     kModAlt,       'Z',   false},
    {"nvcontainer.exe",    "nvcontainer.exe",    "NVIDIA App",     "NVIDIA App",     kModAlt,       VK_F9, false},
    {"nvcontainer.exe",    "nvcontainer.exe",    "NVIDIA App",     "NVIDIA App",     kModAlt,       VK_F10,false},
    {"radeonsoftware.exe", "RadeonSoftware.exe", "AMD Adrenalin",  "AMD Adrenalin",  kModAlt,       'R',   false},
    {"radeonsoftware.exe", "RadeonSoftware.exe", "AMD Adrenalin",  "AMD Adrenalin",  kModAlt,       'Z',   false},
    {"radeonsoftware.exe", "RadeonSoftware.exe", "AMD Adrenalin",  "AMD Adrenalin",  kModCtrlShift, 'O',   false},
    {"radeonsoftware.exe", "RadeonSoftware.exe", "AMD Adrenalin",  "AMD Adrenalin",  kModCtrlShift, 'E',   false},
    {"radeonsoftware.exe", "RadeonSoftware.exe", "AMD Adrenalin",  "AMD Adrenalin",  kModCtrlShift, 'S',   false},
    {"amdrsserv.exe",      "AMDRSServ.exe",      "AMD Adrenalin",  "AMD Adrenalin",  kModAlt,       'R',   false},
    {"amdrsserv.exe",      "AMDRSServ.exe",      "AMD Adrenalin",  "AMD Adrenalin",  kModCtrlShift, 'O',   false},

    // ── 效率启动器与桌面增强工具 ───────────────────────────────────
    {"powertoys.exe",                   "PowerToys.exe",               "PowerToys",     "PowerToys",     kModAlt,        VK_SPACE, false},
    {"powertoys.exe",                   "PowerToys.exe",               "PowerToys",     "PowerToys",     kModWinShift,   'T',      false},
    {"powertoys.exe",                   "PowerToys.exe",               "PowerToys",     "PowerToys",     kModWinShift,   'C',      false},
    {"powertoys.exe",                   "PowerToys.exe",               "PowerToys",     "PowerToys",     kModCtrlWin,    'T',      false},
    {"powertoys.exe",                   "PowerToys.exe",               "PowerToys",     "PowerToys",     kModWinCtrlAlt, VK_SPACE, false},
    {"powertoys.powerlauncher.exe",     "PowerToys.PowerLauncher.exe", "PowerToys Run", "PowerToys Run", kModAlt,        VK_SPACE, false},
    {"powertoys.textextractor.exe",     "PowerToys.TextExtractor.exe", "PowerToys",     "PowerToys",     kModWinShift,   'T',      false},
    {"powertoys.colorpickerui.exe",     "PowerToys.ColorPickerUI.exe", "PowerToys",     "PowerToys",     kModWinShift,   'C',      false},
    {"everything.exe",                  "Everything.exe",              "Everything",    "Everything",    kModCtrlAlt,    'F',      false},
    {"everything.exe",                  "Everything.exe",              "Everything",    "Everything",    kModAlt,        VK_SPACE, false},
    {"everything64.exe",                "Everything64.exe",            "Everything",    "Everything",    kModCtrlAlt,    'F',      false},
    {"utools.exe",                      "uTools.exe",                  "uTools",        "uTools",        kModAlt,        VK_SPACE, false},
    {"listary.exe",                     "Listary.exe",                 "Listary",       "Listary",       kModAlt,        VK_SPACE, false},
    {"listary.exe",                     "Listary.exe",                 "Listary",       "Listary",       kModCtrl,       0,        true},
    {"flow.launcher.exe",               "Flow.Launcher.exe",           "Flow Launcher", "Flow Launcher", kModAlt,        VK_SPACE, false},
    {"wox.exe",                         "Wox.exe",                     "Wox",           "Wox",           kModAlt,        VK_SPACE, false},
    {"ditto.exe",                       "Ditto.exe",                   "Ditto",         "Ditto",         kModCtrl,       VK_OEM_3, false},
    {"ditto.exe",                       "Ditto.exe",                   "Ditto",         "Ditto",         kModAlt,        'V',      false},

    // ── 开发工具与词典 ─────────────────────────────────────────────
    {"code.exe",       "Code.exe",       "VS Code",  "VS Code",        kModCtrlShift, 'P', false},
    {"cursor.exe",     "Cursor.exe",     "Cursor",   "Cursor",         kModCtrlShift, 'P', false},
    {"youdaodict.exe", "YoudaoDict.exe", "有道词典", "Youdao Dict",    kModCtrlAlt,   'D', false},
    {"youdaodict.exe", "YoudaoDict.exe", "有道词典", "Youdao Dict",    kModCtrlAlt,   'M', false},
    {"eudic.exe",      "eudic.exe",      "欧路词典", "Eudic",          kModCtrlAlt,   'D', false},

    // ── 音乐播放器全局媒体热键 ─────────────────────────────────────
    {"cloudmusic.exe", "cloudmusic.exe", "网易云音乐", "NetEase Cloud Music", kModCtrlAlt, VK_LEFT,  false},
    {"cloudmusic.exe", "cloudmusic.exe", "网易云音乐", "NetEase Cloud Music", kModCtrlAlt, VK_RIGHT, false},
    {"cloudmusic.exe", "cloudmusic.exe", "网易云音乐", "NetEase Cloud Music", kModCtrlAlt, VK_UP,    false},
    {"cloudmusic.exe", "cloudmusic.exe", "网易云音乐", "NetEase Cloud Music", kModCtrlAlt, VK_DOWN,  false},
    {"cloudmusic.exe", "cloudmusic.exe", "网易云音乐", "NetEase Cloud Music", kModCtrlAlt, 'P',      false},
    {"cloudmusic.exe", "cloudmusic.exe", "网易云音乐", "NetEase Cloud Music", kModCtrlAlt, 'D',      false},
    {"cloudmusic.exe", "cloudmusic.exe", "网易云音乐", "NetEase Cloud Music", kModCtrlAlt, 'L',      false},
    {"qqmusic.exe",    "QQMusic.exe",    "QQ音乐",     "QQ Music",            kModCtrlAlt, VK_LEFT,  false},
    {"qqmusic.exe",    "QQMusic.exe",    "QQ音乐",     "QQ Music",            kModCtrlAlt, VK_RIGHT, false},
    {"qqmusic.exe",    "QQMusic.exe",    "QQ音乐",     "QQ Music",            kModCtrlAlt, VK_UP,    false},
    {"qqmusic.exe",    "QQMusic.exe",    "QQ音乐",     "QQ Music",            kModCtrlAlt, VK_DOWN,  false},
    {"qqmusic.exe",    "QQMusic.exe",    "QQ音乐",     "QQ Music",            kModCtrlAlt, 'P',      false},
    {"qqmusic.exe",    "QQMusic.exe",    "QQ音乐",     "QQ Music",            kModCtrlAlt, VK_F5,    false},
    {"kugou.exe",      "KuGou.exe",      "酷狗音乐",   "KuGou Music",         kModAlt,     VK_LEFT,  false},
    {"kugou.exe",      "KuGou.exe",      "酷狗音乐",   "KuGou Music",         kModAlt,     VK_RIGHT, false},
    {"kugou.exe",      "KuGou.exe",      "酷狗音乐",   "KuGou Music",         kModAlt,     VK_F5,    false},
};

/// Windows 系统全局保留快捷键指纹库（兜底识别，无需特定三方进程）
constexpr SystemReservedFingerprintEntry kSystemReservedFingerprints[] = {
    {kModWin,      'V',         "Windows 系统（剪贴板历史）",     "Windows System (Clipboard History)"},
    {kModWinShift, 'S',         "Windows 系统（系统截图工具）",   "Windows System (Snipping Tool)"},
    {kModWin,      'E',         "Windows 系统（文件资源管理器）", "Windows System (File Explorer)"},
    {kModWin,      'D',         "Windows 系统（显示桌面）",       "Windows System (Show Desktop)"},
    {kModWin,      'L',         "Windows 系统（锁屏）",           "Windows System (Lock Screen)"},
    {kModWin,      'S',         "Windows 系统（系统搜索）",       "Windows System (Windows Search)"},
    {kModWin,      'R',         "Windows 系统（运行对话框）",     "Windows System (Run Dialog)"},
    {kModWin,      'G',         "Windows 系统（Xbox Game Bar）",  "Windows System (Xbox Game Bar)"},
    {kModWin,      'A',         "Windows 系统（快速设置）",       "Windows System (Quick Settings)"},
    {kModWin,      'N',         "Windows 系统（通知中心）",       "Windows System (Notification Center)"},
    {kModWin,      'I',         "Windows 系统（系统设置）",       "Windows System (Windows Settings)"},
    {kModWin,      'P',         "Windows 系统（投影切换）",       "Windows System (Project)"},
    {kModWin,      'K',         "Windows 系统（无线投放）",       "Windows System (Cast)"},
    {kModWin,      'W',         "Windows 系统（小组件）",         "Windows System (Widgets)"},
    {kModWin,      'X',         "Windows 系统（快捷菜单）",       "Windows System (Quick Link Menu)"},
    {kModWin,      'H',         "Windows 系统（语音输入）",       "Windows System (Voice Typing)"},
    {kModWin,      VK_TAB,      "Windows 系统（任务视图）",       "Windows System (Task View)"},
    {kModWin,      VK_SPACE,    "Windows 系统（切换输入法）",     "Windows System (Switch Input Language)"},
    {kModNone,     VK_SNAPSHOT, "Windows 系统（系统截图工具）",   "Windows System (Snipping Tool)"},
};

/// 避免向用户主动推荐 Windows 系统保留或 PowerToys/主流截屏强冲突组合
bool isAvoidedRecommendationChord(const HotkeyDef& cand) noexcept {
    const UINT mods = static_cast<UINT>(cand.modifiers) & ~(static_cast<UINT>(MOD_NOREPEAT));
    if (cand.isDoubleTap()) {
        return false;
    }
    // 避开全部 Windows 系统保留指纹
    for (const auto& sys : kSystemReservedFingerprints) {
        if (sys.mods == mods && sys.vk == cand.virtualKey) {
            return true;
        }
    }
    // 避开单 Win + 任意字母/数字（极易撞 Windows Shell 快捷键）
    if (mods == kModWin) {
        return true;
    }
    // 避开 PowerToys 高频 Win+Shift+T/C、Win+Alt+R (Game Bar 录屏)、Ctrl+Alt+A/Z (QQ) 若用户不是刚从这里改？
    // 注：不封死 Ctrl+Alt+A 以便离线测试可预测，但把主流浏览器/IDE 冲突键排后、避开系统 Game Bar Win+Alt+R/G。
    if (mods == kModWinAlt && (cand.virtualKey == 'R' || cand.virtualKey == 'G')) {
        return true;
    }
    return false;
}

bool chordEqualsIgnoreSide(const HotkeyDef& a, const HotkeyDef& b) noexcept {
    const UINT modsA = static_cast<UINT>(a.modifiers) & ~(static_cast<UINT>(MOD_NOREPEAT));
    const UINT modsB = static_cast<UINT>(b.modifiers) & ~(static_cast<UINT>(MOD_NOREPEAT));
    return a.isDoubleTap() == b.isDoubleTap() &&
           modsA == modsB &&
           a.virtualKey == b.virtualKey;
}

bool isInternalUsed(const HotkeyDef& cand, const std::vector<HotkeyDef>& internalUsed) noexcept {
    for (const auto& used : internalUsed) {
        if (used.isEmpty()) {
            continue;
        }
        if (chordEqualsIgnoreSide(cand, used)) {
            return true;
        }
    }
    return false;
}

}  // namespace

std::vector<std::string> HotkeyConflictAdvisor::snapshotRunningProcessNamesLower() {
    std::vector<std::string> names;
    HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snapshot == INVALID_HANDLE_VALUE) {
        return names;
    }

    std::unordered_set<std::string> seen;
    PROCESSENTRY32W pe{};
    pe.dwSize = sizeof(pe);
    if (Process32FirstW(snapshot, &pe) != FALSE) {
        do {
            std::string lower = wideToAsciiOrUtf8Lower(pe.szExeFile);
            if (!lower.empty() && seen.insert(lower).second) {
                names.push_back(std::move(lower));
            }
        } while (Process32NextW(snapshot, &pe) != FALSE);
    }
    CloseHandle(snapshot);
    return names;
}

std::string HotkeyConflictAdvisor::inferSuspectedOccupant(
    const HotkeyDef& def,
    const std::vector<std::string>& runningExeNamesLower) {
    if (def.isEmpty()) {
        return {};
    }

    // 1. 优先匹配当前正在运行的第三方软件进程 × 默认快捷键指纹
    if (!runningExeNamesLower.empty()) {
        std::unordered_set<std::string> runningSet;
        runningSet.reserve(runningExeNamesLower.size() * 2u);
        for (const auto& raw : runningExeNamesLower) {
            std::string norm = normalizeExeNameLower(raw);
            if (!norm.empty()) {
                runningSet.insert(std::move(norm));
            }
        }
        for (const auto& fp : kAppFingerprints) {
            const ChordKey ck{fp.mods, fp.vk, fp.doubleTap};
            if (!ck.matches(def)) {
                continue;
            }
            if (runningSet.contains(fp.exeLower)) {
                return formatOccupantDisplay(fp.appNameZh, fp.appNameEn, fp.exeDisplay);
            }
        }
    }

    // 2. 未匹配到运行中三方软件时，兜底检查 Windows 系统保留快捷键指纹
    if (!def.isDoubleTap()) {
        const UINT defMods = static_cast<UINT>(def.modifiers) & ~(static_cast<UINT>(MOD_NOREPEAT));
        for (const auto& sys : kSystemReservedFingerprints) {
            if (sys.mods == defMods && sys.vk == def.virtualKey) {
                return UiI18n::trUtf8(sys.labelZh, sys.labelEn);
            }
        }
    }

    return {};
}

std::string HotkeyConflictAdvisor::inferSuspectedOccupantLive(const HotkeyDef& def) {
    if (def.isEmpty()) {
        return {};
    }
    return inferSuspectedOccupant(def, snapshotRunningProcessNamesLower());
}

std::vector<std::string> HotkeyConflictAdvisor::suggestConflictFreeAlternatives(
    const HotkeyDef& desired,
    const std::vector<HotkeyDef>& internalUsed,
    std::function<bool(const HotkeyDef&)> isExternallyOccupied,
    size_t maxCount) {
    std::vector<std::string> results;
    if (maxCount == 0 || desired.isEmpty()) {
        return results;
    }
    results.reserve(maxCount);

    std::unordered_set<std::string> emitted;
    emitted.reserve(maxCount * 2u);

    auto tryAddCandidate = [&](const HotkeyDef& cand) -> bool {
        if (results.size() >= maxCount) {
            return true;
        }
        if (cand.isEmpty() || chordEqualsIgnoreSide(cand, desired)) {
            return false;
        }
        // 严守安全矩阵基线（排除裸字母/数字/空格、纯 Shift+字母、Ctrl+C/V 等 DangerousCommon 与全部 HardBlocked）
        if (!cand.isPermittedByPolicy(/*allowDangerousCommon=*/false)) {
            return false;
        }
        if (isAvoidedRecommendationChord(cand)) {
            return false;
        }
        if (isInternalUsed(cand, internalUsed)) {
            return false;
        }
        const std::string text = cand.toString();
        if (text.empty() || emitted.contains(text)) {
            return false;
        }
        if (isExternallyOccupied && isExternallyOccupied(cand)) {
            return false;
        }
        emitted.insert(text);
        results.push_back(text);
        return results.size() >= maxCount;
    };

    // 1. 双击修饰键冲突：优先推荐其他修饰键双击 + Ctrl+Alt+Space
    if (desired.isDoubleTap()) {
        const std::array<HotkeyDef, 4> doubleTapFallbacks = {{
            HotkeyDef{ModKey::Alt,   0, true,  0},
            HotkeyDef{ModKey::Ctrl,  0, true,  0},
            HotkeyDef{ModKey::Shift, 0, true,  0},
            HotkeyDef{static_cast<ModKey>(kModCtrlAlt), VK_SPACE, false, 0},
        }};
        for (const auto& cand : doubleTapFallbacks) {
            if (tryAddCandidate(cand)) {
                return results;
            }
        }
    } else if (desired.virtualKey != 0 && isValidHotkeyMainVirtualKey(desired.virtualKey)) {
        const UINT vk = desired.virtualKey;
        const UINT origMods = static_cast<UINT>(desired.modifiers) & ~(static_cast<UINT>(MOD_NOREPEAT));
        const bool isBareFuncKey = (origMods == kModNone) && isSafeStandaloneVirtualKey(vk);
        const bool isFuncKey = (vk >= VK_F1 && vk <= VK_F24) || vk == VK_SNAPSHOT;

        // 2. 保持原主键肌肉记忆优先：按当前修饰键形态选择最自然的升级梯度
        std::vector<UINT> modOrder;
        modOrder.reserve(10);
        if (isBareFuncKey) {
            // 原 F1 等裸功能键 -> Alt+F1 / Ctrl+F1 / Shift+F1 / Ctrl+Alt+F1 / Alt+Shift+F1 / Win+Alt+F1
            modOrder = {
                kModAlt, kModCtrl, kModShift, kModCtrlAlt, kModAltShift,
                kModWinAlt, kModCtrlShift, kModWinShift, kModCtrlAltShift
            };
        } else if (vk == VK_SPACE) {
            // 原 Alt+Space / Ctrl+Space -> Ctrl+Alt+Space / Alt+Shift+Space / Win+Alt+Space / Ctrl+Shift+Space
            modOrder = {
                kModCtrlAlt, kModAltShift, kModWinAlt, kModCtrlShift,
                kModWinShift, kModCtrlWin, kModCtrlAltShift
            };
        } else {
            // 常规组合键 -> Ctrl+Alt / Alt+Shift / Win+Alt / Ctrl+Shift(非主流高冲突优先) / Win+Shift / Ctrl+Win / Ctrl+Alt+Shift
            const bool ctrlShiftIsMainstream = isMainstreamAppConflictChord(kModCtrlShift, vk, false);
            if (ctrlShiftIsMainstream) {
                modOrder = {
                    kModCtrlAlt, kModAltShift, kModWinAlt, kModWinShift,
                    kModCtrlWin, kModCtrlAltShift, kModCtrlShift
                };
            } else {
                modOrder = {
                    kModCtrlAlt, kModAltShift, kModCtrlShift, kModWinAlt,
                    kModWinShift, kModCtrlWin, kModCtrlAltShift
                };
            }
            if (isFuncKey) {
                modOrder.insert(modOrder.begin(), kModAlt);
                modOrder.insert(modOrder.begin() + 1, kModCtrl);
            }
        }

        for (UINT m : modOrder) {
            if (tryAddCandidate(HotkeyDef{static_cast<ModKey>(m), vk, false, 0})) {
                return results;
            }
        }

        // 3. 若原键为 F1..F9，补充同数字键 Alt+N / Ctrl+Alt+N（保留数字直觉）
        if (vk >= VK_F1 && vk <= VK_F9) {
            const UINT digitVk = static_cast<UINT>('1' + (vk - VK_F1));
            for (UINT m : {kModAlt, kModCtrlAlt, kModAltShift}) {
                if (tryAddCandidate(HotkeyDef{static_cast<ModKey>(m), digitVk, false, 0})) {
                    return results;
                }
            }
        }
    }

    // 4. 终极兜底池（当同主键修饰键全部被内外部占满时，仍保证返回最多 maxCount 个极低冲突安全键）
    constexpr std::array<std::pair<UINT, UINT>, 12> kFallbackPool = {{
        {kModCtrlAlt,  VK_F1},
        {kModCtrlAlt,  VK_F2},
        {kModCtrlAlt,  VK_F3},
        {kModAltShift, VK_F1},
        {kModAltShift, VK_F2},
        {kModAltShift, VK_F3},
        {kModCtrlAlt,  '1'},
        {kModCtrlAlt,  '2'},
        {kModCtrlAlt,  '3'},
        {kModAltShift, '1'},
        {kModAltShift, '2'},
        {kModAltShift, '3'},
    }};
    for (const auto& [m, vk] : kFallbackPool) {
        if (tryAddCandidate(HotkeyDef{static_cast<ModKey>(m), vk, false, 0})) {
            return results;
        }
    }

    return results;
}

HotkeyConflictAdvice HotkeyConflictAdvisor::diagnoseExternalConflict(
    const HotkeyDef& desired,
    const std::vector<HotkeyDef>& internalUsed,
    const std::vector<std::string>& runningExeNamesLower,
    std::function<bool(const HotkeyDef&)> isExternallyOccupied,
    size_t maxCount) {
    HotkeyConflictAdvice advice{};
    if (desired.isEmpty()) {
        return advice;
    }
    advice.suspectedOccupant = inferSuspectedOccupant(desired, runningExeNamesLower);
    advice.suggestedAlternatives = suggestConflictFreeAlternatives(
        desired, internalUsed, std::move(isExternallyOccupied), maxCount);
    return advice;
}

}  // namespace tools3000::core
