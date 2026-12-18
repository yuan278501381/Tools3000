// ─────────────────────────────────────────────────────────────────────────────
// QuickTranslateZhConvertHelper.cpp — 划词浮窗简繁互转模式与全局热键集成实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/QuickTranslateZhConvertHelper.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/InPlaceTextReplacer.h"
#include "core/commands/ActionPipelineEngine.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

namespace tools3000::ui {

namespace {

constexpr const char* kCfgQuickMode = "/translate/quickMode";
constexpr const char* kCfgQuickZhDir = "/translate/quickZhDirection";
constexpr const char* kCfgZhProfile = "/translate/zhConvertProfile";

std::string formatProfileDisplayName(tools3000::core::text::ChineseConvertProfile profile, bool isChineseUi) {
    using tools3000::core::text::ChineseConvertProfile;
    switch (profile) {
        case ChineseConvertProfile::Taiwan:
            return isChineseUi ? "OpenCC 台湾正体标准 (s2tw / tw2s)" : "OpenCC Taiwan Standard (s2tw / tw2s)";
        case ChineseConvertProfile::TaiwanPhrases:
            return isChineseUi ? "OpenCC 台湾正体 + 惯用词 (s2twp / tw2sp)" : "OpenCC Taiwan + Phrases (s2twp / tw2sp)";
        case ChineseConvertProfile::HongKong:
            return isChineseUi ? "OpenCC 香港繁体标准 (s2hk / hk2s)" : "OpenCC Hong Kong Standard (s2hk / hk2s)";
        case ChineseConvertProfile::Standard:
        default:
            return isChineseUi ? "OpenCC 标准繁简词库 (s2t / t2s)" : "OpenCC Standard Dictionary (s2t / t2s)";
    }
}

}  // namespace

bool QuickTranslateZhConvertHelper::isZhConvertTargetCode(std::string_view code) noexcept {
    return code == kTargetAuto || code == kTargetTrad || code == kTargetSimp;
}

tools3000::core::text::ChineseConvertDirection QuickTranslateZhConvertHelper::directionForTargetCode(
    std::string_view code) noexcept {
    using tools3000::core::text::ChineseConvertDirection;
    if (code == kTargetTrad) return ChineseConvertDirection::ToTraditional;
    if (code == kTargetSimp) return ChineseConvertDirection::ToSimplified;
    return ChineseConvertDirection::Auto;
}

std::string QuickTranslateZhConvertHelper::targetCodeForDirection(
    tools3000::core::text::ChineseConvertDirection dir) {
    using tools3000::core::text::ChineseConvertDirection;
    switch (dir) {
        case ChineseConvertDirection::ToTraditional: return kTargetTrad;
        case ChineseConvertDirection::ToSimplified:  return kTargetSimp;
        case ChineseConvertDirection::Auto:
        default:                                     return kTargetAuto;
    }
}

std::string QuickTranslateZhConvertHelper::swapZhConvertTargetCode(
    std::string_view currentTargetCode,
    std::string_view effectiveTargetCode) noexcept {
    if (currentTargetCode == kTargetTrad || effectiveTargetCode == kTargetTrad) {
        return kTargetSimp;
    }
    return kTargetTrad;
}

std::string QuickTranslateZhConvertHelper::formatPillLabel(
    std::string_view targetCode,
    bool isChineseUi,
    bool isAutoTarget) {
    if (targetCode == kTargetTrad) {
        return tools3000::core::WinUtils::wstringToUtf8(
            isAutoTarget
                ? (isChineseUi ? L"简繁·繁体" : L"ZH · Trad")
                : (isChineseUi ? L"转繁体" : L"To Trad"));
    }
    if (targetCode == kTargetSimp) {
        return tools3000::core::WinUtils::wstringToUtf8(
            isAutoTarget
                ? (isChineseUi ? L"简繁·简体" : L"ZH · Simp")
                : (isChineseUi ? L"转简体" : L"To Simp"));
    }
    return tools3000::core::WinUtils::wstringToUtf8(isChineseUi ? L"简繁互转" : L"Simp / Trad");
}

void QuickTranslateZhConvertHelper::appendMenuItems(
    HMENU menu,
    std::string_view currentTargetPref,
    bool isChineseUi) {
    if (!menu) return;
    AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
    AppendMenuW(
        menu,
        MF_STRING | (currentTargetPref == kTargetAuto ? MF_CHECKED : MF_UNCHECKED),
        kMenuIdZhAuto,
        tools3000::core::trWCstrFor(
            isChineseUi,
            L"离线简繁互转 · 自动方向 (OpenCC)",
            L"Offline Simp/Trad · Auto (OpenCC)"));
    AppendMenuW(
        menu,
        MF_STRING | (currentTargetPref == kTargetTrad ? MF_CHECKED : MF_UNCHECKED),
        kMenuIdZhTrad,
        tools3000::core::trWCstrFor(
            isChineseUi,
            L"离线简体 -> 繁体中文 (OpenCC)",
            L"Offline Simplified -> Traditional (OpenCC)"));
    AppendMenuW(
        menu,
        MF_STRING | (currentTargetPref == kTargetSimp ? MF_CHECKED : MF_UNCHECKED),
        kMenuIdZhSimp,
        tools3000::core::trWCstrFor(
            isChineseUi,
            L"离线繁体 -> 简体中文 (OpenCC)",
            L"Offline Traditional -> Simplified (OpenCC)"));
}

std::string QuickTranslateZhConvertHelper::resolveMenuCommand(UINT cmd) {
    if (cmd == kMenuIdZhAuto) return kTargetAuto;
    if (cmd == kMenuIdZhTrad) return kTargetTrad;
    if (cmd == kMenuIdZhSimp) return kTargetSimp;
    return {};
}

void QuickTranslateZhConvertHelper::loadPersistedTargetPref(std::string& ioTargetPref) {
    try {
        auto& cfg = tools3000::core::ConfigManager::instance();
        const std::string mode = cfg.get<std::string>(kCfgQuickMode, "translate");
        if (mode == "zh_convert") {
            const std::string dirStr = cfg.get<std::string>(kCfgQuickZhDir, "auto");
            const auto dir = tools3000::core::text::ChineseScriptConverter::parseDirection(dirStr);
            ioTargetPref = targetCodeForDirection(dir);
        }
    } catch (...) {
    }
}

void QuickTranslateZhConvertHelper::savePersistedTargetPref(std::string_view targetPref) {
    try {
        auto& cfg = tools3000::core::ConfigManager::instance();
        if (isZhConvertTargetCode(targetPref)) {
            const auto dir = directionForTargetCode(targetPref);
            cfg.mergePatch({
                {"translate", {
                    {"quickMode", "zh_convert"},
                    {"quickZhDirection", tools3000::core::text::ChineseScriptConverter::directionToString(dir)}
                }}
            }, "/translate");
        } else {
            const std::string prev = cfg.get<std::string>(kCfgQuickMode, "translate");
            if (prev != "translate") {
                cfg.mergePatch({{"translate", {{"quickMode", "translate"}}}}, "/translate");
            }
        }
    } catch (...) {
    }
}

QuickZhConvertOutcome QuickTranslateZhConvertHelper::executeOfflineConversion(
    const std::string& inputUtf8,
    std::string_view targetCode,
    bool isChineseUi) {
    using namespace tools3000::core::text;
    const auto dir = directionForTargetCode(targetCode);
    const std::string profileStr = tools3000::core::ConfigManager::instance().get<std::string>(
        kCfgZhProfile, "standard");
    const auto profile = ChineseScriptConverter::parseProfile(profileStr);
    const auto conv = ChineseScriptConverter::convertUtf8(inputUtf8, dir, profile);

    QuickZhConvertOutcome out;
    out.outputUtf8 = conv.text;
    out.changed = conv.changed;
    out.detectedSourceLang = (conv.detectedSource == ChineseScriptKind::Traditional)
        ? "zh-TW"
        : (conv.detectedSource == ChineseScriptKind::Simplified ? "zh-CN" : "auto");
    if (conv.targetScript == ChineseScriptKind::Traditional) {
        out.effectiveTargetCode = kTargetTrad;
    } else if (conv.targetScript == ChineseScriptKind::Simplified) {
        out.effectiveTargetCode = kTargetSimp;
    } else {
        out.effectiveTargetCode = std::string(isZhConvertTargetCode(targetCode) ? targetCode : kTargetAuto);
    }
    out.providerLabelUtf8 = tools3000::core::WinUtils::wstringToUtf8(
        conv.usedOpenCcDictionary
            ? tools3000::core::trWCstrFor(isChineseUi, L"OpenCC · 离线", L"OpenCC · Offline")
            : tools3000::core::trWCstrFor(isChineseUi, L"系统词库 · 离线", L"OS Map · Offline"));
    out.providerDetailUtf8 = conv.usedOpenCcDictionary
        ? formatProfileDisplayName(profile, isChineseUi)
        : (isChineseUi ? "Windows LCMapStringEx 兜底引擎" : "Windows LCMapStringEx fallback");
    return out;
}

void QuickTranslateZhConvertHelper::registerHostIntegrations() {
    auto& cmdBus = tools3000::core::BuiltinCommandBus::instance();
    cmdBus.registerHandler(tools3000::core::BuiltinCommand::ConvertChineseScript, []() {
        POINT cursorPt{};
        GetCursorPos(&cursorPt);
        HWND fg = GetForegroundWindow();
        InPlaceTextReplacer::instance().triggerSilentChineseConvertReplace(cursorPt, fg);
    });

    // 全局热键「划词简繁互转」默认留空 ""，绝不与 Alt+Shift+X 静默原位翻译冲突；
    // 用户可在设置页自由绑定（例如调整完原位翻译后绑为 Alt+Shift+X）并持久化保存至个人配置。
    const std::string configuredKey = tools3000::core::ConfigManager::instance().get<std::string>(
        kGlobalHotkeyConfigPath, "");
    const tools3000::core::HotkeyDef zhConvertHotkey = configuredKey.empty()
        ? tools3000::core::HotkeyDef{}
        : tools3000::core::HotkeyDef::fromString(configuredKey).value_or(tools3000::core::HotkeyDef{});

    tools3000::core::HotkeyManager::instance().registerHotkey(kGlobalHotkeyName, zhConvertHotkey, []() {
        HWND fg = GetForegroundWindow();
        if (fg && (tools3000::core::WinUtils::shouldSuspendHotkeysForWindow(fg) ||
                   tools3000::core::WinUtils::isWindowGloballyExcluded(fg))) {
            return;
        }
        POINT cursorPt{};
        GetCursorPos(&cursorPt);
        InPlaceTextReplacer::instance().triggerSilentChineseConvertReplace(cursorPt, fg);
    });
}

nlohmann::json QuickTranslateZhConvertHelper::handlePresetHotkeyUpdate(const std::string& rawHotkey) {
    auto& hm = tools3000::core::HotkeyManager::instance();
    const auto prevDef = hm.getHotkeyDef(kGlobalHotkeyName);
    const std::string prevStr = prevDef ? prevDef->toString() : "";

    if (rawHotkey.empty()) {
        if (!hm.clearHotkey(kGlobalHotkeyName)) {
            return {{"success", false}, {"error", "failed_to_clear_hotkey"}, {"hotkey", prevStr}};
        }
        if (!tools3000::core::ConfigManager::instance().set(kGlobalHotkeyConfigPath, "")) {
            if (prevDef && !prevDef->isEmpty()) {
                (void)hm.rebindHotkey(kGlobalHotkeyName, *prevDef);
            }
            return {{"success", false}, {"error", "failed_to_persist_hotkey"}, {"hotkey", prevStr}};
        }
        std::string syncErr;
        (void)tools3000::core::ActionPipelineEngine::instance().setWorkflowHotkey(kPresetId, "", syncErr);
        tools3000::core::MessageBridge::instance().pushEvent(
            "hotkeys:changed", {{"name", kGlobalHotkeyName}, {"shortcut", ""}});
        return {{"success", true}, {"error", ""}, {"hotkey", ""}};
    }

    auto parsed = tools3000::core::HotkeyDef::fromString(rawHotkey);
    if (!parsed) {
        return {{"success", false}, {"error", "invalid_hotkey"}, {"hotkey", prevStr}};
    }
    const auto conflict = hm.checkConflict(*parsed, kGlobalHotkeyName);
    if (conflict.hasConflict) {
        return {
            {"success", false},
            {"error", conflict.conflictWith},
            {"conflictType", conflict.conflictType},
            {"conflictWith", conflict.conflictWith},
            {"hotkey", prevStr},
        };
    }
    const std::string normalized = parsed->toString();
    if (!hm.rebindHotkey(kGlobalHotkeyName, *parsed)) {
        return {{"success", false}, {"error", "hotkey_conflict_or_register_failed"}, {"hotkey", prevStr}};
    }
    if (!tools3000::core::ConfigManager::instance().set(kGlobalHotkeyConfigPath, normalized)) {
        if (prevDef && !prevDef->isEmpty()) {
            (void)hm.rebindHotkey(kGlobalHotkeyName, *prevDef);
        } else {
            (void)hm.clearHotkey(kGlobalHotkeyName);
        }
        return {{"success", false}, {"error", "failed_to_persist_hotkey"}, {"hotkey", prevStr}};
    }
    std::string syncErr;
    (void)tools3000::core::ActionPipelineEngine::instance().setWorkflowHotkey(kPresetId, normalized, syncErr);
    tools3000::core::MessageBridge::instance().pushEvent(
        "hotkeys:changed", {{"name", kGlobalHotkeyName}, {"shortcut", normalized}});
    return {{"success", true}, {"error", ""}, {"hotkey", normalized}};
}

bool QuickTranslateZhConvertHelper::dispatchPresetIfMatched(
    std::string_view workflowId,
    POINT cursorPt,
    HWND targetHwnd) {
    if (workflowId != kPresetId) {
        return false;
    }
    InPlaceTextReplacer::instance().triggerSilentChineseConvertReplace(cursorPt, targetHwnd);
    return true;
}

void QuickTranslatePopupWindow::convertChineseTextAsync(
    const std::string& textUtf8, POINT anchorPt, HWND sourceHwnd) {
    m_sourceHwnd = sourceHwnd;
    translateTextAsync(textUtf8, false, anchorPt, false, QuickTranslateZhConvertHelper::kTargetAuto, "auto");
}

void QuickTranslatePopupWindow::replaceSourceSelection() {
    if (m_state.load(std::memory_order_acquire) != PopupState::Ready || m_translatedTextUtf8.empty()) {
        return;
    }
    const std::string result = m_translatedTextUtf8;
    const std::string expected = m_fromClipboard ? std::string{} : m_sourceTextUtf8;
    const HWND target = m_sourceHwnd;
    if (!m_pinned) {
        hide();
    }
    InPlaceTextReplacer::instance().replaceSelectionInWindowAsync(target, result, expected);
}

void QuickTranslatePopupWindow::dispatchZhConvertResultOnUiThread(
    uint64_t reqId,
    const std::string& cleanedUtf8,
    bool fromClipboard,
    const std::string& targetPref,
    POINT anchorPt,
    HWND sourceHwnd) {
    const auto zhRes = QuickTranslateZhConvertHelper::executeOfflineConversion(
        cleanedUtf8, targetPref, tools3000::core::isUiLanguageChinese());
    tools3000::core::MainThreadDispatcher::instance().post(
        [this, reqId, cleanedUtf8, fromClipboard, targetPref, zhRes, anchorPt, sourceHwnd]() {
            if (sourceHwnd) {
                m_sourceHwnd = sourceHwnd;
            }
            presentLoadingOnUiThread(
                reqId, cleanedUtf8, fromClipboard, zhRes.providerLabelUtf8,
                "auto", targetPref, zhRes.effectiveTargetCode, anchorPt);
            presentResultOnUiThread(
                reqId, zhRes.outputUtf8, zhRes.detectedSourceLang,
                zhRes.effectiveTargetCode, zhRes.providerLabelUtf8, zhRes.providerDetailUtf8);
        });
}

}  // namespace tools3000::ui
