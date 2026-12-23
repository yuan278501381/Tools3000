// ─────────────────────────────────────────────────────────────────────────────
// KeyboardRemapper.cpp — 统一键盘映射引擎与分应用改键管理器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "keyboard_remapper/KeyboardRemapper.h"
#include "keyboard_remapper/KeyboardRemapperHelpers.h"

#include "core/commands/ActionPipelineEngine.h"
#include "core/config/ConfigManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/WinUtils.h"

#include <shellapi.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <charconv>
#include <cstdio>
#include <cstring>
#include <cwctype>
#include <filesystem>
#include <string_view>

namespace {

struct RemapOutputActionFFI {
    uint8_t kind;
    uint8_t target_mods;
    uint8_t source_mods;
    uint8_t flags;
    uint32_t vk;
    uint32_t payload_index;
};

constexpr uint8_t kActionKeyDown = 1;
constexpr uint8_t kActionKeyUp = 2;
constexpr uint8_t kActionSendCombo = 3;
constexpr uint8_t kActionSendTextIndex = 4;
constexpr uint8_t kActionTapToggleCaps = 5;
constexpr uint8_t kActionTapEscape = 6;
constexpr uint8_t kActionLaunchProgramIndex = 7;
constexpr uint8_t kActionExecCommandIndex = 8;
constexpr uint8_t kActionExecMacroIndex = 9;
constexpr uint8_t kActionExecWorkflowIndex = 10;

static_assert(tools3000::core::KeyboardHook::kModMaskCtrl == tools3000::keyboard_remapper::REMAP_MOD_CTRL,
              "KeyboardHook and KeyboardRemapper Ctrl bit mask mismatch");
static_assert(tools3000::core::KeyboardHook::kModMaskAlt == tools3000::keyboard_remapper::REMAP_MOD_ALT,
              "KeyboardHook and KeyboardRemapper Alt bit mask mismatch");
static_assert(tools3000::core::KeyboardHook::kModMaskShift == tools3000::keyboard_remapper::REMAP_MOD_SHIFT,
              "KeyboardHook and KeyboardRemapper Shift bit mask mismatch");
static_assert(tools3000::core::KeyboardHook::kModMaskWin == tools3000::keyboard_remapper::REMAP_MOD_WIN,
              "KeyboardHook and KeyboardRemapper Win bit mask mismatch");

constexpr std::array<uint32_t, 8> kPhysModSlotVks = {
    VK_LCONTROL,
    VK_RCONTROL,
    VK_LMENU,
    VK_RMENU,
    VK_LSHIFT,
    VK_RSHIFT,
    VK_LWIN,
    VK_RWIN
};
static_assert((1u << 0) == tools3000::core::KeyboardHook::kPhysBitLCtrl);
static_assert((1u << 1) == tools3000::core::KeyboardHook::kPhysBitRCtrl);
static_assert((1u << 2) == tools3000::core::KeyboardHook::kPhysBitLAlt);
static_assert((1u << 3) == tools3000::core::KeyboardHook::kPhysBitRAlt);
static_assert((1u << 4) == tools3000::core::KeyboardHook::kPhysBitLShift);
static_assert((1u << 5) == tools3000::core::KeyboardHook::kPhysBitRShift);
static_assert((1u << 6) == tools3000::core::KeyboardHook::kPhysBitLWin);
static_assert((1u << 7) == tools3000::core::KeyboardHook::kPhysBitRWin);

constexpr uint8_t kPhysPairCtrl =
    tools3000::core::KeyboardHook::kPhysBitLCtrl | tools3000::core::KeyboardHook::kPhysBitRCtrl;
constexpr uint8_t kPhysPairAlt =
    tools3000::core::KeyboardHook::kPhysBitLAlt | tools3000::core::KeyboardHook::kPhysBitRAlt;
constexpr uint8_t kPhysPairShift =
    tools3000::core::KeyboardHook::kPhysBitLShift | tools3000::core::KeyboardHook::kPhysBitRShift;
constexpr uint8_t kPhysPairWin =
    tools3000::core::KeyboardHook::kPhysBitLWin | tools3000::core::KeyboardHook::kPhysBitRWin;

constexpr uint8_t kRuleKindSingleKey = 0;
constexpr uint8_t kRuleKindShortcut = 1;
constexpr uint8_t kRuleKindCapsLayer = 2;
constexpr uint8_t kSingleKeyFlagOnlyWithoutModifiers = 0x01;

constexpr uint8_t kTargetTypeKey = 0;
constexpr uint8_t kTargetTypeCombo = 1;
constexpr uint8_t kTargetTypeText = 2;
constexpr uint8_t kTargetTypeProgram = 3;
constexpr uint8_t kTargetTypeDisabled = 4;
constexpr uint8_t kTargetTypeCommand = 5;
constexpr uint8_t kTargetTypeMacro = 6;
constexpr uint8_t kTargetTypeWorkflow = 7;

constexpr uint32_t kMacroInterStepDelayMs = 12;
constexpr uint32_t kClipboardRestoreWaitMs = 90;
constexpr uint32_t kInterruptibleSleepSliceMs = 10;

using tools3000::keyboard_remapper::detail::RemapperClipboardSlot;
using tools3000::keyboard_remapper::detail::captureClipboardSnapshot;
using tools3000::keyboard_remapper::detail::writeUtf16ToClipboardWithRetry;
using tools3000::keyboard_remapper::detail::restoreClipboardSnapshot;
using tools3000::keyboard_remapper::detail::normalizeNewlinesToLfW;
using tools3000::keyboard_remapper::detail::normalizeNewlinesToCrLfW;

constexpr uint32_t kMaxConsecutiveHookErrors = 5;
constexpr size_t kMaxQueuedTasks = 64;

extern "C" {
RemapperEngine* t3k_remap_create();
void t3k_remap_destroy(RemapperEngine* ptr);
void t3k_remap_set_enabled(RemapperEngine* ptr, uint8_t enabled);
void t3k_remap_reset_state(RemapperEngine* ptr);
uint8_t t3k_remap_has_active_state(const RemapperEngine* ptr);
void t3k_remap_get_trigger_bitmap(const RemapperEngine* ptr, uint64_t* out_words);
void t3k_remap_clear_rules(RemapperEngine* ptr);
void t3k_remap_set_caps_options(
    RemapperEngine* ptr,
    uint8_t caps_layer_enabled,
    uint8_t tap_action_code,
    uint8_t shift_caps_native);
void t3k_remap_add_excluded_app(RemapperEngine* ptr, const uint8_t* exe_utf8, size_t exe_len);
void t3k_remap_add_passthrough_shortcut(RemapperEngine* ptr, uint8_t mods, uint32_t vk);
uint32_t t3k_remap_add_text(RemapperEngine* ptr, const uint8_t* text_utf8, size_t text_len);
uint8_t t3k_remap_get_text(
    const RemapperEngine* ptr,
    uint32_t text_index,
    const uint8_t** out_ptr,
    size_t* out_len);
void t3k_remap_add_rule(
    RemapperEngine* ptr,
    uint8_t rule_kind,
    const uint8_t* app_exe_utf8,
    size_t app_exe_len,
    uint8_t trigger_mods,
    uint32_t trigger_vk,
    uint8_t target_type,
    uint8_t target_mods,
    uint32_t target_vk,
    uint32_t payload_index);
uint8_t t3k_remap_process_key(
    RemapperEngine* ptr,
    uint32_t vk,
    uint8_t is_down,
    uint8_t mods_mask,
    const uint8_t* fg_exe_utf8,
    size_t fg_exe_len,
    RemapOutputActionFFI* out_actions,
    size_t max_actions,
    size_t* out_count);
}

std::string trimAscii(std::string_view sv) {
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

std::string toLowerAscii(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (unsigned char c : sv) {
        out.push_back(static_cast<char>(std::tolower(c)));
    }
    return out;
}

std::string normalizeExeBaseLower(std::string_view raw) {
    std::string s = trimAscii(raw);
    if (!s.empty() && s.front() == '"' && s.back() == '"' && s.size() >= 2) {
        s = s.substr(1, s.size() - 2);
    }
    const size_t pos = s.find_last_of("\\/");
    if (pos != std::string::npos) {
        s = s.substr(pos + 1);
    }
    return toLowerAscii(s);
}

std::string normalizeTapAction(const std::string& raw) {
    const std::string lower = toLowerAscii(raw);
    if (lower == "esc" || lower == "escape") return "esc";
    if (lower == "none" || lower == "disabled") return "none";
    return "toggle_caps";
}

uint8_t tapActionToCode(const std::string& tapAction) {
    const std::string norm = normalizeTapAction(tapAction);
    if (norm == "esc") return 1;
    if (norm == "none") return 2;
    return 0;
}

std::wstring expandEnvVarsW(const std::wstring& raw) {
    if (raw.empty()) return {};
    const DWORD required = ExpandEnvironmentStringsW(raw.c_str(), nullptr, 0);
    if (required == 0 || required > 32768) {
        return raw;
    }
    std::wstring buf(required, L'\0');
    const DWORD written = ExpandEnvironmentStringsW(raw.c_str(), buf.data(), required);
    if (written == 0 || written > required) {
        return raw;
    }
    if (!buf.empty() && buf.back() == L'\0') {
        buf.pop_back();
    }
    return buf;
}

bool endsWithIgnoreCaseW(const std::wstring& value, const std::wstring& suffix) {
    if (value.size() < suffix.size()) return false;
    const size_t offset = value.size() - suffix.size();
    for (size_t i = 0; i < suffix.size(); ++i) {
        if (std::towlower(value[offset + i]) != std::towlower(suffix[i])) {
            return false;
        }
    }
    return true;
}

std::string normalizeRunModeInternal(const std::string& raw) {
    const std::string lower = toLowerAscii(trimAscii(raw));
    if (lower == "toggle_or_run") return "toggle_or_run";
    if (lower == "always_new") return "always_new";
    return "activate_or_run";
}

nlohmann::json normalizeProgramJson(const nlohmann::json& rawProg, const std::string& fallbackPath) {
    std::string path = fallbackPath;
    std::string args;
    std::string workingDir;
    bool hideWindow = true;
    bool runAsAdmin = false;
    std::string runMode = "activate_or_run";

    if (rawProg.is_object()) {
        if (rawProg.contains("path") && rawProg["path"].is_string()) {
            path = trimAscii(rawProg["path"].get<std::string>());
        }
        if (rawProg.contains("args") && rawProg["args"].is_string()) {
            args = rawProg["args"].get<std::string>();
        }
        if (rawProg.contains("workingDir") && rawProg["workingDir"].is_string()) {
            workingDir = trimAscii(rawProg["workingDir"].get<std::string>());
        }
        if (rawProg.contains("hideWindow") && rawProg["hideWindow"].is_boolean()) {
            hideWindow = rawProg["hideWindow"].get<bool>();
        }
        if (rawProg.contains("runAsAdmin") && rawProg["runAsAdmin"].is_boolean()) {
            runAsAdmin = rawProg["runAsAdmin"].get<bool>();
        }
        if (rawProg.contains("runMode") && rawProg["runMode"].is_string()) {
            runMode = normalizeRunModeInternal(rawProg["runMode"].get<std::string>());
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

tools3000::keyboard_remapper::ProgramLaunchSpec parseProgramSpec(const nlohmann::json& rawProg, const std::string& fallbackPath) {
    tools3000::keyboard_remapper::ProgramLaunchSpec spec;
    const nlohmann::json norm = normalizeProgramJson(rawProg, fallbackPath);
    spec.path = norm.value("path", std::string{});
    spec.args = norm.value("args", std::string{});
    spec.workingDir = norm.value("workingDir", std::string{});
    spec.hideWindow = norm.value("hideWindow", true);
    spec.runAsAdmin = norm.value("runAsAdmin", false);
    spec.runMode = norm.value("runMode", std::string("activate_or_run"));
    return spec;
}

nlohmann::json makeRuleItem(
    const char* id,
    const char* trigger,
    const char* targetType,
    const char* targetValue,
    const char* label) {
    return {
        {"id", id},
        {"trigger", trigger},
        {"targetType", targetType},
        {"targetValue", targetValue},
        {"label", label},
        {"enabled", true}
    };
}

nlohmann::json normalizeRuleArray(const nlohmann::json& rawArr, const char* idPrefix) {
    nlohmann::json out = nlohmann::json::array();
    if (!rawArr.is_array()) return out;
    size_t idx = 0;
    for (const auto& item : rawArr) {
        if (!item.is_object()) continue;
        const std::string trigger = trimAscii(
            item.value("trigger", item.value("key", std::string{})));
        if (trigger.empty()) continue;

        std::string targetType = toLowerAscii(item.value("targetType", std::string("key")));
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
            commandParam = trimAscii(item["commandParam"].get<std::string>());
        } else if (item.contains("builtinParam") && item["builtinParam"].is_string()) {
            commandParam = trimAscii(item["builtinParam"].get<std::string>());
        }

        nlohmann::json programObj;
        nlohmann::json macroStepsJson;
        std::string workflowId;
        if (targetType == "program") {
            programObj = normalizeProgramJson(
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
            const auto cmdOpt = tools3000::keyboard_remapper::KeyboardRemapper::parseBuiltinCommandValue(targetValue);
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
            const auto steps = tools3000::keyboard_remapper::KeyboardRemapper::parseMacroStepsJson(rawSteps);
            if (steps.empty()) continue;
            macroStepsJson = tools3000::keyboard_remapper::KeyboardRemapper::serializeMacroStepsJson(steps);
            targetValue = tools3000::keyboard_remapper::KeyboardRemapper::formatMacroStepsSummary(steps);
        } else if (targetType == "workflow") {
            if (item.contains("workflowId") && item["workflowId"].is_string()) {
                workflowId = trimAscii(item["workflowId"].get<std::string>());
            }
            if (workflowId.empty()) {
                workflowId = trimAscii(targetValue);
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

nlohmann::json normalizeExcludedApps(const nlohmann::json& rawArr) {
    nlohmann::json cleaned = nlohmann::json::array();
    if (!rawArr.is_array()) return cleaned;
    for (const auto& item : rawArr) {
        if (!item.is_string()) continue;
        const std::string exe = normalizeExeBaseLower(item.get<std::string>());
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

nlohmann::json normalizePassthroughShortcuts(const nlohmann::json& rawArr) {
    nlohmann::json cleaned = nlohmann::json::array();
    if (!rawArr.is_array()) return cleaned;
    std::vector<std::pair<uint8_t, uint32_t>> seenKeys;
    for (const auto& item : rawArr) {
        if (!item.is_string()) continue;
        const std::string text = trimAscii(item.get<std::string>());
        if (text.empty()) continue;
        uint8_t mods = 0;
        uint32_t vk = 0;
        if (!tools3000::keyboard_remapper::KeyboardRemapper::parseComboString(text, mods, vk)) {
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

}  // namespace

namespace tools3000::keyboard_remapper {

KeyboardRemapper& KeyboardRemapper::instance() {
    static KeyboardRemapper inst;
    return inst;
}

KeyboardRemapper::~KeyboardRemapper() {
    shutdown();
}

nlohmann::json KeyboardRemapper::buildPresetCapsRules(const std::string& presetId) {
    if (presetId == "arrows_vim") {
        return nlohmann::json::array({
            makeRuleItem("vim-h", "H", "key", "Left", "Left"),
            makeRuleItem("vim-j", "J", "key", "Down", "Down"),
            makeRuleItem("vim-k", "K", "key", "Up", "Up"),
            makeRuleItem("vim-l", "L", "key", "Right", "Right"),
            makeRuleItem("vim-0", "0", "key", "Home", "Home"),
            makeRuleItem("vim-4", "4", "key", "End", "End"),
            makeRuleItem("vim-x", "X", "key", "Delete", "Delete"),
            makeRuleItem("vim-u", "U", "combo", "Ctrl+Z", "Undo"),
            makeRuleItem("vim-w", "W", "combo", "Ctrl+Right", "Next Word"),
            makeRuleItem("vim-b", "B", "combo", "Ctrl+Left", "Prev Word"),
        });
    }
    if (presetId == "arrows_esdf") {
        return nlohmann::json::array({
            makeRuleItem("esdf-e", "E", "key", "Up", "Up"),
            makeRuleItem("esdf-d", "D", "key", "Down", "Down"),
            makeRuleItem("esdf-s", "S", "key", "Left", "Left"),
            makeRuleItem("esdf-f", "F", "key", "Right", "Right"),
            makeRuleItem("esdf-w", "W", "key", "Home", "Home"),
            makeRuleItem("esdf-r", "R", "key", "End", "End"),
            makeRuleItem("esdf-a", "A", "key", "Backspace", "Backspace"),
            makeRuleItem("esdf-g", "G", "key", "Delete", "Delete"),
        });
    }
    return nlohmann::json::array({
        makeRuleItem("ijkl-i", "I", "key", "Up", "Up"),
        makeRuleItem("ijkl-k", "K", "key", "Down", "Down"),
        makeRuleItem("ijkl-j", "J", "key", "Left", "Left"),
        makeRuleItem("ijkl-l", "L", "key", "Right", "Right"),
        makeRuleItem("ijkl-u", "U", "key", "Home", "Home"),
        makeRuleItem("ijkl-o", "O", "key", "End", "End"),
        makeRuleItem("ijkl-h", "H", "key", "Backspace", "Backspace"),
        makeRuleItem("ijkl-semi", ";", "key", "Delete", "Delete"),
        makeRuleItem("ijkl-p", "P", "key", "PgUp", "Page Up"),
        makeRuleItem("ijkl-n", "N", "key", "PgDn", "Page Down"),
    });
}

nlohmann::json KeyboardRemapper::buildDefaultSettingsJson() {
    return {
        {"enabled", false},
        {"excludedApps", nlohmann::json::array({
            "cs2.exe", "dota2.exe", "valorant.exe", "mstsc.exe", "vmware.exe"
        })},
        {"passthroughShortcuts", nlohmann::json::array()},
        {"keyRules", nlohmann::json::array()},
        {"shortcutRules", nlohmann::json::array()},
        {"capsLayer", {
            {"enabled", true},
            {"tapAction", "toggle_caps"},
            {"shiftCapsTogglesNative", true},
            {"rules", buildPresetCapsRules("arrows_ijkl")}
        }},
        {"appProfiles", nlohmann::json::array({
            {
                {"id", "vscode"},
                {"name", "VS Code"},
                {"processName", "code.exe"},
                {"enabled", true},
                {"keyRules", nlohmann::json::array()},
                {"shortcutRules", nlohmann::json::array()},
                {"capsRules", nlohmann::json::array({
                    makeRuleItem("vscode-r", "R", "key", "F2", "Rename Symbol"),
                    makeRuleItem("vscode-d", "D", "combo", "Ctrl+D", "Select Next Occurrence"),
                    makeRuleItem("vscode-f", "F", "combo", "Ctrl+Shift+F", "Search Workspace")
                })}
            }
        })}
    };
}

uint32_t KeyboardRemapper::parseKeyNameToVk(const std::string& keyName) {
    return detail::parseKeyNameToVkImpl(keyName);
}

std::string KeyboardRemapper::formatVkToKeyName(uint32_t vk) {
    return detail::formatVkToKeyNameImpl(vk);
}

bool KeyboardRemapper::isExtendedFunctionKeyVk(uint32_t vk) noexcept {
    return detail::isExtendedFunctionKeyVkImpl(vk);
}

bool KeyboardRemapper::isInternalInjectedExtraInfo(ULONG_PTR extraInfo) noexcept {
    return extraInfo == kRemapperInjectedTag ||
           tools3000::core::KeyboardHook::isInternalSyntheticKeyboardExtraInfo(extraInfo);
}

bool KeyboardRemapper::shouldAcceptLowLevelKeyEvent(const KBDLLHOOKSTRUCT& data) noexcept {
    static const bool s_allowInjectedEnv =
        (GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", nullptr, 0) > 0);
    return detail::shouldAcceptLowLevelKeyEventImpl(
        data, isInternalInjectedExtraInfo(data.dwExtraInfo), s_allowInjectedEnv);
}

bool KeyboardRemapper::parseComboString(const std::string& comboStr, uint8_t& outMods, uint32_t& outVk) {
    return detail::parseComboStringImpl(comboStr, outMods, outVk);
}

bool KeyboardRemapper::isOsProtectedCombo(uint8_t mods, uint32_t vk) noexcept {
    if (vk == VK_DELETE &&
        (mods & (REMAP_MOD_CTRL | REMAP_MOD_ALT)) == (REMAP_MOD_CTRL | REMAP_MOD_ALT)) {
        return true;
    }
    if (vk == static_cast<uint32_t>('L') && (mods & REMAP_MOD_WIN) != 0) {
        return true;
    }
    return false;
}

std::optional<tools3000::core::BuiltinCommand> KeyboardRemapper::parseBuiltinCommandValue(
    const std::string& raw) noexcept {
    const std::string trimmed = trimAscii(raw);
    if (trimmed.empty()) return std::nullopt;
    const std::string lower = toLowerAscii(trimmed);
    if (lower == "translate_in_place" || lower == "preset.translate_replace") {
        return tools3000::core::BuiltinCommand::TranslateInPlaceReplace;
    }
    if (lower == "convert_chinese_script" || lower == "zh_convert" || lower == "preset.zh_convert_replace") {
        return tools3000::core::BuiltinCommand::ConvertChineseScript;
    }
    if (lower == "super_panel" || lower == "superpanel") {
        return tools3000::core::BuiltinCommand::OpenSuperPanel;
    }
    if (lower == "capture_ocr" || lower == "preset.capture_ocr_copy") {
        return tools3000::core::BuiltinCommand::CaptureRegionOcr;
    }
    if (lower == "capture_translate" || lower == "preset.capture_translate") {
        return tools3000::core::BuiltinCommand::CaptureRegionTranslate;
    }
    if (lower == "execute_workflow" || lower == "workflow") {
        return tools3000::core::BuiltinCommand::ExecuteWorkflow;
    }
    if (lower == "open_todo" || lower == "todo") {
        return tools3000::core::BuiltinCommand::OpenTodo;
    }
    if (trimmed.size() > 1 && trimmed.front() == '0') return std::nullopt;
    for (char ch : trimmed) {
        if (ch < '0' || ch > '9') return std::nullopt;
    }
    int idx = -1;
    const auto [end, ec] = std::from_chars(trimmed.data(), trimmed.data() + trimmed.size(), idx);
    if (ec != std::errc{} || end != trimmed.data() + trimmed.size()) {
        return std::nullopt;
    }
    if (!tools3000::core::isValidBuiltinCommandIndex(idx)) {
        return std::nullopt;
    }
    return static_cast<tools3000::core::BuiltinCommand>(idx);
}

bool KeyboardRemapper::isForegroundMenuActive() noexcept {
    HWND fg = GetForegroundWindow();
    if (fg) {
        DWORD fgTid = GetWindowThreadProcessId(fg, nullptr);
        if (fgTid != 0) {
            GUITHREADINFO gti{};
            gti.cbSize = sizeof(GUITHREADINFO);
            if (GetGUIThreadInfo(fgTid, &gti)) {
                constexpr DWORD kMenuFlags = GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE;
                if ((gti.flags & kMenuFlags) != 0) {
                    return true;
                }
            }
        }
    }
    // 兼顾部分应用不置位 GUI_INMENUMODE 的标准原生弹出右键菜单 (#32768)
    HWND popupMenu = FindWindowExW(nullptr, nullptr, L"#32768", nullptr);
    return popupMenu != nullptr && IsWindowVisible(popupMenu) != FALSE;
}

void KeyboardRemapper::ensureEngineLocked() {
    if (!m_engine) {
        m_engine = t3k_remap_create();
    }
}

void KeyboardRemapper::loadFromConfigLocked() {
    m_settings = buildDefaultSettingsJson();
    auto& cfg = tools3000::core::ConfigManager::instance();

    // 一次性幂等迁移：老版本 /capsLayer 配置无损迁入 /keyboardRemapper 并清理旧键
    if (!cfg.has("/keyboardRemapper") && cfg.has("/capsLayer")) {
        const auto legacy = cfg.get<nlohmann::json>("/capsLayer", nlohmann::json::object());
        if (legacy.is_object()) {
            bool legacyEnabled = legacy.value("enabled", false);
            if (cfg.has("/plugins/caps_layer/enabled")) {
                legacyEnabled = cfg.get<bool>("/plugins/caps_layer/enabled", legacyEnabled);
            }
            m_settings["enabled"] = legacyEnabled;
            if (legacy.contains("excludedApps") && legacy["excludedApps"].is_array()) {
                m_settings["excludedApps"] = normalizeExcludedApps(legacy["excludedApps"]);
            }
            m_settings["capsLayer"]["enabled"] = true;
            if (legacy.contains("tapAction") && legacy["tapAction"].is_string()) {
                m_settings["capsLayer"]["tapAction"] = normalizeTapAction(legacy["tapAction"].get<std::string>());
            }
            if (legacy.contains("shiftCapsTogglesNative") && legacy["shiftCapsTogglesNative"].is_boolean()) {
                m_settings["capsLayer"]["shiftCapsTogglesNative"] = legacy["shiftCapsTogglesNative"].get<bool>();
            }
            if (legacy.contains("globalMappings") && legacy["globalMappings"].is_array()) {
                m_settings["capsLayer"]["rules"] = normalizeRuleArray(legacy["globalMappings"], "caps");
            }
            if (legacy.contains("appProfiles") && legacy["appProfiles"].is_array()) {
                nlohmann::json profiles = nlohmann::json::array();
                for (const auto& p : legacy["appProfiles"]) {
                    if (!p.is_object()) continue;
                    profiles.push_back({
                        {"id", p.value("id", std::string("app"))},
                        {"name", p.value("name", p.value("processName", std::string("App")))},
                        {"processName", normalizeExeBaseLower(p.value("processName", std::string{}))},
                        {"enabled", p.value("enabled", true)},
                        {"keyRules", nlohmann::json::array()},
                        {"shortcutRules", nlohmann::json::array()},
                        {"capsRules", normalizeRuleArray(p.value("mappings", nlohmann::json::array()), "caps")}
                    });
                }
                m_settings["appProfiles"] = std::move(profiles);
            }
            saveToConfigLocked();
            cfg.remove("/capsLayer");
            cfg.remove("/plugins/caps_layer");
            LOG_INFO("[KeyboardRemapper] Migrated legacy capsLayer configuration to /keyboardRemapper");
            return;
        }
    }

    const auto saved = cfg.get<nlohmann::json>("/keyboardRemapper", nlohmann::json::object());
    if (saved.is_object()) {
        if (saved.contains("enabled") && saved["enabled"].is_boolean()) {
            m_settings["enabled"] = saved["enabled"].get<bool>();
        }
        if (saved.contains("excludedApps") && saved["excludedApps"].is_array()) {
            m_settings["excludedApps"] = normalizeExcludedApps(saved["excludedApps"]);
        }
        if (saved.contains("passthroughShortcuts") && saved["passthroughShortcuts"].is_array()) {
            m_settings["passthroughShortcuts"] = normalizePassthroughShortcuts(saved["passthroughShortcuts"]);
        }
        if (saved.contains("keyRules") && saved["keyRules"].is_array()) {
            m_settings["keyRules"] = normalizeRuleArray(saved["keyRules"], "key");
        }
        if (saved.contains("shortcutRules") && saved["shortcutRules"].is_array()) {
            m_settings["shortcutRules"] = normalizeRuleArray(saved["shortcutRules"], "sc");
        }
        if (saved.contains("capsLayer") && saved["capsLayer"].is_object()) {
            const auto& cl = saved["capsLayer"];
            if (cl.contains("enabled") && cl["enabled"].is_boolean()) {
                m_settings["capsLayer"]["enabled"] = cl["enabled"].get<bool>();
            }
            if (cl.contains("tapAction") && cl["tapAction"].is_string()) {
                m_settings["capsLayer"]["tapAction"] = normalizeTapAction(cl["tapAction"].get<std::string>());
            }
            if (cl.contains("shiftCapsTogglesNative") && cl["shiftCapsTogglesNative"].is_boolean()) {
                m_settings["capsLayer"]["shiftCapsTogglesNative"] = cl["shiftCapsTogglesNative"].get<bool>();
            }
            if (cl.contains("rules") && cl["rules"].is_array()) {
                m_settings["capsLayer"]["rules"] = normalizeRuleArray(cl["rules"], "caps");
            }
        }
        if (saved.contains("appProfiles") && saved["appProfiles"].is_array()) {
            nlohmann::json profiles = nlohmann::json::array();
            for (const auto& p : saved["appProfiles"]) {
                if (!p.is_object()) continue;
                profiles.push_back({
                    {"id", p.value("id", std::string("app"))},
                    {"name", p.value("name", p.value("processName", std::string("App")))},
                    {"processName", normalizeExeBaseLower(p.value("processName", std::string{}))},
                    {"enabled", p.value("enabled", true)},
                    {"keyRules", normalizeRuleArray(p.value("keyRules", nlohmann::json::array()), "key")},
                    {"shortcutRules", normalizeRuleArray(p.value("shortcutRules", nlohmann::json::array()), "sc")},
                    {"capsRules", normalizeRuleArray(p.value("capsRules", nlohmann::json::array()), "caps")}
                });
            }
            m_settings["appProfiles"] = std::move(profiles);
        }
    }

    bool enabled = m_settings.value("enabled", false);
    if (cfg.has("/plugins/keyboard_remapper/enabled")) {
        enabled = cfg.get<bool>("/plugins/keyboard_remapper/enabled", enabled);
    }
    m_settings["enabled"] = enabled;
}

void KeyboardRemapper::saveToConfigLocked() const {
    auto& cfg = tools3000::core::ConfigManager::instance();
    nlohmann::json patch = nlohmann::json::object();
    patch["keyboardRemapper"] = m_settings;
    patch["plugins"]["keyboard_remapper"]["enabled"] = m_settings.value("enabled", false);
    // RFC 7396 语义安全（Issue #416 审计）：m_settings 中全部可变集合（excludedApps / passthroughShortcuts /
    // keyRules / shortcutRules / capsLayer.rules / appProfiles）均为 JSON 数组（整数组替换），capsLayer 为固定
    // 4 键 Schema 对象且双键 enabled 同步提交，无“省略键表示删除”的动态 Map。
    cfg.mergePatch(patch, "/keyboardRemapper");
}

void KeyboardRemapper::rebuildRustRulesLocked() {
    std::lock_guard engLock(m_engineMutex);
    const bool enabled = m_settings.value("enabled", false);
    if (!enabled && !m_engine) {
        m_enabled.store(false, std::memory_order_release);
        for (auto& w : m_triggerVkBitmap) {
            w.store(0, std::memory_order_release);
        }
        return;
    }

    ensureEngineLocked();
    t3k_remap_clear_rules(m_engine);
    m_programTable.clear();
    m_commandTable.clear();
    m_macroTable.clear();
    m_workflowTable.clear();
    bool hasPlainEscWindowCmd = false;
    bool excludesSelfProcess = false;

    const auto capsObj = m_settings.value("capsLayer", nlohmann::json::object());
    const bool capsLayerEnabled = capsObj.value("enabled", true);
    t3k_remap_set_caps_options(
        m_engine,
        capsLayerEnabled ? 1 : 0,
        tapActionToCode(capsObj.value("tapAction", std::string("toggle_caps"))),
        capsObj.value("shiftCapsTogglesNative", true) ? 1 : 0);

    if (m_settings.contains("excludedApps") && m_settings["excludedApps"].is_array()) {
        for (const auto& item : m_settings["excludedApps"]) {
            if (!item.is_string()) continue;
            const std::string exe = item.get<std::string>();
            if (!exe.empty()) {
                if (exe == "tools3000.exe") {
                    excludesSelfProcess = true;
                }
                t3k_remap_add_excluded_app(
                    m_engine,
                    reinterpret_cast<const uint8_t*>(exe.data()),
                    exe.size());
            }
        }
    }

    if (m_settings.contains("passthroughShortcuts") && m_settings["passthroughShortcuts"].is_array()) {
        for (const auto& item : m_settings["passthroughShortcuts"]) {
            if (!item.is_string()) continue;
            uint8_t ptMods = 0;
            uint32_t ptVk = 0;
            if (parseComboString(item.get<std::string>(), ptMods, ptVk)) {
                t3k_remap_add_passthrough_shortcut(m_engine, ptMods, ptVk);
            }
        }
    }

    auto registerRuleList = [&](uint8_t ruleKind, const std::string& appExe, const nlohmann::json& list) {
        if (!list.is_array()) return;
        const uint8_t* appPtr = appExe.empty()
            ? nullptr
            : reinterpret_cast<const uint8_t*>(appExe.data());
        const size_t appLen = appExe.size();

        for (const auto& item : list) {
            if (!item.is_object() || !item.value("enabled", true)) continue;

            uint8_t triggerMods = 0;
            uint32_t triggerVk = 0;
            const std::string triggerStr = item.value("trigger", std::string{});
            if (ruleKind == kRuleKindShortcut) {
                if (!parseComboString(triggerStr, triggerMods, triggerVk) || triggerMods == 0) {
                    continue;
                }
                if (isOsProtectedCombo(triggerMods, triggerVk)) {
                    continue;
                }
            } else {
                triggerVk = parseKeyNameToVk(triggerStr);
                if (triggerVk == 0) continue;
                if (ruleKind == kRuleKindSingleKey && item.value("onlyWithoutModifiers", false)) {
                    triggerMods = kSingleKeyFlagOnlyWithoutModifiers;
                }
            }

            const std::string targetType = toLowerAscii(item.value("targetType", std::string("key")));
            const std::string targetStr = item.value("targetValue", std::string{});

            if (targetType == "disabled") {
                t3k_remap_add_rule(
                    m_engine, ruleKind, appPtr, appLen,
                    triggerMods, triggerVk, kTargetTypeDisabled, 0, 0, 0);
            } else if (targetType == "builtin" || targetType == "command") {
                const auto cmdOpt = parseBuiltinCommandValue(targetStr);
                if (!cmdOpt) continue;
                BuiltinCommandSpec spec;
                spec.command = *cmdOpt;
                spec.param = trimAscii(item.value("commandParam", item.value("builtinParam", std::string{})));
                const uint32_t cmdIdx = static_cast<uint32_t>(m_commandTable.size());
                m_commandTable.push_back(std::move(spec));
                const uint8_t repeatableFlag =
                    tools3000::core::isRepeatableBuiltinCommand(*cmdOpt) ? 1u : 0u;
                t3k_remap_add_rule(
                    m_engine, ruleKind, appPtr, appLen,
                    triggerMods, triggerVk, kTargetTypeCommand, repeatableFlag, 0, cmdIdx);
                if (ruleKind == kRuleKindSingleKey && triggerVk == VK_ESCAPE &&
                    tools3000::core::isWindowManagementBuiltinCommand(*cmdOpt)) {
                    hasPlainEscWindowCmd = true;
                }
            } else if (targetType == "program") {
                const ProgramLaunchSpec spec = parseProgramSpec(
                    item.contains("program") ? item["program"] : nlohmann::json::object(),
                    targetStr);
                if (spec.path.empty()) continue;
                const uint32_t progIdx = static_cast<uint32_t>(m_programTable.size());
                m_programTable.push_back(spec);
                t3k_remap_add_rule(
                    m_engine, ruleKind, appPtr, appLen,
                    triggerMods, triggerVk, kTargetTypeProgram, 0, 0, progIdx);
            } else if (targetType == "macro") {
                const auto steps = parseMacroStepsJson(
                    item.contains("macroSteps") ? item["macroSteps"] : nlohmann::json::array());
                if (steps.empty()) continue;
                MacroSequenceSpec seqSpec;
                seqSpec.steps = steps;
                const uint32_t macroIdx = static_cast<uint32_t>(m_macroTable.size());
                m_macroTable.push_back(std::move(seqSpec));
                t3k_remap_add_rule(
                    m_engine, ruleKind, appPtr, appLen,
                    triggerMods, triggerVk, kTargetTypeMacro, 0, 0, macroIdx);
            } else if (targetType == "workflow") {
                std::string wfId = trimAscii(item.value("workflowId", targetStr));
                if (wfId.empty()) continue;
                const uint32_t wfIdx = static_cast<uint32_t>(m_workflowTable.size());
                m_workflowTable.push_back(std::move(wfId));
                t3k_remap_add_rule(
                    m_engine, ruleKind, appPtr, appLen,
                    triggerMods, triggerVk, kTargetTypeWorkflow, 0, 0, wfIdx);
            } else if (targetType == "text") {
                if (targetStr.empty()) continue;
                const uint32_t textIdx = t3k_remap_add_text(
                    m_engine,
                    reinterpret_cast<const uint8_t*>(targetStr.data()),
                    targetStr.size());
                if (textIdx != UINT32_MAX) {
                    t3k_remap_add_rule(
                        m_engine, ruleKind, appPtr, appLen,
                        triggerMods, triggerVk, kTargetTypeText, 0, 0, textIdx);
                }
            } else if (targetType == "combo") {
                uint8_t targetMods = 0;
                uint32_t targetVk = 0;
                if (parseComboString(targetStr, targetMods, targetVk)) {
                    t3k_remap_add_rule(
                        m_engine, ruleKind, appPtr, appLen,
                        triggerMods, triggerVk, kTargetTypeCombo, targetMods, targetVk, 0);
                }
            } else {
                const uint32_t targetVk = parseKeyNameToVk(targetStr);
                if (targetVk != 0) {
                    t3k_remap_add_rule(
                        m_engine, ruleKind, appPtr, appLen,
                        triggerMods, triggerVk, kTargetTypeKey, 0, targetVk, 0);
                }
            }
        }
    };

    registerRuleList(kRuleKindSingleKey, "", m_settings.value("keyRules", nlohmann::json::array()));
    registerRuleList(kRuleKindShortcut, "", m_settings.value("shortcutRules", nlohmann::json::array()));
    if (capsObj.contains("rules")) {
        registerRuleList(kRuleKindCapsLayer, "", capsObj["rules"]);
    }

    if (m_settings.contains("appProfiles") && m_settings["appProfiles"].is_array()) {
        for (const auto& prof : m_settings["appProfiles"]) {
            if (!prof.is_object() || !prof.value("enabled", true)) continue;
            const std::string proc = normalizeExeBaseLower(prof.value("processName", std::string{}));
            if (proc.empty()) continue;
            registerRuleList(kRuleKindSingleKey, proc, prof.value("keyRules", nlohmann::json::array()));
            registerRuleList(kRuleKindShortcut, proc, prof.value("shortcutRules", nlohmann::json::array()));
            registerRuleList(kRuleKindCapsLayer, proc, prof.value("capsRules", nlohmann::json::array()));
        }
    }

    uint64_t bitmap[4] = {0, 0, 0, 0};
    t3k_remap_get_trigger_bitmap(m_engine, bitmap);
    for (size_t i = 0; i < 4; ++i) {
        m_triggerVkBitmap[i].store(bitmap[i], std::memory_order_release);
    }

    t3k_remap_set_enabled(m_engine, enabled ? 1 : 0);
    m_hasActiveState.store(false, std::memory_order_release);
    m_resetGeneration.fetch_add(1, std::memory_order_acq_rel);
    m_activeStrippedPhysBits.store(0, std::memory_order_release);
    {
        std::lock_guard tLock(m_taskMutex);
        m_taskQueue.clear();
    }
    m_hasPlainEscWindowCmd.store(hasPlainEscWindowCmd, std::memory_order_release);
    m_excludesSelfProcess.store(excludesSelfProcess, std::memory_order_release);
    m_circuitBreakerTripped.store(false, std::memory_order_release);
    m_consecutiveHookErrors.store(0, std::memory_order_release);
    m_enabled.store(enabled, std::memory_order_release);
}

bool KeyboardRemapper::isTriggerVkWatchedFast(uint32_t vk) const noexcept {
    if (vk == 0 || vk >= 256) return false;
    const uint64_t word = m_triggerVkBitmap[vk / 64].load(std::memory_order_acquire);
    return (word & (1ULL << (vk % 64))) != 0;
}

void KeyboardRemapper::startInjectorWorkerLocked() {
    std::lock_guard wLock(m_workerLifecycleMutex);
    if (m_workerRunning.load(std::memory_order_acquire)) {
        return;
    }
    m_workerRunning.store(true, std::memory_order_release);
    m_injectorThread = std::thread(&KeyboardRemapper::injectorWorkerLoop, this);
}

void KeyboardRemapper::stopInjectorWorker() {
    std::thread toJoin;
    {
        std::lock_guard wLock(m_workerLifecycleMutex);
        m_resetGeneration.fetch_add(1, std::memory_order_acq_rel);
        m_activeStrippedPhysBits.store(0, std::memory_order_release);
        if (!m_workerRunning.exchange(false, std::memory_order_acq_rel)) {
            m_strippedTracker.reset();
            return;
        }
        {
            std::lock_guard tLock(m_taskMutex);
            m_taskQueue.clear();
        }
        m_taskCv.notify_all();
        toJoin = std::move(m_injectorThread);
    }
    if (toJoin.joinable() && toJoin.get_id() != std::this_thread::get_id()) {
        toJoin.join();
    }
    m_strippedTracker.reset();
    m_activeStrippedPhysBits.store(0, std::memory_order_release);
}

void KeyboardRemapper::initialize() {
    bool shouldRun = false;
    {
        std::lock_guard lock(m_stateMutex);
        if (m_initialized) return;
        loadFromConfigLocked();
        rebuildRustRulesLocked();
        shouldRun = m_settings.value("enabled", false);
        m_initialized = true;
    }
    if (shouldRun) {
        startInjectorWorkerLocked();
        LOG_INFO("[KeyboardRemapper] Initialized in enabled mode");
    } else {
        LOG_DEBUG("[KeyboardRemapper] Initialized in default-off zero-footprint mode");
    }
}

void KeyboardRemapper::shutdown() {
    m_enabled.store(false, std::memory_order_release);
    m_hasActiveState.store(false, std::memory_order_release);
    for (auto& w : m_triggerVkBitmap) {
        w.store(0, std::memory_order_release);
    }
    stopInjectorWorker();
    {
        std::lock_guard engLock(m_engineMutex);
        if (m_engine) {
            t3k_remap_destroy(m_engine);
            m_engine = nullptr;
        }
        m_programTable.clear();
        m_commandTable.clear();
        m_macroTable.clear();
        m_workflowTable.clear();
    }
    m_hasPlainEscWindowCmd.store(false, std::memory_order_release);
    m_excludesSelfProcess.store(false, std::memory_order_release);
    {
        std::lock_guard lock(m_stateMutex);
        m_initialized = false;
    }
}

bool KeyboardRemapper::setEnabled(bool enabled) {
    {
        std::lock_guard lock(m_stateMutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        m_settings["enabled"] = enabled;
        saveToConfigLocked();
        rebuildRustRulesLocked();
    }
    if (enabled) {
        startInjectorWorkerLocked();
        LOG_INFO("[KeyboardRemapper] Enabled by user");
    } else {
        stopInjectorWorker();
        LOG_INFO("[KeyboardRemapper] Disabled by user; worker stopped and zero-footprint restored");
    }
    pushStateChangedEvents(enabled);
    return true;
}

void KeyboardRemapper::updateForegroundProcess(const std::string& processName) {
    const std::string norm = normalizeExeBaseLower(processName);
    std::lock_guard lock(m_fgMutex);
    m_cachedFgExeLower = norm;
}

void KeyboardRemapper::resetRuntimeState() {
    m_hasActiveState.store(false, std::memory_order_release);
    m_resetGeneration.fetch_add(1, std::memory_order_acq_rel);
    m_activeStrippedPhysBits.store(0, std::memory_order_release);
    {
        std::lock_guard tLock(m_taskMutex);
        m_taskQueue.clear();
    }
    std::lock_guard engLock(m_engineMutex);
    if (m_engine) {
        t3k_remap_reset_state(m_engine);
    }
}

nlohmann::json KeyboardRemapper::getSettingsJson() const {
    std::lock_guard lock(m_stateMutex);
    nlohmann::json out = m_settings.is_object() && !m_settings.empty()
        ? m_settings
        : buildDefaultSettingsJson();
    out["circuitBreakerTripped"] = m_circuitBreakerTripped.load(std::memory_order_acquire);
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

nlohmann::json KeyboardRemapper::updateSettings(const nlohmann::json& params) {
    if (!params.is_object()) {
        return {{"success", false}, {"error", "invalid params"}};
    }

    bool enabled = false;
    bool prevEnabled = false;
    nlohmann::json snapshot;
    {
        std::lock_guard lock(m_stateMutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        prevEnabled = m_settings.value("enabled", false);

        if (params.contains("enabled") && params["enabled"].is_boolean()) {
            m_settings["enabled"] = params["enabled"].get<bool>();
        }
        if (params.contains("excludedApps") && params["excludedApps"].is_array()) {
            m_settings["excludedApps"] = normalizeExcludedApps(params["excludedApps"]);
        }
        if (params.contains("passthroughShortcuts") && params["passthroughShortcuts"].is_array()) {
            m_settings["passthroughShortcuts"] = normalizePassthroughShortcuts(params["passthroughShortcuts"]);
        }
        if (params.contains("keyRules") && params["keyRules"].is_array()) {
            m_settings["keyRules"] = normalizeRuleArray(params["keyRules"], "key");
        }
        if (params.contains("shortcutRules") && params["shortcutRules"].is_array()) {
            m_settings["shortcutRules"] = normalizeRuleArray(params["shortcutRules"], "sc");
        }
        if (params.contains("capsLayer") && params["capsLayer"].is_object()) {
            const auto& cl = params["capsLayer"];
            if (!m_settings.contains("capsLayer") || !m_settings["capsLayer"].is_object()) {
                m_settings["capsLayer"] = buildDefaultSettingsJson()["capsLayer"];
            }
            if (cl.contains("enabled") && cl["enabled"].is_boolean()) {
                m_settings["capsLayer"]["enabled"] = cl["enabled"].get<bool>();
            }
            if (cl.contains("tapAction") && cl["tapAction"].is_string()) {
                m_settings["capsLayer"]["tapAction"] = normalizeTapAction(cl["tapAction"].get<std::string>());
            }
            if (cl.contains("shiftCapsTogglesNative") && cl["shiftCapsTogglesNative"].is_boolean()) {
                m_settings["capsLayer"]["shiftCapsTogglesNative"] = cl["shiftCapsTogglesNative"].get<bool>();
            }
            if (cl.contains("rules") && cl["rules"].is_array()) {
                m_settings["capsLayer"]["rules"] = normalizeRuleArray(cl["rules"], "caps");
            }
        }
        if (params.contains("appProfiles") && params["appProfiles"].is_array()) {
            nlohmann::json profiles = nlohmann::json::array();
            for (const auto& p : params["appProfiles"]) {
                if (!p.is_object()) continue;
                profiles.push_back({
                    {"id", p.value("id", std::string("app"))},
                    {"name", p.value("name", p.value("processName", std::string("App")))},
                    {"processName", normalizeExeBaseLower(p.value("processName", std::string{}))},
                    {"enabled", p.value("enabled", true)},
                    {"keyRules", normalizeRuleArray(p.value("keyRules", nlohmann::json::array()), "key")},
                    {"shortcutRules", normalizeRuleArray(p.value("shortcutRules", nlohmann::json::array()), "sc")},
                    {"capsRules", normalizeRuleArray(p.value("capsRules", nlohmann::json::array()), "caps")}
                });
            }
            m_settings["appProfiles"] = std::move(profiles);
        }

        enabled = m_settings.value("enabled", false);
        saveToConfigLocked();
        rebuildRustRulesLocked();
        snapshot = m_settings;
    }

    if (enabled) {
        startInjectorWorkerLocked();
    } else {
        stopInjectorWorker();
    }
    if (enabled != prevEnabled) {
        pushStateChangedEvents(enabled);
    } else {
        tools3000::core::MessageBridge::instance().pushEvent("keyboardRemapper:stateChanged", snapshot);
    }
    snapshot["success"] = true;
    return snapshot;
}

nlohmann::json KeyboardRemapper::applyPreset(const std::string& presetId) {
    const std::string id = (presetId == "arrows_vim" || presetId == "arrows_esdf")
        ? presetId
        : std::string("arrows_ijkl");

    nlohmann::json snapshot;
    {
        std::lock_guard lock(m_stateMutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        if (!m_settings.contains("capsLayer") || !m_settings["capsLayer"].is_object()) {
            m_settings["capsLayer"] = buildDefaultSettingsJson()["capsLayer"];
        }
        m_settings["capsLayer"]["rules"] = buildPresetCapsRules(id);
        saveToConfigLocked();
        rebuildRustRulesLocked();
        snapshot = m_settings;
    }
    tools3000::core::MessageBridge::instance().pushEvent("keyboardRemapper:stateChanged", snapshot);
    LOG_INFO("[KeyboardRemapper] Applied CapsLock preset: {}", id);
    snapshot["success"] = true;
    snapshot["presetId"] = id;
    return snapshot;
}

nlohmann::json KeyboardRemapper::testLaunchProgram(const nlohmann::json& programJson) const {
    const ProgramLaunchSpec spec = parseProgramSpec(programJson, std::string{});
    if (spec.path.empty()) {
        return {{"success", false}, {"error", "empty_path"}};
    }
    const ProgramLaunchResult res = launchProgramSpec(spec);
    return {
        {"success", res.success},
        {"pid", res.pid},
        {"win32Error", res.win32Error},
        {"error", res.error}
    };
}

nlohmann::json KeyboardRemapper::browseProgram(HWND ownerHwnd) const {
    tools3000::core::FileDialogRequest req;
    req.mode = tools3000::core::FileDialogMode::OpenFile;
    req.ownerHwnd = ownerHwnd;
    req.title = L"Select Executable or Script";
    req.filters = {
        {L"Programs & Scripts (*.exe;*.bat;*.cmd;*.ps1;*.lnk)", L"*.exe;*.bat;*.cmd;*.ps1;*.lnk"},
        {L"All Files (*.*)", L"*.*"}
    };
    const auto res = tools3000::core::OutOfProcessFileDialog::show(req);
    if (!res.accepted || res.selectedPath.empty()) {
        return {{"cancelled", true}, {"path", ""}};
    }
    return {
        {"cancelled", false},
        {"path", tools3000::core::WinUtils::wstringToUtf8(res.selectedPath.wstring())}
    };
}

nlohmann::json KeyboardRemapper::testRunMacro(const nlohmann::json& macroStepsJson) {
    const auto steps = parseMacroStepsJson(macroStepsJson);
    if (steps.empty()) {
        return {{"success", false}, {"error", "empty_macro_steps"}};
    }
    if (!m_workerRunning.load(std::memory_order_acquire)) {
        startInjectorWorkerLocked();
    }
    AsyncInjectionTask task;
    task.kind = kActionExecMacroIndex;
    task.generation = m_resetGeneration.load(std::memory_order_acquire);
    task.macro.steps = steps;
    enqueueAsyncTask(std::move(task));
    return {
        {"success", true},
        {"stepCount", steps.size()},
        {"summary", formatMacroStepsSummary(steps)},
    };
}

std::vector<MacroStepSpec> KeyboardRemapper::parseMacroStepsJson(const nlohmann::json& rawSteps) {
    return detail::parseMacroStepsJsonImpl(rawSteps);
}

nlohmann::json KeyboardRemapper::serializeMacroStepsJson(const std::vector<MacroStepSpec>& steps) {
    return detail::serializeMacroStepsJsonImpl(steps);
}

std::string KeyboardRemapper::formatMacroStepsSummary(const std::vector<MacroStepSpec>& steps) {
    return detail::formatMacroStepsSummaryImpl(steps);
}

std::string KeyboardRemapper::expandTextTemplateVariables(
    std::string_view rawTemplate,
    std::optional<SYSTEMTIME> overrideLocalTime) {
    return detail::expandTextTemplateVariablesImpl(rawTemplate, overrideLocalTime);
}

bool KeyboardRemapper::shouldUseClipboardPasteForText(std::wstring_view wtext) noexcept {
    if (wtext.size() > kClipboardPasteThresholdChars) {
        return true;
    }
    for (wchar_t wc : wtext) {
        if (wc == L'\n' || wc == L'\r') {
            return true;
        }
    }
    return false;
}

std::string KeyboardRemapper::normalizeProgramRunMode(const std::string& raw) {
    return normalizeRunModeInternal(raw);
}

nlohmann::json KeyboardRemapper::normalizeProgramSpecJson(
    const nlohmann::json& rawProg,
    const std::string& fallbackPath) {
    return normalizeProgramJson(rawProg, fallbackPath);
}

ProgramLaunchSpec KeyboardRemapper::parseProgramSpecJson(
    const nlohmann::json& rawProg,
    const std::string& fallbackPath) {
    return parseProgramSpec(rawProg, fallbackPath);
}

ProgramLaunchResult KeyboardRemapper::launchProgramSpec(const ProgramLaunchSpec& spec) noexcept {
    ProgramLaunchResult result;
    try {
        const std::wstring rawPathW = tools3000::core::WinUtils::utf8ToWstring(trimAscii(spec.path));
        if (rawPathW.empty()) {
            result.error = "empty_path";
            return result;
        }
        std::wstring pathW = expandEnvVarsW(rawPathW);
        if (pathW.size() >= 2 && pathW.front() == L'"' && pathW.back() == L'"') {
            pathW = pathW.substr(1, pathW.size() - 2);
        }
        const std::wstring argsW = expandEnvVarsW(tools3000::core::WinUtils::utf8ToWstring(spec.args));
        std::wstring workDirW = expandEnvVarsW(tools3000::core::WinUtils::utf8ToWstring(trimAscii(spec.workingDir)));
        if (workDirW.size() >= 2 && workDirW.front() == L'"' && workDirW.back() == L'"') {
            workDirW = workDirW.substr(1, workDirW.size() - 2);
        }

        // 三态运行模式：GUI 程序在非 always_new 且非静默隐藏窗口模式下，优先激活或切换已有实例，
        // 未找到已有窗口时再平滑回退到常规启动路径；静默脚本 (hideWindow=true) 直接启动防误切前台窗。
        const std::string effectiveRunMode = normalizeRunModeInternal(spec.runMode);
        if (effectiveRunMode != "always_new" && !spec.hideWindow) {
            const std::wstring profileHint = argsW.empty()
                ? std::wstring{}
                : tools3000::core::WinUtils::extractProfileMatchHintFromArgs(argsW);
            const auto outcome = tools3000::core::WinUtils::activateOrToggleWindowByExe(
                pathW,
                effectiveRunMode == "toggle_or_run",
                profileHint);
            if (outcome == tools3000::core::WinUtils::WindowActivateOutcome::Activated) {
                LOG_INFO("[KeyboardRemapper] Activated existing window: path={}, mode={}",
                         spec.path, effectiveRunMode);
                result.success = true;
                return result;
            }
            if (outcome == tools3000::core::WinUtils::WindowActivateOutcome::Minimized) {
                LOG_INFO("[KeyboardRemapper] Minimized foreground window: path={}, mode={}",
                         spec.path, effectiveRunMode);
                result.success = true;
                return result;
            }
        }

        const bool isExe = endsWithIgnoreCaseW(pathW, L".exe");
        const bool hasDirSep = (pathW.find(L'\\') != std::wstring::npos) ||
                               (pathW.find(L'/') != std::wstring::npos) ||
                               (pathW.find(L':') != std::wstring::npos);

        // 非提权 .exe 优先走 CreateProcessW + CREATE_NO_WINDOW，彻底杜绝控制台黑框闪烁
        if (isExe && !spec.runAsAdmin) {
            std::wstring cmdLine = L"\"" + pathW + L"\"";
            if (!argsW.empty()) {
                cmdLine += L" ";
                cmdLine += argsW;
            }
            std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
            cmdBuf.push_back(L'\0');

            STARTUPINFOW si{};
            si.cb = sizeof(STARTUPINFOW);
            if (spec.hideWindow) {
                si.dwFlags = STARTF_USESHOWWINDOW;
                si.wShowWindow = SW_HIDE;
            }
            PROCESS_INFORMATION pi{};
            const DWORD creationFlags = spec.hideWindow ? CREATE_NO_WINDOW : 0u;
            const wchar_t* appName = hasDirSep ? pathW.c_str() : nullptr;
            const wchar_t* curDir = workDirW.empty() ? nullptr : workDirW.c_str();

            if (CreateProcessW(
                    appName,
                    cmdBuf.data(),
                    nullptr,
                    nullptr,
                    FALSE,
                    creationFlags,
                    nullptr,
                    curDir,
                    &si,
                    &pi)) {
                result.success = true;
                result.pid = static_cast<uint32_t>(pi.dwProcessId);
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
                return result;
            }
            const DWORD err = GetLastError();
            if (err != ERROR_ELEVATION_REQUIRED) {
                result.win32Error = static_cast<uint32_t>(err);
                result.error = "CreateProcessW failed (" + std::to_string(err) + ")";
                LOG_WARN("[KeyboardRemapper] CreateProcessW failed: path={} err={}", spec.path, err);
                return result;
            }
        }

        // 提权 / 脚本 (.bat/.cmd/.ps1) / 快捷方式 / URL 回退 ShellExecuteExW
        SHELLEXECUTEINFOW sei{};
        sei.cbSize = sizeof(SHELLEXECUTEINFOW);
        sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
        sei.lpVerb = spec.runAsAdmin ? L"runas" : L"open";
        sei.lpFile = pathW.c_str();
        sei.lpParameters = argsW.empty() ? nullptr : argsW.c_str();
        sei.lpDirectory = workDirW.empty() ? nullptr : workDirW.c_str();
        sei.nShow = spec.hideWindow ? SW_HIDE : SW_SHOWNORMAL;

        if (ShellExecuteExW(&sei)) {
            result.success = true;
            if (sei.hProcess) {
                result.pid = static_cast<uint32_t>(GetProcessId(sei.hProcess));
                CloseHandle(sei.hProcess);
            }
            return result;
        }

        const DWORD err = GetLastError();
        result.win32Error = static_cast<uint32_t>(err);
        result.error = "ShellExecuteExW failed (" + std::to_string(err) + ")";
        LOG_WARN("[KeyboardRemapper] ShellExecuteExW failed: path={} err={}", spec.path, err);
    } catch (...) {
        result.error = "unexpected_exception";
    }
    return result;
}

void KeyboardRemapper::pushStateChangedEvents(bool enabled) const {
    auto& mb = tools3000::core::MessageBridge::instance();
    mb.pushEvent("keyboardRemapper:stateChanged", getSettingsJson());
    mb.pushEvent("plugins:changed", {{"id", "keyboard_remapper"}, {"enabled", enabled}});
}

bool KeyboardRemapper::isExtendedVirtualKey(uint32_t vk) noexcept {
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

INPUT KeyboardRemapper::makeKeyboardInput(uint32_t vk, bool isKeyUp) noexcept {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = static_cast<WORD>(vk);
    in.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
    in.ki.dwFlags = (isKeyUp ? KEYEVENTF_KEYUP : 0u) |
                    (isExtendedVirtualKey(vk) ? KEYEVENTF_EXTENDEDKEY : 0u);
    in.ki.dwExtraInfo = kRemapperInjectedTag;
    return in;
}

uint8_t KeyboardRemapper::StrippedModifierTracker::acquireForKeyDown(
    uint32_t triggerVk,
    uint8_t strippedPhysBits) noexcept {
    // 若同一触发键因极端事件丢失未经历 KeyUp 即再次进入，先释放历史登记防止计数泄漏
    if (heldBitsByTriggerVk.find(triggerVk) != heldBitsByTriggerVk.end()) {
        (void)releaseForKeyUp(triggerVk);
    }
    if (strippedPhysBits == 0) {
        return 0;
    }
    try {
        heldBitsByTriggerVk[triggerVk] = strippedPhysBits;
    } catch (...) {
        return 0;
    }

    uint8_t newlyReleasedBits = 0;
    for (size_t i = 0; i < slotHoldCount.size(); ++i) {
        const uint8_t bit = static_cast<uint8_t>(1u << i);
        if ((strippedPhysBits & bit) != 0) {
            if (slotHoldCount[i] == 0) {
                newlyReleasedBits |= bit;
            }
            if (slotHoldCount[i] < UINT16_MAX) {
                ++slotHoldCount[i];
            }
        }
    }
    return newlyReleasedBits;
}

uint8_t KeyboardRemapper::StrippedModifierTracker::releaseForKeyUp(uint32_t triggerVk) noexcept {
    const auto it = heldBitsByTriggerVk.find(triggerVk);
    if (it == heldBitsByTriggerVk.end()) {
        return 0;
    }
    const uint8_t heldBits = it->second;
    heldBitsByTriggerVk.erase(it);

    uint8_t zeroedBits = 0;
    for (size_t i = 0; i < slotHoldCount.size(); ++i) {
        const uint8_t bit = static_cast<uint8_t>(1u << i);
        if ((heldBits & bit) != 0 && slotHoldCount[i] > 0) {
            --slotHoldCount[i];
            if (slotHoldCount[i] == 0) {
                zeroedBits |= bit;
            }
        }
    }
    return zeroedBits;
}

uint8_t KeyboardRemapper::StrippedModifierTracker::heldBitsForTrigger(uint32_t triggerVk) const noexcept {
    const auto it = heldBitsByTriggerVk.find(triggerVk);
    return (it != heldBitsByTriggerVk.end()) ? it->second : 0;
}

uint8_t KeyboardRemapper::StrippedModifierTracker::activePhysBits() const noexcept {
    uint8_t mask = 0;
    for (size_t i = 0; i < slotHoldCount.size(); ++i) {
        if (slotHoldCount[i] > 0) {
            mask |= static_cast<uint8_t>(1u << i);
        }
    }
    return mask;
}

void KeyboardRemapper::StrippedModifierTracker::reset() noexcept {
    slotHoldCount.fill(0);
    heldBitsByTriggerVk.clear();
}

uint8_t KeyboardRemapper::resolvePhysicalModBitsToRelease(
    uint8_t modMask,
    uint8_t hookPhysBits,
    uint8_t asyncPhysBits) noexcept {
    uint8_t result = 0;
    auto selectGroup = [&](uint8_t groupBit, uint8_t pairMask) noexcept {
        if ((modMask & groupBit) == 0) return;
        const uint8_t physPair = static_cast<uint8_t>(hookPhysBits & pairMask);
        if (physPair != 0) {
            result |= physPair;
        } else {
            result |= static_cast<uint8_t>(asyncPhysBits & pairMask);
        }
    };
    selectGroup(REMAP_MOD_CTRL, kPhysPairCtrl);
    selectGroup(REMAP_MOD_ALT, kPhysPairAlt);
    selectGroup(REMAP_MOD_SHIFT, kPhysPairShift);
    selectGroup(REMAP_MOD_WIN, kPhysPairWin);
    return result;
}

uint8_t KeyboardRemapper::resolvePhysicalModBitsToRestore(
    uint8_t releasedPhysBits,
    uint8_t hookPhysBitsNow,
    bool hookPhysicalTrackingActive,
    uint8_t activeStrippedPhysBits) noexcept {
    if (!hookPhysicalTrackingActive || releasedPhysBits == 0) {
        return 0;
    }
    return static_cast<uint8_t>(
        releasedPhysBits & hookPhysBitsNow & static_cast<uint8_t>(~activeStrippedPhysBits));
}

std::vector<uint32_t> KeyboardRemapper::expandPhysicalModBitsToVks(uint8_t physBits) {
    std::vector<uint32_t> vks;
    vks.reserve(4);
    for (size_t i = 0; i < kPhysModSlotVks.size(); ++i) {
        if ((physBits & static_cast<uint8_t>(1u << i)) != 0) {
            vks.push_back(kPhysModSlotVks[i]);
        }
    }
    return vks;
}

bool KeyboardRemapper::builtinCommandNeedsModifierStrip(tools3000::core::BuiltinCommand cmd) noexcept {
    using tools3000::core::BuiltinCommand;
    switch (cmd) {
        case BuiltinCommand::CloseWindow:
        case BuiltinCommand::CloseTab:
        case BuiltinCommand::ShowDesktop:
        case BuiltinCommand::SwitchDesktop:
        case BuiltinCommand::TaskView:
        case BuiltinCommand::RestoreClosedTab:
        case BuiltinCommand::WebSearch:
        case BuiltinCommand::MediaNext:
        case BuiltinCommand::MediaPrev:
        case BuiltinCommand::MediaPlayPause:
        case BuiltinCommand::VolumeUp:
        case BuiltinCommand::VolumeDown:
        case BuiltinCommand::VolumeMute:
        case BuiltinCommand::PrevVirtualDesktop:
        case BuiltinCommand::NextVirtualDesktop:
        case BuiltinCommand::DeleteKey:
        case BuiltinCommand::BackspaceKey:
        case BuiltinCommand::QuickTranslate:
        case BuiltinCommand::ShowStartMenu:
        case BuiltinCommand::ScrollToTop:
        case BuiltinCommand::ScrollToBottom:
            return true;
        default:
            return false;
    }
}

uint8_t KeyboardRemapper::queryAsyncPhysicalModBits() noexcept {
    uint8_t bits = 0;
    const auto isDown = [](int vk) noexcept {
        return (GetAsyncKeyState(vk) & 0x8000) != 0;
    };

    const bool lCtrl = isDown(VK_LCONTROL);
    const bool rCtrl = isDown(VK_RCONTROL);
    if (lCtrl) bits |= tools3000::core::KeyboardHook::kPhysBitLCtrl;
    if (rCtrl) bits |= tools3000::core::KeyboardHook::kPhysBitRCtrl;
    if (!lCtrl && !rCtrl && isDown(VK_CONTROL)) {
        bits |= tools3000::core::KeyboardHook::kPhysBitLCtrl;
    }

    const bool lAlt = isDown(VK_LMENU);
    const bool rAlt = isDown(VK_RMENU);
    if (lAlt) bits |= tools3000::core::KeyboardHook::kPhysBitLAlt;
    if (rAlt) bits |= tools3000::core::KeyboardHook::kPhysBitRAlt;
    if (!lAlt && !rAlt && isDown(VK_MENU)) {
        bits |= tools3000::core::KeyboardHook::kPhysBitLAlt;
    }

    const bool lShift = isDown(VK_LSHIFT);
    const bool rShift = isDown(VK_RSHIFT);
    if (lShift) bits |= tools3000::core::KeyboardHook::kPhysBitLShift;
    if (rShift) bits |= tools3000::core::KeyboardHook::kPhysBitRShift;
    if (!lShift && !rShift && isDown(VK_SHIFT)) {
        bits |= tools3000::core::KeyboardHook::kPhysBitLShift;
    }

    if (isDown(VK_LWIN)) bits |= tools3000::core::KeyboardHook::kPhysBitLWin;
    if (isDown(VK_RWIN)) bits |= tools3000::core::KeyboardHook::kPhysBitRWin;
    return bits;
}

uint8_t KeyboardRemapper::queryLiveLogicalModMask() noexcept {
    uint8_t mask = 0;
    if ((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) mask |= REMAP_MOD_CTRL;
    if ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) mask |= REMAP_MOD_ALT;
    if ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) mask |= REMAP_MOD_SHIFT;
    if (((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) || ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0)) {
        mask |= REMAP_MOD_WIN;
    }
    return mask;
}

void KeyboardRemapper::emitModifierSuppressionPulses(uint8_t modMask) noexcept {
    if (modMask & REMAP_MOD_WIN) {
        tools3000::core::KeyboardHook::suppressWinStartMenu();
    }
    if (modMask & REMAP_MOD_ALT) {
        tools3000::core::KeyboardHook::suppressAltMenuActivation();
    }
}

void KeyboardRemapper::appendRestoreSuppressionPulses(std::vector<INPUT>& seq, uint8_t restoredModMask) {
    // 补回 Win / Alt 按下态后，内核会开启一轮新的修饰键按压周期；
    // 紧随补回事件原子追加无害掩码脉冲，确保用户紧接着直接松开 Win / Alt 时绝不误弹开始菜单或激活窗口菜单栏。
    if (restoredModMask & REMAP_MOD_WIN) {
        INPUT winMask{};
        winMask.type = INPUT_KEYBOARD;
        winMask.ki.wVk = 0xE8;
        winMask.ki.dwFlags = KEYEVENTF_KEYUP;
        winMask.ki.dwExtraInfo = kRemapperInjectedTag;
        seq.push_back(winMask);
    }
    if (restoredModMask & REMAP_MOD_ALT) {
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

void KeyboardRemapper::restoreReleasedModifiersIfPhysicallyHeld(uint8_t releasedPhysBits) noexcept {
    if (releasedPhysBits == 0) {
        return;
    }
    try {
        auto& kh = tools3000::core::KeyboardHook::instance();
        const uint8_t physBefore = kh.physicalModifierBits();
        const bool trackingBefore = kh.isInstalled() || (physBefore != 0);
        const uint8_t candidateBefore = resolvePhysicalModBitsToRestore(
            releasedPhysBits, physBefore, trackingBefore, m_strippedTracker.activePhysBits());
        if (candidateBefore == 0) {
            return;
        }

        // 仅在异步注入线程短让步：确保 Electron / VSCode / Chrome 等异步消息泵先消费前序目标按键，
        // 彻底消除异步 GetAsyncKeyState 竞态导致目标键被重新按下的源修饰键污染。
        Sleep(1);

        const uint8_t physAfter = kh.physicalModifierBits();
        const bool trackingAfter = kh.isInstalled() || (physAfter != 0);
        const uint8_t restoreBits = resolvePhysicalModBitsToRestore(
            releasedPhysBits, physAfter, trackingAfter, m_strippedTracker.activePhysBits());
        if (restoreBits == 0) {
            return;
        }

        const std::vector<uint32_t> restoreVks = expandPhysicalModBitsToVks(restoreBits);
        if (restoreVks.empty()) {
            return;
        }

        std::vector<INPUT> restoreSeq;
        restoreSeq.reserve(restoreVks.size() + 3);
        for (uint32_t mv : restoreVks) {
            restoreSeq.push_back(makeKeyboardInput(mv, false));
        }
        const uint8_t restoredModMask = tools3000::core::KeyboardHook::collapsePhysicalModBits(restoreBits);
        appendRestoreSuppressionPulses(restoreSeq, restoredModMask);
        SendInput(static_cast<UINT>(restoreSeq.size()), restoreSeq.data(), sizeof(INPUT));
    } catch (...) {
    }
}

void KeyboardRemapper::sendSingleKeyImmediate(uint32_t vk, bool isKeyUp) noexcept {
    if (vk == 0) return;
    INPUT in = makeKeyboardInput(vk, isKeyUp);
    SendInput(1, &in, sizeof(INPUT));
}

bool KeyboardRemapper::sleepInterruptible(uint32_t ms, uint64_t expectedGen) const noexcept {
    uint32_t remaining = ms;
    while (remaining > 0) {
        if (!m_workerRunning.load(std::memory_order_acquire) ||
            m_resetGeneration.load(std::memory_order_acquire) != expectedGen) {
            return false;
        }
        const uint32_t slice = (std::min)(remaining, kInterruptibleSleepSliceMs);
        Sleep(slice);
        remaining -= slice;
    }
    return m_workerRunning.load(std::memory_order_acquire) &&
           m_resetGeneration.load(std::memory_order_acquire) == expectedGen;
}

void KeyboardRemapper::sendExpandedTextNoThrow(const std::string& rawUtf8, uint64_t expectedGen) const noexcept {
    try {
        if (rawUtf8.empty()) return;
        const std::string expanded = expandTextTemplateVariables(rawUtf8);
        const std::wstring wRaw = tools3000::core::WinUtils::utf8ToWstring(expanded);
        if (wRaw.empty()) return;
        const std::wstring wLf = normalizeNewlinesToLfW(wRaw);

        // 多行或超长模板优先走无损剪贴板快照保存 -> 写入 -> Ctrl+V -> 还原，高速稳定且原生兼容回车换行
        if (shouldUseClipboardPasteForText(wLf)) {
            std::vector<RemapperClipboardSlot> savedSlots;
            const bool hadSnapshot = captureClipboardSnapshot(savedSlots);
            const std::wstring wCrLf = normalizeNewlinesToCrLfW(wLf);
            if (writeUtf16ToClipboardWithRetry(wCrLf)) {
                const DWORD seqAfterWrite = GetClipboardSequenceNumber();
                std::vector<INPUT> pasteSeq;
                pasteSeq.reserve(4);
                pasteSeq.push_back(makeKeyboardInput(VK_LCONTROL, false));
                pasteSeq.push_back(makeKeyboardInput('V', false));
                pasteSeq.push_back(makeKeyboardInput('V', true));
                pasteSeq.push_back(makeKeyboardInput(VK_LCONTROL, true));
                SendInput(static_cast<UINT>(pasteSeq.size()), pasteSeq.data(), sizeof(INPUT));

                // 等待目标窗口异步读取剪贴板后，仅在剪贴板未被外部改写时无损还原原内容
                (void)sleepInterruptible(kClipboardRestoreWaitMs, expectedGen);
                if (hadSnapshot && GetClipboardSequenceNumber() == seqAfterWrite) {
                    restoreClipboardSnapshot(savedSlots);
                }
                return;
            }
        }

        // 短单行文本或剪贴板锁死回退：零剪贴板污染 Unicode SendInput（换行转 VK_RETURN）
        std::vector<INPUT> seq;
        seq.reserve(wLf.size() * 2);
        for (wchar_t wc : wLf) {
            if (wc == L'\n') {
                seq.push_back(makeKeyboardInput(VK_RETURN, false));
                seq.push_back(makeKeyboardInput(VK_RETURN, true));
                continue;
            }
            INPUT down{};
            down.type = INPUT_KEYBOARD;
            down.ki.wScan = static_cast<WORD>(wc);
            down.ki.dwFlags = KEYEVENTF_UNICODE;
            down.ki.dwExtraInfo = kRemapperInjectedTag;
            INPUT up = down;
            up.ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
            seq.push_back(down);
            seq.push_back(up);
        }
        if (!seq.empty()) {
            SendInput(static_cast<UINT>(seq.size()), seq.data(), sizeof(INPUT));
        }
    } catch (...) {
    }
}

void KeyboardRemapper::executeMacroSequenceNoThrow(
    const MacroSequenceSpec& macro,
    uint64_t expectedGen) const noexcept {
    try {
        const size_t stepCount = (std::min)(macro.steps.size(), kMaxMacroSteps);
        for (size_t i = 0; i < stepCount; ++i) {
            if (!m_workerRunning.load(std::memory_order_acquire) ||
                m_resetGeneration.load(std::memory_order_acquire) != expectedGen) {
                return;
            }
            const auto& step = macro.steps[i];
            if (step.kind == "delay") {
                const uint32_t ms = (std::min)(
                    (std::max)(step.delayMs, kMinMacroDelayMs),
                    kMaxMacroStepDelayMs);
                if (!sleepInterruptible(ms, expectedGen)) {
                    return;
                }
                continue;
            }
            if (step.kind == "key") {
                const uint32_t vk = parseKeyNameToVk(step.value);
                if (vk != 0) {
                    std::array<INPUT, 2> seq{
                        makeKeyboardInput(vk, false),
                        makeKeyboardInput(vk, true),
                    };
                    SendInput(static_cast<UINT>(seq.size()), seq.data(), sizeof(INPUT));
                }
            } else if (step.kind == "combo") {
                uint8_t mods = 0;
                uint32_t vk = 0;
                if (parseComboString(step.value, mods, vk) && !isOsProtectedCombo(mods, vk)) {
                    std::vector<uint32_t> modVks;
                    if (mods & REMAP_MOD_CTRL) modVks.push_back(VK_LCONTROL);
                    if (mods & REMAP_MOD_ALT) modVks.push_back(VK_LMENU);
                    if (mods & REMAP_MOD_SHIFT) modVks.push_back(VK_LSHIFT);
                    if (mods & REMAP_MOD_WIN) modVks.push_back(VK_LWIN);

                    std::vector<INPUT> seq;
                    seq.reserve(modVks.size() * 2 + 2);
                    for (uint32_t mv : modVks) seq.push_back(makeKeyboardInput(mv, false));
                    seq.push_back(makeKeyboardInput(vk, false));
                    seq.push_back(makeKeyboardInput(vk, true));
                    for (auto it = modVks.rbegin(); it != modVks.rend(); ++it) {
                        seq.push_back(makeKeyboardInput(*it, true));
                    }
                    SendInput(static_cast<UINT>(seq.size()), seq.data(), sizeof(INPUT));
                }
            } else if (step.kind == "text") {
                sendExpandedTextNoThrow(step.value, expectedGen);
            }

            if (i + 1 < stepCount && macro.steps[i + 1].kind != "delay") {
                if (!sleepInterruptible(kMacroInterStepDelayMs, expectedGen)) {
                    return;
                }
            }
        }
    } catch (...) {
    }
}

void KeyboardRemapper::enqueueAsyncTask(AsyncInjectionTask task) {
    {
        std::lock_guard lock(m_taskMutex);
        if (m_taskQueue.size() >= kMaxQueuedTasks) {
            m_taskQueue.pop_front();
        }
        m_taskQueue.push_back(std::move(task));
    }
    m_taskCv.notify_one();
}

void KeyboardRemapper::injectorWorkerLoop() {
    uint64_t seenGeneration = m_resetGeneration.load(std::memory_order_acquire);
    m_strippedTracker.reset();
    m_activeStrippedPhysBits.store(0, std::memory_order_release);

    while (m_workerRunning.load(std::memory_order_acquire)) {
        AsyncInjectionTask task;
        {
            std::unique_lock lock(m_taskMutex);
            m_taskCv.wait(lock, [this]() {
                return !m_workerRunning.load(std::memory_order_acquire) || !m_taskQueue.empty();
            });
            if (!m_workerRunning.load(std::memory_order_acquire)) {
                break;
            }
            if (m_taskQueue.empty()) continue;
            task = std::move(m_taskQueue.front());
            m_taskQueue.pop_front();
        }
        const uint64_t curGeneration = m_resetGeneration.load(std::memory_order_acquire);
        if (curGeneration != seenGeneration) {
            m_strippedTracker.reset();
            m_activeStrippedPhysBits.store(0, std::memory_order_release);
            seenGeneration = curGeneration;
        }
        if (task.generation != curGeneration) {
            continue;
        }
        executeAsyncTask(task);
    }

    m_strippedTracker.reset();
    m_activeStrippedPhysBits.store(0, std::memory_order_release);
}

void KeyboardRemapper::executeAsyncTask(const AsyncInjectionTask& task) noexcept {
    try {
        // 异步注入工作线程真实执行映射动作（绝不在 WH_KEYBOARD_LL 钩子内加锁）
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_cl");
        auto& kh = tools3000::core::KeyboardHook::instance();

        if (task.kind == kActionKeyDown && task.vk != 0) {
            const bool isRepeat = (task.flags & REMAP_ACTION_FLAG_IS_REPEAT) != 0;
            if (isRepeat) {
                // 硬件长按自动连发：源修饰键已由首次按下软释放并受引用计数锁定，续期软释放窗后零抖动直发目标键；
                // 若用户在长按连发途中松开后又重新按下同一物理修饰键，则防御性补发一次软释放确保绝不串键。
                const uint8_t heldBits = m_strippedTracker.heldBitsForTrigger(task.triggerVk);
                if (heldBits != 0) {
                    const uint8_t heldModMask = tools3000::core::KeyboardHook::collapsePhysicalModBits(heldBits);
                    if (heldModMask != 0) {
                        kh.notifyModifiersSoftReleased(heldModMask);
                    }
                    const uint8_t rePressedBits = static_cast<uint8_t>(heldBits & queryAsyncPhysicalModBits());
                    if (rePressedBits != 0) {
                        const uint8_t rePressedModMask =
                            tools3000::core::KeyboardHook::collapsePhysicalModBits(rePressedBits);
                        emitModifierSuppressionPulses(rePressedModMask);
                        const std::vector<uint32_t> releaseVks = expandPhysicalModBitsToVks(rePressedBits);
                        std::vector<INPUT> seq;
                        seq.reserve(releaseVks.size() + 1);
                        for (uint32_t mv : releaseVks) {
                            seq.push_back(makeKeyboardInput(mv, true));
                        }
                        seq.push_back(makeKeyboardInput(task.vk, false));
                        SendInput(static_cast<UINT>(seq.size()), seq.data(), sizeof(INPUT));
                        return;
                    }
                }
                sendSingleKeyImmediate(task.vk, false);
                return;
            }

            const uint8_t strippedBits = resolvePhysicalModBitsToRelease(
                task.sourceMods,
                kh.physicalModifierBits(),
                queryAsyncPhysicalModBits());
            const uint8_t newlyReleasedBits = m_strippedTracker.acquireForKeyDown(task.triggerVk, strippedBits);
            m_activeStrippedPhysBits.store(m_strippedTracker.activePhysBits(), std::memory_order_release);

            if (strippedBits != 0) {
                const uint8_t strippedModMask =
                    tools3000::core::KeyboardHook::collapsePhysicalModBits(strippedBits);
                if (strippedModMask != 0) {
                    kh.notifyModifiersSoftReleased(strippedModMask);
                }
            }

            std::vector<INPUT> seq;
            if (newlyReleasedBits != 0) {
                const uint8_t newlyReleasedModMask =
                    tools3000::core::KeyboardHook::collapsePhysicalModBits(newlyReleasedBits);
                emitModifierSuppressionPulses(newlyReleasedModMask);
                const std::vector<uint32_t> releaseVks = expandPhysicalModBitsToVks(newlyReleasedBits);
                seq.reserve(releaseVks.size() + 1);
                for (uint32_t mv : releaseVks) {
                    seq.push_back(makeKeyboardInput(mv, true));
                }
            }
            seq.push_back(makeKeyboardInput(task.vk, false));
            SendInput(static_cast<UINT>(seq.size()), seq.data(), sizeof(INPUT));
            return;
        }

        if (task.kind == kActionKeyUp && task.vk != 0) {
            // 先发送目标键抬起，再递减该触发键持有的源修饰键引用计数；仅当槽位计数归零且物理键仍按住时复原
            sendSingleKeyImmediate(task.vk, true);
            const uint8_t zeroedBits = m_strippedTracker.releaseForKeyUp(task.triggerVk);
            m_activeStrippedPhysBits.store(m_strippedTracker.activePhysBits(), std::memory_order_release);
            if (zeroedBits != 0) {
                restoreReleasedModifiersIfPhysicallyHeld(zeroedBits);
            }
            return;
        }

        if (task.kind == kActionExecCommandIndex) {
            // 若由带 Win/Alt 修饰的快捷键触发，先中和系统菜单栏防释放修饰键时误弹菜单
            emitModifierSuppressionPulses(task.sourceMods);

            // 对内部直接/间接合成按键的命令，若触发快捷键附带源修饰键，先精准软释放左右物理修饰键并在执行后按物理真态复原
            const auto cmd = task.builtinCommand.command;
            uint8_t releaseBits = 0;
            if (builtinCommandNeedsModifierStrip(cmd) && task.sourceMods != 0) {
                const uint8_t rawReleaseBits = resolvePhysicalModBitsToRelease(
                    task.sourceMods,
                    kh.physicalModifierBits(),
                    queryAsyncPhysicalModBits());
                releaseBits = static_cast<uint8_t>(
                    rawReleaseBits & static_cast<uint8_t>(~m_strippedTracker.activePhysBits()));
                if (releaseBits != 0) {
                    const uint8_t relModMask = tools3000::core::KeyboardHook::collapsePhysicalModBits(releaseBits);
                    kh.notifyModifiersSoftReleased(relModMask);
                    const std::vector<uint32_t> releaseVks = expandPhysicalModBitsToVks(releaseBits);
                    std::vector<INPUT> relSeq;
                    relSeq.reserve(releaseVks.size());
                    for (uint32_t mv : releaseVks) {
                        relSeq.push_back(makeKeyboardInput(mv, true));
                    }
                    if (!relSeq.empty()) {
                        SendInput(static_cast<UINT>(relSeq.size()), relSeq.data(), sizeof(INPUT));
                    }
                }
            }

            tools3000::core::CommandExecutionContext ctx;
            ctx.targetWindow = task.targetWindow;
            ctx.param = task.builtinCommand.param;
            ctx.preferForegroundWindow = true;
            tools3000::core::BuiltinCommandBus::instance().execute(cmd, ctx);

            if (releaseBits != 0) {
                restoreReleasedModifiersIfPhysicallyHeld(releaseBits);
            }
            return;
        }

        if (task.kind == kActionLaunchProgramIndex) {
            // 若由带 Win/Alt 修饰的快捷键触发，先中和开始菜单/菜单栏防止释放修饰键时误弹系统菜单
            emitModifierSuppressionPulses(task.sourceMods);
            launchProgramSpec(task.program);
            return;
        }

        if (task.kind == kActionExecMacroIndex) {
            emitModifierSuppressionPulses(task.sourceMods);
            uint8_t releaseBits = 0;
            if (task.sourceMods != 0) {
                const uint8_t rawReleaseBits = resolvePhysicalModBitsToRelease(
                    task.sourceMods,
                    kh.physicalModifierBits(),
                    queryAsyncPhysicalModBits());
                releaseBits = static_cast<uint8_t>(
                    rawReleaseBits & static_cast<uint8_t>(~m_strippedTracker.activePhysBits()));
                if (releaseBits != 0) {
                    const uint8_t relModMask = tools3000::core::KeyboardHook::collapsePhysicalModBits(releaseBits);
                    kh.notifyModifiersSoftReleased(relModMask);
                    const std::vector<uint32_t> releaseVks = expandPhysicalModBitsToVks(releaseBits);
                    std::vector<INPUT> relSeq;
                    relSeq.reserve(releaseVks.size());
                    for (uint32_t mv : releaseVks) {
                        relSeq.push_back(makeKeyboardInput(mv, true));
                    }
                    if (!relSeq.empty()) {
                        SendInput(static_cast<UINT>(relSeq.size()), relSeq.data(), sizeof(INPUT));
                    }
                }
            }

            executeMacroSequenceNoThrow(task.macro, task.generation);

            if (releaseBits != 0) {
                restoreReleasedModifiersIfPhysicallyHeld(releaseBits);
            }
            return;
        }

        if (task.kind == kActionExecWorkflowIndex) {
            emitModifierSuppressionPulses(task.sourceMods);
            uint8_t releaseBits = 0;
            if (task.sourceMods != 0) {
                const uint8_t rawReleaseBits = resolvePhysicalModBitsToRelease(
                    task.sourceMods,
                    kh.physicalModifierBits(),
                    queryAsyncPhysicalModBits());
                releaseBits = static_cast<uint8_t>(
                    rawReleaseBits & static_cast<uint8_t>(~m_strippedTracker.activePhysBits()));
                if (releaseBits != 0) {
                    const uint8_t relModMask = tools3000::core::KeyboardHook::collapsePhysicalModBits(releaseBits);
                    kh.notifyModifiersSoftReleased(relModMask);
                    const std::vector<uint32_t> releaseVks = expandPhysicalModBitsToVks(releaseBits);
                    std::vector<INPUT> relSeq;
                    relSeq.reserve(releaseVks.size());
                    for (uint32_t mv : releaseVks) {
                        relSeq.push_back(makeKeyboardInput(mv, true));
                    }
                    if (!relSeq.empty()) {
                        SendInput(static_cast<UINT>(relSeq.size()), relSeq.data(), sizeof(INPUT));
                    }
                }
            }

            tools3000::core::CommandExecutionContext ctx;
            ctx.targetWindow = task.targetWindow;
            ctx.param = task.workflowId;
            ctx.preferForegroundWindow = true;
            tools3000::core::BuiltinCommandBus::instance().execute(
                tools3000::core::BuiltinCommand::ExecuteWorkflow, ctx);

            if (releaseBits != 0) {
                restoreReleasedModifiersIfPhysicallyHeld(releaseBits);
            }
            return;
        }

        std::vector<INPUT> seq;
        uint8_t postRestoreBits = 0;
        if (task.kind == kActionTapToggleCaps) {
            seq.push_back(makeKeyboardInput(VK_CAPITAL, false));
            seq.push_back(makeKeyboardInput(VK_CAPITAL, true));
        } else if (task.kind == kActionTapEscape) {
            seq.push_back(makeKeyboardInput(VK_ESCAPE, false));
            seq.push_back(makeKeyboardInput(VK_ESCAPE, true));
        } else if (task.kind == kActionSendCombo && task.vk != 0) {
            // Delta Modifier 差量修饰键无损注入：
            // 仅软弹起 (held & ~target) 中尚未被持续剥离的物理键，仅额外按下目标缺少的逻辑修饰键；
            // 第一批仅发出主体动作，随后经短让步核实物理真态再补回仍按住的源修饰键，消除 Electron/VSCode 竞态。
            const uint8_t held = task.sourceMods;
            const uint8_t toRelease = static_cast<uint8_t>(held & static_cast<uint8_t>(~task.targetMods));
            const uint8_t activeStrippedPhys = m_strippedTracker.activePhysBits();
            const uint8_t activeStrippedModMask =
                tools3000::core::KeyboardHook::collapsePhysicalModBits(activeStrippedPhys);

            if (toRelease != 0) {
                emitModifierSuppressionPulses(toRelease);
            }

            const uint8_t rawReleaseBits = resolvePhysicalModBitsToRelease(
                toRelease,
                kh.physicalModifierBits(),
                queryAsyncPhysicalModBits());
            const uint8_t releaseBits = static_cast<uint8_t>(
                rawReleaseBits & static_cast<uint8_t>(~activeStrippedPhys));
            if (releaseBits != 0) {
                kh.notifyModifiersSoftReleased(tools3000::core::KeyboardHook::collapsePhysicalModBits(releaseBits));
            }

            const uint8_t reusableLogicalMods = static_cast<uint8_t>(
                held & task.targetMods & static_cast<uint8_t>(~activeStrippedModMask) & queryLiveLogicalModMask());
            const uint8_t toPress = static_cast<uint8_t>(task.targetMods & static_cast<uint8_t>(~reusableLogicalMods));

            const std::vector<uint32_t> releasedModVks = expandPhysicalModBitsToVks(releaseBits);
            std::vector<uint32_t> pressModVks;
            if (toPress & REMAP_MOD_CTRL) pressModVks.push_back(VK_LCONTROL);
            if (toPress & REMAP_MOD_ALT) pressModVks.push_back(VK_LMENU);
            if (toPress & REMAP_MOD_SHIFT) pressModVks.push_back(VK_LSHIFT);
            if (toPress & REMAP_MOD_WIN) pressModVks.push_back(VK_LWIN);

            seq.reserve(releasedModVks.size() + pressModVks.size() * 2 + 2);
            for (uint32_t mv : releasedModVks) {
                seq.push_back(makeKeyboardInput(mv, true));
            }
            for (uint32_t mv : pressModVks) {
                seq.push_back(makeKeyboardInput(mv, false));
            }
            seq.push_back(makeKeyboardInput(task.vk, false));
            seq.push_back(makeKeyboardInput(task.vk, true));
            for (auto it = pressModVks.rbegin(); it != pressModVks.rend(); ++it) {
                seq.push_back(makeKeyboardInput(*it, true));
            }
            postRestoreBits = releaseBits;
        } else if (task.kind == kActionSendTextIndex && (!task.textUtf8.empty() || !task.textW.empty())) {
            // 若触发附带源修饰键，精准采集左右物理修饰键先软弹起再注入展开后的多行模板文本，发完后按物理真态补回
            const uint8_t toRelease = task.sourceMods;
            if (toRelease != 0) {
                emitModifierSuppressionPulses(toRelease);
            }
            const uint8_t rawReleaseBits = resolvePhysicalModBitsToRelease(
                toRelease,
                kh.physicalModifierBits(),
                queryAsyncPhysicalModBits());
            const uint8_t releaseBits = static_cast<uint8_t>(
                rawReleaseBits & static_cast<uint8_t>(~m_strippedTracker.activePhysBits()));
            if (releaseBits != 0) {
                kh.notifyModifiersSoftReleased(tools3000::core::KeyboardHook::collapsePhysicalModBits(releaseBits));
            }
            const std::vector<uint32_t> releasedModVks = expandPhysicalModBitsToVks(releaseBits);
            if (!releasedModVks.empty()) {
                std::vector<INPUT> relSeq;
                relSeq.reserve(releasedModVks.size());
                for (uint32_t mv : releasedModVks) {
                    relSeq.push_back(makeKeyboardInput(mv, true));
                }
                SendInput(static_cast<UINT>(relSeq.size()), relSeq.data(), sizeof(INPUT));
            }
            const std::string rawText = !task.textUtf8.empty()
                ? task.textUtf8
                : tools3000::core::WinUtils::wstringToUtf8(task.textW);
            sendExpandedTextNoThrow(rawText, task.generation);
            postRestoreBits = releaseBits;
        }

        if (!seq.empty()) {
            SendInput(static_cast<UINT>(seq.size()), seq.data(), sizeof(INPUT));
        }
        if (postRestoreBits != 0) {
            restoreReleasedModifiersIfPhysicallyHeld(postRestoreBits);
        }
    } catch (...) {
    }
}

bool KeyboardRemapper::handleLowLevelKey(const KBDLLHOOKSTRUCT& data, WPARAM wParam) noexcept {
    if (!isEnabled()) {
        return false;
    }
    // 严格忽略 Tools3000 自身内部注入标签防自循环递归；显式放行罗技/雷蛇驱动注入的 F13-F24 扩展键
    if (!shouldAcceptLowLevelKeyEvent(data)) {
        return false;
    }

    // 极速零锁直通路径：若当前既无活跃状态（Caps 引导层/滚键待释放），
    // 且当前按下的 VK 不在 256 位兴趣位图中，则仅需 2 次无锁原子读 (<3ns) 直接放行。
    if (!m_hasActiveState.load(std::memory_order_acquire) &&
        !isTriggerVkWatchedFast(data.vkCode)) {
        return false;
    }

    const bool isDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
    const bool isUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
    if (!isDown && !isUp) {
        return false;
    }

    try {
        std::unique_lock engLock(m_engineMutex, std::try_to_lock);
        if (!engLock.owns_lock() || !m_engine) {
            return false;
        }

        std::string fgExe;
        {
            std::unique_lock fgLock(m_fgMutex, std::try_to_lock);
            if (fgLock.owns_lock()) {
                fgExe = m_cachedFgExeLower;
            }
        }

        // 读取有效修饰键真态（SSOT 复用 KeyboardHook 物理键位与软释放窗，确保按住修饰键滚键/连敲永不断链）
        const auto& kh = tools3000::core::KeyboardHook::instance();
        uint8_t modsMask = kh.effectiveModifierMask();
        const uint8_t activeStrippedPhys = m_activeStrippedPhysBits.load(std::memory_order_acquire);
        if (activeStrippedPhys != 0) {
            const uint8_t physNow = kh.physicalModifierBits();
            modsMask |= tools3000::core::KeyboardHook::collapsePhysicalModBits(
                static_cast<uint8_t>(activeStrippedPhys & physNow));
        }

        // 实时排除自进程防呆：若用户在排除名单中加入了 tools3000.exe，消除异步前台缓存延迟竞态
        const bool hadActiveState = m_hasActiveState.load(std::memory_order_acquire);
        if (!hadActiveState && m_excludesSelfProcess.load(std::memory_order_acquire)) {
            HWND curFg = GetForegroundWindow();
            DWORD fgPid = 0;
            if (curFg && GetWindowThreadProcessId(curFg, &fgPid) != 0 && fgPid == GetCurrentProcessId()) {
                return false;
            }
        }

        // 单键 Esc 右键/下拉菜单优先透传护栏：当纯 Esc 映射到窗口管理命令且前台正展开菜单时，优先放行原生 Esc 关闭菜单
        if (isDown && data.vkCode == VK_ESCAPE && modsMask == 0 &&
            !hadActiveState && m_hasPlainEscWindowCmd.load(std::memory_order_acquire) &&
            isForegroundMenuActive()) {
            return false;
        }

        const uint64_t taskGen = m_resetGeneration.load(std::memory_order_acquire);
        std::array<RemapOutputActionFFI, 4> actions{};
        size_t actionCount = 0;
        const uint8_t consumed = t3k_remap_process_key(
            m_engine,
            data.vkCode,
            isDown ? 1 : 0,
            modsMask,
            fgExe.empty() ? nullptr : reinterpret_cast<const uint8_t*>(fgExe.data()),
            fgExe.size(),
            actions.data(),
            actions.size(),
            &actionCount);
        m_hasActiveState.store(t3k_remap_has_active_state(m_engine) != 0, std::memory_order_release);

        std::vector<AsyncInjectionTask> deferredTasks;
        for (size_t i = 0; i < actionCount; ++i) {
            const auto& act = actions[i];
            if (act.kind == kActionKeyDown || act.kind == kActionKeyUp) {
                if ((act.flags & REMAP_ACTION_FLAG_STRIP_SOURCE_MODS) != 0) {
                    // 快捷键消耗源修饰键后映射到单键（如 Ctrl+H -> Left）：
                    // 全部送入异步队列严格 FIFO 执行软释放/计数锁定/按物理真态复原，绝不阻塞钩子热路径。
                    AsyncInjectionTask t;
                    t.kind = act.kind;
                    t.sourceMods = act.source_mods;
                    t.flags = act.flags;
                    t.vk = act.vk;
                    t.triggerVk = data.vkCode;
                    t.generation = taskGen;
                    deferredTasks.push_back(std::move(t));
                } else {
                    // 普通单键映射与 Caps 引导层保持极速同步直发并 100% 透传修饰键；
                    // 仅置无锁原子位掩码，绝不在钩子热路径加锁或触碰 I/O
                    sendSingleKeyImmediate(act.vk, act.kind == kActionKeyUp);
                    tools3000::core::StatsManager::instance().recordFeatureUsageLockFree("use_cl");
                }
            } else if (act.kind == kActionSendCombo ||
                       act.kind == kActionTapToggleCaps ||
                       act.kind == kActionTapEscape) {
                AsyncInjectionTask t;
                t.kind = act.kind;
                t.targetMods = act.target_mods;
                t.sourceMods = act.source_mods;
                t.flags = act.flags;
                t.vk = act.vk;
                t.triggerVk = data.vkCode;
                t.generation = taskGen;
                deferredTasks.push_back(std::move(t));
            } else if (act.kind == kActionSendTextIndex) {
                const uint8_t* ptr = nullptr;
                size_t len = 0;
                if (t3k_remap_get_text(m_engine, act.payload_index, &ptr, &len) != 0 && ptr && len > 0) {
                    AsyncInjectionTask t;
                    t.kind = kActionSendTextIndex;
                    t.sourceMods = act.source_mods;
                    t.flags = act.flags;
                    t.triggerVk = data.vkCode;
                    t.generation = taskGen;
                    t.textUtf8.assign(reinterpret_cast<const char*>(ptr), len);
                    deferredTasks.push_back(std::move(t));
                }
            } else if (act.kind == kActionLaunchProgramIndex) {
                if (act.payload_index < m_programTable.size()) {
                    AsyncInjectionTask t;
                    t.kind = kActionLaunchProgramIndex;
                    t.sourceMods = act.source_mods;
                    t.flags = act.flags;
                    t.triggerVk = data.vkCode;
                    t.generation = taskGen;
                    t.program = m_programTable[act.payload_index];
                    deferredTasks.push_back(std::move(t));
                }
            } else if (act.kind == kActionExecCommandIndex) {
                if (act.payload_index < m_commandTable.size()) {
                    AsyncInjectionTask t;
                    t.kind = kActionExecCommandIndex;
                    t.sourceMods = act.source_mods;
                    t.flags = act.flags;
                    t.triggerVk = data.vkCode;
                    t.generation = taskGen;
                    t.builtinCommand = m_commandTable[act.payload_index];
                    t.targetWindow = GetForegroundWindow();
                    deferredTasks.push_back(std::move(t));
                }
            } else if (act.kind == kActionExecMacroIndex) {
                if (act.payload_index < m_macroTable.size()) {
                    AsyncInjectionTask t;
                    t.kind = kActionExecMacroIndex;
                    t.sourceMods = act.source_mods;
                    t.flags = act.flags;
                    t.triggerVk = data.vkCode;
                    t.generation = taskGen;
                    t.macro = m_macroTable[act.payload_index];
                    deferredTasks.push_back(std::move(t));
                }
            } else if (act.kind == kActionExecWorkflowIndex) {
                if (act.payload_index < m_workflowTable.size()) {
                    AsyncInjectionTask t;
                    t.kind = kActionExecWorkflowIndex;
                    t.sourceMods = act.source_mods;
                    t.flags = act.flags;
                    t.triggerVk = data.vkCode;
                    t.generation = taskGen;
                    t.workflowId = m_workflowTable[act.payload_index];
                    t.targetWindow = GetForegroundWindow();
                    deferredTasks.push_back(std::move(t));
                }
            }
        }

        engLock.unlock();

        for (auto& task : deferredTasks) {
            enqueueAsyncTask(std::move(task));
        }

        if (m_consecutiveHookErrors.load(std::memory_order_relaxed) != 0) {
            m_consecutiveHookErrors.store(0, std::memory_order_relaxed);
        }
        return consumed != 0;
    } catch (...) {
        const uint32_t errs = m_consecutiveHookErrors.fetch_add(1, std::memory_order_acq_rel) + 1;
        if (errs >= kMaxConsecutiveHookErrors) {
            m_circuitBreakerTripped.store(true, std::memory_order_release);
            m_hasActiveState.store(false, std::memory_order_release);
            m_enabled.store(false, std::memory_order_release);
            LOG_ERROR("[KeyboardRemapper] Circuit breaker tripped after {} hook faults; auto-disabled to protect host", errs);
        }
        return false;
    }
}

}  // namespace tools3000::keyboard_remapper
